//! One private, one-shot report per open desktop. Only an explicit save
//! can take the receiver. Neither the file nor the ledger crosses JSONL.
use std::sync::mpsc::{self, Receiver};

use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::{Key, Value};
use kassiber_runtime::store::{BookContext, ProofExportJob, PREPARABLE_REPORTS};

use crate::output::RequestId;
use crate::Daemon;

pub(crate) struct Preview {
    id: Value,
    scope: BookContext,
    revision: String,
    kind: &'static str,
    options: Value,
    result: Receiver<Result<Box<dyn ProofExportJob>, AppError>>,
}

fn invalid() -> AppError {
    AppError::new(
        "validation",
        "Expected a report proof and its preview options",
    )
}

fn stale() -> AppError {
    AppError::new("proof_stale", "The report preview changed. Export again.")
}

impl Daemon {
    fn discard_preparation(&mut self) {
        self.proof_preview = None;
        self.preparations.stop();
    }

    pub(crate) fn stop_proofs(&mut self) {
        self.proofs.cancel();
        self.discard_preparation();
        self.proofs.stop();
    }

    pub(crate) fn cancel_preparation(&mut self, args: &Value) -> Result<Value, AppError> {
        let id = get(args, "id").ok_or_else(invalid)?;
        // A late dismissal cannot cancel another preview or a submitted save.
        if self.proof_preview.as_ref().is_some_and(|p| p.id == *id) {
            self.discard_preparation();
        }
        Ok(dict::<&str>([]))
    }

    /// Save consumes the desktop's ticket even when scope or sync checks
    /// reject the request before it reaches `save_preparation`.
    pub(crate) fn discard_rejected_save(&mut self, request: &Value) {
        let Some(preview) = &self.proof_preview else {
            return;
        };
        if matches!(get(request, "kind"), Some(Value::Str(kind)) if kind.is(preview.kind))
            && get(request, "args").and_then(|args| get(args, "proof_preview")) == Some(&preview.id)
        {
            self.discard_preparation();
        }
    }

    pub(crate) fn prepare_proof(
        &mut self,
        args: &Value,
        scope: BookContext,
        request: &RequestId,
    ) -> Result<(), AppError> {
        let RequestId::Value(id @ Value::Str(name)) = request else {
            return Err(invalid());
        };
        let Some(options @ Value::Dict(fields)) = get(args, "options") else {
            return Err(invalid());
        };
        let kind = PREPARABLE_REPORTS
            .iter()
            .copied()
            .find(|kind| get(args, "export") == Some(&s(*kind)))
            .ok_or_else(invalid)?;
        let form = kind == "ui.reports.export_austrian_e1kv_pdf";
        if name.as_str().is_none_or(str::is_empty)
            || form != get(options, "year").is_some()
            || get(options, "proof") != Some(&Value::Bool(true))
            || fields.iter().any(|(key, value)| {
                let Key::Str(key) = key else { return true };
                match key.as_str() {
                    Some("include_snapshot") if form => !matches!(value, Value::Bool(_)),
                    Some("proof" | "privacy_mode") => !matches!(value, Value::Bool(_)),
                    Some("year") => !matches!(value, Value::Int(_)),
                    _ => true,
                }
            })
        {
            return Err(invalid());
        }
        let job = self
            .book_mut()?
            .proof_export_job(kind, options)?
            .ok_or_else(invalid)?;
        if self.proofs.busy() {
            return Err(AppError::new(
                "proof_busy",
                "Another Kassiber Proof is being made.",
            ));
        }
        self.discard_preparation();
        // The rendered file also includes text outside the calculation,
        // such as a transaction's external reference. Check the same open
        // connection at Save rather than rendering a second time.
        let revision = self.book_mut()?.revision()?.ok_or_else(stale)?;
        let (send, result) = mpsc::channel();
        let expected = scope.clone();
        self.preparations.start(
            "ui.reports.prepare_proof",
            Box::new(move |stop| {
                let prepared = job.prepare(&expected, stop);
                let status = prepared
                    .as_ref()
                    .map(|_| dict([("ready", Value::Bool(true))]))
                    .map_err(Clone::clone);
                send.send(prepared).map_err(|_| {
                    AppError::new("proof_stopped", "The Kassiber Proof was stopped")
                })?;
                status
            }),
            self.output.clone(),
            request.clone(),
        )?;
        self.proof_preview = Some(Preview {
            id: id.clone(),
            scope,
            revision,
            kind,
            options: options.clone(),
            result,
        });
        Ok(())
    }

