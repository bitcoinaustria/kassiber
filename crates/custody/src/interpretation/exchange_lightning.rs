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
//! holds them all. A hash counts as an adapter's only from provenance a file
//! cannot carry (`origin`); any other hash counts on one side only, and two
//! such rows never link. Rows the owner decided, rows another rule pairs or
//! holds, and rows with an on-chain scope never match.
use super::{
    amount_time::{self, DEPENDENT},
    anchor,
    claims::principal,
    holds::{invalid_transfer_identity, Ids},
    pairs, platforms, recorded, Context,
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
/// The hold of a platform row whose payment hash several rows name.
pub(super) const AMBIGUOUS_HASH: &str = "exchange_lightning_hash_ambiguous";
/// File import formats whose importer writes the `importer` hash source.
const IMPORTER_FORMATS: [&str; 5] = [
    "bullbitcoin_wallet_csv",
    "coinosv3_csv",
    "phoenix_csv",
    "river_csv",
    "strike_csv",
];

/// A BTCPay-synced wallet's row no file import created.
const BTCPAY_SYNC: &str = "btcpay_sync";
/// A `coinos` wallet's row no file import created: the Coinos API sync's,
/// which writes the `importer` hash source as Strike's importer does.
const COINOS_API: &str = "coinos_api";

/// Where a row's payment hash came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// Written by one of Kassiber's own platform or wallet adapters.
    Adapter,
    /// Anything else: a generic file's own text, or no provable writer.
    SelfReported,
}

/// Where each row naming a payment hash came from (the loader's
/// `payment_hash_provenance`): the formats of the file imports that created
/// it, or `btcpay_sync`, by row id.
pub(super) type Imports = BTreeMap<String, BTreeSet<String>>;

pub(super) fn imports(snapshot: &Snapshot) -> Imports {
    let mut imports = Imports::new();
    for record in snapshot.payment_hash_provenance.iter().flatten() {
        if let (Some(id), Some(source)) = (record.get("transaction_id"), record.get("source")) {
            imports
                .entry(text(id))
                .or_default()
                .insert(text(source).py_strip().py_lower());
        }
    }
    imports
}

fn hash_source<R: Fields + ?Sized>(row: &R) -> String {
    text(row.at("payment_hash_source")).py_strip().py_lower()
}

/// Where the row's hash came from. The `payment_hash_source` text alone is
/// never authority: a generic ledger or JSON file may write any label. An
/// `importer` hash counts only from a platform or wallet importer's own file
/// format or the Coinos API sync; a `btcpay` or `btcpay_bark` hash only from
/// the BTCPay sync (a synced wallet's row no file import created); a stamped
/// LND or Core Lightning record carries provenance no file import keeps.
fn origin<R: Row + ?Sized>(row: &R, imports: &Imports) -> Origin {
    if recorded::lightning_row(row) {
        return Origin::Adapter;
    }
    let sources = imports.get(&anchor(row));
    let only = |allowed: &[&str]| {
        sources.is_some_and(|sources| {
            sources
                .iter()
                .all(|source| allowed.contains(&source.as_str()))
        })
    };
    let adapter = match hash_source(row).as_str() {
        "importer" => only(&IMPORTER_FORMATS) || only(&[COINOS_API]),
        "btcpay" | "btcpay_bark" => only(&[BTCPAY_SYNC]),
        _ => false,
    };
    if adapter {
        Origin::Adapter
    } else {
        Origin::SelfReported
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
fn platform<R: Row + ?Sized>(row: &R, imports: &Imports) -> Option<Origin> {
    (platforms::is_platform_row(row) && platforms::movement(row.at("kind")) && linkable(row))
        .then(|| origin(row, imports))
}

/// A row of one of the owner's Lightning wallets naming a payment hash: a
/// row of a Lightning wallet kind, or a row the BTCPay sync or a node
/// adapter provably wrote.
fn wallet<R: Row + ?Sized>(row: &R, imports: &Imports) -> Option<Origin> {
    if platforms::is_platform_row(row) || !linkable(row) {
        return None;
    }
    let origin = origin(row, imports);
    let kind = text(row.at("wallet_kind"))
        .py_strip()
        .py_lower()
        .replace('_', "-");
    let kind = match kind.as_str() {
        "core-ln" | "core-lightning" => "coreln",
        kind => kind,
    };
    (evidence::lightning(kind) || origin == Origin::Adapter).then_some(origin)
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

/// The pair id: the two rows, never the payment hash, which journals,
/// lineage and AI projections would otherwise carry.
fn pair_id(platform: &str, wallet: &str) -> String {
    format!("exchange-lightning:{platform}:{wallet}")
}

/// The pair compiler's recheck of a linked pair: both rows' own facts and
/// hash provenance, the one hash they share, and the pair id naming them.
pub(super) fn exact(pair: &Value, source: &Value, target: &Value, imports: &Imports) -> bool {
    let (out, incoming) = (&pair["out"], &pair["in"]);
    let (platform_row, wallet_row, platform_obs, wallet_obs) = if platform(out, imports).is_some() {
        (out, incoming, source, target)
    } else {
        (incoming, out, target, source)
    };
    let (Some(a), Some(b)) = (platform(platform_row, imports), wallet(wallet_row, imports)) else {
        return false;
    };
    let hash = recorded::canonical_hash(platform_row.at("payment_hash"));
    hash.is_some()
        && hash == recorded::canonical_hash(wallet_row.at("payment_hash"))
        && (a, b) != (Origin::SelfReported, Origin::SelfReported)
        && pair["pair_id"] == pair_id(&anchor(platform_row), &anchor(wallet_row))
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
    let imports = imports(snapshot);
    let mut linked = Linked::default();
    for members in groups.into_values() {
        if members.len() < 2 {
            continue;
        }
        let free = |i: &usize| !taken.contains(&anchor(&rows[*i]));
        let sides = |side: fn(&Record, &Imports) -> Option<Origin>| {
            members
                .iter()
                .filter(|i| free(i))
                .filter_map(|i| Some((*i, side(&rows[*i], &imports)?)))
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
                    "pair_id": pair_id(&anchor(&rows[*p]), &anchor(&rows[*w])),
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
                        AMBIGUOUS_HASH,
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
                            "blocked_by_reason": AMBIGUOUS_HASH,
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
