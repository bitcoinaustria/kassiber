//! Spot executions. Trade side determines the order of the two assets.
//! An inclusive total is already the cash consideration after fees.
use super::*;

/// Only for layouts with documented comma grouping. A lone comma with
/// three digits and no decimal point remains ambiguous.
pub(super) fn ungroup(raw: &str) -> Checked<std::borrow::Cow<'_, str>> {
    if !raw.contains(',') {
        return Ok(raw.into());
    }
    if raw.len() > 80 || !river::grouped(raw, false) {
        return Err(AMOUNT);
    }
    Ok(raw.replace(',', "").into())
}

pub(super) fn purchase(side: &str) -> Checked<bool> {
    match side {
        "buy" | "buy_limit" => Ok(true),
        "sell" | "sell_limit" => Ok(false),
        _ => Err(KIND),
    }
}

pub(super) fn trade(
    side: &str,
    at: &str,
    base: Option<Leg>,
    quote: Option<Leg>,
    charge: Option<Leg>,
) -> Checked<Event> {
    let (incoming, outgoing) = if purchase(side)? {
        (base, quote)
    } else {
        (quote, base)
    };
    Event::new("trade", at, incoming, outgoing, charge)
}

pub(super) fn money<'a>(raw: &'a str, code: &str) -> Checked<&'a str> {
    let signless = raw.strip_prefix('-').unwrap_or(raw);
    let symbol = match code {
        "EUR" => "€",
        "GBP" => "£",
        "USD" => "$",
        _ => "",
    };
    let raw = signless.strip_prefix(symbol).unwrap_or(signless);
    decimal(raw)?;
    unsigned(raw)
}

pub(super) fn cash(raw: &str) -> Checked<(&str, &str)> {
    let raw = raw.strip_prefix('-').unwrap_or(raw);
    for (symbol, code) in [("€", "EUR"), ("£", "GBP"), ("$", "USD")] {
        if let Some(q) = raw.strip_prefix(symbol) {
            return Ok((unsigned(q.trim())?, code));
        }
    }
    let (q, code) = raw.split_once(' ').ok_or(AMOUNT)?;
    if tax_platform::ticker(code) != tax_platform::Ticker::Fiat {
        return Err(AMOUNT);
    }
    Ok((unsigned(q)?, code))
}

pub(super) fn fill(
    r: &Input<'_>,
    pair: &str,
    split: char,
    time: &str,
    size: &str,
    funds: &str,
    unit: &str,
) -> Checked<Event> {
    let (base, quote) = r.get(pair).split_once(split).ok_or(AMOUNT)?;
    if quote.contains(split) || r.has("feecurrency") && r.has("fee currency") {
        return Err(AMOUNT);
    }
    trade(
        &r.key("side"),
        r.get(time),
        leg(unsigned(r.get(size))?, base)?,
        leg(unsigned(r.get(funds))?, quote)?,
        r.fee("fee", unit)?,
    )
    .map(|e| e.reference(r.get("id")))
}
