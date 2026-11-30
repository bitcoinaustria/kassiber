//! The owner's split-payout example through SQLite and journal processing
//! (docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid):
//! 1 BTC bought on Strike, one withdrawal paying 0.5 BTC to wallet A and
//! 0.25 BTC to wallet B, and a second withdrawal of 0.25 BTC to someone
//! else. The two receipts book as transfers and only the last 0.25 BTC is a
//! disposal.
use kassiber_custody::evidence;
use kassiber_envelope::{dict, s};
use kassiber_journals::{
    process::{self, Prebuild, Repairs},
    views, Refusal,
};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};

const ADDRESS_A: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const ADDRESS_B: &str = "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3";
const FOREIGN_SCRIPT: &str = "0014ffffffffffffffffffffffffffffffffffffffff";
const INPUT_SCRIPT: &str = "0014eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const TXID_PAYOUT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TXID_PAYMENT: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const BTC: i64 = 100_000_000_000;

struct TestPrebuild(Value);

impl Prebuild for TestPrebuild {
    fn resolve(&mut self, _: &Connection) -> Result<Value, Refusal> {
        Ok(self.0.clone())
    }
    fn repair(&mut self, _: &Connection, _: &mut Value) -> Result<Repairs, Refusal> {
        Ok(Repairs::default())
    }
    fn price(&mut self, _: &Connection, _: &Value) -> Result<usize, Refusal> {
        Ok(0)
    }
}

fn open_book() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../store/fixtures/current-schema.json")).unwrap();
    for kind in ["table", "index", "view", "trigger"] {
        for object in manifest["objects"].as_array().unwrap() {
            if object[0].as_str() == Some(kind) {
                conn.execute_batch(object[3].as_str().unwrap()).unwrap();
            }
        }
    }
    seed_scope(&conn);
    conn
}

/// Workspace `w`, profile `p`, both selected.
fn seed_scope(conn: &Connection) {
    conn.execute_batch(
        "INSERT OR IGNORE INTO chain_index_clock(id, revision) VALUES(1, 0);
         INSERT INTO workspaces(id,label,created_at) VALUES('w','Home','2026-01-01T00:00:00Z');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Main','EUR','generic','2026-01-01T00:00:00Z');",
    )
    .unwrap();
    kassiber_setup::context::execute(
        conn,
        "context.set",
        &dict([("workspace", s("w")), ("profile", s("p"))]),
    )
    .unwrap();
}

fn insert_wallet(conn: &Connection, id: &str, label: &str, kind: &str, config: Value) {
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES(?,'w','p',?,?,?,'2026-01-01T00:00:00Z')",
        params![id, label, kind, config.to_string()],
    )
    .unwrap();
}

/// A row priced at 50,000 EUR/BTC; `txid` names the transaction typed.
#[allow(clippy::too_many_arguments)]
fn insert_tx(
    conn: &Connection,
    id: &str,
    wallet_id: &str,
    external_id: &str,
    txid: bool,
    occurred_at: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    kind: &str,
    raw_json: &str,
) {
    let rate = 50_000.0;
    let value = amount_msat as f64 / BTC as f64 * rate;
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,created_at) VALUES(?,'w','p',?,?,?,?,?,?,?,'BTC',?,?,0,'EUR',?,?,'manual',?,?,?,?,'2026-01-01T00:00:00Z')",
        params![
            id,
            wallet_id,
            external_id,
            txid.then_some("txid"),
            format!("fp-{id}"),
            occurred_at,
            occurred_at,
            direction,
            amount_msat,
            fee_msat,
            rate,
            value,
            format!("{rate}"),
            format!("{value:.8}"),
            kind,
            raw_json,
        ],
    )
    .unwrap();
}

