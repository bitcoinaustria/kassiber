//! routes/ConnectionDetail.tsx: a wallet connection's detail (`ConnectionDetailView`).
//!
//! - `mod` (here): state, the screen's local daemon reads (the same kinds and args the web
//!   reads on mount), replies, keys, the headless prime and scenes.
//! - `actions`: Refresh / Full rescan (egress, press only), edit, remove, reveal, rollback.
//! - `hero`: the page header, the balance hero and its fact list.
//! - `history`: `WalletBalanceHistory` (+ `useWalletBalanceHistory`).
//! - `notices`: backend required, sync error, reconciliation and attention notices.
//! - `txs`: the tabs and `WalletTransactionsTable`.
//! - `coins`: `WalletCoinsBreakdown` and `UtxosInventoryPanel`.
//! - `labels`: imported address and coin labels for the rows shown.
//! - `info`: the Details tab (connection details, `ImportRunsPanel`, Samourai, BTCPay).
//! - `dialogs`: the More actions menu and the edit / reveal / remove / rollback dialogs.
//! - `ui`: shadcn pieces drawn locally.

pub(super) mod actions;
mod addresses;
mod archive;
mod coin_help;
mod coins;
mod descriptor;
mod dialogs;
pub(super) use coins::date_label;
pub(super) use dialogs::rollback;
pub(super) mod hero;
pub(super) mod history;
mod info;
pub(crate) use info::rollback_warnings;
mod keys;
pub(crate) mod labels;
pub(crate) mod menu;
mod notices;
mod originals;
pub(crate) use originals::original_restored;
mod overview;
mod pages;
pub(crate) mod signers;
pub(super) mod txs;
pub mod ui;

use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};

use super::conn::Conn;
use crate::app::{App, Reply};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;

/// Rows of `ui.transactions.list` the page loads (`RECENT_TRANSACTION_PREVIEW_LIMIT`).
pub const RECENT_LIMIT: usize = 100;
/// The daemon's balance-history row cap (`HISTORY_ROW_LIMIT`).
pub const HISTORY_LIMIT: usize = 500;
pub const MAX_GAP_LIMIT: i64 = 5000;
pub const REVEAL_ACK: &str = "COPY LOCAL SECRET";
pub const CLEAR_BACKEND: &str = "__kassiber_clear_backend__";
pub(crate) const WALLET_ONLY_SYNC: &str = "wallets.detail.sync_only";

/// Switches from the books pages can leave the previous wallet mounted
/// until the daemon replies, without setting the shell's switch marker.
pub(super) fn switching_book(a: &App) -> bool {
    a.switching()
        || a.shell.switching_profile.is_some()
        || a.pending.values().any(|(_, kind, _)| {
            matches!(
                kind.as_str(),
                "ui.profiles.switch" | "ui.projects.select" | "ui.projects.create"
            )
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Overview,
    Transactions,
    Coins,
    Addresses,
    Details,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Overview,
        Tab::Transactions,
        Tab::Coins,
        Tab::Addresses,
        Tab::Details,
    ];
    pub(super) fn for_connection(self, c: &Conn) -> Self {
        if self == Tab::Overview && !overview::active(c) {
            Tab::Transactions
        } else {
            self
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Tab::Overview => "overview",
            Tab::Transactions => "transactions",
            Tab::Coins => "coins",
            Tab::Addresses => "addresses",
            Tab::Details => "details",
        }
    }
}

/// The tab on screen: the chosen one, or the transactions where the wallet has no such tab.
pub(super) fn shown_tab(app: &App, c: &Conn) -> Tab {
    match app.wallets.detail.tab.for_connection(c) {
        Tab::Coins if !coin_help::offered(app, c) => Tab::Transactions,
        tab => tab,
    }
}

/// `BalanceRange`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    H24,
    D7,
    D30,
    Y1,
    Y3,
    #[default]
    All,
}

impl Range {
    pub const ALL: [Range; 6] = [
        Range::H24,
        Range::D7,
        Range::D30,
        Range::Y1,
        Range::Y3,
        Range::All,
    ];
    pub fn buckets(self) -> Option<usize> {
        match self {
            Range::H24 => Some(24),
            Range::D7 => Some(7),
            Range::D30 => Some(30),
            Range::Y1 => Some(12),
            Range::Y3 => Some(36),
            Range::All => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Range::H24 => "24h",
            Range::D7 => "7d",
            Range::D30 => "30d",
            Range::Y1 => "1y",
            Range::Y3 => "3y",
            Range::All => "all",
        }
    }
}

/// `UtxoSortValue`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Default,
    SizeDesc,
    SizeAsc,
    DateDesc,
    DateAsc,
    OutpointAsc,
    OutpointDesc,
}

/// A daemon read: in flight, answered, or failed.
#[derive(Clone, Debug, Default)]
pub enum Read<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Read<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Read::Ready(v) => Some(v),
            _ => None,
        }
    }
    pub fn loading(&self) -> bool {
        matches!(self, Read::Loading)
    }
}

/// Which select of the edit dialog is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Backend,
    BtcpayInstance,
}

#[derive(Default)]
pub struct EditForm {
    /// Which opening of the dialog this is (`State::dialogs`); a reply belongs to it only
    /// when its request was sent from this opening.
    pub serial: u64,
    pub label: TextEdit,
    pub material: TextEdit,
    pub script_types: Vec<String>,
    pub gap: TextEdit,
    pub birthday: TextEdit,
    pub store_id: TextEdit,
    pub payment_method: TextEdit,
    pub backend: String,
    pub source_file: TextEdit,
    pub clear_provenance: bool,
    pub removed_routes: Vec<String>,
    pub error: Option<String>,
    pub pending: bool,
}

/// A wallet write in flight: its reply tag, the wallet and its label as asked, the label the
/// edit asked for, and the dialog opening it came from.
pub struct Asked {
    pub tag: &'static str,
    pub wallet: String,
    pub label: String,
    pub next_label: String,
    pub serial: u64,
}

#[derive(Default)]
pub struct DeleteForm {
    /// Which opening of the dialog this is (`State::dialogs`); a reply belongs to it only
    /// when its request was sent from this opening.
    pub serial: u64,
    pub wallet: String,
    pub label: String,
    pub scope: Value,
    pub error: Option<String>,
    pub pending: bool,
}

#[derive(Default)]
pub struct RevealForm {
    /// Which opening of the dialog this is (`State::dialogs`); a reply belongs to it only
    /// when its request was sent from this opening.
    pub serial: u64,
    pub passphrase: TextEdit,
    pub ack: TextEdit,
    pub error: Option<String>,
    pub pending: bool,
    pub copied: bool,
    /// App-clock time the dialog closes itself after a copy.
    pub close_at: Option<f64>,
}

/// The rollback dialog of `ImportRunsPanel`.
pub struct Rollback {
    pub blocking_transaction: Option<String>,
    pub batch: Value,
    pub plan: Option<Value>,
    pub plan_pending: bool,
    pub pending: bool,
    pub error: Option<String>,
}

/// The certificate trust dialog beside a sync error.
pub static CERT_HOST: crate::settings::certtrust::Host = crate::settings::certtrust::Host {
    key: "wd-cert",
    get: |a| &a.wallets.detail.cert,
    get_mut: |a| &mut a.wallets.detail.cert,
    fetch_tag: "wallets.detail.cert_fetch",
    trust_tag: "wallets.detail.cert_trust",
    trigger: "wd-cert-check",
    on_trusted: |a, _| {
        a.wallets.detail.cert_problem = None;
        a.wallets.detail.sync_error = None;
        // `ui.backends.certificate.trust` invalidates the backend lists and status.
        crate::settings::refresh_backends(a);
        a.send(
            "ui.backends.options",
            Value::Null,
            "wallets.detail.backends",
        );
    },
    // A wallet's backend is always a saved one.
    candidate: |_| None,
};

