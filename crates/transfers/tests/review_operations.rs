#![cfg(feature = "test-harness")]
use kassiber_envelope::{dict, get, py_str, s, set};
use kassiber_pyjson::{Options, Value};
use kassiber_transfers::review_operations::{canonical, digest, normalize};

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    get(value, key).unwrap()
}

#[test]
fn review_operations_match_python_normalization_digests_bounds_and_refusals() {
    let Value::List(cases) =
        kassiber_pytext::loads(include_str!("review_operations.json")).unwrap()
    else {
        panic!("operation fixtures")
    };
    let mut successes = 0;
    let mut failures = 0;
    for case in cases {
        let operations = if let Some(recipe) = get(&case, "recipe") {
            let Value::Int(count) = field(recipe, "count") else {
                panic!("recipe length")
            };
            let notes =
                py_str(field(recipe, "character")).repeat(usize::try_from(count.clone()).unwrap());
            Value::List(vec![dict([
                ("type", s("custody_component")),
                (
                    "request",
                    dict([
                        ("action", s("create")),
                        ("spec", dict([("notes", s(notes))])),
                    ]),
                ),
            ])])
        } else {
            field(&case, "operations").clone()
        };
        let before = kassiber_pyjson::dumps(&operations, &Options::default()).unwrap();
        let actual = normalize(&operations);
        assert_eq!(
            kassiber_pyjson::dumps(&operations, &Options::default()).unwrap(),
            before,
            "normalization does not edit its input"
        );
        if get(&case, "python_type_error").is_some() {
            // Python raises a bare TypeError for an unhashable type
            // (tests/rust_port/repro_review_operation_unhashable_type.py);
            // Rust keeps the validation refusal.
            let error = actual.unwrap_err();
            assert_eq!(
                (error.code.as_str(), error.message.as_str()),
                ("validation", "Review operation type is unsupported")
            );
            failures += 1;
        } else if let Some(expected) = get(&case, "error") {
            let error = actual.unwrap_err();
            let actual = dict([
                ("code", s(error.code)),
                ("message", s(error.message)),
                ("hint", error.hint.map(s).unwrap_or(Value::Null)),
                ("details", error.details.unwrap_or(Value::Null)),
            ]);
            assert_eq!(
                canonical(&actual).unwrap(),
                canonical(expected).unwrap(),
                "{operations:?}"
            );
            failures += 1;
        } else {
            let normalized = actual.unwrap_or_else(|error| panic!("{operations:?}: {error:?}"));
            let encoded = canonical(&normalized).unwrap();
            if let Some(expected) = get(&case, "canonical") {
                assert_eq!(encoded, py_str(expected), "{operations:?}");
            } else {
                assert_eq!(Value::from(encoded.len()), *field(&case, "encoded_bytes"));
            }
            assert_eq!(digest(&normalized).unwrap(), py_str(field(&case, "digest")));
            assert_eq!(
                canonical(&normalize(&normalized).unwrap()).unwrap(),
                encoded,
                "normalization is idempotent"
            );
            successes += 1;
        }
    }
    assert!(successes > 30 && failures > 100);
}

#[test]
fn shared_answers_bind_an_explicit_bounded_set_and_exact_amounts() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let op = serde_json::json!({"type":"shared_residual_classification","txids":[b,a.to_uppercase()],"classification":"service_fee","amount_msat":"00034000","reason":"Confirmed maker fees"});
    let normalize_json =
        |ops: &serde_json::Value| normalize(&kassiber_pytext::loads(&ops.to_string()).unwrap());
    let clean = normalize_json(&serde_json::json!([op])).unwrap();
    let clean: serde_json::Value = serde_json::from_str(&canonical(&clean).unwrap()).unwrap();
    assert_eq!(clean[0]["amount_msat"], "34000");
    assert_eq!(clean[0]["txids"], serde_json::json!([a, b]));
    for bad in [
        serde_json::json!({"txids":[]}),
        serde_json::json!({"txids":[a,a.to_uppercase()]}),
        serde_json::json!({"txids":vec![&a;101]}),
        serde_json::json!({"txids":["in:0"]}),
        serde_json::json!({"amount_msat":null}),
        serde_json::json!({"amount_msat":1}),
        serde_json::json!({"amount_msat":"0"}),
        serde_json::json!({"amount_msat":"1.0"}),
        serde_json::json!({"amount_msat":"10000000000000000000"}),
        serde_json::json!({"classification":"network_fee"}),
        serde_json::json!({"own_inputs":["claimed:0"]}),
        serde_json::json!({"reason":" "}),
    ] {
        let mut edited = op.clone();
        edited
            .as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        assert!(
            normalize_json(&serde_json::json!([edited])).is_err(),
            "{bad}"
        );
    }
    let undo = serde_json::json!({"type":"undo_shared_residual","txids":[a],"reason":"Undo"});
    assert!(normalize_json(&serde_json::json!([undo])).is_ok());
    assert!(normalize_json(&serde_json::json!([op, undo])).is_err());
}

#[test]
fn only_a_batch_of_whole_exact_matches_may_exceed_the_usual_limit() {
    let pair = |i: usize, mark: bool| {
        let mut op = dict([
            ("type", s("pair")),
            ("out_transaction_id", s(format!("out-{i}"))),
            ("in_transaction_id", s(format!("in-{i}"))),
            ("policy", s("carrying-value")),
            ("pair_kind", s("manual")),
            ("reason", s("Exact")),
        ]);
        if mark {
            set(&mut op, "exact_match", Value::Bool(true));
        }
        op
    };
    let batch = |n, mark| (0..n).map(|i| pair(i, mark)).collect::<Vec<_>>();
    let fits = |operations: Vec<Value>| normalize(&Value::List(operations)).is_ok();
    assert!(fits(batch(250, true)));
    assert!(!fits(batch(251, true)));
    assert!(!fits(batch(51, false)));
    // Nothing rides along with a batch, and no part of a transaction either.
    let mut mixed = batch(2, true);
    mixed.push(pair(2, false));
    assert!(!fits(mixed));
    let mut partial = batch(2, true);
    set(&mut partial[0], "out_amount_msat", 5.into());
    assert!(!fits(partial));
}
