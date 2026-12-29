//! Kassiber reads an exchange again by itself once a day, like the wallets that are due
//! ([`crate::wallets::upkeep`], the same switch). The daemon names the exchanges: synced before
//! with the saved key, and a day old or failed for a reason that passes. Such an attempt leaves
//! nothing behind when it fails; a refused key or an open question is said once, as after a
//! refresh, and waits for the user.
use std::collections::BTreeMap;

use rune::Tx;
use serde_json::json;

use super::{model::ErrorInfo, refresh, st, stm};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::tr;

/// Seconds between two looks at which exchanges are due.
const LOOK: f64 = 1800.0;
/// Seconds after a failed attempt; it doubles up to the longest.
const PAUSE: f64 = 900.0;
const LONGEST: f64 = 21_600.0;

#[derive(Default)]
pub struct State {
    looked: Option<(f64, u64)>,
    list: Option<Ticket>,
    /// Wallet id and label.
    due: Vec<(String, String)>,
    sync: Option<Running>,
    /// Failures in a row, and not before when the next attempt is.
    turns: BTreeMap<String, (u32, f64)>,
}

struct Running {
    wallet: String,
    label: String,
    request: String,
    ticket: Ticket,
}

/// Whether Kassiber reads this exchange right now, so a second sync would be refused.
pub(super) fn reads(a: &App, wallet: &str) -> bool {
    (st(a).upkeep.sync.as_ref()).is_some_and(|run| run.wallet == wallet)
}

/// The switch was turned off: the running read ends as well.
pub(in crate::wallets) fn stop(a: &mut App) {
    if let Some(run) = &st(a).upkeep.sync {
        let args = json!({"target_request_id": run.request});
        let kind = "ui.connections.exchange.cancel";
        a.send(kind, args, "wallets.exchange.upkeep_cancel");
    }
}

pub(in crate::wallets) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !crate::wallets::upkeep::active(a) {
        return false;
    }
    let decides = a.user_decides(tx);
    let busy = st(a).refresh.active() || super::manual_wallets(a).next().is_some();
    let up = &st(a).upkeep;
    if up.list.is_some() || up.sync.is_some() {
        return false;
    }
    let seen = up.looked.filter(|(_, book)| *book == a.book_generation);
    let look = seen.map_or(a.clock, |(at, _)| at + LOOK);
    let from = |id: &String| up.turns.get(id).map_or(a.clock, |turn| turn.1.max(a.clock));
    let next = (up.due.iter()).min_by(|x, y| from(&x.0).total_cmp(&from(&y.0)));
    let at = next.map_or(look, |(id, _)| look.min(from(id)));
    if a.clock < at {
        tx.wake_at(at);
        return false;
    }
    if decides || busy || !a.pending.is_empty() || a.busy.syncing || a.busy.processing {
        return false;
    }
    let scope = a.expected_scope();
    if look <= a.clock {
        let looked = Some((a.clock, a.book_generation));
        let args = json!({"expected_scope": scope});
        let kind = "ui.connections.exchange.status";
        let ticket = a.send_ticket(kind, args, "wallets.exchange.upkeep_status");
        let up = &mut stm(a).upkeep;
        (up.list, up.looked) = (Some(ticket), looked);
        return true;
    }
    let Some((wallet, label)) = next.cloned() else {
        return false;
    };
    let args = json!({"wallet": wallet, "unattended": true, "expected_scope": scope});
    let kind = "ui.connections.exchange.sync";
    let (request, ticket) = a.send_ticket_id(kind, args, "wallets.exchange.upkeep_sync");
    stm(a).upkeep.sync = Some(Running {
        wallet,
        label,
        request,
        ticket,
    });
    true
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let clock = a.clock;
    if tag == "wallets.exchange.upkeep_status" {
        if (st(a).upkeep.list.as_ref()).is_some_and(|ticket| ticket.answers(a)) {
            let rows = r.data["connections"].as_array().into_iter().flatten();
            let due =
                json!({"connections": rows.filter(|row| row["due"] == true).collect::<Vec<_>>()});
            let up = &mut stm(a).upkeep;
            (up.list, up.due) = (None, refresh::refresh_targets(&due));
        }
        return;
    }
    if !(st(a).upkeep.sync.as_ref()).is_some_and(|run| run.ticket.answers(a)) {
        return;
    }
    let up = &mut stm(a).upkeep;
    let run = up.sync.take().expect("answered");
    let (id, label) = (run.wallet, run.label);
    up.due.retain(|(due, _)| *due != id);
    let Some(message) = &r.error else {
        up.turns.remove(&id);
        refresh::card_follows(a, &id, r);
        // Without a new row it still ends what reports said about an old or failed exchange.
        a.refresh_reads();
        return;
    };
    let turn = up.turns.entry(id.clone()).or_default();
    let wait = PAUSE * f64::from(1u32 << turn.0.min(8));
    let told = r.error_detail["details"]["retry_after_seconds"].as_f64();
    *turn = (
        turn.0 + 1,
        clock + told.unwrap_or(0.0).max(wait.min(LONGEST)),
    );
    // The next list names it again, unless it needs the user now.
    up.looked = None;
    let lasting = turn.0 == crate::wallets::live::LASTING && lasts(r);
    if (passes(r) && !lasting) || r.error_detail["code"] == "stale_context" {
        return;
    }
    if crate::wallets::reimport::Refusal::of(&r.error_detail).is_some() {
        super::sync_paused(a, &label);
    } else {
        let info = ErrorInfo::from_reply(&r.error_detail, Some(message));
        let title = tr(
            "chrome:notifications.condition.connectionSyncFailed.titleNamed",
            &[("name", &label)],
        );
        let body = super::error_text(&label, &info);
        a.shell.note(&title, Some(body), ToastTone::Error, clock);
    }
    if lasting {
        // The daemon kept it to itself, so there is nothing new to read.
        return;
    }
    refresh::card_follows(a, &id, r);
    // The daemon recorded it: reports and the notification list read it as well.
    a.refresh_reads();
}

