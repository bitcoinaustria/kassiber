//! The read executor (`_execute_read_only_ai_tool`, `kassiber/daemon.py:6569`)
//! and the call parsing around it.
//!
//! Gates run in Python's order: argument errors, the catalog and its
//! `kind_class`, the local-provider custody gate, the per-turn advertised
//! set, the schema, then the read. Every read runs on the daemon's request
//! loop through [`ReadHost`], first checking that the open book is still the
//! project and book frozen for the turn (`_run_scoped_ai_operation`). Every
//! result is redacted before it leaves this module. An egressing tool is
//! refused unless a consent bound to this call is supplied.

use kassiber_envelope::{dict, get, s, success, AppError};
use kassiber_pyjson::{Key, PyStr, Value};

use crate::catalog::{get_tool_py, KindClass, ToolEntry};
use crate::projections;
use crate::redact::redact_ai_tool_result;
use crate::skills::read_skill_reference;
use crate::validate::validate_arguments;
use crate::ToolError;

/// `_AI_AUTO_JOURNAL_REFRESH_TOOL_NAMES`: reads that rebuild stale journals
/// first, unless the caller disabled read maintenance (MCP).
pub const AUTO_JOURNAL_REFRESH_TOOLS: [&str; 22] = [
    "ui.audit.changes_since_last_answer",
    "ui.audit.evidence.summary",
    "ui.journals.quarantine",
    "ui.journals.quarantine.groups",
    "ui.journals.snapshot",
    "ui.journals.transfers.list",
    "ui.next_actions",
    "ui.overview.snapshot",
    "ui.rates.coverage",
    "ui.report.blockers",
    "ui.reports.balance_history",
    "ui.reports.balance_sheet",
    "ui.reports.capital_gains",
    "ui.reports.exit_tax_preview",
    "ui.reports.portfolio_summary",
    "ui.reports.summary",
    "ui.reports.tax_summary",
    "ui.review.worklist",
    "ui.transactions.review_context",
    "ui.transfers.review_context",
    // Only for the report sources (`_ai_read_wants_maintenance`).
    "ui.visuals.render",
    "ui.workspace.health",
];

/// `_LOCAL_CUSTODY_READ_DAEMON_KINDS`: custody lineage reads, for the local
/// desktop workflow and local providers only.
pub const LOCAL_CUSTODY_READ_KINDS: [&str; 6] = [
    "ui.custody.coverage.snapshot",
    "ui.custody.gaps.history",
    "ui.custody.gaps.list",
    "ui.custody.gaps.review_context",
    "ui.custody.lineage.snapshot",
    "ui.custody.review.plan",
];

/// Reads whose payload carries a `safety` block that reports whether the
/// read prelude contacted the network.
const SAFETY_COMPOSITES: [&str; 2] = ["ui.transactions.review_context", "ui.review.worklist"];

/// `ParsedAiToolCall`.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCall {
    pub call_id: PyStr,
    pub name: PyStr,
    pub arguments: Value,
    pub argument_error: Option<&'static str>,
}

impl ParsedCall {
    /// A call the daemon planned itself (auto-reads) or a test supplied.
    pub fn new(call_id: impl Into<PyStr>, name: impl Into<PyStr>, arguments: Value) -> Self {
        ParsedCall {
            call_id: call_id.into(),
            name: name.into(),
            arguments,
            argument_error: None,
        }
    }
}

/// `_parse_ai_tool_call(raw, index)`: a provider's tool call, with
/// `arguments` as a JSON object string, an object, or nothing.
pub fn parse_tool_call(raw: &Value, index: usize) -> ParsedCall {
    let call_id = match get(raw, "id") {
        Some(Value::Str(id)) if id.code_points().next().is_some() => id.clone(),
        _ => PyStr::from(format!("call_{index}")),
    };
    let failed = |call_id: PyStr, name: PyStr, error| ParsedCall {
        call_id,
        name,
        arguments: Value::Dict(Vec::new()),
        argument_error: Some(error),
    };
    let Some(function @ Value::Dict(_)) = get(raw, "function") else {
        return failed(call_id, PyStr::new(), "invalid_tool_call");
    };
    let name = match get(function, "name") {
        Some(Value::Str(name)) => name.clone(),
        _ => PyStr::new(),
    };
    match get(function, "arguments") {
        None | Some(Value::Null) => ParsedCall::new(call_id, name, Value::Dict(Vec::new())),
        Some(Value::Str(text)) if text.code_points().next().is_none() => {
            ParsedCall::new(call_id, name, Value::Dict(Vec::new()))
        }
        Some(arguments @ Value::Dict(_)) => ParsedCall::new(call_id, name, arguments.clone()),
        Some(Value::Str(text)) => match kassiber_pytext::loads_py(text) {
            Ok(arguments @ Value::Dict(_)) => ParsedCall::new(call_id, name, arguments),
            _ => failed(call_id, name, "invalid_arguments"),
        },
        Some(_) => failed(call_id, name, "invalid_arguments"),
    }
}

/// `_tool_result_denied(reason, message=...)`.
pub fn tool_result_denied(reason: &str, message: Option<&PyStr>) -> Value {
    tool_result_denied_with(reason, message, None)
}

/// `_tool_result_denied(reason, message=..., remediation=...)`.
pub fn tool_result_denied_with(
    reason: &str,
    message: Option<&PyStr>,
    remediation: Option<&Value>,
) -> Value {
    let mut result = vec![
        (Key::from("ok"), Value::Bool(false)),
        (Key::from("reason"), s(reason)),
    ];
    if let Some(message) = message.filter(|message| message.code_points().next().is_some()) {
        result.push((
            Key::from("message"),
            redact_ai_tool_result(&Value::Str(message.clone())),
        ));
    }
    if let Some(remediation) = remediation.filter(|value| kassiber_envelope::truthy(value)) {
        result.push((Key::from("remediation"), redact_ai_tool_result(remediation)));
    }
    Value::Dict(result)
}

