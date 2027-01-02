use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "OKX",
        &[&[
            "time",
            "type",
            "amount",
            "before balance",
            "after balance",
            "fee",
            "symbol",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let kind = if ty == "staking yield" {
        "staking"
    } else {
        movements::transfer(&ty)
    };
    let charge = cost(r.get("fee"), r.get("symbol"))?;
    let at = r.get("time");
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("symbol"),
        charge,
        r.get(""),
    )
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    let change = calc(
        &decimal(r.get("after balance"))?,
        '-',
        &decimal(r.get("before balance"))?,
    )?;
    let amount = river::abs(decimal(r.get("amount"))?).map_err(|_| AMOUNT)?;
    let signed = if event.outgoing.is_some() {
        calc(&decimal("0")?, '-', &amount)?
    } else {
        amount
    };
    let fee = decimal(event.fee.as_ref().map_or("0", |l| l.qty.as_str()))?;
    equal(&change, &calc(&signed, '-', &fee)?)?;
    Ok(())
}
