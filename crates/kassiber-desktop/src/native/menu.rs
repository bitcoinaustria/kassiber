//! The native menu bar (`build_app_menu`, `handle_app_menu_event`, `set_menu_state` in
//! src-tauri lib.rs): every item with its id, accelerator and enabled state, kept in step with
//! the app as AppShell's `set_menu_state` effect keeps Tauri's.
//!
//! Hosts without a native menu use the searchable command list. Rune's own items stay: the app menu (About, Services, Hide…, Quit), the Edit menu
//! (Undo … Select All, as Tauri's) and the Window menu's Minimize/Close, which this menu joins.
//! Items whose key the window also handles let the window see it first (`keys_first`), as a web
//! page sees a key before WKWebView hands it to the menu; [`on_key`] fires every item by its
//! accelerator when nothing else took the key, so the accelerators (and their gates) work the
//! same where Rune has no menu bar.

use rune::{Key, KeyEvent, MenuItem, Shortcut, Tx};

use super::intent::{Intent, dispatch, has_workspace};
use crate::app::App;
use crate::i18n::{Lang, t_in, tr_in};
use crate::wallets::detail::{
    Tab,
    menu::{self as wallet, Action},
};

const DOCS_URL: &str = "https://github.com/bitcoinaustria/kassiber#readme";
const ISSUES_URL: &str = "https://github.com/bitcoinaustria/kassiber/issues";

/// How an item's label is translated: a key in the shared i18n bundles, or empty for a separator.
#[derive(Clone, Copy, Debug)]
pub enum Text {
    Key(&'static str),
    Empty,
}

impl Text {
    pub fn get(self, lang: Lang) -> String {
        match self {
            Text::Key(k) => t_in(k, lang),
            Text::Empty => String::new(),
        }
    }
}

/// `set_menu_state`'s groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Always,
    /// `workspace_gated`: a book is open and not locked.
    Workspace,
    /// Settings replaces the shell that shows maintenance progress and recovery.
    Maintenance,
    /// The View menu's Assistant: AI features on, and the workspace gate.
    Assistant,
    /// Help › Logs: developer tools on, and the workspace gate.
    Logs,
    Wallet(Action),
}

/// Where an item goes: Rune's app menu, or a named top-level menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    App,
    Menu(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Tauri's menu id (`kassiber:…`); empty for a separator.
    pub id: &'static str,
    pub place: Place,
    pub text: Text,
    /// Tauri's accelerator as Rune parses it (`cmd` is ⌘ on macOS, Ctrl elsewhere).
    pub accel: Option<&'static str>,
    pub gate: Gate,
    /// Placed right after this item (a Rune item's id, or a standard item's AppKit action).
    pub after: Option<&'static str>,
}

const fn item(
    id: &'static str,
    place: Place,
    text: Text,
    accel: Option<&'static str>,
    gate: Gate,
) -> Entry {
    Entry {
        id,
        place,
        text,
        accel,
        gate,
        after: None,
    }
}

const fn sep(place: Place) -> Entry {
    Entry {
        id: "",
        place,
        text: Text::Empty,
        accel: None,
        gate: Gate::Always,
        after: None,
    }
}

pub const CHECK_UPDATES: &str = "kassiber:check-updates";
pub const VERIFY_DOWNLOAD: &str = "kassiber:verify-download";
pub const VERIFY_REPORT: &str = "kassiber:verify-report";
pub const OPEN_SETTINGS: &str = "kassiber:settings";
pub const SHORTCUTS: &str = "kassiber:shortcuts";
pub const SEARCH: &str = "kassiber:search";
pub const FIND: &str = "kassiber:find";
pub const SIDEBAR: &str = "kassiber:sidebar";
pub const RESCAN: &str = "kassiber:full-rescan";
pub const REFRESH: &str = "kassiber:refresh";
pub const LOCK: &str = "kassiber:lock";
pub const FULLSCREEN: &str = "kassiber:window:toggle-fullscreen";
pub const CLOSE: &str = "kassiber:window:close";
pub const MINIMIZE: &str = "kassiber:window:minimize";
pub const ZOOM: &str = "kassiber:window:zoom";
pub const FOCUS: &str = "kassiber:window:focus";
pub const QUIT: &str = "kassiber:quit";
pub const HELP_DOCS: &str = "kassiber:help:docs";
pub const HELP_ISSUES: &str = "kassiber:help:issues";

