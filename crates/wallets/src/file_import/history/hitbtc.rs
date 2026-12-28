use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "HitBTC",
    &[&[
        "date (utc)",
        "operation id",
        "type",
        "amount",
        "transaction hash",
        "main account balance",
        "currency",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let kind = movements::transfer(&ty);
    let at = r.get("date (utc)");
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("currency"),
        None,
        r.get("operation id"),
    )
}
