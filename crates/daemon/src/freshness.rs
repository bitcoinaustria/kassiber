pub(crate) mod product;

use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use kassiber_envelope::{dict, get, success, AppError};
use kassiber_pyjson::Value;
use kassiber_runtime::store::{Book, Unlock};
use kassiber_wallets::freshness::{
    execution::Options,
    graph::{Grant, Pending},
    native::Consent,
    planning::Request,
};
use kassiber_wallets::scan::Cancellation;

use crate::output::{with_request_id, RequestId, Written};
use crate::{app_error_envelope, Daemon};

struct Active {
    id: String,
    cancel: Cancellation,
    consent: Option<Arc<Consent>>,
    /// Kassiber started it by itself, not the user.
    unattended: bool,
    /// It only recalculates, so a report that would do that first need not.
    recalculates: bool,
    worker: JoinHandle<Finished>,
    /// The worker has committed and is sending its response (a journal refresh replies
    /// before its deferred checkpoint and close). A client may answer that
    /// reply at once, so the next request waits for this short tail instead
    /// of being refused as if the refresh were still running.
    replied: Arc<AtomicBool>,
}

struct Finished {
    response: Option<Value>,
    after_reply_error: Option<AppError>,
    closing: Option<Box<dyn Book>>,
    graph_grants: Vec<Grant>,
}

struct GraphActive {
    id: String,
    cancel: Cancellation,
    worker: JoinHandle<GraphFinished>,
}

struct GraphFinished {
    closing: Option<Box<dyn Book>>,
    output_closed: bool,
}

#[derive(Default)]
pub(crate) struct Requests {
    closing: Option<Box<dyn Book>>,
    active: Option<Active>,
    used: HashSet<String>,
    pending: HashMap<String, Instant>,
    published: Pending,
    graph: Option<GraphActive>,
    graph_closing: Option<Box<dyn Book>>,
    graph_enabled: bool,
}

/// How long a change waits for a job of Kassiber's own to stop before it is
/// refused. The app then sends it again.
const PATIENCE: Duration = Duration::from_secs(1);

pub(crate) fn busy() -> AppError {
    AppError::new(
        "project_operation_in_progress",
        "Another refresh is still running",
    )
    .with_hint("Wait for the current refresh to finish, then retry.")
    .retryable(true)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    get(value, key).and_then(|v| match v {
        Value::Str(v) => v.as_str().filter(|v| !v.is_empty()),
        _ => None,
    })
}

impl Active {
    /// Cancelled, and nothing it still waits for has a consent any more: that
    /// ends a connection attempt or an unanswered request at once.
    fn stop(&self) {
        self.cancel.cancel();
        if let Some(consent) = &self.consent {
            consent.revoke();
        }
    }
}

impl Requests {
    #[cfg(feature = "test-kinds")]
    pub(crate) fn graph_pending(&self) -> usize {
        self.published.len()
    }

    fn publish(&mut self, request_id: &str, grants: Vec<Grant>, _written: Written) {
        self.published.publish(request_id, grants);
    }

    pub(crate) fn running(&self) -> bool {
        self.active.is_some()
    }

    fn unattended(&self) -> bool {
        self.active.as_ref().is_some_and(|active| active.unattended)
    }

    pub(crate) fn polling(&self) -> bool {
        self.running() || self.graph.is_some() || self.graph_enabled && !self.published.is_empty()
    }

