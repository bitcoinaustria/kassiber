//! Local journal maintenance after a book refresh and on entry to a report.
//! The daemon owns freshness and processing. Never run wallet/rate sync or
//! transfer pairing here, even if a normal title-bar refresh would do both.

use super::{App, Phase, Reply, Ticket};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Automatic {
    check: Option<Check>,
    // Keep reports waiting through the post-commit refresh, including queued passes.
    running: bool,
    // A manual request can start during the previous automatic refresh.
    pub(super) owns_request: bool,
    attempted: Option<Inputs>,
    /// The state of the book a recalculation was last looked at for, by itself.
    looked: Option<u64>,
    /// Not before this, after the user wanted something else.
    from: f64,
}

/// Seconds after the user's change ended a recalculation.
const AGAIN: f64 = 2.0;

struct Check {
    ticket: Ticket,
    scope: Value,
    inputs: Option<Inputs>,
}

#[derive(PartialEq)]
struct Inputs {
    version: i64,
    transactions: i64,
}

fn allowed(status: &Value, scope: &Value) -> bool {
    status["profile"]["id"] == scope["profile_id"]
        && status["policy"]["source_classes"]["journals"] == true
        && status["sources"].as_array().is_some_and(|sources| {
            !sources.iter().any(|s| {
                s["source_type"] == "journals" && (s["paused"] == true || s["status"] == "paused")
            })
        })
        && status["jobs"].as_array().is_some_and(|jobs| {
            !jobs
                .iter()
                .any(|j| j["job_type"] == "journal_refresh" || j["status"] == "running")
        })
}

/// A scripted run changes no book unless it opts in.
fn own_accord() -> bool {
    crate::txdetail::graph::auto::allowed_here()
}

impl App {
    pub(crate) fn retry_journals(&mut self) {
        use crate::shell::maint::JournalRetry;
        match self.shell.journals_failed.as_ref().map(|(_, retry)| *retry) {
            Some(JournalRetry::Automatic) => {
                if self.journal_slot_free() && self.start_journal_processing(false, true) {
                    self.journals.running = true;
                }
            }
            Some(JournalRetry::Manual { auto_pair }) => self.process_journals_with(auto_pair),
            None => {}
        }
    }

    pub(crate) fn automatic_journals(&self) -> bool {
        self.journals.owns_request
    }

    /// An automatic recalculation ended for something the user did. Nobody has to hear of it.
    pub(crate) fn journals_yielded(&self, error: &serde_json::Value) -> bool {
        self.automatic_journals() && error["code"] == "cancelled"
    }

    pub(crate) fn journals_updating(&self) -> bool {
        self.journals.check.is_some() || self.journals.running || self.busy.processing
    }

    /// Every frame: figures that are out of date are recalculated by themselves, wherever the
    /// user is, once per state of the book. It is local, pages stay readable beside it, and any
    /// change the user makes goes first.
    pub(crate) fn poll_journals(&mut self, tx: &mut rune::Tx) -> bool {
        if !self.journals_stale()
            || !own_accord()
            || self.demo.active.is_some()
            || self.journals.looked == Some(self.book_generation)
        {
            return false;
        }
        if self.clock < self.journals.from {
            tx.wake_after(std::time::Duration::from_secs_f64(
                self.journals.from - self.clock,
            ));
            return false;
        }
        if !self.pending.is_empty() || !self.check_report_journals() {
            return false;
        }
        self.journals.looked = Some(self.book_generation);
        true
    }

    fn journals_stale(&self) -> bool {
        self.badges
            .as_ref()
            .is_some_and(|b| b.journals_needs_processing)
    }

    /// The figures are up to date and nothing is about to change them.
    pub(crate) fn journals_settled(&self) -> bool {
        !self.journals_stale() && !self.journals_updating() && self.cycle.phase == Phase::Idle
    }

    /// Out-of-date figures Kassiber cannot bring up to date by itself: the last look did not
    /// help, or it may not start one.
    pub(crate) fn journals_need_user(&self) -> bool {
        self.journals_stale()
            && !self.journals_updating()
            && (!own_accord()
                || self.demo.active.is_some()
                || self.journals.looked == Some(self.book_generation))
    }

