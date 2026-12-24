//! Wallets: the connections list (`/connections`), a connection's detail (`/connections/<id>`,
//! the node variant for Lightning nodes), imports (`/imports`) and the Add connection flow.
//!
//! Registered in `main.rs` (view, poll, keys, scenes) and `app.rs` (state, replies) through the
//! functions below. Submodules:
//! - `conn`: the connection record and lib/connectionDisplay.ts helpers.
//! - `common`: status pill, asset badge, logos, headless pump helpers.
//! - `list`: routes/Connections.tsx (+ components/kb/wallets/Wallets*).
//! - `imports`: routes/Imports.tsx (+ shadcnblocks/settings-integrations4).
//! - `detail`: routes/ConnectionDetail.tsx (wallet detail and its panels).
//! - `coverage`, `sources`: lib/sourceCoverage.ts and the Coverage card (SourceCoverageCard.tsx);
//!   `behind`: the `sources.behind` Needs attention read.
//! - `checks`: the Balance checks card and the book-wide balance check read.
//! - `node`: routes/NodeConnectionDetail.tsx (+ ConnectionDetail's NodeConnectionContainer).
//! - `account_groups`: named groups of Bitcoin accounts, their page and their editor.
//! - `pro`: the wallet setup from public keys (one or more signers), `usb`: the one place that
//!   talks to a hardware wallet, `watch`: the opt-in live wallet updates.
//! - `add`: components/kb/AddConnectionDialog.tsx (both steps, every setup form);
//!   `add::btcpay` and `add::exchange` the BTCPay / exchange setup panels and ExchangeSyncCard.
//! - `assets`: components/kb/assets/* (the asset scope notice of the exchange card and of an
//!   import result).
//! - `reimport`: an import's counts and kept values, the changed-rows refusal and its answers
//!   (Rust only).
//! - `asset_choice`: the asset question before a new provider wallet's import (Rust only).

mod account_groups;
pub mod add;
mod address_text;
mod airgap;
pub mod asset_choice;
pub mod assets;
pub mod behind;
mod bulk;
pub mod checks;
pub mod common;
pub mod conn;
pub mod coverage;
pub mod detail;
mod frames;
#[cfg(feature = "pro")]
pub(crate) use airgap::{Purpose as ScanPurpose, Scan as DeviceScanner};
#[cfg(feature = "pro")]
pub(crate) fn device_qr(tk: &crate::theme::Tk, ticket: &str) -> Option<rune::El> {
    frames::Frames::address(tk, ticket)
}
pub mod groups;
pub mod imports;
#[cfg(feature = "pro")]
pub(crate) mod inbox;
pub mod list;
pub mod node;
mod pro;
pub mod reimport;
#[path = "../../../wallets/src/draft/script.rs"]
mod script;
mod signer_view;
#[cfg(feature = "pro")]
pub(crate) use signer_view::bitcoin_identity;
pub(crate) use signer_view::{payment_identity, signing_rule};
mod marks;
pub mod sources;
pub mod store_link;
pub mod store_methods;
pub(crate) mod tree;
mod usb;
pub(crate) mod watch;
mod workspace;

use rune::{Cx, El, KeyEvent, Tx};

use crate::app::{App, Reply};
use crate::theme::Tk;

/// This area's UI state (`app.wallets`).
#[derive(Default)]
pub struct Ui {
    tree: tree::State,
    pub(crate) watch: watch::State,
    mark: Option<marks::Editor>,
    #[cfg(feature = "pro")]
    pub(crate) inbox: inbox::State,
    pro: pro::Setup,
    pub list: list::State,
    account_groups: account_groups::State,
    // A submitted edit can commit after the editor or the entire list closes.
    group_write: Option<account_groups::Submitted>,
    pub imports: imports::State,
    pub detail: detail::State,
    pub node: node::State,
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
    path == "/connections" || path.starts_with("/connections/") || path == "/imports"
}

/// The title bar identifies the connection even when its sidebar is folded, and
/// keeps doing so on Send and Receive, which stay among the wallet's views.
fn named_in_title(app: &App, c: &conn::Conn) -> bool {
    tree::allowed(app) && !c.is_backend() && (!focused(app) || detail::navigable(app))
}

