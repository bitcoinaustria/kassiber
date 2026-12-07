use super::*;
use crate::publication::testbook::{load, snapshot, text, Clock};
use std::cell::RefCell;

fn list(value: &Value) -> &[Value] {
    match value {
        Value::List(items) => items,
        _ => panic!("expected list"),
    }
}

fn error_value(error: &AppError) -> Value {
    dict([
        ("code", s(error.code.clone())),
        ("message", s(error.message.clone())),
        ("hint", error.hint.clone().map_or(Value::Null, Value::from)),
        ("details", error.details.clone().unwrap_or(Value::Null)),
    ])
}

#[test]
fn insertion_matches_python_oracle_cases() {
    let vectors =
        kassiber_pytext::loads(include_str!("../../../tests/vectors/python_insert.json")).unwrap();
    let cases = list(get(&vectors, "cases").unwrap());
    assert!(cases.len() >= 40);
    for case in cases {
        let name = py_str(get(case, "name").unwrap());
        let wallet = py_str(get(case, "wallet").unwrap());
        let clock = RefCell::new(Clock::new("id"));
        let mut conn: Option<Connection> = None;
        for (index, step) in list(get(case, "steps").unwrap()).iter().enumerate() {
            let conn = conn.get_or_insert_with(|| load(get(step, "before").unwrap()));
            let records = list(get(step, "records").unwrap());
            let scope = Scope {
                workspace_id: "w",
                profile_id: "p",
                profile_fiat_currency: "EUR",
                wallet_id: &wallet,
                wallet_label: if wallet == "a" { "Wällét" } else { "foreign" },
            };
            let savepoint = conn.unchecked_transaction().unwrap();
            let outcome = insert_records(
                &savepoint,
                &scope,
                records,
                "backend:fixture",
                &mut || clock.borrow_mut().id(),
                &mut || clock.borrow_mut().now(),
            );
            let actual = match &outcome {
                Ok(result) => dict([("result", result.clone())]),
                Err(error) => dict([("error", error_value(error))]),
            };
            if outcome.is_ok() {
                savepoint.commit().unwrap();
            } else {
                savepoint.rollback().unwrap();
            }
            assert_eq!(
                text(&actual),
                text(get(step, "outcome").unwrap()),
                "{name} step {index} outcome"
            );
            assert_eq!(
                text(&snapshot(conn)),
                text(get(step, "after").unwrap()),
                "{name} step {index} rows"
            );
        }
    }
}

#[test]
fn observer_quantity_corrections_bound_the_recalculated_total() {
    let existing = |rate: &str| dict([("fiat_rate_exact", s(rate)), ("fiat_rate", Value::Null)]);
    let amount: Decimal = "100".parse().unwrap();
    let mut updates = Updates(Vec::new());
    recomputed_value(&existing("2.5"), &amount, &mut updates).unwrap();
    assert_eq!(updates.get("fiat_value_exact"), Some(&Value::from("250.0")));
    for (rate, message) in [
        ("1e18", "fiat_value is outside the supported decimal range"),
        ("NaN", "fiat_rate must be a finite decimal number"),
        ("1e19", "fiat_rate is outside the supported decimal range"),
    ] {
        let error =
            recomputed_value(&existing(rate), &amount, &mut Updates(Vec::new())).unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("validation", message),
            "{rate}"
        );
    }
}

/// A stored Core receipt row and the same receipt with its inputs valued.
fn core_rows(old_vin: serde_json::Value, new_vin: serde_json::Value) -> (Value, Value) {
    let raw = |vin: serde_json::Value, extra: serde_json::Value| {
        let mut payload = serde_json::json!({"source": "bitcoinrpc_gettransaction", "txid": "aa",
            "vin": vin, "vout": [{"n": 0, "scriptpubkey": "0020ab", "value": 300000}]});
        for (key, value) in extra.as_object().unwrap() {
            payload[key] = value.clone();
        }
        dict([("raw_json", Value::from(payload.to_string()))])
    };
    (
        raw(
            old_vin,
            serde_json::json!({"observer_owned_scripts": ["0020ab", "0020cd"]}),
        ),
        raw(
            new_vin,
            serde_json::json!({"fee": 1973, "observer_owned_scripts": ["0020ab"]}),
        ),
    )
}

#[test]
fn a_core_receipt_takes_the_inputs_core_valued_and_nothing_else() {
    use serde_json::json;
    let valued = json!({"scriptpubkey": "5120ff", "value": 995186914});
    let bare = json!([{"txid": "bb", "vout": 0}]);
    let (old, new) = core_rows(
        bare.clone(),
        json!([{"txid": "bb", "vout": 0, "prevout": valued}]),
    );
    assert!(core_inputs_valued(&old, &new));
    // Another spent coin, another output, an input still unvalued: refused.
    let (old, new) = core_rows(
        bare.clone(),
        json!([{"txid": "bc", "vout": 0, "prevout": valued}]),
    );
    assert!(!core_inputs_valued(&old, &new));
    let (old, new) = core_rows(
        bare.clone(),
        json!([{"txid": "bb", "vout": 1, "prevout": valued}]),
    );
    assert!(!core_inputs_valued(&old, &new));
    let (old, new) = core_rows(
        json!([{"txid": "bb", "vout": 0}, {"txid": "bd", "vout": 2}]),
        json!([{"txid": "bb", "vout": 0, "prevout": valued}, {"txid": "bd", "vout": 2}]),
    );
    assert!(!core_inputs_valued(&old, &new));
    // An input value the book already holds never changes.
    let (old, new) = core_rows(
        json!([{"txid": "bb", "vout": 0}, {"txid": "bd", "vout": 2,
            "prevout": {"scriptpubkey": "0014aa", "value": 5}}]),
        json!([{"txid": "bb", "vout": 0, "prevout": valued}, {"txid": "bd", "vout": 2,
            "prevout": {"scriptpubkey": "0014aa", "value": 6}}]),
    );
    assert!(!core_inputs_valued(&old, &new));
    // Nothing was missing: ordinary merge rules apply.
    let full = json!([{"txid": "bb", "vout": 0, "prevout": valued}]);
    let (old, new) = core_rows(full.clone(), full);
    assert!(!core_inputs_valued(&old, &new));
    // Outputs must stay the same.
    let (old, mut new) = core_rows(bare, json!([{"txid": "bb", "vout": 0, "prevout": valued}]));
    let mut payload: serde_json::Value =
        serde_json::from_str(&py_str(field(&new, "raw_json"))).unwrap();
    payload["vout"][0]["value"] = json!(299999);
    new = dict([("raw_json", Value::from(payload.to_string()))]);
    assert!(!core_inputs_valued(&old, &new));
    // Only Core's own payload.
    let other = |row: &Value| {
        let text = py_str(field(row, "raw_json")).replace("bitcoinrpc_gettransaction", "esplora");
        dict([("raw_json", Value::from(text))])
    };
    let (old, new) = core_rows(
        json!([{"txid": "bb", "vout": 0}]),
        json!([{"txid": "bb", "vout": 0, "prevout": valued}]),
    );
    assert!(!core_inputs_valued(&other(&old), &other(&new)));
}
