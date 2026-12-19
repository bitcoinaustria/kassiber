//! Compact, paged statement selection and read-only confirmed trade history.
use super::*;
use crate::review::{display_date, kit::checkbox};

pub(super) const PAGE: usize = 12;
const PLATFORMS: [&str; 7] = [
    "unknown", "cash", "peach", "robosats", "hodlhodl", "bisq", "other",
];

fn platform(id: &str) -> String {
    label(&format!(
        "platforms.{}",
        if PLATFORMS.contains(&id) {
            id
        } else {
            "unknown"
        }
    ))
}

pub(super) fn platforms(tk: &Tk, p: &State) -> El {
    let choice = p.platform.unwrap_or("unknown");
    let mut group = row()
        .key("rc-platforms")
        .w_full()
        .center_y()
        .flex_wrap()
        .gap(tk.r(0.35))
        .child(hint(tk, label("platform")));
    if !p.show_platforms {
        return group.child(
            crate::ui::button::button_trailing(
                tk,
                "rc-platform",
                Variant::Outline,
                Size::Xs,
                None,
                &platform(choice),
                &I::CHEVRON_DOWN,
                true,
            )
            .expanded(false)
            .on_press(|a: &mut App| edit(a).show_platforms = true),
        );
    }
    for id in PLATFORMS {
        group = group.child(
            button(
                tk,
                format!("rc-platform-{id}"),
                Variant::Ghost,
                Size::Xs,
                (choice == id).then_some(&I::CHECK),
                &platform(id),
                true,
            )
            .on_press(move |a: &mut App| {
                let p = edit(a);
                p.platform = Some(id);
                p.show_platforms = false;
            }),
        );
    }
    group
}

pub(super) fn pager(tk: &Tk, page: usize, n: usize) -> Option<El> {
    if n <= PAGE {
        return None;
    }
    let pages = n.div_ceil(PAGE);
    let nav = |next: bool| {
        let (key, title, icon, to) = if next {
            (
                "rc-next",
                "nextPage",
                &I::CHEVRON_RIGHT,
                (page + 1 < pages).then_some(page + 1),
            )
        } else {
            ("rc-prev", "prevPage", &I::CHEVRON_LEFT, page.checked_sub(1))
        };
        button(
            tk,
            key,
            Variant::Ghost,
            Size::Xs,
            Some(icon),
            &label(title),
            to.is_some(),
        )
        .on_press(move |a: &mut App| {
            if let Some(to) = to {
                let p = edit(a);
                if let Some(plan) = p.plan.as_mut() {
                    plan.page = to;
                } else {
                    p.page = to;
                }
            }
        })
    };
    Some(
        toolbar(tk)
            .key("rc-pages")
            .child(nav(false))
            .child(hint(tk, format!("{} / {}", page + 1, pages)))
            .child(nav(true)),
    )
}

pub(super) fn toolbar(tk: &Tk) -> El {
    row()
        .w_full()
        .flex_wrap()
        .justify_between()
        .center_y()
        .gap(tk.r(0.5))
}

pub(super) fn heading(tk: &Tk, title: String) -> El {
    text(title)
        .font(tk.tlg(600.))
        .color(tk.fg)
        .role("heading")
        .level(2)
        .wrap()
}

pub(super) fn panel(tk: &Tk, key: &str) -> El {
    surface(tk)
        .key(key.to_owned())
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(0.75))
}

fn row_start(tk: &Tk) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.65))
        .flex_wrap()
        .py(tk.r(0.375))
        .border_sides([0., 0., 1., 0.], tk.border)
}

fn total(tk: &Tk, value: &str, currency: &str) -> El {
    text(format!("{} {currency}", number(value)))
        .font(c::tnum(tk.tsm(600.)))
        .color(tk.fg)
        .wrap()
}

pub(super) fn eligible(v: &Value) -> bool {
    v["status"] == "unique"
        && v["movement"]["candidate"] == true
        && v["movement"]["operation"]["type"] == "p2p_trade"
}

fn choices(batch: &Value) -> BTreeSet<usize> {
    arr(batch, "results")
        .iter()
        .enumerate()
        .filter(|(_, r)| eligible(r))
        .map(|(i, _)| i)
        .collect()
}

pub(super) fn receive(p: &mut State, data: &Value) {
    let rows = arr(data, "results");
    if rows.is_empty()
        || rows.len() > LIMIT
        || !data["input_version"].is_u64()
        || data["advisory_only"] != true
        || p.lines.as_ref().is_none_or(|ls| ls.len() != rows.len())
        || rows
            .iter()
            .enumerate()
            .any(|(i, r)| r["index"].as_u64() != Some(i as u64))
    {
        p.error = Some("batchError");
        return;
    }
    p.checked = choices(data);
    p.batch = Some(data.clone());
}

