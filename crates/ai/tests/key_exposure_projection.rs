//! `ui_reports_key_exposure`'s projection (docs/reference/key-exposure.md#assistant-and-mcp):
//! counts and amounts reach the assistant, chain identities never do.
use kassiber_ai::key_exposure::key_exposure_for_ai;
use kassiber_pyjson::{dumps, Options, Value};

fn py(text: &str) -> Value {
    kassiber_pytext::loads(text).unwrap()
}

fn text(value: &Value) -> String {
    dumps(value, &Options::new()).unwrap()
}

/// The value at a `/`-separated path of keys and list indexes, as JSON text.
fn at(value: &Value, path: &str) -> String {
    let mut here = value;
    for part in path.split('/') {
        here = match (here, part.parse::<usize>()) {
            (Value::List(items), Ok(index)) => &items[index],
            _ => kassiber_envelope::get(here, part).unwrap_or_else(|| panic!("{path}")),
        };
    }
    text(here)
}

fn report() -> String {
    r#"{
        "schema_version": 1,
        "options": {"taproot_exposed": true},
        "profile": {"id": "p", "label": "Private"},
        "scope": {"wallet": null},
        "summary": {
            "state": "in_danger", "address_count": 3, "in_danger_count": 1,
            "reused_funded_count": 1, "reused_count": 0, "clean_count": 1,
            "exposed_key_count": 2, "funded_msat": "7000", "in_danger_msat": "5000",
            "reused_funded_msat": "2000", "in_danger_spent_count": 1,
            "in_danger_spent_msat": "5000", "in_danger_on_receive_count": 0,
            "in_danger_on_receive_msat": "0", "clean_funded_count": 0,
            "clean_funded_msat": "0", "script_type_counts": {"p2wpkh": 2, "p2tr": 1},
            "future_field": "bc1qfuture"
        },
        "coverage": {
            "local_only": true, "egress": "none", "transactions": 4,
            "transactions_with_graph": 4, "transactions_without_graph": 0,
            "transactions_without_ownership": 0, "transactions_retracted": 0,
            "transactions_other_chain": 0, "transactions_custodial": 0,
            "transactions_unreadable": 0, "inventory_outputs": 0,
            "inventory_unreadable": 0, "transactions_replaced": 0,
            "amount_conflicts": 0, "complete": true, "future_field": "bc1qfuture"
        },
        "addresses": [
            {
                "network": "main", "address": "bc1qdanger", "script_pubkey": "0014aa",
                "script_type": "p2wpkh", "status": "in_danger", "exposure": "spent",
                "public_key": "02bb", "public_key_encoding": "compressed",
                "receive_count": 2, "spend_count": 1, "funded_output_count": 1,
                "received_msat": "9000", "funded_msat": "5000",
                "first_seen_at": "2026-01-01T00:00:00Z", "last_seen_at": "2026-02-01T00:00:00Z",
                "wallets": [{"id": "w1", "label": "Hot"}, {"id": "w2", "label": "Watch"}],
                "outputs": [{"outpoint": "ab:0", "amount_msat": "4000", "spent": true,
                             "spent_by": "cd", "occurred_at": "2026-01-01T00:00:00Z"}]
            },
            {
                "network": "main", "address": "bc1preused", "script_pubkey": "5120cc",
                "script_type": "p2tr", "status": "reused_funded", "exposure": "on_receive",
                "public_key": "dd", "public_key_encoding": "x_only",
                "receive_count": 2, "spend_count": 0, "funded_output_count": 2,
                "received_msat": "2000", "funded_msat": "2000",
                "wallets": [{"id": "w1", "label": "Hot"}], "outputs": []
            },
            {
                "network": "main", "address": "bc1qclean", "script_pubkey": "0014ee",
                "script_type": "p2wpkh", "status": "clean", "exposure": "hidden",
                "public_key": null, "receive_count": 1, "spend_count": 1,
                "funded_output_count": 0, "received_msat": null, "funded_msat": null,
                "wallets": [{"id": "w2", "label": "Watch"}], "outputs": []
            }
        ]
    }"#
    .to_owned()
}

