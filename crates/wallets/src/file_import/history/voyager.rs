use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Voyager",
    &[&[
        "timestamp (utc)",
        "internal id",
        "platform id",
        "type",
        "record type",
        "asset",
        "amount",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let kind = match ty.as_str() {
        "income" | "reward" => "income",
        "interest income" => "interest income",
        k => movements::transfer(k),
    };
    let at = r.get("timestamp (utc)");
    movements::event(
        kind,
        at,
        r.get("amount"),
        r.get("asset"),
        None,
        r.get("internal id"),
    )
}
