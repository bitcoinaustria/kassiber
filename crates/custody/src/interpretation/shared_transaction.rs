//! Shared transactions booked from the book-wide judgement
//! (`crate::graph::shared`): own inputs fund own outputs, the way the
//! book's lot method carries basis. A transaction whose own net is zero
//! needs nothing else. An own loss is ONE question per transaction until the
//! owner answers it (`shared_transaction_residual_unclassified`); a stored
//! answer bound to the transaction's own inputs and outputs books it. An own
//! gain in a single wallet is a receipt the owner classifies (see
//! `privacy.rs`). The protocol never decides anything.
use super::{
    anchor, array,
    claims::{claim, principal, slice},
    pairs, Context,
};
use crate::graph::shared::{self, Shared};
use crate::{codec, snapshot::Snapshot};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const HOLD: &str = "shared_transaction_residual_unclassified";
const MOVE: &str = "shared_transaction_movement";

/// The owner's answers to the residual question.
pub const CLASSIFICATIONS: [&str; 4] = [
    "network_fee",
    "service_fee",
    "external_payment",
    "external_loss",
];

/// Check the declared split before a write and again against the current
/// transaction on every journal rebuild. A fee total constrains the answer,
/// but never determines it. Outside payments include service providers.
pub fn validate_split(
    classification: &str,
    residual: i128,
    payment: Option<i128>,
    total_fee: Option<i128>,
) -> Result<i128, &'static str> {
    if residual <= 0 {
        return Err("The shared transaction needs a positive residual");
    }
    let network_fee = match (classification, payment) {
        ("external_loss", None) => 0,
        ("network_fee", None) => residual,
        ("external_payment" | "service_fee", Some(p)) if p > 0 && p <= residual => residual - p,
        _ => return Err("A payment or service fee needs its amount, at most the residual. Other answers take no amount"),
    };
    if total_fee.is_some_and(|total| network_fee > total) {
        return Err("The mining fee share cannot exceed the entire transaction fee");
    }
    Ok(network_fee)
}

/// An owner's answer, as the loader passes the active one per transaction.
struct Answer {
    id: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    residual: i128,
    classification: String,
    payment: Option<i128>,
}

fn answers(snapshot: &Snapshot) -> BTreeMap<String, Answer> {
    let list = |value: &Value| -> Option<Vec<String>> {
        // Pseudonymized replays preserve the outpoints, but their new
        // transaction ids can change the input sort order.
        let mut outpoints: Vec<String> = serde_json::from_str(value.as_str()?).ok()?;
        outpoints.sort();
        Some(outpoints)
    };
    let int = |value: &Value| value.as_i64().map(i128::from);
    let mut result = BTreeMap::new();
    for record in snapshot.shared_answers.iter().flatten() {
        let row = json!(record);
        let txid = codec::text(&row["txid"]).to_lowercase();
        if !row["payment_msat"].is_null() && int(&row["payment_msat"]).is_none() {
            continue;
        }
        let (Some(residual), Some(inputs), Some(outputs)) = (
            int(&row["residual_msat"]),
            list(&row["own_inputs_json"]),
            list(&row["own_outputs_json"]),
        ) else {
            continue;
        };
        result.insert(
            txid,
            Answer {
                id: codec::text(&row["id"]),
                inputs,
                outputs,
                residual,
                classification: codec::text(&row["classification"]),
                payment: int(&row["payment_msat"]),
            },
        );
    }
    result
}

/// One booked row of the transaction: its id, quantity hash and amount.
struct Leg {
    id: String,
    hash: Value,
    msat: i128,
}

