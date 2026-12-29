//! Connections screen kinds. The catalog is local; every other kind runs in
//! the book service, which owns configuration, secrets and network consent.
use crate::{
    app_error_envelope, diagnostics,
    output::{with_request_id, RequestId},
    Daemon,
};
use kassiber_ai::executor::{JobReply, JobStep};
use kassiber_envelope::{dict, get, s, success, AppError};
use kassiber_pyjson::Value;
use kassiber_runtime::store::{Book, BookContext, ConnectionReply, FinishRead};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub(crate) const CANCEL: &str = "ui.connections.exchange.cancel";

pub const KINDS: &[&str] = &[
    "ui.connections.sources",
    "ui.connections.btcpay.key_guide",
    "ui.connections.btcpay.test",
    "ui.btcpay.provenance.sync",
    "ui.connections.btcpay.discover",
    "ui.connections.btcpay.create",
    // Rust only: links an existing wallet to a BTCPay store (`wallets
    // attach-btcpay`); not an AI tool.
    "ui.connections.btcpay.attach",
    "ui.connections.btcpay.detach",
    "ui.connections.bullbitcoin_wallet.create",
    // Rust only (docs/reference/exchange-desktop.md); never AI tools.
    "ui.connections.exchange.status",
    "ui.connections.exchange.test",
    "ui.connections.exchange.preview",
    CANCEL,
    "ui.connections.exchange.create",
    "ui.connections.exchange.sync",
    // The one Coinos setup (docs/reference/coinos.md#desktop-setup); Rust
    // only, never AI tools.
    "ui.connections.coinos.key_guide",
    "ui.connections.coinos.test",
    "ui.connections.coinos.discover",
    "ui.connections.coinos.create",
];

pub fn execute(book: &mut dyn Book, kind: &str, args: &Value) -> Result<Value, AppError> {
    match kind {
        // `_connections_sources_payload()` takes no arguments at all.
        "ui.connections.sources" => Ok(kassiber_wallets::connections::sources()),
        _ => book.service(kind, args),
    }
}

/// Only setup reads have no save or publication to finish when dismissed.
fn setup_read(kind: &str) -> bool {
    matches!(
        kind,
        "ui.connections.exchange.test"
            | "ui.connections.exchange.preview"
            | "ui.connections.coinos.test"
            | "ui.connections.coinos.discover"
    )
}

pub(crate) fn can_read(kind: &str) -> bool {
    setup_read(kind)
        || matches!(
            kind,
            "ui.connections.exchange.create"
                | "ui.connections.exchange.sync"
                | "ui.connections.coinos.create"
                | crate::rates::HISTORY_FETCH
        )
}

pub(crate) struct Reading {
    id: std::thread::ThreadId,
    kind: String,
    request: RequestId,
    key: Option<String>,
    started: std::time::Instant,
    progress: Option<Progress>,
    /// Kassiber started it, so the app may end it like a setup's read.
    unattended: bool,
}

struct Progress {
    read: kassiber_wallets::file_import::exchange_api::ExchangeProgress,
    checked: std::time::Instant,
    last: (u64, u64),
}

impl Reading {
    /// Sample the latest counters on the existing worker poll. Never queue
    /// individual pages or relay provider text to desktop clients.
    fn progress(&mut self) -> Option<Value> {
        let progress = self.progress.as_mut()?;
        if progress.checked.elapsed() < std::time::Duration::from_secs(1) {
            return None;
        }
        progress.checked = std::time::Instant::now();
        let (requests, wait) = progress.read.snapshot();
        if requests == 0 || (requests, wait) == progress.last {
            return None;
        }
        progress.last = (requests, wait);
        let data = dict([
            ("requests", Value::Int(requests.into())),
            ("wait_seconds", Value::Int(wait.into())),
        ]);
        Some(with_request_id(
            success(&format!("{}.progress", self.kind), data),
            &self.request,
        ))
    }
}

/// A price download an assistant call started and asks for every moment.
pub(crate) struct Awaited {
    id: u64,
    worker: std::thread::ThreadId,
    pub(crate) asked: std::time::Instant,
    stopped: bool,
}
impl Awaited {
    /// Its call ended without an answer, as when the book changed under it.
    /// Long enough that a busy request loop never looks like that.
    fn abandoned(&self) -> bool {
        self.stopped || self.asked.elapsed() > std::time::Duration::from_secs(300)
    }
}