const FILE: Place = Place::Menu("File");
const VIEW: Place = Place::Menu("View");
const WALLET: Place = Place::Menu("Wallet");
const FLOWS: Place = Place::Menu("Workflows");
const SETTINGS: Place = Place::Menu("Settings");
const WINDOW: Place = Place::Menu("Window");
const HELP: Place = Place::Menu("Help");

use Gate::{Always, Assistant, Logs, Maintenance, Workspace};

/// One command table for native menus and keyboard shortcuts.
pub static ENTRIES: &[Entry] = &[
    // Kassiber: About · Check for Updates… · Verify Download… · — · Settings... · — · Services …
    // Quit (Rune's).
    #[cfg(target_os = "macos")]
    item(
        CHECK_UPDATES,
        Place::App,
        Text::Key("chrome:nativeMenu.checkUpdates"),
        None,
        Always,
    ),
    #[cfg(target_os = "macos")]
    item(
        VERIFY_DOWNLOAD,
        Place::App,
        Text::Key("chrome:nativeMenu.verifyDownload"),
        None,
        Always,
    ),
    #[cfg(target_os = "macos")]
    sep(Place::App),
    #[cfg(target_os = "macos")]
    item(
        OPEN_SETTINGS,
        Place::App,
        Text::Key("chrome:nativeMenu.settings"),
        Some("cmd+,"),
        Workspace,
    ),
    #[cfg(not(target_os = "macos"))]
    item(
        OPEN_SETTINGS,
        FILE,
        Text::Key("chrome:nativeMenu.settings"),
        Some("cmd+,"),
        Workspace,
    ),
    #[cfg(not(target_os = "macos"))]
    sep(FILE),
    // File
    #[cfg(not(target_os = "macos"))]
    item(
        CHECK_UPDATES,
        FILE,
        Text::Key("chrome:nativeMenu.checkUpdates"),
        None,
        Always,
    ),
    #[cfg(not(target_os = "macos"))]
    item(
        VERIFY_DOWNLOAD,
        FILE,
        Text::Key("chrome:nativeMenu.verifyDownload"),
        None,
        Always,
    ),
    item(
        VERIFY_REPORT,
        FILE,
        Text::Key("chrome:nativeMenu.verifyReport"),
        None,
        Always,
    ),
    sep(FILE),
    item(
        LOCK,
        FILE,
        Text::Key("chrome:shell.lockKassiber"),
        Some("cmd+l"),
        Workspace,
    ),
    sep(FILE),
    item(
        CLOSE,
        FILE,
        Text::Key("chrome:nativeMenu.closeWindow"),
        Some("cmd+w"),
        Always,
    ),
    #[cfg(not(target_os = "macos"))]
    sep(FILE),
    #[cfg(not(target_os = "macos"))]
    item(
        QUIT,
        FILE,
        Text::Key("chrome:nativeMenu.quit"),
        Some("cmd+q"),
        Always,
    ),
    // View
    item(
        "kassiber:navigate:overview",
        VIEW,
        Text::Key("nav:book.overview"),
        Some("cmd+1"),
        Workspace,
    ),
    item(
        "kassiber:navigate:transactions",
        VIEW,
        Text::Key("nav:book.transactions"),
        Some("cmd+2"),
        Workspace,
    ),
    item(
        "kassiber:navigate:connections",
        VIEW,
        Text::Key("chrome:nativeMenu.walletsAndSources"),
        Some("cmd+3"),
        Workspace,
    ),
    item(
        "kassiber:navigate:books",
        VIEW,
        Text::Key("chrome:routeMeta.books.title"),
        Some("cmd+4"),
        Workspace,
    ),
    item(
        "kassiber:navigate:reports",
        VIEW,
        Text::Key("nav:book.reports"),
        Some("cmd+5"),
        Workspace,
    ),
    item(
        "kassiber:navigate:source-funds",
        VIEW,
        Text::Key("chrome:routeMeta.sourceOfFunds.title"),
        Some("cmd+6"),
        Workspace,
    ),
    sep(VIEW),
    item(
        "kassiber:navigate:journals",
        VIEW,
        Text::Key("nav:book.ledger"),
        Some("cmd+7"),
        Workspace,
    ),
    item(
        "kassiber:navigate:review",
        VIEW,
        Text::Key("nav:book.review"),
        Some("cmd+8"),
        Workspace,
    ),
    item(
        "kassiber:navigate:assistant",
        VIEW,
        Text::Key("nav:book.assistant"),
        Some("cmd+9"),
        Assistant,
    ),
    sep(VIEW),
    item(
        "kassiber:toggle-sensitive",
        VIEW,
        Text::Key("chrome:nativeMenu.cyclePrivacy"),
        Some("cmd+shift+h"),
        Always,
    ),
    sep(VIEW),
    item(
        "kassiber:ui-scale:decrease",
        VIEW,
        Text::Key("chrome:nativeMenu.smallerUi"),
        Some("cmd+-"),
        Always,
    ),
    item(
        "kassiber:ui-scale:increase",
        VIEW,
        Text::Key("chrome:nativeMenu.largerUi"),
        Some("cmd+="),
        Always,
    ),
    item(
        "kassiber:ui-scale:reset",
        VIEW,
        Text::Key("chrome:nativeMenu.defaultUiScale"),
        Some("cmd+0"),
        Always,
    ),
    sep(VIEW),
    item(
        FULLSCREEN,
        VIEW,
        Text::Key("chrome:nativeMenu.toggleFullscreen"),
        Some("f11"),
        Always,
    ),
    // Wallet
    item(
        "kassiber:workflow:add-wallet",
        WALLET,
        Text::Key("chrome:nativeMenu.addWalletConnection"),
        Some("cmd+shift+a"),
        Gate::Wallet(Action::Add),
    ),
    item(
        "kassiber:wallet:setup",
        WALLET,
        Text::Key("chrome:nativeMenu.setupWallet"),
        None,
        Gate::Wallet(Action::Setup),
    ),
    item(
        "kassiber:workflow:connections-imports",
        WALLET,
        Text::Key("chrome:nativeMenu.importFiles"),
        Some("cmd+shift+i"),
        Gate::Wallet(Action::Import),
    ),
    sep(WALLET),
    item(
        "kassiber:wallet:transactions",
        WALLET,
        Text::Key("connections:detail.tabs.transactions"),
        Some("cmd+shift+t"),
        Gate::Wallet(Action::Page(Tab::Transactions)),
    ),
    item(
        "kassiber:wallet:coins",
        WALLET,
        Text::Key("connections:detail.tabs.coins"),
        Some("cmd+shift+c"),
        Gate::Wallet(Action::Page(Tab::Coins)),
    ),
    item(
        "kassiber:wallet:details",
        WALLET,
        Text::Key("connections:detail.tabs.details"),
        Some("cmd+shift+d"),
        Gate::Wallet(Action::Page(Tab::Details)),
    ),
    sep(WALLET),
    item(
        "kassiber:wallet:sync",
        WALLET,
        Text::Key("chrome:nativeMenu.syncCurrent"),
        None,
        Gate::Wallet(Action::Sync),
    ),
    item(
        "kassiber:workflow:sync-all",
        WALLET,
        Text::Key("chrome:nativeMenu.syncAllWallets"),
        None,
        Gate::Wallet(Action::SyncAll),
    ),
    item(
        REFRESH,
        FLOWS,
        Text::Key("search:action.sync-wallets.title"),
        Some("cmd+r"),
        Gate::Wallet(Action::SyncAll),
    ),
    item(
        RESCAN,
        FLOWS,
        Text::Key("chrome:shell.refreshMenu.fullRescan"),
        Some("cmd+shift+r"),
        Gate::Wallet(Action::SyncAll),
    ),
    // Workflows
    item(
        "kassiber:workflow:process-journals",
        FLOWS,
        Text::Key("chrome:nativeMenu.processJournals"),
        Some("cmd+shift+j"),
        Maintenance,
    ),
    sep(FLOWS),
    item(
        "kassiber:workflow:open-reports",
        FLOWS,
        Text::Key("chrome:nativeMenu.reportsAndExport"),
        Some("cmd+shift+e"),
        Workspace,
    ),
    item(
        "kassiber:workflow:data-backup",
        FLOWS,
        Text::Key("chrome:nativeMenu.localDataAndBackup"),
        None,
        Workspace,
    ),
    // Settings
    item(
        "kassiber:settings:general",
        SETTINGS,
        Text::Key("settings:nav.group.general"),
        None,
        Workspace,
    ),
    sep(SETTINGS),
    item(
        "kassiber:settings:privacy",
        SETTINGS,
        Text::Key("settings:nav.section.privacy.label"),
        None,
        Workspace,
    ),
    item(
        "kassiber:settings:display",
        SETTINGS,
        Text::Key("chrome:header.display"),
        None,
        Workspace,
    ),
    item(
        "kassiber:settings:security",
        SETTINGS,
        Text::Key("onboarding:steps.security"),
        None,
        Workspace,
    ),
    item(
        "kassiber:settings:backends",
        SETTINGS,
        Text::Key("chrome:nativeMenu.syncBackends"),
        None,
        Workspace,
    ),
    item(
        "kassiber:settings:ai",
        SETTINGS,
        Text::Key("nav:book.assistant"),
        None,
        Workspace,
    ),
    item(
        "kassiber:settings:data",
        SETTINGS,
        Text::Key("chrome:nativeMenu.localData"),
        None,
        Workspace,
    ),
    // Window: Rune's Minimize (⌘M), then Zoom · — · Bring Main Window to Front. Rune's Close
    // stays below them (Rune can't drop a standard item); File › Close Window takes its ⌘W.
    #[cfg(target_os = "macos")]
    Entry {
        after: Some("performMiniaturize:"),
        ..item(
            ZOOM,
            WINDOW,
            Text::Key("chrome:nativeMenu.zoom"),
            None,
            Always,
        )
    },
    #[cfg(target_os = "macos")]
    Entry {
        after: Some(ZOOM),
        ..sep(WINDOW)
    },
    #[cfg(target_os = "macos")]
    Entry {
        after: Some(ZOOM),
        ..item(
            FOCUS,
            WINDOW,
            Text::Key("chrome:nativeMenu.bringToFront"),
            None,
            Always,
        )
    },
    #[cfg(not(target_os = "macos"))]
    item(
        MINIMIZE,
        WINDOW,
        Text::Key("chrome:nativeMenu.minimize"),
        Some("cmd+m"),
        Always,
    ),
    #[cfg(not(target_os = "macos"))]
    item(
        ZOOM,
        WINDOW,
        Text::Key("chrome:nativeMenu.zoom"),
        None,
        Always,
    ),
    #[cfg(not(target_os = "macos"))]
    sep(WINDOW),
    #[cfg(not(target_os = "macos"))]
    item(
        FOCUS,
        WINDOW,
        Text::Key("chrome:nativeMenu.bringToFront"),
        None,
        Always,
    ),
    item(
        SEARCH,
        VIEW,
        Text::Key("search:global"),
        Some("cmd+k"),
        Maintenance,
    ),
    item(
        FIND,
        VIEW,
        Text::Key("chrome:desktop.find"),
        Some("cmd+f"),
        Maintenance,
    ),
    item(
        SIDEBAR,
        VIEW,
        Text::Key("chrome:desktop.sidebar"),
        Some("cmd+b"),
        Maintenance,
    ),
    // Help
    item(
        SHORTCUTS,
        HELP,
        Text::Key("chrome:desktop.shortcuts"),
        None,
        Always,
    ),
    item(
        HELP_DOCS,
        HELP,
        Text::Key("chrome:nativeMenu.documentation"),
        None,
        Always,
    ),
    item(
        "kassiber:navigate:logs",
        HELP,
        Text::Key("nav:book.logs"),
        None,
        Logs,
    ),
    sep(HELP),
    item(
        HELP_ISSUES,
        HELP,
        Text::Key("chrome:nativeMenu.reportIssue"),
        None,
        Always,
    ),
];

