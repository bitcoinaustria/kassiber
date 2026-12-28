//! routes/NodeConnectionDetail.tsx and ConnectionDetail.tsx's `NodeConnectionContainer`: the
//! detail page of a Lightning node connection (`isNodeConnection`: the connection declares the
//! `nodeSnapshot` capability).
//!
//! The overview and the channels are drawn from the synced book (`result`), so the page is
//! complete when it opens. The node itself is contacted only when the user presses Refresh: the
//! wallet sync first, then the live snapshot (`ui.connections.node.snapshot {connection}`),
//! which adds the node's identity, its recent forwards and a channel's fee policy.

mod channels;
mod chart;
mod model;
mod overview;
mod result;
mod sheet;
mod view;

use rune::{Cx, El, Key, KeyEvent, Tx};
use serde_json::{Value, json};

use super::conn::Conn;
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::tc;
use crate::theme::Tk;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Overview,
    Channels,
    Details,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Overview, Tab::Channels, Tab::Details];
    pub fn key(self) -> &'static str {
        match self {
            Tab::Overview => "overview",
            Tab::Channels => "channels",
            Tab::Details => "details",
        }
    }
}

type Asked = Vec<(String, Ticket)>;

/// Takes the connection whose request the answer `on_reply` is handling now belongs to.
fn answered(app: &mut App, queue: fn(&mut State) -> &mut Asked) -> Option<String> {
    let mut waiting = std::mem::take(queue(&mut app.wallets.node));
    let at = waiting.iter().position(|(_, ticket)| ticket.answers(app));
    let id = at.map(|at| waiting.remove(at).0);
    *queue(&mut app.wallets.node) = waiting;
    id
}

#[derive(Default)]
pub struct State {
    /// The connection this state belongs to; another connection starts fresh.
    pub conn_id: Option<String>,
    /// The latest snapshot a Refresh returned (`nodeSnapshotQuery.data`).
    pub live: Option<Value>,
    /// A Refresh is in flight (`isFetching`).
    pub fetching: bool,
    /// The last Refresh's error (`nodeSnapshotQuery.error.message`).
    pub error: Option<String>,
    pub tab: Tab,
    pub result: result::Card,
    /// The bar of the earnings chart under the pointer.
    pub chart_hover: Option<usize>,
    /// The channel whose detail sheet is open.
    pub open_channel: Option<String>,
    /// The copy button showing "Copied" (key, until app clock).
    pub copied: Option<(String, f64)>,
    /// What the last Refresh could not read of the node (`method_errors`).
    pub unread: Vec<String>,
    /// The connection of each snapshot read in flight, with its request. Kept across
    /// connections, so an answer finds the node it was asked of and no other's page.
    pub asked: Asked,
    /// The same for the wallet syncs that come first.
    pub syncing: Asked,
}

/// The connection with its live snapshot merged in (`resolvedConnection.node`).
fn node_value<'a>(app: &'a App, c: &'a Conn) -> Option<&'a Value> {
    app.wallets.node.live.as_ref().or(c.node.as_ref())
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>, c: &Conn) -> El {
    view::page(
        app,
        cx,
        tk,
        layer,
        c,
        node_value(app, c).map(model::Node::parse),
    )
}

impl State {
    /// Leaving the node's page: the tab, "Show closed", the open channel sheet and the copy
    /// check are `useState`s; the last Refresh's snapshot or error is the query's (kept).
    pub fn leave(&mut self) {
        let k = std::mem::take(self);
        *self = State {
            conn_id: k.conn_id,
            live: k.live,
            fetching: k.fetching,
            error: k.error,
            unread: k.unread,
            asked: k.asked,
            syncing: k.syncing,
            result: k.result,
            ..State::default()
        };
    }
}

/// Shows another tab, from its top.
fn open_tab(app: &mut App, tab: Tab) {
    let st = &mut app.wallets.node;
    (st.tab, st.open_channel, st.chart_hover) = (tab, None, None);
}

/// The node connection the current route shows.
fn current(app: &App) -> Option<Conn> {
    let id = super::route_id(app)?;
    super::conn::find(app, &id).filter(Conn::is_node)
}