#[derive(Default)]
pub struct State {
    /// Counts dialog openings (edit, delete, reveal), for `EditForm::serial` and the like.
    pub dialogs: u64,
    /// Local reads for an edit opened over the list. Dropping these tickets
    /// on dismissal keeps an earlier response out of a later dialog.
    list_reads: Vec<crate::app::Ticket>,
    /// Only the current wallet's latest batch can populate the page or the shared cache.
    page_reads: Vec<crate::app::Ticket>,
    /// Returning to the same wallet after leaving with reads still pending.
    resume_reads: bool,
    /// A list dialog sets the wallet id without loading the detail page.
    list_only: bool,
    /// Each edit, delete or reveal in flight, oldest first: kept across a wallet change and
    /// leaving the page, so its answer reaches the wallet and dialog it was sent from.
    pub asked: std::collections::VecDeque<Asked>,
    /// The wallet the reads below belong to; another id resets the page (the web keys the
    /// view by connection).
    pub wallet: String,
    /// `App::book_generation` of the reads; a book refresh (an exclusion, a sync) reads again.
    pub generation: u64,
    pub tab: Tab,
    addresses: addresses::State,
    labels: labels::State,
    signers: signers::State,
    keys: keys::State,
    source_changes: Vec<keys::InFlight>,
    address_index: Option<u32>,
    pages: pages::State,
    pub txs: Read<Vec<Value>>,
    tx_first: Option<crate::app::Ticket>,
    tx_interrupted: bool,
    pub dash: Read<Value>,
    pub utxos: Read<Value>,
    history: history::History,
    pub imports: Vec<Value>,
    originals: originals::State,
    pub wallets: Read<Vec<Value>>,
    pub backends: Vec<Value>,
    pub encrypted: bool,
    pub tx_visible: usize,
    /// The daemon's cursor past the last row in `txs`, while the wallet has more.
    pub tx_cursor: Option<String>,
    /// The read of the next page after `tx_cursor`, while it is out: its answer is this
    /// wallet's only while the page state holds the ticket (a wallet change drops it).
    pub tx_fetch: Option<crate::app::Ticket>,
    pub utxo_visible: usize,
    pub utxo_sort: Sort,
    pub range: Range,
    pub hist_hover: Option<usize>,
    pub menu: bool,
    pub select: Option<Select>,
    pub date_picker: Option<crate::ui::date_picker::PickerState>,
    pub edit: Option<EditForm>,
    pub delete: Option<DeleteForm>,
    pub reveal: Option<RevealForm>,
    output: Option<Box<descriptor::Output>>,
    pub archive: Option<archive::ArchiveForm>,
    pub icon: Option<super::icon::Choice>,
    /// Archive and restore requests in flight, each with its ticket.
    pub archives: Vec<archive::InFlight>,
    pub rollback: Option<Rollback>,
    /// A user request survives same-book refetches. Leaving the wallet or
    /// resetting the book drops its ticket before any sync can be sent.
    reconnect: Option<Box<actions::Reconnect>>,
    /// `ui.wallets.sync_checked` in flight (menu sync, Refresh or Full rescan).
    pub syncing: bool,
    /// The wallet that sync is for: after navigating to another, its answer only notifies.
    pub sync_wallet: Option<String>,
    /// The pre-rescan Bitcoin Core coverage probe in flight.
    pub core_testing: bool,
    /// Only the wallet and backend checked by the probe can use its result.
    core_test_wallet: Option<Box<actions::SyncTarget>>,
    pub sync_error: Option<String>,
    /// An untrusted or changed backend certificate behind the last sync error: offers the
    /// explicit trust dialog for the wallet's backend.
    pub cert_problem: Option<crate::settings::certtrust::Problem>,
    pub cert: crate::settings::certtrust::Trust,
    /// A UTXO's transaction being resolved before it opens in the detail panel.
    pub pending_utxo: Option<String>,
    /// The copy button showing its check, and until when.
    pub copied: Option<(String, f64)>,
}

impl State {
    pub fn is_copied(&self, key: &str, clock: f64) -> bool {
        crate::ui::copied(&self.copied, key, clock)
    }
}

// ---- Shared derived data --------------------------------------------------------------------

/// The `ui.wallets.list` row of this connection (`walletDetail`): by id, else by label.
pub fn wallet_detail<'a>(app: &'a App, c: &Conn) -> Option<&'a Value> {
    app.wallets.detail.wallets.ready()?.iter().find(|w| {
        w.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty() && id == c.id)
            || w.get("label").and_then(Value::as_str) == Some(c.label.as_str())
    })
}

pub fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty())
}

pub fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
    })
}

/// The wallet's chain (`walletDetail.chain || connection.chain || "bitcoin"`), lower case.
pub fn wallet_chain(app: &App, c: &Conn) -> String {
    wallet_detail(app, c)
        .and_then(|w| s(w, "chain"))
        .map(str::to_owned)
        .or_else(|| c.chain.clone().filter(|x| !x.is_empty()))
        .unwrap_or_else(|| "bitcoin".into())
        .to_lowercase()
}

/// `walletDetail.sync_mode || connection.syncMode`.
pub fn sync_mode(app: &App, c: &Conn) -> String {
    wallet_detail(app, c)
        .and_then(|w| s(w, "sync_mode"))
        .map(str::to_owned)
        .or_else(|| c.sync_mode.clone())
        .unwrap_or_default()
}

/// `exchangeApiKind(walletDetail)`: the exchange of an exchange API wallet. A wallet of an
/// exchange kind without a backend (a CSV import) refreshes from its file instead.
pub fn exchange_kind(app: &App, c: &Conn) -> Option<String> {
    let w = wallet_detail(app, c)?;
    crate::wallets::add::exchange::model::api_kind(
        s(w, "kind")?,
        w.get("backend").and_then(|b| s(b, "name")),
    )
}

/// `walletSyncNeedsBackend` (once the wallets list answered; never for exchange wallets).
pub fn backend_required(app: &App, c: &Conn) -> bool {
    if exchange_kind(app, c).is_some() || app.wallets.detail.wallets.ready().is_none() {
        return false;
    }
    let backend = wallet_detail(app, c)
        .and_then(|w| w.get("backend"))
        .and_then(|b| s(b, "name"));
    sync_mode(app, c).starts_with("backend_") && backend.is_none()
}

/// `isWalletSyncRunning`: this page's sync, a book refresh touching it, or an exchange sync.
pub fn sync_running(app: &App) -> bool {
    sync_running_for(app, &app.wallets.detail.wallet)
}

/// The cached exchange card can belong to a page we already left.
pub(super) fn sync_running_for(app: &App, wallet: &str) -> bool {
    app.wallets.detail.syncing
        || app.wallets.detail.reconnect.is_some()
        || app.busy.syncing
        || crate::wallets::add::exchange::pending_for(app, wallet)
}

/// The Status card's Sync now (network egress, only from a press): an exchange wallet syncs
/// through its exchange request, as its sync card does (Codex 4660315085); every other
/// live source through the page's Refresh.
pub fn sync_now(app: &mut App) {
    let shown = crate::wallets::conn::find(app, &app.wallets.detail.wallet);
    if let Some(c) = shown.filter(|c| exchange_kind(app, c).is_some()) {
        crate::wallets::add::exchange::sync_wallet(app, &c);
        return;
    }
    actions::sync(app, false);
}

/// `encryptedWorkspace`: `status.database_encrypted`.
pub fn encrypted(app: &App) -> bool {
    app.wallets.detail.encrypted
}

/// The fiat currency and rate the page values balances at (`activeMarketFiatCurrency/Rate`).
pub fn fiat(app: &App) -> (String, f64) {
    match app.snapshot() {
        Some(s) => (s.fiat_currency(), s.rate()),
        None => ("EUR".into(), 0.0),
    }
}

/// List, store subtotals and detail must use the same quote as the displayed amount.
pub fn rate_missing(app: &App) -> bool {
    let Some(s) = app.snapshot() else { return true };
    let book = s.book_currency();
    s.fiat_currency() != book
        || crate::overview::assets::btc_rate(s).is_none()
        // Only EUR and USD have dedicated fallback prices in the snapshot.
        || (!matches!(book.as_str(), "EUR" | "USD") && s.market_rate_value().is_none())
}

/// `formatBtc`: `₿ X.XXXXXXXX`, optionally signed with `+ ` / `− `.
pub fn btc(v: f64, precision: usize, sign: bool) -> String {
    let abs = format!("{:.*}", precision, v.abs());
    let prefix = if sign {
        if v >= 0.0 { "+ " } else { "− " }
    } else {
        ""
    };
    format!("{prefix}₿ {abs}")
}

/// `formatCount` in the UI locale.
pub fn count(n: f64) -> String {
    crate::format::count(n.max(0.0).round() as usize)
}

impl State {
    pub(super) fn invalidate_page_reads(&mut self) {
        self.page_reads.clear();
        self.tx_first = None;
        self.tx_fetch = None;
        self.pages.cancel();
        self.history.cancel_pending();
    }

    /// Leaving the wallet's page: `ConnectionDetail`'s `useState`s (tab, paging, sort, range,
    /// menus, the edit / delete / reveal / rollback dialogs, the last sync error and its
    /// certificate offer) start over. Keep completed reads and the flags of a sync or probe
    /// still in flight. Drop outstanding page reads and retry them on return.
    pub fn leave(&mut self) {
        let k = std::mem::take(self);
        *self = State {
            wallet: k.wallet,
            list_only: k.list_only,
            generation: k.generation,
            resume_reads: k.resume_reads || !k.page_reads.is_empty(),
            pages: k.pages.without_request(),
            txs: k.txs,
            tx_interrupted: k.tx_interrupted || k.tx_first.is_some(),
            tx_cursor: k.tx_cursor,
            dash: k.dash,
            utxos: k.utxos,
            labels: k.labels,
            history: k.history.leave(),
            imports: k.imports,
            wallets: k.wallets,
            backends: k.backends,
            encrypted: k.encrypted,
            syncing: k.syncing,
            sync_wallet: k.sync_wallet,
            core_testing: k.core_testing,
            dialogs: k.dialogs,
            asked: k.asked,
            archives: k.archives,
            source_changes: k.source_changes,
            tx_visible: txs::PAGE,
            utxo_visible: coins::PAGE,
            ..State::default()
        };
    }
}

