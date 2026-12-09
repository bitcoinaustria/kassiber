//! "Set up the assistant": the one way to choose how Kassiber reaches a model, drawn the same
//! on the assistant page and side panel (while no model is chosen, in place of the composer),
//! on Settings › Assistant › Add provider, and in onboarding's AI step (with a fourth choice,
//! No AI). It sizes itself to its host; the logic is the provider form's
//! (`crate::settings::aiform`), one copy per host.
//!
//! Three ways, as quiet cards: **On this computer** (a server here; prompts stay on this
//! machine), **Through your subscription** (the Claude, Codex, Copilot and OpenCode apps the
//! user is signed in to) and **With an API key**. Choosing one opens it in place.
//!
//! Privacy: drawing this contacts nothing. A local server is probed only by Test connection, an
//! agent is checked only by its Use, and onboarding (which has no book to ask yet) never does
//! either; its choice is saved when setup finishes and tested from the assistant later.

use rune::{El, col, el, row, text};
use serde_json::Value;

use super::model::Provider;
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::settings::aiform::{self as af, AiForm, Preset, ROUTES, Slot, preset};
use crate::settings::controls::{PressIf, amber_soft, checkbox, copy_button, emerald, input, note};
use crate::settings::model::{is_loopback_http, is_native_locator};
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::{Cut, ic, oneline};

/// Where the setup is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    /// The assistant page, or the side panel maximized over it.
    Page,
    /// The side panel docked beside a page.
    Docked,
    /// Settings › Assistant › Add / edit provider.
    Settings,
    /// Onboarding's AI step.
    Onboarding,
}

impl Host {
    pub fn slot(self) -> Slot {
        match self {
            Host::Page | Host::Docked => Slot::Assistant,
            Host::Settings => Slot::Settings,
            Host::Onboarding => Slot::Onboarding,
        }
    }
    fn narrow(self) -> bool {
        self == Host::Docked
    }
    /// Whether this host can ask the daemon (onboarding has no book yet).
    fn live(self) -> bool {
        self != Host::Onboarding
    }
}

/// The seeded subscription agents in the order shown: (provider name, label, locator).
pub const AGENTS: [(&str, &str, &str); 4] = [
    ("claude", "Claude", "claude-cli://default"),
    ("codex", "Codex", "codex-cli://default"),
    ("copilot", "GitHub Copilot", "copilot-cli://default"),
    ("opencode", "OpenCode", "opencode-cli://default"),
];

/// The subscription apps a book's rows lack (no row has their endpoint), each with the name its
/// row would be written under: Kassiber's own name, or the first free `name-2`, `name-3`… when a
/// row with another endpoint holds it, so restoring an app never resolves to that other row.
/// `rows`: each row's (name, base URL).
pub fn missing_agents(rows: &[(String, String)]) -> Vec<(String, &'static str, &'static str)> {
    let taken = |n: &str| rows.iter().any(|(r, _)| r == n);
    AGENTS
        .iter()
        .filter(|(_, _, url)| !rows.iter().any(|(_, u)| u.eq_ignore_ascii_case(url)))
        .map(|&(name, label, url)| {
            let free = std::iter::once(name.to_owned())
                .chain((2..).map(|i| format!("{name}-{i}")))
                .find(|n| !taken(n))
                .unwrap_or_default();
            (free, label, url)
        })
        .collect()
}

/// The `ai.providers.create` arguments that write a missing app's row again as Kassiber seeds
/// it: under `name`, not acknowledged, with the app's own default model. Settings' **Set up**
/// and the assistant's **Use** both restore with it.
pub fn restore_args(name: &str, label: &str, url: &str) -> Value {
    let mut args = serde_json::json!({"name": name, "display_name": label, "base_url": url,
        "kind": "remote"});
    if let Some(m) = super::picker::data::native_runtime(url)
        .and_then(|rt| preset(&format!("{rt}-cli")))
        .map(|p| p.default_model)
        .filter(|m| !m.is_empty())
    {
        args["default_model"] = serde_json::json!(m);
    }
    args
}

/// The cards' soft fill (no border): a little ink over whatever they sit on.
fn soft(tk: &Tk) -> rune::Color {
    tk.fg.alpha(if tk.dark { 0.045 } else { 0.035 })
}

fn soft_hover(tk: &Tk) -> rune::Color {
    tk.fg.alpha(if tk.dark { 0.07 } else { 0.055 })
}

fn card_radius(tk: &Tk) -> f32 {
    tk.r(0.875)
}

fn offline(app: &App) -> bool {
    super::checks::offline(app)
}

/// The Local / Remote badge (the same everywhere).
pub fn badge(tk: &Tk, local: bool) -> El {
    let tint = rune::color::hex(if local { "#10b981" } else { "#f59e0b" }).unwrap();
    let ink = if local { &tk.good } else { &tk.warn };
    row()
        .px(tk.r(0.375))
        .py(tk.r(0.125))
        .center_y()
        .radius(tk.r(0.375))
        .fill(tint.alpha(0.15))
        .child(
            text(
                t(&format!(
                    "assistant:modelPicker.posture.{}",
                    if local { "local" } else { "remote" }
                ))
                .to_uppercase(),
            )
            .font(tk.t3xs(500.0).lh(tk.r(0.625)).tracking(0.25))
            .color(ink.text),
        )
}