/// `build_remediation(action, desktop_only=..., message=..., tool=...)`.
fn remediation(action: &str, tool: Option<&str>, desktop_only: bool, message: &str) -> Value {
    dict([
        ("action", s(action)),
        ("target", Value::Dict(Vec::new())),
        ("tool", tool.map_or(Value::Null, s)),
        ("arguments_hint", Value::Dict(Vec::new())),
        ("desktop_only", Value::Bool(desktop_only)),
        ("message", s(message)),
    ])
}

/// The custody-gap write denial for a restricted provider.
pub(crate) fn custody_gap_restricted() -> Value {
    tool_result_denied_with(
        "agent_access_restricted",
        Some(&PyStr::from(
            "Custody-gap linkage is unavailable while this provider's agent access is restricted. Set it to full in Settings → Assistant.",
        )),
        Some(&agent_access_remediation()),
    )
}

/// `_ai_agent_access_remediation()`.
pub fn agent_access_remediation() -> Value {
    remediation(
        "enable_full_agent_access",
        None,
        true,
        "Only the user can change this: Settings → Assistant → this provider's agent access → full. Or use the desktop workflow.",
    )
}

/// `_AI_TOOL_ERROR_DETAIL_CODES`: codes whose bounded, id-level details the
/// model needs to act on.
pub const ERROR_DETAIL_CODES: [&str; 13] = [
    "ambiguous_reference",
    // The file's own columns, for a column map that named another
    // (`file_analysis::name_file_columns`).
    crate::file_analysis::COLUMN_NOT_IN_FILE,
    "reference_qualifier_unmatched",
    "custody_component_not_activatable",
    "custody_component_incomplete",
    "custody_component_membership_conflict",
    "custody_component_draft_exists",
    "custody_component_not_superseded",
    "custody_component_superseded",
    "custody_component_state_conflict",
    "custody_component_economic_term_leg_changed",
    "custody_review_plan_stale",
    "interaction_required",
];

/// `_AI_TOOL_ERROR_DETAILS_MAX_CHARS`.
pub(crate) const ERROR_DETAILS_MAX_CHARS: usize = 12_000;

pub(crate) fn bounded_details(details: Value) -> Option<Value> {
    let safe = redact_ai_tool_result(&kassiber_envelope::json_ready(details));
    let encoded = kassiber_pyjson::dumps(
        &safe,
        &kassiber_pyjson::Options::new().sort_keys(true).compact(),
    )
    .ok()?;
    (encoded.chars().count() <= ERROR_DETAILS_MAX_CHARS).then_some(safe)
}

/// `_ai_default_remediation(code, entry)`: code-level remediation for errors
/// raised without a specific target.
fn default_remediation(code: &str, entry: Option<&str>) -> Option<Value> {
    let replan = match entry {
        Some("ui.transfers.components.apply") => Some("ui_transfers_components_plan"),
        Some("ui.custody.review.apply") => Some("ui_custody_review_plan"),
        Some("ui.review.apply") => Some("ui_review_plan"),
        _ => None,
    };
    if let (true, Some(tool)) = (
        [
            "custody_review_plan_stale",
            "custody_gap_stale",
            "review_plan_stale",
            "review_artifact_invalid",
        ]
        .contains(&code),
        replan,
    ) {
        return Some(remediation(
            "replan",
            Some(tool),
            false,
            "The book's inputs changed after the plan. Plan again with the same arguments, show the user the fresh effects, and apply with the new input_version only after renewed consent.",
        ));
    }
    if [
        "review_case_changed",
        "review_case_stale",
        "review_cursor_stale",
    ]
    .contains(&code)
    {
        return Some(remediation(
            "reread_case",
            Some("ui_review_cases"),
            false,
            "The case changed since the user confirmed it. Read it again, plan again, and ask the user again.",
        ));
    }
    match code {
        "agent_access_restricted" => Some(agent_access_remediation()),
        "stale_context" => Some(remediation(
            "ask_again_in_open_book",
            None,
            true,
            "The open book changed during this turn; nothing was written.",
        )),
        _ => None,
    }
}

/// `_tool_result_from_app_error(exc, entry)`: the provider's view of a
/// failed tool: code, message, remediation and, for allowlisted codes,
/// bounded details.
pub fn tool_result_from_app_error(error: &AppError, entry: Option<&str>) -> Value {
    let code = if error.code.is_empty() {
        "tool_error"
    } else {
        error.code.as_str()
    };
    let carried = error
        .details
        .as_ref()
        .and_then(|details| get(details, "remediation"))
        .filter(|value| matches!(value, Value::Dict(_)))
        .cloned();
    let remediation = carried.or_else(|| default_remediation(code, entry));
    let mut result = tool_result_denied_with(code, Some(&message_of(error)), remediation.as_ref());
    if let Some(hint) = error.hint.as_deref().filter(|hint| !hint.is_empty()) {
        kassiber_envelope::set(&mut result, "hint", redact_ai_tool_result(&s(hint)));
    }
    if let (true, Some(Value::Dict(details))) =
        (ERROR_DETAIL_CODES.contains(&code), error.details.as_ref())
    {
        let details: Vec<(Key, Value)> = details
            .iter()
            .filter(|(key, _)| *key != Key::from("remediation"))
            .cloned()
            .collect();
        if !details.is_empty() {
            if let Some(safe) = bounded_details(Value::Dict(details)) {
                kassiber_envelope::set(&mut result, "details", safe);
            } else {
                kassiber_envelope::set(&mut result, "details_truncated", Value::Bool(true));
            }
        }
    }
    result
}

