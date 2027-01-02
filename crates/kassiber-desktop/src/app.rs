//! App state shared by the shell and the screens: daemon plumbing, cached reads, preferences,
//! navigation and transient UI (toasts, busy flags).
//!
//! Requests are tagged with a `&'static str` naming who asked (`"app.overview"`, `"shell.books"`,
//! `"chart.resolve"` …). A reply is stored under its kind in `reads` and handed to every
//! module's `on_reply`; a module only acts on its own tags.
//!
//! The plumbing follows the Tauri shell's `daemon_invoke` and the web's daemon client:
//! - every kind passes the allowlist and the AI kill switch first (`crate::kinds`); a refusal,
//!   a failed spawn or a daemon that went away answers the request with an error reply, so no
//!   caller waits forever;
//! - `auth_required` is terminal: the database's own challenge locks the app (the lock screen asks
//!   for the passphrase and retries with `daemon.unlock` or `ui.projects.select`, as AppShell does),
//!   other challenges reach the caller as an error reply;
//! - a lock sends `daemon.lock`, drops every cached read and screen state, and holds back every
//!   request but the unlock's until the unlock; nothing of the book stays in memory behind it;
//! - `refresh_reads` runs a book refresh cycle (daemon/bookRefresh.ts): the book's revision before
//!   and after the re-reads, repeated when a write landed in between, and every re-read answer
//!   held back until the last one arrived, so all screens swap to the new state in one frame.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::daemon::{
    DaemonError, Incoming, Launch, Route as RecordRoute, Supervisor, Wake, route_record,
};
use crate::i18n::t;
use crate::kinds;
use crate::model::{Badges, Snapshot};

mod journals;
mod snapshot_work;
use snapshot_work::Prepared;

struct Delivery {
    reply: Reply,
    prepared: Option<Box<Prepared>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Currency {
    Btc,
    Fiat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    Normal,
    HideAmounts,
    HideAll,
}

#[derive(Clone, Debug)]
pub struct Prefs {
    pub theme: ThemeMode,
    pub currency: Currency,
    pub privacy: Privacy,
    pub hide_on_unlock: bool,
    pub nav_collapsed: bool,
    pub sidebar_width: u16,
    pub wallet_key_exposure: bool,
    /// The wallets with live updates switched on, on this computer ([`crate::wallets::live`]).
    pub live_updates: crate::wallets::live::Switches,
    pub core_connections: crate::core_status::Selections,
    pub developer_tools: bool,
    pub ai_features: bool,
    pub alpha_visible: bool,
    /// The web app's `--app-ui-scale` (0.8–1.2). The default is [`DEFAULT_SCALE`] (100 %), the
    /// owner's choice over the web's 0.9.
    pub scale: f32,
    pub right_panel_open: bool,
    /// The pictures chosen for wallets (`wallets::icon`).
    pub wallet_icons:
        std::sync::Arc<std::collections::BTreeMap<String, crate::wallets::icon::Choice>>,
    pub lang: crate::i18n::Lang,
    /// Only an explicit choice is saved. The effective language can also come from the OS or --lang.
    pub language_choice: Option<crate::i18n::Lang>,
}

/// The UI scale a fresh install starts at and ⌘0 returns to: 100 % (owner feedback; the web's
/// `--app-ui-scale: 0.9` default is overridden on purpose).
pub const DEFAULT_SCALE: f32 = 1.0;

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: ThemeMode::Dark,
            currency: Currency::Btc,
            privacy: Privacy::Normal,
            hide_on_unlock: false,
            nav_collapsed: false,
            sidebar_width: crate::shell::sidebar::DEFAULT_WIDTH,
            wallet_key_exposure: false,
            live_updates: Default::default(),
            core_connections: Default::default(),
            developer_tools: false,
            ai_features: true,
            alpha_visible: true,
            scale: DEFAULT_SCALE,
            right_panel_open: false,
            wallet_icons: Default::default(),
            lang: crate::i18n::Lang::En,
            language_choice: None,
        }
    }
}

impl Prefs {
    pub fn choose_language(&mut self, choice: Option<crate::i18n::Lang>) {
        self.language_choice = choice;
        self.lang = choice.unwrap_or_else(crate::i18n::Lang::system);
    }

    pub fn hide_sensitive(&self) -> bool {
        self.privacy != Privacy::Normal
    }
    pub fn hide_shares(&self) -> bool {
        self.privacy == Privacy::HideAll
    }
}

/// A route path such as `/overview` or `/transactions?tx=…`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route(pub String);

