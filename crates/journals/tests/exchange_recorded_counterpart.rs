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
use kassiber_envelope::s;
use kassiber_pyjson::Value as Py;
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

/// Marks row `id` as naming `address` (the importers' shared
/// `_kassiber_address`): where a withdrawal paid, or where a receipt or
/// deposit was credited.
fn names(conn: &Connection, id: &str, address: &str) {
    conn.execute(
        "UPDATE transactions SET raw_json = json_set(raw_json, '$._kassiber_address', ?) WHERE id = ?",
        params![address, id],
    )
    .unwrap();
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

/// A same-txid group holds only while its receipts conserve the
/// withdrawal's principal (here together), and dismissing the pairings
/// releases it: the rows then book on their own.
#[test]
fn a_shared_txid_holds_only_conserving_candidates_until_dismissed() {
    let group = |second: i64| {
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
        file_row(&conn, "ga", "w-g", Some(TXID_A), LATER, "inbound", second);
        conn
    };
    // 0.25 + 0.2 BTC is no candidate for 0.5 BTC: this rule holds nothing,
    // and the rows keep the recorded fan-out's own hold.
    let conn = group(BTC / 5);
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![
            h("fa", "owned_fanout_unresolved"),
            h("ga", "owned_fanout_unresolved"),
            h("kw", "owned_fanout_unresolved"),
        ]
    );

    let conn = group(BTC / 4);
    for (n, receipt) in ["fa", "ga"].iter().enumerate() {
        conn.execute(
            "INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,reason,created_at,expires_at)
             VALUES(?,'w','p','kw',?,'user dismissed from review queue','2026-11-30T12:00:00Z','2036-11-28T12:00:00Z')",
            params![format!("d{n}"), receipt],
        )
        .unwrap();
    }
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(decisions(&conn).is_empty());
}

/// R1-SPEC-01: an exchange batch pays many customers in one transaction.
/// A withdrawal to someone else's address and a credit to another address
/// of the owner's (a file receipt, or a second exchange account) naming the
/// same batch txid are no transfer: the withdrawal stays a disposal. The
/// same named address links.
#[test]
fn a_batch_txid_links_only_rows_naming_the_same_address() {
    for (receipt, wallet, file) in [("fa", "w-f", true), ("xd", "w-x", false)] {
        for (credited, linked) in [(ADDRESS_B, false), (ADDRESS_A, true)] {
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
            names(&conn, "kw", ADDRESS_A);
            if file {
                file_row(
                    &conn,
                    receipt,
                    wallet,
                    Some(TXID_A),
                    LATER,
                    "inbound",
                    BTC / 2,
                );
            } else {
                platform(
                    &conn,
                    receipt,
                    wallet,
                    Some(TXID_A),
                    LATER,
                    "inbound",
                    BTC / 2,
                    0,
                );
            }
            names(&conn, receipt, credited);
            run_journals(&conn);
            let expected = if linked {
                vec![e("kw", receipt, 0)]
            } else {
                vec![]
            };
            assert_eq!(decisions(&conn), expected, "{receipt} {credited}");
            assert_eq!(
                entries(&conn).contains(&e("disposal", "kw", BTC / 2 + FEE)),
                !linked,
                "{receipt} {credited}"
            );
        }
    }
    // Two exchange accounts on one txid, neither naming an address: no
    // link, since the batch may have paid anyone.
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
        0,
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
}

/// R1-SPEC-03: a CoinTracking or Blockpit migration row is never a file
/// record of an own wallet, whatever txid it names.
#[test]
fn a_migration_row_is_never_a_recorded_counterpart() {
    for kind in ["cointracking", "blockpit"] {
        let conn = book();
        insert_wallet(
            &conn,
            "w-m",
            "Migration",
            kind,
            json!({"chain": "bitcoin", "network": "main"}),
        );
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
        file_row(&conn, "ma", "w-m", Some(TXID_A), LATER, "inbound", BTC / 2);
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{kind}");
        assert!(entries(&conn).contains(&e("disposal", "xw", BTC / 2 + FEE)));
    }
}

/// R1-SPEC-04: a withdrawal the owner marked as loan collateral is the
/// loan's, never a recorded transfer.
#[test]
fn a_loan_leg_is_never_a_recorded_transfer() {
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
        file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
        conn.execute(
            "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,role,created_at)
             VALUES('l1','w','p','kw','collateral_lock','2026-11-30T12:00:00Z')",
            [],
        )
        .unwrap();
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{txid:?}");
    }
}

