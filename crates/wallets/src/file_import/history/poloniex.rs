use super::*;

pub(super) const PROVIDER: Provider = Provider {
    owns_status: |headers| headers.iter().any(|c| river::column(c) == "fee deducted"),
    check: Some(check),
    ..Provider::new(
        "Poloniex",
        &[
            &[
                "date",
                "currency",
                "amount",
                "fee deducted",
                "amount - fee",
                "address",
                "status",
            ],
            &[
                "date",
                "market",
                "type",
                "category",
                "amount",
                "total",
                "order number",
                "base total less fee",
                "quote total less fee",
                "fee currency",
                "fee total",
            ],
        ],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date");
    if r.has("fee deducted") {
        let (status, hash) = r.get("status").split_once(':').ok_or(STATUS)?;
        let hash = hash.trim();
        if !status.eq_ignore_ascii_case("complete")
            || matches!(hash, "" | "-")
            || hash.contains(char::is_whitespace)
        {
            return Err(STATUS);
        }
        let unit = r.get("currency");
        return statements::movement(
            "withdrawal",
            at,
            r.get("amount - fee"),
            unit,
            cost(r.get("fee deducted"), unit)?,
        )
        .map(|event| event.reference(hash));
    }
    r.check("category", &["exchange"])?;
    let order = r.get("order number");
    if matches!(order, "" | "-") {
        return Err("missing order number");
    }
    let (base, quote) = r.get("market").split_once('/').ok_or(AMOUNT)?;
    trades::trade(
        &r.key("type"),
        at,
        leg(unsigned(r.get("amount"))?, base)?,
        leg(unsigned(r.get("total"))?, quote)?,
        r.fee("fee total", "fee currency")?,
    )
    .map(|event| event.reference(order))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if r.has("fee deducted") {
        check_net_amount(
            r.get("amount"),
            r.get("fee deducted"),
            r.get("amount - fee"),
        )?;
    }
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("type");
    let (base, quote) = oriented(event, &side)?;
    for (leg, field) in [
        (base, "base total less fee"),
        (quote, "quote total less fee"),
    ] {
        let fee = event
            .fee
            .as_ref()
            .filter(|l| l.asset == leg.asset)
            .map_or("0", |l| l.qty.as_str());
        check_net_amount(&leg.qty, fee, r.get(field))?;
    }
    let price = "price";
    if r.has(price) {
        execution(base, quote, r.get(price))?;
    }
    Ok(())
}
