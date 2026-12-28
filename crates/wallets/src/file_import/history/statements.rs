//! Statements whose fee convention, unit or execution status is specific
//! to the provider.
use super::*;

pub(super) fn transfer(
    kind: &str,
    at: &str,
    amount: Option<Leg>,
    fee: Option<Leg>,
) -> Checked<Event> {
    match kind {
        "withdrawal" | "spend" => Event::new(
            if kind == "spend" {
                "spend"
            } else {
                "withdrawal"
            },
            at,
            None,
            amount,
            fee,
        ),
        "deposit" => Event::new("deposit", at, amount, None, fee),
        "income" => Event::new("income", at, amount, None, fee),
        "mining" => Event::new("mining", at, amount, None, fee),
        "staking" => Event::new("staking", at, amount, None, fee),
        "interest" => Event::new("interest income", at, amount, None, fee),
        "airdrop" => Event::new("airdrop", at, amount, None, fee),
        _ => Err(KIND),
    }
}

pub(super) fn gross(receipt: Option<Leg>, charge: &Option<Leg>) -> Checked<Option<Leg>> {
    let Some(mut receipt) = receipt else {
        return Err(AMOUNT);
    };
    if let Some(cost) = charge {
        if cost.asset != receipt.asset {
            return Err(FEE);
        }
        let PriceNumber::Finite(total) =
            river::arithmetic(&decimal(&receipt.qty)?, &decimal(&cost.qty)?, '+')
                .map_err(|_| FEE)?
        else {
            return Err(FEE);
        };
        receipt.qty = total.to_fixed_string().map_err(|_| FEE)?;
    }
    Ok(Some(receipt))
}

pub(super) fn movement(
    kind: &str,
    time: &str,
    raw: &str,
    asset: &str,
    fee: Option<Leg>,
) -> Checked<Event> {
    if !matches!(kind, "withdrawal" | "spend") {
        unsigned(raw)?;
    }
    transfer(kind, time, leg(raw, asset)?, fee)
}
