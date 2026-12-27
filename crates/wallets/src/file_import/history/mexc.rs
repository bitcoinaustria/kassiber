use super::*;

pub(super) const PROVIDER: Provider = Provider {
    owns_status: |_| true,
    ..Provider::new(
        "MEXC",
        &[
            &[
                "status",
                "time",
                "crypto",
                "network",
                "deposit amount",
                "txid",
                "progress",
            ],
            &[
                "status",
                "time",
                "crypto",
                "network",
                "request amount",
                "settlement amount",
                "txid",
                "trading fee",
                "withdrawal address",
            ],
        ],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let (kind, amount, charge) = if r.has("settlement amount") {
        r.check("status", &["withdrawal successful"])?;
        let settlement = decimal(unsigned(r.get("settlement amount"))?)?;
        let paid = decimal(unsigned(r.get("trading fee"))?)?;
        let total = river::arithmetic(&settlement, &paid, '+').map_err(|_| FEE)?;
        if river::truth(
            &river::arithmetic(&total, &decimal(r.get("request amount"))?, '-').map_err(|_| FEE)?,
        ) {
            return Err(FEE);
        }
        let charge = r.fee("trading fee", "crypto")?;
        ("withdrawal", "settlement amount", charge)
    } else {
        r.check("status", &["credited successfully"])?;

        ("deposit", "deposit amount", None)
    };
    let at = r.get("time");
    movements::event(
        kind,
        at,
        r.get(amount),
        r.get("crypto"),
        charge,
        r.get("txid"),
    )
}
