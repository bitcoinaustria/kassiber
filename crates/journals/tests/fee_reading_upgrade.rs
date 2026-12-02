//! `fee-inclusive-sends-v1` through journal processing
//! (docs/reference/database-compatibility.md#fee-inclusive-ledger-live-and-phoenix-sends):
//! a book an earlier build processed holds two Ledger Live sends stored with
//! the fee on top. Opening it repairs the one its stored export row proves and
//! keeps the other; the rebuild holds that one (`fee_reading_needs_reimport`)
//! so reports stay blocked until it is corrected.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_envelope::s;
use kassiber_pyjson::Value as Py;

const PROVABLE: &str = r#"{"Operation Date": "2026-02-01T10:00:00Z", "Currency Ticker": "BTC", "Operation Type": "OUT", "Operation Amount": "-0.00200000", "Operation Fees": "0.00001000", "Operation Hash": "a"}"#;
const UNPROVABLE: &str = r#"{"Operation Date": "2026-02-02T10:00:00Z", "Currency Ticker": "BTC", "Operation Type": "OUT", "Operation Amount": "(0.003)", "Operation Fees": "0.00001000", "Operation Hash": "b"}"#;

fn holds(conn: &kassiber_store::rusqlite::Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines WHERE reason = 'fee_reading_needs_reimport' ORDER BY 1",
    )
}

#[test]
fn upgrade_repairs_proven_sends_and_holds_the_rest_through_rebuild() {
    let root = Scratch::new("fee-reading");
    {
        let book = kassiber_store::Book::create(root.path(), None).unwrap();
        let conn = book.connection();
        seed_scope(conn);
        insert_wallet(conn, "w-ledger", "Ledger", "custom", serde_json::json!({}));
        insert_tx(
            conn,
            "buy",
            "w-ledger",
            "buy",
            false,
            "2026-01-01T10:00:00Z",
            "inbound",
            msat("0.01"),
            0,
            "buy",
            "{}",
        );
        insert_tx(
            conn,
            "send-a",
            "w-ledger",
            "a",
            false,
            "2026-02-01T10:00:00Z",
            "outbound",
            msat("0.002"),
            msat("0.00001"),
            "withdrawal",
            PROVABLE,
        );
        insert_tx(
            conn,
            "send-b",
            "w-ledger",
            "b",
            false,
            "2026-02-02T10:00:00Z",
            "outbound",
            msat("0.003"),
            msat("0.00001"),
            "withdrawal",
            UNPROVABLE,
        );
        let semantics = kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION;
        conn.execute(
            "UPDATE profiles SET last_processed_at='2026-11-12T00:00:00Z', last_processed_tx_count=3,
             journal_input_version=1, last_processed_input_version=1 WHERE id='p'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE profiles SET journal_semantics_version=?1,
             required_journal_semantics_version=?1 WHERE id='p'",
            [semantics],
        )
        .unwrap();
        assert_eq!(readiness(conn).1, s("current"));
    }
    let book = kassiber_store::Book::open_migrating(
        root.path(),
        kassiber_store::OpenOptions::default(),
        true,
    )
    .unwrap();
    let conn = book.connection();
    let flags = rows(
        conn,
        "SELECT id, '', amount_includes_fee FROM transactions WHERE direction='outbound' ORDER BY id",
    );
    assert_eq!(
        flags,
        [
            ("send-a".to_owned(), String::new(), 1),
            ("send-b".to_owned(), String::new(), 0),
        ]
    );
    assert_eq!(readiness(conn), (Py::Bool(false), s("not_processed")));
    // The rebuild alone does not make the book ready: the unproven send
    // stays held.
    run_journals(conn);
    assert_eq!(
        holds(conn),
        [(
            "send-b".to_owned(),
            "fee_reading_needs_reimport".to_owned(),
            0
        )]
    );
    assert_eq!(readiness(conn).0, Py::Bool(false));
    // Correcting it (what a re-import of a reproducing export does) clears
    // the hold on the next rebuild.
    conn.execute_batch(
        "UPDATE transactions SET amount_includes_fee=1 WHERE id='send-b';
         UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p';",
    )
    .unwrap();
    run_journals(conn);
    assert!(holds(conn).is_empty());
    assert_eq!(readiness(conn), (Py::Bool(true), s("current")));
    drop(book);
    // The repair ran once: a book this build rebuilt stays current when it
    // is opened again.
    let book = kassiber_store::Book::open_migrating(
        root.path(),
        kassiber_store::OpenOptions::default(),
        true,
    )
    .unwrap();
    assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
}
