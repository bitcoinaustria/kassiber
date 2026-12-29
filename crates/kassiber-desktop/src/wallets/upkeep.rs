//! Kassiber syncs a wallet that is due by itself, instead of telling the user to.
//!
//! The daemon names the wallets (`crates/wallets/src/upkeep.rs`): synced before, over a server the
//! user chose, and now failed, a day old or waiting for a confirmation; BTCPay stores and
//! Lightning nodes too. Exchanges follow in `add/exchange/upkeep.rs`. Each gets the same quiet
//! sync a live update does: pages stay readable beside it, it ends for anything the user does,
//! and it leaves nothing behind unless it succeeds. So nothing here has to block or tell.

use std::collections::{BTreeMap, BTreeSet};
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
/// Seconds until the pages follow, while more wallets are synced.
const UNREAD: f64 = 30.0;

#[derive(Default)]
pub struct State {
    /// Wallet id and binding, most overdue first.
    due: Vec<(String, String)>,
    /// Those whose whole history has to be read again.
    full: BTreeSet<String>,
    /// How many payments of each wallet source of funds cannot follow until its history is read
    /// again. The next list says for which of them Kassiber does that.
    incomplete: BTreeMap<String, usize>,
    /// When and for which state of the book the list was asked for.
    looked: Option<(f64, u64)>,
    list: Option<Ticket>,
    /// The running sync: its wallet, its request and its ticket.
    sync: Option<(String, String, Ticket)>,
    turns: BTreeMap<String, Turn>,
    /// Since when a synced wallet waits for the pages to read the book again. When several are
    /// due, the pages do not reload after each of them.
    unread: Option<f64>,
}

/// What came of a wallet's attempts so far.
#[derive(Default)]
struct Turn {
    /// In a row.
    failures: u32,
    /// Not before this.
    from: f64,
    /// Why the last one failed.
    why: String,
    /// The quick sync cannot work any more: the next one reads the whole history.
    full: bool,
}

/// Whether Kassiber may keep the open book up to date by itself now.
pub(super) fn active(a: &App) -> bool {
    // A scripted run never syncs unless it opts in, against a loopback server.
    a.prefs.keep_current
        && crate::txdetail::graph::auto::allowed_here()
        && live::ready(a)
        && live::online(a)
}