/// The names of the top-level menus and of Rune's own items, in the app's language
/// (`rune::set_labels`). English keeps Rune's (and AppKit's) defaults.
pub fn rune_label(label: rune::Label<'_>, lang: Lang) -> Option<String> {
    use rune::Label as L;
    if !lang.is_german() {
        return None;
    }
    let key = match label {
        L::Menu("File") => "chrome:nativeMenu.topFile",
        L::Menu("Edit") => "chrome:nativeMenu.topEdit",
        L::Menu("Wallet") => "chrome:nativeMenu.topWallet",
        L::Menu("View") => "chrome:nativeMenu.topView",
        L::Menu("Workflows") => "chrome:nativeMenu.topWorkflows",
        L::Menu("Settings") => "chrome:nativeMenu.topSettings",
        L::Menu("Window") => "chrome:nativeMenu.topWindow",
        L::Menu("Help") => "chrome:nativeMenu.topHelp",
        L::Undo => "chrome:nativeMenu.undo",
        L::Redo => "chrome:nativeMenu.redo",
        L::Cut => "chrome:nativeMenu.cut",
        L::Copy => "chrome:nativeMenu.copy",
        L::Paste => "chrome:nativeMenu.paste",
        L::SelectAll => "chrome:nativeMenu.selectAll",
        L::Minimize => "chrome:nativeMenu.minimizeDock",
        L::Close => "chrome:nativeMenu.close",
        L::About(name) => return Some(tr_in("chrome:nativeMenu.about", lang, &[("name", name)])),
        L::Services => "chrome:nativeMenu.services",
        L::Hide(name) => return Some(tr_in("chrome:nativeMenu.hide", lang, &[("name", name)])),
        L::HideOthers => "chrome:nativeMenu.hideOthers",
        L::ShowAll => "chrome:nativeMenu.showAll",
        L::Quit(name) => return Some(tr_in("chrome:nativeMenu.quitApp", lang, &[("name", name)])),
        _ => return None,
    };
    Some(t_in(key, lang))
}

