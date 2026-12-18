//! A read-only summary of exactly the legs going into the transfer preview.
use super::state;
use crate::i18n::{t, tc};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    button::{Size, Variant, button, button_trailing},
    ic, surface,
};
use rune::{El, LineCap, Shape, canvas, col, row, text};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) fn quantity(n: &Value) -> Option<i128> {
    n.as_i64()
        .map(i128::from)
        .or_else(|| n.as_u64().map(i128::from))
        .or_else(|| n.as_str()?.parse().ok())
        .filter(|v| *v >= 0)
}

/// Never sum unlike assets, missing values or rounded numbers.
fn total(rows: &[&Value], asset: &str, amount: &str) -> Option<String> {
    let unit = rows.first()?[asset].as_str().filter(|s| !s.is_empty())?;
    let sum = rows.iter().try_fold(0i128, |sum, c| {
        if c[asset] != unit {
            return None;
        }
        sum.checked_add(quantity(&c[amount])?)
    })?;
    let v = crate::custody::model::msat_asset(sum, unit, false);
    Some(if crate::i18n::lang().is_german() {
        v.replacen('.', ",", 1)
    } else {
        v
    })
}

fn wallet(rows: &[&Value], id: &str, name: &str) -> String {
    let ids: Option<BTreeSet<_>> = rows
        .iter()
        .map(|c| c[id].as_str().filter(|s| !s.is_empty()))
        .collect();
    match ids {
        Some(ids) if ids.len() > 1 => tc("review:checks.wallets", ids.len(), &[]),
        Some(_) => rows
            .first()
            .and_then(|c| c[name].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| t("review:checks.several")),
        _ => t("review:checks.several"),
    }
}

fn dates(rows: &[&Value]) -> Option<String> {
    use crate::format::{Day, is_unknown_time};
    let mut days = BTreeSet::new();
    for r in rows {
        for k in ["out_occurred_at", "in_occurred_at"] {
            let time = r[k].as_str().filter(|s| !is_unknown_time(s))?;
            days.insert(Day::parse(time)?.epoch_days());
        }
    }
    let from = Day::from_epoch_days(*days.first()?).long_ui();
    if days.len() == 1 {
        Some(from)
    } else {
        Some(format!(
            "{from} – {}",
            Day::from_epoch_days(*days.last()?).long_ui()
        ))
    }
}

/// Direction marker between the wallets. The strands are decorative.
fn connector(tk: &Tk, width: f32) -> El {
    let h = tk.r(4.5);
    let mid = h / 2.;
    let mut shape = Shape::new();
    for i in -3i32..=3 {
        let path = (0..=48)
            .map(|p| {
                let x = p as f32 / 48.;
                let spread = (std::f32::consts::PI * x).sin().powi(2);
                [x * width, mid + i as f32 * tk.r(0.58) * spread]
            })
            .collect::<Vec<_>>();
        shape = shape.stroke_with(
            path,
            false,
            tk.r(0.085),
            LineCap::Round,
            tk.good.solid.alpha(0.76 - i.abs() as f32 * 0.16),
        );
    }
    row()
        .size(width, h)
        .center()
        .a11y_hidden()
        .child(canvas(shape).absolute(0., 0.).size(width, h).inert())
        .child(
            row()
                .size(tk.r(2.45), tk.r(2.45))
                .radius(tk.r(1.25))
                .fill(tk.card)
                .border(1., tk.good.border)
                .center()
                .child(ic(&I::ARROW_RIGHT, tk.r(1.18), tk.good.text)),
        )
}

fn endpoint(tk: &Tk, label: String, amount: Option<String>, incoming: bool) -> El {
    let (tone, glyph) = if incoming {
        (&tk.good, &I::ARROW_DOWN_LEFT)
    } else {
        (&tk.sky, &I::ARROW_UP_RIGHT)
    };
    col()
        .items_center()
        .min_w(0.)
        .gap(tk.r(0.5))
        .child(
            row()
                .center()
                .size(tk.r(2.65), tk.r(2.65))
                .radius(tk.r(1.35))
                .fill(tone.bg)
                .child(ic(glyph, tk.r(1.4), tone.text)),
        )
        .child(
            text(label.clone())
                .min_w(0.)
                .max_w(tk.r(14.))
                .truncate()
                .help_when_truncated(label)
                .font(tk.tbase(600.))
                .color(tk.fg),
        )
        .child(
            text(amount.unwrap_or_else(|| t("review:checks.seeAmounts")))
                .font(tk.tsm(400.).features("'tnum' 1"))
                .color(tk.muted_fg)
                .wrap(),
        )
}