impl Route {
    pub fn path(&self) -> &str {
        self.0.split(['?', '#']).next().unwrap_or("/")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    Success,
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub id: u64,
    pub key: Option<&'static str>,
    pub title: String,
    pub body: Option<String>,
    pub tone: ToastTone,
    pub repeat: u32,
    /// App-clock time it disappears.
    pub until: f64,
    /// Up to three actions for a saved file, including its optional check QR.
    pub actions: Vec<crate::toastopen::ToastAction>,
    /// The pointer is over it: `toastopen::poll` holds it.
    pub hovered: bool,
    /// An icon (and its colour) other than the tone's ([`ToastOptions::glyph`]).
    pub glyph: Option<ToastGlyph>,
    /// [`ToastOptions::plain_body`].
    pub plain_body: bool,
}

impl Toast {
    /// The body as shown: under privacy mode a body may name amounts, files or labels, so it is
    /// withheld (as in the notification center's Recent list) unless it is fixed app text.
    pub fn shown_body(&self, prefs: &Prefs) -> Option<String> {
        let b = self.body.as_ref()?;
        Some(if prefs.hide_sensitive() && !self.plain_body {
            crate::i18n::t("chrome:notifications.withheld")
        } else {
            b.clone()
        })
    }
}

/// A toast's own icon and the theme colour it is drawn in.
pub type ToastGlyph = (&'static rune::Icon, fn(&crate::theme::Tk) -> rune::Color);

/// How many toasts the stack shows at once ([`App::toast_opts`] drops the oldest).
pub const MAX_TOASTS: usize = 4;
/// The reads behind the main figures and charts. A page fills in at once; a later answer to one
/// of these replaces what already stands there, and the figures move to it (`figures_moved`).
const FIGURES: &[&str] = &[
    "app.overview",
    "txs.dash",
    "wallets.node.result",
    "custody.page.pairs",
    "custody.page.suggest",
    "reports.report.cg",
    "reports.ledger.journals",
    "reports.ledger.exit.preview",
    "reports.books.be.snapshot",
    "reports.diag.egress.snapshot",
];

/// Seconds in which figures roll for two book refreshes at most (a sync, then its journals). When
/// more land, such as wallets syncing in turn, the new figures are simply there: digits that
/// never rest are hard to read.
const REFRESH_BURST: f64 = 10.0;

/// What a toast shows beyond its tone, title, body and actions ([`App::toast_opts`]).
#[derive(Clone, Copy, Default)]
pub struct ToastOptions {
    /// An icon (and its colour) other than the tone's.
    pub glyph: Option<ToastGlyph>,
    /// No timer: it stays until the user closes it or acts on it.
    pub sticky: bool,
    /// The body is fixed app text, never user data, so privacy mode shows it.
    pub plain_body: bool,
}

/// A caller's claim on the answer to one request ([`App::send_ticket`]).
///
/// The answer reaches the modules only while the caller still holds the ticket (or a clone).
#[derive(Clone, Debug)]
pub struct Ticket(Arc<()>);

impl Ticket {
    /// Whether the answer `on_reply` is handling now is this ticket's.
    pub fn answers(&self, app: &App) -> bool {
        app.delivering_ticket
            .as_ref()
            .is_some_and(|ticket| std::ptr::eq(ticket.as_ptr(), Arc::as_ptr(&self.0)))
    }
}

impl PartialEq for Ticket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A reply as the UI keeps it.
#[derive(Clone, Debug)]
pub struct Reply {
    pub kind: String,
    pub data: Value,
    pub error: Option<String>,
    /// The whole error object (`code`, `message`, `details`) when the request failed.
    pub error_detail: Value,
    pub elapsed: Duration,
}

/// A successful reply must be readable by kind while it is being dispatched. Share
/// the same allocation with the handlers, even for an entire book's activity history.
#[derive(Default)]
pub struct ReadCache {
    map: HashMap<String, (u64, Rc<Reply>)>,
    generation: u64,
}

impl ReadCache {
    /// Each kind has its own revision. Zero always means the reply is absent.
    pub fn revision(&self, kind: &str) -> u64 {
        self.map.get(kind).map_or(0, |(rev, _)| *rev)
    }

    pub fn get(&self, kind: &str) -> Option<&Reply> {
        self.map.get(kind).map(|(_, r)| r.as_ref())
    }

    pub fn insert(&mut self, kind: String, reply: Reply) {
        self.insert_rc(kind, Rc::new(reply));
    }

    pub(crate) fn insert_rc(&mut self, kind: String, reply: Rc<Reply>) {
        self.generation += 1;
        self.map.insert(kind, (self.generation, reply));
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    fn take_unique(&mut self) -> Vec<Reply> {
        std::mem::take(&mut self.map)
            .into_values()
            .filter_map(|(_, r)| Rc::try_unwrap(r).ok())
            .collect()
    }

    pub fn contains_key(&self, kind: &str) -> bool {
        self.map.contains_key(kind)
    }

    pub fn remove(&mut self, kind: &str) -> Option<Reply> {
        self.map.remove(kind).map(|(_, r)| Rc::unwrap_or_clone(r))
    }

    pub(crate) fn remove_unique(&mut self, kind: &str) -> Option<Reply> {
        self.map
            .remove(kind)
            .and_then(|(_, r)| Rc::try_unwrap(r).ok())
    }

    // Scene fixtures can edit the cached copy without changing an in-flight reply.
    pub fn get_mut(&mut self, kind: &str) -> Option<&mut Reply> {
        let (rev, reply) = self.map.get_mut(kind)?;
        self.generation += 1;
        *rev = self.generation;
        Some(Rc::make_mut(reply))
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Reply> {
        self.generation += 1;
        let generation = self.generation;
        self.map.values_mut().map(move |(rev, reply)| {
            *rev = generation;
            Rc::make_mut(reply)
        })
    }
}

/// Data loading state of one read.
#[derive(Clone, Debug, Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Busy {
    /// `ui.freshness.run` in flight (stream).
    pub syncing: bool,
    /// `ui.journals.process` in flight (stream).
    pub processing: bool,
    /// `ui.rates.latest` in flight.
    pub rate_refresh: bool,
    /// The latest progress event of a running job, for the sync card / progress line.
    pub progress: Option<String>,
}

/// A named state for `--scene` (headless snapshots and the parity harness): the name and what
/// sets the state up. Each area lists its own in a `SCENES` table.
pub type Scene = (&'static str, fn(&mut App));

/// A shared press handler (a click target that more than one element may call).
pub type Handler = std::rc::Rc<dyn Fn(&mut App)>;

pub struct App {
    /// How the daemon runs now (binary, data root); a copy of `daemon.launch`.
    pub launch: Launch,
    /// The `kassiber daemon` supervisor (`daemon.is_some()`: requests can be served at all).
    pub daemon: Supervisor,
    pub daemon_error: Option<String>,
    pub daemon_ready: Option<Value>,
    /// request_id → (tag, kind, sent at).
    pub pending: HashMap<String, (&'static str, String, Instant)>,
    /// Latest successful reply per kind (`ui.review.badges`, `ui.profiles.snapshot`, …).
    pub reads: ReadCache,
    pub overview: Load<Snapshot>,
    worker: snapshot_work::Worker,
    pub badges: Option<Badges>,
    pub prefs: Prefs,
    pub route: Route,
    pub back: Vec<Route>,
    pub forward: Vec<Route>,
    pub busy: Busy,
    journals: journals::Automatic,
    pub toasts: Vec<Toast>,
    pub next_toast: u64,
    /// An answer replaced main figures already on screen: the next frame moves to them. Rune
    /// lands what no press caused at once, which is right for a page filling in.
    pub figures_moved: bool,
    /// When (`clock`) the last two book refreshes landed ([`REFRESH_BURST`]).
    refreshed: [f64; 2],
    /// Which of [`FIGURES`] have answered for this book.
    figures_seen: std::collections::BTreeSet<&'static str>,
    /// App clock (seconds) as of the last poll.
    pub clock: f64,
    /// The dawn light behind the lock, the unlock, setup and the start page (`crate::art`).
    pub dawn: crate::art::State,
    /// The one-time GitHub star hint (`crate::star`).
    pub star: crate::star::State,
    /// Whether `cx.system_dark()` said dark at the last view (for ThemeMode::System).
    pub system_dark: bool,
    pub locked: bool,
    /// Request timings for the comparison write-up: (kind, elapsed).
    pub timings: VecDeque<(String, Duration)>,
    pub shell: Box<crate::shell::ShellUi>,
    pub ov: crate::overview::OverviewUi,
    pub chart: crate::chart::ChartUi,
    pub txs: crate::transactions::TxUi,
    pub detail: crate::txdetail::DetailUi,
    pub graph: crate::txdetail::graph::GraphUi,
    // The largest screens' state lives on the heap. Rune moves `App` by value several times
    // while opening the window (`into_parts`, the runtime, the window host), and every move
    // reserves room for a full copy on the main thread's stack. Unboxed, `App` was 128 KB and
    // that launch path needed more than 1 MB, which overflowed Windows' default main-thread
    // stack before the first frame (#1009). `app_stays_small` holds the budget.
    pub settings: Box<crate::settings::Ui>,
    pub wallets: Box<crate::wallets::Ui>,
    pub review: crate::review::Ui,
    pub reports: Box<crate::reports::Ui>,
    pub assistant: Box<crate::assistant::Ui>,
    pub custody: Box<crate::custody::Ui>,
    pub provenance: Box<crate::provenance::Ui>,
    /// Native shell features (`crate::native`): menu state, waiting links, update checks.
    pub native: crate::native::Ui,
    /// Touch ID and the OS credential store (`crate::secrets`).
    pub secrets: crate::secrets::Ui,
    /// Welcome and setup, and the identity that gates them (`crate::onboarding`). Boxed with
    /// the screens above.
    pub onboarding: Box<crate::onboarding::Ui>,
    /// Mouse Back/Forward buttons and the trackpad history swipe (`crate::nav`).
    pub nav: crate::nav::NavUi,
    /// The bundled demo book while it is open (`crate::demo`).
    pub demo: crate::demo::Demo,
    /// Preferences kept between launches (`crate::persist`).
    pub persist: crate::persist::Store,
    // ---- Request plumbing and the lock (this file) ----
    /// The lock screen's state (passphrase field, attempt, error, a project waiting to open).
    pub lock: Box<crate::shell::overlays::LockUi>,
    /// The open book is SQLCipher-encrypted (`status.database_encrypted`, or its challenge).
    pub encrypted: bool,
    /// The daemon asked for the passphrase again (`daemonAuthRequired`).
    pub daemon_auth_required: bool,
    /// Bumped by every lock, unlock and book switch (`daemonSession`): a challenge answering an
    /// older request no longer locks.
    pub session: u64,
    /// Bumped each time a book refresh cycle re-reads; screens that keep their own reads may
    /// watch it and re-read too (their answers are held with the cycle's).
    pub book_generation: u64,
    /// The running book refresh cycle.
    pub cycle: BookRefresh,
    /// What the last cycle changed, for 30 s (`lastChange`).
    pub last_change: Option<BookChange>,
    meta: HashMap<String, Meta>,
    #[cfg(test)]
    pub(crate) sent_args: HashMap<String, Value>,
    /// Every request registered, in order: (kind, args). Tests read what a screen sent.
    #[cfg(test)]
    pub(crate) sent: Vec<(String, Value)>,
    /// Requests whose answers are dropped (made before a lock, an unlock or a book switch):
    /// request_id → (kind, process generation).
    orphaned: HashMap<String, (String, u64)>,
    /// Terminal answers waiting for earlier same-tag answers, by request id.
    /// Independent tickets have no ordering dependency in either direction.
    parked: HashMap<String, (u64, Value)>,
    next_seq: u64,
    delivering_ticket: Option<Weak<()>>,
    tickets: HashMap<String, Weak<()>>,
    /// While true, error toasts are not shown: the answer is a refusal the app handles itself
    /// (a request refused behind the lock, a write refused because the open book changed).
    quiet_errors: bool,
    /// A data-root switch warming its replacement (`switch_root`).
    root_switch: Option<RootSwitch>,
    /// Answers the app gives itself (refusals, spawn failures), handled on the next pump.
    local: VecDeque<(u64, Incoming)>,
    ever_unlocked: bool,
    reload_after_respawn: bool,
    pumps: u64,
    lifecycle_seen: u64,
}

/// Bookkeeping beside `pending`.
#[derive(Clone, Debug, Default)]
struct Meta {
    proving: bool,
    pgen: u64,
    session: u64,
    streaming: bool,
    /// Sent during a cycle's re-read: its answer waits for the cycle.
    held: bool,
    /// Send order (per-tag delivery order).
    seq: u64,
    /// This ticket belongs to a separate form or wallet with its own handler.
    independent: bool,
    /// Only a live provider request keeps counters, never provider text.
    exchange: Option<Box<ExchangeProgress>>,
    /// A read's arguments, kept to read again when the daemon answers `stale_context`.
    reread: Option<Value>,
    /// `stale_context` re-reads so far.
    rereads: u8,
}

#[derive(Clone, Debug)]
struct ExchangeProgress {
    wallet: Option<String>,
    latest: Option<(usize, usize)>,
}

/// How often a read answered with `stale_context` is read again before its caller hears it.
const MAX_REREADS: u8 = 3;

/// What runs when a data-root switch has its outcome.
pub type SwitchDone = Box<dyn FnOnce(&mut App, Result<(), String>)>;

/// A data-root switch in progress: its continuation, and the requests made while the
/// replacement warms (they go to whichever daemon serves once it is decided).
struct RootSwitch {
    done: Option<SwitchDone>,
    deferred: Vec<(String, String, Value)>,
}

/// Tags whose callers keep their state across a lock and a book switch: their requests are not
/// orphaned, so they must always hear an answer.
fn kept_tag(tag: &str) -> bool {
    matches!(tag, "app.lock" | "app.unlock")
        || tag == crate::settings::EXTENSION_WRITE
        || tag.starts_with("settings.fx")
        || (tag.starts_with("reports.diag.")
            && !tag.starts_with("reports.diag.act.")
            && !tag.starts_with("reports.diag.chg."))
}

/// Every book-bound write carries the open book as `expected_scope` (docs/reference/daemon.md):
/// the daemon refuses it with `stale_context` instead of acting on another book. A caller that
/// bound its own scope keeps it; nothing is added while the open book is unknown, or when a
/// book-management request names another book (`ui.profiles.*` with a `profile_id`: the Books
/// page managing an inactive book, which the open book's scope would make the daemon refuse).
pub fn scope_args(kind: &str, args: Value, scope: &Value) -> Value {
    let Value::Object(mut map) = args else {
        return args;
    };
    if map.contains_key("expected_scope") || !kinds::is_book_mutation(kind) {
        return Value::Object(map);
    }
    // Book management (`ui.profiles.*`) addresses its book by `profile_id`; other kinds act on the
    // open book whatever they carry, so they stay bound.
    if kind.starts_with("ui.profiles.")
        && let Some(target) = map.get("profile_id").and_then(Value::as_str)
        && scope["profile_id"].as_str() != Some(target)
    {
        return Value::Object(map);
    }
    let id = |k: &str| scope[k].as_str().is_some_and(|s| !s.trim().is_empty());
    if id("workspace_id") && id("profile_id") {
        map.insert("expected_scope".into(), scope.clone());
    }
    Value::Object(map)
}

/// A book refresh cycle's step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// Reading the revision before the re-reads.
    StartRev,
    /// The re-reads are out.
    Refetch,
    /// Reading the revision after them.
    EndRev,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum RefreshMode {
    #[default]
    Normal,
    ReadOnly,
}

/// `bookRefresh.ts` state.
#[derive(Default)]
pub struct BookRefresh {
    pub phase: Phase,
    /// Mounted reads keep showing their committed data while true (at most `HOLD_LIMIT`).
    pub holding: bool,
    attempt: u8,
    start_rev: Option<String>,
    started: Option<Instant>,
    refetch_pump: u64,
    held: Vec<(&'static str, String, Delivery)>,
    /// A refresh asked for while this one runs: one follow-up cycle.
    queued: bool,
    /// Only a normal refresh can request journal maintenance for a batch.
    mode: RefreshMode,
    before: Option<BookView>,
}

/// `MAX_ATTEMPTS`, `HOLD_LIMIT_MS`, `CHANGE_SUMMARY_MS`.
pub const MAX_ATTEMPTS: u8 = 3;
pub const HOLD_LIMIT: Duration = Duration::from_secs(15);
pub const CHANGE_SUMMARY_SECS: f64 = 30.0;

/// What a refresh can compare: the overview's figures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BookView {
    pub transaction_count: Option<f64>,
    pub balance_sat: Option<i64>,
}

/// `BookChange`: what the last cycle changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BookChange {
    pub transaction_delta: i64,
    pub balance_delta_sat: Option<i64>,
    pub at: f64,
}

/// `describeChange`.
pub fn describe_change(before: BookView, after: BookView, at: f64) -> Option<BookChange> {
    let transaction_delta = match (before.transaction_count, after.transaction_count) {
        (Some(a), Some(b)) => (b - a) as i64,
        _ => 0,
    };
    let balance = match (before.balance_sat, after.balance_sat) {
        (Some(a), Some(b)) => Some(b - a),
        _ => None,
    };
    if transaction_delta == 0 && balance.unwrap_or(0) == 0 {
        return None;
    }
    Some(BookChange {
        transaction_delta,
        balance_delta_sat: balance.filter(|d| *d != 0),
        at,
    })
}

/// `parseDaemonFreshnessEvent` (lib/daemonFreshnessEvent.ts) plus the watch-inbox push: the
/// unsolicited events that start a book refresh cycle. Progress and idle-worker records do not.
pub fn is_book_refresh_event(env: &Value) -> bool {
    if env.get("event").and_then(Value::as_bool) != Some(true)
        || env.get("request_id").is_some()
        || !env["schema_version"].is_number()
    {
        return false;
    }
    match env["kind"].as_str() {
        Some("ui.chain_analysis.watches.changed") => true,
        Some("ui.freshness.background") => env["data"].is_object(),
        Some("ui.freshness.worker") => matches!(
            env["data"]["status"].as_str(),
            Some("error" | "unavailable")
        ),
        _ => false,
    }
}

/// Graph follow-ups fill transaction references. They can arrive after the
/// wallet-only reload has finished and carry no authority to rebuild journals.
fn graph_followup_event(env: &Value) -> bool {
    let data = &env["data"];
    match env["kind"].as_str() {
        Some("ui.freshness.background") => data["completed"].as_array().is_some_and(|jobs| {
            !jobs.is_empty()
                && jobs
                    .iter()
                    .all(|job| job["job_type"] == "wallet_graph_references")
        }),
        // The graph worker can fail before producing a completed job.
        Some("ui.freshness.worker") => matches!(
            data["code"].as_str(),
            Some("freshness_background_open_failed" | "freshness_background_error")
        ),
        _ => false,
    }
}

/// Only show local messages before unlock. Daemon hints can include private paths.
pub fn unlock_failure(r: &Reply) -> String {
    credential_failure(r, false)
}

/// The alternate sign-in action and the mode it selects. During an interrupted
/// rekey both the new and the former protection may still be needed.
pub(crate) fn next_factor(
    key: bool,
    recovery: bool,
    interrupted: bool,
) -> (&'static str, bool, bool) {
    if recovery && (!key || interrupted) {
        ("chrome:lock.usePassphrase", false, false)
    } else if recovery || (interrupted && !key) {
        ("settings:fido.useKey", true, false)
    } else {
        ("settings:fido.useRecovery", key, true)
    }
}

/// Only an explicit submit requests Windows Security. Recovery never
/// triggers hardware access and Windows never receives an in-app PIN.
pub(crate) fn add_key_factor(auth: &mut Value, recovery: bool, input: &str) {
    write_key_factor(auth, recovery, input, cfg!(windows));
}

fn write_key_factor(auth: &mut Value, recovery: bool, input: &str, windows: bool) {
    if recovery {
        auth["recovery_secret"] = json!(input);
    } else if windows {
        auth["windows_security"] = json!(true);
    } else {
        auth["pin_secret"] = json!(input);
    }
}

#[test]
fn windows_requests_the_system_prompt_only_for_the_hardware_method() {
    for (windows, recovery, expected) in [
        (true, false, json!({"windows_security":true})),
        (true, true, json!({"recovery_secret":"test"})),
        (false, true, json!({"recovery_secret":"test"})),
        (false, false, json!({"pin_secret":"test"})),
    ] {
        let mut auth = json!({});
        write_key_factor(&mut auth, recovery, "test", windows);
        assert_eq!(auth, expected);
    }
}

pub(crate) fn key_unavailable() -> &'static str {
    if cfg!(windows) {
        "settings:fido.windowsUnavailable"
    } else if cfg!(target_os = "macos") {
        "settings:fido.macUnavailable"
    } else {
        "settings:fido.unavailable"
    }
}

pub fn credential_failure(r: &Reply, with_factor: bool) -> String {
    t(match r.error_detail["code"].as_str() {
        Some("security_key_invalid" | "validation") if with_factor => "settings:fido.failed",
        Some("interaction_required") if with_factor => "settings:fido.connect",
        Some("unlock_failed") if with_factor && cfg!(windows) => "settings:fido.windowsFailed",
        Some("unlock_failed") if with_factor => "settings:fido.pinFailed",
        Some("secret_store_unavailable") if with_factor => key_unavailable(),
        Some("local_auth_denied") if with_factor => "settings:fido.denied",
        Some("local_auth_denied") => "chrome:lock.passphraseFailed",
        Some("auth_required" | "passphrase_required") => "chrome:lock.passphraseRequiredError",
        Some("local_auth_rate_limited") => "chrome:lock.retryLater",
        Some("project_in_use") => "chrome:lock.setInUse",
        Some("database_busy") => "chrome:lock.setBusy",
        Some("upgrade_restore_point_failed") => "chrome:lock.upgradeFailed",
        Some("missing_database" | "project_not_found" | "not_initialized") => {
            "chrome:lock.setMissing"
        }
        Some("project_owner_lock_unavailable") => "chrome:lock.setAccess",
        Some("invalid_project_database") => "chrome:lock.setInvalid",
        _ => "chrome:lock.unlockFailed",
    })
}

impl App {
    pub fn new() -> App {
        let args = rune::extra_args();
        // Nothing starts yet: the first request spawns the daemon, once the launch decided which
        // book it opens (Welcome reads nothing, and an imported book opens on its own root), so
        // the default state root gets no skeleton before Welcome.
        let daemon = Supervisor::new(Launch::from_args(args));
        let daemon_error = None;
        let mut app = App {
            launch: daemon.launch.clone(),
            daemon,
            daemon_error,
            daemon_ready: None,
            pending: HashMap::new(),
            reads: ReadCache::default(),
            overview: Load::Idle,
            worker: Default::default(),
            badges: None,
            prefs: Prefs::default(),
            route: Route("/overview".into()),
            back: vec![],
            forward: vec![],
            busy: Busy::default(),
            journals: Default::default(),
            toasts: vec![],
            next_toast: 0,
            figures_moved: false,
            refreshed: [f64::NEG_INFINITY; 2],
            figures_seen: Default::default(),
            clock: 0.0,
            dawn: Default::default(),
            star: Default::default(),
            system_dark: true,
            locked: false,
            timings: VecDeque::new(),
            shell: Default::default(),
            ov: Default::default(),
            chart: Default::default(),
            txs: Default::default(),
            detail: Default::default(),
            graph: Default::default(),
            settings: Default::default(),
            wallets: Default::default(),
            review: Default::default(),
            reports: Default::default(),
            assistant: Default::default(),
            custody: Default::default(),
            provenance: Default::default(),
            native: Default::default(),
            secrets: Default::default(),
            onboarding: Default::default(),
            nav: Default::default(),
            demo: Default::default(),
            persist: Default::default(),
            lock: Default::default(),
            encrypted: false,
            daemon_auth_required: false,
            session: 0,
            book_generation: 0,
            cycle: BookRefresh::default(),
            last_change: None,
            meta: HashMap::new(),
            #[cfg(test)]
            sent_args: HashMap::new(),
            #[cfg(test)]
            sent: Vec::new(),
            orphaned: HashMap::new(),
            parked: HashMap::new(),
            next_seq: 0,
            delivering_ticket: None,
            tickets: HashMap::new(),
            quiet_errors: false,
            root_switch: None,
            local: VecDeque::new(),
            ever_unlocked: false,
            reload_after_respawn: false,
            pumps: 0,
            lifecycle_seen: 0,
        };
        // What the last launch left (preferences, page); launch flags and scenes override it.
        crate::persist::restore(&mut app);
        if let Some(theme) = flag(args, "--theme") {
            app.prefs.theme = if theme == "light" {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
        }
        // Welcome (no identity yet) reads nothing from the book; an imported book opens first.
        if crate::onboarding::boot(&mut app) {
            app.load_shell_reads();
        }
        // Headless runs (snapshots, scripts) render on a virtual clock: wait for the first reads
        // so frame 0 already shows the book (or its lock screen).
        if rune::tooling::headless_run().is_some() {
            app.settle(Duration::from_secs(20));
        }
        app
    }

    /// Pumps until a warming root switch is decided and every request has its answer, or
    /// `limit` passes (headless runs and scenes only: the UI thread never waits on the daemon).
    pub fn settle(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        loop {
            self.pump();
            if (self.root_switch.is_none() && self.pending.is_empty()) || Instant::now() >= deadline
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A data-root switch is warming its replacement.
    pub fn switching(&self) -> bool {
        self.root_switch.is_some()
    }

    pub fn dark(&self) -> bool {
        match self.prefs.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => self.system_dark,
        }
    }

    pub fn tk(&self) -> crate::theme::Tk {
        let mut tk =
            crate::theme::Tk::new(self.dark(), crate::theme::effective_scale(self.prefs.scale))
                .accessible();
        tk.sidebar_width = f32::from(self.prefs.sidebar_width) * tk.rem / 16.;
        tk
    }

    pub fn set_waker(&mut self, wake: Wake) {
        self.worker.wake = Some(wake.clone());
        self.daemon.set_waker(wake);
    }

    /// Local reads the shell and the Overview make on mount. None of them touches the network.
    pub fn load_shell_reads(&mut self) {
        // Get the public project label before a book read can trigger a lock.
        self.send("ui.projects.list", Value::Null, "app.projects");
        self.overview = Load::Loading;
        self.send("ui.overview.snapshot", Value::Null, "app.overview");
        self.send("ui.review.badges", Value::Null, "app.badges");
        self.send("ui.profiles.snapshot", Value::Null, "app.profiles");
        self.send("ui.freshness.status", Value::Null, "app.freshness");
        self.send("ui.network.offline", Value::Null, "app.offline");
        self.send("ui.backends.settings.list", Value::Null, "app.backends");
        // Sources behind for the previous year (`sources.behind`; a local read).
        crate::wallets::behind::read_behind(self);
        // Which wallets report a balance the book does not hold (stored data only).
        crate::wallets::checks::read_book(self);
    }

    /// Re-reads everything the screen shows (after a mutation, a sync, a journal run or a
    /// background freshness event) as one book refresh cycle; a request while one runs merges
    /// into one follow-up cycle.
    pub fn refresh_reads(&mut self) {
        self.refresh_reads_with(RefreshMode::Normal);
    }

    /// Refresh the display without requesting journal work. A new read cycle
    /// invalidates a pending health check, so preserve independent maintenance
    /// by letting it recheck the final badges.
    pub(crate) fn refresh_reads_only(&mut self) {
        let mode = if self.journals_updating() {
            RefreshMode::Normal
        } else {
            RefreshMode::ReadOnly
        };
        self.refresh_reads_with(mode);
    }

    fn refresh_reads_with(&mut self, mode: RefreshMode) {
        if self.locked {
            return;
        }
        if self.cycle.phase != Phase::Idle {
            self.cycle.queued = true;
            if mode == RefreshMode::Normal {
                self.cycle.mode = mode;
            }
            return;
        }
        self.cycle = BookRefresh {
            phase: Phase::StartRev,
            mode,
            holding: true,
            attempt: 1,
            started: Some(Instant::now()),
            before: Some(self.book_view()),
            ..Default::default()
        };
        self.send("status", json!({"revision": true}), "app.revision");
    }

    /// The overview's transaction count and balance (`captureBookView`).
    pub fn book_view(&self) -> BookView {
        let s = self.snapshot();
        BookView {
            transaction_count: s
                .and_then(|s| s.status.as_ref())
                .and_then(|s| s.transaction_count),
            balance_sat: s
                .and_then(|s| s.balance_summary.as_ref())
                .map(|b| (b.total_btc * 1e8).round() as i64),
        }
    }

    /// A cycle's re-reads: the shell's, and the transaction list's (its answer lands with them).
    fn refetch_book_reads(&mut self) {
        self.cycle.phase = Phase::Refetch;
        self.cycle.refetch_pump = self.pumps;
        self.book_generation += 1;
        // Old replies can arrive in this same pump, before the next wallet poll.
        self.wallets.invalidate_page_reads();
        self.send("ui.overview.snapshot", Value::Null, "app.overview");
        self.send("ui.review.badges", Value::Null, "app.badges");
        self.send("ui.freshness.status", Value::Null, "app.freshness");
        self.send("ui.profiles.snapshot", Value::Null, "app.profiles");
        crate::wallets::behind::read_behind(self);
        crate::wallets::checks::read_book(self);
        // Transactions re-reads its list and dashboard on its next poll (held with these); rows
        // the refresh brings in are highlighted.
        self.txs.list_key.clear();
        self.txs.dash_key.clear();
        if !self.txs.rows.is_empty() {
            self.txs.highlight_until = -1.0;
        }
    }

    fn on_revision(&mut self, r: &Reply) {
        let rev = if r.error.is_none() {
            r.data["revision"].as_str().map(str::to_owned)
        } else {
            None
        };
        match self.cycle.phase {
            Phase::StartRev => {
                self.cycle.start_rev = rev;
                self.refetch_book_reads();
            }
            Phase::EndRev => {
                let moved = matches!((&self.cycle.start_rev, &rev), (Some(a), Some(b)) if a != b);
                if moved && self.cycle.attempt < MAX_ATTEMPTS {
                    // A write landed during the re-reads: read again.
                    self.cycle.attempt += 1;
                    self.cycle.start_rev = rev;
                    self.refetch_book_reads();
                } else {
                    self.release_cycle();
                }
            }
            _ => {}
        }
    }

    /// Every pump: the cycle's next step, and the hold limit.
    fn cycle_step(&mut self) -> bool {
        if self.cycle.phase == Phase::Idle {
            return false;
        }
        if self.cycle.holding && self.cycle.started.is_some_and(|s| s.elapsed() > HOLD_LIMIT) {
            // Never hold the screens longer than the limit, even if reads hang.
            self.cycle.holding = false;
            self.deliver_held();
            return true;
        }
        if self.cycle.phase == Phase::Refetch
            && self.pumps > self.cycle.refetch_pump
            && !self.meta.values().any(|m| m.held)
        {
            self.cycle.phase = Phase::EndRev;
            self.send("status", json!({"revision": true}), "app.revision");
        }
        false
    }

    /// Something the screen waits for is in flight (the route progress line): a request other
    /// than an assistant answer or a planned sale's next figure (it shows its own wait),
    /// or a book refresh's replies held until they swap in together.
    /// Read from the requests themselves, so no path can leave it on (or off) by miscounting.
    pub fn foreground_busy(&self) -> bool {
        !self.cycle.held.is_empty()
            || self
                .pending
                .values()
                .any(|(tag, kind, _)| kind != "ai.chat" && !self.reports.plan.follows_up(tag))
    }

    fn deliver_held(&mut self) {
        for (tag, id, reply) in std::mem::take(&mut self.cycle.held) {
            self.deliver_ready(tag, &id, reply);
        }
    }

    /// Releases the hold: every screen swaps at once, then the change summary.
    fn release_cycle(&mut self) {
        let before = self.cycle.before.take();
        let moved = self.figures_moved;
        self.deliver_held();
        let [second_last, last] = self.refreshed;
        self.refreshed = [last, self.clock];
        if self.clock - second_last < REFRESH_BURST {
            self.figures_moved = moved;
        }
        let cycle = std::mem::take(&mut self.cycle);
        // The list already re-read with the cycle; its count watcher must not load it again.
        if let Some(c) = self.book_view().transaction_count {
            self.txs.seen_tx_count = Some(c);
        }
        if let Some(b) = before
            && let Some(change) = describe_change(b, self.book_view(), self.clock)
        {
            self.last_change = Some(change);
        }
        if cycle.queued {
            self.refresh_reads_with(cycle.mode);
        } else {
            self.after_journal_inputs(cycle.mode == RefreshMode::Normal);
        }
    }

    /// Sends a request; its reply reaches every module's `on_reply` under `tag`. Always Some:
    /// a request the app cannot make (not allowed, AI off, no daemon, refused behind the lock)
    /// gets an error reply, so no caller waits forever. Book-bound writes carry the open book
    /// ([`scope_args`]).
    pub fn send(&mut self, kind: &str, args: Value, tag: &'static str) -> Option<String> {
        let id = self.daemon.alloc_id();
        let args = scope_args(kind, args, &self.expected_scope());
        if let Err(e) = kinds::check(kind, self.prefs.ai_features)
            .and_then(|()| self.demo.check_request(self.session, kind, &args))
        {
            self.register(&id, kind, tag, &args);
            self.local.push_back((
                0,
                Incoming::Record {
                    request_id: id.clone(),
                    envelope: e.envelope(&id),
                },
            ));
            return Some(id);
        }
        if self.locked && !kinds::ALLOWED_WHILE_LOCKED.contains(&kind) {
            // Nothing reads the book behind the lock; the unlock starts every screen over. The
            // caller still hears a refusal (shown nowhere: see `quiet_errors`).
            self.register(&id, kind, tag, &args);
            let e = DaemonError::new(LOCKED_CODE, "Kassiber is locked.").retryable();
            self.local.push_back((
                0,
                Incoming::Record {
                    request_id: id.clone(),
                    envelope: e.envelope(&id),
                },
            ));
            return Some(id);
        }
        self.register(&id, kind, tag, &args);
        match &mut self.root_switch {
            // The daemon that answers is decided when the switch is: wait for it.
            Some(sw) => sw.deferred.push((id.clone(), kind.to_owned(), args)),
            None => self.write(&id, kind, &args),
        }
        Some(id)
    }

    /// [`send`](Self::send), keeping the answer for as long as the returned ticket lives.
    pub fn send_ticket(&mut self, kind: &str, args: Value, tag: &'static str) -> Ticket {
        self.send_ticket_id(kind, args, tag).1
    }

    /// [`send_ticket`](Self::send_ticket), also naming the request: for a caller that cancels it
    /// or matches its progress records by id. Its answer still reaches only the ticket's holder.
    pub fn send_ticket_id(
        &mut self,
        kind: &str,
        args: Value,
        tag: &'static str,
    ) -> (String, Ticket) {
        let id = self
            .send(kind, args, tag)
            .expect("send answers every request");
        let ticket = Ticket(Arc::new(()));
        self.tickets.insert(id.clone(), Arc::downgrade(&ticket.0));
        (id, ticket)
    }

    /// For separate forms or wallets that share a tag but match replies solely by
    /// [`Ticket::answers`]. They may finish in any order. Session, refresh and
    /// ticket lifetime checks still apply.
    pub(crate) fn send_independent(
        &mut self,
        kind: &str,
        args: Value,
        tag: &'static str,
    ) -> (String, Ticket) {
        let (id, ticket) = self.send_ticket_id(kind, args, tag);
        self.meta
            .get_mut(&id)
            .expect("registered request")
            .independent = true;
        (id, ticket)
    }

    /// Whether the answer `on_reply` is handling now was sent with a ticket ([`Ticket::answers`]
    /// tells whose). An answer without one names no caller.
    pub fn delivering_ticketed(&self) -> bool {
        self.delivering_ticket.is_some()
    }

    pub(crate) fn exchange_progress(&self, id: &str) -> Option<(usize, usize)> {
        let meta = self.meta.get(id)?;
        (meta.session == self.session)
            .then_some(meta.exchange.as_ref()?.latest)
            .flatten()
    }

    pub(crate) fn wallet_progress(&self, wallet: &str) -> Option<(usize, usize)> {
        self.meta.values().find_map(|m| {
            let progress = m.exchange.as_ref()?;
            (m.session == self.session && progress.wallet.as_deref() == Some(wallet))
                .then_some(progress.latest)
                .flatten()
        })
    }

    /// Start a fresh process with a local request. Reassert the lock before any book read.
    /// No arguments from failed requests are retained or replayed.
    pub fn retry_service(&mut self) {
        if self.daemon_error.is_none()
            || self.switching()
            || !self.daemon.is_some()
            || self.daemon.running()
            || self
                .pending
                .values()
                .any(|(tag, _, _)| *tag == "app.reconnect")
        {
            return;
        }
        self.reload_after_respawn = true;
        let kind = if self.locked { "daemon.lock" } else { "status" };
        self.send(kind, Value::Null, "app.reconnect");
    }

    /// Hands a registered request to the daemon.
    fn write(&mut self, id: &str, kind: &str, args: &Value) {
        match self.daemon.request(id, kind, args) {
            Ok(pgen) => {
                if let Some(m) = self.meta.get_mut(id) {
                    m.pgen = pgen;
                }
            }
            Err(e) => {
                self.daemon_error = Some(e.message.clone());
                // Only this request failed to dispatch. Other pending requests may
                // receive the same pipe error on exit after reaching the daemon.
                let mut envelope = e.envelope(id);
                envelope["error"]["dispatch_failed"] = json!(true);
                self.local.push_back((
                    0,
                    Incoming::Record {
                        request_id: id.to_owned(),
                        envelope,
                    },
                ));
            }
        }
    }

    pub(crate) fn proving_export(&self) -> Option<Instant> {
        self.pending
            .iter()
            .filter(|(id, _)| self.meta.get(*id).is_some_and(|m| m.proving))
            .map(|(_, (_, _, started))| *started)
            .min()
    }

    fn register(&mut self, id: &str, kind: &str, tag: &'static str, args: &Value) {
        let held = self.cycle.phase == Phase::Refetch
            && self.cycle.holding
            && kinds::is_read(kind)
            && !kinds::is_streaming(kind)
            && tag != "app.revision";
        self.next_seq += 1;
        let reread = (kinds::is_read(kind) && !kinds::is_streaming(kind)).then(|| args.clone());
        self.pending
            .insert(id.to_owned(), (tag, kind.to_owned(), Instant::now()));
        #[cfg(test)]
        self.sent_args.insert(id.to_owned(), args.clone());
        #[cfg(test)]
        self.sent.push((kind.to_owned(), args.clone()));
        self.meta.insert(
            id.to_owned(),
            Meta {
                proving: kinds::is_export(kind) && args["proof"] == true,
                pgen: 0,
                session: self.session,
                streaming: kinds::is_streaming(kind),
                held,
                seq: self.next_seq,
                independent: false,
                exchange: kinds::exchange_stream(kind).then(|| {
                    Box::new(ExchangeProgress {
                        wallet: args["wallet"].as_str().map(str::to_owned),
                        latest: None,
                    })
                }),
                reread,
                rereads: 0,
            },
        );
    }

    /// Drains daemon output; true when anything changed. Each record is handled on its own: a
    /// panic in one screen's handler leaves the rest of the batch queued for the next pump (the
    /// panic itself still reaches crash recovery), so every request keeps getting its answer.
    pub fn pump(&mut self) -> bool {
        self.pumps += 1;
        let mut msgs: VecDeque<(u64, Incoming)> = std::mem::take(&mut self.local);
        msgs.extend(self.daemon.drain());
        let mut changed = !msgs.is_empty();
        // Keep the worker completion under the same recovery boundary as daemon
        // messages. Each record leaves the queue just before it is handled.
        if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            changed |= self.poll_overview();
            while let Some((pgen, m)) = msgs.pop_front() {
                self.handle(pgen, m);
            }
        })) {
            self.delivering_ticket = None;
            self.quiet_errors = false;
            // Ahead of anything queued since: the order the records came in is kept.
            for item in msgs.into_iter().rev() {
                self.local.push_front(item);
            }
            std::panic::resume_unwind(panic);
        }
        changed |= self.step_switch();
        if !self.parked.is_empty() {
            self.sweep_parked();
        }
        changed |= self.cycle_step();
        changed |= self.fold_lifecycle();
        if self
            .last_change
            .is_some_and(|c| self.clock - c.at > CHANGE_SUMMARY_SECS)
        {
            self.last_change = None;
            changed = true;
        }
        changed
    }

    fn handle(&mut self, pgen: u64, m: Incoming) {
        match m {
            Incoming::Ready(env) => {
                self.daemon_ready = Some(env["data"].clone());
                if self.onboarding.import_selection.is_some() && !self.onboarding.importing {
                    self.onboarding.import_key = env["data"]["security_key"] == true;
                }
                if self.locked && self.lock.pending_project.is_none() {
                    self.lock.set_protection(&env["data"]);
                }
                self.daemon_error = None;
                // A respawn after a crash: what failed with the old process reads again (the
                // web's queries retry a retryable daemon error).
                if std::mem::take(&mut self.reload_after_respawn)
                    && !self.locked
                    && self.onboarding.identity.is_some()
                {
                    self.refresh_reads_only();
                }
            }
            Incoming::Exited(err) => {
                self.daemon_error = Some(err.message.clone());
                self.reload_after_respawn = true;
                self.fail_gen(pgen, &err);
            }
            Incoming::Event(env) => {
                if is_book_refresh_event(&env) {
                    if graph_followup_event(&env) {
                        self.refresh_reads_only();
                    } else {
                        self.refresh_reads();
                    }
                }
                crate::shell::on_event(self, &env);
                crate::wallets::live::on_event(self, &env);
            }
            Incoming::Record {
                request_id,
                envelope,
            } => self.on_record(pgen, request_id, envelope),
        }
    }

    /// Every request a process had pending fails with `err`; the jobs it ran stop showing. An
    /// answer it already gave (parked behind an earlier same-tag request) stands.
    fn fail_gen(&mut self, pgen: u64, err: &DaemonError) {
        let mut ids: Vec<(u64, String)> = self
            .meta
            .iter()
            .filter(|(id, m)| {
                m.pgen == pgen
                    && pgen != 0
                    && !self.parked.contains_key(*id)
                    && !self.worker.waiting(id)
            })
            .map(|(id, m)| (m.seq, id.clone()))
            .collect();
        ids.sort();
        let ids: Vec<String> = ids.into_iter().map(|(_, id)| id).collect();
        for id in ids {
            let env = err.envelope(&id);
            self.on_record(0, id, env);
        }
        self.orphaned.retain(|_, (_, g)| *g != pgen);
        self.busy.syncing = false;
        self.busy.processing = false;
        self.busy.rate_refresh = false;
        self.busy.progress = None;
    }

    fn on_record(&mut self, pgen: u64, request_id: String, envelope: Value) {
        if !self.worker.waiting(&request_id) {
            self.route_answer(pgen, request_id, envelope, None);
        }
    }

    fn route_answer(
        &mut self,
        pgen: u64,
        request_id: String,
        mut envelope: Value,
        prepared: Option<(Box<Prepared>, Duration)>,
    ) {
        let from_daemon = pgen != 0;
        let rec_kind = envelope
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if let Some((kind, _)) = self.orphaned.get(&request_id) {
            if route_record(kind, kinds::is_streaming(kind), &rec_kind) == RecordRoute::Terminal {
                self.orphaned.remove(&request_id);
            }
            return;
        }
        // A late record for a request nobody waits for any more is dropped, as Tauri does.
        let Some((tag, kind, sent)) = self.pending.get(&request_id) else {
            return;
        };
        let (tag, kind, sent) = (*tag, kind.clone(), *sent);
        let meta = self.meta.get(&request_id).cloned().unwrap_or_default();
        match route_record(&kind, meta.streaming, &rec_kind) {
            RecordRoute::Ignore => {}
            RecordRoute::Progress if meta.exchange.is_some() => {
                if rec_kind.strip_suffix(".progress") == Some(kind.as_str())
                    && let Some(n @ 1..) = envelope["data"]["requests"].as_u64()
                    && let Some(wait @ 0..=3600) = envelope["data"]["wait_seconds"].as_u64()
                    && let Ok(n) = usize::try_from(n)
                    && let Some(work) = self
                        .meta
                        .get_mut(&request_id)
                        .and_then(|m| m.exchange.as_mut())
                {
                    work.latest = Some((n, wait as usize));
                }
            }
            RecordRoute::Progress => {
                crate::shell::on_progress(self, tag, &envelope);
                crate::review::on_progress(self, tag, &envelope);
                crate::reports::books::on_progress(self, tag, &envelope);
                crate::assistant::on_progress(self, tag, &envelope);
                crate::wallets::on_progress(self, tag, &request_id, &envelope);
            }
            RecordRoute::Violation(err) => {
                // The daemon broke the protocol: it is killed, and everything it had fails.
                let err = self.daemon.break_process(pgen, err);
                self.daemon_error = Some(err.message.clone());
                self.fail_gen(pgen, &err);
            }
            RecordRoute::Terminal => {
                // Preserve send order for callers sharing an ordered tag.
                if self.earlier_pending(tag, meta.seq, &request_id) {
                    self.parked.insert(request_id, (pgen, envelope));
                    return;
                }
                self.parked.remove(&request_id);
                if from_daemon {
                    self.daemon.note_answer(pgen);
                }
                let elapsed = prepared
                    .as_ref()
                    .map_or_else(|| sent.elapsed(), |(_, t)| *t);
                // Keep the request pending through preparation. Same-tag answers
                // wait behind it, and the refresh cycle still swaps atomically.
                if prepared.is_none()
                    && tag == "app.overview"
                    && rec_kind == "ui.overview.snapshot"
                    && envelope["error"].is_null()
                    && self.prepare_overview(elapsed, &request_id, &mut envelope)
                {
                    return;
                }
                self.pending.remove(&request_id);
                self.meta.remove(&request_id);
                if meta.proving
                    && meta.session == self.session
                    && rec_kind == kind
                    && crate::verify_qr::proof_made(&envelope["data"])
                {
                    crate::shell::proof::succeeded(self, sent);
                }
                if rec_kind == "error" && envelope["error"]["code"] == "internal_error" {
                    attach_stderr_tail(&mut envelope, self.daemon.stderr_tail(pgen));
                }
                // `note_project_data_root_from_response`: a respawn opens the selected project.
                if matches!(kind.as_str(), "ui.projects.select" | "ui.projects.create")
                    && rec_kind == kind
                    && envelope["error"].is_null()
                    && let Some(root) = envelope["data"]["project"]["data_root"]
                        .as_str()
                        .filter(|r| !r.trim().is_empty())
                {
                    // A queued lock can retire the unlock after the daemon has
                    // already selected a different set. Retain its factor hint.
                    if kind == "ui.projects.select"
                        && tag == "app.unlock"
                        && meta.session != self.session
                        && self.locked
                        && self.lock.pending_project.is_none()
                        && envelope["error"].is_null()
                    {
                        self.lock.set_protection(&envelope["data"]["status"]);
                    }
                    self.daemon.note_project_root(PathBuf::from(root));
                    self.launch = self.daemon.launch.clone();
                    // The daemon can commit a switch before a queued lock. Keep its
                    // launch target even though the interrupted unlock is retired below.
                    if tag == "app.unlock" && meta.session != self.session && self.locked {
                        crate::onboarding::project_opened(self, &kind, root, &envelope["data"]);
                    }
                }
                let code = envelope["error"]["code"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let stale =
                    rec_kind == "error" && code == "stale_context" && meta.session == self.session;
                if stale && self.reread(&request_id, tag, &kind, &meta) {
                    // The read asked a book that is no longer open: read again, quietly.
                    self.release_parked(tag);
                    return;
                }
                // Asked in this session (a challenge's lock below starts the next one).
                let current = meta.session == self.session;
                if current
                    && tag == "app.lock"
                    && rec_kind == "daemon.lock"
                    && self.locked
                    && self.lock.pending_project.is_none()
                    && envelope["data"]["security_key"].is_boolean()
                {
                    self.lock.set_protection(&envelope["data"]);
                    if !self.lock.key_interrupted && !self.lock.rotating {
                        self.lock.error = None;
                    }
                }
                // A sleep/lock while a factor was being checked retires the unlock.
                if !current && tag == "app.unlock" {
                    self.tickets.remove(&request_id);
                    self.release_parked(tag);
                    return;
                }
                let challenged = rec_kind == "auth_required"
                    && self.on_auth_required(tag, &kind, &envelope, meta.session);
                // After the challenge's lock, which forgets the last book: the daemon names the
                // book it serves in its status and in its unlock challenge (an answer from before
                // a book reset names the book just left).
                if current {
                    crate::secrets::note_daemon_root(self, &rec_kind, &envelope);
                }
                if challenged && self.locked && !kept_tag(tag) {
                    // The challenge locked the app: every screen starts over behind the lock, so
                    // only a caller whose state survives a lock (Logs, Network monitor …) hears it.
                    self.release_parked(tag);
                    return;
                }
                let reply = Delivery {
                    reply: make_reply(&kind, &rec_kind, envelope, elapsed),
                    prepared: prepared.map(|(data, _)| data),
                };
                if meta.held && self.cycle.holding {
                    self.cycle.held.push((tag, request_id, reply));
                    self.release_parked(tag);
                    return;
                }
                // A write the daemon refused because another book is open (or a request refused
                // behind the lock) is not an error to show: the screens re-read instead.
                let quiet = code == LOCKED_CODE || (stale && rec_kind == "error");
                self.quiet_errors = quiet;
                self.deliver_ready(tag, &request_id, reply);
                self.quiet_errors = false;
                // The wallet-only handler already refreshes even on refusal.
                // Queuing a normal refresh would also request journal work.
                if stale && !self.locked && tag != crate::wallets::detail::WALLET_ONLY_SYNC {
                    self.refresh_reads();
                }
                self.release_parked(tag);
            }
        }
    }

    /// Is an earlier request still in the same delivery queue?
    fn earlier_pending(&self, tag: &str, seq: u64, id: &str) -> bool {
        if self.meta.get(id).is_some_and(|m| m.independent) {
            return false;
        }
        self.pending.iter().any(|(other, (t, _, _))| {
            *t == tag
                && self
                    .meta
                    .get(other)
                    .is_some_and(|m| !m.independent && m.seq < seq)
        })
    }

    /// Delivers the next parked answer once its predecessors have finished.
    fn release_parked(&mut self, tag: &str) {
        let next = self
            .parked
            .keys()
            .filter_map(|id| Some((self.meta.get(id)?.seq, id.clone())))
            .filter(|(_, id)| self.pending.get(id).is_some_and(|(t, _, _)| *t == tag))
            .min();
        if let Some((seq, id)) = next
            && !self.earlier_pending(tag, seq, &id)
            && let Some((pgen, env)) = self.parked.remove(&id)
        {
            self.on_record(pgen, id, env);
        }
    }

    /// Parked answers whose request was orphaned go; the rest that nothing holds back any more
    /// are delivered.
    fn sweep_parked(&mut self) {
        self.parked.retain(|id, _| self.pending.contains_key(id));
        let tags: Vec<&'static str> = self
            .parked
            .keys()
            .filter_map(|id| self.pending.get(id).map(|(t, _, _)| *t))
            .collect();
        for tag in tags {
            self.release_parked(tag);
        }
    }

    /// Re-sends a read the daemon refused with `stale_context`, keeping its place in its tag's
    /// order; false when it is not a read or has been read again often enough.
    fn reread(&mut self, old: &str, tag: &'static str, kind: &str, meta: &Meta) -> bool {
        let Some(args) = meta.reread.clone().filter(|_| meta.rereads < MAX_REREADS) else {
            return false;
        };
        let id = self.daemon.alloc_id();
        self.register(&id, kind, tag, &args);
        if let Some(ticket) = self.tickets.remove(old) {
            self.tickets.insert(id.clone(), ticket);
        }
        if let Some(m) = self.meta.get_mut(&id) {
            m.seq = meta.seq;
            m.independent = meta.independent;
            m.rereads = meta.rereads + 1;
        }
        match &mut self.root_switch {
            Some(sw) => sw.deferred.push((id, kind.to_owned(), args)),
            None => self.write(&id, kind, &args),
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn deliver_as(&mut self, tag: &'static str, id: &str, reply: Reply) {
        self.deliver_ready(
            tag,
            id,
            Delivery {
                reply,
                prepared: None,
            },
        );
    }

    /// Hands a finished reply to the app and every module. An answer whose caller dropped
    /// every clone of its ticket is not delivered.
    fn deliver_ready(&mut self, tag: &'static str, id: &str, reply: Delivery) {
        let ticket = self.tickets.remove(id);
        if ticket
            .as_ref()
            .is_some_and(|ticket| ticket.strong_count() == 0)
        {
            return;
        }
        let before = std::mem::replace(&mut self.delivering_ticket, ticket);
        self.deliver(tag, reply);
        self.delivering_ticket = before;
    }

    /// Hands a finished reply to the app and every module.
    fn deliver(&mut self, tag: &'static str, Delivery { reply, prepared }: Delivery) {
        let kind = reply.kind.clone();
        self.timings.push_back((kind.clone(), reply.elapsed));
        if self.timings.len() > 200 {
            self.timings.pop_front();
        }
        if kind == "status"
            && reply.error.is_none()
            && reply.data["database_encrypted"].is_boolean()
        {
            self.encrypted = reply.data["database_encrypted"] == true;
        }
        self.on_reply(tag, &reply, prepared);
        if reply.error.is_none() && FIGURES.contains(&tag) {
            self.figures_moved |= !self.figures_seen.insert(tag);
        }
        let reply = Rc::new(reply);
        // Keep extension payloads, wallet material and private page drawings in their owning screen only.
        if reply.error.is_none()
            && !matches!(
                tag,
                "app.revision"
                    | "custody.economics.list"
                    | "custody.payments.read"
                    | "custody.payments.plan"
                    | "txs.timeline"
                    | "txs.timeline.paths"
                    | "shell.resolve"
                    | "wallets.detail.history"
                    | "wallets.detail.addresses.exposure"
                    | "wallets.detail.txs"
                    | "wallets.detail.txs_more"
            )
            && !kind.starts_with("ui.wallets.inbox_")
            && kind != "ui.chat.workspace"
            && kind != "ui.reports.preview_layout"
            && kind != "ui.wallets.read_public_export"
            && kind != "ui.reports.private_origins"
            && kind != "ui.wallets.output_descriptor"
            && kind != "wallets.reveal_descriptor"
            && kind != "ui.wallets.addresses"
            && kind != "ui.wallets.live_updates"
            && kind != "ui.secrets.security_key"
            && kind != "ui.wallets.verify_message"
            && kind != "ui.source_funds.signers"
            && kind != "ui.wallets.labels"
            && !kind.starts_with("ui.transactions.signatures")
            && !kind.starts_with("ui.wallets.signers")
            && kind != "ui.wallets.keys"
            && kind != "ui.transactions.raw"
            // A key check, preview token or sync reply belongs to its own
            // form or wallet. Another request of the same kind can finish first.
            && !kind.starts_with("ui.connections.exchange.")
            && !kind.starts_with("ui.connections.coinos.")
            && !kind.starts_with("ui.extensions.")
        {
            if kind == "ui.profiles.snapshot" {
                // The open book, which Notifications file their entries under.
                self.shell.book = book_key(self.daemon.data_root(), &reply.data);
            }
            let mut servers_changed = false;
            if kind == "ui.backends.settings.list" {
                crate::shell::servers_read(self, &reply.data);
                servers_changed = self.read(&kind).is_some_and(|before| *before != reply.data);
            }
            self.reads.insert_rc(kind, Rc::clone(&reply));
            if servers_changed {
                crate::txdetail::graph::auto::servers_changed(self);
            }
        }
        crate::shell::on_reply(self, tag, &reply);
        crate::overview::on_reply(self, tag, &reply);
        crate::chart::on_reply(self, tag, &reply);
        crate::transactions::on_reply(self, tag, &reply);
        crate::txdetail::on_reply(self, tag, &reply);
        crate::txdetail::graph::on_reply(self, tag, &reply);
        crate::settings::on_reply(self, tag, &reply);
        crate::wallets::on_reply(self, tag, &reply);
        crate::review::on_reply(self, tag, &reply);
        crate::reports::on_reply(self, tag, &reply);
        crate::assistant::on_reply(self, tag, &reply);
        crate::custody::on_reply(self, tag, &reply);
        crate::provenance::on_reply(self, tag, &reply);
        crate::secrets::on_reply(self, tag, &reply);
        crate::onboarding::on_reply(self, tag, &reply);
        // `mutationAdvancesDaemonSession`: another book is open, whoever switched (the title
        // bar's switcher, the Books page, a book set's overview). Welcome's own switch enters
        // the app afresh already.
        let opened = match reply.kind.as_str() {
            "ui.profiles.switch" | "ui.profiles.separate" => true,
            "ui.profiles.delete" => reply.data["activeChanged"] == true,
            _ => false,
        };
        if opened && reply.error.is_none() && tag != "onboarding.import_switch" {
            self.begin_book_session();
        }
    }

    /// An `auth_required` answer; true when it is handled here (not the caller's to show).
    fn on_auth_required(&mut self, tag: &str, kind: &str, env: &Value, session: u64) -> bool {
        if tag == "app.unlock" {
            return false;
        }
        let scope = env["data"]["scope"].as_str().unwrap_or_default();
        if kind == "ui.projects.select" && scope == "unlock_project" {
            // `switchProject`: the chosen book wants its passphrase before it opens.
            self.daemon_auth_required = true;
            self.encrypted = true;
            self.lock_session(false);
            self.lock.set_protection(&env["data"]);
            self.lock.pending_project = Some(env["data"]["project"].clone());
            // This challenge follows an explicit request to open a set.
            self.secrets.auto_prompt_pending = true;
            return true;
        }
        if scope == "unlock_database" {
            // The database's own challenge (a locked or restarted daemon): the lock screen asks.
            if session == self.session && !self.locked {
                self.encrypted = true;
                // At launch this is the encrypted book's first lock; later, a session that ended.
                self.daemon_auth_required = self.ever_unlocked;
                self.lock_session(false);
            }
            if self.lock.pending_project.is_none() && env["data"]["security_key"] == true {
                self.lock.security_key = true;
            }
            return true;
        }
        false
    }

    // ---- Lock ----

    /// Whether the lock screen asks for a passphrase (`lockScreenConfig`).
    pub fn passphrase_required(&self) -> bool {
        self.encrypted || self.daemon_auth_required
    }

    /// `applyLock`: drop every cached read and screen state, show the lock screen, and (when
    /// `send_lock`) close the daemon's database handle with `daemon.lock`.
    pub fn lock_session(&mut self, send_lock: bool) {
        crate::secrets::interrupt_unlock(self);
        if self
            .read("status")
            .is_some_and(|s| s["database_encrypted"] == true)
        {
            self.encrypted = true;
        }
        self.session += 1;
        self.locked = true;
        *self.lock = Default::default();
        if let Some(status) = self.reads.get("status") {
            self.lock.set_protection(&status.data);
        }
        let committing = crate::settings::committing_change(self);
        if let Some(change) = committing {
            self.lock.interrupted_change(change);
        }
        self.lock.sets = crate::shell::overlays::sets::catalog(self);
        if let Some(id) = self.onboarding.identity.as_mut() {
            let alias = id.project_alias.take();
            *id = id.launch_book().resume();
            id.project_alias = alias;
        }
        self.reset_book_state_with(false);
        self.toasts.clear();
        // What happened while unlocked is screen state too: the lock shows none of it after.
        self.shell.recent.clear();
        // A pending "Donate sats" confirmation must not survive the lock and act after it.
        self.shell.donate_confirm = false;
        if send_lock {
            let args = if committing.is_some() {
                json!({"protection":true})
            } else {
                Value::Null
            };
            self.send("daemon.lock", args, "app.lock");
        }
        self.worker.stop();
    }

    /// The lock screen's submit (`unlockApp`): `daemon.unlock`, or `ui.projects.select` for a
    /// book that asked for its passphrase on opening, with the passphrase as `auth_response`.
    pub fn submit_unlock(&mut self) {
        if self.lock.submitting || self.lock.retry_seconds > 0 {
            return;
        }
        if self.lock.factor_options {
            return;
        }
        if self.lock.factor_pass.is_none() {
            if self.passphrase_required() && self.lock.passphrase.text.is_empty() {
                self.lock.error = Some(t("chrome:lock.passphraseEmpty"));
                self.lock.passphrase.focused = true;
                return;
            }
            if self.lock.security_key || self.lock.recovery {
                self.lock.begin_factor();
                return;
            }
        }
        if (self.lock.recovery || (self.lock.security_key && !cfg!(windows)))
            && self.lock.factor.text.is_empty()
        {
            self.lock.factor.focused = true;
            self.lock.error = Some(t(if self.lock.recovery {
                "settings:fido.recovery"
            } else {
                "settings:fido.pin"
            }));
            return;
        }
        self.lock.error = None;
        self.lock.submitting = true;
        self.lock.attempt += 1;
        self.session += 1;
        let passphrase = self
            .lock
            .factor_pass
            .as_deref()
            .unwrap_or(&self.lock.passphrase.text);
        let mut auth = json!({"passphrase_secret": passphrase});
        if self.lock.security_key || self.lock.recovery {
            add_key_factor(&mut auth, self.lock.recovery, &self.lock.factor.text);
            if self.lock.rotating && self.lock.previous && !self.lock.recovery {
                auth["previous_registration"] = json!(true);
            }
            self.lock.clear_factor();
        }
        if let Some(project) = self.lock.pending_project.clone() {
            let args = json!({"project_id": project["id"], "require_existing_project": true, "auth_response": auth});
            self.send("ui.projects.select", args, "app.unlock");
        } else {
            let mut args = json!({"auth_response": auth});
            // A data root opened by path (not the default state root) must already hold a book.
            if self.daemon.launch.explicit_root {
                args["require_existing_project"] = json!(true);
            }
            self.send("daemon.unlock", args, "app.unlock");
        }
    }

    fn on_unlock_reply(&mut self, r: &Reply) {
        self.lock.submitting = false;
        if r.error.is_some() {
            if matches!(
                r.error_detail["code"].as_str(),
                Some("security_key_required" | "security_key_pending" | "security_key_rotating")
            ) {
                self.lock.security_key = true;
                self.lock.rotating = r.error_detail["code"] == "security_key_rotating";
                self.lock.previous = false;
                self.lock.key_interrupted = r.error_detail["code"] == "security_key_pending";
                self.lock.recovery = false;
                if !self.lock.passphrase.text.is_empty() {
                    self.lock.begin_factor();
                } else {
                    self.lock.reset_credentials();
                    self.lock.error = None;
                }
                return;
            }
            if r.error_detail["code"] == "auth_required" {
                self.daemon_auth_required = true;
            }
            self.lock.error = None;
            if r.error_detail["code"] == "local_auth_rate_limited"
                && let Some(seconds @ 1..=30) =
                    r.error_detail["details"]["retry_after_seconds"].as_u64()
            {
                self.lock.wait_before_retry(self.clock, seconds);
            } else {
                self.lock.error = Some(credential_failure(
                    r,
                    self.lock.security_key || self.lock.recovery,
                ));
            }
            self.lock.reset_credentials();
            return;
        }
        let project = self.lock.pending_project.take();
        let status = r.data["status"].clone();
        if status.is_object() {
            self.encrypted = status["database_encrypted"] == true;
        }
        self.ever_unlocked = true;
        self.daemon_auth_required = false;
        self.locked = false;
        *self.lock = Default::default();
        // The sun breaks over the lock's limb, then the page fades in.
        crate::art::begin_sunrise(self);
        // Whatever screens did behind the lock starts over now.
        self.reset_book_state();
        // The unlock's own status names the book it opened (Touch ID's Keychain account).
        crate::secrets::note_status_root(self, &status);
        if status.is_object() {
            self.reads.insert(
                "status".into(),
                Reply {
                    kind: "status".into(),
                    data: status,
                    error: None,
                    error_detail: Value::Null,
                    elapsed: r.elapsed,
                },
            );
        }
        self.load_shell_reads();
        if project.is_some() {
            self.navigate("/overview");
        }
        if self.prefs.hide_on_unlock && self.prefs.privacy == Privacy::Normal {
            self.prefs.privacy = Privacy::HideAmounts;
        }
    }

    /// Forgets every cached read and the state of every screen that shows book data (a lock, an
    /// unlock, a data-root switch). Preferences, the RAM logs and window layout stay. Requests in
    /// flight are orphaned: their answers are dropped when they come.
    /// Crash recovery's Reload (the web reloads its page): every screen's state starts afresh
    /// and the shell's reads load again. The daemon, its unlock, the preferences, the identity
    /// and the Logs ring stay; requests in flight finish unheard.
    pub fn reload_ui(&mut self) {
        self.reset_book_state_with(true);
        self.toasts.clear();
        // Holdings' view and the widget layout are preferences, not screen state.
        let (holdings, layout) = (
            std::mem::take(&mut self.ov.holdings),
            std::mem::take(&mut self.ov.layout),
        );
        self.ov = Default::default();
        self.ov.holdings = holdings;
        self.ov.layout = layout;
        self.settings.open = Default::default();
        self.shell.settings_open = false;
        self.shell.popup = None;
        if !self.locked && self.onboarding.identity.is_some() {
            self.load_shell_reads();
        }
    }

    pub(crate) fn reset_book_state(&mut self) {
        self.reset_book_state_with(false);
    }

    fn reset_book_state_with(&mut self, retire_async: bool) {
        self.native
            .pending
            .retain(|i| *i != crate::native::intent::Intent::Action("process-journals"));
        self.native.prompt = None;
        self.native.failed_in_background = false;
        self.native.commands = None;
        self.native.find = None;
        self.back.clear();
        self.forward.clear();
        self.nav = Default::default();
        // Its answer would not come any more, and behind the lock it must not show.
        self.shell.message_check = None;
        // A scene's sample-connections preview belongs to the book it was set on.
        self.demo.preview = false;
        self.figures_seen.clear();
        self.shell.proof = Default::default();
        let ids: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, (tag, _, _))| !kept_tag(tag))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let (_, kind, _) = self.pending.remove(&id).expect("pending");
            let pgen = self.meta.remove(&id).map(|m| m.pgen).unwrap_or(0);
            if self.worker.waiting(&id) {
                // Its terminal record has already arrived.
                self.worker.cancel();
            } else if self.parked.remove(&id).is_none() {
                self.orphaned.insert(id, (kind, pgen));
            }
        }
        self.tickets.retain(|id, _| self.pending.contains_key(id));
        // Touch ID work that waited on those answers (a passphrase change's, an enrollment's
        // verification) or on the books just left ends with them.
        crate::secrets::book_reset(self);
        self.cycle = BookRefresh::default();
        self.last_change = None;
        let old_reads = if retire_async {
            self.reads.take_unique()
        } else {
            self.reads.clear();
            Vec::new()
        };
        let old_overview = std::mem::replace(&mut self.overview, Load::Idle);
        self.badges = None;
        self.busy = Busy::default();
        self.journals = Default::default();

        let sort = self.txs.filters.sort;
        let old_txs = retire_async.then(|| self.txs.take_heavy());
        self.txs = Default::default();
        self.txs.filters.sort = sort;
        let (width, maximized) = (self.detail.width, self.detail.maximized);
        self.detail = Default::default();
        self.detail.width = width;
        self.detail.maximized = maximized;
        self.graph = Default::default();
        let (old_groups, old_period, old_conns) = if retire_async {
            (
                self.wallets.list.groups_mut().take(),
                self.wallets.list.period_coverage_mut().take(),
                self.wallets.conn_cache.get_mut().take_unique(),
            )
        } else {
            (None, None, None)
        };
        *self.wallets = Default::default();
        self.review = Default::default();
        *self.custody = Default::default();
        // Registries outside the app state go with it: plans still running and revealed wallet
        // material waiting for the clipboard.
        crate::custody::unlink::common::forget_running();
        crate::wallets::detail::forget_pending_copy();
        // The Key exposure Taproot choice is the user's for the session, not the book's.
        let taproot_hidden = self.provenance.key_exposure.taproot_hidden;
        *self.provenance = Default::default();
        self.provenance.key_exposure.taproot_hidden = taproot_hidden;
        let diag = std::mem::take(&mut self.reports.diag);
        *self.reports = Default::default();
        self.reports.diag = diag;
        self.reports.diag.act = Default::default();
        self.reports.diag.chg = Default::default();
        self.reports.diag.popup = None;
        // Replay consent and its passphrase belong to the book they were given for.
        self.reports.diag.replay = Default::default();
        let a = std::mem::take(&mut *self.assistant);
        self.assistant.selection = a.selection;
        self.assistant.selection_row = a.selection_row;
        self.assistant.effort = a.effort;
        self.assistant.fast_mode = a.fast_mode;
        self.assistant.permission = a.permission;
        self.assistant.draft = a.draft;
        self.assistant.tab_open = a.tab_open;
        self.assistant.surfaces = a.surfaces;
        self.assistant.front = a.front;
        let (prefs, fx, open) = (
            std::mem::take(&mut self.settings.prefs),
            std::mem::take(&mut self.settings.fx),
            std::mem::take(&mut self.settings.open),
        );
        // Only the receipt for a user-approved, book-independent file write
        // survives a reset. Drop the extension screen and its inputs as usual.
        let extension_write = self.settings.extension_write.take();
        *self.settings = Default::default();
        self.settings.extension_write = extension_write;
        self.settings.prefs = prefs;
        self.settings.fx = fx;
        self.settings.open = open;
        let mut c = std::mem::take(&mut self.chart);
        self.chart.period = c.period;
        self.chart.lens = c.lens;
        self.chart.price_fit = c.price_fit;
        self.chart.vis = c.vis;
        self.chart.inc_min = c.inc_min;
        self.chart.out_min = c.out_min;
        self.chart.group = c.group;
        self.chart.log_y = c.log_y;
        self.chart.log_x = c.log_x;
        self.chart.fit = c.fit;
        self.chart.show_last = c.show_last;
        let old_chart = retire_async.then(|| c.install(None, None));
        self.ov.add_open = false;
        self.ov.skip_first_source = false;
        let sh = &mut self.shell;
        sh.popup = None;
        sh.settings_open = false;
        sh.sync_card_open = false;
        sh.sync_failed = false;
        sh.maint = None;
        sh.run = Default::default();
        sh.journals_failed = None;
        sh.book = None;
        sh.switching_profile = None;
        sh.books_error = None;
        sh.probes.clear();
        sh.core_watches.clear();
        sh.probing = false;
        sh.search = rune::TextEdit::new("");
        sh.clear_search_cache();
        // Retire heavy book-switch / reload allocations off-thread; locks drop synchronously.
        let old_txs_count = old_txs.as_ref().map_or(0, |(n, _)| *n);
        if retire_async
            && (matches!(old_overview, Load::Ready(_))
                || old_txs_count >= 256
                || !old_reads.is_empty()
                || !a.messages.is_empty())
        {
            self.worker.start();
            self.worker.retire((
                old_reads,
                old_overview,
                old_txs,
                old_chart,
                old_conns,
                old_groups,
                old_period,
                a.messages,
            ));
        }
    }

    /// A successful book switch (`ui.profiles.switch`, `ui.projects.select`): a new session, as
    /// the web's `daemonSession` bump. Every request the old book still had in flight is
    /// orphaned (its answer dropped when it comes), every screen's book state (the docked
    /// transaction detail and its actions, drafts, caches, page state, the journal-failure
    /// notice and its Retry) starts over, and the shell reads the new book.
    pub fn begin_book_session(&mut self) {
        self.session += 1;
        self.reset_book_state_with(true);
        if !self.locked {
            self.send("status", Value::Null, "app.status");
            self.load_shell_reads();
        }
    }

    /// Tauri's `current_data_root().unwrap_or_else(default_state_data_root)`: the data root the
    /// daemon serves (it follows a book switch), else the default project's. The managed-path
    /// checks (exports, attachments) resolve against it.
    pub fn data_root(&self) -> Option<std::path::PathBuf> {
        self.daemon
            .data_root()
            .map(std::path::Path::to_path_buf)
            .or_else(crate::daemon::default_state_data_root)
    }

    // ---- Diagnostics ----

    /// The supervisor's lifecycle ring after `after` (`daemon_lifecycle_snapshot`), for the Logs
    /// page and panel; `pump` already folds new records into the Logs ring.
    #[allow(dead_code)] // the Logs panel may read the ring directly
    pub fn daemon_lifecycle(&self, after: u64) -> (Vec<crate::daemon::LifecycleRecord>, u64) {
        self.daemon.lifecycle(after)
    }

    /// `pollSupervisorRing`: new lifecycle records join the Logs ring (RAM only).
    fn fold_lifecycle(&mut self) -> bool {
        use crate::reports::diag::logstore::{Record, iso_from_secs, text};
        let (records, last) = self.daemon.lifecycle(self.lifecycle_seen);
        if records.is_empty() {
            return false;
        }
        self.lifecycle_seen = last;
        for r in records {
            let mut fields = vec![("source".to_owned(), text(r.source))];
            if !r.stderr_tail.is_empty() {
                fields.push(("stderr_tail".to_owned(), text(&r.stderr_tail)));
            }
            self.reports.diag.logs.store.emit(Record {
                id: format!("super-{}", r.id),
                ts: iso_from_secs(r.ts_ms as f64 / 1000.0),
                level: r.level().into(),
                module: "supervisor".into(),
                file: "supervisor.rs".into(),
                line: 0,
                msg: if r.detail.is_empty() {
                    r.event.to_owned()
                } else {
                    format!("{}: {}", r.event, r.detail)
                },
                fields,
            });
        }
        true
    }

    fn on_reply(&mut self, tag: &str, r: &Reply, prepared: Option<Box<Prepared>>) {
        crate::verify_qr::on_reply(self, &r.data);
        match tag {
            "app.overview" => {
                let (next, chart) = match (&r.error, r.data.is_null(), prepared) {
                    (Some(e), _, _) => (Load::Failed(e.clone()), None),
                    (None, true, _) => (
                        Load::Failed(
                            "No real overview data is available for the current book.".into(),
                        ),
                        None,
                    ),
                    (None, false, Some(p)) => (overview_result(p.snapshot), p.chart),
                    (None, false, None) => (overview_result(Snapshot::parse(&r.data)), None),
                };
                let old = std::mem::replace(&mut self.overview, next);
                let old_chart = self.chart.install(self.overview.ready(), chart);
                // Successful replies replace the raw cache entry below. Failed
                // requests leave the last successful reply readable as before.
                let raw = if r.error.is_none() {
                    self.reads.remove_unique(&r.kind)
                } else {
                    None
                };
                self.worker.retire((raw, old, old_chart));
            }
            "app.badges" if r.error.is_none() => {
                self.badges = serde_json::from_value(r.data.clone()).ok();
            }
            "app.revision" => self.on_revision(r),
            "app.journal_health" | "app.journal_policy" => self.journal_check_reply(tag, r),
            "app.unlock" => self.on_unlock_reply(r),
            #[cfg(test)]
            "test.panic" => panic!("synthetic reply handler panic"),
            "app.freshness_run" => {
                self.busy.syncing = false;
                self.busy.progress = None;
                // Toast, Recent entry, condition and the card's failed state (useWalletSyncAction).
                crate::shell::maint::on_refresh_reply(self, r);
                self.refresh_reads();
                if std::mem::take(&mut self.shell.run.exchanges) {
                    crate::wallets::add::exchange::refresh::sync_after_refresh(self);
                }
            }
            "app.journals_process" => {
                self.busy.processing = false;
                self.busy.progress = None;
                crate::shell::maint::on_journals_reply(self, r);
                self.refresh_reads();
            }
            _ => {}
        }
    }

    pub fn read(&self, kind: &str) -> Option<&Value> {
        self.reads.get(kind).map(|r| &r.data)
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.overview.ready()
    }

    /// `expected_scope` for book-bound mutations.
    pub fn expected_scope(&self) -> Value {
        let p = self.read("ui.profiles.snapshot");
        json!({
            "workspace_id": p.and_then(|p| p.get("activeWorkspaceId")).cloned().unwrap_or(Value::Null),
            "profile_id": p.and_then(|p| p.get("activeProfileId")).cloned().unwrap_or(Value::Null),
        })
    }

    // ---- Navigation ----

    pub fn navigate(&mut self, to: &str) {
        if let Some(target) = crate::shell::redirect(self, to) {
            return self.navigate(&target);
        }
        // Assistant is a view of the current page. Keep its route, filters and history.
        if crate::assistant::owns(to.split(['?', '#']).next().unwrap_or(to)) {
            crate::assistant::expand(self);
            self.shell.close_popups();
            return;
        }
        if crate::assistant::expanded(self)
            && !crate::settings::showing(self)
            && (self.route.path() == to || self.route.0 == to)
        {
            crate::assistant::collapse(self);
            self.shell.close_popups();
            return;
        }
        if self.route.0 == to {
            return;
        }
        crate::nav::remember(self, true);
        let prev = std::mem::replace(&mut self.route, Route(to.to_owned()));
        self.back.push(prev);
        self.forward.clear();
        self.page_changed();
        self.shell.close_popups();
    }

    /// A different page is now showing: reveal its sidebar entry, and bring a maximized right
    /// panel back to its docked width so the page can be seen. The panel stays open with its tab,
    /// scroll and draft. An owner request: the web keeps the panel maximized over the new page
    /// (`rightPanelMaximized` resets only when the panel closes), so a nav click looked like it
    /// did nothing.
    fn page_changed(&mut self) {
        crate::shell::sidebar::dismiss(self);
        self.native.find = None;
        crate::shell::on_leave(self);
        crate::shell::sidebar::reveal_route(self);
        crate::assistant::collapse(self);
    }

    /// Back (⌘[, the title bar, mouse buttons, the history swipe). An entry the route guard
    /// now refuses (a developer page with developer tools off, the assistant with AI off) lands
    /// where the guard sends it, as the web router's `beforeLoad` redirect does.
    pub fn go_back(&mut self) {
        if crate::settings::showing(self) {
            crate::settings::back(self);
            return;
        }
        if crate::assistant::expanded(self) {
            crate::assistant::collapse(self);
            self.shell.close_popups();
            return;
        }
        if !self.back.is_empty() {
            crate::nav::remember(self, false);
        }
        if let Some(r) = self.back.pop() {
            let r = self.guarded(r);
            if r == self.route {
                return;
            }
            let cur = std::mem::replace(&mut self.route, r);
            self.forward.push(cur);
            self.page_changed();
            crate::nav::restore(self);
            self.shell.close_popups();
        }
    }

    pub fn go_forward(&mut self) {
        if crate::settings::showing(self) {
            return;
        }
        if !self.forward.is_empty() {
            crate::nav::remember(self, false);
        }
        if let Some(r) = self.forward.pop() {
            let r = self.guarded(r);
            if r == self.route {
                return;
            }
            let cur = std::mem::replace(&mut self.route, r);
            self.back.push(cur);
            self.page_changed();
            crate::nav::restore(self);
            self.shell.close_popups();
        }
    }

    fn guarded(&self, r: Route) -> Route {
        match crate::shell::route_guard(self, r.path()) {
            Some(target) => Route(target),
            None => r,
        }
    }

    // ---- Toasts ----

    pub fn toast(
        &mut self,
        tone: ToastTone,
        title: &str,
        body: Option<String>,
        key: Option<&'static str>,
    ) {
        self.toast_with(tone, title, body, key, vec![]);
    }

    /// [`Self::toast`] with up to three actions. A toast with actions stays longer. A repeat of a
    /// toast that has actions takes the newest body and actions (they name the newest file).
    pub fn toast_with(
        &mut self,
        tone: ToastTone,
        title: &str,
        body: Option<String>,
        key: Option<&'static str>,
        actions: Vec<crate::toastopen::ToastAction>,
    ) {
        self.toast_opts(tone, title, body, key, actions, ToastOptions::default());
    }

    /// [`Self::toast_with`] with the rarer [`ToastOptions`]: its own icon, or staying until
    /// closed.
    pub fn toast_opts(
        &mut self,
        tone: ToastTone,
        title: &str,
        body: Option<String>,
        key: Option<&'static str>,
        mut actions: Vec<crate::toastopen::ToastAction>,
        opts: ToastOptions,
    ) {
        if self.quiet_errors && tone == ToastTone::Error {
            return;
        }
        actions.truncate(3);
        let life = if opts.sticky {
            f64::INFINITY
        } else if actions.is_empty() {
            6.0
        } else {
            crate::toastopen::ACTION_LIFE
        };
        // Toasts show OS and process errors verbatim: the same secret floor as the RAM log.
        let title = crate::reports::diag::redact::secret_floor_text(title);
        let body = body.map(|b| crate::reports::diag::redact::secret_floor_text(&b));
        if let Some(k) = key {
            if let Some(t) = self
                .toasts
                .iter_mut()
                .find(|t| t.key == Some(k) && t.title == title)
            {
                // A repeat counts and shows what is newest (the latest error, the latest file).
                t.repeat += 1;
                t.until = self.clock + life;
                t.tone = tone;
                t.body = body;
                t.actions = actions;
                return;
            }
            self.toasts.retain(|t| t.key != Some(k));
        }
        self.next_toast += 1;
        self.toasts.push(Toast {
            id: self.next_toast,
            key,
            title,
            body,
            tone,
            repeat: 1,
            until: self.clock + life,
            actions,
            hovered: false,
            glyph: opts.glyph,
            plain_body: opts.plain_body,
        });
        // A burst of failures must not climb up the window: the oldest timed toast makes room
        // (one that stays until closed goes last).
        while self.toasts.len() > MAX_TOASTS {
            let i = self
                .toasts
                .iter()
                .position(|t| t.until.is_finite())
                .unwrap_or(0);
            self.toasts.remove(i);
        }
    }

    // ---- Shared actions ----

    /// `syncAll()`: the header refresh, ⌘R, and the chart's empty-state Refresh. Network egress,
    /// so only ever called from a user action.
    pub fn refresh_book(&mut self, force_full: bool) {
        self.refresh_book_with(force_full, false);
    }

    /// The title-bar refresh (its button, menu and shortcut): the book, then every exchange API
    /// source with a key, one request each (`includeExchangeApis`). Other refreshes never contact
    /// an exchange.
    pub fn refresh_book_from_title_bar(&mut self, force_full: bool) {
        self.refresh_book_with(force_full, true);
    }

    fn refresh_book_with(&mut self, force_full: bool, exchanges: bool) {
        // During a root switch the visible book still selects the refresh mode, but
        // deferred commands would run on whichever daemon wins the switch.
        if self.switching() || self.busy.syncing || self.busy.processing {
            return;
        }
        // The business sample has no live sources. A full freshness run would record
        // failed syncs and rebuild its journals with missing wallet history.
        if self
            .demo
            .active
            .as_ref()
            .is_some_and(|session| session.example == crate::demo::Example::Business)
        {
            self.refresh_reads_only();
            self.toast(
                ToastTone::Info,
                &t("chrome:demo.localRefresh"),
                None,
                Some("demo-local-refresh"),
            );
            return;
        }
        let mut args = json!({"all": true, "journals": true, "auto_pair": true, "run": true, "force_full": force_full});
        args["expected_scope"] = self.expected_scope();
        if self
            .send("ui.freshness.run", args, "app.freshness_run")
            .is_some()
        {
            self.busy.syncing = true;
            self.provenance.mirror.discard_origins();
            crate::shell::maint::start_refresh(self, force_full);
            self.shell.run.exchanges = exchanges;
        }
    }

    /// `runJournalProcessing`. A second request while a run is in flight does nothing: the
    /// running job is already visible (the web shows no "already running" notice either).
    pub fn process_journals(&mut self) {
        self.process_journals_with(true);
    }

    /// `runJournalProcessingWith`: `auto_pair: false` recalculates without pairing exact
    /// matches (a Retry repeats the failed run's choice).
    pub fn process_journals_with(&mut self, auto_pair: bool) {
        self.start_journal_processing(auto_pair, false);
    }

    fn start_journal_processing(&mut self, auto_pair: bool, automatic: bool) -> bool {
        if self.busy.processing || self.busy.syncing {
            return false;
        }
        let mut args = json!({"expected_scope": self.expected_scope()});
        if automatic {
            args["automatic"] = json!(true);
        }
        if !auto_pair {
            args["auto_pair"] = json!(false);
        }
        if self
            .send("ui.journals.process", args, "app.journals_process")
            .is_some()
        {
            self.busy.processing = true;
            self.journals.owns_request = automatic;
            crate::shell::maint::start_journals(self, auto_pair);
            return true;
        }
        false
    }
}

fn overview_result(snapshot: Result<Snapshot, String>) -> Load<Snapshot> {
    match snapshot {
        Ok(s) => Load::Ready(s),
        Err(e) => Load::Failed(format!("Kassiber could not read real overview data. ({e})")),
    }
}

/// A terminal envelope as the UI keeps it. `auth_required` is an error reply to its caller
/// (`DaemonAuthRequiredError`), its challenge in `error_detail.details`.
fn make_reply(kind: &str, rec_kind: &str, mut env: Value, elapsed: Duration) -> Reply {
    let data = env.get_mut("data").map(Value::take).unwrap_or_default();
    if rec_kind == "auth_required" {
        let label = data["label"]
            .as_str()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| t("chrome:lock.passphraseRequiredError"));
        let detail = json!({"code": "auth_required", "message": label, "details": data});
        return Reply {
            kind: kind.to_owned(),
            data,
            error: Some(label),
            error_detail: detail,
            elapsed,
        };
    }
    let error = env.get("error").filter(|e| !e.is_null()).map(|e| {
        e.get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| e.to_string())
    });
    let error_detail = env.get_mut("error").map(Value::take).unwrap_or_default();
    Reply {
        kind: kind.to_owned(),
        data,
        error,
        error_detail,
        elapsed,
    }
}

