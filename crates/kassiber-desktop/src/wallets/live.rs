//! Live updates: the switch on a wallet's Details tab, and the syncs its server's notices ask for.
//!
//! The daemon owns the connections; this side only names the wallets whose switch is on, again
//! after every book refresh (a sync can add addresses to watch) and return to online mode. The
//! switches are this computer's preference, never part of the book, so a restored or copied book
//! connects nowhere until its switch is turned on there.
//!
//! A sync that a notice starts is nobody's request: it changes nothing until it succeeds, and the
//! daemon ends it when the user asks for anything else. So nothing here has to block or wait.

use std::collections::BTreeMap;
use std::time::Duration;

use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};

use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::theme::Tk;

pub(super) const KIND: &str = "ui.wallets.live_updates";
const CHANGED: &str = "ui.wallets.live_updates.changed";
pub(super) const SYNC: &str = "ui.wallets.sync_checked";
/// Seconds between two syncs of a wallet. After failures it doubles, up to the longest.
const PAUSE: f64 = 30.0;
const LONGEST: f64 = 300.0;
/// This many failures in a row are no hiccup any more.
pub(in crate::wallets) const LASTING: u32 = 3;

/// Wallet id → the consent its switch was turned on for (the daemon's `binding`: this wallet's
/// keys on this server).
pub type Switches = BTreeMap<String, String>;

#[derive(Default)]
pub struct State {
    /// The daemon's rows: the wallets that can have live updates.
    rows: Vec<Value>,
    asked: Option<Asked>,
    request: Option<Ticket>,
    turns: BTreeMap<String, Turn>,
    sync: Option<(String, Ticket)>,
}

/// A wallet's next sync.
#[derive(Default)]
struct Turn {
    /// Its server reported something no sync has read yet.
    due: bool,
    /// Not before this.
    from: f64,
    /// In a row, of a sync or of the connection it needs, until a sync succeeds.
    failures: u32,
    /// Why the last one failed, and the wallet's sync time then: any later sync outdates it.
    why: Option<(String, Option<String>)>,
}

fn synced_at(a: &App, wallet: &str) -> Option<String> {
    super::conn::find(a, wallet)?.last_sync_at
}

fn failed(a: &mut App, wallet: &str, why: &str) {
    let now = synced_at(a, wallet);
    let turn = a.wallets.live.turns.entry(wallet.to_owned()).or_default();
    // A sync in between, whoever asked for it, ended the row.
    if turn.why.as_ref().is_some_and(|(_, then)| *then != now) {
        turn.failures = 0;
    }
    turn.failures += 1;
    turn.why = Some((why.to_owned(), now));
}

/// Why live updates of this wallet keep failing, for its Status card.
pub(super) fn failure<'a>(a: &'a App, wallet: &str) -> Option<&'a str> {
    let turn = a.wallets.live.turns.get(wallet)?;
    let (why, then) = turn.why.as_ref()?;
    (turn.failures >= LASTING && asked(a).on.contains_key(wallet) && *then == synced_at(a, wallet))
        .then_some(why)
}

/// What the daemon was last told; anything else asks again.
#[derive(PartialEq)]
struct Asked {
    generation: u64,
    on: Switches,
}

/// Nothing says the app must stay quiet.
pub(super) fn online(a: &App) -> bool {
    a.read("ui.network.offline").is_some() && !crate::shell::offline(a) && a.demo.active.is_none()
}

/// The switches of this moment: none while anything says the app must stay quiet.
fn asked(a: &App) -> Asked {
    Asked {
        generation: a.book_generation,
        on: if online(a) {
            a.prefs.live_updates.clone()
        } else {
            Switches::new()
        },
    }
}

