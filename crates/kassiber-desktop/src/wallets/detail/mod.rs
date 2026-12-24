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
//! - `info`: the Details tab (connection details, `ImportRunsPanel`, Samourai, BTCPay).
//! - `dialogs`: the More actions menu and the edit / reveal / remove / rollback dialogs.
//! - `signers`: the Signers card; `roster` the key workspace it opens, `local` its saved checks.
//! - `proofs`: the signature marks of the transaction rows; `files` the card of a saved file.
//! - `draft`: Send, Receive and the signing queue (Pro only).
//! - `ui`: shadcn pieces drawn locally.

pub(super) mod actions;
mod addresses;
mod archive;
mod coins;
mod descriptor;
mod dialogs;
#[cfg(feature = "pro")]
mod draft;
mod files;
mod local;
#[cfg(feature = "pro")]
pub(crate) use draft::{accelerate_transaction, reveal_input, reveal_output};
#[cfg(feature = "pro")]
pub(super) use draft::{
    payment_active, payment_page, previous as payment_back, receive_active, receive_page,
};
pub(super) mod hero;
pub(super) mod history;
mod info;
pub(crate) use info::rollback_warnings;
mod keys;
pub(crate) mod menu;
mod notices;
mod overview;
mod pages;
mod proofs;
mod roster;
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
pub(crate) use archive::flag as archive_flag;
pub(crate) use notices::wallet_issues;
pub(super) use overview::navigation_title;

pub(crate) fn open_status(app: &mut App, tx: &mut Tx) {
    if super::focused(app)
        || !super::tree::area(app)
        || !current(app).is_some_and(|c| c.id == app.wallets.detail.wallet)
    {
        return;
    }
    select_tab(app, Tab::Details);
    tx.scroll_to_instant("app-main", 0., 0.);
}

pub(super) fn picker_balance(a: &App, c: &Conn) -> Option<String> {
    if a.prefs.hide_sensitive() || !overview::active(c) {
        return None;
    }
    match super::account_groups::member(a, &c.id) {
        Some((_, account)) => account.balance_msat.map(super::account_groups::value),
        None => Some(hero::asset_amount(c)),
    }
}

