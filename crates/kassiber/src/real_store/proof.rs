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

/// The one year of Austria's tax form, if `command` exports that as a PDF.
fn form_year(command: &str, args: &Value) -> Result<Option<u16>, AppError> {
    if !kassiber_reports::verify_qr::tax_form(command) {
        return Ok(None);
    }
    let year = match get(args, "year") {
        Some(Value::Int(year)) => u16::try_from(year.clone()).ok(),
        Some(Value::Str(year)) => year.as_str().and_then(|year| year.parse().ok()),
        _ => None,
    };
    let year = year.filter(|year| *year > 0);
    year.map(Some)
        .ok_or_else(|| AppError::new("validation", "--year must be a four-digit tax year"))
}

/// A desktop export with a proof, taken off the open book. It opens the same
/// book once more, so the daemon can answer, lock and quit meanwhile.
pub(super) struct Export {
    pub data_root: String,
    pub passphrase: Option<Secret>,
    pub identity: String,
    pub backends: kassiber_setup::backends::Config,
    pub command: String,
    pub args: Value,
}

impl kassiber_runtime::store::ProofExportJob for Export {
    fn run(self: Box<Self>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Value, AppError> {
        use kassiber_reports::verify_qr;
        let book = StoredBook::open(
            Path::new(&self.data_root),
            OpenOptions {
                passphrase: self.passphrase.as_ref().map(Secret::expose),
                expected_database_identity: Some(&self.identity),
                expected_project: None,
            },
        )
        .map_err(error)?;
        let conn = book.connection();
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        let mut args = self.args.clone();
        if let Value::Dict(fields) = &mut args {
            fields.retain(|(key, _)| *key != verify_qr::OPT_IN.into());
        }
        let (command, root) = (self.command.as_str(), &paths.exports_root);
        let mut result = if is_funds(command) {
            funds(conn, &self.backends, command, &args, root, cancelled)?
        } else {
            report(conn, command, &args, root, cancelled)?
        };
        verify_qr::attach(conn, command, &self.args, &mut result);
        Ok(result)
    }
}

fn stale() -> AppError {
    AppError::new(
        "proof_stale",
        "The book changed while the proof was made. Export again.",
    )
}

fn stopped() -> AppError {
    AppError::new("proof_stopped", kassiber_verify::helper::STOPPED)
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
    let read = || {
        let (profile, row) =
            kassiber_reports::source_funds_pdf::target(conn, args, &ReportSources)?;
        payment_path::plan(conn, backends, &profile, &row)
    };
    let plan = read()?;
    let evidence = payment_path::gather(plan.clone(), &lightning::network_gate(), stop)?;
    let facts = dict([
        ("sats", Value::Int(evidence.sats.into())),
        ("transactions", Value::Int(evidence.transactions.into())),
        ("origins", Value::Int(evidence.origins.into())),
        ("stated", Value::Int(evidence.stated.into())),
        ("open", Value::Int(evidence.open.into())),
        ("since", Value::Int(evidence.since.into())),
        ("deposit", kassiber_envelope::s(evidence.deposit_id())),
    ]);
    let pending = kassiber_reports::export_request::admitted(conn, || {
        prepare_proof(conn, command, args, root, &ReportSources, Some(facts))
    })?;
    // The page was made after the path. Both must come from the same book.
    if read()? != plan {
        return Err(stale());
    }
    let statement = Statement::Funds {
        code: pending.code().into(),
        chain: evidence.chain,
        deposit: evidence.deposit,
        vout: evidence.vout,
    };
    let proved = pending.prove(statement, &evidence.private, stop)?;
    if stop() {
        return Err(stopped());
    }
    kassiber_reports::export_request::admitted(conn, || {
        if read()? != plan {
            return Err(stale());
        }
        proved.publish(conn, &ReportSources)
    })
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
    let year = form_year(command, args)?;
    let filtered = FILTERS
        .iter()
        .chain(&["to"])
        .filter(|name| year.is_none() || **name != "year")
        .any(|k| get(args, k).is_some_and(truthy));
    if filtered || kassiber_setup::references::scope(conn, args)? != active {
        return Err(AppError::new(
            "validation",
            "A Kassiber Proof covers the whole active book, without filters",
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
        let calculation =
            kassiber_journals::process::proof_request(conn, profile, &now, year.map(i32::from))
                .map_err(|_| {
                    AppError::new(
                        "proof_input_refused",
                        "A Kassiber Proof needs at least one taxable entry and no quarantines",
                    )
                })?;
        Ok((key, calculation))
    };
    let (baseline, pending) = proof_snapshot(conn, |profile| {
        let baseline = read(profile)?;
        let pending = prepare_proof(conn, command, args, root, &ReportSources, None)?;
        Ok((baseline, pending))
    })?;
    pending.shows(&baseline.1.totals)?;
    let statement = Statement::Report {
        code: pending.code().into(),
        year,
    };
    let proved = pending.prove(statement, &baseline.1.ledger, stop)?;
    if stop() {
        return Err(stopped());
    }
    proof_snapshot(conn, |profile| {
        if read(profile)? != baseline {
            return Err(stale());
        }
        proved.publish(conn, &ReportSources)
    })
}
