//! The dialog's first step, the source picker, as the web draws it: the command palette's three
//! columns (categories, a searchable source list, the selected source's summary). Moved here
//! from overview/add_connection.rs; the catalog is the web's own (overview/catalog.rs).

use rune::{Color, Cx, El, TextStyle, Tx, col, el, row, text, text_input};

use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::logos::{self, Logo};
use crate::overview::add_connection::{Art, Category, Frame, Source};
use crate::overview::catalog::{CATEGORIES, DEVICES, SOURCES};
use crate::theme::Tk;
use crate::ui::ic;

fn h(s: &str) -> Color {
    rune::color::hex(s).expect("hex")
}

pub fn selected(app: &App) -> &'static Source {
    let id = app.ov.add_selected.unwrap_or(SOURCES[0].id);
    SOURCES.iter().find(|s| s.id == id).unwrap_or(&SOURCES[0])
}

/// `visibleSources`: the active category, or the whole catalog matched by a search.
fn visible(app: &App) -> Vec<&'static Source> {
    let query = app.ov.add_search.text.trim().to_lowercase();
    let category = app.ov.add_category.unwrap_or("wallets");
    let device_group = available(app) && query.is_empty();
    SOURCES
        .iter()
        .filter(|s| app.prefs.developer_tools || !s.dev_only)
        .filter(|s| !device_group || s.id == "ledger" || app.ov.add_selected == Some(s.id) || !hardware_brand(s.id))
        .filter(|s| !super::history_import(app) || super::is_history_source(s))
        .filter(|s| super::history_import(app) || !super::meta::history_only(s.id))
        .filter(|s| {
            if query.is_empty() {
                s.category == category
            } else {
                format!("{} {} {}", s.title(), s.description(), s.id)
                    .to_lowercase()
                    .contains(&query)
                || format_matches(s, &query)
                || (s.id=="descriptor" && "wallet import qr bbqr xpub ypub zpub bsms output descriptor bitcoin core electrum caravan multisig".contains(&query))
            }
        })
        .collect()
}

/// A search also finds a source by the export it reads, such as `ledgerlive_csv`.
fn format_matches(src: &Source, query: &str) -> bool {
    [src.format_label(), src.path_label()]
        .into_iter()
        .flatten()
        .any(|label| label.to_lowercase().contains(query))
}

