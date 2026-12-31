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
        let mut target = resolve_target(conn, command, args, exports_root, sources, false)?;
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
    defer_directory: bool,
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
    let target = if desktop && defer_directory {
        managed_name(
            &exports_root.join("reports"),
            &stem,
            suffix,
            &now(conn, sources)?.0,
        )
    } else if desktop {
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
        prover: Option<kassiber_verify::helper::Prover>,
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
        wallet_basis: Option<&ProofBasis>,
    ) -> Result<Pending<'a>> {
        admitted_only(conn)?;
        let mut target = resolve_target(conn, command, args, root, sources, true)?;
        target.comparison(true);
        replace(&mut target.args, "_proof", Value::Bool(true));
        unused(&target.path)?;
        let prover = if let Some(facts) = facts {
            replace(&mut target.args, "_proof_facts", facts);
            None
        } else {
            Some(kassiber_verify::helper::Prover::report().map_err(failed)?)
        };
        let prepared = if target.native == "reports.export-xlsx" {
            artifact_xlsx::prepare(conn, target.native, &target.args, sources)?
        } else {
            artifact_csv::prepare_with_basis(
                conn,
                target.native,
                &target.args,
                sources,
                wallet_basis,
            )?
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
            prover,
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
        fn shows(&self, calculated: &serde_json::Value, year: Option<u16>) -> Result<()> {
            let [file] = self.prepared.files.as_slice() else {
                return Err(failed("Expected a single export file."));
            };
            if year.is_none()
                && file.bytes.starts_with(b"%PDF-")
                && calculated.get("figures").is_none()
            {
                return Err(failed("The financial rows are missing."));
            }
            report_design::replay::check_report(calculated, &self.code, &file.bytes)
                .map(|_| ())
                .map_err(failed)
        }

        pub fn prove(
            mut self,
            statement: Statement,
            private: &[u8],
            calculated: Option<&serde_json::Value>,
            stop: &dyn Fn() -> bool,
        ) -> Result<Proved<'a>> {
            if statement.code() != self.code {
                return Err(failed("The statement names another file."));
            }
            if stop() {
                return Err(AppError::new(
                    "proof_stopped",
                    kassiber_verify::helper::STOPPED,
                ));
            }
            let facts = get(&self.target.args, "_proof_facts");
            match (&statement, calculated, facts) {
                (Statement::Report { year, .. }, Some(totals), None) => {
                    self.shows(totals, *year)?
                }
                (Statement::Funds { .. } | Statement::Continuity { .. }, None, Some(_)) => {}
                _ => return Err(failed("The calculation does not match the report.")),
            }
            let proof = match self.prover.take() {
                Some(prover) => prover.prove(statement, private, stop),
                None => kassiber_verify::helper::prove(statement, private, stop),
            }
            .map_err(|message| match message.as_str() {
                kassiber_verify::helper::STOPPED => AppError::new("proof_stopped", message),
                kassiber_verify::helper::TOO_LARGE => AppError::new(
                    "proof_too_large",
                    "This is too much for one Kassiber Proof, so nothing was exported",
                )
                .with_hint("Export the report without a proof."),
                _ => failed(message),
            })?;
            let [file] = self.prepared.files.as_mut_slice() else {
                return Err(failed("Expected a single export file."));
            };
            // The same immutable file was replayed before proving. Bind it again
            // and require the complete result, including unrounded amounts.
            proof.matches(&file.bytes).map_err(failed)?;
            let result = proof.result().map_err(failed)?;
            if let Some(totals) = calculated {
                if totals != &result {
                    return Err(failed("The proof differs from the book calculation."));
                }
            } else if !facts.is_some_and(|page| funds_match(page, &proof.statement, &result)) {
                return Err(failed("The proof page does not show what was proven."));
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

    fn funds_match(page: &Value, statement: &Statement, result: &serde_json::Value) -> bool {
        let (deposit, vout, before, on) = match statement {
            Statement::Funds {
                deposit,
                vout,
                signed,
                ..
            } => {
                if get(page, "wallet_evidence").is_some() || result.get("wallet_evidence").is_some()
                {
                    return false;
                }
                (
                    deposit,
                    vout,
                    signed.as_ref().and_then(|s| s.before.as_deref()),
                    signed.as_ref().map(|s| s.on.as_str()),
                )
            }
            Statement::Continuity {
                deposit,
                vout,
                on,
                chain,
                ..
            } => {
                if text(page, "network") != chain.network {
                    return false;
                }
                let Some(evidence) = get(page, "wallet_evidence") else {
                    return false;
                };
                let flags = kassiber_custody::codec::to_json(evidence);
                if flags != result["wallet_evidence"]
                    || serde_json::from_value::<kassiber_verify::proof::WalletEvidence>(flags)
                        .is_err()
                {
                    return false;
                }
                (deposit, vout, None, on.as_deref())
            }
            Statement::Report { .. } => return false,
        };
        let Ok(mut id) = kassiber_verify::proof::hash(deposit) else {
            return false;
        };
        id.reverse();
        let day = |date: Option<&str>| date.map_or(Value::Null, kassiber_envelope::s);
        if text(page, "deposit") != kassiber_verify::proof::hex(&id)
            || value(page, "vout") != &Value::Int((*vout).into())
            || value(page, "before") != &day(before)
            || value(page, "signed_on") != &day(on)
        {
            return false;
        }
        let number = |key: &str| match value(page, key) {
            Value::Int(n) => u64::try_from(n.clone()).ok(),
            _ => None,
        };
        for key in ["sats", "transactions", "origins", "stated", "open"] {
            if !number(key).is_some_and(|n| result[key].as_u64() == Some(n)) {
                return false;
            }
        }
        // A signed cutoff replaces the oldest block year on the page.
        if before.is_some() {
            return result.get("since").is_some_and(serde_json::Value::is_null);
        }
        number("since")
            .and_then(|t| u32::try_from(t).ok())
            .and_then(|t| kassiber_rates::time::epoch(i64::from(t)))
            .and_then(|time| time.get(..4)?.parse::<u64>().ok())
            .is_some_and(|year| result["since"].as_u64() == Some(year))
    }

    impl Proved<'_> {
        /// The caller first compares what was proven with the book again, in
        /// the same transaction. Any other write in the meantime is fine.
        pub fn publish(self, conn: &Connection, sources: &dyn Sources) -> Result<Value> {
            admitted_only(conn)?;
            let p = self.pending;
            if p.target.desktop.is_some() {
                let root = p
                    .target
                    .path
                    .parent()
                    .ok_or_else(|| validation("Missing export folder"))?;
                std::fs::create_dir_all(root).map_err(|e| export::io_error(e, Some(root)))?;
            }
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

    #[test]
    fn funds_page_must_match_the_public_deposit_and_the_proven_dates() {
        use kassiber_verify::proof::{Programs, Signed, PROGRAMS};
        use serde_json::json;
        let statement = |signed| Statement::Funds {
            code: String::new(),
            chain: Programs(PROGRAMS).chain("mainnet").unwrap(),
            deposit: format!("01{}", "00".repeat(31)),
            vout: 0,
            signed,
        };
        let mut page = dict([
            ("deposit", s(format!("{}01", "00".repeat(31)))),
            ("vout", Value::Int(0.into())),
            ("sats", Value::Int(123.into())),
            ("transactions", Value::Int(2.into())),
            ("origins", Value::Int(1.into())),
            ("stated", Value::Int(0.into())),
            ("open", Value::Int(0.into())),
            ("since", Value::Int(1_704_067_199.into())),
            ("before", Value::Null),
            ("signed_on", Value::Null),
        ]);
        let mut result = json!({"sats":123, "transactions":2, "origins":1,
            "stated":0, "open":0, "since":2023});
        assert!(funds_match(&page, &statement(None), &result));
        let history = Statement::Continuity {
            code: String::new(),
            chain: Programs(PROGRAMS).chain("mainnet").unwrap(),
            deposit: format!("01{}", "00".repeat(31)),
            vout: 0,
            on: Some("2026-03-01".into()),
        };
        let mut history_page = page.clone();
        let flags = json!({"signed":true,"derived_only":true,"partial_multisig":false,"unmatched":false,"endpoints_signed":true});
        let mut history_result = result.clone();
        history_result["wallet_evidence"] = flags.clone();
        replace(
            &mut history_page,
            "wallet_evidence",
            kassiber_custody::codec::from_json(&flags).unwrap(),
        );
        replace(&mut history_page, "signed_on", s("2026-03-01"));
        replace(&mut history_page, "network", s("signet"));
        assert!(!funds_match(&history_page, &history, &history_result));
        replace(&mut history_page, "network", s("mainnet"));
        assert!(funds_match(&history_page, &history, &history_result));
        assert!(!funds_match(&history_page, &statement(None), &result));
        assert!(!funds_match(&page, &history, &history_result));
        for (key, flag) in flags.as_object().unwrap() {
            let mut changed = history_result.clone();
            changed["wallet_evidence"][key] = json!(!flag.as_bool().unwrap());
            assert!(!funds_match(&history_page, &history, &changed), "{key}");
        }
        replace(&mut history_page, "before", s("2021-03-01"));
        assert!(!funds_match(&history_page, &history, &history_result));
        replace(&mut page, "since", Value::Int(1_704_067_200.into()));
        assert!(!funds_match(&page, &statement(None), &result));
        let signed = statement(Some(Signed {
            before: Some("2025-01-01".into()),
            on: "2026-03-01".into(),
        }));
        replace(&mut page, "before", s("2025-01-01"));
        replace(&mut page, "signed_on", s("2026-03-01"));
        assert!(!funds_match(&page, &signed, &result));
        result["since"] = json!(null);
        assert!(funds_match(&page, &signed, &result));
        for key in [
            "deposit",
            "vout",
            "before",
            "signed_on",
            "sats",
            "transactions",
            "origins",
            "open",
            "stated",
        ] {
            let mut changed = page.clone();
            replace(&mut changed, key, Value::Null);
            assert!(!funds_match(&changed, &signed, &result), "{key}");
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
                full_pdf::pdf_document(conn, &workspace, &profile, &args, sources, None)?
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
            let result = execute(
                conn,
                &text(case, "kind"),
                value(case, "args"),
                &root.path().join("exports"),
                &Fixed,
            );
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
