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
fn managed_confirmation_saves_the_preview_pdf_and_returns_only_metadata() {
    use kassiber_reports::export_request;
    use std::{fmt::Write, fs};

    const KIND: &str = "ui.reports.export_transaction_confirmation_pdf";
    assert!(export_request::handles(KIND));
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("book"), None).unwrap();
    let c = book.connection();
    c.execute_batch(include_str!("data/book.sql")).unwrap();
    let exports = root.path().join("private-exports");
    let export = |args: &Value| export_request::execute(c, KIND, args, &exports, &Fixed);
    let mut preview = request("in", "de");
    let mut opts = get(&preview, "options").unwrap().clone();
    kassiber_envelope::set(&mut opts, "amounts", s("both"));
    kassiber_envelope::set(&mut preview, "options", opts.clone());
    assert!(export(&opts).is_err()); // unconfirmed
    c.execute_batch("UPDATE transactions SET confirmed_at=occurred_at, fiat_currency='EUR'")
        .unwrap();
    for (field, value) in [
        ("workspace_id", "other"),
        ("profile_id", "other"),
        ("transaction_id", "no-tax"),
        ("amounts", "usd"),
        ("file", "other.pdf"),
    ] {
        let mut bad = opts.clone();
        kassiber_envelope::set(&mut bad, field, s(value));
        assert!(export(&bad).is_err(), "{field}");
    }
    assert!(!exports.exists());

    let before = c.total_changes();
    let reports = exports.join("reports");
    fs::create_dir_all(&reports).unwrap();
    let stem = "kassiber-transaction-confirmation-20261217-150405";
    let existing = reports.join(format!("{stem}.pdf"));
    fs::write(&existing, b"preserve").unwrap();
    let mut result = export(&opts).unwrap();
    assert_eq!(fs::read(existing).unwrap(), b"preserve");
    let pdf = fs::read(reports.join(format!("{stem}-2.pdf"))).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    // The code sits beside the PDF. The answer names neither path.
    let code = kassiber_custody::codec::to_json(get(&result, "verify_qr").unwrap());
    assert_eq!(code["status"], "created");
    assert_eq!(code["report_type"], "transaction-confirmation");
    assert_eq!(code["country"], "");
    assert!(code.get("file").is_none());
    assert!(reports.join(format!("{stem}-2.pdf.verify-qr.png")).exists());
    if let Value::Dict(fields) = &mut result {
        fields.retain(|(key, _)| *key != "verify_qr".into());
    }
    assert_eq!(
        kassiber_custody::codec::to_json(&result),
        serde_json::json!({
            "format": "pdf", "scope": "transaction_confirmation", "pages": 1, "bytes": pdf.len()
        })
    );
    let mut hex = String::new();
    for byte in pdf {
        write!(hex, "{byte:02x}").unwrap();
    }
    let shown = sheet(c, &preview).unwrap();
    assert!(get(&shown, "pdf_hex") == Some(&s(hex)));
    // The preview states the labels alone. The desktop makes the code when it
    // saves these bytes.
    let labels = kassiber_envelope::py_str(get(&shown, "verify_labels").unwrap());
    assert!(labels.starts_with("|transaction-confirmation|"), "{labels}");
    let text = kassiber_custody::codec::to_json(&shown).to_string();
    for made in [
        "verify_qr",
        "KFILE1",
        "89504e470d0a1a0a",
        "kassiber.app/verify",
    ] {
        assert!(!text.contains(made), "{made} in a preview");
    }
    assert_eq!(c.total_changes(), before);

    // A dangling link looks free to the allocator. Publication must still
    // refuse the occupied name, just as when another writer wins the race.
    #[cfg(unix)]
    {
        let occupied = reports.join(format!("{stem}-3.pdf"));
        let absent = root.path().join("not-created");
        std::os::unix::fs::symlink(&absent, &occupied).unwrap();
        let error = export(&opts).unwrap_err();
        assert!(error.hint.is_some() && !error.retryable);
        assert_eq!(fs::read_link(occupied).unwrap(), absent);
        assert!(!absent.exists());
    }

    let blocked = root.path().join("private-name");
    fs::write(&blocked, b"file").unwrap();
    let error = export_request::execute(c, KIND, &opts, &blocked, &Fixed).unwrap_err();
    assert_eq!(error.message, "Could not save the confirmation");
    assert!(error.details.is_none());
    assert!(c.is_autocommit());
}