// ---- Reads -----------------------------------------------------------------------------------

fn send_reads(app: &mut App, id: &str) {
    app.wallets.detail.originals = Default::default();
    app.send("ui.wallets.list", Value::Null, "wallets.detail.wallets");
    txs::load(app);
    let dashboard = app.send_ticket(
        "ui.transactions.dashboard",
        json!({"wallet": id, "period": "all", "timezone": "UTC"}),
        "wallets.detail.dash",
    );
    history::load(app);
    let utxos = app.send_ticket(
        "ui.wallets.utxos",
        json!({"wallet": id}),
        "wallets.detail.utxos",
    );
    let imports = app.send_ticket(
        "ui.imports.list",
        json!({"wallet": id}),
        "wallets.detail.imports",
    );
    let d = &mut app.wallets.detail;
    d.page_reads = vec![dashboard, utxos, imports];
    d.resume_reads = false;
    super::sources::read(app, id);
    super::checks::read_card(app, id);
}

/// Drop all reads and cursors together before assigning another wallet id.
fn reset_target(app: &mut App, id: &str) {
    // Keep an active sync bound to its wallet. A probe stays busy until its
    // reply, but leaving its wallet cancels the rescan that would follow.
    let old = std::mem::take(&mut app.wallets.detail);
    app.wallets.detail = State {
        wallet: id.into(),
        generation: app.book_generation,
        tx_visible: txs::PAGE,
        utxo_visible: coins::PAGE,
        syncing: old.syncing,
        sync_wallet: old.sync_wallet,
        core_testing: old.core_testing,
        dialogs: old.dialogs,
        asked: old.asked,
        archives: old.archives,
        source_changes: old.source_changes,
        ..State::default()
    };
}

/// Starts every read the page makes on mount for `c` (all local).
pub(super) fn load(app: &mut App, c: &Conn) {
    reset_target(app, &c.id);
    app.send("status", Value::Null, "wallets.detail.status");
    app.send(
        "ui.backends.options",
        Value::Null,
        "wallets.detail.backends",
    );
    send_reads(app, &c.id);
}

/// The book was refreshed since the shown reads: read the wallet again, keeping the page's
/// state. Only its own reads: starting a book refresh here would bump the generation again
/// and loop.
fn follow_generation(app: &mut App) -> bool {
    let d = &app.wallets.detail;
    if d.wallet.is_empty() || (!d.resume_reads && d.generation == app.book_generation) {
        return false;
    }
    addresses::clear(app);
    app.wallets.detail.generation = app.book_generation;
    let id = app.wallets.detail.wallet.clone();
    send_reads(app, &id);
    true
}

pub(super) fn export_open(app: &App) -> bool {
    let d = &app.wallets.detail;
    d.output.is_some() || d.addresses.export.is_some() || addresses::exposure::modal(&d.addresses)
}

pub(crate) fn exposure_target(a: &App, id: &str) -> bool {
    !a.locked
        && !a.prefs.hide_sensitive()
        && !switching_book(a)
        && !a.shell.settings_open
        && !a.ov.add_open
        && !id.is_empty()
        && !id.contains(['/', '?', '#'])
        && super::conn::find(a, id).is_some_and(|c| addresses::supported(a, &c))
}

/// Open the report's wallet for this visit without changing the saved switch.
pub(crate) fn open_exposure(a: &mut App, id: &str) {
    if a.route.path() != crate::provenance::key_exposure::ROUTE || !exposure_target(a, id) {
        return;
    }
    a.navigate(&format!("/connections/{id}"));
    if let Some(c) = current(a).filter(|c| c.id == id) {
        load(a, &c);
        select_tab(a, Tab::Addresses);
        addresses::exposure::enable_for_visit(a);
    }
}

/// Follow a journal discrepancy to the same balance walk the wallet offers.
pub(crate) fn open_balance(app: &mut App, wallet: &str) {
    if app.locked || switching_book(app) || wallet.is_empty() || wallet.contains(['/', '?', '#']) {
        return;
    }
    let Some(c) = super::conn::find(app, wallet) else {
        app.toast(
            crate::app::ToastTone::Error,
            &t("connections:manage.changed"),
            None,
            None,
        );
        return;
    };
    app.navigate(&format!("/connections/{wallet}?balance=running"));
    if super::route_id(app).as_deref() != Some(wallet) {
        return;
    }
    if c.is_node() {
        super::node::switch(app, wallet, super::node::Tab::Details);
    } else {
        load(app, &c);
        select_tab(app, Tab::Details);
    }
    super::checks::poll(app, &c);
}

/// Open a wallet on the address with this index (a label found in the search). Without one,
/// or in a wallet without an address list, its coins show the label.
pub(crate) fn open_address(a: &mut App, id: &str, index: Option<u32>) {
    a.navigate(&format!("/connections/{id}"));
    if let Some(c) = current(a).filter(|c| c.id == id) {
        load(a, &c);
        a.wallets.detail.address_index = index;
        let listed = index.is_some() && addresses::available(a, &c);
        select_tab(a, if listed { Tab::Addresses } else { Tab::Coins });
    }
}

pub(super) fn select_tab(app: &mut App, tab: Tab) {
    addresses::clear(app);
    app.wallets.detail.originals = Default::default();
    app.wallets.detail.hist_hover = None;
    if tab == Tab::Addresses {
        if current(app).is_some_and(|c| addresses::available(app, &c)) {
            addresses::open(app);
        } else {
            app.wallets.detail.tab = Tab::Transactions;
        }
    } else {
        app.wallets.detail.tab = tab;
    }
}

/// Re-reads after a mutation (the web invalidates every daemon query), keeping the UI state.
pub fn reload(app: &mut App) {
    if app.wallets.detail.wallet.is_empty() {
        return;
    }
    reread_page(app);
    app.refresh_reads();
}

fn reread_page(app: &mut App) {
    let id = app.wallets.detail.wallet.clone();
    if !id.is_empty() && app.route.path() != "/connections" {
        addresses::clear(app);
        send_reads(app, &id);
    }
}

/// Use the same forms over the overview. Never hydrate the wallet page's
/// transaction, graph or history views just to change a setting.
fn list_target(app: &mut App, id: &str) {
    if app.wallets.detail.wallet != id {
        reset_target(app, id);
    } else {
        app.wallets.detail.leave();
    }
    let d = &mut app.wallets.detail;
    d.list_only = true;
    d.encrypted = app.encrypted;
    d.wallets = Read::Loading;
    d.backends.clear();
}

pub fn open_remove(app: &mut App, id: &str) {
    list_target(app, id);
    actions::open_delete(app);
}

pub fn open_edit(app: &mut App, id: &str) {
    list_target(app, id);
    let wallets = app.send_ticket("ui.wallets.list", Value::Null, "wallets.detail.list_edit");
    let backends = app.send_ticket(
        "ui.backends.options",
        Value::Null,
        "wallets.detail.list_edit",
    );
    app.wallets.detail.list_reads = vec![wallets, backends];
}

fn list_edit_reply(app: &mut App, r: &Reply) {
    let Some(i) = app
        .wallets
        .detail
        .list_reads
        .iter()
        .position(|ticket| ticket.answers(app))
    else {
        return;
    };
    let d = &mut app.wallets.detail;
    d.list_reads.swap_remove(i);
    if let Some(e) = &r.error {
        d.list_reads.clear();
        app.toast(
            crate::app::ToastTone::Error,
            &t("connections:detail.edit.couldNotChange"),
            Some(e.clone()),
            None,
        );
        return;
    }
    if r.kind == "ui.wallets.list" {
        d.wallets = Read::Ready(r.data["wallets"].as_array().cloned().unwrap_or_default());
    } else {
        d.backends = r.data["backends"].as_array().cloned().unwrap_or_default();
    }
    if !d.list_reads.is_empty() {
        return;
    }
    if d.wallets
        .ready()
        .is_some_and(|rows| rows.iter().any(|w| w["id"] == d.wallet))
    {
        actions::open_edit(app);
    } else {
        app.toast(
            crate::app::ToastTone::Error,
            &t("connections:manage.changed"),
            None,
            None,
        );
    }
}

pub fn mount_list_dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let d = &app.wallets.detail;
    if !d.list_reads.is_empty() {
        let title = t("common:actions.edit");
        ui::dialog(
            app,
            tk,
            layer,
            "wallets-edit-loading",
            tk.r(24.0),
            &title,
            rune::row()
                .center()
                .child(crate::ui::loading(tk.r(1.25), tk.fg)),
            |a| a.wallets.detail.list_reads.clear(),
        );
    } else if (d.edit.is_some() || d.delete.is_some())
        && let Some(c) = super::conn::find(app, &d.wallet)
    {
        dialogs::mount(app, tk, layer, &c);
    }
}