fn message_of(error: &AppError) -> PyStr {
    match &error.message_codepoints {
        Some(message) => (**message).clone(),
        None => PyStr::from(error.message.as_str()),
    }
}

/// The denial Python's executor returns for a failure of `entry`.
pub fn denial_for(error: ToolError, entry: Option<&str>) -> Value {
    denial_for_ref(&error, entry)
}

/// [`denial_for`] without consuming the error.
pub fn denial_for_ref(error: &ToolError, entry: Option<&str>) -> Value {
    match error {
        ToolError::App(error) => tool_result_from_app_error(error, entry),
        ToolError::Busy => tool_result_denied(
            "database_busy",
            Some(&PyStr::from(
                "The database is busy in another Kassiber process; retry shortly.",
            )),
        ),
        ToolError::Unexpected => tool_result_denied(
            "tool_error",
            Some(&PyStr::from("AI tool execution failed unexpectedly")),
        ),
    }
}

/// What `_auto_maintain_for_read` did before an AI read.
#[derive(Debug, Clone, Default)]
pub struct Maintenance {
    /// The `ui.wallets.sync` payload of the automatic refresh, if attempted.
    pub auto_sync: Option<Value>,
    /// The `ui.journals.process` payload, if stale journals were rebuilt.
    pub journals: Option<Value>,
}

/// What a read needs from the open book. Implemented by the daemon; every
/// method runs on its request loop.
/// One turn of a job that runs beside the request loop, as
/// [`Book::price_history`] and [`Book::proof_export`] do.
#[derive(Clone, Copy)]
pub enum JobStep<'a> {
    Start(&'a Value),
    Ask(u64),
    /// The user stopped the chat: end the job without an answer.
    Stop(u64),
}
pub enum JobReply {
    Ready(Value),
    /// Still running, under this number.
    Running(u64),
}

