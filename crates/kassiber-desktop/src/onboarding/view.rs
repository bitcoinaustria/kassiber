//! Welcome's screens: the window frame (`WindowFrame` without a shell), the start page
//! (`StartChoicePanel`), the setup wizard (`index.tsx` + `steps/*`, `ConnectionsFields`,
//! `AiFields`) and the opened-folder panel (`ImportProjectPanel`).

use rune::{Color, Cx, El, TextStyle, col, el, row, text};
use rune_kit::TextInput;
use rune_kit::{Placement, ScrollBar, ScrollBarStyle};
use serde_json::Value;

use super::fields::{self as f, Choice, Text, ink, opt};
use super::model::{
    self as m, BackendKind, BackendMode, DbMode, Folder, Reach, Strength, is_native_locator,
};
use super::{BackendRow, Flow, STEPS, Test};
use crate::app::App;
use crate::i18n::{Lang, t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button, button_trailing};
use crate::ui::fields::{field, form_kit};
use crate::ui::ic;
use crate::ui::oneline::{Cut, revealed};

const SM: f32 = 640.0;
const MD: f32 = 768.0;
const LG: f32 = 1024.0;

fn win(app: &App) -> (f32, f32) {
    if let Some([w, h]) = rune::memo::layout_size("sh-root") {
        return (w, h);
    }
    let w = if app.shell.window_w > 0.0 {
        app.shell.window_w
    } else {
        1440.0
    };
    let h = if app.shell.window_h > 0.0 {
        app.shell.window_h
    } else {
        900.0
    };
    (w, h)
}

/// `WindowFrame` for a screen that draws no shell: the title bar row (window chrome on macOS,
/// the alpha notice at its right end) and the page on the inset panel.
pub fn root(app: &App, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    cx.web_focus();
    crate::shell::wordmark::observe(app, cx);
    let mut tk = app.tk();
    if tk.dark {
        // Secondary text stays readable over the dawn light behind these screens.
        tk.muted_fg = rune::color::hex("#b4b4b8").expect("hex");
    }
    let (w, h) = win(app);
    let mut bar = row()
        .key("titlebar")
        .w_full()
        .h(40.0)
        .center_y()
        .justify_end()
        // The alpha chip ends where the Windows caption buttons start (`Cx::chrome_insets`).
        .pr(tk.r(0.75) + cx.chrome_insets().trailing)
        .fill(tk.chrome)
        .window_drag();
    if app.prefs.alpha_visible {
        bar = bar.child(crate::shell::titlebar::alpha_chip(app, &tk, layer));
    }
    let wide = w >= MD;
    let gutter = if wide { tk.r(0.375) } else { 0.0 };
    let panel_h = (h - 40.0 - gutter).max(tk.r(20.0));
    let page = page(app, &tk, layer, panel_h - 2.0);
    // The dawn light behind the start page and setup (`crate::art`), inside the border.
    let (field_w, field_h) = (w - 2.0 * gutter - 2.0, panel_h - 2.0);
    let light = crate::art::welcome_light(app, &tk, field_w, field_h, [gutter + 1.0, 41.0])
        .map(|l| crate::art::backdrop(app, field_w, field_h, &l));
    let panel = col()
        .key("onb-panel")
        .w_full()
        .h_full()
        .fill(tk.background)
        .radius(if wide { tk.r(1.0) } else { 0.0 })
        .border(
            if wide { 1.0 } else { 0.0 },
            tk.border.alpha(tk.border.a * 0.7),
        )
        .border_layout()
        .clip_rounded(if wide { tk.r(1.0) } else { 0.0 })
        .children(light)
        .child(page);
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(gutter)
        .pb(gutter)
        .child(panel);
    let mut root = col()
        .key("sh-root")
        .w_full()
        .h_full()
        .fill(tk.chrome)
        .on_layout(|s: &mut App, r: [f32; 4]| {
            s.shell.window_w = r[2];
            s.shell.window_h = r[3];
        })
        .child(bar)
        .child(body);
    if matches!(app.shell.popup, Some(crate::shell::Popup::Alpha)) {
        root = root
            .on_background_press(|s: &mut App| s.shell.popup = None)
            .label(t("common:actions.close"));
    }
    let sys = cx.system_dark();
    if app.prefs.theme == crate::app::ThemeMode::System && sys != app.system_dark {
        root = root.child(
            el().key(format!("sh-sysdark-{sys}"))
                .absolute(0.0, 0.0)
                .size(1.0, 1.0)
                .on_layout(move |s: &mut App, _| s.system_dark = sys),
        );
    }
    crate::shell::overlays::toasts(app, &tk, layer);
    root
}

fn page(app: &App, tk: &Tk, layer: &mut Vec<El>, panel_h: f32) -> El {
    let ui = &app.onboarding;
    if ui.flow == Flow::Setup && ui.import_selection.is_none() {
        return setup(app, tk, layer, panel_h);
    }
    #[cfg(feature = "pro")]
    if crate::settings::devices::welcome_open(app) {
        return crate::settings::devices::welcome(app, tk, panel_h, win(app).0);
    }
    let content = if ui.import_selection.is_some() {
        import_panel(app, tk, panel_h)
    } else {
        // `errorBanner` above the start page (`px-6 pt-6`).
        match ui.finish_error.as_ref().or(ui.import_error.as_ref()) {
            Some(e) => col()
                .w_full()
                .child(
                    col()
                        .w_full()
                        .px(tk.r(1.5))
                        .pt(tk.r(1.5))
                        .child(f::error_banner(tk, e)),
                )
                .child(start(app, tk, layer, panel_h - tk.r(4.5))),
            None => start(app, tk, layer, panel_h),
        }
    };
    col()
        .key("onb-scroll")
        .w_full()
        .h(panel_h)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
}

// ---- Start (`StartChoicePanel`) -----------------------------------------------------------------

