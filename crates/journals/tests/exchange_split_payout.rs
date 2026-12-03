//! The owner's split-payout example through SQLite and journal processing
//! (docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid):
//! 1 BTC bought on Strike, one withdrawal paying 0.5 BTC to wallet A and
//! 0.25 BTC to wallet B, and a second withdrawal of 0.25 BTC to someone
//! else. The two receipts book as transfers and only the last 0.25 BTC is a
//! disposal.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_envelope::s;
use kassiber_journals::views;
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::Connection;
use serde_json::json;

const TXID_PAYOUT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TXID_PAYMENT: &str = "2222222222222222222222222222222222222222222222222222222222222222";

#[test]
fn exchange_payout_split_across_two_wallets_books_two_transfers_and_one_disposal() {
    let conn = open_book();
    let script = |address| kassiber_wallets::config::bitcoin_address_script(address).unwrap();
    let (script_a, script_b) = (script(ADDRESS_A), script(ADDRESS_B));
    let chain = json!({"chain": "bitcoin", "network": "main"});
    insert_wallet(&conn, "w-strike", "Strike", "strike", chain.clone());
    for (id, label, address) in [
        ("w-a", "Wallet A", ADDRESS_A),
        ("w-b", "Wallet B", ADDRESS_B),
    ] {
        let mut config = chain.clone();
        config["addresses"] = json!([address]);
        insert_wallet(&conn, id, label, "address", config);
    }
    // 1.001 BTC bought (the 0.001 pays the withdrawal fee and stays).
    insert_tx(
        &conn,
        "buy",
        "w-strike",
        "strike:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC + BTC / 1000,
        0,
        "buy",
        r#"{"Transaction Type": "Buy"}"#,
    );
    // One withdrawal of 0.75 BTC (Strike's 10,000 sat fee on top) whose
    // transaction pays 0.5 BTC to A, 0.25 BTC to B and another customer.
    insert_tx(
        &conn,
        "payout",
        "w-strike",
        TXID_PAYOUT,
        true,
        "2026-02-01T10:00:00Z",
        "outbound",
        3 * BTC / 4,
        10_000_000,
        "withdrawal",
        &json!({"Transaction Hash": TXID_PAYOUT, "Transaction Type": "Send"}).to_string(),
    );
    let raw = json!({
        "txid": TXID_PAYOUT,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "aa".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script_a, "value": 50_000_000},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 1_000_000},
            {"scriptpubkey": script_b, "value": 25_000_000},
        ]
    })
    .to_string();
    for (id, wallet, amount) in [("in-a", "w-a", BTC / 2), ("in-b", "w-b", BTC / 4)] {
        insert_tx(
            &conn,
            id,
            wallet,
            TXID_PAYOUT,
            true,
            "2026-02-01T10:30:00Z",
            "inbound",
            amount,
            0,
            "deposit",
            &raw,
        );
        stamp(&conn, id, wallet, TXID_PAYOUT, amount, &raw);
    }
    // A separate 0.25 BTC withdrawal to someone else's address.
    insert_tx(
        &conn,
        "payment",
        "w-strike",
        TXID_PAYMENT,
        true,
        "2026-03-01T10:00:00Z",
        "outbound",
        BTC / 4,
        0,
        "withdrawal",
        &json!({"Transaction Hash": TXID_PAYMENT, "Transaction Type": "Send"}).to_string(),
    );

    run_journals(&conn);

    let held = rows(
        &conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    );
    assert!(
        held.is_empty(),
        "the exact split must leave no holds: {held:?}"
    );
    let transfers = views::execute(&conn, "ui.journals.transfers.list", None).unwrap();
    let Some(Py::List(pairs)) = kassiber_envelope::get(&transfers, "pairs") else {
        panic!("{transfers:?}")
    };
    assert_eq!(pairs.len(), 2, "{transfers:?}");
    let entries = rows(
        &conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'fee')
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    );
    let disposals: Vec<_> = entries.iter().filter(|e| e.0 == "disposal").collect();
    assert_eq!(
        disposals,
        vec![&("disposal".to_owned(), "payment".to_owned(), BTC / 4)],
        "{entries:?}"
    );
    let fees: i64 = entries
        .iter()
        .filter(|e| e.0 == "transfer_fee")
        .map(|e| e.2)
        .sum();
    assert_eq!(
        fees, 10_000_000,
        "the withdrawal fee books once: {entries:?}"
    );
    let received: Vec<_> = entries
        .iter()
        .filter(|e| e.0 == "transfer_in")
        .map(|e| (e.1.as_str(), e.2))
        .collect();
    assert_eq!(
        received,
        vec![("in-a", BTC / 2), ("in-b", BTC / 4)],
        "{entries:?}"
    );
}

