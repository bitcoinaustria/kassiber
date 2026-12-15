//! Search across sources or filter by category. The second pane shows only the selected source.
use rune::{Color, Cx, El, TextStyle, Tx, col, el, row, text, text_input};

use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::logos::{self, Logo};
use crate::overview::add_connection::{Art, Category, Frame, Source};
use crate::overview::catalog::{CATEGORIES, SOURCES};
use crate::theme::Tk;
use crate::ui::ic;

fn h(s: &str) -> Color {
    rune::color::hex(s).expect("hex")
}

pub fn selected(app: &App) -> &'static Source {
    let id = app.ov.add_selected.unwrap_or(SOURCES[0].id);
    if super::hardware::available(app)
        && let Some(src) = crate::overview::catalog::DEVICES
            .iter()
            .find(|s| s.id == id)
    {
        return src;
    }
    SOURCES.iter().find(|s| s.id == id).unwrap_or(&SOURCES[0])
}

/// `visibleSources`: the active category, or the whole catalog matched by a search.
pub(super) fn visible(app: &App) -> Vec<&'static Source> {
    let query = app.ov.add_search.text.trim().to_lowercase();
    let category = app.ov.add_category.unwrap_or("wallets");
    let sources = SOURCES.iter();
    let sources = sources.chain(
        crate::overview::catalog::DEVICES
            .iter()
            .filter(|_| super::hardware::available(app)),
    );
    let shown = sources
        .filter(|s| app.prefs.developer_tools || !s.dev_only)
        .filter(|s| !super::history_import(app) || super::is_history_source(s))
        .filter(|s| super::history_import(app) || !super::meta::history_only(s.id))
        .filter(|s| {
            if query.is_empty() {
                return s.category == category;
            }
            if super::hardware::matches(app, s.id, &query) {
                return true;
            }
            format!(
                "{} {} {} {}",
                s.title(),
                s.description(),
                s.id,
                s.format_label().unwrap_or_default()
            )
            .to_lowercase()
            .contains(&query)
        })
        .collect::<Vec<_>>();
    super::hardware::ordered(app, shown)
}

/// The source's logo file, flattened to a black (dark: white) silhouette where the web's
/// `brightness-0 dark:invert` asks for one.
pub fn logo_file(tk: &Tk, src: &Source) -> Option<Logo> {
    let Art::File(bytes, ext, mono) = src.art else {
        return None;
    };
    let svg = ext == "svg";
    Some(Logo {
        bytes,
        svg,
        ink: (svg && mono).then_some(if tk.dark { "#ffffff" } else { "#000000" }),
    })
}

/// A source's artwork content at one size for every source: a logo file or a lettered badge
/// whose painted art is `art` points on its longer side, centred in a `frame` square, or a
/// lucide icon of `icon_pt`. The web sizes each logo by its own class (`size-7` … `size-10`,
/// `h-9 w-auto`), so the same Bitcoin coin is 28 px for one source and 36 px for the next and
/// the summary jumps while clicking through the list; here every logo shares its role's size.
pub fn art(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    src: &'static Source,
    art: f32,
    frame: f32,
    icon_pt: f32,
) -> El {
    match &src.art {
        Art::File(..) => logo_file(tk, src).map_or_else(
            || el().size(frame, frame),
            |l| logos::fitted(app, cx, l, art, frame),
        ),
        // `sourceIcon`: a 40 × 40 rounded square (rx 10) with a 10 px bold label, drawn at `art`.
        Art::Badge { fill, ink, label } => row().size(frame, frame).center().a11y_hidden().child(
            row()
                .size(art, art)
                .center()
                .radius(art * 0.25)
                .fill(h(fill))
                .child(
                    text(*label)
                        .font(TextStyle::new(art * 0.25, 700.0))
                        .color(h(ink)),
                ),
        ),
        Art::Icon(i) => {
            row()
                .size(frame, frame)
                .center()
                .a11y_hidden()
                .child(ic(i, icon_pt, tk.muted_fg))
        }
        Art::None => el().size(frame, frame),
    }
}

