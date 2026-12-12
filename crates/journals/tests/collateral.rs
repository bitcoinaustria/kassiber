#[path = "support/exchange_book.rs"]
mod book;
use book::*;
use kassiber_custody::codec::to_json;
use kassiber_journals::collateral::execute;
use kassiber_store::rusqlite::Connection;
use kassiber_transactions::{loans::needs_review, Scope};
use serde_json::{json, Value};

const SCOPE: Scope<'static> = Scope {
    workspace_id: "w",
    profile_id: "p",
};
fn fixture() -> Connection {
    let db = open_book();
    insert_wallet(
        &db,
        "wal",
        "BTC",
        "descriptor",
        json!({"chain":"bitcoin","network":"main"}),
    );
    for (id, day, direction, amount) in [
        ("post", 1, "outbound", BTC),
        ("extra", 2, "outbound", BTC),
        ("back", 3, "inbound", BTC),
        ("rest", 4, "inbound", BTC),
    ] {
        insert_tx(
            &db,
            id,
            "wal",
            id,
            false,
            &format!("2026-03-{day:02}T00:00:00Z"),
            direction,
            amount,
            0,
            if direction == "inbound" {
                "deposit"
            } else {
                "withdrawal"
            },
            "{}",
        );
    }
    db
}
fn review(db: &Connection, id: &str) -> Value {
    to_json(&execute(db, &SCOPE, id, None).unwrap())
}
fn book_choice(db: &Connection, id: &str, index: usize) {
    let plan = review(db, id);
    let digest = plan["choices"][index]["plan_digest"].as_str().unwrap();
    execute(db, &SCOPE, id, Some(digest)).unwrap();
    assert_eq!(
        execute(db, &SCOPE, id, Some(digest)).unwrap_err().code,
        "loan_plan_stale"
    );
}
#[test]
fn confirmed_choices_link_topups_and_releases_atomically() {
    let db = fixture();
    book_choice(&db, "post", 0);
    let preview = review(&db, "back");
    assert_eq!(preview["choices"][0]["match"], "amount");
    let digest = preview["choices"][0]["plan_digest"].as_str().unwrap();
    db.execute_batch("CREATE TRIGGER fail_link BEFORE UPDATE OF loan_id ON loan_legs BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    assert!(execute(&db, &SCOPE, "back", Some(digest)).is_err());
    assert_eq!(preview, review(&db, "back"));
    db.execute_batch("DROP TRIGGER fail_link;").unwrap();
    book_choice(&db, "extra", 1);
    assert_eq!(
        execute(&db, &SCOPE, "back", Some(digest)).unwrap_err().code,
        "loan_plan_stale"
    );
    assert_eq!(review(&db, "post")["remaining_msat"], "200000000000");
    assert!(!needs_review(&db, "p").unwrap());
    book_choice(&db, "back", 0);
    assert_eq!(review(&db, "back")["remaining_msat"], "100000000000");
    assert!(needs_review(&db, "p").unwrap());
    let report = kassiber_reports::execute(
        &db,
        "reports.balance-history",
        &kassiber_envelope::dict::<&str>([]),
    );
    assert_eq!(report.unwrap_err().code, "loan_return_unresolved");
    book_choice(&db, "rest", 0);
    assert!(!needs_review(&db, "p").unwrap());
    assert_eq!(review(&db, "post")["remaining_msat"], "0");
    let loans: i64 = db
        .query_row("SELECT count(DISTINCT loan_id) FROM loan_legs", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(loans, 1);
    run_journals(&db);
    let entries = rows(
        &db,
        "SELECT entry_type, transaction_id, quantity FROM journal_entries
         WHERE entry_type IN ('acquisition','disposal')",
    );
    assert!(entries.is_empty(), "{entries:?}");
    assert!(rows(
        &db,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines"
    )
    .is_empty());
}

#[test]
fn stale_input_version_and_cross_transaction_confirmation_cannot_write() {
    let db = fixture();
    let preview = review(&db, "post");
    let digest = preview["choices"][0]["plan_digest"].as_str().unwrap();
    assert_eq!(
        execute(&db, &SCOPE, "extra", Some(digest))
            .unwrap_err()
            .code,
        "loan_plan_stale"
    );
    db.execute(
        "UPDATE profiles SET journal_input_version=journal_input_version+1",
        [],
    )
    .unwrap();
    assert_eq!(
        execute(&db, &SCOPE, "post", Some(digest)).unwrap_err().code,
        "loan_plan_stale"
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM loan_legs", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn same_amount_is_not_a_match_when_two_loans_are_open() {
    let db = fixture();
    book_choice(&db, "post", 0);
    book_choice(&db, "extra", 0);
    let plan = review(&db, "back");
    let choices = plan["choices"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    assert!(choices.iter().all(|c| c["match"].is_null()));
    book_choice(&db, "back", 1);
    assert_eq!(
        review(&db, "rest")["choices"][0]["source"],
        choices[0]["source"]
    );
}

#[test]
fn local_outpoints_work_in_both_directions_including_a_cached_prefund() {
    let db = fixture();
    db.execute(
        "UPDATE transactions SET amount=99900000000 WHERE id='back'",
        [],
    )
    .unwrap();
    let send = "ab".repeat(32);
    let hop = "dc".repeat(32);
    let back = "ef".repeat(32);
    let output = |n: u64, sats: u64, byte: &str| json!({"n":n,"scriptpubkey":format!("0014{}",byte.repeat(20)),"value_sats":sats});
    let graph = |txid: &str, prev: &str, n: u64, outputs: Vec<Value>| json!({"txid":txid,"vin":[{"txid":prev,"vout":n}],"vout":outputs});
    let deposit = graph(
        &send,
        &"cd".repeat(32),
        0,
        vec![output(0, 100_000_000, "01")],
    );
    let update = |id: &str, txid: &str, g: &Value| {
        db.query_row(
            "UPDATE transactions SET external_id=?,raw_json=? WHERE external_id=? RETURNING id",
            [txid, &g.to_string(), id],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    let id = update("post", &send, &deposit);
    let receipt = |prev: &str, n: u64| graph(&back, prev, n, vec![output(0, 99_900_000, "03")]);
    let ret = update("back", &back, &receipt(&send, 0));
    book_choice(&db, "post", 0);
    let read = || review(&db, &id)["path"].clone();
    let direct = read();
    assert_eq!(review(&db, "back")["choices"][0]["match"], "path");
    assert_eq!(direct["status"], "found", "{direct}");
    assert!(direct["destination"].as_str().unwrap().starts_with("bc1"));
    assert_eq!(direct["receipt"]["transaction_id"], ret, "{direct}");
    assert_eq!(direct["receipt"]["amount_msat"], "99900000000");
    assert!(direct["via"].is_null());
    assert!(!direct.to_string().contains(&back));
    update(&back, &back, &receipt(&send, 1));
    assert!(read()["receipt"].is_null());
    let mut wrong_network = receipt(&send, 0);
    wrong_network["network"] = json!("regtest");
    update(&back, &back, &wrong_network);
    assert!(read()["receipt"].is_null());
    update(&back, &back, &receipt(&hop, 1));
    assert!(read()["receipt"].is_null());
    let prefund = graph(
        &hop,
        &send,
        0,
        vec![output(0, 1000, "04"), output(1, 99_998_000, "02")],
    );
    db.execute("INSERT INTO transaction_graph_cache VALUES(2,'bitcoin','main',?,?,'2025-01-11','2025-01-11')",[&hop,&prefund.to_string()]).unwrap();
    update(&back, &back, &receipt(&send, 0));
    assert!(read()["receipt"].is_null(), "competing spend");
    update(&back, &back, &receipt(&hop, 1));
    let via = read();
    assert_eq!(review(&db, "back")["choices"][0]["match"], "path");
    assert_eq!(via["receipt"], direct["receipt"], "{via}");
    assert_ne!(via["via"], via["destination"]);
    assert!(via["via"].as_str().unwrap().starts_with("bc1"));
    let bump_id = "af".repeat(32);
    let bump = graph(&bump_id, &hop, 0, vec![output(0, 800, "05")]);
    db.execute("INSERT INTO transaction_graph_cache VALUES(2,'bitcoin','main',?,?,'2025-01-11','2025-01-11')",[&bump_id,&bump.to_string()]).unwrap();
    assert_eq!(read(), via, "a different output can fund a fee bump");
    let mut conflicting = receipt(&hop, 1);
    conflicting["vin"][0]["prevout"] = output(1, 99_998_000, "06");
    update(&back, &back, &conflicting);
    assert!(read()["receipt"].is_null(), "conflicting prevout script");
    update(&back, &back, &receipt(&hop, 0));
    assert!(read()["receipt"].is_null());
    let mut split = deposit;
    split["vout"][0] = output(0, 55_000_000, "01");
    split["vout"]
        .as_array_mut()
        .unwrap()
        .push(output(1, 45_000_000, "04"));
    update(&send, &send, &split);
    assert_eq!(read()["status"], "ambiguous");
}
