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
    holds::{invalid_transfer_identity, Ids},
    pairs, Context,
};
use crate::{
    codec::{text, truth},
    fields::{Fields, Row},
    graph,
    python_text::PythonText,
    snapshot::{Record, Snapshot},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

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
