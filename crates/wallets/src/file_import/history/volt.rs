use super::*;

pub(super) const PROVIDER: Provider = Provider {
    sender_pays: true,
    owns_status: |_| true,
    ..Provider::new(
        "Volt",
        &[&["time", "status", "address", "amount", "fee", "txid"]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let amount = r.get("amount");
    let credit = match r.key("status").as_str() {
        "received" => true,
        "out" => false,
        _ => return Err(KIND),
    };
    if amount.starts_with('-') == credit {
        return Err(KIND);
    }
    let charge = if r.get("fee").is_empty() {
        None
    } else {
        legacy::with_unit(unsigned(r.get("fee"))?)?
    };
    let event = legacy::movement(
        &r.local_time(r.get("time"))?,
        credit,
        legacy::with_unit(amount)?,
        charge,
    )?;
    Ok(event.reference(r.get("txid")))
}
