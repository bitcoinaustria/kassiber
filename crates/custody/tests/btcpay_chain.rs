//! BTCPay on-chain wallet-source sends
//! (docs/reference/custody-resolution.md#btcpay-on-chain-wallet-history):
//! Greenfield's wallet history states only the net amount that left the
//! wallet, so a send naming a transaction another wallet of the book names
//! is never a silent disposal. Each book is the frozen `strike_two_wallets`
//! snapshot with its Strike wallet turned into a BTCPay `BTC-CHAIN` wallet
//! source; the derived row lists are rebuilt from the rows.
use kassiber_custody::{codec, evidence};
use serde_json::{json, Value};

const TXID: &str = "7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a";
const COLD: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
const SAVINGS: &str = "00201863143c14c5166804bd19203356da136c985678cd4d27a1b8c6329604903262";
const CHANGE: &str = "00142222222222222222222222222222222222222222";
const FOREIGN: &str = "00143333333333333333333333333333333333333333";
const SEND: &str = "41bce75f-1313-5d40-b4fd-485cd3223b9d";
const BTCPAY_WALLET: &str = "6379b139-2a24-5e02-b8f5-fe6e154fbd56";
/// The miner fee of the sweeps below, in sat.
const FEE: i64 = 418;
const UNPROVEN: &str = "btcpay_send_unproven";
const DEPENDENT: &str = "transfer_pair_dependency_blocked";

fn base() -> Value {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/fixtures/custody_exchange_txid_stage.json"
    ))
    .unwrap();
    cases
        .into_iter()
        .find(|case| case["case"] == "strike_two_wallets")
        .unwrap()["input"]
        .clone()
}

fn row<'a>(book: &'a mut Value, id: &str) -> &'a mut Value {
    book["transactions"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id}"))
}

fn remove(book: &mut Value, id: &str) {
    book["transactions"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["id"] != id);
}

/// `TXID` spending one BTCPay input of `input` sat into `outputs`.
fn graph(input: i64, outputs: &[(&str, i64)]) -> String {
    graph_spending(FOREIGN, input, outputs)
}

/// `TXID` spending one input of `input` sat paid to `script`.
fn graph_spending(script: &str, input: i64, outputs: &[(&str, i64)]) -> String {
    let vout: Vec<Value> = outputs
        .iter()
        .enumerate()
        .map(|(n, (script, sats))| json!({"n": n, "scriptpubkey": script, "value": sats}))
        .collect();
    json!({"chain": "bitcoin", "network": "main", "observer": "bitcoinrpc", "txid": TXID,
           "vin": [{"prevout": {"scriptpubkey": script, "value": input},
                    "txid": "aa".repeat(32), "vout": 0}],
           "vout": vout})
    .to_string()
}

/// The Strike wallet becomes a BTCPay wallet source configured with
/// `config`; its withdrawal becomes BTCPay's send of `gross` msat naming
/// `TXID`, its fee `fee` msat inside the amount.
fn btcpay(book: &mut Value, config: Value, gross: i64, fee: i64) {
    let config = config.to_string();
    for w in book["wallets"].as_array_mut().unwrap() {
        if w["id"] == BTCPAY_WALLET {
            w["kind"] = json!("custom");
            w["label"] = json!("BTCPay");
            w["config_json"] = json!(config);
        }
    }
    for r in book["transactions"].as_array_mut().unwrap() {
        if r["wallet_id"] == BTCPAY_WALLET {
            r["wallet_kind"] = json!("custom");
            r["wallet_label"] = json!("BTCPay");
            r["config_json"] = json!(config);
            r["counterparty"] = Value::Null;
        }
    }
    let r = row(book, SEND);
    r["amount"] = json!(gross);
    r["fee"] = json!(fee);
    r["amount_includes_fee"] = json!(1);
    r["kind"] = json!("withdrawal");
    r["pricing_source_kind"] = json!("btcpay_wallet_export");
    r["raw_json"] = json!(json!({
        "Amount": format!("-{}", gross as f64 / 1e11), "Comment": "", "Currency": "BTC",
        "Labels": [], "Timestamp": "2024-02-01T10:00:00Z", "TransactionId": TXID,
        "confirmed_at": "2024-02-01T10:00:00Z",
    })
    .to_string());
}

/// The normalized facts the journal loader passes for a BTCPay on-chain
/// wallet source.
fn chain_config() -> Value {
    json!({"chain": "bitcoin", "network": "main", "btcpay_wallet_source": true})
}

