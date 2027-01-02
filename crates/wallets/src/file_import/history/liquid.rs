use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Liquid",
        &[&[
            "date",
            "type",
            "quote currency",
            "base currency",
            "open qty",
            "amount",
            "execution id",
            "fee",
            "fee currency",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let at = r.get("date");
    let side = match ty.as_str() {
        "bought" => "buy",
        "sold" => "sell",
        _ => return Err(KIND),
    };
    let event = trades::trade(
        side,
        at,
        r.unsigned_leg("open qty", "base currency")?,
        r.unsigned_leg("amount", "quote currency")?,
        r.fee("fee", "fee currency")?,
    )?;
    Ok(event.reference(r.get("execution id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    validation::price(
        r,
        event,
        if r.key("type") == "bought" {
            "buy"
        } else {
            "sell"
        },
        "price",
    )
}