    #[cfg(test)]
    pub(crate) fn journals_looked(&mut self) {
        self.journals.looked = Some(self.book_generation);
    }

    #[cfg(test)]
    pub(crate) fn set_automatic_journals(&mut self, automatic: bool) {
        self.journals.owns_request = automatic;
    }

    /// Out-of-date figures Kassiber is taking care of: nothing to do, so nothing to warn about.
    pub(crate) fn journals_in_hand(&self) -> bool {
        self.journals_stale() && !self.journals_need_user()
    }

    /// The user wanted something else first. That is no failure: it starts again.
    pub(crate) fn journals_gave_way(&mut self) {
        self.journals.attempted = None;
        self.journals.looked = None;
        self.journals.from = self.clock + AGAIN;
    }

    fn journal_slot_free(&self) -> bool {
        !self.locked
            && !self.switching()
            && self.cycle.phase == Phase::Idle
            && !self.busy.processing
            && !self.busy.syncing
            && !self.busy.rate_refresh
            && !crate::custody::updating(self)
            && !self.review.rv.refresh_pending
    }

    // Only the final set of badges from a book refresh can schedule a rebuild.
    // Initial shell reads, redraws and arbitrary requests for badges cannot.
    pub(super) fn after_journal_inputs(&mut self, allow_rebuild: bool) {
        if self.busy.processing {
            return;
        }
        self.journals.running = false;
        self.journals.owns_request = false;
        if self.journals.check.take().is_some() {
            self.reports.report.defer_journal_entry();
        }
        if self
            .badges
            .as_ref()
            .is_some_and(|b| b.journals_needs_processing)
        {
            // After the user's change, `poll_journals` waits a moment for the next one.
            if allow_rebuild && self.clock >= self.journals.from {
                self.check_report_journals();
            }
        } else if self.badges.is_some() {
            self.journals.attempted = None;
        }
    }

    pub(crate) fn check_report_journals(&mut self) -> bool {
        if self.journals.check.is_some() || self.journals.running {
            return true;
        }
        if !self.journal_slot_free() {
            return false;
        }
        let scope = self.expected_scope();
        if !["workspace_id", "profile_id"]
            .iter()
            .all(|k| scope[*k].as_str().is_some_and(|id| !id.trim().is_empty()))
        {
            return false;
        }
        let ticket = self.send_ticket("ui.workspace.health", Value::Null, "app.journal_health");
        self.journals.check = Some(Check {
            ticket,
            scope,
            inputs: None,
        });
        true
    }

