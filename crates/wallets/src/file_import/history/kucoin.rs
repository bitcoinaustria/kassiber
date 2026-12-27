use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "KuCoin",
        &[
            &[
                "tradecreatedat",
                "symbol",
                "side",
                "size",
                "funds",
                "fee",
                "feecurrency",
                "liquidity",
            ],
            &[
                "filled time",
                "order id",
                "symbol",
                "side",
                "filled amount",
                "filled volume",
                "fee",
                "fee currency",
                "tax",
            ],
        ],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    if !r.has("side") {
        return Err(KIND);
    }
    if r.has("ordertype") {
        r.check(
            "ordertype",
            &["market", "limit", "limit_stop", "market_stop"],
        )?;
    }
    if r.has("filled time") {
        if !r.get("tax").is_empty() && river::truth(&decimal(r.get("tax"))?) {
            return Err(FEE);
        }
        trades::fill(
            r,
            "symbol",
            '-',
            "filled time",
            "filled amount",
            "filled volume",
            "fee currency",
        )
    } else {
        trades::fill(
            r,
            "symbol",
            '-',
            "tradecreatedat",
            "size",
            "funds",
            "feecurrency",
        )
    }
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    validation::price(
        r,
        event,
        &r.key("side"),
        if r.has("filled time") {
            "avg. filled price"
        } else {
            "price"
        },
    )
}