#[test]
fn a_commit_failure_after_publishing_a_receipt_warns_against_retrying() {
    struct RejectCommit;
    impl kassiber_setup::Sources for RejectCommit {
        fn uuid(&self, _: &Connection) -> Result<String, AppError> {
            unreachable!()
        }
        fn now(&self, c: &Connection) -> Result<String, AppError> {
            // Fail at COMMIT, after the export has published the file.
            c.execute_batch("INSERT INTO child VALUES (1)").unwrap();
            kassiber_setup::Sources::now(&Fixed, c)
        }
    }

    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("book"), None).unwrap();
    let c = book.connection();
    c.execute_batch(include_str!("data/book.sql")).unwrap();
    c.execute_batch(
        "PRAGMA foreign_keys=ON;
        CREATE TEMP TABLE parent(id INTEGER PRIMARY KEY);
        CREATE TEMP TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);
        UPDATE transactions SET confirmed_at=occurred_at",
    )
    .unwrap();
    let exports = root.path().join("exports");
    let error = kassiber_reports::export_request::execute(
        c,
        "ui.reports.export_transaction_confirmation_pdf",
        get(&request("in", "en"), "options").unwrap(),
        &exports,
        &RejectCommit,
    )
    .unwrap_err();
    assert_eq!(error.code, "transaction_confirmation_published");
    assert!(!error.retryable && error.hint.is_some() && error.details.is_none());
    assert!(c.is_autocommit());
    let path = exports.join("reports/kassiber-transaction-confirmation-20261217-150405.pdf");
    assert!(std::fs::read(path).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn a_gross_debit_cannot_be_confirmed_as_a_payment_in_any_currency() {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("book"), None).unwrap();
    let c = book.connection();
    c.execute_batch(include_str!("data/book.sql")).unwrap();
    c.execute_batch("UPDATE transactions SET confirmed_at=occurred_at, fiat_currency='EUR', fee=0 WHERE id='out'").unwrap();
    let exports = root.path().join("exports");
    let mut args = request("out", "en");
    let mut options = get(&args, "options").unwrap().clone();
    // A send with a separate zero fee still has an exact principal.
    assert!(sheet(c, &args).is_ok());
    for evidence in [
        "UPDATE transactions SET amount_includes_fee=1 WHERE id='out'",
        r#"UPDATE transactions SET raw_json='{"_kassiber_fee_included":true}' WHERE id='out'"#,
        r#"UPDATE transactions SET raw_json='{"component":{"fee_attribution":"implicit_wallet_delta"}}' WHERE id='out'"#,
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,
         authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,
         graph_hash,quantity_hash,fee_attribution,observed_at,updated_at)
         VALUES('out','ws','p','cold',1,'[]','[]','bitcoin','main','test','graph','amount','implicit_wallet_delta','fixed','fixed')",
    ] {
        c.execute_batch(&format!("SAVEPOINT evidence; {evidence}")).unwrap();
        for mode in ["original", "both", "eur"] {
            kassiber_envelope::set(&mut options, "amounts", s(mode));
            kassiber_envelope::set(&mut args, "options", options.clone());
            assert_eq!(sheet(c, &args).unwrap_err().code, "transaction_confirmation_unsplit_debit", "{evidence}, {mode}");
            let error = kassiber_reports::export_request::execute(
                c, "ui.reports.export_transaction_confirmation_pdf", &options, &exports, &Fixed,
            ).unwrap_err();
            assert_eq!(error.code, "transaction_confirmation_unsplit_debit");
        }
        c.execute_batch("ROLLBACK TO evidence; RELEASE evidence").unwrap();
    }
    assert!(!exports.exists());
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
