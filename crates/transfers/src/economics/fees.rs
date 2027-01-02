//! Recover the fiat split only when a provider's saved cash fields reconcile
//! exactly with the imported execution. No arbitrary provider fields leave here.
use kassiber_envelope::get;
use kassiber_pydecimal::{bounded_price, finite_price, Context, Decimal, Rounding};
use kassiber_pyjson::Value;
use kassiber_transactions::FIAT_CODES;
use serde_json::Value as Json;

pub(super) struct Evidence {
    pub(super) consideration: Option<Decimal>,
    pub(super) fee: Option<Decimal>,
    pub(super) total: Option<Decimal>,
    pub(super) currency: String,
}

// finite_price permits 19 integer and up to 308 fractional digits. Keep
// additions and subtractions exact, including sums of several fills.
const CTX: Context = Context::new(360, Rounding::HalfEven);

fn field<'a>(row: &'a Json, names: &[&str]) -> Option<&'a str> {
    let mut matches = row
        .as_object()?
        .iter()
        .filter(|(k, _)| names.iter().any(|name| k.eq_ignore_ascii_case(name)));
    let (_, value) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    value.as_str().map(str::trim).filter(|v| !v.is_empty())
}

fn amount(raw: &str) -> Option<Decimal> {
    finite_price(raw).ok().map(|n| n.copy_abs())
}

// Read the formats used by the CSV adapters. Only strip the row's own
// currency, and leave unsupported spellings as unverified values.
fn csv_amount(raw: &str, fiat: &str, tax_export: bool) -> Option<Decimal> {
    let raw = raw
        .strip_prefix('(')
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(raw);
    let symbol = match fiat {
        "EUR" => "€",
        "USD" => "$",
        "GBP" => "£",
        _ => fiat,
    };
    let raw = raw.strip_prefix('-').unwrap_or(raw).trim();
    let raw = raw
        .strip_prefix(symbol)
        .or_else(|| raw.strip_prefix(fiat))
        .or_else(|| raw.strip_suffix(symbol))
        .or_else(|| raw.strip_suffix(fiat))
        .unwrap_or(raw);
    let mut n = raw.replace([' ', '\u{a0}'], "");
    n = if tax_export && n.rfind(',') > n.rfind('.') && n.matches(',').count() == 1 {
        n.replace('.', "").replace(',', ".")
    } else if tax_export && !n.contains(',') && n.matches('.').count() > 1 {
        n.replace('.', "")
    } else {
        n.replace(',', "")
    };
    amount(&n)
}

enum Column {
    BeforeFee,
    AfterFee,
    Either,
}

// A Binance History execution keeps the original group of CSV rows.
// Only sum changes in this trade's fiat. Fees in other coins stay separate.
fn binance(rows: &Json, fiat: &str, buy: bool) -> Option<(Decimal, Option<Decimal>)> {
    let mut cash = Decimal::zero();
    let mut fee = None;
    for row in rows.as_array()? {
        let coin = field(row, &["Coin"])?;
        if !coin.eq_ignore_ascii_case(fiat) {
            if FIAT_CODES.contains(&coin.to_ascii_uppercase().as_str()) {
                return None;
            }
            continue;
        }
        let change = finite_price(field(row, &["Change"])?).ok()?;
        match field(row, &["Operation"])? {
            "Fee" | "Transaction Fee" if !change.is_positive() => {
                fee = Some(fee.unwrap_or_else(Decimal::zero).sub(&change, &CTX).ok()?);
            }
            "Buy"
            | "Sell"
            | "Transaction Buy"
            | "Transaction Spend"
            | "Transaction Revenue"
            | "Transaction Sold"
            | "Transaction Related"
            | "Binance Convert"
            | "Large OTC trading"
            | "Small Assets Exchange BNB"
                if change.is_negative() == buy =>
            {
                cash = cash.add(&change.copy_abs(), &CTX).ok()?;
            }
            _ => return None,
        }
    }
    Some((cash, fee))
}

