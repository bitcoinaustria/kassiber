//! The window frame around every screen: sidebar, title bar, page panel, overlays.
//! (ui-tauri/src/components/kb/AppShell.tsx and friends.)
//!
//! Layout follows the web shell: a scalable title bar over a body row of the sidebar (16 rem, or a
//! 3 rem icon rail) and the page panel, a rounded card inset 0.375 rem from the right and
//! bottom. Popups (menus, popovers, the search palette) are one at a time (`ShellUi::popup`)
//! and mount into the overlay layer above everything.

mod blackhole;
pub(crate) mod books;
mod connections;
pub(crate) mod crash;
mod exposure;
pub mod find;
mod keys;
pub(crate) mod maint;
pub(crate) mod message_check;
mod network;
mod notifications;
pub(crate) mod overlays;
pub(crate) mod progress;
pub(crate) mod proof;
pub(crate) mod search;
pub(crate) mod sidebar;
pub(crate) mod titlebar;
pub(crate) mod transient;
pub(crate) mod wordmark;

use crate::gpu::Frost;
use rune::{Color, Cx, El, Icon, ScrollSpec, Shadow, TextEdit, col, el, row, text};
use rune_kit::Placement;
use serde_json::Value;

use crate::app::{App, Reply, ToastTone};
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;

pub use keys::on_key;
pub(crate) use network::{offline, servers_read};
pub use transient::on_leave;

/// Rune treats a zero delay from poll as a request for the next display frame.
/// Only query the native window during motion. Hidden windows just recheck visibility.
pub(crate) fn animation_delay(
    moving: bool,
    hidden: impl FnOnce() -> bool,
) -> Option<std::time::Duration> {
    moving.then(|| {
        if hidden() {
            std::time::Duration::from_millis(250)
        } else {
            std::time::Duration::ZERO
        }
    })
}

/// Which shell popup is open (only one at a time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    History(bool),
    Wallets,
    Search,
    Books,
    More,
    RefreshMenu,
    Notifications,
    Network,
    Privacy,
    Alpha,
}

/// A connection probe's outcome, by backend name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Waiting,
    Running,
    Ok,
    Failed(String),
}

/// A finished job or event for the Notifications "Recent" section (RAM only, like the web).
#[derive(Clone, Debug)]
pub struct Recent {
    pub title: String,
    pub body: Option<String>,
    pub tone: ToastTone,
    pub at: f64,
    /// The book it was filed under (`app::book_key`); shown only while that book is open.
    pub book: String,
}

/// How many Recent entries each book keeps ([`ShellUi::note`]).
pub const RECENT_PER_BOOK: usize = 20;

pub struct ShellUi {
    pub popup: Option<Popup>,
    /// The sync card is in the foreground (not "Continue in background").
    pub sync_card_open: bool,
    /// The book refresh failed condition (`book-refresh.failed`), until a run returns.
    pub sync_failed: bool,
    /// The running or failed job's progress (`activeMaintenanceProgress`).
    pub maint: Option<maint::Maint>,
    /// The book refresh in flight (its option and progress so far).
    pub run: maint::Run,
    /// The journal-processing failed condition (`journals.process-failed`), with its message.
    pub journals_failed: Option<(String, maint::JournalRetry)>,
    /// The "Skip to main content" link has keyboard focus (it shows only then, `sr-only
    /// focus:not-sr-only`).
    pub skip_focused: bool,
    pub support_open: bool,
    /// Support's "Donate sats" asks before it hands the donation page to the browser.
    pub donate_confirm: bool,
    pub message_check: Option<Box<message_check::State>>,
    pub extras_open: bool,
    /// The narrow-window rail opened by the toggle (never rewrites `prefs.nav_collapsed`).
    pub nav_peek: bool,
    pub sidebar: sidebar::Interaction,
    pub search: TextEdit,
    search_cache: std::cell::RefCell<search::Cache>,
    lookup: Option<search::Lookup>,
    pub books_filter: TextEdit,
    pub books_sel: usize,
    pub switching_profile: Option<String>,
    pub books_error: Option<String>,
    pub settings_open: bool,
    /// The Settings page's selected section (index into `settings::SECTIONS`).
    pub settings_section: usize,
    pub recent: Vec<Recent>,
    /// The open book's key (`app::book_key`), None while it is unknown (a switch, the lock).
    pub book: Option<String>,
    pub probes: Vec<(String, Probe)>,
    pub probing: bool,
    pub core_watches: crate::core_status::Watches,
    /// The connections dropdown's line whose card is open.
    pub net_line: Option<String>,
    /// The window's size as last laid out (narrow-window rail, ⌘B, palette height).
    pub window_w: f32,
    pub window_h: f32,
    /// The page panel's rect as last laid out: the refresh card's layer covers exactly it.
    pub panel_rect: [f32; 4],
    /// The animated wordmarks (nav, lock screen, Welcome, the sync card's K).
    pub marks: wordmark::Marks,
    /// The route progress seam's clock.
    pub progress: progress::Progress,
    pub proof: proof::ProofUi,
    /// The route path the leave hook last saw (`transient::on_leave`).
    pub page: String,
}

impl Default for ShellUi {
    fn default() -> Self {
        ShellUi {
            popup: None,
            sync_card_open: false,
            sync_failed: false,
            maint: None,
            run: maint::Run::default(),
            journals_failed: None,
            skip_focused: false,
            support_open: false,
            donate_confirm: false,
            message_check: None,
            extras_open: false,
            nav_peek: false,
            sidebar: Default::default(),
            search: TextEdit::new(""),
            search_cache: Default::default(),
            lookup: None,
            books_filter: TextEdit::new(""),
            books_sel: 0,
            switching_profile: None,
            books_error: None,
            settings_open: false,
            settings_section: 0,
            recent: vec![],
            book: None,
            probes: vec![],
            core_watches: Default::default(),
            probing: false,
            net_line: None,
            window_w: 0.0,
            panel_rect: [0.0; 4],
            window_h: 0.0,
            marks: Default::default(),
            progress: Default::default(),
            proof: Default::default(),
            page: String::new(),
        }
    }
}

impl ShellUi {
    pub fn close_popups(&mut self) {
        self.popup = None;
    }

    pub(crate) fn clear_search_cache(&mut self) {
        self.lookup = None;
        self.search_cache.get_mut().clear();
    }

    /// A delayed answer for the open query arrived: rank it again.
    pub(crate) fn search_answered(&mut self) {
        self.search_cache.get_mut().answered();
    }

    pub fn toggle(&mut self, p: Popup) {
        self.popup = if self.popup == Some(p) { None } else { Some(p) };
        self.net_line = None;
        if self.popup == Some(Popup::Search) {
            self.clear_search_cache();
            self.search = TextEdit::new("");
            self.search.focused = true;
        }
        if self.popup == Some(Popup::Books) {
            self.books_filter = TextEdit::new("");
            self.books_filter.focused = true;
            self.books_sel = 0;
            self.books_error = None;
        }
    }

    /// Files a Recent entry under the open book (`lib/notificationScope.ts`): while the open
    /// book is unknown nothing is filed, so no entry lands in the wrong book (the toast stays).
    pub fn note(&mut self, title: &str, body: Option<String>, tone: ToastTone, at: f64) {
        let Some(book) = self.book.clone() else {
            return;
        };
        // The same secret floor as toasts and the RAM log.
        let floor = crate::reports::diag::redact::secret_floor_text;
        self.recent.insert(
            0,
            Recent {
                title: floor(title),
                body: body.map(|b| floor(&b)),
                tone,
                at,
                book: book.clone(),
            },
        );
        // Twenty per book: a busy book does not push out another's history.
        let mut kept = 0;
        self.recent.retain(|r| {
            if r.book != book {
                return true;
            }
            kept += 1;
            kept <= RECENT_PER_BOOK
        });
    }