pub trait Book {
    /// Opaque local restore point, if this book is encrypted.
    fn before_write(&mut self) -> Result<Option<String>, ToolError> {
        Ok(None)
    }
    /// `_assert_ai_runtime_database_scope`: whether the open database is the
    /// one `data_root` names.
    fn database_in_scope(&mut self, data_root: &str) -> Result<bool, ToolError>;
    /// `current_context_snapshot(conn)`: the active workspace and profile ids.
    fn context(&mut self) -> Result<(Value, Value), ToolError>;
    /// Opaque database revision for multi-read calculations. Includes writes
    /// from other connections, derived data updates and database reopens.
    fn revision(&mut self) -> Result<String, ToolError> {
        Err(ToolError::Unexpected)
    }
    /// Detached inputs and publication for terminal local programs only.
    fn calculation_quotes(&mut self, _pair: &str, _times: &[String]) -> Result<Value, ToolError> {
        Err(ToolError::Unexpected)
    }
    fn save_calculation(
        &mut self,
        _version: &str,
        _format: &str,
        _rows: &[Vec<String>],
    ) -> Result<String, ToolError> {
        Err(ToolError::Unexpected)
    }
    /// `_auto_maintain_for_read` for an AI read: the automatic wallet refresh
    /// payload when the book's report-read policy ran one (never twice in a
    /// turn), and the journal-processing payload when stale journals were
    /// rebuilt.
    fn maintain_for_read(&mut self, sync_attempted: bool) -> Result<Maintenance, ToolError>;
    /// One native read: the kind's payload, with `authored_source` passed to
    /// the services that record it.
    fn read(
        &mut self,
        kind: &str,
        arguments: &Value,
        authored_source: &'static str,
    ) -> Result<Value, ToolError>;
    /// `build_report_blockers_snapshot(conn)` with an automatic refresh's
    /// failure applied (`_apply_sync_failure_blocker`).
    fn report_blockers(&mut self, _auto_sync: Option<&Value>) -> Result<Value, ToolError> {
        Err(not_native("ui.report.blockers", "this book").into())
    }
    fn tax_summary(&mut self, args: &Value, _sync: Option<&Value>) -> Result<Value, ToolError> {
        self.read("ui.reports.tax_summary", args, "gui")
    }
    /// The active profile's fiat currency (a visual's unit).
    fn profile_fiat_currency(&mut self) -> Result<String, ToolError> {
        Err(not_native("ui.visuals.render", "this book").into())
    }
    /// The book's import runs (#682): their list, a run's rollback plan with
    /// the book's input version, or its rollback.
    fn import_runs(
        &mut self,
        _request: crate::import_runs::ImportRuns<'_>,
    ) -> Result<Value, ToolError> {
        Err(not_native("ui.imports.list", "this book").into())
    }
    /// `core_file_analysis.analyze_file(source_file, column_map=...,
    /// sample_rows=...)` over the chat's staged attachment.
    fn analyze_file(&mut self, _source_file: &str, _arguments: &Value) -> Result<Value, ToolError> {
        Err(not_native("ui.wallets.analyze_file", "this book").into())
    }
    /// The workbook reader over the chat's staged spreadsheet or delimited
    /// file (`file_import::workbook`): its manifest or a window of rows, the
    /// artefacts it names, or those artefacts matched against the open book.
    /// The reader projects the result for `full_access`; restricted is
    /// structure and counts only.
    fn workbook(
        &mut self,
        view: crate::workbook::View,
        _source_file: &str,
        _arguments: &Value,
        _full_access: bool,
    ) -> Result<Value, ToolError> {
        Err(not_native(view.tool(), "this book").into())
    }
    fn workbook_action(
        &mut self,
        _action: crate::workbook::Action,
        _path: &str,
        _args: &Value,
        _full: bool,
    ) -> Result<Value, ToolError> {
        Err(not_native("workbook action", "this book").into())
    }
    /// `core_attachment_import.plan_or_apply(conn, profile, source_file=...,
    /// request=..., expected=...)` over the chat's staged file: the plan
    /// (`expected` absent) or the consented apply.
    fn attachment_import(
        &mut self,
        _source_file: &str,
        _request: &Value,
        _expected: Option<&Value>,
    ) -> Result<Value, ToolError> {
        Err(not_native("ui.wallets.import_attachment.plan", "this book").into())
    }
    /// The prepare step of `_read_chat_document_for_ai`: the active book's
    /// ids and fiat currency, and `_local_document_reader(conn, provider)`.
    fn document_reader(&mut self, _provider: &Value) -> Result<Value, ToolError> {
        Err(not_native("ui.wallets.read_document", "this book").into())
    }
    /// Its store step: the detected API format, if any, then the draft kept
    /// as a preview of the chat file's grant (`token`); the draft's id.
    fn store_document_draft(
        &mut self,
        _token: &str,
        _draft: &Value,
        _provider: &Value,
        _detected: Option<&str>,
    ) -> Result<String, ToolError> {
        Err(not_native("ui.wallets.read_document", "this book").into())
    }
    /// `core_document_chat_import.plan_or_apply` over a stored draft
    /// (`sessions.preview_for_import`), consuming the draft once applied.
    fn document_import(
        &mut self,
        _draft: &str,
        _request: &Value,
        _expected: Option<&Value>,
    ) -> Result<Value, ToolError> {
        Err(not_native("ui.wallets.import_document.plan", "this book").into())
    }
    /// `get_egress_ledger().snapshot(after_id=..., limit=...)`.
    fn egress_ledger(&mut self, _after_id: i64, _limit: i64) -> Result<Value, ToolError> {
        Err(not_native("ui.egress.snapshot", "this book").into())
    }
    /// One native write for an AI call, with `authored_source` passed to the
    /// services that record it: the route the desktop uses, with the AI-path
    /// parameters Python passes (strict wallet sync without journal pairing,
    /// journal processing without pairing, `ai_tool` review and quarantine
    /// authorship).
    fn mutate(
        &mut self,
        kind: &str,
        _arguments: &Value,
        _authored_source: &'static str,
    ) -> Result<Value, ToolError> {
        Err(not_native(kind, "this book").into())
    }
    /// Loads missing prices beside the request loop: one step starts the
    /// download, the next ones ask for the answer of that very download.
    fn price_history(&mut self, _step: JobStep<'_>) -> Result<JobReply, ToolError> {
        Err(not_native("ui.rates.history.fetch", "this book").into())
    }
    /// Saves the export `kind` with a Kassiber Proof in the same steps, so
    /// the user can lock or stop meanwhile.
    fn proof_export(&mut self, kind: &str, _step: JobStep<'_>) -> Result<JobReply, ToolError> {
        Err(not_native(kind, "this book").into())
    }
    /// `_maintenance_run_payload(..., state=...)`: the payload, and the
    /// automatic refresh it attempted, if any. With `sync_attempted`, an
    /// `if_enabled` refresh is skipped as the turn already ran one.
    fn maintenance_run(
        &mut self,
        _arguments: &Value,
        _sync_attempted: bool,
    ) -> Result<(Value, Option<Value>), ToolError> {
        Err(not_native("ui.maintenance.run", "this book").into())
    }
    /// The consented custody write inside `SAVEPOINT
    /// custody_ai_assisted_write`, committed with its `executed` audit row; on
    /// failure rolled back, with a `failed` row committed instead.
    fn custody_assisted_write(
        &mut self,
        kind: &str,
        _arguments: &Value,
        _audit: &Value,
    ) -> Result<Value, ToolError> {
        Err(not_native(kind, "this book").into())
    }
    /// `SOURCES.preview(...)` over the normalized recipe: the completed local
    /// validation a dataset import is bound to.
    fn dataset_preview(&mut self, _arguments: &Value) -> Result<Value, ToolError> {
        Err(not_native("ui.chain_analysis.datasets.import", "this book").into())
    }
    /// `_review_workflow_payload(..., authored_source="ai_tool",
    /// full_access=...)`: the review kinds with the AI rules applied.
    fn review(
        &mut self,
        kind: &str,
        _arguments: &Value,
        _full_access: bool,
    ) -> Result<Value, ToolError> {
        Err(not_native(kind, "this book").into())
    }
    /// `_ai_review_consent_preview`'s scoped body.
    fn review_consent_preview(
        &mut self,
        _arguments: &Value,
        _full_access: bool,
    ) -> Result<Value, ToolError> {
        Err(not_native("ui.review.apply", "this book").into())
    }
    /// `append_assistance_record(...)` then `commit()`.
    fn append_custody_audit(&mut self, _audit: &Value) -> Result<Value, ToolError> {
        Err(not_native("the custody AI audit", "this book").into())
    }
    /// `resolve_scope(conn, None, None)`: the active profile's id.
    fn active_profile(&mut self) -> Result<String, ToolError> {
        Err(not_native("the active profile", "this book").into())
    }
    /// `decode_ai_args`: chain-analysis handles in arguments back to subjects.
    fn decode_analysis_references(
        &mut self,
        _profile: &str,
        _arguments: &Value,
    ) -> Result<Value, ToolError> {
        Err(not_native("chain-analysis references", "this book").into())
    }
    /// `_reference(scope, value)`: one process- and book-scoped handle.
    fn issue_analysis_reference(
        &mut self,
        _profile: &str,
        _value: &str,
    ) -> Result<String, ToolError> {
        Err(not_native("chain-analysis references", "this book").into())
    }
}

