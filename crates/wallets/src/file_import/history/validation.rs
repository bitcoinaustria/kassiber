//! Reconcile independent execution fields before reducing a provider record
//! to two legs. Never use a market estimate or historical valuation as price.
use super::*;

pub(super) fn calc(a: &PriceNumber, op: char, b: &PriceNumber) -> Checked<PriceNumber> {
    river::arithmetic(a, b, op).map_err(|_| AMOUNT)
}

pub(super) fn equal(a: &PriceNumber, b: &PriceNumber) -> Checked<()> {
    if river::truth(&calc(a, '-', b)?) {
        return Err(AMOUNT);
    }
    Ok(())
}

pub(super) fn execution(base: &Leg, quote: &Leg, raw: &str) -> Checked<()> {
    if !super::super::settlement::agrees(
        &decimal(&base.qty)?,
        &decimal(unsigned(raw)?)?,
        &decimal(&quote.qty)?,
        &quote.asset,
    )
    .map_err(|_| AMOUNT)?
    {
        return Err(AMOUNT);
    }
    Ok(())
}

pub(super) fn check_net_amount(gross: &str, charge: &str, received: &str) -> Checked<()> {
    let magnitude = |raw| river::abs(decimal(raw)?).map_err(|_| AMOUNT);
    let fee = if charge.is_empty() {
        decimal("0")?
    } else {
        decimal(unsigned(charge)?)?
    };
    equal(&calc(&magnitude(gross)?, '-', &fee)?, &magnitude(received)?)
}

pub(super) fn oriented<'a>(event: &'a Event, side: &str) -> Checked<(&'a Leg, &'a Leg)> {
    let (incoming, outgoing) = legs(event)?;
    match side {
        "buy" | "buy_limit" => Ok((incoming, outgoing)),
        "sell" | "sell_limit" => Ok((outgoing, incoming)),
        _ => Err(KIND),
    }
}

pub(super) fn total(event: &Event, quote: &Leg, side: &str, total: &str) -> Checked<()> {
    let fee = event.fee.as_ref().map_or("0", |l| l.qty.as_str());
    let op = if side == "buy" { '+' } else { '-' };
    equal(
        &calc(&decimal(&quote.qty)?, op, &decimal(fee)?)?,
        &decimal(unsigned(total)?)?,
    )
}

pub(super) fn legs(event: &Event) -> Checked<(&Leg, &Leg)> {
    Ok((
        event.incoming.as_ref().ok_or(AMOUNT)?,
        event.outgoing.as_ref().ok_or(AMOUNT)?,
    ))
}

pub(super) fn price(r: &Input<'_>, event: &Event, side: &str, field: &str) -> Checked<()> {
    if event.kind == "trade" {
        let (base, quote) = oriented(event, side)?;
        if r.has(field) {
            execution(base, quote, r.get(field))?
        }
    }
    Ok(())
}
