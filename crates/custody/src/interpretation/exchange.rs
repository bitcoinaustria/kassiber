//! Exact exchange movements by txid, booked without review:
//! - a platform withdrawal row naming the txid of owned receipts, whose owned
//!   outputs (in one wallet or split across several) add up to exactly its
//!   amount;
//! - an owned wallet's send naming the txid of a platform deposit row that
//!   credits exactly everything the send moved out of the book.
//!
//! Each same-txid candidate is promoted only with a proof bound to both
//! quantities and the matched outputs; the pair compiler revalidates it. A
//! candidate whose outputs contradict the address the platform row names
//! (`destination`) is not promoted and keeps its hold.
use super::{anchor, claims::principal, destination, pairs::source_name, Context};
use crate::{
    codec::{self, text, truth},
    fields::{Fields, Row},
    graph::{
        ownership::{Index, PhysicalScope, TransferScope},
        stored as py,
    },
    python_text::PythonText,
    snapshot::Snapshot,
};
use kassiber_pyjson::{BigInt, Value as Py};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SOURCE: &str = "exchange_txid_exact";

/// One matched output: its index in the transaction, its value in msat and
/// the script it pays (held to the address a platform row names).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Output {
    vout: String,
    pub(super) amount_msat: i128,
    #[serde(skip)]
    pub(super) script: String,
}

/// The outputs' indexes, comma-separated in their order.
pub(super) fn vouts(outputs: &[Output]) -> String {
    let vouts: Vec<&str> = outputs.iter().map(|o| o.vout.as_str()).collect();
    vouts.join(",")
}

pub(super) fn pair_id(txid: &str, outputs: &[Output]) -> String {
    format!("exchange-txid:{txid}:{}", vouts(outputs))
}

/// Whether the row is a custodial platform's (`platforms::KINDS`). Kraken's
/// rows name a txid only once its funding status confirmed their amount and
/// fee, Binance's only for an on-chain BTC row (`evidence::scope`); a row that
/// turns out gross fails the exact-amount checks and is held.
fn platform_kind(row: &Value) -> bool {
    super::platforms::is_platform_row(row)
}

/// Whether the platform row may move to or from the owner's wallet at all:
/// a movement kind (never a trade, fee or reward) whose typed data does not
/// say it stayed off chain (Lightning, an internal platform transfer), and
/// not a Coinbase movement an earlier build stored wrongly
/// (`amount_time::coinbase_repair`: it never links until a re-sync or an
/// exclusion). The same gates as the amount-and-time rule's.
fn linkable(row: &Value) -> bool {
    platform_kind(row)
        && super::platforms::movement(&row["kind"])
        && !super::amount_time::off_chain(row)
        && super::amount_time::coinbase_repair(row).is_empty()
}

/// The same Bitcoin event in two wallets, one graphless platform row and one
/// observed wallet row.
fn same_event(source: &Value, target: &Value) -> bool {
    truth(&source["authoritative_chain_observation"])
        != truth(&target["authoritative_chain_observation"])
        && source["direction"] == "outbound"
        && target["direction"] == "inbound"
        && source["event_key"] == target["event_key"]
        && source["event_key"]["native_namespace"] == "chain"
        && source["event_key"]["chain"] == "bitcoin"
        && source["asset"] == target["asset"]
        && source["wallet_id"] != target["wallet_id"]
}

/// A platform's graphless withdrawal row and one observed owned receipt;
/// in a split payout the receipt is only part of the row.
pub(super) fn withdrawal_shape(source: &Value, target: &Value) -> bool {
    !truth(&source["authoritative_chain_observation"])
        && same_event(source, target)
        && principal(source) > 0
        && principal(target) > 0
}

/// A platform's graphless withdrawal row and the observed owned receipt of
/// all of it.
pub(super) fn shape(source: &Value, target: &Value) -> bool {
    withdrawal_shape(source, target) && principal(source) == principal(target)
}

/// An observed owned send and the platform's graphless deposit row crediting
/// all of it, without a fee of its own.
pub(super) fn deposit_shape(source: &Value, target: &Value) -> bool {
    truth(&source["authoritative_chain_observation"])
        && same_event(source, target)
        && principal(source) > 0
        && principal(source) == principal(target)
        && target["fee_msat"].as_i64() == Some(0)
}

/// Which automatic txid-exact producer created a bound proof.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum ProofSource {
    #[default]
    Exchange,
    Bark,
    /// A platform row without a usable txid, matched by amount and time.
    AmountTime,
    /// A platform row and a recorded counterpart: a file-imported own-wallet
    /// row or another platform's row (`counterpart`). It has no outputs.
    Recorded,
    /// A BTCPay on-chain wallet source's row and an owned observed row of
    /// the same transaction (`btcpay_chain`).
    BtcpayChain,
}

/// Which way the platform's coins moved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Direction {
    #[default]
    Withdrawal,
    Deposit,
}