/// Runs database work on the daemon's request loop.
pub trait ReadHost {
    fn on_request_loop(
        &mut self,
        work: &mut dyn FnMut(&mut dyn Book) -> Result<Value, ToolError>,
    ) -> Result<Value, ToolError>;
    /// Only for a non-execution audit or an already started job. Both
    /// must still reach the book when the originating turn is cancelled.
    fn on_cleanup(
        &mut self,
        work: &mut dyn FnMut(&mut dyn Book) -> Result<Value, ToolError>,
    ) -> Result<Value, ToolError> {
        self.on_request_loop(work)
    }
    /// `core_document_import.read_document(provider, ...)` on the calling
    /// thread, never the request loop: the local model can take a minute,
    /// and other requests keep being served meanwhile. The draft, and the
    /// API format the server detected, if any.
    fn read_document(
        &mut self,
        _provider: &Value,
        _source_file: &str,
        _pages: &Value,
        _expected_fiat_currency: Option<&str>,
    ) -> Result<(Value, Option<String>), ToolError> {
        Err(not_native("ui.wallets.read_document", "this host").into())
    }
    /// Whether the user stopped the turn this call belongs to.
    fn stopped(&self) -> bool {
        false
    }
}

/// `AiToolRuntime`: the frozen data root and the turn's `maintenance_state`.
pub struct Runtime<'a> {
    pub data_root: &'a str,
    pub state: &'a mut Value,
}

impl Runtime<'_> {
    fn field(&self, key: &str) -> Option<&Value> {
        get(self.state, key)
    }

    fn is(&self, key: &str, text: &str) -> bool {
        matches!(self.field(key), Some(Value::Str(value)) if value.is(text))
    }
}

/// `_ai_tool_is_advertised(entry, runtime)`: without an advertised list
/// (direct callers outside a chat turn) the catalog allowlist applies.
pub fn is_advertised(entry: &ToolEntry, state: &Value) -> bool {
    match get(state, "advertised_tools") {
        Some(Value::List(advertised)) => advertised
            .iter()
            .any(|name| matches!(name, Value::Str(name) if name.is(entry.provider_name()))),
        _ => true,
    }
}

/// Whether `state` holds a consent bound to this call (`consented_call_ids`).
/// The chat loop (R6-7) records it after the user's decision; nothing else
/// may run an egressing tool.
pub(crate) fn consented(state: &Value, call_id: &PyStr) -> bool {
    matches!(get(state, "consented_call_ids"), Some(Value::List(ids))
        if ids.iter().any(|id| matches!(id, Value::Str(id) if id == call_id)))
}

/// `_execute_read_only_ai_tool(call, runtime, planned_auto_read=...)`.
pub fn execute_read_only(
    call: &ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    planned_auto_read: bool,
) -> Value {
    let mut failed = None;
    let result = execute_read_only_inner(call, runtime, host, planned_auto_read, &mut failed);
    observe(call, runtime, planned_auto_read, &result, failed.as_ref());
    result
}

/// Calculation reads use the same authorization and projections,
/// but their failures must never enter a later diagnostics tool response.
pub(crate) fn execute_calculation_read(
    call: &ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
) -> Value {
    execute_read_only_inner(call, runtime, host, false, &mut None)
}

/// Records a failed call, or a plan preview that cannot be applied, in the
/// failure store (`crate::failures`), and leaves its trace id in the
/// runtime state for the chat loop (`take_failure_trace`).
pub(crate) fn observe(
    call: &ParsedCall,
    runtime: &mut Runtime<'_>,
    planned_auto_read: bool,
    result: &Value,
    error: Option<&ToolError>,
) {
    use crate::failures::{record, surface_of, Outcome};
    // A trace id belongs to the call that left it; never to a later one.
    crate::pyval::pop(runtime.state, FAILURE_TRACE_KEY);
    let entry = get_tool_py(&call.name);
    let plan = entry.and_then(|entry| crate::failures::plan_failure(entry, result));
    let outcome = match (error, &plan) {
        (Some(error @ ToolError::App(_)), _) => Outcome::Error(error),
        (Some(_), _) => Outcome::Denied(result),
        (None, Some(plan)) => Outcome::Plan(plan),
        (None, None) if get(result, "ok") == Some(&Value::Bool(true)) => return,
        (None, None) => Outcome::Denied(result),
    };
    let surface = surface_of(runtime.state, planned_auto_read);
    if let Some(trace) = record(
        entry,
        &call.arguments,
        runtime.data_root,
        runtime.state,
        surface,
        outcome,
    ) {
        kassiber_envelope::set(runtime.state, FAILURE_TRACE_KEY, s(trace));
    }
}

/// The runtime-state key holding the trace id of the last recorded failure.
const FAILURE_TRACE_KEY: &str = "last_failure_trace_id";

/// The trace id the last call left, if it failed; cleared on read.
pub fn take_failure_trace(state: &mut Value) -> Option<PyStr> {
    match crate::pyval::pop(state, FAILURE_TRACE_KEY) {
        Value::Str(trace) => Some(trace),
        _ => None,
    }
}

