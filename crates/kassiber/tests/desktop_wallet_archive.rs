//! Archiving a wallet from the desktop (docs/reference/daemon.md): an
//! `ui.wallets.update` that sets `deprecated` alone is authenticated like every
//! other wallet change (`deprecated` also decides which of two wallets claiming
//! the same coins owns them), and asking for the state the wallet is already in
//! writes nothing.

#![cfg(feature = "test-harness")]

mod support;

use kassiber_pyjson::Value;
use support::{kind_of, path, text, Desk};

const UPDATE: &str = "ui.wallets.update";
const ACK: &str = r#""auth_response": {"plaintext_change_ack": "CHANGE LOCAL DATA"}"#;

fn deprecated(desk: &Desk, wallet: &str) -> Option<bool> {
    let config: String = desk
        .connection()
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str::<serde_json::Value>(&config).unwrap()["deprecated"].as_bool()
}

fn error_code(response: &Value) -> &str {
    assert_eq!(kind_of(response), "error", "{response:?}");
    path(response, &["error", "code"])
        .and_then(text)
        .unwrap_or_default()
}

fn archive(desk: &Desk, to: bool) -> Value {
    desk.ask(
        UPDATE,
        &format!(r#"{{"wallet": "exchange", "deprecated": {to}, {ACK}}}"#),
    )
}

fn journal_input_version(desk: &Desk) -> i64 {
    desk.connection()
        .query_row(
            "SELECT journal_input_version FROM profiles \
             WHERE id=(SELECT profile_id FROM wallets WHERE id='exchange')",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn a_store_archive_rechecks_exclusivity_in_the_book_for_each_write() {
    let desk = Desk::new("desktop_wallet_archive_unrecorded");
    let link = |routes: &str| {
        desk.connection().execute("UPDATE wallets SET config_json=json_set(config_json, '$.btcpay_provenance',json(?)) WHERE id='exchange'", [routes]).unwrap();
    };
    let change = |to: bool| {
        desk.ask(UPDATE, &format!(r#"{{"wallet":"exchange","deprecated":{to},"expected_exclusive_store":{{"backend":"west","store_id":"S"}},{ACK}}}"#))
    };
    link(r#"[{"backend":"east","store_id":"S"}]"#);
    assert_eq!(error_code(&change(true)), "conflict");
    link(r#"[{"backend":"west","store_id":"S"}]"#);
    assert_eq!(kind_of(&change(true)), UPDATE);
    let version = journal_input_version(&desk);
    assert_eq!(kind_of(&change(true)), UPDATE);
    assert_eq!(journal_input_version(&desk), version);
    link(r#"[{"backend":"west","store_id":"S"},{"backend":"east","store_id":"S"}]"#);
    assert_eq!(error_code(&change(false)), "conflict");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
    assert_eq!(journal_input_version(&desk), version);
    assert_eq!(kind_of(&archive(&desk, false)), UPDATE);
}

#[test]
fn archiving_needs_the_plaintext_acknowledgement() {
    let desk = Desk::new("desktop_wallet_archive_unrecorded");
    let unacknowledged = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": true}"#);
    assert_eq!(error_code(&unacknowledged), "validation");
    assert_eq!(deprecated(&desk, "exchange"), None);
    let archived = archive(&desk, true);
    assert_eq!(kind_of(&archived), UPDATE, "{archived:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
    let restored = archive(&desk, false);
    assert_eq!(kind_of(&restored), UPDATE, "{restored:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(false));
    // A non-boolean is refused before anything is stored.
    let bad = desk.ask(
        UPDATE,
        &format!(r#"{{"wallet": "exchange", "deprecated": "yes", {ACK}}}"#),
    );
    assert_eq!(error_code(&bad), "validation");
}

#[test]
fn archiving_asks_for_the_passphrase_on_an_encrypted_book() {
    let mut desk = Desk::new("desktop_wallet_archive_unrecorded");
    desk.encrypt("synthetic archive passphrase");
    let asked = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": true}"#);
    assert_eq!(kind_of(&asked), "auth_required", "{asked:?}");
    assert_eq!(deprecated(&desk, "exchange"), None);
    let archived = desk.ask(
        UPDATE,
        r#"{"wallet": "exchange", "deprecated": true, "auth_response": {"passphrase_secret": "synthetic archive passphrase"}}"#,
    );
    assert_eq!(kind_of(&archived), UPDATE, "{archived:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
}

/// CodeRabbit on #999: asking for the state the wallet is already in writes nothing, so a
/// repeated or retried request leaves the journals' inputs (and every report's readiness)
/// alone; a real change still invalidates them.
#[test]
fn archiving_an_archived_wallet_again_changes_nothing() {
    let desk = Desk::new("desktop_wallet_archive_unrecorded");
    let archived = archive(&desk, true);
    assert_eq!(kind_of(&archived), UPDATE, "{archived:?}");
    let version = journal_input_version(&desk);
    let again = archive(&desk, true);
    assert_eq!(kind_of(&again), UPDATE, "{again:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
    assert_eq!(
        journal_input_version(&desk),
        version,
        "no write, no invalidation"
    );
    let restored = archive(&desk, false);
    assert_eq!(kind_of(&restored), UPDATE, "{restored:?}");
    assert!(
        journal_input_version(&desk) > version,
        "a real change still invalidates"
    );
}
