//! The sidebar (AppShell.tsx `AppSidebar`, `SidebarActions`, `NavUser`): brand, search row,
//! the Main group, footer actions, the book-set menu and the version line. Folded it is a
//! 3 rem icon rail whose rows show their names as tooltips.

use rune::{Color, El, Icon, ScrollSpec, col, el, row, text};

use super::{DEV_HIDDEN, DEV_LOCKED, MAIN_NAV, Popup, go, wordmark};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{dot, ic, motion};

/// Support rows: (i18n key of the label, icon, URL).
pub const SUPPORT_LINKS: &[(&str, &Icon, &str)] = &[
    (
        "chrome:shell.support.bugReport",
        &I::BUG,
        "https://github.com/bitcoinaustria/kassiber/issues/new?template=bug_report.yml",
    ),
    (
        "chrome:shell.support.discussions",
        &I::HEART,
        "https://github.com/bitcoinaustria/kassiber/discussions",
    ),
];

/// Bitcoin Austria's BTCPay point-of-sale page. Support's "Donate sats" asks first
/// ([`donate_dialog`]), then hands it to the system browser; Kassiber itself sends nothing.
pub const DONATE_URL: &str = "https://pay.bitcoin-austria.at/apps/2tg3auteqZ4CmboH97o5AvUc1cMU/pos";

/// Extras rows: (i18n key of the label, icon, route); `None` is the separator.
pub const EXTRAS: &[Option<(&str, &Icon, &str)>] = &[
    Some(("nav:book.ledger", &I::BOOK_OPEN, "/journals")),
    Some(("nav:book.reconcile", &I::FINGERPRINT, "/reconcile")),
    Some(("nav:book.sourceFunds", &I::BADGE_CHECK, "/source-of-funds")),
    None,
    Some((
        "chrome:shell.extras.exitCalculator",
        &I::LOG_OUT,
        "/exit-tax",
    )),
    Some((
        "chrome:shell.extras.privacyMirror",
        &I::EYE,
        "/privacy-mirror",
    )),
    Some((
        "chrome:shell.extras.keyExposure",
        &I::KEY_ROUND,
        "/key-exposure",
    )),
    Some((
        "chrome:shell.extras.chainAnalysis",
        &I::NETWORK,
        "/chain-analysis",
    )),
    Some(("chrome:shell.extras.egress", &I::PLANE, "/egress")),
];

/// `extrasActive`: arriving on a page that lives under Extras (a pill, a link on Reports, first
/// load) opens the fold, so the current page shows in the nav. Called on every route change.
pub fn reveal_route(app: &mut App) {
    let path = app.route.path().to_owned();
    let under_extras = EXTRAS
        .iter()
        .flatten()
        .any(|(_, _, href)| path == *href || path.starts_with(&format!("{href}/")));
    if under_extras {
        app.shell.extras_open = true;
    }
}

/// `{label} — {nav:devLocked}` (AppShell `lockRow`).
fn dev_locked_title(label: &str) -> String {
    format!("{label} — {}", t("nav:devLocked"))
}

/// `⌘K` on macOS, `Ctrl+K` elsewhere (with Shift: `⌘⇧A` / `Ctrl+Shift+A`).
pub fn shortcut(key: &str, shift: bool) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{}{key}", if shift { "⇧" } else { "" })
    } else {
        format!("Ctrl+{}{key}", if shift { "Shift+" } else { "" })
    }
}

fn is_active(app: &App, href: &str) -> bool {
    if crate::assistant::expanded(app) {
        return href == "/assistant";
    }
    let path = app.route.path();
    path == href || path.starts_with(&format!("{href}/"))
}

/// A page's row in place of its own fill: the light glides from the page shown to the one you
/// go to.
fn page_row(tk: &Tk, r: El, active: bool) -> El {
    motion::lit(
        r.fill(Color::TRANSPARENT),
        "sh-nav-current",
        active,
        tk.row_active,
        tk.r(0.375),
    )
}

