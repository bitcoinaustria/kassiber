//! The check code an export leaves beside its file: a PNG whose QR lets a
//! recipient compare the exact bytes at https://kassiber.app/verify/
//! or offline. It is made from the published file, after admission, readiness
//! and draft checks have passed, and never changes that file. The comparison
//! is unsigned: it proves neither origin nor readiness nor tax accuracy.
//!
//! A preview, whatever it shows, does none of this work.
//!
//! The separate PDF page is rendered earlier in report_design::check_page.
//! The export already succeeded when the companion is issued.
//! The result's `verify_qr` says what happened instead.
use super::*;
use kassiber_store::new_export::{write_companion, SaveError};
use kassiber_verify::export::ExportCheck;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// The CLI's `--no-verify-qr`. The store removes it before the export runs.
pub const OPT_OUT: &str = "no_verify_qr";
/// A Kassiber Proof of this export, made locally.
pub const OPT_IN: &str = "proof";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    Omit,
    Compare,
    Prove,
}

/// The first year whose form has fields for crypto assets.
pub const FIRST_FORM_YEAR: i32 = kassiber_tax_core::ledger::form::E1KV_FIRST_YEAR;

/// The year of such a form, read as the export itself reads it.
pub fn form_year(year: &Value) -> Result<i64> {
    crate::austrian::normalize_tax_year(year)
}

/// Whether `command` saves Austria's tax form of one year as a PDF.
pub fn tax_form(command: &str) -> bool {
    matches!(
        command,
        "ui.reports.export_austrian_e1kv_pdf"
            | "reports.export-austrian-e1kv-pdf"
            | "reports.export-austrian"
    )
}

/// The exports a proof can cover: the full report with its totals, a tax form
/// with its figures, and the source-of-funds PDF with its payment path.
pub fn provable(command: &str) -> bool {
    tax_form(command)
        || matches!(
            report_type(&canonical(command)),
            Some(("full-report" | "source-of-funds", _))
        )
}

pub fn verification(command: &str, args: &Value) -> Result<Verification> {
    let omit = truthy(value(args, OPT_OUT));
    let proof = matches!(get(args, OPT_IN), Some(Value::Bool(true)));
    let funds = matches!(
        command,
        "ui.source_funds.export_pdf" | "reports.export-source-funds-pdf"
    );
    // An old client requesting a signed claim must not receive a weaker proof.
    if funds
        && ["signed_on", "signatures"]
            .iter()
            .any(|key| get(args, key).is_some())
    {
        return Err(AppError::new(
            "validation",
            "Deposit exports do not accept signing options",
        ));
    }
    if let Some(history) = get(args, "wallet_history") {
        if !matches!(history, Value::Bool(_)) || !funds || (truthy(history) && !proof) {
            return Err(AppError::new(
                "validation",
                "Wallet history needs a source-of-funds PDF with --proof",
            ));
        }
    }
    if get(args, OPT_IN).is_some_and(|v| !matches!(v, Value::Bool(_)))
        || proof && (omit || !provable(command))
    {
        return Err(AppError::new(
            "validation",
            "A Kassiber Proof needs a full report, an E 1kv PDF or a source-of-funds PDF, with its QR code",
        ));
    }
    if proof && kassiber_verify::helper::find().is_none() {
        return Err(AppError::new(
            "proof_unavailable",
            kassiber_verify::helper::MISSING,
        ));
    }
    Ok(if proof {
        Verification::Prove
    } else if omit {
        Verification::Omit
    } else {
        Verification::Compare
    })
}
const NOTE: &str =
    "Unsigned comparison of the exact files. It does not prove origin, readiness or tax accuracy.";
const PROVED: &str =
    "Kassiber Proof. It proves the calculation, not the entries behind it. Keep the original file: a printout or a converted copy loses the proof.";
const PROVED_PATH: &str =
    "Kassiber Proof. It proves the path in the blockchain, not the purchase at its start. Keep the original file: a printout or a converted copy loses the proof.";
const MAX_DEPTH: usize = 64;

