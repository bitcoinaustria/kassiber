use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "GateHub",
    &[&[
        "time",
        "tx hash",
        "type",
        "amount",
        "currency",
        "currency issuer address",
        "currency issuer name",
        "balance",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let amount = r.get("amount");
    let currency = r.get("currency");
    r.check("type", &["payment"])?;
    r.check("currency", &["xrp"])?;
    if !r.get("currency issuer address").is_empty() {
        return Err(AMOUNT);
    }
    let event = legacy::movement(
        r.get("time"),
        !amount.starts_with('-'),
        leg(amount, currency)?,
        None,
    )?;
    Ok(event.reference(r.get("tx hash")))
}
