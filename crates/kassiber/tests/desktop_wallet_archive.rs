//! Archiving a wallet from the desktop (docs/reference/daemon.md): an
//! `ui.wallets.update` that sets `deprecated` alone takes the wallet out of
//! Refresh all and background refresh without the re-authentication every
//! other wallet change needs; the same update with anything else beside it
//! still asks for it.

#![cfg(feature = "test-harness")]

mod support;

use kassiber_pyjson::Value;
use support::{kind_of, path, text, Desk};

const UPDATE: &str = "ui.wallets.update";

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

#[test]
fn archiving_alone_needs_no_acknowledgement_on_a_plaintext_book() {
    let desk = Desk::new("desktop_wallet_archive_unrecorded");
    let archived = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": true}"#);
    assert_eq!(kind_of(&archived), UPDATE, "{archived:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
    let restored = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": false}"#);
    assert_eq!(kind_of(&restored), UPDATE, "{restored:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(false));

    // Anything beside it is an ordinary wallet change and needs the typed
    // acknowledgement.
    for fields in [
        r#""deprecated": true, "label": "Renamed""#,
        r#""deprecated": true, "backend": "kraken""#,
        r#""deprecated": true, "clear": ["backend"]"#,
    ] {
        let asked = desk.ask(UPDATE, &format!(r#"{{"wallet": "exchange", {fields}}}"#));
        assert_eq!(error_code(&asked), "validation", "{fields}");
    }
    assert_eq!(deprecated(&desk, "exchange"), Some(false));
    // A non-boolean is refused before anything is stored.
    let bad = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": "yes"}"#);
    assert_eq!(error_code(&bad), "validation");
}

#[test]
fn archiving_alone_skips_the_passphrase_on_an_encrypted_book() {
    let mut desk = Desk::new("desktop_wallet_archive_unrecorded");
    desk.encrypt("synthetic archive passphrase");
    let archived = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": true}"#);
    assert_eq!(kind_of(&archived), UPDATE, "{archived:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
    let renamed = desk.ask(
        UPDATE,
        r#"{"wallet": "exchange", "deprecated": false, "label": "Renamed"}"#,
    );
    assert_eq!(kind_of(&renamed), "auth_required", "{renamed:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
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

/// CodeRabbit on #999: archiving needs no re-authentication, so a repeated or retried
/// request must not write: asking for the state the wallet is already in leaves the
/// journals' inputs (and with them every report's readiness) alone.
#[test]
fn archiving_an_archived_wallet_again_changes_nothing() {
    let desk = Desk::new("desktop_wallet_archive_unrecorded");
    let archived = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": true}"#);
    assert_eq!(kind_of(&archived), UPDATE, "{archived:?}");
    let version = journal_input_version(&desk);
    let again = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": true}"#);
    assert_eq!(kind_of(&again), UPDATE, "{again:?}");
    assert_eq!(deprecated(&desk, "exchange"), Some(true));
    assert_eq!(
        journal_input_version(&desk),
        version,
        "no write, no invalidation"
    );
    let restored = desk.ask(UPDATE, r#"{"wallet": "exchange", "deprecated": false}"#);
    assert_eq!(kind_of(&restored), UPDATE, "{restored:?}");
    assert!(
        journal_input_version(&desk) > version,
        "a real change still invalidates"
    );
}
