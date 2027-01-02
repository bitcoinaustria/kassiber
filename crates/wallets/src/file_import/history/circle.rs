use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Circle",
    &[&[
        "date",
        "reference id",
        "transaction type",
        "from account",
        "to account",
        "from amount",
        "from currency",
        "to amount",
        "to currency",
        "status",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date");
    r.check("status", &["completed", "complete"])?;
    let kind = match r.key("transaction type").as_str() {
        "internal_switch_currency" | "switch_currency" => "trade",
        "receive" | "deposit" => "deposit",
        "fork" => "fork",
        "spend" => "spend",
        _ => return Err(KIND),
    };
    let event = Event::new(
        kind,
        at,
        r.unsigned_leg("to amount", "to currency")?,
        r.unsigned_leg("from amount", "from currency")?,
        None,
    )?;
    Ok(event.reference(r.get("reference id")))
}
