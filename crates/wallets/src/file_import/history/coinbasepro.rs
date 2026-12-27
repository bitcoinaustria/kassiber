use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Coinbase Pro",
        &[&[
            "trade id",
            "product",
            "side",
            "created at",
            "size",
            "size unit",
            "fee",
            "total",
            "price/fee/total unit",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let unit = r.get("price/fee/total unit");
    let size = r.get("size unit");
    if r.get("product") != format!("{size}-{unit}") {
        return Err(AMOUNT);
    }
    let side = r.key("side");
    let total = decimal(r.get("total"))?;
    if !river::truth(&total) || (side == "buy") == river::positive(&total).map_err(|_| AMOUNT)? {
        return Err(AMOUNT);
    }
    let gross = river::arithmetic(
        &river::abs(total).map_err(|_| AMOUNT)?,
        &decimal(unsigned(r.get("fee"))?)?,
        if side == "buy" { '-' } else { '+' },
    )
    .map_err(|_| FEE)?;
    if !river::positive(&gross).map_err(|_| FEE)? {
        return Err(FEE);
    }
    trades::trade(
        &side,
        r.get("created at"),
        leg(unsigned(r.get("size"))?, size)?,
        leg(&river::repr(&gross), unit)?,
        cost(r.get("fee"), unit)?,
    )
    .map(|event| event.reference(r.get("trade id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    validation::price(r, event, &r.key("side"), "price")
}
