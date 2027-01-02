//! Number, money and date formatting that matches the desktop UI's `Intl` output
//! (ui-tauri/src/lib/currency.ts and overview-dashboard/model.ts) byte for byte where it matters.

const NBSP: char = '\u{a0}';

/// Locale conventions the web picks per fiat (`localeForFiat`).
#[derive(Clone, Copy)]
struct Loc {
    group: char,
    decimal: char,
    /// Symbol before the number with a no-break space (de-AT `€ 1,00`), or glued (en-US `$1.00`).
    prefix_space: bool,
    /// Plain-number grouping (de-AT uses NBSP for plain numbers, `.` inside currency).
    /// Standard ISO 4217 fraction digits (0 for JPY/KRW/ISK, 2 for EUR/USD/GBP/CHF/…).
    decimals: usize,
}

fn loc(cur: &str) -> Loc {
    match cur {
        "USD" | "GBP" | "CAD" | "AUD" | "NZD" | "SGD" | "HKD" | "MXN" | "INR" | "CNY" => Loc {
            group: ',',
            decimal: '.',
            prefix_space: false,
            decimals: 2,
        },
        "JPY" | "KRW" => Loc {
            group: ',',
            decimal: '.',
            prefix_space: false,
            decimals: 0,
        },
        "ZAR" => Loc {
            group: ',',
            decimal: '.',
            prefix_space: true,
            decimals: 2,
        },
        "CHF" => Loc {
            group: '’',
            decimal: '.',
            prefix_space: true,
            decimals: 2,
        },
        "ISK" => Loc {
            group: '.',
            decimal: ',',
            prefix_space: true,
            decimals: 0,
        },
        _ => Loc {
            group: '.',
            decimal: ',',
            prefix_space: true,
            decimals: 2,
        },
    }
}

pub fn symbol(cur: &str) -> String {
    match cur {
        "EUR" => "€".into(),
        "USD" => "$".into(),
        "GBP" => "£".into(),
        "CHF" => "CHF".into(),
        "JPY" => "¥".into(),
        "CNY" => "CN¥".into(),
        "KRW" => "₩".into(),
        "CAD" => "CA$".into(),
        "AUD" => "A$".into(),
        "NZD" => "NZ$".into(),
        "SGD" => "S$".into(),
        "HKD" => "HK$".into(),
        "MXN" => "MX$".into(),
        "INR" => "₹".into(),
        "ZAR" => "R".into(),
        other => other.into(),
    }
}

/// Groups the integer digits of `digits` with `sep`, starting at `min_group` digits
/// (de-AT leaves four-digit numbers ungrouped in compact notation only).
fn group(digits: &str, sep: char, min_len: usize) -> String {
    if digits.len() < min_len {
        return digits.to_owned();
    }
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(ch);
    }
    out
}

/// `value` rounded half away from zero to `frac` digits, as integer and fraction digit strings.
fn split(value: f64, frac: usize) -> (String, String) {
    // `Intl` rounds half away from zero; `{:.N}` rounds exact halves to even.
    let p = 10f64.powi(frac as i32);
    let s = format!("{:.*}", frac, (value.abs() * p).round() / p);
    match s.split_once('.') {
        Some((i, f)) => (i.to_owned(), f.to_owned()),
        None => (s, String::new()),
    }
}

fn currency_with(value: f64, cur: &str, frac: usize, min_group: usize) -> String {
    let (int, f) = split(value, frac);
    currency_parts(value < 0.0, &int, &f, cur, min_group)
}

