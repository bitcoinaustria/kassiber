//! `review_workflow._tax_effects`: per-year tax figures of a review state as
//! the reports would read them. The state is stored inside a savepoint that is
//! always rolled back, so the report readers (Vienna tax years, the Kennzahl
//! mapping, report blockers) produce the figures and neither a preview nor the
//! comparison before an apply leaves a trace.
use crate::review_workflow::Error;
use crate::{persistence, report_blockers, JournalState};
use kassiber_custody::codec;
use kassiber_envelope::{dict, get, py_str, s, AppError};
use kassiber_pydecimal::Decimal;
use kassiber_pyjson::{BigInt, Value};
use kassiber_store::rusqlite::Connection;
use kassiber_transfers::review_delta;
use kassiber_transfers::review_support::sql;
use kassiber_transfers::{Scope, Sources};

pub(crate) const MAX_TAX_YEARS: usize = 10;

fn profile(conn: &Connection, scope: &Scope<'_>) -> Result<Value, Error> {
    Ok(sql::rows(
        conn,
        "SELECT * FROM profiles WHERE id=? AND workspace_id=?",
        [scope.profile_id, scope.workspace_id],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| AppError::new("not_found", "Review profile was not found"))?)
}

fn field(profile: &Value, key: &str) -> String {
    match get(profile, key) {
        Some(value) if kassiber_envelope::truthy(value) => {
            kassiber_pytext::strip(&py_str(value)).to_owned()
        }
        _ => String::new(),
    }
}

fn money(value: &Decimal) -> Result<Value, Error> {
    review_delta::money(value)
        .map(s)
        .map_err(|_| AppError::new("internal_error", "[<class 'decimal.InvalidOperation'>]").into())
}

