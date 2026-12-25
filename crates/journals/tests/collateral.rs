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
fn mark(db: &Connection, id: &str, mark_as: &str, loan: Option<&str>) {
    kassiber_transactions::loans::execute(
        db,
        &SCOPE,
        &kassiber_transactions::loans::Command::Mark {
            txid: id.into(),
            mark_as: mark_as.into(),
            note: kassiber_pyjson::Value::Null,
            loan_id: loan.map(str::to_owned),
        },
    )
    .unwrap();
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
    let error = report.unwrap_err();
    assert_eq!(error.code, "loan_return_unresolved");
    assert_eq!(
        to_json(error.details.as_ref().unwrap())["transaction_id"],
        "back"
    );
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
fn separate_unlinked_returns_share_one_blocker_with_the_first_target() {
    let db = fixture();
    db.execute_batch(
        "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,role,created_at)
         SELECT id,'w','p',id,'collateral_release',occurred_at FROM transactions
         WHERE id IN ('back','rest')",
    )
    .unwrap();
    let (context, profile) = kassiber_workspace::readiness::scope(&db, None).unwrap();
    let health = kassiber_workspace::readiness::health(&db, &context, profile.as_ref()).unwrap();
    let snapshot = kassiber_journals::report_blockers::snapshot(
        &db,
        health,
        kassiber_envelope::dict::<&str>([]),
    )
    .unwrap();
    let data = to_json(&snapshot);
    assert_eq!(data["ready"], false);
    let mut items = data["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["id"] == "loan_return_unresolved");
    let item = items.next().unwrap();
    assert_eq!(item["group_count"], 2);
    assert_eq!(item["transaction_id"], "back");
    assert!(items.next().is_none());
}

#[test]
fn an_excluded_pledge_opens_the_invalid_entry_even_after_a_return() {
    let db = fixture();
    book_choice(&db, "post", 0);
    book_choice(&db, "back", 0);
    db.execute("UPDATE transactions SET excluded=1 WHERE id='post'", [])
        .unwrap();
    let group = kassiber_transactions::loans::first_unresolved(&db, "p")
        .unwrap()
        .unwrap();
    assert_eq!(group.review_transaction(), Some("post"));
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
fn earlier_returns_cannot_borrow_from_a_later_topup() {
    let db = fixture();
    db.execute_batch(
        "UPDATE transactions SET amount=40000000000 WHERE id='rest';
        UPDATE transactions SET amount=60000000000 WHERE id='back';
        UPDATE transactions SET occurred_at='2026-03-05T00:00:00Z' WHERE id='extra';",
    )
    .unwrap();
    book_choice(&db, "post", 0);
    book_choice(&db, "rest", 0);
    let first = review(&db, "back");
    assert_eq!(first["choices"][0]["after_msat"], "0");
    book_choice(&db, "extra", 1);
    db.execute(
        "UPDATE transactions SET amount=amount+1 WHERE id='back'",
        [],
    )
    .unwrap();
    assert_eq!(
        review(&db, "back")["choices"],
        json!([]),
        "later return would overdraw"
    );
    db.execute_batch("UPDATE transactions SET amount=60000000000, occurred_at='2026-03-01T00:00:00Z' WHERE id='back';").unwrap();
    assert_eq!(
        review(&db, "back")["choices"],
        json!([]),
        "simultaneous pledge"
    );
    db.execute(
        "UPDATE transactions SET occurred_at='2026-03-03T00:00:00Z' WHERE id='back'",
        [],
    )
    .unwrap();
    book_choice(&db, "back", 0);
    assert_eq!(review(&db, "post")["remaining_msat"], BTC.to_string());
}

#[test]
fn reviewing_partial_returns_newest_first_still_reconciles() {
    let db = fixture();
    db.execute_batch(
        "UPDATE transactions SET amount=40000000000 WHERE id='rest';
        UPDATE transactions SET amount=60000000000 WHERE id='back';",
    )
    .unwrap();
    book_choice(&db, "post", 0);
    book_choice(&db, "rest", 0);
    assert!(needs_review(&db, "p").unwrap());
    book_choice(&db, "back", 0);
    assert!(!needs_review(&db, "p").unwrap());
}

#[test]
fn trace_requires_consistent_parents_and_the_receiving_wallets_credit() {
    let db = fixture();
    let send = "ab".repeat(32);
    let receipt = "cd".repeat(32);
    let other = "ef".repeat(32);
    let script = |byte: &str| format!("0014{}", byte.repeat(20));
    let post = json!({"vin":[{"txid":other,"vout":0}],
        "vout":[{"n":0,"scriptpubkey":script("01"),"value_sats":100_000_000}]});
    db.execute(
        "UPDATE transactions SET external_id=?,raw_json=? WHERE id='post'",
        [&send, &post.to_string()],
    )
    .unwrap();
    book_choice(&db, "post", 0);
    let save = |g: &Value| {
        db.execute(
            "UPDATE transactions SET external_id=?,raw_json=? WHERE id='back'",
            [&receipt, &g.to_string()],
        )
        .unwrap();
        review(&db, "back")["choices"][0].clone()
    };
    let mut g = json!({"vin":[{"txid":send,"vout":0}],
        "vout":[{"n":0,"scriptpubkey":script("02"),"value_sats":40_000_000},
                {"n":1,"scriptpubkey":script("03"),"value_sats":60_000_000}],
        "observer_owned_scripts":[script("02"),script("03")]});
    assert_eq!(save(&g)["match"], "path");
    g["observer_owned_scripts"] = json!([script("02")]);
    assert!(save(&g)["match"].is_null());
    g["observer_owned_scripts"] = json!([script("02"), script("03")]);
    g["tx"] = g.clone();
    g["vin"][0]["txid"] = json!(other);
    assert!(save(&g)["match"].is_null(), "conflicting wrapper");
    g["vin"][0] = json!({});
    assert_eq!(save(&g)["match"], "path", "enriched input");
    g["tx"] = Value::Null;
    g["vin"] = json!([{"txid":other,"vout":0},{"txid":other,"vout":1}]);
    let manual = save(&g);
    assert!(manual["match"].is_null());
    assert_eq!(manual["source"], "post");
    assert_eq!(save(&json!({}))["match"], "amount");
}

#[test]
fn only_ownership_on_the_pledges_network_excludes_change() {
    let db = fixture();
    let script = format!("0014{}", "01".repeat(20));
    let post = json!({"vin":[{"txid":"ef".repeat(32),"vout":0}],
        "vout":[{"n":0,"scriptpubkey":script,"value_sats":100_000_000}]});
    db.execute(
        "UPDATE transactions SET external_id=?,raw_json=? WHERE id='post'",
        ["ab".repeat(32), post.to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,script_pubkey,first_seen_at,last_seen_at)
        VALUES('utxo','w','p','wal','liquid','liquidv1','L-BTC',1,'tx',0,'tx:0','confirmed',?,'now','now')",[&script]).unwrap();
    let status = || review(&db, "post")["path"]["status"].clone();
    assert_eq!(status(), "found");
    db.execute_batch("UPDATE wallet_utxos SET chain='bitcoin',asset='BTC',network='testnet';")
        .unwrap();
    assert_eq!(status(), "found");
    db.execute_batch("UPDATE wallet_utxos SET network='mainnet';")
        .unwrap();
    assert_eq!(status(), "ambiguous");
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

#[test]
fn a_collateral_return_that_is_short_blocks_comparisons() {
    // One coin bought and pledged; what comes back differs per case.
    let compare = |returned: i64| {
        let db = fixture();
        db.execute_batch(&format!(
            "DELETE FROM transactions WHERE id='rest';
             UPDATE transactions SET direction='inbound',kind='buy',
                 occurred_at='2026-02-01T00:00:00Z',confirmed_at=NULL WHERE id='extra';
             UPDATE transactions SET amount={returned} WHERE id='back';
             UPDATE transactions SET fiat_rate=50000,fiat_rate_exact='50000';
             INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,loan_id,role,created_at)
             VALUES('l1','w','p','post','loan','collateral_lock','2026-03-01T00:00:00Z'),
                   ('l2','w','p','back','loan','collateral_release','2026-03-03T00:00:00Z');"
        ))
        .unwrap();
        run_journals(&db);
        let args = kassiber_envelope::dict([(
            "compare",
            kassiber_envelope::s(r#"[{"name":"own","pool":"wallet"}]"#),
        )]);
        kassiber_journals::comparison::dispatch(
            &db,
            "profiles.settings",
            &args,
            &kassiber_setup::SystemSources,
        )
        .map(|_| ())
        .map_err(|error| error.code)
    };
    assert_eq!(compare(BTC), Ok(()));
    assert_eq!(compare(BTC / 10 * 9), Err("comparison_blocked".to_owned()));
}

#[test]
fn a_borrowed_mark_can_be_rebooked_as_collateral_without_joining_its_old_loan() {
    let db = fixture();
    mark(&db, "post", "collateral", Some("old"));
    mark(&db, "extra", "principal-repaid", Some("old"));
    let plan = review(&db, "extra");
    assert_eq!(plan["choices"].as_array().unwrap().len(), 2);
    assert_eq!(plan["choices"][0]["after_msat"], "100000000000");
    // New collateral: the mark is replaced and the open pledge stays as it was.
    book_choice(&db, "extra", 0);
    let marks = rows(
        &db,
        "SELECT role, COALESCE(loan_id,''), 0 FROM loan_legs
         WHERE transaction_id='extra' AND deleted_at IS NULL",
    );
    assert_eq!(marks.len(), 1);
    assert_eq!(review(&db, "extra")["remaining_msat"], "100000000000");
    assert_eq!(review(&db, "post")["remaining_msat"], "100000000000");
    // A collateral mark, unlike a borrowed one, still reserves its transaction.
    assert!(review(&db, "extra")["choices"]
        .as_array()
        .unwrap()
        .is_empty());
}
