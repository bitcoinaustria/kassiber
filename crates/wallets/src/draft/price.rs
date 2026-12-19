//! Offline invoice calculator for the Pro payment editor. Conversion never
//! grants review authority. Only the exact sats the user accepts enter a draft.
use super::{database_error, get, json, py_str, AppError, Connection, Result, Value};
use kassiber_pydecimal::{Context, Decimal, Rounding};
use kassiber_rates::time;

fn invalid_price() -> AppError {
    AppError::new(
        "draft_price_invalid",
        "Check the currency, amount, adjustment and UTC time.",
    )
}
fn missing() -> AppError {
    AppError::new(
        "draft_price_missing",
        "No exact cached price is available for this time.",
    )
}

pub(super) fn quote(conn: &Connection, args: &Value) -> Result<Value> {
    quote_at(conn, args, time::now())
}

fn quote_at(conn: &Connection, args: &Value, now: i64) -> Result<Value> {
    let p = &args["price"];
    if args.as_object().is_none_or(|o| o.len() != 2)
        || p.as_object().is_none_or(|o| {
            o.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "currency" | "minor" | "basis_points" | "as_of" | "sample" | "provider"
                )
            })
        })
    {
        return Err(invalid_price());
    }
    let id = args["wallet"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(invalid_price)?;
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(invalid_price)?);
    let allowed:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM wallets WHERE id=? AND profile_id=? AND kind='descriptor')",
        [id,&profile],|row|row.get(0)).map_err(database_error)?;
    if !allowed {
        return Err(invalid_price());
    }
    let currency = p["currency"]
        .as_str()
        .filter(|s| matches!(*s, "EUR" | "USD"))
        .ok_or_else(invalid_price)?;
    let pair = format!("BTC-{currency}");
    let cents = p["minor"]
        .as_u64()
        .filter(|v| *v > 0)
        .ok_or_else(invalid_price)?;
    let adjustment = p["basis_points"]
        .as_i64()
        .filter(|n| (-9999..=10000).contains(n))
        .ok_or_else(invalid_price)?;
    let at = match (p.get("as_of"), p.get("sample"), p.get("provider")) {
        (None, None, None) => now,
        (Some(Value::String(s)), None, None) => time::parse(s)
            .filter(|v| *v <= now && s.len() == 20 && time::format(*v).as_ref() == Some(s))
            .ok_or_else(invalid_price)?,
        (None, Some(Value::String(s)), Some(Value::String(source)))
            if kassiber_rates::LIVE_SOURCES.contains(&source.as_str()) =>
        {
            time::parse(s)
                .filter(|v| *v <= now && time::format(*v).as_ref() == Some(s))
                .ok_or_else(invalid_price)?
        }
        _ => return Err(invalid_price()),
    };
    let cutoff = time::format(at).ok_or_else(invalid_price)?;
    let row = kassiber_rates::cached_at_or_before(conn, &pair, &cutoff)?.ok_or_else(missing)?;
    let field = |key: &str| {
        get(&row, key)
            .filter(|v| !matches!(v, kassiber_pyjson::Value::Null))
            .map(py_str)
    };
    let ts = field("timestamp").ok_or_else(missing)?;
    let sample = time::parse(&ts).filter(|v| *v <= at).ok_or_else(missing)?;
    let source = field("source").ok_or_else(missing)?;
    // A provider refresh may race a manual rate or another provider. Never
    // attribute a substituted cache row to the user's live request.
    if p.get("sample").is_some() && (p["sample"] != ts || p["provider"] != source) {
        return Err(missing());
    }
    let rate = field("rate_exact").ok_or_else(missing)?;
    let (price, sats) = convert(cents, &rate, adjustment)?;
    let kind = if source == "manual" || kassiber_rates::SOURCES.contains(&source.as_str()) {
        source.as_str()
    } else {
        "custom"
    };
    let granularity = field("granularity").filter(|s| {
        matches!(
            s.as_str(),
            "hourly" | "daily" | "minute" | "five_minute" | "latest" | "exact"
        )
    });
    Ok(
        json!({"wallet":id,"price":{"currency":currency,"minor":cents,"basis_points":adjustment,
        "as_of":p.get("as_of"),"timestamp":ts,"source":kind,"granularity":granularity,
        "age_seconds":(at-sample)/1_000_000,"rate":rate,"adjusted":price,"amount_sat":sats}}),
    )
}

