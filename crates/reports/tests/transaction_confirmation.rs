use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_store::{rusqlite::Connection, Book};

struct Fixed;
impl kassiber_setup::Sources for Fixed {
    fn now(&self, _: &Connection) -> Result<String, AppError> {
        Ok("2026-12-17T15:04:05Z".into())
    }
    fn uuid(&self, _: &Connection) -> Result<String, AppError> {
        unreachable!()
    }
}

fn request(id: &str, language: &str) -> Value {
    dict([
        ("report", s("transaction_confirmation")),
        ("page", Value::Int(1.into())),
        (
            "options",
            dict([
                ("transaction_id", s(id)),
                ("language", s(language)),
                ("workspace_id", s("ws")),
                ("profile_id", s("p")),
            ]),
        ),
    ])
}

fn sheet(conn: &Connection, args: &Value) -> Result<Value, AppError> {
    kassiber_reports::execute_with_sources(conn, "ui.reports.preview_layout", args, &Fixed)
}

#[test]
fn confirmation_is_one_local_sheet_for_the_requested_leg() {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("book"), None).unwrap();
    let c = book.connection();
    c.execute_batch(include_str!("data/book.sql")).unwrap();
    c.execute_batch(
        "UPDATE wallets SET kind='address',config_json='{\"network\":\"regtest\"}';
        UPDATE transactions SET fiat_currency='EUR', confirmed_at='2025-01-03T13:04:23+01:00',external_id_kind='txid',
        external_id=lower(hex(zeroblob(32))) WHERE id IN ('in','out');",
    )
    .unwrap();
    let before = c.total_changes();
    for (id, lang, amounts) in [
        ("in", "de", Some("both")),
        ("out", "en", None),
        ("out", "de", Some("eur")),
        ("in", "en", Some("eur")),
    ] {
        let mut args = request(id, lang);
        if let Some(mode) = amounts {
            let mut opts = get(&args, "options").unwrap().clone();
            kassiber_envelope::set(&mut opts, "amounts", s(mode));
            kassiber_envelope::set(&mut args, "options", opts);
        }
        let reply = sheet(c, &args).unwrap();
        assert_eq!(get(&reply, "eur_available"), Some(&Value::Bool(true)));
        assert_eq!(get(&reply, "pages"), Some(&Value::Int(1.into())));
        assert_eq!(get(&reply, "language"), Some(&s(lang)));
        let reply = kassiber_custody::codec::to_json(&reply);
        assert!(reply["pdf_hex"].as_str().unwrap().starts_with("255044462d"));
        assert!(reply["sheets"][0]["svg"]
            .as_str()
            .unwrap()
            .contains("viewBox="));
    }
    assert_eq!(c.total_changes(), before);
}

#[test]
fn cannot_issue_from_a_status_mark_different_book_or_injected_amount() {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("book"), None).unwrap();
    let c = book.connection();
    c.execute_batch(include_str!("data/book.sql")).unwrap();
    c.execute_batch("UPDATE transactions SET review_status='completed'")
        .unwrap();
    let args = request("out", "de");
    assert!(sheet(c, &args).is_err());
    c.execute_batch("UPDATE transactions SET confirmed_at=occurred_at")
        .unwrap();
    let mut second_page = args.clone();
    kassiber_envelope::set(&mut second_page, "page", Value::Int(2.into()));
    assert!(sheet(c, &second_page).is_err());
    assert!(sheet(c, &request("no-tax", "de")).is_err()); // quarantined
    assert!(sheet(c, &request("in", "xx")).is_err());
    for change in [
        "review_status='pending'",
        "review_status='failed'",
        "review_status='review'",
        "kind='fee'",
        "kind='lost'",
        "kind='stolen'",
        "kind_override='fee'",
        "kind_override='lost'",
        "kind_override='stolen'",
        "direction='unknown'",
        "amount=0",
        "amount_includes_fee=1,fee=amount",
        "excluded=1",
        "confirmed_at='invalid'",
        "confirmed_at='1970-01-01T00:00:00Z'",
    ] {
        c.execute_batch(&format!(
            "SAVEPOINT check_entry; UPDATE transactions SET {change} WHERE id='out'"
        ))
        .unwrap();
        assert!(sheet(c, &args).is_err(), "{change}");
        c.execute_batch("ROLLBACK TO check_entry; RELEASE check_entry")
            .unwrap();
    }
    let mut injected = args.clone();
    let mut opts = get(&args, "options").unwrap().clone();
    kassiber_envelope::set(&mut opts, "amount", s("100"));
    kassiber_envelope::set(&mut injected, "options", opts);
    assert!(sheet(c, &injected).is_err());
    let mut opts = get(&args, "options").unwrap().clone();
    kassiber_envelope::set(&mut opts, "amounts", s("usd"));
    kassiber_envelope::set(&mut injected, "options", opts);
    assert!(sheet(c, &injected).is_err());
    c.execute_batch("UPDATE settings SET value='other' WHERE key='context_profile'")
        .unwrap();
    assert!(sheet(c, &args).is_err());
}
