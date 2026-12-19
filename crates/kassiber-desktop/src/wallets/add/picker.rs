//! One cross-category search. Each result opens its own setup or import action.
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

fn category_matches(src: &Source, query: &str) -> bool {
    CATEGORIES
        .iter()
        .any(|c| c.id == src.category && c.label().to_lowercase().contains(query))
}

fn format_matches(src: &Source, query: &str) -> bool {
    src.format_label()
        .is_some_and(|label| label.to_lowercase().contains(query))
        || src
            .path_label()
            .is_some_and(|label| label.to_lowercase().contains(query))
}

fn device_action_matches(query: &str) -> bool {
    t("connections:pro.hardwareWallet")
        .to_lowercase()
        .contains(query)
        || t("connections:pro.hardwareHint")
            .to_lowercase()
            .contains(query)
}

fn method_matches(src: &Source, method: super::hardware::Method, query: &str) -> bool {
    super::hardware::matches(method, src.id, query)
        || (method == super::hardware::Method::Import && format_matches(src, query))
        || ((src.id != "descriptor" || method == super::hardware::Method::Import)
            && (src.title().to_lowercase().contains(query) || src.id == query))
}

// The device panel has its own filter. Preserve the underlying catalog query for Back.
fn filter(app: &App) -> (&'static str, String) {
    if super::hardware::active(app) {
        ("wallets", String::new())
    } else {
        (
            app.ov.add_category.unwrap_or("wallets"),
            app.ov.add_search.text.trim().to_lowercase(),
        )
    }
}

pub(super) fn visible(app: &App) -> Vec<&'static Source> {
    let (category, query) = filter(app);
    let sources = SOURCES.iter();
    let sources = sources.chain(
        crate::overview::catalog::DEVICES
            .iter()
            .filter(|_| super::hardware::available(app)),
    );
    let available = super::hardware::available(app);
    let mut shown: Vec<_> = sources
        .filter(|s| app.prefs.developer_tools || !s.dev_only)
        .filter(|s| !super::history_import(app) || super::is_history_source(s))
        .filter(|s| super::history_import(app) || !super::meta::history_only(s.id))
        .filter(|s| {
            if query.is_empty() {
                return s.category == category;
            }
            if available && super::hardware::has_methods(app, s.id) {
                return (s.id == "descriptor" && device_action_matches(&query))
                    || super::hardware::methods(s.id).any(|m| method_matches(s, m, &query))
                    || category_matches(s, &query);
            }
            s.title().to_lowercase().contains(&query)
                || s.id == query
                || format_matches(s, &query)
                || category_matches(s, &query)
        })
        .collect();
    // Keep categories contiguous even when a new integration is appended to the catalog.
    shown.sort_by_key(|src| CATEGORIES.iter().position(|c| c.id == src.category));
    shown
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
    scale: f32,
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
        .child(art_at(app, scale, tk, src, art_pt, inner, icon_pt))
}