fn start(app: &App, tk: &Tk, layer: &mut Vec<El>, panel_h: f32) -> El {
    let i = ink(tk);
    let ui = &app.onboarding;
    let (w, _) = win(app);
    let lg = w >= LG;
    let px = if w >= SM { tk.r(2.5) } else { tk.r(1.5) };
    let gap = if lg { tk.r(3.0) } else { tk.r(2.0) };
    let panel_w = w - 2.0 * if w >= MD { tk.r(0.375) } else { 0.0 } - 2.0;
    let inner_w = panel_w.min(tk.r(72.0)) - 2.0 * px;

    let mut actions = col().w_full().gap(tk.r(1.0));
    if ui.regtest.is_some() && !ui.loading_regtest {
        actions = actions.child(regtest_tile(app, tk));
    }
    let create = button_trailing(
        tk,
        "onb-create",
        Variant::Default,
        Size::Lg,
        Some(&I::BOOK_PLUS),
        &t("onboarding:start.createNew.title"),
        &I::ARROW_RIGHT,
        true,
    )
    .on_press(super::begin_setup);
    let open_label = t(if ui.importing {
        "onboarding:start.openExisting.titleOpening"
    } else {
        "onboarding:start.openExisting.title"
    });
    let mut open = button(
        tk,
        "onb-open",
        Variant::Outline,
        Size::Lg,
        Some(&I::FOLDER_OPEN),
        &open_label,
        !ui.importing,
    )
    .help(t("onboarding:start.openExisting.tooltipAvailable"));
    if !ui.importing {
        open = open.on_press(|a: &mut App, tx: &mut rune::Tx| super::begin_import(a, tx));
    }
    // The bundled demo book (`crate::demo`) sits beside them, so anyone can look around before
    // setting up books of their own (the lock screen offers it too).
    let buttons = row()
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.75), tk.r(0.75))
        .center_y()
        .child(create)
        .child(open);
    #[cfg(feature = "pro")]
    let buttons = buttons.child(
        button(
            tk,
            "onb-join",
            Variant::Outline,
            Size::Lg,
            Some(&I::NETWORK),
            &t("settings:devices.connectDevice"),
            !ui.importing,
        )
        .on_press(crate::settings::devices::begin_welcome),
    );
    actions =
        actions.child(buttons.child(crate::demo::chooser(app, tk, layer, ui.importing, false)));
    // `text-balance`: two lines of even length where the column holds it in two.
    let words = t("onboarding:start.headline");
    let shown = if lg { balance(&words) } else { words.clone() };
    let headline = text(shown)
        .label(words)
        .font(
            TextStyle::new(tk.r(3.0), 600.0)
                .lh(tk.r(3.15))
                .tracking(-tk.r(3.0) * 0.025),
        )
        .color(i.ink)
        .role("heading")
        .level(1)
        .wrap();
    let left = col()
        .w(inner_w)
        .gap(tk.r(2.25))
        .on_layout(|s: &mut App, r: [f32; 4]| s.dawn.hero = Some(r))
        .child(crate::shell::wordmark::animated(
            app,
            crate::shell::wordmark::Site::Start,
            2.0,
            tk.fg,
            false,
        ))
        .child(headline)
        .child(actions);

    let mut highlights = row().gap(tk.r(1.5)).role("list");
    for (glyph, key) in [
        (&I::DATABASE, "localDatabase"),
        (&I::LOCK_KEYHOLE, "encrypted"),
        (
            &I::EYE,
            if app.prefs.experimental_pro {
                "externalSigning"
            } else {
                "watchOnly"
            },
        ),
    ] {
        let s = t(&format!("onboarding:start.highlights.{key}.title"));
        highlights = highlights.child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .role("listitem")
                .label(s.clone())
                .child(ic(glyph, tk.r(0.875), i.ink3))
                .child(text(s).font(tk.tsm(400.0)).color(i.ink2)),
        );
    }
    let footer = row()
        .w(inner_w)
        .flex_wrap()
        .gaps(tk.r(1.0), tk.r(1.0))
        .center_y()
        .justify_between()
        .pt(tk.r(1.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(highlights)
        .child(language_select(app, tk, layer));

    let grid = col().gap(gap).child(left).child(footer);
    // The page sits above the dawn light's limb, as the website's hero does.
    col()
        .key("onb-start")
        .w_full()
        .min_h(panel_h)
        .items_center()
        .justify_center()
        .px(px)
        .pt(tk.r(2.5))
        .pb(tk.r(2.5).max(panel_h * 0.16))
        .child(grid)
}

/// Splits a short heading into two lines at the word break that evens their lengths.
fn balance(s: &str) -> String {
    let words: Vec<&str> = s.split(' ').collect();
    let total = s.chars().count() as i64;
    let best = (1..words.len()).min_by_key(|&k| {
        let left = words[..k].join(" ").chars().count() as i64;
        (2 * left - total).abs()
    });
    match best {
        Some(k) => format!("{}\n{}", words[..k].join(" "), words[k..].join(" ")),
        None => s.to_owned(),
    }
}

/// The developer regtest book: a choice card (stays special, docs/buttons.md), neutral like the
/// other start choices; its emerald is only on the server icon.
fn regtest_tile(app: &App, tk: &Tk) -> El {
    let i = ink(tk);
    let opening = app.onboarding.opening_regtest;
    let emerald = rune::color::hex(if tk.dark { "#34d399" } else { "#10b981" }).expect("hex");
    let title = t(if opening {
        "onboarding:start.regtest.titleOpening"
    } else {
        "onboarding:start.regtest.title"
    });
    let mut b = row()
        .key("onb-regtest")
        .w_full()
        .max_w(tk.r(28.0))
        .gap(tk.r(0.75))
        .center_y()
        .padding(tk.r(0.75))
        .radius(tk.r(0.75))
        .border(1.0, tk.border)
        .border_layout()
        .fill(crate::ui::button::soft_fill(tk))
        .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
        .role("button")
        .label(title.clone())
        .focusable(!opening)
        .disabled(opening)
        .child(
            row()
                .size(tk.r(2.0), tk.r(2.0))
                .center()
                .radius(tk.r(1.0))
                .fill(tk.background.alpha(0.6))
                .child(ic(&I::SERVER, tk.r(1.0), emerald)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(title).font(tk.tsm(600.0)).color(i.ink))
                .child(
                    text(t("onboarding:start.regtest.body"))
                        .font(tk.txs(400.0).lh(tk.r(1.25)))
                        .color(i.ink2)
                        .wrap()
                        .mt(tk.r(0.125)),
                ),
        )
        .child(ic(&I::ARROW_RIGHT, tk.r(1.0), i.ink));
    if opening {
        b = b.opacity(0.8);
    } else {
        b = b.on_press(super::open_regtest);
    }
    b
}

/// `StartLanguageSelect`: the UI language before setup (the same setting as Appearance).
fn language_select(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let i = ink(tk);
    let open = app.onboarding.lang_open;
    let current = app.prefs.lang;
    let trigger = crate::ui::fields::select(tk)
        .key("onb-lang")
        .h(tk.r(2.0))
        .border_layout()
        .role("combobox")
        .label(t("onboarding:start.language"))
        .a11y_value(current.label())
        .focusable(true)
        .child(ic(&I::LANGUAGES, tk.r(1.0), tk.muted_fg))
        .child(text(current.label()).font(tk.tsm(400.0)).color(i.ink2))
        .child(ic(&I::CHEVRON_DOWN, tk.r(1.0), tk.muted_fg.alpha(0.5)));
    let trigger = crate::ui::popup::trigger(
        trigger,
        crate::ui::popup::Kind::Listbox,
        open,
        |a: &mut App| a.onboarding.lang_open = !a.onboarding.lang_open,
    );
    if open {
        let mut p = crate::ui::popup::Popup::listbox("onb-lang", |a: &mut App| {
            a.onboarding.lang_open = false
        })
        .list_key("onb-lang-menu");
        for lang in Lang::ALL {
            let checked = lang == current;
            p.item(
                row()
                    .w_full()
                    .min_h(tk.r(2.0))
                    .pl(tk.r(0.5))
                    .pr(tk.r(2.0))
                    .center_y()
                    .radius(tk.r(0.25))
                    .role("option")
                    .checked(checked)
                    .label(lang.label())
                    .hover(tk.accent)
                    .focus_highlight(tk.accent)
                    .on_press(move |a: &mut App| {
                        a.prefs.lang = lang;
                        a.onboarding.lang_open = false;
                    })
                    .child(
                        revealed(lang.label(), Cut::End)
                            .font(tk.tsm(400.0))
                            .color(tk.fg),
                    )
                    .child(
                        row()
                            .absolute(0.0, 0.0)
                            .w_full()
                            .h(tk.r(2.0))
                            .justify_end()
                            .pr(tk.r(0.5))
                            .center_y()
                            .child(if checked {
                                ic(&I::CHECK, tk.r(1.0), tk.fg)
                            } else {
                                el()
                            }),
                    ),
                format!("onb-lang-{}", lang.code()),
                lang.label(),
                true,
                checked,
            );
        }
        let list = col()
            .min_w(tk.r(8.0))
            .padding(tk.r(0.25))
            .label(t("onboarding:start.language"));
        p.mount(
            tk,
            layer,
            list,
            |l| crate::shell::glass(tk, col().min_h(0.0).child(l)),
            Placement::BottomStart,
            tk.r(0.25),
        );
    }
    trigger
}

// ---- Setup wizard -------------------------------------------------------------------------------

fn setup(app: &App, tk: &Tk, layer: &mut Vec<El>, panel_h: f32) -> El {
    let i = ink(tk);
    let ui = &app.onboarding;
    let (w, _) = win(app);
    let sm = w >= SM;
    let labels: Vec<String> = STEPS
        .iter()
        .map(|s| t(&format!("onboarding:steps.{s}")))
        .collect();
    let summaries: Vec<Option<String>> = (0..STEPS.len())
        .map(|n| m::step_summary(n, &ui.form))
        .collect();
    let header = col()
        .w_full()
        .px(if sm { tk.r(1.5) } else { tk.r(1.25) })
        .py(tk.r(0.75))
        .child(f::stepper(tk, &labels, &summaries, ui, !sm));
    let mut body = col()
        .w_full()
        .gap(tk.r(1.0))
        .px(if sm { tk.r(1.5) } else { tk.r(1.25) })
        .py(tk.r(1.0))
        .fill(tk.background.alpha(0.3))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border.alpha(tk.border.a * 0.7))
        .border_layout();
    if let Some(e) = &ui.finish_error {
        body = body.child(f::error_banner(tk, e));
    }
    if ui.node.setup && !matches!(ui.step, 1 | 4) {
        body = body.child(super::node::summary(app, tk));
    }
    body = body.child(match ui.step {
        0 => essentials(app, tk, layer),
        1 => sync_step(app, tk, layer),
        2 => ai_step(app, tk, layer),
        3 => security_step(app, tk),
        _ => review_step(app, tk),
    });
    let brand = row()
        .w_full()
        .gap(tk.r(0.75))
        .center()
        .h(tk.r(3.75))
        .child(crate::shell::wordmark::wordmark(2.0, tk.fg, false))
        .child(
            text(t("onboarding:frame.setup"))
                .font(tk.tbase(400.0))
                .color(i.ink3),
        );
    let compact = panel_h < tk.r(42.);
    let height = (panel_h - tk.r(if compact { 1.5 } else { 5.25 })).min(tk.r(50.));
    let pane = col()
        .key(format!(
            "onb-pane-{}-{}-{}",
            ui.step,
            ui.node.setup,
            ui.form.backend_mode == Some(BackendMode::Custom)
        ))
        .w_full()
        .min_h(0.)
        .shrink()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
        .scroll_bar_styled(
            ScrollBarStyle::neutral(tk.dark)
                .always_visible()
                .inside()
                .thumb(tk.fg.alpha(0.35)),
        );
    let card = crate::art::glass(
        tk,
        col()
            .key("onb-card")
            .w_full()
            .max_h(height)
            .radius(tk.r(1.)),
        "#101010",
        0.74,
    )
    .clip_rounded(tk.r(1.))
    .child(header)
    .child(pane)
    .child(actions(app, tk));
    let mut inner = col().key("onb-setup").w_full().max_w(tk.r(48.)).px(if sm {
        tk.r(1.5)
    } else {
        tk.r(0.75)
    });
    if !compact {
        inner = inner.child(brand);
    }
    col().w_full().h(panel_h).center().child(inner.child(card))
}

fn form_body(children: Vec<El>, tk: &Tk) -> El {
    let mut c = col().w_full().gap(tk.r(1.0));
    for ch in children {
        c = c.child(ch);
    }
    c
}

