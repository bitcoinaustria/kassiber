//! Check the unit prices attached to processed transactions, once per transaction.
//! Journal proceeds and carrying costs are not market prices.
use super::*;
use kassiber_pydecimal::{finite_price, Rounding};
use kassiber_rates::{time, transaction_rate_pair};
use kassiber_store::rusqlite::params;

fn price(value: &Sql) -> Option<Decimal> {
    finite_price(&kassiber_envelope::py_str(&py(value)))
        .ok()
        .filter(Decimal::is_positive)
}

fn text<'a>(row: &'a Row, field: &str) -> &'a str {
    match row.get(field) {
        Sql::Text(t) => t,
        _ => "",
    }
}

fn difference(used: &Decimal, reference: &Decimal) -> Option<String> {
    let c = &Context::RP2;
    used.sub(reference, c)
        .ok()?
        .mul(&Decimal::from(100i64), c)
        .ok()?
        .div(reference, c)
        .ok()?
        .to_fixed_places(2, Rounding::HalfUp)
        .ok()
}

/// Select a *different* cached source. Bound the indexed scan by date with room
/// for UTC offsets. Compare the actual instants, including fractions of seconds.
fn comparison(conn: &Connection, row: &Row, window: i64, used: &Decimal) -> Result<Py, AppError> {
    let Some(pair) = transaction_rate_pair(text(row, "asset"), text(row, "currency")) else {
        return Ok(Py::Null);
    };
    let Some(at) = time::parse(text(row, "at")).filter(|t| *t != time::UNIX) else {
        return Ok(Py::Null);
    };
    let day = 86_400_000_000;
    let from = time::format(at - window - day).unwrap_or_default();
    let to = time::format(at + day + 1_000_000).unwrap_or_else(|| "9999-12-32".into());
    let mut statement = conn
        .prepare_cached(
            "SELECT timestamp,source,COALESCE(NULLIF(rate_exact,''),rate),granularity
         FROM rates_cache WHERE pair=? AND timestamp BETWEEN ? AND ?
           AND lower(trim(source)) NOT IN ('','manual',lower(trim(?)))
         ORDER BY fetched_at DESC,rowid DESC",
        )
        .map_err(sql_error)?;
    let mut quotes = statement
        .query(params![pair, from, to, text(row, "provider")])
        .map_err(sql_error)?;
    let mut best = None;
    while let Some(quote) = quotes.next().map_err(sql_error)? {
        let stamp: String = quote.get(0).map_err(sql_error)?;
        let Some(instant) = time::parse(&stamp).filter(|t| (at - window..=at).contains(t)) else {
            continue;
        };
        if best.as_ref().is_some_and(|(t, _)| *t >= instant) {
            continue;
        }
        let Some(rate) = price(&quote.get(2).map_err(sql_error)?) else {
            continue;
        };
        best = Some((
            instant,
            dict([
                ("rate", s(rate.to_string())),
                ("source", py(&quote.get(1).map_err(sql_error)?)),
                ("timestamp", s(time::format(instant).unwrap_or(stamp))),
                ("granularity", py(&quote.get(3).map_err(sql_error)?)),
                (
                    "differencePercent",
                    difference(used, &rate).map_or(Py::Null, s),
                ),
            ]),
        ));
    }
    Ok(best.map_or(Py::Null, |(_, q)| q))
}

pub(super) fn page(conn: &Connection, check: &Py, limit: i64) -> Result<Py, AppError> {
    if !matches!(check, Py::Dict(_)) {
        return Err(AppError::new("validation", "price_check must be an object"));
    }
    let args = args_object(Some(check))?;
    unknown("price_check", &args, &["offset", "flagged"])?;
    let offset = match arg(&args, "offset") {
        None => Some(0),
        Some(Py::Int(n)) => i64::try_from(n).ok().filter(|n| *n >= 0),
        _ => None,
    }
    .ok_or_else(|| AppError::new("validation", "offset must be a nonnegative integer"))?;
    let flagged = match arg(&args, "flagged") {
        None => false,
        Some(Py::Bool(b)) => *b,
        _ => return Err(AppError::new("validation", "flagged must be a boolean")),
    };
    // Source metadata lives on the transaction. Only combine it with entries
    // from the same input revision, in one read snapshot.
    kassiber_setup::networks::read_snapshot(conn, || snapshot(conn, offset, flagged, limit))
}

