use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Cryptsy",
        &[&[
            "tradeid",
            "ordertype",
            "market",
            "price",
            "quantity",
            "total",
            "fee",
            "net",
            "timestamp",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let (base, quote) = r.get("market").split_once('/').ok_or(AMOUNT)?;
    let stamp = r.get("timestamp");
    let at = if stamp.len() > 10
        && stamp
            .get(10..)
            .is_some_and(|s| !s.contains(['Z', '+', '-']))
    {
        super::super::bisq::local_timestamp(stamp, "America/New_York").ok_or(DATE)?
    } else {
        date(stamp)?
    };
    let event = trades::trade(
        &r.key("ordertype"),
        &at,
        leg(unsigned(r.get("quantity"))?, base)?,
        leg(unsigned(r.get("total"))?, quote)?,
        cost(r.get("fee"), quote)?,
    )?;
    Ok(event.reference(r.get("tradeid")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("ordertype");
    let (base, quote) = oriented(event, &side)?;
    equal(
        &net_total(event, quote, &side)?,
        &decimal(unsigned(r.get("net"))?)?,
    )?;
    let price = "price";
    if r.has(price) {
        execution(base, quote, r.get(price))?;
    }
    Ok(())
}
