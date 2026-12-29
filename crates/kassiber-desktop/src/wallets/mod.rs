//! Wallets: the connections list (`/connections`), a connection's detail (`/connections/<id>`,
//! the node variant for Lightning nodes), imports (`/imports`) and the Add connection flow.
//!
//! Registered in `main.rs` (view, poll, keys, scenes) and `app.rs` (state, replies) through the
//! functions below. Submodules:
//! - `conn`: the connection record and lib/connectionDisplay.ts helpers.
//! - `common`: status pill, asset badge, logos, headless pump helpers.
//! - `live`: live updates over the wallet's own Electrum server (Rust only).
//! - `list`: routes/Connections.tsx (+ components/kb/wallets/Wallets*).
//! - `imports`: routes/Imports.tsx (+ shadcnblocks/settings-integrations4).
//! - `columns`: any table's columns matched to the book's fields (Rust only).
//! - `detail`: routes/ConnectionDetail.tsx (wallet detail and its panels).
//! - `coverage`, `sources`: lib/sourceCoverage.ts and the Coverage card (SourceCoverageCard.tsx);
//!   `behind`: the `sources.behind` Needs attention read.
//! - `checks`: the Balance checks card and the book-wide balance check read.
//! - `node`: routes/NodeConnectionDetail.tsx (+ ConnectionDetail's NodeConnectionContainer).
//! - `add`: components/kb/AddConnectionDialog.tsx (both steps, every setup form);
//!   `add::btcpay` and `add::exchange` the BTCPay / exchange setup panels and ExchangeSyncCard.
//! - `assets`: components/kb/assets/* (the asset scope notice of the exchange card and of an
//!   import result).
//! - `reimport`: an import's counts and kept values, the changed-rows refusal and its answers
//!   (Rust only).
//! - `asset_choice`: the asset question before a new provider wallet's import (Rust only).

mod account_groups;
pub mod add;
pub mod asset_choice;
pub mod assets;
pub mod behind;
mod bulk;
pub mod checks;
pub mod columns;
pub mod common;
pub mod conn;
pub mod coverage;
pub mod detail;
pub mod groups;
pub mod icon;
pub mod imports;
pub mod list;
pub mod live;
pub mod node;
pub mod reimport;
pub mod sources;
pub mod store_link;
pub mod store_methods;
pub(crate) mod tree;
pub(crate) mod upkeep;

use rune::{Cx, El, KeyEvent, Tx};

use crate::app::{App, Reply};
use crate::theme::Tk;

/// This area's UI state (`app.wallets`).
#[derive(Default)]
pub struct Ui {
    tree: tree::State,
    pub list: list::State,
    account_groups: account_groups::State,
    // A submitted edit can commit after the editor or the entire list closes.
    group_write: Option<account_groups::Submitted>,
    pub imports: imports::State,
    pub columns: columns::State,
    pub detail: detail::State,
    pub node: node::State,
    pub live: live::State,
    pub upkeep: upkeep::State,
    pub add: add::State,
    pub assets: assets::State,
    /// The Coverage card on a wallet's page.
    pub sources: sources::State,
    /// The shell's `sources.behind` read: the period end (the previous calendar year's) and how
    /// many sources do not reach it, once a read answered.
    pub behind: Option<(String, u64)>,
    /// Successful file imports this session (the Coverage card judges the one after its Import).
    pub imports_done: u64,
    /// Balance checks: the open book's, and the card on a connection's page.
    pub checks: checks::State,
    /// Parsed `ui.overview.snapshot` connections cache, dropped on book reset / lock.
    pub(super) conn_cache: std::cell::RefCell<conn::Cache>,
}

impl Ui {
    /// Cancel only outstanding page reads. Keep the last committed view while
    /// the new generation loads and leave explicit user actions alone.
    pub(crate) fn invalidate_page_reads(&mut self) {
        self.detail.invalidate_page_reads();
        self.sources.read_ticket = None;
        self.list.groups_ticket = None;
        self.checks.card.read_ticket = None;
    }
}

/// Whether this area renders `path` (the route without its query).
pub fn owns(path: &str) -> bool {
    path == "/connections"
        || path.starts_with("/connections/")
        || path == "/imports"
        || path == columns::ROUTE
}

/// The connection id of a `/connections/<id>` route.
pub fn route_id(app: &App) -> Option<String> {
    app.route
        .path()
        .strip_prefix("/connections/")
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_owned())
}

