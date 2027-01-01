//! Hover cards (TreasuryTooltip.tsx), the basis-incomplete region label
//! (BasisIncompleteRegion.tsx) and the basis-gap popover (BasisGapPopover.tsx).

use rune::{Color, El, Shadow, col, row, text};
use rune_kit::{Placement, popover};

use super::data::{AFlow, BasisCoverage, Pt};
use super::plot::Ctx;
use super::tip_place::{place, rows_that_fit};
use super::{ChartPopup, Lens, View, change_tone, flow_color, percent};
use crate::app::App;
use crate::format::{self, Day};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::model::{Snapshot, TxStatus};
use crate::theme::Tk;
use crate::ui::oneline::{Cut, line};
use crate::ui::{dot, ic, sensitive};

fn card(tk: &Tk, min_w: f32, max_w: f32, pad: f32) -> El {
    col()
        .min_w(min_w)
        .max_w(max_w)
        .padding(pad)
        .gap(tk.r(0.375))
        .radius(tk.r(0.375))
        .fill(tk.popover)
        .border(1.0, tk.border)
        .box_shadow(Shadow {
            y: 20.0,
            blur: 25.0,
            spread: -5.0,
            color: Color::BLACK.alpha(if tk.dark { 0.45 } else { 0.12 }),
            ..Shadow::default()
        })
        .box_shadow(Shadow {
            y: 8.0,
            blur: 10.0,
            spread: -6.0,
            color: Color::BLACK.alpha(if tk.dark { 0.35 } else { 0.1 }),
            ..Shadow::default()
        })
}

/// [`kv`] for what is good to know but not the card's point: smaller, and grey throughout.
fn kv_quiet(tk: &Tk, label: &str, value: String, hidden: bool) -> El {
    let st = tk.t2xs(400.0).features("'tnum' 1");
    row()
        .w_full()
        .gap(tk.r(0.75))
        .justify_between()
        .child(
            text(label.to_owned())
                .font(st)
                .color(tk.muted_fg)
                .single_line(),
        )
        .child(sensitive(value, st, tk.muted_fg, hidden))
}

/// A label and its value on one row. The label and an amount stay whole.
fn kv(tk: &Tk, label: &str, value: String, hidden: bool, tone: Option<Color>) -> El {
    kv_row(
        tk,
        label,
        sensitive(
            value,
            tk.txs(500.0).features("'tnum' 1"),
            tone.unwrap_or(tk.fg),
            hidden,
        ),
    )
}

/// [`kv`] for a wallet or counterparty name: the name takes what the label leaves and is cut
/// in the middle, since names often differ only at the end. The card is itself the hover and
/// takes no pointer, so a cut name has no hover of its own.
fn kv_name(tk: &Tk, label: &str, name: &str) -> El {
    kv_row(
        tk,
        label,
        line(name, Cut::Middle)
            .font(tk.txs(500.0))
            .color(tk.fg)
            .shrink(),
    )
}

fn kv_row(tk: &Tk, label: &str, value: El) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.75))
        .justify_between()
        .child(
            text(label.to_owned())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .single_line(),
        )
        .child(value)
}

fn chip(tk: &Tk, label: String) -> El {
    chip_box(tk).child(text(label).font(tk.t2xs(500.0)).color(tk.muted_fg))
}

fn chip_box(tk: &Tk) -> El {
    row()
        .px(tk.r(0.375))
        .py(1.0)
        .radius(tk.r(0.25))
        .fill(tk.muted)
}

/// What the view measured for the hover card: its last laid-out size and event-list height,
/// the plot's window origin, and the window's size.
#[derive(Clone, Copy, Debug, Default)]
pub struct TipEnv {
    pub card: Option<[f32; 2]>,
    pub list_h: Option<f32>,
    pub origin: Option<[f32; 2]>,
    pub window: [f32; 2],
}

/// How the hover card is placed beside the pointer: built by the view, kept by the plot's
/// pointer handler so the card follows the pointer (and flips at the window's edges) between
/// view runs.
#[derive(Clone)]
pub struct TipPlan {
    size: [f32; 2],
    window: [f32; 2],
    delta: rune::Live<[f32; 2]>,
}

impl TipPlan {
    /// The pointer moved to `win` in the window: the card follows.
    pub fn follow(&self, win: [f32; 2]) {
        let at = place(win, self.size, self.window);
        self.delta.set([at[0] - win[0], at[1] - win[1]]);
    }
}

