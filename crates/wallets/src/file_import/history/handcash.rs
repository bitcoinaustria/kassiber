use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "HandCash",
    &[&[
        "createdat",
        "type",
        "transactionid",
        "satoshiamount",
        "satoshifees",
        "fiatcurrencycode",
        "participants",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let bsv = |raw: &str| -> Checked<String> {
        let sats = raw.parse::<u64>().map_err(|_| AMOUNT)?;
        Ok(format!("{}.{:08}", sats / 100_000_000, sats % 100_000_000))
    };
    let amount = bsv(r.get("satoshiamount"))?;
    let charge = fee(&bsv(r.get("satoshifees"))?, "BSV")?;
    let kind = match ty.as_str() {
        "send" => "withdrawal",
        "receive" if charge.is_none() => "deposit",
        _ => return Err(KIND),
    };
    let event = statements::movement(kind, r.get("createdat"), &amount, "BSV", charge)?;
    Ok(event.reference(r.get("transactionid")))
}
