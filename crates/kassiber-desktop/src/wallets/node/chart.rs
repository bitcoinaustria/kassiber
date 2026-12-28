//! What the node's channels brought in over the period, summed up from its first day: the wallet
//! page's step chart, with the parts of each day, week, month or quarter in the hover card. The
//! report chooses the step.

use rune::El;

use super::model as m;
use super::result::{Report, Step};
use crate::app::App;
use crate::format::Day;
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::wallets::detail::history::{plot, workspace_h};

fn quarter(day: Day) -> String {
    format!("Q{} {}", (day.m - 1) / 3 + 1, day.y)
}

/// The label under a point.
fn tick(step: Step, day: Day) -> String {
    match step {
        Step::Day | Step::Week => day.month_day_ui(),
        Step::Month => day.month_year_ui(),
        Step::Quarter => quarter(day),
    }
}

/// A step's whole name.
pub fn name(step: Step, day: Day) -> String {
    match step {
        Step::Day => day.long_ui(),
        Step::Week => tr(
            "connections:node.result.weekOf",
            &[("date", &day.long_ui())],
        ),
        Step::Month => crate::wallets::detail::hero::month_year_of(day.y, day.m),
        Step::Quarter => quarter(day),
    }
}

/// The day, month or quarter the period starts with.
pub fn first(step: Step, day: Day) -> String {
    let step = if step == Step::Week { Step::Day } else { step };
    name(step, day)
}

/// The axis in satoshis: about five round values with zero among them, at least a satoshi apart.
fn axis(sats: &[f64]) -> Vec<f64> {
    let low = sats.iter().copied().fold(0.0, f64::min);
    let high = sats.iter().copied().fold(low + 4.0, f64::max);
    crate::chart::nice_ticks(low.floor(), high.ceil(), 5)
}

/// Its labels, with the decimals that show each value whole; sats where bitcoin would take more
/// than the axis holds.
fn axis_label(sats: f64, step: f64) -> String {
    let sign = if sats < 0.0 { "−" } else { "" };
    let whole = |decimals: &usize| step % 10f64.powi(8 - *decimals as i32) == 0.0;
    match (3..=6).find(whole) {
        Some(decimals) => format!("{sign}₿{:.*}", decimals, sats.abs() / 1e8),
        None => format!("{sign}{} sat", m::count(sats.abs())),
    }
}

pub fn view(app: &App, tk: &Tk, w: f32, report: &Report) -> El {
    let steps = &report.steps;
    let sums: Vec<i64> = (steps.iter())
        .scan(0i64, |sum, (_, fees)| {
            *sum = sum.saturating_add(fees.result);
            Some(*sum)
        })
        .collect();
    let sats: Vec<f64> = sums.iter().map(|msat| *msat as f64 / 1000.0).collect();
    let ticks = axis(&sats);
    let apart = ticks.get(1).map_or(1.0, |v| v - ticks[0]);
    let small = tk.txs(400.0).features("'tnum' 1");
    // The step itself, what makes it up, and then the line it lifts.
    let tip = |i: usize| {
        let (day, fees) = &steps[i];
        let quiet = |label: String, msat: i64| {
            (
                format!("{label} {}", m::btc_signed(msat)),
                small,
                tk.muted_fg,
            )
        };
        let mut lines = vec![
            (name(report.step, *day), tk.txs(400.0), tk.muted_fg),
            (
                m::btc_signed(fees.result),
                tk.txs(500.0).features("'tnum' 1"),
                tk.fg,
            ),
        ];
        if fees.any() {
            lines.extend(
                (fees.parts())
                    .map(|(key, msat)| quiet(t(&format!("connections:node.result.{key}")), msat)),
            );
        }
        if i > 0 {
            let from = first(report.step, steps[0].0);
            let since = tr("connections:node.result.sum", &[("date", &from)]);
            lines.push(quiet(since, sums[i]));
        }
        lines
    };
    let mut summary = vec![t("connections:node.result.chartLabel")];
    for i in [0, steps.len().saturating_sub(1)] {
        if let Some((day, _)) = steps.get(i) {
            summary.push(name(report.step, *day));
            summary.push(m::btc_signed(sums[i]));
        }
    }
    plot::plot(
        tk,
        w,
        workspace_h(tk, w),
        &plot::Plot {
            key: "node-chart",
            // Of the answer shown, not the range just pressed: its answer is still on the way.
            picture: steps
                .first()
                .map(|(day, _)| first(report.step, *day))
                .unwrap_or_default(),
            values: &sats,
            ticks: &ticks,
            color: tk.chart_btc,
            still: app.shell.marks.reduced_motion(),
            hover: app.wallets.node.chart_hover,
            hovered: |a| &mut a.wallets.node.chart_hover,
            axis: &|v| axis_label(v, apart),
            tick: &|i| tick(report.step, steps[i].0),
            tip: &tip,
        },
    )
    .role("img")
    .label(summary.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_axis_names_every_value_apart() {
        let shown = |sats: &[f64]| -> Vec<String> {
            let ticks = axis(sats);
            let apart = ticks[1] - ticks[0];
            ticks.iter().map(|v| axis_label(*v, apart)).collect()
        };
        assert_eq!(
            shown(&[12_000.0, 768_057.0]),
            ["₿0.000", "₿0.002", "₿0.004", "₿0.006", "₿0.008"]
        );
        for sats in [
            vec![0.0],
            vec![3.0],
            vec![-14_188.0, 250_000.0],
            vec![42_000.0],
            vec![2_100_000_000.0],
        ] {
            // Every label reads back as its value, so no two are alike.
            for (label, tick) in shown(&sats).iter().zip(axis(&sats)) {
                let digits: String = (label.chars())
                    .filter(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                let unit = if label.contains('₿') { 1e8 } else { 1.0 };
                let digits = if unit == 1.0 {
                    digits.replace('.', "")
                } else {
                    digits
                };
                let read = digits.parse::<f64>().unwrap() * unit;
                assert_eq!(read.round(), tick.abs().round(), "{label}");
                assert_eq!(label.starts_with('−'), tick < 0.0, "{label}");
            }
        }
    }
}
