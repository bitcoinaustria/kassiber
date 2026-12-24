//! Local payment comparisons. Only a separate, verified review can record a decision.
mod history;
mod proposal;
use super::{fiat, invalid, iso_date, matching, store, Money, ParseOptions, Result};
use crate::documents::text;
use crate::sql::{error, rows, Scope};
pub(crate) use history::reserve_lines;
use kassiber_custody::{codec, components::review};
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pydecimal::{finite_price, Context, Decimal, Rounding};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::{params, Connection};
pub use proposal::{apply_batch, expand_batch};
use std::collections::{BTreeMap, BTreeSet};

const DAY: i64 = 86_400_000_000;
const LIMIT: usize = 200;

/// Rows a payment picker may show. Keep all banking text and account
/// identifiers out of it.
pub(super) fn picker(lines: &[super::StatementLine]) -> Value {
    Value::List(
        lines
            .iter()
            .take(250)
            .map(|line| {
                dict([
                    ("position", Value::Int(line.position.into())),
                    ("booking_date", s(line.booking_date.as_str())),
                    ("amount", s(line.amount.canonical())),
                    ("currency", s(line.currency.as_str())),
                ])
            })
            .collect(),
    )
}

#[derive(Clone, Copy)]
enum PaymentValue {
    Known(Money),
    EstimateBuy,
    EstimateSell,
}

#[derive(Clone)]
struct Payment {
    value: PaymentValue,
    currency: String,
    booking: String,
    value_date: Option<String>,
    file_peers: usize,
}

enum Selection {
    Stored(String),
    Transient(Payment, Option<usize>),
    Batch(Vec<Request>),
    History,
}

pub struct Request {
    payment: Selection,
    days: i64,
}

fn supplied(args: &Value, k: &str) -> bool {
    !matches!(get(args, k), None | Some(Value::Null))
}

fn only_fields(input: &Value, allowed: &[&str]) -> bool {
    let Value::Dict(fields) = input else {
        return false;
    };
    fields.iter().all(
        |(k, _)| matches!(k,kassiber_pyjson::Key::Str(k) if allowed.iter().any(|name| k.is(name))),
    )
}

fn days(args: &Value) -> Result<i64> {
    match get(args, "days") {
        None | Some(Value::Null) => Ok(3),
        Some(Value::Int(n)) if (0.into()..=31.into()).contains(n) => {
            Ok(i64::try_from(n.clone()).unwrap())
        }
        _ => Err(invalid("days must be an integer from 0 to 31")),
    }
}

fn date(raw: &str) -> Option<String> {
    let (year, rest) = raw.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    iso_date(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).filter(|d| d == raw)
}

impl Payment {
    fn parse(args: &Value) -> Result<Self> {
        let value = if supplied(args, "estimate") {
            if supplied(args, "amount") {
                return Err(invalid("Choose an amount or an estimate, never both"));
            }
            match text(args, "estimate") {
                "buy" => PaymentValue::EstimateBuy,
                "sell" => PaymentValue::EstimateSell,
                _ => return Err(invalid("Use buy or sell for estimate")),
            }
        } else {
            PaymentValue::Known(
                Money::parse(text(args, "amount"))
                    .ok_or_else(|| invalid("Use a signed decimal amount in fiat"))?,
            )
        };
        Ok(Self {
            booking: date(text(args, "booking_date"))
                .ok_or_else(|| invalid("Use a booking_date in YYYY-MM-DD format"))?,
            value,
            currency: fiat(text(args, "currency"), "Payment")?,
            value_date: date(text(args, "value_date")),
            file_peers: 0,
        })
    }
}