fn actions(app: &App, tk: &Tk) -> El {
    let ui = &app.onboarding;
    let form = &ui.form;
    let can = form.step_complete(ui.step) && !ui.submitting;
    let later =
        ui.step == 2 && !form.keeps_assistant() && !form.ai_off && form.ai_choice().is_none();
    let label = t(match ui.step {
        3 if ui.submitting => "chrome:lock.unlocking",
        3 if form.folder == Folder::Locked => "chrome:lock.unlock",
        _ if ui.submitting => "onboarding:review.creatingBooks",
        4 => "onboarding:review.createLocalBooks",
        _ if ui.editing_review && form.review_complete() => "onboarding:frame.return",
        _ if later => "onboarding:frame.later",
        _ => "common:actions.continue",
    });
    let note = match ui.step {
        0 if !form.identity_complete() => t("onboarding:frame.name"),
        0 if !can => t("onboarding:frame.days"),
        0 => t("onboarding:frame.books"),
        1 | 4 if ui.node.setup && ui.node.unknown && can => t("onboarding:node.checkLater"),
        1 | 4 if ui.node.setup && ui.node.unknown => t("onboarding:node.checkStatus"),
        1 if ui.node.setup && ui.node.status["stage"] == "checking_tor" => {
            t("onboarding:node.checkTor")
        }
        1 if ui.node.setup && can && super::node::running(&ui.node) => {
            t("onboarding:node.continue")
        }
        1 if ui.node.setup && can => t("onboarding:node.finishPending"),
        1 if ui.node.setup => t("onboarding:frame.start"),
        1 if form.backend_mode.is_none() => t("onboarding:frame.choose"),
        1 if !can && !form.proxy_complete() => t("onboarding:connections.proxyHint"),
        1 if !can && !form.ca_complete() => t("onboarding:connections.caHint"),
        1 if !can && form.backend_name.text.trim().is_empty() => t("onboarding:frame.serverName"),
        1 if !can && form.effective_backend_url().trim().is_empty() => {
            t(if form.backend_kind == BackendKind::Electrum {
                "onboarding:frame.hostPort"
            } else {
                "onboarding:frame.address"
            })
        }
        1 if !can => t("onboarding:frame.endpoint"),
        1 if form.backend_mode == Some(BackendMode::Skip) && !form.keeps_assistant() => {
            t("onboarding:ai.offlineNote")
        }
        1 if form.folder.has_books() && form.backend_mode != Some(BackendMode::Custom) => {
            String::new()
        }
        1 => t("onboarding:frame.setupConnects"),
        2 if !can => t("onboarding:frame.provider"),
        2 if later => t("onboarding:frame.optional"),
        3 if form.folder.keeps_storage() => String::new(),
        3 if !can && form.db_mode == DbMode::Sqlcipher => {
            m::passphrase_issue(&form.passphrase.text, &form.confirm.text)
                .map(|p| p.hint())
                .unwrap_or_else(|| t("onboarding:frame.recovery"))
        }
        3 if !can => t("onboarding:security.plaintextAckDescription"),
        4 if ui.node.setup && !super::node::running(&ui.node) => t("onboarding:node.finishPending"),
        4 => t("onboarding:frame.review"),
        _ => String::new(),
    };
    let back = t(if ui.step == 0 && super::node::in_progress(ui) {
        "onboarding:steps.sync"
    } else if ui.step == 1 && ui.node.setup && !super::node::in_progress(ui) {
        "onboarding:node.back"
    } else {
        "common:actions.back"
    });
    f::step_actions(
        tk,
        ui.submitting,
        can,
        &label,
        &note,
        &back,
        super::node::footer(ui, tk),
    )
}

fn touched(app: &App, key: &'static str) -> bool {
    app.onboarding.touched.contains(key)
}

/// "Your books".
fn essentials(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let form = &app.onboarding.form;
    let austrian = form.tax_country == "at";
    let mut ws = Text::new(
        "workspace",
        t("onboarding:essentials.booksName"),
        &form.workspace,
        t(if form.folder.has_books() {
            "onboarding:essentials.booksNamePlaceholderExisting"
        } else {
            "onboarding:essentials.booksNamePlaceholder"
        }),
        |a| &mut a.onboarding.form.workspace,
    );
    ws.description = Some(tr(
        "onboarding:essentials.booksNameDescription",
        &[("profile", &form.profile)],
    ));
    if form.name_taken() {
        ws.hint = Some(t("onboarding:essentials.booksNameTaken"));
        ws.touched = true;
    } else if form.workspace.text.trim().is_empty() {
        // Shown once the field was left (Sparrow's "Wallet name is required").
        ws.hint = Some(t("onboarding:essentials.booksNameRequired"));
        ws.touched = touched(app, "workspace");
    }
    let countries: Vec<f::Opt> = crate::reports::books::model::COUNTRIES
        .iter()
        .map(|c| f::Opt {
            value: c.code.into(),
            label: m::region_label(c.code),
            badge: c.preview.then(|| t("common:taxCountry.previewBadge")),
        })
        .collect();
    let country = f::select(
        app,
        tk,
        layer,
        "onb-tax-country",
        &t("onboarding:essentials.taxJurisdiction"),
        &form.tax_country,
        countries,
        None,
        |a: &mut App, v: &str| {
            let f = &mut a.onboarding.form;
            if v == f.tax_country {
                return;
            }
            f.tax_country = v.to_owned();
            if let Some(fiat) = m::required_fiat(v) {
                f.fiat = fiat.to_owned();
                f.gains = m::default_gains(v);
            } else if !m::gains_for(v).contains(&f.gains) {
                f.gains = m::default_gains(v);
            }
        },
    );
    let mut tax = col()
        .w_full()
        .gap(tk.r(1.0))
        .padding(tk.r(1.0))
        .child(country);
    if crate::reports::books::model::is_preview(&form.tax_country) {
        let badge = t("common:taxCountry.previewBadge");
        let n = badge.len() + 2;
        tax = tax.child(
            row()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .radius(tk.r(0.375))
                .border(1.0, ink(tk).line)
                .role("note")
                .child(
                    rune::rich(
                        format!("{badge}: {}", t("common:taxCountry.previewNotice")),
                        vec![rune::Span::new(0, n).weight(500.0)],
                    )
                    .font(tk.txs(400.0).lh(tk.r(1.25)))
                    .color(ink(tk).ink)
                    .wrap()
                    // A row doesn't narrow wrapped text by itself: without this the notice
                    // stayed one line and ran out of its box.
                    .grow(1.0)
                    .shrink(),
                ),
        );
    }
    let mut fiats: Vec<f::Opt> = m::FIAT_CURRENCIES.iter().map(|c| opt(*c, *c)).collect();
    if !m::FIAT_CURRENCIES.contains(&form.fiat.as_str()) {
        fiats.push(opt(form.fiat.clone(), form.fiat.clone()));
    }
    let sample = tr(
        "onboarding:essentials.fiatSample",
        &[("sample", &crate::format::fiat(1234.56, &form.fiat))],
    );
    let fiat = f::select(
        app,
        tk,
        layer,
        "onb-fiat",
        &t("onboarding:essentials.fiatCurrency"),
        &form.fiat,
        fiats,
        Some(sample),
        |a: &mut App, v: &str| a.onboarding.form.fiat = v.to_owned(),
    );
    let methods: Vec<f::Opt> = m::gains_for(&form.tax_country)
        .into_iter()
        .map(|g| opt(g.clone(), m::method_label(&g)))
        .collect();
    let method_label = t(if austrian {
        "onboarding:essentials.accountingMethod"
    } else {
        "onboarding:essentials.lotSelection"
    });
    let method = f::select(
        app,
        tk,
        layer,
        "onb-method",
        &method_label,
        &form.gains,
        methods,
        None,
        |a: &mut App, v: &str| a.onboarding.form.gains = v.to_owned(),
    );
    let (w, _) = win(app);
    let pair = if w >= SM {
        row()
            .w_full()
            .gap(tk.r(1.0))
            .items_start()
            .child(col().w(0.0).grow(1.0).min_w(0.0).child(fiat))
            .child(col().w(0.0).grow(1.0).min_w(0.0).child(method))
    } else {
        col().w_full().gap(tk.r(1.0)).child(fiat).child(method)
    };
    tax = tax.child(pair);
    if m::uses_long_term_days(&form.tax_country) {
        let mut days = Text::new(
            "taxLongTermDays",
            t("onboarding:essentials.longTermDays"),
            &form.long_term_days,
            t("onboarding:essentials.longTermDaysPlaceholder"),
            |a| &mut a.onboarding.form.long_term_days,
        );
        days.hint = m::long_term_days_hint(&form.long_term_days.text).map(str::to_owned);
        days.touched = touched(app, "taxLongTermDays");
        tax = tax.child(days.build(tk));
    }
    let content = form_body(
        vec![
            ws.build(tk),
            f::section(tk, &t("onboarding:essentials.taxHeading"), vec![tax]),
        ],
        tk,
    );
    f::step_page(tk, &t("onboarding:essentials.title"), None, content)
}

/// "Sync": the server choice and update checks.
fn sync_step(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let form = &app.onboarding.form;
    let offline = form.backend_mode == Some(BackendMode::Skip);
    let connection = connections(app, tk, layer);
    if app.onboarding.node.setup || form.backend_mode == Some(BackendMode::Custom) {
        let node = &app.onboarding.node;
        let title = if node.setup
            && (node.status["installed"] == true
                || super::node::active(node.status["stage"].as_str().unwrap_or("")))
        {
            "onboarding:node.local"
        } else if node.setup {
            "onboarding:node.title"
        } else {
            "onboarding:connections.custom.title"
        };
        return f::step_page(tk, &t(title), None, connection);
    }
    let updates = form.update_checks && !offline;
    let i = ink(tk);
    let sw = crate::settings::controls::switch(
        tk,
        "allow-update-checks",
        updates,
        &t("onboarding:sync.updateChecks"),
        !offline,
        |a: &mut App, on: bool| a.onboarding.form.update_checks = on,
    );
    let desc = text(t("onboarding:sync.updateChecksDescription"))
        .font(tk.txs(400.0).lh(tk.r(1.125)))
        .color(i.ink3)
        .wrap();
    let row_el = f::srow(
        tk,
        f::row_title(tk, &t("onboarding:sync.updateChecks")),
        Some(desc),
        None,
        Some(sw),
        offline,
    );
    let mut parts = vec![];
    if form.folder.has_books() {
        parts.push(f::note(
            tk,
            &I::FOLDER_OPEN,
            &t("onboarding:sync.existingFolder"),
        ));
    }
    parts.extend([connection, f::group(tk, vec![row_el])]);
    let content = form_body(parts, tk);
    f::step_page(tk, &t("onboarding:sync.title"), None, content)
}

/// Built-in servers as host lines (`serverList`).
fn server_list(rows: &[&BackendRow]) -> Vec<(String, Option<String>)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for b in rows {
        let host = m::endpoint_host(&b.url);
        if host.is_empty() || !seen.insert(host.clone()) {
            continue;
        }
        out.push((host, Some(m::kind_label(&b.kind).to_owned())));
    }
    out
}

