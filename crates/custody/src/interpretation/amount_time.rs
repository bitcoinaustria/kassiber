//! Exchange movements without a usable txid, linked by exact amount and time
//! (docs/reference/custody-resolution.md#exchange-movements-without-a-txid):
//! - a platform withdrawal row and an owned wallet's observed receipt of
//!   exactly its principal, with no input owned by the book;
//! - an owned wallet's observed send whose whole principal left the book and
//!   a platform deposit row crediting exactly that, without a fee.
//!
//! The chain side falls within `BEFORE` to `AFTER` of the earlier side (of
//! the platform row's whole UTC day when its time is known only to the
//! day). A pair books only when both of its sides have exactly one
//! candidate; a platform row with several candidates is held with every
//! candidate, and one with none stays as before (a presumed external
//! disposal or an acquisition). Rows naming a txid, rows whose typed data
//! marks them off chain, rows the owner classified, replaced transactions
//! and counterparts contradicting the address the platform row names never
//! match.
use super::{
    anchor,
    claims::principal,
    destination,
    exchange::{self, Direction, ExchangeTxidProof, Proofs},
    holds::{invalid_transfer_identity, Ids},
    pairs, platforms, Context,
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
pub(super) const DEPENDENT: &str = "transfer_pair_dependency_blocked";
/// How long the chain side may come before the platform row (clock and time
/// zone differences of imported files).
pub(super) const BEFORE_SECONDS: i64 = 2 * 3600;
/// How long after the send the receipt (or the platform's credit) may come.
pub(super) const AFTER_SECONDS: i64 = 72 * 3600;
pub(super) fn platform_kind<R: Fields + ?Sized>(row: &R) -> bool {
    platforms::is_platform_row(row)
}

/// Whether the owner decided anything about the row itself: a kind of
/// their own (income, a gift), a taxability, Austrian regime or category,
/// or an applied commercial document. An automatic link never overrides it.
pub(super) fn decided<R: Fields + ?Sized>(row: &R) -> bool {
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
pub(super) fn names_txid<R: Fields + ?Sized>(row: &R) -> bool {
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    // A Binance row naming no rail takes no chain identity from a
    // well-formed `txId` (`evidence::event_key_of`, `graph`), so that txid
    // names nothing custody can scope: the row is matched like a row without
    // a txid, never left unlinked and unheld. A malformed id still keeps it
    // out, as for every platform.
    let well_formed =
        |value: &Value| text(value).py_strip().is_empty() || graph::strict_txid(value).is_some();
    if text(row.at("wallet_kind")).py_strip().py_lower() == "binance"
        && text(&raw.field("network")).py_strip().is_empty()
        && graph::strict_txid(&raw.field("txId")).is_some()
        && well_formed(&raw.field("txid"))
        && (text(row.at("external_id_kind")).py_strip().py_lower() != "txid"
            || graph::strict_txid(row.at("external_id")).is_some())
    {
        return false;
    }
    if text(row.at("external_id_kind")).py_strip().py_lower() == "txid"
        || graph::strict_txid(row.at("external_id")).is_some()
    {
        return true;
    }
    ["txid", "txId"]
        .iter()
        .any(|key| !text(&raw.field(key)).py_strip().is_empty())
        || (text(row.at("wallet_kind")).py_strip().py_lower() == "coinbase"
            && !text(&raw.field("network")["hash"]).py_strip().is_empty())
}

/// Raw fields naming where a platform row's coins went (or came from):
/// shared importer marker, River's and Strike's columns, Coinbase's `to`.
const DESTINATION_FIELDS: [&str; 4] = ["_kassiber_address", "Destination", "Source", "address"];

/// Whether the platform row's typed data says it did not move on chain: a
/// Lightning payment (a payment hash, Strike's `_strike_lightning`, an
/// invoice or LNURL in a destination field, River's `Method`, the shared
/// `normalized_network` marker other than `bitcoin`), or a move inside the
/// platform (Bitstamp sub-account and inter-account transfers, types 14 and
/// 35; a Binance `transferType` other than 0 or a rail other than `BTC`
/// or `SEGWITBTC`; Coinbase moves other than a send or receive, or inside
/// Coinbase: `evidence::coinbase_internal`). A free-text note or description
/// never decides: "fund Lightning node" on an on-chain send is not a
/// Lightning payment. Such a row never matches by amount. (A Coinbase row
/// whose `network` object names no `bitcoin` network, or a Binance internal
/// transfer naming the `BTC` rail, has no evidence scope and is held before
/// it gets here.)
pub(super) fn off_chain<R: Fields + ?Sized>(row: &R) -> bool {
    if !text(row.at("payment_hash")).py_strip().is_empty() {
        return true;
    }
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    let lower = |value: &Value| text(value).py_strip().py_lower();
    // A bound wallet's rows are held to the bound platform's fields.
    let kind = platforms::effective_kind(row);
    let names_invoice = |value: &Value| value.as_str().is_some_and(destination::invoice);
    if truth(&raw.field("_strike_lightning"))
        || DESTINATION_FIELDS
            .iter()
            .any(|key| names_invoice(&raw.field(key)))
        || ["to", "from"]
            .iter()
            .any(|side| names_invoice(&raw.field(side)["address"]))
        || (kind == "river"
            && ["destination", "source"]
                .iter()
                .flat_map(|name| platforms::river_columns(&raw, name))
                .any(names_invoice))
    {
        return true;
    }
    let rail = lower(&raw.field("normalized_network"));
    if !rail.is_empty() && rail != "bitcoin" {
        return true;
    }
    match kind.as_str() {
        // Its importer reads `Method` in any case (`method`, `METHOD`).
        "river" => platforms::river_columns(&raw, "method")
            .into_iter()
            .any(|method| lower(method).contains("lightning")),
        // Only Coinos' `bitcoin` rows are on chain; a bound wallet's row
        // must say so too.
        "coinos" => lower(&raw.field("type")) != "bitcoin",
        "bitstamp" => {
            platforms::BITSTAMP_INTERNAL_TYPES.contains(&lower(&raw.field("type")).as_str())
        }
        "binance" => {
            crate::evidence::binance_internal(&kind, &raw)
                || !matches!(
                    lower(&raw.field("network")).as_str(),
                    "" | "btc" | "segwitbtc"
                )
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
pub(super) fn coinbase_repair<R: Fields + ?Sized>(row: &R) -> Vec<&'static str> {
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

pub(super) fn bitcoin(observation: &Value) -> bool {
    observation["asset"] == "BTC" && observation["event_key"]["chain"] == "bitcoin"
}

pub(super) fn chain_event(observation: &Value) -> bool {
    observation["event_key"]["native_namespace"] == "chain"
}

pub(super) fn when(observation: &Value) -> Option<i64> {
    time::instant(&observation["occurred_at"]).ok().flatten()
}

/// The platform row's own fields: graphless, unscoped, BTC on Bitcoin, a
/// positive principal, and for a deposit no fee of its own.
pub(super) fn platform_side<R: Row + ?Sized>(row: &R, observation: &Value) -> bool {
    platform_kind(row)
        && platforms::movement(row.at("kind"))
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

pub(super) const fn us(seconds: i64) -> i64 {
    seconds * 1_000_000
}

/// One UTC day in microseconds.
pub(super) const DAY: i64 = us(86_400);

/// Which side of a candidate pair is a platform row whose time is known
/// only to the UTC day (`"_kassiber_time_precision": "day"`): the window
/// then covers that whole day.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DayOnly {
    Neither,
    /// A withdrawal row, sent some time that day.
    Source,
    /// A deposit row, credited some time that day.
    Target,
}

/// Whether the platform row says its time is known only to the day.
pub(super) fn day_only<R: Fields + ?Sized>(row: &R) -> bool {
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    text(&raw.field("_kassiber_time_precision"))
        .py_strip()
        .py_lower()
        == "day"
}

/// Whether the credit falls from `BEFORE_SECONDS` before to `AFTER_SECONDS`
/// after the send, either taken anywhere in its UTC day when it is known
/// only to the day.
fn in_window(sent: i64, credited: i64, day: DayOnly) -> bool {
    let start = |at: i64| at.div_euclid(DAY) * DAY;
    match day {
        DayOnly::Neither => {
            credited >= sent - us(BEFORE_SECONDS) && credited <= sent + us(AFTER_SECONDS)
        }
        DayOnly::Source => {
            let day = start(sent);
            credited >= day - us(BEFORE_SECONDS) && credited < day + DAY + us(AFTER_SECONDS)
        }
        DayOnly::Target => {
            let day = start(credited);
            day <= sent + us(AFTER_SECONDS) && day + DAY > sent - us(BEFORE_SECONDS)
        }
    }
}

/// Two sides of one candidate move: different wallets on one network, and
/// the later side within the window of the earlier. Amounts are compared
/// by the caller.
pub(super) fn paired(source: &Value, target: &Value, day: DayOnly) -> bool {
    let window = when(source)
        .zip(when(target))
        .is_some_and(|(sent, credited)| in_window(sent, credited, day));
    source["direction"] == "outbound"
        && target["direction"] == "inbound"
        && source["wallet_id"] != target["wallet_id"]
        && source["event_key"]["network"] == target["event_key"]["network"]
        && window
}

/// Whether the withdrawal row says its amount includes a platform fee the
/// source does not state (`"_kassiber_fee_included": true`, the fee stored
/// as 0).
pub(super) fn fee_included<R: Fields + ?Sized>(row: &R) -> bool {
    let raw = graph::transfer_object_ref(row.at("raw_json"));
    raw.field("_kassiber_fee_included").as_bool() == Some(true)
}

/// The most a fee folded into a withdrawal of `gross` may be: 1 % of it, at
/// most 100,000 sat.
fn fee_ceiling(gross: i128) -> i128 {
    (gross / 100).min(100_000_000)
}

/// The largest fee a candidate receipt may leave of the platform row: the
/// fee ceiling for a fee-inclusive withdrawal stored without a fee, else 0
/// (the receipt is exactly the row).
fn fee_room<R: Fields + ?Sized>(row: &R, observation: &Value) -> i128 {
    if observation["direction"] == "outbound"
        && observation["fee_msat"].as_i64() == Some(0)
        && fee_included(row)
    {
        fee_ceiling(principal(observation))
    } else {
        0
    }
}

/// The pair compiler's recheck of a bound amount-and-time proof's sides:
/// the window, and a fee only where the withdrawal row folds one into its
/// amount and the pair claims the row's whole amount.
pub(super) fn shape(
    pair: &Value,
    source: &Value,
    target: &Value,
    direction: Direction,
    fee: i128,
) -> bool {
    let (sides, day, room) = match direction {
        Direction::Withdrawal => (
            platform_side(&pair["out"], source) && chain_side(target),
            day_only(&pair["out"]).then_some(DayOnly::Source),
            fee_room(&pair["out"], source),
        ),
        Direction::Deposit => (
            chain_side(source) && platform_side(&pair["in"], target),
            day_only(&pair["in"]).then_some(DayOnly::Target),
            0,
        ),
    };
    let fee_ok = fee == 0
        || (fee <= room
            && principal(target) == principal(source) - fee
            && i64::try_from(principal(source))
                .is_ok_and(|gross| pair["out_amount_msat"].as_i64() == Some(gross)));
    sides && fee >= 0 && fee_ok && paired(source, target, day.unwrap_or(DayOnly::Neither))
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

/// One candidate: the platform row and the observed rows on the other side
/// with their bound outputs (one, or for a withdrawal paid in one
/// transaction to several wallets, one per receiving wallet), and the fee a
/// fee-inclusive withdrawal leaves.
struct Edge {
    platform: usize,
    legs: Vec<(usize, Vec<exchange::Output>)>,
    fee: i128,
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
    let withdrawals = platform
        .iter()
        .any(|side| context.observations[&side.id]["direction"] == "outbound");
    // Observed rows by (direction is inbound, principal), each bucket in time
    // order: the counterpart of a withdrawal is inbound, of a deposit
    // outbound. A row without a time matches nothing. Receipts sharing one
    // transaction, all of them free, are also grouped by their total: one
    // withdrawal may have paid them all.
    let mut observed: Vec<Side> = Vec::new();
    let mut by_amount: BTreeMap<(bool, i128), Vec<(i64, usize)>> = BTreeMap::new();
    let mut scopes: BTreeMap<graph::ownership::TransferScope, Vec<Option<usize>>> = BTreeMap::new();
    for row in rows {
        let scope = if withdrawals {
            row.onchain_scope()
        } else {
            None
        };
        let eligible = free(row).and_then(|id| {
            let o = context.observations.get(&id)?;
            let at = when(o)?;
            (chain_side(o) && !decided(row) && !invalid_transfer_identity(row))
                .then_some((id, o, at))
        });
        let member = eligible.map(|(id, o, at)| {
            let inbound = o["direction"] == "inbound";
            by_amount
                .entry((inbound, principal(&**o)))
                .or_default()
                .push((at, observed.len()));
            observed.push(Side { id, row });
            inbound.then_some(observed.len() - 1)
        });
        // A file-imported row naming the same transaction (no observer ever
        // saw it) is no competitor for the observed receipts: it neither
        // joins nor breaks their group.
        let file_record = !platform_kind(row)
            && context
                .observations
                .get(&anchor(row))
                .is_some_and(|o| o["observation_authority_reason"] == "provenance_missing");
        if let Some(scope) = scope.filter(|_| !file_record) {
            scopes.entry(scope).or_default().push(member.flatten());
        }
    }
    for bucket in by_amount.values_mut() {
        bucket.sort_unstable();
    }
    let groups: Vec<(graph::ownership::TransferScope, Vec<usize>)> = scopes
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .filter_map(|(scope, members)| Some((scope, members.into_iter().collect::<Option<_>>()?)))
        .collect();
    let mut by_total: BTreeMap<i128, Vec<(i64, usize)>> = BTreeMap::new();
    for (g, (_, members)) in groups.iter().enumerate() {
        let total = members
            .iter()
            .map(|c| principal(&*context.observations[&observed[*c].id]))
            .sum();
        let at = members
            .iter()
            .filter_map(|c| when(&context.observations[&observed[*c].id]))
            .min()
            .expect("timed members");
        by_total.entry(total).or_default().push((at, g));
    }
    for bucket in by_total.values_mut() {
        bucket.sort_unstable();
    }
    let index = Index(snapshot.owned_index.as_ref());
    // Each observed row's matched outputs (and, for a send, the scripts it
    // spent), looked up once.
    type Found = Option<exchange::Deposit>;
    let mut outputs: BTreeMap<usize, Found> = BTreeMap::new();
    let mut edges = Vec::new();
    for (p, side) in platform.iter().enumerate() {
        let platform_obs = &context.observations[&side.id];
        let withdrawal = platform_obs["direction"] == "outbound";
        let Some(at) = when(platform_obs) else {
            continue;
        };
        let gross = principal(&**platform_obs);
        let room = fee_room(side.row, platform_obs);
        let day = match (day_only(side.row), withdrawal) {
            (false, _) => DayOnly::Neither,
            (true, true) => DayOnly::Source,
            (true, false) => DayOnly::Target,
        };
        let named = destination::named(
            side.row,
            platform_obs["event_key"]["network"]
                .as_str()
                .unwrap_or_default(),
            withdrawal,
        );
        // Only rows near the platform row's time can match; `paired`
        // decides the exact window for either direction.
        let span =
            us(BEFORE_SECONDS + AFTER_SECONDS) + if day == DayOnly::Neither { 0 } else { DAY };
        let near = |bucket: &[(i64, usize)]| {
            let start = bucket.partition_point(|(t, _)| *t < at - span);
            let end = bucket.partition_point(|(t, _)| *t <= at + span);
            bucket[start..end]
                .iter()
                .map(|(_, c)| *c)
                .collect::<Vec<_>>()
        };
        let mut window: Vec<usize> = by_amount
            .range((withdrawal, gross - room)..=(withdrawal, gross))
            .flat_map(|(_, bucket)| near(bucket))
            .collect();
        window.sort_unstable();
        for c in window {
            let other = &observed[c];
            let other_obs = &context.observations[&other.id];
            let (out_id, in_id, source, target) = if withdrawal {
                (&side.id, &other.id, platform_obs, other_obs)
            } else {
                (&other.id, &side.id, other_obs, platform_obs)
            };
            if dismissed.contains(&(out_id.clone(), in_id.clone())) || !paired(source, target, day)
            {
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
                                .map(|outputs| (outputs, Vec::new()))
                        }
                        Some(scope) => exchange::deposit_outputs(&json, other_obs, &scope, index)?,
                    })
                }
            };
            // A counterpart the platform row's named address contradicts
            // is no candidate.
            let agrees = |(paid, spent): &exchange::Deposit| {
                if withdrawal {
                    destination::pays(&named, paid)
                } else {
                    destination::deposit_agrees(&named, paid, spent)
                }
            };
            if let Some(found) = found.as_ref().filter(|found| agrees(found)) {
                edges.push(Edge {
                    platform: p,
                    legs: vec![(c, found.0.clone())],
                    fee: gross - principal(&**other_obs),
                });
            }
        }
        // One withdrawal paid in one transaction to two or more of the
        // owner's wallets: their receipts add up to exactly the row.
        if !withdrawal {
            continue;
        }
        let mut split = by_total.get(&gross).map(|b| near(b)).unwrap_or_default();
        split.sort_unstable();
        for g in split {
            let (scope, members) = &groups[g];
            let jsons: Vec<_> = members.iter().map(|c| observed[*c].row.json()).collect();
            let receipts: Vec<(&Value, &Value)> = members
                .iter()
                .zip(&jsons)
                .map(|(c, json)| (&**json, &*context.observations[&observed[*c].id]))
                .collect();
            if members.iter().zip(&receipts).any(|(c, (_, receipt))| {
                dismissed.contains(&(side.id.clone(), observed[*c].id.clone()))
                    || !paired(platform_obs, receipt, day)
            }) {
                continue;
            }
            let Some(split) = exchange::split_outputs(&receipts, scope, index)? else {
                continue;
            };
            // The group's receipts add up to the row (`by_total`) and each
            // is exactly its own wallet's outputs, so the outputs do too.
            let all: Vec<exchange::Output> = split.iter().flatten().cloned().collect();
            if !destination::pays(&named, &all) {
                continue;
            }
            edges.push(Edge {
                platform: p,
                legs: members.iter().copied().zip(split).collect(),
                fee: 0,
            });
        }
    }
    let degrees = |edges: &[Edge]| {
        let mut platform_degree = vec![0usize; platform.len()];
        let mut observed_degree = vec![0usize; observed.len()];
        for edge in edges {
            platform_degree[edge.platform] += 1;
            for (c, _) in &edge.legs {
                observed_degree[*c] += 1;
            }
        }
        (platform_degree, observed_degree)
    };
    // A transaction a confirmed conflicting spend replaced (a fee bump's
    // original) never settled, so it is no candidate, even the only one; its
    // replacement is. Removed before candidates are counted.
    if !edges.is_empty() {
        let replaced = super::holds::replaced_transaction_ids(rows)?;
        edges.retain(|edge| {
            edge.legs
                .iter()
                .all(|(c, _)| !replaced.contains(&observed[*c].id))
        });
    }
    let (platform_degree, observed_degree) = degrees(&edges);
    let mut candidates: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    let mut roots: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
    for edge in edges {
        let side = &platform[edge.platform];
        if platform_degree[edge.platform] != 1
            || edge.legs.iter().any(|(c, _)| observed_degree[*c] != 1)
        {
            for (c, _) in &edge.legs {
                candidates
                    .entry(edge.platform)
                    .or_default()
                    .insert(observed[*c].id.as_str());
                roots.entry(*c).or_default().insert(side.id.as_str());
            }
            continue;
        }
        let platform_obs = &context.observations[&side.id];
        let withdrawal = platform_obs["direction"] == "outbound";
        let split = edge.legs.len() > 1;
        for (c, outputs) in edge.legs {
            let other = &observed[c];
            let other_obs = &context.observations[&other.id];
            let (direction, out, incoming, source, target) = if withdrawal {
                (Direction::Withdrawal, side, other, platform_obs, other_obs)
            } else {
                (Direction::Deposit, other, side, other_obs, platform_obs)
            };
            let txid = other.row.onchain_scope().expect("scoped observed row").2;
            let id = pair_id(&side.id, &txid, &outputs);
            linked.proofs.insert(
                (out.id.clone(), incoming.id.clone()),
                ExchangeTxidProof::amount_time(
                    direction,
                    source,
                    target,
                    txid.clone(),
                    outputs,
                    edge.fee,
                ),
            );
            let mut pair = json!({
                "out": out.row.json(),
                "in": incoming.row.json(),
                "source": SOURCE,
                "pair_id": id,
            });
            // The fee folded into the withdrawal's amount books as the
            // transfer fee: the move claims the row's whole amount.
            if edge.fee > 0 {
                pair["out_amount_msat"] = json!(i64::try_from(principal(&**platform_obs))
                    .map_err(|_| "amount out of range".to_owned())?);
            }
            // The legs of one split payout book together or not at all.
            if split {
                pair["group_id"] = json!(format!("exchange-amount-time:{}:{txid}", side.id));
            }
            linked.pairs.push(pair);
        }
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