    pub(super) fn journal_check_reply(&mut self, tag: &str, r: &Reply) {
        let Some(check) = self.journals.check.take() else {
            return;
        };
        if !check.ticket.answers(self) {
            self.journals.check = Some(check);
            return;
        }
        if !self.journal_slot_free() || check.scope != self.expected_scope() {
            self.reports.report.defer_journal_entry();
            return;
        }
        if r.error.is_some() {
            return;
        }
        let data = &r.data;
        if tag == "app.journal_health" {
            let journals = &data["journals"];
            if data["workspace"]["id"] != check.scope["workspace_id"]
                || data["profile"]["id"] != check.scope["profile_id"]
                || journals["needs_processing"] != true
            {
                return;
            }
            let (Some(version), Some(transactions)) = (
                journals["journal_input_version"].as_i64(),
                journals["active_transaction_count"].as_i64(),
            ) else {
                return;
            };
            let inputs = Inputs {
                version,
                transactions,
            };
            if self.journals.attempted.as_ref() == Some(&inputs) {
                return;
            }
            let ticket = self.send_ticket("ui.freshness.status", Value::Null, "app.journal_policy");
            self.journals.check = Some(Check {
                ticket,
                scope: check.scope,
                inputs: Some(inputs),
            });
        } else if check.inputs.is_some()
            && allowed(data, &check.scope)
            && self.start_journal_processing(false, true)
        {
            // Remember even a failed attempt. Its own refresh must never start a retry loop.
            self.journals.attempted = check.inputs;
            self.journals.running = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, drop_answers, inject, quiet_app};
    use serde_json::json;

    fn book() -> App {
        let mut a = quiet_app();
        let kind = "ui.profiles.snapshot";
        let id = inject(&mut a, kind, "app.profiles");
        answer(
            &mut a,
            &id,
            kind,
            json!({"activeWorkspaceId":"w", "activeProfileId":"p"}),
        );
        a.pump();
        a.sent.clear();
        a
    }

    fn pending(a: &mut App, kind: &str) -> String {
        drop_answers(a);
        a.pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .expect("pending request")
            .0
            .clone()
    }

    fn respond(a: &mut App, kind: &str, data: Value) {
        let id = pending(a, kind);
        answer(a, &id, kind, data);
        a.pump();
    }

    fn health(version: i64) -> Value {
        json!({"workspace":{"id":"w"},"profile":{"id":"p"},"journals":{
            "needs_processing":true, "journal_input_version":version, "active_transaction_count":20
        }})
    }

    fn policy() -> Value {
        json!({"profile":{"id":"p"}, "policy":{"background_enabled":false,
            "source_classes":{"journals":true}}, "jobs":[], "sources":[]})
    }

    #[test]
    fn report_checks_once_and_only_rebuilds_local_journals() {
        let mut a = book();
        a.check_report_journals();
        a.check_report_journals();
        assert!(a.journals_updating());
        respond(&mut a, "ui.workspace.health", health(4));
        respond(&mut a, "ui.freshness.status", policy());
        a.check_report_journals();
        assert!(a.automatic_journals() && a.busy.processing);
        assert_eq!(
            a.sent,
            [
                ("ui.workspace.health".into(), Value::Null),
                ("ui.freshness.status".into(), Value::Null),
                (
                    "ui.journals.process".into(),
                    json!({"auto_pair":false,"automatic":true,
                "expected_scope":{"workspace_id":"w","profile_id":"p"}})
                ),
            ]
        );
        respond(&mut a, "ui.journals.process", json!({"quarantined":0}));
        assert!(!a.busy.processing && a.journals_updating());
        assert!(a.toasts.is_empty());
        assert_eq!(a.cycle.phase, Phase::StartRev);
        a.release_cycle();
        assert!(!a.journals_updating());
    }

    fn stale_book() -> App {
        let mut a = book();
        a.badges = Some(crate::model::Badges {
            journals_needs_processing: true,
            ..Default::default()
        });
        a
    }

    #[test]
    fn an_outdated_book_is_recalculated_without_a_page_asking() {
        let mut a = stale_book();
        let tx = &mut rune::Tx::default();
        let read = a.send_ticket("ui.loans.list", json!({}), "loans.list");
        assert!(!a.poll_journals(tx), "the page's own reads go first");
        respond(&mut a, "ui.loans.list", json!({}));
        drop(read);
        assert!(!a.journals_need_user(), "nothing to tell yet");
        assert!(a.poll_journals(tx));
        respond(&mut a, "ui.workspace.health", health(4));
        respond(&mut a, "ui.freshness.status", policy());
        assert!(a.automatic_journals() && a.busy.processing);

        // The user's own change ends it: no error, and it starts again.
        let id = pending(&mut a, "ui.journals.process");
        answer_error(&mut a, &id, json!({"code":"cancelled","message":"Stopped"}));
        a.pump();
        assert!(a.toasts.is_empty() && a.shell.journals_failed.is_none());
        a.release_cycle();
        a.pending.clear();
        assert!(!a.journals_need_user() && !a.poll_journals(tx));
        a.clock += AGAIN;
        assert!(a.poll_journals(tx));
        respond(&mut a, "ui.workspace.health", health(4));
        assert_eq!(a.sent.last().unwrap().0, "ui.freshness.status");
    }

    #[test]
    fn a_recalculation_that_may_not_run_is_told_once_and_not_repeated() {
        let mut a = stale_book();
        let tx = &mut rune::Tx::default();
        assert!(a.poll_journals(tx));
        respond(&mut a, "ui.workspace.health", health(4));
        let mut off = policy();
        off["policy"]["source_classes"]["journals"] = json!(false);
        respond(&mut a, "ui.freshness.status", off);
        assert!(a.journals_need_user());
        let sent = a.sent.len();
        assert!(!a.poll_journals(tx));
        assert_eq!(a.sent.len(), sent);
    }

    #[test]
    fn a_manual_request_during_follow_up_keeps_its_success_notice() {
        let mut a = book();
        a.check_report_journals();
        respond(&mut a, "ui.workspace.health", health(4));
        respond(&mut a, "ui.freshness.status", policy());
        respond(&mut a, "ui.journals.process", json!({"quarantined":0}));
        assert!(a.journals_updating() && a.toasts.is_empty());
        a.process_journals();
        assert!(!a.automatic_journals());
        respond(&mut a, "ui.journals.process", json!({"quarantined":0}));
        assert!(!a.toasts.is_empty());
        assert!(a.journals_updating());
    }

    #[test]
    fn automatic_rebuild_without_pairing_preserves_the_import_retry() {
        for failed in [false, true] {
            let mut a = book();
            crate::shell::maint::record_journal_step(
                &mut a,
                &json!({"status":"failed","error":{"message":"Busy"}}),
            );
            a.check_report_journals();
            respond(&mut a, "ui.workspace.health", health(4));
            respond(&mut a, "ui.freshness.status", policy());
            assert!(a.automatic_journals() && !a.shell.run.journals_auto_pair);
            if failed {
                let id = pending(&mut a, "ui.journals.process");
                answer_error(&mut a, &id, json!({"code":"busy","message":"Busy"}));
                a.pump();
            } else {
                respond(&mut a, "ui.journals.process", json!({"quarantined":0}));
            }
            a.release_cycle();
            a.retry_journals();
            assert!(a.busy.processing && a.shell.run.journals_auto_pair);
            assert!(!a.automatic_journals());
        }
    }

    #[test]
    fn skipped_pairing_keeps_the_import_retry_and_warning_until_pairing_finishes() {
        use crate::app::ToastTone;
        use crate::shell::maint::record_journal_step;

        let mut a = book();
        record_journal_step(
            &mut a,
            &json!({"status":"failed","error":{"message":"Busy"}}),
        );
        for status in ["processed", "current"] {
            record_journal_step(&mut a, &json!({"status":status,"auto_pair_skipped":true}));
            assert!(a.shell.journals_failed.is_some());
            assert!(
                a.toasts
                    .iter()
                    .any(|t| t.key == Some("journal-step") && t.tone == ToastTone::Warning)
            );
        }
        a.retry_journals();
        assert!(a.shell.run.journals_auto_pair);
        respond(
            &mut a,
            "ui.journals.process",
            json!({"auto_pair":{"skipped":true}}),
        );
        assert!(a.shell.journals_failed.is_some());
        a.release_cycle();
        a.retry_journals();
        respond(
            &mut a,
            "ui.journals.process",
            json!({"auto_pair":{"applied":1}}),
        );
        assert!(a.shell.journals_failed.is_none());
    }

    #[test]
    fn notification_retry_keeps_the_failed_requests_authority() {
        for (automatic, pair) in [(true, false), (false, false), (false, true)] {
            let mut a = book();
            assert!(a.start_journal_processing(pair, automatic));
            let original = a.sent.last().unwrap().clone();
            let id = pending(&mut a, "ui.journals.process");
            answer_error(&mut a, &id, json!({"code":"busy","message":"Busy"}));
            a.pump();
            a.release_cycle();
            // The previous run’s progress no longer describes the notification.
            a.shell.run.journals_auto_pair = !pair;
            a.retry_journals();
            assert!(a.busy.processing);
            assert_eq!(a.sent.last(), Some(&original));
            assert_eq!(a.automatic_journals(), automatic);
            respond(&mut a, "ui.journals.process", json!({"quarantined":0}));
            assert!(a.shell.journals_failed.is_none());
            assert_eq!(a.journals_updating(), automatic);
        }
    }

    #[test]
    fn graph_followups_only_reload_reads_and_preserve_independent_refreshes() {
        let graph = json!({"job_type":"wallet_graph_references"});
        let background = |jobs: Value| {
            json!({"kind":"ui.freshness.background","schema_version":1,
            "event":true, "data":{"completed":jobs}})
        };
        let failed = |code: &str| {
            json!({"kind":"ui.freshness.worker","schema_version":1,
            "event":true, "data":{"status":"error","code":code}})
        };
        for event in [
            background(json!([graph])),
            failed("freshness_background_open_failed"),
            failed("freshness_background_error"),
        ] {
            let mut a = book();
            a.badges = Some(crate::model::Badges {
                journals_needs_processing: true,
                ..Default::default()
            });
            a.handle(1, crate::daemon::Incoming::Event(event.clone()));
            assert_eq!(a.cycle.phase, Phase::StartRev);
            a.release_cycle();
            assert!(!a.journals_updating());

            let mixed = background(json!([graph, {"job_type":"onchain_wallet_history"}]));
            a.handle(1, crate::daemon::Incoming::Event(mixed));
            a.handle(1, crate::daemon::Incoming::Event(event));
            a.release_cycle();
            a.release_cycle();
            assert!(a.journals_updating());
        }
    }

    #[test]
    fn wallet_menu_sync_does_not_schedule_a_journal_rebuild_on_reload() {
        for stale in [false, true] {
            let mut a = crate::wallets::detail::menu::test_wallet();
            a.badges = Some(crate::model::Badges {
                journals_needs_processing: true,
                ..Default::default()
            });
            crate::native::menu::fire(&mut a, &mut rune::Tx::default(), "kassiber:wallet:sync");
            let kind = "ui.wallets.sync_checked";
            let id = pending(&mut a, kind);
            if stale {
                answer_error(
                    &mut a,
                    &id,
                    json!({"code":"stale_context","message":"Changed"}),
                );
            } else {
                answer(
                    &mut a,
                    &id,
                    kind,
                    json!({"results":[{"wallet":"Test","status":"done"}]}),
                );
            }
            a.pump();
            assert_eq!(a.cycle.phase, Phase::StartRev);
            a.release_cycle();
            assert_eq!(a.cycle.phase, Phase::Idle);
            assert!(!a.journals_updating());
            assert!(
                a.sent
                    .iter()
                    .all(|(k, _)| k != "ui.workspace.health" && k != "ui.journals.process")
            );
            // An independent book refresh can still request maintenance.
            a.refresh_reads();
            a.release_cycle();
            assert!(a.journals_updating());
        }
    }

    #[test]
    fn business_demo_reload_neither_requests_nor_cancels_journal_maintenance() {
        for (before, after) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut a = book();
            a.demo.active = Some(crate::app::tests::business_demo_session());
            a.badges = Some(crate::model::Badges {
                journals_needs_processing: true,
                ..Default::default()
            });
            if before {
                a.refresh_reads();
            }
            a.refresh_book_from_title_bar(true);
            a.refresh_book(false);
            if after {
                a.refresh_reads();
            }
            a.release_cycle();
            assert_eq!(a.cycle.phase, Phase::StartRev);
            assert!(!a.journals_updating());
            a.release_cycle();
            assert_eq!(a.cycle.phase, Phase::Idle);
            if !before && !after {
                assert!(!a.journals_updating());
                assert!(a.sent.iter().all(|(k, _)| k != "ui.workspace.health"));

                // A later independent mutation still gets its own check.
                a.refresh_reads();
                a.release_cycle();
            }
            assert_eq!(
                a.sent
                    .iter()
                    .filter(|(k, _)| k == "ui.workspace.health")
                    .count(),
                1
            );
            respond(&mut a, "ui.workspace.health", health(4));
            respond(&mut a, "ui.freshness.status", policy());
            assert!(a.automatic_journals() && a.busy.processing);
        }
    }

