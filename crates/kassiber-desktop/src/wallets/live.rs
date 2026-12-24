//! Live updates: the switch on a wallet's Details tab, and the syncs its server's notices ask for.
//!
//! The daemon owns the connections; this side only names the wallets whose switch is on, again
//! after every book refresh (a sync can add addresses to watch), unlock and return to online
//! mode. The switches are this computer's preference, never part of the book, so a restored or
//! copied book connects nowhere until its switch is turned on there.

use std::collections::BTreeMap;
use std::time::Duration;

use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};

use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::theme::Tk;

const KIND: &str = "ui.wallets.live_updates";
const CHANGED: &str = "ui.wallets.live_updates.changed";
const SYNC: &str = "ui.wallets.sync_checked";
/// Between two syncs that notices start.
const PAUSE: f64 = 10.0;
/// After a sync that failed.
const RETRY: f64 = 300.0;
/// How long the user's own requests wait before the sync they wait for is stopped.
const YIELD: f64 = 3.0;
/// After a sync that gave way.
const LATER: f64 = 30.0;

/// Wallet id → the consent its switch was turned on for (the daemon's `binding`: this wallet's
/// keys on this server).
pub type Switches = BTreeMap<String, String>;

#[derive(Default)]
pub struct State {
    /// The daemon's rows: the wallets that can have live updates.
    rows: Vec<Value>,
    asked: Option<Asked>,
    request: Option<Ticket>,
    /// Wallets a notice named since their last sync, and from when each may have its turn: one
    /// that failed waits longer, without holding up the others.
    due: BTreeMap<String, f64>,
    /// No sync before this, whoever is next.
    after: f64,
    /// When a wallet that could not connect last got a sync for it.
    recovered: BTreeMap<String, f64>,
    sync: Option<Sync>,
    /// The app's requests waiting for the sync, and since when.
    held: Vec<(String, String, Value)>,
    held_since: f64,
}

impl State {
    pub(crate) fn hold(&mut self, id: String, kind: &str, args: Value, now: f64) {
        if self.held.is_empty() {
            self.held_since = now;
        }
        self.held.push((id, kind.to_owned(), args));
    }
    /// Forgets a waiting request; whether it was one.
    pub(crate) fn drop_held(&mut self, id: &str) -> bool {
        let before = self.held.len();
        self.held.retain(|(held, _, _)| held != id);
        self.held.len() < before
    }
    pub(crate) fn take_held(&mut self) -> Vec<(String, String, Value)> {
        std::mem::take(&mut self.held)
    }
}

struct Sync {
    wallet: String,
    request: String,
    ticket: Ticket,
    /// Told to stop.
    stopped: bool,
}

/// What the daemon was last told; anything else asks again.
#[derive(PartialEq)]
struct Asked {
    generation: u64,
    online: bool,
    on: Switches,
}

fn supported(a: &App) -> bool {
    a.daemon_error.is_none()
        && a.daemon_ready
            .as_ref()
            .and_then(|ready| ready["supported_kinds"].as_array())
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == KIND))
}

fn known(a: &App) -> bool {
    let scope = a.expected_scope();
    ["workspace_id", "profile_id"]
        .iter()
        .all(|key| scope[*key].as_str().is_some_and(|id| !id.is_empty()))
}

/// The switches of this moment: none while anything says the app must stay quiet.
fn asked(a: &App) -> Asked {
    let online = a.read("ui.network.offline").is_some()
        && !crate::shell::offline(a)
        && a.demo.active.is_none();
    Asked {
        generation: a.book_generation,
        online,
        on: if online {
            a.prefs.live_updates.clone()
        } else {
            Switches::new()
        },
    }
}

/// Whether a sync that a notice started is running (the book has one sync at a time).
pub fn syncing(a: &App) -> bool {
    a.wallets.live.sync.is_some()
}