/// A platform withdrawal (or Bark on-chain send) bound to the owned outputs
/// it paid into the receiving wallet, or an owned send bound to the outputs
/// it paid to the platform.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct ExchangeTxidProof {
    #[serde(default)]
    source: ProofSource,
    #[serde(default)]
    direction: Direction,
    source_quantity_hash: String,
    target_quantity_hash: String,
    txid: String,
    /// This leg's outputs, adding up to its receipt (or deposit).
    outputs: Vec<Output>,
    /// The source's whole principal; a split payout's legs add up to it.
    total_msat: i128,
    /// The fee a fee-inclusive withdrawal row left of its amount (amount and
    /// time only): the legs and it add up to the total.
    #[serde(default)]
    fee_msat: i128,
}
impl ExchangeTxidProof {
    /// A Bark on-chain send bound to the owned outputs it paid one receiving
    /// wallet (one leg of a split send), or an owned send bound to the
    /// outputs it paid the Bark wallet's on-chain receive.
    pub(super) fn bark(
        direction: Direction,
        source: &Value,
        target: &Value,
        txid: String,
        outputs: Vec<Output>,
    ) -> Self {
        Self {
            source: ProofSource::Bark,
            direction,
            source_quantity_hash: codec::text(&source["quantity_hash"]),
            target_quantity_hash: codec::text(&target["quantity_hash"]),
            txid,
            outputs,
            total_msat: principal(source),
            fee_msat: 0,
        }
    }
    /// A unique amount-and-time match bound to the observed side's outputs
    /// (one leg of a split payout), with the fee a fee-inclusive withdrawal
    /// left.
    pub(super) fn amount_time(
        direction: Direction,
        source: &Value,
        target: &Value,
        txid: String,
        outputs: Vec<Output>,
        fee_msat: i128,
    ) -> Self {
        Self {
            source: ProofSource::AmountTime,
            direction,
            source_quantity_hash: codec::text(&source["quantity_hash"]),
            target_quantity_hash: codec::text(&target["quantity_hash"]),
            txid,
            outputs,
            total_msat: principal(source),
            fee_msat,
        }
    }
    /// A BTCPay wallet-source row bound to the owned outputs one leg moved
    /// (a send's receipt, or an owned send's outputs to BTCPay) and the
    /// miner fee a send of unknown fee left of its gross.
    pub(super) fn btcpay(
        direction: Direction,
        source: &Value,
        target: &Value,
        txid: String,
        outputs: Vec<Output>,
        fee_msat: i128,
    ) -> Self {
        Self {
            source: ProofSource::BtcpayChain,
            direction,
            source_quantity_hash: codec::text(&source["quantity_hash"]),
            target_quantity_hash: codec::text(&target["quantity_hash"]),
            txid,
            outputs,
            total_msat: principal(source),
            fee_msat,
        }
    }
    /// A platform row and its recorded counterpart (`counterpart`), bound
    /// to both quantities and the txid they share or the counterpart names
    /// (empty for two platform rows naming none).
    pub(super) fn recorded(source: &Value, target: &Value, txid: String) -> Self {
        Self {
            source: ProofSource::Recorded,
            direction: Direction::Withdrawal,
            source_quantity_hash: codec::text(&source["quantity_hash"]),
            target_quantity_hash: codec::text(&target["quantity_hash"]),
            txid,
            outputs: Vec::new(),
            total_msat: principal(source),
            fee_msat: 0,
        }
    }
    /// What the proof's legs paid: its outputs, or a recorded move's whole
    /// principal.
    fn paid(&self) -> i128 {
        if self.source == ProofSource::Recorded {
            self.total_msat
        } else {
            self.outputs.iter().map(|o| o.amount_msat).sum()
        }
    }
    pub(super) fn validates_for(
        &self,
        expected: ProofSource,
        pair: &Value,
        source: &Value,
        target: &Value,
    ) -> bool {
        if self.source != expected {
            return false;
        }
        if self.source == ProofSource::Recorded {
            return self.outputs.is_empty()
                && self.fee_msat == 0
                && source["quantity_hash"] == self.source_quantity_hash
                && target["quantity_hash"] == self.target_quantity_hash
                && principal(source) == self.total_msat
                && super::counterpart::shape(pair, source, target)
                && pair["pair_id"]
                    == super::counterpart::pair_id(
                        &super::anchor(&pair["out"]),
                        &super::anchor(&pair["in"]),
                    );
        }
        if self.outputs.is_empty() {
            return false;
        }
        let expected_pair_id = match self.source {
            ProofSource::Exchange => pair_id(&self.txid, &self.outputs),
            ProofSource::Bark => {
                // The Bark row's principal is exactly what moved on chain.
                let bark = match self.direction {
                    Direction::Withdrawal => source,
                    Direction::Deposit => target,
                };
                if truth(&bark["amount_includes_fee"]) || self.fee_msat != 0 {
                    return false;
                }
                super::bark::pair_id(&self.txid, &self.outputs)
            }
            ProofSource::Recorded => return false,
            ProofSource::BtcpayChain => super::btcpay_chain::pair_id(&self.txid, &self.outputs),
            ProofSource::AmountTime => {
                let platform = match self.direction {
                    Direction::Withdrawal => &pair["out"],
                    Direction::Deposit => &pair["in"],
                };
                super::amount_time::pair_id(&super::anchor(platform), &self.txid, &self.outputs)
            }
        };
        let paid: i128 = self.outputs.iter().map(|o| o.amount_msat).sum();
        let shaped = match self.direction {
            // A send of unknown fee books the miner fee its graph proves on
            // the one leg that claims it (`out_amount_msat`).
            Direction::Withdrawal if self.source == ProofSource::BtcpayChain => {
                withdrawal_shape(source, target)
                    && principal(target) == paid
                    && principal(source) == self.total_msat
                    && self.fee_msat >= 0
                    && paid + self.fee_msat <= self.total_msat
                    && (self.fee_msat == 0
                        || (source["amount_includes_fee"] == true
                            && source["fee_msat"].as_i64() == Some(0)))
                    && match &pair["out_amount_msat"] {
                        Value::Null => true,
                        claimed => {
                            self.fee_msat > 0
                                && claimed.as_i64().map(i128::from) == Some(paid + self.fee_msat)
                        }
                    }
            }
            Direction::Deposit if self.source == ProofSource::BtcpayChain => {
                self.fee_msat == 0
                    && deposit_shape(source, target)
                    && principal(source) == paid
                    && paid == self.total_msat
            }
            _ if self.source == ProofSource::AmountTime => {
                super::amount_time::shape(pair, source, target, self.direction, self.fee_msat)
                    && match self.direction {
                        // One receipt, or one leg of a split payout; the
                        // group check adds the legs and the fee up.
                        Direction::Withdrawal => {
                            principal(target) == paid
                                && principal(source) == self.total_msat
                                && paid + self.fee_msat <= self.total_msat
                        }
                        Direction::Deposit => {
                            self.fee_msat == 0
                                && principal(source) == paid
                                && paid == self.total_msat
                        }
                    }
            }
            Direction::Withdrawal => {
                withdrawal_shape(source, target)
                    && principal(target) == paid
                    && principal(source) == self.total_msat
                    && paid <= self.total_msat
            }
            Direction::Deposit => {
                deposit_shape(source, target)
                    && principal(source) == paid
                    && paid == self.total_msat
            }
        };
        source["quantity_hash"] == self.source_quantity_hash
            && target["quantity_hash"] == self.target_quantity_hash
            && shaped
            && pair["pair_id"] == expected_pair_id
    }
}

