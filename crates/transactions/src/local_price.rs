//! Local market prices for comparisons: the latest cached quote at or before
//! a moment, at most a day old. Nothing is requested or written, and a
//! statement price never fills in for a market quote.
use crate::sql::error;
use kassiber_custody::{codec, components::review};
use kassiber_envelope::{s, AppError};
use kassiber_pydecimal::{finite_price, Context, Decimal, Rounding};
use kassiber_store::rusqlite::{params, Connection};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, AppError>;

pub fn ctx() -> Context {
    Context::new(360, Rounding::HalfEven)
}

pub fn number(raw: &str) -> Option<Decimal> {
    finite_price(raw).ok().filter(Decimal::is_positive)
}
pub fn fixed(n: &Decimal) -> String {
    n.normalize(&ctx())
        .and_then(|v| v.to_fixed_string())
        .unwrap_or_else(|_| n.to_string())
}
pub fn units(msat: i64) -> Decimal {
    Decimal::from(msat)
        .div(&Decimal::from(100_000_000_000_i64), &ctx())
        .expect("fixed scale")
}
pub fn ratio(a: &Decimal, b: &Decimal) -> Option<Decimal> {
    a.div(b, &ctx()).ok()
}
pub fn worth(rate: &Decimal, msat: i64) -> Option<Decimal> {
    rate.mul(&units(msat), &ctx()).ok()
}
pub fn premium(rate: &Decimal, spot: &Decimal) -> Option<Decimal> {
    rate.sub(spot, &ctx())
        .ok()?
        .mul(&Decimal::from(100_i64), &ctx())
        .ok()?
        .div(spot, &ctx())
        .ok()
}
pub fn rounded(n: &Decimal) -> String {
    n.to_fixed_places(2, Rounding::HalfEven)
        .expect("bounded comparison")
}
pub fn instant(raw: &str) -> Option<i64> {
    review::instant_micros(&codec::to_json(&s(raw)))
        .ok()
        .flatten()
}

#[derive(Clone)]
pub struct Quote {
    pub rate: Decimal,
    pub timestamp: String,
    /// Where the price came from; names outside the known list are `other_local`.
    pub source: &'static str,
    pub granularity: &'static str,
}
const SOURCES: &[&str] = &[
    "manual",
    "kraken-csv",
    "coinbase-exchange",
    "mempool",
    "coingecko",
];
fn quote(rate: &str, timestamp: &str, source: &str, granularity: &str) -> Option<Quote> {
    Some(Quote {
        rate: number(rate)?,
        timestamp: timestamp.into(),
        source: SOURCES
            .iter()
            .find(|name| **name == source)
            .unwrap_or(&"other_local"),
        granularity: match granularity {
            "minute" => "minute",
            "hour" | "hourly" => "hour",
            "day" | "daily" => "day",
            _ => "unknown",
        },
    })
}

// Sort the events first so hundreds of trades share the same day window.
// Keep a single active window per asset pair, even for long minute histories.
#[derive(Default)]
pub struct Cache(BTreeMap<String, (String, BTreeMap<i64, Quote>)>);
impl Cache {
    pub fn sample(
        &mut self,
        conn: &Connection,
        asset: &str,
        currency: &str,
        at: &str,
    ) -> Result<Option<Quote>> {
        let (Some(t), Some(day)) = (instant(at), at.get(..10)) else {
            return Ok(None);
        };
        // Liquid Bitcoin shares BTC's benchmark. Keep the observed ticker on
        // the event and allow other assets to use their own cached quotes.
        let base = if kassiber_store::assets::is_bitcoin(asset) {
            "BTC"
        } else {
            asset
        };
        let pair = format!("{base}-{currency}");
        let (loaded, series) = self.0.entry(pair.clone()).or_default();
        if loaded != day {
            series.clear();
            *loaded = day.into();
            let mut query = conn
                .prepare_cached(
                    "SELECT timestamp,rate_exact,source,granularity FROM rates_cache
                 WHERE pair=?1 AND timestamp>=date(?2,'-3 days') AND timestamp<date(?2,'+3 days')
                 AND rate_exact IS NOT NULL
                 ORDER BY (source='manual') DESC,fetched_at DESC,rowid DESC",
                )
                .map_err(error)?;
            let mut cursor = query.query(params![pair, day]).map_err(error)?;
            while let Some(row) = cursor.next().map_err(error)? {
                let ts: String = row.get(0).map_err(error)?;
                let Some(when) = instant(&ts) else { continue };
                if series.contains_key(&when) {
                    continue;
                }
                let price: String = row.get(1).map_err(error)?;
                let source: String = row.get(2).map_err(error)?;
                let gran: Option<String> = row.get(3).map_err(error)?;
                if let Some(q) = quote(&price, &ts, &source, gran.as_deref().unwrap_or_default()) {
                    series.insert(when, q);
                }
            }
        }
        Ok(series
            .range(t.saturating_sub(86_400_000_000)..=t)
            .next_back()
            .map(|(_, q)| q.clone()))
    }
}