/// A transaction's rows as its observations state them, or `None` when an
/// observation is missing, not authoritative, of another event, or does not
/// state the wallet's net (a sender's fee must be inside its net).
fn legs(
    shared: &Shared,
    rows: &[Value],
    context: &Context,
    file_round: bool,
) -> Option<(Vec<Leg>, Vec<Leg>, Vec<String>)> {
    let (mut senders, mut receivers, mut zero) = (Vec::new(), Vec::new(), Vec::new());
    let mut event = None;
    for at in &shared.rows {
        let row = &rows[*at];
        let id = anchor(row);
        let delta = shared.nets[&codec::pystr(&row["wallet_id"])];
        if delta == 0 {
            zero.push(codec::text(&row["id"]));
            continue;
        }
        let observation = context.observations.get(&id)?;
        if (!file_round && !codec::truth(&observation["authoritative_chain_observation"]))
            || *event.get_or_insert_with(|| observation["event_key"].clone())
                != observation["event_key"]
        {
            return None;
        }
        let fee = observation["fee_msat"]
            .as_i64()
            .map(i128::from)
            .unwrap_or(0);
        let amount = principal(observation);
        let leg = Leg {
            id,
            hash: observation["quantity_hash"].clone(),
            msat: amount,
        };
        match observation["direction"].as_str() {
            Some("outbound") if fee == 0 && -delta == amount => senders.push(leg),
            Some("inbound") if delta == amount => receivers.push(leg),
            _ => return None,
        }
    }
    senders.sort_by(|a, b| a.id.cmp(&b.id));
    receivers.sort_by(|a, b| a.id.cmp(&b.id));
    Some((senders, receivers, zero))
}

/// Which answers apply to a loss: a group key tells "rounds like this" apart
/// by where the owner's coins went, never by protocol.
fn group_key(shared: &Shared) -> String {
    let wallets = |legs: &[shared::Leg]| {
        legs.iter()
            .map(|leg| leg.wallet.clone())
            .collect::<BTreeSet<_>>()
    };
    let (from, to) = (wallets(&shared.inputs), wallets(&shared.outputs));
    let class = if to.is_empty() {
        "no_own_output"
    } else if to.is_subset(&from) {
        "same_wallet"
    } else {
        "between_wallets"
    };
    let join = |set: BTreeSet<String>| set.into_iter().collect::<Vec<_>>().join(",");
    format!("{class}:{}>{}", join(from), join(to))
}

#[derive(Default)]
pub(super) struct Compiled {
    pub claims: Vec<Value>,
    pub quarantines: Vec<Value>,
    /// Rows this rule books or holds; other rules leave them alone.
    pub touched: BTreeSet<String>,
    pub blocked: BTreeSet<String>,
    /// Single-wallet gains whose completeness this judgement proves; their
    /// classification is the receipt rule's (`privacy.rs`).
    pub receipts: BTreeSet<String>,
    /// Rows whose privacy boundary this judgement resolved: what it books
    /// and the receipts it proves. The tax engine's own privacy hold does
    /// not apply to them.
    pub privacy_resolved: BTreeSet<String>,
}