pub(super) fn toggle(a: &mut App, index: Option<usize>) {
    let Some(p) = current(a).filter(|p| p.plan.is_none() && p.pending.is_none()) else {
        return;
    };
    let Some(batch) = p.batch.as_ref() else {
        return;
    };
    if let Some(i) = index {
        if arr(batch, "results").get(i).is_some_and(eligible) {
            let checked = &mut edit(a).checked;
            if !checked.remove(&i) {
                checked.insert(i);
            }
        }
    } else {
        let all = choices(batch);
        edit(a).checked = if all == p.checked {
            BTreeSet::new()
        } else {
            all
        };
    }
}

fn line_label(l: &Line) -> String {
    tr(
        "review:payments.line",
        &[
            ("index", &l.index),
            ("date", &display_date(&l.booking)),
            ("amount", &number(&l.amount)),
            ("currency", &l.currency),
        ],
    )
}

fn details(tk: &Tk, m: &Value) -> El {
    let mut row = row().center_y().flex_wrap().gap(tk.r(0.65)).child(
        text(amount(m, "principal_msat"))
            .font(c::tnum(tk.tsm(500.)))
            .color(tk.fg)
            .wrap(),
    );
    if let Some(percent) = m["premium_percent"].as_str() {
        row = row.child(hint(tk, format!("{} %", number(percent))).help(label("premiumLabel")));
    }
    row
}

fn new_search(tk: &Tk) -> El {
    button(
        tk,
        "rc-new",
        Variant::Ghost,
        Size::Sm,
        Some(&I::CHEVRON_LEFT),
        &label("new"),
        true,
    )
    .on_press(|a: &mut App| choose(a, Source::Manual))
}

pub(super) fn batch(tk: &Tk, p: &State, data: &Value) -> El {
    let rows = arr(data, "results");
    let lines = p.lines.as_deref().unwrap_or_default();
    let eligible_count = rows.iter().filter(|v| eligible(v)).count();
    let n = p.checked.len();
    let all = n == eligible_count;
    let mut left = row().center_y().gap(tk.r(0.65));
    if eligible_count > 0 {
        left = left.child(
            checkbox(
                tk,
                "rc-select-all",
                all,
                true,
                label(if all { "deselectAll" } else { "selectAll" }),
            )
            .on_press(|a: &mut App| toggle(a, None)),
        );
    }
    left = left.child(heading(
        tk,
        tr(
            "review:payments.checked",
            &[("n", &n.to_string()), ("total", &rows.len().to_string())],
        ),
    ));
    let mut top = toolbar(tk).child(left);
    if eligible_count > 0 {
        top = top.child(
            button(
                tk,
                "rc-batch-review",
                Variant::Default,
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &t("review:checks.previewSelection"),
                n > 0,
            )
            .on_press(|a: &mut App| booking::prepare(a, booking::Choice::Batch)),
        );
    }
    let mut list = col().w_full();
    for (i, (l, r)) in lines
        .iter()
        .zip(rows)
        .enumerate()
        .skip(p.page * PAGE)
        .take(PAGE)
    {
        let name = line_label(l);
        let mut line = row_start(tk).key(format!("rc-payment-row-{i}"));
        line = line.child(if eligible(r) {
            checkbox(
                tk,
                format!("rc-check-{i}"),
                p.checked.contains(&i),
                true,
                name.clone(),
            )
            .on_press(move |a: &mut App| toggle(a, Some(i)))
        } else {
            rune::el().w(tk.r(1.)).a11y_hidden()
        });
        line = line
            .child(hint(tk, display_date(&l.booking)).min_w(tk.r(7.5)))
            .child(total(tk, &l.amount, &l.currency))
            .child(rune::el().grow(1.));
        if eligible(r) {
            line = line.child(details(tk, &r["movement"]));
        } else {
            line = line.child(hint(
                tk,
                label(match s(r, "status") {
                    "ambiguous" => "ambiguous",
                    "none" => "none",
                    _ => "unavailable",
                }),
            ));
        }
        let inspect = crate::ui::button::icon_button(
            tk,
            format!("rc-inspect-{i}"),
            Variant::Ghost,
            tk.r(1.8),
            &I::CHEVRON_RIGHT,
            tk.r(1.),
            name,
        )
        .on_press(move |a: &mut App| compare_line(a, i));
        list = list.child(line.child(inspect));
    }
    let mut content = panel(tk, "rc-batch").child(top);
    if n > 0 {
        content = content.child(platforms(tk, p));
    }
    if rows.len() == LIMIT {
        content = content.child(hint(tk, t("review:checks.lineLimit")));
    }
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(content.child(list).children(pager(tk, p.page, rows.len())))
        .child(
            toolbar(tk).child(new_search(tk)).child(
                crate::ui::button::icon_button(
                    tk,
                    "rc-refresh",
                    Variant::Ghost,
                    tk.r(2.),
                    &I::REFRESH_CW,
                    tk.r(1.),
                    label("compareAll"),
                )
                .on_press(compare_all),
            ),
        )
}

pub(super) fn history_button(tk: &Tk) -> El {
    button(
        tk,
        "rc-history",
        Variant::Ghost,
        Size::Sm,
        Some(&I::CHART_COLUMN),
        &label("history"),
        true,
    )
    .on_press(|a: &mut App| {
        if current(a).is_some_and(ready) {
            reset(a, Source::Manual);
            request(a, COMPARE, json!({"history":true}), HISTORY);
        }
    })
}

