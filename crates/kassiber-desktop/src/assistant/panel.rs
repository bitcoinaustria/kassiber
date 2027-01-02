//! The right panel (RightPanel.tsx, AssistantPanel.tsx): docked beside the page inside the page
//! frame, a sheet over the page below 1023 pt. Its tab bar holds the Assistant tab, the panel's
//! own surfaces (Changes, Logs; `reports::diag::surfaces`) and any open transactions' tabs,
//! `+` (Open in side panel), the assistant's actions and Maximize; a panel without tabs shows
//! the launcher.
//!
//! While a transaction's details are in front, `txdetail` draws the panel (its own tab bar, which
//! takes this module's tabs through `detail_bar_tab`); this module draws it while the assistant,
//! a surface or the launcher is in front, with a shared resize edge and maximize flag. Chat remembers its own width.

use rune::{Color, Cx, Drag, El, Key, KeyEvent, Phase, Tx, col, el, row, text};

use super::composer::{self, Opts};
use super::empty::{self, Host};
use super::{Front, Menu, Surface, page, pdf};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::{DEFAULT_WIDTH, MAX_WIDTH, MIN_WIDTH, SHEET_BELOW};
use crate::ui::popup::TriggerExt;
use crate::ui::{Cut, ic, oneline};

/// Whether this module draws the panel now (otherwise `txdetail` does, or it is closed).
pub fn in_front(app: &App) -> bool {
    super::panel_shown(app) && super::front(app) != Some(Front::Detail)
}

fn surface(app: &App) -> bool {
    matches!(super::front(app), Some(Front::Surface(_)))
}

pub(super) fn width(app: &App, window: f32) -> f32 {
    clamp(
        if surface(app) {
            app.detail.width
        } else {
            app.assistant.panel_width
        },
        window,
    )
}

fn set_width(app: &mut App, width: Option<f32>) {
    if surface(app) {
        app.detail.width = clamp(width.unwrap_or(DEFAULT_WIDTH), app.shell.window_w);
    } else {
        app.assistant.panel_width = clamp(width.unwrap_or(MIN_WIDTH), app.shell.window_w);
    }
}

fn clamp(w: f32, window: f32) -> f32 {
    // The page keeps at least 480 pt beside the docked panel.
    let max = if window > 0.0 {
        (window - 480.0).max(MIN_WIDTH)
    } else {
        MAX_WIDTH
    };
    w.clamp(MIN_WIDTH, MAX_WIDTH.min(max)).round()
}

/// The panel, docked (`Some`) or as a sheet in `layer` (`None`).
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    if !in_front(app) {
        return None;
    }
    let window = cx
        .layout_size("sh-root")
        .map(|[w, _]| w)
        .unwrap_or(app.shell.window_w);
    let sheet = window > 0.0 && window < SHEET_BELOW && !super::expanded(app);
    let front = super::front(app);
    let split =
        (front == Some(Front::Assistant) && pdf::active(app)).then(|| pdf::Split::new(app, cx, tk));
    let front_label = match front {
        Some(Front::Files) => t("assistant:workspace.title"),
        Some(Front::Assistant) => t("assistant:panel.title"),
        Some(Front::Surface(s)) => s.label(),
        _ => String::new(),
    };
    let aside_label = if front_label.is_empty() {
        t("assistant:panel.sideLabel")
    } else {
        format!("{}: {front_label}", t("assistant:panel.sideLabel"))
    };
    let mut panel = col()
        .key("asst-panel")
        .on_key_preview(cycle_key)
        .role("complementary")
        .label(aside_label)
        .h_full()
        .min_h(0.0)
        .fill(if sheet { tk.popover } else { tk.background });
    // Keep the modal sheet below its own tab menus and other overlays.
    let panel_layer = layer.len();
    if split.is_some() {
        pdf::menu(app, tk, layer);
    }
    if let Some(split) = &split
        && split.only_pdf(app)
    {
        return Some(
            row()
                .key("asst-dock")
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .h_full()
                .child(split.view(app, tk)),
        );
    }
    panel = panel.child(tab_bar(
        app,
        tk,
        sheet,
        split.as_ref().is_some_and(|s| s.compact),
        layer,
    ));
    panel = match front {
        Some(Front::Files) => panel.child(super::workspace::view(app, tk)),
        Some(Front::Assistant) => panel.child(body(app, cx, tk, sheet, layer)),
        Some(Front::Surface(s)) => {
            panel.child(crate::reports::diag::surfaces::view(app, cx, tk, s, layer))
        }
        _ => panel.child(launcher(app, tk)),
    };
    if sheet {
        layer.insert(
            panel_layer,
            crate::shell::sheet_backdrop(tk, "asst-sheet-scrim")
                .on_press(super::hide_panel)
                .role("none"),
        );
        let w = width(app, window).min((window - 48.0).max(0.0));
        // Its own layer root on the right edge below the title bar, so it slides in and out
        // itself.
        layer.insert(
            panel_layer + 1,
            panel
                .pin(
                    None,
                    Some(crate::shell::window_top_inset()),
                    Some(0.0),
                    Some(0.0),
                )
                .w(w)
                .min_w(w.min(MIN_WIDTH))
                .border_sides([0.0, 0.0, 0.0, 1.0], tk.border)
                .box_shadow(rune::Shadow {
                    blur: 15.0,
                    y: 10.0,
                    color: Color::BLACK.alpha(0.05),
                    ..Default::default()
                })
                .transition(crate::shell::sheet_enter(tk))
                .modal(true, super::hide_panel),
        );
        return None;
    }
    let mut outer = row().key("asst-dock").h_full().min_h(0.0);
    outer = if super::expanded(app) {
        outer.w(0.).min_w(0.).grow(1.)
    } else if app.detail.maximized {
        // Maximized: the panel takes the whole page column (the page squeezes to nothing).
        let w = cx.layout_size("app-main").map(|[w, _]| w).unwrap_or(0.0)
            + cx.layout_size("asst-dock")
                .map(|[w, _]| w)
                .unwrap_or_else(|| width(app, window));
        outer.w(w).min_w(w)
    } else {
        let w = width(app, window);
        outer
            .w(w)
            .min_w(w)
            .border_sides([0.0, 0.0, 0.0, 1.0], tk.border)
    };
    // The resize handle is absent when expanded. Keep the conversation in
    // the first child slot so Rune retains the same scroll viewport.
    if let Some(split) = split {
        return Some(split.with_chat(app, tk, outer, panel));
    }
    outer = outer.child(panel.grow(1.0).min_w(0.0));
    if !app.detail.maximized {
        outer = outer.child(resize_handle(tk));
    }
    Some(outer)
}

