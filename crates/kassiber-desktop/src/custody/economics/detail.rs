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
        "out_market_value" => source(&v["benchmark"]),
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
    let at = at.replace('T', " ").replace('Z', " UTC");
    Some(format!("{name} · {sample} · {at}"))
}

// Keep rates and amounts grouped whenever both columns fit. A short set of
// transfer fees and residuals can use the full row without an empty column.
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

pub(super) fn view(tk: &Tk, v: &Value, data: &Value, width: f32) -> El {
    let pad = tk.r(0.85);
    let width = width - 2. * pad;
    let mut detail = col()
        .w_full()
        .gap(tk.r(0.5))
        .px(pad)
        .pb(tk.r(0.8))
        .child(route::view(tk, v, data, width));
    let unit = s(v, "currency");
    let asset = s(v, "asset");
    let trade = matches!(s(v, "kind"), "buy" | "sell");
    let mut rates = Vec::new();
    let mut money = Vec::new();
    let mut notes = Vec::new();
    if trade {
        let pair = format!("{unit}/{asset}");
        for key in [
            "market_rate",
            "execution_rate",
            "reported_rate",
            "effective_rate",
        ] {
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
            rates.extend(price(v, key, unit));
        }
        let pair = format!("{}/{asset}", s(&v["in"], "asset"));
        money.extend(price(v, "effective_rate", &pair));
    }
    for fee in arr(v, "fees") {
        let key = match s(fee, "kind") {
            "fiat" => "fee",
            "attested" => "attested",
            "provider" => "providerFee",
            _ => "observedFee",
        };
        money.push(Metric::new(key, leg_amount(fee)));
    }
    if !trade {
        if v["partial"] == true {
            notes.push(l("allocation"))
        } else if v["difference"].is_string() {
            let diff = if asset == "BTC"
                && let Ok(n) = s(v, "difference_msat").parse::<i128>()
            {
                super::super::model::msat_sats(n)
            } else {
                amount(s(v, "difference"), asset)
            };
            money.push(Metric::new("difference", diff));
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
        if v["partial"] == true
            && let Some(rate) = v["effective_premium_pct"].as_str()
        {
            delta.push_str(&format!("  ·  {}", percent(rate)));
        }
        let comparison = if trade { &mut rates } else { &mut money };
        comparison.push(Metric::new("valueDifference", delta));
    }
    if trade && let Some(last) = rates.last_mut() {
        last.source = source(&v["benchmark"]);
    }
    let journal = &v["journal"];
    for key in ["cost_basis", "gain_loss"] {
        money.extend(price(journal, key, s(journal, "currency")));
    }
    if let Some(rows) = grid(tk, width, rates, money) {
        detail = detail
            .child(
                rune::el()
                    .h(1.)
                    .w_full()
                    .fill(tk.fg.alpha(0.1))
                    .a11y_hidden(),
            )
            .child(rows);
    }
    if !notes.is_empty() {
        detail = detail.child(hint(tk, notes.join(" ")));
    }
    if v["estimated"] == true
        && let Some(version) = data["input_version"].as_u64()
    {
        let mut actions = row().flex_wrap().gap(tk.r(0.5));
        for retract in [false, true] {
            let tx = s(v, "transaction_id").to_owned();
            let title = pay(if retract { "retract" } else { "addPayment" });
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
