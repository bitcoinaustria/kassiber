//! coinos v3 Spending rows (docs/reference/coinosv3.md#links-to-other-wallets)
//! through SQLite and journal processing: a Lightning row the importer stored
//! with its payment hash links to a platform's Lightning payout as Phoenix's
//! does, and a board naming the Savings wallet's observed transaction meets
//! it as one event, held for review rather than booked as a disposal.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TXID: &str = "e268b9b4aec632f82850c83b8e7be0c25e7506564bcee6cc80dd5d39afd59540";
const SAT: i64 = 1_000;

fn book() -> Connection {
    let conn = open_book();
    insert_wallet(&conn, "w-co", "coinos Spending", "coinosv3", json!({}));
    conn
}

/// The row came from a file import of `format`, as the importer records it.
fn imported(conn: &Connection, id: &str, format: &str) {
    conn.execute(
        "INSERT OR IGNORE INTO import_batches(id,workspace_id,profile_id,source_format,imported_at) VALUES(?1,'w','p',?2,'2026-11-30T12:00:00Z')",
        params![format!("batch-{format}"), format],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES(?,?)",
        params![format!("batch-{format}"), id],
    )
    .unwrap();
}

fn hashed(conn: &Connection, id: &str) {
    conn.execute(
        "UPDATE transactions SET payment_hash = ?, payment_hash_source = 'importer' WHERE id = ?",
        params![HASH, id],
    )
    .unwrap();
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
}

fn decisions(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT source_transaction_id, target_transaction_id, 0 FROM journal_custody_decisions
         WHERE state = 'internal_verified' ORDER BY 1, 2",
    )
}

fn entries(conn: &Connection, id: &str) -> Vec<(String, String, i64)> {
    rows(
        conn,
        &format!(
            "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
             WHERE transaction_id = '{id}' ORDER BY entry_type"
        ),
    )
}

/// A Strike Lightning withdrawal paying the coinos v3 invoice books one
/// transfer, as one paying Phoenix does.
#[test]
fn strike_lightning_withdrawal_to_coinosv3_books_a_transfer() {
    let conn = book();
    insert_wallet(
        &conn,
        "w-x",
        "Strike",
        "strike",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        r#"{"_strike_lightning": false}"#,
    );
    insert_tx(
        &conn,
        "w1",
        "w-x",
        "strike:w1",
        false,
        "2026-02-01T10:00:00Z",
        "outbound",
        2_100 * SAT,
        100 * SAT,
        "withdrawal",
        r#"{"_strike_lightning": true}"#,
    );
    hashed(&conn, "w1");
    imported(&conn, "w1", "strike_csv");
    insert_tx(
        &conn,
        "co-in",
        "w-co",
        &format!("coinosv3:ln-receive:{HASH}"),
        false,
        "2026-02-01T10:00:02Z",
        "inbound",
        2_100 * SAT,
        0,
        "receive",
        r#"{"source": "coinosv3_csv", "type": "ln-receive", "rail": "lightning"}"#,
    );
    hashed(&conn, "co-in");
    imported(&conn, "co-in", "coinosv3_csv");
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![("w1".into(), "co-in".into(), 0)]);
}

/// The same row from a generic file import carries no adapter hash, and a
/// `coinosv3` wallet is no Lightning wallet kind: it never links.
#[test]
fn a_coinosv3_hash_from_a_generic_file_never_links() {
    let conn = book();
    insert_wallet(
        &conn,
        "w-x",
        "Strike",
        "strike",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        "{}",
    );
    insert_tx(
        &conn,
        "w1",
        "w-x",
        "strike:w1",
        false,
        "2026-02-01T10:00:00Z",
        "outbound",
        2_100 * SAT,
        100 * SAT,
        "withdrawal",
        r#"{"_strike_lightning": true}"#,
    );
    hashed(&conn, "w1");
    imported(&conn, "w1", "strike_csv");
    insert_tx(
        &conn,
        "co-in",
        "w-co",
        &format!("coinosv3:ln-receive:{HASH}"),
        false,
        "2026-02-01T10:00:02Z",
        "inbound",
        2_100 * SAT,
        0,
        "receive",
        "{}",
    );
    hashed(&conn, "co-in");
    imported(&conn, "co-in", "csv");
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
}

/// A board names the Savings descriptor wallet's observed send: custody
/// meets them as one event and holds the file row for review; neither side
/// books a disposal or an acquisition of the board.
#[test]
fn a_board_meets_the_savings_send_by_txid_and_is_held_for_review() {
    let conn = book();
    insert_wallet(
        &conn,
        "w-s",
        "coinos Savings",
        "descriptor",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "fund",
        "w-s",
        &"aa".repeat(32),
        true,
        "2026-01-05T09:00:00Z",
        "inbound",
        200_000 * SAT,
        0,
        "receive",
        "{}",
    );
    insert_tx(
        &conn,
        "save-send",
        "w-s",
        TXID,
        true,
        "2026-01-06T10:00:00Z",
        "outbound",
        100_000 * SAT,
        300 * SAT,
        "send",
        "{}",
    );
    stamp_observed(
        &conn,
        "save-send",
        "w-s",
        TXID,
        "outbound",
        100_000 * SAT,
        300 * SAT,
        "{}",
    );
    insert_tx(
        &conn,
        "board",
        "w-co",
        &format!("coinosv3:board:{TXID}"),
        false,
        "2026-01-06T10:20:00Z",
        "inbound",
        99_500 * SAT,
        0,
        "deposit",
        &json!({"source": "coinosv3_csv", "type": "board", "rail": "onchain", "txid": TXID})
            .to_string(),
    );
    imported(&conn, "board", "coinosv3_csv");
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![
            (
                "board".into(),
                "recorded_transfer_authority_conflict".into(),
                0
            ),
            (
                "save-send".into(),
                "transfer_pair_dependency_blocked".into(),
                0
            ),
        ]
    );
    assert!(decisions(&conn).is_empty());
    assert!(entries(&conn, "board").is_empty());
    assert!(entries(&conn, "save-send").is_empty());
}
