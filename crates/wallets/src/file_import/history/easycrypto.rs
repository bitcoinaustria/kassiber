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
    let raw = crate::time::table_date(pair.at);
    if raw.ends_with(" UTC") || raw.get(10..).is_some_and(|s| s.contains(['Z', '+', '-'])) {
        return pair.event(&label, "");
    }
    let wall = date(&raw)?;
    let at = super::super::bisq::local_timestamp(
        &wall.trim_end_matches('Z').replace('T', " "),
        "Pacific/Auckland",
    )
    .ok_or(DATE)?;
    paired::Pair { at: &at, ..pair }.event(&label, "")
}
