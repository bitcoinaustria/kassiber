//! Coinos (coinos.io) Lightning rows the API sync stored with their payment
//! hash (docs/reference/coinos.md#lightning-payment-hashes), through SQLite
//! and journal processing: a send links to the owner's Lightning wallet's
//! receipt as a Strike withdrawal does (custody-resolution.md#exchange-
//! lightning-payments). The sync's rows carry no import run; the loader
//! names them `coinos_api`, which makes their `importer` hash an adapter's.
//! A Coinos receipt and a Strike withdrawal are two platforms' rows: no rule
//! links them, and `transfers suggest` offers them by hash.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const SAT: i64 = 1_000;
const PAID: &str = "2026-02-01T10:00:00Z";
const SETTLED: &str = "2026-02-01T10:00:02Z";
/// A Coinos Lightning row's evidence, as the sync stores it: its own mark
/// on the hash it wrote.
const COINOS_LN: &str = r#"{"type": "lightning", "normalized_network": "lightning", "_kassiber_payment_hash_by": "coinos_api"}"#;

/// A Coinos account funded with 0.01 BTC.
fn book() -> Connection {
    let conn = open_book();
    insert_wallet(
        &conn,
        "w-co",
        "Coinos",
        "coinos",
        json!({"backend": "coinos"}),
    );
    insert_tx(
        &conn,
        "fund",
        "w-co",
        "coinos:fund",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC / 100,
        0,
        "buy",
        "{}",
    );
    conn
}

/// The row came from a file import of `format`, as the importer records it.
fn imported(conn: &Connection, id: &str, format: &str) {
    conn.execute(
        "INSERT OR IGNORE INTO import_batches(id,workspace_id,profile_id,source_format,imported_at) VALUES(?1,'w','p',?2,'2026-11-30T12:00:00Z')",
        params![format!("batch-{format}"), format],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES(?,?)",
        params![format!("batch-{format}"), id],
    )
    .unwrap();
}

#[allow(clippy::too_many_arguments)]
fn hashed_row(
    conn: &Connection,
    id: &str,
    wallet: &str,
    at: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    kind: &str,
    raw: &str,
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
    conn.execute(
        "UPDATE transactions SET payment_hash = ?, payment_hash_source = ? WHERE id = ?",
        params![HASH, source, id],
    )
    .unwrap();
}

/// A Coinos Lightning send of `amount_msat`, as the sync stores it: its
/// routing and Coinos fee apart, no import run.
fn coinos_send(conn: &Connection, amount_msat: i64) {
    hashed_row(
        conn,
        "co-out",
        "w-co",
        PAID,
        "outbound",
        amount_msat,
        131 * SAT,
        "withdrawal",
        COINOS_LN,
        "importer",
    );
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

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    )
}

fn linked(out: &str, incoming: &str) -> Vec<(String, String, String)> {
    vec![(
        out.to_owned(),
        incoming.to_owned(),
        "exchange_lightning_hash".to_owned(),
    )]
}

fn e(kind: &str, id: &str, quantity: i64) -> (String, String, i64) {
    (kind.to_owned(), id.to_owned(), quantity)
}

/// Disposal and transfer entries of the send and its counterpart.
fn entries(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'acquisition')
           AND transaction_id NOT IN ('fund', 'buy')
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    )
}

/// Coinos pays the owner's Phoenix invoice: Coinos's fees stay a fee, the
/// principal moves to Phoenix with its basis.
#[test]
fn coinos_lightning_send_to_phoenix_books_a_transfer() {
    let conn = book();
    insert_wallet(&conn, "w-ph", "Phoenix", "phoenix", json!({}));
    coinos_send(&conn, BTC / 200);
    hashed_row(
        &conn,
        "ph-in",
        "w-ph",
        SETTLED,
        "inbound",
        BTC / 200,
        0,
        "lightning_received",
        r#"{"type": "lightning_received"}"#,
        "importer",
    );
    imported(&conn, "ph-in", "phoenix_csv");
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("co-out", "ph-in"));
    assert_eq!(
        entries(&conn),
        vec![
            e("transfer_fee", "co-out", 131 * SAT),
            e("transfer_in", "ph-in", BTC / 200),
            e("transfer_out", "co-out", BTC / 200 + 131 * SAT),
        ]
    );
}