pub(super) type Proofs = BTreeMap<(String, String), ExchangeTxidProof>;

/// The sources whose bound proofs disagree as a group. Every proof of one
/// source must name the same producer, direction, txid, source quantity and
/// total; their outputs must be distinct and add up to exactly that total.
/// A proof can pass alone (two 300,000 sat legs against a 500,000 sat row)
/// while the group cannot, so the pair compiler books none of its legs.
pub(super) fn inconsistent_sources(proofs: &Proofs) -> BTreeSet<String> {
    let mut groups: BTreeMap<&str, Vec<&ExchangeTxidProof>> = BTreeMap::new();
    for ((out_id, _), proof) in proofs {
        groups.entry(out_id.as_str()).or_default().push(proof);
    }
    groups
        .into_iter()
        .filter(|(_, group)| {
            let first = group[0];
            let mut vouts: BTreeSet<&str> = BTreeSet::new();
            let agree = group.iter().all(|proof| {
                proof.source == first.source
                    && proof.direction == first.direction
                    && proof.txid == first.txid
                    && proof.source_quantity_hash == first.source_quantity_hash
                    && proof.total_msat == first.total_msat
                    && proof.fee_msat == first.fee_msat
                    && proof.outputs.iter().all(|o| vouts.insert(o.vout.as_str()))
            });
            let paid: i128 = group.iter().map(|proof| proof.paid()).sum();
            !agree || paid + first.fee_msat != first.total_msat
        })
        .map(|(out_id, _)| out_id.to_owned())
        .collect()
}

fn valid_script_hex(value: &Py) -> bool {
    let Py::Str(raw) = value else {
        return false;
    };
    let Some(text) = raw.as_str() else {
        return false;
    };
    let trimmed = text.py_strip();
    !trimmed.is_empty()
        && trimmed.len().is_multiple_of(2)
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

fn exact_nonneg_sats(value: &Py) -> bool {
    matches!(value, Py::Int(n) if *n >= BigInt::from(0))
}

/// Reject raw leg payloads where `stored::parse` silently dropped non-dict
/// elements or truncated a fractional `value_sats` into an integer. A float
/// `value_sats` counts only as an exact copy of the entry's integer `value`
/// (the compatibility Electrum graph keeps the decoder's float beside the
/// normalized integer), so the amount is always that integer.
fn valid_raw_legs(raw_json: &Value, expected_inputs: usize, expected_outputs: usize) -> bool {
    let raw = py::object(raw_json);
    let payload = [py::get(&raw, "ownership_graph"), py::get(&raw, "tx"), &raw]
        .into_iter()
        .find(|candidate| {
            matches!(
                (py::get(candidate, "vin"), py::get(candidate, "vout")),
                (Py::List(_), Py::List(_))
            )
        });
    let Some(payload) = payload else {
        return true;
    };
    let (Py::List(vin), Py::List(vout)) = (py::get(payload, "vin"), py::get(payload, "vout"))
    else {
        return false;
    };
    if vin.len() != expected_inputs || vout.len() != expected_outputs {
        return false;
    }
    let integer_sats_field = |entry: &Py| -> bool {
        match py::get(entry, "value_sats") {
            Py::Null => true,
            Py::Int(n) => *n >= BigInt::from(0),
            Py::Str(s) => s.as_str().is_some_and(|text| {
                let trimmed = text.py_strip();
                !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit())
            }),
            Py::Float(sats) => match py::get(entry, "value") {
                Py::Int(exact) => {
                    *exact >= BigInt::from(0)
                        && *exact < BigInt::from(1_i64 << 53)
                        && exact.to_string().parse::<f64>() == Ok(*sats)
                }
                _ => false,
            },
            _ => false,
        }
    };
    vin.iter().all(|entry| {
        matches!(entry, Py::Dict(_)) && {
            let prevout = py::get(entry, "prevout");
            matches!(prevout, Py::Dict(_))
                && integer_sats_field(prevout)
                && integer_sats_field(entry)
        }
    }) && vout
        .iter()
        .all(|entry| matches!(entry, Py::Dict(_)) && integer_sats_field(entry))
}

