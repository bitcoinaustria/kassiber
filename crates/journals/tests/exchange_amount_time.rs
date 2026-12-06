//! Exchange withdrawals and deposits without a usable txid, linked by exact
//! amount and time through SQLite and journal processing
//! (docs/reference/custody-resolution.md#exchange-movements-without-a-txid):
//! one candidate books a transfer, several hold the platform row until the
//! owner picks one, none leaves the presumed disposal as before.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_envelope::s;
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const TXID_A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const TXID_B: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const TXID_FUND: &str = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";
const TXID_SEND: &str = "d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4";
const WITHDRAWN: &str = "2026-02-01T10:00:00Z";
const SAT: i64 = 1_000;

fn script(address: &str) -> String {
    kassiber_wallets::config::bitcoin_address_script(address).unwrap()
}

/// A Bitstamp wallet that bought 1.001 BTC, and the owner's address wallets
/// A and B.
fn book() -> Connection {
    let conn = open_book();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    insert_wallet(&conn, "w-x", "Bitstamp", "bitstamp", chain.clone());
    for (id, label, address) in [
        ("w-a", "Wallet A", ADDRESS_A),
        ("w-b", "Wallet B", ADDRESS_B),
    ] {
        let mut config = chain.clone();
        config["addresses"] = json!([address]);
        insert_wallet(&conn, id, label, "address", config);
    }
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "bitstamp:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC + BTC / 1000,
        0,
        "buy",
        r#"{"type": "2"}"#,
    );
    conn
}

/// A Bitstamp withdrawal row (no txid), its 0.0001 BTC fee apart.
fn withdrawal(conn: &Connection, id: &str, at: &str, amount_msat: i64) {
    insert_tx(
        conn,
        id,
        "w-x",
        &format!("bitstamp:{id}"),
        false,
        at,
        "outbound",
        amount_msat,
        BTC / 10_000,
        "withdrawal",
        &json!({"type": "1", "id": id}).to_string(),
    );
}

/// A receipt in `wallet` (`address`) of `amount_msat` from a foreign input,
/// observed by the wallet's own backend.
fn receipt(
    conn: &Connection,
    id: &str,
    wallet: &str,
    address: &str,
    txid: &str,
    at: &str,
    amount_msat: i64,
) {
    let raw = json!({
        "txid": txid,
        "status": {"confirmed": true, "block_height": 840000},
        // Each receipt spends its own foreign coin.
        "vin": [{"txid": txid.chars().rev().collect::<String>(), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script(address), "value": amount_msat / SAT},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
        ]
    })
    .to_string();
    insert_tx(
        conn,
        id,
        wallet,
        txid,
        true,
        at,
        "inbound",
        amount_msat,
        0,
        "deposit",
        &raw,
    );
    stamp(conn, id, wallet, txid, amount_msat, &raw);
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
}

/// Disposal, transfer and acquisition entries, platform buy aside.
fn entries(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'acquisition')
           AND transaction_id != 'buy'
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    )
}

fn decisions(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT source_transaction_id, target_transaction_id, 0 FROM journal_custody_decisions
         WHERE state = 'internal_verified' AND reason = 'exchange_amount_time_unique' ORDER BY 1, 2",
    )
}

fn e(kind: &str, id: &str, quantity: i64) -> (String, String, i64) {
    (kind.to_owned(), id.to_owned(), quantity)
}

fn ambiguous_detail(conn: &Connection, id: &str) -> serde_json::Value {
    let detail: String = conn
        .query_row(
            "SELECT detail_json FROM journal_quarantines WHERE transaction_id = ? AND reason = 'exchange_transfer_ambiguous'",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&detail).unwrap()
}

fn dependent_detail(conn: &Connection, id: &str) -> serde_json::Value {
    let detail: String = conn
        .query_row(
            "SELECT detail_json FROM journal_quarantines WHERE transaction_id = ? AND reason = 'transfer_pair_dependency_blocked'",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&detail).unwrap()
}

/// Wallet `wallet` (`address`) receives 0.5 BTC (`fund_txid`) in November
/// and sends `sent` of it (`txid`, fee 10,000 sat) at `at`, change back.
#[allow(clippy::too_many_arguments)]
fn funded_send(
    conn: &Connection,
    fund: &str,
    fund_txid: &str,
    id: &str,
    wallet: &str,
    address: &str,
    txid: &str,
    at: &str,
    sent: i64,
) {
    receipt(
        conn,
        fund,
        wallet,
        address,
        fund_txid,
        "2026-11-05T10:00:00Z",
        BTC / 2,
    );
    let own = script(address);
    let fee = 10_000 * SAT;
    let raw = json!({
        "txid": txid,
        "status": {"confirmed": true, "block_height": 840100},
        "vin": [{"txid": fund_txid, "vout": 0,
                 "prevout": {"scriptpubkey": own, "value": 50_000_000}}],
        "vout": [
            {"scriptpubkey": FOREIGN_SCRIPT, "value": sent / SAT},
            {"scriptpubkey": own, "value": 50_000_000 - sent / SAT - fee / SAT},
        ]
    })
    .to_string();
    insert_tx(
        conn,
        id,
        wallet,
        txid,
        true,
        at,
        "outbound",
        sent,
        fee,
        "withdrawal",
        &raw,
    );
    stamp_observed(conn, id, wallet, txid, "outbound", sent, fee, &raw);
}

/// One withdrawal, one receipt of exactly its amount 30 minutes later.
#[test]
fn unique_amount_time_withdrawal_books_a_transfer() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 2,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("w1", "in-a", 0)]);
    assert_eq!(
        entries(&conn),
        vec![
            e("transfer_fee", "w1", BTC / 10_000),
            e("transfer_in", "in-a", BTC / 2),
            e("transfer_out", "w1", BTC / 2 + BTC / 10_000),
        ]
    );
}

/// The owner's wallet A sends 0.3 BTC, and the platform credits exactly
/// that an hour later.
#[test]
fn unique_amount_time_deposit_books_a_transfer() {
    let conn = book();
    receipt(
        &conn,
        "fund",
        "w-a",
        ADDRESS_A,
        TXID_FUND,
        "2026-01-05T10:00:00Z",
        BTC / 2,
    );
    let script_a = script(ADDRESS_A);
    let raw = json!({
        "txid": TXID_SEND,
        "status": {"confirmed": true, "block_height": 840100},
        "vin": [{"txid": TXID_FUND, "vout": 0,
                 "prevout": {"scriptpubkey": script_a, "value": 50_000_000}}],
        "vout": [
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 30_000_000},
            {"scriptpubkey": script_a, "value": 19_990_000},
        ]
    })
    .to_string();
    let (sent, fee) = (3 * BTC / 10, 10_000 * SAT);
    insert_tx(
        &conn,
        "send",
        "w-a",
        TXID_SEND,
        true,
        WITHDRAWN,
        "outbound",
        sent,
        fee,
        "withdrawal",
        &raw,
    );
    stamp_observed(&conn, "send", "w-a", TXID_SEND, "outbound", sent, fee, &raw);
    insert_tx(
        &conn,
        "dep",
        "w-x",
        "bitstamp:dep",
        false,
        "2026-02-01T11:00:00Z",
        "inbound",
        sent,
        0,
        "deposit",
        r#"{"type": "0"}"#,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("send", "dep", 0)]);
    let moved: Vec<_> = entries(&conn)
        .into_iter()
        .filter(|entry| entry.1 != "fund")
        .collect();
    assert_eq!(
        moved,
        vec![
            e("transfer_fee", "send", fee),
            e("transfer_in", "dep", sent),
            e("transfer_out", "send", sent + fee),
        ]
    );
}

