//! Exchange Lightning payouts and deposits, linked by their settled payment
//! hash (docs/reference/custody-resolution.md#exchange-lightning-payments):
//! - a platform withdrawal row (a Strike, River or other custodial platform
//!   row naming the payment hash) and the owner's Lightning wallet receiving
//!   that payment;
//! - the owner's Lightning wallet paying an invoice and the platform's
//!   deposit row crediting it, without a fee of its own.
//!
//! The owner's Lightning wallet is a stamped LND or Core Lightning record, a
//! BTCPay Lightning ledger row, a Bark Lightning send or receipt, or a row of
//! a Lightning wallet kind (Phoenix, NWC) naming the hash. Both rows must
//! carry the same canonical hash on the same network, opposite directions,
//! and exactly the same principal: the recipient's amount, the payer's
//! routing or platform fee apart. The pair books only when the hash names
//! exactly those two rows among the active rows; one platform row with
//! several owned counterparts (or one counterpart with several platform rows)
//! holds them all. A hash a generic import reports for itself counts on one
//! side only; two such rows never link. Rows the owner decided, rows another
//! rule pairs or holds, and rows with an on-chain scope never match.
use super::{
    amount_time::{self, AMBIGUOUS, DEPENDENT},
    anchor,
    claims::principal,
    holds::{invalid_transfer_identity, Ids},
    pairs, recorded, Context,
};
use crate::{
    codec::{text, truth},
    evidence,
    fields::{Fields, Row},
    python_text::PythonText,
    snapshot::{Record, Snapshot},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SOURCE: &str = "exchange_lightning_hash";

/// Where a row's payment hash came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// Written by one of Kassiber's own platform or wallet adapters.
    Adapter,
    /// Reported by a generic import for itself.
    SelfReported,
}

fn hash_source<R: Fields + ?Sized>(row: &R) -> String {
    text(row.at("payment_hash_source")).py_strip().py_lower()
}

/// The origin of a hash a file importer wrote, or a generic import reported.
fn imported(source: &str) -> Option<Origin> {
    match source {
        "importer" => Some(Origin::Adapter),
        "generic_ledger" | "importer_backfill" => Some(Origin::SelfReported),
        _ => None,
    }
}

/// Neither a choice of the owner nor a chain row: the facts both sides share.
fn linkable<R: Row + ?Sized>(row: &R) -> bool {
    recorded::canonical_hash(row.at("payment_hash")).is_some()
        && row.onchain_scope().is_none()
        && !amount_time::decided(row)
        && !invalid_transfer_identity(row)
}

/// A platform movement row naming a settled payment hash.
fn platform<R: Row + ?Sized>(row: &R) -> Option<Origin> {
    if !amount_time::platform_kind(row)
        || !amount_time::MOVEMENT_KINDS
            .contains(&text(row.at("kind")).py_strip().py_lower().as_str())
        || !linkable(row)
    {
        return None;
    }
    imported(&hash_source(row))
}

/// A row of one of the owner's Lightning wallets naming a payment hash.
fn wallet<R: Row + ?Sized>(row: &R) -> Option<Origin> {
    if amount_time::platform_kind(row) || !linkable(row) {
        return None;
    }
    if recorded::lightning_row(row) {
        return Some(Origin::Adapter);
    }
    let source = hash_source(row);
    if matches!(source.as_str(), "btcpay" | "btcpay_bark") {
        return Some(Origin::Adapter);
    }
    let kind = text(row.at("wallet_kind"))
        .py_strip()
        .py_lower()
        .replace('_', "-");
    let kind = match kind.as_str() {
        "core-ln" | "core-lightning" => "coreln",
        kind => kind,
    };
    evidence::lightning(kind)
        .then(|| imported(&source))
        .flatten()
}

/// A side's own observation: BTC, graphless, a positive principal.
fn observed(observation: &Value) -> bool {
    observation["asset"] == "BTC"
        && !truth(&observation["authoritative_chain_observation"])
        && observation["event_key"]["native_namespace"] != "chain"
        && principal(observation) > 0
}

fn domain(observation: &Value) -> &str {
    recorded::domain_name(
        observation["event_key"]["network"]
            .as_str()
            .unwrap_or_default(),
    )
}

/// Whether a platform row and an owned Lightning row are one payment: opposite
/// directions, different wallets, one network, exactly one principal, and
/// for a deposit no platform fee.
fn matched(platform: &Value, wallet: &Value) -> bool {
    let withdrawal = platform["direction"] == "outbound";
    observed(platform)
        && observed(wallet)
        && platform["direction"] != wallet["direction"]
        && (withdrawal || platform["direction"] == "inbound")
        && (withdrawal || platform["fee_msat"].as_i64() == Some(0))
        && platform["wallet_id"] != wallet["wallet_id"]
        && domain(platform) == domain(wallet)
        && principal(platform) == principal(wallet)
}

fn pair_id(platform: &str, hash: &str) -> String {
    format!("exchange-lightning:{platform}:{hash}")
}

