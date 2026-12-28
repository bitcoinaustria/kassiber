use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Cryptopia",
    &[
        &[
            "#",
            "currency",
            "amount",
            "status",
            "type",
            "transaction",
            "conf.",
            "timestamp",
        ],
        &[
            "#",
            "currency",
            "amount",
            "fee",
            "status",
            "transactionid",
            "address",
            "timestamp",
        ],
    ],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let unit = r.get("currency");
    r.check("status", &["confirmed", "complete", "completed"])?;
    let event = if r.has("transactionid") {
        let charge = cost(r.get("fee"), unit)?;
        statements::transfer(
            "withdrawal",
            r.get("timestamp"),
            principal(r.leg("amount", "currency")?, &charge)?,
            charge,
        )?
    } else {
        r.check("type", &["deposit"])?;
        statements::movement("deposit", r.get("timestamp"), r.get("amount"), unit, None)?
    };
    Ok(event.reference(r.get("#")))
}
