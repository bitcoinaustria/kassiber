//! Window controls and global actions. Book navigation lives in the sidebar.

use rune::{Color, El, Icon, col, el, row, text};
use rune_kit::Placement;

use super::sidebar::shortcut;
use super::{Popup, check_row, menu_row, menu_sep, network, notifications};
use crate::app::{App, Currency, Privacy, ThemeMode};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button;
use crate::ui::ic;
use crate::ui::popup::{Popup as Popup_, TriggerExt};

/// A title-bar icon button: the shared 2 rem ghost icon button, in the soft fill while `active`
/// (its menu or panel open).
pub(crate) fn bar_button(
    tk: &Tk,
    key: &str,
    glyph: &'static Icon,
    label: &str,
    active: bool,
) -> El {
    let b = crate::ui::icon_button(tk, key, glyph, label);
    if active {
        b.fill(button::soft_fill(tk))
    } else {
        b
    }
}

fn back_label(forward: bool) -> String {
    let shortcut = match (cfg!(target_os = "macos"), forward) {
        (true, false) => "⌘[",
        (true, true) => "⌘]",
        (false, false) => "Alt+Left",
        (false, true) => "Alt+Right",
    };
    let key = if forward {
        "chrome:shell.forwardTitle"
    } else {
        "chrome:shell.backTitle"
    };
    tr(key, &[("shortcut", shortcut)])
}

/// The pre-alpha tag, Omarchy-style: a solid Bitcoin-orange block (the website's accent) with
/// "ALPHA" cut out of it in the wordmark's pixel letters (the owner's pick of six variants).
/// `cell` points per pixel.
pub(crate) fn alpha_block(tk: &Tk, cell: f32) -> El {
    row()
        .padding(2.0 * cell)
        .radius(cell)
        .fill(crate::art::orange())
        .child(super::wordmark::alpha_mark(cell, tk.chrome))
}

/// Alpha warning next to the full wordmark.
pub(crate) fn alpha_chip(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let tag = alpha_block(tk, 1.0);
    let chip = row()
        .key("sh-alpha")
        .padding(tk.r(0.125))
        .radius(tk.r(0.25))
        .hover(crate::art::orange().alpha(0.10))
        .role("button")
        .label(t("chrome:preAlpha.label"))
        .help(t("chrome:preAlpha.label"))
        .focusable(true)
        .focus_ring(2.0, 0.0, tk.ring)
        .on_press(|s: &mut App| s.shell.toggle(Popup::Alpha))
        .child(tag);
    if app.shell.popup == Some(Popup::Alpha) {
        // PopoverContent `w-72`: the title and body as the glass header, then the hint and an
        // outline `xs` Hide button side by side (`items-end justify-between gap-3`).
        let body = col()
            .w(tk.r(18.0))
            .role("dialog")
            .label(t("chrome:preAlpha.title"))
            .child(super::popover_header(
                tk,
                &t("chrome:preAlpha.title"),
                Some(&t("chrome:preAlpha.body")),
                None,
            ))
            .child(
                row()
                    .w_full()
                    .px(tk.r(1.0))
                    .pt(tk.r(0.75))
                    .pb(tk.r(1.0))
                    .gap(tk.r(0.75))
                    .items_end()
                    .justify_between()
                    .child(
                        text(t("chrome:preAlpha.hideHint"))
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        crate::ui::button::button(
                            tk,
                            "sh-alpha-hide",
                            crate::ui::button::Variant::Outline,
                            crate::ui::button::Size::Xs,
                            None,
                            &t("chrome:preAlpha.hide"),
                            true,
                        )
                        .on_press(|s: &mut App| {
                            s.prefs.alpha_visible = false;
                            s.shell.popup = None;
                        }),
                    ),
            );
        super::mount_popup_as(
            tk,
            layer,
            "sh-alpha-pop",
            "sh-alpha",
            Placement::BottomStart,
            body,
            false,
        );
    }
    chip
}

/// The book's freshness (BookFreshnessIndicator's states): what's updating, failed or held back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Freshness {
    Syncing,
    Processing,
    Failed,
    NeedsJournals,
    Idle,
    Offline,
}

