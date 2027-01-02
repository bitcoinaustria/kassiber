use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Yoroi",
    &[&[
        "date",
        "type (trade, in or out)",
        "buy amount",
        "buy cur.",
        "sell amount",
        "sell cur.",
        "fee amount (optional)",
        "fee cur. (optional)",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check(
        "type (trade, in or out)",
        &["trade", "in", "out", "deposit", "withdrawal"],
    )?;
    let label = r.key("type (trade, in or out)");
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["buy amount", "buy cur."],
            ["sell amount", "sell cur."],
            ["fee amount (optional)", "fee cur. (optional)"],
            "id",
        ),
    )?;
    pair.event(&label, "")
}