fn snapshot(conn: &Connection, offset: i64, flagged: bool, limit: i64) -> Result<Py, AppError> {
    let profile = active(conn)?.profile;
    let result = |needs, more, rows| {
        dict([
            (
                "summary",
                dict([
                    ("needsJournals", Py::Bool(needs)),
                    (
                        "lastProcessedAt",
                        profile
                            .as_ref()
                            .map_or(Py::Null, |p| py(p.get("last_processed_at"))),
                    ),
                ]),
            ),
            ("hasMore", Py::Bool(more)),
            ("prices", Py::List(rows)),
        ])
    };
    let Some(profile) = &profile else {
        return Ok(result(false, false, vec![]));
    };
    let state = freshness(conn, profile)?;
    if state.status != "current" {
        return Ok(result(state.needs_processing, false, vec![]));
    }
    let window =
        kassiber_setup::book_settings::rate_age_minutes(conn, text(profile, "id"))? * 60_000_000;
    let rows = query(
        conn,
        "SELECT t.id AS transactionId,t.asset,w.label AS wallet,
            COALESCE(NULLIF(t.confirmed_at,''),t.occurred_at) AS at,
            COALESCE(NULLIF(t.fiat_rate_exact,''),t.fiat_rate) AS rate,
            COALESCE(NULLIF(t.pricing_provider,''),t.fiat_price_source,'') AS provider,
            t.pricing_timestamp AS timestamp,t.pricing_source_kind AS kind,
            t.pricing_method AS method,t.pricing_pair AS pair,
            t.pricing_granularity AS granularity,upper(trim(?1)) AS currency,
            (lower(trim(coalesce(t.pricing_source_kind,''))) IN ('manual','manual_override','manual_rate_cache')
               OR lower(trim(coalesce(t.fiat_price_source,'')))='manual') AS manual,
            (coalesce(t.pricing_quality,'')='coarse_fallback') AS coarse
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
         WHERE t.profile_id=?2 AND t.excluded=0
           AND upper(trim(coalesce(nullif(t.fiat_currency,''),?1)))=upper(trim(?1))
           AND (t.fiat_rate_exact IS NOT NULL OR t.fiat_rate IS NOT NULL)
           AND (?3=0 OR manual OR coarse)
           AND EXISTS (SELECT 1 FROM journal_entries je WHERE je.profile_id=t.profile_id AND je.transaction_id=t.id)
         ORDER BY t.occurred_at DESC,t.created_at DESC,t.id DESC LIMIT ?4 OFFSET ?5",
        &[
            profile.get("fiat_currency").clone(),
            profile.get("id").clone(),
            Sql::Integer(flagged.into()),
            Sql::Integer(limit+1),
            Sql::Integer(offset),
        ],
    )?;
    let mut prices = Vec::new();
    for row in rows.iter().take(limit as usize) {
        let used = price(row.get("rate"));
        let quote = match &used {
            Some(rate) => comparison(conn, row, window, rate)?,
            None => Py::Null,
        };
        let mut fields: Vec<_> = row
            .columns()
            .map(|(key, value)| {
                (
                    key,
                    match key {
                        "manual" | "coarse" => Py::Bool(truthy(value)),
                        "at" | "timestamp" => time::parse(text(row, key))
                            .and_then(time::format)
                            .map_or(Py::Null, s),
                        "rate" => used.as_ref().map_or(Py::Null, |d| s(d.to_string())),
                        _ => py(value),
                    },
                )
            })
            .collect();
        fields.push(("comparison", quote));
        prices.push(dict(fields));
    }
    Ok(result(false, rows.len() > limit as usize, prices))
}
