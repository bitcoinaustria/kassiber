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

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

use kassiber_envelope::redaction::{redact_secret_text, redact_secret_value};
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::{Key, PyStr, Value};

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

/// Runtime-state keys the chat loop sets so a failure can name its turn
/// and session. They are internal and never reach the model.
pub const STATE_CHAT_REQUEST: &str = "chat_request_key";
pub const STATE_CHAT_SESSION: &str = "chat_session_id";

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
    /// A plan preview that answered but cannot be applied.
    pub plan_preview: bool,
    pub data_root: String,
    pub workspace_id: String,
    pub profile_id: String,
    /// The daemon request of the chat turn (the `ai.chat` request id).
    pub request: Option<String>,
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

/// The trace id of one call: deterministic for a turn's request and the
/// model's call id, so the chat record, the daemon request and the log
/// record can be matched.
pub fn trace_id(request: Option<&str>, call_id: &str) -> String {
    format!("tr-{:016x}", fnv64(&[request.unwrap_or(""), call_id]))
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

/// A key as it may appear in a record: identifier-shaped keys pass, anything
/// else (a model-invented key can be arbitrary text) is withheld.
fn safe_key(key: &Key) -> String {
    let Key::Str(key) = key else {
        return "[key]".into();
    };
    let key = kassiber_envelope::py_str(&Value::Str(key.clone()));
    if !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        key
    } else {
        "[key]".into()
    }
}

