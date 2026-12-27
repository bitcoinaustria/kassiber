//! An export can add a status column without changing any required headings.
//! Validate it before remapping drops it. Fields with a provider-specific
//! lifecycle (e.g. a reversal or an explorer error code) stay with that reader.
use super::{csv, river, tax_platform, AppError, Json, PriceNumber};

/// Only for stated executions with a known gross quote amount. Bound both
/// absolute rounding and the share of the total so even a small trade
/// cannot disappear in a cent of tolerance.
pub(super) fn agrees(
    quantity: &PriceNumber,
    price: &PriceNumber,
    gross: &PriceNumber,
    quote: &str,
) -> Result<bool, AppError> {
    use river::{abs, arithmetic, positive};
    if ![quantity, price, gross]
        .iter()
        .all(|n| matches!(n,PriceNumber::Finite(v) if v.is_positive()))
    {
        return Ok(false);
    }
    let expected = arithmetic(quantity, price, '*')?;
    let gap = abs(arithmetic(&expected, gross, '-')?)?;
    let fiat = tax_platform::ticker(quote) == tax_platform::Ticker::Fiat;
    // A cash total rounded to the currency unit (or cent) is independent
    // of rate precision. Do not extend this allowance to sub-cent totals.
    if let (true, PriceNumber::Finite(total)) = (fiat, gross) {
        let scale = total
            .normalize(&super::CTX)
            .map_err(super::decimal_error)?
            .exponent();
        let whole = matches!(quote, "JPY" | "KRW" | "CLP" | "HUF") && scale >= 0;
        let half_unit = PriceNumber::parse(if whole { "0.5" } else { "0.005" })?;
        if scale >= -2 && !positive(&arithmetic(&gap, &half_unit, '-')?)? {
            return Ok(true);
        }
    }
    let cap = if fiat { "0.01" } else { "0.00000001" };
    let fraction = arithmetic(gross, &PriceNumber::parse("0.001")?, '*')?;
    if positive(&arithmetic(&gap, &fraction, '-')?)? {
        return Ok(false);
    }
    if !positive(&arithmetic(&gap, &PriceNumber::parse(cap)?, '-')?)? {
        return Ok(true);
    }
    // A printed fractional rate can itself be rounded. Allow at most
    // half its last decimal place per unit, still under the relative cap.
    let PriceNumber::Finite(rate) = price else {
        return Ok(false);
    };
    let exp = rate.exponent();
    if !(-40..=-2).contains(&exp) {
        return Ok(false);
    }
    let half = PriceNumber::parse(&format!("5e{}", exp - 1))?;
    Ok(!positive(&arithmetic(
        &gap,
        &arithmetic(quantity, &half, '*')?,
        '-',
    )?)?)
}

enum Field {
    Status,
    Flag(bool),
}

fn field(key: &str) -> Option<Field> {
    Some(match key {
        "status" | "transactionstatus" | "orderstatus" | "tradestatus" | "paymentstatus"
        | "finalstatus" | "state" | "transactionstate" | "orderstate" | "executionstatus" => {
            Field::Status
        }
        "cancelled" | "canceled" | "iscancelled" | "iscanceled" | "failed" | "pending"
        | "reversed" | "isreversed" | "isfailed" | "ispending" | "deleted" | "ignored" => {
            Field::Flag(false)
        }
        "confirmed" | "isconfirmed" | "success" | "completed" => Field::Flag(true),
        _ => return None,
    })
}

fn valid(field: &Field, value: &Json) -> bool {
    if value.is_null() {
        return matches!(field, Field::Flag(false));
    }
    if let Some(b) = value.as_bool() {
        return matches!(field, Field::Flag(expected) if b == *expected);
    }
    let text = match value {
        Json::String(s) => river::column(s),
        Json::Number(v) => v.to_string(),
        _ => return false,
    };
    match field {
        Field::Flag(true) => matches!(text.as_str(), "true" | "1" | "yes" | "y"),
        Field::Flag(false) => matches!(text.as_str(), "" | "false" | "0" | "no" | "n"),
        Field::Status => matches!(
            text.as_str(),
            "complete"
                | "completed"
                | "confirmed"
                | "settled"
                | "executed"
                | "filled"
                | "success"
                | "successful"
                | "succeeded"
                | "finished"
                | "paid"
                | "booked"
                | "done"
                | "abgeschlossen"
                | "ausgeführt"
                | "gebucht"
        ),
    }
}

pub(super) fn flag(name: &str) -> Option<bool> {
    match field(&river::column(name).replace([' ', '_', '-'], "")) {
        Some(Field::Flag(expected)) => Some(expected),
        _ => None,
    }
}

pub(super) fn flag_ok(expected: bool, value: &str) -> bool {
    valid(&Field::Flag(expected), &Json::String(value.to_owned()))
}

fn invalid(number: usize) -> AppError {
    AppError::new(
        "validation",
        format!("Row {number}: unconfirmed transaction status"),
    )
}

/// JSON records may have different fields. Check each original object
/// before projecting only the supported transaction fields.
pub(super) fn object(data: &Json, number: usize) -> Result<(), AppError> {
    if let Some(fields) = data.as_object() {
        for (name, value) in fields {
            let key = river::column(name).replace([' ', '_', '-'], "");
            if field(&key).is_some_and(|field| !valid(&field, value)) {
                return Err(invalid(number));
            }
        }
    }
    Ok(())
}

pub(super) fn check(rows: &[csv::Row], owned: &[&str]) -> Result<(), AppError> {
    let Some(first) = rows.first() else {
        return Ok(());
    };
    for name in &first.headers {
        let header = river::column(name);
        if owned.iter().any(|key| header.eq_ignore_ascii_case(key)) {
            continue;
        }
        let key = header.replace([' ', '_', '-'], "");
        let Some(field) = field(&key) else { continue };
        for (i, row) in rows.iter().enumerate() {
            if !valid(&field, &row.data[name]) {
                return Err(invalid(i + 1));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounding_is_bounded_by_price_precision_and_trade_size() {
        let n = |s| PriceNumber::parse(s).unwrap();
        for (qty, price, total, unit, expected) in [
            ("1000", "0.00001538", "0.01538461", "BTC", true),
            ("1000", "0.00001538", "0.015386", "BTC", false),
            ("0.00001", "99500.00", "1.00", "EUR", true),
            ("0.00001", "99499.00", "1.00", "EUR", false),
            ("0.001", "15000500", "15001", "JPY", true),
            ("0.001", "15000499", "15001", "JPY", false),
            ("10", "33333.33", "333333.33", "EUR", true),
            ("10", "33333.33", "333333.36", "EUR", false),
            ("10000", "0.01", "99", "EUR", false),
        ] {
            assert_eq!(
                agrees(&n(qty), &n(price), &n(total), unit).unwrap(),
                expected
            );
        }
    }
}