    /// Tells the running job to stop, and whether it did within `patience`.
    fn stops_within(&self, patience: Duration) -> bool {
        let Some(active) = &self.active else {
            return true;
        };
        active.stop();
        let until = Instant::now() + patience;
        while !active.worker.is_finished() {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    fn take(&mut self, stop: bool) -> Option<Active> {
        if stop {
            if let Some(active) = &self.active {
                active.stop();
            }
        }
        if self
            .active
            .as_ref()
            .is_some_and(|v| stop || v.worker.is_finished() || v.replied.load(Ordering::SeqCst))
        {
            self.active.take()
        } else {
            None
        }
    }

    pub(crate) fn control(&mut self, args: &Value, revoke: bool) -> Result<Value, AppError> {
        let target = text(args, "target_request_id").ok_or_else(|| {
            AppError::new("validation", "Freshness control requires target_request_id")
        })?;
        self.pending
            .retain(|_, deadline| *deadline > Instant::now());
        if let Some(active) = self.active.as_ref().filter(|v| v.id == target) {
            if revoke {
                if let Some(consent) = &active.consent {
                    consent.revoke();
                }
            } else {
                active.stop();
            }
            return Ok(dict([
                ("cancelled", Value::Bool(true)),
                ("queued", Value::Bool(false)),
            ]));
        }
        if let Some(active) = self.graph.as_ref().filter(|v| v.id == target) {
            active.cancel.cancel();
            return Ok(dict([
                ("cancelled", Value::Bool(true)),
                ("queued", Value::Bool(false)),
            ]));
        }
        if self.published.revoke_request(target) {
            return Ok(dict([
                ("cancelled", Value::Bool(true)),
                ("queued", Value::Bool(false)),
            ]));
        }
        let queued = !revoke && !self.used.contains(target);
        if queued {
            if self.pending.len() >= 128 && !self.pending.contains_key(target) {
                return Err(busy());
            }
            self.pending
                .insert(target.to_owned(), Instant::now() + Duration::from_secs(60));
        }
        Ok(dict([
            ("cancelled", Value::Bool(queued)),
            ("queued", Value::Bool(queued)),
        ]))
    }
}

impl Daemon {
    #[cfg(feature = "test-kinds")]
    pub(crate) fn start_graph(&mut self) -> Result<(), AppError> {
        self.freshness_requests.graph_enabled = true;
        self.reap_graph(false)
    }

    fn reap_graph(&mut self, stop: bool) -> Result<(), AppError> {
        if stop {
            self.freshness_requests.graph_enabled = false;
            self.freshness_requests.published.clear();
            if let Some(active) = &self.freshness_requests.graph {
                active.cancel.cancel();
                #[cfg(feature = "test-kinds")]
                if std::env::var("KASSIBER_RUST_TEST_GRAPH_STOP_WITNESS").as_deref() == Ok("1") {
                    let _ = self
                        .output
                        .event("test.freshness.graph.stopping", dict::<&str>([]));
                }
            }
        }
        if let Some(book) = self.freshness_requests.graph_closing.as_mut() {
            book.close()?;
            self.freshness_requests.graph_closing = None;
        }
        if self
            .freshness_requests
            .graph
            .as_ref()
            .is_some_and(|v| stop || v.worker.is_finished())
        {
            let active = self.freshness_requests.graph.take().expect("graph worker");
            let finished = active
                .worker
                .join()
                .map_err(|_| AppError::new("internal_error", "Graph worker panicked"))?;
            self.freshness_requests.graph_closing = finished.closing;
            if finished.output_closed {
                self.freshness_requests.published.clear();
                return Err(AppError::new("cancelled", "Graph output closed"));
            }
            if self.freshness_requests.graph_closing.is_some() {
                return Err(
                    AppError::new("project_in_use", "Graph connection could not close")
                        .retryable(true),
                );
            }
        }
        if stop || !self.freshness_requests.graph_enabled || self.freshness_requests.graph.is_some()
        {
            return Ok(());
        }
        let Some((id, grant)) = self.freshness_requests.published.take() else {
            return Ok(());
        };
        let cancel = grant.cancellation();
        let worker_cancel = cancel.clone();
        let owner = self.owner.as_ref().ok_or_else(|| {
            AppError::new("project_in_use", "Graph worker requires project ownership")
        })?;
        let identity = owner.project().identity.clone();
        let store = self.store.clone();
        let root = self.data_root.clone();
        let mut config = self.runtime_config.clone();
        let passphrase = self
            .unlocked_passphrase
            .as_ref()
            .map(|v| kassiber_runtime::store::Secret::new(v.expose().to_owned()));
        let output = self.output.clone();
        let worker = std::thread::Builder::new()
            .name("kassiber-graph-references".into())
            .spawn(move || {
                let opened = store.open_book(
                    &root,
                    Unlock::Daemon {
                        passphrase: passphrase.as_ref(),
                        require_existing_schema: true,
                        expected_project_identity: &identity,
                    },
                    &mut config,
                );
                drop(passphrase);
                let mut book = match opened {
                    Ok(book) => book,
                    Err(_) => {
                        let output_closed = output
                            .event(
                                "ui.freshness.worker",
                                dict([
                                    ("status", kassiber_envelope::s("error")),
                                    (
                                        "code",
                                        kassiber_envelope::s("freshness_background_open_failed"),
                                    ),
                                    (
                                        "message",
                                        kassiber_envelope::s(
                                            "Graph worker could not open its book",
                                        ),
                                    ),
                                    ("retryable", Value::Bool(true)),
                                ]),
                            )
                            .is_err();
                        return GraphFinished {
                            closing: None,
                            output_closed,
                        };
                    }
                };
                let result = catch_unwind(AssertUnwindSafe(|| {
                    book.graph_followup(grant, &worker_cancel)
                }))
                .unwrap_or_else(|_| Err(AppError::new("internal_error", "Graph worker panicked")));
                let output_closed = match result {
                    Ok(Some(value)) => output.event("ui.freshness.background", value).is_err(),
                    Ok(None) => false,
                    Err(_) => {
                        let _ = book.rollback();
                        output
                            .event(
                                "ui.freshness.worker",
                                dict([
                                    ("status", kassiber_envelope::s("error")),
                                    ("code", kassiber_envelope::s("freshness_background_error")),
                                    (
                                        "message",
                                        kassiber_envelope::s("Graph reference worker failed"),
                                    ),
                                    ("retryable", Value::Bool(true)),
                                ]),
                            )
                            .is_err()
                    }
                };
                if output_closed {
                    worker_cancel.cancel();
                }
                GraphFinished {
                    closing: if book.close().is_err() {
                        Some(book)
                    } else {
                        None
                    },
                    output_closed,
                }
            })
            .map_err(|_| AppError::new("internal_error", "Could not start graph worker"))?;
        self.freshness_requests.graph = Some(GraphActive { id, cancel, worker });
        Ok(())
    }

    pub(crate) fn reap_freshness(&mut self, stop: bool) -> Result<(), AppError> {
        self.reap_graph(stop)?;
        self.reap_active(stop)
    }

    fn reap_active(&mut self, stop: bool) -> Result<(), AppError> {
        if let Some(book) = self.freshness_requests.closing.as_mut() {
            book.close()?;
            self.freshness_requests.closing = None;
        }
        let Some(active) = self.freshness_requests.take(stop) else {
            return Ok(());
        };
        let finished = active.worker.join().unwrap_or_else(|_| Finished {
            response: Some(app_error_envelope(
                &AppError::new("internal_error", "Freshness worker panicked"),
                &RequestId::Value(kassiber_envelope::s(active.id.as_str())),
                None,
            )),
            after_reply_error: None,
            closing: None,
            graph_grants: vec![],
        });
        self.freshness_requests.closing = finished.closing;
        let written = if let Some(response) = finished.response {
            self.output
                .write_for_handoff(&response)
                .map_err(|_| AppError::new("cancelled", "Freshness output closed"))?
        } else {
            None
        };
        if let Some(error) = finished.after_reply_error {
            return Err(error);
        }
        if self.freshness_requests.closing.is_some() {
            return Err(
                AppError::new("project_in_use", "Freshness connection could not close")
                    .retryable(true),
            );
        }
        if !stop {
            if let Some(written) = written {
                self.freshness_requests
                    .publish(&active.id, finished.graph_grants, written);
            }
        }
        Ok(())
    }

    pub(crate) fn freshness_before_request(&mut self, kind: &str) -> Result<(), AppError> {
        self.reap_freshness(false)?;
        if matches!(
            kind,
            "daemon.lock"
                | "daemon.shutdown"
                | "ui.profiles.separate"
                | "ui.profiles.delete"
                | "ui.profiles.switch"
                | "ui.backup.apply"
                | "ui.projects.create"
                | "ui.projects.select"
        ) {
            return self.reap_freshness(true);
        }
        if self.freshness_requests.running()
            && !matches!(
                kind,
                "status"
                    | "ui.logs.snapshot"
                    | "ui.egress.snapshot"
                    | crate::live_updates::KIND
                    | "ui.node.status"
                    | "ui.node.location"
                    | "ui.node.stop"
                    | "ui.network.offline"
                    | "ui.network.offline.set"
                    | crate::connections::CANCEL
                    | "ui.freshness.cancel"
                    | "ui.freshness.pause"
                    | "ui.freshness.resume"
                    | "test.freshness.cancel"
                    | "test.freshness.pause"
                    | "test.freshness.resume"
                    | "test.freshness.request.cancel"
                    | "test.freshness.request.revoke"
                    | "test.freshness.graph.pending"
            )
        {
            // A refresh has its own connection to the book, so pages stay
            // readable beside it.
            if crate::is_plain_read(kind) {
                return Ok(());
            }
            // A report beside a recalculation shows the stored figures.
            let recalculates =
                (self.freshness_requests.active.as_ref()).is_some_and(|active| active.recalculates);
            if recalculates && crate::MAINTAINED_READS.contains(&kind) {
                return Ok(());
            }
            // Nobody waits for what Kassiber started: for anything else it ends.
            if self.freshness_requests.unattended() {
                // What starts a run of its own waits for the end of this one. Of
                // anything else the app keeps the request and asks again, so pages
                // and cancels are not held up until a long calculation can stop.
                let runs = ["sync", "freshness", "journals.process"];
                if !runs.iter().any(|run| kind.contains(run))
                    && !self.freshness_requests.stops_within(PATIENCE)
                {
                    return Err(busy());
                }
                return self.end_unattended_sync();
            }
            if !crate::MAINTAINED_READS.contains(&kind) {
                return Err(busy());
            }
        }
        Ok(())
    }

    /// Ends what Kassiber started by itself. It comes back later: one that
    /// did not finish leaves no trace.
    pub(crate) fn end_unattended_sync(&mut self) -> Result<(), AppError> {
        if self.freshness_requests.unattended() {
            return self.reap_active(true);
        }
        Ok(())
    }

    pub(crate) fn start_freshness(
        &mut self,
        kind: &str,
        request_id: &RequestId,
        request: &Request,
        options: Options,
        args: &Value,
    ) -> Result<(), AppError> {
        self.reap_freshness(false)?;
        let RequestId::Value(Value::Str(id)) = request_id else {
            return Err(AppError::new(
                "validation",
                "Freshness execution requires a non-empty string request_id",
            ));
        };
        let id = id.as_str().filter(|v| !v.is_empty()).ok_or_else(|| {
            AppError::new(
                "validation",
                "Freshness execution requires a non-empty string request_id",
            )
        })?;
        if self.freshness_requests.used.contains(id) {
            return Err(AppError::new(
                "interaction_required",
                "Freshness request was already used",
            ));
        }
        if self.freshness_requests.running() {
            return Err(busy());
        }
        if self.freshness_requests.used.len() >= 4096 {
            return Err(AppError::new(
                "interaction_required",
                "Freshness request limit reached; restart the daemon",
            ));
        }
        let journal_context = if kind == "ui.journals.process" {
            Some(self.book_mut()?.context()?)
        } else {
            None
        };
        let owner = self.owner.as_ref().ok_or_else(|| {
            AppError::new("project_in_use", "Freshness requires project ownership")
        })?;
        let mut config = self.runtime_config.clone();
        let mut book = self.store.open_book(
            &self.data_root,
            Unlock::Daemon {
                passphrase: self.unlocked_passphrase.as_ref(),
                require_existing_schema: true,
                expected_project_identity: &owner.project().identity,
            },
            &mut config,
        )?;
        let journals = kind == "ui.journals.process";
        // The desktop action pairs automatically unless the Review screen
        // recalculates after the owner's own decisions.
        let journal_auto_pair = request.auto_pair;
        let automatic = get(args, "automatic") == Some(&Value::Bool(true));
        let plan = if journals {
            None
        } else {
            let plan = book.freshness_plan(request)?;
            if let ("ui.wallets.sync" | product::CHECKED_SYNC, Some(expected)) =
                (kind, get(args, "expected_wallet_id"))
            {
                plan.require_wallet_id(expected)?;
            }
            Some(plan)
        };
        if request.wallets_sync
            && !plan
                .as_ref()
                .is_some_and(|plan| plan.supports_wallets_sync())
        {
            return Err(AppError::new(
                "native_fallback_required",
                "Wallet sync requires its direct-sync reference path",
            ));
        }
        let live = get(args, "live_binding");
        if let Some(binding) = live {
            let wallet = get(args, "expected_wallet_id");
            crate::live_updates::granted(book.as_mut(), wallet, binding, request.force_full)?;
        }
        let consent = plan
            .as_ref()
            .map(|plan| match live {
                None => Ok(Consent::explicit_trigger(plan)),
                Some(_) => Consent::live_update(plan),
            })
            .transpose()?
            .map(Arc::new);
        let cancel = Cancellation::default();
        if get(args, "revoke") == Some(&Value::Bool(true)) {
            if let Some(consent) = &consent {
                consent.revoke();
            }
        }
        if get(args, "cancel") == Some(&Value::Bool(true))
            || self
                .freshness_requests
                .pending
                .remove(id)
                .is_some_and(|v| v > Instant::now())
        {
            cancel.cancel();
        }
        let granted = get(args, "consent") != Some(&Value::Bool(false));
        let automatic_graph = !journals && live.is_none() && !kind.starts_with("test.");
        let kind = kind.to_owned();
        let output = self.output.clone();
        let progress_id = request_id.clone();
        let worker_cancel = cancel.clone();
        let worker_consent = consent.clone();
        let replied = Arc::new(AtomicBool::new(false));
        let worker_replied = Arc::clone(&replied);
        // Live updates sync for as long as the app runs. They must not use up
        // the user's own requests.
        if live.is_none() {
            self.freshness_requests.used.insert(id.to_owned());
        }
        let worker = std::thread::Builder::new()
            .name("kassiber-freshness-request".into())
            .spawn(move || {
                let mut response_written = false;
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    let mut emit = |event: &Value| {
                        output
                            .write(&with_request_id(
                                success(&format!("{kind}.progress"), event.clone()),
                                &progress_id,
                            ))
                            .map_err(|_| {
                                worker_cancel.cancel();
                                if let Some(consent) = &worker_consent {
                                    consent.revoke();
                                }
                                AppError::new("cancelled", "Freshness output closed")
                            })
                    };
                    if journals {
                        let result = book.refresh_journals(
                            journal_context.as_ref().expect("captured journal context"),
                            journal_auto_pair,
                            automatic,
                            &worker_cancel,
                            &mut emit,
                        )?;
                        let reply =
                            with_request_id(success(&kind, result.payload().clone()), &progress_id);
                        // The client can act on the flushed line before write() returns.
                        // Publish the joinable state before making that line visible.
                        worker_replied.store(true, Ordering::SeqCst);
                        output
                            .write(&reply)
                            .map_err(|_| AppError::new("cancelled", "Freshness output closed"))?;
                        response_written = true;
                        result.after_reply()?;
                        return Ok(None);
                    }
                    book.freshness_execute(
                        plan.expect("freshness plan"),
                        &options,
                        worker_consent.as_deref().filter(|_| granted),
                        &worker_cancel,
                        &mut emit,
                    )
                    .map(Some)
                }))
                .unwrap_or_else(|_| {
                    Err(AppError::new("internal_error", "Freshness worker panicked"))
                });
                let mut graph_grants = vec![];
                let mut after_reply_error = None;
                let response = match outcome {
                    Ok(Some(value)) => {
                        if let Some(consent) = &worker_consent {
                            graph_grants = consent.take_graph_grants();
                        }
                        Some(with_request_id(success(&kind, value), &progress_id))
                    }
                    Ok(None) => None,
                    Err(error) => {
                        let _ = book.rollback();
                        if response_written {
                            after_reply_error = Some(error);
                            None
                        } else {
                            Some(app_error_envelope(&error, &progress_id, Some(&kind)))
                        }
                    }
                };
                Finished {
                    response,
                    after_reply_error,
                    graph_grants,
                    closing: if book.close().is_err() {
                        Some(book)
                    } else {
                        None
                    },
                }
            })
            .map_err(|_| AppError::new("internal_error", "Could not start freshness worker"))?;
        self.freshness_requests.active = Some(Active {
            id: id.into(),
            cancel,
            consent,
            unattended: live.is_some() || automatic,
            recalculates: journals,
            worker,
            replied,
        });
        if automatic_graph {
            self.freshness_requests.graph_enabled = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(replied: bool, hold: std::sync::mpsc::Receiver<()>) -> Active {
        Active {
            id: "process".into(),
            cancel: Cancellation::default(),
            consent: None,
            unattended: false,
            recalculates: false,
            worker: std::thread::spawn(move || {
                // The worker's tail: still running until released.
                let _ = hold.recv();
                Finished {
                    response: None,
                    after_reply_error: None,
                    closing: None,
                    graph_grants: vec![],
                }
            }),
            replied: Arc::new(AtomicBool::new(replied)),
        }
    }

    #[test]
    fn a_request_after_the_reply_waits_for_the_worker_instead_of_refusing() {
        // Not yet replied and still running: a new request is refused.
        let (release, hold) = std::sync::mpsc::channel();
        let mut requests = Requests {
            active: Some(active(false, hold)),
            ..Requests::default()
        };
        assert!(requests.take(false).is_none());
        assert!(requests.running());
        release.send(()).unwrap();
        while requests.take(false).is_none() {
            std::thread::yield_now();
        }

        // Replied but still in its tail: taken for joining at once, so the
        // next request waits for it rather than seeing `busy`.
        let (release, hold) = std::sync::mpsc::channel();
        requests.active = Some(active(true, hold));
        let taken = requests.take(false).expect("a replied worker is reaped");
        assert!(!requests.running());
        release.send(()).unwrap();
        assert!(taken.worker.join().is_ok());
    }

    #[test]
    fn early_cancels_expire_and_never_rearm_used_requests() {
        let mut requests = Requests::default();
        requests
            .pending
            .insert("expired".into(), Instant::now() - Duration::from_secs(1));
        requests.used.insert("used".into());
        let response = requests
            .control(
                &dict([("target_request_id", kassiber_envelope::s("used"))]),
                false,
            )
            .unwrap();
        assert_eq!(
            response,
            dict([
                ("cancelled", Value::Bool(false)),
                ("queued", Value::Bool(false))
            ])
        );
        assert!(requests.pending.is_empty());
        assert_eq!(
            requests
                .control(
                    &dict([("target_request_id", kassiber_envelope::s("future"))]),
                    true
                )
                .unwrap(),
            response
        );
        assert!(requests.pending.is_empty());
    }

    #[test]
    fn early_cancel_capacity_preserves_existing_fences() {
        let mut requests = Requests::default();
        for index in 0..128 {
            requests
                .control(
                    &dict([("target_request_id", kassiber_envelope::s(index.to_string()))]),
                    false,
                )
                .unwrap();
        }
        assert_eq!(
            requests
                .control(
                    &dict([("target_request_id", kassiber_envelope::s("overflow"))]),
                    false
                )
                .unwrap_err()
                .code,
            "project_operation_in_progress"
        );
        requests
            .control(
                &dict([("target_request_id", kassiber_envelope::s("0"))]),
                false,
            )
            .unwrap();
        assert_eq!(requests.pending.len(), 128);
        assert!(requests.pending.contains_key("0"));
    }

    #[test]
    fn request_scoped_cancel_signals_active_worker_token_in_production() {
        use kassiber_wallets::scan::Control;
        let (release, hold) = std::sync::mpsc::channel();
        let active_worker = active(false, hold);
        let cancel_handle = active_worker.cancel.clone();
        let mut requests = Requests {
            active: Some(active_worker),
            ..Requests::default()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(cancel_handle.check(deadline).is_ok());
        let response = requests
            .control(
                &dict([("target_request_id", kassiber_envelope::s("process"))]),
                false,
            )
            .unwrap();
        assert_eq!(
            response,
            dict([
                ("cancelled", Value::Bool(true)),
                ("queued", Value::Bool(false)),
            ])
        );
        assert_eq!(cancel_handle.check(deadline).unwrap_err().code, "cancelled");
        // Freshness slot stays occupied until the worker actually exits.
        assert!(requests.running());
        assert!(requests.take(false).is_none());
        release.send(()).unwrap();
        let taken = loop {
            if let Some(a) = requests.take(false) {
                break a;
            }
            std::thread::yield_now();
        };
        assert!(!requests.running());
        assert!(taken.worker.join().is_ok());
    }
}
