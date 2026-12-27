use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Bittrex",
    &[&[
        "date", "currency", "type", "address", "memo/tag", "txid", "amount",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let kind = movements::transfer(&ty);
    let at = r.get("date");
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("currency"),
        None,
        r.get("txid"),
    )
}