/// Whether the current route shows a wallet page (not a node page).
pub fn shows_wallet(app: &App) -> bool {
    current(app).is_some()
}

/// The connection the current route shows, when it is a wallet (not a node).
fn current(app: &App) -> Option<Conn> {
    let id = super::route_id(app)?;
    super::conn::find(app, &id).filter(|c| !c.is_node())
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = descriptor::poll(app, tx);
    changed |= originals::poll(app);
    let Some(c) = current(app) else {
        return changed;
    };
    actions::take_pending_copy(app, tx);
    if app.wallets.detail.list_only || app.wallets.detail.wallet != c.id {
        load(app, &c);
        changed = true;
    } else {
        changed |= follow_generation(app) || history::resume(app);
        let detail = &app.wallets.detail;
        if (detail.tx_interrupted || detail.txs.loading()) && detail.tx_first.is_none() {
            txs::load(app);
            changed = true;
        }
    }

    if let Some((_, until)) = app.wallets.detail.copied
        && app.clock >= until
    {
        app.wallets.detail.copied = None;
        changed = true;
    }
    if let Some(at) = app.wallets.detail.reveal.as_ref().and_then(|r| r.close_at) {
        if app.clock >= at {
            app.wallets.detail.reveal = None;
            changed = true;
        } else {
            tx.wake_after(std::time::Duration::from_secs_f64(
                (at - app.clock).max(0.02),
            ));
        }
    }
    if exchange_kind(app, &c).is_some() {
        changed |= crate::wallets::add::exchange::sync_poll(app, tx, &c);
    }
    changed |= super::sources::poll(app, &c);
    changed |= super::checks::poll(app, &c);
    changed |= signers::poll(app);
    changed |= keys::poll(app);
    if app.wallets.detail.tab == Tab::Addresses && !addresses::available(app, &c) {
        addresses::clear(app);
        changed = true;
    } else {
        changed |= addresses::poll(app, tx);
    }
    changed
}

/// The cursor to the next page of a `ui.transactions.list` answer, while there is one.
fn next_cursor(r: &Reply) -> Option<String> {
    if r.error.is_some() || r.data.get("hasMore").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    r.data
        .get("nextCursor")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
}

fn read_of<T>(r: &Reply, ok: impl FnOnce(&Value) -> T) -> Read<T> {
    match &r.error {
        Some(e) => Read::Failed(e.clone()),
        None => Read::Ready(ok(&r.data)),
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if !tag.starts_with("wallets.detail.") {
        return;
    }
    if matches!(
        tag,
        "wallets.detail.dash" | "wallets.detail.utxos" | "wallets.detail.imports"
    ) {
        let Some(i) = app
            .wallets
            .detail
            .page_reads
            .iter()
            .position(|t| t.answers(app))
        else {
            return;
        };
        app.wallets.detail.page_reads.swap_remove(i);
    }
    let d = &mut app.wallets.detail;
    match tag {
        originals::TAG => originals::reply(app, r),
        descriptor::TAG => descriptor::reply(app, r),
        "wallets.detail.list_edit" => list_edit_reply(app, r),
        // A late wallet-page read must not replace the list dialog's own data.
        "wallets.detail.status" | "wallets.detail.backends" | "wallets.detail.wallets"
            if app.route.path() == "/connections" => {}
        "wallets.detail.status" => {
            d.encrypted = r
                .data
                .get("database_encrypted")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        }
        "wallets.detail.backends" => {
            d.backends = r
                .data
                .get("backends")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        }
        "wallets.detail.wallets" => {
            d.wallets = read_of(r, |v| {
                v.get("wallets")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            })
        }
        "wallets.detail.page" => pages::reply(app, r),
        "wallets.detail.txs" => txs::on_first(app, r),
        "wallets.detail.txs_more" => txs::on_more(app, r),
        addresses::TAG => addresses::reply(app, r),
        labels::TAG => labels::reply(app, r),
        signers::TAG => signers::reply(app, r),
        keys::TAG => keys::reply(app, r),
        addresses::exposure::TAG => addresses::exposure::reply(app, r),
        addresses::export::TAG => addresses::export::reply(app, r),
        "wallets.detail.dash" => d.dash = read_of(r, Value::clone),
        "wallets.detail.archive" => archive::on_reply(app, r),
        history::TAG => history::reply(app, r),
        "wallets.detail.utxos" => {
            d.pages.reset_coins();
            d.utxos = read_of(r, Value::clone);
            labels::ask(app, &r.data["utxos"]);
        }
        "wallets.detail.imports" if r.error.is_none() => {
            d.imports = r
                .data
                .get("batches")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        }
        _ => actions::on_reply(app, tag, r),
    }
}

pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if app.route.path() == "/connections" {
        if matches!(ev.key, Key::Escape) && !app.wallets.detail.list_reads.is_empty() {
            app.wallets.detail.list_reads.clear();
            return true;
        }
        if app.wallets.detail.edit.is_none() && app.wallets.detail.delete.is_none() {
            return false;
        }
    } else if current(app).is_none() {
        return false;
    }
    if super::sources::on_key(app, ev) || super::checks::on_key(app, ev) {
        return true;
    }
    if matches!(ev.key, Key::Escape) && app.wallets.detail.cert.open {
        // The trust dialog is the innermost overlay (it stays while a request runs).
        crate::settings::certtrust::close(app, &CERT_HOST);
        return true;
    }
    if matches!(ev.key, Key::Escape) && keys::close(app) {
        return true;
    }
    let d = &mut app.wallets.detail;
    if matches!(ev.key, Key::Escape) {
        if d.addresses.export.take().is_some() || addresses::exposure::dismiss(&mut d.addresses) {
            return true;
        } else if let Some(p) = d.date_picker.take() {
            tx.focus(p.key, true);
        } else if d.select.is_some() {
            d.select = None;
        } else if d.menu {
            d.menu = false;
        } else if d.rollback.is_some() {
            d.rollback = None;
        } else if d.edit.is_some() {
            dialogs::close_edit(app);
        } else if d.delete.is_some() {
            d.delete = None;
        } else if d.archive.is_some() {
            d.archive = None;
        } else if d.icon.is_some() {
            d.icon = None;
        } else if d.output.is_some() {
            d.output = None;
        } else if d.reveal.is_some() {
            d.reveal = None;
        } else {
            return false;
        }
        return true;
    }
    false
}

/// Headless: block until the page's reads answered.
pub fn prime(app: &mut App, c: &Conn) {
    load(app, c);
    super::common::settle(app);
}

// ---- View ------------------------------------------------------------------------------------

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>, c: &Conn) -> El {
    // The page lays out by its own width (`@container/wallet`).
    let width = cx
        .layout_size("wallet-detail")
        .map(|[w, _]| w - 2.0 * tk.page_pad())
        .unwrap_or(1160.0);
    let mut page = col()
        .key("wallet-detail")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background);
    let tab = shown_tab(app, c);
    let workspace = overview::active(c);
    page = page.child(hero::header(app, cx, tk, layer, c, width));
    // Status: how far the source reaches and the one action that fixes it, then each item that
    // needs attention (no backend, the sync error, a balance check, review and prices) as one
    // row; a matching stored balance check adds a quiet row. Only the reconciliation's figures
    // keep a card of their own.
    let archived = actions::is_deprecated(app, c);
    // Refresh all still includes an archived wallet until its first sync (and after a book
    // reset clears it): until then it keeps the no-backend row and Sync now.
    let retired = archived && retired_from_sync(c);
    let notes = notices::all(app, tk, c, retired);
    let mut rows: Vec<El> = Vec::new();
    let coverage =
        super::sources::section(app, tk, c, !notes.backend_missing && !retired, archived);
    let header = coverage.map(|(header, row)| {
        rows.push(row);
        header
    });
    // With nothing to act on (a current source, no row below it) the card stays away; the
    // panel above already says when the wallet last synced.
    let quiet =
        rows.len() == usize::from(header.is_some()) && !super::sources::needs_attention(app, c);
    rows.extend(archive::status_rows(app, tk, c));
    rows.extend(keys::status_rows(app, tk));
    // Keep sync failures, certificate checks and backend setup actionable
    // directly on the tab where the user tried to refresh.
    let details = workspace && tab == Tab::Details;
    let sync = if workspace && !details && !notes.sync_rows.is_empty() {
        Some(status_card(tk, None, notes.sync_rows))
    } else {
        rows.extend(notes.sync_rows);
        None
    };
    let notice = super::checks::notice(app, tk, c, show_checks);
    if !workspace || details {
        rows.extend(notice.or_else(|| super::checks::confirmed(app, tk, c, show_checks)));
    } else {
        rows.extend(notice);
    }
    rows.extend(notes.attention_rows);
    let quiet = quiet && rows.len() == usize::from(header.is_some());
    let mut status =
        (!rows.is_empty() && (!quiet || details)).then(|| status_card(tk, header, rows));
    if workspace {
        let shortcut = (!details && (status.is_some() || !notes.cards.is_empty())).then(|| {
            let label = if !notes.cards.is_empty() {
                t("connections:detail.balanceGap")
            } else {
                t("connections:detail.statusShortcut")
            };
            crate::ui::button::button(
                tk,
                "wd-status-link",
                crate::ui::button::Variant::Ghost,
                crate::ui::button::Size::Sm,
                Some(&I::TRIANGLE_ALERT),
                &label,
                true,
            )
            .on_press(show_checks)
        });
        let tabs = txs::tabs(app, tk, c, width);
        let strip = if width >= tk.r(58.) {
            row()
                .w_full()
                .center_y()
                .child(tabs.w(0.).grow(1.))
                .children(shortcut)
        } else {
            col().w_full().items_start().child(tabs).children(shortcut)
        };
        page = page.child(strip);
        if tab == Tab::Overview {
            page = page.child(overview::summary(app, tk, c, width));
        }
        page = page.children(sync);
    } else {
        page = page
            .child(hero::hero(app, tk, c, width).key("wd-wallet-balance"))
            .children(status.take());
    }
    if exchange_kind(app, c).is_some() {
        page = page.child(crate::wallets::add::exchange::sync_card(
            app,
            cx,
            tk,
            c,
            sync_running(app) && !crate::wallets::add::exchange::sync_pending(app),
        ));
    }
    if !workspace || details {
        page = page.children(notes.cards);
    }
    if !overview::active(c) {
        page = page.child(txs::tabs(app, tk, c, width));
    }
    page = match tab {
        Tab::Overview => page.child(overview::activity(app, tk, c, width, notes.pending)),
        Tab::Transactions => page.child(txs::panel(app, tk, c, width).key("wd-transactions")),
        Tab::Coins => page.children(coins::panel(app, tk, width)),
        Tab::Addresses => page.child(addresses::panel(app, tk, width)),
        Tab::Details => page.children(info::panel(app, tk, c, width, status)),
    };
    dialogs::mount(app, tk, layer, c);
    descriptor::dialog(app, tk, layer, c);
    addresses::exposure::mount(app, tk, layer);
    addresses::export::mount(app, tk, layer);
    archive::mount(app, tk, layer, c);
    keys::mount(app, tk, layer, c);
    super::sources::mount(app, tk, layer);
    super::checks::mount(app, tk, layer);
    page
}

