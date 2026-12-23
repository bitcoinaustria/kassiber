//! Add ledger totals to a normal full report. Never disclose them in previews or filtered exports.
//! Refuse a missing prover rather than silently exporting an ordinary file.
use super::*;
use kassiber_envelope::{get, truthy};

pub(super) fn available() -> bool {
    #[cfg(feature = "ledger-proof")]
    return !kassiber_ledger_prover::EMBEDDED.is_empty();
    #[cfg(not(feature = "ledger-proof"))]
    false
}

pub(super) fn export(
    conn: &Connection,
    command: &str,
    args: &Value,
    root: &Path,
    comparison: bool,
) -> Result<Value, AppError> {
    let invalid = || {
        AppError::new("validation","Calculation proofs require an unfiltered final full report of the active book with its QR code")
    };
    if !matches!(
        command,
        "ui.reports.export_pdf"
            | "reports.export-pdf"
            | "ui.reports.export_csv"
            | "reports.export-csv"
            | "ui.reports.export_xlsx"
            | "reports.export-xlsx"
    ) || !comparison
        || !matches!(get(args, "calculation_proof"), Some(Value::Bool(true)))
        || [
            "wallet",
            "wallets",
            "profile",
            "workspace",
            "year",
            "tax_year",
            "history_limit",
            "start",
            "end",
            "draft",
            "privacy_mode",
            "range",
            "period",
            "from_day",
            "to_day",
            "from",
            "to",
        ]
        .iter()
        .any(|k| get(args, k).is_some_and(truthy))
    {
        return Err(invalid());
    }
    if !available() {
        return Err(AppError::new(
            "proof_unavailable",
            "This build does not include the local calculation prover",
        ));
    }
    #[cfg(feature = "ledger-proof")]
    return generate(conn, command, args, root);
    #[cfg(not(feature = "ledger-proof"))]
    {
        let _ = (conn, root);
        Err(invalid())
    }
}

#[cfg(feature = "ledger-proof")]
fn generate(
    conn: &Connection,
    command: &str,
    args: &Value,
    root: &Path,
) -> Result<Value, AppError> {
    use kassiber_reports::export_request::{prepare_proof, proof_snapshot};
    use kassiber_setup::Sources;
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
                "Resolve the report blockers before exporting a calculation proof",
            ));
        }
        let key = ["id", "journal_input_version"]
            .map(|k| get(&profile, k).cloned().unwrap_or(Value::Null));
        let input =
            kassiber_journals::process::proof_request(conn, profile, &now).map_err(|_| {
                AppError::new(
                    "proof_input_refused",
                    "A calculation proof requires a nonempty tax summary with no quarantines",
                )
            })?;
        Ok((key, input))
    };
    let (baseline, pending) = proof_snapshot(conn, |profile| {
        let baseline = read(profile)?;
        let pending = prepare_proof(conn, command, args, root, &ReportSources)?;
        Ok((baseline, pending))
    })?;
    let proved = pending.prove(&baseline.1)?;
    proof_snapshot(conn, |profile| {
        if read(profile)? != baseline {
            return Err(AppError::new(
                "proof_stale",
                "The book changed during proof generation. Export again.",
            ));
        }
        proved.publish(conn, &ReportSources)
    })
}
