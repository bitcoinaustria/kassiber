//! What the cells of a table say: numbers, dates, tickers and pairs as text.
//!
//! Nothing here computes an amount. A number is only re-spelled with `.` as
//! its decimal separator, or reported as readable in two ways; the ledger
//! normalizer parses it.
use super::*;
use std::sync::OnceLock;

/// A cell as the file shows it.
pub(super) fn shown(value: &Json) -> String {
    match value {
        // A stored 0.00001 prints as 1e-05; show and read it in full. Excel
        // itself keeps 15 digits: 0.30000000000000004 is a stored 0.3.
        Json::Number(number) => PriceNumber::parse(&match number.as_f64() {
            Some(value) if number.is_f64() => format!("{value:.14e}"),
            _ => number.to_string(),
        })
        .and_then(|number| match number {
            PriceNumber::Finite(value) => {
                (value.normalize(&CTX).map_err(decimal_error)).map(PriceNumber::Finite)
            }
            other => Ok(other),
        })
        .map(|n| ledger::fixed(&n))
        .unwrap_or_else(|_| number.to_string()),
        Json::String(text) => kassiber_pytext::strip(text).to_owned(),
        Json::Null => String::new(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Number {
    /// Digits with `.` for the decimals, and a leading `-` when negative.
    pub text: String,
    /// The unit written in the cell itself (`600 €`).
    pub unit: Option<String>,
    /// The decimal separator this spelling proves.
    pub proves: Option<char>,
    /// `1.820`: thousands or decimals. `text` is then the raw digits.
    pub ambiguous: Option<char>,
}
impl Number {
    pub fn negative(&self) -> bool {
        self.text.starts_with('-')
    }
    pub fn zero(&self) -> bool {
        !self.text.bytes().any(|b| (b'1'..=b'9').contains(&b))
    }
    /// Only for telling readings apart (a price from a total), never booked.
    pub fn rough(&self) -> f64 {
        self.text
            .trim_start_matches('-')
            .parse()
            .unwrap_or_default()
    }
    /// The reading with `decimal` as the file's separator.
    pub fn read(&self, decimal: Option<char>) -> Option<String> {
        match (self.ambiguous, decimal) {
            (None, _) => Some(self.text.clone()),
            (Some(_), None) => None,
            (Some(mark), Some(decimal)) => Some(
                self.text
                    .replace(mark, if mark == decimal { "." } else { "" }),
            ),
        }
    }
}

/// A number cell, or `None` for anything else.
pub(super) fn number(raw: &str) -> Option<Number> {
    if raw.is_empty() || raw.len() > 60 {
        return None;
    }
    let mut unit = None;
    let mut body = raw.replace(['\u{2212}', '\u{2013}'], "-");
    for (symbol, code) in [("€", "EUR"), ("$", "USD"), ("£", "GBP"), ("₿", "BTC")] {
        if body.contains(symbol) {
            body = body.replacen(symbol, "", 1);
            unit = Some(code.to_owned());
        }
    }
    // A numeric prefix can belong to a ticker. Do not join the digits of
    // "0.12 1000SHIB" to the amount before looking at the unit.
    if let Some((amount, code)) = body.trim().rsplit_once(char::is_whitespace) {
        if code.starts_with(|c: char| c.is_ascii_digit())
            && code.bytes().any(|c| c.is_ascii_uppercase())
            && code
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            if unit.is_some() {
                return None;
            }
            unit = Some(declared(code)?);
            body = amount.to_owned();
        }
    }
    let letters: String = body
        .chars()
        .filter(|c| c.is_alphabetic() || (*c == '-' && body.contains("L-BTC")))
        .collect();
    let word = letters.trim_matches('-').to_owned();
    if !word.is_empty() && !matches!(word.as_str(), "e" | "E") {
        // One unit, before or after the digits.
        let code = ticker(&word).or_else(|| {
            (code_shaped(&word) && !odd_unit(&word))
                .then(|| declared(&word))
                .flatten()
        })?;
        if unit.is_some() {
            return None;
        }
        let trimmed = body.trim();
        body = trimmed
            .strip_prefix(&word)
            .or_else(|| trimmed.strip_suffix(&word))?
            .to_owned();
        unit = Some(code);
    }
    let mut body: String = body
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '’'))
        .collect();
    let mut negative = false;
    if let Some(inner) = body.strip_prefix('(').and_then(|b| b.strip_suffix(')')) {
        (negative, body) = (true, inner.to_owned());
    }
    if let Some(rest) = body.strip_prefix('-').or_else(|| body.strip_suffix('-')) {
        (negative, body) = (!negative, rest.to_owned());
    } else if let Some(rest) = body.strip_prefix('+') {
        body = rest.to_owned();
    }
    if body.is_empty()
        || !body.bytes().any(|b| b.is_ascii_digit())
        || !body
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b','))
    {
        return None;
    }
    let sign = if negative { "-" } else { "" };
    let done = |text: String, proves| {
        Some(Number {
            text: format!("{sign}{text}"),
            unit: unit.clone(),
            proves,
            ambiguous: None,
        })
    };
    let grouped = |whole: &str, mark: char| {
        let mut groups = whole.split(mark);
        groups.next().is_some_and(|g| (1..=3).contains(&g.len())) && groups.all(|g| g.len() == 3)
    };
    let last = body.rfind(['.', ',']);
    let Some(at) = last else {
        return done(body, None);
    };
    let mark = char::from(body.as_bytes()[at]);
    let other = if mark == '.' { ',' } else { '.' };
    let (whole, fraction) = (&body[..at], &body[at + 1..]);
    if whole.contains(other) {
        // 1.820,00: the last mark is the decimal one.
        return (!whole.contains(mark) && grouped(whole, other)).then(|| {
            done(
                format!("{}.{fraction}", whole.replace(other, "")),
                Some(mark),
            )
        })?;
    }
    if whole.contains(mark) {
        return grouped(&body, mark).then(|| done(body.replace(mark, ""), Some(other)))?;
    }
    if fraction.len() != 3 || whole.is_empty() || whole.len() > 3 || whole.starts_with('0') {
        let whole = if whole.is_empty() { "0" } else { whole };
        return done(
            if fraction.is_empty() {
                whole.to_owned()
            } else {
                format!("{whole}.{fraction}")
            },
            Some(mark),
        );
    }
    Some(Number {
        text: format!("{sign}{body}"),
        unit,
        proves: None,
        ambiguous: Some(mark),
    })
}