/// Whether Refresh all skips an archived wallet: only once it has synced
/// (`kassiber_wallets::config::in_sync_all`).
fn retired_from_sync(c: &Conn) -> bool {
    c.last_sync_at
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
}

/// The Status card: its header strip (once coverage is read), then its rows divided by rules.
fn status_card(tk: &Tk, header: Option<El>, rows: Vec<El>) -> El {
    let mut card = ui::card(tk)
        .key("wd-status")
        .role("region")
        .label(t("connections:detail.status.title"))
        .children(header);
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(if i == 0 {
            r
        } else {
            r.border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
        });
    }
    card
}

/// Where the Status card's balance rows lead: the Details tab lists every check.
fn show_checks(a: &mut App) {
    addresses::clear(a);
    a.wallets.detail.tab = Tab::Details;
}

/// `ScreenSkeleton titleWidth="w-44"` while the snapshot loads.
pub fn skeleton(tk: &Tk) -> El {
    let bar = |w: f32, h: f32| ui::skeleton(tk, Some(w), h);
    let mut metrics = row().w_full();
    for i in 0..4 {
        let mut cell = col()
            .grow(1.0)
            .padding(tk.r(1.0))
            .gap(tk.r(0.5))
            .child(bar(tk.r(6.0), tk.r(0.75)))
            .child(bar(tk.r(5.0), tk.r(1.5)))
            .child(bar(tk.r(8.0), tk.r(0.75)));
        if i < 3 {
            cell = cell
                .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
                .border_layout();
        }
        metrics = metrics.child(cell);
    }
    let mut list = col().w_full();
    for _ in 0..8 {
        list = list.child(
            row()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.75))
                .gap(tk.r(0.75))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(
                    col()
                        .grow(1.0)
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(11.0), tk.r(1.0)))
                        .child(bar(tk.r(16.0), tk.r(0.75))),
                )
                .child(
                    col()
                        .w(96.0)
                        .items_end()
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(5.0), tk.r(1.0)))
                        .child(bar(tk.r(3.5), tk.r(0.75))),
                ),
        );
    }
    col()
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .busy(true)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    col()
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(7.0), tk.r(0.75)))
                        .child(bar(tk.r(11.0), tk.r(1.25))),
                )
                .child(
                    row()
                        .gap(tk.r(0.75))
                        .child(bar(tk.r(6.0), tk.r(2.0)))
                        .child(bar(tk.r(7.0), tk.r(2.0))),
                ),
        )
        .child(ui::card(tk).child(metrics))
        .child(
            ui::card(tk)
                .child(
                    col()
                        .w_full()
                        .px(tk.r(1.0))
                        .py(tk.r(0.75))
                        .gap(tk.r(0.5))
                        .child(bar(tk.r(9.0), tk.r(1.0)))
                        .child(bar(tk.r(14.0), tk.r(0.75))),
                )
                .child(list),
        )
}

/// The "not found" state: `flex flex-1 flex-col items-center justify-center gap-4 p-12
/// text-muted-foreground`, the message and a Back to wallets outline button.
pub fn not_found(app: &App, tk: &Tk, id: &str) -> El {
    // `flex flex-1 … justify-center`: the page's scroll area gives it no height, so it sits at
    // the top, centred across.
    let _ = app;
    col()
        .w_full()
        .padding(tk.r(3.0))
        .gap(tk.r(1.0))
        .items_center()
        .child(
            text(tr("connections:detail.notFound", &[("id", id)]))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg),
        )
        .child(
            crate::txdetail::widgets::button(
                tk,
                "wd-notfound-back",
                crate::txdetail::widgets::Variant::Outline,
                crate::txdetail::widgets::Size::Sm,
                Some(&I::ARROW_LEFT),
                &t("connections:detail.backToWallets"),
                true,
            )
            .role("link")
            .on_press(|a: &mut App| a.navigate("/connections")),
        )
}

// ---- Scenes ----------------------------------------------------------------------------------

fn open_by_label(a: &mut App, label: &str) {
    if let Some(id) = super::scene_id_by_label(a, label) {
        super::scene_route(a, &format!("/connections/{id}"));
    }
}

/// The demo wallet a scene opens with [`open_wallet`], if it does: the long-value scenes. The
/// scene check skips these by name on its default empty book, fails them on any other book
/// without that wallet, and counts them only when the wallet's page drew
/// (`super::ScenePage`).
#[cfg(test)]
pub fn scene_wallet(scene: &str) -> Option<&'static str> {
    (scene.starts_with("wallets-detail-long")
        || scene.starts_with("wallets-detail-signers")
        || scene.starts_with("wallets-detail-sources")
        || scene == "wallets-detail-spending-exposure")
        .then_some(SPENDING)
}

/// [`open_by_label`] for the long-value scenes, which only mean something on a wallet's
/// page: a book without the wallet fails the scene loudly instead of rendering the page it was
/// on, which the scene check would otherwise count as a wallet render. Run them on the render
/// seed or the regtest demo (`rune-checks.sh --book <data root>`); every scene that calls this
/// must be named by [`scene_wallet`].
fn open_wallet(a: &mut App, label: &str) {
    let Some(id) = super::scene_id_by_label(a, label) else {
        panic!(
            "this scene needs a wallet labelled {label:?}: render it on a demo book \
             (rune-checks.sh --book <data root>), not an empty one"
        );
    };
    super::scene_route(a, &format!("/connections/{id}"));
}

/// [`open_wallet`] on a tab.
fn open_wallet_tab(a: &mut App, label: &str, tab: Tab) {
    open_wallet(a, label);
    a.wallets.detail.tab = tab;
}

/// The long Edit scene's backends: two whose names differ only at the end, the second chosen.
fn long_backends(a: &mut App) {
    let chain = crate::wallets::conn::find(a, &a.wallets.detail.wallet)
        .map(|c| wallet_chain(a, &c))
        .unwrap_or_else(|| "bitcoin".into());
    for n in ["1", "2"] {
        a.wallets.detail.backends.push(json!({
            "name": format!("scene-electrum-{n}"),
            "display_name": format!(
                "Electrum at the notary's office in Vienna, rack B, node {n}"
            ),
            "kind": "electrum",
            "chain": chain,
            "network": "main",
        }));
    }
}

