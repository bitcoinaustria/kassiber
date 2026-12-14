//! Gross demand follows complete sweeps through repeated same-wallet mixes.
use kassiber_custody::{evidence, onchain, source_funds};
use serde_json::{json, Value};

const OWN: &str = "00141111111111111111111111111111111111111111";
const OTHER: &str = "00142222222222222222222222222222222222222222";

fn observed(id: &str, txid: &str, delta: i64, shared: bool, vin: Value, vout: Value) -> Value {
    let raw = json!({"txid":txid, "vin":vin,"vout":vout,"observer_owned_scripts":[OWN]});
    let mut row = json!({
        "id":id, "wallet_id":"w", "wallet_kind":"address", "asset":"BTC", "external_id":txid,
        "wallet_config_json":json!({"chain":"bitcoin","network":"main"}).to_string(),
        "direction":if delta>0 {"inbound"} else {"outbound"}, "amount":delta.abs()*1000,
        "fee":0, "amount_includes_fee":false, "raw_json":raw.to_string(),
        "observation_authority_version":1,
    });
    if shared {
        row["privacy_boundary"] = json!("coinjoin");
        row["observation_fee_attribution"] = json!("implicit_wallet_delta");
    }
    row["observation_graph_hash"] = json!(evidence::graph_hash(&row["raw_json"]).unwrap().0);
    row["observation_quantity_hash"] = json!(evidence::observed_hash(&row).unwrap().0);
    row
}

fn input(txid: &str, n: i64, sats: i64) -> Value {
    json!({"txid":txid,"vout":n,"prevout":{"scriptpubkey":OWN,"value":sats}})
}

fn trace(sweep: bool) -> source_funds::StructuralPair {
    let [a, b, c, d, e] = ["1", "2", "3", "4", "5"].map(|s| s.repeat(64));
    let mut rows = vec![observed(
        "fund",
        &a,
        100_000,
        false,
        json!([{"txid":"f".repeat(64),"vout":0}]),
        json!([{"scriptpubkey":OWN,"value":100_000}]),
    )];
    for (before, after, start, end) in [
        (&a, &b, 100_000, 99_700),
        (&b, &c, 99_700, 99_700),
        (&c, &d, 99_700, 99_500),
    ] {
        let mut vin = if before == &a {
            vec![input(before, 0, start)]
        } else {
            vec![input(before, 0, start - 30_000), input(before, 1, 30_000)]
        };
        vin.push(json!({"txid":"a".repeat(64),"vout":rows.len()}));
        rows.push(observed(
            after,
            after,
            end - start,
            true,
            json!(vin),
            json!([{"scriptpubkey":OWN,"value":end-30_000},{"scriptpubkey":OWN,"value":30_000},
                {"scriptpubkey":OTHER,"value":end}]),
        ));
    }
    let mut vin = vec![input(&d, 0, 69_500)];
    if sweep {
        vin.push(input(&d, 1, 30_000));
    }
    let sent = if sweep { 99_500 } else { 69_500 };
    rows.push(observed(
        "sale",
        &e,
        -sent,
        false,
        json!(vin),
        json!([{"scriptpubkey":OTHER,"value":sent}]),
    ));
    let index = json!({"by_script":{(OWN):[{"wallet_id":"w","chain":"bitcoin","network":"main"}]}});
    let rounds = onchain::shared_transactions(&rows, &index, &[]).unwrap();
    assert_eq!(rounds.len(), 3);
    assert_eq!(rounds[&b].network, "main");
    assert_eq!((rounds[&b].input_count, rounds[&b].output_count), (2, 3));
    assert_eq!((rounds[&b].inputs.len(), rounds[&b].outputs.len()), (1, 2));
    assert_eq!(rounds[&c].input_count, 3);
    let resolved = source_funds::Resolved {
        rounds,
        fee_only: [b, d].into_iter().collect(),
    };
    source_funds::resolved_pairs(&rows, &[], &resolved)
        .into_iter()
        .find(|p| p.to == "sale")
        .unwrap()
}

#[test]
fn repeated_fee_shares_follow_a_full_sweep_across_a_free_remix() {
    let full = trace(true);
    assert_eq!(full.from, "fund");
    assert_eq!(full.shared.len(), 3);
    assert_eq!(full.allocation, 99_500_000);
    assert_eq!(full.from_allocation, 100_000_000);
    let partial = trace(false);
    assert_eq!(partial.allocation, 69_500_000);
    assert_eq!(partial.from_allocation, partial.allocation);
}

