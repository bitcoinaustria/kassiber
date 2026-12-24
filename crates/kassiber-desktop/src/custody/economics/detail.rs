use super::*;

pub(super) fn leg_amount(v: &Value) -> String {
    if s(v, "asset") == "BTC"
        && let Ok(n) = s(v, "msat").parse::<i128>()
    {
        return super::super::model::msat_sats(n);
    }
    amount(s(v, "amount"), s(v, "asset"))
}
struct Metric {
    name: String,
    value: String,
    source: Option<String>,
}

impl Metric {
    fn new(key: &str, value: String) -> Self {
        Self {
            name: l(key),
            value,
            source: None,
        }
    }

    fn width(&self, tk: &Tk) -> f32 {
        ui::table::text_width(&self.name, tk.txs(400.))
            + tk.r(0.65)
            + ui::table::text_width(&self.value, c::tnum(tk.tsm(600.)))
    }

    fn view(self, tk: &Tk) -> El {
        col()
            .w_full()
            .gap(tk.r(0.1))
            .child(
                line(tk)
                    .child(hint(tk, self.name))
                    .child(strong(tk, self.value)),
            )
            .children(self.source.map(|s| hint(tk, s)))
    }
}

fn price(v: &Value, key: &str, unit: &str) -> Option<Metric> {
    let raw = v[key].as_str()?;
    let mut value = amount(raw, unit);
    if key == "execution_rate"
        && let Some(rate) = v["premium_pct"].as_str()
    {
        value.push_str(&format!("  ·  {}", percent(rate)))
    }
    let mut metric = Metric::new(key, value);
    metric.source = match key {
        "market_rate" | "out_market_value" => source(&v["benchmark"]),
        "in_market_value" => source(&v["in_benchmark"]),
        _ => None,
    };
    Some(metric)
}

fn source(quote: &Value) -> Option<String> {
    let at = quote["timestamp"].as_str()?;
    let name = match s(quote, "source") {
        "kraken-csv" => "Kraken".into(),
        "coinbase-exchange" => "Coinbase".into(),
        "coingecko" => "CoinGecko".into(),
        "manual" => l("manual"),
        "other_local" => l("local"),
        s => s.to_owned(),
    };
    let sample = match s(quote, "granularity") {
        "minute" | "hour" | "day" => l(s(quote, "granularity")),
        _ => l("sample"),
    };
    let day = format::Day::parse(at)?.numeric_ui();
    let tail = at.get(10..)?.replace('T', " ").replace('Z', " UTC");
    let at = format!("{day}{tail}");
    Some(format!("{name} · {sample} · {at}"))
}

// Keep rates and amounts grouped whenever both columns fit.
fn grid(tk: &Tk, width: f32, mut rates: Vec<Metric>, mut money: Vec<Metric>) -> Option<El> {
    if rates.is_empty() && money.is_empty() {
        return None;
    }
    if rates.is_empty() || money.is_empty() {
        rates.append(&mut money);
        money = rates.split_off(rates.len().div_ceil(2));
    }
    let stack = |items: Vec<Metric>| {
        col()
            .gap(tk.r(0.4))
            .children(items.into_iter().map(|m| m.view(tk)))
    };
    let gap = tk.r(2.);
    let min = |items: &[Metric]| items.iter().map(|m| m.width(tk)).fold(0., f32::max);
    let left = min(&rates);
    let right = min(&money);
    if money.is_empty() || width < left + right + gap {
        rates.append(&mut money);
        return Some(stack(rates).w_full());
    }
    let split = ((width - gap) / 2.).max(left).min(width - gap - right);
    Some(
        row()
            .w_full()
            .gap(gap)
            .child(stack(rates).w(split))
            .child(stack(money).w(0.).grow(1.)),
    )
}

#[derive(Default)]
struct Prices {
    primary: Vec<Metric>,
    rates: Vec<Metric>,
    money: Vec<Metric>,
    notes: Vec<String>,
}

fn difference(v: &Value) -> Option<String> {
    let raw = v["difference"].as_str()?;
    Some(
        if v["asset"] == "BTC"
            && let Ok(n) = s(v, "difference_msat").parse::<i128>()
        {
            super::super::model::msat_sats(n)
        } else {
            amount(raw, s(v, "asset"))
        },
    )
}

