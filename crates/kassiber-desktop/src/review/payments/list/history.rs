//! Saved estimates remain actionable outside the market comparison.
use super::*;

fn in_group(trade: &Value, group: &Value) -> bool {
    ["platform", "currency", "side"]
        .iter()
        .all(|&field| trade[field] == group[field])
        && s(trade, "booking_date")
            .get(..4)
            .and_then(|year| year.parse::<u64>().ok())
            == group["year"].as_u64()
}

fn select_group(p: &mut State, index: Option<usize>) {
    p.market_group = index.filter(|i| Some(*i) != p.market_group);
    p.page = 0;
}

// Only the lengths of the bars use floats. Labels and coverage come from
// the core, including the distinction between an absent quote and zero.
fn magnitude(group: &Value) -> Option<f32> {
    s(group, "average_premium_percent")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn bar(tk: &Tk, group: &Value, max: f32) -> El {
    let v = magnitude(group);
    let mut bar = row().center_y().h(tk.r(1.7)).a11y_hidden();
    for left in [true, false] {
        let half = row().w(0.).grow(1.).h(tk.r(0.55)).radius(2.);
        let mut half = if v.is_some() {
            half.fill(tk.fg.alpha(0.065))
        } else {
            half
        };
        if let Some(value) = v.filter(|n| if left { *n < 0. } else { *n > 0. }) {
            let width = value.abs() / max;
            let rest = rune::el().w(0.).grow((1. - width) * 100.);
            let mark = rune::el()
                .w(0.)
                .grow(width * 100.)
                .min_w(2.)
                .h(tk.r(0.55))
                .radius(2.)
                .fill(if left { tk.sky.solid } else { tk.chart_btc });
            half = if left {
                half.child(rest).child(mark)
            } else {
                half.child(mark).child(rest)
            };
        }
        bar = bar.child(half);
        if left {
            bar = bar.child(rune::el().w(1.).h(tk.r(1.7)).fill(tk.muted_fg));
        }
    }
    bar
}

fn group_title(group: &Value) -> String {
    format!(
        "{} · {} · {} · {}",
        group["year"],
        platform(s(group, "platform")),
        side(group),
        s(group, "currency")
    )
}

fn chart(tk: &Tk, p: &State, groups: &[Value], wide: bool) -> El {
    const FOLD: usize = 4;
    let valid = groups
        .iter()
        .enumerate()
        .filter(|(_, g)| g["count"].as_u64().unwrap_or(0) > 0)
        .collect::<Vec<_>>();
    let max = valid
        .iter()
        .filter_map(|(_, g)| magnitude(g))
        .map(f32::abs)
        .fold(0., f32::max);
    let mut out = panel(tk, "rc-annual").child(
        toolbar(tk).child(heading(tk, label("annual"))).child(
            row()
                .center_y()
                .gap(tk.r(0.9))
                .child(tag(
                    tk,
                    tk.sky.text,
                    Some(&I::ARROW_LEFT),
                    label("belowMarket"),
                ))
                .child(tag(
                    tk,
                    tk.warn.text,
                    Some(&I::ARROW_RIGHT),
                    label("aboveMarket"),
                )),
        ),
    );
    let mut rows = col().w_full();
    for &(i, group) in valid
        .iter()
        .take(if p.show_all_groups { usize::MAX } else { FOLD })
    {
        let active = p.market_group == Some(i);
        let title = group_title(group);
        let coverage = tr(
            "review:payments.priced",
            &[
                ("priced", &group["priced_count"].to_string()),
                ("all", &group["count"].to_string()),
            ],
        );
        let raw = s(group, "average_premium_percent");
        let info = col()
            .gap(tk.r(0.1))
            .child(
                text(format!(
                    "{} · {}",
                    platform(s(group, "platform")),
                    side(group)
                ))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .wrap(),
            )
            .child(
                text(format!(
                    "{} · {} · {coverage}",
                    group["year"],
                    s(group, "currency")
                ))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
            );
        let mark = bar(tk, group, max);
        let value = row()
            .center_y()
            .gap(tk.r(0.4))
            .child(premium(tk, raw))
            .child(ic(
                if active { &I::CHECK } else { &I::LIST },
                tk.r(0.9),
                tk.muted_fg,
            ));
        let content = if wide {
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.6))
                .child(info.w(tk.r(16.)))
                .child(mark.w(0.).grow(1.))
                .child(value)
        } else {
            col()
                .w_full()
                .child(toolbar(tk).child(info).child(value))
                .child(mark.w_full())
        };
        rows = rows.child(
            content
                .key(format!("rc-market-{i}"))
                .py(tk.r(0.4))
                .px(tk.r(0.4))
                .role("button")
                .focusable(true)
                .label(format!("{title} · {coverage} · {}", percent(raw)))
                .help(label(if active { "clearGroup" } else { "filterGroup" }))
                .radius(tk.r(0.4))
                .fill(if active { tk.accent } else { tk.card })
                .hover(tk.row_hover)
                .on_press(move |a: &mut App| select_group(edit(a), Some(i))),
        );
    }
    out = out.child(rows);
    if valid.len() > FOLD {
        out = out.child(
            row().child(
                button(
                    tk,
                    "rc-all-groups",
                    Variant::Ghost,
                    Size::Xs,
                    Some(if p.show_all_groups {
                        &I::CHEVRON_UP
                    } else {
                        &I::CHEVRON_DOWN
                    }),
                    &label(if p.show_all_groups {
                        "lessGroups"
                    } else {
                        "allGroups"
                    }),
                    true,
                )
                .expanded(p.show_all_groups)
                .on_press(|a: &mut App| {
                    let p = edit(a);
                    p.show_all_groups = !p.show_all_groups;
                    if !p.show_all_groups {
                        select_group(p, None);
                    }
                }),
            ),
        );
    }
    out
}

