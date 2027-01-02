use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Neon Wallet",
    &[&[
        "to", "from", "txid", "time", "amount", "symbol", "type", "id",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let kind = movements::transfer(&ty);
    let at = &movements::timestamp(r.get("time"), |stamp| r.local_time(stamp))?;
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("symbol"),
        None,
        r.get("txid"),
    )
}
