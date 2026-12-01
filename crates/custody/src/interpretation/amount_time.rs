//! Exchange movements without a usable txid, linked by exact amount and time
//! (docs/reference/custody-resolution.md#exchange-movements-without-a-txid):
//! - a platform withdrawal row and an owned wallet's observed receipt of
//!   exactly its principal, with no input owned by the book;
//! - an owned wallet's observed send whose whole principal left the book and
//!   a platform deposit row crediting exactly that, without a fee.
//!
//! The chain side falls within `BEFORE` to `AFTER` of the earlier side. A
//! pair books only when both of its sides have exactly one candidate; a
//! platform row with several candidates is held with every candidate, and
//! one with none stays as before (a presumed external disposal or an
//! acquisition). Rows naming a txid, rows marked off chain, rows the owner
//! classified and replaced transactions never match.
use super::{
    anchor,
    claims::principal,
    exchange::{self, Direction, ExchangeTxidProof, Proofs},
    holds::{invalid_transfer_identity, Ids},
    pairs, Context,
};
use crate::{
    codec::{text, truth},
    components::time,
    fields::{Fields, Row},
    graph::{self, ownership::Index},
    python_text::PythonText,
    snapshot::{Record, Snapshot},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SOURCE: &str = "exchange_amount_time_unique";
pub(super) const AMBIGUOUS: &str = "exchange_transfer_ambiguous";
/// A Coinbase deposit or withdrawal an earlier build stored wrongly
/// (`coinbase_repair`): held until a re-sync corrects it or the owner
/// excludes it.
pub(super) const REPAIR: &str = "coinbase_movement_repair_required";
/// Coinbase's deposit and withdrawal types (the importer's movements).
const COINBASE_MOVEMENTS: [&str; 7] = [
    "send",
    "receive",
    "exchange_deposit",
    "exchange_withdrawal",
    "pro_deposit",
    "pro_withdrawal",
    "prime_withdrawal",
];
/// The hold of each candidate of an ambiguous platform row, naming it.
const DEPENDENT: &str = "transfer_pair_dependency_blocked";
/// How long the chain side may come before the platform row (clock and time
/// zone differences of imported files).
pub(super) const BEFORE_SECONDS: i64 = 2 * 3600;
/// How long after the send the receipt (or the platform's credit) may come.
pub(super) const AFTER_SECONDS: i64 = 72 * 3600;
/// Custodial platforms and brokers whose exports may name no txid.
const PLATFORM_KINDS: [&str; 14] = [
    "21bitcoin",
    "binance",
    "bitcoinde",
    "bitfinex",
    "bitpanda",
    "bitstamp",
    "bitvavo",
    "bullbitcoin",
    "coinbase",
    "coinfinity",
    "kraken",
    "pocketbitcoin",
    "river",
    "strike",
];

/// Row kinds of a movement in or out of the platform; a trade (`buy`,
/// `sell`), fee, reward or any other kind never links.
const MOVEMENT_KINDS: [&str; 11] = [
    "",
    "deposit",
    "receive",
    "received",
    "send",
    "sent",
    "transfer",
    "transfer_in",
    "transfer_out",
    "withdraw",
    "withdrawal",
];

fn platform_kind<R: Fields + ?Sized>(row: &R) -> bool {
    PLATFORM_KINDS.contains(&text(row.at("wallet_kind")).py_strip().py_lower().as_str())
}

/// Whether the owner decided anything about the row itself: a kind of
/// their own (income, a gift), a taxability, Austrian regime or category,
/// or an applied commercial document. An automatic link never overrides it.
fn decided<R: Fields + ?Sized>(row: &R) -> bool {
    !row.at("taxability_override").is_null()
        || [
            "kind_override",
            "at_regime_override",
            "at_category_override",
            "commercial_applied_link_id",
        ]
        .iter()
        .any(|key| !text(row.at(key)).py_strip().is_empty())
}

/// Whether the platform row names a transaction id, well-formed or not: a
/// typed or txid-shaped external id, a `txid`/`txId` in its raw object, or
/// a Coinbase `network.hash`. Such a row is not one without a txid; when its id gives it no chain
/// scope (an internal transfer's "Off-chain transfer ...", a malformed id)
/// it stays as before rather than being matched by amount.
fn names_txid<R: Fields + ?Sized>(row: &R) -> bool {
    if text(row.at("external_id_kind")).py_strip().py_lower() == "txid"
        || graph::strict_txid(row.at("external_id")).is_some()
    {
        return true;
    }
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    ["txid", "txId"]
        .iter()
        .any(|key| !text(&raw.field(key)).py_strip().is_empty())
        || (text(row.at("wallet_kind")).py_strip().py_lower() == "coinbase"
            && !text(&raw.field("network")["hash"]).py_strip().is_empty())
}

/// Whether the platform row's own data says it did not move on chain: a
/// Lightning payment (a payment hash, Strike's `_strike_lightning`, a
/// Lightning invoice or rail in the raw row or description, a Bull Bitcoin
/// `normalized_network` other than `bitcoin`), or a move inside the
/// platform (Bitstamp sub-account and inter-account transfers, types 14 and
/// 35; a Binance `transferType` other than 0 or a rail other than `BTC`;
/// Coinbase moves other than a send or receive, or inside Coinbase:
/// `evidence::coinbase_internal`). Such a row never matches by amount. (A
/// Coinbase row whose `network` object names no `bitcoin` network has no
/// evidence scope and is held before it gets here.)
fn off_chain<R: Fields + ?Sized>(row: &R) -> bool {
    if !text(row.at("payment_hash")).py_strip().is_empty() {
        return true;
    }
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    let lower = |value: &Value| text(value).py_strip().py_lower();
    let kind = lower(row.at("wallet_kind"));
    let lightning = |value: &Value| {
        let value = lower(value);
        value.contains("lightning")
            || ["lnbc", "lntb", "lnbcrt", "lntbs"]
                .iter()
                .any(|prefix| value.starts_with(prefix))
    };
    if truth(&raw.field("_strike_lightning"))
        || lightning(row.at("description"))
        || raw
            .as_object()
            .is_some_and(|fields| fields.values().any(|v| v.is_string() && lightning(v)))
    {
        return true;
    }
    let rail = lower(&raw.field("normalized_network"));
    if !rail.is_empty() && rail != "bitcoin" {
        return true;
    }
    match kind.as_str() {
        "bitstamp" => matches!(lower(&raw.field("type")).as_str(), "14" | "35"),
        "binance" => {
            crate::evidence::binance_internal(&kind, &raw)
                || !matches!(lower(&raw.field("network")).as_str(), "" | "btc")
        }
        "coinbase" => {
            !matches!(lower(&raw.field("type")).as_str(), "send" | "receive")
                || crate::evidence::coinbase_internal(&kind, &raw)
        }
        _ => false,
    }
}

/// Why a stored Coinbase deposit or withdrawal is known to be wrong:
/// Coinbase had not completed it when an earlier build stored it (its
/// stored `status` is not `completed`, or it has none), or it is a send
/// whose stored amount still includes the `network.transaction_fee` an
/// earlier build did not book apart (a nonzero stated fee, no stored fee).
/// Such a row never links and never books until the owner re-syncs or
/// excludes it.
fn coinbase_repair<R: Fields + ?Sized>(row: &R) -> Vec<&'static str> {
    let lower = |value: &Value| text(value).py_strip().py_lower();
    if lower(row.at("wallet_kind")) != "coinbase" {
        return Vec::new();
    }
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    if !COINBASE_MOVEMENTS.contains(&lower(&raw.field("type")).as_str()) {
        return Vec::new();
    }
    let mut problems = Vec::new();
    if lower(&raw.field("status")) != "completed" {
        problems.push("status_not_completed");
    }
    let fee = &raw.field("network")["transaction_fee"]["amount"];
    if lower(row.at("direction")) == "outbound"
        && text(fee).chars().any(|c| ('1'..='9').contains(&c))
        && !truth(row.at("fee"))
    {
        problems.push("network_fee_included");
    }
    problems
}

