//! Large Overview replies stay pending while a single worker builds their display data.
//! The daemon reader remains free to handle control messages, and the UI only polls.
//! A book reset drops the receiving end and cancels work between stages.

use super::{App, Snapshot, Value, Wake};
use crate::overview::{grid::model::WidgetId, holdings_model};
use crate::{chart, i18n};
use std::sync::{Arc, Weak, mpsc};

const MIN_ROWS: usize = 512;

pub(super) struct Prepared {
    pub snapshot: Result<Snapshot, String>,
    pub chart: Option<chart::PreparedChart>,
}

pub(super) struct Job {
    envelope: Value,
    lang: i18n::Lang,
    chart_spec: Option<chart::ChartPrepare>,
    flows: Option<(i32, u32)>,
    live: Weak<()>,
    answer: mpsc::Sender<(Value, Box<Prepared>)>,
    wake: Option<Wake>,
}

impl Job {
    fn build(&self) -> Option<Prepared> {
        self.live.upgrade()?;
        i18n::set_lang(self.lang);
        let snapshot = Snapshot::parse(&self.envelope["data"]);
        let mut chart = None;
        if let Ok(s) = &snapshot {
            self.live.upgrade()?;
            if let Some(spec) = self.chart_spec {
                chart = Some(spec.prepare(s, &self.live)?);
            }
            self.live.upgrade()?;
            if let Some(month) = self.flows {
                drop(holdings_model::flows_for_month(s, month));
            }
            self.live.upgrade()?;
            s.search
                .get_or_init(|| crate::shell::search::TransactionIndex::new(s));
        }
        Some(Prepared { snapshot, chart })
    }

    fn run(self) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.build()));
        let prepared = match result {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(_) => Prepared {
                snapshot: Err("snapshot processing failed".into()),
                chart: None,
            },
        };
        if self
            .answer
            .send((self.envelope, Box::new(prepared)))
            .is_ok()
            && let Some(wake) = self.wake
        {
            // A panicking waker must never kill the overview worker thread.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
        }
    }
}

struct Pending {
    id: String,
    elapsed: std::time::Duration,
    _live: Arc<()>,
    answer: mpsc::Receiver<(Value, Box<Prepared>)>,
}

pub(super) enum Work {
    Prepare(Job),
    // Destruction of the previous JSON and thousands of owned strings also costs a frame.
    Retire(Box<dyn Send>),
}

const QUEUE_CAPACITY: usize = 8;

#[derive(Default)]
pub(super) struct Worker {
    pub wake: Option<Wake>,
    queue: Option<mpsc::SyncSender<Work>>,
    thread: Option<std::thread::JoinHandle<()>>,
    pending: Option<Pending>,
}

impl Worker {
    pub fn waiting(&self, id: &str) -> bool {
        self.pending.as_ref().is_some_and(|p| p.id == id)
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Only locking waits for disposal. Closing the sender alone would let the
    /// worker retain queued book data until it finishes draining the channel.
    pub fn stop(&mut self) {
        self.pending = None;
        self.queue = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    pub(super) fn start(&mut self) -> Option<&mpsc::SyncSender<Work>> {
        if self.queue.is_none() {
            let (send, recv) = mpsc::sync_channel(QUEUE_CAPACITY);
            let thread = std::thread::Builder::new()
                .name("overview".into())
                .spawn(move || {
                    while let Ok(work) = recv.recv() {
                        match work {
                            Work::Prepare(job) => job.run(),
                            Work::Retire(old) => {
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                    move || drop(old),
                                ));
                            }
                        }
                    }
                })
                .ok()?;
            self.thread = Some(thread);
            self.queue = Some(send);
        }
        self.queue.as_ref()
    }

    /// A small refresh need not start a worker just to drop the previous reply.
    /// Book switches explicitly start one before handing over the old book.
    pub fn retire(&mut self, old: impl Send + 'static) {
        if let Some(queue) = &self.queue {
            // A full or disconnected queue drops locally without blocking on the channel.
            let _ = queue.try_send(Work::Retire(Box::new(old)));
        }
    }
}

