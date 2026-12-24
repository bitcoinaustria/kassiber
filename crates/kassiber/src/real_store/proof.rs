//! Exports that carry a Kassiber Proof. A proof is part of the export or
//! there is no export: a refused proof never leaves an ordinary file behind.
use super::*;
use kassiber_envelope::{get, truthy};
use kassiber_reports::export_request::{prepare_proof, proof_snapshot};
use kassiber_setup::Sources;
use kassiber_verify::proof::Statement;
use kassiber_wallets::payment_path;

pub(super) fn available() -> bool {
    kassiber_verify::helper::find().is_some()
}

/// Whether `command` exports a source-of-funds PDF.
pub(super) fn is_funds(command: &str) -> bool {
    matches!(
        command,
        "ui.source_funds.export_pdf" | "reports.export-source-funds-pdf"
    )
}

/// Follows the explained payment back through the book and proves the path.
/// The servers these wallets sync from supply what the book does not hold.
pub(super) fn funds(
    conn: &Connection,
    backends: &kassiber_setup::backends::Config,
    command: &str,
    args: &Value,
    root: &Path,
    stop: &dyn Fn() -> bool,
) -> Result<Value, AppError> {
    let version = || -> Result<i64, AppError> {
        conn.query_row("PRAGMA data_version", [], |row| row.get(0))
            .map_err(|e| AppError::new("internal_error", e.to_string()))
    };
    let before = version()?;
    let (profile, row) = kassiber_reports::source_funds_pdf::target(conn, args, &ReportSources)?;
    let plan = payment_path::plan(conn, backends, &profile, &row)?;
    let evidence = payment_path::gather(plan, &lightning::network_gate())?;
    let facts = dict([
        ("sats", Value::Int(evidence.sats.into())),
        ("transactions", Value::Int(evidence.transactions.into())),
        ("stated", Value::Int(evidence.stated.into())),
        ("since", Value::Int(evidence.since.into())),
        ("deposit", kassiber_envelope::s(evidence.deposit_id())),
    ]);
    let pending = kassiber_reports::export_request::admitted(conn, || {
        prepare_proof(conn, command, args, root, &ReportSources, Some(facts))
    })?;
    if version()? != before {
        return Err(AppError::new(
            "proof_stale",
            "The book changed while the proof was made. Export again.",
        ));
    }
    let statement = Statement::Funds {
        code: pending.code().into(),
        chain: evidence.chain,
        deposit: evidence.deposit,
        vout: evidence.vout,
    };
    let proved = pending.prove(statement, &evidence.private, stop)?;
    kassiber_reports::export_request::admitted(conn, || proved.publish(conn, &ReportSources))
}

/// Only the whole book adds up to the totals in the report. Hidden names do
/// not matter: the proof contains none.
const FILTERS: [&str; 13] = [
    "wallet",
    "wallets",
    "year",
    "tax_year",
    "history_limit",
    "start",
    "end",
    "draft",
    "range",
    "period",
    "from_day",
    "to_day",
    "from",
];

pub(super) fn report(
    conn: &Connection,
    command: &str,
    args: &Value,
    root: &Path,
    stop: &dyn Fn() -> bool,
) -> Result<Value, AppError> {
    // Naming the active book is no filter. Another one is.
    let active = kassiber_setup::references::scope(conn, &Value::Dict(vec![]))?;
    let filtered = FILTERS
        .iter()
        .chain(&["to"])
        .any(|k| get(args, k).is_some_and(truthy));
    if filtered || kassiber_setup::references::scope(conn, args)? != active {
        return Err(AppError::new(
            "validation",
            "A Kassiber Proof covers the full report of the active book, without filters",
        ));
    }
    let now = ReportSources.now(conn)?;
    let read = |profile: Value| {
        use kassiber_journals::report_blockers;
        use kassiber_workspace::readiness;
        let (context, active) = readiness::scope(conn, None)?;
        let health = readiness::health(conn, &context, active.as_ref())?;
        let rates =
            report_blockers::rates_coverage(conn, &dict([("limit", Value::Int(10.into()))]))?;
        let blockers = report_blockers::snapshot(conn, health, rates)?;
        if !matches!(get(&blockers, "ready"), Some(Value::Bool(true))) {
            return Err(AppError::new(
                "proof_not_ready",
                "Resolve the report blockers before exporting a Kassiber Proof",
            ));
        }
        let key = ["id", "journal_input_version"]
            .map(|k| get(&profile, k).cloned().unwrap_or(Value::Null));
        let input =
            kassiber_journals::process::proof_request(conn, profile, &now).map_err(|_| {
                AppError::new(
                    "proof_input_refused",
                    "A Kassiber Proof needs at least one taxable entry and no quarantines",
                )
            })?;
        Ok((key, input))
    };
    let (baseline, pending) = proof_snapshot(conn, |profile| {
        let baseline = read(profile)?;
        let pending = prepare_proof(conn, command, args, root, &ReportSources, None)?;
        Ok((baseline, pending))
    })?;
    let statement = Statement::Report {
        code: pending.code().into(),
        year: None,
    };
    let proved = pending.prove(statement, &baseline.1, stop)?;
    proof_snapshot(conn, |profile| {
        if read(profile)? != baseline {
            return Err(AppError::new(
                "proof_stale",
                "The book changed while the proof was made. Export again.",
            ));
        }
        proved.publish(conn, &ReportSources)
    })
}