/// `attach_stderr_tail_to_internal_error`.
fn attach_stderr_tail(env: &mut Value, tail: String) {
    if tail.is_empty() {
        return;
    }
    let Some(error) = env.get_mut("error").and_then(Value::as_object_mut) else {
        return;
    };
    match error.get_mut("details") {
        Some(Value::Object(d)) => {
            d.insert("stderr_tail".into(), Value::String(tail));
        }
        Some(Value::Null) | None => {
            error.insert("details".into(), json!({"stderr_tail": tail}));
        }
        Some(other) => {
            let previous = other.take();
            *other = json!({"details": previous, "stderr_tail": tail});
        }
    }
}

/// `set_data_root` / `clear_data_root` for the app: restart the daemon against another data root
/// (None: the default state root) and preference environment (`env`: the demo's own files, or
/// empty for every real book), as the Tauri shell does when a book folder is opened.
///
/// It never blocks: the replacement warms in the background while the current daemon keeps
/// serving, and `done` runs from the pump with the outcome. From the start every screen starts
/// over (requests in flight are orphaned; those made meanwhile wait for the outcome and go to
/// whichever daemon serves then). On failure the current daemon stays. A switch away from the
/// demo's environment ends the demo (`crate::demo::ended`): the one way out, whatever the exit.
pub fn switch_root(
    app: &mut App,
    root: Option<PathBuf>,
    env: Vec<(String, String)>,
    done: impl FnOnce(&mut App, Result<(), String>) + 'static,
) {
    // A switch still warming is abandoned (its continuation never runs); what it deferred
    // waits for this one.
    let carried = match app.root_switch.take() {
        Some(prev) => {
            app.demo.switching = false;
            prev.deferred
        }
        None => Vec::new(),
    };
    match app.daemon.begin_switch(root, env) {
        Ok(true) => {
            app.session += 1;
            app.encrypted = false;
            app.daemon_auth_required = false;
            app.ever_unlocked = false;
            app.locked = false;
            *app.lock = Default::default();
            app.reset_book_state();
            app.daemon_error = None;
            app.root_switch = Some(RootSwitch {
                done: Some(Box::new(done)),
                deferred: carried,
            });
        }
        outcome => {
            for (id, kind, args) in carried {
                app.write(&id, &kind, &args);
            }
            match outcome {
                Ok(_) => done(app, Ok(())),
                Err(e) => done(app, Err(e.message)),
            }
        }
    }
}

