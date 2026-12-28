//! Step chart of the local report’s booked balances.
pub(in crate::wallets) mod plot;
mod series;

use super::{Range, btc};
use crate::app::{App, Currency};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::wallets::conn::Conn;
use rune::{Color, El, col, el, row, text};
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

/// How tall the chart of a wallet's own page is.
pub(in crate::wallets) fn workspace_h(tk: &Tk, chart_w: f32) -> f32 {
    (chart_w * 0.19).clamp(tk.r(11.), tk.r(17.))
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
        .gap(tk.r(0.625))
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
                // Amounts are never drawn here while they are hidden (above).
                crate::ui::motion::figure(
                    tk,
                    "wd-history-change",
                    delta,
                    tk.tsm(500.).features("'tnum' 1"),
                    ink,
                    false,
                    f32::INFINITY,
                ),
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
        .gap(tk.r(0.625))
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
                crate::ui::chip_of(tk, "wd-ranges", &format!("wd-range-{}", o.key()), &name, on)
                    .on_press(move |a: &mut App| {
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
                    }),
            );
        }
        head = head.child(chips);
    }
    let height = if workspace {
        workspace_h(tk, chart_w)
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
        chart(app, tk, chart_w, height, visible, show_fiat, color, &cur)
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
                .mt(tk.r(0.5)),
        );
    }
    panel.child(body.mt(tk.r(0.5)))
}
/// The balance as the wallet page's step chart; a click on the amount above it changes the unit.
#[allow(clippy::too_many_arguments)]
fn chart(
    app: &App,
    tk: &Tk,
    w: f32,
    hgt: f32,
    pts: &[Point],
    fiat: bool,
    color: Color,
    cur: &str,
) -> El {
    let values: Vec<f64> = pts
        .iter()
        .map(|p| if fiat { p.value.unwrap_or(0.0) } else { p.qty })
        .collect();
    let Some(ticks) = axis(&values, fiat) else {
        return super::ui::helper(tk, &t("connections:detail.balanceHistory.failed"));
    };
    let span = ticks[ticks.len() - 1] - ticks[0];
    let label = |v: f64| {
        if fiat && span < 4. {
            crate::format::fiat(v, cur)
        } else if fiat {
            crate::format::fiat_compact(v, cur)
        } else {
            let sign = if v < 0. { "−" } else { "" };
            if span < 0.01 {
                format!("{sign}{} sat", (v.abs() * 1e8).round() as u64)
            } else {
                format!("{sign}{}", crate::format::btc_axis(v, None))
            }
        }
    };
    let tip = |i: usize| {
        let p = &pts[i];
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
        lines
    };
    plot::plot(
        tk,
        w,
        hgt,
        &plot::Plot {
            key: "wd-history",
            picture: format!(
                "{}-{}",
                app.wallets.detail.range.key(),
                if fiat { "fiat" } else { "btc" }
            ),
            values: &values,
            ticks: &ticks,
            color,
            still: app.shell.marks.reduced_motion(),
            hover: app.wallets.detail.hist_hover,
            hovered: |a| &mut a.wallets.detail.hist_hover,
            axis: &label,
            tick: &|i| tick(&pts[i]),
            tip: &tip,
        },
    )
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