/// A Kraken withdrawal whose funding status named its txid, and a Binance
/// on-chain withdrawal, each paying the owner's wallet A: stored as their
/// API syncs store them, each books as a transfer, not a disposal and a
/// new acquisition.
#[test]
fn kraken_and_binance_payouts_to_an_owned_wallet_book_as_transfers() {
    for kind in ["kraken", "binance"] {
        let conn = payout_to_wallet_a(kind, "0.5");
        let held = rows(
            &conn,
            "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
        );
        assert!(held.is_empty(), "{kind}: {held:?}");
        let entries = rows(
            &conn,
            "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
             WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'acquisition')
             ORDER BY entry_type, transaction_id, ABS(quantity)",
        );
        let moved: Vec<_> = entries
            .iter()
            .filter(|e| e.0 != "acquisition" || e.1 != "deposit-fiat-buy")
            .map(|e| (e.0.as_str(), e.1.as_str(), e.2))
            .collect();
        assert_eq!(
            moved,
            vec![
                ("transfer_fee", "payout", BTC / 10_000),
                ("transfer_in", "in-a", BTC / 2),
                // What left the platform: the payout and its fee.
                ("transfer_out", "payout", BTC / 2 + BTC / 10_000),
            ],
            "{kind}: {entries:?}"
        );
        let transfers = views::execute(&conn, "ui.journals.transfers.list", None).unwrap();
        let Some(Py::List(pairs)) = kassiber_envelope::get(&transfers, "pairs") else {
            panic!("{transfers:?}")
        };
        assert_eq!(pairs.len(), 1, "{kind}: {transfers:?}");
        let pair = kassiber_pyjson::dumps(&pairs[0], &Default::default()).unwrap();
        assert!(pair.contains("exchange_txid_exact"), "{kind}: {pair}");
    }
}

/// A book whose `kind` platform row pays out `amount` BTC (its 0.0001 BTC
/// fee apart, the txid stored as that platform's sync stores it) in a
/// transaction that pays the owner's wallet A 0.5 BTC, processed.
fn payout_to_wallet_a(kind: &str, amount: &str) -> Connection {
    let conn = open_book();
    seed_payout(&conn, kind, amount);
    run_journals(&conn);
    conn
}

/// `payout_to_wallet_a`'s rows, unprocessed.
fn seed_payout(conn: &Connection, kind: &str, amount: &str) {
    seed_payout_with(conn, kind, amount, json!({}));
}

/// `seed_payout` with `extra` fields in the platform row's raw object. A
/// platform without its own convention below stores the txid as a typed
/// external id and `raw_json.txid`, as a generic import does.
fn seed_payout_with(conn: &Connection, kind: &str, amount: &str, extra: serde_json::Value) {
    seed_payout_paying(
        conn,
        kind,
        "withdrawal",
        amount,
        extra,
        (FOREIGN_SCRIPT, 39_000_000),
    );
}