    pub(crate) fn save_preparation(
        &mut self,
        kind: &str,
        args: &Value,
        scope: Option<&BookContext>,
        request: RequestId,
    ) -> Result<(), AppError> {
        let id = get(args, "proof_preview").ok_or_else(invalid)?;
        let preview = self
            .proof_preview
            .as_ref()
            .filter(|p| p.id == *id)
            .ok_or_else(stale)?;
        let Value::Dict(fields) = args else {
            return Err(invalid());
        };
        let Value::Dict(options) = &preview.options else {
            return Err(invalid());
        };
        let revision = match self
            .book
            .as_ref()
            .ok_or_else(stale)
            .and_then(|book| book.revision())
        {
            Ok(revision) => revision,
            Err(error) => {
                self.discard_preparation();
                return Err(error);
            }
        };
        if scope != Some(&preview.scope)
            || revision.as_ref() != Some(&preview.revision)
            || kind != preview.kind
            || fields.len() != options.len() + 1
            || !options.iter().all(|pair| fields.contains(pair))
        {
            self.discard_preparation();
            return Err(stale());
        }
        let preview = self.proof_preview.take().ok_or_else(stale)?;
        // Once ready, a preview does not monopolize the prover. Discarding
        // it must never cancel an unrelated export started in the meantime.
        if self.proofs.busy() {
            return Err(AppError::new(
                "proof_busy",
                "Another Kassiber Proof is being made.",
            ));
        }
        // Save before completion waits on a worker. Cancellation also stops
        // the producing worker, so a lock cannot strand this receive.
        self.proofs
            .start(
                kind,
                Box::new(move |stop| {
                    let job = preview.result.recv().map_err(|_| stale())??;
                    job.run(stop)
                }),
                self.output.clone(),
                request,
            )
            // The receiver was consumed. No later dismissal can find the producer.
            .inspect_err(|_| self.preparations.cancel())
    }
}

#[test]
fn locking_drops_the_private_result_even_if_sync_cleanup_fails() {
    use kassiber_runtime::store::BookStore;
    use std::sync::Arc;

    let store = Arc::new(kassiber_runtime::fake::FakeStore::new(Default::default()));
    let config = crate::DaemonConfig {
        build: kassiber_runtime::BuildInfo {
            version: "synthetic",
            channel: None,
            commit: None,
        },
        bootstrap: store.bootstrap(&Default::default()).unwrap(),
    };
    let mut daemon = Daemon::new(store, config, crate::Output::new(Box::new(std::io::sink())));
    let mut input = crate::Input::new(crate::spawn_reader(Box::new(std::io::empty())));
    for kind in ["daemon.lock", "daemon.shutdown"] {
        let (send, result) = mpsc::channel();
        daemon.proof_preview = Some(Preview {
            id: s("prep"),
            scope: BookContext::default(),
            revision: "original".into(),
            kind: "ui.reports.export_pdf",
            options: dict([("proof", Value::Bool(true))]),
            result,
        });
        daemon.freshness_requests.fail_after_reply();
        let request = dict([("kind", s(kind))]);
        assert!(matches!(daemon.handle(&request, &mut input),
        Err(crate::Failure::App(error)) if error.code == "project_in_use"));
        // Reopening changes the revision, so a stale Save alone would also
        // pass with a private result still in the daemon's queue.
        assert!(send.send(Err(stale())).is_err(), "{kind}");
    }
}