/// The hover card: `anchor` goes in the plot and follows the pointer by its live offset;
/// `card` goes in the window layer, so no card or widget clips it, beside that anchor.
pub struct Tip {
    pub anchor: El,
    pub card: El,
    pub plan: TipPlan,
}

/// The tooltip for the hovered dot or column, positioned beside the live pointer.
pub fn tooltip(c: &Ctx, env: &TipEnv) -> Option<Tip> {
    let v = c.view as usize;
    let geo = c.geo;
    let ui = &c.app.chart;
    // Cover changes can render before the next poll clears the old pointer.
    if ui.gesture[v].is_some_and(|g| g.moved)
        || ui.popup.is_some()
        || (ui.expanded && c.view == View::Compact)
        || crate::overview::chart_covered(c.app)
    {
        return None;
    }
    let dot = c.app.chart.hover_dot[v].and_then(|i| geo.markers.get(i));
    let col = c.app.chart.hover[v].and_then(|i| geo.plot.get(i));
    // Recharts' shared tooltip also collects the Scatter entry whose `date` is the hovered
    // category, and TreasuryTooltip prefers an event payload over the base point.
    let col_marker = col
        .filter(|p| !p.is_event())
        .and_then(|p| geo.markers.iter().find(|m| m.date == p.date));
    let event = dot.is_some() || col.is_some_and(|p| p.is_event()) || col_marker.is_some();
    let rows = |p: &Pt| event_rows(c, p, env);
    let content = match (dot, col, col_marker) {
        (Some(m), _, _) => event_card(c, m, rows(m)),
        (None, Some(p), _) if p.is_event() => event_card(c, p, rows(p)),
        (None, Some(_), Some(m)) => event_card(c, m, rows(m)),
        (None, Some(p), None) => base_card(c, p),
        _ => return None,
    };
    // Sizes at rest (the day card measures 262 x 124 pt) until the card has been laid out.
    let size = env
        .card
        .filter(|s| s[0] > 0.0 && s[1] > 0.0)
        .unwrap_or(if event {
            [300.0, 250.0]
        } else {
            [262.0, 124.0]
        });
    let window = if env.window[0] > 0.0 && env.window[1] > 0.0 {
        env.window
    } else {
        [1440.0, 900.0]
    };
    let plan = TipPlan {
        size,
        window,
        delta: ui.tip_delta[v].clone(),
    };
    let local = ui.tip_pos.get();
    let origin = env.origin.unwrap_or([0.0, 0.0]);
    plan.follow([origin[0] + local[0], origin[1] + local[1]]);
    let at = format!("chart-tip-at-{v}");
    // A point that rides the pointer inside the plot (and the plot through any scroll).
    let anchor = rune::el()
        .key(at.clone())
        .absolute(0.0, 0.0)
        .size(1.0, 1.0)
        .live_offset(&ui.tip_pos)
        .inert()
        .instant_changes();
    // Recharts shows and swaps the card at once. A fade-in (or a cross-fade between the day
    // and event cards) leaves it translucent for 0.2 s, and what is under it shows through.
    let card = rune::el()
        .key(format!("chart-tip-{v}"))
        .size(0.0, 0.0)
        // On the pointer: the gap of -1 puts the wrapper's top at the anchor's, and a 0 x 0
        // wrapper never flips. The card hangs at the planned offset from it.
        .anchored(at, rune::Side::Bottom, rune::Align::Start, -1.0)
        .inert()
        .transition(rune::Transition::none())
        .motion_intent(rune::MotionIntent::CUT)
        .instant_changes()
        .child(
            content
                .key(format!("chart-tip-card-{v}"))
                .absolute(0.0, 0.0)
                .live_offset(&plan.delta),
        );
    Some(Tip { anchor, card, plan })
}

/// How many of a merged dot's events the card lists: 8, fewer when the window is too short
/// for the card (its height without the list measured from the last layout).
fn event_rows(c: &Ctx, p: &Pt, env: &TipEnv) -> usize {
    let members = p.ev.as_ref().map_or(0, |e| e.members.len());
    let (Some([_, card_h]), Some(list_h)) = (env.card, env.list_h) else {
        return MAX_ROWS;
    };
    if env.window[1] <= 0.0 {
        return MAX_ROWS;
    }
    let tk = c.tk;
    // The list: 8 pt padding and a 1 pt border each side, its title, then 3 pt gaps between
    // rows of one text-2xs line.
    let line = tk.r(1.0);
    let title = tk.r(0.875);
    let list = |n: usize, more: bool| {
        let lines = n + more as usize;
        18.0 + title + lines as f32 * (line + 3.0)
    };
    rows_that_fit(MAX_ROWS, members, card_h - list_h, env.window[1], list)
}