/// [`super::scene_long_values`] on the open wallet, plus SYNTHETIC names whose ends tell them
/// apart (the shared suffix would end them alike): a backend (Last sync, Details, Edit) and two
/// BTCPay provenance routes whose store ids differ only at the end (Details, Edit).
fn long_values(a: &mut App) {
    super::scene_long_values(a);
    let id = a.wallets.detail.wallet.clone();
    let Read::Ready(rows) = &mut a.wallets.detail.wallets else {
        return;
    };
    for w in rows.iter_mut().filter(|w| s(w, "id") == Some(id.as_str())) {
        w["backend"] = json!({
            "name": "electrum-notary-office-vienna-rack-b.home.example.internal-node-2",
            "kind": "electrum",
            "source": "config",
        });
        w["btcpay_provenance"] = json!([1, 2].map(|n| json!({
            "backend": "btcpay-notary-office-vienna.home.example.internal",
            "store_id": format!("8xQ3vKmP2rT7wYcN5bH9dLfA4sE6gJ1u-store-{n}"),
            "payment_method_id": "BTC-CHAIN",
        })));
    }
}

/// SYNTHETIC: where the book has no UTXO inventory for the wallet (an address wallet without a
/// scanned backend), two coins: one on a branch and index (the index ends its label), one with an
/// address label. [`long_values`] then lengthens both labels.
fn long_utxos(a: &mut App) {
    let has_rows = a
        .wallets
        .detail
        .utxos
        .ready()
        .and_then(|inv| inv.get("utxos"))
        .and_then(Value::as_array)
        .is_some_and(|rows| !rows.is_empty());
    if has_rows {
        return;
    }
    let coin = |n: u32, label: (&str, &str)| {
        let txid = format!("{n:x}").repeat(64)[..64].to_owned();
        let mut row = json!({
            "id": format!("scene-utxo-{n}"),
            "outpoint": format!("{txid}:{n}"),
            "txid": txid,
            "amount": 0.125 * f64::from(n),
            "amount_sat": 12_500_000 * n,
            "asset": "BTC",
            "address": format!("bcrt1qscene{n}xy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh"),
            "confirmation_status": "confirmed",
            "confirmations": 120 * n,
            "block_time": format!("2025-0{n}-14T09:30:00Z"),
        });
        row[label.0] = json!(label.1);
        if label.0 == "branch_label" {
            row["address_index"] = json!(40 + n);
        }
        row
    };
    a.wallets.detail.utxos = Read::Ready(json!({
        "support": {"supported": true, "status": "supported"},
        "summary": {"count": 2, "returned_count": 2, "truncated": false},
        "freshness": {"active_count": 2, "stale": false},
        "utxos": [
            coin(1, ("branch_label", "Receive")),
            coin(2, ("address_label", "Change from the 2024 consolidation")),
        ],
    }));
}

/// The long Edit scenes' dialog: [`long_backends`] with the second one chosen.
fn long_edit(a: &mut App) {
    open_wallet(a, SPENDING);
    long_backends(a);
    long_values(a);
    actions::open_edit(a);
    if let Some(f) = a.wallets.detail.edit.as_mut() {
        f.backend = "scene-electrum-2".into();
    }
}

/// The long Details scenes' tab: [`long_imports`] and [`long_values`].
fn long_details(a: &mut App) {
    open_wallet_tab(a, SPENDING, Tab::Details);
    long_imports(a);
    long_values(a);
}

/// Two file imports whose names differ only in their suffix, each beside its rollback.
fn long_imports(a: &mut App) {
    for year in ["2024", "2025"] {
        a.wallets.detail.imports.push(json!({
            "id": format!("scene-import-{year}"),
            "source_filename": format!("kraken-ledger-{year}.csv"),
            "source_format": "csv",
            "rows_present": 12,
            "imported_at": format!("{year}-12-31T12:00:00Z"),
        }));
    }
}

const SPENDING: &str = "Spending";
const LIQUID: &str = "Liquid Treasury 2024";
const LIQUID_DEPRECATED: &str = "Liquid Treasury";
const SILENT: &str = "Silent Payments";

fn with_tab(a: &mut App, label: &str, tab: Tab) {
    open_by_label(a, label);
    a.wallets.detail.tab = tab;
}

/// The Coins tab of a BTCPay wallet: before the first list (`None`), or after one the key may not
/// read, without or with older coins.
fn btcpay_coins(a: &mut App, older: Option<bool>) {
    with_tab(a, SPENDING, Tab::Coins);
    long_utxos(a);
    if let Read::Ready(inv) = &mut a.wallets.detail.utxos {
        inv["wallet"] = json!({"sync_mode": "btcpay", "backend": {"name": "shop"}});
        inv["support"] = json!({"supported": true, "status": "supported", "reason": "btcpay"});
        inv["freshness"] = match older {
            None => json!({"status": "never_refreshed", "stale": true}),
            Some(_) => json!({"status": "stale", "stale": true, "failure": "permission",
                              "last_seen_at": (older == Some(true)).then_some("2026-08-14T09:30:00Z")}),
        };
        if older != Some(true) {
            inv["utxos"] = json!([]);
            inv["totals"] = json!([]);
            inv["summary"]["count"] = json!(0);
        }
    }
}

/// A sync that failed on the wallet's backend certificate (synthetic: the daemon's fixed text,
/// nothing was contacted).
fn cert_failure(a: &mut App, problem: crate::settings::certtrust::Problem) {
    open_by_label(a, SPENDING);
    let line = match problem {
        crate::settings::certtrust::Problem::Changed => {
            "Spending refresh failed: This server's certificate changed: it no longer matches the certificate trusted for this backend"
        }
        crate::settings::certtrust::Problem::Untrusted => {
            "Spending refresh failed: The server's TLS certificate is not signed by an authority Kassiber trusts"
        }
    };
    a.wallets.detail.sync_error = Some(line.into());
    a.wallets.detail.cert_problem = Some(problem);
    // The demo book's `ui.wallets.list` reports this wallet's backend kind as "" (so the web
    // offers nothing there); the scene names a pinnable kind, as a TLS Electrum server would.
    if let Read::Ready(rows) = &mut a.wallets.detail.wallets {
        for w in rows
            .iter_mut()
            .filter(|w| w.get("label").and_then(Value::as_str) == Some(SPENDING))
        {
            if let Some(b) = w.get_mut("backend").and_then(Value::as_object_mut) {
                b.insert("kind".into(), json!("electrum"));
            }
        }
    }
}

/// The bundled demo uses an address list for Spending. Give only the
/// synthetic scene's connection the descriptor tabs its sample rows need.
fn open_as_descriptor(a: &mut App) {
    open_wallet(a, SPENDING);
    if let Some(wallet) = a
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data["connections"].as_array_mut())
        .and_then(|rows| rows.iter_mut().find(|c| c["id"] == a.wallets.detail.wallet))
    {
        wallet["kind"] = json!("descriptor");
    }
}

fn sources_scene(a: &mut App, missing: bool, twice: bool) {
    open_as_descriptor(a);
    keys::scene(a, missing, twice);
}

fn signers_scene(a: &mut App) {
    open_as_descriptor(a);
    signers::scene(a);
}

