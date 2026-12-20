//! Step chart of the local report’s booked balances.
mod series;

use super::{Range, btc};
use crate::app::{App, Currency};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::wallets::conn::Conn;
use rune::{Color, El, LineCap, Shape, canvas, col, el, row, text};
pub(super) use series::{History, TAG, has_history, load, reply, resume};
use series::{Interval, Point};

fn tick(p: &Point) -> String {
    match p.interval {
        Interval::Hour => format!("{:02}:00", p.hour),
        Interval::Day => p.date.month_day_ui(),
        Interval::Month => p.date.month_year_ui(),
    }
}

fn stamp(p: &Point) -> String {
    match p.interval {
        Interval::Hour => format!("{} · {:02}:00 UTC", p.date.month_day_ui(), p.hour),
        Interval::Day => p.date.long_ui(),
        Interval::Month => super::hero::month_year_of(p.date.y, p.date.m),
    }
}

/// Use the dashboard's tick spacing. Work in satoshis on small scales to
/// avoid five labels rounding to the same value. Never plot a nonfinite
/// scale, even if a daemon returned an out-of-range market valuation.
fn axis(values: &[f64], fiat: bool) -> Option<Vec<f64>> {
    let (mut lo, mut hi) = (0_f64, 0_f64);
    for &v in values {
        if !v.is_finite() || v.abs() > 1e100 {
            return None;
        }
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let factor = if fiat { 100. } else { 100_000_000. };
    let lo = (lo * factor).floor();
    let hi = (hi * factor).ceil().max(lo + 4.);
    let ticks = crate::chart::nice_ticks(lo, hi, 5);
    let ticks: Vec<_> = ticks.into_iter().map(|n| n.round() / factor).collect();
    (ticks.len() >= 2 && ticks.windows(2).all(|p| p[0] < p[1])).then_some(ticks)
}

fn balance(v: f64, fiat: bool, cur: &str) -> String {
    if fiat {
        crate::format::fiat(v, cur)
    } else {
        btc(v, 8, v < 0.)
    }
}

pub fn view(app: &App, tk: &Tk, c: &Conn, chart_w: f32) -> El {
    let d = &app.wallets.detail;
    if app.prefs.hide_sensitive() {
        return el();
    }
    let panel = col().key("wd-balance-history").w_full().min_w(0.);
    let title = text(t("connections:detail.balanceHistory.title"))
        .role("heading")
        .font(tk.tsm(550.))
        .color(tk.fg);
    // A hold on a finer report also blocks any previously loaded coarser series.
    if d.history.failure == Some(series::Failure::Collateral) {
        use crate::ui::button::{Size, Variant, button};
        return panel
            .gap(tk.r(0.5))
            .child(title.key("wd-history-heading"))
            .child(super::ui::helper(tk, &t("reports:readiness.loanReturn")))
            .child(
                row().child(
                    button(
                        tk,
                        "wd-history-review",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("nav:book.review"),
                        true,
                    )
                    .on_press(|a: &mut App| a.navigate("/review")),
                ),
            );
    }
    let (cur, _) = super::fiat(app);
    let workspace = super::overview::active(c);
    let all = d.history.points(d.range);
    let keep = d.range.buckets().map_or(all.len(), |n| n + 1);
    let visible = &all[all.len().saturating_sub(keep)..];
    let show_fiat = app.prefs.currency == Currency::Fiat
        && !visible.is_empty()
        && visible.iter().all(|p| p.value.is_some());
    let val = |p: &Point| {
        if show_fiat {
            p.value.unwrap_or(0.0)
        } else {
            p.qty
        }
    };
    let color = if show_fiat {
        tk.chart_value
    } else {
        tk.chart_btc
    };
    let mut head_left = row()
        .min_w(0.)
        .gap(tk.r(0.65))
        .center_y()
        .flex_wrap()
        .child(title);
    if let (Some(first), Some(last)) = (visible.first(), visible.last()) {
        let change = val(last) - val(first);
        let ink = if change > 0. {
            super::ui::emerald_text(tk)
        } else if change < 0. {
            super::ui::red_text(tk)
        } else {
            tk.muted_fg
        };
        if visible.len() > 1 && change != 0. {
            let delta = if show_fiat {
                crate::format::signed_fiat(change, &cur)
            } else {
                btc(change, 8, true)
            };
            head_left = head_left.child(
                text(delta)
                    .font(tk.tsm(500.).features("'tnum' 1"))
                    .color(ink),
            );
        }
        let period = if visible.len() > 1 {
            "connections:detail.balanceHistory.since"
        } else {
            "connections:detail.balanceHistory.asOf"
        };
        let label = tr(period, &[("month", &stamp(first))]);
        head_left = head_left.child(text(label).font(tk.txs(400.)).color(tk.muted_fg));
    }
    let mut head = row()
        .w_full()
        .gap(tk.r(0.6))
        .flex_wrap()
        .center_y()
        .justify_between()
        .child(head_left);
    let options = d.history.options(d.range);
    if options.len() > 1 {
        let mut chips = row()
            .gap(tk.r(0.125))
            .center_y()
            .flex_wrap()
            .role("group")
            .label(t("connections:detail.balanceHistory.rangeLabel"));
        for o in options {
            let on = d.range == o;
            let name = t(&format!(
                "connections:detail.balanceHistory.range.{}",
                o.key()
            ));
            let wallet = d.wallet.clone();
            let generation = d.generation;
            chips = chips.child(
                crate::ui::chip(tk, &format!("wd-range-{}", o.key()), &name, on).on_press(
                    move |a: &mut App| {
                        if !a.locked
                            && !a.prefs.hide_sensitive()
                            && generation == a.book_generation
                            && a.wallets.detail.wallet == wallet
                            && crate::wallets::route_id(a).as_deref() == Some(&wallet)
                            && a.wallets
                                .detail
                                .history
                                .options(a.wallets.detail.range)
                                .contains(&o)
                        {
                            series::choose(a, o);
                        }
                    },
                ),
            );
        }
        head = head.child(chips);
    }
    let height = if workspace {
        (chart_w * 0.19).clamp(tk.r(11.), tk.r(17.))
    } else {
        tk.r(13.)
    };
    let body = if d.history.loading() && visible.is_empty() {
        super::ui::skeleton(tk, None, height)
    } else if visible.is_empty() {
        super::ui::helper(
            tk,
            &t(if d.history.failed() {
                "connections:detail.balanceHistory.failed"
            } else {
                "connections:detail.balanceHistory.empty"
            }),
        )
    } else {
        let describe = |p: &Point| format!("{} · {}", stamp(p), balance(val(p), show_fiat, &cur));
        let mut summary = vec![
            t("connections:detail.balanceHistory.title"),
            describe(&visible[0]),
        ];
        if visible.len() > 1 {
            summary.push(describe(&visible[visible.len() - 1]));
        }
        plot(app, tk, chart_w, height, visible, show_fiat, color, &cur)
            .role("img")
            .label(summary.join(" · "))
    };
    let mut panel = panel.child(head.key("wd-history-heading"));
    if !visible.is_empty() && d.history.failure == Some(series::Failure::Read) {
        panel = panel.child(
            super::ui::helper(tk, &t("connections:detail.balanceHistory.stale"))
                .key("wd-history-stale")
                .role("alert")
                .color(tk.destructive)
                .mt(tk.r(0.45)),
        );
    }
    panel.child(body.mt(tk.r(0.45)))
}
/// The `h-52` area chart (`margin: top 8, right 12, bottom 4, left 4`; Y axis 64 wide; X axis
/// 30 tall, ticks 10 px muted, `minTickGap 28`, `preserveEnd`).
#[allow(clippy::too_many_arguments)]
fn plot(
    app: &App,
    tk: &Tk,
    w: f32,
    hgt: f32,
    pts: &[Point],
    fiat: bool,
    color: Color,
    cur: &str,
) -> El {
    // The chart is `w-full` inside `-mx-1`: its width is the card column's, known after layout.
    let w = w.max(100.0);
    let (left, right, top, bottom) = (4.0 + 64.0, w - 12.0, 8.0, hgt - 4.0 - 30.0);
    let vals: Vec<f64> = pts
        .iter()
        .map(|p| if fiat { p.value.unwrap_or(0.0) } else { p.qty })
        .collect();
    let Some(ticks) = axis(&vals, fiat) else {
        return super::ui::helper(tk, &t("connections:detail.balanceHistory.failed"));
    };
    if vals.is_empty() {
        return el();
    }
    let flat = vals.windows(2).all(|p| p[0] == p[1]);
    let (floor, top_v) = (ticks[0], ticks[ticks.len() - 1]);
    let n = pts.len();
    let x_of = |i: usize| {
        if n <= 1 {
            (left + right) / 2.
        } else {
            left + (right - left) * i as f32 / (n - 1) as f32
        }
    };
    let y_of = |v: f64| {
        if flat {
            top + (bottom - top) * 0.45
        } else {
            bottom - (((v - floor) / (top_v - floor)) as f32) * (bottom - top)
        }
    };
    let mut shape = Shape::new();
    let grid = tk.border.alpha(tk.border.a * 0.5 * 0.45);
    let mut labels: Vec<El> = vec![];
    let markings: &[f64] = if flat { &vals[..1] } else { &ticks };
    for (i, &v) in markings.iter().enumerate() {
        let y = y_of(v);
        shape = shape.line([left, y], [right, y], 1.0, LineCap::Butt, grid);
        let label = if fiat && top_v - floor < 4. {
            crate::format::fiat(v, cur)
        } else if fiat {
            crate::format::fiat_compact(v, cur)
        } else {
            let sign = if v < 0. { "−" } else { "" };
            if top_v - floor < 0.01 {
                format!("{sign}{} sat", (v.abs() * 1e8).round() as u64)
            } else {
                format!("{sign}{}", crate::format::btc_axis(v, None))
            }
        };
        labels.push(
            row()
                .key(format!("wd-y-{i}"))
                .absolute(0.0, y - 6.0)
                .w(left - 4.0)
                .h(12.0)
                .justify_end()
                .center_y()
                .inert()
                .child(text(label).font(tk.px(10.0, 400.0)).color(tk.muted_fg)),
        );
    }
    // Area: per step, a rectangle from its value down to zero, banded to the gradient (24 % at
    // the top of the series' box, 2 % at the baseline).
    if n >= 2 {
        let y_top = vals.iter().map(|v| y_of(*v)).fold(bottom, f32::min);
        let bands = 24;
        for b in 0..bands {
            let ya = y_top + (bottom - y_top) * b as f32 / bands as f32;
            let yb = y_top + (bottom - y_top) * (b + 1) as f32 / bands as f32;
            let tmid = (b as f32 + 0.5) / bands as f32;
            let alpha = if flat { 0.1 } else { 0.23 } * (1. - tmid);
            let mut i = 0;
            while i + 1 < n {
                let yv = y_of(vals[i]);
                if yv >= yb {
                    i += 1;
                    continue;
                }
                let y0 = yv.max(ya);
                let start = i;
                i += 1;
                if yv <= ya {
                    while i + 1 < n && y_of(vals[i]) <= ya {
                        i += 1;
                    }
                }
                let (x0, x1) = (x_of(start), x_of(i));
                shape = shape.fill(
                    vec![[x0, y0], [x1, y0], [x1, yb], [x0, yb]],
                    color.alpha(alpha),
                );
            }
        }
        // The step line.
        let mut line = Vec::with_capacity(n * 2);
        for (i, v) in vals.iter().enumerate() {
            let (x, y) = (x_of(i), y_of(*v));
            if i > 0 {
                line.push([x, y_of(vals[i - 1])]);
            }
            line.push([x, y]);
        }
        shape = shape.stroke_with(line, false, 1.75, LineCap::Round, color);
    }
    // X ticks: recharts' `getTicksEnd` (`interval="preserveEnd"`) over the chart's box: from
    // the last point back, a tick shows when its label fits before the previous one less
    // `minTickGap`; the last one is pulled inside the box.
    let mut shown: Vec<usize> = vec![];
    let mut end = w;
    let font = tk.px(10.0, 400.0);
    let label_width = |s: &str| rune::text::measure(s, &[], font, None).0;
    for i in (0..n).rev() {
        if flat && i != 0 && i != n - 1 && i != n / 2 {
            continue;
        }
        let label_w = label_width(&tick(&pts[i]));
        let mut x = x_of(i);
        if i == n - 1 && x + label_w / 2.0 > end {
            x = end - label_w / 2.0;
        }
        if x - label_w / 2.0 >= 0.0 && x + label_w / 2.0 <= end {
            shown.push(i);
            end = x - label_w / 2.0 - 28.0;
        }
    }
    for i in shown {
        let label = tick(&pts[i]);
        let lw = label_width(&label) + 8.0;
        let mut x = x_of(i) - lw / 2.0;
        if i == n - 1 {
            x = x.min(w + 4.0 - lw);
        }
        labels.push(
            row()
                .key(format!("wd-x-{i}"))
                .absolute(x, bottom + 6.0 + 4.0)
                .w(lw)
                .justify_center()
                .inert()
                .child(text(label).font(font).color(tk.muted_fg)),
        );
    }
    let mut stack = el()
        .key("wd-history-plot")
        .w(w)
        .ml(-tk.r(0.25))
        .h(hgt)
        .child(
            canvas(shape)
                .key("wd-history-shape")
                .absolute(0.0, 0.0)
                .size(w, hgt),
        )
        .children(labels);
    // A single, real balance is already useful. Do not invent a preceding
    // zero point or a second timestamp just to draw a line.
    if flat && n > 1 {
        stack = stack.child(
            el().key("wd-history-origin")
                .absolute(left - 2.4, y_of(vals[0]) - 2.4)
                .size(4.8, 4.8)
                .radius(2.4)
                .fill(color)
                .inert(),
        );
    }
    if let Some(value) = vals.last() {
        let x = x_of(n - 1);
        let y = y_of(*value);
        for (key, r, fill) in [
            ("wd-history-glow", 7., color.alpha(0.19)),
            ("wd-history-current", 3.2, color),
        ] {
            stack = stack.child(
                el().key(key)
                    .absolute(x - r, y - r)
                    .size(r * 2., r * 2.)
                    .radius(r)
                    .fill(fill)
                    .inert(),
            );
        }
    }
    let hover = app.wallets.detail.hist_hover.filter(|i| *i < n);
    if n >= 1 {
        let col_w = (right - left) / (n - 1).max(1) as f32;
        for i in 0..n {
            let x = (x_of(i) - col_w / 2.0).max(left);
            stack = stack.child(
                el().key(format!("wd-history-hit-{i}"))
                    .absolute(x, top)
                    .size((x_of(i) + col_w / 2.).min(right) - x, bottom - top)
                    .on_hover_change(move |a: &mut App, h, _tx: &mut rune::Tx| {
                        if h {
                            a.wallets.detail.hist_hover = Some(i);
                        } else if a.wallets.detail.hist_hover == Some(i) {
                            a.wallets.detail.hist_hover = None;
                        }
                    }),
            );
        }
    }
    if let Some(i) = hover {
        let x = x_of(i);
        let y = y_of(vals[i]);
        let p = &pts[i];
        stack = stack.child(
            el().key("wd-history-guide")
                .absolute(x, top)
                .size(1.0, bottom - top)
                .fill(tk.border)
                .inert(),
        );
        stack = stack.child(
            el().key("wd-history-dot")
                .absolute(x - 3.0, y - 3.0)
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(color)
                .inert(),
        );
        let mut lines = vec![
            (stamp(p), tk.txs(400.), tk.muted_fg),
            (
                balance(p.qty, false, cur),
                tk.txs(500.).features("'tnum' 1"),
                tk.fg,
            ),
        ];
        if let Some(v) = p.value {
            lines.push((
                crate::format::fiat(v, cur),
                tk.txs(400.).features("'tnum' 1"),
                tk.muted_fg,
            ));
        }
        let pad = tk.r(0.625);
        let widest = lines
            .iter()
            .map(|(label, style, _)| rune::text::measure(label, &[], *style, None).0)
            .fold(0., f32::max);
        let tip_w = (widest.ceil() + 2. * (pad + 1.)).min(w);
        let tip_h = lines
            .iter()
            .map(|(_, style, _)| style.line_px())
            .sum::<f32>()
            + 2. * (tk.r(0.375) + 1.);
        let tx = if x + 10. + tip_w > w {
            x - 10. - tip_w
        } else {
            x + 10.
        };
        let tip = col()
            .key("wd-history-tip")
            .w(tip_w)
            .px(pad)
            .py(tk.r(0.375))
            .radius(tk.r(0.375))
            .fill(tk.popover)
            .border(1.0, tk.border)
            .border_layout()
            .box_shadow(rune::Shadow {
                y: 1.0,
                blur: 2.0,
                color: Color::BLACK.alpha(0.05),
                ..Default::default()
            })
            .inert()
            .children(lines.into_iter().map(|(label, style, ink)| {
                text(label).font(style).color(ink).min_w(0.).truncate()
            }));
        let ty = (y - tip_h / 2.).clamp(0., (hgt - tip_h).max(0.));
        stack = stack.child(tip.absolute(tx.clamp(0., w - tip_w), ty));
    }
    stack
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hovered_chart() -> rune::Runtime<App> {
        let size = (340., 450.);
        let spec = rune::AppSpec::new(
            "wallet chart",
            size,
            || {
                let mut a = crate::app::tests::quiet_app();
                a.prefs.privacy = crate::app::Privacy::Normal;
                a.prefs.scale = 1.25;
                a.wallets.detail.history = History::scene(serde_json::json!({"rows":[
                    {"asset":"BTC", "quantity":1, "period_start":"2026-11-01"},
                    {"asset":"BTC", "quantity":2, "period_start":"2026-12-01", "market_value":1e40}
                ]}));
                a.wallets.detail.hist_hover = Some(1);
                a
            },
            |a: &App, _| {
                let c = Conn {
                    kind: "descriptor".into(),
                    chain: Some("bitcoin".into()),
                    ..Default::default()
                };
                view(a, &a.tk(), &c, 300.)
            },
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.frame(1. / 60.);
        rt
    }

    #[test]
    fn wide_hover_amount_fits_inside_the_plot() {
        let rt = hovered_chart();
        let elements = rt.elements();
        let rect = |key| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        };
        let plot = rect("wd-history-plot");
        let tip = rect("wd-history-tip");
        assert!(tip[2] > 175.);
        assert!(tip[0] >= plot[0] - 1. && tip[0] + tip[2] <= plot[0] + plot[2] + 1.);
    }

    #[test]
    fn failed_refinement_warns_alongside_cached_plot_until_recovery() {
        let mut rt = hovered_chart();
        for failure in [Some(series::Failure::Read), None] {
            rt.update(|a, _| a.wallets.detail.history.failure = failure);
            rt.settle_all();
            rt.frame(1. / 60.);
            let elements = rt.elements();
            let has = |key| {
                elements
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(key))
            };
            assert!(has("wd-history-plot"));
            assert_eq!(has("wd-history-stale"), failure.is_some());
        }
    }

    #[test]
    fn collateral_hold_replaces_cached_plot_and_range_controls() {
        let mut rt = hovered_chart();
        rt.update(|a, _| a.wallets.detail.history.failure = Some(series::Failure::Collateral));
        rt.settle_all();
        rt.frame(1. / 60.);
        let elements = rt.elements();
        let has = |key| {
            elements
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(key))
        };
        assert!(has("wd-history-review"));
        assert!(!has("wd-history-stale"));
        assert!(!has("wd-history-plot") && !has("wd-history-tip") && !has("wd-range-24h"));
    }

    #[test]
    fn balance_ticks_distinguish_every_sat_and_cover_negative_and_constant_series() {
        for (values, fiat) in [
            (vec![0.], false),
            (vec![0.00000001], false),
            (vec![-0.00000001, 0.00000001], false),
            (vec![-0.5, -0.01, 0.18], false),
            (vec![1e-11, 1e-10], false),
            (vec![-0.0001, 0.0001], true),
            (vec![0.01, 2798000.51], true),
        ] {
            let ticks = axis(&values, fiat).unwrap();
            assert!(ticks.windows(2).all(|w| w[0].is_finite() && w[0] < w[1]));
            assert!(
                values
                    .iter()
                    .all(|v| ticks[0] <= *v && *v <= *ticks.last().unwrap())
            );
        }
        for v in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, f64::MAX] {
            assert!(axis(&[v], false).is_none());
        }
    }
}
