//! The mutating executor (`_execute_mutating_ai_tool`, `kassiber/daemon.py`)
//! and the custody AI audit around consented custody writes.
//!
//! Gates run in Python's order: argument errors, the catalog and its
//! `kind_class`, the local-provider custody gate, the per-turn advertised
//! set. Then, unlike Python, which leaves it to its chat loop, the call must
//! carry a consent bound to its call id (`consented_call_ids`): nothing here
//! writes the book or contacts the network on a request the user did not
//! approve. Then the schema and the route. Every write reaches the native
//! service the desktop and CLI use, authored `ai_tool` where Python authors
//! it so, on the daemon's request loop after the frozen project and book
//! check, and every result is redacted before it leaves this module.

use kassiber_envelope::{dict, get, s, set, success, AppError};
use kassiber_pyjson::{Key, PyStr, Value};

use crate::catalog::{get_tool_py, KindClass, ToolEntry};
use crate::executor::{
    assert_scope, consented, is_advertised, tool_result_denied, Book, JobReply, JobStep, ReadHost,
    Runtime,
};
use crate::projections::{redact_evidence_for_ai, redact_source_funds_for_ai};
use crate::redact::redact_ai_tool_result;
use crate::validate::validate_arguments;
use crate::ToolError;

/// `_CUSTODY_GAP_MUTATING_DAEMON_KINDS`.
pub const CUSTODY_GAP_MUTATING_KINDS: [&str; 1] = ["ui.custody.review.apply"];

/// `_SOURCE_FUNDS_MUTATING_AI_DAEMON_KINDS`.
const SOURCE_FUNDS_MUTATIONS: [&str; 13] = [
    "ui.source_funds.sources.create",
    "ui.source_funds.links.create",
    "ui.source_funds.links.review",
    "ui.source_funds.suggest",
    "ui.source_funds.links.bulk_review",
    "ui.source_funds.sources.attach",
    "ui.source_funds.links.attach",
    "ui.source_funds.assemble",
    "ui.source_funds.cases.save",
    "ui.source_funds.export_pdf",
    "ui.source_funds.export_bundle",
    "ui.source_funds.bank_lines.accept",
    "ui.source_funds.bank_lines.reject",
];

/// The commercial writes whose payloads pass the evidence filter.
const COMMERCIAL_MUTATIONS: [&str; 3] = [
    "ui.btcpay.provenance.review",
    // Seeding suggestions upserts link rows, so it is declared mutating.
    "ui.btcpay.provenance.suggest",
    "ui.documents.create",
];

/// `_execute_mutating_ai_tool`'s hint: a reversible tool's successful
/// result names the call that takes the change back, so the model (or the
/// user via the model) can undo it without reconstructing ids.
fn with_undo(entry: &ToolEntry, call: &crate::executor::ParsedCall, mut result: Value) -> Value {
    if !entry.reversible || get(&result, "ok") != Some(&Value::Bool(true)) {
        return result;
    }
    let Some(mut envelope @ Value::Dict(_)) = get(&result, "envelope").cloned() else {
        return result;
    };
    let Some(mut data @ Value::Dict(_)) = get(&envelope, "data").cloned() else {
        return result;
    };
    let now = crate::clock::now_utc_us();
    if let Some(hint) = crate::undo::undo_hint(&entry.name, &call.arguments, &data, now) {
        set(&mut data, "undo", hint);
        set(&mut envelope, "data", data);
        set(&mut result, "envelope", envelope);
    }
    result
}

/// Grouped updates return a fresh read of the saved row. Compare before
/// redaction, since comparing two redacted values would prove nothing.
/// Only claim verification for fields that can be compared exactly here.
fn verified_fields(arguments: &Value, saved: &Value) -> Value {
    let mut verified = Vec::new();
    if matches!(get(arguments, "transaction"), Some(Value::Str(_)))
        && get(arguments, "transaction") == get(saved, "transaction_id")
    {
        for key in [
            "note",
            "tags",
            "excluded",
            "review_status",
            "taxable",
            "at_regime",
            "at_category",
            "kind",
        ] {
            let Some(requested) = get(arguments, key) else {
                continue;
            };
            let stored = get(saved, if key == "kind" { "kind_override" } else { key });
            let matches = match (key, requested, stored) {
                ("note", Value::Null, Some(value)) => value == &s(""),
                ("tags", Value::List(labels), Some(Value::List(tags))) => {
                    labels.len() == tags.len()
                        && labels
                            .iter()
                            .all(|label| tags.iter().any(|tag| get(tag, "label") == Some(label)))
                        && tags.iter().all(|tag| {
                            get(tag, "label").is_some_and(|label| labels.contains(label))
                        })
                }
                _ => Some(requested) == stored,
            };
            if matches {
                verified.push(s(key));
            }
        }
    }
    Value::List(verified)
}

/// `CustodyAiConsentAudit`: the consent facts a custody write is audited with.
#[derive(Clone, Debug, PartialEq)]
pub struct CustodyAudit {
    pub provider_kind: String,
    pub model: String,
    pub consent_decision: String,
    pub consent_requested_at: String,
    pub consent_decided_at: String,
}

/// `_execute_mutating_ai_tool(call, runtime, custody_audit=...)`.
pub fn execute_mutating(
    call: &crate::executor::ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    custody_audit: Option<&CustodyAudit>,
) -> Value {
    let mut failed = None;
    let result = execute_mutating_inner(call, runtime, host, custody_audit, &mut failed);
    crate::executor::observe(call, runtime, false, &result, failed.as_ref());
    result
}

