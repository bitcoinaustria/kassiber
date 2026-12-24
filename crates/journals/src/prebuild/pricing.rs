use super::*;
use std::collections::{BTreeMap, BTreeSet};

struct Transaction {
    id: String,
    occurred_at: String,
    confirmed_at: Option<String>,
    asset: String,
    direction: String,
    amount: Sql,
    fee: Sql,
    includes_fee: bool,
    currency: Option<String>,
    rate: Sql,
    value: Sql,
    rate_exact: Sql,
    value_exact: Sql,
}

struct CachedRate {
    pair: String,
    timestamp: String,
    rate: Sql,
    rate_exact: Sql,
    source: String,
    fetched_at: String,
    granularity: Option<String>,
    method: Option<String>,
}

enum Price {
    Finite(Decimal),
    Special(String),
}
impl Price {
    fn parse(raw: &str) -> Result<Self, Refusal> {
        let stripped = kassiber_pytext::strip(raw);
        match stripped.parse() {
            Ok(decimal) => Ok(Self::Finite(decimal)),
            Err(kassiber_pydecimal::DecimalError::NonFinite) => {
                let normalized = stripped.chars().filter(|&c| c != '_').collect::<String>();
                let sign = if normalized.starts_with('-') { "-" } else { "" };
                let unsigned = normalized.trim_start_matches(['+', '-']).to_lowercase();
                let text = if let Some(payload) = unsigned.strip_prefix("snan") {
                    format!("{sign}sNaN{}", payload.trim_start_matches('0'))
                } else if let Some(payload) = unsigned.strip_prefix("nan") {
                    format!("{sign}NaN{}", payload.trim_start_matches('0'))
                } else {
                    format!("{sign}Infinity")
                };
                Ok(Self::Special(text))
            }
            Err(error) => {
                let mut refusal = Refusal::new("AppError", format!("Invalid decimal value: {raw}"));
                refusal.code = Some("app_error".into());
                let mut cause = Refusal::new(
                    "InvalidOperation",
                    format!("[<class 'decimal.{}'>]", error.name()),
                );
                cause.retryable = None;
                refusal.cause = Some(Box::new(cause));
                Err(refusal)
            }
        }
    }
    fn multiply(&self, quantity: &Decimal, context: Context) -> Result<Self, Refusal> {
        match self {
            Self::Finite(d) => Ok(Self::Finite(d.mul(quantity, &context).map_err(arithmetic)?)),
            Self::Special(text) if text.contains("sNaN") => Err(Refusal::new(
                "InvalidOperation",
                "[<class 'decimal.InvalidOperation'>]",
            )),
            Self::Special(text) => Ok(Self::Special(text.clone())),
        }
    }
    fn divide(&self, quantity: &Decimal, context: Context) -> Result<Self, Refusal> {
        match self {
            Self::Finite(d) => Ok(Self::Finite(d.div(quantity, &context).map_err(arithmetic)?)),
            Self::Special(text) if text.contains("sNaN") => Err(Refusal::new(
                "InvalidOperation",
                "[<class 'decimal.InvalidOperation'>]",
            )),
            Self::Special(text) => Ok(Self::Special(text.clone())),
        }
    }
    fn exact(&self) -> Result<String, Refusal> {
        match self {
            Self::Finite(d) => Ok(d.to_fixed_string()?),
            Self::Special(text) => Ok(text.clone()),
        }
    }
    fn real(&self) -> Result<Sql, Refusal> {
        Ok(Sql::Real(match self {
            Self::Finite(d) => d
                .to_string()
                .parse()
                .map_err(|_| Refusal::new("OverflowError", "decimal float conversion failed"))?,
            Self::Special(text) if text.contains("sNaN") => {
                return Err(Refusal::new(
                    "ValueError",
                    "cannot convert signaling NaN to float",
                ))
            }
            Self::Special(text) if text.contains("NaN") => f64::NAN,
            Self::Special(text) if text.starts_with('-') => f64::NEG_INFINITY,
            Self::Special(_) => f64::INFINITY,
        }))
    }
}

fn arithmetic(error: kassiber_pydecimal::DecimalError) -> Refusal {
    let family = error.name();
    Refusal::new(family, format!("[<class 'decimal.{family}'>]"))
}