/// The left-edge separator: drag, arrows, Home/End, Enter or a double press resets.
fn resize_handle(tk: &Tk) -> El {
    el().key("asst-resize")
        .w(12.0)
        .h_full()
        .absolute(-6.0, 0.0)
        .role("separator")
        .label(t("assistant:panel.resize"))
        .focusable(true)
        .cursor(rune::Cursor::ResizeColumn)
        .on_drag(|a: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => a.detail.drag_from = Some((width(a, a.shell.window_w), 0.0)),
            Phase::Move | Phase::Up => {
                tx.instant();
                if let Some((start, _)) = a.detail.drag_from {
                    set_width(a, Some(start - d.dx));
                }
                if d.phase == Phase::Up {
                    a.detail.drag_from = None;
                }
            }
        })
        .on_double_press(|a: &mut App, tx: &mut Tx| {
            tx.instant();
            set_width(a, None)
        })
        .on_key(|a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let w = width(a, a.shell.window_w);
            let next = match ev.key {
                Key::Left => w + 16.0,
                Key::Right => w - 16.0,
                Key::Home => MIN_WIDTH,
                Key::End => MAX_WIDTH,
                Key::Enter => {
                    tx.instant();
                    set_width(a, None);
                    return true;
                }
                _ => return false,
            };
            tx.instant();
            set_width(a, Some(next));
            true
        })
        .child(
            el().w(1.0)
                .h_full()
                .ml(tk.r(0.375))
                .fill(Color::TRANSPARENT)
                .hover(tk.ring),
        )
}

/// The tab bar's ghost icon button (1.75 rem, the size of icon buttons in rows and bars).
pub(crate) fn icon_xs(tk: &Tk, key: &str, glyph: &'static rune::Icon, label: String) -> El {
    crate::ui::button::icon_button(
        tk,
        key,
        crate::ui::button::Variant::Ghost,
        tk.r(1.75),
        glyph,
        tk.r(0.875),
        label,
    )
}

/// Arrow keys on a tab: the neighbouring tab of the panel comes forward (with wrap).
pub(crate) fn step_tab(a: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let step: isize = match ev.key {
        Key::Right => 1,
        Key::Left => -1,
        _ => return false,
    };
    cycle(a, step, tx)
}

pub(crate) fn cycle_key(a: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    ev.key == Key::Tab
        && ev.mods.ctrl
        && !ev.mods.alt
        && !ev.mods.logo
        && !a.locked
        && !crate::settings::showing(a)
        && a.shell.popup.is_none()
        && a.native.prompt.is_none()
        && a.native.commands.is_none()
        && a.detail.tab_menu.is_none()
        && a.assistant.menu.is_none()
        && (super::panel_shown(a) || super::detail_in_view(a))
        && cycle(a, if ev.mods.shift { -1 } else { 1 }, tx)
}

// The assistant treats Details as one surface. Expand it into its visible
// transaction tabs for keyboard navigation, in exactly the order displayed.
fn cycle(a: &mut App, step: isize, tx: &mut Tx) -> bool {
    let mut tabs = if super::hosts_panel(a) {
        super::tabs(a)
    } else {
        vec![Front::Detail]
    };
    let current = if super::hosts_panel(a) {
        super::front(a)
    } else {
        Some(Front::Detail)
    };
    let details = if tabs.last() == Some(&Front::Detail) {
        tabs.pop();
        a.detail.tabs.len().max(1)
    } else {
        0
    };
    let n = tabs.len() + details;
    if n < 2 {
        return false;
    }
    let cur = tabs
        .iter()
        .position(|t| Some(*t) == current)
        .unwrap_or(tabs.len() + a.detail.active_tab);
    let next = (cur as isize + step).rem_euclid(n as isize) as usize;
    let f = tabs.get(next).copied().unwrap_or(Front::Detail);
    let key = match f {
        Front::Files => "asst-files-tab".to_owned(),
        Front::Assistant => "asst-tab-label".to_owned(),
        Front::Surface(s) => format!("asst-stab-{}-label", s.id()),
        Front::Detail => {
            let i = next - tabs.len();
            crate::txdetail::activate(a, i);
            format!("txd-tab-label-{i}")
        }
    };
    // Change the record and all its financial details in the same frame.
    tx.instant();
    super::set_front(a, f);
    tx.focus_when_shown(key, true);
    true
}