    /// The open book's Recent entries.
    pub fn recent_here(&self) -> impl Iterator<Item = &Recent> {
        self.recent
            .iter()
            .filter(move |r| self.book.as_deref() == Some(r.book.as_str()))
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "shell.core_status" => crate::core_status::reply(app, r),
        "shell.resolve" => search::on_resolve(app, r),
        "shell.switch_profile" => books::on_switched(app, r),
        "shell.select_project" => books::on_project_selected(app, r),
        message_check::TAG => message_check::reply(app, r),
        "shell.offline_set" => network::on_offline_set(app, r),
        t if t.starts_with("shell.probe") => network::on_probe(app, r),
        _ => {}
    }
}

/// A progress record: the book refresh's and journal run's go to their maintenance progress.
pub fn on_progress(app: &mut App, tag: &str, env: &Value) {
    maint::on_progress(app, tag, env);
}

/// Unsolicited daemon events, after `App` started the book refresh cycle the freshness and
/// watch-inbox events ask for (`app::is_book_refresh_event`). Nothing else to do here yet.
pub fn on_event(_app: &mut App, _env: &Value) {}

pub struct NavItem {
    /// i18n key of the label (`nav:book.*`); `NavItem::text` translates it.
    pub label: &'static str,
    pub icon: &'static Icon,
    pub href: &'static str,
}

impl NavItem {
    pub fn text(&self) -> String {
        t(self.label)
    }
}

pub const MAIN_NAV: &[NavItem] = &[
    NavItem {
        label: "nav:book.overview",
        icon: &I::GAUGE,
        href: "/overview",
    },
    NavItem {
        label: "nav:book.transactions",
        icon: &I::CLIPBOARD_LIST,
        href: "/transactions",
    },
    NavItem {
        label: "nav:book.swaps",
        icon: &I::ARROW_LEFT_RIGHT,
        href: "/transfers",
    },
    NavItem {
        label: "nav:book.wallets",
        icon: &I::WALLET_CARDS,
        href: "/connections",
    },
    NavItem {
        label: "nav:book.review",
        icon: &I::INBOX,
        href: "/review",
    },
    NavItem {
        label: "nav:book.reports",
        icon: &I::CHART_COLUMN,
        href: "/reports",
    },
    NavItem {
        label: "nav:book.assistant",
        icon: &I::MESSAGE_SQUARE_TEXT,
        href: "/assistant",
    },
];

/// Every page a route can show, for the title and the palette: (path, i18n key of the title).
/// `/diagnostics` only redirects to Logs in the web, so it shares Logs' title.
pub const PAGES: &[(&str, &str)] = &[
    ("/overview", "nav:book.overview"),
    ("/transactions", "nav:book.transactions"),
    ("/connections", "nav:book.wallets"),
    ("/review", "nav:book.review"),
    ("/reports", "nav:book.reports"),
    ("/assistant", "nav:book.assistant"),
    ("/activity", "nav:book.activity"),
    ("/logs", "nav:book.logs"),
    ("/transfers", "nav:book.swaps"),
    ("/journals", "nav:book.ledger"),
    ("/reconcile", "nav:book.reconcile"),
    ("/source-of-funds", "chrome:routeMeta.sourceOfFunds.title"),
    ("/exit-tax", "nav:book.exitTax"),
    ("/privacy-mirror", "nav:book.privacyMirror"),
    ("/key-exposure", "nav:book.keyExposure"),
    ("/chain-analysis", "nav:book.chainAnalysis"),
    ("/egress", "nav:book.egress"),
    ("/books", "chrome:routeMeta.books.title"),
    ("/diagnostics", "nav:book.logs"),
    ("/imports", "chrome:routeMeta.imports.title"),
    ("/custody-gaps", "nav:book.custodyGaps"),
    ("/settings", "nav:book.settings"),
];

/// The route-level guards (`routeTree.tsx` `beforeLoad`): the identity gate, the developer
/// pages (`requireDeveloperTools`) and the assistant with AI features off. Every navigation
/// passes them: `App::navigate` (through `redirect`), Back/Forward from the keyboard, the title
/// bar, mouse buttons and the history swipe (`App::go_back`/`go_forward`), native intents and
/// search. A hidden link is not an access boundary (ui-tauri/AGENTS.md).
pub fn route_guard(app: &App, path: &str) -> Option<String> {
    if let Some(target) = crate::onboarding::redirect(app, path) {
        return Some(target);
    }
    let dev_only =
        DEV_LOCKED.contains(&path) || DEV_HIDDEN.contains(&path) || path == "/diagnostics";
    if dev_only && !app.prefs.developer_tools {
        return Some("/overview".into());
    }
    if crate::assistant::owns(path) && !app.prefs.ai_features {
        return Some("/overview".into());
    }
    None
}

/// The web router's redirects (`routeTree.tsx`), applied by `App::navigate`: the target to land
/// on instead, or None to navigate as asked. Settings keeps the return route intact.
pub fn redirect(app: &mut App, to: &str) -> Option<String> {
    let path = to.split(['?', '#']).next().unwrap_or(to);
    let query = &to[path.len()..];
    // The guards first (`/settings/lightning` is the Settings page's own to refuse).
    if !path.starts_with("/settings")
        && let Some(target) = route_guard(app, path)
    {
        return Some(target);
    }
    match path {
        "/quarantine" => Some(format!("/review{query}")),
        "/tax-events" => Some("/journals".into()),
        "/transfers" | "/swaps" | "/custody-gaps" => crate::custody::redirect(app, path, query),
        "/profiles" => Some("/books".into()),
        "/assitant" => Some(
            if app.prefs.ai_features {
                "/assistant"
            } else {
                "/overview"
            }
            .into(),
        ),
        "/proof-funds" => Some("/source-of-funds".into()),
        "/diagnostics" => Some("/logs".into()),
        p if p == "/settings" || p.starts_with("/settings/") => {
            // `<slug>`, `<slug>#<anchor>` (a setting-level search result) or a legacy `#<slug>`;
            // the existing route stays out of the history stack.
            crate::settings::open_section(
                app,
                to.strip_prefix("/settings")
                    .unwrap_or("")
                    .trim_start_matches('/'),
            );
            Some(app.route.0.clone())
        }
        _ => None,
    }
}

/// Routes greyed out and inert without developer tools.
pub const DEV_LOCKED: &[&str] = &["/activity", "/custody-gaps", "/exit-tax"];
/// Routes whose rows disappear without developer tools.
pub const DEV_HIDDEN: &[&str] = &["/egress", "/logs", "/settings/lightning"];

/// The translated title of a route, in the current language. Interned so callers keep the
/// `&'static str` they had before localization (at most a few dozen strings per language).
pub fn page_title(path: &str) -> &'static str {
    let path = if path == "/" { "/overview" } else { path };
    let key = PAGES
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, k)| *k)
        .or_else(|| {
            (path == crate::wallets::columns::ROUTE).then_some("chrome:routeMeta.imports.title")
        })
        .or_else(|| {
            path.starts_with("/connections/")
                .then_some("chrome:routeMeta.walletDetail.title")
        })
        .or_else(|| {
            path.starts_with("/books/")
                .then_some("chrome:routeMeta.booksOverview.title")
        })
        .unwrap_or("chrome:shell.fallbackTitle");
    intern(t(key))
}

/// Matches and its tools share a sidebar entry but have distinct headings.
fn current_page_title(app: &App) -> String {
    if crate::assistant::expanded(app) {
        return page_title("/assistant").to_owned();
    }
    if app.route.path() == "/reports"
        && let Some(title) = crate::reports::report::document_title(app)
    {
        return title;
    }
    if app.route.0 == crate::custody::route::PAYMENTS {
        t("review:payments.title")
    } else if crate::custody::owns(app.route.path()) && app.route.0 != crate::custody::route::HOME {
        t("review:transfersPage.title")
    } else {
        page_title(app.route.path()).to_owned()
    }
}

