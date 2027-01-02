use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "CoinTracker",
    &[&[
        "date",
        "type",
        "transaction id",
        "received quantity",
        "received currency",
        "sent quantity",
        "sent currency",
        "fee amount",
        "fee currency",
        "sent wallet",
        "received wallet",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let label = r.key("type");
    r.check("ignored", &["", "false", "no", "0"])?;
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["received quantity", "received currency"],
            ["sent quantity", "sent currency"],
            ["fee amount", "fee currency"],
            "transaction id",
        ),
    )?;
    pair.wallet_event(&label, r.get("sent wallet"), r.get("received wallet"))
}
