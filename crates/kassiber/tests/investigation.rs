//! Offline investigation benchmark. Only observations enter the disposable book.
//! The oracle below is never supplied to a tool or a provider.
#![cfg(feature = "test-harness")]

#[path = "black_box/support.rs"]
mod support;

use serde_json::{json, Value};
use support::Sandbox;

fn book() -> Sandbox {
    let mut book = Sandbox::book(include_str!("investigation/observations.sql"));
    book.journal_clock("2026-03-04T05:06:07Z")
        .set("KASSIBER_TEST_NO_EGRESS", "strict")
        .set("KASSIBER_NO_EGRESS", "1");
    let file = book.path("statement.csv");
    std::fs::write(&file, "Buchungsdatum;Empfänger;Verwendungszweck;Betrag;Währung\n03.03.2025;PRIVATE-BANK-A;Bitstamp deposit;-600,00;EUR\n04.03.2025;PRIVATE-BANK-B;Bitstamp top up;-600,00;EUR\n").unwrap();
    let result = book
        .machine(&[
            "documents",
            "import-statement",
            "--file",
            file.to_str().unwrap(),
            "--account",
            "AT611904300234573201",
        ])
        .json();
    assert_eq!(result["data"]["lines_new"], 2, "{result}");
    book
}

fn read(book: &Sandbox, name: &str, arguments: Value, full: bool) -> Value {
    let lines = book.daemon(&[json!({"request_id":"read","kind":"test.ai_tool","args":{
        "name":name,"arguments":arguments,"call_id":"read","state":{
            "scope_workspace_id":"w","scope_profile_id":"p","provider_kind":"remote",
            "provider_full_access":full,"read_maintenance":"disabled","auto_sync_attempted":true
        }
    }})]);
    let record: Value = serde_json::from_str(&lines[0]).unwrap();
    let result: Value =
        serde_json::from_str(record["data"]["output"].as_str().expect("tool output")).unwrap();
    for marker in ["PRIVATE-", "OUTSIDE"] {
        assert!(!result.to_string().contains(marker), "disclosed {marker}");
    }
    result
}

#[test]
fn baseline_review_needs_more_than_one_round_and_bank_evidence_is_ambiguous() {
    let book = book();
    let before = book.dump();
    let page = read(&book, "ui_review_cases", json!({"limit": 1}), false);
    assert_eq!(page["ok"], true, "{page}");
    let data = &page["envelope"]["data"];
    assert_eq!(data["cases"].as_array().unwrap().len(), 1);
    assert!(data["next_cursor"].is_string());
    let stored = read(&book, "ui_journals_quarantine_groups", json!({}), false);
    assert_eq!(stored["ok"], true, "{stored}");
    assert_eq!(
        stored["envelope"]["data"]["reason"],
        "journals_never_processed"
    );
    let bank = read(
        &book,
        "ui_source_funds_bank_lines_suggest",
        json!({"transaction":"a1"}),
        false,
    );
    assert_eq!(bank["ok"], true, "{bank}");
    assert_eq!(bank["envelope"]["data"]["suggestions"], json!([]));
    assert!(bank["envelope"]["data"]["unmatched"]
        .as_array()
        .unwrap()
        .contains(&json!({"transaction_id":"a1","reason":"ambiguous"})));
    let all = read(&book, "ui_review_cases", json!({}), true);
    let cases = all["envelope"]["data"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 7);
    for (id, reason) in [
        ("d3", "privacy_hop_unresolved"),
        ("a4", "missing_spot_price"),
        ("a5", "missing_spot_price"),
    ] {
        assert!(cases
            .iter()
            .any(|row| row["transaction_id"] == id && row["reason"] == reason));
    }
    assert_eq!(book.dump(), before);
}

fn investigate(book: &Sandbox, args: Value, full: bool) -> Value {
    let output = read(book, "ui_review_cases", args, full);
    assert_eq!(output["ok"], true, "{output}");
    output["envelope"]["data"].clone()
}

