//! Closed financial exchange contracts shared by guests and the trusted renderer.
//! All amounts in the exchange file are canonical integer strings.
pub mod invoice;
use kassiber_extension_sdk::{units, Failure, Table};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use time::{Date, Month};

pub type Check<T> = Result<T, Failure>;
pub const SCHEMA: &str = "kassiber.sale.v1";

pub fn require(ok: bool) -> Check<()> {
    ok.then_some(()).ok_or(Failure::InvalidInput)
}
pub fn key(s: &str) -> Check<()> {
    require(
        (1..=64).contains(&s.len())
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
    )
}
pub fn date(s: &str) -> Check<Date> {
    require(
        s.len() == 10
            && s.is_ascii()
            && &s[4..5] == "-"
            && &s[7..8] == "-"
            && s.bytes()
                .enumerate()
                .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit()),
    )?;
    let year = i32::from_str(&s[..4]).map_err(|_| Failure::InvalidInput)?;
    let month = u8::from_str(&s[5..7])
        .ok()
        .and_then(|n| Month::try_from(n).ok())
        .ok_or(Failure::InvalidInput)?;
    let day = u8::from_str(&s[8..]).map_err(|_| Failure::InvalidInput)?;
    require(year > 0)?;
    Date::from_calendar_date(year, month, day).map_err(|_| Failure::InvalidInput)
}

/// A user-selected inclusive reporting date. Guests have no ambient clock.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cutoff {
    pub as_of: String,
}

pub fn scale(currency: &str) -> Check<u8> {
    match currency {
        "BTC" => Ok(11),
        "EUR" | "USD" | "CHF" | "GBP" => Ok(2),
        _ => Err(Failure::Unsupported),
    }
}
pub fn amount(decimal: &str, currency: &str) -> Check<u64> {
    let n = units(decimal, scale(currency)?)?
        .parse::<u64>()
        .map_err(|_| Failure::Overflow)?;
    require(n > 0)?;
    Ok(n)
}
pub fn display(value: i128, currency: &str) -> Check<String> {
    let digits = scale(currency)? as usize;
    let base = 10_u128.pow(digits as u32);
    let n = value.unsigned_abs();
    let sign = if value < 0 { "-" } else { "" };
    Ok(format!("{sign}{}.{:0digits$}", n / base, n % base))
}
pub fn table(title: &str, columns: &[&str]) -> Table {
    Table {
        title: title.into(),
        columns: columns.iter().map(|s| s.to_string()).collect(),
        rows: vec![],
    }
}

mod integer {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(n: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&n.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let s = String::deserialize(d)?;
        let n = s.parse::<u64>().map_err(D::Error::custom)?;
        if s != n.to_string() {
            return Err(D::Error::custom("expected integer units"));
        }
        Ok(n)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub date: String,
    #[serde(with = "integer")]
    pub msat: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Sale {
    pub schema: String,
    pub key: String,
    pub issued: String,
    pub currency: String,
    #[serde(with = "integer")]
    pub net_units: u64,
    #[serde(with = "integer")]
    pub vat_units: u64,
    #[serde(with = "integer")]
    pub due_msat: u64,
    pub receipts: Vec<Receipt>,
    pub voided: Option<String>,
}

impl Sale {
    pub fn gross(&self) -> Check<u64> {
        self.net_units
            .checked_add(self.vat_units)
            .ok_or(Failure::Overflow)
    }
    /// Fixed contractual conversion. Refuse an allocation that would require
    /// rounding the invoiced currency or silently discarding part of a msat.
    pub fn value(&self, msat: u64) -> Check<u64> {
        require(self.due_msat > 0 && msat <= self.due_msat)?;
        let numerator = u128::from(msat) * u128::from(self.gross()?);
        let divisor = u128::from(self.due_msat);
        if !numerator.is_multiple_of(divisor) {
            return Err(Failure::Precision);
        }
        Ok((numerator / divisor) as u64)
    }
    /// Validate even when this file came from a third-party source.
    pub fn validate(&self) -> Check<u64> {
        require(self.schema == SCHEMA && self.due_msat > 0 && self.net_units > 0)?;
        key(&self.key)?;
        date(&self.issued)?;
        scale(&self.currency)?;
        let gross = self.gross()?;
        require(self.currency != "BTC" || self.due_msat == gross)?;
        if let Some(day) = &self.voided {
            date(day)?;
            require(day >= &self.issued && self.receipts.is_empty())?;
        }
        let mut last = &self.issued;
        let mut paid = 0u64;
        for receipt in &self.receipts {
            date(&receipt.date)?;
            require(&receipt.date >= last && receipt.msat > 0)?;
            last = &receipt.date;
            self.value(receipt.msat)?;
            paid = paid.checked_add(receipt.msat).ok_or(Failure::Overflow)?;
            require(paid <= self.due_msat)?;
        }
        Ok(paid)
    }
}