/// What `set_menu_state` is computed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuState {
    pub ai_features: bool,
    pub developer_tools: bool,
    pub has_workspace: bool,
    pub locked: bool,
    pub in_settings: bool,
    pub lang: Lang,
    pub(crate) wallet: wallet::Availability,
}

impl MenuState {
    pub fn of(app: &App) -> MenuState {
        MenuState {
            ai_features: app.prefs.ai_features,
            developer_tools: app.prefs.developer_tools,
            has_workspace: app.onboarding.identity.is_some() && has_workspace(app),
            locked: app.locked,
            in_settings: crate::settings::showing(app),
            lang: app.prefs.lang,
            wallet: wallet::Availability::of(app),
        }
    }

    /// `set_menu_state`: while locked the daemon refuses mutating calls, so the workflow items
    /// go grey with the no-workspace case.
    pub fn enabled(&self, gate: Gate) -> bool {
        let workflows = self.has_workspace && !self.locked;
        match gate {
            Gate::Always => true,
            Gate::Wallet(action) => workflows && self.wallet.enabled(action),
            Gate::Workspace => workflows,
            Gate::Maintenance => workflows && !self.in_settings,
            Gate::Assistant => self.ai_features && workflows,
            Gate::Logs => self.developer_tools && workflows,
        }
    }
}