/// The units bitcoin is counted in: the code, how many make one coin, and
/// the ways it is written in lower case.
const UNITS: [(&str, &str, &str); 8] = [
    ("BTC", "1", "btc|xbt|xxbt|bitcoin|bitcoins|₿"),
    ("LBTC", "1", "lbtc|l-btc|liquid bitcoin"),
    ("SATS", "100000000", "sat|sats|satoshi|satoshis"),
    ("mBTC", "1000", "mbtc|millibtc|millibitcoin|millibitcoins"),
    (
        "bits",
        "1000000",
        "bits|ubtc|µbtc|μbtc|microbtc|microbitcoin|microbitcoins",
    ),
    ("kSats", "100000", "ksat|ksats|kilosat|kilosats"),
    (
        "msat",
        "100000000000",
        "msat|msats|millisat|millisats|millisatoshi|millisatoshis",
    ),
    ("1M sats", "100", "1m sats|megasat|megasats"),
];
/// Every unit a question can offer.
pub(super) const COIN_UNITS: [&str; 7] =
    ["BTC", "SATS", "mBTC", "bits", "kSats", "msat", "1M sats"];

fn coin_unit(raw: &str) -> Option<&'static str> {
    // `MSats` are a million of them, `msats` a thousandth of one: only the
    // spelling tells, so this one is not known but asked.
    if odd_case(raw) {
        return None;
    }
    let lower = raw.trim().to_lowercase();
    UNITS
        .iter()
        .find(|(_, _, names)| names.split('|').any(|name| name == lower))
        .map(|(code, ..)| *code)
}
fn odd_case(raw: &str) -> bool {
    raw.starts_with('M') && raw.to_lowercase().starts_with("msat") && raw.contains('a')
}
/// How many of `code` make one coin, for a unit bitcoin is counted in.
pub(super) fn per_coin(code: &str) -> Option<&'static str> {
    UNITS
        .iter()
        .find(|(known, ..)| *known == code)
        .map(|(_, per, _)| *per)
}
/// The share of a coin one `code` is, only for telling readings apart.
pub(super) fn share(code: &str) -> f64 {
    per_coin(code)
        .and_then(|per| per.parse::<f64>().ok())
        .map_or(1., |per| 1. / per)
}
/// A word that counts bitcoin in a way Kassiber does not know (`nBTC`,
/// `WBTC`, `MSats`). `amountBTC` is two words, not a unit.
pub(super) fn odd_unit(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    coin_unit(raw).is_none()
        && ["btc", "xbt", "sat", "sats", "bitcoin"].iter().any(|unit| {
            lower
                .strip_suffix(unit)
                .is_some_and(|before| (1..=2).contains(&before.chars().count()))
        })
}
/// A unit bitcoin is counted in.
pub(super) fn bitcoin(code: &str) -> bool {
    per_coin(code).is_some()
}
pub(super) fn fiat(code: &str) -> bool {
    tax_platform::FIAT.contains(&code)
}
/// The code of a coin or currency: a unit of bitcoin ([`UNITS`]), a fiat
/// code, or another coin's own ticker.
pub(super) fn ticker(raw: &str) -> Option<String> {
    if let Some(code) = coin_unit(raw) {
        return Some(code.to_owned());
    }
    let upper = raw.trim().to_uppercase();
    let code = match upper.as_str() {
        "ZEUR" | "€" | "EURO" => "EUR",
        "ZUSD" | "$" => "USD",
        "ZGBP" | "£" => "GBP",
        other => other,
    };
    let known = [
        "ETH", "XETH", "USDT", "USDC", "SOL", "XRP", "LTC", "XLTC", "ADA", "DOT", "DOGE", "BNB",
        "BCH", "XMR", "LINK", "MATIC", "TRX", "AVAX", "DAI", "XLM", "ATOM", "EURC", "SHIB", "ETC",
        "UNI", "PEPE", "TON",
    ];
    (fiat(code) || known.contains(&code)).then(|| code.to_owned())
}
/// Use the shared ticker rules for a declared asset, but never treat an
/// arbitrary word from a description as a unit.
pub(super) fn declared(raw: &str) -> Option<String> {
    let code = ticker(raw).unwrap_or_else(|| raw.trim().to_ascii_uppercase());
    (bitcoin(&code) || fiat(&code) || assets::accepts_crypto_ticker(&code)).then_some(code)
}

