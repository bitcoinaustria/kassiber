//! Exports that carry a Kassiber Proof. A proof is part of the export or
//! there is no export: a refused proof never leaves an ordinary file behind.
use super::*;
use kassiber_envelope::{get, py_str, truthy};
use kassiber_reports::export_request::{prepare_proof, proof_snapshot};
use kassiber_runtime::store::ProofExportJob;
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
    use kassiber_reports::verify_qr::{form_year, FIRST_FORM_YEAR};
    let year = form_year(get(args, "year").unwrap_or(&Value::Null))?;
    if year < i64::from(FIRST_FORM_YEAR) {
        return Err(AppError::new(
            "proof_input_refused",
            format!("The E 1kv has had fields for crypto assets since {FIRST_FORM_YEAR}. Export this year without a proof."),
        ));
    }
    Ok(u16::try_from(year).ok())
}

/// A desktop export with a proof, taken off the open book. It opens the same
/// book once more, so the daemon can answer, lock and quit meanwhile.
pub(super) struct Export {
    pub data_root: String,
    pub passphrase: Option<Secret>,
    pub identity: String,
    pub backends: Option<kassiber_setup::backends::Config>,
    pub command: String,
    pub args: Value,
}

impl Export {
    fn open(&self) -> Result<StoredBook, AppError> {
        StoredBook::open(
            Path::new(&self.data_root),
            OpenOptions {
                passphrase: self.passphrase.as_ref().map(Secret::expose),
                expected_database_identity: Some(&self.identity),
                expected_project: None,
            },
        )
        .map_err(error)
    }

    fn root(&self) -> Result<PathBuf, AppError> {
        let paths = context()?
            .resolve(&ResolveOptions {
                data_root: Some(PathBuf::from(&self.data_root)),
                ..Default::default()
            })
            .map_err(error)?;
        Ok(paths.exports_root)
    }

    fn options(&self) -> Value {
        let mut args = self.args.clone();
        if let Value::Dict(fields) = &mut args {
            fields.retain(|(key, _)| *key != kassiber_reports::verify_qr::OPT_IN.into());
        }
        args
    }
}

struct Prepared {
    export: Box<Export>,
    report: Verified<'static>,
}