/// `menu_action_for_id`: the items that become an intent for the app.
pub fn intent_for_id(id: &str) -> Option<Intent> {
    use Intent::*;
    Some(match id {
        CHECK_UPDATES => Action("check-for-updates"),
        VERIFY_DOWNLOAD => Action("verify-download"),
        OPEN_SETTINGS | "kassiber:settings:general" => OpenSettings(None),
        "kassiber:settings:privacy" => OpenSettings(Some("privacy")),
        "kassiber:settings:display" => OpenSettings(Some("display")),
        "kassiber:settings:security" => OpenSettings(Some("security")),
        "kassiber:settings:backends" => OpenSettings(Some("backends")),
        "kassiber:settings:ai" => OpenSettings(Some("ai")),
        "kassiber:settings:data" => OpenSettings(Some("data")),
        LOCK => Action("lock-app"),
        "kassiber:toggle-sensitive" => Action("toggle-sensitive"),
        "kassiber:ui-scale:decrease" => Action("ui-scale-decrease"),
        "kassiber:ui-scale:increase" => Action("ui-scale-increase"),
        "kassiber:ui-scale:reset" => Action("ui-scale-reset"),
        "kassiber:workflow:process-journals" => Action("process-journals"),
        "kassiber:workflow:open-reports" => Navigate("/reports"),
        "kassiber:workflow:data-backup" => OpenSettings(Some("data")),
        "kassiber:navigate:overview" => Navigate("/overview"),
        "kassiber:navigate:transactions" => Navigate("/transactions"),
        "kassiber:navigate:connections" => Navigate("/connections"),
        "kassiber:navigate:books" => Navigate("/books"),
        "kassiber:navigate:reports" => Navigate("/reports"),
        "kassiber:navigate:source-funds" => Navigate("/source-of-funds"),
        "kassiber:navigate:journals" => Navigate("/journals"),
        "kassiber:navigate:review" => Navigate("/review"),
        "kassiber:navigate:assistant" => Navigate("/assistant"),
        "kassiber:navigate:logs" => Navigate("/logs"),
        _ => return None,
    })
}

