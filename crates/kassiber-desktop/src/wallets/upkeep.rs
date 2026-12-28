//! Kassiber syncs a wallet that is due by itself, instead of telling the user to.
//!
//! The daemon names the wallets (`crates/wallets/src/upkeep.rs`): synced before, over a server the
//! user chose, and now failed, a day old or waiting for a confirmation. Each gets the same quiet
//! sync a live update does: pages stay readable beside it, it ends for anything the user does,
//! and it leaves nothing behind unless it succeeds. So nothing here has to block or tell.

use std::collections::BTreeMap;
use std::time::Duration;

use rune::Tx;
use serde_json::{Value, json};

use super::live::{self, KIND, LASTING, SYNC};
use crate::app::{App, Reply, Ticket};

/// Seconds until the daemon is asked again which wallets are due, about one block.
const LOOK: f64 = 600.0;
/// Seconds after a failed attempt. It doubles, up to the longest.
const PAUSE: f64 = 60.0;
const LONGEST: f64 = 3600.0;

#[derive(Default)]
pub struct State {
    /// Wallet id and binding, most overdue first.
    due: Vec<(String, String)>,
    /// When and for which state of the book the list was asked for.
    looked: Option<(f64, u64)>,
    list: Option<Ticket>,
    sync: Option<(String, Ticket)>,
    /// Failures in a row, and not before when to try again.
    failed: BTreeMap<String, (u32, f64)>,
}