/// The setup for `host`.
pub fn view(app: &App, tk: &Tk, host: Host, layer: &mut Vec<El>) -> El {
    let slot = host.slot();
    let f = af::form(app, slot);
    if host == Host::Settings {
        // An agent's Use may ask before contacting it (the page and panel draw this already).
        super::checks::dialog(app, tk, layer);
        if f.edit {
            return edit_panel(app, tk, f);
        }
    }
    let k = slot.key();
    let mut c = col()
        .key(format!("{k}-ways"))
        .w_full()
        .gap(tk.r(0.5))
        .role("group")
        .label(t("assistant:setup.title"));
    if matches!(host, Host::Page | Host::Docked) {
        c = c.child(
            col()
                .w_full()
                .gap(tk.r(0.125))
                .px(tk.r(0.25))
                .pb(tk.r(0.25))
                .child(
                    text(t("assistant:setup.title"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .role("heading"),
                )
                .child(
                    text(t("assistant:setup.body"))
                        .font(tk.txs(400.0).lh(tk.r(1.125)))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        );
    }
    for (id, _) in ROUTES {
        c = c.child(way(app, tk, host, f, id));
    }
    if host == Host::Onboarding {
        c = c.child(off_card(app, tk));
    }
    if matches!(host, Host::Page | Host::Docked)
        && let Some(e) = &f.error
    {
        c = c.child(error_line(tk, e));
    }
    c
}

fn error_line(tk: &Tk, e: &str) -> El {
    text(e.to_owned())
        .font(tk.txs(400.0))
        .color(tk.destructive)
        .wrap()
        .px(tk.r(0.25))
        .role("alert")
}

fn way_glyph(id: &str) -> &'static rune::Icon {
    match id {
        "local" => &I::LAPTOP,
        "app" => &I::SQUARE_TERMINAL,
        _ => &I::KEY_ROUND,
    }
}

fn icon_tile(tk: &Tk, inner: El) -> El {
    row()
        .size(tk.r(2.25), tk.r(2.25))
        .center()
        .radius(tk.r(0.625))
        .continuous_corners()
        .fill(tk.fg.alpha(0.07))
        .a11y_hidden()
        .child(inner)
}

/// The agents' marks in a row (the subscription card shows them inline).
fn agent_marks(tk: &Tk, size: f32) -> El {
    let mut r = row().gap(tk.r(0.375)).center_y().a11y_hidden();
    for (name, label, url) in AGENTS {
        if let Some(m) = super::picker::view::brand_mark(
            tk,
            super::picker::data::icon_key_of(name, Some(label), url),
            size,
        ) {
            r = r.child(m);
        }
    }
    // Maple: a subscription reached through its Local API with a key (`subscription`).
    if let Some(m) = super::picker::view::brand_mark(tk, Some("maple"), size) {
        r = r.child(m);
    }
    r
}

/// One way: its header (icon, title, badge, one line) and, chosen, its content in place.
fn way(app: &App, tk: &Tk, host: Host, f: &AiForm, id: &'static str) -> El {
    let slot = host.slot();
    let k = slot.key();
    let local = id == "local";
    let blocked = !local && offline(app);
    let open = f.route == Some(id) && !blocked;
    let title = t(&format!("assistant:setup.way.{id}.title"));
    let line = if blocked {
        t("assistant:setup.offline")
    } else {
        t(&format!("assistant:setup.way.{id}.body"))
    };
    let mut info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .child(
                    text(title.clone())
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .wrap()
                        .shrink(),
                )
                .child(badge(tk, local)),
        )
        .child(
            text(line.clone())
                .font(tk.txs(400.0).lh(tk.r(1.0)))
                .color(tk.muted_fg)
                .wrap(),
        );
    // The agents' marks inline: beside the chevron, or under the line where it is narrow.
    let marks = id == "app" && !host.narrow();
    if id == "app" && host.narrow() {
        info = info.child(agent_marks(tk, tk.r(0.875)).mt(tk.r(0.25)));
    }
    let mut head = row()
        .key(format!("{k}-way-{id}"))
        .w_full()
        .gap(tk.r(0.75))
        .px(tk.r(0.75))
        .py(tk.r(0.75))
        .items_start()
        .radius(card_radius(tk))
        .continuous_corners()
        .role("button")
        .label(title)
        .description(line)
        .expanded(open)
        .focusable(!blocked)
        .disabled(blocked)
        .child(icon_tile(tk, ic(way_glyph(id), tk.r(1.0), tk.fg)))
        .child(info)
        .child(if marks {
            agent_marks(tk, tk.r(1.0)).mt(tk.r(0.625))
        } else {
            el()
        })
        .child(if blocked {
            el()
        } else {
            ic(
                if open {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(1.0),
                tk.muted_fg,
            )
            .mt(tk.r(0.625))
            .a11y_hidden()
        });
    if !blocked {
        head = head
            .hover(soft_hover(tk))
            .cursor(rune::Cursor::Pointer)
            .on_press(move |a: &mut App| af::choose_route(a, slot, id));
    }
    let mut card = col()
        .key(format!("{k}-way-{id}-card"))
        .w_full()
        .radius(card_radius(tk))
        .continuous_corners()
        .fill(soft(tk))
        .child(head);
    if blocked {
        card = card.opacity(0.6);
    }
    if open {
        let body = match id {
            "app" => subscription(app, tk, host, f),
            _ => form_way(app, tk, host, f, id),
        };
        card = card.child(
            col()
                .w_full()
                .px(tk.r(0.75))
                .pb(tk.r(0.875))
                .gap(tk.r(0.875))
                .child(body),
        );
    }
    card
}

/// Onboarding's fourth choice: no assistant at all.
fn off_card(app: &App, tk: &Tk) -> El {
    let on = app.onboarding.form.ai_off;
    let title = t("onboarding:ai.disabled.title");
    let line = t("onboarding:ai.disabled.description");
    row()
        .key("onb-ai-way-off")
        .w_full()
        .gap(tk.r(0.75))
        .px(tk.r(0.75))
        .py(tk.r(0.75))
        .center_y()
        .radius(card_radius(tk))
        .continuous_corners()
        .fill(if on { tk.fg.alpha(0.09) } else { soft(tk) })
        .hover(if on {
            tk.fg.alpha(0.09)
        } else {
            soft_hover(tk)
        })
        .role("radio")
        .checked(on)
        .label(title.clone())
        .description(line.clone())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(|a: &mut App| {
            let f = &mut a.onboarding.form;
            f.ai_off = !f.ai_off;
            if f.ai_off {
                f.ai.route = None;
            }
        })
        .child(icon_tile(tk, ic(&I::POWER, tk.r(1.0), tk.muted_fg)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.125))
                .child(text(title).font(tk.tsm(500.0)).color(tk.fg).wrap())
                .child(text(line).font(tk.txs(400.0)).color(tk.muted_fg).wrap()),
        )
        .child(if on {
            ic(&I::CHECK, tk.r(1.0), tk.fg).a11y_hidden()
        } else {
            el()
        })
}

fn preset_label(p: &Preset) -> String {
    if p.custom {
        t(if p.kind == "local" {
            "settings:aiProvider.presetCustom"
        } else {
            "settings:aiProvider.presetCustomApi"
        })
    } else {
        p.label.to_owned()
    }
}

fn preset_mark(tk: &Tk, p: &Preset, size: f32) -> El {
    let glyph = if p.custom {
        &I::PLUG
    } else if p.kind == "local" {
        &I::LAPTOP
    } else {
        &I::KEY_ROUND
    };
    (!p.custom)
        .then(|| {
            super::picker::view::brand_mark(
                tk,
                super::picker::data::icon_key_of(p.id, Some(p.display_name), p.base_url),
                size,
            )
        })
        .flatten()
        .unwrap_or_else(|| ic(glyph, size, tk.muted_fg))
        .a11y_hidden()
}

/// The preset tiles of a way (servers, or API services).
fn tiles(tk: &Tk, host: Host, f: &AiForm, route: &'static str) -> El {
    let slot = host.slot();
    let k = slot.key();
    let ids = ROUTES
        .iter()
        .find(|(r, _)| *r == route)
        .map(|(_, ids)| *ids)
        .unwrap_or(&[]);
    let cols = if host.narrow() { 2 } else { 3 };
    let mut grid = col()
        .w_full()
        .gap(tk.r(0.375))
        .role("radiogroup")
        .label(t(&format!("assistant:setup.way.{route}.which")));
    let mut line = row().w_full().gap(tk.r(0.375));
    for (i, id) in ids.iter().enumerate() {
        let p = preset(id).unwrap();
        let on = f.preset == Some(p.id);
        let label = preset_label(p);
        let mut tile = row()
            .key(format!("{k}-preset-{id}"))
            .grow(1.0)
            .min_w(0.0)
            .h(tk.r(2.5))
            .px(tk.r(0.75))
            .gap(tk.r(0.5))
            .center_y()
            .radius(tk.r(0.625))
            .continuous_corners()
            .fill(tk.fg.alpha(if on { 0.11 } else { 0.05 }))
            .hover(tk.fg.alpha(if on { 0.11 } else { 0.08 }))
            .role("radio")
            .checked(on)
            .label(label.clone())
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |a: &mut App| af::apply_preset(a, slot, p))
            .child(preset_mark(tk, p, tk.r(1.0)))
            .child(
                text(label)
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            );
        if on {
            tile = tile.child(ic(&I::CHECK, tk.r(0.875), tk.fg).a11y_hidden());
        }
        line = line.child(tile);
        if (i + 1) % cols == 0 || i == ids.len() - 1 {
            for _ in 0..((cols - (i + 1) % cols) % cols) {
                line = line.child(el().grow(1.0));
            }
            grid = grid.child(std::mem::replace(
                &mut line,
                row().w_full().gap(tk.r(0.375)),
            ));
        }
    }
    grid
}