#[test]
fn live_groups_page_across_restarts_and_keep_the_owner_in_control() {
    let book = book();
    let before = book.dump();
    let filters = json!({"asset":"BTC", "direction":"inbound", "from_date":"2025-04-01","through_date":"2025-05-03"});
    let args = json!({"investigation":filters,"limit":1});
    let summary = investigate(&book, args.clone(), false);
    assert_eq!(summary["coverage"]["matching_roots"], 2, "{summary}");
    assert_eq!(summary["coverage"]["matching_groups"], 1);
    let group = &summary["findings"][0];
    assert_eq!(group["status"], "unresolved");
    assert_eq!(group["amount_msat"], "799998000");
    assert_eq!(group["case_count"], 2);
    let mut drill = args;
    drill["investigation"]["finding_id"] = group["finding_id"].clone();
    let first = investigate(&book, drill.clone(), true);
    assert_eq!(first["cases"][0]["transaction_id"], "d1");
    assert_eq!(first["coverage"]["remaining"], 1);
    drill["cursor"] = first["next_cursor"].clone();
    let last = investigate(&book, drill.clone(), false);
    assert_eq!(last["cases"][0]["transaction_id"], "d2");
    assert_eq!(last["next_cursor"], Value::Null);
    let selected = json!([first["cases"][0]["case_id"], last["cases"][0]["case_id"]]);
    let handoff = read(
        &book,
        "ui_review_request_input",
        json!({
            "action":"import_history", "case_ids":selected, "expected_input_version":summary["input_version"]
        }),
        false,
    );
    assert_eq!(handoff["ok"], true, "{handoff}");
    assert_eq!(
        handoff["envelope"]["data"]["cases"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(book.dump(), before);

    let mut changed = drill.clone();
    changed["investigation"]["from_date"] = json!("2025-04-02");
    assert_eq!(
        read(&book, "ui_review_cases", changed, true)["reason"],
        "review_cursor_stale"
    );
    book.sql("UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p'");
    assert_eq!(
        read(&book, "ui_review_cases", drill, false)["reason"],
        "review_cursor_stale"
    );
}

#[test]
fn filters_and_cursor_bind_the_live_snapshot() {
    let book = book();
    for invalid in [
        json!({"query":"SELECT 1"}),
        json!({"asset":"BTC OR 1"}),
        json!({"from_date":"2025-02-29"}),
        json!({"from_date":"2025-06-01","through_date":"2025-05-01"}),
    ] {
        assert_eq!(
            read(
                &book,
                "ui_review_cases",
                json!({"investigation":invalid}),
                false
            )["reason"],
            "validation"
        );
    }
    let first = investigate(&book, json!({"investigation":{},"limit":1}), false);
    assert_eq!(first["coverage"]["matching_roots"], 7);
    assert_eq!(first["coverage"]["matching_groups"], 5);
    assert_eq!(first["coverage"]["remaining"], 4);
    let next = json!({"investigation":{}, "cursor":first["next_cursor"]});
    let last = investigate(&book, next.clone(), false);
    assert_eq!(last["findings"].as_array().unwrap().len(), 4);
    assert!(last["findings"]
        .as_array()
        .unwrap()
        .iter()
        .all(|finding| finding["finding_id"] != first["findings"][0]["finding_id"]));
    assert_eq!(last["next_cursor"], Value::Null);
    let mut tampered = next.clone();
    tampered["cursor"] = json!(format!("2{}", &first["next_cursor"].as_str().unwrap()[1..]));
    assert_eq!(
        read(&book, "ui_review_cases", tampered, false)["reason"],
        "review_cursor_stale"
    );
    book.sql("UPDATE settings SET value='abcdefabcdefabcdefabcdefabcdefab' WHERE key='database_instance_id'");
    assert_eq!(
        read(&book, "ui_review_cases", next, false)["reason"],
        "review_cursor_stale"
    );
}

#[cfg(unix)]
#[test]
fn manual_and_restricted_read_grant_agree_and_revocation_wins() {
    use std::os::unix::fs::PermissionsExt;
    let book = book();
    let access = book.path("agents.json");
    std::fs::write(
        &access,
        r#"{"agent_access":"restricted","grant":"read","mcp_enabled":true,"schema_version":1}"#,
    )
    .unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    let before = book.dump();
    let cli = book
        .machine(&["review", "cases", "--investigate", r#"{"asset":"ETH"}"#])
        .json();
    assert_eq!(
        cli["data"]["findings"][0]["amount_msat"], "1000000000",
        "{cli}"
    );
    let call = || {
        book.machine(&[
            "mcp",
            "call",
            "--workspace",
            "w",
            "--profile",
            "p",
            "--tool",
            "review_cases",
            "--arguments",
            r#"{"investigation":{"asset":"ETH"}}"#,
        ])
        .json()
    };
    let mcp = call();
    assert_eq!(
        mcp["data"]["data"]["findings"], cli["data"]["findings"],
        "{mcp}"
    );
    assert_eq!(book.dump(), before);
    std::fs::write(
        &access,
        r#"{"agent_access":"restricted","grant":"read","mcp_enabled":false,"schema_version":1}"#,
    )
    .unwrap();
    let refused = call();
    assert!(refused["error"]["code"].is_string(), "{refused}");
    assert!(refused.get("data").is_none());
}

#[test]
fn matching_evidence_invalidates_references_even_at_the_same_input_version() {
    let book = book();
    let query = json!({"asset":"BTC","direction":"inbound","reason":"missing_spot_price"});
    let old = investigate(&book, json!({"investigation":query}), true);
    // Simulate corrected observations without an input-version bump. Cross the
    // exact range of a JSON double with an odd number of integer units.
    book.sql("UPDATE transactions SET amount=9007199254740993 WHERE id='d1'");
    let fresh = investigate(&book, json!({"investigation":query}), true);
    assert_eq!(old["input_version"], fresh["input_version"]);
    assert_eq!(fresh["findings"][0]["amount_msat"], "9007199654739993");
    let mut stale = query;
    stale["finding_id"] = old["findings"][0]["finding_id"].clone();
    assert_eq!(
        read(
            &book,
            "ui_review_cases",
            json!({"investigation":stale}),
            false
        )["reason"],
        "review_cursor_stale"
    );
}