/// A cell that could name a coin this module does not know.
pub(super) fn code_shaped(raw: &str) -> bool {
    (2..=6).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && raw.bytes().any(|b| b.is_ascii_uppercase())
}
/// `BTC/EUR`, `XBTEUR`, `BTC-EUR`: base and quote.
pub(super) fn pair(raw: &str) -> Option<(String, String)> {
    let raw = raw.trim();
    if raw.len() > 15 || !raw.is_ascii() {
        return None;
    }
    let code = |s: &str| ticker(s).or_else(|| code_shaped(s).then(|| s.to_owned()));
    if let Some((base, quote)) = raw.split_once(['/', '-', '_', ':']) {
        return Some((code(base)?, code(quote)?));
    }
    // Written together, both sides must be codes Kassiber knows.
    (3..=5)
        .filter(|at| raw.len() > *at && raw.is_char_boundary(*at))
        .find_map(|at| Some((ticker(&raw[..at])?, ticker(&raw[at..])?)))
}
pub(super) fn txid(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Order {
    Dmy,
    Mdy,
    Ymd,
}
impl Order {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "dmy" => Self::Dmy,
            "mdy" => Self::Mdy,
            "ymd" => Self::Ymd,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dmy => "dmy",
            Self::Mdy => "mdy",
            Self::Ymd => "ymd",
        }
    }
}

/// A date cell: the day, or the three numbers that could be one, and the
/// clock behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct When {
    day: Day,
    /// `HH:MM:SS[.f]` with the cell's own offset, if it has one.
    pub clock: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    Known(u32, u32, u32),
    Open(u32, u32, u32, bool),
}
impl When {
    pub fn open(&self) -> bool {
        matches!(self.day, Day::Open(..))
    }
    /// `YYYY-MM-DD` with the numbers read in `order`; `None` when that is no
    /// day Bitcoin has seen.
    pub fn day(&self, order: Option<Order>) -> Option<String> {
        let (y, m, d) = match self.day {
            Day::Known(y, m, d) => (y, m, d),
            Day::Open(a, b, c, short) => match (order?, short) {
                (Order::Dmy, _) => (c, b, a),
                (Order::Mdy, _) => (c, a, b),
                (Order::Ymd, true) => (a, b, c),
                (Order::Ymd, false) => return None,
            },
        };
        let y = if y < 100 { 2000 + y } else { y };
        let day = format!("{y:04}-{m:02}-{d:02}");
        ((2009..2100).contains(&y) && crate::time::timestamp(&day).is_ok()).then_some(day)
    }
}

