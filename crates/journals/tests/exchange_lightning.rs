//! Exchange Lightning payouts and deposits linked to the owner's Lightning
//! wallet by their settled payment hash, through SQLite and journal
//! processing (docs/reference/custody-resolution.md#exchange-lightning-payments):
//! one platform row and one owned Lightning row naming the hash, in opposite
//! directions for exactly one principal, book a transfer; several hold; a
//! hash only generic imports report, or a principal that differs, leaves the
//! rows as before. Native HTLC proofs reserve their rows before an
//! amount-and-time match.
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
/// BTCPay Lightning ledger payment, a Bark Lightning receipt.
#[test]
fn every_lightning_wallet_adapter_receives_a_platform_payout() {
    let lnd = r#"{"chain": "lightning", "network": "main", "_kassiber_provenance": {"import_source": "lnd"}}"#;
    let btcpay = r#"{"source": "btcpay_payment_ledger", "record_type": "payment"}"#;
    let bark =
        r#"{"source": "btcpay_bark_wallet", "part": "principal", "kind": "lightning-receive"}"#;
    for (wallet_kind, row_kind, raw, source) in [
        ("lnd", "lnd_invoice", lnd, "lnd"),
        ("custom", "deposit", btcpay, "btcpay"),
        ("custom", "deposit", bark, "btcpay_bark"),
    ] {
        let conn = book();
        insert_wallet(&conn, "w-own", "Own", wallet_kind, json!({}));
        strike_withdrawal(&conn, "w1", BTC / 200, HASH, "importer");
        lightning(
            &conn,
            "own-in",
            "w-own",
            SETTLED,
            "inbound",
            BTC / 200,
            0,
            row_kind,
            raw,
            HASH,
            source,
        );
        run_journals(&conn);
        assert!(held(&conn).is_empty(), "{source}: {:?}", held(&conn));
        assert_eq!(decisions(&conn), linked("w1", "own-in"), "{source}");
    }
}

/// A Kraken or Binance row the importer marks as a Lightning movement links
/// once it names the payment hash.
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
            ("w1".into(), "exchange_transfer_ambiguous".into(), 0),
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
            ("w1".into(), "exchange_transfer_ambiguous".into(), 0),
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
/// a platform deposit with a fee of its own, a row the owner classified.
#[test]
fn inexact_or_self_reported_hashes_stay_a_disposal() {
    let cases: [Case; 6] = [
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
                .any(|h| h.1 == "exchange_transfer_ambiguous"),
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
        PAID,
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
        run_journals(book.connection());
        assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
        assert_eq!(decisions(book.connection()), linked("w1", "ph-in"));
    }
    assert_eq!(
        readiness(open(root.path()).connection()),
        (Py::Bool(true), s("current"))
    );
}
