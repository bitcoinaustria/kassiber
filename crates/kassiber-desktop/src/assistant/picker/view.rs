//! What the picker draws: the trigger (ProviderModelPicker + ComposerControl), the popover with
//! the provider rail (ModelPickerSidebar), search and model rows
//! (ModelPickerContent, ModelListRow), the reasoning column and the footer with speed and the
//! permission-mode menu (ComposerModelTraits), and the provider marks (ProviderGlyph).

use rune::{
    Color, Cx, El, Icon, Key, KeyEvent, Side, Tx, col, el, icon, oklch, row, text, text_input,
};

use super::brands as B;
use super::data::{self, ModelRow};
use super::strings;
use super::{
    Focus, View, active_view, effort_options, effort_shown, groups, highlighted, items, providers,
    searching, selected,
};
use crate::app::App;
use crate::assistant::PermissionMode;
use crate::assistant::model::Provider;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::popup::TriggerExt;
use crate::ui::{Cut, ic, oneline};

static STAR_FILLED: Icon = Icon {
    name: "kb-star-filled",
    view: 24.0,
    body: r##"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"##,
};

static ZAP_FILLED: Icon = Icon {
    name: "kb-zap-filled",
    view: 24.0,
    body: r##"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"##,
};

// Tailwind v4 amber: the star, Fast, Full access and a failed check's warning.
fn amber(shade: u16) -> Color {
    match shade {
        400 => oklch(0.828, 0.189, 84.429),
        500 => oklch(0.769, 0.188, 70.08),
        600 => oklch(0.666, 0.179, 58.318),
        _ => oklch(0.555, 0.163, 48.998),
    }
}

/// `ProviderGlyph`: the provider's brand mark, else its initials. No status dot: where prompts
/// go is shown below the list, and only a failed check marks the rail.
pub fn provider_glyph(tk: &Tk, p: &Provider, size: f32) -> El {
    let inner = brand_mark(tk, data::icon_key(p), size).unwrap_or_else(|| {
        let s = (size * 0.5).max(tk.r(0.5));
        text(data::initials(&p.label()))
            .font(rune::TextStyle::new(s, 600.0).lh(s).tracking(-0.025 * s))
            .color(tk.fg.alpha(0.8))
    });
    row().size(size, size).center().child(inner).a11y_hidden()
}

/// The vendor mark for an [`data::icon_key`], or `None` when the provider has none.
pub fn brand_mark(tk: &Tk, key: Option<&str>, size: f32) -> Option<El> {
    let ink = if tk.dark { Color::WHITE } else { Color::BLACK };
    match key {
        Some("codex") => Some(icon(&B::OPENAI, size).color(ink)),
        Some("claude") => Some(icon(&B::CLAUDE, size)),
        Some("opencode") => Some(icon(
            if tk.dark {
                &B::OPENCODE_DARK
            } else {
                &B::OPENCODE_LIGHT
            },
            size,
        )),
        Some("copilot") => Some(icon(&B::GITHUB, size).color(ink)),
        Some("ollama") => {
            Some(icon(&B::OLLAMA, size).color(if size <= tk.r(1.) { tk.muted_fg } else { tk.fg }))
        }
        Some("omlx") => Some(icon(&B::OMLX, size).color(ink)),
        Some("maple") => Some(icon(&B::MAPLE, size).color(ink)),
        _ => None,
    }
}

/// `formatShortcut`: `⌘1` on macOS, `Ctrl+1` elsewhere.
fn shortcut(keys: &[&str]) -> String {
    let mac = cfg!(target_os = "macos");
    let parts: Vec<String> = keys
        .iter()
        .map(|k| match (*k, mac) {
            ("mod", true) => "⌘".into(),
            ("mod", false) => "Ctrl".into(),
            ("shift", true) => "⇧".into(),
            ("shift", false) => "Shift".into(),
            (k, _) => k.to_uppercase(),
        })
        .collect();
    if mac { parts.concat() } else { parts.join("+") }
}

fn permission_icon(m: PermissionMode) -> &'static Icon {
    match m {
        PermissionMode::Approval => &I::LOCK,
        PermissionMode::Auto => &I::SHIELD,
        PermissionMode::FullAccess => &I::SHIELD_OFF,
    }
}

/// The selected model's provider and listed row (its display name, else its id).
fn selection_row(app: &App) -> Option<(Provider, ModelRow)> {
    let (sp, sm) = app.assistant.selection.as_ref()?;
    let g = groups(app);
    let grp = g.into_iter().find(|g| g.provider.name == *sp)?;
    let row = grp.model(sm);
    Some((grp.provider, row))
}

// ---- Trigger -----------------------------------------------------------------------------------

/// In the composer the provider mark already identifies Claude. The full
/// catalog label stays in the list, hover disclosure and accessible name.
fn compact_name<'a>(provider: &Provider, id: &str, name: &'a str) -> &'a str {
    if data::native_runtime(&provider.base_url) == Some("claude") && id != "default" {
        name.strip_prefix("Claude ")
            .filter(|s| !s.is_empty())
            .unwrap_or(name)
    } else {
        name
    }
}