pub(crate) fn freshness_state(app: &App) -> Freshness {
    let sources_failed = app
        .read("ui.freshness.status")
        .and_then(|f| f["sources"].as_array())
        .is_some_and(|s| {
            s.iter()
                .any(|x| x["status"] == "failed" || x["blocking_reports"] == true)
        });
    let stale = app
        .badges
        .as_ref()
        .is_some_and(|b| b.journals_needs_processing)
        || app.snapshot().is_some_and(|s| s.needs_journals());
    if app.busy.syncing {
        Freshness::Syncing
    } else if app.busy.processing || app.automatic_journals() {
        Freshness::Processing
    } else if app.shell.sync_failed || sources_failed {
        Freshness::Failed
    } else if stale {
        Freshness::NeedsJournals
    } else if network::offline(app) {
        Freshness::Offline
    } else {
        Freshness::Idle
    }
}

/// The state's dot colour, label and whether the dot pulses.
fn freshness_look(tk: &Tk, f: Freshness) -> (Color, String, bool) {
    let (color, key, pulse) = match f {
        Freshness::Syncing => (tk.sky.solid, "chrome:shell.freshness.syncing", true),
        Freshness::Processing => (tk.sky.solid, "chrome:shell.freshness.processing", true),
        Freshness::Failed => (tk.alert.solid, "chrome:shell.freshness.failed", false),
        Freshness::NeedsJournals => (tk.warn.solid, "chrome:shell.freshness.needsJournals", false),
        Freshness::Offline => (tk.muted_fg, "chrome:network.health.offline", false),
        Freshness::Idle => (tk.muted_fg, "chrome:shell.freshness.idle", false),
    };
    (color, t(key), pulse)
}

/// The state's dot, one square cell in the progress cells' grain. While a job runs it blinks
/// with their step (every half second) instead of a 60 fps opacity loop.
fn freshness_dot(app: &App, tk: &Tk, color: Color, pulse: bool) -> El {
    let dim = pulse && !(super::progress::step(app) / 6).is_multiple_of(2);
    el().size(tk.r(0.375), tk.r(0.375))
        .fill(if dim {
            color.alpha(color.a * 0.35)
        } else {
            color
        })
        .a11y_hidden()
}

/// Show progress and problems. A quiet local book says nothing
/// about the remote chain tip. Keep the live region for screen readers.
fn freshness(app: &App, tk: &Tk, narrow: bool) -> El {
    let f = freshness_state(app);
    let (color, label, pulse) = freshness_look(tk, f);
    // The open refresh card shows (and announces) the running step; the title bar gives way.
    if f == Freshness::Syncing && super::progress::card_open(app) {
        return el().key("sh-freshness").size(0.0, 0.0);
    }
    if matches!(f, Freshness::Idle | Freshness::Offline) {
        return el()
            .key("sh-freshness")
            .size(0.0, 0.0)
            .role("status")
            .label(label);
    }
    let mut r = row()
        .key("sh-freshness")
        .shrink()
        .px(tk.r(0.5))
        .gap(tk.r(0.375))
        .center_y()
        .role("status")
        .label(label.clone())
        .help(format!("{} · {label}", t("chrome:shell.freshness.label")))
        .child(freshness_dot(app, tk, color, pulse));
    if narrow {
        return r;
    }
    r = r.child(
        text(label)
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .truncate(),
    );
    r
}