/// `handle_app_menu_event`: an item was picked (or its accelerator pressed).
pub fn fire(app: &mut App, tx: &mut Tx, id: &str) {
    let Some(entry) = ENTRIES.iter().find(|e| e.id == id) else {
        return;
    };
    if (app.native.prompt.is_some() && id != LOCK) || !MenuState::of(app).enabled(entry.gate) {
        return;
    }
    match id {
        SHORTCUTS => return super::commands::open(app, true),
        OPEN_SETTINGS => return crate::settings::open(app),
        SEARCH => {
            if !crate::wallets::private_dialog_open(app) {
                app.shell.toggle(crate::shell::Popup::Search)
            }
            return;
        }
        SIDEBAR => return crate::shell::toggle_nav(app, crate::shell::narrow_now(app)),
        FIND => return crate::shell::find::open(app, tx),
        RESCAN | REFRESH => return app.refresh_book_from_title_bar(id == RESCAN),
        _ => {}
    }
    if let Gate::Wallet(action) = entry.gate {
        wallet::run(app, tx, action);
        return;
    }
    if let Some(intent) = intent_for_id(id) {
        dispatch(app, &intent);
        return;
    }
    match id {
        VERIFY_REPORT => crate::reports::verify_file(app, tx),
        FULLSCREEN => tx.toggle_full_screen(),
        CLOSE => {
            if matches!(super::lifecycle::close(app, tx), rune::CloseResponse::Close) {
                tx.close_window()
            }
        }
        MINIMIZE => tx.minimize(),
        ZOOM => tx.toggle_maximized(),
        FOCUS => super::bring_to_front(),
        QUIT => tx.request_quit(),
        // The user picked a help link: the browser opens the fixed GitHub page.
        HELP_DOCS => drop(tx.open_url(DOCS_URL)),
        HELP_ISSUES => drop(tx.open_url(ISSUES_URL)),
        _ => {}
    }
}

/// One action per item: Rune menu actions are plain functions, so each index gets its own.
fn action<const I: usize>(app: &mut App, tx: &mut Tx) {
    fire(app, tx, ENTRIES[I].id);
}

macro_rules! actions {
    ($($i:literal)*) => { &[$(action::<$i>),*] };
}
static ACTIONS: &[fn(&mut App, &mut Tx)] = actions!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36
    37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89
);

/// The items for the current state.
pub fn items(state: &MenuState) -> Vec<MenuItem<App>> {
    crate::i18n::set_lang(state.lang);
    ENTRIES
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut m = if e.id.is_empty() {
                MenuItem::separator()
            } else {
                MenuItem::new(e.text.get(state.lang), ACTIONS[i]).id(e.id)
            };
            if let Place::Menu(name) = e.place {
                m = m.menu(name);
            }
            if let Some(a) = e.after {
                m = m.after(a);
            }
            if let Some(s) = e.accel.and_then(|a| a.parse::<Shortcut>().ok()) {
                // The window sees the key first; the item runs when nothing took it.
                m = m.key_equivalent(s).keys_first();
            }
            if !e.id.is_empty() {
                m = m.enabled(state.enabled(e.gate));
            }
            m
        })
        .collect()
}

/// The accelerator a key press is, in `Entry::accel` form.
fn accel_of(ev: &KeyEvent) -> Option<String> {
    let m = ev.mods;
    match &ev.key {
        Key::Command(c) if !m.alt => {
            let c = match c {
                '+' => '=',
                '_' => '-',
                c => *c,
            };
            Some(if m.shift && !matches!(c, '-' | '=') {
                format!("cmd+shift+{c}")
            } else {
                format!("cmd+{c}")
            })
        }
        Key::Function(n) if !m.cmd && !m.alt && !m.shift && !m.ctrl => Some(format!("f{n}")),
        _ => None,
    }
}

pub(crate) fn fire_accelerator(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(accel) = accel_of(ev) else {
        return false;
    };
    let Some(entry) = ENTRIES.iter().find(|e| e.accel == Some(accel.as_str())) else {
        return false;
    };
    fire(app, tx, entry.id);
    true
}