/// The presets of a way as one list, a row each with its mark, as the subscription way's apps.
fn preset_list(tk: &Tk, host: Host, f: &AiForm, route: &'static str) -> El {
    let slot = host.slot();
    let k = slot.key();
    let ids = ROUTES
        .iter()
        .find(|(r, _)| *r == route)
        .map(|(_, ids)| *ids)
        .unwrap_or(&[]);
    let mut list = col()
        .w_full()
        .gap(tk.r(0.125))
        .role("radiogroup")
        .label(t(&format!("assistant:setup.way.{route}.which")));
    for id in ids {
        let p = preset(id).unwrap();
        let on = f.preset == Some(p.id) && f.route == Some(route);
        let label = preset_label(p);
        list = list.child(
            row()
                .key(format!("{k}-preset-{id}"))
                .w_full()
                .gap(tk.r(0.75))
                .px(tk.r(0.5))
                .py(tk.r(0.4375))
                .radius(tk.r(0.625))
                .continuous_corners()
                .center_y()
                .fill(if on {
                    tk.fg.alpha(0.08)
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover(tk.fg.alpha(if on { 0.08 } else { 0.05 }))
                .role("radio")
                .checked(on)
                .label(label.clone())
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |a: &mut App| af::apply_preset(a, slot, p))
                .child(
                    row()
                        .size(tk.r(2.0), tk.r(2.0))
                        .center()
                        .radius(tk.r(0.5))
                        .continuous_corners()
                        .fill(tk.fg.alpha(0.06))
                        .a11y_hidden()
                        .child(preset_mark(tk, p, tk.r(1.125))),
                )
                .child(
                    oneline::revealed(label, Cut::End)
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .grow(1.0),
                )
                .child(if on {
                    ic(&I::CHECK, tk.r(1.0), tk.fg).a11y_hidden()
                } else {
                    el()
                }),
        );
    }
    list
}

/// The start command a local server needs, with a copy button.
fn command_box(app: &App, tk: &Tk, k: &str, cmd: &str) -> El {
    row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.5))
        .fill(tk.fg.alpha(0.06))
        .pl(tk.r(0.75))
        .pr(tk.r(0.25))
        .py(tk.r(0.25))
        .child(
            text(cmd.to_owned())
                .font(tk.txs(400.0).mono())
                .color(tk.fg)
                .wrap_anywhere()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(copy_button(
            app,
            tk,
            &format!("{k}-copy-cmd"),
            cmd.to_owned(),
            t("settings:aiProvider.copyCommand"),
        ))
}

fn label_text(tk: &Tk, s: String) -> El {
    text(s).font(tk.txs(500.0)).color(tk.fg)
}

fn muted(tk: &Tk, s: String) -> El {
    text(s)
        .font(tk.txs(400.0).lh(tk.r(1.0)))
        .color(tk.muted_fg)
        .wrap()
}

fn field(tk: &Tk, label: String, input: El) -> El {
    col()
        .w_full()
        .gap(tk.r(0.375))
        .child(label_text(tk, label))
        .child(input)
}

fn name_field(tk: &Tk, slot: Slot, f: &AiForm) -> El {
    let label = t("settings:aiProvider.nameLabel");
    field(
        tk,
        label.clone(),
        input(
            tk,
            &f.name,
            &format!("{}-name", slot.key()),
            &label,
            "oMLX",
            false,
            true,
            tk.r(2.25),
            false,
            move |a: &mut App| &mut af::form_mut(a, slot).name,
        ),
    )
}

/// The address, with why the posture or the endpoint settings changed when they did.
fn url_field(tk: &Tk, slot: Slot, f: &AiForm) -> El {
    let label = t("settings:aiProvider.urlLabel");
    let ph = f
        .preset
        .and_then(preset)
        .and_then(|p| p.url_placeholder)
        .unwrap_or("http://127.0.0.1:8000/v1");
    let mut c = field(
        tk,
        label.clone(),
        input(
            tk,
            &f.base_url,
            &format!("{}-url", slot.key()),
            &label,
            ph,
            false,
            true,
            tk.r(2.25),
            false,
            move |a: &mut App| &mut af::form_mut(a, slot).base_url,
        ),
    );
    let auto_shown = f.auto_remote.is_some()
        && f.kind == "remote"
        && match f.auto_remote {
            Some("cli") => is_native_locator(&f.base_url.text),
            _ => {
                (f.base_url.text.trim().starts_with("http://")
                    || f.base_url.text.trim().starts_with("https://"))
                    && !is_loopback_http(&f.base_url.text)
            }
        };
    if let (Some(r), true) = (f.auto_remote, auto_shown) {
        c = c.child(
            note(
                tk,
                &I::INFO,
                t(&format!("settings:aiProvider.autoRemote.{r}")),
                amber_soft(tk),
            )
            .role("status"),
        );
    }
    if let Some(r) = f.endpoint_reset {
        c = c.child(note(
            tk,
            &I::INFO,
            t(if r == "exemption" {
                "settings:aiProvider.exemptionResetForAddress"
            } else {
                "settings:aiProvider.formatResetForAddress"
            }),
            amber_soft(tk),
        ));
    }
    c
}

/// The API key: masked, sent only to the daemon, which keeps it in the system keychain.
fn key_field(tk: &Tk, slot: Slot, f: &AiForm) -> El {
    let hint = t(if af::key_required(f) {
        "settings:aiProvider.apiKeyRequiredHint"
    } else if af::effective_kind(f) == "local" {
        "settings:aiProvider.apiKeyLocalHint"
    } else {
        "settings:aiProvider.apiKeyRemoteHint"
    });
    let ph = if f
        .initial
        .as_ref()
        .is_some_and(|i| i["has_api_key"].as_bool() == Some(true))
    {
        t("settings:aiProvider.apiKeyPlaceholderKeep")
    } else {
        "sk-…".into()
    };
    let label = t("settings:aiProvider.apiKeyLabel");
    let mut c = col()
        .w_full()
        .gap(tk.r(0.375))
        .child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(label_text(tk, label.clone()))
                .child(
                    oneline::revealed(hint, Cut::End)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        )
        .child(input(
            tk,
            &f.api_key,
            &format!("{}-key", slot.key()),
            &label,
            &ph,
            true,
            true,
            tk.r(2.25),
            false,
            move |a: &mut App| &mut af::form_mut(a, slot).api_key,
        ))
        .child(note(
            tk,
            &I::KEY_ROUND,
            t("settings:aiProvider.apiKeyStorageHint"),
            tk.muted_fg,
        ));
    if f.key_cleared {
        c = c.child(note(
            tk,
            &I::INFO,
            t("settings:aiProvider.keyClearedForAddress"),
            amber_soft(tk),
        ));
    }
    c
}

fn model_field(tk: &Tk, slot: Slot, f: &AiForm) -> El {
    let label = t("settings:aiProvider.defaultModelLabel");
    field(
        tk,
        label.clone(),
        input(
            tk,
            &f.model,
            &format!("{}-model", slot.key()),
            &label,
            "qwen3.6:35b",
            false,
            true,
            tk.r(2.25),
            false,
            move |a: &mut App| &mut af::form_mut(a, slot).model,
        ),
    )
}

/// What a provider off this device means, its acknowledgement and agent access.
fn privacy(tk: &Tk, host: Host, f: &AiForm) -> El {
    let slot = host.slot();
    let k = slot.key();
    let kind = af::effective_kind(f).to_owned();
    let amber = rune::color::hex("#f59e0b").unwrap();
    let name = if f.name.text.trim().is_empty() {
        f.preset
            .and_then(preset)
            .map(|p| p.label.to_owned())
            .or_else(|| {
                f.agent
                    .and_then(|a| AGENTS.iter().find(|(n, _, _)| *n == a))
                    .map(|(_, l, _)| (*l).to_owned())
            })
            .unwrap_or_default()
    } else {
        f.name.text.trim().to_owned()
    };
    let title = t(if kind == "tee" {
        "settings:aiProvider.privacy.titleTee"
    } else {
        "settings:aiProvider.privacy.title"
    })
    .replace("{{name}}", &name);
    let mut warn = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.25))
        .child(text(title).font(tk.tsm(500.0)).color(amber_soft(tk)).wrap())
        .child(
            text(t("settings:aiProvider.remoteWarning"))
                .font(tk.txs(400.0))
                .color(amber_soft(tk))
                .wrap(),
        );
    if host.live() {
        let cli = af::is_cli_url(f) || f.kind == "cli_proxy";
        for key in [
            "settings:aiProvider.privacy.onlyWhenAsked",
            "settings:aiProvider.privacy.noSecrets",
            if cli {
                "settings:aiProvider.privacy.cliTerms"
            } else {
                "settings:aiProvider.privacy.retention"
            },
        ] {
            warn = warn.child(
                row()
                    .w_full()
                    .gap(tk.r(0.375))
                    .items_start()
                    .child(ic(&I::CHECK, tk.r(0.75), emerald(tk)).mt(2.0).a11y_hidden())
                    .child(
                        text(t(key))
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            );
        }
    }
    let mut c = col().w_full().gap(tk.r(0.5)).child(
        row()
            .w_full()
            .gap(tk.r(0.625))
            .items_start()
            .padding(tk.r(0.75))
            .radius(tk.r(0.625))
            .continuous_corners()
            .fill(amber.alpha(0.1))
            .child(
                ic(&I::SHIELD_ALERT, tk.r(1.0), amber_soft(tk))
                    .mt(2.0)
                    .a11y_hidden(),
            )
            .child(warn),
    );
    let check_row =
        |key: String, on: bool, label: String, hint: Option<String>, toggle: fn(&mut AiForm)| {
            let mut words = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.125))
                .child(text(label.clone()).font(tk.tsm(400.0)).color(tk.fg).wrap());
            if let Some(h) = hint {
                words = words.child(text(h).font(tk.txs(400.0)).color(tk.muted_fg).wrap());
            }
            row()
                .w_full()
                .gap(tk.r(0.5))
                .items_start()
                .px(tk.r(0.25))
                .child(checkbox(tk, &key, on, &label, move |a| {
                    toggle(af::form_mut(a, slot))
                }))
                .child(words)
        };
    if af::ack_needed(f, &kind) {
        c = c.child(check_row(
            format!("{k}-ack"),
            f.remote_ack,
            t("settings:aiProvider.remoteAck"),
            None,
            |f| {
                f.remote_ack = !f.remote_ack;
                f.error = None;
            },
        ));
    } else {
        c = c.child(muted(tk, t("settings:aiProvider.privacy.acknowledged")).px(tk.r(0.25)));
    }
    if host.live() {
        c = c.child(check_row(
            format!("{k}-restrict"),
            f.restrict,
            t("settings:aiProvider.restrictAccessLabel"),
            Some(t("settings:aiProvider.restrictAccessHint")),
            |f| f.restrict = !f.restrict,
        ));
    }
    c
}

