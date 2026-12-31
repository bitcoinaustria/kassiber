//! Shared transactions judged across the whole book.
//!
//! A shared transaction spends at least one input the book owns and at least
//! one input it does not (a CoinJoin round, a Payjoin, a JoinMarket join).
//! Ownership is decided across every wallet of the book, never by one
//! wallet's view and never by the protocol: an input is the owner's when its
//! previous output's script belongs to a book wallet or its outpoint is an
//! output the book knows as owned; an output is the owner's when its script
//! belongs to a book wallet. Every own input's value must be known (its
//! previous output, or the stored output of its parent transaction);
//! otherwise the transaction stays unjudged and today's holds apply.
//!
//! The judgement also proves that the book's rows of the transaction state
//! exactly each wallet's net movement: one outbound row of the wallet's loss,
//! one inbound row of its gain, and no row (or a zero row) for a wallet whose
//! own inputs and outputs cancel. Rows that disagree leave it unjudged.
use super::ownership::{Index, PhysicalScope};
use super::parse;
use crate::codec::{self, text, truth};
use crate::fields::{Fields, Row};
use crate::python_text::PythonText;
use crate::snapshot::Snapshot;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Boundaries the wallet adapters write on a row of a transaction they did
/// not fund alone; only their transactions are judged.
const BOUNDARIES: [&str; 4] = [
    "coinjoin",
    "collaborative",
    "payjoin",
    "payment_in_coinjoin",
];

/// One own input or output: its outpoint, its wallet and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leg {
    pub outpoint: String,
    pub wallet: String,
    pub msat: i128,
}

/// A shared transaction whose own part the book proves.
#[derive(Clone, Debug)]
pub struct Shared {
    /// Full observed transaction dimensions, independent of wallet ownership.
    pub input_count: usize,
    pub output_count: usize,
    pub network: String,
    /// Own inputs and outputs, ordered by outpoint.
    pub inputs: Vec<Leg>,
    pub outputs: Vec<Leg>,
    /// The whole transaction's fee, when every input and output value is
    /// known.
    pub total_fee_msat: Option<i128>,
    /// Each own wallet's net movement (outputs minus inputs).
    pub nets: BTreeMap<String, i128>,
    /// The positions of the book's rows of the transaction.
    pub rows: Vec<usize>,
}

impl Shared {
    pub fn own_in_msat(&self) -> i128 {
        self.inputs.iter().map(|leg| leg.msat).sum()
    }
    pub fn own_out_msat(&self) -> i128 {
        self.outputs.iter().map(|leg| leg.msat).sum()
    }
    pub fn input_outpoints(&self) -> Vec<String> {
        self.inputs.iter().map(|leg| leg.outpoint.clone()).collect()
    }
    pub fn output_outpoints(&self) -> Vec<String> {
        self.outputs
            .iter()
            .map(|leg| leg.outpoint.clone())
            .collect()
    }
}

pub(crate) fn boundary<R: crate::fields::Fields + ?Sized>(row: &R) -> bool {
    let value = text(row.at("privacy_boundary"))
        .py_strip()
        .py_lower()
        .replace('-', "_");
    // Electrum can record a free remix as a zero fee row without setting
    // privacy_boundary. Its observation still attests a wallet delta. This
    // admits a candidate only, subject to the same current hashes and legs.
    BOUNDARIES.contains(&value.as_str())
        || (row.at("direction") == "outbound"
            && row.at("observation_fee_attribution") == "implicit_wallet_delta"
            && row.at("amount") == 0
            && row.at("fee") == 0)
}

fn msat(value: &Value) -> Option<i128> {
    let sats = value.as_i64()?;
    (sats >= 0).then(|| i128::from(sats) * 1000)
}

fn row_msat<R: Row + ?Sized>(row: &R, key: &str) -> Option<i128> {
    let value = row.at(key);
    if !truth(value) {
        return Some(0);
    }
    crate::interpretation::integer_or_zero(value)
        .ok()
        .and_then(|n| n.as_i64().map(i128::from))
}

/// One merged input or output of the transaction across its rows' graphs.
#[derive(Default)]
struct Merged {
    script: Option<String>,
    value: Option<i128>,
    conflict: bool,
}
impl Merged {
    fn add(&mut self, script: &Value, value: &Value) {
        if let Some(script) = script.as_str().filter(|s| !s.is_empty()) {
            let script = script.py_lower();
            match &self.script {
                Some(known) if *known != script => self.conflict = true,
                _ => self.script = Some(script),
            }
        }
        if let Some(value) = msat(value) {
            match self.value {
                Some(known) if known != value => self.conflict = true,
                _ => self.value = Some(value),
            }
        } else if !value.is_null() {
            self.conflict = true;
        }
    }
}