/// A main nav row (`h-8 gap-2 rounded-md p-2 text-sm font-medium`), or a 2 rem square folded.
pub(crate) fn nav_button(
    tk: &Tk,
    key: String,
    glyph: &'static Icon,
    label: &str,
    active: bool,
    folded: bool,
    locked: bool,
) -> El {
    let ink = if active {
        tk.sidebar_fg
    } else {
        tk.sidebar_muted_fg
    };
    let mut r = row()
        .key(key)
        .h(tk.r(2.0))
        .center_y()
        .radius(tk.r(0.375))
        .fill(if active {
            tk.row_active
        } else {
            Color::TRANSPARENT
        })
        .role("link")
        .label(label.to_owned())
        .focusable(!locked);
    r = if folded {
        r.w(tk.r(2.0)).justify_center()
    } else {
        r.w_full().px(tk.r(0.5)).gap(tk.r(0.5))
    };
    if !locked {
        r = r.hover(tk.row_hover);
    } else {
        r = r.opacity(0.5).disabled(true);
    }
    r = r.child(ic(glyph, tk.r(1.0), ink));
    if !folded {
        r = r.child(
            text(label.to_owned())
                .font(tk.tsm(500.0))
                .color(ink)
                .grow(1.0)
                .truncate(),
        );
    } else {
        r = r.help(label.to_owned()).help_side(rune::Side::Right);
    }
    r
}

fn main_row(app: &App, tk: &Tk, item: &super::NavItem, folded: bool) -> El {
    let active = is_active(app, item.href);
    let href = item.href;
    let mut r = nav_button(
        tk,
        format!("sh-nav{}", item.href),
        item.icon,
        &item.text(),
        active,
        folded,
        false,
    )
    .on_press(move |s: &mut App| go(s, href));
    r = page_row(tk, r, active);
    if item.href == "/review"
        && let Some(b) = &app.badges
    {
        let total = b.total();
        let blocker = b.quarantine.unwrap_or(0.0) > 0.0;
        let tone = if blocker { &tk.alert } else { &tk.warn };
        if total > 0.0 {
            let label = if total > 99.0 {
                "99+".to_owned()
            } else {
                format!("{}", total as usize)
            };
            let aria = tc("nav:badge.review", total as usize, &[]);
            r = if folded {
                r.child(
                    dot(tk.r(0.5), tone.text)
                        .border(2.0, tk.chrome)
                        .absolute(tk.r(1.25), tk.r(0.25))
                        .label(aria),
                )
            } else {
                r.child(
                    row()
                        .h(tk.r(1.25))
                        .min_w(tk.r(1.25))
                        .px(tk.r(0.25))
                        .center()
                        .radius(tk.r(0.375))
                        .fill(if blocker {
                            tk.alert.solid.alpha(0.15)
                        } else {
                            tk.warn.solid.alpha(0.15)
                        })
                        .label(aria)
                        .child(
                            text(label)
                                .font(tk.txs(500.0).features("'tnum' 1"))
                                .color(tone.text),
                        ),
                )
            };
        } else if b.journals_needs_processing {
            let d = dot(tk.r(0.5), tk.warn.text).label(t("nav:badge.journals"));
            r = if folded {
                r.child(d.border(2.0, tk.chrome).absolute(tk.r(1.25), tk.r(0.25)))
            } else {
                r.child(d.mr(tk.r(0.25)))
            };
        }
    }
    r
}

/// A footer action row; dev-locked rows stay visible but inert with an explanatory title.
fn action_row(
    app: &App,
    tk: &Tk,
    label: &str,
    glyph: &'static Icon,
    href: &'static str,
    folded: bool,
) -> El {
    let locked = DEV_LOCKED.contains(&href) && !app.prefs.developer_tools;
    let active = is_active(app, href);
    let r = nav_button(
        tk,
        format!("sh-act{href}"),
        glyph,
        label,
        active,
        folded,
        locked,
    );
    let r = page_row(tk, r, active);
    if locked {
        r.help(dev_locked_title(label))
    } else {
        r.on_press(move |s: &mut App| go(s, href))
    }
}

