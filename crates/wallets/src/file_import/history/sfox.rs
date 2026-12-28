use super::*;

pub(super) const PROVIDER: Provider = Provider {
    check: Some(check),
    ..Provider::new(
        "sFOX",
        &[&[
            "orderid",
            "orderdate",
            "action",
            "assetpair",
            "quantity",
            "asset",
            "pricecurrency",
            "principalamount",
            "fees",
            "total",
        ]],
        decode,
    )
};

fn order_date(raw: &str) -> Checked<String> {
    if !raw.contains("GMT") {
        return date(raw);
    }
    // The numeric GMT offset is authoritative. The parenthesized name is localised.
    static STAMP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let stamp = STAMP.get_or_init(|| regex::Regex::new(
        r"^(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) ([A-Z][a-z]{2}) ([0-9]{2}) ([0-9]{4}) ([0-9]{2}:[0-9]{2}:[0-9]{2}) GMT([+-][0-9]{2})([0-5][0-9])(?: \([^()]+\))?$",
    ).unwrap());
    let c = stamp.captures(raw).ok_or(DATE)?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| *m == &c[1])
    .ok_or(DATE)?
        + 1;
    date(&format!(
        "{}-{month:02}-{}T{}{}:{}",
        &c[3], &c[2], &c[4], &c[5], &c[6]
    ))
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let event = trades::trade(
        &r.key("action"),
        &order_date(r.get("orderdate"))?,
        r.unsigned_leg("quantity", "asset")?,
        r.unsigned_leg("principalamount", "pricecurrency")?,
        cost(r.get("fees"), r.get("pricecurrency"))?,
    )?;
    Ok(event.reference(r.get("orderid")))
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("action");
    let (base, quote) = oriented(event, &side)?;
    total(event, quote, &side, r.get("total"))?;
    if !r
        .get("assetpair")
        .eq_ignore_ascii_case(&format!("{}{}", base.asset, quote.asset))
    {
        return Err(AMOUNT);
    }
    let price = "unitprice";
    if r.has(price) {
        execution(base, quote, r.get(price))?;
    }
    Ok(())
}
