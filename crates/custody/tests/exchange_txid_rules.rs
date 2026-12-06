//! Exact exchange movements by txid beyond the frozen Strike and River cases
//! (docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid):
//! Bitfinex and Bitcoin.de rows, split payouts across owned outputs and
//! wallets, and deposits from an owned wallet. Each book is the frozen
//! `strike_two_wallets` snapshot with its rows rewritten; the derived row
//! lists the store would write beside them are rebuilt from the rows.
use kassiber_custody::{codec, evidence};
use serde_json::{json, Value};

const TXID: &str = "7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a";
const DEPOSIT_TXID: &str = "5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b";
const COLD: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
const SAVINGS: &str = "00201863143c14c5166804bd19203356da136c985678cd4d27a1b8c6329604903262";
const FOREIGN: &str = "00142222222222222222222222222222222222222222";
const OTHER: &str = "00143333333333333333333333333333333333333333";
const PLATFORM: &str = "41bce75f-1313-5d40-b4fd-485cd3223b9d";
const PLATFORM_WALLET: &str = "6379b139-2a24-5e02-b8f5-fe6e154fbd56";

/// The frozen `strike_two_wallets` book: a Strike buy, a 600,000 sat
/// withdrawal (10,000 sat fee) naming `TXID`, and receipts of 300,000 sat
/// each in Cold and Savings.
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

/// A raw observer graph whose inputs spend outputs of `prev`.
fn graph_from(txid: &str, prev: &str, inputs: &[(&str, i64)], outputs: &[(&str, i64)]) -> String {
    let vin: Vec<Value> = inputs
        .iter()
        .enumerate()
        .map(|(n, (script, sats))| {
            json!({"prevout": {"scriptpubkey": script, "value": sats}, "txid": prev, "vout": n})
        })
        .collect();
    let vout: Vec<Value> = outputs
        .iter()
        .enumerate()
        .map(|(n, (script, sats))| json!({"n": n, "scriptpubkey": script, "value": sats}))
        .collect();
    json!({"chain": "bitcoin", "network": "main", "observer": "bitcoinrpc",
           "txid": txid, "vin": vin, "vout": vout})
    .to_string()
}

/// A raw observer graph spending the exchange's own (foreign) coins.
fn graph(txid: &str, inputs: &[(&str, i64)], outputs: &[(&str, i64)]) -> String {
    graph_from(txid, &"aa".repeat(32), inputs, outputs)
}

/// `graph` as compatibility Electrum stores it
/// (`wallets::acquisition::decode_transaction`, `normalize_graph`, then
/// `bitcoin_records::from_electrum_history`): no txid or chain in the graph
/// (the row's typed txid names it), and each output's decoder `value_sats` a
/// float beside the normalized integer `value`.
fn electrum(raw: &str) -> String {
    let graph: Value = serde_json::from_str(raw).unwrap();
    let vout: Vec<Value> = graph["vout"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            let sats = o["value"].as_i64().unwrap();
            json!({"n": o["n"], "script_hex": o["scriptpubkey"], "scriptpubkey": o["scriptpubkey"],
                   "value": sats, "value_sats": sats as f64})
        })
        .collect();
    let vin: Vec<Value> = graph["vin"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| json!({"prevout": i["prevout"], "sequence": 4294967293_u32, "txid": i["txid"], "vout": i["vout"]}))
        .collect();
    let total: i64 = vout.iter().map(|o| o["value"].as_i64().unwrap()).sum();
    json!({"_kassiber_electrum_graph": {"kind": "bitcoin_electrum", "version": 2},
           "locktime": 0, "status": {"confirmed": true}, "total_output_sats": total as f64,
           "version": 2, "vin": vin, "vout": vout})
    .to_string()
}

/// A receipt (or send) row observed by the wallet's own backend.
fn observed<'a>(
    book: &'a mut Value,
    id: &str,
    wallet: &str,
    label: &str,
    raw: String,
) -> &'a mut Value {
    let mut template = row(book, "receipt-Cold").clone();
    template["id"] = json!(id);
    template["fingerprint"] = json!(format!("fp-{id}"));
    template["observation_application_revision"] = json!(format!("test:{id}"));
    template["wallet_id"] = json!(wallet);
    template["wallet_label"] = json!(label);
    template["raw_json"] = json!(raw);
    let rows = book["transactions"].as_array_mut().unwrap();
    rows.push(template);
    rows.last_mut().unwrap()
}