fn active(a: &App) -> bool {
    // A scripted run never syncs unless it opts in, against a loopback server.
    a.prefs.keep_current
        && crate::txdetail::graph::auto::allowed_here()
        && live::ready(a)
        && live::online(a)
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !active(a) {
        return false;
    }
    let up = &a.wallets.upkeep;
    if up.list.is_some() || up.sync.is_some() {
        return false;
    }
    let seen = up.looked.filter(|(_, book)| *book == a.book_generation);
    let look = seen.map_or(a.clock, |(at, _)| at + LOOK);
    let next = (up.due.iter())
        .map(|(id, binding)| {
            let from = up.failed.get(id).map_or(a.clock, |(_, from)| *from);
            (from.max(a.clock), id, binding)
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let at = next.as_ref().map_or(look, |(from, ..)| look.min(*from));
    if a.clock < at {
        tx.wake_after(Duration::from_secs_f64(at - a.clock));
        return false;
    }
    // Its turn comes when nothing else is under way; every answer polls again.
    if !a.pending.is_empty() || a.busy.syncing || a.busy.processing {
        return false;
    }
    if look <= a.clock {
        let args = json!({"expected_scope": a.expected_scope()});
        let looked = Some((a.clock, a.book_generation));
        a.wallets.upkeep.list = Some(a.send_ticket(KIND, args, "wallets.upkeep.list"));
        a.wallets.upkeep.looked = looked;
        return true;
    }
    let Some((_, id, binding)) = next else {
        return false;
    };
    let id = id.clone();
    let args = json!({"wallet": id, "expected_wallet_id": id, "live_binding": binding,
        "force_full": false, "process_journals": false, "expected_scope": a.expected_scope()});
    let ticket = a.send_ticket(SYNC, args, "wallets.upkeep.sync");
    a.wallets.upkeep.sync = Some((id, ticket));
    true
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let up = &a.wallets.upkeep;
    match tag {
        "wallets.upkeep.list" if up.list.as_ref().is_some_and(|t| t.answers(a)) => {
            let row = |row: &Value| {
                let text = |key: &str| row[key].as_str().map(str::to_owned);
                Some((text("wallet")?, text("binding")?))
            };
            let due = r.data["due"].as_array().into_iter().flatten();
            let due: Vec<_> = due.filter_map(row).collect();
            let up = &mut a.wallets.upkeep;
            up.failed.retain(|id, _| due.iter().any(|(d, _)| d == id));
            (up.list, up.due) = (None, due);
        }
        "wallets.upkeep.sync" if up.sync.as_ref().is_some_and(|(_, t)| t.answers(a)) => {
            let (id, _) = a.wallets.upkeep.sync.take().expect("answered");
            let clock = a.clock;
            let up = &mut a.wallets.upkeep;
            match live::outcome(r) {
                live::Outcome::Synced => {
                    up.due.retain(|(due, _)| *due != id);
                    // Still due afterwards, its answer was incomplete: that counts like a
                    // failure and waits. The next list forgets it otherwise.
                    let turn = up.failed.entry(id).or_default();
                    *turn = (turn.0 + 1, clock + LOOK);
                    if up.due.is_empty() {
                        a.shell.sync_failed = false;
                    }
                    a.refresh_reads();
                }
                // The user wanted something else first.
                live::Outcome::Ended => {
                    up.failed.entry(id).or_default().1 = clock + PAUSE;
                }
                live::Outcome::Failed(_) => {
                    let turn = up.failed.entry(id).or_default();
                    let wait = PAUSE * f64::from(1u32 << turn.0.min(8));
                    *turn = (turn.0 + 1, clock + wait.min(LONGEST));
                    // Its binding may be outdated.
                    up.looked = None;
                }
            }
        }
        _ => {}
    }
}

/// Whether Kassiber is still taking care of this failed source, so the user need not hear of it.
pub(crate) fn handles(a: &App, source: &Value) -> bool {
    (source["source_key"].as_str())
        .and_then(|key| key.strip_prefix("onchain_wallet:"))
        .is_some_and(|id| handles_wallet(a, id))
}

pub(crate) fn handles_wallet(a: &App, id: &str) -> bool {
    let up = &a.wallets.upkeep;
    active(a)
        && up.due.iter().any(|(due, _)| due == id)
        && up.failed.get(id).is_none_or(|(n, _)| *n < LASTING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers};

    fn step(a: &mut App) {
        loop {
            a.daemon_error = None;
            if !poll(a, &mut Tx::default()) {
                return;
            }
        }
    }
    fn respond(a: &mut App, kind: &str, data: Value) {
        drop_answers(a);
        let id = (a.pending.iter())
            .find(|(_, (_, k, _))| k == kind)
            .map(|(id, _)| id.clone())
            .expect("a request");
        answer(a, &id, kind, data);
        a.pump();
    }
    fn last(a: &App) -> (&str, &Value) {
        let (kind, args) = a.sent.last().expect("a request");
        (kind, args)
    }
    fn due() -> App {
        let mut a = live::test_wallet();
        step(&mut a);
        assert_eq!(last(&a).0, KIND);
        respond(
            &mut a,
            KIND,
            json!({"wallets": [], "due": [{"wallet": "w", "binding": "b1"}]}),
        );
        a
    }
    fn failed() -> Value {
        json!({"source_key": "onchain_wallet:w", "status": "failed", "blocking_reports": true})
    }

    #[test]
    fn a_due_wallet_syncs_once_nothing_else_is_under_way() {
        let mut a = due();
        let _read = a.send_ticket("ui.loans.list", json!({}), "loans.list");
        let sent = a.sent.len();
        step(&mut a);
        assert_eq!(a.sent.len(), sent, "the user goes first");
        respond(&mut a, "ui.loans.list", json!({}));
        step(&mut a);
        let (kind, args) = last(&a);
        assert_eq!((kind, &args["live_binding"]), (SYNC, &json!("b1")));
        assert_eq!(args["process_journals"], false);
        assert!(!a.busy.syncing, "nothing on the page waits for it");
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        assert!(!handles(&a, &failed()));
        let last = a.sent.last().expect("reads").0.clone();
        assert_ne!(last, SYNC, "the page reads the book again");
    }

    #[test]
    fn a_failure_stays_quiet_until_it_lasts() {
        let mut a = due();
        for n in 1..=LASTING {
            assert!(handles(&a, &failed()), "attempt {n}");
            step(&mut a);
            assert_eq!(last(&a).0, SYNC);
            respond(
                &mut a,
                SYNC,
                json!({"results": [{"status": "error", "message": "No answer"}]}),
            );
            let rows = json!({"wallets": [], "due": [{"wallet": "w", "binding": "b1"}]});
            step(&mut a);
            respond(&mut a, KIND, rows);
            let sent = a.sent.len();
            step(&mut a);
            assert_eq!(a.sent.len(), sent, "it waits between attempts");
            a.clock = a.wallets.upkeep.failed["w"].1;
        }
        assert!(!handles(&a, &failed()), "now the user hears of it");
    }

    #[test]
    fn an_incomplete_answer_does_not_sync_in_a_loop() {
        let mut a = due();
        step(&mut a);
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        let start = a.clock;
        for still_due in [true, false] {
            a.pending.clear();
            a.wallets.upkeep.looked = None;
            step(&mut a);
            let rows = json!([{"wallet": "w", "binding": "b1"}]);
            let due = if still_due { rows } else { json!([]) };
            respond(&mut a, KIND, json!({"wallets": [], "due": due}));
            step(&mut a);
            assert_ne!(last(&a).0, SYNC);
            assert_eq!(a.wallets.upkeep.failed.contains_key("w"), still_due);
        }
        assert_eq!(a.clock, start);
    }

    #[test]
    fn nothing_is_asked_offline_or_switched_off() {
        for off in [true, false] {
            let mut a = live::test_wallet();
            if off {
                a.prefs.keep_current = false;
            } else {
                a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(true);
            }
            step(&mut a);
            assert!(a.sent.is_empty(), "{:?}", a.sent);
        }
    }
}