/// `samourai`: the rows the Samourai lifecycle rule books (their movement
/// stays its own; only a mix's residual becomes this question);
/// `skip`: rows other rules hold.
pub(super) fn compile(
    snapshot: &Snapshot,
    context: &Context,
    samourai: &BTreeSet<String>,
    skip: &BTreeSet<String>,
) -> Result<Compiled, String> {
    let mut result = Compiled::default();
    let rows = snapshot.rows();
    let mut judged = shared::judge(rows, snapshot)?;
    let mut offline = BTreeSet::new();
    for (id, round) in super::wasabi::rounds(snapshot) {
        if let std::collections::btree_map::Entry::Vacant(slot) = judged.entry(id.clone()) {
            offline.insert(id);
            slot.insert(Ok(round));
        }
    }
    if judged.is_empty() {
        return Ok(result);
    }
    let answers = answers(snapshot);
    let labels: BTreeMap<String, Value> = snapshot
        .wallets
        .iter()
        .map(|wallet| {
            let wallet = json!(wallet);
            (codec::pystr(&wallet["id"]), wallet["label"].clone())
        })
        .collect();
    for (txid, judged) in judged {
        let shared = match judged {
            Ok(shared) => shared,
            Err(shared::Unjudged::Hold(members, required_for, missing)) => {
                let mut detail = json!({"required_for": required_for});
                if !missing.is_empty() {
                    detail["missing_source_wallet_ids"] = json!(missing);
                }
                for at in members {
                    let row = &rows[at];
                    let id = codec::text(&row["id"]);
                    if context.excluded.contains(&id) || skip.contains(&id) {
                        continue;
                    }
                    result.quarantines.push(pairs::quarantine(
                        row,
                        &id,
                        "privacy_hop_unresolved",
                        &detail,
                    )?);
                    result.blocked.insert(id.clone());
                    result.touched.insert(id);
                }
                continue;
            }
            Err(_) => continue,
        };
        let ids: Vec<String> = shared
            .rows
            .iter()
            .map(|at| codec::text(&rows[*at]["id"]))
            .collect();
        // Reviewed custody, Samourai sources and excluded rows keep theirs.
        if ids
            .iter()
            .any(|id| skip.contains(id) || context.excluded.contains(id))
        {
            continue;
        }
        let lifecycle = ids.iter().any(|id| samourai.contains(id));
        if lifecycle && !ids.iter().all(|id| samourai.contains(id)) {
            continue;
        }
        let Some((senders, receivers, zero)) =
            legs(&shared, rows, context, offline.contains(&txid))
        else {
            continue;
        };
        let sent: i128 = senders.iter().map(|leg| leg.msat).sum();
        let received: i128 = receivers.iter().map(|leg| leg.msat).sum();
        if lifecycle && senders.len() != 1 {
            continue;
        }
        if received > sent {
            if lifecycle {
                continue;
            }
            // A single-wallet gain uses the existing acquisition review.
            if let ([], [receipt]) = (senders.as_slice(), receivers.as_slice()) {
                result.receipts.insert(receipt.id.clone());
                result.privacy_resolved.insert(receipt.id.clone());
                result.touched.extend(zero);
                continue;
            }
        }
        if !lifecycle {
            result.touched.extend(ids.iter().cloned());
        }
        let bundle = format!("shared:{txid}");
        let cells = crate::quantity::allocation::allocate_msat_fifo(
            &json!(senders
                .iter()
                .map(|leg| json!([leg.id, leg.msat]))
                .collect::<Vec<_>>()),
            &json!(receivers
                .iter()
                .map(|leg| json!([leg.id, leg.msat]))
                .collect::<Vec<_>>()),
            Some(&json!(sent.min(received))),
        )
        .map_err(|error| error.code.to_owned())?;
        let by_id = |legs: &[Leg], id: &Value| -> Value {
            let id = codec::text(id);
            legs.iter()
                .find(|leg| leg.id == id)
                .map(|leg| leg.hash.clone())
                .expect("allocated leg")
        };
        for cell in array(&cells["cells"]).iter().filter(|_| !lifecycle) {
            let amount = codec::wide(&cell["amount_msat"]);
            let (source, target) = (
                codec::wide(&cell["source_start_msat"]),
                codec::wide(&cell["sink_start_msat"]),
            );
            let hash = by_id(&senders, &cell["source_id"]);
            let mut movement = claim(
                format!(
                    "shared:{txid}:{}:{source}:{amount}",
                    codec::text(&cell["source_id"])
                ),
                slice(&hash, source, source + amount),
                "internal_verified",
                true,
                MOVE,
            );
            movement["target"] = slice(
                &by_id(&receivers, &cell["sink_id"]),
                target,
                target + amount,
            );
            movement["atomic_bundle_id"] = json!(bundle);
            result.claims.push(movement);
        }
        if received > sent {
            // The finalized projection already carves inbound rows at
            // target boundaries. Only the uncovered slice needs a kind.
            let mut pending = false;
            for (leg, remaining) in receivers.iter().zip(array(&cells["sink_remaining"])) {
                let gain = codec::wide(&remaining[1]);
                if gain == 0 {
                    continue;
                }
                let row = shared
                    .rows
                    .iter()
                    .map(|&at| &rows[at])
                    .find(|row| anchor(*row) == leg.id)
                    .expect("receiver has an observed row");
                if !super::privacy::acquisition_kind(row) {
                    pending = true;
                    result.quarantines.push(pairs::quarantine(
                        row,
                        &leg.id,
                        "privacy_hop_unresolved",
                        &json!({
                            "required_for":"classify_shared_receipt",
                            "classifiable_receipt":true,
                            "receipt_msat":gain,
                        }),
                    )?);
                }
            }
            if pending {
                result.blocked.extend(ids);
            } else {
                result.privacy_resolved.extend(ids);
            }
            continue;
        }
        // Each sender's unallocated slice: the residual.
        let mut residual: Vec<(Value, i128, i128)> = Vec::new();
        for (leg, remaining) in senders.iter().zip(array(&cells["source_remaining"])) {
            let remaining = codec::wide(&remaining[1]);
            if remaining > 0 {
                residual.push((leg.hash.clone(), leg.msat - remaining, leg.msat));
            }
        }
        let loss = sent - received;
        if loss == 0 {
            result.privacy_resolved.extend(ids.iter().cloned());
            continue;
        }
        let answer = answers.get(&txid).filter(|answer| {
            answer.inputs == shared.input_outpoints()
                && answer.outputs == shared.output_outpoints()
                && answer.residual == loss
                && validate_split(
                    &answer.classification,
                    loss,
                    answer.payment,
                    shared.total_fee_msat,
                )
                .is_ok()
        });
        if let Some(answer) = answer {
            result.claims.extend(answered(answer, &residual));
            result.privacy_resolved.extend(ids.iter().cloned());
            continue;
        }
        for (hash, start, end) in &residual {
            result.claims.push(claim(
                format!("shared:{txid}:residual:{}:{start}", codec::text(hash)),
                slice(hash, *start, *end),
                "custody_suspense",
                true,
                HOLD,
            ));
        }
        let wallets: BTreeSet<_> = shared
            .nets
            .keys()
            .map(|wallet| labels.get(wallet).cloned().unwrap_or_else(|| json!(wallet)))
            .map(|label| codec::text(&label))
            .collect();
        let mut detail = json!({
            "txid": txid,
            "own_in_msat": shared.own_in_msat(),
            "own_out_msat": shared.own_out_msat(),
            "residual_msat": loss,
            "total_fee_msat": shared.total_fee_msat,
            "suggested_classification": shared
                .total_fee_msat
                .filter(|fee| loss <= *fee)
                .map(|_| "network_fee"),
            "group_key": group_key(&shared),
            "wallets": wallets,
            "own_inputs": shared.input_outpoints(),
            "own_outputs": shared.output_outpoints(),
            "required_for": "shared_residual_classification",
        });
        if let Some(stale) = answers.get(&txid) {
            detail["stale_answer_id"] = json!(stale.id);
        }
        for at in &shared.rows {
            let row = &rows[*at];
            let id = codec::text(&row["id"]);
            if zero.contains(&id) {
                continue;
            }
            result
                .quarantines
                .push(pairs::quarantine(row, &id, HOLD, &detail)?);
            result.blocked.insert(id);
        }
    }
    Ok(result)
}

