//! The desktop owns the consent lifetime. Only the daemon opens connections.
//! A local catalogue alone never schedules a job.
use super::{marks, route_id};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::t,
    theme::Tk,
};
use rune::{El, Tx};
use serde_json::{Value, json};
use std::time::Duration;

const KIND: &str = "ui.wallets.watch";
#[derive(Default)]
pub(crate) struct State {
    pub unlocked: bool,
    pub list: Vec<Value>,
    pub page: usize,
    catalog: Option<Ticket>,
    generation: Option<u64>,
    live: Option<Value>,
    ready: bool,
    request: Option<Ticket>,
    due: bool,
    extend: bool,
    next: f64,
    after: f64,
    queue: std::collections::VecDeque<Value>,
    job: Option<Job>,
}
struct Job {
    id: String,
    ticket: Ticket,
    reason: Reason,
}
enum Reason {
    Live,
    Unlock(Value),
}
fn online(a: &App) -> bool {
    a.read("ui.network.offline")
        .is_some_and(|v| v["offline"] == false && v["environment_blocked"] == false)
        && !a.locked
        && a.demo.active.is_none()
        && !a.demo.preview
}
pub fn running(a: &App) -> bool {
    a.wallets.watch.job.is_some()
}
pub fn enabled(a: &App, w: &Value) -> bool {
    key(a, w).is_some_and(|k| {
        a.prefs
            .wallet_options
            .get(&k)
            .is_some_and(|v| v == "unlock")
    })
}
fn key(a: &App, w: &Value) -> Option<String> {
    marks::key(
        a,
        w["id"].as_str()?,
        w["binding"].as_str().filter(|v| v.len() == 64)?,
    )
}
pub fn set(a: &mut App, w: &Value, on: bool) {
    if a.locked || a.prefs.hide_sensitive() || !a.wallets.watch.list.contains(w) {
        return;
    }
    let Some(k) = key(a, w) else { return };
    if on {
        a.prefs.wallet_options.insert(k.clone(), "unlock".into());
    } else {
        a.prefs.wallet_options.remove(&k);
        a.wallets.watch.queue.retain(|v| v != w);
        if let Some(Job {
            id,
            reason: Reason::Unlock(target),
            ..
        }) = &a.wallets.watch.job
            && target == w
        {
            a.send(
                "ui.freshness.cancel",
                json!({"target_request_id":id}),
                "wallets.watch.cancel",
            );
        }
    }
    if !crate::persist::save_wallet_options(a) {
        // A failed opt-in stays off. A failed revocation still applies to
        // this process, and the warning calls out the previous disk state.
        a.prefs.wallet_options.remove(&k);
        a.toast(
            ToastTone::Warning,
            &t("chrome:watch.unsaved"),
            None,
            Some("watch-preferences"),
        );
    }
}
fn stop(a: &mut App) {
    let s = &mut a.wallets.watch;
    if s.live.take().is_none() {
        return;
    }
    s.request = None;
    s.due = false;
    s.ready = false;
    s.extend = false;
    if !a.locked {
        if let Some(Job {
            id,
            reason: Reason::Live,
            ..
        }) = &s.job
        {
            let args = json!({"target_request_id":id});
            a.send("ui.freshness.cancel", args, "wallets.watch.cancel");
        }
        a.send(KIND, json!({"action":"stop"}), "wallets.watch.stop");
    }
}
pub(super) fn leave(a: &mut App, from: &str) {
    if from.starts_with("/connections/") && a.route.path() != from {
        stop(a)
    }
}
fn call(a: &mut App, action: &str) {
    let Some(v) = a.wallets.watch.live.as_ref() else {
        return;
    };
    let args =
        json!({"wallet":v["id"],"binding":v["binding"],"consent":action=="start","action":action});
    let ticket = a.send_ticket(KIND, args, "wallets.watch.live");
    a.wallets.watch.request = Some(ticket);
}
fn start(a: &mut App, v: &Value) {
    if !online(a)
        || a.prefs.hide_sensitive()
        || super::focused(a)
        || !a.wallets.watch.list.contains(v)
        || route_id(a).as_deref() != v["id"].as_str()
        || a.wallets.watch.live.is_some()
    {
        return;
    }
    a.wallets.watch.live = Some(v.clone());
    a.wallets.watch.after = 0.;
    call(a, "start");
}
fn failed(a: &mut App) {
    a.toast(
        ToastTone::Warning,
        &t("chrome:watch.failed"),
        None,
        Some("watch-failed"),
    );
}
pub(super) fn reply(a: &mut App, tag: &str, r: &Reply) {
    let s = &a.wallets.watch;
    match tag {
        "wallets.watch.catalog" if s.catalog.as_ref().is_some_and(|t| t.answers(a)) => {
            let s = &mut a.wallets.watch;
            s.catalog = None;
            if s.generation != Some(a.book_generation) {
                return;
            }
            s.list = r.data["wallets"].as_array().cloned().unwrap_or_default();
            s.page = s.page.min(s.list.len().saturating_sub(1) / 6);
            if s.live.as_ref().is_some_and(|v| !s.list.contains(v)) {
                stop(a);
            }
        }
        "wallets.watch.live" if s.request.as_ref().is_some_and(|t| t.answers(a)) => {
            let s = &mut a.wallets.watch;
            s.request = None;
            if r.error.is_some() {
                stop(a);
                failed(a);
                return;
            }
            s.ready = r.data["ready"] == true;
            s.due |= r.data["changed"] == true;
            s.next = a.clock + 2.;
        }
        "wallets.watch.sync" if s.job.as_ref().is_some_and(|job| job.ticket.answers(a)) => {
            let s = &mut a.wallets.watch;
            let live = s
                .job
                .take()
                .is_some_and(|job| matches!(job.reason, Reason::Live));
            let error = r.error.is_some()
                || r.data["results"].as_array().is_none_or(|rows| {
                    rows.is_empty() || rows.iter().any(|v| v["status"] == "error")
                });
            if error {
                if live && s.live.is_some() {
                    stop(a);
                }
                if r.error_detail["code"] != "cancelled" {
                    failed(a)
                }
            } else if live && s.live.is_some() {
                s.extend = true;
            }
            a.refresh_reads();
        }
        _ => {}
    }
}
pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if a.locked || a.shell.book.is_none() {
        return false;
    }
    let s = &a.wallets.watch;
    if s.live.as_ref().is_some_and(|v| {
        !online(a) || a.prefs.hide_sensitive() || v["id"].as_str() != route_id(a).as_deref()
    }) {
        stop(a);
        return true;
    }
    if !online(a) && a.read("ui.network.offline").is_some() {
        a.wallets.watch.unlocked = false;
        a.wallets.watch.queue.clear();
    }
    let s = &a.wallets.watch;
    let busy = a.refreshing_book()
        || a.busy.syncing
        || a.busy.processing
        || a.wallets.detail.syncing
        || a.wallets.node.fetching
        || s.job.is_some();
    if busy {
        if s.live.is_some() && s.request.is_none() {
            if a.clock >= s.next {
                call(a, "poll");
                return true;
            }
            tx.wake_after(Duration::from_secs(2));
        }
        return false;
    }
    if s.generation != Some(a.book_generation) && s.catalog.is_none() {
        let ticket = a.send_ticket(KIND, json!({"action":"catalog"}), "wallets.watch.catalog");
        let s = &mut a.wallets.watch;
        s.generation = Some(a.book_generation);
        s.catalog = Some(ticket);
        return true;
    }
    if s.catalog.is_some() || !online(a) {
        return false;
    }
    if s.unlocked {
        let q = s.list.iter().filter(|v| enabled(a, v)).cloned().collect();
        a.wallets.watch.queue = q;
        a.wallets.watch.unlocked = false;
        return true;
    }
    if s.request.is_some() {
        return false;
    }
    if s.live.is_some() {
        if s.extend {
            a.wallets.watch.extend = false;
            call(a, "extend");
            return true;
        }
        if a.clock >= s.next {
            call(a, "poll");
            return true;
        }
        tx.wake_after(Duration::from_secs_f64((s.next - a.clock).clamp(0.1, 2.)));
    }
    if super::focused(a)
        || super::detail::editing_or_reviewing(a)
        || a.wallets.mark.is_some()
        || crate::wallets::add::showing(a)
        || a.shell.settings_open
        || a.detail.open.is_some()
    {
        return false;
    }
    let s = &mut a.wallets.watch;
    let live = s.live.is_some() && s.due && a.clock >= s.after;
    let target = if live {
        s.due = false;
        s.after = a.clock + 10.;
        s.live.clone()
    } else {
        s.queue.pop_front()
    };
    let Some(w) = target else { return false };
    if !s.list.contains(&w) || (!live && !enabled(a, &w)) {
        return true;
    }
    let args = json!({"wallet":w["id"],"watch_binding":w["binding"],"force_full":false,"process_journals":false,"expected_scope":a.expected_scope()});
    let (id, ticket) = a.send_ticket_id("ui.wallets.sync", args, "wallets.watch.sync");
    a.wallets.watch.job = Some(Job {
        id,
        ticket,
        reason: if live {
            Reason::Live
        } else {
            Reason::Unlock(w)
        },
    });
    true
}

