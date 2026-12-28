//! The schema-2 request and response against the projection-level goldens.
//!
//! `data/ledger_fixtures.json` (`tax-engine/scripts/gen_ledger_fixtures.py`)
//! stores, per case, the request production's Python builder makes of the
//! case's finalized projection, and the engine's response, since production
//! routes every book to the engine. Every stored request must deserialize
//! into the typed request, which rejects unknown fields, and serialize back
//! to the same document, so the builder and the engine read one schema. The
//! ledger operation reproduces every stored response (the generator
//! certified that production's reader renders each into the oracle's
//! outcome); other schema versions, unknown fields, and missing fields
//! (nullable ones included) are refused.

use std::collections::HashSet;

use kassiber_tax_core::ledger;
use kassiber_tax_core::ledger::request::LedgerRequest;
use serde_json::{json, Value};

const FIXTURES: &str = include_str!("data/ledger_fixtures.json");

/// Fewest stored requests and responses, so a truncated or emptied file
/// cannot pass.
const MIN_REQUESTS: usize = 100;

/// Every stored case with a request: its name, request, and the response
/// stored for it.
fn stored_cases() -> Vec<(String, Value, Value)> {
    let document: Value = serde_json::from_str(FIXTURES).expect("ledger fixtures are JSON");
    document["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .filter(|case| !case["request"].is_null())
        .map(|case| {
            let name = case["name"].as_str().expect("case name").to_string();
            (name, case["request"].clone(), case["response"].clone())
        })
        .collect()
}

/// Every stored request, labelled by its case.
fn stored_requests() -> Vec<(String, Value)> {
    stored_cases()
        .into_iter()
        .map(|(name, request, _)| (name, request))
        .collect()
}

/// The stage of a failed response, `None` for a success.
fn failed_stage(response: &str) -> Option<String> {
    let value: Value = serde_json::from_str(response).expect("response is JSON");
    assert_eq!(value["schema_version"], 2, "{response}");
    if value["ok"] == true {
        return None;
    }
    Some(value["error"]["stage"].as_str().expect("stage").to_string())
}

/// The stage and inner class of a failed response.
fn failure(response: &str) -> (String, String, String) {
    let value: Value = serde_json::from_str(response).expect("response is JSON");
    assert_eq!(value["schema_version"], 2, "{response}");
    assert_eq!(value["ok"], false, "{response}");
    let error = &value["error"];
    (
        error["stage"].as_str().expect("stage").to_string(),
        error["inner"]["class"].as_str().expect("class").to_string(),
        error["inner"]["message"]
            .as_str()
            .expect("message")
            .to_string(),
    )
}

#[test]
fn private_advice_preserves_every_stored_ledger_field() {
    let requests = stored_requests();
    assert!(requests.len() >= MIN_REQUESTS);
    for (name, stored) in requests {
        let typed = serde_json::from_value(stored.clone()).unwrap();
        let bytes = ledger::advice::encode(typed, None).unwrap();
        let (again, display) = ledger::advice::decode(&bytes).unwrap();
        assert!(display.is_none());
        assert_eq!(serde_json::to_value(again).unwrap(), stored, "{name}");
    }
}

#[test]
fn private_advice_refuses_incomplete_or_different_requests() {
    use ledger::advice::{decode, encode};
    let mut typed: LedgerRequest = serde_json::from_value(stored_requests().remove(0).1).unwrap();
    let mut bytes = encode(typed.clone(), None).unwrap();
    assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    bytes.push(0);
    assert!(decode(&bytes).is_err());
    bytes.pop();
    bytes[0] += 1;
    assert!(decode(&bytes).is_err());
    typed.operation = ledger::request::Operation::Prepare;
    assert!(encode(typed, None).is_err());
}

#[test]
fn every_stored_request_reads_and_writes_back_unchanged() {
    let requests = stored_requests();
    assert!(
        requests.len() >= MIN_REQUESTS,
        "only {} stored requests",
        requests.len()
    );
    let mut countries = std::collections::BTreeSet::new();
    let mut mismatches = Vec::new();
    for (name, stored) in &requests {
        let typed: LedgerRequest = match serde_json::from_value(stored.clone()) {
            Ok(typed) => typed,
            Err(error) => {
                mismatches.push(format!("{name}: does not deserialize: {error}"));
                continue;
            }
        };
        let written = serde_json::to_value(&typed).expect("requests serialize");
        if &written != stored {
            mismatches.push(format!("{name}: serializes to another document"));
        }
        countries.insert(
            stored["policy"]["country"]["kind"]
                .as_str()
                .unwrap_or("")
                .to_string(),
        );
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!(
        countries.into_iter().collect::<Vec<_>>(),
        vec!["at".to_string(), "generic".to_string()]
    );
}

#[test]
fn the_ledger_operation_reproduces_every_stored_response() {
    let write = std::env::var("KASSIBER_GOLDEN_WRITE").is_ok_and(|v| v == "1");
    assert!(
        !(write && std::env::var_os("CI").is_some()),
        "golden write refused in CI"
    );
    let mut fixtures = FIXTURES.to_owned();
    let mut replayed = 0;
    let mut carried = 0;
    for (name, request, stored) in stored_cases() {
        let text = ledger(&request.to_string());
        assert!(!stored.is_null(), "{name}: no stored response");
        let response: Value = serde_json::from_str(&text).expect("response is JSON");
        if write && stored != response {
            let prefix = format!("{{\"name\":\"{name}\",");
            let start = fixtures.find(&prefix).expect("case line");
            let field = fixtures[start..]
                .find(",\"response\":")
                .expect("response field")
                + start
                + ",\"response\":".len();
            let mut reader =
                serde_json::Deserializer::from_str(&fixtures[field..]).into_iter::<Value>();
            assert_eq!(reader.next().unwrap().unwrap(), stored);
            fixtures.replace_range(field..field + reader.byte_offset(), &response.to_string());
        } else {
            assert_eq!(response, stored, "{name}");
        }
        // Pure: the same request gives the same document.
        assert_eq!(ledger(&request.to_string()), text, "{name}");
        replayed += 1;
        carried += usize::from(
            request["policy"]["country"]["kind"] == "generic"
                && has_carrying_pair(&request, true)
                && response["ok"] == true,
        );
    }
    if write {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/ledger_fixtures.json"
            ),
            fixtures,
        )
        .unwrap();
    }
    assert!(replayed >= MIN_REQUESTS, "only {replayed} stored responses");
    // The generic rail carry's goldens (D-carry-1..3 among them).
    assert!(carried >= 15, "only {carried} generic carry books");
}

