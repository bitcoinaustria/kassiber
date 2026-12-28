//! Wallet-relative explorer exports and historical statements. Addresses
//! alone never establish which party made a transfer.
use super::*;

pub(super) fn movement(
    at: &str,
    inbound: bool,
    amount: Option<Leg>,
    fee: Option<Leg>,
) -> Checked<Event> {
    if inbound {
        Event::new("deposit", at, amount, None, fee)
    } else {
        Event::new("withdrawal", at, None, amount, fee)
    }
}

pub(super) fn scan(asset: &str, r: &Input<'_>) -> Checked<Event> {
    r.check("status", &["", "success", "ok", "1"])?;
    r.check("errcode", &["", "0"])?;
    if !r.get("contractaddress").is_empty()
        || r.get("from").is_empty()
        || r.get("to").is_empty()
        || r.get("from").eq_ignore_ascii_case(r.get("to"))
    {
        return Err(KIND);
    }
    r.check("method", &["", "transfer", "transfer*", "0x"])?;
    let at = epoch(r.get("unixtimestamp"))?;
    let incoming = leg(unsigned(r.get("value_in(eth)"))?, asset)?;
    let outgoing = leg(unsigned(r.get("value_out(eth)"))?, asset)?;
    let event = match (incoming, outgoing) {
        // The network fee of an incoming transfer belongs to the sender.
        (Some(into), None) => movement(&at, true, Some(into), None)?,
        (None, Some(out)) => movement(&at, false, Some(out), fee(r.get("txnfee(eth)"), asset)?)?,
        _ => return Err(KIND),
    };
    let id = match (r.get("transaction hash"), r.get("txhash")) {
        ("", "") => return Err(KIND),
        ("", hash) | (hash, "") => hash,
        _ => return Err(KIND),
    };
    Ok(event.reference(id))
}

pub(super) fn with_unit(raw: &str) -> Checked<Option<Leg>> {
    let (qty, unit) = raw.split_once(' ').ok_or(AMOUNT)?;
    leg(qty, unit)
}