/// A transaction's legs with their owners in the book's network.
struct Legs {
    /// The book wallets owning each input.
    inputs: Vec<BTreeSet<String>>,
    /// Each input's previous output script.
    spent: Vec<String>,
    /// Each output (`None` without an integer index) and the book wallets
    /// owning it.
    outputs: Vec<(Option<Output>, BTreeSet<String>)>,
    /// The miner fee in msat: the inputs' value less the outputs'.
    fee_msat: Option<i128>,
}

/// The row's graph, or `None` when it is not complete and fully valued:
/// non-empty inputs and outputs, every leg with a valid script and an exact
/// satoshi value, no evidence conflicts, and the scope's txid: the graph's
/// own, or, for a graph stored without one (compatibility Electrum verifies
/// the fetched bytes against the txid it asked for), the row's typed txid.
fn legs(row: &Value, scope: &TransferScope, index: Index<'_>) -> Result<Option<Legs>, String> {
    if index.0.is_none() {
        return Ok(None);
    }
    let Some(graph) = py::parse(&row["raw_json"])? else {
        return Ok(None);
    };
    let outputs = py::list(py::get(&graph, "outputs"));
    if outputs
        .iter()
        .any(|output| !matches!(py::get(output, "value_sats"), Py::Int(_)))
        || py::truth(py::get(&graph, "evidence_conflicts"))
    {
        return Ok(None);
    }
    let named = if py::truth(py::get(&graph, "txid")) {
        super::recorded::canonical_hash(&py::project(py::get(&graph, "txid")))
    } else if row["external_id_kind"] == "txid" {
        super::recorded::canonical_hash(&row["external_id"])
    } else {
        None
    };
    if named.as_deref() != Some(scope.2.as_str()) {
        return Ok(None);
    }
    let inputs = py::list(py::get(&graph, "inputs"));
    if inputs.is_empty()
        || outputs.is_empty()
        || !valid_raw_legs(&row["raw_json"], inputs.len(), outputs.len())
        || inputs.iter().any(|entry| {
            !valid_script_hex(py::get(entry, "script"))
                || !exact_nonneg_sats(py::get(entry, "value_sats"))
        })
        || outputs.iter().any(|output| {
            !valid_script_hex(py::get(output, "script"))
                || !exact_nonneg_sats(py::get(output, "value_sats"))
        })
    {
        return Ok(None);
    }
    let sats = |entry: &Py| match py::get(entry, "value_sats") {
        Py::Int(value) => value.to_string().parse::<i128>().ok(),
        _ => None,
    };
    let fee_msat = inputs
        .iter()
        .map(sats)
        .sum::<Option<i128>>()
        .zip(outputs.iter().map(sats).sum::<Option<i128>>())
        .and_then(|(paid_in, paid_out)| (paid_in >= paid_out).then(|| (paid_in - paid_out) * 1000));
    let physical: PhysicalScope = (scope.0.clone(), scope.1.clone());
    let mut owned_inputs = Vec::with_capacity(inputs.len());
    let mut spent = Vec::with_capacity(inputs.len());
    for entry in inputs {
        owned_inputs.push(index.input_owners(&py::project(entry), &physical)?);
        spent.push(
            text(&py::project(py::get(entry, "script")))
                .py_strip()
                .py_lower(),
        );
    }
    let mut legs = Vec::with_capacity(outputs.len());
    for output in outputs {
        let script = py::project(py::get(output, "script"));
        let owners = index.script_owners(&script, &physical)?;
        let script = text(&script).py_strip().py_lower();
        let leg = match (py::get(output, "value_sats"), py::get(output, "n")) {
            (Py::Int(value), Py::Int(vout)) => (value.clone() * BigInt::from(1000))
                .to_string()
                .parse()
                .ok()
                .map(|amount_msat| Output {
                    vout: vout.to_string(),
                    amount_msat,
                    script,
                }),
            _ => None,
        };
        legs.push((leg, owners));
    }
    Ok(Some(Legs {
        inputs: owned_inputs,
        spent,
        outputs: legs,
        fee_msat,
    }))
}

/// The miner fee of the row's complete, fully valued graph in msat (the
/// inputs' value less the outputs'), or `None` when the graph is not
/// exact.
pub(super) fn graph_fee(
    row: &Value,
    scope: &TransferScope,
    index: Index<'_>,
) -> Result<Option<i128>, String> {
    Ok(legs(row, scope, index)?.and_then(|legs| legs.fee_msat))
}

/// A platform payout's owned outputs and their one owner each, or `None`
/// when the receipt's graph is not exact: no input owned by the book, at
/// least one owned output, and no output owned by two wallets.
fn payout_outputs(
    row: &Value,
    scope: &TransferScope,
    index: Index<'_>,
) -> Result<Option<Vec<(Output, String)>>, String> {
    let Some(legs) = legs(row, scope, index)? else {
        return Ok(None);
    };
    if legs.inputs.iter().any(|owners| !owners.is_empty()) {
        return Ok(None);
    }
    let mut owned = Vec::new();
    for (output, owners) in legs.outputs {
        if owners.is_empty() {
            continue;
        }
        let (Some(output), 1) = (output, owners.len()) else {
            return Ok(None);
        };
        owned.push((output, owners.into_iter().next().expect("one owner")));
    }
    Ok((!owned.is_empty()).then_some(owned))
}

