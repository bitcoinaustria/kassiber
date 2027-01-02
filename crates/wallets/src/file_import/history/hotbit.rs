use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Hotbit",
        &[&["date", "pair", "side", "price", "volume", "fee", "total"]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let (base, quote) = r.get("pair").split_once('/').ok_or(AMOUNT)?;
    let volume = legacy::with_unit(unsigned(r.get("volume"))?)?.ok_or(AMOUNT)?;
    let total = legacy::with_unit(unsigned(r.get("total"))?)?.ok_or(AMOUNT)?;
    if volume.asset != base || total.asset != quote {
        return Err(AMOUNT);
    }
    // Hotbit explicitly marks maker credits with a plus sign.
    if r.get("fee").starts_with('+') {
        return Err(FEE);
    }
    let fee = legacy::with_unit(unsigned(r.get("fee"))?)?;
    let event = trades::trade(
        &r.key("side"),
        r.get("date"),
        Some(volume),
        Some(total),
        fee,
    )?;
    Ok(event.reference(r.get("")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("side");
    let (base, quote) = oriented(event, &side)?;
    let (price, currency) = unsigned(r.get("price"))?.split_once(' ').ok_or(AMOUNT)?;
    if currency != quote.asset {
        return Err(AMOUNT);
    }
    execution(base, quote, price)?;
    Ok(())
}
