//! Shared export request admission, calendar resolution and managed filenames.
use super::*;
use kassiber_setup::Sources;
use std::path::{Path, PathBuf};

pub(crate) const CONFIRMATION: &str = "ui.reports.export_transaction_confirmation_pdf";

pub fn handles(command: &str) -> bool {
    matches!(
        command,
        "reports.cross-check"
            | "ui.reports.export_cross_check"
            | "reports.export-csv"
            | "reports.export-pdf"
            | "reports.export-summary-pdf"
            | "reports.export-exit-tax-pdf"
            | "reports.export-xlsx"
            | "reports.export-exit-tax-xlsx"
            | "reports.export-wealth-pdf"
            | "reports.export-wealth-xlsx"
            | "reports.export-wealth-csv"
            | "reports.export-commercial-subledger-csv"
            | "reports.export-austrian-e1kv-csv"
            | "reports.export-austrian-e1kv-xlsx"
            | "reports.export-austrian-e1kv-pdf"
            | "reports.export-austrian"
            | "reports.export-source-funds-pdf"
            | "transactions.export"
            | "ui.transactions.export_csv"
            | "ui.transactions.export_xlsx"
            | "ui.transactions.export_platform_csv"
            | "ui.reports.export_xlsx"
            | "ui.reports.export_pdf"
            | "ui.reports.export_summary_pdf"
            | CONFIRMATION
            | "ui.reports.export_exit_tax_pdf"
            | "reports.export-year-handoff"
            | "ui.reports.export_year_handoff"
            | "ui.reports.export_exit_tax_xlsx"
            | "ui.reports.export_wealth_pdf"
            | "ui.reports.export_wealth_xlsx"
            | "ui.reports.export_wealth_csv"
            | "ui.reports.export_csv"
            | "ui.reports.export_austrian_e1kv_csv"
            | "ui.reports.export_austrian_e1kv_xlsx"
            | "ui.reports.export_austrian_e1kv_pdf"
            | "ui.reports.export_capital_gains_csv"
            | "ui.source_funds.export_pdf"
            | "reports.export-source-funds-bundle"
            | "ui.source_funds.export_bundle"
    )
}
fn validation(message: impl Into<String>) -> AppError {
    AppError::new("validation", message)
}
fn now(conn: &Connection, sources: &dyn Sources) -> Result<(String, i64)> {
    let stamp = sources.now(conn)?;
    let instant = kassiber_rates::time::parse(&stamp)
        .ok_or_else(|| AppError::new("internal_error", "invalid export clock"))?;
    let epoch = kassiber_rates::time::parse("1970-01-01T00:00:00Z").unwrap();
    Ok((stamp, (instant - epoch).div_euclid(1_000_000)))
}
pub(super) fn range(
    conn: &Connection,
    profile: &Value,
    args: &Value,
    sources: &dyn Sources,
) -> Result<Option<export_range::Range>> {
    let tzpath = crate::zone::tzpath(std::env::var("PYTHONTZPATH").ok().as_deref());
    let book = crate::tax_years::book_cut(conn, profile)?;
    export_range::resolve_for_book(
        profile,
        book.as_ref(),
        value(args, "range"),
        value(args, "from"),
        value(args, "to"),
        value(args, "timezone"),
        now(conn, sources)?.1,
        &tzpath,
    )
}
/// `_managed_report_export_path(data_root, stem, suffix)` under `root`, the
/// exports directory, stamped with `stamp`.
pub fn managed(root: &Path, stem: &str, suffix: &str, stamp: &str) -> Result<PathBuf> {
    let root = root.join("reports");
    std::fs::create_dir_all(&root).map_err(|e| export::io_error(e, Some(&root)))?;
    Ok(managed_name(&root, stem, suffix, stamp))
}

fn managed_name(root: &Path, stem: &str, suffix: &str, stamp: &str) -> PathBuf {
    let stamp = stamp
        .get(..19)
        .unwrap_or(stamp)
        .replace(['-', ':'], "")
        .replace('T', "-");
    let base = format!("{stem}-{stamp}");
    let mut candidate = root.join(format!("{base}{suffix}"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = root.join(format!("{base}-{counter}{suffix}"));
        counter += 1;
    }
    candidate
}
/// Final export admission: refused while a source's freshness blocks
/// reports, or while a configured Silent Payments wallet's scan is pending
/// or incomplete (it has no freshness failure to show before its first
/// scan, but its holdings are unknown).
pub(super) fn freshness(conn: &Connection, profile: &Value) -> Result<()> {
    let id = text(profile, "id");
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM freshness_source_states WHERE profile_id=? AND blocking_reports=1", [&id], |r| r.get(0)).map_err(sql_error)?;
    if count == 0 {
        let scans = crate::scan_readiness::silent_payment_blockers(conn, &id)?;
        if scans.is_empty() {
            return Ok(());
        }
        return Err(AppError::new(
            "report_freshness_blocked",
            "Final report export is blocked by an incomplete Silent Payments scan",
        )
        .with_hint("Scan the Silent Payments wallet before exporting a final report.")
        .with_details(dict([
            ("source_count", Value::Int(scans.len().into())),
            ("blockers", Value::List(scans)),
        ])));
    }
    let sources = rows(conn,"SELECT source_type,source_label,status,stale_reason,last_error_code FROM freshness_source_states WHERE profile_id=? AND blocking_reports=1 ORDER BY source_type,source_label,source_key LIMIT 20",[&id])?;
    Err(AppError::new(
        "report_freshness_blocked",
        "Final report export is blocked by source freshness failures",
    )
    .with_hint("Refresh or repair the failed source before exporting a final report.")
    .with_details(dict([
        ("source_count", Value::Int(count.into())),
        ("sources", Value::List(sources)),
    ])))
}
/// Final export admission: refused while a quarantined transaction dated up
/// to the report's last day is missing from its figures. An earlier one
/// blocks as well, since its cost basis carries forward, and one in a wallet
/// the report leaves out still belongs to the shared pool. A payment waiting
/// for its first block has no date and belongs to no period yet.
fn quarantines(
    conn: &Connection,
    profile: &Value,
    command: &str,
    args: &Value,
    sources: &dyn Sources,
) -> Result<()> {
    // The handoff, exit-tax and wealth writers admit or disclose quarantines
    // themselves.
    let name = command
        .trim_start_matches("ui.")
        .trim_start_matches("reports.export")
        .replace('_', "-");
    let austrian = name.starts_with("-austrian-e1kv");
    if !austrian
        && !matches!(
            name.as_str(),
            "-pdf" | "-summary-pdf" | "-xlsx" | "-csv" | "-capital-gains-csv"
        )
    {
        return Ok(());
    }
    let candidates = rows(conn, "SELECT jq.transaction_id,jq.reason,t.occurred_at,COALESCE(t.external_id,'') AS external_id,w.label AS wallet FROM journal_quarantines jq JOIN transactions t ON t.id=jq.transaction_id JOIN wallets w ON w.id=t.wallet_id WHERE jq.profile_id=? ORDER BY t.occurred_at,jq.transaction_id", [text(profile, "id")])?;
    if candidates.is_empty() {
        return Ok(());
    }
    // Only a scope the writer applies may let a later transaction pass: the
    // full report covers every year whatever the request names, and holdings
    // of today on the cover need every transaction.
    let summary = name == "-summary-pdf";
    let gains = name == "-capital-gains-csv";
    // The Austrian workbook and CSV always list today's holdings.
    let holdings = truthy(value(args, "include_snapshot"))
        || (austrian && (name.ends_with("-xlsx") || name.ends_with("-csv")));
    let scoped = (austrian || summary || gains) && !holdings;
    let year = match value(args, "year") {
        Value::Null if austrian => return Ok(()),
        Value::Null => None,
        year => match austrian::normalize_tax_year(year) {
            Ok(year) if scoped => Some(year_handoff::Period::of(conn, profile, year)?),
            // A year the writer cannot read is refused there, or ignored.
            _ => None,
        },
    };
    // The summary ends now unless it names an end.
    let end = match value(args, "end") {
        _ if !scoped || !summary || year.is_some() => None,
        end if truthy(end) => history::parse(end, "end")?,
        _ => history::parse(&s(sources.now(conn)?), "now")?,
    };
    // Its monthly balances run to the end of the last month they touch.
    let last = match &year {
        Some(year) if summary => kassiber_rates::time::parse(&year.end).map(|end| end - 1),
        _ => end,
    };
    let months_end = last
        .map(|last| history::next(history::floor(last, "month")?, "month"))
        .transpose()?;
    // The gains file takes the year its writer reads from the stored time.
    let cut = match &year {
        Some(_) if gains => Some(crate::tax_years::Cut::of(conn, profile)?),
        _ => None,
    };
    let mut blocking = Vec::new();
    for row in candidates {
        let at = text(&row, "occurred_at");
        if kassiber_envelope::occurred_at::is_unknown(&at) {
            if text(&row, "reason") != "pending_onchain_confirmation" {
                blocking.push(row);
            }
            continue;
        }
        let blocks = match (&year, months_end, &cut) {
            (_, Some(end), _) => kassiber_rates::time::parse(&at).is_none_or(|at| at < end),
            (Some(year), None, Some(cut)) => cut.year(&at)?.is_none_or(|at| at <= year.year),
            (Some(year), None, None) => year.position(&at)? <= 0,
            (None, None, _) => true,
        };
        if blocks {
            blocking.push(row);
        }
    }
    if blocking.is_empty() {
        return Ok(());
    }
    // Quarantines are the last run's: stale journals and other blockers
    // keep their own refusal.
    require_context(conn, profile, austrian)?;
    Err(AppError::new(
        "report_quarantined",
        "Final report export is blocked by quarantined transactions.",
    )
    .with_hint("Resolve or exclude them, then process journals again. A quarantined transaction is missing from the figures, and later cost basis builds on it.")
    .with_details(dict(held::details(conn, &text(profile, "id"), blocking)?)))
}
pub(super) fn wallet_args(kind: &str, args: &Value) -> Result<Value> {
    let wallets = value(args, "wallets");
    let wallet = value(args, "wallet");
    if !matches!(wallets, Value::Null) {
        if !matches!(wallet, Value::Null) {
            return Err(validation(format!(
                "{kind} takes wallet or wallets, not both"
            )));
        }
        if !matches!(wallets,Value::List(v) if v.iter().all(|v| matches!(v,Value::Str(_)))) {
            return Err(validation(format!(
                "{kind} wallets must be an array of strings"
            )));
        }
        return Ok(wallets.clone());
    }
    if !matches!(wallet, Value::Null | Value::Str(_)) {
        return Err(validation(format!("{kind} wallet must be a string")));
    }
    Ok(if truthy(wallet) {
        Value::List(vec![wallet.clone()])
    } else {
        Value::Null
    })
}
/// Current holdings enter a PDF only when a request asks for them.
fn snapshot_flag(kind: &str, raw: &Value) -> Result<()> {
    match get(raw, "include_snapshot") {
        None | Some(Value::Bool(_)) => Ok(()),
        _ => Err(validation(format!(
            "{kind} include_snapshot must be a boolean"
        ))),
    }
}
/// `ui.reports.export_summary_pdf` admits only its own arguments: an
/// explicit `start`/`end` range or the book's tax `year`, the wallets and
/// the cover snapshot.
fn summary_args(raw: &Value) -> Result<()> {
    const KIND: &str = "ui.reports.export_summary_pdf";
    if let Value::Dict(fields) = raw {
        let mut unknown: Vec<_> = fields
            .iter()
            .filter_map(|(k, _)| match k {
                kassiber_pyjson::Key::Str(k)
                    if ![
                        "start",
                        "end",
                        "year",
                        "wallets",
                        "include_snapshot",
                        "draft",
                        "privacy_mode",
                    ]
                    .iter()
                    .any(|a| k.as_str() == Some(a)) =>
                {
                    Some(k.clone())
                }
                _ => None,
            })
            .collect();
        unknown.sort();
        if !unknown.is_empty() {
            return Err(
                validation(format!("{KIND} received unsupported arguments")).with_details(dict([
                    (
                        "unsupported",
                        Value::List(unknown.into_iter().map(Value::Str).collect()),
                    ),
                ])),
            );
        }
    }
    match value(raw, "wallets") {
        Value::Null => (),
        Value::List(v) if v.iter().all(|v| matches!(v, Value::Str(_))) => {
            if v.is_empty() {
                return Err(validation(format!(
                    "{KIND} requires at least one selected wallet"
                )));
            }
        }
        _ => {
            return Err(validation(format!(
                "{KIND} wallets must be an array of strings"
            )))
        }
    }
    snapshot_flag(KIND, raw)?;
    match value(raw, "year") {
        Value::Null => (),
        Value::Int(year) if (2009..=2100).contains(&i64::try_from(year.clone()).unwrap_or(0)) => {
            if !matches!(value(raw, "start"), Value::Null)
                || !matches!(value(raw, "end"), Value::Null)
            {
                return Err(validation(format!(
                    "{KIND} takes a year or a start/end range, not both"
                )));
            }
        }
        _ => {
            return Err(validation(format!(
                "{KIND} year must be an integer between 2009 and 2100"
            )))
        }
    }
    Ok(())
}

/// The full report's CSV bundle is a ZIP: a requested path without the
/// `.zip` suffix gets it, as Python's source-of-funds bundle does.
fn csv_bundle_path(command: &str, path: PathBuf) -> PathBuf {
    if matches!(command, "reports.export-csv" | "reports.export-wealth-csv")
        && !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        path.with_extension("zip")
    } else {
        path
    }
}

