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
    if spec::asset(&value(&out, "asset")) != spec::asset(&value(&inbound, "asset")) {
        return Err(refuse(
            "channel_close_asset",
            "A channel close moves one asset",
            "Pick the receipt of the same asset; a swap between assets is a pair of its own kind.",
            ids(),
        ));
    }
    let (out_rail, in_rail) = (rail(&out), rail(&inbound));
    if out_rail != "lightning" || in_rail != "bitcoin" {
        let mut details = ids();
        details.push(("out_rail", s(&out_rail)));
        details.push(("in_rail", s(&in_rail)));
        return Err(refuse(
            "channel_close_rail",
            "A channel close moves value from a Lightning wallet to an on-chain Bitcoin wallet",
            "Check that the closing row belongs to the Lightning wallet and the receipt to an on-chain wallet; pair other moves with transfers pair.",
            details,
        ));
    }
    let when = |row: &Value| review::matching_instant(&codec::to_json(&value(row, "occurred_at")));
    match (when(&out), when(&inbound)) {
        (Some(closed), Some(swept)) if swept >= closed => {}
        _ => return Err(refuse(
            "channel_close_chronology",
            "The sweep's receipt is dated before the channel close",
            "A close cannot pay a receipt that arrived earlier; check the rows and their dates.",
            ids(),
        )),
    }
    let debit = spec::principal(&out) + spec::n(&value(&out, "fee"));
    let received = spec::n(&value(&inbound, "amount"));
    let difference = debit - received;
    let mut amounts = ids();
    amounts.extend([
        ("debit_msat", spec::num(debit)),
        ("received_msat", spec::num(received)),
        ("observed_fee_msat", spec::num(spec::n(&value(&out, "fee")))),
    ]);
    if received <= 0 || difference < 0 || received > spec::principal(&out) {
        return Err(refuse(
            "channel_close_conservation",
            "The receipt is more than the channel close debited",
            "A close cannot pay out more than it debits; check the amounts, or whether another row belongs to the move.",
            amounts,
        ));
    }
    if let Some(stated) = get(args, "close_fee_msat").filter(|v| !matches!(v, Value::Null)) {
        if spec::n(stated) != difference {
            amounts.push(("close_fee_msat", stated.clone()));
            amounts.push(("difference_msat", spec::num(difference)));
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
    ]);
    let shortfall = spec::principal(&out) - received;
    if shortfall > 0 {
        set(&mut pair, "residual", s("network_fee"));
    }
    let mut result = pair_authoring::execute(c, scope, "transfers.pair", &pair, sources)?;
    set(&mut result, "network_fee_msat", spec::num(shortfall.max(0)));
    Ok(result)
}