/// The quiet trigger (`ComposerControl`: `h-7 rounded-lg px-2 gap-1.5 text-sm font-medium`).
pub fn trigger(app: &App, tk: &Tk, host: &'static str) -> El {
    let a = &app.assistant;
    let open = a.picker.open == Some(host);
    let provs = providers(app);
    let current = a
        .selection
        .as_ref()
        .and_then(|(p, _)| provs.iter().find(|r| r.name == *p).cloned());
    let row_sel = selection_row(app);
    let (label, model) = match &a.selection {
        Some((p, m)) => {
            let pl = current
                .as_ref()
                .map(|c| c.label())
                .unwrap_or_else(|| p.clone());
            let ml = row_sel
                .as_ref()
                .and_then(|(_, r)| r.display_name.clone())
                .unwrap_or_else(|| m.clone());
            let short = current
                .as_ref()
                .map_or(ml.as_str(), |p| compact_name(p, m, &ml));
            (format!("{pl} · {ml}"), short.to_owned())
        }
        None if a.providers.ready().is_some_and(|_| provs.is_empty()) => {
            let label = t("assistant:modelPicker.noProviderConfigured");
            (label.clone(), label)
        }
        None => {
            let label = t("assistant:modelPicker.selectAModel");
            (label.clone(), label)
        }
    };
    // Where prompts go, in words (the model's own route when it differs from its provider's).
    let posture_hint = current.as_ref().map(|c| {
        strings::disclosure(
            &row_sel
                .as_ref()
                .and_then(|(_, r)| data::model_where(c, r))
                .unwrap_or_else(|| data::where_prompts_go(c)),
        )
    });
    let show_effort = effort_shown(app);
    let effort_label = (show_effort && a.effort != "auto")
        .then(|| t(&format!("assistant:composer.effort.{}", a.effort)));
    let fast_on = a.fast_mode && super::fast_supported(app);
    let detail: Vec<String> = [
        effort_label
            .as_ref()
            .map(|e| format!("{}: {e}", t("assistant:composer.reasoningEffort"))),
        fast_on.then(|| t("assistant:composer.fastMode.fast")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let detail = detail.join(", ");
    let mut aria = format!("{}: {label}", t("assistant:modelPicker.models"));
    if let Some(h) = &posture_hint {
        aria.push_str(&format!(" ({h})"));
    }
    if !detail.is_empty() {
        aria.push_str(&format!(", {detail}"));
    }
    let mut tip = label.clone();
    if let Some(h) = &posture_hint {
        tip.push_str(&format!(" · {h}"));
    }
    if !detail.is_empty() {
        tip.push_str(&format!(" · {detail}"));
    }
    tip.push_str(&format!("  {}", shortcut(&["mod", "shift", "m"])));
    if show_effort {
        tip.push_str(&format!(
            "  {} {}",
            t("assistant:composer.reasoning"),
            shortcut(&["mod", "shift", "k"])
        ));
    }
    let ink = if open { tk.fg } else { tk.muted_fg };
    // The provider mark identifies the route. Keep its full name and disclosure
    // in the tooltip and accessible label, even when the model name is cut.
    let h = tk.r(1.75);
    let mut r = button::sized_surface(
        tk,
        row()
            .key(format!("asst-picker-{host}"))
            .h(h)
            .px(tk.r(0.5))
            .gap(tk.r(0.375))
            .center_y()
            .min_w(0.0)
            .shrink(),
        Variant::Ghost,
        h,
    );
    if open {
        r = r.fill(button::soft_fill(tk));
    }
    r = r
        .role("button")
        .label(aria)
        .help(tip)
        .expanded(open)
        .focusable(true)
        .on_press(move |s: &mut App| super::toggle(s, host));
    if let Some(c) = &current {
        r = r.child(provider_glyph(tk, c, tk.r(1.0)));
    }
    r = r.child(
        oneline::line(model, Cut::End)
            .max_w(tk.r(14.0))
            .font(tk.tsm(500.0))
            .color(ink),
    );
    if let Some(e) = effort_label {
        r = r.child(
            oneline::line(e, Cut::End)
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .max_w(tk.r(6.0)),
        );
    }
    if fast_on {
        r = r.child(ic(&ZAP_FILLED, tk.r(0.875), amber(500)));
    }
    r
}

// ---- Popover -----------------------------------------------------------------------------------

/// The rail's width and its buttons.
fn rail_w(tk: &Tk) -> f32 {
    tk.r(2.75)
}

/// What the window leaves for the picker's body above (or, flipped, below) its trigger.
fn body_height(cx: &Cx<App>, tk: &Tk, host: &str) -> f32 {
    let want = tk.r(21.625);
    let floor = tk.r(12.0);
    let win_h = cx.layout_size("sh-root").map(|[_, h]| h).unwrap_or(0.0);
    let Some((top, h)) = cx.window_layout_with(&format!("asst-picker-{host}"), |r| {
        ((r[1] / 4.0).round() * 4.0, (r[3] / 4.0).round() * 4.0)
    }) else {
        return want;
    };
    if win_h <= 0.0 {
        return want;
    }
    // The footer, the search row, the anchor gap and a margin from the window's edge.
    let chrome = tk.r(2.75) + 4.0 + tk.r(0.75);
    let above = top - crate::shell::window_top_inset() - chrome;
    let below = win_h - (top + h) - chrome;
    above.max(below).clamp(floor, want)
}

pub fn popover(app: &App, cx: &mut Cx<App>, tk: &Tk, host: &'static str, layer: &mut Vec<El>) {
    let window = cx
        .layout_size("sh-root")
        .map(|[w, _]| w)
        .unwrap_or(app.shell.window_w);
    let effort = effort_shown(app);
    let want = tk.r(34.5);
    let w = if window > 0.0 {
        want.min(window - tk.r(2.0))
    } else {
        want
    };
    let g = groups(app);
    let list_items = items(app, &g);
    let mut body = row().w_full().h(body_height(cx, tk, host));
    if !searching(app) {
        body = body.child(rail(app, tk, &g));
    }
    body = body.child(content(app, tk, &g, &list_items));
    if effort || (app.assistant.selection.is_some() && w >= tk.r(32.0)) {
        body = body.child(effort_column(app, tk, effort));
    }
    let panel = col()
        .key(format!("asst-pick-pop-{host}"))
        .w(w)
        .role("dialog")
        .label(t("assistant:modelPicker.models"))
        .child(body)
        .child(footer(app, tk, host));
    let surface = crate::shell::glass(tk, panel)
        .radius(tk.r(0.5))
        .clip_rounded(tk.r(0.5))
        .modal(true, super::close)
        .focus_return(format!("asst-picker-{host}"));
    layer.push(rune_kit::scrim(
        format!("asst-pick-scrim-{host}"),
        super::close,
    ));
    // The composer picker opens from the trigger edge without sliding.
    // Rune's spring duration is a period. With its smoothstep fade, this
    // tracks the 150 ms CSS transition sampled at 60 Hz.
    let motion = rune::Spring::new(0.19, 0.);
    let mut transition = rune::Transition::scale_anchor(0.98, rune::Vec2::new(1., 1.))
        .springs(rune::SpringPair::new(motion, motion));
    transition.insertion.opacity_window = (0.04, 1.);
    layer.push(
        rune_kit::popover::anchored(
            &tk.kit(),
            surface,
            &format!("asst-picker-{host}"),
            rune_kit::Placement::TopEnd,
            4.,
        )
        .transition(transition),
    );
}

fn hairline(tk: &Tk) -> Color {
    tk.border.alpha(tk.border.a * 0.7)
}

fn warn_ink(tk: &Tk) -> Color {
    if tk.dark { amber(400) } else { amber(600) }
}

/// The rail: Favorites, a rule, then one mark per provider. A bar marks the active view and
/// a provider whose last check failed carries a small warning glyph. Up and
/// Down switch the view, Right goes to the search field.
fn rail(app: &App, tk: &Tk, groups: &[super::Group]) -> El {
    let active = active_view(app, groups).key();
    let s = &app.assistant.picker;
    let btn = tk.r(2.25);
    /// (view, label, where its prompts go, warning, glyph).
    type Tab = (View, String, Option<String>, Option<String>, El);
    let mut views: Vec<Tab> = vec![(
        View::Favorites,
        t("assistant:modelPicker.favorites"),
        None,
        None,
        el(),
    )];
    for g in groups {
        let p = &g.provider;
        let warning = super::provider_warning(app, p).map(|_| strings::check_failed());
        views.push((
            View::Provider(p.name.clone()),
            p.label(),
            Some(strings::disclosure(&data::where_prompts_go(p))),
            warning,
            provider_glyph(tk, p, tk.r(1.25)),
        ));
    }
    let mut list = col().w_full().items_center().py(tk.r(0.25)).gap(tk.r(0.25));
    for (i, (v, name, disclosure, warning, mark)) in views.into_iter().enumerate() {
        let selected = v.key() == active;
        let content = if i == 0 {
            ic(&STAR_FILLED, tk.r(1.125), tk.fg)
        } else {
            mark
        };
        let key = if selected && s.focus == Focus::Rail {
            format!("asst-pick-rail-{i}-g{}", s.focus_gen)
        } else {
            format!("asst-pick-rail-{i}")
        };
        let mut tip = name.clone();
        if let Some(w) = &warning {
            tip.push_str(&format!(" · {w}"));
        }
        let has_warning = warning.is_some();
        let description = [disclosure, warning]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(". ");
        let mut b = row()
            .key(key)
            .size(btn, btn)
            .center()
            .radius(tk.r(0.5))
            .hover(tk.row_hover)
            .focus_highlight(tk.row_hover)
            .role("tab")
            .label(name)
            .help(tip)
            .help_side(Side::Left)
            .checked(selected)
            .focusable(true)
            .focus_selected(selected)
            .on_press(move |a: &mut App| super::select_view(a, v.clone()))
            .on_key(|a: &mut App, ev: &KeyEvent, _: &mut Tx| {
                if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
                    return false;
                }
                match ev.key {
                    Key::Down => super::rail_step(a, 1),
                    Key::Up => super::rail_step(a, -1),
                    Key::Right => super::focus(a, Focus::Search),
                    _ => return false,
                }
                true
            })
            .child(content);
        if !description.is_empty() {
            b = b.description(description);
        }
        if has_warning {
            let d = tk.r(0.875);
            b = b.child(
                row()
                    .absolute(btn - d - 1.0, btn - d - 1.0)
                    .size(d, d)
                    .center()
                    .radius(999.0)
                    .fill(tk.popover)
                    .inert()
                    .a11y_hidden()
                    .child(ic(&I::TRIANGLE_ALERT, tk.r(0.625), warn_ink(tk))),
            );
        }
        if selected {
            b = b.child(
                el().absolute(btn - 3., tk.r(0.5))
                    .size(3., tk.r(1.25))
                    .radius(2.)
                    .fill(tk.ring)
                    .inert()
                    .a11y_hidden(),
            );
        }
        if selected && s.focus == Focus::Rail {
            b = b.autofocus();
        }
        list = list.child(b);
        if i == 0 {
            list = list.child(el().h(1.0).w(tk.r(1.5)).fill(hairline(tk)).a11y_hidden());
        }
    }
    let add = t("assistant:modelPicker.addProvider");
    let add_button = button::icon_button(
        tk,
        "asst-pick-rail-add",
        Variant::Ghost,
        btn,
        &I::PLUS,
        tk.r(1.0),
        add,
    )
    .help_side(Side::Left)
    .on_press(super::add_provider);
    col()
        .key("asst-pick-rail")
        .items_center()
        .w(rail_w(tk))
        .h_full()
        .border_sides([0.0, 1.0, 0.0, 0.0], hairline(tk))
        .border_layout()
        .role("tablist")
        .label(t("assistant:modelPicker.providers"))
        .focus_group()
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
        .child(add_button.mb(tk.r(0.25)))
}

fn check_hint(p: &Provider) -> String {
    if data::native_runtime(&p.base_url) == Some("claude") {
        t("assistant:modelPicker.claudeCheckHint")
    } else {
        tr(
            "assistant:modelPicker.checkModelsHint",
            &[("provider", &p.label())],
        )
    }
}

/// The icon-only **Check models**: the one action that lists a provider's models now
/// (`ai.list_models` with `refresh`, this provider only), never run on its own.
fn check_button(app: &App, tk: &Tk, p: &Provider) -> El {
    let checking = app.assistant.checks.checking.contains(&p.name);
    let label = if checking {
        t("assistant:modelPicker.checkingModels")
    } else {
        t("assistant:modelPicker.checkModels")
    };
    let enabled = !checking && app.assistant.checks.acks.is_empty() && app.prefs.ai_features;
    let glyph = if checking {
        crate::ui::loading(tk.r(0.875), tk.fg)
    } else {
        ic(&I::REFRESH_CW, tk.r(0.875), tk.muted_fg)
    };
    let name = p.name.clone();
    // The shared ghost icon surface; its glyph spins while the check runs, which
    // `button::icon_button` has no busy state for.
    let side = tk.r(1.75);
    let b = button::sized_surface(
        tk,
        row().key("asst-pick-check").size(side, side).center(),
        Variant::Ghost,
        side,
    )
    .role("button")
    .label(label)
    .description(check_hint(p))
    .help(format!(
        "{} · {}",
        t("assistant:modelPicker.checkModels"),
        check_hint(p)
    ))
    .child(glyph);
    if enabled {
        b.focusable(true)
            .on_press(move |s: &mut App| crate::assistant::checks::check_models(s, &name))
    } else {
        b.disabled(true).opacity(if checking { 1.0 } else { 0.5 })
    }
}

/// The small secondary Check models of the empty state.
fn check_button_text(app: &App, tk: &Tk, p: &Provider) -> El {
    let checking = app.assistant.checks.checking.contains(&p.name);
    let label = if checking {
        t("assistant:modelPicker.checkingModels")
    } else {
        t("assistant:modelPicker.checkModels")
    };
    let enabled = !checking && app.assistant.checks.acks.is_empty() && app.prefs.ai_features;
    let name = p.name.clone();
    // Built enabled while checking so the spinner is not dimmed; it is inert all the same.
    let b = button::button_busy(
        tk,
        "asst-pick-check-empty",
        Variant::Outline,
        Size::Xs,
        checking,
        Some(&I::REFRESH_CW),
        &label,
        enabled || checking,
    )
    .help(check_hint(p));
    if enabled {
        b.on_press(move |s: &mut App| crate::assistant::checks::check_models(s, &name))
    } else {
        b.focusable(false).disabled(true)
    }
}

/// Keep the destination and explicit refresh beside the catalog it describes.
/// They stay in view when scrolling, without displacing the first model.
fn provider_info(
    app: &App,
    tk: &Tk,
    view: &View,
    group: Option<&super::Group>,
    model: Option<&ModelRow>,
) -> Option<El> {
    match (view, group) {
        (View::Favorites, _) => Some(
            text(tr(
                "assistant:modelPicker.favoriteShortcutHint",
                &[("shortcut", &shortcut(&["mod", "d"]))],
            ))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
            .padding(tk.r(0.75)),
        ),
        (View::Provider(_), Some(g)) => {
            let p = &g.provider;
            let destination = model
                .and_then(|m| data::model_where(p, m))
                .unwrap_or_else(|| data::where_prompts_go(p));
            let disclosure = strings::disclosure(&destination);
            let source = if data::native_runtime(&p.base_url) == Some("claude") {
                tr("assistant:modelPicker.aliases", &[("provider", &p.label())])
            } else {
                p.label()
            };
            let detail = if data::is_cli(p) {
                t("assistant:modelPicker.cliChatOnly")
            } else {
                p.base_url.clone()
            };
            let mut c = col()
                .key("asst-pick-info")
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.375))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.375))
                        .child(
                            text(format!("{source} · {disclosure}"))
                                .font(tk.txs(400.))
                                .color(tk.muted_fg)
                                .wrap_anywhere()
                                .grow(1.)
                                .min_w(0.)
                                .help(detail),
                        )
                        .child(check_button(app, tk, p)),
                );
            let snap = super::snapshot(app, p);
            let note = |msg: String, ink: Color| {
                row()
                    .w_full()
                    .mt(tk.r(0.375))
                    .gap(tk.r(0.375))
                    .role("status")
                    .child(ic(&I::TRIANGLE_ALERT, tk.r(0.75), ink).mt(tk.r(0.125)))
                    .child(
                        text(msg)
                            .font(tk.t2xs(400.0).lh(tk.r(1.0)))
                            .color(ink)
                            .wrap()
                            .max_lines(2)
                            .grow(1.0)
                            .min_w(0.0),
                    )
            };
            if let Some(e) = crate::assistant::checks::check_error(app, p) {
                c = c.child(note(e.clone(), tk.destructive));
            } else if let Some(sn) = &snap {
                if sn.stale {
                    c = c.child(note(
                        tr(
                            "assistant:modelPicker.staleModels",
                            &[("error", sn.error.as_deref().unwrap_or(""))],
                        ),
                        warn_ink(tk),
                    ));
                } else if let Some(e) = &sn.error {
                    c = c.child(note(e.clone(), tk.destructive));
                }
            }
            Some(c)
        }
        _ => None,
    }
}

