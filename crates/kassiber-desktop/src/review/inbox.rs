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
use crate::reports::report::model::CoreReadiness;
use crate::theme::Tk;
use crate::ui::button::{self as btn, Size, Variant};
use crate::ui::popup::TriggerExt;
use crate::ui::{ic, sensitive, surface};

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let rv = &app.review.rv;
    let updating = Review::refreshing(app);
    // Merging the loaded pages copies every observation. Share one snapshot
    // across the header, report status and cause cards for this frame.
    let snap = rv.q.attention();
    let failed_run = snap.as_ref().and_then(model::Snap::last_error).is_some();
    let attention = snap.as_ref().map_or(0, model::Snap::attention_count);
    let clear = rv.readiness == CoreReadiness::Ready
        && !updating
        && !failed_run
        && app.badges.as_ref().is_some_and(|b| {
            b.quarantine_attention.or(b.quarantine).unwrap_or(0.0) == 0.0
                && !b.journals_needs_processing
        })
        && rv.tr.live.as_ref().is_some_and(Vec::is_empty);
    let report = if clear {
        cards::ReportStatus::default()
    } else {
        cards::report_status(app, tk, snap.as_ref())
    };
    let mut selection = None;
    let moves = transfers(app, cx, tk, layer, &mut selection);
    // Keep existing work and recovery actions accessible during a recheck.
    // On first load the transfer placeholder is still just a loading state.
    let checking = rv.readiness == CoreReadiness::Checking && !updating;
    let centered = checking
        && report.header.is_none()
        && rv.q.error.is_none()
        && snap.as_ref().is_none_or(|s| s.count() == 0)
        && (moves.is_none() || (rv.tr.live.is_none() && rv.tr.loading));
    let header = report.header.or_else(|| {
        (checking && !centered).then(|| {
            crate::reports::ledger::common::inline_status(tk, t("reports:readiness.checking.title"))
                .key("rv-checking-inline")
        })
    });
    let mut page = col()
        .key("review")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.card_gap())
        .fill(tk.background)
        .child(checks(app, tk, layer, clear, attention, header, selection))
        .children(report.details);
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
    let free_height = || crate::ui::feedback::free_height(app, tk, tk.r(2.) + tk.card_gap());
    if centered {
        page = page.child(
            col()
                .key("review-checking")
                .w_full()
                .min_h(free_height())
                .center()
                .gap(tk.r(1.))
                .role("status")
                .live_region(rune::LiveRegion::Polite)
                .child(kit::spinner(tk, tk.r(2.)).key("rv-checking-spinner"))
                .child(
                    text(t("reports:readiness.checking.title"))
                        .font(tk.tbase(600.))
                        .color(tk.fg)
                        .wrap()
                        .align(rune::Align::Center),
                ),
        );
    } else if clear {
        page = page.children(moves).child(crate::ui::feedback::all_clear(
            tk,
            "review-clear",
            t("review:inbox.clear.title"),
            t("review:inbox.clear.body"),
            None,
            free_height(),
        ));
    } else {
        let compact = moves.is_some() && !rv.tr.expanded;
        let sections = col()
            .key("rv-sections")
            .w_full()
            .max_w(tk.r(if compact { 54. } else { 76. }))
            .gap(tk.section_gap())
            .children(moves)
            .child(cards::section(app, tk, layer, snap.as_ref()).key("rv-causes"));
        page = page.child(col().w_full().items_center().child(sections));
    }
    dialogs::mount(app, tk, layer);
    if crate::wallets::add::showing(app) {
        crate::overview::add_connection::dialog(app, cx, tk, layer);
    }
    page
}

/// Editing replaces the page toolbar so the same action never appears twice.
struct Selection {
    left: El,
    preview: Option<El>,
    chosen: usize,
}

