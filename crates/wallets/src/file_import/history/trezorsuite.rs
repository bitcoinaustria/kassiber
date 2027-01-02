use super::*;

pub(super) const PROVIDER: Provider = Provider {
    sender_pays: true,
    ..Provider::new(
        "Trezor Suite",
        &[&[
            "timestamp",
            "transaction id",
            "type",
            "amount",
            "amount unit",
            "fee",
            "fee unit",
            "other",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let charge = r.fee("fee", "fee unit")?;
    let kind = movements::transfer(&ty);
    let at = &movements::timestamp(r.get("timestamp"), date)?;
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("amount unit"),
        charge,
        r.get("transaction id"),
    )
}