type Outputs = BTreeMap<i64, Merged>;

/// The outputs of every graph stated for `txid`, merged.
fn outputs_of(graphs: &[&Value]) -> Outputs {
    let mut outputs = Outputs::new();
    for graph in graphs {
        for output in graph["outputs"].as_array().into_iter().flatten() {
            if let Some(n) = output["n"].as_i64() {
                outputs
                    .entry(n)
                    .or_default()
                    .add(&output["script"], &output["value_sats"]);
            }
        }
    }
    outputs
}

/// Why a shared transaction is not judged; diagnostics only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unjudged {
    /// Not a shared transaction: no own input or no foreign input.
    NotShared,
    /// An own input's value is not known.
    OwnInputValueUnknown,
    /// The graphs disagree, an own output has no value, or a leg is owned by
    /// several wallets.
    Evidence,
    /// Incomplete or conflicting observations must also block row-local fallback.
    Hold(Vec<usize>, &'static str, Vec<String>),
    /// The book's rows do not state each wallet's net movement.
    RowMismatch,
}

/// Judge every shared transaction of the book: the transactions of rows
/// carrying a privacy boundary, keyed by txid.
pub(crate) fn judge<R: Row>(
    rows: &[R],
    snapshot: &Snapshot,
) -> Result<BTreeMap<String, Result<Shared, Unjudged>>, String> {
    judge_index(
        rows,
        snapshot.owned_index.as_ref(),
        snapshot.excluded_txids.as_deref().unwrap_or_default(),
        &snapshot.wallets,
    )
}

/// Derive the owner's legs. The caller separately checks current journal
/// decisions, including any user review and quarantine.
pub fn shared_transactions(
    rows: &[Value],
    owned_index: &Value,
    wallets: &[Value],
) -> Result<BTreeMap<String, Shared>, String> {
    Ok(judge_index(rows, Some(owned_index), &[], wallets)?
        .into_iter()
        .filter_map(|(id, result)| result.ok().map(|value| (id, value)))
        .collect())
}

/// A wallet participating in the transaction must state its own net below.
/// For other Bitcoin wallets, an absent row only has meaning after a sync
/// covering this event. Core normally omits outside prevouts entirely.
struct Coverage {
    wallet: String,
    network: String,
    address_list: bool,
    window: Option<std::ops::RangeInclusive<i64>>,
}

fn coverage(wallets: &[impl Fields]) -> Vec<Coverage> {
    wallets
        .iter()
        .filter_map(|wallet| {
            if !matches!(
                text(wallet.at("kind")).as_str(),
                "address" | "descriptor" | "xpub" | "silent-payment"
            ) {
                return None;
            }
            let config = codec::object(wallet.at("config_json"));
            let config_scope = super::ownership::normalized(&config["chain"], &config["network"]);
            if config_scope.0 != "bitcoin" {
                return None;
            }
            let through = crate::components::time::instant(wallet.at("observed_through"))
                .ok()
                .flatten();
            let start = crate::components::time::instant(wallet.at("observed_from"))
                .ok()
                .flatten();
            Some(Coverage {
                wallet: text(wallet.at("id")),
                address_list: wallet.at("kind") == "address",
                network: config_scope.1,
                window: start.zip(through).map(|(a, b)| a..=b),
            })
        })
        .collect()
}