/// Two receipts of the withdrawal's amount, in A and B: the withdrawal is
/// held (report-blocking) naming both, and nothing is disposed of.
#[test]
fn two_matching_receipts_hold_the_withdrawal() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 4);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 4,
    );
    receipt(
        &conn,
        "in-b",
        "w-b",
        ADDRESS_B,
        TXID_B,
        "2026-02-02T10:00:00Z",
        BTC / 4,
    );
    run_journals(&conn);
    // Each candidate is held too, naming the withdrawal it waits on.
    assert_eq!(
        held(&conn),
        vec![
            e("in-a", "transfer_pair_dependency_blocked", 0),
            e("in-b", "transfer_pair_dependency_blocked", 0),
            e("w1", "exchange_transfer_ambiguous", 0)
        ]
    );
    let detail = ambiguous_detail(&conn, "w1");
    assert_eq!(detail["candidate_transaction_ids"], json!(["in-a", "in-b"]));
    assert_eq!(detail["direction"], "withdrawal");
    for id in ["in-a", "in-b"] {
        let detail = dependent_detail(&conn, id);
        assert_eq!(detail["blocked_by_transaction_ids"], json!(["w1"]), "{id}");
        assert_eq!(detail["blocked_by_reason"], "exchange_transfer_ambiguous");
    }
    assert!(decisions(&conn).is_empty());
    assert!(
        entries(&conn).iter().all(|entry| entry.0 != "disposal"),
        "{:?}",
        entries(&conn)
    );
    assert_eq!(readiness(&conn).0, Py::Bool(false));

    // The owner picks A; the hold resolves, B stays a receipt.
    let scope = kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    kassiber_transfers::execute(
        &conn,
        &scope,
        "transfers.pair",
        &kassiber_envelope::dict([("tx_out", s("w1")), ("tx_in", s("in-a"))]),
    )
    .unwrap();
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
}

/// Two withdrawals of one amount within the window and one receipt: both
/// withdrawals are held.
#[test]
fn two_matching_withdrawals_hold_both() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 4);
    withdrawal(&conn, "w2", "2026-02-01T12:00:00Z", BTC / 4);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T13:00:00Z",
        BTC / 4,
    );
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![
            e("in-a", "transfer_pair_dependency_blocked", 0),
            e("w1", "exchange_transfer_ambiguous", 0),
            e("w2", "exchange_transfer_ambiguous", 0)
        ]
    );
    assert_eq!(
        ambiguous_detail(&conn, "w2")["candidate_transaction_ids"],
        json!(["in-a"])
    );
    assert_eq!(
        dependent_detail(&conn, "in-a")["blocked_by_transaction_ids"],
        json!(["w1", "w2"])
    );
    assert!(decisions(&conn).is_empty());
}

/// Two December sends (A and B) of the amount a platform credits on 1
/// January: the deposit is held, and so is each send, naming it. Neither
/// send books a disposal, and both holds fall before the year end, so a
/// December cutoff stays blocked until the owner picks.
#[test]
fn two_matching_sends_hold_the_deposit_and_both_sends_across_the_year_end() {
    let conn = book();
    let sent = 3 * BTC / 10;
    funded_send(
        &conn,
        "fund-a",
        TXID_FUND,
        "send-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-12-31T10:00:00Z",
        sent,
    );
    funded_send(
        &conn,
        "fund-b",
        TXID_SEND,
        "send-b",
        "w-b",
        ADDRESS_B,
        TXID_B,
        "2026-12-31T20:00:00Z",
        sent,
    );
    insert_tx(
        &conn,
        "dep",
        "w-x",
        "bitstamp:dep",
        false,
        "2027-01-01T09:00:00Z",
        "inbound",
        sent,
        0,
        "deposit",
        r#"{"type": "0"}"#,
    );
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![
            e("dep", "exchange_transfer_ambiguous", 0),
            e("send-a", "transfer_pair_dependency_blocked", 0),
            e("send-b", "transfer_pair_dependency_blocked", 0),
        ]
    );
    assert_eq!(
        ambiguous_detail(&conn, "dep")["candidate_transaction_ids"],
        json!(["send-a", "send-b"])
    );
    for id in ["send-a", "send-b"] {
        assert_eq!(
            dependent_detail(&conn, id)["blocked_by_transaction_ids"],
            json!(["dep"])
        );
    }
    assert!(decisions(&conn).is_empty());
    assert!(
        entries(&conn)
            .iter()
            .all(|entry| entry.1 != "send-a" && entry.1 != "send-b"),
        "{:?}",
        entries(&conn)
    );
    let december: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM journal_quarantines q JOIN transactions t ON t.id = q.transaction_id
             WHERE t.occurred_at < '2027-01-01'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(december, 2);
    assert_eq!(readiness(&conn).0, Py::Bool(false));
}

/// A receipt one satoshi short, or outside the window (2 hours before to 72
/// hours after), is no candidate: the withdrawal stays a presumed disposal.
#[test]
fn inexact_amount_or_time_stays_a_disposal() {
    for (amount, at) in [
        (BTC / 2 - SAT, "2026-02-01T10:30:00Z"),
        (BTC / 2, "2026-02-04T10:00:01Z"),
        (BTC / 2, "2026-02-01T07:59:59Z"),
    ] {
        let conn = book();
        withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
        receipt(&conn, "in-a", "w-a", ADDRESS_A, TXID_A, at, amount);
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{at}: {:?}", held(&conn));
        assert!(decisions(&conn).is_empty(), "{at}");
        assert!(
            entries(&conn).contains(&e("disposal", "w1", BTC / 2 + BTC / 10_000)),
            "{at}: {:?}",
            entries(&conn)
        );
    }
    // The window's edges still match.
    for at in ["2026-02-04T10:00:00Z", "2026-02-01T08:00:00Z"] {
        let conn = book();
        withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
        receipt(&conn, "in-a", "w-a", ADDRESS_A, TXID_A, at, BTC / 2);
        run_journals(&conn);
        assert_eq!(decisions(&conn), vec![e("w1", "in-a", 0)], "{at}");
    }
}

/// A platform sale of 0.5 BTC and a receipt of exactly 0.5 BTC in wallet A
/// the same hour stay a sale and an acquisition: only movement rows link.
#[test]
fn a_platform_sale_never_links() {
    let conn = book();
    insert_tx(
        &conn,
        "sell",
        "w-x",
        "bitstamp:sell",
        false,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        0,
        "sell",
        r#"{"type": "2"}"#,
    );
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 2,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(decisions(&conn).is_empty());
}

/// A Strike withdrawal naming the receipt's txid already links it; the
/// Bitstamp withdrawal of the same amount does not take it again, and with a
/// second matching receipt in B that one is its only candidate.
#[test]
fn a_receipt_an_exact_txid_move_links_is_not_reused() {
    let conn = strike_pays_wallet_a();
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(decisions(&conn).is_empty());
    let exact: Vec<_> = rows(
        &conn,
        "SELECT source_transaction_id, target_transaction_id, 0 FROM journal_custody_decisions
         WHERE reason = 'exchange_txid_exact'",
    );
    assert_eq!(exact, vec![e("strike-out", "in-a", 0)]);
    assert!(entries(&conn).contains(&e("disposal", "w1", BTC / 2 + BTC / 10_000)));

    let conn = strike_pays_wallet_a();
    receipt(
        &conn,
        "in-b",
        "w-b",
        ADDRESS_B,
        TXID_B,
        "2026-02-01T11:00:00Z",
        BTC / 2,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("w1", "in-b", 0)]);
}

/// A Strike withdrawal paying wallet A 0.5 BTC by txid, and a Bitstamp
/// withdrawal (no txid) of 0.5 BTC at the same time.
fn strike_pays_wallet_a() -> Connection {
    let conn = book();
    insert_wallet(
        &conn,
        "w-strike",
        "Strike",
        "strike",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "strike-buy",
        "w-strike",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        r#"{"Transaction Type": "Buy"}"#,
    );
    insert_tx(
        &conn,
        "strike-out",
        "w-strike",
        TXID_A,
        true,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        0,
        "withdrawal",
        &json!({"Transaction Hash": TXID_A, "Transaction Type": "Send"}).to_string(),
    );
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 2,
    );
    conn
}

