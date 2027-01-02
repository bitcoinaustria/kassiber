//! Full-window Settings keeps the calling route and history. The rail and the
//! active section scroll independently. Selected Core nodes refresh through core_status. Connection
//! tests, provider checks and rate rebuilds run only from their buttons.

pub mod ai;
pub mod aiform;
pub mod appearance;
pub mod backend;
pub mod certtrust;
pub mod controls;
pub mod data;
pub mod desktop;
pub mod dialogs;
pub mod effects;
mod extensions;
pub(crate) use extensions::WRITE_TAG as EXTENSION_WRITE;
mod fido;
pub(crate) use fido::committing_change;
pub mod market;
pub mod model;
pub mod network;
pub mod nodecard;
pub mod prefpath;
pub mod prices;
pub mod privacy;
pub mod search;
pub mod security;
pub mod subpage;

use std::collections::HashMap;

use rune::{El, Icon, Key, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use serde_json::{Value, json};

use crate::app::{App, Reply, ToastTone};
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;

/// One category of the rail (`SETTINGS_SECTIONS`). `key` picks `settings:nav.section.<key>`.
pub struct Section {
    pub slug: &'static str,
    pub key: &'static str,
    pub group: &'static str,
    pub icon: &'static Icon,
}

pub const APPEARANCE: usize = 0;
pub const MARKET: usize = 1;
pub const BITCOIN: usize = 2;
pub const LIGHTNING: usize = 3;
pub const LIQUID: usize = 4;
pub const PRIVACY: usize = 5;
pub const SECURITY: usize = 6;
pub const AI: usize = 7;
pub const DATA: usize = 8;
pub const TERMINAL: usize = 9;
pub const DEVELOPER: usize = 10;
/// The open book's settings (country, tax year, cost basis, review options): appended
/// so stored indexes keep their meaning, first in the rail by its group.
pub const BOOK: usize = 11;
pub const EXTENSIONS: usize = 12;

/// The rail order; `app.shell.settings_section` indexes it.
pub static SECTIONS: [Section; 13] = [
    Section {
        slug: "appearance",
        key: "appearance",
        group: "app",
        icon: &I::PALETTE,
    },
    Section {
        slug: "market",
        key: "market",
        group: "connections",
        icon: &I::CHART_LINE,
    },
    Section {
        slug: "bitcoin",
        key: "bitcoin",
        group: "connections",
        icon: &I::BITCOIN,
    },
    Section {
        slug: "lightning",
        key: "lightning",
        group: "connections",
        icon: &I::ZAP,
    },
    Section {
        slug: "liquid",
        key: "liquid",
        group: "connections",
        icon: &I::DROPLETS,
    },
    Section {
        slug: "privacy",
        key: "privacy",
        group: "app",
        icon: &I::EYE,
    },
    Section {
        slug: "security",
        key: "lock",
        group: "app",
        icon: &I::LOCK,
    },
    Section {
        slug: "ai",
        key: "ai",
        group: "connections",
        icon: &I::BOT,
    },
    Section {
        slug: "data",
        key: "storage",
        group: "system",
        icon: &I::HARD_DRIVE,
    },
    Section {
        slug: "terminal",
        key: "terminal",
        group: "system",
        icon: &I::TERMINAL,
    },
    Section {
        slug: "developer",
        key: "developer",
        group: "system",
        icon: &I::WRENCH,
    },
    Section {
        slug: "book",
        key: "book",
        group: "book",
        icon: &I::BOOK_OPEN,
    },
    Section {
        slug: "extensions",
        key: "extensions",
        group: "app",
        icon: &I::PLUG,
    },
];

const GROUPS: [&str; 4] = ["book", "app", "connections", "system"];

/// `SETTINGS_SECTION_FOR_SLUG`: canonical slugs and the older menu aliases.
pub fn section_for_slug(slug: &str) -> Option<usize> {
    let s = slug.trim().trim_start_matches('#').to_lowercase();
    Some(match s.as_str() {
        "appearance" | "display" => APPEARANCE,
        "explorers" | "explorer" | "bitcoin" | "backends" => BITCOIN,
        "lightning" => LIGHTNING,
        "liquid" => LIQUID,
        "market" | "rates" => MARKET,
        "privacy" => PRIVACY,
        "security" | "lock" => SECURITY,
        "ai" | "assistant" => AI,
        "data" | "storage" => DATA,
        "terminal" | "desktop" => TERMINAL,
        "developer" | "logs" => DEVELOPER,
        "book" | "books" | "tax" => BOOK,
        "extensions" => EXTENSIONS,
        _ => return None,
    })
}

/// Developer-only sections (`DEV_ONLY_SETTINGS_SECTIONS`).
pub fn dev_only(i: usize) -> bool {
    i == LIGHTNING
}

/// The Settings screens' own preferences (the web keeps them in `kb.ui`); `crate::persist` saves
/// and restores them, except `update_checks` (its own consent file, see `effects`).
#[derive(Clone, Debug)]
pub struct LocalPrefs {
    pub clear_clipboard: bool,
    pub desktop_notifications: bool,
    /// Privacy: hide amounts while the screen is shared (`crate::osleaks::screen`).
    pub hide_on_screen_share: bool,
    pub hide_in_background: bool,
    pub exclude_capture: bool,
    /// Data: keep unencrypted books out of Time Machine (`crate::osleaks::backup`).
    pub exclude_unencrypted_backups: bool,
    pub update_checks: bool,
    pub auto_lock: bool,
    pub idle_minutes: u32,
    pub require_on_launch: bool,
    pub lock_on_close: bool,
    pub lock_on_sleep: bool,
    pub closed_bar: &'static str,
    pub dock_position: &'static str,
    pub permission_mode: &'static str,
    /// The MCP host External agents shows the setup for (`model::AGENT_HOSTS`). Kept here, not
    /// in `ai::Agents`, so a lock or book switch does not reset it.
    pub agent_host: &'static str,
    pub tool_profiles: HashMap<String, String>,
    pub explorer_fallbacks_allowed: bool,
}

impl Default for LocalPrefs {
    fn default() -> Self {
        LocalPrefs {
            clear_clipboard: true,
            desktop_notifications: false,
            hide_on_screen_share: true,
            hide_in_background: false,
            exclude_capture: false,
            exclude_unencrypted_backups: true,
            update_checks: false,
            auto_lock: false,
            idle_minutes: 5,
            require_on_launch: false,
            lock_on_close: false,
            lock_on_sleep: false,
            closed_bar: "hidden",
            dock_position: "right",
            permission_mode: "auto",
            agent_host: model::AGENT_HOSTS[0],
            tool_profiles: HashMap::new(),
            explorer_fallbacks_allowed: true,
        }
    }
}

/// This area's UI state (`app.settings`).
#[derive(Default)]
pub struct Ui {
    pub prefs: LocalPrefs,
    pub query: rune::TextEdit,
    query_selection: usize,
    /// The open select's trigger key.
    pub select: Option<String>,
    /// A copy button showing its check: (key, until).
    pub copied: Option<(String, f64)>,
    /// Disclosures and expanders toggled away from their default.
    pub open: HashMap<String, bool>,
    /// A search result's row: washed until `highlight_until`.
    pub highlight: Option<&'static str>,
    pub highlight_until: f64,
    /// Book links wait for the local read or review. Other search jumps expire after 3 s.
    pub pending_anchor: Option<(&'static str, f64)>,
    /// Reads made for this opening: (section loaded last, page was open).
    pub was_open: bool,
    pub loaded: Option<usize>,
    /// Requests in flight by tag.
    pub busy: HashMap<&'static str, usize>,
    /// `status {storage: true}` (Data & storage only).
    pub storage: Option<Value>,
    pub setting_default: Option<String>,
    /// The market configure in flight: (what, on).
    pub market_change: Option<(&'static str, bool)>,
    pub privacy_filter: Option<&'static str>,
    pub offline_failed: bool,
    pub bn: network::BookNet,
    pub market: market::Market,
    pub prices: prices::Prices,
    pub backup: data::Backup,
    pub ai: ai::AiUi,
    pub agents: ai::Agents,
    pub terminal: desktop::Terminal,
    extensions: extensions::State,
    pub(crate) extension_write: Option<extensions::WriteReceipt>,
    pub backend: backend::BackendForm,
    /// Submitted writes outlive the editor so they can refresh the list on success.
    backend_saves: Vec<backend::SaveRun>,
    pub aiform: aiform::AiForm,
    /// The form copy and tested values (`aiform::TestRun::target`) of each provider test in
    /// flight, oldest first; kept outside the forms, which start over each time they open.
    pub aiform_tests: std::collections::VecDeque<(aiform::Slot, String)>,
    /// Counts openings of the provider form.
    pub aiform_opens: u64,
    /// The provider save in flight, outside the form (which starts over when it reopens).
    pub aiform_save: Option<aiform::SaveRun>,
    pub dialog: dialogs::Dialogs,
    /// The open sub-page's frame (its form's open flag says whether one is open).
    pub sub: Option<subpage::Sub>,
    /// The discard prompt of a sub-page with changes: where leaving goes once confirmed.
    pub discard: Option<subpage::After>,
    /// The latest destination waiting on a submission, bound to the requesting book.
    pending_navigation: Option<(subpage::After, Value)>,
    /// A sub-page a deep link asked for, waiting on a read: (anchor, asked at).
    pub pending_page: Option<(&'static str, f64)>,
    /// What the preferences do outside the page (idle lock, OS notifications).
    pub fx: effects::Effects,
}

impl Ui {
    pub fn is_busy(&self, tag: &str) -> bool {
        self.busy.get(tag).copied().unwrap_or(0) > 0
    }
}

/// Sends a request and counts it in flight under its tag.
pub fn send(app: &mut App, kind: &str, args: Value, tag: &'static str) -> bool {
    if app.send(kind, args, tag).is_some() {
        *app.settings.busy.entry(tag).or_insert(0) += 1;
        true
    } else {
        false
    }
}

/// Makes `name` the default server, as **Set as default** in its form does.
pub fn choose_default(app: &mut App, name: String) {
    if app.settings.setting_default.is_none()
        && send(
            app,
            "ui.backends.set_default",
            json!({ "name": name }),
            "settings.set_default",
        )
    {
        app.settings.setting_default = Some(name);
    }
}

/// Whether a disclosure or expander is open (`default` until toggled).
pub fn is_open(app: &App, key: &str, default: bool) -> bool {
    app.settings.open.get(key).copied().unwrap_or(default)
}

pub fn toggle_open(app: &mut App, key: &str, default: bool) {
    let now = is_open(app, key, default);
    app.settings.open.insert(key.to_owned(), !now);
}

fn visible(app: &App, i: usize) -> bool {
    i < SECTIONS.len() && (!dev_only(i) || app.prefs.developer_tools)
}

/// The section shown: the requested one, or the default while developer tools hide it.
pub fn current(app: &App) -> usize {
    let i = app.shell.settings_section;
    if visible(app, i) { i } else { APPEARANCE }
}

/// Every frame: the reads the open section needs, the search-jump reveal, timers.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = effects::poll(app, tx);
    changed |= step(app);
    if !app.shell.settings_open {
        return changed;
    }
    changed |= subpage::poll(app, tx);
    if app.settings.pending_page.is_some() {
        changed |= subpage::resolve_pending(app);
        if app.settings.pending_page.is_some() {
            tx.wake_after(std::time::Duration::from_millis(100));
        }
    }
    // A search result scrolls its row into view once the section shows it.
    if let Some((anchor, at)) = app.settings.pending_anchor {
        let book_link = search::section_of(anchor) == Some(BOOK);
        if book_link && current(app) != BOOK || !book_link && app.clock - at > 3.0 {
            app.settings.pending_anchor = None;
        } else if search::section_of(anchor) == Some(current(app))
            && search::anchor_ready(app, anchor)
        {
            if current(app) == BOOK {
                crate::reports::books::settings::reveal_profile(app, anchor);
            }
            if let Some(key) = search::reveal_key(app, anchor) {
                app.settings.open.insert(key, true);
            }
            tx.scroll_into_view(format!("set-anchor-{anchor}"));
            app.settings.highlight = Some(anchor);
            app.settings.highlight_until = app.clock + 1.5;
            app.settings.pending_anchor = None;
            tx.wake_after(std::time::Duration::from_millis(1550));
            changed = true;
        } else if !book_link {
            tx.wake_after(std::time::Duration::from_millis(100));
        }
    }
    if app.settings.highlight.is_some() && app.clock >= app.settings.highlight_until {
        app.settings.highlight = None;
        changed = true;
    }
    if let Some((_, until)) = &app.settings.copied
        && *until <= app.clock
    {
        app.settings.copied = None;
        changed = true;
    }
    // The agent session's live read every 3 s while a session is active (a broker read, local).
    if ai::agent_session_active(app)
        && app.settings.agents.next_live <= app.clock
        && current(app) == AI
    {
        app.settings.agents.next_live = app.clock + 3.0;
        if !app.settings.is_busy("settings.agent_live") {
            send(
                app,
                "ui.agent_access.status",
                json!({"refresh": true}),
                "settings.agent_live",
            );
        }
        tx.wake_after(std::time::Duration::from_secs(3));
    }
    changed
}

/// The work of `poll` that needs no `Tx` (also run by `prime`).
fn step(app: &mut App) -> bool {
    if app.shell.settings_open && !available(app) {
        close(app);
    }
    if app.prefs.hide_sensitive() || !app.shell.settings_open || current(app) != EXTENSIONS {
        app.settings.extensions.clear_if_active();
    }
    if !app.shell.settings_open {
        if app.settings.was_open {
            app.settings.was_open = false;
            clear_query(app);
            app.settings.pending_anchor = None;
            if let Some(prev) = app.settings.loaded {
                leave_section(app, prev);
            }
            // `SettingsScreen` unmounts with the page: its terminal status error goes too.
            app.settings.terminal.error = None;
            app.settings.loaded = None;
            app.settings.select = None;
            // Settings shut from outside (the lock screen): an open sub-page goes with it, its
            // typed values (passphrases) dropped rather than kept for the next opening.
            subpage::close_page(app);
            app.settings.pending_page = None;
            return true;
        }
        return false;
    }
    let mut changed = false;
    if !app.settings.was_open {
        app.settings.was_open = true;
        // `refetchOnMount: "always"` reads of SettingsScreen.
        send(
            app,
            "ui.backends.settings.list",
            Value::Null,
            "settings.backends",
        );
        send(
            app,
            "ui.maintenance.settings",
            Value::Null,
            "settings.maintenance",
        );
        send(app, "status", Value::Null, "settings.status");
        changed = true;
    }
    changed |= backend::fixup(app);
    let sec = current(app);
    if app.settings.loaded != Some(sec) {
        if let Some(prev) = app.settings.loaded {
            leave_section(app, prev);
        }
        app.settings.loaded = Some(sec);
        app.settings.select = None;
        load_section(app, sec);
        changed = true;
    }
    changed
}

/// A section's panel unmounts when another section shows or the page closes, so what it keeps
/// in `useState` starts over: import, rebuild and backup outcomes and their fields, a book
/// network plan, the exposure filter, provider check errors and drafts. Settings themselves,
/// cached reads and a request still in flight stay.
fn leave_section(app: &mut App, sec: usize) {
    let s = &mut app.settings;
    match sec {
        MARKET if s.market.pending.is_none() && !s.is_busy("settings.rebuild") => {
            s.market = market::Market::default()
        }
        BITCOIN | LIGHTNING | LIQUID => s.bn = network::BookNet::default(),
        PRIVACY => s.privacy_filter = None,
        BOOK => crate::reports::books::settings::close_page(app),
        EXTENSIONS => s.extensions = Default::default(),
        AI => {
            s.ai.update_error = None;
            s.ai.ack_error = None;
            s.ai.confirming_clear = false;
            s.ai.refusals.clear();
            for c in s.ai.checks.values_mut() {
                c.error = None;
            }
            s.agents.draft_grant = None;
            s.agents.draft_access = None;
            s.agents.session_error = None;
        }
        DATA if ![
            "settings.backup_export",
            "settings.backup_preview",
            "settings.backup_apply",
        ]
        .iter()
        .any(|t| s.is_busy(t)) =>
        {
            s.backup = data::Backup::default()
        }
        _ => {}
    }
}

/// The local reads a section's panel makes on mount.
fn load_section(app: &mut App, sec: usize) {
    match sec {
        BITCOIN => network::load(app),
        PRIVACY => {
            send(app, "ui.network.offline", Value::Null, "settings.offline");
        }
        AI => ai::load(app),
        DATA => {
            send(app, "status", json!({"storage": true}), "settings.storage");
            data::load_points(app);
        }
        TERMINAL => desktop::load_terminal(app),
        MARKET => prices::load(app),
        BOOK => {
            let profiles = crate::reports::books::model::parse(
                app.read("ui.profiles.snapshot").unwrap_or(&Value::Null),
            );
            if !open_book_page(app, &profiles) {
                app.send("ui.profiles.snapshot", Value::Null, "app.profiles");
            }
        }
        _ => {}
    }
}

/// Settings › Book: the open book's settings, from the book list the shell already reads.
fn open_book_page(app: &mut App, p: &crate::reports::books::model::Profiles) -> bool {
    let Some(pr) = p.profile(&p.active_workspace, &p.active_profile) else {
        return false;
    };
    crate::reports::books::settings::open_page(app, &p.active_workspace, &pr.id, &pr.name);
    true
}

/// A reply can complete the initial profile lookup for Settings › Book.
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    effects::on_reply(app, tag, r);
    extensions::on_reply(app, tag, r);
    if tag == "app.profiles"
        && r.error.is_none()
        && showing(app)
        && current(app) == BOOK
        && !app.reports.books.form.page
    {
        open_book_page(app, &crate::reports::books::model::parse(&r.data));
    }
    if !tag.starts_with("settings.") {
        return;
    }
    if let Some(n) = app.settings.busy.get_mut(tag) {
        *n = n.saturating_sub(1);
    }
    match tag {
        "settings.storage" => {
            if r.error.is_none() {
                app.settings.storage = Some(r.data["storage"].clone());
            }
        }
        "settings.offline_set" => {
            app.settings.offline_failed = r.error.is_some();
            if r.error.is_none() {
                send(app, "ui.network.offline", Value::Null, "settings.offline");
            }
        }
        "settings.set_default" => {
            let name = app.settings.setting_default.take().unwrap_or_default();
            match &r.error {
                None => {
                    crate::core_status::choose_saved(app, &name);
                    // The list may read the same: only now is the seeded default a choice.
                    crate::txdetail::graph::auto::servers_changed(app);
                    let display = model::backends(app.read("ui.backends.settings.list"), None)
                        .into_iter()
                        .find(|b| b.id == name)
                        .map(|b| b.label())
                        .unwrap_or(name);
                    app.toast(
                        ToastTone::Success,
                        &t("settings:defaultBackend.updatedTitle"),
                        Some(crate::i18n::tr(
                            "settings:defaultBackend.updatedBody",
                            &[("name", &display)],
                        )),
                        Some("default-backend"),
                    );
                }
                Some(e) => app.toast(
                    ToastTone::Warning,
                    &t("settings:defaultBackend.failedTitle"),
                    Some(e.clone()),
                    Some("default-backend"),
                ),
            }
            refresh_backends(app);
        }
        _ => {
            network::on_reply(app, tag, r);
            market::on_reply(app, tag, r);
            prices::on_reply(app, tag, r);
            backend::on_reply(app, tag, r);
            nodecard::on_reply(app, tag, r);
            ai::on_reply(app, tag, r);
            aiform::on_reply(app, tag, r);
            data::on_reply(app, tag, r);
            if tag == "settings.fido" {
                fido::on_reply(app, r);
            }
            dialogs::on_reply(app, tag, r);
        }
    }
}

/// Re-reads the backend list (after an add, edit, delete or new default); the shell's
/// network popover reads the same reply.
pub fn refresh_backends(app: &mut App) {
    send(
        app,
        "ui.backends.settings.list",
        Value::Null,
        "settings.backends",
    );
}

// Use the same identity gate as Welcome. The profiles snapshot can still be loading.
fn available(app: &App) -> bool {
    app.onboarding.identity.is_some() && !app.locked && app.onboarding.import_root_error.is_none()
}

pub fn showing(app: &App) -> bool {
    app.shell.settings_open && available(app)
}

/// Reopen the last visible section from the shell or command palette.
pub fn open(app: &mut App) {
    open_index(app, current(app));
}

/// Leave one level at a time, keeping the return route and history intact.
pub fn back(app: &mut App) {
    if app.settings.select.take().is_some() || dialogs::close_top(app) {
        return;
    }
    if current(app) == BOOK
        && app.reports.books.form.page
        && app.reports.books.popup.take().is_some()
    {
        return;
    }
    if !app.settings.query.text.is_empty() {
        clear_query(app);
    } else if current(app) == BOOK
        && app.reports.books.form.page
        && app.reports.books.form.preview.is_some()
    {
        crate::reports::books::settings::back(app);
    } else if subpage::active(app).is_some() {
        subpage::leave(app, subpage::After::Back);
    } else {
        subpage::leave(app, subpage::After::Close);
    }
}

pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    effects::activity(app);
    if !showing(app) {
        return false;
    }
    if ev.key == Key::Escape
        || ev.is_command('[')
        || (ev.key == Key::Left && ev.mods.alt && !ev.mods.cmd)
    {
        back(app);
        return true;
    }
    if ev.is_command('f') || ev.is_command('k') {
        tx.focus("set-search", true);
        return true;
    }
    if matches!(ev.key, Key::Command('l' | '-' | '=' | '+' | '0' | 'h')) {
        return crate::shell::on_key(app, ev, tx);
    }
    false
}

/// `closeSettings`.
pub fn close(app: &mut App) {
    app.settings.pending_navigation = None;
    app.settings.extensions = Default::default();
    app.shell.settings_open = false;
    clear_query(app);
    app.settings.pending_anchor = None;
    app.settings.pending_page = None;
    app.settings.select = None;
}

/// `openSettingsSection`: a developer-only category stays shut while developer tools are off;
/// behind the lock screen a request is dropped.
pub fn open_index(app: &mut App, i: usize) -> bool {
    open_target(app, i, None)
}

/// Check the destination before prompting. Keep the whole link for a
/// confirmed discard, including any row or form it requested.
fn open_target(app: &mut App, i: usize, link: Option<&str>) -> bool {
    if !available(app) || !visible(app, i) || app.settings.discard.is_some() {
        return false;
    }
    if app.shell.settings_open {
        let destination = || match link {
            Some(slug) => subpage::After::Link(slug.to_owned()),
            None => subpage::After::Section(i),
        };
        if subpage::parent(app).is_some_and(|p| p != i || link.is_some()) {
            subpage::leave(app, destination());
            return false;
        }
        // A link within Book can reveal a different field without losing edits.
        if i != BOOK && current(app) == BOOK && subpage::guard_book(app, destination()) {
            return false;
        }
    }
    app.shell.popup = None;
    app.settings.pending_navigation = None;
    app.shell.settings_open = true;
    clear_query(app);
    app.settings.pending_anchor = None;
    app.settings.pending_page = None;
    app.settings.highlight = None;
    app.shell.settings_section = i;
    true
}

/// Opens the page on the section a `/settings/<slug>` route names (`settingsSectionForHash`;
/// unknown or empty slugs keep the default section). Also takes `<slug>#<anchor>` (a
/// setting-level search result) and a bare `#<slug>` (the legacy hash form).
pub fn open_section(app: &mut App, slug: &str) {
    let (path, hash) = slug.split_once('#').unwrap_or((slug, ""));
    let path = path.split('?').next().unwrap_or("").trim_matches('/');
    let (sec, anchor) = if path.is_empty() {
        (section_for_slug(hash), None)
    } else {
        (section_for_slug(path), Some(hash).filter(|h| !h.is_empty()))
    };
    let sec = sec.unwrap_or(APPEARANCE);
    if open_target(app, sec, Some(slug)) {
        // A sub-page anchor (`#addBackend`, `#addProvider`, `#changePassphrase`) opens that page.
        if let Some(a) = anchor
            && subpage::open_anchor(app, sec, a)
        {
            return;
        }
        if let Some(a) = anchor.and_then(search::anchor_id)
            && search::section_of(a) == Some(sec)
        {
            app.settings.pending_anchor = Some((a, app.clock));
        }
    }
}

/// Opens a server's own page in the section `slug`. Unsaved edits there keep the page they are on.
pub fn open_server(app: &mut App, slug: &str, b: &model::Backend) {
    if at_section(app, slug) {
        backend::open_edit(app, b);
    }
}

/// Opens the form for adding a server the user runs, on the Bitcoin or Liquid page.
pub fn add_own_server(app: &mut App, slug: &'static str) {
    if at_section(app, slug) {
        backend::open_add_own(app, slug);
    }
}

/// Goes to the section `slug`, and says whether it is there with no draft in the way.
fn at_section(app: &mut App, slug: &str) -> bool {
    open_section(app, slug);
    showing(app)
        && section_for_slug(slug) == Some(current(app))
        && !app.settings.backend.open
        && app.settings.discard.is_none()
}

/// Headless runs: load what the open section needs before the first frame.
pub fn prime(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        step(app);
        if !showing(app) {
            return;
        }
        app.pump();
        let settled = app
            .pending
            .values()
            .all(|(tag, _, _)| !tag.starts_with("settings.") && !tag.starts_with("app."));
        if settled && app.settings.was_open {
            break;
        }
        if std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if app.settings.pending_page.is_some() {
        subpage::resolve_pending(app);
    }
    subpage::settle(app);
    // A requested anchor is revealed without the scroll (the snapshot shows the wash).
    if let Some((a, _)) = app.settings.pending_anchor
        && (current(app) != BOOK || search::anchor_ready(app, a))
    {
        app.settings.pending_anchor = None;
        if current(app) == BOOK {
            crate::reports::books::settings::reveal_profile(app, a);
        }
        if let Some(key) = search::reveal_key(app, a) {
            app.settings.open.insert(key, true);
        }
        app.settings.highlight = Some(a);
        app.settings.highlight_until = f64::MAX;
    }
}

// ---- Full-window settings ----

struct Layout {
    rail: f32,
    inset: f32,
    width: f32,
}

fn layout(app: &App, tk: &Tk) -> Layout {
    let w = rune::memo::layout_size("sh-root")
        .map(|[width, _]| width)
        .filter(|w| *w > 0.)
        .unwrap_or(if app.shell.window_w > 0. {
            app.shell.window_w
        } else {
            1440.
        });
    let rail = (w * 0.23).clamp(tk.r(16.25), tk.r(23.)).min(w * 0.32);
    let inset = (w * 0.045)
        .clamp(tk.r(1.25), tk.r(4.))
        .min((w - rail - tk.r(40.)) * 0.5)
        .max(tk.r(1.));
    Layout {
        rail,
        inset,
        width: (w - rail - 2. * inset).clamp(0., tk.r(54.)),
    }
}

/// Use the space above a nested form's title for the way back to its section.
fn heading(app: &App, tk: &Tk, title: String, description: Option<String>, back: Option<El>) -> El {
    let top = tk.r(if crate::shell::window_h(app) >= 900. {
        3.75
    } else {
        2.75
    });
    let key = if back.is_some() {
        "set-form-heading"
    } else {
        "set-heading"
    };
    let mut head = col().w_full().mb(tk.r(2.));
    if let Some(link) = back {
        head = head
            .pt((top - tk.r(2.5)).max(tk.r(1.)))
            .child(row().w_full().mb(tk.r(0.5)).child(link));
    } else {
        head = head.pt(top);
    }
    head = head.child(
        text(title)
            .key(key)
            .w_full()
            .min_h(tk.r(2.))
            .font(tk.px(tk.r(1.5), 500.))
            .color(tk.fg)
            .role("heading")
            .level(1)
            .wrap_anywhere(),
    );
    if let Some(d) = description {
        head = head.child(
            text(d)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap_anywhere()
                .mt(tk.r(0.375)),
        );
    }
    head
}

pub fn page(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let sec = current(app);
    let metrics = layout(app, tk);
    let body = section_body(app, tk, sec, layer);
    let book = app
        .reports
        .books
        .form
        .base
        .as_ref()
        .filter(|_| sec == BOOK && app.reports.books.form.page);
    let (heading, description) = if let Some(book) = book {
        (
            t("settings:nav.section.book.label"),
            crate::i18n::tr("settings:nav.bookHint", &[("name", &book.label)]),
        )
    } else {
        let key = SECTIONS[sec].key;
        (
            t(&format!("settings:nav.section.{key}.label")),
            t(&format!("settings:nav.section.{key}.description")),
        )
    };
    let content = col()
        .w_full()
        .items_center()
        .px(metrics.inset)
        .pb(tk.r(4.))
        .child(
            col()
                .w_full()
                .min_w(0.)
                .max_w(metrics.width)
                .child(self::heading(app, tk, heading, Some(description), None))
                .child(body),
        );
    let mut scroll = col()
        .key(format!("set-body-{}", SECTIONS[sec].slug))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content);
    let mut area = col()
        .key("app-main")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .role("main")
        .label(t("settings:page.title"));
    // Keep the parent scroll position while editing a nested form.
    if let Some(k) = subpage::active(app) {
        scroll = scroll.inert().a11y_hidden();
        area = area.child(scroll).child(subpage::view(app, tk, k, layer));
    } else {
        area = area.child(scroll);
    }
    dialogs::mount(app, tk, layer);
    row()
        .key("set-page")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(rail(app, tk, sec, metrics.rail))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .h_full()
                .pt(tk.r(2.5))
                .fill(tk.background)
                .radius(tk.r(0.875))
                .clip_rounded(tk.r(0.875))
                .border(1., tk.border.alpha(tk.border.a * 0.6))
                .child(area),
        )
        .child(
            el().key("titlebar")
                .absolute(0., 0.)
                .w_full()
                .h(40_f32.max(tk.r(2.5)))
                .window_drag(),
        )
}