impl Request {
    /// Only a local CLI invocation can name a file. The request keeps no
    /// path, bytes, account, free text or other statement rows.
    pub fn from_cli(args: &Value) -> Result<Self> {
        if !supplied(args, "file_path") && !supplied(args, "row") {
            return Self::from_args(args);
        }
        let days = days(args)?;
        if [
            "amount",
            "currency",
            "booking_date",
            "line_id",
            "estimate",
            "history",
            "payments",
        ]
        .iter()
        .any(|k| supplied(args, k))
        {
            return Err(invalid("Select just one payment source"));
        }
        let bad = || invalid("Choose a local statement with --file and a booked --row");
        let Some(Value::Int(n)) = get(args, "row") else {
            return Err(bad());
        };
        let row = usize::try_from(n.clone())
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(bad)?;
        let file = text(args, "file_path");
        if file.is_empty() {
            return Err(bad());
        }
        let (_, bytes) = store::read_statement(file)?;
        let statement = super::parse_inner(&bytes, &ParseOptions::default(), false)?;
        let line = statement
            .lines
            .iter()
            .find(|l| l.position == row)
            .ok_or_else(bad)?;
        let file_peers = statement
            .lines
            .iter()
            .filter(|l| {
                l.position != row
                    && l.amount == line.amount
                    && l.currency == line.currency
                    && near(&l.booking_date, &line.booking_date, days)
            })
            .count();
        let payment = Payment {
            value: PaymentValue::Known(line.amount),
            currency: line.currency.clone(),
            booking: line.booking_date.clone(),
            value_date: line.value_date.clone(),
            file_peers,
        };
        Ok(Self {
            payment: Selection::Transient(payment, Some(row)),
            days,
        })
    }

    pub(super) fn from_args(args: &Value) -> Result<Self> {
        if supplied(args, "file_path")
            || supplied(args, "row")
            || supplied(args, "file")
            || supplied(args, "value_date")
        {
            return Err(invalid("Use a stored line ID or manual payment fields"));
        }
        let payment = if supplied(args, "history") || supplied(args, "payments") {
            if ["amount", "currency", "booking_date", "line_id", "estimate"]
                .iter()
                .any(|k| supplied(args, k))
            {
                return Err(invalid("Choose a single comparison, payments or history"));
            }
            if supplied(args, "history") {
                if get(args, "history") != Some(&Value::Bool(true))
                    || supplied(args, "days")
                    || supplied(args, "payments")
                {
                    return Err(invalid("Use history alone"));
                }
                Selection::History
            } else {
                let Some(Value::List(input)) = get(args, "payments") else {
                    return Err(invalid("Expected a list of payments"));
                };
                if !(1..=250).contains(&input.len()) {
                    return Err(invalid("Choose 1 to 250 payments"));
                }
                let days = days(args)?;
                let mut batch = Vec::new();
                for item in input {
                    if !only_fields(item, &["line_id", "amount", "booking_date", "currency"]) {
                        return Err(invalid("Only line_id or signed amount, currency and booking_date belong in a batch"));
                    }
                    let mut request = Self::from_args(item)?;
                    request.days = days;
                    batch.push(request);
                }
                Selection::Batch(batch)
            }
        } else if supplied(args, "line_id") {
            let id = text(args, "line_id").trim();
            if id.is_empty()
                || ["amount", "currency", "booking_date", "estimate"]
                    .iter()
                    .any(|k| supplied(args, k))
            {
                return Err(invalid("Choose one line_id without manual payment fields"));
            }
            Selection::Stored(id.to_owned())
        } else {
            Selection::Transient(Payment::parse(args)?, None)
        };
        Ok(Self {
            payment,
            days: days(args)?,
        })
    }
}

fn near(a: &str, b: &str, days: i64) -> bool {
    matching::day_number(a)
        .zip(matching::day_number(b))
        .is_some_and(|(a, b)| (a - b).abs() <= days)
}

/// Prices are advisory. Compare unrounded ratios and round only display
/// values. A stale, non-positive or legacy REAL-only quote supplies no price.
struct Quote {
    at: String,
    source: &'static str,
    granularity: &'static str,
    rate: Decimal,
}

fn instant(raw: &str) -> Option<i64> {
    review::instant_micros(&codec::to_json(&s(raw)))
        .ok()
        .flatten()
}