/// The list column: search, rows, destination, the usability filter.
fn content(app: &App, tk: &Tk, groups: &[super::Group], list_items: &[super::Item]) -> El {
    let s = &app.assistant.picker;
    let is_search = searching(app);
    let view = active_view(app, groups);
    let group = match &view {
        View::Provider(p) => groups.iter().find(|g| g.provider.name == *p),
        _ => None,
    };
    let hi = highlighted(app, list_items);
    let mut c = col().grow(1.0).min_w(0.0).h_full();
    // The search and effort columns share a baseline and an inset rule.
    let mut input = text_input(&s.query, tk.tsm(400.0).lh(tk.r(1.5)))
        .key(format!(
            "asst-pick-search-{}",
            if s.focus == Focus::Search {
                s.focus_gen
            } else {
                0
            }
        ))
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .h(tk.r(1.5))
        .color(tk.fg)
        .placeholder(
            t("assistant:modelPicker.searchModels"),
            tk.muted_fg.alpha(0.7),
        )
        .caret(tk.fg, tk.primary.alpha(0.3))
        .label(t("assistant:modelPicker.searchModels"))
        .description(tr(
            "assistant:modelPicker.favoriteShortcutHint",
            &[("shortcut", &shortcut(&["mod", "d"]))],
        ))
        .expanded(true)
        .on_edit(|a: &mut App| &mut a.assistant.picker.query)
        .on_input_change(|a: &mut App, _: &mut Tx| a.assistant.picker.highlight = None)
        .on_input_key(|a: &mut App, ev: &KeyEvent, _: &mut Tx| super::search_key(a, ev))
        .on_submit(|_: &mut App, _: &mut Tx| {});
    if let Some(i) = hi {
        input = input.active_descendant(format!("asst-pick-row-{i}"));
    }
    if s.focus == Focus::Search {
        input = input.autofocus();
    }
    c = c.child(
        row()
            .h(tk.r(2.625))
            .mx(tk.r(0.75))
            .gap(tk.r(0.25))
            .center_y()
            .border_sides(
                [0.0, 0.0, 1.0, 0.0],
                if s.focus == Focus::Search {
                    tk.ring
                } else {
                    hairline(tk)
                },
            )
            .border_layout()
            .child(ic(&I::SEARCH, tk.r(1.0), tk.muted_fg).a11y_hidden())
            .child(input),
    );
    // The rows.
    let mut list = col()
        .key("asst-pick-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .role("listbox")
        .label(t("assistant:modelPicker.models"));
    if list_items.is_empty() {
        list = list.child(empty_state(app, tk, groups, &view, group, is_search));
    } else {
        let mut rows = col()
            .w_full()
            .gap(2.)
            .px(tk.r(0.75))
            .pb(tk.r(0.375))
            .pt(tk.r(0.625));
        let sel = app
            .assistant
            .selection
            .as_ref()
            .map(|(p, m)| data::model_key(p, m));
        let fast_on = app.assistant.fast_mode && super::fast_supported(app);
        let fav_short = shortcut(&["mod", "d"]);
        // Disambiguate identical names across endpoints even before hover.
        let mut counts = std::collections::HashMap::new();
        for it in list_items {
            *counts.entry(row_name(&it.model)).or_insert(0usize) += 1;
        }
        for (i, it) in list_items.iter().enumerate() {
            rows = rows.child(model_row(
                tk,
                i,
                it,
                (sel.as_deref() == Some(it.key.as_str())).then_some(fast_on),
                hi == Some(i),
                counts[row_name(&it.model)] > 1,
                &fav_short,
            ));
        }
        list = list.child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        );
    }
    c = c.child(list);
    let current = hi.and_then(|i| list_items.get(i));
    if (is_search || view == View::Favorites)
        && let Some(it) = current
    {
        let p = &it.provider;
        let destination =
            data::model_where(p, &it.model).unwrap_or_else(|| data::where_prompts_go(p));
        c = c.child(
            text(format!(
                "{} · {}",
                p.label(),
                strings::disclosure(&destination)
            ))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap_anywhere()
            .padding(tk.r(0.75)),
        );
    } else if !is_search
        && let Some(info) = provider_info(app, tk, &view, group, current.map(|it| &it.model))
    {
        c = c.child(info);
    }
    // What the usability filter took out, with the way to show it.
    let filtered: usize = if is_search {
        groups.iter().map(|g| g.hidden).sum()
    } else {
        group.map(|g| g.hidden).unwrap_or(0)
    };
    if filtered > 0 {
        let all = s.show_all;
        let msg = if all {
            tc("assistant:modelPicker.unusableModelsShown", filtered, &[])
        } else {
            tc("assistant:modelPicker.unusableModelsHidden", filtered, &[])
        };
        c = c.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .px(tk.r(0.75))
                .py(tk.r(0.375))
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], hairline(tk))
                .border_layout()
                .child(
                    text(msg)
                        .font(tk.t2xs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    crate::ui::chip(
                        tk,
                        "asst-pick-show-all",
                        &t("assistant:modelPicker.showAllModels"),
                        all,
                    )
                    .help(t("assistant:modelPicker.showAllModelsHint"))
                    .on_press(|a: &mut App| {
                        a.assistant.picker.show_all = !a.assistant.picker.show_all
                    }),
                ),
        );
    }
    if let Some(e) = s
        .footer_error
        .as_ref()
        .or(app.assistant.checks.ack_error.as_ref())
    {
        c = c.child(
            row()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .border_sides([1.0, 0.0, 0.0, 0.0], hairline(tk))
                .border_layout()
                .role("status")
                .child(
                    text(e.clone())
                        .font(tk.t2xs(400.0))
                        .color(tk.destructive)
                        .wrap_anywhere()
                        .shrink(),
                ),
        );
    }
    c
}