/// `PanelTab`: a compact chip, filled while in front; its icon turns into the close mark on
/// hover; Delete or Backspace on the tab closes it.
#[allow(clippy::too_many_arguments)]
fn chip_tab(
    app: &App,
    tk: &Tk,
    key: &str,
    which: Front,
    glyph: &'static rune::Icon,
    label: String,
    close_label: String,
    close_title: String,
    close: fn(&mut App),
) -> El {
    let active = in_front(app) && super::front(app) == Some(which);
    let hover = app.assistant.tab_hover == Some(which);
    row()
        .key(key.to_owned())
        .h(tk.r(1.5))
        .max_w(tk.r(11.0))
        .shrink()
        .pl(tk.r(0.25))
        .pr(tk.r(0.5))
        .gap(tk.r(0.125))
        .center_y()
        .radius(tk.r(0.375))
        .fill(if active {
            tk.accent
        } else {
            Color::TRANSPARENT
        })
        .hover(if active {
            tk.accent
        } else {
            tk.accent.alpha(0.6)
        })
        .on_hover_change(move |a: &mut App, on: bool, tx: &mut Tx| {
            if which == Front::Assistant {
                super::context::hover(a, on, tx);
            }
            if on {
                a.assistant.tab_hover = Some(which);
            } else if a.assistant.tab_hover == Some(which) {
                a.assistant.tab_hover = None;
            }
        })
        // A middle click closes the tab as its × does (`onAuxClick`), focus untouched.
        .on_middle_press(move |a: &mut App, _: &mut Tx| {
            close(a);
            a.assistant.tab_hover = None;
        })
        .child(
            row()
                .key(format!("{key}-close"))
                .size(tk.r(1.0), tk.r(1.0))
                .center()
                .radius(tk.r(0.25))
                .hover(tk.muted)
                .role("button")
                .label(close_label)
                .help(close_title)
                .on_press(move |a: &mut App| {
                    close(a);
                    a.assistant.tab_hover = None;
                })
                .child(ic(
                    if hover { &I::X } else { glyph },
                    tk.r(0.75),
                    if active { tk.fg } else { tk.muted_fg },
                )),
        )
        .child(
            row()
                .key(format!("{key}-label"))
                .h_full()
                .shrink()
                .center_y()
                .radius(tk.r(0.25))
                .role("tab")
                .checked(active)
                .label(label.clone())
                .focusable(active)
                .on_focus_change(move |a: &mut App, on, tx| {
                    if which == Front::Assistant {
                        super::context::focus(a, on, tx);
                    }
                })
                .on_press(move |a: &mut App| super::set_front(a, which))
                .on_key(
                    move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                        Key::Delete | Key::Backspace => {
                            close(a);
                            true
                        }
                        _ => step_tab(a, ev, tx),
                    },
                )
                .child(
                    oneline::revealed(label, Cut::End)
                        .font(tk.txs(400.0))
                        .color(if active { tk.fg } else { tk.muted_fg }),
                ),
        )
}

/// The Assistant tab. Its close hides the assistant (`setAssistantPanelOpen(false)`).
pub fn assistant_tab(app: &App, tk: &Tk) -> El {
    let close = format!("{} (⌘I)", t("assistant:panel.close"));
    chip_tab(
        app,
        tk,
        "asst-tab",
        Front::Assistant,
        &I::SPARKLES,
        t("assistant:panel.title"),
        t("assistant:panel.close"),
        close,
        |a| {
            a.assistant.thread.pdf = Default::default();
            a.assistant.tab_open = false;
        },
    )
}

/// A surface's tab (Changes, Logs).
fn surface_tab(app: &App, tk: &Tk, s: Surface) -> El {
    let label = s.label();
    let close_label = tr("assistant:panel.closeTab", &[("label", &label)]);
    let close: fn(&mut App) = match s {
        Surface::Changes => |a| super::close_surface(a, Surface::Changes),
        Surface::Logs => |a| super::close_surface(a, Surface::Logs),
    };
    chip_tab(
        app,
        tk,
        &format!("asst-stab-{}", s.id()),
        Front::Surface(s),
        s.icon(),
        label,
        close_label.clone(),
        close_label,
        close,
    )
}

/// The panel's tabs before the details' (assistant, then surfaces), as chips.
fn own_tabs(app: &App, tk: &Tk) -> Vec<El> {
    super::tabs(app)
        .into_iter()
        .filter_map(|f| match f {
            Front::Assistant => Some(assistant_tab(app, tk)),
            Front::Files => {
                let active = super::front(app) == Some(f);
                let label = t("assistant:workspace.title");
                Some(
                    row()
                        .key("asst-files-tab")
                        .h(tk.r(1.5))
                        .px(tk.r(0.5))
                        .gap(tk.r(0.375))
                        .center_y()
                        .radius(tk.r(0.375))
                        .fill(if active {
                            tk.accent
                        } else {
                            Color::TRANSPARENT
                        })
                        .hover(tk.accent)
                        .role("tab")
                        .label(label.clone())
                        .checked(active)
                        .focusable(active)
                        .on_key(step_tab)
                        .on_press(|a: &mut App| super::set_front(a, Front::Files))
                        .child(ic(&I::FOLDER, tk.r(0.875), tk.muted_fg))
                        .child(text(label).font(tk.txs(500.)).color(tk.fg)),
                )
            }
            Front::Surface(s) => Some(surface_tab(app, tk, s)),
            Front::Detail => None,
        })
        .collect()
}