fn section_body(app: &App, tk: &Tk, sec: usize, layer: &mut Vec<El>) -> El {
    match sec {
        APPEARANCE => appearance::view(app, tk, layer),
        MARKET => market::view(app, tk, layer),
        BITCOIN => network::view(app, tk, layer, model::Layer::Bitcoin),
        LIGHTNING => network::view(app, tk, layer, model::Layer::Lightning),
        LIQUID => network::view(app, tk, layer, model::Layer::Liquid),
        PRIVACY => privacy::view(app, tk, layer),
        SECURITY => security::view(app, tk, layer),
        AI => ai::view(app, tk, layer),
        DATA => data::view(app, tk, layer),
        TERMINAL => desktop::terminal_view(app, tk),
        EXTENSIONS => extensions::view(app, tk, layer),
        BOOK => crate::reports::books::settings::page_view(app, tk, layer),
        _ => desktop::developer_view(app, tk),
    }
}

fn navigation(app: &App, tk: &Tk, active: usize) -> El {
    let mut groups = col().w_full().gap(tk.r(1.25));
    for g in GROUPS {
        let items: Vec<usize> = (0..SECTIONS.len())
            .filter(|&i| SECTIONS[i].group == g && visible(app, i))
            .collect();
        if items.is_empty() {
            continue;
        }
        let heading = t(&format!("settings:nav.group.{g}"));
        let mut list = col()
            .w_full()
            .gap(tk.r(0.125))
            .role("group")
            .label(heading.clone())
            .child(
                text(heading)
                    .font(tk.txs(500.))
                    .color(tk.sidebar_muted_fg)
                    .px(tk.r(0.5))
                    .mb(tk.r(0.25)),
            );
        for i in items {
            let label = t(&format!("settings:nav.section.{}.label", SECTIONS[i].key));
            let on = i == active;
            let mut item = rail_link(tk, SECTIONS[i].icon, label, on)
                .key(format!("set-nav-{}", SECTIONS[i].slug))
                .on_press(move |a: &mut App| subpage::leave(a, subpage::After::Section(i)));
            if on {
                item = item.checked(true);
            }
            list = list.child(crate::ui::motion::lit(
                item,
                "set-rail-current",
                on,
                tk.row_active,
                tk.r(0.5),
            ));
        }
        groups = groups.child(list);
    }
    groups
}

