//! Price history for the coins a book holds, read from Kraken's public
//! hourly archive without downloading it (docs/reference/price-history.md).
//!
//! The archive is one 10 GB ZIP file in several parts. A range request reads
//! its directory (under 1 MB) and then only the files of the coins asked for
//! (at most a few MB each). The weeks after the archive's last quarter come
//! from Kraken's public candles. Kraken sees which coins are asked for; no
//! transaction time, amount or identifier is part of any request.
//!
//! [`needs`] reads the book, [`Client::fetch`] only the network and [`store`]
//! only writes, so a caller can fetch on a thread that has no book.
use super::*;
use csv::Candle;
use kassiber_envelope::get as field;
use kassiber_net::{
    Cancel, Consent, Endpoint, Gate, HttpOptions, HttpRequest, HttpUrl as Url, Request, Subsystem,
    TlsTrust,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

pub mod approximate;

/// The history provider with exact prices, as `rates sync --source` spells it.
pub const PROVIDER: &str = "kraken";
const ARCHIVE: &str = "https://assets.kraken.com/marketing/institutions/Kraken_OHLCVT_Full.zip";
const CANDLES: &str = "https://api.kraken.com/0/public/OHLC";
const DAY: i64 = 86_400;
/// Read-ahead of the archive: covers its whole directory in one request.
const CHUNK: u64 = 1024 * 1024;
/// An hourly file since 2013 is about 7 MB; more is not a price file.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Kraken's own spelling of a coin. `None` for a code that names different
/// coins at different exchanges or at different times: a price of the wrong
/// coin is worse than none, so those stay with the user.
fn kraken_code(asset: &str) -> Option<&str> {
    match asset {
        "BTC" => Some("XBT"),
        "DOGE" => Some("XDG"),
        // LUNA is Terra Classic at Kraken and the new Terra elsewhere; REP
        // and BTT were redenominated under the same code.
        "LUNA" | "LUNA2" | "LUNC" | "REP" | "REPV2" | "BTT" | "XBT" | "XDG" => None,
        other => Some(other),
    }
}
/// The coin a Kraken file name spells; the inverse of [`kraken_code`].
pub(crate) fn kraken_asset(code: &str) -> Option<&str> {
    match code {
        "XBT" => Some("BTC"),
        "XDG" => Some("DOGE"),
        "BTC" | "DOGE" => None,
        other => kraken_code(other),
    }
}

/// A pair the book lacks prices for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    pub pair: String,
    /// Unix seconds: the book needs nothing older.
    pub since: i64,
    /// Transactions without a price and without a cached one to take.
    pub transactions: i64,
}
impl Need {
    /// An explicitly named pair, whatever the book holds.
    pub fn whole(pair: &str) -> Result<Self> {
        Ok(Self {
            pair: require_price_pair(pair)?,
            since: 0,
            transactions: 0,
        })
    }
    /// Whether the provider can be asked at all.
    pub fn available(&self) -> bool {
        self.pair
            .split_once('-')
            .is_some_and(|(asset, _)| kraken_code(asset).is_some())
    }
}

/// Every pair any book in this file can price a transaction with. Bitcoin's
/// are always among them.
pub(crate) fn book_pairs(conn: &Connection) -> Result<BTreeSet<String>> {
    let mut pairs: BTreeSet<String> = PAIRS.iter().map(|pair| pair.to_string()).collect();
    for row in query(
        conn,
        "SELECT DISTINCT t.asset,coalesce(nullif(t.fiat_currency,''),p.fiat_currency) AS fiat
         FROM transactions t JOIN profiles p ON p.id=t.profile_id WHERE t.excluded=0",
        [],
    )? {
        pairs.extend(transaction_rate_pair(
            text(&row, "asset").unwrap_or(""),
            text(&row, "fiat").unwrap_or(""),
        ));
    }
    Ok(pairs)
}