/// The receipt's owned outputs, or `None` unless they are all the receiving
/// wallet's alone and add up to exactly the receipt.
pub(super) fn receipt_outputs(
    row: &Value,
    target: &Value,
    scope: &TransferScope,
    index: Index<'_>,
) -> Result<Option<Vec<Output>>, String> {
    let Some(owned) = payout_outputs(row, scope, index)? else {
        return Ok(None);
    };
    let wallet = text(&target["wallet_id"]);
    if owned.iter().any(|(_, owner)| *owner != wallet) {
        return Ok(None);
    }
    let outputs: Vec<Output> = owned.into_iter().map(|(output, _)| output).collect();
    let paid: i128 = outputs.iter().map(|o| o.amount_msat).sum();
    Ok((paid == principal(target)).then_some(outputs))
}

/// A deposit's send: the outputs it paid the platform and the scripts it
/// spent.
pub(super) type Deposit = (Vec<Output>, Vec<String>);

/// Whether the transaction pays `script` exactly `amount_msat` in an output
/// the book does not own while also paying the book: the payout a platform
/// row names went to someone else, so an equal owned receipt in the same
/// batch is not its counterpart. A receipt the book owns no output of
/// proves nothing and keeps its hold.
fn pays_foreign(
    row: &Value,
    scope: &TransferScope,
    index: Index<'_>,
    script: &str,
    amount_msat: i128,
) -> Result<bool, String> {
    let Some(legs) = legs(row, scope, index)? else {
        return Ok(false);
    };
    let owned = legs.outputs.iter().any(|(_, owners)| !owners.is_empty());
    Ok(owned
        && legs.outputs.iter().any(|(output, owners)| {
            owners.is_empty()
                && output
                    .as_ref()
                    .is_some_and(|o| o.script == script && o.amount_msat == amount_msat)
        }))
}

/// The send's outputs to the platform and the scripts it spent, or `None`
/// unless every input is the sending wallet's alone, every owned output is
/// its change, and the other outputs add up to exactly the send.
pub(super) fn deposit_outputs(
    row: &Value,
    source: &Value,
    scope: &TransferScope,
    index: Index<'_>,
) -> Result<Option<Deposit>, String> {
    let Some(legs) = legs(row, scope, index)? else {
        return Ok(None);
    };
    let wallet = BTreeSet::from([text(&source["wallet_id"])]);
    if legs.inputs.iter().any(|owners| *owners != wallet) {
        return Ok(None);
    }
    let mut paid = Vec::new();
    for (output, owners) in legs.outputs {
        if owners.is_empty() {
            let Some(output) = output else {
                return Ok(None);
            };
            paid.push(output);
        } else if owners != wallet {
            return Ok(None);
        }
    }
    let total: i128 = paid.iter().map(|o| o.amount_msat).sum();
    Ok((!paid.is_empty() && total == principal(source)).then_some((paid, legs.spent)))
}

/// The owned outputs of one transaction's payout split across several
/// receipts (row, observation), one list per receipt in their order, or
/// `None` unless every receipt shows the same owned outputs with one owner
/// each and no owned input, the owners are exactly the receipts' wallets
/// (each once), and each receipt is exactly its own wallet's outputs.
pub(super) fn split_outputs(
    receipts: &[(&Value, &Value)],
    scope: &TransferScope,
    index: Index<'_>,
) -> Result<Option<Vec<Vec<Output>>>, String> {
    let wallets: BTreeSet<String> = receipts
        .iter()
        .map(|(_, target)| text(&target["wallet_id"]))
        .collect();
    if receipts.len() < 2 || wallets.len() != receipts.len() {
        return Ok(None);
    }
    // Every receipt carries the same transaction; each must show the same
    // owned outputs.
    let mut owned = None;
    for (row, _) in receipts {
        let found = payout_outputs(row, scope, index)?;
        if found.is_none() || (owned.is_some() && owned != found) {
            return Ok(None);
        }
        owned = found;
    }
    let owned = owned.expect("two or more receipts");
    let owners: BTreeSet<String> = owned.iter().map(|(_, owner)| owner.clone()).collect();
    if owners != wallets {
        return Ok(None);
    }
    let mut legs = Vec::with_capacity(receipts.len());
    for (_, target) in receipts {
        let wallet = text(&target["wallet_id"]);
        let outputs: Vec<Output> = owned
            .iter()
            .filter(|(_, owner)| *owner == wallet)
            .map(|(output, _)| output.clone())
            .collect();
        if outputs.iter().map(|o| o.amount_msat).sum::<i128>() != principal(*target) {
            return Ok(None);
        }
        legs.push(outputs);
    }
    Ok(Some(legs))
}

/// Whether any row is a platform row that could name a split payout.
fn has_platform_rows(snapshot: &Snapshot) -> bool {
    snapshot
        .transactions
        .iter()
        .any(super::platforms::is_platform_row)
}

/// Whether the promotion step has anything to look at.
pub(super) fn applies(pairs: &[Value], snapshot: &Snapshot) -> bool {
    !pairs.is_empty() || has_platform_rows(snapshot)
}

/// One graphless send split across two or more observed receipts of its
/// txid: its row and the receipts' rows with the outputs each received.
pub(super) struct Split {
    pub(super) scope: TransferScope,
    pub(super) out_id: String,
    pub(super) out: Value,
    /// (receipt id, receipt row, its outputs) per receiving wallet.
    pub(super) legs: Vec<(String, Value, Vec<Output>)>,
}