/// Whether a request has to wait for the running live sync: all the daemon would refuse until
/// then. What it answers meanwhile, and what ends the sync, passes.
pub(crate) fn holds(a: &App, kind: &str) -> bool {
    syncing(a)
        && !kind.ends_with(".cancel")
        && !kind.starts_with("ui.node.")
        && !matches!(
            kind,
            KIND | "status"
                | "ui.logs.snapshot"
                | "ui.egress.snapshot"
                | "ui.network.offline"
                | "ui.network.offline.set"
                | "ui.freshness.pause"
                | "ui.freshness.resume"
                | "ui.profiles.switch"
                | "ui.profiles.separate"
                | "ui.projects.create"
                | "ui.projects.select"
                | "ui.backup.apply"
                | "daemon.lock"
                | "daemon.unlock"
                | "daemon.shutdown"
        )
}

fn stop_sync(a: &mut App) {
    let Some(sync) = a.wallets.live.sync.as_mut().filter(|sync| !sync.stopped) else {
        return;
    };
    sync.stopped = true;
    let args = json!({"target_request_id": sync.request});
    a.send("ui.freshness.cancel", args, "wallets.live.cancel");
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if a.locked
        || a.switching()
        || a.shell.switching_profile.is_some()
        || !supported(a)
        || !known(a)
    {
        return false;
    }
    let now = asked(a);
    // Without a switch that is on, only a wallet's own page needs to know what it can offer.
    let needed = !a.prefs.live_updates.is_empty() || super::route_id(a).is_some();
    if a.wallets.live.request.is_none() && needed && a.wallets.live.asked.as_ref() != Some(&now) {
        let on: Vec<Value> = now
            .on
            .iter()
            .map(|(wallet, binding)| json!({"wallet": wallet, "binding": binding}))
            .collect();
        let args = json!({"on": on, "expected_scope": a.expected_scope()});
        a.wallets.live.request = Some(a.send_ticket(KIND, args, "wallets.live.list"));
        a.wallets.live.asked = Some(now);
        return true;
    }
    if a.wallets.live.sync.as_ref().is_some_and(|s| !s.stopped) && !a.wallets.live.held.is_empty() {
        let wait = a.wallets.live.held_since + YIELD - a.clock;
        if wait > 0.0 {
            tx.wake_after(Duration::from_secs_f64(wait));
            return false;
        }
        stop_sync(a);
        return true;
    }
    if a.wallets.live.due.is_empty() || !now.online {
        return false;
    }
    let next = (a.wallets.live.due.iter())
        .min_by(|x, y| x.1.total_cmp(y.1))
        .map(|(wallet, from)| (wallet.clone(), from.max(a.wallets.live.after)));
    let Some((wallet, from)) = next else {
        return false;
    };
    if a.clock < from {
        tx.wake_after(Duration::from_secs_f64(from - a.clock));
        return false;
    }
    // Its turn comes when nothing else is under way; every answer polls again.
    if !a.pending.is_empty() || super::detail::sync_running(a) {
        return false;
    }
    a.wallets.live.due.remove(&wallet);
    let Some(binding) = a.prefs.live_updates.get(&wallet).cloned() else {
        return true;
    };
    let args = json!({"wallet": wallet, "expected_wallet_id": wallet, "live_binding": binding,
        "force_full": false, "process_journals": false, "expected_scope": a.expected_scope()});
    let (request, ticket) = a.send_ticket_id(SYNC, args, "wallets.live.sync");
    a.wallets.live.sync = Some(Sync {
        wallet,
        request,
        ticket,
        stopped: false,
    });
    true
}