pub const SCENES: &[crate::app::Scene] = &[
    // The real flow's starting point: a watch-only address wallet on `local-tls` (a local
    // self-signed TLS server); nothing is contacted until a script presses Refresh.
    ("certdelta-real-wallet", |a| {
        open_by_label(a, "Local TLS Watch")
    }),
    // The live updates switch, offered for a wallet on the user's own server.
    ("wallet-live-updates", |a| {
        open_by_label(a, "Local TLS Watch");
        crate::wallets::live::scene(a);
        select_tab(a, Tab::Details);
    }),
    ("certdelta-wallet-offer", |a| {
        cert_failure(a, crate::settings::certtrust::Problem::Untrusted)
    }),
    ("certdelta-wallet-offer-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        cert_failure(a, crate::settings::certtrust::Problem::Untrusted)
    }),
    ("certdelta-wallet-offer-changed-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        cert_failure(a, crate::settings::certtrust::Problem::Changed)
    }),
    ("certdelta-wallet-offer-dialog", |a| {
        cert_failure(a, crate::settings::certtrust::Problem::Changed);
        let row = a.wallets.detail.wallets.ready().and_then(|r| {
            r.iter()
                .find(|w| w.get("label").and_then(Value::as_str) == Some(SPENDING))
                .cloned()
        });
        let name = row
            .as_ref()
            .and_then(|w| w.get("backend"))
            .and_then(|b| s(b, "name"))
            .unwrap_or("")
            .to_owned();
        crate::settings::certtrust::open(
            a,
            &CERT_HOST,
            &name,
            &name,
            Some(crate::settings::certtrust::Problem::Changed),
        );
    }),
    ("wallets-detail-spending", |a| open_by_label(a, SPENDING)),
    ("wallets-detail-icon", |a| {
        open_by_label(a, SPENDING);
        super::icon::scene(a);
    }),
    ("wallets-detail-spending-addresses", |a| {
        open_by_label(a, SPENDING);
        addresses::scene(a);
    }),
    ("wallets-detail-spending-address-labels", |a| {
        open_by_label(a, SPENDING);
        addresses::scene(a);
        let long =
            "Deposit for the flat in the Liechtensteinstrasse, back in March 2027 (synthetic)";
        for (branch, index, label) in [
            (0, 2, "Rent March"),
            (0, 3, "Invoice 2025-014, not paid yet"),
            (1, 1, long),
        ] {
            let address = format!("bcrt1qdemo{branch}{index:04}");
            a.wallets.detail.labels.name(&address, label);
        }
    }),
    ("wallets-detail-coin-labels", |a| {
        with_tab(a, SPENDING, Tab::Coins);
        a.wallets.detail.utxos = Read::Loading;
        long_utxos(a);
        let coin = |a: &App, i: usize, key: &str| {
            let coins = a.wallets.detail.utxos.ready().map(|v| &v["utxos"][i][key]);
            coins.and_then(Value::as_str).unwrap_or_default().to_owned()
        };
        let (outpoint, address) = (coin(a, 0, "outpoint"), coin(a, 1, "address"));
        a.wallets.detail.labels.name(&outpoint, "Rent March");
        a.wallets
            .detail
            .labels
            .name(&address, "Deposit for the flat, back in 2027");
    }),
    ("wallets-detail-spending-exposure", |a| {
        open_as_descriptor(a);
        addresses::exposure::scene(a);
    }),
    ("wallets-detail-spending-address-export", |a| {
        open_by_label(a, SPENDING);
        addresses::scene(a);
        addresses::export::open(a);
    }),
    ("wallets-detail-spending-coins", |a| {
        with_tab(a, SPENDING, Tab::Coins)
    }),
    ("wallets-detail-spending-details", |a| {
        with_tab(a, SPENDING, Tab::Details)
    }),
    // SYNTHETIC: the demo wallet as a 2-of-3 descriptor account.
    ("wallets-detail-signers", signers_scene),
    ("wallets-detail-signers-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        signers_scene(a);
    }),
    // SYNTHETIC: the demo wallet as a Wasabi wallet with a history and keys.
    ("wallets-detail-sources", |a| sources_scene(a, false, false)),
    ("wallets-detail-sources-missing", |a| {
        sources_scene(a, true, true)
    }),
    ("wallets-detail-sources-add", |a| {
        sources_scene(a, true, false);
        keys::open_add(a);
    }),
    ("wallets-detail-sources-merge", |a| {
        sources_scene(a, false, true);
        keys::open_merge(a);
    }),
    ("wallets-detail-liquid", |a| open_by_label(a, LIQUID)),
    ("wallets-detail-liquid-coins", |a| {
        with_tab(a, LIQUID, Tab::Coins)
    }),
    // SYNTHETIC: the coins of a BTCPay store's wallet, never read, refused and listed long ago.
    ("wallets-detail-btcpay-coins", |a| btcpay_coins(a, None)),
    ("wallets-detail-btcpay-coins-key-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        btcpay_coins(a, Some(false));
    }),
    ("wallets-detail-btcpay-coins-old-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        btcpay_coins(a, Some(true));
    }),
    ("wallets-detail-liquid-details", |a| {
        with_tab(a, LIQUID, Tab::Details)
    }),
    ("wallets-detail-liquid-deprecated", |a| {
        open_by_label(a, LIQUID_DEPRECATED)
    }),
    ("wallets-detail-silent", |a| open_by_label(a, SILENT)),
    ("wallets-detail-menu", |a| {
        open_by_label(a, SPENDING);
        a.wallets.detail.menu = true;
    }),
    ("wallets-detail-liquid-menu", |a| {
        open_by_label(a, LIQUID);
        a.wallets.detail.menu = true;
    }),
    ("wallets-detail-edit", |a| {
        open_by_label(a, SPENDING);
        actions::open_edit(a);
    }),
    ("wallets-detail-liquid-edit", |a| {
        open_by_label(a, LIQUID);
        actions::open_edit(a);
    }),
    ("wallets-detail-edit-backend", |a| {
        open_by_label(a, SPENDING);
        actions::open_edit(a);
        a.wallets.detail.select = Some(Select::Backend);
    }),
    ("wallets-detail-remove", |a| {
        open_by_label(a, SPENDING);
        actions::open_delete(a);
    }),
    ("wallets-detail-reveal", |a| {
        open_by_label(a, LIQUID);
        actions::open_reveal(a);
    }),
    ("wallets-detail-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_by_label(a, SPENDING);
    }),
    ("wallets-detail-light-coins", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        with_tab(a, SPENDING, Tab::Coins);
    }),
    ("wallets-detail-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_by_label(a, SPENDING);
    }),
    ("wallets-detail-de-coins", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        with_tab(a, SPENDING, Tab::Coins);
    }),
    ("wallets-detail-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        with_tab(a, SPENDING, Tab::Coins);
    }),
    ("wallets-detail-history-hover", |a| {
        open_by_label(a, SPENDING);
        a.wallets.detail.hist_hover = Some(40);
    }),
    ("wallets-detail-utxo-sorted", |a| {
        with_tab(a, SPENDING, Tab::Coins);
        a.wallets.detail.utxo_sort = Sort::SizeDesc;
    }),
    // SYNTHETIC coverage (`sources::scene_sample`): a file source behind with a statement gap,
    // a changed remembered file and a scan warning; then the statement dialog.
    ("wallets-detail-coverage", |a| {
        open_by_label(a, SPENDING);
        super::sources::scene_sample(a, false);
    }),
    ("wallets-detail-coverage-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_by_label(a, SPENDING);
        super::sources::scene_sample(a, false);
    }),
    ("wallets-detail-coverage-attest", |a| {
        open_by_label(a, SPENDING);
        super::sources::scene_sample(a, true);
    }),
    // Worst-case names, backend URLs and file names (`super::scene_long_values`).
    ("wallets-detail-long", |a| {
        open_wallet(a, SPENDING);
        long_values(a);
    }),
    ("wallets-detail-long-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_wallet(a, SPENDING);
        long_values(a);
    }),
    ("wallets-detail-long-details", long_details),
    ("wallets-detail-import-original", originals::scene),
    ("wallets-detail-import-undo", |app| {
        originals::scene(app);
        app.wallets.detail.rollback = Some(Rollback {
            blocking_transaction: None,
            batch: serde_json::json!({"id":"whole:example"}),
            plan: Some(
                serde_json::json!({"whole_import":true,"runs":2,"transactions_to_delete":12,"wallets_removed":1,"restored":3,"import_originals_removed":2,"plan_digest":"example"}),
            ),
            plan_pending: false,
            pending: false,
            error: None,
        });
    }),
    ("wallets-detail-import-retry", originals::retry_scene),
    // The rollback confirmation of an import whose file name has no space or hyphen to break
    // at: the whole name stays inside the dialog. Nothing is planned or deleted.
    ("wallets-detail-long-rollback", |a| {
        long_details(a);
        let mut batch = a.wallets.detail.imports.last().cloned().unwrap_or_default();
        batch["source_filename"] =
            "KrakenLedgerExport_FullYearStatement_Account0042_NotaryVaultVienna_2025.csv".into();
        batch["import_review"] = json!({"reason":"csv_bom", "rows":1});
        a.wallets.detail.rollback = Some(Rollback {
            blocking_transaction: None,
            batch,
            plan: Some(json!({"custody_legs_detached": 2, "reimport_ranges_cleared": 1})),
            plan_pending: false,
            pending: false,
            error: None,
        });
    }),
    // A 10,000 BTC balance beside the chart: the fact pane widens (or the chart stacks below)
    // so every digit shows, in either currency.
    ("wallets-detail-long-balance", |a| {
        open_wallet(a, SPENDING);
        super::scene_large_balance(a, Some(SPENDING));
        long_values(a);
    }),
    ("wallets-detail-long-balance-fiat-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        a.prefs.currency = crate::app::Currency::Fiat;
        open_wallet(a, SPENDING);
        super::scene_large_balance(a, Some(SPENDING));
        long_values(a);
    }),
    ("wallets-detail-long-coins", |a| {
        open_wallet_tab(a, SPENDING, Tab::Coins);
        long_utxos(a);
        long_values(a);
    }),
    // Edit with a long chosen backend (cut in the middle, whole on hover), then its list open.
    ("wallets-detail-long-edit", long_edit),
    ("wallets-detail-long-edit-backends", |a| {
        long_edit(a);
        a.wallets.detail.select = Some(Select::Backend);
    }),
    ("wallets-detail-long-coverage", |a| {
        open_wallet(a, SPENDING);
        super::sources::scene_sample(a, false);
        long_values(a);
    }),
    // SYNTHETIC balance checks (`checks::scene_sample`): a differing manual balance, a matching
    // chain one (the page's warning); a matching manual one (the Coverage card's quiet line);
    // the Details tab's list, its history with Remove; the menu's Add balance; the Add balance
    // dialog; the Needs attention row.
    ("wallets-detail-checks", |a| {
        open_by_label(a, SPENDING);
        scene_live_coverage(a);
        super::checks::scene_sample(a, false);
    }),
    ("wallets-detail-checks-confirmed", |a| {
        open_by_label(a, SPENDING);
        scene_live_coverage(a);
        super::checks::scene_sample_matching(a);
    }),
    // SYNTHETIC: everything in order: a current live source with a backend, nothing to review,
    // no balance check worth a row. The Status card is its header and coverage row alone.
    ("wallets-detail-status-ok", |a| {
        open_by_label(a, SPENDING);
        scene_live_coverage(a);
        if let Read::Ready(v) = &mut a.wallets.sources.read
            && let Some(cov) = v["sources"].get_mut(0)
        {
            cov["freshness_state"] = json!("current");
            cov["action"] = json!("");
            cov["needs_action"] = json!(false);
            cov["covered_through"] = json!("2026-12-07");
            cov["live"]["last_sync_at"] = json!("2026-12-07T09:00:00Z");
        }
        let id = a.wallets.detail.wallet.clone();
        if let Read::Ready(ws) = &mut a.wallets.detail.wallets {
            for w in ws.iter_mut().filter(|w| w["id"] == id.as_str()) {
                w["backend"] = json!({"name": "home-node", "kind": "electrum"});
            }
        }
        a.wallets.detail.dash = Read::Ready(json!({"summary": {}}));
        a.wallets.detail.sync_error = None;
        let card = &mut a.wallets.checks.card;
        card.wallet = id;
        card.generation = a.book_generation;
        card.read = Read::Ready(json!({"journals": {"status": "current"}, "checkpoints": []}));
    }),
    // The Archive confirmation (More menu → Archive wallet…). Nothing is sent.
    ("wallets-detail-archive", |a| {
        open_by_label(a, SPENDING);
        a.wallets.detail.archive = Some(archive::ArchiveForm::default());
    }),
    ("wallets-detail-checks-details", |a| {
        open_by_label(a, SPENDING);
        super::checks::scene_sample(a, false);
        a.wallets.detail.tab = Tab::Details;
    }),
    ("wallets-detail-checks-history-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_by_label(a, SPENDING);
        super::checks::scene_sample(a, true);
        a.wallets.detail.tab = Tab::Details;
    }),
    ("wallets-detail-checks-menu", |a| {
        open_by_label(a, SPENDING);
        super::checks::scene_sample_matching(a);
        a.wallets.detail.menu = true;
    }),
    ("wallets-detail-checks-add", |a| {
        open_by_label(a, SPENDING);
        super::checks::scene_sample(a, false);
        a.wallets.checks.card.add = Some(Default::default());
    }),
    ("wallets-detail-checks-attention", |a| {
        open_by_label(a, SPENDING);
        super::checks::scene_sample(a, false);
        a.shell.popup = Some(crate::shell::Popup::Notifications);
    }),
    ("wallets-detail-notfound", |a| {
        super::scene_route(a, "/connections/does-not-exist")
    }),
];