/// The pairs `profile` has unpriced transactions of, where the cache holds no
/// price at most `window` microseconds older. Reads only the book.
pub fn needs(
    conn: &Connection,
    profile: &str,
    window: i64,
    settled: &Settled<'_>,
) -> Result<Vec<Need>> {
    let rows = query(
        conn,
        &format!(
            "SELECT t.id,t.asset,coalesce(nullif(t.fiat_currency,''),p.fiat_currency) AS fiat,
                    coalesce(nullif(t.confirmed_at,''),t.occurred_at) AS at
             FROM transactions t JOIN profiles p ON p.id=t.profile_id
             WHERE t.profile_id=? AND t.excluded=0 AND (t.amount>0 OR t.fee>0) AND {}",
            missing_price_sql("t.")
        ),
        [profile],
    )?;
    let ids: BTreeSet<String> = rows
        .iter()
        .filter_map(|row| text(row, "id").map(str::to_owned))
        .collect();
    let settled = settled(profile, &ids)?;
    let mut found: BTreeMap<String, Need> = BTreeMap::new();
    // Nearest first. An older row may carry an offset, so text narrows the
    // search by a day either way and the instant decides.
    let mut cached = conn
        .prepare_cached(
            "SELECT timestamp FROM rates_cache WHERE pair=?1 AND timestamp BETWEEN ?2 AND ?3
             ORDER BY timestamp>?4,timestamp DESC",
        )
        .map_err(sql_error)?;
    for row in &rows {
        if text(row, "id").is_some_and(|id| settled.contains(id)) {
            continue;
        }
        let Some(pair) = transaction_rate_pair(
            text(row, "asset").unwrap_or(""),
            text(row, "fiat").unwrap_or(""),
        ) else {
            continue;
        };
        let Some(at) = text(row, "at").and_then(time::parse) else {
            continue;
        };
        let day = DAY * 1_000_000;
        let bounds = [at - window - day, at + day, at].map(time::format);
        let mut samples = cached
            .query(params![pair, bounds[0], bounds[1], bounds[2]])
            .map_err(sql_error)?;
        let mut covered = false;
        while let Some(row) = samples.next().map_err(sql_error)? {
            let sample: String = row.get(0).map_err(sql_error)?;
            if time::parse(&sample).is_some_and(|sample| (0..=window).contains(&(at - sample))) {
                covered = true;
                break;
            }
        }
        if covered {
            continue;
        }
        let since = time::unix(at);
        let need = found.entry(pair.clone()).or_insert(Need {
            pair,
            since,
            transactions: 0,
        });
        need.since = need.since.min(since);
        need.transactions += 1;
    }
    // Reports value the coin from its first transaction on, so the history
    // starts there and not at the first one without a price.
    for row in query(
        conn,
        "SELECT t.asset,coalesce(nullif(t.fiat_currency,''),p.fiat_currency) AS fiat,min(t.occurred_at) AS at
         FROM transactions t JOIN profiles p ON p.id=t.profile_id
         WHERE t.profile_id=? AND t.excluded=0 GROUP BY 1,2",
        [profile],
    )? {
        let need = transaction_rate_pair(
            text(&row, "asset").unwrap_or(""),
            text(&row, "fiat").unwrap_or(""),
        )
        .and_then(|pair| found.get_mut(&pair));
        if let (Some(need), Some(at)) = (need, text(&row, "at").and_then(time::parse)) {
            need.since = need.since.min(time::unix(at));
        }
    }
    Ok(found
        .into_values()
        .map(|need| Need {
            since: need.since - 2 * DAY,
            ..need
        })
        .collect())
}

struct Priced {
    candle: Candle,
    granularity: &'static str,
    method: &'static str,
}
/// One coin's downloaded prices, not yet stored.
pub struct History {
    pub pair: String,
    /// Kraken has no market for this pair.
    listed: bool,
    prices: Vec<Priced>,
}
impl History {
    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }
}
/// What one press brought. A failure keeps the coins read before it.
pub struct Fetched {
    pub histories: Vec<History>,
    pub error: Option<AppError>,
}

struct Reply {
    status: u16,
    length: Option<u64>,
    body: Vec<u8>,
}
/// Whether only the size is wanted, the address and the byte range.
type Get<'a> = dyn FnMut(bool, &str, Option<(u64, u64)>) -> Result<Reply> + 'a;

fn upstream(message: &str) -> AppError {
    AppError::new("upstream_error", message).retryable(true)
}
fn unreadable() -> AppError {
    upstream("Kraken's price archive could not be read")
        .with_hint("Try again later, or import a downloaded archive in Settings > Market data.")
}