/// Advanced: whatever of the address, name and key the way keeps out of sight, the posture,
/// API format, store field, notes and a model typed by hand.
fn advanced(tk: &Tk, slot: Slot, f: &AiForm, url: bool, name: bool, key: bool, model: bool) -> El {
    let k = slot.key();
    let cli = af::is_cli_url(f);
    let proxy = f.kind == "cli_proxy";
    let live = slot != Slot::Onboarding;
    let open = f.advanced_open;
    let summary = if !live {
        String::new()
    } else if cli || proxy {
        t(&format!("settings:aiProvider.postureName.{}", f.kind))
    } else {
        tr(
            "settings:aiProvider.advancedSummary",
            &[(
                "format",
                &t(&format!("settings:aiProvider.apiFormat.{}", f.api_format)),
            )],
        )
    };
    let mut c = col().w_full().child(
        row()
            .w_full()
            .px(tk.r(0.25))
            .gap(tk.r(0.375))
            .center_y()
            .child(
                button::button(
                    tk,
                    format!("{k}-advanced"),
                    Variant::Link,
                    Size::Xs,
                    Some(if open {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    }),
                    &t("settings:aiProvider.advancedLabel"),
                    true,
                )
                .expanded(open)
                .on_press(move |a: &mut App| {
                    let f = af::form_mut(a, slot);
                    f.advanced_open = !f.advanced_open;
                }),
            )
            .child(el().grow(1.0))
            .child(
                text(summary)
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .truncate(),
            ),
    );
    if !open {
        return c;
    }
    let mut inner = col().w_full().gap(tk.r(0.75)).pt(tk.r(0.5)).px(tk.r(0.25));
    if url {
        inner = inner.child(url_field(tk, slot, f));
    }
    if name {
        inner = inner.child(name_field(tk, slot, f));
    }
    if key {
        inner = inner.child(key_field(tk, slot, f));
    }
    if model {
        inner = inner.child(model_field(tk, slot, f));
    }
    if live {
        let mut posture = col()
            .w_full()
            .gap(tk.r(0.375))
            .child(label_text(tk, t("settings:aiProvider.postureLabel")));
        if !proxy {
            let segs = ["local", "remote", "tee"]
                .into_iter()
                .map(|kind| {
                    crate::ui::segment(
                        tk,
                        &format!("{k}-kind-{kind}"),
                        t(&format!("settings:aiProvider.posture.{kind}")),
                        f.kind == kind,
                    )
                    .grow(1.0)
                    .on_press(move |a: &mut App| {
                        let f = af::form_mut(a, slot);
                        f.kind = kind.to_owned();
                        f.auto_remote = None;
                    })
                })
                .collect();
            posture = posture.child(
                crate::ui::segmented(tk, segs)
                    .w_full()
                    .label(t("settings:aiProvider.postureLabel")),
            );
        }
        posture = posture.child(muted(
            tk,
            t(&format!("settings:aiProvider.kindHint.{}", f.kind)),
        ));
        inner = inner.child(posture);
        if !cli && !proxy {
            let mut fmts = col()
                .w_full()
                .gap(tk.r(0.25))
                .role("radiogroup")
                .label(t("settings:aiProvider.apiFormatLabel"));
            for fmt in ["auto", "responses", "chat_completions"] {
                let on = f.api_format == fmt;
                fmts = fmts.child(
                    row()
                        .key(format!("{k}-fmt-{fmt}"))
                        .w_full()
                        .gap(tk.r(0.5))
                        .items_start()
                        .px(tk.r(0.5))
                        .py(tk.r(0.375))
                        .radius(tk.r(0.5))
                        .fill(if on {
                            tk.fg.alpha(0.07)
                        } else {
                            rune::Color::TRANSPARENT
                        })
                        .hover(tk.fg.alpha(0.05))
                        .role("radio")
                        .checked(on)
                        .label(t(&format!("settings:aiProvider.apiFormat.{fmt}")))
                        .focusable(true)
                        .on_press(move |a: &mut App| {
                            let f = af::form_mut(a, slot);
                            af::touch_endpoint(f);
                            f.api_format = fmt;
                        })
                        .child(
                            row()
                                .size(tk.r(0.875), tk.r(0.875))
                                .mt(2.0)
                                .center()
                                .radius(tk.r(0.4375))
                                .border(1.0, if on { tk.fg } else { tk.input })
                                .child(if on {
                                    el().size(tk.r(0.4375), tk.r(0.4375))
                                        .radius(tk.r(0.22))
                                        .fill(tk.fg)
                                } else {
                                    el()
                                }),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(tk.r(0.125))
                                .child(
                                    text(t(&format!("settings:aiProvider.apiFormat.{fmt}")))
                                        .font(tk.txs(500.0))
                                        .color(tk.fg),
                                )
                                .child(muted(
                                    tk,
                                    t(&format!("settings:aiProvider.apiFormatHint.{fmt}")),
                                )),
                        ),
                );
            }
            inner = inner
                .child(label_text(tk, t("settings:aiProvider.apiFormatLabel")))
                .child(fmts);
            let saved = f
                .initial
                .as_ref()
                .filter(|i| i["base_url"].as_str().unwrap_or("").trim() == f.base_url.text.trim())
                .and_then(|i| i["detected_api_format"].as_str());
            if let Some(d) = saved {
                inner = inner.child(muted(
                    tk,
                    tr(
                        "settings:aiProvider.apiFormatLastDetected",
                        &[(
                            "format",
                            &t(&format!("settings:aiProvider.apiFormatName.{d}")),
                        )],
                    ),
                ));
            }
            inner = inner.child(
                row()
                    .w_full()
                    .gap(tk.r(0.5))
                    .items_start()
                    .child(checkbox(
                        tk,
                        &format!("{k}-omit"),
                        f.omit_store,
                        &t("settings:aiProvider.omitStoreLabel"),
                        move |a| {
                            let f = af::form_mut(a, slot);
                            af::touch_endpoint(f);
                            f.omit_store = !f.omit_store;
                        },
                    ))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(tk.r(0.125))
                            .child(label_text(tk, t("settings:aiProvider.omitStoreLabel")))
                            .child(muted(tk, t("settings:aiProvider.omitStoreHint"))),
                    ),
            );
        }
        let notes_l = t("settings:aiProvider.notesLabel");
        inner = inner.child(field(
            tk,
            notes_l.clone(),
            input(
                tk,
                &f.notes,
                &format!("{k}-notes"),
                &notes_l,
                &t("settings:aiProvider.notesPlaceholder"),
                false,
                true,
                tk.r(2.25),
                false,
                move |a: &mut App| &mut af::form_mut(a, slot).notes,
            ),
        ));
    }
    c = c.child(inner);
    c
}

