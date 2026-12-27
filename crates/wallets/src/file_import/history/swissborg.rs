use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "SwissBorg",
        &[&[
            "local time",
            "time in utc",
            "type",
            "currency",
            "gross amount",
            "net amount",
            "fee",
            "note",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let unit = r.get("currency");
    let (kind, key) = match ty.as_str() {
        "deposit" => ("deposit", "gross amount"),
        "withdrawal" => ("withdrawal", "net amount"),
        "yield payouts" => ("interest", "gross amount"),
        "payouts" => ("income", "gross amount"),
        _ => return Err(KIND),
    };
    let charge = cost(r.get("fee"), unit)?;
    let event = statements::movement(kind, r.get("time in utc"), r.get(key), unit, charge)?;
    Ok(event.reference(r.get("")))
}

fn check(r: &Input<'_>, _: &Event) -> Checked<()> {
    use validation::*;
    check_net_amount(r.get("gross amount"), r.get("fee"), r.get("net amount"))?;
    Ok(())
}