/// The claims an answer books on the residual slices, in sender order: an
/// outside payment's amount first, the rest as the answer's fee; an outside
/// loss as lost coins. Reviewed priority: the owner said so.
fn answered(answer: &Answer, residual: &[(Value, i128, i128)]) -> Vec<Value> {
    let mut claims = Vec::new();
    let mut payment = answer.payment.unwrap_or(0);
    let mut push = |hash: &Value, start: i128, end: i128, kind: &str| {
        let (reason, destination, subtype) = match kind {
            "external_payment" => (
                "shared_residual_external_payment",
                "external",
                json!("payment"),
            ),
            "external_loss" => ("shared_residual_external_loss", "external", json!("lost")),
            "service_fee" => ("shared_residual_service_fee", "external", json!("payment")),
            _ => ("shared_residual_network_fee", "fee", Value::Null),
        };
        let mut item = claim(
            format!("shared-answer:{}:{}:{start}", answer.id, codec::text(hash)),
            slice(hash, start, end),
            "external_confirmed",
            true,
            reason,
        );
        item["priority"] = json!({"$enum":"ClaimPriority.REVIEWED_COMPONENT","value":10});
        item["atomic_bundle_id"] = json!(format!("shared-answer:{}", answer.id));
        item["destination_kind"] = json!(destination);
        item["external_economic_subtype"] = subtype;
        claims.push(item);
    };
    for (hash, start, end) in residual {
        let mut start = *start;
        if payment > 0 {
            let cut = (start + payment).min(*end);
            push(hash, start, cut, &answer.classification);
            payment -= cut - start;
            start = cut;
        }
        if start < *end {
            let kind = if answer.payment.is_some() {
                "network_fee"
            } else {
                answer.classification.as_str()
            };
            push(hash, start, *end, kind);
        }
    }
    claims
}