pub(super) fn switch(app: &mut App, id: &str, tab: Tab) {
    let asked = std::mem::take(&mut app.wallets.node.asked);
    let syncing = std::mem::take(&mut app.wallets.node.syncing);
    app.wallets.node = State {
        conn_id: Some(id.to_owned()),
        tab,
        fetching: (asked.iter().chain(&syncing)).any(|(pending, _)| pending == id),
        asked,
        syncing,
        ..State::default()
    };
}

/// Keeps the state bound to the shown connection; expires the "Copied" label; reads the
/// balance checks (local, docs/reference/balance-checkpoints.md) a node's warning leads to.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(id) = super::route_id(app) else {
        return false;
    };
    let mut changed = false;
    if let Some(c) = current(app) {
        changed |= crate::wallets::checks::poll(app, &c);
    }
    if app.wallets.node.conn_id.as_deref() != Some(id.as_str()) {
        switch(app, &id, Tab::default());
        changed = true;
    }
    if let Some(c) = current(app) {
        changed |= result::poll(app, &c);
    }
    if let Some((_, until)) = app.wallets.node.copied {
        if app.clock >= until {
            app.wallets.node.copied = None;
            changed = true;
        } else {
            tx.wake_after(std::time::Duration::from_secs_f64(
                (until - app.clock).max(0.05),
            ));
        }
    }
    changed
}

/// The page's Refresh: syncs the node into the book, then reads its live snapshot. Contacts the
/// Lightning node (egress): only ever called from a press. A running refresh already shows on
/// the page, so a second press is ignored.
pub fn sync(app: &mut App, id: &str) {
    if app.wallets.node.fetching || app.busy.syncing {
        return;
    }
    let Some(c) = super::conn::find(app, id) else {
        return;
    };
    let mut args = json!({
        "wallet": c.label,
        "expected_wallet_id": c.id,
        "force_full": false,
        "process_journals": true,
    });
    args["expected_scope"] = app.expected_scope();
    let (_, ticket) = app.send_independent("ui.wallets.sync_checked", args, "wallets.node.sync");
    let st = &mut app.wallets.node;
    (st.fetching, st.error) = (true, None);
    st.unread.clear();
    st.syncing.push((id.to_owned(), ticket));
}

/// The node is in the book again: read the result from it, and the live snapshot from the
/// node, under the same press.
fn synced(app: &mut App, id: String) {
    if app.wallets.node.conn_id.as_deref() == Some(id.as_str()) {
        result::stale(app);
    }
    let (_, ticket) = app.send_independent(
        "ui.connections.node.snapshot",
        json!({ "connection": id }),
        "wallets.node.snapshot",
    );
    app.wallets.node.asked.push((id, ticket));
}

/// The node's methods a sync that finished only in part could not read.
fn unread(sync: &Value) -> Vec<String> {
    let results = sync["results"].as_array().into_iter().flatten();
    results
        .filter_map(|r| r["method_errors"].as_object())
        .flat_map(|errors| errors.keys().cloned())
        .collect()
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        result::TAG | result::ACTIVITY_TAG => result::on_reply(app, tag, r),
        "wallets.node.sync" => {
            let Some(id) = answered(app, |st| &mut st.syncing) else {
                return;
            };
            // Whatever the sync wrote, a failed one included, shows everywhere: in the
            // overview, the transactions, the balance checks and the readiness badges.
            app.refresh_reads();
            let label = super::conn::find(app, &id).map(|c| c.label);
            let refused = match &r.error {
                Some(e) => Some(e.clone()),
                None => {
                    let label = label.unwrap_or_default();
                    let (ok, message) =
                        super::detail::actions::sync_result_message(&r.data, &label);
                    if ok {
                        crate::shell::maint::record_journal_step(app, &r.data["journals"]);
                    }
                    (!ok).then_some(message)
                }
            };
            match refused {
                Some(e) => finish(app, &id, Err(e)),
                None => {
                    if app.wallets.node.conn_id.as_deref() == Some(id.as_str()) {
                        app.wallets.node.unread = unread(&r.data);
                    }
                    synced(app, id)
                }
            }
        }
        "wallets.node.snapshot" => {
            let Some(id) = answered(app, |st| &mut st.asked) else {
                return;
            };
            let outcome = match &r.error {
                Some(e) => Err(e.clone()),
                None => Ok(r.data.clone()),
            };
            finish(app, &id, outcome);
        }
        _ => {}
    }
}

