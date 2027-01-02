use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "CEX.IO",
    &[&[
        "dateutc",
        "type",
        "amount",
        "symbol",
        "balance",
        "pair",
        "feesymbol",
        "feeamount",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    if ty == "deposit" {
        let comment = r.key("comment");
        let status = comment
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if r.get("balance").is_empty()
            || decimal(r.get("balance")).is_err()
            || !(status.first() == Some(&"confirmed") || status.last() == Some(&"completed"))
            || status
                .iter()
                .any(|s| matches!(*s, "not" | "pending" | "failed" | "cancelled" | "reversed"))
        {
            return Err(STATUS);
        }
    }
    let charge = r.fee("feeamount", "feesymbol")?;
    let amount = r.leg("amount", "symbol")?;
    let event = match ty.as_str() {
        "withdraw" => statements::transfer(
            "withdrawal",
            r.get("dateutc"),
            principal(amount, &charge)?,
            charge,
        )?,
        "deposit" | "staking_accrual" | "referral" => statements::movement(
            match ty.as_str() {
                "deposit" => "deposit",
                "referral" => "income",
                _ => "staking",
            },
            r.get("dateutc"),
            r.get("amount"),
            r.get("symbol"),
            charge,
        )?,
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("")))
}