/// Undoing the automatic move (a pair dismissal) books the withdrawal as a
/// presumed disposal again, and the move is not re-created.
#[test]
fn a_dismissal_undoes_the_move_for_good() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 2,
    );
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("w1", "in-a", 0)]);
    conn.execute(
        "INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,reason,created_at,expires_at)
         VALUES('d1','w','p','w1','in-a',?,'2026-11-30T12:00:00Z','2036-11-28T12:00:00Z')",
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
    assert!(entries(&conn).contains(&e("disposal", "w1", BTC / 2 + BTC / 10_000)));
}

/// The owner's example without any txid: 1 BTC bought, 0.5 BTC paid out to
/// A and 0.25 BTC to B, then 0.25 BTC a month later to someone else. Two
/// transfers and one 0.25 BTC disposal.
#[test]
fn owner_example_without_txids_books_two_transfers_and_one_disposal() {
    let conn = book();
    withdrawal(&conn, "w-half", WITHDRAWN, BTC / 2);
    withdrawal(&conn, "w-quarter", "2026-02-01T12:00:00Z", BTC / 4);
    withdrawal(&conn, "w-pay", "2026-03-01T10:00:00Z", BTC / 4 - BTC / 1000);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:40:00Z",
        BTC / 2,
    );
    receipt(
        &conn,
        "in-b",
        "w-b",
        ADDRESS_B,
        TXID_B,
        "2026-02-01T12:20:00Z",
        BTC / 4,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(
        decisions(&conn),
        vec![e("w-half", "in-a", 0), e("w-quarter", "in-b", 0)]
    );
    let disposals: Vec<_> = entries(&conn)
        .into_iter()
        .filter(|entry| entry.0 == "disposal")
        .collect();
    assert_eq!(
        disposals,
        vec![e("disposal", "w-pay", BTC / 4 - BTC / 1000 + BTC / 10_000)]
    );
}

/// A book an earlier build processed holds a Bitstamp withdrawal to the
/// owner's wallet booked as a disposal. Opening it with this build
/// invalidates it once (`exchange-amount-time-v1`, and
/// `exchange-link-hardening-v1` even when a build that already wrote the
/// first audit processed it); the rebuild books the transfer, and a book
/// this build processed stays current when reopened.
#[test]
fn upgrade_invalidates_a_processed_book_with_platform_rows_until_rebuilt() {
    let seed = |conn: &Connection| {
        seed_scope(conn);
        let chain = json!({"chain": "bitcoin", "network": "main"});
        insert_wallet(conn, "w-x", "Bitstamp", "bitstamp", chain.clone());
        let mut config = chain;
        config["addresses"] = json!([ADDRESS_A]);
        insert_wallet(conn, "w-a", "Wallet A", "address", config);
        insert_tx(
            conn,
            "buy",
            "w-x",
            "bitstamp:buy",
            false,
            "2026-01-02T10:00:00Z",
            "inbound",
            BTC,
            0,
            "buy",
            r#"{"type": "2"}"#,
        );
        withdrawal(conn, "w1", WITHDRAWN, BTC / 2);
        receipt(
            conn,
            "in-a",
            "w-a",
            ADDRESS_A,
            TXID_A,
            "2026-02-01T10:30:00Z",
            BTC / 2,
        );
    };
    let open = |path: &std::path::Path| {
        kassiber_store::Book::open_migrating(path, kassiber_store::OpenOptions::default(), true)
            .unwrap()
    };
    for audited in [false, true] {
        let root = Scratch::new(&format!("amount-time-upgrade-{audited}"));
        {
            let book = kassiber_store::Book::create(root.path(), None).unwrap();
            let conn = book.connection();
            seed(conn);
            conn.execute(
            "INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at)
             VALUES('old-sale','w','p','w-x','w1','disposal','2026-02-01T10:00:00Z','BTC',-50010000000,'2026-11-12T00:00:00Z')",
            [],
        )
        .unwrap();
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
            if audited {
                conn.execute(
                "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at)
                 VALUES('exchange-amount-time-v1','exchange-amount-time-v1',1,
                 '{\"affected_profile_count\": 0, \"explanation\": \"Recorded after rebuilding journals with amount-and-time exchange links.\", \"migration\": \"exchange-amount-time-v1\", \"schema_version\": 1}',
                 '2026-12-01T00:00:00Z')",
                [],
            )
            .unwrap();
            }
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
            assert_eq!(decisions(book.connection()), vec![e("w1", "in-a", 0)]);
        }
        assert_eq!(
            readiness(open(root.path()).connection()),
            (Py::Bool(true), s("current"))
        );
    }

    let fresh = Scratch::new("amount-time-fresh");
    {
        let book = kassiber_store::Book::create(fresh.path(), None).unwrap();
        seed(book.connection());
        run_journals(book.connection());
    }
    assert_eq!(
        readiness(open(fresh.path()).connection()),
        (Py::Bool(true), s("current"))
    );
}

/// A book an earlier build processed holds a Coinbase send keeping its
/// network object, which that build held for its unscoped network. Opening
/// it with this build invalidates it once (`coinbase-network-scope-v1`;
/// `exchange-amount-time-v1` already ran); the rebuild links the send, and a
/// book this build processed stays current when reopened.
#[test]
fn upgrade_invalidates_a_processed_coinbase_book_until_rebuilt() {
    let linked = r#"{"type": "send", "status": "completed", "network": {"status": "confirmed", "name": "bitcoin"}}"#;
    let seed = |conn: &Connection, raw: &str| {
        seed_scope(conn);
        let chain = json!({"chain": "bitcoin", "network": "main"});
        insert_wallet(conn, "w-p", "Coinbase", "coinbase", chain.clone());
        let mut config = chain;
        config["addresses"] = json!([ADDRESS_A]);
        insert_wallet(conn, "w-a", "Wallet A", "address", config);
        for (id, external_id, at, direction, kind, raw) in [
            (
                "p-buy",
                "coinbase:buy",
                "2026-01-02T10:00:00Z",
                "inbound",
                "buy",
                "{}",
            ),
            (
                "p-out",
                "coinbase:2",
                WITHDRAWN,
                "outbound",
                "withdrawal",
                raw,
            ),
        ] {
            let amount = if kind == "buy" { BTC } else { BTC / 2 };
            insert_tx(
                conn,
                id,
                "w-p",
                external_id,
                false,
                at,
                direction,
                amount,
                0,
                kind,
                raw,
            );
        }
        receipt(
            conn,
            "in-a",
            "w-a",
            ADDRESS_A,
            TXID_A,
            "2026-02-01T10:30:00Z",
            BTC / 2,
        );
    };
    // A book an earlier build processed with the send stored as `raw`.
    let processed = |name: &str, raw: &str| {
        let root = Scratch::new(name);
        let book = kassiber_store::Book::create(root.path(), None).unwrap();
        let conn = book.connection();
        seed(conn, raw);
        conn.execute(
            "INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at)
             VALUES('old-buy','w','p','w-p','p-buy','acquisition','2026-01-02T10:00:00Z','BTC',100000000000,'2026-11-12T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at)
             VALUES('exchange-amount-time-v1','exchange-amount-time-v1',1,'{}','2026-11-12T00:00:00Z')",
            [],
        )
        .unwrap();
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
        drop(book);
        root
    };
    let root = processed("coinbase-network-upgrade", linked);
    let open = |path: &std::path::Path| {
        kassiber_store::Book::open_migrating(path, kassiber_store::OpenOptions::default(), true)
            .unwrap()
    };
    {
        let book = open(root.path());
        assert_eq!(
            readiness(book.connection()),
            (Py::Bool(false), s("not_processed"))
        );
        run_journals(book.connection());
        assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
        assert_eq!(decisions(book.connection()), vec![e("p-out", "in-a", 0)]);
    }
    assert_eq!(
        readiness(open(root.path()).connection()),
        (Py::Bool(true), s("current"))
    );

    let fresh = Scratch::new("coinbase-network-fresh");
    {
        let book = kassiber_store::Book::create(fresh.path(), None).unwrap();
        seed(book.connection(), linked);
        run_journals(book.connection());
    }
    assert_eq!(
        readiness(open(fresh.path()).connection()),
        (Py::Bool(true), s("current"))
    );

    // A send an earlier build stored though Coinbase canceled it (with or
    // without the network object): the rebuild holds it for repair, so the
    // book does not look report-ready.
    for raw in [
        r#"{"type": "send", "status": "canceled", "network": {"status": "confirmed", "name": "bitcoin"}}"#,
        r#"{"type": "send", "status": "canceled"}"#,
    ] {
        let root = processed("coinbase-canceled-upgrade", raw);
        let book = open(root.path());
        assert_eq!(
            readiness(book.connection()),
            (Py::Bool(false), s("not_processed")),
            "{raw}"
        );
        run_journals(book.connection());
        assert!(decisions(book.connection()).is_empty(), "{raw}");
        assert!(
            held(book.connection())
                .iter()
                .any(|row| row.0 == "p-out" && row.1 == "coinbase_movement_repair_required"),
            "{raw}: {:?}",
            held(book.connection())
        );
    }
}

/// A platform wallet of `kind` that bought 1 BTC, a 0.5 BTC withdrawal row
/// (`external_id`, typed as a txid or not, `raw`) and the receipt of exactly
/// 0.5 BTC in wallet A 30 minutes later.
fn platform_withdrawal(kind: &str, external_id: &str, typed: bool, raw: &str) -> Connection {
    let conn = book();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    insert_wallet(&conn, "w-p", kind, kind, chain);
    insert_tx(
        &conn,
        "p-buy",
        "w-p",
        &format!("{kind}:buy"),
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
        "p-out",
        "w-p",
        external_id,
        typed,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        0,
        "withdrawal",
        raw,
    );
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 2,
    );
    conn
}