/// R1-SPEC-02: a withdrawal paid in one observed transaction to wallets A
/// and B links to those receipts even when a file row names that
/// transaction too; an unrelated file receipt of the whole amount stays
/// apart.
#[test]
fn a_file_row_never_breaks_an_observed_split() {
    let conn = book();
    for (id, address) in [("w-a", ADDRESS_A), ("w-b", ADDRESS_B)] {
        let chain = json!({"chain": "bitcoin", "network": "main", "addresses": [address]});
        insert_wallet(&conn, id, id, "address", chain);
    }
    platform(
        &conn,
        "xw",
        "w-x",
        None,
        WITHDRAWN,
        "outbound",
        3 * BTC / 4,
        FEE,
    );
    let script = |a| kassiber_wallets::config::bitcoin_address_script(a).unwrap();
    let raw = json!({
        "txid": TXID_A,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": TXID_B, "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script(ADDRESS_A), "value": BTC / 2 / 1_000},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
            {"scriptpubkey": script(ADDRESS_B), "value": BTC / 4 / 1_000},
        ]
    })
    .to_string();
    for (id, wallet, amount) in [("in-a", "w-a", BTC / 2), ("in-b", "w-b", BTC / 4)] {
        insert_tx(
            &conn, id, wallet, TXID_A, true, LATER, "inbound", amount, 0, "deposit", &raw,
        );
        stamp(&conn, id, wallet, TXID_A, amount, &raw);
    }
    file_row(&conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
    file_row(
        &conn,
        "gb",
        "w-g",
        Some(TXID_B),
        LATER,
        "inbound",
        3 * BTC / 4,
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    let observed = rows(
        &conn,
        "SELECT source_transaction_id, target_transaction_id, 0 FROM journal_custody_decisions
         WHERE reason = 'exchange_amount_time_unique' ORDER BY 2",
    );
    assert_eq!(observed, vec![e("xw", "in-a", 0), e("xw", "in-b", 0)]);
    assert!(entries(&conn).contains(&e("acquisition", "gb", 3 * BTC / 4)));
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
/// book one transfer, by the txid and address both name or, naming no txid,
/// by amount and time.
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
        // On one txid, both name the address the deposit credited.
        names(&conn, "kw", ADDRESS_A);
        names(&conn, "xd", ADDRESS_A);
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
    // Both name one address, so only the deposit's own fee keeps them apart.
    names(&conn, "kw", ADDRESS_A);
    names(&conn, "xd", ADDRESS_A);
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

/// R1-STD-03: a processed book written before recorded counterparts (a
/// disposal for the withdrawal, journals current) reopens stale through
/// `exchange-recorded-counterpart-v1`, rebuilds with the recorded move, and
/// stays current on the next open.
#[test]
fn upgrade_invalidates_a_processed_book_with_a_file_receipt_until_rebuilt() {
    let open = |path: &std::path::Path| {
        kassiber_store::Book::open_migrating(path, kassiber_store::OpenOptions::default(), true)
            .unwrap()
    };
    let root = Scratch::new("recorded-counterpart-upgrade");
    {
        let book = kassiber_store::Book::create(root.path(), None).unwrap();
        let conn = book.connection();
        seed_scope(conn);
        let chain = json!({"chain": "bitcoin", "network": "main"});
        insert_wallet(conn, "w-x", "Bitstamp", "bitstamp", chain.clone());
        insert_wallet(conn, "w-f", "Ledger F", "ledgerlive", chain);
        insert_tx(
            conn,
            "buy-w-x",
            "w-x",
            "w-x:buy",
            false,
            "2026-01-02T10:00:00Z",
            "inbound",
            BTC,
            0,
            "buy",
            r#"{"type": "2"}"#,
        );
        platform(conn, "xw", "w-x", None, WITHDRAWN, "outbound", BTC / 2, FEE);
        file_row(conn, "fa", "w-f", Some(TXID_A), LATER, "inbound", BTC / 2);
        conn.execute(
            "INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at)
             VALUES('old-sale','w','p','w-x','xw','disposal','2026-02-01T10:00:00Z','BTC',-50010000000,'2026-11-12T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE profiles SET last_processed_at='2026-11-12T00:00:00Z', last_processed_tx_count=3,
             journal_input_version=1, last_processed_input_version=1 WHERE id='p'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE profiles SET journal_semantics_version=?1,
             required_journal_semantics_version=?1 WHERE id='p'",
            [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
        )
        .unwrap();
        assert_eq!(readiness(conn).1, s("current"));
    }
    {
        let book = open(root.path());
        assert_eq!(
            readiness(book.connection()),
            (Py::Bool(false), s("not_processed"))
        );
        run_journals(book.connection());
        assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
        assert_eq!(decisions(book.connection()), vec![e("xw", "fa", 0)]);
    }
    assert_eq!(
        readiness(open(root.path()).connection()),
        (Py::Bool(true), s("current"))
    );
}
