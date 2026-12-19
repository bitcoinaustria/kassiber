use super::*;

fn leg_amount(v: &Value) -> String {
    if s(v, "asset") == "BTC"
        && let Ok(n) = s(v, "msat").parse::<i128>()
    {
        return super::super::model::msat_sats(n);
    }
    amount(s(v, "amount"), s(v, "asset"))
}
fn metric(tk: &Tk, name: String, value: String) -> El {
    line(tk).child(hint(tk, name)).child(strong(tk, value))
}
fn price(tk: &Tk, v: &Value, key: &str, unit: &str, pct: &str) -> Option<El> {
    let raw = v[key].as_str()?;
    let mut value = amount(raw, unit);
    if let Some(rate) = v[pct].as_str() {
        value.push_str(&format!("  ·  {}", percent(rate)))
    }
    Some(metric(tk, l(key), value))
}
fn source(tk: &Tk, quote: &Value) -> Option<El> {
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
    Some(hint(tk, format!("{name} · {sample} · {at}")))
}
pub(super) fn view(tk: &Tk, v: &Value, data: &Value, width: f32) -> El {
    let mut detail = col().w_full().gap(tk.r(0.7)).padding(tk.r(1.));
    let unit = s(v, "currency");
    let asset = s(v, "asset");
    let trade = matches!(s(v, "kind"), "buy" | "sell");
    let pair = if trade {
        format!("{unit}/{asset}")
    } else {
        format!("{}/{asset}", s(&v["in"], "asset"))
    };
    let stack = || col().min_w(0.).gap(tk.r(0.5));
    let mut rates = stack();
    if trade {
        rates = rates
            .children(price(tk, v, "market_rate", &pair, ""))
            .children(price(tk, v, "execution_rate", &pair, "premium_pct"))
            .children(price(tk, v, "reported_rate", &pair, ""))
            .children(price(
                tk,
                v,
                "effective_rate",
                &pair,
                "effective_premium_pct",
            ))
            .children(source(tk, &v["benchmark"]));
        if v["market_rate"].is_null() {
            rates = rates.child(hint(tk, l("noQuote")))
        }
    } else {
        rates = rates
            .child(metric(tk, l("out"), leg_amount(&v["out"])))
            .children(price(tk, v, "out_market_value", unit, ""))
            .children(source(tk, &v["benchmark"]))
            .child(metric(tk, l("in"), leg_amount(&v["in"])))
            .children(price(tk, v, "in_market_value", unit, ""))
            .children(source(tk, &v["in_benchmark"]));
    }
    let mut money = stack()
        .children(price(tk, v, "market_value", unit, ""))
        .children(price(tk, v, "consideration", unit, ""));
    for fee in arr(v, "fees") {
        let key = match s(fee, "kind") {
            "fiat" => "fee",
            "attested" => "attested",
            "provider" => "providerFee",
            _ => "observedFee",
        };
        money = money.child(metric(tk, l(key), leg_amount(fee)));
    }
    if trade {
        if let Some(raw) = v["payment"].as_str() {
            money = money.child(metric(
                tk,
                l(if v["kind"] == "buy" {
                    "paid"
                } else {
                    "received"
                }),
                amount(raw, unit),
            ));
        } else if v["estimated"] != true {
            money = money.child(hint(tk, l("noPayment")))
        }
    } else {
        money = money.children(price(tk, v, "effective_rate", &pair, ""));
        if v["partial"] == true {
            money = money.child(hint(tk, l("allocation")))
        } else if v["difference"].is_string() {
            let diff = if asset == "BTC"
                && let Ok(n) = s(v, "difference_msat").parse::<i128>()
            {
                super::super::model::msat_sats(n)
            } else {
                amount(s(v, "difference"), asset)
            };
            money = money.child(metric(tk, l("difference"), diff));
        } else if v["effective_rate"].is_string() && v["effective_premium_pct"].is_null() {
            money = money.child(hint(tk, l("noQuote")))
        } else if v["effective_rate"].is_null() && arr(v, "fees").is_empty() {
            money = money.child(hint(tk, l("noFee")))
        }
    }
    if let Some(raw) = v["effective_delta"].as_str() {
        let sign = if !raw.starts_with('-') && raw != "0" {
            "+"
        } else {
            ""
        };
        let value = if !trade {
            format!(
                "{sign}{}  ·  {}",
                amount(raw, unit),
                percent(s(v, "effective_premium_pct"))
            )
        } else {
            format!("{sign}{}", amount(raw, unit))
        };
        money = money.child(metric(tk, l("valueDifference"), value));
    }
    let journal = &v["journal"];
    for key in ["cost_basis", "gain_loss"] {
        money = money.children(price(tk, journal, key, s(journal, "currency"), ""));
    }
    let grid = if width >= tk.r(48.) {
        row()
            .w_full()
            .gap(tk.r(2.5))
            .child(rates.w(0.).grow(1.))
            .child(money.w(0.).grow(1.))
    } else {
        col()
            .w_full()
            .gap(tk.r(0.85))
            .child(rates.w_full())
            .child(money.w_full())
    };
    detail = detail.child(grid);
    for key in ["possible_previous", "possible_next"] {
        if v[key].is_object() {
            detail = detail.child(
                col()
                    .w_full()
                    .gap(tk.r(0.5))
                    .child(hint(tk, l(key)))
                    .child(flow(tk, &v[key], width > tk.r(30.))),
            );
        }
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
