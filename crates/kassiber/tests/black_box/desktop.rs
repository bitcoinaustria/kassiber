//! Desktop projections: one daemon session per comparison on a book seeded
//! with the desktop fixture, as `tests/rust_desktop_parity.py` ran them.
//!
//! The seeds are the SQL the Python modules built, frozen under
//! `tests/black_box/sql/`. A read session must leave every table unchanged;
//! a mutating one records the rows it changed.

use serde_json::{json, Value};

use crate::support::{Sandbox, Transcript};

#[test]
fn legacy_csv_recovery_requires_review_and_explicit_rollback() {
    let book = book();
    book.sql(r#"UPDATE wallets SET config_json='{}' WHERE id='custom';
        INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted,rows_updated,rows_skipped)
        VALUES('legacy','w','p','custom','csv','source.csv','2025',1,0,0);
        INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('legacy','e');
        UPDATE transactions SET raw_json='{"\ufeffdirection":"outbound"}' WHERE id='e';"#);
    let path = book.path("source.csv");
    std::fs::write(
        &path,
        "\u{feff}direction,date,txid,amount\noutbound,2025-01-01,external-e,0.00000100001\n",
    )
    .unwrap();
    let import = [
        "wallets",
        "import-csv",
        "--wallet",
        "custom",
        "--file",
        path.to_str().unwrap(),
    ];
    let stored =
        || book.query_strings("SELECT direction FROM transactions WHERE wallet_id='custom'");
    let blocked = book.machine(&import);
    assert_ne!(blocked.code, 0);
    assert!(blocked.text().contains("conflict"), "{}", blocked.text());
    let plan = book.machine(&["imports", "rollback", "--batch", "legacy"]);
    assert_eq!(plan.code, 0, "{}", plan.text());
    assert!(plan.text().contains("csv_bom"), "{}", plan.text());
    assert_eq!(stored(), ["inbound"]);
    let preview: Value = serde_json::from_str(&plan.text()).unwrap();
    let digest = preview["data"]["plan_digest"].as_str().unwrap();
    let confirm = ["imports", "rollback", "--batch", "legacy", "--confirm"];
    assert_ne!(book.machine(&confirm).code, 0);
    let apply = |digest: &str| {
        let mut args = confirm.to_vec();
        args.extend(["--plan-digest", digest]);
        book.machine(&args)
    };
    book.sql("UPDATE transactions SET note='reviewed after preview' WHERE id='e'");
    let stale = apply(digest);
    assert_ne!(stale.code, 0);
    assert!(
        stale.text().contains("rollback_plan_stale"),
        "{}",
        stale.text()
    );
    assert_eq!(stored(), ["inbound"]);
    let plan = book.machine(&["imports", "rollback", "--batch", "legacy"]);
    let preview: Value = serde_json::from_str(&plan.text()).unwrap();
    let undo = apply(preview["data"]["plan_digest"].as_str().unwrap());
    assert_eq!(undo.code, 0, "{}", undo.text());
    assert!(stored().is_empty());
    for _ in 0..2 {
        let out = book.machine(&import);
        assert_eq!(out.code, 0, "{}", out.text());
        assert_eq!(stored(), ["outbound"]);
    }
}

#[test]
fn rollback_of_a_paired_transfer_keeps_the_anchor_and_allows_explicit_unpair() {
    check_unpair_after_rollback(false);
}

#[test]
fn unpair_after_both_imports_are_rolled_back_retires_the_component() {
    check_unpair_after_rollback(true);
}

