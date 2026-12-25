//! When two rows tell the same movement. Every comparison between sources
//! uses this one rule: files with files, files with the book, a tax tool with
//! the accounts it lists, and an exchange's API sync with all of them.
//!
//! Two different exchanges never tell one movement. Otherwise the asset, the
//! direction and a near amount make two rows alike. What tells them for sure
//! is a shared id, or one source at one instant. The rest is held.
use super::super::{database_error, integer_or_zero, string, Connection, Fields};
use kassiber_envelope::AppError;
use std::collections::{BTreeMap, BTreeSet};

/// A day, and two hours for clocks that do not agree.
pub(super) const WINDOW: i64 = 26 * 3_600_000_000;
/// The eighth decimal, the last one most exports write.
const EIGHTH: i64 = 1000;

pub(super) fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// "Kraken" and "Kraken Pro" can be one account. "Bitcoin" and "Bitcoin.de"
/// only share a common word.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    let start = if a.len() < b.len() { a } else { b };
    a == b && !a.is_empty()
        || start.len() >= 4
            && !matches!(start, "bitcoin" | "wallet" | "crypto")
            && (a.starts_with(b) || b.starts_with(a))
}

/// The exchange a provider's, an account's or a wallet kind's name stands
/// for, if any.
pub(super) fn exchange(name: &str) -> Option<&'static str> {
    use kassiber_custody::interpretation::platforms::KINDS;
    let name = plain(name);
    KINDS.iter().copied().find(|kind| same_name(&name, kind))
}

/// Two different exchanges never hold one account, whatever their rows say.
pub(super) fn apart(a: Option<&str>, b: Option<&str>) -> bool {
    a.is_some() && b.is_some() && a != b
}

pub(super) fn opposite(direction: &str) -> &'static str {
    if direction == "inbound" {
        "outbound"
    } else {
        "inbound"
    }
}

/// A row's quantity with its fee in, out and as stated: sources disagree.
pub(super) fn amounts(amount: i64, fee: i64) -> [i64; 3] {
    [
        amount,
        amount.saturating_add(fee),
        amount.saturating_sub(fee),
    ]
}

/// One amount, or one of them rounded to the decimals the other has. A
/// rounding that would change the amount noticeably is another amount.
fn alike(a: i64, b: i64) -> bool {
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

pub(super) fn near(a: &[i64], b: &[i64]) -> bool {
    a.iter().any(|a| b.iter().any(|b| alike(*a, *b)))
}

pub(super) struct Movement {
    pub at: i64,
    pub asset: String,
    pub direction: String,
    pub amounts: [i64; 3],
    pub transfer: bool,
}

impl Movement {
    pub(super) fn of(fields: &Fields) -> Result<Option<Self>, AppError> {
        let number = |key| integer_or_zero(fields.get(key));
        let Some(at) = crate::time::instant(&string(fields, "occurred_at"))? else {
            return Ok(None);
        };
        Ok(Some(Self {
            at,
            asset: string(fields, "asset"),
            direction: string(fields, "direction"),
            amounts: amounts(number("amount"), number("fee")),
            transfer: matches!(
                string(fields, "kind").as_str(),
                "" | "deposit" | "withdrawal"
            ),
        }))
    }

    /// Whether both could be one movement, by time and amount.
    pub(super) fn fits(&self, other: &Self) -> bool {
        (self.at - other.at).abs() <= WINDOW && near(&self.amounts, &other.amounts)
    }
}

/// Movements by asset, direction and amount.
#[derive(Default)]
pub(super) struct Lookup(BTreeMap<(String, String), BTreeSet<(i64, usize)>>);

impl Lookup {
    pub(super) fn add(&mut self, index: usize, movement: &Movement) {
        let slot = (movement.asset.clone(), movement.direction.clone());
        let rows = self.0.entry(slot).or_default();
        rows.extend(movement.amounts.map(|amount| (amount, index)));
    }

    /// The movements that way with a near amount, in the order they were added.
    pub(super) fn near(&self, movement: &Movement, direction: &str) -> BTreeSet<usize> {
        let slot = (movement.asset.clone(), direction.to_owned());
        let mut found = BTreeSet::new();
        if let Some(rows) = self.0.get(&slot) {
            for amount in movement.amounts {
                let reach = EIGHTH.max(amount / 5_000);
                let range = (amount - reach, 0)..=(amount + reach, usize::MAX);
                let rows = rows.range(range).filter(|(other, _)| alike(amount, *other));
                found.extend(rows.map(|(_, index)| *index));
            }
        }
        found
    }
}

/// A row of the book as a plan names it: by its id, or, where another file of
/// the same plan brings it, by what it says. It gets its id then.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Twin {
    id: String,
    key: (String, String, String, i64, String),
}

impl Twin {
    /// The row as its importer read it, before it has an id.
    pub(super) fn read(id: String, fields: &Fields) -> Self {
        let text = |key| string(fields, key);
        let amount = integer_or_zero(fields.get("amount"));
        let key = (
            text("occurred_at"),
            text("asset"),
            text("direction"),
            amount,
            text("external_id"),
        );
        Self { id, key }
    }

    pub(super) fn of(conn: &Connection, id: &str) -> Result<Self, AppError> {
        let key = conn
            .prepare_cached(
                "SELECT occurred_at,asset,direction,amount,COALESCE(external_id,'')
                 FROM transactions WHERE id=?",
            )
            .and_then(|mut found| {
                found.query_row([id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
            })
            .map_err(database_error)?;
        let id = id.to_owned();
        Ok(Self { id, key })
    }

    /// Its id in this book. Rows that say the same are taken one by one.
    pub(super) fn find(
        &self,
        conn: &Connection,
        profile: &str,
        taken: &mut BTreeSet<String>,
    ) -> Result<Option<String>, AppError> {
        let (at, asset, direction, amount, external) = &self.key;
        let ids: Vec<String> = conn
            .prepare_cached(
                "SELECT id FROM transactions WHERE profile_id=?1 AND id=?2 UNION ALL
                 SELECT id FROM (SELECT id FROM transactions WHERE profile_id=?1 AND occurred_at=?3
                   AND asset=?4 AND direction=?5 AND amount=?6 AND COALESCE(external_id,'')=?7
                   AND COALESCE(excluded,0)=0 AND id<>?2 ORDER BY rowid)",
            )
            .and_then(|mut found| {
                let key = (profile, &self.id, at, asset, direction, amount, external);
                found.query_map(key, |r| r.get(0))?.collect()
            })
            .map_err(database_error)?;
        Ok(ids.into_iter().find(|id| taken.insert(id.clone())))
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
