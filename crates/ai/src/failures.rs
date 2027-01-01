//! Structured records of failed assistant and MCP tool calls, and of plan
//! previews that came back unappliable (docs/reference/logging.md#ai-tool-failures).
//!
//! A process-wide, bounded RAM store: chat workers, the MCP server's
//! per-call daemons and the desktop daemon all record here, the daemon
//! mirrors each record into its log ring (so support bundles carry it), and
//! `ui.diagnostics.recent_failures` reads it back for the same book and chat
//! session. Nothing here touches disk.
//!
//! A record keeps the tool's name, the argument key paths (never a value,
//! never the prompt), the error code, the hint and bounded, redacted error
//! details. Text passes the secret floor and the assistant's result
//! redaction before it is stored.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use kassiber_envelope::redaction::{redact_secret_text, redact_secret_value};
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::{Key, Value};

use crate::catalog::ToolEntry;
use crate::redact::redact_ai_tool_result;
use crate::ToolError;

/// Records the store keeps; older ones are evicted first.
pub const MAX_RECORDS: usize = 256;
/// Argument key paths kept per record.
pub const MAX_ARGUMENT_KEYS: usize = 48;
/// Bound on a record's details, as compact JSON.
pub const MAX_DETAILS_CHARS: usize = 4000;
/// Bound on a hint.
const MAX_HINT_CHARS: usize = 500;
/// Argument nesting the key paths follow.
const MAX_KEY_DEPTH: usize = 3;
/// Argument nodes the key-path walk visits before it stops.
const MAX_KEY_NODES: usize = 4096;
/// List items a record's details keep.
const MAX_DETAIL_ITEMS: usize = 20;

/// Runtime-state keys the chat loop sets so a failure can name its turn
/// and session. They are internal and never reach the model.
pub const STATE_CHAT_REQUEST: &str = "chat_request_key";
pub const STATE_CHAT_SESSION: &str = "chat_session_id";
/// The turn's internal identity ([`next_turn`]): unlike a caller-chosen
/// request id it is never reused, so it alone decides which turn a record
/// belongs to.
pub const STATE_CHAT_TURN: &str = "chat_turn_id";

/// A new, never reused turn identity for this process.
pub fn next_turn() -> String {
    static TURNS: AtomicU64 = AtomicU64::new(0);
    format!("turn-{}", TURNS.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Which caller ran the tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// A tool call the model made in a chat turn.
    Chat,
    /// A read the chat planned itself before the model answered.
    AutoRead,
    /// An external agent through `kassiber mcp`.
    Mcp,
    /// A direct caller (tests and harness kinds).
    Direct,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Chat => "chat",
            Surface::AutoRead => "auto_read",
            Surface::Mcp => "mcp",
            Surface::Direct => "direct",
        }
    }
}

/// One failure. The scope fields bind it to its book and session; they are
/// compared, never shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub id: u64,
    pub at: String,
    /// When it was recorded, for the log record's own timestamp.
    pub recorded: std::time::SystemTime,
    pub trace_id: String,
    /// The catalog name (`ui.review.plan`), or `[unknown]` for a name the
    /// catalog does not have.
    pub tool: String,
    pub wire_name: Option<String>,
    pub kind_class: Option<&'static str>,
    pub surface: Surface,
    pub argument_keys: Vec<String>,
    pub code: String,
    pub hint: Option<String>,
    /// Redacted, bounded details (`Null` when there were none).
    pub details: Value,
    pub details_truncated: bool,
    /// Whether the failed result itself showed the model its details (the
    /// executor's id-level code allowlist and size bound, a gate's own
    /// details, or a plan's rows); readback shows details only then.
    pub details_shown: bool,
    /// The tool is offered only to full-access providers; a restricted
    /// reader sees the record without its code, hint or details.
    pub full_access_only: bool,
    /// A plan preview that answered but cannot be applied.
    pub plan_preview: bool,
    pub data_root: String,
    pub workspace_id: String,
    pub profile_id: String,
    /// The daemon request of the chat turn (the `ai.chat` request id), for
    /// the log record only: callers choose it and may reuse it.
    pub request: Option<String>,
    /// The chat turn's internal identity ([`STATE_CHAT_TURN`]).
    pub turn: Option<String>,
    /// The saved chat session, once it has an id.
    pub session: Option<String>,
}

impl Failure {
    /// Whether the record belongs to this book.
    pub fn in_book(&self, data_root: &str, workspace_id: &str, profile_id: &str) -> bool {
        !self.workspace_id.is_empty()
            && !self.profile_id.is_empty()
            && self.data_root == data_root
            && self.workspace_id == workspace_id
            && self.profile_id == profile_id
    }

    /// A short pseudonym of the book, for log records.
    pub fn book_ref(&self) -> String {
        format!(
            "book#{:08x}",
            fnv64(&[&self.data_root, &self.workspace_id, &self.profile_id]) as u32
        )
    }
}

#[derive(Default)]
struct Store {
    records: VecDeque<Failure>,
    next_id: u64,
}

fn store() -> MutexGuard<'static, Store> {
    static STORE: Mutex<Store> = Mutex::new(Store {
        records: VecDeque::new(),
        next_id: 0,
    });
    STORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 64-bit FNV-1a over the parts, each followed by a NUL.
fn fnv64(parts: &[&str]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.bytes().chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// The trace id of one record: unique in the process (the record's id is
/// part of it, so two failed calls that share a provider call id never share
/// a trace) and reproducible for the same sequence of calls. Neither the
/// provider's call id nor a caller's request id goes into it.
fn trace_id(turn: Option<&str>, id: u64) -> String {
    format!("tr-{:016x}", fnv64(&[turn.unwrap_or(""), &id.to_string()]))
}

fn text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Str(text)) => Some(kassiber_envelope::py_str(&Value::Str(text.clone())))
            .filter(|text| !text.is_empty()),
        _ => None,
    }
}

fn bounded(text: &str, max: usize) -> String {
    let text = redact_secret_text(text);
    if text.chars().count() <= max {
        return text;
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

/// Whether a text is an identifier: ASCII letters, digits and `_`, `-`,
/// within `max` bytes.
fn identifier(text: &str, max: usize, extra: &[u8]) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || extra.contains(&b))
}