/// A collapsible footer group header (Support, Extras) with its rotating chevron. Folded, a
/// press unfolds the nav and opens the group.
fn group_header(
    tk: &Tk,
    key: &str,
    glyph: &'static Icon,
    label: &str,
    open: bool,
    folded: bool,
    support: bool,
) -> El {
    let mut r = nav_button(tk, key.to_owned(), glyph, label, false, folded, false)
        .role("button")
        .expanded(open)
        .on_press(move |s: &mut App, tx: &mut rune::Tx| {
            let flag = if support {
                &mut s.shell.support_open
            } else {
                &mut s.shell.extras_open
            };
            *flag = folded || !*flag;
            if *flag {
                tx.scroll_into_view(if support {
                    "sh-support-list"
                } else {
                    "sh-extras-list"
                });
            }
            if folded {
                super::toggle_nav(s, super::narrow_now(s));
            }
        });
    if !folded {
        r = r.child(
            ic(&I::CHEVRON_RIGHT, tk.r(0.875), tk.sidebar_muted_fg)
                .icon_rotation(if open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                })
                .motion(motion::GLIDE),
        );
    }
    r
}

/// The sub-list, indented on the left only: its rows end where the main rows end.
fn sub_list(tk: &Tk, rows: Vec<El>) -> El {
    col()
        .ml(tk.r(0.875))
        .pl(tk.r(0.625))
        .py(tk.r(0.125))
        .gap(tk.r(0.25))
        .border_sides([0.0, 0.0, 0.0, 1.0], tk.sidebar_border)
        .border_layout()
        .transition(motion::unfold())
        .children(rows)
}

/// A sub row (`h-7 px-2 rounded-md text-sm`, 0.875 rem icons).
fn sub_row(
    app: &App,
    tk: &Tk,
    key: String,
    glyph: &'static Icon,
    label: &str,
    href: Option<&'static str>,
) -> El {
    let locked = href.is_some_and(|h| DEV_LOCKED.contains(&h)) && !app.prefs.developer_tools;
    let active = href.is_some_and(|h| is_active(app, h));
    let ink = if active {
        tk.sidebar_fg
    } else {
        tk.sidebar_muted_fg
    };
    let mut r = row()
        .key(key)
        .w_full()
        .h(tk.r(1.75))
        .px(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.375))
        .role("link")
        .label(label.to_owned())
        .child(ic(glyph, tk.r(0.875), ink))
        .child(
            text(label.to_owned())
                .font(tk.tsm(400.0))
                .color(ink)
                .truncate(),
        );
    if locked {
        r = r.opacity(0.5).disabled(true).help(dev_locked_title(label));
    } else {
        r = r.hover(tk.row_hover).focusable(true);
        if let Some(h) = href {
            r = r.on_press(move |s: &mut App| go(s, h));
        }
    }
    page_row(tk, r, active)
}

fn initials(name: &str) -> String {
    let mut out: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect();
    if out.chars().count() < 2 {
        out = name
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect();
    }
    out.to_uppercase()
}

fn nav_user(app: &App, tk: &Tk, folded: bool, layer: &mut Vec<El>) -> El {
    let status = app.snapshot().and_then(|s| s.status.clone());
    let name = status
        .as_ref()
        .and_then(|s| s.workspace.clone())
        .unwrap_or_else(|| t("chrome:shell.user.fallbackWorkspace"));
    let detail = status
        .as_ref()
        .and_then(|s| s.profile.clone())
        .unwrap_or_else(|| t("chrome:shell.user.fallbackProfile"));
    // A book named like its set ("Regtest Demo" in "Regtest Demo") shows the name once.
    let show_detail = detail != name;
    let menu_label = super::books::switch_label(app);
    let detail_line = |color| {
        show_detail.then(|| {
            text(detail.clone())
                .font(tk.txs(400.0))
                .color(color)
                .truncate_middle()
        })
    };
    let avatar = |size: f32| {
        row()
            .size(size, size)
            .center()
            .radius(tk.r(0.5))
            .fill(tk.row_active)
            // AvatarFallback `rounded-lg bg-sidebar-row-active text-sm font-medium`.
            .child(
                text(initials(&name))
                    .font(tk.tsm(500.0))
                    .color(tk.sidebar_fg),
            )
    };
    let open = app.shell.popup == Some(Popup::Books);
    let mut trigger = row()
        .key("sh-book-crumb")
        .center_y()
        .radius(tk.r(0.375))
        .fill(if open {
            tk.row_active
        } else {
            Color::TRANSPARENT
        })
        .hover(tk.row_hover)
        .role("button")
        .label(menu_label.clone())
        .help(menu_label)
        .focusable(true)
        .expanded(open)
        .on_press(super::books::toggle);
    trigger = if folded {
        trigger
            .size(tk.r(2.25), tk.r(2.25))
            .justify_center()
            .child(avatar(tk.r(2.25)))
    } else {
        trigger
            .w_full()
            .h(tk.r(3.0))
            .px(tk.r(0.5))
            .gap(tk.r(0.5))
            .child(avatar(tk.r(2.0)))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    // `grid text-sm leading-tight`: the name takes the 1.25 line height; the
                    // `text-xs` detail sets its own (1 rem).
                    .child(
                        text(name.clone())
                            .font(tk.tsm(500.0).lh(tk.r(0.875) * 1.25))
                            .color(tk.sidebar_fg)
                            .truncate_middle(),
                    )
                    .children(detail_line(tk.muted_fg)),
            )
            .child(ic(&I::CHEVRONS_UP_DOWN, tk.r(1.0), tk.sidebar_fg))
    };
    if open {
        super::books::mount(app, tk, layer, folded);
    }
    row()
        .key("sh-user")
        .w_full()
        .justify_center()
        .child(trigger)
}

