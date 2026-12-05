//! A classic BTCPay on-chain wallet synced as a wallet source (Greenfield
//! wallet history) through SQLite and journal processing
//! (docs/reference/custody-resolution.md#btcpay-on-chain-wallet-history).
//! BTCPay states only the net amount that left its wallet: a manual send is
//! stored with `amount_includes_fee = 1` and fee 0. When another of the
//! owner's wallets names the same transaction, such a send must never book
//! as a silent disposal.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_store::rusqlite::Connection;
use serde_json::{json, Value};

const TXID_FUND: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TXID_SWEEP: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const BTCPAY_CHANGE: &str = "0014dddddddddddddddddddddddddddddddddddddddd";
/// Sat.
const FEE: i64 = 418;

/// The BTCPay `BTC-CHAIN` wallet source `w-pay`, own wallets A and B, and
/// 1 BTC received into BTCPay.
fn seed_wallets(conn: &Connection) {
    let chain = json!({"chain": "bitcoin", "network": "main"});
    insert_wallet(
        conn,
        "w-pay",
        "BTCPay",
        "custom",
        json!({
            "sync_source": "btcpay", "backend": "merchant", "store_id": "shop",
            "payment_method_id": "BTC-CHAIN", "chain": "bitcoin", "network": "main",
        }),
    );
    for (id, label, address) in [
        ("w-a", "Wallet A", ADDRESS_A),
        ("w-b", "Wallet B", ADDRESS_B),
    ] {
        let mut config = chain.clone();
        config["addresses"] = json!([address]);
        insert_wallet(conn, id, label, "address", config);
    }
    insert_tx(
        conn,
        "fund",
        "w-pay",
        TXID_FUND,
        true,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "deposit",
        &btcpay_raw(TXID_FUND, "1", "2026-01-02T10:00:00Z", false),
    );
}

/// A Greenfield wallet-history row as the sync stores it; `stamped` adds
/// the sync's provenance marker.
fn btcpay_raw(txid: &str, amount: &str, at: &str, stamped: bool) -> String {
    let mut raw = json!({
        "Amount": amount, "Comment": "", "Currency": "BTC", "Labels": [],
        "Timestamp": at, "TransactionId": txid, "confirmed_at": at,
    });
    if stamped {
        raw["_kassiber_provenance"] = json!({"import_source": "btcpay"});
    }
    raw.to_string()
}

/// BTCPay's send of `gross` msat (its fee unknown, or `fee` msat when a
/// payout told it) in `TXID_SWEEP`.
fn btcpay_send(conn: &Connection, gross: i64, fee: i64, stamped: bool) {
    let btc = format!("-{}", gross as f64 / BTC as f64);
    insert_tx(
        conn,
        "send",
        "w-pay",
        TXID_SWEEP,
        true,
        "2026-02-01T10:00:00Z",
        "outbound",
        gross,
        fee,
        "withdrawal",
        &btcpay_raw(TXID_SWEEP, &btc, "2026-02-01T10:00:00Z", stamped),
    );
    conn.execute(
        "UPDATE transactions SET amount_includes_fee = 1 WHERE id = 'send'",
        [],
    )
    .unwrap();
}

/// `TXID_SWEEP` spending one BTCPay input of `input` sat into `outputs`
/// (script, sat).
fn sweep_graph(input: i64, outputs: &[(&str, i64)]) -> String {
    let vout: Vec<Value> = outputs
        .iter()
        .map(|(script, value)| json!({"scriptpubkey": script, "value": value}))
        .collect();
    json!({
        "txid": TXID_SWEEP,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "aa".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": input}}],
        "vout": vout,
    })
    .to_string()
}

/// The observed receipt `id` of `sat` in `wallet`.
fn receipt(conn: &Connection, id: &str, wallet: &str, sat: i64, graph: &str) {
    insert_tx(
        conn,
        id,
        wallet,
        TXID_SWEEP,
        true,
        "2026-02-01T10:30:00Z",
        "inbound",
        sat * 1000,
        0,
        "deposit",
        graph,
    );
    stamp(conn, id, wallet, TXID_SWEEP, sat * 1000, graph);
}

fn script(address: &str) -> String {
    kassiber_wallets::config::bitcoin_address_script(address).unwrap()
}

fn held(conn: &Connection) -> Vec<(String, String)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
    .into_iter()
    .map(|(id, reason, _)| (id, reason))
    .collect()
}

fn entries(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'fee',
                              'acquisition', 'income')
           AND transaction_id != 'fund'
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    )
}

