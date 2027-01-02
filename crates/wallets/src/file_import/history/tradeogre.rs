use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "TradeOgre",
    &[&[
        "date",
        "coin",
        "txid",
        "amount",
        "fee",
        "address",
        "payment id",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let charge = cost(r.get("fee"), r.get("coin"))?;
    let amount = leg(r.get("amount"), r.get("coin"))?;
    Event::new(
        "withdrawal",
        r.get("date"),
        None,
        principal(amount, &charge)?,
        charge,
    )
    .map(|event| event.reference(r.get("txid")))
}