fn regex(cell: &'static OnceLock<regex::Regex>, source: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(source).unwrap())
}
/// A clock as ISO writes it, with its offset when the cell has one.
pub(super) fn clock(raw: &str) -> Option<String> {
    static CLOCK: OnceLock<regex::Regex> = OnceLock::new();
    if !raw.contains(':') || raw.len() > 40 {
        return None;
    }
    let c = regex(&CLOCK, r"(?i)^([0-9]{1,2}):([0-9]{2})(?::([0-9]{2})(?:[.,]([0-9]+))?)?\s*(AM|PM)?\s*(Z|UTC|GMT|CET|CEST|MEZ|MESZ|Uhr|(?:UTC|GMT)?[+-][0-9]{2}:?[0-9]{2})?$")
        .captures(raw.trim())?;
    let mut hour: u32 = c[1].parse().ok()?;
    if let Some(half) = c.get(5) {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12
            + if half.as_str().eq_ignore_ascii_case("pm") {
                12
            } else {
                0
            };
    }
    let second = c.get(3).map_or("00", |s| s.as_str());
    if hour > 23 || &c[2] > "59" || second > "59" {
        return None;
    }
    let fraction = c
        .get(4)
        .map_or(String::new(), |f| format!(".{}", f.as_str()));
    let zone = c.get(6).map(|z| z.as_str().to_uppercase());
    let zone = match zone.as_deref() {
        None | Some("UHR") => String::new(),
        Some("Z" | "UTC" | "GMT") => "+00:00".into(),
        Some("CET" | "MEZ") => "+01:00".into(),
        Some("CEST" | "MESZ") => "+02:00".into(),
        Some(offset) => {
            let digits: String = offset.chars().filter(char::is_ascii_digit).collect();
            let sign = if offset.contains('-') { '-' } else { '+' };
            format!("{sign}{}:{}", &digits[..2], &digits[2..])
        }
    };
    Some(format!("{hour:02}:{}:{second}{fraction}{zone}", &c[2]))
}

fn month(word: &str) -> Option<u32> {
    let word = word.to_lowercase();
    let start: String = word.chars().take(3).collect();
    let at = match start.as_str() {
        "jan" | "jän" => 1,
        "feb" => 2,
        "mar" | "mär" | "mrz" => 3,
        "apr" => 4,
        "may" | "mai" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" | "okt" => 10,
        "nov" => 11,
        "dec" | "dez" => 12,
        _ => return None,
    };
    Some(at)
}

