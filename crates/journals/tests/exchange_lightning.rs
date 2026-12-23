//! Exchange Lightning payouts and deposits linked to the owner's Lightning
//! wallet by their settled payment hash, through SQLite and journal
//! processing (docs/reference/custody-resolution.md#exchange-lightning-payments):
//! one platform row and one owned Lightning row naming the hash, in opposite
//! directions for exactly one principal, book a transfer; several hold; a
//! hash only generic imports report (whatever source label the file gives
//! it), or a principal that differs, leaves the rows as before. Native HTLC
//! proofs reserve their rows before an amount-and-time match.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_custody::evidence;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const OTHER_HASH: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const SAT: i64 = 1_000;
const PAID: &str = "2026-02-01T10:00:00Z";
const SETTLED: &str = "2026-02-01T10:00:02Z";

/// A Strike wallet that bought 1.001 BTC, and the owner's Phoenix wallet.
fn book() -> Connection {
    let conn = open_book();
    insert_wallet(
        &conn,
        "w-x",
        "Strike",
        "strike",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_wallet(&conn, "w-ph", "Phoenix", "phoenix", json!({}));
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC + BTC / 1000,
        0,
        "buy",
        r#"{"_strike_lightning": false}"#,
    );
    conn
}

fn hashed(conn: &Connection, id: &str, hash: &str, source: &str) {
    conn.execute(
        "UPDATE transactions SET payment_hash = ?, payment_hash_source = ? WHERE id = ?",
        params![hash, source, id],
    )
    .unwrap();
}

/// The row came from a file import of `format`, as the importer records it.
fn imported(conn: &Connection, id: &str, format: &str) {
    conn.execute(
        "INSERT OR IGNORE INTO import_batches(id,workspace_id,profile_id,source_format,imported_at) VALUES(?1,'w','p',?2,'2026-11-30T12:00:00Z')",
        params![format!("batch-{format}"), format],
    )
    .unwrap();
    conn.execute(
        "DELETE FROM import_batch_transactions WHERE transaction_id = ?",
        [id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES(?,?)",
        params![format!("batch-{format}"), id],
    )
    .unwrap();
}

/// Store `id` as the current Phoenix importer does (#894): the wallet debit,
/// fee included, marked fee-inclusive. A send stored with its fee on top is
/// an earlier build's and is held for a re-import (`fee_reading_needs_reimport`).
fn fee_inclusive(conn: &Connection, id: &str) {
    conn.execute(
        "UPDATE transactions SET amount = amount + fee, amount_includes_fee = 1 WHERE id = ?",
        [id],
    )
    .unwrap();
}

/// A Lightning row of `wallet` naming `hash` with its `source`.
#[allow(clippy::too_many_arguments)]
fn lightning(
    conn: &Connection,
    id: &str,
    wallet: &str,
    at: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    kind: &str,
    raw: &str,
    hash: &str,
    source: &str,
) {
    insert_tx(
        conn,
        id,
        wallet,
        &format!("{wallet}:{id}"),
        false,
        at,
        direction,
        amount_msat,
        fee_msat,
        kind,
        raw,
    );
    hashed(conn, id, hash, source);
}

/// A Strike Lightning withdrawal of `amount_msat`, Strike's fee apart.
fn strike_withdrawal(conn: &Connection, id: &str, amount_msat: i64, hash: &str, source: &str) {
    lightning(
        conn,
        id,
        "w-x",
        PAID,
        "outbound",
        amount_msat,
        100 * SAT,
        "withdrawal",
        r#"{"_strike_lightning": true}"#,
        hash,
        source,
    );
    // Strike's importer writes `importer`; anything else came from a
    // generic file.
    imported(
        conn,
        id,
        if source == "importer" {
            "strike_csv"
        } else {
            "generic_ledger"
        },
    );
}

/// A Phoenix receipt of `amount_msat`.
fn phoenix_receipt(conn: &Connection, id: &str, wallet: &str, amount_msat: i64, hash: &str) {
    lightning(
        conn,
        id,
        wallet,
        SETTLED,
        "inbound",
        amount_msat,
        0,
        "lightning_received",
        r#"{"type": "lightning_received"}"#,
        hash,
        "importer",
    );
    imported(conn, id, "phoenix_csv");
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
}

/// Disposal, transfer and acquisition entries, the platform buy aside.
fn entries(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'acquisition')
           AND transaction_id NOT IN ('buy', 'fund')
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    )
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

fn e(kind: &str, id: &str, quantity: i64) -> (String, String, i64) {
    (kind.to_owned(), id.to_owned(), quantity)
}

fn linked(out: &str, incoming: &str) -> Vec<(String, String, String)> {
    vec![(
        out.to_owned(),
        incoming.to_owned(),
        "exchange_lightning_hash".to_owned(),
    )]
}

/// The withdrawal books as a disposal of its amount and fee.
fn disposed(id: &str, amount_msat: i64) -> Vec<(String, String, i64)> {
    vec![e("disposal", id, amount_msat + 100 * SAT)]
}

/// Strike pays the owner's Phoenix invoice: Strike's fee stays a fee, the
/// rest moves to Phoenix with its basis.
#[test]
fn strike_lightning_withdrawal_to_phoenix_books_a_transfer() {
    let conn = book();
    strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("w1", "ph-in"));
    assert_eq!(
        entries(&conn),
        vec![
            e("transfer_fee", "w1", 100 * SAT),
            e("transfer_in", "ph-in", BTC / 200),
            e("transfer_out", "w1", BTC / 200 + 100 * SAT),
        ]
    );
}

/// The owner's Phoenix wallet pays Strike's deposit invoice: the routing fee
/// stays Phoenix's fee, the principal moves to Strike.
#[test]
fn phoenix_payment_to_a_strike_deposit_books_a_transfer() {
    let conn = book();
    lightning(
        &conn,
        "fund",
        "w-ph",
        "2026-01-05T10:00:00Z",
        "inbound",
        BTC / 100,
        0,
        "lightning_received",
        "{}",
        OTHER_HASH,
        "importer",
    );
    lightning(
        &conn,
        "ph-out",
        "w-ph",
        PAID,
        "outbound",
        BTC / 200,
        3 * SAT,
        "lightning_sent",
        "{}",
        HASH,
        "importer",
    );
    lightning(
        &conn,
        "dep",
        "w-x",
        SETTLED,
        "inbound",
        BTC / 200,
        0,
        "deposit",
        r#"{"_strike_lightning": true}"#,
        HASH,
        "importer",
    );
    for (id, format) in [
        ("fund", "phoenix_csv"),
        ("ph-out", "phoenix_csv"),
        ("dep", "strike_csv"),
    ] {
        imported(&conn, id, format);
    }
    fee_inclusive(&conn, "ph-out");
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("ph-out", "dep"));
    assert_eq!(
        entries(&conn),
        vec![
            e("transfer_fee", "ph-out", 3 * SAT),
            e("transfer_in", "dep", BTC / 200),
            e("transfer_out", "ph-out", BTC / 200 + 3 * SAT),
        ]
    );
}

/// Every owned Lightning wallet adapter counts: a stamped LND invoice, a
/// BTCPay Lightning ledger payment and a Bark Lightning receipt the BTCPay
/// sync wrote into its synced wallet.
#[test]
fn every_lightning_wallet_adapter_receives_a_platform_payout() {
    for adapter in ["lnd", "btcpay", "btcpay_bark"] {
        let conn = book();
        strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
        match adapter {
            "lnd" => {
                insert_wallet(&conn, "w-own", "Own", "lnd", json!({}));
                lightning(
                    &conn,
                    "own-in",
                    "w-own",
                    SETTLED,
                    "inbound",
                    BTC / 200,
                    0,
                    "lnd_invoice",
                    LND_RAW,
                    HASH,
                    "lnd",
                );
            }
            "btcpay" => ledger_payment(&conn, "own-in", "inbound", BTC / 200, HASH, true),
            _ => bark_lightning(&conn, "own-in", "inbound", BTC / 200, 0, HASH),
        }
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{adapter}: {:?}", held(&conn));
        assert_eq!(decisions(&conn), linked("w1", "own-in"), "{adapter}");
    }
}

