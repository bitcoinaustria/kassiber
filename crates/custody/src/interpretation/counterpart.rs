//! Exchange movements whose counterpart is a record, not a wallet
//! observation (docs/reference/custody-resolution.md#recorded-counterparts):
//! - an own wallet's row imported from a file (Ledger Live, Wasabi, BTCPay
//!   export, Bull wallet, a generic import) that names a valid txid, and
//! - another platform wallet's movement row (two of the owner's exchange
//!   accounts).
//!
//! - a BTCPay Bark wallet's on-chain send or receive the Bark sync wrote
//!   (since 2026-12-05), against a platform row or a file-imported row.
//!
//! None has observer authority, so neither exchange rule can pair it.
//! The owner decided (2026-12-01) that such a row is the counterpart of a
//! platform row when both name the same txid and the exact principal, or,
//! for a platform row naming no txid, when it is the only row of exact
//! principal within the amount-and-time window and the platform row its only
//! candidate. A file row without a txid never counts, and a Bark row links
//! only by the txid it names, never by amount and time. The rule runs after
//! the observer-backed rules and only over rows they left free, so it never
//! outranks or displaces an observed counterpart; several candidates hold.
use super::{
    amount_time::{self, DayOnly},
    anchor, bark,
    claims::principal,
    destination,
    exchange::ExchangeTxidProof,
    holds::{invalid_transfer_identity, Ids},
    pairs::{self, source_name},
    platforms, Context,
};
use crate::{
    codec::{text, truth},
    fields::Row,
    graph,
    python_text::PythonText,
    snapshot::{Record, Snapshot},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SOURCE: &str = "exchange_recorded_counterpart";

/// Which kind of record a side of a recorded move is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// A custodial platform's movement row.
    Platform,
    /// A row of one of the owner's wallets imported from a file, naming a
    /// valid txid.
    File,
    /// A BTCPay Bark wallet's on-chain principal row (`bark::shaped`); it
    /// counts only with the Bark sync's provenance (`Admit`).
    Bark,
}

/// Tax-tool migration wallet kinds: one export mixes every account the user
/// had, so a row there is no record of an own wallet's movement.
const MIGRATION: [&str; 2] = ["blockpit", "cointracking"];

/// What kind of recorded side the row is, or `None` when it can be none:
/// a BTC movement on Bitcoin of positive principal without observer
/// authority, the owner deciding nothing about it, and either a platform
/// row its typed data does not mark off chain (a deposit without a fee of
/// its own) or a file-imported row of another wallet that names a valid
/// txid and never had observer provenance, or a Bark on-chain principal
/// row in its own shape (whose sync provenance `Admit` checks); any other
/// row with a Bark payload (a file claiming to be one) is none. A migration
/// wallet's row is never a file record.
fn side<R: Row + ?Sized>(row: &R, observation: &Value) -> Option<Side> {
    if truth(&observation["authoritative_chain_observation"])
        || !amount_time::bitcoin(observation)
        || principal(observation) <= 0
        || !platforms::movement(row.at("kind"))
        || amount_time::decided(row)
        || invalid_transfer_identity(row)
    {
        return None;
    }
    if graph::is_bark_onchain_row_ref(row) {
        return (bark::shaped(row) && amount_time::chain_event(observation)).then_some(Side::Bark);
    }
    if amount_time::platform_kind(row) {
        let credited_fee =
            observation["direction"] == "inbound" && observation["fee_msat"].as_i64() != Some(0);
        let named = destination::named(
            row,
            observation["event_key"]["network"]
                .as_str()
                .unwrap_or_default(),
            observation["direction"] == "outbound",
        );
        return (!credited_fee
            && !amount_time::off_chain(row)
            && named != destination::Named::Contradiction)
            .then_some(Side::Platform);
    }
    let kind = text(row.at("wallet_kind")).py_strip().py_lower();
    (observation["observation_authority_reason"] == "provenance_missing"
        && amount_time::chain_event(observation)
        && !MIGRATION.contains(&kind.as_str()))
    .then_some(Side::File)
}