fn timestamp(raw: &str) -> Result<String, Refusal> {
    kassiber_rates::timestamp(raw, "occurred_at").map_err(|error| {
        let stripped = kassiber_pytext::strip(raw);
        if kassiber_pytext::iso_datetime(stripped).is_some() {
            return Refusal::new("OverflowError", "date value out of range");
        }
        let mut refusal = app(error);
        let iso = stripped
            .strip_suffix('Z')
            .map(|s| format!("{s}+00:00"))
            .unwrap_or_else(|| stripped.into());
        let message = date_error(&iso).unwrap_or_else(|| {
            format!(
                "Invalid isoformat string: {}",
                kassiber_pytext::repr_str(&iso)
            )
        });
        refusal.cause = Some(Box::new(Refusal::new("ValueError", message)));
        refusal
    })
}

fn date_error(iso: &str) -> Option<String> {
    let bytes = iso.as_bytes();
    let extended = bytes.get(4) == Some(&b'-');
    let positions = if extended {
        [(0, 4), (5, 7), (8, 10)]
    } else {
        [(0, 4), (4, 6), (6, 8)]
    };
    if extended && bytes.get(7) != Some(&b'-') {
        return None;
    }
    let numbers = positions
        .iter()
        .map(|&(a, b)| iso.get(a..b)?.parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    let mut corrected = bytes.to_vec();
    for (&(a, b), replacement) in positions.iter().zip(["2000", "01", "01"]) {
        corrected[a..b].copy_from_slice(replacement.as_bytes());
    }
    let mut reason = None;
    let year = numbers[0];
    let month = numbers[1];
    let day = numbers[2];
    if year == 0 {
        reason = Some("year 0 is out of range".to_owned());
    }
    if reason.is_none() && !(1..=12).contains(&month) {
        reason = Some("month must be in 1..12".to_owned());
    }
    if reason.is_none() {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        if day == 0 || day > days[(month - 1) as usize] {
            reason = Some("day is out of range for month".to_owned());
        }
    }
    let end = positions[2].1;
    if iso.len() > end {
        let separator = iso.get(end..)?.chars().next()?;
        let start = end + separator.len_utf8();
        let rest = iso.get(start..)?;
        let extended_time = rest.as_bytes().get(2) == Some(&b':');
        for (field, a, b, max) in if extended_time {
            [
                ("hour", 0, 2, 23),
                ("minute", 3, 5, 59),
                ("second", 6, 8, 59),
            ]
        } else {
            [
                ("hour", 0, 2, 23),
                ("minute", 2, 4, 59),
                ("second", 4, 6, 59),
            ]
        } {
            let Some(part) = rest.get(a..b) else {
                break;
            };
            let Ok(value) = part.parse::<u32>() else {
                break;
            };
            if value > max && reason.is_none() {
                reason = Some(format!("{field} must be in 0..{max}"));
            }
            corrected[start + a..start + b].copy_from_slice(b"00");
        }
    }
    kassiber_pytext::iso_datetime(std::str::from_utf8(&corrected).ok()?)?;
    reason
}

fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') {
        b'"'
    } else {
        b'\''
    };
    let mut text = format!("b{}", char::from(quote));
    for &byte in bytes {
        match byte {
            b'\\' => text.push_str("\\\\"),
            b'\t' => text.push_str("\\t"),
            b'\n' => text.push_str("\\n"),
            b'\r' => text.push_str("\\r"),
            _ if byte == quote => {
                text.push('\\');
                text.push(char::from(byte));
            }
            32..=126 => text.push(char::from(byte)),
            _ => text.push_str(&format!("\\x{byte:02x}")),
        }
    }
    text.push(char::from(quote));
    text
}

fn first(values: &[&Sql]) -> Result<Option<Price>, Refusal> {
    for value in values {
        let raw = match value {
            Sql::Null => continue,
            Sql::Text(text) if text.is_empty() => continue,
            Sql::Text(text) => text.clone(),
            Sql::Integer(n) => n.to_string(),
            Sql::Real(n) => kassiber_pyjson::float_repr(*n),
            Sql::Blob(bytes) => bytes_repr(bytes),
        };
        return Price::parse(&raw).map(Some);
    }
    Ok(None)
}
fn exact(value: &Option<Price>) -> Result<Option<String>, Refusal> {
    value.as_ref().map(Price::exact).transpose()
}
fn real(value: &Option<Price>) -> Result<Sql, Refusal> {
    value.as_ref().map_or(Ok(Sql::Null), Price::real)
}