fn rail_link(tk: &Tk, icon: &'static Icon, label: String, on: bool) -> El {
    row()
        .w_full()
        .min_h(tk.r(2.))
        .px(tk.r(0.5))
        .py(tk.r(0.25))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.5))
        .role("link")
        .label(label.clone())
        .focusable(true)
        .hover(tk.row_hover)
        .child(
            ic(
                icon,
                tk.r(1.),
                if on {
                    tk.sidebar_fg
                } else {
                    tk.sidebar_muted_fg
                },
            )
            .a11y_hidden(),
        )
        .child(
            text(label)
                .font(tk.tsm(if on { 500. } else { 400. }))
                .color(tk.sidebar_fg)
                .wrap_anywhere()
                .grow(1.)
                .min_w(0.),
        )
}

fn matches_query(app: &App) -> Vec<search::Result> {
    let query = app.settings.query.text.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits = search::matching(app, &query);
    hits.sort_by_key(|hit| {
        let title = hit.title.to_lowercase();
        (
            title != query,
            !title.starts_with(&query),
            !title.contains(&query),
        )
    });
    hits
}

fn jump(app: &mut App, href: &str) {
    if let Some(slug) = href.strip_prefix("/settings/") {
        open_section(app, slug);
    }
}

fn clear_query(app: &mut App) {
    app.settings.query = Default::default();
    app.settings.query_selection = 0;
}

fn search_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !matches!(ev.key, Key::Up | Key::Down | Key::Enter) {
        return false;
    }
    let hits = matches_query(app);
    let count = hits.len();
    if count == 0 {
        return true;
    }
    let selected = app.settings.query_selection.min(count - 1);
    if ev.key == Key::Enter {
        jump(app, &hits[selected].href);
    } else {
        let step = if ev.key == Key::Down { 1 } else { count - 1 };
        app.settings.query_selection = (selected + step) % count;
        tx.scroll_into_view(format!("set-result-{}", app.settings.query_selection));
    }
    true
}