fn version_line(app: &App, tk: &Tk) -> El {
    let release = app
        .daemon_ready
        .as_ref()
        .and_then(|r| r["version"].as_str())
        .map(str::to_owned);
    let short = env!("KASSIBER_SHORT_COMMIT");
    let (version, title) = match &release {
        Some(v) => (
            tr("chrome:shell.version.releaseLabel", &[("version", v)]),
            tr(
                "chrome:shell.version.releaseTitle",
                &[("version", v), ("commit", short)],
            ),
        ),
        None => (
            t("chrome:shell.version.devLabel"),
            tr("chrome:shell.version.devTitle", &[("commit", short)]),
        ),
    };
    // The line checks GitHub when pressed (`runManualAppUpdateCheck`): every press is a one-off
    // check (`kassiber update --once`).
    let title = tr("chrome:shell.version.checkTitle", &[("build", &title)]);
    // `inline-flex w-full items-center justify-center gap-1 px-2 pb-1 text-xs leading-none`; the
    // link's name is its text without the aria-hidden `·`, its title the build line.
    let leading_none = |s: rune::TextStyle| s.lh(tk.r(0.75));
    row()
        .key("sh-version")
        .w_full()
        .px(tk.r(0.5))
        .pb(tk.r(0.25))
        .center_y()
        .justify_center()
        .gap(tk.r(0.25))
        .role("link")
        .label(format!("{version} · {short}"))
        .help(title)
        .on_press(crate::native::update::run_manual)
        .child(
            text(version.clone())
                .font(leading_none(tk.txs(400.0)))
                .color(tk.muted_fg)
                .truncate_middle(),
        )
        .child(
            text("·")
                .font(leading_none(tk.txs(400.0)))
                .color(tk.muted_fg)
                .a11y_hidden(),
        )
        .child(
            text(short)
                .font(leading_none(tk.txs(400.0).mono()))
                .color(tk.muted_fg),
        )
}