    #[test]
    fn demo_reload_preserves_an_edits_in_flight_journal_check() {
        let mut a = book();
        a.demo.active = Some(crate::app::tests::business_demo_session());
        a.badges = Some(crate::model::Badges {
            journals_needs_processing: true,
            ..Default::default()
        });
        a.refresh_reads();
        a.release_cycle();
        a.refresh_book(false);
        respond(&mut a, "ui.workspace.health", health(4));
        assert!(!a.busy.processing);
        a.release_cycle();
        respond(&mut a, "ui.workspace.health", health(5));
        respond(&mut a, "ui.freshness.status", policy());
        assert!(a.automatic_journals() && a.busy.processing);
    }

    #[test]
    fn stale_refresh_retries_only_after_inputs_change() {
        let mut a = book();
        a.badges = Some(crate::model::Badges {
            journals_needs_processing: true,
            ..Default::default()
        });
        a.release_cycle();
        respond(&mut a, "ui.workspace.health", health(4));
        respond(&mut a, "ui.freshness.status", policy());
        let id = pending(&mut a, "ui.journals.process");
        answer_error(&mut a, &id, json!({"code":"busy","message":"Busy"}));
        a.pump();
        assert!(a.shell.journals_failed.is_some());
        assert!(!a.shell.run.journals_auto_pair);
        a.release_cycle();
        respond(&mut a, "ui.workspace.health", health(4));
        assert!(!a.journals_updating());
        a.release_cycle();
        respond(&mut a, "ui.workspace.health", health(5));
        respond(&mut a, "ui.freshness.status", policy());
        assert!(a.busy.processing);
        assert_eq!(
            a.sent
                .iter()
                .filter(|(k, _)| k == "ui.journals.process")
                .count(),
            2
        );
    }