/// Whether the addresses the two sides name agree. A recorded side has no
/// outputs to hold an address to, so the rows' own words decide: two
/// addresses that differ never agree, and two platform rows of one batch
/// transaction (`batch`) link only when both name the same address, since
/// an exchange batch pays many customers the same txid.
fn addresses_agree<R: Row + ?Sized>(
    out: &R,
    incoming: &R,
    network: &str,
    batch: bool,
    platforms: bool,
) -> bool {
    use destination::Named;
    match (
        destination::named(out, network, true),
        destination::named(incoming, network, false),
    ) {
        (Named::Contradiction, _) | (_, Named::Contradiction) => false,
        (Named::Script(paid), Named::Script(credited)) => paid == credited,
        _ => !(batch && platforms),
    }
}

/// A platform row naming no txid at all: the side the amount-and-time
/// window is taken from.
fn txidless<R: Row + ?Sized>(row: &R) -> bool {
    !amount_time::names_txid(row) && row.onchain_scope().is_none()
}

fn day<R: Row + ?Sized>(out: &R, incoming: &R) -> DayOnly {
    if txidless(out) && amount_time::day_only(out) {
        DayOnly::Source
    } else if txidless(incoming) && amount_time::day_only(incoming) {
        DayOnly::Target
    } else {
        DayOnly::Neither
    }
}

/// Whether a recorded move may join these two sides: a platform row and
/// any other recorded row, or a Bark row and a file row. Two file rows, and
/// two Bark rows (two of the owner's Bark stores), never.
fn sides_pair(from: Side, to: Side) -> bool {
    match (from, to) {
        (Side::Bark, Side::Bark) => false,
        (Side::Platform, _) | (_, Side::Platform) => true,
        (Side::Bark, Side::File) | (Side::File, Side::Bark) => true,
        (Side::File, Side::File) => false,
    }
}

/// The pair compiler's recheck of a recorded move: both sides recorded
/// (`sides_pair`), in different wallets on one network, the exact
/// principal; and either one Bitcoin transaction both name, or a platform
/// row naming no txid within the window of the other (never for a Bark row).
pub(super) fn shape(pair: &Value, source: &Value, target: &Value) -> bool {
    let (out, incoming) = (&pair["out"], &pair["in"]);
    let (Some(from), Some(to)) = (side(out, source), side(incoming, target)) else {
        return false;
    };
    let same_event = source["event_key"] == target["event_key"] && amount_time::chain_event(source);
    let window = from != Side::Bark
        && to != Side::Bark
        && ((from == Side::Platform && txidless(out))
            || (to == Side::Platform && txidless(incoming)))
        && amount_time::paired(source, target, day(out, incoming));
    let network = source["event_key"]["network"].as_str().unwrap_or_default();
    let both = from == Side::Platform && to == Side::Platform;
    sides_pair(from, to)
        && addresses_agree(out, incoming, network, same_event, both)
        && source["direction"] == "outbound"
        && target["direction"] == "inbound"
        && source["wallet_id"] != target["wallet_id"]
        && source["event_key"]["network"] == target["event_key"]["network"]
        && principal(source) == principal(target)
        && (same_event || window)
}

pub(super) fn pair_id(out_id: &str, in_id: &str) -> String {
    format!("exchange-recorded:{out_id}:{in_id}")
}

/// Recorded moves, and the holds of platform rows with several recorded
/// candidates.
pub(super) type Linked = amount_time::Linked;