fn cold(book: &Value) -> String {
    wallet(book, "Cold")
}
fn wallet(book: &Value, label: &str) -> String {
    book["wallets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["label"] == label)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The platform wallet becomes `kind`, its withdrawal naming `TXID` the way
/// that platform's importer stores it.
fn platform(book: &mut Value, shape: &str, amount_msat: i64) {
    // `<kind>-legacy` stores a row as earlier builds stored it.
    let kind = shape.strip_suffix("-legacy").unwrap_or(shape);
    let kind = kind.strip_suffix("-liquid").unwrap_or(kind);
    for w in book["wallets"].as_array_mut().unwrap() {
        if w["id"] == PLATFORM_WALLET {
            w["kind"] = json!(kind);
            w["label"] = json!(kind);
        }
    }
    for r in book["transactions"].as_array_mut().unwrap() {
        if r["wallet_id"] == PLATFORM_WALLET {
            r["wallet_kind"] = json!(kind);
            r["wallet_label"] = json!(kind);
        }
    }
    let r = row(book, PLATFORM);
    r["amount"] = json!(amount_msat);
    match shape {
        // `exchange_api/bitfinex/mapping.rs`: the movement id is the
        // identity, the txid travels in raw_json.
        "bitfinex" => {
            r["external_id"] = json!("bitfinex:movement:1");
            r["external_id_kind"] = Value::Null;
            r["raw_json"] = json!(json!({"movement": {"ID": 1}, "txid": TXID}).to_string());
        }
        // `exchange_api/bitcoinde.rs`: the balance position is the identity.
        "bitcoinde" => {
            r["external_id"] = json!("bitcoinde:20240201T100000Z:1:0");
            r["external_id_kind"] = Value::Null;
            r["raw_json"] = json!(json!({"txid": TXID, "ledger": {"type": "payout"}}).to_string());
        }
        // `exchange_api/coinos.rs`: the payment id is the identity, the
        // txid of an on-chain payment travels in raw_json.
        "coinos" => {
            r["external_id"] = json!("coinos:00000000-0000-4000-8000-000000000004");
            r["external_id_kind"] = Value::Null;
            r["raw_json"] = json!(json!({"id": "00000000-0000-4000-8000-000000000004",
                "type": "bitcoin", "amount": -600_000, "fee": 6000, "ourfee": 4000,
                "confirmed": true, "txid": TXID})
            .to_string());
        }
        // A Coinos Liquid payment: its Liquid txid is kept apart and the row
        // is marked with the Liquid rail.
        "coinos-liquid" => {
            r["external_id"] = json!("coinos:00000000-0000-4000-8000-000000000006");
            r["external_id_kind"] = Value::Null;
            r["raw_json"] = json!(json!({"id": "00000000-0000-4000-8000-000000000006",
                "type": "liquid", "amount": -600_000, "fee": 10_000, "ourfee": 0,
                "confirmed": true, "liquid_txid": TXID, "normalized_network": "liquid"})
            .to_string());
        }
        // `exchange_api/kraken.rs`: the ledger row is the identity; the
        // txid its funding status confirmed travels in raw_json.
        "kraken" => {
            r["external_id"] = json!("kraken:LWD1");
            r["external_id_kind"] = Value::Null;
            r["raw_json"] = json!(json!({"ledger_id": "LWD1", "refid": "FWD1",
                "type": "withdrawal", "asset": "XXBT", "amount": "-0.006",
                "fee": "0.0001", "txid": TXID})
            .to_string());
        }
        // `exchange_api/binance.rs`: Binance's movement id is the identity;
        // the raw row names the transfer rail, and an on-chain one its txid.
        "binance" => {
            r["external_id"] = json!("4711");
            r["external_id_kind"] = Value::Null;
            r["raw_json"] = json!(json!({"coin": "BTC", "network": "BTC", "status": 6,
                "amount": "0.006", "transactionFee": "0.0001", "transferType": 0,
                "id": "4711", "txId": TXID, "txid": TXID})
            .to_string());
        }
        // Earlier builds stored a Binance movement under its txId.
        "binance-legacy" => {
            r["external_id"] = json!(TXID);
            r["external_id_kind"] = json!("txid");
            r["raw_json"] = json!(json!({"coin": "BTC", "network": "BTC", "status": 6,
                "amount": "0.006", "transactionFee": "0.0001", "transferType": 0,
                "id": "4711", "txId": TXID})
            .to_string());
        }
        _ => {}
    }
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

struct Outcome {
    /// (out transaction, in transaction, out amount, out fee) of each
    /// automatic exchange move.
    moves: Vec<(String, String, i64, i64)>,
    /// (reason, transaction) of each hold.
    holds: Vec<(String, String)>,
    /// (out transaction, in transaction) of each recorded-counterpart move.
    recorded: Vec<(String, String)>,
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
        .filter(|p| p["source"] == "exchange_txid_exact")
        .map(|p| {
            (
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
    let mut recorded: Vec<_> = projection["intra_pairs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["source"] == "exchange_recorded_counterpart")
        .map(|p| {
            (
                text(&p["out"]["journal_transaction_id"]),
                text(&p["in"]["journal_transaction_id"]),
            )
        })
        .collect();
    recorded.sort();
    Outcome {
        moves,
        holds,
        recorded,
    }
}

/// "Undo pairing": the desktop's longest dismissal of one automatic move.
fn dismiss(book: &mut Value, out_id: &str, in_id: &str) {
    let workspace = row(book, PLATFORM)["workspace_id"].clone();
    book["pair_dismissals"] = json!([{
        "created_at": "2026-11-05T00:00:00Z", "expires_at": "2036-11-03T00:00:00Z",
        "id": format!("undo-{in_id}"), "in_transaction_id": in_id, "out_transaction_id": out_id,
        "profile_id": book["profile"]["id"].clone(), "workspace_id": workspace,
        "reason": "Automatic pairing undone from custody lineage",
    }]);
}

fn conflict(id: &str) -> Vec<(String, String)> {
    vec![("recorded_transfer_authority_conflict".into(), id.into())]
}

/// One receipt in Cold for the whole withdrawal; the exchange's batch also
/// pays another customer.
fn single_receipt(book: &mut Value) {
    remove(book, "receipt-Savings");
    let r = row(book, "receipt-Cold");
    r["amount"] = json!(600_000_000);
    r["raw_json"] = json!(graph(
        TXID,
        &[(FOREIGN, 10_000_000)],
        &[(COLD, 600_000), (OTHER, 3_000_000)]
    ));
}

#[test]
fn bitfinex_withdrawal_naming_its_txid_moves_exactly() {
    let mut book = base();
    platform(&mut book, "bitfinex", 600_000_000);
    single_receipt(&mut book);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![(
            PLATFORM.into(),
            "receipt-Cold".into(),
            600_000_000,
            10_000_000
        )]
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn bitcoinde_withdrawal_naming_its_txid_moves_exactly() {
    let mut book = base();
    platform(&mut book, "bitcoinde", 600_000_000);
    single_receipt(&mut book);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![(
            PLATFORM.into(),
            "receipt-Cold".into(),
            600_000_000,
            10_000_000
        )]
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn coinos_withdrawal_naming_its_txid_moves_exactly() {
    let mut book = base();
    platform(&mut book, "coinos", 600_000_000);
    single_receipt(&mut book);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![(
            PLATFORM.into(),
            "receipt-Cold".into(),
            600_000_000,
            10_000_000
        )]
    );
    assert_eq!(outcome.holds, vec![]);
}

/// A Coinos Liquid payment never takes the Bitcoin transaction its Liquid
/// txid happens to equal.
#[test]
fn a_coinos_liquid_payment_never_moves_to_a_bitcoin_receipt() {
    let mut book = base();
    platform(&mut book, "coinos-liquid", 600_000_000);
    single_receipt(&mut book);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.recorded, vec![]);
}

#[test]
fn kraken_and_binance_withdrawals_naming_their_txid_move_exactly() {
    for kind in ["kraken", "binance", "binance-legacy"] {
        let mut book = base();
        platform(&mut book, kind, 600_000_000);
        single_receipt(&mut book);
        let outcome = run(book);
        assert_eq!(
            outcome.moves,
            vec![(
                PLATFORM.into(),
                "receipt-Cold".into(),
                600_000_000,
                10_000_000
            )],
            "{kind}"
        );
        assert_eq!(outcome.holds, vec![], "{kind}");
    }
}

#[test]
fn kraken_withdrawal_whose_amount_is_not_the_receipt_is_held() {
    // The funding status gives a Kraken row its txid by refid, without
    // comparing amounts: a row that is gross (fee included) or short of
    // what the owned receipt shows is held for review, never booked as a
    // sale and a new purchase.
    for amount in [610_000_000, 590_000_000] {
        let mut book = base();
        platform(&mut book, "kraken", amount);
        single_receipt(&mut book);
        let outcome = run(book);
        assert_eq!(outcome.moves, vec![], "{amount}");
        assert_eq!(outcome.holds, conflict(PLATFORM), "{amount}");
    }
}

#[test]
fn binance_internal_transfers_never_pair_by_txid() {
    // A token network never reaches custody: the import leaves it out.
    let rewrite = |raw: Value| {
        let mut book = base();
        platform(&mut book, "binance", 600_000_000);
        single_receipt(&mut book);
        row(&mut book, PLATFORM)["raw_json"] = json!(raw.to_string());
        book
    };
    // Binance's own reading of the same row: on chain, it pairs, on its
    // former native-segwit rail too.
    // As the importer stores it: the txid also as `raw_json.txid`.
    let on_chain =
        json!({"coin": "BTC", "network": "BTC", "txId": TXID, "txid": TXID, "transferType": 0});
    assert_eq!(run(rewrite(on_chain.clone())).moves.len(), 1);
    let mut segwit = on_chain.clone();
    segwit["network"] = json!("SEGWITBTC");
    assert_eq!(run(rewrite(segwit)).moves.len(), 1);
    // The evidence scope reads the `BTC` rail as mainnet for every row on
    // it: on chain, internal between Binance accounts, or without a txid
    // (which the amount-and-time links then consider). Another rail stays
    // unscoped.
    let evidence = |raw: &Value| {
        kassiber_custody::evidence::scope(&json!({"wallet_kind": "binance", "asset": "BTC",
            "raw_json": raw.to_string()}))
        .ok()
    };
    let main = Some(("bitcoin".into(), "main".into()));
    assert_eq!(evidence(&on_chain), main);
    let mut internal = on_chain.clone();
    internal["transferType"] = json!(1);
    assert_eq!(evidence(&internal), main);
    let mut without_txid = on_chain.clone();
    without_txid.as_object_mut().unwrap().remove("txId");
    assert_eq!(evidence(&without_txid), main);
    // Lightning is bitcoin on mainnet, off chain: scoped, never paired by
    // the hash it names, never by amount and time (its
    // `normalized_network`).
    let mut lightning = on_chain.clone();
    lightning["network"] = json!("LIGHTNING");
    lightning["normalized_network"] = json!("lightning");
    assert_eq!(evidence(&lightning), main);
    let outcome = run(rewrite(lightning.clone()));
    assert_eq!(outcome.moves, vec![]);
    assert!(
        !outcome.holds.contains(&conflict(PLATFORM)[0]),
        "{:?}",
        outcome.holds
    );
    let mut token = on_chain.clone();
    token["network"] = json!("BSC");
    assert_eq!(evidence(&token), None);
    // Scoped on mainnet, an internal transfer still takes no chain identity
    // from a txid-shaped id; the on-chain row does.
    let namespace = |raw: &Value| {
        kassiber_custody::evidence::event_key(&json!({"wallet_kind": "binance", "asset": "BTC",
            "wallet_id": "w-binance", "external_id": TXID, "external_id_kind": "txid",
            "raw_json": raw.to_string()}))
        .unwrap()
        .native_namespace
    };
    assert_eq!(namespace(&on_chain), "chain");
    assert_ne!(namespace(&internal), "chain");
    assert_ne!(namespace(&lightning), "chain");
    // A row naming no rail is not known to be on chain: a legacy row stored
    // under its typed txid takes no chain identity either (2026-12-01).
    let mut unnamed = on_chain.clone();
    unnamed.as_object_mut().unwrap().remove("network");
    assert_ne!(namespace(&unnamed), "chain");
    assert_eq!(run(rewrite(unnamed)).moves, vec![]);
    let mut segwit = on_chain.clone();
    segwit["network"] = json!("SEGWITBTC");
    assert_eq!(namespace(&segwit), "chain");
    // Nor does the physical scope give it one; the on-chain row has it.
    let physical = |raw: &Value| {
        kassiber_custody::journal_support::onchain_scope(&json!({"wallet_kind": "binance",
            "asset": "BTC", "external_id": TXID, "external_id_kind": "txid",
            "raw_json": raw.to_string()}))
    };
    assert!(physical(&on_chain).is_some());
    assert_eq!(physical(&internal), None);
    // An internal transfer never pairs by txid, whether `network` is `BTC`,
    // absent or `main`.
    for network in [json!("BTC"), Value::Null, json!("main")] {
        for (key, value) in [
            // A transfer between Binance accounts, even naming a txid-shaped id.
            ("transferType", json!(1)),
            ("txId", json!(format!("Off-chain transfer {}", &TXID[..20]))),
            ("transferType", json!("1")),
        ] {
            let mut raw = on_chain.clone();
            raw[key] = value.clone();
            if key == "txId" {
                // The importer copies only a real txid into `txid`.
                raw.as_object_mut().unwrap().remove("txid");
            }
            if network.is_null() {
                raw.as_object_mut().unwrap().remove("network");
            } else {
                raw["network"] = network.clone();
            }
            let outcome = run(rewrite(raw));
            assert_eq!(outcome.moves, vec![], "network={network} {key}={value}");
            assert!(
                !outcome.holds.contains(&conflict(PLATFORM)[0]),
                "network={network} {key}={value}: {:?}",
                outcome.holds
            );
        }
    }
}

#[test]
fn exchange_split_payout_to_two_wallets_moves_each_receipt_and_the_fee_once() {
    let mut book = base();
    platform(&mut book, "bitfinex", 750_000_000);
    let r = row(&mut book, "receipt-Cold");
    r["amount"] = json!(500_000_000);
    let raw = graph(
        TXID,
        &[(FOREIGN, 10_000_000)],
        &[(COLD, 500_000), (SAVINGS, 250_000), (OTHER, 1_000_000)],
    );
    r["raw_json"] = json!(raw);
    let r = row(&mut book, "receipt-Savings");
    r["amount"] = json!(250_000_000);
    r["raw_json"] = json!(raw);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![
            (
                PLATFORM.into(),
                "receipt-Cold".into(),
                500_000_000,
                10_000_000
            ),
            (PLATFORM.into(), "receipt-Savings".into(), 250_000_000, 0),
        ]
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn exchange_split_payout_to_two_outputs_of_one_wallet_moves_once() {
    let mut book = base();
    platform(&mut book, "bitcoinde", 600_000_000);
    remove(&mut book, "receipt-Savings");
    let r = row(&mut book, "receipt-Cold");
    r["amount"] = json!(600_000_000);
    r["raw_json"] = json!(graph(
        TXID,
        &[(FOREIGN, 10_000_000)],
        &[(COLD, 400_000), (OTHER, 1_000_000), (COLD, 200_000)]
    ));
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![(
            PLATFORM.into(),
            "receipt-Cold".into(),
            600_000_000,
            10_000_000
        )]
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn exchange_split_payout_that_does_not_add_up_keeps_its_hold() {
    // The receipts add up to the row, but Savings's output is short of its
    // receipt: the outputs do not add up to the platform row.
    let mut book = base();
    platform(&mut book, "strike", 600_000_000);
    let raw = graph(
        TXID,
        &[(FOREIGN, 10_000_000)],
        &[(COLD, 300_000), (SAVINGS, 290_000), (OTHER, 1_000_000)],
    );
    row(&mut book, "receipt-Cold")["raw_json"] = json!(raw);
    row(&mut book, "receipt-Savings")["raw_json"] = json!(raw);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.holds, conflict(PLATFORM));
}

#[test]
fn exchange_split_payout_whose_receipts_are_not_their_outputs_keeps_its_hold() {
    // Outputs and receipts each add up to the row, but Cold's receipt is not
    // Cold's output.
    let mut book = base();
    platform(&mut book, "strike", 600_000_000);
    row(&mut book, "receipt-Cold")["amount"] = json!(400_000_000);
    row(&mut book, "receipt-Savings")["amount"] = json!(200_000_000);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.holds, conflict(PLATFORM));
}

#[test]
fn exchange_split_payout_whose_receipts_exceed_the_row_keeps_its_hold() {
    // Exact outputs, but the platform row names less than they pay: neither
    // a move nor a disposal, but a report-blocking hold.
    let mut book = base();
    platform(&mut book, "strike", 500_000_000);
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.holds, conflict(PLATFORM));
}

#[test]
fn undoing_one_leg_of_a_split_payout_restores_the_hold() {
    let mut book = base();
    dismiss(&mut book, PLATFORM, "receipt-Cold");
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.holds, conflict(PLATFORM));
}

/// Cold spends its 300,000 sat receipt, sends `paid` (each to its own
/// output) and keeps the rest as change; the platform credits `credited` in
/// one deposit row per amount.
fn deposit(paid: &[(&str, i64)], credited: &[i64]) -> Value {
    let mut book = base();
    let cold = cold(&book);
    let fee = 1_000;
    let spent: i64 = paid.iter().map(|(_, sats)| sats).sum();
    let mut outputs = paid.to_vec();
    outputs.push((COLD, 300_000 - spent - fee));
    let raw = graph_from(DEPOSIT_TXID, TXID, &[(COLD, 300_000)], &outputs);
    let send = observed(&mut book, "send-Cold", &cold, "Cold", raw);
    send["direction"] = json!("outbound");
    send["amount"] = json!(spent * 1000);
    send["fee"] = json!(fee * 1000);
    send["external_id"] = json!(DEPOSIT_TXID);
    send["occurred_at"] = json!("2024-03-01T10:00:00Z");
    for (n, amount) in credited.iter().enumerate() {
        let mut credit = row(&mut book, PLATFORM).clone();
        credit["id"] = json!(format!("deposit-{n}"));
        credit["fingerprint"] = json!(format!("fp-deposit-{n}"));
        credit["direction"] = json!("inbound");
        credit["kind"] = json!("deposit");
        credit["amount"] = json!(amount);
        credit["fee"] = json!(0);
        credit["external_id"] = json!(DEPOSIT_TXID);
        credit["external_id_kind"] = json!("txid");
        credit["raw_json"] = json!(json!({"Transaction Hash": DEPOSIT_TXID}).to_string());
        credit["occurred_at"] = json!("2024-03-01T11:00:00Z");
        book["transactions"].as_array_mut().unwrap().push(credit);
    }
    book
}

#[test]
fn exchange_deposit_crediting_all_of_an_owned_send_moves_exactly() {
    let outcome = run(deposit(&[(FOREIGN, 200_000)], &[200_000_000]));
    assert!(
        outcome.moves.contains(&(
            "send-Cold".into(),
            "deposit-0".into(),
            200_000_000,
            1_000_000
        )),
        "{:?}",
        outcome.moves
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn exchange_deposit_beside_another_payment_keeps_its_hold() {
    let outcome = run(deposit(
        &[(FOREIGN, 200_000), (OTHER, 50_000)],
        &[200_000_000],
    ));
    assert!(outcome.moves.iter().all(|m| m.0 != "send-Cold"));
    assert_eq!(outcome.holds, conflict("deposit-0"));
}

#[test]
fn exchange_deposit_credited_by_two_platform_rows_keeps_its_hold() {
    // Two platforms each credit half of the send: today's fan-out hold.
    let mut book = deposit(&[(FOREIGN, 200_000)], &[100_000_000, 100_000_000]);
    let mut other = book["wallets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == PLATFORM_WALLET)
        .unwrap()
        .clone();
    other["id"] = json!("bitfinex-wallet");
    other["kind"] = json!("bitfinex");
    other["label"] = json!("Bitfinex");
    book["wallets"].as_array_mut().unwrap().push(other);
    let credit = row(&mut book, "deposit-1");
    credit["wallet_id"] = json!("bitfinex-wallet");
    credit["wallet_kind"] = json!("bitfinex");
    credit["wallet_label"] = json!("Bitfinex");
    let outcome = run(book);
    assert!(outcome.moves.iter().all(|m| m.0 != "send-Cold"));
    assert!(
        outcome
            .holds
            .iter()
            .any(|(reason, _)| reason == "recorded_transfer_authority_conflict"),
        "{:?}",
        outcome.holds
    );
    // Two credits in one platform wallet are no fan-out either: neither
    // pairs, and both stay held.
    let outcome = run(deposit(&[(FOREIGN, 200_000)], &[100_000_000, 100_000_000]));
    assert!(outcome.moves.iter().all(|m| m.0 != "send-Cold"));
    assert_eq!(
        outcome.holds,
        [conflict("deposit-0"), conflict("deposit-1")].concat()
    );
}

#[test]
fn exchange_deposit_whose_credits_do_not_add_up_keeps_its_hold() {
    // Two credits in one platform wallet for less than the send: no move,
    // no fan-out, and no disposal; the quantity check holds every row.
    let outcome = run(deposit(&[(FOREIGN, 200_000)], &[100_000_000, 90_000_000]));
    assert!(outcome.moves.iter().all(|m| m.0 != "send-Cold"));
    let held: Vec<_> = outcome.holds.iter().map(|(_, id)| id.as_str()).collect();
    assert_eq!(held, ["deposit-0", "deposit-1", "send-Cold"]);
}

#[test]
fn undoing_an_exchange_deposit_restores_its_hold() {
    let mut book = deposit(&[(FOREIGN, 200_000)], &[200_000_000]);
    dismiss(&mut book, "send-Cold", "deposit-0");
    let outcome = run(book);
    assert!(outcome.moves.iter().all(|m| m.0 != "send-Cold"));
    assert_eq!(outcome.holds, conflict("deposit-0"));
}

/// Every receipt and send below is a compatibility Electrum row; the owner's
/// rule is that every way of adding a wallet books the same.
fn electrum_rows(book: &mut Value, ids: &[&str]) {
    for id in ids {
        let r = row(book, id);
        let raw = electrum(r["raw_json"].as_str().unwrap());
        r["raw_json"] = json!(raw);
        r["observation_observer_kinds_json"] = json!("[\"electrum\"]");
    }
}

#[test]
fn compatibility_electrum_receipts_move_like_any_observer() {
    // One Strike withdrawal to one receipt.
    let mut book = base();
    platform(&mut book, "strike", 600_000_000);
    single_receipt(&mut book);
    electrum_rows(&mut book, &["receipt-Cold"]);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![(
            PLATFORM.into(),
            "receipt-Cold".into(),
            600_000_000,
            10_000_000
        )]
    );
    assert_eq!(outcome.holds, vec![]);

    // A split payout to two wallets.
    let mut book = base();
    platform(&mut book, "bitfinex", 750_000_000);
    let raw = graph(
        TXID,
        &[(FOREIGN, 10_000_000)],
        &[(COLD, 500_000), (SAVINGS, 250_000), (OTHER, 1_000_000)],
    );
    row(&mut book, "receipt-Cold")["amount"] = json!(500_000_000);
    row(&mut book, "receipt-Cold")["raw_json"] = json!(raw);
    row(&mut book, "receipt-Savings")["amount"] = json!(250_000_000);
    row(&mut book, "receipt-Savings")["raw_json"] = json!(raw);
    electrum_rows(&mut book, &["receipt-Cold", "receipt-Savings"]);
    let outcome = run(book);
    assert_eq!(
        outcome.moves,
        vec![
            (
                PLATFORM.into(),
                "receipt-Cold".into(),
                500_000_000,
                10_000_000
            ),
            (PLATFORM.into(), "receipt-Savings".into(), 250_000_000, 0),
        ]
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn compatibility_electrum_deposit_moves_like_any_observer() {
    let mut book = deposit(&[(FOREIGN, 200_000)], &[200_000_000]);
    electrum_rows(&mut book, &["send-Cold"]);
    let outcome = run(book);
    assert!(
        outcome.moves.contains(&(
            "send-Cold".into(),
            "deposit-0".into(),
            200_000_000,
            1_000_000
        )),
        "{:?}",
        outcome.moves
    );
    assert_eq!(outcome.holds, vec![]);
}

#[test]
fn a_float_value_that_is_not_the_exact_integer_keeps_the_hold() {
    let mut book = base();
    platform(&mut book, "strike", 600_000_000);
    single_receipt(&mut book);
    electrum_rows(&mut book, &["receipt-Cold"]);
    let r = row(&mut book, "receipt-Cold");
    let mut raw: Value = serde_json::from_str(r["raw_json"].as_str().unwrap()).unwrap();
    raw["vout"][0]["value_sats"] = json!(600_000.5);
    r["raw_json"] = json!(raw.to_string());
    let outcome = run(book);
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.holds, conflict(PLATFORM));
}

/// A Lightning row of a platform export names its payment hash in a
/// txid-shaped column (Strike's `Transaction Hash`, River's `Transaction ID`,
/// which River also stores as the row's external id), and an importer's
/// `normalized_network` marker may name an off-chain rail. None of them is
/// ever on chain: neither the physical scope nor the event key takes one.
#[test]
fn off_chain_platform_rows_take_no_chain_identity() {
    // The worst case: the row's own external id is the txid-shaped value.
    let keyed = |kind: &str, raw: Value, payment_hash: &str| {
        json!({"wallet_kind": kind, "wallet_id": format!("wallet-{kind}"), "asset": "BTC",
            "external_id": TXID, "external_id_kind": "txid", "payment_hash": payment_hash,
            "raw_json": raw.to_string()})
    };
    let scoped = |row: &Value| kassiber_custody::journal_support::onchain_scope(row).is_some();
    let chain_key = |row: &Value| {
        kassiber_custody::evidence::event_key(row)
            .unwrap()
            .native_namespace
            == "chain"
    };
    let off_chain = |row: Value| {
        assert!(!scoped(&row), "scoped: {row}");
        assert!(!chain_key(&row), "chain key: {row}");
    };
    let on_chain = |row: Value| {
        assert!(scoped(&row), "unscoped: {row}");
        assert!(chain_key(&row), "no chain key: {row}");
    };
    let strike = |lightning: bool| {
        keyed(
            "strike",
            json!({"Transaction Hash": TXID, "_strike_lightning": lightning}),
            "",
        )
    };
    let river = |method: &str, payment_hash: &str| {
        keyed(
            "river",
            json!({"Method": method, "Transaction ID": TXID}),
            payment_hash,
        )
    };
    // A generic wallet the owner bound to River reads like River.
    let bound_river = |column: &str, method: &str| {
        let mut row = keyed(
            "custom",
            json!({column: method, "Transaction ID": TXID}),
            "",
        );
        row["config_json"] = json!({"exchange_platform_binding": "river"})
            .to_string()
            .into();
        row
    };
    let marked = |rail: &str| keyed("kraken", json!({"normalized_network": rail}), "");
    off_chain(strike(true));
    off_chain(river(" lightning ", ""));
    off_chain(river("Bitcoin", TXID));
    off_chain(bound_river(" METHOD ", "Lightning"));
    off_chain(marked("Lightning"));
    off_chain(marked("internal"));
    // The same columns on an on-chain row keep naming its transaction.
    on_chain(strike(false));
    on_chain(river("Bitcoin", ""));
    on_chain(bound_river("Method", "Bitcoin"));
    on_chain(marked("bitcoin"));
    // A typed txid on a row marked off chain contradicts the marker: the row
    // keeps naming the transaction, so a receipt it names stays in conflict.
    on_chain(keyed(
        "kraken",
        json!({"txid": TXID, "normalized_network": "lightning"}),
        "",
    ));
}

/// Coinbase's `network` object is settlement data: a BTC row naming the
/// `bitcoin` network books on mainnet, and one that did not stay inside
/// Coinbase takes its `network.hash` as its chain transaction, keyed by
/// Coinbase's id (this build) or by the hash (earlier builds). Another or no
/// network name stays unscoped; a move inside Coinbase has no chain identity.
#[test]
fn coinbase_network_objects_scope_and_name_their_chain_transaction() {
    let row = |external_id: &str, raw: &Value| {
        json!({"wallet_kind": "coinbase", "asset": "BTC", "external_id": external_id,
            "raw_json": raw.to_string()})
    };
    let evidence = |raw: &Value| evidence::scope(&row("coinbase:s-1", raw)).ok();
    let chain = |external_id: &str, raw: &Value| {
        kassiber_custody::journal_support::onchain_scope(&row(external_id, raw))
    };
    let main = Some(("bitcoin".into(), "main".into()));
    let identity = Some((
        "bitcoin".to_owned(),
        "main".to_owned(),
        TXID.to_owned(),
        "BTC".to_owned(),
    ));
    let on_chain = json!({"type": "send", "status": "completed",
        "network": {"status": "confirmed", "name": "bitcoin", "hash": TXID.to_uppercase()},
        "to": {"resource": "bitcoin_address"}});
    assert_eq!(evidence(&on_chain), main);
    assert_eq!(chain("coinbase:s-1", &on_chain), identity);
    assert_eq!(chain(TXID, &on_chain), identity);
    // A receive names its hash the same way.
    let mut receive = on_chain.clone();
    receive.as_object_mut().unwrap().remove("to");
    receive["from"] = json!({"resource": "bitcoin_network"});
    assert_eq!(chain("coinbase:r-1", &receive), identity);
    let mut network_name = on_chain.clone();
    network_name["network"] = json!({"network_name": " Bitcoin ", "hash": TXID});
    assert_eq!(evidence(&network_name), main);
    assert_eq!(chain("coinbase:s-1", &network_name), identity);
    // Without a hash the row is scoped but has no chain transaction.
    let mut hashless = on_chain.clone();
    hashless["network"].as_object_mut().unwrap().remove("hash");
    assert_eq!(evidence(&hashless), main);
    assert_eq!(chain("coinbase:s-1", &hashless), None);
    // Inside Coinbase: scoped, never on chain, whatever hash it names.
    for (key, value) in [
        (
            "network",
            json!({"status": "off_blockchain", "name": "bitcoin", "hash": TXID}),
        ),
        ("to", json!({"resource": "user", "id": "u"})),
        ("to", json!({"resource": "Account"})),
        ("from", json!({"resource": "email"})),
        ("to", json!({"email": "a@example.org"})),
        ("normalized_network", json!("internal")),
    ] {
        let mut raw = on_chain.clone();
        raw[key] = value.clone();
        assert_eq!(evidence(&raw), main, "{key}={value}");
        assert_eq!(chain("coinbase:s-1", &raw), None, "{key}={value}");
        assert_eq!(chain(TXID, &raw), None, "{key}={value}");
    }
    // Inside Coinbase, a txid-shaped `txid` gives no chain identity either:
    // neither a physical scope nor a chain event key.
    let mut internal = on_chain.clone();
    internal["network"]["status"] = json!("off_blockchain");
    internal["txid"] = json!(TXID);
    assert_eq!(chain("coinbase:s-1", &internal), None);
    let mut keyed = row("coinbase:s-1", &internal);
    keyed["wallet_id"] = json!("wallet-cb");
    let key = kassiber_custody::evidence::event_key(&keyed).unwrap();
    assert_ne!(key.native_namespace, "chain", "{key:?}");
    // An empty object never scopes a row, not even one naming a txid.
    let mut empty = on_chain.clone();
    empty["network"] = json!({});
    empty["txid"] = json!(TXID);
    assert_eq!(evidence(&empty), None);
    assert_eq!(chain("coinbase:s-1", &empty), None);
    // Another network, none, names that disagree, or an empty object:
    // unscoped.
    for network in [
        json!({}),
        json!({"name": "lightning", "hash": TXID}),
        json!({"status": "confirmed", "hash": TXID}),
        json!({"name": "bitcoin", "network_name": "ethereum", "hash": TXID}),
    ] {
        let mut raw = on_chain.clone();
        raw["network"] = network.clone();
        assert_eq!(evidence(&raw), None, "{network}");
        assert_eq!(chain("coinbase:s-1", &raw), None, "{network}");
    }
    // Only a Coinbase BTC row reads the object.
    let mut other = row("coinbase:s-1", &on_chain);
    other["wallet_kind"] = json!("kraken");
    assert_eq!(evidence::scope(&other).ok(), None);
    other["wallet_kind"] = json!("coinbase");
    other["asset"] = json!("ETH");
    assert_eq!(
        kassiber_custody::journal_support::onchain_scope(&other),
        None
    );
}

// Recorded counterparts (docs/reference/custody-resolution.md#recorded-counterparts):
// a receipt imported from a file names the txid but has no observer.

const ADDRESS_A: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const ADDRESS_B: &str = "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3";

/// Row `id` becomes a file-imported record: no observer provenance, the
/// file's own row, in a wallet of `kind`.
fn file_record(book: &mut Value, id: &str, kind: &str, raw: Value) {
    let wallet_id = row(book, id)["wallet_id"].clone();
    for w in book["wallets"].as_array_mut().unwrap() {
        if w["id"] == wallet_id {
            w["kind"] = json!(kind);
        }
    }
    for r in book["transactions"].as_array_mut().unwrap() {
        if r["wallet_id"] == wallet_id {
            r["wallet_kind"] = json!(kind);
        }
    }
    let r = row(book, id);
    for key in [
        "observation_authority_version",
        "observation_graph_hash",
        "observation_quantity_hash",
        "observation_fee_attribution",
        "observation_application_revision",
        "observation_observed_at",
        "observation_observer_kinds_json",
    ] {
        r[key] = Value::Null;
    }
    r["kind"] = json!("deposit");
    r["raw_json"] = json!(raw.to_string());
}

/// The Strike withdrawal of 600,000 sat naming `TXID`, and Cold's file
/// receipt of all of it (`raw`, in a `kind` wallet).
fn recorded_book(kind: &str, raw: Value) -> Value {
    let mut book = base();
    platform(&mut book, "strike", 600_000_000);
    single_receipt(&mut book);
    file_record(&mut book, "receipt-Cold", kind, raw);
    book
}

#[test]
fn recorded_file_receipt_naming_the_withdrawal_s_txid_moves() {
    let outcome = run(recorded_book("ledgerlive", json!({"Operation Type": "IN"})));
    assert_eq!(
        outcome.recorded,
        vec![(PLATFORM.into(), "receipt-Cold".into())]
    );
    assert_eq!(outcome.moves, vec![]);
    assert_eq!(outcome.holds, vec![]);
}

/// An exchange batch pays many customers in one transaction: a receipt
/// naming another address than the withdrawal paid is not its counterpart.
#[test]
fn recorded_receipt_naming_another_address_stays_apart() {
    for (credited, moves) in [(ADDRESS_B, false), (ADDRESS_A, true)] {
        let mut book = recorded_book("ledgerlive", json!({"_kassiber_address": credited}));
        let r = row(&mut book, PLATFORM);
        let mut raw: Value = serde_json::from_str(r["raw_json"].as_str().unwrap()).unwrap();
        raw["Destination"] = json!(ADDRESS_A);
        r["raw_json"] = json!(raw.to_string());
        let outcome = run(book);
        assert_eq!(outcome.recorded.len(), usize::from(moves), "{credited}");
    }
}

/// Two exchange accounts on one batch txid link only when both name the
/// same address.
#[test]
fn recorded_exchange_accounts_on_one_txid_need_one_address() {
    for (credited, moves) in [
        (None, false),
        (Some(ADDRESS_B), false),
        (Some(ADDRESS_A), true),
    ] {
        let raw = match credited {
            Some(address) => json!({"_kassiber_address": address}),
            None => json!({}),
        };
        let mut book = recorded_book("bitstamp", raw);
        let r = row(&mut book, PLATFORM);
        let mut raw: Value = serde_json::from_str(r["raw_json"].as_str().unwrap()).unwrap();
        raw["Destination"] = json!(ADDRESS_A);
        r["raw_json"] = json!(raw.to_string());
        let outcome = run(book);
        assert_eq!(outcome.recorded.len(), usize::from(moves), "{credited:?}");
    }
}

/// A migration wallet's row is never a file record of an own wallet.
#[test]
fn recorded_migration_row_is_no_counterpart() {
    for kind in ["cointracking", "blockpit"] {
        let outcome = run(recorded_book(kind, json!({})));
        assert_eq!(outcome.recorded, vec![], "{kind}");
    }
}

/// A withdrawal the owner marked as a loan leg is the loan's.
#[test]
fn recorded_loan_leg_is_no_counterpart() {
    let mut book = recorded_book("ledgerlive", json!({}));
    book["loan_legs"] = json!([{"transaction_id": PLATFORM, "role": "collateral_lock"}]);
    let outcome = run(book);
    assert_eq!(outcome.recorded, vec![]);
}

/// Two file receipts of one txid hold the withdrawal only when they add up
/// to it; a dismissal of both pairings releases it.
#[test]
fn recorded_split_receipts_hold_only_when_they_add_up() {
    let ambiguous = |outcome: &Outcome| {
        outcome
            .holds
            .iter()
            .filter(|(reason, _)| reason == "exchange_transfer_ambiguous")
            .count()
    };
    let split = |savings: i64| {
        let mut book = base();
        platform(&mut book, "strike", 600_000_000);
        row(&mut book, "receipt-Savings")["amount"] = json!(savings);
        file_record(&mut book, "receipt-Cold", "ledgerlive", json!({}));
        file_record(&mut book, "receipt-Savings", "ledgerlive", json!({}));
        book
    };
    let outcome = run(split(300_000_000));
    assert_eq!(ambiguous(&outcome), 1, "{:?}", outcome.holds);
    assert!(outcome
        .holds
        .contains(&("exchange_transfer_ambiguous".into(), PLATFORM.into())));
    assert_eq!(ambiguous(&run(split(200_000_000))), 0);
    let mut book = split(300_000_000);
    let workspace = row(&mut book, PLATFORM)["workspace_id"].clone();
    let dismissal = |receipt: &str| {
        json!({"created_at": "2026-11-05T00:00:00Z", "expires_at": "2036-11-03T00:00:00Z",
               "id": format!("undo-{receipt}"), "in_transaction_id": receipt,
               "out_transaction_id": PLATFORM, "profile_id": "x", "workspace_id": workspace,
               "reason": "user dismissed from review queue"})
    };
    let mut dismissals = vec![dismissal("receipt-Cold"), dismissal("receipt-Savings")];
    for d in &mut dismissals {
        d["profile_id"] = book["profile"]["id"].clone();
    }
    book["pair_dismissals"] = json!(dismissals);
    assert_eq!(ambiguous(&run(book)), 0);
}