fn execute_mutating_inner(
    call: &crate::executor::ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    custody_audit: Option<&CustodyAudit>,
    failed: &mut Option<ToolError>,
) -> Value {
    if let Some(error) = call.argument_error {
        return tool_result_denied(error, None);
    }
    let Some(entry) =
        get_tool_py(&call.name).filter(|entry| entry.kind_class == KindClass::Mutating)
    else {
        return tool_result_denied("tool_not_allowed", None);
    };
    if entry
        .daemon_kind
        .as_deref()
        .is_some_and(|kind| CUSTODY_GAP_MUTATING_KINDS.contains(&kind))
        && !crate::executor::full_access(runtime.state)
    {
        return crate::executor::custody_gap_restricted();
    }
    if !is_advertised(entry, runtime.state) {
        return tool_result_denied("tool_not_advertised", None);
    }
    if !consented(runtime.state, &call.call_id) {
        // The chat loop records the user's decision for this call id; a
        // write that reaches here without it is a request nobody approved.
        return tool_result_denied("consent_required", None);
    }
    match mutate(entry, call, runtime, host, custody_audit) {
        Ok(result) => with_undo(entry, call, result),
        Err(ToolError::App(error)) => {
            if error.code == "ai_cancelled" {
                if let Some(audit) = custody_audit {
                    let _ = record_nonexecuted_custody_call(
                        call,
                        runtime,
                        host,
                        audit,
                        "cancelled",
                        "cancelled_after_consent",
                    );
                }
            }
            let denial = crate::executor::tool_result_from_app_error(&error, Some(&entry.name));
            *failed = Some(ToolError::App(error));
            denial
        }
        // The mutating executor has no lock-contention branch: Python's
        // `except Exception` answers every other failure the same way.
        Err(error @ (ToolError::Busy | ToolError::Unexpected)) => {
            *failed = Some(error);
            tool_result_denied(
                "tool_error",
                Some(&PyStr::from("AI tool execution failed unexpectedly")),
            )
        }
    }
}

/// `{"ok": True, "envelope": build_envelope(kind, payload)}`.
fn envelope(kind: &str, payload: Value) -> Value {
    dict([
        ("ok", Value::Bool(true)),
        ("envelope", success(kind, payload)),
    ])
}

/// `_run_scoped_ai_mutation(runtime, callback)`: the frozen project and book
/// check, then the write, then the result redaction.
fn scoped(
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    write: &mut dyn FnMut(&mut dyn Book, &mut Value) -> Result<Value, ToolError>,
) -> Result<Value, ToolError> {
    let data_root = runtime.data_root.to_owned();
    let state = &mut *runtime.state;
    let mut work = |book: &mut dyn Book| -> Result<Value, ToolError> {
        assert_scope(book, &data_root, state)?;
        // Only a successful capture is reusable within this daemon-owned
        // turn. Plaintext projects have no restore point.
        if get(state, "restore_point").is_none() {
            if let Some(point) = book.before_write()? {
                set(state, "restore_point", s(point));
            }
        }
        write(book, state)
    };
    Ok(redact_ai_tool_result(&host.on_request_loop(&mut work)?))
}

