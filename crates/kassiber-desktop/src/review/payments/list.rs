//! Compact, paged statement selection and payment approval.
use super::*;
mod history;
use crate::review::{display_date, kit::checkbox};
pub(super) use history::history;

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
    platform_picker(tk, p).w_full()
}

fn platform_picker(tk: &Tk, p: &State) -> El {
    let choice = p.platform.unwrap_or("unknown");
    let mut group = row()
        .key("rc-platforms")
        .min_w(0.)
        .shrink()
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
    pages(tk, page, n, false)
}

fn pages(tk: &Tk, page: usize, n: usize, open: bool) -> Option<El> {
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
            if open {
                format!("{key}-open")
            } else {
                key.to_owned()
            },
            Variant::Ghost,
            Size::Xs,
            Some(icon),
            &label(title),
            to.is_some(),
        )
        .on_press(move |a: &mut App| {
            if let Some(to) = to {
                let p = edit(a);
                if open {
                    p.open_page = to;
                } else if let Some(plan) = p.plan.as_mut() {
                    plan.page = to;
                } else {
                    p.page = to;
                }
            }
        })
    };
    Some(
        toolbar(tk)
            .key(if open { "rc-pages-open" } else { "rc-pages" })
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
    // At the display limit a competing payment may be outside this preview.
    // Require an explicit selection even if the visible rows look unique.
    p.checked = if p.incomplete {
        BTreeSet::new()
    } else {
        choices(data)
    };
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

fn side(v: &Value) -> String {
    label(if s(v, "side") == "sell" {
        "sale"
    } else {
        "purchase"
    })
}

pub(super) fn recheck(a: &mut App, trade: &Value, version: u64) {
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
    p.revisit = Some((id, version));
}

// Keep the daemon's original indices through grouping and pagination. All
// selection, drill-down and undo actions address the original response.
fn split_rows(rows: &[Value], main: impl Fn(&Value) -> bool) -> (Vec<usize>, Vec<usize>) {
    (0..rows.len()).partition(|&i| main(&rows[i]))
}

fn caption(tk: &Tk, title: String, date: &str) -> El {
    col()
        .gap(tk.r(0.1))
        .child(text(title).font(tk.tsm(600.)).color(tk.fg).wrap())
        .child(
            text(display_date(date))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        )
}

// Compare the core's two quotes directly. The booking proposal deliberately
// does not carry an implied rate, so don't reconstruct it from rounded text.
fn rates(movement: &Value) -> Option<(&str, &str)> {
    let rate = s(movement, "implied_rate");
    let market = s(&movement["benchmark"], "rate");
    (!rate.is_empty() && !market.is_empty()).then_some((rate, market))
}

fn exchange(tk: &Tk, marks: AssetMarks<'_>, trade: &Value, quotes: Option<(&str, &str)>) -> El {
    let currency = s(trade, "currency");
    let fiat = if let Some(v) = trade["amount"].as_str() {
        format!("{} {currency}", number(v.trim_start_matches('-')))
    } else if let Some(v) = trade["estimated_market_value"].as_str() {
        format!("≈ {} {currency}", number(v))
    } else {
        "—".into()
    };
    let quote = |key: &str, rate: &str| {
        let line = tr(key, &[("rate", &number(rate)), ("currency", currency)]);
        text(line.clone())
            .font(c::tnum(tk.t2xs(400.)))
            .color(tk.muted_fg)
            .min_w(0.)
            .truncate()
            .help_when_truncated(line)
            .on_reveal()
    };
    let leg = |mark, amount, note| {
        PairSize::List.leg(
            tk,
            marks.icon(tk, mark, role::RAIL),
            None,
            amount,
            false,
            note,
        )
    };
    payment_flow(
        tk,
        PairSize::List,
        s(trade, "side") == "buy",
        leg(
            AssetMark::Fiat,
            fiat,
            quotes.map(|(rate, _)| quote("review:payments.tradeRate", rate)),
        ),
        leg(
            AssetMark::crypto(s(trade, "asset"), s(trade, "rail")),
            amount(trade, "principal_msat"),
            quotes.map(|(_, market)| quote("review:payments.spotRate", market)),
        ),
        true,
    )
}

fn percent(raw: &str) -> String {
    if raw.is_empty() {
        return "—".into();
    }
    let plus = !raw.starts_with(['-', '+']) && nonzero(raw);
    format!("{}{} %", if plus { "+" } else { "" }, number(raw))
}

fn nonzero(raw: &str) -> bool {
    raw.bytes().any(|b| matches!(b, b'1'..=b'9'))
}

fn comparison(tk: &Tk, raw: &str) -> El {
    let mut value = col().gap(tk.r(0.1)).child(premium(tk, raw));
    if nonzero(raw) {
        let key = if raw.starts_with('-') {
            "belowMarket"
        } else {
            "aboveMarket"
        };
        value = value.child(
            row()
                .justify_end()
                .child(text(label(key)).font(tk.txs(400.)).color(tk.muted_fg)),
        );
    }
    value
}

fn premium(tk: &Tk, raw: &str) -> El {
    row().min_w(tk.r(5.)).justify_end().child(
        text(percent(raw))
            .font(c::tnum(tk.tsm(500.)))
            .color(tk.fg)
            .help(label("premiumLabel")),
    )
}

pub(super) fn trade_line(
    tk: &Tk,
    marks: AssetMarks<'_>,
    trade: &Value,
    title: String,
    tail: El,
    wide: bool,
    quotes: Option<(&str, &str)>,
) -> El {
    let info = caption(tk, title, s(trade, "booking_date"));
    pairing::line(
        tk,
        if wide { info.w(tk.r(10.5)) } else { info },
        exchange(tk, marks, trade, quotes),
        tail,
        wide,
    )
}

pub(super) fn trade_title(trade: &Value, platform_id: &str) -> String {
    if matches!(platform_id, "" | "unknown") {
        side(trade)
    } else {
        format!("{} · {}", platform(platform_id), side(trade))
    }
}

pub(super) fn preview_row(
    tk: &Tk,
    marks: AssetMarks<'_>,
    trade: &Value,
    platform_id: &str,
    wide: bool,
    details: El,
) -> El {
    let tail = if trade["amount"].is_string() {
        comparison(tk, s(trade, "premium_percent"))
    } else {
        text(label("estimateOnly"))
            .font(tk.tsm(500.))
            .color(tk.warn.text)
    };
    col()
        .w_full()
        .gap(tk.r(0.4))
        .py(tk.r(0.6))
        .border_sides([0., 0., 1., 0.], tk.border)
        .child(row().w_full().child(trade_line(
            tk,
            marks,
            trade,
            trade_title(trade, platform_id),
            tail,
            wide,
            None,
        )))
        .child(details)
}

fn matched(
    tk: &Tk,
    marks: AssetMarks<'_>,
    p: &State,
    matches: &[usize],
    rows: &[Value],
    wide: bool,
) -> El {
    let n = p.checked.len();
    let all = n == matches.len();
    let left = row()
        .center_y()
        .gap(tk.r(0.65))
        .child(
            checkbox(
                tk,
                "rc-select-all",
                all,
                true,
                label(if all { "deselectAll" } else { "selectAll" }),
            )
            .on_press(|a: &mut App| toggle(a, None)),
        )
        .child(heading(
            tk,
            tc("review:payments.matches", matches.len(), &[]),
        ));
    let mut top = toolbar(tk).child(left);
    if n > 0 && !p.show_platforms {
        top = top.child(platform_picker(tk, p));
    }
    top = top.child(
        crate::ui::button::button_trailing(
            tk,
            "rc-batch-review",
            Variant::Default,
            Size::Sm,
            None,
            &tr("review:payments.previewSelected", &[("n", &n.to_string())]),
            &I::ARROW_RIGHT,
            n > 0,
        )
        .on_press(|a: &mut App| booking::prepare(a, booking::Choice::Batch)),
    );
    let mut content = col().w_full().key("rc-batch").gap(tk.r(0.75)).child(top);
    if n > 0 && p.show_platforms {
        content = content.child(platforms(tk, p));
    }
    let mut list = col().w_full();
    for &i in matches.iter().skip(p.page * PAGE).take(PAGE) {
        let trade = &rows[i]["movement"]["operation"]["trade"];
        let name = line_label(&p.lines.as_ref().unwrap()[i]);
        let checked = p.checked.contains(&i);
        let inspect = crate::ui::button::icon_button(
            tk,
            format!("rc-inspect-{i}"),
            Variant::Ghost,
            tk.r(1.8),
            &I::CHEVRON_RIGHT,
            tk.r(1.),
            name.clone(),
        )
        .on_press(move |a: &mut App| compare_line(a, i));
        list = list.child(
            row_start(tk)
                .key(format!("rc-payment-row-{i}"))
                .reveal_group()
                .hover(tk.row_hover)
                .py(tk.r(0.6))
                .child(
                    checkbox(tk, format!("rc-check-{i}"), checked, true, name)
                        .on_press(move |a: &mut App| toggle(a, Some(i))),
                )
                .child(trade_line(
                    tk,
                    marks,
                    trade,
                    trade_title(trade, p.platform.unwrap_or("unknown")),
                    comparison(tk, s(trade, "premium_percent")),
                    wide,
                    rates(&rows[i]["movement"]),
                ))
                .child(inspect.reveal_hint()),
        );
    }
    content
        .child(list)
        .children(pager(tk, p.page, matches.len()))
}

pub(super) fn batch(tk: &Tk, marks: AssetMarks<'_>, p: &State, data: &Value, wide: bool) -> El {
    let rows = arr(data, "results");
    let (matches, open) = split_rows(rows, eligible);
    let mut out = col().w_full().gap(tk.r(1.25));
    if p.incomplete {
        out = out.child(hint(tk, t("review:checks.reviewLimit")));
    }
    if !matches.is_empty() {
        out = out.child(matched(tk, marks, p, &matches, rows, wide));
    }
    if !open.is_empty() {
        let mut list = col().w_full().key("rc-unmatched").child(heading(
            tk,
            tc("review:payments.openLines", open.len(), &[]),
        ));
        for &i in open.iter().skip(p.open_page * PAGE).take(PAGE) {
            let l = &p.lines.as_ref().unwrap()[i];
            let (glyph, ink, status) = match s(&rows[i], "status") {
                "ambiguous" => (&I::SPLIT, tk.warn.text, "ambiguous"),
                "none" => (&I::CIRCLE_DASHED, tk.muted_fg, "none"),
                _ => (&I::CIRCLE_HELP, tk.muted_fg, "unavailable"),
            };
            let name = format!("{} · {}", line_label(l), label(status));
            list = list.child(
                row_start(tk)
                    .key(format!("rc-inspect-{i}"))
                    .py(tk.r(0.65))
                    .role("button")
                    .focusable(true)
                    .label(name)
                    .reveal_group()
                    .hover(tk.row_hover)
                    .focus_highlight(tk.row_hover)
                    .child(ic(glyph, tk.r(1.15), ink))
                    .child(hint(tk, display_date(&l.booking)).min_w(tk.r(9.)))
                    .child(total(tk, &l.amount, &l.currency))
                    .child(rune::el().grow(1.))
                    .child(text(label(status)).font(tk.tsm(500.)).color(ink).wrap())
                    .child(
                        ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg)
                            .reveal_hint()
                            .group_color(tk.sky.text),
                    )
                    .on_press(move |a: &mut App| compare_line(a, i)),
            );
        }
        out = out.child(list.children(pages(tk, p.open_page, open.len(), true)));
    }
    out.child(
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

#[cfg(test)]
#[test]
fn rate_comparison_needs_both_local_quotes() {
    let mut m = json!({"implied_rate":"42000.001","benchmark":{"rate":"42420.123"}});
    assert_eq!(rates(&m), Some(("42000.001", "42420.123")));
    m["implied_rate"] = Value::Null;
    assert_eq!(rates(&m), None);
    m["implied_rate"] = json!("42000");
    m["benchmark"] = Value::Null;
    assert_eq!(rates(&m), None);
}

#[cfg(test)]
#[test]
fn grouped_pages_keep_statement_indices_and_batch_selection() {
    let (_, sample) = sample_batch();
    let rows = arr(&sample, "results")
        .iter()
        .cycle()
        .take(LIMIT)
        .cloned()
        .collect::<Vec<_>>();
    let batch = json!({"results":rows});
    let (matches, open) = split_rows(arr(&batch, "results"), eligible);
    assert_eq!(matches[PAGE], 18);
    assert_eq!(open[PAGE], 37);
    assert_eq!(
        matches.iter().copied().collect::<BTreeSet<_>>(),
        choices(&batch)
    );
    assert_eq!(matches.len() + open.len(), LIMIT);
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