/// The page for a route this area owns. Overlays (menus, dialogs, sheets) go into `layer`.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let path = app.route.path();
    let page = if path == "/imports" {
        imports::view(app, cx, tk, layer)
    } else if path == columns::ROUTE {
        columns::view(app, tk, layer)
    } else if account_groups::route(app).is_some() {
        account_groups::view(app, cx, tk, layer)
    } else if let Some(id) = route_id(app) {
        match conn::snapshot(app) {
            None => detail::skeleton(tk),
            Some(_) => match conn::find(app, &id) {
                None => detail::not_found(app, tk, &id),
                Some(c) if c.is_node() => node::view(app, cx, tk, layer, &c),
                Some(c) => detail::view(app, cx, tk, layer, &c),
            },
        }
    } else if app.wallets.add.exchange.card_scene {
        add::exchange::card_scene_view(app, cx, tk)
    } else {
        list::view(app, cx, tk, layer)
    };
    // The Add connection dialog mounts over every Wallets route (the Overview mounts its own).
    if app.ov.add_open {
        add::dialog(app, cx, tk, layer);
    }
    page
}

/// Every frame: start the reads the current route needs (local reads only), advance timers.
/// True when anything changed.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    tree::poll(app);
    let mut changed = add::poll(app, tx);
    changed |= live::poll(app, tx);
    changed |= upkeep::poll(app, tx);
    changed |= add::exchange::upkeep::poll(app, tx);
    if !owns(app.route.path()) {
        return changed;
    }
    changed |= account_groups::poll(app);
    changed |= list::poll(app, tx);
    changed |= imports::poll(app, tx);
    changed |= columns::poll(app, tx);
    changed |= detail::poll(app, tx);
    changed |= node::poll(app, tx);
    changed
}

/// Leaving one of this area's pages (`crate::shell::on_leave`): what the route component keeps
/// in `useState` starts over; the reads (React Query's cache), the remembered sort and the
/// Add connection dialog (mounted over every Wallets route, closed by its own controls) stay.
pub fn on_leave(app: &mut App, from: &str) {
    if from == columns::ROUTE {
        columns::leave(app);
        if app.route.path() == "/imports" {
            // A go given there ends there.
            imports::pause(app);
        } else {
            imports::leave(app);
        }
    } else if from == "/imports" {
        // Its files are still there on the way back from one's columns.
        if app.route.path() == columns::ROUTE {
            imports::pause(app);
        } else {
            imports::leave(app);
        }
    } else if from == "/connections" {
        account_groups::leave(app);
        // `kindFilter`, `statusFilter`, open menus.
        let l = &mut app.wallets.list;
        l.kind = None;
        l.status = None;
        bulk::leave(&mut l.bulk);
        l.query = Default::default();
        l.archived_only = false;
        l.row_menu = None;
        app.wallets.detail.leave();
        app.wallets.detail.wallet.clear();
        l.popup = None;
    } else if from.starts_with("/connections/") {
        account_groups::leave(app);
        if route_id(app).is_none() && account_groups::route(app).is_none() {
            app.wallets.tree = Default::default();
        }
        app.wallets.detail.leave();
        // The Coverage card's dialogs, file check and import result; its read stays.
        let s = &mut app.wallets.sources;
        s.attest = None;
        s.clear = None;
        s.file_check = None;
        s.import_result = None;
        s.before = None;
        // The card's `useState`s (history, the Add balance dialog, a Remove error).
        let card = &mut app.wallets.checks.card;
        if std::mem::take(&mut card.history) {
            // Its read listed the history: the next visit reads the latest again.
            card.wallet.clear();
        }
        card.add = None;
        card.activity = None;
        card.remove_error = None;
        app.wallets.node.leave();
        // `useExchangeSync`'s `lastError`; its status read stays cached.
        app.wallets.add.exchange.sync.last_error = None;
    }
}

/// Wallet replies and decisions that can settle an import question.
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if !tag.starts_with("wallets.") {
        if matches!(
            r.kind.as_str(),
            "ui.transactions.metadata.update" | "ui.transactions.history.revert"
        ) {
            imports::on_reply(app, tag, r);
        }
        return;
    }
    account_groups::on_reply(app, tag, r);
    list::on_reply(app, tag, r);
    bulk::on_reply(app, tag, r);
    store_link::on_reply(app, tag, r);
    store_methods::on_reply(app, tag, r);
    imports::on_reply(app, tag, r);
    columns::on_reply(app, tag, r);
    detail::on_reply(app, tag, r);
    node::on_reply(app, tag, r);
    sources::on_reply(app, tag, r);
    behind::on_reply(app, tag, r);
    checks::on_reply(app, tag, r);
    add::on_reply(app, tag, r);
    live::on_reply(app, tag, r);
    upkeep::on_reply(app, tag, r);
    assets::on_reply(app, tag, r);
}