/// Only the page of the node that was asked takes the outcome; the notice names that node.
fn finish(app: &mut App, id: &str, outcome: Result<Value, String>) {
    let ours = app.wallets.node.conn_id.as_deref() == Some(id);
    let label = super::conn::find(app, id)
        .map(|c| c.label)
        .unwrap_or_default();
    let (tone, title) = match &outcome {
        // `recordConnectionSyncFailed`: a condition in the centre and an error toast.
        Err(_) => (
            ToastTone::Error,
            tc(
                "chrome:notifications.condition.connectionSyncFailed.title",
                1,
                &[],
            ),
        ),
        // The page says what is missing.
        Ok(_) if ours && !app.wallets.node.unread.is_empty() => (
            ToastTone::Warning,
            crate::i18n::t("connections:node.refreshedInPart"),
        ),
        // `recordConnectionSynced`.
        Ok(_) => (
            ToastTone::Success,
            crate::i18n::t("chrome:notifications.result.connectionSynced.title"),
        ),
    };
    if ours {
        let st = &mut app.wallets.node;
        st.fetching = false;
        match outcome {
            Err(e) => st.error = Some(e),
            Ok(snapshot) => {
                st.error = None;
                if snapshot.is_object() {
                    st.live = Some(snapshot);
                }
            }
        }
    }
    let at = app.clock;
    app.shell.note(&title, Some(label.clone()), tone, at);
    app.toast(tone, &title, Some(label), Some("wallets-node-sync"));
}

/// Escape closes the channel sheet (the innermost overlay), or the balance checks' Add balance
/// dialog.
pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if current(app).is_some() && crate::wallets::checks::on_key(app, ev) {
        return true;
    }
    if app.wallets.node.open_channel.is_some() && matches!(ev.key, Key::Escape) {
        app.wallets.node.open_channel = None;
        return true;
    }
    false
}

/// Headless: bind the state and read the result (the snapshot waits for a press).
pub fn prime(app: &mut App, c: &Conn) {
    if app.wallets.node.conn_id.as_deref() != Some(c.id.as_str()) {
        switch(app, &c.id, Tab::default());
    }
    result::poll(app, c);
}

// ---- Scenes ----------------------------------------------------------------------------------

/// The seeded "Regtest Lightning Node" (forks/node/seed-node.sh) on the current book.
fn open_node(a: &mut App) {
    if let Some(id) = super::scene_id_by_label(a, "Regtest Lightning Node") {
        super::scene_route(a, &format!("/connections/{id}"));
    }
}

/// SYNTHETIC: a populated snapshot (model::synthetic) as if a Refresh had returned it.
fn open_populated(a: &mut App, tab: Tab) {
    open_node(a);
    if let Some(id) = a
        .wallets
        .node
        .conn_id
        .clone()
        .or_else(|| super::route_id(a))
    {
        switch(a, &id, tab);
        result::show(a, &id, &result::synthetic());
    }
    a.wallets.node.live = Some(model::synthetic());
    a.wallets.node.tab = tab;
}