/// Paths supplied by the CLI have already been expanded by crates/paths.
/// Managed desktop roots come from that same resolved book, never request args.
pub fn execute(
    conn: &Connection,
    command: &str,
    args: &Value,
    exports_root: &Path,
    sources: &dyn Sources,
) -> Result<Value> {
    // Direct callers omit the comparison page. A one-page confirmation
    // has no such page and normally gets its comparison in a separate PNG.
    let verification = if command == CONFIRMATION {
        verify_qr::Verification::Compare
    } else {
        verify_qr::Verification::Omit
    };
    execute_with_page(verification, conn, command, args, exports_root, sources)
}

/// Enable the additional PDF page only for an explicitly requested save.
pub fn execute_with_page(
    verification: verify_qr::Verification,
    conn: &Connection,
    command: &str,
    args: &Value,
    exports_root: &Path,
    sources: &dyn Sources,
) -> Result<Value> {
    if matches!(
        command,
        "reports.cross-check" | "ui.reports.export_cross_check"
    ) {
        return cross_check_request::execute(conn, command, args, exports_root, sources);
    }
    if command == "reports.export-commercial-subledger-csv" {
        return commercial::export(conn, args);
    }
    // A what-if price is the exit-tax preview's alone: a handoff rests on market quotes, so
    // an export that names one is refused before anything is read or written.
    if matches!(
        command,
        "ui.reports.export_exit_tax_pdf" | "ui.reports.export_exit_tax_xlsx"
    ) && !matches!(value(args, "assumed_btc_price"), Value::Null)
    {
        return Err(validation(
            "Exit-tax exports use market prices; assumed_btc_price is for the preview only",
        ));
    }
    if command == CONFIRMATION {
        // A failed COMMIT cannot roll back a file already on disk.
        let mut saved = false;
        let (mut result, target, pdf) = export::admitted(conn, || {
            let result = save_confirmation(conn, args, exports_root, sources)?;
            saved = true;
            Ok(result)
        })
        .map_err(|error| if saved { published_error() } else { error })?;
        // The companion may take minutes. Release the SQLite writer first.
        if let Some(code) = verify_qr::beside_confirmation(&target, &pdf, verification) {
            replace(&mut result, "verify_qr", code);
        }
        return Ok(result);
    }
    if verification == verify_qr::Verification::Prove {
        return Err(validation("A proof needs its own export path"));
    }
    export::admitted(conn, || {
        let mut target = resolve_target(conn, command, args, exports_root, sources)?;
        target.comparison(verification != verify_qr::Verification::Omit);
        let mut result = export::export(conn, target.native, &target.args, &target.path, sources)?;
        target.decorate(&mut result);
        Ok(result)
    })
}

fn published_error() -> AppError {
    AppError::new(
        "transaction_confirmation_published",
        "The PDF was written, but the save could not be confirmed.",
    )
    .with_hint("Check the book's reports directory before saving another copy.")
}

fn save_confirmation(
    conn: &Connection,
    raw: &Value,
    exports_root: &Path,
    sources: &dyn Sources,
) -> Result<(Value, PathBuf, Vec<u8>)> {
    // Like a transaction list, this is an observation, with no filing marker.
    // The active book and the selected leg are rechecked under the write lock.
    use kassiber_store::new_export::{write_new, SaveError};
    let sheet = report_design::confirmation::render(conn, raw, sources)?;
    let failed = || AppError::new("internal_error", "Could not save the confirmation");
    let directory =
        kassiber_store::layout::receipt_directory(exports_root).map_err(|_| failed())?;
    let target = managed_name(
        &directory,
        "kassiber-transaction-confirmation",
        ".pdf",
        &sheet.generated_at,
    );
    write_new(&target, &sheet.pdf).map_err(|error| match error {
        SaveError::DirectorySync => published_error(),
        SaveError::NotSaved(std::io::ErrorKind::AlreadyExists) => failed().with_hint(
            "The filename is already in use. Check the book's reports directory before retrying.",
        ),
        SaveError::NotSaved(_) => failed(),
    })?;
    let result = dict([
        ("format", s("pdf")),
        ("scope", s("transaction_confirmation")),
        ("pages", Value::Int(1.into())),
        ("bytes", Value::Int(sheet.pdf.len().into())),
    ]);
    Ok((result, target, sheet.pdf))
}

