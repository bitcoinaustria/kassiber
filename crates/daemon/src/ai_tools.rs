//! The AI read executor's host (`kassiber-ai`): database work runs here, on
//! the request loop, against the open book (`_run_on_daemon_main_thread` and
//! `_drain_daemon_main_thread_tasks`), and each read reaches the same native
//! family the desktop kind uses, without the desktop's pre-request
//! maintenance. Chat (R6-7, `ai_chat.rs`) drives it from its worker through
//! request-loop tasks; the test-harness kinds `test.ai_tool` and
//! `test.ai_auto_read` drive it directly.

use std::path::Path;

use kassiber_ai::executor::Book as AiBook;
#[cfg(feature = "test-kinds")]
use kassiber_ai::executor::ReadHost;
use kassiber_ai::executor::{JobReply, JobStep, Maintenance};
use kassiber_ai::ToolError;
use kassiber_envelope::{s, AppError};
use kassiber_pyjson::Value;

use crate::Daemon;

/// The daemon as the executor's request loop.
#[cfg(feature = "test-kinds")]
pub(crate) struct Host<'a> {
    pub(crate) daemon: &'a mut Daemon,
}

/// `core_document_import.read_document(provider, ...)` with the product's
/// egress gate, on the calling thread.
pub(crate) fn read_document(
    provider: &Value,
    source_file: &str,
    pages: &Value,
    expected_fiat_currency: Option<&str>,
) -> Result<(Value, Option<String>), ToolError> {
    kassiber_wallets::file_import::document::Providers::system()
        .read_document(provider, source_file, pages, expected_fiat_currency)
        .map(|(draft, detected)| (draft, detected.map(str::to_owned)))
        .map_err(tool_error)
}

#[cfg(feature = "test-kinds")]
impl ReadHost for Host<'_> {
    fn read_document(
        &mut self,
        provider: &Value,
        source_file: &str,
        pages: &Value,
        expected_fiat_currency: Option<&str>,
    ) -> Result<(Value, Option<String>), ToolError> {
        read_document(provider, source_file, pages, expected_fiat_currency)
    }
    fn on_request_loop(
        &mut self,
        work: &mut dyn FnMut(&mut dyn AiBook) -> Result<Value, ToolError>,
    ) -> Result<Value, ToolError> {
        if self.daemon.book.is_none() {
            match self.daemon.open(None, false) {
                Ok(()) => {}
                Err(error) if error.code == "passphrase_required" => {
                    return Err(AppError::new(
                        "passphrase_required",
                        "database is locked; unlock the daemon before running AI tools",
                    )
                    .into());
                }
                Err(error) => return Err(tool_error(error)),
            }
        }
        work(&mut HostBook {
            daemon: &mut *self.daemon,
        })
    }
}

pub(crate) struct HostBook<'a> {
    pub(crate) daemon: &'a mut Daemon,
}

/// Python's executor turns non-`AppError` exceptions into a generic
/// `tool_error`; native code reports those as `internal_error`.
pub(crate) fn tool_error(error: AppError) -> ToolError {
    if error.sqlite_origin && (error.message.contains("locked") || error.message.contains("busy")) {
        return ToolError::Busy;
    }
    if error.code == "internal_error" {
        return ToolError::Unexpected;
    }
    ToolError::App(error)
}

