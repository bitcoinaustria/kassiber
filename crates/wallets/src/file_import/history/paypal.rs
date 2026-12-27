use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "PayPal",
    &[&[
        "datetime",
        "transaction type",
        "asset in (quantity)",
        "asset in (currency)",
        "asset out (quantity)",
        "asset out (currency)",
        "transaction fee (quantity)",
        "transaction fee (currency)",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let label = r.key("transaction type");
    let pair = paired::Pair::read(
        r,
        (
            "datetime",
            ["asset in (quantity)", "asset in (currency)"],
            ["asset out (quantity)", "asset out (currency)"],
            ["transaction fee (quantity)", "transaction fee (currency)"],
            "",
        ),
    )?;
    pair.event(&label, "")
}
