use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "BnkToTheFuture",
    &[&[
        "date",
        "description",
        "currency",
        "details",
        "transaction id",
        "in",
        "out",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let currency = r.get("currency");
    r.check("details", &["", "[]", "{}"])?;
    let out = r.get("out");
    if !out.is_empty() && river::truth(&decimal(out)?) {
        return Err(AMOUNT);
    }
    let kind = match r.key("description").as_str() {
        "reward" => "income",
        "deposit" => "deposit",
        _ => return Err(KIND),
    };
    let event = Event::new(
        kind,
        r.get("date"),
        leg(unsigned(r.get("in"))?, currency)?,
        None,
        None,
    )?;
    Ok(event.reference(r.get("transaction id")))
}