fn intern(s: String) -> &'static str {
    thread_local! {
        static INTERNED: std::cell::RefCell<std::collections::HashSet<&'static str>> = Default::default();
    }
    INTERNED.with(|set| {
        let mut set = set.borrow_mut();
        if let Some(found) = set.get(s.as_str()) {
            return *found;
        }
        let leaked: &'static str = Box::leak(s.into_boxed_str());
        set.insert(leaked);
        leaked
    })
}

/// Navigation from a nav link (the route guard runs in `App::navigate`).
pub fn go(app: &mut App, href: &str) {
    app.navigate(href);
}

/// The page reserves just the rail width even when a temporary sidebar overlays it.
pub fn nav_folded(app: &App, cx: &Cx<App>) -> bool {
    folded_for(app, narrow(app, cx))
}

pub(crate) fn folded_for(app: &App, narrow: bool) -> bool {
    narrow || app.prefs.nav_collapsed
}

pub fn narrow(app: &App, cx: &Cx<App>) -> bool {
    narrow_at(app, cx.window_size().0)
}

/// Narrow, from the width the root last reported (key handlers have no `Cx`).
pub fn narrow_now(app: &App) -> bool {
    narrow_at(app, app.shell.window_w)
}

fn dock_width(app: &App) -> f32 {
    crate::assistant::docked_width(app) + crate::txdetail::docked_width(app)
}

fn narrow_at(app: &App, w: f32) -> bool {
    w > 0.0 && w < 1100.0 + dock_width(app)
}

/// Width inside the scrolling page's gutters. The dock shares page-panel with
/// app-main. Only estimate the sidebar and dock before the first layout.
pub(crate) fn content_width(app: &App, cx: &Cx<App>, tk: &Tk) -> f32 {
    let width = cx
        .layout_size("app-main")
        .map(|[w, _]| w)
        .filter(|w| *w > 0.)
        .unwrap_or_else(|| {
            let win = cx.window_size().0;
            let win = if win > 0. { win } else { 1440. };
            win - sidebar::width(tk, nav_folded(app, cx)) - dock_width(app) - tk.r(0.375) - 2.
        });
    (width - 2. * tk.page_pad()).max(0.)
}

/// The toggle: in a narrow window it opens the rail only for now.
pub fn toggle_nav(app: &mut App, narrow: bool) {
    app.shell.sidebar = Default::default();
    if narrow {
        app.shell.nav_peek = !app.shell.nav_peek;
    } else {
        app.shell.nav_peek = false;
        app.prefs.nav_collapsed = !app.prefs.nav_collapsed;
    }
}

/// Standard popovers reserve the border outside their list padding.
pub(crate) fn glass(tk: &Tk, content: El) -> El {
    crate::ui::popup::frame(tk, content).border_layout()
}

// ---- Glass overlay motion ----
//
// Rune plays a newly mounted subtree's entrance on its topmost new element and draws a fading
// element as one isolated layer, inside which a `backdrop_blur` sees only what that layer has
// drawn so far (nothing, under a transparent full-window wrapper). A glass surface under a
// fading layer root therefore shows its tint alone until the fade's spring settles (~0.8 s),
// then the blur pops in; leaving, the wrapper's fade drops the blur at once. So a glass surface
// is its own layer root wherever it can be (`centered`, `anchored`): its own opacity fades its
// blur with it, entering and leaving. Where a wrapper has to stay (a group of glass rows, a
// card positioned inside the page), the wrapper takes `layer_root`: it lands at once and the
// glass inside plays its own entrance.

pub(crate) use titlebar::overlay_inset as window_top_inset;

/// Keep the wash below native controls. Add the press handler and role at the call site.
pub(crate) fn window_backdrop(key: impl Into<String>, fill: Color) -> El {
    el().key(key.into())
        .pin(Some(0.0), Some(window_top_inset()), Some(0.0), Some(0.0))
        .fill(fill)
}

/// Pins a full-window surface (an expanded chart or graph, a sheet, a full-window dialog layer)
/// to the window below the title bar: `inset-x-0 top-(--kb-window-top-inset) bottom-0`.
#[allow(dead_code)] // for the expanded chart/graph and the narrow-window side sheet (other areas)
pub(crate) fn pin_below_titlebar(surface: El) -> El {
    surface.pin(Some(0.0), Some(window_top_inset()), Some(0.0), Some(0.0))
}

/// Where `DialogContent` sits (ui/dialog.tsx): `top: calc(var(--kb-window-top-inset) +
/// var(--kb-dialog-top))`, `--kb-dialog-top: max(1rem, 8vh)`.
pub(crate) fn dialog_top(tk: &Tk, win_h: f32) -> f32 {
    window_top_inset() + tk.r(1.0).max(0.08 * win_h)
}

thread_local! {
    /// Each open dialog's top (by surface key) and the window height it was placed for: a
    /// dialog keeps where it opened while its content changes, growing downward.
    static DIALOG_TOPS: std::cell::RefCell<std::collections::HashMap<String, (f32, f32)>> =
        Default::default();
}

/// The window's height as the root was last laid out (inside the same commit, so a dialog's
/// first frame already has it), else the size the root reported, else 900.
pub(crate) fn window_h(app: &App) -> f32 {
    rune::memo::layout_size("sh-root")
        .map(|[_, h]| h)
        .filter(|h| *h > 0.0)
        .unwrap_or(if app.shell.window_h > 0.0 {
            app.shell.window_h
        } else {
            900.0
        })
}

/// The wash behind a dialog (and a confirm): the window dimmed a little, the same everywhere.
pub(crate) fn dialog_wash(tk: &Tk) -> Color {
    if tk.dark {
        Color::BLACK.alpha(0.22)
    } else {
        tk.fg.alpha(0.06)
    }
}

/// The backdrop blur of a dialog's glass (`glass_surface`).
pub(crate) fn dialog_blur(tk: &Tk) -> f32 {
    if tk.dark { 16.0 } else { 12.0 }
}

/// The backdrop behind a side sheet (`bg-background/60 backdrop-blur-sm`), below the title bar,
/// the same for every sheet. Add the press handler / a11y role at the call site.
pub(crate) fn sheet_backdrop(tk: &Tk, key: impl Into<String>) -> El {
    window_backdrop(key, tk.background.alpha(0.6)).scrim_blur(4.0)
}

/// The highest a dialog sits: 1 rem under the title bar.
pub(crate) fn dialog_floor(tk: &Tk) -> f32 {
    window_top_inset() + tk.r(1.0)
}

/// Where an ordinary dialog's surface (`key`) sits: vertically centred in the window below the
/// title bar by the height it was laid out at (Rune re-runs the view inside the same commit
/// once it is measured, so the dialog opens centred). While it stays open it keeps that top and
/// grows downward, moving up only as far as it must to stay 1 rem above the bottom, never above
/// `dialog_floor`. Before its first layout (and outside a view build) it sits at
/// `dialog_top`. Give it a `max_h` of `dialog_max_h`, which does not depend on this top.
pub(crate) fn dialog_top_centered(tk: &Tk, win_h: f32, key: &str) -> f32 {
    let floor = dialog_floor(tk);
    let Some([_, h]) = rune::memo::layout_size(key) else {
        DIALOG_TOPS.with(|m| m.borrow_mut().remove(key));
        return dialog_top(tk, win_h);
    };
    let bottom = win_h - tk.r(1.0);
    let centred = (window_top_inset() + (win_h - window_top_inset() - h) * 0.5).max(floor);
    DIALOG_TOPS.with(|m| {
        let mut m = m.borrow_mut();
        let top = match m.get(key) {
            // The same window: keep the opening top unless the grown dialog would run past the
            // bottom.
            Some(&(top, at)) if (at - win_h).abs() < 0.5 => top.min(bottom - h).max(floor),
            _ => centred,
        };
        m.insert(key.to_owned(), (top, win_h));
        top
    })
}

/// The tallest an ordinary dialog grows (it scrolls inside beyond): the window less the title
/// bar and 1 rem above and below.
pub(crate) fn dialog_max_h(tk: &Tk, win_h: f32) -> f32 {
    win_h - dialog_floor(tk) - tk.r(1.0)
}