/// A Kraken or Binance row naming a payment hash (no importer writes one
/// yet, so it counts as self-reported) links with an adapter's receipt.
#[test]
fn a_lightning_marked_exchange_row_with_a_hash_links() {
    for kind in ["kraken", "binance"] {
        let conn = book();
        insert_wallet(&conn, "w-k", "Exchange", kind, json!({}));
        insert_tx(
            &conn,
            "kbuy",
            "w-k",
            "k:buy",
            false,
            "2026-01-02T10:00:00Z",
            "inbound",
            BTC,
            0,
            "buy",
            "{}",
        );
        lightning(
            &conn,
            "k1",
            "w-k",
            PAID,
            "outbound",
            BTC / 200,
            0,
            "withdrawal",
            r#"{"normalized_network": "lightning"}"#,
            HASH,
            "importer",
        );
        phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{kind}: {:?}", held(&conn));
        assert_eq!(decisions(&conn), linked("k1", "ph-in"), "{kind}");
    }
}

/// The hash names a third row beside the payout and its one owned receipt
/// (an observed wallet's row reporting it): the pair is held, not linked.
#[test]
fn a_hash_naming_a_third_row_holds_the_pair() {
    let conn = book();
    insert_wallet(&conn, "w-c", "Cold", "address", json!({}));
    strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    lightning(
        &conn,
        "third",
        "w-c",
        SETTLED,
        "inbound",
        BTC / 200,
        0,
        "deposit",
        "{}",
        HASH,
        "boltz",
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert_eq!(
        held(&conn)
            .into_iter()
            .filter(|h| h.0 != "third")
            .collect::<Vec<_>>(),
        vec![
            ("ph-in".into(), "transfer_pair_dependency_blocked".into(), 0),
            ("w1".into(), "exchange_lightning_hash_ambiguous".into(), 0),
        ]
    );
}

/// The hash in two of the owner's Phoenix wallets: the withdrawal names
/// both and each receipt waits on it; nothing is disposed of or linked.
#[test]
fn two_owned_receipts_of_one_hash_hold_the_withdrawal() {
    let conn = book();
    insert_wallet(&conn, "w-ph2", "Phoenix 2", "phoenix", json!({}));
    strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
    phoenix_receipt(&conn, "ph-a", "w-ph", BTC / 200, HASH);
    phoenix_receipt(&conn, "ph-b", "w-ph2", BTC / 200, HASH);
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![
            ("ph-a".into(), "transfer_pair_dependency_blocked".into(), 0),
            ("ph-b".into(), "transfer_pair_dependency_blocked".into(), 0),
            ("w1".into(), "exchange_lightning_hash_ambiguous".into(), 0),
        ]
    );
    let detail: String = conn
        .query_row(
            "SELECT detail_json FROM journal_quarantines WHERE transaction_id = 'w1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
    assert_eq!(detail["candidate_transaction_ids"], json!(["ph-a", "ph-b"]));
    assert_eq!(detail["matched_by"], "payment_hash");
    assert!(decisions(&conn).is_empty());
}

/// A named variant and the rows it adds to the book.
type Case = (&'static str, fn(&Connection));

/// Rows that are not one exact payment between the platform and the owner
/// stay as before: a principal one satoshi short, the same direction, a
/// hash only generic imports report on both sides, another wallet's hash,
/// a platform deposit with a fee of its own, a row the owner classified, and
/// generic files claiming the `importer` or `btcpay` source.
#[test]
fn inexact_or_self_reported_hashes_stay_a_disposal() {
    let cases: [Case; 8] = [
        ("short", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "importer");
            phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200 - SAT, HASH);
        }),
        ("same direction", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "importer");
            phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200, HASH);
            conn.execute(
                "UPDATE transactions SET direction = 'outbound' WHERE id = 'ph-in'",
                [],
            )
            .unwrap();
        }),
        ("self-reported", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "generic_ledger");
            phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200, HASH);
            hashed(conn, "ph-in", HASH, "generic_ledger");
            imported(conn, "ph-in", "generic_ledger");
        }),
        ("generic files claiming importer", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "importer");
            phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200, HASH);
            imported(conn, "w1", "generic_ledger");
            imported(conn, "ph-in", "json");
        }),
        ("other hash", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "importer");
            phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200, OTHER_HASH);
        }),
        ("deposit fee", |conn| {
            lightning(
                conn,
                "ph-out",
                "w-ph",
                PAID,
                "outbound",
                BTC / 200,
                3 * SAT,
                "lightning_sent",
                "{}",
                HASH,
                "importer",
            );
            lightning(
                conn,
                "dep",
                "w-x",
                SETTLED,
                "inbound",
                BTC / 200,
                SAT,
                "deposit",
                r#"{"_strike_lightning": true}"#,
                HASH,
                "importer",
            );
            imported(conn, "ph-out", "phoenix_csv");
            fee_inclusive(conn, "ph-out");
            imported(conn, "dep", "strike_csv");
        }),
        ("generic file claiming btcpay", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "generic_ledger");
            insert_wallet(
                conn,
                "w-pay",
                "Shop",
                "custom",
                json!({"sync_source": "btcpay"}),
            );
            lightning(
                conn,
                "pay-in",
                "w-pay",
                SETTLED,
                "inbound",
                BTC / 200,
                0,
                "deposit",
                "{}",
                HASH,
                "btcpay",
            );
            imported(conn, "pay-in", "csv");
        }),
        ("classified", |conn| {
            strike_withdrawal(conn, "w1", BTC / 200, HASH, "importer");
            phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200, HASH);
            conn.execute(
                "UPDATE transactions SET kind_override = 'gift' WHERE id = 'w1'",
                [],
            )
            .unwrap();
        }),
    ];
    for (case, setup) in cases {
        let conn = book();
        conn.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,created_at) VALUES('fund','w','p','w-ph','fund','fp-fund','2026-01-05T10:00:00Z','2026-01-05T10:00:00Z','inbound','BTC',1000000000,0,0,'EUR',50000,500,'manual','50000','500.00000000','lightning_received','{}','2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        setup(&conn);
        run_journals(&conn);
        assert!(
            !decisions(&conn)
                .iter()
                .any(|d| d.2 == "exchange_lightning_hash"),
            "{case}"
        );
        assert!(
            !held(&conn)
                .iter()
                .any(|h| h.1 == "exchange_lightning_hash_ambiguous"),
            "{case}: {:?}",
            held(&conn)
        );
        if !matches!(case, "classified" | "deposit fee") {
            assert!(
                entries(&conn).contains(&disposed("w1", BTC / 200)[0]),
                "{case}: {:?}",
                entries(&conn)
            );
        }
    }
}

/// One generic import's self-reported hash still links with a wallet
/// adapter's hash on the other side.
#[test]
fn a_self_reported_hash_links_with_an_adapter_hash() {
    let conn = book();
    strike_withdrawal(&conn, "w1", BTC / 200, HASH, "generic_ledger");
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert_eq!(decisions(&conn), linked("w1", "ph-in"));
}

