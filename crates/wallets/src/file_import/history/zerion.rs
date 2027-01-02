use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Zerion",
    &[&[
        "timestamp",
        "transaction type",
        "status",
        "accounting type",
        "buy amount",
        "buy currency",
        "sell amount",
        "sell currency",
        "fee amount",
        "fee currency",
        "tx hash",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("status", &["confirmed"])?;
    if !matches!(r.get("changes json"), "" | "[]") {
        return Err(KIND);
    }
    let kind = match (
        r.key("transaction type").as_str(),
        r.key("accounting type").as_str(),
    ) {
        ("receive" | "reward", "income") => "income",
        ("send", "spend") => "spend",
        ("trade" | "swap", "trade") => "trade",
        _ => return Err(KIND),
    };
    let time = r.get("timestamp");
    let at = if time.bytes().all(|b| b.is_ascii_digit()) {
        epoch(time)?
    } else {
        date(time)?
    };
    let event = Event::new(
        kind,
        &at,
        r.unsigned_leg("buy amount", "buy currency")?,
        r.unsigned_leg("sell amount", "sell currency")?,
        r.fee("fee amount", "fee currency")?,
    )?;
    Ok(event.reference(r.get("tx hash")))
}