pub(super) fn ready(a: &App) -> bool {
    let scope = a.expected_scope();
    !a.locked
        && !a.switching()
        && a.shell.switching_profile.is_none()
        && a.daemon_error.is_none()
        && (a.daemon_ready.as_ref())
            .and_then(|ready| ready["supported_kinds"].as_array())
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == KIND))
        && ["workspace_id", "profile_id"]
            .iter()
            .all(|key| scope[*key].as_str().is_some_and(|id| !id.is_empty()))
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !ready(a) {
        return false;
    }
    let now = asked(a);
    // Without a switch that is on, only a wallet's own page needs to know what it can offer.
    let needed = !a.prefs.live_updates.is_empty() || super::route_id(a).is_some();
    let live = &a.wallets.live;
    if live.request.is_none() && needed && live.asked.as_ref() != Some(&now) {
        let args = json!({"on": now.on, "expected_scope": a.expected_scope()});
        a.wallets.live.request = Some(a.send_ticket(KIND, args, "wallets.live.list"));
        a.wallets.live.asked = Some(now);
        return true;
    }
    let next = (live.turns.iter())
        .filter(|(wallet, turn)| turn.due && now.on.contains_key(*wallet))
        .min_by(|(_, x), (_, y)| x.from.total_cmp(&y.from))
        .map(|(wallet, turn)| (wallet.clone(), turn.from));
    let Some((wallet, from)) = next else {
        return false;
    };
    if a.clock < from {
        tx.wake_after(Duration::from_secs_f64(from - a.clock));
        return false;
    }
    // Its turn comes when nothing else is under way; every answer polls again.
    if !a.pending.is_empty() {
        return false;
    }
    let args = json!({"wallet": wallet, "expected_wallet_id": wallet,
        "live_binding": now.on[&wallet], "force_full": false, "process_journals": false,
        "expected_scope": a.expected_scope()});
    let ticket = a.send_ticket(SYNC, args, "wallets.live.sync");
    let live = &mut a.wallets.live;
    live.turns.entry(wallet.clone()).or_default().due = false;
    live.sync = Some((wallet, ticket));
    true
}

/// The daemon's event: a sync is due, or the connection is gone.
pub(crate) fn on_event(a: &mut App, env: &Value) {
    if env["kind"] != CHANGED {
        return;
    }
    let data = &env["data"];
    if let Some(why) = data["message"].as_str() {
        for id in data["wallets"].as_array().into_iter().flatten() {
            failed(a, id.as_str().unwrap_or_default(), why);
        }
        return;
    }
    let connected = data["state"] == "live";
    let live = &mut a.wallets.live;
    for id in data["wallets"].as_array().into_iter().flatten() {
        if let Some(row) = live.rows.iter_mut().find(|row| row["wallet"] == *id) {
            row["state"] = data["state"].clone();
        }
        // The next connection reports what was missed meanwhile.
        let turn = live.turns.entry(id.as_str().unwrap_or_default().to_owned());
        turn.or_default().due = connected;
    }
    if !connected {
        // A change to the wallet or its server may have ended it.
        live.asked = None;
    }
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let live = &a.wallets.live;
    match tag {
        "wallets.live.list" if live.request.as_ref().is_some_and(|t| t.answers(a)) => {
            a.wallets.live.request = None;
            if r.error.is_some() {
                return;
            }
            a.wallets.live.rows = r.data["wallets"].as_array().cloned().unwrap_or_default();
            // Another server or other keys need a new yes, even if the old ones come back.
            // Switches of other books stay.
            let rows = &a.wallets.live.rows;
            let here = |id: &str| super::conn::find(a, id).is_some();
            let gone: Vec<String> = (a.prefs.live_updates.iter())
                .filter(
                    |(id, granted)| match rows.iter().find(|row| row["wallet"] == **id) {
                        Some(row) => row["binding"] != granted.as_str(),
                        None => here(id),
                    },
                )
                .map(|(id, _)| id.clone())
                .collect();
            for id in gone {
                a.prefs.live_updates.remove(&id);
            }
        }
        "wallets.live.sync" if live.sync.as_ref().is_some_and(|(_, t)| t.answers(a)) => {
            let (wallet, _) = a.wallets.live.sync.take().expect("answered");
            let outcome = outcome(r);
            let synced = matches!(outcome, Outcome::Synced);
            match outcome {
                Outcome::Synced => a.refresh_reads(),
                Outcome::Ended => {}
                Outcome::Failed(why) => {
                    failed(a, &wallet, &why);
                    if partly_synced(r) {
                        a.refresh_reads();
                    }
                }
            }
            let clock = a.clock;
            let turn = a.wallets.live.turns.entry(wallet).or_default();
            if synced {
                (turn.failures, turn.why) = (0, None);
            }
            let doubled = PAUSE * f64::from(1u32 << turn.failures.saturating_sub(1).min(8));
            turn.from = clock + doubled.min(LONGEST);
            // Failed, or the user wanted something else. The book is as it was.
            turn.due |= !synced;
        }
        _ => {}
    }
}

