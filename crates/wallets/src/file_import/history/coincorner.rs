use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "CoinCorner",
        &[&[
            "date & time",
            "type",
            "tx id",
            "gross",
            "gross currency",
            "net",
            "net currency",
            "fee",
            "fee currency",
            "balance currency",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let charge = r.fee("fee", "fee currency")?;
    let (kind, amount, asset) = match ty.as_str() {
        "receive" => ("deposit", "gross", "gross currency"),
        "send" => ("withdrawal", "net", "net currency"),
        _ => return Err(KIND),
    };
    let event = statements::movement(
        kind,
        r.get("date & time"),
        r.get(amount),
        r.get(asset),
        charge,
    )?;
    Ok(event.reference(r.get("tx id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if r.get("net currency") != r.get("gross currency")
        || event
            .fee
            .as_ref()
            .is_some_and(|fee| fee.asset != r.get("gross currency"))
    {
        return Err(FEE);
    }
    check_net_amount(r.get("gross"), r.get("fee"), r.get("net"))?;
    Ok(())
}
