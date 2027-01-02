use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Exodus",
    &[&[
        "date",
        "type",
        "outamount",
        "outcurrency",
        "inamount",
        "incurrency",
        "feeamount",
        "feecurrency",
        "outtxid",
        "intxid",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let label = r.key("type");
    let id = match label.as_str() {
        "deposit" => "intxid",
        "withdrawal" => "outtxid",
        "exchange" => "orderid",
        _ => return Err(KIND),
    };
    unsigned(r.get("inamount"))?;
    let fee_amount = r.get("feeamount");
    paired::Pair {
        at: r.get("date"),
        incoming: r.leg("inamount", "incurrency")?,
        outgoing: r.leg("outamount", "outcurrency")?,
        charge: fee(
            fee_amount.strip_prefix('-').unwrap_or(fee_amount),
            r.get("feecurrency"),
        )?,
        id: r.get(id),
    }
    .event(&label, "")
}
