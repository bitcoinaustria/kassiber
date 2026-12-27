use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Gravity",
    &[&[
        "transaction id",
        "from account",
        "to account",
        "date utc",
        "transaction type",
        "status",
        "amount",
        "currency",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let amount = r.get("amount");
    let currency = r.get("currency");
    r.check("status", &["completed", "complete", "success"])?;
    let credit = match r.key("transaction type").as_str() {
        "deposit" => true,
        "withdrawal" => false,
        _ => return Err(KIND),
    };
    let event = legacy::movement(
        r.get("date utc"),
        credit,
        leg(unsigned(amount)?, currency)?,
        None,
    )?;
    Ok(event.reference(r.get("transaction id")))
}
