//! CPython ISO parsing, delegating to `kassiber_pytext::iso_datetime`.
//! Instants are microseconds since 0001-01-01; rendering retains fractions.
use kassiber_pytext::{iso_datetime, iso_days};

pub fn parse(raw: &str) -> Option<i64> {
    parse_with_offset(raw).map(|(instant, _)| instant)
}

/// Parse an ISO instant and retain whether its spelling includes a UTC offset.
pub fn parse_with_offset(raw: &str) -> Option<(i64, bool)> {
    let dt = iso_datetime(kassiber_pytext::strip(raw))?;
    let us = dt.utc_us();
    (0..315_537_897_600_000_000)
        .contains(&us)
        .then_some((us, dt.offset_us.is_some()))
}

pub const UNIX: i64 = 62_135_596_800_000_000;
pub fn format(us: i64) -> Option<String> {
    if !(0..315_537_897_600_000_000).contains(&us) {
        return None;
    }
    let day = us / 86_400_000_000;
    let mut lo = 1;
    let mut hi = 10000;
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if iso_days(mid, 1, 1)? <= day {
            lo = mid
        } else {
            hi = mid
        }
    }
    let year = lo;
    let month = (1..=12)
        .rev()
        .find(|m| iso_days(year, *m, 1).is_some_and(|d| d <= day))?;
    let date = day - iso_days(year, month, 1)? + 1;
    let sec = us / 1_000_000 % 86400;
    let fraction = us % 1_000_000;
    let tail = if fraction == 0 {
        String::new()
    } else {
        format!(".{fraction:06}")
    };
    Some(format!(
        "{year:04}-{month:02}-{date:02}T{:02}:{:02}:{:02}{tail}Z",
        sec / 3600,
        sec / 60 % 60,
        sec % 60
    ))
}
pub fn now() -> i64 {
    UNIX + std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock")
        .as_micros() as i64
}
pub fn iso_now() -> String {
    format(now()).expect("current date")
}
/// Unix seconds of a [`parse`]d instant; the inverse of [`epoch`].
pub fn unix(us: i64) -> i64 {
    (us - UNIX).div_euclid(1_000_000)
}
pub fn epoch(seconds: i64) -> Option<String> {
    format(UNIX.checked_add(seconds.checked_mul(1_000_000)?)?)
}
