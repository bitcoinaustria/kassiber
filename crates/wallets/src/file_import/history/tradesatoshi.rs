use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "TradeSatoshi",
    &[&[
        "id",
        "currency",
        "symbol",
        "amount",
        "status",
        "confirmations",
        "txid",
        "timestamp",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let amount = r.get("amount");
    if r.has("address") || r.has("fee") {
        return Err(KIND);
    }
    r.check("status", &["complete", "completed", "confirmed"])?;
    let event = legacy::movement(
        r.get("timestamp"),
        true,
        leg(unsigned(amount)?, r.get("symbol"))?,
        None,
    )?;
    Ok(event.reference(r.get("id")))
}