/// A way that is a form: its tiles, then the chosen preset's details.
fn form_way(app: &App, tk: &Tk, host: Host, f: &AiForm, route: &'static str) -> El {
    let mut c = col().w_full().gap(tk.r(0.875)).child(if route == "api" {
        preset_list(tk, host, f, route)
    } else {
        tiles(tk, host, f, route)
    });
    if let Some(p) = f
        .preset
        .and_then(preset)
        .filter(|p| af::route_for(p.id) == Some(route))
    {
        c = c.child(details(app, tk, host, f, p));
    }
    c
}

/// The chosen preset: what it is, how to start it, its fields, privacy, then the test, the
/// model and Use.
fn details(app: &App, tk: &Tk, host: Host, f: &AiForm, p: &'static Preset) -> El {
    let slot = host.slot();
    let k = slot.key();
    let live = host.live();
    let proxy = p.id == "cli-proxy";
    let api = (p.kind == "remote" && !proxy) || p.key_required;
    let mut c = col().w_full().gap(tk.r(0.75));
    if host == Host::Settings && f.initial.is_some() {
        c = c.child(muted(
            tk,
            tr(
                "assistant:setup.savedUpdates",
                &[("name", &preset_label(p))],
            ),
        ));
    }
    let mut hint = col().w_full().gap(tk.r(0.375)).child(muted(
        tk,
        tr(
            &format!("settings:aiProvider.presetHint.{}", p.hint),
            &[("label", p.label)],
        ),
    ));
    if let Some(cmd) = p.command {
        hint = hint.child(command_box(app, tk, k, cmd));
    }
    c = c.child(hint);
    // A custom server or the proxy shows its address and name; a known server keeps them under
    // Advanced, where its port or address can change.
    let open_fields = p.custom || proxy;
    if open_fields {
        c = c.child(url_field(tk, slot, f));
        if p.custom {
            c = c.child(name_field(tk, slot, f));
        }
    }
    if api || proxy {
        c = c.child(key_field(tk, slot, f));
    }
    if af::effective_kind(f) != "local" {
        c = c.child(privacy(tk, host, f));
    }
    if live || !open_fields {
        c = c.child(advanced(
            tk,
            slot,
            f,
            !open_fields,
            live && !open_fields,
            live && !(api || proxy),
            live,
        ));
    }
    if !live {
        c = c.child(note(
            tk,
            &I::INFO,
            t("assistant:setup.testLater"),
            tk.muted_fg,
        ));
        return c;
    }
    c = c.child(test_area(tk, host, f));
    if host != Host::Settings
        && let Some(b) = use_button(tk, host, f)
    {
        c = c.child(b);
    }
    c
}

/// Test connection, its result and, once it listed models, the model to use.
fn test_area(tk: &Tk, host: Host, f: &AiForm) -> El {
    let slot = host.slot();
    let k = slot.key();
    let proxy = f.kind == "cli_proxy";
    let busy = f.saving.is_some();
    let disabled_reason = (af::editing(f)
        && f.initial
            .as_ref()
            .is_some_and(|i| i["enabled"].as_bool() == Some(false)))
    .then(|| t("settings:aiProvider.errorTestDisabled"));
    let running = f.test.state == "running" && f.test.target == af::test_fingerprint(f);
    let ok = !busy && disabled_reason.is_none() && !running;
    let test_btn = button::button_busy(
        tk,
        format!("{k}-test"),
        Variant::Outline,
        Size::Sm,
        running,
        None,
        &t(if proxy {
            "settings:aiProvider.testDiscover"
        } else {
            "settings:aiProvider.testConnection"
        }),
        ok,
    )
    .help(disabled_reason.unwrap_or_else(|| t("settings:aiProvider.testHint")))
    .press_if(ok, move |a| af::handle_test(a, slot));
    let mut c = col().w_full().gap(tk.r(0.625));
    let mut line = row().w_full().gap(tk.r(0.75)).center_y().child(test_btn);
    if f.test.state == "idle" || f.test.listing != af::listing_fingerprint(f) {
        line = line.child(
            muted(
                tk,
                t(if proxy {
                    "settings:aiProvider.checkHintCliProxy"
                } else {
                    "settings:aiProvider.checkHint"
                }),
            )
            .grow(1.0)
            .min_w(0.0),
        );
    }
    c = c.child(line);
    if let Some(r) = result(tk, f) {
        c = c.child(r);
    }
    let models = af::listed_models(f);
    if !models.is_empty() {
        let mut chips = row()
            .w_full()
            .gap(tk.r(0.375))
            .flex_wrap()
            .role("radiogroup")
            .label(t("settings:aiProvider.defaultModelLabel"));
        let chosen = f.model.text.trim().to_owned();
        for (i, id) in models.iter().take(24).enumerate() {
            let on = *id == chosen;
            let m = id.clone();
            let mut chip = row()
                .key(format!("{k}-pick-{i}"))
                .h(tk.r(1.875))
                .px(tk.r(0.75))
                .gap(tk.r(0.375))
                .center_y()
                .radius(tk.r(0.9375))
                .fill(tk.fg.alpha(if on { 0.12 } else { 0.05 }))
                .hover(tk.fg.alpha(if on { 0.12 } else { 0.08 }))
                .role("radio")
                .checked(on)
                .label(id.clone())
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |a: &mut App| {
                    af::form_mut(a, slot).model = rune::TextEdit::new(m.clone())
                });
            if on {
                chip = chip.child(ic(&I::CHECK, tk.r(0.75), tk.fg).a11y_hidden());
            }
            // A long model id cuts in the middle inside its chip, keeping its size and tag.
            chips = chips.child(
                chip.shrink().child(
                    oneline::revealed(id.clone(), Cut::Middle)
                        .font(tk.txs(500.0))
                        .color(tk.fg),
                ),
            );
        }
        c = c.child(
            col()
                .w_full()
                .gap(tk.r(0.375))
                .child(label_text(tk, t("assistant:setup.chooseModel")))
                .child(chips),
        );
    }
    c
}

/// **Use this model**, once a test answered for the values shown.
fn use_button(tk: &Tk, host: Host, f: &AiForm) -> Option<El> {
    let slot = host.slot();
    let tested = (f.test.state == "ok" || f.test.state == "no_model")
        && f.test.listing == af::listing_fingerprint(f);
    if !tested {
        return None;
    }
    let needs_ack = af::ack_needed(f, af::effective_kind(f));
    let ok = f.saving.is_none() && !f.model.text.trim().is_empty() && (!needs_ack || f.remote_ack);
    let label = if f.model.text.trim().is_empty() {
        t("assistant:setup.useModelEmpty")
    } else {
        tr(
            "assistant:setup.useModel",
            &[("model", f.model.text.trim())],
        )
    };
    let b = button::button_busy(
        tk,
        format!("{}-use", slot.key()),
        Variant::Default,
        Size::Sm,
        f.saving.is_some(),
        None,
        &label,
        ok,
    )
    .press_if(ok, move |a| af::submit(a, slot));
    Some(row().w_full().justify_end().child(b))
}

