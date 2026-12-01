//! Exchange movements whose counterpart is a record, not a wallet
//! observation (docs/reference/custody-resolution.md#recorded-counterparts):
//! an own wallet's file-imported row naming its txid, or another platform
//! wallet's movement row. Same txid and exact principal, or a platform row
//! without a txid and one exact candidate in the amount-and-time window,
//! books a transfer; several candidates hold; none leaves the rows as
//! before.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const TXID_A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const TXID_B: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const WITHDRAWN: &str = "2026-02-01T10:00:00Z";
const LATER: &str = "2026-02-01T11:00:00Z";
const REASON: &str = "exchange_recorded_counterpart";
const FEE: i64 = BTC / 10_000;

/// Bitstamp and Kraken wallets that bought 1.001 BTC each, and the owner's
/// file-imported wallets F and G (Ledger Live history, no observer).
fn book() -> Connection {
    let conn = open_book();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    for (id, label, kind) in [
        ("w-x", "Bitstamp", "bitstamp"),
        ("w-k", "Kraken", "kraken"),
        ("w-f", "Ledger F", "custom"),
        ("w-g", "Ledger G", "custom"),
    ] {
        insert_wallet(&conn, id, label, kind, chain.clone());
    }
    for wallet in ["w-x", "w-k"] {
        insert_tx(
            &conn,
            &format!("buy-{wallet}"),
            wallet,
            &format!("{wallet}:buy"),
            false,
            "2026-01-02T10:00:00Z",
            "inbound",
            BTC + BTC / 1000,
            0,
            "buy",
            r#"{"type": "2"}"#,
        );
    }
    conn
}

/// A platform movement row of `wallet`, naming `txid` (typed) or none.
#[allow(clippy::too_many_arguments)]
fn platform(
    conn: &Connection,
    id: &str,
    wallet: &str,
    txid: Option<&str>,
    at: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
) {
    let kind = if direction == "outbound" {
        "withdrawal"
    } else {
        "deposit"
    };
    insert_tx(
        conn,
        id,
        wallet,
        txid.unwrap_or(&format!("{wallet}:{id}")),
        txid.is_some(),
        at,
        direction,
        amount_msat,
        fee_msat,
        kind,
        &json!({"type": "1", "id": id}).to_string(),
    );
}

/// A file-imported row of `wallet` (a Ledger Live operation), naming
/// `txid` (typed) or none; never observed by a backend.
fn file_row(
    conn: &Connection,
    id: &str,
    wallet: &str,
    txid: Option<&str>,
    at: &str,
    direction: &str,
    amount_msat: i64,
) {
    let kind = if direction == "outbound" {
        "withdrawal"
    } else {
        "deposit"
    };
    insert_tx(
        conn,
        id,
        wallet,
        txid.unwrap_or(&format!("ledger:{id}")),
        txid.is_some(),
        at,
        direction,
        amount_msat,
        0,
        kind,
        &json!({"Operation Type": "IN", "Operation Hash": txid}).to_string(),
    );
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
}

/// Disposal, transfer and acquisition entries, the platform buys aside.
fn entries(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'acquisition')
           AND transaction_id NOT LIKE 'buy-%'
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    )
}

fn decisions(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        &format!(
            "SELECT source_transaction_id, target_transaction_id, 0 FROM journal_custody_decisions
             WHERE state = 'internal_verified' AND reason = '{REASON}' ORDER BY 1, 2"
        ),
    )
}

fn e(kind: &str, id: &str, quantity: i64) -> (String, String, i64) {
    (kind.to_owned(), id.to_owned(), quantity)
}

fn h(id: &str, reason: &str) -> (String, String, i64) {
    (id.to_owned(), reason.to_owned(), 0)
}

fn transfer(out: &str, incoming: &str, amount: i64, fee: i64) -> Vec<(String, String, i64)> {
    let mut moved = vec![
        e("transfer_in", incoming, amount),
        e("transfer_out", out, amount + fee),
    ];
    if fee > 0 {
        moved.insert(0, e("transfer_fee", out, fee));
    }
    moved
}

/// C1: a Kraken withdrawal naming the txid of a Ledger Live receipt of
/// exactly its principal books a transfer, as does a Bitstamp withdrawal
/// without a txid and the only file receipt in its window.
#[test]
fn a_file_receipt_naming_its_txid_is_the_withdrawal_s_counterpart() {
    let conn = book();
    platform(
        &conn,
        "kw",
        "w-k",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("kw", "fa", 0)]);
    assert_eq!(entries(&conn), transfer("kw", "fa", BTC / 2, FEE));

    let conn = book();
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("xw", "fa", 0)]);
    assert_eq!(entries(&conn), transfer("xw", "fa", BTC / 2, FEE));
}