pub(super) fn evidence(row: &Value) -> Option<Evidence> {
    use Column::*;
    let text = |name| match get(row, name)? {
        Value::Str(s) => s.as_str(),
        _ => None,
    };
    let fiat = text("fiat_currency")?;
    if text("pricing_source_kind")? != "exchange_execution" || !FIAT_CODES.contains(&fiat) {
        return None;
    }
    let buy = match text("direction")? {
        "inbound" => true,
        "outbound" => false,
        _ => return None,
    };
    let stored = finite_price(text("fiat_value_exact")?).ok()?;
    if !stored.is_positive() {
        return None;
    }
    let method = text("pricing_method")?;
    let raw = text("raw_json")?;
    // Keep an oversized attachment or provider response out of this optional split.
    if raw.len() > 256 * 1024 {
        return None;
    }
    let raw: Json = serde_json::from_str(raw).ok()?;
    let mut result = Evidence {
        currency: fiat.to_owned(),
        consideration: None,
        fee: None,
        total: None,
    };
    let same = |code: &str| code.eq_ignore_ascii_case(fiat);
    let csv = |raw: &str| {
        csv_amount(
            raw,
            fiat,
            matches!(method, "cointracking_csv" | "blockpit_csv"),
        )
    };
    let cash = |unit: &str, key: &str| {
        same(field(&raw, &[unit])?).then_some(())?;
        csv(field(&raw, &[key])?)
    };
    let fee = |units: &[&str], keys: &[&str]| {
        same(field(&raw, units)?).then_some(())?;
        csv(field(&raw, keys)?)
    };
    let (shown, charge, column) = match method {
        "coinfinity_csv" if fiat == "EUR" => (
            csv(field(&raw, &["Amount EUR"])?)?,
            field(&raw, &["Total Fee EUR"]).and_then(csv),
            BeforeFee,
        ),
        "pocketbitcoin_csv" => (
            if buy {
                cash("cost.currency", "cost.amount")?
            } else {
                cash("value.currency", "value.amount")?
            },
            fee(&["fee.currency"], &["fee.amount"]),
            BeforeFee,
        ),
        "river_csv" => (
            if buy {
                cash("Sent Currency", "Sent Amount")?
            } else {
                cash("Received Currency", "Received Amount")?
            },
            fee(&["Fee Currency"], &["Fee Amount"]),
            BeforeFee,
        ),
        "relai_csv" => (
            cash("Fiat Currency", "Fiat Amount (excl. fees)")?,
            fee(&["Fee Currency"], &["Fee"]),
            BeforeFee,
        ),
        // The fee is negative and beside the amount.
        "traderepublic_csv" => (
            cash("currency", "amount")?,
            fee(&["currency"], &["fee"]),
            BeforeFee,
        ),
        "21bitcoin_csv" => (
            if buy {
                cash("sell_asset", "sell_amount")?
            } else {
                cash("buy_asset", "buy_amount")?
            },
            fee(&["fee_asset"], &["fee_amount"]),
            if buy { BeforeFee } else { AfterFee },
        ),
        "cointracking_csv" => (
            if buy {
                cash("Sell Currency", "Sell Amount")?
            } else {
                cash("Buy Currency", "Buy Amount")?
            },
            fee(&["Fee Currency", "Fee Cur."], &["Fee", "Fee Amount"]),
            // Its cash leg is what was paid or paid out, fee included.
            AfterFee,
        ),
        "blockpit_csv" => (
            if buy {
                cash("Outgoing Asset", "Outgoing Amount")?
            } else {
                cash("Incoming Asset", "Incoming Amount")?
            },
            fee(
                &["Fee Asset", "Fee Asset (optional)"],
                &["Fee Amount", "Fee Amount (optional)"],
            ),
            BeforeFee,
        ),
        "strike_csv" => {
            let execution = raw.get("_strike_execution").unwrap_or(&raw);
            let cell = |key| {
                field(
                    execution,
                    &[&format!("{key} {fiat}"), &format!("{key} ({fiat})")],
                )
                .and_then(csv)
            };
            // A price or Cost Basis can price an unrecorded payment.
            let Some(paid) = cell("Amount") else {
                return Some(result);
            };
            (paid, cell("Fee"), Either)
        }
        "binance_csv" => {
            let (cash, fee) = binance(&raw, fiat, buy)?;
            (cash, fee, BeforeFee)
        }
        "binance_supplemental_csv" if buy => {
            let quoted = |key| {
                let mut words = field(&raw, &[key])?.split_whitespace();
                let n = csv(words.next()?)?;
                (same(words.next()?) && words.next().is_none()).then_some(n)
            };
            (
                quoted("Quote Asset Amount + Symbol")?,
                quoted("Trading Fee (in Quote Asset)"),
                BeforeFee,
            )
        }
        "kraken_api" | "kraken_csv" => {
            // Kraken stores a buy at cost. A trade fee expressed in quote
            // currency need not have been *charged* in that currency.
            if let Some(leg) = raw.get("cash_leg") {
                let code = field(leg, &["asset"])?;
                let value = finite_price(field(leg, &["amount"])?).ok()?;
                if !(same(code) || code == format!("Z{fiat}")) || value.is_negative() != buy {
                    return None;
                }
                (
                    value.copy_abs(),
                    field(leg, &["fee"]).and_then(amount),
                    BeforeFee,
                )
            } else {
                let trade = raw.get("trade")?;
                let pair = field(trade, &["pair"])?
                    .to_ascii_uppercase()
                    .replace('/', "");
                let cost = amount(field(trade, &["cost"])?)?;
                let base = pair.strip_suffix(fiat)?;
                let asset = text("asset")?;
                let named_asset = |base: &str| {
                    base == asset
                        || base.strip_prefix('X') == Some(asset)
                        || (asset == "BTC" && matches!(base, "XBT" | "XXBT"))
                };
                if !(named_asset(base) || base.strip_suffix('Z').is_some_and(named_asset))
                    || !cost.is_positive()
                {
                    return None;
                }
                if buy {
                    result.consideration = Some(cost.clone());
                    return (cost == stored).then_some(result);
                }
                if !amount(field(&raw, &["fee"])?)?.is_zero() {
                    return None;
                }
                (cost, field(trade, &["fee"]).and_then(amount), BeforeFee)
            }
        }
        _ => return None,
    };
    if !shown.is_positive() {
        return None;
    }
    // Older Kraken API purchases stored the amount before the cash fee.
    if method == "kraken_api" && buy && shown == stored {
        result.total = charge
            .as_ref()
            .and_then(|f| bounded_price(shown.add(f, &CTX).ok()?).ok());
        result.consideration = Some(shown);
    } else {
        let before = match &charge {
            Some(f) if buy => stored.sub(f, &CTX).ok()?,
            Some(f) => stored.add(f, &CTX).ok()?,
            None => stored.clone(),
        };
        let matches_before = !matches!(column, AfterFee) && shown == before;
        let matches_after = !matches!(column, BeforeFee) && shown == stored;
        if !before.is_positive() || !(matches_before || matches_after) {
            return None;
        }
        if matches!(column, BeforeFee) || charge.is_some() {
            result.consideration = Some(bounded_price(before).ok()?);
        }
        result.total = Some(stored);
    }
    result.fee = charge;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_envelope::{dict, s, set};
    use serde_json::json;

    fn row(method: &str, buy: bool, value: &str, raw: Json) -> Value {
        dict([
            ("pricing_source_kind", s("exchange_execution")),
            ("pricing_method", s(method)),
            ("asset", s("BTC")),
            ("fiat_currency", s("EUR")),
            ("direction", s(if buy { "inbound" } else { "outbound" })),
            ("fiat_value_exact", s(value)),
            ("raw_json", s(raw.to_string())),
        ])
    }

    fn split(tx: Value, before: &str, fee: &str, total: &str) {
        let actual = evidence(&tx).unwrap();
        assert_eq!(actual.currency, "EUR");
        assert_eq!(actual.consideration, amount(before));
        assert_eq!(actual.fee, amount(fee));
        assert_eq!(actual.total, amount(total));
    }

    #[test]
    fn gross_and_net_columns_do_not_charge_twice() {
        for (provider, buy, raw) in [
            (
                "21bitcoin_csv",
                false,
                json!({"buy_asset":"EUR","buy_amount":"99","fee_asset":"EUR","fee_amount":"1"}),
            ),
            (
                "coinfinity_csv",
                false,
                json!({"Amount EUR":"100","Total Fee EUR":"1"}),
            ),
            (
                "river_csv",
                true,
                json!({"Sent Currency":"EUR","Sent Amount":"100","Fee Currency":"EUR","Fee Amount":"1"}),
            ),
            (
                "pocketbitcoin_csv",
                true,
                json!({"cost.currency":"EUR","cost.amount":"100","fee.currency":"EUR","fee.amount":"1","_pocketbitcoin_withdrawal":{"fee.amount":"0.0001","fee.currency":"BTC"}}),
            ),
            (
                "blockpit_csv",
                true,
                json!({"Outgoing Asset":"EUR","Outgoing Amount":"100","Fee Asset (optional)":"EUR","Fee Amount (optional)":"1"}),
            ),
            (
                "cointracking_csv",
                false,
                json!({"Buy Currency":"EUR","Buy Amount":"99","Fee Currency":"EUR","Fee":"1"}),
            ),
            (
                "binance_supplemental_csv",
                true,
                json!({"Quote Asset Amount + Symbol":"100 EUR","Trading Fee (in Quote Asset)":"1 EUR"}),
            ),
        ] {
            let total = if buy { "101" } else { "99" };
            split(row(provider, buy, total, raw), "100", "1", total);
        }
    }

    #[test]
    fn csv_currency_and_decimal_conventions_follow_the_provider() {
        let strike = row(
            "strike_csv",
            true,
            "1001",
            json!({"Amount EUR":"-€1,000.00","Fee EUR":"€1.00"}),
        );
        split(strike, "1000", "1", "1001");
        let tax = row(
            "blockpit_csv",
            false,
            "998.95",
            json!({"Incoming Amount":"1.000,00 EUR","Incoming Asset":"EUR","Fee Asset":"EUR","Fee Amount":"1,05"}),
        );
        split(tax, "1000", "1.05", "998.95");
    }

    #[test]
    fn strike_requires_cash_even_when_the_import_has_a_price() {
        for shown in ["-100.01", "-100"] {
            split(
                row(
                    "strike_csv",
                    true,
                    "100.01",
                    json!({"Amount EUR":shown,"Fee EUR":"0.01"}),
                ),
                "100",
                "0.01",
                "100.01",
            );
        }
        split(
            row(
                "strike_csv",
                false,
                "99",
                json!({"_strike_execution":{"Amount (EUR)":"99","Fee (EUR)":"1"}}),
            ),
            "100",
            "1",
            "99",
        );
        let tx = row(
            "strike_csv",
            true,
            "100",
            json!({"BTC Price":"50000","Cost Basis (EUR)":"100"}),
        );
        let result = evidence(&tx).unwrap();
        assert!(result.consideration.is_none() && result.total.is_none() && result.fee.is_none());
    }

    #[test]
    fn kraken_ledger_cash_differs_from_quote_cost() {
        let trade = json!({"trade":{"pair":"XXBTZEUR","cost":"100","fee":"1"},"fee":"0"});
        let purchase = evidence(&row("kraken_api", true, "100", trade.clone())).unwrap();
        assert_eq!(purchase.consideration, amount("100"));
        assert!(purchase.total.is_none() && purchase.fee.is_none());
        split(row("kraken_api", false, "99", trade), "100", "1", "99");
        let token_pair = json!({"trade":{"pair":"XBTTEUR","cost":"100","fee":"1"},"fee":"0"});
        assert!(evidence(&row("kraken_api", false, "99", token_pair)).is_none());
        split(
            row(
                "kraken_api",
                true,
                "100",
                json!({"cash_leg":{"amount":"-100","asset":"ZEUR","fee":"1"}}),
            ),
            "100",
            "1",
            "101",
        );
    }

    #[test]
    fn binance_adds_only_the_execution_currency_across_fills() {
        let group = json!([
            {"Coin":"EUR","Change":"-50.10","Operation":"Transaction Spend"},
            {"Coin":"EUR","Change":"-50.11","Operation":"Transaction Spend"},
            {"Coin":"EUR","Change":"-0.007","Operation":"Transaction Fee"},
            {"Coin":"EUR","Change":"-0.009","Operation":"Fee"},
            {"Coin":"BTC","Change":"0.001","Operation":"Transaction Buy"},
            {"Coin":"BNB","Change":"-0.05","Operation":"Fee"},
        ]);
        split(
            row("binance_csv", true, "100.226", group.clone()),
            "100.21",
            "0.016",
            "100.226",
        );
        assert!(evidence(&row("binance_csv", false, "100.226", group)).is_none());
    }

    #[test]
    fn missing_wrong_currency_or_inconsistent_fees_do_not_become_a_cash_charge() {
        let mut tx = row(
            "pocketbitcoin_csv",
            true,
            "100",
            json!({"cost.currency":"EUR","cost.amount":"100","fee.currency":"BTC","fee.amount":"0.01"}),
        );
        assert!(evidence(&tx).unwrap().fee.is_none());
        set(&mut tx, "fiat_value_exact", s("100.01"));
        assert!(evidence(&tx).is_none());
        set(&mut tx, "raw_json", s("invalid"));
        assert!(evidence(&tx).is_none());
        let mut tx = row(
            "coinfinity_csv",
            true,
            "101",
            json!({"Amount EUR":"100","Total Fee EUR":"1"}),
        );
        set(&mut tx, "pricing_source_kind", s("fmv_provider"));
        assert!(evidence(&tx).is_none());
    }
}