/// Streaming progress records for wallet actions (`ui.wallets.sync` in Add connection).
pub fn on_progress(app: &mut App, tag: &str, request_id: &str, env: &serde_json::Value) {
    if tag.starts_with("wallets.add.") {
        add::on_progress(app, tag, request_id, env);
    }
}

/// Key presses before the shell sees them; true when handled.
pub(crate) fn private_dialog_open(app: &App) -> bool {
    app.wallets.account_groups.editing() || detail::export_open(app)
}

pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // The dialog is the innermost overlay wherever it is open (the Overview routes its own
    // keys through `overview::add_connection::on_key`, which lands in `add::on_key` too).
    if app.ov.add_open && app.route.path() != "/overview" && app.route.path() != "/" {
        return add::on_key(app, ev, tx);
    }
    if !owns(app.route.path()) {
        return false;
    }
    (matches!(ev.key, rune::Key::Escape) && account_groups::escape(app))
        || detail::on_key(app, ev, tx)
        || node::on_key(app, ev, tx)
        || list::on_key(app, ev, tx)
        || imports::on_key(app, ev, tx)
}

/// Headless runs: load what the current route needs before the first frame (block on the
/// daemon, as `transactions::prime` does). Called by the `route` scene after navigating.
pub fn prime(app: &mut App) {
    common::settle(app);
    let path = app.route.path().to_owned();
    if account_groups::poll(app) {
        common::settle(app);
        if account_groups::poll(app) {
            common::settle(app);
        }
    }
    if path == "/imports" {
        imports::prime(app);
    } else if let Some(id) = route_id(app) {
        match conn::find(app, &id) {
            Some(c) if c.is_node() => node::prime(app, &c),
            Some(c) => detail::prime(app, &c),
            None => {}
        }
    } else {
        list::prime(app);
    }
}

use crate::app::Scene;

/// Named states for `--scene` (headless snapshots and the parity harness); prefix names with
/// `wallets-`. Each submodule lists its own; they are joined at compile time.
pub const SCENES: &[Scene] = &join(&[
    list::SCENES,
    imports::SCENES,
    columns::SCENES,
    detail::SCENES,
    node::SCENES,
    add::SCENES,
    add::btcpay::SCENES,
    add::coinos::SCENES,
    add::exchange::SCENES,
]);

const N_SCENES: usize = list::SCENES.len()
    + imports::SCENES.len()
    + columns::SCENES.len()
    + detail::SCENES.len()
    + node::SCENES.len()
    + add::SCENES.len()
    + add::btcpay::SCENES.len()
    + add::coinos::SCENES.len()
    + add::exchange::SCENES.len();

const fn join(parts: &[&[Scene]]) -> [Scene; N_SCENES] {
    fn noop(_: &mut App) {}
    let mut out: [Scene; N_SCENES] = [("", noop as fn(&mut App)); N_SCENES];
    let (mut i, mut n) = (0, 0);
    while i < parts.len() {
        let mut j = 0;
        while j < parts[i].len() {
            out[n] = parts[i][j];
            n += 1;
            j += 1;
        }
        i += 1;
    }
    out
}

/// Navigates and primes the route (scene helper).
pub fn scene_route(app: &mut App, route: &str) {
    app.navigate(route);
    prime(app);
}

/// Stretches every name, endpoint and file name the loaded reads carry (scene helper): the
/// overflow scenes render the real pages with worst-case values, so a label, backend URL or
/// file name that would run out of its box shows up in a snapshot. Ids stay as they are, so
/// routes and lookups still resolve.
pub fn scene_long_values(app: &mut App) {
    common::settle(app);
    for reply in app.reads.values_mut() {
        lengthen(&mut reply.data);
    }
    if let detail::Read::Ready(rows) = &mut app.wallets.detail.wallets {
        rows.iter_mut().for_each(lengthen);
    }
    // Coins renders its location labels from its own copy of the UTXO inventory.
    if let detail::Read::Ready(inv) = &mut app.wallets.detail.utxos {
        lengthen(inv);
    }
    app.wallets.detail.imports.iter_mut().for_each(lengthen);
    // The Edit dialog's backend and BTCPay choices: their `name` is the id the wallet points
    // at, so the shown name (`display_name`) grows instead.
    for b in &mut app.wallets.detail.backends {
        if let Some(o) = b.as_object_mut() {
            let shown = ["display_name", "name"]
                .iter()
                .find_map(|k| o.get(*k).and_then(serde_json::Value::as_str))
                .unwrap_or_default()
                .to_owned();
            o.insert(
                "display_name".into(),
                format!("{shown} — self-hosted at the notary's office in Vienna").into(),
            );
        }
    }
    if let Some(live) = app.wallets.node.live.as_mut() {
        lengthen(live);
    }
}