/// The daemon's event: a sync is due, or the connection is gone and tried again.
pub(crate) fn on_event(a: &mut App, env: &Value) {
    if env["kind"] != CHANGED || a.locked {
        return;
    }
    let data = &env["data"];
    let live = &mut a.wallets.live;
    for id in data["wallets"].as_array().into_iter().flatten() {
        if let Some(row) = live.rows.iter_mut().find(|row| row["wallet"] == *id) {
            row["state"] = data["state"].clone();
        }
        if data["state"] == "live"
            && let Some(id) = id.as_str()
        {
            // A wallet that is waiting after a failure keeps its later turn.
            live.due.entry(id.to_owned()).or_default();
        }
    }
    if data["state"] != "live" {
        // The daemon may have ended it for a request that changes the wallet or its server.
        live.asked = None;
    }
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    match tag {
        "wallets.live.list"
            if a.wallets
                .live
                .request
                .as_ref()
                .is_some_and(|t| t.answers(a)) =>
        {
            a.wallets.live.request = None;
            if r.error.is_some() {
                return;
            }
            a.wallets.live.rows = r.data["wallets"].as_array().cloned().unwrap_or_default();
            let clock = a.clock;
            let live = &mut a.wallets.live;
            for row in &live.rows {
                // After a failed sync the daemon has no addresses to watch and cannot connect.
                // One good sync brings them back; it is tried like any other that failed.
                if row["state"] == "off"
                    && let Some(id) = row["wallet"].as_str()
                    && row["binding"].as_str() == a.prefs.live_updates.get(id).map(String::as_str)
                    && !live.due.contains_key(id)
                {
                    let from = live.recovered.get(id).map_or(clock, |last| last + RETRY);
                    live.due.insert(id.to_owned(), from);
                    live.recovered.insert(id.to_owned(), from.max(clock));
                }
            }
            // Another server or other keys need a new yes, even if the old ones come back.
            for row in &a.wallets.live.rows {
                if let Some(id) = row["wallet"].as_str()
                    && a.prefs
                        .live_updates
                        .get(id)
                        .is_some_and(|granted| row["binding"] != granted.as_str())
                {
                    a.prefs.live_updates.remove(id);
                }
            }
        }
        "wallets.live.sync"
            if (a.wallets.live.sync.as_ref()).is_some_and(|sync| sync.ticket.answers(a)) =>
        {
            let Some(Sync {
                wallet, stopped, ..
            }) = a.wallets.live.sync.take()
            else {
                return;
            };
            a.release_live_sync();
            let wanted = a.prefs.live_updates.contains_key(&wallet);
            let live = &mut a.wallets.live;
            live.after = a.clock + PAUSE;
            let mut again = |wait: f64| {
                if wanted {
                    live.due.insert(wallet.clone(), a.clock + wait);
                }
            };
            if stopped || r.error_detail["code"] == "project_operation_in_progress" {
                again(LATER);
                return;
            }
            let failed = r.error.is_some()
                || r.data["results"]
                    .as_array()
                    .is_none_or(|rows| rows.iter().any(|row| row["status"] == "error"));
            if failed && r.error_detail["code"] != "stale_context" {
                // What went wrong shows where every failed sync does, once the page re-reads.
                again(RETRY);
            }
            a.refresh_reads();
        }
        _ => {}
    }
}