impl ProofExportJob for Prepared {
    fn run(self: Box<Self>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Value, AppError> {
        let Self { export, report } = *self;
        let book = export.open()?;
        let conn = book.connection();
        let mut result = report.publish(conn, &export.command, &export.options(), cancelled)?;
        kassiber_reports::verify_qr::attach(conn, &export.command, &export.args, &mut result);
        Ok(result)
    }
}

impl ProofExportJob for Export {
    fn prepare(
        self: Box<Self>,
        scope: &kassiber_runtime::store::BookContext,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Box<dyn ProofExportJob>, AppError> {
        let command = kassiber_runtime::store::PREPARABLE_REPORTS
            .iter()
            .copied()
            .find(|kind| *kind == self.command)
            .ok_or_else(|| AppError::new("validation", "Expected a report proof"))?;
        let book = self.open()?;
        let report = prove_report(
            book.connection(),
            command,
            &self.options(),
            &self.root()?,
            cancelled,
            Some(scope),
        )?;
        Ok(Box::new(Prepared {
            export: self,
            report,
        }))
    }

    fn run(self: Box<Self>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Value, AppError> {
        use kassiber_reports::verify_qr;
        let book = self.open()?;
        let conn = book.connection();
        let args = self.options();
        let (command, root) = (self.command.as_str(), &self.root()?);
        let mut result = if let Some(backends) = &self.backends {
            funds(conn, backends, command, &args, root, cancelled)?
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

/// The wallets that can sign for the path to a deposit, with the address and
/// the message for each, or none. Reads the book and asks no server.
pub(super) fn signers(
    conn: &Connection,
    backends: &kassiber_setup::backends::Config,
    args: &Value,
) -> Result<Value, AppError> {
    let (profile, row) = match get(args, "transaction") {
        Some(row) => {
            let (_, profile) = kassiber_setup::references::scope(conn, args)?;
            let id = get(&profile, "id").map(py_str).unwrap_or_default();
            (id, py_str(row))
        }
        _ => kassiber_reports::source_funds_pdf::target(conn, args, &ReportSources)?,
    };
    // What a proof could not follow, nobody can sign for either.
    let held = match payment_path::plan(conn, backends, &profile, &row) {
        Ok(plan) => payment_path::held(conn, &profile, &plan)?,
        Err(refused) if refused.code == "proof_input_refused" => None,
        Err(error) => return Err(error),
    };
    match held {
        Some(held) => describe(&held, &today()),
        None => Ok(dict([("wallets", Value::List(vec![]))])),
    }
}

/// What to sign on the day `day`, and with which wallets.
fn describe(held: &payment_path::Held, day: &str) -> Result<Value, AppError> {
    let text = |text: String| kassiber_envelope::s(text);
    let wallets = held.signers.iter().map(|signer| {
        dict([
            ("wallet_id", text(signer.wallet.clone())),
            ("label", text(signer.label.clone())),
            ("address", text(signer.address.clone())),
            ("path", signer.path.clone().map_or(Value::Null, text)),
        ])
    });
    Ok(dict([
        ("wallets", Value::List(wallets.collect())),
        ("before", text(held.before.clone())),
        ("message", text(held.message(day)?)),
        ("signed_on", text(day.to_owned())),
    ]))
}

fn today() -> String {
    kassiber_rates::time::iso_now()[..10].to_owned()
}

/// Whether the export names a day or a signature.
pub(super) fn signs(args: &Value) -> bool {
    ["signed_on", "signatures"]
        .iter()
        .any(|key| get(args, key).is_some_and(truthy))
}

type Signatures = std::collections::BTreeMap<String, String>;

/// The `signatures` an export came with, each as `WALLET_ID=SIGNATURE`, and
/// the day in their message, `signed_on`. The day alone asks what to sign.
fn given(args: &Value) -> Result<Option<(String, Signatures)>, AppError> {
    let entries = match get(args, "signatures") {
        Some(Value::List(entries)) => entries.as_slice(),
        None | Some(Value::Null) => &[],
        // Never leave a signature out that somebody gave.
        Some(_) => return Err(AppError::new("validation", "signatures must be a list")),
    };
    let day = get(args, "signed_on").filter(|day| truthy(day)).map(py_str);
    if entries.is_empty() && day.is_none() {
        return Ok(None);
    }
    let signatures = entries.iter().map(|entry| {
        let entry = py_str(entry);
        let (wallet, signature) = entry.split_once('=')?;
        Some((wallet.to_owned(), signature.to_owned()))
    });
    let signatures = signatures
        .collect::<Option<_>>()
        .ok_or_else(|| AppError::new("validation", "Give each signature as WALLET_ID=SIGNATURE"))?;
    Ok(Some((day.unwrap_or_default(), signatures)))
}

/// What the wallets signed for, checked against the path itself.
fn holding(
    conn: &Connection,
    profile: &str,
    plan: &payment_path::Plan,
    args: &Value,
) -> Result<Option<payment_path::Holding>, AppError> {
    let Some((day, signatures)) = given(args)? else {
        return Ok(None);
    };
    let held = payment_path::held(conn, profile, plan)?.ok_or_else(|| {
        AppError::new(
            "proof_input_refused",
            "The wallets of this book cannot sign for the path to this deposit",
        )
    })?;
    match held.signed(&day, &signatures) {
        Err(missing) if missing.code == "proof_signature_missing" => {
            Err(missing.with_details(describe(&held, &day)?))
        }
        signed => signed.map(Some),
    }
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
    if stop() {
        return Err(stopped());
    }
    let read = || {
        let (profile, row) =
            kassiber_reports::source_funds_pdf::target(conn, args, &ReportSources)?;
        let plan = payment_path::plan(conn, backends, &profile, &row)?;
        Ok::<_, AppError>((profile, plan))
    };
    let (profile, plan) = read()?;
    // A wrong signature is said before any server is asked.
    let holding = holding(conn, &profile, &plan, args)?;
    let gate = lightning::network_gate();
    let evidence = payment_path::gather(plan.clone(), holding.as_ref(), &gate, stop)?;
    let signed = holding.map(|holding| holding.signed);
    let shown = |text: Option<String>| text.map_or(Value::Null, kassiber_envelope::s);
    let before = signed.as_ref().and_then(|signed| signed.before.clone());
    let signed_on = signed.as_ref().map(|signed| signed.on.clone());
    let facts = dict([
        ("sats", Value::Int(evidence.sats.into())),
        ("transactions", Value::Int(evidence.transactions.into())),
        ("origins", Value::Int(evidence.origins.into())),
        ("stated", Value::Int(evidence.stated.into())),
        ("open", Value::Int(evidence.open.into())),
        ("since", Value::Int(evidence.since.into())),
        ("deposit", kassiber_envelope::s(evidence.deposit_id())),
        ("before", shown(before)),
        ("signed_on", shown(signed_on)),
    ]);
    let pending = kassiber_reports::export_request::admitted(conn, || {
        prepare_proof(conn, command, args, root, &ReportSources, Some(facts), None)
    })?;
    // The page was made after the path. Both must come from the same book.
    if read()?.1 != plan {
        return Err(stale());
    }
    let statement = Statement::Funds {
        code: pending.code().into(),
        chain: evidence.chain,
        deposit: evidence.deposit,
        vout: evidence.vout,
        signed,
    };
    let proved = pending.prove(statement, &evidence.private, None, stop)?;
    if stop() {
        return Err(stopped());
    }
    kassiber_reports::export_request::admitted(conn, || {
        if read()?.1 != plan {
            return Err(stale());
        }
        if stop() {
            return Err(stopped());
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
    prove_report(conn, command, args, root, stop, None)?.publish(conn, command, args, stop)
}

type Baseline = ([Value; 3], kassiber_journals::process::Calculation);

struct Verified<'a> {
    proved: kassiber_reports::export_request::Proved<'a>,
    baseline: Baseline,
    now: String,
    year: Option<u16>,
}

fn prove_report<'a>(
    conn: &Connection,
    command: &'a str,
    args: &Value,
    root: &Path,
    stop: &dyn Fn() -> bool,
    expected_scope: Option<&kassiber_runtime::store::BookContext>,
) -> Result<Verified<'a>, AppError> {
    if stop() {
        return Err(stopped());
    }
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
    let (baseline, pending) = proof_snapshot(conn, |profile| {
        if expected_scope.is_some_and(|scope| {
            get(&profile, "id") != Some(&kassiber_envelope::s(scope.profile_id.as_str()))
                || get(&profile, "workspace_id")
                    != Some(&kassiber_envelope::s(scope.workspace_id.as_str()))
        }) {
            return Err(stale());
        }
        let baseline = read_report(conn, profile, command, args, &now, year)?;
        let pending = prepare_proof(
            conn,
            command,
            args,
            root,
            &ReportSources,
            None,
            baseline.1.wallet_basis.as_ref(),
        )?;
        Ok((baseline, pending))
    })?;
    // Let the black-box harness hold a rendered report until it submits
    // Save, cancellation or lock. No transaction is open at this point.
    #[cfg(feature = "test-harness")]
    if let Some(release) = std::env::var_os("KASSIBER_RUST_TEST_PROOF_WAIT_RELEASE") {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(60);
        while !Path::new(&release).exists() {
            if stop() {
                return Err(stopped());
            }
            if Instant::now() >= deadline {
                return Err(AppError::new(
                    "internal_error",
                    "Test proof barrier timed out",
                ));
            }
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }
    let statement = Statement::Report {
        code: pending.code().into(),
        year,
    };
    let proved = pending.prove(
        statement,
        &baseline.1.ledger,
        Some(&baseline.1.totals),
        stop,
    )?;
    if stop() {
        return Err(stopped());
    }
    Ok(Verified {
        proved,
        baseline,
        now,
        year,
    })
}

fn read_report(
    conn: &Connection,
    profile: Value,
    command: &str,
    args: &Value,
    now: &str,
    year: Option<u16>,
) -> Result<Baseline, AppError> {
    use kassiber_journals::report_blockers;
    use kassiber_workspace::readiness;
    let (context, active) = readiness::scope(conn, None)?;
    let health = readiness::health(conn, &context, active.as_ref())?;
    let rates = report_blockers::rates_coverage(conn, &dict([("limit", Value::Int(10.into()))]))?;
    let blockers = report_blockers::snapshot(conn, health, rates)?;
    if !matches!(get(&blockers, "ready"), Some(Value::Bool(true))) {
        return Err(AppError::new(
            "proof_not_ready",
            "Resolve the report blockers before exporting a Kassiber Proof",
        ));
    }
    // Reprocessing unchanged inputs replaces the journals and the timestamp
    // printed on the report, even when all financial figures stay the same.
    let key = ["id", "journal_input_version", "last_processed_at"]
        .map(|k| get(&profile, k).cloned().unwrap_or(Value::Null));
    let display = matches!(command, "reports.export-pdf" | "ui.reports.export_pdf")
        .then(|| {
            kassiber_reports::proof_display(
                conn,
                &profile,
                now,
                get(args, "privacy_mode").is_some_and(truthy),
            )
        })
        .transpose()?;
    let calculation = kassiber_journals::process::proof_request(
        conn,
        profile,
        now,
        year.map(i32::from),
        display.as_ref(),
    )
    .map_err(|_| {
        AppError::new(
            "proof_input_refused",
            "A Kassiber Proof needs at least one taxable entry and no quarantines",
        )
    })?;
    Ok((key, calculation))
}

impl Verified<'_> {
    fn publish(
        self,
        conn: &Connection,
        command: &str,
        args: &Value,
        stop: &dyn Fn() -> bool,
    ) -> Result<Value, AppError> {
        if stop() {
            return Err(stopped());
        }
        proof_snapshot(conn, |profile| {
            if read_report(conn, profile, command, args, &self.now, self.year)? != self.baseline {
                return Err(stale());
            }
            if stop() {
                return Err(stopped());
            }
            self.proved.publish(conn, &ReportSources)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_somebody_gave_is_taken_or_refused_but_never_left_out() {
        let args = |signatures: Value, day: Value| {
            given(&dict([("signatures", signatures), ("signed_on", day)]))
        };
        let text = |text: &str| kassiber_envelope::s(text);
        let list = |entry: &str| Value::List(vec![text(entry)]);
        assert_eq!(given(&dict::<&str>([])).unwrap(), None);
        assert_eq!(args(Value::Null, Value::Null).unwrap(), None);
        assert_eq!(args(Value::List(vec![]), Value::Null).unwrap(), None);
        // The day alone asks what to sign.
        let day = "2026-12-25";
        let asked = args(Value::Null, text(day)).unwrap().unwrap();
        assert_eq!(asked, (day.into(), Signatures::new()));
        // A signature ends in the sign that parts it from the wallet.
        let (_, signed) = args(list("w=IAbc="), text(day)).unwrap().unwrap();
        assert_eq!(signed["w"], "IAbc=");
        let without_day = args(list("w=IAbc="), Value::Null).unwrap().unwrap();
        assert_eq!(without_day.0, "", "refused later, as no day");
        for (signatures, day) in [(text("w=IAbc="), Value::Null), (list("IAbc"), text(day))] {
            assert_eq!(args(signatures, day).unwrap_err().code, "validation");
        }
    }
}