/// The tab bar (`h-10 border-b border-border/60 px-2 gap-1`).
fn tab_bar(app: &App, tk: &Tk, sheet: bool, compact_pdf: bool, layer: &mut Vec<El>) -> El {
    let a = &app.assistant;
    let mut tabs = row()
        .gap(tk.r(0.25))
        .center_y()
        .shrink()
        .role("tablist")
        .label(t("assistant:panel.tabs"));
    let own = own_tabs(app, tk);
    let mut any = !own.is_empty();
    tabs = tabs.children(own);
    if app.detail.open.is_some() {
        for i in 0..app.detail.tabs.len().max(1) {
            tabs = tabs.child(crate::txdetail::view::panel_tab(app, tk, i, false, layer));
            any = true;
        }
    }
    super::context::mount(app, tk, layer);
    let add_open = a.menu == Some(Menu::PanelAdd);
    let add = icon_xs(tk, "asst-add-surface", &I::PLUS, t("assistant:panel.add")).menu_trigger(
        add_open,
        |s: &mut App| {
            s.assistant.menu = if s.assistant.menu == Some(Menu::PanelAdd) {
                None
            } else {
                Some(Menu::PanelAdd)
            }
        },
    );
    if add_open {
        add_menu(app, tk, layer);
    }
    let mut left = row().grow(1.0).min_w(0.0).gap(tk.r(0.25)).center_y();
    if any {
        left = left.child(tabs);
    }
    left = left.child(add);
    let mut right = row().gap(tk.r(0.125)).center_y();
    if super::front(app) == Some(Front::Assistant) {
        if a.streaming {
            let label = if !a.pending_consents.is_empty() {
                t("assistant:consent.waiting")
            } else if a.queued.is_empty() {
                t("assistant:dock.working")
            } else {
                crate::i18n::tc("assistant:dock.workingQueued", a.queued.len(), &[])
            };
            right = right.child(
                row()
                    .gap(tk.r(0.25))
                    .center_y()
                    .child(crate::ui::dot(tk.r(0.375), tk.primary).a11y_hidden())
                    .child(text(label).font(tk.t2xs(500.0)).color(tk.primary)),
            );
        }
        if a.incognito {
            right = right.child(page::incognito_marker(app, tk));
        }
        let open = matches!(a.menu, Some(Menu::More | Menu::History | Menu::Files));
        right = right.child(
            icon_xs(
                tk,
                "asst-more",
                &I::ELLIPSIS,
                t("assistant:page.moreActions"),
            )
            .menu_trigger(open, move |s: &mut App| {
                s.assistant.menu = (!open).then_some(Menu::More);
            }),
        );
        if open {
            page::more_menu(app, tk, layer);
        }
    }
    if super::front(app) == Some(Front::Assistant) && pdf::active(app) {
        if compact_pdf {
            right = right.child(
                icon_xs(tk, "asst-pdf-show", &I::FILE, t("assistant:pdf.show"))
                    .on_press(|a: &mut App| a.assistant.thread.pdf.chat = false),
            );
        }
    } else if sheet {
        right = right.child(
            icon_xs(tk, "asst-hide", &I::X, t("assistant:panel.hide"))
                .help(format!("{} (Esc)", t("assistant:panel.hide")))
                .on_press(super::hide_panel),
        );
    } else {
        let max = app.detail.maximized;
        let label = if max {
            t("assistant:panel.restore")
        } else {
            t("assistant:panel.maximize")
        };
        right = right.child(
            icon_xs(
                tk,
                "asst-maximize",
                if max { &I::MINIMIZE_2 } else { &I::MAXIMIZE_2 },
                label,
            )
            .checked(max)
            .on_press(|a: &mut App, tx: &mut Tx| {
                tx.instant();
                a.detail.maximized = !a.detail.maximized;
            }),
        );
    }
    row()
        .key("asst-tabbar")
        .w_full()
        .h(tk.r(2.5))
        .px(tk.r(0.5))
        .gap(tk.r(0.25))
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
        .child(left)
        .child(right)
}

/// The surfaces `+` and the launcher offer: (icon, label, key, available, why not).
type PanelChoice = (&'static rune::Icon, String, &'static str, bool, String);

fn surfaces(app: &App) -> impl Iterator<Item = (usize, PanelChoice)> {
    let dev = app.prefs.developer_tools;
    let ai = app.prefs.ai_features;
    [
        (
            &I::SPARKLES,
            t("assistant:panel.title"),
            "A",
            super::chat_available(app),
            t("assistant:panel.assistantUnavailable"),
        ),
        (
            &I::LIST_CHECKS,
            t("assistant:panel.surfaceReview"),
            "Q",
            true,
            String::new(),
        ),
        (
            &I::GIT_COMPARE_ARROWS,
            t("assistant:panel.surfaceChanges"),
            "H",
            dev,
            t("assistant:panel.developerOnly"),
        ),
        (
            &I::SCROLL_TEXT,
            t("assistant:panel.surfaceLogs"),
            "L",
            dev,
            t("assistant:panel.developerOnly"),
        ),
        (
            &I::RECEIPT,
            t("assistant:panel.surfaceDetails"),
            "D",
            app.detail.open.is_some(),
            t("assistant:panel.detailsHint"),
        ),
        (
            &I::FILE_UP,
            t("connections:inbox.title"),
            "I",
            true,
            String::new(),
        ),
        (
            &I::CLIPBOARD_LIST,
            t("nav:book.transactions"),
            "T",
            true,
            String::new(),
        ),
    ]
    .into_iter()
    .enumerate()
    .filter(move |(i, (_, _, _, enabled, _))| {
        // Keep the command numbers stable for menus, shortcuts and transaction tabs.
        if ai { *i < 5 } else { *i != 0 && *enabled }
    })
}

/// Opens surface `i`. Changes and Logs open as tabs of the panel; the review queue still opens
/// its page (its panel surface is not part of this build).
pub fn open_surface(a: &mut App, i: usize) {
    a.assistant.menu = None;
    a.detail.add_open = false;
    match i {
        0 if super::chat_available(a) => {
            super::open_panel(a);
            a.assistant.draft.focused = true;
        }
        1 | 5 | 6 => {
            if !a.prefs.ai_features {
                super::hide_panel(a);
            }
            a.navigate(match i {
                5 => "/imports",
                6 => "/transactions",
                _ => "/review",
            });
        }
        2 => super::open_surface(a, Surface::Changes),
        3 => super::open_surface(a, Surface::Logs),
        4 if a.detail.open.is_some() => {
            super::set_front(a, Front::Detail);
            let last = a.detail.tabs.len().saturating_sub(1);
            crate::txdetail::activate(a, last);
        }
        _ => {}
    }
}

fn surface_for_key(app: &App, ev: &KeyEvent) -> Option<usize> {
    let Key::Text(s) = &ev.key else { return None };
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return None;
    }
    let k = s.to_ascii_uppercase();
    surfaces(app).find_map(|(i, (_, _, key, ok, _))| (ok && key == k).then_some(i))
}