/// C1 deposit: the owner's file-imported send credited exactly by the
/// platform an hour later.
#[test]
fn a_file_send_is_the_deposit_s_counterpart() {
    let conn = book();
    file_row(
        &conn,
        "fund",
        "w-f",
        Some(TXID_B),
        "2026-01-05T10:00:00Z",
        "inbound",
        BTC,
    );
    file_row(
        &conn,
        "fs",
        "w-f",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        3 * BTC / 10,
    );
    platform(&conn, "xd", "w-x", None, LATER, "inbound", 3 * BTC / 10, 0);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("fs", "xd", 0)]);
    let moved: Vec<_> = entries(&conn)
        .into_iter()
        .filter(|entry| entry.1 != "fund")
        .collect();
    assert_eq!(moved, transfer("fs", "xd", 3 * BTC / 10, 0));
}

/// A file row without a txid, of another amount, or outside the window is
/// no counterpart: the withdrawal stays a presumed disposal (a payment to
/// someone else) and the receipt an acquisition.
#[test]
fn a_file_row_without_a_txid_or_exact_amount_never_counts() {
    for (txid, amount, at) in [
        (None, BTC / 2, LATER),
        (Some(TXID_A), BTC / 2 - 1_000, LATER),
        (Some(TXID_A), BTC / 2, "2026-02-05T11:00:00Z"),
    ] {
        let conn = book();
        platform(
            &conn,
            "xw",
            "w-x",
            None,
            WITHDRAWN,
            "outbound",
            BTC / 2,
            FEE,
        );
        file_row(&conn, "fa", "w-f", txid, at, "inbound", amount);
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{:?}", held(&conn));
        assert!(decisions(&conn).is_empty(), "{txid:?} {amount} {at}");
        let entries = entries(&conn);
        assert!(
            entries.contains(&e("disposal", "xw", BTC / 2 + FEE)),
            "{entries:?}"
        );
        assert!(
            entries.contains(&e("acquisition", "fa", amount)),
            "{entries:?}"
        );
    }
    // The same txid with another principal stays apart too.
    let conn = book();
    platform(
        &conn,
        "kw",
        "w-k",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 4);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(entries(&conn).contains(&e("disposal", "kw", BTC / 2 + FEE)));
    // A row its backend observed differently (a stale observation) is no
    // record of the owner's to rely on.
    let conn = book();
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
    stamp(&conn, "fa", "w-f", TXID_A, BTC / 4, "{}");
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(entries(&conn).contains(&e("disposal", "xw", BTC / 2 + FEE)));
    // Two file rows naming one txid are no exchange move.
    let conn = book();
    file_row(
        &conn,
        "fs",
        "w-f",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        BTC / 2,
    );
    file_row(&conn, "ga", "w-g", Some(TXID_A), LATER, "inbound", BTC / 2);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
}

/// Two file receipts fit one withdrawal: by amount and time (two
/// A receipt just outside the window is no rival: the one inside links.
#[test]
fn a_receipt_outside_the_window_is_no_second_candidate() {
    let conn = book();
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 4,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 4);
    // 73 hours after the withdrawal: past the 72-hour window.
    file_row(
        &conn,
        "gb",
        "w-g",
        Some(TXID_B),
        "2026-02-04T11:00:00Z",
        "inbound",
        BTC / 4,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("xw", "fa", 0)]);
    assert!(entries(&conn).contains(&e("acquisition", "gb", BTC / 4)));
}

/// Two file receipts fit one withdrawal: by amount and time (two
/// transactions in F and G), or by one txid both name. The withdrawal is
/// held naming both, and both wait on it.
#[test]
fn two_file_candidates_hold_the_withdrawal() {
    let conn = book();
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 4,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 4);
    file_row(&conn, "gb", "w-g", Some(TXID_B), LATER, "inbound", BTC / 4);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert_eq!(
        held(&conn),
        vec![
            h("fa", "transfer_pair_dependency_blocked"),
            h("gb", "transfer_pair_dependency_blocked"),
            h("xw", "exchange_transfer_ambiguous"),
        ]
    );

    let conn = book();
    platform(
        &conn,
        "kw",
        "w-k",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 4);
    file_row(&conn, "ga", "w-g", Some(TXID_A), LATER, "inbound", BTC / 4);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert_eq!(
        held(&conn),
        vec![
            h("fa", "transfer_pair_dependency_blocked"),
            h("ga", "transfer_pair_dependency_blocked"),
            h("kw", "exchange_transfer_ambiguous"),
        ]
    );
}