/// A key as it may appear in a record: identifier-shaped keys the secret
/// floor leaves alone pass; anything else (a model-invented key can be
/// arbitrary text, or a credential) is withheld.
fn safe_key(key: &Key) -> String {
    let Key::Str(key) = key else {
        return "[key]".into();
    };
    let key = kassiber_envelope::py_str(&Value::Str(key.clone()));
    if identifier(&key, 64, b"") && redact_secret_text(&key) == key {
        key
    } else {
        "[key]".into()
    }
}

/// The key paths of the arguments, never their values: `operations[].op`.
/// The walk is bounded: it stops at [`MAX_ARGUMENT_KEYS`] paths or after
/// [`MAX_KEY_NODES`] nodes, whichever comes first.
pub fn argument_keys(arguments: &Value) -> Vec<String> {
    struct Walk {
        out: Vec<String>,
        seen: HashSet<String>,
        nodes: usize,
    }
    impl Walk {
        fn full(&self) -> bool {
            self.out.len() >= MAX_ARGUMENT_KEYS || self.nodes >= MAX_KEY_NODES
        }
        fn walk(&mut self, value: &Value, prefix: &str, depth: usize) {
            if depth >= MAX_KEY_DEPTH {
                return;
            }
            match value {
                Value::Dict(pairs) => {
                    for (key, item) in pairs {
                        if self.full() {
                            return;
                        }
                        self.nodes += 1;
                        let path = if prefix.is_empty() {
                            safe_key(key)
                        } else {
                            format!("{prefix}.{}", safe_key(key))
                        };
                        if self.seen.insert(path.clone()) {
                            self.out.push(path.clone());
                        }
                        self.walk(item, &path, depth + 1);
                    }
                }
                Value::List(items) => {
                    let path = format!("{prefix}[]");
                    for item in items {
                        if self.full() {
                            return;
                        }
                        self.nodes += 1;
                        self.walk(item, &path, depth);
                    }
                }
                _ => {}
            }
        }
    }
    let mut walk = Walk {
        out: Vec::new(),
        seen: HashSet::new(),
        nodes: 0,
    };
    walk.walk(arguments, "", 0);
    walk.out
}

/// The string values of the arguments (bounded like the key walk), which a
/// record's details must not repeat.
fn argument_values(arguments: &Value) -> HashSet<String> {
    fn walk(value: &Value, out: &mut HashSet<String>, nodes: &mut usize) {
        if *nodes >= MAX_KEY_NODES {
            return;
        }
        *nodes += 1;
        match value {
            Value::Str(text) => {
                out.insert(kassiber_envelope::py_str(&Value::Str(text.clone())));
            }
            Value::List(items) => items.iter().for_each(|item| walk(item, out, nodes)),
            Value::Dict(pairs) => pairs.iter().for_each(|(_, item)| walk(item, out, nodes)),
            _ => {}
        }
    }
    let mut out = HashSet::new();
    walk(arguments, &mut out, &mut 0);
    out
}

/// The detail keys a record may keep: codes, rules, states and ids, and
/// `*_msat` / `*_count` numbers. Everything else (echoed argument values,
/// labels, references, another book's ids, free text) is dropped.
const DETAIL_KEYS: [&str; 35] = [
    "blocker_code",
    "blocker_codes",
    "case_id",
    "case_ids",
    "code",
    "compiler_details",
    "compiler_rule",
    "component_id",
    "current_input_version",
    "drift_kind",
    "evidence_status",
    "expected_input_version",
    "gap_id",
    "issue_id",
    "issue_ids",
    "issue_type",
    // An activation refusal's per-issue codes (a custody compiler rule).
    "issues",
    "kind",
    "missing",
    "newly_quarantined",
    "pair_id",
    "projection_code",
    "quarantine_count_after",
    "quarantine_count_before",
    "reason",
    "required",
    "rule",
    "sample_truncated",
    "state",
    "status",
    "still_quarantined",
    "transaction_id",
    "transaction_ids",
    "type",
    "validation_reasons",
];

/// The id-level part of a detail value: numbers, booleans and identifier
/// strings, in lists and in mappings of allowed keys, at most three levels.
/// A string the caller itself supplied (`echoes`) is dropped: an error that
/// repeats a rejected id or reference would otherwise carry an argument
/// value into the record.
fn id_level(value: &Value, depth: usize, echoes: &HashSet<String>) -> Option<Value> {
    if depth > 3 {
        return None;
    }
    match value {
        Value::Null | Value::Bool(_) | Value::Int(_) => Some(value.clone()),
        Value::Str(text) => {
            let text = kassiber_envelope::py_str(&Value::Str(text.clone()));
            (identifier(&text, 96, b".:") && !echoes.contains(&text)).then(|| s(text))
        }
        Value::List(items) => Some(Value::List(
            items
                .iter()
                .filter_map(|item| id_level(item, depth + 1, echoes))
                .take(MAX_DETAIL_ITEMS)
                .collect(),
        )),
        Value::Dict(pairs) => Some(Value::Dict(
            pairs
                .iter()
                .filter_map(|(key, item)| {
                    let Key::Str(name) = key else { return None };
                    let name = kassiber_envelope::py_str(&Value::Str(name.clone()));
                    let numeric = name.ends_with("_msat") || name.ends_with("_count");
                    if numeric {
                        return matches!(item, Value::Int(_)).then(|| (key.clone(), item.clone()));
                    }
                    if !DETAIL_KEYS.contains(&name.as_str()) {
                        return None;
                    }
                    Some((key.clone(), id_level(item, depth + 1, echoes)?))
                })
                .collect(),
        )),
        _ => None,
    }
}

/// Details as they may be stored: only their id-level fields
/// ([`DETAIL_KEYS`]), through the assistant's result redaction and the
/// secret floor, then the size bound.
fn safe_details(details: Option<&Value>, echoes: &HashSet<String>) -> (Value, bool) {
    let Some(details @ Value::Dict(_)) = details else {
        return (Value::Null, false);
    };
    let Some(kept @ Value::Dict(_)) =
        id_level(&kassiber_envelope::json_ready(details.clone()), 0, echoes)
    else {
        return (Value::Null, false);
    };
    if matches!(&kept, Value::Dict(pairs) if pairs.is_empty()) {
        return (Value::Null, false);
    }
    let safe = redact_secret_value(&redact_ai_tool_result(&kept));
    let encoded = compact(&safe);
    if encoded.chars().count() > MAX_DETAILS_CHARS {
        return (Value::Null, true);
    }
    (safe, false)
}