/// A batch sweep of 300,000 sat each to Cold and Savings with change back
/// to BTCPay, its fee inside BTCPay's gross.
fn batch_sweep() -> Value {
    let mut book = base();
    btcpay(&mut book, chain_config(), (600_000 + FEE) * 1000, 0);
    let raw = graph(
        650_000 + FEE,
        &[(COLD, 300_000), (CHANGE, 50_000), (SAVINGS, 300_000)],
    );
    for id in ["receipt-Cold", "receipt-Savings"] {
        row(&mut book, id)["raw_json"] = json!(raw);
    }
    book
}

/// Re-stamps observer authority over the changed rows and rebuilds the row
/// lists the store derives from them.
fn finish(book: &mut Value) {
    let configs: std::collections::BTreeMap<String, Value> = book["wallets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            (
                w["id"].as_str().unwrap().to_owned(),
                w["config_json"].clone(),
            )
        })
        .collect();
    let mut observations = Vec::new();
    let mut worklist = Vec::new();
    let mut rates = Vec::new();
    for r in book["transactions"].as_array_mut().unwrap() {
        if !r["observation_quantity_hash"].is_null() {
            let probe = json!({
                "wallet_id": r["wallet_id"], "external_id": r["external_id"],
                "direction": r["direction"], "asset": r["asset"], "amount": r["amount"],
                "fee": r["fee"], "amount_includes_fee": false, "raw_json": r["raw_json"],
            });
            r["observation_graph_hash"] = json!(evidence::graph_hash(&r["raw_json"]).unwrap().0);
            r["observation_quantity_hash"] = json!(evidence::observed_hash(&probe).unwrap().0);
        }
        let config = configs[r["wallet_id"].as_str().unwrap()].clone();
        observations.push(json!({"asset": r["asset"], "id": r["id"], "raw_json": r["raw_json"],
            "wallet_config_json": config, "wallet_id": r["wallet_id"], "wallet_kind": r["wallet_kind"]}));
        let mut item = json!({"wallet_config_json": config});
        for key in [
            "amount",
            "amount_includes_fee",
            "asset",
            "direction",
            "excluded",
            "external_id",
            "fee",
            "id",
            "kind",
            "kind_override",
            "occurred_at",
            "privacy_boundary",
            "profile_id",
            "raw_json",
            "wallet_id",
            "wallet_kind",
            "wallet_label",
        ] {
            item[key] = r[key].clone();
        }
        worklist.push(item);
        let mut rate = json!({});
        for key in [
            "amount",
            "asset",
            "fiat_rate",
            "fiat_rate_exact",
            "fiat_value",
            "fiat_value_exact",
        ] {
            rate[key] = r[key].clone();
        }
        rates.push(rate);
    }
    observations.sort_by_key(|o| o["id"].as_str().unwrap().to_owned());
    rates.sort_by_key(|r| r["amount"].as_i64().unwrap());
    book["book_network"]["observations"] = json!(observations);
    book["gap_worklist"]["rows"] = json!(worklist);
    book["rate_rows"] = json!(rates);
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    /// (source, out transaction, in transaction, out amount, out fee) of
    /// each automatic move.
    moves: Vec<(String, String, String, i64, i64)>,
    /// (reason, transaction) of each hold.
    holds: Vec<(String, String)>,
}

fn run(mut book: Value) -> Outcome {
    finish(&mut book);
    let snapshot = kassiber_custody::parse(&book.to_string()).unwrap();
    let (rows, stages) = kassiber_custody::run_with_rows(&snapshot, true).unwrap();
    let projection = stages
        .finalized_projection
        .unwrap()
        .py(&rows.transactions)
        .unwrap();
    let projection: Value =
        serde_json::from_str(&codec::dumps(&projection, true).unwrap()).unwrap();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut moves: Vec<_> = projection["intra_pairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                text(&p["source"]),
                text(&p["out"]["journal_transaction_id"]),
                text(&p["in"]["journal_transaction_id"]),
                p["out"]["amount"].as_i64().unwrap(),
                p["out"]["fee"].as_i64().unwrap(),
            )
        })
        .collect();
    moves.sort();
    let mut holds: Vec<_> = projection["quarantines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| (text(&q["reason"]), text(&q["transaction_id"])))
        .collect();
    holds.sort();
    Outcome { moves, holds }
}

fn held(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut held: Vec<_> = rows
        .iter()
        .map(|(reason, id)| ((*reason).to_owned(), (*id).to_owned()))
        .collect();
    held.sort();
    held
}