/// A job beside the request loop. Each question is a turn of its own, so the
/// user can lock, go offline or use the app while it runs.
fn beside_the_loop(
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    arguments: &Value,
    ask: &mut dyn FnMut(&mut dyn Book, JobStep<'_>) -> Result<JobReply, ToolError>,
    answer: &dyn Fn(Value) -> Value,
) -> Result<Value, ToolError> {
    let mut step = JobStep::Start(arguments);
    loop {
        let mut running = None;
        let mut poll = |book: &mut dyn Book| {
            Ok(match ask(book, step)? {
                JobReply::Ready(payload) => answer(payload),
                JobReply::Running(id) => {
                    running = Some(id);
                    Value::Null
                }
            })
        };
        let reply = match step {
            JobStep::Start(_) => scoped(runtime, host, &mut |book, _| poll(book))?,
            // A running job already has its checkpoint. Keep the scope
            // check on every poll and allow Stop after cancellation.
            JobStep::Ask(_) | JobStep::Stop(_) => {
                redact_ai_tool_result(&host.on_cleanup(&mut |book| {
                    assert_scope(book, runtime.data_root, runtime.state)?;
                    poll(book)
                })?)
            }
        };
        let Some(id) = running else {
            return Ok(reply);
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        step = if host.stopped() {
            JobStep::Stop(id)
        } else {
            JobStep::Ask(id)
        };
    }
}

/// `_optional_str_arg(args, key)`: a stripped string, `None` when absent or
/// blank.
fn optional_str_arg(arguments: &Value, key: &str) -> Result<Option<PyStr>, AppError> {
    match get(arguments, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(text)) => {
            let stripped = kassiber_pytext::strip_py(text);
            Ok(stripped.code_points().next().is_some().then_some(stripped))
        }
        Some(other) => Err(
            AppError::new("validation", format!("{key} must be a string"))
                .with_details(dict([("type", s(kassiber_envelope::type_name(other)))])),
        ),
    }
}

/// `_required_str_arg(args, key, label)`.
pub(crate) fn required_str_arg(
    arguments: &Value,
    key: &str,
    label: &str,
) -> Result<PyStr, AppError> {
    optional_str_arg(arguments, key)?.ok_or_else(|| {
        AppError::new("validation", format!("{label} is required."))
            .with_hint(format!("Enter {}.", label.to_lowercase()))
    })
}

/// `_attach_chat_file_ai_payload(conn, runtime, arguments)`: keep one of the
/// chat's files as evidence on a transaction (#693), the same managed copy
/// `ui.attachments.add` makes from the picker. The file comes from the
/// chat's grant by id, never from a path argument; it documents the
/// transaction and changes no accounting by itself.
fn attach_chat_file(
    book: &mut dyn Book,
    state: &Value,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let unknown = unknown_keys(arguments, &["transaction", "file", "label"]);
    if !unknown.is_empty() {
        return Err(AppError::new(
            "validation",
            "ui.attachments.add_from_chat received unsupported fields",
        )
        .with_details(dict([("unknown", Value::List(unknown))]))
        .into());
    }
    let chat_file = crate::chat::files::ai_chat_file(state, arguments, None)?;
    let transaction = required_str_arg(arguments, "transaction", "Transaction")?;
    let label = optional_str_arg(arguments, "label")?;
    let field = |key: &str| get(&chat_file, key).cloned().unwrap_or(Value::Null);
    let request = dict([
        ("transaction", Value::Str(transaction)),
        ("file", field("source_file")),
        (
            "label",
            label.clone().map_or_else(|| field("filename"), Value::Str),
        ),
    ]);
    let mut payload = book.mutate("ui.attachments.add", &request, "ai_tool")?;
    if !crate::executor::full_access(state) {
        // The note gave a restricted provider the extension only. A label it
        // chose itself may come back; the file's own name never does.
        let mut withheld = vec!["original_filename", "filename"];
        if label.is_none() {
            withheld.extend(["label", "display_label"]);
        }
        if let Value::Dict(pairs) = &mut payload {
            pairs.retain(|(key, _)| !withheld.iter().any(|name| *key == Key::from(*name)));
        }
    }
    Ok(payload)
}

fn unknown_keys(arguments: &Value, allowed: &[&str]) -> Vec<Value> {
    let mut unknown: Vec<PyStr> = match arguments {
        Value::Dict(pairs) => pairs
            .iter()
            .filter_map(|(key, _)| match key {
                Key::Str(name) if !allowed.iter().any(|known| name.is(known)) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    unknown.sort();
    unknown.into_iter().map(Value::Str).collect()
}

/// `{**arguments, key: value}`.
fn with(arguments: &Value, key: &str, value: Value) -> Value {
    let mut arguments = arguments.clone();
    set(&mut arguments, key, value);
    arguments
}

/// Whether the call asks for a Kassiber Proof.
pub(crate) fn proven(arguments: &Value) -> bool {
    get(arguments, "proof") == Some(&Value::Bool(true))
}

/// The answer for an export that was saved on this computer.
fn saved(kind: &str, mut payload: Value) -> Value {
    set(&mut payload, "artifact_kind", s(kind));
    set(&mut payload, "saved_locally", Value::Bool(true));
    envelope(kind, payload)
}

const CONFIRMATION_PDF: &str = "ui.reports.export_transaction_confirmation_pdf";
pub const ANNUAL_ALL: &str = "ui.reports.export_annual_all";
pub const ANNUAL_PDF: &str = "ui.reports.export_year_handoff_pdf";
pub const ANNUAL_CSV: &str = "ui.reports.export_year_handoff_csv";
pub const FULL_ALL: &str = "ui.reports.export_full_all";
pub const EXIT_ALL: &str = "ui.reports.export_exit_tax_all";
pub const WEALTH_ALL: &str = "ui.reports.export_wealth_all";
pub const E1KV_ALL: &str = "ui.reports.export_austrian_e1kv_all";
pub(crate) const EXPORT_GUIDE: &str = "For a year-end handoff use report=annual with the requested year on the active book's tax calendar and format=all (PDF, XLSX and CSV together) or one of pdf, xlsx, csv. capital_gains is CSV only. Never drop the requested year, change an explicitly requested report, or retry an unsupported format. Check the tool schema, not diagnostics.";

/// `_ai_report_export_target(arguments)`: the export kind and the arguments
/// it may receive.
pub fn report_export_target(arguments: &Value) -> Result<(&'static str, Value), AppError> {
    let (Some(Value::Str(report)), Some(Value::Str(format))) =
        (get(arguments, "report"), get(arguments, "format"))
    else {
        return Err(AppError::new(
            "validation",
            "ui.reports.export requires report and format",
        ));
    };
    if report.is("transaction_confirmation") {
        let allowed = ["report", "format", "transaction", "language", "amounts"];
        if !format.is("pdf") || !unknown_keys(arguments, &allowed).is_empty() {
            return Err(AppError::new(
                "validation",
                "A confirmation accepts only PDF, transaction, language and optional amounts.",
            ));
        }
        let transaction = required_str_arg(arguments, "transaction", "Transaction")?;
        if get(arguments, "transaction") != Some(&Value::Str(transaction.clone())) {
            return Err(AppError::new("validation", "Use the exact transaction ID."));
        }
        let language = required_str_arg(arguments, "language", "Language")?;
        return Ok((
            CONFIRMATION_PDF,
            dict([
                ("transaction_id", Value::Str(transaction)),
                ("language", Value::Str(language)),
                (
                    "amounts",
                    get(arguments, "amounts")
                        .cloned()
                        .unwrap_or_else(|| s("original")),
                ),
            ]),
        ));
    }
    if get(arguments, "amounts").is_some() || get(arguments, "language").is_some() {
        return Err(AppError::new(
            "validation",
            "Only transaction confirmations accept amounts and language.",
        ));
    }
    let mapping = [
        ("annual", "all", ANNUAL_ALL),
        ("annual", "pdf", ANNUAL_PDF),
        ("annual", "xlsx", "ui.reports.export_year_handoff"),
        ("annual", "csv", ANNUAL_CSV),
        ("full", "all", FULL_ALL),
        ("wealth", "all", WEALTH_ALL),
        ("exit_tax", "all", EXIT_ALL),
        ("austrian_e1kv", "all", E1KV_ALL),
        ("full", "pdf", "ui.reports.export_pdf"),
        ("full", "xlsx", "ui.reports.export_xlsx"),
        ("full", "csv", "ui.reports.export_csv"),
        ("summary", "pdf", "ui.reports.export_summary_pdf"),
        (
            "capital_gains",
            "csv",
            "ui.reports.export_capital_gains_csv",
        ),
        (
            "austrian_e1kv",
            "pdf",
            "ui.reports.export_austrian_e1kv_pdf",
        ),
        (
            "austrian_e1kv",
            "xlsx",
            "ui.reports.export_austrian_e1kv_xlsx",
        ),
        (
            "austrian_e1kv",
            "csv",
            "ui.reports.export_austrian_e1kv_csv",
        ),
        ("exit_tax", "pdf", "ui.reports.export_exit_tax_pdf"),
        ("exit_tax", "xlsx", "ui.reports.export_exit_tax_xlsx"),
        ("wealth", "pdf", "ui.reports.export_wealth_pdf"),
        ("wealth", "xlsx", "ui.reports.export_wealth_xlsx"),
        ("wealth", "csv", "ui.reports.export_wealth_csv"),
        (
            "audit_package",
            "package",
            "ui.reports.export_audit_package",
        ),
    ];
    let Some(kind) = mapping
        .iter()
        .find(|(r, f, _)| report.is(r) && format.is(f))
        .map(|(_, _, kind)| *kind)
    else {
        return Err(AppError::new(
            "validation",
            format!(
                "Unsupported {} / {} export combination",
                kassiber_envelope::py_str(&Value::Str(report.clone())),
                kassiber_envelope::py_str(&Value::Str(format.clone()))
            ),
        )
        .with_hint(EXPORT_GUIDE)
        .with_details(dict([
            ("report", Value::Str(report.clone())),
            ("format", Value::Str(format.clone())),
        ])));
    };
    let allowed: &[&str] = match kind {
        "ui.reports.export_pdf" | "ui.reports.export_csv" => {
            &["wallet", "draft", "privacy_mode", "proof"]
        }
        // The book's tax year, resolved by the core like the Reports page's.
        "ui.reports.export_summary_pdf" => &["wallet", "wallets", "year", "draft", "privacy_mode"],
        FULL_ALL => &["wallet", "verify", "draft", "privacy_mode"],
        "ui.reports.export_xlsx" => &["wallet", "verify", "draft", "privacy_mode", "proof"],
        "ui.reports.export_capital_gains_csv" => &["year", "privacy_mode"],
        "ui.reports.export_austrian_e1kv_pdf" => &["year", "draft", "privacy_mode", "proof"],
        "ui.reports.export_austrian_e1kv_xlsx"
        | "ui.reports.export_austrian_e1kv_csv"
        | ANNUAL_PDF
        | ANNUAL_CSV
        | "ui.reports.export_year_handoff"
        | ANNUAL_ALL
        | E1KV_ALL => &["year", "draft", "privacy_mode"],
        "ui.reports.export_exit_tax_pdf" | "ui.reports.export_exit_tax_xlsx" | EXIT_ALL => {
            &["departure_date", "destination", "draft", "privacy_mode"]
        }
        "ui.reports.export_wealth_pdf"
        | "ui.reports.export_wealth_xlsx"
        | "ui.reports.export_wealth_csv"
        | WEALTH_ALL => &[
            "as_of",
            "wallet",
            "wallets",
            "include_regime",
            "include_valuation",
            "include_wallets",
            "privacy_mode",
            "draft",
        ],
        _ => &["transaction", "transactions", "source_funds_case"],
    };
    if (report.is("annual") || report.is("austrian_e1kv"))
        && !matches!(get(arguments, "year"), Some(Value::Int(_)))
    {
        return Err(AppError::new(
            "validation",
            "This report requires a tax year.",
        ));
    }
    if get(arguments, "year").is_some() && !allowed.contains(&"year") {
        return Err(
            AppError::new("validation", "This report does not accept a tax year.")
                .with_hint(EXPORT_GUIDE),
        );
    }
    if get(arguments, "proof").is_some() && !allowed.contains(&"proof") {
        return Err(AppError::new(
            "validation",
            "Only the full report, the Austrian E 1kv PDF and source-of-funds PDFs can carry a Kassiber Proof.",
        ));
    }
    if get(arguments, "draft") == Some(&Value::Bool(true)) && !allowed.contains(&"draft") {
        return Err(AppError::new(
            "validation",
            "This export does not support drafts.",
        ));
    }
    // Filtering the generic tool arguments must never widen the selected scope.
    let wallet = get(arguments, "wallet");
    let wallets = get(arguments, "wallets");
    if (wallet.is_some() && !allowed.contains(&"wallet"))
        || (wallets.is_some() && !allowed.contains(&"wallets"))
    {
        return Err(AppError::new(
            "validation",
            "This export does not support the requested wallet filter. Choose a portfolio summary or wealth statement to select wallets.",
        ));
    }
    let named =
        |v: &Value| matches!(v, Value::Str(name) if !kassiber_pytext::strip_py(name).is(""));
    if (wallet.is_some() && wallets.is_some())
        || wallet.is_some_and(|v| !named(v))
        || wallets.is_some_and(
            |v| !matches!(v, Value::List(items) if !items.is_empty() && items.iter().all(named)),
        )
    {
        return Err(AppError::new(
            "validation",
            "Select one wallet or a non-empty list of wallets.",
        ));
    }
    // The catalog is a union of several writers' options. A valid key for
    // one writer can be a scope restriction that another cannot honour.
    let mut accepted = vec!["report", "format"];
    accepted.extend_from_slice(allowed);
    let unknown = unknown_keys(arguments, &accepted);
    if !unknown.is_empty() {
        return Err(AppError::new(
            "validation",
            "This export does not support the requested options.",
        )
        .with_details(dict([("unsupported", Value::List(unknown))])));
    }
    let Value::Dict(mut forwarded) = crate::pyval::without(arguments, &["report", "format"]) else {
        unreachable!("report and format were read from a dictionary")
    };
    if allowed.contains(&"wallets") {
        if let Some(index) = forwarded
            .iter()
            .position(|(key, _)| *key == Key::from("wallet"))
        {
            let (_, wallet) = forwarded.remove(index);
            forwarded.push((Key::from("wallets"), Value::List(vec![wallet])));
        }
    }
    let mut forwarded = Value::Dict(forwarded);
    if matches!(kind, "ui.reports.export_xlsx" | FULL_ALL) {
        // The native workbook defaults to a verification appendix covering
        // every wallet. An agent must request that wider scope explicitly.
        if get(&forwarded, "verify").is_none() {
            set(&mut forwarded, "verify", Value::Bool(false));
        } else if get(&forwarded, "verify") == Some(&Value::Bool(true))
            && get(&forwarded, "privacy_mode") == Some(&Value::Bool(true))
        {
            return Err(AppError::new(
                "validation",
                "Verification sheets require wallet details.",
            ));
        }
    }
    if report.is("exit_tax")
        && (!matches!(get(&forwarded, "departure_date"), Some(Value::Str(_)))
            || !matches!(get(&forwarded, "destination"), Some(Value::Str(d)) if d.is("eu_eea") || d.is("third_country")))
    {
        return Err(AppError::new(
            "validation",
            "Exit-tax export requires departure_date and destination",
        ));
    }
    Ok((kind, forwarded))
}

/// `_coerce_wallets_sync_args(raw_args, strict=True)`.
pub fn strict_wallets_sync_args(arguments: &Value) -> Result<Value, AppError> {
    let unknown = unknown_keys(
        arguments,
        &["wallet", "all", "force_full", "process_journals"],
    );
    if !unknown.is_empty() {
        return Err(AppError::new(
            "validation",
            "ui.wallets.sync received unsupported arguments",
        )
        .with_details(dict([("unknown", Value::List(unknown))])));
    }
    let type_details = |value: &Value| dict([("type", s(kassiber_envelope::type_name(value)))]);
    let wallet = match get(arguments, "wallet") {
        None | Some(Value::Null) => None,
        Some(Value::Str(text))
            if kassiber_pytext::strip_py(text)
                .code_points()
                .next()
                .is_some() =>
        {
            Some(kassiber_pytext::strip_py(text))
        }
        Some(other) => {
            return Err(AppError::new(
                "validation",
                "ui.wallets.sync wallet must be a non-empty string",
            )
            .with_details(type_details(other)))
        }
    };
    let boolean = |key: &str| -> Result<Option<bool>, AppError> {
        match get(arguments, key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(*value)),
            Some(other) => Err(AppError::new(
                "validation",
                format!("ui.wallets.sync {key} must be a boolean"),
            )
            .with_details(type_details(other))),
        }
    };
    let all = boolean("all")?.unwrap_or(wallet.is_none());
    if all && wallet.is_some() {
        return Err(AppError::new(
            "validation",
            "ui.wallets.sync wallet and all are mutually exclusive",
        ));
    }
    let force_full = boolean("force_full")?.unwrap_or(false);
    let process_journals = boolean("process_journals")? != Some(false);
    Ok(dict([
        ("wallet", wallet.map_or(Value::Null, Value::Str)),
        ("all", Value::Bool(all)),
        ("force_full", Value::Bool(force_full)),
        ("process_journals", Value::Bool(process_journals)),
    ]))
}

/// Records an automatic report-read refresh in the turn's state, as
/// `_run_auto_sync_wallets` does: the busy answer comes before Python's
/// execution wrapper marks the turn as attempted.
pub fn record_auto_sync(state: &mut Value, payload: &Value) {
    if get(payload, "reason") != Some(&s("project_operation_in_progress")) {
        set(state, "auto_sync_attempted", Value::Bool(true));
    }
    set(state, "auto_sync", payload.clone());
}

fn mutate(
    entry: &'static ToolEntry,
    call: &crate::executor::ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    custody_audit: Option<&CustodyAudit>,
) -> Result<Value, ToolError> {
    validate_arguments(entry, &call.arguments)?;
    let arguments = &call.arguments;
    let kind = entry.daemon_kind.as_deref();
    if let Some(kind) = kind.filter(|kind| kind.starts_with("ui.chain_analysis.")) {
        return scoped(runtime, host, &mut |book, state| {
            let payload = crate::projections::chain_analysis_for_ai(kind, arguments, state, book)?;
            Ok(envelope(kind, payload))
        });
    }
    if entry.name == "ui.reports.export" {
        let (export_kind, mut export_args) = report_export_target(arguments)?;
        if proven(&export_args) {
            return beside_the_loop(
                runtime,
                host,
                &export_args,
                &mut |book, step| book.proof_export(export_kind, step),
                &|payload| saved(export_kind, redact_evidence_for_ai(&payload)),
            );
        }
        return scoped(runtime, host, &mut |book, state| {
            let payload = if export_kind == CONFIRMATION_PDF {
                let (Some(workspace @ Value::Str(_)), Some(profile @ Value::Str(_))) = (
                    get(state, "scope_workspace_id"),
                    get(state, "scope_profile_id"),
                ) else {
                    return Err(AppError::new(
                        "stale_context",
                        "Transaction confirmation has no frozen book scope",
                    )
                    .retryable(true)
                    .into());
                };
                set(&mut export_args, "workspace_id", workspace.clone());
                set(&mut export_args, "profile_id", profile.clone());
                let saved = book.mutate(export_kind, &export_args, "gui")?;
                // Never pass through a path or the desktop preview's PDF/SVG data.
                let mut metadata = dict([
                    ("format", s("pdf")),
                    ("scope", s("transaction_confirmation")),
                ]);
                for field in ["pages", "bytes"] {
                    if let Some(number @ Value::Int(_)) = get(&saved, field) {
                        set(&mut metadata, field, number.clone());
                    }
                }
                if let Some(code) = get(&saved, "verify_qr") {
                    let code = crate::projections::only(code, &["status", "reason"]);
                    set(&mut metadata, "verify_qr", code);
                }
                metadata
            } else {
                redact_evidence_for_ai(&book.mutate(export_kind, &export_args, "gui")?)
            };
            Ok(saved(export_kind, payload))
        });
    }
    if entry.name == "ui.source_funds.export" {
        let format = get(arguments, "format");
        if !matches!(format, Some(Value::Str(f)) if f.is("pdf") || f.is("bundle")) {
            return Err(AppError::new(
                "validation",
                "ui.source_funds.export format must be pdf or bundle",
            )
            .into());
        }
        let case = match get(arguments, "case") {
            Some(Value::Str(text)) => kassiber_pytext::strip_py(text),
            _ => PyStr::new(),
        };
        if case.code_points().next().is_none() {
            return Err(AppError::new(
                "validation",
                "ui.source_funds.export requires a saved case",
            )
            .into());
        }
        let export_kind = if format == Some(&s("pdf")) {
            "ui.source_funds.export_pdf"
        } else {
            "ui.source_funds.export_bundle"
        };
        let mut export_args = dict([("case", Value::Str(case))]);
        if proven(arguments) {
            if export_kind != "ui.source_funds.export_pdf" {
                return Err(AppError::new(
                    "validation",
                    "Only the source-of-funds PDF can carry a Kassiber Proof.",
                )
                .into());
            }
            set(&mut export_args, "proof", Value::Bool(true));
            return beside_the_loop(
                runtime,
                host,
                &export_args,
                &mut |book, step| book.proof_export(export_kind, step),
                &|payload| saved(export_kind, redact_source_funds_for_ai(&payload)),
            );
        }
        return scoped(runtime, host, &mut |book, _| {
            let payload = book.mutate(export_kind, &export_args, "gui")?;
            Ok(saved(export_kind, redact_source_funds_for_ai(&payload)))
        });
    }
    let Some(kind) = kind else {
        return Ok(tool_result_denied("tool_not_allowed", None));
    };
    match kind {
        "ui.wallets.sync" => {
            let args = strict_wallets_sync_args(arguments)?;
            // The assistant's consent covers refreshing sources; it does not
            // author transfer pairs, so the journal step only rebuilds.
            scoped(runtime, host, &mut |book, _| {
                Ok(envelope(kind, book.mutate(kind, &args, "ai_tool")?))
            })
        }
        "ui.journals.process" => {
            let unknown = unknown_keys(arguments, &[]);
            if !unknown.is_empty() {
                return Err(AppError::new(
                    "validation",
                    "ui.journals.process received unsupported arguments",
                )
                .with_details(dict([("unknown", Value::List(unknown))]))
                .into());
            }
            // "Process journals" consent rebuilds derived state only.
            scoped(runtime, host, &mut |book, _| {
                Ok(envelope(
                    kind,
                    book.mutate(kind, &Value::Dict(Vec::new()), "ai_tool")?,
                ))
            })
        }
        "ui.review.apply" => scoped(runtime, host, &mut |book, state| {
            let full_access = crate::executor::full_access(state);
            Ok(envelope(kind, book.review(kind, arguments, full_access)?))
        }),
        "ui.journals.quarantine.resolve" => scoped(runtime, host, &mut |book, _| {
            Ok(envelope(kind, book.mutate(kind, arguments, "ai_tool")?))
        }),
        "ui.rates.history.fetch" => beside_the_loop(
            runtime,
            host,
            arguments,
            &mut |book, step| book.price_history(step),
            &|payload| envelope(kind, payload),
        ),
        "ui.rates.rebuild" | "ui.rates.latest" | "ui.maintenance.configure" => {
            scoped(runtime, host, &mut |book, _| {
                Ok(envelope(kind, book.mutate(kind, arguments, "gui")?))
            })
        }
        "ui.maintenance.run" => scoped(runtime, host, &mut |book, state| {
            let attempted =
                get(state, "auto_sync_attempted").is_some_and(kassiber_envelope::truthy);
            let (payload, sync) = book.maintenance_run(arguments, attempted)?;
            if let Some(sync) = sync {
                record_auto_sync(state, &sync);
            }
            Ok(envelope(kind, payload))
        }),
        "ui.transactions.metadata.update" | "ui.transactions.history.revert" => {
            let mut args = with(arguments, "source", s("ai_tool"));
            if kind == crate::chat::rank::UPDATE {
                if let Some(guard) = crate::chat::rank::guard(runtime.state, arguments)? {
                    set(&mut args, "rank_guard", guard.clone());
                }
            }
            let receipt = kind == crate::chat::rank::UPDATE
                && (get(runtime.state, "private_sharing") == Some(&Value::Bool(true))
                    || get(&args, "rank_guard").is_some());
            scoped(runtime, host, &mut |book, _| {
                let mut saved = book.mutate(kind, &args, "ai_tool")?;
                if receipt {
                    let fields = verified_fields(arguments, &saved);
                    set(&mut saved, "verified_fields", fields);
                }
                Ok(envelope(kind, saved))
            })
        }
        "ui.loans.mark" | "ui.loans.link" | "ui.loans.unmark" | "ui.sources.attest_coverage" => {
            scoped(runtime, host, &mut |book, _| {
                Ok(envelope(kind, book.mutate(kind, arguments, "gui")?))
            })
        }
        "ui.attachments.add_from_chat" => scoped(runtime, host, &mut |book, state| {
            Ok(envelope(
                kind,
                redact_evidence_for_ai(&attach_chat_file(book, state, arguments)?),
            ))
        }),
        "ui.wallets.import_attachment.apply" => scoped(runtime, host, &mut |book, state| {
            Ok(envelope(
                kind,
                crate::chat_imports::import_attachment_for_ai(book, state, arguments, true)?,
            ))
        }),
        "ui.wallets.import_document.apply" => scoped(runtime, host, &mut |book, state| {
            Ok(envelope(
                kind,
                crate::chat_imports::import_document_for_ai(book, state, arguments, true)?,
            ))
        }),
        "ui.chat_files.wallets.apply" | "ui.chat_files.reference.apply" => {
            scoped(runtime, host, &mut |book, state| {
                use crate::workbook::{action_for_ai, Action};
                let action = if kind == "ui.chat_files.wallets.apply" {
                    Action::WalletsApply
                } else {
                    Action::ReferenceApply
                };
                Ok(envelope(
                    kind,
                    action_for_ai(action, arguments, state, book, false)?,
                ))
            })
        }
        "ui.imports.rollback" => scoped(runtime, host, &mut |book, state| {
            let full_access = crate::executor::full_access(state);
            Ok(envelope(
                kind,
                crate::import_runs::rollback_for_ai(book, arguments, full_access, true)?,
            ))
        }),
        "ui.attachments.copy" => scoped(runtime, host, &mut |book, _| {
            Ok(envelope(
                kind,
                redact_evidence_for_ai(&book.mutate(kind, arguments, "gui")?),
            ))
        }),
        _ if COMMERCIAL_MUTATIONS.contains(&kind) => scoped(runtime, host, &mut |book, _| {
            Ok(envelope(
                kind,
                redact_evidence_for_ai(&book.mutate(kind, arguments, "gui")?),
            ))
        }),
        _ if SOURCE_FUNDS_MUTATIONS.contains(&kind) => scoped(runtime, host, &mut |book, _| {
            Ok(envelope(
                kind,
                redact_source_funds_for_ai(&book.mutate(kind, arguments, "gui")?),
            ))
        }),
        _ if CUSTODY_GAP_MUTATING_KINDS.contains(&kind) => {
            let call_id = call.call_id.clone();
            scoped(runtime, host, &mut |book, state| {
                let Some(audit) = custody_audit else {
                    return Err(AppError::new(
                        "custody_ai_audit_required",
                        "Custody AI write is missing its consent audit context",
                    )
                    .into());
                };
                let (Some(workspace @ Value::Str(_)), Some(profile @ Value::Str(_))) = (
                    get(state, "scope_workspace_id"),
                    get(state, "scope_profile_id"),
                ) else {
                    return Err(AppError::new(
                        "stale_context",
                        "Custody AI write has no frozen book scope",
                    )
                    .retryable(true)
                    .into());
                };
                let record = audit_record(
                    entry, kind, &call_id, arguments, workspace, profile, audit, "executed", None,
                );
                let payload = book.custody_assisted_write(kind, arguments, &record)?;
                Ok(envelope(kind, payload))
            })
        }
        "ui.wallets.groups.save" | "ui.wallets.groups.dissolve" => {
            scoped(runtime, host, &mut |book, _| {
                let payload = book.mutate(kind, arguments, "ai_tool")?;
                Ok(envelope(kind, payload))
            })
        }
        // Balance checkpoints (docs/reference/balance-checkpoints.md): the
        // service refuses a write whose expected_input_version is stale.
        // `check` also asks one backend (consented as an egressing call).
        "ui.wallets.checkpoints.add"
        | "ui.wallets.checkpoints.remove"
        | "ui.wallets.checkpoints.check" => {
            scoped(runtime, host, &mut |book, _| {
                // Projected like the list: a repeated add returns the stored
                // row, which must not show its import reference.
                let payload = book.mutate(kind, arguments, "ai_tool")?;
                Ok(envelope(
                    kind,
                    crate::projections::checkpoint_entry_for_ai(payload),
                ))
            })
        }
        _ if kind.starts_with("ui.transfers.") || kind.starts_with("ui.saved_views.") => {
            if kind == "ui.transfers.update"
                && !["kind", "policy", "notes"]
                    .iter()
                    .any(|key| get(arguments, key).is_some())
            {
                return Err(AppError::new(
                    "validation",
                    "ui.transfers.update requires kind, policy, or notes",
                )
                .into());
            }
            // An attested fee is an amount the owner signs off on: the call states it
            // (the card shows it, and Kassiber refuses a shortfall that is now different).
            if matches!(kind, "ui.transfers.pair" | "ui.transfers.update")
                && get(arguments, "residual") == Some(&s("network_fee"))
                && get(arguments, "expected_network_fee_msat").is_none()
            {
                return Err(AppError::new(
                    "pair_residual_fee_unstated",
                    "Booking a pair's shortfall as a network fee needs the exact fee the user approves",
                )
                .with_hint(
                    "Read ui.transfers.pair_options for the pair's legs and pass its attestable_network_fee_msat as expected_network_fee_msat.",
                )
                .into());
            }
            scoped(runtime, host, &mut |book, _| {
                Ok(envelope(kind, book.mutate(kind, arguments, "ai_tool")?))
            })
        }
        _ => Ok(tool_result_denied("tool_not_allowed", None)),
    }
}

/// The arguments of `core_custody_ai_audit.append_assistance_record` the
/// executor knows; the host adds the outcome and writes the row.
#[allow(clippy::too_many_arguments)]
pub fn audit_record(
    entry: &ToolEntry,
    kind: &str,
    call_id: &PyStr,
    arguments: &Value,
    workspace: &Value,
    profile: &Value,
    audit: &CustodyAudit,
    execution_status: &str,
    execution_code: Option<&str>,
) -> Value {
    dict([
        ("workspace_id", workspace.clone()),
        ("profile_id", profile.clone()),
        ("tool_name", s(entry.name.as_str())),
        ("daemon_kind", s(kind)),
        ("call_id", Value::Str(call_id.clone())),
        ("provider_kind", s(audit.provider_kind.as_str())),
        ("model", s(audit.model.as_str())),
        ("model_proposal", arguments.clone()),
        ("final_proposal", arguments.clone()),
        ("consent_decision", s(audit.consent_decision.as_str())),
        (
            "consent_requested_at",
            s(audit.consent_requested_at.as_str()),
        ),
        ("consent_decided_at", s(audit.consent_decided_at.as_str())),
        ("execution_status", s(execution_status)),
        ("execution_code", execution_code.map_or(Value::Null, s)),
    ])
}

/// `_record_nonexecuted_custody_ai_call`: a denied, timed-out or cancelled
/// custody proposal is audited in the book even though nothing ran. Failures
/// are logged by Python and never reach the chat.
#[allow(clippy::too_many_arguments)]
pub fn record_nonexecuted_custody_call(
    call: &crate::executor::ParsedCall,
    runtime: &mut Runtime<'_>,
    host: &mut dyn ReadHost,
    audit: &CustodyAudit,
    execution_status: &str,
    execution_code: &str,
) -> Result<(), ToolError> {
    let Some(entry) = get_tool_py(&call.name) else {
        return Ok(());
    };
    let Some(kind) = entry
        .daemon_kind
        .as_deref()
        .filter(|kind| CUSTODY_GAP_MUTATING_KINDS.contains(kind))
    else {
        return Ok(());
    };
    let data_root = runtime.data_root.to_owned();
    let state = &*runtime.state;
    let mut work = |book: &mut dyn Book| -> Result<Value, ToolError> {
        assert_scope(book, &data_root, state)?;
        let (Some(workspace @ Value::Str(_)), Some(profile @ Value::Str(_))) = (
            get(state, "scope_workspace_id"),
            get(state, "scope_profile_id"),
        ) else {
            return Err(AppError::new(
                "stale_context",
                "Custody AI audit has no frozen book scope",
            )
            .retryable(true)
            .into());
        };
        let record = audit_record(
            entry,
            kind,
            &call.call_id,
            &call.arguments,
            workspace,
            profile,
            audit,
            execution_status,
            Some(execution_code),
        );
        book.append_custody_audit(&record)
    };
    host.on_cleanup(&mut work).map(|_| ())
}
