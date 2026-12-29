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
    let bulk = r.has("date (utc)");
    let pair = paired::Pair::read(r, {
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
    let (from, to) = if bulk {
        (r.get("from wallet id"), r.get("to wallet id"))
    } else {
        (r.get("sending wallet"), r.get("receiving wallet"))
    };
    if !from.is_empty() && !to.is_empty() && from != to {
        return Err(ACCOUNT);
    }
    let wallet = match (&pair.incoming, &pair.outgoing) {
        (Some(_), None) => to,
        (None, Some(_)) => from,
        _ if from.is_empty() => to,
        _ => from,
    };
    pair.event(&label, &account_key(wallet)?)
}
