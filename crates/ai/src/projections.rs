//! The AI read paths over native services (`_execute_read_only_ai_tool`'s
//! branches) and the read-side projections: the evidence and source-of-funds
//! key filters, the wallet UTXO and profile projections, the loan and
//! capital-gains trims, and the AI-safe egress snapshot.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use fancy_regex::Regex;
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pyjson::{dumps, BigInt, Key, Options, PyStr, Value};

use crate::catalog::ToolEntry;
use crate::executor::Book;
use crate::pyre;
use crate::redact::redact_ai_tool_result;
use crate::validate::py_eq;
use crate::ToolError;

/// Tools whose Python builder takes no arguments: the native read gets none.
const ARGUMENTLESS: [&str; 10] = [
    "status",
    "ui.overview.snapshot",
    "ui.workspace.health",
    "ui.next_actions",
    "ui.journals.snapshot",
    "ui.wallets.list",
    "ui.backends.list",
    "ui.profiles.snapshot",
    "ui.rates.summary",
    "ui.maintenance.settings",
];

/// `_SOURCE_FUNDS_READ_AI_DAEMON_KINDS`.
pub(crate) const SOURCE_FUNDS_READS: [&str; 11] = [
    "ui.source_funds.preview",
    "ui.source_funds.review_context",
    "ui.source_funds.request_input",
    "ui.source_funds.sources.list",
    "ui.source_funds.links.list",
    "ui.source_funds.evidence.list",
    "ui.source_funds.evidence.inspect",
    "ui.source_funds.coverage",
    "ui.source_funds.cases.list",
    "ui.source_funds.bank_lines.suggest",
    "ui.source_funds.bank_lines.p2p",
];

/// The commercial reads whose payloads pass the evidence filter.
pub(crate) const COMMERCIAL_READS: [&str; 5] = [
    "ui.transactions.commercial_context",
    "ui.btcpay.provenance.list",
    "ui.btcpay.provenance.suggest",
    "ui.btcpay.provenance.links",
    "ui.documents.list",
];

/// `_SOURCE_FUNDS_AI_REDACTED_KEYS`.
// Evidence grades, attribution and the shared-transaction flag belong in
// the report. Raw observation data and outpoint sets stay in the book.
const SOURCE_FUNDS_REDACTED_KEYS: &[&str] = &[
    "btcpay_receipts",
    "btcpay_reference",
    "local_candidates",
    "holder_review",
    "holder_digests",
    "local_reuse",
    "original_filename",
    "source_url",
    "stored_relpath",
    "file",
    "dir",
    "path",
    "raw_json",
    "wallet_config_json",
    "observer_owned_scripts",
    "vin",
    "vout",
    "own_inputs",
    "own_outputs",
    "own_outpoints",
    "peer_inputs",
    "peer_outputs",
    "peer_outpoints",
];

/// `_EVIDENCE_AI_REDACTED_KEYS`.
const EVIDENCE_REDACTED_KEYS: [&str; 8] = [
    "source_url",
    "stored_relpath",
    "file",
    "dir",
    "file_path",
    "path",
    "url",
    "manifest",
];

/// `_wallet_utxo_row_for_ai`: address, script and derivation fields.
const UTXO_PRIVATE_FIELDS: [&str; 9] = [
    "address",
    "address_label",
    "script_pubkey",
    "branch_label",
    "branch_index",
    "address_index",
    "derivation_path",
    "derivation_paths",
    "anon_history",
];

fn suffix_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| pyre::compile(r"(?:^|_)(?:url|path|file|dir)$"))
}

fn scheme_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| pyre::compile(r"(?i)^[a-z][a-z0-9+.-]*://"))
}

fn drive_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| pyre::compile(r"^[A-Za-z]:[\\/]"))
}

/// `_evidence_key_is_sensitive(key)`.
pub fn evidence_key_is_sensitive(key: &Key) -> bool {
    let Key::Str(key) = key else {
        return false;
    };
    if EVIDENCE_REDACTED_KEYS.iter().any(|name| key.is(name)) {
        return true;
    }
    let text = pyre::lossy(key);
    let lowered = kassiber_pytext::lower(&text);
    suffix_pattern().is_match(&lowered).unwrap_or(true)
        || ["Url", "URL", "Path", "File", "Dir"]
            .iter()
            .any(|suffix| text.ends_with(suffix))
}

/// `_screen_context_contains_path_or_url(value)`.
pub fn contains_path_or_url(value: &Value) -> bool {
    match value {
        Value::Dict(pairs) => pairs
            .iter()
            .any(|(key, item)| evidence_key_is_sensitive(key) || contains_path_or_url(item)),
        Value::List(items) => items.iter().any(contains_path_or_url),
        Value::Str(text) => {
            let text = pyre::lossy(text);
            let stripped = kassiber_pytext::strip(&text);
            scheme_pattern().is_match(stripped).unwrap_or(true)
                || ["/", "~/", "\\\\"]
                    .iter()
                    .any(|prefix| stripped.starts_with(prefix))
                || drive_pattern().is_match(stripped).unwrap_or(true)
        }
        _ => false,
    }
}

fn filter_keys(value: &Value, drop: &dyn Fn(&Key) -> bool) -> Value {
    match value {
        Value::Dict(pairs) => Value::Dict(
            pairs
                .iter()
                .filter(|(key, _)| !drop(key))
                .map(|(key, item)| (key.clone(), filter_keys(item, drop)))
                .collect(),
        ),
        Value::List(items) => {
            Value::List(items.iter().map(|item| filter_keys(item, drop)).collect())
        }
        Value::Str(_) if contains_path_or_url(value) => s("<redacted>"),
        other => other.clone(),
    }
}

/// `_redact_evidence_payload_for_ai(value)`: local paths and URL targets
/// go; evidence labels and state stay.
pub fn redact_evidence_for_ai(value: &Value) -> Value {
    filter_keys(value, &evidence_key_is_sensitive)
}

/// Auto keeps the evidence and its accounting facts without duplicating
/// transaction notes or local attachment names in nested records.
pub(crate) fn auto_evidence(value: &Value) -> Value {
    let mut result = filter_keys(value, &|key| {
        evidence_key_is_sensitive(key)
            || matches!(key, Key::Str(k) if matches!(k.as_str(),Some("note" | "notes" | "description" | "counterparty" | "filename" | "original_filename" | "raw_json" | "wallet_config_json")))
    });
    redact_attachment_labels(&mut result);
    result
}

/// `_redact_source_funds_payload_for_ai(value)`.
pub fn redact_source_funds_for_ai(value: &Value) -> Value {
    let mut result = filter_keys(value, &|key| {
        matches!(key, Key::Str(name) if SOURCE_FUNDS_REDACTED_KEYS.iter().any(|drop| name.is(drop)))
            || evidence_key_is_sensitive(key)
    });
    redact_attachment_labels(&mut result);
    project_source_funds_rounds(&mut result, &BTreeSet::new());
    result
}

fn redact_attachment_labels(row: &mut Value) {
    match row {
        Value::Dict(fields) => {
            if fields
                .iter()
                .any(|(key, _)| key == &Key::from("attachment_type"))
            {
                // Both fields can repeat the original filename, including OCR labels.
                fields.retain(|(key, _)| !matches!(key, Key::Str(k) if k.is("label") || k.is("display_label")));
            }
            for (_, v) in fields {
                redact_attachment_labels(v);
            }
        }
        Value::List(items) => {
            for item in items {
                redact_attachment_labels(item);
            }
        }
        _ => {}
    }
}

/// The report and simplified flow repeat each round. Keep the amounts and
/// evidence grades in both, without carrying the disclosure intended for
/// the report recipient into a chat. Graph labels can repeat the txid.
fn project_source_funds_rounds(value: &mut Value, hidden: &BTreeSet<String>) {
    match value {
        Value::Dict(fields) => {
            let mut ids = BTreeSet::new();
            // A reveal override can hide one wallet's row while a second
            // wallet still shows the same transaction in the graph.
            if let Some(Value::List(nodes)) = fields
                .iter()
                .find(|(k, _)| *k == Key::from("graph"))
                .and_then(|(_, graph)| get(graph, "nodes"))
            {
                for node in nodes {
                    if get(node, "shared_transaction") == Some(&Value::Bool(true)) {
                        if let Some(Value::Str(id)) = get(node, "external_id") {
                            if let Some(id) = id.as_str().filter(|id| !id.is_empty()) {
                                ids.insert(id.to_ascii_lowercase());
                            }
                        }
                    }
                }
            }
            if let Some((_, Value::List(rounds))) = fields
                .iter_mut()
                .find(|(k, _)| *k == Key::from("shared_transactions"))
            {
                for round in rounds {
                    if let Some(Value::Str(txid)) = get(round, "txid") {
                        if let Some(txid) = txid.as_str().filter(|id| !id.is_empty()) {
                            ids.insert(txid.to_ascii_lowercase());
                        }
                    }
                    *round = only(
                        round,
                        &[
                            "classification",
                            "evidence_grade",
                            "classification_grade",
                            "occurred_at",
                            "own_in",
                            "own_in_msat",
                            "own_out",
                            "own_out_msat",
                            "network_fee",
                            "network_fee_msat",
                            "disposal",
                            "disposal_msat",
                            "acquisition",
                            "acquisition_msat",
                        ],
                    );
                }
                // Rendered diagrams can include a shortened identifier.
                pop(fields, "diagrams");
            }
            let hidden = if ids.is_empty() {
                hidden
            } else {
                ids.extend(hidden.iter().cloned());
                &ids
            };
            for (_, child) in fields {
                project_source_funds_rounds(child, hidden);
            }
        }
        Value::List(items) => {
            for item in items {
                project_source_funds_rounds(item, hidden);
            }
        }
        Value::Str(id)
            if !hidden.is_empty()
                && id
                    .as_str()
                    .is_some_and(|id| hidden.contains(&id.to_ascii_lowercase())) =>
        {
            *value = s("<shared transaction>");
        }
        _ => {}
    }
}

/// Keeps `keys` of a dict, in its own order; anything else becomes `{}`.
pub(crate) fn only(value: &Value, keys: &[&str]) -> Value {
    match value {
        Value::Dict(fields) => Value::Dict(
            fields
                .iter()
                .filter(|(key, _)| matches!(key, Key::Str(name) if keys.iter().any(|k| name.is(k))))
                .cloned()
                .collect(),
        ),
        _ => Value::Dict(Vec::new()),
    }
}

/// The address browser uses sats and includes an internal observer epoch.
/// Keep the agent surface explicit even when the desktop gains new fields.
fn wallet_addresses_for_ai(page: Value) -> Result<Value, ToolError> {
    let Some(Value::List(rows)) = get(&page, "rows") else {
        return Err(ToolError::Unexpected);
    };
    let mut result = only(&page, &["wallet", "network", "branch", "start", "tip"]);
    let mut projected = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(Value::Int(sats)) = get(row, "balance_sat") else {
            return Err(ToolError::Unexpected);
        };
        let mut item = only(row, &["index", "address", "outputs", "coins"]);
        set(&mut item, "balance_msat", Value::Int(sats * 1000));
        projected.push(item);
    }
    set(&mut result, "rows", Value::List(projected));
    Ok(result)
}

