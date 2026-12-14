//! Derived quantities are local to the preview. Neither prices nor movements
//! enter the book, and an unknown valuation stays absent.
use super::{identifier, plain, Result};
use crate::sdk::{self, Action, AssetClass, Output, Response};
use num_bigint::BigInt;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub use sdk::ui::Position;
fn decimal(n: &BigInt, scale: u8) -> String {
    let magnitude = n.magnitude().to_string();
    let mut digits = format!("{magnitude:0>width$}", width = usize::from(scale) + 1);
    if scale > 0 {
        digits.insert(digits.len() - usize::from(scale), '.');
        digits.truncate(digits.trim_end_matches('0').trim_end_matches('.').len());
    }
    if n.sign() == num_bigint::Sign::Minus {
        digits.insert(0, '-');
    }
    digits
}

fn timestamp(s: &str) -> Result<OffsetDateTime> {
    if !plain(s, 40)
        || s.split_once('.')
            .is_some_and(|(_, f)| f.bytes().take_while(u8::is_ascii_digit).count() > 9)
    {
        return Err("Invalid timestamp");
    }
    OffsetDateTime::parse(s, &Rfc3339).map_err(|_| "Expected RFC 3339 timestamp")
}

pub(super) fn check(extension: &str, action: &Action, result: &Response) -> Result<Vec<Position>> {
    if (!result.tables.is_empty() && !action.outputs.contains(&Output::Tables))
        || (result.artifact.is_some() && !action.outputs.contains(&Output::Artifact))
        || ((!result.assets.is_empty() || !result.movements.is_empty())
            && !action.outputs.contains(&Output::Portfolio))
    {
        return Err("Undeclared extension output");
    }
    result
        .artifact_bytes()
        .map_err(|_| "Invalid artifact encoding")?;
    if result.tables.len() > 32
        || result.tables.iter().any(|t| {
            !plain(&t.title, 256)
                || !(1..=64).contains(&t.columns.len())
                || t.rows.len() > 10000
                || t.columns
                    .iter()
                    .any(|c| c.trim().is_empty() || !plain(c, 128))
                || t.rows
                    .iter()
                    .any(|r| r.len() != t.columns.len() || r.iter().any(|c| !plain(c, 4096)))
        })
    {
        return Err("Invalid extension table");
    }
    if result.assets.len() > 4096 || result.movements.len() > 10000 {
        return Err("Portfolio too large");
    }
    let mut assets = HashMap::new();
    for asset in &result.assets {
        if !identifier(&asset.key)
            || !identifier(&asset.symbol)
            || asset.decimals > 18
            || (asset.class == AssetClass::Crypto && asset.decimals != 11)
            || assets.contains_key(&asset.key)
        {
            return Err("Invalid or duplicate instrument, crypto requires 11 decimals");
        }
        let quote = if let Some(q) = &asset.quote {
            let at = timestamp(&q.as_of)?;
            if q.currency.len() != 3
                || !q.currency.bytes().all(|b| b.is_ascii_uppercase())
                || q.price.len() > 64
            {
                return Err("Invalid quote");
            }
            let price = sdk::units(&q.price, 18).map_err(|_| "Invalid quote precision")?;
            if price.starts_with('-') || price == "0" {
                return Err("Quote must be positive");
            }
            Some((at, price.parse::<BigInt>().map_err(|_| "Invalid quote")?))
        } else {
            None
        };
        assets.insert(&asset.key, (asset, quote));
    }
    let mut ids = HashSet::new();
    let mut balances = BTreeMap::<_, BigInt>::new();
    for row in &result.movements {
        let (_, quote) = assets.get(&row.asset).ok_or("Unknown instrument")?;
        if !identifier(&row.id)
            || !identifier(&row.account)
            || !identifier(&row.event)
            || !ids.insert((&row.account, &row.id))
        {
            return Err("Invalid movement or duplicate account record");
        }
        let at = timestamp(&row.occurred_at)?;
        if quote.as_ref().is_some_and(|(as_of, _)| at > *as_of) {
            return Err("Quote predates a movement");
        }
        let invalid = "Expected nonzero signed integer units";
        if row.units.len() > 65 {
            return Err(invalid);
        }
        let n = row.units.parse::<BigInt>().map_err(|_| invalid)?;
        if n.to_string() != row.units
            || row.units == "0"
            || row.units.trim_start_matches('-').len() > 64
        {
            return Err(invalid);
        }
        *balances.entry((&row.account, &row.asset)).or_default() += n;
    }
    Ok(balances
        .into_iter()
        .map(|((account, key), units)| {
            let (asset, quote) = &assets[key];
            Position {
                account: account.clone(),
                asset_id: format!("ext:{extension}:{key}"),
                quantity: decimal(&units, asset.decimals),
                market_value: quote
                    .as_ref()
                    .map(|(_, price)| decimal(&(&units * price), asset.decimals + 18)),
                currency: asset.quote.as_ref().map(|q| q.currency.clone()),
            }
        })
        .collect())
}

/// Generic JSON observations for a separate, user-reviewed import. Do not
/// accept arbitrary raw evidence, prices, kinds, or swap relations here.
#[derive(Debug, Serialize)]
pub struct Draft {
    pub id: String,
    pub asset: String,
    pub occurred_at: String,
    pub direction: &'static str,
    pub amount: String,
    pub description: String,
}

pub(super) fn draft(
    manifest: &sdk::Manifest,
    digest: &str,
    source: &str,
    result: &Response,
) -> Result<Vec<Draft>> {
    let mut symbols = HashSet::new();
    let mut assets = HashMap::new();
    for asset in &result.assets {
        if asset.class != AssetClass::Crypto
            || !symbols.insert(&asset.symbol)
            || !kassiber_wallets::file_import::assets::accepts_crypto_ticker(&asset.symbol)
        {
            return Err("Draft requires distinct, supported crypto tickers");
        }
        assets.insert(&asset.key, &asset.symbol);
    }
    let first = result.movements.first().ok_or("Empty import draft")?;
    result
        .movements
        .iter()
        .map(|m| {
            let n = m
                .units
                .parse::<i64>()
                .ok()
                .and_then(i64::checked_abs)
                .ok_or("Draft amount exceeds the book limit")?;
            let direction = match (m.event.as_str(), m.units.starts_with('-')) {
                ("deposit", false) => "inbound",
                ("withdrawal", true) => "outbound",
                _ => return Err("Draft permits only signed deposits and withdrawals"),
            };
            if m.account != first.account {
                return Err("Draft contains multiple accounts");
            }
            Ok(Draft {
                id: format!("ext:{source}:{}:{}:{}", manifest.id, m.account, m.id),
                asset: assets[&m.asset].clone(),
                occurred_at: m.occurred_at.clone(),
                direction,
                amount: decimal(&BigInt::from(n), 11),
                description: format!(
                    "Extension {} {} sha256 {} instrument {}",
                    manifest.id, manifest.version, digest, m.asset
                ),
            })
        })
        .collect()
}
