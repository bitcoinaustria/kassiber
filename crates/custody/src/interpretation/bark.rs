//! Exact BTCPay Bark on-chain movements, booked without review like the
//! exchange rules (`exchange`):
//! - a Bark send (`send-onchain`, `offboard`, or `onchain-send`) naming the
//!   txid of owned receipts whose owned outputs, in one wallet or split
//!   across several, add up to exactly its principal;
//! - an owned wallet's send naming the txid of a Bark `onchain-receive` that
//!   credits exactly everything the send moved out of the book.
//!
//! Each same-txid candidate is promoted only with a proof bound to both
//! quantities and the matched outputs; the pair compiler revalidates it.
//! Only rows the Bark sync wrote (row-bound sync provenance) take part, and
//! never a row the owner decided anything about.
use super::{
    amount_time, anchor,
    exchange::{self, Direction, ExchangeTxidProof, Output, Proofs},
    pairs::source_name,
    Context,
};
use crate::{
    codec::{text, truth},
    evidence,
    fields::Fields,
    graph::{self, ownership::Index, BARK_PART_PRINCIPAL, BARK_RAW_SOURCE},
    python_text::PythonText,
    snapshot::Snapshot,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SOURCE: &str = "bark_txid_exact";
/// Bark on-chain send kinds whose `transaction_hash` names the on-chain Bitcoin
/// transaction and whose principal (`-amount - fee`) is the exact on-chain
/// value sent outside the Bark wallet.
const SEND_KINDS: [&str; 3] = ["send-onchain", "offboard", "onchain-send"];
/// The Bark on-chain receive kind: its `transaction_hash` names the funding
/// transaction and its principal is the value it credited, without a fee.
const RECEIVE_KIND: &str = "onchain-receive";

pub(super) fn pair_id(txid: &str, outputs: &[Output]) -> String {
    format!("bark-txid:{txid}:{}", exchange::vouts(outputs))
}

/// Row-bound BTCPay sync provenance loaded from SQLite (Bark sends and
/// on-chain wallet-history rows; each rule checks its own row shape)
/// (`transaction_id -> (observed_hash, graph_hash)`).
pub(super) type Provenance = BTreeMap<String, (String, String)>;

pub(super) fn provenance(snapshot: &Snapshot) -> Provenance {
    snapshot
        .bark_sync_provenance
        .iter()
        .flatten()
        .filter_map(|record| {
            let id = text(record.get("transaction_id")?);
            let observed = text(record.get("observed_hash")?);
            let graph = text(record.get("graph_hash")?);
            (!id.is_empty() && !observed.is_empty() && !graph.is_empty())
                .then_some((id, (observed, graph)))
        })
        .collect()
}

/// Whether the book holds any row the Bark sync wrote.
pub(super) fn applies(snapshot: &Snapshot) -> bool {
    snapshot
        .bark_sync_provenance
        .as_ref()
        .is_some_and(|records| !records.is_empty())
}

/// Whether `row` is a BTCPay Bark on-chain principal row in its own shape: a
/// `custom` wallet's row, never fee-inclusive, whose raw payload is the Bark
/// sync's (`source`, `part`) of an on-chain kind of the row's direction (a
/// send outbound, `onchain-receive` inbound without a fee) naming a valid
/// txid. It says nothing about who wrote the row (`synced`).
pub(super) fn shaped<R: Fields + ?Sized>(row: &R) -> bool {
    if text(row.at("wallet_kind")).py_strip().py_lower() != "custom"
        || truth(row.at("amount_includes_fee"))
    {
        return false;
    }
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    let kind = text(&raw["kind"]).py_strip().py_lower();
    let kind_fits = match text(row.at("direction")).as_str() {
        "outbound" => SEND_KINDS.contains(&kind.as_str()),
        "inbound" => kind == RECEIVE_KIND && raw["fee_msat"].as_i64() == Some(0),
        _ => false,
    };
    text(&raw["source"]).py_strip().py_lower() == BARK_RAW_SOURCE
        && text(&raw["part"]).py_strip().py_lower() == BARK_PART_PRINCIPAL
        && kind_fits
        && graph::strict_txid(&raw["transaction_hash"]).is_some()
}

/// Whether the row with id `id` is one the Bark sync wrote, unchanged since:
/// its observed quantity and raw payload hash to what the sync provenance
/// recorded for it. A file import never carries that provenance.
pub(super) fn synced(row: &Value, id: &str, provenance: &Provenance) -> Result<bool, String> {
    let Some((expected_observed, expected_graph)) = provenance.get(id) else {
        return Ok(false);
    };
    let observed = evidence::observed_hash(row).map_err(|e| e.to_string())?.0;
    let graph_hash = evidence::graph_hash(&row["raw_json"])
        .map_err(|e| e.to_string())?
        .0;
    Ok(observed == *expected_observed && graph_hash == *expected_graph)
}

/// Whether `row` is a Bark on-chain principal row the sync wrote, naming
/// `expected_txid`.
fn is_bark_row(
    row: &Value,
    id: &str,
    expected_txid: &str,
    provenance: &Provenance,
) -> Result<bool, String> {
    if !shaped(row) {
        return Ok(false);
    }
    let raw = graph::transfer_object(&row["raw_json"]);
    if graph::strict_txid(&raw["transaction_hash"]).as_deref() != Some(expected_txid) {
        return Ok(false);
    }
    synced(row, id, provenance)
}

/// Promote exact BTCPay Bark on-chain movements among the same-txid
/// candidates, and add exact Bark sends split across several owned wallets.
/// Anything less exact keeps its row-matched label, and with it the
/// authority-conflict hold (or the fan-out hold); a pair dismissal undoes the
/// promotion.
pub(super) fn promote(
    pairs: Vec<Value>,
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
) -> Result<(Vec<Value>, Proofs), String> {
    let index = Index(snapshot.owned_index.as_ref());
    let provenance = provenance(snapshot);
    let mut promoted = Vec::with_capacity(pairs.len());
    let mut proofs = Proofs::new();
    for mut pair in pairs {
        let (out_id, in_id) = (anchor(&pair["out"]), anchor(&pair["in"]));
        let observed = (
            context.observations.get(&out_id),
            context.observations.get(&in_id),
        );
        let (Some(source), Some(target)) = observed else {
            promoted.push(pair);
            continue;
        };
        if source_name(&pair) != "row_matched"
            || context.excluded.contains(&out_id)
            || context.excluded.contains(&in_id)
            || dismissed.contains(&(out_id.clone(), in_id.clone()))
            || amount_time::decided(&pair["out"])
            || amount_time::decided(&pair["in"])
        {
            promoted.push(pair);
            continue;
        }
        // The observed side's scope: the receipt of a send, the send of a
        // receive.
        let matched = if exchange::shape(source, target) {
            match graph::onchain_scope(&pair["in"]) {
                Some(scope) if is_bark_row(&pair["out"], &out_id, &scope.2, &provenance)? => {
                    exchange::receipt_outputs(&pair["in"], target, &scope, index)?
                        .map(|outputs| (Direction::Withdrawal, scope, outputs))
                }
                _ => None,
            }
        } else if exchange::deposit_shape(source, target) {
            match graph::onchain_scope(&pair["out"]) {
                Some(scope) if is_bark_row(&pair["in"], &in_id, &scope.2, &provenance)? => {
                    exchange::deposit_outputs(&pair["out"], source, &scope, index)?
                        .map(|(paid, _)| (Direction::Deposit, scope, paid))
                }
                _ => None,
            }
        } else {
            None
        };
        let Some((direction, scope, outputs)) = matched else {
            promoted.push(pair);
            continue;
        };
        pair["source"] = json!(SOURCE);
        pair["pair_id"] = json!(pair_id(&scope.2, &outputs));
        proofs.insert(
            (out_id, in_id),
            ExchangeTxidProof::bark(direction, source, target, scope.2, outputs),
        );
        promoted.push(pair);
    }
    for split in exchange::splits(
        context,
        snapshot,
        dismissed,
        index,
        graph::is_bark_onchain_row_ref,
        |out_id, out, _| match graph::onchain_scope(out) {
            Some(scope) if !amount_time::decided(out) => {
                is_bark_row(out, out_id, &scope.2, &provenance)
            }
            _ => Ok(false),
        },
    )? {
        // A receipt the owner decided about keeps the whole split unlinked,
        // like the one-to-one path: an automatic link never overrides it.
        if split
            .legs
            .iter()
            .any(|(_, row, _)| amount_time::decided(row))
        {
            continue;
        }
        let source = &context.observations[&split.out_id];
        for (in_id, row, outputs) in split.legs {
            let target = &context.observations[&in_id];
            let id = pair_id(&split.scope.2, &outputs);
            proofs.insert(
                (split.out_id.clone(), in_id),
                ExchangeTxidProof::bark(
                    Direction::Withdrawal,
                    source,
                    target,
                    split.scope.2.clone(),
                    outputs,
                ),
            );
            promoted.push(json!({
                "out": split.out,
                "in": row,
                "source": SOURCE,
                "pair_id": id,
                "group_id": format!("bark-txid:{}", split.scope.2),
            }));
        }
    }
    Ok((promoted, proofs))
}
