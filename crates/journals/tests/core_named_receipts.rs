//! A receipt synced through Bitcoin Core RPC that another wallet's send pays
//! (docs/reference/backends.md#bitcoin-core-rpc): Core's wallet RPCs describe
//! only the inputs the wallet spent, so the stored graph carries no previous
//! output for a foreign input, and custody books no exact transfer from it.
//! Once the sync values the inputs from Core's block undo data
//! (`getrawtransaction txid 2 blockhash`), the same receipt pairs with a
//! BTCPay Bark on-chain send (`bark_txid_exact`), an exchange withdrawal
//! naming its txid (`exchange_txid_exact`) and one naming none
//! (`exchange_amount_time_unique`).
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use serde_json::json;

const TXID: &str = "c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0";
const FOREIGN_INPUT: &str = "abababababababababababababababababababababababababababababababab";
const SENT: &str = "2026-02-01T10:00:00Z";
const RECEIVED: &str = "2026-02-01T10:30:00Z";
const SAT: i64 = 1_000;

/// The receipt's raw graph as the Core sync stores it
/// (`fetch::core::normalized_graph`, then `bitcoin_records::from_graph`
/// when every input is valued): without the foreign input's previous output,
/// or with it as Core's block undo data gives it.
fn core_receipt(own: &str, amount_msat: i64, valued: bool) -> String {
    let received = amount_msat / SAT;
    let mut input = json!({"txid": FOREIGN_INPUT, "vout": 0});
    let mut graph = json!({
        "source": "bitcoinrpc_gettransaction",
        "txid": TXID,
        "vout": [
            {"n": 0, "scriptpubkey": own, "value": received},
            {"n": 1, "scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
        ],
        "observer_owned_scripts": [own],
    });
    if valued {
        input["prevout"] = json!({"scriptpubkey": INPUT_SCRIPT, "value": received + 1_010_000});
        graph["fee"] = json!(10_000);
    }
    graph["vin"] = json!([input]);
    graph.to_string()
}

/// Wallet A (synced through Core) receives `amount_msat` in `TXID`.
fn receive(conn: &kassiber_store::rusqlite::Connection, amount_msat: i64, valued: bool) {
    let config = json!({"chain": "bitcoin", "network": "main", "addresses": [ADDRESS_A],
        "backend": "core"});
    insert_wallet(conn, "w-a", "Wallet A", "address", config);
    let own = kassiber_wallets::config::bitcoin_address_script(ADDRESS_A).unwrap();
    let raw = core_receipt(&own, amount_msat, valued);
    insert_tx(
        conn,
        "in-a",
        "w-a",
        TXID,
        true,
        RECEIVED,
        "inbound",
        amount_msat,
        0,
        "deposit",
        &raw,
    );
    stamp(conn, "in-a", "w-a", TXID, amount_msat, &raw);
}

/// A platform wallet of `kind` that bought 1 BTC and withdrew 0.5 BTC
/// (0.0001 BTC fee apart), its raw row `raw`.
fn exchange(kind: &str, raw: serde_json::Value) -> kassiber_store::rusqlite::Connection {
    let conn = open_book();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    insert_wallet(&conn, "w-x", kind, kind, chain);
    insert_tx(
        &conn,
        "buy",
        "w-x",
        &format!("{kind}:buy"),
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        &json!({"type": "trade"}).to_string(),
    );
    insert_tx(
        &conn,
        "out",
        "w-x",
        &format!("{kind}:out"),
        false,
        SENT,
        "outbound",
        BTC / 2,
        BTC / 10_000,
        "withdrawal",
        &raw.to_string(),
    );
    conn
}

/// A BTCPay Bark wallet that received 100,000 sat over Lightning and sent
/// 30,000 sat on chain (2,802 sat fee) in `TXID`.
fn bark() -> kassiber_store::rusqlite::Connection {
    let conn = open_book();
    insert_wallet(
        &conn,
        "w-bark",
        "BTCPay Bark",
        "custom",
        json!({"sync_source": "btcpay", "backend": "merchant", "store_id": "shop",
            "payment_method_id": "BTC-ARK", "chain": "bitcoin", "network": "main"}),
    );
    let row = |kind: &str, id: &str, amount: i64, fee: i64, hash: Option<&str>| {
        let mut raw = json!({"amount_msat": amount, "bark_payment_hash": null, "bark_row_id": id,
            "fee_msat": fee, "invoice_id": null, "kind": kind, "movement_id": 1,
            "outpoint": null, "part": "principal", "source": "btcpay_bark_wallet",
            "store_id": "shop", "transaction_hash": hash});
        if hash.is_some() {
            raw["_kassiber_provenance"] = json!({"import_source": "btcpay-bark"});
        }
        raw.to_string()
    };
    insert_tx(
        &conn,
        "ln-in",
        "w-bark",
        "btcpay-bark:shop:ln-1",
        false,
        "2026-01-10T10:00:00Z",
        "inbound",
        100_000_000,
        0,
        "income",
        &row("lightning-receive", "ln-1", 100_000_000, 0, None),
    );
    insert_tx(
        &conn,
        "out",
        "w-bark",
        "btcpay-bark:shop:send",
        false,
        SENT,
        "outbound",
        30_000_000,
        2_802_000,
        "withdrawal",
        &row("send-onchain", "send", -32_802_000, 2_802_000, Some(TXID)),
    );
    conn
}

fn moves(conn: &kassiber_store::rusqlite::Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT source_transaction_id || '>' || target_transaction_id, reason, 0
         FROM journal_custody_decisions WHERE state = 'internal_verified' ORDER BY 1",
    )
}

fn transfer(reason: &str) -> Vec<(String, String, i64)> {
    vec![("out>in-a".into(), reason.into(), 0)]
}

#[test]
fn a_core_receipt_a_bark_send_names_pairs_once_its_inputs_are_valued() {
    for valued in [false, true] {
        let conn = bark();
        receive(&conn, 30_000_000, valued);
        run_journals(&conn);
        let expected = if valued {
            transfer("bark_txid_exact")
        } else {
            vec![]
        };
        assert_eq!(moves(&conn), expected, "valued {valued}");
    }
}

#[test]
fn a_core_receipt_an_exchange_withdrawal_names_pairs_once_its_inputs_are_valued() {
    // Kraken's funding status names the txid in `raw_json.txid`.
    for valued in [false, true] {
        let conn = exchange("kraken", json!({"type": "withdrawal", "txid": TXID}));
        receive(&conn, BTC / 2, valued);
        run_journals(&conn);
        let expected = if valued {
            transfer("exchange_txid_exact")
        } else {
            vec![]
        };
        assert_eq!(moves(&conn), expected, "valued {valued}");
    }
}

#[test]
fn a_core_receipt_matching_a_withdrawal_without_txid_pairs_once_its_inputs_are_valued() {
    // A Kraken CSV ledger row names no txid: matched by amount and time.
    for valued in [false, true] {
        let conn = exchange("kraken", json!({"type": "withdrawal", "refid": "FWD1"}));
        receive(&conn, BTC / 2, valued);
        run_journals(&conn);
        let expected = if valued {
            transfer("exchange_amount_time_unique")
        } else {
            vec![]
        };
        assert_eq!(moves(&conn), expected, "valued {valued}");
    }
}
