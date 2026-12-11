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