/// A wrapper that holds glass and must stay one (see above): no entrance of its own, so the
/// glass inside enters by its own transition with its blur from the first frame. It still fades
/// out as before when it goes, without the blur for those 0.2 s.
pub(crate) fn layer_root(el: El) -> El {
    el.transition(rune::Transition::asymmetric(
        rune::Transition::identity(),
        rune::Transition::opacity(),
    ))
}

/// A dialog surface `width` wide as its own layer root, centred in a `win_w` window at `top`:
/// what a full-window `row().justify_center().pt(top).child(surface)` places, without the
/// wrapper, so the surface's entrance and exit carry its blur.
pub(crate) fn centered(surface: El, win_w: f32, width: f32, top: f32) -> El {
    surface.absolute(((win_w - width) * 0.5).max(0.0), top)
}

/// `DialogContent`'s entrance (ui/dialog.tsx): `fade-in-0 zoom-in-98`, `duration-200`.
pub(crate) fn dialog_enter() -> rune::Transition {
    rune::Transition::scale(0.98)
}

/// `SheetContent side="right"` (ui/sheet.tsx): `fade-in-0 slide-in-from-right-8`, `duration-200`.
pub(crate) fn sheet_enter(tk: &Tk) -> rune::Transition {
    rune::Transition::offset(tk.r(2.0), 0.0).combined(rune::Transition::opacity())
}

/// Popover / DropdownMenu / Select content (ui/popover.tsx, dropdown-menu.tsx, select.tsx):
/// `fade-in-0 zoom-in-95` about the Radix transform origin (the trigger-facing edge at the
/// alignment point) with `slide-in-from-{toward the trigger}-2`, on `tw-animate-css`'s 150 ms.
pub(crate) fn popover_enter(tk: &Tk, side: rune::Side, align: rune::Align) -> rune::Transition {
    let along = match align {
        rune::Align::Start => 0.0,
        rune::Align::Center => 0.5,
        rune::Align::End => 1.0,
    };
    let d = tk.r(0.5);
    let ((ax, ay), (dx, dy)) = match side {
        rune::Side::Bottom => ((along, 0.0), (0.0, -d)),
        rune::Side::Top => ((along, 1.0), (0.0, d)),
        rune::Side::Left => ((1.0, along), (d, 0.0)),
        rune::Side::Right => ((0.0, along), (-d, 0.0)),
    };
    rune::Transition::scale_anchor(0.95, rune::Vec2::new(ax, ay))
        .combined(rune::Transition::offset(dx, dy))
        .springs(rune::SpringPair::new(
            rune::Spring::new(0.25, 0.0),
            rune::Spring::new(0.2, 0.0),
        ))
}

fn placement_split(p: Placement) -> (rune::Side, rune::Align) {
    use rune::{Align, Side};
    match p {
        Placement::Top => (Side::Top, Align::Center),
        Placement::TopStart => (Side::Top, Align::Start),
        Placement::TopEnd => (Side::Top, Align::End),
        Placement::Bottom => (Side::Bottom, Align::Center),
        Placement::BottomStart => (Side::Bottom, Align::Start),
        Placement::BottomEnd => (Side::Bottom, Align::End),
        Placement::Left => (Side::Left, Align::Center),
        Placement::LeftStart => (Side::Left, Align::Start),
        Placement::LeftEnd => (Side::Left, Align::End),
        Placement::Right => (Side::Right, Align::Center),
        Placement::RightStart => (Side::Right, Align::Start),
        Placement::RightEnd => (Side::Right, Align::End),
    }
}

/// `rune_kit::popover::anchored` for a glass surface, entering as the web's popovers do
/// ([`popover_enter`]) rather than appearing at once.
pub(crate) fn anchored(tk: &Tk, surface: El, anchor: &str, placement: Placement, gap: f32) -> El {
    let (side, align) = placement_split(placement);
    rune_kit::popover::anchored(&tk.kit(), surface, anchor, placement, gap)
        .transition(popover_enter(tk, side, align))
}

/// The `.kb-glass-dialog` surface without an entrance: what the Add connection dialog wears and
/// every title-bar popover now shares (owner feedback: one visual language for the nav bar's
/// overlays). `--background` at 80 % over a 16 pt (dark) / 12 pt (light) backdrop blur, 1 rem
/// corners clipping the content; dark: a `#fff` 8 % hairline, a 4 % top highlight and
/// `0 24px 72px -20px` black at 90 %; light: a foreground 10 % hairline and `0 24px 64px -24px`
/// at 65 %. (`saturate(1.14)` isn't available and is left out.)
pub(crate) fn glass_surface(tk: &Tk, content: El) -> El {
    let el = content
        .radius(tk.r(1.0))
        .frost(tk.background.alpha(0.8), dialog_blur(tk))
        .clip_rounded(tk.r(1.0));
    if tk.dark {
        el.border(1.0, Color::WHITE.alpha(0.08))
            .border_layout()
            .box_shadow(Shadow {
                y: 1.0,
                color: Color::WHITE.alpha(0.04),
                inset: true,
                ..Shadow::default()
            })
            .box_shadow(Shadow {
                y: 24.0,
                blur: 72.0,
                spread: -20.0,
                color: Color::BLACK.alpha(0.9),
                ..Shadow::default()
            })
    } else {
        el.border(1.0, tk.fg.alpha(0.10))
            .border_layout()
            .box_shadow(Shadow {
                y: 24.0,
                blur: 64.0,
                spread: -24.0,
                color: Color::BLACK.alpha(0.65),
                ..Shadow::default()
            })
    }
}

/// `.kb-glass-dialog` (palette, settings dialogs): [`glass_surface`], entering as
/// `DialogContent` does ([`dialog_enter`]); mount it as its own layer root ([`centered`]).
pub(crate) fn glass_dialog(tk: &Tk, content: El) -> El {
    glass_surface(tk, content).transition(dialog_enter())
}