fn convert(cents: u64, rate: &str, adjustment: i64) -> Result<(String, u64)> {
    // Bounded decimal prices have at most 19 integer and 308 fractional
    // digits. The exact denominator after adjustment has < 333 digits.
    // 400 significant digits distinguish any non-tie in the monetary range.
    let ctx = Context::new(400, Rounding::HalfUp);
    let rate = kassiber_pydecimal::finite_price(rate).map_err(|_| missing())?;
    if !rate.is_positive() {
        return Err(missing());
    }
    let factor = format!("{}e-4", 10_000 + adjustment)
        .parse::<Decimal>()
        .map_err(|_| invalid_price())?;
    let price = rate.mul(&factor, &ctx).map_err(|_| invalid_price())?;
    // One cent = 10^6 sats divided by the fiat price per bitcoin.
    let value = format!("{cents}e6")
        .parse::<Decimal>()
        .map_err(|_| invalid_price())?;
    let sats = value
        .div(&price, &ctx)
        .and_then(|v| v.quantize(0, &ctx))
        .ok()
        .and_then(|v| v.coefficient_u64())
        .filter(|v| (1..=bitcoin::Amount::MAX_MONEY.to_sat()).contains(v))
        .ok_or_else(invalid_price)?;
    let exact = price
        .normalize(&ctx)
        .and_then(|v| v.to_fixed_string())
        .map_err(|_| invalid_price())?;
    Ok((exact, sats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::{fixture, observed_tests::empty};
    #[test]
    fn invoice_price_applies_adjustment_to_btc_price_and_rounds_once() {
        assert_eq!(convert(10000, "80000", 0).unwrap().1, 125000);
        assert_eq!(
            convert(10000, "80000", 250).unwrap(),
            ("82000".into(), 121951)
        );
        assert_eq!(
            convert(10000, "80000", -250).unwrap(),
            ("78000".into(), 128205)
        );
        assert_eq!(convert(1, "400000", 0).unwrap().1, 3);
        assert_eq!(convert(1, "400000.00000000000000001", 0).unwrap().1, 2);
        for price in ["0", "-1", "nan", "0.00000001", "99999999999"] {
            assert!(convert(1_000, price, 0).is_err());
        }
    }

    #[test]
    fn historical_uses_the_preceding_sample_and_latest_must_match_an_explicit_refresh() {
        let c = empty();
        fixture::seed(&c, false, Some("signet"));
        for (ts, rate) in [
            ("2026-02-01T10:00:00Z", "80000.1234"),
            ("2026-02-01T11:00:00Z", "85000"),
            ("2026-02-01T13:00:00Z", "100000"),
        ] {
            kassiber_rates::upsert(
                &c,
                &kassiber_rates::Sample {
                    pair: "BTC-EUR",
                    timestamp: ts,
                    rate,
                    source: "coinbase-exchange",
                    fetched_at: ts,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let now = time::parse("2026-02-01T12:00:00Z").unwrap();
        let base = json!({"wallet":"w","price":{"currency":"EUR","minor":10000,"basis_points":0}});
        let count = c.total_changes();
        let latest = quote_at(&c, &base, now).unwrap();
        assert_eq!(latest["price"]["rate"], "85000");
        assert!(latest.get("review_id").is_none());
        let mut p = base.clone();
        p["price"]["as_of"] = json!("2026-02-01T10:42:12Z");
        let v = quote_at(&c, &p, now).unwrap();
        assert_eq!(v["price"]["timestamp"], "2026-02-01T10:00:00Z");
        assert_eq!(v["price"]["rate"], "80000.1234");
        for bad in [
            "2026-02-01T10:05:01",
            "2026-02-01",
            "2026-02-01T13:00:00Z",
            "2026-02-01T09:00:00Z",
        ] {
            p["price"]["as_of"] = json!(bad);
            assert!(quote_at(&c, &p, now).is_err());
        }
        let mut p = base.clone();
        p["price"]["sample"] = json!("2026-02-01T11:00:00Z");
        p["price"]["provider"] = json!("mempool");
        assert!(quote_at(&c, &p, now).is_err());
        p["price"]["provider"] = json!("coinbase-exchange");
        assert!(quote_at(&c, &p, now).is_ok());
        for (k, v) in [
            ("minor", json!(0)),
            ("basis_points", json!(-10000)),
            ("basis_points", json!(10001)),
            ("minor", json!(0.1)),
            ("currency", json!("GBP")),
        ] {
            p["price"][k] = v;
            assert!(quote_at(&c, &p, now).is_err());
            p = base.clone();
        }
        p["outpoint"] = json!("x");
        assert!(quote_at(&c, &p, now).is_err());
        assert_eq!(count, c.total_changes());
    }
}