/// Without the sync's provenance a batch sweep to two own wallets is held,
/// with both receipts, instead of a disposal beside two acquisitions.
#[test]
fn btcpay_batch_sweep_without_provenance_is_held() {
    let outcome = run(batch_sweep());
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(
        outcome.holds,
        held(&[
            (UNPROVEN, SEND),
            (DEPENDENT, "receipt-Cold"),
            (DEPENDENT, "receipt-Savings"),
        ])
    );
}

/// A payout whose fee BTCPay knows is held the same way: its outputs are
/// unknown.
#[test]
fn btcpay_batch_payout_with_a_known_fee_is_held() {
    let mut book = batch_sweep();
    row(&mut book, SEND)["fee"] = json!(FEE * 1000);
    let outcome = run(book);
    assert_eq!(
        outcome.holds,
        held(&[
            (UNPROVEN, SEND),
            (DEPENDENT, "receipt-Cold"),
            (DEPENDENT, "receipt-Savings"),
        ])
    );
}

/// A send naming a transaction no other wallet names stays a payment.
#[test]
fn btcpay_send_without_a_counterpart_is_not_held() {
    let mut book = batch_sweep();
    remove(&mut book, "receipt-Cold");
    remove(&mut book, "receipt-Savings");
    assert_eq!(run(book).holds, vec![]);
}

/// A send the owner classified is theirs to decide: not held.
#[test]
fn btcpay_send_the_owner_classified_is_not_held() {
    let mut book = batch_sweep();
    row(&mut book, SEND)["kind_override"] = json!("expense");
    let holds = run(book).holds;
    assert!(
        holds.iter().all(|(reason, _)| reason != UNPROVEN),
        "{holds:?}"
    );
}

/// Only a `custom` wallet the loader marks as a BTCPay on-chain wallet
/// source (not the Bark wallet, a payment ledger or a wallet without BTCPay
/// sync, which the loader leaves unmarked).
#[test]
fn only_btcpay_on_chain_wallet_sources_are_held() {
    let mut book = batch_sweep();
    btcpay(
        &mut book,
        json!({"chain": "bitcoin", "network": "main"}),
        (600_000 + FEE) * 1000,
        0,
    );
    let holds = run(book).holds;
    assert!(
        holds.iter().all(|(reason, _)| reason != UNPROVEN),
        "{holds:?}"
    );
    let mut book = batch_sweep();
    for r in book["transactions"].as_array_mut().unwrap() {
        if r["wallet_id"] == BTCPAY_WALLET {
            r["wallet_kind"] = json!("ledgerlive");
        }
    }
    let holds = run(book).holds;
    assert!(
        holds.iter().all(|(reason, _)| reason != UNPROVEN),
        "{holds:?}"
    );
}

/// The wallet-source fact crosses into custody only as `true`.
#[test]
fn a_btcpay_wallet_source_fact_other_than_true_is_refused() {
    let mut book = batch_sweep();
    btcpay(
        &mut book,
        json!({"chain": "bitcoin", "network": "main", "btcpay_wallet_source": "yes"}),
        (600_000 + FEE) * 1000,
        0,
    );
    finish(&mut book);
    assert!(kassiber_custody::parse(&book.to_string()).is_err());
}

