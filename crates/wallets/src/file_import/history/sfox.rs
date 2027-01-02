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

// sFOX rounds principal, fee and total independently. The total is a
// cross-check only. Never change the execution to make the fields agree.
fn check_total(expected: &PriceNumber, raw: &str) -> Checked<()> {
    use validation::calc;
    let total = decimal(unsigned(raw)?)?;
    let gap = river::abs(calc(expected, '-', &total)?).map_err(|_| AMOUNT)?;
    if !river::truth(&gap) {
        return Ok(());
    }
    let PriceNumber::Finite(value) = &total else {
        return Err(AMOUNT);
    };
    let unit = decimal(&format!("1e{}", value.exponent().min(-8)))?;
    let relative = calc(expected, '*', &decimal("0.001")?)?;
    for bound in [&unit, &relative] {
        if river::positive(&calc(&gap, '-', bound)?).map_err(|_| AMOUNT)? {
            return Err(AMOUNT);
        }
    }
    Ok(())
}

fn check(r: &Input<'_>, event: &Event) -> Checked<()> {
    use validation::*;
    if event.kind != "trade" {
        return Ok(());
    }
    let side = r.key("action");
    let (base, quote) = oriented(event, &side)?;
    check_total(&net_total(event, quote, &side)?, r.get("total"))?;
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
