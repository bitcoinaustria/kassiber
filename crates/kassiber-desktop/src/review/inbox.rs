//! The Review screen (`routes/Review.tsx`): everything that waits on the owner, in one place —
//! moves between wallets to confirm (`ReviewTransfers.tsx`), then what cannot be booked yet.

use rune::{Color, Cx, El, col, el, row, text};
use serde_json::Value;

use super::kit;
use super::model::{self, s};
use super::state::{self, Review};
use super::{Popup, cards, dialogs, toggle};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self as btn, Size, Variant};
use crate::ui::popup::TriggerExt;
use crate::ui::{ic, sensitive, surface};

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let rv = &app.review.rv;
    let updating = Review::refreshing(app);
    let failed_run = rv.q.attention().and_then(|a| a.last_error()).is_some();
    let clear = rv.readiness == crate::reports::report::model::CoreReadiness::Ready
        && !updating
        && !failed_run
        && app.badges.as_ref().is_some_and(|b| {
            b.quarantine_attention.or(b.quarantine).unwrap_or(0.0) == 0.0
                && !b.journals_needs_processing
        })
        && rv.tr.live.as_ref().is_some_and(Vec::is_empty);
    let mut page = col()
        .key("review")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
        .child(checks(app, tk, layer, clear));
    if updating {
        page = page.child(
            row()
                .key("rv-updating")
                .gap(tk.r(0.5))
                .center_y()
                .role("status")
                .child(kit::spinner(tk, tk.r(0.875)))
                .child(
                    text(t("review:inbox.updating"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    if clear {
        // An owner request over the web's edge-to-edge card, which was easy to miss: the empty
        // state sits in the middle of the free space, centred, without a card around it.
        page = page.child(crate::ui::feedback::all_clear(
            tk,
            "review-clear",
            t("review:inbox.clear.title"),
            t("review:inbox.clear.body"),
            None,
            crate::ui::feedback::free_height(app, tk, tk.r(2.0) + tk.section_gap()),
        ));
        dialogs::mount(app, tk, layer);
        if crate::wallets::add::showing(app) {
            crate::overview::add_connection::dialog(app, cx, tk, layer);
        }
        return page;
    }
    // Quick yes-or-no decisions first, wider apart than the rows inside them (`space-y-6`).
    // Keyed, so the "Updating" line above it does not remount it (focus stays in the list).
    let mut sections = col().key("rv-sections").w_full().gap(tk.r(1.5));
    if let Some(notice) = crate::reports::report::blockers::inbox(tk, &rv.readiness) {
        sections = sections.child(notice);
    }
    if let Some(tr) = transfers(app, cx, tk, layer) {
        sections = sections.child(tr);
    }
    sections = sections.child(cards::section(app, cx, tk, layer));
    page = page.child(sections);
    dialogs::mount(app, tk, layer);
    if crate::wallets::add::showing(app) {
        crate::overview::add_connection::dialog(app, cx, tk, layer);
    }
    page
}

fn checks(app: &App, tk: &Tk, layer: &mut Vec<El>, clear: bool) -> El {
    let open = matches!(app.review.popup, Some(Popup::Checks));
    let trigger = btn::button(
        tk,
        "rv-checks",
        Variant::Outline,
        Size::Sm,
        Some(&I::CHEVRON_DOWN),
        &t("review:checks.run"),
        true,
    )
    .menu_trigger(open, |a: &mut App| toggle(a, Popup::Checks));
    if open {
        let mut menu =
            crate::ui::popup::Popup::menu("rv-checks", |a: &mut App| a.review.popup = None);
        for (key, glyph, label, href) in [
            (
                "rv-payment",
                &I::LANDMARK,
                "review:payments.title",
                super::payments::ROUTE,
            ),
            (
                "rv-address",
                &I::FINGERPRINT,
                "review:checks.address",
                "/review/address",
            ),
            (
                "rv-export",
                &I::ARROW_LEFT_RIGHT,
                "review:checks.exports",
                "/review/exports",
            ),
        ] {
            let name = t(label);
            menu.item(
                menu_item(tk, key.into(), glyph, name.clone(), name.clone()).on_press(
                    move |a: &mut App| {
                        a.review.popup = None;
                        a.navigate(href);
                    },
                ),
                key,
                name,
                true,
                false,
            );
        }
        menu.mount(
            tk,
            layer,
            col().padding(tk.r(0.35)),
            |l| l.radius(tk.r(0.6)).fill(tk.popover).border(1., tk.border),
            rune_kit::Placement::BottomEnd,
            4.,
        );
    }
    let mut actions = row().center_y().gap(tk.r(0.5)).flex_wrap();
    let attention = app
        .review
        .rv
        .q
        .attention()
        .map_or(0, |s| s.attention_count());
    if !clear
        && app.prefs.ai_features
        && !app.prefs.hide_sensitive()
        && (attention > 0
            || app
                .review
                .rv
                .tr
                .live
                .as_ref()
                .is_some_and(|cs| !cs.is_empty()))
    {
        let idle = !app.assistant.streaming;
        let mut b = btn::button(
            tk,
            "rv-fix-assistant",
            Variant::Outline,
            Size::Sm,
            Some(&I::SPARKLES),
            &t("review:checks.ai"),
            idle,
        );
        if idle {
            b = b.on_press(move |a: &mut App| crate::assistant::fix_quarantine(a, attention));
        }
        actions = actions.child(b);
    }
    row()
        .w_full()
        .justify_between()
        .center_y()
        .flex_wrap()
        .gap(tk.r(0.5))
        .child(
            text(t(if clear {
                "nav:book.review"
            } else {
                "review:checks.inbox"
            }))
            .font(tk.tlg(600.))
            .color(tk.fg)
            .role("heading")
            .level(1),
        )
        .child(actions.child(trigger))
}

fn info_toggle(a: &mut App, key: &str) {
    toggle(a, Popup::Info(key.to_owned()));
}

/// `ReviewTransfers`.
fn transfers(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let trs = &app.review.rv.tr;
    let title = t("review:inbox.transfers.title");
    if trs.live.is_none() && trs.loading {
        // Holds the place, so the causes below do not jump down when it loads.
        return Some(
            col()
                .key("rv-transfers")
                .w_full()
                .gap(tk.r(0.75))
                .busy(true)
                .label(title.clone())
                .child(
                    text(title)
                        .font(tk.tsm(600.0))
                        .color(tk.fg)
                        .role("heading")
                        .level(2),
                )
                .child(surface(tk).w_full().h(tk.r(5.0))),
        );
    }
    if trs.failed {
        return Some(
            surface(tk)
                .key("rv-transfers")
                .w_full()
                .padding(tk.card_pad())
                .role("alert")
                .child(
                    text(title)
                        .font(tk.tsm(600.0))
                        .color(tk.fg)
                        .role("heading")
                        .level(2),
                )
                .child(
                    text(t("review:inbox.transfers.unavailable"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .mt(tk.r(0.25)),
                ),
        );
    }
    let cands = trs.candidates();
    if cands.is_empty() && trs.undo.is_none() && trs.error.is_none() {
        return None;
    }
    let hidden = app.prefs.hide_sensitive();
    let exact = state::exact_selection(trs, &cands);
    let eligible = cands.iter().filter(|c| model::exact_candidate(c)).count();
    let exceptions = cands.len() - eligible;
    let grouped = eligible > 1 && !trs.expanded;
    let page_size = 20;
    let pages = cands.len().div_ceil(page_size);
    let page = trs.page.min(pages.saturating_sub(1));
    let refreshing = Review::refreshing(app);
    let bulk_busy = app.review.rv.bulk.as_ref().is_some_and(|b| b.busy);
    let mut heading = row()
        .gap(tk.r(0.5))
        .items_end()
        .flex_wrap()
        .role("heading")
        .level(2)
        .label(title.clone())
        .child(text(title.clone()).font(tk.tsm(600.0)).color(tk.fg));
    if !cands.is_empty() {
        heading = heading.child(
            text(tc("review:inbox.transfers.count", cands.len(), &[]))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    }
    let ik = "rv-transfers-about";
    let left = row()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .center_y()
        .child(heading)
        .child(kit::info_note(
            tk,
            ik,
            t("review:inbox.transfers.aboutLabel"),
            &[
                t("review:inbox.transfers.why"),
                t("review:inbox.transfers.policyNote"),
            ],
            app.review.popup == Some(Popup::Info(ik.into())),
            layer,
            info_toggle,
        ));
    // Shrinks and wraps its buttons, and the header wraps it under the title, so a long German
    // label at a large UI scale never pushes "Link manually" past the window.
    let mut right = row()
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .min_w(0.0)
        .shrink();
    // Several ticked suggestions are set aside in one step.
    let chosen = cands
        .iter()
        .filter(|c| trs.selected.contains(&model::candidate_key(c)))
        .count();
    if eligible > 0 && chosen == 0 && cands.len() > 1 {
        right = right.child(
            btn::button(
                tk,
                "rv-select-exact",
                Variant::Outline,
                Size::Sm,
                Some(&I::CHECK),
                &tc(
                    "review:checks.select",
                    eligible.min(model::MAX_EXACT_PAIRS),
                    &[],
                ),
                true,
            )
            .on_press(state::select_exact),
        );
    }
    if !trs.selected.is_empty() {
        right = right.child(
            btn::button(
                tk,
                "rv-clear-selection",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("review:checks.clear"),
                true,
            )
            .on_press(|a: &mut App| a.review.rv.tr.selected.clear()),
        );
    }
    if chosen > 0 {
        let enabled = trs.saving == 0 && !bulk_busy;
        let mut b = btn::button(
            tk,
            "rv-dismiss-selected",
            Variant::Outline,
            Size::Sm,
            None,
            &tc("review:inbox.transfers.dismissSelected", chosen, &[]),
            enabled,
        );
        if enabled {
            b = b.on_press(state::dismiss_selected);
        }
        right = right.child(b);
    }
    // While the journals recalculate the daemon could link more than the list shows, so the bulk
    // step waits for the fresh list.
    if !exact.is_empty() && (trs.expanded || grouped || exceptions > 0) {
        let enabled = !refreshing && trs.saving == 0 && !bulk_busy;
        let mut b = btn::button(
            tk,
            "rv-pair-exact",
            Variant::Default,
            Size::Sm,
            None,
            &tc("review:inbox.transfers.pairExact", exact.len(), &[]),
            enabled,
        );
        if enabled {
            b = b.on_press(state::prepare_bulk);
        }
        right = right.child(b);
    }
    // "Link manually" on Transfers, on a new link.
    if !trs.expanded {
        right = right.child(
            btn::button(
                tk,
                "rv-link-manually",
                Variant::Outline,
                Size::Sm,
                Some(&I::LINK_2),
                &t("review:inbox.transfers.linkManually"),
                true,
            )
            .role("link")
            .on_press(|a: &mut App| a.navigate("/transfers?link=new")),
        );
    }
    let mut sec = col()
        .key("rv-transfers")
        .w_full()
        .gap(tk.r(0.75))
        .role("region")
        .label(title)
        .child(
            row()
                .key("rv-transfers-header")
                .w_full()
                .gaps(tk.r(0.5), tk.r(0.5))
                .center_y()
                .justify_between()
                .flex_wrap()
                .child(left)
                .child(right),
        );
    // Both live regions stay mounted, so a screen reader announces what appears in them.
    let mut status = row()
        .key("rv-transfers-status")
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .role("status")
        .live_region(rune::LiveRegion::Polite);
    if trs.saving > 0 {
        status = status.child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(kit::spinner(tk, tk.r(0.75)))
                .child(
                    text(t("review:inbox.transfers.saving"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    } else if let Some(u) = &trs.undo {
        status = status
            .child(sensitive(
                u.label.clone(),
                tk.txs(400.0),
                tk.muted_fg,
                hidden,
            ))
            .child(
                btn::button(
                    tk,
                    "rv-undo",
                    Variant::Link,
                    Size::Xs,
                    None,
                    &t("review:inbox.transfers.undo"),
                    true,
                )
                .on_press(state::run_undo),
            );
    }
    // `empty:hidden`: an empty live region takes no room (nor the gap above it).
    if trs.saving == 0 && trs.undo.is_none() {
        status = status.h(0.0).mt(-tk.r(0.75));
    }
    sec = sec.child(status);
    if let Some(e) = &trs.error {
        sec = sec.child(
            text(e.clone())
                .font(tk.txs(400.0))
                .color(tk.destructive)
                .role("alert")
                .wrap(),
        );
    }
    if chosen > 0 && exact.is_empty() {
        sec = sec.child(
            text(t(if chosen > model::MAX_EXACT_PAIRS {
                "review:checks.limit"
            } else {
                "review:checks.mixed"
            }))
            .font(tk.tsm(400.))
            .color(tk.warn.text)
            .wrap(),
        );
    }
    if grouped {
        sec = sec.child(
            surface(tk)
                .w_full()
                .padding(tk.card_pad())
                .gap(tk.r(0.35))
                .child(
                    row()
                        .center_y()
                        .gap(tk.r(0.625))
                        .child(ic(&I::CHECK, tk.r(1.25), tk.good.text))
                        .child(
                            text(tc("review:checks.ready", eligible, &[]))
                                .font(tk.tlg(600.))
                                .color(tk.fg)
                                .wrap(),
                        ),
                )
                .child(
                    text(if eligible > model::MAX_EXACT_PAIRS {
                        t("review:checks.limit")
                    } else {
                        t("review:checks.eligible")
                    })
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .wrap(),
                ),
        );
    }
    if trs.expanded && pages > 1 {
        let start = page * page_size;
        let mut pager = row().w_full().gap(tk.r(0.5)).center_y().flex_wrap().child(
            text(format!(
                "{}–{} / {}",
                start + 1,
                (start + page_size).min(cands.len()),
                cands.len()
            ))
            .font(tk.tsm(500.))
            .color(tk.muted_fg),
        );
        for (next, glyph, key, label) in [
            (
                page.checked_sub(1),
                &I::CHEVRON_LEFT,
                "rv-prev-page",
                "common:actions.back",
            ),
            (
                ((page + 1) < pages).then_some(page + 1),
                &I::CHEVRON_RIGHT,
                "rv-next-page",
                "common:actions.next",
            ),
        ] {
            let mut b = btn::button(
                tk,
                key,
                Variant::Outline,
                Size::Xs,
                Some(glyph),
                &t(label),
                next.is_some(),
            );
            if let Some(n) = next {
                b = b.on_press(move |a: &mut App| a.review.rv.tr.page = n);
            }
            pager = pager.child(b);
        }
        sec = sec.child(pager);
    }
    if !cands.is_empty() && (!grouped || exceptions > 0) {
        let width = cx.layout_size("rv-moves").map(|[w, _]| w).unwrap_or(1100.0);
        let wide = width >= tk.r(55.0);
        let shown = if trs.expanded { page_size } else { 1 };
        let mut ul = surface(tk)
            .key("rv-moves")
            .w_full()
            .role("list")
            .clip_rounded(tk.r(0.75));
        let visible = cands
            .iter()
            .filter(|c| !grouped || !model::exact_candidate(c));
        for (i, c) in visible
            .skip(if trs.expanded { page * page_size } else { 0 })
            .take(shown)
            .enumerate()
        {
            let lead = (!trs.expanded).then_some(if grouped { exceptions } else { cands.len() });
            let mut r = candidate_row(app, cx, tk, c, wide, lead, layer);
            if i > 0 {
                r = r.border_sides([1.0, 0.0, 0.0, 0.0], tk.border);
            }
            ul = ul.child(r);
        }
        sec = sec.child(ul);
    }
    if cands.len() > 1 {
        let label = if trs.expanded {
            t("review:inbox.transfers.showFewer")
        } else {
            tc("review:checks.show", cands.len(), &[])
        };
        sec = sec.child(
            btn::button(
                tk,
                "rv-moves-more",
                Variant::Ghost,
                Size::Sm,
                Some(if trs.expanded {
                    &I::CHEVRON_UP
                } else {
                    &I::CHEVRON_DOWN
                }),
                &label,
                true,
            )
            .expanded(trs.expanded)
            .on_press(|a: &mut App| {
                let tr = &mut a.review.rv.tr;
                tr.expanded = !tr.expanded;
                tr.page = 0;
                // Bulk actions must never include a choice hidden by a folded list.
                if !tr.expanded {
                    tr.selected.clear();
                }
            }),
        );
    }
    Some(sec)
}
fn chip(
    tk: &Tk,
    label: String,
    glyph: Option<&'static rune::Icon>,
    fg: Color,
    bg: Color,
    border: Color,
) -> El {
    let _ = (bg, border);
    let mut r = row().gap(tk.r(0.25)).center_y();
    if let Some(g) = glyph {
        r = r.child(ic(g, tk.r(0.75), fg));
    }
    r.child(text(label).font(tk.t2xs(500.0).lh(tk.r(1.0))).color(fg))
}

/// Tailwind tints for the chips: (text, fill, border).
fn tint(tk: &Tk, name: &str) -> (Color, Color, Color) {
    let h = |x: &str| rune::color::hex(x).unwrap();
    match (name, tk.dark) {
        ("sky", false) => (h("#075985"), h("#f0f9ff"), h("#bae6fd")),
        ("sky", true) => (
            h("#e0f2fe"),
            h("#082f49").alpha(0.4),
            h("#38bdf8").alpha(0.3),
        ),
        ("amber", false) => (h("#92400e"), h("#fffbeb"), h("#fde68a")),
        ("amber", true) => (
            h("#fef3c7"),
            h("#451a03").alpha(0.4),
            h("#fbbf24").alpha(0.3),
        ),
        ("emerald", false) => (h("#065f46"), h("#ecfdf5"), h("#a7f3d0")),
        ("emerald", true) => (
            h("#d1fae5"),
            h("#022c22").alpha(0.4),
            h("#34d399").alpha(0.3),
        ),
        (_, false) => (h("#991b1b"), h("#fef2f2"), h("#fecaca")),
        (_, true) => (
            h("#fee2e2"),
            h("#450a0a").alpha(0.4),
            h("#f87171").alpha(0.3),
        ),
    }
}

/// The buttons cell: the wider of Link (check glyph) and Review… as `Size::Xs` outline
/// buttons draw them (measured, borders included), then the "More" icon button.
fn buttons_w(tk: &Tk) -> f32 {
    let text_w = |k: &str| rune::text::measure(&t(k), &[], tk.txs(500.0), None).0 + 1.0;
    let link = 2.0 * tk.r(0.5) + tk.r(0.75) + tk.r(0.25) + text_w("review:inbox.transfers.pair");
    let review = 2.0 * tk.r(0.625) + text_w("review:inbox.transfers.review");
    link.max(review) + 2.0 + tk.r(0.125) + tk.r(1.75)
}

/// The first button of a row (`button:not([role="checkbox"])`): Link, or Review….
pub fn primary_key(c: &Value) -> String {
    let key = model::candidate_key(c);
    if model::needs_review(c) {
        format!("rv-review-{key}")
    } else {
        format!("rv-pair-{key}")
    }
}

/// `DropdownMenuItem` (`px-2 py-1.5 text-sm`, a muted `size-4` glyph).
fn menu_item(tk: &Tk, key: String, glyph: &'static rune::Icon, label: String, name: String) -> El {
    row()
        .key(key)
        .w_full()
        .h(tk.r(0.375) * 2.0 + tk.r(1.25))
        .px(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .role("menuitem")
        .label(name)
        .focusable(true)
        .child(ic(glyph, tk.r(1.0), tk.muted_fg))
        .child(text(label).font(tk.tsm(400.0)).color(tk.fg))
}

/// The row's "More" menu: set aside, another receipt on Transfers, and both sides on
/// Transactions (`TransactionsMenuItems`).
fn move_menu(tk: &Tk, layer: &mut Vec<El>, anchor: &str, c: &Value, route: &str) {
    let key = model::candidate_key(c);
    let (out_id, in_id) = (s(c, "out_id"), s(c, "in_id"));
    let c1 = c.clone();
    let close = |a: &mut App| a.review.popup = None;
    let (o1, o2, i1) = (out_id.clone(), out_id.clone(), in_id.clone());
    let mut p = crate::ui::popup::Popup::menu(anchor, close);
    let (k, l) = (
        format!("rv-menu-dismiss-{key}"),
        t("review:inbox.transfers.dismiss"),
    );
    p.item(
        menu_item(
            tk,
            k.clone(),
            &I::X,
            l.clone(),
            tr("review:inbox.transfers.dismissLabel", &[("route", route)]),
        )
        .on_press(move |a: &mut App| {
            a.review.popup = None;
            state::decide(a, &c1, false);
        }),
        k,
        l,
        true,
        false,
    );
    let (k, l) = (
        format!("rv-menu-relink-{key}"),
        t("review:inbox.transfers.linkDifferently"),
    );
    p.item(
        menu_item(
            tk,
            k.clone(),
            &I::LINK_2,
            l.clone(),
            tr(
                "review:inbox.transfers.linkDifferentlyLabel",
                &[("route", route)],
            ),
        )
        .role("menuitem")
        .on_press(move |a: &mut App| {
            a.review.popup = None;
            a.navigate(&format!("/transfers?link={o1}"));
        }),
        k,
        l,
        true,
        false,
    );
    p.add(el().h(1.0).w_full().my(tk.r(0.25)).fill(tk.border));
    let (k, l) = (
        format!("rv-menu-sent-{key}"),
        t("review:transfersPage.rowMenu.showSent"),
    );
    p.item(
        menu_item(tk, k.clone(), &I::ARROW_UP_RIGHT, l.clone(), l.clone()).on_press(
            move |a: &mut App| {
                a.review.popup = None;
                a.navigate(&format!("/transactions?tx={o2}"));
            },
        ),
        k,
        l,
        true,
        false,
    );
    let (k, l) = (
        format!("rv-menu-received-{key}"),
        t("review:transfersPage.rowMenu.showReceived"),
    );
    p.item(
        menu_item(tk, k.clone(), &I::ARROW_UP_RIGHT, l.clone(), l.clone()).on_press(
            move |a: &mut App| {
                a.review.popup = None;
                a.navigate(&format!("/transactions?tx={i1}"));
            },
        ),
        k,
        l,
        true,
        false,
    );
    // `DropdownMenuContent`: the glass popover (`rounded-md border p-1`) with its drop shadow.
    p.mount(
        tk,
        layer,
        col().min_w(tk.r(8.0)).padding(tk.r(0.25)),
        |l| {
            l.radius(tk.r(0.375))
                .fill(tk.popover)
                .border(1.0, tk.fg.alpha(0.10))
                .box_shadow(rune::Shadow {
                    y: 16.0,
                    blur: 40.0,
                    spread: -18.0,
                    color: Color::BLACK.alpha(if tk.dark { 0.8 } else { 0.55 }),
                    ..rune::Shadow::default()
                })
        },
        rune_kit::Placement::BottomEnd,
        4.0,
    );
}

/// `CandidateRow`: tick and date, route, amount, what linking records and why it is suggested,
/// then Link (or Review… for anything less than an exact, uncontested match) and the menu.
fn candidate_row(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    c: &Value,
    wide: bool,
    lead: Option<usize>,
    layer: &mut Vec<El>,
) -> El {
    let hidden = app.prefs.hide_sensitive();
    let key = model::candidate_key(c);
    let route = if hidden {
        t("review:inbox.transfers.title")
    } else {
        tr(
            "review:inbox.transfers.route",
            &[
                ("from", &s(c, "out_wallet_label")),
                ("to", &s(c, "in_wallet_label")),
            ],
        )
    };
    let ty = model::move_type(c);
    // Only a known treatment gets a chip; an unknown one is never shown as tax-neutral.
    let (_, terms_policy) = model::candidate_terms(c);
    let policy = match terms_policy.as_str() {
        "carrying-value" => Some(true),
        "taxable" => Some(false),
        _ => None,
    };
    let review = model::needs_review(c);
    let evidence = if s(c, "method") == "ownership_graph" {
        "ownership"
    } else if s(c, "confidence") == "exact" {
        "exact"
    } else {
        "likely"
    };
    let (oa, ia) = (s(c, "out_asset"), s(c, "in_asset"));
    let same = model::is_bitcoin(&oa) == model::is_bitcoin(&ia)
        && (model::is_bitcoin(&oa) || oa.to_uppercase() == ia.to_uppercase());
    let fee = model::num(c, "swap_fee_msat");
    let show_received = !same || fee <= 0.0;
    let date = sensitive(
        crate::format::short_date(c["out_occurred_at"].as_str()),
        if wide { tk.txs(400.0) } else { tk.t2xs(400.0) }.features("'tnum' 1"),
        tk.muted_fg,
        hidden,
    );
    let k0 = key.clone();
    let tick = kit::checkbox(
        tk,
        format!("rv-select-{key}"),
        app.review.rv.tr.selected.contains(&key),
        true,
        tr("review:inbox.transfers.selectLabel", &[("route", &route)]),
    )
    .on_press(move |a: &mut App| state::toggle_selected(a, &k0));
    let date = row()
        .gap(tk.r(0.625))
        .center_y()
        .children(app.review.rv.tr.expanded.then_some(tick))
        .child(date);
    // From over to (the table kit's stacked route), fitted to the cell's last laid-out width.
    let route_key = format!("rv-route-{key}");
    let route_w = cx
        .layout_size(&route_key)
        .map(|[w, _]| w)
        .filter(|w| *w > 0.0)
        .unwrap_or(tk.r(16.0));
    let (out_kind, in_kind) = (s(c, "out_wallet_kind"), s(c, "in_wallet_kind"));
    let route_el =
        row()
            .key(route_key)
            .min_w(0.0)
            .grow(1.0)
            .w(0.0)
            .child(crate::custody::kit::route_stack(
                app,
                cx,
                tk,
                &s(c, "out_wallet_label"),
                &s(c, "in_wallet_label"),
                crate::custody::model::rail_for_leg(Some(&oa), Some(&out_kind)),
                crate::custody::model::rail_for_leg(Some(&ia), Some(&in_kind)),
                false,
                route_w,
            ));
    use crate::ui::table as tb;
    let leg_quantity = |side: &str, asset: &str| {
        let amount = &c[format!("{side}_amount_msat")];
        amount
            .as_i64()
            .map(i128::from)
            .or_else(|| amount.as_str()?.parse::<i128>().ok())
            .map(|n| {
                let qty = crate::custody::model::msat_asset(n, asset, false);
                if crate::i18n::lang().is_german() {
                    qty.replacen('.', ",", 1)
                } else {
                    qty
                }
            })
            .unwrap_or_else(|| "—".into())
    };
    let mut amount = col()
        .items_end()
        .child(tb::num(tk, leg_quantity("out", &oa), tk.fg, hidden));
    let fee_label = || {
        let f = if model::is_bitcoin(&oa) {
            model::msat(fee)
        } else {
            model::leg_amount(fee, &oa)
        };
        tr("review:inbox.transfers.fee", &[("amount", &f)])
    };
    amount = if show_received {
        amount.child(
            row()
                .gap(tk.r(0.25))
                .child(
                    text("→")
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .a11y_hidden(),
                )
                .child(tb::num_sub(tk, leg_quantity("in", &ia), hidden)),
        )
    } else {
        amount.child(tb::num_sub(tk, fee_label(), hidden))
    };
    let amount = amount.min_w(tk.r(9.0));
    // `flex-wrap gap-x-2 gap-y-0.5`.
    let mut kind = row()
        .min_w(0.0)
        .gaps(tk.r(0.125), tk.r(0.5))
        .center_y()
        .flex_wrap();
    let glyph: &'static rune::Icon = match ty {
        "transfer" => &I::ARROW_LEFT_RIGHT,
        "bitcoinSwap" => &I::REPEAT,
        _ => &I::SHUFFLE,
    };
    if ty == "transfer" {
        kind = kind.child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(ic(glyph, tk.r(0.75), tk.muted_fg))
                .child(
                    text(t("review:inbox.transfers.type.transfer"))
                        .font(tk.t2xs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    } else {
        let (fg, bg, b) = tint(tk, if ty == "bitcoinSwap" { "sky" } else { "amber" });
        kind = kind.child(chip(
            tk,
            t(&format!("review:inbox.transfers.type.{ty}")),
            Some(glyph),
            fg,
            bg,
            b,
        ));
        if let Some(carries) = policy {
            let (fg, bg, b) = tint(tk, if carries { "emerald" } else { "red" });
            let (label, hint) = if carries {
                (
                    t("review:inbox.transfers.policy.carrying"),
                    t("review:inbox.transfers.policy.carryingHint"),
                )
            } else {
                (
                    t("review:inbox.transfers.policy.taxable"),
                    t("review:inbox.transfers.policy.taxableHint"),
                )
            };
            kind = kind.child(chip(tk, label, None, fg, bg, b).help(hint));
        }
    }
    let dot = match evidence {
        "likely" => kit::tw("amber-500"),
        "exact" => kit::tw("emerald-500"),
        _ => kit::tw("sky-500"),
    };
    kind = kind.child(
        row()
            .gap(tk.r(0.25))
            .center_y()
            .child(crate::ui::dot(tk.r(0.375), dot))
            .child(
                text(t(&format!(
                    "review:inbox.transfers.evidenceShort.{evidence}"
                )))
                .font(tk.t2xs(400.0))
                .color(tk.muted_fg),
            ),
    );
    kind = kind.child(
        text(model::suggestion_reason(c))
            .font(tk.t2xs(400.0))
            .color(tk.muted_fg)
            .wrap()
            .max_w(tk.r(14.0)),
    );
    if c["rule_match"].is_object() {
        let name = model::opt(&c["rule_match"], "rule_name")
            .unwrap_or_else(|| t("review:swap.rules.unnamed"));
        kind = kind.child(
            row()
                .px(tk.r(0.375))
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .child(
                    text(tr("review:swap.table.ruleBadge", &[("name", &name)]))
                        .font(tk.t2xs(500.0).lh(tk.r(1.0)))
                        .color(tk.fg),
                ),
        );
    }
    let conflict = model::num(c, "conflict_size") as usize;
    if conflict > 1 {
        kind = kind.child(
            text(tc("review:inbox.transfers.competing", conflict - 1, &[]))
                .font(tk.t2xs(400.0))
                .color(kit::amber_text(tk))
                .wrap()
                .min_w(0.0)
                .shrink(),
        );
    }
    // An exact match without competitors links in one click; anything less opens the receipt
    // picker on Transfers, where the alternatives are the choice.
    let featured = lead.is_some() && !hidden;
    let variant = if featured {
        Variant::Default
    } else {
        Variant::Outline
    };
    let size = if featured { Size::Sm } else { Size::Xs };
    let first = if review {
        let href = format!("/transfers?link={}", s(c, "out_id"));
        btn::button(
            tk,
            primary_key(c),
            variant,
            size,
            None,
            &t("review:inbox.transfers.review"),
            true,
        )
        .role("link")
        .label(tr(
            "review:inbox.transfers.reviewLabel",
            &[("route", &route)],
        ))
        .on_press(move |a: &mut App| a.navigate(&href))
    } else {
        let c1 = c.clone();
        btn::button(
            tk,
            primary_key(c),
            variant,
            size,
            Some(&I::CHECK),
            &t("review:inbox.transfers.pair"),
            true,
        )
        .label(tr("review:inbox.transfers.pairLabel", &[("route", &route)]))
        .on_press(move |a: &mut App| state::decide(a, &c1, true))
    };
    let anchor = format!("rv-more-{key}");
    let open = app.review.popup == Some(Popup::MoveMenu(key.clone()));
    let k2 = key.clone();
    let more = btn::icon_button(
        tk,
        anchor.clone(),
        Variant::Ghost,
        tk.r(1.75),
        &I::ELLIPSIS,
        tk.r(0.875),
        tr("review:inbox.transfers.moreLabel", &[("route", &route)]),
    )
    .menu_trigger(open, move |a: &mut App| {
        toggle(a, Popup::MoveMenu(k2.clone()))
    });
    if open {
        move_menu(tk, layer, &anchor, c, &route);
    }
    if let Some(total) = lead.filter(|_| !hidden) {
        if !show_received {
            kind = kind.child(text(fee_label()).font(tk.txs(500.)).color(tk.muted_fg));
        }
        let leg = |side: &str, asset: &str, wallet_kind: &str| {
            let name = s(c, &format!("{side}_wallet_label"));
            let rail = crate::custody::model::rail_for_leg(Some(asset), Some(wallet_kind));
            let qty = leg_quantity(side, asset);
            row()
                .center_y()
                .min_w(0.)
                .gap(tk.r(0.7))
                .child(crate::custody::kit::rail_icon(app, cx, tk, rail))
                .child(
                    col()
                        .min_w(0.)
                        .shrink()
                        .gap(tk.r(0.2))
                        .child(crate::custody::kit::wallet_name(
                            tk,
                            &name,
                            tk.tsm(500.),
                            tk.muted_fg,
                            false,
                        ))
                        .child(
                            text(qty)
                                .font(tk.tlg(600.).features("'tnum' 1"))
                                .color(tk.fg)
                                .wrap(),
                        ),
                )
        };
        let from = leg("out", &oa, &out_kind);
        let to = leg("in", &ia, &in_kind);
        let flow = if crate::shell::content_width(app, cx, tk) > tk.r(41.) {
            row()
                .w_full()
                .center_y()
                .gap(tk.r(1.25))
                .child(from.w(0.).grow(1.))
                .child(ic(&I::ARROW_RIGHT, tk.r(1.3), tk.muted_fg))
                .child(to.w(0.).grow(1.))
        } else {
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(from)
                .child(ic(&I::ARROW_DOWN, tk.r(1.), tk.muted_fg))
                .child(to)
        };
        let mut actions = row().center_y().flex_wrap().gap(tk.r(0.45)).child(first);
        if total > 1 && app.review.rv.tr.selected.is_empty() {
            let id = key.clone();
            actions = actions.child(
                btn::button(
                    tk,
                    "rv-later",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &t("review:checks.later"),
                    true,
                )
                .on_press(move |a: &mut App| a.review.rv.tr.postpone(&id)),
            );
        }
        let title = t(if ty == "transfer" {
            "review:checks.transfer"
        } else {
            "review:checks.swap"
        });
        return col()
            .key(format!("rv-question-{key}"))
            .w_full()
            .role("listitem")
            .padding(tk.card_pad())
            .gap(tk.r(1.))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .flex_wrap()
                    .gap(tk.r(0.5))
                    .child(
                        text(title)
                            .font(tk.tlg(600.))
                            .color(tk.fg)
                            .wrap()
                            .role("heading")
                            .level(3),
                    )
                    .child(date),
            )
            .child(flow)
            .child(kind)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .flex_wrap()
                    .gap(tk.r(0.5))
                    .child(actions)
                    .child(more),
            );
    }
    // One width for every row, whichever button it shows, so the amount and kind columns line
    // up down the list.
    let buttons = row()
        .w(buttons_w(tk))
        .gap(tk.r(0.125))
        .center_y()
        .justify_end()
        .child(first)
        .child(more);
    if wide {
        row()
            .key(format!("rv-move-{key}"))
            .w_full()
            .px(tk.r(0.75))
            .py(tk.r(tb::PY))
            .hover(tk.muted.alpha(0.35))
            .gap(tk.r(1.0))
            .center_y()
            .role("listitem")
            .child(date)
            .child(route_el)
            .child(amount)
            // 14 rem: "Same amount less a fee, 5 h apart" fits on one line.
            .child(kind.w(tk.r(14.0)))
            .child(buttons)
    } else {
        col()
            .key(format!("rv-move-{key}"))
            .w_full()
            .px(tk.r(0.75))
            .py(tk.r(tb::PY))
            .hover(tk.muted.alpha(0.35))
            .gap(tk.r(0.25))
            .role("listitem")
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .center_y()
                    .child(route_el)
                    .child(amount),
            )
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .center_y()
                    .child(date)
                    .child(kind.grow(1.0))
                    .child(buttons),
            )
    }
}