/// The keys of one saved check, without their fingerprints.
fn signing_keys_for_ai(check: &Value) -> Result<Value, ToolError> {
    let Some(Value::List(keys)) = get(check, "keys") else {
        return Err(ToolError::Unexpected);
    };
    Ok(Value::List(
        keys.iter()
            .map(|key| only(key, &["number", "name", "named_later"]))
            .collect(),
    ))
}

fn wallet_signers(
    book: &mut dyn Book,
    state: &Value,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let mut args = arguments.clone();
    set(&mut args, "expected_scope", expected_scope(state)?);
    book.read("ui.wallets.signers", &args, "gui")
}

/// The isolated calculation needs no signer identity or transaction history.
pub(crate) fn local_signing_counts(
    book: &mut dyn Book,
    state: &Value,
    arguments: &Value,
) -> Result<Value, ToolError> {
    let policy = wallet_signers(book, state, arguments)?;
    Ok(only(&policy, &["supported", "required", "total"]))
}

/// The desktop replies identify keys, the wallet policy and each signed
/// version. Agents get the names, a key's number on the Signers card and
/// which book rows the checks belong to.
fn signatures_for_ai(payload: Value) -> Result<Value, ToolError> {
    if get(&payload, "supported") != Some(&Value::Bool(true)) {
        return Ok(only(&payload, &["supported"]));
    }
    let mut result = only(
        &payload,
        &[
            "supported",
            "wallet",
            "required",
            "total",
            "count",
            "next",
            "versions",
            "unchecked",
        ],
    );
    if let Some(row) = get(&payload, "row") {
        set(&mut result, "transaction", row.clone());
    }
    if let Some(Value::List(signers)) = get(&payload, "signers") {
        let signers = signers.iter().map(|key| only(key, &["number", "name"]));
        set(&mut result, "signers", Value::List(signers.collect()));
    }
    for list in ["checks", "payments"] {
        let Some(Value::List(items)) = get(&payload, list) else {
            continue;
        };
        let mut projected = Vec::with_capacity(items.len());
        for item in items {
            let mut check = only(item, &["source", "time", "count"]);
            if let Some(row) = get(item, "row") {
                set(&mut check, "transaction", row.clone());
            }
            set(&mut check, "keys", signing_keys_for_ai(item)?);
            projected.push(check);
        }
        set(&mut result, list, Value::List(projected));
    }
    Ok(result)
}

fn blocker_summary(item: &Value) -> Value {
    only(item, &["id", "severity", "title", "detail", "daemon_kind"])
}

/// Automatic context and the worklist keep the collateral warning and its
/// action. Only a direct ui.report.blockers call gets the drill-down fields.
pub fn readiness_summary(mut snapshot: Value, limit: usize) -> Value {
    if let Some(Value::List(items)) = get(&snapshot, "blockers") {
        let rows = items
            .iter()
            .take(limit)
            .map(|item| {
                if get(item, "id") == Some(&s("loan_return_unresolved")) {
                    blocker_summary(item)
                } else {
                    item.clone()
                }
            })
            .collect();
        set(&mut snapshot, "blockers", Value::List(rows));
    }
    snapshot
}

/// An unrelated read only needs the outcome of its failed refresh. Keep the
/// full readiness snapshot, including collateral links, for ui.report.blockers.
pub(crate) fn refresh_failure_for_ai(snapshot: &Value) -> Value {
    let mut result = only(snapshot, &["ready"]);
    if let Some(Value::List(items)) = get(snapshot, "blockers") {
        let failures = items
            .iter()
            .filter(|item| get(item, "id") == Some(&s("sync_failed")))
            .map(blocker_summary)
            .collect();
        set(&mut result, "blockers", Value::List(failures));
    }
    result
}

/// `snapshot_to_dict_for_ai(snapshot)` plus the capabilities and the
/// connection block without its id (`_lightning_node_snapshot_payload_for_ai`),
/// from the operator's full projection. Fields are kept by name, so the
/// operator pubkey and every channel and forward identifier (Tier 3 in
/// docs/reference/lightning-opsec.md) stay out even if the full shape grows.
pub fn node_snapshot_for_ai(payload: &Value) -> Value {
    const NODE: [&str; 15] = [
        "alias",
        "network",
        "implementationVersion",
        "peerCount",
        "blockHeight",
        "invoiceCount",
        "paidInvoiceCount",
        "expiredInvoiceCount",
        "paymentCount",
        "completedPaymentCount",
        "failedPaymentCount",
        "onchainBalanceSat",
        "totalLocalBalanceSat",
        "totalRemoteBalanceSat",
        "totalCapacitySat",
    ];
    const CHANNEL: [&str; 13] = [
        "capacitySat",
        "localBalanceSat",
        "remoteBalanceSat",
        "state",
        "isPrivate",
        "isInitiator",
        "baseFeeMsat",
        "feeRatePpm",
        "openedAt",
        "closedAt",
        "closeKind",
        "htlcCount",
        "lastActivityAt",
    ];
    const FORWARD: [&str; 6] = [
        "occurredAt",
        "amountInMsat",
        "amountOutMsat",
        "feeMsat",
        "status",
        "failureReason",
    ];
    let rows = |key: &str, keys: &[&str]| match get(payload, key) {
        Some(Value::List(rows)) => Value::List(rows.iter().map(|row| only(row, keys)).collect()),
        _ => Value::List(Vec::new()),
    };
    let field = |key: &str| get(payload, key).cloned().unwrap_or(Value::Null);
    let mut result = Vec::new();
    for key in [
        "alias",
        "pubkey",
        "network",
        "implementationVersion",
        "peerCount",
        "blockHeight",
        "invoiceCount",
        "paidInvoiceCount",
        "expiredInvoiceCount",
        "paymentCount",
        "completedPaymentCount",
        "failedPaymentCount",
        "onchainBalanceSat",
        "totalLocalBalanceSat",
        "totalRemoteBalanceSat",
        "totalCapacitySat",
        "channels",
        "closedChannels",
        "forwards",
    ] {
        let value = match key {
            "pubkey" => Value::Null,
            "channels" | "closedChannels" => rows(key, &CHANNEL),
            "forwards" => rows(key, &FORWARD),
            _ if NODE.contains(&key) => field(key),
            _ => unreachable!("every node field is listed"),
        };
        result.push((Key::from(key), value));
    }
    result.push((Key::from("capabilities"), field("capabilities")));
    result.push((
        Key::from("connection"),
        only(
            &field("connection"),
            &["label", "kind", "lightningCapabilities"],
        ),
    ));
    Value::Dict(result)
}

