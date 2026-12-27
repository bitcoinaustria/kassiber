use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Helium",
    &[&[
        "block",
        "date",
        "type",
        "transaction_hash",
        "hnt_amount",
        "hnt_fee",
        "usd_oracle_price",
        "payer",
        "payee",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date");
    r.check("type", &["rewards_v1"])?;
    if cost(r.get("hnt_fee"), "HNT")?.is_some() {
        return Err(FEE);
    }
    let event = statements::movement("mining", at, r.get("hnt_amount"), "HNT", None)?;
    Ok(event.reference(r.get("transaction_hash")))
}
