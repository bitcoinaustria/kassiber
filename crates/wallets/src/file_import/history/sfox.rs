use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "sFOX",
        &[&[
            "orderid",
            "orderdate",
            "action",
            "assetpair",
            "quantity",
            "asset",
            "pricecurrency",
            "principalamount",
            "fees",
            "total",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let event = trades::trade(
        &r.key("action"),
        r.get("orderdate"),
        r.leg("quantity", "asset")?,
        r.leg("principalamount", "pricecurrency")?,
        cost(r.get("fees"), r.get("pricecurrency"))?,
    )?;
    Ok(event.reference(r.get("orderid")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("action");
    let (base, quote) = oriented(event, &side)?;
    total(event, quote, &side, r.get("total"))?;
    if r.get("assetpair") != format!("{}{}", base.asset, quote.asset) {
        return Err(AMOUNT);
    }
    let price = "unitprice";
    if r.has(price) {
        execution(base, quote, r.get(price))?;
    }
    Ok(())
}
