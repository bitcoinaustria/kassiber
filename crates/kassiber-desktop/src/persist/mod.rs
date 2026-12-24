//! What the app remembers between launches: the web's persisted `kb.ui` store (the fields the
//! Rune app has), the last page, and the window frame. One versioned, owner-only JSON file in
//! Tauri's app config directory (see `file`), never in the book, never logged.
//!
//! - Load once (`loaded`), tolerantly, through the schema migrations (`model::migrate`).
//! - `restore` applies it in `App::new`, before launch flags and scenes.
//! - `poll` compares what would be written with what was, and writes a change 0.4 s after it
//!   settles (debounced); closing the window, quitting and dropping the app write what is
//!   pending at once.
//! - Tooling runs keep nothing unless `KASSIBER_DESKTOP_PREFS_FILE` names a file.
//!
//! Left in their own canonical files (written by the daemon/CLI, read there): offline mode,
//! agent access and update checks (`KASSIBER_*_FILE`). Left out of the file because the web
//! keeps them out of `kb.ui` or the Rune app has no counterpart: see the field table in
//! `model.rs`'s docs and the pilot report.

pub mod file;
pub mod model;
pub mod window;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rune::Tx;
use serde_json::{Map, Value, json};

use crate::app::App;
use model::{Sort, UiPrefs};
use window::Frame;

/// How long a change settles before it is written.
const DEBOUNCE: f64 = 0.4;

/// The file as this launch found it.
struct Loaded {
    path: Option<PathBuf>,
    prefs: UiPrefs,
    window: Option<Frame>,
    rewrite: bool,
    read_only: bool,
}

fn loaded() -> &'static Loaded {
    static LOADED: OnceLock<Loaded> = OnceLock::new();
    LOADED.get_or_init(|| {
        let launch = crate::daemon::Launch::from_args(rune::extra_args());
        let path = file::location(launch.data_root.as_deref());
        let m = model::migrate(
            launch.data_root.as_deref(),
            path.as_deref().and_then(file::read),
        );
        // No usable file (first launch, or one that is corrupt): write a good one at once.
        let fresh = m.doc.get("schemaVersion").is_none();
        Loaded {
            prefs: UiPrefs::read(&m.doc),
            window: Frame::read(&m.doc["window"]),
            path,
            rewrite: m.rewrite || fresh,
            read_only: m.read_only,
        }
    })
}

/// Separate from debounced UI writes and always outside the book. The daemon
/// checks this same marker on every Pro operation.
pub fn pro_path() -> Option<PathBuf> {
    loaded()
        .path
        .as_ref()
        .map(|p| p.with_added_extension("experimental-pro"))
}

pub(crate) fn legacy_wallet_history_path(account: &str) -> Option<PathBuf> {
    if account.len() != 64 || !account.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(
        loaded()
            .path
            .as_ref()?
            .with_added_extension(format!("checks-{account}")),
    )
}

fn opted_in(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == 5)
        && std::fs::read(path).is_ok_and(|b| b == b"true\n")
}

#[cfg(feature = "pro")]
pub fn set_pro(app: &mut App, enabled: bool) {
    set_pro_at(app, enabled, pro_path());
}

#[cfg(feature = "pro")]
fn set_pro_at(app: &mut App, enabled: bool, path: Option<PathBuf>) {
    if app.locked || enabled == app.prefs.experimental_pro || crate::wallets::detail::pro_busy(app)
    {
        return;
    }
    if save_marker(app, enabled, path) {
        app.prefs.experimental_pro = enabled;
        crate::reports::diag::activity::transfer::prune(app);
        crate::wallets::detail::mode_changed(app);
        crate::txdetail::proposal_changed(app);
    }
}

#[cfg(feature = "pro")]
pub fn set_sync(app: &mut App, enabled: bool) {
    if !app.locked
        && save_marker(
            app,
            enabled,
            pro_path().map(|p| p.with_extension("experimental-sync")),
        )
    {
        app.prefs.experimental_sync = enabled;
        crate::reports::diag::activity::versions::close(app);
        crate::reports::diag::activity::transfer::prune(app);
    }
}

#[cfg(feature = "pro")]
pub fn set_sharing(app: &mut App, enabled: bool) {
    if !app.locked
        && !crate::wallets::detail::pro_busy(app)
        && save_marker(
            app,
            enabled,
            pro_path().map(|p| p.with_extension("experimental-sharing")),
        )
    {
        app.prefs.experimental_sharing = enabled;
        crate::reports::diag::activity::transfer::prune(app);
    }
}
#[cfg(feature = "pro")]
fn save_marker(app: &mut App, enabled: bool, path: Option<PathBuf>) -> bool {
    let saved = path.is_some_and(|p| file::write(&p, &json!(enabled)).is_ok());
    if !saved {
        app.toast(
            crate::app::ToastTone::Warning,
            &crate::i18n::t("settings:experimentalPro.failed"),
            None,
            None,
        );
    }
    saved
}

/// The saved frame for the window factory (see `window::run`).
pub fn launch_window() -> Option<Frame> {
    loaded().window
}