fn checks(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    clear: bool,
    attention: usize,
    report: Option<El>,
    selection: Option<Selection>,
) -> El {
    let ai = !clear
        && app.prefs.ai_features
        && !app.prefs.hide_sensitive()
        && (attention > 0
            || app
                .review
                .rv
                .tr
                .live
                .as_ref()
                .is_some_and(|cs| !cs.is_empty()));
    let open = matches!(app.review.popup, Some(Popup::Checks));
    let trigger = btn::icon_button(
        tk,
        "rv-checks",
        Variant::Ghost,
        tk.r(2.),
        &I::ELLIPSIS,
        tk.r(1.15),
        t("review:checks.run"),
    )
    .menu_trigger(open, |a: &mut App| toggle(a, Popup::Checks));
    if open {
        let mut menu =
            crate::ui::popup::Popup::menu("rv-checks", |a: &mut App| a.review.popup = None);
        if let Some(edit) = &selection {
            if ai && !app.assistant.streaming {
                let name = t("review:checks.ai");
                menu.item(
                    menu_item(
                        tk,
                        "rv-fix-assistant".into(),
                        &I::SPARKLES,
                        name.clone(),
                        name.clone(),
                    )
                    .on_press(move |a: &mut App| {
                        a.review.popup = None;
                        crate::assistant::fix_quarantine(a, attention);
                    }),
                    "rv-fix-assistant",
                    name,
                    true,
                    false,
                );
            }
            if edit.chosen > 0 && app.review.rv.tr.saving == 0 && app.review.rv.bulk.is_none() {
                let name = tc("review:inbox.transfers.dismissSelected", edit.chosen, &[]);
                menu.item(
                    menu_item(
                        tk,
                        "rv-dismiss-selected".into(),
                        &I::MINUS,
                        name.clone(),
                        name.clone(),
                    )
                    .on_press(|a: &mut App| {
                        a.review.popup = None;
                        state::dismiss_selected(a);
                    }),
                    "rv-dismiss-selected",
                    name,
                    true,
                    false,
                );
            }
            if (ai && !app.assistant.streaming) || edit.chosen > 0 {
                menu.add(el().h(1.).w_full().my(tk.r(0.25)).fill(tk.border));
            }
        }
        for (key, glyph, label, href) in [
            (
                "rv-link-manually",
                &I::LINK_2,
                "review:inbox.transfers.linkManually",
                "/transfers?link=new",
            ),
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
    let bar = row()
        .key("rv-toolbar")
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .gap(tk.r(0.5));
    let mut actions = row().center_y().gap(tk.r(0.45)).flex_wrap();
    if let Some(edit) = selection {
        return bar.child(edit.left).child(decision_status(app, tk)).child(
            actions
                .children(report)
                .child(trigger)
                .children(edit.preview)
                .child(
                    btn::icon_button(
                        tk,
                        "rv-close-list",
                        Variant::Ghost,
                        tk.r(2.),
                        &I::X,
                        tk.r(1.1),
                        t("review:inbox.transfers.showFewer"),
                    )
                    .on_press(toggle_list),
                ),
        );
    }
    if ai {
        let idle = !app.assistant.streaming;
        let mut b = btn::button(
            tk,
            "rv-fix-assistant",
            Variant::Ghost,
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
    bar.children(report)
        .child(decision_status(app, tk))
        .child(actions.child(trigger))
}

fn decision_status(app: &App, tk: &Tk) -> El {
    let trs = &app.review.rv.tr;
    let hidden = app.prefs.hide_sensitive();
    let mut status = row()
        .key("rv-transfers-status")
        .min_w(0.)
        .shrink()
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
            .child(ic(&I::CIRCLE_CHECK, tk.r(1.0), tk.good.text))
            .child(
                sensitive(u.label.clone(), tk.tsm(500.0), tk.fg, hidden)
                    .wrap()
                    .min_w(0.)
                    .shrink(),
            )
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
    status
}

fn info_toggle(a: &mut App, key: &str) {
    toggle(a, Popup::Info(key.to_owned()));
}

/// `ReviewTransfers`.
fn toggle_list(a: &mut App) {
    let tr = &mut a.review.rv.tr;
    tr.expanded = !tr.expanded;
    tr.page = 0;
    // A folded preview must never reuse a hidden selection.
    if !tr.expanded {
        tr.selected.clear();
    }
}

fn transfers(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    selection: &mut Option<Selection>,
) -> Option<El> {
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
    if cands.is_empty() && trs.error.is_none() {
        return None;
    }
    let hidden = app.prefs.hide_sensitive();
    let exact = state::exact_selection(trs, &cands);
    let eligible = cands.iter().filter(|c| model::exact_candidate(c)).count();
    let exceptions = cands.len() - eligible;
    let grouped = eligible > 1 && !trs.expanded;
    // Show one matching reason above a uniform list. Mixed terms, fees and
    // exceptions keep their own per-row evidence.
    let uniform = trs.expanded
        && !hidden
        && eligible > 1
        && exceptions == 0
        && matches!(
            cands[0]["method"].as_str(),
            Some("provider_swap_id" | "payment_hash" | "txid")
        )
        && cands.iter().all(|c| {
            c["method"] == cands[0]["method"]
                && !c["rule_match"].is_object()
                && c["out_asset"].as_str().is_some_and(|s| !s.is_empty())
                && c["out_asset"] == c["in_asset"]
                && super::batch::quantity(&c["out_amount_msat"]).is_some()
                && c["out_amount_msat"] == c["in_amount_msat"]
                && (c["swap_fee_msat"].is_null()
                    || super::batch::quantity(&c["swap_fee_msat"]) == Some(0))
        });

    let page_size = 20;
    let pages = cands.len().div_ceil(page_size);
    let page = trs.page.min(pages.saturating_sub(1));
    let refreshing = Review::refreshing(app);
    let bulk_busy = app.review.rv.bulk.as_ref().is_some_and(|b| b.busy);
    let ik = "rv-transfers-about";
    let mut info = || {
        let mut notes = Vec::new();
        if uniform {
            notes.push(super::batch::method_label(&s(&cands[0], "method")));
        }
        notes.extend([
            t("review:inbox.transfers.why"),
            t("review:inbox.transfers.policyNote"),
        ]);
        kit::info_note(
            tk,
            ik,
            t("review:inbox.transfers.aboutLabel"),
            &notes,
            app.review.popup == Some(Popup::Info(ik.into())),
            layer,
            info_toggle,
        )
    };
    let chosen = cands
        .iter()
        .filter(|c| trs.selected.contains(&model::candidate_key(c)))
        .count();
    let mut sec = col()
        .key("rv-transfers")
        .w_full()
        .gap(tk.r(0.6))
        .role("region")
        .label(title.clone());
    if grouped {
        let width = crate::shell::content_width(app, cx, tk).min(tk.r(54.));
        sec = sec.child(super::batch::summary(
            tk,
            &exact,
            width,
            hidden,
            exceptions > 0,
            !refreshing && trs.saving == 0 && !bulk_busy,
            info(),
        ));
        if eligible > exact.len() {
            sec = sec.child(
                text(t("review:checks.limit"))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
    } else if trs.expanded && !cands.is_empty() {
        let has_selection = !trs.selected.is_empty();
        let select = tc(
            "review:checks.select",
            eligible.min(model::MAX_EXACT_PAIRS),
            &[],
        );
        let mut left = row().pl(tk.r(0.5)).center_y().flex_wrap().gap(tk.r(0.625));
        if has_selection || eligible > 0 {
            let label = if has_selection {
                t("review:checks.clear")
            } else {
                select.clone()
            };
            let key = if has_selection {
                "rv-clear-selection"
            } else {
                "rv-select-exact"
            };
            let partial = has_selection && chosen != cands.len();
            let mut tick = kit::checkbox(tk, key, has_selection && !partial, true, label.clone());
            if has_selection {
                tick = tick.help(label);
            }
            if partial {
                tick = tick
                    .checked_mixed()
                    .fill(tk.primary)
                    .border(1., tk.primary)
                    .child(ic(&I::MINUS, tk.r(0.875), tk.primary_fg));
            }
            left = left.child(if has_selection {
                tick.on_press(|a: &mut App| a.review.rv.tr.selected.clear())
            } else {
                tick.on_press(state::select_exact)
            });
        }
        let caption = if has_selection {
            tc("review:checks.selected", chosen, &[])
        } else if eligible > 0 {
            select
        } else {
            title
        };
        left = left
            .child(
                text(caption)
                    .font(tk.tsm(600.))
                    .color(tk.fg)
                    .role("heading")
                    .level(1)
                    .wrap(),
            )
            .child(info());
        if pages > 1 {
            let start = page * page_size;
            let mut pager = row().ml(tk.r(0.6)).gap(tk.r(0.15)).center_y().child(
                text(format!(
                    "{}–{} / {}",
                    start + 1,
                    (start + page_size).min(cands.len()),
                    cands.len()
                ))
                .font(tk.txs(500.))
                .mr(tk.r(0.25))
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
                let b = btn::icon_button(
                    tk,
                    key,
                    Variant::Ghost,
                    tk.r(1.75),
                    glyph,
                    tk.r(1.),
                    t(label),
                );
                pager = pager.child(if let Some(n) = next {
                    b.on_press(move |a: &mut App| a.review.rv.tr.page = n)
                } else {
                    b.disabled(true).focusable(false).opacity(0.4)
                });
            }
            left = left.child(pager);
        }
        let preview = (!exact.is_empty()).then(|| {
            let enabled = !refreshing && trs.saving == 0 && !bulk_busy;
            let b = btn::button_trailing(
                tk,
                "rv-pair-exact",
                Variant::Default,
                Size::Sm,
                None,
                &t("review:checks.previewSelection"),
                &I::ARROW_RIGHT,
                enabled,
            )
            .label(tc("review:inbox.transfers.pairExact", exact.len(), &[]));
            if enabled {
                b.on_press(state::prepare_bulk)
            } else {
                b
            }
        });
        *selection = Some(Selection {
            left,
            preview,
            chosen,
        });
    }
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
    if !cands.is_empty() && (!grouped || exceptions > 0) {
        let width = cx.layout_size("rv-moves").map(|[w, _]| w).unwrap_or(1100.0);
        let wide = width >= tk.r(55.0);
        let shown = if trs.expanded { page_size } else { 1 };
        let mut ul = if trs.expanded {
            col().border_sides([1., 0., 0., 0.], tk.border)
        } else {
            surface(tk).clip_rounded(tk.r(0.75))
        }
        .key("rv-moves")
        .w_full()
        .role("list");
        let visible = cands
            .iter()
            .filter(|c| !grouped || !model::exact_candidate(c));
        for (i, c) in visible
            .skip(if trs.expanded { page * page_size } else { 0 })
            .take(shown)
            .enumerate()
        {
            let lead = (!trs.expanded && !hidden)
                .then_some((if grouped { exceptions } else { cands.len() }, grouped));
            let mut r = candidate_row(
                app,
                cx,
                tk,
                c,
                RowLayout {
                    wide,
                    lead,
                    inline: uniform && width >= tk.r(45.),
                },
                layer,
            );
            if i > 0 {
                r = r.border_sides([1.0, 0.0, 0.0, 0.0], tk.border);
            }
            ul = ul.child(r);
        }
        sec = sec.child(ul);
    }
    if !cands.is_empty() && (trs.expanded || (!grouped && cands.len() > 1)) {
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
            .on_press(toggle_list),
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

struct RowLayout {
    wide: bool,
    lead: Option<(usize, bool)>,
    inline: bool,
}

/// `CandidateRow`: tick and date, route, amount, what linking records and why it is suggested,
/// then Link (or Review… for anything less than an exact, uncontested match) and the menu.
fn candidate_row(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    c: &Value,
    layout: RowLayout,
    layer: &mut Vec<El>,
) -> El {
    let RowLayout { wide, lead, inline } = layout;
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
        if lead.is_some() {
            super::display_date(&s(c, "out_occurred_at"))
        } else {
            crate::format::short_date(c["out_occurred_at"].as_str())
        },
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
                if hidden {
                    ""
                } else {
                    c["out_wallet_label"].as_str().unwrap_or_default()
                },
                if hidden {
                    ""
                } else {
                    c["in_wallet_label"].as_str().unwrap_or_default()
                },
                crate::custody::model::rail_for_leg(Some(&oa), Some(&out_kind)),
                crate::custody::model::rail_for_leg(Some(&ia), Some(&in_kind)),
                false,
                route_w,
            ));
    use crate::ui::table as tb;
    let leg_quantity = |side: &str, asset: &str| {
        let amount = &c[format!("{side}_amount_msat")];
        super::batch::quantity(amount)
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
    amount = if inline {
        amount
    } else if show_received {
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
    if ty == "transfer" && lead.is_none() {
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
    } else if ty != "transfer" {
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
    let conflict = model::num(c, "conflict_size") as usize;
    if conflict <= 1 || evidence != "exact" {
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
    }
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
    let featured = matches!(lead, Some((_, false)));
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
    if let Some((total, _)) = lead {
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
    let show_action = app.review.rv.tr.selected.is_empty()
        && !(app.review.rv.tr.expanded && model::exact_candidate(c));
    let buttons = row()
        .w(if show_action {
            buttons_w(tk)
        } else {
            tk.r(1.75)
        })
        .gap(tk.r(0.125))
        .center_y()
        .justify_end()
        .children(show_action.then_some(first))
        .child(more);
    let inset = tk.r(if app.review.rv.tr.expanded { 0.5 } else { 0.75 });
    if inline {
        let wallet = |name: &str, asset: &str, kind: &str| {
            let rail = crate::custody::model::rail_for_leg(Some(asset), Some(kind));
            row()
                .w(0.)
                .grow(1.)
                .min_w(0.)
                .center_y()
                .gap(tk.r(0.5))
                .child(crate::custody::kit::rail_icon(app, cx, tk, rail))
                .child(crate::custody::kit::wallet_name(
                    tk,
                    name,
                    tk.tsm(400.),
                    tk.fg,
                    false,
                ))
        };
        return row()
            .key(format!("rv-move-{key}"))
            .w_full()
            .px(inset)
            .py(tk.r(0.5))
            .hover(tk.muted.alpha(0.35))
            .gap(tk.r(1.))
            .center_y()
            .role("listitem")
            .child(date)
            .child(wallet(&s(c, "out_wallet_label"), &oa, &out_kind))
            .child(ic(&I::ARROW_RIGHT, tk.r(1.), tk.muted_fg))
            .child(wallet(&s(c, "in_wallet_label"), &ia, &in_kind))
            .child(amount)
            .child(buttons);
    }
    if wide {
        row()
            .key(format!("rv-move-{key}"))
            .w_full()
            .px(inset)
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
            .px(inset)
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

#[test]
fn private_batch_keeps_wallet_names_and_amounts_out_of_accessible_labels() {
    use rune::{AppSpec, Env};
    use serde_json::json;

    fn init<const EXPANDED: bool>() -> App {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.privacy = crate::app::Privacy::HideAmounts;
        app.review.rv.tr.live = Some(
            (0..2)
                .map(|i| {
                    json!({
                        "confidence":"exact","conflict_size":1,"default_policy":"carrying-value",
                        "method":"provider_swap_id","default_kind":"chain-swap",
                        "out_id":format!("s{i}"),"in_id":format!("r{i}"),
                        "out_wallet_label":"private-source","in_wallet_label":"private-destination",
                        "out_wallet_id":"source","in_wallet_id":"destination",
                        "out_asset":"BTC","in_asset":"BTC",
                        "out_amount_msat":12345000000_i64,"in_amount_msat":12345000000_i64
                    })
                })
                .collect(),
        );
        if EXPANDED {
            state::select_exact(&mut app);
        }
        app
    }
    for setup in [init::<false> as fn() -> App, init::<true>] {
        let size = (980., 600.);
        let mut rt = rune::App::new(AppSpec::new("private transfers", size, setup, |a, cx| {
            transfers(a, cx, &a.tk(), &mut vec![], &mut None).unwrap()
        }))
        .headless_runtime(size, Env::new(true, 1.));
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        for secret in [
            "private-source",
            "private-destination",
            "12345 BTC",
            "2469 BTC",
        ] {
            assert!(!tree.contains(secret), "{secret} in accessibility tree");
        }
    }
}

#[test]
fn folding_clears_the_explicit_selection_and_resets_pagination() {
    let mut app = crate::app::tests::quiet_app();
    app.review.rv.tr.expanded = true;
    app.review.rv.tr.page = 3;
    app.review.rv.tr.selected.insert("payment".to_owned());
    toggle_list(&mut app);
    let list = &app.review.rv.tr;
    assert!(!list.expanded && list.selected.is_empty());
    assert_eq!(list.page, 0);
}

#[test]
fn checking_uses_the_clear_state_space_until_there_is_work_or_an_error() {
    use serde_json::json;
    let size = (1120., 800.);
    let spec = rune::AppSpec::new("review", size, crate::app::tests::quiet_app, |app, cx| {
        let mut layer = vec![];
        let body = view(app, cx, &app.tk(), &mut layer);
        rune_kit::root(body, layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.shell.window_h = size.1;
    rt.state.badges = Some(Default::default());
    rt.state.review.rv.tr.loading = true;
    let render = |rt: &mut rune::Runtime<App>| {
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
    };
    render(&mut rt);
    let area = rt.presented("review-checking").unwrap().0;
    let (x, y) = rt.find("rv-checking-spinner").unwrap();
    assert!((x - size.0 / 2.).abs() < 1.);
    assert!((y - size.1 / 2.).abs() < 48.);
    assert!(rt.find("rv-sections").is_none());
    assert!(rt.find("rv-report").is_none());
    assert!(rt.find("rv-checks").is_some());

    rt.update(|app, _| {
        let rv = &mut app.review.rv;
        rv.tr.loading = false;
        rv.tr.live = Some(vec![]);
        rv.q.pages = vec![json!({"summary":{"count":0}})];
    });
    render(&mut rt);
    assert_eq!(rt.presented("review-checking").unwrap().0, area);
    rt.update(|app, _| app.review.rv.readiness = CoreReadiness::Ready);
    render(&mut rt);
    assert_eq!(rt.presented("review-clear").unwrap().0, area);
    assert!(rt.find("review-checking").is_none());

    rt.update(|app, _| {
        app.review.rv.readiness = CoreReadiness::Checking;
        app.review.rv.q.pages = vec![json!({"summary":{"count":1,"attention_count":1}})];
    });
    render(&mut rt);
    assert!(rt.find("rv-quarantine").is_some());
    assert!(rt.find("rv-checking-inline").is_some());
    assert!(rt.find("review-checking").is_none());
    rt.update(|app, _| app.review.rv.readiness = CoreReadiness::Unavailable);
    render(&mut rt);
    assert!(rt.find("rv-report").is_some());
    assert!(rt.find("rv-checking-inline").is_none());
}

#[test]
fn selection_and_saved_results_use_one_toolbar_in_both_languages() {
    use crate::i18n::{self, Lang};
    use crate::reports::report::model::{CoreBlocker, CoreReadiness};
    use rune::{AppSpec, Env};
    use serde_json::json;
    for lang in [Lang::En, Lang::De] {
        let size = (814., 740.);
        let spec = AppSpec::new("review", size, crate::app::tests::quiet_app, |app, cx| {
            i18n::set_lang(app.prefs.lang);
            let mut layer = vec![];
            let body = view(app, cx, &app.tk(), &mut layer);
            rune_kit::root(body, layer)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, Env::new(true, 1.));
        rt.update(|app, _| {
            app.prefs.lang = lang;
            app.prefs.ai_features = true;
            app.review.rv.readiness = CoreReadiness::Blocked(vec![CoreBlocker {
                id: "journal_quarantine".into(),
                title: String::new(),
                detail: String::new(),
                transaction_id: None,
                group_count: 1,
                blocking: true,
            }]);
            app.review.rv.q.pages =
                vec![json!({"summary":{"count":0,"freshness":{"needs_processing":true}}})];
            app.review.rv.tr.live=Some((0..120).map(|i|json!({
                "confidence":"exact","conflict_size":1,"default_policy":"carrying-value",
                "method":"provider_swap_id","default_kind":"chain-swap",
                "out_id":format!("s{i}"),"in_id":format!("r{i}"),
                "out_wallet_label":"Exchange","in_wallet_label":"Cold storage",
                "out_asset":"BTC","in_asset":"BTC","out_amount_msat":1000,"in_amount_msat":1000
            })).collect());
            state::select_exact(app);
            state::toggle_selected(app, "s0->r0");
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let [_, top, _, height] = rt.presented("rv-toolbar").unwrap().0;
        assert!(height <= 34.);
        assert!(rt.presented("rv-moves").unwrap().0[1] - top < 48.);
        for key in [
            "rv-clear-selection",
            "rv-next-page",
            "rv-pair-exact",
            "rv-checks",
            "rv-report-toggle",
        ] {
            let (_, y) = rt.find(key).unwrap();
            assert!((top..=top + height).contains(&y), "{key}");
        }
        assert!(rt.find("rv-dismiss-selected").is_none());
        rt.update(|app,_|{
            let rv=&mut app.review.rv;
            rv.tr=state::Transfers::default();
            rv.tr.live=Some(vec![]);
            rv.tr.undo=Some(state::Undo{decisions:vec![],label:"Linked 120 transfers.".into(),deadline:20.});
            rv.q.pages=vec![json!({"summary":{
                "count":240,"attention_count":120,"waiting_count":120,"group_count":1,
                "groups":[{"key":"history","reason":"insufficient_lots","root_count":120,"downstream_count":120}]
            }})];
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(rt.presented("rv-cause-history").unwrap().0[1] - top < 48.);
        assert!(rt.find("rv-quarantine-summary").is_none());
        assert!(rt.find("rv-show-waiting").is_some());
        assert!(rt.find("rv-undo").is_some());
    }
}