/// The off-chain movement stays a presumed disposal and the receipt an
/// acquisition: nothing links and nothing is held.
fn assert_unlinked(conn: &Connection, case: &str) {
    run_journals(conn);
    assert!(decisions(conn).is_empty(), "{case}");
    assert!(held(conn).is_empty(), "{case}: {:?}", held(conn));
    assert!(
        entries(conn).contains(&e("disposal", "p-out", BTC / 2)),
        "{case}: {:?}",
        entries(conn)
    );
}

/// Movements the platform's own data marks as off chain (Lightning, or
/// inside the platform) never match an equal on-chain receipt; the same row
/// without the marker does. A Binance row on the `BTC` rail books on
/// mainnet, so an internal transfer naming it is a presumed disposal, not a
/// hold.
#[test]
fn off_chain_platform_movements_never_match() {
    let cases: [(&str, &str, &str); 18] = [
        (
            "strike",
            "strike:ref-1",
            r#"{"Transaction Type": "Send", "_strike_lightning": true}"#,
        ),
        (
            "river",
            "river:1",
            r#"{"Tag": "Withdrawal", "Method": "Lightning"}"#,
        ),
        // River's importer accepts its columns in any case.
        (
            "river",
            "river:5",
            r#"{"tag": "withdrawal", "method": "lightning"}"#,
        ),
        (
            "river",
            "river:7",
            r#"{"Tag": "Withdrawal", " METHOD ": "Lightning"}"#,
        ),
        (
            "river",
            "river:6",
            r#"{"Tag": "Withdrawal", "destination": "lnbc2500u1pvjluezfakeinvoice"}"#,
        ),
        ("bitstamp", "bitstamp:14", r#"{"type": "14"}"#),
        ("bitstamp", "bitstamp:35", r#"{"type": 35}"#),
        (
            "binance",
            "binance:2",
            r#"{"transferType": "1", "network": "main"}"#,
        ),
        ("binance", "binance:3", r#"{"transferType": 1}"#),
        (
            "binance",
            "binance:5",
            r#"{"transferType": 1, "network": "BTC"}"#,
        ),
        // A Binance Lightning row, as the API sync and a statement remark
        // mark it.
        (
            "binance",
            "binance:6",
            r#"{"transferType": 0, "network": "LIGHTNING", "normalized_network": "lightning"}"#,
        ),
        (
            "binance",
            "binance:7",
            r#"{"Operation": "Withdraw", "Remark": "Internal transfer", "normalized_network": "internal"}"#,
        ),
        (
            "coinbase",
            "coinbase:1",
            r#"{"type": "send", "status": "completed", "to": {"email": "friend@example.org"}}"#,
        ),
        (
            "coinbase",
            "coinbase:2",
            r#"{"type": "pro_withdrawal", "status": "completed"}"#,
        ),
        // Coinbase's own off-chain example: the network object names bitcoin
        // (mainnet scope), its status says the move stayed inside Coinbase.
        (
            "coinbase",
            "coinbase:3",
            r#"{"type": "send", "status": "completed", "network": {"status": "off_blockchain", "name": "bitcoin"}, "to": {"id": "u", "resource": "user"}}"#,
        ),
        (
            "coinbase",
            "coinbase:4",
            r#"{"type": "send", "status": "completed", "to": {"resource": "account"}}"#,
        ),
        (
            "coinbase",
            "coinbase:5",
            r#"{"type": "send", "status": "completed", "normalized_network": "internal"}"#,
        ),
        (
            "bullbitcoin",
            "bull:1",
            r#"{"normalized_network": "liquid"}"#,
        ),
    ];
    for (kind, external_id, raw) in cases {
        let conn = platform_withdrawal(kind, external_id, false, raw);
        assert_unlinked(&conn, raw);
    }
    // A Lightning payment hash marks any platform's row.
    let conn = platform_withdrawal("kraken", "kraken:1", false, "{}");
    conn.execute(
        "UPDATE transactions SET payment_hash = ? WHERE id = 'p-out'",
        ["ab".repeat(32)],
    )
    .unwrap();
    assert_unlinked(&conn, "payment hash");
    // So do the importers' shared rail marker and an invoice or LNURL in a
    // destination field.
    for (kind, raw) in [
        ("21bitcoin", r#"{"normalized_network": "lightning"}"#),
        ("bitvavo", r#"{"normalized_network": "internal"}"#),
        (
            "strike",
            r#"{"Destination": "lnbc2500u1pvjluezfakeinvoice"}"#,
        ),
        ("kraken", r#"{"_kassiber_address": "LNURL1DP68GURN8GHJ7"}"#),
        (
            "coinbase",
            r#"{"type": "send", "status": "completed", "to": {"address": "lightning:lnbc1fake"}}"#,
        ),
    ] {
        let conn = platform_withdrawal(kind, &format!("{kind}:3"), false, raw);
        assert_unlinked(&conn, raw);
    }
    // Without a marker, each platform's row links.
    for (kind, raw) in [
        (
            "strike",
            r#"{"Transaction Type": "Send", "_strike_lightning": false}"#,
        ),
        ("river", r#"{"Tag": "Withdrawal", "Method": "Bitcoin"}"#),
        ("bitstamp", r#"{"type": "1"}"#),
        ("binance", r#"{"transferType": 0}"#),
        // Binance's API names the rail on every row; without a txid the row
        // still links by amount and time.
        (
            "binance",
            r#"{"coin": "BTC", "network": "BTC", "transferType": 0, "id": "w-1"}"#,
        ),
        // Binance's former native-segwit rail is on chain too.
        (
            "binance",
            r#"{"coin": "BTC", "network": "SEGWITBTC", "transferType": 0, "id": "w-1"}"#,
        ),
        ("coinbase", r#"{"type": "send", "status": "completed"}"#),
        // Coinbase's network object names the bitcoin network: mainnet,
        // where earlier builds held the row for its unscoped network.
        (
            "coinbase",
            r#"{"type": "send", "status": "completed", "network": {"status": "confirmed", "name": "bitcoin"}, "to": {"resource": "bitcoin_address"}}"#,
        ),
        ("kraken", "{}"),
        // A note naming Lightning on an on-chain send decides nothing.
        (
            "strike",
            r#"{"Transaction Type": "Send", "_strike_lightning": false, "Note": "fund Lightning node", "Destination": "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"}"#,
        ),
        (
            "river",
            r#"{"Tag": "Withdrawal", "Method": "Bitcoin", "Destination": "Lightning node wallet"}"#,
        ),
        ("21bitcoin", r#"{"notes": "Lightning channel top-up"}"#),
    ] {
        let conn = platform_withdrawal(kind, &format!("{kind}:2"), false, raw);
        run_journals(&conn);
        assert_eq!(decisions(&conn), vec![e("p-out", "in-a", 0)], "{raw}");
    }
    // Nor does a description.
    let conn = platform_withdrawal("21bitcoin", "21bitcoin:1", false, "{}");
    conn.execute(
        "UPDATE transactions SET description = 'Lightning withdrawal' WHERE id = 'p-out'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("p-out", "in-a", 0)], "description");
}

/// Coinos payments over Lightning, Liquid, between Coinos users and in
/// ecash carry their rail marker, as `exchange_api/coinos.rs` stores them,
/// and never match an equal on-chain receipt; the same withdrawal on chain
/// (stored without its txid here) links by amount and time.
#[test]
fn coinos_off_chain_payments_never_match() {
    let id = "coinos:00000000-0000-4000-8000-000000000002";
    for (kind, rail) in [
        ("lightning", "lightning"),
        ("bolt12", "lightning"),
        ("liquid", "liquid"),
        ("internal", "internal"),
        ("fund", "internal"),
        ("ecash", "ecash"),
        ("reconcile", "internal"),
    ] {
        let raw = json!({"id": "00000000-0000-4000-8000-000000000002", "type": kind,
            "amount": -50_000_000, "confirmed": true, "normalized_network": rail});
        let conn = platform_withdrawal("coinos", id, false, &raw.to_string());
        assert_unlinked(&conn, kind);
    }
    let raw = json!({"id": "00000000-0000-4000-8000-000000000002", "type": "bitcoin",
        "amount": -50_000_000, "confirmed": true});
    let conn = platform_withdrawal("coinos", id, false, &raw.to_string());
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("p-out", "in-a", 0)]);
}

/// A Kraken withdrawal its funding status lists as `Bitcoin Lightning`,
/// stored as the API sync stores it (kassiber-wallets'
/// `kraken_funding_status_gives_on_chain_btc_movements_their_txid_by_refid`
/// pins this raw row): the rail marker keeps it from linking to an equal
/// on-chain receipt. The same row stored before the sync read the status
/// (no marker) still links by amount and time.
#[test]
fn a_kraken_lightning_withdrawal_never_links() {
    let stored = json!({"ledger_id": "LWL", "type": "withdrawal", "asset": "XXBT",
        "amount": "-0.5", "fee": "0", "time": 1_700_000_200,
        "aclass": "currency", "refid": "FWL"});
    let mut lightning = stored.clone();
    lightning["normalized_network"] = json!("lightning");
    let conn = platform_withdrawal("kraken", "kraken:LWL", false, &lightning.to_string());
    assert_unlinked(&conn, "kraken lightning");
    let conn = platform_withdrawal("kraken", "kraken:LWL", false, &stored.to_string());
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("p-out", "in-a", 0)]);
}

/// A platform row naming a txid it cannot be scoped by (malformed, typed or
/// raw, or a Binance internal transfer's id) is no row without a txid: it
/// stays as before. `exchange-amount-time-v1` selects none of these either.
#[test]
fn a_platform_row_naming_an_unusable_txid_never_matches() {
    let nonhex = "z".repeat(64);
    for (external_id, typed, raw) in [
        ("not-a-txid", true, "{}".to_owned()),
        ("binance:3", false, json!({"txId": nonhex}).to_string()),
        (
            "binance:4",
            false,
            json!({"txid": "Off-chain transfer 42"}).to_string(),
        ),
    ] {
        let conn = platform_withdrawal("binance", external_id, typed, &raw);
        assert_unlinked(&conn, &raw);
    }
}

/// A Coinbase row whose network object names no bitcoin network (another
/// name, none, or two that disagree) stays unscoped and is held, never
/// matched by amount and time.
#[test]
fn a_coinbase_row_naming_no_bitcoin_network_is_held() {
    for raw in [
        r#"{"type": "send", "status": "completed", "network": {"status": "confirmed", "name": "lightning"}}"#,
        r#"{"type": "send", "status": "completed", "network": {"status": "confirmed"}}"#,
        r#"{"type": "send", "status": "completed", "network": {"name": "bitcoin", "network_name": "ethereum"}}"#,
        r#"{"type": "send", "status": "completed", "network": {}}"#,
    ] {
        let conn = platform_withdrawal("coinbase", "coinbase:2", false, raw);
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{raw}");
        assert!(
            held(&conn).iter().any(|(id, _, _)| id == "p-out"),
            "{raw}: {:?}",
            held(&conn)
        );
    }
}

/// A Coinbase send naming its chain hash, keyed by Coinbase's id (this
/// build) or by the hash (earlier builds), has the hash as its chain
/// identity: it is never matched by amount and time, and is not held for
/// its network either.
#[test]
fn a_coinbase_send_naming_its_hash_is_not_matched_by_amount() {
    let raw = json!({"type": "send", "status": "completed",
        "network": {"status": "confirmed", "name": "bitcoin", "hash": TXID_A}})
    .to_string();
    for external_id in ["coinbase:s-1", TXID_A] {
        let conn = platform_withdrawal("coinbase", external_id, false, &raw);
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{external_id}");
        assert!(
            !held(&conn)
                .iter()
                .any(|(_, reason, _)| reason.contains("scope")),
            "{external_id}: {:?}",
            held(&conn)
        );
    }
}

/// A move inside Coinbase never links to a chain transaction, not by the
/// txid-shaped `txid` its raw row may carry either.
#[test]
fn a_coinbase_move_inside_coinbase_never_takes_a_chain_identity() {
    let raw = json!({"type": "send", "status": "completed", "txid": TXID_A,
        "network": {"status": "off_blockchain", "name": "bitcoin"},
        "to": {"id": "u", "resource": "user"}})
    .to_string();
    let conn = platform_withdrawal("coinbase", "coinbase:s-1", false, &raw);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(
        entries(&conn).contains(&e("disposal", "p-out", BTC / 2)),
        "{:?}",
        entries(&conn)
    );
}

/// A Coinbase movement an earlier build stored before Coinbase completed
/// it, without any status, or as a send whose amount still includes its
/// stated network fee is held for repair: it never links, never books,
/// and keeps reports from looking ready until a re-sync or an exclusion.
#[test]
fn a_known_wrong_coinbase_movement_is_held_for_repair() {
    for (raw, problem) in [
        (
            r#"{"type": "send", "status": "canceled", "network": {"status": "confirmed", "name": "bitcoin"}}"#,
            "status_not_completed",
        ),
        (r#"{"type": "send"}"#, "status_not_completed"),
        (
            r#"{"type": "send", "status": "completed", "network": {"status": "confirmed", "name": "bitcoin", "transaction_fee": {"amount": "0.0001", "currency": "BTC"}}}"#,
            "network_fee_included",
        ),
    ] {
        let conn = platform_withdrawal("coinbase", "coinbase:s-1", false, raw);
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{raw}");
        let holds: Vec<String> = rows(
            &conn,
            "SELECT reason || ' ' || detail_json, '', 0 FROM journal_quarantines WHERE transaction_id='p-out'",
        )
        .into_iter()
        .map(|row| row.0)
        .collect();
        assert_eq!(holds.len(), 1, "{raw}: {holds:?}");
        assert!(
            holds[0].starts_with("coinbase_movement_repair_required") && holds[0].contains(problem),
            "{raw}: {holds:?}"
        );
        assert!(
            !entries(&conn).iter().any(|entry| entry.1 == "p-out"),
            "{raw}: {:?}",
            entries(&conn)
        );
        // Excluding it is the owner's answer: the hold goes.
        conn.execute("UPDATE transactions SET excluded=1 WHERE id='p-out'", [])
            .unwrap();
        run_journals(&conn);
        assert!(held(&conn).iter().all(|row| row.0 != "p-out"), "{raw}");
    }
}

/// The owner classified the receipt as income (or the withdrawal's
/// category): a later matching row does not turn it into a transfer.
#[test]
fn a_reviewed_row_is_never_taken_over() {
    for (id, column, value) in [
        ("in-a", "kind_override", json!("income")),
        ("w1", "at_category_override", json!("private_sale")),
        ("w1", "taxability_override", json!(0)),
    ] {
        let conn = book();
        withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
        receipt(
            &conn,
            "in-a",
            "w-a",
            ADDRESS_A,
            TXID_A,
            "2026-02-01T10:30:00Z",
            BTC / 2,
        );
        conn.execute(
            &format!("UPDATE transactions SET {column} = ? WHERE id = ?"),
            params![value.to_string().trim_matches('"'), id],
        )
        .unwrap();
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{column}");
        assert!(held(&conn).is_empty(), "{column}: {:?}", held(&conn));
        assert!(
            entries(&conn).contains(&e("disposal", "w1", BTC / 2 + BTC / 10_000)),
            "{column}: {:?}",
            entries(&conn)
        );
    }
}

/// The receipt was fee-bumped: its original stays observed unconfirmed
/// beside the confirmed replacement spending the same coin. Only the
/// replacement is a candidate, so the withdrawal links to it.
#[test]
fn a_replaced_receipt_is_no_candidate() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
    let spent = "e5".repeat(32);
    for (id, txid, status, change) in [
        ("in-old", TXID_A, json!({"confirmed": false}), 1_000_000),
        (
            "in-new",
            TXID_B,
            json!({"confirmed": true, "block_height": 840000}),
            990_000,
        ),
    ] {
        let raw = json!({
            "txid": txid,
            "status": status,
            "vin": [{"txid": spent, "vout": 0,
                     "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
            "vout": [
                {"scriptpubkey": script(ADDRESS_A), "value": BTC / 2 / SAT},
                {"scriptpubkey": FOREIGN_SCRIPT, "value": change},
            ]
        })
        .to_string();
        insert_tx(
            &conn,
            id,
            "w-a",
            txid,
            true,
            "2026-02-01T10:30:00Z",
            "inbound",
            BTC / 2,
            0,
            "deposit",
            &raw,
        );
        stamp(&conn, id, "w-a", txid, BTC / 2, &raw);
    }
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("w1", "in-new", 0)]);
}

/// A Binance withdrawal naming a txid but no rail takes no chain identity
/// from it, so it is matched like a row without a txid: an exact receipt in
/// the window links it instead of leaving it unlinked and unheld.
#[test]
fn a_binance_row_with_a_txid_but_no_rail_links_by_amount_and_time() {
    let txid = "c".repeat(64);
    for (external_id, typed, raw) in [
        (
            txid.as_str(),
            true,
            json!({"transferType": 0, "txId": txid}).to_string(),
        ),
        (
            "w-9",
            false,
            json!({"transferType": 0, "txId": txid, "network": null}).to_string(),
        ),
        (
            "w-9",
            false,
            json!({"transferType": 0, "txId": txid, "network": ""}).to_string(),
        ),
    ] {
        let conn = platform_withdrawal("binance", external_id, typed, &raw);
        run_journals(&conn);
        assert_eq!(decisions(&conn), vec![e("p-out", "in-a", 0)], "{raw}");
    }
}

/// The fee-bumped receipt's original is the only row of the withdrawal's
/// amount: the replacement paid wallet A less. The original never settled,
/// so it is no candidate even alone; the withdrawal stays a presumed
/// disposal instead of pairing with it and then being held for it.
#[test]
fn a_replaced_receipt_is_no_candidate_even_alone() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, BTC / 2);
    let spent = "e5".repeat(32);
    for (id, txid, status, owned) in [
        ("in-old", TXID_A, json!({"confirmed": false}), BTC / 2),
        (
            "in-new",
            TXID_B,
            json!({"confirmed": true, "block_height": 840000}),
            BTC / 2 - 10_000 * SAT,
        ),
    ] {
        let raw = json!({
            "txid": txid,
            "status": status,
            "vin": [{"txid": spent, "vout": 0,
                     "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
            "vout": [
                {"scriptpubkey": script(ADDRESS_A), "value": owned / SAT},
                {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
            ]
        })
        .to_string();
        insert_tx(
            &conn,
            id,
            "w-a",
            txid,
            true,
            "2026-02-01T10:30:00Z",
            "inbound",
            owned,
            0,
            "deposit",
            &raw,
        );
        stamp(&conn, id, "w-a", txid, owned, &raw);
    }
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(
        held(&conn).iter().all(|hold| hold.0 != "w1"),
        "{:?}",
        held(&conn)
    );
    assert!(
        entries(&conn).contains(&e("disposal", "w1", BTC / 2 + BTC / 10_000)),
        "{:?}",
        entries(&conn)
    );
}

/// A withdrawal row naming its destination address: the receipt paying it
/// links, one paying another address does not (the payment went to someone
/// else), and of two equal receipts only the named one is a candidate.
#[test]
fn a_named_withdrawal_address_picks_or_vetoes_the_receipt() {
    let named = |address: &str| {
        let conn = book();
        insert_tx(
            &conn,
            "w1",
            "w-x",
            "bitstamp:w1",
            false,
            WITHDRAWN,
            "outbound",
            BTC / 2,
            BTC / 10_000,
            "withdrawal",
            &json!({"type": "1", "_kassiber_address": address}).to_string(),
        );
        receipt(
            &conn,
            "in-a",
            "w-a",
            ADDRESS_A,
            TXID_A,
            "2026-02-01T10:30:00Z",
            BTC / 2,
        );
        conn
    };
    let conn = named(ADDRESS_A);
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("w1", "in-a", 0)]);

    let conn = named(ADDRESS_B);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(entries(&conn).contains(&e("disposal", "w1", BTC / 2 + BTC / 10_000)));

    // River's `DESTINATION` (any case its importer accepts) names it as well.
    let conn = book();
    insert_wallet(
        &conn,
        "w-r",
        "River",
        "river",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "r-buy",
        "w-r",
        "river:buy",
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
        "r1",
        "w-r",
        "river:r1",
        false,
        WITHDRAWN,
        "outbound",
        BTC / 2,
        0,
        "withdrawal",
        &json!({"tag": "withdrawal", "method": "on-chain", "DESTINATION": ADDRESS_B}).to_string(),
    );
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 2,
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());

    // Two receipts of the amount; the address names B's.
    let conn = named(ADDRESS_B);
    receipt(
        &conn,
        "in-b",
        "w-b",
        ADDRESS_B,
        TXID_B,
        "2026-02-01T11:00:00Z",
        BTC / 2,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("w1", "in-b", 0)]);
}

/// A platform deposit row of `sent` dated `at` (`raw` its raw object), and
/// wallet A's send of 0.3 BTC at `sent_at`.
fn deposit_after_send(sent_at: &str, at: &str, raw: serde_json::Value) -> Connection {
    let conn = book();
    funded_send(
        &conn,
        "fund",
        TXID_FUND,
        "send",
        "w-a",
        ADDRESS_A,
        TXID_SEND,
        sent_at,
        3 * BTC / 10,
    );
    insert_tx(
        &conn,
        "dep",
        "w-x",
        "bitstamp:dep",
        false,
        at,
        "inbound",
        3 * BTC / 10,
        0,
        "deposit",
        &raw.to_string(),
    );
    conn
}

/// A deposit row naming the address the coins came from (wallet A's, which
/// the send spent) links; one naming an address the send neither spent nor
/// paid does not.
#[test]
fn a_named_deposit_address_must_agree_with_the_send() {
    let conn = deposit_after_send(
        "2026-11-10T10:00:00Z",
        "2026-11-10T11:00:00Z",
        json!({"type": "0", "_kassiber_address": ADDRESS_A}),
    );
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![e("send", "dep", 0)]);
    let conn = deposit_after_send(
        "2026-11-10T10:00:00Z",
        "2026-11-10T11:00:00Z",
        json!({"type": "0", "_kassiber_address": ADDRESS_B}),
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
}

/// A platform credit known only to the day (stored at midnight UTC) of a
/// send at 15:00 that day: with `_kassiber_time_precision` `day` the window
/// covers the whole day and the pair links; without it the credit looks 15
/// hours early and nothing links. The day's end plus the 2 hour margin
/// still bounds it.
#[test]
fn a_day_only_deposit_covers_its_whole_day() {
    let day = json!({"type": "0", "_kassiber_time_precision": "day"});
    for (sent_at, raw, links) in [
        ("2026-11-10T15:00:00Z", day.clone(), true),
        ("2026-11-10T15:00:00Z", json!({"type": "0"}), false),
        ("2026-11-11T01:59:59Z", day.clone(), true),
        ("2026-11-11T02:00:00Z", day.clone(), false),
        // Three days before the day still counts (the usual 72 hours).
        ("2026-11-07T00:00:00Z", day.clone(), true),
        ("2026-11-06T23:59:59Z", day.clone(), false),
    ] {
        let conn = deposit_after_send(sent_at, "2026-11-10T00:00:00Z", raw.clone());
        run_journals(&conn);
        let expected = if links {
            vec![e("send", "dep", 0)]
        } else {
            Vec::new()
        };
        assert_eq!(decisions(&conn), expected, "{sent_at} {raw}");
    }
}

/// A withdrawal known only to the day: its receipt may come up to 72 hours
/// after the day's end, not only after its midnight.
#[test]
fn a_day_only_withdrawal_covers_its_whole_day() {
    for (received, marked, links) in [
        ("2026-02-04T20:00:00Z", true, true),
        ("2026-02-04T20:00:00Z", false, false),
        ("2026-02-04T23:59:59Z", true, true),
        ("2026-02-05T00:00:00Z", true, false),
        ("2026-01-31T22:00:00Z", true, true),
        ("2026-01-31T21:59:59Z", true, false),
    ] {
        let conn = book();
        let raw = if marked {
            json!({"type": "1", "_kassiber_time_precision": "day"})
        } else {
            json!({"type": "1"})
        };
        insert_tx(
            &conn,
            "w1",
            "w-x",
            "bitstamp:w1",
            false,
            "2026-02-01T00:00:00Z",
            "outbound",
            BTC / 2,
            BTC / 10_000,
            "withdrawal",
            &raw.to_string(),
        );
        receipt(&conn, "in-a", "w-a", ADDRESS_A, TXID_A, received, BTC / 2);
        run_journals(&conn);
        let expected = if links {
            vec![e("w1", "in-a", 0)]
        } else {
            Vec::new()
        };
        assert_eq!(decisions(&conn), expected, "{received} {marked}");
    }
}

/// Through the real file import: the identical date-only deposit row links
/// the same way in a native Bitstamp wallet and in a generic wallet the
/// owner bound to Bitstamp (`exchange_platform_binding`). Both rows take the
/// day marker, so the whole day counts and wallet A's send at 15:00 links;
/// an unbound generic wallet is no platform and its row stays unmarked
/// until the owner binds it and imports the same file again.
#[test]
fn a_bound_wallet_s_date_only_row_links_like_the_platform_s() {
    let scratch = Scratch::new("amount-time-bound-day");
    let csv = scratch.path().join("deposit.csv");
    std::fs::write(
        &csv,
        "id,date,direction,asset,amount,kind\ndep,2026-11-10,inbound,BTC,0.3,deposit\n",
    )
    .unwrap();
    let linked_external = |conn: &Connection| -> Vec<(String, String)> {
        rows(
            conn,
            "SELECT s.external_id, t.external_id, 0 FROM journal_custody_decisions d
             JOIN transactions s ON s.id = d.source_transaction_id
             JOIN transactions t ON t.id = d.target_transaction_id
             WHERE d.state = 'internal_verified' AND d.reason = 'exchange_amount_time_unique'
             ORDER BY 1, 2",
        )
        .into_iter()
        .map(|(source, target, _)| (source, target))
        .collect()
    };
    let day_marked = |conn: &Connection| -> bool {
        conn.query_row(
            "SELECT json_extract(raw_json, '$._kassiber_time_precision') = 'day' FROM transactions WHERE external_id = 'dep'",
            [],
            |r| r.get::<_, Option<bool>>(0),
        )
        .unwrap()
        .unwrap_or(false)
    };
    for (label, kind, config, links) in [
        ("Bitstamp", "bitstamp", json!({}), true),
        (
            "Bound",
            "custom",
            json!({"exchange_platform_binding": "bitstamp"}),
            true,
        ),
        ("Generic", "custom", json!({}), false),
    ] {
        let conn = book();
        funded_send(
            &conn,
            "fund",
            TXID_FUND,
            "send",
            "w-a",
            ADDRESS_A,
            TXID_SEND,
            "2026-11-10T15:00:00Z",
            3 * BTC / 10,
        );
        if label != "Bitstamp" {
            insert_wallet(&conn, "w-c", label, kind, config);
        }
        kassiber_wallets::file_import::execute(
            &conn,
            kassiber_wallets::file_import::Request {
                profile_id: "p".into(),
                wallet: label.into(),
                file: csv.to_string_lossy().into_owned(),
                format: kassiber_wallets::file_import::Format::Csv,
                mode: None,
                companion: None,
                timezone: None,
                changed_rows: None,
                amount_includes_fee: None,
            },
            None,
        )
        .unwrap();
        assert_eq!(day_marked(&conn), links, "{label}");
        run_journals(&conn);
        let expected = if links {
            vec![(TXID_SEND.to_owned(), "dep".to_owned())]
        } else {
            Vec::new()
        };
        assert_eq!(linked_external(&conn), expected, "{label}");
        if label != "Generic" {
            continue;
        }
        // Bound after the import: the stored row has no marker and nothing
        // links until the same file is imported again, which adds it.
        conn.execute(
            "UPDATE wallets SET config_json='{\"exchange_platform_binding\":\"bitstamp\"}' WHERE id='w-c'",
            [],
        )
        .unwrap();
        run_journals(&conn);
        assert_eq!(linked_external(&conn), Vec::new(), "bound later");
        kassiber_wallets::file_import::execute(
            &conn,
            kassiber_wallets::file_import::Request {
                profile_id: "p".into(),
                wallet: label.into(),
                file: csv.to_string_lossy().into_owned(),
                format: kassiber_wallets::file_import::Format::Csv,
                mode: None,
                companion: None,
                timezone: None,
                changed_rows: None,
                amount_includes_fee: None,
            },
            None,
        )
        .unwrap();
        assert!(day_marked(&conn), "re-imported");
        run_journals(&conn);
        assert_eq!(
            linked_external(&conn),
            vec![(TXID_SEND.to_owned(), "dep".to_owned())],
            "re-imported"
        );
    }
}

/// The store's `exchange-amount-time-v1` selection names the same platform
/// and movement kinds as custody's registry.
#[test]
fn the_invalidation_selects_custody_s_platform_and_movement_kinds() {
    use kassiber_custody::interpretation::platforms;
    let sql = |kinds: &[&str], separator: &str| {
        let quoted: Vec<String> = kinds.iter().map(|kind| format!("'{kind}'")).collect();
        format!("({})", quoted.join(separator))
    };
    assert_eq!(
        kassiber_store::semantics::EXCHANGE_PLATFORM_KINDS_SQL,
        sql(&platforms::KINDS, ",")
    );
    assert_eq!(
        kassiber_store::semantics::EXCHANGE_MOVEMENT_KINDS_SQL,
        sql(&platforms::MOVEMENT_KINDS, ", ")
    );
}

/// A Binance-style withdrawal whose stated 0.0101 BTC includes the
/// platform's unstated fee (`_kassiber_fee_included`, fee stored as 0).
fn fee_inclusive(conn: &Connection, gross: i64) {
    insert_tx(
        conn,
        "w1",
        "w-x",
        "bitstamp:w1",
        false,
        WITHDRAWN,
        "outbound",
        gross,
        0,
        "withdrawal",
        &json!({"type": "1", "_kassiber_fee_included": true}).to_string(),
    );
}

/// The receipt of 0.01 BTC leaves 0.0001 BTC of the 0.0101 BTC debit: one
/// such receipt links and books that difference as the withdrawal's fee,
/// exactly, from the two exact amounts.
#[test]
fn a_fee_inclusive_withdrawal_books_the_difference_as_its_fee() {
    let conn = book();
    fee_inclusive(&conn, 101 * BTC / 10_000);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 100,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("w1", "in-a", 0)]);
    assert_eq!(
        entries(&conn),
        vec![
            e("transfer_fee", "w1", BTC / 10_000),
            e("transfer_in", "in-a", BTC / 100),
            e("transfer_out", "w1", 101 * BTC / 10_000),
        ]
    );
}

/// Two receipts both within the fee allowance hold the withdrawal; a
/// receipt leaving more than 1 % (or 100,000 sat) is no candidate, and the
/// same row without the marker needs the exact amount.
#[test]
fn a_fee_inclusive_withdrawal_holds_or_stays_without_one_fitting_receipt() {
    let conn = book();
    fee_inclusive(&conn, 101 * BTC / 10_000);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 100,
    );
    receipt(
        &conn,
        "in-b",
        "w-b",
        ADDRESS_B,
        TXID_B,
        "2026-02-01T11:00:00Z",
        BTC / 100 + 5_000 * SAT,
    );
    run_journals(&conn);
    assert_eq!(
        ambiguous_detail(&conn, "w1")["candidate_transaction_ids"],
        json!(["in-a", "in-b"])
    );
    assert!(decisions(&conn).is_empty());

    // 0.0002 BTC of 0.0101 BTC is more than 1 %.
    let conn = book();
    fee_inclusive(&conn, 101 * BTC / 10_000);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        99 * BTC / 10_000,
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(entries(&conn).contains(&e("disposal", "w1", 101 * BTC / 10_000)));

    // 100,000 sat is the ceiling even below 1 % of a large withdrawal.
    for (left, links) in [(100_000 * SAT, true), (100_001 * SAT, false)] {
        let conn = book();
        fee_inclusive(&conn, BTC / 2);
        receipt(
            &conn,
            "in-a",
            "w-a",
            ADDRESS_A,
            TXID_A,
            "2026-02-01T10:30:00Z",
            BTC / 2 - left,
        );
        run_journals(&conn);
        assert_eq!(!decisions(&conn).is_empty(), links, "{left}");
    }

    // Without the marker the row needs the exact amount.
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, 101 * BTC / 10_000);
    receipt(
        &conn,
        "in-a",
        "w-a",
        ADDRESS_A,
        TXID_A,
        "2026-02-01T10:30:00Z",
        BTC / 100,
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
}

/// One transaction paying `amounts` to wallets A and B (`txid`, at `at`),
/// each observed by its wallet's own backend.
fn split_receipt(conn: &Connection, txid: &str, at: &str, amounts: (i64, i64)) {
    let suffix = &txid[..4];
    let raw = json!({
        "txid": txid,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": txid.chars().rev().collect::<String>(), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script(ADDRESS_A), "value": amounts.0 / SAT},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
            {"scriptpubkey": script(ADDRESS_B), "value": amounts.1 / SAT},
        ]
    })
    .to_string();
    for (id, wallet, amount) in [
        (format!("in-a-{suffix}"), "w-a", amounts.0),
        (format!("in-b-{suffix}"), "w-b", amounts.1),
    ] {
        insert_tx(
            conn, &id, wallet, txid, true, at, "inbound", amount, 0, "deposit", &raw,
        );
        stamp(conn, &id, wallet, txid, amount, &raw);
    }
}

/// One 0.75 BTC withdrawal without a txid, paid in one transaction as 0.5
/// BTC to A and 0.25 BTC to B: each receipt books one leg of the move, in
/// one atomic group, and the withdrawal's fee books once.
#[test]
fn a_withdrawal_split_across_two_wallets_books_both_legs() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, 3 * BTC / 4);
    split_receipt(&conn, TXID_A, "2026-02-01T10:30:00Z", (BTC / 2, BTC / 4));
    run_journals(&conn);
    let groups: Vec<(String, String, i64)> = rows(
        &conn,
        "SELECT source_transaction_id || '>' || target_transaction_id,
                coalesce(atomic_group_id, ''), 0
         FROM journal_custody_decisions WHERE reason = 'exchange_amount_time_unique' ORDER BY 1",
    );
    assert_eq!(groups.len(), 2, "{groups:?} held {:?}", held(&conn));
    assert!(
        !groups[0].1.is_empty() && groups[0].1 == groups[1].1,
        "{groups:?}"
    );
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(
        decisions(&conn),
        vec![e("w1", "in-a-a1a1", 0), e("w1", "in-b-a1a1", 0)]
    );
    let entries = entries(&conn);
    assert!(entries.iter().all(|e| e.0 != "disposal"), "{entries:?}");
    let fees: i64 = entries
        .iter()
        .filter(|e| e.0 == "transfer_fee")
        .map(|e| e.2)
        .sum();
    assert_eq!(fees, BTC / 10_000, "{entries:?}");
    let received: Vec<_> = entries.iter().filter(|e| e.0 == "transfer_in").collect();
    assert_eq!(
        received,
        vec![
            &e("transfer_in", "in-a-a1a1", BTC / 2),
            &e("transfer_in", "in-b-a1a1", BTC / 4)
        ]
    );
}

