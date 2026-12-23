//! Approximate prices for the coins Kraken has none of, from DefiLlama's
//! public charts (docs/reference/price-history.md).
//!
//! Two dollar prices a day, turned into euro with the book's own Bitcoin
//! prices. Every request covers a fixed span since 2017, so that none tells
//! when the book first held a coin.
use super::*;
use kassiber_pydecimal::Context;

pub const PROVIDER: &str = "defillama";
const CHART: &str = "https://coins.llama.fi/chart/coingecko:";
/// A euro token, for the euro rate after the bundled Bitcoin prices end.
const EURO: &str = "euro-coin";
/// 2017-01-01; DefiLlama has next to nothing older.
const FIRST: i64 = 1_483_228_800;
const STEP: i64 = DAY / 2;
/// The most prices one request may ask for.
const SPAN: i64 = 500;

/// DefiLlama's name for the coin a code means. The table holds only codes that
/// mean one coin: no other coin of that code comes near it in size, or it is
/// a delisted or renamed one entered by hand.
fn coin_id(asset: &str) -> Option<&'static str> {
    include_str!("../../data/coin_ids.csv")
        .lines()
        .filter_map(|line| line.split_once(','))
        .find_map(|(code, id)| (code == asset).then_some(id))
}
impl Need {
    /// Whether approximate prices can be asked for at all.
    pub fn approximate(&self) -> bool {
        self.pair
            .split_once('-')
            .is_some_and(|(asset, _)| coin_id(asset).is_some())
    }
}

/// Unix seconds and US dollars.
type Quote = (i64, Decimal);
struct Quotes {
    pair: String,
    since: i64,
    prices: Vec<Quote>,
}
/// What one press brought. A failure keeps the coins read before it.
pub struct Approximate {
    coins: Vec<Quotes>,
    euro: Vec<Quote>,
    pub error: Option<AppError>,
}
impl Approximate {
    pub fn is_empty(&self) -> bool {
        self.coins.iter().all(|coin| coin.prices.is_empty())
    }
}

fn chart(get: &mut Get<'_>, id: &str, now: i64) -> Result<Vec<Quote>> {
    let invalid = || upstream("DefiLlama returned no readable prices");
    let mut quotes = Vec::new();
    for start in (FIRST..now).step_by((SPAN * STEP) as usize) {
        let reply = get(
            false,
            &format!("{CHART}{id}?start={start}&span={SPAN}&period=12h"),
            None,
        )?;
        if reply.status == 429 {
            return Err(
                AppError::new("rate_limited", "DefiLlama limits price requests").retryable(true),
            );
        }
        if reply.status != 200 {
            return Err(upstream(&format!(
                "DefiLlama answered the price request with HTTP {}",
                reply.status
            )));
        }
        let payload = std::str::from_utf8(&reply.body)
            .ok()
            .and_then(|raw| kassiber_pytext::loads(raw).ok())
            .ok_or_else(invalid)?;
        let coins = field(&payload, "coins").ok_or_else(invalid)?;
        // A span before the coin existed is empty.
        let Some(coin) = field(coins, &format!("coingecko:{id}")) else {
            continue;
        };
        let Some(Value::List(prices)) = field(coin, "prices") else {
            return Err(invalid());
        };
        for price in prices {
            let at = field(price, "timestamp").map(py_str);
            let at = at.and_then(|at| at.parse::<i64>().ok());
            let usd = field(price, "price")
                .and_then(|usd| kassiber_pydecimal::finite_price(&py_str(usd)).ok());
            if let (Some(at), Some(usd)) = (at, usd) {
                if usd > Decimal::zero() && (FIRST..=now).contains(&at) {
                    quotes.push((at, usd));
                }
            }
        }
    }
    quotes.sort_by_key(|(at, _)| *at);
    quotes.dedup_by_key(|(at, _)| *at);
    Ok(quotes)
}

pub(super) fn read(get: &mut Get<'_>, needs: &[Need], now: i64) -> Approximate {
    let mut found = Approximate {
        coins: Vec::new(),
        euro: Vec::new(),
        error: None,
    };
    let result = (|| -> Result<()> {
        if needs.iter().any(|need| need.pair.ends_with("-EUR")) {
            found.euro = chart(get, EURO, now)?;
        }
        for need in needs {
            let id = need
                .pair
                .split_once('-')
                .and_then(|(asset, _)| coin_id(asset));
            let prices = match id {
                Some(id) => chart(get, id, now)?,
                None => Vec::new(),
            };
            found.coins.push(Quotes {
                pair: need.pair.clone(),
                since: need.since,
                prices,
            });
        }
        Ok(())
    })();
    found.error = result.err();
    found
}