/// `seed_payout_with` for a platform row of `row_kind` whose transaction
/// also pays `foreign` (script, sat) to an output the book does not own.
fn seed_payout_paying(
    conn: &Connection,
    kind: &str,
    row_kind: &str,
    amount: &str,
    extra: serde_json::Value,
    foreign: (&str, i64),
) {
    let script_a = kassiber_wallets::config::bitcoin_address_script(ADDRESS_A).unwrap();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    let mut config = chain.clone();
    config["addresses"] = json!([ADDRESS_A]);
    insert_wallet(conn, "w-a", "Wallet A", "address", config);
    insert_wallet(conn, "w-x", kind, kind, chain);
    insert_tx(
        conn,
        "deposit-fiat-buy",
        "w-x",
        &format!("{kind}:buy"),
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        r#"{"type": "trade"}"#,
    );
    // 0.5 BTC paid out, the platform's 0.0001 BTC fee apart.
    let (external_id, typed, mut raw) = match kind {
        "kraken" => (
            "kraken:LW1".to_owned(),
            false,
            json!({"ledger_id": "LW1", "refid": "FW1", "type": "withdrawal",
                "asset": "XXBT", "amount": format!("-{amount}"), "fee": "0.0001", "txid": TXID_PAYOUT}),
        ),
        "binance" => (
            TXID_PAYOUT.to_owned(),
            false,
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": amount,
                "transactionFee": "0.0001", "transferType": 0, "id": "w1",
                "txId": TXID_PAYOUT}),
        ),
        // Coinbase's own send type (any other is off its chain rail), one
        // Coinbase completed: an unsettled one is held for repair.
        "coinbase" => (
            TXID_PAYOUT.to_owned(),
            true,
            json!({"type": "send", "status": "completed", "txid": TXID_PAYOUT}),
        ),
        _ => (
            TXID_PAYOUT.to_owned(),
            true,
            json!({"type": "withdrawal", "txid": TXID_PAYOUT}),
        ),
    };
    for (key, value) in extra.as_object().into_iter().flatten() {
        raw[key] = value.clone();
    }
    insert_tx(
        conn,
        "payout",
        "w-x",
        &external_id,
        typed,
        "2026-02-01T10:00:00Z",
        "outbound",
        msat(amount),
        BTC / 10_000,
        row_kind,
        &raw.to_string(),
    );
    let receipt = json!({
        "txid": TXID_PAYOUT,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "aa".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script_a, "value": 50_000_000},
            {"scriptpubkey": foreign.0, "value": foreign.1},
        ]
    })
    .to_string();
    insert_tx(
        conn,
        "in-a",
        "w-a",
        TXID_PAYOUT,
        true,
        "2026-02-01T10:30:00Z",
        "inbound",
        BTC / 2,
        0,
        "deposit",
        &receipt,
    );
    stamp(conn, "in-a", "w-a", TXID_PAYOUT, BTC / 2, &receipt);
}

type Rows = Vec<(String, String, i64)>;

/// The payout's held rows and its disposal, transfer and acquisition
/// entries (the platform's buy aside).
fn outcome(conn: &Connection) -> (Rows, Rows) {
    let held = rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    );
    let entries = rows(
        conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in', 'transfer_fee', 'acquisition')
           AND transaction_id != 'deposit-fiat-buy'
         ORDER BY entry_type, transaction_id, ABS(quantity)",
    );
    (held, entries)
}

fn entry(kind: &str, id: &str, quantity: i64) -> (String, String, i64) {
    (kind.to_owned(), id.to_owned(), quantity)
}

/// Every custodial platform the amount-and-time rule knows also books a
/// withdrawal row naming the receipt's txid exactly: one registry for both
/// rules, so a Bitstamp or Bitvavo row with a valid txid is no longer held
/// for an authority conflict while the same row without it links.
#[test]
fn every_platform_kind_books_a_payout_naming_its_txid() {
    // A literal list, not the registry: renaming a kind there must fail.
    for kind in [
        "21bitcoin",
        "binance",
        "bitcoinde",
        "bitfinex",
        "bitpanda",
        "bitstamp",
        "bitvavo",
        "bullbitcoin",
        "coinbase",
        "coinfinity",
        "kraken",
        "pocketbitcoin",
        "river",
        "strike",
    ] {
        let conn = payout_to_wallet_a(kind, "0.5");
        let (held, entries) = outcome(&conn);
        assert!(held.is_empty(), "{kind}: {held:?}");
        assert_eq!(
            entries,
            vec![
                entry("transfer_fee", "payout", BTC / 10_000),
                entry("transfer_in", "in-a", BTC / 2),
                entry("transfer_out", "payout", BTC / 2 + BTC / 10_000),
            ],
            "{kind}"
        );
    }
}

/// The platform row names the address it paid. When the matched owned
/// output pays it, the payout books as before; when it names another
/// address (a payment to someone else in a batch that also paid the owner
/// the same amount), the receipt is no counterpart and the row keeps the
/// authority-conflict hold instead of carrying basis into wallet A.
#[test]
fn a_named_payout_address_must_be_the_receipt_s() {
    let other = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
    for (kind, extra) in [
        ("binance", json!({"address": ADDRESS_A})),
        ("bitstamp", json!({"_kassiber_address": ADDRESS_A})),
        ("strike", json!({"Destination": ADDRESS_A})),
    ] {
        let conn = open_book();
        seed_payout_with(&conn, kind, "0.5", extra.clone());
        run_journals(&conn);
        let (held, _) = outcome(&conn);
        assert!(held.is_empty(), "{kind} {extra}: {held:?}");
    }
    for (kind, extra) in [
        ("binance", json!({"address": other})),
        ("bitstamp", json!({"_kassiber_address": other})),
        ("river", json!({"Destination": other})),
        // A marker that is no address contradicts every output.
        ("kraken", json!({"_kassiber_address": "somebody"})),
    ] {
        let conn = open_book();
        seed_payout_with(&conn, kind, "0.5", extra.clone());
        run_journals(&conn);
        let (held, entries) = outcome(&conn);
        assert_eq!(
            held,
            vec![entry("payout", "recorded_transfer_authority_conflict", 0)],
            "{kind} {extra}"
        );
        assert!(
            entries.iter().all(|e| e.0 != "transfer_in"),
            "{kind} {extra}: {entries:?}"
        );
    }
}