/// Link recorded counterparts: promote the same-txid row matches of two
/// recorded rows, hold same-txid groups whose candidates conserve the
/// platform row's principal more than once, then pair platform rows naming
/// no txid by amount and time among the rows still free. `reserved` names
/// the rows other rules own outright (loan legs, channel and Samourai rows,
/// amount-and-time holds); `taken` names those and every row an earlier
/// rule pairs.
pub(super) fn link(
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
    auto: &mut [Value],
    reserved: &Ids,
    taken: &Ids,
) -> Result<Linked, String> {
    let mut linked = Linked::default();
    let mut taken = taken.clone();
    // Bark rows the Bark sync wrote, unchanged since; any other Bark-shaped
    // row (a file claiming to be one) is no side at all.
    let provenance = bark::provenance(snapshot);
    let mut synced = BTreeSet::new();
    for row in &snapshot.transactions {
        let id = anchor(row);
        if graph::is_bark_onchain_row_ref(row) && bark::synced(&row.json(), &id, &provenance)? {
            synced.insert(id);
        }
    }
    let admitted = |id: &str, side: Side| side != Side::Bark || synced.contains(id);
    let free = |id: &str, taken: &Ids| {
        !id.is_empty() && !taken.contains(id) && !context.excluded.contains(id)
    };
    // Same txid, one row on each side.
    for pair in auto.iter_mut() {
        let (out_id, in_id) = (anchor(&pair["out"]), anchor(&pair["in"]));
        let (Some(source), Some(target)) = (
            context.observations.get(&out_id),
            context.observations.get(&in_id),
        ) else {
            continue;
        };
        if source_name(pair) != "row_matched"
            || reserved.contains(&out_id)
            || reserved.contains(&in_id)
            || context.excluded.contains(&out_id)
            || context.excluded.contains(&in_id)
            || dismissed.contains(&(out_id.clone(), in_id.clone()))
            || source["event_key"] != target["event_key"]
            || !shape(pair, source, target)
            || [
                (&pair["out"], &out_id, source),
                (&pair["in"], &in_id, target),
            ]
            .into_iter()
            .any(|(row, id, observation)| {
                side(row, observation).is_none_or(|side| !admitted(id, side))
            })
        {
            continue;
        }
        let txid = text(&source["event_key"]["native_event_id"]);
        linked.proofs.insert(
            (out_id.clone(), in_id.clone()),
            ExchangeTxidProof::recorded(source, target, txid),
        );
        pair["source"] = json!(SOURCE);
        pair["pair_id"] = json!(pair_id(&out_id, &in_id));
    }
    let rows = &snapshot.transactions;
    let recorded = |row: &Record| {
        let id = anchor(row);
        let observation = context.observations.get(&id)?;
        let side = side(row, observation).filter(|side| admitted(&id, *side))?;
        Some((id.clone(), side))
    };
    // Same txid, more than one row on a side: a platform row whose receipts
    // together conserve its principal (a split), or with two receipts of
    // all of it, is held, never guessed. A group
    // whose rows add up to no candidate, or whose pairings the owner
    // dismissed, stays as before.
    let mut groups: Vec<(_, Vec<&Record>)> = Vec::new();
    let mut grouped = crate::fxhash::HashMap::default();
    for row in rows {
        if let Some(scope) = row.onchain_scope() {
            crate::codec::push_grouped(&mut groups, &mut grouped, scope, row);
        }
    }
    let mut singles = BTreeSet::new();
    let mut ambiguous: BTreeMap<String, (&Record, BTreeSet<String>)> = BTreeMap::new();
    let mut dependent: BTreeMap<String, (&Record, BTreeSet<String>)> = BTreeMap::new();
    for (_, group) in &groups {
        if group.len() == 1 {
            singles.insert(anchor(group[0]));
            continue;
        }
        if group.len() < 3 {
            continue;
        }
        let members: Option<Vec<_>> = group.iter().map(|row| recorded(row)).collect();
        let Some(members) = members else {
            continue;
        };
        if members.iter().any(|(id, _)| !free(id, &taken)) {
            continue;
        }
        let obs = |id: &str| &context.observations[id];
        for (p, (platform, side)) in members.iter().enumerate() {
            if *side != Side::Platform {
                continue;
            }
            let withdrawal = obs(platform)["direction"] == "outbound";
            let others: Vec<usize> = (0..members.len())
                .filter(|o| {
                    let other = &members[*o].0;
                    let pair = if withdrawal {
                        (platform.clone(), other.clone())
                    } else {
                        (other.clone(), platform.clone())
                    };
                    obs(other)["direction"] != obs(platform)["direction"]
                        && obs(other)["wallet_id"] != obs(platform)["wallet_id"]
                        && !dismissed.contains(&pair)
                })
                .collect();
            let whole = principal(&**obs(platform));
            let exact = others
                .iter()
                .filter(|o| principal(&**obs(&members[**o].0)) == whole)
                .count();
            let split = others.len() > 1
                && others
                    .iter()
                    .map(|o| principal(&**obs(&members[*o].0)))
                    .sum::<i128>()
                    == whole;
            // One payout split across the receipts is a candidate this rule
            // never books (a file split proves no outputs); two exact
            // receipts are two candidates. Either way the owner picks.
            if !split && exact < 2 {
                continue;
            }
            ambiguous
                .entry(platform.clone())
                .or_insert_with(|| (group[p], BTreeSet::new()))
                .1
                .extend(others.iter().map(|o| members[*o].0.clone()));
            for o in others {
                dependent
                    .entry(members[o].0.clone())
                    .or_insert_with(|| (group[o], BTreeSet::new()))
                    .1
                    .insert(platform.clone());
            }
        }
    }
    for (id, (row, candidates)) in &ambiguous {
        let candidates: Vec<&str> = candidates.iter().map(String::as_str).collect();
        linked
            .quarantines
            .push(hold(context, row, id, Side::Platform, &candidates, &[])?);
        linked.held.insert(id.clone());
    }
    for (id, (row, platforms)) in &dependent {
        if ambiguous.contains_key(id) {
            continue;
        }
        let platforms: Vec<&str> = platforms.iter().map(String::as_str).collect();
        linked
            .quarantines
            .push(hold(context, row, id, Side::File, &[], &platforms)?);
        linked.held.insert(id.clone());
    }
    taken.extend(linked.held.iter().cloned());
    taken.extend(auto.iter().flat_map(super::holds::anchors));
    window(context, snapshot, dismissed, &taken, &singles, &mut linked)?;
    Ok(linked)
}

