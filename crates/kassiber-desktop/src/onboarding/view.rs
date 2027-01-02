//! Welcome, book setup and the opened-folder panel.

use rune::{Color, Cx, El, col, el, row, text};
use rune_kit::TextInput;
use rune_kit::{Placement, ScrollBar, ScrollBarStyle};
use serde_json::Value;

use super::fields::{self as f, Choice, Text, ink, opt};
use super::model::{self as m, BackendKind, BackendMode, DbMode, Folder, Strength};
use super::{BackendRow, Flow, REVIEW_STEP, SECURITY_STEP, Test};
use crate::app::App;
use crate::i18n::{Lang, t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{field, form_kit};
use crate::ui::button::{Size, Variant, button, button_busy, button_trailing};
use crate::ui::oneline::{Cut, revealed};
use crate::ui::{ic, motion};

const SM: f32 = 640.0;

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

/// Welcome and setup share the window-wide light behind the drag region.
pub fn root(app: &App, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    cx.web_focus();
    crate::shell::wordmark::observe(app, cx);
    let mut tk = app.tk();
    if tk.dark {
        // Secondary text stays readable over the dawn light behind these screens.
        tk.muted_fg = rune::color::hex("#b4b4b8").expect("hex");
    }
    let (w, h) = cx.window_size();
    let bar =
        crate::shell::titlebar::entry(app, &tk, cx.chrome_insets(), cx.has_native_menubar(), layer);
    #[cfg(feature = "tooling")]
    let bar = crate::native::metrics::check_entry(bar, cx.chrome_insets(), w);
    let panel_h = (h - crate::shell::titlebar::height()).max(0.);
    let body = page(app, &tk, layer, panel_h);
    let light = crate::art::welcome_light(app, &tk, w, h, panel_h)
        .map(|l| crate::art::backdrop(app, w, h, &l));
    let mut root = col()
        .key("sh-root")
        .w_full()
        .h_full()
        .fill(tk.background)
        .children(light)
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
    let ui = &app.onboarding;
    let (w, _) = win(app);
    let available = (w - tk.r(3.0)).max(1.0);
    let columns = crate::shell::wordmark::COLUMNS;
    let large = w >= 1600.0 && panel_h >= 900.0;
    let cell = ((available - 1.0) / columns as f32).clamp(1.0, if large { 4.0 } else { 3.0 });
    let blocked = ui.importing || app.demo.busy();
    let create = button_trailing(
        tk,
        "onb-create",
        Variant::Default,
        Size::Lg,
        None,
        &t("onboarding:start.createNew.title"),
        &I::ARROW_RIGHT,
        !blocked,
    )
    .w_full()
    .on_press(super::begin_setup);
    let open = button(
        tk,
        "onb-open",
        Variant::Outline,
        Size::Lg,
        Some(&I::FOLDER_OPEN),
        &t(if ui.importing {
            "onboarding:start.openExisting.titleOpening"
        } else {
            "onboarding:start.openExisting.title"
        }),
        !blocked,
    )
    .w_full();
    let open = if blocked {
        open
    } else {
        open.on_press(super::begin_import)
    };
    let actions = col()
        .w(available.min(tk.r(if large { 18.0 } else { 16.0 })))
        .items_center()
        .gap(tk.r(0.5))
        .child(create)
        .child(open)
        .child(crate::demo::chooser(app, tk, layer, ui.importing, false).w_full());

    let mut hero = col()
        .items_center()
        .gap(tk.r(1.5))
        .on_layout(|s: &mut App, r: [f32; 4]| s.dawn.hero = Some(r))
        .child(brand(crate::shell::wordmark::animated(
            app,
            crate::shell::wordmark::Site::Start,
            cell,
            tk.fg,
            false,
        )))
        .child(
            text(t("onboarding:start.headline"))
                .font(tk.tbase(450.))
                .color(tk.muted_fg)
                .align(rune::Align::Center)
                .wrap(),
        )
        .child(actions);
    if ui.regtest.is_some() && !ui.loading_regtest {
        hero = hero.child(regtest_tile(app, tk).w(available.min(tk.r(24.0))));
    }

    // Keep the choices above the horizon, with the language control at the window edge.
    col()
        .key("onb-start")
        .w_full()
        .min_h(panel_h)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .pt(tk.r(1.5))
                .pb((panel_h * 0.13).max(tk.r(1.5)))
                .child(hero),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .pr(tk.r(1.25))
                .pb(tk.r(1.25))
                .child(language_select(app, tk, layer)),
        )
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
    let trigger = row()
        .key("onb-lang")
        .h(tk.r(2.0))
        .px(tk.r(0.75))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.375))
        .border(1.0, i.line)
        .border_layout()
        .fill(if tk.dark {
            tk.input.alpha(tk.input.a * 0.3)
        } else {
            Color::TRANSPARENT
        })
        .hover(if tk.dark {
            tk.input.alpha(tk.input.a * 0.5)
        } else {
            tk.accent
        })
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
                        a.prefs.choose_language(Some(lang));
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

/// Keep the same mark in flight from Welcome to the top of setup.
fn brand(el: El) -> El {
    el.matched("onb-brand")
        .matched_motion(rune::Spring::new(0.42, 0.))
}

/// Reserve space for the horizon only when the form has room to spare.
/// The light uses the same bounds even before the first layout and during step transitions.
pub(crate) fn horizon_inset(app: &App, tk: &Tk, panel_h: f32) -> f32 {
    // Long server forms use the full height, including the area below the scroll pane.
    let ui = &app.onboarding;
    if server_details(ui) {
        return 0.;
    }
    let inset = (panel_h - tk.r(43.)).min(panel_h * 0.18);
    (inset - picker_height(ui, tk)).max(0.)
}

// Expand toward the horizon, keeping the title and radio rows in place.
fn picker_height(ui: &super::Ui, tk: &Tk) -> f32 {
    if ui.step == 1 && public_server_fields(ui) {
        tk.r(4.)
    } else {
        0.
    }
}

fn public_server_fields(ui: &super::Ui) -> bool {
    ui.form.backend_mode == Some(BackendMode::Default) && !ui.form.folder.has_books()
}

fn server_details(ui: &super::Ui) -> bool {
    ui.step == 1 && (ui.node.setup || ui.form.backend_mode == Some(BackendMode::Custom))
}