pub(super) fn method_label(method: &str) -> String {
    t(match method {
        "provider_swap_id" => "review:checks.swapIds",
        "payment_hash" => "review:checks.hashes",
        "txid" => "review:checks.ids",
        _ => "review:checks.eligible",
    })
}

pub(super) fn summary(
    tk: &Tk,
    rows: &[&Value],
    width: f32,
    hidden: bool,
    compact: bool,
    enabled: bool,
    info: El,
) -> El {
    let heading = row()
        .min_w(0.)
        .shrink()
        .gap(tk.r(0.55))
        .center_y()
        .child(ic(&I::CIRCLE_CHECK, tk.r(1.2), tk.good.text))
        .child(
            text(tc("review:checks.ready", rows.len(), &[]))
                .font(if compact {
                    tk.tbase(600.)
                } else {
                    tk.txl(600.)
                })
                .color(tk.fg)
                .wrap()
                .role("heading")
                .level(2),
        )
        .child(info);
    let edit = button(
        tk,
        "rv-select-exact",
        Variant::Ghost,
        Size::Sm,
        Some(&I::LIST_CHECKS),
        &t("review:checks.editBatch"),
        true,
    )
    .on_press(state::select_exact);
    let mut preview = button_trailing(
        tk,
        "rv-pair-exact",
        Variant::Default,
        Size::Sm,
        None,
        &t("review:checks.preview"),
        &I::ARROW_RIGHT,
        enabled,
    );
    if enabled {
        preview = preview.on_press(state::prepare_bulk);
    }
    let actions = row()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(edit)
        .child(preview);
    let panel = surface(tk).key("rv-batch").w_full();
    let line = || {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .flex_wrap()
            .gap(tk.r(0.6))
    };
    if compact || hidden {
        return panel
            .padding(tk.card_pad())
            .child(line().child(heading).child(actions));
    }
    let mut top = line().child(heading);
    if let Some(range) = dates(rows) {
        top = top.child(text(range).font(tk.tsm(400.)).color(tk.muted_fg).wrap());
    }
    let from = endpoint(
        tk,
        wallet(rows, "out_wallet_id", "out_wallet_label"),
        total(rows, "out_asset", "out_amount_msat"),
        false,
    );
    let to = endpoint(
        tk,
        wallet(rows, "in_wallet_id", "in_wallet_label"),
        total(rows, "in_asset", "in_amount_msat"),
        true,
    );
    let flow = if width >= tk.r(37.) {
        row()
            .w_full()
            .center_y()
            .py(tk.r(1.2))
            .child(from.w(0.).grow(1.))
            .child(connector(tk, (width * 0.3).min(tk.r(18.))))
            .child(to.w(0.).grow(1.))
    } else {
        col()
            .items_center()
            .w_full()
            .gap(tk.r(0.65))
            .py(tk.r(1.25))
            .child(from)
            .child(ic(&I::ARROW_DOWN, tk.r(1.), tk.muted_fg))
            .child(to)
    };
    let reason = method_label(
        rows.first()
            .and_then(|c| c["method"].as_str())
            .filter(|m| rows.iter().all(|c| c["method"] == *m))
            .unwrap_or(""),
    );
    panel
        .px(tk.r(1.35))
        .py(tk.r(0.85))
        .child(top)
        .child(flow)
        .child(crate::custody::kit::rule(tk))
        .child(
            line()
                .mt(tk.r(0.6))
                .child(text(reason).font(tk.tsm(400.)).color(tk.muted_fg).wrap())
                .child(actions),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn totals_never_round_combine_assets_or_skip_a_leg() {
        let a = json!({"unit":"BTC","qty":"100000000001"});
        let b = json!({"unit":"BTC","qty":1});
        let rows = [&a, &b];
        assert_eq!(
            total(&rows, "unit", "qty").unwrap().replace(',', "."),
            "1.00000000002 BTC"
        );
        for bad in [
            json!({"unit":"ETH","qty":1}),
            json!({"unit":"BTC","qty":0.1}),
            json!({"unit":"BTC"}),
            json!({"unit":"BTC","qty":i128::MAX.to_string()}),
        ] {
            assert!(total(&[&a, &bad], "unit", "qty").is_none());
        }
    }
}