/// `app.persist`: the saver's state.
#[derive(Default)]
pub struct Store {
    path: Option<PathBuf>,
    read_only: bool,
    /// The book open now (`model::book_key` of the daemon's data root); it follows every root
    /// switch and book-set change, so a period is filed under the book it was chosen in.
    book: String,
    /// The demo was open at the last poll (leaving it brings the real book's period back).
    in_demo: bool,
    /// Per-book periods of every book, this one's updated as it changes.
    book_periods: std::collections::BTreeMap<String, String>,
    pinned_books: Arc<std::collections::BTreeSet<String>>,
    demo_pins: std::collections::BTreeSet<String>,
    /// The chart's and the table's period as last seen (the web keeps one shared value; Rune
    /// has one per screen, so the one changed last is the book's).
    seen_periods: Option<(String, String)>,
    window: Option<Frame>,
    /// Last restored or submitted document.
    written: Option<Arc<Document>>,
    pending: Option<(Document, f64)>,
    /// At most one atomic replacement in flight.
    writing: Option<std::thread::JoinHandle<bool>>,
    failed: bool,
    /// A `--scene` run: the scene's state is synthetic, so the first poll takes it as saved
    /// instead of writing it (a later change, from a script, is saved as usual). Without this a
    /// scene's theme, language or layout leaked into every scene run after it.
    adopt_first: bool,
}

/// `App::new`: applies the saved preferences (before launch flags and scenes override them).
pub fn restore(app: &mut App) {
    restore_loaded(app, loaded());
}

fn restore_loaded(app: &mut App, l: &Loaded) {
    let book = model::book_key(app.launch.data_root.as_deref());
    let p = &l.prefs;
    app.prefs.experimental_sync = cfg!(feature = "pro")
        && pro_path().is_some_and(|p| opted_in(&p.with_extension("experimental-sync")));
    app.prefs.experimental_sharing = cfg!(feature = "pro")
        && pro_path().is_some_and(|p| opted_in(&p.with_extension("experimental-sharing")));
    app.prefs.experimental_pro = cfg!(feature = "pro") && pro_path().is_some_and(|p| opted_in(&p));
    apply(app, p);
    app.prefs.wallet_options = p.wallet_options.clone();
    if let Some(period) = p.book_periods.get(&book) {
        apply_period(app, period);
    }
    if let Some(route) = p.last_route.as_deref().filter(|r| restorable(app, r)) {
        app.navigate(route);
        app.back.clear();
    }
    let mut store = Store::default();
    store.path = l.path.clone();
    store.read_only = l.read_only;
    store.book = book;
    store.book_periods = p.book_periods.clone();
    store.pinned_books = p.pinned_books.clone();
    store.window = l.window;
    store.adopt_first = std::env::args().any(|a| a == "--scene");
    // What the file holds, normalized: a later state that differs is written (a migrated or
    // missing file at once).
    if !l.rewrite {
        store.written = Some(Arc::new(Document {
            // An omitted table keeps its default. Explicit null can mean unsorted.
            prefs: UiPrefs {
                table_sorts: capture_sorts(app),
                ..p.clone()
            },
            window: l.window,
        }));
    }
    // A launch that can remember counts toward the one-time star hint (after `written`, so the
    // new count is saved). Tooling runs and tests have no file and never count.
    if l.path.is_some() && !l.read_only {
        crate::star::count_launch(app);
    }
    app.persist = store;
}

/// Whether a saved page can open at launch: a page some area renders, not gated behind
/// developer tools or the assistant switch, and not a redirect or the Settings page.
pub fn restorable(app: &App, route: &str) -> bool {
    let dev = app.prefs.developer_tools;
    if !dev
        && (crate::shell::DEV_LOCKED.contains(&route) || crate::shell::DEV_HIDDEN.contains(&route))
    {
        return false;
    }
    if route == "/assistant" && !app.prefs.ai_features {
        return false;
    }
    matches!(route, "/overview" | "/transactions")
        || crate::wallets::owns(route)
        || crate::review::owns(route)
        || crate::reports::owns(route)
        || crate::assistant::owns(route)
        || crate::custody::owns(route)
        || crate::provenance::owns(route)
}

