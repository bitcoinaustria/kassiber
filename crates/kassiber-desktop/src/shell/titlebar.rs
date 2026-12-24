//! Navigation and the current page title, followed by book status and actions. A payment that
//! owns the whole content area keeps a shorter bar ([`wallet_task`]).

use rune::{Color, El, Icon, col, el, row, text};
use rune_kit::Placement;

use super::sidebar::shortcut;
use super::{Popup, check_row, menu_row, menu_sep, navigation_title, network, notifications};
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

/// Expanded sidebar and entry screens share the same alpha notice.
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

/// The title bar's book status, only when it needs the user (owner feedback: no standing "Up to
/// date", and a running job is the notifications' to show): a failed refresh or source, or
/// journals waiting. A quiet book says nothing about the remote chain tip. It and a running sync
/// or journal run draw nothing here; the refresh button, the seam, the refresh card and the
/// notifications show the work, the refresh button's tooltip and the refresh menu's header still
/// name the state, and a zero-size live region keeps announcing it to assistive technology. In a
/// narrow window only the dot shows (the words stay in its help and spoken label), so the right
/// cluster leaves the title room.
fn freshness(app: &App, tk: &Tk, narrow: bool) -> El {
    let f = freshness_state(app);
    let (color, label, _) = freshness_look(tk, f);
    // The open refresh card shows (and announces) the running step; the title bar gives way.
    if f == Freshness::Syncing && super::progress::card_open(app) {
        return el().key("sh-freshness").size(0.0, 0.0);
    }
    if matches!(
        f,
        Freshness::Idle | Freshness::Offline | Freshness::Syncing | Freshness::Processing
    ) {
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
        .child(freshness_dot(app, tk, color, false));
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

/// Refresh and its menu as one split pill: it stays special (two pressables sharing one
/// shape), but uses the ghost icon button's height, ink and hover, rounded only on the outside.
fn refresh_split(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let open = app.shell.popup == Some(Popup::RefreshMenu);
    let h = tk.r(2.0);
    // Busy while either job runs: a refresh waits for both (`refresh_book_with`).
    let watching = crate::wallets::watch::running(app);
    let working = app.busy.syncing || app.busy.processing || watching;
    let spin = if working {
        crate::ui::loading(tk.r(1.0), tk.muted_fg)
    } else {
        ic(&I::REFRESH_CW, tk.r(1.0), tk.muted_fg)
    };
    let left = button::surface(
        tk,
        row().key("sh-refresh").size(h, h).center(),
        button::Variant::Ghost,
    )
    .corners([h / 2.0, 0.0, 0.0, h / 2.0])
    .role("button")
    .label(t("chrome:shell.refresh"))
    // The freshness lives here while it's fine: "No refresh running · Refresh book set (⌘R)".
    .help(format!(
        "{} · {}",
        freshness_look(tk, freshness_state(app)).1,
        tr(
            "chrome:shell.refreshTitle",
            &[("shortcut", &shortcut("R", false))]
        )
    ))
    .focusable(true)
    .busy(working)
    .disabled(app.switching())
    .on_press(|s: &mut App| s.refresh_book_from_title_bar(false))
    .child(spin);
    let mut caret = button::surface(
        tk,
        row().key("sh-refresh-caret").w(tk.r(1.25)).h(h).center(),
        button::Variant::Ghost,
    )
    .corners([0.0, h / 2.0, h / 2.0, 0.0])
    .border_sides([0.0, 0.0, 0.0, 1.0], tk.border.alpha(tk.border.a * 0.6))
    .border_layout();
    if open {
        caret = caret.fill(button::soft_fill(tk));
    }
    let caret = caret
        .role("button")
        .label(t("chrome:shell.refreshMenu.options"))
        .help(t("chrome:shell.refreshMenu.options"))
        .focusable(true)
        .disabled(app.switching())
        .child(ic(&I::CHEVRON_DOWN, tk.r(0.75), tk.muted_fg))
        .menu_trigger(open, |s: &mut App| s.shell.toggle(Popup::RefreshMenu));
    if open {
        let processing = app.busy.processing;
        let mut p = Popup_::menu("sh-refresh-caret", |s: &mut App| s.shell.popup = None)
            .list_key("sh-refresh-menu-surface");
        // The wallet or node this page shows, without the rest of the book.
        let local = crate::wallets::RefreshTarget::current(app).map(|target| {
            let label = t(if target.node {
                "chrome:shell.refreshMenu.node"
            } else {
                "chrome:shell.refreshMenu.wallet"
            });
            let enabled = !target.busy && !working && !app.switching();
            let glyph = if target.node { &I::ZAP } else { &I::WALLET };
            let item = menu_row(tk, "sh-refresh-current", Some(glyph), &label, None);
            let item = if enabled {
                item.on_press(move |s: &mut App| {
                    s.shell.popup = None;
                    target.run(s);
                })
            } else {
                item.disabled(true).opacity(0.5)
            };
            p.prepare(item, "sh-refresh-current", label, enabled, false)
        });
        // A live wallet sync holds the book: refreshing it all waits until that request ends.
        let whole = |item: El, rescan: bool| {
            if watching {
                item.disabled(true).opacity(0.5)
            } else {
                item.on_press(move |s: &mut App| {
                    s.shell.popup = None;
                    s.refresh_book_from_title_bar(rescan);
                })
            }
        };
        let all_l = t("chrome:shell.refresh");
        let all = p.prepare(
            whole(
                menu_row(
                    tk,
                    "sh-refresh-all",
                    Some(&I::REFRESH_CW),
                    &all_l,
                    Some(&shortcut("R", false)),
                ),
                false,
            ),
            "sh-refresh-all",
            all_l,
            !watching,
            false,
        );
        let rep_l = t("chrome:shell.refreshMenu.reprocessJournals");
        let mut reprocess = menu_row(
            tk,
            "sh-refresh-journals",
            Some(&I::CLIPBOARD_LIST),
            &rep_l,
            Some(&shortcut("J", true)),
        );
        reprocess = if processing {
            reprocess.disabled(true).opacity(0.5)
        } else {
            reprocess.on_press(|s: &mut App| {
                s.shell.popup = None;
                s.process_journals();
            })
        };
        let reprocess = p.prepare(reprocess, "sh-refresh-journals", rep_l, !processing, false);
        let res_l = t("chrome:shell.refreshMenu.fullRescan");
        let rescan = p.prepare(
            whole(
                menu_row(
                    tk,
                    "sh-refresh-rescan",
                    Some(&I::ROTATE_CCW),
                    &res_l,
                    Some(&shortcut("R", true)),
                ),
                true,
            ),
            "sh-refresh-rescan",
            res_l,
            !watching,
            false,
        );
        let live = live_updates(app, tk, &mut p, working || app.switching());
        let menu = col()
            .w(tk.r(if live.is_some() { 21.0 } else { 15.0 }))
            .padding(super::menu_pad(tk))
            .child(refresh_status(app, tk))
            .child(menu_sep(tk))
            .children(local)
            .child(all)
            .child(reprocess)
            .child(rescan)
            .children(live);
        let (menu, keys) = p.finish_custom(menu);
        super::mount_menu_at(
            tk,
            layer,
            "sh-refresh-menu",
            "sh-refresh-group",
            Placement::BottomEnd,
            menu,
            keys,
            true,
            4.0,
        );
    }
    row()
        .key("sh-refresh-group")
        .center_y()
        .child(left)
        .child(caret)
}

/// Live updates of the wallet this page shows, with what its server sees meanwhile. Opening the
/// menu only reads local state; nothing connects before the item is pressed.
fn live_updates(app: &App, tk: &Tk, p: &mut Popup_, busy: bool) -> Option<El> {
    let (wallet, active, online) = crate::wallets::watch::current(app)?;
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
    let enabled = active || (online && !busy);
    let item = check_row(
        tk,
        "sh-wallet-live",
        active,
        false,
        None,
        &title,
        Some(&hint),
    );
    let item = if enabled {
        item.on_press(move |a: &mut App| crate::wallets::watch::toggle(a, &target))
    } else {
        item.disabled(true).opacity(0.5)
    };
    let live = p.prepare(item, "sh-wallet-live", title, enabled, false);
    let label = t("chrome:watch.settings");
    let options = menu_row(tk, "sh-watch-settings", Some(&I::SETTINGS), &label, None)
        .on_press(|a: &mut App| crate::settings::open_section(a, "bitcoin"));
    let options = p.prepare(options, "sh-watch-settings", label, true, false);
    Some(
        col()
            .w_full()
            .child(menu_sep(tk))
            .child(live)
            .child(options),
    )
}

/// The refresh menu's first line: the book status, always (the menu is opened on demand, so
/// naming a quiet state here isn't standing chrome), with the running step while syncing.
fn refresh_status(app: &App, tk: &Tk) -> El {
    let f = freshness_state(app);
    let (color, label, pulse) = freshness_look(tk, f);
    let detail = if f == Freshness::Syncing {
        app.busy.progress.clone()
    } else {
        None
    };
    let mut texts = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(
            text(t("chrome:shell.freshness.label"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        )
        .child(
            text(label.clone())
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .truncate(),
        );
    if let Some(d) = &detail {
        texts = texts.child(
            text(d.clone())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    row()
        .key("sh-refresh-status")
        .w_full()
        .px(tk.r(0.5))
        .py(tk.r(0.375))
        .gap(tk.r(0.5))
        .role("status")
        .label(match &detail {
            Some(d) => format!("{} {label} · {d}", t("chrome:shell.freshness.label")),
            None => format!("{} {label}", t("chrome:shell.freshness.label")),
        })
        .items_start()
        // The dot sits on the state's line (under the `text-xs` caption and the `gap-0.5`).
        .child(
            col().w(tk.r(1.0)).pt(tk.r(1.125)).child(
                row()
                    .w_full()
                    .h(tk.r(1.25))
                    .center()
                    .child(freshness_dot(app, tk, color, pulse)),
            ),
        )
        .child(texts)
}

/// Appearance and the current page’s optional actions share one keyboard menu.
fn more(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let open = app.shell.popup == Some(Popup::More);
    let label = t("chrome:notifications.moreActionsShort");
    if open {
        let mut menu = Popup_::menu("sh-more", |a: &mut App| a.shell.popup = None);
        if matches!(app.route.path(), "/overview" | "/")
            && !app.ov.edit.on
            && !crate::txdetail::view::page_hidden(app)
            && let Some(snapshot) = app.snapshot()
        {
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
            menu.add(menu_sep(tk));
        }
        // A payment being prepared keeps its own units.
        if !crate::wallets::focused(app) {
            let unit = if app.prefs.currency == Currency::Btc {
                crate::format::book_currency(app)
            } else {
                "BTC".into()
            };
            let name = tr("chrome:currencyToggle.switchTo", &[("unit", &unit)]);
            let currency = menu_row(tk, "sh-currency", Some(&I::ARROW_LEFT_RIGHT), &name, None)
                .on_press(|a: &mut App| {
                    a.prefs.currency = match a.prefs.currency {
                        Currency::Btc => Currency::Fiat,
                        Currency::Fiat => Currency::Btc,
                    };
                    a.shell.popup = None;
                });
            menu.item(currency, "sh-currency", name, true, false);
            menu.add(menu_sep(tk));
        }
        menu.add(super::menu_label(tk, &t("chrome:theme.label")));
        for (mode, key, glyph) in [
            (ThemeMode::System, "chrome:theme.system", &I::SUN_MOON),
            (ThemeMode::Light, "chrome:theme.light", &I::SUN),
            (ThemeMode::Dark, "chrome:theme.dark", &I::MOON),
        ] {
            let name = t(key);
            let id = format!("sh-theme-{mode:?}");
            let checked = app.prefs.theme == mode;
            let item = check_row(tk, id.clone(), checked, true, Some(glyph), &name, None).on_press(
                move |a: &mut App| {
                    a.prefs.theme = mode;
                    a.shell.popup = None;
                },
            );
            menu.item(item, id, name, true, checked);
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
    bar_button(tk, "sh-more", &I::ELLIPSIS, &label, open)
        .menu_trigger(open, |a: &mut App| a.shell.toggle(Popup::More))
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

/// Transparent drag region over the sky. Match the native traffic lights
/// and keep controls below the Windows caption buttons.
pub(crate) const ENTRY_INSET: f32 = 40.;
pub(crate) fn entry(app: &App, tk: &Tk, chrome: rune::ChromeInsets, layer: &mut Vec<El>) -> El {
    let mut bar = row()
        .key("titlebar")
        .w_full()
        .h(ENTRY_INSET)
        .center_y()
        .justify_end()
        // The chip ends where the Windows caption buttons start.
        .pr(tk.r(0.75) + chrome.trailing)
        .window_drag();
    if app.prefs.alpha_visible {
        bar = bar.child(alpha_chip(app, tk, layer));
    }
    bar
}

fn leading_pad(tk: &Tk, chrome: rune::ChromeInsets) -> f32 {
    // macOS keeps the traffic lights' 80 pt free, except in full screen, where the lights are gone
    // and the bar's controls move to the edge (as T3 Code does).
    let pad = if cfg!(target_os = "macos") && !full_screen() {
        80.0_f32.max(tk.r(0.5))
    } else {
        tk.r(0.5)
    };
    pad.max(chrome.leading)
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

/// Keep the drag area, edition, appearance, privacy controls and lock accessible while
/// a payment owns the whole content area. No refresh or book switch here.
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
        .pl(leading_pad(tk, chrome).max(tk.r(1.)))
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
        .child(more(app, tk, layer))
        .child(privacy_menu(app, tk, layer))
        .child(lock_button(tk))
}

/// `chrome`: what the window's own controls take of the bar (`Cx::chrome_insets`). On Windows
/// Rune draws the minimize, maximize and close buttons over its right end, so the right cluster
/// ends where they start.
pub fn view(
    app: &App,
    tk: &Tk,
    chrome: rune::ChromeInsets,
    folded: bool,
    narrow: bool,
    layer: &mut Vec<El>,
) -> El {
    if app.locked {
        return entry(app, tk, chrome, layer);
    }
    let leading_pad = leading_pad(tk, chrome);
    let leading_w = if folded {
        leading_pad + tk.r(6.75)
    } else {
        super::sidebar::width(tk, folded) + 1. + tk.page_pad()
    };
    let leading = row()
        .key("sh-leading")
        .min_w(leading_w)
        .pl(leading_pad)
        .pr(tk.r(0.5))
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

    // The title yields to the status controls and the native caption buttons.
    let heading = row()
        .grow(1.)
        .w(0.)
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.5))
        .child(page_heading(tk, "sh-page-title", navigation_title(app)))
        .children(crate::wallets::detail::archive_flag(app, tk, narrow))
        .children(crate::demo::tag(app, tk));
    let mut right = row()
        .key("sh-right")
        .shrink()
        .gap(tk.r(0.125))
        .pl(tk.r(0.5))
        .pr(tk.r(0.5) + chrome.trailing)
        .center_y()
        .child(freshness(app, tk, narrow))
        .child(refresh_split(app, tk, layer))
        .child(notifications::button(app, tk, layer))
        .child(more(app, tk, layer))
        .child(privacy_menu(app, tk, layer))
        .child(network::button(app, tk, layer))
        .child(lock_button(tk));
    if crate::assistant::toggle_available(app) {
        let open = crate::assistant::panel_shown(app);
        right = right.child(
            bar_button(
                tk,
                "sh-side-panel",
                if open {
                    &I::PANEL_RIGHT_CLOSE
                } else {
                    &I::PANEL_RIGHT_OPEN
                },
                &t("assistant:panel.toggle"),
                open,
            )
            .expanded(open)
            .help(format!(
                "{} · {}",
                t("assistant:panel.toggle"),
                shortcut("I", false)
            ))
            .on_press(crate::assistant::toggle_side_panel),
        );
    }

    row()
        .key("titlebar")
        .w_full()
        .h(40.0)
        .center_y()
        .fill(tk.chrome)
        .window_drag()
        .child(leading)
        .child(heading)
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
