use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Robinhood",
    &[&[
        "id",
        "created_at",
        "currency_code",
        "transfer_type",
        "amount",
        "network",
        "network_fee",
        "state",
        "blockchain_txn_id",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("state", &["succeeded"])?;
    let kind = match r.key("transfer_type").as_str() {
        "withdrawal" => "withdrawal",
        "deposit" => "deposit",
        _ => return Err(KIND),
    };
    let code = r.get("currency_code");
    let event = statements::movement(
        kind,
        r.get("created_at"),
        r.get("amount"),
        code,
        cost(r.get("network_fee"), code)?,
    )?;
    Ok(event.reference(r.get("id")))
}
