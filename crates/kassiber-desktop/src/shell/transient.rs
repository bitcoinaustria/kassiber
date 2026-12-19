//! Route-local state follows the web's component lifecycle.
//!
//! The web keeps a page's transient state (an export's outcome, filters typed into the page,
//! open menus and dialogs, a test's result) in `useState` inside the route component, so it is
//! gone once the user leaves the page: TanStack Router unmounts the route. The Rune port keeps
//! every area's state in `App`, which never unmounts. `on_leave` is the unmount: it follows
//! `app.route` (from `App::page_changed` and every frame) and has the area of the page that was
//! left reset what the web would have dropped. Dialogs and sheets reset on close, tabs on
//! switch, where the web unmounts them, in their own areas. Preferences, filters the web keeps in `kb.ui`, cached
//! reads (React Query) and URL state are not touched; a search-only change (`?year=`, `?tab=`)
//! keeps the same route component mounted, so it is not a leave.
//!
//! Also here: `dismiss`, the × of an outcome strip ("saved", "saved with notes", an error), an
//! owner-requested addition over the web.

use rune::{Color, El, row};

use crate::app::App;
use crate::theme::Tk;
use crate::ui::ic;

/// The page areas a route path belongs to, for the leave hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Transactions,
    Reports,
    Wallets,
    Custody,
    Review,
    Other,
}

/// Which area renders `path` (the route without its query), as `main::view` dispatches.
pub fn page_of(path: &str) -> Page {
    if path == "/transactions" {
        Page::Transactions
    } else if crate::reports::owns(path) {
        Page::Reports
    } else if crate::wallets::owns(path) {
        Page::Wallets
    } else if crate::custody::owns(path) {
        Page::Custody
    } else if crate::review::owns(path) {
        Page::Review
    } else {
        Page::Other
    }
}

/// Whether going `from` → `to` unmounts the page left: a different path. A search-only change
/// re-renders the same route component; `/connections/a` → `/connections/b` re-keys the detail
/// (its own id check starts over).
pub fn leaves(from: &str, to: &str) -> bool {
    from != to
}

/// Follows `app.route` and, when its path changed since the last call, resets the state the web
/// keeps in route-local `useState` for the page that was left. Called by `App::page_changed`
/// (navigate, back, forward: before the next frame renders) and every frame from `main::poll`
/// (routes a handler sets directly, e.g. after deleting a connection). Idempotent; true when a
/// page was left.
pub fn on_leave(app: &mut App) -> bool {
    // The pairings workspace has separate tasks under one sidebar route.
    // Drop a payment preview even on a quick Back / Forward between frames.
    let to = if crate::custody::owns(app.route.path()) {
        crate::custody::route::task(&app.route.0)
    } else {
        app.route.path()
    }
    .to_owned();
    if app.shell.page.is_empty() {
        app.shell.page = to;
        return false;
    }
    if !leaves(&app.shell.page, &to) {
        return false;
    }
    let from = std::mem::replace(&mut app.shell.page, to);
    leave_page(app, from.split('?').next().unwrap_or(&from));
    true
}

fn leave_page(app: &mut App, from: &str) {
    app.shell.table_expanded = false;
    match page_of(from) {
        Page::Transactions => crate::transactions::on_leave(app),
        Page::Reports => crate::reports::on_leave(app, from),
        Page::Wallets => crate::wallets::on_leave(app, from),
        Page::Custody => crate::custody::on_leave(app),
        Page::Review => crate::review::on_leave(app, from),
        // Overview and the assistant keep store-persisted state; Source of funds, Privacy
        // mirror and Chain analysis reset from their own polls once their route is gone.
        Page::Other => {}
    }
}

/// The × that dismisses an outcome strip: a 1.75 rem ghost icon button on the shared surface,
/// its glyph in the strip's ink (the shared icon button's glyph is always muted), named
/// "Dismiss". `key` must be unique on the page.
pub(crate) fn dismiss(
    tk: &Tk,
    key: impl Into<String>,
    ink: Color,
    on_press: impl Fn(&mut App) + 'static,
) -> El {
    let label = crate::i18n::t("chrome:notifications.dismissShort");
    let side = tk.r(1.75);
    crate::ui::button::sized_surface(
        tk,
        row().key(key.into()).size(side, side).center(),
        crate::ui::button::Variant::Ghost,
        side,
    )
    .role("button")
    .label(label.clone())
    .help(label)
    .focusable(true)
    .cursor(rune::Cursor::Pointer)
    .on_press(on_press)
    .child(ic(&crate::icons::X, tk.r(0.875), ink).a11y_hidden())
}