impl App {
    /// The pump's half of `switch_root`: once the replacement is ready (or failed), apply it
    /// and run the continuation.
    fn step_switch(&mut self) -> bool {
        if self.root_switch.is_none() {
            return false;
        }
        let Some(outcome) = self.daemon.poll_switch() else {
            return false;
        };
        let sw = self.root_switch.take().expect("switch");
        match outcome {
            Ok(old) => {
                // The new Ready is queued for the next pump. Never let a
                // folder-switch continuation reuse the previous key hint.
                self.daemon_ready = None;
                self.launch = self.daemon.launch.clone();
                if let Some(old) = old {
                    self.fail_gen(
                        old,
                        &DaemonError::new(
                            "daemon_exited",
                            "The daemon was replaced: the data root changed",
                        )
                        .retryable(),
                    );
                }
                self.daemon_error = None;
                if self
                    .demo
                    .active
                    .as_ref()
                    .is_some_and(|d| d.env != self.daemon.launch.env)
                {
                    crate::demo::ended(self);
                }
                for (id, kind, args) in sw.deferred {
                    self.write(&id, &kind, &args);
                }
                if let Some(done) = sw.done {
                    done(self, Ok(()));
                }
            }
            Err(e) => {
                for (id, _, _) in sw.deferred {
                    self.local.push_back((
                        0,
                        Incoming::Record {
                            request_id: id.clone(),
                            envelope: e.envelope(&id),
                        },
                    ));
                }
                if let Some(done) = sw.done {
                    done(self, Err(e.message));
                }
            }
        }
        true
    }