/// The Bitcoin server to sync from: Bitcoin Austria's pair, or one of the public servers setup
/// offers in its place (`settings::backend::setup_servers`).
fn public_servers(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    pair: &[&BackendRow],
    chosen: Option<&'static str>,
) -> El {
    // Each server by its URL; the pair by both of its URLs once the daemon listed them.
    let pair_urls: Vec<&str> = pair.iter().map(|b| b.url.as_str()).collect();
    let mut options = vec![opt(
        "",
        if pair_urls.is_empty() {
            t("onboarding:connections.default.pairOption")
        } else {
            pair_urls.join(" + ")
        },
    )];
    for p in crate::settings::backend::setup_servers() {
        options.push(opt(p.id, p.url));
    }
    f::select(
        app,
        tk,
        layer,
        "onb-public-server",
        &t("onboarding:connections.default.serverLabel"),
        chosen.unwrap_or(""),
        options,
        None,
        |a: &mut App, v: &str| {
            a.onboarding.form.public_server =
                crate::settings::backend::setup_server(v).map(|p| p.id);
        },
    )
}

/// `ConnectionsFields`.
fn connections(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.onboarding;
    let form = &ui.form;
    if ui.node.setup {
        return super::node::panel(app, tk, false, false);
    }
    let defaults: Vec<BackendRow> = ui.defaults.clone().unwrap_or_default();
    let liquid: Vec<&BackendRow> = defaults.iter().filter(|b| b.liquid_opt_in).collect();
    let built_in = form.built_in_rows(&defaults);
    let shown: Vec<&BackendRow> = built_in.iter().collect();
    let custom = form.backend_mode == Some(BackendMode::Custom);
    let electrum = custom && form.backend_kind == BackendKind::Electrum;
    let endpoint = form.custom_endpoint();
    let onion = custom && m::is_onion(&endpoint);
    let hint = m::endpoint_hint(form.backend_kind, &endpoint);
    let advanced = ui.advanced_connection
        || form.use_proxy
        || onion
        || (electrum && (!form.use_ssl || form.custom_ca));

    // Built-in servers: Bitcoin Austria's pair or one public server in its place, then the
    // optional Liquid servers.
    // A folder that already holds books keeps its servers: there is nothing to pick.
    let active = form.backend_mode == Some(BackendMode::Default);
    let kept = form.folder.has_books();
    let mut default_children = Vec::new();
    if !kept {
        default_children.push(public_servers(
            app,
            tk,
            layer,
            &defaults
                .iter()
                .filter(|b| !b.liquid_opt_in)
                .collect::<Vec<_>>(),
            form.public_server,
        ));
    }
    if !liquid.is_empty() && !kept {
        let d = f::check_desc(tk, &t("onboarding:connections.default.liquidDescription"));
        default_children.push(f::check_row(
            tk,
            "include-liquid-backends",
            form.include_liquid,
            &t("onboarding:connections.default.liquidLabel"),
            d,
            |a| a.onboarding.form.include_liquid = !a.onboarding.form.include_liquid,
        ));
    }
    let default_card = f::choice(
        tk,
        Choice {
            key: "onb-sync-default",
            active,
            glyph: Some(&I::EARTH),
            title: t(if kept {
                "onboarding:stepper.summary.keptBackends"
            } else {
                "onboarding:connections.default.title"
            }),
            description: t(if kept {
                "onboarding:review.sync.valueKept"
            } else {
                "onboarding:connections.default.tradeoff"
            }),
            detail: None,
            network: (!kept).then(|| m::Network {
                reach: Reach::Internet,
                label: f::reach_label(Reach::Internet, "sync"),
                // Open, the card lists its servers itself.
                hosts: if active { vec![] } else { server_list(&shown) },
                pending: (!active).then(|| t("onboarding:network.loadingServers")),
            }),
            warning: false,
            on_press: |a| {
                let f = &mut a.onboarding.form;
                f.backend_mode = Some(BackendMode::Default);
                f.core_ref = None;
                f.backend_kind = BackendKind::Electrum;
                m::set_text(&mut f.backend_name, m::DEFAULT_BACKEND_NAME);
                m::set_text(&mut f.backend_url, m::DEFAULT_BACKEND_URL);
                m::set_text(&mut f.backend_host, m::DEFAULT_ELECTRUM_HOST);
                m::set_text(&mut f.backend_port, m::DEFAULT_ELECTRUM_SSL_PORT);
                f.use_ssl = true;
                super::reset_test(a);
            },
        },
        default_children,
    );

    // Your own server.
    let mut cc: Vec<El> = vec![];
    let mut test_row = None;
    if custom {
        cc.push(super::node::detect(app, tk));
        let protocol = t("onboarding:connections.protocolLabel");
        if win(app).0 >= tk.r(40.) {
            let options = BackendKind::ALL
                .into_iter()
                .map(|kind| {
                    let option = crate::ui::segment(
                        tk,
                        &format!("onb-protocol-{}", kind.id()),
                        kind.label().into(),
                        form.backend_kind == kind,
                    );
                    let option = if form.backend_kind == kind {
                        option
                            .fill(tk.fg.alpha(if tk.dark { 0.17 } else { 0.12 }))
                            .border(1., tk.fg.alpha(0.35))
                            .gap(tk.r(0.3))
                            .child(ic(&I::CHECK, tk.r(0.8), tk.fg))
                    } else {
                        option
                    };
                    option
                        .grow(1.)
                        .on_press(move |a: &mut App| super::choose_protocol(a, kind))
                })
                .collect();
            cc.push(
                col()
                    .w_full()
                    .gap(tk.r(0.5))
                    .child(f::label(tk, &protocol))
                    .child(
                        crate::ui::segmented(tk, options)
                            .key("onb-backend-kind")
                            .label(protocol)
                            .w_full(),
                    ),
            );
        } else {
            let kinds = BackendKind::ALL
                .iter()
                .map(|k| opt(k.id(), k.label()))
                .collect();
            cc.push(f::select(
                app,
                tk,
                layer,
                "onb-backend-kind",
                &protocol,
                form.backend_kind.id(),
                kinds,
                None,
                |a: &mut App, v: &str| {
                    if let Some(k) = BackendKind::from_id(v) {
                        super::choose_protocol(a, k);
                    }
                },
            ));
        }
        let expand = || {
            let locked = form.use_proxy || onion || (electrum && (!form.use_ssl || form.custom_ca));
            let label = t(if electrum {
                "onboarding:connections.advanced"
            } else {
                "onboarding:connections.proxyOptions"
            });
            if locked {
                return f::label(tk, &label);
            }
            row().child(
                button(
                    tk,
                    "onb-advanced",
                    Variant::Ghost,
                    Size::Sm,
                    Some(if advanced {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    }),
                    &label,
                    true,
                )
                .expanded(advanced)
                .on_press(|a: &mut App| a.onboarding.advanced_connection ^= true),
            )
        };
        cc.push(
            Text::new(
                "backendName",
                t("onboarding:connections.displayName"),
                &form.backend_name,
                t("onboarding:connections.displayNamePlaceholder"),
                |a| &mut a.onboarding.form.backend_name,
            )
            .build(tk),
        );
        if electrum {
            let mut host = Text::new(
                "backendHost",
                t("onboarding:connections.host"),
                &form.backend_host,
                t("onboarding:connections.hostPlaceholder"),
                |a| &mut a.onboarding.form.backend_host,
            );
            host.hint = hint.map(t);
            host.touched = touched(app, "backendHost");
            host.on_change = Some(super::reset_test);
            let port_ph = if form.use_ssl {
                m::DEFAULT_ELECTRUM_SSL_PORT
            } else {
                m::DEFAULT_ELECTRUM_TCP_PORT
            };
            let mut port = Text::new(
                "backendPort",
                t("onboarding:connections.port"),
                &form.backend_port,
                port_ph.into(),
                |a| &mut a.onboarding.form.backend_port,
            );
            // The port is prefilled, so its hint waits for a host (it would point at the wrong field).
            port.hint = if form.backend_host.text.trim().is_empty() {
                None
            } else {
                hint.map(t)
            };
            port.touched = touched(app, "backendPort");
            port.on_change = Some(super::reset_test);
            cc.push(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .items_start()
                    .child(col().grow(1.0).min_w(0.0).child(host.build(tk)))
                    .child(col().w(130.0).child(port.build(tk)))
                    .key("onb-electrum-host"),
            );
            cc.push(expand().key("onb-advanced-row"));
            if advanced {
                cc.push(
                    f::check_row(
                        tk,
                        "backend-use-ssl",
                        form.use_ssl,
                        &t("onboarding:connections.useSsl"),
                        f::check_desc(tk, &t("onboarding:connections.useSslDescription")),
                        |a| {
                            let f = &mut a.onboarding.form;
                            let ssl = !f.use_ssl;
                            f.use_ssl = ssl;
                            if !ssl {
                                f.custom_ca = false;
                                m::set_text(&mut f.certificate, "");
                            }
                            if f.backend_port.text == m::DEFAULT_ELECTRUM_SSL_PORT
                                || f.backend_port.text == m::DEFAULT_ELECTRUM_TCP_PORT
                            {
                                m::set_text(
                                    &mut f.backend_port,
                                    if ssl {
                                        m::DEFAULT_ELECTRUM_SSL_PORT
                                    } else {
                                        m::DEFAULT_ELECTRUM_TCP_PORT
                                    },
                                );
                            }
                            super::reset_test(a);
                        },
                    )
                    .key("onb-ssl-row"),
                );
                if form.use_ssl {
                    cc.push(
                        f::check_row(
                            tk,
                            "backend-ca",
                            form.custom_ca,
                            &t("onboarding:connections.certificate"),
                            f::check_desc(tk, &t("onboarding:connections.certificateSystemStore")),
                            |a| {
                                a.onboarding.form.custom_ca ^= true;
                                if !a.onboarding.form.custom_ca {
                                    m::set_text(&mut a.onboarding.form.certificate, "");
                                }
                                super::reset_test(a);
                            },
                        )
                        .key("onb-ca-row"),
                    );
                    if form.custom_ca {
                        let mut cert = Text::new(
                            "backendCertificate",
                            t("onboarding:connections.caPath"),
                            &form.certificate,
                            t("onboarding:connections.certificatePlaceholder"),
                            |a| &mut a.onboarding.form.certificate,
                        );
                        cert.on_change = Some(super::reset_test);
                        cc.push(cert.build(tk).key("onb-form-cert"));
                    }
                }
            }
            // Testing always uses the same TLS and proxy settings as completion.
            let testing = ui.test == Test::Testing;
            let glyph = match ui.test {
                Test::Ok => &I::CIRCLE_CHECK,
                Test::Fail => &I::CIRCLE_X,
                _ => &I::CIRCLE_HELP,
            };
            let label = t(if testing {
                "onboarding:connections.testing"
            } else {
                "onboarding:connections.testConnection"
            });
            let enabled = hint.is_none() && form.proxy_complete() && form.ca_complete() && !testing;
            let mut b = button(
                tk,
                "onb-test",
                Variant::Outline,
                Size::Sm,
                Some(glyph),
                &label,
                enabled,
            );
            if enabled {
                b = b.on_press(super::run_electrum_test);
            }
            let mut test = col().w_full().gap(tk.r(0.75)).child(
                row()
                    .flex_wrap()
                    .gaps(tk.r(0.75), tk.r(0.75))
                    .center_y()
                    .child(b)
                    .child(
                        text(t("onboarding:connections.testHint"))
                            .font(tk.txs(400.0))
                            .color(ink(tk).ink2),
                    ),
            );
            if ui.test != Test::Idle || !ui.test_log.is_empty() {
                test = test.child(
                    col()
                        .key("onb-test-log")
                        .w_full()
                        .min_h(tk.r(7.0))
                        .padding(tk.r(0.75))
                        .radius(tk.r(0.5))
                        .border(1.0, tk.border)
                        .fill(ink(tk).paper2)
                        .role("textbox")
                        .label(t("onboarding:connections.testLogLabel"))
                        .a11y_value(ui.test_log.clone())
                        .child(
                            text(ui.test_log.clone())
                                .font(tk.txs(400.0).mono().lh(tk.r(1.25)))
                                .color(ink(tk).ink)
                                .wrap(),
                        ),
                );
            }
            test_row = Some(test);
        } else {
            let mut url = Text::new(
                "backendUrl",
                t("onboarding:connections.endpointUrl"),
                &form.backend_url,
                if form.backend_kind == BackendKind::BitcoinRpc {
                    t("onboarding:connections.rpcExample")
                } else {
                    t("onboarding:connections.endpointUrlPlaceholder")
                },
                |a| &mut a.onboarding.form.backend_url,
            );
            url.hint = hint.map(t);
            url.touched = touched(app, "backendUrl");
            if form.detected_ref().is_none() {
                url.description = Some(t(if form.backend_kind == BackendKind::BitcoinRpc {
                    "onboarding:connections.rpcHint"
                } else {
                    "onboarding:connections.httpHint"
                }));
            }
            url.on_change = Some(super::reset_test);
            cc.push(url.build(tk).key("onb-form-url"));
            cc.push(expand().key("onb-advanced-row"));
        }
        if onion {
            let h = |s: &str| rune::color::hex(s).expect("hex");
            let (bd, bg, fg) = if tk.dark {
                (
                    h("#3b82f6").alpha(0.3),
                    h("#3b82f6").alpha(0.1),
                    h("#dbeafe"),
                )
            } else {
                (h("#bfdbfe"), h("#eff6ff"), h("#172554"))
            };
            cc.push(
                col()
                    .w_full()
                    .padding(tk.r(0.75))
                    .radius(tk.r(0.5))
                    .border(1.0, bd)
                    .fill(bg)
                    .child(
                        text(t("onboarding:connections.onionDetectedTitle"))
                            .font(tk.txs(500.0).lh(tk.r(1.25)))
                            .color(fg),
                    )
                    .child(
                        text(t("onboarding:connections.onionDetectedBody"))
                            .font(tk.txs(400.0).lh(tk.r(1.25)))
                            .color(fg)
                            .wrap()
                            .mt(tk.r(0.25)),
                    ),
            );
        }
        if advanced && !onion {
            cc.push(
                f::check_row(
                    tk,
                    "backend-use-proxy",
                    form.use_proxy,
                    &t("onboarding:connections.useProxy"),
                    f::check_desc(tk, &t("onboarding:connections.useProxyDescription")),
                    |a| {
                        a.onboarding.form.use_proxy = !a.onboarding.form.use_proxy;
                        super::reset_test(a);
                    },
                )
                .key("onb-proxy-row"),
            );
        }
        if form.use_proxy {
            let mut ph = Text::new(
                "backendProxyHost",
                t("onboarding:connections.proxyHost"),
                &form.proxy_host,
                t("onboarding:connections.proxyHostPlaceholder"),
                |a| &mut a.onboarding.form.proxy_host,
            );
            ph.on_change = Some(super::reset_test);
            let mut pp = Text::new(
                "backendProxyPort",
                t("onboarding:connections.port"),
                &form.proxy_port,
                t("onboarding:connections.proxyPortPlaceholder"),
                |a| &mut a.onboarding.form.proxy_port,
            );
            pp.on_change = Some(super::reset_test);
            cc.push(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .items_start()
                    .child(col().grow(1.0).min_w(0.0).child(ph.build(tk)))
                    .child(col().w(130.0).child(pp.build(tk)))
                    .key("onb-proxy-host"),
            );
        }
        if let Some(test) = test_row {
            cc.push(test.key("onb-form-test"));
        }
        if form.detected_ref().is_none() && !electrum {
            cc.push(
                f::note(
                    tk,
                    &I::KEY_ROUND,
                    &t(if form.backend_kind == BackendKind::BitcoinRpc {
                        "onboarding:connections.rpcCredentials"
                    } else {
                        "onboarding:connections.credentialsWarning"
                    }),
                )
                .key("onb-credential-note"),
            );
        }
    }
    if custom {
        if hint.is_none() {
            let reach = m::endpoint_reach(&endpoint);
            cc.push(
                f::network_status(tk, reach, &f::reach_label(reach, "sync")).key("onb-form-reach"),
            );
        }
        return col()
            .w_full()
            .gap(tk.r(0.75))
            .child(super::node::other_connections(tk, true))
            .child(
                col()
                    .w_full()
                    .gap(tk.r(0.875))
                    .padding(tk.r(1.))
                    .radius(tk.r(0.75))
                    .fill(tk.card)
                    .border(1., tk.border)
                    .children(cc),
            );
    }
    let custom_card = f::choice(
        tk,
        Choice {
            key: "onb-sync-custom",
            active: custom,
            glyph: Some(&I::SERVER_COG),
            title: t("onboarding:connections.custom.title"),
            description: t("onboarding:connections.custom.description"),
            detail: None,
            network: None,
            warning: false,
            on_press: super::choose_existing,
        },
        vec![],
    );
    let local_card = f::choice(
        tk,
        Choice {
            key: "onb-sync-local",
            active: false,
            glyph: Some(&I::DATABASE),
            title: t("onboarding:node.title"),
            description: t("onboarding:node.description"),
            detail: None,
            network: None,
            warning: false,
            on_press: super::node::open,
        },
        vec![],
    );
    // On a folder that already holds books, offline only turns update checks off: the
    // folder's servers and AI providers stay.
    let (skip_title, skip_description) = if form.folder.has_books() {
        (
            "onboarding:connections.skip.titleExisting",
            "onboarding:connections.skip.descriptionExisting",
        )
    } else {
        (
            "onboarding:connections.skip.title",
            "onboarding:connections.skip.description",
        )
    };
    let skip_card = f::choice(
        tk,
        Choice {
            key: "onb-sync-skip",
            active: form.backend_mode == Some(BackendMode::Skip),
            glyph: Some(&I::WIFI_OFF),
            title: t(skip_title),
            description: t(skip_description),
            detail: None,
            network: None,
            warning: false,
            on_press: |a| {
                // Offline keeps the AI and update answers, so going back online restores them.
                a.onboarding.form.backend_mode = Some(BackendMode::Skip);
                super::reset_test(a);
            },
        },
        vec![],
    );
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(custom_card)
        .child(local_card)
        .child(default_card)
        .child(skip_card)
}