/// The wallet's own backend observed the receipt.
fn stamp(conn: &Connection, id: &str, wallet_id: &str, txid: &str, amount_msat: i64, raw: &str) {
    let row = json!({
        "wallet_id": wallet_id, "external_id": txid, "direction": "inbound", "asset": "BTC",
        "amount": amount_msat, "fee": 0, "amount_includes_fee": false, "raw_json": raw,
    });
    let graph_hash = evidence::graph_hash(&row["raw_json"]).unwrap().0;
    let quantity_hash = evidence::observed_hash(&row).unwrap().0;
    conn.execute(
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES(?,'w','p',?,1,'[\"obs-1\"]','[\"esplora\"]','bitcoin','main','test-rev',?,?,'exact','2026-11-30T12:00:00Z','2026-11-30T12:00:00Z')",
        params![id, wallet_id, graph_hash, quantity_hash],
    )
    .unwrap();
}

fn run_journals(conn: &Connection) {
    let mut prebuild = TestPrebuild(json!({
        "id": "p", "workspace_id": "w", "label": "Main", "fiat_currency": "EUR",
        "tax_country": "generic", "tax_long_term_days": 365, "gains_algorithm": "FIFO",
        "require_coarse_review": 0, "bitcoin_rail_carrying_value": 1,
        "cost_basis_pool_scope": "global", "journal_input_version": 1,
    }));
    let mut seq = 0u64;
    let mut next_id = || {
        seq += 1;
        Ok(format!("id-{seq:06}"))
    };
    process::process(
        conn,
        &mut prebuild,
        "2026-11-30T12:15:31Z",
        &mut next_id,
        &mut |_| {},
        &mut (),
    )
    .unwrap();
}

fn rows(conn: &Connection, sql: &str) -> Vec<(String, String, i64)> {
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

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
    let (external_id, raw) = match kind {
        "kraken" => (
            "kraken:LW1".to_owned(),
            json!({"ledger_id": "LW1", "refid": "FW1", "type": "withdrawal",
                "asset": "XXBT", "amount": format!("-{amount}"), "fee": "0.0001", "txid": TXID_PAYOUT}),
        ),
        _ => (
            TXID_PAYOUT.to_owned(),
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": amount,
                "transactionFee": "0.0001", "transferType": 0, "id": "w1",
                "txId": TXID_PAYOUT}),
        ),
    };
    insert_tx(
        conn,
        "payout",
        "w-x",
        &external_id,
        false,
        "2026-02-01T10:00:00Z",
        "outbound",
        msat(amount),
        BTC / 10_000,
        "withdrawal",
        &raw.to_string(),
    );
    let receipt = json!({
        "txid": TXID_PAYOUT,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "aa".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": INPUT_SCRIPT, "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script_a, "value": 50_000_000},
            {"scriptpubkey": FOREIGN_SCRIPT, "value": 39_000_000},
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

/// BTC text in msat.
fn msat(btc: &str) -> i64 {
    let (whole, frac) = btc.split_once('.').unwrap_or((btc, ""));
    let frac = format!("{frac:0<11}");
    whole.parse::<i64>().unwrap() * BTC + frac.parse::<i64>().unwrap()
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

/// A book directory under the test's temp dir, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kassiber-exchange-txid-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Report readiness of the selected book, and its journals' status.
fn readiness(conn: &Connection) -> (Py, Py) {
    let (context, active) = kassiber_workspace::readiness::scope(conn, None).unwrap();
    let health = kassiber_workspace::readiness::health(conn, &context, active.as_ref()).unwrap();
    let coverage = kassiber_journals::report_blockers::rates_coverage(
        conn,
        &dict([("limit", Py::Int(10.into()))]),
    )
    .unwrap();
    let journals = kassiber_envelope::get(&health, "journals")
        .and_then(|j| kassiber_envelope::get(j, "status"))
        .cloned()
        .unwrap();
    let snapshot = kassiber_journals::report_blockers::snapshot(conn, health, coverage).unwrap();
    let ready = kassiber_envelope::get(&snapshot, "ready").cloned().unwrap();
    (ready, journals)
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
