//! `kassiber projects demo` (docs/reference/demo.md): the bundled demo book is
//! written, migrated and indexed locally, and opening it in the daemon finds
//! nothing to contact. Product egress stays allowed here (no
//! `KASSIBER_NO_EGRESS`, offline mode off), so only the book's own
//! configuration keeps it local; the strict test observer refuses any
//! connection, loopback included, that a regression would attempt.

#![cfg(feature = "test-harness")]

mod support;

use std::fs;
use std::path::PathBuf;

use kassiber_pyjson::Value;
use support::{kind_of, list, path, text, Desk};

fn demo_desk() -> (Desk, Value) {
    example_desk("business")
}

fn example_desk(example: &str) -> (Desk, Value) {
    let mut desk = Desk::with_seed("demo_book", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk.env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    fs::write(&offline, "{\"schema_version\": 1, \"enabled\": false}\n").unwrap();
    let base = desk.base_path().join("demo");
    let output = desk
        .raw_command(&[
            "--machine",
            "projects",
            "demo",
            "--example",
            example,
            "--path",
            base.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let envelope = kassiber_pytext::loads(&String::from_utf8(output.stdout).unwrap()).unwrap();
    assert_eq!(kind_of(&envelope), "projects.demo");
    let data = path(&envelope, &["data"]).unwrap().clone();
    desk.root = PathBuf::from(text(path(&data, &["data_root"]).unwrap()).unwrap());
    (desk, data)
}

#[test]
fn desktop_handoff_keeps_both_copies_until_the_pipe_closes() {
    use std::process::Stdio;
    let (desk, _) = example_desk("private");
    let active = desk.root.parent().unwrap();
    let base = active.parent().unwrap();
    let args = [
        "--machine",
        "projects",
        "demo",
        "--example",
        "private",
        "--path",
        base.to_str().unwrap(),
    ];
    let mut child = desk
        .raw_command(&args)
        .env("KASSIBER_DEMO_KEEP_ROOT", active)
        .env("KASSIBER_DEMO_HANDOFF", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let response = serde_json::Deserializer::from_reader(std::io::BufReader::new(
        child.stdout.take().unwrap(),
    ))
    .into_iter::<serde_json::Value>()
    .next()
    .unwrap()
    .unwrap();
    let pending = PathBuf::from(response["data"]["state_root"].as_str().unwrap());
    let other = desk.raw_command(&args).output().unwrap();
    let error: serde_json::Value = serde_json::from_slice(&other.stdout).unwrap();
    assert_eq!(error["error"]["code"], "demo_in_use");
    assert!(active.is_dir() && pending.is_dir());
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert!(desk.raw_command(&args).output().unwrap().status.success());
    assert!(!active.exists() && !pending.exists());
}

#[test]
fn personal_example_has_processed_savings_and_spending_without_stores() {
    let (desk, payload) = example_desk("private");
    assert_eq!(path(&payload, &["example"]).and_then(text), Some("private"));
    let conn = desk.connection();
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM backends"), 0);
    assert_eq!(count("SELECT count(*) FROM profiles"), 1);
    assert_eq!(count("SELECT count(*) FROM wallets"), 2);
    assert_eq!(count("SELECT count(*) FROM transactions"), 84);
    assert_eq!(count("SELECT last_processed_tx_count FROM profiles"), 84);
    assert_eq!(count("SELECT count(*) FROM journal_quarantines"), 0);
    assert_eq!(count("SELECT count(*) FROM attachments"), 0);
    assert_eq!(count("SELECT count(*) FROM import_batch_transactions"), 84);
    assert_eq!(
        count("SELECT count(*) FROM import_batches WHERE first_row_at < last_row_at"),
        2
    );
    drop(conn);
    let groups = desk.ask("ui.sources.groups", "{}");
    assert_eq!(kind_of(&groups), "ui.sources.groups");
    assert!(list(&groups, &["data", "groups"]).is_empty());
    let snapshot = desk.ask("ui.overview.snapshot", "{}");
    assert_eq!(list(&snapshot, &["data", "connections"]).len(), 2);
}

#[test]
fn the_demo_book_opens_with_nothing_to_contact() {
    let (desk, data) = demo_desk();

    // Written under --path, indexed, the user's preferences copied in.
    assert!(desk.root.starts_with(desk.base_path().join("demo")));
    assert!(path(&data, &["index", "snapshot_id"])
        .and_then(text)
        .is_some());
    assert_eq!(
        path(&data, &["preferences_seeded", "offline_mode"]),
        Some(&Value::Bool(true))
    );
    let state = desk.root.parent().unwrap();
    assert!(state.join("config/demo.json").is_file());
    assert!(state.join("config/settings.json").is_file());

    let conn = desk.connection();
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM backends"), 0);
    assert_eq!(count("SELECT count(*) FROM journal_quarantines"), 0);
    assert_eq!(count("SELECT count(*) FROM profiles p WHERE id=(SELECT value FROM settings WHERE key='context_profile')
        AND last_processed_input_version=journal_input_version AND last_processed_tx_count=(
            SELECT count(*) FROM transactions t WHERE t.profile_id=p.id)"), 1);
    assert_eq!(
        count(
            "SELECT count(*) FROM journal_entries WHERE entry_type='income'
        AND wallet_id IN ('demo-lnd','demo-bark')"
        ),
        4
    );
    assert_eq!(count("SELECT count(*) FROM import_batch_transactions m JOIN import_batches b ON b.id=m.batch_id
        WHERE b.source_format IN ('bitstamp_csv','bitvavo_csv') AND b.first_row_at<b.last_row_at"), 4);
    assert_eq!(
        count(
            "SELECT count(*) FROM wallets WHERE id='demo-reserve' AND kind='descriptor'
        AND json_extract(config_json,'$.descriptor') LIKE 'wsh(sortedmulti(2,%'"
        ),
        1
    );
    assert!(
        count("SELECT count(*) FROM chain_index_nodes") > 0,
        "index built"
    );
    let tx: String = conn
        .query_row(
            "SELECT t.id FROM transactions t JOIN wallets w ON w.id = t.wallet_id
             WHERE w.label = 'Treasury' AND t.raw_json LIKE '%\"vin\"%'
             ORDER BY t.occurred_at LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    drop(conn);

    let snapshot = desk.ask("ui.overview.snapshot", "{}");
    assert_eq!(list(&snapshot, &["data", "connections"]).len(), 18);
    let groups = desk.ask("ui.sources.groups", "{}");
    assert_eq!(
        path(&groups, &["data", "summary", "backends"]),
        Some(&Value::from(2_i64))
    );
    let stores = list(&groups, &["data", "groups"]);
    assert_eq!(stores.len(), 4);
    let cafe = stores
        .iter()
        .find(|g| path(g, &["store_id"]).and_then(text) == Some("cafe"))
        .unwrap();
    assert_eq!(
        path(cafe, &["record_sync", "invoices_seen"]),
        Some(&Value::from(12_i64))
    );
    for (store, wallet, role, method) in [
        ("cafe", "demo-bark", "wallet_source", "BTC-ARK"),
        ("shop", "demo-lnd", "mapped", "BTC-LN"),
    ] {
        let group = stores
            .iter()
            .find(|g| path(g, &["store_id"]).and_then(text) == Some(store))
            .unwrap();
        let wallets = list(group, &["wallets"]);
        assert_eq!(wallets.len(), 2);
        let merchant = wallets
            .iter()
            .find(|w| path(w, &["label"]).and_then(text) == Some("Merchant 2022"))
            .unwrap();
        assert_eq!(path(merchant, &["store_count"]), Some(&Value::from(2_i64)));
        let member = wallets
            .iter()
            .find(|w| path(w, &["wallet_id"]).and_then(text) == Some(wallet))
            .unwrap();
        assert_eq!(path(member, &["role"]).and_then(text), Some(role));
        assert_eq!(
            path(&list(member, &["payment_methods"])[0], &["id"]).and_then(text),
            Some(method)
        );
    }
    assert_eq!(list(cafe, &["records_only"]).len(), 1);
    let conn = desk.connection();
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(
        count("SELECT count(*) FROM btcpay_provenance_records WHERE record_type='invoice'"),
        72
    );
    assert_eq!(count("SELECT count(DISTINCT b.txid) FROM btcpay_provenance_records b JOIN transactions t
        ON t.profile_id=b.profile_id AND t.external_id=b.txid AND t.amount=b.amount WHERE b.record_type='payment'"),72);
    drop(conn);

    // No backend is listed, and no built-in default was seeded on open.
    let backends = desk.run(&["backends", "list"], b"");
    let backends = kassiber_pytext::loads(&String::from_utf8(backends.stdout).unwrap()).unwrap();
    assert!(list(&backends, &["data"]).is_empty(), "{backends:?}");

    // The desktop's automatic lookup needs nothing: the bundled graph cache
    // values every outside input, so the graph is complete offline (the
    // observer above refuses any connection the read could attempt).
    let graph = desk.ask(
        "ui.transactions.graph",
        &format!(r#"{{"transaction": "{tx}", "lookup": "wallet_backend"}}"#),
    );
    assert_eq!(kind_of(&graph), "ui.transactions.graph", "{graph:?}");
    assert_eq!(
        path(&graph, &["data", "supportLevel"]).and_then(text),
        Some("full"),
        "{graph:?}"
    );

    // An explicit sync fails closed before any transport.
    let sync = desk.ask("ui.wallets.sync", r#"{"wallet": "Treasury"}"#);
    let results = list(&sync, &["data", "results"]);
    assert_eq!(results.len(), 1, "{sync:?}");
    assert_eq!(
        path(&results[0], &["code"]).and_then(text),
        Some("backend_not_configured")
    );
}

#[test]
fn a_new_demo_replaces_the_old_and_leaves_preferences_alone() {
    let (desk, first) = demo_desk();
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    let before = fs::read(&offline).unwrap();
    // Turning offline mode on inside the demo writes the demo's own file.
    let demo_offline = PathBuf::from(
        text(
            path(
                &first,
                &["preference_environment", "KASSIBER_OFFLINE_PREFERENCE_FILE"],
            )
            .unwrap(),
        )
        .unwrap(),
    );
    let output = desk
        .raw_command(&[
            "--machine",
            "--data-root",
            desk.root.to_str().unwrap(),
            "offline",
            "on",
        ])
        .env("KASSIBER_OFFLINE_PREFERENCE_FILE", &demo_offline)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        fs::read(&offline).unwrap(),
        before,
        "the user's preference is untouched"
    );

    // The wallet-backend lookup preference is the demo's own as well: the
    // desktop and the demo daemon read the file the demo names.
    let state = desk.root.parent().unwrap().to_path_buf();
    let demo_lookup = state.join("config/wallet-backend-lookup.json");
    assert_eq!(
        path(
            &first,
            &[
                "preference_environment",
                "KASSIBER_WALLET_BACKEND_LOOKUP_FILE"
            ]
        )
        .and_then(text),
        Some(demo_lookup.to_str().unwrap())
    );
    assert_eq!(
        path(
            &first,
            &["mcp_server", "env", "KASSIBER_WALLET_BACKEND_LOOKUP_FILE"]
        )
        .and_then(text),
        Some(demo_lookup.to_str().unwrap())
    );
    assert_eq!(
        path(&first, &["preferences_seeded", "wallet_backend_lookup"]),
        Some(&Value::Bool(false))
    );
    // The user's choice (off) is copied into the next demo, and the demo's
    // copy is what a change inside it writes.
    let lookup = desk.env["KASSIBER_WALLET_BACKEND_LOOKUP_FILE"].clone();
    let off = "{\"schema_version\": 1, \"enabled\": false}\n";
    fs::write(&lookup, off).unwrap();

    let base = desk.base_path().join("demo");
    let personal = desk
        .raw_command(&[
            "--machine",
            "projects",
            "demo",
            "--example",
            "private",
            "--path",
            base.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(personal.status.success());
    let personal = kassiber_pytext::loads(&String::from_utf8(personal.stdout).unwrap()).unwrap();
    let personal_root = PathBuf::from(
        path(&personal, &["data", "data_root"])
            .and_then(text)
            .unwrap(),
    );
    assert!(
        desk.root.exists(),
        "creating a private example leaves the business copy alone"
    );
    let output = desk
        .raw_command(&[
            "--machine",
            "projects",
            "demo",
            "--path",
            base.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let second = kassiber_pytext::loads(&String::from_utf8(output.stdout).unwrap()).unwrap();
    assert_eq!(
        path(
            &second,
            &["data", "preferences_seeded", "wallet_backend_lookup"]
        ),
        Some(&Value::Bool(true))
    );
    let second_lookup = PathBuf::from(
        text(
            path(
                &second,
                &[
                    "data",
                    "preference_environment",
                    "KASSIBER_WALLET_BACKEND_LOOKUP_FILE",
                ],
            )
            .unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(fs::read_to_string(&second_lookup).unwrap(), off);
    fs::write(
        &second_lookup,
        "{\"schema_version\": 1, \"enabled\": true}\n",
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(&lookup).unwrap(),
        off,
        "the user's stays off"
    );
    assert_eq!(
        path(&second, &["data", "removed_copies"]),
        Some(&Value::Int(1.into()))
    );
    assert!(!desk.root.exists(), "the earlier copy is gone");
    assert!(personal_root.exists());
    assert!(base.join(".kassiber-demo-v2.lock").is_file());
    assert_eq!(fs::read_dir(&base).unwrap().count(), 3);

    // --data-root selects an existing book; projects demo refuses it.
    let output = desk
        .raw_command(&[
            "--machine",
            "--data-root",
            "/nonexistent",
            "projects",
            "demo",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("invalid_flag_combination"));
}