/// Writes the saved preferences into the app's state.
fn apply(app: &mut App, p: &UiPrefs) {
    // The identity first: the saved page is only reachable with one.
    app.onboarding.identity = p.launch_book.as_ref().map(|book| book.resume());
    app.onboarding.first_sync_done = p.first_sync_done.clone();
    app.secrets.asked = crate::secrets::BookSet::from_keys(p.touch_id_asked.clone());
    app.secrets.saved = crate::secrets::BookSet::from_keys(p.touch_id_saved.clone());
    let a = &mut app.prefs;
    a.lang = p.lang;
    a.currency = p.currency;
    a.theme = p.theme;
    a.privacy = p.privacy;
    a.hide_on_unlock = p.hide_on_unlock;
    a.scale = p.scale;
    a.nav_collapsed = p.nav_collapsed;
    a.wallet_key_exposure = p.wallet_key_exposure;
    a.developer_tools = p.developer_tools;
    a.ai_features = p.ai_features;
    a.alpha_visible = p.alpha_visible;
    a.right_panel_open = p.right_panel_open;
    let s = &mut app.settings.prefs;
    s.clear_clipboard = p.clear_clipboard;
    s.desktop_notifications = p.desktop_notifications;
    s.hide_on_screen_share = p.hide_on_screen_share;
    s.exclude_unencrypted_backups = p.exclude_unencrypted_backups;
    s.explorer_fallbacks_allowed = p.explorer_fallbacks_allowed;
    s.auto_lock = p.lock.auto_lock;
    s.idle_minutes = p.lock.idle_minutes;
    s.require_on_launch = p.lock.require_on_launch;
    s.lock_on_close = p.lock.lock_on_close;
    s.closed_bar = p.closed_bar;
    s.dock_position = p.dock_position;
    s.permission_mode = p.permission_mode;
    s.agent_host = p.agent_host;
    s.tool_profiles = p
        .tool_profiles
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    app.detail.width = p.side_panel_width;
    app.assistant.tab_open = p.assistant_panel_open;
    app.assistant.selection = p.model_selection.clone();
    app.assistant.selection_row = p.model_selection.as_ref().and_then(|(name, _)| {
        let (kind, base_url) = p.model_selection_row.clone()?;
        Some(crate::assistant::model::RowId {
            name: name.clone(),
            kind,
            base_url,
        })
    });
    // Checked against the open book's rows once they arrive (`picker::carry_selection`).
    app.assistant.selection_settled = false;
    app.assistant.picker.favorites = p.model_favorites.clone();
    // A new chat starts in the default mode (`assistantDefaultPermissionMode`).
    if let Some(m) = crate::assistant::PermissionMode::ALL
        .into_iter()
        .find(|m| m.id() == p.permission_mode)
    {
        app.assistant.permission = m;
    }
    app.assistant.chat_modes = p
        .chat_modes
        .iter()
        .filter_map(|(id, m)| {
            Some((
                id.clone(),
                crate::assistant::PermissionMode::ALL
                    .into_iter()
                    .find(|x| x.id() == *m)?,
            ))
        })
        .collect();
    for (table, sort) in &p.table_sorts {
        apply_sort(app, table, sort.as_ref());
    }
    app.chart.lens = p.chart_lens;
    app.chart.vis = p.chart_series;
    app.ov.holdings = p.holdings_view.clone();
    app.ov.layout = p.overview_layout.clone();
    app.star.prompt = p.star_prompt.clone();
}

fn apply_sort(app: &mut App, table: &str, sort: Option<&Sort>) {
    use crate::transactions::model::{Dir, SortKey as TxKey};
    use crate::wallets::list::SortKey as WKey;
    match table {
        "transactions" => {
            app.txs.filters.sort = sort.map(|s| {
                let key = if s.key == "amount" {
                    TxKey::Amount
                } else {
                    TxKey::Date
                };
                (key, if s.desc { Dir::Desc } else { Dir::Asc })
            });
        }
        "wallets" => {
            app.wallets.list.sort = sort.and_then(|s| {
                let key = match s.key.as_str() {
                    "label" => WKey::Label,
                    "kind" => WKey::Kind,
                    "transactions" => WKey::Transactions,
                    "coverage" => WKey::Coverage,
                    "taxFree" => WKey::TaxFree,
                    "balance" => WKey::Balance,
                    _ => return None,
                };
                Some((key, !s.desc))
            });
        }
        // The journal entries worklist (`ReviewDataTable`, table id "review"): date only; an
        // unsorted record falls back to its default (newest first).
        "review" => app.reports.ledger.journals.table.desc = sort.is_none_or(|s| s.desc),
        _ => {}
    }
}

fn apply_period(app: &mut App, key: &str) {
    use crate::chart::Period as C;
    use crate::transactions::model::{Period as T, Range};
    let Some(t) = T::parse(key) else { return };
    app.txs.period = t;
    app.chart.set_period(match t {
        T::Auto => C::Auto,
        T::Year(y) => C::Year(y),
        T::Range(Range::D30) => C::D30,
        T::Range(Range::Ytd) => C::Ytd,
        T::Range(Range::Y1) => C::Y1,
        T::Range(Range::Y4) => C::Y4,
        T::Range(Range::Y10) => C::Y10,
        T::Range(Range::All) => C::All,
    });
}

fn capture_sorts(app: &App) -> std::collections::BTreeMap<&'static str, Option<Sort>> {
    use crate::transactions::model::{Dir, SortKey as TxKey};
    use crate::wallets::list::SortKey as WKey;
    let mut table_sorts = std::collections::BTreeMap::new();
    table_sorts.insert(
        "transactions",
        app.txs.filters.sort.map(|(k, d)| Sort {
            key: if k == TxKey::Amount { "amount" } else { "date" }.into(),
            desc: d == Dir::Desc,
        }),
    );
    table_sorts.insert(
        "wallets",
        app.wallets.list.sort.map(|(k, asc)| Sort {
            key: match k {
                WKey::Label => "label",
                WKey::Kind => "kind",
                WKey::Transactions => "transactions",
                WKey::Coverage => "coverage",
                WKey::TaxFree => "taxFree",
                WKey::Balance => "balance",
            }
            .into(),
            desc: !asc,
        }),
    );
    table_sorts.insert(
        "review",
        Some(Sort {
            key: "date".into(),
            desc: app.reports.ledger.journals.table.desc,
        }),
    );
    table_sorts
}