/// `AddSurfaceMenu` (`align="start" sideOffset={6} min-w-48`), its rows answering single keys.
fn add_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let mut p =
        crate::ui::popup::Popup::menu("asst-add-surface", |s: &mut App| s.assistant.menu = None)
            .list_key("asst-add-menu");
    for (i, (glyph, label, key, ok, hint)) in surfaces(app) {
        let mut r = row()
            .w_full()
            .px(tk.r(0.5))
            .py(tk.r(0.375))
            .gap(tk.r(0.5))
            .center_y()
            .radius(tk.r(0.25))
            .role("menuitem")
            .label(label.clone())
            .disabled(!ok)
            .opacity(if ok { 1.0 } else { 0.5 })
            .child(ic(glyph, tk.r(1.0), tk.muted_fg))
            .child(
                oneline::revealed(label.clone(), Cut::of(&label))
                    .font(tk.tsm(400.0))
                    .color(tk.fg),
            )
            .child(el().grow(1.0))
            .child(crate::shell::menu_shortcut(tk, key));
        if ok {
            r = r
                .hover(tk.accent)
                .focus_highlight(tk.accent)
                .on_press(move |a: &mut App| open_surface(a, i));
        } else if !hint.is_empty() {
            r = r.help(hint);
        }
        p.item(r, format!("asst-add-{i}"), label, ok, false);
    }
    // The rows answer their single-key shortcuts before typeahead.
    let list = col()
        .min_w(tk.r(12.0))
        .padding(tk.r(0.25))
        .label(t("assistant:panel.add"))
        .on_key(
            |a: &mut App, ev: &KeyEvent, _: &mut Tx| match surface_for_key(a, ev) {
                Some(i) => {
                    open_surface(a, i);
                    true
                }
                None => false,
            },
        );
    p.mount(
        tk,
        layer,
        list,
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::BottomStart,
        6.0,
    );
}

