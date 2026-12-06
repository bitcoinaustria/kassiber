//! BTCPay on-chain wallet history (a `custom` wallet whose `sync_source` is
//! `btcpay`, not the Bark wallet or a payment ledger;
//! docs/reference/custody-resolution.md#btcpay-on-chain-wallet-history).
//! Greenfield's wallet history states only the net amount that left the
//! wallet: no fee, outputs or addresses. A manual send is stored with its
//! fee inside the amount and fee 0, a payout's with the fee its payouts
//! imply; either way its amount alone never says what part reached whom.
//!
//! Such a send whose transaction another wallet of the book names (an
//! observed receipt, an exchange deposit, a file record) may be a move
//! between the owner's own wallets. When no rule links it, it is held
//! (`UNPROVEN`), and so are those rows, instead of booking a disposal beside
//! new acquisitions. A send naming a transaction no other wallet names stays
//! a payment.
use super::{
    amount_time, anchor,
    exchange::{self, Direction, ExchangeTxidProof, Output, Proofs},
    holds::{invalid_transfer_identity, Ids},
    pairs::{self, source_name},
    Context,
};
use crate::{
    codec::{text, truth},
    evidence,
    fields::{Fields, Row},
    graph::{self, ownership::Index},
    python_text::PythonText,
    snapshot::{Record, Snapshot},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The hold of a BTCPay send no rule links whose transaction another
/// wallet of the book names.
pub(super) const UNPROVEN: &str = "btcpay_send_unproven";

/// The normalized wallet fact the journal loader derives for a BTCPay
/// on-chain wallet source: a wallet configured with `sync_source = btcpay`
/// whose `payment_method_id` is not the Bark wallet's (`BARK_METHODS`) and
/// whose `source_mode` is not a payment ledger's (`LEDGER_MODES`). Only
/// `true` crosses into custody; the raw configuration never does.
pub const WALLET_SOURCE: &str = "btcpay_wallet_source";

/// The Bark wallet's payment method, also as plugins before 0.10 named it
/// (`BARK`, canonically `BARK-CHAIN`), after trimming, uppercasing and
/// reading `_` as `-`; its rows have their own rule.
pub const BARK_METHODS: [&str; 3] = ["BTC-ARK", "BARK", "BARK-CHAIN"];

/// A payment ledger's `source_mode` (`wallets::btcpay::ledger::SOURCE_MODE`
/// and the setup action's name), trimmed and lowercased.
pub const LEDGER_MODES: [&str; 2] = ["payments", "payment_ledger"];

/// Whether the row's wallet is a BTCPay on-chain wallet source: a `custom`
/// wallet carrying the loader's `WALLET_SOURCE` fact.
pub(super) fn wallet_source<R: Fields + ?Sized>(row: &R) -> bool {
    if text(row.at("wallet_kind")).py_strip().py_lower() != "custom" {
        return false;
    }
    let config = graph::transfer_object_ref(if truth(row.at("config_json")) {
        row.at("config_json")
    } else {
        row.at("wallet_config_json")
    });
    *config.field(WALLET_SOURCE) == Value::Bool(true)
}

/// Whether the row is a BTCPay wallet-source send: graphless and outbound.
/// Its amount is BTCPay's net debit; whether its fee is inside it (fee 0)
/// or apart (a payout told it), its outputs are unknown.
pub(super) fn send<R: Fields + ?Sized>(row: &R, observation: &Value) -> bool {
    wallet_source(row)
        && observation["direction"] == "outbound"
        && !truth(&observation["authoritative_chain_observation"])
}

/// The holds this rule adds: the sends and the rows naming their
/// transactions.
#[derive(Default)]
pub(super) struct Held {
    pub quarantines: Vec<Value>,
    pub held: Ids,
}

/// Hold each BTCPay wallet-source send that no rule claimed, the owner
/// decided nothing about, and whose transaction a row of another wallet
/// names; hold those rows as waiting on it. `claimed` names every row
/// another rule pairs, holds or owns.
pub(super) fn hold(context: &Context, snapshot: &Snapshot, claimed: &Ids) -> Result<Held, String> {
    let mut out = Held::default();
    let free = |id: &str| !claimed.contains(id) && !context.excluded.contains(id);
    let sends: Vec<(String, &Record)> = snapshot
        .transactions
        .iter()
        .filter_map(|row| {
            let id = anchor(row);
            let observation = context.observations.get(&id)?;
            (free(&id)
                && send(row, observation)
                && !amount_time::decided(row)
                && !invalid_transfer_identity(row)
                && row.onchain_scope().is_some())
            .then_some((id, row))
        })
        .collect();
    if sends.is_empty() {
        return Ok(out);
    }
    let mut by_scope: BTreeMap<_, Vec<(String, &Record)>> = BTreeMap::new();
    for row in &snapshot.transactions {
        let Some(scope) = row.onchain_scope() else {
            continue;
        };
        let id = anchor(row);
        if !id.is_empty() && context.observations.contains_key(&id) {
            by_scope.entry(scope).or_default().push((id, row));
        }
    }
    let mut waiting: BTreeMap<String, (&Record, Vec<String>)> = BTreeMap::new();
    for (id, row) in sends {
        let scope = row.onchain_scope().expect("scoped send");
        let others: Vec<&(String, &Record)> = by_scope
            .get(&scope)
            .into_iter()
            .flatten()
            .filter(|(other, other_row)| {
                *other != id
                    && other_row.at("wallet_id") != row.at("wallet_id")
                    && !context.excluded.contains(other)
            })
            .collect();
        if others.is_empty() {
            continue;
        }
        let names: Vec<&str> = others.iter().map(|(other, _)| other.as_str()).collect();
        out.quarantines.push(pairs::quarantine(
            &row.json(),
            &id,
            UNPROVEN,
            &json!({
                "txid": scope.2,
                "counterpart_transaction_ids": names,
                "required_for": "complete_transfer_component",
            }),
        )?);
        out.held.insert(id.clone());
        for (other, other_row) in others {
            if free(other) {
                waiting
                    .entry(other.clone())
                    .or_insert_with(|| (other_row, Vec::new()))
                    .1
                    .push(id.clone());
            }
        }
    }
    for (id, (row, blockers)) in waiting {
        if out.held.contains(&id) {
            continue;
        }
        out.quarantines.push(pairs::quarantine(
            &row.json(),
            &id,
            amount_time::DEPENDENT,
            &json!({
                "blocked_by_transaction_ids": blockers,
                "blocked_by_reason": UNPROVEN,
                "required_for": "complete_transfer_component",
            }),
        )?);
        out.held.insert(id);
    }
    Ok(out)
}

/// The evidence of an exact move between a BTCPay wallet-source row and an
/// owned observed row of the same transaction.
pub(super) const SOURCE: &str = "btcpay_txid_exact";

/// The `_kassiber_provenance.import_source` the BTCPay sync stamps on its
/// wallet-history rows (file imports always strip the marker).
const SYNC_MARKER: &str = "btcpay";

pub(super) fn pair_id(txid: &str, outputs: &[Output]) -> String {
    let vouts = exchange::pair_id(txid, outputs);
    format!(
        "btcpay-txid:{}",
        vouts.strip_prefix("exchange-txid:").unwrap_or_default()
    )
}

/// Whether the BTCPay sync wrote this row: the journal loader proved it
/// (row-bound provenance of the row's quantities and raw object, as it
/// read them outside every file import batch) and its raw object still
/// carries the sync's marker and names `txid`.
fn synced(
    row: &Value,
    id: &str,
    txid: &str,
    provenance: &BTreeMap<String, (String, String)>,
) -> Result<bool, String> {
    let Some((observed, graph_hash)) = provenance.get(id) else {
        return Ok(false);
    };
    if evidence::observed_hash(row).map_err(|e| e.to_string())?.0 != *observed
        || evidence::graph_hash(&row["raw_json"])
            .map_err(|e| e.to_string())?
            .0
            != *graph_hash
    {
        return Ok(false);
    }
    let raw = graph::transfer_object(&row["raw_json"]);
    Ok(
        text(&raw["_kassiber_provenance"]["import_source"]) == SYNC_MARKER
            && graph::strict_txid(&raw["TransactionId"]).as_deref() == Some(txid),
    )
}

/// One move a BTCPay row makes: the other row and the outputs it moved.
struct Leg<'a> {
    id: String,
    row: &'a Record,
    outputs: Vec<Output>,
}