    /// `status` and the shell's reads: a book just became the open one.
    pub fn load_book(&mut self) {
        self.load_shell_reads();
        self.send("status", Value::Null, "app.status");
    }
}

/// The key Notifications file entries under: the data root and the open book's ids (None while
/// the open book is unknown, so nothing is filed in, or acts on, the wrong book).
pub fn book_key(root: Option<&std::path::Path>, profiles: &Value) -> Option<String> {
    let id = |k: &str| {
        profiles[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let (w, p) = (id("activeWorkspaceId")?, id("activeProfileId")?);
    Some(format!(
        "{}|{w}|{p}",
        root.map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_default()
    ))
}

/// The refusal a request made behind the lock gets.
pub const LOCKED_CODE: &str = "app_locked";

/// `pagehide` → `lockApp` when "Lock when the window closes" is on for an encrypted book.
pub fn on_window_close(app: &mut App, _tx: &mut rune::Tx) {
    let encrypted = app.encrypted || crate::settings::effects::encrypted(app);
    if encrypted && app.settings.prefs.lock_on_close && !app.locked {
        app.lock_session(true);
    }
}

/// Headless states of the runtime (`--scene`).
pub static SCENES: &[crate::app::Scene] = &[
    // The daemon is killed mid-session while the Overview reads: the read fails with the
    // daemon's exit, the Logs ring records it, and the next request (any local read) respawns.
    ("runtime-daemon-killed", |a| {
        a.prefs.developer_tools = true;
        a.overview = Load::Loading;
        // A slow read in flight (the whole transaction list), then the kill.
        a.send("ui.transactions.list", json!({"limit": 5000}), "app.scene");
        a.send("ui.overview.snapshot", Value::Null, "app.overview");
        if let Some(pid) = a.daemon.pid() {
            let _ = std::process::Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .status();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !a.pending.is_empty() && Instant::now() < deadline {
            a.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        a.pump();
    }),
];

pub fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

impl Drop for App {
    /// `--i18n-report <file>`: the keys that fell back to English or to the key itself.
    fn drop(&mut self) {
        if let Some(path) = flag(rune::extra_args(), "--i18n-report") {
            let _ = std::fs::write(path, crate::i18n::missing().join("\n") + "\n");
        }
    }
}

#[cfg(test)]
mod delivery_model;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Rune's window launch holds several by-value copies of `App` in single stack frames (about
    /// eight on macOS arm64 release builds). At 128 KB that took more than Windows' 1 MB main-thread
    /// stack and crashed the app before its first frame (#1009). A screen whose state grows past a
    /// few KB goes behind a `Box` in `App`, as the largest ones already do.
    #[test]
    fn app_stays_small() {
        let size = std::mem::size_of::<App>();
        assert!(
            size <= 32 * 1024,
            "App is {size} bytes; box the largest screen states (see the note above `settings`)"
        );
    }

    #[test]
    fn refresh_events_follow_parse_daemon_freshness_event() {
        let ev = |v: Value| is_book_refresh_event(&v);
        assert!(ev(
            json!({"kind": "ui.freshness.background", "schema_version": 1, "event": true, "data": {"completed": []}})
        ));
        assert!(ev(
            json!({"kind": "ui.freshness.worker", "schema_version": 1, "event": true, "data": {"status": "error"}})
        ));
        assert!(ev(
            json!({"kind": "ui.chain_analysis.watches.changed", "schema_version": 1, "event": true})
        ));
        // Progress, idle workers, request-bound or malformed records start nothing.
        assert!(!ev(
            json!({"kind": "ui.freshness.progress", "schema_version": 1, "event": true, "data": {}})
        ));
        assert!(!ev(
            json!({"kind": "ui.freshness.worker", "schema_version": 1, "event": true, "data": {"status": "idle"}})
        ));
        assert!(!ev(
            json!({"kind": "ui.freshness.background", "schema_version": 1, "event": true, "request_id": "x", "data": {}})
        ));
        assert!(!ev(
            json!({"kind": "ui.freshness.background", "event": true, "data": {}})
        ));
    }

    #[test]
    fn auth_required_becomes_an_error_reply() {
        let env = json!({"kind": "auth_required", "request_id": "r", "data": {"scope": "reveal_token", "label": "Re-enter it"}});
        let r = make_reply(
            "wallets.reveal_descriptor",
            "auth_required",
            env,
            Duration::ZERO,
        );
        assert_eq!(r.error.as_deref(), Some("Re-enter it"));
        assert_eq!(r.error_detail["code"], "auth_required");
        assert_eq!(r.error_detail["details"]["scope"], "reveal_token");
    }

    // ---- Session, ordering and refusal rules (review findings 2, 3, 6, 9) ----

    /// An app whose daemon can never start (unit tests have no data root): every write fails at
    /// once with a local error, and nothing of App::new's launch is pending.
    pub(crate) fn quiet_app() -> App {
        let mut app = App::new();
        app.daemon = Supervisor::new(Launch {
            data_root: None,
            explicit_root: false,
            bin_flag: None,
            binary: "kassiber".into(),
            env: Vec::new(),
        });
        app.pending.clear();
        app.meta.clear();
        app.parked.clear();
        app.local.clear();
        app.root_switch = None;
        app.busy = Busy::default();
        app.toasts.clear();
        app
    }

    #[test]
    fn reconnect_reasserts_the_lock_and_only_refreshes_an_open_book() {
        for locked in [true, false] {
            let mut a = quiet_app();
            a.sent.clear();
            a.onboarding.identity = Some(Default::default());
            let root = tempfile::tempdir().unwrap();
            let missing = root.path().join("missing-service");
            a.daemon = Supervisor::new(Launch {
                data_root: Some(root.path().to_owned()),
                explicit_root: true,
                bin_flag: Some(missing.clone()),
                binary: missing,
                env: vec![],
            });
            a.daemon_error = Some("unavailable".into());
            a.locked = locked;
            a.retry_service();
            a.retry_service();
            assert_eq!(a.sent.len(), 1);
            let request = if locked { "daemon.lock" } else { "status" };
            assert_eq!(a.sent[0].0, request);
            a.handle(1, Incoming::Ready(json!({"data": {}})));
            assert_eq!(a.sent.len(), if locked { 1 } else { 2 });
            assert!(a.sent.iter().all(|(kind, _)| kind == request));
            if !locked {
                assert!(a.cycle.mode == RefreshMode::ReadOnly);
            }
        }
    }

    /// Drops the answers waiting to be delivered (the quiet app's transport errors), so a test
    /// can answer the requests itself.
    pub(crate) fn drop_answers(app: &mut App) {
        app.local.clear();
    }

    /// A request as `send` registers it, without writing it anywhere.
    pub(crate) fn inject(app: &mut App, kind: &str, tag: &'static str) -> String {
        let id = app.daemon.alloc_id();
        app.register(&id, kind, tag, &Value::Null);
        id
    }

    pub(crate) fn inject_ticket(app: &mut App, kind: &str, tag: &'static str) -> (String, Ticket) {
        let id = inject(app, kind, tag);
        let ticket = Ticket(Arc::new(()));
        app.tickets.insert(id.clone(), Arc::downgrade(&ticket.0));
        (id, ticket)
    }

    pub(crate) fn answer(app: &mut App, id: &str, kind: &str, data: Value) {
        app.local.push_back((0, Incoming::Record { request_id: id.to_owned(), envelope: json!({"kind": kind, "schema_version": 1, "request_id": id, "data": data}) }));
    }

    pub(crate) fn answer_error(app: &mut App, id: &str, error: Value) {
        let env = json!({"kind": "error", "schema_version": 1, "request_id": id, "error": error});
        app.local.push_back((
            0,
            Incoming::Record {
                request_id: id.to_owned(),
                envelope: env,
            },
        ));
    }

    pub(crate) fn refuse(app: &mut App, id: &str, code: &str) {
        let env = json!({"kind": "error", "schema_version": 1, "request_id": id, "error": {"code": code, "message": "The active book changed before the requested input was supplied", "retryable": true}});
        app.local.push_back((
            0,
            Incoming::Record {
                request_id: id.to_owned(),
                envelope: env,
            },
        ));
    }

    fn in_app(app: &mut App) {
        app.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Book".into(),
            ..Default::default()
        });
        app.route = Route("/overview".into());
    }

    pub(super) fn business_demo_session() -> crate::demo::Session {
        crate::demo::Session {
            example: crate::demo::Example::Business,
            data_root: "/d/data".into(),
            state_root: "/d".into(),
            env: Vec::new(),
            providers_lost: false,
        }
    }

    #[test]
    fn a_whole_book_refresh_never_crosses_a_demo_switch() {
        for leaving in [false, true] {
            let mut app = quiet_app();
            in_app(&mut app);
            app.demo.active = leaving.then(business_demo_session);
            app.root_switch = Some(RootSwitch {
                done: None,
                deferred: Vec::new(),
            });
            app.refresh_book_from_title_bar(false);
            app.refresh_book_from_title_bar(true);
            app.refresh_book(false);
            assert!(app.root_switch.take().unwrap().deferred.is_empty());
            assert_eq!(app.cycle.phase, Phase::Idle);
            assert!(!app.busy.syncing && !app.shell.run.exchanges);
            assert!(app.toasts.is_empty());

            app.demo.active = (!leaving).then(business_demo_session);
            app.refresh_book_from_title_bar(false);
            assert_eq!(app.busy.syncing, leaving);
            assert_eq!(app.cycle.phase == Phase::StartRev, !leaving);
        }
    }

    #[test]
    fn business_demo_refresh_only_reloads_local_data() {
        for (title_bar, full) in [(true, false), (true, true), (false, false)] {
            let mut app = quiet_app();
            in_app(&mut app);
            app.demo.active = Some(business_demo_session());
            app.sent.clear();
            if title_bar {
                app.refresh_book_from_title_bar(full);
            } else {
                app.refresh_book(full);
            }
            assert!(!app.busy.syncing && !app.shell.run.exchanges);
            for _ in 0..6 {
                app.pump();
            }
            assert!(app.sent.iter().any(|(k, _)| k == "ui.overview.snapshot"));
            assert!(
                app.sent.iter().all(|(k, _)| kinds::is_read(k)),
                "{:?}",
                app.sent
            );
        }
    }

    /// Exchange APIs are contacted after a title-bar refresh only (docs/reference/privacy-and-security.md):
    /// the chart's, the menu's and a notification's Retry refresh never ask for an exchange.
    #[test]
    fn only_the_title_bar_refresh_reaches_exchanges() {
        let asked = |title_bar: bool| {
            let mut app = quiet_app();
            in_app(&mut app);
            if title_bar {
                app.refresh_book_from_title_bar(false);
            } else {
                app.refresh_book(false);
            }
            for _ in 0..6 {
                app.pump();
            }
            app.timings
                .iter()
                .map(|(kind, _)| kind.clone())
                .collect::<Vec<_>>()
        };
        let plain = asked(false);
        assert!(plain.iter().any(|k| k == "ui.freshness.run"), "{plain:?}");
        assert!(
            !plain
                .iter()
                .any(|k| k.starts_with("ui.connections.exchange")),
            "{plain:?}"
        );
        let title_bar = asked(true);
        assert!(
            title_bar
                .iter()
                .any(|k| k == "ui.connections.exchange.status"),
            "{title_bar:?}"
        );
    }

    #[test]
    fn a_panic_in_one_reply_leaves_the_rest_of_the_batch_answered() {
        let mut app = quiet_app();
        let bad = inject(&mut app, "ui.review.badges", "test.panic");
        let good = inject(&mut app, "ui.review.badges", "app.badges");
        answer(&mut app, &bad, "ui.review.badges", json!({}));
        answer(
            &mut app,
            &good,
            "ui.review.badges",
            json!({"quarantine": 2}),
        );
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.pump()));
        assert!(caught.is_err(), "the panic still reaches crash recovery");
        // The record after the panicking one was not dropped: the next pump answers it.
        assert!(app.pending.contains_key(&good));
        app.pump();
        assert!(app.pending.is_empty());
        assert!(app.read("ui.review.badges").is_some());
    }

    #[test]
    fn a_book_switch_starts_a_new_session() {
        let mut app = quiet_app();
        app.assistant.permission = crate::assistant::PermissionMode::Approval;
        in_app(&mut app);
        app.shell.journals_failed = Some((
            "journal run failed".into(),
            crate::shell::maint::JournalRetry::Automatic,
        ));
        crate::txdetail::open(&mut app, "tx-a", "details");
        app.pump();
        assert!(app.detail.open.is_some());
        app.shell.book = Some("root|w1|p1".into());
        app.shell.note("Synced", None, ToastTone::Success, 0.0);
        let session = app.session;
        // Book A's read is still in flight when the switch answers.
        let old = inject(&mut app, "ui.overview.snapshot", "app.overview");
        let sw = inject(&mut app, "ui.profiles.switch", "shell.switch_profile");
        answer(
            &mut app,
            &sw,
            "ui.profiles.switch",
            json!({"profile_id": "p2"}),
        );
        app.pump();
        assert!(app.session > session);
        assert_eq!(
            app.assistant.permission,
            crate::assistant::PermissionMode::Approval
        );
        assert!(
            app.detail.open.is_none(),
            "the docked detail (and its actions) closes"
        );
        assert!(
            app.shell.journals_failed.is_none(),
            "Retry has nothing of book A to retry"
        );
        assert!(
            app.shell.recent_here().next().is_none(),
            "book A's Recent entries stay with book A"
        );
        // Book A's answer arrives after the switch: dropped, never shown as book B's.
        answer(
            &mut app,
            &old,
            "ui.overview.snapshot",
            json!({"status": {"transaction_count": 99}}),
        );
        app.pump();
        assert!(app.read("ui.overview.snapshot").is_none());
        assert!(!matches!(app.overview, Load::Ready(_)));
        // Book A's entries come back with book A.
        app.shell.book = Some("root|w1|p1".into());
        assert_eq!(app.shell.recent_here().count(), 1);
    }

    #[test]
    fn figures_move_to_a_later_answer_but_not_to_the_first_of_a_book() {
        let mut app = quiet_app();
        in_app(&mut app);
        let answered = |app: &mut App| {
            let kind = "ui.overview.snapshot";
            let id = inject(app, kind, "app.overview");
            answer(app, &id, kind, json!({"status": {"transaction_count": 1}}));
            app.pump();
            std::mem::take(&mut app.figures_moved)
        };
        assert!(!answered(&mut app), "the page fills in");
        assert!(answered(&mut app), "what stands there changes");
        app.begin_book_session();
        assert!(!answered(&mut app), "another book's page fills in");
    }

    #[test]
    fn figures_rest_while_book_refreshes_land_close_together() {
        let mut app = quiet_app();
        in_app(&mut app);
        let kind = "ui.overview.snapshot";
        let mut refreshed = |at: f64| {
            app.clock = at;
            app.cycle = BookRefresh {
                phase: Phase::Refetch,
                mode: RefreshMode::ReadOnly,
                holding: true,
                ..Default::default()
            };
            let id = inject(&mut app, kind, "app.overview");
            answer(
                &mut app,
                &id,
                kind,
                json!({"status": {"transaction_count": 1}}),
            );
            app.pump();
            assert!(!app.figures_moved, "held until the whole refresh is there");
            app.release_cycle();
            std::mem::take(&mut app.figures_moved)
        };
        assert!(!refreshed(0.0), "the page fills in");
        assert!(refreshed(20.0), "a sync");
        assert!(refreshed(23.0), "its journals");
        assert!(!refreshed(26.0), "one more right away");
        assert!(!refreshed(29.0), "and another");
        assert!(refreshed(59.0), "calm again");
        assert!(refreshed(89.0), "a wallet's live updates");
    }

    #[test]
    fn requests_behind_the_lock_are_refused_quietly() {
        let mut app = quiet_app();
        in_app(&mut app);
        app.locked = true;
        app.send(
            "ui.logs.snapshot",
            json!({"after_id": 0}),
            "reports.diag.logs.snapshot",
        );
        app.send("ui.overview.snapshot", Value::Null, "app.overview");
        app.pump();
        // Every request got its answer (nothing waits forever), and no error toast shows.
        assert!(app.pending.is_empty());
        assert!(app.toasts.iter().all(|t| t.tone != ToastTone::Error));
        assert!(!app.reports.diag.logs.store.in_flight);
    }

    #[test]
    fn stale_context_reads_are_read_again_and_writes_re_read_without_an_error_toast() {
        let mut app = quiet_app();
        in_app(&mut app);
        let read = inject(&mut app, "ui.review.badges", "app.badges");
        refuse(&mut app, &read, "stale_context");
        app.pump();
        // Read again under a new id (the write itself fails here: tests have no daemon).
        assert!(!app.pending.contains_key(&read));
        let write = inject(&mut app, "ui.loans.mark", "txd.loan_mark");
        refuse(&mut app, &write, "stale_context");
        app.pump();
        assert!(
            app.toasts.iter().all(|t| t.tone != ToastTone::Error),
            "{:?}",
            app.toasts.iter().map(|t| &t.title).collect::<Vec<_>>()
        );
        // A real failure still shows.
        let other = inject(&mut app, "ui.loans.mark", "txd.loan_mark");
        refuse(&mut app, &other, "validation");
        app.pump();
        assert!(app.toasts.iter().any(|t| t.tone == ToastTone::Error));
    }

    #[test]
    fn book_bound_writes_carry_the_open_book() {
        let scope = json!({"workspace_id": "w", "profile_id": "p"});
        let args = scope_args("ui.loans.mark", json!({"transaction_id": "t"}), &scope);
        assert_eq!(args["expected_scope"], scope);
        let args = scope_args("ui.attachments.add", json!({"transaction_id": "t"}), &scope);
        assert_eq!(args["expected_scope"], scope);
        // A caller's own binding wins; reads, the book switch and an unknown book get none.
        let own = json!({"workspace_id": "w0", "profile_id": "p0"});
        assert_eq!(
            scope_args(
                "ui.transfers.unpair",
                json!({"expected_scope": own}),
                &scope
            )["expected_scope"],
            own
        );
        assert!(
            scope_args("ui.transactions.list", json!({}), &scope)
                .get("expected_scope")
                .is_none()
        );
        assert!(
            scope_args("ui.profiles.switch", json!({"profile_id": "p"}), &scope)
                .get("expected_scope")
                .is_none()
        );
        // A request naming another book (the Books page editing an inactive book) is not bound to
        // the open one; naming the open book still is.
        assert!(
            scope_args("ui.profiles.update", json!({"profile_id": "p2"}), &scope)
                .get("expected_scope")
                .is_none()
        );
        assert_eq!(
            scope_args("ui.profiles.update", json!({"profile_id": "p"}), &scope)["expected_scope"],
            scope
        );
        let unknown = json!({"workspace_id": null, "profile_id": null});
        assert!(
            scope_args("ui.loans.mark", json!({}), &unknown)
                .get("expected_scope")
                .is_none()
        );
        // `send` applies it from the open book's profiles read.
        let mut app = quiet_app();
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId": "w", "activeProfileId": "p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Duration::ZERO,
            },
        );
        assert_eq!(app.expected_scope(), scope);
    }

    #[test]
    fn history_never_reaches_a_guarded_page() {
        let mut app = quiet_app();
        in_app(&mut app);
        app.prefs.developer_tools = false;
        app.prefs.ai_features = false;
        for page in ["/logs", "/egress", "/activity", "/assistant"] {
            app.route = Route("/transactions".into());
            app.back = vec![Route(page.into())];
            app.go_back();
            assert_eq!(app.route.path(), "/overview", "Back to {page}");
            app.route = Route("/transactions".into());
            app.forward = vec![Route(page.into())];
            app.go_forward();
            assert_eq!(app.route.path(), "/overview", "Forward to {page}");
            app.route = Route("/transactions".into());
            app.navigate(page);
            assert_eq!(app.route.path(), "/overview", "navigate to {page}");
        }
        // With the switches on, the pages open.
        app.prefs.developer_tools = true;
        app.prefs.ai_features = true;
        app.navigate("/logs");
        assert_eq!(app.route.path(), "/logs");
        app.navigate("/assistant");
        assert!(crate::assistant::expanded(&app));
        app.go_back();
        assert!(!crate::assistant::expanded(&app));
        assert_eq!(app.route.path(), "/logs");
    }

    // ---- Toasts ----

    #[test]
    fn toasts_and_recent_never_hold_a_secret() {
        let mut app = quiet_app();
        app.shell.book = Some("b".into());
        let secret = format!("nsec1{}", "q".repeat(58));
        let title = format!("bad key {secret}");
        app.toast(ToastTone::Warning, &title, Some(secret.clone()), None);
        app.shell
            .note(&title, Some(secret.clone()), ToastTone::Warning, 0.0);
        let t = &app.toasts[0];
        let r = &app.shell.recent[0];
        for shown in [
            &t.title,
            t.body.as_ref().unwrap(),
            &r.title,
            r.body.as_ref().unwrap(),
        ] {
            assert!(!shown.contains(&secret), "{shown}");
        }
    }

    #[test]
    fn privacy_mode_withholds_toast_bodies_but_not_fixed_text() {
        let mut app = quiet_app();
        app.toast(
            ToastTone::Success,
            "Exported",
            Some("wages.pdf".into()),
            Some("t-a"),
        );
        let plain = ToastOptions {
            plain_body: true,
            ..Default::default()
        };
        app.toast_opts(
            ToastTone::Info,
            "Hint",
            Some("Fixed".into()),
            Some("t-b"),
            vec![],
            plain,
        );
        let shown = |app: &App| -> Vec<Option<String>> {
            app.toasts
                .iter()
                .map(|t| t.shown_body(&app.prefs))
                .collect()
        };
        assert_eq!(
            shown(&app),
            [Some("wages.pdf".into()), Some("Fixed".into())]
        );
        app.prefs.privacy = Privacy::HideAmounts;
        let withheld = crate::i18n::t("chrome:notifications.withheld");
        assert_eq!(shown(&app), [Some(withheld), Some("Fixed".into())]);
    }

    #[test]
    fn re_lock_preserves_rotation_for_this_book_only() {
        let mut app = quiet_app();
        app.locked = true;
        app.onboarding.identity = Some(Default::default());
        let mut id = inject(&mut app, "daemon.unlock", "app.unlock");
        for rotating in [true, false] {
            answer(
                &mut app,
                &id,
                "daemon.unlock",
                json!({"status":{
                    "database_encrypted": true, "security_key": true, "security_key_rotating": rotating
                }}),
            );
            app.pump();
            assert!(!app.locked);
            app.lock_session(false);
            assert!(app.lock.security_key);
            assert_eq!(app.lock.rotating, rotating);
            assert!(!app.lock.previous);
            app.lock.previous = true;
            app.lock.passphrase = rune::TextEdit::new("synthetic passphrase");
            app.submit_unlock();
            app.lock.factor = rune::TextEdit::new("1234");
            app.submit_unlock();
            let auth = &app.sent.last().unwrap().1["auth_response"];
            assert_eq!(auth.get("previous_registration").is_some(), rotating);
            drop_answers(&mut app);
            id = app
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == "app.unlock")
                .unwrap()
                .0
                .clone();
        }
    }

    #[test]
    fn interrupted_project_unlock_keeps_only_the_committed_launch_target() {
        let mut app = quiet_app();
        app.onboarding.approved = Default::default();
        app.onboarding.identity = Some(Default::default());
        app.settings.prefs.lock_on_sleep = true;
        app.encrypted = true;
        app.lock_session(false);
        app.lock.submitting = true;
        let project = json!({"id":"b","name":"Second","data_root":"/sets/b","encrypted":true});
        app.lock.pending_project = Some(project.clone());
        let select = inject(&mut app, "ui.projects.select", "app.unlock");
        crate::native::lifecycle::power(
            &mut app,
            rune::PowerEvent::WillSleep,
            &mut rune::Tx::default(),
        );
        drop_answers(&mut app);
        let lock = app
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "app.lock")
            .unwrap()
            .0
            .clone();
        let status = json!({
            "database_encrypted":true, "data_root":"/sets/b",
            "current_workspace":"private workspace", "current_profile":"private profile"
        });
        answer(
            &mut app,
            &select,
            "ui.projects.select",
            json!({"project":project,"status":status}),
        );
        answer(&mut app, &lock, "daemon.lock", json!({}));
        app.pump();

        assert!(app.locked && !app.lock.submitting);
        assert!(app.read("ui.projects.select").is_none() && app.read("status").is_none());
        let id = app.onboarding.identity.as_ref().unwrap();
        assert_eq!(id.project_alias.as_deref(), Some("Second"));
        assert!(id.name.is_empty() && id.profile.is_empty() && id.workspace.is_empty());
        assert!(app.encrypted);
        let unlock = inject(&mut app, "daemon.unlock", "app.unlock");
        answer(&mut app, &unlock, "daemon.unlock", json!({"status":status}));
        app.pump();
        assert!(!app.locked);
        let saved = crate::demo::persisted_book(&app).unwrap().resume();
        let root = app
            .onboarding
            .approved
            .by_key(saved.imported.as_deref().unwrap())
            .unwrap();
        assert_eq!(root.as_deref(), Some("/sets/b"));
        assert_eq!(
            app.daemon.data_root(),
            root.as_deref().map(std::path::Path::new)
        );
    }

    #[test]
    fn locking_forgets_recent() {
        let mut app = quiet_app();
        app.shell.book = Some("b".into());
        app.shell.note("Synced", None, ToastTone::Success, 0.0);
        app.lock_session(false);
        assert!(app.shell.recent.is_empty());
    }

    /// A "Donate sats" confirmation open when the app locks is gone after unlocking.
    #[test]
    fn locking_closes_the_donate_confirmation() {
        let mut app = quiet_app();
        app.shell.donate_confirm = true;
        app.lock_session(false);
        assert!(!app.shell.donate_confirm);
    }
}