/// US dollars per euro at `at`: from the book's Bitcoin prices of one moment in
/// both currencies, at most a week old, else from the euro token.
fn dollars_per_euro(conn: &Connection, euro: &[Quote], at: i64) -> Result<Option<Decimal>> {
    let context = Context::RP2;
    let bounds = [at - 7 * DAY, at].map(|at| time::epoch(at).unwrap_or_default());
    let both: Option<(String, String)> = conn
        .prepare_cached(
            "SELECT u.rate_exact,e.rate_exact FROM rates_cache u
             JOIN rates_cache e ON e.pair='BTC-EUR' AND e.timestamp=u.timestamp AND e.source=u.source
             WHERE u.pair='BTC-USD' AND u.timestamp BETWEEN ? AND ?
               AND u.rate_exact IS NOT NULL AND e.rate_exact IS NOT NULL
             ORDER BY u.timestamp DESC LIMIT 1",
        )
        .map_err(sql_error)?
        .query_row([&bounds[0], &bounds[1]], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(sql_error)?;
    let implied = both.and_then(|(usd, eur)| {
        let price = |raw: &str| kassiber_pydecimal::finite_price(raw).ok();
        price(&usd)?.div(&price(&eur)?, &context).ok()
    });
    let token = || {
        let next = euro.partition_point(|(time, _)| *time <= at);
        let (time, usd) = euro.get(next.checked_sub(1)?)?;
        (at - time <= 2 * DAY).then(|| usd.clone())
    };
    // The euro has stayed well inside this range; anything else is no euro rate.
    let plausible = |rate: &Decimal| {
        let limit = |raw| kassiber_pydecimal::finite_price(raw).ok();
        limit("0.8").is_some_and(|low| *rate > low) && limit("1.6").is_some_and(|high| *rate < high)
    };
    Ok(implied.or_else(token).filter(plausible))
}

/// Stores the prices in the caller's transaction, only where no better source
/// has one in the half day before, and says per pair what became of it. A
/// better price after it helps no transaction in between.
pub fn store(conn: &Connection, found: &Approximate) -> Result<Value> {
    let context = Context::RP2;
    let fetched_at = time::iso_now();
    let mut rows = Vec::new();
    for coin in &found.coins {
        let in_euro = coin.pair.ends_with("-EUR");
        let (mut count, mut first, mut last) = (0, None, None);
        for (at, usd) in coin.prices.iter().filter(|(at, _)| *at >= coin.since) {
            let near = [at - STEP, *at].map(|at| time::epoch(at).unwrap_or_default());
            let better: bool = conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM rates_cache WHERE pair=?1
                     AND timestamp BETWEEN ?2 AND ?3 AND source<>?4)",
                )
                .map_err(sql_error)?
                .query_row(params![coin.pair, near[0], near[1], PROVIDER], |r| r.get(0))
                .map_err(sql_error)?;
            if better {
                continue;
            }
            let rate = if in_euro {
                dollars_per_euro(conn, &found.euro, *at)?
                    .and_then(|euro| usd.div(&euro, &context).ok())
            } else {
                Some(usd.clone())
            };
            let (Some(rate), Some(timestamp)) = (rate, time::epoch(*at)) else {
                continue;
            };
            // More digits than the source has would only look exact.
            let digits = rate.adjusted() - 7;
            let rate = rate
                .quantize(digits, &context)
                .and_then(|rate| rate.to_fixed_string())
                .map_err(|_| upstream("DefiLlama returned no readable prices"))?;
            upsert(
                conn,
                &Sample {
                    pair: &coin.pair,
                    timestamp: &timestamp,
                    rate: &rate,
                    source: PROVIDER,
                    fetched_at: &fetched_at,
                    granularity: Some("coarse"),
                    method: Some("chart_api"),
                    ..Sample::default()
                },
            )?;
            count += 1;
            first.get_or_insert_with(|| timestamp.clone());
            last = Some(timestamp);
        }
        if count > 0 {
            invalidate(conn, &coin.pair)?;
        }
        let status = match (count > 0, coin.prices.is_empty()) {
            (true, _) => "loaded",
            (false, false) => "no_prices",
            (false, true) => "not_listed",
        };
        rows.push(dict([
            ("pair", s(coin.pair.as_str())),
            ("status", s(status)),
            ("samples", Value::from(count)),
            ("first_timestamp", optional(first.as_deref())),
            ("last_timestamp", optional(last.as_deref())),
        ]));
    }
    Ok(Value::List(rows))
}

/// Drops approximate prices where a better source has one by now, and takes
/// the coin's approximate prices off its transactions, except those the owner
/// accepted: the next processing gives each the newest price before it.
pub(super) fn retire(conn: &Connection, pair: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM rates_cache AS a WHERE a.pair=?1 AND a.source=?2 AND EXISTS(
           SELECT 1 FROM rates_cache b WHERE b.pair=a.pair AND b.source<>a.source
             AND b.timestamp BETWEEN strftime('%Y-%m-%dT%H:%M:%SZ',a.timestamp,'-12 hours')
                                 AND a.timestamp)",
        [pair, PROVIDER],
    )
    .map_err(sql_error)?;
    conn.execute(
        &format!(
            "{UNPRICE} WHERE pricing_pair=?1 AND pricing_provider=?2
             AND fiat_price_source='rates_cache' AND pricing_review_accepted_price IS NULL"
        ),
        [pair, PROVIDER],
    )
    .map_err(sql_error)?;
    Ok(())
}

#[cfg(test)]
mod tests;