/// A BTCPay send's moves: every other row naming its transaction is an
/// owned observed receipt in its own wallet; their graph's owned outputs
/// have one owner each, the owners are exactly the receiving wallets and
/// each receipt is exactly its wallet's outputs; and BTCPay's net debit is
/// exactly those outputs plus the graph's miner fee (`sum(vin) - sum(vout)`),
/// whose stated fee, if any, is that fee. Returns the legs and the fee the
/// moves book from the graph (0 when the row states it).
fn send_legs<'a>(
    source: &Value,
    others: &[(String, &'a Record)],
    context: &Context,
    scope: &graph::ownership::TransferScope,
    index: Index<'_>,
) -> Result<Option<(Vec<Leg<'a>>, i128)>, String> {
    if source["amount_includes_fee"] != true {
        return Ok(None);
    }
    let jsons: Vec<_> = others.iter().map(|(_, row)| row.json()).collect();
    let mut receipts = Vec::with_capacity(others.len());
    for ((id, _), json) in others.iter().zip(&jsons) {
        let target = &context.observations[id];
        if target["direction"] != "inbound" || !exchange::withdrawal_shape(source, target) {
            return Ok(None);
        }
        receipts.push((&**json, &**target));
    }
    let split = if let [(row, target)] = receipts.as_slice() {
        exchange::receipt_outputs(row, target, scope, index)?.map(|outputs| vec![outputs])
    } else {
        exchange::split_outputs(&receipts, scope, index)?
    };
    let Some(split) = split else {
        return Ok(None);
    };
    let mut fee = None;
    for (row, _) in &receipts {
        let found = exchange::graph_fee(row, scope, index)?;
        if found.is_none() || (fee.is_some() && found != fee) {
            return Ok(None);
        }
        fee = found;
    }
    let fee = fee.expect("one receipt or more");
    let paid: i128 = split.iter().flatten().map(|o| o.amount_msat).sum();
    let gross = source["amount_msat"].as_i64().map(i128::from);
    let stated = source["fee_msat"].as_i64().map(i128::from);
    if gross != Some(paid + fee) || !(stated == Some(0) || stated == Some(fee)) {
        return Ok(None);
    }
    let legs = others
        .iter()
        .zip(split)
        .map(|((id, row), outputs)| Leg {
            id: id.clone(),
            row,
            outputs,
        })
        .collect();
    Ok(Some((legs, if stated == Some(0) { fee } else { 0 })))
}

/// A BTCPay receipt's move: the one other row naming its transaction is an
/// owned observed send whose inputs are its wallet's alone, whose owned
/// outputs are that wallet's change, and whose outputs the book does not
/// own add up to exactly the receipt (`exchange::deposit_outputs`).
fn receipt_leg<'a>(
    target: &Value,
    others: &[(String, &'a Record)],
    context: &Context,
    scope: &graph::ownership::TransferScope,
    index: Index<'_>,
) -> Result<Option<Leg<'a>>, String> {
    let [(id, row)] = others else {
        return Ok(None);
    };
    let source = &context.observations[id];
    if source["direction"] != "outbound" || !exchange::deposit_shape(source, target) {
        return Ok(None);
    }
    Ok(
        exchange::deposit_outputs(&row.json(), source, scope, index)?.map(|(outputs, _)| Leg {
            id: id.clone(),
            row: *row,
            outputs,
        }),
    )
}

/// Exact moves of BTCPay wallet-source rows the sync wrote: a send (manual
/// sweep or payout) to owned wallets, one or several, whose observed graph
/// proves it exactly, and a receipt from an owned send. Each leg is bound
/// to both quantities and its outputs; a send of unknown fee books the
/// graph's miner fee on one leg. The same-txid row matches of linked rows
/// give way; anything less exact keeps them (the authority-conflict hold)
/// or this module's hold. A dismissed leg undoes the whole move.
pub(super) fn promote(
    mut pairs: Vec<Value>,
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
) -> Result<(Vec<Value>, Proofs), String> {
    let mut proofs = Proofs::new();
    let provenance = super::bark::bark_provenance(snapshot);
    if provenance.is_empty() {
        return Ok((pairs, proofs));
    }
    let index = Index(snapshot.owned_index.as_ref());
    let mut by_scope: BTreeMap<_, Vec<(String, &Record)>> = BTreeMap::new();
    for row in &snapshot.transactions {
        let id = anchor(row);
        if let Some(scope) = row.onchain_scope().filter(|_| !id.is_empty()) {
            by_scope.entry(scope).or_default().push((id, row));
        }
    }
    let mut linked = Ids::new();
    let mut moves = Vec::new();
    for row in &snapshot.transactions {
        let id = anchor(row);
        let (Some(btcpay), Some(scope)) = (context.observations.get(&id), row.onchain_scope())
        else {
            continue;
        };
        if !provenance.contains_key(&id)
            || context.excluded.contains(&id)
            || truth(&btcpay["authoritative_chain_observation"])
            || !wallet_source(row)
            || amount_time::decided(row)
            || invalid_transfer_identity(row)
        {
            continue;
        }
        let json = row.json();
        if !synced(&json, &id, &scope.2, &provenance)? {
            continue;
        }
        let others: Vec<(String, &Record)> = by_scope[&scope]
            .iter()
            .filter(|(other, _)| *other != id)
            .cloned()
            .collect();
        let outbound = btcpay["direction"] == "outbound";
        if others.is_empty()
            || others.iter().any(|(other, other_row)| {
                context.excluded.contains(other)
                    || other_row.at("wallet_id") == row.at("wallet_id")
                    || invalid_transfer_identity(*other_row)
                    || !context
                        .observations
                        .get(other)
                        .is_some_and(|o| truth(&o["authoritative_chain_observation"]))
                    || dismissed.contains(&if outbound {
                        (id.clone(), other.clone())
                    } else {
                        (other.clone(), id.clone())
                    })
            })
        {
            continue;
        }
        let (legs, fee) = if outbound {
            match send_legs(btcpay, &others, context, &scope, index)? {
                Some(found) => found,
                None => continue,
            }
        } else {
            match receipt_leg(btcpay, &others, context, &scope, index)? {
                Some(leg) => (vec![leg], 0),
                None => continue,
            }
        };
        let split = legs.len() > 1;
        for (n, leg) in legs.into_iter().enumerate() {
            let other = &context.observations[&leg.id];
            let leg_json = leg.row.json().into_owned();
            let (direction, out, incoming, source, target) = if outbound {
                (
                    Direction::Withdrawal,
                    json.clone().into_owned(),
                    leg_json,
                    btcpay,
                    other,
                )
            } else {
                (
                    Direction::Deposit,
                    leg_json,
                    json.clone().into_owned(),
                    other,
                    btcpay,
                )
            };
            let pair_id = pair_id(&scope.2, &leg.outputs);
            let paid: i128 = leg.outputs.iter().map(|o| o.amount_msat).sum();
            let mut pair = json!({
                "out": out,
                "in": incoming,
                "source": SOURCE,
                "pair_id": pair_id,
            });
            // The miner fee inside a send's gross books once, as the
            // transfer fee of its first leg.
            if n == 0 && fee > 0 {
                pair["out_amount_msat"] =
                    json!(i64::try_from(paid + fee).map_err(|_| "amount out of range".to_owned())?);
            }
            if split {
                pair["group_id"] = json!(format!("btcpay-txid:{}", scope.2));
            }
            proofs.insert(
                (anchor(&pair["out"]), anchor(&pair["in"])),
                ExchangeTxidProof::btcpay(
                    direction,
                    source,
                    target,
                    scope.2.clone(),
                    leg.outputs,
                    fee,
                ),
            );
            moves.push(pair);
        }
        linked.insert(id);
    }
    pairs.retain(|pair| {
        source_name(pair) != "row_matched"
            || (!linked.contains(&anchor(&pair["out"])) && !linked.contains(&anchor(&pair["in"])))
    });
    pairs.extend(moves);
    Ok((pairs, proofs))
}