impl App {
    /// Called only for an in-order successful overview answer. On resource pressure
    /// return the original envelope to the synchronous path without losing the reply.
    pub(super) fn prepare_overview(
        &mut self,
        elapsed: std::time::Duration,
        id: &str,
        envelope: &mut Value,
    ) -> bool {
        let data = &envelope["data"];
        if !["activityTxs", "txs", "portfolioSeries"]
            .iter()
            .any(|k| data[*k].as_array().is_some_and(|v| v.len() >= MIN_ROWS))
            || self.worker.pending.is_some()
        {
            return false;
        }
        let (send, answer) = mpsc::channel();
        let live = Arc::new(());
        let wake = self.worker.wake.clone();
        let mut job = Job {
            envelope: envelope.take(),
            lang: self.prefs.lang,
            chart_spec: self
                .chart
                .prepare_spec(self.ov.layout.contains(WidgetId::Chart)),
            flows: self.ov.layout.contains(WidgetId::Flows).then(|| {
                holdings_model::local_month(
                    self.ov.now_override.unwrap_or_else(crate::format::now_secs),
                )
            }),
            live: Arc::downgrade(&live),
            answer: send,
            wake,
        };
        // A worker can exit after sending its last reply. In that case the
        // pending receiver never sees an error. Recreate the queue once.
        for _ in 0..2 {
            let Some(queue) = self.worker.start() else {
                break;
            };
            match queue.try_send(Work::Prepare(job)) {
                Ok(()) => {
                    self.worker.pending = Some(Pending {
                        id: id.into(),
                        elapsed,
                        _live: live,
                        answer,
                    });
                    return true;
                }
                Err(mpsc::TrySendError::Disconnected(Work::Prepare(returned))) => {
                    self.worker.queue = None;
                    job = returned;
                }
                Err(mpsc::TrySendError::Full(Work::Prepare(returned))) => {
                    job = returned;
                    break;
                }
                _ => unreachable!(),
            };
        }
        *envelope = job.envelope;
        false
    }

    pub(super) fn poll_overview(&mut self) -> bool {
        let Some(p) = &self.worker.pending else {
            return false;
        };
        let result = p.answer.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return false;
        }
        let p = self.worker.pending.take().unwrap();
        match result {
            Ok((env, prepared)) => self.route_answer(0, p.id, env, Some((prepared, p.elapsed))),
            Err(_) => {
                self.worker.queue = None;
                let error = crate::daemon::DaemonError::new(
                    "overview_failed",
                    "Snapshot processing failed",
                );
                self.on_record(0, p.id.clone(), error.envelope(&p.id));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Phase;
    use crate::app::tests::{answer, inject, quiet_app};
    use serde_json::json;
    use std::time::Duration;

    const KIND: &str = "ui.overview.snapshot";

    fn large(app: &mut App) -> (String, mpsc::Receiver<()>) {
        let (wake, ready) = mpsc::channel();
        app.set_waker(Arc::new(move || {
            let _ = wake.send(());
        }));
        let id = inject(app, KIND, "app.overview");
        let rows = vec![
            json!({"id":"old", "date":"2026-03-01", "amountSat":100, "balanceBtc":1});
            MIN_ROWS
        ];
        answer(app, &id, KIND, json!({"priceEur": 1, "activityTxs":rows}));
        (id, ready)
    }

    #[test]
    fn disconnected_idle_worker_restarts_for_the_same_reply() {
        let mut app = quiet_app();
        let (send, recv) = mpsc::sync_channel(2);
        drop(recv);
        app.worker.queue = Some(send);
        let (id, ready) = large(&mut app);
        app.pump();
        assert!(app.worker.waiting(&id));
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.snapshot().unwrap().activity_txs.len(), MIN_ROWS);
        assert!(!app.worker.waiting(&id));
    }

    #[test]
    fn preparing_keeps_tag_order_and_survives_a_later_daemon_exit() {
        let mut app = quiet_app();
        let (first, ready) = large(&mut app);
        app.meta.get_mut(&first).unwrap().pgen = 7;
        let second = inject(&mut app, KIND, "app.overview");
        answer(&mut app, &second, KIND, json!({"priceEur": 2}));
        app.pump();
        assert!(app.worker.waiting(&first));
        assert!(app.parked.contains_key(&second));
        app.fail_gen(7, &crate::daemon::DaemonError::new("daemon_exited", "test"));
        assert!(app.pending.contains_key(&first));
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.snapshot().unwrap().price_eur, 2.);
        assert_eq!(app.read(KIND).unwrap()["priceEur"], 2);
        assert!(app.parked.is_empty());
    }

    #[test]
    fn reset_discards_even_a_completed_but_unpolled_snapshot() {
        let mut app = quiet_app();
        let (id, ready) = large(&mut app);
        app.pump();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.reset_book_state();
        app.pump();
        assert!(!app.worker.waiting(&id));
        assert!(app.snapshot().is_none());
        assert!(app.read(KIND).is_none());
        assert!(!app.orphaned.contains_key(&id));
    }