/// `_wallet_utxo_row_for_ai` over `build_wallet_utxos_snapshot_for_ai`.
pub fn wallet_utxos_for_ai(payload: Value) -> Value {
    let rows = match get(&payload, "utxos") {
        Some(Value::List(rows)) => rows
            .iter()
            .filter_map(|row| match row {
                Value::Dict(fields) => Some(Value::Dict(
                    fields
                        .iter()
                        .filter(|(key, _)| !matches!(key, Key::Str(name) if UTXO_PRIVATE_FIELDS.iter().any(|f| name.is(f))))
                        .cloned()
                        .collect(),
                )),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut payload = payload;
    set(&mut payload, "utxos", Value::List(rows));
    payload
}

/// Checkpoint fields the assistant never sees: where a figure was imported
/// from (a file name or backend name) and which managed file holds it.
const CHECKPOINT_PRIVATE_FIELDS: [&str; 2] = ["origin_ref", "attachment_id"];

/// One checkpoint (an add's or remove's result) without the fields the
/// list hides, so a write never shows more than the read.
pub fn checkpoint_entry_for_ai(payload: Value) -> Value {
    match payload {
        Value::Dict(fields) => Value::Dict(
            fields
                .into_iter()
                .filter(|(key, _)| !matches!(key, Key::Str(name) if CHECKPOINT_PRIVATE_FIELDS.iter().any(|f| name.is(f))))
                .collect(),
        ),
        other => other,
    }
}

/// `ui.wallets.checkpoints.list` for the assistant: every checkpoint with its
/// comparison, without import references or attachment ids
/// (docs/reference/balance-checkpoints.md).
pub fn checkpoints_for_ai(payload: Value) -> Value {
    let project = |rows: Option<&Value>| {
        match rows {
        Some(Value::List(rows)) => Value::List(
            rows.iter()
                .filter_map(|row| match row {
                    Value::Dict(fields) => Some(Value::Dict(
                        fields
                            .iter()
                            .filter(|(key, _)| !matches!(key, Key::Str(name) if CHECKPOINT_PRIVATE_FIELDS.iter().any(|f| name.is(f))))
                            .cloned()
                            .collect(),
                    )),
                    _ => None,
                })
                .collect(),
        ),
        _ => Value::List(vec![]),
    }
    };
    let mut payload = payload;
    let checkpoints = project(get(&payload, "checkpoints"));
    set(&mut payload, "checkpoints", checkpoints);
    let wallets = match get(&payload, "wallets") {
        Some(Value::List(wallets)) => Value::List(
            wallets
                .iter()
                .map(|wallet| {
                    let mut wallet = wallet.clone();
                    let latest = project(get(&wallet, "latest"));
                    set(&mut wallet, "latest", latest);
                    wallet
                })
                .collect(),
        ),
        _ => Value::List(vec![]),
    };
    set(&mut payload, "wallets", wallets);
    payload
}

/// `ui.wallets.balance_trace` for the assistant: its checkpoints without
/// the fields the checkpoint list hides (the core already leaves them out;
/// this keeps the assistant's rule in one place).
pub fn balance_trace_for_ai(payload: Value) -> Value {
    let checkpoints = match get(&payload, "checkpoints") {
        Some(Value::List(rows)) => Value::List(
            rows.iter()
                .map(|row| checkpoint_entry_for_ai(row.clone()))
                .collect(),
        ),
        _ => return payload,
    };
    let mut payload = payload;
    set(&mut payload, "checkpoints", checkpoints);
    payload
}

/// Outpoint sets bind the owner's answer locally. Full-access providers
/// need only the transaction id and the reviewed amounts. Restricted ones
/// cannot plan, apply or inspect the owner's shared-transaction answers.
fn shared_review_for_ai(payload: &mut Value, full_access: bool) {
    match payload {
        Value::Dict(fields) => {
            let question = fields
                .iter()
                .any(|(key, _)| *key == Key::from("residual_msat"))
                && fields
                    .iter()
                    .any(|(key, _)| *key == Key::from("own_inputs"));
            if question {
                for key in ["own_inputs", "own_outputs"] {
                    pop(fields, key);
                }
                if !full_access {
                    for key in ["txid", "group_key", "wallets", "stale_answer_id"] {
                        pop(fields, key);
                    }
                }
            }
            if !full_access {
                pop(fields, "shared_answers");
                pop(fields, "resolved_gaps");
                pop(fields, "gap_ids");
                for (key, steps) in fields.iter_mut() {
                    if *key == Key::from("next_steps") {
                        if let Value::List(steps) = steps {
                            steps.retain(|step| {
                                let ops = get(step, "arguments").and_then(|v| get(v, "operations"));
                                !matches!(ops, Some(Value::List(ops)) if ops.iter().any(|op|
                                    get(op, "type") == Some(&s("shared_residual_classification"))))
                            });
                        }
                    }
                }
                if pop(fields, "shared_transaction").is_some() {
                    for (key, value) in fields.iter_mut() {
                        if *key == Key::from("supported_operations") {
                            *value = Value::List(Vec::new());
                        }
                    }
                }
            }
            for (_, v) in fields {
                shared_review_for_ai(v, full_access);
            }
        }
        Value::List(items) => {
            for v in items {
                shared_review_for_ai(v, full_access);
            }
        }
        _ => {}
    }
}

/// `ui.journals.quarantine_explain` for the assistant. Custody-gap issues
/// link a source and its returns across wallet history, so a restricted
/// provider (whose custody-gap reads are refused) gets their type, state and
/// amount without their details or the transactions they connect.
pub fn quarantine_explain_for_ai(mut payload: Value, full_access: bool) -> Value {
    shared_review_for_ai(&mut payload, full_access);
    if full_access {
        return payload;
    }
    let mut custody = match get(&payload, "custody") {
        Some(custody @ Value::Dict(_)) => custody.clone(),
        _ => return payload,
    };
    if let Some(Value::List(issues)) = get(&custody, "issues").cloned() {
        let issues = issues
            .into_iter()
            .map(|issue| {
                let gap = matches!(get(&issue, "issue_type"), Some(Value::Str(kind)) if kind.as_str().is_some_and(|kind| kind.contains("custody_gap")));
                if !gap {
                    return issue;
                }
                let Value::Dict(fields) = issue else {
                    return issue;
                };
                let mut issue = Value::Dict(
                    fields
                        .into_iter()
                        .filter(|(key, _)| *key != Key::from("transaction_ids_omitted"))
                        .collect(),
                );
                set(&mut issue, "details", Value::Null);
                set(&mut issue, "transaction_ids", Value::Null);
                set(&mut issue, "details_withheld", Value::Bool(true));
                issue
            })
            .collect();
        set(&mut custody, "issues", Value::List(issues));
    }
    let mut payload = payload;
    set(&mut payload, "custody", custody);
    payload
}

/// `core_ownership.redact_result_for_ai(item)`: the ownership verdict, without
/// scripts, derivation paths or address indexes.
pub fn identify_result_for_ai(item: &Value) -> Value {
    let field = |key: &str| get(item, key).cloned();
    let text_or = |key: &str, default: &str| field(key).unwrap_or_else(|| s(default));
    let kind = match get(item, "type") {
        Some(value) if kassiber_envelope::truthy(value) => kassiber_envelope::py_str(value),
        _ => String::new(),
    };
    let shown_input = match kind.as_str() {
        "extended_public_key" => s("extended public key (not shown)"),
        "lightning_invoice" => s("Lightning invoice (not shown)"),
        _ => text_or("input", ""),
    };
    let mut redacted = vec![
        (Key::from("input"), shown_input),
        (Key::from("type"), text_or("type", "")),
        (Key::from("chain"), text_or("chain", "")),
        (Key::from("status"), text_or("status", "")),
        (Key::from("classification"), text_or("classification", "")),
        (
            Key::from("ownership_ambiguous"),
            Value::Bool(get(item, "ownership_ambiguous").is_some_and(kassiber_envelope::truthy)),
        ),
        (Key::from("note"), text_or("note", "")),
    ];
    let mut wallets: Vec<Value> = Vec::new();
    match (get(item, "matches"), get(item, "wallets")) {
        (Some(matches), _) if kassiber_envelope::truthy(matches) => {
            let mut names: Vec<Value> = Vec::new();
            if let Value::List(matches) = matches {
                for found in matches {
                    if let Some(wallet) =
                        get(found, "wallet").filter(|w| kassiber_envelope::truthy(w))
                    {
                        if !names.iter().any(|name| py_eq(name, wallet)) {
                            names.push(wallet.clone());
                        }
                    }
                }
            }
            names.sort_by(|a, b| match (a, b) {
                (Value::Str(a), Value::Str(b)) => a.cmp(b),
                _ => std::cmp::Ordering::Equal,
            });
            wallets = names;
        }
        (_, Some(listed)) if kassiber_envelope::truthy(listed) => {
            if let Value::List(listed) = listed {
                wallets = listed
                    .iter()
                    .filter(|wallet| kassiber_envelope::truthy(wallet))
                    .cloned()
                    .collect();
            }
        }
        _ => {}
    }
    if !wallets.is_empty() {
        redacted.push((Key::from("wallets"), Value::List(wallets.clone())));
    }
    if get(item, "classification") == Some(&s("owned_address")) {
        let owners = wallets
            .iter()
            .map(|wallet| format!("'{}'", kassiber_envelope::py_str(wallet)))
            .collect::<Vec<_>>()
            .join(", ");
        let owners = if owners.is_empty() {
            "a wallet in this profile".to_owned()
        } else {
            owners
        };
        set_pair(&mut redacted, "note", s(format!("Owned by {owners}.")));
    }
    for key in [
        "owned_inputs",
        "owned_outputs",
        "external_outputs",
        "match_source",
    ] {
        if let Some(value) = get(item, key).filter(|value| !matches!(value, Value::Null)) {
            redacted.push((Key::from(key), value.clone()));
        }
    }
    Value::Dict(redacted)
}

fn set_pair(pairs: &mut [(Key, Value)], key: &str, value: Value) {
    if let Some((_, slot)) = pairs.iter_mut().find(|(name, _)| *name == Key::from(key)) {
        *slot = value;
    }
}

/// `build_wallet_identify_snapshot_for_ai`: never a bulk CSV harvest, and
/// every result reduced to its ownership verdict.
fn wallet_identify_for_ai(arguments: &Value, book: &mut dyn Book) -> Result<Value, ToolError> {
    let arguments = match arguments {
        Value::Dict(pairs) => Value::Dict(
            pairs
                .iter()
                .filter(|(key, _)| *key != Key::from("csv_text"))
                .cloned()
                .collect(),
        ),
        other => other.clone(),
    };
    let mut payload = book.read("ui.wallets.identify", &arguments, "gui")?;
    let results = match get(&payload, "results") {
        Some(Value::List(rows)) => rows
            .iter()
            .filter(|row| matches!(row, Value::Dict(_)))
            .map(identify_result_for_ai)
            .collect(),
        // `payload.get("results", [])` on a missing key.
        None => Vec::new(),
        // Iterating anything else is a Python TypeError.
        Some(_) => return Err(ToolError::Unexpected),
    };
    set(&mut payload, "results", Value::List(results));
    Ok(payload)
}

/// Both book-set reads need the complete scope checked by `assert_scope`.
fn profiles_scope(state: &Value) -> Result<(&PyStr, &PyStr), ToolError> {
    if get(state, "cross_book_read_allowed") != Some(&Value::Bool(true)) {
        return Err(AppError::new(
            "validation",
            "Reading other books requires consent for this answer",
        )
        .into());
    }
    frozen_book_scope(state)
}

/// The turn's book for reads that check it again in their own snapshot.
fn expected_scope(state: &Value) -> Result<Value, ToolError> {
    let (workspace, profile) = frozen_book_scope(state)?;
    Ok(dict([
        ("workspace_id", Value::Str(workspace.clone())),
        ("profile_id", Value::Str(profile.clone())),
    ]))
}

fn frozen_book_scope(state: &Value) -> Result<(&PyStr, &PyStr), ToolError> {
    match (
        get(state, "scope_workspace_id"),
        get(state, "scope_profile_id"),
    ) {
        (Some(Value::Str(workspace)), Some(Value::Str(profile)))
            if !workspace.is("") && !profile.is("") =>
        {
            Ok((workspace, profile))
        }
        _ => Err(AppError::new(
            "stale_context",
            "The AI read is missing its original book scope",
        )
        .into()),
    }
}

/// `_profiles_snapshot_for_ai`: only the workspace frozen for the turn.
fn profiles_for_ai(
    snapshot: &Value,
    (workspace, profile): (&PyStr, &PyStr),
) -> Result<Value, ToolError> {
    let workspaces: Vec<Value> = match get(snapshot, "workspaces") {
        Some(Value::List(items)) => items
            .iter()
            .filter(|item| matches!(item, Value::Dict(_)))
            .filter(|item| matches!(get(item, "id"), Some(Value::Str(id)) if id == workspace))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    if workspaces.len() != 1
        || get(snapshot, "activeWorkspaceId") != Some(&Value::Str(workspace.clone()))
        || get(snapshot, "activeProfileId") != Some(&Value::Str(profile.clone()))
    {
        return Err(AppError::new(
            "stale_context",
            "The chat's original book is no longer active",
        )
        .into());
    }
    Ok(dict([
        ("workspaces", Value::List(workspaces)),
        ("activeWorkspaceId", Value::Str(workspace.clone())),
        ("activeProfileId", Value::Str(profile.clone())),
    ]))
}

/// `int(raw)` as `_coerce_positive_int` calls it; `None` where Python
/// raises `TypeError`/`ValueError`, `Err` where it raises anything else.
fn python_int(raw: &Value) -> Result<Option<BigInt>, ToolError> {
    Ok(match raw {
        Value::Int(n) => Some(n.clone()),
        Value::Bool(b) => Some(BigInt::from(u8::from(*b))),
        Value::Float(f) if f.is_nan() || f.is_infinite() => return Err(ToolError::Unexpected),
        Value::Float(f) => Some(
            format!("{:.0}", f.trunc())
                .parse()
                .map_err(|_| ToolError::Unexpected)?,
        ),
        Value::Str(text) => text
            .as_str()
            .and_then(|text| kassiber_pytext::parse_int(text).ok()),
        _ => None,
    })
}

/// `_coerce_positive_int(raw, label, maximum=...)`.
pub fn coerce_positive_int(raw: &Value, label: &str, maximum: i64) -> Result<i64, ToolError> {
    let Some(value) = python_int(raw)? else {
        return Err(
            AppError::new("validation", format!("{label} must be an integer"))
                .with_details(dict([("value", raw.clone())]))
                .into(),
        );
    };
    if value < BigInt::from(1) {
        return Err(
            AppError::new("validation", format!("{label} must be positive"))
                .with_details(dict([("value", raw.clone())]))
                .into(),
        );
    }
    Ok(i64::try_from(value.min(BigInt::from(maximum))).expect("bounded by maximum"))
}

fn list_field(payload: &Value, key: &str) -> Result<Vec<Value>, ToolError> {
    match get(payload, key) {
        Some(Value::List(items)) => Ok(items.clone()),
        // `full_snapshot["marks"]` on a missing key, then slicing it.
        _ => Err(ToolError::Unexpected),
    }
}

/// The AI loan list: its own row limit and summary.
fn loans_for_ai(snapshot: Value, limit: i64) -> Result<Value, ToolError> {
    let marks = list_field(&snapshot, "marks")?;
    let open_locks = list_field(&snapshot, "open_locks")?;
    let cap = usize::try_from(limit).unwrap_or(usize::MAX);
    let truncated = marks.len() > cap || open_locks.len() > cap;
    let summary = dict([
        ("marks", Value::from(marks.len())),
        ("open_locks", Value::from(open_locks.len())),
        ("row_limit", Value::from(limit)),
        ("truncated", Value::Bool(truncated)),
    ]);
    let mut payload = snapshot;
    set(
        &mut payload,
        "marks",
        Value::List(marks.into_iter().take(cap).collect()),
    );
    set(
        &mut payload,
        "open_locks",
        Value::List(open_locks.into_iter().take(cap).collect()),
    );
    set(&mut payload, "summary", summary);
    Ok(payload)
}

/// `_AI_CAPITAL_GAINS_ROW_NOTE`.
const CAPITAL_GAINS_ROW_NOTE: &str = "Each row is one disposal or income journal entry, not an acquisition lot, and carries no acquisition date. Austrian Neubestand uses one moving-average pool, so a disposal has no individual lot. Use totals for the year's result; rows may be truncated.";

/// `_capital_gains_payload_for_ai`: the newest `limit` rows (default 50)
/// without the desktop's explanation references and display fields, the
/// full-year totals, and no indicative tax (the model reads the withheld one
/// from `ui.reports.tax_summary`).
fn capital_gains_for_ai(mut payload: Value, arguments: &Value) -> Result<Value, ToolError> {
    let limit = match get(arguments, "limit") {
        Some(Value::Int(n)) if *n > BigInt::from(0) => usize::try_from(n).unwrap_or(usize::MAX),
        Some(Value::Bool(true)) => 1,
        _ => 50,
    };
    let Value::Dict(fields) = &mut payload else {
        return Err(ToolError::Unexpected);
    };
    let mut rows = match pop(fields, "lots") {
        Some(Value::List(lots)) => lots,
        None => Vec::new(),
        Some(_) => return Err(ToolError::Unexpected),
    };
    for lot in &mut rows {
        let Value::Dict(lot) = lot else {
            return Err(ToolError::Unexpected);
        };
        for key in ["explanationReference", "acquired", "sats"] {
            pop(lot, key);
        }
    }
    pop(fields, "indicativeTax");
    // The breakdown's id lists only feed the desktop's Transactions links.
    if let Some(Value::List(buckets)) = get(&payload, "breakdown").cloned() {
        let buckets = buckets
            .into_iter()
            .map(|mut bucket| {
                let Value::Dict(fields) = &mut bucket else {
                    return Err(ToolError::Unexpected);
                };
                pop(fields, "transactionIds");
                Ok(bucket)
            })
            .collect::<Result<_, _>>()?;
        set(&mut payload, "breakdown", Value::List(buckets));
    }
    let rows = rows.split_off(rows.len().saturating_sub(limit));
    let shown = rows.len();
    let total = match get(&payload, "totals").and_then(|totals| get(totals, "rowCount")) {
        Some(Value::Int(n)) => n.clone(),
        _ => BigInt::from(0),
    };
    set(&mut payload, "rows", Value::List(rows));
    set(&mut payload, "rows_shown", Value::Int(shown.into()));
    set(
        &mut payload,
        "rows_truncated",
        Value::Bool(BigInt::from(shown) < total),
    );
    set(&mut payload, "row_note", s(CAPITAL_GAINS_ROW_NOTE));
    if let Some(Value::List(mut swaps)) = get(&payload, "neutralSwapLots").cloned() {
        let swaps = swaps.split_off(swaps.len().saturating_sub(limit));
        set(&mut payload, "neutralSwapLots", Value::List(swaps));
    }
    Ok(payload)
}

/// `_journal_events_for_ai`: drop the explanation references that open the
/// desktop's calculation view.
fn journal_events_for_ai(mut payload: Value) -> Result<Value, ToolError> {
    if let Some(Value::List(events)) = get(&payload, "events").cloned() {
        let events = events
            .into_iter()
            .map(|mut event| {
                let Value::Dict(fields) = &mut event else {
                    return Err(ToolError::Unexpected);
                };
                pop(fields, "explanationReference");
                Ok(event)
            })
            .collect::<Result<_, _>>()?;
        set(&mut payload, "events", Value::List(events));
    }
    Ok(payload)
}

/// `dict.pop(key, None)`.
fn pop(fields: &mut Vec<(Key, Value)>, key: &str) -> Option<Value> {
    let at = fields
        .iter()
        .position(|(name, _)| *name == Key::from(key))?;
    Some(fields.remove(at).1)
}

fn unknown_fields(arguments: &Value, allowed: &[&str]) -> Vec<Value> {
    let mut unknown: Vec<PyStr> = match arguments {
        Value::Dict(pairs) => pairs
            .iter()
            .filter_map(|(key, _)| match key {
                Key::Str(name) if !allowed.iter().any(|allowed| name.is(allowed)) => {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    unknown.sort();
    unknown.into_iter().map(Value::Str).collect()
}

fn refuse_unknown(arguments: &Value, allowed: &[&str], kind: &str) -> Result<(), ToolError> {
    let unknown = unknown_fields(arguments, allowed);
    if unknown.is_empty() {
        return Ok(());
    }
    Err(
        AppError::new("validation", format!("{kind} received unsupported fields"))
            .with_details(dict([("unknown", Value::List(unknown))]))
            .into(),
    )
}

fn has_text(arguments: &Value, key: &str) -> bool {
    matches!(get(arguments, key), Some(Value::Str(text))
        if kassiber_pytext::strip(&pyre::lossy(text)).chars().next().is_some())
}

/// `len(json.dumps({"source_funds_recipe": recipe}))`.
fn recipe_chars(recipe: &Value) -> Result<usize, ToolError> {
    dumps(
        &kassiber_envelope::json_ready(dict([("source_funds_recipe", recipe.clone())])),
        &Options::new(),
    )
    .map(|text| text.len())
    .map_err(|_| ToolError::Unexpected)
}

const HISTORY_FIELDS: [&str; 12] = [
    "transaction",
    "source",
    "field_family",
    "field",
    "pricing_only",
    "ai_only",
    "stale_only",
    "start",
    "end",
    "cursor",
    "limit",
    "include_stale",
];

const ACTIVITY_FIELDS: [&str; 13] = [
    "transaction",
    "wallet",
    "source",
    "field_family",
    "field",
    "pricing_only",
    "ai_only",
    "stale_only",
    "start",
    "end",
    "cursor",
    "limit",
    "include_stale",
];

/// Engine errors may quote wallet labels and full entries. Preserve the
/// refusal code and give the caller a safe explanation.
fn tax_read_error(error: ToolError) -> ToolError {
    let ToolError::App(error) = error else {
        return error;
    };
    let message = match error.code.as_str() {
        "journals_stale" => "Process current journal inputs before comparing tax variants.",
        "comparison_blocked" => {
            "Resolve open custody, balance or valuation issues before comparing."
        }
        "stale_context" | "stale_input" => "The book changed. Read the current settings again.",
        _ => "Tax settings or comparison unavailable. Check the book and its policy locally.",
    };
    ToolError::App(AppError::new(error.code, message))
}

/// One read tool over its native service, with the AI path's own checks
/// and projections, in Python's order.
pub fn read_for_ai(
    entry: &ToolEntry,
    kind: &str,
    arguments: &Value,
    state: &mut Value,
    auto_sync: Option<&Value>,
    book: &mut dyn Book,
) -> Result<Value, ToolError> {
    let name = entry.name.as_str();
    let empty = Value::Dict(Vec::new());
    if ARGUMENTLESS.contains(&name) {
        let scope = if name == "ui.profiles.snapshot" {
            Some(profiles_scope(state)?)
        } else {
            None
        };
        let payload = book.read(kind, &empty, "gui")?;
        return match name {
            // The daemon status includes database-wide counts. The assistant
            // gets active-book counts from workspace.health instead.
            "status" if get(state, crate::failures::STATE_CHAT_TURN).is_some() => Ok(only(
                &payload,
                &[
                    "version",
                    "schema_version",
                    "database_encrypted",
                    "upgrade_restore_points",
                    "current_workspace",
                    "current_profile",
                ],
            )),
            "ui.profiles.snapshot" => profiles_for_ai(&payload, scope.expect("checked above")),
            _ => Ok(payload),
        };
    }
    match name {
        "ui.profiles.settings" => {
            refuse_unknown(arguments, &["pool", "method"], kind)?;
            let (_, profile) = book.context()?;
            if !matches!(&profile,Value::Str(id) if !id.is(""))
                || get(state, "scope_profile_id").is_some_and(|id| id != &profile)
            {
                return Err(
                    AppError::new("stale_context", "Select the original book again.").into(),
                );
            }
            let mut args = dict([("profile_id", profile.clone())]);
            let compare = get(arguments, "pool").is_some() || get(arguments, "method").is_some();
            if compare {
                let mut rules = only(arguments, &["pool", "method"]);
                set(&mut rules, "name", s("comparison"));
                set(&mut args, "compare", Value::List(vec![rules]));
            }
            let payload = book.read(kind, &args, "gui").map_err(tax_read_error)?;
            if get(&payload, "profile_id") != Some(&profile) {
                return Err(AppError::new("stale_context", "The active book changed.").into());
            }
            if !compare {
                return Ok(only(
                    &payload,
                    &[
                        "tax_country",
                        "tax_country_preview",
                        "fiat_currency",
                        "journal_input_version",
                        "tax_long_term_days",
                        "gains_algorithm",
                        "gains_algorithms",
                        "cost_basis_pool_scope",
                        "cost_basis_pool_scopes",
                        "method_pool_scopes",
                        "pool_notice",
                        "default_method",
                        "default_pool_scope",
                        "tax_year_start",
                        "timezone",
                        "disposal_order",
                        "disposal_orders",
                        "require_coarse_review",
                        "max_rate_age_minutes",
                        "bitcoin_rail_carrying_value",
                    ],
                ));
            }
            let mut projected = only(
                &payload,
                &[
                    "input_version",
                    "as_of",
                    "planning_only",
                    "report_ready",
                    "engine_version",
                ],
            );
            let summary = |v: &Value| {
                only(
                    v,
                    &[
                        "realized_gain",
                        "remaining_basis",
                        "years",
                        "delta",
                        "year_deltas",
                        "changed_count",
                        "income",
                    ],
                )
            };
            if let Some(base) = get(&payload, "baseline") {
                set(&mut projected, "baseline", summary(base));
            }
            if let Some(Value::List(rows)) = get(&payload, "variants") {
                set(
                    &mut projected,
                    "variants",
                    Value::List(rows.iter().map(summary).collect()),
                );
            }
            Ok(projected)
        }
        "ui.reports.capital_gains" => {
            capital_gains_for_ai(book.read(kind, arguments, "gui")?, arguments)
        }
        "ui.journals.events.list" => journal_events_for_ai(book.read(kind, arguments, "gui")?),
        "ui.journals.verify" => match book.read(kind, arguments, "gui") {
            Ok(report) => Ok(journal_verify_for_ai(&report)),
            Err(error) => Err(journal_verify_error(error)),
        },
        "ui.workspace.overview.snapshot" => {
            let (frozen, _) = profiles_scope(state)?;
            let requested = match get(arguments, "workspace_id") {
                Some(Value::Str(text)) => Some(kassiber_pytext::strip_py(text)),
                _ => None,
            };
            if requested.as_ref() != Some(frozen) {
                return Err(AppError::new(
                    "validation",
                    "The AI book-set overview is limited to the chat's original workspace",
                )
                .into());
            }
            let requested = requested.expect("checked above");
            book.read(
                kind,
                &dict([("workspace_id", Value::Str(requested))]),
                "gui",
            )
        }
        "ui.reports.balance_sheet"
        | "ui.reports.portfolio_summary"
        | "ui.reports.balance_history" => {
            let args = if name == "ui.reports.balance_history" {
                arguments
            } else {
                &empty
            };
            let mut report = book.read(kind, args, "gui")?;
            // These native reports rely on the desktop's currency setting.
            // Supply that same unit to an agent with no surrounding UI.
            set(
                &mut report,
                "fiat_currency",
                s(book.profile_fiat_currency()?),
            );
            Ok(report)
        }
        "ui.reports.tax_summary" => {
            book.tax_summary(arguments, auto_sync.or_else(|| get(state, "auto_sync")))
        }
        "ui.report.blockers" => {
            let mut snapshot = book.report_blockers(auto_sync)?;
            crate::chat::private::add_reasons(&mut snapshot, book);
            Ok(snapshot)
        }
        "ui.transactions.extremes" if get(state, crate::failures::STATE_CHAT_TURN).is_some() => {
            crate::chat::rank::extremes(book, arguments, state)
        }
        "ui.transactions.list" | "ui.transactions.search"
            if get(arguments, "sort") == Some(&s("amount"))
                && get(arguments, "timeline").is_none()
                && get(arguments, "view").is_none() =>
        {
            // Only the desktop's Amount column has signed, grouped sorting.
            // Agent rankings use exact principals, including over MCP.
            let mut args = arguments.clone();
            set(&mut args, "view", s("observations"));
            book.read(kind, &args, "gui")
        }
        "ui.wallets.request_input" => crate::import_runs::wallet_input_request(book, arguments),
        "ui.visuals.render" => crate::visuals::render(book, arguments),
        "ui.imports.list" => {
            crate::import_runs::list_for_ai(book, arguments, crate::executor::full_access(state))
        }
        "ui.imports.rollback.plan"
            if get(state, crate::failures::STATE_CHAT_TURN).is_some()
                && get(arguments, "batch") == Some(&s("latest")) =>
        {
            crate::import_runs::latest_preview(book, crate::executor::full_access(state))
        }
        "ui.imports.rollback.plan" => crate::import_runs::rollback_for_ai(
            book,
            arguments,
            crate::executor::full_access(state),
            false,
        ),
        "ui.review.badges" => {
            if matches!(arguments, Value::Dict(pairs) if !pairs.is_empty()) {
                return Err(AppError::new(
                    "validation",
                    "ui.review.badges does not accept arguments",
                )
                .into());
            }
            book.read(kind, &empty, "gui")
        }
        "ui.transactions.graph" => {
            refuse_unknown(arguments, &["transaction"], "AI transaction graph")?;
            let transaction = match get(arguments, "transaction") {
                Some(Value::Str(text)) => kassiber_pytext::strip_py(text),
                _ => PyStr::new(),
            };
            if transaction.code_points().next().is_none() {
                return Err(AppError::new(
                    "validation",
                    "ui.transactions.graph requires args.transaction",
                )
                .into());
            }
            book.read(
                kind,
                &dict([("transaction", Value::Str(transaction))]),
                "gui",
            )
        }
        "ui.audit.evidence.summary" => {
            Ok(redact_evidence_for_ai(&book.read(kind, arguments, "gui")?))
        }
        "ui.wallets.identify" => wallet_identify_for_ai(arguments, book),
        "ui.chat_files.inspect"
        | "ui.chat_files.artifacts"
        | "ui.chat_files.keys"
        | "ui.chat_files.match" => {
            let view = crate::workbook::View::of(kind).expect("matched above");
            crate::workbook::read_for_ai(view, arguments, state, book)
        }
        "ui.chat_files.wallets.plan" | "ui.chat_files.reference.plan" => {
            use crate::workbook::{action_for_ai, Action};
            let action = if kind == "ui.chat_files.wallets.plan" {
                Action::WalletsPlan
            } else {
                Action::ReferencePlan
            };
            action_for_ai(action, arguments, state, book, false)
        }
        "ui.wallets.analyze_file" => {
            crate::file_analysis::analyze_attached_file(arguments, state, book)
        }
        "ui.wallets.import_attachment.plan" => {
            crate::chat_imports::import_attachment_for_ai(book, state, arguments, false)
        }
        "ui.wallets.import_document.plan" => {
            crate::chat_imports::import_document_for_ai(book, state, arguments, false)
        }
        "ui.reports.privacy_mirror" => {
            let unknown = unknown_fields(arguments, &[]);
            if !unknown.is_empty() {
                return Err(AppError::new(
                    "validation",
                    "ui.reports.privacy_mirror received unsupported arguments",
                )
                .with_details(dict([("unknown", Value::List(unknown))]))
                .into());
            }
            // `report_privacy_mirror(..., redacted=True)`: the CLI's audience.
            book.read("reports.privacy-mirror", &empty, "gui")
        }
        "ui.reports.key_exposure" => {
            refuse_unknown(arguments, &["wallet", "taproot_hidden"], kind)?;
            // The owner's report names addresses, scripts, outpoints and
            // keys; the assistant gets counts and amounts only.
            Ok(crate::key_exposure::key_exposure_for_ai(
                &book.read(kind, arguments, "gui")?,
            ))
        }
        "ui.egress.snapshot" => egress_view(arguments, &mut |after_id, limit| {
            book.egress_ledger(after_id, limit)
        }),
        "ui.reports.lightning_profitability" => {
            // The node's totals only, never the connection block or the
            // per-channel rows, which name peers and channels.
            let payload = book.read(kind, arguments, "gui")?;
            let field = |key: &str| get(&payload, key).cloned().ok_or(ToolError::Unexpected);
            Ok(dict([
                ("syncedAt", field("syncedAt")?),
                ("period", field("period")?),
                ("summary", field("summary")?),
                ("now", field("now")?),
                ("series", field("series")?),
            ]))
        }
        "ui.connections.node.snapshot" => {
            Ok(node_snapshot_for_ai(&book.read(kind, arguments, "gui")?))
        }
        "ui.wallets.addresses" => {
            // assert_scope checked the active book. Never accept an unbound
            // call, a caller-supplied scope or the desktop export mode.
            let mut args = arguments.clone();
            set(&mut args, "expected_scope", expected_scope(state)?);
            set(&mut args, "export", Value::Bool(false));
            wallet_addresses_for_ai(book.read(kind, &args, "gui")?)
        }
        "ui.transactions.signatures" => {
            // Like addresses: only a call bound to the turn's book.
            let mut args = only(arguments, &["through"]);
            set(&mut args, "expected_scope", expected_scope(state)?);
            let row = get(arguments, "transaction").ok_or(ToolError::Unexpected)?;
            set(&mut args, "row", row.clone());
            signatures_for_ai(book.read(kind, &args, "gui")?)
        }
        "ui.wallets.signers" => signatures_for_ai(wallet_signers(book, state, arguments)?),
        "ui.wallets.utxos" => {
            let payload = book.read(kind, arguments, "gui")?;
            if let Some(page) = get(arguments, "inventory_page") {
                if !matches!(page, Value::Int(_)) || get(&payload, "inventory_page") != Some(page) {
                    return Err(
                        AppError::new("validation", "Wallet inventory page unavailable").into(),
                    );
                }
            }
            Ok(wallet_utxos_for_ai(payload))
        }
        // Inline details for repeated observations belong to the desktop.
        // Agents retain the account, count and unknown aggregate.
        "ui.wallets.groups.activity" => Ok(filter_keys(
            &book.read(kind, arguments, "gui")?,
            &|key| matches!(key, Key::Str(name) if name.is("records")),
        )),
        "ui.wallets.groups.list" | "ui.wallets.groups.options" => book.read(kind, arguments, "gui"),
        "ui.wallets.checkpoints.list" => Ok(checkpoints_for_ai(book.read(kind, arguments, "gui")?)),
        // The trace's checkpoints are projected like the list's.
        "ui.wallets.balance_trace" => Ok(balance_trace_for_ai(book.read(kind, arguments, "gui")?)),
        "ui.journals.quarantine" => {
            let mut payload = book.read(kind, arguments, "gui")?;
            shared_review_for_ai(&mut payload, crate::executor::full_access(state));
            Ok(payload)
        }
        "ui.journals.quarantine_explain" => Ok(quarantine_explain_for_ai(
            book.read(kind, arguments, "gui")?,
            crate::executor::full_access(state),
        )),
        "ui.transactions.history" => {
            refuse_unknown(arguments, &HISTORY_FIELDS, "ui.transactions.history")?;
            if !has_text(arguments, "transaction") {
                return Err(AppError::new(
                    "validation",
                    "ui.transactions.history requires args.transaction",
                )
                .into());
            }
            book.read(kind, arguments, "gui")
        }
        "ui.activity.history" => {
            refuse_unknown(arguments, &ACTIVITY_FIELDS, "ui.activity.history")?;
            book.read(kind, arguments, "gui")
        }
        "ui.activity.stale" => {
            if matches!(arguments, Value::Dict(pairs) if !pairs.is_empty()) {
                return Err(AppError::new(
                    "validation",
                    "ui.activity.stale does not accept arguments",
                )
                .into());
            }
            book.read(kind, arguments, "gui")
        }
        "ui.attachments.list" => {
            let mut arguments = arguments.clone();
            if get(&arguments, "limit").is_none() {
                set(&mut arguments, "limit", Value::from(100));
            }
            Ok(redact_evidence_for_ai(&book.read(kind, &arguments, "gui")?))
        }
        "ui.loans.list" => {
            let limit = coerce_positive_int(
                get(arguments, "limit").unwrap_or(&Value::from(100)),
                "limit",
                200,
            )?;
            loans_for_ai(book.read(kind, &empty, "gui")?, limit)
        }
        // `_review_workflow_payload(..., authored_source="ai_tool")`: the
        // native route applies the AI rules (redacted explanations, the
        // operation authority checks, plans that must reach the provider
        // unchanged, no acquisition-effect receipts).
        "ui.review.cases" => {
            let full_access = crate::executor::full_access(state);
            let mut page = book.review(kind, arguments, full_access)?;
            shared_review_for_ai(&mut page, full_access);
            Ok(page)
        }
        "ui.review.request_input" | "ui.review.plan" | "ui.review.receipt" => {
            book.review(kind, arguments, crate::executor::full_access(state))
        }
        _ if kind.starts_with("ui.chain_analysis.") => {
            chain_analysis_for_ai(kind, arguments, state, book)
        }
        _ if COMMERCIAL_READS.contains(&kind) => {
            Ok(redact_evidence_for_ai(&book.read(kind, arguments, "gui")?))
        }
        _ if SOURCE_FUNDS_READS.contains(&kind) => {
            let mut arguments = arguments.clone();
            if kind == "ui.source_funds.request_input" {
                if let Some(explanation) = get(&arguments, "explanation").cloned() {
                    set(
                        &mut arguments,
                        "explanation",
                        redact_ai_tool_result(&redact_source_funds_for_ai(&explanation)),
                    );
                }
            }
            let payload = book.read(kind, &arguments, "gui")?;
            if matches!(
                kind,
                "ui.source_funds.review_context" | "ui.source_funds.request_input"
            ) {
                let recipe = get(&payload, "recipe")
                    .cloned()
                    .ok_or(ToolError::Unexpected)?;
                if recipe_chars(&recipe)? > 4096 {
                    return Err(AppError::new("source_funds_recipe_too_large", "This source-funds recipe is too large for a chat continuation")
                        .with_hint("Narrow the disclosure options or shorten the note, or continue in the local UI or CLI.")
                        .into());
                }
                if !py_eq(
                    &redact_ai_tool_result(&redact_source_funds_for_ai(&recipe)),
                    &recipe,
                ) {
                    return Err(AppError::new("source_funds_recipe_private", "This source-funds recipe cannot be returned unchanged to an AI provider")
                        .with_hint("Use a destination label and non-sensitive note, or review the full recipe in the local UI or CLI.")
                        .into());
                }
            }
            Ok(redact_source_funds_for_ai(&payload))
        }
        _ if kind.starts_with("ui.transfers.")
            || kind.starts_with("ui.saved_views.")
            || matches!(
                kind,
                "ui.custody.gaps.list"
                    | "ui.custody.gaps.review_context"
                    | "ui.custody.gaps.history"
                    | "ui.custody.review.plan"
            ) =>
        {
            book.read(kind, arguments, "ai_tool")
        }
        _ => book.read(kind, arguments, "gui"),
    }
}

/// `_chain_analysis_ai_payload(conn, runtime, kind, args)`: on-device
/// providers get the curated result; any other provider gets the
/// `ca-ref:` projection, and errors without their details, because a
/// saved-query failure can carry public subjects.
pub(crate) fn chain_analysis_for_ai(
    kind: &str,
    arguments: &Value,
    state: &Value,
    book: &mut dyn Book,
) -> Result<Value, ToolError> {
    let profile = book.active_profile()?;
    // Every tool and unprojected result with full agent access (#678).
    let on_device = crate::executor::full_access(state);
    if crate::analysis::on_device_kind(kind) && !on_device {
        return Err(AppError::new(
            "agent_access_restricted",
            "Source acquisition and dataset imports are unavailable while this provider's agent access is restricted",
        )
        .with_hint("Set the provider's agent access to full in Settings → Assistant, or use the desktop workflow.")
        .into());
    }
    let result = (|| {
        let decoded = book.decode_analysis_references(&profile, arguments)?;
        if matches!(
            kind,
            "ui.chain_analysis.datasets.import" | "ui.chain_analysis.datasets.import.start"
        ) {
            // Consent was bound to this exact local validation.
            book.dataset_preview(&decoded)?;
        }
        if kind.starts_with("ui.chain_analysis.datasets.") && kind.ends_with(".start") {
            // Background dataset work needs the chat's job starter, which
            // this executor state never carries.
            return Err(ToolError::App(AppError::new(
                "daemon_required",
                "Background dataset work requires a running daemon; use the synchronous CLI operation",
            )));
        }
        book.read(kind, &decoded, "gui")
    })();
    let result = match result {
        Ok(result) => result,
        Err(ToolError::App(error)) if !on_device => {
            return Err(AppError::new(
                error.code,
                "Local chain investigation could not complete; inspect the error code and refresh the case or query",
            )
            .retryable(error.retryable)
            .into());
        }
        Err(error) => return Err(error),
    };
    if on_device {
        return Ok(result);
    }
    crate::analysis::project_ai_result(&result, &mut |value| {
        book.issue_analysis_reference(&profile, value)
    })
}

/// `_ai_safe_egress_snapshot(args)`: the argument checks, then the counts
/// over `ledger(after_id, limit)`.
pub fn egress_view(
    arguments: &Value,
    ledger: &mut dyn FnMut(i64, i64) -> Result<Value, ToolError>,
) -> Result<Value, ToolError> {
    refuse_unknown(arguments, &["after_id", "limit"], "ui.egress.snapshot")?;
    let after_id = match get(arguments, "after_id") {
        Some(raw) if kassiber_envelope::truthy(raw) => {
            coerce_positive_int(raw, "after_id", i64::MAX)?
        }
        _ => 0,
    };
    let limit = coerce_positive_int(
        get(arguments, "limit").unwrap_or(&Value::from(100)),
        "limit",
        500,
    )?;
    let snapshot = ledger(after_id, limit)?;
    Ok(ai_safe_egress_snapshot(after_id, &snapshot))
}

/// `_ai_safe_egress_snapshot(args)` over a ledger snapshot
/// (`{"records", "last_id", "gap"}`): counts per subsystem only; hosts,
/// ports, paths and bodies never reach the model.
pub fn ai_safe_egress_snapshot(after_id: i64, snapshot: &Value) -> Value {
    let records: Vec<&Value> = match get(snapshot, "records") {
        Some(Value::List(records)) => records.iter().collect(),
        _ => Vec::new(),
    };
    let mut by_subsystem: Vec<(Key, Value)> = Vec::new();
    for record in records
        .iter()
        .filter(|record| matches!(record, Value::Dict(_)))
    {
        let subsystem = match get(record, "subsystem") {
            Some(subsystem) if kassiber_envelope::truthy(subsystem) => {
                kassiber_envelope::py_str(subsystem)
            }
            _ => "unknown".to_owned(),
        };
        let bytes = match get(record, "bytes_out") {
            Some(Value::Int(n)) => n.clone(),
            _ => BigInt::from(0),
        };
        let key = Key::from(subsystem.as_str());
        match by_subsystem.iter_mut().find(|(name, _)| *name == key) {
            Some((_, row)) => {
                let count = match get(row, "records") {
                    Some(Value::Int(n)) => n.clone() + 1,
                    _ => BigInt::from(1),
                };
                let total = match get(row, "bytes_out") {
                    Some(Value::Int(n)) => n.clone() + bytes,
                    _ => bytes,
                };
                set(row, "records", Value::Int(count));
                set(row, "bytes_out", Value::Int(total));
            }
            None => by_subsystem.push((
                key,
                dict([
                    ("records", Value::from(1)),
                    ("bytes_out", Value::Int(bytes)),
                ]),
            )),
        }
    }
    dict([
        ("after_id", Value::from(after_id)),
        ("last_id", get(snapshot, "last_id").cloned().unwrap_or(Value::Null)),
        ("gap", Value::Bool(get(snapshot, "gap").is_some_and(kassiber_envelope::truthy))),
        ("records_returned", Value::from(records.len())),
        ("by_subsystem", Value::Dict(by_subsystem)),
        (
            "privacy_note",
            s("Hosts, ports, paths, query strings, headers, request bodies, and configured backend identities are intentionally omitted from the AI-facing view."),
        ),
    ])
}

/// `_AI_PROCESS_JOURNALS_REMEDIATION`.
fn process_journals_remediation() -> Value {
    dict([
        ("action", s("process_journals")),
        ("tool", s("ui.journals.process")),
        ("target", Value::Dict(Vec::new())),
        ("desktop_only", Value::Bool(false)),
    ])
}

/// `_ai_journal_unavailable(reason, as_of=..., freshness=...)`: an explicit
/// stand-in for journal figures the model must not quote. Zeros and empty
/// lists read as "nothing booked"; `null` figures with a status, reason and
/// remediation cannot be mistaken for that.
fn journal_unavailable(reason: &str, as_of: Value) -> Vec<(Key, Value)> {
    let message = if reason == "journals_never_processed" {
        "Journals have never been processed for this book, so there are no figures yet."
    } else {
        "Journal inputs changed since the last processing; these figures are withheld until journals are processed again."
    };
    vec![
        (Key::from("status"), s("unavailable")),
        (Key::from("reason"), s(reason)),
        (Key::from("message"), s(message)),
        (Key::from("as_of"), as_of),
        (Key::from("journal_freshness"), Value::Null),
        (Key::from("remediation"), process_journals_remediation()),
    ]
}

/// `_ai_journal_stale(as_of)`: quarantine is the last processing's verdict;
/// say so instead of hiding it.
fn journal_stale(as_of: Value) -> Value {
    dict([
        ("status", s("stale")),
        ("reason", s("journals_stale")),
        ("as_of", as_of),
        (
            "message",
            s("These rows are what the last journal processing held. Inputs changed since; process journals before treating the counts as current."),
        ),
        ("remediation", process_journals_remediation()),
    ])
}

/// `payload.get(key) or {}`, as a dict to read and spread.
fn section(payload: &Value, key: &str) -> Value {
    match get(payload, key) {
        Some(found @ Value::Dict(_)) => found.clone(),
        _ => Value::Dict(Vec::new()),
    }
}

fn field(value: &Value, key: &str) -> Value {
    get(value, key).cloned().unwrap_or(Value::Null)
}

fn flag(value: &Value, key: &str) -> bool {
    get(value, key).is_some_and(kassiber_envelope::truthy)
}

/// `{**base, key: None, ...}`.
fn nulled(mut base: Value, keys: &[&str]) -> Value {
    for key in keys {
        set(&mut base, key, Value::Null);
    }
    base
}

/// `{**marker, **rest}`.
fn marked(mut marker: Vec<(Key, Value)>, rest: Vec<(&str, Value)>) -> Value {
    for (key, value) in rest {
        marker.retain(|(existing, _)| *existing != Key::from(key));
        marker.push((Key::from(key), value));
    }
    Value::Dict(marker)
}

/// Another crypto asset's booked cost basis that does not cover its whole
/// quantity (`basisComplete` false) reaches the assistant as
/// `partialCostBasis` beside `basisQuantity`, and its `costBasis` as `null`,
/// so a partial basis is never read as the full one
/// (docs/plan/24-crypto-assets.md). The book overview carries the list
/// itself, the book-set overview once per book.
pub fn partial_basis_for_ai(kind: &str, mut payload: Value) -> Value {
    fn assets(book: &mut Value) {
        let Some(Value::List(mut items)) = get(book, "otherAssets").cloned() else {
            return;
        };
        for item in &mut items {
            if get(item, "basisComplete") != Some(&Value::Bool(true)) {
                let basis = field(item, "costBasis");
                set(item, "costBasis", Value::Null);
                set(item, "partialCostBasis", basis);
            }
        }
        set(book, "otherAssets", Value::List(items));
    }
    match kind {
        "ui.overview.snapshot" => assets(&mut payload),
        "ui.workspace.overview.snapshot" => {
            if let Some(Value::List(mut books)) = get(&payload, "books").cloned() {
                books.iter_mut().for_each(assets);
                set(&mut payload, "books", Value::List(books));
            }
        }
        _ => {}
    }
    payload
}

/// `_project_stale_journal_figures_for_ai(kind, payload)` (#681): stale
/// journal-derived figures in an AI read become `null` with an explicit
/// state. The desktop pages read the same builders and show their own stale
/// state, so this lives only in the AI projection. It runs after the read's
/// own journal refresh: figures stay stale only when that refresh failed or
/// was disabled (an MCP read).
pub fn stale_journal_figures_for_ai(kind: &str, payload: Value) -> Value {
    if !matches!(payload, Value::Dict(_)) {
        return payload;
    }
    match kind {
        "ui.journals.transfers.list" => {
            let summary = section(&payload, "summary");
            if get(&summary, "projection_status") != Some(&s("stale")) {
                return payload;
            }
            let mut kept = Value::Dict(Vec::new());
            for key in ["workspace", "profile", "limit"] {
                set(&mut kept, key, field(&summary, key));
            }
            let kept = nulled(
                kept,
                &[
                    "manual_pairs",
                    "same_asset_pairs",
                    "cross_asset_pairs",
                    "journal_transfer_entries",
                ],
            );
            marked(
                journal_unavailable("journals_stale", Value::Null),
                vec![("summary", kept), ("pairs", Value::Null)],
            )
        }
        "ui.reports.capital_gains" | "ui.journals.events.list" | "ui.journals.snapshot" => {
            let status = section(
                &payload,
                if kind == "ui.journals.events.list" {
                    "summary"
                } else {
                    "status"
                },
            );
            if !flag(&status, "needsJournals") {
                return payload;
            }
            let as_of = field(&status, "lastProcessedAt");
            let reason = if kassiber_envelope::truthy(&as_of) || kind == "ui.reports.capital_gains"
            {
                "journals_stale"
            } else {
                "journals_never_processed"
            };
            let marker = journal_unavailable(reason, as_of);
            match kind {
                "ui.reports.capital_gains" => marked(
                    marker,
                    vec![
                        ("year", field(&payload, "year")),
                        ("availableYears", field(&payload, "availableYears")),
                        ("journal_status", status),
                        ("totals", Value::Null),
                        ("kennzahlRows", Value::Null),
                        ("rows", Value::Null),
                    ],
                ),
                "ui.journals.events.list" => marked(
                    marker,
                    vec![
                        (
                            "summary",
                            nulled(status, &["count", "reportableCount", "entryTypes"]),
                        ),
                        ("events", Value::Null),
                    ],
                ),
                _ => marked(
                    marker,
                    vec![
                        ("journal_status", status),
                        ("entryTypes", Value::Null),
                        ("recent", Value::Null),
                        ("recentByType", Value::Null),
                    ],
                ),
            }
        }
        "ui.overview.snapshot" => {
            let Some(fiat @ Value::Dict(_)) = get(&payload, "fiat").cloned() else {
                return payload;
            };
            let stale = matches!(get(&fiat, "completeness"), Some(completeness @ Value::Dict(_))
                if get(completeness, "state") == Some(&s("stale")));
            if !stale {
                return payload;
            }
            let mut fiat = nulled(fiat, &["eurCostBasis", "eurUnrealized", "eurRealizedYTD"]);
            set(
                &mut fiat,
                "availability",
                Value::Dict(journal_unavailable("journals_stale", Value::Null)),
            );
            let mut payload = payload;
            set(&mut payload, "fiat", fiat);
            payload
        }
        "ui.journals.quarantine" => {
            let summary = section(&payload, "summary");
            let freshness = section(&summary, "freshness");
            if !flag(&freshness, "needs_processing") {
                return payload;
            }
            let as_of = field(&freshness, "last_processed_at");
            if kassiber_envelope::truthy(&as_of) {
                let mut payload = payload;
                set(&mut payload, "projection", journal_stale(as_of));
                return payload;
            }
            marked(
                journal_unavailable("journals_never_processed", Value::Null),
                vec![
                    (
                        "summary",
                        nulled(
                            summary,
                            &[
                                "count",
                                "by_reason",
                                "attention_count",
                                "waiting_count",
                                "blocking_count",
                                "scope_count",
                                "groups",
                                "group_count",
                            ],
                        ),
                    ),
                    ("items", Value::Null),
                ],
            )
        }
        // One row's explanation stays useful when the journals are stale;
        // it carries the same projection marker as the quarantine reads.
        "ui.journals.quarantine_explain" => {
            let freshness = section(&section(&payload, "journals"), "freshness");
            if !flag(&freshness, "needs_processing") {
                return payload;
            }
            let as_of = field(&freshness, "last_processed_at");
            if kassiber_envelope::truthy(&as_of) {
                let mut payload = payload;
                set(&mut payload, "projection", journal_stale(as_of));
                return payload;
            }
            // Never processed: no figures, only the row and the step that
            // processes the journals.
            let process = match field(&payload, "next_steps") {
                Value::List(steps) => Value::List(
                    steps
                        .into_iter()
                        .filter(|step| get(step, "tool") == Some(&s("ui_journals_process")))
                        .collect(),
                ),
                _ => Value::List(vec![]),
            };
            marked(
                journal_unavailable("journals_never_processed", Value::Null),
                vec![
                    ("transaction", field(&payload, "transaction")),
                    ("journals", field(&payload, "journals")),
                    ("next_steps", process),
                ],
            )
        }
        "ui.journals.quarantine.groups" => {
            if !flag(&payload, "needs_processing") {
                return payload;
            }
            let as_of = field(&payload, "last_processed_at");
            if kassiber_envelope::truthy(&as_of) {
                let mut payload = payload;
                set(&mut payload, "projection", journal_stale(as_of));
                return payload;
            }
            marked(
                journal_unavailable("journals_never_processed", Value::Null),
                vec![("definitions", field(&payload, "definitions"))],
            )
        }
        _ => payload,
    }
}

/// `ui.journals.verify` for the assistant: the check's statuses and counts
/// per table, wallet and year, and each listed difference as its table,
/// change kind and changed column names. No cell values, amounts, row keys,
/// transaction ids, labels or refusal messages reach the provider.
pub fn journal_verify_for_ai(report: &Value) -> Value {
    let field = |name: &str| get(report, name).cloned();
    let mut out = Vec::new();
    for name in [
        "status",
        "reason",
        "deterministic",
        "differing",
        "truncated",
        "limit",
        "journal_input_version",
        "last_processed_input_version",
        "journal_semantics_version",
    ] {
        if let Some(value) = field(name) {
            out.push((name, value));
        }
    }
    if let Some(error) = get(report, "error") {
        out.push((
            "error",
            dict([("code", get(error, "code").cloned().unwrap_or(Value::Null))]),
        ));
    }
    if let Some(inventory) = get(report, "inventory") {
        out.push((
            "inventory",
            dict(
                [
                    "status",
                    "quarantined",
                    "pending",
                    "custody",
                    "loan_review",
                    "differences",
                    "adjusted",
                ]
                .map(|key| (key, get(inventory, key).cloned().unwrap_or(Value::Null))),
            ),
        ));
    }
    // A list cut to `VERIFY_AI_ENTRIES` here is truncated for the assistant
    // even when the check itself listed everything it found.
    let mut cut = false;
    if let Some(Value::List(all)) = get(report, "tables") {
        let tables = all
            .iter()
            .take(VERIFY_AI_ENTRIES)
            .map(|table| {
                dict(
                    ["table", "stored", "recomputed", "differing"]
                        .map(|name| (name, get(table, name).cloned().unwrap_or(Value::Null))),
                )
            })
            .collect();
        if let Some(more) = all.len().checked_sub(VERIFY_AI_ENTRIES).filter(|n| *n > 0) {
            cut = true;
            out.push(("tables_omitted", Value::Int((more as i64).into())));
        }
        out.push(("tables", Value::List(tables)));
    }
    for (name, omitted) in [
        ("by_wallet", "by_wallet_omitted"),
        ("by_year", "by_year_omitted"),
    ] {
        if let Some(Value::Dict(counts)) = get(report, name) {
            let (kept, rest) = capped_counts(counts);
            out.push((name, Value::Dict(kept)));
            if let Some(rest) = rest {
                out.push((omitted, rest));
            }
        }
    }
    if let Some(Value::List(differences)) = get(report, "differences") {
        let differences = differences
            .iter()
            .take(VERIFY_AI_ENTRIES)
            .map(|difference| {
                let columns = match get(difference, "columns") {
                    Some(Value::List(columns)) => Value::List(
                        columns
                            .iter()
                            .take(VERIFY_AI_COLUMNS)
                            .map(|column| get(column, "column").cloned().unwrap_or(Value::Null))
                            .collect(),
                    ),
                    _ => Value::List(Vec::new()),
                };
                dict([
                    (
                        "table",
                        get(difference, "table").cloned().unwrap_or(Value::Null),
                    ),
                    (
                        "change",
                        get(difference, "change").cloned().unwrap_or(Value::Null),
                    ),
                    ("columns", columns),
                ])
            })
            .collect();
        out.push(("differences", Value::List(differences)));
    }
    if let Some(Value::List(all)) = get(report, "differences") {
        if let Some(more) = all.len().checked_sub(VERIFY_AI_ENTRIES).filter(|n| *n > 0) {
            cut = true;
            out.push(("differences_omitted", Value::Int((more as i64).into())));
        }
    }
    if cut {
        match out.iter_mut().find(|(name, _)| *name == "truncated") {
            Some((_, value)) => *value = Value::Bool(true),
            None => out.push(("truncated", Value::Bool(true))),
        }
    }
    dict(out)
}

#[cfg(test)]
mod journal_verify_tests {
    use super::*;

    #[test]
    fn the_journal_check_reaches_the_assistant_as_counts_and_column_names_only() {
        let report = kassiber_pytext::loads(
            r#"{"status": "different", "reason": "stored journals differ from a recomputation from the current inputs",
                "inventory":{"status":"incomplete","custody":2,"rows":[{"wallet":"SENTINEL_INVENTORY","tax_msat":"4242.42"}]},
                "profile": "SENTINEL_BOOK", "profile_id": "SENTINEL_PROFILE_ID", "differing": 2,
                "deterministic": true, "truncated": false, "limit": 20,
                "tables": [{"table": "journal_entries", "stored": 3, "recomputed": 3, "differing": 2}],
                "by_wallet": {"w1": 2}, "by_year": {"2024": 2},
                "error": {"code": "custody_refused", "message": "SENTINEL_MESSAGE 4242.42"},
                "differences": [{"table": "journal_entries", "change": "changed",
                  "key": "SENTINEL_TX|w1|disposal|BTC", "transaction_id": "SENTINEL_TX", "wallet_id": "w1", "year": "2024",
                  "columns": [{"column": "cost_basis_exact", "stored": "SENTINEL_AMOUNT 99999.99", "recomputed": "4242.42"},
                              {"column": "calculation", "stored": "{\"text\": \"SENTINEL_DESCRIPTION Alice\"}", "recomputed": "x"}]}]}"#,
        )
        .unwrap();
        let projected = dumps(&journal_verify_for_ai(&report), &Options::new()).unwrap();
        assert!(projected.contains("incomplete"));
        for leaked in [
            "SENTINEL",
            "99999.99",
            "4242.42",
            "Alice",
            "\"key\"",
            "transaction_id",
        ] {
            assert!(!projected.contains(leaked), "{leaked}: {projected}");
        }
        for kept in [
            "different",
            "journal_entries",
            "cost_basis_exact",
            "calculation",
            "\"w1\": 2",
            "\"2024\": 2",
            "custody_refused",
        ] {
            assert!(projected.contains(kept), "{kept}: {projected}");
        }
    }
}

/// Entries of each list or count map `journal_verify_for_ai` passes on.
const VERIFY_AI_ENTRIES: usize = 50;
/// Column names per difference.
const VERIFY_AI_COLUMNS: usize = 20;
/// Characters of a count map key (a wallet id or a year).
const VERIFY_AI_KEY_CHARS: usize = 64;

/// The largest `VERIFY_AI_ENTRIES` counts (ties by key), keys cut to
/// `VERIFY_AI_KEY_CHARS`, and what was left out.
fn capped_counts(counts: &[(Key, Value)]) -> (Vec<(Key, Value)>, Option<Value>) {
    let count = |value: &Value| match value {
        Value::Int(n) => n.to_string().parse::<i64>().unwrap_or(0),
        _ => 0,
    };
    let mut sorted: Vec<&(Key, Value)> = counts.iter().collect();
    sorted.sort_by_key(|entry| std::cmp::Reverse(count(&entry.1)));
    let kept = sorted
        .iter()
        .take(VERIFY_AI_ENTRIES)
        .map(|(key, value)| {
            let key = match key {
                Key::Str(text) => {
                    let text = String::from_utf8_lossy(text.as_surrogatepass_bytes());
                    Key::from(
                        text.chars()
                            .take(VERIFY_AI_KEY_CHARS)
                            .collect::<String>()
                            .as_str(),
                    )
                }
                other => other.clone(),
            };
            (key, Value::Int(count(value).into()))
        })
        .collect();
    let rest: Vec<_> = sorted.iter().skip(VERIFY_AI_ENTRIES).collect();
    let omitted = (!rest.is_empty()).then(|| {
        dict([
            ("entries", Value::Int((rest.len() as i64).into())),
            (
                "count",
                Value::Int(rest.iter().map(|(_, v)| count(v)).sum::<i64>().into()),
            ),
        ])
    });
    (kept, omitted)
}

/// A failed journal check for the assistant: its code and a fixed message,
/// never the error text (which can quote book values).
fn journal_verify_error(error: ToolError) -> ToolError {
    match error {
        ToolError::App(error) => ToolError::App(AppError::new(
            error.code.as_str(),
            "The journal reproducibility check could not run on this book",
        )),
        other => other,
    }
}

#[cfg(test)]
mod journal_verify_bound_tests {
    use super::*;

    #[test]
    fn a_failed_check_reaches_the_assistant_without_its_message() {
        let error = AppError::new("internal_error", "invalid integer: SENTINEL_COUNT 4242")
            .with_hint("SENTINEL_HINT");
        let ToolError::App(projected) = journal_verify_error(ToolError::App(error)) else {
            panic!("app error");
        };
        let text = format!("{projected:?}");
        assert!(
            !text.contains("SENTINEL") && !text.contains("4242"),
            "{text}"
        );
        assert_eq!(projected.code, "internal_error");
    }

    #[test]
    fn huge_count_maps_are_capped_with_truncation_metadata() {
        let wallets: Vec<(Key, Value)> = (0..10_000)
            .map(|i| {
                (
                    Key::from(format!("wallet-{i:05}-{}", "x".repeat(100)).as_str()),
                    Value::Int(((i % 7) + 1).into()),
                )
            })
            .collect();
        let report = dict([
            ("status", s("different")),
            ("by_wallet", Value::Dict(wallets)),
            (
                "differences",
                Value::List(
                    (0..5_000)
                        .map(|_| dict([("table", s("journal_entries")), ("change", s("missing"))]))
                        .collect(),
                ),
            ),
        ]);
        let projected = journal_verify_for_ai(&report);
        let text = dumps(&projected, &Options::new()).unwrap();
        assert!(text.len() < 16 * 1024, "{} bytes", text.len());
        let omitted = get(&projected, "by_wallet_omitted").expect("truncation metadata");
        assert_eq!(get(omitted, "entries"), Some(&Value::Int(9_950.into())));
        let Some(Value::List(differences)) = get(&projected, "differences") else {
            panic!()
        };
        assert_eq!(differences.len(), VERIFY_AI_ENTRIES);
    }

    #[test]
    fn a_list_cut_for_the_assistant_is_marked_truncated() {
        let report = dict([
            ("status", s("different")),
            ("truncated", Value::Bool(false)),
            ("limit", Value::Int(100.into())),
            (
                "differences",
                Value::List(
                    (0..75)
                        .map(|_| dict([("table", s("journal_entries")), ("change", s("missing"))]))
                        .collect(),
                ),
            ),
        ]);
        let projected = journal_verify_for_ai(&report);
        assert_eq!(get(&projected, "truncated"), Some(&Value::Bool(true)));
        assert_eq!(
            get(&projected, "differences_omitted"),
            Some(&Value::Int(25.into()))
        );
        let within = dict([
            ("truncated", Value::Bool(false)),
            ("differences", Value::List(vec![])),
        ]);
        assert_eq!(
            get(&journal_verify_for_ai(&within), "truncated"),
            Some(&Value::Bool(false))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_keeps_accounting_labels_but_drops_nested_attachment_names() {
        let row = dict([
            ("attachment_type", s("file")),
            ("original_filename", s("personal.pdf")),
            ("label", s("personal.pdf")),
            ("display_label", s("OCR source: personal.pdf")),
            ("media_type", s("application/pdf")),
        ]);
        let data = dict([
            ("label", s("Income")),
            ("attachments", Value::List(vec![row])),
        ]);
        let result = dumped(&auto_evidence(&data));
        assert!(result.contains("Income") && result.contains("application/pdf"));
        assert!(!result.contains("personal.pdf"));
    }

    fn dumped(value: &Value) -> String {
        dumps(value, &Options::new()).unwrap()
    }

    #[test]
    fn worklist_keeps_the_collateral_warning_without_its_drill_down() {
        let warning = dict([
            ("id", s("loan_return_unresolved")),
            ("severity", s("blocking")),
            ("title", s("Review collateral returns")),
            ("detail", s("Check unlinked returns")),
            ("daemon_kind", s("ui.loans.list")),
        ]);
        let mut full = warning.clone();
        set(&mut full, "group_count", 3.into());
        set(&mut full, "transaction_id", s("collateral-row"));
        let other = dict([
            ("id", s("sync_failed")),
            ("counts", dict([("sources", 2.into())])),
        ]);
        let snapshot = dict([
            ("ready", Value::Bool(false)),
            (
                "blockers",
                Value::List(vec![full, other.clone(), dict([("id", s("third"))])]),
            ),
        ]);
        let result = readiness_summary(snapshot, 2);
        assert_eq!(get(&result, "ready"), Some(&Value::Bool(false)));
        assert_eq!(
            get(&result, "blockers"),
            Some(&Value::List(vec![warning, other]))
        );
    }

    #[test]
    fn country_figures_survive_the_gains_projection_without_drill_down_ids() {
        let payload = kassiber_pytext::loads(r#"{"countryFigures":{"status":"ok","short_gain":"21.55"},"breakdown":[{"transactionIds":["private-id"]}],"indicativeTax":123}"#).unwrap();
        let projected = capital_gains_for_ai(payload, &Value::Null).unwrap();
        let data = dumped(&projected);
        assert!(data.contains("21.55"));
        assert!(!data.contains("private-id"));
        assert!(!data.contains("indicativeTax"));
    }

    #[test]
    fn tax_scenario_errors_do_not_quote_entries_or_wallets() {
        let error = AppError::new("validation", "private wallet").with_details(s("private row"));
        let ToolError::App(safe) = tax_read_error(error.into()) else {
            panic!()
        };
        assert_eq!(safe.code, "validation");
        assert!(!safe.message.contains("private"));
        assert!(safe.details.is_none());
    }

    #[test]
    fn a_partial_basis_of_another_asset_never_reads_as_the_full_one() {
        let assets = r#"[{"asset": "ETH", "costBasis": 2000.0, "basisQuantity": "1", "basisComplete": false, "unrealized": null}, {"asset": "SOL", "costBasis": 50.0, "basisQuantity": "2", "basisComplete": true, "unrealized": 10.0}]"#;
        let book = kassiber_pytext::loads(&format!(r#"{{"otherAssets": {assets}}}"#)).unwrap();
        let expected = r#"{"otherAssets": [{"asset": "ETH", "costBasis": null, "basisQuantity": "1", "basisComplete": false, "unrealized": null, "partialCostBasis": 2000.0}, {"asset": "SOL", "costBasis": 50.0, "basisQuantity": "2", "basisComplete": true, "unrealized": 10.0}]}"#;
        assert_eq!(
            dumped(&partial_basis_for_ai("ui.overview.snapshot", book.clone())),
            expected
        );
        let set = kassiber_pytext::loads(&format!(r#"{{"books": [{expected}]}}"#)).unwrap();
        let books =
            kassiber_pytext::loads(&format!(r#"{{"books": [{}]}}"#, dumped(&book))).unwrap();
        assert_eq!(
            dumped(&partial_basis_for_ai(
                "ui.workspace.overview.snapshot",
                books
            )),
            dumped(&set)
        );
        // Other reads pass through.
        assert_eq!(
            dumped(&partial_basis_for_ai("ui.reports.summary", book.clone())),
            dumped(&book)
        );
    }
}

#[cfg(test)]
mod shared_review_tests {
    use super::*;
    #[test]
    fn restrict_shared_questions_to_the_review_authority_and_keep_outpoints_private() {
        let page=kassiber_pytext::loads(r#"{
            "cases":[{"shared_transaction":{"txid":"shared"},"supported_operations":["shared_residual_classification"]}],
            "shared_answers":[{"txid":"answered"}],
            "resolved_gaps":[{"gap_id":"bridge"}],
            "gap_ids":["bridge"],
            "next_steps":[{"arguments":{"operations":[{"type":"shared_residual_classification","txids":["shared"]}]}},{"tool":"ui_review_cases"}],
            "detail":{"txid":"shared","residual_msat":1,"own_inputs":["secret:1"],"own_outputs":["secret:2"]}
        }"#).unwrap();
        for full in [false, true] {
            let mut projected = page.clone();
            shared_review_for_ai(&mut projected, full);
            let raw = dumps(&projected, &Options::new()).unwrap();
            assert!(!raw.contains("secret"));
            assert_eq!(raw.contains("shared_transaction"), full);
            assert_eq!(raw.contains("answered"), full);
            assert_eq!(raw.contains("bridge"), full);
            assert_eq!(raw.contains("txid"), full);
            assert!(raw.contains("ui_review_cases"));
            assert!(raw.contains("residual_msat"));
        }
    }
}