/// Opening the menu only reads local state. Even away from a wallet the
/// book-wide network action requires a choice or its explicit shortcut.
fn refresh_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let book_busy = app.switching()
        || app.busy.syncing
        || app.busy.processing
        || crate::wallets::watch::running(app);
    let working = book_busy
        || (crate::wallets::tree::area(app)
            && (app.wallets.detail.syncing || app.wallets.node.fetching));
    let label = t("chrome:shell.refreshMenu.title");
    let mut p = Popup_::menu("sh-more", |s: &mut App| s.shell.popup = None)
        .list_key("sh-refresh-menu-surface");
    let local = crate::wallets::RefreshTarget::current(app).map(|target| {
        let label = t(if target.node {
            "chrome:shell.refreshMenu.node"
        } else {
            "chrome:shell.refreshMenu.wallet"
        });
        let enabled = !target.busy && !book_busy;
        let mut item = menu_row(
            tk,
            "sh-refresh-current",
            Some(if target.node { &I::ZAP } else { &I::WALLET }),
            &label,
            None,
        );
        if enabled {
            item = item.on_press(move |a: &mut App| {
                a.shell.popup = None;
                target.run(a);
            });
        } else {
            item = item.opacity(0.5);
        }
        p.prepare(item, "sh-refresh-current", label, enabled, false)
    });
    let mut action =
        |key: &str, icon: &'static Icon, label: &str, keys: String, run: fn(&mut App)| {
            let label = t(label);
            let item = menu_row(tk, key, Some(icon), &label, Some(&keys));
            let item = if book_busy {
                item.opacity(0.5)
            } else {
                item.on_press(move |a: &mut App| {
                    a.shell.popup = None;
                    run(a);
                })
            };
            p.prepare(item, key, label, !book_busy, false)
        };
    let book = action(
        "sh-refresh-all",
        &I::REFRESH_CW,
        "chrome:shell.refreshMenu.book",
        shortcut("R", false),
        |a| a.refresh_book_from_title_bar(false),
    );
    let journals = action(
        "sh-refresh-journals",
        &I::CLIPBOARD_LIST,
        "chrome:shell.refreshMenu.reprocessJournals",
        shortcut("J", true),
        App::process_journals,
    );
    let rescan = action(
        "sh-refresh-rescan",
        &I::ROTATE_CCW,
        "chrome:shell.refreshMenu.rescanBook",
        shortcut("R", true),
        |a| a.refresh_book_from_title_bar(true),
    );
    let live = crate::wallets::watch::current(app).map(|(wallet, active, online)| {
        let target = wallet.clone();
        let title = t(if active {
            "chrome:watch.stop"
        } else {
            "chrome:watch.start"
        });
        let hint = if active {
            t("chrome:watch.duration")
        } else {
            tr(
                "chrome:watch.privacy",
                &[("backend", wallet["backend"].as_str().unwrap_or_default())],
            )
        };
        let enabled = active || (online && !working);
        let mut item = check_row(
            tk,
            "sh-wallet-live",
            active,
            false,
            None,
            &title,
            Some(&hint),
        );
        if enabled {
            item = item.on_press(move |a: &mut App| crate::wallets::watch::toggle(a, &target))
        } else {
            item = item.opacity(0.5)
        }
        let mut section = col().w_full().child(menu_sep(tk)).child(p.prepare(
            item,
            "sh-wallet-live",
            title,
            enabled,
            false,
        ));
        let label = t("chrome:watch.settings");
        let options = menu_row(tk, "sh-watch-settings", Some(&I::SETTINGS), &label, None)
            .on_press(|a: &mut App| crate::settings::open_section(a, "bitcoin"));
        section = section.child(p.prepare(options, "sh-watch-settings", label, true, false));
        section
    });
    let menu = col()
        .w(tk.r(21.))
        .label(label.clone())
        .child(refresh_header(app, tk, &label))
        .child(
            col()
                .w_full()
                .padding(super::menu_pad(tk))
                .children(local)
                .child(book)
                .child(menu_sep(tk))
                .child(journals)
                .child(rescan)
                .children(live),
        );
    let (menu, keys) = p.finish_custom(menu);
    super::mount_menu_at(
        tk,
        layer,
        "sh-refresh-menu",
        "sh-more",
        Placement::BottomEnd,
        menu,
        keys,
        true,
        4.0,
    );
}

fn refresh_header(app: &App, tk: &Tk, title: &str) -> El {
    let state = freshness_state(app);
    let (color, label, pulse) = freshness_look(tk, state);
    let status = format!("{} · {label}", t("chrome:shell.freshness.label"));
    let detail = match state {
        Freshness::Syncing => app.busy.progress.as_deref(),
        Freshness::Idle | Freshness::Offline => None,
        _ => Some(status.as_str()),
    };
    let trailing = matches!(state, Freshness::Syncing | Freshness::Offline).then(|| {
        row()
            .key("sh-refresh-status")
            .center_y()
            .gap(tk.r(0.375))
            .role("status")
            .label(status.clone())
            .help(status.clone())
            .children(pulse.then(|| freshness_dot(app, tk, color, pulse)))
            .child(text(label).font(tk.txs(400.)).color(tk.muted_fg))
    });
    super::popover_header(tk, title, detail, trailing)
}