/// `RightPanelLauncher`: the panel without tabs; each row opens a surface by press, arrows and
/// Return, or its key while no field or menu has the keyboard.
fn launcher(app: &App, tk: &Tk) -> El {
    let title = if app.prefs.ai_features {
        "assistant:panel.launcherTitle"
    } else {
        "assistant:panel.quickAccess"
    };
    let mut rows = col().w_full().gap(2.0);
    for (i, (glyph, label, key, ok, hint)) in surfaces(app) {
        let mut r = row()
            .key(format!("asst-launch-{i}"))
            .w_full()
            .h(tk.r(2.0))
            .px(tk.r(0.625))
            .gap(tk.r(0.625))
            .center_y()
            .radius(tk.r(0.375))
            .child(ic(glyph, tk.r(1.0), tk.fg))
            .child(
                text(label.clone())
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(crate::txdetail::widgets::kbd(tk, key));
        r = if ok {
            r.role("button")
                .label(label)
                .focusable(true)
                .hover(tk.accent.alpha(0.6))
                .focus_highlight(tk.accent.alpha(0.6))
                .on_press(move |a: &mut App| open_surface(a, i))
        } else {
            r.role("button")
                .label(format!("{label} {hint}"))
                .disabled(true)
                .focusable(true)
                .opacity(0.5)
                .help(hint)
        };
        rows = rows.child(r);
    }
    col()
        .key("asst-launcher")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(tk.r(1.5))
        .center()
        .role("group")
        .label(t(title))
        .focusable(true)
        .focus_group()
        .on_key(
            |a: &mut App, ev: &KeyEvent, _: &mut Tx| match surface_for_key(a, ev) {
                Some(i) => {
                    open_surface(a, i);
                    true
                }
                None => false,
            },
        )
        .child(
            col()
                .w_full()
                .max_w(tk.r(20.0))
                .py(tk.r(1.5))
                .child(
                    text(t(title))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .align(rune::Align::Center)
                        .w_full()
                        .mb(tk.r(0.75))
                        .role("heading"),
                )
                .child(rows),
        )
}

/// `AssistantPanelBody`: the conversation with the error, the focus chip and the composer docked
/// under it; without messages, the shared empty state (`empty.rs`) centred in the panel, drawn
/// like the page when maximized.
fn body(app: &App, cx: &mut Cx<App>, tk: &Tk, sheet: bool, layer: &mut Vec<El>) -> El {
    let a = &app.assistant;
    super::checks::dialog(app, tk, layer);
    let c = col()
        .key("asst-panel-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .role("tabpanel")
        .label(t("assistant:panel.title"));
    if a.messages.is_empty() {
        // A sheet ignores Maximize, so it keeps the docked look.
        let host = if app.detail.maximized && !sheet {
            Host::Maximized
        } else {
            Host::Docked
        };
        // Scrolls when the panel is shorter than the group; otherwise centres it.
        let h = cx
            .layout_size("asst-panel-empty")
            .map(|[_, h]| h)
            .unwrap_or(0.0);
        let pad = if host == Host::Docked {
            tk.r(1.0)
        } else {
            tk.r(1.5)
        };
        let inner = col()
            .w_full()
            .min_h(h)
            .px(pad)
            .py(tk.r(1.5))
            .center()
            .child(empty::view(app, cx, tk, host, layer));
        return c.child(
            col()
                .key("asst-panel-empty")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(inner),
        );
    }
    let c = c.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(super::thread::view(app, cx, tk, sheet, layer)),
    );
    let maximized = app.detail.maximized && !sheet;
    let mut foot = col()
        .w_full()
        .gap(tk.r(0.5))
        .py(tk.r(0.5))
        .px(tk.r(if maximized { 0.75 } else { 0.5 }));
    // A turn failure already has its own recovery controls in the thread.
    if let Some(e) = &a.error
        && !a
            .messages
            .last()
            .is_some_and(|m| m.error_message.as_ref() == Some(e))
    {
        foot = foot.child(
            row()
                .w_full()
                .radius(tk.r(0.375))
                .border(1.0, tk.destructive.alpha(0.4))
                .border_layout()
                .fill(tk.destructive.alpha(0.1))
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .role("alert")
                .child(
                    text(e.clone())
                        .font(tk.txs(400.0))
                        .color(tk.destructive)
                        .wrap_anywhere()
                        .shrink(),
                ),
        );
    }
    foot = foot.child(composer::view(
        app,
        cx,
        tk,
        Opts {
            host: "panel",
            hero: false,
            suggestions: false,
            compact: false,
        },
        layer,
    ));
    // The same layout path and scroll key survive a resize in either direction.
    let mut conversation = c.child(foot).h_full();
    if super::expanded(app) {
        crate::shell::find::mount(app, tk, &mut conversation, layer);
    }
    if maximized {
        conversation = conversation.max_w(tk.r(48.0));
    }
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .justify_center()
        .child(conversation)
}

/// The panel's other tabs for `txdetail`'s tab bar while a transaction is in front (the
/// Assistant chip, then the surfaces'): pressing one brings it forward (hook for
/// `txdetail::view::tab_bar`, which takes any `IntoIterator<Item = El>`).
pub fn detail_bar_tab(app: &App, tk: &Tk) -> Vec<El> {
    if !super::panel_shown(app) {
        return vec![];
    }
    own_tabs(app, tk)
}

#[test]
fn maximized_conversation_and_composer_share_a_centered_column() {
    use super::{
        chat,
        model::{Msg, Role},
    };
    let size = (1764., 1028.);
    let spec = rune::AppSpec::new("maximized", size, chat::tests::ready_app, |app, cx| {
        let mut layer = vec![];
        let panel = body(app, cx, &app.tk(), false, &mut layer);
        rune_kit::root(col().w_full().h_full().child(panel), layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.detail.maximized = true;
    rt.state.assistant.messages = vec![
        Msg::new("q", Role::User, "Hello?"),
        Msg::new("a", Role::Assistant, ""),
    ];
    chat::accept_recipient(&mut rt.state);
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    let bounds = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .expect(key)
            .rect
    };
    let composer = bounds("asst-composer-panel");
    let answer = bounds("asst-msg-a");
    assert!(composer[2] <= rt.state.tk().r(48.0), "{composer:?}");
    assert!((composer[0] * 2. + composer[2] - size.0).abs() < 2.);
    assert!((answer[0] - composer[0]).abs() < 2.);
    assert!((answer[2] - composer[2]).abs() < 2.);
    assert!(
        answer[3] > rt.state.tk().r(1.),
        "empty reply needs a visible explanation"
    );
}

#[test]
fn an_unanswered_failure_can_be_dismissed_inspected_and_retried() {
    use super::chat;
    let size = (480., 720.);
    let spec = rune::AppSpec::new("Assistant", size, chat::tests::ready_app, |app, cx| {
        let mut layer = vec![];
        let p = body(app, cx, &app.tk(), false, &mut layer);
        rune_kit::root(col().w_full().h_full().child(p), layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    assert!(chat::send_prompt(&mut rt.state, "Question", None));
    crate::app::tests::drop_answers(&mut rt.state);
    let turn = rt.state.assistant.turn.as_ref().unwrap();
    let key = format!("asst-msg-{}", turn.assistant_id);
    let rid = turn.request_id.clone();
    crate::app::tests::answer_error(
        &mut rt.state,
        &rid,
        serde_json::json!({"code":"ai_auth_failed","message":"Claude Code could not authenticate."}),
    );
    rt.state.pump();
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
    };
    settle(&mut rt);
    assert!(rt.find(&format!("{key}-failure")).is_some());
    rt.click(&format!("{key}-details"));
    settle(&mut rt);
    assert!(super::thread::is_open(
        &rt.state,
        &format!("{key}-details"),
        false
    ));
    rt.click(&format!("{key}-dismiss"));
    settle(&mut rt);
    assert!(rt.find(&format!("{key}-failure")).is_none());
    rt.click(&format!("{key}-dismiss"));
    settle(&mut rt);
    rt.click(&format!("{key}-retry"));
    assert_eq!(
        rt.state.sent.iter().filter(|(k, _)| k == "ai.chat").count(),
        2
    );
}

#[test]
fn sent_attachments_can_be_removed_from_more_without_changing_the_message() {
    use super::{
        chat,
        model::{FileState, Msg, Role},
    };
    let size = (1280., 800.);
    let spec = rune::AppSpec::new("Assistant", size, chat::tests::ready_app, |app, cx| {
        let mut layer = vec![];
        let body = crate::shell::view(app, cx, &app.tk(), col(), &mut layer);
        rune_kit::root(body, layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, tx| {
        tx.instant();
        a.onboarding.identity = Some(Default::default());
        a.locked = false;
        a.shell.window_w = size.0;
        a.shell.window_h = size.1;
        a.assistant.book = chat::book_now(a);
        let mut pdf = super::synthetic::files().remove(1);
        pdf.state = FileState::Sent;
        let mut msg = Msg::new("q", Role::User, "Explain the numbers");
        msg.attachments.push(pdf.view.clone());
        a.assistant.messages.push(msg);
        a.assistant.chat_files.push(pdf);
        super::open_panel(a);
    });
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..8 {
            rt.frame(1. / 60.);
        }
    };
    settle(&mut rt);
    assert!(rt.find("asst-attachments-panel").is_none());
    for key in ["asst-more", "asst-menu-files", "asst-sent-file-0"] {
        assert!(rt.find(key).is_some(), "{key}");
        rt.click(key);
        settle(&mut rt);
    }
    assert!(rt.state.assistant.chat_files.is_empty());
    assert_eq!(rt.state.assistant.messages[0].attachments.len(), 1);
    assert!(rt.state.assistant.menu.is_none());
    rt.click("asst-more");
    settle(&mut rt);
    assert!(rt.find("asst-menu-history").is_some());
    assert!(rt.find("asst-menu-files").is_none());
    assert!(!rt.state.sent.iter().any(|(k, _)| k == "ai.chat"));
}

#[test]
fn the_sidebar_expands_and_restores_one_conversation() {
    use super::{
        chat,
        model::{Msg, Role},
    };
    let size = (1720., 980.);
    let spec = rune::AppSpec::new("Assistant", size, chat::tests::ready_app, |app, cx| {
        let mut layer = vec![];
        let body = crate::shell::view(app, cx, &app.tk(), col().key("underneath"), &mut layer);
        rune_kit::root(body, layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, tx| {
        tx.instant();
        a.onboarding.identity = Some(Default::default());
        a.locked = false;
        a.shell.window_w = size.0;
        a.shell.window_h = size.1;
        a.route = crate::app::Route("/transactions?tab=pricing".into());
        a.assistant.book = chat::book_now(a);
        a.assistant.messages = (0..24)
            .map(|i| Msg::new(format!("q{i}"), Role::User, "Hello?"))
            .collect();
        a.assistant.permission = super::PermissionMode::FullAccess;
        a.assistant.draft = rune::TextEdit::new("unfinished");
        a.assistant.panel_width = 512.;
        super::open_panel(a);
    });
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..8 {
            rt.frame(1. / 60.);
        }
    };
    settle(&mut rt);
    // Scroll away from both ends before switching sizes. The questions fit on
    // one line in either size, so the same question should keep its position.
    rt.update(|_, tx| tx.scroll_to_instant("asst-thread-panel", 0., 280.));
    settle(&mut rt);
    let question_y = |rt: &rune::Runtime<App>| rt.find("asst-msg-q6").unwrap().1;
    let before = question_y(&rt);
    assert!(rt.state.assistant.thread.off_bottom);
    let context = super::screen::current(&rt.state);
    let back = rt.state.back.len();
    let dock = |rt: &rune::Runtime<App>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("asst-dock"))
            .unwrap()
            .rect[2]
    };
    assert_eq!(dock(&rt), 512.);
    for (key, expanded) in [
        ("sh-nav/assistant", true),
        ("asst-maximize", false),
        ("asst-maximize", true),
        ("sh-nav/transactions", false),
    ] {
        rt.click(key);
        settle(&mut rt);
        assert_eq!(super::expanded(&rt.state), expanded, "{key}");
        assert_eq!(dock(&rt) > 1000., expanded, "{key}");
        assert_eq!(rt.state.assistant.draft.text, "unfinished");
        assert_eq!(rt.state.assistant.messages[0].content, "Hello?");
        assert!(rt.find("asst-thread-panel").is_some());
        assert!(rt.find("asst-msg-q6-edit-btn").is_some());
        assert!(
            (question_y(&rt) - before).abs() < 2.,
            "scroll changed after {key}: {before} -> {}",
            question_y(&rt)
        );
        assert_eq!(rt.state.back.len(), back);
        assert_eq!(super::screen::current(&rt.state), context);
        assert!(rt.find("asst-context-page-panel").is_none());
        assert!(rt.find("asst-attachments-panel").is_none());
        rt.click("asst-more");
        settle(&mut rt);
        for action in [
            "asst-menu-page",
            "asst-menu-history",
            "asst-menu-incognito",
            "asst-export",
            "asst-menu-clear",
        ] {
            assert!(rt.find(action).is_some(), "{action} after {key}");
        }
        let rect = |key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        };
        let menu = rect("asst-more-menu");
        let last = rect("asst-menu-clear");
        assert!(
            (menu[1] + menu[3] - last[1] - last[3]).abs() < 12.,
            "{menu:?} {last:?}"
        );
        rt.click("asst-menu-page");
        settle(&mut rt);
        assert!(super::tray::build(&rt.state).screen.is_null());
        rt.click("asst-menu-page");
        settle(&mut rt);
        assert_eq!(super::tray::build(&rt.state).screen, context);
        rt.update(|a, _| a.assistant.menu = None);
        settle(&mut rt);
    }
    assert_eq!(dock(&rt), 512.);
    // Reopened history has no known recipient. Opening it or changing its
    // permissions never puts a question in the composer.
    assert!(rt.find("asst-send-review").is_none());
    assert!(rt.find("asst-recipient-panel").is_none());
    rt.click("asst-send-panel");
    settle(&mut rt);
    assert!(rt.find("asst-send-review").is_none());
    assert_eq!(
        rt.state.sent.iter().filter(|(k, _)| k == "ai.chat").count(),
        1
    );
}

#[test]
fn restore_into_a_narrow_sheet_keeps_the_reading_position() {
    use super::model::{Msg, Role};
    let size = (880., 760.);
    let spec = rune::AppSpec::new(
        "Assistant",
        size,
        super::chat::tests::ready_app,
        |app, cx| {
            let mut layer = vec![];
            let body = crate::shell::view(app, cx, &app.tk(), col(), &mut layer);
            rune_kit::root(body, layer)
        },
    );
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, tx| {
        tx.instant();
        a.onboarding.identity = Some(Default::default());
        a.locked = false;
        a.shell.window_w = size.0;
        a.shell.window_h = size.1;
        a.assistant.messages = (0..24)
            .map(|i| Msg::new(format!("q{i}"), Role::User, "Hello?"))
            .collect();
        super::expand(a);
    });
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..20 {
            rt.frame(1. / 60.);
        }
    };
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant("asst-thread-panel", 0., 280.));
    settle(&mut rt);
    let offset = |rt: &rune::Runtime<App>| {
        // The sheet has a different height. Compare top edges, not element centres.
        let elements = rt.elements();
        let top = |key: &str| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect[1]
        };
        top("asst-msg-q6") - top("asst-thread-panel")
    };
    let before = offset(&rt);
    assert!(rt.state.assistant.thread.off_bottom);
    rt.click("asst-maximize");
    settle(&mut rt);
    assert!(rt.find("asst-sheet-scrim").is_some());
    assert_eq!(
        rt.state.assistant.thread.reading_position,
        Some((true, 280.))
    );
    assert!(
        (offset(&rt) - before).abs() < 2.,
        "{before} -> {}",
        offset(&rt)
    );
}

