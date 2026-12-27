use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Blockchain.com",
    &[&[
        "date_time_utc",
        "transaction_type",
        "asset",
        "quantity_transacted",
        "counter_asset",
        "counter_amount",
        "fee_asset",
        "fee_amount",
        "transaction_id",
        "transaction_hash",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("date_time_utc");
    let base = r.leg("quantity_transacted", "asset")?;
    let quote = r.leg("counter_amount", "counter_asset")?;
    let fee = r.fee("fee_amount", "fee_asset")?;
    let action = r.key("transaction_type");
    let event = match action.as_str() {
        "buy" | "sell" | "swap" => {
            unsigned(r.get("quantity_transacted"))?;
            if (action == "buy"
                && tax_platform::ticker(r.get("asset")) == tax_platform::Ticker::Fiat)
                || (action == "sell"
                    && tax_platform::ticker(r.get("counter_asset")) == tax_platform::Ticker::Fiat)
            {
                return Err(KIND);
            }
            // In this report Asset is received even on a sale.
            Event::new("trade", at, base, principal(quote, &fee)?, fee)?
        }
        "deposit" | "receive" | "rewards" if quote.is_none() => {
            unsigned(r.get("quantity_transacted"))?;
            Event::new(
                if action == "rewards" {
                    "income"
                } else {
                    "deposit"
                },
                at,
                base,
                None,
                fee,
            )?
        }
        "withdrawal" | "send" if base.is_none() => Event::new("withdrawal", at, None, quote, fee)?,
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("transaction_id")))
}
