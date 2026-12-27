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
    let (time, amount) = if r.has("qty") {
        ("date & time(utc)", "qty")
    } else {
        ("time(utc)", "amount")
    };
    movements::event(
        movements::transfer(&r.key("type")),
        r.get(time),
        r.get(amount),
        r.get("coin"),
        None,
        r.get(""),
    )
}