/// The daemon keeps such a failure to itself, and so does the app
/// (`crates/store/src/exchange_sync_errors.rs`).
fn passes(r: &Reply) -> bool {
    matches!(
        r.error_detail["code"].as_str(),
        Some(
            "cancelled"
                | "rate_limited"
                | "network_egress_disabled"
                | "offline"
                | "backend_timeout"
                | "network_error"
                | "backend_unreachable"
                | "timeout"
                | "upstream_error"
                | "project_operation_in_progress"
        )
    )
}

/// A failure of the exchange or the way to it, and nothing the user did.
fn lasts(r: &Reply) -> bool {
    !matches!(
        r.error_detail["code"].as_str(),
        Some(
            "cancelled"
                | "network_egress_disabled"
                | "offline"
                | "stale_context"
                | "project_operation_in_progress"
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, drop_answers};
    use serde_json::Value;

    const STATUS: &str = "ui.connections.exchange.status";
    const SYNC: &str = "ui.connections.exchange.sync";

    fn step(a: &mut App) {
        loop {
            a.daemon_error = None;
            if !poll(a, &mut Tx::default()) {
                return;
            }
        }
    }
    fn waiting(a: &App, kind: &str) -> String {
        let mut found = a.pending.iter().filter(|(_, (_, k, _))| k == kind);
        found.next().expect(kind).0.clone()
    }
    fn respond(a: &mut App, kind: &str, data: Value) {
        drop_answers(a);
        let id = waiting(a, kind);
        answer(a, &id, kind, data);
        a.pump();
    }
    fn fail(a: &mut App, code: &str) {
        drop_answers(a);
        let id = waiting(a, SYNC);
        answer_error(a, &id, json!({"code": code, "message": "No"}));
        a.pump();
    }
    fn status(due: bool) -> Value {
        let row = |id: &str, due: bool| {
            json!({"wallet_id": id, "wallet": id, "due": due,
            "has_api_key": true, "backend_configured": true})
        };
        json!({"connections": [row("kraken", due), row("bitvavo", false)]})
    }
    fn due() -> App {
        let mut a = crate::wallets::live::test_wallet();
        a.shell.book = Some("p".into());
        step(&mut a);
        respond(&mut a, STATUS, status(true));
        step(&mut a);
        a
    }
    fn syncs(a: &App) -> Vec<&Value> {
        let sent = a.sent.iter().filter(|(kind, _)| kind == SYNC);
        sent.map(|(_, args)| args).collect()
    }

    #[test]
    fn only_an_exchange_that_is_due_is_read_and_a_quiet_result_stays_quiet() {
        let mut a = due();
        assert_eq!(syncs(&a).len(), 1);
        assert_eq!(syncs(&a)[0]["wallet"], "kraken");
        assert_eq!(syncs(&a)[0]["unattended"], true);
        // Sync now waits for it instead of being refused.
        assert!(super::super::pending_for(&a, "kraken"));
        assert!(!super::super::pending_for(&a, "bitvavo"));
        respond(&mut a, SYNC, json!({"imported": 0, "updated": 0}));
        step(&mut a);
        assert_eq!(syncs(&a).len(), 1);
        // What was said about an old exchange is read again, even without a new row.
        assert!(waiting_for(&a, "status"));
        assert!(a.toasts.is_empty() && a.shell.recent.is_empty());

        let mut a = crate::wallets::live::test_wallet();
        a.prefs.keep_current = false;
        step(&mut a);
        assert!(
            a.sent
                .iter()
                .all(|(kind, _)| kind != STATUS && kind != SYNC)
        );
    }

    /// Opening the setup form does not lose a running read, and the switch ends it.
    #[test]
    fn a_running_read_outlives_the_form_and_ends_with_the_switch() {
        let mut a = due();
        let request = waiting(&a, SYNC);
        super::super::reset(&mut a, "kraken");
        assert!(st(&a).upkeep.sync.is_some());
        crate::wallets::upkeep::set(&mut a, false);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.connections.exchange.cancel");
        assert_eq!(args["target_request_id"], request.as_str());
        fail(&mut a, "cancelled");
        assert!(a.toasts.is_empty() && a.shell.recent.is_empty());
    }

    #[test]
    fn a_failure_that_passes_waits_longer_each_time_and_says_nothing() {
        let mut a = due();
        for n in 1..=2 {
            fail(&mut a, "network_error");
            step(&mut a);
            respond(&mut a, STATUS, status(true));
            step(&mut a);
            assert_eq!(syncs(&a).len(), n, "it waits");
            let (failures, from) = st(&a).upkeep.turns["kraken"];
            assert_eq!(failures as usize, n);
            assert!(from - a.clock >= PAUSE * f64::from(1 << (n - 1)));
            a.clock = from;
            step(&mut a);
            if waiting_for(&a, STATUS) {
                respond(&mut a, STATUS, status(true));
                step(&mut a);
            }
            assert_eq!(syncs(&a).len(), n + 1);
        }
        assert!(a.toasts.is_empty() && a.shell.recent.is_empty());
    }

    #[test]
    fn an_exchange_that_stays_away_is_mentioned_once() {
        let mut a = due();
        for n in 1..=5 {
            fail(&mut a, "network_error");
            let told = usize::from(n >= crate::wallets::live::LASTING);
            assert_eq!(a.shell.recent.len(), told, "after {n}");
            for _ in 0..2 {
                step(&mut a);
                if waiting_for(&a, STATUS) {
                    respond(&mut a, STATUS, status(true));
                    step(&mut a);
                }
                a.clock = a.clock.max(st(&a).upkeep.turns["kraken"].1);
            }
        }
        assert!(a.toasts.is_empty());
    }
    fn waiting_for(a: &App, kind: &str) -> bool {
        a.pending.values().any(|(_, k, _)| k == kind)
    }

    #[test]
    fn a_refused_key_is_said_once_and_waits_for_the_user() {
        let mut a = due();
        fail(&mut a, "auth_error");
        assert_eq!(a.shell.recent.len(), 1);
        assert!(a.toasts.is_empty());
        // Reports and the notification list read what the daemon recorded.
        assert!(waiting_for(&a, "status"));
        a.pending.clear();
        step(&mut a);
        respond(&mut a, STATUS, status(false));
        a.clock += LOOK * 2.0;
        step(&mut a);
        respond(&mut a, STATUS, status(false));
        step(&mut a);
        assert_eq!((syncs(&a).len(), a.shell.recent.len()), (1, 1));
    }
}
