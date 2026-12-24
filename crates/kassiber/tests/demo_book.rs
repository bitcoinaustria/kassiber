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
    assert!(
        response["data"]["index"].is_null(),
        "desktop handoff defers the upfront local analysis index build"
    );
    let pending = PathBuf::from(response["data"]["state_root"].as_str().unwrap());
    let pending_data = PathBuf::from(response["data"]["data_root"].as_str().unwrap());
    let pending_count = || {
        let conn = kassiber_store::rusqlite::Connection::open(
            kassiber_paths::resolve_database_path(&pending_data),
        )
        .unwrap();
        conn.query_row("SELECT count(*) FROM chain_index_nodes", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(pending_count(), 0);
    let mut pending_desk = Desk::with_seed("demo_book_handoff", None);
    pending_desk.env = desk.env.clone();
    pending_desk.root = pending_data.clone();
    let overview = pending_desk.ask("ui.overview.snapshot", "{}");
    assert_eq!(kind_of(&overview), "ui.overview.snapshot", "{overview:?}");
    assert_eq!(
        pending_count(),
        0,
        "overview does not build the chain index"
    );
    let query = pending_desk.ask("ui.chain_analysis.query", r#"{"mode": "overview"}"#);
    assert_eq!(kind_of(&query), "ui.chain_analysis.query", "{query:?}");
    assert!(
        pending_count() > 0,
        "first chain analysis read builds the index on demand"
    );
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
    // Sample wallet metadata says regtest, but it doesn't identify a live chain for setup.
    let scope: String = conn
        .query_row(
            "SELECT json_object('workspace_id',workspace_id,'profile_id',id) FROM profiles
             WHERE id=(SELECT value FROM settings WHERE key='context_profile')",
            [],
            |r| r.get(0),
        )
        .unwrap();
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
    // The final collateral receipt does not establish statement coverage through 2026.
    assert_eq!(
        count(
            "SELECT count(*) FROM import_batches b
             JOIN import_batch_transactions m ON m.batch_id=b.id
             JOIN transactions t ON t.id=m.transaction_id
             JOIN loan_legs l ON l.transaction_id=t.id
             WHERE b.wallet_id='demo-bitstamp' AND l.role='collateral_release'
             AND t.amount=10000000 AND b.first_row_at=t.occurred_at AND b.last_row_at=t.occurred_at"
        ),
        1
    );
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

    let setup = desk.ask(
        "ui.wallets.configuration",
        &format!(r#"{{"action":"network","expected_scope":{scope}}}"#),
    );
    assert_eq!(
        path(&setup, &["error", "code"]).and_then(text),
        Some("book_network_unbound"),
        "{setup:?}"
    );

    let blockers = desk.ask("ui.report.blockers.snapshot", "{}");
    assert_eq!(
        path(&blockers, &["data", "ready"]),
        Some(&Value::Bool(true)),
        "{blockers:?}"
    );
    // A book ready for its reports is ready for planning, although its loans
    // keep the pledged coins' basis in the wallet they left.
    let profile = path(&blockers, &["data", "health", "profile", "id"])
        .and_then(text)
        .unwrap();
    let plan = |compare: &str| {
        let answer = desk.ask(
            "ui.profiles.settings",
            &format!(r#"{{"profile_id":"{profile}","compare":{compare}}}"#),
        );
        assert_eq!(kind_of(&answer), "ui.profiles.settings", "{answer:?}");
        answer
    };
    let compared = plan(r#"[{"name":"Wallet","pool":"wallet"}]"#);
    let variants = list(&compared, &["data", "variants"]);
    assert_ne!(
        path(&variants[0], &["changed_count"]),
        Some(&Value::from(0_i64))
    );
    let sale = plan(r#"{"sell":{"amount":"5","price":"90000","at":"next_tax_year"}}"#);
    let options = list(&sale, &["data", "planned_sale", "options"]);
    let taxes: Vec<_> = options
        .iter()
        .map(|option| {
            (
                path(option, &["election"]).and_then(text),
                path(option, &["tax_eur_cents"]) == Some(&Value::from(0_i64)),
            )
        })
        .collect();
    // Only one wallet holds five coins: tax-free from its Altbestand.
    assert_eq!(taxes, [(Some("alt"), true), (None, false)], "{sale:?}");
    assert_eq!(
        path(&options[0], &["wallet"]).and_then(text),
        Some("Cold Storage 2024")
    );
    // The assistant's tool gives the same answer by wallet name only.
    let access = desk.base_path().join("planner-agents.json");
    fs::write(
        &access,
        r#"{"schema_version":1,"mcp_enabled":true,"grant":"operator","agent_access":"full"}"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&access, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut server = desk
        .raw_command(&["--data-root", desk.root.to_str().unwrap(), "mcp", "serve"])
        .env("KASSIBER_AGENT_ACCESS_FILE", &access)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    let session = [
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"reports_plan_sale","arguments":{"amount":"5","price":"90000","at":"next_tax_year","wallet":"Cold Storage 2024"}}}"#,
    ];
    let mut input = server.stdin.take().unwrap();
    for message in session {
        writeln!(input, "{message}").unwrap();
    }
    drop(input);
    let answer = String::from_utf8(server.wait_with_output().unwrap().stdout).unwrap();
    let answer = answer.lines().last().unwrap();
    assert!(answer.contains("Cold Storage 2024"), "{answer}");
    assert!(answer.contains(r#"\"tax_eur_cents\":0"#), "{answer}");
    assert!(!answer.contains("wallet_id"), "{answer}");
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