    #[test]
    fn current_disabled_paused_and_queued_journals_stay_untouched() {
        let mut a = book();
        let mut current = health(4);
        current["journals"]["needs_processing"] = json!(false);
        a.check_report_journals();
        respond(&mut a, "ui.workspace.health", current);
        assert!(!a.journals_updating());
        let mut disabled = policy();
        disabled["policy"]["source_classes"]["journals"] = json!(false);
        let mut paused = policy();
        paused["sources"] = json!([{"source_type":"journals", "paused":true}]);
        let mut queued = policy();
        queued["jobs"] = json!([{"job_type":"journal_refresh","status":"queued"}]);
        let mut foreign = policy();
        foreign["profile"]["id"] = json!("other");
        for status in [disabled, paused, queued, foreign, Value::Null] {
            a.check_report_journals();
            respond(&mut a, "ui.workspace.health", health(4));
            respond(&mut a, "ui.freshness.status", status);
            assert!(!a.journals_updating());
        }
        assert!(a.sent.iter().all(|(k, _)| crate::kinds::is_read(k)));
    }

    #[test]
    fn a_manual_run_owns_its_reply_even_if_an_automatic_check_was_in_flight() {
        let mut a = book();
        a.check_report_journals();
        respond(&mut a, "ui.workspace.health", health(4));
        a.process_journals();
        respond(&mut a, "ui.freshness.status", policy());
        assert!(a.busy.processing);
        assert!(!a.automatic_journals());
        assert!(a.journals.attempted.is_none());
    }

    #[test]
    fn reset_or_a_competing_review_cannot_start_a_late_job() {
        let mut a = book();
        a.check_report_journals();
        respond(&mut a, "ui.workspace.health", health(4));
        a.review.rv.refresh_pending = true;
        respond(&mut a, "ui.freshness.status", policy());
        assert!(!a.journals_updating());
        a.review.rv.refresh_pending = false;
        a.check_report_journals();
        respond(&mut a, "ui.workspace.health", health(4));
        let id = pending(&mut a, "ui.freshness.status");
        a.reset_book_state();
        answer(&mut a, &id, "ui.freshness.status", policy());
        a.pump();
        assert!(!a.journals_updating());
        assert!(a.sent.iter().all(|(k, _)| crate::kinds::is_read(k)));
    }
}