/// How a sync nobody waits for ended.
pub(super) enum Outcome {
    Synced,
    /// The user wanted something else.
    Ended,
    Failed(String),
}

/// Whether at least one source of the wallet was read, whatever became of the others.
pub(super) fn partly_synced(r: &Reply) -> bool {
    let rows = r.data["results"].as_array().into_iter().flatten();
    r.error.is_none() && { rows }.any(|row| row["status"] == "synced")
}

pub(super) fn outcome(r: &Reply) -> Outcome {
    // A wallet can have several sources: each of them counts.
    let rows = r.data["results"].as_array().map_or(&[][..], Vec::as_slice);
    let failed = rows.iter().find(|row| row["status"] == "error");
    let result = failed.or(rows.first()).unwrap_or(&Value::Null);
    if r.error.is_none() && result.is_object() && failed.is_none() {
        return Outcome::Synced;
    }
    // Ended before its job began, the whole request says so; later, the wallet's row.
    if [&r.error_detail, result]
        .iter()
        .any(|answer| answer["code"] == "cancelled")
    {
        return Outcome::Ended;
    }
    let why = r.error.as_deref().or(result["message"].as_str());
    Outcome::Failed(why.unwrap_or_default().to_owned())
}

fn set(a: &mut App, wallet: &str, binding: &str, on: bool) {
    a.wallets.live.turns.remove(wallet);
    if on {
        a.prefs
            .live_updates
            .insert(wallet.to_owned(), binding.to_owned());
    } else {
        a.prefs.live_updates.remove(wallet);
    }
}

/// The switch in the wallet's connection details, only for a wallet that can have it.
pub(super) fn control(a: &App, tk: &Tk, wallet: &str) -> Option<El> {
    let row_ = a
        .wallets
        .live
        .rows
        .iter()
        .find(|row| row["wallet"] == wallet)?;
    let binding = row_["binding"].as_str()?.to_owned();
    let on = a.prefs.live_updates.contains_key(wallet);
    let label = t("connections:detail.live.title");
    let id = wallet.to_owned();
    let note = if on && crate::shell::offline(a) {
        t("connections:detail.live.offline")
    } else if on && row_["state"] == "live" {
        let waits =
            (a.wallets.live.turns.get(wallet)).is_some_and(|turn| turn.due && turn.from > a.clock);
        t(if waits {
            "connections:detail.live.again"
        } else {
            "connections:detail.live.connected"
        })
    } else if on {
        t("connections:detail.live.connecting")
    } else {
        tr(
            "connections:detail.live.about",
            &[("server", row_["backend"].as_str().unwrap_or_default())],
        )
    };
    Some(
        row()
            .key("wd-live")
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(tk.r(0.125))
                    .child(text(label.clone()).font(tk.tsm(500.0)).color(tk.fg))
                    .child(
                        text(note)
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .w_full(),
                    ),
            )
            .child(crate::settings::controls::switch(
                tk,
                "wd-live-switch",
                on,
                &label,
                true,
                move |a, on| set(a, &id, &binding, on),
            )),
    )
}

pub(super) fn scene(a: &mut App) {
    let wallet = super::route_id(a).unwrap_or_default();
    a.wallets.live.rows = vec![json!({"wallet": wallet, "binding": "0".repeat(64),
        "backend": "home-server", "state": "off"})];
}

