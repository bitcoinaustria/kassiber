use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Coinbase",
    &[
        &[
            "timestamp",
            "transaction type",
            "quantity transacted",
            "asset",
            "subtotal",
            "total (inclusive of fees and/or spread)",
            "fees and/or spread",
        ],
        &[
            "timestamp",
            "transaction type",
            "quantity transacted",
            "asset",
            "subtotal",
            "total (inclusive of fees)",
            "fees",
        ],
    ],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("timestamp");
    let asset = r.get("asset");
    let qty = r.get("quantity transacted");
    let action = r.key("transaction type");
    let kind = match action.as_str() {
        "buy" | "advanced trade buy" | "advance trade buy" => "buy",
        "sell" | "advanced trade sell" | "advance trade sell" => "sell",
        "receive" | "deposit" | "pro withdrawal" => "deposit",
        "send" | "withdrawal" | "pro deposit" => "withdrawal",
        "coinbase earn" | "learning reward" | "coinbase referral" | "coinbase rewards"
        | "reward income" | "rewards income" => "income",
        "interest payout" => "interest income",
        "staking income" => "staking",
        "donation" => "donation",
        _ => return Err(KIND),
    };
    let code = match (r.get("price currency"), r.get("spot price currency")) {
        ("", v) | (v, "") => v,
        _ => return Err(AMOUNT),
    };
    let (total, fees) = if r.has("fees and/or spread") {
        if r.has("fees") || r.has("total (inclusive of fees)") {
            return Err(FEE);
        }
        (
            "total (inclusive of fees and/or spread)",
            "fees and/or spread",
        )
    } else {
        ("total (inclusive of fees)", "fees")
    };
    let event = match kind {
        "buy" | "sell" => {
            if kind == "buy" {
                unsigned(qty)?;
            }
            if tax_platform::ticker(code) != tax_platform::Ticker::Fiat {
                return Err(AMOUNT);
            }
            let total = trades::money(r.get(total), code)?;
            let sub = trades::money(r.get("subtotal"), code)?;
            let fee = trades::money(unsigned(r.get(fees))?, code)?;
            let difference =
                river::arithmetic(&decimal(total)?, &decimal(sub)?, '-').map_err(|_| FEE)?;
            let fee = decimal(fee)?;
            // Reports round the subtotal and fee independently. Accept
            // only a rounding discrepancy, never an inverted cash leg.
            let delta =
                river::arithmetic(&river::abs(difference.clone()).map_err(|_| FEE)?, &fee, '-')
                    .map_err(|_| FEE)?;
            let excess =
                river::arithmetic(&river::abs(delta).map_err(|_| FEE)?, &decimal("0.01")?, '-')
                    .map_err(|_| FEE)?;
            if river::positive(&excess).map_err(|_| FEE)?
                || (river::truth(&difference)
                    && (river::positive(&difference).map_err(|_| FEE)? != (kind == "buy")
                        || !river::truth(&fee)))
            {
                return Err(FEE);
            }
            trades::trade(kind, at, leg(qty, asset)?, leg(total, code)?, None)?
        }
        _ => {
            if !r.get(fees).is_empty() && river::truth(&decimal(trades::money(r.get(fees), code)?)?)
            {
                return Err(FEE);
            }
            if matches!(kind, "withdrawal" | "donation") {
                Event::new(kind, at, None, leg(qty, asset)?, None)?
            } else {
                Event::new(kind, at, leg(unsigned(qty)?, asset)?, None, None)?
            }
        }
    };
    Ok(event.reference(r.get("id")))
}