/// The public report type of an export command, and whether its content
/// follows the book's tax country. Country-neutral exports name none.
fn report_type(command: &str) -> Option<(&'static str, bool)> {
    let name = command
        .strip_prefix("reports.export-")
        .or_else(|| command.strip_prefix("ui.reports.export_"))
        .or_else(|| command.strip_prefix("ui.source_funds.export_"))
        .or_else(|| command.strip_prefix("ui.transactions.export_"));
    Some(match (command, name?.replace('_', "-").as_str()) {
        ("ui.source_funds.export_pdf", _) | (_, "source-funds-pdf") => ("source-of-funds", false),
        ("ui.source_funds.export_bundle", _) | (_, "source-funds-bundle") => {
            ("source-of-funds-bundle", false)
        }
        (command, _) if command.starts_with("ui.transactions.") => ("transactions", false),
        (_, "pdf" | "xlsx" | "csv") => ("full-report", true),
        (_, "summary-pdf") => ("summary-report", true),
        (_, "capital-gains-csv") => ("capital-gains", true),
        (_, "austrian" | "austrian-e1kv-pdf" | "austrian-e1kv-xlsx" | "austrian-e1kv-csv") => {
            ("e1kv", true)
        }
        (_, "exit-tax-pdf" | "exit-tax-xlsx") => ("exit-tax", true),
        (_, "wealth-pdf" | "wealth-xlsx" | "wealth-csv") => ("wealth-statement", true),
        (_, "year-handoff") => ("year-handoff", true),
        (_, "cross-check") => ("cross-check", true),
        (_, "audit-package") => ("audit-package", false),
        (_, "lightning-profitability-csv") => ("lightning-profitability", false),
        (_, "commercial-subledger-csv") => ("commercial-subledger", false),
        _ => return None,
    })
}

/// Whether a successful `command` leaves a check code. Transaction
/// confirmations add theirs in the exporter, whose answer names no path.
pub fn covers(command: &str) -> bool {
    report_type(&canonical(command)).is_some() || command == export_request::CONFIRMATION
}

fn canonical(command: &str) -> String {
    match command {
        "transactions.export" => "ui.transactions.export_csv".into(),
        "reports.cross-check" => "reports.export-cross-check".into(),
        _ => command.into(),
    }
}

fn labels(country: &str, kind: &str) -> String {
    let country = match country {
        "generic" | "none" => country,
        code if code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()) => code,
        _ => "",
    };
    format!(
        "{country}|{kind}|{}|{}",
        report_design::build_version().unwrap_or(""),
        report_design::build_commit().unwrap_or("")
    )
}

pub(crate) fn page_labels(doc: &report_design::Document) -> String {
    let kind = match doc.kind {
        "full" => "full-report",
        "summary" => "summary-report",
        "exit_tax" => "exit-tax",
        "wealth" => "wealth-statement",
        "austrian_e1kv" => "e1kv",
        "source_funds" => "source-of-funds",
        other => other,
    };
    let suffix = if doc.watermark.is_some() {
        "-draft"
    } else {
        ""
    };
    labels(
        if doc.kind == "source_funds" {
            ""
        } else {
            &doc.country
        },
        &format!("{kind}{suffix}"),
    )
}

/// Drafts say so in the code, whatever the renderer called them.
fn is_draft(args: &Value, result: &Value) -> bool {
    draft_mode(args)
        || ["is_draft", "draft", "missing_rates"]
            .iter()
            .any(|key| truthy(value(result, key)))
        || text(result, "filename").contains("-draft-")
        || artifact_csv::list(value(result, "warnings"))
            .iter()
            .any(|w| matches!(w, Value::Str(_)) && py_str(w).starts_with("Draft list:"))
}

struct Failure {
    reason: &'static str,
    message: String,
}
impl Failure {
    fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }
    fn read(error: std::io::Error) -> Self {
        // The kind names no path: the outcome also reaches the assistant.
        Self::new(
            "unreadable",
            format!(
                "The exported files could not be read back: {}",
                error.kind()
            ),
        )
    }
    fn code(error: &str) -> Self {
        Self::new("unsupported", format!("No check code was made: {error}."))
    }
}
type Checked<T> = std::result::Result<T, Failure>;

fn add_file(check: &mut ExportCheck, path: &Path, name: &str) -> Checked<()> {
    let mut file = File::open(path).map_err(Failure::read)?;
    let mut buffer = vec![0u8; 65536];
    loop {
        match file.read(&mut buffer).map_err(Failure::read)? {
            0 => return check.end_file(name).map_err(Failure::code),
            n => check.update(&buffer[..n]),
        }
    }
}

fn add_folder(check: &mut ExportCheck, dir: &Path, prefix: &str, depth: usize) -> Checked<()> {
    for entry in std::fs::read_dir(dir).map_err(Failure::read)? {
        let entry = entry.map_err(Failure::read)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| Failure::code("a file name is not valid text"))?;
        let name = format!("{prefix}{name}");
        // Not followed: a link would cover bytes outside the export.
        let kind = entry.file_type().map_err(Failure::read)?;
        if kind.is_file() {
            add_file(check, &entry.path(), &name)?;
        } else if kind.is_dir() && depth < MAX_DEPTH {
            add_folder(check, &entry.path(), &format!("{name}/"), depth + 1)?;
        } else {
            return Err(Failure::code("the folder holds a link or special file"));
        }
    }
    Ok(())
}

