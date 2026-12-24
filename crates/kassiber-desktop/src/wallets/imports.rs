//! The Imports page: local file inspection and manual connection sources by category. The page header
//! (heading, the watch-only note, back to Wallets & sources), the category tabs, and a grid of
//! source tiles. A whole tile is the action: choosing a ready source opens the Add connection
//! dialog on its setup step; a planned one is shown dimmed with its "Planned" tag.
//!
//! Redesigned with the button overhaul (docs/buttons.md): the web version's card around a list of
//! bordered cards, each with its own Setup button and a "Selected" state that meant nothing here,
//! became one level of tiles.

use rune::{Cx, El, KeyEvent, Tx, col, row, text};

use super::add::meta::{SetupKind, meta};
use super::add::picker;
use crate::app::{App, Reply};
use crate::i18n::t;
use crate::icons as I;
use crate::overview::add_connection::{Art, Frame, Source};
use crate::overview::catalog::{CATEGORIES, SOURCES};
use crate::theme::Tk;
use crate::ui::ic;

mod inbox;

#[derive(Default)]
pub struct State {
    /// The chosen category tab (None: the first category).
    pub category: Option<&'static str>,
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

/// The categories present, in source order.
fn categories(app: &App) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for s in items(app) {
        if !v.contains(&s.category) {
            v.push(s.category);
        }
    }
    v
}

fn category_label(id: &str) -> String {
    CATEGORIES
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.label())
        .unwrap_or_default()
}

/// The active category: the chosen tab, else the first.
fn active(app: &App) -> &'static str {
    let cats = categories(app);
    app.wallets
        .imports
        .category
        .filter(|c| cats.contains(c))
        .unwrap_or_else(|| cats.first().copied().unwrap_or("wallets"))
}

fn select(a: &mut App, id: &'static str) {
    if let Some(s) = SOURCES.iter().find(|s| s.id == id) {
        a.wallets.imports.category = Some(s.category);
        if !s.planned {
            super::add::open(a, Some(id));
        }
    }
}

/// The card's logo: a `size-10` box (the source's frame fill when it has one) around the
/// image or lettered badge (every one at the catalog's usual `size-9`), or a bordered box
/// around an icon.
fn artwork(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source) -> El {
    let side = tk.r(2.5);
    let content: El = match &src.art {
        Art::Icon(i) => {
            return row().size(side, side).center().a11y_hidden().child(ic(
                i,
                tk.r(1.25),
                tk.muted_fg,
            ));
        }
        _ => picker::art(
            app,
            cx,
            tk,
            src,
            tk.r(crate::logos::role::SOURCE_CARD),
            side,
            side,
        ),
    };
    let mut b = row()
        .size(side, side)
        .center()
        .role("img")
        .label(src.title());
    if let Frame::Fill(c) = src.frame {
        b = b.fill(rune::color::hex(c).expect("hex"));
    }
    b.child(content)
}

