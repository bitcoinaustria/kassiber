//! BTCPay Bark (`BTC-ARK`) on-chain movements under the exchange rules
//! (docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid),
//! through SQLite and journal processing: an own wallet funding the Bark
//! wallet's `onchain-receive`, one Bark send split across two own wallets,
//! Bark to and from Kraken, and Bark to a file-imported Ledger Live wallet
//! book as transfers on exact proof; anything less exact, a row the owner
//! decided about, and a file claiming to be the Bark sync stay held.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const SEED: &str = "5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e";
const TXID: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TXID_2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
/// The script the Bark wallet's on-chain address pays: the book owns none.
const BARK_SCRIPT: &str = "0014bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const AT: &str = "2026-02-01T10:00:00Z";
const LATER: &str = "2026-02-01T10:30:00Z";
const BARK_FEE: i64 = 2_802_000;
const MINER_FEE: i64 = 10_000_000;

fn script(address: &str) -> String {
    kassiber_wallets::config::bitcoin_address_script(address).unwrap()
}

/// The Bark store's wallet holding 1 BTC from a Lightning receive, the
/// owner's observed wallets A (holding 1 BTC) and B, Kraken (1.001 BTC
/// bought) and a file-imported Ledger Live wallet F.
fn book() -> Connection {
    let conn = open_book();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    let mut bark = chain.clone();
    bark["sync_source"] = json!("btcpay");
    bark["backend"] = json!("merchant");
    bark["store_id"] = json!("shop");
    bark["payment_method_id"] = json!("BTC-ARK");
    insert_wallet(&conn, "w-bark", "BTCPay Bark", "custom", bark);
    for (id, label, address) in [
        ("w-a", "Wallet A", ADDRESS_A),
        ("w-b", "Wallet B", ADDRESS_B),
    ] {
        let mut config = chain.clone();
        config["addresses"] = json!([address]);
        insert_wallet(&conn, id, label, "address", config);
    }
    insert_wallet(&conn, "w-k", "Kraken", "kraken", chain.clone());
    insert_wallet(&conn, "w-f", "Ledger F", "custom", chain);
    bark_row(&conn, "ln-in", "lightning-receive", None, "inbound", BTC, 0);
    conn.execute(
        "UPDATE transactions SET occurred_at = '2026-01-02T10:00:00Z', confirmed_at = '2026-01-02T10:00:00Z' WHERE id = 'ln-in'",
        [],
    )
    .unwrap();
    let raw = graph(
        SEED,
        INPUT_SCRIPT,
        &[(&script(ADDRESS_A), BTC / 1000)],
        BTC / 1000 + 1000,
    );
    insert_tx(
        &conn,
        "seed-a",
        "w-a",
        SEED,
        true,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "deposit",
        &raw,
    );
    stamp(&conn, "seed-a", "w-a", SEED, BTC, &raw);
    insert_tx(
        &conn,
        "buy-k",
        "w-k",
        "w-k:buy",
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

/// A transaction's graph spending one `input` script of `input_sats` and
/// paying `outputs` (script, sats). Wallet A's send spends the seed's
/// output; every other transaction spends a foreign one of its own.
fn graph(txid: &str, input: &str, outputs: &[(&str, i64)], input_sats: i64) -> String {
    let spent = if txid == TXID && input == script(ADDRESS_A) {
        SEED.to_owned()
    } else {
        format!("c{}", &txid[1..])
    };
    let vout: Vec<_> = outputs
        .iter()
        .map(|(script, value)| json!({"scriptpubkey": script, "value": value}))
        .collect();
    json!({
        "txid": txid,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": spent, "vout": 0,
                 "prevout": {"scriptpubkey": input, "value": input_sats}}],
        "vout": vout,
    })
    .to_string()
}