/// A batch sweep of 0.5 BTC to A and 0.25 BTC to B, change back to BTCPay,
/// its gross stated by BTCPay with the fee unknown.
fn batch_sweep(conn: &Connection, stamped: bool) {
    seed_wallets(conn);
    let graph = sweep_graph(
        79_000_000 + FEE,
        &[
            (&script(ADDRESS_A), 50_000_000),
            (BTCPAY_CHANGE, 4_000_000),
            (&script(ADDRESS_B), 25_000_000),
        ],
    );
    btcpay_send(conn, (75_000_000 + FEE) * 1000, 0, stamped);
    receipt(conn, "in-a", "w-a", 50_000_000, &graph);
    receipt(conn, "in-b", "w-b", 25_000_000, &graph);
}

/// A sweep whose fee BTCPay does not state, to two own wallets: without the
/// sync's provenance it is held, never a disposal beside two acquisitions.
#[test]
fn an_unproven_batch_sweep_to_own_wallets_is_held_not_disposed() {
    let conn = open_book();
    batch_sweep(&conn, false);
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![
            (
                "in-a".to_owned(),
                "transfer_pair_dependency_blocked".to_owned()
            ),
            (
                "in-b".to_owned(),
                "transfer_pair_dependency_blocked".to_owned()
            ),
            ("send".to_owned(), "btcpay_send_unproven".to_owned()),
        ]
    );
    let booked = entries(&conn);
    assert!(
        booked
            .iter()
            .all(|e| e.0 != "disposal" && e.0 != "acquisition"),
        "{booked:?}"
    );
}

/// A sweep to a Kraken deposit naming its txid: the deposit is 418 sat
/// less than BTCPay's gross and no observed graph proves the fee, so both
/// rows are held instead of a disposal and a new acquisition.
#[test]
fn a_sweep_to_a_kraken_deposit_without_a_proven_fee_is_held() {
    for stamped in [false, true] {
        let conn = open_book();
        seed_wallets(&conn);
        insert_wallet(
            &conn,
            "w-kraken",
            "Kraken",
            "kraken",
            json!({"chain": "bitcoin", "network": "main"}),
        );
        btcpay_send(&conn, (50_000_000 + FEE) * 1000, 0, stamped);
        insert_tx(
            &conn,
            "deposit",
            "w-kraken",
            "kraken:LD1",
            false,
            "2026-02-01T10:40:00Z",
            "inbound",
            BTC / 2,
            0,
            "deposit",
            &json!({"ledger_id": "LD1", "refid": "FD1", "type": "deposit", "asset": "XXBT",
                    "amount": "0.5", "fee": "0", "txid": TXID_SWEEP})
            .to_string(),
        );
        run_journals(&conn);
        assert_eq!(
            held(&conn),
            vec![
                (
                    "deposit".to_owned(),
                    "transfer_pair_dependency_blocked".to_owned()
                ),
                ("send".to_owned(), "btcpay_send_unproven".to_owned()),
            ],
            "stamped: {stamped}"
        );
        let booked = entries(&conn);
        assert!(
            booked
                .iter()
                .all(|e| e.0 != "disposal" && e.0 != "acquisition"),
            "stamped: {stamped}: {booked:?}"
        );
    }
}

/// A BTCPay send naming a transaction no other wallet of the book names
/// stays a payment: the hold needs a possible own counterpart.
#[test]
fn a_payment_to_someone_else_stays_a_disposal() {
    let conn = open_book();
    seed_wallets(&conn);
    btcpay_send(&conn, (50_000_000 + FEE) * 1000, 0, false);
    run_journals(&conn);
    assert_eq!(held(&conn), Vec::<(String, String)>::new());
    assert_eq!(
        entries(&conn),
        vec![(
            "disposal".to_owned(),
            "send".to_owned(),
            (50_000_000 + FEE) * 1000
        )]
    );
}

/// Only an on-chain wallet source: the loader never marks the Bark wallet
/// (any spelling), a payment ledger or a wallet without BTCPay sync.
#[test]
fn only_btcpay_on_chain_wallet_sources_are_held_from_their_config() {
    for config in [
        json!({"sync_source": "btcpay", "payment_method_id": "BTC-ARK"}),
        json!({"sync_source": " BTCPay ", "payment_method_id": "btc_ark"}),
        json!({"sync_source": "btcpay", "payment_method_id": "BARK"}),
        json!({"sync_source": "btcpay", "source_mode": "payments"}),
        json!({"sync_source": "btcpay", "source_mode": " Payment_Ledger "}),
        json!({"payment_method_id": "BTC-CHAIN"}),
    ] {
        let conn = open_book();
        batch_sweep(&conn, false);
        let mut full = config.clone();
        full["chain"] = json!("bitcoin");
        full["network"] = json!("main");
        conn.execute(
            "UPDATE wallets SET config_json = ? WHERE id = 'w-pay'",
            [full.to_string()],
        )
        .unwrap();
        run_journals(&conn);
        let holds = held(&conn);
        assert!(
            holds
                .iter()
                .all(|(_, reason)| reason != "btcpay_send_unproven"),
            "{config}: {holds:?}"
        );
    }
}