/// One line, and the way out where there is one (Check models, Show all models).
fn empty_state(
    app: &App,
    tk: &Tk,
    groups: &[super::Group],
    view: &View,
    group: Option<&super::Group>,
    searching: bool,
) -> El {
    let (title, hint) = empty_message(app, groups, view, group, searching);
    let mut e = col()
        .key("asst-pick-empty")
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(2.5))
        .gap(tk.r(0.625))
        .items_center()
        .role("status");
    if *view == View::Favorites && !searching {
        e = e.child(ic(&I::STAR, tk.r(1.25), tk.muted_fg.alpha(0.6)));
    }
    e = e.child(
        text(title)
            .font(tk.tsm(400.0))
            .color(tk.muted_fg)
            .align(rune::Align::Center)
            .wrap()
            .max_w(tk.r(18.0)),
    );
    if let Some(h) = hint {
        e = e.child(
            text(h)
                .font(tk.txs(400.0).lh(tk.r(1.0)))
                .color(tk.muted_fg.alpha(0.8))
                .wrap()
                .align(rune::Align::Center)
                .max_w(tk.r(16.0)),
        );
    }
    let no_models = !searching && group.is_some_and(|g| g.models.is_empty() && g.hidden == 0);
    if let (true, Some(g)) = (no_models, group) {
        e = e.child(check_button_text(app, tk, &g.provider));
    }
    e
}