fn main_links(app: &App, tk: &Tk, folded: bool, width: f32) -> (El, El) {
    let pad = tk.r(0.5);
    // The Main group.
    let mut nav = col().key("sh-main-links").w_full().gap(tk.r(0.25));
    if folded {
        nav = nav.items_center();
    }
    for item in MAIN_NAV {
        if item.href == "/assistant" && !app.prefs.ai_features {
            continue;
        }
        if item.href == "/transfers" && !folded {
            nav = nav.child(sub_list(
                tk,
                vec![sub_row(
                    app,
                    tk,
                    "sh-nav/transfers".into(),
                    item.icon,
                    &item.text(),
                    Some(item.href),
                )],
            ));
        } else {
            nav = nav.child(main_row(app, tk, item, folded));
        }
    }
    // SidebarGroup `gap-1.5 px-2 py-1.5`; the label `mb-1 text-xs font-medium`. Folded, the label
    // stays in layout at `-mt-8` and opacity 0: with its line, margin and the group's gap that nets
    // the items up to the group's top edge, so the folded group has no top padding.
    let mut group = col().w_full().px(pad).py(tk.r(0.375)).gap(tk.r(0.375));
    if folded {
        group = group.pt(0.0);
    } else {
        group = group.child(
            text(t("nav:section.main"))
                .font(tk.txs(500.0))
                .color(tk.sidebar_muted_fg.alpha(0.8))
                .px(tk.r(0.5))
                .mb(tk.r(0.25)),
        );
    }
    let content = col()
        .key("sh-sidebar-content")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(group.child(nav))
        .child(el().grow(1.));

    // The groups scroll with the links, leaving the book switcher and Settings pinned.
    let mut actions = col().w_full().gap(tk.r(0.25));
    if folded {
        actions = actions.items_center();
    }
    if app.prefs.developer_tools {
        actions = actions.child(action_row(
            app,
            tk,
            &t("nav:book.activity"),
            &I::HISTORY,
            "/activity",
            folded,
        ));
        actions = actions.child(action_row(
            app,
            tk,
            &t("nav:book.logs"),
            &I::SQUARE_TERMINAL,
            "/logs",
            folded,
        ));
    }
    actions = actions.child(group_header(
        tk,
        "sh-support",
        &I::LIFE_BUOY,
        &t("chrome:shell.support.title"),
        app.shell.support_open && !folded,
        folded,
        true,
    ));
    if app.shell.support_open && !folded {
        let rows = SUPPORT_LINKS
            .iter()
            .enumerate()
            .map(|(i, (label, glyph, url))| {
                let url = *url;
                sub_row(app, tk, format!("sh-support-{i}"), glyph, &t(label), None)
                    .on_press(move |s: &mut App, tx: &mut rune::Tx| open_link(s, tx, url))
            })
            .chain(std::iter::once(
                sub_row(
                    app,
                    tk,
                    "sh-support-donate".into(),
                    &I::BITCOIN,
                    &t("chrome:shell.support.donateSats"),
                    None,
                )
                .on_press(|s: &mut App| s.shell.donate_confirm = true),
            ))
            .collect();
        actions = actions.child(sub_list(tk, rows).key("sh-support-list"));
    }
    actions = actions.child(group_header(
        tk,
        "sh-extras",
        &I::PLUS,
        &t("chrome:shell.extras.title"),
        app.shell.extras_open && !folded,
        folded,
        false,
    ));
    if app.shell.extras_open && !folded {
        let mut rows = Vec::new();
        for (i, e) in EXTRAS.iter().enumerate() {
            match e {
                None => rows.push(
                    el().key(format!("sh-extras-sep{i}"))
                        .h(1.0)
                        .mx(tk.r(0.5))
                        .my(tk.r(0.25))
                        .fill(tk.sidebar_border),
                ),
                Some((label, glyph, href)) => {
                    if DEV_HIDDEN.contains(href) && !app.prefs.developer_tools {
                        continue;
                    }
                    rows.push(sub_row(
                        app,
                        tk,
                        format!("sh-extra{href}"),
                        glyph,
                        &t(label),
                        Some(href),
                    ));
                }
            }
        }
        actions = actions.child(sub_list(tk, rows).key("sh-extras-list"));
    }
    let settings_active = app.shell.settings_open;
    // The web's Settings row has no shortcut hint (⌘, lives in the native menu only).
    let settings = nav_button(
        tk,
        "sh-settings".into(),
        &I::SETTINGS,
        &t("nav:book.settings"),
        settings_active,
        folded,
        false,
    )
    .on_press(crate::settings::open);
    let settings =
        // `mt-1 -mx-2 border-t border-sidebar-border/60 px-2 pt-1`: the rule spans the footer.
        col()
            .key("sh-settings-row")
            .w(width)
            // Folded, the rail's centring already spans the rule across it.
            .ml(if folded { 0.0 } else { -pad })
            .mt(tk.r(0.25))
            .px(pad)
            .pt(tk.r(0.25))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.sidebar_border.alpha(0.6))
            .border_layout()
            .items_center()
            .child(if folded { settings } else { settings.w_full() });

    (content.child(actions.px(pad)), settings)
}

pub(crate) fn width(tk: &Tk, folded: bool) -> f32 {
    if folded { tk.r(3.) } else { tk.sidebar_width }
}

