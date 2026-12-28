use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Zelcore",
    &[&[
        "timestamp",
        "txid",
        "chainid",
        "destinationchainid",
        "iserror",
        "amount",
        "asset",
        "swaptokenin",
        "swaptokenout",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("iserror", &["0"])?;
    r.check("asset", &["kda"])?;
    if !r.get("swaptokenin").is_empty() || !r.get("swaptokenout").is_empty() {
        return Err(KIND);
    }
    let raw = r.get("timestamp");
    if raw.len() != 13 || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return Err(DATE);
    }
    let amount = r.get("amount");
    let event = statements::movement(
        if amount.starts_with('-') {
            "withdrawal"
        } else {
            "deposit"
        },
        &epoch(&raw[..10])?,
        amount,
        "KDA",
        None,
    )?;
    Ok(event.reference(r.get("txid")))
}