/// Whether the pages should read what the finished syncs brought.
fn shows(a: &App) -> bool {
    let up = &a.wallets.upkeep;
    let next = |(id, _): &(String, String)| up.turns.get(id).is_none_or(|t| t.from <= a.clock);
    let more = active(a) && (up.sync.is_some() || up.due.iter().any(next));
    up.unread
        .is_some_and(|since| !more || a.clock >= since + UNREAD)
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if shows(a) {
        a.wallets.upkeep.unread = None;
        a.refresh_reads();
        return true;
    }
    if !active(a) {
        return false;
    }
    let decides = a.user_decides(tx);
    let up = &a.wallets.upkeep;
    if up.list.is_some() || up.sync.is_some() {
        return false;
    }
    let seen = up.looked.filter(|(_, book)| *book == a.book_generation);
    let look = seen.map_or(a.clock, |(at, _)| at + LOOK);
    let next = (up.due.iter())
        .map(|(id, binding)| {
            let from = up.turns.get(id).map_or(a.clock, |turn| turn.from);
            (from.max(a.clock), id, binding)
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let at = next.as_ref().map_or(look, |(from, ..)| look.min(*from));
    if a.clock < at {
        tx.wake_after(Duration::from_secs_f64(at - a.clock));
        return false;
    }
    // Its turn comes when nothing else is under way; every answer polls again.
    if !a.pending.is_empty() || a.busy.syncing || a.busy.processing || decides {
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
    let full = up.full.contains(&id) || up.turns.get(&id).is_some_and(|turn| turn.full);
    let args = json!({"wallet": id, "expected_wallet_id": id, "live_binding": binding,
        "force_full": full, "process_journals": false, "expected_scope": a.expected_scope()});
    let (request, ticket) = a.send_ticket_id(SYNC, args, "wallets.upkeep.sync");
    a.wallets.upkeep.sync = Some((id, request, ticket));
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
            let full = (due.clone())
                .filter(|row| row["full"] == true)
                .filter_map(|row| row["wallet"].as_str().map(str::to_owned))
                .collect();
            let due: Vec<_> = due.filter_map(row).collect();
            let up = &mut a.wallets.upkeep;
            up.full = full;
            up.turns.retain(|id, _| due.iter().any(|(d, _)| d == id));
            (up.list, up.due) = (None, due);
            let mut left = std::mem::take(&mut up.incomplete);
            left.retain(|wallet, _| !up.full.contains(wallet));
            if !left.is_empty() {
                crate::provenance::sof::rescan_needed(a, left.values().sum(), false);
            }
        }
        "wallets.upkeep.sync" if up.sync.as_ref().is_some_and(|(.., t)| t.answers(a)) => {
            let (id, ..) = a.wallets.upkeep.sync.take().expect("answered");
            let clock = a.clock;
            let up = &mut a.wallets.upkeep;
            match live::outcome(r) {
                live::Outcome::Synced => {
                    up.due.retain(|(due, _)| *due != id);
                    // Still due afterwards, its answer was incomplete: that counts like a
                    // failure and waits. The next list forgets it otherwise.
                    let turn = up.turns.entry(id).or_default();
                    turn.failures += 1;
                    turn.from = clock + LOOK;
                    turn.why.clear();
                    turn.full = false;
                    up.unread.get_or_insert(clock);
                }
                // The user wanted something else first.
                live::Outcome::Ended => {
                    up.turns.entry(id).or_default().from = clock + PAUSE;
                }
                live::Outcome::Failed(_)
                    if rebuild(r) && !up.turns.get(&id).is_some_and(|turn| turn.full) =>
                {
                    let turn = up.turns.entry(id).or_default();
                    (turn.full, turn.from) = (true, clock);
                }
                live::Outcome::Failed(why) => {
                    // Its other source may have brought something.
                    if live::partly_synced(r) {
                        up.unread.get_or_insert(clock);
                    }
                    let turn = up.turns.entry(id).or_default();
                    let wait = PAUSE * f64::from(1u32 << turn.failures.min(8));
                    turn.failures += 1;
                    turn.from = clock + wait.min(LONGEST);
                    turn.why = why;
                    // Its binding may be outdated.
                    up.looked = None;
                }
            }
        }
        _ => {}
    }
}

/// The stored sync state cannot be read any more.
fn rebuild(r: &Reply) -> bool {
    [&r.error_detail, &r.data["results"][0]]
        .iter()
        .any(|answer| answer["code"] == "observer_state_rebuild_required")
}

/// Source of funds lacks what a full scan records. Whether Kassiber looks after it; the user
/// hears of it only when it cannot.
pub(crate) fn complete(a: &mut App, payments: BTreeMap<String, usize>) -> bool {
    if !active(a) || payments.is_empty() {
        return false;
    }
    let up = &mut a.wallets.upkeep;
    up.looked = None;
    up.incomplete = payments;
    true
}

/// Whether Kassiber is still taking care of this failed source, so the user need not hear of it.
pub(crate) fn handles(a: &App, source: &Value) -> bool {
    // The wallet's id ends the key; a store's account route names no wallet that is due.
    (source["source_key"].as_str())
        .and_then(|key| key.rsplit_once(':'))
        .is_some_and(|(_, id)| handles_wallet(a, id))
}

pub(crate) fn handles_wallet(a: &App, id: &str) -> bool {
    let up = &a.wallets.upkeep;
    active(a)
        && up.due.iter().any(|(due, _)| due == id)
        && (up.turns.get(id)).is_none_or(|turn| turn.failures < LASTING)
}

/// The wallets whose attempts keep failing, and why. Such an attempt leaves the book as it was,
/// so a wallet that is merely old would otherwise never say that its server is gone.
pub(crate) fn lasting(a: &App) -> impl Iterator<Item = (&str, &str)> {
    let up = &a.wallets.upkeep;
    let due = up.due.iter().filter(|_| active(a));
    due.filter_map(|(id, _)| {
        let turn = up.turns.get(id)?;
        (turn.failures >= LASTING && !turn.why.is_empty()).then_some((&**id, &*turn.why))
    })
}

/// [`lasting`] without the wallets whose source already counts as failed in `sources`.
pub(crate) fn unreported<'a>(
    a: &'a App,
    sources: &'a [Value],
) -> impl Iterator<Item = (&'a str, &'a str)> {
    lasting(a).filter(|(id, _)| {
        !sources.iter().any(|row| {
            (row["status"] == "failed" || row["blocking_reports"] == true)
                && row["source_key"]
                    .as_str()
                    .and_then(|key| key.strip_prefix("onchain_wallet:"))
                    == Some(*id)
        })
    })
}