/// The most events a merged dot's card lists.
pub(super) const MAX_ROWS: usize = 8;

/// A transaction's state when it needs a look; a confirmed one needs no word.
fn status_text(status: Option<TxStatus>) -> Option<String> {
    let key = match status? {
        TxStatus::Confirmed => return None,
        TxStatus::Pending => "overview:txStatus.pending",
        TxStatus::Review => "overview:txStatus.review",
        TxStatus::Failed => "overview:txStatus.failed",
    };
    Some(t(key))
}

fn type_label(label: &str) -> String {
    crate::overview::transaction_type_label(label)
}

fn basis_hint() -> String {
    t("overview:completeness.hint.incomplete")
}

/// A grouped event's flow and its wallet or counterparty, "Outgoing · Cold Storage 2024". The
/// flow stays whole and the name is cut in the middle in what is left: names often differ only
/// at the end. The card is itself the hover, so a cut name has no hover of its own.
fn member_label(tk: &Tk, flow: String, who: &str) -> El {
    let style = tk.t2xs(400.0);
    let mut r = row()
        .grow(1.0)
        .shrink()
        .gap(tk.r(0.25))
        .center_y()
        .child(text(flow).font(style).color(tk.fg).single_line());
    if !who.is_empty() {
        r = r
            .child(text("·").font(style).color(tk.fg))
            .child(line(who, Cut::Middle).font(style).color(tk.fg).shrink());
    }
    r
}

