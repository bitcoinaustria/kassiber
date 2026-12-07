//! Lightning payments between the owner's own accounts, linked by their
//! settled payment hash
//! (docs/reference/custody-resolution.md#exchange-lightning-payments):
//! - a platform withdrawal row (a Strike, River or other custodial platform
//!   row naming the payment hash) and the owner's Lightning wallet receiving
//!   that payment;
//! - the owner's Lightning wallet paying an invoice and the platform's
//!   deposit row crediting it, without a fee of its own;
//! - one of the owner's Lightning wallets paying another's invoice, the
//!   receipt without a fee of its own.
//!
//! The owner's Lightning wallet is a stamped LND or Core Lightning record, a
//! BTCPay Lightning ledger row, a Bark Lightning send or receipt, or a row of
//! a Lightning wallet kind (Phoenix, NWC) naming the hash. Both rows must
//! carry the same canonical hash on the same network, opposite directions,
//! different wallets, and exactly the same principal: the recipient's
//! amount, the payer's routing or platform fee apart. The pair books only
//! when the hash names exactly those two rows among the active rows; a row
//! with several counterparts holds them all. A hash counts as an adapter's
//! only from provenance a file cannot carry (`origin`); any other hash counts
//! on one side only, and two such rows never link. Two platform rows never
//! link here. Rows the owner decided, rows another rule pairs or holds, and
//! rows with an on-chain scope never match.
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
    snapshot::Snapshot,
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

/// A BTCPay sync's own row: a payment-ledger or Bark row whose identity and
/// hash the loader bound to the sync's records, no file import created.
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

/// What the rule reads besides the rows: where each row naming a payment
/// hash came from (the loader's `payment_hash_provenance`: the formats of
/// the file imports that created it, or `btcpay_sync` for a row the loader
/// bound to the BTCPay sync, by row id), and the network the book is bound
/// to, if any.
#[derive(Default)]
pub(super) struct Imports {
    sources: BTreeMap<String, BTreeSet<String>>,
    book: Option<String>,
}