fn bitcoin(observation: &Value) -> bool {
    observation["asset"] == "BTC" && observation["event_key"]["chain"] == "bitcoin"
}

fn chain_event(observation: &Value) -> bool {
    observation["event_key"]["native_namespace"] == "chain"
}

fn when(observation: &Value) -> Option<i64> {
    time::instant(&observation["occurred_at"]).ok().flatten()
}

/// The platform row's own fields: graphless, unscoped, BTC on Bitcoin, a
/// positive principal, and for a deposit no fee of its own.
fn platform_side<R: Row + ?Sized>(row: &R, observation: &Value) -> bool {
    platform_kind(row)
        && MOVEMENT_KINDS.contains(&text(row.at("kind")).py_strip().py_lower().as_str())
        && row.onchain_scope().is_none()
        && !truth(&observation["authoritative_chain_observation"])
        && !chain_event(observation)
        && bitcoin(observation)
        && principal(observation) > 0
        && (observation["direction"] == "outbound" || observation["fee_msat"].as_i64() == Some(0))
}

/// The observed wallet row's own fields.
fn chain_side(observation: &Value) -> bool {
    truth(&observation["authoritative_chain_observation"])
        && chain_event(observation)
        && bitcoin(observation)
        && principal(observation) > 0
}

/// Two sides of one candidate move: different wallets on one network, the
/// same principal, and the later side within the window of the earlier.
fn matched(source: &Value, target: &Value) -> bool {
    let window = when(source)
        .zip(when(target))
        .is_some_and(|(sent, credited)| {
            let us = |seconds: i64| seconds * 1_000_000;
            credited >= sent - us(BEFORE_SECONDS) && credited <= sent + us(AFTER_SECONDS)
        });
    source["direction"] == "outbound"
        && target["direction"] == "inbound"
        && source["wallet_id"] != target["wallet_id"]
        && source["event_key"]["network"] == target["event_key"]["network"]
        && principal(source) == principal(target)
        && window
}