/// The named address is paid, for exactly the row's amount, by an output the
/// book does not own in the same batch that also paid wallet A 0.5 BTC: the
/// withdrawal went to someone else, so it is a plain presumed disposal (no
/// report-blocking hold), and wallet A's receipt is its own.
#[test]
fn a_payout_whose_named_address_a_foreign_output_pays_is_a_disposal() {
    let other = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
    let script = kassiber_wallets::config::bitcoin_address_script(other).unwrap();
    for (kind, extra) in [
        ("binance", json!({"address": other})),
        ("bitstamp", json!({"_kassiber_address": other})),
    ] {
        let conn = open_book();
        seed_payout_paying(
            &conn,
            kind,
            "withdrawal",
            "0.5",
            extra.clone(),
            (&script, 50_000_000),
        );
        run_journals(&conn);
        let (held, entries) = outcome(&conn);
        assert!(held.is_empty(), "{kind}: {held:?}");
        assert!(
            entries.contains(&entry("disposal", "payout", BTC / 2 + BTC / 10_000)),
            "{kind}: {entries:?}"
        );
        assert!(
            entries.iter().all(|e| !e.0.starts_with("transfer")),
            "{kind}: {entries:?}"
        );
    }
}

/// A platform row naming the receipt's txid that is no movement (a typed
/// `sell`) or whose typed data says it stayed on the platform (a Bitstamp
/// sub-account transfer, type 14; a Lightning rail) never books the receipt
/// as a transfer: it keeps the authority-conflict hold, as before.
#[test]
fn an_exact_txid_row_that_is_no_on_chain_movement_never_links() {
    for (kind, row_kind, extra) in [
        ("bitstamp", "sell", json!({})),
        ("bitstamp", "withdrawal", json!({"type": "14"})),
        (
            "kraken",
            "withdrawal",
            json!({"normalized_network": "lightning"}),
        ),
    ] {
        let conn = open_book();
        seed_payout_paying(
            &conn,
            kind,
            row_kind,
            "0.5",
            extra.clone(),
            (FOREIGN_SCRIPT, 39_000_000),
        );
        run_journals(&conn);
        let (held, entries) = outcome(&conn);
        assert!(
            entries.iter().all(|e| e.0 != "transfer_in"),
            "{kind} {row_kind} {extra}: {entries:?}"
        );
        assert!(
            held.contains(&entry("payout", "recorded_transfer_authority_conflict", 0)),
            "{kind} {row_kind} {extra}: {held:?}"
        );
    }
}

/// A Kraken row whose funding status named its txid but whose amount is not
/// what wallet A received (here gross, its fee included): held for review,
/// which blocks reports, never booked as a sale and a new purchase.
#[test]
fn kraken_payout_whose_amount_differs_from_the_receipt_is_held() {
    let conn = payout_to_wallet_a("kraken", "0.5001");
    let held = rows(
        &conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1, 2",
    );
    assert!(
        held.contains(&(
            "payout".into(),
            "recorded_transfer_authority_conflict".into(),
            0
        )),
        "{held:?}"
    );
    let disposals = rows(
        &conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE entry_type IN ('disposal', 'transfer_out', 'transfer_in')",
    );
    assert!(disposals.is_empty(), "{disposals:?}");
}