/// The linked pair's journals, decisions and lineage ids never carry the
/// payment hash: lineage reaches AI providers.
#[test]
fn no_journal_table_stores_the_payment_hash() {
    let conn = book();
    strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert_eq!(decisions(&conn), linked("w1", "ph-in"));
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'journal%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for table in tables {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..columns {
                if let Ok(Some(text)) = row.get::<_, Option<String>>(i) {
                    assert!(
                        !text.contains(HASH),
                        "{table} stores the payment hash: {text}"
                    );
                }
            }
        }
    }
}

/// Through the real importers: a generic JSON file may label its hash
/// `importer`, but only Phoenix's own CSV import makes its hash an
/// adapter's, so two generic files never link and one links with Phoenix.
#[test]
fn a_generic_file_claiming_importer_is_self_reported() {
    let scratch = Scratch::new("lightning-generic");
    let generic = |conn: &Connection, wallet: &str, name: &str, record: serde_json::Value| {
        let path = scratch.path().join(name);
        std::fs::write(&path, json!([record]).to_string()).unwrap();
        file_import(
            conn,
            wallet,
            &path,
            kassiber_wallets::file_import::Format::Json,
        );
    };
    let withdrawal = json!({
        "id": "strike:w1", "occurred_at": PAID, "confirmed_at": PAID,
        "direction": "outbound", "asset": "BTC", "amount": "0.005", "fee": "0.000001",
        "kind": "withdrawal", "fiat_currency": "EUR", "fiat_rate": "50000",
        "payment_hash": HASH, "payment_hash_source": "importer", "raw_json": {},
    });
    let receipt = json!({
        "id": "phoenix:in", "occurred_at": SETTLED, "confirmed_at": SETTLED,
        "direction": "inbound", "asset": "BTC", "amount": "0.005", "fee": "0",
        "kind": "lightning_received", "fiat_currency": "EUR", "fiat_rate": "50000",
        "payment_hash": HASH, "payment_hash_source": "importer", "raw_json": {},
    });
    let hash_links = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM journal_custody_decisions WHERE reason = 'exchange_lightning_hash'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    // Both sides generic: no link, the withdrawal stays a disposal.
    let conn = book();
    generic(&conn, "Strike", "w.json", withdrawal.clone());
    generic(&conn, "Phoenix", "r.json", receipt);
    run_journals(&conn);
    assert_eq!(hash_links(&conn), 0);
    // The receipt from Phoenix's own export: one self-reported side links.
    let conn = book();
    generic(&conn, "Strike", "w.json", withdrawal);
    let csv = scratch.path().join("phoenix.csv");
    std::fs::write(
        &csv,
        format!("date,id,type,amount_msat,mining_fee_sat,service_fee_msat,payment_hash\n{SETTLED},in,lightning_received,500000000,0,0,{HASH}\n"),
    )
    .unwrap();
    file_import(
        &conn,
        "Phoenix",
        &csv,
        kassiber_wallets::file_import::Format::Phoenix,
    );
    run_journals(&conn);
    assert_eq!(hash_links(&conn), 1);
}