fn prices(v: &Value) -> Prices {
    let mut primary = vec![];
    let unit = s(v, "currency");
    let asset = s(v, "asset");
    let trade = matches!(s(v, "kind"), "buy" | "sell");
    let mut rates = Vec::new();
    let mut money = Vec::new();
    let mut notes = Vec::new();
    if trade {
        let pair = format!("{unit}/{asset}");
        primary.extend(price(v, "market_rate", &pair));
        primary.extend(price(v, "effective_rate", &pair));
        for key in ["execution_rate", "reported_rate"] {
            rates.extend(price(v, key, &pair));
        }
        let cash = if v["kind"] == "buy" {
            &v["out"]
        } else {
            &v["in"]
        };
        // Cash already shown on the path is either paid, imported, or an approximation.
        if cash["basis"] != "missing" {
            money.extend(price(v, "market_value", unit));
        }
        if cash["basis"] != "consideration" {
            money.extend(price(v, "consideration", unit));
        }
        if v["market_rate"].is_null() {
            notes.push(l("noQuote"));
        }
        if v["payment"].is_null()
            && v["estimated"] != true
            && (cash["basis"] != "missing" || v["market_value"].is_string())
        {
            notes.push(l("noPayment"));
        }
    } else {
        for key in ["out_market_value", "in_market_value"] {
            primary.extend(price(v, key, unit));
        }
        let pair = format!("{}/{asset}", s(&v["in"], "asset"));
        rates.extend(price(v, "effective_rate", &pair));
    }
    if !trade {
        if v["partial"] == true {
            notes.push(l("allocation"))
        } else if let Some(diff) = difference(v) {
            primary.push(Metric::new("difference", diff));
        } else if v["effective_rate"].is_string() && v["effective_premium_pct"].is_null() {
            notes.push(l("noQuote"))
        } else if v["effective_rate"].is_null() && arr(v, "fees").is_empty() {
            notes.push(l("noFee"))
        }
    }
    if let Some(raw) = v["effective_delta"].as_str() {
        let sign = if !raw.starts_with('-') && raw != "0" {
            "+"
        } else {
            ""
        };
        let mut delta = format!("{sign}{}", amount(raw, unit));
        if let Some(rate) = v["effective_premium_pct"].as_str() {
            delta.push_str(&format!("  ·  {}", percent(rate)));
        }
        primary.push(Metric::new(
            if trade {
                "marketDifference"
            } else {
                "valueDifference"
            },
            delta,
        ));
    }
    let journal = &v["journal"];
    for key in ["cost_basis", "gain_loss"] {
        money.extend(price(journal, key, s(journal, "currency")));
    }
    if primary.is_empty() {
        primary.append(&mut rates);
    }
    Prices {
        primary,
        rates,
        money,
        notes,
    }
}

fn rule(tk: &Tk) -> El {
    rune::el()
        .h(1.)
        .w_full()
        .fill(tk.fg.alpha(0.08))
        .a11y_hidden()
}

fn summary(tk: &Tk, width: f32, items: Vec<Metric>) -> El {
    let min = items
        .iter()
        .map(|m| {
            ui::table::text_width(&m.name, tk.txs(400.))
                .max(ui::table::text_width(&m.value, c::tnum(tk.tsm(600.))))
        })
        .fold(0., f32::max);
    let wide = (min + tk.r(0.75)) * items.len() as f32 <= width;
    let layout = if wide {
        row().gap(tk.r(0.75))
    } else {
        col().gap(tk.r(0.35))
    };
    layout.w_full().children(items.into_iter().map(|m| {
        let cell = if wide {
            col().w(0.).grow(1.).gap(tk.r(0.125))
        } else {
            line(tk)
        };
        let cell = cell
            .child(hint(tk, m.name))
            .child(strong(tk, m.value).group_color(tk.sky.text));
        if let Some(source) = m.source {
            cell.reveal_group().help(source)
        } else {
            cell
        }
    }))
}

fn toggle(tk: &Tk, grouped: bool, open: bool) -> El {
    button(
        tk,
        "economics-details",
        Variant::Link,
        Size::Xs,
        Some(if open {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        }),
        &l(if grouped {
            "stepDetails"
        } else {
            "calculation"
        }),
        true,
    )
    .expanded(open)
    .on_press(|app: &mut App| app.custody.economics.show_details ^= true)
}