/// Two transactions in the window each pay A and B 0.75 BTC together: the
/// withdrawal is held naming all four receipts. Receipts that do not add up
/// to it (by one satoshi) leave it a presumed disposal, and beside an exact
/// receipt they are no second candidate.
#[test]
fn a_split_withdrawal_holds_with_two_fitting_transactions_and_stays_with_none() {
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, 3 * BTC / 4);
    split_receipt(&conn, TXID_A, "2026-02-01T10:30:00Z", (BTC / 2, BTC / 4));
    split_receipt(&conn, TXID_B, "2026-02-01T12:30:00Z", (BTC / 4, BTC / 2));
    run_journals(&conn);
    assert_eq!(
        ambiguous_detail(&conn, "w1")["candidate_transaction_ids"],
        json!(["in-a-a1a1", "in-a-b2b2", "in-b-a1a1", "in-b-b2b2"])
    );
    assert!(decisions(&conn).is_empty());

    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, 3 * BTC / 4);
    split_receipt(
        &conn,
        TXID_A,
        "2026-02-01T10:30:00Z",
        (BTC / 2, BTC / 4 - SAT),
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(entries(&conn).contains(&e("disposal", "w1", 3 * BTC / 4 + BTC / 10_000)));

    // That near miss is no candidate beside an exact receipt either: the
    // exact one links alone, nothing is held as ambiguous.
    let conn = book();
    withdrawal(&conn, "w1", WITHDRAWN, 3 * BTC / 4);
    split_receipt(
        &conn,
        TXID_A,
        "2026-02-01T10:30:00Z",
        (BTC / 2, BTC / 4 - SAT),
    );
    receipt(
        &conn,
        "in-x",
        "w-a",
        ADDRESS_A,
        TXID_B,
        "2026-02-01T11:00:00Z",
        3 * BTC / 4,
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), vec![e("w1", "in-x", 0)]);
}