fn quantity(amount: &Sql, context: Context) -> Result<Option<Decimal>, Refusal> {
    let integer = match amount {
        Sql::Integer(n) if *n <= 0 => return Ok(None),
        Sql::Integer(n) => Decimal::from(*n),
        Sql::Real(n) if *n <= 0.0 => return Ok(None),
        Sql::Real(n) if n.is_finite() => format!("{:.0}", n.trunc()).parse::<Decimal>()?,
        Sql::Real(_) => {
            return Err(Refusal::new(
                "OverflowError",
                "cannot convert float infinity to integer",
            ))
        }
        Sql::Text(_) | Sql::Blob(_) | Sql::Null => {
            let kind = match amount {
                Sql::Text(_) => "str",
                Sql::Blob(_) => "bytes",
                _ => "NoneType",
            };
            return Err(Refusal::new(
                "TypeError",
                format!("'>' not supported between instances of '{kind}' and 'int'"),
            ));
        }
    };
    Ok(Some(
        integer
            .div(&Decimal::from(100_000_000_000i64), &context)
            .map_err(arithmetic)?,
    ))
}

/// The kinds of price the rates cache gives.
const MARKET: &str = "'fmv_provider','manual_rate_cache'";

/// A stored rate and value, either of which may be absent.
type Valuation = (Option<Price>, Option<Price>);

fn priced_amount_sql(row: &Transaction) -> Sql {
    let fee = match &row.fee {
        Sql::Integer(f) => Some(*f),
        Sql::Null => Some(0),
        _ => None,
    };
    if let (Sql::Integer(amt), Some(fee)) = (&row.amount, fee) {
        let priced = kassiber_pydecimal::RowAmounts::from_row(
            &row.direction,
            i128::from(*amt),
            i128::from(fee),
            row.includes_fee,
        )
        .priced;
        if let Ok(priced) = i64::try_from(priced) {
            return Sql::Integer(priced);
        }
    }
    row.amount.clone()
}

/// The rate and value `auto_price_transactions_from_rates_cache` stores, or
/// `None` where `finite_decimal` or `validate_transaction_price` refuses them
/// with `validation`. Other failures still abort the whole pass.
fn valuation(
    row: &Transaction,
    cached: &CachedRate,
    context: Context,
) -> Result<Option<Valuation>, Refusal> {
    let priced_sql = priced_amount_sql(row);
    let mut rate = first(&[&row.rate_exact, &cached.rate_exact, &row.rate, &cached.rate])?;
    if let Some(found) = rate {
        let Some(bounded) = bounded(found) else {
            return Ok(None);
        };
        rate = Some(bounded);
    }
    let mut value = first(&[&row.value_exact])?;
    if value.is_none() {
        if let Some(rate) = &rate {
            if let Some(quantity) = quantity(&priced_sql, context)? {
                value = Some(rate.multiply(&quantity, context)?);
            }
        }
    }
    if value.is_none() {
        value = first(&[&row.value])?;
    }
    if rate.is_none() {
        if let Some(value) = &value {
            if let Some(quantity) = quantity(&priced_sql, context)? {
                rate = Some(value.divide(&quantity, context)?);
            }
        }
    }
    // `pricing_payload(amount_msat=...)`: both prices, then both valuations.
    let rate = match rate {
        Some(rate) => match bounded(rate) {
            Some(rate) => Some(rate),
            None => return Ok(None),
        },
        None => None,
    };
    let value = match value {
        Some(value) => match bounded(value) {
            Some(value) => Some(value),
            None => return Ok(None),
        },
        None => None,
    };
    let rate_exact = exact(&rate)?;
    let value_exact = exact(&value)?;
    match kassiber_pydecimal::validate_transaction_price(
        "pricing input",
        &msat(&priced_sql)?,
        rate_exact.as_deref(),
        value_exact.as_deref(),
        &context,
    ) {
        Ok(()) => Ok(Some((rate, value))),
        Err(kassiber_pydecimal::TransactionPriceError::Validation(_)) => Ok(None),
        Err(kassiber_pydecimal::TransactionPriceError::Arithmetic(error)) => Err(arithmetic(error)),
    }
}