fn theme_menu(app: &App, tk: &Tk, layer: &mut Vec<El>, anchor: &'static str) {
    let task = crate::wallets::focused(app);
    let mut p =
        Popup_::menu(anchor, |s: &mut App| s.shell.popup = None).list_key("sh-theme-menu-surface");
    let mut item = |mode: ThemeMode, key: &str, glyph: &'static Icon| {
        let label = t(key);
        let row = check_row(
            tk,
            format!("sh-theme-{mode:?}"),
            app.prefs.theme == mode,
            true,
            Some(glyph),
            &label,
            None,
        )
        .on_press(move |s: &mut App| {
            s.prefs.theme = mode;
            s.shell.popup = None;
        });
        p.prepare(
            row,
            format!("sh-theme-{mode:?}"),
            label,
            true,
            app.prefs.theme == mode,
        )
    };
    let (i1, i2, i3) = (
        item(ThemeMode::System, "chrome:theme.system", &I::SUN_MOON),
        item(ThemeMode::Light, "chrome:theme.light", &I::SUN),
        item(ThemeMode::Dark, "chrome:theme.dark", &I::MOON),
    );
    let mut rows = col()
        .w_full()
        .padding(super::menu_pad(tk))
        .child(i1)
        .child(i2)
        .child(i3);
    if !task {
        let btc = app.prefs.currency == Currency::Btc;
        let unit = if btc {
            crate::format::book_currency(app)
        } else {
            "BTC".into()
        };
        let label = tr("chrome:currencyToggle.switchTo", &[("unit", &unit)]);
        let currency = menu_row(tk, "sh-currency", Some(&I::ARROW_RIGHT_LEFT), &label, None)
            .on_press(|a: &mut App| {
                a.prefs.currency = if a.prefs.currency == Currency::Btc {
                    Currency::Fiat
                } else {
                    Currency::Btc
                };
                a.shell.popup = None;
            });
        rows =
            rows.child(menu_sep(tk))
                .child(p.prepare(currency, "sh-currency", label, true, false));
    }
    let menu = col()
        .w(tk.r(if task { 11. } else { 16. }))
        .label(t("chrome:theme.label"))
        .child(super::popover_header(
            tk,
            &t("chrome:theme.label"),
            None,
            None,
        ))
        .child(rows);
    let (menu, keys) = p.finish_custom(menu);
    super::mount_menu_at(
        tk,
        layer,
        "sh-theme-menu",
        anchor,
        Placement::BottomEnd,
        menu,
        keys,
        true,
        4.0,
    );
}

pub(crate) fn privacy_label(p: Privacy) -> String {
    t(match p {
        Privacy::Normal => "chrome:sensitive.modes.normal",
        Privacy::HideAmounts => "chrome:sensitive.modes.hideAmounts",
        Privacy::HideAll => "chrome:sensitive.modes.hideAll",
    })
}