/// The hold of a recorded row with several candidates: a platform row
/// waits as ambiguous naming them, any other row as dependent on the
/// platform rows it could settle.
fn hold(
    context: &Context,
    row: &Record,
    id: &str,
    side: Side,
    candidates: &[&str],
    platform: &[&str],
) -> Result<Value, String> {
    let withdrawal = context.observations[id]["direction"] == "outbound";
    if side == Side::Platform {
        pairs::quarantine(
            &row.json(),
            id,
            amount_time::AMBIGUOUS,
            &json!({
                "direction": if withdrawal { "withdrawal" } else { "deposit" },
                "candidate_transaction_ids": candidates,
                "counterpart_evidence": "recorded",
                "window_before_seconds": amount_time::BEFORE_SECONDS,
                "window_after_seconds": amount_time::AFTER_SECONDS,
                "required_for": "complete_transfer_component",
            }),
        )
    } else {
        pairs::quarantine(
            &row.json(),
            id,
            amount_time::DEPENDENT,
            &json!({
                "blocked_by_transaction_ids": platform,
                "blocked_by_reason": amount_time::AMBIGUOUS,
                "required_for": "complete_transfer_component",
            }),
        )
    }
}

struct Node<'a> {
    id: String,
    row: &'a Record,
    side: Side,
    /// A platform row naming no txid, whose candidates are searched.
    open: bool,
}