/// This title belongs to the in-app toolbar. Keep the native window title generic.
pub(crate) fn navigation_title(app: &App) -> Option<String> {
    if account_groups::route(app).is_some() {
        if tree::allowed(app)
            && let Some(group) = account_groups::current(app)
        {
            return Some(group.label.clone());
        }
        return Some(crate::i18n::t("connections:accountGroups.accounts"));
    }
    let id = route_id(app)?;
    let rows = conn::cached_all(app);
    let c = rows.iter().find(|c| c.id == id)?;
    if named_in_title(app, c) {
        return Some(c.label.clone());
    }
    if c.is_node() {
        return node::node_value(app, c).map(|_| {
            crate::i18n::t(&format!(
                "connections:node.tabs.{}",
                app.wallets.node.tab.key()
            ))
        });
    }
    if c.is_backend() {
        return None;
    }
    detail::navigation_title(app, c)
}

/// The connection id of a `/connections/<id>` route.
pub fn route_id(app: &App) -> Option<String> {
    app.route
        .path()
        .strip_prefix("/connections/")
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_owned())
}

/// A menu entry is bound to the displayed connection and book. Opening
/// the menu reads only the local snapshot, including for Lightning nodes.
#[derive(PartialEq, Eq)]
pub(crate) struct RefreshTarget {
    id: String,
    generation: u64,
    pub node: bool,
    pub busy: bool,
}

impl RefreshTarget {
    pub fn current(a: &App) -> Option<Self> {
        if a.locked || holds_draft(a) || focused(a) || a.onboarding.import_root_error.is_some() {
            return None;
        }
        let id = route_id(a)?;
        let c = conn::find(a, &id)?;
        let node = c.is_node();
        let d = &a.wallets.detail;
        let busy = if node {
            node::node_value(a, &c)?;
            a.wallets.node.fetching
        } else {
            // The exchange card owns exchange sync. File imports have no server.
            if c.is_backend()
                || d.wallet != id
                || d.generation != a.book_generation
                || detail::exchange_kind(a, &c).is_some()
                || detail::sync_mode(a, &c) == "file_import"
            {
                return None;
            }
            detail::sync_running(a) || d.core_testing
        };
        Some(Self {
            id,
            generation: a.book_generation,
            node,
            busy,
        })
    }

    pub fn run(&self, a: &mut App) {
        if self.busy || Self::current(a).as_ref() != Some(self) {
            return;
        }
        if self.node {
            node::sync(a, &self.id);
        } else {
            detail::sync_now(a);
        }
    }
}

/// The page for a route this area owns. Overlays (menus, dialogs, sheets) go into `layer`.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    // Replace the page itself. There is no interactive wallet, add dialog or
    // transaction behind the setup and payment screens.
    if pro::visible(app) && !pro::in_dialog(app) {
        return pro::page(app, cx, tk, layer);
    }
    #[cfg(feature = "pro")]
    if let Some(page) =
        detail::receive_page(app, cx, tk).or_else(|| detail::payment_page(app, cx, tk, layer))
    {
        return page;
    }
    let path = app.route.path();
    let page = if path == "/imports" {
        imports::view(app, cx, tk, layer)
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
    if add::showing(app) {
        add::dialog(app, cx, tk, layer);
    }
    page
}

/// Replace just the content column so that the previous page, including any
/// address QR, disappears immediately when moving between payment tools.
pub(crate) fn page_column(app: &App, task: bool) -> El {
    let column = rune::col().key("sh-page-column");
    if !tree::area(app) {
        return column;
    }

    #[cfg(feature = "pro")]
    if task {
        return column.key(if detail::receive_active(app) {
            "sh-receive-column"
        } else {
            "sh-send-column"
        });
    }
    #[cfg(not(feature = "pro"))]
    let _ = task;
    column
}

pub(crate) fn holds_draft(a: &App) -> bool {
    #[cfg(feature = "pro")]
    if a.prefs.experimental_pro
        && !a.locked
        && !a.prefs.hide_sensitive()
        && route_id(a).as_deref() == Some(&a.wallets.detail.wallet)
    {
        return detail::draft_open(a);
    }
    #[cfg(not(feature = "pro"))]
    let _ = a;
    false
}

/// Tasks own their page and scrolling. Only Receive and unsigned edits keep navigation.
pub(crate) fn focused(app: &App) -> bool {
    if !owns(app.route.path()) || app.locked || app.onboarding.import_root_error.is_some() {
        return false;
    }
    #[cfg(feature = "pro")]
    if detail::payment_active(app) || detail::receive_active(app) {
        return true;
    }
    pro::visible(app) && !pro::in_dialog(app)
}