/// The archive's parts as one seekable file, fetched a chunk at a time.
struct Archive<'g, 'a> {
    get: &'g mut Get<'a>,
    parts: Vec<(String, u64)>,
    size: u64,
    at: u64,
    chunk: (u64, Vec<u8>),
    /// `io::Error` cannot carry the refusal, cancellation or status itself.
    failure: Option<AppError>,
}
impl<'g, 'a> Archive<'g, 'a> {
    fn open(get: &'g mut Get<'a>) -> Result<Self> {
        let mut parts = Vec::new();
        for n in 0..64 {
            let url = format!("{ARCHIVE}.part{n:02}");
            let reply = get(true, &url, None)?;
            match (reply.status, reply.length) {
                (200, Some(length)) if length > 0 => parts.push((url, length)),
                (403 | 404, _) if n > 0 => break,
                _ => return Err(unreadable()),
            }
        }
        Ok(Self {
            get,
            size: parts.iter().map(|(_, length)| length).sum(),
            parts,
            at: 0,
            chunk: (0, Vec::new()),
            failure: None,
        })
    }
    fn load(&mut self) -> Result<()> {
        let mut start = 0;
        for (url, length) in &self.parts {
            if self.at < start + length {
                let from = self.at - start;
                let to = (from + CHUNK).min(*length) - 1;
                let reply = (self.get)(false, url, Some((from, to)))?;
                if reply.status != 206 || reply.body.len() as u64 != to - from + 1 {
                    return Err(unreadable());
                }
                self.chunk = (self.at, reply.body);
                return Ok(());
            }
            start += length;
        }
        Err(unreadable())
    }
    /// Runs one ZIP step and restores the error the reader had to hide.
    fn step<T>(&mut self, step: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let result = step(self);
        result.map_err(|_| self.failure.take().unwrap_or_else(unreadable))
    }
}
impl Read for Archive<'_, '_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.at >= self.size {
            return Ok(0);
        }
        let within = |chunk: &(u64, Vec<u8>), at: u64| {
            at.checked_sub(chunk.0)
                .is_some_and(|skip| skip < chunk.1.len() as u64)
        };
        if !within(&self.chunk, self.at) {
            if let Err(error) = self.load() {
                self.failure = Some(error);
                return Err(io::Error::other("price archive"));
            }
        }
        let rest = &self.chunk.1[(self.at - self.chunk.0) as usize..];
        let n = rest.len().min(out.len());
        out[..n].copy_from_slice(&rest[..n]);
        self.at += n as u64;
        Ok(n)
    }
}
impl Seek for Archive<'_, '_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = to.ok_or_else(|| io::Error::other("price archive"))?;
        Ok(self.at)
    }
}