/// SYNTHETIC: the open wallet's coverage as a live source last synced four days before the demo
/// book's end, so the Status card shows its first section as a real address wallet does.
fn scene_live_coverage(a: &mut App) {
    super::sources::scene_sample(a, false);
    if let Read::Ready(v) = &mut a.wallets.sources.read
        && let Some(cov) = v["sources"].get_mut(0)
    {
        *cov = json!({
            "wallet_id": cov["wallet_id"], "wallet": cov["wallet"], "kind": "address",
            "completeness_class": "live", "source_mode": "live",
            "covered_from": "2017-08-31", "covered_through": "2026-12-02",
            "freshness_state": "behind", "reason": "", "action": "sync", "needs_action": true,
            "live": {"last_sync_at": "2026-12-02T18:05:00Z", "last_sync_status": "ok",
                     "last_sync_error_code": null, "api_history_limit": null},
            "transactions": {"count": 341, "first_at": "2017-09-01", "last_at": "2026-11-03"},
        });
    }
    a.wallets.sources.file_check = None;
}

/// URL-encodes a query value (the transactions route's codec).
pub fn notices_enc(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (c as char).to_string()
            }
            _ => format!("%{c:02X}"),
        })
        .collect()
}

/// Close both reveal flows and cancel any unpublished clipboard write.
/// Keep outstanding request serials so late replies cannot satisfy a new dialog.
pub(crate) fn conceal(app: &mut App) {
    app.wallets.detail.output = None;
    app.wallets.detail.reveal = None;
    forget_pending_copy();
}

/// Drops revealed wallet material still waiting for the clipboard (lock, book switch).
pub fn forget_pending_copy() {
    actions::forget_pending_copy();
}

#[cfg(test)]
mod transient_tests {
    use super::*;

    /// Codex on #1002: Edit from the row menu opens the Edit form only once the wallet's
    /// details have arrived, so the form starts from the stored birthday (opened earlier it
    /// would clear it on save).
    #[test]
    fn edit_from_the_row_menu_waits_for_the_wallet_details() {
        let mut app = crate::app::tests::quiet_app();
        let snapshot = crate::app::Reply {
            kind: "ui.overview.snapshot".into(),
            data: serde_json::json!({"connections": [{"id": "w", "label": "Multi", "kind": "descriptor"}]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.reads.insert("ui.overview.snapshot".into(), snapshot);
        // A book is open, so the shell does not redirect to onboarding.
        app.onboarding.identity = Some(Default::default());
        app.route = crate::app::Route("/connections".into());
        open_edit(&mut app, "w");
        let answer = |app: &mut App, kind: &str, data: Value| {
            let id = app
                .pending
                .iter()
                .find(|(_, k)| k.1 == kind)
                .unwrap()
                .0
                .clone();
            app.deliver_as(
                "wallets.detail.list_edit",
                &id,
                crate::app::Reply {
                    kind: kind.into(),
                    data,
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
        };
        answer(
            &mut app,
            "ui.wallets.list",
            serde_json::json!({"wallets":[{
                "id": "w", "label": "Multi", "kind": "descriptor", "birthday": "2024-03-01"
            }]}),
        );
        assert!(app.wallets.detail.edit.is_none());
        on_reply(
            &mut app,
            "wallets.detail.wallets",
            &crate::scene_reply(serde_json::json!({"wallets": []}), None),
        );
        answer(
            &mut app,
            "ui.backends.options",
            serde_json::json!({"backends":[]}),
        );
        assert_eq!(app.route.path(), "/connections");
        let form = app.wallets.detail.edit.as_ref().expect("the Edit form");
        assert_eq!(form.birthday.text, "2024-03-01");
        assert!(app.wallets.detail.list_reads.is_empty());
    }

    /// CodeRabbit on #999: Refresh all still includes an archived wallet until its first sync,
    /// so only one that has synced counts as retired (and loses the no-backend row).
    #[test]
    fn an_archived_wallet_is_retired_only_once_it_has_synced() {
        let never = Conn {
            last_sync_at: None,
            ..Default::default()
        };
        let blank = Conn {
            last_sync_at: Some(" ".into()),
            ..Default::default()
        };
        let synced = Conn {
            last_sync_at: Some("2026-12-02T18:05:00Z".into()),
            ..Default::default()
        };
        assert!(!retired_from_sync(&never));
        assert!(!retired_from_sync(&blank));
        assert!(retired_from_sync(&synced));
    }

    /// Codex 4660315085: Sync now on an exchange wallet's Coverage card sends its exchange
    /// sync; the page's Refresh would return without a request for an exchange wallet.
    #[test]
    fn coverage_sync_now_syncs_an_exchange_wallet_from_its_exchange() {
        let mut app = crate::app::tests::quiet_app();
        let snapshot = crate::app::Reply {
            kind: "ui.overview.snapshot".into(),
            data: serde_json::json!({"connections": [{"id": "x", "label": "Kraken", "kind": "kraken"}]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.reads.insert("ui.overview.snapshot".into(), snapshot);
        app.wallets.detail.wallet = "x".into();
        // An exchange wallet is an API connection once its config names a backend.
        app.wallets.detail.wallets = Read::Ready(vec![serde_json::json!({
            "id": "x", "label": "Kraken", "kind": "kraken", "backend": {"name": "kraken"}
        })]);
        sync_now(&mut app);
        assert!(
            app.sent.iter().any(|(kind, args)| kind == "ui.connections.exchange.sync" && args["wallet"] == "x"),
            "the exchange sync was sent"
        );
        assert!(!app.wallets.detail.syncing, "not the generic wallet sync");
        assert!(sync_running(&app));
        app.wallets.detail.wallet = "another".into();
        assert!(!sync_running(&app), "another wallet is still usable");
    }

    /// A book refresh re-reads the open wallet once and starts no refresh of its own (which
    /// would bump the generation again and loop).
    #[test]
    fn a_book_refresh_rereads_the_wallet_without_another_refresh() {
        let mut app = crate::app::tests::quiet_app();
        app.wallets.detail.wallet = "w1".into();
        app.book_generation += 1;
        let phase = app.cycle.phase;
        assert!(follow_generation(&mut app));
        assert_eq!(app.cycle.phase, phase, "no book refresh started");
        assert!(!follow_generation(&mut app), "once per refresh");
    }
}
