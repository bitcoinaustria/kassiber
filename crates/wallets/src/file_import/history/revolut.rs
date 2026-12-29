use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Revolut",
        &[&[
            "date", "symbol", "type", "quantity", "price", "value", "fees",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = &r.local_time(r.get("date"))?;
    let ty = r.key("type");
    let asset = r.get("symbol");
    let qty = r.get("quantity");
    if !matches!(ty.as_str(), "sell" | "send") {
        unsigned(qty)?;
    }
    let base = leg(qty, asset)?;
    let (charge, unit) = trades::cash(unsigned(r.get("fees"))?)?;
    match ty.as_str() {
        "buy" | "sell" => {
            let (value, code) = trades::cash(r.get("value"))?;
            if code != unit {
                return Err(FEE);
            }
            trades::trade(&ty, at, base, leg(value, code)?, fee(charge, unit)?)
        }
        _ if !river::truth(&decimal(charge)?) => match ty.as_str() {
            "receive" => Event::new("deposit", at, base, None, None),
            "send" => Event::new("withdrawal", at, None, base, None),
            "learn reward" => Event::new("income", at, base, None, None),
            "staking reward" => Event::new("staking", at, base, None, None),
            _ => Err(KIND),
        },
        _ => Err(FEE),
    }
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("type");
    let (base, quote) = oriented(event, &side)?;
    let (price, currency) = trades::cash(unsigned(r.get("price"))?)?;
    if currency != quote.asset {
        return Err(AMOUNT);
    }
    execution(base, quote, price)?;
    Ok(())
}