pub(crate) fn compact(value: &Value) -> String {
    kassiber_pyjson::dumps(
        value,
        &kassiber_pyjson::Options::new().sort_keys(true).compact(),
    )
    .unwrap_or_default()
}

/// What a call failed with, as the executors see it.
pub enum Outcome<'a> {
    /// The tool raised: code, hint and details come from the error.
    Error(&'a ToolError),
    /// The result was a refusal (`ok: false`) from a gate.
    Denied(&'a Value),
    /// A plan preview answered, but cannot be applied.
    Plan(&'a Value),
}

/// Rows a plan's after-effects may list before the record stops naming them.
const MAX_PLAN_ROWS: usize = 20;

fn quarantined(effects: Option<&Value>) -> Vec<(String, String)> {
    match effects.and_then(|effects| get(effects, "quarantines")) {
        Some(Value::List(rows)) => rows
            .iter()
            .filter_map(|row| {
                Some((
                    text(get(row, "transaction_id"))?,
                    text(get(row, "reason")).unwrap_or_default(),
                ))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The transactions a batch of review operations names, at any depth.
fn named_transactions(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Dict(pairs) => {
            for (key, item) in pairs {
                let Key::Str(key) = key else { continue };
                // Component legs name their anchor as `transaction`.
                if [
                    "transaction",
                    "transaction_id",
                    "in_transaction_id",
                    "out_transaction_id",
                ]
                .iter()
                .any(|name| key.is(name))
                {
                    if let Some(id) = text(Some(item)) {
                        out.push(id);
                    }
                } else if key.is("transaction_ids") {
                    if let Value::List(ids) = item {
                        out.extend(ids.iter().filter_map(|id| text(Some(id))));
                    }
                } else {
                    named_transactions(item, out);
                }
            }
        }
        Value::List(items) => items.iter().for_each(|item| named_transactions(item, out)),
        _ => {}
    }
}

/// A `ui.review.plan` preview that answered but would not resolve what it
/// targets: a transaction the operations name is still quarantined after
/// them, or the operations quarantine a row that was not before. The
/// failure's code, hint and details as the store records them.
pub fn plan_failure(entry: &ToolEntry, result: &Value) -> Option<Value> {
    if entry.name != "ui.review.plan" || get(result, "ok") != Some(&Value::Bool(true)) {
        return None;
    }
    let artifact = get(result, "envelope").and_then(|envelope| get(envelope, "data"))?;
    let before = quarantined(get(artifact, "before"));
    let after = quarantined(get(artifact, "after"));
    // The effects list at most 100 rows (`quarantine_count` counts them all).
    // A row missing from a cut before-list may still have been held, so rows
    // are named as new only when the before-list is complete; a target held
    // only after the plan is new, not still held.
    let complete = |effects: Option<&Value>, listed: usize| matches!(effects.and_then(|e| get(e, "quarantine_count")), Some(Value::Int(n)) if *n == listed.into());
    let before_whole = complete(get(artifact, "before"), before.len());
    let whole = before_whole && complete(get(artifact, "after"), after.len());
    let held_before = |id: &String| before.iter().any(|(was, _)| was == id);
    let mut named = Vec::new();
    named_transactions(get(artifact, "operations")?, &mut named);
    let still: Vec<&(String, String)> = after
        .iter()
        .filter(|(id, _)| named.contains(id) && (held_before(id) || !before_whole))
        .collect();
    let new: Vec<&(String, String)> = if before_whole {
        after.iter().filter(|(id, _)| !held_before(id)).collect()
    } else {
        Vec::new()
    };
    if still.is_empty() && new.is_empty() {
        return None;
    }
    let rows = |rows: &[&(String, String)]| {
        Value::List(
            rows.iter()
                .take(MAX_PLAN_ROWS)
                .map(|(id, reason)| {
                    dict([
                        ("transaction_id", s(id.as_str())),
                        ("reason", s(reason.as_str())),
                    ])
                })
                .collect(),
        )
    };
    let count = |effects: Option<&Value>| {
        effects
            .and_then(|effects| get(effects, "quarantine_count"))
            .cloned()
            .unwrap_or(Value::Null)
    };
    Some(dict([
        (
            "code",
            s(if still.is_empty() {
                "plan_quarantines_new_rows"
            } else {
                "plan_leaves_targets_quarantined"
            }),
        ),
        (
            "hint",
            s(if still.is_empty() {
                "The plan itself would quarantine these rows (see its after-effects); they are not held now. Change the operations rather than resolving the rows."
            } else {
                "The reason after the plan is what still blocks the row. Read ui_journals_quarantine_explain for a target before planning again."
            }),
        ),
        (
            "details",
            dict([
                ("still_quarantined", rows(&still)),
                ("newly_quarantined", rows(&new)),
                ("quarantine_count_before", count(get(artifact, "before"))),
                ("quarantine_count_after", count(get(artifact, "after"))),
                ("sample_truncated", Value::Bool(!whole)),
            ]),
        ),
    ]))
}

/// The scope and correlation the runtime state carries.
struct Scope {
    workspace_id: String,
    profile_id: String,
    request: Option<String>,
    turn: Option<String>,
    session: Option<String>,
}

fn scope(state: &Value) -> Scope {
    Scope {
        workspace_id: text(get(state, "scope_workspace_id")).unwrap_or_default(),
        profile_id: text(get(state, "scope_profile_id")).unwrap_or_default(),
        request: text(get(state, STATE_CHAT_REQUEST)),
        turn: text(get(state, STATE_CHAT_TURN)),
        session: text(get(state, STATE_CHAT_SESSION)),
    }
}

/// The surface a call ran on, from its runtime state.
pub fn surface_of(state: &Value, planned_auto_read: bool) -> Surface {
    if matches!(get(state, "provider_kind"), Some(Value::Str(kind)) if kind.is("mcp")) {
        Surface::Mcp
    } else if planned_auto_read {
        Surface::AutoRead
    } else if get(state, STATE_CHAT_TURN).is_some() {
        Surface::Chat
    } else {
        Surface::Direct
    }
}

/// Codes that are a user's decision rather than a failure.
const NOT_FAILURES: [&str; 4] = [
    "user_denied",
    "consent_timeout",
    "cancelled",
    "ai_cancelled",
];

/// Records one failed call; returns its trace id.
pub fn record(
    entry: Option<&ToolEntry>,
    arguments: &Value,
    data_root: &str,
    state: &Value,
    surface: Surface,
    outcome: Outcome<'_>,
) -> Option<String> {
    let shown = |error: &kassiber_envelope::AppError| -> bool {
        // As `executor::tool_result_from_app_error` decides it.
        let code = if error.code.is_empty() {
            "tool_error"
        } else {
            error.code.as_str()
        };
        let Some(Value::Dict(pairs)) = error.details.as_ref() else {
            return false;
        };
        let kept: Vec<(Key, Value)> = pairs
            .iter()
            .filter(|(key, _)| *key != Key::from("remediation"))
            .cloned()
            .collect();
        crate::executor::ERROR_DETAIL_CODES.contains(&code)
            && !kept.is_empty()
            && compact(&redact_ai_tool_result(&kassiber_envelope::json_ready(
                Value::Dict(kept),
            )))
            .chars()
            .count()
                <= crate::executor::ERROR_DETAILS_MAX_CHARS
    };
    let details_shown = match &outcome {
        Outcome::Error(ToolError::App(error)) => shown(error),
        Outcome::Error(_) => false,
        Outcome::Denied(result) => get(result, "details").is_some(),
        Outcome::Plan(_) => true,
    };
    let full_access_only = entry.is_some_and(|entry| {
        crate::select::on_device_only(entry.provider_name())
            || entry.daemon_kind.as_deref().is_some_and(|kind| {
                crate::executor::LOCAL_CUSTODY_READ_KINDS.contains(&kind)
                    || crate::mutate::CUSTODY_GAP_MUTATING_KINDS.contains(&kind)
            })
    });
    let (code, hint, details, plan_preview) = match outcome {
        Outcome::Error(ToolError::App(error)) => (
            if error.code.is_empty() {
                "tool_error".to_owned()
            } else {
                error.code.clone()
            },
            error.hint.as_deref().map(str::to_owned),
            error.details.clone(),
            false,
        ),
        Outcome::Error(ToolError::Busy) => ("database_busy".to_owned(), None, None, false),
        Outcome::Error(ToolError::Unexpected) => ("tool_error".to_owned(), None, None, false),
        Outcome::Denied(result) => (
            text(get(result, "reason")).unwrap_or_else(|| "tool_error".to_owned()),
            text(get(result, "hint")),
            get(result, "details").cloned(),
            false,
        ),
        Outcome::Plan(failure) => (
            text(get(failure, "code")).unwrap_or_else(|| "plan_not_applicable".to_owned()),
            text(get(failure, "hint")),
            get(failure, "details").cloned(),
            true,
        ),
    };
    if NOT_FAILURES.contains(&code.as_str()) {
        return None;
    }
    let scope = scope(state);
    // An error's details must not repeat what the caller sent; a plan's rows
    // come from the book's own after-effects.
    let echoes = if plan_preview {
        HashSet::new()
    } else {
        argument_values(arguments)
    };
    let (details, details_truncated) = safe_details(details.as_ref(), &echoes);
    // Everything that walks the input runs before the process-wide lock.
    let argument_keys = argument_keys(arguments);
    let at = crate::clock::now_iso();
    let recorded = std::time::SystemTime::now();
    let mut store = store();
    store.next_id += 1;
    let id = store.next_id;
    let trace = trace_id(scope.turn.as_deref(), id);
    let failure = Failure {
        id,
        at,
        recorded,
        trace_id: trace.clone(),
        tool: entry.map_or_else(|| "[unknown]".to_owned(), |entry| entry.name.clone()),
        wire_name: entry.map(|entry| entry.provider_name().to_owned()),
        kind_class: entry.map(|entry| entry.kind_class.as_str()),
        surface,
        argument_keys,
        code: bounded(&code, 80),
        hint: hint.map(|hint| bounded(&hint, MAX_HINT_CHARS)),
        details,
        details_truncated,
        details_shown,
        full_access_only,
        plan_preview,
        data_root: data_root.to_owned(),
        workspace_id: scope.workspace_id,
        profile_id: scope.profile_id,
        // A caller-chosen request id passes the secret floor like any text.
        request: scope.request.map(|request| bounded(&request, 128)),
        turn: scope.turn,
        session: scope.session,
    };
    store.records.push_back(failure);
    while store.records.len() > MAX_RECORDS {
        store.records.pop_front();
    }
    Some(trace)
}

/// Records newer than `after_id`, oldest first, and the last id issued.
pub fn after(after_id: u64) -> (Vec<Failure>, u64) {
    let store = store();
    (
        store
            .records
            .iter()
            .filter(|record| record.id > after_id)
            .cloned()
            .collect(),
        store.next_id,
    )
}

/// The last id issued so far.
pub fn last_id() -> u64 {
    store().next_id
}

/// A new chat gets its session id at the end of its first turn: that turn's
/// records join the session.
pub fn bind_session(turn: &str, session: &str) {
    for record in store().records.iter_mut() {
        if record.turn.as_deref() == Some(turn) && record.session.is_none() {
            record.session = Some(session.to_owned());
        }
    }
}

/// Which records a reader may see besides its book: its own chat session
/// (or turn), its own MCP server, or, for a direct caller, other direct
/// calls.
#[derive(Clone, Debug, PartialEq)]
pub enum Viewer {
    Chat {
        turn: Option<String>,
        session: Option<String>,
    },
    Mcp,
    Direct,
}

impl Viewer {
    pub fn from_state(state: &Value) -> Viewer {
        let Scope { turn, session, .. } = scope(state);
        match surface_of(state, false) {
            Surface::Mcp => Viewer::Mcp,
            Surface::Chat | Surface::AutoRead => Viewer::Chat { turn, session },
            Surface::Direct => Viewer::Direct,
        }
    }

    fn sees(&self, record: &Failure) -> bool {
        match self {
            Viewer::Chat { turn, session } => {
                matches!(record.surface, Surface::Chat | Surface::AutoRead)
                    && ((session.is_some() && record.session == *session)
                        || (turn.is_some() && record.turn == *turn))
            }
            Viewer::Mcp => record.surface == Surface::Mcp,
            Viewer::Direct => record.surface == Surface::Direct,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Viewer::Chat {
                session: Some(_), ..
            } => "chat_session",
            Viewer::Chat { .. } => "chat_turn",
            Viewer::Mcp => "mcp_server",
            Viewer::Direct => "direct",
        }
    }
}

/// This book's records the viewer may see, newest first.
pub fn visible(
    data_root: &str,
    workspace_id: &str,
    profile_id: &str,
    viewer: &Viewer,
) -> Vec<Failure> {
    store()
        .records
        .iter()
        .rev()
        .filter(|record| record.in_book(data_root, workspace_id, profile_id))
        .filter(|record| viewer.sees(record))
        .cloned()
        .collect()
}

/// The read tool over this store.
pub const RECENT_FAILURES_TOOL: &str = "ui.diagnostics.recent_failures";
const DEFAULT_RECENT: usize = 10;

/// `ui.diagnostics.recent_failures`: this reader's records for the open
/// book, newest first. The scope comes from the turn the call runs in (the
/// frozen book, its chat turn and session, or the MCP server), never from
/// the model's arguments; the open book is checked against it first.
pub(crate) fn read_recent(
    arguments: &Value,
    runtime: &mut crate::executor::Runtime<'_>,
    host: &mut dyn crate::executor::ReadHost,
) -> Result<Value, ToolError> {
    let data_root = runtime.data_root.to_owned();
    let state = &*runtime.state;
    // The book is checked once: the turn's frozen scope after the check
    // passes, or (for a caller without one) the single context read.
    let scope = host.on_request_loop(&mut |book| {
        crate::executor::assert_scope(book, &data_root, state)?;
        let (workspace, profile) = match (
            get(state, "scope_workspace_id"),
            get(state, "scope_profile_id"),
        ) {
            (Some(workspace), Some(profile)) => (workspace.clone(), profile.clone()),
            _ => book.context()?,
        };
        Ok(Value::List(vec![workspace, profile]))
    })?;
    let (workspace_id, profile_id) = match &scope {
        Value::List(ids) if ids.len() == 2 => (text(Some(&ids[0])), text(Some(&ids[1]))),
        _ => (None, None),
    };
    let viewer = Viewer::from_state(state);
    // A given filter, even an empty one, filters; only an omitted one does
    // not.
    let filter = |key: &str| match get(arguments, key) {
        Some(Value::Str(value)) => Some(kassiber_envelope::py_str(&Value::Str(value.clone()))),
        _ => None,
    };
    let wanted_tool = filter("tool");
    let wanted_trace = filter("trace_id");
    let limit = match get(arguments, "limit") {
        Some(Value::Int(limit)) => usize::try_from(limit.clone()).unwrap_or(DEFAULT_RECENT),
        _ => DEFAULT_RECENT,
    };
    let records: Vec<Failure> = match (workspace_id, profile_id) {
        (Some(workspace_id), Some(profile_id)) => {
            visible(&data_root, &workspace_id, &profile_id, &viewer)
        }
        // No open book: nothing is anyone's.
        _ => Vec::new(),
    };
    let matching: Vec<&Failure> = records
        .iter()
        .filter(|record| {
            wanted_tool.as_deref().is_none_or(|tool| {
                let wanted = public_tool_name(tool);
                !wanted.is_empty()
                    && (public_tool_name(&record.tool) == wanted
                        || record
                            .wire_name
                            .as_deref()
                            .is_some_and(|wire| public_tool_name(wire) == wanted))
            })
        })
        .filter(|record| {
            wanted_trace
                .as_deref()
                .is_none_or(|trace| record.trace_id == trace)
        })
        .collect();
    let full_access = crate::executor::full_access(state);
    let shown: Vec<Value> = matching
        .iter()
        .take(limit)
        .map(|r| for_ai(r, full_access))
        .collect();
    let payload = dict([
        ("scope", s(viewer.as_str())),
        ("count", Value::Int(shown.len().into())),
        ("omitted", Value::Int((matching.len() - shown.len()).into())),
        ("failures", Value::List(shown)),
        (
            "note",
            s("In-memory records of this app session only; they end when Kassiber closes."),
        ),
    ]);
    Ok(redact_ai_tool_result(&dict([
        ("ok", Value::Bool(true)),
        (
            "envelope",
            kassiber_envelope::success(RECENT_FAILURES_TOOL, payload),
        ),
    ])))
}

/// A tool name in every spelling a caller may use (`ui.journals.quarantine`,
/// `ui_journals_quarantine`, MCP's `journals_quarantine`), reduced to one.
/// MCP names its tools with this function too.
pub fn public_tool_name(name: &str) -> String {
    let name = name.replace('.', "_");
    name.strip_prefix("ui_").map_or(name.clone(), str::to_owned)
}

/// The assistant's view of one record, for a reader with or without full
/// access. Details are shown only where the failed result itself showed
/// them to the model. A record of a full-access-only tool shows a
/// restricted reader no code, hint or details.
pub fn for_ai(record: &Failure, full_access: bool) -> Value {
    let restricted = record.full_access_only && !full_access;
    let mut row = vec![
        ("trace_id", s(record.trace_id.as_str())),
        ("at", s(record.at.as_str())),
        (
            "tool",
            s(record.wire_name.as_deref().unwrap_or(record.tool.as_str())),
        ),
        ("surface", s(record.surface.as_str())),
        (
            "argument_keys",
            Value::List(record.argument_keys.iter().map(|k| s(k.as_str())).collect()),
        ),
        (
            "code",
            s(if restricted {
                "[withheld]"
            } else {
                record.code.as_str()
            }),
        ),
        (
            "hint",
            match &record.hint {
                Some(hint) if !restricted => s(hint.as_str()),
                _ => Value::Null,
            },
        ),
        ("plan_preview", Value::Bool(record.plan_preview)),
    ];
    if restricted {
        row.push(("access_withheld", Value::Bool(true)));
    } else if record.details_shown {
        row.push(("details", record.details.clone()));
        if record.details_truncated {
            row.push(("details_truncated", Value::Bool(true)));
        }
    } else if record.details != Value::Null || record.details_truncated {
        row.push(("details_withheld", Value::Bool(true)));
    }
    dict(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_keys_never_carry_values() {
        let arguments = kassiber_pytext::loads(
            r#"{"operations": [{"op": "pair", "case_id": "c-1", "fields": {"btc": "0.1"}}],
                "expected_input_version": 7, "bogus key!": "Pw9Leak"}"#,
        )
        .unwrap();
        let keys = argument_keys(&arguments);
        assert_eq!(
            keys,
            [
                "operations",
                "operations[].op",
                "operations[].case_id",
                "operations[].fields",
                "operations[].fields.btc",
                "expected_input_version",
                "[key]"
            ]
        );
        let joined = keys.join(" ");
        assert!(!joined.contains("Pw9Leak") && !joined.contains("c-1") && !joined.contains("0.1"));
    }

    fn state(workspace: &str, profile: &str, turn: Option<&str>, session: Option<&str>) -> Value {
        let mut state = dict([
            ("scope_workspace_id", s(workspace)),
            ("scope_profile_id", s(profile)),
            // Callers choose and may reuse request ids; they decide nothing.
            (STATE_CHAT_REQUEST, s("reused-request")),
        ]);
        if let Some(turn) = turn {
            kassiber_envelope::set(&mut state, STATE_CHAT_TURN, s(turn));
        }
        if let Some(session) = session {
            kassiber_envelope::set(&mut state, STATE_CHAT_SESSION, s(session));
        }
        state
    }

    fn fail(root: &str, state: &Value, _call: &str) -> String {
        let entry = crate::catalog::get_tool("ui.review.plan");
        let error = ToolError::App(
            kassiber_envelope::AppError::new("custody_quantity_unresolved", "m")
                .with_hint("h")
                .with_details(dict([("compiler_rule", s("allocation_required"))])),
        );
        record(
            entry,
            &dict([("operations", Value::List(vec![]))]),
            root,
            state,
            surface_of(state, false),
            Outcome::Error(&error),
        )
        .unwrap()
    }

    fn traces(root: &str, viewer: &Viewer) -> Vec<String> {
        visible(root, "w", "p", viewer)
            .into_iter()
            .map(|f| f.trace_id)
            .collect()
    }

    #[test]
    fn cancellation_during_dispatch_leaves_no_diagnostic() {
        let state = state("w", "p", Some("queued"), Some("chat"));
        for code in ["cancelled", "ai_cancelled"] {
            let error = ToolError::App(kassiber_envelope::AppError::new(code, "stopped"));
            assert!(record(
                crate::catalog::get_tool("ui.review.plan"),
                &Value::Null,
                "/tmp/cancelled-dispatch",
                &state,
                Surface::Chat,
                Outcome::Error(&error),
            )
            .is_none());
        }
    }

    #[test]
    fn readers_see_only_their_book_and_their_session() {
        let root = "/tmp/failures-scope-test";
        let mine = state("w", "p", Some("turn-a1"), Some("s1"));
        let a = fail(root, &mine, "c1");
        // The same session's next turn, another session (same request id),
        // another book, and another data root with the same ids.
        let b = fail(root, &state("w", "p", Some("turn-a2"), Some("s1")), "c2");
        fail(root, &state("w", "p", Some("turn-a3"), Some("s2")), "c3");
        fail(root, &state("w", "q", Some("turn-a4"), Some("s1")), "c4");
        fail("/tmp/failures-other-root", &mine, "c5");
        let viewer = Viewer::from_state(&mine);
        assert_eq!(traces(root, &viewer), [b, a.clone()]);
        // An unsaved earlier turn that reused the request id is not claimed
        // when a later turn's session is bound.
        let earlier = fail(root, &state("w", "p", Some("turn-a5"), None), "c6");
        // A first turn without a session yet sees only itself until its
        // session is bound.
        let fresh = state("w", "p", Some("turn-a9"), None);
        let own = fail(root, &fresh, "c9");
        assert_eq!(
            traces(root, &Viewer::from_state(&fresh)),
            std::slice::from_ref(&own)
        );
        bind_session("turn-a9", "s1");
        let seen = traces(root, &viewer);
        assert_eq!(seen.first(), Some(&own));
        assert!(!seen.contains(&earlier), "{seen:?}");
        // A turn without a request id is still a chat turn, never `direct`.
        let anonymous = state("w", "p", Some("turn-a10"), None);
        assert_eq!(surface_of(&anonymous, false), Surface::Chat);
        // An MCP reader sees no chat records, a chat reader no MCP ones.
        let mcp = {
            let mut state = state("w", "p", None, None);
            kassiber_envelope::set(&mut state, "provider_kind", s("mcp"));
            state
        };
        assert!(visible(root, "w", "p", &Viewer::from_state(&mcp)).is_empty());
        let m = fail(root, &mcp, "c10");
        assert_eq!(
            traces(root, &Viewer::from_state(&mcp)),
            std::slice::from_ref(&m)
        );
        assert!(!traces(root, &viewer).contains(&m));
        // Unscoped records never match a book.
        let unscoped = fail(root, &Value::Dict(vec![]), "c11");
        assert!(!visible(root, "", "", &Viewer::Direct)
            .iter()
            .any(|f| f.trace_id == unscoped));
        let record = visible(root, "w", "p", &viewer).pop().unwrap();
        assert_eq!(record.trace_id, a);
        assert_eq!(record.code, "custody_quantity_unresolved");
        assert_eq!(record.hint.as_deref(), Some("h"));
        assert_eq!(record.argument_keys, ["operations"]);
        assert!(compact(&record.details).contains("allocation_required"));
    }

    #[test]
    fn a_plan_that_leaves_its_target_quarantined_is_a_failure() {
        let entry = crate::catalog::get_tool("ui.review.plan").unwrap();
        let plan = |after: &str| {
            kassiber_pytext::loads(&format!(
                r#"{{"ok": true, "envelope": {{"kind": "ui.review.plan", "data": {{
                    "operations": [{{"type": "exclude", "transaction_id": "t1", "reason": "x"}}],
                    "before": {{"quarantine_count": 2, "quarantines": [
                        {{"transaction_id": "t1", "reason": "missing_spot_price"}},
                        {{"transaction_id": "t2", "reason": "custody_basis_barrier"}}]}},
                    "after": {after}}}}}}}"#
            ))
            .unwrap()
        };
        let resolved = plan(
            r#"{"quarantine_count": 1, "quarantines": [{"transaction_id": "t2", "reason": "custody_basis_barrier"}]}"#,
        );
        assert_eq!(plan_failure(entry, &resolved), None);
        let left = plan(
            r#"{"quarantine_count": 1, "quarantines": [{"transaction_id": "t1", "reason": "custody_quantity_unresolved"}]}"#,
        );
        let failure = plan_failure(entry, &left).unwrap();
        assert_eq!(
            get(&failure, "code"),
            Some(&s("plan_leaves_targets_quarantined"))
        );
        assert!(compact(&failure).contains("custody_quantity_unresolved"));
        let new = plan(
            r#"{"quarantine_count": 2, "quarantines": [{"transaction_id": "t2", "reason": "custody_basis_barrier"}, {"transaction_id": "t3", "reason": "insufficient_lots"}]}"#,
        );
        assert_eq!(
            get(&plan_failure(entry, &new).unwrap(), "code"),
            Some(&s("plan_quarantines_new_rows"))
        );
        let other = crate::catalog::get_tool("ui.review.cases").unwrap();
        assert_eq!(plan_failure(other, &left), None);
    }

    fn record_with(root: &str, tool: &str, error: kassiber_envelope::AppError) -> Failure {
        let turn = state("w", "p", Some("turn-r1"), None);
        let trace = record(
            crate::catalog::get_tool(tool),
            &Value::Dict(vec![]),
            root,
            &turn,
            Surface::Chat,
            Outcome::Error(&ToolError::App(error)),
        )
        .unwrap();
        visible(root, "w", "p", &Viewer::from_state(&turn))
            .into_iter()
            .find(|f| f.trace_id == trace)
            .unwrap()
    }

    #[test]
    fn readback_shows_details_only_where_the_result_did() {
        let root = "/tmp/failures-readback-test";
        let with = |code: &str| {
            kassiber_envelope::AppError::new(code, "m")
                .with_details(dict([("component_id", s("cmp-9"))]))
        };
        let hidden = for_ai(
            &record_with(root, "ui.review.plan", with("custody_quantity_unresolved")),
            true,
        );
        assert_eq!(get(&hidden, "details"), None);
        assert_eq!(get(&hidden, "details_withheld"), Some(&Value::Bool(true)));
        let shown = for_ai(
            &record_with(root, "ui.review.plan", with("custody_component_incomplete")),
            true,
        );
        assert!(compact(&shown).contains("cmp-9"), "{shown:?}");
        // An allowlisted code whose details were too large for the result
        // showed only `details_truncated`; readback shows no more.
        let oversized =
            kassiber_envelope::AppError::new("custody_component_incomplete", "m").with_details(
                dict([("component_id", s("cmp-9")), ("blob", s("x ".repeat(7000)))]),
            );
        let cut = for_ai(&record_with(root, "ui.review.plan", oversized), true);
        assert_eq!(get(&cut, "details"), None, "{cut:?}");
        // A full-access-only tool's record shows a restricted reader nothing
        // beyond its trace and tool.
        let gap = kassiber_envelope::AppError::new("custody_gap_return_exceeds_principal", "m")
            .with_hint("the return exceeds the principal");
        let record = record_with(root, "ui.custody.review.apply", gap);
        let restricted = for_ai(&record, false);
        let text = compact(&restricted);
        assert!(
            !text.contains("exceeds") && text.contains("[withheld]"),
            "{text}"
        );
        assert!(compact(&for_ai(&record, true)).contains("exceeds"));
    }

    #[test]
    fn a_tool_filter_accepts_every_public_spelling() {
        for name in [
            "ui.journals.quarantine",
            "ui_journals_quarantine",
            "journals_quarantine",
        ] {
            assert_eq!(public_tool_name(name), "journals_quarantine", "{name}");
        }
        // The core profile offers the read.
        assert!(crate::select::core_profile_names().contains(&RECENT_FAILURES_TOOL));
    }

    #[test]
    fn every_record_gets_its_own_trace() {
        let root = "/tmp/failures-trace-test";
        // A provider that omits call ids restarts at `call_0` each round.
        let turn = state("w", "p", Some("turn-t1"), None);
        let first = fail(root, &turn, "call_0");
        let second = fail(root, &turn, "call_0");
        assert_ne!(first, second);
        assert!(first.starts_with("tr-") && first.len() == 19, "{first}");
    }

    #[test]
    fn credential_shaped_and_free_text_keys_are_withheld() {
        // Assembled at run time so the source holds no token-shaped literal.
        let token = format!("xo{}-123456789012-abcdefghijklmnop", "xb");
        let token = token.as_str();
        assert_ne!(
            redact_secret_text(token),
            token,
            "the floor knows this shape"
        );
        let arguments = dict([(token, s("v")), ("limit", Value::Int(1.into()))]);
        assert_eq!(argument_keys(&arguments), ["[key]", "limit"]);
        // A wide call stops at the bound instead of walking everything.
        let wide = Value::Dict(
            (0..10_000)
                .map(|n| (Key::from(format!("k{n}").as_str()), Value::Int(n.into())))
                .collect(),
        );
        assert_eq!(argument_keys(&wide).len(), MAX_ARGUMENT_KEYS);
    }

    #[test]
    fn details_pass_the_secret_floor_and_the_bound() {
        let details = kassiber_pytext::loads(
            &r#"{"rule": "fee_exceeds_principal", "unresolved_msat": 63968000,
                "api_key": "synthetic-secret", "note": "xprv9s21ZrQH143K3GJpoapnV8SFfukcVBSfeCficPSGfubmSFDxo1kuHnLisriDvSnRRuL2Qrg5ggqHKNVpxR86QEC8w35uxmGoggxtQTPvfUu",
                "component_id": "xo{}-123456789012-abcdefghijklmnop",
                "remediation": {"tool": "x"}}"#
                .replace("{}", "xb"),
        )
        .unwrap();
        let (safe, truncated) = safe_details(Some(&details), &HashSet::new());
        let text = compact(&safe);
        assert!(!truncated);
        assert!(
            text.contains("fee_exceeds_principal") && text.contains("63968000"),
            "{text}"
        );
        assert!(
            !text.contains("synthetic-secret")
                && !text.contains("xprv9s21")
                && !text.contains("abcdefghijklmnop"),
            "{text}"
        );
        assert!(!text.contains("remediation"), "{text}");
        let big = Value::Dict(
            (0..1000)
                .map(|n| {
                    (
                        Key::from(format!("part{n}_msat").as_str()),
                        Value::Int(n.into()),
                    )
                })
                .collect(),
        );
        assert_eq!(
            safe_details(Some(&big), &HashSet::new()),
            (Value::Null, true)
        );
    }

    #[test]
    fn details_keep_only_id_level_fields() {
        // Echoed argument values (a rejected tag, unknown keys, a reference),
        // wallet labels of ambiguous matches and another book's ids are
        // dropped; codes, ids and msat amounts stay.
        let details = kassiber_pytext::loads(
            r#"{"tag": "my private tag text", "unknown": ["what the user typed"],
                "reference": "synthetic-ref-1", "matches": [{"id": "t1", "wallet": "Synthetic Wallet Label"}],
                "expected_workspace_id": "w", "expected_profile_id": "other-book",
                "current_profile_id": "p", "component_id": "cmp-1",
                "compiler_details": {"projection_code": "custody_component_allocation_required", "message": "free text"},
                "transaction_ids": ["t1", "t2"], "unresolved_msat": 63968000, "note_msat": "x"}"#,
        )
        .unwrap();
        let (safe, _) = safe_details(Some(&details), &HashSet::new());
        let text = compact(&safe);
        for absent in [
            "private tag",
            "what the user",
            "synthetic-ref",
            "Synthetic Wallet",
            "other-book",
            "expected_workspace_id",
            "free text",
            "note_msat",
        ] {
            assert!(!text.contains(absent), "{absent}: {text}");
        }
        assert_eq!(
            text,
            r#"{"compiler_details":{"projection_code":"custody_component_allocation_required"},"component_id":"cmp-1","transaction_ids":["t1","t2"],"unresolved_msat":63968000}"#
        );
    }

    #[test]
    fn details_never_repeat_what_the_caller_sent() {
        // A rejected transaction id and a missing component id the caller
        // supplied are dropped; an id the book reported stays.
        let arguments = kassiber_pytext::loads(
            r#"{"operations": [{"type": "accept_coarse_prices", "transaction_ids": ["Synthetic-Label-7"],
                "component_id": "my-private-cmp"}]}"#,
        )
        .unwrap();
        let details = kassiber_pytext::loads(
            r#"{"transaction_ids": ["Synthetic-Label-7", "t-known"], "component_id": "my-private-cmp",
                "issues": [{"code": "allocation_required", "message": "free text"}]}"#,
        )
        .unwrap();
        let (safe, _) = safe_details(Some(&details), &argument_values(&arguments));
        assert_eq!(
            compact(&safe),
            r#"{"issues":[{"code":"allocation_required"}],"transaction_ids":["t-known"]}"#
        );
    }

    #[test]
    fn a_caller_request_id_passes_the_secret_floor() {
        let root = "/tmp/failures-request-floor-test";
        let mut turn = state("w", "p", Some("turn-q1"), None);
        let token = format!("xo{}-123456789012-abcdefghijklmnop", "xb");
        kassiber_envelope::set(&mut turn, STATE_CHAT_REQUEST, s(token.as_str()));
        let trace = fail(root, &turn, "c");
        let record = visible(root, "w", "p", &Viewer::from_state(&turn))
            .into_iter()
            .find(|f| f.trace_id == trace)
            .unwrap();
        assert!(
            !record
                .request
                .as_deref()
                .unwrap_or("")
                .contains("abcdefghijklmnop"),
            "{:?}",
            record.request
        );
    }

    #[test]
    fn a_component_leg_target_and_a_new_target_hold_are_told_apart() {
        let entry = crate::catalog::get_tool("ui.review.plan").unwrap();
        let plan = |operations: &str, before: &str, after: &str| {
            kassiber_pytext::loads(&format!(
                r#"{{"ok": true, "envelope": {{"kind": "ui.review.plan", "data": {{
                    "operations": {operations}, "before": {before}, "after": {after}}}}}}}"#
            ))
            .unwrap()
        };
        // A draft component whose leg names a held row that stays held.
        let leg = plan(
            r#"[{"type": "custody_component", "request": {"components": [{"legs": [{"role": "source", "transaction": "t1"}]}]}}]"#,
            r#"{"quarantine_count": 1, "quarantines": [{"transaction_id": "t1", "reason": "a"}]}"#,
            r#"{"quarantine_count": 1, "quarantines": [{"transaction_id": "t1", "reason": "a"}]}"#,
        );
        assert_eq!(
            get(&plan_failure(entry, &leg).unwrap(), "code"),
            Some(&s("plan_leaves_targets_quarantined"))
        );
        // A target that only the plan would hold is new, not still held.
        let new_target = plan(
            r#"[{"type": "exclude", "transaction_id": "t9", "reason": "x"}]"#,
            r#"{"quarantine_count": 0, "quarantines": []}"#,
            r#"{"quarantine_count": 1, "quarantines": [{"transaction_id": "t9", "reason": "b"}]}"#,
        );
        assert_eq!(
            get(&plan_failure(entry, &new_target).unwrap(), "code"),
            Some(&s("plan_quarantines_new_rows"))
        );
    }

    #[test]
    fn a_cut_effects_list_names_no_new_rows() {
        let entry = crate::catalog::get_tool("ui.review.plan").unwrap();
        // 101 held rows, 100 listed: a hidden row resurfacing is not new.
        let result = kassiber_pytext::loads(
            r#"{"ok": true, "envelope": {"kind": "ui.review.plan", "data": {
                "operations": [{"type": "exclude", "transaction_id": "t1", "reason": "x"}],
                "before": {"quarantine_count": 101, "quarantines": [{"transaction_id": "t1", "reason": "a"}]},
                "after": {"quarantine_count": 100, "quarantines": [{"transaction_id": "hidden", "reason": "b"}]}}}}"#,
        )
        .unwrap();
        assert_eq!(plan_failure(entry, &result), None);
    }
}