fn quotes(conn: &Connection, payment: &Payment, days: i64) -> Result<BTreeMap<i64, Quote>> {
    let mut out = BTreeMap::new();
    // Pad the indexed range for UTC offsets and the preceding day's sample.
    let mut stmt = conn
        .prepare(
            "SELECT timestamp,source,granularity,rate_exact FROM rates_cache
        WHERE pair=?1 AND timestamp>=date(?2,?3) AND timestamp<date(?2,?4)
        ORDER BY CASE WHEN source='manual' THEN 0 ELSE 1 END,fetched_at DESC,rowid DESC",
        )
        .map_err(error)?;
    let mut cursor = stmt
        .query(params![
            format!("BTC-{}", payment.currency),
            payment.booking,
            format!("-{} days", days + 2),
            format!("+{} days", days + 2)
        ])
        .map_err(error)?;
    while let Some(row) = cursor.next().map_err(error)? {
        let at: String = row.get(0).map_err(error)?;
        let Some(when) = instant(&at) else { continue };
        let source: String = row.get(1).map_err(error)?;
        let source = match source.as_str() {
            "manual" => "manual",
            "kraken-csv" => "kraken-csv",
            "coinbase-exchange" => "coinbase-exchange",
            "mempool" => "mempool",
            "coingecko" => "coingecko",
            _ => "other_local",
        };
        let granularity = match row.get::<_, Option<String>>(2).map_err(error)?.as_deref() {
            Some("minute") => "minute",
            Some("hour" | "hourly") => "hour",
            Some("day" | "daily") => "day",
            _ => "unknown",
        };
        let exact: Option<String> = row.get(3).map_err(error)?;
        let Some(rate) = exact
            .and_then(|v| finite_price(&v).ok())
            .filter(|v| *v > Decimal::zero())
        else {
            continue;
        };
        out.entry(when).or_insert(Quote {
            at,
            source,
            granularity,
            rate,
        });
    }
    Ok(out)
}

/// Value of the observed principal at the local quote. No payment, spread
/// or fiat fees can be recovered from this calculation.
fn market_value(principal: i64, quote: &Quote) -> Result<Value> {
    let ctx = Context::new(128, Rounding::HalfEven);
    quote
        .rate
        .mul(&Decimal::from(principal), &ctx)
        .and_then(|v| v.div(&Decimal::from(100_000_000_000_i64), &ctx))
        .and_then(|v| v.to_fixed_places(2, Rounding::HalfEven))
        .map(s)
        .map_err(|_| invalid("Market value is outside the supported range"))
}

fn implied_rate(amount: Money, principal: i64) -> Result<Decimal> {
    let ctx = Context::new(128, Rounding::HalfEven);
    let fail = |_| invalid("Payment comparison is outside the supported range");
    let paid: Decimal = amount
        .abs()
        .canonical()
        .parse()
        .map_err(|_| invalid("Invalid fiat amount"))?;
    paid.mul(&Decimal::from(100_000_000_000_i64), &ctx)
        .and_then(|n| n.div(&Decimal::from(principal), &ctx))
        .map_err(fail)
}

fn comparison(
    amount: Money,
    principal: i64,
    quote: Option<&Quote>,
) -> Result<(Value, Value, bool, bool)> {
    let ctx = Context::new(128, Rounding::HalfEven);
    let fail = |_| invalid("Payment comparison is outside the supported range");
    let rate = implied_rate(amount, principal)?;
    let display = |n: &Decimal| {
        n.to_fixed_places(2, Rounding::HalfEven)
            .map(s)
            .map_err(fail)
    };
    let Some(q) = quote else {
        return Ok((display(&rate)?, Value::Null, false, false));
    };
    let ratio = rate.div(&q.rate, &ctx).map_err(fail)?;
    let premium = ratio
        .sub(&Decimal::from(1_i64), &ctx)
        .and_then(|n| n.mul(&Decimal::from(100_i64), &ctx))
        .map_err(fail)?;
    // A broad counterexample threshold catches a misplaced decimal even
    // with an ordinary premium. It is not a match score.
    let extreme = ratio > Decimal::from(5_i64)
        || ratio.mul(&Decimal::from(5_i64), &ctx).map_err(fail)? < Decimal::from(1_i64);
    let within_range = premium.copy_abs() <= Decimal::from(20_i64);
    Ok((display(&rate)?, display(&premium)?, extreme, within_range))
}