fn judge_index<R: Row>(
    rows: &[R],
    owned_index: Option<&Value>,
    excluded: &[String],
    wallets: &[impl Fields],
) -> Result<BTreeMap<String, Result<Shared, Unjudged>>, String> {
    let mut result = BTreeMap::new();
    let index = Index(owned_index);
    if index.0.is_none() || !rows.iter().any(|row| boundary(row)) {
        return Ok(result);
    }
    // The book's rows by transaction, in the bitcoin BTC scope.
    let mut groups: BTreeMap<String, (PhysicalScope, Vec<usize>)> = BTreeMap::new();
    let mut wanted = BTreeSet::new();
    let mut unscoped = BTreeSet::new();
    let mut scoped = Vec::with_capacity(rows.len());
    for row in rows {
        let scope = row
            .onchain_scope()
            .filter(|scope| scope.0 == "bitcoin" && scope.3 == "BTC");
        if let Some(scope) = &scope {
            if boundary(row) {
                wanted.insert(scope.2.clone());
            }
        } else {
            // A sibling without physical scope cannot be reconciled against
            // the owned legs. Its absence from the group is not evidence
            // that the other wallets account for the entire transaction.
            unscoped.insert(text(row.at("external_id")).py_strip().py_lower());
        }
        scoped.push(scope);
    }
    for (at, scope) in scoped.iter().enumerate() {
        if let Some((chain, network, txid, _)) = scope {
            if wanted.contains(txid) {
                groups
                    .entry(txid.clone())
                    .or_insert_with(|| ((chain.clone(), network.clone()), Vec::new()))
                    .1
                    .push(at);
            }
        }
    }
    // Only current, same-network parent observations can supply a missing
    // script or value. Check them even when a child states both fields.
    let mut parents: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (at, scope) in scoped.iter().enumerate() {
        if let Some((_, network, txid, _)) = scope {
            parents
                .entry((network.as_str(), txid.as_str()))
                .or_default()
                .push(at);
        }
    }
    let mut parsed: BTreeMap<usize, Option<Value>> = BTreeMap::new();
    let mut graph = |at: usize| -> Result<Option<Value>, String> {
        if let Some(graph) = parsed.get(&at) {
            return Ok(graph.clone());
        }
        let graph = parse(rows[at].at("raw_json"))?;
        parsed.insert(at, graph.clone());
        Ok(graph)
    };
    let coverage = coverage(wallets);
    let excluded: BTreeSet<_> = excluded
        .iter()
        .map(|id| id.py_strip().py_lower())
        .filter(|id| !id.is_empty())
        .collect();
    for (txid, (scope, members)) in groups {
        if excluded.contains(&txid)
            || (!excluded.is_empty()
                && members.iter().any(|&i| {
                    excluded.contains(&text(rows[i].at("external_id")).py_strip().py_lower())
                }))
        {
            result.insert(
                txid,
                Err(Unjudged::Hold(
                    members,
                    "included_chain_observations",
                    Vec::new(),
                )),
            );
            continue;
        }
        if unscoped.contains(&txid)
            || members
                .iter()
                .any(|&at| scoped[at].as_ref().is_none_or(|s| s.1 != scope.1))
        {
            result.insert(txid, Err(Unjudged::Evidence));
            continue;
        }
        let mut graphs = Vec::new();
        for at in &members {
            if let Some(g) = graph(*at)? {
                graphs.push(g);
            }
        }
        if graphs.is_empty() {
            continue;
        }
        let judged = (|| -> Result<Result<Shared, Unjudged>, String> {
            let conflict = || {
                Ok(Err(Unjudged::Hold(
                    members.clone(),
                    "consistent_chain_observations",
                    Vec::new(),
                )))
            };
            if graphs.iter().any(|g| truth(&g["evidence_conflicts"])) {
                return conflict();
            }
            let mut inputs: BTreeMap<String, Merged> = BTreeMap::new();
            let mut anonymous = false;
            for g in &graphs {
                for input in g["inputs"].as_array().into_iter().flatten() {
                    let Some(outpoint) = input["outpoint"].as_str() else {
                        anonymous = true;
                        continue;
                    };
                    inputs
                        .entry(outpoint.to_owned())
                        .or_default()
                        .add(&input["script"], &input["value_sats"]);
                }
            }
            let refs: Vec<&Value> = graphs.iter().collect();
            let outputs = outputs_of(&refs);
            // Wallets can disagree on the availability of prevouts, but
            // the transaction itself has one set of inputs and outputs.
            if !anonymous
                && graphs.iter().any(|g| {
                    g["inputs"]
                        .as_array()
                        .is_none_or(|v| v.len() != inputs.len())
                        || g["outputs"]
                            .as_array()
                            .is_none_or(|v| v.len() != outputs.len())
                })
            {
                return conflict();
            }
            if outputs.keys().copied().ne(0..outputs.len() as i64) {
                return conflict();
            }
            if anonymous || inputs.is_empty() || outputs.is_empty() {
                return Ok(Err(Unjudged::Evidence));
            }
            if inputs.values().chain(outputs.values()).any(|m| m.conflict) {
                return conflict();
            }
            let mut own_inputs = Vec::new();
            let mut foreign = 0usize;
            let mut outside_scripts_known = true;
            let mut all_values = true;
            let mut total: i128 = 0;
            for (outpoint, merged) in &inputs {
                let (mut script, mut value) = (merged.script.clone(), merged.value);
                let Some((parent, vout)) = outpoint.split_once(':') else {
                    return Ok(Err(Unjudged::Evidence));
                };
                let Ok(vout) = vout.parse::<u32>() else {
                    return Ok(Err(Unjudged::Evidence));
                };
                if let Some(members) = parents.get(&(scope.1.as_str(), parent)) {
                    for &at in members {
                        if !crate::evidence::current_observation_of(&rows[at])
                            .map_err(|e| e.code.to_owned())?
                        {
                            continue;
                        }
                        let Some(g) = graph(at)? else { continue };
                        if truth(&g["evidence_conflicts"]) {
                            return conflict();
                        }
                        if let Some(output) = outputs_of(&[&g]).get(&i64::from(vout)) {
                            if output.conflict
                                || script
                                    .as_ref()
                                    .zip(output.script.as_ref())
                                    .is_some_and(|(a, b)| a != b)
                                || value.zip(output.value).is_some_and(|(a, b)| a != b)
                            {
                                return conflict();
                            }
                            script = script.or_else(|| output.script.clone());
                            value = value.or(output.value);
                        }
                    }
                }
                let mut owners =
                    index.input_owners(&json!({"outpoint": outpoint, "script": script}), &scope)?;
                owners.extend(index.script_owners(&json!(script), &scope)?);
                match value {
                    Some(v) => total += v,
                    None => all_values = false,
                }
                match owners.len() {
                    0 => {
                        foreign += 1;
                        outside_scripts_known &= script.as_ref().is_some_and(|s| !s.is_empty());
                    }
                    1 => {
                        let Some(msat) = value else {
                            return Ok(Err(Unjudged::OwnInputValueUnknown));
                        };
                        own_inputs.push(Leg {
                            outpoint: outpoint.clone(),
                            wallet: owners.into_iter().next().unwrap(),
                            msat,
                        });
                    }
                    _ => return Ok(Err(Unjudged::Evidence)),
                }
            }
            // A fully identified own spend without a receiving row belongs
            // to ordinary transfer derivation, including rowless sweeps.
            // Still check inbound candidates before any receipt fallback.
            if foreign == 0
                && !members
                    .iter()
                    .any(|&i| rows[i].at("direction") == "inbound")
            {
                return Ok(Err(Unjudged::NotShared));
            }
            // The address index includes the entire fixed list, even before
            // its scan birthday. A missing prevout cannot use this shortcut.
            // A descriptor's derived scripts are only a bounded sample.
            let mut missing: BTreeSet<String> = coverage
                .iter()
                .filter(|covered| {
                    foreign > 0
                        && covered.network == scope.1
                        && !members
                            .iter()
                            .any(|&i| rows[i].at("wallet_id") == &covered.wallet)
                        && members.iter().any(|&i| {
                            let row = &rows[i];
                            let time = if truth(row.at("confirmed_at")) {
                                row.at("confirmed_at")
                            } else {
                                row.at("occurred_at")
                            };
                            let event = crate::components::time::instant(time).ok().flatten();
                            !matches!((event, &covered.window), (Some(at), Some(range))
                            if at <= *range.end() && (at >= *range.start()
                                || (covered.address_list && outside_scripts_known)))
                        })
                })
                .map(|covered| covered.wallet.clone())
                .collect();
            if !missing.is_empty() {
                return Ok(Err(Unjudged::Hold(
                    members.clone(),
                    "complete_wallet_history",
                    missing.into_iter().collect(),
                )));
            }
            let mut own_outputs = Vec::new();
            for (n, merged) in &outputs {
                match &merged.value {
                    Some(v) => total -= v,
                    None => all_values = false,
                }
                let Some(script) = &merged.script else {
                    return Ok(Err(Unjudged::Evidence));
                };
                let owners = index.script_owners(&json!(script), &scope)?;
                match owners.len() {
                    0 => {}
                    1 => {
                        let Some(msat) = merged.value else {
                            return Ok(Err(Unjudged::Evidence));
                        };
                        own_outputs.push(Leg {
                            outpoint: format!("{txid}:{n}"),
                            wallet: owners.into_iter().next().unwrap(),
                            msat,
                        });
                    }
                    _ => return Ok(Err(Unjudged::Evidence)),
                }
            }
            if all_values && total < 0 {
                return conflict();
            }
            own_outputs.sort_by(|a, b| a.outpoint.cmp(&b.outpoint));
            let mut nets: BTreeMap<String, i128> = BTreeMap::new();
            for leg in &own_inputs {
                *nets.entry(leg.wallet.clone()).or_default() -= leg.msat;
            }
            for leg in &own_outputs {
                *nets.entry(leg.wallet.clone()).or_default() += leg.msat;
            }
            for (wallet, delta) in &nets {
                if *delta != 0 && !members.iter().any(|&i| rows[i].at("wallet_id") == wallet) {
                    missing.insert(wallet.clone());
                }
            }
            if !missing.is_empty() {
                return Ok(Err(Unjudged::Hold(
                    members.clone(),
                    "complete_wallet_history",
                    missing.into_iter().collect(),
                )));
            }
            if own_inputs.is_empty() || foreign == 0 {
                return Ok(Err(Unjudged::NotShared));
            }
            if !rows_state_nets(rows, &members, &nets)? {
                return Ok(Err(Unjudged::RowMismatch));
            }
            Ok(Ok(Shared {
                input_count: inputs.len(),
                output_count: outputs.len(),
                network: scope.1.clone(),
                inputs: own_inputs,
                outputs: own_outputs,
                total_fee_msat: all_values.then_some(total),
                nets,
                rows: members.clone(),
            }))
        })()?;
        result.insert(txid, judged);
    }
    Ok(result)
}

