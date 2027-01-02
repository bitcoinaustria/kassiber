use super::*;

pub(super) const PROVIDER: Provider = Provider::new(
    "Crypto.com",
    &[&[
        "timestamp (utc)",
        "transaction kind",
        "currency",
        "amount",
        "to currency",
        "to amount",
        "native currency",
        "native amount",
    ]],
    decode,
);

fn decode(r: &Input<'_>) -> Checked<Event> {
    let at = r.get("timestamp (utc)");
    let action = r.key("transaction kind");
    let qty = r.get("amount");
    let from = r.leg("amount", "currency")?;
    let to = r.leg("to amount", "to currency")?;
    unsigned(r.get("to amount"))?;
    let event = match action.as_str() {
        "crypto_exchange"
        | "crypto_viban_exchange"
        | "crypto_to_van_sell_order"
        | "trading.limit_order.crypto_wallet.exchange"
            if qty.starts_with('-') =>
        {
            Event::new("trade", at, to, from, None)?
        }
        "crypto_purchase"
        | "viban_purchase"
        | "recurring_buy_order"
        | "trading.crypto_purchase.google_pay" => {
            // Native Amount is a reporting valuation, even on a purchase.
            // Only a cash debit and an explicit coin receipt establish cost.
            if !qty.starts_with('-')
                || !from.as_ref().is_some_and(|leg| {
                    tax_platform::ticker(&leg.asset) == tax_platform::Ticker::Fiat
                })
                || !to.as_ref().is_some_and(|leg| {
                    matches!(
                        tax_platform::ticker(&leg.asset),
                        tax_platform::Ticker::Bitcoin | tax_platform::Ticker::Crypto
                    )
                })
            {
                return Err(AMOUNT);
            }
            Event::new("trade", at, to, from, None)?
        }
        "crypto_withdrawal" | "crypto_payment" if qty.starts_with('-') && to.is_none() => {
            Event::new(
                if action == "crypto_payment" {
                    "spend"
                } else {
                    "withdrawal"
                },
                at,
                None,
                from,
                None,
            )?
        }
        _ if to.is_none() => {
            unsigned(qty)?;
            let kind = match action.as_str() {
                "crypto_deposit" | "exchange_to_crypto_transfer" => "deposit",
                "crypto_earn_interest_paid" | "crypto_earn_extra_interest_paid" => {
                    "interest income"
                }
                "mco_stake_reward"
                | "finance.dpos.compound_interest.crypto_wallet"
                | "finance.dpos.non_compound_interest.crypto_wallet" => "staking",
                "referral_bonus" | "campaign_reward" | "supercharger_reward_to_app_credited" => {
                    "income"
                }
                _ => return Err(KIND),
            };
            Event::new(kind, at, from, None, None)?
        }
        _ => return Err(KIND),
    };
    Ok(event.reference(r.get("transaction hash")))
}
