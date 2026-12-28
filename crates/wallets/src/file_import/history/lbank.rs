use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "LBank",
        &[&[
            "id",
            "time",
            "token",
            "initial quantity",
            "latest quantity",
            "quantity",
            "type",
            "details",
            "remarks",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("type", &["deposit"])?;
    let kind = "deposit";
    let at = r.get("time");
    movements::event(
        kind,
        at,
        r.get("quantity"),
        r.get("token"),
        None,
        r.get("id"),
    )
}

fn check(r: &Input<'_>, _: &Event) -> Checked<()> {
    use validation::*;
    equal(
        &calc(
            &decimal(r.get("latest quantity"))?,
            '-',
            &decimal(r.get("initial quantity"))?,
        )?,
        &decimal(r.get("quantity"))?,
    )?;
    Ok(())
}