/// A row the Bark sync wrote: its raw payload with the sync's provenance.
fn bark_row(
    conn: &Connection,
    id: &str,
    kind: &str,
    txid: Option<&str>,
    direction: &str,
    principal: i64,
    fee: i64,
) {
    let signed = if direction == "inbound" {
        principal
    } else {
        -(principal + fee)
    };
    let raw = json!({
        "_kassiber_provenance": {"import_source": "btcpay-bark"},
        "amount_msat": signed,
        "bark_payment_hash": null,
        "bark_row_id": id,
        "fee_msat": fee,
        "invoice_id": null,
        "kind": kind,
        "movement_id": 1,
        "outpoint": null,
        "part": "principal",
        "source": "btcpay_bark_wallet",
        "store_id": "shop",
        "transaction_hash": txid,
    });
    insert_tx(
        conn,
        id,
        "w-bark",
        &format!("btcpay-bark:shop:{id}"),
        false,
        if direction == "inbound" { LATER } else { AT },
        direction,
        principal,
        fee,
        if direction == "inbound" {
            "deposit"
        } else {
            "withdrawal"
        },
        &raw.to_string(),
    );
}

/// Wallet A's observed send of `principal` to the Bark wallet's address in
/// `TXID` (change back to A), and `extra` sats paid to someone else.
fn fund_bark(conn: &Connection, principal: i64, extra: i64) {
    let mut outputs = vec![(BARK_SCRIPT, principal / 1000)];
    if extra > 0 {
        outputs.push((FOREIGN_SCRIPT, extra));
    }
    let script_a = script(ADDRESS_A);
    let change = BTC / 1000 - principal / 1000 - extra - MINER_FEE / 1000;
    outputs.push((&script_a, change));
    let raw = graph(TXID, &script_a, &outputs, BTC / 1000);
    let sent = principal + extra * 1000;
    insert_tx(
        conn,
        "send-a",
        "w-a",
        TXID,
        true,
        AT,
        "outbound",
        sent,
        MINER_FEE,
        "withdrawal",
        &raw,
    );
    stamp_observed(
        conn, "send-a", "w-a", TXID, "outbound", sent, MINER_FEE, &raw,
    );
}

/// An observed receipt of `amount` in `wallet` from the transaction `raw`.
fn receipt(conn: &Connection, id: &str, wallet: &str, txid: &str, amount: i64, raw: &str) {
    insert_tx(
        conn, id, wallet, txid, true, LATER, "inbound", amount, 0, "deposit", raw,
    );
    stamp(conn, id, wallet, txid, amount, raw);
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
}

/// The automatic decisions: (source, target, reason).
fn decisions(conn: &Connection) -> Vec<(String, String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT source_transaction_id, target_transaction_id, reason FROM journal_custody_decisions
             WHERE state = 'internal_verified' ORDER BY 1, 2",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn decision(out: &str, incoming: &str, reason: &str) -> (String, String, String) {
    (out.to_owned(), incoming.to_owned(), reason.to_owned())
}

fn disposals(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type = 'disposal' ORDER BY transaction_id",
    )
}