pub(super) fn preview(conn: &Connection, scope: &Scope<'_>, request: &Request) -> Result<Value> {
    if !conn.is_autocommit() {
        return search(conn, scope, request);
    }
    let tx = conn.unchecked_transaction().map_err(error)?;
    let result = search(&tx, scope, request);
    kassiber_store::debug_assert_no_write(&tx, true, "P2P candidates");
    tx.rollback().map_err(error)?;
    result
}

// Include counterexamples and explain why they cannot be treated as an
// unexplained receipt. Never project wallet configuration or raw evidence.
const MOVEMENTS: &str = "
SELECT t.id,t.fingerprint,t.wallet_id,t.direction,t.amount,t.amount_includes_fee,t.fee,upper(t.asset) AS asset,
    t.occurred_at,t.confirmed_at,t.raw_json,t.external_id,w.kind AS wallet_kind,w.config_json,
    (SELECT fee_attribution FROM chain_observation_provenance WHERE transaction_id=t.id) AS observation_fee_attribution,
    lower(trim(coalesce(nullif(t.kind_override,''),t.kind,''))) AS kind,
    t.privacy_boundary,t.pricing_source_kind,t.pricing_method,
    t.fiat_currency,t.fiat_rate_exact,t.fiat_value_exact,
    (t.fiat_value_exact IS NOT NULL OR t.fiat_rate_exact IS NOT NULL
        OR t.fiat_value IS NOT NULL OR t.fiat_rate IS NOT NULL) AS has_price,
    EXISTS(SELECT 1 FROM transaction_pairs p WHERE p.profile_id=t.profile_id
        AND p.deleted_at IS NULL AND (p.in_transaction_id=t.id OR p.out_transaction_id=t.id))
    OR EXISTS(SELECT 1 FROM direct_swap_payouts p WHERE p.profile_id=t.profile_id
        AND p.deleted_at IS NULL AND p.out_transaction_id=t.id)
    OR EXISTS(SELECT 1 FROM custody_component_transaction_memberships m
        WHERE m.profile_id=t.profile_id AND m.transaction_id=t.id)
    OR EXISTS(SELECT 1 FROM custody_component_legs l JOIN custody_components c ON c.id=l.component_id
        WHERE l.profile_id=t.profile_id AND c.state='active'
        AND COALESCE(l.anchor_transaction_id,l.transaction_id)=t.id)
    OR EXISTS(SELECT 1 FROM journal_custody_decisions j WHERE j.profile_id=t.profile_id
        AND (j.target_transaction_id=t.id OR j.source_transaction_id=t.id)) AS custody,
    EXISTS(SELECT 1 FROM source_funds_links l WHERE l.profile_id=t.profile_id
        AND l.state='reviewed' AND (l.to_transaction_id=t.id OR l.from_transaction_id=t.id))
    OR EXISTS(SELECT 1 FROM commercial_links l WHERE l.profile_id=t.profile_id
        AND l.state='reviewed' AND l.transaction_id=t.id)
    OR EXISTS(SELECT 1 FROM loan_legs l WHERE l.profile_id=t.profile_id
        AND l.transaction_id=t.id AND l.deleted_at IS NULL) AS allocated,
    EXISTS(SELECT 1 FROM transactions u WHERE u.profile_id=t.profile_id AND u.id<>t.id
        AND u.excluded=0 AND u.external_id=t.external_id AND t.external_id<>''
        AND u.direction=t.direction) AS shared,
    EXISTS(SELECT 1 FROM transactions u WHERE u.profile_id=t.profile_id AND u.id<>t.id
        AND u.excluded=0 AND u.external_id=t.external_id AND t.external_id<>''
        AND u.direction<>t.direction) AS own,
    EXISTS(SELECT 1 FROM transactions u WHERE u.profile_id=t.profile_id AND u.id<>t.id
        AND u.excluded=0 AND u.payment_hash=t.payment_hash AND t.payment_hash<>'') AS repeated_hash
FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
WHERE t.profile_id=?1 AND t.workspace_id=?2 AND t.excluded=0 AND t.direction=?3
  AND upper(t.asset) IN ('BTC','LBTC')
  AND date(coalesce(nullif(t.confirmed_at,''),t.occurred_at))
      BETWEEN date(?4,?5) AND date(?4,?6)
ORDER BY coalesce(nullif(t.confirmed_at,''),t.occurred_at),t.id LIMIT ?7";

/// An escrow deposit or payout can still be present after unpairing. The
/// importer records both transaction IDs on every Bisq leg. A cleared hold
/// also remains a reason to inspect the trade if its legs are rolled back.
pub fn escrow_ids(conn: &Connection, profile: &str) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for row in rows(
        conn,
        "SELECT json_extract(raw_json,'$.bisq_deposit_txid') AS deposit,
        json_extract(raw_json,'$.bisq_payout_txid') AS payout FROM transactions
        WHERE profile_id=? AND excluded=0 AND external_id LIKE 'bisq:%' AND json_valid(raw_json)",
        [profile],
    )? {
        for k in ["deposit", "payout"] {
            let txid = text(&row, k);
            if !txid.is_empty() {
                ids.insert(txid.to_ascii_lowercase());
            }
        }
    }
    use kassiber_store::optional;
    if optional::present(conn, optional::PROVIDER_TRADE_HOLDS).map_err(store::store_error)? {
        for row in rows(
            conn,
            "SELECT j.value AS txid FROM provider_trade_holds h JOIN json_each(h.txids_json) j
            WHERE h.profile_id=? AND h.provider='bisq'",
            [profile],
        )? {
            ids.insert(text(&row, "txid").to_ascii_lowercase());
        }
    }
    Ok(ids)
}

/// Only the event of the current, unchanged booking can release its payment.
/// Reusing a transaction ID after reset or booking it again after a reversal
/// must not let an old history action undo a different trade.
pub(crate) fn check_reversal(
    conn: &Connection,
    scope: &Scope<'_>,
    id: &str,
    event: &str,
) -> Result<()> {
    let book = history::Book::load(conn, scope)?;
    if book.active.get(id).is_some_and(|t| supplied(t, "amount")) {
        let current: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM review_workflow_receipts r,
                    json_each(r.receipt_json, '$.operations') op
                 WHERE r.workspace_id=? AND r.profile_id=? AND r.id=?
                   AND json_extract(op.value, '$.result.transaction_id')=?
                   AND json_extract(op.value, '$.result.history_event_id')=?)",
                params![
                    scope.workspace_id,
                    scope.profile_id,
                    book.latest[id],
                    id,
                    event
                ],
                |row| row.get(0),
            )
            .map_err(error)?;
        if current {
            return Ok(());
        }
    }
    Err(AppError::new(
        "conflict",
        "This P2P booking is no longer current",
    ))
}

// Gather book-wide exclusions once per read, preview or locked replay.
// A 250-row statement should not scan every previous decision 250 times.
struct Search {
    book: history::Book,
    tables: bool,
    decisions: matching::Decisions,
    stale: BTreeSet<String>,
    escrow: BTreeSet<String>,
}

impl Search {
    fn load(conn: &Connection, scope: &Scope<'_>) -> Result<Self> {
        let tables = store::tables_present(conn)?;
        let mut stale = BTreeSet::new();
        // The exact matcher omits orphaned and reset-withheld acceptances.
        // Both still reserve the payment pending review.
        if tables {
            for row in rows(
                conn,
                &format!(
                    "SELECT DISTINCT d.line_id FROM bank_statement_line_decisions d
                WHERE d.profile_id=? AND d.state='accepted' AND (NOT ({}) OR NOT EXISTS (
                    SELECT 1 FROM transactions t WHERE t.id=d.transaction_id
                    AND t.profile_id=d.profile_id AND t.excluded=0))",
                    store::CURRENT_DECISION
                ),
                [scope.profile_id],
            )? {
                stale.insert(text(&row, "line_id").to_owned());
            }
        }
        Ok(Self {
            book: history::Book::load(conn, scope)?,
            tables,
            stale,
            decisions: matching::decisions(conn, scope)?,
            escrow: escrow_ids(conn, scope.profile_id)?,
        })
    }
}

