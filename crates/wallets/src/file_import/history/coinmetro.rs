use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Coinmetro",
    &[&[
        "asset",
        "date",
        "description",
        "amount",
        "fee",
        "pair",
        "other currency",
        "other amount",
        "transaction hash",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date");
    let charge = cost(r.get("fee"), r.get("asset"))?;
    let event = match r.key("description").as_str() {
        "deposit" => statements::transfer(
            "deposit",
            at,
            statements::gross(leg(unsigned(r.get("amount"))?, r.get("asset"))?, &charge)?,
            charge,
        )?,
        "withdrawal" => statements::transfer("withdrawal", at, r.leg("amount", "asset")?, charge)?,
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("transaction hash")))
}