/// Whether the rows state each wallet's net exactly: a loss as one current
/// outbound observation of that amount (its fee inside it), a gain as one
/// current inbound observation of that amount, and no movement as no row or
/// one zero outbound row. A row of a wallet without own legs refuses.
fn rows_state_nets<R: Row>(
    rows: &[R],
    members: &[usize],
    nets: &BTreeMap<String, i128>,
) -> Result<bool, String> {
    let mut by_wallet: BTreeMap<String, Vec<&R>> = BTreeMap::new();
    for at in members {
        let row = &rows[*at];
        by_wallet
            .entry(codec::pystr(row.at("wallet_id")))
            .or_default()
            .push(row);
    }
    if by_wallet.keys().any(|wallet| !nets.contains_key(wallet)) {
        return Ok(false);
    }
    for (wallet, delta) in nets {
        let found = by_wallet.get(wallet).map(Vec::as_slice).unwrap_or(&[]);
        if found.is_empty() {
            if *delta != 0 {
                return Ok(false);
            }
            continue;
        }
        let [row] = found else {
            return Ok(false);
        };
        let current =
            crate::evidence::current_observation_of(*row).map_err(|e| e.code.to_owned())?;
        let direction = text(row.at("direction")).py_strip().py_lower();
        let (Some(amount), Some(fee)) = (row_msat(*row, "amount"), row_msat(*row, "fee")) else {
            return Ok(false);
        };
        let amounts = kassiber_pydecimal::RowAmounts::from_row(
            &direction,
            amount,
            fee,
            truth(row.at("amount_includes_fee")),
        );
        let stated = match direction.as_str() {
            "outbound" => amounts.wallet_delta,
            "inbound" if fee == 0 => amounts.wallet_delta,
            _ => return Ok(false),
        };
        if !current || stated != *delta || (*delta == 0 && (amount != 0 || fee != 0)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The ids of rows a judged shared transaction proves move nothing: a zero
/// outbound row of a wallet whose own inputs and outputs in it cancel (a
/// free remix). They are not economic events.
pub(crate) fn zero_rows<R: Row>(
    rows: &[R],
    snapshot: &Snapshot,
) -> Result<BTreeSet<String>, String> {
    let mut ids = BTreeSet::new();
    let mut judged = judge(rows, snapshot)?;
    for (id, round) in crate::interpretation::wasabi::rounds(snapshot) {
        judged.entry(id).or_insert(Ok(round));
    }
    for judged in judged.into_values() {
        let Ok(shared) = judged else {
            continue;
        };
        for at in &shared.rows {
            let row = &rows[*at];
            let wallet = codec::pystr(row.at("wallet_id"));
            if shared.nets.get(&wallet) == Some(&0) {
                ids.insert(text(row.at("id")));
            }
        }
    }
    Ok(ids)
}