/// `finite_decimal(price)`, canonical zero included; `None` is its
/// `validation` refusal.
fn bounded(price: Price) -> Option<Price> {
    let text = match price {
        Price::Finite(d) => d.to_string(),
        Price::Special(text) => text,
    };
    kassiber_pydecimal::finite_price(&text)
        .ok()
        .map(Price::Finite)
}

/// `int(row["amount"] or 0)`, as `msat_to_btc` reads a stored quantity.
fn msat(amount: &Sql) -> Result<Decimal, Refusal> {
    let invalid = |shown: String| {
        Refusal::new(
            "ValueError",
            format!("invalid literal for int() with base 10: {shown}"),
        )
    };
    Ok(match amount {
        Sql::Null => Decimal::zero(),
        Sql::Integer(n) => Decimal::from(*n),
        Sql::Real(n) if n.is_nan() => {
            return Err(Refusal::new(
                "ValueError",
                "cannot convert float NaN to integer",
            ))
        }
        Sql::Real(n) if n.is_infinite() => {
            return Err(Refusal::new(
                "OverflowError",
                "cannot convert float infinity to integer",
            ))
        }
        Sql::Real(n) => format!("{:.0}", n.trunc()).parse::<Decimal>()?,
        Sql::Text(text) if text.is_empty() => Decimal::zero(),
        Sql::Text(text) => kassiber_pytext::parse_int(text)
            .map_err(|_| invalid(kassiber_pytext::repr_str(text)))?
            .to_string()
            .parse::<Decimal>()?,
        Sql::Blob(bytes) if bytes.is_empty() => Decimal::zero(),
        Sql::Blob(bytes) => std::str::from_utf8(bytes)
            .ok()
            .filter(|text| text.is_ascii())
            .and_then(|text| kassiber_pytext::parse_int(text).ok())
            .ok_or_else(|| invalid(bytes_repr(bytes)))?
            .to_string()
            .parse::<Decimal>()?,
    })
}

/// Derived prices can already be present when upgrading or tightening the
/// book's time window. Recheck the sample instant, never its download date.
/// A swap counter leg is regenerated from its source later in this pass.
fn expire(conn: &Connection, profile: &str, window: i64, rebuild: bool) -> Result<(), Refusal> {
    let mut query = conn.prepare_cached(
        "SELECT id,coalesce(nullif(confirmed_at,''), occurred_at),pricing_timestamp
         FROM transactions WHERE profile_id=? AND excluded=0 AND fiat_price_source='rates_cache'
           AND coalesce(pricing_method,'')!='swap_counter_leg'
           AND (? OR pricing_timestamp IS NOT NULL)",
    )?;
    let mut expired = Vec::new();
    let mut rows = query.query((profile, rebuild))?;
    while let Some(row) = rows.next()? {
        let at = row.get::<_, String>(1)?;
        let sample = row.get::<_, Option<String>>(2)?;
        let age = kassiber_rates::time::parse(&at)
            .zip(sample.as_deref().and_then(kassiber_rates::time::parse))
            .map(|(event, rate)| event - rate);
        if !age.is_some_and(|us| (0..=window).contains(&us)) {
            expired.push(row.get::<_, String>(0)?);
        }
    }
    drop(rows);
    for id in expired {
        discard_cached(conn, &id)?;
    }
    Ok(())
}

