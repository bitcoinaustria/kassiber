use super::*;

pub(super) const PROVIDER: Provider = Provider {
    specializes_river: true,
    ..Provider::new(
        "AdaLite",
        &[&[
            "date",
            "type",
            "transaction id",
            "sent amount",
            "sent currency",
            "received amount",
            "received currency",
            "fee amount",
            "fee currency",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("type", &["received", "sent", "reward awarded"])?;
    let label = r.key("type");
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["received amount", "received currency"],
            ["sent amount", "sent currency"],
            ["fee amount", "fee currency"],
            "transaction id",
        ),
    )?;
    pair.event(&label, "")
}
