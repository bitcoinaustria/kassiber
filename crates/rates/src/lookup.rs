//! Detached observations for local analyses. Keep requests in source order,
//! including duplicates. An old observation may explain a gap but cannot price it.
use super::*;

pub fn observations(
    conn: &Connection,
    pair: &str,
    times: &[String],
    max_minutes: i64,
) -> Result<Value> {
    let pair = require_price_pair(pair)?;
    if times.is_empty() || !(1..=1440).contains(&max_minutes) {
        return Err(validation("Invalid price lookup limits"));
    }
    let mut rows = Vec::with_capacity(times.len());
    for raw in times {
        let Some((at, true)) = time::parse_with_offset(raw) else {
            return Err(validation("Each instant needs an explicit UTC offset"));
        };
        let quote = cached_at_or_before(conn, &pair, raw)?.unwrap_or(Value::Null);
        let timestamp = text(&quote, "timestamp");
        let rate = text(&quote, "rate_exact");
        let status = match timestamp.and_then(time::parse) {
            Some(t) if at - t > max_minutes * 60_000_000 => "stale",
            Some(_)
                if rate.is_some_and(|r| {
                    kassiber_pydecimal::finite_price(r).is_ok_and(|v| v.is_positive())
                }) =>
            {
                "ok"
            }
            Some(_)
                if rate.is_none()
                    && match get(&quote, "rate") {
                        Some(Value::Float(n)) => n.is_finite() && *n > 0.0,
                        Some(Value::Int(n)) => n > &0.into(),
                        _ => false,
                    } =>
            {
                "precision_unavailable"
            }
            _ => "missing",
        };
        rows.push(dict([
            ("status", s(status)),
            (
                "rate",
                if status == "ok" {
                    optional(rate)
                } else {
                    Value::Null
                },
            ),
            ("timestamp", optional(timestamp)),
            ("source", optional(text(&quote, "source"))),
            ("granularity", optional(text(&quote, "granularity"))),
        ]));
    }
    Ok(Value::List(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgraded_numeric_quote_is_never_an_exact_price() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rates_cache(pair,timestamp,rate REAL,source,fetched_at,granularity,method);
        INSERT INTO rates_cache VALUES ('BTC-EUR','2025-01-01T10:00:00Z',23.12,'manual','','hourly','');
        ALTER TABLE rates_cache ADD COLUMN rate_exact TEXT;").unwrap();
        let times = ["2025-01-01T10:00:00Z", "2025-01-01T11:00:00Z"].map(String::from);
        let Value::List(rows) = observations(&conn, "BTC-EUR", &times, 30).unwrap() else {
            panic!()
        };
        assert_eq!(text(&rows[0], "status"), Some("precision_unavailable"));
        assert_eq!(text(&rows[0], "source"), Some("manual"));
        assert_eq!(text(&rows[1], "status"), Some("stale"));
        assert!(rows
            .iter()
            .all(|row| get(row, "rate") == Some(&Value::Null)));
    }

    #[test]
    fn exact_order_age_offsets_and_gaps() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity,method);
        INSERT INTO rates_cache VALUES ('BTC-EUR','2025-01-01T10:00:00Z',23.12,'23.1234567890123456789','manual','','hourly',''),
        ('BTC-EUR','2025-01-01T12:00:00Z',44,'44','manual','','hourly','');").unwrap();
        let times = [
            "2025-01-01T11:30:00+01:00",
            "2025-01-01T09:00:00Z",
            "2025-01-01T10:30:00.001Z",
            "2025-01-01T10:30:00Z",
        ]
        .map(String::from);
        let Value::List(rows) = observations(&conn, "BTC-EUR", &times, 30).unwrap() else {
            panic!()
        };
        assert_eq!(text(&rows[0], "rate"), Some("23.1234567890123456789"));
        assert_eq!(rows[0], rows[3]);
        assert_eq!(text(&rows[1], "status"), Some("missing"));
        assert_eq!(text(&rows[2], "status"), Some("stale"));
        assert_eq!(get(&rows[2], "rate"), Some(&Value::Null));
        assert!(observations(&conn, "BTC-EUR", &["2025-01-01T10:00:00".into()], 30).is_err());
    }
}