/// A title-bar popover's header in the dialog's rhythm (DialogHeader `gap-2`, the title
/// `leading-none font-semibold`), one step smaller for an anchored surface: `px-4 pt-4 pb-3`,
/// the title `text-base`, an optional `text-sm` muted description, an optional trailing control
/// group, and the dialog's `border-b` under it.
pub(crate) fn popover_header(tk: &Tk, title: &str, desc: Option<&str>, trailing: Option<El>) -> El {
    let mut texts = col().grow(1.0).min_w(0.0).gap(tk.r(0.5)).child(
        text(title.to_owned())
            .font(tk.tbase(600.0).lh(tk.r(1.0)))
            .color(tk.fg)
            .role("heading")
            .level(2)
            .wrap_anywhere(),
    );
    if let Some(d) = desc {
        texts = texts.child(
            text(d.to_owned())
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    let mut r = row()
        .w_full()
        .px(tk.r(1.0))
        .pt(tk.r(1.0))
        .pb(tk.r(0.75))
        .gap(tk.r(0.75))
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .child(texts);
    if let Some(t) = trailing {
        r = r.child(t);
    }
    r
}

/// The inset around a popover menu's rows inside the 1 rem glass corners (`p-1.5`).
pub(crate) fn menu_pad(tk: &Tk) -> f32 {
    tk.r(0.375)
}

/// Mounts an anchored popup in `layer`: a scrim that closes it on an outside press, and the
/// content as a modal (Escape closes, focus stays inside, the opener gets focus back).
pub(crate) fn mount_popup(
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &str,
    anchor: &str,
    placement: Placement,
    content: El,
) {
    mount_popup_as(tk, layer, key, anchor, placement, content, true);
}

/// A Radix overlay. `modal` (DropdownMenu's default, Dialog): a scrim takes outside presses
/// and the page goes inert to pointer and assistive technology until it closes. Non-modal
/// (Popover, `DropdownMenu modal={false}`): no scrim, the page stays live and in the
/// accessibility tree; Escape, the trigger and a press on the window's background close it
/// (`sh-root`'s background press).
pub(crate) fn mount_popup_as(
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &str,
    anchor: &str,
    placement: Placement,
    content: El,
    modal: bool,
) {
    mount_popup_at(tk, layer, key, anchor, placement, content, modal, 4.0);
}

/// [`mount_popup_as`] with Radix's `sideOffset` (4 by default; the book switcher uses 6).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mount_popup_at(
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &str,
    anchor: &str,
    placement: Placement,
    content: El,
    modal: bool,
    offset: f32,
) {
    // Every shell popup wears the dialog glass ([`glass_surface`]), anchored and entering as a
    // popover ([`anchored`]).
    let mut surface =
        glass_surface(tk, content.key(format!("{key}-surface"))).focus_return(anchor.to_owned());
    if modal {
        layer.push(rune_kit::scrim(format!("{key}-scrim"), |s: &mut App| {
            s.shell.popup = None
        }));
        surface = surface.modal(true, |s: &mut App| s.shell.popup = None);
    }
    layer.push(anchored(tk, surface, anchor, placement, offset));
}

/// [`mount_popup_at`] for a dropdown menu built with [`crate::ui::popup::Popup::finish_custom`]
/// (its list keyed `{key}-surface`, the glass drawn on the list itself): the list takes the
/// menu's keys (arrows without wrapping, typeahead, Escape closing only it) and stays the one
/// `menu` in the tree; focus returns to the popup's trigger, which may differ from `anchor`
/// (the refresh caret inside its button group).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mount_menu_at(
    tk: &Tk,
    layer: &mut Vec<El>,
    key: &str,
    anchor: &str,
    placement: Placement,
    content: El,
    keys: crate::ui::popup::KeyHandler,
    modal: bool,
    offset: f32,
) {
    let back = keys.anchor().to_owned();
    let mut surface = keys.attach_to_list(glass(tk, content)).focus_return(back);
    if modal {
        layer.push(rune_kit::scrim(format!("{key}-scrim"), |s: &mut App| {
            s.shell.popup = None
        }));
        surface = surface.modal(true, |s: &mut App| s.shell.popup = None);
    }
    layer.push(anchored(tk, surface, anchor, placement, offset));
}

/// The book switcher keeps extra space after its project icon.
pub(crate) fn menu_row_spaced(
    tk: &Tk,
    key: impl Into<String>,
    glyph: &'static Icon,
    label: &str,
    shortcut: Option<&str>,
) -> El {
    menu_row(tk, key, Some(glyph), label, shortcut).gap(tk.r(1.))
}

pub(crate) fn menu_row(
    tk: &Tk,
    key: impl Into<String>,
    glyph: Option<&'static Icon>,
    label: &str,
    shortcut: Option<&str>,
) -> El {
    let mut r = row()
        .key(key.into())
        .w_full()
        .px(tk.r(0.625))
        .py(tk.r(0.5))
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.5))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .role("menuitem")
        .label(label.to_owned())
        .focusable(true);
    if let Some(g) = glyph {
        r = r.child(ic(g, tk.r(1.0), tk.muted_fg));
    }
    // Labels wrap inside the item as the web's do (a long label in a `w-60` menu takes two lines).
    r = r.child(
        text(label.to_owned())
            .font(tk.tsm(400.0))
            .color(tk.fg)
            .wrap_anywhere()
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some(s) = shortcut {
        r = r.child(menu_shortcut(tk, s));
    }
    r
}