fn set(a: &mut App, wallet: &str, binding: &str, on: bool) {
    if on {
        a.prefs
            .live_updates
            .insert(wallet.to_owned(), binding.to_owned());
    } else {
        a.prefs.live_updates.remove(wallet);
        a.wallets.live.due.remove(wallet);
        if a.wallets
            .live
            .sync
            .as_ref()
            .is_some_and(|sync| sync.wallet == wallet)
        {
            stop_sync(a);
        }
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
        t("connections:detail.live.connected")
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
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers};

    fn wallet() -> App {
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
        let id = a
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .expect("a request")
            .0
            .clone();
        answer(a, &id, kind, data);
        a.pump();
    }
    fn offered(binding: &str) -> Value {
        json!({"wallets": [{"wallet": "w", "binding": binding, "backend": "own", "state": "connecting"}]})
    }
    fn kinds(a: &App) -> Vec<(&str, &Value)> {
        a.sent.iter().map(|(k, args)| (k.as_str(), args)).collect()
    }
    fn notice(state: &str) -> Value {
        json!({"kind": CHANGED, "event": true, "data": {"wallets": ["w"], "state": state}})
    }

    #[test]
    fn nothing_is_switched_on_until_the_user_does_and_a_notice_syncs_that_wallet_once() {
        let mut a = wallet();
        step(&mut a);
        assert_eq!(kinds(&a)[0].1["on"], json!([]));
        respond(&mut a, KIND, offered("b1"));
        step(&mut a);
        assert_eq!(a.sent.len(), 1, "one local list");
        // A notice for a wallet without its switch starts nothing.
        on_event(&mut a, &notice("live"));
        step(&mut a);
        assert_eq!(a.sent.len(), 1);

        set(&mut a, "w", "b1", true);
        step(&mut a);
        assert_eq!(
            kinds(&a)[1].1["on"],
            json!([{"wallet": "w", "binding": "b1"}])
        );
        respond(&mut a, KIND, offered("b1"));
        on_event(&mut a, &notice("connecting"));
        step(&mut a);
        assert!(!syncing(&a), "a lost connection asks for no sync");
        assert_eq!(a.sent.len(), 3, "only for its wallets again");
        respond(&mut a, KIND, offered("b1"));
        on_event(&mut a, &notice("live"));
        on_event(&mut a, &notice("live"));
        step(&mut a);
        assert_eq!(a.sent.len(), 4);
        let (kind, args) = kinds(&a)[3];
        assert_eq!(kind, SYNC);
        assert_eq!(args["expected_wallet_id"], "w");
        assert_eq!(args["live_binding"], "b1");
        assert_eq!(args["process_journals"], false);
        assert_eq!(args["expected_scope"], a.expected_scope());
    }

    #[test]
    fn a_wallet_that_fails_does_not_hold_up_the_others() {
        let mut a = wallet();
        for id in ["a", "w"] {
            a.prefs.live_updates.insert(id.into(), "b1".into());
        }
        step(&mut a);
        respond(&mut a, KIND, json!({"wallets": []}));
        let mut changed = notice("live");
        changed["data"]["wallets"] = json!(["a", "w"]);
        on_event(&mut a, &changed);
        // Forget the page's own reads, as if they were answered, and let time pass.
        let turn = |a: &mut App, wait: f64| {
            a.pending.clear();
            a.clock += wait;
            a.wallets.live.request = None;
            a.wallets.live.asked = Some(asked(a));
            step(a);
            a.wallets.live.sync.as_ref().map(|sync| sync.wallet.clone())
        };
        assert_eq!(turn(&mut a, 0.0).as_deref(), Some("a"));
        respond(&mut a, SYNC, json!({"results": [{"status": "error"}]}));
        // Another notice for it changes nothing about its wait.
        on_event(&mut a, &changed);
        assert_eq!(turn(&mut a, PAUSE).as_deref(), Some("w"));
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        assert_eq!(turn(&mut a, PAUSE), None);
        assert_eq!(turn(&mut a, RETRY).as_deref(), Some("a"));
    }

    #[test]
    fn a_wallet_that_cannot_connect_gets_one_sync_at_a_time_to_recover() {
        let mut a = wallet();
        a.prefs.live_updates.insert("w".into(), "b1".into());
        let mut off = offered("b1");
        off["wallets"][0]["state"] = json!("off");
        let list = |a: &mut App| {
            a.pending.clear();
            a.wallets.live.request = None;
            a.wallets.live.asked = None;
            step(a);
            respond(a, KIND, off.clone());
            a.pending.clear();
            step(a);
        };
        list(&mut a);
        assert!(syncing(&a));
        respond(&mut a, SYNC, json!({"results": [{"status": "synced"}]}));
        // Still without a connection: no loop, the next try waits.
        a.clock += PAUSE;
        list(&mut a);
        assert!(!syncing(&a));
        a.clock += RETRY;
        a.pending.clear();
        step(&mut a);
        assert!(syncing(&a));
        // A wallet whose switch is off never gets one.
        let mut a = wallet();
        list(&mut a);
        assert!(!syncing(&a) && a.wallets.live.due.is_empty());
    }

    #[test]
    fn what_the_user_does_waits_for_a_live_sync_and_soon_stops_it() {
        let mut a = wallet();
        a.prefs.live_updates.insert("w".into(), "b1".into());
        step(&mut a);
        respond(&mut a, KIND, offered("b1"));
        on_event(&mut a, &notice("live"));
        // Nothing starts while another answer is still to come.
        let read = a.send_ticket("ui.loans.list", json!({}), "loans.list");
        step(&mut a);
        assert!(!syncing(&a));
        respond(&mut a, "ui.loans.list", json!({}));
        drop(read);
        step(&mut a);
        assert!(syncing(&a));
        let _ticket = a.send_ticket("ui.loans.list", json!({}), "loans.list");
        a.send("ui.network.offline", Value::Null, "app.offline");
        assert_eq!(a.wallets.live.held.len(), 1, "only the loans wait");
        step(&mut a);
        assert!(!a.sent.iter().any(|(kind, _)| kind == "ui.freshness.cancel"));
        a.clock += YIELD + 0.1;
        step(&mut a);
        let cancels = |a: &App| {
            a.sent
                .iter()
                .filter(|s| s.0 == "ui.freshness.cancel")
                .count()
        };
        assert_eq!(cancels(&a), 1);
        step(&mut a);
        assert_eq!(cancels(&a), 1);
        respond(&mut a, SYNC, json!({"results": [{"status": "cancelled"}]}));
        assert!(!syncing(&a) && a.wallets.live.held.is_empty());
        assert_eq!(a.wallets.live.due["w"], a.clock + LATER);
        // A lock or book switch lets go of what waits too.
        a.pending.clear();
        a.clock += LATER;
        step(&mut a);
        assert!(syncing(&a));
        // What the user gives up while it waits never reaches the daemon, and is answered.
        const TEST: &str = "ui.connections.exchange.test";
        let (id, _test) = a.send_ticket_id(TEST, json!({}), "wallets.add.exchange.test");
        assert_eq!(a.wallets.live.held.len(), 1);
        drop_answers(&mut a);
        let args = json!({"target_request_id": id});
        a.send(
            "ui.connections.exchange.cancel",
            args,
            "wallets.add.exchange.cancel",
        );
        assert!(a.wallets.live.held.is_empty());
        a.pump();
        assert!(!a.pending.contains_key(&id));

        a.send("ui.loans.list", json!({}), "loans.list");
        assert_eq!(a.wallets.live.held.len(), 1);
        a.reset_book_state();
        assert!(!syncing(&a) && a.wallets.live.held.is_empty());
    }

    #[test]
    fn offline_lock_and_another_server_withdraw_the_wallets() {
        let mut a = wallet();
        a.prefs.live_updates.insert("w".into(), "b1".into());
        step(&mut a);
        respond(&mut a, KIND, offered("b1"));
        a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(true);
        on_event(&mut a, &notice("live"));
        step(&mut a);
        assert_eq!(a.sent.len(), 2);
        assert_eq!(kinds(&a)[1].1["on"], json!([]));
        respond(&mut a, KIND, offered("b1"));
        // Back online the same switch connects again; behind the lock nothing is asked.
        a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(false);
        a.locked = true;
        step(&mut a);
        assert_eq!(a.sent.len(), 2);
        a.locked = false;
        a.wallets.live.due.clear();
        step(&mut a);
        assert_eq!(kinds(&a)[2].1["on"][0]["binding"], "b1");
        // The wallet moved to another server: its switch is off, also for the old one.
        respond(&mut a, KIND, offered("b2"));
        assert!(a.prefs.live_updates.is_empty());
        step(&mut a);
        assert_eq!(kinds(&a)[3].1["on"], json!([]));
    }
}