/// The report blockers of the stored state, by the reports' own rules. They
/// are read for the active book; previewing another book withholds the
/// indicative figure instead of borrowing the active book's barriers.
fn report_blocker_ids(
    conn: &Connection,
    profile: &Value,
    sync: Option<&Value>,
) -> Result<Vec<String>, AppError> {
    use kassiber_workspace::readiness;
    let (context, active) = readiness::scope(conn, None)?;
    let health = readiness::health(conn, &context, active.as_ref())?;
    let coverage =
        report_blockers::rates_coverage(conn, &dict([("limit", Value::Int(10.into()))]))?;
    let snapshot = report_blockers::apply_sync_failure(
        report_blockers::snapshot(conn, health, coverage)?,
        sync,
    );
    let active = get(&snapshot, "health")
        .and_then(|health| get(health, "profile"))
        .cloned()
        .unwrap_or(Value::Null);
    if field(&active, "id") != py_str(get(profile, "id").unwrap_or(&Value::Null)) {
        return Ok(vec!["report_scope_not_active".into()]);
    }
    let mut ids: Vec<String> = match get(&snapshot, "blockers") {
        Some(Value::List(items)) => items
            .iter()
            .filter(|item| matches!(item, Value::Dict(_)))
            .map(|item| match get(item, "id") {
                Some(id) if kassiber_envelope::truthy(id) => py_str(id),
                _ => "report_blocker".into(),
            })
            .collect(),
        _ => Vec::new(),
    };
    if ids.is_empty() && get(&snapshot, "ready") != Some(&Value::Bool(true)) {
        ids.push("report_not_ready".into());
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn austrian_eur(profile: &Value) -> bool {
    let country = field(profile, "tax_country").to_lowercase();
    kassiber_tax_countries::lookup(&country)
        .is_some_and(|entry| entry.rules == kassiber_tax_countries::Rules::Austria)
        && field(profile, "fiat_currency").eq_ignore_ascii_case("EUR")
}

/// Read the rows, authoritative form amounts and blockers in the same
/// snapshot. The desktop's unchecked display estimate is never used here.
pub fn tax_summary_for_ai(
    conn: &Connection,
    args: &Value,
    sync: Option<&Value>,
) -> Result<Value, AppError> {
    kassiber_setup::networks::read_snapshot(conn, || {
        let mut summary = kassiber_reports::execute(conn, "ui.reports.tax_summary", args)?;
        let (_, Some(profile)) = kassiber_workspace::readiness::scope(conn, None)? else {
            return Err(AppError::new(
                "stale_context",
                "Select the original book again.",
            ));
        };
        kassiber_envelope::set(
            &mut summary,
            "fiat_currency",
            s(field(&profile, "fiat_currency")),
        );
        if !austrian_eur(&profile) {
            return Ok(summary);
        }
        let year = match get(args, "year") {
            Some(year @ Value::Int(_)) => Some(year),
            _ => match get(&summary, "available_years") {
                Some(Value::List(years)) => years.last(),
                _ => None,
            },
        };
        let Some(Value::Int(year)) = year else {
            return Ok(summary);
        };
        let year =
            i64::try_from(year).map_err(|_| AppError::new("validation", "Invalid tax year."))?;
        if (2009..=2100).contains(&year) {
            let blockers = report_blocker_ids(conn, &profile, sync)?;
            let amounts = kassiber_reports::review_figures::kennzahl_summary(conn, &profile, year)?;
            let estimate =
                kassiber_reports::tax_estimate::austrian_indicative_tax(year, &amounts, &blockers);
            kassiber_envelope::set(&mut summary, "indicative_tax", estimate);
        }
        Ok(summary)
    })
}

/// `tax_estimate.austrian_indicative_tax`, the fields a review keeps.
fn indicative_tax(year: i64, amounts: &[(i64, BigInt)], blocker_ids: &[String]) -> Value {
    let estimate =
        kassiber_reports::tax_estimate::austrian_indicative_tax(year, amounts, blocker_ids);
    dict(
        [
            "status",
            "special_rate_base_eur_cents",
            "estimated_tax_eur_cents",
            "withheld_by",
        ]
        .map(|key| (key, get(&estimate, key).cloned().unwrap_or(Value::Null))),
    )
}

fn years(conn: &Connection, current: &Value, austrian: bool) -> Result<(Vec<Value>, usize), Error> {
    let id = py_str(get(current, "id").unwrap_or(&Value::Null));
    let cut = kassiber_reports::tax_years::Cut::of(conn, current)?;
    let totals = kassiber_reports::review_figures::year_totals(conn, &id, cut)?;
    let skip = totals.len().saturating_sub(MAX_TAX_YEARS);
    let blocker_ids = if austrian && totals.len() > skip {
        report_blocker_ids(conn, current, None)?
    } else {
        Vec::new()
    };
    let mut result = Vec::new();
    for (year, [realized, income]) in totals.iter().skip(skip) {
        let mut item = dict([
            ("year", Value::Int((*year).into())),
            ("realized_gain_loss", money(realized)?),
            ("income", money(income)?),
        ]);
        if austrian && (2009..=2100).contains(year) {
            let amounts = kassiber_reports::review_figures::kennzahl_summary(conn, current, *year)?;
            let estimate = indicative_tax(*year, &amounts, &blocker_ids);
            let mut kennzahlen = Vec::new();
            for (code, amount) in &amounts {
                if *amount != BigInt::default() {
                    kennzahlen.push((code.to_string(), Value::Int(amount.clone())));
                }
            }
            kassiber_envelope::set(&mut item, "kennzahlen", dict(kennzahlen));
            kassiber_envelope::set(&mut item, "indicative_tax", estimate);
        }
        result.push(item);
    }
    Ok((result, skip))
}

/// Per-year figures of `state`: realized gain/loss and income and, for an
/// Austrian EUR book, its Kennzahlen and the indicative tax.
pub(crate) fn tax_effects(
    conn: &Connection,
    scope: &Scope<'_>,
    state: &JournalState<'_>,
    sources: &dyn Sources,
) -> Result<Value, Error> {
    let current = profile(conn, scope)?;
    let currency = field(&current, "fiat_currency").to_uppercase();
    // Austria's Kennzahlen and indicative tax need its EUR figures.
    let austrian = austrian_eur(&current);
    kassiber_store::begin_write_savepoint(conn, "review_tax_preview").map_err(sql::error)?;
    let result = (|| {
        persistence::store_ledger_state(
            conn,
            &codec::to_json(&current),
            state,
            &sources.now(conn)?,
            &mut || sources.uuid(conn).map_err(crate::Refusal::from),
            &mut (),
        )?;
        let stored = profile(conn, scope)?;
        years(conn, &stored, austrian)
    })();
    conn.execute_batch(
        "ROLLBACK TO SAVEPOINT review_tax_preview; RELEASE SAVEPOINT review_tax_preview",
    )
    .map_err(sql::error)?;
    let (years, omitted) = result?;
    Ok(dict([
        ("fiat_currency", s(currency)),
        ("jurisdiction", if austrian { s("AT") } else { Value::Null }),
        ("years", Value::List(years)),
        ("years_omitted", omitted.into()),
    ]))
}
