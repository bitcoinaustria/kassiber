use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Nexo",
    &[&[
        "transaction",
        "type",
        "input currency",
        "input amount",
        "output currency",
        "output amount",
        "date / time (utc)",
        "fee",
        "fee currency",
        "details",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let details = r.key("details");
    if details.split('/').next().map(str::trim) != Some("approved") {
        return Err(STATUS);
    }
    let charge = r.fee("fee", "fee currency")?;
    if ty == "exchange" {
        unsigned(r.get("output amount"))?;
        return Event::new(
            "trade",
            r.get("date / time (utc)"),
            r.leg("output amount", "output currency")?,
            r.leg("input amount", "input currency")?,
            charge,
        )
        .map(|e| e.reference(r.get("transaction")));
    }
    let kind = match ty.as_str() {
        "interest" | "fixed term interest" | "fixedterminterest" => "interest income",
        "airdrop" => "airdrop",
        "bonus" | "referral bonus" | "dividend" => "income",
        "top up crypto" => "deposit",
        k => movements::transfer(k),
    };
    let output = r.get("output amount");
    // A lone dash means the export omitted the second amount.
    if kind != "withdrawal" && output != "-" {
        unsigned(output)?;
    }
    if !output.is_empty()
        && output != "-"
        && (r.get("input currency") != r.get("output currency")
            || r.leg("input amount", "input currency")?.is_none()
            || river::truth(
                &river::arithmetic(
                    &river::abs(decimal(output)?).map_err(|_| AMOUNT)?,
                    &river::abs(decimal(r.get("input amount"))?).map_err(|_| AMOUNT)?,
                    '-',
                )
                .map_err(|_| AMOUNT)?,
            ))
    {
        return Err(AMOUNT);
    }
    let at = r.get("date / time (utc)");
    movements::event(
        kind,
        at,
        r.get("input amount"),
        r.get("input currency"),
        charge,
        r.get("transaction"),
    )
}
