//! Owner intents that compose one reviewed pair with its attested residual:
//! a Lightning channel closed to the owner's own on-chain wallet. The intent
//! never decides custody; it checks that the two rows the owner named fit
//! the movement and books the pair and its fee in one step.
use super::*;
use super::{pair_authoring, pair_spec as spec};
use kassiber_custody::{codec, components::review};
use kassiber_envelope::{set, truthy};

fn s(v: impl AsRef<str>) -> Value {
    kassiber_envelope::s(v.as_ref())
}

fn row(c: &Connection, scope: &Scope<'_>, reference: &Value) -> Result<Value> {
    rows(
        c,
        "SELECT t.*,w.kind AS wallet_kind,w.config_json FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.id=? AND t.profile_id=? AND t.excluded=0",
        kassiber_store::rusqlite::params![sql::bind(reference, 1)?, scope.profile_id],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| AppError::new("not_found", "Channel close transaction was not found"))
}

/// Wallet kinds that watch an owner's own on-chain keys or addresses. Any
/// other wallet (an exchange, a tax-import or migration container, a
/// generic import) proves a sweep only when the owner's own backend observed
/// the receipt on chain.
const SELF_CUSTODY_KINDS: &[&str] = &[
    "descriptor",
    "xpub",
    "address",
    "silent-payment",
    "wasabi",
    "samourai",
];

/// Row kinds of a settled Lightning payment.
const PAYMENT_KINDS: &[&str] = &["lnd_pay", "cln_pay", "payment", "lightning_payment", "pay"];

/// Whether the owner's own chain backend observed this transaction.
fn chain_observed(c: &Connection, scope: &Scope<'_>, id: &str) -> Result<bool> {
    Ok(!rows(
        c,
        "SELECT 1 FROM chain_observation_provenance WHERE profile_id=? AND transaction_id=? LIMIT 1",
        [scope.profile_id, id],
    )?
    .is_empty())
}

fn refuse(code: &str, message: &str, hint: &str, details: Vec<(&str, Value)>) -> AppError {
    AppError::new(code, message)
        .with_hint(hint)
        .with_details(dict(details))
}

fn rail(row: &Value) -> String {
    review::protocol_scope(&codec::to_json(row)).0
}