struct Target<'a> {
    native: &'a str,
    args: Value,
    path: PathBuf,
    desktop: Option<(&'static str, &'static str)>,
}
impl Target<'_> {
    fn comparison(&mut self, enabled: bool) {
        if self.native.ends_with("-pdf") {
            replace(&mut self.args, "_comparison_page", Value::Bool(enabled));
        }
    }

    fn decorate(&self, result: &mut Value) {
        if let Some((format, scope)) = self.desktop {
            replace(result, "format", s(format));
            replace(result, "scope", s(scope));
            if scope == "capital_gains" {
                replace(result, "tax_year", value(&self.args, "year").clone());
            }
            replace(
                result,
                "filename",
                s(self
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()),
            );
        }
    }
}

fn resolve_target<'a>(
    conn: &Connection,
    command: &'a str,
    raw: &Value,
    exports_root: &Path,
    sources: &dyn Sources,
) -> Result<Target<'a>> {
    // These are derived only after admission to the proof pipeline. In
    // particular an ordinary save must never advertise an absent receipt.
    if ["_proof", "_proof_facts", "_comparison_page"]
        .iter()
        .any(|key| get(raw, key).is_some())
    {
        return Err(validation("Reserved report rendering option"));
    }
    // `reports export-austrian` is Python's alias of the Austrian PDF.
    let command = if command == "reports.export-austrian" {
        "reports.export-austrian-e1kv-pdf"
    } else {
        command
    };
    let draft = draft_mode(raw);
    let desktop = command.starts_with("ui.");
    if !desktop && command != "transactions.export" {
        // The CLI admits final accounting exports against source freshness
        // before it reads anything else. Draft exports and wealth statements
        // carry their own draft disclosure instead of hard-blocking.
        if !draft
            && matches!(
                command,
                "reports.export-year-handoff"
                    | "reports.export-pdf"
                    | "reports.export-summary-pdf"
                    | "reports.export-exit-tax-pdf"
                    | "reports.export-austrian-e1kv-pdf"
                    | "reports.export-xlsx"
                    | "reports.export-csv"
                    | "reports.export-capital-gains-csv"
                    | "reports.export-austrian-e1kv-csv"
                    | "reports.export-austrian-e1kv-xlsx"
                    | "reports.export-exit-tax-xlsx"
            )
        {
            let (_, profile) = kassiber_setup::references::scope(conn, raw)?;
            freshness(conn, &profile)?;
            quarantines(conn, &profile, command, raw, sources)?;
        }
        let target = csv_bundle_path(
            command,
            PathBuf::from(text(
                raw,
                if command == "reports.export-austrian-e1kv-csv" {
                    "dir"
                } else {
                    "file"
                },
            )),
        );
        return Ok(Target {
            native: command,
            args: raw.clone(),
            path: target,
            desktop: None,
        });
    }
    let Resolved {
        native,
        args,
        stem,
        suffix,
        scope,
        xlsx,
        draft_filename,
    } = resolve(conn, command, raw, sources)?;
    let privacy = privacy_mode(raw);
    let stem = if privacy && !stem.ends_with("-minimal") {
        format!("{stem}-minimal")
    } else {
        stem
    };
    let stem = if draft_filename && !stem.ends_with("-draft") {
        format!("{stem}-draft")
    } else {
        stem
    };
    let target = if desktop {
        managed(exports_root, &stem, suffix, &now(conn, sources)?.0)?
    } else {
        PathBuf::from(text(
            raw,
            if native == "reports.export-austrian-e1kv-csv" {
                "dir"
            } else {
                "file"
            },
        ))
    };
    let format = if xlsx {
        "xlsx"
    } else if native.ends_with("-pdf") {
        "pdf"
    } else {
        "csv"
    };
    Ok(Target {
        native,
        args,
        path: target,
        desktop: desktop.then_some((format, scope)),
    })
}

mod proof {
    use super::*;
    use kassiber_verify::proof::Statement;

    /// A rendered export that waits for its proof. No database lock is held
    /// while the proof is made.
    pub struct Pending<'a> {
        target: Target<'a>,
        profile: Value,
        prepared: artifact_csv::Prepared,
        labels: String,
        code: String,
    }

    pub struct Proved<'a> {
        pending: Pending<'a>,
        image: Option<verify_qr::ProofImage>,
    }

    fn failed(message: impl std::fmt::Display) -> AppError {
        AppError::new(
            "proof_failed",
            format!("No Kassiber Proof was made. {message}"),
        )
    }

    fn admitted_only(conn: &Connection) -> Result<()> {
        if conn.is_autocommit() {
            return Err(validation("Expected an admitted export"));
        }
        Ok(())
    }

    fn unused(path: &Path) -> Result<()> {
        if !path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(validation("Choose an unused report filename"));
        }
        Ok(())
    }

    /// `facts` are the figures of the proof page, where the report itself does
    /// not print them.
    pub fn prepare_proof<'a>(
        conn: &Connection,
        command: &'a str,
        args: &Value,
        root: &Path,
        sources: &dyn Sources,
        facts: Option<Value>,
    ) -> Result<Pending<'a>> {
        admitted_only(conn)?;
        let mut target = resolve_target(conn, command, args, root, sources)?;
        target.comparison(true);
        replace(&mut target.args, "_proof", Value::Bool(true));
        if let Some(facts) = facts {
            replace(&mut target.args, "_proof_facts", facts);
        }
        unused(&target.path)?;
        let prepared = if target.native == "reports.export-xlsx" {
            artifact_xlsx::prepare(conn, target.native, &target.args, sources)?
        } else {
            artifact_csv::prepare(conn, target.native, &target.args, sources)?
        };
        let (_, profile) = kassiber_setup::references::scope(conn, &target.args)?;
        let [file] = prepared.files.as_slice() else {
            return Err(validation("Expected a single export file"));
        };
        let (labels, code) = if target.native.ends_with("-pdf") {
            let page = kassiber_verify::pdf::embedded_code(&file.bytes).map_err(failed)?;
            let labels = kassiber_verify::pdf::pdf_labels(&page).map_err(failed)?;
            let mut check = check_image::issuer(false, &labels).map_err(failed)?;
            check.update(&file.bytes);
            check.end_file("").map_err(failed)?;
            (labels, check.finish().map_err(failed)?)
        } else {
            verify_qr::ProofImage::code(&file.bytes, &text(&profile, "tax_country"))?
        };
        Ok(Pending {
            target,
            profile,
            prepared,
            labels,
            code,
        })
    }

    impl<'a> Pending<'a> {
        /// The code of the finished file, which the statement must name.
        pub fn code(&self) -> &str {
            &self.code
        }

        /// Compares the report with what the tax engine calculated, before a
        /// long proof of it starts.
        pub fn shows(&self, calculated: &serde_json::Value) -> Result<()> {
            let [file] = self.prepared.files.as_slice() else {
                return Err(failed("Expected a single export file."));
            };
            report_design::replay::check_report(calculated, &self.code, &file.bytes)
                .map(|_| ())
                .map_err(failed)
        }

        pub fn prove(
            mut self,
            statement: Statement,
            private: &[u8],
            stop: &dyn Fn() -> bool,
        ) -> Result<Proved<'a>> {
            if statement.code() != self.code {
                return Err(failed("The statement names another file."));
            }
            let proof =
                kassiber_verify::helper::prove(statement, private, stop).map_err(|message| {
                    match message.as_str() {
                        kassiber_verify::helper::STOPPED => AppError::new("proof_stopped", message),
                        kassiber_verify::helper::TOO_LARGE => AppError::new(
                            "proof_too_large",
                            "This is too much for one Kassiber Proof, so nothing was exported",
                        )
                        .with_hint("Export the report without a proof."),
                        _ => failed(message),
                    }
                })?;
            let [file] = self.prepared.files.as_mut_slice() else {
                return Err(failed("Expected a single export file."));
            };
            report_design::replay::check_figures(&proof, &file.bytes).map_err(failed)?;
            // The page was printed before the proof existed.
            if let Some(facts) = get(&self.target.args, "_proof_facts") {
                let result = proof.result().map_err(failed)?;
                let same = |key: &str| match value(facts, key) {
                    Value::Int(n) => result[key].as_u64() == u64::try_from(n.clone()).ok(),
                    _ => false,
                };
                if !["sats", "transactions", "origins", "stated", "open"]
                    .iter()
                    .all(|key| same(key))
                {
                    return Err(failed("The proof page does not show what was proven."));
                }
            }
            let bytes = proof.to_bytes().map_err(failed)?;
            let image = if self.target.native.ends_with("-pdf") {
                file.bytes =
                    kassiber_verify::carried::insert_pdf(&file.bytes, &bytes).map_err(failed)?;
                None
            } else {
                Some(verify_qr::ProofImage::new(
                    self.labels.clone(),
                    &self.code,
                    bytes,
                )?)
            };
            replace(&mut self.prepared.metadata, "proof", Value::Bool(true));
            Ok(Proved {
                pending: self,
                image,
            })
        }
    }

    impl Proved<'_> {
        /// The caller first compares what was proven with the book again, in
        /// the same transaction. Any other write in the meantime is fine.
        pub fn publish(self, conn: &Connection, sources: &dyn Sources) -> Result<Value> {
            admitted_only(conn)?;
            let p = self.pending;
            unused(&p.target.path)?;
            let mut result = export::publish_proved(
                conn,
                &p.profile,
                p.prepared,
                &p.target.path,
                sources,
                p.target.native == "reports.export-csv",
            )?;
            if let Some(image) = self.image {
                let code = image.publish(&p.target.path);
                // The image holds the only copy of this proof. The report was
                // not there before, so without the proof it goes again.
                if text(&code, "status") != "created" {
                    let _ = std::fs::remove_file(&p.target.path);
                    return Err(AppError::new(
                        "proof_not_saved",
                        "The QR image that carries the proof could not be saved, so nothing was exported",
                    )
                    .with_hint("Choose a shorter file name or another folder."));
                }
                replace(&mut result, "verify_qr", code);
            }
            p.target.decorate(&mut result);
            Ok(result)
        }
    }
}
pub use proof::{prepare_proof, Pending, Proved};