fn empty_message(
    app: &App,
    groups: &[super::Group],
    view: &View,
    group: Option<&super::Group>,
    searching: bool,
) -> (String, Option<String>) {
    let favs = !app.assistant.picker.favorites.is_empty();
    if groups.is_empty() && !favs {
        return (t("assistant:modelPicker.noProviders"), None);
    }
    if searching {
        return (t("assistant:modelPicker.noMatchingModels"), None);
    }
    if *view == View::Favorites {
        return (
            t("assistant:modelPicker.noFavorites"),
            Some(tr(
                "assistant:modelPicker.noFavoritesHint",
                &[("shortcut", &shortcut(&["mod", "d"]))],
            )),
        );
    }
    if !app.assistant.picker.show_all && group.is_some_and(|g| g.hidden > 0) {
        return (
            t("assistant:modelPicker.noUsableModels"),
            Some(t("assistant:modelPicker.noUsableModelsHint")),
        );
    }
    // One line: the button under it says what to do.
    (t("assistant:modelPicker.noModels"), None)
}

fn row_name(m: &ModelRow) -> &str {
    m.display_name
        .as_ref()
        .or_else(|| m.prefix.as_ref().and(m.base_model.as_ref()))
        .unwrap_or(&m.id)
}

/// Keep the mark, name and selection check on the same baseline. The star
/// appears on hover or keyboard highlight and stays visible for favorites.
fn model_row(
    tk: &Tk,
    i: usize,
    it: &super::Item,
    selected_fast: Option<bool>,
    highlighted: bool,
    show_provider: bool,
    fav_short: &str,
) -> El {
    let selected = selected_fast.is_some();
    let m = &it.model;
    let name = row_name(m).to_owned();
    let mut label = format!("{name} · {}", it.provider.label());
    if name != m.id && !(data::is_cli(&it.provider) && m.id == "default") {
        label.push_str(&format!(" · {}", m.id));
    }
    // A model id keeps its tail (size, quantization) when cut; a display name cuts at the end.
    let mut title = row().gap(tk.r(0.375)).center_y().min_w(0.0).child(
        oneline::line(name.clone(), Cut::of(&name))
            .help(label.clone())
            .font(tk.tsm(400.0).lh(tk.r(1.25)))
            .color(tk.fg),
    );
    if let Some(prefix) = &m.prefix {
        title = title.child(
            row()
                .px(tk.r(0.25))
                .radius(tk.r(0.25))
                .fill(tk.muted)
                .help(tr(
                    "assistant:modelPicker.prefixTitle",
                    &[("prefix", prefix)],
                ))
                .child(
                    text(prefix.clone())
                        .font(tk.t2xs(400.0).lh(tk.r(1.0)).mono())
                        .color(tk.muted_fg),
                ),
        );
    }
    // A model whose prompts go elsewhere than its provider's (an Ollama cloud model): say so.
    let elsewhere = data::model_where(&it.provider, m).map(|w| strings::disclosure(&w));
    if let Some(d) = &elsewhere {
        let tip = m
            .privacy_reason
            .clone()
            .map(|r| format!("{d} · {r}"))
            .unwrap_or_else(|| d.clone());
        let glyph = if it.posture == "local" {
            &I::HARD_DRIVE
        } else {
            &I::CLOUD
        };
        title = title.child(
            row()
                .center()
                .help(tip)
                .child(ic(glyph, tk.r(0.75), tk.muted_fg)),
        );
    }
    if selected_fast == Some(true) {
        label.push_str(&format!(" · {}", t("assistant:composer.fastMode.fast")));
        let tip = m
            .fast_mode_description
            .clone()
            .unwrap_or_else(|| t("assistant:composer.fastMode.hint"));
        title = title.child(
            row()
                .key("asst-pick-active-fast")
                .center()
                .help(tip)
                .child(ic(&ZAP_FILLED, tk.r(0.75), amber(500).alpha(0.85))),
        );
    }
    if selected {
        title = title.child(ic(&I::CHECK, tk.r(0.875), tk.muted_fg).a11y_hidden());
    }
    if show_provider {
        title = title.child(
            text(it.provider.label())
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .truncate(),
        );
    }
    let fav_label = if it.favorite {
        t("assistant:modelPicker.removeFavorite")
    } else {
        t("assistant:modelPicker.addFavorite")
    };
    let (fp, fm) = (it.provider.name.clone(), m.id.clone());
    // The shared ghost icon surface: a favourite's star keeps its amber fill on the glyph.
    let side = tk.r(1.5);
    let mut star = button::sized_surface(
        tk,
        row()
            .key(format!("asst-pick-star-{i}"))
            .size(side, side)
            .mr(-tk.r(0.25))
            .center(),
        Variant::Ghost,
        side,
    )
    .role("button")
    .label(fav_label.clone())
    .help(format!("{fav_label} ({fav_short})"))
    .checked(it.favorite)
    .on_press(move |a: &mut App| super::toggle_favorite(a, &fp, &fm))
    .child(if it.favorite {
        ic(&STAR_FILLED, tk.r(0.875), amber(500))
    } else {
        ic(&I::STAR, tk.r(0.875), tk.muted_fg)
    });
    if !it.favorite && !highlighted {
        star = star.group_opacity(0.0, 1.0);
    }
    let key = it.key.clone();
    let (pp, pm) = (it.provider.name.clone(), m.id.clone());
    let mut r = row()
        .key(format!("asst-pick-row-{i}"))
        .w_full()
        .min_h(tk.r(2.))
        .px(tk.r(0.5))
        .py(tk.r(0.25))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.375))
        .fill(if highlighted {
            tk.fg.alpha(0.09)
        } else {
            Color::TRANSPARENT
        })
        .hover_group()
        .role("option")
        .help(label.clone())
        .label(label)
        .checked(selected)
        .on_hover_change(move |a: &mut App, on: bool, _: &mut Tx| {
            if on && a.assistant.picker.highlight.as_deref() != Some(key.as_str()) {
                a.assistant.picker.highlight = Some(key.clone());
                a.assistant.picker.keyboard_highlight = false;
            }
        })
        .on_press(move |a: &mut App| super::pick(a, &pp, &pm))
        .child(provider_glyph(tk, &it.provider, tk.r(1.)))
        .child(title.grow(1.))
        .child(star);
    if let Some(d) = elsewhere {
        r = r.description(d);
    }
    if selected {
        r = r.focus_selected(true);
    }
    r
}