/// A generic file that matches an adapter's row (same id, direction, asset
/// and amount) may fill the hash it lacked, but the label it gives that hash
/// is stored as the file's own report: neither a Strike CSV row nor a
/// BTCPay-synced row lends it adapter authority, so with a generic
/// counterpart nothing links.
#[test]
fn a_hash_a_generic_file_fills_onto_an_adapter_row_stays_self_reported() {
    let scratch = Scratch::new("lightning-fill");
    let generic = |conn: &Connection, wallet: &str, name: &str, record: serde_json::Value| {
        let path = scratch.path().join(name);
        std::fs::write(&path, json!([record]).to_string()).unwrap();
        file_import(
            conn,
            wallet,
            &path,
            kassiber_wallets::file_import::Format::Json,
        );
    };
    let row = |id: &str, at: &str, direction: &str, kind: &str, source: &str| {
        json!({
            "id": id, "occurred_at": at, "confirmed_at": at, "direction": direction,
            "asset": "BTC", "amount": "0.005", "fee": "0", "kind": kind,
            "fiat_currency": "EUR", "fiat_rate": "50000",
            "payment_hash": HASH, "payment_hash_source": source, "raw_json": {},
        })
    };
    let hash_links = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM journal_custody_decisions WHERE reason = 'exchange_lightning_hash'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let filled = |conn: &Connection, id: &str| -> (String, String) {
        conn.query_row(
            "SELECT payment_hash, payment_hash_source FROM transactions WHERE id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    // A Strike CSV withdrawal without a hash; a generic file fills it with
    // `importer`, and a generic receipt in Phoenix names the same hash.
    let conn = book();
    insert_tx(
        &conn,
        "w1",
        "w-x",
        "strike:w1",
        false,
        PAID,
        "outbound",
        BTC / 200,
        0,
        "withdrawal",
        r#"{"_strike_lightning": true}"#,
    );
    imported(&conn, "w1", "strike_csv");
    generic(
        &conn,
        "Strike",
        "fill.json",
        row("strike:w1", PAID, "outbound", "withdrawal", "importer"),
    );
    assert_eq!(
        filled(&conn, "w1"),
        (HASH.to_owned(), "generic_ledger".to_owned())
    );
    generic(
        &conn,
        "Phoenix",
        "in.json",
        row(
            "phoenix:in",
            SETTLED,
            "inbound",
            "lightning_received",
            "importer",
        ),
    );
    run_journals(&conn);
    assert_eq!(hash_links(&conn), 0);
    // A BTCPay-synced payment without a hash; a generic file fills it with
    // `btcpay`, and a generic Strike withdrawal names the same hash.
    let conn = book();
    insert_wallet(
        &conn,
        "w-pay",
        "Shop",
        "custom",
        json!({"sync_source": "btcpay"}),
    );
    insert_tx(
        &conn,
        "pay-in",
        "w-pay",
        "btcpay:shop:pay",
        false,
        SETTLED,
        "inbound",
        BTC / 200,
        0,
        "deposit",
        "{}",
    );
    generic(
        &conn,
        "Shop",
        "fill.json",
        row("btcpay:shop:pay", SETTLED, "inbound", "deposit", "btcpay"),
    );
    assert_eq!(
        filled(&conn, "pay-in"),
        (HASH.to_owned(), "generic_ledger".to_owned())
    );
    generic(
        &conn,
        "Strike",
        "out.json",
        row("strike:out", PAID, "outbound", "withdrawal", "importer"),
    );
    run_journals(&conn);
    assert_eq!(hash_links(&conn), 0);
}

fn file_import(
    conn: &Connection,
    wallet: &str,
    path: &std::path::Path,
    format: kassiber_wallets::file_import::Format,
) {
    kassiber_wallets::file_import::execute(
        conn,
        kassiber_wallets::file_import::Request {
            profile_id: "p".into(),
            wallet: wallet.into(),
            file: path.to_string_lossy().into_owned(),
            format,
            mode: None,
            companion: None,
            timezone: None,
            changed_rows: None,
            // A generic file states its sends' fees on top.
            amount_includes_fee: matches!(
                format,
                kassiber_wallets::file_import::Format::Csv
                    | kassiber_wallets::file_import::Format::Json
            )
            .then_some(false),
        },
        None,
    )
    .unwrap();
}

/// The owner's observed wallet A claims a reverse swap's HTLC (bitcoinrpc
/// attested) that the owner's LND node paid, and a Strike withdrawal without
/// a txid sends exactly the claimed amount in the same window: the native
/// hash proof keeps the claim, and the withdrawal stays a disposal.
#[test]
fn a_native_htlc_claim_outranks_an_amount_time_match() {
    let conn = book();
    let mut config = json!({"chain": "bitcoin", "network": "main"});
    config["addresses"] = json!([ADDRESS_A]);
    insert_wallet(&conn, "w-a", "Wallet A", "address", config);
    insert_wallet(&conn, "w-ln", "LND", "lnd", json!({}));
    let lnd = r#"{"chain": "lightning", "network": "main", "_kassiber_provenance": {"import_source": "lnd"}}"#;
    lightning(
        &conn,
        "fund",
        "w-ln",
        "2026-01-05T10:00:00Z",
        "inbound",
        BTC / 100,
        0,
        "lnd_invoice",
        lnd,
        OTHER_HASH,
        "lnd",
    );
    let claimed = BTC / 200;
    lightning(
        &conn,
        "pay",
        "w-ln",
        PAID,
        "outbound",
        claimed + 1_000 * SAT,
        2 * SAT,
        "lnd_pay",
        lnd,
        HASH,
        "lnd",
    );
    let txid = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";
    let funding = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5";
    let script_a = kassiber_wallets::config::bitcoin_address_script(ADDRESS_A).unwrap();
    let raw = json!({
        "txid": txid,
        "observer": "bitcoinrpc",
        "status": {"confirmed": true, "block_height": 840000},
        "htlc_spend": {"version": 1, "role": "claim", "input_count": 1,
                       "funding_txid": funding, "funding_vout": 0, "payment_hash": HASH},
        "vin": [{"txid": funding, "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": claimed / SAT + 300}}],
        "vout": [{"scriptpubkey": script_a, "value": claimed / SAT}]
    })
    .to_string();
    insert_tx(
        &conn,
        "claim",
        "w-a",
        txid,
        true,
        "2026-02-01T10:05:00Z",
        "inbound",
        claimed,
        0,
        "deposit",
        &raw,
    );
    hashed(&conn, "claim", HASH, "chain_script_unique_outpoint");
    let row = json!({
        "wallet_id": "w-a", "external_id": txid, "direction": "inbound", "asset": "BTC",
        "amount": claimed, "fee": 0, "amount_includes_fee": false, "raw_json": raw,
    });
    conn.execute(
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES('claim','w','p','w-a',1,'[\"obs-1\"]','[\"bitcoinrpc\"]','bitcoin','main','test-rev',?,?,'exact','2026-11-30T12:00:00Z','2026-11-30T12:00:00Z')",
        params![
            evidence::graph_hash(&row["raw_json"]).unwrap().0,
            evidence::observed_hash(&row).unwrap().0
        ],
    )
    .unwrap();
    insert_tx(
        &conn,
        "w1",
        "w-x",
        "strike:w1",
        false,
        // A minute before the LND payment, so with the reservation gone the
        // amount-and-time pair would compile first and take the claim.
        "2026-02-01T09:59:00Z",
        "outbound",
        claimed,
        100 * SAT,
        "withdrawal",
        r#"{"_strike_lightning": false}"#,
    );
    run_journals(&conn);
    assert_eq!(
        decisions(&conn),
        vec![(
            "pay".to_owned(),
            "claim".to_owned(),
            "native_htlc_transition".to_owned()
        )]
    );
    assert!(entries(&conn).contains(&disposed("w1", claimed)[0]));
}

/// Opening a processed book whose Strike payout and Phoenix receipt share a
/// hash invalidates it once; the rebuild links them, and a book this build
/// processed stays current.
#[test]
fn upgrade_invalidates_a_processed_book_with_a_shared_hash_until_rebuilt() {
    use kassiber_envelope::s;
    use kassiber_pyjson::Value as Py;
    let seed = |conn: &Connection| {
        seed_scope(conn);
        insert_wallet(conn, "w-x", "Strike", "strike", json!({}));
        insert_wallet(conn, "w-ph", "Phoenix", "phoenix", json!({}));
        insert_tx(
            conn,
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
        strike_withdrawal(conn, "w1", BTC / 200, HASH, "importer");
        phoenix_receipt(conn, "ph-in", "w-ph", BTC / 200, HASH);
    };
    let open = |path: &std::path::Path| {
        kassiber_store::Book::open_migrating(path, kassiber_store::OpenOptions::default(), true)
            .unwrap()
    };
    let root = Scratch::new("lightning-upgrade");
    {
        let book = kassiber_store::Book::create(root.path(), None).unwrap();
        let conn = book.connection();
        seed(conn);
        conn.execute(
            "INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at)
             VALUES('old-sale','w','p','w-x','w1','disposal','2026-02-01T10:00:00Z','BTC',-500100000,'2026-11-12T00:00:00Z')",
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
        let status: (i64, i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM transactions WHERE excluded = 0), journal_input_version, last_processed_input_version FROM profiles WHERE id='p'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, (3, 1, 1));
        assert_eq!(readiness(conn).1, s("current"));
    }
    {
        let book = open(root.path());
        assert_eq!(
            readiness(book.connection()),
            (Py::Bool(false), s("not_processed"))
        );
        assert_eq!(
            audits(book.connection()),
            ["exchange-lightning-hash-v1", "own-lightning-hash-v1"]
        );
        run_journals(book.connection());
        assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
        assert_eq!(decisions(book.connection()), linked("w1", "ph-in"));
    }
    assert_eq!(
        readiness(open(root.path()).connection()),
        (Py::Bool(true), s("current"))
    );
}

// ---- Payments between the owner's own Lightning wallets ----------------------

const STORE: &str = "store-1";
const LND_RAW: &str = r#"{"chain": "lightning", "network": "main", "_kassiber_provenance": {"import_source": "lnd"}}"#;
const CLN_RAW: &str = r#"{"chain": "lightning", "network": "main", "_kassiber_provenance": {"import_source": "core-lightning"}}"#;

/// The owner's BTCPay store's Lightning payment ledger and the stored
/// provenance record of `id`, which only the BTCPay sync writes; `record`
/// false leaves the row without one (a file import of an earlier build
/// before import batches were recorded, claiming the sync's label).
fn ledger_payment(
    conn: &Connection,
    id: &str,
    direction: &str,
    amount_msat: i64,
    hash: &str,
    record: bool,
) {
    insert_wallet(
        conn,
        "w-pay",
        "Shop",
        "custom",
        json!({"sync_source": "btcpay", "backend": "shop", "store_id": STORE,
               "source_mode": "payments", "payment_method_ids": ["BTC-LN"],
               "chain": "bitcoin", "network": "main"}),
    );
    let record_type = if direction == "inbound" {
        "payment"
    } else {
        "payout"
    };
    let key = format!("btcpay:{STORE}:{record_type}:{id}");
    let raw = json!({
        "source": "btcpay_payment_ledger", "stable_key": key, "store_id": STORE,
        "payment_method_id": "BTC-LN", "record_type": record_type, "invoice_id": id,
    });
    insert_tx(
        conn,
        id,
        "w-pay",
        &key,
        false,
        SETTLED,
        direction,
        amount_msat,
        0,
        if direction == "inbound" {
            "deposit"
        } else {
            "withdrawal"
        },
        &raw.to_string(),
    );
    hashed(conn, id, hash, "btcpay");
    if record {
        conn.execute(
            "INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,payment_method_id,record_type,stable_key,invoice_id,status,occurred_at,asset,amount,payment_hash,created_at,updated_at) VALUES(?1,'w','p','shop',?2,'BTC-LN',?3,?4,?5,'Settled',?6,'BTC',?7,?8,?6,?6)",
            params![format!("rec-{id}"), STORE, record_type, key, id, SETTLED, amount_msat, hash],
        )
        .unwrap();
    }
}

/// The owner's Bark wallet: BTCPay's `BTC-ARK` rail of the store.
fn bark_wallet(conn: &Connection) {
    conn.execute(
        "INSERT OR IGNORE INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('w-bark','w','p','Bark','custom',?,'2026-01-01T00:00:00Z')",
        [json!({"sync_source": "btcpay", "backend": "shop", "store_id": STORE,
                "payment_method_id": "BTC-ARK", "chain": "bitcoin", "network": "main"})
        .to_string()],
    )
    .unwrap();
}

/// The owner's Bark wallet (BTCPay's `BTC-ARK` rail) and a Lightning send
/// or receipt as its sync stores it, with the sync's provenance stamp: the
/// principal, and a send's fee.
fn bark_lightning(
    conn: &Connection,
    id: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    hash: &str,
) {
    bark_wallet(conn);
    let (kind, signed) = if direction == "inbound" {
        ("lightning-receive", amount_msat)
    } else {
        ("lightning-send", -(amount_msat + fee_msat))
    };
    let raw = json!({
        "amount_msat": signed, "bark_payment_hash": hash, "bark_row_id": id,
        "fee_msat": fee_msat, "invoice_id": null, "kind": kind, "movement_id": null,
        "outpoint": null, "part": "principal", "source": "btcpay_bark_wallet",
        "store_id": STORE, "transaction_hash": null,
        "_kassiber_bark_sync": true,
    });
    insert_tx(
        conn,
        id,
        "w-bark",
        &format!("btcpay-bark:{STORE}:{id}"),
        false,
        if direction == "inbound" {
            SETTLED
        } else {
            PAID
        },
        direction,
        amount_msat,
        fee_msat,
        if direction == "inbound" {
            "deposit"
        } else {
            "withdrawal"
        },
        &raw.to_string(),
    );
    hashed(conn, id, hash, "btcpay_bark");
}

/// A row of the owner's Lightning node `wallet` (`lnd` or `coreln`), as its
/// adapter stamps it: an invoice received or a payment sent with its
/// routing fee.
fn node(
    conn: &Connection,
    id: &str,
    wallet: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    hash: &str,
) {
    let (lnd, kind) = (wallet == "w-lnd", direction == "inbound");
    lightning(
        conn,
        id,
        wallet,
        if kind { SETTLED } else { PAID },
        direction,
        amount_msat,
        fee_msat,
        match (lnd, kind) {
            (true, true) => "lnd_invoice",
            (true, false) => "lnd_pay",
            (false, true) => "cln_invoice",
            (false, false) => "cln_pay",
        },
        if lnd { LND_RAW } else { CLN_RAW },
        hash,
        if lnd { "lnd" } else { "core_lightning" },
    );
}

/// A Lightning row of a wallet kind no adapter imports (NWC), whose hash
/// counts as self-reported.
fn nwc(conn: &Connection, id: &str, wallet: &str, direction: &str, amount_msat: i64, fee: i64) {
    lightning(
        conn,
        id,
        wallet,
        if direction == "inbound" {
            SETTLED
        } else {
            PAID
        },
        direction,
        amount_msat,
        fee,
        if direction == "inbound" {
            "lightning_received"
        } else {
            "lightning_sent"
        },
        "{}",
        HASH,
        "generic_ledger",
    );
}

/// The owner's Lightning wallets on mainnet, each funded with 0.01 BTC by a
/// row that names no payment hash.
fn own_book() -> Connection {
    own_book_on(json!({"network": "main"}))
}

/// The owner's Lightning wallets with the node, Phoenix and NWC wallets'
/// `config`, each funded with 0.01 BTC by a row that names no payment hash.
fn own_book_on(config: serde_json::Value) -> Connection {
    let conn = open_book();
    insert_wallet(&conn, "w-cln", "Node", "coreln", config.clone());
    insert_wallet(&conn, "w-lnd", "LND", "lnd", config.clone());
    insert_wallet(&conn, "w-ph", "Phoenix", "phoenix", config.clone());
    insert_wallet(&conn, "w-nwc", "Alby", "nwc", config.clone());
    insert_wallet(&conn, "w-nwc2", "Alby 2", "nwc", config);
    bark_wallet(&conn);
    for wallet in ["w-bark", "w-cln", "w-lnd", "w-ph", "w-nwc", "w-nwc2"] {
        insert_tx(
            &conn,
            &format!("fund-{wallet}"),
            wallet,
            &format!("{wallet}:fund"),
            false,
            "2026-01-05T10:00:00Z",
            "inbound",
            BTC / 100,
            0,
            "deposit",
            "{}",
        );
    }
    conn
}

/// Disposal, transfer and acquisition entries, the funding rows aside.
fn own_entries(conn: &Connection) -> Vec<(String, String, i64)> {
    entries(conn)
        .into_iter()
        .filter(|entry| !entry.1.starts_with("fund-"))
        .collect()
}

/// The payer's principal moves, its routing fee stays its fee.
fn moved(out: &str, incoming: &str, fee_msat: i64) -> Vec<(String, String, i64)> {
    let mut moved = vec![
        e("transfer_in", incoming, BTC / 200),
        e("transfer_out", out, BTC / 200 + fee_msat),
    ];
    if fee_msat > 0 {
        moved.insert(0, e("transfer_fee", out, fee_msat));
    }
    moved
}

/// The owner's Bark wallet pays an invoice of the owner's Core Lightning
/// node, and the node pays one of Bark's: each payment moves the principal
/// between the two wallets, the payer's Lightning fee apart.
#[test]
fn bark_and_own_core_lightning_pay_each_other_as_transfers() {
    let conn = own_book();
    bark_lightning(&conn, "bark-out", "outbound", BTC / 200, 2 * SAT, HASH);
    node(&conn, "cln-in", "w-cln", "inbound", BTC / 200, 0, HASH);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("bark-out", "cln-in"));
    assert_eq!(own_entries(&conn), moved("bark-out", "cln-in", 2 * SAT));

    let conn = own_book();
    node(
        &conn,
        "cln-out",
        "w-cln",
        "outbound",
        BTC / 200,
        3 * SAT,
        HASH,
    );
    bark_lightning(&conn, "bark-in", "inbound", BTC / 200, 0, HASH);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("cln-out", "bark-in"));
    assert_eq!(own_entries(&conn), moved("cln-out", "bark-in", 3 * SAT));
}

