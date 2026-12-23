//! The full-window chart: its own head and foot around the shared plot.

use rune::{Cx, El, col, row, text};

use super::{Geo, Lens, View, card};
use crate::app::App;
use crate::format;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::model::Snapshot;
use crate::theme::Tk;
use crate::ui::sensitive;

/// The dialog: the same card at full window size with its own brush and hover. It starts under
/// the window's title bar (the traffic lights on macOS), not under the window's top edge.
pub fn dialog(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    s: &Snapshot,
    has_data: bool,
    layer: &mut Vec<El>,
) -> El {
    let body = card(app, cx, tk, s, View::Expanded, has_data, tk.card, layer);
    col()
        .key("chart-dialog")
        .pin(
            Some(0.0),
            Some(crate::shell::window_top_inset()),
            Some(0.0),
            Some(0.0),
        )
        .fill(tk.card)
        .role("dialog")
        .label(t("overview:treasury.expandedTitle"))
        .modal(false, |a: &mut App| a.chart.expanded = false)
        .child(body)
}

/// The page's margins and the space between the head and the plot.
pub const PAD_X: f32 = 32.0;
pub const PAD_TOP: f32 = 20.0;
pub const PAD_BOTTOM: f32 = 16.0;
pub const GAP: f32 = 12.0;

/// The head says one thing: the figure the chart is about, and how it moved over the range.
/// Everything else about the range is a quiet line under the plot (`figures`), and what held on
/// a day is in its hover card.
pub fn head(app: &App, tk: &Tk, s: &Snapshot, g: Option<&Geo>) -> El {
    let hide = app.prefs.hide_sensitive();
    let small = tk.txs(400.0);
    let mut caption = row().gap(tk.r(0.5)).center_y().flex_wrap().child(
        text(t("overview:treasury.title"))
            .font(tk.tsm(600.0))
            .color(tk.fg)
            .role("heading"),
    );
    if let Some(d) = g
        .and_then(|g| g.last_date.as_deref())
        .and_then(format::Day::parse)
    {
        caption = caption.child(
            text(tr("overview:treasury.asOf", &[("date", &d.long_ui())]))
                .font(small)
                .color(tk.muted_fg)
                .help(crate::model::market_rate_detail(s)),
        );
    }
    let close =
        crate::ui::icon_button(tk, "chart-close", &I::X, &t("overview:treasury.closeChart"))
            .on_press(|a: &mut App| {
                a.chart.expanded = false;
                a.chart.hover[1] = None;
            });
    let top = row()
        .w_full()
        .gap(tk.r(1.0))
        .center_y()
        .justify_between()
        .child(caption.min_w(0.0).shrink())
        .child(
            row()
                .gap(tk.r(0.75))
                .center_y()
                .children(
                    g.filter(|g| g.has_fiat)
                        .map(|_| super::lens_switch(app, tk, View::Expanded)),
                )
                .child(close),
        );
    // The plot's height subtracts the head's measured height.
    let mut head = col().key("chart-head-x").w_full().child(top);
    let Some(g) = g else { return head };
    head = head.child(
        // The legend goes under the figure in a window too narrow for both.
        row()
            .w_full()
            .gaps(tk.r(0.5), tk.r(1.0))
            .items_end()
            .justify_between()
            .flex_wrap()
            .child(hero(tk, s, g, hide))
            .child(super::legend(app, tk, View::Expanded, g.lens)),
    );
    let notices = super::basis_notices(tk, s, View::Expanded, hide);
    if !notices.is_empty() {
        head = head.child(
            row()
                .pt(tk.r(0.25))
                .gap(tk.r(0.625))
                .flex_wrap()
                .children(notices),
        );
    }
    head
}

fn percent(p: f64) -> String {
    let p = format!("{}{:.2}", if p >= 0.0 { "+" } else { "\u{2212}" }, p.abs());
    tr("overview:treasury.rangeChangePercent", &[("percent", &p)])
}

