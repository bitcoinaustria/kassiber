use super::*;

pub(super) const PROVIDER: Provider = Provider {
    specializes_river: true,
    ..Provider::new(
        "Eternl",
        &[&[
            "date",
            "txtype",
            "txhash",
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
    r.check("txtype", &["received funds", "sent funds"])?;
    let label = r.key("txtype");
    let pair = paired::Pair::read(
        r,
        (
            "date",
            ["received amount", "received currency"],
            ["sent amount", "sent currency"],
            ["fee amount", "fee currency"],
            "txhash",
        ),
    )?;
    pair.event(&label, "")
}