fn resolved(path: &Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl AiBook for HostBook<'_> {
    /// Detached inputs and publication for terminal local programs only.
    fn calculation_quotes(&mut self, pair: &str, times: &[String]) -> Result<Value, ToolError> {
        self.daemon
            .book_mut()
            .map_err(tool_error)?
            .calculation_quotes(pair, times)
            .map_err(tool_error)
    }
    fn save_calculation(
        &mut self,
        version: &str,
        format: &str,
        rows: &[Vec<String>],
    ) -> Result<String, ToolError> {
        self.daemon
            .book_mut()
            .map_err(tool_error)?
            .save_calculation(version, format, rows)
            .map_err(tool_error)
    }
    fn revision(&mut self) -> Result<String, ToolError> {
        self.daemon
            .book_mut()
            .map_err(tool_error)?
            .revision()
            .map_err(tool_error)?
            .ok_or(ToolError::Unexpected)
    }
    fn before_write(&mut self) -> Result<Option<String>, ToolError> {
        self.daemon
            .book_mut()
            .map_err(tool_error)?
            .ai_checkpoint()
            .map_err(tool_error)
    }
    fn database_in_scope(&mut self, data_root: &str) -> Result<bool, ToolError> {
        let facts = self
            .daemon
            .book_mut()
            .map_err(tool_error)?
            .status_facts()
            .map_err(tool_error)?;
        let expected = kassiber_paths::resolve_database_path(Path::new(data_root));
        Ok(resolved(&expected) == resolved(Path::new(&facts.paths.database)))
    }

    fn context(&mut self) -> Result<(Value, Value), ToolError> {
        let context = self
            .daemon
            .book_mut()
            .map_err(tool_error)?
            .context()
            .map_err(tool_error)?;
        Ok((s(context.workspace_id), s(context.profile_id)))
    }

    fn maintain_for_read(&mut self, sync_attempted: bool) -> Result<Maintenance, ToolError> {
        let (auto_sync, journals) = self
            .daemon
            .book_mut()
            .map_err(tool_error)?
            .maintain_for_ai_read(sync_attempted)
            .map_err(tool_error)?;
        Ok(Maintenance {
            auto_sync,
            journals,
        })
    }

    fn read(
        &mut self,
        kind: &str,
        arguments: &Value,
        authored_source: &'static str,
    ) -> Result<Value, ToolError> {
        // Bank evidence inside any report-shaped result is projected for
        // the assistant (docs/reference/bank-statements.md#privacy).
        let value =
            native_read(self.daemon, kind, arguments, authored_source).map_err(tool_error)?;
        Ok(kassiber_transactions::bank_statements::ai_project_bank_evidence(&value))
    }

    fn tax_summary(&mut self, args: &Value, sync: Option<&Value>) -> Result<Value, ToolError> {
        let summary = self
            .daemon
            .book_mut()
            .map_err(tool_error)?
            .tax_summary_for_ai(args, sync)
            .map_err(tool_error)?;
        Ok(kassiber_transactions::bank_statements::ai_project_bank_evidence(&summary))
    }

    fn report_blockers(&mut self, auto_sync: Option<&Value>) -> Result<Value, ToolError> {
        self.daemon
            .book_mut()
            .map_err(tool_error)?
            .report_blockers(auto_sync)
            .map_err(tool_error)
    }

    fn analyze_file(&mut self, source_file: &str, arguments: &Value) -> Result<Value, ToolError> {
        crate::onboarding::analyze_source(source_file, arguments).map_err(tool_error)
    }

    fn workbook(
        &mut self,
        view: kassiber_ai::workbook::View,
        source_file: &str,
        arguments: &Value,
        full_access: bool,
    ) -> Result<Value, ToolError> {
        workbook_view(
            view,
            source_file,
            arguments,
            full_access,
            |access, against| {
                let book = self.daemon.book_mut()?;
                let (_, profile_id) = book.resolve_scope(None, None)?;
                book.workbook_match(kassiber_wallets::file_import::workbook::matching::Request {
                    profile_id: &profile_id,
                    source_file,
                    arguments,
                    access,
                    against,
                })
            },
        )
        .map_err(tool_error)
    }

    fn workbook_action(
        &mut self,
        action: kassiber_ai::workbook::Action,
        path: &str,
        args: &Value,
        full: bool,
    ) -> Result<Value, ToolError> {
        use kassiber_wallets::file_import::workbook::Access;
        let access = if full {
            Access::Full
        } else {
            Access::Restricted
        };
        self.daemon
            .book_mut()
            .map_err(tool_error)?
            .workbook_action(action, path, args, access)
            .map_err(tool_error)
    }
    fn attachment_import(
        &mut self,
        source_file: &str,
        request: &Value,
        expected: Option<&Value>,
    ) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        let (_, profile_id) = book.resolve_scope(None, None).map_err(tool_error)?;
        book.attachment_import(
            kassiber_wallets::file_import::attachment::AttachmentImport {
                profile_id: &profile_id,
                source_file,
                request,
                expected,
            },
        )
        .map_err(tool_error)
    }

    fn document_reader(&mut self, provider: &Value) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        let (workspace_id, profile_id) = book.resolve_scope(None, None).map_err(tool_error)?;
        let fiat = book
            .document_target(&profile_id, None)
            .map_err(tool_error)?
            .fiat_currency;
        let provider = book.document_reader(provider).map_err(tool_error)?;
        Ok(kassiber_envelope::dict([
            ("workspace_id", s(workspace_id)),
            ("profile_id", s(profile_id)),
            ("fiat_currency", s(fiat)),
            ("provider", provider),
        ]))
    }

    fn store_document_draft(
        &mut self,
        token: &str,
        draft: &Value,
        provider: &Value,
        detected: Option<&str>,
    ) -> Result<String, ToolError> {
        if let Some(detected) = detected {
            let text = |key| {
                kassiber_envelope::get(provider, key)
                    .map(kassiber_envelope::py_str)
                    .unwrap_or_default()
            };
            self.daemon
                .book_mut()
                .map_err(tool_error)?
                .ai_chat(kassiber_ai::chat::store::Op::RecordDetectedFormat {
                    provider: &text("name"),
                    base_url: &text("base_url"),
                    detected,
                })
                .map_err(tool_error)?;
        }
        let (workspace_id, profile_id) = self.daemon.document_scope().map_err(tool_error)?;
        let data_root = self.daemon.data_root.clone();
        self.daemon
            .document_sessions
            .create_preview(
                token,
                draft.clone(),
                &crate::documents_import::Scope {
                    workspace_id: &workspace_id,
                    profile_id: &profile_id,
                    data_root: &data_root,
                },
            )
            .map_err(tool_error)
    }

    fn document_import(
        &mut self,
        draft: &str,
        request: &Value,
        expected: Option<&Value>,
    ) -> Result<Value, ToolError> {
        let (workspace_id, profile_id) = self.daemon.document_scope().map_err(tool_error)?;
        let data_root = self.daemon.data_root.clone();
        let session = self
            .daemon
            .document_sessions
            .preview_for_import(
                draft,
                &crate::documents_import::Scope {
                    workspace_id: &workspace_id,
                    profile_id: &profile_id,
                    data_root: &data_root,
                },
            )
            .map_err(tool_error)?;
        let empty = kassiber_envelope::dict::<&str>([]);
        let payload = self
            .daemon
            .book_mut()
            .map_err(tool_error)?
            .document_chat_import(
                kassiber_wallets::file_import::document_chat::DocumentChatImport {
                    profile_id: &profile_id,
                    data_root: Path::new(&data_root),
                    source_file: &session.source_file,
                    draft: session.draft.as_ref().unwrap_or(&empty),
                    request,
                    expected,
                },
            )
            .map_err(tool_error)?;
        if expected.is_some() {
            self.daemon.document_sessions.consume(draft);
        }
        Ok(payload)
    }

    fn egress_ledger(&mut self, after_id: i64, limit: i64) -> Result<Value, ToolError> {
        Ok(crate::diagnostics::ledger_counts(after_id, limit))
    }

    fn mutate(
        &mut self,
        kind: &str,
        arguments: &Value,
        authored_source: &'static str,
    ) -> Result<Value, ToolError> {
        let value =
            native_mutate(self.daemon, kind, arguments, authored_source).map_err(tool_error)?;
        Ok(kassiber_transactions::bank_statements::ai_project_bank_evidence(&value))
    }

    fn price_history(&mut self, step: JobStep<'_>) -> Result<JobReply, ToolError> {
        self.daemon.assistant_prices(step).map_err(tool_error)
    }

    fn proof_export(&mut self, kind: &str, step: JobStep<'_>) -> Result<JobReply, ToolError> {
        let project =
            |value| kassiber_transactions::bank_statements::ai_project_bank_evidence(&value);
        match self.daemon.assistant_proof(kind, step) {
            Ok(JobReply::Ready(value)) => Ok(JobReply::Ready(project(value))),
            reply => reply.map_err(tool_error),
        }
    }
    fn maintenance_run(
        &mut self,
        arguments: &Value,
        sync_attempted: bool,
    ) -> Result<(Value, Option<Value>), ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        crate::settings::run_as(book.as_mut(), Some(arguments), sync_attempted).map_err(tool_error)
    }

    fn custody_assisted_write(
        &mut self,
        kind: &str,
        arguments: &Value,
        audit: &Value,
    ) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        book.custody_ai_write(audit, &mut |book| {
            crate::transfers::execute_as(book, kind, Some(arguments), "ai_tool")
        })
        .map_err(tool_error)
    }

    fn profile_fiat_currency(&mut self) -> Result<String, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        let (_, profile_id) = book.resolve_scope(None, None).map_err(tool_error)?;
        Ok(book
            .document_target(&profile_id, None)
            .map_err(tool_error)?
            .fiat_currency)
    }

    fn import_runs(
        &mut self,
        request: kassiber_ai::import_runs::ImportRuns<'_>,
    ) -> Result<Value, ToolError> {
        use kassiber_ai::import_runs::ImportRuns;
        let book = self.daemon.book_mut().map_err(tool_error)?;
        match request {
            ImportRuns::List(arguments) => crate::imports::list(book.as_mut(), arguments, false),
            request => book.resolve_scope(None, None).and_then(|(_, profile_id)| {
                use kassiber_imports::Operation;
                book.import_runs(match request {
                    ImportRuns::Review(batch) => Operation::Plan {
                        profile_id,
                        batch: batch.to_owned(),
                    },
                    ImportRuns::Rollback(batch, digest) => Operation::Rollback {
                        profile_id,
                        batch: batch.to_owned(),
                        plan_digest: digest.to_owned(),
                    },
                    ImportRuns::InputVersion => Operation::InputVersion { profile_id },
                    ImportRuns::List(_) => unreachable!(),
                })
            }),
        }
        .map_err(|mut error| {
            // A local Undo dialog can link to an edited transaction. Keep
            // that navigation target out of provider and MCP errors.
            if error.code == "inbox_undo_unavailable" {
                if let Some(Value::Dict(fields)) = &mut error.details {
                    fields.retain(|(key, _)| *key != kassiber_pyjson::Key::from("transaction_id"));
                }
            }
            tool_error(error)
        })
    }

    fn dataset_preview(&mut self, arguments: &Value) -> Result<Value, ToolError> {
        let runtime = std::sync::Arc::clone(&self.daemon.analysis);
        let book = self.daemon.book_mut().map_err(tool_error)?;
        book.chain_analysis_dataset_preview(arguments, &runtime)
            .map_err(tool_error)
    }

    fn review(
        &mut self,
        kind: &str,
        arguments: &Value,
        full_access: bool,
    ) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        crate::review::execute_as(book.as_mut(), kind, Some(arguments), "ai_tool", full_access)
            .map_err(tool_error)
    }

    fn review_consent_preview(
        &mut self,
        arguments: &Value,
        full_access: bool,
    ) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        crate::review::consent_preview(book.as_mut(), arguments, full_access).map_err(tool_error)
    }

    fn append_custody_audit(&mut self, audit: &Value) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        book.append_custody_ai_audit(audit).map_err(tool_error)
    }

    fn active_profile(&mut self) -> Result<String, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        Ok(book.resolve_scope(None, None).map_err(tool_error)?.1)
    }

    fn decode_analysis_references(
        &mut self,
        profile: &str,
        arguments: &Value,
    ) -> Result<Value, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        book.chain_analysis_decode_ai_args(profile, arguments)
            .map_err(tool_error)
    }

    fn issue_analysis_reference(
        &mut self,
        profile: &str,
        value: &str,
    ) -> Result<String, ToolError> {
        let book = self.daemon.book_mut().map_err(tool_error)?;
        let issued = book
            .chain_analysis_issue_ai_references(profile, &[value.to_owned()])
            .map_err(tool_error)?;
        issued.into_iter().next().ok_or(ToolError::Unexpected)
    }
}