fn results_list(app: &App, tk: &Tk) -> El {
    let hits = matches_query(app);
    let mut list = col().w_full().gap(tk.r(0.25));
    if hits.is_empty() {
        return list.child(
            text(t("settings:nav.noMatches"))
                .font(tk.tsm(400.))
                .color(tk.sidebar_muted_fg)
                .px(tk.r(0.5))
                .wrap(),
        );
    }
    for (n, hit) in hits.into_iter().enumerate() {
        let mut item = col()
            .w_full()
            .gap(tk.r(0.125))
            .padding(tk.r(0.5))
            .key(format!("set-result-{n}"))
            .radius(tk.r(0.5))
            .hover(tk.row_hover)
            .role("link")
            .label(format!("{} · {}", hit.title, hit.subtitle))
            .focusable(true)
            .on_press(move |a: &mut App| jump(a, &hit.href))
            .child(
                text(hit.title)
                    .font(tk.tsm(500.))
                    .color(tk.sidebar_fg)
                    .wrap_anywhere(),
            )
            .child(
                text(hit.subtitle)
                    .font(tk.txs(400.))
                    .color(tk.sidebar_muted_fg)
                    .wrap_anywhere(),
            );
        if n == app.settings.query_selection {
            item = item.fill(tk.row_active);
        }
        list = list.child(item);
    }
    list
}

fn rail(app: &App, tk: &Tk, active: usize, width: f32) -> El {
    let searching = !app.settings.query.text.trim().is_empty();
    let mut input = rune_kit::TextInput::new(&app.settings.query)
        .label(t("settings:nav.findLabel"))
        .placeholder(t("settings:nav.find"))
        .on_edit(|a: &mut App| &mut a.settings.query)
        .on_change(|a: &mut App, tx: &mut Tx| {
            a.settings.query_selection = 0;
            tx.scroll_to_instant("set-hits", 0., 0.);
        })
        .on_key(search_key);
    if !app.settings.query.text.is_empty() {
        input = input
            .clear_button()
            .clear_button_label(t("common:actions.reset"))
            .on_action(|a: &mut App, _| clear_query(a));
    } else if !app.settings.query.focused {
        input = input.trailing(
            text(crate::shell::sidebar::shortcut("K", false))
                .font(tk.tkbd())
                .color(tk.sidebar_muted_fg)
                .a11y_hidden(),
        );
    }
    let input = crate::ui::search_input(tk, input).key("set-search");
    col()
        .key("set-rail")
        .w(width)
        .h_full()
        .pt(tk.r(2.5))
        .px(tk.r(0.625))
        .role("navigation")
        .label(t("settings:nav.ariaLabel"))
        .child(
            rail_link(tk, &I::ARROW_LEFT, t("settings:nav.back"), false)
                .key("set-close")
                .mb(tk.r(1.))
                .on_press(|a: &mut App| subpage::leave(a, subpage::After::Close)),
        )
        .child(input.mb(tk.r(1.25)))
        .child(
            col()
                .key(if searching { "set-hits" } else { "set-groups" })
                .w_full()
                .min_h(0.)
                .grow(1.)
                .pb(tk.r(1.25))
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(if searching {
                    results_list(app, tk)
                } else {
                    navigation(app, tk, active)
                }),
        )
}

// ---- Scenes ----

/// The daemon's fixed connection-test lines for the two certificate problems.
const UNTRUSTED_LINE: &str =
    "Connection failed: The server's TLS certificate is not signed by an authority Kassiber trusts";
const CHANGED_LINE: &str = "Connection failed: This server's certificate changed: it no longer matches the certificate trusted for this backend";

/// A synthetic saved Electrum backend over TLS, opened for editing (no daemon state needed).
fn cert_scene(a: &mut App, then: fn(&mut App)) {
    open_scene(a, BITCOIN);
    let b = model::Backend {
        id: "home".into(),
        name: "Home node".into(),
        url: "ssl://node.local:50002".into(),
        net_kind: model::Net::Btc,
        kind: Some("electrum".into()),
        chain: Some("bitcoin".into()),
        network: Some("regtest".into()),
        auth: "none".into(),
        on: false,
        infrastructure_owner: Some(model::Owner::Mine),
        ..model::Backend::default()
    };
    backend::open_edit(a, &b);
    prime(a);
    then(a);
}

fn cert_test_fail(a: &mut App, line: &str) {
    a.settings.backend.test = "fail";
    a.settings.backend.test_log =
        format!("Opening Electrum connection to ssl://node.local:50002\n{line}");
}

fn cert_presented(changed: bool) -> certtrust::Presented {
    certtrust::Presented {
        backend: "home".into(),
        host: "node.local".into(),
        port: 50002,
        fingerprint: "81:4C:F5:98:8C:BF:B3:07:03:EA:D7:34:00:E1:33:39:A2:A4:53:E6:CE:4E:5F:FF:68:DD:8D:9C:5B:17:89:6A".into(),
        subject: Some("node.local".into()),
        issuer: Some("node.local".into()),
        not_before: Some("2026-01-01T00:00:00Z".into()),
        not_after: Some("2036-01-01T00:00:00Z".into()),
        self_signed: true,
        names: vec!["node.local".into()],
        replaces: changed.then(|| "01:F4:A0:43:BF:C6:EC:5F:FD:F3:BD:53:2D:B6:45:B8:A9:79:36:70:93:1B:07:96:90:3F:F0:C4:72:1C:B3:E8".into()),
        clears_insecure: changed,
        revision: "5f".repeat(32),
        certificate: None,
    }
}

fn cert_dialog(
    a: &mut App,
    problem: Option<certtrust::Problem>,
    phase: certtrust::Phase,
    presented: Option<certtrust::Presented>,
    error: Option<&'static str>,
) {
    cert_scene(a, |_| {});
    certtrust::open(a, &backend::CERT_HOST, "home", "Home node", problem);
    let st = &mut a.settings.backend.cert;
    st.phase = phase;
    st.presented = presented;
    st.error = error;
}

/// The daemon's fixed connection-test line for an expired certificate.
const EXPIRED_LINE: &str = "Connection failed: The server's TLS certificate has expired";

/// A new Electrum backend on a custom TLS endpoint whose last test failed with `line`.
fn add_cert_scene(a: &mut App, line: &str) {
    open_scene(a, BITCOIN);
    backend::open_add(a, Some("bitcoin"));
    prime(a);
    let f = &mut a.settings.backend;
    f.source = "custom";
    f.preset = "electrum".into();
    f.name = rune::TextEdit::new("Home node");
    f.e_host = rune::TextEdit::new("node.local");
    f.e_port = rune::TextEdit::new("50002");
    f.e_ssl = true;
    f.test = "fail";
    f.test_log = format!("Opening Electrum connection to ssl://node.local:50002\n{line}");
}

/// The trust dialog over a new backend's form, in `phase`.
fn add_cert_dialog(
    a: &mut App,
    phase: certtrust::Phase,
    presented: Option<certtrust::Presented>,
    error: Option<&'static str>,
) {
    add_cert_scene(a, UNTRUSTED_LINE);
    certtrust::open_candidate(
        a,
        &backend::CERT_HOST,
        "Home node",
        Some(certtrust::Problem::Untrusted),
    );
    let st = &mut a.settings.backend.cert;
    st.phase = phase;
    st.presented = presented.map(|mut p| {
        p.backend.clear();
        p
    });
    st.error = error;
}

fn open_scene(a: &mut App, i: usize) {
    a.onboarding.identity.get_or_insert_with(Default::default);
    a.shell.settings_open = true;
    a.shell.settings_section = i;
    prime(a);
}

fn security_key_scene(a: &mut App, pair: bool) {
    open_scene(a, SECURITY);
    // Finish the first-frame status read before substituting the synthetic
    // key count. The disposable demo itself remains unencrypted.
    effects::poll(a, &mut Tx::default());
    a.settle(std::time::Duration::from_secs(10));
    a.encrypted = true;
    if let Some(status) = a.reads.get_mut("status") {
        status.data["database_encrypted"] = json!(true);
        status.data["security_key"] = json!(true);
        status.data["backup_key"] = json!(pair);
    }
}