    #[test]
    fn prepared_data_and_raw_reply_wait_for_the_same_revision_barrier() {
        let mut app = quiet_app();
        app.cycle.phase = Phase::Refetch;
        app.cycle.holding = true;
        let (_, ready) = large(&mut app);
        app.pump();
        assert_eq!(app.cycle.phase, Phase::Refetch);
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.cycle.phase, Phase::EndRev);
        assert!(app.snapshot().is_none());
        assert!(app.read(KIND).is_none());
        app.release_cycle();
        assert_eq!(app.snapshot().unwrap().price_eur, 1.);
        assert!(app.snapshot().unwrap().search.get().is_some());
        assert_eq!(app.read(KIND).unwrap()["priceEur"], 1);
    }

    #[test]
    fn expanded_chart_is_prepared_during_refresh_when_open() {
        let mut app = quiet_app();
        app.chart.expanded = true;
        let (_, ready) = large(&mut app);
        app.pump();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        let snap = app.snapshot().unwrap();
        assert!(
            app.chart.has_prepared_geo(snap, chart::View::Compact),
            "compact chart geometry prepared on worker"
        );
        assert!(
            app.chart.has_prepared_geo(snap, chart::View::Expanded),
            "expanded chart geometry prepared on worker while expanded dialog is open"
        );
    }

    #[test]
    fn worker_survives_panicking_wake_and_retire_drop() {
        struct PanicOnDrop;
        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                panic!("synthetic retire drop panic");
            }
        }

        let mut app = quiet_app();
        // First job wakes with a panicking waker.
        let (seen_wake, wake_rx) = mpsc::channel();
        app.set_waker(Arc::new(move || {
            let _ = seen_wake.send(());
            panic!("synthetic wake panic");
        }));
        let first = inject(&mut app, KIND, "app.overview");
        let rows = vec![
            json!({"id":"old", "date":"2026-03-01", "amountSat":100, "balanceBtc":1});
            MIN_ROWS
        ];
        answer(
            &mut app,
            &first,
            KIND,
            json!({"priceEur": 10, "activityTxs": rows}),
        );
        app.pump();
        wake_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.snapshot().unwrap().price_eur, 10.0);

        // Next retire a panicking Drop payload on the same worker.
        app.worker.retire(PanicOnDrop);

        // Worker must remain alive and serve another large overview reply cleanly.
        let (second, ready) = large(&mut app);
        app.pump();
        assert!(app.worker.waiting(&second));
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.snapshot().unwrap().price_eur, 1.0);
    }

    #[test]
    fn book_switch_cancels_in_flight_work_retires_old_state_and_serves_next_book() {
        let mut app = quiet_app();
        let (first, ready1) = large(&mut app);
        app.pump();
        ready1.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.snapshot().unwrap().price_eur, 1.0);

        // Start a second refresh on book 1, then immediately switch books via begin_book_session.
        let (stale, _ready_stale) = large(&mut app);
        app.pump();
        assert!(app.worker.waiting(&stale));
        app.begin_book_session();
        assert!(!app.worker.waiting(&stale));
        assert!(app.snapshot().is_none());
        assert!(app.read(KIND).is_none());

        // New book loads cleanly on the same worker without hitting channel-full fallback.
        let (wake, ready2) = mpsc::channel();
        app.set_waker(Arc::new(move || {
            let _ = wake.send(());
        }));
        let next_id = inject(&mut app, KIND, "app.overview");
        let rows = vec![
            json!({"id":"new", "date":"2026-04-01", "amountSat":200, "balanceBtc":2});
            MIN_ROWS
        ];
        answer(
            &mut app,
            &next_id,
            KIND,
            json!({"priceEur": 42, "activityTxs": rows}),
        );
        app.pump();
        assert!(app.worker.waiting(&next_id));
        ready2.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert_eq!(app.snapshot().unwrap().price_eur, 42.0);
        let _ = first;
    }

    #[test]
    fn lock_session_clears_book_state_immediately_and_stops_worker() {
        let mut app = quiet_app();
        let (_, ready) = large(&mut app);
        app.pump();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        app.pump();
        assert!(app.snapshot().is_some());
        assert!(app.worker.queue.is_some());

        let retired = Arc::new(());
        app.worker.retire(Arc::clone(&retired));
        app.lock_session(false);
        assert!(app.locked);
        assert!(app.snapshot().is_none());
        assert!(app.read(KIND).is_none());
        assert!(app.worker.queue.is_none());
        assert!(app.worker.thread.is_none());
        assert_eq!(Arc::strong_count(&retired), 1);
        assert!(app.worker.pending.is_none());
    }
}
