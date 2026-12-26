//! Reconcile Wasabi's signed history with current key-derived inventory.
//! No file row gains chain authority. Rebuild the proof from this snapshot.
use super::{amount_time, anchor, claims::principal, exchange, native, recorded, Context};
use crate::{
    codec::{text, truth},
    graph::{
        self,
        ownership::Index,
        shared::{Leg, Shared},
    },
    snapshot::Snapshot,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn keyed(row: &impl crate::fields::Fields) -> bool {
    matches!(row.at("wallet_kind").as_str(), Some("descriptor" | "xpub"))
        && row
            .at("raw_json")
            .as_str()
            .is_some_and(|s| s.contains("wasabi_gethistory"))
        && graph::transfer_object(row.at("raw_json"))["source"] == "wasabi_gethistory"
}

fn history(row: &Value, txid: &str) -> Option<i128> {
    let (chain, network, id, asset) = graph::onchain_scope(row)?;
    if chain != "bitcoin"
        || network != "main"
        || asset != "BTC"
        || id != txid
        || !matches!(row["wallet_kind"].as_str(), Some("descriptor" | "xpub"))
        || !row["observation_authority_version"].is_null()
        || row["fee"] != 0
        || row["external_id_kind"] != "txid"
        || !truth(&row["confirmed_at"])
    {
        return None;
    }
    let raw = graph::transfer_object(&row["raw_json"]);
    if !matches!(raw["height"].as_i64(), Some(1..=2147483645))
        || raw["source"] != "wasabi_gethistory"
        || recorded::canonical_hash(&raw["tx"])?.as_str() != txid
    {
        return None;
    }
    let delta_msat = i128::from(raw["amount_sats"].as_i64()?) * 1000;
    (i128::from(row["amount"].as_i64()?) == delta_msat.abs()
        && row["direction"]
            == if delta_msat > 0 {
                "inbound"
            } else {
                "outbound"
            })
    .then_some(delta_msat)
}

fn inventory(index: &Value, txid: &str, wallets: &[&str]) -> Option<Shared> {
    let mut inputs = vec![];
    let mut outputs = vec![];
    let mut seen = BTreeSet::new();
    let mut nets = BTreeMap::new();
    for coin in index["wasabi_legs"][txid].as_array()? {
        let input = coin["input"].as_bool()?;
        let wallet = coin["wallet"].as_str()?;
        let msat = i128::from(coin["msat"].as_i64()?);
        let point = coin["outpoint"].as_str()?;
        let (parent, vout) = point.split_once(':')?;
        if parent.len() != 64
            || !parent.bytes().all(|c| c.is_ascii_hexdigit())
            || vout.parse::<u32>().is_err()
            || input == (parent == txid)
            || !wallets.contains(&wallet)
            || !seen.insert(point)
            || msat <= 0
            || msat % 1000 != 0
        {
            return None;
        }
        *nets.entry(wallet.to_owned()).or_default() += if input { -msat } else { msat };
        let leg = Leg {
            outpoint: point.into(),
            wallet: wallet.into(),
            msat,
        };
        if input {
            inputs.push(leg)
        } else {
            outputs.push(leg)
        }
    }
    inputs.sort_by(|a, b| a.outpoint.cmp(&b.outpoint));
    outputs.sort_by(|a, b| a.outpoint.cmp(&b.outpoint));
    Some(Shared {
        inputs,
        outputs,
        nets,
        rows: vec![],
        network: "main".into(),
        // File evidence never establishes transaction dimensions or a fee.
        input_count: 0,
        output_count: 0,
        total_fee_msat: None,
    })
}

fn members(snapshot: &Snapshot) -> BTreeMap<String, Vec<usize>> {
    let mut by_id: BTreeMap<String, Vec<usize>> = snapshot
        .rows()
        .iter()
        .filter(|r| keyed(*r))
        .filter_map(|row| recorded::canonical_hash(&row["external_id"]).map(|id| (id, vec![])))
        .collect();
    if by_id.is_empty() {
        return by_id;
    }
    for (i, row) in snapshot.rows().iter().enumerate() {
        let external = recorded::canonical_hash(&row["external_id"]);
        let physical = graph::onchain_scope(row).map(|s| s.2);
        for id in physical
            .iter()
            .chain(external.iter().filter(|v| Some(*v) != physical.as_ref()))
        {
            if let Some(rows) = by_id.get_mut(id) {
                rows.push(i);
            }
        }
    }
    for id in snapshot.excluded_txids.iter().flatten() {
        by_id.remove(&id.to_ascii_lowercase());
    }
    by_id
}

pub(crate) fn rounds(snapshot: &Snapshot) -> BTreeMap<String, Shared> {
    let mut rounds = BTreeMap::new();
    let Some(index) = snapshot
        .owned_index
        .as_ref()
        .filter(|v| v["wasabi_legs"].is_object())
    else {
        return rounds;
    };
    for (txid, positions) in members(snapshot) {
        let [at] = positions.as_slice() else { continue };
        let row = &snapshot.rows()[*at];
        if row["kind"] != "coinjoin"
            || row["privacy_boundary"] != "coinjoin"
            || graph::transfer_object(&row["raw_json"])["islikelycoinjoin"] != true
        {
            continue;
        }
        let Some(delta_msat) = history(row, &txid) else {
            continue;
        };
        let wallet = text(&row["wallet_id"]);
        let Some(mut proof) = inventory(index, &txid, &[&wallet]) else {
            continue;
        };
        if proof.inputs.is_empty()
            || proof.outputs.is_empty()
            || proof.nets.get(&wallet) != Some(&delta_msat)
        {
            continue;
        }
        proof.rows = positions;
        rounds.insert(txid, proof);
    }
    rounds
}

// A complete graph must fund the payment from the sender alone. Every
// output is change or the recipient's, and the file side needs a current
// derivation even when the inventory already names the outpoint.
fn mixed(
    snapshot: &Snapshot,
    observed: &Value,
    file: &str,
    from: &str,
    to: &str,
    debit: i128,
    credit: i128,
) -> Result<bool, String> {
    let Some(scope) = graph::onchain_scope(observed) else {
        return Ok(false);
    };
    let index = Index(snapshot.owned_index.as_ref());
    if exchange::graph_fee(observed, &scope, index)? != Some(debit - credit)
        || graph::native_wallet_delta_msat(observed, snapshot, from)? != Some(debit.into())
        || graph::native_wallet_delta_msat(observed, snapshot, to)? != Some((-credit).into())
    {
        return Ok(false);
    }
    let Some(graph) = graph::parse(&observed["raw_json"])? else {
        return Ok(false);
    };
    let txid = scope.2;
    let physical = (scope.0, scope.1);
    let mut verified = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for side in ["inputs", "outputs"] {
        for entry in super::array(&graph[side]) {
            let owners = index.script_owners(&entry["script"], &physical)?;
            let Some(owner) = owners.first() else {
                return Ok(false);
            };
            if owners.len() != 1 || (owner != from && (side == "inputs" || owner != to)) {
                return Ok(false);
            }
            if side == "inputs"
                && (!seen.insert(text(&entry["outpoint"]))
                    || index.input_owners(entry, &physical)? != owners)
            {
                return Ok(false);
            }
            if owner == file {
                if !index.script(&entry["script"])?.iter().any(|m| {
                    m["wallet_id"] == file
                        && m["source"] == "derived"
                        && m["chain"] == "bitcoin"
                        && m["network"] == "main"
                }) {
                    return Ok(false);
                }
                let point = if side == "inputs" {
                    text(&entry["outpoint"])
                } else {
                    let Some(n) = entry["n"].as_u64() else {
                        return Ok(false);
                    };
                    format!("{txid}:{n}")
                };
                let Some(sats) = entry["value_sats"].as_i64() else {
                    return Ok(false);
                };
                if verified.insert(point, i128::from(sats) * 1000).is_some() {
                    return Ok(false);
                }
            }
        }
    }
    // When the file supplied legs too, both sources must agree about
    // every outpoint and amount. An empty list marks a rejected event.
    if let Some(owned) = snapshot
        .owned_index
        .as_ref()
        .filter(|v| !v["wasabi_legs"][&txid].is_null())
    {
        let Some(legs) = inventory(owned, &txid, &[file]) else {
            return Ok(false);
        };
        for leg in legs.inputs.into_iter().chain(legs.outputs) {
            if verified.remove(&leg.outpoint) != Some(leg.msat) {
                return Ok(false);
            }
        }
        if !verified.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

type Pair = (String, String);
/// Compiler-local binding to the canonical quantities, including any
/// network fee proven inside a Wasabi debit by the other wallet's graph.
pub(super) type Proofs = BTreeMap<Pair, (Value, Value, i128)>;
pub(super) fn proofs(snapshot: &Snapshot, context: &Context) -> Result<Proofs, String> {
    let mut proofs = Proofs::new();
    let Some(index) = snapshot.owned_index.as_ref() else {
        return Ok(proofs);
    };
    if !snapshot.transactions.iter().any(keyed) {
        return Ok(proofs);
    }
    let dismissed = native::dismissed(snapshot)?;
    for (id, positions) in members(snapshot) {
        let [a, b] = positions.as_slice() else {
            continue;
        };
        let (a, b) = (&snapshot.rows()[*a], &snapshot.rows()[*b]);
        let (out, inc) = if a["direction"] == "outbound" {
            (a, b)
        } else {
            (b, a)
        };
        let key = (anchor(out), anchor(inc));
        if dismissed.contains(&key)
            || [out, inc].iter().any(|r| {
                amount_time::decided(*r)
                    || truth(&r["privacy_boundary"])
                    || context.excluded.contains(&anchor(*r))
            })
        {
            continue;
        }
        let (Some(s), Some(t)) = (
            context.observations.get(&key.0),
            context.observations.get(&key.1),
        ) else {
            continue;
        };
        if s["event_key"] != t["event_key"]
            || s["event_key"]["native_namespace"] != "chain"
            || s["direction"] != "outbound"
            || t["direction"] != "inbound"
            || s["wallet_id"] == t["wallet_id"]
            || s["asset"] != "BTC"
            || t["asset"] != "BTC"
            || t["fee_msat"] != 0
            || principal(t) <= 0
        {
            continue;
        }
        if [out, inc].iter().any(|row| {
            keyed(*row) && graph::transfer_object(&row["raw_json"])["islikelycoinjoin"] == true
        }) {
            continue;
        }
        let (from, to) = (text(&s["wallet_id"]), text(&t["wallet_id"]));
        let (sent, received) = (principal(s), principal(t));
        let fee = sent - received;
        if fee < 0 {
            continue;
        }
        let valid = match (
            truth(&s["authoritative_chain_observation"]),
            truth(&t["authoritative_chain_observation"]),
        ) {
            (false, false) => {
                fee == 0
                    && history(out, &id) == Some(-sent)
                    && history(inc, &id) == Some(received)
                    && inventory(index, &id, &[&from, &to]).is_some_and(|p| {
                        p.nets.get(&from) == Some(&-sent)
                            && p.nets.get(&to) == Some(&received)
                            && p.inputs.iter().all(|leg| leg.wallet == from)
                    })
            }
            (false, true) => {
                history(out, &id) == Some(-sent)
                    && mixed(snapshot, inc, &from, &from, &to, sent, received)?
            }
            (true, false) => {
                fee == 0
                    && history(inc, &id) == Some(received)
                    && mixed(
                        snapshot,
                        out,
                        &to,
                        &from,
                        &to,
                        sent + i128::from(s["fee_msat"].as_i64().unwrap_or(0)),
                        received,
                    )?
            }
            _ => false,
        };
        if valid {
            proofs.insert(
                key,
                (s["quantity_hash"].clone(), t["quantity_hash"].clone(), fee),
            );
        }
    }
    Ok(proofs)
}