/// Same-txid groups of one graphless outbound row `candidate` selects and two
/// or more observed receipts, in different wallets: each receipt is one leg
/// of the send when `sender` admits the row (with its observation), no leg
/// is dismissed, every owned output has one owner, the owners are exactly the
/// receiving wallets, each receipt is exactly its own outputs, and all of
/// them add up to exactly the sent principal.
pub(super) fn splits(
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
    index: Index<'_>,
    candidate: impl Fn(&crate::snapshot::Record) -> bool,
    sender: impl Fn(&str, &Value, &Value) -> Result<bool, String>,
) -> Result<Vec<Split>, String> {
    let rows = &snapshot.transactions;
    let sender_scopes: BTreeSet<_> = rows
        .iter()
        .filter(|row| row.at("direction") == "outbound" && candidate(row))
        .filter_map(|row| row.onchain_scope())
        .collect();
    if sender_scopes.is_empty() {
        return Ok(Vec::new());
    }
    let mut groups: Vec<(_, Vec<&crate::snapshot::Record>)> = Vec::new();
    let mut grouped = crate::fxhash::HashMap::default();
    for row in rows {
        if let Some(scope) = row.onchain_scope().filter(|s| sender_scopes.contains(s)) {
            crate::codec::push_grouped(&mut groups, &mut grouped, scope, row);
        }
    }
    let mut splits = Vec::new();
    'groups: for (scope, group) in groups {
        if group.len() < 3
            || group
                .iter()
                .any(|row| super::holds::invalid_transfer_identity(*row))
        {
            continue;
        }
        let mut platform = None;
        let mut receipts = Vec::new();
        for &row in &group {
            let id = anchor(row);
            let Some(observation) = context.observations.get(&id) else {
                continue 'groups;
            };
            if context.excluded.contains(&id) {
                continue 'groups;
            }
            if truth(&observation["authoritative_chain_observation"]) {
                if observation["direction"] != "inbound" {
                    continue 'groups;
                }
                receipts.push((id, row, observation));
            } else if platform.is_some() {
                continue 'groups;
            } else {
                platform = Some((id, row, observation));
            }
        }
        let Some((out_id, out_row, source)) = platform else {
            continue;
        };
        let out = out_row.json().into_owned();
        if !sender(&out_id, &out, source)?
            || receipts.iter().any(|(in_id, _, target)| {
                dismissed.contains(&(out_id.clone(), in_id.clone()))
                    || !withdrawal_shape(source, target)
            })
        {
            continue;
        }
        let jsons: Vec<_> = receipts.iter().map(|(_, row, _)| row.json()).collect();
        let pairs_of: Vec<(&Value, &Value)> = jsons
            .iter()
            .zip(&receipts)
            .map(|(json, (_, _, target))| (&**json, &***target))
            .collect();
        let Some(split) = split_outputs(&pairs_of, &scope, index)? else {
            continue;
        };
        if split.iter().flatten().map(|o| o.amount_msat).sum::<i128>() != principal(source) {
            continue;
        }
        let legs = receipts
            .iter()
            .zip(split)
            .map(|((in_id, row, _), outputs)| (in_id.clone(), row.json().into_owned(), outputs))
            .collect();
        splits.push(Split {
            scope,
            out_id,
            out,
            legs,
        });
    }
    Ok(splits)
}

/// One platform withdrawal row and two or more observed receipts sharing its
/// txid, in different wallets: each receipt becomes one leg of the payout
/// (`splits`) when the row may link and the outputs pay the address it names.
fn split_payouts(
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
    index: Index<'_>,
    proofs: &mut Proofs,
) -> Result<Vec<Value>, String> {
    // A row whose amount includes its fee never formed the fan-out that
    // held such a payout before; it stays as it was.
    let found = splits(
        context,
        snapshot,
        dismissed,
        index,
        super::platforms::is_platform_row,
        |_, out, source| Ok(linkable(out) && source["amount_includes_fee"] != true),
    )?;
    let mut pairs = Vec::new();
    for split in found {
        let all: Vec<Output> = split
            .legs
            .iter()
            .flat_map(|(_, _, outputs)| outputs.iter().cloned())
            .collect();
        if !destination::pays(&destination::named(&split.out, &split.scope.1, true), &all) {
            continue;
        }
        let source = &context.observations[&split.out_id];
        for (in_id, row, outputs) in split.legs {
            let target = &context.observations[&in_id];
            let id = pair_id(&split.scope.2, &outputs);
            proofs.insert(
                (split.out_id.clone(), in_id),
                ExchangeTxidProof {
                    source: ProofSource::Exchange,
                    direction: Direction::Withdrawal,
                    source_quantity_hash: codec::text(&source["quantity_hash"]),
                    target_quantity_hash: codec::text(&target["quantity_hash"]),
                    txid: split.scope.2.clone(),
                    outputs,
                    total_msat: principal(source),
                    fee_msat: 0,
                },
            );
            pairs.push(json!({
                "out": split.out,
                "in": row,
                "source": SOURCE,
                "pair_id": id,
                "group_id": format!("exchange-txid:{}", split.scope.2),
            }));
        }
    }
    Ok(pairs)
}

