use super::*;

pub(super) const PROVIDER: Provider = Provider {
    specializes_river: true,
    ..Provider::new(
        "Koinly",
        &[
            &[
                "date",
                "type",
                "sending wallet",
                "receiving wallet",
                "sent amount",
                "sent currency",
                "received amount",
                "received currency",
                "fee amount",
                "fee currency",
            ],
            &[
                "date (utc)",
                "type",
                "from wallet id",
                "to wallet id",
                "from amount",
                "from currency",
                "to amount",
                "to currency",
                "fee amount",
                "fee currency",
                "deleted",
            ],
        ],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let mut label = r.key("type");
    let pair = paired::Pair::read(r, {
        let bulk = r.has("date (utc)");
        if r.has("date") == bulk {
            return Err(DATE);
        }
        r.check("deleted", &["", "false", "0", "no"])?;
        let tag = r.key(if bulk { "tag" } else { "label" });
        if !tag.is_empty() {
            match (paired::kind(&label)?, paired::kind(&tag)?) {
                (
                    "deposit",
                    "staking" | "income" | "mining" | "interest income" | "airdrop" | "fork",
                )
                | ("withdrawal", "spend" | "lost" | "donation") => label = tag,
                _ => return Err(KIND),
            }
        }
        if bulk {
            (
                "date (utc)",
                ["to amount", "to currency"],
                ["from amount", "from currency"],
                ["fee amount", "fee currency"],
                "id (read-only)",
            )
        } else {
            (
                "date",
                ["received amount", "received currency"],
                ["sent amount", "sent currency"],
                ["fee amount", "fee currency"],
                "txhash",
            )
        }
    })?;
    pair.event(&label, "")
}