/// Country forms already round in decimal, sometimes to whole units.
pub fn form_amount(raw: &str, cur: &str) -> Option<String> {
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    let (int, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if int.is_empty()
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(currency_parts(raw.starts_with('-'), int, fraction, cur, 0))
}

fn currency_parts(negative: bool, int: &str, f: &str, cur: &str, min_group: usize) -> String {
    let l = loc(cur);
    let mut num = group(int, l.group, min_group);
    if !f.is_empty() {
        num.push(l.decimal);
        num.push_str(f);
    }
    let sign = if negative && num.chars().any(|c| c.is_ascii_digit() && c != '0') {
        "-"
    } else {
        ""
    };
    let sym = symbol(cur);
    if l.prefix_space {
        format!("{sign}{sym}{NBSP}{num}")
    } else {
        format!("{sign}{sym}{num}")
    }
}

/// The open book's accounting currency ([`crate::model::Snapshot::book_currency`]), the currency
/// of journal and transaction amounts whose daemon fields keep historical `*Eur` names. A reply
/// that carries its own `fiatCurrency` should win over this. `EUR` before the book has loaded.
pub fn book_currency(app: &crate::app::App) -> String {
    app.snapshot()
        .map(crate::model::Snapshot::book_currency)
        .unwrap_or_else(|| "EUR".into())
}

/// `formatFiatAmount`: currency style with the currency's ISO fraction digits (0 for JPY/KRW/ISK, 2 otherwise).
pub fn fiat(value: f64, cur: &str) -> String {
    if !value.is_finite() {
        return crate::i18n::t("common:state.unpriced");
    }
    currency_with(value, cur, loc(cur).decimals, 0)
}

/// Unit quotes can be smaller than a cent. Show up to four significant
/// digits below one currency unit, keeping the usual minimum decimals.
pub fn unit_price(value: f64, cur: &str) -> String {
    if !value.is_finite() || value == 0.0 || value.abs() >= 1.0 {
        return fiat(value, cur);
    }
    let digits = (3.0 - value.abs().log10().floor()) as usize;
    if digits > 16 {
        let scientific = format!("{:.3e}", value.abs());
        let (int, fraction) = scientific.split_once('.').expect("three fractional digits");
        return currency_parts(value < 0.0, int, fraction, cur, 0);
    }
    let (int, mut fraction) = split(value, digits);
    let minimum = loc(cur).decimals;
    while fraction.len() > minimum && fraction.ends_with('0') {
        fraction.pop();
    }
    currency_parts(value < 0.0, &int, &fraction, cur, 0)
}

/// `formatWholeFiatAmount`: no fraction digits.
pub fn fiat_whole(value: f64, cur: &str) -> String {
    if !value.is_finite() {
        return crate::i18n::t("common:state.unpriced");
    }
    currency_with(value.round(), cur, 0, 0)
}

/// `formatCompactFiatAmount` / compact currency notation with no fraction digits.
/// Suffixes (`K`/`M`/`B`/`T` vs `Mio.`/`Mrd.`/`Bio.`) follow the active UI language while
/// keeping each currency's symbol and grouping conventions.
pub fn fiat_compact(value: f64, cur: &str) -> String {
    fiat_compact_in(value, cur, crate::i18n::lang())
}

/// Compact currency notation in an explicit UI language.
pub fn fiat_compact_in(value: f64, cur: &str, lang: crate::i18n::Lang) -> String {
    if !value.is_finite() {
        return crate::i18n::t_in("common:state.unpriced", lang);
    }
    let l = loc(cur);
    let abs = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };
    let sym = symbol(cur);
    let german = lang.is_german();
    let (scaled, suffix) = if german {
        match abs {
            a if a >= 1e12 => (a / 1e12, "Bio."),
            a if a >= 1e9 => (a / 1e9, "Mrd."),
            a if a >= 1e6 => (a / 1e6, "Mio."),
            a => (a, ""),
        }
    } else {
        match abs {
            a if a >= 1e12 => (a / 1e12, "T"),
            a if a >= 1e9 => (a / 1e9, "B"),
            a if a >= 1e6 => (a / 1e6, "M"),
            a if a >= 1e3 => (a / 1e3, "K"),
            a => (a, ""),
        }
    };
    let digits = format!("{:.0}", scaled.round());
    if suffix.is_empty() {
        // German compact keeps grouping off below five digits (`€ 1235`, `€ 71.420`).
        let num = group(&digits, l.group, 5);
        return if l.prefix_space {
            format!("{sign}{sym}{NBSP}{num}")
        } else {
            format!("{sign}{sym}{num}")
        };
    }
    if german {
        format!("{sign}{digits}{NBSP}{suffix}{NBSP}{sym}")
    } else if l.prefix_space {
        format!("{sign}{sym}{NBSP}{digits}{suffix}")
    } else {
        format!("{sign}{sym}{digits}{suffix}")
    }
}