/// A sweep to a Kraken deposit naming its txid, 418 sat short of BTCPay's
/// gross: no observed graph proves the fee, so both rows are held instead
/// of a disposal and a new acquisition.
#[test]
fn btcpay_sweep_to_an_exchange_deposit_is_held() {
    let mut book = batch_sweep();
    remove(&mut book, "receipt-Cold");
    remove(&mut book, "receipt-Savings");
    let kraken = "kraken-wallet";
    let mut wallet = book["wallets"][0].clone();
    wallet["id"] = json!(kraken);
    wallet["kind"] = json!("kraken");
    wallet["label"] = json!("Kraken");
    book["wallets"].as_array_mut().unwrap().push(wallet);
    let mut deposit = row(&mut book, SEND).clone();
    for (key, value) in [
        ("id", json!("deposit")),
        ("fingerprint", json!("fp-deposit")),
        ("wallet_id", json!(kraken)),
        ("wallet_kind", json!("kraken")),
        ("wallet_label", json!("Kraken")),
        (
            "config_json",
            json!(r#"{"chain": "bitcoin", "network": "main"}"#),
        ),
        ("direction", json!("inbound")),
        ("amount", json!(600_000_000)),
        ("fee", json!(0)),
        ("amount_includes_fee", json!(0)),
        ("kind", json!("deposit")),
        ("external_id", json!("kraken:LD1")),
        ("external_id_kind", Value::Null),
        ("occurred_at", json!("2024-02-01T10:40:00Z")),
        (
            "raw_json",
            json!(
                json!({"ledger_id": "LD1", "refid": "FD1", "type": "deposit",
                         "asset": "XXBT", "amount": "0.006", "fee": "0", "txid": TXID})
                .to_string()
            ),
        ),
    ] {
        deposit[key] = value;
    }
    book["transactions"].as_array_mut().unwrap().push(deposit);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(
        outcome.holds,
        held(&[(UNPROVEN, SEND), (DEPENDENT, "deposit")])
    );
}

/// The BTCPay sync's marker on each row's raw object, and the journal
/// loader's row-bound record of each row as it now reads (call last).
fn synced(book: &mut Value, ids: &[&str]) {
    let mut records = Vec::new();
    for id in ids {
        let r = row(book, id);
        let mut raw: Value = serde_json::from_str(r["raw_json"].as_str().unwrap()).unwrap();
        raw["_kassiber_provenance"] = json!({"import_source": "btcpay"});
        r["raw_json"] = json!(raw.to_string());
        records.push(json!({
            "transaction_id": id,
            "observed_hash": evidence::observed_hash(r).unwrap().0,
            "graph_hash": evidence::graph_hash(&r["raw_json"]).unwrap().0,
        }));
    }
    book["bark_sync_provenance"] = json!(records);
}

const MOVE: &str = "btcpay_txid_exact";

fn moved(rows: &[(&str, &str, i64, i64)]) -> Vec<(String, String, String, i64, i64)> {
    let mut moved: Vec<_> = rows
        .iter()
        .map(|(out, incoming, amount, fee)| {
            (
                MOVE.to_owned(),
                (*out).to_owned(),
                (*incoming).to_owned(),
                *amount,
                *fee,
            )
        })
        .collect();
    moved.sort();
    moved
}

/// One receipt in Cold for the whole sweep.
fn single_sweep(outputs: &[(&str, i64)], gross: i64) -> Value {
    let mut book = base();
    btcpay(&mut book, chain_config(), gross, 0);
    remove(&mut book, "receipt-Savings");
    let input: i64 = outputs.iter().map(|(_, sats)| sats).sum::<i64>() + FEE;
    let r = row(&mut book, "receipt-Cold");
    r["amount"] = json!(600_000_000);
    r["raw_json"] = json!(graph(input, outputs));
    book
}

/// A batch sweep to Cold and Savings moves to both, splitting the move
/// across the wallets; the miner fee its graph proves books once.
#[test]
fn btcpay_batch_sweep_moves_to_both_wallets_with_its_fee() {
    let mut book = batch_sweep();
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(outcome.holds, vec![]);
    assert_eq!(
        outcome.moves,
        moved(&[
            (SEND, "receipt-Cold", 300_000_000, FEE * 1000),
            (SEND, "receipt-Savings", 300_000_000, 0),
        ])
    );
}

/// A manual sweep to one own wallet, its fee unknown to BTCPay.
#[test]
fn btcpay_sweep_to_one_wallet_moves_with_its_fee() {
    let mut book = single_sweep(&[(COLD, 600_000), (CHANGE, 50_000)], (600_000 + FEE) * 1000);
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(outcome.holds, vec![]);
    assert_eq!(
        outcome.moves,
        moved(&[(SEND, "receipt-Cold", 600_000_000, FEE * 1000)])
    );
}

/// A payout whose fee BTCPay's payouts told it moves the same way when the
/// graph's miner fee is that fee.
#[test]
fn btcpay_payout_with_a_known_fee_moves() {
    let mut book = single_sweep(&[(COLD, 600_000), (CHANGE, 50_000)], (600_000 + FEE) * 1000);
    row(&mut book, SEND)["fee"] = json!(FEE * 1000);
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(outcome.holds, vec![]);
    assert_eq!(
        outcome.moves,
        moved(&[(SEND, "receipt-Cold", 600_000_000, FEE * 1000)])
    );
    // A stated fee the graph does not prove keeps the hold.
    let mut book = single_sweep(&[(COLD, 600_000), (CHANGE, 50_000)], (600_000 + FEE) * 1000);
    row(&mut book, SEND)["fee"] = json!((FEE + 1) * 1000);
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(
        outcome.holds,
        held(&[("recorded_transfer_authority_conflict", SEND)])
    );
}

/// A send that also paid someone else, or whose gross is a sat off what
/// the graph proves, is not exact: held, never a move or a disposal.
#[test]
fn btcpay_send_not_exactly_the_owned_outputs_and_fee_is_held() {
    // 100,000 sat to a third party inside BTCPay's gross.
    let mut book = single_sweep(
        &[(COLD, 600_000), (CHANGE, 50_000), (FOREIGN, 100_000)],
        (700_000 + FEE) * 1000,
    );
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(
        outcome.holds,
        held(&[("recorded_transfer_authority_conflict", SEND)])
    );
    let mut book = single_sweep(
        &[(COLD, 600_000), (CHANGE, 50_000)],
        (600_000 + FEE) * 1000 + 1000,
    );
    synced(&mut book, &[SEND]);
    assert_eq!(run(book).moves, vec![]);
    // In a batch the same send is held by its own rule.
    let mut book = batch_sweep();
    row(&mut book, SEND)["amount"] = json!((600_000 + FEE) * 1000 + 1000);
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(
        outcome.holds,
        held(&[
            (UNPROVEN, SEND),
            (DEPENDENT, "receipt-Cold"),
            (DEPENDENT, "receipt-Savings"),
        ])
    );
}

/// Only the sync's row-bound provenance links: a record whose hashes no
/// longer match the row, or a raw object without the sync's marker, never
/// does.
#[test]
fn btcpay_row_without_sync_provenance_is_not_linked() {
    // The raw object changed after the loader recorded it (still marked,
    // amounts still exact).
    let mut book = batch_sweep();
    synced(&mut book, &[SEND]);
    let r = row(&mut book, SEND);
    let mut raw: Value = serde_json::from_str(r["raw_json"].as_str().unwrap()).unwrap();
    raw["Comment"] = json!("edited");
    r["raw_json"] = json!(raw.to_string());
    assert_eq!(run(book).moves, vec![]);
    // The row's quantities changed after the loader recorded them, to a
    // fee the graph would still prove.
    let mut book = batch_sweep();
    synced(&mut book, &[SEND]);
    row(&mut book, SEND)["fee"] = json!(FEE * 1000);
    assert_eq!(run(book).moves, vec![]);
    let mut book = batch_sweep();
    synced(&mut book, &[SEND]);
    let raw = json!({"Amount": "-0.00600418", "TransactionId": TXID}).to_string();
    let record = &mut book["bark_sync_provenance"][0];
    let r = json!({"raw_json": raw});
    record["graph_hash"] = json!(evidence::graph_hash(&r["raw_json"]).unwrap().0);
    row(&mut book, SEND)["raw_json"] = json!(raw);
    assert_eq!(run(book).moves, vec![]);
}

/// Dismissing one leg undoes the whole move: the send is held again.
#[test]
fn btcpay_dismissed_leg_undoes_the_move() {
    let mut book = batch_sweep();
    synced(&mut book, &[SEND]);
    let workspace = row(&mut book, SEND)["workspace_id"].clone();
    book["pair_dismissals"] = json!([{
        "created_at": "2026-11-05T00:00:00Z", "expires_at": "2036-11-03T00:00:00Z",
        "id": "undo", "in_transaction_id": "receipt-Savings", "out_transaction_id": SEND,
        "profile_id": book["profile"]["id"].clone(), "workspace_id": workspace,
        "reason": "Automatic pairing undone from custody lineage",
    }]);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert!(
        outcome
            .holds
            .contains(&(UNPROVEN.to_owned(), SEND.to_owned())),
        "{:?}",
        outcome.holds
    );
}

/// An owned wallet's observed send to BTCPay moves to the BTCPay receipt
/// when everything it moved out of the book is BTCPay's receipt.
#[test]
fn btcpay_receipt_from_an_owned_send_moves() {
    let mut book = base();
    btcpay(&mut book, chain_config(), 600_000_000, 0);
    remove(&mut book, "receipt-Savings");
    let r = row(&mut book, SEND);
    r["direction"] = json!("inbound");
    r["amount_includes_fee"] = json!(0);
    r["kind"] = json!("deposit");
    r["occurred_at"] = json!("2024-02-01T11:00:00Z");
    let r = row(&mut book, "receipt-Cold");
    r["direction"] = json!("outbound");
    r["amount"] = json!(600_000_000);
    r["fee"] = json!(FEE * 1000);
    r["raw_json"] = json!(graph_spending(
        COLD,
        1_000_000,
        &[(CHANGE, 600_000), (COLD, 400_000 - FEE)]
    ));
    synced(&mut book, &[SEND]);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        moved(&[("receipt-Cold", SEND, 600_000_000, FEE * 1000)]),
        "{:?}",
        outcome.holds
    );
}
