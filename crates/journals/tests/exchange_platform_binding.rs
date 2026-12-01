//! A generic or migration wallet bound to a platform (the wallet config's
//! `platform`, docs/reference/custody-resolution.md#platform-bindings): its
//! movement rows count as that platform's for both exchange rules. Without
//! the binding, or with only a counterparty label naming the platform, they
//! stay as before.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_store::rusqlite::Connection;
use serde_json::{json, Value};

const TXID_A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const WITHDRAWN: &str = "2026-02-01T10:00:00Z";
const RECEIVED: &str = "2026-02-01T10:30:00Z";
const FEE: i64 = BTC / 10_000;

/// A `kind` wallet with `config` that bought 1.001 BTC and withdrew 0.5 BTC
/// (naming `txid` or none), and the owner's address wallet A.
fn book(kind: &str, config: Value, txid: Option<&str>) -> Connection {
    let conn = open_book();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    let mut platform = chain.clone();
    platform
        .as_object_mut()
        .unwrap()
        .extend(config.as_object().cloned().unwrap_or_default());
    insert_wallet(&conn, "w-x", "Exchange", kind, platform);
    let mut own = chain;
    own["addresses"] = json!([ADDRESS_A]);
    insert_wallet(&conn, "w-a", "Wallet A", "address", own);
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "x:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC + BTC / 1000,
        0,
        "buy",
        "{}",
    );
    insert_tx(
        &conn,
        "xw",
        "w-x",
        txid.unwrap_or("x:xw"),
        txid.is_some(),
        WITHDRAWN,
        "outbound",
        BTC / 2,
        FEE,
        "withdrawal",
        r#"{"Platform": "Kraken"}"#,
    );
    conn.execute(
        "UPDATE transactions SET counterparty = 'Kraken' WHERE id = 'xw'",
        [],
    )
    .unwrap();
    conn
}

/// Wallet A's observed receipt of 0.5 BTC in `TXID_A`.
fn receipt(conn: &Connection) {
    let script = kassiber_wallets::config::bitcoin_address_script(ADDRESS_A).unwrap();
    let raw = json!({
        "txid": TXID_A,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "f".repeat(64), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script, "value": BTC / 2 / 1_000},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
        ]
    })
    .to_string();
    insert_tx(
        conn,
        "in-a",
        "w-a",
        TXID_A,
        true,
        RECEIVED,
        "inbound",
        BTC / 2,
        0,
        "deposit",
        &raw,
    );
    stamp(conn, "in-a", "w-a", TXID_A, BTC / 2, &raw);
}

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

fn d(out: &str, incoming: &str, reason: &str) -> Vec<(String, String, String)> {
    vec![(out.to_owned(), incoming.to_owned(), reason.to_owned())]
}

fn disposed(conn: &Connection) -> bool {
    !rows(
        conn,
        "SELECT entry_type, transaction_id, 0 FROM journal_entries
         WHERE entry_type = 'disposal' AND transaction_id = 'xw'",
    )
    .is_empty()
}

/// A generic import (`custom`) and a CoinTracking migration wallet bound to
/// Kraken link by amount and time, and by the txid the row names.
#[test]
fn a_bound_wallet_s_withdrawal_links_like_the_platform_s() {
    for kind in ["custom", "cointracking", "blockpit"] {
        let conn = book(kind, json!({"platform": "kraken"}), None);
        receipt(&conn);
        run_journals(&conn);
        assert_eq!(
            decisions(&conn),
            d("xw", "in-a", "exchange_amount_time_unique"),
            "{kind}"
        );
        assert!(!disposed(&conn));
    }
    let conn = book("custom", json!({"platform": "kraken"}), Some(TXID_A));
    receipt(&conn);
    run_journals(&conn);
    assert_eq!(decisions(&conn), d("xw", "in-a", "exchange_txid_exact"));
}

/// Without the binding, a counterparty or column naming the platform does
/// not make the wallet one: the withdrawal stays a presumed disposal. A
/// binding naming no platform, or on a wallet kind that cannot take one,
/// is ignored.
#[test]
fn an_unbound_wallet_or_a_label_never_links() {
    for (kind, config) in [
        ("custom", json!({})),
        ("custom", json!({"platform": "kraken pro"})),
        ("ledgerlive", json!({"platform": "kraken"})),
        ("cointracking", json!({})),
    ] {
        let conn = book(kind, config.clone(), None);
        receipt(&conn);
        run_journals(&conn);
        assert!(decisions(&conn).is_empty(), "{kind} {config}");
        assert!(disposed(&conn), "{kind} {config}");
    }
}

/// A bound wallet's withdrawal and a file-imported receipt naming its txid
/// (a recorded counterpart) link too.
#[test]
fn a_bound_wallet_links_to_a_recorded_counterpart() {
    let conn = book("custom", json!({"platform": "bitstamp"}), None);
    insert_wallet(
        &conn,
        "w-f",
        "Ledger F",
        "ledgerlive",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "fa",
        "w-f",
        TXID_A,
        true,
        RECEIVED,
        "inbound",
        BTC / 2,
        0,
        "deposit",
        "{}",
    );
    run_journals(&conn);
    assert_eq!(
        decisions(&conn),
        d("xw", "fa", "exchange_recorded_counterpart")
    );
}