/// A fiat amount without its symbol, for an axis that names the currency once.
pub fn plain_number(value: f64, cur: &str) -> String {
    let (int, _) = split(value.round(), 0);
    let sign = if value.round() < 0.0 { "-" } else { "" };
    format!("{sign}{}", group(&int, loc(cur).group, 0))
}

/// `formatBtc(btc, {precision, sign})`: `₿ 1.23400000`, signed `+ ₿ …` / `− ₿ …`.
pub fn btc(value: f64, precision: usize, sign: bool) -> String {
    let lead = if sign {
        if value >= 0.0 { "+ " } else { "\u{2212} " }
    } else {
        ""
    };
    format!("{lead}₿ {:.*}", precision, value.abs())
}

/// An amount of `asset`: bitcoin as [`btc`], any other coin with its own name and without
/// padding zeros (`+ 0.071 ETH`).
pub fn coin(value: f64, asset: &str, precision: usize, sign: bool) -> String {
    if asset.is_empty() || crate::custody::model::is_bitcoin(asset) {
        return btc(value, precision, sign);
    }
    let text = btc(value, precision, sign).replacen("₿ ", "", 1);
    let text = match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.'),
        false => &text,
    };
    format!("{text} {asset}")
}

/// Signed fiat with a spaced sign: `+ € 1.234,56`.
pub fn signed_fiat(value: f64, cur: &str) -> String {
    let lead = if value >= 0.0 { "+ " } else { "\u{2212} " };
    format!("{lead}{}", fiat(value.abs(), cur))
}

/// `formatSignedMsatBtc`: 8 decimals, 11 when the change is below a satoshi.
pub fn signed_msat_btc(msat: i128) -> String {
    let lead = if msat >= 0 { "+ " } else { "\u{2212} " };
    let abs = msat.unsigned_abs();
    if !abs.is_multiple_of(1000) {
        format!(
            "{lead}₿ {}.{:011}",
            abs / 100_000_000_000,
            abs % 100_000_000_000
        )
    } else {
        let sat = abs / 1000;
        format!("{lead}₿ {}.{:08}", sat / 100_000_000, sat % 100_000_000)
    }
}

/// `formatSignedMsatSats`: `+ 1.234 sats` (en grouping) or `+ N sats R msat`.
pub fn signed_msat_sats(msat: i128) -> String {
    let lead = if msat >= 0 { "+ " } else { "\u{2212} " };
    let abs = msat.unsigned_abs();
    let sats = group(&(abs / 1000).to_string(), ',', 0);
    if abs.is_multiple_of(1000) {
        format!("{lead}{sats} sats")
    } else {
        format!("{lead}{sats} sats {} msat", abs % 1000)
    }
}

/// Localize an exact decimal without grouping or parsing it as a float.
pub fn decimal_input(s: &str) -> String {
    decimal_input_in(s, crate::i18n::lang())
}

pub fn decimal_input_in(s: &str, lang: crate::i18n::Lang) -> String {
    use crate::i18n::Lang;
    match lang {
        Lang::De | Lang::DeDe => s.replace('.', ","),
        Lang::En | Lang::DeCh => s.to_owned(),
    }
}

/// Plain count in the UI locale (`en`): `1,234`.
pub fn count(n: usize) -> String {
    count_in(n, crate::i18n::lang())
}

/// A count in a UI language's grouping (`formatCount`):
/// en `1,234`, de-AT `1\u{a0}234`, de-DE `1.234`, de-CH `1’234`.
pub fn count_in(n: usize, lang: crate::i18n::Lang) -> String {
    let sep = match lang {
        crate::i18n::Lang::En => ',',
        crate::i18n::Lang::De => NBSP,
        crate::i18n::Lang::DeDe => '.',
        crate::i18n::Lang::DeCh => '’',
    };
    group(&n.to_string(), sep, 0)
}

/// `formatBtcAxisFitted` with the tick's `₿ ` shortened to `₿`. Like `formatBtc` without
/// `sign`, it prints the absolute value.
pub fn btc_axis(value: f64, domain: Option<(f64, f64)>) -> String {
    btc_axis_tick(value, domain, 0)
}