struct Saved {
    path: PathBuf,
    earlier: bool,
    synced: bool,
}

/// Never replaces a file: an earlier code stays, and the new one is numbered.
fn save(export: &Path, image: &[u8]) -> Checked<Saved> {
    let (path, earlier, result) = write_companion(export, image);
    match result {
        Ok(()) => Ok(true),
        Err(SaveError::DirectorySync) => Ok(false),
        Err(SaveError::NotSaved(kind)) => Err(Failure::new(
            "not_saved",
            format!("The check code could not be saved beside the export: {kind}"),
        )),
    }
    .map(|synced| Saved {
        path,
        earlier,
        synced,
    })
}

fn outcome(status: &str, reason: &str, message: impl Into<String>) -> Value {
    dict([
        ("status", s(status)),
        ("reason", s(reason)),
        ("message", s(message.into())),
    ])
}

fn disabled() -> Value {
    outcome("skipped", "disabled", "Turned off with --no-verify-qr.")
}

fn created(labels: &str, folder: bool, saved: &Saved, extra: bool, name_path: bool) -> Value {
    let mut label = labels.split('|');
    let mut next = || s(label.next().unwrap_or(""));
    let mut out = dict([("status", s("created"))]);
    if name_path {
        replace(
            &mut out,
            "file",
            s(saved.path.to_string_lossy().into_owned()),
        );
    }
    for (key, item) in [
        ("covers", s(if folder { "folder" } else { "file" })),
        ("country", next()),
        ("report_type", next()),
        ("kassiber_version", next()),
        ("kassiber_commit", next()),
        ("note", s(NOTE)),
    ] {
        replace(&mut out, key, item);
    }
    let mut warnings = Vec::new();
    if extra {
        warnings.push("The folder also holds files this export did not write. Pass on only the exported files, or the folder will not match.");
    }
    if saved.earlier {
        warnings.push("An earlier check code beside this export was kept. It belongs to the previous contents.");
    }
    if !saved.synced {
        warnings.push("The check code was written, but the save could not be confirmed.");
    }
    if !warnings.is_empty() {
        replace(
            &mut out,
            "warnings",
            Value::List(warnings.into_iter().map(s).collect()),
        );
    }
    out
}

/// Reports carry no build label and no code while frozen recordings made
/// before either are replayed (test builds only).
fn enabled() -> bool {
    report_design::build_version().is_some()
}

/// Add the check code of a finished export to its `result`. `args` are the
/// request's own; the published path comes from `result`.
pub fn attach(conn: &Connection, command: &str, args: &Value, result: &mut Value) {
    if get(result, "verify_qr").is_some() {
        return;
    }
    let Some((kind, follows_country)) = report_type(&canonical(command)) else {
        return;
    };
    let folder = get(result, "dir").is_some();
    let target = text(result, if folder { "dir" } else { "file" });
    // A cross-check without --xlsx only answers on the terminal.
    if target.is_empty() || !enabled() || command == "reports.cross-check" && !xlsx(args) {
        return;
    }
    let Ok(mode) = verification(command, args) else {
        replace(
            result,
            "verify_qr",
            outcome(
                "failed",
                "proof_unavailable",
                "Could not create the requested proof.",
            ),
        );
        return;
    };
    let outcome = if mode == Verification::Omit {
        disabled()
    } else if special(args) || special_path(&target) || !regular(Path::new(&target), folder) {
        outcome(
            "skipped",
            "non_regular_target",
            "A device or pipe leaves no file to compare.",
        )
    } else {
        let country = if follows_country {
            country(conn, command, args)
        } else {
            String::new()
        };
        let draft = if is_draft(args, result) { "-draft" } else { "" };
        let labels = labels(&country, &format!("{kind}{draft}"));
        match cover(Path::new(&target), folder, result, &labels) {
            Ok((saved, extra)) => created(&labels, folder, &saved, extra, true),
            Err(failure) => outcome("failed", failure.reason, failure.message),
        }
    };
    let mut outcome = outcome;
    if truthy(value(result, "proof")) && text(&outcome, "status") == "created" {
        proven_pdf(&mut outcome);
    }
    replace(result, "verify_qr", outcome);
}

