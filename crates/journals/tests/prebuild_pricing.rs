#[allow(dead_code)]
mod support;
use kassiber_journals::prebuild::{auto_price_transactions_from_rates_cache, PricingScope};
use kassiber_pydecimal::{Context, Rounding};
use kassiber_store::rusqlite::Connection;
use serde_json::Value;

fn check(names: &[&str]) {
    let vectors: Value = serde_json::from_str(include_str!("data/prebuild-pricing.json")).unwrap();
    let mut selected = 0;
    for case in vectors["cases"].as_array().unwrap() {
        if !names.is_empty() && !names.contains(&case["name"].as_str().unwrap()) {
            continue;
        }
        selected += 1;
        let expand = |side: &str| {
            let mut dump = vectors["base"].clone();
            for (table, rows) in case[side].as_object().unwrap() {
                dump[table]["rows"] = rows.clone();
            }
            dump
        };
        let before = expand("before");
        let expected = expand("expected");
        let conn = Connection::open_in_memory().unwrap();
        support::load(&conn, &before);
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        conn.execute(
            "INSERT INTO settings(key,value) VALUES('caller-write','retained')",
            [],
        )
        .unwrap();
        let result = auto_price_transactions_from_rates_cache(
            &conn,
            &PricingScope {
                profile_id: "p",
                fiat_currency: "EUR",
                decimal_context: Context::new(32, Rounding::HalfEven),
            },
        );
        if case["error"].is_null() {
            assert_eq!(
                result.unwrap(),
                case["count"].as_u64().unwrap() as usize,
                "{}",
                case["name"]
            );
        } else {
            assert_eq!(
                serde_json::to_value(result.unwrap_err()).unwrap(),
                case["error"],
                "{}",
                case["name"]
            );
        }
        assert_eq!(
            conn.query_row(
                "SELECT value FROM settings WHERE key='caller-write'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "retained"
        );
        conn.execute("DELETE FROM settings WHERE key='caller-write'", [])
            .unwrap();
        assert!(
            support::logical_equal(&support::snapshot(&conn), &expected),
            "{}",
            case["name"]
        );
        assert!(!conn.is_autocommit());
        conn.execute_batch("ROLLBACK").unwrap();
        assert!(
            support::logical_equal(&support::snapshot(&conn), &before),
            "{}",
            case["name"]
        );
    }
    assert!(selected > 0);
    if !names.is_empty() {
        assert_eq!(selected, names.len());
    }
}

#[test]
fn prebuild_pricing_full_python_dumps_and_refusals() {
    check(&[]);
}

#[test]
fn prebuild_pricing_ignores_malformed_rates_outside_the_lookup() {
    let vectors: Value = serde_json::from_str(include_str!("data/prebuild-pricing.json")).unwrap();
    let case = vectors["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "confirmed-price")
        .unwrap();
    let mut dump = vectors["base"].clone();
    for (table, rows) in case["before"].as_object().unwrap() {
        dump[table]["rows"] = rows.clone();
    }
    let conn = Connection::open_in_memory().unwrap();
    support::load(&conn, &dump);
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES
           ('BTC-EUR',x'ff',1,'invalid-timestamp','2026-01-01T00:00:00Z'),
           ('BTC-EUR','2027-01-01T00:00:00Z',1,'future-rate',x'ff');",
    )
    .unwrap();
    assert_eq!(
        auto_price_transactions_from_rates_cache(
            &conn,
            &PricingScope {
                profile_id: "p",
                fiat_currency: "EUR",
                decimal_context: Context::new(32, Rounding::HalfEven),
            },
        )
        .unwrap(),
        1
    );
    let selected: String = conn
        .query_row(
            "SELECT fiat_rate_exact FROM transactions WHERE id='t'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(selected, "90000");
}

#[test]
fn prebuild_pricing_precedence_and_precision() {
    check(&[
        "legacy-exact-rate",
        "legacy-exact-value",
        "small-quantity",
        "large-quantity",
        "rate-tiny",
        "unicode-decimal",
        "signed-zero",
        "negative-price",
        "zero-price",
        "empty-exact",
    ]);
}