fn execute_read_only_inner(
    call: &ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    planned_auto_read: bool,
    failed: &mut Option<ToolError>,
) -> Value {
    if let Some(error) = call.argument_error {
        return tool_result_denied(error, None);
    }
    let Some(entry) =
        get_tool_py(&call.name).filter(|entry| entry.kind_class == KindClass::ReadOnly)
    else {
        return tool_result_denied("tool_not_allowed", None);
    };
    if entry
        .daemon_kind
        .as_deref()
        .is_some_and(|kind| LOCAL_CUSTODY_READ_KINDS.contains(&kind))
        && !full_access(runtime.state)
    {
        return tool_result_denied_with(
            "agent_access_restricted",
            Some(&PyStr::from(
                "Custody lineage is unavailable while this provider's agent access is restricted. Set it to full in Settings → AI providers, or use the desktop workflow.",
            )),
            Some(&agent_access_remediation()),
        );
    }
    if crate::consent::private_wallet_read(&entry.name) && !full_access(runtime.state) {
        return tool_result_denied_with(
            "agent_access_restricted",
            Some(&PyStr::from(
                "Sharing wallet addresses or signers requires full agent access.",
            )),
            Some(&agent_access_remediation()),
        );
    }
    if !planned_auto_read && !is_advertised(entry, runtime.state) {
        return tool_result_denied("tool_not_advertised", None);
    }
    match read(entry, call, runtime, host, planned_auto_read) {
        Ok(result) => result,
        Err(error) => {
            let denial = denial_for_ref(&error, Some(&entry.name));
            *failed = Some(error);
            denial
        }
    }
}

fn read(
    entry: &'static ToolEntry,
    call: &ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    planned_auto_read: bool,
) -> Result<Value, ToolError> {
    validate_arguments(entry, &call.arguments)?;
    if entry.name == "read_skill_reference" {
        let Some(Value::Str(name)) = get(&call.arguments, "name") else {
            return Err(
                AppError::new("validation", "read_skill_reference requires a name string").into(),
            );
        };
        let reference = read_skill_reference(name)?;
        return Ok(redact_ai_tool_result(&dict([
            ("ok", Value::Bool(true)),
            ("envelope", success("read_skill_reference", reference)),
        ])));
    }
    if call.name.is(LOAD_TOOLS_NAME) {
        return Ok(load_tool_areas(call, runtime.state));
    }
    if entry.name == crate::failures::RECENT_FAILURES_TOOL {
        // In-memory records, filtered to the open book and this reader.
        return crate::failures::read_recent(&call.arguments, runtime, host);
    }
    let Some(kind) = entry.daemon_kind.as_deref() else {
        return Ok(tool_result_denied("tool_not_allowed", None));
    };
    if entry.requires_consent() && !consented(runtime.state, &call.call_id) {
        // Auto-reads skip consented tools, and the chat loop asks first:
        // reaching here without a bound consent is a request nobody made.
        return Ok(tool_result_denied("consent_required", None));
    }
    if entry.name == "ui.wallets.read_document" {
        // Not one request-loop callback: the model call runs between two.
        let payload = crate::chat_imports::read_chat_document(&call.arguments, runtime, host)?;
        return Ok(redact_ai_tool_result(&dict([
            ("ok", Value::Bool(true)),
            ("envelope", success(kind, payload)),
        ])));
    }
    let data_root = runtime.data_root.to_owned();
    // `_ai_read_wants_maintenance`: decided on the catalog entry, so a
    // model's wire-name call refreshes like the planner's dotted auto-read
    // (fix round 7, 09912e4c0). A visual refreshes only for the report
    // sources whose read tools already do.
    let wants = AUTO_JOURNAL_REFRESH_TOOLS.contains(&entry.name.as_str())
        && (entry.name != "ui.visuals.render"
            || crate::visuals::JOURNAL_SOURCES
                .iter()
                .any(|source| get(&call.arguments, "source") == Some(&s(*source))));
    let refresh = wants && !runtime.is("read_maintenance", "disabled");
    let state = &mut *runtime.state;
    let mut work = |book: &mut dyn Book| -> Result<Value, ToolError> {
        assert_scope(book, &data_root, state)?;
        let mut metadata: Vec<(Key, Value)> = Vec::new();
        let mut auto_sync_data = None;
        if refresh {
            let attempted =
                get(state, "auto_sync_attempted").is_some_and(kassiber_envelope::truthy);
            let maintenance = book.maintain_for_read(attempted)?;
            if let Some(auto_sync) = maintenance.auto_sync {
                // The busy answer comes before Python's execution wrapper
                // marks the turn as attempted.
                if get(&auto_sync, "reason")
                    != Some(&Value::Str("project_operation_in_progress".into()))
                {
                    kassiber_envelope::set(state, "auto_sync_attempted", Value::Bool(true));
                }
                kassiber_envelope::set(state, "auto_sync", auto_sync.clone());
                metadata.push((
                    Key::from("auto_sync"),
                    success("ui.wallets.sync", auto_sync.clone()),
                ));
                auto_sync_data = Some(auto_sync);
            }
            if let Some(processed) = maintenance.journals {
                kassiber_envelope::set(state, "auto_journal_process", processed.clone());
                metadata.push((
                    Key::from("auto_journal_process"),
                    success("ui.journals.process", processed),
                ));
            }
        }
        let mut payload = projections::stale_journal_figures_for_ai(
            kind,
            projections::read_for_ai(
                entry,
                kind,
                &call.arguments,
                state,
                auto_sync_data.as_ref(),
                book,
            )?,
        );
        payload = projections::partial_basis_for_ai(kind, payload);
        if get(state, crate::failures::STATE_CHAT_TURN).is_some() {
            crate::chat::private::prepare_figures(kind, &call.arguments, &mut payload);
        }
        crate::chat::rank::observe(state, kind, &call.arguments, &payload);
        if planned_auto_read && kind == "ui.report.blockers" {
            payload =
                projections::readiness_summary(payload, crate::planner::AUTO_CONTEXT_LIST_LIMIT);
        }
        if SAFETY_COMPOSITES.contains(&kind) {
            if let Some(mut safety @ Value::Dict(_)) = get(&payload, "safety").cloned() {
                let contacted = auto_sync_data.is_some();
                kassiber_envelope::set(&mut safety, "network_contacted", Value::Bool(contacted));
                kassiber_envelope::set(
                    &mut safety,
                    "network_contact_reason",
                    if contacted {
                        s("opt_in_freshness_sync")
                    } else {
                        Value::Null
                    },
                );
                kassiber_envelope::set(&mut payload, "safety", safety);
            }
        }
        let mut result = vec![
            (Key::from("ok"), Value::Bool(true)),
            (Key::from("envelope"), success(kind, payload)),
        ];
        if kind != "ui.report.blockers" && sync_payload_has_errors(auto_sync_data.as_ref()) {
            let blockers = book.report_blockers(auto_sync_data.as_ref())?;
            result.push((
                Key::from("auto_report_blockers"),
                success(
                    "ui.report.blockers",
                    projections::refresh_failure_for_ai(&blockers),
                ),
            ));
        }
        result.extend(metadata);
        Ok(Value::Dict(result))
    };
    let result = host.on_request_loop(&mut work)?;
    Ok(redact_ai_tool_result(&result))
}

