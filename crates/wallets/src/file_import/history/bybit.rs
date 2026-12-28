use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Bybit",
    &[
        &[
            "date & time(utc)",
            "type",
            "coin",
            "qty",
            "account balance",
            "description",
        ],
        &["time(utc)", "type", "coin", "amount", "wallet balance"],
    ],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let (time, amount, kind) = if r.has("qty") {
        let kind = match r.key("description").as_str() {
            "deposit" => "deposit",
            "withdrawal" => "withdrawal",
            _ => return Err(KIND),
        };
        let ty = r.key("type");
        let direction = movements::transfer(&ty);
        if (!direction.is_empty() && direction != kind)
            || matches!(
                ty.as_str(),
                "cancelled" | "canceled" | "pending" | "failed" | "reversed"
            )
        {
            return Err(KIND);
        }
        ("date & time(utc)", "qty", kind)
    } else {
        ("time(utc)", "amount", movements::transfer(&r.key("type")))
    };
    movements::event(
        kind,
        r.get(time),
        r.get(amount),
        r.get("coin"),
        None,
        r.get(""),
    )
}
