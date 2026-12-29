//! Reports that give both legs explicitly. Never substitute a tax valuation
//! or a wallet balance for an absent counter-leg.
use super::*;

pub(super) fn kind(label: &str) -> Checked<&'static str> {
    Ok(match label {
        "trade" | "exchange" | "buy" | "sell" => "trade",
        "receive" | "received" | "received funds" | "deposit" | "crypto_deposit"
        | "fiat_deposit" | "in" => "deposit",
        "send" | "sent" | "sent funds" | "withdrawal" | "crypto_withdrawal" | "fiat_withdrawal"
        | "out" => "withdrawal",
        "interest" | "interest_payment" => "interest income",
        "staking" | "staking-reward" | "staking_reward" | "reward awarded" => "staking",
        "mining" => "mining",
        "fork" => "fork",
        "airdrop" => "airdrop",
        "income" | "dividend" | "referral" | "reward" => "income",
        "gift-received" => "gift / tip",
        "gift-sent" => "gift",
        "charity-sent" => "donation",
        "spend" | "cost" => "spend",
        "lost" => "lost",
        _ => return Err(KIND),
    })
}

/// Two explicit legs. A tax valuation is never a missing counter-leg.
pub(super) struct Pair<'a> {
    pub at: &'a str,
    pub incoming: Option<Leg>,
    pub outgoing: Option<Leg>,
    pub charge: Option<Leg>,
    pub id: &'a str,
}

impl<'a> Pair<'a> {
    pub fn read(
        r: &Input<'a>,
        (at, buy, sell, charge, id): (&str, [&str; 2], [&str; 2], [&str; 2], &str),
    ) -> Checked<Self> {
        Ok(Self {
            at: r.get(at),
            incoming: r.unsigned_leg(buy[0], buy[1])?,
            outgoing: r.unsigned_leg(sell[0], sell[1])?,
            charge: r.fee(charge[0], charge[1])?,
            id: r.get(id),
        })
    }

    /// A shared transaction hash can pay multiple wallets. Match on the
    /// wallet named on the side that moved, keeping its name out of normalized rows.
    pub fn wallet_event(self, label: &str, from: &str, to: &str) -> Checked<Event> {
        if !from.is_empty() && !to.is_empty() && from != to {
            return Err(ACCOUNT);
        }
        let wallet = match (&self.incoming, &self.outgoing) {
            (Some(_), None) => to,
            (None, Some(_)) => from,
            _ if from.is_empty() => to,
            _ => from,
        };
        self.event(label, &account_key(wallet)?)
    }

    pub fn event(self, label: &str, venue: &str) -> Checked<Event> {
        let Self {
            at,
            incoming,
            outgoing,
            charge,
            id,
        } = self;
        let kind = kind(label)?;
        let fiat = |leg: &Option<Leg>| {
            leg.as_ref()
                .is_some_and(|l| tax_platform::ticker(&l.asset) == tax_platform::Ticker::Fiat)
        };
        if (label == "buy" && fiat(&incoming)) || (label == "sell" && fiat(&outgoing)) {
            return Err(KIND);
        }

        Event::new(kind, at, incoming, outgoing, charge).map(|e| e.reference(id).venue(venue))
    }
}