fn side(v: &Value) -> String {
    label(if s(v, "side") == "sell" {
        "sale"
    } else {
        "purchase"
    })
}

pub(super) fn history_row(tk: &Tk, trade: &Value, platform_id: &str) -> El {
    let mut line = row_start(tk)
        .child(hint(tk, display_date(s(trade, "booking_date"))))
        .child(hint(
            tk,
            format!("{} · {}", platform(platform_id), side(trade)),
        ));
    if let Some(amount) = trade["amount"].as_str() {
        line = line.child(total(tk, amount, s(trade, "currency")));
    } else {
        let mark = trade["estimated_market_value"]
            .as_str()
            .map(|n| format!("≈ {} {}", number(n), s(trade, "currency")))
            .unwrap_or_else(|| "—".into());
        line = line.child(hint(tk, format!("{} · {mark}", label("estimateOnly"))));
    }
    if !s(trade, "principal_msat").is_empty() {
        line = line.child(hint(tk, amount(trade, "principal_msat")));
    }
    if let Some(premium) = trade["premium_percent"].as_str() {
        line = line.child(hint(tk, format!("{} %", number(premium))).help(label("premiumLabel")));
    }
    line
}

pub(super) fn recheck(a: &mut App, i: usize) {
    let Some(trade) = current(a)
        .and_then(|p| p.history.as_ref())
        .and_then(|h| arr(h, "trades").get(i))
    else {
        return;
    };
    let date = TextEdit::new(s(trade, "booking_date"));
    let currency = TextEdit::new(s(trade, "currency"));
    let platform = PLATFORMS
        .iter()
        .copied()
        .find(|code| *code == s(trade, "platform"));
    let id = s(trade, "transaction_id").to_owned();
    choose(a, Source::Manual);
    let p = edit(a);
    p.booking = date;
    p.currency = currency;
    p.platform = platform;
    p.revisit = Some(id);
}

pub(super) fn history(tk: &Tk, p: &State, data: &Value) -> El {
    let trades = arr(data, "trades");
    let annual = arr(data, "annual");
    let mut out = col()
        .key("rc-payment-history")
        .w_full()
        .gap(tk.r(0.9))
        .child(
            toolbar(tk)
                .child(heading(tk, label("history")))
                .child(new_search(tk)),
        );
    if let Some(n) = data["inactive_count"].as_u64().filter(|n| *n > 0) {
        out = out.child(hint(tk, tc("review:payments.inactive", n as usize, &[])));
        if trades.is_empty() && annual.is_empty() {
            return out;
        }
    }
    if trades.is_empty() && annual.is_empty() {
        return out.child(hint(tk, label("noHistory")));
    }
    if !annual.is_empty() {
        let mut summary = col().w_full();
        for group in annual {
            let value = group["average_premium_percent"]
                .as_str()
                .map_or_else(|| "—".into(), |v| format!("{} %", number(v)));
            let mut coverage = Vec::new();
            if group["count"] != 0 {
                coverage.push(tr(
                    "review:payments.priced",
                    &[
                        ("priced", &group["priced_count"].to_string()),
                        ("all", &group["count"].to_string()),
                    ],
                ));
            }
            if let Some(n) = group["estimate_count"].as_u64().filter(|n| *n > 0) {
                coverage.push(tc("review:payments.estimates", n as usize, &[]));
            }
            summary = summary.child(
                row_start(tk)
                    .child(
                        text(format!(
                            "{} · {}",
                            group["year"],
                            platform(s(group, "platform"))
                        ))
                        .font(tk.tsm(600.))
                        .color(tk.fg)
                        .wrap(),
                    )
                    .child(hint(
                        tk,
                        format!("{} · {}", side(group), s(group, "currency")),
                    ))
                    .child(hint(tk, coverage.join(" · ")))
                    .child(rune::el().grow(1.))
                    .child(text(value).font(c::tnum(tk.tsm(600.))).color(tk.fg)),
            );
        }
        out = out.child(
            panel(tk, "rc-annual")
                .child(heading(tk, label("annual")))
                .child(summary),
        );
    }
    let mut entries = col().w_full();
    for (i, trade) in trades.iter().enumerate().skip(p.page * PAGE).take(PAGE) {
        let line = history_row(tk, trade, s(trade, "platform"))
            .key(format!("rc-trade-{i}"))
            .child(rune::el().grow(1.));
        let mut actions = row().center_y().gap(tk.r(0.25));
        if trade["retract_operation"]["type"] == "p2p_retract" {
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
                    .on_press(move |a: &mut App| recheck(a, i)),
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
                    .on_press(move |a: &mut App| booking::prepare(a, booking::Choice::Retract(i))),
                );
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
        entries = entries.child(line.child(actions));
    }
    out.child(
        panel(tk, "rc-history-list")
            .child(heading(tk, label("recentTrades")))
            .child(entries)
            .children(pager(tk, p.page, trades.len())),
    )
}
