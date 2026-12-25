//! How a gain came about: what a payment brought and what those coins had cost, each figure
//! opening to where it comes from. The transaction's Tax tab opens them in its own rows
//! ([`proceeds`], [`cost`]); `/reports?result=<reference>` shows them with every exact digit.

use rune::{Color, El, col, row, text};
use serde_json::Value;

use super::model;
use crate::app::{App, Load};
use crate::format;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{self as w, Size, Variant};
use crate::ui::ic;

/// Up to this many acquisitions are listed; more are grouped by month.
const LISTED: usize = 8;
/// Lines a list shows, and adds per press.
const PAGE: usize = 50;

/// Where a view keeps what is open: a node's name, once per step it was opened.
#[derive(Clone, Copy)]
pub struct Pane<'a> {
    pub tk: &'a Tk,
    pub open: &'a [String],
    pub store: fn(&mut App) -> Option<&mut Vec<String>>,
}

impl Pane<'_> {
    pub fn is_open(&self, node: &str) -> bool {
        self.open.iter().any(|n| n == node)
    }

    fn steps(&self, node: &str) -> usize {
        self.open.iter().filter(|n| *n == node).count()
    }

    /// `head` as the disclosure of `node`.
    fn toggle(&self, head: El, node: &str, label: String) -> El {
        let (store, name) = (self.store, node.to_owned());
        head.key(format!("rep-explain-{node}"))
            .role("button")
            .label(label)
            .expanded(self.is_open(node))
            .focusable(true)
            .hover(self.tk.muted.alpha(0.4))
            .on_press(move |a: &mut App| {
                if let Some(open) = store(a) {
                    toggle_node(open, &name);
                }
            })
    }
}

pub fn toggle_node(open: &mut Vec<String>, node: &str) {
    match open.iter().position(|n| n == node) {
        Some(i) => {
            open.remove(i);
        }
        None => open.push(node.to_owned()),
    }
}

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn number(v: &Value) -> f64 {
    s(v).parse().unwrap_or(f64::NAN)
}

fn msat(v: &Value) -> i128 {
    s(v).parse().unwrap_or(0)
}

fn money(v: &Value, cur: &str) -> String {
    format::fiat(number(v), cur)
}

fn btc(msat: i128, asset: &str) -> String {
    crate::custody::components::model::format_custody_msat(msat, asset)
}

fn para(tk: &Tk, v: String, muted: bool) -> El {
    text(v)
        .font(tk.tsm(400.0))
        .color(if muted { tk.muted_fg } else { tk.fg })
        .wrap()
        .w_full()
}

fn note(tk: &Tk, v: String) -> El {
    text(v)
        .font(tk.txs(400.0))
        .color(tk.muted_fg)
        .wrap()
        .w_full()
}

fn figure(tk: &Tk, v: String, ink: Color) -> El {
    text(v)
        .font(tk.txs(400.0).features("'tnum' 1"))
        .color(ink)
        .truncate()
}

pub fn chevron(tk: &Tk, open: bool) -> El {
    ic(
        if open {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_RIGHT
        },
        tk.r(0.875),
        tk.muted_fg,
    )
}

/// A gain with its sign and tone. What rounds to nothing is neither a gain nor a loss.
pub fn gain(tk: &Tk, n: f64, cur: &str) -> (String, Color) {
    if !n.is_finite() {
        return (format::fiat(n, cur), tk.muted_fg);
    }
    if format::fiat(n.abs(), cur) == format::fiat(0.0, cur) {
        return (format::fiat(0.0, cur), tk.fg);
    }
    (
        format::signed_fiat(n, cur),
        if n > 0.0 {
            tk.good.text
        } else {
            tk.destructive
        },
    )
}

/// A figure with every digit the engine keeps, in the UI language's format.
fn exact(v: &Value) -> String {
    let v = s(v);
    match v.strip_prefix('-') {
        Some(rest) => format!(
            "\u{2212}{}",
            crate::review::model::format_exact_decimal(rest)
        ),
        None => crate::review::model::format_exact_decimal(&v),
    }
}