/// Gives the snapshot's wallet labelled `label` (else its first wallet) a 10,000 BTC balance
/// (scene helper, nothing is written): an amount wider than the room most layouts give it.
pub fn scene_large_balance(app: &mut App, label: Option<&str>) {
    use serde_json::Value;
    common::settle(app);
    let Some(rows) = app
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data.get_mut("connections"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    if let Some(w) = rows.iter_mut().find(|w| match label {
        Some(l) => w.get("label").and_then(Value::as_str) == Some(l),
        None => w.get("role").and_then(Value::as_str) != Some("backend"),
    }) {
        w["balance"] = serde_json::json!(10_000.123_456_78);
    }
}

fn lengthen(v: &mut serde_json::Value) {
    use serde_json::Value;
    match v {
        Value::Array(a) => a.iter_mut().for_each(lengthen),
        Value::Object(o) => {
            // A backend row's sync source is its endpoint. A wallet's names where it syncs from
            // ("btcpay" picks its badge), so it stays as it is.
            let backend_row = ["role", "kind"]
                .iter()
                .any(|k| o.get(*k).and_then(Value::as_str) == Some("backend"));
            for (k, x) in o.iter_mut() {
                match (k.as_str(), &mut *x) {
                    ("syncSource" | "endpoint", Value::String(_)) if !backend_row => {}
                    (
                        "label" | "name" | "walletLabel" | "wallet_label" | "alias" | "peerAlias"
                        | "inPeerAlias" | "outPeerAlias" | "branch_label" | "address_label",
                        Value::String(s),
                    ) if !s.is_empty() => {
                        *s = format!("{s} — multisig vault kept at the notary's office in Vienna");
                    }
                    (
                        "syncSource" | "endpoint" | "url" | "host" | "backendUrl",
                        Value::String(s),
                    ) if !s.is_empty() => {
                        *s = format!(
                            "ssl://electrum.a-very-long-self-hosted-hostname.home.example.internal:50002/{s}"
                        );
                    }
                    (
                        "file" | "fileName" | "file_name" | "filename" | "path" | "sourceFile"
                        | "source_filename",
                        Value::String(s),
                    ) if !s.is_empty() => {
                        *s = format!("2024-12-31_full-year-statement_export_account-0042_{s}");
                    }
                    _ => lengthen(x),
                }
            }
        }
        _ => {}
    }
}

/// The id of the snapshot connection labelled `label` (scenes pick by label: ids differ
/// between book copies).
pub fn scene_id_by_label(app: &mut App, label: &str) -> Option<String> {
    common::settle(app);
    conn::all(app)
        .into_iter()
        .find(|c| c.label == label)
        .map(|c| c.id)
}

/// The page a long-value wallet scene exists to draw, for the scene check: a render counts
/// only when the app shows that page afterwards, not Welcome or the page it was on.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenePage {
    /// The wallets list (`/connections`). A book without an identity draws Welcome instead.
    List,
    /// The page of the wallet with this label ([`detail::scene_wallet`]).
    Wallet(&'static str),
}

/// The page scene `scene` must draw, if it is a long-value wallet scene.
#[cfg(test)]
pub fn scene_page(scene: &str) -> Option<ScenePage> {
    if let Some(label) = detail::scene_wallet(scene) {
        return Some(ScenePage::Wallet(label));
    }
    list::scene_is_long(scene).then_some(ScenePage::List)
}

#[cfg(test)]
impl ScenePage {
    /// Whether `app` shows this page; `wallet` is the id the book gives a [`ScenePage::Wallet`]'s
    /// label.
    pub fn drawn(self, app: &App, wallet: Option<&str>) -> bool {
        if app.onboarding.identity.is_none() || crate::onboarding::shows(app) {
            return false;
        }
        let path = app.route.path();
        match self {
            ScenePage::List => path == "/connections",
            ScenePage::Wallet(_) => wallet.is_some_and(|id| {
                path.strip_prefix("/connections/") == Some(id) && app.wallets.detail.wallet == id
            }),
        }
    }
}
