//! `ui.transactions.review_context` across the evidence book with loans.
//! Replaces the kill-holding test of
//! `tests/test_rust_transaction_review_context.py`.

use serde_json::json;

use crate::desktop::{self, compare, evidence, some, LOANS};
use crate::support::Transcript;

#[test]
fn test_review_bundles_match_wire_bytes() {
    let sandbox = desktop::book();
    let attachments = sandbox.path("state/attachments/p");
    std::fs::create_dir_all(&attachments).unwrap();
    std::fs::write(attachments.join("present.pdf"), b"%PDF").unwrap();
    sandbox.sql(&format!("{}{LOANS}", evidence()));
    let mut t = Transcript::new("review_context/review_bundles");
    let mut args: Vec<_> = ["h", " i ", "j", "k", "l", "m", "a", "c"]
        .iter()
        .map(|reference| json!({"transaction": reference}))
        .collect();
    args.extend([
        json!({"transaction": "h", "history_limit": 1, "include_graph": false,
            "include_privacy": false, "include_evidence": false}),
        json!({"transaction": "i", "history_limit": "99"}),
        json!({"transaction": "j", "history_limit": 2.7}),
    ]);
    let responses = compare(
        &mut t,
        &sandbox,
        "ui.transactions.review_context",
        &some(args),
    );
    assert_eq!(responses[0]["data"]["safety"]["network_contacted"], false);
    // Pin the added interest-only option independently, then compare the
    // rest of each bundle byte-for-byte with the legacy transcript.
    for (index, response) in responses.iter().enumerate() {
        let marks = &response["data"]["loan"]["eligible_mark_types"];
        assert_eq!(
            marks.as_array().unwrap().contains(&json!("interest-paid")),
            matches!(index, 0 | 2 | 7 | 8 | 10)
        );
    }
    t.mask(|wire| {
        wire.replace(
            r#""principal-repaid","interest-paid"]"#,
            r#""principal-repaid"]"#,
        )
    });
    t.finish();
}

#[test]
fn loan_interest_round_trips_between_cli_and_daemon() {
    let sandbox = desktop::book();
    let marked = sandbox
        .machine(&[
            "loans",
            "mark",
            "--txid",
            "c",
            "--as",
            "principal-repaid",
            "--interest-msat",
            "7",
        ])
        .json();
    assert_eq!(marked["data"]["interest_msat"], "7", "{marked}");
    assert_eq!(marked["data"]["principal_msat"], "99994");
    let responses = sandbox.daemon(&[
        json!({"request_id":"read","kind":"ui.loans.list"}),
        json!({"request_id":"invalid","kind":"ui.loans.mark","args":{"txid":"c","as":"principal-repaid","interest_msat":2}}),
        json!({"request_id":"full","kind":"ui.loans.mark","args":{"txid":"c","as":"interest-paid"}})
    ]);
    let read = |i: usize| serde_json::from_str::<serde_json::Value>(&responses[i]).unwrap();
    assert_eq!(read(0)["data"]["marks"][0]["interest_msat"], "7");
    assert_eq!(read(1)["error"]["code"], "validation");
    assert_eq!(
        read(2)["data"]["role"],
        "loan_interest_paid",
        "{responses:?}"
    );
    let list = sandbox.machine(&["loans", "list"]).json();
    assert_eq!(list["data"]["marks"][0]["principal_msat"], "0");
    assert_eq!(list["data"]["marks"][0]["interest_msat"], "100001");
}