/// Coinos pays the owner's coinos v3 Spending invoice: the `ln-receive` the
/// v3 history import stored links as Phoenix's receipt does.
#[test]
fn coinos_lightning_send_to_a_coinosv3_ln_receive_books_a_transfer() {
    let conn = book();
    insert_wallet(&conn, "w-v3", "coinos Spending", "coinosv3", json!({}));
    coinos_send(&conn, 2_100 * SAT);
    hashed_row(
        &conn,
        "v3-in",
        "w-v3",
        SETTLED,
        "inbound",
        2_100 * SAT,
        0,
        "receive",
        r#"{"source": "coinosv3_csv", "type": "ln-receive", "rail": "lightning"}"#,
        "importer",
    );
    imported(&conn, "v3-in", "coinosv3_csv");
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(decisions(&conn), linked("co-out", "v3-in"));
}

/// The Coinos sync's hash counts as an adapter's, like Strike's importer's:
/// it links with a counterpart whose hash is only self-reported (a generic
/// file in an NWC wallet). The same row from a generic file (an import run
/// in the `coinos` wallet), without the sync's mark (a hash another input
/// filled onto a hashless sync row), with another writer's mark, or
/// without an import run in another platform's wallet, is self-reported
/// too, and two self-reported hashes never link.
#[test]
fn the_coinos_sync_hash_is_an_adapters_and_a_generic_files_is_not() {
    for case in [
        "sync",
        "generic file",
        "unmarked",
        "other mark",
        "other platform",
    ] {
        let conn = book();
        insert_wallet(&conn, "w-nwc", "Wallet", "nwc", json!({}));
        coinos_send(&conn, BTC / 200);
        match case {
            "generic file" => imported(&conn, "co-out", "generic_ledger"),
            "unmarked" | "other mark" => {
                let raw = if case == "unmarked" {
                    r#"{"type": "lightning", "normalized_network": "lightning"}"#
                } else {
                    r#"{"type": "lightning", "normalized_network": "lightning", "_kassiber_payment_hash_by": "kraken_api"}"#
                };
                conn.execute(
                    "UPDATE transactions SET raw_json = ? WHERE id = 'co-out'",
                    [raw],
                )
                .unwrap();
            }
            "other platform" => {
                conn.execute("UPDATE wallets SET kind = 'kraken' WHERE id = 'w-co'", [])
                    .unwrap();
            }
            _ => {}
        }
        hashed_row(
            &conn,
            "nwc-in",
            "w-nwc",
            SETTLED,
            "inbound",
            BTC / 200,
            0,
            "deposit",
            "{}",
            "generic_ledger",
        );
        imported(&conn, "nwc-in", "generic_ledger");
        run_journals(&conn);
        if case == "sync" {
            assert_eq!(decisions(&conn), linked("co-out", "nwc-in"));
        } else {
            assert!(
                decisions(&conn).is_empty(),
                "{case}: {:?}",
                decisions(&conn)
            );
            assert!(
                entries(&conn).contains(&e("disposal", "co-out", BTC / 200 + 131 * SAT)),
                "{case}"
            );
        }
    }
}

/// A Strike Lightning withdrawal paying a Coinos invoice: both are platform
/// rows, which the exchange Lightning rule never links to each other (as
/// Strike and River). Journals book a disposal and a deposit; the review's
/// `transfers suggest` offers the pair by its payment hash.
#[test]
fn a_strike_withdrawal_to_a_coinos_receipt_is_suggested_by_hash() {
    let conn = book();
    insert_wallet(
        &conn,
        "w-x",
        "Strike",
        "strike",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC / 100,
        0,
        "buy",
        r#"{"_strike_lightning": false}"#,
    );
    hashed_row(
        &conn,
        "x-out",
        "w-x",
        PAID,
        "outbound",
        BTC / 200,
        100 * SAT,
        "withdrawal",
        r#"{"_strike_lightning": true}"#,
        "importer",
    );
    imported(&conn, "x-out", "strike_csv");
    hashed_row(
        &conn,
        "co-in",
        "w-co",
        SETTLED,
        "inbound",
        BTC / 200,
        0,
        "deposit",
        COINOS_LN,
        "importer",
    );
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    let suggested = suggestions(&conn);
    assert_eq!(
        suggested,
        vec![(
            "x-out".to_owned(),
            "co-in".to_owned(),
            "payment_hash".to_owned(),
            "strong".to_owned()
        )]
    );
}