fn entry(tk: &Tk, marks: AssetMarks<'_>, data: &Value, i: usize, wide: bool) -> El {
    let trade = &data["trades"][i];
    let mut actions = row().center_y().gap(tk.r(0.25));
    if trade["retract_operation"]["type"] == "p2p_retract"
        && let Some(version) = data["input_version"].as_u64()
    {
        let id = s(trade, "transaction_id").to_owned();
        let retract_id = id.clone();
        actions = actions
            .child(
                button(
                    tk,
                    format!("rc-recheck-{i}"),
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &label("addPayment"),
                    true,
                )
                .on_press(move |a: &mut App| crate::custody::open_estimate(a, &id, false, version)),
            )
            .child(
                crate::ui::button::icon_button(
                    tk,
                    format!("rc-retract-{i}"),
                    Variant::Ghost,
                    tk.r(1.8),
                    &I::UNDO_2,
                    tk.r(1.),
                    label("retract"),
                )
                .on_press(move |a: &mut App| {
                    crate::custody::open_estimate(a, &retract_id, true, version)
                }),
            );
    } else {
        actions = actions.child(premium(tk, s(trade, "premium_percent")));
    }
    let id = s(trade, "transaction_id").to_owned();
    if !id.is_empty() {
        actions = actions.child(
            crate::ui::button::icon_button(
                tk,
                format!("rc-history-open-{i}"),
                Variant::Ghost,
                tk.r(1.8),
                &I::ARROW_UP_RIGHT,
                tk.r(1.),
                label("open"),
            )
            .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details")),
        );
    }
    let title = format!("{} · {}", platform(s(trade, "platform")), side(trade));
    row_start(tk)
        .key(format!("rc-trade-{i}"))
        .py(tk.r(0.6))
        .child(trade_line(tk, marks, trade, title, actions, wide, None))
}