/// One native write for an AI call, through the route the desktop uses, with
/// the AI-path parameters Python's `_execute_mutating_ai_tool` passes.
fn native_mutate(
    daemon: &mut Daemon,
    kind: &str,
    args: &Value,
    source: &'static str,
) -> Result<Value, AppError> {
    if kind == "ui.attachments.add" {
        if let Some(Value::Str(file)) = kassiber_envelope::get(args, "file") {
            let path = kassiber_envelope::py_str(&Value::Str(file.clone()));
            return kassiber_wallets::file_import::attachment::with_checked_table(
                &path,
                |checked| {
                    let mut args = args.clone();
                    kassiber_envelope::set(&mut args, "file", s(checked));
                    crate::attachments::execute(daemon.book_mut()?.as_mut(), kind, Some(&args))
                },
            );
        }
    }
    match kind {
        "ui.wallets.sync" => return ai_wallets_sync(daemon, args),
        // Internal target of the consented report tool. Keep the desktop
        // preview and its document bytes out of the AI tool catalog.
        "ui.reports.export_transaction_confirmation_pdf"
        | kassiber_ai::mutate::E1KV_ALL
        | kassiber_ai::mutate::ANNUAL_ALL
        | kassiber_ai::mutate::ANNUAL_PDF
        | kassiber_ai::mutate::ANNUAL_CSV
        | kassiber_ai::mutate::FULL_ALL
        | kassiber_ai::mutate::EXIT_ALL
        | kassiber_ai::mutate::WEALTH_ALL => {
            return daemon.book_mut()?.reports(kind, args);
        }
        "ui.journals.process" => {
            // `_journals_refresh_payload(conn, auto_pair=False)`.
            if daemon.freshness_requests.running() {
                return Err(crate::freshness::busy());
            }
            let book = daemon.book_mut()?;
            let context = book.context()?;
            let cancel = kassiber_wallets::scan::Cancellation::default();
            let result = book.refresh_journals(&context, false, false, &cancel, &mut |_| Ok(()))?;
            let payload = result.payload().clone();
            result.after_reply()?;
            return Ok(payload);
        }
        "ui.journals.quarantine.resolve" => {
            return daemon.book_mut()?.journal_view_as(kind, Some(args), source);
        }
        "ui.maintenance.configure" => {
            return crate::settings::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
        }
        _ => {}
    }
    if kind == "ui.profiles.settings" || crate::checkpoints::KINDS.contains(&kind) {
        // Balance checkpoints: the book service, which checks the
        // expected_input_version the AI tool passes.
        return daemon.book_mut()?.service(kind, args);
    }
    if crate::review::KINDS.contains(&kind) {
        // AI review calls reach `HostBook::review`; restricted otherwise.
        return crate::review::execute_as(
            daemon.book_mut()?.as_mut(),
            kind,
            Some(args),
            source,
            false,
        );
    }
    if crate::transfers::KINDS.contains(&kind) {
        return crate::transfers::execute_as(daemon.book_mut()?.as_mut(), kind, Some(args), source);
    }
    if crate::metadata::KINDS.contains(&kind) {
        return crate::metadata::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::loans::KINDS.contains(&kind) {
        return crate::loans::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::attachments::KINDS.contains(&kind) {
        return crate::attachments::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::bank_statements::handles(kind) {
        // The assistant sees masked IBANs, exchange names only and no
        // remittance text (docs/reference/bank-statements.md#privacy).
        return crate::bank_statements::execute(daemon.book_mut()?.as_mut(), kind, Some(args))
            .map(|v| kassiber_transactions::bank_statements::ai_projection(&v));
    }
    if crate::documents::KINDS.contains(&kind) {
        return crate::documents::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::rates::KINDS.contains(&kind) {
        return crate::rates::run(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::reports::KINDS.contains(&kind) {
        return crate::reports::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::chain_analysis_ops::DATASET_KINDS.contains(&kind) {
        let runtime = std::sync::Arc::clone(&daemon.analysis);
        return crate::chain_analysis_ops::execute_datasets(
            daemon.book_mut()?.as_mut(),
            &runtime,
            kind,
            Some(args),
        );
    }
    if crate::chain_analysis_ops::KINDS.contains(&kind) {
        return crate::chain_analysis_ops::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    if crate::services::kinds().any(|served| served == kind) {
        return crate::services::execute(daemon.book_mut()?.as_mut(), kind, Some(args));
    }
    Err(AppError::new(
        "not_implemented",
        format!("AI tool kind {kind} has no native write"),
    ))
}

/// `_wallets_sync_payload(conn, runtime_config, args, strict=True,
/// auto_pair_journals=False)` on the daemon's own connection: the consented
/// refresh of the requested sources, then the journal step without automatic
/// pairing, or the direct sync when the run queued nothing. Sources the native
/// plan cannot take refuse.
fn ai_wallets_sync(daemon: &mut Daemon, args: &Value) -> Result<Value, AppError> {
    use kassiber_wallets::freshness::native::Consent;
    if daemon.freshness_requests.running() {
        return Err(crate::freshness::busy());
    }
    let book = daemon.book_mut()?;
    let context = book.context()?;
    if context.workspace_id.is_empty() || context.profile_id.is_empty() {
        return Ok(kassiber_envelope::dict([("results", Value::List(vec![]))]));
    }
    let id = crate::output::RequestId::Value(s("ai_tool"));
    let mut invocation = crate::freshness::product::parse("ui.wallets.sync", args, &id)?;
    invocation.request.auto_pair = false;
    // As the desktop route's admission does, any source the native plan
    // cannot take refuses. An unreadable wallet configuration is the
    // planner's own typed refusal.
    let plan = match book.freshness_plan(&invocation.request) {
        Err(error) if error.code == "invalid_wallet_config" => return Err(error),
        plan => plan.ok(),
    };
    let Some(plan) = plan.filter(|plan| plan.supports_wallets_sync()) else {
        return Err(AppError::new(
            "not_implemented",
            "AI wallet sync of these sources is not implemented in the Rust backend yet",
        ));
    };
    let consent = Consent::explicit_trigger(&plan);
    let cancel = kassiber_wallets::scan::Cancellation::default();
    let payload = book.freshness_execute(
        plan,
        &invocation.options,
        Some(&consent),
        &cancel,
        &mut |_| Ok(()),
    );
    consent.revoke();
    payload
}

/// `_transaction_verify_payload_for_ai(conn, arguments)`: one row checked
/// against the evidence it was imported from, for the active book.
fn transaction_verify_for_ai(daemon: &mut Daemon, args: &Value) -> Result<Value, AppError> {
    let mut unknown: Vec<kassiber_pyjson::PyStr> = match args {
        Value::Dict(pairs) => pairs
            .iter()
            .filter_map(|(key, _)| match key {
                kassiber_pyjson::Key::Str(name) if !name.is("transaction") => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    if !unknown.is_empty() {
        unknown.sort();
        return Err(AppError::new(
            "validation",
            "ui.transactions.verify received unsupported fields",
        )
        .with_details(kassiber_envelope::dict([(
            "unknown",
            Value::List(unknown.into_iter().map(Value::Str).collect()),
        )])));
    }
    let transaction = match kassiber_envelope::get(args, "transaction") {
        Some(Value::Str(text)) => kassiber_pytext::strip_py(text),
        _ => kassiber_pyjson::PyStr::new(),
    };
    if transaction.code_points().next().is_none() {
        return Err(AppError::new(
            "validation",
            "ui.transactions.verify requires args.transaction",
        ));
    }
    let book = daemon.book_mut()?;
    let context = book.context()?;
    if context.profile_id.is_empty() {
        return Err(AppError::new("no_active_profile", "No active book is open"));
    }
    book.verify_transaction(
        Some(&s(context.workspace_id.as_str())),
        Some(&s(context.profile_id.as_str())),
        &kassiber_envelope::py_str(&Value::Str(transaction)),
    )
}

/// One native read kind, routed as `Daemon::handle` routes it, for a book
/// that is already open.
fn native_read(
    daemon: &mut Daemon,
    kind: &str,
    args: &Value,
    source: &'static str,
) -> Result<Value, AppError> {
    let raw = args;
    let args = Some(args);
    if crate::checkpoints::KINDS.contains(&kind) {
        return daemon.book_mut()?.service(kind, raw);
    }
    if kind == "status" {
        // `_status_payload_from_parts`: the desktop's project fields are not
        // part of the AI view.
        let facts = daemon.book_mut()?.status_facts()?;
        if let Some(default) = daemon.book_mut()?.current_default_backend() {
            daemon.runtime_config.default_backend = Some(default);
        }
        let mut status = kassiber_runtime::status::daemon_status_payload(
            daemon.build.version,
            &facts,
            &daemon.runtime_config,
            None,
        );
        if let Some(points) =
            kassiber_backup::checkpoint::agent_summary(Path::new(&daemon.data_root))
        {
            kassiber_envelope::set(&mut status, "upgrade_restore_points", points);
        }
        return Ok(status);
    }
    if crate::transactions::KINDS.contains(&kind)
        || crate::transactions::AUDIT_KINDS.contains(&kind)
    {
        return crate::transactions::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::bank_statements::handles(kind) {
        return crate::bank_statements::execute(daemon.book_mut()?.as_mut(), kind, args)
            .map(|v| kassiber_transactions::bank_statements::ai_projection(&v));
    }
    if crate::documents::KINDS.contains(&kind) {
        return crate::documents::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if kind == "ui.reports.capital_gains" {
        // `_capital_gains_payload_for_ai`: the AI read takes `tax_year` and an
        // asset; the desktop kind reads `year` and no asset.
        let arg = |key| {
            kassiber_envelope::get(raw, key)
                .cloned()
                .unwrap_or(Value::Null)
        };
        let args = kassiber_envelope::dict([("year", arg("tax_year")), ("asset", arg("asset"))]);
        return daemon.book_mut()?.reports(kind, &args);
    }
    if crate::reports::KINDS.contains(&kind) {
        return crate::reports::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if kind == crate::transactions::GRAPH_KIND {
        return crate::transactions::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::workspace_reads::handles(kind) && kind != crate::workspace_reads::ONBOARDING_KIND {
        return crate::workspace_reads::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if (crate::journals::KINDS.contains(&kind) && kind != "ui.journals.quarantine.resolve")
        || kind == "ui.journals.quarantine.groups"
        || kind == "ui.journals.quarantine_explain"
    {
        return crate::journals::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if kind == "ui.transactions.verify" {
        return transaction_verify_for_ai(daemon, raw);
    }
    if kind == crate::review_context::KIND {
        return crate::review_context::execute(daemon.book_mut()?.as_mut(), args);
    }
    if kind == crate::worklist::KIND {
        return crate::worklist::execute(daemon.book_mut()?.as_mut(), raw);
    }
    if kind == "ui.audit.evidence.summary" {
        return daemon.book_mut()?.evidence_summary(raw);
    }
    if kind == "ui.wallets.identify"
        || kassiber_ai::consent::private_wallet_read(kind)
        || kind == "ui.wallets.balance_trace"
        || kind == "ui.wallets.spend_cost"
        || kind == "ui.reports.plan_sale"
    {
        return daemon.book_mut()?.service(kind, raw);
    }
    if kind == "reports.privacy-mirror" {
        // The CLI's redacted audience (`report_privacy_mirror(redacted=True)`).
        return daemon.book_mut()?.reports(kind, raw);
    }
    if crate::metadata::KINDS.contains(&kind) {
        return crate::metadata::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::review::KINDS.contains(&kind) {
        return crate::review::execute_as(daemon.book_mut()?.as_mut(), kind, args, source, false);
    }
    if crate::transfers::KINDS.contains(&kind) {
        return crate::transfers::execute_as(daemon.book_mut()?.as_mut(), kind, args, source);
    }
    if crate::loans::KINDS.contains(&kind) {
        return crate::loans::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::attachments::KINDS.contains(&kind) {
        return crate::attachments::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::rates::KINDS.contains(&kind) {
        return crate::rates::run(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::settings::KINDS.contains(&kind) {
        return crate::settings::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if crate::chain_analysis_reads::KINDS.contains(&kind) {
        let runtime = std::sync::Arc::clone(&daemon.analysis);
        return crate::chain_analysis_reads::execute(
            daemon.book_mut()?.as_mut(),
            &runtime,
            kind,
            args,
        );
    }
    if crate::chain_analysis_ops::KINDS.contains(&kind) {
        return crate::chain_analysis_ops::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    if kind == "ui.wallets.list" {
        let default = daemon.runtime_config.default_backend.clone();
        return daemon.book_mut()?.wallets_snapshot(default.as_deref());
    }
    if kind == "ui.wallets.utxos" {
        let default = daemon.runtime_config.default_backend.clone();
        return daemon.book_mut()?.wallet_utxos(args, default.as_deref());
    }
    if crate::services::kinds().any(|served| served == kind) {
        return crate::services::execute(daemon.book_mut()?.as_mut(), kind, args);
    }
    Err(AppError::new(
        "not_implemented",
        format!("AI tool kind {kind} has no native read"),
    ))
}

/// The workbook reader for the assistant's three chat-file tools: the two
/// views need no book; the match runs `matched` against the open one. The
/// access is the caller's decision, never the model's.
pub(crate) fn workbook_view(
    view: kassiber_ai::workbook::View,
    source_file: &str,
    arguments: &Value,
    full_access: bool,
    matched: impl FnOnce(
        kassiber_wallets::file_import::workbook::Access,
        kassiber_wallets::file_import::workbook::matching::Against,
    ) -> Result<Value, AppError>,
) -> Result<Value, AppError> {
    use kassiber_ai::workbook::View;
    use kassiber_wallets::file_import::workbook::{matching, Access};
    let access = if full_access {
        Access::Full
    } else {
        Access::Restricted
    };
    match view {
        View::Calculation => {
            matching::view_file(matching::View::Calculation, source_file, arguments, access)
        }
        View::Inspect => {
            matching::view_file(matching::View::Inspect, source_file, arguments, access)
        }
        View::Artifacts => {
            matching::view_file(matching::View::Artifacts, source_file, arguments, access)
        }
        View::Match => matched(access, matching::Against::Match),
        View::Keys => matched(access, matching::Against::Keys),
    }
}

/// The assistant's copy of a real file analysis: the importer analyzes a
/// file on disk and the result takes the route a chat turn gives it (the
/// read executor, the secret floor, the model's bytes).
#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_ai::executor::{
        execute_read_only, model_copy, ParsedCall, ReadHost as Loop, Runtime,
    };
    use kassiber_ai::redact::floor_blanked_keys;
    use kassiber_envelope::{dict, get};

    /// A book that only analyzes, exactly as the daemon's does.
    struct Files;

    impl AiBook for Files {
        fn database_in_scope(&mut self, _: &str) -> Result<bool, ToolError> {
            Ok(true)
        }
        fn context(&mut self) -> Result<(Value, Value), ToolError> {
            Ok((s("w"), s("p")))
        }
        fn maintain_for_read(&mut self, _: bool) -> Result<Maintenance, ToolError> {
            unreachable!("an analysis refreshes nothing")
        }
        fn read(&mut self, kind: &str, _: &Value, _: &'static str) -> Result<Value, ToolError> {
            unreachable!("{kind} is not read here")
        }
        fn analyze_file(&mut self, source: &str, arguments: &Value) -> Result<Value, ToolError> {
            crate::onboarding::analyze_source(source, arguments).map_err(tool_error)
        }
        fn workbook(
            &mut self,
            view: kassiber_ai::workbook::View,
            source: &str,
            arguments: &Value,
            full_access: bool,
        ) -> Result<Value, ToolError> {
            // The daemon's own reader; this book holds no database to match.
            workbook_view(view, source, arguments, full_access, |_, _| {
                Err(AppError::new("not_implemented", "no book in this test"))
            })
            .map_err(tool_error)
        }
    }

    impl Loop for Files {
        fn on_request_loop(
            &mut self,
            work: &mut dyn FnMut(&mut dyn AiBook) -> Result<Value, ToolError>,
        ) -> Result<Value, ToolError> {
            work(self)
        }
    }

    const EXPORT: &str = "Datum,Typ,Betrag (BTC),Gebuehr,Notiz,Auth Code\n\
        2025-01-02,Kauf,0.01,0.0001,a,x1\n\
        2025-01-03,Verkauf,0.005,0,b,x2\n";
    const COLUMNS: [&str; 6] = [
        "Datum",
        "Typ",
        "Betrag (BTC)",
        "Gebuehr",
        "Notiz",
        "Auth Code",
    ];
    /// A bank-style export: an account line above the real header row.
    const PREAMBLE: &str = "Kontoinhaber,Max Mustermann\n\
        Datum,Typ,Betrag,Gebuehr\n\
        2025-01-02,Kauf,0.01,0\n";

    fn staged(directory: &Path, name: &str, text: &str) -> Value {
        let path = directory.join(name);
        std::fs::write(&path, text).unwrap();
        dict([
            ("id", s("file-1")),
            ("source_file", s(path.to_string_lossy().into_owned())),
            ("filename", s(name)),
            ("kind", s("delimited")),
            ("new", Value::Bool(true)),
        ])
    }

    /// One `ui_wallets_analyze_file` call; the model's copy of its result.
    fn analyze(file: &Value, full_access: bool, arguments: &str) -> Value {
        let mut state = dict([
            ("provider_full_access", Value::Bool(full_access)),
            ("chat_files", Value::List(vec![file.clone()])),
        ]);
        let mut runtime = Runtime {
            data_root: "/unused",
            state: &mut state,
        };
        let call = ParsedCall::new(
            "call_1",
            "ui_wallets_analyze_file",
            kassiber_pytext::loads(arguments).unwrap(),
        );
        let result = execute_read_only(&call, &mut runtime, &mut Files, false);
        // No key of this tool's result may be one the secret floor blanks:
        // the model would read `<redacted>` where it needs the value.
        assert_eq!(floor_blanked_keys(&result), Vec::<String>::new());
        let copy = model_copy(&result);
        assert!(!copy.contains("<redacted>"), "{copy}");
        let path = kassiber_envelope::py_str(get(file, "source_file").unwrap());
        assert!(!copy.contains(&path), "{copy}");
        kassiber_pytext::loads(&copy).unwrap()
    }

    fn data(copy: &Value) -> &Value {
        assert_eq!(get(copy, "ok"), Some(&Value::Bool(true)), "{copy:?}");
        get(get(copy, "envelope").unwrap(), "data").unwrap()
    }

    fn columns() -> Value {
        Value::List(COLUMNS.iter().map(|column| s(*column)).collect())
    }

    #[test]
    fn the_model_reads_a_real_files_columns_and_can_echo_its_plans() {
        let directory = tempfile::tempdir().unwrap();
        let file = staged(directory.path(), "export.csv", EXPORT);
        for full_access in [true, false] {
            let first = analyze(&file, full_access, "{}");
            let shown = data(&first);
            assert_eq!(get(shown, "columns"), Some(&columns()), "{shown:?}");
            assert_eq!(
                get(shown, "first_row_is_preamble"),
                Some(&Value::Bool(false))
            );
            assert_eq!(
                get(get(shown, "next_step").unwrap(), "action"),
                Some(&s("supply_column_map"))
            );
            // The model maps from the columns it was shown.
            let mapped = analyze(
                &file,
                full_access,
                r#"{"column_map": {"date": "Datum", "type": "Typ", "amount": "Betrag (BTC)", "fee": "Gebuehr", "note": "Notiz", "type_map": {"Kauf": "Buy", "Verkauf": "Sell"}}, "sample_rows": 5}"#,
            );
            let shown = data(&mapped);
            assert_eq!(
                get(get(shown, "next_step").unwrap(), "action"),
                Some(&s("import")),
                "{shown:?}"
            );
            // What the amount column's own name states.
            assert_eq!(
                get(get(shown, "column_assets").unwrap(), "amount"),
                Some(&s("BTC"))
            );
            // Values only with full access.
            assert_eq!(get(shown, "preview").is_some(), full_access);
            // The applied plan can be sent back as it came.
            let again = analyze(&file, full_access, &echo(shown, "applied_plan"));
            assert_eq!(
                get(get(data(&again), "next_step").unwrap(), "action"),
                Some(&s("import"))
            );
        }
    }

    fn echo(shown: &Value, plan: &str) -> String {
        kassiber_pyjson::dumps(
            &dict([("column_map", get(shown, plan).unwrap().clone())]),
            &Default::default(),
        )
        .unwrap()
    }

    /// The plan Kassiber inferred is the first thing a model copies. With
    /// the `*_header_asset` hints in it, the chat refused that copy as an
    /// asset hint (and the floor had blanked their values anyway).
    #[test]
    fn the_inferred_plan_of_a_recognized_file_can_be_sent_back() {
        let directory = tempfile::tempdir().unwrap();
        // An amount column that names its asset in brackets is the same
        // column: exports write `Amount (BTC)` as often as `Amount BTC`.
        for (amount, full_access) in ["Amount BTC", "Amount (BTC)", "Amount [BTC]"]
            .into_iter()
            .flat_map(|amount| [(amount, true), (amount, false)])
        {
            let file = staged(
                directory.path(),
                "export.csv",
                &format!(
                    "Date,Type,{amount},Fee\n2025-01-02,Buy,0.01,0\n2025-01-03,Sell,0.005,0\n"
                ),
            );
            let first = analyze(&file, full_access, "{}");
            let shown = data(&first);
            assert_eq!(get(shown, "inferred_confident"), Some(&Value::Bool(true)));
            let inferred = get(shown, "inferred_plan").unwrap();
            assert_eq!(get(inferred, "amount"), Some(&s(amount)));
            assert_eq!(
                get(shown, "column_assets"),
                Some(&dict([
                    ("amount", s("BTC")),
                    ("fee", Value::Null),
                    ("received", Value::Null),
                    ("sent", Value::Null),
                ]))
            );
            let again = analyze(&file, full_access, &echo(shown, "inferred_plan"));
            let again = data(&again);
            assert_eq!(
                get(get(again, "next_step").unwrap(), "action"),
                Some(&s("import")),
                "{again:?}"
            );
            assert_eq!(get(again, "applied_plan"), Some(inferred));
        }
    }

    #[test]
    fn a_column_the_file_lacks_names_the_real_files_columns() {
        let directory = tempfile::tempdir().unwrap();
        let file = staged(directory.path(), "export.csv", EXPORT);
        for full_access in [true, false] {
            let refused = analyze(
                &file,
                full_access,
                r#"{"column_map": {"date": "Datum", "amount": "Betrag"}}"#,
            );
            assert_eq!(get(&refused, "reason"), Some(&s("column_not_in_file")));
            let details = get(&refused, "details").expect("the columns");
            assert_eq!(get(details, "columns"), Some(&columns()));
            assert_eq!(get(details, "field"), Some(&s("amount")));
        }
    }

    /// One call of a chat-file tool; the model's copy of its result.
    fn workbook(file: &Value, full_access: bool, tool: &str, arguments: &str) -> Value {
        let mut state = dict([
            ("provider_full_access", Value::Bool(full_access)),
            ("chat_files", Value::List(vec![file.clone()])),
        ]);
        let mut runtime = Runtime {
            data_root: "/unused",
            state: &mut state,
        };
        let call = ParsedCall::new("call_1", tool, kassiber_pytext::loads(arguments).unwrap());
        let result = execute_read_only(&call, &mut runtime, &mut Files, false);
        assert_eq!(floor_blanked_keys(&result), Vec::<String>::new());
        let copy = model_copy(&result);
        let path = kassiber_envelope::py_str(get(file, "source_file").unwrap());
        for withheld in ["<redacted", "://", "sig=", "TOPSECRET", path.as_str()] {
            assert!(!copy.contains(withheld), "{withheld} in {copy}");
        }
        kassiber_pytext::loads(&copy).unwrap()
    }

    #[test]
    fn ledger_analysis_cannot_bypass_the_workbook_guard() {
        let directory = tempfile::tempdir().unwrap();
        let secret = "abandon ".repeat(12);
        let file = staged(
            directory.path(),
            "notes.csv",
            &format!("date,notes\n2025-01-01,{secret}\n"),
        );
        for full in [true, false] {
            let refused = analyze(&file, full, "{}");
            assert_eq!(get(&refused, "ok"), Some(&Value::Bool(false)));
            assert!(!format!("{refused:?}").contains("abandon"));
            let rows = workbook(&file, full, "ui_chat_files_inspect", r#"{"sheet":1}"#);
            assert!(!format!("{:?}", data(&rows)).contains("abandon"));
        }
    }

    /// The reader behind `ui_chat_files_inspect` and `_artifacts` is the
    /// wallets crate's, at the access the turn decided: a restricted
    /// provider gets structure and counts, and no link leaves either way.
    #[test]
    fn an_attached_workbook_is_read_at_the_providers_access() {
        let txid = "c1".repeat(32);
        let directory = tempfile::tempdir().unwrap();
        let file = staged(
            directory.path(),
            "belege.csv",
            &format!(
                "Datum,Notiz,Beleg\n\
                 2025-01-02,Zahlung an Max Mustermann,https://mempool.space/tx/{txid}?sig=TOPSECRET\n\
                 2025-01-03,Miete,\n"
            ),
        );
        for full_access in [true, false] {
            let manifest = workbook(&file, full_access, "ui_chat_files_inspect", "{}");
            let shown = data(&manifest);
            assert_eq!(get(shown, "kind"), Some(&s("workbook_manifest")));
            assert_eq!(get(shown, "file_id"), Some(&s("file-1")));
            assert_eq!(
                get(shown, "access"),
                Some(&s(if full_access { "full" } else { "restricted" }))
            );
            let found = get(shown, "found").unwrap();
            assert_eq!(get(found, "txids"), Some(&Value::from(1)));
            assert_eq!(get(found, "links"), Some(&Value::from(1)));
            let rows = workbook(
                &file,
                full_access,
                "ui_chat_files_inspect",
                r#"{"file": "file-1", "sheet": 1, "max_rows": 2}"#,
            );
            assert_eq!(get(data(&rows), "returned"), Some(&Value::from(2)));
            let listed = workbook(&file, full_access, "ui_chat_files_artifacts", "{}");
            let counts = get(data(&listed), "counts").unwrap();
            assert_eq!(get(counts, "txids"), Some(&Value::from(1)));
            let seen = format!("{manifest:?}{rows:?}{listed:?}");
            for value in [txid.as_str(), "Mustermann", "mempool.space"] {
                assert_eq!(seen.contains(value), full_access, "{value}");
            }
        }
        // The model cannot widen its access or name a path.
        for arguments in [r#"{"access": "full"}"#, r#"{"path": "/etc/hosts"}"#] {
            let refused = workbook(&file, false, "ui_chat_files_artifacts", arguments);
            assert_eq!(get(&refused, "reason"), Some(&s("validation")));
        }
    }

    #[test]
    fn a_restricted_provider_is_not_shown_a_preamble_row() {
        let directory = tempfile::tempdir().unwrap();
        let file = staged(directory.path(), "konto.csv", PREAMBLE);
        let shown = analyze(&file, false, "{}");
        let shown = data(&shown);
        assert_eq!(
            get(shown, "first_row_is_preamble"),
            Some(&Value::Bool(true)),
            "{shown:?}"
        );
        let withheld = Value::List(vec![s("[withheld]"), s("[withheld]")]);
        assert_eq!(get(shown, "columns"), Some(&withheld));
        assert_eq!(get(shown, "columns_withheld"), Some(&Value::from(2)));
        // Nor through the error of a guessed column.
        let refused = analyze(&file, false, r#"{"column_map": {"date": "Datum"}}"#);
        assert_eq!(get(&refused, "reason"), Some(&s("column_not_in_file")));
        let details = get(&refused, "details").unwrap();
        assert_eq!(get(details, "columns"), Some(&withheld));
        let text = format!("{refused:?}");
        assert!(!text.contains("Mustermann") && !text.contains("Kontoinhaber"));
        // With full access the model reads the row and is told what it is.
        let full = analyze(&file, true, "{}");
        let full = data(&full);
        assert_eq!(get(full, "first_row_is_preamble"), Some(&Value::Bool(true)));
        assert_eq!(
            get(full, "columns"),
            Some(&Value::List(vec![s("Kontoinhaber"), s("Max Mustermann")]))
        );
    }
}
