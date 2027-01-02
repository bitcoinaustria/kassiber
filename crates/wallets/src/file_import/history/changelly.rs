use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Changelly",
        &[&[
            "date",
            "currency from",
            "currency to",
            "status",
            "exchange amount",
            "total fee",
            "exchange rate",
            "amount received",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date");
    r.check("status", &["finished", "complete", "completed"])?;
    unsigned(r.get("exchange amount"))?;
    unsigned(r.get("amount received"))?;
    let charge = cost(r.get("total fee"), r.get("currency to"))?;
    let incoming = statements::gross(r.leg("amount received", "currency to")?, &charge)?;
    let event = Event::new(
        "trade",
        at,
        incoming,
        r.leg("exchange amount", "currency from")?,
        charge,
    )?;
    Ok(event.reference(r.get("")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let (incoming, outgoing) = legs(event)?;
    execution(outgoing, incoming, r.get("exchange rate"))?;
    Ok(())
}