/// Named states for `--scene` (headless snapshots and the parity harness).
pub const SCENES: &[crate::app::Scene] = &[
    ("settings-appearance", |a| open_scene(a, APPEARANCE)),
    ("settings-search-clipboard", |a| {
        open_scene(a, PRIVACY);
        crate::i18n::set_lang(a.prefs.lang);
        a.settings.query = rune::TextEdit::new(t("settings:privacy.clipboardLabel"));
    }),
    ("settings-market", |a| open_scene(a, MARKET)),
    ("settings-market-prices", |a| {
        open_scene(a, MARKET);
        a.settle(std::time::Duration::from_secs(10));
        prices::scene(a, 5);
    }),
    ("settings-market-prices-many", |a| {
        open_scene(a, MARKET);
        a.settle(std::time::Duration::from_secs(10));
        prices::scene(a, 30);
    }),
    ("settings-book", |a| {
        open_scene(a, BOOK);
        crate::wallets::common::pump_until(a, |a| a.reports.books.form.base.is_some());
    }),
    ("settings-search", |a| {
        open_scene(a, BOOK);
        a.settings.query = rune::TextEdit::new("FIFO");
    }),
    ("settings-bitcoin", |a| open_scene(a, BITCOIN)),
    ("settings-lightning", |a| {
        a.prefs.developer_tools = true;
        open_scene(a, LIGHTNING)
    }),
    ("settings-liquid", |a| open_scene(a, LIQUID)),
    ("settings-privacy", |a| open_scene(a, PRIVACY)),
    ("settings-security", |a| open_scene(a, SECURITY)),
    ("settings-ai", |a| open_scene(a, AI)),
    ("settings-data", |a| open_scene(a, DATA)),
    ("settings-terminal", |a| open_scene(a, TERMINAL)),
    ("settings-extensions", |a| open_scene(a, EXTENSIONS)),
    #[cfg(test)]
    ("settings-extension-review", extensions::review_scene),
    #[cfg(test)]
    ("settings-extension-form", extensions::form_scene),
    #[cfg(test)]
    ("settings-extension-record", extensions::record_scene),
    #[cfg(test)]
    ("settings-extension-receipt", extensions::receipt_scene),
    #[cfg(test)]
    ("settings-extension-check-history", |a| {
        extensions::check_file_scene(a, false)
    }),
    #[cfg(test)]
    ("settings-extension-check-export", |a| {
        extensions::check_file_scene(a, true)
    }),
    #[cfg(test)]
    ("settings-extension-permissions", |a| {
        extensions::record_scene(a);
        a.settings.open.insert("ext-permissions".into(), true);
    }),
    #[cfg(test)]
    ("settings-extension-manage", extensions::manage_scene),
    #[cfg(test)]
    ("settings-extension-erase", extensions::erase_scene),
    #[cfg(test)]
    ("settings-extension-upgrade", extensions::upgrade_scene),
    ("settings-developer", |a| open_scene(a, DEVELOPER)),
    ("settings-developer-dev", |a| {
        a.prefs.developer_tools = true;
        open_scene(a, DEVELOPER)
    }),
    ("settings-appearance-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_scene(a, APPEARANCE)
    }),
    ("settings-privacy-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_scene(a, PRIVACY)
    }),
    ("settings-appearance-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, APPEARANCE)
    }),
    ("settings-bitcoin-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, BITCOIN)
    }),
    ("settings-backend-edit", |a| {
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "bitcoin-mempool-regtest") {
            backend::open_edit(a, &b);
        }
        prime(a);
    }),
    ("settings-backend-add", |a| {
        open_scene(a, LIQUID);
        backend::open_add(a, Some("liquid"));
        prime(a);
    }),
    ("settings-language-select", |a| {
        open_scene(a, APPEARANCE);
        a.settings.select = Some("set-lang".into());
    }),
    ("settings-reset-book", |a| {
        open_scene(a, DATA);
        dialogs::open_reset_book(a);
    }),
    ("settings-search-jump", |a| {
        open_section(a, "privacy#clearClipboard");
        prime(a);
    }),
    ("settings-search-query", |a| {
        a.shell.popup = Some(crate::shell::Popup::Search);
        a.shell.search = rune::TextEdit::new("clipboard");
        a.shell.search.focused = true;
    }),
    ("settings-ai-form", |a| {
        open_scene(a, AI);
        aiform::open_add(a);
        aiform::scene_pick(a, aiform::Slot::Settings, "local", "ollama");
        subpage::rebase(a);
    }),
    ("settings-ai-form-subscription", |a| {
        open_scene(a, AI);
        aiform::open_add(a);
        prime(a);
        crate::assistant::settle(a);
        aiform::choose_route(a, aiform::Slot::Settings, "app");
        subpage::rebase(a);
    }),
    ("settings-ai-form-api", |a| {
        open_scene(a, AI);
        aiform::open_add(a);
        aiform::scene_pick(a, aiform::Slot::Settings, "api", "openai");
        subpage::rebase(a);
    }),
    ("settings-ai-form-maple", |a| {
        open_scene(a, AI);
        aiform::open_add(a);
        aiform::scene_pick(a, aiform::Slot::Settings, "api", "maple");
        subpage::rebase(a);
    }),
    ("settings-ai-edit", |a| {
        open_scene(a, AI);
        aiform::open_edit(a, "ollama");
        subpage::rebase(a);
    }),
    // Nested forms replace the section pane.
    ("settings-core-sync", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview(a, false);
    }),
    ("settings-core-ready", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview(a, true);
    }),
    ("settings-core-filters", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_filters(a);
    }),
    ("settings-core-index", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "absent");
    }),
    ("settings-core-restart", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "restarting");
    }),
    ("settings-core-building", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "building");
    }),
    ("settings-core-indexed", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "ready");
    }),
    ("settings-core-menu", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "ready");
        a.settings.select = Some("node-menu".into());
    }),
    ("settings-core-detached", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "absent");
        if let Some(list) = a.reads.get_mut("ui.backends.settings.list") {
            list.data["backends"] = json!([]);
        }
    }),
    ("settings-core-managed-sync", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "absent");
        let status = &mut a.onboarding.node.status;
        status["stage"] = json!("syncing");
        status["percent"] = json!(37);
    }),
    ("settings-core-stopped", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "absent");
        let status = &mut a.onboarding.node.status;
        status["stage"] = json!("stopped");
        status["data_dir"] = json!("/Volumes/Bitcoin/Kassiber Bitcoin Core");
    }),
    ("settings-core-start-options", |a| {
        open_scene(a, BITCOIN);
        crate::core_status::preview_index(a, "absent");
        let node = &mut a.onboarding.node;
        node.status["stage"] = json!("stopped");
        node.status["data_dir"] = json!("/Volumes/Bitcoin/Kassiber Bitcoin Core");
        node.more = true;
    }),
    ("settings-rpc-add", |a| {
        open_scene(a, BITCOIN);
        backend::open_add_own(a, "bitcoin");
        prime(a);
        a.settings.backend.preset = "core".into();
        backend::apply_preset(a);
        subpage::rebase(a);
    }),
    ("settings-rpc-edit", |a| {
        open_scene(a, BITCOIN);
        backend::open_edit(
            a,
            &model::backend_from_row(&json!({
                "name":"Bitcoin Core","url":"http://127.0.0.1:8332","kind":"bitcoinrpc",
                "chain":"bitcoin","network":"main","has_cookiefile":true
            })),
        );
        prime(a);
    }),
    ("settings-page-backend-add", |a| {
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
    }),
    ("settings-page-backend-add-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
    }),
    ("settings-page-backend-add-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
    }),
    // The server select open: its list fits its widest option (a book bound to a network
    // with public servers; elsewhere the select isn't shown).
    ("settings-page-backend-add-server", |a| {
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
        a.settings.select = Some("set-be-preset".into());
    }),
    ("settings-page-backend-add-server-light-de", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
        a.settings.select = Some("set-be-preset".into());
    }),
    ("settings-page-backend-add-lightning", |a| {
        a.prefs.developer_tools = true;
        open_scene(a, LIGHTNING);
        backend::open_add(a, Some("lnd"));
        prime(a);
    }),
    ("settings-page-backend-edit-light-de", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "bitcoin-mempool-regtest") {
            backend::open_edit(a, &b);
        }
        prime(a);
    }),
    ("settings-page-backend-parallel-select", |a| {
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "bitcoin-mempool-regtest") {
            backend::open_edit(a, &b);
        }
        prime(a);
        a.settings.select = Some("set-be-parallel".into());
    }),
    ("settings-page-backend-privacy", |a| {
        open_scene(a, PRIVACY);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "bitcoin-mempool-regtest") {
            backend::open_edit(a, &b);
        }
        prime(a);
    }),
    ("settings-page-backend-discard", |a| {
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
        a.settings.backend.name = rune::TextEdit::new("My node");
        subpage::leave(a, subpage::After::Back);
    }),
    ("settings-page-backend-discard-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, BITCOIN);
        backend::open_add(a, Some("bitcoin"));
        prime(a);
        a.settings.backend.name = rune::TextEdit::new("Mein Node");
        subpage::leave(a, subpage::After::Section(APPEARANCE));
    }),
    ("settings-page-backend-link", |a| {
        a.navigate("/settings/liquid#addBackend");
        prime(a);
    }),
    ("settings-page-ai-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_scene(a, AI);
        aiform::open_add(a);
        aiform::scene_pick(a, aiform::Slot::Settings, "local", "ollama");
        subpage::rebase(a);
    }),
    ("settings-page-ai-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, AI);
        aiform::open_add(a);
        aiform::scene_pick(a, aiform::Slot::Settings, "local", "ollama");
        subpage::rebase(a);
    }),
    ("settings-page-ai-link", |a| {
        a.navigate("/settings/ai#addProvider");
        prime(a);
    }),
    ("settings-page-reset-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open_scene(a, DATA);
        dialogs::open_reset_book(a);
    }),
    ("settings-page-reset-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, DATA);
        dialogs::open_reset_book(a);
    }),
    ("settings-page-delete-books", |a| {
        open_scene(a, DATA);
        dialogs::open_delete_books(a);
    }),
    ("settings-page-delete-books-light-de", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, DATA);
        dialogs::open_delete_books(a);
    }),
    ("settings-page-key", |a| {
        open_scene(a, SECURITY);
        fido::scene(a, "enable", fido::Stage::Enroll, false);
    }),
    ("settings-page-key-windows", |a| {
        open_scene(a, SECURITY);
        fido::scene(a, "enable", fido::Stage::Enroll, false);
        a.settings.dialog.fido.preview_windows = true;
    }),
    ("settings-page-key-backup-windows", |a| {
        security_key_scene(a, false);
        fido::scene(a, "add", fido::Stage::Enroll, false);
        a.settings.dialog.fido.preview_windows = true;
    }),
    ("settings-page-key-save", |a| {
        open_scene(a, SECURITY);
        fido::scene(
            a,
            "enable",
            fido::Stage::Save(zeroize::Zeroizing::new(format!(
                "KSK1-{}",
                "0123456789abcdef".repeat(4)
            ))),
            false,
        );
    }),
    ("settings-security-one-key", |a| {
        security_key_scene(a, false)
    }),
    ("settings-security-two-keys", |a| {
        security_key_scene(a, true)
    }),
    ("settings-page-key-backup", |a| {
        security_key_scene(a, false);
        fido::scene(a, "add", fido::Stage::Auth, false);
    }),
    ("settings-page-key-options", |a| {
        security_key_scene(a, true);
        fido::scene(a, "options", fido::Stage::List, true);
    }),
    ("settings-page-key-actions", |a| {
        security_key_scene(a, true);
        fido::scene(a, "actions", fido::Stage::List, true);
    }),
    ("settings-page-key-manage", |a| {
        security_key_scene(a, true);
        fido::scene(a, "", fido::Stage::List, true);
    }),
    ("settings-page-key-single", |a| {
        security_key_scene(a, false);
        fido::scene(a, "", fido::Stage::List, false);
    }),
    ("settings-page-key-replace", |a| {
        security_key_scene(a, true);
        fido::scene(a, "replace", fido::Stage::Auth, true);
    }),
    ("settings-page-key-review", |a| {
        security_key_scene(a, true);
        fido::scene(a, "replace", fido::Stage::Review, true);
    }),
    ("settings-page-key-remove-both", |a| {
        security_key_scene(a, true);
        fido::scene(a, "disable", fido::Stage::Review, true);
    }),
    ("settings-page-key-remove", |a| {
        security_key_scene(a, true);
        fido::scene(a, "remove", fido::Stage::Review, true);
    }),
    ("settings-page-key-recover", |a| {
        security_key_scene(a, true);
        fido::scene(a, "recover", fido::Stage::Auth, true);
    }),
    ("settings-page-key-enroll", |a| {
        security_key_scene(a, false);
        fido::scene(a, "add", fido::Stage::Enroll, false);
    }),
    ("settings-page-key-test", |a| {
        security_key_scene(a, true);
        fido::scene(a, "replace", fido::Stage::Test, true);
    }),
    ("settings-page-key-rotate", |a| {
        security_key_scene(a, true);
        fido::scene(a, "rotate", fido::Stage::Auth, true);
    }),
    ("settings-page-key-rename", |a| {
        security_key_scene(a, true);
        fido::scene(a, "rename", fido::Stage::Rename, true);
    }),
    ("settings-page-passphrase", |a| {
        open_scene(a, SECURITY);
        dialogs::open_change_passphrase(a);
    }),
    ("settings-page-passphrase-light-de", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, SECURITY);
        dialogs::open_change_passphrase(a);
    }),
    ("settings-page-touchid", |a| {
        open_scene(a, SECURITY);
        dialogs::open_touch_id(a);
    }),
    ("settings-page-touchid-light-de", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, SECURITY);
        dialogs::open_touch_id(a);
    }),
    ("settings-page-delete-confirm", |a| {
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "bitcoin-mempool-regtest") {
            backend::open_edit(a, &b);
            dialogs::confirm(
                a,
                controls::Ask::tr("settings:deleteBackend.confirm", &[("name", &b.label())]),
                dialogs::Confirmed::DeleteBackend(b.id.clone()),
            );
        }
        prime(a);
    }),
    ("settings-page-search", |a| {
        a.shell.popup = Some(crate::shell::Popup::Search);
        a.shell.search = rune::TextEdit::new("add bitcoin");
        a.shell.search.focused = true;
    }),
    // ---- Certificate trust (synthetic states: a made-up saved backend and daemon replies,
    // nothing is fetched; `certdelta-real-*` use a backend on a local 127.0.0.1 TLS server) ----
    ("certdelta-cert-row", |a| cert_scene(a, |_| {})),
    ("certdelta-cert-row-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        cert_scene(a, |_| {})
    }),
    ("certdelta-cert-test-untrusted", |a| {
        cert_scene(a, |a| cert_test_fail(a, UNTRUSTED_LINE))
    }),
    ("certdelta-cert-test-changed", |a| {
        cert_scene(a, |a| cert_test_fail(a, CHANGED_LINE))
    }),
    ("certdelta-cert-test-changed-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        cert_scene(a, |a| cert_test_fail(a, CHANGED_LINE))
    }),
    ("certdelta-cert-unsaved", |a| {
        cert_scene(a, |a| {
            a.settings.backend.e_host = rune::TextEdit::new("other.local");
            cert_test_fail(a, UNTRUSTED_LINE);
        })
    }),
    ("certdelta-cert-dialog-intro", |a| {
        cert_dialog(
            a,
            Some(certtrust::Problem::Untrusted),
            certtrust::Phase::Intro,
            None,
            None,
        )
    }),
    ("certdelta-cert-dialog-review", |a| {
        cert_dialog(
            a,
            None,
            certtrust::Phase::Review,
            Some(cert_presented(false)),
            None,
        )
    }),
    ("certdelta-cert-dialog-review-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        cert_dialog(
            a,
            None,
            certtrust::Phase::Review,
            Some(cert_presented(false)),
            None,
        )
    }),
    ("certdelta-cert-dialog-review-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        cert_dialog(
            a,
            None,
            certtrust::Phase::Review,
            Some(cert_presented(false)),
            None,
        )
    }),
    ("certdelta-cert-dialog-changed", |a| {
        cert_dialog(
            a,
            Some(certtrust::Problem::Changed),
            certtrust::Phase::Review,
            Some(cert_presented(true)),
            None,
        )
    }),
    ("certdelta-cert-dialog-changed-intro", |a| {
        cert_dialog(
            a,
            Some(certtrust::Problem::Changed),
            certtrust::Phase::Intro,
            None,
            None,
        )
    }),
    ("certdelta-cert-dialog-changed-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        cert_dialog(
            a,
            Some(certtrust::Problem::Changed),
            certtrust::Phase::Review,
            Some(cert_presented(true)),
            None,
        )
    }),
    ("certdelta-cert-dialog-changed-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        cert_dialog(
            a,
            Some(certtrust::Problem::Changed),
            certtrust::Phase::Review,
            Some(cert_presented(true)),
            None,
        )
    }),
    ("certdelta-cert-dialog-fetching", |a| {
        cert_dialog(
            a,
            Some(certtrust::Problem::Untrusted),
            certtrust::Phase::Fetching,
            None,
            None,
        )
    }),
    ("certdelta-cert-dialog-done", |a| {
        let mut p = cert_presented(false);
        p.certificate = Some("/data/certificates/814cf598.pem".into());
        cert_dialog(a, None, certtrust::Phase::Done, Some(p), None)
    }),
    ("certdelta-cert-dialog-mismatch", |a| {
        cert_dialog(a, None, certtrust::Phase::Error, None, Some("mismatch"))
    }),
    ("certdelta-cert-dialog-expired", |a| {
        cert_dialog(a, None, certtrust::Phase::Error, None, Some("unpinnable"))
    }),
    ("certdelta-cert-dialog-expired-date", |a| {
        cert_dialog(a, None, certtrust::Phase::Error, None, Some("expired"));
        a.settings.backend.cert.error_date = Some("2021-01-01T00:00:00Z".into());
    }),
    ("certdelta-cert-dialog-expired-date-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        cert_dialog(a, None, certtrust::Phase::Error, None, Some("expired"));
        a.settings.backend.cert.error_date = Some("2021-01-01T00:00:00Z".into());
    }),
    // ---- A new backend's certificate (the Add backend form; synthetic, nothing is fetched) ----
    ("certdelta-add-test-untrusted", |a| {
        add_cert_scene(a, UNTRUSTED_LINE)
    }),
    ("certdelta-add-test-untrusted-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        add_cert_scene(a, UNTRUSTED_LINE)
    }),
    ("certdelta-add-test-expired", |a| {
        add_cert_scene(a, EXPIRED_LINE)
    }),
    ("certdelta-add-test-expired-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        add_cert_scene(a, EXPIRED_LINE)
    }),
    ("certdelta-add-dialog-intro", |a| {
        add_cert_dialog(a, certtrust::Phase::Intro, None, None)
    }),
    ("certdelta-add-dialog-review", |a| {
        add_cert_dialog(
            a,
            certtrust::Phase::Review,
            Some(cert_presented(false)),
            None,
        )
    }),
    ("certdelta-add-dialog-review-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        add_cert_dialog(
            a,
            certtrust::Phase::Review,
            Some(cert_presented(false)),
            None,
        )
    }),
    ("certdelta-add-pinned", |a| {
        add_cert_scene(a, UNTRUSTED_LINE);
        let pin = "/data/certificates/814cf598.pem".to_owned();
        let f = &mut a.settings.backend;
        f.certificate = rune::TextEdit::new(&pin);
        f.pinned = Some(backend::Pinned {
            path: pin,
            fingerprint: cert_presented(false).fingerprint,
            endpoint: certtrust::Candidate {
                kind: "electrum".into(),
                url: "ssl://node.local:50002".into(),
                proxy: None,
            },
        });
        f.test = "ok";
        f.test_log = "Opening Electrum connection to ssl://node.local:50002\nConnected.".into();
    }),
    ("certdelta-add-pinned-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        add_cert_scene(a, UNTRUSTED_LINE);
        let pin = "/data/certificates/814cf598.pem".to_owned();
        let f = &mut a.settings.backend;
        f.certificate = rune::TextEdit::new(&pin);
        f.pinned = Some(backend::Pinned {
            path: pin,
            fingerprint: cert_presented(false).fingerprint,
            endpoint: certtrust::Candidate {
                kind: "electrum".into(),
                url: "ssl://node.local:50002".into(),
                proxy: None,
            },
        });
        f.test = "ok";
        f.test_log = "Opening Electrum connection to ssl://node.local:50002\nConnected.".into();
    }),
    ("certdelta-cert-dialog-offline-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        cert_dialog(a, None, certtrust::Phase::Error, None, Some("offline"))
    }),
    // The notification centre with failing sources grouped by cause (a synthetic freshness
    // snapshot: one changed certificate, one untrusted, one refused connection).
    ("certdelta-notifications-causes", |a| {
        crate::wallets::common::settle(a);
        let sources = serde_json::json!({"sources": [
            {"source_key": "w:1", "source_label": "Cold storage", "status": "failed", "last_error_message": CHANGED_LINE},
            {"source_key": "w:2", "source_label": "Spending", "status": "failed", "last_error_message": CHANGED_LINE},
            {"source_key": "w:3", "source_label": "Home node", "status": "failed", "last_error_message": UNTRUSTED_LINE},
            {"source_key": "w:4", "source_label": "Savings", "status": "failed", "last_error_message": "network I/O failed: connection refused"}
        ]});
        a.reads.insert(
            "ui.freshness.status".into(),
            crate::app::Reply {
                kind: "ui.freshness.status".into(),
                data: sources,
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        a.shell.toggle(crate::shell::Popup::Notifications);
    }),
    // The real flow's starting point: the backend `local-tls` (a local self-signed TLS server)
    // opened for editing. Nothing is contacted until a script presses Test / Fetch / Trust.
    ("certdelta-real-edit", |a| {
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "local-tls") {
            backend::open_edit(a, &b);
        }
        prime(a);
    }),
    // Its dialog opened from the row (the intro; nothing fetched).
    ("certdelta-real-dialog", |a| {
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "local-tls") {
            backend::open_edit(a, &b);
            certtrust::open(a, &backend::CERT_HOST, &b.id, &b.name, None);
        }
        prime(a);
    }),
    ("certdelta-real-dialog-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open_scene(a, BITCOIN);
        let list = model::backends(a.read("ui.backends.settings.list"), None);
        if let Some(b) = list.into_iter().find(|b| b.id == "local-tls") {
            backend::open_edit(a, &b);
            certtrust::open(a, &backend::CERT_HOST, &b.id, &b.name, None);
        }
        prime(a);
    }),
    // Set up on a not-yet-set-up off-device built-in: the confirmation before its first check.
    ("settings-ai-setup-confirm", |a| {
        open_scene(a, AI);
        a.settings.open.insert("set-ai-notsetup".into(), true);
        ai::check_many(a, vec!["codex".into()]);
    }),
    ("settings-ai-expanded", |a| {
        open_scene(a, AI);
        a.settings.open.insert("set-ai-card-ollama".into(), true);
        a.settings.open.insert("set-ai-notsetup".into(), true);
    }),
    // SYNTHETIC: a book with no provider rows left still offers the removed subscription apps,
    // without a remove button.
    ("settings-ai-no-rows", |a| {
        open_scene(a, AI);
        a.reads.insert(
            "ai.providers.list".into(),
            crate::app::Reply {
                kind: "ai.providers.list".into(),
                data: serde_json::json!({"providers": []}),
                error: None,
                error_detail: serde_json::Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        a.settings.open.insert("set-ai-notsetup".into(), true);
    }),
    // SYNTHETIC: **Check**'s question for a provider with a long unbroken name: the title wraps.
    ("settings-ai-check-long-name", |a| {
        open_scene(a, AI);
        let name = "SelfHostedInferenceGatewayInternalExampleCompanyClusterEuCentral1Node7";
        // Worded as a press would word it: in the language the app is drawn in.
        crate::i18n::set_lang(a.prefs.lang);
        dialogs::confirm(
            a,
            controls::Ask::tc("settings:ai.checkConfirm", 1, &[("names", name)]),
            dialogs::Confirmed::CheckProviders(vec![]),
        );
    }),
    // SYNTHETIC: **Check**'s question for a provider whose name asks a question of its own:
    // the name stays whole in the title.
    ("settings-ai-check-question-name", |a| {
        open_scene(a, AI);
        crate::i18n::set_lang(a.prefs.lang);
        dialogs::confirm(
            a,
            controls::Ask::tc(
                "settings:ai.checkConfirm",
                1,
                &[("names", "Which model? Local")],
            ),
            dialogs::Confirmed::CheckProviders(vec![]),
        );
    }),
    // SYNTHETIC: **Check all**'s one question for many off-device providers: in a short window
    // the names scroll above the buttons, which stay in reach.
    ("settings-ai-check-all-long", |a| {
        open_scene(a, AI);
        let names = (1..=40)
            .map(|i| format!("Self-hosted inference gateway {i}"))
            .collect::<Vec<_>>();
        crate::i18n::set_lang(a.prefs.lang);
        dialogs::confirm(
            a,
            controls::Ask::tc(
                "settings:ai.checkConfirm",
                names.len(),
                &[("names", &names.join(", "))],
            ),
            dialogs::Confirmed::CheckProviders(vec![]),
        );
    }),
    // External agents' host setup: a terminal command, a pasted config and Maple Work's Command
    // line. They show while the book's agent preference has agents on
    // (`KASSIBER_AGENT_ACCESS_FILE`).
    ("settings-ai-agents", |a| open_scene(a, AI)),
    ("settings-ai-agents-vscode", |a| {
        a.settings.prefs.agent_host = "vscode";
        open_scene(a, AI);
    }),
    ("settings-ai-agents-maple", |a| {
        a.settings.prefs.agent_host = "maple";
        open_scene(a, AI);
    }),
    // The pages' Advanced folds opened (and the book-network connection list).
    ("settings-market-advanced", |a| {
        open_scene(a, MARKET);
        a.settings.open.insert(market::ADVANCED.into(), true);
    }),
    ("settings-security-advanced", |a| {
        open_scene(a, SECURITY);
        a.settings.open.insert("set-adv-security".into(), true);
    }),
    ("settings-data-advanced", |a| {
        open_scene(a, DATA);
        a.settings.open.insert(data::ADVANCED.into(), true);
    }),
    ("settings-bitcoin-connections", |a| {
        open_scene(a, BITCOIN);
        a.settings.open.insert(network::ADVANCED.into(), true);
        a.settings.open.insert("set-bn-wallets".into(), true);
    }),
    ("settings-bitcoin-network-chosen", |a| {
        open_scene(a, BITCOIN);
        network::preview_choice(a, "main");
    }),
    // Outcome rows with their × (synthetic outcomes: nothing is imported or written).
    ("settings-market-imported", |a| {
        open_scene(a, MARKET);
        a.settings.open.insert(market::ADVANCED.into(), true);
        a.settings.market.import_error = Some(t("settings:marketData.importPathError"));
        a.settings.market.import_result = Some(json!({
            "totals": {"pairs": 1, "samples": 1440, "skipped_rows": 0, "skipped_files": 0},
            "summary": [{"pair": "BTC-EUR", "first_timestamp": "2025-01-01T00:00:00Z", "last_timestamp": "2025-01-01T23:59:00Z", "samples": 1440, "granularity": "minute"}],
        }));
    }),
    ("settings-data-plain-upgrades", |a| {
        open_scene(a, DATA);
        a.settings.backup.inventory_ticket = None;
        a.settings.backup.inventory = Some(json!({
            "database_encrypted": false,
            "restore_bytes": 23330816,
            "upgrade_bytes": 30932992, "checkpoint_bytes": 0,
            "checkpoints": [
                {"id":"1798239600000-00000000000000000000000000000001-plain-upgrade","size_bytes":15859712,"upgrade":true,"encrypted":false},
                {"id":"1795215600000-00000000000000000000000000000002-plain-upgrade","size_bytes":15073280,"upgrade":true,"encrypted":false}
            ]
        }));
    }),
    ("settings-data-upgrades", |a| {
        open_scene(a, DATA);
        a.settings.backup.inventory_ticket = None;
        a.settings.backup.inventory = Some(json!({
            "database_encrypted": true,
            "restore_bytes":15859712, "upgrade_bytes": 15859712, "checkpoint_bytes": 0,
            "checkpoints": [{"id":"1798239600000-00000000000000000000000000000001-upgrade","size_bytes":15859712,"upgrade":true}]
        }));
    }),
    ("settings-data-restore-protection", |a| {
        open_scene(a, DATA);
        a.settings.backup.mode = Some("restore");
        a.settings.backup.preview = Some(json!({
            "target_data_root": "Demo / Personal",
            "target": {"book_count":1,"books":["Personal"]},
            "incoming": {"book_count":1,"books":["Personal"]},
            "attachments_files":3,
            "replaces":["kassiber.sqlite3","attachments","config/settings.json"],
            "requires_protection_confirmation":true,
            "current_protection":"security_key",
            "incoming_protection":"passphrase"
        }));
    }),
    ("settings-data-backup-done", |a| {
        open_scene(a, DATA);
        a.settings.open.insert(data::ADVANCED.into(), true);
        a.settings.backup.message = Some(crate::i18n::tr(
            "settings:backup.exported",
            &[("path", "/tmp/kassiber-backup.kbk")],
        ));
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_honours_section_guards_and_unsaved_form_changes() {
        let mut a = crate::app::tests::quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.prefs.developer_tools = false;
        a.locked = false;
        open_section(&mut a, "bitcoin#addBackend");
        assert!(a.settings.backend.open);
        a.settings.backend.name.text = "unsaved".into();
        a.settings.query.text = "lightning".into();
        assert!(
            matches_query(&a)
                .iter()
                .all(|r| !r.href.starts_with("/settings/lightning"))
        );
        open_section(&mut a, "lightning#addBackend");
        assert!(a.settings.discard.is_none());
        assert_eq!(current(&a), BITCOIN);
        a.settings.query.text = "clipboard".into();
        let hit = matches_query(&a).remove(0);
        assert_eq!(hit.href, "/settings/privacy#clearClipboard");
        jump(&mut a, &hit.href);
        assert!(matches!(a.settings.discard, Some(subpage::After::Link(_))));
        back(&mut a);
        assert!(a.settings.backend.open);
        assert_eq!(a.settings.backend.name.text, "unsaved");
        jump(&mut a, &hit.href);
        subpage::discard_confirmed(&mut a);
        assert_eq!(current(&a), PRIVACY);
        assert_eq!(
            a.settings.pending_anchor.map(|p| p.0),
            Some("clearClipboard")
        );
        assert!(a.settings.query.text.is_empty());
    }

    fn settings_runtime(size: (f32, f32)) -> rune::Runtime<App> {
        let spec = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new("Kassiber", size, crate::app::tests::quiet_app, crate::view)
        });
        let mut rt = spec.headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Book".into(),
            ..Default::default()
        });
        rt.state.locked = false;
        rt.state.route = crate::app::Route("/transactions?test=1".into());
        rt
    }

    #[test]
    fn parent_link_sits_above_the_aligned_form_title_and_guards_edits() {
        for size in [(980., 700.), (1440., 960.)] {
            let mut rt = settings_runtime(size);
            rt.state.prefs.developer_tools = true;
            let heading = |rt: &mut rune::Runtime<App>, key: &str| {
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
                rt.elements()
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            rt.state.navigate("/settings/appearance");
            let reference = heading(&mut rt, "set-heading");
            assert!(reference[2] > size.0 * 0.5);
            for (i, section) in SECTIONS.iter().enumerate() {
                if visible(&rt.state, i) {
                    rt.update(|a, _| assert!(open_index(a, i)));
                    assert_eq!(
                        heading(&mut rt, "set-heading"),
                        reference,
                        "{}",
                        section.slug
                    );
                }
            }
            rt.update(|a, _| {
                assert!(open_index(a, BITCOIN));
                backend::open_add(a, Some("electrum"));
            });
            let form = heading(&mut rt, "set-form-heading");
            let parent = heading(&mut rt, "set-page-back");
            assert_eq!(parent[0], reference[0]);
            assert_eq!(form[0], reference[0]);
            assert_eq!(form[2], reference[2]);
            assert!(form[1] > parent[1] + parent[3]);
            rt.update(|a, _| a.settings.backend.name = rune::TextEdit::new("Draft"));
            rt.frame(1. / 60.);
            rt.click("set-page-back");
            assert_eq!(rt.state.settings.discard, Some(subpage::After::Back));
            rt.frame(1. / 60.);
            rt.click("set-discard-cancel");
            assert_eq!(rt.state.settings.backend.name.text, "Draft");
            rt.frame(1. / 60.);
            rt.click("set-page-back");
            rt.frame(1. / 60.);
            rt.click("set-discard-ok");
            assert!(subpage::active(&rt.state).is_none());
            assert_eq!(current(&rt.state), BITCOIN);
        }
    }

    #[test]
    fn settings_owns_the_window_and_returns_to_the_calling_route() {
        let size = (980., 700.);
        let mut rt = settings_runtime(size);
        rt.state.back.push(crate::app::Route("/overview".into()));
        rt.state.forward.push(crate::app::Route("/reports".into()));
        rt.state.navigate("/settings/appearance");
        let frame = |rt: &mut rune::Runtime<App>| {
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
        };
        frame(&mut rt);
        let elements = rt.elements();
        let rect = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("set-page"))
            .unwrap()
            .rect;
        assert_eq!(rect, [0., 0., size.0, size.1]);
        assert!(!elements.iter().any(|e| matches!(
            e.key.as_deref(),
            Some("set-dialog" | "set-backdrop" | "sh-settings" | "page-panel")
        )));
        let key = |rt: &mut rune::Runtime<App>, key| {
            rt.key(KeyEvent {
                key,
                mods: Default::default(),
            });
            frame(rt);
        };
        key(&mut rt, Key::Command('k'));
        key(&mut rt, Key::Text("privacy".into()));
        assert!(rt.state.shell.popup.is_none());
        let next = matches_query(&rt.state)[1].href.clone();
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Enter);
        let anchor = next.split_once('#').unwrap().1;
        assert_eq!(rt.state.settings.pending_anchor.map(|p| p.0), Some(anchor));
        key(&mut rt, Key::Command('f'));
        key(&mut rt, Key::Text("clipboard".into()));
        assert_eq!(rt.state.settings.query.text, "clipboard");
        key(&mut rt, Key::Enter);
        assert_eq!(current(&rt.state), PRIVACY);
        assert!(rt.state.settings.query.text.is_empty());
        rt.click("set-nav-appearance");
        frame(&mut rt);
        assert_eq!(current(&rt.state), APPEARANCE);
        rt.click("set-close");
        frame(&mut rt);
        assert!(!rt.state.shell.settings_open);
        assert_eq!(rt.state.route.0, "/transactions?test=1");
        assert_eq!(rt.state.back[0].0, "/overview");
        assert_eq!(rt.state.forward[0].0, "/reports");
    }

    fn shortcut(rt: &mut rune::Runtime<App>, key: char, shift: bool) {
        rt.key(KeyEvent {
            key: Key::Command(key),
            mods: rune::Mods {
                cmd: true,
                ctrl: !cfg!(target_os = "macos"),
                logo: cfg!(target_os = "macos"),
                shift,
                ..Default::default()
            },
        });
        rt.frame(1. / 60.);
    }

    #[test]
    fn backend_save_resumes_only_a_pending_destination_on_success() {
        use crate::native::intent::{Intent, dispatch};

        for case in ["success", "cancel", "failure"] {
            let mut a = crate::app::tests::quiet_app();
            a.onboarding.identity = Some(Default::default());
            a.reads.insert(
                "ui.profiles.snapshot".into(),
                crate::scene_reply(json!({"activeProfileId":"p"}), None),
            );
            a.route = crate::app::Route("/transactions".into());
            open_section(&mut a, "bitcoin#addBackend");
            a.settings.backend.name.text = "Edited".into();
            a.settings.backend.saving = true;
            let id = backend::submit_save(&mut a, "ui.backends.create", json!({}), None);
            let intent = Intent::Navigate("/reports");
            dispatch(&mut a, &intent);
            assert!(a.settings.discard.is_none());
            assert_eq!(
                a.settings
                    .pending_navigation
                    .as_ref()
                    .map(|(after, _)| after),
                Some(&subpage::After::Native(intent))
            );
            if case == "cancel" {
                back(&mut a);
                assert_eq!(a.settings.discard, Some(subpage::After::Back));
                back(&mut a);
                assert!(a.settings.discard.is_none());
                assert!(a.settings.pending_navigation.is_none());
            }
            a.deliver_as(
                "settings.backend_save",
                &id,
                crate::scene_reply(json!({}), (case == "failure").then_some("Failed")),
            );
            subpage::poll(&mut a, &mut Tx::default());
            assert_eq!(a.settings.backend.open, case == "failure");
            assert_eq!(a.settings.discard.is_some(), case == "failure");
            assert_eq!(showing(&a), case != "success");
            assert_eq!(
                a.route.path(),
                if case == "success" {
                    "/reports"
                } else {
                    "/transactions"
                }
            );
        }
    }

    #[test]
    fn backend_fields_stay_fixed_until_save_finishes() {
        let mut rt = settings_runtime((980., 700.));
        rt.state.navigate("/settings/bitcoin#addBackend");
        rt.frame(1. / 60.);
        rt.update(|_, tx| tx.focus("set-be-name", true));
        rt.frame(1. / 60.);
        let original = rt.state.settings.backend.name.text.clone();
        rt.update(|a, _| a.settings.backend.saving = true);
        rt.frame(1. / 60.);
        rt.key(KeyEvent {
            key: Key::Text("changed".into()),
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert_eq!(rt.state.settings.backend.name.text, original);
        rt.update(|a, tx| {
            a.settings.backend.saving = false;
            tx.focus("set-be-name", true);
        });
        rt.frame(1. / 60.);
        rt.key(KeyEvent {
            key: Key::Text("changed".into()),
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert!(rt.state.settings.backend.name.text.contains("changed"));
    }

    #[test]
    fn paired_wallet_precedes_journal_processing_after_a_backend_save() {
        let mut a = crate::app::tests::quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(json!({"activeProfileId":"p"}), None),
        );
        open_section(&mut a, "bitcoin#addBackend");
        a.settings.backend.name.text = "Node".into();
        a.settings.backend.saving = true;
        let id = backend::submit_save(
            &mut a,
            "ui.backends.create",
            json!({}),
            Some(json!({"backend":"Node"})),
        );
        subpage::leave(
            &mut a,
            subpage::After::Native(crate::native::intent::Intent::Action("process-journals")),
        );
        assert!(a.settings.pending_navigation.is_some());
        assert!(a.settings.discard.is_none());
        a.sent.clear();
        a.deliver_as(
            "settings.backend_save",
            &id,
            crate::scene_reply(json!({}), None),
        );
        subpage::poll(&mut a, &mut Tx::default());
        let position = |name| a.sent.iter().position(|(kind, _)| kind == name).unwrap();
        assert!(position("ui.wallets.create") < position("ui.journals.process"));
    }

    #[test]
    fn late_backend_reply_cannot_release_another_editors_navigation() {
        use crate::native::intent::{Intent, dispatch};

        for error in [None, Some("Old save failed")] {
            let mut a = crate::app::tests::quiet_app();
            a.onboarding.identity = Some(Default::default());
            a.reads.insert(
                "ui.profiles.snapshot".into(),
                crate::scene_reply(json!({"activeProfileId":"p"}), None),
            );
            let start = |a: &mut App, name: &str| {
                open_section(a, "bitcoin#addBackend");
                a.settings.backend.name.text = name.into();
                a.settings.backend.saving = true;
                backend::submit_save(
                    a,
                    "ui.backends.create",
                    json!({"name":name}),
                    Some(json!({"backend":name})),
                )
            };
            let old = start(&mut a, "A");
            subpage::leave(&mut a, subpage::After::Back);
            subpage::discard_confirmed(&mut a);
            let new = start(&mut a, "B");
            let intent = Intent::Navigate("/reports");
            dispatch(&mut a, &intent);
            a.sent.clear();
            a.deliver_as(
                "settings.backend_save",
                &old,
                crate::scene_reply(json!({}), error),
            );
            subpage::poll(&mut a, &mut Tx::default());
            assert!(a.settings.backend.open && a.settings.backend.saving);
            assert!(a.settings.backend.test_log.is_empty());
            assert_eq!(
                a.toasts.last().unwrap().body,
                error.map(|_| crate::i18n::t("connections:add.core.saveFailed"))
            );
            assert_eq!(
                a.toasts.last().unwrap().tone,
                if error.is_some() {
                    ToastTone::Error
                } else {
                    ToastTone::Success
                }
            );
            assert!(a.settings.discard.is_none());
            assert_eq!(
                a.settings
                    .pending_navigation
                    .as_ref()
                    .map(|(after, _)| after),
                Some(&subpage::After::Native(intent))
            );
            let wallet = a.sent.iter().find(|(kind, _)| kind == "ui.wallets.create");
            assert_eq!(
                wallet.map(|(_, args)| &args["backend"]),
                error.is_none().then_some(&json!("A"))
            );
            a.deliver_as(
                "settings.backend_save",
                &new,
                crate::scene_reply(json!({}), None),
            );
            subpage::poll(&mut a, &mut Tx::default());
            assert!(!showing(&a));
            assert_eq!(a.route.path(), "/reports");
            assert!(a.settings.backend_saves.is_empty());
        }
    }

    #[test]
    fn native_shortcuts_respect_focused_edits_and_wait_for_discard() {
        use crate::native::intent::Intent;

        let mut rt = settings_runtime((980., 700.));
        rt.state.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(json!({"activeProfileId":"p"}), None),
        );
        rt.state.navigate("/settings/bitcoin#addBackend");
        rt.frame(1. / 60.);
        rt.update(|_, tx| tx.focus("set-be-name", true));
        rt.frame(1. / 60.);
        shortcut(&mut rt, 'a', false);
        rt.key(KeyEvent {
            key: Key::Text("draft".into()),
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        shortcut(&mut rt, 'a', false);
        assert_eq!(rt.state.settings.backend.name.selected(), "draft");
        assert!(rt.state.settings.discard.is_none());

        rt.state.busy.syncing = true;
        shortcut(&mut rt, 'r', false);
        assert!(!rt.state.shell.sync_card_open);
        rt.state.busy.syncing = false;
        shortcut(&mut rt, '1', false);
        assert_eq!(
            rt.state.settings.discard,
            Some(subpage::After::Native(Intent::Navigate("/overview")))
        );
        assert_eq!(rt.state.route.path(), "/transactions");
        assert!(rt.state.back.is_empty());
        rt.click("set-discard-cancel");
        rt.frame(1. / 60.);
        assert!(rt.state.settings.discard.is_none());
        assert_eq!(rt.state.settings.backend.name.text, "draft");

        rt.update(|_, tx| tx.focus("set-be-name", true));
        rt.frame(1. / 60.);
        shortcut(&mut rt, 'a', true);
        assert!(rt.state.wallets.add.deferred.is_none());
        assert_eq!(rt.state.route.path(), "/transactions");
        assert_eq!(
            rt.state.settings.discard,
            Some(subpage::After::Native(Intent::Action("add-wallet")))
        );
        shortcut(&mut rt, '1', false);
        rt.click("set-discard-ok");
        rt.frame(1. / 60.);
        assert!(!showing(&rt.state));
        assert_eq!(rt.state.route.path(), "/connections");
        assert_eq!(rt.state.wallets.add.deferred, Some("descriptor"));
        rt.state.go_back();
        assert_eq!(rt.state.route.0, "/transactions?test=1");

        rt.state.navigate("/settings/privacy");
        rt.frame(1. / 60.);
        shortcut(&mut rt, '1', false);
        assert_eq!(rt.state.route.path(), "/overview");
        assert!(!showing(&rt.state));
    }

    #[test]
    fn welcome_drops_settings_shortcuts_links_and_menu_even_with_a_cached_profile() {
        use crate::native::menu;

        let mut rt = settings_runtime((980., 700.));
        crate::onboarding::enter_welcome_with(&mut rt.state, false);
        rt.state.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(json!({"activeProfileId":"stale"}), None),
        );
        rt.frame(1. / 60.);
        shortcut(&mut rt, ',', false);
        shortcut(&mut rt, 'k', false);
        assert!(rt.state.shell.popup.is_none());
        assert!(!rt.state.shell.settings_open);
        assert!(!menu::MenuState::of(&rt.state).enabled(menu::Gate::Workspace));
        rt.update(|a, tx| {
            menu::fire(a, tx, menu::OPEN_SETTINGS);
            menu::fire(a, tx, "kassiber:settings:data");
            a.navigate("/settings/book");
        });
        rt.frame(1. / 60.);
        assert!(crate::onboarding::shows(&rt.state));
        assert!(!rt.state.shell.settings_open);
        assert!(rt.state.settings.pending_anchor.is_none());
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("set-page"))
        );
        step(&mut rt.state);
        assert!(!rt.state.settings.was_open);
        assert!(rt.state.settings.busy.is_empty());
        rt.state.onboarding.identity = Some(Default::default());
        assert!(!showing(&rt.state));
    }

    #[test]
    fn history_keys_step_out_of_settings_and_lock_drops_the_draft() {
        let mut rt = settings_runtime((980., 700.));
        rt.state.back.push(crate::app::Route("/overview".into()));
        rt.state.forward.push(crate::app::Route("/reports".into()));
        rt.state.navigate("/settings/bitcoin#addBackend");
        rt.state.settings.query = rune::TextEdit::new("market");
        rt.state.go_forward();
        assert_eq!(rt.state.route.0, "/transactions?test=1");
        rt.state.go_back();
        assert!(rt.state.settings.query.text.is_empty());
        assert!(rt.state.settings.backend.open);
        rt.state.go_back();
        assert!(!rt.state.settings.backend.open);
        assert!(showing(&rt.state));
        rt.frame(1. / 60.);
        rt.key(KeyEvent {
            key: Key::Command('['),
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert!(!showing(&rt.state));
        assert_eq!(rt.state.route.0, "/transactions?test=1");
        rt.state.navigate("/settings/bitcoin#addBackend");
        rt.state.settings.backend.name.text = "draft".into();
        rt.frame(1. / 60.);
        rt.key(KeyEvent {
            key: Key::Command('l'),
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        assert!(rt.state.locked);
        assert!(!rt.state.settings.backend.open);
        assert!(rt.state.settings.backend.name.text.is_empty());
        rt.state.navigate("/settings/privacy");
        assert!(!rt.state.shell.settings_open);
    }

    #[test]
    fn a_late_book_snapshot_only_opens_the_requested_page_once() {
        let mut a = crate::app::tests::quiet_app();
        a.onboarding.identity = Some(Default::default());
        let reply = crate::scene_reply(
            json!({
                "activeWorkspaceId":"w", "activeProfileId":"p",
                "workspaces":[{"id":"w","profiles":[{"id":"p","name":"Example"}]}]
            }),
            None,
        );
        on_reply(&mut a, "app.profiles", &reply);
        assert!(!a.reports.books.form.page);
        open_section(&mut a, "book#bookCostBasis");
        assert_eq!(
            a.settings.pending_anchor.map(|(k, _)| k),
            Some("bookCostBasis")
        );
        on_reply(&mut a, "app.profiles", &reply);
        assert!(a.reports.books.form.page);
        assert_eq!(a.reports.books.form.profile_id, "p");
        let count = a.pending.len();
        on_reply(&mut a, "app.profiles", &reply);
        assert_eq!(a.pending.len(), count);
    }

    #[test]
    fn book_links_wait_for_review_and_save_to_finish() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.books.form.page = true;
        a.reports.books.form.base = Some(Default::default());
        a.reports.books.form.preview = Some(Default::default());
        assert!(!search::anchor_ready(&a, "bookCostBasis"));
        crate::reports::books::settings::back(&mut a);
        assert!(search::anchor_ready(&a, "bookCostBasis"));
        a.reports.books.submitting = true;
        assert!(!search::anchor_ready(&a, "bookCostBasis"));
    }
}
