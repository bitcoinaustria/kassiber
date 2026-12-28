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
            expected_payment_msat: None,
            interest_msat: None,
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
    let data = review(&db, "post");
    assert_eq!(data["history"].as_array().unwrap().len(), 2);
    assert_eq!(data["review"], true);
    assert!(data["remaining_msat"].is_null());
    assert_eq!(data["changes"], json!([]));
    assert_eq!(
        execute(&db, &SCOPE, "post", Some("stale"))
            .unwrap_err()
            .code,
        "loan_plan_stale"
    );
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

fn action(plan: &Value, kind: &str, target: Option<&str>) -> Value {
    plan["choices"]
        .as_array()
        .into_iter()
        .chain(plan["changes"].as_array())
        .flatten()
        .find(|v| v["action"] == kind && target.is_none_or(|id| v["source"] == id))
        .unwrap_or_else(|| panic!("no {kind} for {target:?} in {plan}"))
        .clone()
}

fn apply(db: &Connection, id: &str, choice: &Value, name: Option<&str>) {
    let digest = choice["plan_digest"].as_str().unwrap();
    kassiber_journals::collateral::execute_named(db, &SCOPE, id, Some(digest), name).unwrap();
    assert_eq!(
        execute(db, &SCOPE, id, Some(digest)).unwrap_err().code,
        "loan_plan_stale"
    );
}