/// One source tile: logo, title and description, with an arrow (or the "Planned" tag). The tile
/// is the button, named by the source and its action ("Wallet export: Setup").
fn tile(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source) -> El {
    let action = if src.planned {
        t("review:imports.actionPlanned")
    } else if meta(src.id).setup == Some(SetupKind::BackendSettings) {
        t("review:imports.actionConfigure")
    } else {
        t("review:imports.actionSetup")
    };
    let id = src.id;
    let trailing = if src.planned {
        crate::ui::tag(tk, tk.muted_fg, None, action.clone())
    } else {
        ic(&I::CHEVRON_RIGHT, tk.r(1.0), tk.muted_fg)
            .group_color(tk.fg)
            .a11y_hidden()
    };
    let mut r = row()
        .key(format!("imports-card-{id}"))
        .min_w(0.0)
        .padding(tk.r(1.0))
        .gap(tk.r(0.875))
        .center_y()
        .radius(tk.r(0.75))
        .fill(tk.card)
        .border(1.0, tk.border.alpha(tk.border.a * 0.7))
        .border_layout()
        .role("button")
        .label(format!("{}: {action}", src.title()))
        .child(artwork(app, cx, tk, src))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.25))
                .child(
                    text(src.title())
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .truncate(),
                )
                .child(
                    text(src.description())
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .max_lines(2),
                ),
        )
        .child(trailing);
    if src.planned {
        r = r.disabled(true).opacity(0.6);
    } else {
        r = r
            .focusable(true)
            .hover_group()
            .hover(tk.fg.alpha(if tk.dark { 0.04 } else { 0.03 }))
            .cursor(rune::Cursor::Pointer)
            .on_press(move |a: &mut App| select(a, id));
    }
    r
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, _layer: &mut Vec<El>) -> El {
    let sm = app.shell.window_w <= 0.0 || app.shell.window_w >= 640.0;
    let back_label = t("review:imports.connections");
    let back = crate::ui::button::button(
        tk,
        "imports-back",
        crate::ui::button::Variant::Outline,
        crate::ui::button::Size::Sm,
        Some(&I::ARROW_LEFT),
        &back_label,
        true,
    )
    .on_press(|a: &mut App| a.navigate("/connections"));
    let intro = col().grow(1.0).min_w(0.0).max_w(tk.r(48.0)).child(
        text(t("connections:inbox.title"))
            .font(tk.tbase(600.0))
            .color(tk.fg)
            .role("heading"),
    );
    let header = if sm {
        row()
            .w_full()
            .gap(tk.r(0.75))
            .items_start()
            .justify_between()
            .child(intro)
            .child(back)
    } else {
        col()
            .w_full()
            .gap(tk.r(0.625))
            .child(intro)
            .child(row().child(back))
    };
    let page = col()
        .key("imports-page")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
        .child(header.key("imports-header"))
        .child(inbox::view(app, cx, tk));
    if app.wallets.imports.inbox.previewing() {
        return page;
    }
    let act = active(app);
    // The category tabs: the shared segmented control, keeping the tab roles.
    let tabs = crate::ui::segmented(
        tk,
        categories(app)
            .into_iter()
            .map(|c| {
                crate::ui::segment(tk, &format!("imports-tab-{c}"), category_label(c), c == act)
                    .role("tab")
                    .on_press(move |a: &mut App| a.wallets.imports.category = Some(c))
            })
            .collect(),
    )
    .role("tablist")
    .focus_group();
    // Tiles in as many columns of at least 20 rem as the page fits (one on a narrow window).
    let width = cx
        .layout_size("imports-grid")
        .map(|[w, _]| w)
        .unwrap_or(tk.r(60.0));
    let gap = tk.card_gap();
    let cols = (((width + gap) / (tk.r(20.0) + gap)).floor() as usize).clamp(1, 3);
    let cell = ((width - gap * (cols as f32 - 1.0)) / cols as f32).max(0.0);
    let shown: Vec<&'static Source> = items(app)
        .into_iter()
        .filter(|s| s.category == act)
        // An exchange's files share its entry; Smart Import still finds them in `items`.
        .filter(|s| crate::wallets::add::meta::listed_under(s.id).is_none())
        .collect();
    let mut grid = col().key("imports-grid").w_full().gap(gap);
    for chunk in shown.chunks(cols) {
        let mut line = row().w_full().gap(gap).items_stretch();
        for s in chunk {
            line = line.child(tile(app, cx, tk, s).w(cell));
        }
        for _ in chunk.len()..cols {
            line = line.child(col().w(cell));
        }
        grid = grid.child(line);
    }
    page.child(
        row()
            .key("imports-manual")
            .w_full()
            .flex_wrap()
            .center_y()
            .justify_between()
            .gap(tk.r(0.5))
            .child(
                text(t("review:imports.sourcesHeading"))
                    .font(tk.tbase(600.))
                    .color(tk.fg)
                    .role("heading"),
            )
            .child(row().key("imports-tabs").child(tabs)),
    )
    .child(
        text(t("review:imports.sourcesSubHeading"))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap(),
    )
    .child(grid)
}

pub fn poll(_app: &mut App, _tx: &mut Tx) -> bool {
    false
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
    ("wallets-smart-import", inbox::scene),
    ("wallets-smart-import-plan", inbox::scene_plan),
    ("wallets-smart-import-reviews", inbox::scene_reviews),
    ("wallets-smart-import-coverage", inbox::scene_coverage),
    ("wallets-smart-import-details", |a| {
        inbox::scene_details(a, false)
    }),
    ("wallets-smart-import-empty", |a| {
        inbox::scene_details(a, true)
    }),
    ("wallets-imports", |a| super::scene_route(a, "/imports")),
    ("wallets-imports-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        super::scene_route(a, "/imports");
    }),
    ("wallets-imports-files", |a| {
        super::scene_route(a, "/imports");
        a.wallets.imports.category = Some("files");
    }),
    ("wallets-imports-exchanges", |a| {
        super::scene_route(a, "/imports");
        a.wallets.imports.category = Some("exchanges");
    }),
    ("wallets-imports-setup", |a| {
        super::scene_route(a, "/imports");
        select(a, "csv");
        super::add::settle(a);
    }),
];