/// A book an earlier build processed holds a Binance on-chain payout to the
/// owner's wallet booked as a disposal, at the current semantics stamp.
/// Opening it with this build invalidates it once (`binance-onchain-scope-v1`):
/// reports are blocked until the rebuild, which books the transfer. A book
/// this build processed stays current when reopened.
#[test]
fn upgrade_invalidates_a_processed_binance_book_until_it_is_rebuilt() {
    let root = Scratch::new("upgrade");
    {
        let book = kassiber_store::Book::create(root.path(), None).unwrap();
        let conn = book.connection();
        seed_scope(conn);
        seed_payout(conn, "binance", "0.5");
        // Journals an earlier build wrote, stamped after the processing
        // markers (`trg_journal_semantics_unstamped` clears a stamp set with
        // them): current by every freshness check.
        conn.execute(
            "INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at)
             VALUES('old-sale','w','p','w-x','payout','disposal','2026-02-01T10:00:00Z','BTC',-50010000000,'2026-11-12T00:00:00Z')",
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
    }
    let open = || {
        kassiber_store::Book::open_migrating(
            root.path(),
            kassiber_store::OpenOptions::default(),
            true,
        )
        .unwrap()
    };
    {
        let book = open();
        assert_eq!(
            readiness(book.connection()),
            (Py::Bool(false), s("not_processed"))
        );
        run_journals(book.connection());
        assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
        let sold = rows(
            book.connection(),
            "SELECT entry_type, transaction_id, 0 FROM journal_entries WHERE entry_type='disposal'",
        );
        assert!(sold.is_empty(), "{sold:?}");
    }
    let book = open();
    assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));

    // Processed by this build first: reopening keeps it current.
    let fresh = Scratch::new("fresh");
    {
        let book = kassiber_store::Book::create(fresh.path(), None).unwrap();
        seed_scope(book.connection());
        seed_payout(book.connection(), "binance", "0.5");
        run_journals(book.connection());
    }
    let book = kassiber_store::Book::open_migrating(
        fresh.path(),
        kassiber_store::OpenOptions::default(),
        true,
    )
    .unwrap();
    assert_eq!(readiness(book.connection()), (Py::Bool(true), s("current")));
}

/// Two Binance withdrawals Binance paid out in one transaction, stored as
/// the importer stores them (each under its own movement id, both naming the
/// txid): 0.3 BTC to the owner's wallet A and 0.2 BTC to someone else. The
/// receipt never books as a new acquisition while the payouts book as
/// disposals: the transaction's rows are held for review.
#[test]
fn two_binance_withdrawals_sharing_a_txid_are_held() {
    let conn = open_book();
    let script_a = kassiber_wallets::config::bitcoin_address_script(ADDRESS_A).unwrap();
    let chain = json!({"chain": "bitcoin", "network": "main"});
    let mut config = chain.clone();
    config["addresses"] = json!([ADDRESS_A]);
    insert_wallet(&conn, "w-a", "Wallet A", "address", config);
    insert_wallet(&conn, "w-x", "Binance", "binance", chain);
    insert_tx(
        &conn,
        "buy",
        "w-x",
        "binance:buy",
        false,
        "2026-01-02T10:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        r#"{"type": "trade"}"#,
    );
    for (id, amount) in [("w-1", "0.3"), ("w-2", "0.2")] {
        insert_tx(
            &conn,
            &format!("payout-{id}"),
            "w-x",
            id,
            false,
            "2026-02-01T10:00:00Z",
            "outbound",
            msat(amount),
            BTC / 10_000,
            "withdrawal",
            &json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": amount,
                "transactionFee": "0.0001", "transferType": 0, "id": id,
                "txId": TXID_PAYOUT, "txid": TXID_PAYOUT})
            .to_string(),
        );
    }
    let receipt = json!({
        "txid": TXID_PAYOUT,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "aa".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 60_000_000}}],
        "vout": [
            {"scriptpubkey": script_a, "value": 30_000_000},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 20_000_000},
        ]
    })
    .to_string();
    insert_tx(
        &conn,
        "in-a",
        "w-a",
        TXID_PAYOUT,
        true,
        "2026-02-01T10:30:00Z",
        "inbound",
        3 * BTC / 10,
        0,
        "deposit",
        &receipt,
    );
    stamp(&conn, "in-a", "w-a", TXID_PAYOUT, 3 * BTC / 10, &receipt);
    run_journals(&conn);
    let held: Vec<String> = rows(
        &conn,
        "SELECT DISTINCT transaction_id, '', 0 FROM journal_quarantines ORDER BY 1",
    )
    .into_iter()
    .map(|r| r.0)
    .collect();
    let entries = rows(
        &conn,
        "SELECT entry_type, transaction_id, ABS(quantity) FROM journal_entries
         WHERE transaction_id != 'buy' ORDER BY entry_type, transaction_id",
    );
    // Custody does not split one transaction between two platform rows:
    // the receipt and both payouts are held for review together, and
    // nothing books, neither a disposal nor a new acquisition.
    assert_eq!(held, ["in-a", "payout-w-1", "payout-w-2"], "{entries:?}");
    assert_eq!(entries, vec![], "{held:?}");
}