fn privacy_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let open = app.shell.popup == Some(Popup::Privacy);
    let glyph = match app.prefs.privacy {
        Privacy::Normal => &I::EYE,
        Privacy::HideAmounts => &I::EYE_OFF,
        Privacy::HideAll => &I::EYE_CLOSED,
    };
    let label = tr(
        "chrome:sensitive.trigger",
        &[("current", &privacy_label(app.prefs.privacy))],
    );
    let b = bar_button(
        tk,
        "sh-privacy",
        glyph,
        &label,
        app.prefs.privacy != Privacy::Normal,
    );
    // `DropdownMenu modal={false}` (PrivacyModeButton.tsx): the page stays live.
    let b = crate::ui::popup::trigger_nonmodal(
        b,
        crate::ui::popup::Kind::Menu,
        open,
        "sh-privacy-menu-surface",
        "sh-privacy-Normal",
        |s: &mut App| s.shell.toggle(Popup::Privacy),
    );
    if open {
        let mut p = Popup_::menu("sh-privacy", |s: &mut App| s.shell.popup = None)
            .list_key("sh-privacy-menu-surface");
        let mut item = |mode: Privacy, detail_key: &str| {
            let detail = t(detail_key);
            let row = check_row(
                tk,
                format!("sh-privacy-{mode:?}"),
                app.prefs.privacy == mode,
                true,
                None,
                &privacy_label(mode),
                Some(&detail),
            )
            .on_press(move |s: &mut App| {
                s.prefs.privacy = mode;
                s.shell.popup = None;
            });
            p.prepare(
                row,
                format!("sh-privacy-{mode:?}"),
                privacy_label(mode),
                true,
                app.prefs.privacy == mode,
            )
        };
        let (i1, i2, i3) = (
            item(Privacy::Normal, "chrome:sensitive.descriptions.normal"),
            item(
                Privacy::HideAmounts,
                "chrome:sensitive.descriptions.hideAmounts",
            ),
            item(Privacy::HideAll, "chrome:sensitive.descriptions.hideAll"),
        );
        let unlock_l = t("chrome:sensitive.hideOnUnlock");
        let unlock = p.prepare(
            check_row(
                tk,
                "sh-privacy-unlock",
                app.prefs.hide_on_unlock,
                false,
                None,
                &unlock_l,
                None,
            )
            .on_press(|s: &mut App| s.prefs.hide_on_unlock = !s.prefs.hide_on_unlock),
            "sh-privacy-unlock",
            unlock_l,
            true,
            false,
        );
        let menu = col()
            .w(tk.r(18.0))
            .label(t("chrome:sensitive.menuTitle"))
            // The label's shortcut is literally `⌘⇧H` in the web, on every platform.
            .child(super::popover_header(
                tk,
                &t("chrome:sensitive.menuTitle"),
                None,
                Some(super::menu_shortcut(tk, "⌘⇧H")),
            ))
            .child(
                col()
                    .w_full()
                    .padding(super::menu_pad(tk))
                    .child(i1)
                    .child(i2)
                    .child(i3)
                    .child(menu_sep(tk))
                    .child(unlock),
            );
        let (menu, keys) = p.finish_custom(menu);
        super::mount_menu_at(
            tk,
            layer,
            "sh-privacy-menu",
            "sh-privacy",
            Placement::BottomEnd,
            menu,
            keys,
            false,
            4.0,
        );
    }
    b
}

pub(crate) fn page_heading(tk: &Tk, key: &'static str, name: String) -> El {
    text(name.clone())
        .key(key)
        .role("heading")
        .level(1)
        .font(tk.tsm(600.))
        .color(tk.fg)
        .min_w(0.)
        .shrink()
        .truncate()
        .help_when_truncated(name)
}

/// Locked: the title bar keeps only the Alpha chip, right-aligned.
fn locked_bar(app: &App, tk: &Tk, chrome: rune::ChromeInsets, layer: &mut Vec<El>) -> El {
    // Only the alpha chip while locked, at the bar's right end as on Welcome and Setup (never by
    // the lock's wordmark); still the window's drag region: with drag-regions-only chrome
    // (`main.rs`), a bar without `.window_drag()` cannot move the window.
    let mut bar = row()
        .key("titlebar")
        .w_full()
        .h(40.0)
        .center_y()
        .justify_end()
        // The chip ends where the Windows caption buttons start.
        .pr(tk.r(0.75) + chrome.trailing)
        .fill(tk.chrome)
        .window_drag();
    if app.prefs.alpha_visible {
        bar = bar.child(alpha_chip(app, tk, layer));
    }
    bar
}

fn leading_pad(tk: &Tk) -> f32 {
    if cfg!(target_os = "macos") && !full_screen() {
        80.0_f32.max(tk.r(0.5))
    } else {
        tk.r(0.5)
    }
}

fn panel_button(app: &App, tk: &Tk) -> Option<El> {
    if !crate::assistant::toggle_available(app) {
        return None;
    }
    let open = crate::assistant::panel_shown(app);
    let (icon, label) = if open {
        (&I::PANEL_RIGHT_CLOSE, t("chrome:shell.hidePanel"))
    } else {
        (&I::PANEL_RIGHT_OPEN, t("chrome:shell.showPanel"))
    };
    Some(
        bar_button(tk, "sh-side-panel", icon, &label, open)
            .help(format!("{label} · {}", shortcut("I", false)))
            .expanded(open)
            .on_press(crate::assistant::toggle_side_panel),
    )
}

fn lock_button(tk: &Tk) -> El {
    bar_button(
        tk,
        "sh-lock",
        &I::LOCK_KEYHOLE,
        &tr(
            "chrome:shell.lockKassiberTitle",
            &[("shortcut", &shortcut("L", false))],
        ),
        false,
    )
    .label(t("chrome:shell.lockKassiber"))
    .on_press(|s: &mut App| super::overlays::lock(s))
}