#[test]
fn named_loans_and_many_topups_move_only_the_confirmed_payment() {
    let db = fixture();
    for (id, month) in [("jan", 1), ("feb", 2), ("post", 3)] {
        if id != "post" {
            insert_tx(
                &db,
                id,
                "wal",
                id,
                false,
                &format!("2026-{month:02}-01T00:00:00Z"),
                "outbound",
                BTC,
                0,
                "withdrawal",
                "{}",
            );
        }
        let choice = action(&review(&db, id), "new", None);
        apply(
            &db,
            id,
            &choice,
            Some(if month == 3 { "March" } else { "Same name" }),
        );
    }
    for i in 1..=8 {
        let id = format!("add{i}");
        insert_tx(
            &db,
            &id,
            "wal",
            &id,
            false,
            &format!("2026-03-01T{i:02}:00:00Z"),
            "outbound",
            1001,
            1,
            "withdrawal",
            "{}",
        );
        db.execute(
            "UPDATE transactions SET amount_includes_fee=1 WHERE id=?",
            [&id],
        )
        .unwrap();
        let plan = review(&db, &id);
        assert_eq!(plan["choices"].as_array().unwrap().len(), 4);
        apply(&db, &id, &action(&plan, "topup", Some("post")), None);
    }
    let old = review(&db, "add8");
    assert_eq!(old["history"].as_array().unwrap().len(), 9);
    assert_eq!(old["history"][8]["amount_msat"], "1000");
    assert_eq!(old["remaining_msat"], "100000008000");
    assert_eq!(old["without_msat"], "100000007000");
    let other = action(&old, "topup", Some("feb"));
    assert_eq!(other["name"], "Same name");
    assert_eq!(other["after_msat"], "100000001000");
    assert!(old["changes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["action"] != "topup" || v["source"] != "post"));
    db.execute(
        "UPDATE loan_legs SET note='preserved' WHERE transaction_id='add8'",
        [],
    )
    .unwrap();
    apply(&db, "add8", &other, None);
    assert_eq!(review(&db, "jan")["remaining_msat"], "100000000000");
    assert_eq!(review(&db, "post")["name"], "March");
    assert_eq!(review(&db, "post")["remaining_msat"], old["without_msat"]);
    assert_eq!(review(&db, "add8")["remaining_msat"], other["after_msat"]);
    assert_eq!(
        db.query_row(
            "SELECT note FROM loan_legs WHERE transaction_id='add8' AND deleted_at IS NULL",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "preserved"
    );
    apply(
        &db,
        "add8",
        &action(&review(&db, "add8"), "new", None),
        Some("Split"),
    );
    assert_eq!(review(&db, "add8")["name"], "Split");
    assert_eq!(review(&db, "feb")["name"], "Same name");
    apply(
        &db,
        "add8",
        &action(&review(&db, "add8"), "remove", None),
        None,
    );
    assert!(review(&db, "add8")["history"].is_null());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM settings WHERE value='Split'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn corrections_protect_dependent_returns_and_recheck_report_holds() {
    let db = fixture();
    book_choice(&db, "post", 0);
    book_choice(&db, "extra", 1);
    book_choice(&db, "back", 0);
    assert!(review(&db, "post")["review"] == true);
    let old = action(&review(&db, "extra"), "remove", None);
    book_choice(&db, "rest", 0);
    assert_eq!(
        execute(&db, &SCOPE, "extra", old["plan_digest"].as_str())
            .unwrap_err()
            .code,
        "loan_plan_stale"
    );
    let blocked = review(&db, "extra");
    assert_eq!(blocked["dependent_returns"], true);
    assert!(blocked["changes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["action"] == "rename"));
    let release = review(&db, "rest");
    assert_eq!(release["without_review"], true);
    apply(&db, "rest", &action(&release, "remove", None), None);
    assert!(needs_review(&db, "p").unwrap());
    apply(
        &db,
        "extra",
        &action(&review(&db, "extra"), "remove", None),
        None,
    );
    assert!(!needs_review(&db, "p").unwrap());
    assert_eq!(review(&db, "post")["remaining_msat"], "0");
}

#[test]
fn invalid_name_rolls_back_and_a_rename_does_not_replace_a_mark() {
    use kassiber_journals::collateral::execute_named;
    let db = fixture();
    let plan = review(&db, "post");
    for name in ["two\nlines", &"x".repeat(81)] {
        assert_eq!(
            execute_named(
                &db,
                &SCOPE,
                "post",
                plan["choices"][0]["plan_digest"].as_str(),
                Some(name)
            )
            .unwrap_err()
            .code,
            "validation"
        );
        assert_eq!(review(&db, "post"), plan);
    }
    book_choice(&db, "post", 0);
    let rename = action(&review(&db, "post"), "rename", None);
    apply(&db, "post", &rename, Some("  März 2025  "));
    assert_eq!(review(&db, "post")["name"], "März 2025");
    assert_eq!(
        db.query_row("SELECT count(*) FROM loan_legs", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    apply(
        &db,
        "post",
        &action(&review(&db, "post"), "rename", None),
        Some(""),
    );
    assert!(review(&db, "post")["name"].is_null());
}

#[test]
fn shared_writes_cannot_replace_or_remove_a_required_top_up() {
    use kassiber_transactions::loans::{self, Command};
    let db = fixture();
    book_choice(&db, "post", 0);
    book_choice(&db, "extra", 1);
    book_choice(&db, "back", 0);
    book_choice(&db, "rest", 0);
    let before = review(&db, "extra");
    for cmd in [
        Command::Mark {
            expected_payment_msat: None,
            interest_msat: None,
            txid: "extra".into(),
            mark_as: "principal-repaid".into(),
            note: kassiber_pyjson::Value::Null,
            loan_id: None,
        },
        Command::Unmark {
            txid: "extra".into(),
        },
    ] {
        assert_eq!(
            loans::execute(&db, &SCOPE, &cmd).unwrap_err().code,
            "loan_review_required"
        );
        assert_eq!(review(&db, "extra"), before);
    }
}

#[test]
fn excessive_returns_can_be_repaired_one_by_one_without_lifting_the_hold_early() {
    let db = fixture();
    mark(&db, "post", "collateral", Some("a"));
    db.execute(
        "UPDATE transactions SET amount=amount*2 WHERE direction='inbound'",
        [],
    )
    .unwrap();
    for id in ["back", "rest"] {
        mark(&db, id, "returned", Some("a"));
    }
    for id in ["back", "rest"] {
        assert!(needs_review(&db, "p").unwrap());
        let plan = review(&db, id);
        assert_eq!(plan["without_review"], id == "back");
        apply(&db, id, &action(&plan, "remove", None), None);
    }
    assert!(!needs_review(&db, "p").unwrap());
}

mod joint {
    use super::*;
    use kassiber_custody::codec::from_json;
    use kassiber_journals::collateral::{apply_correction, review_correction};
    use kassiber_store::WriteLock;

    fn paid() -> Connection {
        let db = fixture();
        for (id, kind) in [
            ("post", "collateral"),
            ("extra", "collateral"),
            ("back", "returned"),
            ("rest", "returned"),
        ] {
            mark(&db, id, kind, Some("one"));
        }
        db.execute_batch("UPDATE loan_legs SET note='keep me' WHERE transaction_id='extra'")
            .unwrap();
        db
    }
    fn preview(db: &Connection, edits: Value) -> Value {
        to_json(&review_correction(db, &SCOPE, "extra", &from_json(&edits).unwrap()).unwrap())
    }
    fn save(db: &Connection, edits: Value, digest: &str) -> bool {
        let lock = WriteLock::begin(db, "test_correction").unwrap();
        let ok =
            apply_correction(&lock, &SCOPE, "extra", &from_json(&edits).unwrap(), digest).is_ok();
        lock.commit().unwrap();
        ok
    }
    #[test]
    fn moves_topup_and_later_return_together_without_touching_other_legs() {
        let db = paid();
        let partial = preview(&db, json!({"extra":"new"}));
        assert!(partial["plan_digest"].is_null());
        assert_eq!(partial["effects"][0]["short"]["transaction"], "rest");
        assert_eq!(partial["effects"][0]["short"]["msat"], BTC.to_string());
        assert!(!save(&db, json!({"extra":"new"}), "fake"));
        let changes = json!({"extra":"new","rest":"new"});
        let plan = preview(&db, changes.clone());
        assert_eq!(plan["effects"][1]["after_msat"], "0");
        assert_eq!(
            plan["effects"][0]["posted_before_msat"],
            (2 * BTC).to_string()
        );
        assert_eq!(plan["effects"][0]["posted_after_msat"], BTC.to_string());
        assert_eq!(plan["effects"][1]["posted_after_msat"], BTC.to_string());
        assert_eq!(review(&db, "extra")["history"].as_array().unwrap().len(), 4);
        let token = plan["plan_digest"].as_str().unwrap();
        assert!(!save(&db, json!({"extra":"new","back":"new"}), token));
        assert!(save(&db, changes.clone(), token));
        assert!(!save(&db, changes, token));
        assert_eq!(review(&db, "post")["history"][1]["transaction"], "back");
        assert_eq!(review(&db, "extra")["history"][1]["transaction"], "rest");
        assert_eq!(review(&db, "extra")["history"][0]["kind"], "initial");
        assert!(!needs_review(&db, "p").unwrap());
        assert_eq!(
            db.query_row(
                "SELECT note FROM loan_legs WHERE transaction_id='extra' AND deleted_at IS NULL",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "keep me"
        );
    }

    #[test]
    fn invalid_order_stays_blocked_even_if_the_final_sum_is_zero() {
        let db = paid();
        db.execute_batch(
            "UPDATE transactions SET occurred_at='2026-03-03T00:00:00Z' WHERE id='extra'",
        )
        .unwrap();
        let p = preview(&db, json!({"extra":"new","back":"new"}));
        assert!(p["plan_digest"].is_null());
        assert_eq!(p["effects"][1]["short"]["transaction"], "back");
        assert!(preview(&db, json!({"extra":"new","rest":"new"}))["plan_digest"].is_string());
    }

    #[test]
    fn only_source_payments_and_reviewed_destinations_are_accepted() {
        let db = paid();
        for edits in [
            json!({"unknown":"remove"}),
            json!({"extra":{"existing":"post"}}),
            json!({"extra":{"existing":"unknown"}}),
            json!({"extra":{"amount":1}}),
        ] {
            assert!(review_correction(&db, &SCOPE, "extra", &from_json(&edits).unwrap()).is_err());
        }
        assert!(preview(&db, json!({}))["plan_digest"].is_null());
        let edits = json!({"extra":"new","rest":"remove"});
        let p = preview(&db, edits.clone());
        let token = p["plan_digest"].as_str().unwrap();
        db.execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1")
            .unwrap();
        assert!(!save(&db, edits.clone(), token));
        let p = preview(&db, edits.clone());
        assert!(save(&db, edits, p["plan_digest"].as_str().unwrap()));
        assert_eq!(review(&db, "extra")["remaining_msat"], BTC.to_string());
        assert!(review(&db, "rest")["history"].is_null());
    }

    #[test]
    fn late_failure_rolls_back_notes_links_and_version_even_if_outer_writer_commits() {
        let db = paid();
        let edits = json!({"extra":"new","rest":"new"});
        let p = preview(&db, edits.clone());
        db.execute_batch(
            "CREATE TRIGGER reject_last BEFORE INSERT ON loan_legs WHEN NEW.transaction_id='rest'
             BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        )
        .unwrap();
        let token = p["plan_digest"].as_str().unwrap();
        assert!(!save(&db, edits.clone(), token));
        assert_eq!(preview(&db, edits.clone())["plan_digest"], token);
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM loan_legs", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            4
        );
        db.execute_batch("DROP TRIGGER reject_last").unwrap();
        assert!(save(&db, edits, token));
    }

    #[test]
    fn earlier_topup_repairs_a_short_destination() {
        let db = fixture();
        mark(&db, "post", "collateral", Some("source"));
        mark(&db, "extra", "collateral", Some("source"));
        insert_tx(
            &db,
            "target",
            "wal",
            "target",
            false,
            "2026-03-01T10:00:00Z",
            "outbound",
            BTC,
            0,
            "withdrawal",
            "{}",
        );
        mark(&db, "target", "collateral", Some("target"));
        mark(&db, "back", "returned", Some("target"));
        mark(&db, "rest", "returned", Some("target"));
        assert!(needs_review(&db, "p").unwrap());
        let edits = json!({"extra":{"existing":"target"}});
        let plan = preview(&db, edits.clone());
        assert_eq!(plan["effects"][1]["after_msat"], "0");
        assert!(save(&db, edits, plan["plan_digest"].as_str().unwrap()));
        assert!(!needs_review(&db, "p").unwrap());
    }

    #[test]
    fn a_valid_open_payment_does_not_authorize_an_ineligible_sibling() {
        for field in [
            "review_status='failed'",
            "review_status='error'",
            "kind='channel_open'",
            "excluded=1",
        ] {
            let db = paid();
            let edits = json!({"post":"new","back":"new"});
            let token = preview(&db, edits.clone())["plan_digest"]
                .as_str()
                .unwrap()
                .to_owned();
            db.execute_batch(&format!("UPDATE transactions SET {field} WHERE id='post'"))
                .unwrap();
            assert!(review_correction(&db, &SCOPE, "extra", &from_json(&edits).unwrap()).is_err());
            assert!(!save(&db, edits, &token));
        }
    }

    #[test]
    fn one_return_can_move_to_another_pledge_while_the_topup_becomes_independent() {
        let db = paid();
        insert_tx(
            &db,
            "second",
            "wal",
            "second",
            false,
            "2026-03-01T08:00:00Z",
            "outbound",
            BTC,
            0,
            "withdrawal",
            "{}",
        );
        mark(&db, "second", "collateral", None);
        let edits = json!({"extra":"new","rest":{"existing":"second"}});
        let p = preview(&db, edits.clone());
        assert_eq!(p["effects"].as_array().unwrap().len(), 3);
        assert!(save(&db, edits, p["plan_digest"].as_str().unwrap()));
        assert_eq!(review(&db, "second")["remaining_msat"], "0");
        assert_eq!(review(&db, "rest")["history"][0]["transaction"], "second");
        assert_eq!(review(&db, "post")["history"][1]["transaction"], "back");
        assert_eq!(review(&db, "extra")["history"].as_array().unwrap().len(), 1);
    }
}