/// Platform rows naming no txid, paired by exact amount and time with a
/// free recorded row: another platform wallet's movement row, or a file
/// row whose txid no other row of the book names (`singles`).
fn window(
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
    taken: &Ids,
    singles: &BTreeSet<String>,
    linked: &mut Linked,
) -> Result<(), String> {
    let mut nodes: Vec<Node> = Vec::new();
    for row in &snapshot.transactions {
        let id = anchor(row);
        if id.is_empty() || taken.contains(&id) || context.excluded.contains(&id) {
            continue;
        }
        let Some(observation) = context.observations.get(&id) else {
            continue;
        };
        // A Bark row links only by the txid it names.
        let Some(side) = side(row, observation).filter(|side| *side != Side::Bark) else {
            continue;
        };
        let open =
            side == Side::Platform && txidless(row) && amount_time::platform_side(row, observation);
        if open || singles.contains(&id) {
            nodes.push(Node {
                id,
                row,
                side,
                open,
            });
        }
    }
    if !nodes.iter().any(|node| node.open) {
        return Ok(());
    }
    // Nodes by (direction is inbound, principal), each bucket in time order.
    let mut by_amount: BTreeMap<(bool, i128), Vec<(i64, usize)>> = BTreeMap::new();
    for (n, node) in nodes.iter().enumerate() {
        let observation = &context.observations[&node.id];
        if let Some(at) = amount_time::when(observation) {
            by_amount
                .entry((
                    observation["direction"] == "inbound",
                    principal(&**observation),
                ))
                .or_default()
                .push((at, n));
        }
    }
    for bucket in by_amount.values_mut() {
        bucket.sort_unstable();
    }
    let span = amount_time::us(amount_time::BEFORE_SECONDS + amount_time::AFTER_SECONDS)
        + amount_time::DAY;
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (p, node) in nodes.iter().enumerate().filter(|(_, node)| node.open) {
        let observation = &context.observations[&node.id];
        let withdrawal = observation["direction"] == "outbound";
        let Some(at) = amount_time::when(observation) else {
            continue;
        };
        let Some(bucket) = by_amount.get(&(withdrawal, principal(&**observation))) else {
            continue;
        };
        let start = bucket.partition_point(|(t, _)| *t < at - span);
        let end = bucket.partition_point(|(t, _)| *t <= at + span);
        for &(_, c) in &bucket[start..end] {
            let other = &nodes[c];
            // Two platform rows naming no txid find each other; count once.
            if other.open && c < p {
                continue;
            }
            let (out, incoming) = if withdrawal {
                (node, other)
            } else {
                (other, node)
            };
            let (source, target) = (
                &context.observations[&out.id],
                &context.observations[&incoming.id],
            );
            if dismissed.contains(&(out.id.clone(), incoming.id.clone()))
                || !amount_time::paired(source, target, day(out.row, incoming.row))
                || !addresses_agree(
                    out.row,
                    incoming.row,
                    source["event_key"]["network"].as_str().unwrap_or_default(),
                    false,
                    other.side == Side::Platform,
                )
            {
                continue;
            }
            edges.push((p, c));
        }
    }
    let mut degree = vec![0usize; nodes.len()];
    for (a, b) in &edges {
        degree[*a] += 1;
        degree[*b] += 1;
    }
    let mut candidates: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    for (a, b) in edges {
        if degree[a] != 1 || degree[b] != 1 {
            candidates.entry(a).or_default().insert(&nodes[b].id);
            candidates.entry(b).or_default().insert(&nodes[a].id);
            continue;
        }
        let withdrawal = context.observations[&nodes[a].id]["direction"] == "outbound";
        let (out, incoming) = if withdrawal {
            (&nodes[a], &nodes[b])
        } else {
            (&nodes[b], &nodes[a])
        };
        let (source, target) = (
            &context.observations[&out.id],
            &context.observations[&incoming.id],
        );
        let txid = [out.row, incoming.row]
            .iter()
            .find_map(|row| row.onchain_scope())
            .map(|scope| scope.2)
            .unwrap_or_default();
        linked.proofs.insert(
            (out.id.clone(), incoming.id.clone()),
            ExchangeTxidProof::recorded(source, target, txid),
        );
        linked.pairs.push(json!({
            "out": out.row.json(),
            "in": incoming.row.json(),
            "source": SOURCE,
            "pair_id": pair_id(&out.id, &incoming.id),
        }));
    }
    let platform_ids: BTreeSet<&str> = nodes
        .iter()
        .filter(|node| node.side == Side::Platform)
        .map(|node| node.id.as_str())
        .collect();
    for (n, ids) in &candidates {
        let node = &nodes[*n];
        let ids: Vec<&str> = ids.iter().copied().collect();
        let platform: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|id| platform_ids.contains(id))
            .collect();
        let side = if node.open { Side::Platform } else { node.side };
        linked
            .quarantines
            .push(hold(context, node.row, &node.id, side, &ids, &platform)?);
        linked.held.insert(node.id.clone());
    }
    Ok(())
}