fn setup(app: &App, tk: &Tk, layer: &mut Vec<El>, panel_h: f32) -> El {
    let ui = &app.onboarding;
    let (w, _) = win(app);
    let compact = panel_h < tk.r(43.);
    let wide = w >= tk.r(54.);
    let bottom = horizon_inset(app, tk, panel_h);
    let pad = tk.r(if w >= SM { 2. } else { 1. });
    let head_h = tk.r(if compact { 3. } else { 4. });
    let mark = brand(crate::shell::wordmark::wordmark(
        tk.r(0.09375),
        tk.fg,
        false,
    ));
    let nav = row()
        .w_full()
        .h(head_h)
        .center()
        .children(wide.then(|| mark.absolute(pad, (head_h - tk.r(1.6875)) / 2.)))
        .child(f::progress(tk, ui, w));
    let detailed = server_details(ui);
    let mut body = col()
        .w_full()
        .gap(tk.r(1.))
        .px(tk.r(1.))
        .py(tk.r(if compact { 0.5 } else { 1. }));
    if let Some(e) = &ui.finish_error {
        body = body.child(f::error_banner(tk, e));
    }
    if ui.node.setup && !matches!(ui.step, 1 | REVIEW_STEP) {
        body = body.child(super::node::summary(app, tk));
    }
    body = body.child(match ui.step {
        0 => essentials(app, tk, layer),
        1 => sync_step(app, tk, layer, compact),
        SECURITY_STEP => security_step(app, tk, compact),
        _ => review_step(app, tk),
    });
    // The underline carries the step change. Retire the pane immediately,
    // including any revealed passphrase or connection details.
    let pane = col()
        .key(format!(
            "onb-pane-{}-{}-{}",
            ui.step,
            ui.node.setup,
            ui.form.backend_mode == Some(BackendMode::Custom)
        ))
        .transition(rune::Transition::none())
        .mount_whole()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
        .scroll_bar_styled(
            ScrollBarStyle::neutral(tk.dark)
                .inside()
                .thumb(tk.fg.alpha(0.35)),
        );
    if ui.plaintext_prompt {
        plaintext_dialog(app, tk, layer);
    }
    let foot = col().key("onb-foot").w_full().child(actions(app, tk));
    // Anchor the heading and actions independently of each step's content.
    // Expanded server forms can use the full space between navigation and light.
    let available = (panel_h - head_h - bottom).max(0.);
    let height = if detailed {
        available
    } else {
        available.min(tk.r(37.) + picker_height(ui, tk))
    };
    let stack = col()
        .w_full()
        .max_w(tk.r(if detailed {
            42.
        } else if compact {
            38.
        } else {
            34.
        }))
        .h(height)
        .child(pane)
        .child(foot);
    col()
        .key("onb-setup")
        .w_full()
        .h(panel_h)
        .items_center()
        .child(nav)
        .child(
            col()
                .w_full()
                .px(pad)
                .pb(bottom)
                .grow(1.)
                .min_h(0.)
                .center()
                .child(stack),
        )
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
    let testing = ui.step == 1 && form.external_core() && ui.test == Test::Testing;
    let can = ui.can_continue() && !testing;
    let label = t(match ui.step {
        1 if testing => "onboarding:connections.testing",
        1 if form.backend_kind == BackendKind::Electrum
            && form.backend_mode == Some(BackendMode::Custom)
            && ui.test == Test::Fail =>
        {
            "connections:add.core.continueAnyway"
        }
        1 if form.external_core() && ui.test == Test::Fail => "connections:add.core.retry",
        1 if super::rpc::needs_test(app) => "onboarding:connections.testContinue",
        SECURITY_STEP if ui.submitting => "chrome:lock.unlocking",
        SECURITY_STEP if form.folder == Folder::Locked => "chrome:lock.unlock",
        _ if ui.submitting => "onboarding:review.creatingBooks",
        REVIEW_STEP if ui.creating_plaintext() => "onboarding:review.createPlaintext",
        REVIEW_STEP => "onboarding:review.createLocalBooks",
        _ if ui.editing_review && form.review_complete() => "onboarding:frame.return",
        _ => "common:actions.continue",
    });
    let note = match ui.step {
        0 if !form.identity_complete() => t("onboarding:frame.name"),
        0 if !form.accounting_complete() => t("onboarding:frame.days"),
        0 => String::new(),
        1 | REVIEW_STEP if ui.node.setup && ui.node.unknown && can => {
            t("onboarding:node.checkLater")
        }
        1 | REVIEW_STEP if ui.node.setup && ui.node.unknown => t("onboarding:node.checkStatus"),
        1 if ui.node.setup && ui.node.status["stage"] == "checking_tor" => {
            t("onboarding:node.checkTor")
        }
        1 if ui.node.setup && can && super::node::running(&ui.node) => {
            t("onboarding:node.continue")
        }
        1 if ui.node.setup && can => t("onboarding:node.finishPending"),
        1 if ui.node.setup => t("onboarding:frame.start"),
        // The title and the empty server picker already say what to choose.
        1 if form.backend_mode.is_none() || (!can && public_server_fields(ui)) => String::new(),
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
        1 if testing => String::new(),
        1 if form.manual_core() && !form.rpc.complete(form) => t(form.rpc.hint()),
        1 if !can => t("onboarding:frame.endpoint"),
        1 if form.external_core() && ui.test == Test::Fail => String::new(),
        1 if form.external_core() && ui.test == Test::Ok => t("onboarding:connections.rpcVerified"),
        1 if form.external_core() && crate::shell::offline(app) => {
            t("onboarding:connections.rpcOffline")
        }
        1 if form.external_core() => String::new(),
        1 if form.backend_mode == Some(BackendMode::Skip) => {
            t("onboarding:connections.skip.offlineHint")
        }
        1 if form.folder.has_books() && form.backend_mode != Some(BackendMode::Custom) => {
            String::new()
        }
        1 => t("onboarding:frame.setupConnects"),
        SECURITY_STEP if form.folder.keeps_storage() => String::new(),
        SECURITY_STEP if !can && form.db_mode == DbMode::Sqlcipher => {
            if m::passphrase_issue(&form.passphrase.text, &form.confirm.text).is_none() {
                t("onboarding:frame.recovery")
            } else {
                String::new()
            }
        }
        REVIEW_STEP if ui.node.setup && !super::node::running(&ui.node) => {
            t("onboarding:node.finishPending")
        }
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
        ui,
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
    let separate = form.folder == Folder::NewProject;
    let mut ws = Text::new(
        "workspace",
        t(if separate {
            "onboarding:essentials.fileName"
        } else {
            "onboarding:essentials.booksName"
        }),
        &form.workspace,
        t(if separate || form.folder.has_books() {
            "onboarding:essentials.booksNamePlaceholderExisting"
        } else {
            "onboarding:essentials.booksNamePlaceholder"
        }),
        |a| &mut a.onboarding.form.workspace,
    );
    ws.disabled = app.onboarding.submitting
        || (!app.onboarding.seed_explicit && app.onboarding.folder_read.is_some());
    // Keep the lock-screen disclosure visible for separate databases.
    let lead = separate.then(|| t("onboarding:essentials.fileDescription"));
    let group_info = (!separate).then(|| {
        let help = t("onboarding:essentials.booksNameDescription");
        let open = app.onboarding.group_help;
        crate::ui::button::icon_button(
            tk,
            "onb-group-info",
            Variant::Ghost,
            tk.r(1.75),
            &I::INFO,
            tk.r(0.875),
            t("onboarding:essentials.groupHelp"),
        )
        .help(if open { String::new() } else { help.clone() })
        .description(help)
        .expanded(open)
        .on_press(|a: &mut App| a.onboarding.group_help ^= true)
    });
    let mut profile = Text::new(
        "profile",
        t("onboarding:essentials.firstBook"),
        &form.profile,
        t("onboarding:essentials.defaultProfile"),
        |a| &mut a.onboarding.form.profile,
    );
    profile.disabled = ws.disabled;
    if form.profile.text.trim().is_empty() {
        profile.hint = Some(t("onboarding:books.create.errorEmptyName"));
        profile.touched = touched(app, "profile");
    } else if !crate::book_name::supported(form.profile.text.trim()) {
        profile.hint = Some(t("onboarding:books.unsupportedName"));
        profile.touched = true;
    }
    if form.name_taken() {
        ws.hint = Some(t(if separate {
            "onboarding:essentials.fileTaken"
        } else {
            "onboarding:essentials.booksNameTaken"
        }));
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
    let mut tax = col().w_full().gap(tk.r(1.0)).child(country);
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
    let fiat = f::select(
        app,
        tk,
        layer,
        "onb-fiat",
        &t("onboarding:essentials.fiatCurrency"),
        &form.fiat,
        fiats,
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
        |a: &mut App, v: &str| a.onboarding.form.gains = v.to_owned(),
    );
    let (w, _) = win(app);
    let pair = if w >= tk.r(35.) {
        row()
            .w_full()
            .gap(tk.r(1.0))
            .items_start()
            // The method's names are long ("Gleitender Durchschnitt (Österreich)").
            .child(col().w(0.0).grow(0.35).min_w(0.0).child(fiat))
            .child(col().w(0.0).grow(0.65).min_w(0.0).child(method))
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
    let mut group = ws.build_with_action(tk, group_info);
    if !separate && app.onboarding.group_help {
        group = group.child(
            f::check_desc(tk, &t("onboarding:essentials.booksNameDescription"))
                .key("onb-group-explanation")
                .transition(motion::disclose()),
        );
    }
    let names = col()
        .w_full()
        .gap(tk.r(1.))
        .child(group)
        .child(profile.build(tk));
    let content = crate::ui::surface(tk)
        .w_full()
        .padding(tk.r(1.25))
        .gap(tk.r(1.25))
        .child(names)
        .child(el().w_full().h(1.).fill(tk.fg.alpha(0.09)).a11y_hidden())
        .child(tax);
    f::step_page(tk, &t("onboarding:essentials.title"), lead, content)
}

/// "Sync": the server choice and update checks.
fn sync_step(app: &App, tk: &Tk, layer: &mut Vec<El>, compact: bool) -> El {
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
    parts.extend([
        connection,
        row_el
            .px(tk.r(1.25))
            .py(if compact { 0. } else { tk.r(0.25) }),
    ]);
    let content = form_body(parts, tk);
    f::step_page(tk, &t("onboarding:sync.title"), None, content)
}

/// Keep addresses under the selector so it stays put when the choice changes.
fn server_list(tk: &Tk, rows: &[BackendRow]) -> El {
    let mut list = col().w_full().gap(tk.r(0.125));
    let mut seen = std::collections::HashSet::new();
    for b in rows {
        let host = m::endpoint_host(&b.url);
        if host.is_empty() || !seen.insert(host.clone()) {
            continue;
        }
        list = list.child(
            row()
                .w_full()
                .flex_wrap()
                .justify_between()
                .gaps(tk.r(0.125), tk.r(0.75))
                .child(
                    text(host)
                        .font(tk.txs(400.).mono())
                        .color(ink(tk).ink2)
                        .wrap_anywhere(),
                )
                .child(
                    text(m::kind_label(&b.kind).to_owned())
                        .font(tk.txs(400.))
                        .color(tk.muted_fg),
                ),
        );
    }
    list
}

/// Keep the same operator and protocol visible in the picker and on Review.
fn public_server_label(p: &crate::settings::backend::Preset) -> String {
    let protocol = match p.protocol {
        "electrum" => "Electrum",
        other => m::kind_label(other),
    };
    format!("{} · {protocol}", p.provider.unwrap_or(p.name))
}

/// The Bitcoin server to sync from: Bitcoin Austria's pair, or one of the public servers setup
/// offers in its place (`settings::backend::setup_servers`).
fn public_servers(app: &App, tk: &Tk, layer: &mut Vec<El>, chosen: Option<&'static str>) -> El {
    let mut options = vec![opt(
        m::AUSTRIA_PAIR,
        t("onboarding:connections.default.pairOption"),
    )];
    for p in crate::settings::backend::setup_servers() {
        options.push(opt(p.id, public_server_label(p)));
    }
    f::select_trigger(
        app,
        tk,
        layer,
        "onb-public-server",
        &t("onboarding:connections.default.serverLabel"),
        chosen.unwrap_or(&t("onboarding:connections.default.choose")),
        options,
        |a: &mut App, v: &str| {
            a.onboarding.form.public_server = match v {
                m::AUSTRIA_PAIR => Some(m::AUSTRIA_PAIR),
                _ => crate::settings::backend::setup_server(v).map(|p| p.id),
            };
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
    let custom = form.backend_mode == Some(BackendMode::Custom);
    let electrum = custom && form.backend_kind == BackendKind::Electrum;
    let endpoint = form.custom_endpoint();
    let onion = custom && m::is_onion(&endpoint);
    let hint = m::endpoint_hint(form.backend_kind, &endpoint);
    let advanced = ui.advanced_connection
        || form.use_proxy
        || onion
        || (electrum && (!form.use_ssl || form.custom_ca));

    // Bitcoin Austria’s pair or one public server in its place.
    // A folder that already holds books keeps its servers: there is nothing to pick.
    let active = form.backend_mode == Some(BackendMode::Default);
    let kept = form.folder.has_books();
    let mut default_children = Vec::new();
    if active && !kept {
        let mut picker =
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(public_servers(app, tk, layer, form.public_server));
        if form.public_server.is_some() {
            let rows = form.built_in_rows(ui.defaults.as_deref().unwrap_or_default());
            if !rows.is_empty() {
                picker = picker.child(server_list(tk, &rows));
            } else if ui.defaults_ticket.is_some() {
                picker = picker.child(
                    text(t("onboarding:network.loadingServers"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg),
                );
            }
        }
        default_children.push(picker);
    }
    let default_card = f::choice(
        tk,
        "onb-connection",
        Choice {
            key: "onb-sync-default",
            active,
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
            on_press: |a| {
                let f = &mut a.onboarding.form;
                f.backend_mode = Some(BackendMode::Default);
                super::reset_test(a);
            },
        },
        default_children,
    );

    // Your own server.
    let mut cc: Vec<El> = vec![];
    let mut test_row = None;
    if custom {
        if ui.previous_locked {
            cc.push(f::note(
                tk,
                &I::INFO,
                &t("onboarding:connections.testAfterSetup"),
            ));
        }
        let protocol = t("onboarding:connections.protocolLabel");
        if win(app).0 >= tk.r(40.) {
            let options = BackendKind::ALL
                .into_iter()
                .map(|kind| {
                    crate::ui::segment(
                        tk,
                        &format!("onb-protocol-{}", kind.id()),
                        kind.label().into(),
                        form.backend_kind == kind,
                    )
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
                |a: &mut App, v: &str| {
                    if let Some(k) = BackendKind::from_id(v) {
                        super::choose_protocol(a, k);
                    }
                },
            ));
        }
        let rpc = form.backend_kind == BackendKind::BitcoinRpc;
        if rpc
            && crate::core_rpc::direct(&form.backend_url.text, form.use_proxy)
            && let Some(suggestions) = super::node::detect(app, tk)
        {
            cc.push(suggestions);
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
            let trigger = button(
                tk,
                "onb-advanced",
                Variant::Ghost,
                Size::Sm,
                Some(&I::CHEVRON_DOWN),
                &label,
                true,
            );
            row().child(
                motion::turned(trigger, advanced)
                    .expanded(advanced)
                    .on_press(|a: &mut App| a.onboarding.advanced_connection ^= true),
            )
        };
        let mut server_name = Text::new(
            "backendName",
            t("onboarding:connections.displayName"),
            &form.backend_name,
            t("onboarding:connections.displayNamePlaceholder"),
            |a| &mut a.onboarding.form.backend_name,
        );
        server_name.on_change = Some(|a| {
            a.onboarding.named_server = true;
            a.onboarding.finish_error = None;
        });
        cc.push(server_name.build(tk));
        // The protocol control stays mounted while its fields change.
        let fields_start = cc.len();
        let mut options = Vec::new();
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
                options.push(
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
                    options.push(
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
                        .key("onb-ca-row")
                        .transition(motion::disclose()),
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
                        options.push(
                            cert.build(tk)
                                .key("onb-form-cert")
                                .transition(motion::disclose()),
                        );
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
            } else if ui.test == Test::Fail {
                "connections:add.core.retry"
            } else {
                "onboarding:connections.testConnection"
            });
            let enabled = !crate::shell::offline(app)
                && hint.is_none()
                && form.proxy_complete()
                && form.ca_complete()
                && !testing;
            let mut b = button_busy(
                tk,
                "onb-test",
                Variant::Outline,
                Size::Sm,
                testing,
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
                        text(t(if crate::shell::offline(app) {
                            "connections:add.core.testOffline"
                        } else if ui.test == Test::Fail {
                            "connections:add.core.failedHint"
                        } else {
                            "onboarding:connections.testHint"
                        }))
                        .wrap()
                        .shrink()
                        .font(tk.txs(400.0))
                        .color(ink(tk).ink2),
                    ),
            );
            if matches!(ui.test, Test::Fail | Test::Ok) {
                let key = if ui.test == Test::Ok {
                    "settings:backendModal.connected"
                } else {
                    crate::core_rpc::connection_issue(&ui.test_log)
                };
                test = test.child(
                    text(t(key))
                        .font(tk.tsm(400.))
                        .color(if ui.test == Test::Fail {
                            tk.destructive
                        } else {
                            tk.fg
                        })
                        .wrap(),
                );
                test = test.child(
                    row().child(
                        button(
                            tk,
                            "onb-details",
                            Variant::Link,
                            Size::Sm,
                            Some(if ui.test_details {
                                &I::CHEVRON_DOWN
                            } else {
                                &I::CHEVRON_RIGHT
                            }),
                            &t("connections:add.core.details"),
                            true,
                        )
                        .expanded(ui.test_details)
                        .on_press(|a: &mut App| a.onboarding.test_details ^= true),
                    ),
                );
            }
            if ui.test_details && !ui.test_log.is_empty() {
                let detail = crate::core_rpc::details(&ui.test_log, ui.test == Test::Ok);
                test = test.child(
                    col()
                        .key("onb-test-log")
                        .w_full()
                        .padding(tk.r(0.75))
                        .radius(tk.r(0.5))
                        .border(1.0, tk.border)
                        .fill(ink(tk).paper2)
                        .role("textbox")
                        .label(t("onboarding:connections.testLogLabel"))
                        .a11y_value(detail.clone())
                        .child(
                            text(detail)
                                .font(tk.txs(400.0).mono().lh(tk.r(1.25)))
                                .color(ink(tk).ink)
                                .wrap(),
                        ),
                );
            }
            test_row = (!ui.previous_locked).then_some(test);
        } else {
            let mut url = Text::new(
                "backendUrl",
                t(if rpc {
                    "connections:add.core.url"
                } else {
                    "onboarding:connections.endpointUrl"
                }),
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
            if !rpc || !crate::core_rpc::direct(&form.backend_url.text, form.use_proxy) {
                url.description = Some(t(if form.backend_kind == BackendKind::BitcoinRpc {
                    "onboarding:connections.rpcHint"
                } else {
                    "onboarding:connections.httpHint"
                }));
            }
            url.on_change = Some(super::rpc::endpoint_changed);
            cc.push(url.build(tk).key("onb-form-url"));
            if rpc {
                cc.push(super::rpc::fields(app, tk, layer));
                if ui.test == Test::Fail {
                    cc.push(f::error_banner(tk, &ui.test_log));
                    cc.push(
                        row().child(
                            button(
                                tk,
                                "onb-core-later",
                                Variant::Link,
                                Size::Sm,
                                None,
                                &t("connections:add.core.setupLater"),
                                true,
                            )
                            .on_press(super::rpc::later),
                        ),
                    );
                }
            }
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
            options.push(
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
            options.push(
                f::check_row(
                    tk,
                    "backend-use-proxy",
                    form.use_proxy,
                    &t("onboarding:connections.useProxy"),
                    f::check_desc(tk, &t("onboarding:connections.useProxyDescription")),
                    |a| {
                        a.onboarding.form.use_proxy = !a.onboarding.form.use_proxy;
                        super::rpc::endpoint_changed(a);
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
            options.push(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .items_start()
                    .child(col().grow(1.0).min_w(0.0).child(ph.build(tk)))
                    .child(col().w(130.0).child(pp.build(tk)))
                    .key("onb-proxy-host")
                    .transition(motion::disclose()),
            );
        }
        if !options.is_empty() {
            // One reveal keeps the lower rows behind the moving edge, clear
            // of the connection test as it makes room for the options.
            cc.push(
                col()
                    .key("onb-connection-options")
                    .w_full()
                    .gap(tk.r(0.875))
                    .transition(motion::disclose())
                    .children(options),
            );
        }
        if let Some(test) = test_row {
            cc.push(test.key("onb-form-test"));
        }
        if !rpc && !electrum {
            cc.push(
                f::note(
                    tk,
                    &I::KEY_ROUND,
                    &t("onboarding:connections.credentialsWarning"),
                )
                .key("onb-credential-note"),
            );
        }
        if hint.is_none() {
            let reach = m::endpoint_reach(&endpoint);
            cc.push(
                f::network_status(
                    tk,
                    reach,
                    &f::reach_label(reach, if form.external_core() { "core" } else { "sync" }),
                )
                .key("onb-form-reach"),
            );
        }
        let fields = cc.split_off(fields_start);
        cc.push(
            col()
                .key(format!("onb-fields-{}", form.backend_kind.id()))
                .transition(rune::Transition::none())
                .mount_whole()
                .w_full()
                .gap(tk.r(0.875))
                .children(fields),
        );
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
        "onb-connection",
        Choice {
            key: "onb-sync-custom",
            active: custom,
            title: t("onboarding:connections.custom.title"),
            description: t("onboarding:connections.custom.description"),
            on_press: super::choose_existing,
        },
        vec![],
    );
    let local_card = f::choice(
        tk,
        "onb-connection",
        Choice {
            key: "onb-sync-local",
            active: false,
            title: t("onboarding:node.title"),
            description: t("onboarding:node.description"),
            on_press: super::node::open,
        },
        vec![],
    );
    let skip_card = f::choice(
        tk,
        "onb-connection",
        Choice {
            key: "onb-sync-skip",
            active: form.backend_mode == Some(BackendMode::Skip),
            title: t("onboarding:connections.skip.title"),
            description: t(if kept {
                "onboarding:connections.skip.descriptionExisting"
            } else {
                "onboarding:connections.skip.description"
            }),
            on_press: |a| {
                // Preserve the update choice in case the user switches back.
                a.onboarding.form.backend_mode = Some(BackendMode::Skip);
                super::reset_test(a);
            },
        },
        vec![],
    );
    f::choices(
        tk,
        t("onboarding:steps.sync"),
        [custom_card, local_card, default_card, skip_card],
    )
}

/// "Security".
fn security_step(app: &App, tk: &Tk, compact: bool) -> El {
    let ui = &app.onboarding;
    let form = &ui.form;
    if form.folder.keeps_storage() {
        return kept_storage_step(app, tk);
    }
    // Never mark an intentionally blank pair as a failed passphrase attempt.
    let issue =
        m::passphrase_issue(&form.passphrase.text, &form.confirm.text).filter(
            |issue| match issue {
                m::PassIssue::Required => !form.passphrases_empty() && !form.passphrase.focused,
                m::PassIssue::TooShort => !form.passphrase.focused,
                _ => !form.passphrase.focused && !form.confirm.focused,
            },
        );
    let guidance = match if !form.passphrase.focused {
        m::passphrase_strength(&form.passphrase.text)
    } else {
        None
    } {
        Some(Strength::Weak) => t("onboarding:security.strength.weak"),
        Some(Strength::Fair) => t("onboarding:security.strength.fair"),
        _ => tr(
            "onboarding:security.encrypt.description",
            &[("min", &m::MIN_DATABASE_PASSPHRASE_CHARS.to_string())],
        ),
    };

    let mut fields = crate::ui::surface(tk)
        .w_full()
        .padding(tk.r(1.25))
        .gap(tk.r(1.25));
    let mut p = Text::new(
        "database-passphrase",
        t(if form.folder == Folder::NewProject {
            "onboarding:security.newPassphrase"
        } else {
            "onboarding:security.passphrase"
        }),
        &form.passphrase,
        t("onboarding:security.passphrasePlaceholder"),
        |a| &mut a.onboarding.form.passphrase,
    );
    p.secure = true;
    p.on_change = Some(|a| a.onboarding.form.recovery_ack = false);
    p.revealed = ui.reveal.contains("database-passphrase");
    p.hint = issue
        .filter(|v| matches!(v, m::PassIssue::Required | m::PassIssue::TooShort))
        .map(|v| v.hint());
    p.touched = touched(app, "database-passphrase") || !form.confirm.text.is_empty();
    fields = fields.child(
        col()
            .w_full()
            .gap(tk.r(0.5))
            .child(p.build(tk))
            .child(f::check_desc(tk, &guidance)),
    );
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
    fields = fields.child(c.build(tk));

    fields = fields.child(el().w_full().h(1.).fill(tk.fg.alpha(0.09)).a11y_hidden());
    if form.passphrases_empty() {
        fields = fields.child(
            col()
                .key("onb-keep-safe")
                .w_full()
                .gap(tk.r(0.25))
                .child(f::row_title(tk, &t("onboarding:security.keepSafe")))
                .child(f::check_desc(
                    tk,
                    &t("onboarding:security.recoveryAckDescription"),
                )),
        );
    } else {
        fields = fields.child(
            f::check_row(
                tk,
                "recovery-ack",
                form.recovery_ack,
                &t("onboarding:security.recoveryAck"),
                f::check_desc(tk, &t("onboarding:security.recoveryAckDescription")),
                |a| a.onboarding.form.recovery_ack = !a.onboarding.form.recovery_ack,
            )
            .key("onb-recovery-row"),
        );
        // Touch ID is offered only where the Keychain bridge exists.
        if crate::settings::security::touch_id_supported() {
            fields = fields.child(
                f::check_row(
                    tk,
                    "enable-touch-id",
                    form.enable_touch_id,
                    &t("onboarding:security.touchId"),
                    f::check_desc(tk, &t("onboarding:security.touchIdDescription")),
                    |a| a.onboarding.form.enable_touch_id = !a.onboarding.form.enable_touch_id,
                )
                .key("onb-touch-id-row"),
            );
        }
        if ui.can_migrate_credentials {
            fields = fields.child(
                f::check_row(
                    tk,
                    "migrate-credentials",
                    form.migrate_credentials,
                    &t("onboarding:security.migrateCredentials"),
                    f::check_desc(tk, &t("onboarding:security.migrateCredentialsDescription")),
                    |a| {
                        a.onboarding.form.migrate_credentials =
                            !a.onboarding.form.migrate_credentials
                    },
                )
                .key("onb-migrate-row"),
            );
        }
    }
    f::step_page(
        tk,
        &t("onboarding:security.title"),
        (!compact).then(|| t("onboarding:security.lead")),
        fields,
    )
}

fn plaintext_dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    use crate::settings::controls;
    let acknowledged = app.onboarding.form.plaintext_ack;
    let title = t("onboarding:security.plaintext.title");
    let risk = button(
        tk,
        "onb-confirm-plaintext",
        Variant::Destructive,
        Size::Sm,
        None,
        &t("onboarding:security.plaintext.continue"),
        acknowledged,
    );
    let safe = button(
        tk,
        "onb-set-passphrase",
        Variant::Default,
        Size::Sm,
        None,
        &t("onboarding:security.plaintext.protect"),
        true,
    )
    .autofocus()
    .default_button()
    .on_press(super::dismiss_plaintext);
    let content = col()
        .w_full()
        .gap(tk.r(1.25))
        .role("alertdialog")
        .label(title.clone())
        .child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(controls::dialog_title(tk, title).pr(tk.r(1.5)).wrap())
                .child(
                    text(t("onboarding:security.plaintext.description"))
                        .font(tk.tsm(400.))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        )
        .child(f::check_row(
            tk,
            "plaintext-ack",
            acknowledged,
            &t("onboarding:security.plaintextAck"),
            text(t("onboarding:security.plaintextAckDescription"))
                .font(tk.txs(500.))
                .color(tk.warn.text)
                .wrap(),
            |a| a.onboarding.form.plaintext_ack ^= true,
        ))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .justify_end()
                .gap(tk.r(0.5))
                .child(if acknowledged {
                    risk.on_press(super::confirm_plaintext)
                } else {
                    risk
                })
                .child(safe),
        );
    controls::dialog(
        app,
        tk,
        layer,
        "onb-plaintext-warning",
        tk.r(30.),
        content,
        super::dismiss_plaintext,
        true,
    );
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
        p.disabled = ui.submitting;
        parts.push(p.build(tk));
        if cfg!(windows) && ui.import_key && !ui.import_recovery {
            parts.push(crate::settings::controls::muted(
                tk,
                t("settings:fido.windowsPrompt"),
            ));
        } else if ui.import_key || ui.import_recovery {
            let mut factor = Text::new(
                "folder-factor",
                t(if ui.import_recovery {
                    "settings:fido.recovery"
                } else {
                    "settings:fido.pin"
                }),
                &ui.import_factor,
                String::new(),
                |a| &mut a.onboarding.import_factor,
            );
            factor.secure = true;
            factor.revealed = ui.reveal.contains("folder-factor");
            factor.disabled = ui.submitting;
            parts.push(factor.build(tk));
        }
        if ui.import_key || ui.import_recovery || ui.key_interrupted || ui.finish_error.is_some() {
            parts.push(row().child(factor_switch(tk, ui, "onb-folder-method", ui.submitting)));
        }
    }

    f::step_page(
        tk,
        &t("onboarding:security.title"),
        None,
        form_body(parts, tk),
    )
}

fn factor_switch(tk: &Tk, ui: &super::Ui, id: &'static str, busy: bool) -> El {
    let (label, key, recovery) =
        crate::app::next_factor(ui.import_key, ui.import_recovery, ui.key_interrupted);
    let switch = button(tk, id, Variant::Link, Size::Sm, None, &t(label), !busy).on_press(
        move |a: &mut App| {
            a.onboarding.import_key = key;
            a.onboarding.import_recovery = recovery;
            a.onboarding.clear_import_factor();
            a.onboarding.finish_error = None;
            a.onboarding.import_error = None;
        },
    );
    if ui.rotating && ui.import_key && !ui.import_recovery {
        col().child(switch).child(
            button(
                tk,
                "on-key-previous",
                Variant::Link,
                Size::Sm,
                None,
                &t(if ui.previous_registration {
                    "settings:fido.proposed"
                } else {
                    "settings:fido.previous"
                }),
                !busy,
            )
            .on_press(|a: &mut App| {
                a.onboarding.previous_registration = !a.onboarding.previous_registration;
                a.onboarding.clear_import_factor();
            }),
        )
    } else {
        switch
    }
}

// ---- Review ------------------------------------------------------------------------------------

struct ReviewRow {
    area: &'static str,
    value: String,
    address: Option<String>,
    note: Option<String>,
    step: usize,
}

fn review_rows(app: &App) -> Vec<ReviewRow> {
    let form = &app.onboarding.form;
    let defaults = app.onboarding.defaults.as_deref().unwrap_or_default();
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
    let managed = super::node::selected(form);
    let kept_servers = form.folder.has_books() && form.backend_mode == Some(BackendMode::Default);
    let sync_value = match form.backend_mode {
        _ if kept_servers => t("onboarding:review.sync.valueKept"),
        _ if managed => t(if app.onboarding.node.pruned {
            "onboarding:node.pruned"
        } else {
            "onboarding:node.archive"
        }),
        Some(BackendMode::Skip) => t("onboarding:review.sync.valueManual"),
        Some(BackendMode::Default) if !form.connections_complete() => {
            t("onboarding:connections.default.choose")
        }
        Some(BackendMode::Default) => form.chosen_server().map_or_else(
            || t("onboarding:connections.default.pairOption"),
            public_server_label,
        ),
        Some(BackendMode::Custom) => {
            let name = form.backend_name.text.trim();
            let protocol = form.backend_kind.label();
            let display = if name.is_empty()
                || name == protocol
                || (form.external_core() && crate::core_rpc::base_name(name) == "Bitcoin Core")
            {
                protocol.to_owned()
            } else {
                format!("{name} · {protocol}")
            };
            if form.external_core() {
                crate::core_rpc::label(&display, false)
            } else {
                display
            }
        }
        None => t("onboarding:sync.title"),
    };
    // Only the chosen public hosts belong under the operator's name. Other
    // configured servers can coexist with these in the local defaults.
    let sync_address = if managed {
        Some(app.onboarding.node.peers())
    } else if public_server_fields(&app.onboarding) && form.connections_complete() {
        let hosts = form
            .built_in_rows(defaults)
            .iter()
            .filter(|b| match form.chosen_server() {
                Some(p) => b.name == p.id,
                None => matches!(b.name.as_str(), "mempool" | "fulcrum"),
            })
            .map(|b| m::endpoint_host(&b.url))
            .filter(|host| !host.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        (!hosts.is_empty()).then_some(hosts)
    } else {
        (form.backend_mode == Some(BackendMode::Custom) && !custom_endpoint.is_empty())
            .then(|| custom_endpoint.clone())
    };
    let sync_note = match form.backend_mode {
        Some(BackendMode::Skip) => Some(t(if form.folder.has_books() {
            "onboarding:connections.skip.descriptionExisting"
        } else {
            "onboarding:connections.skip.description"
        })),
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
        Some(BackendMode::Default) => Some(t(
            if sync_address.is_none() && app.onboarding.defaults_ticket.is_some() {
                "onboarding:review.sync.noteDefaultLoading"
            } else {
                "onboarding:review.sync.noteDefault"
            },
        )),
        Some(BackendMode::Custom) if form.use_proxy => {
            Some(t("onboarding:review.sync.noteCustomProxy"))
        }
        _ => None,
    };
    let sync_note = if form.external_core() {
        let next = t(if app.onboarding.test == Test::Ok {
            "onboarding:connections.rpcVerified"
        } else if app.onboarding.previous_locked {
            "onboarding:connections.testAfterSetup"
        } else {
            "onboarding:connections.rpcOffline"
        });
        let next = if let Some(p) = &app.onboarding.core_health {
            crate::core_status::snapshot_note(p)
        } else {
            next
        };
        Some(match sync_note {
            Some(note) => format!("{note} {next}"),
            None => next,
        })
    } else {
        sync_note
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
            ("profile", m::or(form.profile.text.trim(), "Private")),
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
    // The passphrase warning was given (and acknowledged) on Security: not again here.
    let storage_note = if form.folder.keeps_storage() {
        Some(t("onboarding:review.storage.noteExisting"))
    } else if enc && crate::settings::security::touch_id_supported() {
        Some(tr(
            "onboarding:review.storage.noteEncrypted",
            &[(
                "touchId",
                &t(if form.enable_touch_id {
                    "onboarding:review.storage.touchIdEnabled"
                } else {
                    "onboarding:review.storage.touchIdNotEnabled"
                }),
            )],
        ))
    } else if enc {
        None
    } else {
        Some(t("onboarding:review.storage.notePlaintext"))
    };
    // Keep the list in setup order.
    let mut rows = vec![
        ReviewRow {
            area: "books",
            value: books,
            address: None,
            note: None,
            step: 0,
        },
        ReviewRow {
            area: "tax",
            value: tax,
            address: None,
            note: tax_note,
            step: 0,
        },
        ReviewRow {
            area: "sync",
            value: sync_value,
            address: sync_address,
            note: sync_note,
            step: 1,
        },
        ReviewRow {
            area: "updates",
            value: t(if updates {
                "onboarding:review.updates.valueEnabled"
            } else {
                "onboarding:review.updates.valueDisabled"
            }),
            address: None,
            note: updates.then(|| t("onboarding:sync.updateChecksDescription")),
            step: 1,
        },
        ReviewRow {
            area: "storage",
            value: t(if enc {
                "onboarding:review.storage.valueEncrypted"
            } else {
                "onboarding:review.storage.valuePlaintext"
            }),
            address: None,
            note: storage_note,
            step: SECURITY_STEP,
        },
    ];
    if encrypting && app.onboarding.can_migrate_credentials {
        rows.push(ReviewRow {
            area: "secrets",
            value: t("onboarding:review.secrets.migrate"),
            address: None,
            note: Some(t("onboarding:security.migrateCredentialsDescription")),
            step: SECURITY_STEP,
        });
    }
    rows
}

/// Keep each privacy note beside its value and change control.
fn review_step(app: &App, tk: &Tk) -> El {
    let i = ink(tk);
    let ui = &app.onboarding;
    let (w, _) = win(app);
    let wide = w >= tk.r(35.);
    // Text sits level with the middle of the 2 rem control at the row's right.
    let lift = tk.r(0.375);
    let mut list = crate::ui::surface(tk).w_full().px(tk.r(1.25)).py(tk.r(0.5));
    for (k, r) in review_rows(app).into_iter().enumerate() {
        let area = t(&format!("onboarding:review.area.{}", r.area));
        let managed = r.area == "sync" && super::node::selected(&ui.form);
        let mut value = col().min_w(0.).grow(1.).shrink().gap(tk.r(0.125));
        if !wide {
            value = value.child(
                text(area.clone())
                    .font(tk.txs(500.))
                    .color(i.ink3)
                    .role("heading")
                    .level(3),
            );
        }
        // A long name or a custom server's address is one unbreakable token: it breaks
        // anywhere rather than run past the column.
        let unprotected = r.area == "storage" && !ui.form.folder.encrypted(ui.form.db_mode);
        value = value.child(
            text(r.value)
                .font(tk.tsm(500.))
                .color(if unprotected { tk.warn.text } else { i.ink })
                .wrap_anywhere(),
        );
        if let Some(a) = r.address {
            value = value.child(
                text(a)
                    .font(tk.txs(400.).mono().lh(tk.r(1.125)))
                    .color(i.ink2)
                    .wrap_anywhere(),
            );
        }
        // The node's live state under what it is: "Full archive", then "Validating blocks · 37%".
        if managed {
            value = value.child(
                text(super::node::status(&ui.node))
                    .font(tk.tsm(400.))
                    .color(if super::node::running(&ui.node) {
                        tk.good.text
                    } else {
                        tk.warn.text
                    })
                    .wrap(),
            );
        }
        if let Some(n) = r.note {
            value = value.child(
                text(n)
                    .font(tk.txs(400.).lh(tk.r(1.125)))
                    .color(i.ink3)
                    .wrap(),
            );
        }
        let control = match r.area {
            "updates" => crate::settings::controls::switch(
                tk,
                "onb-change-updates",
                ui.form.update_checks && ui.form.backend_mode != Some(BackendMode::Skip),
                &t("onboarding:sync.updateChecks"),
                !ui.submitting && ui.form.backend_mode != Some(BackendMode::Skip),
                |a, on| a.onboarding.form.update_checks = on,
            ),
            "secrets" => crate::settings::controls::switch(
                tk,
                "onb-change-secrets",
                ui.form.migrate_credentials,
                &t("onboarding:security.migrateCredentials"),
                !ui.submitting,
                |a, on| a.onboarding.form.migrate_credentials = on,
            ),
            _ => {
                let label = t(if managed {
                    "onboarding:node.controls"
                } else {
                    "onboarding:review.change"
                });
                button(
                    tk,
                    format!("onb-change-{}", r.area),
                    Variant::Link,
                    Size::Sm,
                    None,
                    &label,
                    !ui.submitting,
                )
                .label(if managed {
                    label.clone()
                } else {
                    tr("onboarding:review.changeArea", &[("area", &area)])
                })
                .on_press(move |a: &mut App| super::jump(a, r.step))
            }
        };
        let mut item = row()
            .w_full()
            .gap(tk.r(0.875))
            .py(tk.r(0.625))
            .role("group")
            .label(area.clone());
        if k > 0 {
            item = item.border_sides([1.0, 0.0, 0.0, 0.0], tk.border.alpha(tk.border.a * 0.6));
        }
        if wide {
            item = item.child(
                col().w(tk.r(5.5)).pt(lift).child(
                    text(area)
                        .font(tk.tsm(400.))
                        .color(i.ink3)
                        .role("heading")
                        .level(3),
                ),
            );
        }
        item = item.child(value.pt(if wide { lift } else { 0. }));
        item = item.child(row().h(tk.r(2.0)).center_y().child(control));
        list = list.child(item);
    }
    f::step_page(tk, &t("onboarding:review.title"), None, list)
}

// ---- Opened folder (`ImportProjectPanel`) -------------------------------------------------------

fn import_panel(app: &App, tk: &Tk, panel_h: f32) -> El {
    let ui = &app.onboarding;
    let Some(sel) = ui.import_selection.as_ref() else {
        return el();
    };
    let snapshot = ui.import_snapshot.as_ref();
    let needs_pass = ui.needs_import_passphrase();
    let count: usize = snapshot
        .and_then(|s| s["workspaces"].as_array())
        .map(|w| {
            w.iter()
                .map(|w| w["profiles"].as_array().map_or(0, Vec::len))
                .sum()
        })
        .unwrap_or(0);
    let name = std::path::Path::new(&sel.state_root)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&sel.state_root);
    let status = t(if sel.encrypted {
        "onboarding:import.encrypted"
    } else {
        "onboarding:import.plaintext"
    });
    let expanded = ui.import_path_visible;
    let folder = row()
        .key("onb-import-path")
        .role("button")
        .label(format!(
            "{} · {name} · {status}",
            t("onboarding:import.selectedBooks")
        ))
        .expanded(expanded)
        .focusable(true)
        .on_press(|a: &mut App| {
            a.onboarding.import_path_visible = !a.onboarding.import_path_visible
        })
        .max_w(if needs_pass { 320. } else { 420. })
        .center_y()
        .gap(tk.r(0.625))
        .px(tk.r(0.5))
        .py(tk.r(0.25))
        .radius(tk.r(0.5))
        .hover(tk.fg.alpha(0.06))
        .child(
            ic(
                crate::shell::books::folder(sel.encrypted),
                tk.r(1.25),
                tk.muted_fg,
            )
            .role("img")
            .label(status.clone())
            .help(status),
        )
        .child(
            revealed(name.to_owned(), Cut::Middle)
                .font(rune::TextStyle::new(tk.r(1.5), 600.).lh(tk.r(2.0)))
                .color(tk.fg)
                .shrink()
                .min_w(0.),
        )
        .child(motion::turn(
            ic(&I::CHEVRON_DOWN, tk.r(1.), tk.muted_fg),
            expanded,
        ));
    let mut identity = col().w_full().items_center().gap(tk.r(0.5)).child(folder);
    if expanded {
        identity = identity.child(
            text(sel.state_root.clone())
                .key("onb-folder-path")
                .transition(motion::disclose())
                .font(tk.txs(400.).mono().lh(tk.r(1.125)))
                .align(rune::Align::Center)
                .color(tk.muted_fg)
                .wrap_anywhere()
                .w_full(),
        );
    }
    if count > 0 {
        identity = identity.child(
            text(tc("onboarding:import.bookCount", count, &[]))
                .font(tk.txs(400.))
                .color(tk.muted_fg),
        );
    }
    let mut content = col()
        .w_full()
        .items_center()
        .gap(tk.r(1.25))
        .px(if needs_pass { 40. } else { 28. })
        .pt(tk.r(1.75))
        .pb(tk.r(1.5))
        .child(identity);
    if needs_pass {
        let busy = ui.loading_profiles || ui.importing || app.switching();
        let mut k = form_kit(tk);
        k.c.text_faint = tk.muted_fg;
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
            .placeholder(t("onboarding:import.passphraseLabel"))
            .height(tk.r(2.75))
            .leading_icon(&I::LOCK_KEYHOLE)
            .leading_icon_size(tk.r(1.0))
            .width(None)
            .text_style(tk.tsm(400.0))
            .secure()
            .revealed(revealed)
            .disabled(busy)
            .trailing(row().center_y().pr(tk.r(0.375)).child(reveal))
            .on_edit(|a: &mut App| &mut a.onboarding.import_pass)
            .on_change(|a: &mut App, _tx: &mut rune::Tx| {
                a.onboarding.open_error = None;
                a.onboarding.import_error = None;
            })
            .on_submit(|a: &mut App, _tx: &mut rune::Tx| super::submit_import_pass(a))
            .build(&k)
            .key("import-passphrase");
        let mut fields = col()
            .key("onb-import-credentials")
            .transition(rune::Transition::none())
            .mount_whole()
            .w_full()
            .gap(tk.r(0.75))
            .child(field(tk, input).w_full());
        if cfg!(windows) && ui.import_key && !ui.import_recovery {
            fields = fields.child(crate::settings::controls::muted(
                tk,
                t("settings:fido.windowsPrompt"),
            ));
        } else if ui.import_key || ui.import_recovery {
            let label = t(if ui.import_recovery {
                "settings:fido.recovery"
            } else {
                "settings:fido.pin"
            });
            let factor = TextInput::new(&ui.import_factor)
                .label(label.clone())
                .placeholder(label)
                .width(None)
                .height(tk.r(2.75))
                .text_style(tk.tsm(400.0))
                .secure()
                .disabled(busy)
                .on_edit(|a: &mut App| &mut a.onboarding.import_factor)
                .on_submit(|a: &mut App, _tx: &mut rune::Tx| super::submit_import_pass(a))
                .build(&k)
                .key("import-key-factor");
            fields = fields.child(field(tk, factor).w_full());
        }
        let can = !ui.import_pass.text.is_empty() && !busy && !ui.missing_factor();
        let mut unlock = button_trailing(
            tk,
            "onb-import-unlock",
            Variant::Default,
            Size::Lg,
            None,
            &t("onboarding:import.unlock"),
            &I::ARROW_RIGHT,
            can,
        )
        .w_full();
        if can {
            unlock = unlock.on_press(super::submit_import_pass);
        }
        fields = fields.child(unlock);
        if ui.import_key || ui.import_recovery || ui.key_interrupted || ui.import_error.is_some() {
            fields = fields.child(factor_switch(tk, ui, "onb-import-method", busy));
        }
        content = content.child(fields);
    } else {
        content = content.child(profile_list(app, tk, count));
    }
    if let Some(e) = ui.open_error.as_ref().or(ui.import_error.as_ref()) {
        content = content.child(
            text(e.clone())
                .role("alert")
                .label(e.clone())
                .font(tk.tsm(400.))
                .color(tk.destructive)
                .align(rune::Align::Center)
                .wrap_anywhere()
                .w_full(),
        );
    }
    let back_enabled =
        !ui.loading_profiles && ui.opening_profile.is_none() && !ui.importing && !app.switching();
    let back_label = t("onboarding:import.backToSetup");
    let mut back = button(
        tk,
        "onb-import-back",
        Variant::Link,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &back_label,
        back_enabled,
    );
    if back_enabled {
        back = back.on_press(super::cancel_import);
    }
    let mut choose = button(
        tk,
        "onb-import-change",
        Variant::Link,
        Size::Sm,
        Some(&I::FOLDER_OPEN),
        &t("onboarding:import.changeFolder"),
        back_enabled,
    );
    if back_enabled {
        choose = choose.on_press(super::begin_import);
    }
    let tray = row()
        .w_full()
        .flex_wrap()
        .center_y()
        .justify_between()
        .px(tk.r(1.0))
        .py(tk.r(0.5))
        .fill(tk.fg.alpha(if tk.dark { 0.03 } else { 0.025 }))
        .border_sides([1., 0., 0., 0.], tk.border.alpha(tk.border.a * 0.7))
        .border_layout()
        .child(back)
        .child(choose);
    let card = crate::art::glass(
        tk,
        col()
            .key("onb-import")
            .role("group")
            .label(t("onboarding:import.title"))
            .w_full()
            .max_w(if needs_pass { 400. } else { 520. })
            .radius(tk.r(1.0)),
        "#101010",
        0.74,
    )
    .clip_rounded(tk.r(1.0))
    .child(content)
    .child(tray);
    col()
        .w_full()
        .min_h(panel_h)
        .center()
        .gap(tk.r(1.75).clamp(24., 32.))
        .padding(tk.r(1.5))
        .child(crate::shell::wordmark::wordmark(
            crate::shell::overlays::LOCK_MARK_CELL,
            tk.fg,
            false,
        ))
        .child(card)
}

fn profile_list(app: &App, tk: &Tk, count: usize) -> El {
    let ui = &app.onboarding;
    let surface = || {
        col()
            .w_full()
            .radius(tk.r(0.75))
            .border(1.0, tk.border.alpha(tk.border.a * 0.7))
            .fill(tk.card)
    };
    if ui.loading_profiles || ui.importing || app.switching() {
        return surface().px(tk.r(1.0)).py(tk.r(2.0)).items_center().child(
            text(t("onboarding:import.loading"))
                .font(tk.tsm(500.0))
                .color(tk.fg),
        );
    }
    if ui.import_snapshot.is_none() && ui.import_error.is_some() {
        if !ui.import_unlocked {
            return el();
        }
        return row().child(
            button(
                tk,
                "onb-import-retry",
                Variant::Outline,
                Size::Sm,
                None,
                &t("onboarding:import.retryList"),
                true,
            )
            .on_press(super::refresh_import_profiles),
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
    let mut panel = col().w_full().gap(tk.r(0.75));
    let query = ui.import_query.text.trim().to_lowercase();
    if count >= 5 || !query.is_empty() {
        let label = t("onboarding:import.search");
        let mut input = TextInput::new(&ui.import_query)
            .label(label.clone())
            .placeholder(label)
            .leading_icon(&I::SEARCH)
            .height(tk.r(2.25))
            .width(None);
        if !ui.import_query.text.is_empty() {
            input = input.clear_button();
        }
        let input = input
            .on_edit(|a: &mut App| &mut a.onboarding.import_query)
            .on_change(|_: &mut App, tx: &mut rune::Tx| {
                tx.scroll_to_instant("onb-import-books", 0., 0.)
            })
            .build(&form_kit(tk))
            .key("onb-import-search");
        panel = panel.child(field(tk, input).w_full());
    }
    let mut list = col()
        .key("onb-import-books")
        .w_full()
        .max_h(tk.r(21.))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    // Keep the search field under the pointer as results narrow or disappear.
    if count >= 5 {
        panel = panel.min_h(tk.r(24.));
    }
    let groups = workspaces.len() > 1;
    let busy = ui.opening_profile.is_some();
    let mut shown = 0;
    for mut w in workspaces {
        // A row needs its own profile and group metadata, never every sibling.
        let profiles = w.get_mut("profiles").map(Value::take).unwrap_or_default();
        let group = w["name"].as_str().unwrap_or_default();
        let show_group = group.to_lowercase().contains(&query);
        let mut first = true;
        for p in profiles.as_array().into_iter().flatten() {
            let name = p["name"].as_str().unwrap_or_default();
            if !show_group && !name.to_lowercase().contains(&query) {
                continue;
            }
            if groups && first {
                list = list.child(
                    revealed(group.to_owned(), Cut::Middle)
                        .font(tk.txs(500.))
                        .color(tk.muted_fg)
                        .role("heading")
                        .level(2)
                        .w_full()
                        .px(tk.r(0.75))
                        .pt(tk.r(0.5))
                        .pb(tk.r(0.25)),
                );
            }
            let id = p["id"].as_str().unwrap_or_default();
            let opening = ui.opening_profile.as_deref() == Some(id);
            let active = p["active"] == true;
            let info = [
                group.to_owned(),
                format!(
                    "{} · {}",
                    w["currency"].as_str().unwrap_or_default(),
                    w["jurisdiction"].as_str().unwrap_or_default()
                )
                .to_uppercase(),
                p["taxPolicy"].as_str().unwrap_or_default().to_owned(),
                tc(
                    "onboarding:import.accounts",
                    p["accounts"].as_u64().unwrap_or_default() as usize,
                    &[],
                ),
                tc(
                    "onboarding:import.wallets",
                    p["wallets"].as_u64().unwrap_or_default() as usize,
                    &[],
                ),
            ]
            .join(" · ");
            let mut glyph = ic(
                &I::BOOK_OPEN,
                tk.r(1.125),
                if active { tk.chart_btc } else { tk.muted_fg },
            );
            if active {
                glyph = glyph.role("img").label(t("onboarding:import.active"));
            }
            let mut item = row()
                .key(format!("onb-import-book-{id}"))
                .w_full()
                .min_h(tk.r(3.25))
                .px(tk.r(0.75))
                .py(tk.r(0.75))
                .gap(tk.r(0.875))
                .center_y()
                .radius(tk.r(0.5))
                .hover(tk.fg.alpha(0.06))
                .role("button")
                .label(name.to_owned())
                .help(info)
                .focusable(!busy)
                .disabled(busy)
                .child(glyph)
                .child(
                    text(name.to_owned())
                        .font(tk.tsm(500.).lh(tk.r(1.25)))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .grow(1.)
                        .min_w(0.),
                )
                .child(if opening {
                    text(t("onboarding:import.opening"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                } else {
                    ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg)
                });
            if !busy {
                let (wv, pv) = (w.clone(), p.clone());
                item = item
                    .on_press(move |a: &mut App| super::open_profile(a, wv.clone(), pv.clone()));
            }
            if !first {
                list = list.child(
                    el().w_full()
                        .h(1.)
                        .fill(tk.border.alpha(tk.border.a * 0.65)),
                );
            }
            list = list.child(item);
            first = false;
            shown += 1;
        }
    }
    if shown == 0 {
        return panel.child(
            text(t(if query.is_empty() {
                "onboarding:import.empty"
            } else {
                "onboarding:import.noMatches"
            }))
            .font(tk.tsm(400.))
            .color(tk.muted_fg)
            .wrap(),
        );
    }
    panel.child(list)
}

#[cfg(test)]
#[test]
fn review_distinguishes_protocols_even_for_the_same_operator() {
    let mut app = crate::app::tests::quiet_app();
    let sync = |app: &App| {
        review_rows(app)
            .into_iter()
            .find(|r| r.area == "sync")
            .unwrap()
            .value
    };
    app.onboarding.form.backend_mode = Some(BackendMode::Default);
    app.onboarding.form.public_server = Some("electrum-blockstream");
    assert_eq!(sync(&app), "Blockstream · Electrum");
    app.onboarding.form.public_server = Some("esplora-blockstream");
    assert_eq!(sync(&app), "Blockstream · Esplora");
    app.onboarding.form.backend_mode = Some(BackendMode::Custom);
    app.onboarding.form.backend_name = rune::TextEdit::new("My node");
    for kind in BackendKind::ALL {
        app.onboarding.form.backend_kind = kind;
        let expected = format!("My node · {}", kind.label());
        if kind == BackendKind::BitcoinRpc {
            assert_eq!(sync(&app), crate::core_rpc::label(&expected, false));
        } else {
            assert_eq!(sync(&app), expected);
        }
    }
}

#[cfg(test)]
#[test]
fn review_shows_only_the_selected_public_hosts() {
    let mut app = crate::app::tests::quiet_app();
    app.onboarding.defaults = Some(vec![
        BackendRow {
            name: "fulcrum".into(),
            kind: "electrum".into(),
            url: "ssl://index.example:50002".into(),
        },
        BackendRow {
            name: "mempool".into(),
            kind: "esplora".into(),
            url: "https://explorer.example/api".into(),
        },
        BackendRow {
            name: "extra".into(),
            kind: "esplora".into(),
            url: "https://extra.example/".into(),
        },
    ]);
    let address = |app: &App| {
        review_rows(app)
            .into_iter()
            .find(|r| r.area == "sync")
            .unwrap()
            .address
    };
    app.onboarding.form.backend_mode = Some(BackendMode::Default);
    assert_eq!(address(&app), None);
    app.onboarding.form.public_server = Some(m::AUSTRIA_PAIR);
    assert_eq!(
        address(&app).as_deref(),
        Some("index.example:50002\nexplorer.example")
    );
    app.onboarding.form.public_server = Some("electrum-blockstream");
    assert_eq!(
        address(&app).as_deref(),
        Some("electrum.blockstream.info:50002")
    );
    app.onboarding.form.backend_mode = Some(BackendMode::Skip);
    assert_eq!(address(&app), None);
    app.onboarding.form.backend_mode = Some(BackendMode::Default);
    app.onboarding.form.folder = Folder::Known {
        books: true,
        encrypted: false,
    };
    assert_eq!(address(&app), None);
}