/// The pair compiler's recheck of a linked pair: both rows' own facts, the
/// one hash they share, and the pair id naming the platform row and hash.
pub(super) fn exact(pair: &Value, source: &Value, target: &Value) -> bool {
    let (out, incoming) = (&pair["out"], &pair["in"]);
    let (platform_row, wallet_row, platform_obs, wallet_obs) = if platform(out).is_some() {
        (out, incoming, source, target)
    } else {
        (incoming, out, target, source)
    };
    let (Some(a), Some(b)) = (platform(platform_row), wallet(wallet_row)) else {
        return false;
    };
    let hash = recorded::canonical_hash(platform_row.at("payment_hash"));
    hash.is_some()
        && hash == recorded::canonical_hash(wallet_row.at("payment_hash"))
        && (a, b) != (Origin::SelfReported, Origin::SelfReported)
        && pair["pair_id"] == pair_id(&anchor(platform_row), hash.as_deref().unwrap_or_default())
        && matched(platform_obs, wallet_obs)
}

/// Automatic moves and the holds of payment hashes with several candidates.
#[derive(Default)]
pub(super) struct Linked {
    pub pairs: Vec<Value>,
    pub linked: Ids,
    pub quarantines: Vec<Value>,
    pub held: Ids,
}

/// Link platform rows to the owner's Lightning wallet rows by payment hash.
/// `taken` names every row another rule already pairs, holds, or a review
/// covers.
pub(super) fn link(
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
    taken: &Ids,
) -> Result<Linked, String> {
    // Every active row naming a hash, by hash and network: the hash must name
    // only the two rows it links.
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    let rows = &snapshot.transactions;
    for (i, row) in rows.iter().enumerate() {
        let Some(hash) = recorded::canonical_hash(row.at("payment_hash")) else {
            continue;
        };
        let id = anchor(row);
        if id.is_empty() || context.excluded.contains(&id) {
            continue;
        }
        let Some(o) = context.observations.get(&id) else {
            continue;
        };
        if principal(&**o) > 0 {
            groups
                .entry((hash, domain(o).to_owned()))
                .or_default()
                .push(i);
        }
    }
    let mut linked = Linked::default();
    for ((hash, _), members) in groups {
        if members.len() < 2 {
            continue;
        }
        let free = |i: &usize| !taken.contains(&anchor(&rows[*i]));
        let sides = |side: fn(&Record) -> Option<Origin>| {
            members
                .iter()
                .filter(|i| free(i))
                .filter_map(|i| Some((*i, side(&rows[*i])?)))
                .collect::<Vec<_>>()
        };
        let platforms = sides(platform::<Record>);
        let wallets = sides(wallet::<Record>);
        let mut edges = Vec::new();
        for (p, a) in &platforms {
            for (w, b) in &wallets {
                let (p_id, w_id) = (anchor(&rows[*p]), anchor(&rows[*w]));
                let (p_obs, w_obs) = (&context.observations[&p_id], &context.observations[&w_id]);
                let key = if p_obs["direction"] == "outbound" {
                    (p_id.clone(), w_id.clone())
                } else {
                    (w_id.clone(), p_id.clone())
                };
                if (*a, *b) != (Origin::SelfReported, Origin::SelfReported)
                    && !dismissed.contains(&key)
                    && matched(p_obs, w_obs)
                {
                    edges.push((*p, *w, key));
                }
            }
        }
        match edges.as_slice() {
            [] => {}
            [(p, w, (out, incoming))] if members.len() == 2 => {
                let (out_row, in_row) = if anchor(&rows[*p]) == *out {
                    (&rows[*p], &rows[*w])
                } else {
                    (&rows[*w], &rows[*p])
                };
                linked.linked.extend([out.clone(), incoming.clone()]);
                linked.pairs.push(json!({
                    "out": out_row.json(),
                    "in": in_row.json(),
                    "source": SOURCE,
                    "pair_id": pair_id(&anchor(&rows[*p]), &hash),
                }));
            }
            // The hash names more rows than one payment between the platform
            // and the owner: every candidate waits for the owner's pick.
            _ => {
                let mut candidates: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
                let mut roots: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
                for (p, w, _) in &edges {
                    candidates.entry(*p).or_default().insert(anchor(&rows[*w]));
                    roots.entry(*w).or_default().insert(anchor(&rows[*p]));
                }
                for (p, ids) in candidates {
                    let row = &rows[p];
                    let id = anchor(row);
                    let withdrawal = context.observations[&id]["direction"] == "outbound";
                    linked.quarantines.push(pairs::quarantine(
                        &row.json(),
                        &id,
                        AMBIGUOUS,
                        &json!({
                            "direction": if withdrawal { "withdrawal" } else { "deposit" },
                            "matched_by": "payment_hash",
                            "candidate_transaction_ids": ids,
                            "required_for": "complete_transfer_component",
                        }),
                    )?);
                    linked.held.insert(id);
                }
                for (w, ids) in roots {
                    let row = &rows[w];
                    let id = anchor(row);
                    linked.quarantines.push(pairs::quarantine(
                        &row.json(),
                        &id,
                        DEPENDENT,
                        &json!({
                            "blocked_by_transaction_ids": ids,
                            "blocked_by_reason": AMBIGUOUS,
                            "required_for": "complete_transfer_component",
                        }),
                    )?);
                    linked.held.insert(id);
                }
            }
        }
    }
    Ok(linked)
}