/// A radio/checkbox menu row: the indicator column then the label.
pub(crate) fn check_row(
    tk: &Tk,
    key: impl Into<String>,
    checked: bool,
    radio: bool,
    glyph: Option<&'static Icon>,
    label: &str,
    detail: Option<&str>,
) -> El {
    // DropdownMenuRadioItem / CheckboxItem: `gap-2 rounded-sm py-1.5 pr-2 pl-8 text-sm`, the
    // indicator a `size-3.5` box at `left-2` (a `size-2` filled circle, or a `size-4` check).
    let indicator = row().size(tk.r(0.875), tk.r(0.875)).center().a11y_hidden();
    let indicator = match (checked, radio) {
        (true, true) => indicator.child(crate::ui::dot(tk.r(0.5), tk.fg)),
        (true, false) => indicator.child(ic(&I::CHECK, tk.r(1.0), tk.fg)),
        (false, _) => indicator,
    };
    // Label and detail wrap inside the item (a long German description in the `w-72` menu).
    let mut label_col = col().grow(1.0).min_w(0.0).gap(tk.r(0.125)).child(
        text(label.to_owned())
            .font(tk.tsm(400.0))
            .color(tk.fg)
            .wrap_anywhere(),
    );
    if let Some(d) = detail {
        label_col = label_col.child(
            text(d.to_owned())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    let mut content = row()
        .grow(1.0)
        .min_w(0.0)
        .ml(tk.r(0.625))
        .gap(tk.r(0.5))
        .center_y();
    if let Some(g) = glyph {
        content = content.child(ic(g, tk.r(1.0), tk.muted_fg));
    }
    let accessible = match detail {
        Some(d) => format!("{label} {d}"),
        None => label.to_owned(),
    };
    row()
        .key(key.into())
        .w_full()
        .py(tk.r(0.375))
        .pl(tk.r(0.5))
        .pr(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .role(if radio {
            "menuitemradio"
        } else {
            "menuitemcheckbox"
        })
        .focus_selected(radio && checked)
        .checked(checked)
        .label(accessible)
        .focusable(true)
        .child(indicator)
        .child(content.child(label_col))
}

/// DropdownMenuLabel: `px-2 py-1.5 text-sm font-medium`.
pub(crate) fn menu_label(tk: &Tk, label: &str) -> El {
    row()
        .w_full()
        .px(tk.r(0.5))
        .py(tk.r(0.375))
        .center_y()
        .child(
            text(label.to_owned())
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap_anywhere()
                .shrink(),
        )
}

/// DropdownMenuShortcut: `ml-auto text-xs tracking-widest text-muted-foreground`.
pub(crate) fn menu_shortcut(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.txs(400.0).tracking(tk.r(0.75) * 0.1))
        .color(tk.muted_fg)
}

/// DropdownMenuSeparator: `-mx-1 my-1 h-px bg-border`.
pub(crate) fn menu_sep(tk: &Tk) -> El {
    el().h(1.0)
        .w_full()
        .mx(-tk.r(0.25))
        .my(tk.r(0.25))
        .fill(tk.border)
}

/// The whole window: title bar over sidebar + page panel, plus overlays.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, page: El, layer: &mut Vec<El>) -> El {
    // Web keyboard semantics (this UI ports a web one): Return presses a focused button as
    // Space does, every pressable control is a Tab stop in document order, and a modal that
    // opens without an autofocus control focuses itself. Rune's default is AppKit's, where
    // Return only presses rows, links and the default button.
    cx.web_focus();
    if crate::settings::showing(app) {
        return frame(app, cx, tk, page, None, layer);
    }
    wordmark::observe(app, cx);
    let is_narrow = narrow(app, cx);
    let folded = folded_for(app, is_narrow);
    let entry_height = || (cx.window_size().1 - titlebar::height()).max(tk.r(30.));
    let main_content = if app.onboarding.import_root_error.is_some() {
        overlays::import_root_screen(app, tk, entry_height())
    } else if app.locked {
        overlays::lock_screen(app, tk, layer, entry_height())
    } else {
        page
    };
    let panel = if app.locked {
        col()
    } else {
        col()
            .fill(tk.background)
            .radius(tk.r(1.0))
            .border(1.0, tk.border.alpha(tk.border.a * 0.7))
            .border_layout()
            .clip_rounded(tk.r(1.0))
    };
    let mut panel = panel
        .key("page-panel")
        .on_layout(|s: &mut App, r: [f32; 4]| s.shell.panel_rect = r)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child({
            // The docked transaction detail panel sits beside the scrolling page (both screens).
            let main = col()
                .key("app-main")
                .role("main")
                .label(if app.locked {
                    t("chrome:shell.lockKassiber")
                } else {
                    current_page_title(app)
                })
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children((!crate::txdetail::view::page_hidden(app)).then_some(main_content));
            let main = if app.reports.print.is_none()
                && matches!(app.route.path(), "/reports" | "/exit-tax")
                && crate::reports::report::print::current_receipt(app).is_some()
            {
                main.scroll_margin(tk.page_pad())
            } else {
                main
            };
            // The PDF reader has its own scroll view. Keep the form's last
            // offset while it is unmounted, including when a menu opened it.
            let main = if matches!(app.route.path(), "/reports" | "/exit-tax")
                && app.reports.print.is_none()
                && app.reports.report.dialog.is_none()
                && app.reports.return_to_export.is_none()
            {
                let offset = app.reports.form_scroll.clone();
                main.on_scroll_offset(move |pos| offset.set(Some(pos.offset[1])))
            } else {
                main
            };
            // A two-finger horizontal swipe over the page goes back or forward (`crate::nav`).
            let y = app.nav.main.clone();
            let main = if crate::assistant::expanded(app) {
                main.inert().a11y_hidden()
            } else {
                crate::nav::swipe_area(main.chain_scroll_offset(move |p| y.set(p.offset[1])))
            };
            // The assistant's approval notice and closed bar sit under the page's scroll.
            let below = if app.locked || crate::txdetail::view::page_hidden(app) {
                vec![]
            } else {
                crate::assistant::closed::below_page(app, cx, tk, layer)
            };
            // Keep the scroll view in the same slot when the closed chat bar
            // gives way to the dock (and back).
            let main = col()
                .grow(if crate::assistant::expanded(app) {
                    0.0
                } else {
                    1.0
                })
                .w(0.)
                .min_w(0.0)
                .h_full()
                .child(main.h(0.0).min_h(0.0).w_full())
                .children(below);
            let dock = if app.locked {
                None
            } else {
                crate::assistant::dock(app, cx, tk, layer)
                    .or_else(|| crate::txdetail::dock(app, cx, tk, layer))
            };
            row()
                .key("page-dock-row")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .child(main)
                .children(dock)
        });
    // The card shows for a running or failed book refresh until "Continue in background"
    // (running) or "Close" (failed); while it is closed the progress seam shows the job, and
    // reads that take a moment.
    let card = progress::card_open(app);
    if progress::shows(app) {
        panel = panel.child(progress::view(app, tk));
    }
    if card {
        // In the window's overlay layer over the panel's rect, not inside the page: page
        // content that composites on its own (the chart's dots and value tags) would otherwise
        // draw over the card. The first frame, before the panel has a rect, it sits in the page.
        let r = app.shell.panel_rect;
        if r[2] > 0.0 && r[3] > 0.0 {
            layer.push(overlays::sync_card(app, tk, Some(r)));
        } else {
            panel = panel.child(overlays::sync_card(app, tk, None));
        }
    }
    if !app.locked {
        panel = panel.children(crate::nav::affordance(app, tk));
    }
    // The books just opened: the sunrise over where the lock stood, then the page fades in.
    layer.extend(crate::art::sunrise_overlay(app, tk));
    let mut body = row().w_full().grow(1.0).min_h(0.0);
    if !app.locked {
        body = body.child(sidebar::layout(app, cx, tk, folded, is_narrow, layer));
    }
    let column = col().grow(1.).min_w(0.).h_full();
    let column = if app.locked {
        column
    } else {
        column.pr(tk.r(0.375)).pb(tk.r(0.375))
    };
    body = body.child(column.child(panel));
    let bar = titlebar::view(
        app,
        tk,
        cx.chrome_insets(),
        cx.has_native_menubar(),
        folded,
        is_narrow,
        layer,
    );
    frame(app, cx, tk, body, Some(bar), layer)
}

fn frame(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    body: El,
    bar: Option<El>,
    layer: &mut Vec<El>,
) -> El {
    // A press outside a non-modal popover (on anything that isn't a control) closes it; only
    // while one is open, so the window isn't a pressable group otherwise.
    let non_modal_open = matches!(
        app.shell.popup,
        Some(Popup::Books | Popup::Notifications | Popup::Alpha | Popup::Privacy)
    );
    let mut root = col()
        .key("sh-root")
        .on_key_preview(crate::assistant::panel::cycle_key)
        .w_full()
        .h_full()
        .fill(if app.locked { tk.background } else { tk.chrome })
        .children(
            (app.locked && app.onboarding.import_root_error.is_none()).then(|| {
                let (w, h) = cx.window_size();
                crate::art::backdrop(app, w, h, &crate::art::lock_light(app, tk, w, h))
            }),
        )
        .on_layout(|s: &mut App, r: [f32; 4]| {
            s.shell.window_w = r[2];
            s.shell.window_h = r[3];
        })
        .child(skip_link(app, tk, layer))
        .children(bar)
        .child(body);
    // The mouse's Back and Forward buttons go back and forward anywhere (`crate::nav`). That
    // makes the root pressable: named "Close" while a press on it closes a popover, otherwise
    // left out of the accessibility tree as a scrim is (a press on bare chrome does nothing).
    root = crate::nav::history_buttons(root, non_modal_open);
    root = if non_modal_open {
        root.label(crate::i18n::t("common:actions.close"))
    } else {
        root.role("none")
    };
    // Follow the system appearance: a marker keyed by what the system says mounts afresh
    // whenever it changes, and its first layout records it.
    let sys = cx.system_dark();
    if app.prefs.theme == crate::app::ThemeMode::System && sys != app.system_dark {
        root = root.child(
            el().key(format!("sh-sysdark-{sys}"))
                .absolute(0.0, 0.0)
                .size(1.0, 1.0)
                .on_layout(move |s: &mut App, _| s.system_dark = sys),
        );
    }
    if !crate::settings::showing(app) {
        if !app.locked {
            search::mount(app, tk, cx.window_size(), layer);
        }
        sidebar::donate_dialog(app, tk, layer);
        message_check::mount(app, tk, layer);
    }
    overlays::toasts(app, tk, layer);
    root
}

const SKIP_KEY: &str = "sh-skip";

/// AppShell's "Skip to main content" link: the window's first Tab stop, moving focus into the
/// page. Off-screen until focused (`sr-only`); focused, the pill shows at the top left
/// (`focus:not-sr-only focus:absolute focus:top-4 focus:left-4`).
fn skip_link(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let label = t("chrome:shell.skipToContent");
    if app.shell.skip_focused {
        layer.push(
            row()
                .key("sh-skip-pill")
                // Below the title bar, clear of the window controls, in the popovers' style.
                .absolute(tk.r(0.75), titlebar::height() + tk.r(0.5))
                .px(tk.r(0.625))
                .py(tk.r(0.375))
                .radius(tk.r(0.5))
                .fill(tk.popover)
                .border(1.0, tk.ring)
                .border_layout()
                .a11y_hidden()
                .inert()
                .child(text(label.clone()).font(tk.txs(500.0)).color(tk.fg)),
        );
    }
    row()
        .key(SKIP_KEY)
        .absolute(0.0, 0.0)
        .size(1.0, 1.0)
        .clip_rounded(0.0)
        .role("link")
        .label(label)
        .focusable(!app.locked)
        .no_focus_ring()
        .on_press(|_: &mut App, tx: &mut rune::Tx| tx.focus("app-main", true))
}

/// Every frame: whether the skip link has focus (Rune reports focus to handlers and polls).
pub fn skip_link_poll(app: &mut App, tx: &mut rune::Tx) -> bool {
    // Shown for keyboard focus only (`:focus-visible`): focus that lands on it by itself (a
    // window opening) or from the pointer shows nothing.
    let focused = tx.focused() == Some(SKIP_KEY) && tx.focus_visible();
    let changed = focused != app.shell.skip_focused;
    app.shell.skip_focused = focused;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Currency, Load, Privacy, Route};
    use rune::{Key, KeyEvent, Runtime};

    fn overview(size: (f32, f32)) -> Runtime<App> {
        let spec = rune::AppSpec {
            on_key: Some(crate::on_key),
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            ..rune::AppSpec::new("shell", size, crate::app::tests::quiet_app, crate::view)
        };
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.locked = false;
            a.onboarding.identity = Some(Default::default());
            a.route = Route("/overview".into());
            a.prefs.ai_features = true;
            a.prefs.lang = crate::i18n::Lang::De;
            a.prefs.scale = 1.2;
            a.prefs.privacy = Privacy::HideAll;
            a.overview = Load::Ready(Default::default());
        });
        rt.frame(1. / 60.);
        rt
    }

    fn key(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
    }

    #[test]
    fn curtain_replaces_the_whole_view_without_changing_privacy_or_unlocking() {
        let mut rt = overview((1440., 900.));
        rt.window_focus(true);
        rt.update(|a, _| {
            a.settings.prefs.hide_in_background = true;
            a.prefs.privacy = Privacy::Normal;
        });
        rt.frame(0.02);
        assert!(rt.find("sh-sidebar").is_some());
        rt.window_focus(false);
        rt.frame(0.02);
        assert!(rt.find("privacy-curtain").is_some());
        assert!(rt.find("sh-sidebar").is_none());
        assert!(rt.find("app-main").is_none());
        assert_eq!(rt.state.prefs.privacy, Privacy::Normal);
        rt.update(|a, _| a.locked = true);
        rt.window_focus(true);
        rt.frame(0.02);
        assert!(rt.state.locked);
        assert!(rt.find("privacy-curtain").is_none());
    }

    #[test]
    fn sidebar_width_uses_logical_units_and_system_scale_does_not_change_zoom() {
        let mut rt = overview((1600., 1000.));
        rt.update(|a, tx| {
            a.prefs.scale = 1.;
            tx.focus("sh-rail", true);
        });
        rt.frame(0.02);
        key(&mut rt, Key::Right);
        assert_eq!(rt.state.prefs.sidebar_width, 264);
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.prefs.sidebar_width, 256);
        let (x, y) = rt.find("sh-rail").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 60., y);
        rt.pointer_up(x + 60., y);
        rt.frame(0.02);
        assert_eq!(rt.state.prefs.sidebar_width, 316);
        rt.set_system_text_scale(1.25);
        rt.frame(0.02);
        assert_eq!(rt.state.prefs.scale, 1.);
        assert_eq!(rt.presented("sh-sidebar").unwrap().0[2], 395.);
        rt.set_system_text_scale(1.);
        rt.frame(0.02);
    }

    #[test]
    fn command_filter_activates_on_enter_with_focus_in_the_inner_editor() {
        let mut rt = overview((800., 600.));
        rt.update(|a, _| {
            a.reads.insert(
                "ui.profiles.snapshot".into(),
                crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
            );
            crate::native::commands::open(a, false);
        });
        rt.frame(1. / 60.);
        key(&mut rt, Key::Text("lock".into()));
        key(&mut rt, Key::Enter);
        assert!(rt.state.locked && rt.state.native.commands.is_none());
    }

    #[test]
    fn assistant_back_collapses_and_named_history_still_reaches_its_target() {
        let mut rt = overview((1440., 900.));
        rt.update(|a, _| {
            a.back.clear();
            crate::assistant::expand(a);
        });
        rt.frame(1. / 60.);
        assert!(crate::assistant::expanded(&rt.state));
        rt.click("sh-back");
        rt.frame(1. / 60.);
        assert!(!crate::assistant::expanded(&rt.state));
        rt.update(|a, _| {
            a.navigate("/transactions");
            crate::assistant::expand(a);
            a.shell.toggle(Popup::History(false));
        });
        rt.frame(1. / 60.);
        rt.click("history-0");
        rt.frame(1. / 60.);
        assert_eq!(rt.state.route.path(), "/overview");
        assert!(!crate::assistant::expanded(&rt.state));
    }

    #[test]
    fn matches_and_transfer_tools_keep_distinct_titles_through_history_navigation() {
        use crate::i18n::Lang;
        for (lang, matches, tools) in [
            (Lang::En, "Matches", "Transfers"),
            (Lang::De, "Zuordnungen", "Übertragungen"),
        ] {
            for width in [760., 1440.] {
                let mut rt = overview((width, 900.));
                rt.update(|a, _| {
                    a.prefs.lang = lang;
                    a.prefs.scale = 1.;
                    a.demo.active = Some(crate::demo::Session {
                        example: crate::demo::Example::Private,
                        data_root: Default::default(),
                        state_root: Default::default(),
                        env: vec![],
                        providers_lost: false,
                    });
                });
                rt.frame(1. / 60.);
                for (action, expected) in [
                    ("sh-nav/transfers", matches),
                    ("tools", tools),
                    ("sh-back", matches),
                    ("sh-forward", tools),
                ] {
                    if action == "tools" {
                        rt.update(|a, _| crate::custody::open_tools(a));
                    } else {
                        rt.click(action);
                    }
                    rt.frame(1. / 60.);
                    let elements = rt.elements();
                    let element = |key| {
                        elements
                            .iter()
                            .find(|e| e.key.as_deref() == Some(key))
                            .unwrap()
                    };
                    let title = element("sh-page-title");
                    assert_eq!(title.role, "heading");
                    assert_eq!(title.text.as_deref(), Some(expected));
                    assert_eq!(element("app-main").label.as_deref(), Some(expected));
                    assert_eq!(element("sh-nav/transfers").label.as_deref(), Some(matches));
                    assert!(rt.find("sh-crumbs").is_none());
                    let [x, _, w, _] = rt.presented("sh-page-title").unwrap().0;
                    let [tag, _, tag_w, _] = rt.presented("demo-tag").unwrap().0;
                    assert!(
                        w > 0.
                            && x + w <= tag
                            && tag + tag_w <= rt.presented("sh-right").unwrap().0[0]
                    );
                }
            }
        }
    }

    #[test]
    fn narrow_peek_reaches_search_books_and_settings_without_changing_the_saved_rail() {
        let mut rt = overview((980., 640.));
        let caption = 3. * rune::Titlebar::CAPTION_BUTTON_WIDTH;
        rt.set_chrome_insets(rune::ChromeInsets::new(0., caption, 40.));
        rt.update(|a, _| a.prefs.nav_collapsed = true);
        rt.frame(1. / 60.);
        let folded = rt.presented("sh-sidebar").unwrap().0[2];
        let left_before = rt.presented("app-main").unwrap().0[0];
        rt.click("sh-toggle-nav");
        rt.frame(1. / 60.);
        assert!(rt.presented("sh-sidebar").unwrap().0[2] > folded);
        assert_eq!(rt.presented("app-main").unwrap().0[0], left_before);
        assert!(rt.state.prefs.nav_collapsed);
        let [x, _, w, _] = rt.presented("sh-side-panel").unwrap().0;
        assert!(x + w <= 980. - caption);
        rt.click("sh-search-row");
        rt.frame(1. / 60.);
        assert!(rt.find("sh-search-input").is_some());
        rt.set_viewport((1240., 700.), 1.);
        rt.frame(1. / 60.);
        let [left, _, width, _] = rt.presented("sh-search-dialog").unwrap().0;
        assert!((2. * left + width - 1240.).abs() <= 1.);
        key(&mut rt, Key::Escape);
        assert_eq!(rt.presented("sh-sidebar").unwrap().0[2], folded);
        rt.click("sh-book-crumb");
        rt.frame(1. / 60.);
        assert!(rt.find("sh-books-manage").is_some());
        key(&mut rt, Key::Escape);
        rt.click("sh-settings");
        rt.frame(1. / 60.);
        assert!(rt.find("set-search").is_some());
        assert!(rt.find("sh-sidebar").is_none());
        assert_eq!(rt.state.prefs.privacy, Privacy::HideAll);
    }

    #[test]
    fn find_and_dialogs_follow_zoom_and_native_caption_changes() {
        let mut rt = overview((1440., 900.));
        rt.update(|a, tx| {
            a.prefs.privacy = Privacy::Normal;
            find::open(a, tx);
        });
        for (zoom, left, right, native, expected) in [
            (1.2, 80., 0., 40., 48.),
            (1.2, 0., 138., 52., 52.),
            (1., 0., 138., 40., 40.),
            (0.8, 0., 0., 0., 40.),
        ] {
            rt.set_chrome_insets(rune::ChromeInsets::new(left, right, native));
            rt.update(|a, _| a.prefs.scale = zoom);
            rt.frame(0.1);
            let [_, _, _, bar] = rt.presented("titlebar").unwrap().0;
            assert!((bar - expected).abs() <= 1.);
            let [_, y, _, _] = rt.presented("find-bar").unwrap().0;
            assert!((y - bar - rt.state.tk().r(0.5)).abs() <= 1.);
            if left + right > 0. || cfg!(target_os = "macos") {
                assert_eq!(window_top_inset(), expected);
            } else {
                assert_eq!(window_top_inset(), 0.);
            }
        }
    }

    #[test]
    fn one_page_menu_keeps_workspace_actions_clear_of_window_controls() {
        for width in [800., 1440.] {
            let mut rt = overview((width, 800.));
            let caption = 3. * rune::Titlebar::CAPTION_BUTTON_WIDTH;
            rt.set_chrome_insets(rune::ChromeInsets::new(0., caption, 40.));
            rt.frame(0.02);
            assert!(rt.find("sh-app-menu").is_none());
            let mut end = 0.;
            for key in [
                "sh-toggle-nav",
                "sh-back",
                "sh-forward",
                "sh-page-title",
                "sh-more",
                "sh-refresh",
                "sh-refresh-caret",
                "sh-bell",
                "sh-privacy",
                "sh-network",
                "sh-lock",
                "sh-side-panel",
            ] {
                let [x, _, w, _] = rt.presented(key).unwrap_or_else(|| panic!("{key}")).0;
                assert!(
                    x >= end - 1. && w > 0.,
                    "{key} at {x} after {end}, width {w}"
                );
                // The refresh button and its caret share a single hit area group.
                if matches!(
                    key,
                    "sh-back"
                        | "sh-forward"
                        | "sh-bell"
                        | "sh-privacy"
                        | "sh-network"
                        | "sh-lock"
                        | "sh-side-panel"
                ) {
                    let gap = rt.state.tk().r(0.125);
                    assert!((x - end - gap).abs() <= 1., "unexpected gap before {key}");
                }
                end = x + w;
            }
            assert!(end <= width - caption);
            rt.click("sh-more");
            rt.frame(0.02);
            rt.click("sh-commands");
            rt.frame(0.02);
            assert!(rt.find("command-filter").is_some());
            assert!(rt.state.shell.popup.is_none());
        }
    }

    #[test]
    fn more_actions_support_keyboard_navigation_and_keep_privacy() {
        let mut rt = overview((1440., 900.));
        rt.click("sh-more");
        rt.frame(1. / 60.);
        key(&mut rt, Key::Home);
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.prefs.currency, Currency::Fiat);
        assert_eq!(rt.state.prefs.privacy, Privacy::HideAll);
        assert!(rt.state.shell.popup.is_none());
        assert!(!rt.state.ov.edit.on);
    }

    #[test]
    fn the_right_panel_stays_available_without_ai_on_a_small_mac_window() {
        let mut rt = overview((1280., 800.));
        rt.set_chrome_insets(rune::ChromeInsets::new(80., 0., 40.));
        rt.update(|a, _| {
            a.prefs.ai_features = false;
            a.assistant.tab_open = true; // remembered from before the switch was turned off
            a.sent.clear();
        });
        for (width, height) in [(1440., 900.), (1280., 800.), (1024., 768.), (980., 680.)] {
            rt.set_viewport((width, height), 1.);
            rt.frame(1. / 60.);
            let [x, _, w, _] = rt.presented("sh-side-panel").unwrap().0;
            assert!(w > 0. && x >= rt.presented("sh-lock").unwrap().0[0] && x + w <= width);
            rt.click("sh-side-panel");
            rt.frame(1. / 60.);
            assert!(rt.find("asst-launcher").is_some());
            assert!(rt.find("asst-launch-0").is_none());
            assert!(rt.find("asst-launch-2").is_none());
            assert!(rt.find("asst-closed-bar").is_none());
            assert_eq!(crate::assistant::front(&rt.state), None);
            rt.key(KeyEvent {
                key: Key::Command('i'),
                mods: rune::Mods {
                    cmd: true,
                    ..Default::default()
                },
            });
            rt.frame(1. / 60.);
            assert!(!crate::assistant::panel_shown(&rt.state), "width {width}");
        }
        rt.set_viewport((1280., 800.), 1.);
        rt.frame(1. / 60.);
        rt.click("sh-side-panel");
        rt.frame(1. / 60.);
        rt.click("asst-launch-5");
        rt.frame(1. / 60.);
        assert_eq!(rt.state.route.path(), "/imports");
        assert!(!rt.state.prefs.right_panel_open);
        assert!(!rt.state.prefs.ai_features);
        assert!(
            !rt.state
                .sent
                .iter()
                .any(|(kind, _)| kind.starts_with("ui.chat.") || kind.starts_with("ai."))
        );
    }

    #[test]
    fn local_panel_restores_transaction_details_without_reopening_chat() {
        use crate::assistant;
        let mut app = crate::app::tests::quiet_app();
        app.prefs.ai_features = false;
        app.assistant.tab_open = true;
        app.locked = false;
        app.route = Route("/transactions".into());
        app.txs.expanded = true;
        let mut tx = rune::Tx::default();
        assistant::toggle_side_panel(&mut app, &mut tx);
        assert!(!app.txs.expanded && assistant::panel_shown(&app));
        assert!(assistant::tabs(&app).is_empty());
        crate::txdetail::open(&mut app, "test-transaction", "details");
        assistant::poll(&mut app, &mut tx);
        assert!(assistant::detail_in_view(&app));
        let serial = app.detail.open.as_ref().unwrap().serial;
        assistant::toggle_side_panel(&mut app, &mut tx);
        assert!(!assistant::detail_in_view(&app));
        assistant::toggle_side_panel(&mut app, &mut tx);
        assert!(assistant::detail_in_view(&app));
        assert_eq!(app.detail.open.as_ref().unwrap().serial, serial);
        assert_eq!(assistant::tabs(&app), [assistant::Front::Detail]);
        app.locked = true;
        assert!(!assistant::hosts_panel(&app));
    }

    #[test]
    fn assistant_reflows_the_grid_and_restores_the_expanded_sidebar() {
        let mut rt = overview((1120., 880.));
        rt.update(|a, _| a.ov.skip_first_source = true);
        rt.frame(1. / 60.);
        let bounds = |rt: &Runtime<App>| {
            ["sh-sidebar", "app-main", "ov-cell-stats", "ov-cell-taxYear"]
                .map(|key| rt.presented(key).unwrap().0)
        };
        let initial = bounds(&rt);
        rt.click("sh-side-panel");
        rt.frame(1. / 60.);
        let [rail, main, stats, tax] = bounds(&rt);
        assert!(rail[2] < initial[0][2] && main[2] < initial[1][2]);
        assert!(tax[1] >= stats[1] + stats[3]);
        for cell in [stats, tax] {
            assert!(cell[0] >= main[0] && cell[0] + cell[2] <= main[0] + main[2] + 1.);
        }
        rt.click("sh-side-panel");
        rt.frame(1. / 60.);
        assert_eq!(bounds(&rt), initial);
        assert!(!rt.state.prefs.nav_collapsed);
    }
}
