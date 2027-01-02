use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Binance.US",
    &[&[
        "time",
        "category",
        "operation",
        "transaction id",
        "primary asset",
        "realized amount for primary asset",
        "base asset",
        "quote asset",
        "fee asset",
        "realized amount for fee asset",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let fee = fee(
        r.get("realized amount for fee asset")
            .strip_prefix('-')
            .unwrap_or(r.get("realized amount for fee asset")),
        r.get("fee asset"),
    )?;
    let at = r.get("time");
    let action = r.key("operation");
    let event = match action.as_str() {
        "buy" | "sell" if r.key("category") == "spot trading" => {
            let base = r.get("realized amount for base asset");
            let quote = r.get("realized amount for quote asset");
            // Realized amounts are signed wallet changes. Check the debit
            // and receipt before leg() converts both to magnitudes.
            if base.starts_with('-') != (action == "sell")
                || quote.starts_with('-') != (action == "buy")
            {
                return Err(AMOUNT);
            }
            trades::trade(
                &action,
                at,
                leg(base, r.get("base asset"))?,
                leg(quote, r.get("quote asset"))?,
                fee,
            )?
        }
        _ => {
            let kind = match action.as_str() {
                "deposit" => "deposit",
                "withdrawal" => "withdrawal",
                "staking rewards" => "staking",
                "referral commission" => "income",
                _ => return Err(KIND),
            };
            statements::movement(
                kind,
                at,
                r.get("realized amount for primary asset"),
                r.get("primary asset"),
                fee,
            )?
        }
    };
    Ok(event.reference(r.get("transaction id")))
}