/// A menu accelerator no handler before took (the end of the app's key chain): the item fires
/// if it's enabled now, as its menu item would. On macOS this is also what runs for a
/// `keys_first` item when the window didn't take its key, so it never runs twice.
pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !crate::settings::showing(app) {
        return fire_accelerator(app, ev, tx);
    }
    let Some(accel) = accel_of(ev) else {
        return false;
    };
    let state = MenuState::of(app);
    let Some(e) = ENTRIES
        .iter()
        .find(|e| !e.id.is_empty() && e.accel == Some(accel.as_str()))
    else {
        return false;
    };
    // Navigation uses the discard guard. Keep other workflows off the suspended
    // page, and leave window shortcuts to Rune as before.
    if crate::settings::showing(app) {
        match (e.gate, intent_for_id(e.id)) {
            (Gate::Wallet(Action::Add), _)
            | (_, Some(Intent::Navigate(_) | Intent::OpenSettings(_))) => {}
            (Gate::Wallet(_), _) | (_, Some(_)) => return true,
            (_, None) => return false,
        }
    }
    if state.enabled(e.gate) {
        fire(app, tx, e.id);
    }
    // A disabled item still owns its accelerator: nothing else runs for it.
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_an_action_and_parses() {
        assert!(ENTRIES.len() <= ACTIONS.len());
        let mut ids = std::collections::HashSet::new();
        for e in ENTRIES.iter().filter(|e| !e.id.is_empty()) {
            assert!(ids.insert(e.id), "duplicate {}", e.id);
            if let Some(a) = e.accel {
                assert!(a.parse::<Shortcut>().is_ok(), "{a}");
            }
            if e.place == WALLET
                && let Text::Key(key) = e.text
            {
                for lang in [Lang::En, Lang::De] {
                    assert_ne!(e.text.get(lang), key);
                }
            }
            assert!(
                matches!(e.gate, Gate::Wallet(_))
                    || intent_for_id(e.id).is_some()
                    // `fire` handles these itself, because they need the window.
                    || [
                        SEARCH,FIND,SIDEBAR,SHORTCUTS,RESCAN,REFRESH,VERIFY_REPORT,
                        FULLSCREEN,
                        CLOSE,
                        MINIMIZE,
                        ZOOM,
                        FOCUS,
                        QUIT,
                        HELP_DOCS,
                        HELP_ISSUES
                    ]
                    .contains(&e.id),
                "{}",
                e.id
            );
        }
    }

    #[test]
    fn settings_disables_maintenance_even_for_an_already_queued_menu_event() {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
        );
        let normal = MenuState::of(&app);
        crate::settings::open(&mut app);
        let settings = MenuState::of(&app);
        assert!(settings.enabled(Gate::Workspace));
        app.sent.clear();
        for id in [
            "kassiber:workflow:sync-all",
            "kassiber:workflow:process-journals",
        ] {
            let entry = ENTRIES.iter().find(|e| e.id == id).unwrap();
            assert!(normal.enabled(entry.gate));
            assert!(!settings.enabled(entry.gate));
            fire(&mut app, &mut Tx::default(), id);
        }
        assert!(app.sent.is_empty());
        assert!(!app.busy.syncing && !app.busy.processing);
    }

    #[test]
    fn menu_state_matches_set_menu_state() {
        let s = |ai, dev, ws, locked| MenuState {
            ai_features: ai,
            developer_tools: dev,
            has_workspace: ws,
            locked,
            in_settings: false,
            lang: Lang::En,
            wallet: Default::default(),
        };
        assert!(s(false, false, false, false).enabled(Gate::Always));
        assert!(!s(true, true, false, false).enabled(Gate::Workspace));
        assert!(!s(true, true, true, true).enabled(Gate::Workspace));
        assert!(s(false, false, true, false).enabled(Gate::Workspace));
        assert!(!s(false, true, true, false).enabled(Gate::Assistant));
        assert!(s(true, false, true, false).enabled(Gate::Assistant));
        assert!(!s(true, false, true, false).enabled(Gate::Logs));
        assert!(s(false, true, true, false).enabled(Gate::Logs));
        assert!(!s(true, true, true, true).enabled(Gate::Logs));
    }
}