#[cfg(test)]
pub(super) fn test_wallet() -> App {
    let mut a = crate::wallets::detail::menu::test_wallet();
    a.daemon_ready = Some(json!({"supported_kinds": [KIND, SYNC]}));
    a.reads.insert(
        "ui.network.offline".into(),
        Reply {
            kind: "ui.network.offline".into(),
            data: json!({"offline": false, "environment_blocked": false}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
    a
}

#[cfg(test)]
mod tests {
    use super::test_wallet as wallet;
    use super::*;
    use crate::app::tests::{answer, drop_answers};

    fn step(a: &mut App) {
        loop {
            // No daemon runs here, so every request leaves this behind.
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
    fn offered(binding: &str) -> Value {
        json!({"wallets": [{"wallet": "w", "binding": binding, "backend": "own", "state": "off"}]})
    }
    fn notice(state: &str) -> Value {
        json!({"kind": CHANGED, "event": true, "data": {"wallets": ["w"], "state": state}})
    }
    fn last(a: &App) -> (&str, &Value) {
        let (kind, args) = a.sent.last().expect("a request");
        (kind, args)
    }

    #[test]
    fn nothing_is_switched_on_until_the_user_does_and_a_notice_syncs_that_wallet() {
        let mut a = wallet();
        step(&mut a);
        assert_eq!(last(&a).1["on"], json!({}));
        respond(&mut a, KIND, offered("b1"));
        // A notice for a wallet without its switch starts nothing.
        on_event(&mut a, &notice("live"));
        step(&mut a);
        assert_eq!(a.sent.len(), 1, "one local list");

        set(&mut a, "w", "b1", true);
        a.wallets.live.turns.clear();
        step(&mut a);
        assert_eq!(last(&a).1["on"], json!({"w": "b1"}));
        // The daemon still calls it off here; that is no reason to sync.
        respond(&mut a, KIND, offered("b1"));
        step(&mut a);
        assert_eq!(a.sent.len(), 2);
        let _read = a.send_ticket("ui.loans.list", json!({}), "loans.list");
        on_event(&mut a, &notice("live"));
        step(&mut a);
        assert_eq!(a.sent.len(), 3, "it waits until nothing else is under way");
        respond(&mut a, "ui.loans.list", json!({}));
        step(&mut a);
        let (kind, args) = last(&a);
        assert_eq!(kind, SYNC);
        assert_eq!(args["expected_wallet_id"], "w");
        assert_eq!(args["live_binding"], "b1");
        assert_eq!(args["process_journals"], false);
        assert_eq!(args["expected_scope"], a.expected_scope());

        // One that did not finish changes no page and gets another turn.
        let (sent, generation) = (a.sent.len(), a.book_generation);
        respond(&mut a, SYNC, json!({"results": [{"status": "error"}]}));
        step(&mut a);
        assert_eq!((a.sent.len(), a.book_generation), (sent, generation));
        a.clock += PAUSE;
        step(&mut a);
        assert_eq!((a.sent.len(), last(&a).0), (sent + 1, SYNC));
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        assert!(!a.wallets.live.turns["w"].due);
        assert!(a.sent.len() > sent + 1, "the page reads the book again");
    }

    /// A wallet with its switch on, whose server just reported a change.
    fn due() -> App {
        let mut a = wallet();
        a.prefs.live_updates.insert("w".into(), "b1".into());
        step(&mut a);
        respond(&mut a, KIND, offered("b1"));
        on_event(&mut a, &notice("live"));
        a
    }
    /// The next live sync, answered with `row`; gives the wait after it, which then passes.
    fn attempt(a: &mut App, row: Value) -> f64 {
        step(a);
        assert_eq!(last(a).0, SYNC);
        respond(a, SYNC, json!({"results": [row]}));
        let wait = a.wallets.live.turns["w"].from - a.clock;
        a.clock += wait;
        wait
    }

    #[test]
    fn a_sync_ended_before_its_job_began_is_no_failure() {
        let mut a = due();
        for _ in 0..=LASTING {
            step(&mut a);
            assert_eq!(last(&a).0, SYNC);
            drop_answers(&mut a);
            let id = a.pending.keys().next().expect("a request").clone();
            let ended = json!({"code": "cancelled", "message": "Stopped"});
            crate::app::tests::answer_error(&mut a, &id, ended);
            a.pump();
            let turn = &a.wallets.live.turns["w"];
            assert_eq!((turn.failures, turn.due), (0, true));
            assert_eq!(turn.from, a.clock + PAUSE);
            a.clock += PAUSE;
        }
        assert_eq!(failure(&a, "w"), None);
    }

    #[test]
    fn a_sync_of_the_users_own_starts_the_count_again() {
        let mut a = due();
        let failed = json!({"status": "error", "code": "io", "message": "No answer"});
        for _ in 0..LASTING {
            attempt(&mut a, failed.clone());
        }
        assert_eq!(failure(&a, "w"), Some("No answer"));
        let overview = a.reads.get_mut("ui.overview.snapshot").unwrap();
        overview.data["connections"][0]["lastSyncAt"] = json!("2026-12-24T12:00:00Z");
        assert_eq!(failure(&a, "w"), None);
        assert_eq!(attempt(&mut a, failed), 30.0);
        assert_eq!(failure(&a, "w"), None);
    }

    #[test]
    fn a_lasting_failure_waits_longer_and_says_why_until_a_sync_succeeds() {
        let mut a = due();
        let failed = json!({"status": "error", "code": "io", "message": "No answer"});
        let ended = json!({"status": "error", "code": "cancelled", "message": "Stopped"});
        // What the user ends is no failure.
        for (row, wait, why) in [
            (&ended, 30.0, None),
            (&failed, 30.0, None),
            (&failed, 60.0, None),
            (&ended, 60.0, None),
            (&failed, 120.0, Some("No answer")),
            (&failed, 240.0, Some("No answer")),
            (&failed, 300.0, Some("No answer")),
        ] {
            assert_eq!(attempt(&mut a, row.clone()), wait);
            assert_eq!(failure(&a, "w"), why);
        }
        // A change reported while a sync runs still gets the next one.
        step(&mut a);
        on_event(&mut a, &notice("live"));
        assert_eq!(attempt(&mut a, json!({"status": "synced"})), 30.0);
        assert_eq!(failure(&a, "w"), None);
        a.pending.clear();
        assert_eq!(attempt(&mut a, json!({"status": "synced"})), 30.0);

        // A server that takes no connection says so too, and nothing asks for the list again.
        let sent = a.sent.len();
        a.pending.clear();
        for _ in 0..LASTING {
            let mut lost = notice("connecting");
            lost["data"]["message"] = json!("Refused");
            on_event(&mut a, &lost);
        }
        step(&mut a);
        assert_eq!((a.sent.len(), failure(&a, "w")), (sent, Some("Refused")));
        set(&mut a, "w", "b1", false);
        assert_eq!(failure(&a, "w"), None);
    }

    #[test]
    fn offline_a_lost_connection_and_another_server_withdraw_the_consent() {
        let mut a = wallet();
        for id in ["w", "in another book"] {
            a.prefs.live_updates.insert(id.into(), "b1".into());
        }
        step(&mut a);
        respond(&mut a, KIND, offered("b1"));
        a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(true);
        on_event(&mut a, &notice("live"));
        step(&mut a);
        assert_eq!(last(&a).1["on"], json!({}));
        respond(&mut a, KIND, offered("b1"));
        a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(false);
        // Behind the lock nothing is asked; the lost connection dropped the notice.
        let sent = a.sent.len();
        on_event(&mut a, &notice("connecting"));
        a.locked = true;
        step(&mut a);
        assert_eq!(a.sent.len(), sent);
        a.locked = false;
        step(&mut a);
        assert_eq!(a.sent.len(), sent + 1);
        assert_eq!(last(&a).1["on"].as_object().unwrap().len(), 2);
        // The wallet moved to another server, or to one that cannot have it: its switch is off,
        // also for the way back.
        for moved in [offered("b2"), json!({"wallets": []})] {
            a.prefs.live_updates.insert("w".into(), "b1".into());
            a.wallets.live.asked = None;
            a.pending.clear();
            a.wallets.live.request = None;
            step(&mut a);
            respond(&mut a, KIND, moved);
            assert_eq!(
                a.prefs.live_updates.keys().collect::<Vec<_>>(),
                ["in another book"]
            );
        }
    }
}