/// `SourceArtwork`: the logo (or icon / lettered badge) in its slot, with no frame (the owner
/// removed the web's bordered muted tile); a provider whose artwork needs its brand colour
/// behind it (`Frame::Fill`) keeps that fill.
#[allow(clippy::too_many_arguments)]
fn artwork(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    src: &'static Source,
    frame_pt: f32,
    pad: f32,
    art_pt: f32,
    icon_pt: f32,
    radius: f32,
) -> El {
    let inner = frame_pt - 2.0 * pad - 2.0;
    let mut tile = row().size(frame_pt, frame_pt).center().radius(radius);
    if let Frame::Fill(c) = src.frame {
        tile = tile.fill(h(c));
    }
    tile.a11y_hidden()
        .child(art(app, cx, tk, src, art_pt, inner, icon_pt))
}

fn category_button(app: &App, tk: &Tk, c: &'static Category) -> El {
    let active = app.ov.add_category.unwrap_or("wallets") == c.id
        && app.ov.add_search.text.trim().is_empty();
    let ink = if active { tk.fg } else { tk.muted_fg };
    let id = c.id;
    // `flex min-h-8 items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-sm`.
    row()
        .key(format!("add-category-{id}"))
        .w_full()
        .min_h(tk.r(2.0))
        .px(tk.r(0.625))
        .py(tk.r(0.375))
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.5))
        .fill(if active {
            tk.accent
        } else {
            Color::TRANSPARENT
        })
        .hover(tk.accent.alpha(0.6))
        .role("option")
        .checked(active)
        .label(c.label())
        .focusable(true)
        .on_press(move |a: &mut App| {
            // `selectCategory`: the first source of the category becomes the selection (a
            // history import only offers its file formats).
            a.wallets.add.select = None;
            super::mark_history_chosen(a);
            let Some(first) = super::source_for_category(id, super::history_import(a)) else {
                return;
            };
            a.ov.add_search = rune::TextEdit::new("");
            a.ov.add_category = Some(id);
            a.ov.add_selected = Some(first.id);
        })
        .child(ic(c.icon, tk.r(1.0), ink))
        .child(text(c.label()).font(tk.tsm(400.0)).color(ink))
}

fn source_row(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source, is_selected: bool) -> El {
    let id = src.id;
    let title = src.title();
    let detail = src
        .format_label()
        .or_else(|| src.path_label())
        .unwrap_or_default();
    let detail = if super::hardware::formats(app, id).is_some() || detail == title {
        String::new()
    } else {
        detail
    };
    let hint = src.description();
    let hint = super::hardware::formats(app, id)
        .map(|formats| format!("{title} · {formats}"))
        .unwrap_or(hint);
    let mut r = row()
        .key(format!("add-source-{id}"))
        .w_full()
        .px(tk.r(0.625))
        .py(tk.r(0.375))
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.5))
        .fill(if is_selected {
            tk.accent
        } else {
            Color::TRANSPARENT
        })
        .hover(tk.accent.alpha(0.6))
        .role("button")
        .checked(is_selected)
        .label(format!("{title} {detail}"))
        .help(hint)
        .focusable(true)
        .on_press(move |a: &mut App| {
            super::mark_history_chosen(a);
            a.ov.add_selected = Some(id);
        })
        // `size-7 rounded-md p-0.5 [&_svg]:size-4`: every logo fills the 22 px inner box.
        .child(artwork(
            app,
            cx,
            tk,
            src,
            tk.r(1.75),
            tk.r(0.125),
            tk.r(logos::role::SOURCE_ROW),
            tk.r(1.0),
            tk.r(0.375),
        ))
        .child(
            text(title)
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .truncate()
                .min_w(0.0),
        );
    if src.planned {
        r = r.child(planned_badge(tk));
    }
    // The palette's right-aligned detail column (`ml-auto max-w-[45%] truncate text-xs`).
    r.child(el().grow(1.0)).child(
        text(detail)
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .truncate()
            .max_w(tk.r(14.0)),
    )
}

/// A muted "planned" label.
fn planned_badge(tk: &Tk) -> El {
    crate::ui::tag(tk, tk.muted_fg, None, t("connections:add.plannedLabel"))
}

