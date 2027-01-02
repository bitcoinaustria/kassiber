use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Mercatox",
    &[&[
        "mx transaction id",
        "nt transaction id",
        "withdraw addr",
        "type",
        "currency",
        "pair",
        "fee",
        "amount",
        "total",
        "action",
        "time",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let kind = r.key("type");
    let amount = r.get("amount");
    let currency = r.get("currency");
    r.check("action", &["", kind.as_str()])?;
    let charge = cost(r.get("fee"), currency)?;
    let credit = match kind.as_str() {
        "deposit" if charge.is_none() => true,
        "withdraw" => false,
        _ => return Err(KIND),
    };
    let event = legacy::movement(
        r.get("time"),
        credit,
        leg(unsigned(amount)?, currency)?,
        charge,
    )?;
    Ok(event.reference(r.get("mx transaction id")))
}