fn chart_period_key(app: &App) -> String {
    use crate::chart::Period as C;
    match app.chart.period {
        C::Auto => "auto".into(),
        C::D30 => "30days".into(),
        C::Ytd => "ytd".into(),
        C::Y1 => "1year".into(),
        C::Y4 => "4years".into(),
        C::Y10 => "10years".into(),
        C::All => "all".into(),
        C::Year(y) => y.to_string(),
    }
}

/// The app's state as the preferences to write.
fn capture(app: &App, store: &mut Store) -> UiPrefs {
    let a = &app.prefs;
    let s = &app.settings.prefs;
    // The book's period: whichever of the two screens changed it last. The demo is never
    // remembered, its period neither.
    let now = (chart_period_key(app), app.txs.period.param());
    match &store.seen_periods {
        None => {}
        Some(_) if app.demo.active.is_some() => {}
        Some((chart, table)) => {
            let changed = if &now.1 != table {
                Some(now.1.clone())
            } else if &now.0 != chart {
                Some(now.0.clone())
            } else {
                None
            };
            if let Some(p) = changed.and_then(|p| model::normalize_period(&p)) {
                store.book_periods.insert(store.book.clone(), p);
                while store.book_periods.len() > model::MAX_BOOKS {
                    let other = store
                        .book_periods
                        .keys()
                        .find(|k| **k != store.book)
                        .cloned();
                    match other {
                        Some(k) => store.book_periods.remove(&k),
                        None => break,
                    };
                }
            }
        }
    }
    store.seen_periods = Some(now);
    let table_sorts = capture_sorts(app);
    let selection = crate::demo::persisted_selection(app);
    UiPrefs {
        lang: a.lang,
        currency: a.currency,
        theme: a.theme,
        privacy: crate::osleaks::screen::saved_privacy(a.privacy),
        hide_on_unlock: a.hide_on_unlock,
        clear_clipboard: s.clear_clipboard,
        desktop_notifications: s.desktop_notifications,
        hide_on_screen_share: s.hide_on_screen_share,
        exclude_unencrypted_backups: s.exclude_unencrypted_backups,
        scale: ((f64::from(a.scale) * 100.0).round() / 100.0) as f32,
        explorer_fallbacks_allowed: s.explorer_fallbacks_allowed,
        lock: model::LockPolicy {
            auto_lock: s.auto_lock,
            idle_minutes: s.idle_minutes.clamp(1, 1440),
            require_on_launch: s.require_on_launch,
            lock_on_close: s.lock_on_close,
        },
        ai_features: a.ai_features,
        developer_tools: a.developer_tools,
        alpha_visible: a.alpha_visible,
        nav_collapsed: a.nav_collapsed,
        wallet_key_exposure: a.wallet_key_exposure,
        model_selection: selection.clone().map(|(p, m, _)| (p, m)),
        model_selection_row: selection.and_then(|(_, _, row)| {
            let r = row?;
            Some((r.kind, r.base_url))
        }),
        model_favorites: app.assistant.picker.favorites.clone(),
        dock_position: s.dock_position,
        closed_bar: s.closed_bar,
        assistant_panel_open: app.assistant.tab_open,
        right_panel_open: a.right_panel_open,
        side_panel_width: app
            .detail
            .width
            .clamp(model::SIDE_PANEL_MIN_WIDTH, model::SIDE_PANEL_MAX_WIDTH)
            .round(),
        permission_mode: s.permission_mode,
        agent_host: s.agent_host,
        tool_profiles: s
            .tool_profiles
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        chat_modes: app
            .assistant
            .chat_modes
            .iter()
            .map(|(k, m)| (k.clone(), m.id()))
            .take(model::MAX_CHAT_MODES)
            .collect(),
        book_periods: store.book_periods.clone(),
        wallet_options: a.wallet_options.clone(),
        pinned_books: store.pinned_books.clone(),
        table_sorts,
        chart_lens: app.chart.lens,
        chart_series: app.chart.vis,
        holdings_view: app.ov.holdings.clone(),
        overview_layout: app.ov.layout.clone(),
        // The demo book is never remembered (`crate::demo`): the real book's route and launch target
        // stay while it is open.
        last_route: model::route_root(&crate::demo::persisted_route(app))
            .filter(|r| restorable(app, r)),
        launch_book: crate::demo::persisted_book(app),
        touch_id_asked: app.secrets.asked.keys().to_vec(),
        touch_id_saved: app.secrets.saved.keys().to_vec(),
        first_sync_done: {
            let mut m = app.onboarding.first_sync_done.clone();
            while m.len() > model::MAX_BOOKS {
                let Some(k) = m.keys().next().cloned() else {
                    break;
                };
                m.remove(&k);
            }
            m
        },
        star_prompt: app.star.prompt.clone(),
    }
}

