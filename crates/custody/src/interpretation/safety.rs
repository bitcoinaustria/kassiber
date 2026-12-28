//! Composed comparison seam through privacy, raw holds and dependency closure.
//! Native HTLC production is composed before graph derivation and reconciliation.
use super::{
    amount_time, array, bark, btcpay_chain, channels, counterpart, exchange, exchange_lightning,
    holds::{self, Ids},
    native, pairs, pipeline, privacy, reconciliation, recorded, samourai, shared_transaction,
    Context,
};
use crate::{codec, snapshot::Snapshot};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn ids(items: &Value) -> Ids {
    array(items).iter().map(codec::text).collect()
}
fn blocked(items: &[Value]) -> Ids {
    items
        .iter()
        .map(|item| codec::text(&item["transaction_id"]))
        .collect()
}

pub(super) fn compile(snapshot: &Snapshot, context: &Context) -> Result<Value, String> {
    Ok(compose_impl(snapshot, context, &[], true).unwrap_or_else(|error| json!({"error":error})))
}

pub(super) fn compose(
    snapshot: &Snapshot,
    context: &Context,
    components: &[Value],
) -> Result<Value, String> {
    compose_impl(snapshot, context, components, false)
}

fn compose_impl(
    snapshot: &Snapshot,
    context: &Context,
    components: &[Value],
    diagnostics: bool,
) -> Result<Value, String> {
    let run = || {
        let channel = channels::compute(snapshot)?;
        let channel_roles = channel["roles"].as_object().expect("role map");
        let mut channel_quarantines = Vec::new();
        for (id, role) in channel_roles {
            if role != "channel_open_mismatch" && role != "channel_close_mismatch" {
                continue;
            }
            let row = snapshot
                .transactions
                .iter()
                .find(|row| row.get("id").is_some_and(|v| v == id))
                .map(|row| json!(row))
                .unwrap_or(json!({}));
            channel_quarantines.push(json!({"transaction_id":id,"workspace_id":row["workspace_id"],"profile_id":row["profile_id"],"reason":if role == "channel_open_mismatch" {"channel_open_unresolved"} else {"channel_close_unresolved"},"detail_json":pairs::detail_json(&json!({"channel_role":role,"required_for":"complete_channel_lifecycle"}))?}));
        }
        let channel_blocked = blocked(&channel_quarantines);
        let samourai = samourai::compile(snapshot, context)?;
        // Shared transactions judged across the book; Samourai sources keep
        // their own lifecycle rule, apart from a mix's residual question.
        let shared = shared_transaction::compile(
            snapshot,
            context,
            &ids(&samourai["touched_ids"]),
            &ids(&samourai["blocked_transaction_ids"]),
        )?;
        let rows = pipeline::Rows::Snapshot(snapshot);
        let has_chain = context
            .canonical
            .iter()
            .iter()
            .any(|event| event.chain_namespace());
        // The snapshot records hold the same fields as `rows`.
        let has_hashes = snapshot.transactions.iter().any(|row| {
            row.get("payment_hash")
                .is_some_and(|hash| !hash.is_null() && hash != "")
        });
        let auto = if has_chain || has_hashes {
            match rows.records() {
                Some(records) => recorded::detect(records)?.0,
                None => recorded::detect(rows.values())?.0,
            }
        } else {
            Vec::new()
        };
        // Split exchange payouts are not row-matched pairs, so a book with
        // platform rows is searched even without same-txid candidates.
        let (auto, mut exchange_proofs) = if !exchange::applies(&auto, snapshot) {
            (auto, exchange::Proofs::new())
        } else {
            exchange::promote(auto, context, snapshot, &native::dismissed(snapshot)?)?
        };
        // A split Bark send forms no row-matched pair, so a book with Bark
        // sync rows is searched even without same-txid candidates.
        let (auto, bark_proofs) = if auto.is_empty() && !bark::applies(snapshot) {
            (auto, exchange::Proofs::new())
        } else {
            bark::promote(auto, context, snapshot, &native::dismissed(snapshot)?)?
        };
        exchange_proofs.extend(bark_proofs);
        // BTCPay wallet-source rows the sync wrote, proven by an owned
        // observed row of the same transaction.
        let (auto, btcpay_proofs) =
            btcpay_chain::promote(auto, context, snapshot, &native::dismissed(snapshot)?)?;
        exchange_proofs.extend(btcpay_proofs);
        let mut auto = auto;
        let loan_ids = || {
            snapshot
                .loan_legs
                .iter()
                .filter_map(|leg| leg.get("transaction_id"))
                .filter(|&id| codec::truth(id))
                .map(codec::pystr)
        };
        // Rows another rule pairs, holds or covers; the exchange and
        // payment-hash rules below take none of them. `outright` names the
        // rows other rules own outright: Samourai, channel and loan rows.
        // Bark rows the sync wrote take part in the recorded counterparts
        // below even in a book without platform rows (a file-imported own
        // wallet on the other side).
        let platforms = amount_time::applies(snapshot) || bark::applies(snapshot);
        let mut outright: Ids = Ids::new();
        let mut taken: Ids = Ids::new();
        if platforms || has_hashes {
            outright.extend(ids(&samourai["touched_ids"]));
            outright.extend(shared.touched.iter().cloned());
            outright.extend(channel_roles.keys().cloned());
            outright.extend(array(&channel["pairs"]).iter().flat_map(holds::anchors));
            outright.extend(loan_ids());
            taken.extend(auto.iter().flat_map(holds::anchors));
            taken.extend(outright.iter().cloned());
        }
        // A platform's Lightning payout or deposit and the owner's Lightning
        // wallet, or two of the owner's Lightning wallets, naming one settled
        // payment hash.
        let mut lightning = exchange_lightning::Linked::default();
        if has_hashes {
            lightning =
                exchange_lightning::link(context, snapshot, &native::dismissed(snapshot)?, &taken)?;
            taken.extend(lightning.linked.iter().cloned());
            taken.extend(lightning.held.iter().cloned());
            outright.extend(lightning.linked.iter().cloned());
            outright.extend(lightning.held.iter().cloned());
            auto.append(&mut lightning.pairs);
        }
        let mut exchange_ids: Ids = exchange_proofs
            .keys()
            .flat_map(|(a, b)| [a.clone(), b.clone()])
            .collect();
        exchange_ids.extend(lightning.linked.iter().cloned());
        // Native HTLC proofs bind a payment hash to both legs; they reserve
        // their rows before an amount-and-time match could take one.
        let mut occupied = context.excluded.clone();
        occupied.extend(ids(&samourai["touched_ids"]));
        occupied.extend(shared.touched.iter().cloned());
        occupied.extend(channel_roles.keys().cloned());
        occupied.extend(recorded::resolved_ids(&auto, context, true));
        occupied.extend(exchange_ids.iter().cloned());
        occupied.extend(lightning.held.iter().cloned());
        occupied.extend(array(&channel["pairs"]).iter().flat_map(holds::anchors));
        occupied.extend(loan_ids());
        let native = native::compute(snapshot, context, &occupied)?;
        let native_ids: Ids = native
            .proofs
            .keys()
            .flat_map(|(a, b)| [a.clone(), b.clone()])
            .collect();
        let native_blocked = blocked(&native.quarantines);
        // Platform rows without a usable txid, by exact amount and time,
        // among the rows no rule above claims.
        let mut window = amount_time::Linked::default();
        if platforms {
            taken.extend(native_ids.iter().cloned());
            taken.extend(native_blocked.iter().cloned());
            outright.extend(native_ids.iter().cloned());
            outright.extend(native_blocked.iter().cloned());
            window = amount_time::link(context, snapshot, &native::dismissed(snapshot)?, &taken)?;
            auto.append(&mut window.pairs);
            exchange_ids.extend(
                window
                    .proofs
                    .keys()
                    .flat_map(|(a, b)| [a.clone(), b.clone()]),
            );
            exchange_proofs.append(&mut window.proofs);
            // Recorded counterparts (a file-imported own-wallet row naming
            // its txid, another platform's row), among the rows the
            // observer-backed rules above left free.
            outright.extend(window.held.iter().cloned());
            taken.extend(window.held.iter().cloned());
            let mut recorded = counterpart::link(
                context,
                snapshot,
                &native::dismissed(snapshot)?,
                &mut auto,
                &outright,
                &taken,
            )?;
            auto.append(&mut recorded.pairs);
            exchange_ids.extend(
                recorded
                    .proofs
                    .keys()
                    .flat_map(|(a, b)| [a.clone(), b.clone()]),
            );
            exchange_proofs.append(&mut recorded.proofs);
            window.quarantines.append(&mut recorded.quarantines);
            window.held.append(&mut recorded.held);
        }
        window.held.extend(lightning.held);
        window.quarantines.append(&mut lightning.quarantines);
        // A BTCPay wallet-source send whose transaction another wallet
        // names, left free by every rule above: held, never a disposal.
        // A same-txid row match between two unobserved rows neither moves
        // nor holds, so it claims nothing.
        let observed = |id: String| {
            context
                .observations
                .get(&id)
                .is_some_and(|o| codec::truth(&o["authoritative_chain_observation"]))
        };
        let mut claimed: Ids = auto
            .iter()
            .filter(|pair| {
                pairs::source_name(pair) != "row_matched"
                    || observed(super::anchor(&pair["out"]))
                    || observed(super::anchor(&pair["in"]))
            })
            .flat_map(holds::anchors)
            .collect();
        claimed.extend(exchange_ids.iter().cloned());
        claimed.extend(native_ids.iter().cloned());
        claimed.extend(native_blocked.iter().cloned());
        claimed.extend(window.held.iter().cloned());
        claimed.extend(ids(&samourai["touched_ids"]));
        claimed.extend(shared.touched.iter().cloned());
        claimed.extend(channel_roles.keys().cloned());
        claimed.extend(array(&channel["pairs"]).iter().flat_map(holds::anchors));
        claimed.extend(loan_ids());
        let mut unproven = btcpay_chain::hold(context, snapshot, &claimed)?;
        window.held.append(&mut unproven.held);
        window.quarantines.append(&mut unproven.quarantines);
        let native_trace = diagnostics.then(|| json!({"occupied_ids":occupied,"pairs":native.pairs,"proofs":native.proof_values,"quarantines":native.quarantines}));
        let mut reserved = native_ids.clone();
        reserved.extend(native_blocked.iter().cloned());
        reserved.extend(exchange_ids.iter().cloned());
        reserved.extend(window.held.iter().cloned());
        reserved.extend(shared.touched.iter().cloned());
        let mut prepared =
            pipeline::prepare_with_samourai(snapshot, context, rows, auto, &reserved, &samourai)?;
        prepared
            .candidates
            .extend(array(&channel["pairs"]).iter().cloned());
        let rows = &prepared.rows;
        let wallets: BTreeMap<_, _> = snapshot
            .wallets
            .iter()
            .map(|wallet| (codec::pystr(&json!(wallet)["id"]), json!(wallet)))
            .collect();
        let derived = &prepared.candidates;
        // Unchanged snapshot rows are read from their records, which hold the
        // same fields and read faster.
        let excluded_txids = snapshot.excluded_txids.as_deref().unwrap_or_default();
        let mut privacy_resolved = ids(&samourai["candidate_ids"]);
        privacy_resolved.extend(shared.touched.iter().cloned());
        let privacy = if let Some(records) = rows.records() {
            privacy::compute(
                records,
                &prepared.recorded,
                derived,
                context,
                &wallets,
                &privacy_resolved,
                &native_ids,
                excluded_txids,
                &shared.receipts,
            )?
        } else {
            privacy::compute(
                rows.values(),
                &prepared.recorded,
                derived,
                context,
                &wallets,
                &privacy_resolved,
                &native_ids,
                excluded_txids,
                &shared.receipts,
            )?
        };
        let derivation_blocked = blocked(&prepared.derivation_quarantines);
        let mut touched = derivation_blocked.clone();
        touched.extend(derived.iter().flat_map(holds::anchors));
        touched.extend(shared.touched.iter().cloned());
        // Pairs are borrowed from their producers; each holds its rows.
        let mut candidates: Vec<&Value> = prepared
            .recorded
            .iter()
            .filter(|pair| holds::anchors(pair).is_disjoint(&touched))
            .collect();
        candidates.extend(array(&samourai["pairs"]));
        candidates.extend(derived.iter());
        candidates.extend(native.pairs.iter());
        let mut other_blocked = derivation_blocked;
        other_blocked.extend(channel_blocked);
        other_blocked.extend(native_blocked);
        other_blocked.extend(ids(&privacy["blocked_transaction_ids"]));
        other_blocked.extend(ids(&samourai["blocked_transaction_ids"]));
        other_blocked.extend(shared.blocked.iter().cloned());
        other_blocked.extend(window.held.iter().cloned());
        let mut resolved = context.excluded.clone();
        resolved.extend(exchange_ids);
        resolved.extend(native_ids);
        resolved.extend(ids(&samourai["touched_ids"]));
        resolved.extend(shared.touched.iter().cloned());
        resolved.extend(recorded::resolved_ids(&prepared.recorded, context, true));
        resolved.extend(channel_roles.keys().cloned());
        resolved.extend(array(&channel["pairs"]).iter().flat_map(holds::anchors));
        resolved.extend(
            snapshot
                .loan_legs
                .iter()
                .filter_map(|leg| leg.get("transaction_id"))
                .filter(|id| codec::truth(id))
                .map(codec::pystr),
        );
        let mut non_events: Ids = snapshot
            .loan_legs
            .iter()
            // Interest is an ordinary external spend. Only the reviewed
            // principal is suppressed when its tax slice is composed.
            .filter(|leg| leg.get("interest_msat").is_none_or(Value::is_null))
            .filter_map(|leg| leg.get("transaction_id"))
            .filter(|id| !id.is_null() && *id != "")
            .map(codec::text)
            .collect();
        non_events.extend(
            channel_roles
                .iter()
                .filter(|(_, role)| *role == "channel_open" || *role == "channel_close")
                .map(|(id, _)| id.clone()),
        );
        macro_rules! holds {
            ($rows:expr, $derivation:expr) => {
                holds::compute(holds::Inputs {
                    rows: $rows,
                    derivation_rows: $derivation,
                    pairs: &candidates,
                    wallets: &wallets,
                    has_chain_events: has_chain,
                    excluded: &context.excluded,
                    blocked: &other_blocked,
                    resolved: &resolved,
                })?
            };
        }
        let holds = match (rows.records(), prepared.normalized.records()) {
            (Some(rows), Some(derivation)) => holds!(rows, derivation),
            (Some(records), None) => match prepared.normalized.layered() {
                Some(derivation) => holds!(records, &derivation[..]),
                None => holds!(records, prepared.normalized.values()),
            },
            (None, Some(derivation)) => holds!(rows.values(), derivation),
            (None, None) => holds!(rows.values(), prepared.normalized.values()),
        };
        let kept = holds::without_held(&candidates, &holds.blocked_ids);
        let derived = holds::without_held(&derived.iter().collect::<Vec<_>>(), &holds.blocked_ids);
        let mut released_context = None;
        let mut native_reconciliations = Vec::new();
        if components.iter().any(|c| {
            c["effective_state"] == "active"
                && c["conservation_mode"] == "quantity"
                && !codec::truth(&c["economic_terms"])
        }) {
            let mut candidate_context = context.clone();
            candidate_context.excluded.clear();
            let candidates = pairs::compile_with_proofs(
                &kept,
                &candidate_context,
                snapshot,
                &native.proofs,
                &exchange_proofs,
            )?;
            let mut blocked = other_blocked.clone();
            blocked.extend(ids(&candidates["blocked_transaction_ids"]));
            blocked.extend(holds.pending_ids.iter().cloned());
            blocked.extend(holds.blocked_ids.iter().cloned());
            let source_hashes: Ids = array(&candidates["claims"])
                .iter()
                .map(|claim| codec::text(&claim["source"]["observation_hash"]))
                .collect();
            let anchors: Ids = context
                .observations
                .values()
                .filter(|observation| {
                    source_hashes.contains(&codec::text(&observation["quantity_hash"]))
                })
                .map(|observation| codec::text(&observation["anchor_transaction_id"]))
                .collect();
            let rows = rows
                .values()
                .iter()
                .filter(|row| anchors.contains(&codec::text(&row["id"])))
                .map(|row| (codec::text(&row["id"]), row.clone()))
                .collect();
            native_reconciliations = reconciliation::reconcile(
                components,
                &context.observations,
                array(&candidates["claims"]),
                &blocked,
                &rows,
            )?;
            let reconciled: Ids = native_reconciliations
                .iter()
                .map(|c| codec::text(&c["component_id"]))
                .collect();
            for component in components
                .iter()
                .filter(|c| reconciled.contains(&codec::pystr(&c["id"])))
            {
                for leg in array(&component["legs"]) {
                    released_context
                        .get_or_insert_with(|| context.clone())
                        .excluded
                        .remove(&super::reviewed::anchor(leg));
                }
            }
        }
        let context = released_context.as_ref().unwrap_or(context);
        let compiled =
            pairs::compile_with_proofs(&kept, context, snapshot, &native.proofs, &exchange_proofs)?;
        let mut claims = array(&compiled["claims"]).to_vec();
        claims.extend(array(&samourai["fee_claims"]).iter().cloned());
        claims.extend(shared.claims.iter().cloned());
        let pair_blocked = ids(&compiled["blocked_transaction_ids"]);
        let transient: Ids = holds
            .transient_ids
            .difference(&pair_blocked)
            .filter(|id| !other_blocked.contains(*id))
            .cloned()
            .collect();
        let mut all_blocked = other_blocked;
        all_blocked.extend(pair_blocked);
        all_blocked.extend(holds.blocked_ids.iter().cloned());
        let mut quarantines = prepared.derivation_quarantines;
        quarantines.extend(array(&compiled["quarantines"]).iter().cloned());
        quarantines.extend(channel_quarantines);
        quarantines.extend(array(&privacy["quarantines"]).iter().cloned());
        quarantines.extend(array(&samourai["quarantines"]).iter().cloned());
        quarantines.extend(shared.quarantines.iter().cloned());
        quarantines.extend(native.quarantines);
        quarantines.extend(holds.quarantines.iter().cloned());
        quarantines.append(&mut window.quarantines);
        let mut result = json!({"non_event_transaction_ids":non_events,"native_audits":pairs::native_audits(&derived,context)?,"blocked_transaction_ids":all_blocked,"transient_blocked_transaction_ids":transient});
        // The lists move into the result; `json!` would copy them.
        result["claims"] = Value::Array(claims);
        result["quarantines"] = Value::Array(quarantines);
        if diagnostics {
            result.as_object_mut().unwrap().extend(
                json!({"native_transitions":native_trace,"handled_ids":prepared.handled,"privacy":privacy,"holds":holds,"pair_inputs_before_holds":candidates,"pair_inputs":kept,"derived_pairs":derived})
                    .as_object_mut().unwrap().iter_mut().map(|(key, value)| (key.clone(), value.take()))
            );
        }
        if !components.is_empty() {
            result["native_component_reconciliations"] = json!(native_reconciliations);
        }
        if !shared.privacy_resolved.is_empty() {
            result["privacy_resolved_transaction_ids"] = json!(shared.privacy_resolved);
        }
        Ok::<_, String>(result)
    };
    run()
}