fn equation(v: &Value, cur: &str) -> String {
    format!(
        "{} \u{2212} {} = {} {cur}",
        exact(&v["proceeds_exact"]),
        exact(&v["cost_basis_exact"]),
        exact(&v["gain_loss_exact"])
    )
}

fn day(src: &Value) -> Option<format::Day> {
    format::Day::parse(src["occurred_at"].as_str()?)
}

fn day_text(src: &Value) -> String {
    day(src).map_or_else(|| "—".into(), format::Day::long_ui)
}

/// Why this answer has no calculation to show, or None when it has one.
pub fn missing(d: &Value) -> Option<String> {
    let status = d["status"].as_str().unwrap_or("");
    (status != "available" || !d["calculation"].is_object()).then(|| {
        t(if status == "engine_detail_mismatch" {
            "journals:explanation.mismatch"
        } else {
            "journals:explanation.unavailable"
        })
    })
}

/// `amount × price` when that is the total to the cent, else only the price: a rounded or
/// fee-bearing product must not pass for the calculation.
fn product(amounts: &[i128], price: f64, total: f64, asset: &str, cur: &str) -> String {
    let shown = format::fiat(price, cur);
    amounts
        .iter()
        .find(|&&a| a > 0 && (a as f64 / 1e11 * price - total).abs() < 0.01)
        .map_or_else(
            || format!("{shown} / {asset}"),
            |&a| format!("{} × {shown}", btc(a, asset)),
        )
}

/// What the payment brought: its amount at the price of that day, and where the price is from.
pub fn proceeds(p: &Pane, d: &Value) -> El {
    let tk = p.tk;
    let cur = s(&d["currency"]);
    let fragments = list(&d["calculation"]["fragments"]);
    let mut out = col().w_full().gap(tk.r(0.25));
    let Some(event) = fragments.first().map(|f| &f["event"]) else {
        return out;
    };
    let asset = event["asset"].as_str().unwrap_or("BTC");
    let whole = quantity(d);
    let fee = msat(&event["crypto_fee_msat_exact"]);
    if !event["spot_price_exact"].is_null() {
        out = out.child(para(
            tk,
            product(
                &[whole, whole - fee],
                number(&event["spot_price_exact"]),
                number(&d["totals"]["proceeds_exact"]),
                asset,
                &cur,
            ),
            false,
        ));
    }
    let origin = [day_text(event), price_origin(&event["pricing"])]
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    out.child(note(tk, origin))
}

/// The coins the event took from the pool, fee included.
fn quantity(d: &Value) -> i128 {
    let total = msat(&d["totals"]["quantity_msat"]);
    if total != 0 {
        return total;
    }
    list(&d["calculation"]["fragments"])
        .iter()
        .map(|f| msat(&f["quantity_msat_exact"]))
        .sum()
}