/// "AI": the shared assistant setup (`crate::assistant::setup`) with a fourth choice, No AI. It
/// contacts nothing; the choice is saved when setup finishes.
fn ai_step(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let form = &app.onboarding.form;
    let content = if form.keeps_assistant() {
        f::note(tk, &I::FOLDER_OPEN, &t("onboarding:ai.existingFolder"))
    } else {
        crate::assistant::setup::view(app, tk, crate::assistant::setup::Host::Onboarding, layer)
    };
    f::step_page(tk, &t("onboarding:aiStep.title"), None, content)
}

/// "Security".
fn security_step(app: &App, tk: &Tk) -> El {
    let ui = &app.onboarding;
    let form = &ui.form;
    if form.folder.keeps_storage() {
        return kept_storage_step(app, tk);
    }
    let encrypted = form.db_mode == DbMode::Sqlcipher;
    let issue = if encrypted {
        m::passphrase_issue(&form.passphrase.text, &form.confirm.text)
    } else {
        None
    };
    // Only the not-yet-strong ratings speak.
    let strength_note = match if encrypted {
        m::passphrase_strength(&form.passphrase.text)
    } else {
        None
    } {
        Some(Strength::Weak) => Some(t("onboarding:security.strength.weak")),
        Some(Strength::Fair) => Some(t("onboarding:security.strength.fair")),
        _ => None,
    };
    let mut enc_children = vec![];
    if encrypted {
        if ui.can_migrate_credentials {
            enc_children.push(f::check_row(
                tk,
                "migrate-credentials",
                form.migrate_credentials,
                &t("onboarding:security.migrateCredentials"),
                f::check_desc(tk, &t("onboarding:security.migrateCredentialsDescription")),
                |a| a.onboarding.form.migrate_credentials = !a.onboarding.form.migrate_credentials,
            ));
        }
        let mut p = Text::new(
            "database-passphrase",
            t("onboarding:security.passphrase"),
            &form.passphrase,
            t("onboarding:security.passphrasePlaceholder"),
            |a| &mut a.onboarding.form.passphrase,
        );
        p.secure = true;
        p.revealed = ui.reveal.contains("database-passphrase");
        p.hint = issue
            .filter(|v| matches!(v, m::PassIssue::Required | m::PassIssue::TooShort))
            .map(|v| v.hint());
        p.touched = touched(app, "database-passphrase");
        if p.hint.is_none() {
            p.description = strength_note;
        }
        enc_children.push(p.build(tk));
        let mut c = Text::new(
            "database-passphrase-confirm",
            t("onboarding:security.confirmPassphrase"),
            &form.confirm,
            t("onboarding:security.confirmPassphrasePlaceholder"),
            |a| &mut a.onboarding.form.confirm,
        );
        c.secure = true;
        c.revealed = ui.reveal.contains("database-passphrase-confirm");
        c.hint = issue
            .filter(|v| matches!(v, m::PassIssue::ConfirmRequired | m::PassIssue::Mismatch))
            .map(|i| i.hint());
        c.touched = touched(app, "database-passphrase-confirm");
        enc_children.push(c.build(tk));
        enc_children.push(f::check_row(
            tk,
            "recovery-ack",
            form.recovery_ack,
            &t("onboarding:security.recoveryAck"),
            f::check_desc(tk, &t("onboarding:security.recoveryAckDescription")),
            |a| a.onboarding.form.recovery_ack = !a.onboarding.form.recovery_ack,
        ));
        // Touch ID is offered only where the Keychain bridge exists.
        if crate::settings::security::touch_id_supported() {
            enc_children.push(f::check_row(
                tk,
                "enable-touch-id",
                form.enable_touch_id,
                &t("onboarding:security.touchId"),
                f::check_desc(tk, &t("onboarding:security.touchIdDescription")),
                |a| a.onboarding.form.enable_touch_id = !a.onboarding.form.enable_touch_id,
            ));
        }
    }
    let enc_card = f::choice(
        tk,
        Choice {
            key: "onb-db-encrypted",
            active: encrypted,
            glyph: Some(&I::LOCK_KEYHOLE),
            title: t("onboarding:security.encrypt.title"),
            description: t("onboarding:security.encrypt.description"),
            detail: None,
            network: None,
            warning: false,
            on_press: |a| a.onboarding.form.db_mode = DbMode::Sqlcipher,
        },
        enc_children,
    );
    let plain_children = if form.db_mode == DbMode::Plaintext {
        vec![f::check_row(
            tk,
            "plaintext-ack",
            form.plaintext_ack,
            &t("onboarding:security.plaintextAck"),
            f::check_desc(tk, &t("onboarding:security.plaintextAckDescription")),
            |a| a.onboarding.form.plaintext_ack = !a.onboarding.form.plaintext_ack,
        )]
    } else {
        vec![]
    };
    let plain_card = f::choice(
        tk,
        Choice {
            key: "onb-db-plaintext",
            active: form.db_mode == DbMode::Plaintext,
            glyph: Some(&I::SHIELD_OFF),
            title: t("onboarding:security.plaintext.title"),
            description: t("onboarding:security.plaintext.description"),
            detail: None,
            network: None,
            warning: true,
            on_press: |a| a.onboarding.form.db_mode = DbMode::Plaintext,
        },
        plain_children,
    );
    let parts = vec![
        col()
            .w_full()
            .gap(tk.r(0.75))
            .child(enc_card)
            .child(plain_card),
    ];
    f::step_page(
        tk,
        &t("onboarding:security.title"),
        Some(t("onboarding:security.lead")),
        form_body(parts, tk),
    )
}