/// Comparing typed preferences avoids rebuilding a JSON tree on every animation tick.
/// Only saves need to serialize them.
#[derive(PartialEq)]
struct Document {
    prefs: UiPrefs,
    window: Option<Frame>,
}

impl Document {
    fn write(&self, path: &std::path::Path) -> bool {
        let mut doc = Map::new();
        doc.insert("schemaVersion".into(), json!(model::SCHEMA_VERSION));
        self.prefs.write(&mut doc);
        if let Some(f) = self.window {
            doc.insert("window".into(), f.write());
        }
        file::write(path, &Value::Object(doc)).is_ok()
    }
}

fn document(app: &App, store: &mut Store, clock: Option<f64>) -> Document {
    let prefs = capture(app, store);
    store.window = window::sample(store.window, clock).or(store.window);
    Document {
        prefs,
        window: store.window,
    }
}

impl UiPrefs {
    /// An unexpected stop after a settled edit must not restore an older policy.
    fn policy_changed(&self, old: &Self) -> bool {
        self.lock != old.lock
            || self.permission_mode != old.permission_mode
            || self.chat_modes != old.chat_modes
            || self.tool_profiles != old.tool_profiles
            || self.explorer_fallbacks_allowed != old.explorer_fallbacks_allowed
            || self.privacy != old.privacy
            || self.hide_on_unlock != old.hide_on_unlock
            || self.hide_on_screen_share != old.hide_on_screen_share
            || self.clear_clipboard != old.clear_clipboard
            || self.exclude_unencrypted_backups != old.exclude_unencrypted_backups
            || self.desktop_notifications != old.desktop_notifications
    }
}

impl Store {
    fn finish_write(&mut self) {
        if let Some(task) = self.writing.take() {
            self.failed = !task.join().unwrap_or(false);
        }
    }

    /// The caller retains the newest pending document while a slow disk catches up.
    fn submit(&mut self, doc: Document) {
        let Some(path) = self.path.clone() else {
            return;
        };
        debug_assert!(self.writing.is_none());
        let doc = Arc::new(doc);
        let work = Arc::clone(&doc);
        match std::thread::Builder::new()
            .name("preferences".into())
            .spawn(move || work.write(&path))
        {
            Ok(task) => self.writing = Some(task),
            Err(_) => self.failed = !doc.write(self.path.as_deref().unwrap()),
        }
        self.written = Some(doc);
        self.pending = None;
    }

    /// Close and quit are barriers. An older write must never land after this one,
    /// even if the user reverted an edit just before closing.
    fn flush_latest(&mut self, doc: Document) {
        self.finish_write();
        self.pending = None;
        if let Some(path) = self.path.as_deref()
            && (self.failed || self.written.as_deref() != Some(&doc))
        {
            self.failed = !doc.write(path);
            self.written = Some(Arc::new(doc));
        }
    }
}

/// Every frame: notice changes and write them once they settle.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut store = std::mem::take(&mut app.persist);
    follow_book(app, &mut store);
    if store.path.is_none() || store.read_only {
        app.persist = store;
        return false;
    }
    if store
        .writing
        .as_ref()
        .is_some_and(std::thread::JoinHandle::is_finished)
    {
        store.finish_write();
    }
    let doc = document(app, &mut store, Some(app.clock));
    if std::mem::take(&mut store.adopt_first) {
        store.written = Some(Arc::new(doc));
        store.pending = None;
    } else if store.written.as_deref() == Some(&doc) {
        store.pending = None;
    } else if let Some(previous) = store.written.as_deref() {
        let due = match &store.pending {
            Some((pending, due)) if *pending == doc => *due,
            _ => app.clock + DEBOUNCE,
        };
        if app.clock >= due && doc.prefs.policy_changed(&previous.prefs) {
            store.flush_latest(doc);
        } else if app.clock >= due && store.writing.is_none() {
            store.submit(doc);
        } else {
            store.pending = Some((doc, due));
            tx.wake_after(Duration::from_secs_f64((due - app.clock).max(0.02)));
        }
    } else {
        store.submit(doc);
    }
    app.persist = store;
    false
}

pub(crate) fn book_pinned(app: &App, profile: &str) -> bool {
    let pins = if app.demo.active.is_some() {
        &app.persist.demo_pins
    } else {
        &*app.persist.pinned_books
    };
    !pins.is_empty() && pins.contains(&model::pin_key(app.daemon.data_root(), profile))
}

pub(crate) fn set_book_pinned(app: &mut App, profile: &str, pinned: bool) {
    let key = model::pin_key(app.daemon.data_root(), profile);
    let pins = if app.demo.active.is_some() {
        &mut app.persist.demo_pins
    } else {
        Arc::make_mut(&mut app.persist.pinned_books)
    };
    if pinned {
        pins.insert(key);
    } else {
        pins.remove(&key);
    }
}