/// Keep the drag area, edition, privacy controls and lock accessible while
/// the wallet owns the whole content area. No refresh or book switch here.
pub(super) fn wallet_task(
    app: &App,
    tk: &Tk,
    chrome: rune::ChromeInsets,
    layer: &mut Vec<El>,
) -> El {
    row()
        .key("titlebar")
        .w_full()
        .h(40.)
        .center_y()
        .fill(tk.chrome)
        .window_drag()
        .pl(leading_pad(tk).max(tk.r(1.)))
        .pr(tk.r(0.5) + chrome.trailing)
        .gap(tk.r(0.375))
        .child(super::wordmark::animated(
            app,
            super::wordmark::Site::Shell,
            1.,
            tk.sidebar_fg,
            false,
        ))
        .children(app.prefs.alpha_visible.then(|| alpha_chip(app, tk, layer)))
        .child(el().grow(1.))
        .child({
            let theme = app.shell.popup == Some(Popup::Theme);
            if theme {
                theme_menu(app, tk, layer, "sh-theme");
            }
            bar_button(
                tk,
                "sh-theme",
                &I::SUN_MOON,
                &t("chrome:theme.label"),
                theme,
            )
            .menu_trigger(theme, |a: &mut App| a.shell.toggle(Popup::Theme))
        })
        .child(privacy_menu(app, tk, layer))
        .child(lock_button(tk))
}

fn tools(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let label = t("chrome:shell.tools");
    let open = matches!(
        app.shell.popup,
        Some(Popup::Tools | Popup::RefreshMenu | Popup::Theme | Popup::Network)
    );
    match app.shell.popup {
        Some(Popup::Tools) => {
            let mut menu = Popup_::menu("sh-more", |a: &mut App| a.shell.popup = None);
            let (glyph, status) = network::menu_entry(app);
            for (key, icon, name, popup) in [
                (
                    "sh-refresh-caret",
                    &I::REFRESH_CW,
                    t("chrome:shell.refreshMenu.title"),
                    Popup::RefreshMenu,
                ),
                (
                    "sh-theme",
                    &I::SLIDERS_HORIZONTAL,
                    t("chrome:theme.label"),
                    Popup::Theme,
                ),
                ("sh-network", glyph, status, Popup::Network),
            ] {
                let item = menu_row(tk, key, Some(icon), &name, None)
                    .child(ic(&I::CHEVRON_RIGHT, tk.r(0.9), tk.muted_fg))
                    .on_press(move |a: &mut App| a.shell.toggle(popup));
                menu.item(item, key, name, true, false);
            }
            if matches!(app.route.path(), "/overview" | "/")
                && !app.ov.edit.on
                && !crate::txdetail::view::page_hidden(app)
                && let Some(snapshot) = app.snapshot()
            {
                menu.add(menu_sep(tk));
                let name = crate::overview::grid::copy::edit_home();
                let edit = menu_row(tk, "overview-edit", Some(&I::PENCIL), &name, None).on_press(
                    |a: &mut App, tx: &mut rune::Tx| {
                        a.shell.popup = None;
                        crate::overview::grid::enter_edit(a, tx);
                    },
                );
                menu.item(edit, "overview-edit", name, true, false);
                if app.demo.active.is_none() && !snapshot.needs_first_source() {
                    let name = t("overview:welcome.addConnectionAria");
                    let add = menu_row(tk, "add-connection", Some(&I::PLUS), &name, None).on_press(
                        |a: &mut App| {
                            a.shell.popup = None;
                            crate::overview::open_add_connection(a);
                        },
                    );
                    menu.item(add, "add-connection", name, true, false);
                }
            }
            menu.mount(
                tk,
                layer,
                col().w(tk.r(16.)).label(label.clone()),
                |list| super::glass(tk, col().min_h(0.).padding(super::menu_pad(tk)).child(list)),
                Placement::BottomEnd,
                4.,
            );
        }
        Some(Popup::RefreshMenu) => refresh_menu(app, tk, layer),
        Some(Popup::Theme) => theme_menu(app, tk, layer, "sh-more"),
        Some(Popup::Network | Popup::NetworkStatus) => network::mount(app, tk, layer),
        _ => {}
    }
    bar_button(tk, "sh-more", &I::ELLIPSIS, &label, open).menu_trigger(open, move |a: &mut App| {
        if open {
            a.shell.popup = None;
        } else {
            a.shell.toggle(Popup::Tools);
        }
    })
}