impl Daemon {
    /// Ends every assistant download when the book it is for closes or changes.
    fn end_assistant_prices(&mut self) {
        for read in std::mem::take(&mut self.assistant_prices) {
            if let Some(book) = self.book.as_mut() {
                let _ = book.finish_connection(read.worker, FinishRead::Cancel);
            }
        }
    }

    /// Stops downloads nobody waits for any more, and forgets them once their
    /// worker is done. What they read is never stored.
    fn drop_abandoned_prices(&mut self) {
        let Some(book) = self.book.as_mut() else {
            self.assistant_prices.clear();
            return;
        };
        self.assistant_prices.retain(|read| {
            if !read.abandoned() {
                return true;
            }
            let reason = AppError::new("cancelled", "The price download was cancelled");
            book.interrupt_connection(read.worker, reason);
            book.finish_connection(read.worker, FinishRead::Poll)
                .is_none()
        });
    }

    /// A closed setup can withdraw only its own still-running request, and the
    /// app a sync or a price download it started by itself. The user's own sync
    /// goes on.
    /// No cancellation is retained for a future request reusing this id.
    pub(crate) fn cancel_setup_read(&mut self, args: Option<&Value>) -> Result<Value, AppError> {
        let empty = dict::<&str>([]);
        let args = crate::services::arguments(args, &empty)?;
        let target = get(args, "target_request_id");
        if !matches!(args, Value::Dict(fields) if fields.len() == 1)
            || !matches!(target, Some(Value::Str(id)) if id.as_str().is_some_and(|id| !id.trim().is_empty()))
        {
            return Err(AppError::new(
                "validation",
                "Pass only the active setup's target_request_id",
            ));
        }
        let mut jobs = self
            .connection_reads
            .iter()
            .filter(|job| matches!(&job.request, RequestId::Value(id) if Some(id) == target));
        let job = jobs.next();
        let running = match job {
            Some(job)
                if (setup_read(&job.kind)
                    || job.unattended
                    || job.kind == crate::rates::HISTORY_FETCH)
                    && jobs.next().is_none() =>
            {
                let id = job.id;
                self.book_mut()?.interrupt_connection(
                    id,
                    AppError::new("cancelled", "The connection check was cancelled"),
                );
                true
            }
            _ => false,
        };
        Ok(dict([("cancelled", Value::Bool(running))]))
    }

    /// Starts the price download of an assistant call, or asks for the answer
    /// of the one it started. The worker is the desktop's own; only the
    /// waiting differs.
    pub(crate) fn assistant_prices(&mut self, step: JobStep<'_>) -> Result<JobReply, AppError> {
        let cancelled = || AppError::new("cancelled", "The price download was cancelled");
        let args = match step {
            JobStep::Start(args) => args,
            JobStep::Stop(id) => {
                let known = self.assistant_prices.iter_mut();
                if let Some(read) = known.into_iter().find(|read| read.id == id) {
                    read.stopped = true;
                    self.drop_abandoned_prices();
                }
                return Err(cancelled());
            }
            JobStep::Ask(id) => {
                let known = self.assistant_prices.iter().position(|read| read.id == id);
                let Some(at) = known else {
                    return Err(cancelled());
                };
                self.assistant_prices[at].asked = std::time::Instant::now();
                let worker = self.assistant_prices[at].worker;
                let answer = self.book_mut()?.finish_connection(worker, FinishRead::Poll);
                return match answer {
                    None => Ok(JobReply::Running(id)),
                    Some(answer) => {
                        self.assistant_prices.remove(at);
                        answer.map(JobReply::Ready)
                    }
                };
            }
        };
        self.drop_abandoned_prices();
        let awaited = self.assistant_prices.iter();
        if awaited.filter(|read| !read.abandoned()).count() >= 4 {
            return Err(AppError::new(
                "project_operation_in_progress",
                "Several price downloads are already running",
            )
            .retryable(true));
        }
        let reply = self
            .book_mut()?
            .connection_request(crate::rates::HISTORY_FETCH, args, None)?;
        Ok(match reply {
            ConnectionReply::Ready(data) => JobReply::Ready(data),
            ConnectionReply::Reading(worker, _) => {
                self.assistant_prices_started += 1;
                let id = self.assistant_prices_started;
                self.assistant_prices.push(Awaited {
                    id,
                    worker,
                    asked: std::time::Instant::now(),
                    stopped: false,
                });
                JobReply::Running(id)
            }
        })
    }

