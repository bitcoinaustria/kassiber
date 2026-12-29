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
    let mut event = statements::movement("mining", at, r.get("hnt_amount"), "HNT", None)?;
    if !r.get("payee").is_empty() {
        event.venue = account_key(r.get("payee"))?;
    }
    Ok(event.reference(r.get("transaction_hash")))
}

// An anonymous reward could be any named payee of the same transaction.
pub(super) fn mixed_payees<'a>(input: &Input<'a>, seen: &mut BTreeMap<&'a str, bool>) -> bool {
    let hash = input.get("transaction_hash");
    let named = !input.get("payee").is_empty();
    !hash.is_empty() && seen.insert(hash, named).is_some_and(|prior| prior != named)
}
