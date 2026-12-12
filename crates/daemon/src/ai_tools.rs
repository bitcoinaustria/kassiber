//! The AI read executor's host (`kassiber-ai`): database work runs here, on
//! the request loop, against the open book (`_run_on_daemon_main_thread` and
//! `_drain_daemon_main_thread_tasks`), and each read reaches the same native
//! family the desktop kind uses, without the desktop's pre-request
//! maintenance. Chat (R6-7, `ai_chat.rs`) drives it from its worker through
//! request-loop tasks; the test-harness kinds `test.ai_tool` and
//! `test.ai_auto_read` drive it directly.

use std::path::Path;

use kassiber_ai::executor::Book as AiBook;
use kassiber_ai::executor::Maintenance;
#[cfg(feature = "test-kinds")]
use kassiber_ai::executor::ReadHost;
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
        let run = |book: &mut Box<dyn kassiber_runtime::store::Book>,
                   operation: fn(String, String) -> kassiber_imports::Operation,
                   batch: &str| {
            let (_, profile_id) = book.resolve_scope(None, None)?;
            book.import_runs(operation(profile_id, batch.to_owned()))
        };
        match request {
            ImportRuns::List(arguments) => crate::imports::list(book.as_mut(), arguments),
            ImportRuns::Review(batch) => run(
                book,
                |profile_id, batch| kassiber_imports::Operation::Review { profile_id, batch },
                batch,
            ),
            ImportRuns::Rollback(batch) => run(
                book,
                |profile_id, batch| kassiber_imports::Operation::Rollback { profile_id, batch },
                batch,
            ),
            ImportRuns::InputVersion => {
                book.resolve_scope(None, None).and_then(|(_, profile_id)| {
                    book.import_runs(kassiber_imports::Operation::InputVersion { profile_id })
                })
            }
        }
        .map_err(tool_error)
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
    match kind {
        "ui.wallets.sync" => return ai_wallets_sync(daemon, args),
        "ui.journals.process" => {
            // `_journals_refresh_payload(conn, auto_pair=False)`.
            if daemon.freshness_requests.running() {
                return Err(crate::freshness::busy());
            }
            let book = daemon.book_mut()?;
            let context = book.context()?;
            let cancel = kassiber_wallets::scan::Cancellation::default();
            let result = book.refresh_journals(&context, false, &cancel, &mut |_| Ok(()))?;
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
        return Ok(kassiber_runtime::status::daemon_status_payload(
            daemon.build.version,
            &facts,
            &daemon.runtime_config,
            None,
        ));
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
        || kind == "ui.wallets.balance_trace"
        || kind == "ui.wallets.spend_cost"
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
