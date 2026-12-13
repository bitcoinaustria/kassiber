use kassiber_custody::snapshot::{RateRow, SqlValue, TxRow, WalletRef, WorklistRow};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

fn roundtrip<T: DeserializeOwned + Serialize>(text: &str) -> T {
    let row: T = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_string(&row).unwrap(), text);
    row
}

#[test]
fn typed_rows_keep_presence_order_unknown_columns_and_storage_classes() {
    let row = roundtrip::<TxRow>(
        r#"{"fee":null,"amount":9223372036854775807,"id":"tx","future":{"z":[true,3.0],"a":null},"raw_json":{},"fiat_rate":-0.0}"#,
    );
    assert!(row.fee.present().unwrap().is_null());
    assert!(row.wallet_id.present().is_none());
    assert!(matches!(row.amount.value(), SqlValue::Int(i64::MAX)));
    assert!(matches!(row.fiat_rate.value(), SqlValue::Real(v) if v.is_sign_negative()));
    assert_eq!(row.json()["future"], json!({"z":[true,3.0],"a":null}));
    roundtrip::<WalletRef>(r#"{"config_json":"{}","kind":"custom","id":"wallet"}"#);
    roundtrip::<RateRow>(
        r#"{"fiat_rate_exact":"1.00000000000000001","asset":"BTC","fiat_rate":1.0}"#,
    );
    roundtrip::<WorklistRow>(
        r#"{"amount":"123","excluded":false,"fee":null,"wallet_config_json":{}}"#,
    );
}

#[test]
fn typed_network_containers_wait_for_accounting_admission() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/custody_projection_stage.json"
    ))
    .unwrap();
    for facts in [
        json!({}),
        json!({"observations":null,"references":[]}),
        json!({"observations":{},"references":[]}),
        json!([]),
    ] {
        let mut input = cases[0]["input"].clone();
        input["book_network"] = facts;
        let snapshot = kassiber_custody::parse(&input.to_string()).unwrap();
        let error = kassiber_custody::run(&snapshot, false).err().unwrap();
        assert_eq!(error.stage, "components");
        assert_eq!(error.code, "custody_snapshot_invalid");
        assert_eq!(error.message, "missing network observations");
    }
}

/// Every stage and fusion, sorted, as Python would print them.
fn canonical_stages(response: kassiber_pyjson::Value) -> String {
    kassiber_custody::codec::dumps(&response, true).unwrap()
}

#[test]
fn loaded_encoding_answers_like_the_v1_adapter_for_v1_books() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/custody_projection_stage.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let request = case["input"].to_string();
        for finalized in [false, true] {
            let v1 = kassiber_custody::custody_with_fusion(
                &request,
                finalized,
                kassiber_tax_core::ledger,
            );
            let loaded = kassiber_custody::custody_loaded_with_fusion(
                &request,
                finalized,
                kassiber_tax_core::ledger,
            );
            let loaded: Value = serde_json::from_str(&loaded).unwrap();
            assert_eq!(
                canonical_stages(kassiber_custody::codec::from_json(&loaded).unwrap()),
                canonical_stages(kassiber_custody::codec::loads(&v1).unwrap()),
                "{} finalized={finalized}",
                case["case"]
            );
        }
    }
}

#[test]
fn loaded_encoding_keeps_the_legacy_scalars_the_v1_adapter_refuses() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/custody_projection_stage.json"
    ))
    .unwrap();
    let mut input = cases[0]["input"].clone();
    for (column, value) in [
        ("amount", json!(1.5)),
        ("fee", json!("unavailable")),
        ("amount", json!({"$kassiber_bytes": "3737"})),
    ] {
        input["transactions"][0][column] = value.clone();
        let request = input.to_string();
        let v1: Value = serde_json::from_str(&kassiber_custody::custody_with_fusion(
            &request,
            true,
            kassiber_tax_core::ledger,
        ))
        .unwrap();
        assert_eq!(v1["error"]["code"], "custody_snapshot_invalid", "{value}");
        let snapshot: kassiber_custody::snapshot::Snapshot =
            serde_json::from_str(&request).unwrap();
        let loaded: Value = serde_json::from_str(&kassiber_custody::custody_loaded_with_fusion(
            &request,
            true,
            kassiber_tax_core::ledger,
        ))
        .unwrap();
        match kassiber_custody::run_loaded(&snapshot, true) {
            Err(refusal) => {
                let expected: Value = serde_json::from_str(&refusal.document()).unwrap();
                assert_eq!(loaded, expected, "{value}");
            }
            Ok(stages) => assert_eq!(loaded["stages"]["components"], stages.components),
        }
        input = cases[0]["input"].clone();
    }
}