#[test]
fn a_rowless_balanced_wallet_traces_a_long_chain_through_the_other_wallet() {
    let source = "e".repeat(64);
    let mut rows = vec![observed(
        "fund",
        &source,
        100,
        false,
        json!([]),
        json!([{"scriptpubkey":OWN,"value":100}]),
    )];
    let mut previous = source;
    let count = 1000;
    for n in 1..=count {
        let txid = format!("{n:064x}");
        let mut row = observed(
            &txid,
            &txid,
            0,
            true,
            json!([input(&previous,0,100),{"txid":"a".repeat(64),"vout":n,"prevout":{"scriptpubkey":OTHER,"value":100}},{"txid":"b".repeat(64),"vout":n}]),
            json!([{"scriptpubkey":OWN,"value":100},{"scriptpubkey":OTHER,"value":100}]),
        );
        row["wallet_id"] = json!("second");
        row["observation_quantity_hash"] = json!(evidence::observed_hash(&row).unwrap().0);
        rows.push(row);
        previous = txid;
    }
    rows.push(observed(
        "spend",
        &"c".repeat(64),
        -100,
        false,
        json!([input(&previous, 0, 100)]),
        json!([{"scriptpubkey":"51","value":100}]),
    ));
    let index = json!({"by_script":{(OWN):[{"wallet_id":"w","chain":"bitcoin","network":"main"}],(OTHER):[{"wallet_id":"second","chain":"bitcoin","network":"main"}]}});
    let rounds = onchain::shared_transactions(&rows, &index, &[]).unwrap();
    assert_eq!(rounds.len(), count);
    let mut resolved = source_funds::Resolved {
        rounds,
        ..Default::default()
    };
    let pairs = source_funds::resolved_pairs(&rows, &[], &resolved);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].from, "fund");
    assert_eq!(pairs[0].shared.len(), count);
    resolved
        .rounds
        .get_mut(&previous)
        .unwrap()
        .nets
        .insert("w".into(), -1);
    assert!(source_funds::resolved_pairs(&rows, &[], &resolved).is_empty());
}

fn payment(inputs: &[i64], principal: i64, fee: i64) -> Vec<source_funds::StructuralPair> {
    let mut rows = Vec::new();
    let mut vin = Vec::new();
    for (n, &sats) in inputs.iter().enumerate() {
        let id = format!("{:064x}", n + 1);
        rows.push(observed(
            &id,
            &id,
            sats,
            false,
            json!([]),
            json!([{"scriptpubkey":OWN,"value":sats}]),
        ));
        vin.push(input(&id, 0, sats));
    }
    let change = inputs.iter().sum::<i64>() - principal - fee;
    let mut spend = observed(
        "send",
        &"f".repeat(64),
        -principal,
        false,
        json!(vin),
        json!([{"scriptpubkey":OWN,"value":change},{"scriptpubkey":OTHER,"value":principal}]),
    );
    spend["fee"] = json!(fee * 1000);
    spend["observation_quantity_hash"] = json!(evidence::observed_hash(&spend).unwrap().0);
    rows.push(spend);
    source_funds::resolved_pairs(&rows, &[], &source_funds::Resolved::default())
}

#[test]
fn rounding_does_not_discard_the_input_needed_to_cover_the_fee() {
    for fee in [4000, 4001, 4002] {
        let pairs = payment(&[4001, 2], 1, fee);
        assert_eq!(pairs.len(), if fee == 4000 { 1 } else { 2 });
        assert_eq!(pairs.iter().map(|p| p.allocation).sum::<i128>(), 1000);
        assert_eq!(
            pairs.iter().map(|p| p.from_allocation).sum::<i128>(),
            i128::from(fee + 1) * 1000
        );
        for (pair, capacity) in pairs.iter().zip([4_001_000, 2_000]) {
            assert!((1..=pair.from_allocation).contains(&pair.allocation));
            assert!(pair.from_allocation <= capacity);
        }
    }
}

#[test]
fn allocating_a_fee_cannot_reduce_the_debit_below_principal() {
    let pairs = payment(&[400060, 599939, 1], 491000, 1);
    assert_eq!(pairs.len(), 3);
    assert_eq!(pairs.iter().map(|p| p.allocation).sum::<i128>(), 491000000);
    assert_eq!(
        pairs.iter().map(|p| p.from_allocation).sum::<i128>(),
        491001000
    );
    assert!(pairs.iter().all(|p| p.from_allocation >= p.allocation));
}