pub(crate) fn search_shortcut(tk: &Tk) -> El {
    row()
        .h(tk.r(1.25))
        .min_w(tk.r(1.25))
        .px(tk.r(0.25))
        .center()
        .radius(tk.r(0.25))
        .fill(tk.sidebar_control)
        .child(
            text(shortcut("K", false))
                .font(tk.tkbd())
                .color(tk.sidebar_muted_fg),
        )
}

pub const DEFAULT_WIDTH: u16 = 256;
pub const WIDTHS: std::ops::RangeInclusive<u16> = 224..=360;

#[derive(Default)]
pub struct Interaction {
    hover: bool,
    deadline: Option<f64>,
    resizing: Option<u16>,
}

pub fn dismiss(a: &mut App) {
    a.shell.sidebar = Interaction::default();
    a.shell.nav_peek = false;
}

pub fn poll(a: &mut App, tx: &mut rune::Tx) -> bool {
    let narrow = super::narrow_now(a);
    if !narrow {
        a.shell.nav_peek = false;
    }
    if a.locked || crate::settings::showing(a) || !super::folded_for(a, narrow) {
        let was = a.shell.sidebar.hover;
        a.shell.sidebar.hover = false;
        a.shell.sidebar.deadline = None;
        return was;
    }
    let Some(at) = a.shell.sidebar.deadline else {
        return false;
    };
    if a.clock < at {
        tx.wake_after(std::time::Duration::from_secs_f64(at - a.clock));
        return false;
    }
    // An open menu can be anchored to the temporary sidebar. Keep the
    // pending leave until that menu closes, without waking on a timer.
    if a.shell.sidebar.hover && a.shell.popup.is_some() {
        return false;
    }
    a.shell.sidebar.deadline = None;
    if !a.shell.sidebar.hover
        && (a.shell.popup.is_some()
            || a.native.commands.is_some()
            || a.native.prompt.is_some()
            || a.shell.nav_peek)
    {
        return false;
    }
    a.shell.sidebar.hover = !a.shell.sidebar.hover;
    true
}

pub fn escape(a: &mut App) -> bool {
    if (a.shell.nav_peek || a.shell.sidebar.hover) && a.shell.popup.is_none() {
        dismiss(a);
        return true;
    }
    false
}

#[test]
fn hover_waits_for_dwell_and_keeps_the_anchor_until_the_popup_closes() {
    let mut a = crate::app::tests::quiet_app();
    let mut tx = rune::Tx::default();
    a.locked = false;
    a.prefs.nav_collapsed = true;
    a.shell.sidebar.deadline = Some(0.4);
    a.clock = 0.3;
    assert!(!poll(&mut a, &mut tx) && rail_visible(&a));
    a.clock = 0.41;
    assert!(poll(&mut a, &mut tx) && !rail_visible(&a));
    a.shell.sidebar.deadline = Some(0.56);
    a.shell.popup = Some(Popup::Books);
    a.clock = 0.6;
    assert!(!poll(&mut a, &mut tx) && !rail_visible(&a));
    a.shell.close_popups();
    assert!(poll(&mut a, &mut tx) && rail_visible(&a));
    assert!(a.prefs.nav_collapsed);
}

fn peeking(a: &App, narrow: bool) -> bool {
    a.shell.sidebar.hover || (narrow && a.shell.nav_peek)
}

/// A popup anchored to a rail button must close when the expanded list replaces it.
pub fn rail_visible(a: &App) -> bool {
    let narrow = super::narrow_now(a);
    super::folded_for(a, narrow) && !peeking(a, narrow)
}