/// Whether a book has a carrying-value pair whose legs are both rows: the
/// pairs the Austrian swap-link selection considers, and on a generic book,
/// when they are Bitcoin rail pairs, the rail carry's.
fn has_carrying_pair(request: &Value, rail: bool) -> bool {
    let rows: HashSet<&str> = request["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_str().expect("row id"))
        .collect();
    request["cross_asset_pairs"]
        .as_array()
        .expect("cross-asset pairs")
        .iter()
        .any(|pair| {
            pair["policy"] == "carrying-value"
                && (!rail || pair["bitcoin_rail"] == true)
                && rows.contains(pair["out_id"].as_str().expect("out id"))
                && rows.contains(pair["in_id"].as_str().expect("in id"))
        })
}

#[test]
fn other_schema_versions_and_unknown_fields_are_refused() {
    let (_, stored) = stored_requests()
        .into_iter()
        .next()
        .expect("a stored request");
    for version in [0, 1, 3] {
        let mut request = stored.clone();
        request["schema_version"] = json!(version);
        let (stage, class, message) = failure(&ledger(&request.to_string()));
        assert_eq!(
            (stage.as_str(), class.as_str()),
            ("request", "RequestError")
        );
        assert!(
            message.starts_with(&format!("unsupported schema_version {version}")),
            "{message}"
        );
    }
    let mut extra_row_field = stored.clone();
    extra_row_field["rows"][0]["notes"] = json!("at_regime=neu");
    let mut extra_field = stored.clone();
    extra_field["markers"] = json!([]);
    let mut missing_field = stored.clone();
    missing_field
        .as_object_mut()
        .expect("request object")
        .remove("policy");
    let mut bad_decimal = stored.clone();
    bad_decimal["rows"][0]["rate"] = json!("1.5");
    // A row's cutoff instant is required, and is either an instant or
    // Python's error, nothing else.
    let mut no_instant = stored.clone();
    no_instant["rows"][0]
        .as_object_mut()
        .expect("row object")
        .remove("cutoff_instant");
    let mut odd_instant = stored.clone();
    odd_instant["rows"][0]["cutoff_instant"] = json!({"us": 0, "error": "both"});
    let mut text_instant = stored.clone();
    text_instant["rows"][0]["cutoff_instant"] = json!("2024-01-01T00:00:00Z");
    for request in [
        extra_row_field,
        extra_field,
        missing_field,
        bad_decimal,
        no_instant,
        odd_instant,
        text_instant,
    ] {
        let (stage, class, message) = failure(&ledger(&request.to_string()));
        assert_eq!(
            (stage.as_str(), class.as_str()),
            ("request", "RequestError"),
            "{message}"
        );
        assert!(message.starts_with("invalid engine request:"), "{message}");
    }
    let (stage, class, _) = failure(&ledger("not json"));
    assert_eq!(
        (stage.as_str(), class.as_str()),
        ("request", "RequestError")
    );
}

/// Every nullable field of the request, as a JSON pointer.
const NULLABLE_FIELDS: [&str; 19] = [
    "/holder",
    "/policy/method",
    "/wallets/0/label",
    "/rows/0/rate",
    "/rows/0/value",
    "/rows/0/text",
    "/rows/0/regime_override",
    "/rows/0/category_override",
    "/rows/0/hold",
    "/rows/0/chain_order",
    "/rows/0/ts/vienna_date",
    "/intra_pairs/0/source",
    "/intra_pairs/0/group_id",
    "/cross_asset_pairs/0/pair_id",
    "/cross_asset_pairs/0/out_transaction_id",
    "/cross_asset_pairs/0/in_transaction_id",
    "/cross_asset_pairs/0/out_asset",
    "/cross_asset_pairs/0/in_asset",
    "/cross_asset_pairs/0/policy",
];

#[test]
fn a_missing_nullable_field_is_refused() {
    // Serde reads a missing `Option` field as `None`; the request must carry
    // each one, as `null` when it has no value, so a builder that stops
    // sending one fails instead of being read as "none".
    let requests = stored_requests();
    for pointer in NULLABLE_FIELDS {
        let (parent, key) = pointer.rsplit_once('/').expect("a field pointer");
        let (name, stored) = requests
            .iter()
            .find(|(_, request)| request.pointer(pointer).is_some())
            .unwrap_or_else(|| panic!("no stored request has {pointer}"));
        let mut missing = stored.clone();
        let removed = missing
            .pointer_mut(parent)
            .and_then(Value::as_object_mut)
            .and_then(|object| object.remove(key));
        assert!(removed.is_some(), "{name}: {pointer}");
        let (stage, class, message) = failure(&ledger(&missing.to_string()));
        assert_eq!(
            (stage.as_str(), class.as_str()),
            ("request", "RequestError"),
            "{name}: {pointer}: {message}"
        );
        // A timestamp is untagged (parsed or failed), so serde names no
        // field when neither shape matches.
        let expected = if key == "vienna_date" {
            "did not match any variant of untagged enum Ts".to_string()
        } else {
            format!("missing field `{key}`")
        };
        assert!(message.contains(&expected), "{name}: {pointer}: {message}");
        // Present as `null`, the same field reads: the book succeeds or
        // fails at a stage past reading it.
        let mut null = stored.clone();
        *null.pointer_mut(pointer).expect("the field") = Value::Null;
        let text = ledger(&null.to_string());
        assert_ne!(
            failed_stage(&text).as_deref(),
            Some("request"),
            "{name}: {pointer}: {text}"
        );
    }
}