fn search(conn: &Connection, scope: &Scope<'_>, request: &Request) -> Result<Value> {
    match &request.payment {
        Selection::History => history::Book::load(conn, scope)?.report(),
        Selection::Batch(items) => {
            proposal::compare_many(conn, scope, &Search::load(conn, scope)?, items)
        }
        _ => compare(conn, scope, request, &Search::load(conn, scope)?),
    }
}

fn resolve_payment<'a>(
    conn: &Connection,
    scope: &Scope<'_>,
    request: &'a Request,
    tables: bool,
) -> Result<(Payment, Option<&'a str>, Option<usize>)> {
    let profile = scope.profile_id;
    Ok(match &request.payment {
        Selection::Batch(_) | Selection::History => unreachable!("single comparison"),
        Selection::Transient(p, row) => (p.clone(), None, *row),
        Selection::Stored(id) => {
            let missing = || AppError::new("not_found", "Bank line not found in this book");
            if !tables {
                return Err(missing());
            }
            let row = rows(
                conn,
                "SELECT amount,currency,booking_date,value_date FROM bank_statement_lines
                 WHERE profile_id=? AND workspace_id=? AND id=?",
                params![profile, scope.workspace_id, id],
            )?
            .pop()
            .ok_or_else(missing)?;
            (Payment::parse(&row)?, Some(id.as_str()), None)
        }
    })
}