/// `renderSourceSummary` for `src`.
pub fn summary_of(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source) -> El {
    if let Some(methods) = super::hardware::panel(app, tk, src.id) {
        return col()
            .w_full()
            .gap(tk.r(1.3))
            .pt(tk.r(1.1))
            .child(
                col()
                    .w_full()
                    .items_center()
                    .gap(tk.r(0.7))
                    .child(artwork(
                        app,
                        cx,
                        tk,
                        src,
                        tk.r(4.5),
                        tk.r(0.25),
                        tk.r(3.35),
                        tk.r(2.5),
                        tk.r(0.65),
                    ))
                    .child(text(src.title()).font(tk.tlg(600.)).color(tk.fg).wrap()),
            )
            .child(methods);
    }
    let sub = match (src.path_label(), src.format_label()) {
        (Some(p), Some(f)) => format!("{p} · {f}"),
        (Some(p), None) => p,
        (None, Some(f)) => f,
        (None, None) => String::new(),
    };
    let mut head = col().w_full().gap(tk.r(0.5)).child(
        row()
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            // Default `size-12` frame with `p-1`; every logo at the catalog's usual `size-9`.
            .child(artwork(
                app,
                cx,
                tk,
                src,
                tk.r(3.0),
                tk.r(0.25),
                tk.r(logos::role::SOURCE_SUMMARY),
                tk.r(1.5),
                tk.r(0.5),
            ))
            .child(
                col()
                    .min_w(0.0)
                    .grow(1.0)
                    .child(
                        text(src.title())
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .truncate(),
                    )
                    .child(text(sub).font(tk.txs(400.0)).color(tk.muted_fg).wrap()),
            ),
    );
    let mut badges = row().gap(tk.r(0.5)).flex_wrap();
    if src.planned {
        badges = badges.child(planned_badge(tk));
    }
    if let Some(href) = src.docs_href {
        badges = badges.child(
            crate::ui::button::button(
                tk,
                format!("add-docs-{}", src.id),
                crate::ui::button::Variant::Link,
                crate::ui::button::Size::Xs,
                Some(&crate::icons::EXTERNAL_LINK),
                &t("connections:add.docs"),
                true,
            )
            .role("link")
            .on_press(move |_a: &mut App, tx: &mut Tx| {
                let _ = tx.open_url(href);
            }),
        );
    }
    head = head.child(badges);
    let mut details = col().w_full().gap(tk.r(0.5));
    for d in src.details() {
        details = details.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .items_start()
                .child(
                    el().mt(tk.r(0.5))
                        .size(tk.r(0.25), tk.r(0.25))
                        .radius(tk.r(0.125))
                        .fill(tk.muted_fg.alpha(0.6)),
                )
                .child(
                    text(d)
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }
    col()
        .w_full()
        .gap(tk.r(1.0))
        .child(head)
        .child(
            text(src.description())
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .wrap(),
        )
        .child(details)
        .child(
            col()
                .w_full()
                .pt(tk.r(0.75))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(
                    text(t("connections:add.trademarkDisclaimer"))
                        .font(tk.txs(400.0).lh(tk.r(1.0)))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        )
}

/// The preview and Continue button must refer to the same visible result.
pub(super) fn choice(app: &App, shown: &[&'static Source]) -> Option<&'static Source> {
    let current = selected(app);
    shown
        .iter()
        .copied()
        .find(|s| s.id == current.id)
        .or_else(|| shown.first().copied())
}

pub(super) fn body(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    shown: &[&'static Source],
    selected: Option<&'static Source>,
    width: f32,
    popups: &mut Vec<El>,
) -> El {
    let summary_width = (width * 0.41).min(tk.r(22.));
    let history = super::history_import(app);
    let anchor = "add-category";
    let open = super::st(app).select.as_deref() == Some(anchor);
    let current = app.ov.add_category.unwrap_or("wallets");
    let category = CATEGORIES
        .iter()
        .find(|c| c.id == current)
        .unwrap_or(&CATEGORIES[0]);
    let label = t("connections:pro.category");
    let shown_category = if app.ov.add_search.text.trim().is_empty() {
        category.label()
    } else {
        t("connections:pro.allSources")
    };
    let filter = crate::ui::popup::trigger(
        row()
            .key(anchor)
            .role("combobox")
            .label(label.clone())
            .a11y_value(shown_category.clone())
            .focusable(true)
            .center_y()
            .gap(tk.r(0.4))
            .px(tk.r(0.55))
            .h(tk.r(2.))
            .radius(tk.r(0.4))
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .child(text(shown_category).font(tk.tsm(500.)).color(tk.fg))
            .child(ic(&I::CHEVRON_DOWN, tk.r(0.9), tk.muted_fg)),
        crate::ui::popup::Kind::Listbox,
        open,
        move |a| a.wallets.add.select = (!open).then(|| anchor.to_owned()),
    );
    let wide = width >= tk.r(55.);
    if !wide && open {
        let mut menu = crate::ui::popup::Popup::listbox(anchor, |a| a.wallets.add.select = None);
        for c in CATEGORIES
            .iter()
            .filter(|c| !history || super::source_for_category(c.id, true).is_some())
        {
            menu.item(
                category_button(app, tk, c),
                format!("add-category-{}", c.id),
                c.label(),
                true,
                current == c.id && app.ov.add_search.text.trim().is_empty(),
            );
        }
        menu.mount(
            tk,
            popups,
            col().w(tk.r(13.)).padding(tk.r(0.35)).label(label),
            |list| crate::shell::glass(tk, col().min_h(0.).child(list)),
            rune_kit::Placement::BottomStart,
            4.,
        );
    }
    let search = row()
        .w_full()
        .h(tk.r(3.0))
        .px(tk.r(1.0))
        .gap(tk.r(0.625))
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .child(ic(&I::SEARCH, tk.r(1.0), tk.muted_fg))
        .child(
            text_input(&app.ov.add_search, tk.tbase(400.0))
                .key("add-search")
                .single_line()
                .placeholder(t("connections:pro.searchSources"), tk.muted_fg)
                .color(tk.fg)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .label(t("connections:add.searchPlaceholder"))
                .on_edit(|a: &mut App| &mut a.ov.add_search)
                .grow(1.0)
                .min_w(0.0),
        )
        .children((!wide).then_some(filter));
    let mut list = col().w_full().padding(tk.r(0.5)).gap(tk.r(0.125));
    if shown.is_empty() {
        let msg = if app.ov.add_search.text.trim().is_empty() {
            "connections:add.noFilterMatch"
        } else {
            "connections:add.noSearchMatch"
        };
        list = list.child(
            text(t(msg))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .px(tk.r(0.625))
                .py(tk.r(0.5)),
        );
    }
    for s in shown {
        list = list.child(source_row(
            app,
            cx,
            tk,
            s,
            selected.is_some_and(|x| x.id == s.id),
        ));
    }
    let middle = col()
        .h_full()
        .grow(1.0)
        .min_w(0.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(search)
        .child(
            col()
                .key("add-sources")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        );
    let right = col()
        .w(summary_width)
        .h_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .padding(tk.r(1.0))
                .children(selected.map(|src| summary_of(app, cx, tk, src))),
        );
    let mut body = row().w_full().h_full();
    if wide {
        let mut categories = col().w_full().padding(tk.r(0.5)).gap(tk.r(0.125));
        for c in CATEGORIES
            .iter()
            .filter(|c| !history || super::source_for_category(c.id, true).is_some())
        {
            categories = categories.child(category_button(app, tk, c).role("button"));
        }
        body = body.child(
            col()
                .w(190.)
                .h_full()
                .border_sides([0., 1., 0., 0.], tk.border)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(categories),
        );
    }
    body.child(middle).child(right)
}

#[cfg(test)]
mod history_only_tests {
    use super::*;

    /// The coinos v3 file source shows only when importing history into a wallet; new Coinos
    /// connections start from the one Coinos setup.
    #[test]
    fn the_coinos_v3_file_source_shows_only_in_history_mode() {
        let mut app = crate::app::tests::quiet_app();
        app.ov.add_search = rune::TextEdit::new("coinos");
        let ids = |app: &App| visible(app).iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(&app), ["coinos"]);
        app.wallets.add.history = Some(Default::default());
        assert_eq!(ids(&app), ["coinosv3"]);
    }
}