/// The test's answer (aiProviderTest.ts's messages), for the values it tested.
fn result(tk: &Tk, f: &AiForm) -> Option<El> {
    let current = f.test.state != "idle" && f.test.target == af::test_fingerprint(f);
    let listed = (f.test.state == "ok" || f.test.state == "no_model")
        && f.test.listing == af::listing_fingerprint(f);
    if !current && !listed {
        return None;
    }
    let proxy = f.kind == "cli_proxy";
    let d = &f.test.data;
    let n = d["model_count"].as_u64().unwrap_or(0) as usize;
    let mut r = col()
        .w_full()
        .gap(tk.r(0.25))
        .padding(tk.r(0.625))
        .radius(tk.r(0.625))
        .continuous_corners()
        .fill(tk.fg.alpha(0.04))
        .role("status");
    let li = |s: String| {
        text(s)
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .pl(tk.r(1.25))
            .wrap()
    };
    if !current {
        // The model changed after the test: the connection still stands.
        return Some(r.child(note(
            tk,
            &I::CIRCLE_CHECK,
            tc("settings:aiProvider.testOkConnected", n, &[]),
            emerald(tk),
        )));
    }
    match f.test.state {
        "running" => {
            r = r.child(
                text(t("settings:aiProvider.testing"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            )
        }
        "fail" => {
            r = r.child(
                text(tr(
                    "settings:aiProvider.testFailed",
                    &[("message", &f.test.message)],
                ))
                .font(tk.txs(400.0))
                .color(tk.destructive)
                .wrap(),
            )
        }
        "no_model" if proxy => {
            r = r.child(note(
                tk,
                &I::CIRCLE_CHECK,
                tc("settings:aiProvider.discovered", n, &[]),
                emerald(tk),
            ));
            let unusable = d["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| !m["unsupported_reason"].is_null())
                .count();
            if unusable > 0 {
                r = r.child(li(tc(
                    "settings:aiProvider.discoveredUnusable",
                    unusable,
                    &[],
                )));
            }
            if d["models_saved"].as_bool() == Some(true) {
                r = r.child(li(t("settings:aiProvider.discoveredSaved")));
            }
            match d["probe"]["reason"].as_str() {
                Some(reason @ ("model_not_listed" | "not_a_chat_model" | "unknown_family")) => {
                    r = r.child(probe_note(tk, reason, d));
                }
                _ => r = r.child(li(t("settings:aiProvider.discoveredChoose"))),
            }
        }
        "no_model" => match d["probe"]["reason"].as_str() {
            Some(reason @ ("model_not_listed" | "not_a_chat_model" | "unknown_family")) => {
                r = r
                    .child(note(
                        tk,
                        &I::CIRCLE_CHECK,
                        tc("settings:aiProvider.testOkConnected", n, &[]),
                        emerald(tk),
                    ))
                    .child(probe_note(tk, reason, d));
            }
            _ => {
                r = r
                    .child(note(
                        tk,
                        &I::TRIANGLE_ALERT,
                        tc("settings:aiProvider.testNoReply", n, &[]),
                        amber_soft(tk),
                    ))
                    .child(li(t("settings:aiProvider.testNoModel")));
            }
        },
        _ if d["check_kind"].as_str() == Some("binary_presence") => {
            r = r.child(
                text(t("settings:aiProvider.testOkBinary"))
                    .font(tk.txs(400.0))
                    .color(emerald(tk)),
            )
        }
        _ => {
            r = r.child(note(
                tk,
                &I::CIRCLE_CHECK,
                tc("settings:aiProvider.testOkConnected", n, &[]),
                emerald(tk),
            ));
            let probed = d["probe"]["status"].as_str() == Some("ok");
            if let Some(m) = d["probe"]["model"].as_str().filter(|_| probed) {
                r = r.child(li(tr(
                    "settings:aiProvider.testReplyChecked",
                    &[("model", m)],
                )));
            }
            if let Some(fmt) = d["probe"]["api_format"].as_str().filter(|_| probed) {
                r = r.child(li(tr(
                    "settings:aiProvider.testFormatUsed",
                    &[(
                        "format",
                        &t(&format!("settings:aiProvider.apiFormatName.{fmt}")),
                    )],
                )));
            }
            if d["models_saved"].as_bool() == Some(true) {
                r = r.child(li(t("settings:aiProvider.discoveredSaved")));
            }
            if let Some(fmt) = d["detected_api_format"].as_str() {
                let key = if d["api_format"].as_str() == Some("auto") {
                    "settings:aiProvider.testFormatDetected"
                } else {
                    "settings:aiProvider.testFormatSet"
                };
                r = r.child(li(tr(
                    key,
                    &[(
                        "format",
                        &t(&format!("settings:aiProvider.apiFormatName.{fmt}")),
                    )],
                )));
            }
            if d["tools_accepted"].as_bool() == Some(true) {
                r = r.child(li(t("settings:aiProvider.testToolsAccepted")));
            }
            for (cond, key) in [
                (
                    d["store_accepted"].as_bool() == Some(false),
                    "settings:aiProvider.testStoreRefused",
                ),
                (
                    d["store_accepted"].is_null() && af::omit_to_save(f) == Some(true),
                    "settings:aiProvider.testStoreOmitted",
                ),
                (
                    d["tools_accepted"].as_bool() == Some(false),
                    "settings:aiProvider.testToolsRefused",
                ),
            ] {
                if cond {
                    r = r.child(note(tk, &I::SHIELD_ALERT, t(key), amber_soft(tk)));
                }
            }
        }
    }
    Some(r)
}

fn probe_note(tk: &Tk, reason: &str, d: &Value) -> El {
    let key = match reason {
        "model_not_listed" => "settings:aiProvider.testModelNotListed",
        "not_a_chat_model" => "settings:aiProvider.testModelNotChat",
        _ => "settings:aiProvider.testModelUnknownFamily",
    };
    note(
        tk,
        &I::TRIANGLE_ALERT,
        tr(
            key,
            &[("model", d["probe"]["model"].as_str().unwrap_or(""))],
        ),
        amber_soft(tk),
    )
}

/// `runtimeSummary` of a cached check: (headline key under `settings:ai.status`, tone is error,
/// detail).
fn runtime_status(app: &App, name: &str) -> Option<(String, bool, Option<String>)> {
    let url = app
        .assistant
        .providers
        .ready()?
        .iter()
        .find(|p| p.name == name)?
        .base_url
        .clone();
    let (_, data) = app
        .assistant
        .runtime
        .iter()
        .find(|(n, v)| n == name && super::picker::data::stamped_for(v, &url))?;
    let status = data["providers"].as_array()?.first()?;
    let detail = status["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(match status["state"].as_str()? {
        "ready" => return None,
        "missing_executable" => ("notInstalled".into(), true, detail),
        "authentication_required" => ("signInNeeded".into(), false, detail),
        _ => ("error".into(), true, detail),
    })
}

/// A row of the subscription way: the mark on a quiet tile, the name, a status line, and a
/// trailing control.
fn agent_line(
    tk: &Tk,
    key: String,
    mark: El,
    name: String,
    status: Option<(String, bool)>,
    end: El,
) -> El {
    let mut info = col().grow(1.0).min_w(0.0).gap(tk.r(0.0625)).child(
        text(name.clone())
            .font(tk.tsm(500.0))
            .color(tk.fg)
            .truncate(),
    );
    if let Some((line, error)) = status {
        info = info.child(
            text(line)
                .font(tk.txs(400.0))
                .color(if error { tk.destructive } else { tk.muted_fg })
                .wrap()
                .role("status"),
        );
    }
    row()
        .key(key)
        .w_full()
        .gap(tk.r(0.75))
        .px(tk.r(0.5))
        .py(tk.r(0.4375))
        .radius(tk.r(0.625))
        .continuous_corners()
        .center_y()
        .role("listitem")
        .label(name)
        .child(
            row()
                .size(tk.r(2.0), tk.r(2.0))
                .center()
                .radius(tk.r(0.5))
                .continuous_corners()
                .fill(tk.fg.alpha(0.06))
                .a11y_hidden()
                .child(mark),
        )
        .child(info)
        .child(end)
}

/// The subscription way: the saved agents, each with **Use** (switch on if needed, ask before
/// an off-device agent, check it, then make it the chat's model), and the CLI proxy. Onboarding
/// picks one to save when setup finishes.
fn subscription(app: &App, tk: &Tk, host: Host, f: &AiForm) -> El {
    let slot = host.slot();
    let k = slot.key();
    let mut list = col().w_full().gap(tk.r(0.125)).role("list");
    if !host.live() {
        let mut group = col()
            .w_full()
            .gap(tk.r(0.125))
            .role("radiogroup")
            .label(t("assistant:setup.way.app.which"));
        for (name, label, url) in AGENTS {
            let on = f.agent == Some(name);
            let mark = super::picker::view::brand_mark(
                tk,
                super::picker::data::icon_key_of(name, Some(label), url),
                tk.r(1.125),
            )
            .unwrap_or_else(el);
            group = group.child(
                row()
                    .key(format!("{k}-agent-{name}"))
                    .w_full()
                    .gap(tk.r(0.75))
                    .px(tk.r(0.5))
                    .py(tk.r(0.4375))
                    .radius(tk.r(0.625))
                    .continuous_corners()
                    .center_y()
                    .fill(if on {
                        tk.fg.alpha(0.08)
                    } else {
                        rune::Color::TRANSPARENT
                    })
                    .hover(tk.fg.alpha(if on { 0.08 } else { 0.05 }))
                    .role("radio")
                    .checked(on)
                    .label(label.to_owned())
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |a: &mut App| {
                        let f = af::form_mut(a, Slot::Onboarding);
                        f.agent = Some(name);
                        f.preset = None;
                        f.kind = "remote".into();
                        f.name = rune::TextEdit::new(label);
                        f.base_url = rune::TextEdit::new(url);
                    })
                    .child(
                        row()
                            .size(tk.r(2.0), tk.r(2.0))
                            .center()
                            .radius(tk.r(0.5))
                            .continuous_corners()
                            .fill(tk.fg.alpha(0.06))
                            .a11y_hidden()
                            .child(mark),
                    )
                    .child(
                        oneline::revealed(label.to_owned(), Cut::End)
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .grow(1.0),
                    )
                    .child(if on {
                        ic(&I::CHECK, tk.r(1.0), tk.fg).a11y_hidden()
                    } else {
                        el()
                    }),
            );
        }
        let maple = preset("maple").unwrap();
        let chosen = f.preset == Some(maple.id) && f.route == Some("app");
        let mut c = col()
            .w_full()
            .gap(tk.r(0.75))
            .child(group.child(maple_line(tk, k, f)));
        if chosen {
            c = c.child(details(app, tk, host, f, maple));
        }
        if f.agent.is_some() {
            c = c.child(privacy(tk, host, f)).child(note(
                tk,
                &I::INFO,
                t("assistant:setup.checkLater"),
                tk.muted_fg,
            ));
        }
        return c;
    }
    let agents: Vec<Provider> = {
        let mut v: Vec<Provider> = app
            .assistant
            .providers
            .ready()
            .into_iter()
            .flatten()
            .filter(|p| p.is_cli())
            .cloned()
            .collect();
        // An app whose row this book no longer has (removed in Settings) is still offered:
        // **Use** writes its row again (`checks::set_up`).
        if let crate::app::Load::Ready(all) = &app.assistant.providers {
            let rows: Vec<(String, String)> = all
                .iter()
                .map(|p| (p.name.clone(), p.base_url.clone()))
                .collect();
            for (name, label, url) in missing_agents(&rows) {
                v.extend(Provider::parse_list(&serde_json::json!({"providers": [{
                    "name": name, "display_name": label, "base_url": url,
                    "kind": "remote", "enabled": true, "set_up": false,
                }]})));
            }
        }
        let order = |p: &Provider| {
            AGENTS
                .iter()
                .position(|(_, _, u)| p.base_url == *u)
                .unwrap_or(AGENTS.len())
        };
        v.sort_by_key(order);
        v
    };
    if agents.is_empty() && !matches!(app.assistant.providers, crate::app::Load::Ready(_)) {
        list = list.child(muted(tk, t("settings:ai.loadingProviders")).px(tk.r(0.5)));
    }
    for (i, p) in agents.iter().enumerate() {
        let name = p.label();
        let status = runtime_status(app, &p.name);
        let pending = super::checks::busy(app, &p.name)
            && app
                .assistant
                .checks
                .starting
                .as_deref()
                .is_none_or(|n| n == p.name);
        // "Checking…", "Offline", or this agent's failure; else what its last check found.
        let line = match super::checks::setup_status(app, &p.name) {
            Some(l) => Some(l),
            None => status.as_ref().map(|(key, error, detail)| {
                let mut line = t(&format!("settings:ai.status.{key}"));
                if let Some(d) = detail {
                    line = format!("{line} · {}", d.replace('`', ""));
                }
                (line, *error)
            }),
        };
        let label = if status.is_some() || line.as_ref().is_some_and(|(_, e)| *e) {
            t("assistant:setup.retry")
        } else {
            t("assistant:setup.use")
        };
        let enabled = !pending
            && app.assistant.checks.starting.is_none()
            && app.assistant.checks.runtime_pending.is_empty()
            && app.prefs.ai_features;
        let pname = p.name.clone();
        let use_btn = button::button_busy(
            tk,
            format!("{k}-use-{i}"),
            Variant::Outline,
            Size::Xs,
            pending,
            None,
            &label,
            enabled,
        )
        .label(tr("assistant:setup.useAria", &[("name", &name)]))
        .press_if(enabled, move |s: &mut App| super::checks::set_up(s, &pname));
        list = list.child(agent_line(
            tk,
            format!("{k}-row-{i}"),
            super::picker::provider_glyph(tk, p, tk.r(1.125)),
            name,
            line,
            use_btn,
        ));
    }
    // The CLI proxy: one address serving the subscriptions signed in to it.
    let proxy = preset("cli-proxy").unwrap();
    let chosen = f.preset == Some(proxy.id);
    list = list.child(agent_line(
        tk,
        format!("{k}-row-proxy"),
        ic(&I::PLUG, tk.r(1.0), tk.muted_fg),
        proxy.label.to_owned(),
        Some((t("assistant:setup.proxyLine"), false)),
        if chosen {
            ic(&I::CHECK, tk.r(1.0), tk.fg).a11y_hidden()
        } else {
            button::button(
                tk,
                format!("{k}-proxy"),
                Variant::Outline,
                Size::Xs,
                None,
                &t("assistant:setup.setUp"),
                true,
            )
            .label(tr("assistant:setup.useAria", &[("name", proxy.label)]))
            .on_press(move |a: &mut App| af::apply_preset(a, slot, proxy))
        },
    ));
    list = list.child(maple_line(tk, k, f));
    let maple = preset("maple").unwrap();
    let mut c = col().w_full().gap(tk.r(0.75)).child(list);
    if chosen {
        c = c.child(details(app, tk, host, f, proxy));
    } else if f.preset == Some(maple.id) && f.route == Some("app") {
        c = c.child(details(app, tk, host, f, maple));
    }
    c
}

/// Maple in the subscription way: a Maple plan reached through Maple Work's Local API, which
/// needs a key made there, so **Set up** opens the Maple preset's fields here (the same preset
/// as under "With an API key").
fn maple_line(tk: &Tk, k: &str, f: &AiForm) -> El {
    let maple = preset("maple").unwrap();
    let slot = match k {
        "set-aif" => Slot::Settings,
        "onb-ai" => Slot::Onboarding,
        _ => Slot::Assistant,
    };
    let chosen = f.preset == Some(maple.id) && f.route == Some("app");
    agent_line(
        tk,
        format!("{k}-row-maple"),
        super::picker::view::brand_mark(tk, Some("maple"), tk.r(1.125)).unwrap_or_else(el),
        maple.label.to_owned(),
        Some((t("assistant:setup.mapleLine"), false)),
        if chosen {
            ic(&I::CHECK, tk.r(1.0), tk.fg).a11y_hidden()
        } else {
            button::button(
                tk,
                format!("{k}-maple"),
                Variant::Outline,
                Size::Xs,
                None,
                &t("assistant:setup.setUp"),
                true,
            )
            .label(tr("assistant:setup.useAria", &[("name", maple.label)]))
            .on_press(move |a: &mut App| {
                af::apply_preset(a, slot, maple);
                // Stays in this way: the same preset, chosen from the subscriptions.
                af::form_mut(a, slot).route = Some("app");
                af::form_mut(a, slot).agent = None;
            })
        },
    )
}

/// Settings › Edit provider: the saved provider's fields in one column.
fn edit_panel(app: &App, tk: &Tk, f: &AiForm) -> El {
    let host = Host::Settings;
    let slot = host.slot();
    let mut c = col()
        .key("set-aif-edit")
        .w_full()
        .gap(tk.r(1.0))
        .child(name_field(tk, slot, f))
        .child(url_field(tk, slot, f))
        .child(key_field(tk, slot, f));
    if af::effective_kind(f) != "local" {
        c = c.child(privacy(tk, host, f));
    }
    let _ = app;
    c.child(model_field(tk, slot, f))
        .child(test_area(tk, host, f))
        .child(advanced(tk, slot, f, false, false, false, false))
}

#[cfg(test)]
mod missing_tests {
    use super::missing_agents;

    fn rows(r: &[(&str, &str)]) -> Vec<(String, String)> {
        r.iter().map(|(n, u)| ((*n).into(), (*u).into())).collect()
    }

    /// An app is missing when no row has its endpoint, whatever the row is called; its name is
    /// Kassiber's own unless another row holds it.
    #[test]
    fn missing_apps_take_a_name_no_row_holds() {
        let names = |r: &[(&str, &str)]| -> Vec<String> {
            missing_agents(&rows(r))
                .into_iter()
                .map(|(n, _, _)| n)
                .collect()
        };
        assert_eq!(names(&[]), ["claude", "codex", "copilot", "opencode"]);
        assert_eq!(
            names(&[
                ("codex-cli", "CODEX-CLI://default"),
                ("claude", "claude-cli://default")
            ]),
            ["copilot", "opencode"]
        );
        assert_eq!(
            names(&[
                ("claude", "claude-cli://default"),
                ("copilot", "copilot-cli://default"),
                ("opencode", "opencode-cli://default"),
                ("codex", "https://llm.example.net/v1"),
                ("codex-2", "http://localhost:8080/v1"),
            ]),
            ["codex-3"]
        );
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::app::{App, Load};
    use crate::settings::aiform::{self as af, Slot};

    /// A request that would reach a provider, or change what one may be sent: the test, the
    /// runtime check and model listing (unless `cached_only`, a display read of an earlier
    /// result), the acknowledgement, and any provider write.
    fn contacts_provider(kind: &str, args: &Value) -> bool {
        match kind {
            "ai.list_models" | "ai.provider_runtime.status" => {
                args["cached_only"].as_bool() != Some(true)
            }
            k => {
                k == "ai.test_connection"
                    || k == "ai.chat"
                    || k.starts_with("ai.providers.") && k != "ai.providers.list"
            }
        }
    }

    fn providers() -> Load<Vec<super::Provider>> {
        let row = |name: &str, label: &str, url: &str, kind: &str| {
            json!({"name": name, "display_name": label, "base_url": url, "kind": kind,
                   "enabled": true, "last_checked_at": "2026-12-01T10:00:00Z"})
        };
        let mut list = vec![row(
            "ollama",
            "Ollama",
            "http://localhost:11434/v1",
            "local",
        )];
        for (name, label, url) in super::AGENTS {
            list.push(row(name, label, url, "remote"));
        }
        Load::Ready(super::Provider::parse_list(&json!({ "providers": list })))
    }

    /// Mounts the app on a disposable, daemon-less state, lets `setup` choose what a user
    /// would, draws it for two seconds and returns every request it sent.
    fn sent_by(setup: fn(&mut App)) -> (Vec<(String, Value)>, String) {
        let app = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            poll: Some(crate::poll),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new(
                "Kassiber",
                (1440.0, 900.0),
                crate::app::tests::quiet_app,
                crate::view,
            )
        });
        let mut rt = app.headless_runtime((1440.0, 900.0), rune::Env::new(true, 1.0));
        let a = &mut rt.state;
        a.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Test".into(),
            ..Default::default()
        });
        a.locked = false;
        a.prefs.ai_features = true;
        a.assistant.providers = providers();
        setup(a);
        for _ in 0..120 {
            rt.frame(1.0 / 60.0);
        }
        crate::i18n::set_lang(rt.state.prefs.lang);
        let tree = rt.accessibility_json().to_string();
        (std::mem::take(&mut rt.state.sent), tree)
    }

    fn page(a: &mut App) {
        a.navigate("/assistant");
    }

    fn docked(a: &mut App) {
        a.navigate("/overview");
        a.prefs.right_panel_open = true;
        a.assistant.tab_open = true;
    }

    fn settings(a: &mut App) {
        crate::settings::open_section(a, "assistant-ai");
        af::open_add(a);
    }

    fn onboarding(a: &mut App) {
        a.onboarding.identity = None;
        crate::onboarding::enter_welcome_with(a, false);
        crate::onboarding::begin_setup(a);
        a.onboarding.step = 2;
        a.onboarding.form.backend_mode = Some(crate::onboarding::model::BackendMode::Default);
    }

    /// Drawing the setup, opening each way and choosing a server, an app or a service, in
    /// every host, sends nothing that reaches a provider: only Test connection and an agent's
    /// Use do (and onboarding, which has no book yet, never does).
    #[test]
    fn showing_and_choosing_contacts_no_provider() {
        type Case = (&'static str, fn(&mut App));
        let cases: &[Case] = &[
            ("page", page),
            ("page local", |a| {
                page(a);
                af::scene_pick(a, Slot::Assistant, "local", "ollama");
            }),
            ("page other server", |a| {
                page(a);
                af::scene_pick(a, Slot::Assistant, "local", "openai-compatible");
            }),
            ("page subscription", |a| {
                page(a);
                af::choose_route(a, Slot::Assistant, "app");
            }),
            ("page proxy", |a| {
                page(a);
                af::scene_pick(a, Slot::Assistant, "app", "cli-proxy");
            }),
            ("page api", |a| {
                page(a);
                af::scene_pick(a, Slot::Assistant, "api", "openai");
            }),
            ("docked", docked),
            ("docked local", |a| {
                docked(a);
                af::scene_pick(a, Slot::Assistant, "local", "lmstudio");
            }),
            ("settings", settings),
            ("settings subscription", |a| {
                settings(a);
                af::choose_route(a, Slot::Settings, "app");
            }),
            ("settings api", |a| {
                settings(a);
                af::scene_pick(a, Slot::Settings, "api", "openrouter");
            }),
            ("onboarding", onboarding),
            ("onboarding local", |a| {
                onboarding(a);
                af::scene_pick(a, Slot::Onboarding, "local", "ollama");
            }),
            ("onboarding subscription", |a| {
                onboarding(a);
                af::choose_route(a, Slot::Onboarding, "app");
                a.onboarding.form.ai.agent = Some("claude");
            }),
            ("onboarding api", |a| {
                onboarding(a);
                af::scene_pick(a, Slot::Onboarding, "api", "openai");
            }),
        ];
        for (name, setup) in cases {
            let (sent, tree) = sent_by(*setup);
            // Not vacuous: the setup is on screen.
            let shown = crate::i18n::t("assistant:setup.way.local.title");
            assert!(tree.contains(&shown), "{name}: the setup is drawn");
            let bad: Vec<_> = sent
                .iter()
                .filter(|(k, args)| contacts_provider(k, args))
                .collect();
            assert!(bad.is_empty(), "{name}: {bad:?}");
        }
    }

    /// The setup's own buttons stay the only way out: Test connection sends the one test, and
    /// onboarding's copy sends nothing even when its test or save is pressed.
    #[test]
    fn only_the_test_press_contacts_and_onboarding_never_does() {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.ai_features = true;
        app.assistant.providers = providers();
        af::scene_pick(&mut app, Slot::Assistant, "local", "ollama");
        assert!(app.sent.iter().all(|(k, a)| !contacts_provider(k, a)));
        af::handle_test(&mut app, Slot::Assistant);
        let tests: Vec<_> = app
            .sent
            .iter()
            .filter(|(k, a)| contacts_provider(k, a))
            .collect();
        assert_eq!(tests.len(), 1, "{tests:?}");
        assert_eq!(tests[0].0, "ai.test_connection");
        assert_eq!(
            tests[0].1["provider"], "ollama",
            "the seeded row is tested, not a copy"
        );

        let mut app = crate::app::tests::quiet_app();
        af::scene_pick(&mut app, Slot::Onboarding, "api", "openai");
        af::form_mut(&mut app, Slot::Onboarding).api_key = rune::TextEdit::new("sk-test");
        af::form_mut(&mut app, Slot::Onboarding).remote_ack = true;
        af::handle_test(&mut app, Slot::Onboarding);
        af::submit(&mut app, Slot::Onboarding);
        assert!(app.sent.is_empty(), "{:?}", app.sent);
    }
}