/// The open book changed (an imported book opened after launch, the demo, a book set picked
/// from the menu): its remembered period applies, and later changes are filed under it.
pub(crate) fn follow_book(app: &mut App, store: &mut Store) {
    if app.demo.active.is_some() {
        store.in_demo = true;
        return;
    }
    let key = model::book_key(app.daemon.launch.data_root.as_deref());
    let left_demo = std::mem::take(&mut store.in_demo);
    if left_demo {
        store.demo_pins.clear();
    }
    if key == store.book && !left_demo {
        return;
    }
    store.book = key;
    if let Some(period) = store.book_periods.get(&store.book).cloned() {
        apply_period(app, &period);
    }
    // What the screens show now is the new book's starting point, not a change to save.
    store.seen_periods = None;
}

/// Record the requested network preference immediately so a failed
/// revocation cannot look like a successful persistent change.
pub(crate) fn save_wallet_options(app: &mut App) -> bool {
    if app.persist.read_only || app.persist.path.is_none() {
        return cfg!(test) && app.persist.path.is_none();
    }
    let mut store = std::mem::take(&mut app.persist);
    let doc = document(app, &mut store, None);
    // An older background write must never restore a revoked permission.
    store.flush_latest(doc);
    let saved = !store.failed;
    app.persist = store;
    saved
}

/// Writes whatever changed, now (window close, quit).
pub fn flush(app: &mut App) {
    if app.persist.path.is_none() || app.persist.read_only {
        return;
    }
    let mut store = std::mem::take(&mut app.persist);
    let doc = document(app, &mut store, None);
    store.flush_latest(doc);
    app.persist = store;
}

/// `App::on_close`.
pub fn on_close(app: &mut App, _: &mut Tx) {
    flush(app);
}

/// `App::on_quit`.
pub fn on_quit(app: &mut App, _: &mut Tx) {
    flush(app);
    crate::osleaks::on_quit();
}

impl Drop for Store {
    /// A run that ends without a close or quit (a headless script) still keeps its last
    /// settled change, retrying a failed background save once synchronously.
    fn drop(&mut self) {
        if self.read_only {
            return;
        }
        if let Some((doc, _)) = self.pending.take() {
            self.flush_latest(doc);
        } else {
            self.finish_write();
            if self.failed
                && let (Some(path), Some(doc)) = (self.path.as_deref(), self.written.as_deref())
            {
                self.failed = !doc.write(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "pro")]
    #[test]
    fn pro_is_opt_in_atomic_and_independent_of_book_or_ui_writes() {
        let path = file::temp_dir("pro-mode").join("mode");
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        assert!(!a.prefs.experimental_pro && !opted_in(&path));
        set_pro_at(&mut a, true, None);
        assert!(!a.prefs.experimental_pro);
        set_pro_at(&mut a, true, Some(path.clone()));
        assert!(a.prefs.experimental_pro && opted_in(&path));
        set_pro_at(&mut a, false, None);
        assert!(a.prefs.experimental_pro && opted_in(&path));
        set_pro_at(&mut a, false, Some(path.clone()));
        assert!(!a.prefs.experimental_pro && !opted_in(&path));
        a.locked = true;
        set_pro_at(&mut a, true, Some(path.clone()));
        assert!(!opted_in(&path));
        std::fs::write(&path, "true\nextra").unwrap();
        assert!(!opted_in(&path));
    }

    #[test]
    fn frames_keep_only_the_latest_edit_while_disk_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut app = crate::app::tests::quiet_app();
        let mut store = Store::default();
        store.path = Some(path.clone());
        app.prefs.lang = crate::i18n::Lang::En;
        store.written = Some(Arc::new(document(&app, &mut store, None)));
        let (resume, wait) = std::sync::mpsc::channel();
        store.writing = Some(std::thread::spawn(move || {
            wait.recv_timeout(Duration::from_secs(5)).is_ok()
        }));
        app.persist = store;
        app.prefs.lang = crate::i18n::Lang::De;
        let mut tx = Tx::default();
        poll(&mut app, &mut tx);
        app.clock += DEBOUNCE + 1.0;
        poll(&mut app, &mut tx);
        assert!(app.persist.pending.is_some());
        assert!(!path.exists());
        app.prefs.nav_collapsed = !app.prefs.nav_collapsed;
        poll(&mut app, &mut tx);
        resume.send(()).unwrap();
        app.persist.finish_write();
        app.clock += DEBOUNCE + 1.0;
        poll(&mut app, &mut tx);
        assert!(app.persist.pending.is_none());
        app.persist.finish_write();
        let saved = UiPrefs::read(&file::read(&path).unwrap());
        assert_eq!(saved.lang, crate::i18n::Lang::De);
        assert_eq!(saved.nav_collapsed, app.prefs.nav_collapsed);
    }

    #[test]
    fn wallet_revocation_survives_an_earlier_background_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut app = crate::app::tests::quiet_app();
        let mut store = Store::default();
        store.path = Some(path.clone());
        app.prefs
            .wallet_options
            .insert("a".repeat(64), "unlock".into());
        let old = document(&app, &mut store, None);
        store.submit(old);
        app.persist = store;
        app.prefs.wallet_options.clear();
        assert!(save_wallet_options(&mut app));
        assert!(app.persist.writing.is_none());
        assert!(
            file::read(&path).unwrap()["ui"]
                .get("walletOptions")
                .is_none()
        );
    }