pub fn layout(
    app: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    folded: bool,
    narrow: bool,
    layer: &mut Vec<El>,
) -> El {
    let peek = folded && peeking(app, narrow);
    let mut nav = view(app, cx, tk, folded && !peek, layer);
    if folded {
        nav = nav.on_hover_change(|a: &mut App, inside, tx: &mut rune::Tx| {
            let state = &mut a.shell.sidebar;
            state.deadline = if inside != state.hover && !a.shell.nav_peek {
                let delay = if inside { 0.4 } else { 0.15 };
                tx.wake_after(std::time::Duration::from_secs_f64(delay));
                Some(tx.clock() + delay)
            } else {
                None
            };
        });
    }
    if !peek {
        return nav;
    }
    // Reserve only the icon strip. Keep the existing navigation subtree and
    // anchors above the page, below all menus and dialogs.
    let mut slot = el().w(width(tk, true)).h_full().paint_order(30);
    if app.shell.nav_peek {
        slot = slot.child(
            el().absolute(0., 0.)
                .w(cx.window_size().0)
                .h_full()
                .role("none")
                .on_press(dismiss),
        );
    }
    slot.child(
        nav.absolute(0., 0.)
            .border_sides([0., 1., 0., 0.], tk.border)
            .box_shadow(rune::Shadow {
                blur: tk.r(1.),
                y: 2.,
                color: Color::BLACK.alpha(0.13),
                ..Default::default()
            }),
    )
}

fn resize_rail(tk: &Tk, width: f32) -> El {
    let scale = tk.rem / 16.;
    el().key("sh-rail")
        .w(tk.r(0.5))
        .h_full()
        .absolute(width - tk.r(0.25), 0.)
        .paint_order(20)
        .role("separator")
        .focusable(true)
        .label(t("chrome:shell.resizeSidebar"))
        .help(t("chrome:shell.resizeSidebar"))
        .cursor(rune::Cursor::ResizeColumn)
        .hover(tk.row_hover)
        .focus_ring(1., 0., tk.ring)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, tx: &mut rune::Tx| {
            if d.phase == rune::Phase::Down {
                a.shell.sidebar.resizing = Some(a.prefs.sidebar_width);
            }
            if let Some(start) = a.shell.sidebar.resizing {
                tx.instant();
                a.prefs.sidebar_width = ((f32::from(start) + d.dx / scale).round() as u16)
                    .clamp(*WIDTHS.start(), *WIDTHS.end());
            }
            if d.phase == rune::Phase::Up {
                a.shell.sidebar.resizing = None;
            }
        })
        .on_double_press(|a: &mut App, tx: &mut rune::Tx| {
            tx.instant();
            a.prefs.sidebar_width = DEFAULT_WIDTH;
        })
        .on_key(|a: &mut App, e: &rune::KeyEvent, tx: &mut rune::Tx| {
            use rune::Key;
            let w = a.prefs.sidebar_width;
            let next = match e.key {
                Key::Left => w - 8,
                Key::Right => w + 8,
                Key::Home => *WIDTHS.start(),
                Key::End => *WIDTHS.end(),
                Key::Enter => DEFAULT_WIDTH,
                _ => return false,
            };
            tx.instant();
            a.prefs.sidebar_width = next.clamp(*WIDTHS.start(), *WIDTHS.end());
            true
        })
}

