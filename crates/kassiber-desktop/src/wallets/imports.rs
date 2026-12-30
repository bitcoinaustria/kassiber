//! Smart Import keeps the drop target and any remaining questions on one page.

use rune::{Cx, El, KeyEvent, Tx, col};

use crate::app::{App, Reply};
use crate::theme::Tk;

mod history;
mod inbox;
mod sources;

#[derive(Default)]
pub struct State {
    inbox: inbox::State,
    history: history::History,
}

pub(super) fn reversed(app: &mut App, id: &str) {
    app.wallets.imports.inbox.reversed(id);
}

pub(super) use inbox::{Table, import_table, importing_table, pick_table};
pub(crate) use inbox::{
    dropping_on_list, finished, pick_files, picking, review_card, review_overflow,
};

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    // Down to the panel's edge, so a file dropped anywhere lands on the page.
    let height = rune::memo::layout_size("app-main")
        .map(|[_, h]| h)
        .unwrap_or_else(|| crate::ui::feedback::free_height(app, tk, 0.));
    if !app.prefs.hide_sensitive() && !super::detail::switching_book(app) {
        super::detail::rollback(app, tk, layer);
    }
    let page = col()
        .key("imports-page")
        .w_full()
        .min_h(height)
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
        .items_center()
        .child(inbox::view(app, cx, tk, layer).max_w(tk.r(56.)))
        .children(history::view(app, tk));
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
    app.wallets.detail.rollback = None;
    app.wallets.imports.history = history::History::default();
    app.wallets.imports.inbox.leave();
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    history::reply(app, tag, r);
    inbox::reply(app, tag, r);
}

pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    matches!(ev.key, rune::Key::Escape)
        && ((app.route.path() == "/imports" && app.wallets.detail.rollback.take().is_some())
            || inbox::dismiss(app))
}

pub fn prime(_app: &mut App) {}

pub const SCENES: &[crate::app::Scene] = &[
    ("wallets-imports", |a| super::scene_route(a, "/imports")),
    ("wallets-import-history", history::scene),
    ("wallets-smart-import", inbox::scene),
    ("wallets-smart-import-one", inbox::scene_one),
    ("wallets-smart-import-update", inbox::scene_update),
    ("wallets-smart-import-actions", inbox::scene_actions),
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
