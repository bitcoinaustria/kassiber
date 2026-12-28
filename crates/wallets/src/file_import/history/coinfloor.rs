use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "Coinfloor",
        &[&[
            "date & time",
            "base asset",
            "counter asset",
            "amount",
            "total",
            "fee",
            "order type",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    trades::trade(
        &r.key("order type"),
        r.get("date & time"),
        r.unsigned_leg("amount", "base asset")?,
        r.unsigned_leg("total", "counter asset")?,
        cost(r.get("fee"), r.get("counter asset"))?,
    )
    .map(|e| e.reference(r.get("trade id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    validation::price(r, event, &r.key("order type"), "price")
}
