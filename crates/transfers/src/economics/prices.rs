//! Benchmark each leg independently. A statement price never fills in for a market quote.
use super::*;
use kassiber_pydecimal::{Context, Rounding};

fn ctx() -> Context {
    Context::new(360, Rounding::HalfEven)
}

pub(super) fn number(raw: &str) -> Option<Decimal> {
    finite_price(raw).ok().filter(Decimal::is_positive)
}
pub(super) fn fixed(n: &Decimal) -> String {
    n.normalize(&ctx())
        .and_then(|v| v.to_fixed_string())
        .unwrap_or_else(|_| n.to_string())
}
pub(super) fn units(msat: i64) -> Decimal {
    Decimal::from(msat)
        .div(&Decimal::from(100_000_000_000_i64), &ctx())
        .expect("fixed scale")
}
pub(super) fn ratio(a: &Decimal, b: &Decimal) -> Option<Decimal> {
    a.div(b, &ctx()).ok()
}
pub(super) fn delta(a: &Decimal, b: &Decimal) -> Option<String> {
    a.sub(b, &ctx()).ok().as_ref().map(fixed)
}
pub(super) fn worth(rate: &Decimal, msat: i64) -> Option<Decimal> {
    rate.mul(&units(msat), &ctx()).ok()
}
pub(super) fn premium(rate: &Decimal, spot: &Decimal) -> Option<Decimal> {
    rate.sub(spot, &ctx())
        .ok()?
        .mul(&Decimal::from(100_i64), &ctx())
        .ok()?
        .div(spot, &ctx())
        .ok()
}
pub(super) fn rounded(n: &Decimal) -> String {
    n.to_fixed_places(2, Rounding::HalfEven)
        .expect("bounded comparison")
}
pub(super) fn instant(raw: &str) -> Option<i64> {
    review::instant_micros(&json!(raw)).ok().flatten()
}

#[derive(Clone)]
pub(super) struct Quote {
    pub rate: Decimal,
    pub detail: Json,
}
fn quote(rate: &str, timestamp: &str, source: &str, granularity: &str) -> Option<Quote> {
    let source = match source {
        "manual" | "kraken-csv" | "coinbase-exchange" | "mempool" | "coingecko" => source,
        _ => "other_local",
    };
    let granularity = match granularity {
        "minute" => "minute",
        "hour" | "hourly" => "hour",
        "day" | "daily" => "day",
        _ => "unknown",
    };
    let rate = number(rate)?;
    Some(Quote {
        detail: json!({"rate":fixed(&rate),"timestamp":timestamp,"source":source,"granularity":granularity}),
        rate,
    })
}
pub(super) fn saved(benchmark: &Json) -> Option<Quote> {
    let time = field(benchmark, "timestamp");
    instant(time)?;
    quote(
        field(benchmark, "rate"),
        time,
        field(benchmark, "source"),
        field(benchmark, "granularity"),
    )
}

// Sort the events first so hundreds of trades share the same day window.
// Keep a single active window per asset pair, even for long minute histories.
#[derive(Default)]
pub(super) struct Cache(BTreeMap<String, (String, BTreeMap<i64, Quote>)>);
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

#[derive(Default)]
struct Group {
    count: usize,
    estimates: usize,
    priced: i64,
    sum: Option<Decimal>,
}

/// Compare like denominators only. Average unrounded individual rates.
#[derive(Default)]
pub(super) struct Annual(BTreeMap<[String; 5], Group>);
impl Annual {
    pub fn add(&mut self, event: &Json, percent: Option<Decimal>) {
        let Some(year) = field(event, "occurred_at").get(..4) else {
            return;
        };
        let key = [
            year,
            field(event, "provider"),
            field(event, "kind"),
            field(event, "asset"),
            field(event, "currency"),
        ]
        .map(str::to_owned);
        let g = self.0.entry(key).or_default();
        g.count += 1;
        if event["estimated"] == true {
            g.estimates += 1;
            return;
        }
        if let Some(n) = percent {
            let sum = g.sum.get_or_insert_with(Decimal::zero);
            *sum = sum.add(&n, &ctx()).expect("bounded premiums");
            g.priced += 1;
        }
    }
    pub fn finish(self) -> Vec<Json> {
        self.0.into_iter().rev().map(|([year,provider,kind,asset,currency],g)|{
            let avg=g.sum.and_then(|sum|ratio(&sum,&Decimal::from(g.priced))).as_ref().map(rounded);
            json!({"year":year,"provider":provider,"kind":kind,"asset":asset,"currency":currency,
                "count":g.count,"estimated_count":g.estimates,"priced_count":g.priced,"average_premium_percent":avg})
        }).collect()
    }
}