fn effort_choices(app: &App, tk: &Tk) -> El {
    let a = &app.assistant;
    let s = &a.picker;
    let (levels, known) = effort_options(app);
    let mut shown: Vec<String> = vec!["auto".into()];
    shown.extend(levels.iter().cloned());
    if !shown.contains(&a.effort) {
        shown.push(a.effort.clone());
    }
    let mut group = col()
        .key("asst-pick-effort")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tk.r(0.125))
        .px(tk.r(0.5))
        .pt(tk.r(0.5))
        .pb(tk.r(0.375))
        .role("radiogroup")
        .label(t("assistant:composer.reasoningEffort"));
    let n = shown.len();
    for (i, e) in shown.iter().enumerate() {
        let sel = *e == a.effort;
        let label = t(&format!("assistant:composer.effort.{e}"));
        let key = if sel && s.focus == Focus::Effort {
            format!("asst-pick-level-{i}-g{}", s.focus_gen)
        } else {
            format!("asst-pick-level-{i}")
        };
        let ev = e.clone();
        let list = shown.clone();
        let mut r = row()
            .key(key)
            .w_full()
            .h(tk.r(2.0))
            .px(tk.r(0.5))
            .gap(tk.r(0.5))
            .center_y()
            .radius(tk.r(0.25))
            .fill(if sel {
                tk.row_active
            } else {
                Color::TRANSPARENT
            })
            .hover(if sel { tk.row_active } else { tk.row_hover })
            .focus_highlight(tk.row_hover)
            .role("radio")
            .checked(sel)
            .label(if e == "auto" {
                format!("{label} {}", t("assistant:composer.effortDefault"))
            } else {
                label.clone()
            })
            .focusable(true)
            .focus_selected(sel)
            .on_press(move |a: &mut App| {
                a.assistant.effort = ev.clone();
                a.assistant.effort_chosen = true;
                super::focus(a, Focus::Effort);
            })
            .on_key(move |a: &mut App, k: &KeyEvent, _: &mut Tx| {
                if k.mods.cmd || k.mods.ctrl || k.mods.alt {
                    return false;
                }
                let next = match k.key {
                    Key::Down => (i + 1).min(n - 1),
                    Key::Up => i.saturating_sub(1),
                    Key::Home => 0,
                    Key::End => n - 1,
                    Key::Left => {
                        super::focus(a, Focus::Search);
                        return true;
                    }
                    _ => return false,
                };
                a.assistant.effort = list[next].clone();
                a.assistant.effort_chosen = true;
                super::focus(a, Focus::Effort);
                true
            })
            .child(
                text(label)
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            );
        if e == "auto" {
            r = r.help(t("assistant:composer.effortAutoHint"));
        }
        if sel {
            r = r.child(ic(&I::CHECK, tk.r(0.875), tk.fg));
            if s.focus == Focus::Effort {
                r = r.autofocus();
            }
        } else if e == "auto" {
            r = r.child(
                text(t("assistant:composer.effortDefault"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg.alpha(0.7)),
            );
        }
        group = group.child(r);
    }
    if levels.is_empty() && !known {
        group = group.child(
            text(t("assistant:composer.effortLevelsUnknown"))
                .font(tk.t2xs(400.0))
                .color(tk.muted_fg.alpha(0.8))
                .wrap()
                .px(tk.r(0.5))
                .pt(tk.r(0.25)),
        );
    }
    group
}