/// The owner's LND node pays the owner's BTCPay store invoice that the
/// store's Lightning payment ledger records.
#[test]
fn own_lnd_paying_the_own_btcpay_ledger_invoice_is_a_transfer() {
    let conn = own_book();
    node(&conn, "lnd-out", "w-lnd", "outbound", BTC / 200, SAT, HASH);
    ledger_payment(&conn, "pay-in", "inbound", BTC / 200, HASH, true);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("lnd-out", "pay-in"));
    assert_eq!(own_entries(&conn), moved("lnd-out", "pay-in", SAT));
}

/// An NWC wallet's self-reported hash links with Phoenix's own export.
#[test]
fn own_nwc_paying_own_phoenix_is_a_transfer() {
    let conn = own_book();
    nwc(&conn, "nwc-out", "w-nwc", "outbound", BTC / 200, SAT);
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("nwc-out", "ph-in"));
    assert_eq!(own_entries(&conn), moved("nwc-out", "ph-in", SAT));
}

/// The hash names a third row of the owner's: Bark's send, the node's
/// receipt and a Phoenix receipt. The send is held as ambiguous, each
/// receipt waits on it, and nothing is disposed of or linked.
#[test]
fn an_own_payment_hash_on_three_rows_holds_them() {
    let conn = own_book();
    bark_lightning(&conn, "bark-out", "outbound", BTC / 200, 2 * SAT, HASH);
    node(&conn, "cln-in", "w-cln", "inbound", BTC / 200, 0, HASH);
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty());
    assert_eq!(
        held(&conn),
        vec![
            (
                "bark-out".into(),
                "exchange_lightning_hash_ambiguous".into(),
                0
            ),
            (
                "cln-in".into(),
                "transfer_pair_dependency_blocked".into(),
                0
            ),
            ("ph-in".into(), "transfer_pair_dependency_blocked".into(), 0),
        ]
    );
    assert!(own_entries(&conn)
        .iter()
        .all(|entry| entry.0 != "disposal" && entry.0 != "acquisition"));
}