/// The security step for a data folder that keeps its own storage: encryption belongs to the
/// folder, so setup says what the new books get, and asks a locked folder for its passphrase.
fn kept_storage_step(app: &App, tk: &Tk) -> El {
    let ui = &app.onboarding;
    let form = &ui.form;
    let (glyph, key) = match form.folder {
        Folder::Locked => (&I::LOCK_KEYHOLE, "locked"),
        Folder::Known {
            encrypted: true, ..
        } => (&I::LOCK_KEYHOLE, "encrypted"),
        _ => (&I::DATABASE, "plaintext"),
    };
    let mut parts = vec![f::note(
        tk,
        glyph,
        &t(&format!("onboarding:security.existing.{key}")),
    )];
    if form.folder == Folder::Locked {
        let mut p = Text::new(
            "database-passphrase",
            t("onboarding:security.passphrase"),
            &form.passphrase,
            String::new(),
            |a| &mut a.onboarding.form.passphrase,
        );
        p.secure = true;
        p.revealed = ui.reveal.contains("database-passphrase");
        parts.push(p.build(tk));
    }

    f::step_page(
        tk,
        &t("onboarding:security.title"),
        None,
        form_body(parts, tk),
    )
}

// ---- Review ------------------------------------------------------------------------------------

struct ReviewRow {
    area: &'static str,
    network_group: bool,
    value: String,
    note: Option<String>,
    step: Option<usize>,
    details: Vec<(String, String)>,
    network: Option<m::Network>,
}

fn quiet_network(reach: Reach, when: &str) -> m::Network {
    m::Network {
        reach,
        label: f::reach_label(reach, when),
        hosts: vec![],
        pending: None,
    }
}

fn review_rows(app: &App) -> Vec<ReviewRow> {
    let form = &app.onboarding.form;
    let defaults = app.onboarding.defaults.clone().unwrap_or_default();
    let offline = form.backend_mode == Some(BackendMode::Skip);
    let updates = !offline && form.update_checks;
    let tax_note = if form.tax_country == "at" {
        (!(form.fiat == "EUR" && form.gains == m::default_gains("at")))
            .then(|| t("onboarding:review.tax.noteAtCustom"))
    } else if crate::reports::books::model::is_preview(&form.tax_country) {
        Some(t("common:taxCountry.previewNotice"))
    } else if m::uses_long_term_days(&form.tax_country) {
        Some(tr(
            "onboarding:review.tax.noteGeneric",
            &[("days", m::or(&form.long_term_days.text, "365"))],
        ))
    } else {
        None
    };
    let custom_endpoint = form.custom_endpoint();
    let fallback = |s: &str, key: &str| {
        if s.trim().is_empty() {
            t(key)
        } else {
            s.trim().to_owned()
        }
    };
    let managed = super::node::selected(form);
    let kept_servers = form.folder.has_books() && form.backend_mode != Some(BackendMode::Custom);
    let sync_value = match form.backend_mode {
        _ if kept_servers => t("onboarding:review.sync.valueKept"),
        _ if managed => t(if app.onboarding.node.pruned {
            "onboarding:node.pruned"
        } else {
            "onboarding:node.archive"
        }),
        Some(BackendMode::Skip) => t("onboarding:review.sync.valueManual"),
        Some(BackendMode::Default) => t("onboarding:review.sync.valueDefault"),
        _ => {
            let kind = form.backend_kind.label();
            let detail = if custom_endpoint.is_empty() {
                kind.to_owned()
            } else {
                format!("{kind}, {custom_endpoint}")
            };
            tr(
                "onboarding:review.sync.valueCustom",
                &[
                    (
                        "name",
                        &fallback(
                            &form.backend_name.text,
                            "onboarding:review.sync.customFallbackName",
                        ),
                    ),
                    ("detail", &detail),
                ],
            )
        }
    };
    let sync_note = match form.backend_mode {
        _ if managed && form.folder.has_books() => Some(format!(
            "{} {}",
            t("onboarding:node.reviewScope"),
            t("onboarding:node.keptDefault")
        )),
        _ if managed => Some(t("onboarding:node.reviewScope")),
        Some(BackendMode::Custom) if form.detected_ref().is_some() => {
            Some(t("onboarding:node.detected"))
        }
        _ if kept_servers => None,
        Some(BackendMode::Custom) if form.folder.has_books() => Some(if form.use_proxy {
            format!(
                "{} {}",
                t("onboarding:review.sync.noteAdded"),
                t("onboarding:review.sync.noteCustomProxy")
            )
        } else {
            t("onboarding:review.sync.noteAdded")
        }),
        Some(BackendMode::Default) => Some(t(if defaults.is_empty() {
            "onboarding:review.sync.noteDefaultLoading"
        } else {
            "onboarding:connections.default.tradeoff"
        })),
        Some(BackendMode::Custom) if form.use_proxy => {
            Some(t("onboarding:review.sync.noteCustomProxy"))
        }
        _ => None,
    };
    let sync_note = if form.backend_mode == Some(BackendMode::Custom)
        && form.backend_kind == BackendKind::BitcoinRpc
        && form.detected_ref().is_none()
    {
        let next = t("onboarding:connections.rpcCredentials");
        Some(match sync_note {
            Some(note) => format!("{note} {next}"),
            None => next,
        })
    } else {
        sync_note
    };
    let sync_details = if form.backend_mode == Some(BackendMode::Default) && !kept_servers {
        form.built_in_rows(&defaults)
            .iter()
            .map(|b| {
                (
                    format!("{} ({})", b.name, m::kind_label(&b.kind)),
                    b.url.clone(),
                )
            })
            .collect()
    } else {
        vec![]
    };
    let sync_network = if managed {
        m::Network {
            reach: Reach::Internet,
            label: app.onboarding.node.peers(),
            hosts: vec![],
            pending: None,
        }
    } else if offline {
        m::no_connections()
    } else {
        quiet_network(
            if form.backend_mode == Some(BackendMode::Custom) {
                m::endpoint_reach(&custom_endpoint)
            } else {
                Reach::Internet
            },
            "sync",
        )
    };
    let kept_ai = form.keeps_assistant();
    let ai_off = offline || form.ai_off;
    let choice = if ai_off { None } else { form.ai_choice() };
    let ai_url = choice
        .as_ref()
        .filter(|c| !is_native_locator(&c.base_url))
        .map(|c| c.base_url.clone())
        .unwrap_or_default();
    let ai_value = match &choice {
        _ if kept_ai => t("onboarding:review.ai.valueKept"),
        _ if offline => t("onboarding:ai.offlineNote"),
        _ if ai_off => t("onboarding:review.ai.valueDisabled"),
        None => t("onboarding:review.ai.valueLater"),
        Some(c) => tr(
            "onboarding:review.ai.value",
            &[
                (
                    "kind",
                    &t(&format!(
                        "assistant:modelPicker.posture.{}",
                        if c.kind == "local" { "local" } else { "remote" }
                    )),
                ),
                ("name", &c.display_name),
            ],
        ),
    };
    let ai_network = match &choice {
        None => m::no_connections(),
        Some(c) => quiet_network(
            if c.kind != "local" || ai_url.is_empty() {
                Reach::Internet
            } else {
                m::endpoint_reach(&ai_url)
            },
            "assistant",
        ),
    };
    let enc = form.folder.encrypted(form.db_mode);
    // Only a new folder is encrypted by setup (and only then are credentials moved).
    let encrypting = enc && !form.folder.keeps_storage();
    let books = tr(
        "onboarding:review.books.value",
        &[
            (
                "workspace",
                m::or(form.workspace.text.trim(), m::DEFAULT_BOOKS_NAME),
            ),
            ("profile", m::or(form.profile.trim(), "Private")),
        ],
    );
    let tax = tr(
        "onboarding:review.tax.value",
        &[
            ("region", &m::region_label(&form.tax_country)),
            ("currency", &form.fiat),
            ("method", &m::method_label(&form.gains)),
        ],
    );
    let storage_note = if form.folder.keeps_storage() {
        t("onboarding:review.storage.noteExisting")
    } else if enc && !crate::settings::security::touch_id_supported() {
        t("onboarding:review.storage.passphrase")
    } else if enc {
        tr(
            "onboarding:review.storage.noteEncrypted",
            &[(
                "touchId",
                &t(if form.enable_touch_id {
                    "onboarding:review.storage.touchIdEnabled"
                } else {
                    "onboarding:review.storage.touchIdNotEnabled"
                }),
            )],
        )
    } else {
        t("onboarding:review.storage.notePlaintext")
    };
    let mut rows = vec![
        ReviewRow {
            area: "books",
            network_group: false,
            value: books,
            note: None,
            step: Some(0),
            details: vec![],
            network: None,
        },
        ReviewRow {
            area: "tax",
            network_group: false,
            value: tax,
            note: tax_note,
            step: Some(0),
            details: vec![],
            network: None,
        },
        ReviewRow {
            area: "sync",
            network_group: true,
            value: sync_value,
            note: sync_note,
            step: Some(1),
            details: sync_details,
            // The folder's own servers reach what they reach; setup claims nothing for them.
            network: (!kept_servers).then_some(sync_network),
        },
        ReviewRow {
            area: "ai",
            network_group: true,
            value: ai_value,
            note: choice
                .as_ref()
                .filter(|c| c.kind != "local")
                .map(|_| t("onboarding:review.ai.noteRemote")),
            step: (!offline).then_some(2),
            details: if ai_url.is_empty() {
                vec![]
            } else {
                vec![(t("settings:aiProvider.urlLabel"), ai_url.clone())]
            },
            // The folder's own providers reach what they reach; setup claims nothing for them.
            network: (!kept_ai).then_some(ai_network),
        },
        ReviewRow {
            area: "updates",
            network_group: true,
            value: t(if updates {
                "onboarding:review.updates.valueEnabled"
            } else {
                "onboarding:review.updates.valueDisabled"
            }),
            note: updates.then(|| t("onboarding:sync.updateChecksDescription")),
            step: Some(1),
            details: vec![],
            network: None,
        },
        ReviewRow {
            area: "storage",
            network_group: false,
            value: t(if enc {
                "onboarding:review.storage.valueEncrypted"
            } else {
                "onboarding:review.storage.valuePlaintext"
            }),
            note: Some(storage_note),
            step: Some(3),
            details: vec![],
            network: None,
        },
    ];
    if encrypting && app.onboarding.can_migrate_credentials {
        rows.push(ReviewRow {
            area: "secrets",
            network_group: false,
            value: t("onboarding:review.secrets.migrate"),
            note: Some(t("onboarding:security.migrateCredentialsDescription")),
            step: Some(3),
            details: vec![],
            network: None,
        });
    }
    rows
}

