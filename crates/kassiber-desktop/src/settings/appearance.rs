//! Appearance (AppearanceSettingsPanel.tsx): theme, denomination, interface scale, language,
//! and the assistant dock while AI features are on. Every choice drives `app.prefs`.

use rune::{El, col};

use super::controls::{desc, group, opt, select, srow_a};
use crate::app::{App, Currency, ThemeMode};
use crate::i18n::{Lang, t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{segment_with_icon, segmented};

fn theme_picker(app: &App, tk: &Tk) -> El {
    let option = |mode, label, icon| {
        let selected = app.prefs.theme == mode;
        segment_with_icon(
            tk,
            &format!("set-theme-{mode:?}"),
            t(label),
            selected,
            Some(icon),
        )
        .role("radio")
        .focus_selected(selected)
        .on_press(move |a: &mut App| a.prefs.theme = mode)
    };
    segmented(
        tk,
        vec![
            option(ThemeMode::Light, "settings:appearance.theme.light", &I::SUN),
            option(ThemeMode::Dark, "settings:appearance.theme.dark", &I::MOON),
            option(
                ThemeMode::System,
                "settings:appearance.theme.system",
                &I::MONITOR,
            ),
        ],
    )
    .key("set-theme")
    .role("radiogroup")
    .label(t("settings:appearance.theme.title"))
    .focus_group()
}

pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let denom = select(
        app,
        tk,
        layer,
        "set-denom",
        &t("settings:appearance.denomination.title"),
        if app.prefs.currency == Currency::Fiat {
            "eur"
        } else {
            "btc"
        },
        vec![
            opt("eur", t("settings:appearance.denomination.euro")),
            opt("btc", t("settings:appearance.denomination.bitcoin")),
        ],
        true,
        None,
        |a, v| {
            a.prefs.currency = if v == "eur" {
                Currency::Fiat
            } else {
                Currency::Btc
            }
        },
    );
    let pct = (app.prefs.scale * 100.0).round() as u32;
    let scales: Vec<_> = (0..=8)
        .map(|i| 80 + i * 5)
        .map(|p| {
            let label = if p as f32 == (crate::app::DEFAULT_SCALE * 100.0).round() {
                tr(
                    "settings:appearance.scale.defaultValue",
                    &[("percent", &p.to_string())],
                )
            } else {
                tr(
                    "settings:appearance.scale.value",
                    &[("percent", &p.to_string())],
                )
            };
            opt(p.to_string(), label)
        })
        .collect();
    let scale = select(
        app,
        tk,
        layer,
        "set-scale",
        &t("settings:appearance.scale.title"),
        &pct.to_string(),
        scales,
        true,
        None,
        |a, v| {
            if let Ok(p) = v.parse::<f32>() {
                a.prefs.scale = p / 100.0;
            }
        },
    );
    let lang = select(
        app,
        tk,
        layer,
        "set-lang",
        &t("settings:appearance.language.title"),
        app.prefs.language_choice.map_or("system", Lang::code),
        std::iter::once(opt("system", t("settings:appearance.language.system")))
            .chain(Lang::ALL.iter().map(|l| opt(l.code(), l.label())))
            .collect(),
        true,
        None,
        |a, v| a.prefs.choose_language(Lang::parse(v)),
    );
    let display = group()
        .title(t("settings:appearance.displayGroup"))
        .row(srow_a(
            app,
            tk,
            t("settings:appearance.theme.title"),
            None,
            vec![theme_picker(app, tk)],
            Some("theme"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:appearance.scale.title"),
            None,
            vec![scale],
            Some("interfaceScale"),
        ))
        .build(app, tk);
    let locale = group()
        .title(t("settings:appearance.localeGroup"))
        .row(srow_a(
            app,
            tk,
            t("settings:appearance.language.title"),
            None,
            vec![lang],
            Some("language"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:appearance.denomination.title"),
            None,
            vec![denom],
            Some("denomination"),
        ))
        .build(app, tk);
    let mut page = col().w_full().gap(tk.r(1.5)).child(locale).child(display);
    if app.prefs.ai_features {
        let closed = select(
            app,
            tk,
            layer,
            "set-closed-bar",
            &t("settings:appearance.assistantDock.closedBar"),
            app.settings.prefs.closed_bar,
            vec![
                opt(
                    "composer",
                    t("settings:appearance.assistantDock.closedBarComposer"),
                ),
                opt(
                    "launcher",
                    t("settings:appearance.assistantDock.closedBarLauncher"),
                ),
                opt(
                    "hidden",
                    t("settings:appearance.assistantDock.closedBarHidden"),
                ),
            ],
            true,
            None,
            |a, v| {
                a.settings.prefs.closed_bar = match v {
                    "composer" => "composer",
                    "launcher" => "launcher",
                    _ => "hidden",
                }
            },
        );
        let mut dock = group()
            .anchor("assistantDock")
            .title(t("settings:appearance.assistantDock.title"))
            .row(srow_a(
                app,
                tk,
                t("settings:appearance.assistantDock.closedBar"),
                desc(
                    tk,
                    t("settings:appearance.assistantDock.closedBarDescription"),
                ),
                vec![closed],
                None,
            ));
        if app.settings.prefs.closed_bar != "hidden" {
            let pos = select(
                app,
                tk,
                layer,
                "set-dock-pos",
                &t("settings:appearance.assistantDock.position"),
                app.settings.prefs.dock_position,
                vec![
                    opt("left", t("settings:appearance.assistantDock.positionLeft")),
                    opt(
                        "center",
                        t("settings:appearance.assistantDock.positionCenter"),
                    ),
                    opt(
                        "right",
                        t("settings:appearance.assistantDock.positionRight"),
                    ),
                ],
                true,
                None,
                |a, v| {
                    a.settings.prefs.dock_position = match v {
                        "left" => "left",
                        "center" => "center",
                        _ => "right",
                    }
                },
            );
            dock = dock.row(srow_a(
                app,
                tk,
                t("settings:appearance.assistantDock.position"),
                None,
                vec![pos],
                None,
            ));
        }
        page = page.child(dock.build(app, tk));
    }
    page
}