pub(super) fn when(raw: &str) -> Option<When> {
    static NUMERIC: OnceLock<regex::Regex> = OnceLock::new();
    let raw = raw.trim();
    if raw.len() < 6 || raw.len() > 48 || !raw.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let time = |rest: &str| -> Option<Option<String>> {
        let rest = rest
            .trim_start_matches(['T', ',', ' '])
            .trim_start_matches("um ")
            .trim();
        if rest.is_empty() {
            Some(None)
        } else {
            clock(rest).map(Some)
        }
    };
    if let Some(c) = regex(
        &NUMERIC,
        r"^(\d{1,4})([-/.])(\d{1,2})([-/.])(\d{4}|\d{1,2})(\D.*)?$",
    )
    .captures(raw)
    {
        if c[2] != c[4] {
            return None;
        }
        let n = |i: usize| c[i].parse::<u32>().ok();
        let (a, b, d) = (n(1)?, n(3)?, n(5)?);
        let day = match (c[1].len(), c[5].len()) {
            (4, 1 | 2) => Day::Known(a, b, d),
            (1 | 2, 4 | 2) if &c[2] == "." => Day::Known(d, b, a),
            (1 | 2, 4) => Day::Open(a, b, d, false),
            (1 | 2, 2) => Day::Open(a, b, d, true),
            _ => return None,
        };
        return Some(When {
            day,
            clock: time(c.get(6).map_or("", |m| m.as_str()))?,
        });
    }
    // 2 Jan 2025, January 2, 2025 10:00, Thu 02. Jänner 2025
    if !raw.chars().any(char::is_alphabetic) {
        return None;
    }
    let (words, rest) = match raw.find(':') {
        Some(colon) => {
            let start = raw[..colon].rfind([' ', 'T', ','])? + 1;
            (&raw[..start], &raw[start..])
        }
        None => (raw, ""),
    };
    let (mut day, mut mon, mut year) = (None, None, None);
    for word in words
        .split([' ', ',', '.', '-', '/'])
        .filter(|w| !w.is_empty())
    {
        match word.parse::<u32>() {
            Ok(n) if word.len() == 4 && year.is_none() => year = Some(n),
            Ok(n) if n <= 31 && day.is_none() => day = Some(n),
            Ok(_) => return None,
            Err(_) => match month(word) {
                Some(m) if mon.is_none() => mon = Some(m),
                Some(_) => return None,
                // A weekday, or no date at all.
                None if word.chars().count() > 10 || mon.is_some() => return None,
                None => (),
            },
        }
    }
    Some(When {
        day: Day::Known(year?, mon?, day?),
        clock: time(rest)?,
    })
}
/// Seconds or milliseconds since 1970, for a column whose header says time.
pub(super) fn epoch(raw: &str) -> Option<String> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds = match raw.len() {
        10 => raw,
        13 => &raw[..10],
        _ => return None,
    };
    let seconds = seconds
        .parse::<i64>()
        .ok()
        .filter(|s| (1_230_940_800..4_102_444_800).contains(s))?;
    let mut stamp = crate::time::shifted("1970-01-01T00:00:00+00:00", seconds).ok()?;
    if raw.len() == 13 && &raw[10..] != "000" {
        stamp.insert_str(stamp.len() - 1, &format!(".{}", &raw[10..]));
    }
    Some(stamp)
}

/// What a column's first cells look like.
#[derive(Clone, Debug, Default)]
pub(super) struct Shape {
    pub filled: usize,
    pub dates: usize,
    pub epochs: usize,
    pub clocks: usize,
    pub numbers: usize,
    pub fractions: usize,
    pub bitcoin: usize,
    pub fiat: usize,
    /// Tickers of any kind, Bitcoin and fiat included.
    pub codes: usize,
    pub pairs: usize,
    pub txids: usize,
    pub known_labels: usize,
    pub labels: std::collections::BTreeSet<String>,
}
/// Cells looked at to tell a column's kind.
const SHAPED: usize = 400;
/// More different texts than this are no list of row types.
pub(super) const MAX_LABELS: usize = 40;
impl Shape {
    pub fn of<'a>(cells: impl Iterator<Item = &'a str>) -> Self {
        let mut shape = Self::default();
        for cell in cells
            // A closing `Total` line says nothing about its columns.
            .filter(|c| !c.is_empty() && !words::sum_line(c))
            .take(SHAPED)
        {
            shape.filled += 1;
            let mut plain = true;
            if when(cell).is_some() {
                shape.dates += 1;
                plain = false;
            } else if clock(cell).is_some() {
                shape.clocks += 1;
                plain = false;
            } else if let Some(n) = number(cell) {
                shape.numbers += 1;
                shape.fractions += usize::from(n.ambiguous.is_none() && n.text.contains('.'));
                shape.epochs += usize::from(epoch(cell).is_some());
                plain = false;
            } else if let Some(code) = ticker(cell) {
                shape.codes += 1;
                shape.bitcoin += usize::from(bitcoin(&code));
                shape.fiat += usize::from(fiat(&code));
            } else if pair(cell).is_some() {
                shape.pairs += 1;
            } else if txid(cell) {
                shape.txids += 1;
                plain = false;
            } else if words::label(cell) != words::Label::Unknown {
                shape.known_labels += 1;
            } else if code_shaped(cell) {
                shape.codes += 1;
            }
            if plain && shape.labels.len() <= MAX_LABELS {
                shape.labels.insert(ledger::key(cell));
            }
        }
        shape
    }
    /// At least nine tenths of the cells.
    pub fn mostly(&self, count: usize) -> bool {
        count > 0 && count * 10 >= self.filled * 9
    }
}