fn category_button(app: &App, tk: &Tk, c: &'static Category) -> El {
    let (category, query) = filter(app);
    let active = category == c.id && query.is_empty();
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
        .on_press(move |a: &mut App, tx: &mut Tx| {
            tx.scroll_to_instant("add-sources", 0., 0.);
            // `selectCategory`: the first source of the category becomes the selection (a
            // history import only offers its file formats).
            super::hardware::back(a);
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

#[derive(Clone, Copy)]
enum Action {
    Open(&'static Source),
    Method(&'static Source, super::hardware::Method),
    Devices,
}

impl Action {
    fn run(self, a: &mut App) {
        if !a.ov.add_open || super::st(a).step != super::Step::Source || super::submitting(a) {
            return;
        }
        super::mark_history_chosen(a);
        match self {
            Self::Devices => super::hardware::show(a),
            Self::Open(src) => {
                a.ov.add_selected = Some(src.id);
                super::continue_to_setup(a);
            }
            Self::Method(src, method) => {
                a.ov.add_selected = Some(src.id);
                super::hardware::choose(a, src.id, method);
            }
        }
    }

    fn key(self) -> String {
        use super::hardware::Method;
        match self {
            Self::Open(src) => format!("add-source-{}", src.id),
            Self::Devices => "add-method-devices".into(),
            Self::Method(src, m) => {
                let name = match m {
                    Method::Usb(_) => "usb",
                    Method::Airgap => "air",
                    Method::Keys => "keys",
                    Method::Import if src.id == "ledger" => "csv",
                    Method::Import => "import",
                };
                if src.id == "descriptor" {
                    format!("add-method-{name}")
                } else {
                    format!("add-method-{}-{name}", src.id)
                }
            }
        }
    }

    fn row(self, app: &App, scale: f32, tk: &Tk) -> El {
        use super::hardware::Method;
        let icon = |i| source_icon(tk, i);
        let logo = |src| {
            artwork(
                app,
                scale,
                tk,
                src,
                tk.r(2.),
                tk.r(0.125),
                tk.r(logos::role::SOURCE_ROW),
                tk.r(1.25),
                tk.r(0.375),
            )
        };
        let (art, title, hint, planned) = match self {
            Self::Devices => (
                icon(&I::CABLE),
                t("connections:pro.hardwareWallet"),
                t("connections:pro.hardwareHint"),
                false,
            ),
            Self::Method(src, method) => {
                let (i, title, hint) = match method {
                    Method::Usb(_) => (
                        &I::CABLE,
                        "connections:pro.connected",
                        "connections:pro.usbHint",
                    ),
                    Method::Airgap => (
                        &I::SCAN_LINE,
                        "connections:pro.offlineKey",
                        "connections:pro.offlineHint",
                    ),
                    Method::Keys => (
                        &I::KEY_ROUND,
                        "connections:pro.publicSetup",
                        "connections:pro.combineHint",
                    ),
                    Method::Import if src.id == "ledger" => (
                        &I::FILE_INPUT,
                        "connections:pro.csv",
                        "connections:pro.csvHint",
                    ),
                    Method::Import => (
                        &I::FILE_INPUT,
                        "connections:pro.importWallet",
                        "connections:pro.importFormats",
                    ),
                };
                if src.id == "descriptor" {
                    (icon(i), t(title), t(hint), false)
                } else {
                    let title = if src.id == "ledger" && method == Method::Import {
                        t(title)
                    } else {
                        format!("{} · {}", src.title(), t(title))
                    };
                    (logo(src), title, t(hint), false)
                }
            }
            Self::Open(src) => {
                let hint = if super::meta::meta(src.id).forward_to == Some("descriptor") {
                    t("connections:pro.importWallet")
                } else {
                    src.format_label()
                        .filter(|l| *l != src.title() && !l.contains('_'))
                        .or_else(|| src.path_label())
                        .unwrap_or_else(|| src.description())
                };
                (logo(src), src.title(), hint, src.planned)
            }
        };
        let item = source_row(tk, self.key(), art, title, hint, planned);
        if planned {
            item
        } else {
            item.on_press(move |a: &mut App| self.run(a))
        }
    }
}

pub(in crate::wallets) fn source_icon(tk: &Tk, icon: &'static rune::Icon) -> El {
    row()
        .size(tk.r(2.), tk.r(2.))
        .center()
        .a11y_hidden()
        .child(ic(icon, tk.r(1.25), tk.fg))
}

pub(in crate::wallets) fn source_row(
    tk: &Tk,
    key: impl rune::IntoMemoKey,
    art: El,
    title: String,
    hint: String,
    planned: bool,
) -> El {
    let item = row()
        .key(key)
        .w_full()
        .center_y()
        .gap(tk.r(0.8))
        .px(tk.r(0.7))
        .py(tk.r(0.65))
        .radius(tk.r(0.5))
        .label(format!("{title} · {hint}"))
        .child(art)
        .child(
            col()
                .grow(1.)
                .w(0.)
                .min_w(0.)
                .gap(tk.r(0.12))
                .child(text(title).font(tk.tsm(550.)).color(tk.fg).wrap())
                .child(text(hint).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
        );
    if planned {
        item.child(planned_badge(tk))
    } else {
        item.role("button")
            .focusable(true)
            .hover(tk.row_hover)
            .focus_highlight(tk.accent)
            .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
    }
}

fn actions(app: &App, shown: &[&'static Source]) -> Vec<Action> {
    use super::hardware::{self, Method};
    let mut list = Vec::new();
    let query = app.ov.add_search.text.trim().to_lowercase();
    for &src in shown {
        if !hardware::has_methods(app, src.id) {
            list.push(Action::Open(src));
            continue;
        }
        let browsing = query.is_empty() || category_matches(src, &query);
        if src.id == "descriptor" {
            if browsing || method_matches(src, Method::Import, &query) {
                list.push(Action::Method(src, Method::Import));
            }
            if browsing || device_action_matches(&query) {
                list.push(Action::Devices);
            }
            if browsing || method_matches(src, Method::Keys, &query) {
                list.push(Action::Method(src, Method::Keys));
            }
            if !browsing && method_matches(src, Method::Airgap, &query) {
                list.push(Action::Method(src, Method::Airgap));
            }
        } else {
            // Browsing groups USB devices in one grid. Keep offline-only brands
            // and the independent Ledger Live transaction import discoverable.
            for method in hardware::methods(src.id) {
                let show = if browsing {
                    matches!(
                        (src.id, method),
                        ("ledger", Method::Import) | ("foundation-passport", Method::Airgap)
                    )
                } else {
                    method_matches(src, method, &query)
                };
                if show {
                    list.push(Action::Method(src, method));
                }
            }
        }
    }
    list
}

fn results(list: El, app: &App, scale: f32, tk: &Tk, options: Vec<Action>) -> El {
    let searching = !app.ov.add_search.text.trim().is_empty();
    let category = |action: Action| match action {
        Action::Open(src) | Action::Method(src, _) => src.category,
        Action::Devices => "wallets",
    };
    let len = options.len();
    let version = (
        app.ov.add_category,
        app.ov.add_search.text.clone(),
        len,
        app.prefs.developer_tools,
        super::history_import(app),
        super::hardware::available(app),
    );
    let options = std::rc::Rc::new(options);
    let keys = options.clone();
    let draw = move |app: &App, tk: &Tk, i: usize| {
        let action = options[i];
        let id = category(action);
        let item = action.row(app, scale, tk);
        if searching
            && (i == 0 || category(options[i - 1]) != id)
            && let Some(c) = CATEGORIES.iter().find(|c| c.id == id)
        {
            return col()
                .w_full()
                .child(
                    text(c.label())
                        .font(tk.txs(550.))
                        .color(tk.muted_fg)
                        .px(tk.r(0.75))
                        .py(tk.r(0.45)),
                )
                .child(item.key(format!("{}-action", action.key())))
                .key(action.key());
        }
        item
    };
    if len <= 24 {
        return list.children((0..len).map(|i| draw(app, tk, i)));
    }
    let theme = tk.clone();
    list.key("add-result-list")
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            len,
            tk.r(3.85),
            move |_: &App, i| keys[i].key().into(),
            move |a: &App, i| draw(a, &theme, i),
        )
        .virtual_rows_version(version)
        .virtual_overscan(0.5, 0.25)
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
                cx.env().scale,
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

/// Resolve against the visible catalog again at activation time.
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
    width: f32,
    popups: &mut Vec<El>,
) -> El {
    let history = super::history_import(app);
    let anchor = "add-category";
    let open = super::st(app).select.as_deref() == Some(anchor);
    let (current, query) = filter(app);
    let category = CATEGORIES
        .iter()
        .find(|c| c.id == current)
        .unwrap_or(&CATEGORIES[0]);
    let label = t("connections:pro.category");
    let shown_category = if query.is_empty() {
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
    let wide = width >= tk.r(42.);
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
                current == c.id && query.is_empty(),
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
    let devices = super::hardware::active(app);
    let search = row()
        .w_full()
        .h(tk.r(3.0))
        .px(tk.r(1.0))
        .gap(tk.r(0.625))
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .child(
            crate::ui::fields::search_frame(tk)
                .grow(1.)
                .min_w(0.)
                .child(
                    text_input(
                        if devices {
                            &super::st(app).device_search
                        } else {
                            &app.ov.add_search
                        },
                        tk.tsm(500.0),
                    )
                    .key(if devices {
                        "add-device-search"
                    } else {
                        "add-search"
                    })
                    .single_line()
                    .placeholder(
                        t(if devices {
                            "connections:pro.searchDevices"
                        } else {
                            "connections:pro.searchSources"
                        }),
                        tk.sidebar_muted_fg,
                    )
                    .color(tk.fg)
                    .caret(tk.fg, tk.primary.alpha(0.3))
                    .label(t(if devices {
                        "connections:pro.searchDevices"
                    } else {
                        "connections:add.searchPlaceholder"
                    }))
                    .on_edit(move |a: &mut App| {
                        if devices {
                            &mut super::stm(a).device_search
                        } else {
                            &mut a.ov.add_search
                        }
                    })
                    .on_input_change(move |_: &mut App, tx: &mut Tx| {
                        tx.scroll_to_instant(
                            if devices {
                                "add-devices"
                            } else {
                                "add-sources"
                            },
                            0.,
                            0.,
                        )
                    })
                    .on_submit(|a: &mut App, _| {
                        if super::hardware::active(a) {
                            super::hardware::submit_search(a);
                        } else if let [action] = actions(a, &visible(a)).as_slice() {
                            action.run(a);
                        }
                    })
                    .grow(1.0)
                    .min_w(0.0),
                ),
        )
        .children((!wide).then_some(filter));
    let mut list = col().w_full().padding(tk.r(0.65)).gap(tk.r(0.125));
    if devices {
        list = list.child(super::hardware::panel(
            app,
            tk,
            width - if wide { tk.r(12.) } else { 0. },
        ));
    } else {
        let options = actions(app, shown);
        if options.is_empty() {
            let msg = if app.ov.add_search.text.trim().is_empty() {
                "connections:add.noFilterMatch"
            } else {
                "connections:add.noSearchMatch"
            };
            list = list.child(
                text(t(msg))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .padding(tk.r(0.625))
                    .wrap(),
            );
        }
        list = results(list, app, cx.env().scale, tk, options);
    }
    let middle = col().h_full().grow(1.).min_w(0.).child(
        col()
            .key(if devices {
                "add-devices"
            } else {
                "add-sources"
            })
            .w_full()
            .grow(1.)
            .min_h(0.)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    );
    let mut body = row().w_full();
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
                .w(tk.r(12.))
                .h_full()
                .border_sides([0., 1., 0., 0.], tk.border)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(categories),
        );
    }
    col()
        .w_full()
        .h_full()
        .child(search)
        .child(body.min_h(0.).grow(1.).child(middle))
}

#[cfg(all(test, feature = "tooling"))]
mod tests {
    use super::super::hardware::Method;
    use super::*;
    #[test]
    fn search_distinguishes_wallet_exports_devices_and_history() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        super::super::open(&mut a, None);
        let mut search = |q: &str| {
            a.ov.add_search = rune::TextEdit::new(q);
            actions(&a, &visible(&a))
        };
        let ledger = search("Ledger");
        assert!(matches!(
            ledger.as_slice(),
            [
                Action::Method(_, Method::Usb(_)),
                Action::Method(_, Method::Import),
                ..
            ]
        ));
        assert!(
            matches!(search("ledgerlive_csv").as_slice(), [Action::Method(src,Method::Import)] if src.id == "ledger")
        );
        let core = search("Bitcoin Core");
        assert!(
            core.iter()
                .any(|x| matches!(x,Action::Method(s,Method::Import) if s.id=="descriptor"))
        );
        assert!(
            core.iter()
                .any(|x| matches!(x,Action::Open(s) if s.id=="bitcoin-core"))
        );
        assert!(matches!(search("Sparrow").as_slice(),[Action::Open(s)] if s.id=="sparrow"));
    }

    #[test]
    fn hardware_search_can_open_a_device_from_another_category_and_go_back() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        super::super::open(&mut a, None);
        a.ov.add_category = Some("nodes");
        let query = t("connections:pro.hardwareWallet");
        a.ov.add_search = rune::TextEdit::new(&query);
        let devices = actions(&a, &visible(&a))
            .into_iter()
            .find(|action| matches!(action, Action::Devices))
            .unwrap();
        devices.run(&mut a);
        assert!(super::super::hardware::active(&a));
        a.wallets.add.device_search = rune::TextEdit::new("trezor");
        super::super::hardware::submit_search(&mut a);
        assert!(a.wallets.pro.open);
        a.go_back();
        assert_eq!(a.wallets.add.device_search.text, "trezor");
        a.go_back();
        assert_eq!(a.ov.add_category, Some("nodes"));
        assert_eq!(a.ov.add_search.text, query);
        assert!(!super::super::hardware::active(&a));
    }

    #[test]
    fn a_long_category_builds_only_visible_rows_and_reaches_the_last_source() {
        let size = (600., 440.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "source-picker",
            size,
            crate::app::tests::quiet_app,
            |a: &App, cx: &mut Cx<App>| {
                let tk = a.tk();
                let items = SOURCES.iter().map(Action::Open).collect();
                col()
                    .w_full()
                    .h_full()
                    .key("scroll")
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(results(col().w_full(), a, cx.env().scale, &tk, items))
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        for _ in 0..5 {
            rt.frame(1. / 60.);
        }
        let last = format!("add-source-{}", SOURCES.last().unwrap().id);
        assert!(rt.find("add-source-descriptor").is_some());
        assert!(rt.find(&last).is_none());
        rt.update(|_, tx| tx.scroll_to_instant("scroll", 0., 100000.));
        for _ in 0..8 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("add-source-descriptor").is_none());
        assert!(rt.find(&last).is_some());
    }
}
