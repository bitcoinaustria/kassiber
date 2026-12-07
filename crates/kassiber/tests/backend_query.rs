//! `ui.backends.query` end to end through the daemon against owned loopback
//! Esplora fakes (docs/reference/backends.md#asking-a-backend): the request
//! asks only the named backend (else the book's default), never another;
//! `KASSIBER_NO_EGRESS`, offline mode, an unsupported question and refused
//! arguments contact nothing; and the answer carries no backend URL.

#![cfg(feature = "test-harness")]

mod support;

use std::fs;

use kassiber_net::test_support::{FakeService, Reply};
use kassiber_pyjson::Value;
use support::{path, text, Desk};

const TXID: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

fn esplora() -> FakeService {
    FakeService::start(|request| {
        let target = request.target.as_str();
        if target.ends_with(&format!("/tx/{TXID}")) {
            Reply::json(
                200,
                &format!(
                    r#"{{"txid":"{TXID}","weight":561,"fee":705,
                        "status":{{"confirmed":true,"block_height":800000,"block_time":1690000000}}}}"#
                ),
            )
        } else if target.ends_with("/blocks/tip/height") {
            Reply::raw(200, "text/plain", b"800009")
        } else if target.ends_with("/fee-estimates") {
            Reply::json(200, r#"{"1":20.5,"3":12.0,"6":8.25,"144":1.0}"#)
        } else {
            Reply::json(404, "{}")
        }
    })
    .unwrap()
}

/// A book with Esplora backends `home` and `other`; `other` is the default.
fn desk(home: &FakeService, other: &FakeService) -> Desk {
    let desk = Desk::new("backend_query");
    for (name, service) in [("home", home), ("other", other)] {
        desk.setup_cli(&[
            "backends",
            "create",
            name,
            "--kind",
            "esplora",
            "--url",
            &format!("{}/api", service.origin()),
            "--network",
            "regtest",
        ]);
    }
    desk.setup_cli(&["backends", "set-default", "other"]);
    desk
}

fn answer(desk: &Desk, args: &str) -> Value {
    answer_of(desk, "ui.backends.query", args)
}

fn answer_of(desk: &Desk, kind: &str, args: &str) -> Value {
    let response = desk.ask(kind, args);
    assert_eq!(support::kind_of(&response), kind, "{response:?}");
    path(&response, &["data"]).unwrap().clone()
}

fn error_code(desk: &Desk, kind: &str, args: &str) -> String {
    let response = desk.ask(kind, args);
    assert_eq!(support::kind_of(&response), "error", "{response:?}");
    path(&response, &["error", "code"])
        .and_then(text)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn refusals_contact_nothing() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);

    // KASSIBER_NO_EGRESS (the desk's default environment) refuses at the gate.
    let code = error_code(&desk, "ui.backends.query", r#"{"question": "fees"}"#);
    assert_ne!(code, "validation");

    desk.env.remove("KASSIBER_NO_EGRESS");

    // Offline mode refuses before any request.
    let offline = desk.env["KASSIBER_OFFLINE_PREFERENCE_FILE"].clone();
    fs::write(&offline, "{\"enabled\": true, \"schema_version\": 1}\n").unwrap();
    let code = error_code(&desk, "ui.backends.query", r#"{"question": "fees"}"#);
    assert_ne!(code, "validation");
    fs::remove_file(&offline).unwrap();

    // A hidden parameter or an unknown question is refused first.
    for args in [
        r#"{"question": "fees", "path": "/admin"}"#,
        r#"{"question": "getpeerinfo"}"#,
        r#"{"question": "tx_status", "txid": "zz"}"#,
        r#"{"question": "fees", "backend": "missing"}"#,
    ] {
        error_code(&desk, "ui.backends.query", args);
    }

    // Esplora cannot answer sync progress: said without contacting it.
    let unsupported = answer(&desk, r#"{"question": "sync_status", "backend": "home"}"#);
    assert_eq!(
        path(&unsupported, &["supported"]),
        Some(&Value::Bool(false))
    );
    assert!(path(&unsupported, &["reason"]).and_then(text).is_some());

    assert!(home.paths().is_empty(), "{:?}", home.paths());
    assert!(other.paths().is_empty(), "{:?}", other.paths());
}

#[test]
fn only_the_chosen_backend_is_asked() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);
    desk.env.remove("KASSIBER_NO_EGRESS");

    // Without a name, the book's default answers.
    let fees = answer(&desk, r#"{"question": "fees"}"#);
    assert_eq!(
        path(&fees, &["backend", "name"]).and_then(text),
        Some("other")
    );
    let first = &support::list(&fees, &["answer", "estimates"])[0];
    assert_eq!(path(first, &["sat_per_vb"]), Some(&Value::Float(20.5)));
    assert_eq!(other.paths(), vec!["GET /api/fee-estimates".to_owned()]);
    assert!(home.paths().is_empty());

    // A named backend answers alone.
    let status = answer(
        &desk,
        &format!(r#"{{"question": "tx_status", "txid": "{TXID}", "backend": "home"}}"#),
    );
    assert_eq!(
        path(&status, &["answer", "confirmations"]),
        Some(&Value::Int(10.into()))
    );
    assert_eq!(
        path(&status, &["answer", "fee_sat"]),
        Some(&Value::Int(705.into()))
    );
    assert_eq!(
        home.paths(),
        vec![
            format!("GET /api/tx/{TXID}"),
            "GET /api/blocks/tip/height".to_owned()
        ]
    );
    assert_eq!(other.paths().len(), 1);

    // No URL in any answer.
    let shown = format!("{fees:?}{status:?}");
    assert!(!shown.contains("127.0.0.1"), "{shown}");
}

#[test]
fn deleted_seeded_backend_is_refused_before_any_request() {
    let (home, other) = (esplora(), esplora());
    let mut desk = desk(&home, &other);
    desk.env.remove("KASSIBER_NO_EGRESS");

    // Delete the built-in seeded `mempool` backend; querying it by name must
    // fail closed instead of falling back to the unmerged runtime seed.
    desk.setup_cli(&["backends", "delete", "mempool"]);
    let code = error_code(
        &desk,
        "ui.backends.query",
        r#"{"question": "fees", "backend": "mempool"}"#,
    );
    assert_ne!(code, "validation");
    assert!(home.paths().is_empty());
    assert!(other.paths().is_empty());
}

#[test]
fn sync_status_known_blocks_survives_ai_redaction() {
    let payload = kassiber_pytext::loads(
        r#"{"question":"sync_status","supported":true,"answer":{"chain":"main","blocks":850000,"known_blocks":850010,"verification_progress":0.9999,"synced":false}}"#,
    )
    .unwrap();
    let redacted = kassiber_ai::redact::redact_ai_tool_result(&payload);
    assert_eq!(
        path(&redacted, &["answer", "blocks"]),
        Some(&Value::Int(850000.into()))
    );
    assert_eq!(
        path(&redacted, &["answer", "known_blocks"]),
        Some(&Value::Int(850010.into()))
    );
}