pub fn current(a: &App) -> Option<(&Value, bool, bool)> {
    let id = route_id(a)?;
    let s = &a.wallets.watch;
    let w = s.list.iter().find(|v| v["id"] == id)?;
    if a.prefs.hide_sensitive() || a.locked || super::focused(a) {
        return None;
    }
    Some((w, s.live.as_ref() == Some(w), online(a)))
}
pub fn toggle(a: &mut App, w: &Value) {
    a.shell.popup = None;
    if a.wallets.watch.live.as_ref() == Some(w) {
        stop(a)
    } else {
        start(a, w)
    }
}
pub fn status(a: &App, tk: &Tk) -> Option<El> {
    let s = &a.wallets.watch;
    let v = s.live.as_ref()?;
    if v["id"].as_str() != route_id(a).as_deref() {
        return None;
    }
    let key = if s.job.is_some() {
        "chrome:shell.freshness.syncing"
    } else if super::detail::editing_or_reviewing(a) {
        "chrome:watch.paused"
    } else if s.ready {
        "chrome:watch.live"
    } else {
        "chrome:watch.starting"
    };
    Some(rune::text(t(key)).font(tk.txs(500.)).color(if s.ready {
        tk.good.text
    } else {
        tk.muted_fg
    }))
}

#[cfg(feature = "pro")]
pub(super) fn scene(a: &mut App) {
    a.wallets.watch = State {
        generation: Some(a.book_generation),
        list: vec![
            json!({"id":a.wallets.detail.wallet,"backend":"Electrum","binding":"0".repeat(64)}),
        ],
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, Route, tests::quiet_app};
    fn state() -> App {
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        a.locked = false;
        a.shell.book = Some("test-book".into());
        a.prefs.privacy = Privacy::Normal;
        for (kind, data) in [
            (
                "ui.network.offline",
                json!({"offline":false,"environment_blocked":false}),
            ),
            (
                "ui.profiles.snapshot",
                json!({"activeProfileId":"p","activeWorkspaceId":"ws"}),
            ),
        ] {
            a.reads.insert(
                kind.into(),
                Reply {
                    kind: kind.into(),
                    data,
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
        }
        a.wallets.watch.list = vec![
            json!({"id":"w","binding":"a".repeat(64)}),
            json!({"id":"x","binding":"b".repeat(64)}),
        ];
        a.wallets.watch.generation = Some(a.book_generation);
        a.sent.clear();
        a
    }
    fn runtime() -> rune::Runtime<App> {
        let size = (900., 720.);
        rune::App::new(rune::AppSpec::new("watch", size, state, |_, _| rune::el()))
            .headless_runtime(size, rune::Env::new(true, 1.))
    }
    #[test]
    fn only_a_real_unlock_consumes_the_device_opt_in_once() {
        runtime().update(|a, tx| {
            let w = a.wallets.watch.list[0].clone();
            a.wallets.watch.unlocked = true;
            poll(a, tx);
            poll(a, tx);
            assert!(a.sent.is_empty());
            set(a, &w, true);
            poll(a, tx);
            assert!(a.sent.is_empty());
            let mut changed = w.clone();
            changed["binding"] = json!("c".repeat(64));
            assert!(!enabled(a, &changed));
            a.wallets.watch.unlocked = true;
            for _ in 0..4 {
                poll(a, tx);
            }
            assert_eq!(a.sent.len(), 1);
            assert_eq!(a.sent[0].0, "ui.wallets.sync");
            let args = &a.sent[0].1;
            assert_eq!(args["wallet"], "w");
            assert_eq!(args["process_journals"], false);
            assert_eq!(args["watch_binding"], w["binding"]);
            assert_eq!(args["expected_scope"]["profile_id"], "p");
            assert!(!a.wallets.watch.unlocked && a.wallets.watch.queue.is_empty());
        })
    }
    #[test]
    fn offline_unlock_does_not_catch_up_and_live_is_revoked_on_leave() {
        runtime().update(|a, tx| {
            let w = a.wallets.watch.list[0].clone();
            set(a, &w, true);
            a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(true);
            a.wallets.watch.unlocked = true;
            poll(a, tx);
            start(a, &w);
            a.reads.get_mut("ui.network.offline").unwrap().data["offline"] = json!(false);
            poll(a, tx);
            assert!(a.sent.is_empty());
            start(a, &w);
            assert_eq!(a.sent[0].0, KIND);
            assert_eq!(a.sent[0].1["consent"], true);
            assert_eq!(a.sent[0].1["expected_scope"]["profile_id"], "p");
            a.route = Route("/connections/x".into());
            poll(a, tx);
            assert_eq!(a.sent[1].1["action"], "stop");
            assert!(a.wallets.watch.live.is_none());
            a.route = Route("/connections/w".into());
            poll(a, tx);
            assert_eq!(a.sent.len(), 2);
        })
    }
}