/// Wallet tasks are transient pages, not routes. Keep route history intact
/// for keyboard, mouse and trackpad navigation.
pub(crate) fn task_back(app: &mut App) -> bool {
    if !focused(app) && !add::showing(app) {
        return imports::back_from_plan(app);
    }
    if app.shell.popup.is_some() || app.shell.settings_open {
        app.shell.close_popups();
        app.shell.settings_open = false;
    } else if app.ov.add_open {
        add::back(app);
    } else if pro::visible(app) {
        pro::escape(app);
    } else {
        #[cfg(feature = "pro")]
        detail::payment_back(app);
    }
    true
}

/// Every frame: start the reads the current route needs (local reads only), advance timers.
/// True when anything changed.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    tree::poll(app);
    let mut changed = add::poll(app, tx);
    changed |= watch::poll(app, tx);
    #[cfg(feature = "pro")]
    {
        changed |= inbox::poll(app, tx);
    }
    {
        changed |= pro::poll(app, tx);
    }
    if !owns(app.route.path()) {
        return changed;
    }
    changed |= account_groups::poll(app);
    changed |= list::poll(app, tx);
    tree::poll(app);
    changed |= imports::poll(app, tx);
    changed |= detail::poll(app, tx);
    changed |= node::poll(app, tx);
    changed
}

/// Leaving one of this area's pages (`crate::shell::on_leave`): what the route component keeps
/// in `useState` starts over; the reads (React Query's cache), the remembered sort and the
/// Add connection dialog (mounted over every Wallets route, closed by its own controls) stay.
pub fn on_leave(app: &mut App, from: &str) {
    app.wallets.mark = None;
    watch::leave(app, from);
    if !tree::area(app) {
        app.wallets.tree = Default::default();
    }
    if from == "/imports" {
        // `selectedId`, the dialog's source.
        imports::leave(app);
    } else if from == "/connections" {
        pro::close(app);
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
        pro::close(app);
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
        card.remove_error = None;
        app.wallets.node.leave();
        // `useExchangeSync`'s `lastError`; its status read stays cached.
        app.wallets.add.exchange.sync.last_error = None;
    }
}

/// Every daemon reply; act only on this area's own request tags (`"wallets.…"`).
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag.starts_with("wallets.watch.") {
        watch::reply(app, tag, r);
        return;
    }
    #[cfg(feature = "pro")]
    if tag == "wallets.pro.inbox" {
        inbox::reply(app, r);
        return;
    }
    if !tag.starts_with("wallets.") {
        return;
    }
    account_groups::on_reply(app, tag, r);
    list::on_reply(app, tag, r);
    if tag.starts_with("wallets.pro.") {
        pro::on_reply(app, tag, r);
    }
    bulk::on_reply(app, tag, r);
    store_link::on_reply(app, tag, r);
    store_methods::on_reply(app, tag, r);
    imports::on_reply(app, tag, r);
    detail::on_reply(app, tag, r);
    node::on_reply(app, tag, r);
    sources::on_reply(app, tag, r);
    behind::on_reply(app, tag, r);
    checks::on_reply(app, tag, r);
    add::on_reply(app, tag, r);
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
    if focused(app) && (app.shell.popup.is_some() || app.shell.settings_open) {
        return false;
    }
    if app.shell.popup == Some(crate::shell::Popup::Wallets) {
        return false;
    }
    if pro::in_dialog(app) {
        if matches!(ev.key, rune::Key::Escape) {
            pro::escape(app);
            return true;
        }
        return false;
    }
    if focused(app) {
        return matches!(ev.key, rune::Key::Escape) && task_back(app);
    }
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
    account_groups::SCENES,
    list::SCENES,
    imports::SCENES,
    detail::SCENES,
    node::SCENES,
    add::SCENES,
    add::btcpay::SCENES,
    add::coinos::SCENES,
    add::exchange::SCENES,
]);

const N_SCENES: usize = account_groups::SCENES.len()
    + list::SCENES.len()
    + imports::SCENES.len()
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

/// The page a wallet scene requires for the scene check: a render counts
/// only when the app shows that page afterwards, not Welcome or the page it was on.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenePage {
    /// The wallets list (`/connections`). A book without an identity draws Welcome instead.
    List,
    /// The page of the wallet with this label ([`detail::scene_wallet`]).
    Wallet(&'static str),
}

/// The page `scene` must draw when it requires a demo book.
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
