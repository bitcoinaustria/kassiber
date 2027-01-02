use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Celsius",
    &[&[
        "internal id",
        "date and time",
        "transaction type",
        "coin type",
        "coin amount",
        "confirmed",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("confirmed", &["yes", "true"])?;
    let kind = match r.key("transaction type").as_str() {
        "reward" | "bonus token" | "bonus_token" | "referrer award" | "referred award" => "income",
        "interest" => "interest income",
        k => movements::transfer(k),
    };
    let at = r.get("date and time");
    movements::event(
        kind,
        at,
        r.get("coin amount"),
        r.get("coin type"),
        None,
        r.get("internal id"),
    )
}