/// The switch in Settings, Privacy. Off also ends the sync under way.
pub(crate) fn set(a: &mut App, on: bool) {
    a.prefs.keep_current = on;
    if on {
        return;
    }
    if let Some((_, request, _)) = &a.wallets.upkeep.sync {
        let args = json!({"target_request_id": request, "expected_scope": a.expected_scope()});
        a.send("ui.freshness.cancel", args, "wallets.upkeep.cancel");
    }
    super::add::exchange::upkeep::stop(a);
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

    /// While the user confirms something that stands on the book as it is, Kassiber does not
    /// change it by itself. A step left open does not keep the wallets old for ever.
    #[test]
    fn an_own_sync_waits_while_the_user_confirms_something() {
        let mut a = due();
        a.settings.backup.preview = Some(json!({"token": "t"}));
        let sent = a.sent.len();
        step(&mut a);
        assert_eq!(a.sent.len(), sent);
        a.settings.backup.preview = None;
        step(&mut a);
        assert_eq!(last(&a).0, SYNC);

        let mut a = due();
        a.settings.backup.preview = Some(json!({"token": "t"}));
        step(&mut a);
        a.clock += 901.0;
        step(&mut a);
        assert!(a.sent.len() > sent);
    }

    /// A sync state that cannot be read any more: the next attempt reads the whole history, at
    /// once and without a word. The daemon may also say so itself.
    #[test]
    fn a_wallet_the_quick_sync_cannot_heal_is_read_in_full() {
        let mut a = due();
        step(&mut a);
        assert_eq!(last(&a).1["force_full"], false);
        let broken = json!({"results": [{"status": "error", "message": "Rebuild",
            "code": "observer_state_rebuild_required"}]});
        respond(&mut a, SYNC, broken.clone());
        assert!(handles(&a, &failed()));
        step(&mut a);
        assert_eq!(
            (last(&a).0, &last(&a).1["force_full"]),
            (SYNC, &json!(true))
        );
        // Should even that not help, it is a failure like any other.
        respond(&mut a, SYNC, broken);
        assert_eq!(a.wallets.upkeep.turns["w"].failures, 1);

        let mut a = live::test_wallet();
        step(&mut a);
        let row = json!({"wallet": "w", "binding": "b1", "full": true});
        respond(&mut a, KIND, json!({"wallets": [], "due": [row]}));
        step(&mut a);
        assert_eq!(
            (last(&a).0, &last(&a).1["force_full"]),
            (SYNC, &json!(true))
        );
    }

    /// Source of funds asks for a full scan: the user hears of it only when Kassiber cannot
    /// make one.
    #[test]
    fn missing_input_records_are_kassibers_job_first() {
        let missing = |wallet: &str| BTreeMap::from([(wallet.to_owned(), 3)]);
        // A scan of another wallet does not help this one.
        for (due, told) in [(Some("w"), 0), (Some("other"), 1), (None, 1)] {
            let mut a = live::test_wallet();
            step(&mut a);
            respond(&mut a, KIND, json!({"wallets": [], "due": []}));
            a.shell.book = Some("p".into());
            let before = a.shell.recent.len();
            assert!(complete(&mut a, missing("w")));
            step(&mut a);
            assert_eq!(last(&a).0, KIND, "asked at once");
            let row = |id| json!({"wallet": id, "binding": "b1", "full": true});
            let rows: Vec<_> = due.into_iter().map(row).collect();
            respond(&mut a, KIND, json!({"wallets": [], "due": rows}));
            assert_eq!(a.shell.recent.len() - before, told, "{due:?}");
        }
        let mut a = live::test_wallet();
        a.prefs.keep_current = false;
        assert!(
            !complete(&mut a, missing("w")),
            "with the switch off it stays the user's"
        );
    }

    #[test]
    fn a_failed_store_of_a_wallet_kassiber_looks_after_is_no_news() {
        let a = due();
        for (key, quiet) in [
            ("btcpay_wallet:w", true),
            ("btcpay_provenance:w", true),
            ("btcpay_wallet:other", false),
            ("btcpay_provenance:account:r1", false),
            ("journals", false),
        ] {
            assert_eq!(handles(&a, &json!({"source_key": key})), quiet, "{key}");
        }
    }

    /// Each reload reads the whole book, so many wallets share one.
    #[test]
    fn the_pages_reload_once_for_several_wallets() {
        let mut a = live::test_wallet();
        step(&mut a);
        let rows: Vec<_> = (0..4)
            .map(|n| json!({"wallet": format!("w{n}"), "binding": "b"}))
            .collect();
        respond(&mut a, KIND, json!({"wallets": [], "due": rows}));
        let reloads = |a: &App| {
            let reads = a.sent.iter().filter(|(kind, _)| kind == "status");
            reads.count()
        };
        let before = reloads(&a);
        for n in 0..4 {
            step(&mut a);
            assert_eq!(last(&a).0, SYNC, "{n}");
            assert_eq!(reloads(&a), before, "{n}");
            respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        }
        step(&mut a);
        assert_eq!(reloads(&a), before + 1);
    }

    #[test]
    fn a_store_that_failed_beside_a_synced_wallet_is_a_failure() {
        let mut a = due();
        step(&mut a);
        let rows = json!([{"status": "synced"}, {"status": "error", "message": "Key refused"}]);
        respond(&mut a, SYNC, json!({ "results": rows }));
        assert_eq!(a.wallets.upkeep.turns["w"].why, "Key refused");
        assert!(a.wallets.upkeep.unread.is_some(), "the pages still follow");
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
        step(&mut a);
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
            a.clock = a.wallets.upkeep.turns["w"].from;
        }
        assert!(!handles(&a, &failed()), "now the user hears of it");
        // Also for a wallet whose stored state is still fine, and only once.
        let told: Vec<_> = unreported(&a, &[]).collect();
        assert_eq!(told, [("w", "No answer")]);
        assert_eq!(unreported(&a, &[failed()]).count(), 0);
    }

    #[test]
    fn an_incomplete_answer_does_not_sync_in_a_loop() {
        let mut a = due();
        step(&mut a);
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        step(&mut a);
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
            assert_eq!(a.wallets.upkeep.turns.contains_key("w"), still_due);
        }
        assert_eq!(a.clock, start);
    }

    #[test]
    fn switching_it_off_ends_the_sync_under_way() {
        let mut a = due();
        step(&mut a);
        let request = a.wallets.upkeep.sync.as_ref().expect("a sync").1.clone();
        set(&mut a, false);
        let (kind, args) = last(&a);
        assert_eq!(kind, "ui.freshness.cancel");
        assert_eq!(args["target_request_id"], request.as_str());
    }

    #[test]
    fn one_wallet_does_not_settle_a_failed_book_refresh() {
        let mut a = due();
        a.shell.sync_failed = true;
        step(&mut a);
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        assert!(a.shell.sync_failed);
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
