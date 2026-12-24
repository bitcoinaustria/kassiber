//! The Imports page is Smart Import (`inbox`): files dropped anywhere on it become one list with
//! one import. Sources set up by hand live in the Add wallet dialog, one quiet link away.

use rune::{Cx, El, KeyEvent, Tx, col, row, text};

use super::add::meta::meta;
use crate::app::{App, Reply};
use crate::i18n::t;
use crate::icons as I;
use crate::overview::add_connection::Source;
use crate::overview::catalog::SOURCES;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button};

mod inbox;

#[derive(Default)]
pub struct State {
    inbox: inbox::State,
}

/// The visible sources (dev-only ones need developer tools).
fn items(app: &App) -> Vec<&'static Source> {
    SOURCES
        .iter()
        .filter(|s| app.prefs.developer_tools || !s.dev_only)
        .filter(|s| !crate::wallets::add::meta::history_only(s.id))
        .collect()
}

pub(crate) use inbox::finished;

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let back = button::icon_button(
        tk,
        "imports-back",
        Variant::Ghost,
        tk.r(2.),
        &I::ARROW_LEFT,
        tk.r(1.),
        t("review:imports.connections"),
    )
    .on_press(|a: &mut App| a.navigate("/connections"));
    let title = text(t("connections:inbox.title"))
        .font(tk.tlg(600.))
        .color(tk.fg)
        .role("heading");
    let header = row()
        .key("imports-header")
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(tk.r(0.5))
        .min_h(tk.r(2.))
        .child(back)
        .child(title)
        .child(row().grow(1.))
        .children(inbox::actions(app, tk));
    // Down to the panel's edge, so a file dropped anywhere lands on the page.
    let height = rune::memo::layout_size("app-main")
        .map(|[_, h]| h)
        .unwrap_or_else(|| crate::ui::feedback::free_height(app, tk, 0.));
    let page = col()
        .key("imports-page")
        .w_full()
        .min_h(height)
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
        .child(header)
        .child(inbox::view(app, cx, tk, layer))
        .child(
            row().w_full().justify_center().child(
                button(
                    tk,
                    "imports-manual",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t("connections:inbox.manual"),
                    true,
                )
                .on_press(|a: &mut App| super::add::open(a, None)),
            ),
        );
    inbox::dropping(app, tk, page)
}

pub fn poll(app: &mut App, _tx: &mut Tx) -> bool {
    inbox::poll(app)
}

pub(super) fn leave(app: &mut App) {
    // Drop private paths and unconfirmed plans on navigation. A submitted
    // write still needs its journal result and a local refresh in this book.
    let applying = app.wallets.imports.inbox.applying.take();
    app.wallets.imports = State::default();
    app.wallets.imports.inbox.applying = applying;
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    inbox::reply(app, tag, r);
}

pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    matches!(ev.key, rune::Key::Escape) && inbox::dismiss(app)
}

pub fn prime(_app: &mut App) {}

pub const SCENES: &[crate::app::Scene] = &[
    ("wallets-imports", |a| super::scene_route(a, "/imports")),
    ("wallets-smart-import", inbox::scene),
    ("wallets-smart-import-one", inbox::scene_one),
    ("wallets-smart-import-twelve", inbox::scene_twelve),
    ("wallets-smart-import-many", inbox::scene_many),
    ("wallets-smart-import-long", inbox::scene_long),
    ("wallets-smart-import-planning", inbox::scene_planning),
    ("wallets-smart-import-menu", inbox::scene_menu),
    ("wallets-smart-import-zone", inbox::scene_zone),
    ("wallets-smart-import-rename", inbox::scene_rename),
    ("wallets-smart-import-statement", inbox::scene_statement),
    ("wallets-smart-import-result", inbox::scene_result),
    ("wallets-smart-import-done", inbox::scene_done),
    ("wallets-smart-import-failed", inbox::scene_failed),
    ("wallets-smart-import-hidden", |a| {
        inbox::scene(a);
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }),
    ("wallets-smart-import-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene(a);
    }),
    ("wallets-imports-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-setup", |a| {
        super::scene_route(a, "/imports");
        super::add::open(a, Some("csv"));
        super::add::settle(a);
    }),
];