/// Kraken's newest candles of a pair, at most 720; `None` when it has no such
/// market (any more).
fn recent(get: &mut Get<'_>, code: &str, interval: i64, now: i64) -> Result<Option<Vec<Candle>>> {
    let reply = get(
        false,
        &format!("{CANDLES}?pair={code}&interval={interval}"),
        None,
    )?;
    let invalid = || upstream("Kraken returned no readable prices");
    if reply.status != 200 {
        return Err(upstream(&format!(
            "Kraken answered the price request with HTTP {}",
            reply.status
        )));
    }
    let payload = std::str::from_utf8(&reply.body)
        .ok()
        .and_then(|raw| kassiber_pytext::loads(raw).ok())
        .ok_or_else(invalid)?;
    if let Some(Value::List(errors)) = field(&payload, "error") {
        if let Some(error) = errors.first().map(py_str) {
            return if error.contains("Unknown asset pair") {
                Ok(None)
            } else if error.contains("Rate limit") || error.contains("Too many requests") {
                Err(AppError::new("rate_limited", "Kraken limits price requests").retryable(true))
            } else {
                Err(upstream("Kraken refused the price request"))
            };
        }
    }
    let Some(Value::Dict(result)) = field(&payload, "result") else {
        return Err(invalid());
    };
    let rows = result
        .iter()
        .find(|(name, _)| *name != kassiber_pyjson::Key::from("last"))
        .and_then(|(_, rows)| match rows {
            Value::List(rows) => Some(rows),
            _ => None,
        })
        .ok_or_else(invalid)?;
    let now = time::epoch(now).ok_or_else(invalid)?;
    Ok(Some(
        rows.iter()
            .filter_map(|row| match row {
                // time, open, high, low, close, average, volume, trades
                Value::List(cells) if cells.len() == 8 => {
                    let cells: Vec<String> = cells.iter().map(py_str).collect();
                    Candle::parse(
                        &[
                            &cells[0], &cells[1], &cells[2], &cells[3], &cells[4], &cells[6],
                            &cells[7],
                        ],
                        interval,
                    )
                }
                _ => None,
            })
            // An unfinished candle has no close, and one without a trade
            // repeats an older price.
            .filter(|candle| candle.trades > 0 && candle.timestamp <= now)
            .collect(),
    ))
}
fn read(get: &mut Get<'_>, needs: &[Need], now: i64) -> Fetched {
    let mut histories = Vec::new();
    // The whole archive is read first: public candles are few, and a broken
    // archive should not leave a book with only the newest weeks.
    let result = (|| -> Result<()> {
        let mut files = Vec::new();
        {
            let mut archive = Archive::open(get)?;
            let members = archive.step(csv::zip_members)?;
            for need in needs {
                let (asset, fiat) = need.pair.split_once('-').unwrap_or(("", ""));
                let Some(code) = kraken_code(asset) else {
                    histories.push(History {
                        pair: need.pair.clone(),
                        listed: false,
                        prices: Vec::new(),
                    });
                    continue;
                };
                let code = format!("{code}{fiat}");
                let name = format!("{code}_60.csv");
                let member = members
                    .iter()
                    .find(|member| member.name.rsplit('/').next() == Some(&name));
                let candles = match member {
                    Some(member) if member.size.max(member.compressed) > MAX_FILE => {
                        return Err(unreadable())
                    }
                    Some(member) => {
                        let raw = archive.step(|archive| csv::read_zip_member(archive, member))?;
                        Some(csv::candles(&raw, 60).0)
                    }
                    None => None,
                };
                files.push((need, code, candles));
            }
        }
        for (need, code, archived) in files {
            let mut listed = archived.is_some();
            let mut prices: BTreeMap<String, Priced> = BTreeMap::new();
            let archived = archived.unwrap_or_default();
            let end = archived
                .last()
                .and_then(|candle| time::parse(&candle.timestamp))
                .map_or(0, time::unix)
                .max(need.since);
            // 720 candles reach back 30, 120 or 720 days. Finer ones replace
            // coarser ones that close at the same time.
            for (interval, granularity, finer_days) in [
                (1440, "daily", 120),
                (240, "coarse", 30),
                (60, "hourly", -1),
            ] {
                if now - end <= finer_days * DAY {
                    continue;
                }
                let Some(candles) = recent(get, &code, interval, now)? else {
                    break;
                };
                listed = true;
                for candle in candles {
                    prices.insert(
                        candle.timestamp.clone(),
                        Priced {
                            candle,
                            granularity,
                            method: "ohlc_api",
                        },
                    );
                }
            }
            for candle in archived {
                prices.insert(
                    candle.timestamp.clone(),
                    Priced {
                        candle,
                        granularity: "hourly",
                        method: "ohlcvt_csv",
                    },
                );
            }
            let first = time::epoch(need.since).unwrap_or_default();
            histories.push(History {
                pair: need.pair.clone(),
                listed,
                prices: prices
                    .into_values()
                    .filter(|price| price.candle.timestamp >= first)
                    .collect(),
            });
        }
        Ok(())
    })();
    Fetched {
        histories,
        error: result.err(),
    }
}