pub(super) fn imports(snapshot: &Snapshot) -> Imports {
    let mut imports = Imports {
        book: snapshot
            .book_network
            .as_ref()
            .and_then(|facts| facts["binding"]["environment"].as_str())
            .filter(|environment| !environment.is_empty())
            .map(|environment| recorded::domain_name(environment).to_owned()),
        ..Imports::default()
    };
    for record in snapshot.payment_hash_provenance.iter().flatten() {
        if let (Some(id), Some(source)) = (record.get("transaction_id"), record.get("source")) {
            imports
                .sources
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
/// the BTCPay sync (a row the loader bound to the sync's own records); a
/// stamped LND or Core Lightning record carries provenance no file import
/// keeps.
fn origin<R: Row + ?Sized>(row: &R, imports: &Imports) -> Origin {
    if recorded::lightning_row(row) {
        return Origin::Adapter;
    }
    let sources = imports.sources.get(&anchor(row));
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

/// Whether the row records a chain movement rather than a Lightning payment:
/// a chain kind (a node's `chain_receipt`) or a hash a chain source wrote
/// (`chain_script_unique_outpoint`). Its hash is no payment hash, whatever
/// wallet holds it.
fn chain_record<R: Row + ?Sized>(row: &R) -> bool {
    let kind = text(row.at("kind")).py_strip().py_lower();
    kind.contains("chain") || hash_source(row).contains("chain")
}

/// A row of one of the owner's Lightning wallets naming a payment hash: a
/// row of a Lightning wallet kind, or a row the BTCPay sync or a node
/// adapter provably wrote; never a chain record.
fn wallet<R: Row + ?Sized>(row: &R, imports: &Imports) -> Option<Origin> {
    if platforms::is_platform_row(row) || !linkable(row) || chain_record(row) {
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

/// What a row naming a payment hash is to this rule.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A custodial platform's movement row.
    Platform,
    /// A row of one of the owner's Lightning wallets.
    Wallet,
}

/// The row's role and hash origin, if it can take part in a link.
fn side<R: Row + ?Sized>(row: &R, imports: &Imports) -> Option<(Role, Origin)> {
    if let Some(origin) = platform(row, imports) {
        return Some((Role::Platform, origin));
    }
    wallet(row, imports).map(|origin| (Role::Wallet, origin))
}

/// Whether the payer's and the recipient's rows are one payment: the payer
/// outbound and the recipient inbound, different wallets, one network,
/// exactly one principal, and a recipient without a fee of its own unless
/// a platform paid (the owner's wallet receiving a platform withdrawal).
fn matched(out: &Value, incoming: &Value, platform_payer: bool) -> bool {
    observed(out)
        && observed(incoming)
        && out["direction"] == "outbound"
        && incoming["direction"] == "inbound"
        && (platform_payer || incoming["fee_msat"].as_i64() == Some(0))
        && out["wallet_id"] != incoming["wallet_id"]
        && domain(out) == domain(incoming)
        && principal(out) == principal(incoming)
}

/// Whether two sides may link at all: not two platform rows, and not two
/// self-reported hashes.
fn eligible(out: (Role, Origin), incoming: (Role, Origin)) -> bool {
    (out.0, incoming.0) != (Role::Platform, Role::Platform)
        && (out.1, incoming.1) != (Origin::SelfReported, Origin::SelfReported)
}

/// Whether two of the owner's own Lightning wallets name one network: each
/// row resolves it (its scope, raw object or wallet config, as the recorded
/// node rule reads it, else the network the book is bound to) and both are
/// the same. An unknown network never matches a default. A platform row
/// keeps its platform's network.
fn networks_agree<R: Row + ?Sized>(
    out: &R,
    incoming: &R,
    roles: (Role, Role),
    imports: &Imports,
) -> bool {
    if roles.0 == Role::Platform || roles.1 == Role::Platform {
        return true;
    }
    let resolved = |row: &R| recorded::network_domain(row).or_else(|| imports.book.clone());
    matches!((resolved(out), resolved(incoming)), (Some(a), Some(b)) if a == b)
}

/// The pair id: the two rows, the platform row first, else the payer's,
/// never the payment hash, which journals, lineage and AI projections would
/// otherwise carry.
fn pair_id(out: &str, incoming: &str, incoming_role: Role) -> String {
    let (first, second) = if incoming_role == Role::Platform {
        (incoming, out)
    } else {
        (out, incoming)
    };
    format!("exchange-lightning:{first}:{second}")
}

/// The pair compiler's recheck of a linked pair: both rows' own facts and
/// hash provenance, the one hash they share, and the pair id naming them.
pub(super) fn exact(pair: &Value, source: &Value, target: &Value, imports: &Imports) -> bool {
    let (out, incoming) = (&pair["out"], &pair["in"]);
    let (Some(a), Some(b)) = (side(out, imports), side(incoming, imports)) else {
        return false;
    };
    let hash = recorded::canonical_hash(out.at("payment_hash"));
    hash.is_some()
        && hash == recorded::canonical_hash(incoming.at("payment_hash"))
        && eligible(a, b)
        && networks_agree(out, incoming, (a.0, b.0), imports)
        && pair["pair_id"] == pair_id(&anchor(out), &anchor(incoming), b.0)
        && matched(source, target, a.0 == Role::Platform)
}

/// Automatic moves and the holds of payment hashes with several candidates.
#[derive(Default)]
pub(super) struct Linked {
    pub pairs: Vec<Value>,
    pub linked: Ids,
    pub quarantines: Vec<Value>,
    pub held: Ids,
}

/// Link platform rows and the owner's Lightning wallet rows, and the owner's
/// Lightning wallet rows among themselves, by payment hash.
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
        let sides: Vec<(usize, (Role, Origin))> = members
            .iter()
            .filter(|i| !taken.contains(&anchor(&rows[**i])))
            .filter_map(|i| Some((*i, side(&rows[*i], &imports)?)))
            .collect();
        // Every payer and recipient that may be one payment, as (the row
        // whose pick it is, its candidate, payer, recipient): the platform
        // row's pick, else the payer's.
        let mut edges = Vec::new();
        for (o, a) in &sides {
            for (r, b) in &sides {
                let (o_id, r_id) = (anchor(&rows[*o]), anchor(&rows[*r]));
                let (o_obs, r_obs) = (&context.observations[&o_id], &context.observations[&r_id]);
                if eligible(*a, *b)
                    && networks_agree(&rows[*o], &rows[*r], (a.0, b.0), &imports)
                    && !dismissed.contains(&(o_id.clone(), r_id.clone()))
                    && matched(o_obs, r_obs, a.0 == Role::Platform)
                {
                    let (pick, candidate) = if b.0 == Role::Platform {
                        (*r, *o)
                    } else {
                        (*o, *r)
                    };
                    edges.push((pick, candidate, *o, *r, b.0));
                }
            }
        }
        match edges.as_slice() {
            [] => {}
            [(_, _, o, r, role)] if members.len() == 2 => {
                let (out, incoming) = (anchor(&rows[*o]), anchor(&rows[*r]));
                linked.pairs.push(json!({
                    "out": rows[*o].json(),
                    "in": rows[*r].json(),
                    "source": SOURCE,
                    "pair_id": pair_id(&out, &incoming, *role),
                }));
                linked.linked.extend([out, incoming]);
            }
            // The hash names more rows than one payment between two of the
            // owner's accounts: every candidate waits for the owner's pick.
            _ => {
                let mut candidates: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
                let mut roots: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
                for (pick, candidate, ..) in &edges {
                    candidates
                        .entry(*pick)
                        .or_default()
                        .insert(anchor(&rows[*candidate]));
                    roots
                        .entry(*candidate)
                        .or_default()
                        .insert(anchor(&rows[*pick]));
                }
                // A row that is one payment's pick and another's candidate
                // is held as the pick: its hold is pushed first.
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
        // A stamped node record the recorded node rule already took still
        // names this payment: a counterpart left here that is equally exact
        // against it is a second candidate, held for the owner's pick (with
        // every such record as its candidates) rather than booked as a
        // separate disposal or acquisition. Rows other rules own outright
        // (loan, channel, Samourai legs) are never rivals.
        let reserved: Vec<(usize, (Role, Origin))> = members
            .iter()
            .filter(|i| taken.contains(&anchor(&rows[**i])) && recorded::lightning_row(&rows[**i]))
            .filter_map(|i| Some((*i, side(&rows[*i], &imports)?)))
            .collect();
        for (u, a) in &sides {
            let u_id = anchor(&rows[*u]);
            if linked.held.contains(&u_id) || linked.linked.contains(&u_id) {
                continue;
            }
            let one_payment = |(o, oa): (usize, (Role, Origin)),
                               (r, rb): (usize, (Role, Origin))| {
                let (o_id, r_id) = (anchor(&rows[o]), anchor(&rows[r]));
                eligible(oa, rb)
                    && networks_agree(&rows[o], &rows[r], (oa.0, rb.0), &imports)
                    && !dismissed.contains(&(o_id.clone(), r_id.clone()))
                    && matched(
                        &context.observations[&o_id],
                        &context.observations[&r_id],
                        oa.0 == Role::Platform,
                    )
            };
            if !reserved
                .iter()
                .any(|(t, b)| one_payment((*u, *a), (*t, *b)) || one_payment((*t, *b), (*u, *a)))
            {
                continue;
            }
            let partners: BTreeSet<String> =
                reserved.iter().map(|(t, _)| anchor(&rows[*t])).collect();
            let withdrawal = context.observations[&u_id]["direction"] == "outbound";
            linked.quarantines.push(pairs::quarantine(
                &rows[*u].json(),
                &u_id,
                AMBIGUOUS_HASH,
                &json!({
                    "direction": if withdrawal { "withdrawal" } else { "deposit" },
                    "matched_by": "payment_hash",
                    "candidate_transaction_ids": partners,
                    "required_for": "complete_transfer_component",
                }),
            )?);
            linked.held.insert(u_id);
        }
    }
    Ok(linked)
}