/// The pair compiler's recheck of a bound amount-and-time proof's sides.
pub(super) fn shape(pair: &Value, source: &Value, target: &Value, direction: Direction) -> bool {
    let sides = match direction {
        Direction::Withdrawal => platform_side(&pair["out"], source) && chain_side(target),
        Direction::Deposit => chain_side(source) && platform_side(&pair["in"], target),
    };
    sides && matched(source, target)
}

pub(super) fn pair_id(platform: &str, txid: &str, outputs: &[exchange::Output]) -> String {
    format!(
        "exchange-amount-time:{platform}:{}",
        exchange::pair_id(txid, outputs)
            .strip_prefix("exchange-txid:")
            .unwrap_or_default()
    )
}

/// Whether any row is a platform row.
pub(super) fn applies(snapshot: &Snapshot) -> bool {
    snapshot.transactions.iter().any(platform_kind)
}

/// Automatic moves and the holds of platform rows with several candidates.
#[derive(Default)]
pub(super) struct Linked {
    pub pairs: Vec<Value>,
    pub proofs: Proofs,
    pub quarantines: Vec<Value>,
    pub held: Ids,
}

struct Side<'a> {
    id: String,
    row: &'a Record,
}

/// One candidate: the platform row, the observed row and its bound outputs.
struct Edge {
    platform: usize,
    observed: usize,
    outputs: Vec<exchange::Output>,
}

