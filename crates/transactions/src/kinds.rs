//! What a transaction's kind already says about it.

/// Outbound kinds that only say that coins left the wallet.
const PLAIN_SENDS: &[&str] = &[
    "",
    "withdrawal",
    "withdraw",
    "send",
    "sent",
    "transfer",
    "transfer_out",
    "unknown",
];
/// Payments as LND, Core Lightning and Phoenix record them. The node knows
/// that it paid, not what for.
const LIGHTNING_PAYMENTS: &[&str] = &["lnd_pay", "cln_pay", "ln_pay", "lightning_sent"];
/// `transaction_kinds.INBOUND_KIND_TO_RP2_TYPE` keys: kinds that name how
/// the coins were acquired.
const ACQUISITIONS: &[&str] = &[
    "buy",
    "airdrop",
    "hardfork",
    "hard_fork",
    "income",
    "interest",
    "lending_interest",
    "mining",
    "mining_reward",
    "routing_income",
    "staking",
    "wages",
    CUSTOMER_PAYMENT,
];

/// A customer paid the owner's business. The coins are an acquisition at
/// their value on receipt; the revenue is business income, which no crypto
/// income category or form field states (docs/reference/tax.md#customer-payments-and-refunds).
pub const CUSTOMER_PAYMENT: &str = "customer_payment";
/// The owner's business paid a customer back: a disposal like any payment,
/// and less revenue on that day.
pub const REFUND: &str = "refund";

/// The kinds the owner can choose, each with the direction it classifies.
pub const CHOICES: &[(&str, &str)] = &[
    ("airdrop", "inbound"),
    ("buy", "inbound"),
    (CUSTOMER_PAYMENT, "inbound"),
    ("deposit", "inbound"),
    ("hardfork", "inbound"),
    ("income", "inbound"),
    ("interest", "inbound"),
    ("lending_interest", "inbound"),
    ("mining", "inbound"),
    ("staking", "inbound"),
    ("wages", "inbound"),
    ("donation", "outbound"),
    ("gift", "outbound"),
    ("lost", "outbound"),
    (REFUND, "outbound"),
    ("sell", "outbound"),
    ("spend", "outbound"),
    ("stolen", "outbound"),
    ("withdrawal", "outbound"),
];

/// The direction a chosen kind classifies, `None` for a kind nobody can choose.
pub fn direction(kind: &str) -> Option<&'static str> {
    CHOICES
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, d)| *d)
}

/// Whether nobody has said yet what this movement was: a plain receipt or
/// send, or a Lightning invoice or payment as the node recorded it. `kind`
/// is trimmed and lower case.
pub fn unclassified(inbound: bool, kind: &str) -> bool {
    if inbound {
        !ACQUISITIONS.contains(&kind)
    } else {
        PLAIN_SENDS.contains(&kind) || LIGHTNING_PAYMENTS.contains(&kind)
    }
}