#[test]
fn transaction_menu_stays_above_the_assistant_sheet() {
    let size = (880., 760.);
    let spec = rune::AppSpec::new("sheet", size, crate::app::tests::quiet_app, |app, cx| {
        let mut layer = vec![];
        view(app, cx, &app.tk(), &mut layer);
        rune_kit::root(row().w_full().h_full(), layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, tx| {
        tx.instant();
        a.onboarding.identity = Some(Default::default());
        a.route = crate::app::Route("/overview".into());
        a.locked = false;
        a.prefs.ai_features = true;
        a.shell.window_w = size.0;
        a.shell.window_h = size.1;
        crate::txdetail::open(a, "previous", "details");
        crate::txdetail::pin(a);
        crate::txdetail::open(a, "preview", "details");
        super::poll(a, tx);
        super::open_panel(a);
    });
    rt.frame(1. / 60.);
    for pinned in [false, true] {
        let (x, y) = rt.find("asst-dtab-label-1").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1. / 60.);
        // The first item pins the preview. On a pinned tab it closes the tab.
        rt.click("txd-tab-context-item0");
        rt.update(|a, tx| {
            super::poll(a, tx);
            if pinned {
                // The newly exposed background detail finishes loading after the close.
                a.detail.open.as_mut().unwrap().record = Some(serde_json::json!({"id":"previous"}));
                super::poll(a, tx);
            }
        });
        rt.frame(1. / 60.);
        assert!(super::assistant_in_view(&rt.state));
        if pinned {
            assert_eq!(rt.state.detail.tabs.len(), 1);
        } else {
            assert!(rt.state.detail.tabs[1].pinned);
        }
    }
}

#[test]
fn resizing_and_resetting_chat_preserves_the_transaction_width() {
    let mut a = crate::app::tests::quiet_app();
    a.locked = false;
    a.prefs.ai_features = true;
    a.shell.window_w = 1600.;
    a.detail.width = 750.;
    super::open_panel(&mut a);
    assert_eq!(super::docked_width(&a), MIN_WIDTH);
    set_width(&mut a, Some(580.));
    super::hide_panel(&mut a);
    super::open_panel(&mut a);
    assert_eq!(super::docked_width(&a), 580.);
    set_width(&mut a, None);
    assert_eq!(super::docked_width(&a), MIN_WIDTH);
    assert_eq!(a.detail.width, 750.);
}

#[test]
fn quote_selection_attaches_only_the_highlight_and_keeps_the_draft() {
    use super::{
        chat,
        model::{Msg, Role},
    };
    let size = (420., 640.);
    let spec = rune::AppSpec::new("Assistant", size, chat::tests::ready_app, |app, cx| {
        let mut layer = vec![];
        let p = body(app, cx, &app.tk(), false, &mut layer);
        rune_kit::root(col().w_full().h_full().child(p), layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.assistant.book = chat::book_now(&rt.state);
    rt.state.assistant.messages = vec![
        Msg::new("q", Role::User, "My own words"),
        Msg::new("a", Role::Assistant, "A **small** fee was charged."),
    ];
    chat::accept_recipient(&mut rt.state);
    chat::replace_draft(&mut rt.state, "How much?", false);
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
    };
    let press = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    };
    settle(&mut rt);
    let [x, y, _, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some("A small fee was charged."))
        .unwrap()
        .rect;
    let y = y + h / 2.;
    rt.pointer_move(x + 1., y);
    rt.pointer_down(x + 1., y);
    rt.pointer_move(x + 65., y);
    settle(&mut rt);
    assert!(rt.find("asst-quote-selection").is_none());
    rt.pointer_up(x + 65., y);
    settle(&mut rt);
    let excerpt = rt.selected_text().unwrap();
    assert!(excerpt.contains("small") && !excerpt.contains("charged"));
    press(&mut rt, "asst-quote-selection");
    assert!(rt.find("asst-quote-comment").is_some());
    press(&mut rt, "asst-quote-save");
    assert_eq!(rt.state.assistant.draft.pills().count(), 1);
    assert!(rt.state.assistant.draft.text.contains(&excerpt));
    assert!(rt.state.assistant.draft.focused);
    assert!(rt.find("asst-quote-selection").is_none());
    rt.update(|_, tx| tx.select_text("asst-msg-q-body", 3..6));
    settle(&mut rt);
    press(&mut rt, "asst-quote-selection");
    press(&mut rt, "asst-quote-save");
    assert_eq!(rt.state.assistant.draft.pills().count(), 2);
    let end = rt.state.assistant.draft.pills().next().unwrap().0.end;
    rt.update(|s, tx| {
        s.assistant.draft.set_caret(end);
        tx.focus("asst-input-panel", true);
    });
    settle(&mut rt);
    rt.key(rune::KeyEvent {
        key: rune::Key::Backspace,
        mods: Default::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.assistant.draft.pills().count(), 1);
    assert!(!rt.state.sent.iter().any(|(k, _)| k == "ai.chat"));
    chat::submit(&mut rt.state);
    assert_eq!(rt.state.assistant.messages[2].content, "How much?\n\n> own");
    assert!(rt.state.assistant.thread.quotes.is_empty());
}