/// `LOAD_TOOLS_NAME`.
pub const LOAD_TOOLS_NAME: &str = "load_tools";

/// A resolved provider grant takes precedence over the legacy device-only
/// state. A loopback route cannot override an explicit restriction.
pub fn full_access(state: &Value) -> bool {
    get(state, "provider_full_access").or_else(|| get(state, "provider_on_device"))
        == Some(&Value::Bool(true))
}

/// `_load_tool_areas_for_ai(call, runtime)`: the requested areas' schemas
/// are authorized now and offered from the next round. Python returns this
/// result unredacted; it names tools only.
fn load_tool_areas(call: &ParsedCall, state: &mut Value) -> Value {
    let enabled = get(state, "load_tools_enabled").is_some_and(kassiber_envelope::truthy);
    if !enabled || !matches!(get(state, "advertised_tools"), Some(Value::List(_))) {
        return tool_result_denied("tool_not_advertised", None);
    }
    let mut areas: Vec<Value> = Vec::new();
    if let Some(Value::List(requested)) = get(&call.arguments, "areas") {
        for area in requested {
            if !areas.contains(area) {
                areas.push(area.clone());
            }
        }
    }
    let names: Vec<&str> = areas
        .iter()
        .filter_map(|area| match area {
            Value::Str(area) => area.as_str(),
            _ => None,
        })
        .collect();
    let profile = match get(state, "tool_profile") {
        Some(Value::Str(profile)) => profile.as_str(),
        _ => None,
    };
    let mut entries = crate::select::build_area_tools(&names, profile);
    crate::chat::review_tools(&mut entries);
    let definitions = crate::select::strip_on_device_only(entries, full_access(state));
    let Some(Value::List(advertised)) = get(state, "advertised_tools") else {
        unreachable!("checked above");
    };
    let (offered, mut added): (Vec<_>, Vec<_>) = definitions.iter().copied().partition(|tool| {
        advertised
            .iter()
            .any(|name| matches!(name, Value::Str(name) if name.is(tool.provider_name())))
    });
    // Only the chat loop with a staged table can grant these tools.
    added.retain(|tool| !crate::workbook::TOOL_NAMES.contains(&tool.name.as_str()));
    let added_names: Vec<Value> = added.iter().map(|tool| s(tool.provider_name())).collect();
    let mut advertised = advertised.clone();
    advertised.extend(added_names.iter().cloned());
    kassiber_envelope::set(state, "advertised_tools", Value::List(advertised));
    let mut pending = match crate::pyval::pop(state, "pending_tool_definitions") {
        Value::List(pending) => pending,
        _ => Vec::new(),
    };
    pending.extend(added.iter().map(|tool| crate::chat::definition(tool)));
    kassiber_envelope::set(state, "pending_tool_definitions", Value::List(pending));
    dict([
        ("ok", Value::Bool(true)),
        (
            "envelope",
            success(
                LOAD_TOOLS_NAME,
                dict([
                    ("areas", Value::List(areas)),
                    ("added_tools", Value::List(added_names)),
                    ("already_offered", Value::from(offered.len())),
                ]),
            ),
        ),
    ])
}

/// `_sync_payload_has_errors(payload)`: the refresh failed, or a source did.
pub fn sync_payload_has_errors(payload: Option<&Value>) -> bool {
    let Some(payload @ Value::Dict(_)) = payload else {
        return false;
    };
    if get(payload, "ok") == Some(&Value::Bool(false)) {
        return true;
    }
    matches!(get(payload, "results"), Some(Value::List(rows)) if rows.iter().any(|row| {
        matches!(row, Value::Dict(_))
            && match get(row, "status") {
                Some(status) if kassiber_envelope::truthy(status) => {
                    kassiber_pytext::lower(&kassiber_envelope::py_str(status)) == "error"
                }
                _ => false,
            }
    }))
}

/// `_assert_ai_runtime_database_scope` and the frozen book check.
pub(crate) fn assert_scope(
    book: &mut dyn Book,
    data_root: &str,
    state: &Value,
) -> Result<(), ToolError> {
    if !book.database_in_scope(data_root)? {
        return Err(AppError::new(
            "stale_context",
            "The active project changed while the AI turn was running",
        )
        .with_hint("Ask the assistant again in the current project.")
        .retryable(true)
        .into());
    }
    let (Some(expected_workspace), Some(expected_profile)) = (
        get(state, "scope_workspace_id"),
        get(state, "scope_profile_id"),
    ) else {
        return Ok(());
    };
    let (workspace, profile) = book.context()?;
    if &workspace != expected_workspace || &profile != expected_profile {
        return Err(AppError::new(
            "stale_context",
            "The active book changed while the AI turn was running",
        )
        .with_hint("Ask the assistant again in the current book.")
        .with_details(dict([
            ("expected_workspace_id", expected_workspace.clone()),
            ("expected_profile_id", expected_profile.clone()),
            ("current_workspace_id", workspace),
            ("current_profile_id", profile),
        ]))
        .retryable(true)
        .into());
    }
    Ok(())
}

