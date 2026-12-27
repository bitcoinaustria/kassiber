use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "DeFi Taxes",
    &[&[
        "timestamp",
        "chain",
        "transaction hash",
        "classification",
        "source is me",
        "destination is me",
        "amount transfered",
        "token symbol",
        "token id",
        "tax treatment",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("token id", &[""])?;
    r.check("tax treatment", &["", "transfer"])?;
    let inbound = match (
        r.key("source is me").as_str(),
        r.key("destination is me").as_str(),
    ) {
        ("true", "false") => false,
        ("false", "true") => true,
        _ => return Err(KIND),
    };
    r.check(
        "classification",
        &["transfer", if inbound { "receive" } else { "send" }],
    )?;
    let event = legacy::movement(
        &epoch(r.get("timestamp"))?,
        inbound,
        leg(unsigned(r.get("amount transfered"))?, r.get("token symbol"))?,
        None,
    )?;
    Ok(event.reference(r.get("transaction hash")))
}