/// Reads the network on its own; it has no access to a book.
#[derive(Clone)]
pub struct Client {
    gate: Gate,
    version: String,
}
impl Client {
    pub(crate) fn new(gate: Gate, version: &str) -> Self {
        Self {
            gate,
            version: version.into(),
        }
    }
    /// `consent` grants every single request, and nothing when the user has
    /// withdrawn meanwhile. The returned handle stops the request it is for.
    pub fn fetch(
        &self,
        needs: &[Need],
        consent: &mut dyn FnMut(&Request, Cancel) -> Option<Consent>,
    ) -> Fetched {
        let mut last_candles: Option<std::time::Instant> = None;
        read(
            &mut |size_only, url, range| {
                // Kraken allows about one public request a second.
                if url.starts_with(CANDLES) {
                    if let Some(last) = last_candles.replace(std::time::Instant::now()) {
                        std::thread::sleep(
                            Duration::from_millis(1100).saturating_sub(last.elapsed()),
                        );
                        last_candles = Some(std::time::Instant::now());
                    }
                }
                self.get(size_only, url, range, consent)
            },
            needs,
            time::unix(time::now()),
        )
    }
    /// [`Self::fetch`] for approximate prices from DefiLlama.
    pub fn approximate(
        &self,
        needs: &[Need],
        consent: &mut dyn FnMut(&Request, Cancel) -> Option<Consent>,
    ) -> approximate::Approximate {
        approximate::read(
            &mut |size_only, url, range| self.get(size_only, url, range, consent),
            needs,
            time::unix(time::now()),
        )
    }
    fn get(
        &self,
        size_only: bool,
        url: &str,
        range: Option<(u64, u64)>,
        consent: &mut dyn FnMut(&Request, Cancel) -> Option<Consent>,
    ) -> Result<Reply> {
        let failed = |error: kassiber_net::Error| error.app_error();
        let parsed = Url::parse(url).map_err(|_| unreadable())?;
        let request = Request::new(
            Subsystem::Pricing,
            Endpoint::new(parsed.host_str().unwrap_or(""), 443).map_err(failed)?,
            TlsTrust::python_default().map_err(failed)?,
        );
        let cancel = Cancel::new();
        let granted = consent(&request, cancel.clone())
            .ok_or_else(|| AppError::new("cancelled", "The price download was cancelled"))?;
        let route = self
            .gate
            .authorize(request, Some(granted))
            .map_err(failed)?;
        let mut http = HttpRequest::new(if size_only { "HEAD" } else { "GET" }, url)
            .and_then(|r| r.header("User-Agent", &format!("kassiber/{}", self.version)))
            .map_err(failed)?
            .cancellable(&cancel);
        if let Some((from, to)) = range {
            http = http
                .header("Range", &format!("bytes={from}-{to}"))
                .map_err(failed)?;
        }
        let response = http
            .send(
                route,
                HttpOptions {
                    max_response_bytes: 2 * CHUNK as usize,
                    ..HttpOptions::default()
                },
            )
            .map_err(failed)?;
        Ok(Reply {
            status: response.status,
            length: response
                .header("content-length")
                .and_then(|length| length.parse().ok()),
            body: response.body,
        })
    }
}

/// Stores what was fetched in the caller's transaction and says per pair what
/// became of it: `loaded`, `not_listed` or `no_prices`.
pub fn store(conn: &Connection, histories: &[History]) -> Result<Value> {
    let fetched_at = time::iso_now();
    let mut rows = Vec::new();
    // An imported minute file or an earlier archive read may know a close
    // better than this download: finer candles stay.
    let mut stored = conn
        .prepare_cached(
            "SELECT granularity FROM rates_cache WHERE pair=? AND timestamp=? AND source='kraken-csv'",
        )
        .map_err(sql_error)?;
    let rank = |granularity: Option<&str>| match granularity {
        Some("minute") => 0,
        Some("hourly") => 1,
        Some("coarse") => 2,
        _ => 3,
    };
    for history in histories {
        for price in &history.prices {
            let known: Option<Option<String>> = stored
                .query_row([&history.pair, &price.candle.timestamp], |r| r.get(0))
                .optional()
                .map_err(sql_error)?;
            if known.is_some_and(|known| rank(known.as_deref()) < rank(Some(price.granularity))) {
                continue;
            }
            price.candle.store(
                conn,
                &history.pair,
                price.granularity,
                price.method,
                &fetched_at,
            )?;
        }
        if !history.is_empty() {
            approximate::retire(conn, &history.pair)?;
            invalidate(conn, &history.pair)?;
        }
        let edge = |price: Option<&Priced>| optional(price.map(|p| p.candle.timestamp.as_str()));
        rows.push(dict([
            ("pair", s(history.pair.as_str())),
            (
                "status",
                s(match (history.is_empty(), history.listed) {
                    (false, _) => "loaded",
                    (true, true) => "no_prices",
                    (true, false) => "not_listed",
                }),
            ),
            ("samples", Value::from(history.prices.len())),
            ("first_timestamp", edge(history.prices.first())),
            ("last_timestamp", edge(history.prices.last())),
        ]));
    }
    Ok(Value::List(rows))
}

#[cfg(test)]
mod tests;