/// An axis tick: as `btc_axis`, with at least the decimals the axis' tick step needs, so two
/// ticks never print the same label (`₿0.0008` and `₿0.0016`, not `₿0.001` twice).
pub fn btc_axis_tick(value: f64, domain: Option<(f64, f64)>, min_decimals: usize) -> String {
    let precision = match domain {
        Some((lo, hi)) if hi > lo && value.abs() > 0.0 => {
            let step = (hi - lo) / 4.0;
            let a = if step > 0.0 {
                (-step.log10()).ceil()
            } else {
                0.0
            };
            let b = 2.0 - value.abs().log10().floor();
            a.max(b).clamp(0.0, 6.0) as usize
        }
        _ => {
            if value.abs() >= 10.0 {
                0
            } else if value.abs() >= 1.0 {
                2
            } else {
                3
            }
        }
    }
    .max(min_decimals);
    format!("₿{:.*}", precision, value.abs())
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// de-AT short month names as `Intl` writes them (Austrian `Jän.`; short names for March to July).
const MONTHS_DE: [&str; 12] = [
    "Jän.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sep.", "Okt.", "Nov.", "Dez.",
];
/// de-DE / de-CH short month names (`Jan.`).
const MONTHS_DE_STANDARD: [&str; 12] = [
    "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sep.", "Okt.", "Nov.", "Dez.",
];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_LONG_DE: [&str; 12] = [
    "Jänner",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];
const MONTHS_LONG_DE_STANDARD: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

/// All 12 short month names for `lang` (canonical single source across the desktop UI).
pub fn short_months_in(lang: crate::i18n::Lang) -> &'static [&'static str; 12] {
    match lang {
        crate::i18n::Lang::En => &MONTHS,
        crate::i18n::Lang::De => &MONTHS_DE,
        crate::i18n::Lang::DeDe | crate::i18n::Lang::DeCh => &MONTHS_DE_STANDARD,
    }
}

/// All 12 full month names for `lang` (canonical single source across the desktop UI).
pub fn long_months_in(lang: crate::i18n::Lang) -> &'static [&'static str; 12] {
    match lang {
        crate::i18n::Lang::En => &MONTHS_LONG,
        crate::i18n::Lang::De => &MONTHS_LONG_DE,
        crate::i18n::Lang::DeDe | crate::i18n::Lang::DeCh => &MONTHS_LONG_DE_STANDARD,
    }
}

/// The UI language's short month name (1-based): en `Jan`, de `Jän.`.
pub fn short_month_ui(m: u32) -> &'static str {
    short_months_in(crate::i18n::lang())[m.clamp(1, 12) as usize - 1]
}

/// The UI language's full month name (1-based): en `January`, de `Jänner`.
pub fn long_month_ui(m: u32) -> &'static str {
    long_months_in(crate::i18n::lang())[m.clamp(1, 12) as usize - 1]
}

/// A civil UTC date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    pub y: i32,
    pub m: u32,
    pub d: u32,
}