fn check_unpair_after_rollback(both: bool) {
    let book = book();
    // Isolate the two wallets under review from the fixture's mixed networks.
    book.sql(
        "DELETE FROM transactions WHERE id NOT IN ('b','c');
              DELETE FROM wallets WHERE id NOT IN ('ln','exchange');",
    );
    book.sql("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted)
        VALUES('run','w','p','exchange','csv','source.csv','2025',1);
        INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('run','c');");
    let run = |args: &[&str]| {
        let out = book.machine(args);
        assert_eq!(out.code, 0, "{args:?} {}", out.text());
        serde_json::from_str::<Value>(&out.text()).unwrap()["data"].clone()
    };
    run(&["transfers", "pair", "--tx-out", "c", "--tx-in", "b"]);
    let ids = book.query_strings("SELECT legacy_source_id FROM custody_component_economic_terms WHERE term_kind='transaction_pair'");
    assert_eq!(ids.len(), 1);
    let plan = run(&["imports", "rollback", "--batch", "run"]);
    assert_eq!(plan["custody_legs_detached"], 1);
    run(&[
        "imports",
        "rollback",
        "--batch",
        "run",
        "--confirm",
        "--plan-digest",
        plan["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(book.query_strings("SELECT anchor_transaction_id FROM custody_component_legs WHERE transaction_id IS NULL AND anchor_transaction_id='c'"),["c"]);
    assert!(!run(&["transfers", "list"]).to_string().contains(&ids[0]));
    run(&["journals", "quarantined"]);
    let response =
        book.daemon(&[json!({"request_id":"q","kind":"ui.journals.quarantine","args":{}})]);
    let result: Value = serde_json::from_str(&response[0]).unwrap();
    assert!(result["error"].is_null(), "{result}");
    assert_eq!(book.query_strings("SELECT state FROM custody_components WHERE id IN (SELECT component_id FROM custody_component_economic_terms)"),["active"]);
    if both {
        book.sql("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted)
            SELECT 'second','w','p',wallet_id,'csv','second.csv','2025',1 FROM transactions WHERE id='b';
            INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('second','b');");
        let preview = run(&["imports", "rollback", "--batch", "second"]);
        assert_eq!(preview["custody_legs_detached"], 1);
        run(&[
            "imports",
            "rollback",
            "--batch",
            "second",
            "--confirm",
            "--plan-digest",
            preview["plan_digest"].as_str().unwrap(),
        ]);
        assert_eq!(book.query_strings("SELECT anchor_transaction_id FROM custody_component_legs WHERE transaction_id IS NULL AND anchor_transaction_id IS NOT NULL ORDER BY anchor_transaction_id"),["b","c"]);
    }
    // A rebuild between rollback and unpair removes all memberships of
    // incomplete components, even when one side still exists.
    book.sql("DELETE FROM custody_component_transaction_memberships");
    run(&["transfers", "unpair", "--pair-id", &ids[0]]);
    assert_eq!(book.query_strings("SELECT state FROM custody_components WHERE id IN (SELECT component_id FROM custody_component_economic_terms)"),["superseded"]);
    run(&["transfers", "unpair", "--pair-id", &ids[0]]);
    run(&["journals", "process"]);
    run(&["reports", "summary"]);
}

#[test]
fn unpair_after_rollback_cannot_silently_discard_a_shared_payee() {
    let book = book();
    book.sql(
        "UPDATE transactions SET amount=200002 WHERE id='c';
        UPDATE wallets SET config_json='{}' WHERE id='custom';
        UPDATE transactions SET kind='deposit',occurred_at='2025-02-01T00:00:00Z' WHERE id='e';",
    );
    let run = |args: &[&str]| {
        let out = book.machine(args);
        assert_eq!(out.code, 0, "{args:?} {}", out.text());
        serde_json::from_str::<Value>(&out.text()).unwrap()["data"].clone()
    };
    run(&["transfers", "pair", "--tx-out", "c", "--tx-in", "b"]);
    let ids=book.query_strings("SELECT legacy_source_id FROM custody_component_economic_terms WHERE term_kind='transaction_pair'");
    run(&["transfers", "pair", "--tx-out", "c", "--tx-in", "e"]);
    // Retract both ends of the first pair and rebuild memberships.
    for id in ["c", "b"] {
        book.sql(&format!("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted)
            SELECT '{id}','w','p',wallet_id,'csv','source.csv','2025',1 FROM transactions WHERE id='{id}';
            INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('{id}','{id}');"));
        let plan = run(&["imports", "rollback", "--batch", id]);
        run(&[
            "imports",
            "rollback",
            "--batch",
            id,
            "--confirm",
            "--plan-digest",
            plan["plan_digest"].as_str().unwrap(),
        ]);
    }
    book.sql("DELETE FROM custody_component_transaction_memberships");
    let result = book.machine(&["transfers", "unpair", "--pair-id", &ids[0]]);
    let error = serde_json::from_str::<Value>(&result.text()).unwrap();
    assert_eq!(error["error"]["code"], "conflict", "{error}");
    assert!(error["error"]["details"]["component_id"].is_string());
    assert_eq!(book.query_strings("SELECT term.legacy_source_id FROM custody_component_economic_terms term JOIN custody_components c ON c.id=term.component_id WHERE c.state='active'").len(),2);
}

#[test]
fn desktop_rollback_rechecks_the_reviewed_scope() {
    let book = book();
    book.sql("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted,rows_updated,rows_skipped)
        VALUES('reviewed','w','p','custom','csv','source.csv','2025',1,0,0);
        INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('reviewed','e');");
    let send = |args: Value| -> Value {
        let mut daemon = crate::support::Live::start(&book);
        daemon.write(&json!({"request_id":"r","kind":"ui.imports.rollback","args":args}));
        let response = serde_json::from_str(&daemon.read()).unwrap();
        daemon.finish();
        response
    };
    let preview = || send(json!({"batch":"reviewed","dry_run":true}));
    let apply = |plan: &Value| {
        send(json!({"batch":"reviewed","confirm":"DELETE",
        "expected_scope":{"workspace_id":"w","profile_id":"p"},
        "plan_digest":plan["data"]["plan_digest"]}))
    };
    let first = preview();
    assert!(first["data"]["plan_digest"].is_string(), "{first}");
    book.sql("UPDATE transactions SET note='new note' WHERE id='e'");
    let rejected = apply(&first);
    assert_eq!(
        rejected["error"]["code"], "rollback_plan_stale",
        "{rejected}"
    );
    assert_eq!(
        book.query_strings("SELECT note FROM transactions WHERE id='e'"),
        ["new note"]
    );
    let accepted = apply(&preview());
    assert_eq!(accepted["data"]["transactions_deleted"], 1, "{accepted}");
}

#[test]
fn wasabi_file_sync_and_inline_history_share_one_transaction() {
    let book = book();
    book.sql(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
          VALUES('treasury','w','p','treasury','Treasury','asset','2025')",
    );
    let path = book.path("history.json");
    let txid = "ab".repeat(32);
    let bundle = json!({"gethistory": {"result": [
        {"tx": txid, "datetime": 1576568069, "height": 608500, "amount": 12345}
    ]}});
    std::fs::write(&path, format!("\u{feff}{bundle}")).unwrap();
    for args in [
        vec![
            "wallets",
            "create",
            "--label",
            "History",
            "--kind",
            "wasabi",
            "--source-file",
            path.to_str().unwrap(),
            "--source-format",
            "wasabi_bundle",
        ],
        vec![
            "wallets",
            "import-wasabi",
            "--wallet",
            "History",
            "--file",
            path.to_str().unwrap(),
        ],
        vec!["wallets", "sync", "--wallet", "History"],
    ] {
        let out = book.machine(&args);
        assert_eq!(out.code, 0, "{}", out.text());
    }
    // A successful import ends the daemon session.
    let mut daemon = crate::support::Live::start(&book);
    daemon.write(
        &json!({"request_id":"paste","kind":"ui.wallets.import_file","args":{
            "wallet":"History","source_format":"wasabi_bundle","source_bundle":bundle
        }}),
    );
    let response: Value = serde_json::from_str(&daemon.read()).unwrap();
    daemon.finish();
    assert_eq!(response["data"]["unchanged"], 1);
    assert_eq!(
        response["data"]["source"], "inline:wasabi_bundle",
        "{response}"
    );
    assert_eq!(
        book.query_strings(
            "SELECT t.occurred_at || '/' || t.confirmed_at || '/' || t.amount
        FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.label='History'"
        ),
        ["2019-12-17T07:34:29Z/2019-12-17T07:34:29Z/12345000"]
    );
}

/// The Wasabi running on this computer, end to end: nothing is read before
/// the two explicit requests, the history imports, a second read finds the
/// wallet that has it, and the run can be undone with its coins.
#[test]
fn a_running_wasabi_is_read_imported_recognised_and_undone() {
    // The published BIP 84 and BIP 86 test vector accounts.
    const ACCOUNTS: [&str; 2] = [
        "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V",
        "xpub6BgBgsespWvERF3LHQu6CnqdvfEvtMcQjYrcRzx53QJjSxarj2afYWcLteoGVky7D3UKDP9QyrLprQ3VCECoY49yfdDEHGCtMMj92pReUsQ",
    ];
    use kassiber_net::test_support::HandledProvider;
    use std::sync::{Arc, Mutex};
    let mut book = book();
    // The test guard still allows this computer only.
    book.unset("KASSIBER_NO_EGRESS");
    book.sql(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
          VALUES('treasury','w','p','treasury','Treasury','asset','2025')",
    );
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let (received, spent) = ("ab".repeat(32), "cd".repeat(32));
    let (tx_in, tx_out) = (received.clone(), spent.clone());
    let wasabi = HandledProvider::start(move |request| {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let method = body["method"].as_str().unwrap().to_owned();
        let result = match method.as_str() {
            "getstatus" => json!({"network": "Main", "filtersLeft": 0}),
            "listwallets" => json!([{"walletName": "Alltag"}]),
            "gethistory" => json!([
                {"tx": tx_in, "datetime": 1576568069, "height": "608500", "amount": 50000, "label": "", "islikelycoinjoin": false},
                {"tx": tx_out, "datetime": 1576654469, "height": "608700", "amount": -12345, "label": "", "islikelycoinjoin": true},
                {"tx": "ef".repeat(32), "datetime": 1576740869, "height": "608800", "amount": 0, "label": "", "islikelycoinjoin": true}
            ]),
            "getwalletinfo" => json!({"walletName": "Alltag", "masterKeyFingerprint": "73c5da0a",
                "accounts": [
                    {"name": "segwit", "publicKey": ACCOUNTS[0], "keyPath": "m/84'/0'/0'"},
                    {"name": "taproot", "publicKey": ACCOUNTS[1], "keyPath": "m/86'/0'/0'"},
                    {"name": "silent payment", "publicKey": ACCOUNTS[1], "keyPath": "m/352'/0'/0'"}
                ]}),
            _ => json!([{"txid": tx_out, "index": 1, "amount": 37655, "anonymityScore": 5,
                "confirmed": true, "confirmations": 9, "keyPath": "84'/0'/0'/1/0", "address": ""}]),
        };
        seen.lock().unwrap().push(method);
        (200, json!({ "result": result }).to_string())
    })
    .unwrap();
    let folder = if cfg!(windows) {
        book.path("home/AppData/Roaming/WalletWasabi/Client")
    } else {
        book.path("home/.walletwasabi/client")
    };
    let call = |daemon: &mut crate::support::Live, kind: &str, args: Value| -> Value {
        daemon.write(&json!({"request_id": "r", "kind": kind, "args": args}));
        serde_json::from_str(&daemon.read()).unwrap()
    };
    let find = || {
        let mut daemon = crate::support::Live::start(&book);
        let found = call(&mut daemon, "ui.backends.wasabi.find", json!({}));
        daemon.finish();
        assert!(found["error"].is_null(), "{found}");
        found["data"].clone()
    };
    // Reads the wallet, and imports what the daemon holds unless told not to.
    let read = |import: bool| -> (Value, Value) {
        let mut daemon = crate::support::Live::start(&book);
        let history = json!({"wallet": "Alltag"});
        let read = call(&mut daemon, "ui.backends.wasabi.history", history)["data"].clone();
        let mut imported = Value::Null;
        if import {
            let mut args = json!({"wallet": "Alltag", "source_format": "wasabi_bundle",
                "wasabi_read": "another"});
            let refused = call(&mut daemon, "ui.wallets.import_file", args.clone());
            assert_eq!(refused["error"]["code"], "wasabi_read_expired", "{refused}");
            args["wasabi_read"] = read["read"].clone();
            imported = call(&mut daemon, "ui.wallets.import_file", args)["data"].clone();
        }
        daemon.finish();
        (read, imported)
    };
    assert_eq!(find(), json!({"state": "not_installed"}));
    std::fs::create_dir_all(&folder).unwrap();
    let settings = |on: bool| {
        let config = json!({"JsonRpcServerEnabled": on, "JsonRpcUser": "wasabi-user",
            "JsonRpcPassword": "wasabi-secret", "JsonRpcServerPrefixes": [wasabi.base()]});
        std::fs::write(folder.join("Config.json"), config.to_string()).unwrap();
    };
    settings(false);
    assert_eq!(find(), json!({"state": "rpc_off"}));
    assert!(calls.lock().unwrap().is_empty());
    settings(true);
    assert_eq!(find(), json!({"state": "ready", "wallets": ["Alltag"]}));

    let created = book.machine(&["wallets", "create", "--label", "Alltag", "--kind", "wasabi"]);
    assert_eq!(created.code, 0, "{}", created.text());
    let (first, imported) = read(true);
    assert_eq!(first["transactions"], 3, "{first}");
    assert_eq!(first["same"], Value::Null);
    // The history stays in the daemon.
    assert!(first.get("bundle").is_none() && !first.to_string().contains(&received));
    assert_eq!(imported["imported"], 3, "{imported}");
    assert_eq!(imported["wasabi_coins_active"], 1, "{imported}");
    let place = "SELECT branch_label||address_index FROM wallet_utxos";
    assert_eq!(book.query_strings(place), ["change0"]);
    let batch = imported["import_batch_id"].as_str().unwrap().to_owned();
    let (again, imported) = read(true);
    let known = |read: &Value| {
        (
            read["same"]["known"].clone(),
            read["same"]["update"].clone(),
        )
    };
    assert_eq!(known(&again), (json!(3), json!(true)), "{again}");
    assert_eq!(imported["imported"], 0, "{imported}");

    // A synced wallet stores the fee apart. One of single addresses gets nothing.
    let alltag = "WHERE label='Alltag'";
    let of = "wallet_id=(SELECT id FROM wallets WHERE label='Alltag')";
    let sent = format!(
        "UPDATE transactions SET amount=amount-345000,fee=345000 WHERE {of} AND amount>345000 AND direction='outbound'"
    );
    book.sql(&format!(
        "UPDATE wallets SET kind='descriptor' {alltag}; {sent};"
    ));
    assert_eq!(known(&read(false).0), (json!(3), json!(true)));
    book.sql(&format!("UPDATE wallets SET kind='address' {alltag}"));
    assert_eq!(known(&read(false).0), (json!(3), json!(false)));
    // Without a common coin, shared receipts alone are no wallet.
    book.sql(&format!("UPDATE wallets SET kind='wasabi' {alltag}"));
    book.sql("UPDATE wallet_utxos SET vout=vout+7");
    assert_eq!(known(&read(false).0), (json!(3), json!(true)));
    let send = format!("{of} AND direction='outbound' AND amount>0");
    book.sql(&format!(
        "UPDATE transactions SET amount=amount+1 WHERE {send}"
    ));
    assert_eq!(read(false).0["same"], Value::Null);
    book.sql(&format!(
        "UPDATE transactions SET amount=amount-1 WHERE {send}"
    ));
    book.sql("UPDATE wallet_utxos SET vout=vout-7");
    // An exchange, and the other side of a payment, only share the transaction.
    book.sql(&format!("UPDATE wallets SET kind='kraken' {alltag}"));
    assert_eq!(read(false).0["same"], Value::Null);
    let flip = "CASE direction WHEN 'inbound' THEN 'outbound' ELSE 'inbound' END";
    book.sql(&format!(
        "UPDATE wallets SET kind='wasabi' {alltag}; UPDATE transactions SET direction={flip} WHERE {of};
         UPDATE wallet_utxos SET vout=vout+7;"
    ));
    assert_eq!(read(false).0["same"], Value::Null);

    let data = |args: &[&str]| {
        let out = book.machine(args);
        assert_eq!(out.code, 0, "{}", out.text());
        out.json()["data"].clone()
    };
    // Coins of a server the user named "wasabi" are not this import's.
    let kind = |kind| book.sql(&format!("UPDATE wallet_utxos SET backend_kind='{kind}'"));
    kind("electrum");
    let plan = data(&["imports", "rollback", "--batch", &batch]);
    assert_eq!(plan["wasabi_coins_cleared"], Value::Null, "{plan}");
    kind("wasabi_bundle");
    let plan = data(&["imports", "rollback", "--batch", &batch]);
    assert_eq!(plan["wasabi_coins_cleared"], 1, "{plan}");
    let digest = plan["plan_digest"].as_str().unwrap();
    data(&[
        "imports",
        "rollback",
        "--batch",
        &batch,
        "--confirm",
        "--plan-digest",
        digest,
    ]);
    assert_eq!(read(false).0["same"], Value::Null);
    for table in ["wallet_utxos", "wallet_utxo_refreshes"] {
        let left = book.query_strings(&format!("SELECT count(*)||'' FROM {table} WHERE {of}"));
        assert_eq!(left, ["0"], "{table}");
    }

    // The accounts' keys are read on their own request, once, and stay out of the reply.
    let info = || {
        let calls = calls.lock().unwrap();
        calls.iter().filter(|m| *m == "getwalletinfo").count()
    };
    assert_eq!(info(), 0);
    let id = book.query_strings("SELECT id FROM wallets WHERE label='Alltag'");
    let keys = |args: Value| {
        let mut daemon = crate::support::Live::start(&book);
        let answer = call(&mut daemon, "ui.backends.wasabi.keys", args);
        daemon.finish();
        answer
    };
    let refused = keys(json!({"wallet": "Alltag", "into": id[0]}));
    assert_eq!(refused["error"]["code"], "validation", "{refused}");
    assert_eq!(info(), 0);
    for added in [2, 0] {
        let answer = keys(json!({"wallet": "Alltag", "into": id[0],
            "expected_scope": {"workspace_id": "w", "profile_id": "p"}}));
        assert_eq!(
            answer["data"],
            json!({"state": "ready", "added": added}),
            "{answer}"
        );
    }
    let sources = data(&["wallets", "keys", "--wallet", "Alltag"]);
    let types: Vec<&Value> = sources["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| &k["script_types"])
        .collect();
    assert_eq!(types, [&json!(["p2wpkh"]), &json!(["p2tr"])], "{sources}");

    // Only the reading methods, and the login reaches neither book nor reply.
    let methods: std::collections::BTreeSet<String> =
        calls.lock().unwrap().iter().cloned().collect();
    assert_eq!(
        methods.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "gethistory",
            "getstatus",
            "getwalletinfo",
            "listcoins",
            "listwallets"
        ]
    );
    for text in [book.dump(), first.to_string(), again.to_string()] {
        assert!(!text.contains("wasabi-secret") && !text.contains("wasabi-user"));
    }
}

/// A wallet with its own backend keeps its coins and balance when a Wasabi
/// history adds what it knows about the transactions.
#[test]
fn a_wasabi_history_leaves_a_synced_wallets_source_alone() {
    let book = book();
    book.sql(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
          VALUES('synced','w','p','Synced','xpub','{\"chain\":\"bitcoin\"}','2025')",
    );
    let path = book.path("history.json");
    let txid = "ab".repeat(32);
    let bundle = json!({
        "gethistory": [{"tx": txid, "datetime": 1576568069, "height": 608500, "amount": 12345}],
        "listcoins": [{"txid": txid, "index": 0, "amount": 12345, "confirmed": true}]
    });
    std::fs::write(&path, bundle.to_string()).unwrap();
    let file = path.to_str().unwrap();
    let out = book.machine(&[
        "wallets",
        "import-wasabi",
        "--wallet",
        "Synced",
        "--file",
        file,
    ]);
    assert_eq!(out.code, 0, "{}", out.text());
    assert_eq!(
        book.query_strings(
            "SELECT coalesce(json_extract(config_json,'$.source_format'),'none')||'/'||
             (SELECT count(*) FROM wallet_utxos WHERE wallet_id='synced') FROM wallets WHERE id='synced'"
        ),
        ["none/0"]
    );
}

pub const DESKTOP: &str = include_str!("../../../transactions/tests/data/desktop.sql");
pub const ACTIVITY: &str = include_str!("sql/activity.sql");
pub const DECADE: &str = include_str!("sql/decade.sql");
pub const CURRENT: &str = include_str!("sql/current.sql");
pub const CAPITAL_BOOK: &str = include_str!("../../../reports/tests/data/book.sql");
pub const CAPITAL_BASE: &str = include_str!("sql/capital_gains_base.sql");
pub const SYNC_BOOK: &str = include_str!("sql/sync_book.sql");
pub const LOANS: &str = include_str!("sql/loans.sql");
pub const WALLETS: &str = include_str!("sql/wallets.sql");

/// `tests/test_rust_report_blockers.py::BARRIERS`.
pub fn barriers() -> String {
    format!("{ACTIVITY}{}", include_str!("sql/barriers.sql"))
}

/// `tests/test_rust_transaction_graph.py::GRAPH`.
pub fn graph() -> String {
    format!("{ACTIVITY}{}", include_str!("sql/graph.sql"))
}

/// `tests/test_rust_evidence_summary.py::EVIDENCE`.
pub fn evidence() -> String {
    format!("{}{}", barriers(), include_str!("sql/evidence.sql"))
}

/// `tests/test_rust_audit_package.py::ATTACHMENTS`.
pub fn attachments() -> String {
    format!("{}{}", evidence(), include_str!("sql/attachments.sql"))
}

/// `tests/test_rust_wallet_completeness.py::VERIFY`.
pub fn verify() -> String {
    format!("{}{}", graph(), include_str!("sql/verify.sql"))
}

/// `tests/test_rust_report_capital_gains.py::BOOK`.
pub fn capital_book() -> String {
    format!("{CAPITAL_BOOK}{CAPITAL_BASE}")
}

/// A desktop book: `seed` (the desktop fixture unless given), with the
/// daemon's environment.
pub fn book_with(seed: &str) -> Sandbox {
    let mut sandbox = Sandbox::book(seed);
    sandbox.set("KASSIBER_NO_EGRESS", "1");
    sandbox
}

pub fn book() -> Sandbox {
    book_with(DESKTOP)
}

/// `None` leaves `args` out of the request, as Python's `...` did.
pub fn requests(kind: &str, args: &[Option<Value>]) -> Vec<Value> {
    args.iter()
        .enumerate()
        .map(|(index, arg)| {
            let mut request = json!({"request_id": index.to_string(), "kind": kind});
            if let Some(arg) = arg {
                request["args"] = arg.clone();
            }
            request
        })
        .collect()
}

/// A read session: the responses, with every table unchanged.
pub fn compare(
    t: &mut Transcript,
    sandbox: &Sandbox,
    kind: &str,
    args: &[Option<Value>],
) -> Vec<Value> {
    let before = sandbox.dump();
    let responses = t.daemon(sandbox, &requests(kind, args));
    assert_eq!(sandbox.dump(), before, "a {kind} read changed the book");
    responses
}

/// A session that may write: the responses and the rows it changed.
pub fn mutating(
    t: &mut Transcript,
    sandbox: &Sandbox,
    kind: &str,
    args: &[Option<Value>],
) -> Vec<Value> {
    let before = sandbox.dump();
    let responses = t.daemon(sandbox, &requests(kind, args));
    t.changes(sandbox, &before, &format!("after the {kind} session"));
    responses
}

/// Shorthand for an argument list where every entry is present.
pub fn some(args: Vec<Value>) -> Vec<Option<Value>> {
    args.into_iter().map(Some).collect()
}
