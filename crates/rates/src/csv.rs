//! Local Kraken OHLCVT ingestion. Archive members are read without extraction.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

fn io_error(_: impl std::fmt::Display) -> AppError {
    AppError::new("validation", "Could not read Kraken rate source")
}
fn archive_error() -> AppError {
    validation("Invalid or unsupported Kraken ZIP archive")
}
fn u16le(b: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        b.get(at..at + 2)
            .ok_or_else(archive_error)?
            .try_into()
            .unwrap(),
    ))
}
fn u32le(b: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(at..at + 4)
            .ok_or_else(archive_error)?
            .try_into()
            .unwrap(),
    ))
}
fn u64le(b: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        b.get(at..at + 8)
            .ok_or_else(archive_error)?
            .try_into()
            .unwrap(),
    ))
}
pub(crate) struct Member {
    pub(crate) name: String,
    offset: u64,
    pub(crate) compressed: u64,
    pub(crate) size: u64,
    method: u16,
    crc: u32,
}
// ZIP's central directory carries sizes even for streamed archives. ZIP64 is
// needed for Kraken's full-history archives. No path is ever used as a write path.
// Any seekable source serves, so a remote archive reads by the same rules.
pub(crate) fn zip_members(file: &mut (impl Read + Seek)) -> Result<Vec<Member>> {
    let size = file.seek(SeekFrom::End(0)).map_err(io_error)?;
    let tail_len = size.min(65557);
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(io_error)?;
    let mut tail = vec![0; tail_len as usize];
    file.read_exact(&mut tail).map_err(io_error)?;
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|i| {
            tail.get(*i..*i + 4) == Some(b"PK\x05\x06")
                && u16le(&tail, *i + 20)
                    .ok()
                    .is_some_and(|n| *i + 22 + n as usize == tail.len())
        })
        .ok_or_else(archive_error)?;
    if u16le(&tail, at + 4)? != 0 || u16le(&tail, at + 6)? != 0 {
        return Err(archive_error());
    }
    let mut count = u16le(&tail, at + 10)? as u64;
    let mut offset = u32le(&tail, at + 16)? as u64;
    if count == 65535 || offset == u32::MAX as u64 {
        let locator = at.checked_sub(20).ok_or_else(archive_error)?;
        if tail.get(locator..locator + 4) != Some(b"PK\x06\x07")
            || u32le(&tail, locator + 4)? != 0
            || u32le(&tail, locator + 16)? != 1
        {
            return Err(archive_error());
        }
        file.seek(SeekFrom::Start(u64le(&tail, locator + 8)?))
            .map_err(io_error)?;
        let mut record = [0; 56];
        file.read_exact(&mut record).map_err(io_error)?;
        if &record[..4] != b"PK\x06\x06" || u32le(&record, 16)? != 0 || u32le(&record, 20)? != 0 {
            return Err(archive_error());
        }
        count = u64le(&record, 32)?;
        offset = u64le(&record, 48)?;
    }
    if count > 1_000_000 || offset > size {
        return Err(archive_error());
    }
    file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
    let mut out = Vec::new();
    for _ in 0..count {
        let mut header = [0; 46];
        file.read_exact(&mut header).map_err(io_error)?;
        if &header[..4] != b"PK\x01\x02" || u16le(&header, 8)? & 1 != 0 {
            return Err(archive_error());
        }
        let mut name = vec![0; u16le(&header, 28)? as usize];
        file.read_exact(&mut name).map_err(io_error)?;
        // Kraken filenames and directory components are ASCII/UTF-8.
        let name = String::from_utf8(name).map_err(io_error)?;
        let mut extra = vec![0; u16le(&header, 30)? as usize];
        file.read_exact(&mut extra).map_err(io_error)?;
        file.seek(SeekFrom::Current(u16le(&header, 32)? as i64))
            .map_err(io_error)?;
        let mut member = Member {
            name,
            offset: u32le(&header, 42)? as u64,
            compressed: u32le(&header, 20)? as u64,
            size: u32le(&header, 24)? as u64,
            method: u16le(&header, 10)?,
            crc: u32le(&header, 16)?,
        };
        let mut at = 0;
        while at + 4 <= extra.len() {
            let tag = u16le(&extra, at)?;
            let len = u16le(&extra, at + 2)? as usize;
            let end = at + 4 + len;
            if end > extra.len() {
                return Err(archive_error());
            }
            if tag == 1 {
                let mut cursor = at + 4;
                for field in [&mut member.size, &mut member.compressed, &mut member.offset] {
                    if *field == u32::MAX as u64 {
                        *field = u64le(&extra, cursor)?;
                        cursor += 8;
                    }
                }
            }
            at = end;
        }
        if !member.name.ends_with('/') {
            out.push(member)
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}
pub(crate) fn read_zip_member(file: &mut (impl Read + Seek), member: &Member) -> Result<String> {
    file.seek(SeekFrom::Start(member.offset))
        .map_err(io_error)?;
    let mut h = [0; 30];
    file.read_exact(&mut h).map_err(io_error)?;
    if &h[..4] != b"PK\x03\x04" || u16le(&h, 6)? & 1 != 0 || u16le(&h, 8)? != member.method {
        return Err(archive_error());
    }
    file.seek(SeekFrom::Current(
        i64::from(u16le(&h, 26)?) + i64::from(u16le(&h, 28)?),
    ))
    .map_err(io_error)?;
    // Bound a single member, including malformed compressed streams. Full
    // history uses multiple CSVs and never requires archive extraction on disk.
    if member.size > 1024 * 1024 * 1024 {
        return Err(validation("Kraken CSV member exceeds 1 GiB"));
    }
    let input = file.by_ref().take(member.compressed);
    let mut reader: Box<dyn Read + '_> = match member.method {
        0 => Box::new(input),
        8 => Box::new(flate2::read::DeflateDecoder::new(input)),
        _ => return Err(archive_error()),
    };
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(member.size + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    let mut crc = 0xffff_ffffu32;
    for b in &bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320u32.wrapping_mul(crc & 1));
        }
    }
    if bytes.len() as u64 != member.size || !crc != member.crc {
        return Err(archive_error());
    }
    String::from_utf8(bytes).map_err(io_error)
}
/// Reads the CSV member whose file name is `name` from a local Kraken OHLCVT
/// ZIP archive, under the same archive limits `rates sync` applies. `None`
/// when the archive has no such member; more than one is an error. The
/// bundled-history maintainer example (`update-bundled-kraken`) uses this.
pub fn read_archive_member(path: &Path, name: &str) -> Result<Option<String>> {
    let mut file = File::open(path).map_err(io_error)?;
    let members = zip_members(&mut file)?;
    let mut found = members
        .iter()
        .filter(|m| m.name.rsplit('/').next() == Some(name));
    let Some(member) = found.next() else {
        return Ok(None);
    };
    if found.next().is_some() {
        return Err(validation(format!(
            "Kraken archive has more than one {name} member"
        )));
    }
    read_zip_member(&mut file, member).map(Some)
}
fn member_pair(name: &str) -> Option<(String, i64)> {
    let base = name.rsplit('/').next()?;
    if !base.to_lowercase().ends_with(".csv") {
        return None;
    }
    let (code, interval) = base[..base.len() - 4].rsplit_once('_')?;
    let interval = match interval {
        "1" => 1,
        "60" => 60,
        "1440" => 1440,
        _ => return None,
    };
    let code = code.trim().to_uppercase();
    let (base, quote) = ["EUR", "USD"].iter().find_map(|fiat| {
        let base = code.strip_suffix(fiat)?;
        Some((base, *fiat))
    })?;
    // Older members spell Bitcoin XXBT and the currency ZEUR.
    let bitcoin = base.strip_suffix('Z').unwrap_or(base);
    if ["XBT", "XXBT"].contains(&bitcoin) {
        return Some((format!("BTC-{quote}"), interval));
    }
    history::kraken_asset(base).map(|asset| (format!("{asset}-{quote}"), interval))
}
/// CPython csv.reader default dialect: comma, quote doubling, embedded lines,
/// no whitespace stripping outside a quoted field (numeric coercion strips).
fn records(input: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = input.chars().peekable();
    let mut started = false;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"')
                } else {
                    quoted = false
                }
            } else {
                field.push(c)
            };
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                quoted = true;
                started = true
            }
            ',' => {
                row.push(std::mem::take(&mut field));
                started = true
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if started || !field.is_empty() || !row.is_empty() {
                    row.push(std::mem::take(&mut field));
                }
                out.push(std::mem::take(&mut row));
                started = false;
            }
            _ => {
                field.push(c);
                started = true
            }
        }
    }
    if started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        out.push(row)
    }
    out
}
fn expand_path(raw: &str) -> PathBuf {
    if let Some(tail) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(tail);
        }
    }
    raw.into()
}
pub fn sync(conn: &Connection, pair: Option<&str>, path: &str) -> Result<Value> {
    let wanted = match pair {
        Some(pair) => BTreeSet::from([require_price_pair(pair)?]),
        None => history::book_pairs(conn)?,
    };
    let root = expand_path(path);
    if !root.exists() {
        return Err(AppError::new(
            "not_found",
            format!("Rate source path does not exist: {}", root.display()),
        )
        .with_hint(
            "Pass --path to a Kraken OHLCVT .csv file, .zip archive, or extracted directory",
        ));
    }
    let zipped = root
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let mut archive = if zipped {
        Some(File::open(&root).map_err(io_error)?)
    } else {
        None
    };
    let members = if let Some(file) = &mut archive {
        zip_members(file)?
    } else {
        Vec::new()
    };
    let names = if zipped {
        members.iter().map(|m| m.name.clone()).collect::<Vec<_>>()
    } else if root.is_dir() {
        fs::read_dir(&root)
            .map_err(io_error)?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_file() && e.file_name().to_string_lossy().ends_with(".csv"))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    } else {
        vec![root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()]
    };
    ingest(conn, &wanted, names, |name| {
        if let Some(file) = &mut archive {
            read_zip_member(file, members.iter().find(|m| m.name == name).unwrap())
        } else {
            fs::read_to_string(if root.is_dir() {
                root.join(name)
            } else {
                root.clone()
            })
            .map_err(io_error)
        }
    })
}
/// One valid candle of a Kraken OHLCVT file, stamped with its close.
pub(crate) struct Candle {
    pub(crate) timestamp: String,
    pub(crate) open: String,
    pub(crate) high: String,
    pub(crate) low: String,
    pub(crate) close: String,
    pub(crate) volume: String,
    pub(crate) trades: i64,
}
impl Candle {
    /// `fields`: open time in seconds, open, high, low, close, volume, trades.
    /// `None` for a row no price may come from.
    pub(crate) fn parse(fields: &[&str; 7], interval: i64) -> Option<Self> {
        let [at, open, high, low, close, volume, trades] = fields.map(kassiber_pytext::strip);
        let seconds = i64::try_from(kassiber_pytext::parse_int(at).ok()?).ok()?;
        let timestamp = time::epoch(seconds.checked_add(interval * 60)?)?;
        time::epoch(seconds)?;
        for price in [open, high, low, close] {
            if kassiber_pydecimal::finite_price(price).ok()? <= Decimal::zero() {
                return None;
            }
        }
        // Empty volume/prices use Python dec's default zero.
        if volume.is_empty() || kassiber_pydecimal::finite_price(volume).ok()? < Decimal::zero() {
            return None;
        }
        let trades = i64::try_from(kassiber_pytext::parse_int(trades).ok()?).ok()?;
        (trades >= 0).then(|| Self {
            timestamp,
            open: open.into(),
            high: high.into(),
            low: low.into(),
            close: close.into(),
            volume: volume.into(),
            trades,
        })
    }
    pub(crate) fn store(
        &self,
        conn: &Connection,
        pair: &str,
        granularity: &str,
        method: &str,
        fetched_at: &str,
    ) -> Result<()> {
        upsert(
            conn,
            &Sample {
                pair,
                timestamp: &self.timestamp,
                rate: &self.close,
                source: "kraken-csv",
                fetched_at,
                granularity: Some(granularity),
                method: Some(method),
                open: Some(&self.open),
                high: Some(&self.high),
                low: Some(&self.low),
                close: Some(&self.close),
                volume: Some(&self.volume),
                trades: Some(self.trades),
            },
        )?;
        Ok(())
    }
}
/// The valid candles of one file and how many rows it skipped.
pub(crate) fn candles(input: &str, interval: i64) -> (Vec<Candle>, i64) {
    let mut skipped = 0;
    let mut rows = Vec::new();
    for row in records(input) {
        let row: Vec<&str> = row.iter().map(String::as_str).collect();
        match <&[&str; 7]>::try_from(row.as_slice())
            .ok()
            .and_then(|fields| Candle::parse(fields, interval))
        {
            Some(candle) => rows.push(candle),
            None => skipped += 1,
        }
    }
    (rows, skipped)
}
fn ingest(
    conn: &Connection,
    wanted: &BTreeSet<String>,
    mut names: Vec<String>,
    mut read: impl FnMut(&str) -> Result<String>,
) -> Result<Value> {
    names.sort();
    let mut unique = BTreeMap::new();
    let mut skipped_files = 0;
    for name in names {
        let Some((pair, interval)) = member_pair(&name) else {
            skipped_files += 1;
            continue;
        };
        if !wanted.contains(&pair) || unique.contains_key(&(pair.clone(), interval)) {
            skipped_files += 1;
            continue;
        }
        unique.insert((pair, interval), name);
    }
    // The finest candles win, except that another coin takes hourly ones
    // before the millions of rows of a minute file.
    let order = |pair: &str, interval: i64| (interval == 1 && !PAIRS.contains(&pair), interval);
    let mut selected: BTreeMap<String, (i64, String)> = BTreeMap::new();
    for ((pair, interval), name) in unique {
        if let Some((current, _)) = selected.get(&pair) {
            skipped_files += 1;
            if order(&pair, interval) >= order(&pair, *current) {
                continue;
            }
        }
        selected.insert(pair, (interval, name));
    }
    let fetched_at = time::iso_now();
    let mut result = Vec::new();
    // Python reads selected members in lexical member order, then returns pairs
    // in lexical pair order. This matters for partially failed ingestion.
    let mut selected: Vec<_> = selected.into_iter().collect();
    selected.sort_by(|a, b| a.1 .1.cmp(&b.1 .1));
    for (pair, (interval, name)) in selected {
        let input = read(&name)?;
        let granularity = match interval {
            1 => "minute",
            60 => "hourly",
            _ => "daily",
        };
        let (rows, skipped) = candles(&input, interval);
        for row in &rows {
            row.store(conn, &pair, granularity, "ohlcvt_csv", &fetched_at)?;
        }
        let samples = rows.len();
        let first = rows.iter().map(|row| row.timestamp.as_str()).min();
        let last = rows.iter().map(|row| row.timestamp.as_str()).max();
        if samples > 0 {
            invalidate(conn, &pair)?
        }
        result.push(dict([
            ("pair", s(pair)),
            ("source", s("kraken-csv")),
            ("samples", Value::from(samples)),
            ("rows", Value::from(samples)),
            ("files", Value::from(1)),
            ("skipped_rows", Value::from(skipped)),
            ("skipped_files", Value::from(skipped_files)),
            ("first_timestamp", optional(first)),
            ("last_timestamp", optional(last)),
            ("granularity", s(granularity)),
            ("method", s("ohlcvt_csv")),
            ("fetched_at", s(fetched_at.as_str())),
        ]));
    }
    result.sort_by(|a, b| text(a, "pair").cmp(&text(b, "pair")));
    Ok(Value::List(result))
}
/// Where the compiled-in seed lives in the source checkout, for display only.
/// Never `CARGO_MANIFEST_DIR`: that would put the build path into the binary.
pub fn bundled_path(hourly: bool) -> PathBuf {
    Path::new("crates/rates/data/kraken").join(if hourly { "btc_hourly" } else { "btc_daily" })
}

pub fn sync_bundled(conn: &Connection, pair: Option<&str>, hourly: bool) -> Result<Value> {
    let files = if hourly {
        [
            (
                "XBTEUR_60.csv",
                include_str!("../data/kraken/btc_hourly/XBTEUR_60.csv"),
            ),
            (
                "XBTUSD_60.csv",
                include_str!("../data/kraken/btc_hourly/XBTUSD_60.csv"),
            ),
        ]
    } else {
        [
            (
                "XBTEUR_1440.csv",
                include_str!("../data/kraken/btc_daily/XBTEUR_1440.csv"),
            ),
            (
                "XBTUSD_1440.csv",
                include_str!("../data/kraken/btc_daily/XBTUSD_1440.csv"),
            ),
        ]
    };
    ingest(
        conn,
        &match pair {
            Some(pair) => BTreeSet::from([require_supported_pair(pair)?]),
            None => PAIRS.iter().map(|pair| pair.to_string()).collect(),
        },
        files.iter().map(|(n, _)| n.to_string()).collect(),
        |name| Ok(files.iter().find(|(n, _)| *n == name).unwrap().1.to_owned()),
    )
}