fn review_step(app: &App, tk: &Tk) -> El {
    let i = ink(tk);
    let rows = review_rows(app);
    let (w, _) = win(app);
    let mut parts: Vec<El> = vec![];
    // What reaches the network first.
    for (group, network) in [("network", true), ("local", false)] {
        let mut items = vec![];
        for r in rows.iter().filter(|r| r.network_group == network) {
            let area = t(&format!("onboarding:review.area.{}", r.area));
            let mut d = col().w_full().gap(tk.r(0.25));
            let ui = &app.onboarding;
            let managed = r.area == "sync" && super::node::selected(&ui.form);
            if managed {
                d = d.child(
                    text(super::node::status(&ui.node))
                        .font(tk.tsm(500.))
                        .color(if super::node::running(&ui.node) {
                            tk.good.text
                        } else {
                            tk.warn.text
                        })
                        .wrap(),
                );
            }
            if let Some(n) = &r.network
                && n.reach != Reach::None
            {
                d = d.child(f::network_status(tk, n.reach, &n.label));
            }
            // The value can name an endpoint, one unbreakable token inside the sentence: it
            // breaks anywhere rather than run past the card.
            d = d.child(
                text(r.value.clone())
                    .font(tk.tsm(400.0))
                    .color(i.ink2)
                    .wrap_anywhere(),
            );
            if !r.details.is_empty() {
                let mut list = col().w_full().gap(tk.r(0.125));
                for (l, v) in &r.details {
                    // A backend name can outgrow the 10 rem column: it wraps there rather than
                    // run under the value.
                    let lt = text(l.clone())
                        .font(tk.txs(400.0).lh(tk.r(1.0)))
                        .color(i.ink2)
                        .wrap_anywhere();
                    let vt = text(v.clone())
                        .font(tk.t2xs(400.0).mono().lh(tk.r(1.25)))
                        .color(i.ink2)
                        .wrap_anywhere();
                    list = list.child(if w >= SM {
                        row()
                            .w_full()
                            .gap(tk.r(0.75))
                            .child(col().w(tk.r(10.0)).child(lt.wrap()))
                            .child(col().grow(1.0).shrink().child(vt))
                    } else {
                        col().w_full().child(lt).child(vt)
                    });
                }
                d = d.child(list);
            }
            if let Some(n) = &r.note {
                d = d.child(
                    text(n.clone())
                        .font(tk.txs(400.0).lh(tk.r(1.125)))
                        .color(i.ink3)
                        .wrap(),
                );
            }
            let control = match r.area {
                "updates" => Some(crate::settings::controls::switch(
                    tk,
                    "onb-change-updates",
                    ui.form.update_checks && ui.form.backend_mode != Some(BackendMode::Skip),
                    &t("onboarding:sync.updateChecks"),
                    !ui.submitting && ui.form.backend_mode != Some(BackendMode::Skip),
                    |a, on| a.onboarding.form.update_checks = on,
                )),
                "secrets" => Some(crate::settings::controls::switch(
                    tk,
                    "onb-change-secrets",
                    ui.form.migrate_credentials,
                    &t("onboarding:security.migrateCredentials"),
                    !ui.submitting,
                    |a, on| a.onboarding.form.migrate_credentials = on,
                )),
                _ => r.step.map(|s| {
                    button(
                        tk,
                        format!("onb-change-{}", r.area),
                        Variant::Ghost,
                        Size::Sm,
                        None,
                        &t(if managed {
                            "onboarding:node.controls"
                        } else {
                            "onboarding:review.change"
                        }),
                        !app.onboarding.submitting,
                    )
                    .label(if managed {
                        t("onboarding:node.controls")
                    } else {
                        tr("onboarding:review.changeArea", &[("area", &area)])
                    })
                    .on_press(move |a: &mut App| super::jump(a, s))
                }),
            };
            let mut item = row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .px(tk.r(0.875))
                .py(tk.r(0.425));
            let title = f::row_title(tk, &area);
            let mut value = col().min_w(0.).grow(1.);
            if w >= SM {
                item = item.child(col().w(tk.r(5.5)).child(title));
            } else {
                value = value.child(title);
            }
            item = item.child(value.child(d));
            if let Some(control) = control {
                item = item.child(control);
            }
            items.push(item);
        }
        let title = t(&format!("onboarding:review.group.{group}.title"));
        parts.push(
            col()
                .w_full()
                .gap(tk.r(0.625))
                .role("group")
                .label(title.clone())
                .child(
                    text(title)
                        .font(tk.tsm(500.0))
                        .color(i.ink)
                        .px(tk.r(0.25))
                        .role("heading")
                        .level(2),
                )
                .child(f::group(tk, items)),
        );
    }
    f::step_page(
        tk,
        &t("onboarding:review.title"),
        None,
        form_body(parts, tk),
    )
}

// ---- Opened folder (`ImportProjectPanel`) -------------------------------------------------------