fn transfer_fees(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT COALESCE(SUM(ABS(quantity)), 0) FROM journal_entries WHERE entry_type = 'transfer_fee'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn own_wallet_funding_the_bark_onchain_receive_books_one_transfer() {
    let conn = book();
    fund_bark(&conn, BTC / 2, 0);
    bark_row(
        &conn,
        "bark-in",
        "onchain-receive",
        Some(TXID),
        "inbound",
        BTC / 2,
        0,
    );

    run_journals(&conn);

    assert_eq!(held(&conn), vec![]);
    assert_eq!(
        decisions(&conn),
        vec![decision("send-a", "bark-in", "bark_txid_exact")]
    );
    assert_eq!(disposals(&conn), vec![]);
    assert_eq!(transfer_fees(&conn), MINER_FEE);
}

#[test]
fn a_funding_send_that_also_pays_someone_else_stays_held() {
    let conn = book();
    fund_bark(&conn, BTC / 2, 1_000_000);
    bark_row(
        &conn,
        "bark-in",
        "onchain-receive",
        Some(TXID),
        "inbound",
        BTC / 2,
        0,
    );

    run_journals(&conn);

    assert_eq!(decisions(&conn), vec![]);
    let reasons: Vec<_> = held(&conn).into_iter().map(|h| (h.0, h.1)).collect();
    assert!(
        reasons.contains(&(
            "bark-in".to_owned(),
            "recorded_transfer_authority_conflict".to_owned()
        )) && reasons.contains(&(
            "send-a".to_owned(),
            "transfer_pair_dependency_blocked".to_owned()
        )),
        "{reasons:?}"
    );
}

#[test]
fn one_bark_send_split_across_two_own_wallets_books_two_transfers() {
    let conn = book();
    let (a, b) = (script(ADDRESS_A), script(ADDRESS_B));
    bark_row(
        &conn,
        "bark-out",
        "send-onchain",
        Some(TXID),
        "outbound",
        3 * BTC / 4,
        BARK_FEE,
    );
    // The round transaction also pays the Ark server's change.
    let raw = graph(
        TXID,
        INPUT_SCRIPT,
        &[(&a, BTC / 2000), (FOREIGN_SCRIPT, 7_000), (&b, BTC / 4000)],
        BTC / 1000,
    );
    receipt(&conn, "in-a", "w-a", TXID, BTC / 2, &raw);
    receipt(&conn, "in-b", "w-b", TXID, BTC / 4, &raw);

    run_journals(&conn);

    assert_eq!(held(&conn), vec![]);
    assert_eq!(
        decisions(&conn),
        vec![
            decision("bark-out", "in-a", "bark_txid_exact"),
            decision("bark-out", "in-b", "bark_txid_exact"),
        ]
    );
    assert_eq!(disposals(&conn), vec![]);
    assert_eq!(transfer_fees(&conn), BARK_FEE);
}

#[test]
fn bark_sends_to_kraken_and_kraken_withdraws_to_bark_as_recorded_counterparts() {
    let conn = book();
    bark_row(
        &conn,
        "bark-out",
        "send-onchain",
        Some(TXID),
        "outbound",
        BTC / 5,
        BARK_FEE,
    );
    insert_tx(
        &conn,
        "k-dep",
        "w-k",
        TXID,
        true,
        LATER,
        "inbound",
        BTC / 5,
        0,
        "deposit",
        &json!({"type": "deposit", "txid": TXID}).to_string(),
    );
    insert_tx(
        &conn,
        "k-wd",
        "w-k",
        TXID_2,
        true,
        AT,
        "outbound",
        BTC / 10,
        BTC / 10_000,
        "withdrawal",
        &json!({"type": "withdrawal", "txid": TXID_2}).to_string(),
    );
    bark_row(
        &conn,
        "bark-in",
        "onchain-receive",
        Some(TXID_2),
        "inbound",
        BTC / 10,
        0,
    );

    run_journals(&conn);

    assert_eq!(held(&conn), vec![]);
    assert_eq!(
        decisions(&conn),
        vec![
            decision("bark-out", "k-dep", "exchange_recorded_counterpart"),
            decision("k-wd", "bark-in", "exchange_recorded_counterpart"),
        ]
    );
    assert_eq!(disposals(&conn), vec![]);
    assert_eq!(transfer_fees(&conn), BARK_FEE + BTC / 10_000);
}

#[test]
fn bark_send_to_a_ledger_live_wallet_is_a_recorded_counterpart() {
    let conn = book();
    bark_row(
        &conn,
        "bark-out",
        "send-onchain",
        Some(TXID),
        "outbound",
        BTC / 20,
        BARK_FEE,
    );
    insert_tx(
        &conn,
        "f-in",
        "w-f",
        TXID,
        true,
        LATER,
        "inbound",
        BTC / 20,
        0,
        "deposit",
        &json!({"Operation Type": "IN", "Operation Hash": TXID}).to_string(),
    );

    run_journals(&conn);

    assert_eq!(held(&conn), vec![]);
    assert_eq!(
        decisions(&conn),
        vec![decision(
            "bark-out",
            "f-in",
            "exchange_recorded_counterpart"
        )]
    );

    // One sat short keeps both legs held.
    conn.execute(
        "UPDATE transactions SET amount = amount - 1000 WHERE id = 'f-in'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert_eq!(decisions(&conn), vec![]);
    let ids: Vec<_> = held(&conn).into_iter().map(|h| h.0).collect();
    assert_eq!(ids, vec!["bark-out".to_owned(), "f-in".to_owned()]);
}

#[test]
fn a_bark_send_the_owner_decided_about_is_never_linked_automatically() {
    for (column, value) in [
        ("kind_override", json!("spend")),
        ("taxability_override", json!(1)),
    ] {
        let conn = book();
        bark_row(
            &conn,
            "bark-out",
            "send-onchain",
            Some(TXID),
            "outbound",
            BTC / 2,
            BARK_FEE,
        );
        let raw = graph(TXID, INPUT_SCRIPT, &[(&script(ADDRESS_A), BTC / 2000)], BTC);
        receipt(&conn, "in-a", "w-a", TXID, BTC / 2, &raw);
        run_journals(&conn);
        assert_eq!(
            decisions(&conn),
            vec![decision("bark-out", "in-a", "bark_txid_exact")]
        );

        conn.execute(
            &format!("UPDATE transactions SET {column} = ? WHERE id = 'bark-out'"),
            params![value.to_string().trim_matches('"')],
        )
        .unwrap();
        run_journals(&conn);
        assert_eq!(decisions(&conn), vec![], "{column}");
    }
}

#[test]
fn a_file_claiming_to_be_the_bark_sync_links_nothing() {
    let conn = book();
    // Rows a generic import put into the Bark wallet, with the Bark payload
    // (an import strips any `_kassiber_provenance` it is given).
    for (id, kind, txid, direction, amount, fee) in [
        (
            "bark-out",
            "send-onchain",
            TXID,
            "outbound",
            BTC / 5,
            BARK_FEE,
        ),
        ("bark-in", "onchain-receive", TXID_2, "inbound", BTC / 10, 0),
    ] {
        bark_row(&conn, id, kind, Some(txid), direction, amount, fee);
        conn.execute(
            "UPDATE transactions SET raw_json = json_remove(raw_json, '$._kassiber_provenance') WHERE id = ?",
            [id],
        )
        .unwrap();
    }
    conn.execute_batch(
        "INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at) VALUES('batch','w','p','w-bark','json','2026-02-02T00:00:00Z');
         INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('batch','bark-out'),('batch','bark-in');",
    )
    .unwrap();
    insert_tx(
        &conn,
        "k-dep",
        "w-k",
        TXID,
        true,
        LATER,
        "inbound",
        BTC / 5,
        0,
        "deposit",
        &json!({"type": "deposit", "txid": TXID}).to_string(),
    );
    insert_tx(
        &conn,
        "k-wd",
        "w-k",
        TXID_2,
        true,
        AT,
        "outbound",
        BTC / 10,
        0,
        "withdrawal",
        &json!({"type": "withdrawal", "txid": TXID_2}).to_string(),
    );

    run_journals(&conn);

    assert_eq!(decisions(&conn), vec![]);
    let ids: Vec<_> = held(&conn).into_iter().map(|h| h.0).collect();
    for id in ["bark-in", "bark-out", "k-dep", "k-wd"] {
        assert!(ids.contains(&id.to_owned()), "{id} must be held: {ids:?}");
    }
}

#[test]
fn a_payment_ledger_wallet_grants_no_bark_sync_provenance() {
    let conn = book();
    bark_row(
        &conn,
        "bark-out",
        "send-onchain",
        Some(TXID),
        "outbound",
        BTC / 2,
        BARK_FEE,
    );
    let raw = graph(TXID, INPUT_SCRIPT, &[(&script(ADDRESS_A), BTC / 2000)], BTC);
    receipt(&conn, "in-a", "w-a", TXID, BTC / 2, &raw);
    // The ledger's stored source mode (`btcpay::ledger::SOURCE_MODE`).
    conn.execute(
        "UPDATE wallets SET config_json = json_set(config_json, '$.source_mode', 'payments') WHERE id = 'w-bark'",
        [],
    )
    .unwrap();

    run_journals(&conn);

    assert_eq!(decisions(&conn), vec![]);
    let ids: Vec<_> = held(&conn).into_iter().map(|h| h.0).collect();
    assert_eq!(ids, vec!["bark-out".to_owned(), "in-a".to_owned()]);
}
