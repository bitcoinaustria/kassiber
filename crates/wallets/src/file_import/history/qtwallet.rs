use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Bitcoin Core",
    &[&[
        "confirmed",
        "date",
        "type",
        "label",
        "address",
        "amount (btc)",
        "id",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let at = r.get("date");
    r.check("confirmed", &["true", "yes", "y", "1"])?;
    let kind = match ty.as_str() {
        "received with" | "receive" => "deposit",
        "mined" => "mining",
        "stake" => "staking",
        "sent to" | "send" if r.get("amount (btc)").starts_with('-') => "withdrawal",
        _ => return Err(KIND),
    };
    let event = statements::movement(kind, &r.local_time(at)?, r.get("amount (btc)"), "BTC", None)?;
    Ok(event.reference(r.get("id")))
}