/// Each kind of proof names what it does not show.
fn proven_pdf(outcome: &mut Value) {
    let path = text(outcome, "report_type") == "source-of-funds";
    replace(outcome, "proof", s("pdf"));
    replace(outcome, "note", s(if path { PROVED_PATH } else { PROVED }));
}

fn xlsx(args: &Value) -> bool {
    truthy(value(args, "xlsx"))
}
fn special_path(path: &str) -> bool {
    path.starts_with("/dev/") || path.starts_with("/proc/")
}
/// `/dev/stdout` can lead to a regular file that still receives the answer.
fn special(args: &Value) -> bool {
    ["file", "dir", "xlsx"]
        .iter()
        .any(|key| special_path(&text(args, key)))
}
fn regular(path: &Path, folder: bool) -> bool {
    // A missing file is a failure to read back, not a pipe.
    std::fs::metadata(path).map_or(true, |m| if folder { m.is_dir() } else { m.is_file() })
}

fn country(conn: &Connection, command: &str, args: &Value) -> String {
    let scope = if command.starts_with("ui.") {
        dict([("workspace", Value::Null), ("profile", Value::Null)])
    } else {
        args.clone()
    };
    kassiber_setup::references::scope(conn, &scope)
        .map(|(_, profile)| text(&profile, "tax_country"))
        .unwrap_or_default()
}

fn cover(target: &Path, folder: bool, result: &Value, labels: &str) -> Checked<(Saved, bool)> {
    let mut check = check_image::issuer(folder, labels).map_err(Failure::code)?;
    let mut extra = false;
    if !folder {
        add_file(&mut check, target, "")?;
    } else if let Some(Value::List(files)) = get(result, "files") {
        // A CSV folder the user named can hold other files. Cover the
        // export only, and never read what it did not write.
        for file in files {
            let path = PathBuf::from(text(file, "file"));
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            add_file(&mut check, &path, &name)?;
        }
        extra = std::fs::read_dir(target).map_err(Failure::read)?.count() != files.len();
    } else {
        add_folder(&mut check, target, "", 0)?;
    }
    let image = check_image::image(check).map_err(Failure::code)?;
    Ok((save(target, &image)?, extra))
}

/// A proof for a file that cannot carry one itself: the PNG beside it does.
pub(crate) struct ProofImage {
    labels: String,
    png: Vec<u8>,
}

impl ProofImage {
    /// The code of `bytes`, which the proof must name.
    pub fn code(bytes: &[u8], country: &str) -> Result<(String, String)> {
        let failed = |message: &str| AppError::new("proof_failed", message);
        let labels = labels(country, "full-report");
        let mut check = check_image::issuer(false, &labels).map_err(failed)?;
        check.update(bytes);
        check.end_file("").map_err(failed)?;
        Ok((labels, check.finish().map_err(failed)?))
    }

    pub fn new(labels: String, code: &str, proof: Vec<u8>) -> Result<Self> {
        let png = check_image::render(code, Some(proof))
            .map_err(|message| AppError::new("proof_failed", message))?;
        Ok(Self { labels, png })
    }

    pub fn publish(self, target: &Path) -> Value {
        match save(target, &self.png) {
            Ok(saved) => {
                let mut out = created(&self.labels, false, &saved, false, true);
                replace(&mut out, "proof", s("png"));
                replace(&mut out, "note", s(PROVED));
                out
            }
            Err(failure) => outcome("failed", failure.reason, failure.message),
        }
    }
}

/// The labels of a transaction confirmation. A preview may state them; its
/// code is only made for a saved file.
pub(crate) fn confirmation_labels() -> Option<String> {
    enabled().then(|| labels("", "transaction-confirmation"))
}