/// `transfers.channel_close`: `tx_out` (the Lightning wallet's closing row),
/// `tx_in` (the owned on-chain receipt of the sweep), optional
/// `close_fee_msat` (the fee the owner read for the close: the whole
/// difference between the closing debit and the receipt), `notes` (the
/// reason) and `authored_source`. Pairs the rows at carrying value and books
/// the shortfall as network fees the owner attests.
pub(super) fn execute(
    c: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    sources: &dyn Sources,
) -> Result<Value> {
    if !truthy(&value(args, "notes")) || kassiber_pytext::strip(&text(args, "notes")).is_empty() {
        return Err(AppError::new(
            "pair_residual_reason_required",
            "Booking a channel close needs a reason",
        )
        .with_hint(
            "Say what the close was, for example \"Breez channel close swept to Sparrow\".",
        ));
    }
    let out = row(c, scope, &value(args, "tx_out"))?;
    let inbound = row(c, scope, &value(args, "tx_in"))?;
    let ids = || {
        vec![
            ("out_transaction_id", value(&out, "id")),
            ("in_transaction_id", value(&inbound, "id")),
        ]
    };
    if text(&out, "direction") != "outbound" || text(&inbound, "direction") != "inbound" {
        return Err(refuse(
            "channel_close_direction",
            "A channel close pairs the Lightning wallet's outbound row with an inbound on-chain receipt",
            "Name the closing row as out_transaction_id and the sweep's receipt as in_transaction_id.",
            ids(),
        ));
    }
    // A Lightning channel holds bitcoin: both rows are BTC.
    if spec::asset(&value(&out, "asset")) != "BTC"
        || spec::asset(&value(&inbound, "asset")) != "BTC"
    {
        return Err(refuse(
            "channel_close_asset",
            "A channel close moves bitcoin (BTC) on both rows",
            "Pick the BTC receipt of the sweep; a swap between assets is a pair of its own kind.",
            ids(),
        ));
    }
    // A settled Lightning payment names its payment hash: it paid someone,
    // it closed no channel. The owner attests the rest by choosing the intent.
    let kind = if truthy(&value(&out, "kind")) {
        kassiber_pytext::lower(kassiber_pytext::strip(&text(&out, "kind")))
    } else {
        String::new()
    };
    let hash = value(&out, "payment_hash");
    if (truthy(&hash) && !kassiber_pytext::strip(&py_str(&hash)).is_empty())
        || PAYMENT_KINDS.contains(&kind.as_str())
    {
        return Err(refuse(
            "channel_close_payment",
            "The closing row is a Lightning payment, not a channel close",
            "Name the Lightning wallet's channel-close row; a payment to someone else is not a move between own wallets.",
            ids(),
        ));
    }
    // The sweep must be an owned on-chain receipt: a Bitcoin rail, a valid
    // txid identity and no custodial platform's ledger. A credit whose chain
    // is merely unstated defaults to Bitcoin and proves nothing.
    let (out_rail, in_rail) = (rail(&out), rail(&inbound));
    let on_chain = in_rail == "bitcoin"
        && review::matching_scope(&codec::to_json(&inbound)).is_some()
        && !review::is_platform_row(&codec::to_json(&inbound))
        && (SELF_CUSTODY_KINDS
            .contains(&kassiber_pytext::lower(&text(&inbound, "wallet_kind")).as_str())
            || chain_observed(c, scope, &text(&inbound, "id"))?);
    if out_rail != "lightning" || !on_chain {
        let mut details = ids();
        details.push(("out_rail", s(&out_rail)));
        details.push(("in_rail", s(&in_rail)));
        details.push(("in_on_chain", Value::Bool(on_chain)));
        return Err(refuse(
            "channel_close_rail",
            "A channel close moves value from a Lightning wallet to an owned on-chain Bitcoin wallet",
            "Name the Lightning wallet's closing row and the sweep's on-chain receipt (with its txid) in an own wallet; an exchange or platform credit is not a sweep.",
            details,
        ));
    }
    // Kassiber stores the Unix epoch for a row whose export has no time: such
    // a close has no date to order the sweep after.
    let dated = |row: &Value| {
        let at = text(row, "occurred_at");
        if kassiber_pytext::strip(&at).starts_with("1970-01-01T00:00:00") {
            None
        } else {
            review::matching_instant(&codec::to_json(&value(row, "occurred_at")))
        }
    };
    match (dated(&out), dated(&inbound)) {
        (Some(closed), Some(swept)) if swept >= closed => {}
        (Some(_), Some(_)) => return Err(refuse(
            "channel_close_chronology",
            "The sweep's receipt is dated before the channel close",
            "A close cannot pay a receipt that arrived earlier; check the rows and their dates.",
            ids(),
        )),
        _ => {
            return Err(refuse(
                "channel_close_chronology",
                "The channel close or its sweep has no date",
                "Set the missing date on the row (its export had none) before booking the close.",
                ids(),
            ))
        }
    }
    // Neither row may already belong to a pair or component: a close takes
    // both legs whole, so it never re-slices an earlier review.
    let taken: Vec<_> = pair_authoring::active_refs(c, scope)?
        .into_iter()
        .filter(|r| {
            [
                value(r, "out_transaction_id"),
                value(r, "in_transaction_id"),
            ]
            .iter()
            .any(|id| id == &value(&out, "id") || id == &value(&inbound, "id"))
        })
        .collect();
    if let Some(other) = taken.first() {
        let mut details = ids();
        details.push(("other_review_id", value(other, "id")));
        return Err(refuse(
            "channel_close_shared_leg",
            "One of the rows already belongs to another pair or custody review",
            "Unpair or reopen that review first; a channel close takes both rows whole.",
            details,
        ));
    }
    let amount = |row: &Value, key: &str| -> Result<kassiber_pyjson::BigInt> {
        let amounts = review::boundary_amounts(&codec::to_json(row))
            .map_err(|e| AppError::new("validation", e.message))?;
        amounts[key]
            .to_string()
            .parse()
            .map_err(|_| AppError::new("validation", "a channel close amount is not an integer"))
    };
    let zero = kassiber_pyjson::BigInt::from(0);
    let principal = amount(&out, "principal_msat")?;
    let observed_fee = amount(&out, "fee_msat")?;
    let debit = amount(&out, "wallet_movement_msat")?;
    let received = amount(&inbound, "principal_msat")?;
    let difference = &debit - &received;
    let mut amounts = ids();
    amounts.extend([
        ("debit_msat", Value::Int(debit.clone())),
        ("principal_msat", Value::Int(principal.clone())),
        ("observed_fee_msat", Value::Int(observed_fee.clone())),
        ("received_msat", Value::Int(received.clone())),
    ]);
    if received <= zero {
        return Err(refuse(
            "channel_close_conservation",
            "The sweep's receipt has no amount",
            "Pick the on-chain receipt that the close swept to.",
            amounts,
        ));
    }
    if received > principal {
        return Err(refuse(
            "channel_close_conservation",
            "The receipt is more than the channel close's principal (its debit without the observed fee)",
            "A close cannot pay out more than it debits beyond its own stated fee; check the amounts, or whether another row belongs to the move.",
            amounts,
        ));
    }
    if let Some(stated) = get(args, "close_fee_msat").filter(|v| !matches!(v, Value::Null)) {
        // Compared at full precision: any integer the operation admits.
        if stated != &Value::Int(difference.clone()) {
            amounts.push(("close_fee_msat", stated.clone()));
            amounts.push(("difference_msat", Value::Int(difference.clone())));
            return Err(refuse(
                "channel_close_conservation",
                "The stated close fee is not the difference between the closing debit and the receipt",
                "Check the fee the wallet shows for the close; if part of the value went elsewhere, review the move as a custody component.",
                amounts,
            ));
        }
    }
    let mut pair = dict([
        ("tx_out", value(&out, "id")),
        ("tx_in", value(&inbound, "id")),
        ("kind", s("manual")),
        ("policy", s("carrying-value")),
        ("notes", value(args, "notes")),
        ("authored_source", value(args, "authored_source")),
        // Never shares a leg: a later pair cannot re-slice the close.
        ("pair_source", s(pair_authoring::CLOSE_SOURCE)),
    ]);
    let shortfall = &principal - &received;
    if shortfall > zero {
        set(&mut pair, "residual", s("network_fee"));
    }
    let mut result = pair_authoring::create_channel_close(c, scope, &pair, sources)?;
    set(&mut result, "network_fee_msat", Value::Int(shortfall));
    Ok(result)
}