struct Resolved {
    native: &'static str,
    args: Value,
    stem: String,
    suffix: &'static str,
    scope: &'static str,
    xlsx: bool,
    draft_filename: bool,
}

// Shared admission and option resolution ends before a path is allocated.
fn resolve(
    conn: &Connection,
    command: &str,
    raw: &Value,
    sources: &dyn Sources,
) -> Result<Resolved> {
    let draft = draft_mode(raw);
    let desktop = command.starts_with("ui.");
    let xlsx = command == "ui.reports.export_xlsx"
        || command == "ui.reports.export_austrian_e1kv_xlsx"
        || command == "ui.reports.export_exit_tax_xlsx"
        || command == "ui.reports.export_wealth_xlsx"
        || command == "ui.transactions.export_xlsx"
        || (command == "transactions.export" && text(raw, "export_format") == "xlsx")
        || command == "ui.reports.export_year_handoff";
    if command == "transactions.export" {
        let days = !matches!(value(raw, "from_day"), Value::Null)
            || !matches!(value(raw, "to_day"), Value::Null);
        if !matches!(value(raw, "period"), Value::Null) && days {
            return Err(validation("Use --period or --from/--to, not both"));
        }
    }
    let mut args = raw.clone();
    if desktop {
        replace(&mut args, "workspace", Value::Null);
        replace(&mut args, "profile", Value::Null);
    }
    let profile = if command == "ui.transactions.export_platform_csv" {
        Value::Null
    } else {
        kassiber_setup::references::scope(conn, &args)?.1
    };
    let mut range_label = None;
    if desktop
        && !draft
        && !matches!(
            command,
            "ui.transactions.export_csv"
                | "ui.transactions.export_xlsx"
                | "ui.transactions.export_platform_csv"
                | "ui.source_funds.export_pdf"
                | "ui.reports.export_wealth_pdf"
                | "ui.reports.export_wealth_xlsx"
                | "ui.reports.export_wealth_csv"
        )
    {
        freshness(conn, &profile)?;
    }
    let mut draft_filename = draft;
    let (native, stem, suffix, scope) = match command {
        "reports.export-csv"
        | "ui.reports.export_csv"
        | "ui.reports.export_xlsx"
        | "ui.reports.export_pdf" => {
            if desktop {
                if get(raw, "year").is_some() || get(raw, "tax_year").is_some() {
                    return Err(validation(format!(
                        "{command} does not support a tax year; use an annual tax export instead"
                    )));
                }
                if !matches!(value(raw, "wallet"), Value::Null | Value::Str(_)) {
                    return Err(validation(format!("{command} wallet must be a string")));
                }
                if command == "ui.reports.export_xlsx"
                    && !matches!(get(raw, "verify"), None | Some(Value::Bool(_)))
                {
                    return Err(validation(format!("{command} verify must be a boolean")));
                }
                if get(raw, "history_limit").is_none() {
                    replace(&mut args, "history_limit", Value::Int(0.into()));
                }
            }
            (
                if xlsx {
                    "reports.export-xlsx"
                } else if command == "ui.reports.export_pdf" {
                    "reports.export-pdf"
                } else {
                    "reports.export-csv"
                },
                "kassiber-report".into(),
                if xlsx {
                    ".xlsx"
                } else if command == "ui.reports.export_pdf" {
                    ".pdf"
                } else {
                    // The full report's CSV is a bundle of tables.
                    ".zip"
                },
                "report",
            )
        }
        "ui.reports.export_summary_pdf" => {
            summary_args(raw)?;
            (
                "reports.export-summary-pdf",
                "kassiber-summary-report".into(),
                ".pdf",
                "summary_report",
            )
        }
        "ui.reports.export_year_handoff" => {
            if let Value::Dict(fields) = raw {
                let mut unknown: Vec<_> = fields
                    .iter()
                    .filter_map(|(k, _)| match k {
                        kassiber_pyjson::Key::Str(k)
                            if !matches!(k.as_str(), Some("year" | "draft" | "privacy_mode")) =>
                        {
                            Some(k.clone())
                        }
                        _ => None,
                    })
                    .collect();
                unknown.sort();
                if !unknown.is_empty() {
                    return Err(validation(
                        "ui.reports.export_year_handoff received unsupported arguments",
                    )
                    .with_details(dict([(
                        "unsupported",
                        Value::List(unknown.into_iter().map(Value::Str).collect()),
                    )])));
                }
            }
            if !matches!(value(raw, "year"), Value::Int(_)) {
                return Err(validation(
                    "ui.reports.export_year_handoff requires an integer year",
                ));
            }
            (
                "reports.export-year-handoff",
                format!("kassiber-year-handoff-{}", py_str(value(raw, "year"))),
                ".xlsx",
                "year_handoff",
            )
        }
        "ui.reports.export_wealth_pdf"
        | "ui.reports.export_wealth_xlsx"
        | "ui.reports.export_wealth_csv" => {
            let preview = execute_with_sources(conn, "reports.wealth", &args, sources)?;
            let as_of = value(&preview, "asOfDate").clone();
            if truthy(value(&preview, "isDraft")) {
                replace(&mut args, "draft", Value::Bool(true));
            }
            replace(&mut args, "as_of", as_of.clone());
            let (native, suffix) = match command {
                "ui.reports.export_wealth_pdf" => ("reports.export-wealth-pdf", ".pdf"),
                "ui.reports.export_wealth_xlsx" => ("reports.export-wealth-xlsx", ".xlsx"),
                _ => ("reports.export-wealth-csv", ".zip"),
            };
            let stem = format!("kassiber-wealth-{}", py_str(&as_of));
            (native, stem, suffix, "wealth")
        }
        "ui.reports.export_exit_tax_xlsx" | "ui.reports.export_exit_tax_pdf" => {
            // A draft export resolves its departure date through the writer's
            // draft-aware model; the strict read would refuse a blocked book.
            let departure = if draft_mode(&args) {
                let model = crate::exit_pdf::model(conn, &args, sources)?;
                value(value(&model, "report"), "departureDate").clone()
            } else {
                let report = execute_with_sources(conn, "reports.exit-tax", &args, sources)?;
                // Only mark the filename. Passing draft=true to the writer
                // would relax its independent checks on the final export.
                draft_filename = !xlsx && report_design::exit_pdf_draft(&report);
                value(&report, "departureDate").clone()
            };
            replace(&mut args, "departure_date", departure.clone());
            let pdf = command == "ui.reports.export_exit_tax_pdf";
            (
                if pdf {
                    "reports.export-exit-tax-pdf"
                } else {
                    "reports.export-exit-tax-xlsx"
                },
                format!("kassiber-exit-tax-{}", py_str(&departure)),
                if pdf { ".pdf" } else { ".xlsx" },
                "exit_tax",
            )
        }
        "ui.source_funds.export_pdf" => {
            if !matches!(value(raw, "case"), Value::Null | Value::Str(_)) {
                return Err(validation(
                    "ui.source_funds.export_pdf case must be a string",
                ));
            }
            (
                "reports.export-source-funds-pdf",
                "kassiber-source-funds".into(),
                ".pdf",
                "source_funds",
            )
        }
        "ui.reports.export_austrian_e1kv_pdf" => {
            snapshot_flag(command, raw)?;
            (
                "reports.export-austrian-e1kv-pdf",
                format!("kassiber-austrian-e1kv-{}", py_str(value(raw, "year"))),
                ".pdf",
                "austrian_e1kv",
            )
        }
        "ui.reports.export_austrian_e1kv_xlsx" => (
            "reports.export-austrian-e1kv-xlsx",
            format!("kassiber-austrian-e1kv-{}", py_str(value(raw, "year"))),
            ".xlsx",
            "austrian_e1kv",
        ),
        "reports.export-austrian-e1kv-csv" | "ui.reports.export_austrian_e1kv_csv" => (
            "reports.export-austrian-e1kv-csv",
            format!("kassiber-austrian-e1kv-{}-csv", py_str(value(raw, "year"))),
            "",
            "austrian_e1kv",
        ),
        "ui.reports.export_capital_gains_csv" => {
            if draft {
                return Err(validation(
                    "Capital-gains CSV does not support draft exports; resolve blockers or export a draft PDF/XLSX/wealth statement instead.",
                ));
            }
            let year = value(raw, "year");
            let stem = if matches!(year, Value::Null) {
                "kassiber-capital-gains".into()
            } else {
                format!("kassiber-capital-gains-{}", py_str(year))
            };
            (
                "reports.export-capital-gains-csv",
                stem,
                ".csv",
                "capital_gains",
            )
        }
        "transactions.export"
        | "ui.transactions.export_csv"
        | "ui.transactions.export_xlsx"
        | "ui.transactions.export_platform_csv" => {
            if desktop {
                let mut allowed = vec!["wallet", "wallets", "range", "from", "to", "timezone"];
                if command == "ui.transactions.export_platform_csv" {
                    allowed.push("platform");
                }
                if let Value::Dict(fields) = raw {
                    let mut unknown: Vec<_> = fields
                        .iter()
                        .filter_map(|(k, _)| match k {
                            kassiber_pyjson::Key::Str(k)
                                if !allowed.iter().any(|a| k.as_str() == Some(a)) =>
                            {
                                Some(k.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    unknown.sort();
                    if !unknown.is_empty() {
                        return Err(validation(format!(
                            "{command} received unsupported arguments"
                        ))
                        .with_details(dict([(
                            "unsupported",
                            Value::List(unknown.into_iter().map(Value::Str).collect()),
                        )])));
                    }
                }
                if command == "ui.transactions.export_platform_csv"
                    && !matches!(value(raw, "platform"), Value::Str(_))
                {
                    return Err(validation(format!("{command} requires a platform")));
                }
                replace(&mut args, "wallets", wallet_args(command, raw)?);
                for name in ["range", "from", "to", "timezone"] {
                    let v = value(raw, name);
                    if !matches!(v, Value::Null | Value::Str(_)) {
                        return Err(validation(format!("{command} {name} must be a string")));
                    }
                    if matches!(v,Value::Str(v) if v.as_str().is_some_and(|v| kassiber_pytext::strip(v).is_empty()))
                    {
                        return Err(validation(format!("{command} {name} must not be empty")));
                    }
                }
            } else {
                if !["csv", "xlsx", "cointracking-csv", "blockpit-csv"]
                    .contains(&text(raw, "export_format").as_str())
                {
                    return Err(AppError::new(
                        "not_implemented",
                        "This transaction export format is not implemented in the Rust backend yet",
                    ));
                }
                let period = value(raw, "period");
                let days = !matches!(value(raw, "from_day"), Value::Null)
                    || !matches!(value(raw, "to_day"), Value::Null);
                replace(
                    &mut args,
                    "range",
                    if truthy(period) {
                        s(py_str(period).replace('-', "_"))
                    } else {
                        Value::Null
                    },
                );
                replace(&mut args, "from", value(raw, "from_day").clone());
                replace(&mut args, "to", value(raw, "to_day").clone());
                // Python ignores a timezone alone on the CLI.
                if matches!(period, Value::Null) && !days {
                    replace(&mut args, "timezone", Value::Null);
                }
            }
            let profile = if command == "ui.transactions.export_platform_csv"
                && ["range", "from", "to", "timezone"]
                    .iter()
                    .any(|key| !matches!(value(raw, key), Value::Null))
            {
                kassiber_setup::references::scope(conn, &args)?.1
            } else {
                profile.clone()
            };
            if let Some(range) = range(conn, &profile, &args, sources)? {
                range_label = Some(
                    range
                        .label()
                        .map_err(|e| AppError::new("internal_error", e))?,
                );
                replace(&mut args, "export_range", range.payload()?);
            }
            let platform = if command == "ui.transactions.export_platform_csv" {
                Some(platform_csv::platform(value(raw, "platform"))?)
            } else if command == "transactions.export" {
                match text(raw, "export_format").as_str() {
                    "cointracking-csv" => Some("cointracking"),
                    "blockpit-csv" => Some("blockpit"),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(platform) = platform {
                replace(&mut args, "platform", s(platform));
            }
            let stem = format!(
                "{}{}",
                platform
                    .map(|p| format!("kassiber-{p}"))
                    .unwrap_or_else(|| "kassiber-transactions".into()),
                range_label.map(|l| format!("-{l}")).unwrap_or_default()
            );
            (
                if platform.is_some() {
                    "reports.export-platform-csv"
                } else if xlsx {
                    "reports.export-transactions-xlsx"
                } else {
                    "reports.export-transactions-csv"
                },
                stem,
                if xlsx { ".xlsx" } else { ".csv" },
                "transactions",
            )
        }
        _ => {
            return Err(AppError::new(
                "not_implemented",
                format!("{command} is not implemented in the Rust backend yet"),
            ))
        }
    };
    // After the request itself is known to be valid.
    if desktop && !draft {
        quarantines(conn, &profile, command, raw, sources)?;
    }
    Ok(Resolved {
        draft_filename: draft_filename || draft_mode(&args),
        native,
        args,
        stem,
        suffix,
        scope,
        xlsx,
    })
}

/// Desktop print preview only accepts the options its PDF forms expose.
/// There is no filesystem target, completion marker, or general command dispatch.
pub(super) fn preview_layout(
    conn: &Connection,
    request: &Value,
    sources: &dyn Sources,
) -> Result<Value> {
    let invalid = || validation("Invalid PDF preview options or page");
    let Value::Int(number) = value(request, "page") else {
        return Err(invalid());
    };
    let page = usize::try_from(number)
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(invalid)?;
    let options = value(request, "options");
    let Value::Dict(fields) = options else {
        return Err(invalid());
    };
    if !matches!(request, Value::Dict(v) if v.len() == 3) {
        return Err(invalid());
    }
    if text(request, "report") == "transaction_confirmation" {
        if page != 1 {
            return Err(invalid());
        }
        return Ok(report_design::confirmation::render(conn, options, sources)?.preview());
    }
    if text(request, "report") == "source_funds" {
        if fields.len() != 2 {
            return Err(invalid());
        }
        let expected = value(options, "fingerprint");
        source_funds_review::require_fingerprint(expected)?;
        let review = source_funds_review::execute(
            conn,
            "ui.source_funds.review_context",
            value(options, "review"),
        )?;
        if expected != value(&review, "review_fingerprint")
            || truthy(value(&review, "scope_truncated"))
        {
            return Err(AppError::new(
                "source_funds_review_stale",
                "Review the current selection again",
            ));
        }
        let mut report = value(&review, "report").clone();
        if !truthy(value(value(&report, "explain_gates"), "exportable")) {
            return Err(AppError::new(
                "export_blocked",
                "Resolve open questions before previewing",
            ));
        }
        source_funds_svg::attach(&mut report)?;
        let hash = source_funds_pdf::snapshot_hash(&report)?;
        let model = dict([
            ("report", report),
            ("snapshot_hash", s(hash)),
            ("generated_at", s(sources.now(conn)?)),
        ]);
        return report_design::preview(&report_design::source_funds(&model), page, &model);
    }
    let (kind, allowed): (&str, &[&str]) = match text(request, "report").as_str() {
        "full" => ("ui.reports.export_pdf", &[]),
        "austrian_e1kv" => (
            "ui.reports.export_austrian_e1kv_pdf",
            &["year", "include_snapshot"],
        ),
        "summary" => (
            "ui.reports.export_summary_pdf",
            &["year", "start", "end", "wallets", "include_snapshot"],
        ),
        "wealth" => (
            "ui.reports.export_wealth_pdf",
            &[
                "as_of",
                "include_regime",
                "include_valuation",
                "include_wallets",
                "wallets",
            ],
        ),
        "exit_tax" => (
            "ui.reports.export_exit_tax_pdf",
            &["departure_date", "destination"],
        ),
        _ => return Err(invalid()),
    };
    for (key, v) in fields {
        let kassiber_pyjson::Key::Str(key) = key else {
            return Err(invalid());
        };
        let key = key.as_str().ok_or_else(invalid)?;
        if !(allowed.contains(&key) || matches!(key, "draft" | "privacy_mode"))
            || !match key {
                "year" => matches!(v, Value::Int(_)),
                "as_of" | "start" | "end" | "departure_date" | "destination" => {
                    matches!(v, Value::Str(_))
                }
                "wallets" => {
                    matches!(v, Value::List(items) if items.iter().all(|i| matches!(i, Value::Str(_))))
                }
                _ => matches!(v, Value::Bool(_)),
            }
        {
            return Err(invalid());
        }
    }
    let Resolved { native, args, .. } = resolve(conn, kind, options, sources)?;
    let (workspace, profile) = kassiber_setup::references::scope(conn, &args)?;
    let (model, document) = match native {
        "reports.export-exit-tax-pdf" => exit_pdf::pdf_document(conn, &args, sources)?,
        "reports.export-wealth-pdf" => wealth::pdf_document(conn, &args, sources)?,
        "reports.export-summary-pdf" => report_design::summary_document(conn, &args, sources)?,
        "reports.export-pdf" | "reports.export-austrian-e1kv-pdf" => {
            artifact_csv::admit_context(conn, &profile, &args)?;
            if native == "reports.export-pdf" {
                full_pdf::pdf_document(conn, &workspace, &profile, &args, sources)?
            } else {
                austrian_pdf::pdf_document(conn, &workspace, &profile, &args, sources)?
            }
        }
        _ => return Err(invalid()),
    };
    report_design::preview(&document, page, &model)
}

/// Runs `operation` in the short write transaction every export uses.
pub fn admitted<T>(conn: &Connection, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    export::admitted(conn, operation)
}

/// A proof report always covers the active profile in full. Read private
/// operands in a short transaction, then recheck them at publication so
/// proving never holds the database write lock for minutes.
pub fn proof_snapshot<T>(
    conn: &Connection,
    operation: impl FnOnce(Value) -> Result<T>,
) -> Result<T> {
    export::admitted(conn, || {
        let (_, profile) = kassiber_setup::references::scope(conn, &dict::<&str>([]))?;
        freshness(conn, &profile)?;
        require_context(conn, &profile, false)?;
        if !crate::layer_reads::quarantines(conn, &text(&profile, "id"), None)?.is_empty() {
            return Err(validation(
                "Resolve all quarantines before exporting a Kassiber Proof",
            ));
        }
        operation(profile)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixed;
    impl Sources for Fixed {
        fn uuid(&self, _: &Connection) -> Result<String> {
            Ok("00000000-0000-0000-0000-000000000001".into())
        }
        fn now(&self, _: &Connection) -> Result<String> {
            Ok("2026-01-02T03:04:05Z".into())
        }
    }
    fn encode(v: &Value) -> String {
        kassiber_pyjson::dumps(
            v,
            &kassiber_pyjson::Options {
                sort_keys: true,
                separators: Some((",".into(), ":".into())),
                ..Default::default()
            },
        )
        .unwrap()
    }
    fn masked(v: &Value, kind: &str) -> Value {
        let layout = matches!(
            kind,
            "ui.reports.export_csv" | "ui.reports.export_austrian_e1kv_csv"
        );
        match v {
            Value::Dict(fields) => Value::Dict(
                fields
                    .iter()
                    .map(|(k, v)| {
                        let key = match k {
                            kassiber_pyjson::Key::Str(k) => k.as_str().unwrap_or_default(),
                            _ => "",
                        };
                        let hide = matches!(key, "content_sha256" | "bytes")
                            || (layout
                                && matches!(
                                    key,
                                    "sections" | "sheets" | "files" | "rows" | "file" | "filename"
                                ));
                        (
                            k.clone(),
                            if hide { s("<design>") } else { masked(v, kind) },
                        )
                    })
                    .collect(),
            ),
            Value::List(items) => Value::List(items.iter().map(|v| masked(v, kind)).collect()),
            other => other.clone(),
        }
    }
    fn files(root: &Path, at: &Path, out: &mut Vec<(String, Value)>) {
        if !at.exists() {
            return;
        }
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    s(String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned()),
                ));
            }
        }
    }
    /// The return covers its tax year; what the owner holds today is in the PDF on request only.
    #[test]
    fn the_austrian_pdf_shows_current_holdings_on_request_only() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        conn.execute_batch("UPDATE profiles SET tax_country='at' WHERE id='p'")
            .unwrap();
        let base = dict([("year", Value::Int(2025.into()))]);
        let (workspace, profile) = kassiber_setup::references::scope(conn, &base).unwrap();
        for (choice, shown) in [
            (None, false),
            (Some(Value::Null), false),
            (Some(Value::Bool(false)), false),
            (Some(Value::Bool(true)), true),
        ] {
            let mut args = base.clone();
            if let Some(choice) = choice {
                replace(&mut args, "include_snapshot", choice);
            }
            let (_, document) =
                austrian_pdf::pdf_document(conn, &workspace, &profile, &args, &Fixed).unwrap();
            let tables: Vec<_> = document
                .sections
                .iter()
                .flat_map(|section| &section.blocks)
                .filter_map(|block| match block {
                    report_design::Block::Table(table) => Some(table.id),
                    _ => None,
                })
                .collect();
            assert_eq!(tables.contains(&"holdings_by_wallet"), shown, "{args:?}");
            assert!(tables.contains(&"movements") && tables.contains(&"e1kv_kennzahlen"));
            let command = "reports.export-austrian-e1kv-pdf";
            let written = artifact_csv::prepare(conn, command, &args, &Fixed).unwrap();
            let sections = value(&written.metadata, "sections");
            assert_eq!(
                artifact_csv::list(sections).contains(&s("bestandsuebersicht")),
                shown
            );
            // The workbook and the CSV bundle keep their holdings table.
            let command = "reports.export-austrian-e1kv-csv";
            let bundle = artifact_csv::prepare(conn, command, &args, &Fixed).unwrap();
            assert!(bundle.files.iter().any(|f| f.name.contains("holdings")));
        }
        let mut args = base.clone();
        replace(&mut args, "include_snapshot", s("yes"));
        let kind = "ui.reports.export_austrian_e1kv_pdf";
        let error = resolve(conn, kind, &args, &Fixed).err().unwrap();
        assert_eq!(error.code, "validation");
    }

    #[test]
    fn portfolio_preview_and_direct_pdf_stay_scoped_even_with_names_hidden() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        conn.execute_batch("UPDATE profiles SET tax_country='at' WHERE id='p'")
            .unwrap();
        conn.execute_batch("DELETE FROM journal_quarantines")
            .unwrap();
        // Cold has a disposal in tax year 2025. Hot has separate income.
        for period in [
            r#""year":2025"#,
            r#""start":"2024-12-31T23:00:00Z","end":"2025-01-15T00:00:00Z""#,
        ] {
            for private in [true, false] {
                let args = kassiber_pytext::loads(&format!(
                    r#"{{"wallets":["cold"],"privacy_mode":{private},{period}}}"#
                ))
                .unwrap();
                let (model, doc) = report_design::summary_document(conn, &args, &Fixed).unwrap();
                assert!(!doc
                    .sections
                    .iter()
                    .any(|section| section.id == "country_at"));
                assert!(get(&model, "kennzahlen").is_none());
                let content = format!("{:?}", doc.sections);
                assert!(!content.contains("Hot"));
                assert_eq!(content.contains("Cold"), !private);
                let wallets = value(value(&model, "summary"), "wallets");
                assert!(
                    matches!(wallets,Value::List(v) if v.len()==1 && text(&v[0],"label")=="Cold")
                );
                let layout = preview_layout(
                    conn,
                    &dict([
                        ("report", s("summary")),
                        ("page", Value::Int(1.into())),
                        ("options", args.clone()),
                    ]),
                    &Fixed,
                )
                .unwrap();
                let mut args = args;
                replace(&mut args, "_comparison_page", Value::Bool(true));
                let direct = report_design::prepare_summary(conn, &args, &Fixed).unwrap();
                assert_eq!(int(&layout, "pages"), int(&direct.metadata, "pages"));
                assert!(int(&layout, "pages") > 0);
            }
        }
    }

    /// A quarantined transaction is missing from the figures, and the cost
    /// basis after it: final files wait, drafts and earlier years do not.
    #[test]
    fn final_reports_wait_for_quarantines_dated_up_to_their_end() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        conn.execute_batch("UPDATE profiles SET tax_country='at' WHERE id='p'")
            .unwrap();
        struct Counting(std::cell::Cell<u32>);
        impl Sources for Counting {
            fn uuid(&self, _: &Connection) -> Result<String> {
                self.0.set(self.0.get() + 1);
                Ok(format!("00000000-0000-0000-0000-{:012}", self.0.get()))
            }
            fn now(&self, conn: &Connection) -> Result<String> {
                Fixed.now(conn)
            }
        }
        let sources = Counting(Default::default());
        let run = |kind: &str, args: &str| {
            let args = kassiber_pytext::loads(args).unwrap();
            let command = format!("ui.reports.export_{kind}");
            execute(conn, &command, &args, &root.path().join("out"), &sources)
                .map_err(|error| error.code)
        };
        let refused = |kind: &str, args: &str| {
            assert_eq!(
                run(kind, args).unwrap_err(),
                "report_quarantined",
                "{kind} {args}"
            )
        };
        let written = |kind: &str, args: &str| {
            run(kind, args).unwrap_or_else(|code| panic!("{kind} {args}: {code}"));
        };
        // `no-tax`, 1 February 2025, belongs to 2025 and carries into 2026.
        for kind in [
            "austrian_e1kv_pdf",
            "austrian_e1kv_xlsx",
            "austrian_e1kv_csv",
            "capital_gains_csv",
        ] {
            refused(kind, r#"{"year":2025}"#);
            refused(kind, r#"{"year":2026}"#);
        }
        for kind in ["austrian_e1kv_pdf", "capital_gains_csv"] {
            written(kind, r#"{"year":2024}"#);
        }
        // These list today's holdings as well, which miss it.
        for kind in ["austrian_e1kv_xlsx", "austrian_e1kv_csv"] {
            refused(kind, r#"{"year":2024}"#);
        }
        for kind in ["pdf", "xlsx", "csv", "capital_gains_csv"] {
            refused(kind, "{}");
        }
        refused("summary_pdf", r#"{"year":2025}"#);
        refused("summary_pdf", r#"{"end":"2025-02-01T00:00:00Z"}"#);
        written("summary_pdf", r#"{"end":"2025-01-31T00:00:00Z"}"#);
        // Writers that ignore an end date cover the held transaction anyway.
        for kind in ["pdf", "xlsx", "csv", "capital_gains_csv"] {
            refused(kind, r#"{"end":"2025-01-31T00:00:00Z"}"#);
        }
        for kind in ["xlsx", "csv"] {
            refused(kind, r#"{"include_snapshot":"yes"}"#);
        }
        // Without an end the summary stops now, before a later transaction.
        refused("summary_pdf", "{}");
        let dated = |at: &str| {
            conn.execute_batch(&format!(
                "UPDATE transactions SET occurred_at='{at}' WHERE id='no-tax'"
            ))
            .unwrap()
        };
        dated("2027-02-01T00:00:00Z");
        written("summary_pdf", "{}");
        // The summary's last month is shown whole, past the end it names and
        // past the hour in which the Austrian year ends.
        dated("2025-02-20T00:00:00Z");
        refused("summary_pdf", r#"{"end":"2025-02-10T00:00:00Z"}"#);
        dated("2025-12-31T23:30:00Z");
        refused("summary_pdf", r#"{"year":2025}"#);
        written("austrian_e1kv_pdf", r#"{"year":2025}"#);
        dated("2025-02-01T00:00:00Z");
        // What the owner holds today needs every transaction.
        refused("summary_pdf", r#"{"year":2024,"include_snapshot":true}"#);
        for kind in ["austrian_e1kv_pdf", "austrian_e1kv_xlsx"] {
            written(kind, r#"{"year":2025,"draft":true}"#);
        }
        written("pdf", r#"{"draft":true}"#);

        // The refusal names the rows; the CLI and the preview refuse alike.
        let args = dict([("year", Value::Int(2025.into()))]);
        let target = root.path().join("cli.pdf");
        let mut cli = args.clone();
        replace(&mut cli, "file", s(target.to_str().unwrap()));
        let error =
            execute(conn, "reports.export-austrian", &cli, root.path(), &Fixed).unwrap_err();
        let details = error.details.unwrap();
        assert_eq!(
            (error.code.as_str(), int(&details, "count")),
            ("report_quarantined", 1)
        );
        let row = &artifact_csv::list(value(&details, "transactions"))[0];
        assert_eq!(
            (text(row, "transaction_ref"), text(row, "reason")),
            ("no-tax".into(), "missing_price".into())
        );
        assert!(!target.exists());
        let preview = dict([
            ("report", s("austrian_e1kv")),
            ("page", Value::Int(1.into())),
            ("options", args),
        ]);
        assert_eq!(
            preview_layout(conn, &preview, &Fixed).unwrap_err().code,
            "report_quarantined"
        );

        // Stale journals say so themselves: their quarantines may be gone.
        conn.execute_batch("UPDATE profiles SET last_processed_tx_count=9 WHERE id='p'")
            .unwrap();
        assert_eq!(run("pdf", "{}").unwrap_err(), "app_error");
        conn.execute_batch("UPDATE profiles SET last_processed_tx_count=4 WHERE id='p'")
            .unwrap();
        refused("pdf", "{}");

        // Without a time: a payment waiting for its block is in no period
        // yet, anything else could be in every one.
        let undated = |reason: &str| {
            conn.execute_batch(&format!(
                "UPDATE transactions SET occurred_at='1970-01-01T00:00:00Z' WHERE id='no-tax';
                 UPDATE journal_quarantines SET reason='{reason}'"
            ))
            .unwrap();
        };
        undated("pending_onchain_confirmation");
        written("austrian_e1kv_xlsx", r#"{"year":2025}"#);
        undated("missing_price");
        refused("austrian_e1kv_xlsx", r#"{"year":2024}"#);
    }

    /// One missing price can hold back everything after it: the refusal says
    /// so and names the cause first, wherever it falls in time.
    #[test]
    fn a_refusal_names_the_cause_before_the_rows_waiting_on_it() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        conn.execute_batch(
            r#"UPDATE profiles SET tax_country='at' WHERE id='p';
            UPDATE journal_quarantines SET reason='missing_spot_price';
            UPDATE transactions SET occurred_at='2024-12-30T12:00:00Z' WHERE id='out';
            INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
             ('out','ws','p','transfer_pair_dependency_blocked','{"blocked_by_transaction_ids":["no-tax"]}','fixed'),
             ('earn','ws','p','missing_spot_price','{}','fixed');"#,
        )
        .unwrap();
        let refusal = |year: i64| {
            let args = dict([("year", Value::Int(year.into()))]);
            let error = execute(
                conn,
                "ui.reports.export_austrian_e1kv_pdf",
                &args,
                root.path(),
                &Fixed,
            )
            .unwrap_err();
            assert_eq!(error.code, "report_quarantined");
            let details = error.details.unwrap();
            let named: Vec<_> = artifact_csv::list(value(&details, "transactions"))
                .iter()
                .map(|row| text(row, "transaction_ref"))
                .collect();
            (
                int(&details, "count"),
                value(&details, "cause_count").clone(),
                named.join(" "),
            )
        };
        assert_eq!(
            refusal(2025),
            (3, Value::Int(2.into()), "earn no-tax out".into())
        );
        // The cause is dated after this year, so the row stands for itself.
        assert_eq!(refusal(2024), (1, Value::Null, "out".into()));
    }

    /// The form says how many transactions the user left out, up to its last
    /// day. Duplicates Kassiber set aside are no gap and stay unmentioned.
    #[test]
    fn the_austrian_form_counts_what_the_user_left_out() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        conn.execute_batch("UPDATE profiles SET tax_country='at' WHERE id='p'")
            .unwrap();
        let (workspace, profile) =
            kassiber_setup::references::scope(conn, &dict::<&str>([])).unwrap();
        let shown = |year: i64| {
            let args = dict([("year", Value::Int(year.into()))]);
            let model = austrian_pdf::model(conn, &workspace, &profile, &args, &Fixed).unwrap();
            let count = value(
                value(value(&model, "report"), "data_quality"),
                "excluded_by_user",
            )
            .clone();
            let line = report_design::austrian(&model).sections[0]
                .blocks
                .iter()
                .find_map(|block| match block {
                    report_design::Block::Facts(facts) => {
                        facts.iter().find(|fact| fact.key == "excluded_by_user")
                    }
                    _ => None,
                })
                .map(|fact| format!("{}: {}", fact.label, fact.display.clone().unwrap()));
            (count, line)
        };
        // The book's excluded row was left out without the user.
        assert_eq!(shown(2026), (Value::Null, None));
        let edit = |id: &str, transaction: &str, reason: &str| {
            conn.execute_batch(&format!(
                "UPDATE transactions SET excluded=1 WHERE id='{transaction}';
                 INSERT INTO transaction_edit_events(id,workspace_id,profile_id,transaction_id,source,reason,changed_at) VALUES('{id}','ws','p','{transaction}','gui','{reason}','fixed');
                 INSERT INTO transaction_edit_fields(id,event_id,field,before_value,after_value) VALUES('f{id}','{id}','excluded','false','true')"
            ))
            .unwrap()
        };
        edit("1", "no-tax", "Not mine");
        for aside in [
            "Set aside: transaction in counts instead",
            "Auto-resolved: another wallet of this book holds the same transaction.",
            "Auto-resolved overlapping wallet sources: duplicate excluded.",
        ] {
            conn.execute_batch(
                "DELETE FROM transaction_edit_fields WHERE id='f2'; DELETE FROM transaction_edit_events WHERE id='2'",
            )
            .unwrap();
            edit("2", "out", aside);
            assert_eq!(shown(2024), (Value::Null, None), "{aside}");
        }
        for year in [2025, 2026] {
            assert_eq!(
                shown(year),
                (
                    Value::Int(1.into()),
                    Some(format!("Vom Nutzer ausgeschlossen: 1 (bis 31.12.{year})"))
                )
            );
        }
    }

    #[test]
    fn ordinary_exports_reject_proof_rendering_flags() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        for flag in ["_proof", "_proof_facts", "_comparison_page"] {
            let args = dict([(flag, Value::Bool(true))]);
            let error = execute_with_page(
                verify_qr::Verification::Compare,
                book.connection(),
                "ui.reports.export_pdf",
                &args,
                &root.path().join("exports"),
                &Fixed,
            )
            .unwrap_err();
            assert_eq!(error.code, "validation");
            assert!(error.message.contains("Reserved"));
            assert!(!root.path().join("exports").exists());
        }
    }

    #[test]
    fn exit_tax_exports_refuse_an_assumed_price() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        for kind in [
            "ui.reports.export_exit_tax_pdf",
            "ui.reports.export_exit_tax_xlsx",
        ] {
            let args = kassiber_envelope::dict([("assumed_btc_price", s("150000"))]);
            let err = execute(
                book.connection(),
                kind,
                &args,
                &root.path().join("exports"),
                &Fixed,
            )
            .unwrap_err();
            assert_eq!(err.code, "validation", "{kind}");
            assert!(err.message.contains("assumed_btc_price"), "{kind}");
            assert!(
                !root.path().join("exports").exists(),
                "{kind} wrote nothing"
            );
        }
    }
    #[test]
    fn managed_csv_export_requests_match_python() {
        let cases =
            kassiber_pytext::loads(include_str!("../tests/data/export_requests.json")).unwrap();
        for case in artifact_csv::list(&cases) {
            let root = tempfile::tempdir().unwrap();
            let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
            let conn = book.connection();
            conn.execute_batch(include_str!("../tests/data/book.sql"))
                .unwrap();
            conn.execute_batch(&text(case, "sql")).unwrap();
            let run = || {
                execute(
                    conn,
                    &text(case, "kind"),
                    value(case, "args"),
                    &root.path().join("exports"),
                    &Fixed,
                )
            };
            // Python wrote final files beside an unresolved transaction. The
            // recorded cases keep their figures once it is resolved.
            let mut result = run();
            if matches!(&result, Err(e) if e.code == "report_quarantined") {
                assert!(!root.path().join("exports").exists());
                conn.execute_batch("DELETE FROM journal_quarantines")
                    .unwrap();
                result = run();
            }
            let actual = match result {
                Ok(v) => dict([("ok", v)]),
                Err(e) => dict([(
                    "error",
                    dict([
                        ("code", s(e.code)),
                        ("message", s(e.message)),
                        ("hint", e.hint.map(s).unwrap_or(Value::Null)),
                        ("details", e.details.unwrap_or(Value::Null)),
                        ("retryable", Value::Bool(e.retryable)),
                    ]),
                )]),
            };
            // The CSVs are the shared design's machine format: their bytes,
            // hashes, file names and layout counts differ from Python's.
            let kind = text(case, "kind");
            assert_eq!(
                encode(&masked(&actual, &kind)).replace(root.path().to_str().unwrap(), "<root>"),
                encode(&masked(value(case, "expected"), &kind)),
                "{}",
                text(case, "name")
            );
            let Value::Dict(tables) = value(case, "tables") else {
                panic!()
            };
            for (table, expected) in tables {
                let kassiber_pyjson::Key::Str(table) = table else {
                    panic!()
                };
                let actual = Value::List(
                    rows(
                        conn,
                        &format!("SELECT * FROM {} ORDER BY 1,2,3", table.as_str().unwrap()),
                        [],
                    )
                    .unwrap(),
                );
                assert_eq!(
                    encode(&masked(&actual, &kind)),
                    encode(&masked(expected, &kind)),
                    "{}: {table:?}",
                    text(case, "name")
                );
            }
            let mut actual = Vec::new();
            files(root.path(), &root.path().join("exports"), &mut actual);
            let expected = match value(case, "files") {
                Value::Dict(files) => files.len(),
                _ => 0,
            };
            if kind != "ui.reports.export_austrian_e1kv_csv" {
                assert_eq!(actual.len(), expected, "{} files", text(case, "name"));
            } else {
                assert_eq!(
                    actual.is_empty(),
                    expected == 0,
                    "{} files",
                    text(case, "name")
                );
            }
            if matches!(
                kind.as_str(),
                "ui.reports.export_capital_gains_csv" | "ui.transactions.export_csv"
            ) {
                for (name, content) in &actual {
                    same_values(
                        &py_str(content),
                        &text(value(case, "files"), name),
                        &format!("{} {name}", text(case, "name")),
                    );
                }
            }
        }
    }

    /// RFC 4180 records; quoted cells may hold line breaks.
    fn records(text: &str) -> Vec<Vec<String>> {
        let mut records = Vec::new();
        let mut record = Vec::new();
        let mut cell = String::new();
        let mut quoted = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, quoted) {
                ('"', true) if chars.peek() == Some(&'"') => {
                    cell.push('"');
                    chars.next();
                }
                ('"', _) => quoted = !quoted,
                (',', false) => record.push(std::mem::take(&mut cell)),
                ('\r', false) => (),
                ('\n', false) => {
                    record.push(std::mem::take(&mut cell));
                    records.push(std::mem::take(&mut record));
                }
                _ => cell.push(c),
            }
        }
        records
    }

    /// A machine-format CSV against Python's file: the same rows, and every
    /// column Python has (`amount` for `amount_btc`) equal by value, so the
    /// exact decimals match Python's floats.
    fn same_values(actual: &str, expected: &str, name: &str) {
        // Python's transaction file heads its columns with labels
        // (`Occurred At`); they name the same keys.
        let old: Vec<Vec<String>> = records(expected)
            .into_iter()
            .map(|r| {
                if r.first().is_some_and(|c| c == "Occurred At") {
                    r.iter()
                        .map(|c| c.to_lowercase().replace(' ', "_"))
                        .collect()
                } else {
                    r
                }
            })
            .collect();
        let start = old
            .iter()
            .position(|r| r.first().map(String::as_str) == Some("occurred_at"))
            .unwrap_or_else(|| panic!("{name}: no header in Python's file"));
        let old_rows: Vec<&Vec<String>> = old[start + 1..]
            .iter()
            .take_while(|r| !(r.len() == 1 && r[0].is_empty()))
            // Python writes a placeholder row where the new file has none.
            .filter(|r| !(r.len() == 1 && r[0] == "No rows in scope."))
            .collect();
        let new = records(actual);
        assert_eq!(new.len() - 1, old_rows.len(), "{name}: rows");
        for (row, before) in new[1..].iter().zip(old_rows) {
            for (column, value) in new[0].iter().zip(row) {
                let source = column.trim_end_matches("_btc");
                let Some(index) = old[start].iter().position(|h| h == source) else {
                    continue;
                };
                let was = &before[index];
                let equal = value == was
                    || matches!(
                        (value.parse::<f64>(), was.parse::<f64>()),
                        (Ok(a), Ok(b)) if a == b
                    );
                assert!(equal, "{name}: {column} {value:?} != {was:?}");
            }
        }
    }

    #[test]
    fn managed_csv_paths_do_not_overwrite_existing_actions() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("data"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../tests/data/book.sql"))
            .unwrap();
        let exports = root.path().join("exports");
        let args = dict::<&str>([]);
        let first = execute(conn, "ui.transactions.export_csv", &args, &exports, &Fixed).unwrap();
        let first_path = PathBuf::from(text(&first, "file"));
        let bytes = std::fs::read(&first_path).unwrap();
        let reserved = exports.join("reports/kassiber-transactions-20260102-030405-2.csv");
        std::fs::create_dir(&reserved).unwrap();
        let second = execute(conn, "ui.transactions.export_csv", &args, &exports, &Fixed).unwrap();
        assert_eq!(
            text(&second, "filename"),
            "kassiber-transactions-20260102-030405-3.csv"
        );
        assert_eq!(std::fs::read(first_path).unwrap(), bytes);
        assert!(reserved.is_dir());
    }
}