/// The managed confirmation's code. Its answer names no path, nor does this.
pub(crate) fn beside_confirmation(target: &Path, pdf: &[u8], mode: Verification) -> Option<Value> {
    if mode == Verification::Omit {
        return Some(disabled());
    }
    let labels = confirmation_labels()?;
    let saved = check_image::for_bytes(pdf, &labels)
        .map_err(Failure::code)
        .and_then(|image| save(target, &image));
    Some(match saved {
        Ok(saved) => created(&labels, false, &saved, false, false),
        Err(failure) => outcome("failed", failure.reason, failure.message),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proven_pdf_names_what_its_own_proof_leaves_open() {
        for (kind, limit) in [
            ("full-report", "not the entries behind it"),
            ("source-of-funds", "not the purchase at its start"),
        ] {
            let mut answer = dict([("report_type", s(kind)), ("note", s(NOTE))]);
            proven_pdf(&mut answer);
            assert!(text(&answer, "note").contains(limit), "{kind}");
            assert_eq!(text(&answer, "proof"), "pdf");
        }
    }

    #[test]
    fn fast_by_default_and_no_downgrade_on_proof_requests() {
        let kind = "ui.reports.export_pdf";
        assert!(verification(kind, &dict::<&str>([])).unwrap() == Verification::Compare);
        assert!(
            verification(kind, &dict([(OPT_OUT, Value::Bool(true))])).unwrap()
                == Verification::Omit
        );
        let proof = dict([(OPT_IN, Value::Bool(true))]);
        assert!(verification("ui.reports.preview_layout", &proof).is_err());
        assert!(verification("reports.cross-check", &proof).is_err());
        assert!(verification(kind, &dict([(OPT_IN, s("true"))])).is_err());
        assert!(verification(
            kind,
            &dict([(OPT_IN, Value::Bool(true)), (OPT_OUT, Value::Bool(true))])
        )
        .is_err());
        for (command, provable) in [
            (kind, true),
            ("reports.export-xlsx", true),
            ("ui.source_funds.export_pdf", true),
            ("reports.export-austrian", true),
            ("ui.reports.export_austrian_e1kv_pdf", true),
            ("ui.reports.export_austrian_e1kv_xlsx", false),
            ("ui.source_funds.export_bundle", false),
            ("transactions.export", false),
        ] {
            let error = verification(command, &proof).err();
            let code = error.map(|error| error.code);
            let installed = kassiber_verify::helper::find().is_some();
            assert_eq!(
                code.as_deref(),
                match (provable, installed) {
                    (true, true) => None,
                    (true, false) => Some("proof_unavailable"),
                    (false, _) => Some("validation"),
                },
                "{command}"
            );
        }
    }

    struct Fixed;
    impl kassiber_setup::Sources for Fixed {
        fn now(&self, _: &Connection) -> Result<String> {
            Ok("2026-12-17T15:04:05Z".into())
        }
        fn uuid(&self, _: &Connection) -> Result<String> {
            unreachable!()
        }
    }

    /// Counts the codes started, not just the ones shown.
    #[test]
    fn previews_skip_code_work_and_single_sheet_saves_get_a_sidecar() {
        let issued = || check_image::ISSUED.with(std::cell::Cell::get);
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        conn.execute_batch("UPDATE transactions SET confirmed_at=occurred_at")
            .unwrap();
        let options = dict([
            ("transaction_id", s("in")),
            ("language", s("de")),
            ("workspace_id", s("ws")),
            ("profile_id", s("p")),
        ]);
        let preview = |report: &str, options: &Value| {
            let request = dict([
                ("report", s(report)),
                ("page", Value::Int(1.into())),
                ("options", options.clone()),
            ]);
            let mut shown =
                execute_with_sources(conn, "ui.reports.preview_layout", &request, &Fixed).unwrap();
            let before = shown.clone();
            attach(conn, "ui.reports.preview_layout", &request, &mut shown);
            assert!(shown == before);
        };
        preview("transaction_confirmation", &options);
        preview("full", &dict([("draft", Value::Bool(true))]));
        assert_eq!(issued(), 0, "a preview did code work");

        let exports = root.path().join("exports");
        let kind = "ui.reports.export_transaction_confirmation_pdf";
        let omitted = verification(kind, &dict([(OPT_OUT, Value::Bool(true))])).unwrap();
        let saved =
            export_request::execute_with_page(omitted, conn, kind, &options, &exports, &Fixed)
                .unwrap();
        assert_eq!(issued(), 0, "an opt-out started QR generation");
        let files = std::fs::read_dir(exports.join("reports")).unwrap();
        let paths: Vec<_> = files.map(|entry| entry.unwrap().path()).collect();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].extension().is_some_and(|ext| ext == "pdf"));
        let code = value(&saved, "verify_qr");
        assert_eq!(text(code, "status"), "skipped");
        assert_eq!(text(code, "reason"), "disabled");

        export_request::execute(conn, kind, &options, &exports, &Fixed).unwrap();
        assert_eq!(issued(), 1);
        let kind = "ui.transactions.export_csv";
        let mut saved =
            export_request::execute(conn, kind, &dict::<&str>([]), &exports, &Fixed).unwrap();
        attach(conn, kind, &dict::<&str>([]), &mut saved);
        assert_eq!(issued(), 2);
    }
}