/// An observed receipt the amount-and-time rule links wins: the equal file
/// receipt in another wallet neither displaces it nor is linked.
#[test]
fn an_observed_counterpart_is_never_displaced() {
    let conn = book();
    let chain = json!({"chain": "bitcoin", "network": "main", "addresses": [ADDRESS_A]});
    insert_wallet(&conn, "w-a", "Wallet A", "address", chain);
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_B), LATER, "inbound", BTC / 2);
    let script = kassiber_wallets::config::bitcoin_address_script(ADDRESS_A).unwrap();
    let raw = json!({
        "txid": TXID_A,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": TXID_B, "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script, "value": BTC / 2 / 1_000},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
        ]
    })
    .to_string();
    insert_tx(
        &conn,
        "in-a",
        "w-a",
        TXID_A,
        true,
        LATER,
        "inbound",
        BTC / 2,
        0,
        "deposit",
        &raw,
    );
    stamp(&conn, "in-a", "w-a", TXID_A, BTC / 2, &raw);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(decisions(&conn).is_empty());
    let observed = rows(
        &conn,
        "SELECT source_transaction_id, target_transaction_id, 0 FROM journal_custody_decisions
         WHERE reason = 'exchange_amount_time_unique'",
    );
    assert_eq!(observed, vec![e("xw", "in-a", 0)]);
    assert!(entries(&conn).contains(&e("acquisition", "fa", BTC / 2)));
}

/// C4: a Kraken withdrawal and a Bitstamp deposit of the same principal
/// book one transfer, by the txid both name or, naming none, by amount and
/// time.
#[test]
fn two_exchange_accounts_link_by_txid_or_amount_and_time() {
    for txid in [Some(TXID_A), None] {
        let conn = book();
        platform(
            &conn,
            "kw",
            "w-k",
            txid,
            WITHDRAWN,
            "outbound",
            BTC / 2,
            FEE,
        );
        platform(&conn, "xd", "w-x", txid, LATER, "inbound", BTC / 2, 0);
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{:?}", held(&conn));
        assert_eq!(decisions(&conn), vec![e("kw", "xd", 0)], "{txid:?}");
        assert_eq!(entries(&conn), transfer("kw", "xd", BTC / 2, FEE));
    }
    // The withdrawal names its txid, the deposit none.
    let conn = book();
    platform(
        &conn,
        "kw",
        "w-k",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    platform(&conn, "xd", "w-x", None, LATER, "inbound", BTC / 2, 0);
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("kw", "xd", 0)]);
}

/// C4 ambiguity and boundaries: two deposits in two other accounts hold the
/// withdrawal; a withdrawal and deposit of one account, or a deposit with a
/// fee of its own, never link.
#[test]
fn two_exchange_deposits_hold_and_one_account_never_links_itself() {
    let conn = book();
    insert_wallet(
        &conn,
        "w-r",
        "River",
        "river",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    platform(
        &conn,
        "kw",
        "w-k",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    platform(&conn, "xd", "w-x", None, LATER, "inbound", BTC / 2, 0);
    platform(&conn, "rd", "w-r", None, LATER, "inbound", BTC / 2, 0);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert_eq!(
        held(&conn),
        vec![
            h("kw", "exchange_transfer_ambiguous"),
            h("rd", "exchange_transfer_ambiguous"),
            h("xd", "exchange_transfer_ambiguous"),
        ]
    );

    let conn = book();
    platform(
        &conn,
        "kw",
        "w-k",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    platform(&conn, "kd", "w-k", None, LATER, "inbound", BTC / 2, 0);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));

    let conn = book();
    platform(
        &conn,
        "kw",
        "w-k",
        Some(TXID_A),
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    platform(
        &conn,
        "xd",
        "w-x",
        Some(TXID_A),
        LATER,
        "inbound",
        BTC / 2,
        FEE,
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
}

/// Undoing the recorded move (a pair dismissal) books both rows on their
/// own again.
#[test]
fn a_dismissal_undoes_the_recorded_move() {
    let conn = book();
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
    );
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("xw", "fa", 0)]);
    conn.execute(
        "INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,reason,created_at,expires_at)
         VALUES('d1','w','p','xw','fa',?,'2026-11-30T12:00:00Z','2036-11-28T12:00:00Z')",
        params!["Automatic pairing undone from custody lineage"],
    )
    .unwrap();
    conn.execute(
        "UPDATE profiles SET journal_input_version = journal_input_version + 1 WHERE id = 'p'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(entries(&conn).contains(&e("disposal", "xw", BTC / 2 + FEE)));
}
