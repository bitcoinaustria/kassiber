use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Paxful",
    &[&[
        "time",
        "type",
        "transaction_id",
        "trade_hash",
        "amount",
        "currency",
        "crypto_amount",
        "crypto_currency",
        "balance_crypto",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let ty = r.key("type");
    let time = r.get("time");
    let event = match ty.as_str() {
        "cryptocurrency purchased" => {
            let amount = r.unsigned_leg("crypto_amount", "crypto_currency")?;
            let currency = r.get("currency").to_ascii_uppercase();
            if tax_platform::ticker(&currency) != tax_platform::Ticker::Fiat {
                return Err(AMOUNT);
            }
            let raw = r.get("amount");
            let symbol = match currency.as_str() {
                "AUD" => "A$",
                "USD" => "$",
                "EUR" => "€",
                "GBP" => "£",
                _ => "",
            };
            let cash = raw.strip_prefix(symbol).unwrap_or(raw).trim();
            let quote = leg(&trades::ungroup(unsigned(cash)?)?, &currency)?;
            trades::trade("buy", time, amount, quote, None)?
        }
        "sent out" => statements::transfer(
            "withdrawal",
            time,
            r.leg("crypto_amount", "crypto_currency")?,
            None,
        )?,
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("transaction_id")))
}