/// `transfers suggest`'s candidates: out, in, method, confidence.
fn suggestions(conn: &Connection) -> Vec<(String, String, String, String)> {
    use kassiber_pyjson::Value as Py;
    let mut options = kassiber_transfers::pairing::PairingOptions::default();
    options.matching.now = "2026-02-02T00:00:00Z".into();
    let scope = kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let result = kassiber_transfers::pairing::suggestions(conn, &scope, &options).unwrap();
    let text = |value: &Py, key: &str| match kassiber_envelope::get(value, key) {
        Some(Py::Str(text)) => text.as_str().unwrap_or_default().to_owned(),
        other => format!("{other:?}"),
    };
    let Some(Py::List(candidates)) = kassiber_envelope::get(&result, "candidates") else {
        panic!("{result:?}");
    };
    candidates
        .iter()
        .map(|c| {
            (
                text(c, "out_id"),
                text(c, "in_id"),
                text(c, "method"),
                text(c, "confidence"),
            )
        })
        .collect()
}

/// A Coinos Lightning send that reached the owner's coinos v3 wallet through
/// the coinos name service arrives as an Ark `receive` naming only its coin
/// (coinosv3.md): no payment hash links the two. The review's existing
/// amount-and-time heuristic (`transfers suggest`: a day's window, the fee
/// within its bound) offers them; nothing links them automatically.
#[test]
fn a_coinos_send_to_a_coinosv3_ark_receive_is_suggested_by_amount_and_time() {
    let conn = book();
    insert_wallet(&conn, "w-v3", "coinos Spending", "coinosv3", json!({}));
    coinos_send(&conn, 2_100 * SAT);
    insert_tx(
        &conn,
        "v3-in",
        "w-v3",
        "coinosv3:receive:vtxo",
        false,
        "2026-02-01T10:01:30Z",
        "inbound",
        2_100 * SAT,
        0,
        "receive",
        r#"{"source": "coinosv3_csv", "type": "receive", "rail": "ark", "vtxo_id": "vtxo"}"#,
    );
    imported(&conn, "v3-in", "coinosv3_csv");
    run_journals(&conn);
    assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
    assert_eq!(
        suggestions(&conn),
        vec![(
            "co-out".to_owned(),
            "v3-in".to_owned(),
            "heuristic".to_owned(),
            "strong".to_owned()
        )]
    );
}

/// In a regtest book the sync gives the Coinos wallet the book's chain and
/// network, as a new Phoenix wallet takes them: the send and the receipt
/// meet on one network and link. A Coinos wallet that names no network
/// reads as mainnet and never meets the regtest receipt.
#[test]
fn a_coinos_send_links_to_phoenix_in_a_regtest_book() {
    for scoped in [true, false] {
        let conn = book();
        conn.execute(
            "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env','regtest','[]','[]','','2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let regtest = json!({"chain": "bitcoin", "network": "regtest"});
        if scoped {
            let config = json!({"backend": "coinos", "chain": "bitcoin", "network": "regtest"});
            conn.execute(
                "UPDATE wallets SET config_json = ? WHERE id = 'w-co'",
                [config.to_string()],
            )
            .unwrap();
        }
        insert_wallet(&conn, "w-ph", "Phoenix", "phoenix", regtest);
        coinos_send(&conn, BTC / 200);
        hashed_row(
            &conn,
            "ph-in",
            "w-ph",
            SETTLED,
            "inbound",
            BTC / 200,
            0,
            "lightning_received",
            r#"{"type": "lightning_received"}"#,
            "importer",
        );
        imported(&conn, "ph-in", "phoenix_csv");
        run_journals(&conn);
        if scoped {
            assert_eq!(decisions(&conn), linked("co-out", "ph-in"));
        } else {
            assert!(decisions(&conn).is_empty(), "{:?}", decisions(&conn));
        }
    }
}