/// Same-txid groups of graphless platform rows and observed owned rows of the
/// other direction that neither a row match nor an exact move covers: a
/// split payout or a deposit whose amounts do not add up. Each gets one
/// row-matched pair per (platform, observed) combination, so the pair
/// compiler holds its platform rows with the report-blocking authority
/// conflict instead of booking them as disposals or receipts. Where the
/// recorded fan-out forms, it supersedes these pairs as before.
fn inexact_groups(context: &Context, snapshot: &Snapshot, paired: &BTreeSet<String>) -> Vec<Value> {
    let rows = &snapshot.transactions;
    let platform_scopes: BTreeSet<_> = rows
        .iter()
        .filter(|row| super::platforms::is_platform_row(*row))
        .filter_map(|row| row.onchain_scope())
        .collect();
    if platform_scopes.is_empty() {
        return Vec::new();
    }
    let mut groups: Vec<(_, Vec<&crate::snapshot::Record>)> = Vec::new();
    let mut grouped = crate::fxhash::HashMap::default();
    for row in rows {
        if let Some(scope) = row.onchain_scope().filter(|s| platform_scopes.contains(s)) {
            crate::codec::push_grouped(&mut groups, &mut grouped, scope, row);
        }
    }
    let mut pairs = Vec::new();
    'groups: for (scope, group) in groups {
        if group.len() < 3
            || group
                .iter()
                .any(|row| super::holds::invalid_transfer_identity(*row))
        {
            continue;
        }
        let mut platform = Vec::new();
        let mut observed = Vec::new();
        for &row in &group {
            let id = anchor(row);
            let Some(observation) = context.observations.get(&id) else {
                continue 'groups;
            };
            if paired.contains(&id) || context.excluded.contains(&id) {
                continue 'groups;
            }
            if truth(&observation["authoritative_chain_observation"]) {
                observed.push((row, observation));
            } else if platform_kind(&row.json()) {
                platform.push((row, observation));
            } else {
                continue 'groups;
            }
        }
        let mut legs = Vec::new();
        for (platform_row, platform_side) in &platform {
            for (observed_row, observed_side) in &observed {
                let (out, source, incoming, target) = if platform_side["direction"] == "outbound" {
                    (platform_row, *platform_side, observed_row, *observed_side)
                } else {
                    (observed_row, *observed_side, platform_row, *platform_side)
                };
                if !same_event(source, target) || principal(source) <= 0 || principal(target) <= 0 {
                    continue 'groups;
                }
                legs.push(json!({
                    "out": out.json(),
                    "in": incoming.json(),
                    "source": "row_matched",
                    "group_id": format!("exchange-txid-held:{}", scope.2),
                }));
            }
        }
        // One sender: a platform withdrawal to observed receipts, or an
        // observed send to platform deposits.
        let senders = group
            .iter()
            .filter(|row| row.at("direction") == "outbound")
            .count();
        if senders == 1 && !platform.is_empty() && !observed.is_empty() {
            pairs.extend(legs);
        }
    }
    pairs
}

