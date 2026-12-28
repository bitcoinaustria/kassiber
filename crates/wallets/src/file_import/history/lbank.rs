use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "LBank",
    &[&[
        "id",
        "time",
        "token",
        "initial quantity",
        "latest quantity",
        "quantity",
        "type",
        "details",
        "remarks",
    ]],
    decode,
);

fn quantity<'a>(raw: &'a str, token: &str) -> Checked<&'a str> {
    if raw.ends_with(|c: char| c.is_ascii_alphabetic()) {
        let start = raw.len().checked_sub(token.len()).ok_or(AMOUNT)?;
        let (amount, suffix) = raw.split_at_checked(start).ok_or(AMOUNT)?;
        if !suffix.eq_ignore_ascii_case(token) || token.is_empty() || amount.is_empty() {
            return Err(AMOUNT);
        }
        return Ok(amount.trim_end());
    }
    Ok(raw)
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("type", &["deposit"])?;
    use validation::*;
    let token = r.get("token");
    let amount = quantity(r.get("quantity"), token)?;
    equal(
        &calc(
            &decimal(quantity(r.get("latest quantity"), token)?)?,
            '-',
            &decimal(quantity(r.get("initial quantity"), token)?)?,
        )?,
        &decimal(amount)?,
    )?;
    let raw = r.get("time");
    let at = raw.strip_suffix("UTC0").unwrap_or(raw).trim_end();
    movements::event("deposit", at, amount, token, None, r.get("id"))
}