pub(super) fn watch_only(a: &App, c: &Conn) -> bool {
    !cfg!(feature = "pro")
        || !a.prefs.experimental_pro
        || c.kind != "descriptor"
        || c.chain.as_deref().is_some_and(|v| v != "bitcoin")
        || c.deprecated
        || (a.wallets.detail.wallet == c.id
            && roster::visible(a)
            && (a.wallets.detail.watch_script.is_some()
                || matches!(a.wallets.detail.policy, roster::Policy::Unsupported)))
}
const INSPECTION: &str = "ui.wallets.inspection";
pub(crate) fn write_new(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
pub(crate) fn sats(value: u64) -> String {
    let number = usize::try_from(value)
        .map(|n| crate::format::count_in(n, crate::i18n::lang()))
        .unwrap_or_else(|_| value.to_string());
    format!("{number} sat")
}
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
    saved: Option<files::Receipt>,
    // View state only. Never carry spend selections or unmasked address data
    // into another view to restore its reading position.
    offsets: std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<&'static str, f32>>>,
    #[cfg(feature = "pro")]
    draft: Option<draft::Form>,
    /// The key workspace, while it is open over the Details tab.
    roster: Option<roster::History>,
    local: local::State,
    policy: roster::Policy,
    #[cfg(feature = "pro")]
    reminder_policy: Option<String>,
    taproot: bool,
    watch_script: Option<String>,
    proofs: proofs::State,
    #[cfg(feature = "pro")]
    queue: draft::queue::State,
    /// Coins picked for a payment, by outpoint.
    selected: std::collections::BTreeMap<String, u64>,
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
    focused_coin: Option<String>,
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

#[cfg(feature = "pro")]
pub(super) fn draft_open(a: &App) -> bool {
    a.wallets.detail.draft.is_some()
}

pub fn editing_or_reviewing(a: &App) -> bool {
    let d = &a.wallets.detail;
    #[cfg(feature = "pro")]
    if d.draft.is_some() || d.queue.busy() {
        return true;
    }
    d.edit.is_some()
        || d.delete.is_some()
        || d.rollback.is_some()
        || d.reveal.is_some()
        || d.output.is_some()
        || d.addresses.export.is_some()
        || addresses::exposure::modal(&d.addresses)
        || !d.selected.is_empty()
        || d.roster.is_some()
}

pub fn sync_running(app: &App) -> bool {
    sync_running_for(app, &app.wallets.detail.wallet)
}

/// The cached exchange card can belong to a page we already left.
pub(super) fn sync_running_for(app: &App, wallet: &str) -> bool {
    super::watch::running(app)
        || app.wallets.detail.syncing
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

#[cfg(feature = "pro")]
pub(crate) fn pro_busy(a: &App) -> bool {
    let d = &a.wallets.detail;
    d.draft.is_some() || d.queue.busy()
}

#[cfg(feature = "pro")]
pub(crate) fn mode_changed(a: &mut App) {
    let d = &mut a.wallets.detail;
    d.queue = Default::default();
    d.selected.clear();
    d.policy = Default::default();
    d.roster = None;
    d.proofs = Default::default();
    roster::request_policy(a);
}

// ---- Reads -----------------------------------------------------------------------------------

fn send_reads(app: &mut App, id: &str) {
    #[cfg(feature = "pro")]
    {
        draft::close(app);
        app.wallets.detail.queue = Default::default();
    }
    // A payment, picked coins and signature marks belong to the inventory they were read from.
    let d = &mut app.wallets.detail;
    d.saved = None;
    d.offsets = Default::default();
    d.selected.clear();
    d.policy = Default::default();
    d.roster = None;
    d.proofs = Default::default();
    roster::request_policy(app);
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

pub(super) fn select_tab(app: &mut App, tab: Tab) {
    // Send and Receive keep the tabs: pressing one leaves the unsigned payment.
    #[cfg(feature = "pro")]
    if navigable(app) {
        draft::close(app);
    }
    #[cfg(feature = "pro")]
    if app.wallets.detail.tab != tab {
        app.wallets.detail.queue.collapse();
    }
    addresses::clear(app);
    let d = &mut app.wallets.detail;
    d.hist_hover = None;
    d.roster = None;
    d.focused_coin = None;
    if tab != Tab::Coins {
        d.selected.clear();
    }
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

pub(crate) fn review_import(app: &mut App, id: &str, batch: Value) {
    let Some(c) = super::conn::find(app, id).filter(|c| !c.is_node() && c.id == id) else {
        return;
    };
    app.navigate(&format!("/connections/{id}"));
    if super::route_id(app).as_deref() != Some(id) {
        return;
    }
    if app.wallets.detail.wallet != id {
        load(app, &c)
    }
    actions::open_rollback(app, batch);
}

/// A palette result changes the view only. It never picks coins for a payment.
pub(crate) fn search_hit(app: &mut App, id: &str, index: Option<u32>, point: Option<String>) {
    if app.locked
        || app.prefs.hide_sensitive()
        || super::focused(app)
        || id.contains(['/', '?', '#'])
    {
        return;
    }
    let Some(c) = super::conn::find(app, id).filter(overview::active) else {
        return;
    };
    app.navigate(&format!("/connections/{id}"));
    if super::route_id(app).as_deref() != Some(id) {
        return;
    }
    if app.wallets.detail.wallet != id || app.wallets.detail.generation != app.book_generation {
        load(app, &c);
    }
    if point.is_none() && index.is_some() && addresses::available(app, &c) {
        select_tab(app, Tab::Overview);
        addresses::open_at(app, index);
    } else {
        select_tab(app, Tab::Coins);
        app.wallets.detail.focused_coin = point;
        pages::seek_coin(app);
    }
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

/// Receive and unsigned edits share the ordinary wallet navigation.
pub(crate) fn navigable(a: &App) -> bool {
    #[cfg(feature = "pro")]
    {
        draft::editing(a) || draft::receive_active(a)
    }
    #[cfg(not(feature = "pro"))]
    {
        let _ = a;
        false
    }
}

/// Send and Receive keep the wallet's views; a review or a signing step does not.
#[cfg(feature = "pro")]
fn task_views(a: &App, cx: &Cx<App>, tk: &Tk, c: &Conn) -> Option<El> {
    navigable(a).then(|| {
        let width = rune::memo::layout_size("wd-strip").map_or(f32::INFINITY, |[w, _]| w);
        col()
            .w_full()
            .gap(tk.section_gap())
            .child(hero::identity(a, cx, tk, c, width, None))
            .child(views(a, tk, c, width, None))
    })
}

/// The wallet's name inside a review or a signing step, unless the title bar shows it. Send and
/// Receive have the page's header.
#[cfg(feature = "pro")]
fn task_wallet(a: &App, tk: &Tk, c: &Conn) -> Option<El> {
    (!navigable(a) && !super::named_in_title(a, c)).then(|| {
        text(c.label.clone())
            .font(tk.tsm(600.))
            .color(tk.fg)
            .wrap_anywhere()
            .w_full()
    })
}

/// The connection the current route shows, when it is a wallet (not a node).
fn current(app: &App) -> Option<Conn> {
    let id = super::route_id(app)?;
    super::conn::find(app, &id).filter(|c| !c.is_node())
}

#[cfg(feature = "pro")]
pub(super) fn focus_proposal(a: &mut App, wallet: &str, revision: &str) -> bool {
    if super::route_id(a).as_deref() != Some(wallet) || a.wallets.detail.draft.is_some() {
        return true;
    }
    let d = &a.wallets.detail;
    if d.wallet != wallet
        || d.generation != a.book_generation
        || matches!(d.policy, roster::Policy::Idle | roster::Policy::Pending(_))
    {
        return false;
    }
    select_tab(a, Tab::Transactions);
    draft::queue::focus(a, revision);
    true
}

/// Reads the rows' signature marks again after a payment of this wallet was checked.
pub(crate) fn refresh_proofs(a: &mut App, wallet: &Value) {
    if *wallet == a.wallets.detail.wallet {
        a.wallets.detail.proofs = Default::default();
    }
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if !roster::visible(app) {
        app.wallets.detail.saved = None;
        app.wallets.detail.address_index = None;
    }
    #[cfg(feature = "pro")]
    if app.wallets.detail.draft.is_some()
        && super::route_id(app).as_deref() != Some(&app.wallets.detail.wallet)
    {
        draft::close(app);
        return true;
    }
    if roster::poll(app, tx) {
        return true;
    }
    let mut changed = descriptor::poll(app, tx);
    let Some(c) = current(app) else {
        return changed;
    };
    actions::take_pending_copy(app, tx);
    #[cfg(feature = "pro")]
    {
        changed |= app.prefs.experimental_pro && draft::poll(app, tx);
    }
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
    changed |= roster::request_policy(app);
    changed |= proofs::poll(app, &c);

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
        "wallets.detail.policy" => roster::policy_reply(app, r),
        descriptor::TAG => descriptor::reply(app, r),
        proofs::TAG => proofs::reply(app, r),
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
        "wallets.detail.page" => {
            pages::reply(app, r);
            pages::seek_coin(app);
        }
        "wallets.detail.txs" => {
            d.proofs = Default::default();
            txs::on_first(app, r)
        }
        "wallets.detail.txs_more" => txs::on_more(app, r),
        #[cfg(feature = "pro")]
        draft::TAG | draft::RATE_TAG | draft::POOL_TAG if app.prefs.experimental_pro => {
            draft::on_reply(app, r)
        }
        roster::TAG => roster::on_reply(app, r),
        addresses::TAG => addresses::reply(app, r),
        signers::TAG => signers::reply(app, r),
        keys::TAG => keys::reply(app, r),
        addresses::exposure::TAG => addresses::exposure::reply(app, r),
        addresses::export::TAG => addresses::export::reply(app, r),
        "wallets.detail.dash" => d.dash = read_of(r, Value::clone),
        "wallets.detail.archive" => archive::on_reply(app, r),
        history::TAG => history::reply(app, r),
        "wallets.detail.utxos" => {
            d.selected.clear();
            d.pages.reset_coins();
            d.utxos = read_of(r, Value::clone);
            #[cfg(feature = "pro")]
            d.queue.can_send.take();
            pages::seek_coin(app);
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
        #[cfg(feature = "pro")]
        if d.draft.as_ref().is_some_and(draft::has_panel) {
            draft::back(app);
            return true;
        }
        #[cfg(feature = "pro")]
        if d.draft.take().is_some() {
            return true;
        }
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
        } else if d.output.is_some() {
            d.output = None;
        } else if d.reveal.is_some() {
            d.reveal = None;
        } else {
            if d.roster.take().is_some() {
                return true;
            }
            #[cfg(feature = "pro")]
            if d.queue.collapse() {
                return true;
            }
            return false;
        }
        return true;
    }
    false
}

fn position_key(a: &App) -> &'static str {
    if roster::inline(a) {
        "signers"
    } else {
        a.wallets.detail.tab.key()
    }
}

pub(crate) fn track_position(a: &App, main: El) -> El {
    if !roster::visible(a) || a.wallets.detail.wallet.is_empty() || roster::editing(a) {
        return main;
    }
    let offsets = a.wallets.detail.offsets.clone();
    let key = position_key(a);
    main.on_scroll_offset(move |pos| {
        offsets.borrow_mut().insert(key, pos.offset[1]);
    })
}

fn restore_position(a: &App, tx: &mut Tx) {
    if !navigable(a) {
        let y = a
            .wallets
            .detail
            .offsets
            .borrow()
            .get(position_key(a))
            .copied()
            .unwrap_or_default();
        tx.scroll_to_instant("app-main", 0., y);
    }
}

/// Headless: block until the page's reads answered.
pub fn prime(app: &mut App, c: &Conn) {
    load(app, c);
    super::list::poll_groups(app);
    super::sources::poll(app, c);
    super::common::settle(app);
    if crate::app::flag(rune::extra_args(), "--tab").as_deref() == Some("details") {
        select_tab(app, Tab::Details);
        if signers::poll(app) {
            super::common::settle(app);
        }
    }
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
    let tab = app.wallets.detail.tab.for_connection(c);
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
    let notes = notices::all(app, tk, c, retired, width);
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
    let keys_open = roster::inline(app);
    if workspace {
        let shortcut = (!details && (status.is_some() || !notes.cards.is_empty())).then(|| {
            // What the coverage row on Details says, on hover.
            let coverage = super::sources::coverage_warning(app, c).map(|(text, _)| text);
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
            .help(coverage.unwrap_or(label))
            .on_press(show_checks)
        });
        page = page.child(views(app, tk, c, width, shortcut));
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
    if !workspace || (details && !keys_open) {
        page = page.children(notes.cards);
    }
    if !overview::active(c) {
        page = page.child(txs::tabs(app, tk, c, width));
    }
    #[cfg(feature = "pro")]
    if tab == Tab::Addresses {
        page = page.children(files::card(app, tk, &[files::Kind::SignedAddresses]));
    }
    page = match tab {
        // The open key workspace takes the place of the Details tab.
        _ if keys_open => page.children(roster::panel(app, tk, layer)),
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
    #[cfg(feature = "pro")]
    if app.prefs.experimental_pro {
        draft::mount(app, tk, layer);
    }
    archive::mount(app, tk, layer, c);
    keys::mount(app, tk, layer, c);
    super::sources::mount(app, tk, layer);
    super::checks::mount(app, tk, layer);
    page
}

/// The tabs with what stands beside them: Receive and Send in Pro, and the way to Details while
/// something there needs a look.
fn views(app: &App, tk: &Tk, c: &Conn, width: f32, shortcut: Option<El>) -> El {
    #[cfg(feature = "pro")]
    let payments = overview::payment_actions(app, tk, c);
    #[cfg(not(feature = "pro"))]
    let payments: Option<El> = None;
    if width >= tk.r(58.) {
        // The tabs split onto a second line before they run into the buttons.
        let room = if payments.is_some() {
            width - tk.r(15.)
        } else {
            width
        };
        row()
            .key("wd-strip")
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(txs::tabs(app, tk, c, room).w(0.).grow(1.))
            .children(shortcut)
            .children(payments)
    } else {
        col()
            .key("wd-strip")
            .w_full()
            .items_start()
            .gap(tk.r(0.35))
            .child(txs::tabs(app, tk, c, width))
            .children(payments)
            .children(shortcut)
    }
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
    select_tab(a, Tab::Details);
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

/// Long values need a real wallet page. Acceleration also needs its wallet ID
/// to restore the replacement or child payment from the synthetic review.
#[cfg(test)]
pub fn scene_wallet(scene: &str) -> Option<&'static str> {
    (scene.starts_with("wallets-detail-long")
        || scene.starts_with("wallets-detail-signers")
        || scene.starts_with("wallets-detail-sources")
        || matches!(
            scene,
            "wallets-detail-spending-exposure" | "wallets-local-checks" | "wallets-local-metadata"
        )
        || matches!(
            scene,
            "wallets-pro-addresses"
                | "wallets-pro-change"
                | "wallets-pro-address-export"
                | "wallets-pro-rbf"
                | "wallets-pro-rbf-sign"
                | "wallets-pro-cpfp"
                | "wallets-pro-spend"
        ))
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

pub(super) fn scene_policy(a: &mut App) {
    a.prefs.experimental_pro = cfg!(feature = "pro");
    scene_policy_for(a, SPENDING, "Treasury");
}

pub(super) fn scene_account_activity(a: &mut App, rows: Vec<Value>) {
    let d = &mut a.wallets.detail;
    d.pages.reset_transactions(&rows, None);
    d.txs = Read::Ready(rows);
    d.tx_cursor = None;
    d.dash = Read::Ready(json!({"summary":{}}));
    d.history = history::History::scene(json!({"rows":[
            {"asset":"BTC","period_start":"2026-10-01","quantity":0.03379734},
            {"asset":"BTC","period_start":"2026-11-01","quantity":0.03140809},
            {"asset":"BTC","period_start":"2026-12-01","quantity":0.03753389}]}));
}

fn scene_policy_for(a: &mut App, label: &str, shown: &str) {
    with_tab(a, label, Tab::Overview);
    super::common::settle(a);
    let id = a.wallets.detail.wallet.clone();
    if let Some(c) = a
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data["connections"].as_array_mut())
        .and_then(|v| v.iter_mut().find(|c| c["id"] == id))
    {
        c["kind"] = json!("descriptor");
        c["label"] = json!(shown);
        c["chain"] = json!("bitcoin");
        c["status"] = json!("synced");
        c["backendKind"] = json!("electrum");
        c["coverage"] = Value::Null;
        c["lastSyncAt"] = json!("2026-12-11T18:04:00Z");
    }
    a.wallets.sources.wallet = id.clone();
    a.wallets.sources.generation = a.book_generation;
    let d = &mut a.wallets.detail;
    if let Read::Ready(wallets) = &mut d.wallets
        && let Some(w) = wallets.iter_mut().find(|w| w["id"] == id)
    {
        w["kind"] = json!("descriptor");
        w["backend"] = json!({"kind":"electrum","name":"Treasury Electrum"});
        w["label"] = json!(shown);
    }
    a.wallets.sources.read = Read::Ready(
        json!({"sources":[{"wallet_id":id,"freshness_state":"current","source_mode":"live","covered_from":"2017-08-31","covered_through":"2026-12-12","live":{}}]}),
    );
    d.policy = roster::Policy::Ready {
        required: 2,
        total: 3,
    };
    if label != SPENDING {
        return;
    }
    d.utxos = Read::Ready(
        json!({"wallet":{"kind":"descriptor","backend":{"kind":"electrum"},"chain":"bitcoin","network":"regtest"},"support":{"supported":true},"freshness":{"status":"current","active_count":1},"summary":{"count":1},"totals":[{"asset":"BTC","amount_sat":3753389}],"utxos":[{"asset":"BTC","amount_sat":3753389,"confirmation_status":"confirmed","confirmations":120,"outpoint":format!("{}:0","3a".repeat(32))}]}),
    );
}
#[cfg(feature = "pro")]
fn scene_payment(a: &mut App, step: usize) {
    scene_policy(a);
    if let Some(rows) = a
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data["connections"].as_array_mut())
    {
        if let Some(c) = rows.iter_mut().find(|c| c["id"] == a.wallets.detail.wallet) {
            c["network"] = json!("signet");
        }
        rows.push(json!({"id":"scene-vault","label":"Vault","kind":"descriptor","chain":"bitcoin","network":"signet","status":"synced"}));
    }
    if let Read::Ready(wallets) = &mut a.wallets.detail.wallets
        && let Some(w) = wallets
            .iter_mut()
            .find(|w| w["id"] == a.wallets.detail.wallet)
    {
        w["network"] = json!("signet");
    }
    if let Read::Ready(inv) = &mut a.wallets.detail.utxos {
        inv["wallet"]["network"] = json!("signet");
        inv["summary"]["count"] = json!(2);
        inv["freshness"]["active_count"] = json!(2);
        inv["utxos"].as_array_mut().unwrap().push(json!({"asset":"BTC","amount_sat":3553389,"confirmation_status":"confirmed","confirmations":12,"outpoint":format!("{}:0","4b".repeat(32))}));
        inv["utxos"][0]["outpoint"] = json!(format!("{}:1", "bf3a87560d2c5871".repeat(4)));
        inv["utxos"][0]["amount_sat"] = json!(200000);
    }
    a.wallets.detail.queue.workspace = json!({"revision":0});
    draft::scene(a, step);
}
fn with_tab(a: &mut App, label: &str, tab: Tab) {
    open_by_label(a, label);
    a.wallets.detail.tab = tab;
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
    #[cfg(feature = "pro")]
    ("wallets-pro-addresses", |a| {
        scene_policy(a);
        addresses::scene(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-change", |a| {
        scene_policy(a);
        addresses::scene(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-address-export", |a| {
        scene_policy(a);
        addresses::scene(a);
        addresses::export::open(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-address-detail", |a| {
        scene_payment(a, 0);
        draft::scene_address(a, 0);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-message", |a| {
        scene_payment(a, 0);
        draft::scene_address(a, 1);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-address-coins", |a| {
        scene_payment(a, 0);
        draft::scene_address(a, 2);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-receive", |a| {
        scene_payment(a, 0);
        draft::scene_receive(a, false, false);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-receive-zoom", |a| {
        scene_payment(a, 0);
        draft::scene_zoom(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-verify", |a| {
        scene_payment(a, 0);
        draft::scene_receive(a, true, false);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-compared", |a| {
        scene_payment(a, 0);
        draft::scene_receive(a, true, true);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-flow", |a| {
        scene_payment(a, 6);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-sign-usb", |a| {
        scene_payment(a, 7);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-unsaved", |a| {
        scene_payment(a, 8);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-fiat", |a| scene_payment(a, 9)),
    #[cfg(feature = "pro")]
    ("wallets-pro-batch", |a| scene_payment(a, 10)),
    #[cfg(feature = "pro")]
    ("wallets-pro-import", |a| scene_payment(a, 11)),
    ("wallets-workspace", scene_policy),
    ("wallets-workspace-checks", |a| {
        scene_policy(a);
        proofs::scene(a);
    }),
    ("wallets-local-checks", |a| {
        scene_policy(a);
        local::scene(a, false);
    }),
    ("wallets-local-metadata", |a| {
        scene_policy(a);
        local::scene(a, true);
    }),
    ("wallets-workspace-signers", |a| {
        scene_policy(a);
        roster::scene_manage(a, false);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-signer-test", |a| {
        scene_policy(a);
        roster::health::scene(a);
    }),
    ("wallets-workspace-switch", |a| {
        scene_policy(a);
        super::tree::toggle(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-detail", |a| {
        scene_policy(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-queue", |a| {
        scene_payment(a, 2);
        let d = &mut a.wallets.detail;
        if let Some(mut item) = d.draft.take().and_then(draft::scene_review) {
            item["revision"] = json!("demo");
            item["others"] = json!([{"revision":"demo-two","signed_count":0,"required":2,"amount_sat":170000,"recipient_count":4}]);
            d.queue.set_saved(&item);
        }
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-conflict", |a| {
        scene_policy(a);
        a.wallets.detail.queue.set_saved(&json!({"revision":"synthetic","required":2,"signed_count":1,"amount_sat":125000,"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","proposal_txid":"ab".repeat(32),"conflict":true,"conflict_txids":["cd".repeat(32)]}));
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-chart", |a| {
        scene_policy(a);
        a.wallets.detail.range = Range::Y1;
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-light", |a| {
        scene_policy(a);
        a.prefs.theme = crate::app::ThemeMode::Light;
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-coins", |a| {
        scene_policy(a);
        let d = &mut a.wallets.detail;
        d.tab = Tab::Coins;
        if let Read::Ready(inv) = &mut d.utxos {
            let amounts = [1_500_000, 960_000, 790_000, 365_000, 138_389];
            inv["summary"]["count"] = json!(amounts.len());
            inv["freshness"]["active_count"] = json!(amounts.len());
            inv["utxos"] = Value::Array(
                amounts
                    .iter()
                    .enumerate()
                    .map(|(i, sats)| {
                        let txid =
                            format!("{:016x}", 0x7d538f7913a4b917u64.wrapping_mul(i as u64 + 1))
                                .repeat(4);
                        json!({"asset":"BTC","amount_sat":sats,"amount":format!("0.{sats:08}"),
                    "confirmation_status":"confirmed","confirmations":120 + i * 144,
                    "block_time":format!("2026-11-0{}T10:12:00Z", 5-i),
                    "branch_label":if i%2 == 0 {"receive"} else {"change"},"address_index":24-i,
                    "txid":txid,"outpoint":format!("{txid}:{}",i%2)})
                    })
                    .collect(),
            );
            let points = inv["utxos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["outpoint"].as_str().unwrap().to_string())
                .collect::<Vec<_>>();
            d.queue.workspace = json!({"revision":4,"coin":{(points[0].clone()):{"tag":"Treasury"},(points[1].clone()):{"tag":"Treasury"},(points[2].clone()):{"tag":"Reserve"}},"collection":{"Reserve":{"locked":true,"color":3},"Treasury":{"color":2}}});
            d.queue.held = json!({(points[3].clone()):"demo"});
            d.selected = draft::spendable(inv)
                .take(2)
                .map(|(op, value)| (op.to_owned(), value))
                .collect();
        }
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-manage", |a| {
        scene_policy(a);
        roster::scene_manage(a, false);
    }),
    ("wallets-config-device", |a| {
        scene_policy(a);
        roster::scene_device(a);
    }),
    ("wallets-pro-config", |a| {
        scene_policy(a);
        roster::scene_manage(a, true);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-recipient", |a| {
        scene_payment(a, 0);
        draft::scene_tools(a, "recipient");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-invoice", |a| {
        scene_payment(a, 0);
        draft::scene_tools(a, "invoice");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-open", |a| {
        scene_payment(a, 0);
        draft::scene_tools(a, "open");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-marks", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
        super::marks::open(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-inbox", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
        super::inbox::scene(a);
        a.shell.popup = Some(crate::shell::Popup::Notifications);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-live", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
        super::watch::scene(a);
        a.shell.popup = Some(crate::shell::Popup::RefreshMenu);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-auto", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
        super::watch::scene(a);
        crate::settings::open_section(a, "bitcoin");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-refresh", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
        a.shell.popup = Some(crate::shell::Popup::RefreshMenu);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-open", |a| {
        scene_payment(a, 0);
        draft::close(a);
        super::tree::scene(a);
        super::tree::expand_demo(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-tree-send", |a| {
        scene_payment(a, 0);
        super::tree::scene(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-compose", |a| {
        scene_payment(a, 0);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-compose-empty", |a| {
        scene_payment(a, 0);
        draft::scene_tools(a, "empty");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-compose-light", |a| {
        scene_payment(a, 0);
        a.prefs.theme = crate::app::ThemeMode::Light;
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-privacy-quote", |a| {
        a.prefs.experimental_pro = true;
        open_by_label(a, "Betriebsausgaben");
        if a.wallets.detail.wallet == "expenses" {
            draft::scene_privacy_quote(a);
        }
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-compose-pair", |a| {
        scene_payment(a, 1);
        draft::scene_pair(a, false);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-fees", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "fees");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-rbf", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "rbf");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-spend", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "spend");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-cpfp", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "cpfp");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-rbf-sign", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "rbf-sign");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-batch-review", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "batch-review");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-large-fee", |a| {
        scene_payment(a, 1);
        draft::scene_fees(a, "batch");
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-sign-pair", |a| {
        a.prefs.experimental_sharing = true;
        scene_payment(a, 1);
        draft::scene_pair(a, true);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-safety", |a| {
        scene_payment(a, 1);
        draft::scene_safety(a);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-review", |a| {
        scene_payment(a, 1);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-payment", |a| {
        scene_payment(a, 2);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-qr", |a| {
        scene_payment(a, 5);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-peer", |a| {
        scene_payment(a, 4);
        draft::scene_peer(a, true);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-invite", |a| {
        scene_payment(a, 4);
        draft::scene_peer(a, false);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-export", |a| {
        scene_payment(a, 4);
    }),
    #[cfg(feature = "pro")]
    ("wallets-pro-broadcast", |a| {
        scene_payment(a, 3);
    }),
    ("wallets-detail-spending", |a| open_by_label(a, SPENDING)),
    ("wallets-detail-spending-addresses", |a| {
        open_by_label(a, SPENDING);
        addresses::scene(a);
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
        a.wallets.detail.hist_hover = Some(5);
    }),
    ("wallets-detail-utxo-sorted", |a| {
        with_tab(a, SPENDING, Tab::Coins);
        a.wallets.detail.utxo_sort = Sort::SizeDesc;
    }),
    // SYNTHETIC coverage (`sources::scene_sample`): a file source behind with a statement gap,
    // a changed remembered file and a scan warning; then the statement dialog.
    ("wallets-detail-coverage", |a| {
        with_tab(a, SPENDING, Tab::Details);
        super::sources::scene_sample(a, false);
    }),
    ("wallets-detail-coverage-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        with_tab(a, SPENDING, Tab::Details);
        super::sources::scene_sample(a, false);
    }),
    ("wallets-detail-coverage-attest", |a| {
        with_tab(a, SPENDING, Tab::Details);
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
    // The rollback confirmation of an import whose file name has no space or hyphen to break
    // at: the whole name stays inside the dialog. Nothing is planned or deleted.
    ("wallets-detail-long-rollback", |a| {
        long_details(a);
        let mut batch = a.wallets.detail.imports.last().cloned().unwrap_or_default();
        batch["source_filename"] =
            "KrakenLedgerExport_FullYearStatement_Account0042_NotaryVaultVienna_2025.csv".into();
        batch["import_review"] = json!({"reason":"csv_bom", "rows":1});
        a.wallets.detail.rollback = Some(Rollback {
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

/// Drops revealed wallet material still waiting for the clipboard (lock, book switch).
pub fn forget_pending_copy() {
    actions::forget_pending_copy();
}

#[cfg(test)]
mod transient_tests {
    use super::*;

    #[test]
    fn another_wallet_never_gets_the_picked_coins_or_the_address_index() {
        let mut a = crate::app::tests::quiet_app();
        a.wallets.detail.selected.insert("coin:0".into(), 10000);
        a.wallets.detail.address_index = Some(42);
        let c = Conn {
            id: "next".into(),
            kind: "address".into(),
            ..Default::default()
        };
        load(&mut a, &c);
        select_tab(&mut a, Tab::Coins);
        assert_eq!(a.wallets.detail.tab, Tab::Coins);
        assert!(a.wallets.detail.selected.is_empty());
        assert_eq!(a.wallets.detail.address_index, None);
    }

    #[test]
    fn another_tab_drops_the_picked_coins_and_closes_the_key_workspace() {
        let mut a = crate::app::tests::quiet_app();
        a.wallets.detail.selected.insert("a:0".into(), 12);
        roster::scene_manage(&mut a, false);
        select_tab(&mut a, Tab::Coins);
        assert!(a.wallets.detail.roster.is_none());
        assert_eq!(a.wallets.detail.selected.len(), 1);
        select_tab(&mut a, Tab::Overview);
        assert!(a.wallets.detail.selected.is_empty());
        assert_eq!(a.wallets.detail.tab, Tab::Overview);
    }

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