/// The selected model's name over its levels, Auto first.
fn effort_column(app: &App, tk: &Tk, supported: bool) -> El {
    let model_label = selection_row(app)
        .map(|(p, r)| {
            compact_name(&p, &r.id, r.display_name.as_deref().unwrap_or(&r.id)).to_owned()
        })
        .unwrap_or_default();
    let group = if supported {
        effort_choices(app, tk)
    } else {
        text(t("assistant:modelPicker.noEffort"))
            .font(tk.tsm(400.))
            .color(tk.muted_fg)
            .padding(tk.r(1.))
            .wrap()
    };
    col()
        .w(tk.r(12.0))
        .h_full()
        .border_sides([0.0, 0.0, 0.0, 1.0], hairline(tk))
        .border_layout()
        .child(
            col().w_full().child(
                row()
                    .h(tk.r(2.625))
                    .mx(tk.r(0.75))
                    .gap(tk.r(0.5))
                    .center_y()
                    .border_sides([0.0, 0.0, 1.0, 0.0], hairline(tk))
                    .border_layout()
                    .child(
                        text(t("assistant:modelPicker.effortHeading"))
                            .font(tk.tsm(400.0))
                            .color(tk.muted_fg),
                    )
                    .child(
                        row().grow(1.0).min_w(0.0).justify_end().child(
                            text(model_label.clone())
                                .font(tk.tsm(400.0))
                                .color(tk.muted_fg)
                                .truncate()
                                .help(model_label),
                        ),
                    ),
            ),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(group),
        )
}

