use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Accointing",
    &[&[
        "timeexecuted",
        "type",
        "boughtquantity",
        "boughtcurrency",
        "soldquantity",
        "soldcurrency",
        "feequantity",
        "feecurrency",
        "classification",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let mut label = r.key("type");
    if !r.get("classification").is_empty() {
        let tag = r.key("classification");
        match (paired::kind(&label)?, paired::kind(&tag)?) {
            (a, b) if a == b => (),
            (
                "deposit",
                "income" | "staking" | "mining" | "interest income" | "airdrop" | "fork"
                | "gift / tip",
            )
            | ("withdrawal", "gift" | "lost" | "donation" | "spend") => label = tag,
            _ => return Err(KIND),
        }
    }
    let pair = paired::Pair::read(
        r,
        (
            "timeexecuted",
            ["boughtquantity", "boughtcurrency"],
            ["soldquantity", "soldcurrency"],
            ["feequantity", "feecurrency"],
            "id",
        ),
    )?;
    pair.event(&label, r.get("walletprovider"))
}