/// The refusal for a tool whose service is not native yet.
pub fn not_native(name: &str, owner: &str) -> AppError {
    AppError::new(
        "not_implemented",
        format!("AI tool {name} is not implemented in the Rust backend yet ({owner})"),
    )
}

/// The model-visible bytes of a result: `json.dumps(json_ready(
/// redact_ai_tool_result(result)), sort_keys=True, separators=(",", ":"))`.
pub fn model_output(result: &Value) -> String {
    crate::planner::model_json(&redact_ai_tool_result(result))
}

/// The model's copy of a tool result, as the chat loop feeds it back to the
/// provider: the secret floor and the location scrub, a visual reduced to
/// its digest (its rows are for the screen), then [`model_output`].
pub fn model_copy(result: &Value) -> String {
    model_output(&crate::visuals::tool_result_for_model(
        &redact_ai_tool_result(result),
    ))
}

/// `_run_auto_read_tools`: run the planner's reads that are local, read-only
/// and advertised this turn, emitting the `ai.chat.status`,
/// `ai.chat.tool_call` and `ai.chat.tool_result` records (without
/// `request_id`), and return the context message for the model, if any.
pub fn run_auto_reads(
    planned: &[crate::planner::AutoRead],
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    emit: &mut dyn FnMut(Value),
    cancelled: &dyn Fn() -> bool,
) -> Option<String> {
    run_auto_reads_pinned(planned, false, runtime, host, emit, cancelled)
}

/// [`run_auto_reads`] where `pinned_first` says `planned[0]` is the pinned
/// item's review read: when it ran, its entry gets the pinned budget.
pub fn run_auto_reads_pinned(
    planned: &[crate::planner::AutoRead],
    pinned_first: bool,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    emit: &mut dyn FnMut(Value),
    cancelled: &dyn Fn() -> bool,
) -> Option<String> {
    if planned.is_empty() {
        return None;
    }
    emit(success(
        "ai.chat.status",
        dict([
            ("phase", s("reading_local_context")),
            ("label", s("Reading local context")),
        ]),
    ));
    let advertised: Vec<PyStr> = match get(runtime.state, "advertised_tools") {
        Some(Value::List(names)) => names
            .iter()
            .filter_map(|name| match name {
                Value::Str(name) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut context = Vec::new();
    let mut pinned_ran = false;
    for (index, read) in planned.iter().enumerate() {
        if cancelled() {
            return None;
        }
        let call = ParsedCall::new(
            format!("auto_read_{}", index + 1),
            read.name,
            read.arguments.clone(),
        );
        let Some(entry) = crate::catalog::get_tool(read.name)
            .filter(|entry| entry.kind_class == KindClass::ReadOnly)
        else {
            continue;
        };
        // Auto-reads run without consent, so they never leave the machine.
        if entry.requires_consent() || !advertised.iter().any(|name| name.is(entry.provider_name()))
        {
            continue;
        }
        let arguments = crate::redact::redact_tool_arguments(&read.arguments);
        emit(success(
            "ai.chat.tool_call",
            dict([
                ("call_id", Value::Str(call.call_id.clone())),
                ("name", s(entry.name.as_str())),
                ("arguments", arguments.clone()),
                ("kind_class", s(entry.kind_class.as_str())),
                ("needs_consent", Value::Bool(false)),
            ]),
        ));
        let mut result = execute_read_only(&call, runtime, host, true);
        if let Some(trace) = take_failure_trace(runtime.state) {
            kassiber_envelope::set(&mut result, "trace_id", Value::Str(trace));
        }
        crate::provenance::record_tool_usage(
            runtime.state,
            &PyStr::from(entry.name.as_str()),
            &result,
        );
        emit(tool_result_record(&call.call_id, &result));
        pinned_ran |= pinned_first && index == 0;
        // Only argument-free readiness and the daemon's opaque table
        // handles may be prefetched in Private. Project before formatting.
        if get(runtime.state, "private_sharing") == Some(&Value::Bool(true))
            || (entry.name == "ui.report.blockers" && runtime.is("tool_profile", "scoped"))
        {
            if !matches!(
                entry.name.as_str(),
                "ui.wallets.analyze_file" | "ui.report.blockers"
            ) {
                continue;
            }
            let Some(summary) = crate::chat::private::automatic(&entry.name, &result) else {
                continue;
            };
            result = summary;
        }
        context.push(crate::planner::context_record(
            &entry.name,
            &read.arguments,
            &result,
        ));
    }
    if context.is_empty() || cancelled() {
        return None;
    }
    Some(if pinned_ran {
        crate::planner::pinned_auto_tool_context_for_model(&context)
    } else {
        crate::planner::auto_tool_context_for_model(&context)
    })
}

/// The `ai.chat.tool_result` record: `{"call_id", **redacted_result}`.
pub fn tool_result_record(call_id: &PyStr, result: &Value) -> Value {
    let mut data = vec![(Key::from("call_id"), Value::Str(call_id.clone()))];
    if let Value::Dict(pairs) = redact_ai_tool_result(result) {
        for (key, value) in pairs {
            match data.iter_mut().find(|(existing, _)| *existing == key) {
                Some((_, slot)) => *slot = value,
                None => data.push((key, value)),
            }
        }
    }
    success("ai.chat.tool_result", Value::Dict(data))
}