fn event_card(c: &Ctx, p: &Pt, max_rows: usize) -> El {
    let tk = c.tk;
    let hide = c.hide;
    let e = p.ev.as_ref().unwrap();
    let merged = e.count > 1;
    let good = tk.good.solid;
    let bad = tk.kb_accent;
    // Amount and tone.
    let (caption, amount, tone) = if merged {
        if e.signed != 0.0 {
            (
                Some(t("overview:tooltip.netAmount")),
                format::btc(e.signed, 8, true),
                if e.signed >= 0.0 { good } else { bad },
            )
        } else {
            (
                None,
                tr(
                    "overview:tooltip.volume",
                    &[("value", &format::btc(e.activity_btc, 8, false))],
                ),
                tk.fg,
            )
        }
    } else {
        match e.flow {
            AFlow::Movement => (
                None,
                tr(
                    "overview:tooltip.volume",
                    &[("value", &format::btc(e.activity_btc, 8, false))],
                ),
                tk.fg,
            ),
            AFlow::Fee => (
                None,
                format::btc(-(if e.fee > 0.0 { e.fee } else { e.activity_btc }), 8, true),
                bad,
            ),
            AFlow::Incoming => (None, format::btc(e.signed, 8, true), good),
            AFlow::Outgoing => (None, format::btc(e.signed, 8, true), bad),
        }
    };
    let mut head_left = row()
        .gap(tk.r(0.375))
        .center_y()
        .child(dot(10.0, flow_color(tk, e.flow)))
        .child(text(e.flow.label()).font(tk.txs(600.0)).color(tk.fg));
    if merged {
        head_left = head_left.child(chip(tk, tc("overview:tooltip.mergedEvents", e.count, &[])));
    } else {
        let kind = e.tx_type.as_deref().map(type_label);
        // An import often tags a row with its type: one chip says it.
        let tag = e.tag.clone().filter(|tag| {
            !tag.is_empty()
                && [kind.as_deref(), e.tx_type.as_deref()]
                    .into_iter()
                    .flatten()
                    .all(|k| !k.eq_ignore_ascii_case(tag))
        });
        head_left = head_left.children(kind.into_iter().chain(tag).map(|l| chip(tk, l)));
    }
    let mut right = col().items_end();
    if let Some(cap) = caption {
        right = right.child(text(cap).font(tk.t3xs(500.0)).color(tk.muted_fg));
    }
    right = right.child(sensitive(
        amount,
        tk.tsm(600.0).features("'tnum' 1"),
        tone,
        hide,
    ));
    if !merged {
        // What the amount was worth that day. A merged dot's net has no such figure: its events
        // happened at many prices.
        right = right.child(sensitive(
            format::fiat(e.fiat, c.cur),
            tk.txs(400.0).features("'tnum' 1"),
            tk.muted_fg,
            hide,
        ));
    }
    let mut card = card(tk, 280.0, 320.0, 12.0).child(
        row()
            .w_full()
            .gap(tk.r(0.75))
            .justify_between()
            .items_start()
            .child(
                col().gap(2.0).child(head_left).child(
                    text(p.detail.clone())
                        .font(tk.t2xs(400.0))
                        .color(tk.muted_fg),
                ),
            )
            .child(right),
    );
    if merged && e.members.len() > 1 {
        let mut list = col()
            .key(format!("chart-tip-list-{}", c.view as usize))
            .w_full()
            .gap(3.0)
            .padding(tk.r(0.5))
            .radius(tk.r(0.375))
            .border(1.0, tk.border)
            .child(
                text(t("overview:tooltip.groupedEvents").to_uppercase())
                    .font(tk.t3xs(600.0).tracking(0.4))
                    .color(tk.muted_fg),
            );
        let shown = max_rows.clamp(1, MAX_ROWS);
        for &idx in e.tooltip_rows.iter().take(shown) {
            let me = &e.members[idx];
            let who = me
                .counter
                .clone()
                .or(me.account.clone())
                .unwrap_or_default();
            let label = member_label(tk, me.flow.label(), &who);
            let amt = match me.flow {
                AFlow::Movement => format::btc(me.activity_btc, 6, false),
                _ => format::btc(me.signed, 6, true),
            };
            list = list.child(
                row()
                    .w_full()
                    .gap(tk.r(0.375))
                    .center_y()
                    .child(dot(6.0, flow_color(tk, me.flow)))
                    .child(label)
                    .child(sensitive(
                        amt,
                        tk.t2xs(500.0).features("'tnum' 1"),
                        tk.fg,
                        hide,
                    )),
            );
        }
        if e.members.len() > shown {
            let more = e.members.len() - shown;
            list = list.child(
                text(tc("overview:tooltip.groupedMore", more, &[]))
                    .font(tk.t2xs(400.0))
                    .color(tk.muted_fg),
            );
        }
        card = card.child(list);
    }
    let mut rows = col().w_full().gap(tk.r(0.25));
    if merged {
        rows = rows.child(kv(
            tk,
            &t("overview:tooltip.fiatVolume"),
            format::fiat(e.fiat, c.cur),
            hide,
            None,
        ));
    }
    rows = rows.child(kv(
        tk,
        &t("overview:tooltip.btcPrice"),
        format::fiat_whole(p.price, c.cur),
        false,
        None,
    ));
    if let Some(a) = &e.account {
        rows = rows.child(kv_name(tk, &t("overview:tooltip.wallet"), a));
    }
    if let Some(cp) = &e.counter {
        rows = rows.child(kv_name(tk, &t("overview:tooltip.counterparty"), cp));
    }
    if e.fee > 0.0 && (merged || e.flow != AFlow::Fee) {
        rows = rows.child(kv(
            tk,
            &t("overview:tooltip.fee"),
            format::btc(e.fee, 8, false),
            hide,
            None,
        ));
    }
    if let Some(status) = status_text(e.status) {
        rows = rows.child(kv(
            tk,
            &t("overview:tooltip.status"),
            status,
            false,
            Some(tk.warn.text),
        ));
    }
    let avg = if p.coverage == BasisCoverage::Incomplete {
        None
    } else {
        p.avg_cost
    };
    // The holdings after it are nowhere else in the app, so they stay, under the rest.
    rows = rows.child(
        col()
            .w_full()
            .pt(2.0)
            .gap(2.0)
            .child(kv_quiet(
                tk,
                &t("overview:tooltip.positionAfter"),
                format::btc(p.balance, 8, false),
                hide,
            ))
            .child(kv_quiet(
                tk,
                &t("overview:tooltip.avgBasisAfter"),
                avg.map_or_else(|| "—".into(), |v| format::fiat_whole(v, c.cur)),
                hide,
            )),
    );
    card = card.child(rows);
    if p.coverage == BasisCoverage::Incomplete {
        card = card.child(
            text(basis_hint())
                .font(tk.t2xs(400.0))
                .color(tk.warn.text)
                .wrap()
                .w(296.0),
        );
    }
    card
}

