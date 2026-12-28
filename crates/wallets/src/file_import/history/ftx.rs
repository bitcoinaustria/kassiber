use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "FTX",
        &[
            &[
                "id",
                "time",
                "market",
                "side",
                "size",
                "price",
                "total",
                "fee",
                "fee currency",
                "order type",
            ],
            &[
                "id",
                "time",
                "market",
                "side",
                "size",
                "price",
                "total",
                "fee",
                "feecurrency",
                "type",
            ],
            &["time", "coin", "reward", "notes"],
        ],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    if !r.has("side") {
        return Event::new(
            "staking",
            r.get("time"),
            leg(unsigned(r.get("reward"))?, r.get("coin"))?,
            None,
            None,
        );
    }
    r.check(
        if r.has("order type") {
            "order type"
        } else {
            "type"
        },
        &["market", "limit"],
    )?;
    let unit = if r.has("feecurrency") {
        "feecurrency"
    } else {
        "fee currency"
    };
    trades::fill(r, "market", '/', "time", "size", "total", unit)
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    validation::price(r, event, &r.key("side"), "price")
}
