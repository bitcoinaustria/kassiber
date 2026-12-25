//! CPython ISO filter timestamps, sharing calendar and clock rules with
//! `kassiber_pytext`.
use crate::sql::Result;
use kassiber_envelope::AppError;
use kassiber_pytext::{iso_clock as clock, iso_date_with_week_lookahead, iso_days as days};
use kassiber_store::rusqlite::{functions::FunctionFlags, Connection};

fn parsed(raw: &str) -> Option<i64> {
    let s = kassiber_pytext::strip(raw);
    let (day, used) = iso_date_with_week_lookahead(s.as_bytes(), true)?;
    let rest = s.get(used..)?;
    if rest.is_empty() {
        return Some(day * 86_400_000_000);
    }
    let separator = rest.chars().next()?;
    let rest = &rest[separator.len_utf8()..];
    let zone = rest.bytes().position(|b| matches!(b, b'Z' | b'+' | b'-'));
    let (local, offset) = if let Some(at) = zone {
        let zone = &rest[at..];
        let offset = if zone == "Z" {
            0
        } else {
            let value = clock(&zone.as_bytes()[1..], true)?;
            // CPython treats any all-zero h:m:s offset as UTC (fraction too).
            let value = if value < 1_000_000 { 0 } else { value };
            if zone.starts_with('-') {
                -value
            } else {
                value
            }
        };
        // CPython's time parser consumes one trailing separator before a
        // zone, or ignores the remainder after six fractional digits.
        let raw_local = &rest[..at];
        let local = if let Some(dot) = raw_local.find(['.', ',']) {
            let digits = raw_local[dot + 1..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count();
            if digits >= 6 {
                &raw_local[..dot + 1 + digits]
            } else if dot + 1 == raw_local.len() {
                &raw_local[..dot]
            } else {
                raw_local
            }
        } else if raw_local
            .chars()
            .last()
            .is_some_and(|c| !c.is_ascii_digit())
            || (!raw_local.contains(':') && matches!(raw_local.len(), 3 | 5))
        {
            &raw_local[..raw_local.char_indices().last()?.0]
        } else {
            raw_local
        };
        (clock(local.as_bytes(), false)?, offset)
    } else {
        (clock(rest.as_bytes(), false)?, 0)
    };
    Some(day * 86_400_000_000 + local - offset)
}

pub(crate) fn normalized(raw: &str) -> Option<i64> {
    let stripped = kassiber_pytext::strip(raw);
    let with_offset = stripped
        .strip_suffix('Z')
        .map(|prefix| format!("{prefix}+00:00"));
    parsed(with_offset.as_deref().unwrap_or(stripped))
}

/// Exact persisted instants, matching Python's best-effort timestamp parser.
pub(crate) fn instant(raw: &str) -> Option<i64> {
    normalized(raw).filter(|us| (0..315_537_897_600_000_000).contains(us))
}

/// Bound comparisons use exact microseconds, never lexical suffixes or SQLite
/// date functions (which round sub-millisecond instants). SQL names/operators
/// are internal literals. Unknown persisted values cannot satisfy a bound.
pub fn predicate(conn: &Connection, column: &str, op: &str) -> Result<String> {
    install_timestamp_us(conn)?;
    Ok(format!(
        "kassiber_timestamp_us({column}) {op} kassiber_timestamp_us(?)"
    ))
}

pub(crate) fn install_timestamp_us(conn: &Connection) -> Result<()> {
    let installed: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_function_list WHERE name='kassiber_timestamp_us')",
            [],
            |row| row.get(0),
        )
        .map_err(crate::sql::error)?;
    if !installed {
        conn.create_scalar_function(
            "kassiber_timestamp_us",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                Ok(context
                    .get::<Option<String>>(0)?
                    .as_deref()
                    .and_then(instant))
            },
        )
        .map_err(crate::sql::error)?;
    }
    Ok(())
}

pub fn timestamp(raw: Option<&str>, field: &str) -> Result<String> {
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return Ok(String::new());
    };
    let us = normalized(raw).ok_or_else(|| {
        AppError::new("validation", format!("Invalid {field} timestamp '{raw}'"))
            .with_hint("Use RFC3339 UTC like 2025-01-01T00:00:00Z")
    })?;
    format_timestamp(us)
}

/// Microseconds since 0001-01-01, the same epoch as the ISO parser.
pub(crate) fn format_timestamp(us: i64) -> Result<String> {
    if !(0..315_537_897_600_000_000).contains(&us) {
        return Err(AppError::new("internal_error", "date value out of range"));
    }
    let day = us / 86_400_000_000;
    let mut low = 1;
    let mut high = 10000;
    while low + 1 < high {
        let mid = (low + high) / 2;
        if days(mid, 1, 1).unwrap() <= day {
            low = mid;
        } else {
            high = mid;
        }
    }
    let year = low;
    let month = (1..=12)
        .rev()
        .find(|m| days(year, *m, 1).unwrap() <= day)
        .unwrap();
    let date = day - days(year, month, 1).unwrap() + 1;
    let secs = (us % 86_400_000_000) / 1_000_000;
    let fraction = us % 1_000_000;
    let fraction = if fraction == 0 {
        String::new()
    } else {
        format!(".{fraction:06}")
    };
    Ok(format!(
        "{year:04}-{month:02}-{date:02}T{:02}:{:02}:{:02}{fraction}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    ))
}