    pub(crate) fn interrupt_offline_reads(&mut self) {
        if let Some(book) = self.book.as_mut() {
            let reads = self.connection_reads.iter().map(|job| job.id);
            for id in reads.chain(self.assistant_prices.iter().map(|read| read.worker)) {
                book.interrupt_connection(id, kassiber_net::Error::Offline.app_error());
            }
        }
    }

    pub(crate) fn connection_request(
        &mut self,
        kind: &str,
        args: Option<&Value>,
        request: &Value,
        expected: Option<&BookContext>,
    ) -> Result<Option<Value>, AppError> {
        let empty = dict::<&str>([]);
        let args = crate::services::arguments(args, &empty)?;
        // Saving a key or importing a local file does not consume a read slot.
        let needs_slot = match kind {
            "ui.connections.exchange.create" => get(args, "preview_token").is_some(),
            "ui.connections.coinos.create" => {
                get(args, "token").is_some() && get(args, "sync") == Some(&Value::Bool(true))
            }
            "ui.connections.coinos.discover" => get(args, "token").is_some(),
            _ => true,
        };
        if needs_slot && self.connection_reads.len() >= 8 {
            return Err(AppError::new(
                "project_operation_in_progress",
                "Several downloads are already running",
            )
            .retryable(true));
        }
        let started = std::time::Instant::now();
        let reply = self.book_mut()?.connection_request(kind, args, expected)?;
        let id = RequestId::of(request);
        match reply {
            ConnectionReply::Ready(data) => Ok(Some(with_request_id(success(kind, data), &id))),
            ConnectionReply::Reading(worker, read) => {
                let report = get(request, "report_progress") == Some(&Value::Bool(true))
                    && matches!(&id, RequestId::Value(Value::Str(s)) if s.as_str().is_some_and(|id| !id.is_empty()));
                self.connection_reads.push(Reading {
                    id: worker,
                    kind: kind.to_owned(),
                    request: id,
                    key: diagnostics::request_key(request),
                    started,
                    unattended: get(args, "unattended") == Some(&Value::Bool(true)),
                    progress: report.then_some(Progress {
                        read,
                        checked: started,
                        last: (0, 0),
                    }),
                });
                Ok(None)
            }
        }
    }

    /// The main thread is the sole publisher and the sole owner of the
    /// book. Finish each accepted request exactly once, also on a lock.
    pub(crate) fn finish_connections(&mut self, mode: FinishRead) -> Result<(), AppError> {
        if mode == FinishRead::Cancel {
            self.end_assistant_prices();
        } else {
            self.drop_abandoned_prices();
        }
        let mut closed = false;
        let mut i = 0;
        while i < self.connection_reads.len() {
            let id = self.connection_reads[i].id;
            let response = catch_unwind(AssertUnwindSafe(|| {
                self.book.as_mut().map_or_else(
                    || Some(Err(AppError::new("cancelled", "The book was closed"))),
                    |book| book.finish_connection(id, mode),
                )
            }))
            .unwrap_or_else(|_| {
                Some(Err(AppError::new(
                    "internal_error",
                    "The exchange read failed",
                )))
            });
            let Some(answer) = response else {
                if let Some(record) = self.connection_reads[i].progress() {
                    closed |= self.write(&record).is_err();
                }
                i += 1;
                continue;
            };
            let job = self.connection_reads.remove(i);
            let kind = diagnostics::kind_field(Some(&s(job.kind.as_str())));
            let (record, level, event, extra) = match answer {
                Ok(data) => (
                    with_request_id(success(&job.kind, data), &job.request),
                    "debug",
                    "request finished",
                    ("response_kind", kind.clone()),
                ),
                Err(error) => {
                    self.rollback();
                    (
                        app_error_envelope(&error, &job.request, Some(&job.kind)),
                        "warning",
                        "request failed",
                        (
                            "error_code",
                            diagnostics::kind_field(Some(&s(error.code.as_str()))),
                        ),
                    )
                }
            };
            self.log_ring.append(
                level,
                line!(),
                event,
                vec![
                    ("kind", kind),
                    ("duration_ms", diagnostics::duration_field(job.started)),
                    extra,
                ],
                job.key.as_deref(),
            );
            self.remember_egress_backends();
            closed |= self.write(&record).is_err();
        }
        if closed {
            Err(AppError::new("cancelled", "Exchange output closed"))
        } else {
            Ok(())
        }
    }
}