/// A day without a transaction of its own: first what the lens is about, then the rest.
fn base_card(c: &Ctx, p: &Pt) -> El {
    let tk = c.tk;
    let hide = c.hide;
    let incomplete = p.coverage == BasisCoverage::Incomplete;
    let dash = || "—".to_owned();
    let gain = (!incomplete).then_some(p.unrealized);
    let gain_pct = gain
        .filter(|_| p.cost_basis != 0.0)
        .map(|g| g / p.cost_basis.abs() * 100.0);
    let avg = p.avg_cost.filter(|_| !incomplete);
    let lead = |label: &str, value: String, hidden: bool| {
        row()
            .w_full()
            .gap(tk.r(0.75))
            .items_end()
            .justify_between()
            .child(
                text(t(label))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .single_line(),
            )
            .child(sensitive(
                value,
                tk.tsm(600.0).features("'tnum' 1"),
                tk.fg,
                hidden,
            ))
    };
    let price = format::fiat_whole(p.price, c.cur);
    let balance = format::btc(p.balance, 8, false);
    let tone = gain.map(|g| change_tone(tk, g));
    let quiet = |label: &str, value: String, hidden: bool| kv_quiet(tk, &t(label), value, hidden);
    let gain_label = |with_pct: bool| {
        gain.map_or_else(dash, |g| {
            let v = format::signed_fiat(g, c.cur);
            match gain_pct.filter(|_| with_pct) {
                Some(pct) => format!("{v} ({})", percent(pct)),
                None => v,
            }
        })
    };
    let rows: Vec<El> = match c.geo.lens {
        Lens::Price => vec![
            lead("overview:tooltip.btcPrice", price, false),
            // The price against the average cost is the unrealized gain's percentage.
            kv(
                tk,
                &t("overview:tooltip.overCost"),
                gain_pct.map_or_else(dash, percent),
                hide,
                tone,
            ),
            quiet(
                "overview:tooltip.avgBasis",
                avg.map_or_else(dash, |v| format::fiat_whole(v, c.cur)),
                hide,
            ),
            quiet("overview:tooltip.btcBalance", balance, hide),
            quiet("overview:tooltip.unrealized", gain_label(false), hide),
        ],
        Lens::Balance => vec![
            lead("overview:tooltip.btcBalance", balance, hide),
            kv(
                tk,
                &t("overview:tooltip.fiatValue"),
                if p.value_eur > 0.0 || p.balance == 0.0 {
                    format::fiat(p.value_eur, c.cur)
                } else {
                    dash()
                },
                hide,
                None,
            ),
            quiet("overview:tooltip.btcPrice", price, false),
            quiet(
                "overview:tooltip.avgBasis",
                avg.map_or_else(dash, |v| format::fiat_whole(v, c.cur)),
                hide,
            ),
            quiet("overview:tooltip.unrealized", gain_label(true), hide),
        ],
    };
    let mut card = card(tk, 240.0, 300.0, 10.0)
        .child(text(p.detail.clone()).font(tk.txs(600.0)).color(tk.fg))
        .children(rows);
    if incomplete {
        card = card.child(
            text(basis_hint())
                .font(tk.t2xs(400.0))
                .color(tk.warn.text)
                .wrap()
                .w(276.0),
        );
    } else if p.coverage == BasisCoverage::BookedOnly {
        card = card.child(
            text(t("overview:widgets.tax.bookedOnly"))
                .font(tk.t2xs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .w(276.0),
        );
    }
    card
}

/// The amber pill in the 40 pt band above the plot, anchored right of the boundary (left of
/// it past the middle). Opens the basis-gap popover.
pub fn region_label(c: &Ctx, x: f32) -> El {
    let tk = c.tk;
    let from = c
        .app
        .overview
        .ready()
        .and_then(|s| s.fiat.completeness.earliest_incomplete_at.clone())
        .and_then(|d| Day::parse(&d));
    let label = match from {
        Some(d) if x > c.frame.left + 0.5 => tr(
            "overview:treasury.basisIncompleteFrom",
            &[("date", &d.long_ui())],
        ),
        _ => t("overview:treasury.basisIncomplete"),
    };
    // A secondary `Xs` button; the warning's amber is on its icon only. Its width is estimated
    // (the plot places it before layout): the label, the icon, the gap and the side padding.
    let h = tk.r(1.75);
    let w = label.chars().count() as f32 * tk.txs(500.0).size * 0.56 + tk.r(0.75 + 0.25 + 1.0);
    let left_side = x > (c.frame.left + c.frame.right) / 2.0;
    let px = if left_side { x - w - 6.0 } else { x + 6.0 };
    let view = c.view;
    crate::ui::button::sized_surface(
        tk,
        row()
            .key(format!("basis-label-{}-1", view as usize))
            .absolute(px.max(c.frame.left), c.frame.top - 24.0 - h / 2.0)
            .h(h)
            .px(tk.r(0.5))
            .gap(tk.r(0.25))
            .center_y(),
        crate::ui::button::Variant::Outline,
        h,
    )
    .role("button")
    .label(label.clone())
    .focusable(true)
    .on_press(move |a: &mut App| a.chart.popup = Some(ChartPopup::BasisGap(view, 1)))
    .child(ic(&I::TRIANGLE_ALERT, tk.r(0.75), tk.warn.solid))
    .child(text(label).font(tk.txs(500.0)).color(tk.fg))
}

/// `BasisGapPopover`: what blocks the cost basis, each with its fix.
pub fn basis_gap_popover(tk: &Tk, s: &Snapshot, anchor: &str, layer: &mut Vec<El>) {
    let k = tk.kit();
    let c = &s.fiat.completeness;
    let from = c.earliest_incomplete_at.as_deref().and_then(Day::parse);
    let body = match from {
        Some(d) => tr(
            "overview:treasury.basisGap.bodyFrom",
            &[("date", &d.long_ui())],
        ),
        None => t("overview:treasury.basisGap.body"),
    };
    let journals = format!("{} →", t("overview:treasury.basisGap.openJournals"));
    let review = format!("{} →", t("overview:treasury.basisGap.openQuarantine"));
    let mut causes: Vec<(String, String, &'static str)> = Vec::new();
    if c.has("journals_stale") {
        causes.push((
            t("overview:treasury.basisGap.stale"),
            journals.clone(),
            "/journals",
        ));
    }
    if c.has("quarantines") {
        causes.push((
            tc(
                "overview:treasury.basisGap.quarantines",
                c.quarantine_count as usize,
                &[],
            ),
            review.clone(),
            "/review",
        ));
    }
    if c.has("custody_unresolved") {
        causes.push((
            t("overview:treasury.basisGap.custody"),
            journals.clone(),
            "/journals",
        ));
    }
    if c.has("missing_prices") {
        causes.push((
            tc(
                "overview:treasury.basisGap.missingPrices",
                c.missing_price_count as usize,
                &[],
            ),
            review.clone(),
            "/review",
        ));
    }
    let mut list = col().w_full().radius(tk.r(0.375)).border(1.0, tk.border);
    for (i, (label, link, href)) in causes.into_iter().enumerate() {
        let mut r = row()
            .w_full()
            .px(tk.r(0.625))
            .py(tk.r(0.375))
            .gap(tk.r(0.5))
            .justify_between()
            .center_y();
        if i > 0 {
            r = r.border_sides([1.0, 0.0, 0.0, 0.0], tk.border);
        }
        list = list.child(
            r.child(text(label).font(tk.txs(400.0)).color(tk.fg)).child(
                crate::ui::button::button(
                    tk,
                    format!("basis-gap-link-{i}"),
                    crate::ui::button::Variant::Link,
                    crate::ui::button::Size::Xs,
                    None,
                    &link,
                    true,
                )
                .role("link")
                .on_press(move |a: &mut App| {
                    a.chart.popup = None;
                    a.chart.expanded = false;
                    a.navigate(href);
                }),
            ),
        );
    }
    let content = col()
        .key("basis-gap")
        .w(tk.r(22.0))
        .padding(tk.r(0.75))
        .gap(tk.r(0.5))
        .role("dialog")
        .label(t("overview:treasury.basisIncomplete"))
        .child(
            text(t("overview:treasury.basisIncomplete"))
                .font(tk.tsm(600.0))
                .color(tk.fg),
        )
        .child(
            text(body)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        )
        .child(list);
    let surface = popover::raised(&k, content, tk.r(0.375))
        .fill(tk.popover)
        .modal(true, |a: &mut App| a.chart.popup = None);
    layer.push(popover::anchored(
        &k,
        surface,
        anchor,
        Placement::BottomStart,
        6.0,
    ));
    let _ = View::Compact;
}

#[cfg(test)]
mod tests {
    use crate::app::Privacy;
    use crate::chart::plot::{Ctx, Frame};
    use crate::chart::{View, geo};
    use crate::model::{PortfolioPoint, Snapshot, Tx};
    use crate::theme::Tk;
    use crate::ui::oneline::probe::elements;

    const TXID: &str = "3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a";
    const WALLET: &str = "FamilyFoundationTreasuryMultisigVaultSpendingWallet2024";

    /// A book with one incoming transaction from a wallet with a long unbroken name.
    fn book() -> Snapshot {
        let day = |d: &str, b: f64| PortfolioPoint {
            date: d.into(),
            balance_btc: b,
            value_eur: b * 60_000.0,
            cost_basis_eur: b * 50_000.0,
            price_eur: Some(60_000.0),
        };
        Snapshot {
            portfolio_series: vec![
                day("2025-03-01", 0.0),
                day("2025-03-02", 0.5),
                day("2025-03-03", 0.5),
            ],
            activity_txs: vec![Tx {
                id: "tx-1".into(),
                external_id: TXID.into(),
                explorer_id: Some(TXID.into()),
                date: "2025-03-02T10:00:00Z".into(),
                tx_type: "Deposit".into(),
                kind: "deposit".into(),
                asset: "BTC".into(),
                account: WALLET.into(),
                counter: WALLET.into(),
                amount_sat: 50_000_000.0,
                eur: Some(30_000.0),
                conf: 6.0,
                tag: "deposit".into(),
                ..Tx::default()
            }],
            ..Snapshot::default()
        }
    }

    /// The single-event hover card in `privacy`, laid out on its own.
    fn event_card(privacy: Privacy, edit: fn(&mut Tx)) -> Vec<rune::ElementInfo> {
        elements(400.0, move || {
            let mut app = crate::app::tests::quiet_app();
            app.prefs.privacy = privacy;
            app.chart.group = false;
            app.chart.set_period(crate::chart::Period::All);
            let mut s = book();
            edit(&mut s.activity_txs[0]);
            let g = geo(&app.chart, &s, View::Compact);
            let m = g
                .markers
                .iter()
                .find(|m| m.ev.as_ref().is_some_and(|e| e.id.as_deref() == Some(TXID)))
                .expect("the event's dot");
            let tk = Tk::new(true, 1.0);
            let c = Ctx {
                app: &app,
                tk: &tk,
                geo: &g,
                view: View::Compact,
                frame: Frame::new(782.0, 300.0, false, false, false),
                hide: app.prefs.hide_sensitive(),
                vis: app.chart.vis[0],
                active: None,
                cur: "EUR",
                backing: tk.card,
            };
            super::event_card(&c, m, super::MAX_ROWS).key("card")
        })
    }

    fn texts(els: &[rune::ElementInfo]) -> Vec<&str> {
        els.iter()
            .flat_map(|e| [e.text.as_deref(), e.label.as_deref(), e.help.as_deref()])
            .flatten()
            .collect()
    }

    /// The card's right edge.
    fn card_right(els: &[rune::ElementInfo]) -> f32 {
        let card = els
            .iter()
            .find(|e| e.key.as_deref() == Some("card"))
            .unwrap();
        card.rect[0] + card.rect[2]
    }

    #[test]
    fn the_event_card_is_short_and_says_only_what_needs_a_look() {
        let els = event_card(Privacy::Normal, |_| ());
        let shown = texts(&els);
        // The transaction's page has the id and the confirmations.
        assert!(!shown.iter().any(|s| s.contains(&TXID[..6])));
        assert!(!shown.contains(&"Status"), "{shown:?}");
        // The type and an equal tag are one chip.
        assert_eq!(shown.iter().filter(|s| **s == "Deposit").count(), 1);
        let worth = els
            .iter()
            .find(|e| e.text.as_deref() == Some("€\u{a0}30.000,00"))
            .expect("what it was worth");
        assert!(worth.rect[0] + worth.rect[2] <= card_right(&els) + 0.5);
        let els = event_card(Privacy::Normal, |tx| {
            tx.conf = 0.0;
            tx.tag = "Rent".into();
        });
        let shown = texts(&els);
        for s in ["Status", "Pending", "Deposit", "Rent"] {
            assert!(shown.contains(&s), "{s}: {shown:?}");
        }
    }
}