/// Continue only with a visible source. In particular a search must not
/// accidentally launch the form for an earlier, now hidden selection.
pub(super) fn choice(app: &App) -> Option<&'static Source> {
    if super::st(app).hardware {
        return None;
    }
    selected_visible(app, &visible(app))
}
fn selected_visible(app: &App, shown: &[&'static Source]) -> Option<&'static Source> {
    shown
        .iter()
        .copied()
        .find(|s| s.id == selected(app).id)
        .or_else(|| shown.first().copied())
}

fn hardware_brand(id: &str) -> bool {
    matches!(
        id,
        "bitbox" | "coldcard" | "foundation-passport" | "ledger" | "trezor"
    )
}
fn devices() -> impl Iterator<Item = &'static Source> {
    SOURCES
        .iter()
        .filter(|s| hardware_brand(s.id))
        .chain(DEVICES)
}

pub(super) fn brand_name(id: &str) -> Option<String> {
    devices()
        .find(|s| s.id == id)
        .or_else(|| super::source(id))
        .map(Source::title)
}

fn available(a: &App) -> bool {
    a.ov.add_open
        && !a.locked
        && !a.prefs.hide_sensitive()
        && !super::history_import(a)
        && !super::submitting(a)
        && super::st(a).step == super::Step::Source
}

fn matches_device(src: &Source, query: &str) -> bool {
    format!("{} {}", src.title(), src.id)
        .to_lowercase()
        .contains(query)
}

pub(super) fn open_device(a: &mut App, id: &'static str) {
    if !available(a) {
        return;
    }
    let Some(brand) = devices().find(|src| src.id == id) else {
        return;
    };
    let src = super::source("descriptor").unwrap();
    a.ov.add_selected = Some(src.id);
    super::reset_form(a, src);
    let s = super::stm(a);
    s.form.label = rune::TextEdit::new(brand.title());
    s.import.brand = Some(id);
    s.step = super::Step::Setup;
}

/// A catalog device's logo at the size of its tile.
pub(super) fn device_art(app: &App, cx: &Cx<App>, tk: &Tk, id: &str) -> El {
    devices().find(|src| src.id == id).map_or_else(el, |src| {
        art(app, cx, tk, src, tk.r(1.7), tk.r(2.), tk.r(1.4))
    })
}

fn hardware(app: &App, cx: &Cx<App>, tk: &Tk, query: &str) -> El {
    let all = super::st(app).hardware;
    let mut grid = col().w_full().gap(tk.r(0.65));
    let models: Vec<_> = devices()
        .filter(|d| {
            if all {
                !super::usb::listed(app, d.id)
            } else {
                matches_device(d, query)
            }
        })
        .collect();
    let columns = if all && (app.shell.window_w <= 0. || app.shell.window_w >= tk.r(45.)) {
        3
    } else if all && app.shell.window_w >= tk.r(34.) {
        2
    } else {
        1
    };
    for group in models.chunks(columns) {
        let mut line = row().w_full().gap(tk.r(0.65));
        for &src in group {
            let id = src.id;
            let name = src.title();
            let label = t(if crate::wallets::usb::Device::of(id).is_some() {
                "connections:usb.tile"
            } else {
                "connections:usb.tileExport"
            });
            let tile = row()
                .key(format!("add-hardware-{id}"))
                .role("button")
                .label(format!("{name} · {label}"))
                .focusable(true)
                .grow(1.)
                .w(0.)
                .min_w(0.)
                .min_h(tk.r(4.5))
                .padding(tk.r(0.85))
                .gap(tk.r(0.75))
                .center_y()
                .radius(tk.r(0.65))
                .border(1., tk.border)
                .border_layout()
                .hover(tk.row_hover)
                .child(art(app, cx, tk, src, tk.r(1.7), tk.r(2.), tk.r(1.4)))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(tk.r(0.2))
                        .child(text(name).font(tk.tsm(600.)).color(tk.fg).wrap())
                        .child(text(label).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
                )
                .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                .on_press(move |a: &mut App| open_device(a, id));
            line = line.child(tile);
        }
        for _ in group.len()..columns {
            line = line.child(el().grow(1.).w(0.));
        }
        grid = grid.child(line);
    }
    grid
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
    art_at(app, cx.env().scale, tk, src, art, frame, icon_pt)
}

pub fn art_at(
    app: &App,
    scale: f32,
    tk: &Tk,
    src: &'static Source,
    art: f32,
    frame: f32,
    icon_pt: f32,
) -> El {
    match &src.art {
        Art::File(..) => logo_file(tk, src).map_or_else(
            || el().size(frame, frame),
            |l| logos::fitted_at(app, scale, l, art, frame),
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
        .role("button")
        .label(c.label())
        .focusable(true)
        .on_press(move |a: &mut App| {
            // `selectCategory`: the first source of the category becomes the selection (a
            // history import only offers its file formats).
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
    let title = if id == "ledger" {
        "Ledger Live".to_owned()
    } else {
        src.title()
    };
    let detail = src
        .format_label()
        .or_else(|| src.path_label())
        .unwrap_or_default();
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
        .help(src.description())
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
    if app.shell.window_w > 0. && app.shell.window_w < tk.r(40.) {
        return r;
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

/// A step into another part of the dialog, above the sources.
pub(super) fn action_row(tk: &Tk, key: &str, icon: &'static rune::Icon, label: String) -> El {
    row()
        .w_full()
        .key(key.to_owned())
        .role("button")
        .label(label.clone())
        .focusable(true)
        .center_y()
        .gap(tk.r(0.75))
        .padding(tk.r(0.65))
        .radius(tk.r(0.5))
        .hover(tk.row_hover)
        .child(ic(icon, tk.r(1.3), tk.fg))
        .child(text(label).font(tk.tsm(600.)).color(tk.fg).grow(1.).wrap())
        .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
}

/// One way to add a signer in the wallet setup, with what it needs.
pub(in crate::wallets) fn method_row(
    tk: &Tk,
    key: &str,
    icon: &'static rune::Icon,
    title: String,
    hint: String,
) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .center_y()
        .gap(tk.r(0.8))
        .px(tk.r(0.7))
        .py(tk.r(0.65))
        .radius(tk.r(0.5))
        .role("button")
        .focusable(true)
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .label(format!("{title} · {hint}"))
        .child(
            row()
                .size(tk.r(2.), tk.r(2.))
                .center()
                .a11y_hidden()
                .child(ic(icon, tk.r(1.25), tk.fg)),
        )
        .child(
            col()
                .grow(1.)
                .w(0.)
                .min_w(0.)
                .gap(tk.r(0.12))
                .child(text(title).font(tk.tsm(550.)).color(tk.fg).wrap())
                .child(text(hint).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
        )
        .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
}

/// The source step's body (`renderSourceStep`): categories, the searchable source list, and the
/// selected source's summary.
pub fn body(app: &App, cx: &mut Cx<App>, tk: &Tk) -> El {
    let shown = visible(app);
    let query = app.ov.add_search.text.trim().to_lowercase();
    let width = app.shell.window_w;
    let narrow = width > 0. && width < tk.r(56.);
    if super::st(app).hardware && available(app) {
        return col()
            .w_full()
            .h_full()
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(
                col()
                    .w_full()
                    .padding(tk.r(1.25))
                    .gap(tk.r(0.85))
                    .child(row().w_full().child(super::usb::search_button(app, tk)))
                    .children(super::usb::found(app, cx, tk))
                    .child(hardware(app, cx, tk, ""))
                    .child(row().w_full().child(super::hardware::offline(tk))),
            );
    }
    let mut cats = col().w_full().padding(tk.r(0.5)).gap(tk.r(0.125));
    let history = super::history_import(app);
    for c in CATEGORIES
        .iter()
        .filter(|c| !history || super::source_for_category(c.id, true).is_some())
    {
        cats = cats.child(category_button(app, tk, c));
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
                .placeholder(
                    t("connections:add.searchPlaceholder"),
                    tk.muted_fg.alpha(0.8),
                )
                .caret(tk.fg, tk.primary.alpha(0.3))
                .label(t("connections:add.searchPlaceholder"))
                .on_edit(|a: &mut App| &mut a.ov.add_search)
                .grow(1.0)
                .min_w(0.0),
        );
    let mut list = col().w_full().padding(tk.r(0.5)).gap(tk.r(0.125));
    let hardware_entry = available(app)
        && (if query.is_empty() {
            app.ov.add_category.unwrap_or("wallets") == "wallets"
        } else {
            t("connections:walletImport.hardware")
                .to_lowercase()
                .contains(&query)
                || "hardware qr microsd".contains(&query)
        });
    let brands =
        available(app) && !query.is_empty() && devices().any(|d| matches_device(d, &query));
    if hardware_entry {
        let label = t("connections:walletImport.hardware");
        list = list.child(
            action_row(tk, "add-hardware", &I::SCAN_LINE, label).on_press(|a: &mut App| {
                if available(a) {
                    super::stm(a).hardware = true;
                }
            }),
        );
    }
    let keys = super::hardware::keys(app, tk).filter(|_| {
        if query.is_empty() {
            app.ov.add_category.unwrap_or("wallets") == "wallets"
        } else {
            super::hardware::keys_match(&query)
        }
    });
    let keys_entry = keys.is_some();
    list = list.children(keys);
    if brands {
        list = list.child(hardware(app, cx, tk, &query));
    }
    if shown.is_empty() && !hardware_entry && !keys_entry && !brands {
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
    let active = selected_visible(app, &shown);
    for s in &shown {
        if brands && s.id != "ledger" && devices().any(|d| d.id == s.id) {
            continue;
        }
        list = list.child(source_row(
            app,
            cx,
            tk,
            s,
            active.is_some_and(|v| v.id == s.id),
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
        .w(340.0)
        .h_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().padding(tk.r(1.0)).child(summary_of(
            app,
            cx,
            tk,
            active.unwrap_or_else(|| selected(app)),
        )));
    row()
        .w_full()
        .h_full()
        .child(
            col()
                .w(if narrow { tk.r(8.) } else { 190. })
                .h_full()
                .border_sides([0.0, 1.0, 0.0, 0.0], tk.border)
                .border_layout()
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(cats),
        )
        .child(middle)
        .children((!narrow && !shown.is_empty()).then_some(right))
}

#[cfg(all(test, feature = "tooling"))]
mod tests {
    use super::*;

    #[test]
    fn a_search_finds_exports_by_format_and_never_opens_a_hidden_source() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        super::super::open(&mut a, None);
        let mut search = |q: &str| {
            a.ov.add_search = rune::TextEdit::new(q);
            visible(&a).iter().map(|s| s.id).collect::<Vec<_>>()
        };
        assert!(search("ledgerlive_csv").contains(&"ledger"));
        assert!(search("sparrow").contains(&"sparrow"));
        assert!(search("bitcoin core").contains(&"descriptor"));
        assert!(search("no-such-wallet-321").is_empty());
        a.ov.add_search = rune::TextEdit::new("no-such-wallet-321");
        assert!(choice(&a).is_none());
        a.ov.add_search = rune::TextEdit::new("address-list");
        assert_eq!(choice(&a).unwrap().id, "address-list");
    }

    #[test]
    fn devices_stay_grouped_and_hide_with_the_privacy_mode() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        super::super::open(&mut a, None);
        assert_eq!(selected(&a).id, "descriptor");
        assert!(!visible(&a).iter().any(|s| s.id == "trezor"));
        super::super::stm(&mut a).hardware = true;
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(!available(&a));
        open_device(&mut a, "trezor");
        assert_eq!(super::super::st(&a).step, super::super::Step::Source);
        a.prefs.privacy = crate::app::Privacy::Normal;
        open_device(&mut a, "trezor");
        assert_eq!(super::super::st(&a).import.brand, Some("trezor"));
    }
}