fn discard_cached(conn: &Connection, id: &str) -> Result<(), Refusal> {
    conn.execute(
        "UPDATE transactions SET fiat_rate=NULL,fiat_value=NULL,fiat_rate_exact=NULL,fiat_value_exact=NULL,
         fiat_price_source=NULL,pricing_provider=NULL,pricing_source_kind=NULL,pricing_pair=NULL,
         pricing_timestamp=NULL,pricing_fetched_at=NULL,pricing_granularity=NULL,pricing_external_ref=NULL,
         pricing_review_accepted_price=NULL,pricing_method='stale_rate',pricing_quality='missing'
         WHERE id=? AND fiat_price_source='rates_cache'", [id])?;
    Ok(())
}

pub(super) fn run(
    conn: &Connection,
    scope: &PricingScope<'_>,
    rebuild: bool,
) -> Result<usize, Refusal> {
    let window =
        kassiber_setup::book_settings::rate_age_minutes(conn, scope.profile_id)? * 60_000_000;
    expire(conn, scope.profile_id, window, rebuild)?;
    let derived = clear_counter_legs(conn, scope.profile_id)?;
    let mut statement = conn.prepare_cached(
        "SELECT id,occurred_at,confirmed_at,asset,direction,amount,fee,COALESCE(amount_includes_fee,0),fiat_currency,fiat_rate,fiat_value,fiat_rate_exact,fiat_value_exact,pricing_method IS 'stale_rate'
         FROM transactions WHERE profile_id=? AND excluded=0 AND (
            ((fiat_rate IS NULL OR fiat_rate<=0)
             AND (fiat_rate_exact IS NULL OR CAST(fiat_rate_exact AS REAL)<=0)
             AND (fiat_value IS NULL OR fiat_value<=0)
             AND (fiat_value_exact IS NULL OR CAST(fiat_value_exact AS REAL)<=0))
            OR (fiat_price_source='rates_cache' AND pricing_source_kind IS NULL AND pricing_quality IS NULL))
         ORDER BY occurred_at ASC,created_at ASC,id ASC"
    )?;
    let transactions = statement
        .query_map([scope.profile_id], |r| {
            let mut amount = r.get(5)?;
            // Old books may have kept a serialized integer (e.g. "1_000")
            // with their cached valuation. Reprice the exact integer, never
            // SQLite's numeric prefix. Leave the observed amount untouched.
            if r.get::<_, bool>(13)? {
                if let Sql::Text(raw) = &amount {
                    if let Some(n) = kassiber_pytext::parse_int(raw)
                        .ok()
                        .and_then(|v| i64::try_from(v).ok())
                    {
                        amount = Sql::Integer(n);
                    }
                }
            }
            Ok(Transaction {
                id: r.get(0)?,
                occurred_at: r.get(1)?,
                confirmed_at: r.get(2)?,
                asset: r.get(3)?,
                direction: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                amount,
                fee: r.get(6)?,
                includes_fee: r.get::<_, i64>(7)? != 0,
                currency: r.get(8)?,
                rate: r.get(9)?,
                value: r.get(10)?,
                rate_exact: r.get(11)?,
                value_exact: r.get(12)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    if transactions.is_empty() {
        // Counter legs follow their pairs on every pass, even one that
        // prices nothing else.
        return counter_legs(conn, scope, &derived);
    }
    let mut pairs = BTreeSet::new();
    for row in &transactions {
        let currency = row
            .currency
            .as_deref()
            .filter(|c| !c.is_empty())
            .unwrap_or(scope.fiat_currency);
        if let Some(pair) = kassiber_rates::transaction_rate_pair(&row.asset, currency) {
            pairs.insert(pair);
        }
    }
    // Equal instants can have different textual offsets. Rank ties by
    // source, then index by absolute sample time.
    // Keep only row IDs so large minute caches do not duplicate rate data.
    // Decode a rate's fields only if the lookup selects it.
    let mut rates_by_pair: std::collections::HashMap<String, Vec<(i64, i64)>> =
        std::collections::HashMap::with_capacity(pairs.len());
    {
        let mut load_pair = conn.prepare_cached(
            "SELECT rowid,timestamp FROM rates_cache WHERE pair=?
             ORDER BY CASE WHEN source='manual' THEN 0 ELSE 1 END ASC,fetched_at DESC,rowid DESC",
        )?;
        for pair in pairs {
            let mut cursor = load_pair.query([pair.as_str()])?;
            let mut ranked = Vec::new();
            while let Some(row) = cursor.next()? {
                let rusqlite::types::ValueRef::Text(raw) = row.get_ref(1)? else {
                    continue;
                };
                if let Some(timestamp) = std::str::from_utf8(raw)
                    .ok()
                    .and_then(kassiber_rates::time::parse)
                {
                    ranked.push((timestamp, ranked.len(), row.get::<_, i64>(0)?));
                }
            }
            ranked.sort_unstable_by_key(|&(timestamp, rank, _)| (timestamp, rank));
            ranked.dedup_by_key(|r| r.0);
            let indexes = ranked
                .into_iter()
                .map(|(timestamp, _, id)| (timestamp, id))
                .collect();
            rates_by_pair.insert(pair, indexes);
        }
    }
    let mut lookup = conn.prepare_cached(
        "SELECT pair,timestamp,rate,rate_exact,source,fetched_at,granularity,method
         FROM rates_cache WHERE rowid=?",
    )?;
    let mut update = conn.prepare_cached("UPDATE transactions SET fiat_rate=?,fiat_value=?,fiat_price_source=?,fiat_rate_exact=?,fiat_value_exact=?,
        pricing_source_kind=?,pricing_provider=?,pricing_pair=?,pricing_timestamp=?,pricing_fetched_at=?,
        pricing_granularity=?,pricing_method=?,pricing_external_ref=?,pricing_quality=? WHERE id=?")?;
    let mut unsupported = conn.prepare_cached(
        "UPDATE transactions SET pricing_method='unsupported_price_range', pricing_quality='missing' WHERE id=?",
    )?;
    let mut count = 0;
    for row in &transactions {
        let missing = [&row.rate, &row.value, &row.rate_exact, &row.value_exact]
            .iter()
            .all(|v| matches!(v, Sql::Null));
        let currency = row
            .currency
            .as_deref()
            .filter(|c| !c.is_empty())
            .unwrap_or(scope.fiat_currency);
        let Some(pair) = kassiber_rates::transaction_rate_pair(&row.asset, currency) else {
            continue;
        };
        let rates = rates_by_pair.get(&pair).map_or(&[][..], Vec::as_slice);
        // A coin without any rate needs no further look, least of all at a
        // time the book may not even be able to read.
        if rates.is_empty() && !kassiber_store::assets::is_bitcoin(&row.asset) {
            continue;
        }
        let pricing_at = row
            .confirmed_at
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&row.occurred_at);
        let pricing_at = timestamp(pricing_at)?;
        let Some(target_us) = kassiber_rates::time::parse(&pricing_at) else {
            continue;
        };
        let selected = rates
            .partition_point(|&(ts, _)| ts <= target_us)
            .checked_sub(1)
            .map(|i| rates[i]);
        let Some((_, id)) = selected.filter(|(ts, _)| target_us - ts <= window) else {
            // A legacy rates_cache price without provenance must not survive
            // when no admissible sample can back it.
            if !missing && selected.is_some() {
                discard_cached(conn, &row.id)?;
            }
            continue;
        };
        let cached = lookup.query_row([id], |r| {
            Ok(CachedRate {
                pair: r.get(0)?,
                timestamp: r.get(1)?,
                rate: r.get(2)?,
                rate_exact: r.get(3)?,
                source: r.get(4)?,
                fetched_at: r.get(5)?,
                granularity: r.get(6)?,
                method: r.get(7)?,
            })
        })?;
        // Round 5 (f823b4729): a cached valuation outside the shared price
        // bounds stores no price; the row is marked for a later valid cache.
        let Some((rate, value)) = valuation(row, &cached, scope.decimal_context)? else {
            unsupported.execute([&row.id])?;
            continue;
        };
        let manual = kassiber_pytext::lower(kassiber_pytext::strip(&cached.source)) == "manual";
        let source_kind = if manual {
            "manual_rate_cache"
        } else {
            "fmv_provider"
        };
        let granularity = kassiber_pytext::lower(kassiber_pytext::strip(
            cached.granularity.as_deref().unwrap_or(""),
        ));
        let quality = if manual {
            "exact"
        } else if ["daily", "coarse", "monthly", "yearly"].contains(&granularity.as_str()) {
            "coarse_fallback"
        } else {
            "provider_sample"
        };
        let rate_exact = exact(&rate)?;
        let value_exact = exact(&value)?;
        update.execute(params![
            real(&rate)?,
            real(&value)?,
            "rates_cache",
            rate_exact,
            value_exact,
            source_kind,
            cached.source,
            cached.pair,
            cached.timestamp,
            cached.fetched_at,
            cached.granularity,
            cached.method,
            Option::<String>::None,
            quality,
            row.id
        ])?;
        if missing && !derived.contains(&row.id) {
            count += 1;
        }
    }
    Ok(count + counter_legs(conn, scope, &derived)?)
}

/// Removes every counter-leg price before a pass and names its rows: such a
/// price is derived, never a stored fact, and [`counter_legs`] gives it again
/// only for the pairs that exist now.
fn clear_counter_legs(conn: &Connection, profile: &str) -> Result<BTreeSet<String>, Refusal> {
    let cleared = conn
        .prepare_cached(
            "SELECT id FROM transactions WHERE profile_id=? AND pricing_method='swap_counter_leg'
                AND fiat_price_source='rates_cache'",
        )?
        .query_map([profile], |r| r.get(0))?
        .collect::<rusqlite::Result<BTreeSet<String>>>()?;
    if !cleared.is_empty() {
        conn.execute(
            "UPDATE transactions SET fiat_rate=NULL,fiat_value=NULL,fiat_price_source=NULL,fiat_rate_exact=NULL,fiat_value_exact=NULL,
                pricing_source_kind=NULL,pricing_provider=NULL,pricing_pair=NULL,pricing_timestamp=NULL,pricing_fetched_at=NULL,
                pricing_granularity=NULL,pricing_method=NULL,pricing_external_ref=NULL,pricing_quality=NULL
             WHERE profile_id=? AND pricing_method='swap_counter_leg' AND fiat_price_source='rates_cache'",
            [profile],
        )?;
    }
    Ok(cleared)
}

/// Gives both legs of a swap one value: it was one trade. The leg the rates
/// cache priced lends its value and provenance to the other, so repricing
/// that pair clears both. The Bitcoin leg lends when there is one, whatever
/// the cache says about the other coin; between two other coins the one given
/// up lends, or the only one with a price. A Bitcoin row (a transfer between
/// own wallets included) is never priced from its pair, a price from anywhere
/// but the cache is never replaced (a market source chosen by hand names no
/// provider), a transfer of one coin is no swap and prices nothing, and a pair converting only part of its
/// source transaction (a reviewed `out_amount`) prices nothing.
///
/// An unpaired or re-paired swap, an excluded leg or one the user priced by
/// hand leaves no stale value behind (`derived` rows were cleared before the
/// pass). Only a leg that had no price before the pass counts as newly
/// priced.
fn counter_legs(
    conn: &Connection,
    scope: &PricingScope<'_>,
    derived: &BTreeSet<String>,
) -> Result<usize, Refusal> {
    // The coins' rows that may take a value: unpriced, or priced by the cache.
    let open = conn
        .prepare_cached(&format!(
            "SELECT id,occurred_at,confirmed_at,asset,direction,amount,fee,COALESCE(amount_includes_fee,0),fiat_currency,fiat_price_source='rates_cache'
             FROM transactions WHERE profile_id=? AND excluded=0
                AND upper(trim(asset)) NOT IN ('BTC','LBTC','L-BTC')
                AND ((fiat_rate IS NULL AND fiat_value IS NULL AND fiat_rate_exact IS NULL AND fiat_value_exact IS NULL)
                    OR (fiat_price_source='rates_cache' AND pricing_source_kind IN ({MARKET}) AND pricing_provider IS NOT NULL))",
        ))?
        .query_map([scope.profile_id], |r| {
            Ok((
                Transaction {
                    id: r.get(0)?,
                    occurred_at: r.get(1)?,
                    confirmed_at: r.get(2)?,
                    asset: r.get(3)?,
                    direction: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    amount: r.get(5)?,
                    fee: r.get(6)?,
                    includes_fee: r.get::<_, i64>(7)? != 0,
                    currency: r.get(8)?,
                    rate: Sql::Null,
                    value: Sql::Null,
                    rate_exact: Sql::Null,
                    value_exact: Sql::Null,
                },
                r.get::<_, Option<bool>>(9)? == Some(true),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let open: BTreeMap<&str, (&Transaction, bool)> = open
        .iter()
        .map(|(row, valued)| (row.id.as_str(), (row, *valued)))
        .collect();
    // No other-asset row could take a price: skip reading the pairs.
    if open.is_empty() {
        return Ok(0);
    }
    let workspace: String = conn.query_row(
        "SELECT workspace_id FROM profiles WHERE id=?",
        [scope.profile_id],
        |r| r.get(0),
    )?;
    let pairs = kassiber_transfers::transaction_pairs(
        conn,
        &kassiber_transfers::Scope {
            workspace_id: &workspace,
            profile_id: scope.profile_id,
        },
    )?;
    let mut cached = conn.prepare_cached(&format!(
        "SELECT fiat_value_exact,fiat_currency,pricing_source_kind,pricing_provider,pricing_pair,
            pricing_timestamp,pricing_fetched_at,pricing_granularity,pricing_quality
         FROM transactions WHERE id=? AND profile_id=? AND excluded=0 AND fiat_price_source='rates_cache'
            AND pricing_source_kind IN ({MARKET})
            AND (pricing_provider IS NOT NULL OR upper(trim(asset)) IN ('BTC','LBTC','L-BTC'))
            AND upper(trim(asset))<>upper(trim(?))",
    ))?;
    // A pair that converts only part of its source transaction (a reviewed
    // `out_amount`): the counter-leg is no copy of the whole leg's value.
    let mut partial = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM custody_component_economic_terms term
            JOIN custody_component_legs source ON source.id=term.source_leg_id
            JOIN custody_component_legs target ON target.id=term.target_leg_id
            JOIN transactions tx ON tx.id=COALESCE(source.anchor_transaction_id,source.transaction_id)
         WHERE term.profile_id=? AND term.term_kind='transaction_pair'
            AND COALESCE(source.anchor_transaction_id,source.transaction_id)=?
            AND COALESCE(target.anchor_transaction_id,target.transaction_id)=?
            AND term.reviewed_source_amount_msat IS NOT NULL
            AND term.reviewed_source_amount_msat != CASE
                WHEN tx.direction='outbound' AND COALESCE(tx.amount_includes_fee,0)!=0
                THEN tx.amount-COALESCE(tx.fee,0) ELSE tx.amount END)",
    )?;
    let mut update = conn.prepare_cached("UPDATE transactions SET fiat_rate=?,fiat_value=?,fiat_price_source='rates_cache',fiat_rate_exact=?,fiat_value_exact=?,
        pricing_source_kind=?,pricing_provider=?,pricing_pair=?,pricing_timestamp=?,pricing_fetched_at=?,
        pricing_granularity=?,pricing_method='swap_counter_leg',pricing_external_ref=NULL,pricing_quality=? WHERE id=?")?;
    let currency = |code: Option<&str>| {
        kassiber_pytext::upper(kassiber_pytext::strip(
            code.filter(|c| !c.is_empty())
                .unwrap_or(scope.fiat_currency),
        ))
    };
    let mut count = 0;
    for (out, into) in pairs {
        let (row, had_price, other) = match (open.get(out.as_str()), open.get(into.as_str())) {
            (Some((row, had)), None) => (*row, *had, &into),
            (None, Some((row, had))) => (*row, *had, &out),
            (Some((_, true)), Some((row, had))) => (*row, *had, &out),
            (Some((row, had)), Some((_, true))) => (*row, *had, &into),
            _ => continue,
        };
        let part = partial.query_row(params![scope.profile_id, out, into], |r| {
            r.get::<_, bool>(0)
        })?;
        if part {
            continue;
        }
        let mut found = cached.query(params![other, scope.profile_id, row.asset])?;
        let Some(leg) = found.next()? else {
            continue;
        };
        let other_currency: Option<String> = leg.get(1)?;
        if currency(other_currency.as_deref()) != currency(row.currency.as_deref()) {
            continue;
        }
        let valued = Transaction {
            id: row.id.clone(),
            occurred_at: row.occurred_at.clone(),
            confirmed_at: row.confirmed_at.clone(),
            asset: row.asset.clone(),
            direction: row.direction.clone(),
            amount: row.amount.clone(),
            fee: row.fee.clone(),
            includes_fee: row.includes_fee,
            currency: row.currency.clone(),
            rate: Sql::Null,
            value: Sql::Null,
            rate_exact: Sql::Null,
            value_exact: leg.get(0)?,
        };
        let provenance = (2..9)
            .map(|i| leg.get::<_, Option<String>>(i))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(found);
        let no_rate = CachedRate {
            pair: String::new(),
            timestamp: String::new(),
            rate: Sql::Null,
            rate_exact: Sql::Null,
            source: String::new(),
            fetched_at: String::new(),
            granularity: None,
            method: None,
        };
        let Some((rate, value @ Some(_))) = valuation(&valued, &no_rate, scope.decimal_context)?
        else {
            continue;
        };
        update.execute(params![
            real(&rate)?,
            real(&value)?,
            exact(&rate)?,
            exact(&value)?,
            provenance[0],
            provenance[1],
            provenance[2],
            provenance[3],
            provenance[4],
            provenance[5],
            provenance[6],
            row.id
        ])?;
        if !had_price && !derived.contains(&row.id) {
            count += 1;
        }
    }
    Ok(count)
}
