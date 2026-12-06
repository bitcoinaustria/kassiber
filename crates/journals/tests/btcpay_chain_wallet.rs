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

/// The ids the loader's row-bound BTCPay sync provenance names.
fn proven(conn: &Connection) -> Vec<String> {
    conn.execute_batch("BEGIN").unwrap();
    let profile = kassiber_custody::codec::from_json(&json!({
        "id": "p", "workspace_id": "w", "label": "Main", "fiat_currency": "EUR",
        "tax_country": "generic", "tax_long_term_days": 365, "gains_algorithm": "FIFO",
        "require_coarse_review": 0, "bitcoin_rail_carrying_value": 1,
        "cost_basis_pool_scope": "global", "journal_input_version": 1,
    }))
    .unwrap();
    let loaded =
        kassiber_journals::loader::load_read_snapshot(conn, profile, "2026-11-30T12:15:31Z")
            .unwrap();
    conn.execute_batch("ROLLBACK").unwrap();
    let mut ids: Vec<String> = loaded
        .custody()
        .bark_sync_provenance
        .iter()
        .flatten()
        .map(|record| {
            record
                .get("transaction_id")
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    ids.sort();
    ids
}

/// The loader proves only a row the BTCPay sync stamped: in a BTCPay
/// on-chain wallet source, outside every file import batch, its raw object
/// only the wallet-history fields and the marker, naming its typed txid.
#[test]
fn the_loader_proves_only_rows_the_btcpay_sync_stamped() {
    let conn = open_book();
    batch_sweep(&conn, true);
    assert_eq!(proven(&conn), vec!["send".to_owned()]);
    let raw = |extra: Value| {
        let mut raw: Value =
            serde_json::from_str(&btcpay_raw(TXID_FUND, "1", "2026-01-02T10:00:00Z", true))
                .unwrap();
        for (key, value) in extra.as_object().unwrap() {
            raw[key] = value.clone();
        }
        raw.to_string()
    };
    let set_fund = |raw: String| {
        conn.execute(
            "UPDATE transactions SET raw_json = ? WHERE id = 'fund'",
            [raw],
        )
        .unwrap();
    };
    // A stamped receipt is proven too.
    set_fund(raw(json!({})));
    assert_eq!(proven(&conn), vec!["fund".to_owned(), "send".to_owned()]);
    // Any other field, another marker or another txid: not the sync's row.
    for extra in [
        json!({"note": "x"}),
        json!({"_kassiber_provenance": {"import_source": "btcpay", "x": 1}}),
        json!({"_kassiber_provenance": {"import_source": "btcpay-bark"}}),
        json!({"TransactionId": TXID_SWEEP}),
        json!({"Currency": "LBTC"}),
    ] {
        set_fund(raw(extra.clone()));
        assert_eq!(proven(&conn), vec!["send".to_owned()], "{extra}");
    }
    // A row a file import created (or touched) is never the sync's.
    conn.execute_batch(
        "INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at)
           VALUES('b','w','p','w-pay','btcpay_json','2026-11-01T00:00:00Z');
         INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('b','send');",
    )
    .unwrap();
    assert_eq!(proven(&conn), Vec::<String>::new());
    conn.execute("DELETE FROM import_batch_transactions", [])
        .unwrap();
    // Neither is a row of a Bark wallet, a payment ledger or another kind.
    for config in [
        json!({"sync_source": "btcpay", "payment_method_id": "BTC-ARK", "store_id": "shop"}),
        json!({"sync_source": "btcpay", "payment_method_id": "BTC-CHAIN", "store_id": "shop",
               "source_mode": "payments"}),
        json!({"sync_source": "btcpay", "payment_method_id": "BTC-CHAIN"}),
        json!({"payment_method_id": "BTC-CHAIN", "store_id": "shop"}),
    ] {
        conn.execute(
            "UPDATE wallets SET config_json = ? WHERE id = 'w-pay'",
            [config.to_string()],
        )
        .unwrap();
        assert_eq!(proven(&conn), Vec::<String>::new(), "{config}");
    }
}

/// (entry type, transaction, msat) of the moves and anything else booked
/// for the BTCPay rows and their counterparts.
fn booked(conn: &Connection) -> Vec<(String, String, i64)> {
    entries(conn)
}

/// A sweep the sync stamped, to one own wallet: 0.5 BTC to A, change back
/// to BTCPay, a third party paid `foreign` sat, its fee stated or not.
fn single_sweep(conn: &Connection, fee_stated: bool, foreign: i64) {
    seed_wallets(conn);
    let mut outputs = vec![
        (script(ADDRESS_A), 50_000_000),
        (BTCPAY_CHANGE.to_owned(), 4_000_000),
    ];
    if foreign > 0 {
        outputs.push((FOREIGN_SCRIPT.to_owned(), foreign));
    }
    let refs: Vec<(&str, i64)> = outputs.iter().map(|(s, v)| (s.as_str(), *v)).collect();
    let graph = sweep_graph(54_000_000 + foreign + FEE, &refs);
    let fee = if fee_stated { FEE * 1000 } else { 0 };
    btcpay_send(conn, (50_000_000 + foreign + FEE) * 1000, fee, true);
    receipt(conn, "in-a", "w-a", 50_000_000, &graph);
}

/// The owner's manual batch sweep: the sync's stamp proves the row, the
/// receipts' graph the fee; it books as a move split across A and B and
/// the miner fee once, never a disposal.
#[test]
fn a_synced_batch_sweep_moves_to_both_wallets_with_its_fee() {
    let conn = open_book();
    batch_sweep(&conn, true);
    run_journals(&conn);
    assert_eq!(held(&conn), Vec::<(String, String)>::new());
    let booked = booked(&conn);
    assert!(
        booked
            .iter()
            .all(|e| e.0 != "disposal" && e.0 != "acquisition"),
        "{booked:?}"
    );
    let get = |kind: &str| -> Vec<(String, i64)> {
        booked
            .iter()
            .filter(|e| e.0 == kind)
            .map(|e| (e.1.clone(), e.2))
            .collect()
    };
    assert_eq!(
        get("transfer_in"),
        vec![("in-a".to_owned(), BTC / 2), ("in-b".to_owned(), BTC / 4)]
    );
    assert_eq!(get("transfer_fee"), vec![("send".to_owned(), FEE * 1000)]);
}

/// A manual sweep to one own wallet, and a payout whose fee BTCPay knew:
/// each books as one move with the 418 sat fee.
#[test]
fn a_synced_sweep_or_payout_to_one_wallet_moves_with_its_fee() {
    for fee_stated in [false, true] {
        let conn = open_book();
        single_sweep(&conn, fee_stated, 0);
        run_journals(&conn);
        assert_eq!(held(&conn), Vec::<(String, String)>::new(), "{fee_stated}");
        let booked = booked(&conn);
        assert!(
            booked.contains(&("transfer_in".to_owned(), "in-a".to_owned(), BTC / 2))
                && booked.contains(&("transfer_fee".to_owned(), "send".to_owned(), FEE * 1000))
                && booked
                    .iter()
                    .all(|e| e.0 != "disposal" && e.0 != "acquisition"),
            "{fee_stated}: {booked:?}"
        );
    }
}

/// A sweep that also paid a third party is not exactly the owned outputs
/// and the fee: held, never a move or a disposal.
#[test]
fn a_synced_sweep_paying_someone_else_too_is_held() {
    let conn = open_book();
    single_sweep(&conn, false, 10_000_000);
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![(
            "send".to_owned(),
            "recorded_transfer_authority_conflict".to_owned()
        )]
    );
    assert!(booked(&conn).iter().all(|e| e.0 != "disposal"));
}

/// A row a file import wrote, even one carrying the sync's marker, has no
/// sync provenance: never linked, still held.
#[test]
fn a_file_imported_row_claiming_btcpay_is_not_linked() {
    let conn = open_book();
    batch_sweep(&conn, true);
    conn.execute_batch(
        "INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at)
           VALUES('b','w','p','w-pay','btcpay_json','2026-11-01T00:00:00Z');
         INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('b','send');",
    )
    .unwrap();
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
}

/// Funding BTCPay from own wallet A: A's observed send moved everything it
/// sent out of the book into BTCPay's receipt, which books as a move with
/// A's fee.
#[test]
fn a_synced_receipt_from_an_owned_send_moves() {
    let conn = open_book();
    seed_wallets(&conn);
    let script_a = script(ADDRESS_A);
    let funding = json!({
        "txid": "33".repeat(32),
        "status": {"confirmed": true, "block_height": 830000},
        "vin": [{"txid": "bb".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 60_010_000}}],
        "vout": [{"scriptpubkey": script_a, "value": 60_000_000}],
    })
    .to_string();
    let txid_funding = "33".repeat(32);
    insert_tx(
        &conn,
        "a-funding",
        "w-a",
        &txid_funding,
        true,
        "2026-01-03T10:00:00Z",
        "inbound",
        60_000_000_000,
        0,
        "deposit",
        &funding,
    );
    stamp(
        &conn,
        "a-funding",
        "w-a",
        &txid_funding,
        60_000_000_000,
        &funding,
    );
    let send = json!({
        "txid": TXID_SWEEP,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": txid_funding, "vout": 0,
                 "prevout": {"scriptpubkey": script_a, "value": 60_000_000}}],
        "vout": [{"scriptpubkey": BTCPAY_CHANGE, "value": 50_000_000},
                 {"scriptpubkey": script_a, "value": 10_000_000 - FEE}],
    })
    .to_string();
    insert_tx(
        &conn,
        "a-send",
        "w-a",
        TXID_SWEEP,
        true,
        "2026-02-01T10:00:00Z",
        "outbound",
        BTC / 2,
        FEE * 1000,
        "withdrawal",
        &send,
    );
    stamp_observed(
        &conn,
        "a-send",
        "w-a",
        TXID_SWEEP,
        "outbound",
        BTC / 2,
        FEE * 1000,
        &send,
    );
    insert_tx(
        &conn,
        "pay-in",
        "w-pay",
        TXID_SWEEP,
        true,
        "2026-02-01T10:30:00Z",
        "inbound",
        BTC / 2,
        0,
        "deposit",
        &btcpay_raw(TXID_SWEEP, "0.5", "2026-02-01T10:30:00Z", true),
    );
    run_journals(&conn);
    assert_eq!(held(&conn), Vec::<(String, String)>::new());
    let booked = booked(&conn);
    assert!(
        booked.contains(&("transfer_in".to_owned(), "pay-in".to_owned(), BTC / 2))
            && booked.contains(&("transfer_fee".to_owned(), "a-send".to_owned(), FEE * 1000)),
        "{booked:?}"
    );
}
