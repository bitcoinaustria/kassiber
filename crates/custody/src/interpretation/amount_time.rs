//! Exchange movements without a usable txid, linked by exact amount and time
//! (docs/reference/custody-resolution.md#exchange-movements-without-a-txid):
//! - a platform withdrawal row and an owned wallet's observed receipt of
//!   exactly its principal, with no input owned by the book;
//! - an owned wallet's observed send whose whole principal left the book and
//!   a platform deposit row crediting exactly that, without a fee.
//!
//! The chain side falls within `BEFORE` to `AFTER` of the earlier side. A
//! pair books only when both of its sides have exactly one candidate; a
//! platform row with several candidates is held, and one with none stays as
//! before (a presumed external disposal or an acquisition).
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
    graph::ownership::Index,
    python_text::PythonText,
    snapshot::{Record, Snapshot},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SOURCE: &str = "exchange_amount_time_unique";
pub(super) const AMBIGUOUS: &str = "exchange_transfer_ambiguous";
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
            !invalid_transfer_identity(side.row)
                && context
                    .observations
                    .get(&side.id)
                    .is_some_and(|o| platform_side(side.row, o))
        })
        .collect();
    if platform.is_empty() {
        return Ok(Linked::default());
    }
    let amounts: BTreeSet<(bool, i128)> = platform
        .iter()
        .map(|side| {
            let o = &context.observations[&side.id];
            (o["direction"] == "outbound", principal(&**o))
        })
        .collect();
    // Observed rows by (direction is inbound, principal): the counterpart of
    // a withdrawal is inbound, of a deposit outbound.
    let mut observed: Vec<Side> = Vec::new();
    let mut by_amount: BTreeMap<(bool, i128), Vec<usize>> = BTreeMap::new();
    for row in rows {
        let Some(id) = free(row) else { continue };
        let Some(o) = context.observations.get(&id) else {
            continue;
        };
        let key = (o["direction"] == "inbound", principal(&**o));
        if chain_side(o) && amounts.contains(&key) && !invalid_transfer_identity(row) {
            by_amount.entry(key).or_default().push(observed.len());
            observed.push(Side { id, row });
        }
    }
    let index = Index(snapshot.owned_index.as_ref());
    let mut outputs: BTreeMap<usize, Option<Vec<exchange::Output>>> = BTreeMap::new();
    let mut edges = Vec::new();
    for (p, side) in platform.iter().enumerate() {
        let platform_obs = &context.observations[&side.id];
        let withdrawal = platform_obs["direction"] == "outbound";
        let key = (withdrawal, principal(&**platform_obs));
        for &c in by_amount.get(&key).into_iter().flatten() {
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
    let mut platform_degree = vec![0usize; platform.len()];
    let mut observed_degree = vec![0usize; observed.len()];
    for edge in &edges {
        platform_degree[edge.platform] += 1;
        observed_degree[edge.observed] += 1;
    }
    let mut linked = Linked::default();
    let mut candidates: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    for edge in edges {
        let (side, other) = (&platform[edge.platform], &observed[edge.observed]);
        if platform_degree[edge.platform] != 1 || observed_degree[edge.observed] != 1 {
            candidates
                .entry(edge.platform)
                .or_default()
                .insert(other.id.as_str());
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
    Ok(linked)
}