fn import_panel(app: &App, tk: &Tk, panel_h: f32) -> El {
    let i = ink(tk);
    let ui = &app.onboarding;
    let Some(sel) = ui.import_selection.as_ref() else {
        return el();
    };
    let snapshot = ui.import_snapshot.as_ref();
    let needs_pass = sel.encrypted && snapshot.is_none();
    let count: usize = snapshot
        .and_then(|s| s["workspaces"].as_array())
        .map(|w| {
            w.iter()
                .map(|w| w["profiles"].as_array().map_or(0, Vec::len))
                .sum()
        })
        .unwrap_or(0);
    let pill = |s: String| {
        row()
            .px(tk.r(0.625))
            .py(tk.r(0.25))
            .radius(tk.r(9.0))
            .fill(i.paper2)
            .border(1.0, tk.border)
            .child(text(s).font(tk.txs(400.0)).color(i.ink2))
    };
    let mut chips = row()
        .flex_wrap()
        .gaps(tk.r(0.5), tk.r(0.5))
        .child(pill(t(if sel.encrypted {
            "onboarding:import.encrypted"
        } else {
            "onboarding:import.plaintext"
        })));
    if count > 0 {
        chips = chips.child(pill(tc("onboarding:import.bookCount", count, &[])));
    }
    // The folder being opened shows whole (it's what the passphrase unlocks), wrapping inside
    // a path segment too: a path with no spaces would otherwise run out of the card.
    let mono = |s: &str| {
        text(s.to_owned())
            .font(tk.txs(400.0).mono().lh(tk.r(1.0)))
            .color(i.ink3)
            .wrap_anywhere()
    };
    let surface = col()
        .w_full()
        .gap(tk.r(0.75))
        .padding(tk.r(1.0))
        .radius(tk.r(0.75))
        .border(1.0, tk.border.alpha(tk.border.a * 0.7))
        .fill(tk.card)
        .shadow(
            1.0,
            2.0,
            Color::BLACK.alpha(if tk.dark { 0.35 } else { 0.035 }),
        )
        .child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .items_start()
                .child(
                    row()
                        .size(tk.r(2.25), tk.r(2.25))
                        .center()
                        .radius(tk.r(0.5))
                        .fill(i.paper2)
                        .border(1.0, tk.border)
                        .child(ic(&I::DATABASE, tk.r(1.0), i.ink)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text(t("onboarding:import.selectedBooks"))
                                .font(tk.tsm(500.0))
                                .color(i.ink),
                        )
                        .child(mono(&sel.state_root).mt(tk.r(0.25))),
                ),
        )
        .child(chips);
    let mut parts = vec![surface];
    if needs_pass {
        let busy = ui.loading_profiles;
        let k = form_kit(tk);
        let revealed = ui.import_reveal;
        let reveal = crate::ui::icon_button(
            tk,
            "import-passphrase-reveal",
            if revealed { &I::EYE_OFF } else { &I::EYE },
            &t("common:passphraseReveal.show"),
        )
        .help(t(if revealed {
            "common:passphraseReveal.hide"
        } else {
            "common:passphraseReveal.show"
        }))
        .checked(revealed)
        .focusable(!busy)
        .disabled(busy)
        .on_press(|a: &mut App| a.onboarding.import_reveal = !a.onboarding.import_reveal);
        let input = TextInput::new(&ui.import_pass)
            .label(t("onboarding:import.passphraseLabel"))
            .height(tk.r(2.25))
            .width(None)
            .text_style(tk.tsm(400.0))
            .secure()
            .revealed(revealed)
            .disabled(busy)
            .trailing(row().pr(tk.r(0.125)).child(reveal))
            .on_edit(|a: &mut App| &mut a.onboarding.import_pass)
            .on_change(|a: &mut App, _tx: &mut rune::Tx| a.onboarding.open_error = None)
            .on_submit(|a: &mut App, _tx: &mut rune::Tx| super::submit_import_pass(a))
            .build(&k)
            .key("import-passphrase");
        let can = !ui.import_pass.text.is_empty() && !busy;
        let mut unlock = button(
            tk,
            "onb-import-unlock",
            Variant::Default,
            Size::Sm,
            Some(&I::KEY_ROUND),
            &t("onboarding:import.unlock"),
            can,
        )
        .w_full();
        if can {
            unlock = unlock.on_press(super::submit_import_pass);
        }
        let field_col = col()
            .w_full()
            .gap(tk.r(0.5))
            .child(f::label(tk, &t("onboarding:import.passphraseLabel")))
            .child(field(tk, input));
        parts.push(col().w_full().gap(tk.r(1.0)).child(field_col).child(unlock));
    } else {
        parts.push(profile_list(app, tk));
    }
    if let Some(e) = ui.open_error.as_ref().or(ui.import_error.as_ref()) {
        parts.push(
            row()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .radius(tk.r(0.5))
                .border(1.0, tk.destructive.alpha(0.25))
                .fill(tk.destructive.alpha(0.1))
                .role("alert")
                .label(e.clone())
                .child(
                    text(e.clone())
                        .font(tk.tsm(400.0))
                        .color(tk.destructive)
                        .wrap(),
                ),
        );
    }
    let back_enabled = !ui.loading_profiles && ui.opening_profile.is_none();
    let back_label = t("onboarding:import.backToSetup");
    let mut back = button(
        tk,
        "onb-import-back",
        Variant::Ghost,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &back_label,
        back_enabled,
    );
    if back_enabled {
        back = back.on_press(super::cancel_import);
    }
    parts.push(row().child(back));
    let mut content = col().w_full().gap(tk.r(1.25));
    for p in parts {
        content = content.child(p);
    }
    let page = f::step_page(
        tk,
        &t("onboarding:import.title"),
        Some(t("onboarding:import.rightBody")),
        content,
    );
    let inner = col()
        .key("onb-import")
        .w_full()
        .max_w(tk.r(36.0))
        .min_h(panel_h)
        .justify_center()
        .gap(tk.r(2.0))
        .px(tk.r(1.5))
        .py(tk.r(3.0))
        .child(crate::shell::wordmark::wordmark(2.0, tk.fg, false))
        .child(page);
    col().w_full().items_center().child(inner)
}

fn profile_list(app: &App, tk: &Tk) -> El {
    let i = ink(tk);
    let ui = &app.onboarding;
    let surface = || {
        col()
            .w_full()
            .radius(tk.r(0.75))
            .border(1.0, tk.border.alpha(tk.border.a * 0.7))
            .fill(tk.card)
    };
    if ui.loading_profiles {
        return surface().px(tk.r(1.0)).py(tk.r(2.0)).items_center().child(
            text(t("onboarding:import.loading"))
                .font(tk.tsm(500.0))
                .color(tk.fg),
        );
    }
    let workspaces: Vec<Value> = ui
        .import_snapshot
        .as_ref()
        .and_then(|s| s["workspaces"].as_array())
        .cloned()
        .unwrap_or_default();
    if workspaces.is_empty() {
        return surface()
            .padding(tk.r(1.0))
            .gap(tk.r(0.75))
            .child(
                text(t("onboarding:import.empty"))
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .wrap(),
            )
            .child(
                row().child(
                    button(
                        tk,
                        "onb-import-refresh",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.refresh"),
                        true,
                    )
                    .on_press(super::refresh_import_profiles),
                ),
            );
    }
    let mut list = col().key("onb-import-books").w_full().gap(tk.r(1.0));
    for w in workspaces {
        let meta = format!(
            "{} · {}",
            w["currency"].as_str().unwrap_or_default(),
            w["jurisdiction"].as_str().unwrap_or_default()
        )
        .to_uppercase();
        let mut sec = col().w_full().gap(tk.r(0.5)).child(
            row()
                .flex_wrap()
                .gaps(tk.r(0.25), tk.r(0.5))
                .px(tk.r(0.25))
                .center_y()
                // A book name: cut in the middle inside the card, whole on hover.
                .child(
                    revealed(w["name"].as_str().unwrap_or_default(), Cut::Middle)
                        .font(tk.tsm(600.0))
                        .color(i.ink)
                        .role("heading")
                        .level(4)
                        .shrink(),
                )
                .child(
                    text(meta)
                        .font(tk.t2xs(400.0).mono().tracking(tk.r(0.694) * 0.1))
                        .color(i.ink3),
                ),
        );
        for p in w["profiles"].as_array().cloned().unwrap_or_default() {
            let id = p["id"].as_str().unwrap_or_default().to_owned();
            let opening = ui.opening_profile.as_deref() == Some(id.as_str());
            let busy = ui.opening_profile.is_some();
            let active = p["active"] == true;
            let name = p["name"].as_str().unwrap_or_default().to_owned();
            // Profiles told apart by their ends ("Steuer 2024", "Steuer 2025"): cut in the
            // middle, whole on hover.
            let mut head = row().min_w(0.0).gap(tk.r(0.5)).center_y().child(
                revealed(name.clone(), Cut::Middle)
                    .font(tk.tsm(500.0))
                    .color(i.ink)
                    .shrink(),
            );
            if active {
                head = head.child(
                    ic(&I::CIRCLE_CHECK, tk.r(1.0), tk.kb_accent)
                        .role("img")
                        .label(t("onboarding:import.active")),
                );
            }
            let counts = format!(
                "{} · {}",
                tc(
                    "onboarding:import.accounts",
                    p["accounts"].as_u64().unwrap_or_default() as usize,
                    &[]
                ),
                tc(
                    "onboarding:import.wallets",
                    p["wallets"].as_u64().unwrap_or_default() as usize,
                    &[]
                )
            );
            let left = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.5))
                .child(head)
                .child(
                    text(p["taxPolicy"].as_str().unwrap_or_default().to_owned())
                        .font(tk.txs(400.0).lh(tk.r(1.25)))
                        .color(i.ink2)
                        .wrap(),
                )
                .child(
                    text(counts)
                        .font(tk.t2xs(400.0).mono().tracking(tk.r(0.694) * 0.08))
                        .color(i.ink3),
                );
            let action = row()
                .gap(tk.r(0.25))
                .center_y()
                .child(
                    text(t(if opening {
                        "onboarding:import.opening"
                    } else {
                        "common:actions.open"
                    }))
                    .font(tk.tsm(500.0))
                    .color(i.ink),
                )
                .child(ic(&I::ARROW_RIGHT, tk.r(1.0), i.ink));
            let (wv, pv) = (w.clone(), p.clone());
            let mut card = row()
                .key(format!("onb-import-book-{id}"))
                .w_full()
                .min_h(tk.r(6.0))
                .padding(tk.r(1.0))
                .gap(tk.r(0.75))
                .items_start()
                .justify_between()
                .radius(tk.r(0.75))
                .border(1.0, if active { i.ink } else { tk.border })
                .fill(if active { tk.card } else { tk.card.alpha(0.7) })
                .hover(tk.card)
                .role("button")
                .label(name)
                .focusable(!busy)
                .disabled(busy)
                .child(left)
                .child(action);
            if busy {
                card = card.opacity(0.7);
            } else {
                card = card
                    .on_press(move |a: &mut App| super::open_profile(a, wv.clone(), pv.clone()));
            }
            sec = sec.child(card);
        }
        list = list.child(sec);
    }
    list
}