pub const SCENES: &[crate::app::Scene] = &[
    // The node as the book has it: never refreshed, no snapshot.
    ("wallets-node", |a| open_node(a)),
    ("wallets-node-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_node(a);
    }),
    ("wallets-node-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_node(a);
    }),
    // A Refresh in flight on a node without a snapshot (state only: nothing is sent).
    ("wallets-node-loading", |a| {
        open_node(a);
        a.wallets.node.fetching = true;
    }),
    // SYNTHETIC: the last Refresh failed.
    ("wallets-node-error", |a| {
        open_node(a);
        a.wallets.node.error = Some("lnd backend is not configured for this wallet".into());
    }),
    // SYNTHETIC: the last Refresh could not read everything.
    ("wallets-node-partial", |a| {
        open_populated(a, Tab::Channels);
        a.wallets.node.unread = vec!["bkpr-listincome".into(), "listforwards".into()];
    }),
    ("wallets-node-populated", |a| {
        open_populated(a, Tab::Overview)
    }),
    ("wallets-node-channels", |a| {
        open_populated(a, Tab::Channels)
    }),
    ("wallets-node-sheet", |a| {
        open_populated(a, Tab::Channels);
        a.wallets.node.open_channel = Some("101x1x0".into());
    }),
    ("wallets-node-sheet-private", |a| {
        open_populated(a, Tab::Channels);
        a.wallets.node.open_channel = Some("188x1x0".into());
    }),
    ("wallets-node-details", |a| open_populated(a, Tab::Details)),
    // The pointer on one month of the chart.
    ("wallets-node-hover", |a| {
        open_populated(a, Tab::Overview);
        a.wallets.node.chart_hover = Some(2);
    }),
    // A node no sync has stored a result for.
    ("wallets-node-never-synced", |a| {
        open_populated(a, Tab::Overview);
        let id = a.wallets.node.conn_id.clone().unwrap_or_default();
        result::show(a, &id, &json!({ "now": null }));
    }),
    ("wallets-node-populated-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_populated(a, Tab::Overview);
    }),
    ("wallets-node-populated-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_populated(a, Tab::Overview);
    }),
    ("wallets-node-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        open_populated(a, Tab::Overview);
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers, quiet_app};
    use crate::app::{Privacy, Route};

    /// The book with two nodes, unlocked, nothing asked yet.
    fn nodes() -> App {
        let mut a = quiet_app();
        a.locked = false;
        let node = |id: &str| json!({"id": id, "label": format!("Node {id}"), "kind": "lnd", "capabilities": ["nodeSnapshot"]});
        a.reads.insert(
            "ui.overview.snapshot".into(),
            Reply {
                kind: "ui.overview.snapshot".into(),
                data: json!({"connections": [node("first"), node("other")]}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        a
    }
    fn asked(a: &App, kind: &str) -> Vec<String> {
        a.pending
            .iter()
            .filter(|(_, p)| p.1 == kind)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Refresh syncs the book, then reads the live snapshot, each asked once however often
    /// it is pressed; the answers find the node they were asked for after a look at another.
    #[test]
    fn returning_to_a_refreshing_node_keeps_its_request_until_the_reply() {
        const SYNC: &str = "ui.wallets.sync_checked";
        const SNAPSHOT: &str = "ui.connections.node.snapshot";
        let mut a = nodes();
        switch(&mut a, "first", Tab::Overview);
        sync(&mut a, "first");
        let id = asked(&a, SYNC).pop().unwrap();
        drop_answers(&mut a);

        switch(&mut a, "other", Tab::Channels);
        assert!(!a.wallets.node.fetching);
        switch(&mut a, "first", Tab::Channels);
        assert!(a.wallets.node.fetching);
        sync(&mut a, "first");
        assert_eq!(asked(&a, SYNC).len(), 1);
        assert!(asked(&a, SNAPSHOT).is_empty());

        let done = json!({"results": [{"wallet": "Node first", "status": "synced"}]});
        answer(&mut a, &id, SYNC, done);
        a.pump();
        assert!(a.wallets.node.fetching);
        // The rest of the app shows what the sync wrote too.
        assert_eq!(asked(&a, "status").len(), 1);
        let id = asked(&a, SNAPSHOT).pop().unwrap();
        drop_answers(&mut a);
        let snapshot = json!({"alias": "first"});
        answer(&mut a, &id, SNAPSHOT, snapshot.clone());
        a.pump();
        assert!(!a.wallets.node.fetching);
        assert_eq!(a.wallets.node.live, Some(snapshot));

        // A node that refuses the sync is not asked for its snapshot.
        sync(&mut a, "first");
        let id = asked(&a, SYNC).pop().unwrap();
        drop_answers(&mut a);
        let refused = json!({"results": [{"wallet": "Node first", "status": "error"}]});
        answer(&mut a, &id, SYNC, refused);
        a.pump();
        assert!(!a.wallets.node.fetching && a.wallets.node.error.is_some());
        assert!(asked(&a, SNAPSHOT).is_empty());

        // What the node left unanswered stays on the page although its snapshot came.
        sync(&mut a, "first");
        let id = asked(&a, SYNC).pop().unwrap();
        drop_answers(&mut a);
        let part = json!({"results": [{"wallet": "Node first", "status": "partial",
            "method_errors": {"listforwards": "timed out"}}]});
        answer(&mut a, &id, SYNC, part);
        a.pump();
        let id = asked(&a, SNAPSHOT).pop().unwrap();
        drop_answers(&mut a);
        answer(&mut a, &id, SNAPSHOT, json!({"alias": "first"}));
        a.pump();
        assert!(!a.wallets.node.fetching && a.wallets.node.error.is_none());
        assert_eq!(a.wallets.node.unread, ["listforwards"]);

        // An answer the page no longer waits for is not taken for a newer request's.
        sync(&mut a, "first");
        let old = asked(&a, SYNC).pop().unwrap();
        a.wallets.node = State::default();
        switch(&mut a, "first", Tab::Overview);
        sync(&mut a, "first");
        drop_answers(&mut a);
        answer(&mut a, &old, SYNC, json!({"results": []}));
        a.pump();
        assert!(a.wallets.node.fetching && a.wallets.node.error.is_none());
        assert!(asked(&a, SNAPSHOT).is_empty());
    }

    fn page(a: &App, cx: &mut Cx<App>) -> El {
        let c = super::super::conn::find(a, "first").unwrap();
        let mut layer = vec![];
        let page = view(a, cx, &a.tk(), &mut layer, &c);
        rune_kit::root(page, layer)
    }

    /// The line stays the one drawn until the answer for the range just pressed is there; that
    /// answer is another picture and draws itself, the end dot last.
    #[test]
    fn another_range_draws_its_line_when_its_answer_is_there() {
        let start = || {
            let mut a = nodes();
            a.route = Route("/connections/first".into());
            a.prefs.privacy = Privacy::Normal;
            switch(&mut a, "first", Tab::Overview);
            result::show(&mut a, "first", &result::synthetic());
            a
        };
        let size = (1600.0, 1400.0);
        let mut rt = rune::App::new(rune::AppSpec::new("node", size, start, page))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        let pictures = |rt: &rune::Runtime<App>| -> Vec<String> {
            let of = |key: &str| key.strip_prefix("node-chart-").map(str::to_owned);
            (rt.elements().iter())
                .filter(|e| !e.exiting)
                .filter_map(|e| e.key.as_deref().and_then(of))
                .filter(|key| key.contains("20"))
                .collect()
        };
        let before = pictures(&rt);
        assert_eq!(before.len(), 1, "{before:?}");
        rt.click("node-range-30d");
        rt.settle_all();
        assert_eq!(pictures(&rt), before, "its answer is still on the way");
        rt.update(|a, _| {
            let crate::wallets::detail::Read::Ready(Some(report)) =
                &mut a.wallets.node.result.report.read
            else {
                panic!("a report");
            };
            report.steps.remove(0);
        });
        rt.frame(1.0 / 60.0);
        let after = pictures(&rt);
        assert!(after.len() == 1 && after != before, "{after:?}");
        for _ in 0..180 {
            rt.frame(1.0 / 60.0);
        }
        let commits = rt.stats.commits;
        rt.frame(1.0);
        assert_eq!(rt.stats.commits, commits, "a drawn chart rests");
    }

    /// The overview from the book alone: it asks no node, stays inside a narrow and a wide
    /// column, and shows no amount, bar height or share once everything is hidden.
    #[test]
    fn the_overview_fits_its_column_and_hides_every_amount() {
        let start = || {
            let mut a = nodes();
            a.route = Route("/connections/first".into());
            a.prefs.privacy = Privacy::Normal;
            switch(&mut a, "first", Tab::Overview);
            result::show(&mut a, "first", &result::synthetic());
            a.wallets.node.chart_hover = Some(2);
            a.sent.clear();
            a
        };
        for size in [(440.0, 3000.0), (1600.0, 1400.0)] {
            let mut rt = rune::App::new(rune::AppSpec::new("node", size, start, page))
                .headless_runtime(size, rune::Env::new(true, 1.0));
            for _ in 0..3 {
                rt.frame(1.0 / 60.0);
            }
            // The balance, the result, what can be sent, the best channel's result, and the
            // hovered month's fees.
            let amounts = [
                "0.19652811",
                "0.00275340",
                "0.12350000",
                "0.00280365",
                "0.00071500",
            ];
            let shown = |rt: &rune::Runtime<App>| -> String {
                rt.elements()
                    .iter()
                    .filter(|e| !e.exiting)
                    .flat_map(|e| [&e.text, &e.label, &e.help, &e.accessible_name])
                    .flatten()
                    .fold(String::new(), |all, s| all + s + "\n")
            };
            let all = shown(&rt);
            for amount in amounts {
                assert!(all.contains(amount), "{amount} at {size:?}");
            }
            for key in [
                "node-balance",
                "node-now",
                "node-result",
                "node-chart-plot",
                "node-chart-tip",
                "node-range-all",
                "node-channels",
                "node-channel-101x1x0",
                "node-activity",
            ] {
                let els = rt.elements();
                let e = els.iter().find(|e| e.key.as_deref() == Some(key));
                let [x, _, w, _] = e.unwrap_or_else(|| panic!("{key} at {size:?}")).rect;
                assert!(
                    x >= 0.0 && x + w <= size.0 + 1.0,
                    "{key} {x} {w} at {size:?}"
                );
            }
            rt.update(|a, _| a.prefs.privacy = Privacy::HideAll);
            rt.settle_all();
            rt.frame(1.0 / 60.0);
            let all = shown(&rt);
            for amount in amounts {
                assert!(!all.contains(amount), "{amount} still at {size:?}");
            }
            assert!(rt.find("node-chart-plot").is_none());
            assert!(
                rt.state
                    .sent
                    .iter()
                    .all(|(kind, _)| kind != "ui.wallets.sync_checked")
            );
        }
    }

    /// A fee no one knows, a period without a sync and a policy without a rate are told as
    /// what they are, never as nothing or zero.
    #[test]
    fn what_the_book_does_not_know_is_not_told_as_zero() {
        let shown = |tab: Tab, change: fn(&mut Value), open: bool| -> String {
            let size = (1600.0, 1400.0);
            let mut rt = rune::App::new(rune::AppSpec::new("node", size, nodes, page))
                .headless_runtime(size, rune::Env::new(true, 1.0));
            rt.update(|a, _| {
                a.route = Route("/connections/first".into());
                a.prefs.privacy = Privacy::Normal;
                switch(a, "first", tab);
                let mut report = result::synthetic();
                change(&mut report);
                result::show(a, "first", &report);
                a.wallets.node.live = Some(json!({"channels": [
                    {"id": "101x1x0", "state": "active", "baseFeeMsat": 1000}
                ]}));
                a.wallets.node.open_channel = open.then(|| "101x1x0".into());
            });
            for _ in 0..3 {
                rt.frame(1.0 / 60.0);
            }
            (rt.elements().iter().filter_map(|e| e.text.clone()))
                .fold(String::new(), |all, s| all + &s + "\n")
        };
        let say = |key: &str| crate::i18n::t(&format!("connections:node.result.{key}"));
        let nothing_known = |report: &mut Value| {
            for key in [
                "routingIncomeMsat",
                "rebalanceFeesMsat",
                "onchainFeesMsat",
                "resultMsat",
            ] {
                report["summary"][key] = 0.into();
            }
        };
        let page = shown(Tab::Overview, nothing_known, false);
        assert!(!page.contains(&say("nothing")));
        assert!(page.contains(&tc("connections:node.result.unknown", 1, &[])));

        // A balance without the on-chain part says that the part is missing.
        let unread = |report: &mut Value| report["now"]["onchainMsat"] = Value::Null;
        let unknown = format!("\n{}\n", say("unknownFee"));
        assert!(shown(Tab::Overview, unread, false).contains(&unknown));
        assert!(!shown(Tab::Overview, |_| (), false).contains(&unknown));

        let never = |report: &mut Value| report["summary"] = Value::Null;
        for open in [false, true] {
            let page = shown(Tab::Channels, never, open);
            let times = page.matches(&say("notCovered")).count();
            assert_eq!(times, 1 + usize::from(open), "{page}");
        }
        assert!(shown(Tab::Channels, |_| (), true).contains("0 ppm + 1,000 msat"));
    }
}