/// The key paths of the arguments, never their values: `operations[].op`.
pub fn argument_keys(arguments: &Value) -> Vec<String> {
    fn walk(value: &Value, prefix: &str, depth: usize, out: &mut Vec<String>) {
        if depth >= MAX_KEY_DEPTH {
            return;
        }
        match value {
            Value::Dict(pairs) => {
                for (key, item) in pairs {
                    let path = if prefix.is_empty() {
                        safe_key(key)
                    } else {
                        format!("{prefix}.{}", safe_key(key))
                    };
                    if !out.contains(&path) {
                        out.push(path.clone());
                    }
                    walk(item, &path, depth + 1, out);
                }
            }
            Value::List(items) => {
                let path = format!("{prefix}[]");
                for item in items {
                    walk(item, &path, depth, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(arguments, "", 0, &mut out);
    out.truncate(MAX_ARGUMENT_KEYS);
    out
}

/// Details as they may be stored: the assistant's result redaction, the
/// secret floor, then the size bound.
fn safe_details(details: Option<&Value>) -> (Value, bool) {
    let Some(Value::Dict(pairs)) = details else {
        return (Value::Null, false);
    };
    if pairs.is_empty() {
        return (Value::Null, false);
    }
    let kept: Vec<(Key, Value)> = pairs
        .iter()
        .filter(|(key, _)| *key != Key::from("remediation") && *key != Key::from("debug"))
        .cloned()
        .collect();
    let safe = redact_secret_value(&redact_ai_tool_result(&kassiber_envelope::json_ready(
        Value::Dict(kept),
    )));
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
                if ["transaction_id", "in_transaction_id", "out_transaction_id"]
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
    let mut named = Vec::new();
    named_transactions(get(artifact, "operations")?, &mut named);
    let still: Vec<&(String, String)> = after.iter().filter(|(id, _)| named.contains(id)).collect();
    let new: Vec<&(String, String)> = after
        .iter()
        .filter(|(id, _)| !before.iter().any(|(was, _)| was == id))
        .collect();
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
            s("The reason after the plan is what still blocks the row. Read ui_journals_quarantine_explain for a target before planning again."),
        ),
        (
            "details",
            dict([
                ("still_quarantined", rows(&still)),
                ("newly_quarantined", rows(&new)),
                ("quarantine_count_before", count(get(artifact, "before"))),
                ("quarantine_count_after", count(get(artifact, "after"))),
            ]),
        ),
    ]))
}

/// The scope and correlation the runtime state carries.
fn scope(state: &Value) -> (String, String, Option<String>, Option<String>) {
    (
        text(get(state, "scope_workspace_id")).unwrap_or_default(),
        text(get(state, "scope_profile_id")).unwrap_or_default(),
        text(get(state, STATE_CHAT_REQUEST)),
        text(get(state, STATE_CHAT_SESSION)),
    )
}

/// The surface a call ran on, from its runtime state.
pub fn surface_of(state: &Value, planned_auto_read: bool) -> Surface {
    if matches!(get(state, "provider_kind"), Some(Value::Str(kind)) if kind.is("mcp")) {
        Surface::Mcp
    } else if planned_auto_read {
        Surface::AutoRead
    } else if get(state, STATE_CHAT_REQUEST).is_some() {
        Surface::Chat
    } else {
        Surface::Direct
    }
}

/// Codes that are a user's decision rather than a failure.
const NOT_FAILURES: [&str; 3] = ["user_denied", "consent_timeout", "cancelled"];

/// Records one failed call; returns its trace id.
pub fn record(
    entry: Option<&ToolEntry>,
    call_id: &PyStr,
    arguments: &Value,
    data_root: &str,
    state: &Value,
    surface: Surface,
    outcome: Outcome<'_>,
) -> Option<String> {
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
    let (workspace_id, profile_id, request, session) = scope(state);
    let call_id = kassiber_envelope::py_str(&Value::Str(call_id.clone()));
    let trace = trace_id(request.as_deref(), &call_id);
    let (details, details_truncated) = safe_details(details.as_ref());
    let mut store = store();
    store.next_id += 1;
    let failure = Failure {
        id: store.next_id,
        at: crate::clock::now_iso(),
        trace_id: trace.clone(),
        tool: entry.map_or_else(|| "[unknown]".to_owned(), |entry| entry.name.clone()),
        wire_name: entry.map(|entry| entry.provider_name().to_owned()),
        kind_class: entry.map(|entry| entry.kind_class.as_str()),
        surface,
        argument_keys: argument_keys(arguments),
        code: bounded(&code, 80),
        hint: hint.map(|hint| bounded(&hint, MAX_HINT_CHARS)),
        details,
        details_truncated,
        plan_preview,
        data_root: data_root.to_owned(),
        workspace_id,
        profile_id,
        request,
        session,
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
pub fn bind_session(request: &str, session: &str) {
    for record in store().records.iter_mut() {
        if record.request.as_deref() == Some(request) && record.session.is_none() {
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
        request: Option<String>,
        session: Option<String>,
    },
    Mcp,
    Direct,
}

impl Viewer {
    pub fn from_state(state: &Value) -> Viewer {
        let (_, _, request, session) = scope(state);
        match surface_of(state, false) {
            Surface::Mcp => Viewer::Mcp,
            Surface::Chat | Surface::AutoRead => Viewer::Chat { request, session },
            Surface::Direct => Viewer::Direct,
        }
    }

    fn sees(&self, record: &Failure) -> bool {
        match self {
            Viewer::Chat { request, session } => {
                matches!(record.surface, Surface::Chat | Surface::AutoRead)
                    && ((session.is_some() && record.session == *session)
                        || (request.is_some() && record.request == *request))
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
    let scope = host.on_request_loop(&mut |book| {
        crate::executor::assert_scope(book, &data_root, state)?;
        let (workspace, profile) = book.context()?;
        Ok(Value::List(vec![workspace, profile]))
    })?;
    let (workspace_id, profile_id) = match &scope {
        Value::List(ids) if ids.len() == 2 => (text(Some(&ids[0])), text(Some(&ids[1]))),
        _ => (None, None),
    };
    let viewer = Viewer::from_state(state);
    let wanted_tool = text(get(arguments, "tool"));
    let wanted_trace = text(get(arguments, "trace_id"));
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
            wanted_tool
                .as_deref()
                .is_none_or(|tool| record.tool == tool || record.wire_name.as_deref() == Some(tool))
        })
        .filter(|record| {
            wanted_trace
                .as_deref()
                .is_none_or(|trace| record.trace_id == trace)
        })
        .collect();
    let shown: Vec<Value> = matching.iter().take(limit).map(|r| for_ai(r)).collect();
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

/// The assistant's view of one record.
pub fn for_ai(record: &Failure) -> Value {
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
        ("code", s(record.code.as_str())),
        ("hint", record.hint.as_deref().map_or(Value::Null, s)),
        ("plan_preview", Value::Bool(record.plan_preview)),
        ("details", record.details.clone()),
    ];
    if record.details_truncated {
        row.push(("details_truncated", Value::Bool(true)));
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

    fn state(
        workspace: &str,
        profile: &str,
        request: Option<&str>,
        session: Option<&str>,
    ) -> Value {
        let mut state = dict([
            ("scope_workspace_id", s(workspace)),
            ("scope_profile_id", s(profile)),
        ]);
        if let Some(request) = request {
            kassiber_envelope::set(&mut state, STATE_CHAT_REQUEST, s(request));
        }
        if let Some(session) = session {
            kassiber_envelope::set(&mut state, STATE_CHAT_SESSION, s(session));
        }
        state
    }

    fn fail(root: &str, state: &Value, call: &str) -> String {
        let entry = crate::catalog::get_tool("ui.review.plan");
        let error = ToolError::App(
            kassiber_envelope::AppError::new("custody_quantity_unresolved", "m")
                .with_hint("h")
                .with_details(dict([("compiler_rule", s("allocation_required"))])),
        );
        record(
            entry,
            &PyStr::from(call),
            &dict([("operations", Value::List(vec![]))]),
            root,
            state,
            surface_of(state, false),
            Outcome::Error(&error),
        )
        .unwrap()
    }

    #[test]
    fn readers_see_only_their_book_and_their_session() {
        let root = "/tmp/failures-scope-test";
        let mine = state("w", "p", Some("r1"), Some("s1"));
        let a = fail(root, &mine, "c1");
        // The same session's next turn, another session, another book, and
        // another data root with the same ids.
        let b = fail(root, &state("w", "p", Some("r2"), Some("s1")), "c2");
        fail(root, &state("w", "p", Some("r3"), Some("s2")), "c3");
        fail(root, &state("w", "q", Some("r4"), Some("s1")), "c4");
        fail("/tmp/failures-other-root", &mine, "c5");
        let viewer = Viewer::from_state(&mine);
        let seen: Vec<String> = visible(root, "w", "p", &viewer)
            .into_iter()
            .map(|f| f.trace_id)
            .collect();
        assert_eq!(seen, [b, a.clone()]);
        // A first turn without a session yet sees only itself until its
        // session is bound.
        let fresh = state("w", "p", Some("r9"), None);
        let own = fail(root, &fresh, "c9");
        let seen: Vec<String> = visible(root, "w", "p", &Viewer::from_state(&fresh))
            .into_iter()
            .map(|f| f.trace_id)
            .collect();
        assert_eq!(seen, std::slice::from_ref(&own));
        bind_session("r9", "s1");
        let seen: Vec<String> = visible(root, "w", "p", &viewer)
            .into_iter()
            .map(|f| f.trace_id)
            .collect();
        assert_eq!(seen.first(), Some(&own));
        // An MCP reader sees no chat records, a chat reader no MCP ones.
        let mcp = {
            let mut state = state("w", "p", None, None);
            kassiber_envelope::set(&mut state, "provider_kind", s("mcp"));
            state
        };
        assert!(visible(root, "w", "p", &Viewer::from_state(&mcp)).is_empty());
        let m = fail(root, &mcp, "c10");
        let seen: Vec<String> = visible(root, "w", "p", &Viewer::from_state(&mcp))
            .into_iter()
            .map(|f| f.trace_id)
            .collect();
        assert_eq!(seen, std::slice::from_ref(&m));
        assert!(!visible(root, "w", "p", &viewer)
            .iter()
            .any(|f| f.trace_id == m));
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

    #[test]
    fn trace_ids_are_stable_per_turn_and_call() {
        assert_eq!(
            trace_id(Some("r1"), "call_0"),
            trace_id(Some("r1"), "call_0")
        );
        assert_ne!(
            trace_id(Some("r1"), "call_0"),
            trace_id(Some("r2"), "call_0")
        );
        assert_ne!(
            trace_id(Some("r1"), "call_0"),
            trace_id(Some("r1"), "call_1")
        );
        assert!(trace_id(None, "x").starts_with("tr-"));
    }

    #[test]
    fn details_pass_the_secret_floor_and_the_bound() {
        let details = kassiber_pytext::loads(
            r#"{"rule": "fee_exceeds_principal", "unresolved_msat": 63968000,
                "api_key": "synthetic-secret", "note": "xprv9s21ZrQH143K3GJpoapnV8SFfukcVBSfeCficPSGfubmSFDxo1kuHnLisriDvSnRRuL2Qrg5ggqHKNVpxR86QEC8w35uxmGoggxtQTPvfUu",
                "remediation": {"tool": "x"}}"#,
        )
        .unwrap();
        let (safe, truncated) = safe_details(Some(&details));
        let text = compact(&safe);
        assert!(!truncated);
        assert!(
            text.contains("fee_exceeds_principal") && text.contains("63968000"),
            "{text}"
        );
        assert!(
            !text.contains("synthetic-secret") && !text.contains("xprv9s21"),
            "{text}"
        );
        assert!(!text.contains("remediation"), "{text}");
        let big = dict([("blob", s("a ".repeat(MAX_DETAILS_CHARS)))]);
        assert_eq!(safe_details(Some(&big)), (Value::Null, true));
    }
}