/// Where a price came from, in words: the kind, then the source.
fn price_origin(pricing: &Value) -> String {
    let kind = s(&pricing["pricing_source_kind"]);
    let provider = s(&pricing["pricing_provider"]);
    [
        (!kind.is_empty()).then(|| crate::txdetail::draft::source_kind_label(&kind)),
        (!provider.is_empty()).then(|| crate::transactions::model::provider_label(&provider)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// The one unit cost every part was given, when a pool's average set it.
fn average(fragments: &[Value]) -> Option<f64> {
    let first = number(&fragments.first()?["unit_basis_override_exact"]);
    fragments
        .iter()
        .all(|f| (number(&f["unit_basis_override_exact"]) - first).abs() < 0.005)
        .then_some(first)
}

/// What the coins had cost: the average or each acquisition's own cost, and the acquisitions.
/// `prefix` keeps its folds apart from another calculation's on the same page.
pub fn cost(p: &Pane, d: &Value, prefix: &str) -> El {
    let tk = p.tk;
    let cur = s(&d["currency"]);
    let calc = &d["calculation"];
    let fragments = list(&calc["fragments"]);
    let mut out = col().w_full().gap(tk.r(0.25));
    let Some(event) = fragments.first().map(|f| &f["event"]) else {
        return out;
    };
    let asset = event["asset"].as_str().unwrap_or("BTC");
    let fee = msat(&event["crypto_fee_msat_exact"]);
    if let Some(average) = average(fragments) {
        out = out
            .child(para(
                tk,
                product(
                    &[quantity(d)],
                    average,
                    number(&d["totals"]["cost_basis_exact"]),
                    asset,
                    &cur,
                ),
                false,
            ))
            .child(note(tk, t("journals:explanation.poolNote")));
    }
    if fee > 0 {
        out = out.child(note(
            tk,
            tr(
                "journals:explanation.withFee",
                &[("amount", &btc(fee, asset))],
            ),
        ));
    }
    out.child(acquisitions(p, calc, &cur, prefix).mt(tk.r(0.5)))
}

/// The acquisitions behind a calculation: every one while they are few, by month when many.
fn acquisitions(p: &Pane, calc: &Value, cur: &str, prefix: &str) -> El {
    let tk = p.tk;
    let fragments = list(&calc["fragments"]);
    let pooled = average(fragments).is_some();
    let mut lots: Vec<&Value> = fragments.iter().collect();
    // The engine's order within a day stays.
    lots.sort_by(|a, b| {
        let at = |f: &Value| f["lot"]["occurred_at"].as_str().unwrap_or("").to_owned();
        at(a).cmp(&at(b))
    });
    let mut out = col()
        .w_full()
        .child(note(tk, tc("journals:explanation.from", lots.len(), &[])).pb(tk.r(0.25)));
    if lots.len() <= LISTED {
        for (n, f) in lots.into_iter().enumerate() {
            out = out.child(lot_line(p, f, cur, pooled, &format!("{prefix}{n}"), false));
        }
        return out;
    }
    let mut months: Vec<((i32, u32), Vec<&Value>)> = vec![];
    for f in lots {
        let key = day(&f["lot"]).map_or((0, 0), |d| (d.y, d.m));
        match months.last_mut() {
            Some((last, items)) if *last == key => items.push(f),
            _ => months.push((key, vec![f])),
        }
    }
    let shown = PAGE * (1 + p.steps(&format!("{prefix}more")));
    let left = months.len().saturating_sub(shown);
    for ((y, m), items) in months.into_iter().take(shown) {
        let node = format!("{prefix}{y}-{m:02}");
        let title = if y == 0 {
            t("journals:explanation.missingSource")
        } else {
            format!("{} {y}", format::long_month_ui(m))
        };
        let asset = items[0]["event"]["asset"].as_str().unwrap_or("BTC");
        let amount = btc(
            items.iter().map(|f| msat(&f["quantity_msat_exact"])).sum(),
            asset,
        );
        let count = tc("journals:explanation.acquisitions", items.len(), &[]);
        let spent = items.iter().map(|f| number(&f["cost_basis_exact"])).sum();
        let open = p.is_open(&node);
        let head = line(
            tk,
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(chevron(tk, open))
                .child(figure(tk, title.clone(), tk.fg)),
            amount.clone(),
            if pooled {
                (count.clone(), tk.muted_fg)
            } else {
                (format::fiat(spent, cur), tk.fg)
            },
        );
        out = out.child(p.toggle(head, &node, format!("{title} · {count} · {amount}")));
        if open {
            let more = format!("{node}-more");
            let shown = PAGE * (1 + p.steps(&more));
            for (n, f) in items.iter().take(shown).enumerate() {
                out = out.child(lot_line(p, f, cur, pooled, &format!("{node}-{n}"), true));
            }
            out = out.children(show_more(p, &more, items.len().saturating_sub(shown)));
        }
    }
    out.children(show_more(p, &format!("{prefix}more"), left))
}

fn show_more(p: &Pane, node: &str, left: usize) -> Option<El> {
    if left == 0 {
        return None;
    }
    let (store, name) = (p.store, node.to_owned());
    Some(
        row().child(
            w::button(
                p.tk,
                format!("rep-explain-{node}"),
                Variant::Link,
                Size::Xs,
                None,
                &tc("journals:explanation.more", left.min(PAGE), &[]),
                true,
            )
            .on_press(move |a: &mut App| {
                if let Some(open) = store(a) {
                    open.push(name.clone());
                }
            }),
        ),
    )
}

/// Three columns that line up down the list: when, how much, and the money.
fn line(tk: &Tk, when: El, amount: String, (value, ink): (String, Color)) -> El {
    let right = |v: El, w: f32| row().w(tk.r(w)).min_w(tk.r(w)).justify_end().child(v);
    row()
        .w_full()
        .py(tk.r(0.3125))
        .gap(tk.r(0.75))
        .center_y()
        .radius(tk.r(0.25))
        .child(when.grow(1.0).min_w(0.0))
        .child(right(figure(tk, amount, tk.muted_fg), 7.5))
        .child(right(figure(tk, value, ink), 6.5))
}

/// One acquisition; it opens its transaction. `node` names the line in its list.
fn lot_line(p: &Pane, f: &Value, cur: &str, pooled: bool, node: &str, nested: bool) -> El {
    let tk = p.tk;
    let lot = &f["lot"];
    let asset = f["event"]["asset"].as_str().unwrap_or("BTC");
    let when = if lot.is_object() {
        day_text(lot)
    } else {
        t("journals:explanation.missingSource")
    };
    let mut date = row()
        .gap(tk.r(0.375))
        .center_y()
        .pl(tk.r(if nested { 1.25 } else { 0.0 }))
        .child(figure(tk, when.clone(), tk.fg));
    if lot["inherited_basis"].is_object() {
        date = date.child(figure(tk, t("journals:explanation.carried"), tk.muted_fg));
    }
    let amount = btc(msat(&f["quantity_msat_exact"]), asset);
    let value = if !pooled {
        (money(&f["cost_basis_exact"], cur), tk.fg)
    } else if lot["spot_price_exact"].is_null() {
        ("—".into(), tk.muted_fg)
    } else {
        (
            tr(
                "journals:explanation.at",
                &[(
                    "price",
                    &format::fiat_whole(number(&lot["spot_price_exact"]), cur),
                )],
            ),
            tk.muted_fg,
        )
    };
    let spoken = format!("{when} · {amount} · {}", value.0);
    let out = line(tk, date, amount, value);
    match lot["transaction_id"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => {
            let id = id.to_owned();
            out.key(format!("rep-explain-lot-{node}"))
                .role("link")
                .label(spoken)
                .focusable(true)
                .hover(tk.muted.alpha(0.4))
                .help(t("journals:explanation.openTransaction"))
                .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details"))
        }
        None => out,
    }
}

/// `/reports?result=` of a result, the calculation with every exact digit.
pub fn result_link(reference: &Value) -> String {
    format!("/reports?result={}", model::encode(&reference.to_string()))
}

/// The calculation on its own page.
pub fn explanation_page(app: &App, tk: &Tk) -> El {
    let ui = &app.reports.report;
    let page = col()
        .key("rep-page")
        .w_full()
        .padding(tk.page_pad())
        .fill(tk.background);
    let Some((raw, load)) = &ui.explain else {
        return page;
    };
    let reference: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    let body = match load {
        Load::Idle | Load::Loading => para(tk, t("journals:explanation.loading"), false),
        Load::Failed(e) => para(
            tk,
            if e.is_empty() {
                t("journals:explanation.unavailable")
            } else {
                e.clone()
            },
            false,
        )
        .role("alert"),
        Load::Ready(d) => explanation_body(app, tk, d, &reference),
    };
    page.child(
        col()
            .w_full()
            .max_w(tk.r(44.0))
            .gap(tk.r(1.0))
            .child(
                text(t("journals:explanation.title"))
                    .font(tk.tlg(600.0))
                    .color(tk.fg)
                    .role("heading"),
            )
            .child(body),
    )
}

fn explanation_body(app: &App, tk: &Tk, d: &Value, reference: &Value) -> El {
    if let Some(why) = missing(d) {
        return para(tk, why, false).role("alert");
    }
    // A blurred container would still expose each amount to assistive tools.
    if app.prefs.hide_sensitive() {
        return para(tk, crate::ui::hidden_amount(), true);
    }
    let p = Pane {
        tk,
        open: &app.reports.report.explain_open,
        store: |a| Some(&mut a.reports.report.explain_open),
    };
    let cur = s(&d["currency"]);
    let totals = &d["totals"];
    let fragments = list(&d["calculation"]["fragments"]);
    let (result, tone) = gain(tk, number(&totals["gain_loss_exact"]), &cur);
    let mut out = col().w_full().gap(tk.r(1.0));
    let q = d["quarantines"].as_u64().unwrap_or(0);
    if q > 0 {
        out = out.child(
            note(
                tk,
                tr(
                    "journals:explanation.quarantines",
                    &[("count", &q.to_string())],
                ),
            )
            .role("status"),
        );
    }
    let mut table = col()
        .w_full()
        .child(fold(
            &p,
            "proceeds",
            t("journals:explanation.proceeds"),
            Some(money(&totals["proceeds_exact"], &cur)),
            |p| proceeds(p, d),
        ))
        .child(fold(
            &p,
            "cost",
            t("journals:explanation.cost"),
            Some(money(&totals["cost_basis_exact"], &cur)),
            |p| cost(p, d, ""),
        ))
        .child(
            row()
                .w_full()
                .py(tk.r(0.75))
                .pl(tk.r(1.25))
                .justify_between()
                .border_sides([1.0, 0.0, 1.0, 0.0], tk.border)
                .border_layout()
                .child(
                    text(t(if number(&totals["gain_loss_exact"]) < 0.0 {
                        "journals:explanation.loss"
                    } else {
                        "journals:explanation.gain"
                    }))
                    .font(tk.tsm(600.0))
                    .color(tk.fg),
                )
                .child(
                    text(result)
                        .font(tk.tsm(600.0).features("'tnum' 1"))
                        .color(tone),
                ),
        );
    let carried_in: Vec<&Value> = fragments
        .iter()
        .map(|f| &f["lot"]["inherited_basis"])
        .filter(|v| v.is_object())
        .collect();
    if !carried_in.is_empty() {
        table = table.child(fold(
            &p,
            "carried",
            t("journals:explanation.inheritedBasis"),
            Some(carried_in.len().to_string()),
            |p| {
                let mut out = col()
                    .w_full()
                    .gap(tk.r(0.75))
                    .child(note(tk, t("journals:explanation.inheritedContext")));
                let shown = PAGE * (1 + p.steps("carried-more"));
                for (i, inherited) in carried_in.iter().enumerate().take(shown) {
                    out = out.child(carried(p, inherited, &cur, &format!("carry-{i}-")));
                }
                out.children(show_more(
                    p,
                    "carried-more",
                    carried_in.len().saturating_sub(shown),
                ))
            },
        ));
    }
    let decisions = list(&d["custody_decisions"]);
    let truncated = d["custody_truncated"].as_bool() == Some(true);
    if !decisions.is_empty() || truncated {
        table = table.child(fold(
            &p,
            "custody",
            t("journals:explanation.custody"),
            Some(decisions.len().to_string()),
            |_| custody(tk, decisions, truncated),
        ));
    }
    table = table.child(fold(
        &p,
        "technical",
        t("journals:explanation.technical"),
        None,
        |_| {
            let calc = &d["calculation"];
            facts(
                tk,
                vec![
                    (
                        t("journals:explanation.method"),
                        model::method_label(&s(&calc["method"])),
                    ),
                    (t("journals:explanation.book"), s(&d["book_label"])),
                    (
                        t("journals:explanation.version"),
                        s(&reference["input_version"]),
                    ),
                    (t("journals:explanation.exact"), equation(totals, &cur)),
                ],
            )
        },
    ));
    out.child(table)
}

/// A line of the page's table; its content is built only while it is open.
fn fold(
    p: &Pane,
    node: &str,
    title: String,
    value: Option<String>,
    body: impl FnOnce(&Pane) -> El,
) -> El {
    let tk = p.tk;
    let open = p.is_open(node);
    let spoken = match &value {
        Some(value) => format!("{title} · {value}"),
        None => title.clone(),
    };
    let head = row()
        .w_full()
        .gap(tk.r(0.375))
        .py(tk.r(0.75))
        .center_y()
        .child(chevron(tk, open))
        .child(
            text(title)
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(value.map(|v| {
            text(v)
                .font(tk.tsm(500.0).features("'tnum' 1"))
                .color(tk.fg)
        }));
    let mut out = col()
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(p.toggle(head, node, spoken));
    if open {
        out = out.child(col().w_full().pl(tk.r(1.25)).pb(tk.r(1.0)).child(body(p)));
    }
    out
}

/// A basis a swap or move carried in: what became what, and the sale it came from.
fn carried(p: &Pane, inherited: &Value, cur: &str, prefix: &str) -> El {
    let tk = p.tk;
    let mut out = col().w_full().gap(tk.r(0.375));
    for r in list(&inherited["relations"]) {
        let side =
            |amount: &str, asset: &str| btc(msat(&r[amount]), r[asset].as_str().unwrap_or("BTC"));
        let mut line = format!(
            "{} → {}",
            side("source_quantity_msat_exact", "source_asset"),
            side("target_quantity_msat_exact", "target_asset"),
        );
        if !r["swap_fee_msat_exact"].is_null() {
            line = format!(
                "{line} · {} {}",
                t("journals:explanation.fee"),
                side("swap_fee_msat_exact", "source_asset")
            );
        }
        out = out.child(
            text(line)
                .font(tk.txs(400.0).features("'tnum' 1"))
                .color(tk.fg)
                .wrap_anywhere()
                .w_full(),
        );
    }
    let status = inherited["status"].as_str().unwrap_or("");
    if status != "available" {
        out = out.child(
            note(
                tk,
                t(match status {
                    "inherited_detail_truncated" => "journals:explanation.inheritedTruncated",
                    "engine_detail_mismatch" => "journals:explanation.mismatch",
                    _ => "journals:explanation.inheritedUnavailable",
                }),
            )
            .role("status"),
        );
    }
    for (i, src) in list(&inherited["source_calculations"]).iter().enumerate() {
        if src["totals"].is_object() {
            out = out.child(facts(
                tk,
                vec![(
                    t("journals:explanation.earlier"),
                    equation(&src["totals"], cur),
                )],
            ));
        }
        if src["calculation"].is_object() {
            out = out.child(acquisitions(
                p,
                &src["calculation"],
                cur,
                &format!("{prefix}{i}-"),
            ));
        }
    }
    out
}

/// Moves between the owner's wallets on the way here.
fn custody(tk: &Tk, decisions: &[Value], truncated: bool) -> El {
    let mut out = col()
        .w_full()
        .gap(tk.r(0.5))
        .child(note(tk, t("journals:explanation.custodyContext")));
    for (i, c) in decisions.iter().enumerate() {
        let state = s(&c["custody_state"]);
        let ends = [&c["source_transaction_id"], &c["target_transaction_id"]]
            .into_iter()
            .enumerate()
            .filter_map(|(n, id)| {
                let id = id.as_str().filter(|id| !id.is_empty())?.to_owned();
                let label = t(if n == 0 {
                    "journals:explanation.openSent"
                } else {
                    "journals:explanation.openReceived"
                });
                Some(
                    w::button(
                        tk,
                        format!("rep-explain-move-{i}-{n}"),
                        Variant::Link,
                        Size::Xs,
                        None,
                        &label,
                        true,
                    )
                    .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details")),
                )
            })
            .collect::<Vec<_>>();
        out = out.child(
            row()
                .w_full()
                .flex_wrap()
                .gaps(tk.r(0.25), tk.r(0.75))
                .center_y()
                .child(
                    text(t(crate::custody::model::lineage_evidence_key(
                        &s(&c["reason"]),
                        &state,
                    )))
                    .font(tk.txs(400.0))
                    .color(tk.fg)
                    .wrap()
                    .grow(1.0)
                    .min_w(tk.r(12.0)),
                )
                .children(ends),
        );
    }
    if truncated {
        out = out.child(note(tk, t("journals:explanation.custodyTruncated")));
    }
    out
}

/// Label and value pairs, the labels in one column.
fn facts(tk: &Tk, items: Vec<(String, String)>) -> El {
    let mut out = col().w_full().gap(tk.r(0.25));
    for (label, value) in items {
        out = out.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .items_start()
                .child(
                    text(label)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .w(tk.r(9.0))
                        .min_w(tk.r(9.0)),
                )
                .child(
                    text(value)
                        .font(tk.txs(400.0).features("'tnum' 1"))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .grow(1.0)
                        .w(0.0),
                ),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn calculation(lots: usize) -> Value {
        let fragments: Vec<Value> = (0..lots)
            .map(|i| {
                json!({"quantity_msat_exact": "100000000", "cost_basis_exact": "50",
                    "unit_basis_override_exact": "50000",
                    "event": {"asset": "BTC", "occurred_at": "2026-12-01T10:00:00Z", "spot_price_exact": "90000", "crypto_fee_msat_exact": "0"},
                    "lot": {"occurred_at": format!("2026-{:02}-{:02}T10:00:00Z", 1 + i / 100, 1 + i % 28), "spot_price_exact": "48000.4", "transaction_id": format!("t{i}")}})
            })
            .collect();
        json!({"status": "available", "currency": "EUR",
            "totals": {"proceeds_exact": "135.7531", "cost_basis_exact": "100", "gain_loss_exact": "35.7531",
                "quantity_msat": lots as i64 * 100_000_000},
            "calculation": {"fragments": fragments}})
    }

    fn page(data: Value, open: &[&str]) -> rune::Runtime<App> {
        let size = (820., 4000.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "gain",
            size,
            crate::app::tests::quiet_app,
            |app: &App, _| explanation_page(app, &app.tk()),
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        let ui = &mut rt.state.reports.report;
        ui.explain = Some(("null".into(), Load::Ready(data)));
        ui.explain_open = open.iter().map(|n| (*n).to_owned()).collect();
        rt.state.prefs.privacy = crate::app::Privacy::Normal;
        rt.frame(1. / 60.);
        rt
    }

    #[test]
    fn hidden_amounts_leave_no_figure_for_assistive_tools() {
        let mut rt = page(calculation(1), &["proceeds", "cost", "technical"]);
        let shown = rt.accessibility_json().to_string();
        assert!(shown.contains("135.7531") && shown.contains("0.001 BTC"));
        rt.update(|a, _| a.prefs.privacy = crate::app::Privacy::HideAmounts);
        rt.frame(1. / 60.);
        let hidden = rt.accessibility_json().to_string();
        assert!(!hidden.contains("135.7531") && !hidden.contains("0.001 BTC"));
    }

    #[test]
    fn hundreds_of_acquisitions_stay_a_short_list_of_months() {
        let rt = page(calculation(8), &["cost"]);
        let lots = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .filter(|e| {
                    e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("rep-explain-lot-"))
                })
                .count()
        };
        assert_eq!(lots(&rt), 8);
        let rt = page(calculation(450), &["cost"]);
        assert_eq!(lots(&rt), 0);
        assert!(
            rt.find("rep-explain-2026-01").is_some() && rt.find("rep-explain-2026-05").is_some()
        );
        // A month opens a page at a time.
        let rt = page(calculation(450), &["cost", "2026-01"]);
        assert_eq!(lots(&rt), PAGE);
        let rt = page(calculation(450), &["cost", "2026-01", "2026-01-more"]);
        assert_eq!(lots(&rt), 100);
        assert!(rt.find("rep-explain-2026-01-more").is_none());
    }

    #[test]
    fn a_product_is_shown_only_when_it_is_the_total() {
        let shown = |amounts: &[i128], price, total| product(amounts, price, total, "BTC", "EUR");
        // The fee is part of what left, not of what was paid.
        assert!(
            shown(&[172_254_000, 171_110_000], 99_362.9, 170.02).starts_with("0.0017111 BTC ×")
        );
        assert!(!shown(&[172_254_000], 99_362.9, 170.02).contains('×'));
    }

    #[test]
    fn a_result_that_rounds_to_nothing_is_no_loss() {
        let app = crate::app::tests::quiet_app();
        let tk = app.tk();
        let shown = |v: f64| gain(&tk, v, "EUR");
        assert_eq!(shown(-0.0032), shown(0.0));
        assert_eq!(shown(-0.88).1, tk.destructive);
        assert_eq!(shown(0.88).1, tk.good.text);
        assert_eq!(exact(&Value::from("-1234.5")), "\u{2212}1,234.5");
    }
}