/// Link platform rows without a usable txid to owned observed rows. `taken`
/// names every row another rule already pairs, holds, or a review covers.
pub(super) fn link(
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
    taken: &Ids,
) -> Result<Linked, String> {
    let rows = &snapshot.transactions;
    let free = |row: &Record| {
        let id = anchor(row);
        (!id.is_empty() && !taken.contains(&id) && !context.excluded.contains(&id)).then_some(id)
    };
    let mut linked = Linked::default();
    for row in rows {
        let problems = coinbase_repair(row);
        let Some(id) = free(row).filter(|_| !problems.is_empty()) else {
            continue;
        };
        linked.quarantines.push(pairs::quarantine(
            &row.json(),
            &id,
            REPAIR,
            &json!({
                "problems": problems,
                "required_for": "coinbase_resync_or_exclude",
            }),
        )?);
        linked.held.insert(id);
    }
    let platform: Vec<Side> = rows
        .iter()
        .filter(|row| platform_kind(*row))
        .filter_map(|row| {
            Some(Side {
                id: free(row)?,
                row,
            })
        })
        .filter(|side| {
            !linked.held.contains(&side.id)
                && !invalid_transfer_identity(side.row)
                && !decided(side.row)
                && !names_txid(side.row)
                && !off_chain(side.row)
                && context
                    .observations
                    .get(&side.id)
                    .is_some_and(|o| platform_side(side.row, o))
        })
        .collect();
    if platform.is_empty() {
        return Ok(linked);
    }
    let amounts: BTreeSet<(bool, i128)> = platform
        .iter()
        .map(|side| {
            let o = &context.observations[&side.id];
            (o["direction"] == "outbound", principal(&**o))
        })
        .collect();
    // Observed rows by (direction is inbound, principal), each bucket in time
    // order: the counterpart of a withdrawal is inbound, of a deposit
    // outbound. A row without a time matches nothing.
    let mut observed: Vec<Side> = Vec::new();
    let mut by_amount: BTreeMap<(bool, i128), Vec<(i64, usize)>> = BTreeMap::new();
    for row in rows {
        let Some(id) = free(row) else { continue };
        let Some(o) = context.observations.get(&id) else {
            continue;
        };
        let key = (o["direction"] == "inbound", principal(&**o));
        if chain_side(o)
            && amounts.contains(&key)
            && !decided(row)
            && !invalid_transfer_identity(row)
        {
            if let Some(at) = when(o) {
                by_amount.entry(key).or_default().push((at, observed.len()));
                observed.push(Side { id, row });
            }
        }
    }
    for bucket in by_amount.values_mut() {
        bucket.sort_unstable();
    }
    let us = |seconds: i64| seconds * 1_000_000;
    let index = Index(snapshot.owned_index.as_ref());
    let mut outputs: BTreeMap<usize, Option<Vec<exchange::Output>>> = BTreeMap::new();
    let mut edges = Vec::new();
    for (p, side) in platform.iter().enumerate() {
        let platform_obs = &context.observations[&side.id];
        let withdrawal = platform_obs["direction"] == "outbound";
        let key = (withdrawal, principal(&**platform_obs));
        let (Some(bucket), Some(at)) = (by_amount.get(&key), when(platform_obs)) else {
            continue;
        };
        // Only rows near the platform row's time can match; `matched`
        // decides the exact window for either direction.
        let span = us(BEFORE_SECONDS + AFTER_SECONDS);
        let start = bucket.partition_point(|(t, _)| *t < at - span);
        let end = bucket.partition_point(|(t, _)| *t <= at + span);
        let mut window: Vec<usize> = bucket[start..end].iter().map(|(_, c)| *c).collect();
        window.sort_unstable();
        for c in window {
            let other = &observed[c];
            let other_obs = &context.observations[&other.id];
            let (out_id, in_id, source, target) = if withdrawal {
                (&side.id, &other.id, platform_obs, other_obs)
            } else {
                (&other.id, &side.id, other_obs, platform_obs)
            };
            if dismissed.contains(&(out_id.clone(), in_id.clone())) || !matched(source, target) {
                continue;
            }
            let found = match outputs.entry(c) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let json = other.row.json();
                    entry.insert(match other.row.onchain_scope() {
                        None => None,
                        Some(scope) if withdrawal => {
                            exchange::receipt_outputs(&json, other_obs, &scope, index)?
                        }
                        Some(scope) => exchange::deposit_outputs(&json, other_obs, &scope, index)?,
                    })
                }
            };
            if let Some(found) = found {
                edges.push(Edge {
                    platform: p,
                    observed: c,
                    outputs: found.clone(),
                });
            }
        }
    }
    let degrees = |edges: &[Edge]| {
        let mut platform_degree = vec![0usize; platform.len()];
        let mut observed_degree = vec![0usize; observed.len()];
        for edge in edges {
            platform_degree[edge.platform] += 1;
            observed_degree[edge.observed] += 1;
        }
        (platform_degree, observed_degree)
    };
    let (mut platform_degree, mut observed_degree) = degrees(&edges);
    // A transaction a confirmed conflicting spend replaced (a fee bump's
    // original) never settled, so it is no candidate; only its replacement
    // is. Looked up only when a platform row has several candidates.
    if platform_degree
        .iter()
        .chain(&observed_degree)
        .any(|degree| *degree > 1)
    {
        let replaced = super::holds::replaced_transaction_ids(rows)?;
        edges.retain(|edge| !replaced.contains(&observed[edge.observed].id));
        (platform_degree, observed_degree) = degrees(&edges);
    }
    let mut candidates: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    let mut roots: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    for edge in edges {
        let (side, other) = (&platform[edge.platform], &observed[edge.observed]);
        if platform_degree[edge.platform] != 1 || observed_degree[edge.observed] != 1 {
            candidates
                .entry(edge.platform)
                .or_default()
                .insert(other.id.as_str());
            roots
                .entry(edge.observed)
                .or_default()
                .insert(side.id.as_str());
            continue;
        }
        let platform_obs = &context.observations[&side.id];
        let other_obs = &context.observations[&other.id];
        let withdrawal = platform_obs["direction"] == "outbound";
        let (direction, out, incoming, source, target) = if withdrawal {
            (Direction::Withdrawal, side, other, platform_obs, other_obs)
        } else {
            (Direction::Deposit, other, side, other_obs, platform_obs)
        };
        let txid = other.row.onchain_scope().expect("scoped observed row").2;
        let id = pair_id(&side.id, &txid, &edge.outputs);
        linked.proofs.insert(
            (out.id.clone(), incoming.id.clone()),
            ExchangeTxidProof::amount_time(direction, source, target, txid, edge.outputs),
        );
        linked.pairs.push(json!({
            "out": out.row.json(),
            "in": incoming.row.json(),
            "source": SOURCE,
            "pair_id": id,
        }));
    }
    for (p, ids) in candidates {
        let side = &platform[p];
        let withdrawal = context.observations[&side.id]["direction"] == "outbound";
        let row = side.row.json();
        linked.quarantines.push(pairs::quarantine(
            &row,
            &side.id,
            AMBIGUOUS,
            &json!({
                "direction": if withdrawal { "withdrawal" } else { "deposit" },
                "candidate_transaction_ids": ids,
                "window_before_seconds": BEFORE_SECONDS,
                "window_after_seconds": AFTER_SECONDS,
                "required_for": "complete_transfer_component",
            }),
        )?);
        linked.held.insert(side.id.clone());
    }
    // Every candidate waits on the platform rows it could settle: it must
    // book neither as its own disposal or acquisition nor as a transfer
    // before the owner picks, even when it is dated before them.
    for (c, ids) in roots {
        let other = &observed[c];
        linked.quarantines.push(pairs::quarantine(
            &other.row.json(),
            &other.id,
            DEPENDENT,
            &json!({
                "blocked_by_transaction_ids": ids,
                "blocked_by_reason": AMBIGUOUS,
                "required_for": "complete_transfer_component",
            }),
        )?);
        linked.held.insert(other.id.clone());
    }
    Ok(linked)
}