pub(in crate::review::payments) fn history(
    tk: &Tk,
    marks: AssetMarks<'_>,
    p: &State,
    data: &Value,
    wide: bool,
) -> El {
    let trades = arr(data, "trades");
    let annual = arr(data, "annual");
    let (mut booked, estimates) = split_rows(trades, |t| t["amount"].is_string());
    let mut out = col()
        .key("rc-payment-history")
        .w_full()
        .gap(tk.r(1.25))
        .child(
            toolbar(tk)
                .child(heading(tk, label("history")))
                .child(new_search(tk)),
        );
    if let Some(n) = data["inactive_count"].as_u64().filter(|n| *n > 0) {
        out = out.child(hint(tk, tc("review:payments.inactive", n as usize, &[])));
        if trades.is_empty() {
            return out;
        }
    }
    if trades.is_empty() {
        return out.child(hint(tk, label("noHistory")));
    }
    if !estimates.is_empty() {
        let mut open = col().w_full().child(
            row()
                .center_y()
                .gap(tk.r(0.5))
                .child(ic(&I::CLOCK, tk.r(1.), tk.warn.text))
                .child(
                    text(tc("review:payments.estimates", estimates.len(), &[]))
                        .font(tk.tbase(600.))
                        .color(tk.warn.text)
                        .role("heading")
                        .level(3),
                ),
        );
        for &i in estimates.iter().skip(p.open_page * PAGE).take(PAGE) {
            open = open.child(entry(tk, marks, data, i, wide));
        }
        out = out.child(open.children(pages(tk, p.open_page, estimates.len(), true)));
    }
    if booked.is_empty() {
        return out;
    }
    if !annual.is_empty() {
        out = out.child(chart(tk, p, annual, wide));
    }
    let mut title = toolbar(tk).child(heading(tk, label("recentTrades")));
    if let Some(group) = p.market_group.and_then(|i| annual.get(i)) {
        booked.retain(|&i| in_group(&trades[i], group));
        title = title.child(
            button(
                tk,
                "rc-clear-filter",
                Variant::Outline,
                Size::Xs,
                Some(&I::X),
                &group_title(group),
                true,
            )
            .on_press(|a: &mut App| select_group(edit(a), None)),
        );
    }
    let mut entries = col().w_full().key("rc-history-list").child(title);
    for &i in booked.iter().skip(p.page * PAGE).take(PAGE) {
        entries = entries.child(entry(tk, marks, data, i, wide));
    }
    out.child(entries.children(pager(tk, p.page, booked.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_keeps_original_trade_indices_and_only_resets_booked_page() {
        let group = json!({"year":2025,"platform":"bisq","currency":"EUR","side":"sell"});
        let trade = json!({"booking_date":"2025-03-08","platform":"bisq","currency":"EUR","side":"sell","amount":"25.00"});
        let mut trades = vec![trade.clone(); 6];
        trades[0]["amount"] = Value::Null;
        trades[1]["side"] = json!("buy");
        trades[2]["currency"] = json!("USD");
        trades[3]["booking_date"] = json!("2024-03-08");
        trades[4]["platform"] = json!("peach");
        let (mut booked, estimates) = split_rows(&trades, |t| t["amount"].is_string());
        booked.retain(|&i| in_group(&trades[i], &group));
        assert_eq!(booked, [5]);
        assert_eq!(estimates, [0]);

        let mut p = State {
            page: 4,
            open_page: 1,
            ..Default::default()
        };
        select_group(&mut p, Some(3));
        assert_eq!((p.page, p.open_page, p.market_group), (0, 1, Some(3)));
        select_group(&mut p, Some(3));
        assert_eq!(p.market_group, None);
    }

    #[test]
    fn missing_price_is_not_zero_or_a_discount() {
        let val = |v: Value| magnitude(&json!({"average_premium_percent":v}));
        assert_eq!(val(Value::Null), None);
        assert_eq!(val(json!("0.00")), Some(0.));
        assert_eq!(val(json!("-1.50")), Some(-1.5));
        assert_eq!(percent(""), "—");
        assert!(!percent("0.00").starts_with('+'));
        assert!(percent("0.05").starts_with('+'));
    }
}