fn step_header(tk: &Tk, marks: AssetMarks<'_>, v: &Value, index: usize) -> El {
    let mut links = row().center_y().gap(tk.r(0.25));
    for side in ["out", "in"] {
        if let Some(id) = super::super::route::entity_id(v[side]["transaction_id"].as_str()) {
            links = links.child(
                button(
                    tk,
                    format!("economics-step-{index}-{side}"),
                    Variant::Link,
                    Size::Xs,
                    Some(&I::ARROW_UP_RIGHT),
                    &l(side),
                    true,
                )
                .help(l(if side == "out" {
                    "inspectSend"
                } else {
                    "inspectReceipt"
                }))
                .on_press(move |a: &mut App| super::super::show_transaction(a, &id, None)),
            );
        }
    }
    line(tk)
        .child(
            row()
                .center_y()
                .gap(tk.r(0.4))
                .child(hint(tk, (index + 1).to_string()))
                .children(marks.provider(tk, s(v, "provider"), 1.))
                .child(strong(tk, title(v)))
                .children(
                    super::super::link_model::time_part(Some(s(v, "occurred_at")))
                        .map(|time| hint(tk, time)),
                ),
        )
        .child(links)
}

pub(super) fn view(tk: &Tk, marks: AssetMarks<'_>, v: &Value, data: &Value, width: f32) -> El {
    let pad = tk.r(0.85);
    let width = width - 2. * pad;
    let mut detail = col()
        .w_full()
        .gap(tk.r(0.5))
        .px(pad)
        .pb(tk.r(0.8))
        .child(route::view(tk, marks, v, data, width));
    let open = marks.app.custody.economics.show_details;
    if let Some(path) = route::lookup(v, data).filter(|path| path["grouped"] == true) {
        let steps = arr(path, "steps");
        let mut footer = line(tk).child(toggle(tk, true, open));
        if !open {
            for step in steps {
                if let Some(diff) = difference(step) {
                    footer = footer.child(hint(
                        tk,
                        format!(
                            "{} · {} {diff}",
                            route::count(path, Some(step)),
                            l("difference")
                        ),
                    ));
                }
            }
        }
        detail = detail.child(rule(tk)).child(footer);
        if open {
            for (i, step) in steps.iter().enumerate() {
                let mut p = prices(step);
                p.primary.append(&mut p.rates);
                detail = detail
                    .child(rule(tk))
                    .child(step_header(tk, marks, step, i))
                    .children(grid(tk, width, p.primary, p.money));
                if !p.notes.is_empty() {
                    detail = detail.child(hint(tk, p.notes.join(" ")));
                }
            }
        }
        return detail;
    }
    let p = prices(v);
    let sources = p
        .primary
        .iter()
        .filter_map(|m| {
            m.source
                .as_ref()
                .map(|source| format!("{} · {source}", m.name))
        })
        .collect::<Vec<_>>();
    if !p.primary.is_empty() {
        detail = detail.child(rule(tk)).child(summary(tk, width, p.primary));
    }
    if !p.notes.is_empty() {
        detail = detail.child(hint(tk, p.notes.join(" ")));
    }
    if !p.rates.is_empty() || !p.money.is_empty() || !sources.is_empty() {
        detail = detail.child(row().child(toggle(tk, false, open)));
        if open {
            detail = detail
                .children(grid(tk, width, p.rates, p.money))
                .children(sources.into_iter().map(|s| hint(tk, s)));
        }
    }
    if v["estimated"] == true
        && let Some(version) = data["input_version"].as_u64()
    {
        let mut actions = row().flex_wrap().gap(tk.r(0.5));
        for retract in [false, true] {
            let tx = s(v, "transaction_id").to_owned();
            let title = t(if retract {
                "review:payments.retract"
            } else {
                "review:payments.addPayment"
            });
            actions = actions.child(
                button(
                    tk,
                    format!("economics-estimate-{retract}"),
                    if retract {
                        Variant::Ghost
                    } else {
                        Variant::Outline
                    },
                    Size::Sm,
                    None,
                    &title,
                    true,
                )
                .on_press(move |a: &mut App| super::super::open_estimate(a, &tx, retract, version)),
            );
        }
        detail = detail.child(actions);
    }
    detail
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quote_source_localizes_only_the_date_and_preserves_precise_utc_time() {
        use crate::i18n::{self, Lang};
        let prior = i18n::lang();
        for (lang, day) in [(Lang::De, "16.03.2026"), (Lang::En, "2026-03-16")] {
            i18n::set_lang(lang);
            let quote = json!({"source":"manual","timestamp":"2026-03-16T13:20:22.000001Z"});
            assert!(
                source(&quote)
                    .unwrap()
                    .ends_with(&format!("{day} 13:20:22.000001 UTC"))
            );
        }
        i18n::set_lang(prior);
    }
}