/// Promote exact platform withdrawals and deposits among the same-txid
/// candidates, and add exact split payouts. Anything less exact keeps its
/// row-matched label (or its fan-out), and with it the authority-conflict
/// hold; a pair dismissal undoes the promotion.
pub(super) fn promote(
    pairs: Vec<Value>,
    context: &Context,
    snapshot: &Snapshot,
    dismissed: &BTreeSet<(String, String)>,
) -> Result<(Vec<Value>, Proofs), String> {
    let index = Index(snapshot.owned_index.as_ref());
    let mut promoted = Vec::with_capacity(pairs.len());
    let mut proofs = Proofs::new();
    // Platform withdrawals whose named address a foreign output of the
    // shared transaction pays: plain presumed disposals, neither moves nor
    // holds.
    let mut foreign: BTreeSet<String> = BTreeSet::new();
    for mut pair in pairs {
        let (out_id, in_id) = (anchor(&pair["out"]), anchor(&pair["in"]));
        let scope = crate::graph::onchain_scope(&pair["in"]);
        let observed = (
            context.observations.get(&out_id),
            context.observations.get(&in_id),
        );
        let (Some(source), Some(target), Some(scope)) = (observed.0, observed.1, scope) else {
            promoted.push(pair);
            continue;
        };
        if source_name(&pair) != "row_matched"
            || context.excluded.contains(&out_id)
            || context.excluded.contains(&in_id)
            || dismissed.contains(&(out_id.clone(), in_id.clone()))
        {
            promoted.push(pair);
            continue;
        }
        if linkable(&pair["out"]) && withdrawal_shape(source, target) {
            if let destination::Named::Script(script) =
                destination::named(&pair["out"], &scope.1, true)
            {
                if pays_foreign(&pair["in"], &scope, index, &script, principal(source))? {
                    foreign.insert(out_id);
                    continue;
                }
            }
        }
        let withdrawal = linkable(&pair["out"]) && shape(source, target);
        let deposit = linkable(&pair["in"]) && deposit_shape(source, target);
        // A receipt (or send) the platform row's named address contradicts
        // is not its counterpart, even with the txid and amount agreeing.
        let matched = if withdrawal {
            let named = destination::named(&pair["out"], &scope.1, true);
            receipt_outputs(&pair["in"], target, &scope, index)?
                .filter(|outputs| destination::pays(&named, outputs))
                .map(|outputs| (Direction::Withdrawal, outputs))
        } else if deposit {
            let named = destination::named(&pair["in"], &scope.1, false);
            deposit_outputs(&pair["out"], source, &scope, index)?
                .filter(|(paid, spent)| destination::deposit_agrees(&named, paid, spent))
                .map(|(paid, _)| (Direction::Deposit, paid))
        } else {
            None
        };
        let Some((direction, outputs)) = matched else {
            promoted.push(pair);
            continue;
        };
        let id = pair_id(&scope.2, &outputs);
        proofs.insert(
            (out_id, in_id),
            ExchangeTxidProof {
                source: ProofSource::Exchange,
                direction,
                source_quantity_hash: codec::text(&source["quantity_hash"]),
                target_quantity_hash: codec::text(&target["quantity_hash"]),
                txid: scope.2.clone(),
                outputs,
                total_msat: principal(source),
                fee_msat: 0,
            },
        );
        pair["source"] = json!(SOURCE);
        pair["pair_id"] = json!(id);
        promoted.push(pair);
    }
    promoted.extend(split_payouts(
        context,
        snapshot,
        dismissed,
        index,
        &mut proofs,
    )?);
    let paired: BTreeSet<String> = promoted
        .iter()
        .flat_map(|pair| [anchor(&pair["out"]), anchor(&pair["in"])])
        .chain(foreign)
        .collect();
    promoted.extend(inexact_groups(context, snapshot, &paired));
    Ok((promoted, proofs))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLATFORM: &str = "41bce75f-1313-5d40-b4fd-485cd3223b9d";

    /// The frozen `strike_two_wallets` book: a 600,000 sat Strike withdrawal
    /// paid as 300,000 sat each to Cold and Savings.
    fn book() -> Snapshot {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/custody_exchange_txid_stage.json"
        ))
        .unwrap();
        let input = cases
            .into_iter()
            .find(|case| case["case"] == "strike_two_wallets")
            .unwrap()["input"]
            .clone();
        let snapshot: Snapshot = serde_json::from_value(input).unwrap();
        snapshot.validate().unwrap();
        snapshot
    }

    fn compile(pairs: &[Value], context: &Context, snapshot: &Snapshot, proofs: &Proofs) -> Value {
        let pairs: Vec<&Value> = pairs.iter().collect();
        super::super::pairs::compile_with_proofs(
            &pairs,
            context,
            snapshot,
            &BTreeMap::new(),
            proofs,
        )
        .unwrap()
    }

    fn claimed(compiled: &Value) -> Vec<String> {
        super::super::array(&compiled["claims"])
            .iter()
            .map(|claim| claim.to_string())
            .filter(|claim| claim.contains(SOURCE))
            .collect()
    }

    /// The producer itself refuses inexact splits; the pair compiler's group
    /// check is only the second line.
    #[test]
    fn split_payout_producer_refuses_inexact_amounts() {
        let snapshot = book();
        let proofs = |amounts: &[(&str, i64)]| {
            let mut context = Context::load(&snapshot).unwrap();
            for (id, msat) in amounts {
                context.observations.get_mut(*id).unwrap().to_mut()["amount_msat"] = json!(msat);
            }
            let (pairs, proofs) =
                promote(Vec::new(), &context, &snapshot, &BTreeSet::new()).unwrap();
            assert!(pairs.iter().all(|p| p["source"] != SOURCE), "{pairs:?}");
            proofs
        };
        // The owned outputs pay more than the platform row.
        assert!(proofs(&[(PLATFORM, 500_000_000)]).is_empty());
        // The receipts add up to the row, but neither is its own outputs.
        assert!(proofs(&[
            ("receipt-Cold", 400_000_000),
            ("receipt-Savings", 200_000_000)
        ])
        .is_empty());
    }

    /// One leg of a split payout whose pair fails validation (here its pair
    /// id) takes its sibling with it: neither moves alone.
    #[test]
    fn the_pair_compiler_drops_a_split_payout_when_one_leg_fails() {
        let snapshot = book();
        let context = Context::load(&snapshot).unwrap();
        let (mut pairs, proofs) =
            promote(Vec::new(), &context, &snapshot, &BTreeSet::new()).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(
            claimed(&compile(&pairs, &context, &snapshot, &proofs)).len(),
            2
        );
        pairs[1]["pair_id"] = json!("exchange-txid:tampered");
        let compiled = compile(&pairs, &context, &snapshot, &proofs);
        assert_eq!(claimed(&compiled), Vec::<String>::new(), "{compiled}");
    }

    #[test]
    fn the_pair_compiler_refuses_split_proofs_that_do_not_add_up() {
        let snapshot = book();
        let mut context = Context::load(&snapshot).unwrap();
        let (pairs, mut proofs) =
            promote(Vec::new(), &context, &snapshot, &BTreeSet::new()).unwrap();
        assert_eq!(pairs.len(), 2);
        let compiled = compile(&pairs, &context, &snapshot, &proofs);
        assert_eq!(claimed(&compiled).len(), 2, "{compiled}");
        assert!(inconsistent_sources(&proofs).is_empty());

        // Each 300,000 sat leg passes alone against a 500,000 sat row; the
        // group does not, so no leg books and the row stays held.
        context.observations.get_mut(PLATFORM).unwrap().to_mut()["amount_msat"] =
            json!(500_000_000);
        for proof in proofs.values_mut() {
            proof.total_msat = 500_000_000;
        }
        assert_eq!(
            inconsistent_sources(&proofs),
            BTreeSet::from([PLATFORM.to_owned()])
        );
        let compiled = compile(&pairs, &context, &snapshot, &proofs);
        assert_eq!(claimed(&compiled), Vec::<String>::new(), "{compiled}");
        assert!(super::super::array(&compiled["quarantines"])
            .iter()
            .any(|q| q["transaction_id"] == PLATFORM
                && q["reason"] == "recorded_transfer_authority_conflict"));

        // Two legs naming one output are no payout either.
        let (_, mut proofs) = promote(
            Vec::new(),
            &Context::load(&snapshot).unwrap(),
            &snapshot,
            &BTreeSet::new(),
        )
        .unwrap();
        let first = proofs.values().next().unwrap().outputs.clone();
        for proof in proofs.values_mut() {
            proof.outputs = first.clone();
        }
        assert_eq!(
            inconsistent_sources(&proofs),
            BTreeSet::from([PLATFORM.to_owned()])
        );
    }
}
