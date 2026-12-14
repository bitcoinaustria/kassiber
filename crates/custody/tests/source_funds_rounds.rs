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
