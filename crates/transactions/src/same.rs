//! When two rows tell the same movement. Every comparison between sources
//! uses this one rule: files with files, files with the book, a tax tool with
//! the accounts it lists, an exchange's API sync with all of them, and a held
//! row with the book it is counted in (`metadata`).
//!
//! Two different exchanges never tell one movement. Otherwise the asset, the
//! direction and a near amount make two rows alike. What tells them for sure
//! is a shared id, or one source at one instant. The rest is held.

/// A day, and two hours for clocks that do not agree.
pub const WINDOW: i64 = 26 * 3_600_000_000;
/// The eighth decimal, the last one most exports write.
pub const EIGHTH: i64 = 1000;

pub fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// "Kraken" and "Kraken Pro" can be one account. "Bitcoin" and "Bitcoin.de"
/// only share a common word.
pub fn same_name(a: &str, b: &str) -> bool {
    let start = if a.len() < b.len() { a } else { b };
    a == b && !a.is_empty()
        || start.len() >= 4
            && !matches!(start, "bitcoin" | "wallet" | "crypto")
            && (a.starts_with(b) || b.starts_with(a))
}

/// The exchange a provider's, an account's or a wallet kind's name stands
/// for, if any.
pub fn exchange(name: &str) -> Option<&'static str> {
    use kassiber_custody::interpretation::platforms::KINDS;
    let name = plain(name);
    KINDS.iter().copied().find(|kind| same_name(&name, kind))
}

/// Two different exchanges never hold one account, whatever their rows say.
pub fn apart(a: Option<&str>, b: Option<&str>) -> bool {
    a.is_some() && b.is_some() && a != b
}

pub fn opposite(direction: &str) -> &'static str {
    if direction == "inbound" {
        "outbound"
    } else {
        "inbound"
    }
}

/// A row's quantity with its fee in, out and as stated: sources disagree.
pub fn amounts(amount: i64, fee: i64) -> [i64; 3] {
    [
        amount,
        amount.saturating_add(fee),
        amount.saturating_sub(fee),
    ]
}

/// One amount, or one of them rounded to the decimals the other has. A
/// rounding that would change the amount noticeably is another amount.
pub fn alike(a: i64, b: i64) -> bool {
    let unit = |amount: i64| {
        let mut unit = 1i64;
        while let Some(next) = unit.checked_mul(10).filter(|next| amount % next == 0) {
            unit = next;
        }
        unit
    };
    if a <= 0 || b <= 0 {
        return false;
    }
    let apart = (a - b).abs();
    apart < EIGHTH || {
        let unit = unit(a).max(unit(b));
        apart < unit && unit <= a.min(b) / 10_000
    }
}

pub fn near(a: &[i64], b: &[i64]) -> bool {
    a.iter().any(|a| b.iter().any(|b| alike(*a, *b)))
}

pub struct Movement {
    pub at: i64,
    pub asset: String,
    pub direction: String,
    pub amounts: [i64; 3],
    pub transfer: bool,
}

impl Movement {
    pub fn new(
        at: i64,
        asset: String,
        direction: String,
        [amount, fee]: [i64; 2],
        kind: &str,
    ) -> Self {
        Self {
            at,
            asset,
            direction,
            amounts: amounts(amount, fee),
            transfer: matches!(kind, "" | "deposit" | "withdrawal"),
        }
    }

    /// Whether both could be one movement, by time and amount.
    pub fn fits(&self, other: &Self) -> bool {
        (self.at - other.at).abs() <= WINDOW && near(&self.amounts, &other.amounts)
    }
}

/// Whether a tax tool's account can be the one another source tells. A
/// wallet's own history is no exchange's: coins that only pass through it
/// arrive at the exchange with the same amount.
pub fn one_account(tool: Option<&str>, other: Option<&str>) -> bool {
    !apart(tool, other.or(Some("wallet")))
}

/// One row of the book, as far as another may repeat it.
pub struct Row {
    pub movement: Movement,
    /// A tax tool told it, or a table the user matched: neither says whose
    /// clock it kept.
    pub tool: bool,
    pub exchange: Option<&'static str>,
    pub external_id: String,
}

impl Row {
    /// Whether two stored rows may be one movement. Only a tax tool or a table
    /// keeps a clock of its own; two other sources agree on the instant.
    pub fn may_repeat(&self, other: &Self) -> bool {
        let hash = |id: &str| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit());
        let (a, b) = (&self.external_id, &other.external_id);
        let own_ids =
            hash(a) && hash(b) || self.exchange.is_some() && self.exchange == other.exchange;
        let accounts = match (self.tool, other.tool) {
            (true, false) => one_account(self.exchange, other.exchange),
            (false, true) => one_account(other.exchange, self.exchange),
            _ => !apart(self.exchange, other.exchange),
        };
        let tool = self.tool || other.tool;
        accounts
            && self.movement.asset == other.movement.asset
            && self.movement.direction == other.movement.direction
            && self.movement.fits(&other.movement)
            && (tool
                || self.movement.at == other.movement.at
                    && !(own_ids && !a.is_empty() && !b.is_empty() && !a.eq_ignore_ascii_case(b)))
    }
}

#[test]
fn names_and_amounts_that_mean_the_same() {
    for (a, b, same) in [
        ("Kraken", "kraken", true),
        ("Kraken Pro", "Kraken", true),
        ("Bitcoin.de", "Bitcoin", false),
        ("Ledger", "", false),
        ("BTC", "BTCPay", false),
    ] {
        assert_eq!(same_name(&plain(a), &plain(b)), same, "{a} {b}");
        assert_eq!(same_name(&plain(b), &plain(a)), same, "{b} {a}");
    }
    for (account, kind, differ) in [
        ("Kraken Pro", "bitstamp", true),
        ("Kraken Pro", "kraken", false),
        ("My first account", "kraken", false),
        ("Bitcoin.de", "bitcoinde", false),
    ] {
        assert_eq!(
            apart(exchange(account), exchange(kind)),
            differ,
            "{account}"
        );
    }
    let unit = 100_000_000_000;
    for (a, b, same) in [
        (2 * unit / 100, 2 * unit / 100 + 999, true),
        // 1.2345678912 as 1.23456789, 2100.123456 as 2100.12.
        (123_456_789_120, 123_456_789_000, true),
        (210_012_345_600_000, 210_012_000_000_000, true),
        // One satoshi more, and 0.0234 against 0.02 or 0.03.
        (2 * unit / 100, 2 * unit / 100 + 1000, false),
        (2_340_000_000, 2_000_000_000, false),
        (2_340_000_000, 3_000_000_000, false),
        (0, 0, false),
    ] {
        assert_eq!(near(&[a], &[b]), same, "{a} {b}");
        assert_eq!(near(&[b], &[a]), same, "{b} {a}");
    }
    // One states the fee, the other took it off.
    assert!(near(
        &amounts(unit, unit / 100),
        &amounts(unit - unit / 100, 0)
    ));
}
