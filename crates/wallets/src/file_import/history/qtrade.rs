use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "qTrade",
        &[&[
            "creation date",
            "type",
            "market currency",
            "base currency",
            "trade id",
            "market amount",
            "base amount",
            "base fee",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    trades::trade(
        &r.key("type"),
        r.get("creation date"),
        r.unsigned_leg("market amount", "market currency")?,
        r.unsigned_leg("base amount", "base currency")?,
        cost(r.get("base fee"), r.get("base currency"))?,
    )
    .map(|e| e.reference(r.get("trade id")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    validation::price(r, event, &r.key("type"), "price")
}
