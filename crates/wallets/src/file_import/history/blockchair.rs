use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Blockchair",
    &[&[
        "tx number",
        "effect",
        "ticker",
        "amount fiat (usd)",
        "asset rate (usd)",
        "date",
        "transaction hash",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let kind = r.key("type");
    let value = r.get("effect");
    let credit = !value.starts_with('-');
    match (kind.as_str(), credit) {
        ("external receiving", true) | ("external spending", false) => {}
        ("", _) if r.has("affected address/xpub") => {}
        _ => return Err(KIND),
    }
    let mut event = legacy::movement(r.get("date"), credit, r.leg("effect", "ticker")?, None)?;
    if r.has("affected address/xpub") {
        event.venue = account_key(r.get("affected address/xpub"))?;
    }
    Ok(event.reference(r.get("transaction hash")))
}