/// `chrome`: what the window's own controls take of the bar (`Cx::chrome_insets`). On Windows
/// Rune draws the minimize, maximize and close buttons over its right end, so the right cluster
/// ends where they start.
pub fn view(
    app: &App,
    tk: &Tk,
    chrome: rune::ChromeInsets,
    narrow: bool,
    layer: &mut Vec<El>,
) -> El {
    if app.locked {
        return locked_bar(app, tk, chrome, layer);
    }
    // macOS keeps the traffic lights' 80 pt free, except in full screen, where the lights are gone
    // and the bar's controls move to the edge (as T3 Code does).
    let leading_pad = leading_pad(tk);
    // The panel starts after the sidebar and has a 1px layout border. In
    // compact mode the arrows extend beyond the rail, so let them set the width.
    let folded = super::folded_for(app, narrow);
    let controls = row()
        .min_w(if folded {
            0.
        } else {
            super::sidebar::width(tk, folded) + 1. + tk.page_pad()
        })
        .pl(leading_pad)
        .pr(tk.r(0.75))
        .gap(tk.r(0.125))
        .center_y()
        .child(
            bar_button(
                tk,
                "sh-toggle-nav",
                &I::PANEL_LEFT,
                &tr(
                    "chrome:shell.toggleSidebarTitle",
                    &[("shortcut", &shortcut("B", false))],
                ),
                false,
            )
            .label(t("chrome:shell.toggleSidebar"))
            .on_press(move |s: &mut App| super::toggle_nav(s, narrow)),
        )
        // Like `window.history.back()`, the buttons never dim; the name is plain, the title
        // carries the shortcut.
        .child(
            bar_button(tk, "sh-back", &I::ARROW_LEFT, &back_label(false), false)
                .label(t("chrome:shell.back"))
                .on_press(|s: &mut App| s.go_back()),
        )
        .child(
            bar_button(tk, "sh-forward", &I::ARROW_RIGHT, &back_label(true), false)
                .label(t("chrome:shell.forward"))
                .on_press(|s: &mut App| s.go_forward()),
        );
    let page_actions = crate::custody::economics::title_actions(app, tk)
        .or_else(|| crate::transactions::title_actions(app, tk));
    // Let the title use spare space up to the status buttons. Keep the
    // equal halves when they centre the demo badge.
    let fit_status = page_actions.is_some() && app.demo.active.is_none();
    let leading = row()
        .key("sh-leading")
        .w(0.)
        .grow(1.)
        .min_w(leading_pad + tk.r(6.75))
        .pr(tk.r(0.5))
        .center_y()
        .child(controls)
        .child(page_heading(
            tk,
            "sh-page-title",
            super::navigation_title(app),
        ))
        .children(crate::wallets::detail::archive_flag(app, tk, narrow))
        .children(page_actions);

    let right = if fit_status {
        row()
    } else {
        row().w(0.).grow(1.)
    }
    .key("sh-right")
    .justify_end()
    .gap(tk.r(0.125))
    .pl(tk.r(0.5))
    .pr(tk.r(0.5) + chrome.trailing)
    .center_y()
    .child(freshness(app, tk, narrow))
    .children(notifications::button(app, tk, layer))
    .children(network::indicator(app, tk))
    .child(privacy_menu(app, tk, layer))
    .child(lock_button(tk))
    .child(tools(app, tk, layer))
    .children(panel_button(app, tk));

    row()
        .key("titlebar")
        .w_full()
        .h(40.0)
        .center_y()
        .fill(tk.chrome)
        .window_drag()
        .child(leading)
        .children(crate::demo::tag(app, tk))
        .child(right)
        .child(el().size(0.0, 0.0))
}

/// Whether the main window is in full screen (no traffic lights to leave room for). Read from the
/// live window: entering or leaving full screen resizes it, which redraws the bar.
fn full_screen() -> bool {
    crate::persist::window::handle()
        .and_then(|h| h.placement())
        .is_some_and(|p| p.full_screen)
}