/// Permissions are always reachable here, including on models with no speed controls.
fn footer(app: &App, tk: &Tk, host: &'static str) -> El {
    let a = &app.assistant;
    let mut f = row()
        .key("asst-pick-footer")
        .w_full()
        .min_h(tk.r(2.75))
        .px(tk.r(0.5))
        .py(tk.r(0.375))
        .gap(tk.r(0.5))
        .flex_wrap()
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], hairline(tk))
        .border_layout();
    let (sp, sm, _) = selected(app);
    let (fast, desc, runtime) = data::fast_mode(sp.as_ref(), sm.as_ref());
    if fast {
        let hint = if runtime == Some("claude") {
            t("assistant:composer.fastMode.claudeHint")
        } else {
            desc.unwrap_or_else(|| t("assistant:composer.fastMode.hint"))
        };
        let on = a.fast_mode;
        let seg = |fast_seg: bool| {
            let checked = on == fast_seg;
            let label = if fast_seg {
                t("assistant:composer.fastMode.fast")
            } else {
                t("assistant:composer.fastMode.standard")
            };
            let mut b =
                crate::ui::segment(tk, &format!("asst-pick-speed-{fast_seg}"), label, checked)
                    .role("radio")
                    .focus_selected(checked)
                    .on_press(move |s: &mut App| s.assistant.fast_mode = fast_seg);
            if fast_seg {
                // Fast's bolt follows its label (the shared segment has no leading glyph).
                b = b.gap(tk.r(0.25)).child(ic(
                    &ZAP_FILLED,
                    tk.r(0.75),
                    if checked { tk.fg } else { tk.muted_fg },
                ));
                if !on {
                    b = b.help(hint.clone());
                }
            }
            b
        };
        f = f.child(
            crate::ui::segmented(tk, vec![seg(false), seg(true)])
                .role("radiogroup")
                .label(t("assistant:composer.fastMode.speed"))
                .focus_group(),
        );
        if on {
            f = f.child(
                text(hint)
                    .font(tk.t2xs(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .min_w(0.0),
            );
        }
    }
    f.child(el().grow(1.0))
        .child(permission_trigger(app, tk, host, true, false))
}

fn permission_anchor(host: &str, footer: bool) -> String {
    if footer {
        format!("asst-pick-perm-footer-{host}")
    } else {
        format!("asst-pick-perm-{host}")
    }
}

pub(crate) fn permission_trigger(
    app: &App,
    tk: &Tk,
    host: &'static str,
    footer: bool,
    compact: bool,
) -> El {
    let a = &app.assistant;
    let open = a.picker.perm_open == Some(host) && (a.picker.open == Some(host)) == footer;
    let mode = a.permission;
    let warn = mode == PermissionMode::FullAccess;
    // Full access is amber on its icon only; the label keeps the control's ink.
    let ink = if open { tk.fg } else { tk.muted_fg };
    let glyph_ink = if warn {
        if tk.dark { amber(400) } else { amber(700) }
    } else {
        ink
    };
    let h = tk.r(1.75);
    let title = t("assistant:composer.permission.label");
    let label = t(&format!(
        "assistant:composer.permission.{}.label",
        mode.id()
    ));
    // A ghost `Xs` menu trigger on the shared surface (its glyph carries the mode's tone).
    let mut trigger = button::sized_surface(
        tk,
        row()
            .key(permission_anchor(host, footer))
            .h(h)
            .px(tk.r(0.5))
            .gap(tk.r(0.375))
            .center_y(),
        Variant::Ghost,
        h,
    );
    if open {
        trigger = trigger.fill(button::soft_fill(tk));
    }
    let desc = permission_description(app, mode);
    trigger = trigger
        .role("button")
        .label(format!("{title}: {label}"))
        .help(format!("{title}: {label}. {desc}"))
        .focusable(true)
        .menu_trigger(open, move |s: &mut App| {
            s.assistant.picker.perm_preview = None;
            s.assistant.picker.perm_open =
                (s.assistant.picker.perm_open != Some(host)).then_some(host)
        })
        .child(ic(permission_icon(mode), tk.r(0.875), glyph_ink));
    if !compact {
        trigger = trigger.child(text(label).font(tk.txs(500.0)).color(ink));
    }
    if footer {
        trigger = trigger.child(ic(&I::CHEVRON_UP, tk.r(0.75), ink.alpha(ink.a * 0.7)));
    }
    trigger
}

/// One explanation follows the hovered or focused icon. Nothing runs until a press.
pub(crate) fn permission_menu(app: &App, tk: &Tk, host: &str, layer: &mut Vec<El>) {
    let cur = app.assistant.permission;
    let preview = app.assistant.picker.perm_preview.unwrap_or(cur);
    let anchor = permission_anchor(host, app.assistant.picker.open == Some(host));
    let mut p =
        crate::ui::popup::Popup::menu(anchor, |s: &mut App| s.assistant.picker.perm_open = None)
            .list_key("asst-pick-perm-menu");
    let title = t("assistant:composer.permission.label");
    p.add(text(title.clone()).font(tk.txs(500.0)).color(tk.muted_fg));
    let mut choices = Vec::new();
    let key = |m: PermissionMode| format!("asst-pick-perm-{}", m.id());
    let modes = PermissionMode::ALL;
    for (i, m) in modes.into_iter().enumerate() {
        let checked = m == cur;
        let label = t(&format!("assistant:composer.permission.{}.label", m.id()));
        let ink = if m == PermissionMode::FullAccess {
            warn_ink(tk)
        } else if checked || m == preview {
            tk.fg
        } else {
            tk.muted_fg
        };
        let highlight = move |s: &mut App, on: bool, _: &mut Tx| {
            let state = &mut s.assistant.picker;
            if on || state.perm_preview == Some(m) {
                state.perm_preview = on.then_some(m);
            }
        };
        let mut item = row()
            .grow(1.)
            .h(tk.r(1.75) - 4.)
            .radius(tk.r(0.375))
            .center()
            .hover(tk.accent)
            .role("menuitemradio")
            .checked(checked)
            .label(format!("{label}. {}", permission_description(app, m)))
            .on_hover_change(highlight)
            .on_focus_change(highlight)
            .on_key(move |_: &mut App, ev: &KeyEvent, tx: &mut Tx| {
                let next = match ev.key {
                    Key::Left => i.saturating_sub(1),
                    Key::Right => (i + 1).min(modes.len() - 1),
                    _ => return false,
                };
                tx.focus(key(modes[next]), true);
                true
            })
            .on_press(move |s: &mut App| {
                crate::assistant::chat::set_permission_mode(s, m);
                s.assistant.picker.perm_open = None;
            })
            .child(ic(permission_icon(m), tk.r(0.875), ink).a11y_hidden());
        if checked {
            item = item.fill(if tk.dark { tk.muted } else { tk.card });
        }
        choices.push(p.prepare(item, key(m), label, true, checked));
    }
    p.add(crate::ui::segmented(tk, choices).w_full().radius(tk.r(0.5)));
    // Keep the controls stationary as the description wraps in either language.
    p.add(
        col()
            .gap(tk.r(0.125))
            .min_h(tk.r(6.25))
            .child(
                text(t(&format!(
                    "assistant:composer.permission.{}.label",
                    preview.id()
                )))
                .font(tk.tsm(500.))
                .color(tk.fg),
            )
            .child(
                text(permission_description(app, preview))
                    .font(tk.txs(400.).lh(tk.r(1.)))
                    .color(tk.muted_fg)
                    .wrap(),
            ),
    );
    if app.assistant.streaming {
        p.add(
            text(t("assistant:composer.modeStops"))
                .font(tk.txs(500.))
                .color(tk.fg)
                .wrap(),
        );
    }
    p.mount(
        tk,
        layer,
        col()
            .w(tk.r(18.))
            .padding(tk.r(0.75))
            .gap(tk.r(0.375))
            .label(title),
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::TopEnd,
        4.0,
    );
}

fn permission_description(app: &App, mode: PermissionMode) -> String {
    if mode == PermissionMode::Auto && crate::assistant::chat::restricted(app) {
        return t("assistant:composer.restrictedHint");
    }
    if mode == PermissionMode::Auto {
        return t(if crate::assistant::chat::private_in_mode(app, mode) {
            "assistant:composer.autoRemote"
        } else {
            "assistant:composer.autoTrusted"
        });
    }
    if mode == PermissionMode::FullAccess && crate::assistant::chat::restricted(app) {
        return t("assistant:composer.restrictedFullHint");
    }
    t(&format!(
        "assistant:composer.permission.{}.description",
        mode.id()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::picker;
    use serde_json::json;

    #[test]
    fn compact_claude_label_keeps_the_default_distinct() {
        let p = Provider::parse_list(
            &json!({"providers":[{"name":"Claude","base_url":"claude-cli://default"}]}),
        )
        .remove(0);
        assert_eq!(
            compact_name(&p, "default", "Claude default"),
            "Claude default"
        );
        assert_eq!(compact_name(&p, "opus", "Claude Opus"), "Opus");
    }

    #[test]
    fn picker_bolt_tracks_only_the_selected_models_speed() {
        let mut rt = picker_runtime();
        picker::scene_speed(&mut rt.state, false);
        picker::open(&mut rt.state, "page", false);
        for fast in [false, true, false] {
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let bolt = rt.find("asst-pick-active-fast");
            assert_eq!(bolt.is_some(), fast);
            if let Some((_, y)) = bolt {
                assert!((rt.find("asst-pick-row-1").unwrap().1 - y).abs() < 2.);
            }
            let (x, y) = rt.find(&format!("asst-pick-speed-{}", !fast)).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
    }

    fn picker_runtime() -> rune::Runtime<App> {
        let size = (800., 700.);
        rune::App::new(rune::AppSpec::new(
            "picker",
            size,
            crate::app::tests::quiet_app,
            |app: &App, cx: &mut Cx<App>| {
                let tk = app.tk();
                let mut layer = vec![];
                popover(app, cx, &tk, "page", &mut layer);
                rune_kit::root(col().child(trigger(app, &tk, "page")), layer)
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.))
    }

    #[test]
    fn search_keeps_row_spacing_and_follows_the_highlighted_model_route() {
        let mut rt = picker_runtime();
        let a = &mut rt.state;
        a.assistant.providers = picker::Load::Ready(Provider::parse_list(&json!({"providers":[
            {"name":"ollama","base_url":"http://localhost:11434/v1","kind":"local"}
        ]})));
        a.assistant.selection = Some(("ollama".into(), "qwen3.6:35b".into()));
        picker::synthetic_listing(a);
        picker::open(a, "page", false);
        let settle = |rt: &mut rune::Runtime<App>| {
            rt.frame(1. / 60.);
            rt.frame(0.3);
            rt.frame(0.);
        };
        let spacing = |rt: &rune::Runtime<App>| {
            rt.find("asst-pick-row-1").unwrap().1 - rt.find("asst-pick-row-0").unwrap().1
        };
        settle(&mut rt);
        assert!(rt.find("asst-pick-rail").is_some());
        let step = spacing(&rt);
        rt.paste("gpt");
        settle(&mut rt);
        assert_eq!(rt.state.assistant.picker.query.text, "gpt");
        rt.key(KeyEvent {
            key: Key::Down,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert!(rt.find("asst-pick-rail").is_none());
        assert!((spacing(&rt) - step).abs() < 0.1);
        let remote = strings::disclosure(&data::Where::Remote);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|s| s.contains(&remote)))
        );
        assert_eq!(
            rt.state.assistant.selection.as_ref().unwrap().1,
            "qwen3.6:35b"
        );
    }
}