fn compare(
    conn: &Connection,
    scope: &Scope<'_>,
    request: &Request,
    search: &Search,
) -> Result<Value> {
    let profile = scope.profile_id;
    let book = &search.book;
    let version = book.version;
    let tables = search.tables;
    let (payment, line_id, file_row) = resolve_payment(conn, scope, request, tables)?;
    let (amount, debit) = match payment.value {
        PaymentValue::Known(v) if v.is_zero() => {
            return Err(invalid("Choose a nonzero fiat payment"))
        }
        PaymentValue::Known(v) => (Some(v), v.is_negative()),
        PaymentValue::EstimateBuy => (None, true),
        PaymentValue::EstimateSell => (None, false),
    };
    let days = request.days;
    let mut payment_ids = BTreeSet::new();
    if let Some(value) = amount.filter(|_| tables) {
        for row in rows(
            conn,
            "SELECT id FROM bank_statement_lines WHERE profile_id=?1 AND currency=?2 AND amount=?3
            AND booking_date BETWEEN date(?4,?5) AND date(?4,?6)",
            params![
                profile,
                payment.currency,
                value.canonical(),
                payment.booking,
                format!("-{days} days"),
                format!("+{days} days")
            ],
        )? {
            payment_ids.insert(text(&row, "id").to_owned());
        }
    }
    let decisions = &search.decisions;
    let competing = payment.file_peers
        + payment_ids
            .iter()
            .filter(|id| Some(id.as_str()) != line_id)
            .count();
    // A manually retyped payment cannot silently bypass a previously linked
    // or rejected statement row with the same facts.
    if let Some(id) = line_id {
        payment_ids = BTreeSet::from([id.to_owned()]);
    }
    let stale = !payment_ids.is_disjoint(&search.stale);
    let used = stale
        || !payment_ids.is_disjoint(&decisions.accepted_lines)
        || amount.is_some_and(|v| {
            book.used(&payment.booking, &payment.currency, &v.canonical(), line_id)
        });
    let rejected: BTreeSet<_> = decisions
        .rejected
        .iter()
        .filter(|(l, _)| payment_ids.contains(l))
        .map(|(_, tx)| tx.as_str())
        .collect();
    let txs = rows(
        conn,
        MOVEMENTS,
        params![
            profile,
            scope.workspace_id,
            if debit { "inbound" } else { "outbound" },
            payment.booking,
            format!("-{days} days"),
            format!("+{days} days"),
            (LIMIT + 1) as i64
        ],
    )?;
    if txs.len() > LIMIT {
        return Err(invalid(
            "More than 200 movements in this window. Narrow the date range.",
        ));
    }
    let escrow = &search.escrow;
    let rates = quotes(conn, &payment, days)?;
    let mut results = Vec::new();
    let mut candidates = 0;
    for tx in txs {
        let id = text(&tx, "id");
        let row = codec::to_json(&tx);
        let mut reasons = Vec::new();
        let mut exclude = |condition: bool, reason: &str| {
            if condition {
                reasons.push(s(reason));
            }
        };
        exclude(used, "payment_used");
        exclude(rejected.contains(id), "rejected");
        exclude(
            decisions.accepted_buys.contains(id)
                || book.reserved.contains(id)
                || row["allocated"] == 1,
            "allocated",
        );
        exclude(row["custody"] == 1, "custody_link");
        exclude(row["own"] == 1, "possible_own_transfer");
        exclude(
            row["shared"] == 1 || !text(&tx, "privacy_boundary").is_empty(),
            "shared_or_private",
        );
        exclude(row["repeated_hash"] == 1, "repeated_payment_hash");
        exclude(review::is_platform_row(&row), "platform");
        exclude(
            text(&tx, "wallet_kind") == "bisq"
                || escrow.contains(&text(&tx, "external_id").to_ascii_lowercase()),
            "bisq_escrow",
        );
        // A price with no known origin may come from the original statement.
        // Only a cached quote or a separately reviewed manual price can be
        // superseded by this workflow.
        exclude(
            row["has_price"] == 1
                && match text(&tx, "pricing_source_kind") {
                    "manual_rate_cache" | "fmv_provider" => false,
                    "manual_override" => {
                        !supplied(&tx, "fiat_rate_exact") && !supplied(&tx, "fiat_value_exact")
                    }
                    _ => true,
                },
            "existing_price",
        );
        exclude(
            matches!(
                text(&tx, "pricing_source_kind"),
                "exchange_execution"
                    | "btcpay_invoice"
                    | "btcpay_payment"
                    | "btcpay_payout"
                    | "btcpay_wallet_export"
            ) || text(&tx, "pricing_method") == "p2p_payment"
                || !matches!(
                    (debit, text(&tx, "kind")),
                    (_, "" | "unknown")
                        | (true, "deposit" | "receive")
                        | (false, "withdrawal" | "send")
                ),
            "classified",
        );
        let (rail, _, network) = review::protocol_scope(&row);
        exclude(
            !matches!(network.as_deref(), Some("main" | "liquidv1")),
            "unsupported_network",
        );
        let boundary = review::boundary_amounts(&row).ok();
        let fee = boundary
            .as_ref()
            .and_then(|v| v["fee_msat"].as_i64())
            .filter(|n| *n >= 0 && row["fee"].is_i64())
            .filter(|_| !kassiber_custody::interpretation::confirmation_has_unsplit_debit(&row));
        let principal = boundary
            .as_ref()
            .and_then(|v| v["principal_msat"].as_i64())
            .filter(|n| {
                *n > 0
                    && fee.is_some()
                    && row["amount"].is_i64()
                    && (row["amount_includes_fee"] == 0 || row["amount_includes_fee"] == 1)
            });
        exclude(principal.is_none(), "unknown_amount");
        let confirmed = text(&tx, "confirmed_at");
        let occurred = text(&tx, "occurred_at");
        let at = if confirmed.is_empty() {
            occurred
        } else {
            confirmed
        };
        let when = instant(at);
        exclude(when.is_none(), "unknown_time");
        let quote = when.and_then(|us| rates.range(us - DAY..=us).next_back().map(|(_, q)| q));
        let (rate, premium, extreme, within_range) = match (amount, principal) {
            (Some(value), Some(n)) if reasons.is_empty() => comparison(value, n, quote)?,
            _ => (Value::Null, Value::Null, false, false),
        };
        if extreme {
            reasons.push(s("extreme_price"));
        }
        let candidate = reasons.is_empty();
        if candidate {
            candidates += 1;
        }
        if quote.is_none() {
            reasons.push(s("no_benchmark"));
        }
        let benchmark = quote.map_or(Value::Null, |q| {
            dict([
                ("rate", s(q.rate.to_string())),
                ("source", s(q.source)),
                ("timestamp", s(q.at.as_str())),
                ("granularity", s(q.granularity)),
                (
                    "quality",
                    s(match (q.source, q.granularity) {
                        ("manual", _) => "manual",
                        (_, "day") => "coarse_fallback",
                        ("other_local", _) | (_, "unknown") => "unknown",
                        _ => "provider_sample",
                    }),
                ),
            ])
        });
        let mut movement = dict([
            ("transaction_id", s(id)),
            ("candidate", Value::Bool(candidate)),
            ("reasons", Value::List(reasons)),
            ("asset", s(text(&tx, "asset"))),
            ("rail", s(rail)),
            (
                "occurred_at",
                instant(occurred).map_or(Value::Null, |_| s(occurred)),
            ),
            (
                "confirmed_at",
                instant(confirmed).map_or(Value::Null, |_| s(confirmed)),
            ),
            (
                "principal_msat",
                principal.map_or(Value::Null, |v| s(v.to_string())),
            ),
            ("fee_msat", fee.map_or(Value::Null, |v| s(v.to_string()))),
            ("implied_rate", rate),
            ("premium_percent", premium),
            ("within_bulk_range", Value::Bool(within_range)),
            (
                "manual_price",
                Value::Bool(text(&tx, "pricing_source_kind") == "manual_override"),
            ),
            ("benchmark", benchmark),
        ]);
        if amount.is_none() {
            let estimate = match (candidate, principal, quote) {
                (true, Some(n), Some(q)) => market_value(n, q)?,
                _ => Value::Null,
            };
            set(&mut movement, "estimated_market_value", estimate);
        }
        if candidate
            && payment.currency == book.currency
            && (amount.is_some() || (quote.is_some() && !book.active.contains_key(id)))
            && !stale
        {
            let operation = proposal::operation(book, &payment, line_id, days, &movement, &tx)?;
            set(&mut movement, "operation", operation);
        }
        results.push(movement);
    }
    let mut result = dict([
        ("input_version", Value::Int(version.into())),
        ("advisory_only", Value::Bool(true)),
        ("side", s(if debit { "buy" } else { "sell" })),
        ("days", Value::Int(days.into())),
        (
            "payment",
            amount.map_or(Value::Null, |v| {
                dict([
                    ("amount", s(v.canonical())),
                    ("currency", s(payment.currency.as_str())),
                    ("booking_date", s(payment.booking.as_str())),
                    ("value_date", payment.value_date.map_or(Value::Null, s)),
                    ("line_id", line_id.map_or(Value::Null, s)),
                    (
                        "statement_row",
                        file_row.map_or(Value::Null, |i| Value::Int(i.into())),
                    ),
                ])
            }),
        ),
        ("competing_payments", Value::Int(competing.into())),
        ("payment_used", Value::Bool(used)),
        ("stale_support", Value::Bool(stale)),
        ("candidate_count", Value::Int(candidates.into())),
        ("movements", Value::List(results)),
    ]);
    if amount.is_none() {
        set(
            &mut result,
            "estimate",
            dict([
                ("around_date", s(payment.booking)),
                ("currency", s(payment.currency)),
            ]),
        );
        for field in ["competing_payments", "payment_used", "stale_support"] {
            set(&mut result, field, Value::Null);
        }
    }
    Ok(result)
}
