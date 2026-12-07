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

/// The Savings descriptor wallet: a funding receipt and the observed send
/// whose txid a board names.
fn savings(conn: &Connection) {
    insert_wallet(
        conn,
        "w-s",
        "coinos Savings",
        "descriptor",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        conn,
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
        conn,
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
        conn,
        "save-send",
        "w-s",
        TXID,
        "outbound",
        100_000 * SAT,
        300 * SAT,
        "{}",
    );
}

fn file_import(
    conn: &Connection,
    path: &std::path::Path,
    format: kassiber_wallets::file_import::Format,
) {
    kassiber_wallets::file_import::execute(
        conn,
        kassiber_wallets::file_import::Request {
            profile_id: "p".into(),
            wallet: "coinos Spending".into(),
            file: path.to_string_lossy().into_owned(),
            format,
            mode: None,
            companion: None,
            timezone: None,
            changed_rows: None,
            amount_includes_fee: None,
        },
        None,
    )
    .unwrap();
}

fn id_of(conn: &Connection, external: &str) -> String {
    conn.query_row(
        "SELECT id FROM transactions WHERE external_id = ?",
        [external],
        |r| r.get(0),
    )
    .unwrap()
}

/// A board from the coinos v3 import names the Savings descriptor wallet's
/// observed send: custody meets them as one event and holds both legs for
/// review; neither side books a disposal or an acquisition of the board.
#[test]
fn a_board_meets_the_savings_send_by_txid_and_is_held_for_review() {
    let scratch = Scratch::new("coinosv3-board");
    let conn = book();
    savings(&conn);
    let path = scratch.path().join("coinos-history-2026-01-15.csv");
    std::fs::write(
        &path,
        format!("Date (UTC),Account,Type,Rail,Amount (sats),Fee (sats),Net (sats),Net (EUR at the time),Status,Transaction / payment hash,To,Invoice,Note\r\n2026-01-06 10:20:00,Spending,board,onchain,99500,0,99500,89.55,complete,{TXID},,,\r\n"),
    )
    .unwrap();
    file_import(
        &conn,
        &path,
        kassiber_wallets::file_import::Format::CoinosV3,
    );
    let board = id_of(&conn, &format!("coinosv3:board:{TXID}"));
    run_journals(&conn);
    let mut expected = vec![
        (
            board.clone(),
            "recorded_transfer_authority_conflict".to_owned(),
            0,
        ),
        (
            "save-send".to_owned(),
            "transfer_pair_dependency_blocked".to_owned(),
            0,
        ),
    ];
    expected.sort();
    assert_eq!(held(&conn), expected);
    assert!(decisions(&conn).is_empty());
    assert!(entries(&conn, &board).is_empty());
    assert!(entries(&conn, "save-send").is_empty());
}

/// The wallet kind alone is no evidence: a generic file's row in the
/// `coinosv3` wallet naming the Savings txid, even one claiming the
/// importer's mark (stripped on import), is held alone and never holds the
/// observed send.
#[test]
fn a_generic_row_in_a_coinosv3_wallet_never_holds_the_savings_send() {
    let scratch = Scratch::new("coinosv3-generic-board");
    let conn = book();
    savings(&conn);
    let path = scratch.path().join("generic.json");
    std::fs::write(
        &path,
        json!([{
            "id": format!("coinosv3:board:{TXID}"), "occurred_at": "2026-01-06T10:20:00Z",
            "confirmed_at": "2026-01-06T10:20:00Z", "direction": "inbound", "asset": "BTC",
            "amount": "0.000995", "fee": "0", "kind": "deposit",
            "raw_json": {
                "_kassiber_coinosv3": "coinosv3_csv", "source": "coinosv3_csv",
                "type": "board", "rail": "onchain", "txid": TXID,
            },
        }])
        .to_string(),
    )
    .unwrap();
    file_import(&conn, &path, kassiber_wallets::file_import::Format::Json);
    let board = id_of(&conn, &format!("coinosv3:board:{TXID}"));
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![(board, "recorded_transfer_authority_conflict".into(), 0)]
    );
}

/// The importer's mark on a row that is no board, offboard or exit (here a
/// renewal stored with a txid) never holds the observed send either.
#[test]
fn a_marked_row_of_another_type_never_holds_the_savings_send() {
    let conn = book();
    savings(&conn);
    insert_tx(
        &conn,
        "renewal",
        "w-co",
        &format!("coinosv3:refresh:{TXID}"),
        false,
        "2026-01-06T10:20:00Z",
        "inbound",
        99_500 * SAT,
        0,
        "deposit",
        &json!({"_kassiber_coinosv3": "coinosv3_csv", "source": "coinosv3_csv", "type": "refresh", "rail": "ark", "txid": TXID})
            .to_string(),
    );
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![(
            "renewal".into(),
            "recorded_transfer_authority_conflict".into(),
            0
        )]
    );
}