fn hero(tk: &Tk, s: &Snapshot, g: &Geo, hide: bool) -> El {
    let cur = s.fiat_currency();
    // (the figure, its change, the change's direction); a price is no secret of the book's.
    let (figure, change, private) = match g.lens {
        Lens::Price => (
            g.price_change.map(|p| p.to).or(g.last_price),
            g.price_change.map(|p| {
                let d = p.to - p.from;
                let v = format::signed_fiat(d, &cur);
                (format!("{v} ({})", percent(d / p.from * 100.0)), d)
            }),
            false,
        ),
        Lens::Balance => (
            g.display.get(g.range.end).map(|p| p.balance),
            g.range_change.map(|(d, pct)| {
                let v = format::signed_msat_btc(d);
                (
                    pct.map_or(v.clone(), |p| format!("{v} ({})", percent(p))),
                    d as f64,
                )
            }),
            hide,
        ),
    };
    let figure = figure.map_or_else(
        || "\u{2014}".to_owned(),
        |v| match g.lens {
            Lens::Price => format::fiat(v, &cur),
            Lens::Balance => format::btc(v, 8, false),
        },
    );
    let big = tk.px(tk.r(2.25), 600.0).lh(tk.r(2.75)).features("'tnum' 1");
    let mut out = row()
        .gaps(tk.r(0.125), tk.r(0.75))
        .items_end()
        .flex_wrap()
        .instant_changes()
        .child(sensitive(figure, big, tk.fg, private));
    if let Some((label, d)) = change {
        let tone = if d > 0.0 {
            tk.good.solid
        } else if d < 0.0 {
            tk.kb_accent
        } else {
            tk.muted_fg
        };
        let mut change = row().gap(tk.r(0.375)).pb(tk.r(0.375)).child(sensitive(
            label,
            tk.tsm(500.0).features("'tnum' 1"),
            tone,
            private,
        ));
        if !g.zoomed {
            change = change.child(
                text(g.resolved.long())
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            );
        }
        out = out.child(change);
    }
    out
}

/// The range's other figures: one quiet line under the plot.
pub fn figures(app: &App, tk: &Tk, s: &Snapshot, g: &Geo) -> El {
    let hide = app.prefs.hide_sensitive();
    let cur = s.fiat_currency();
    let mut items: Vec<(&str, String)> = Vec::new();
    // The distance between the two lines: the price against what a coin cost on average.
    if g.lens == Lens::Price
        && g.basis_trusted
        && let Some(p) = g.display.get(g.range.end)
        && p.coverage == super::data::BasisCoverage::Complete
        && let Some(cost) = p.avg_cost.filter(|c| *c > 0.0 && p.price > 0.0)
    {
        let d = p.price - cost;
        items.push((
            "overview:treasury.priceOverCost",
            format!(
                "{} ({})",
                format::signed_fiat(d, &cur),
                percent(d / cost * 100.0)
            ),
        ));
    }
    if let Some([price, coins]) = g.price_change.and_then(|p| p.value) {
        items.push((
            "overview:treasury.valueFromPrice",
            format::signed_fiat(price, &cur),
        ));
        items.push((
            "overview:treasury.valueFromCoins",
            format::signed_fiat(coins, &cur),
        ));
    }
    items.push((
        "overview:widgets.flows.received",
        format::btc(g.sums.received, 4, false),
    ));
    items.push((
        "overview:widgets.flows.spent",
        format::btc(g.sums.spent, 4, false),
    ));
    if g.lens == Lens::Balance {
        items.push((
            "overview:widgets.flows.fees",
            format::btc(g.sums.fee, 5, false),
        ));
    }
    row()
        .w_full()
        .gaps(tk.r(0.25), tk.r(1.75))
        .flex_wrap()
        .center_y()
        .instant_changes()
        .children(items.into_iter().map(|(key, value)| {
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(text(t(key)).font(tk.txs(400.0)).color(tk.muted_fg))
                .child(sensitive(
                    value,
                    tk.txs(500.0).features("'tnum' 1"),
                    tk.fg,
                    hide,
                ))
        }))
}
