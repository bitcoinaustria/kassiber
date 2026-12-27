use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Paxful",
    &[&[
        "time",
        "type",
        "transaction_id",
        "trade_hash",
        "amount",
        "currency",
        "crypto_amount",
        "crypto_currency",
        "balance_crypto",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let time = r.get("time");
    let amount = r.leg("crypto_amount", "crypto_currency")?;
    let event = match ty.as_str() {
        "cryptocurrency purchased" => {
            trades::trade("buy", time, amount, r.leg("amount", "currency")?, None)?
        }
        "sent out" => statements::transfer("withdrawal", time, amount, None)?,
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("transaction_id")))
}
