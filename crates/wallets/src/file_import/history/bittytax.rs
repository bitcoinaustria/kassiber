use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "BittyTax",
    &[&[
        "type",
        "buy quantity",
        "buy asset",
        "sell quantity",
        "sell asset",
        "fee quantity",
        "fee asset",
        "wallet",
        "timestamp",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let label = r.key("type");
    let pair = paired::Pair::read(
        r,
        (
            "timestamp",
            ["buy quantity", "buy asset"],
            ["sell quantity", "sell asset"],
            ["fee quantity", "fee asset"],
            "tx id",
        ),
    )?;
    pair.event(&label, r.get("wallet"))
}
