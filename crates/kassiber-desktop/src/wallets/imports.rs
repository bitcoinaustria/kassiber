//! The Imports page is Smart Import (`inbox`): files dropped anywhere on it are imported at once
//! and listed with what they brought. Below the drop area stand all sources, for a setup by hand. Sources set up by hand live in the Add wallet dialog, one quiet link away.

use rune::{Cx, El, KeyEvent, Tx, col, row, text};

use crate::app::{App, Reply};
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Variant};

mod inbox;
mod sources;

#[derive(Default)]
pub struct State {
    inbox: inbox::State,
}

pub(super) use inbox::{Table, import_table, importing_table, pick_table};
pub(crate) use inbox::{dropping_on_list, finished, review_card};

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
        .children((!inbox::listing(app)).then(|| sources::view(app, cx, tk)));
    inbox::dropping(app, tk, page)
}

pub fn poll(app: &mut App, _tx: &mut Tx) -> bool {
    inbox::poll(app)
}

/// The column page of one of its files opened: the list stays, the go ends.
pub(super) fn pause(app: &mut App) {
    app.wallets.imports.inbox.pause();
}

pub(super) fn leave(app: &mut App) {
    app.wallets.imports.inbox.leave();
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
    ("wallets-smart-import-importing", inbox::scene_importing),
    ("wallets-smart-import-opened", inbox::scene_opened),
    (
        "wallets-smart-import-opened-wallet",
        inbox::scene_opened_wallet,
    ),
    ("wallets-smart-import-table", inbox::scene_table),
    ("wallets-smart-import-review", inbox::scene_review),
    ("review-after-import", |a| {
        inbox::scene_result(a);
        crate::review::scene_after_import(a);
    }),
    ("wallets-smart-import-review-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene_review(a);
    }),
    ("wallets-smart-import-again", inbox::scene_again),
    ("wallets-smart-import-gaps", inbox::scene_gaps),
    ("wallets-smart-import-undone", inbox::scene_undone),
    ("wallets-smart-import-changed", inbox::scene_changed),
    ("wallets-smart-import-lost", inbox::scene_lost),
    ("wallets-smart-import-menu", inbox::scene_menu),
    ("wallets-smart-import-zone", inbox::scene_zone),
    ("wallets-smart-import-rename", inbox::scene_rename),
    ("wallets-smart-import-statement", inbox::scene_statement),
    ("wallets-smart-import-result", inbox::scene_result),
    ("wallets-smart-import-failed", inbox::scene_failed),
    ("wallets-smart-import-hidden", |a| {
        inbox::scene(a);
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }),
    ("wallets-smart-import-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene(a);
    }),
    ("wallets-smart-import-result-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene_result(a);
    }),
    ("wallets-smart-import-opened-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene_opened(a);
    }),
    ("wallets-smart-import-undone-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene_undone(a);
    }),
    ("wallets-smart-import-importing-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        inbox::scene_importing(a);
    }),
    ("wallets-imports-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-early", |a| {
        a.prefs.developer_tools = true;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-setup", |a| {
        super::scene_route(a, "/imports");
        super::add::open(a, Some("csv"));
        super::add::settle(a);
    }),
];