/// Two of the owner's wallets whose network nothing names (no scope, raw
/// network or wallet config) in a book bound to no network: an unknown
/// network never matches a default, so the payment stays as before. Once
/// the book is bound, both wallets take its network and the payment links.
#[test]
fn own_payments_need_one_known_network() {
    let conn = own_book_on(json!({}));
    nwc(&conn, "nwc-out", "w-nwc", "outbound", BTC / 200, SAT);
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    assert!(own_entries(&conn).iter().any(|entry| entry.0 == "disposal"));

    conn.execute(
        "INSERT INTO book_network_bindings(profile_id,environment_id,environment,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env-main','main',NULL,'[]','[]','x','2026-01-01T00:00:00Z')",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("nwc-out", "ph-in"));
}

/// The recorded node rule pairs the LND payment with the Core Lightning
/// invoice first; Bark's equally exact receipt of the same hash is a second
/// candidate of that payment. It is held for the owner's pick rather than
/// booked as a separate acquisition; the recorded pair stays.
#[test]
fn a_receipt_competing_with_a_recorded_node_pair_is_held() {
    let conn = own_book();
    node(&conn, "lnd-out", "w-lnd", "outbound", BTC / 200, SAT, HASH);
    node(&conn, "cln-in", "w-cln", "inbound", BTC / 200, 0, HASH);
    bark_lightning(&conn, "bark-in", "inbound", BTC / 200, 0, HASH);
    run_journals(&conn);
    assert_eq!(
        held(&conn),
        vec![(
            "bark-in".into(),
            "exchange_lightning_hash_ambiguous".into(),
            0
        )]
    );
    assert!(own_entries(&conn)
        .iter()
        .all(|entry| !(entry.1 == "bark-in" && entry.0 == "acquisition")));
    let detail: String = conn
        .query_row(
            "SELECT detail_json FROM journal_quarantines WHERE transaction_id = 'bark-in'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
    assert_eq!(
        detail["candidate_transaction_ids"],
        json!(["cln-in", "lnd-out"])
    );
    assert_eq!(
        rows(
            &conn,
            "SELECT source_transaction_id, reason, 0 FROM journal_custody_decisions WHERE state = 'internal_verified'"
        ),
        vec![("lnd-out".into(), "lightning_payment_hash".into(), 0)]
    );
}

/// Rows that are not one exact payment between two of the owner's wallets
/// stay as before: two self-reported hashes, both rows in one wallet, a
/// principal one satoshi short, a receipt with a fee of its own, a row the
/// owner classified, and BTCPay- or Bark-labelled rows the sync provably
/// did not write (no stored record, a record naming another hash, a Bark
/// row without the sync's stamp or whose raw hash differs) beside a
/// self-reported counterpart.
#[test]
fn inexact_or_unproven_own_payments_stay_apart() {
    let cases: [Case; 10] = [
        ("two self-reported", |conn| {
            nwc(conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
            nwc(conn, "in", "w-nwc2", "inbound", BTC / 200, 0);
        }),
        ("same wallet", |conn| {
            nwc(conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
            node(conn, "in", "w-cln", "inbound", BTC / 200, 0, HASH);
            conn.execute(
                "UPDATE transactions SET wallet_id = 'w-cln' WHERE id = 'out'",
                [],
            )
            .unwrap();
        }),
        ("short", |conn| {
            bark_lightning(conn, "out", "outbound", BTC / 200, 2 * SAT, HASH);
            node(conn, "in", "w-cln", "inbound", BTC / 200 - SAT, 0, HASH);
        }),
        ("receipt fee", |conn| {
            node(conn, "out", "w-cln", "outbound", BTC / 200, SAT, HASH);
            nwc(conn, "in", "w-nwc", "inbound", BTC / 200, SAT);
        }),
        ("classified", |conn| {
            bark_lightning(conn, "out", "outbound", BTC / 200, 2 * SAT, HASH);
            node(conn, "in", "w-cln", "inbound", BTC / 200, 0, HASH);
            conn.execute(
                "UPDATE transactions SET kind_override = 'gift' WHERE id = 'out'",
                [],
            )
            .unwrap();
        }),
        ("btcpay label without a record", |conn| {
            nwc(conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
            ledger_payment(conn, "in", "inbound", BTC / 200, HASH, false);
        }),
        ("btcpay record of another hash", |conn| {
            nwc(conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
            ledger_payment(conn, "in", "inbound", BTC / 200, HASH, true);
            conn.execute(
                "UPDATE btcpay_provenance_records SET payment_hash = ?",
                [OTHER_HASH],
            )
            .unwrap();
        }),
        ("btcpay record of another store", |conn| {
            nwc(conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
            ledger_payment(conn, "in", "inbound", BTC / 200, HASH, true);
            conn.execute(
                "UPDATE wallets SET config_json = json_set(config_json, '$.store_id', 'other') WHERE id = 'w-pay'",
                [],
            )
            .unwrap();
        }),
        ("bark row without the sync's stamp", |conn| {
            // R1-SPEC-02: a file import copying the Bark sync's shape, hash
            // and fallback identity, stored outside any import batch.
            nwc(conn, "in", "w-nwc", "inbound", BTC / 200, 0);
            bark_lightning(conn, "out", "outbound", BTC / 200, 2 * SAT, HASH);
            conn.execute(
                "UPDATE transactions SET raw_json = json_remove(raw_json, '$._kassiber_bark_sync') WHERE id = 'out'",
                [],
            )
            .unwrap();
        }),
        ("bark raw names another hash", |conn| {
            nwc(conn, "in", "w-nwc", "inbound", BTC / 200, 0);
            bark_lightning(conn, "out", "outbound", BTC / 200, 2 * SAT, HASH);
            conn.execute(
                "UPDATE transactions SET raw_json = json_set(raw_json, '$.bark_payment_hash', ?) WHERE id = 'out'",
                [OTHER_HASH],
            )
            .unwrap();
        }),
    ];
    for (case, setup) in cases {
        let conn = own_book();
        setup(&conn);
        run_journals(&conn);
        assert!(
            !decisions(&conn)
                .iter()
                .any(|d| d.2 == "exchange_lightning_hash"),
            "{case}: {:?}",
            decisions(&conn)
        );
        assert!(
            !held(&conn)
                .iter()
                .any(|h| h.1 == "exchange_lightning_hash_ambiguous"),
            "{case}: {:?}",
            held(&conn)
        );
    }
}

/// The controls of the unproven BTCPay rows above: with the sync's own
/// record (or Bark raw hash) the same rows link with the self-reported
/// counterpart.
#[test]
fn proven_btcpay_rows_link_with_a_self_reported_counterpart() {
    let conn = own_book();
    nwc(&conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
    ledger_payment(&conn, "in", "inbound", BTC / 200, HASH, true);
    run_journals(&conn);
    assert_eq!(decisions(&conn), linked("out", "in"));

    let conn = own_book();
    nwc(&conn, "in", "w-nwc", "inbound", BTC / 200, 0);
    bark_lightning(&conn, "out", "outbound", BTC / 200, 2 * SAT, HASH);
    run_journals(&conn);
    assert_eq!(decisions(&conn), linked("out", "in"));
}

/// A file import into the BTCPay-synced wallet whose rows copy the sync's
/// labels, raw shape and identity is the file's report: its import batch
/// outranks the shape, so with a self-reported counterpart nothing links.
#[test]
fn a_file_import_claiming_btcpay_provenance_has_no_adapter_authority() {
    let conn = own_book();
    nwc(&conn, "out", "w-nwc", "outbound", BTC / 200, SAT);
    ledger_payment(&conn, "in", "inbound", BTC / 200, HASH, true);
    imported(&conn, "in", "json");
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    assert!(own_entries(&conn).contains(&e("disposal", "out", BTC / 200 + SAT)));
}

/// Opening a processed book whose own Core Lightning payment and Bark
/// receipt share a hash (no platform row, so `exchange-lightning-hash-v1`
/// does not select it) invalidates it once; the rebuild links them, and a
/// book this build processed stays current.
#[test]
fn upgrade_invalidates_a_processed_book_with_an_own_shared_hash_until_rebuilt() {
    use kassiber_envelope::s;
    use kassiber_pyjson::Value as Py;
    let open = |path: &std::path::Path| {
        kassiber_store::Book::open_migrating(path, kassiber_store::OpenOptions::default(), true)
            .unwrap()
    };
    let root = Scratch::new("own-lightning-upgrade");
    {
        let book = kassiber_store::Book::create(root.path(), None).unwrap();
        let conn = book.connection();
        seed_scope(conn);
        insert_wallet(conn, "w-cln", "Node", "coreln", json!({}));
        insert_tx(
            conn,
            "fund-w-cln",
            "w-cln",
            "w-cln:fund",
            false,
            "2026-01-05T10:00:00Z",
            "inbound",
            BTC / 100,
            0,
            "deposit",
            "{}",
        );
        node(conn, "cln-out", "w-cln", "outbound", BTC / 200, SAT, HASH);
        bark_lightning(conn, "bark-in", "inbound", BTC / 200, 0, HASH);
        conn.execute(
            "INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at)
             VALUES('old-sale','w','p','w-cln','cln-out','disposal','2026-02-01T10:00:00Z','BTC',-500001000,'2026-11-12T00:00:00Z')",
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
        let status: (i64, i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM transactions WHERE excluded = 0), journal_input_version, last_processed_input_version FROM profiles WHERE id='p'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, (3, 1, 1));
        assert_eq!(readiness(conn).1, s("current"));
    }
    {
        let book = open(root.path());
        assert_eq!(
            readiness(book.connection()),
            (Py::Bool(false), s("not_processed"))
        );
        assert_eq!(audits(book.connection()), ["own-lightning-hash-v1"]);
        run_journals(book.connection());
        assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
        assert_eq!(decisions(book.connection()), linked("cln-out", "bark-in"));
    }
    assert_eq!(
        readiness(open(root.path()).connection()),
        (Py::Bool(true), s("current"))
    );
}

/// Phoenix pays a hash that a Strike deposit and the owner's node both
/// name: the deposit and the send are each a row with a candidate to pick
/// and are held as ambiguous, the send once; the node's receipt waits on
/// the send.
#[test]
fn a_payer_that_is_also_a_candidate_is_held_once() {
    let conn = own_book();
    insert_wallet(&conn, "w-x", "Strike", "strike", json!({}));
    lightning(
        &conn,
        "ph-out",
        "w-ph",
        PAID,
        "outbound",
        BTC / 200,
        3 * SAT,
        "lightning_sent",
        "{}",
        HASH,
        "importer",
    );
    imported(&conn, "ph-out", "phoenix_csv");
    fee_inclusive(&conn, "ph-out");
    lightning(
        &conn,
        "dep",
        "w-x",
        SETTLED,
        "inbound",
        BTC / 200,
        0,
        "deposit",
        r#"{"_strike_lightning": true}"#,
        HASH,
        "importer",
    );
    imported(&conn, "dep", "strike_csv");
    node(&conn, "cln-in", "w-cln", "inbound", BTC / 200, 0, HASH);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    assert_eq!(
        held(&conn),
        vec![
            (
                "cln-in".into(),
                "transfer_pair_dependency_blocked".into(),
                0
            ),
            ("dep".into(), "exchange_lightning_hash_ambiguous".into(), 0),
            (
                "ph-out".into(),
                "exchange_lightning_hash_ambiguous".into(),
                0
            ),
        ]
    );
}

/// A stamped LND payment and Core Lightning invoice keep the recorded hash
/// rule that pairs them first: the payment-hash rule takes no row another
/// rule already pairs.
#[test]
fn recorded_node_records_keep_their_own_rule() {
    let conn = own_book();
    node(&conn, "lnd-out", "w-lnd", "outbound", BTC / 200, SAT, HASH);
    node(&conn, "cln-in", "w-cln", "inbound", BTC / 200, 0, HASH);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(
        rows(
            &conn,
            "SELECT source_transaction_id, reason, 0 FROM journal_custody_decisions WHERE state = 'internal_verified'"
        ),
        vec![("lnd-out".into(), "lightning_payment_hash".into(), 0)]
    );
}

/// A circular rebalance: the node pays its own invoice. Both rows sit in one
/// wallet, so nothing is sold or bought and only the routing fee leaves it.
#[test]
fn a_node_paying_its_own_invoice_books_only_the_routing_fee() {
    for wallet in ["w-lnd", "w-cln"] {
        let conn = own_book();
        node(&conn, "out", wallet, "outbound", BTC / 200, SAT, HASH);
        node(&conn, "in", wallet, "inbound", BTC / 200, 0, HASH);
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{:?}", held(&conn));
        assert_eq!(own_entries(&conn), moved("out", "in", SAT), "{wallet}");
    }
}

/// The payment-hash links of the upgrade audits a book opened with, by name.
fn audits(conn: &Connection) -> Vec<String> {
    conn.prepare(
        "SELECT migration_name FROM schema_migration_audits WHERE migration_name LIKE '%lightning-hash%' ORDER BY 1",
    )
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// A Strike withdrawal and the owner's Bark send both pay the hash Phoenix
/// received: each payer is held as ambiguous naming only the receipt (two
/// payers are never each other's counterpart), and the receipt waits on
/// both.
#[test]
fn two_payers_of_one_hash_each_name_only_the_receipt() {
    let conn = own_book();
    insert_wallet(&conn, "w-x", "Strike", "strike", json!({}));
    insert_tx(
        &conn,
        "x-buy",
        "w-x",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC / 100,
        0,
        "buy",
        "{}",
    );
    strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
    bark_lightning(&conn, "bark-out", "outbound", BTC / 200, 0, HASH);
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    let candidates = |id: &str| -> serde_json::Value {
        let detail: String = conn
            .query_row(
                "SELECT detail_json FROM journal_quarantines WHERE transaction_id = ?",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str::<serde_json::Value>(&detail).unwrap()["candidate_transaction_ids"]
            .clone()
    };
    assert_eq!(candidates("w1"), json!(["ph-in"]));
    assert_eq!(candidates("bark-out"), json!(["ph-in"]));
}

/// A row another rule owns outright (here a loan leg) is no payment-hash
/// candidate, also in a book without platform wallets.
#[test]
fn a_loan_leg_keeps_its_rule() {
    let conn = own_book();
    bark_lightning(&conn, "bark-out", "outbound", BTC / 200, 2 * SAT, HASH);
    node(&conn, "cln-in", "w-cln", "inbound", BTC / 200, 0, HASH);
    conn.execute(
        "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,role,created_at)
         VALUES('l1','w','p','bark-out','collateral_lock','2026-11-30T12:00:00Z')",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert!(
        !decisions(&conn)
            .iter()
            .any(|d| d.2 == "exchange_lightning_hash"),
        "{:?}",
        decisions(&conn)
    );
    // Nor is the loan leg a rival of a pair another rule made: the receipt
    // takes no payment-hash hold.
    assert!(
        held(&conn)
            .iter()
            .all(|h| h.1 != "exchange_lightning_hash_ambiguous"),
        "{:?}",
        held(&conn)
    );
}

fn price_unpriced(conn: &Connection) {
    conn.execute(
        "UPDATE transactions
         SET fiat_currency = 'EUR',
             fiat_rate = 50000.0,
             fiat_value = (CAST(amount AS REAL) / 100000000000.0) * 50000.0,
             fiat_price_source = 'manual',
             fiat_rate_exact = '50000',
             fiat_value_exact = printf('%.8f', (CAST(amount AS REAL) / 100000000000.0) * 50000.0)
         WHERE fiat_rate IS NULL",
        [],
    )
    .unwrap();
}

/// Real `Format::Strike` CSV Lightning withdrawals store the 64-hex payment
/// hash in Strike's `Transaction Hash` column alongside `_strike_lightning: true`.
/// That column must never give the row an on-chain scope; it must link cleanly
/// to both Phoenix and a BTCPay Bark wallet by payment hash.
#[test]
fn real_strike_csv_lightning_with_transaction_hash_links_to_phoenix_and_bark() {
    let scratch = Scratch::new("strike-csv-lightning");
    // No `Fee BTC`: whether Strike's Lightning `Amount BTC` includes its fee
    // is unproven (an on-chain send's does), and the link needs one
    // principal, so this pins only the Lightning identity.
    let strike_csv = scratch.path().join("strike.csv");
    std::fs::write(
        &strike_csv,
        format!(
            "Reference,Date & Time (UTC),Transaction Type,Amount BTC,Fee BTC,Destination,Transaction Hash\n\
             ref-ln-1,Feb 01 2026 10:00:00,Send,-0.005,,lnbc5m1psynthetic,{HASH}\n"
        ),
    )
    .unwrap();
    // 1. Strike CSV -> Phoenix CSV receipt.
    let conn = book();
    file_import(
        &conn,
        "Strike",
        &strike_csv,
        kassiber_wallets::file_import::Format::Strike,
    );
    let phoenix_csv = scratch.path().join("phoenix.csv");
    std::fs::write(
        &phoenix_csv,
        format!(
            "date,id,type,amount_msat,mining_fee_sat,service_fee_msat,payment_hash\n\
             {SETTLED},ph-1,lightning_received,500000000,0,0,{HASH}\n"
        ),
    )
    .unwrap();
    file_import(
        &conn,
        "Phoenix",
        &phoenix_csv,
        kassiber_wallets::file_import::Format::Phoenix,
    );
    price_unpriced(&conn);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    let decs = decisions(&conn);
    assert_eq!(decs.len(), 1, "{decs:?}");
    assert_eq!(decs[0].2, "exchange_lightning_hash");

    // 2. Strike CSV -> BTCPay Bark Lightning receive.
    // The Bark receipt as the BTCPay Bark sync stores it, with its stamp.
    let conn = book();
    file_import(
        &conn,
        "Strike",
        &strike_csv,
        kassiber_wallets::file_import::Format::Strike,
    );
    bark_lightning(&conn, "bark-ln-in", "inbound", BTC / 200, 0, HASH);
    price_unpriced(&conn);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    let decs = decisions(&conn);
    assert_eq!(decs.len(), 1, "{decs:?}");
    assert_eq!(decs[0].1, "bark-ln-in");
    assert_eq!(decs[0].2, "exchange_lightning_hash");
}

/// Real `Format::River` CSV Lightning withdrawals carrying a 64-hex
/// `Transaction ID` alongside `Method: Lightning` and `Payment Hash` must stay
/// off-chain and link by payment hash rather than acquiring a chain event key.
#[test]
fn real_river_csv_lightning_with_hex_transaction_id_links_by_payment_hash() {
    let scratch = Scratch::new("river-csv-lightning");
    let conn = open_book();
    insert_wallet(
        &conn,
        "w-river",
        "River",
        "river",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_wallet(&conn, "w-ph", "Phoenix", "phoenix", json!({}));
    insert_tx(
        &conn,
        "buy",
        "w-river",
        "river:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        "{}",
    );
    let river_csv = scratch.path().join("river.csv");
    std::fs::write(
        &river_csv,
        format!(
            "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency,Tag,Method,Transaction ID,Payment Hash\n\
             2026-02-01 10:00:00,0.005,BTC,,,0.000001,BTC,Withdrawal,Lightning,{OTHER_HASH},{HASH}\n"
        ),
    )
    .unwrap();
    file_import(
        &conn,
        "River",
        &river_csv,
        kassiber_wallets::file_import::Format::River,
    );
    phoenix_receipt(&conn, "ph-in", "w-ph", BTC / 200, HASH);
    price_unpriced(&conn);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    let decs = decisions(&conn);
    assert_eq!(decs.len(), 1, "{decs:?}");
    assert_eq!(decs[0].1, "ph-in");
    assert_eq!(decs[0].2, "exchange_lightning_hash");
}

/// Real `Format::Phoenix` CSV outbound Lightning send (fee-inclusive per #894)
/// links to a Strike Lightning deposit via payment hash: one transfer plus one
/// payer fee.
#[test]
fn real_phoenix_csv_outbound_send_links_to_strike_deposit() {
    let scratch = Scratch::new("phoenix-csv-send");
    let conn = book();
    let phoenix_csv = scratch.path().join("phoenix.csv");
    // Phoenix CSV amount_msat for lightning_sent is negative gross debit
    // (principal 500_000_000 msat + service_fee 50_000 msat = 500_050_000 msat).
    std::fs::write(
        &phoenix_csv,
        format!(
            "date,id,type,amount_msat,mining_fee_sat,service_fee_msat,payment_hash\n\
             2026-01-05T10:00:00Z,fund,lightning_received,1000000000,0,0,{OTHER_HASH}\n\
             {PAID},ph-out,lightning_sent,-500050000,0,50000,{HASH}\n"
        ),
    )
    .unwrap();
    file_import(
        &conn,
        "Phoenix",
        &phoenix_csv,
        kassiber_wallets::file_import::Format::Phoenix,
    );
    let strike_csv = scratch.path().join("strike.csv");
    std::fs::write(
        &strike_csv,
        format!(
            "Reference,Date & Time (UTC),Transaction Type,Amount BTC,Fee BTC,Destination,Transaction Hash\n\
             ref-dep-1,Feb 01 2026 10:00:02,Receive,0.005,0,lnbc5m1pdeposit,{HASH}\n"
        ),
    )
    .unwrap();
    file_import(
        &conn,
        "Strike",
        &strike_csv,
        kassiber_wallets::file_import::Format::Strike,
    );
    price_unpriced(&conn);
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    let decs = decisions(&conn);
    assert_eq!(decs.len(), 1, "{decs:?}");
    assert_eq!(decs[0].2, "exchange_lightning_hash");
    let out_id = decs[0].0.clone();
    let in_id = decs[0].1.clone();
    let ents = entries(&conn);
    assert!(
        ents.contains(&e("transfer_fee", &out_id, 50_000)),
        "{ents:?}"
    );
    assert!(
        ents.contains(&e("transfer_in", &in_id, BTC / 200)),
        "{ents:?}"
    );
    assert!(
        ents.contains(&e("transfer_out", &out_id, BTC / 200 + 50_000)),
        "{ents:?}"
    );
}