fn view(app: &App, cx: &rune::Cx<App>, tk: &Tk, folded: bool, layer: &mut Vec<El>) -> El {
    let width = width(tk, folded);
    let pad = tk.r(0.5);

    // The folded K shares the rail's square hit target and icon centre.
    let link = row()
        .key("sh-brand")
        .center_y()
        .radius(tk.r(0.375))
        .role("link")
        .label(t("chrome:shell.overviewLink"))
        .focusable(true)
        .on_press(|s: &mut App| go(s, "/overview"))
        .child(wordmark::animated(
            app,
            wordmark::Site::Shell,
            1.,
            tk.sidebar_fg,
            folded,
        ));
    let brand = row().key("sh-brand-row").h(tk.r(2.0)).center_y();
    let brand = if folded {
        brand.child(
            link.size(tk.r(2.), tk.r(2.))
                .justify_center()
                .hover(tk.row_hover),
        )
    } else {
        brand.px(pad).child(link.h(tk.r(1.75)))
    };
    let brand = if !folded && app.prefs.alpha_visible && !app.locked {
        let chip = super::titlebar::alpha_chip(app, tk, layer);
        // Centred in the brand row, the 13 pt block's bottom lands on the wordmark's baseline
        // (the R's tail drops below it), as on the lock screen.
        brand.gap(tk.r(0.375)).child(chip)
    } else {
        brand
    };
    let search_name = t("search:global");
    let mut search = nav_button(
        tk,
        "sh-search-row".into(),
        &I::SEARCH,
        &t("chrome:shell.searchLabel"),
        app.shell.popup == Some(Popup::Search),
        folded,
        false,
    )
    .role("button")
    .expanded(app.shell.popup == Some(Popup::Search))
    .label(search_name.clone())
    .help(search_name)
    .on_press(|s: &mut App| s.shell.toggle(Popup::Search));
    if !folded {
        search = search.child(search_shortcut(tk));
    }
    let wallet = crate::wallets::tree::sidebar(app, cx, tk, folded, layer);
    let show_search = folded || wallet.is_none() || !crate::wallets::tree::inline_filter(app);
    let label = if wallet.is_some() {
        "connections:dashboard.eyebrow"
    } else {
        "nav:section.main"
    };
    let header = col()
        .w_full()
        .px(pad)
        .pt(tk.r(0.25))
        .pb(tk.r(0.25))
        .gap(tk.r(0.25))
        .child(brand)
        .children(show_search.then_some(search));

    let (content, settings) = match wallet {
        Some(content) => (content, None),
        None => {
            let (content, settings) = main_links(app, tk, folded, width);
            (content, Some(settings))
        }
    };
    // SidebarFooter, overridden to `gap-1 p-2` in AppShell.
    let mut footer = col()
        .w_full()
        .padding(pad)
        .gap(tk.r(0.25))
        .children(settings);
    // Keep an update or a download reachable even with only the icon rail visible.
    if let Some(pill) = crate::native::update::pill(app, tk, folded) {
        footer = footer.child(pill);
    }
    footer = footer.child(nav_user(app, tk, folded, layer));
    if folded {
        footer = footer.items_center();
    } else {
        footer = footer.child(version_line(app, tk));
    }

    // The persistent sidebar has a focusable divider. A temporary overlay or
    // folded rail keeps the click target without changing the saved width.
    let rail = if !folded && !super::nav_folded(app, cx) {
        resize_rail(tk, width)
    } else {
        el().key("sh-rail")
            .w(tk.r(1.0))
            .h_full()
            .absolute(width - tk.r(0.5), 0.0)
            .paint_order(20)
            .role("button")
            .label(crate::i18n::t("chrome:shell.toggleSidebar"))
            .help(crate::i18n::t("chrome:shell.toggleSidebar"))
            .focusable(false)
            .cursor(rune::Cursor::ResizeColumn)
            .on_press(|s: &mut App| {
                let narrow = super::narrow_now(s);
                super::toggle_nav(s, narrow);
            })
    };

    col()
        .key("sh-sidebar")
        .w(width)
        .h_full()
        .fill(tk.chrome)
        .role("navigation")
        .label(t(label))
        .child(header)
        .child(content)
        .child(footer)
        .child(rail)
}

/// Hands `url` to the system browser, with a toast when there is none to take it.
fn open_link(app: &mut App, tx: &mut rune::Tx, url: &str) {
    if tx.open_url(url).is_err() {
        app.toast(
            crate::app::ToastTone::Error,
            &t("settings:marketData.openLinkErrorTitle"),
            Some(t("settings:marketData.openLinkErrorBody")),
            Some("open-link"),
        );
    }
}

/// "Donate sats" confirmation: names the page and its server before the browser opens it.
/// Cancel, Escape and the backdrop close it.
pub fn donate_dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    if !app.shell.donate_confirm || app.locked {
        return;
    }
    use crate::ui::button::{Size, Variant, button};
    let close = |s: &mut App| s.shell.donate_confirm = false;
    crate::settings::controls::confirm_dialog(
        app,
        tk,
        layer,
        "sh-donate-dialog",
        &crate::settings::controls::Ask::tr(
            "chrome:shell.support.donateConfirm",
            &[("host", "pay.bitcoin-austria.at")],
        ),
        button(
            tk,
            "sh-donate-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.cancel"),
            true,
        )
        .on_press(close),
        button(
            tk,
            "sh-donate-open",
            Variant::Default,
            Size::Sm,
            None,
            &t("chrome:shell.support.donateOpen"),
            true,
        )
        .autofocus()
        .on_press(|s: &mut App, tx: &mut rune::Tx| {
            s.shell.donate_confirm = false;
            open_link(s, tx, DONATE_URL);
        }),
        close,
    );
}