#[test]
fn no_chain_identity_or_unlisted_field_reaches_the_assistant() {
    let text = text(&key_exposure_for_ai(&py(&report())));
    for secret in [
        "bc1q",
        "bc1p",
        "0014",
        "5120",
        "02bb",
        "\"dd\"",
        "ab:0",
        "\"cd\"",
        "2026-",
        "Private",
        "future_field",
        "\"addresses\"",
        "\"outpoint\"",
        "\"public_key\"",
        "\"script_pubkey\"",
    ] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
}

#[test]
fn the_summary_and_coverage_pass_and_wallets_are_tallied() {
    let out = key_exposure_for_ai(&py(&report()));
    let is = |path: &str, want: &str| assert_eq!(at(&out, path), want, "{path}");
    is("summary/in_danger_msat", "\"5000\"");
    is("summary/script_type_counts/p2tr", "1");
    is("coverage/complete", "true");
    is("options/taproot_exposed", "true");
    is("scope/wallet", "null");
    let Some(Value::List(wallets)) = kassiber_envelope::get(&out, "wallets") else {
        panic!("wallets");
    };
    assert_eq!(wallets.len(), 2);
    is("wallets/0/id", "\"w1\"");
    is("wallets/0/label", "\"Hot\"");
    is("wallets/0/address_count", "2");
    is("wallets/0/in_danger_count", "1");
    is("wallets/0/reused_funded_count", "1");
    is("wallets/0/clean_count", "0");
    is("wallets/0/exposed_key_count", "2");
    is("wallets/0/funded_msat", "\"7000\"");
    is("wallets/0/in_danger_msat", "\"5000\"");
    is("wallets/0/reused_funded_msat", "\"2000\"");
    is(
        "wallets/0/script_type_counts",
        "{\"p2tr\": 1, \"p2wpkh\": 1}",
    );
    // The address both wallets watch counts for each; an unknown amount makes
    // the wallet's funded total unknown.
    is("wallets/1/address_count", "2");
    is("wallets/1/in_danger_count", "1");
    is("wallets/1/clean_count", "1");
    is("wallets/1/exposed_key_count", "1");
    is("wallets/1/funded_msat", "null");
    is("wallets/1/in_danger_msat", "\"5000\"");
}

#[test]
fn a_scoped_report_names_only_the_wallets_id_and_label() {
    let payload = report().replace(
        r#""scope": {"wallet": null}"#,
        r#""scope": {"wallet": {"id": "w1", "label": "Hot", "kind": "xpub"}}"#,
    );
    let out = key_exposure_for_ai(&py(&payload));
    assert_eq!(at(&out, "scope/wallet"), r#"{"id": "w1", "label": "Hot"}"#);
}

fn offered(messages: &str, screen: Option<&str>, profile: &str) -> bool {
    let messages = match py(messages) {
        Value::List(items) => items,
        other => panic!("{other:?}"),
    };
    let screen = screen.map(py);
    let screen = kassiber_ai::chat::args::screen_context(screen.as_ref())
        .unwrap()
        .expect("a screen context");
    kassiber_ai::select::build_responses_tools(Some(&messages), Some(&screen), Some(profile))
        .unwrap()
        .iter()
        .any(|tool| tool.name == "ui.reports.key_exposure")
}

/// The page asks under its own route; the focused profile offers the tool there
/// and for key-exposure questions asked anywhere, in English and German.
#[test]
fn the_tool_is_offered_on_its_page_and_for_its_questions() {
    let page = r#"{"route": "/key-exposure", "capabilities": ["privacy"]}"#;
    let elsewhere = r#"{"route": "/overview"}"#;
    let ask = |text: &str| format!(r#"[{{"role": "user", "content": "{text}"}}]"#);
    assert!(offered(&ask("What does this mean?"), Some(page), "scoped"));
    for question in [
        "Do I have reused addresses?",
        "Check my key exposure",
        "Am I ready for Q-day?",
        "Habe ich wiederverwendete Adressen?",
    ] {
        assert!(
            offered(&ask(question), Some(elsewhere), "scoped"),
            "{question}"
        );
    }
    // A question for another area does not offer it (balances are reports, an area it is in).
    assert!(!offered(
        &ask("Show my loans"),
        Some(r#"{"route": "/transfers"}"#),
        "scoped"
    ));
}