    #[test]
    fn closing_serializes_after_background_save_and_cancels_reverted_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut app = crate::app::tests::quiet_app();
        let mut store = Store::default();
        store.path = Some(path.clone());
        app.prefs.lang = crate::i18n::Lang::En;
        let old = document(&app, &mut store, None);
        store.submit(old);
        app.prefs.lang = crate::i18n::Lang::De;
        let latest = document(&app, &mut store, None);
        store.flush_latest(latest);
        app.prefs.lang = crate::i18n::Lang::En;
        store.pending = Some((document(&app, &mut store, None), 10.0));
        app.prefs.lang = crate::i18n::Lang::De;
        app.persist = store;
        flush(&mut app);
        drop(app);
        assert_eq!(
            UiPrefs::read(&file::read(&path).unwrap()).lang,
            crate::i18n::Lang::De
        );
    }

    fn book_rows(
        rows: serde_json::Value,
    ) -> crate::app::Load<Vec<crate::assistant::model::Provider>> {
        crate::app::Load::Ready(crate::assistant::model::Provider::parse_list(
            &serde_json::json!({ "providers": rows }),
        ))
    }

    fn launched_with(selection: serde_json::Value) -> App {
        let doc =
            serde_json::json!({"schemaVersion": 1, "ui": {"assistantModelSelection": selection}});
        let mut app = crate::app::tests::quiet_app();
        apply(&mut app, &UiPrefs::read(&doc));
        app
    }

    fn sel(app: &App) -> Option<(&str, &str)> {
        app.assistant
            .selection
            .as_ref()
            .map(|(p, m)| (p.as_str(), m.as_str()))
    }

    /// The model choice is saved with the row it was made on (kind and endpoint) and, after a
    /// restart, holds only on that row: a same-named row at another endpoint or of another
    /// kind does not take it, and the book's default does.
    #[test]
    fn a_restart_keeps_the_choice_bound_to_its_row() {
        let saved = serde_json::json!({"provider": "work", "model": "m",
            "kind": "remote", "baseUrl": "https://a.example/v1"});
        let ollama = serde_json::json!({"name": "ollama", "base_url": "http://localhost:11434/v1",
            "kind": "local", "enabled": true, "is_default": true, "default_model": "llama"});
        let work = |url: &str, kind: &str| {
            serde_json::json!({"name": "work", "base_url": url, "kind": kind, "enabled": true,
                "acknowledged_at": "2026-12-01T00:00:00Z"})
        };
        for (row, kept) in [
            (work("https://a.example/v1", "remote"), true),
            (work("https://b.example/v1", "remote"), false),
            (work("https://a.example/v1", "tee"), false),
            (work("codex-cli://default", "remote"), false),
        ] {
            let mut app = launched_with(saved.clone());
            app.assistant.providers = book_rows(serde_json::json!([ollama.clone(), row.clone()]));
            crate::assistant::picker::poll(&mut app, &mut rune::Tx::default());
            let want = if kept {
                ("work", "m")
            } else {
                ("ollama", "llama")
            };
            assert_eq!(sel(&app), Some(want), "{row}");
        }
        // Saved again with its row.
        let app = launched_with(saved);
        let p = capture(&app, &mut Store::default());
        assert_eq!(
            p.model_selection_row,
            Some(("remote".into(), "https://a.example/v1".into()))
        );
    }

    /// A choice saved by a build that kept only the name (no kind or endpoint) is read without
    /// a row: a server that happens to be called `codex` never takes a Codex model, while this
    /// book's Codex app does.
    #[test]
    fn a_choice_saved_without_its_row_never_lands_on_a_server_by_name() {
        let saved = serde_json::json!({"provider": "codex", "model": "gpt-6.2-sol"});
        let server = serde_json::json!({"name": "codex", "base_url": "https://llm.example.net/v1",
            "kind": "remote", "enabled": true, "acknowledged_at": "2026-12-01T00:00:00Z"});
        let mut app = launched_with(saved.clone());
        assert_eq!(app.assistant.selection_row, None);
        app.assistant.providers = book_rows(serde_json::json!([server.clone()]));
        crate::assistant::picker::poll(&mut app, &mut rune::Tx::default());
        assert_eq!(sel(&app), None);
        let app_row = serde_json::json!({"name": "codex-cli", "base_url": "codex-cli://default",
            "kind": "remote", "enabled": true, "acknowledged_at": "2026-12-01T00:00:00Z"});
        let mut app = launched_with(saved);
        app.assistant.providers = book_rows(serde_json::json!([server, app_row]));
        crate::assistant::picker::poll(&mut app, &mut rune::Tx::default());
        assert_eq!(sel(&app), Some(("codex-cli", "gpt-6.2-sol")));
    }

    #[test]
    fn an_upgrade_scrubs_identity_on_disk_before_unlock_and_preserves_the_target() {
        use crate::app::tests::{answer, inject, quiet_app};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let key = model::book_key(Some(&dir.path().join("book")));
        let mut app = quiet_app();
        file::write(&path, &json!({
            "schemaVersion": 1, "lastRoute": "/transactions",
            "ui": {
                "identity": {
                    "name":"PrivateLabel", "workspace":"PersonalGroup", "profile":"PrivateLabel",
                    "databaseMode":"sqlcipher", "country":"AT", "taxCountry":"at",
                    "taxLongTermDays":365, "gainsAlgorithm":"MOVING_AVERAGE_AT", "fiatCurrency":"EUR",
                    "importedProject":{"bookKey":key}, "backendSetupMode":"custom"
                },
                "touchIdSaved":[key], "firstSyncDone":{(key.clone()):true,"id:PersonalGroup/PrivateLabel":true}
            }
        })).unwrap();
        let m = model::migrate(None, file::read(&path));
        assert!(m.rewrite);
        restore_loaded(
            &mut app,
            &Loaded {
                prefs: UiPrefs::read(&m.doc),
                path: Some(path.clone()),
                window: None,
                rewrite: m.rewrite,
                read_only: m.read_only,
            },
        );
        assert_eq!(app.route.path(), "/transactions");
        assert!(!crate::onboarding::is_first_sync(&app));
        let id = app.onboarding.identity.as_ref().unwrap();
        assert_eq!(id.imported.as_ref(), Some(&key));
        assert!(id.is_encrypted());
        assert_eq!(id.backend_setup_mode.as_deref(), Some("custom"));
        assert!(id.workspace.is_empty() && id.tax_country.is_none());
        let request = inject(&mut app, "ui.overview.snapshot", "app.overview");
        answer(
            &mut app,
            &request,
            "auth_required",
            json!({"scope": "unlock_database"}),
        );
        app.pump();
        assert!(app.locked && app.passphrase_required());
        flush(&mut app);
        let doc = file::read(&path).unwrap();
        assert_eq!(doc["schemaVersion"], model::SCHEMA_VERSION);
        assert_eq!(doc["ui"]["touchIdSaved"], json!([key]));
        assert_eq!(doc["ui"]["launchBook"]["target"], key);
        assert!(doc["ui"].get("identity").is_none());
        for secret in [
            "PrivateLabel",
            "PersonalGroup",
            "taxCountry",
            "taxLongTermDays",
            "fiatCurrency",
            "gainsAlgorithm",
            "MOVING_AVERAGE_AT",
        ] {
            assert!(!doc.to_string().contains(secret));
        }
        let reloaded = UiPrefs::read(&doc);
        assert_eq!(reloaded.launch_book, crate::demo::persisted_book(&app));
        assert_eq!(reloaded.first_sync_done.len(), 1);
    }

    #[test]
    fn partial_table_preferences_keep_defaults_without_scheduling_a_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut app = crate::app::tests::quiet_app();
        let mut prefs = capture(&app, &mut Store::default());
        prefs.table_sorts =
            UiPrefs::read(&json!({"ui":{"tableSorts":{"transactions":null}}})).table_sorts;
        let loaded = Loaded {
            prefs,
            path: None,
            window: None,
            rewrite: false,
            read_only: false,
        };
        restore_loaded(&mut app, &loaded);
        assert!(app.txs.filters.sort.is_none());
        assert!(app.wallets.list.sort.is_some());
        app.persist.path = Some(path.clone());
        let mut tx = Tx::default();
        app.prefs.scale += 0.000_000_1;
        poll(&mut app, &mut tx);
        assert!(app.persist.pending.is_none());
        flush(&mut app);
        assert!(!path.exists());
        let mut settle = |app: &mut App| {
            poll(app, &mut tx);
            assert!(app.persist.pending.is_some());
            app.clock += DEBOUNCE + 0.1;
            poll(app, &mut tx);
            assert!(app.persist.writing.is_none());
            UiPrefs::read(&file::read(&path).unwrap())
        };
        app.wallets.list.sort = None;
        app.settings.prefs.lock_on_close = true;
        let saved = settle(&mut app);
        assert!(saved.lock.lock_on_close);
        assert_eq!(saved.table_sorts["wallets"], None);
        app.settings.prefs.permission_mode = "approval";
        assert_eq!(settle(&mut app).permission_mode, "approval");
        app.settings.prefs.explorer_fallbacks_allowed = false;
        assert!(!settle(&mut app).explorer_fallbacks_allowed);
    }

    #[test]
    fn failed_background_save_retries_on_final_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut app = crate::app::tests::quiet_app();
        app.prefs.lang = crate::i18n::Lang::De;
        let mut store = Store::default();
        store.path = Some(path.clone());
        let doc = document(&app, &mut store, None);
        store.written = Some(Arc::new(doc));
        // Simulate a background write that failed with no newer pending edit.
        store.writing = Some(std::thread::spawn(|| false));
        assert!(!path.exists());
        drop(store);
        assert!(
            path.exists(),
            "Drop must retry a failed background save once"
        );
        assert_eq!(
            UiPrefs::read(&file::read(&path).unwrap()).lang,
            crate::i18n::Lang::De
        );
    }
}
