use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Easy Crypto",
    &[&[
        "date",
        "order id",
        "type",
        "from symbol",
        "from amount",
        "to symbol",
        "to amount",
        "fiat value",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("type", &["buy", "sell", "trade", "exchange"])?;
    let label = r.key("type");
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["to amount", "to symbol"],
            ["from amount", "from symbol"],
            ["", ""],
            "order id",
        ),
    )?;
    pair.event(&label, "")
}