impl Day {
    /// `YYYY-MM-DD…`
    pub fn parse(s: &str) -> Option<Day> {
        let b = s.get(0..10)?;
        let y = b.get(0..4)?.parse().ok()?;
        let m = b.get(5..7)?.parse().ok()?;
        let d = b.get(8..10)?.parse().ok()?;
        (1..=12).contains(&m).then_some(Day { y, m, d })
    }
    /// Days since 1970-01-01 (Howard Hinnant's algorithm).
    pub fn epoch_days(self) -> i64 {
        let y = if self.m <= 2 {
            self.y as i64 - 1
        } else {
            self.y as i64
        };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (self.m as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + self.d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
    pub fn from_epoch_days(z: i64) -> Day {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32;
        Day { y, m, d }
    }
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
    pub fn numeric_ui(self) -> String {
        if crate::i18n::lang().is_german() {
            format!("{:02}.{:02}.{:04}", self.d, self.m, self.y)
        } else {
            self.iso()
        }
    }
    /// `Mar 24` (`month: short, year: 2-digit`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn month_year(self) -> String {
        format!(
            "{} {:02}",
            MONTHS[self.m as usize - 1],
            self.y.rem_euclid(100)
        )
    }
    /// `Mar 5`.
    pub fn month_day(self) -> String {
        format!("{} {}", MONTHS[self.m as usize - 1], self.d)
    }
    /// `Mar 5, 2024`.
    pub fn long(self) -> String {
        format!("{} {}, {}", MONTHS[self.m as usize - 1], self.d, self.y)
    }

    // UI-language variants (`toLocaleDateString(currentUiLocale(), …)` in the web): English is
    // the en-US output above; German is de-AT's short months (`Jän.`, `März`, `Juni`).

    /// `{month: "short", year: "2-digit"}`: en `Mar 24`, de `März 24`.
    pub fn month_year_ui(self) -> String {
        let lang = crate::i18n::lang();
        format!(
            "{} {:02}",
            short_months_in(lang)[self.m as usize - 1],
            self.y.rem_euclid(100)
        )
    }
    /// `{month: "short", day: "numeric"}`: en `Mar 5`, de `5. März`.
    pub fn month_day_ui(self) -> String {
        let lang = crate::i18n::lang();
        if lang.is_german() {
            format!("{}. {}", self.d, short_months_in(lang)[self.m as usize - 1])
        } else {
            self.month_day()
        }
    }
    /// `{month: "short", day: "numeric", year: "numeric"}`: en `Mar 5, 2024`, de `5. März 2024`.
    pub fn long_ui(self) -> String {
        let lang = crate::i18n::lang();
        if lang.is_german() {
            format!(
                "{}. {} {}",
                self.d,
                short_months_in(lang)[self.m as usize - 1],
                self.y
            )
        } else {
            self.long()
        }
    }
}

/// Seconds since the epoch for an RFC 3339 / `YYYY-MM-DD[ T]HH:MM[:SS][.fff][Z]` timestamp (UTC).
pub fn parse_ts(s: &str) -> Option<f64> {
    let day = Day::parse(s)?;
    let rest = s.get(10..).unwrap_or("");
    let rest = rest.trim_start_matches(['T', ' ']);
    let mut secs = 0.0;
    if rest.len() >= 5 {
        let hh: f64 = rest.get(0..2)?.parse().ok()?;
        let mm: f64 = rest.get(3..5)?.parse().ok()?;
        let ss: f64 = rest.get(6..8).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let frac: f64 = rest
            .get(8..)
            .filter(|r| r.starts_with('.'))
            .map(|r| r.trim_end_matches(|c: char| !c.is_ascii_digit()))
            .and_then(|r| format!("0{r}").parse().ok())
            .unwrap_or(0.0);
        secs = hh * 3600.0 + mm * 60.0 + ss + frac;
    }
    Some(day.epoch_days() as f64 * 86_400.0 + secs)
}

pub fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `just now` / `5m ago` / `3h ago` / `2d ago`.
pub fn relative(ts: &str, now: f64) -> Option<String> {
    let dt = (now - parse_ts(ts)?).max(0.0);
    Some(match dt {
        d if d < 60.0 => "just now".into(),
        d if d < 3600.0 => format!("{}m ago", (d / 60.0).floor()),
        d if d < 86_400.0 => format!("{}h ago", (d / 3600.0).floor()),
        d => format!("{}d ago", (d / 86_400.0).floor()),
    })
}

/// `formatShortDate`: `YYYY-MM-DD HH:MM`.
pub fn short_date(s: Option<&str>) -> String {
    match s {
        Some(s) if !s.is_empty() => s
            .replace('T', " ")
            .trim_end_matches('Z')
            .chars()
            .take(16)
            .collect(),
        _ => "—".into(),
    }
}

/// The time the backend stores for a transaction whose source reported none (unconfirmed,
/// replaced, or an untimed Lightning or import row), `kassiber_envelope::occurred_at::UNKNOWN`.
const UNKNOWN_TIME: &str = "1970-01-01T00:00:00Z";

/// Whether a transaction time (`occurredAt`, the `date` "YYYY-MM-DD HH:MM" cut, or its first ten
/// characters) is the stored placeholder rather than a real time.
pub fn is_unknown_time(s: &str) -> bool {
    let s = s.trim().replace(' ', "T");
    s.len() >= 10 && UNKNOWN_TIME.starts_with(&s)
}

/// A transaction's date text, or its wording when the backend stored the placeholder:
/// "Unconfirmed", or "Unknown" when the row says it is confirmed (`conf > 0`).
pub fn tx_date(s: &str, confirmed: bool) -> String {
    if !is_unknown_time(s) {
        s.to_owned()
    } else if confirmed {
        crate::i18n::t("journals:review.unknownDate")
    } else {
        crate::i18n::t("common:state.unconfirmed")
    }
}

/// `first8…last6` for ids longer than 18 characters.
pub fn compact_id(id: &str) -> String {
    if id.chars().count() > 18 {
        let head: String = id.chars().take(8).collect();
        let tail: String = id
            .chars()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("{head}…{tail}")
    } else {
        id.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_unit_prices_remain_visible_without_changing_money_totals() {
        assert_eq!(unit_price(1.23456e-14, "EUR"), "€\u{a0}1,235e-14");
        assert_eq!(unit_price(-1.23456e-14, "USD"), "-$1.235e-14");
        assert_eq!(unit_price(0.0000123456, "USD"), "$0.00001235");
        assert_eq!(unit_price(0.90123, "EUR"), "€\u{a0}0,9012");
        assert_eq!(unit_price(0.9, "EUR"), fiat(0.9, "EUR"));
        assert_eq!(unit_price(12345.6, "USD"), fiat(12345.6, "USD"));
        assert_eq!(fiat(0.0000123456, "USD"), "$0.00");
    }

    #[test]
    fn only_bitcoin_carries_the_bitcoin_sign() {
        for (value, asset, sign, text) in [
            (0.071, "BTC", true, "+ ₿ 0.07100000"),
            (0.071, "LBTC", false, "₿ 0.07100000"),
            (0.071, "L-BTC", false, "₿ 0.07100000"),
            (0.071, "ETH", true, "+ 0.071 ETH"),
            (-2100., "USDT", true, "\u{2212} 2100 USDT"),
            (0., "ETH", false, "0 ETH"),
        ] {
            assert_eq!(coin(value, asset, 8, sign), text);
        }
        assert_eq!(coin(2100., "USDT", 0, false), "2100 USDT");
    }

    /// The book's own currency wins; before a book is open the formatter falls back to EUR.
    #[test]
    fn book_currency_follows_the_open_book() {
        use crate::app::Load;
        use crate::model::Snapshot;
        let mut app = crate::app::tests::quiet_app();
        assert_eq!(book_currency(&app), "EUR");
        let snap = |v: serde_json::Value| Snapshot::parse(&v).expect("snapshot");
        app.overview = Load::Ready(snap(serde_json::json!({
            "fiat": {"fiatCurrency": "usd"},
            "marketRate": {"fiatCurrency": "USD", "rate": 95_000.0},
        })));
        assert_eq!(book_currency(&app), "USD");
        assert_eq!(fiat(-1234.5, &book_currency(&app)), "-$1,234.50");
        // No fiat block yet: the market rate is quoted in the profile currency too.
        app.overview = Load::Ready(snap(serde_json::json!({
            "marketRate": {"fiatCurrency": "GBP"},
        })));
        assert_eq!(book_currency(&app), "GBP");
        app.overview = Load::Ready(snap(serde_json::json!({"fiat": {"fiatCurrency": " "}})));
        assert_eq!(book_currency(&app), "EUR");
    }

    #[test]
    fn matches_intl_de_at() {
        assert_eq!(fiat(71_420.18, "EUR"), "€\u{a0}71.420,18");
        assert_eq!(fiat(-4321.5, "EUR"), "-€\u{a0}4.321,50");
        assert_eq!(
            fiat_compact_in(1_131_296.07, "EUR", crate::i18n::Lang::De),
            "1\u{a0}Mio.\u{a0}€"
        );
        assert_eq!(
            fiat_compact_in(2_500_000_000.0, "EUR", crate::i18n::Lang::De),
            "3\u{a0}Mrd.\u{a0}€"
        );
        assert_eq!(
            fiat_compact_in(1234.567, "EUR", crate::i18n::Lang::De),
            "€\u{a0}1235"
        );
        assert_eq!(
            fiat_compact_in(71_420.18, "EUR", crate::i18n::Lang::De),
            "€\u{a0}71.420"
        );
        assert_eq!(
            fiat_compact_in(1_131_296.07, "EUR", crate::i18n::Lang::En),
            "€\u{a0}1M"
        );
        assert_eq!(
            fiat_compact_in(71_420.18, "USD", crate::i18n::Lang::En),
            "$71K"
        );
        assert_eq!(
            fiat_compact_in(2_000_000.0, "USD", crate::i18n::Lang::De),
            "2\u{a0}Mio.\u{a0}$"
        );
        assert_eq!(fiat_whole(1_131_296.07, "EUR"), "€\u{a0}1.131.296");
        assert_eq!(plain_number(71_420.18, "EUR"), "71.420");
    }

    #[test]
    fn international_currencies_use_iso_decimals_and_symbols() {
        assert_eq!(fiat(12_345.6, "JPY"), "¥12,346");
        assert_eq!(fiat(-500.0, "JPY"), "-¥500");
        assert_eq!(
            fiat_compact_in(1_500_000.0, "JPY", crate::i18n::Lang::En),
            "¥2M"
        );
        assert_eq!(fiat(1234.5, "AUD"), "A$1,234.50");
        assert_eq!(fiat(1234.5, "NZD"), "NZ$1,234.50");
        assert_eq!(fiat(1234.5, "INR"), "₹1,234.50");
        assert_eq!(fiat(1234.5, "ZAR"), "R\u{a0}1,234.50");
        assert_eq!(fiat(1234.5, "CAD"), "CA$1,234.50");
        assert_eq!(fiat(1234.5, "CHF"), "CHF\u{a0}1’234.50");
        assert_eq!(fiat(1234.5, "ISK"), "ISK\u{a0}1.235");
        assert_eq!(count_in(1_234, crate::i18n::Lang::En), "1,234");
        assert_eq!(count_in(1_234, crate::i18n::Lang::De), "1\u{a0}234");
        assert_eq!(count_in(1_234, crate::i18n::Lang::DeDe), "1.234");
        assert_eq!(count_in(1_234, crate::i18n::Lang::DeCh), "1’234");
    }

    #[test]
    fn decimal_input_preserves_precision_and_trailing_zeros() {
        use crate::i18n::Lang;
        let exact = "123456789012345678.00000000010";
        for lang in [Lang::De, Lang::DeDe] {
            assert_eq!(
                decimal_input_in(exact, lang),
                "123456789012345678,00000000010"
            );
        }
        for lang in [Lang::En, Lang::DeCh] {
            assert_eq!(decimal_input_in(exact, lang), exact);
        }
    }

    /// The stored placeholder time reads "Unconfirmed" (or "Unknown" when confirmed) in every
    /// cut the views use; real times, including others on 1970-01-01, pass through.
    #[test]
    fn placeholder_transaction_time_is_named_not_dated() {
        use crate::i18n::t;
        for cut in ["1970-01-01T00:00:00Z", "1970-01-01 00:00", "1970-01-01"] {
            assert!(is_unknown_time(cut), "{cut}");
            assert_eq!(tx_date(cut, false), t("common:state.unconfirmed"));
            assert_eq!(tx_date(cut, true), t("journals:review.unknownDate"));
        }
        for real in ["1970-01-01 00:01", "2026-11-21 20:11", "1970", ""] {
            assert!(!is_unknown_time(real), "{real}");
        }
        assert_eq!(tx_date("2026-11-21 20:11", false), "2026-11-21 20:11");
        assert_ne!(t("common:state.unconfirmed"), "common:state.unconfirmed");
    }

    #[test]
    fn btc_and_dates() {
        assert_eq!(btc(1.2345, 3, false), "₿ 1.234");
        assert_eq!(btc(-0.5, 4, true), "\u{2212} ₿ 0.5000");
        assert_eq!(signed_msat_btc(123_456_789_000), "+ ₿ 1.23456789");
        assert_eq!(signed_msat_btc(-1), "\u{2212} ₿ 0.00000000001");
        let d = Day {
            y: 2024,
            m: 3,
            d: 5,
        };
        assert_eq!(Day::from_epoch_days(d.epoch_days()), d);
        assert_eq!(d.month_year(), "Mar 24");
        assert_eq!(d.long(), "Mar 5, 2024");
        assert_eq!(parse_ts("1970-01-02T00:00:01Z"), Some(86_401.0));
        assert_eq!(
            compact_id("373b15e0a627488e80c3ad301d0fe61efdcfd3a2d8cf387b5577bb6faf3ea6cb"),
            "373b15e0…f3ea6cb".replace("f3ea6cb", "3ea6cb")
        );
    }
}
