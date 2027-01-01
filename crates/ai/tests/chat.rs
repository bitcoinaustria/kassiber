//! The chat turn (R6-7) against the scripted loopback provider, with a fake
//! daemon: record order, consent, cancellation, the persistence policy, the
//! privacy receipt and the turn's network consent. Whole streams are
//! compared with Python in `tests/test_rust_ai_chat.py`; these pin the
//! rules one at a time.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use kassiber_ai::chat::history::{self, Persist};
use kassiber_ai::chat::{
    validate, ActiveChats, ChatClient, ProviderSnapshot, Turn, TurnHost, Worker,
};
use kassiber_ai::executor::{Book, Maintenance, ReadHost};
use kassiber_ai::transport::{ChatRequest, ClientConfig, HttpClient, Receipt, RequestContext};
use kassiber_ai::ToolError;
use kassiber_envelope::{dict, get, AppError};
use kassiber_net::test_support::{Reply, ScriptedProvider};
use kassiber_net::{Gate, Ledger, Offline};
use kassiber_pyjson::{PyStr, Value};
use kassiber_store::rusqlite::Connection;

const KEY: &str = "chat-1";

fn s(text: &str) -> Value {
    kassiber_envelope::s(text)
}

fn load(raw: &str) -> Value {
    kassiber_pytext::loads(raw).unwrap()
}

fn dumps(value: &Value) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap()
}

fn online() -> Gate {
    Gate::new(|| Offline::Online, Ledger::default())
}

fn message_item(text: &str) -> String {
    format!(
        r#"{{"type": "message", "role": "assistant", "status": "completed", "content": [{{"type": "output_text", "text": {}}}]}}"#,
        dumps(&s(text))
    )
}

fn function_call(call_id: &str, name: &str) -> String {
    format!(
        r#"{{"type": "function_call", "id": "fc_{call_id}", "call_id": "{call_id}", "name": "{name}", "arguments": "{{}}"}}"#
    )
}

fn responses(output: &[String], text: Option<&str>) -> Reply {
    let mut events = Vec::new();
    if let Some(text) = text {
        events.push(format!(
            r#"{{"type": "response.output_text.delta", "output_index": 0, "delta": {}}}"#,
            dumps(&s(text))
        ));
    }
    events.push(format!(
        r#"{{"type": "response.completed", "response": {{"id": "resp_1", "status": "completed", "output": [{}]}}}}"#,
        output.join(", ")
    ));
    let events: Vec<&str> = events.iter().map(String::as_str).collect();
    Reply::sse(&events, true)
}

fn answer(text: &str) -> Reply {
    responses(&[message_item(text)], Some(text))
}

/// What the fake book was asked to do: `(operation, value)`.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<(String, Value)>>>);

impl Log {
    fn push(&self, operation: String, value: Value) {
        self.0.lock().unwrap().push((operation, value));
    }

    fn entries(&self) -> Vec<(String, Value)> {
        self.0.lock().unwrap().clone()
    }

    fn operations(&self) -> Vec<String> {
        self.entries()
            .into_iter()
            .map(|(operation, _)| operation)
            .collect()
    }
}

/// A book answering every read with a small payload and recording writes.
struct FakeBook<'a> {
    log: &'a Log,
    versions: &'a mut std::collections::VecDeque<i64>,
    maintenance: &'a mut usize,
    save_failure: bool,
}

impl Book for FakeBook<'_> {
    fn save_calculation(
        &mut self,
        _version: &str,
        format: &str,
        rows: &[Vec<String>],
    ) -> Result<String, ToolError> {
        if self.save_failure {
            return Err(ToolError::Unexpected);
        }
        self.log.push(format!("analysis:{format}"), s(&rows[1][0]));
        Ok(format!("kassiber-analysis-sample.{format}"))
    }
    fn revision(&mut self) -> Result<String, ToolError> {
        Ok(self.versions.pop_front().unwrap_or(1).to_string())
    }
    fn database_in_scope(&mut self, _data_root: &str) -> Result<bool, ToolError> {
        Ok(true)
    }
    fn context(&mut self) -> Result<(Value, Value), ToolError> {
        Ok((s("w1"), s("p1")))
    }
    fn maintain_for_read(&mut self, _sync_attempted: bool) -> Result<Maintenance, ToolError> {
        *self.maintenance += 1;
        Ok(Maintenance::default())
    }
    fn read(
        &mut self,
        kind: &str,
        arguments: &Value,
        _source: &'static str,
    ) -> Result<Value, ToolError> {
        if kind == "ui.transactions.list" && get(arguments, "limit") == Some(&Value::from(46)) {
            self.log.push(format!("read:{kind}"), arguments.clone());
            return Err(AppError::new("not_found", "missing")
                .with_hint("local-only hint")
                .into());
        }
        if kind == "ui.transactions.list" && get(arguments, "limit") == Some(&Value::from(47)) {
            return Ok(dict([(
                "notes",
                s(&"synthetic transaction observation ".repeat(1200)),
            )]));
        }
        if kind == "ui.reports.summary" {
            self.log.push(format!("read:{kind}"), arguments.clone());
            return Ok(load(
                r#"{"principalMsat":9007199254740993,"__proto__":{"bad":true}}"#,
            ));
        }
        if kind == "ui.loans.list" {
            self.log.push(format!("read:{kind}"), arguments.clone());
            return Ok(load(r#"{"marks":[],"open_locks":[]}"#));
        }
        if kind == "ui.wallets.list" {
            self.log.push(format!("read:{kind}"), arguments.clone());
            return Ok(load(
                r#"{"wallets":[{"id":"local-id","label":"local-vault","descriptor":"forbidden-material","note":"canary-private-note"}]}"#,
            ));
        }
        if kind == "ui.wallets.signers" {
            self.log.push(format!("read:{kind}"), arguments.clone());
            return Ok(load(
                r#"{"supported":true,"required":2,"total":3,"signers":[{"name":"secret-contact","number":1}]}"#,
            ));
        }
        if kind == "status" {
            return Ok(load(
                r#"{"current_profile":"active-book-label","wallets":987654321,"profiles":234567891}"#,
            ));
        }
        if kind == "ui.profiles.snapshot" {
            self.log.push(format!("read:{kind}"), arguments.clone());
            return Ok(load(
                r#"{"activeWorkspaceId":"w1","activeProfileId":"p1",
                "workspaces":[{"id":"w1","name":"approved-set"},{"id":"w2","name":"private-set"}]}"#,
            ));
        }
        if matches!(
            kind,
            "ui.transactions.graph" | "ui.workspace.overview.snapshot"
        ) {
            self.log.push(format!("read:{kind}"), arguments.clone());
        }
        Ok(dict([("read", s(kind))]))
    }
    fn workbook(
        &mut self,
        view: kassiber_ai::workbook::View,
        path: &str,
        _arguments: &Value,
        full: bool,
    ) -> Result<Value, ToolError> {
        assert!(matches!(view, kassiber_ai::workbook::View::Calculation));
        assert_eq!(path, "/unused/demo.xlsx");
        assert!(full);
        Ok(load(r#"{"rows":[["EUR","sats"],["100","125000"]]}"#))
    }
    fn workbook_action(
        &mut self,
        step: kassiber_ai::workbook::Action,
        _path: &str,
        args: &Value,
        full: bool,
    ) -> Result<Value, ToolError> {
        use kassiber_ai::workbook::Action;
        assert!(
            matches!(step, Action::WalletsPlan | Action::ReferencePlan),
            "denied apply reached the store"
        );
        assert!(full);
        assert!(get(args, "plan_digest").is_none());
        Ok(load(
            r#"{"ready":true,"plan_digest":"recomputed","source":"C2"}"#,
        ))
    }
    fn mutate(
        &mut self,
        kind: &str,
        arguments: &Value,
        source: &'static str,
    ) -> Result<Value, ToolError> {
        self.log
            .push(format!("mutate:{kind}:{source}"), arguments.clone());
        if kind == kassiber_ai::mutate::ANNUAL_ALL {
            return Ok(load(
                r#"{"complete":true,"artifacts":[
                {"format":"pdf","filename":"kassiber-private.pdf"},
                {"format":"xlsx","filename":"kassiber-private.xlsx"},
                {"format":"csv","filename":"kassiber-private-csv"}]}"#,
            ));
        }
        Ok(dict([("wrote", s(kind))]))
    }
    fn custody_assisted_write(
        &mut self,
        kind: &str,
        _arguments: &Value,
        audit: &Value,
    ) -> Result<Value, ToolError> {
        self.log.push(format!("custody:{kind}"), audit.clone());
        Ok(dict([("wrote", s(kind))]))
    }
    fn append_custody_audit(&mut self, audit: &Value) -> Result<Value, ToolError> {
        self.log.push("audit".into(), audit.clone());
        Ok(audit.clone())
    }
    fn review(
        &mut self,
        kind: &str,
        arguments: &Value,
        _full_access: bool,
    ) -> Result<Value, ToolError> {
        assert_eq!(kind, "ui.review.plan");
        Ok(dict([
            ("operations", get(arguments, "operations").unwrap().clone()),
            ("digest", s("hidden-batch-digest")),
        ]))
    }
    fn review_consent_preview(
        &mut self,
        arguments: &Value,
        full_access: bool,
    ) -> Result<Value, ToolError> {
        self.log.push("review_preview".into(), arguments.clone());
        Ok(dict([
            ("status", s("ready")),
            ("full_access", Value::Bool(full_access)),
        ]))
    }
}

#[derive(Default)]
struct Reads {
    log: Log,
    versions: std::collections::VecDeque<i64>,
    maintenance: usize,
    save_failure: bool,
}

impl ReadHost for Reads {
    fn on_request_loop(
        &mut self,
        work: &mut dyn FnMut(&mut dyn Book) -> Result<Value, ToolError>,
    ) -> Result<Value, ToolError> {
        work(&mut FakeBook {
            log: &self.log,
            versions: &mut self.versions,
            maintenance: &mut self.maintenance,
            save_failure: self.save_failure,
        })
    }
}

/// Answers a consent as soon as the record asking for it is written.
type OnRecord = Box<dyn FnMut(&Value)>;

struct Host {
    records: Vec<Value>,
    reads: Reads,
    conn: Connection,
    encrypted: bool,
    on_record: Option<OnRecord>,
}

impl Host {
    fn new() -> Self {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE workspaces(id TEXT PRIMARY KEY, label TEXT);
             CREATE TABLE profiles(id TEXT PRIMARY KEY, workspace_id TEXT, label TEXT);
             CREATE TABLE ai_chat_sessions(id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, profile_id TEXT NOT NULL, title TEXT NOT NULL, provider TEXT, model TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
             CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, seq INTEGER NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL, tool_calls_json TEXT, provenance_json TEXT, finish_reason TEXT, created_at TEXT NOT NULL);
             INSERT INTO workspaces VALUES('w1','Demo');
             INSERT INTO profiles VALUES('p1','w1','Main');",
        )
        .unwrap();
        Host {
            records: Vec::new(),
            reads: Reads::default(),
            conn,
            encrypted: false,
            on_record: None,
        }
    }

    fn kinds(&self) -> Vec<String> {
        self.records
            .iter()
            .map(|record| kassiber_envelope::py_str(get(record, "kind").unwrap()))
            .collect()
    }

    fn terminal(&self) -> &Value {
        let last = self.records.last().unwrap();
        assert_eq!(get(last, "kind"), Some(&s("ai.chat")), "{last:?}");
        get(last, "data").unwrap()
    }

    fn result(&self, call_id: &str) -> Value {
        self.records
            .iter()
            .filter(|record| get(record, "kind") == Some(&s("ai.chat.tool_result")))
            .map(|record| get(record, "data").unwrap().clone())
            .find(|data| get(data, "call_id") == Some(&s(call_id)))
            .unwrap()
    }
}

impl TurnHost for Host {
    fn emit(&mut self, record: Value) -> bool {
        if let Some(hook) = self.on_record.as_mut() {
            hook(&record);
        }
        self.records.push(record);
        true
    }
    fn emit_error(&mut self, error: &AppError, recovery: Option<Value>) -> bool {
        let mut record = error.envelope(None);
        if let Some(data) = recovery {
            kassiber_envelope::set(&mut record, "data", data);
        }
        self.emit(record)
    }
    fn reads(&mut self) -> &mut dyn ReadHost {
        &mut self.reads
    }
    fn persist(&mut self, mut request: Persist) -> Result<Option<PyStr>, AppError> {
        request.encrypted = self.encrypted;
        let mut unused =
            || -> Result<(String, String), AppError> { Ok(("w1".into(), "p1".into())) };
        history::persist(&self.conn, &request, &mut unused)
    }
    fn record_detected_api_format(&mut self, _: &str, _: &str, _: &str) -> Result<(), AppError> {
        Ok(())
    }
    fn now(&self) -> String {
        "2026-11-05T12:00:00Z".into()
    }
}

fn snapshot(provider: &ScriptedProvider) -> ProviderSnapshot {
    ProviderSnapshot::from_value(&dict([
        ("name", s("tool-local")),
        ("base_url", s(&provider.base_url())),
        ("kind", s("local")),
        ("on_device", Value::Bool(true)),
    ]))
}

fn turn(provider: &ScriptedProvider, registry: &ActiveChats, args: &str) -> Turn {
    let validated = validate(&load(args)).unwrap();
    Turn {
        key: Some(KEY.into()),
        provider: snapshot(provider),
        validated,
        state: dict([
            ("provider_kind", s("local")),
            ("provider_on_device", Value::Bool(true)),
            ("scope_workspace_id", s("w1")),
            ("scope_profile_id", s("p1")),
        ]),
        data_root: "/unused".into(),
        chat: registry.register(Some(KEY), None),
        registry: registry.clone(),
        gate: online(),
        locate: kassiber_ai::broker::default_locate(),
        consent_timeout: Some(Duration::from_millis(300)),
    }
}

const PLAIN: &str =
    r#"{"model": "test-model", "messages": [{"role": "user", "content": "hello"}]}"#;
const TOOLS: &str = r#"{"model": "test-model", "tools_enabled": true, "tool_profile": "full", "system_prompt_kind": "raw", "system_prompt": "Use tools.", "messages": [{"role": "user", "content": "hello"}]}"#;

#[test]
fn consent_is_registered_before_the_tool_call_record() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_mut", "ui_journals_process")], None),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let answering = registry.clone();
    // A client that answers the moment the call is announced, before the
    // consent record: the daemon must already be waiting for it.
    host.on_record = Some(Box::new(move |record| {
        let data = get(record, "data").cloned().unwrap_or(Value::Null);
        if get(record, "kind") == Some(&s("ai.chat.tool_call"))
            && get(&data, "needs_consent") == Some(&Value::Bool(true))
        {
            let call = kassiber_envelope::py_str(get(&data, "call_id").unwrap());
            assert!(answering.record_consent(KEY, &call, "deny"));
        }
    }));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    assert_eq!(
        get(&host.result("call_mut"), "reason"),
        Some(&s("user_denied"))
    );
    // A consent nobody waits on is not recorded.
    assert!(!registry.record_consent(KEY, "call_mut", "allow_once"));
}

/// Answers every consent request for `call_id` with `decision`.
fn answer_consent(
    registry: &ActiveChats,
    call_id: &'static str,
    decision: &'static str,
) -> OnRecord {
    let answering = registry.clone();
    Box::new(move |record| {
        if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
            assert!(answering.record_consent(KEY, call_id, decision));
        }
    })
}

fn consent_card(host: &Host, call_id: &str) -> Value {
    host.records
        .iter()
        .filter(|record| get(record, "kind") == Some(&s("ai.chat.tool_consent_required")))
        .map(|record| get(record, "data").unwrap().clone())
        .find(|data| get(data, "call_id") == Some(&s(call_id)))
        .unwrap()
}

const CUSTODY_ARGS: &str =
    r#"{"action": "reopen", "gap_id": "gap-1", "expected_input_version": 0}"#;

#[test]
fn annual_report_rejects_bad_formats_and_auto_saves_only_with_provider_access() {
    for (mode, full) in [("approval", true), ("auto", true), ("auto", false)] {
        let provider = ScriptedProvider::new().unwrap();
        let export = |id, args| function_call_with(id, "ui_reports_export", args);
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    &[
                        export(
                            "excel",
                            r#"{"report":"capital_gains","format":"xlsx","year":2025}"#,
                        ),
                        export(
                            "pdf",
                            r#"{"report":"capital_gains","format":"pdf","year":2025}"#,
                        ),
                        export("wide", r#"{"report":"full","format":"pdf","year":2025}"#),
                        export("missing", r#"{"report":"annual","format":"all"}"#),
                    ],
                    None,
                ),
                responses(
                    &[function_call_with(
                        "check",
                        "ui_diagnostics_recent_failures",
                        r#"{"tool":"ui_reports_export"}"#,
                    )],
                    None,
                ),
                responses(
                    &[export(
                        "annual",
                        r#"{"report":"annual","format":"all","year":2025}"#,
                    )],
                    None,
                ),
                answer("Done"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.on_record = Some(answer_consent(&registry, "annual", "allow_once"));
        let args = TOOLS.replacen(
            '{',
            &format!(r#"{{"sharing":"private","permission_mode":"{mode}","#),
            1,
        );
        let mut task = turn(&provider, &registry, &args);
        task.provider.full_access = full;
        task.chat.consent.set_permission_mode(mode);
        Worker::new(task).run(&mut host);
        for id in ["excel", "pdf", "wide", "missing"] {
            assert_eq!(get(&host.result(id), "reason"), Some(&s("validation")));
        }
        assert_eq!(
            host.reads.log.entries(),
            [(
                "mutate:ui.reports.export_annual_all:gui".into(),
                load(r#"{"year":2025}"#)
            )]
        );
        assert_eq!(
            host.kinds()
                .iter()
                .filter(|k| *k == "ai.chat.tool_consent_required")
                .count(),
            usize::from(mode != "auto" || !full)
        );
        if mode == "auto" && full {
            assert_eq!(approvals(&host, "annual"), [s("auto"), s("auto")]);
        } else {
            let card = consent_card(&host, "annual");
            assert_eq!(get(&card, "name"), Some(&s("ui.reports.export")));
        }
        let requests = provider.requests();
        let output = |index: usize| {
            let body = load(std::str::from_utf8(&requests[index].body).unwrap());
            dumps(get(&body, "input").unwrap())
        };
        assert!(
            output(1).contains("report=annual")
                && !output(1).contains("austrian_e1kv")
                && output(1).contains("next_step")
        );
        assert!(output(3).contains("saved_formats"));
        assert!(!output(3).contains("kassiber-private"));
        let local = dumps(get(host.terminal(), "provenance").unwrap());
        assert_eq!(local.matches("report_filename").count(), 3);
    }
}

#[test]
fn an_allowed_write_runs_through_the_mutating_executor() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_mut", "ui_journals_process")], None),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "call_mut", "allow_once"));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    let result = host.result("call_mut");
    assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
    // The route the desktop uses, authored by the assistant.
    assert_eq!(
        host.reads.log.operations(),
        ["mutate:ui.journals.process:ai_tool"]
    );
    // Allowed: the call is announced again without a consent flag.
    let announced: Vec<Value> = host
        .records
        .iter()
        .filter(|record| get(record, "kind") == Some(&s("ai.chat.tool_call")))
        .map(|record| {
            get(get(record, "data").unwrap(), "approval")
                .unwrap()
                .clone()
        })
        .collect();
    assert_eq!(announced, [s("required"), s("required")]);
}

#[test]
fn a_denied_write_runs_nothing() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_mut", "ui_journals_process")], None),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "call_mut", "deny"));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    assert_eq!(
        get(&host.result("call_mut"), "reason"),
        Some(&s("user_denied"))
    );
    // Not a custody proposal: nothing is audited either.
    assert!(host.reads.log.entries().is_empty());
}

#[test]
fn an_allowed_custody_write_carries_its_consent_audit() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call_with(
                    "call_gap",
                    "ui_custody_review_apply",
                    CUSTODY_ARGS,
                )],
                None,
            ),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "call_gap", "allow_once"));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    let result = host.result("call_gap");
    assert_eq!(get(&result, "ok"), Some(&Value::Bool(true)), "{result:?}");
    let entries = host.reads.log.entries();
    assert_eq!(entries.len(), 1);
    let (operation, audit) = &entries[0];
    assert_eq!(operation, "custody:ui.custody.review.apply");
    let field = |key: &str| get(audit, key).cloned().unwrap();
    assert_eq!(field("call_id"), s("call_gap"));
    assert_eq!(field("provider_kind"), s("local"));
    assert_eq!(field("model"), s("test-model"));
    assert_eq!(field("consent_decision"), s("allow_once"));
    assert_eq!(field("consent_requested_at"), s("2026-11-05T12:00:00Z"));
    assert_eq!(field("consent_decided_at"), s("2026-11-05T12:00:00Z"));
    assert_eq!(field("execution_status"), s("executed"));
    assert_eq!(field("workspace_id"), s("w1"));
}

#[test]
fn denied_and_timed_out_custody_proposals_are_audited() {
    for (decision, code) in [("deny", "user_denied"), ("", "consent_timeout")] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    &[function_call_with(
                        "call_gap",
                        "ui_custody_review_apply",
                        CUSTODY_ARGS,
                    )],
                    None,
                ),
                answer("ok"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        if !decision.is_empty() {
            host.on_record = Some(answer_consent(&registry, "call_gap", "deny"));
        }
        Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
        assert_eq!(get(&host.result("call_gap"), "reason"), Some(&s(code)));
        let entries = host.reads.log.entries();
        assert_eq!(entries.len(), 1, "{decision}");
        let (operation, audit) = &entries[0];
        assert_eq!(operation, "audit");
        assert_eq!(get(audit, "execution_status"), Some(&s("denied")));
        assert_eq!(get(audit, "execution_code"), Some(&s(code)));
        let recorded = if decision.is_empty() {
            "consent_timeout"
        } else {
            decision
        };
        assert_eq!(get(audit, "consent_decision"), Some(&s(recorded)));
    }
}

#[test]
fn cancelled_custody_proposals_are_audited() {
    // Cancelled while the card waits, and cancelled before the card.
    for (on_kind, choice, code) in [
        ("ai.chat.tool_consent_required", None, "cancelled"),
        ("ai.chat.tool_call", None, "cancelled_before_consent"),
        (
            "ai.chat.tool_consent_required",
            Some("allow_once"),
            "cancelled_after_consent",
        ),
        (
            "ai.chat.tool_consent_required",
            Some("deny"),
            "cancelled_after_consent",
        ),
        (
            "ai.chat.tool_call",
            Some("allow_once"),
            "cancelled_before_consent",
        ),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![responses(
                &[function_call_with(
                    "call_gap",
                    "ui_custody_review_apply",
                    CUSTODY_ARGS,
                )],
                None,
            )],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let cancelling = registry.clone();
        host.on_record = Some(Box::new(move |record| {
            if get(record, "kind") == Some(&s(on_kind)) {
                if let Some(choice) = choice {
                    assert!(cancelling.record_consent(KEY, "call_gap", choice));
                }
                cancelling.cancel(KEY);
            }
        }));
        Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
        assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
        let entries = host.reads.log.entries();
        assert_eq!(entries.len(), 1, "{on_kind}");
        let (operation, audit) = &entries[0];
        assert_eq!(operation, "audit");
        assert_eq!(
            get(audit, "consent_decision"),
            Some(&s(choice.unwrap_or("cancelled")))
        );
        assert_eq!(get(audit, "execution_status"), Some(&s("cancelled")));
        assert_eq!(get(audit, "execution_code"), Some(&s(code)));
    }
}

#[test]
fn consent_cards_show_what_the_book_recomputes() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call_with("plan","ui_review_plan",r#"{"operations":[{"type":"exclude","transaction_id":"tx","reason":"spam"}],"expected_input_version":1}"#)],None),
            Reply::computed(|body|{
                let raw=std::str::from_utf8(body).unwrap();
                assert!(!raw.contains("hidden-batch-digest"));
                let request=load(raw);
                let Some(Value::List(input))=get(&request,"input") else {panic!("input")};
                let output=input.iter().find(|i|get(i,"type")==Some(&s("function_call_output"))).unwrap();
                let result=load(&kassiber_envelope::py_str(get(output,"output").unwrap()));
                let args=dumps(get(&result,"apply_with").unwrap());
                responses(
                &[
                    function_call_with(
                        "call_review",
                        "ui_review_apply",
                        &args,
                    ),
                    function_call_with(
                        "call_rollback",
                        "ui_imports_rollback",
                        r#"{"batch": "b1"}"#,
                    ),
                    function_call_with(
                        "call_acquire",
                        "ui_chain_analysis_acquire_apply",
                        r#"{"plan": {"args": {}}}"#,
                    ),
                ],
                None,
            )}),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let answering = registry.clone();
    host.on_record = Some(Box::new(move |record| {
        if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
            let data = get(record, "data").unwrap();
            let call = kassiber_envelope::py_str(get(data, "call_id").unwrap());
            assert!(answering.record_consent(KEY, &call, "deny"));
        }
    }));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    // The review card carries the recomputed accounting effects.
    let review = consent_card(&host, "call_review");
    assert_eq!(
        get(&review, "review_preview"),
        Some(&dict([
            ("status", s("ready")),
            ("full_access", Value::Bool(true))
        ]))
    );
    // A plan-bound apply shows the daemon's plan (this book has none).
    let rollback = consent_card(&host, "call_rollback");
    assert_eq!(
        get(&rollback, "arguments_preview"),
        Some(&dict([
            ("status", s("unavailable")),
            ("kind", s("ui.imports.rollback")),
            ("code", s("not_implemented")),
        ]))
    );
    // An acquisition is consented only on a plan the book recomputes.
    let acquire = consent_card(&host, "call_acquire");
    assert_eq!(
        get(&acquire, "arguments_preview"),
        Some(&dict([
            ("status", s("blocked")),
            ("code", s("not_implemented"))
        ]))
    );
    assert!(get(&acquire, "review_preview").is_none());
}

#[test]
fn a_cancel_ends_with_a_cancelled_terminal() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![responses(
            &[function_call("call_mut", "ui_journals_process")],
            None,
        )],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let cancelling = registry.clone();
    host.on_record = Some(Box::new(move |record| {
        if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
            assert_eq!(cancelling.cancel(KEY), (true, false));
        }
    }));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
    assert_eq!(provider.requests().len(), 1);
}

#[test]
fn an_early_cancel_contacts_nothing() {
    let provider = ScriptedProvider::new().unwrap();
    let registry = ActiveChats::default();
    assert_eq!(registry.cancel(KEY), (false, true));
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, PLAIN)).run(&mut host);
    assert_eq!(host.kinds(), ["ai.chat"]);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
    assert!(provider.requests().is_empty());
}

#[test]
fn history_is_stored_only_under_the_policy() {
    let run = |encrypted: bool, mode: Option<&str>, args: &str| {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue("POST", "responses", vec![answer("stored")]);
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.encrypted = encrypted;
        if let Some(mode) = mode {
            history::set_history_mode(&host.conn, mode).unwrap();
        }
        Worker::new(turn(&provider, &registry, args)).run(&mut host);
        get(host.terminal(), "session_id").cloned().unwrap()
    };
    let auto =
        r#"{"model": "m", "persist": "auto", "messages": [{"role": "user", "content": "hello"}]}"#;
    // `auto` writes only into an encrypted book.
    assert_eq!(run(false, None, auto), Value::Null);
    assert!(matches!(run(true, None, auto), Value::Str(_)));
    // `on` writes anywhere, but only for a request that asked.
    assert!(matches!(run(false, Some("on"), auto), Value::Str(_)));
    assert_eq!(run(false, Some("on"), PLAIN), Value::Null);
    // `off` never writes; Incognito never writes.
    assert_eq!(run(true, Some("off"), auto), Value::Null);
    let incognito =
        r#"{"model": "m", "persist": false, "messages": [{"role": "user", "content": "hello"}]}"#;
    assert_eq!(run(true, Some("on"), incognito), Value::Null);
}

#[test]
fn the_privacy_receipt_counts_what_was_sent() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_status", "status")], None),
            answer("ready"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    let receipt = get(
        get(host.terminal(), "provenance").unwrap(),
        "privacy_receipt",
    )
    .unwrap();
    assert_eq!(get(receipt, "egress_records"), Some(&Value::from(2usize)));
    assert_eq!(get(receipt, "egress_endpoints"), Some(&Value::from(1usize)));
    assert_eq!(
        get(receipt, "egress_subsystems"),
        Some(&Value::List(vec![s("ai")]))
    );
    // The provider cannot infer another book's totals by subtraction.
    let requests = provider.bodies("responses");
    let followup = std::str::from_utf8(requests.last().unwrap()).unwrap();
    assert!(followup.contains("active-book-label"));
    assert!(!followup.contains("987654321") && !followup.contains("234567891"));
    // Python's estimate: method, path, each header as key + value + 4, body.
    let headers = "Accept".len()
        + "text/event-stream".len()
        + 4
        + "User-agent".len()
        + "kassiber/ai".len()
        + 4
        + "Content-type".len()
        + "application/json".len()
        + 4;
    let expected: usize = provider
        .bodies("responses")
        .iter()
        .map(|body| "POST".len() + "/v1/responses".len() + headers + body.len())
        .sum();
    assert_eq!(
        get(receipt, "egress_bytes_out"),
        Some(&Value::from(expected))
    );
    assert_eq!(get(receipt, "tools_executed"), Some(&Value::from(1usize)));
}

#[test]
fn cancelling_revokes_the_turns_network_consent() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue("POST", "responses", vec![answer("never")]);
    let client = ChatClient::for_provider(
        &snapshot(&provider),
        Duration::from_secs(5),
        online(),
        kassiber_ai::broker::default_locate(),
        Receipt::default(),
    )
    .unwrap();
    let revocation = client.revocation().unwrap();
    assert!(!revocation.is_revoked());
    (client.canceller())();
    assert!(revocation.is_revoked());
    // A revoked consent alone refuses the next request.
    let mut config = ClientConfig::new(provider.base_url());
    config.on_device = true;
    let mut http = HttpClient::new(config, online());
    http.revocation().revoke();
    let context =
        RequestContext::from_messages(&[dict([("role", s("user")), ("content", s("x"))])]);
    let result = http.stream_chat(
        &ChatRequest {
            context: &context,
            model: "m",
            options: &dict::<&str>([]),
            tools: None,
            tool_choice: &Value::Null,
        },
        &mut |_| Ok(()),
    );
    assert!(result.is_err());
    assert!(provider.requests().is_empty());
}

#[test]
fn review_and_source_funds_questions_get_the_long_budget() {
    let budget = |args: &str| validate(&load(args)).unwrap().tool_loop_max_iterations;
    assert_eq!(
        budget(
            r#"{"model": "m", "tools_enabled": true, "messages": [{"role": "user", "content": "review my quarantine"}]}"#
        ),
        48
    );
    assert_eq!(
        budget(
            r#"{"model": "m", "tools_enabled": true, "messages": [{"role": "user", "content": "hello"}]}"#
        ),
        24
    );
    // An explicit budget, or a tool-free chat, keeps its own.
    assert_eq!(
        budget(
            r#"{"model": "m", "tools_enabled": true, "tool_loop_max_iterations": 3, "messages": [{"role": "user", "content": "review my quarantine"}]}"#
        ),
        3
    );
    assert_eq!(
        budget(
            r#"{"model": "m", "messages": [{"role": "user", "content": "review my quarantine"}]}"#
        ),
        24
    );
}

#[test]
fn book_scope_is_bound_to_the_turn_and_permission_mode() {
    let registry = ActiveChats::default();
    for (prompt, decision) in [
        ("these books", "allow_session"),
        ("these books", "mode_full_access"),
        ("Treasury", "deny"),
        ("all books", "allow_once"),
        ("alle Bücher", "consent_timeout"),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        let overview = |id, workspace| {
            function_call_with(
                id,
                "ui_workspace_overview_snapshot",
                &dumps(&dict([("workspace_id", s(workspace))])),
            )
        };
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call("books", "ui_profiles_snapshot")], None),
                responses(&[overview("overview", "w1"), overview("other", "w2")], None),
                answer("ok"),
            ],
        );
        let mut host = Host::new();
        let mut turn = turn(&provider, &registry, &TOOLS.replace("hello", prompt));
        turn.validated.session_id = Some(PyStr::from("local-session"));
        turn.chat = registry.register(Some(KEY), Some("local-session"));
        let full = decision == "mode_full_access";
        let mode = if full { "full_access" } else { "auto" };
        turn.validated.permission_mode = mode;
        turn.chat.consent.set_permission_mode(mode);
        if decision == "consent_timeout" {
            turn.consent_timeout = Some(Duration::ZERO);
        } else if !full {
            host.on_record = Some(answer_consent(&registry, "books", decision));
        }
        Worker::new(turn).run(&mut host);
        if !full {
            assert_eq!(
                get(&consent_card(&host, "books"), "can_allow_session"),
                Some(&Value::Bool(false))
            );
        } else {
            assert!(approvals(&host, "books")
                .iter()
                .all(|v| v == &s("full_access")));
        }
        assert_eq!(
            host.records
                .iter()
                .filter(|r| get(r, "kind") == Some(&s("ai.chat.tool_consent_required")))
                .count(),
            usize::from(!full)
        );
        let allowed = full || matches!(decision, "allow_once" | "allow_session");
        let receipt = get(
            get(host.terminal(), "provenance").unwrap(),
            "privacy_receipt",
        )
        .unwrap();
        assert_eq!(
            get(receipt, "cross_book_data_disclosed"),
            Some(&Value::Bool(allowed))
        );
        for (index, body) in provider.bodies("responses").iter().enumerate() {
            let body = std::str::from_utf8(body).unwrap();
            assert!(!body.contains("private-set"));
            assert_eq!(body.contains("approved-set"), allowed && index > 0);
        }
        for id in ["books", "overview", "other"] {
            let result = host.result(id);
            assert_eq!(
                get(&result, "ok"),
                Some(&Value::Bool(allowed && id != "other")),
                "{result:?}"
            );
        }
        assert_eq!(
            host.reads.log.operations().len(),
            if allowed { 2 } else { 0 }
        );
    }
}

#[test]
#[cfg(unix)]
fn native_provider_results_cannot_follow_a_cross_book_answer() {
    use kassiber_ai::chat::turn::{history_fingerprint, resume_fingerprint};

    // A native session can remember tool results outside the visible history.
    let script = r#"
        IFS= read -r request
        case "$request" in *'"provider_session_id": "original"'*) ;; *) exit 1 ;; esac
        echo '{"type":"tool_call","call_id":"books","name":"ui_profiles_snapshot","arguments":{}}'
        IFS= read -r results
        echo '{"type":"delta","content":"done"}'
        echo '{"type":"done","finish_reason":"stop","provider_session_id":"returned"}'
    "#;
    let program = kassiber_net::BrokerProgram::new(
        kassiber_net::which("sh"),
        vec!["-c".into(), script.into()],
    );
    for decision in ["allow_once", "deny", "mode_full_access"] {
        let registry = ActiveChats::default();
        let mut host = Host::new();
        if decision != "mode_full_access" {
            host.on_record = Some(answer_consent(&registry, "books", decision));
        }
        let provider = ScriptedProvider::new().unwrap();
        let mut turn = turn(&provider, &registry, TOOLS);
        if decision == "mode_full_access" {
            turn.validated.permission_mode = "full_access";
            turn.chat.consent.set_permission_mode("full_access");
        }
        turn.provider.base_url = "codex-cli://default".into();
        turn.validated.session_id = Some(PyStr::from("session"));
        let name = kassiber_ai::chat::turn::recipient(&turn.provider, &turn.validated, &turn.state);
        let mut messages = turn.validated.messages.clone();
        let before = resume_fingerprint(&messages).unwrap();
        registry.remember_provider_session(Some("session"), &name, Some("original"), &before);
        turn.gate = online()
            .with_test_observer(false)
            .with_broker_fixture(program.clone());
        let fixture = program.clone();
        turn.locate = Arc::new(move || fixture.clone());
        Worker::new(turn).run(&mut host);
        assert_eq!(
            get(&host.result("books"), "ok"),
            Some(&Value::Bool(decision != "deny"))
        );
        assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
        messages.push(dict([("role", s("assistant")), ("content", s("done"))]));
        assert_eq!(
            registry.take_provider_session(Some("session"), &name, Some(&before)),
            None
        );
        assert_eq!(
            registry
                .take_provider_session(
                    Some("session"),
                    &name,
                    Some(&history_fingerprint(&messages))
                )
                .as_deref(),
            (decision == "deny").then_some("returned")
        );
    }
}

#[test]
fn cancelling_while_asking_or_starting_a_book_read_stops_before_disclosure() {
    for grant in [false, true] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![responses(
                &[function_call_with(
                    "books",
                    "ui_workspace_overview_snapshot",
                    r#"{"workspace_id":"w1"}"#,
                )],
                None,
            )],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let cancelling = registry.clone();
        host.on_record = Some(Box::new(move |record| {
            if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
                if grant {
                    assert!(cancelling.record_consent(KEY, "books", "allow_once"));
                } else {
                    cancelling.cancel(KEY);
                }
            } else if get(record, "kind") == Some(&s("ai.chat.tool_call"))
                && get(get(record, "data").unwrap(), "needs_consent") == Some(&Value::Bool(false))
            {
                cancelling.cancel(KEY);
            }
        }));
        Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
        assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
        assert!(host.reads.log.operations().is_empty());
        assert_eq!(provider.requests().len(), 1);
        assert!(!registry.record_consent(KEY, "books", "allow_once"));
    }
}

#[test]
fn cancellation_at_the_approved_record_stops_writes_and_network_tools() {
    for call in [
        function_call("grant", "ui_journals_process"),
        function_call("grant", "ui_wallets_sync"),
        function_call_with("grant", "ui_custody_review_apply", CUSTODY_ARGS),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![responses(std::slice::from_ref(&call), None)],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let control = registry.clone();
        host.on_record = Some(Box::new(move |record| {
            if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
                assert!(control.record_consent(KEY, "grant", "allow_once"));
            } else if get(record, "kind") == Some(&s("ai.chat.tool_call"))
                && get(get(record, "data").unwrap(), "needs_consent") == Some(&Value::Bool(false))
            {
                control.cancel(KEY);
            }
        }));
        Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
        assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
        assert!(!host.kinds().contains(&"ai.chat.tool_result".to_owned()));
        if call.contains("custody") {
            assert_eq!(host.reads.log.operations(), ["audit"]);
            assert_eq!(
                get(&host.reads.log.entries()[0].1, "consent_decision"),
                Some(&s("allow_once"))
            );
            assert_eq!(
                get(&host.reads.log.entries()[0].1, "execution_code"),
                Some(&s("cancelled_after_consent"))
            );
        } else {
            assert!(host.reads.log.operations().is_empty());
        }
        assert_eq!(provider.requests().len(), 1);
    }
}

#[test]
fn reused_provider_ids_get_independent_approvals_and_exact_wire_replies() {
    let provider = ScriptedProvider::new().unwrap();
    let write = || responses(&[function_call("same", "ui_journals_process")], None);
    provider.queue("POST", "responses", vec![write(), write(), answer("done")]);
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let answering = registry.clone();
    let mut first = true;
    host.on_record = Some(Box::new(move |record| {
        if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
            let id =
                kassiber_envelope::py_str(get(get(record, "data").unwrap(), "call_id").unwrap());
            if first {
                assert_eq!(id, "same");
                assert!(answering.record_consent(KEY, &id, "allow_once"));
                first = false;
            } else {
                assert_ne!(id, "same");
                assert!(!answering.record_consent(KEY, "same", "allow_once"));
                assert!(answering.record_consent(KEY, &id, "deny"));
            }
        }
    }));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    assert_eq!(
        host.reads.log.operations(),
        ["mutate:ui.journals.process:ai_tool"]
    );
    let requests = provider.bodies("responses");
    assert_eq!(requests.len(), 3);
    let request = load(std::str::from_utf8(&requests[2]).unwrap());
    let Some(Value::List(input)) = get(&request, "input") else {
        panic!()
    };
    let outputs: Vec<_> = input
        .iter()
        .filter(|v| get(v, "type") == Some(&s("function_call_output")))
        .collect();
    assert_eq!(outputs.len(), 2);
    assert!(outputs
        .iter()
        .all(|v| get(v, "call_id") == Some(&s("same"))));
    assert!(dumps(outputs[1]).contains("user_denied"));
}

#[test]
fn last_private_read_has_no_disclosure_recipient() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![responses(&[function_call("read", "status")], None)],
    );
    let args = TOOLS.replacen(
        '{',
        r#"{"sharing":"private","tool_loop_max_iterations":1,"#,
        1,
    );
    let mut host = Host::new();
    Worker::new(turn(&provider, &ActiveChats::default(), &args)).run(&mut host);
    assert_eq!(
        get(host.terminal(), "finish_reason"),
        Some(&s("tool_loop_max_iterations"))
    );
    assert!(dumps(&host.result("read")).contains("active-book-label"));
    assert!(!host
        .kinds()
        .contains(&"ai.chat.tool_consent_required".to_owned()));
    assert_eq!(provider.requests().len(), 1);
}

#[test]
fn turn_budget_is_current_only_for_the_builtin_prompt() {
    for builtin in [true, false] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call("a", "status")], None),
                responses(&[function_call("b", "status")], None),
                responses(&[function_call("c", "status")], None),
                answer("finished"),
            ],
        );
        let mut args = load(TOOLS);
        kassiber_envelope::set(&mut args, "tool_loop_max_iterations", Value::from(4));
        if builtin {
            kassiber_envelope::set(&mut args, "system_prompt_kind", s("kassiber"));
            kassiber_envelope::set(&mut args, "system_prompt", Value::Null);
        }
        let mut host = Host::new();
        Worker::new(turn(&provider, &ActiveChats::default(), &dumps(&args))).run(&mut host);
        let bodies = provider.bodies("responses");
        assert_eq!(bodies.len(), 4);
        for (used, body) in bodies.iter().enumerate() {
            let body = std::str::from_utf8(body).unwrap();
            let show = builtin && used >= 2;
            assert_eq!(body.matches("<turn-budget>").count(), usize::from(show));
            if show {
                assert!(body.contains(&format!("<turn-budget>{used}/4 used</turn-budget>")));
            }
        }
        assert!(!dumps(host.terminal()).contains("<turn-budget>"));
    }
}

#[test]
fn old_reads_expire_on_http_replay_without_losing_receipts_or_recent_evidence() {
    let provider = ScriptedProvider::new().unwrap();
    let read = |id| function_call_with(id, "ui_transactions_list", r#"{"limit":47}"#);
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[read("first"), function_call("write", "ui_journals_process")],
                None,
            ),
            responses(
                &[read("second"), function_call("invalid", "unknown_tool")],
                None,
            ),
            responses(&[read("third")], None),
            responses(&[read("fourth")], None),
            answer("finished"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "write", "allow_once"));
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    assert_eq!(get(&host.result("first"), "ok"), Some(&Value::Bool(true)));
    assert_eq!(
        get(&host.result("invalid"), "ok"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        host.reads.log.operations(),
        ["mutate:ui.journals.process:ai_tool"]
    );
    let bodies = provider.bodies("responses");
    assert_eq!(bodies.len(), 5);
    for (round, body) in bodies.iter().enumerate().skip(1) {
        let request = load(std::str::from_utf8(body).unwrap());
        let Some(Value::List(input)) = get(&request, "input") else {
            panic!()
        };
        let output = |id| {
            let item = input
                .iter()
                .find(|item| {
                    get(item, "type") == Some(&s("function_call_output"))
                        && get(item, "call_id") == Some(&s(id))
                })
                .unwrap();
            let Some(Value::Str(text)) = get(item, "output") else {
                panic!()
            };
            text.as_str().unwrap()
        };
        assert!(output("write").contains("ui.journals.process"));
        if round >= 2 {
            assert!(output("invalid").contains("false"));
        }
        for (i, id) in ["first", "second", "third", "fourth"]
            .iter()
            .take(round)
            .enumerate()
        {
            let text = output(id);
            assert_eq!(text.contains("earlier_read_omitted"), i + 2 < round);
            assert_eq!(text.contains("synthetic transaction"), i + 2 >= round);
        }
    }
}

#[test]
fn unrepresentable_tool_arguments_still_receive_an_ordered_validation_reply() {
    // The host can parse this integer. A serde_json round trip would fail
    // before the host could reject the unexpected argument.
    let invalid = format!(r#"{{"unexpected":{}}}"#, "9".repeat(400));
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[
                    function_call_with("bad", "status", &invalid),
                    function_call("good", "status"),
                ],
                None,
            ),
            answer("finished"),
        ],
    );
    let mut host = Host::new();
    Worker::new(turn(&provider, &ActiveChats::default(), TOOLS)).run(&mut host);
    assert_eq!(get(&host.result("bad"), "ok"), Some(&Value::Bool(false)));
    assert_eq!(get(&host.result("good"), "ok"), Some(&Value::Bool(true)));
    let bodies = provider.bodies("responses");
    assert_eq!(bodies.len(), 2);
    let body = load(std::str::from_utf8(&bodies[1]).unwrap());
    let Some(Value::List(input)) = get(&body, "input") else {
        panic!("missing replay")
    };
    let ids: Vec<_> = input
        .iter()
        .filter(|item| get(item, "type") == Some(&s("function_call_output")))
        .map(|item| get(item, "call_id").unwrap().clone())
        .collect();
    assert_eq!(ids, [s("bad"), s("good")]);
}

#[test]
fn the_tool_loop_stops_at_its_budget() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_1", "status")], None),
            responses(&[function_call("call_2", "status")], None),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let args = TOOLS.replace(
        r#""tools_enabled": true,"#,
        r#""tools_enabled": true, "tool_loop_max_iterations": 2,"#,
    );
    Worker::new(turn(&provider, &registry, &args)).run(&mut host);
    assert_eq!(
        get(host.terminal(), "finish_reason"),
        Some(&s("tool_loop_max_iterations"))
    );
    assert_eq!(provider.requests().len(), 2);
}

/// A turn that runs out of rounds is saved although it wrote no text, and
/// the chat's next turn over that exact history learns what it already did:
/// the calls and how each ended, not their results.
#[test]
fn a_turn_cut_off_by_its_budget_is_kept_and_its_next_turn_knows_what_it_did() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_1", "status")], None),
            responses(&[function_call("call_2", "status")], None),
            answer("Done."),
            answer("Hi."),
            answer("Done."),
            answer("Other."),
            responses(
                &[function_call("call_3", "status")],
                Some("A<think>why</think>B <"),
            ),
            responses(&[function_call("call_4", "status")], Some("C")),
            answer("Continued."),
            answer("Other."),
            responses(&[function_call("call_5", "status")], Some("Paused")),
            responses(&[function_call("call_6", "status")], None),
            answer("Resumed."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.encrypted = true;
    let budget = TOOLS.replace(
        r#""tools_enabled": true,"#,
        r#""tools_enabled": true, "tool_loop_max_iterations": 2, "persist": "auto","#,
    );
    Worker::new(turn(&provider, &registry, &budget)).run(&mut host);
    assert_eq!(
        get(host.terminal(), "finish_reason"),
        Some(&s("tool_loop_max_iterations"))
    );
    // A new chat whose first turn ran out of rounds is not lost.
    assert!(matches!(
        get(host.terminal(), "session_id"),
        Some(Value::Str(_))
    ));
    let stored: (String, String) = host
        .conn
        .query_row(
            "SELECT content, finish_reason FROM ai_chat_messages WHERE role = 'assistant'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (String::new(), "tool_loop_max_iterations".to_owned())
    );
    let session = dumps(get(host.terminal(), "session_id").unwrap());
    let saved = format!(r#""session_id": {session},"#);
    let next = |host: &mut Host, identity: &str, history: &str| {
        let args = TOOLS.replacen('{', &format!("{{{identity}"), 1).replace(
            r#"[{"role": "user", "content": "hello"}]"#,
            &format!(r#"[{{"role": "user", "content": "hello"}}{history}, {{"role": "user", "content": "Keep going: finish the task."}}]"#),
        );
        Worker::new(turn(&provider, &registry, &args)).run(host);
        String::from_utf8_lossy(provider.bodies("responses").last().unwrap()).into_owned()
    };
    // The desktop keeps the empty answer; the CLI leaves it out.
    for history in [r#", {"role": "assistant", "content": ""}"#, ""] {
        let sent = next(&mut host, &saved, history);
        assert!(
            sent.contains("stopped at its round limit (2 rounds) before it finished"),
            "{sent}"
        );
        assert!(sent.contains(": ok\\n2. "), "{sent}");
        assert!(sent.contains("instead of starting over"), "{sent}");
    }
    // Another history is not that turn's continuation.
    let sent = next(
        &mut host,
        &saved,
        r#", {"role": "assistant", "content": "Something else."}"#,
    );
    assert!(!sent.contains("round limit"), "{sent}");
    assert!(!next(&mut host, "", "").contains("round limit"));

    // Unsaved chats with identical text must not borrow one another's work.
    let first = r#""conversation_id": "first","#;
    let private = budget.replace(r#""persist": "auto","#, first);
    host.records.clear();
    Worker::new(turn(&provider, &registry, &private)).run(&mut host);
    let before_call: Vec<_> = host
        .records
        .iter()
        .take_while(|r| get(r, "kind") != Some(&s("ai.chat.tool_call")))
        .filter_map(|r| get(get(r, "data")?, "delta"))
        .map(dumps)
        .collect();
    assert_eq!(
        before_call,
        [
            r#"{"content": "A"}"#,
            r#"{"reasoning": "why"}"#,
            r#"{"content": "B "}"#,
            r#"{"content": "<"}"#
        ]
    );
    let history = r#", {"role": "assistant", "content": "AB <C"}"#;
    assert!(next(&mut host, first, history).contains("round limit"));
    assert!(!next(&mut host, r#""conversation_id": "other","#, history).contains("round limit"));

    history::set_history_mode(&host.conn, "off").unwrap();
    let paused = budget.replacen('{', &format!("{{{saved}"), 1);
    Worker::new(turn(&provider, &registry, &paused)).run(&mut host);
    assert_eq!(get(host.terminal(), "session_id"), Some(&Value::Null));
    let history = r#", {"role": "assistant", "content": "Paused"}"#;
    assert!(next(&mut host, &saved, history).contains("round limit"));
}
fn truncated(output: &[String]) -> Reply {
    let event = format!(
        r#"{{"type": "response.incomplete", "response": {{"id": "resp_1", "status": "incomplete", "incomplete_details": {{"reason": "max_output_tokens"}}, "output": [{}]}}}}"#,
        output.join(", ")
    );
    Reply::sse(&[event.as_str()], true)
}

#[test]
fn empty_provider_answers_end_without_another_inference() {
    for after_tool in [false, true] {
        for (last, reason) in [
            (truncated(&[]), "length"),
            (
                Reply::sse(
                    &[
                        r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"content_filter"},"output":[]}}"#,
                    ],
                    true,
                ),
                "content_filter",
            ),
            (responses(&[], None), "no_answer"),
        ] {
            let provider = ScriptedProvider::new().unwrap();
            let mut replies = Vec::new();
            if after_tool {
                replies.push(responses(&[function_call("first", "status")], None));
            }
            replies.push(last);
            provider.queue("POST", "responses", replies);
            let mut host = Host::new();
            Worker::new(turn(&provider, &ActiveChats::default(), TOOLS)).run(&mut host);
            if reason == "no_answer" {
                let error = get(host.records.last().unwrap(), "error").unwrap();
                assert_eq!(
                    get(get(error, "details").unwrap(), "reason"),
                    Some(&s(reason))
                );
            } else {
                assert_eq!(get(host.terminal(), "finish_reason"), Some(&s(reason)));
            }
            assert_eq!(provider.requests().len(), 1 + usize::from(after_tool));
        }
    }
}

#[test]
fn a_cut_off_answer_runs_no_tool() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![truncated(&[
            message_item("Partial"),
            function_call("call_status", "status"),
        ])],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("length")));
    assert!(!host
        .kinds()
        .iter()
        .any(|kind| kind == "ai.chat.tool_result"));
    assert_eq!(provider.requests().len(), 1);
}

#[test]
fn a_repeated_call_id_is_denied_without_consent() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[
                    function_call("dup", "status"),
                    function_call("dup", "status"),
                ],
                None,
            ),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    let results: Vec<Value> = host
        .records
        .iter()
        .filter(|record| get(record, "kind") == Some(&s("ai.chat.tool_result")))
        .map(|record| {
            get(get(record, "data").unwrap(), "reason")
                .cloned()
                .unwrap_or(Value::Null)
        })
        .collect();
    assert_eq!(results, [Value::Null, s("duplicate_tool_call_id")]);
}

#[test]
fn a_tool_not_offered_this_turn_never_runs() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call("call_sf", "ui_source_funds_sources_create")],
                None,
            ),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let core = TOOLS.replace(r#""tool_profile": "full""#, r#""tool_profile": "core""#);
    Worker::new(turn(&provider, &registry, &core)).run(&mut host);
    assert_eq!(
        get(&host.result("call_sf"), "reason"),
        Some(&s("tool_not_advertised"))
    );
    // Not offered: no consent is asked for it either.
    assert!(!host
        .kinds()
        .iter()
        .any(|kind| kind == "ai.chat.tool_consent_required"));
}

#[test]
fn on_device_tools_are_never_offered_to_other_providers() {
    let offered = |on_device: bool| {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue("POST", "responses", vec![answer("ok")]);
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let mut chat = turn(&provider, &registry, TOOLS);
        kassiber_envelope::set(
            &mut chat.state,
            "provider_on_device",
            Value::Bool(on_device),
        );
        Worker::new(chat).run(&mut host);
        String::from_utf8(provider.bodies("responses")[0].clone()).unwrap()
    };
    assert!(offered(true).contains("ui_chain_analysis_sources_"));
    let remote = offered(false);
    assert!(!remote.contains("ui_chain_analysis_sources_"));
    assert!(!remote.contains("ui_chain_analysis_acquire_apply"));
}

fn function_call_with(call_id: &str, name: &str, arguments: &str) -> String {
    format!(
        r#"{{"type": "function_call", "id": "fc_{call_id}", "call_id": "{call_id}", "name": "{name}", "arguments": {}}}"#,
        dumps(&s(arguments))
    )
}

#[test]
fn a_tool_turn_saves_every_leg_of_its_answer() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[message_item("Checking. "), function_call("c1", "status")],
                Some("Checking. "),
            ),
            answer("All good."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    history::set_history_mode(&host.conn, "on").unwrap();
    let args = r#"{"model": "test-model", "tools_enabled": true, "tool_profile": "full", "persist": true, "system_prompt_kind": "raw", "system_prompt": "Use tools.", "messages": [{"role": "user", "content": "hello"}]}"#;
    Worker::new(turn(&provider, &registry, args)).run(&mut host);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
    // The answer the user saw, every leg of it (a26567dfa).
    let saved: String = host
        .conn
        .query_row(
            "SELECT content FROM ai_chat_messages WHERE role = 'assistant'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, "Checking. All good.");
}

#[test]
fn a_call_the_consent_card_cannot_describe_is_refused_before_any_card() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call_with(
                    "bad",
                    "ui_transfers_components_apply",
                    r#"{"action": ["a"]}"#,
                )],
                None,
            ),
            answer("Sorry."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    // No consent card; the model gets the validation result and the turn
    // goes on (b2c0d9447).
    assert!(!host
        .kinds()
        .contains(&"ai.chat.tool_consent_required".to_owned()));
    let call = host
        .records
        .iter()
        .find(|record| get(record, "kind") == Some(&s("ai.chat.tool_call")))
        .unwrap();
    assert_eq!(
        get(get(call, "data").unwrap(), "needs_consent"),
        Some(&Value::Bool(false))
    );
    let result = host.result("bad");
    assert_eq!(get(&result, "reason"), Some(&s("validation")));
    assert_eq!(
        get(&result, "message"),
        Some(&s("Custody component review action is unsupported"))
    );
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
}

#[test]
fn the_assistant_graph_read_never_asks_for_a_backend_lookup() {
    // The desktop's automatic wallet-backend lookup and the explicit public
    // lookup are desktop-only: the AI tool refuses either flag before any
    // read, and its plain read passes the transaction alone.
    let provider = ScriptedProvider::new().unwrap();
    let call = |id: &str, args: &str| function_call_with(id, "ui_transactions_graph", args);
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[
                    call(
                        "auto",
                        r#"{"transaction": "t1", "lookup": "wallet_backend"}"#,
                    ),
                    call(
                        "explicit",
                        r#"{"transaction": "t1", "allowPublicLookup": true}"#,
                    ),
                    call("plain", r#"{"transaction": "t1"}"#),
                ],
                None,
            ),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, TOOLS)).run(&mut host);
    for id in ["auto", "explicit"] {
        assert_eq!(
            get(&host.result(id), "reason"),
            Some(&s("validation")),
            "{id}"
        );
    }
    let reads = host.reads.log.entries();
    assert_eq!(
        reads,
        vec![(
            "read:ui.transactions.graph".to_owned(),
            dict([("transaction", s("t1"))])
        )]
    );
}

#[test]
fn every_tool_is_offered_unless_the_caller_narrows_it() {
    // #684: the default profile is `full`.
    assert_eq!(validate(&load(PLAIN)).unwrap().tool_profile, "full");
    let scoped = r#"{"model": "m", "tool_profile": "scoped", "messages": [{"role": "user", "content": "hi"}]}"#;
    assert_eq!(validate(&load(scoped)).unwrap().tool_profile, "scoped");
    // An absent permission mode asks for every change.
    assert_eq!(validate(&load(PLAIN)).unwrap().permission_mode, "approval");
    let auto = r#"{"model": "m", "permission_mode": "auto", "messages": [{"role": "user", "content": "hi"}]}"#;
    assert_eq!(validate(&load(auto)).unwrap().permission_mode, "auto");
    let bad = r#"{"model": "m", "permission_mode": "yolo", "messages": [{"role": "user", "content": "hi"}]}"#;
    let Err(error) = validate(&load(bad)) else {
        panic!("an unknown mode is refused")
    };
    assert_eq!(
        error.message,
        "ai.chat permission_mode must be approval, auto, or full_access"
    );
}

fn approvals(host: &Host, call_id: &str) -> Vec<Value> {
    host.records
        .iter()
        .filter(|record| get(record, "kind") == Some(&s("ai.chat.tool_call")))
        .map(|record| get(record, "data").unwrap())
        .filter(|data| get(data, "call_id") == Some(&s(call_id)))
        .map(|data| get(data, "approval").cloned().unwrap_or(Value::Null))
        .collect()
}

#[test]
fn maintenance_respects_the_book_policy_in_auto_and_force_still_asks() {
    for (mode, args, expected) in [
        ("auto", "{}", "auto"),
        ("auto", r#"{"sync":"never"}"#, "auto"),
        ("auto", r#"{"sync":"if_enabled"}"#, "auto"),
        ("auto", r#"{"sync":"always"}"#, "required"),
        ("approval", r#"{"sync":"never"}"#, "required"),
        ("approval", r#"{"sync":"if_enabled"}"#, "required"),
        ("full_access", r#"{"sync":"always"}"#, "full_access"),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    &[function_call_with("refresh", "ui_maintenance_run", args)],
                    None,
                ),
                answer("ok"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.on_record = Some(answer_consent(&registry, "refresh", "deny"));
        let turn = turn(&provider, &registry, TOOLS);
        turn.chat.consent.set_permission_mode(mode);
        Worker::new(turn).run(&mut host);
        assert_eq!(
            approvals(&host, "refresh").first(),
            Some(&s(expected)),
            "{mode} {args}"
        );
        assert_eq!(
            host.kinds()
                .contains(&"ai.chat.tool_consent_required".to_owned()),
            expected == "required",
            "{mode} {args}"
        );
        if expected == "required" {
            assert_eq!(
                get(&consent_card(&host, "refresh"), "egresses"),
                Some(&Value::Bool(!args.contains("never")))
            );
        }
    }
}

#[test]
fn a_permission_mode_approves_without_asking() {
    // `auto` approves a reversible tool that stays on this machine;
    // `full_access` approves a network tool too (#684).
    for (mode, call, tool, approval) in [
        ("auto", "call_mut", "ui_journals_process", "auto"),
        ("full_access", "call_sync", "ui_wallets_sync", "full_access"),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![responses(&[function_call(call, tool)], None), answer("ok")],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let args = TOOLS.replace(
            r#""tool_profile": "full","#,
            &format!(r#""tool_profile": "full", "permission_mode": "{mode}","#),
        );
        let turn = turn(&provider, &registry, &args);
        turn.chat.consent.set_permission_mode(mode);
        Worker::new(turn).run(&mut host);
        assert!(!host
            .kinds()
            .contains(&"ai.chat.tool_consent_required".to_owned()));
        assert_eq!(approvals(&host, call), [s(approval), s(approval)], "{mode}");
    }
    // `auto` still asks for a tool that leaves the machine.
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_sync", "ui_wallets_sync")], None),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let turn = turn(&provider, &registry, TOOLS);
    turn.chat.consent.set_permission_mode("auto");
    Worker::new(turn).run(&mut host);
    let card = host
        .records
        .iter()
        .find(|record| get(record, "kind") == Some(&s("ai.chat.tool_consent_required")))
        .map(|record| get(record, "data").unwrap().clone())
        .unwrap();
    assert_eq!(get(&card, "egresses"), Some(&Value::Bool(true)));
    assert_eq!(get(&card, "reversible"), Some(&Value::Bool(false)));
    assert_eq!(get(&card, "can_allow_session"), Some(&Value::Bool(true)));
    assert_eq!(approvals(&host, "call_sync"), [s("required")]);
}

#[test]
fn switching_modes_cancels_a_waiting_call() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_mut", "ui_journals_process")], None),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let turn = turn(&provider, &registry, TOOLS);
    let chat = std::sync::Arc::clone(&turn.chat);
    let switching = registry.clone();
    let switcher = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while chat.consent.waiting() == 0 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            switching.cancel_if_mode_changed(KEY, "approval"),
            Some(false)
        );
        switching.cancel_if_mode_changed(KEY, "auto")
    });
    Worker::new(turn).run(&mut host);
    assert_eq!(switcher.join().unwrap(), Some(true));
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
    assert_eq!(approvals(&host, "call_mut"), [s("required")]);
    // An unknown chat is not found.
    assert_eq!(registry.cancel_if_mode_changed("nobody", "auto"), None);
}

#[test]
fn failed_turn_keeps_committed_actions_without_a_restore_point() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("write", "ui_journals_process")], None),
            Reply::json(401, r#"{"error":{"message":"provider failed"}}"#),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    history::set_history_mode(&host.conn, "on").unwrap();
    host.on_record = Some(answer_consent(&registry, "write", "allow_once"));
    let request = turn(
        &provider,
        &registry,
        r#"{"model":"m","tools_enabled":true,"tool_profile":"full","persist":"auto","messages":[{"role":"user","content":"process"}]}"#,
    );
    Worker::new(request).run(&mut host);
    let last = host.records.last().unwrap();
    assert_eq!(get(last, "kind"), Some(&s("error")));
    let data = get(last, "data").unwrap();
    let Some(Value::Str(id)) = get(data, "session_id") else {
        panic!()
    };
    let saved = history::get_session(&host.conn, "p1", id, true).unwrap();
    let Some(Value::List(messages)) = get(&saved, "messages") else {
        panic!()
    };
    for source in [data, messages.last().unwrap()] {
        let p = get(source, "provenance").unwrap();
        assert_eq!(
            get(p, "write_actions"),
            Some(&load(r#"[{"tool":"ui.journals.process"}]"#))
        );
        assert!(get(p, "restore_point").is_none());
    }
}

#[test]
fn recovered_session_keeps_its_diagnostics_and_grant_but_only_the_branch_prefix() {
    use kassiber_ai::failures::{visible, Viewer};
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[
                    function_call("write", "ui_journals_process"),
                    function_call_with(
                        "bad",
                        "ui_journals_quarantine",
                        r#"{"limit":5,"bogus":true}"#,
                    ),
                ],
                None,
            ),
            Reply::json(401, r#"{"error":{"message":"provider failed"}}"#),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.encrypted = true;
    host.on_record = Some(answer_consent(&registry, "write", "allow_session"));
    let mut request = turn(
        &provider,
        &registry,
        r#"{"model":"m","tools_enabled":true,
        "tool_profile":"full","persist":true,"seed_history":true,"seed_count":2,
        "messages":[{"role":"user","content":"original"},{"role":"assistant","content":"ok"},
        {"role":"user","content":"private"},{"role":"assistant","content":"private"},
        {"role":"user","content":"process"}]}"#,
    );
    kassiber_envelope::set(&mut request.state, "restore_point", s("local"));
    let binding =
        kassiber_ai::chat::turn::recipient(&request.provider, &request.validated, &request.state);
    Worker::new(request).run(&mut host);
    let last = host.records.last().unwrap();
    assert_eq!(get(last, "kind"), Some(&s("error")));
    let Some(Value::Str(id)) = get(get(last, "data").unwrap(), "session_id") else {
        panic!()
    };
    let saved = history::get_session(&host.conn, "p1", id, true).unwrap();
    assert!(dumps(&saved).contains("original") && !dumps(&saved).contains("\"private\""));
    let session = id.as_str().unwrap();
    let viewer = Viewer::Chat {
        turn: None,
        session: Some(session.to_owned()),
    };
    assert_eq!(visible("/unused", "w1", "p1", &viewer).len(), 1);
    assert!(registry
        .register(None, Some(&format!("{binding}:{session}")))
        .consent
        .has_session_allow("ui.journals.process", false));
}

#[test]
fn an_allow_for_this_chat_carries_to_the_next_turn() {
    let registry = ActiveChats::default();
    let allowed: std::collections::HashSet<String> =
        ["ui.journals.process".to_owned()].into_iter().collect();
    registry.remember_session_allows(Some("session-1"), &allowed);
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("call_mut", "ui_journals_process")], None),
            answer("ok"),
        ],
    );
    let mut host = Host::new();
    let mut turn = turn(&provider, &registry, TOOLS);
    turn.chat = registry.register(Some(KEY), Some("session-1"));
    Worker::new(turn).run(&mut host);
    assert!(!host
        .kinds()
        .contains(&"ai.chat.tool_consent_required".to_owned()));
    assert_eq!(approvals(&host, "call_mut"), [s("session"), s("session")]);
}

/// A turn on a CLI proxy provider, as `internal.ai.chat.provider` resolves
/// it: the chat model's format pinned from the saved model list, off this
/// device, with full agent access.
fn proxy_turn(
    provider: &ScriptedProvider,
    registry: &ActiveChats,
    format: &str,
    args: &str,
) -> Turn {
    let validated = validate(&load(args)).unwrap();
    Turn {
        key: Some(KEY.into()),
        provider: ProviderSnapshot::from_value(&dict([
            ("name", s("cli-proxy")),
            ("base_url", s(&provider.base_url())),
            ("api_key", s("sk-proxy")),
            ("kind", s("cli_proxy")),
            ("api_format", s(format)),
            ("detected_api_format", Value::Null),
            ("cli_proxy", Value::Bool(true)),
            ("on_device", Value::Bool(false)),
            ("full_access", Value::Bool(true)),
        ])),
        validated,
        state: dict([
            ("provider_kind", s("cli_proxy")),
            ("provider_on_device", Value::Bool(false)),
            ("provider_full_access", Value::Bool(true)),
            ("scope_workspace_id", s("w1")),
            ("scope_profile_id", s("p1")),
        ]),
        data_root: "/unused".into(),
        chat: registry.register(Some(KEY), None),
        registry: registry.clone(),
        gate: online(),
        locate: kassiber_ai::broker::default_locate(),
        consent_timeout: Some(Duration::from_millis(300)),
    }
}

fn chat_completions_call(call_id: &str, name: &str) -> Reply {
    chat_completions_call_with_args(call_id, name, "{}")
}

fn chat_completions_call_with_args(call_id: &str, name: &str, args: &str) -> Reply {
    let args = dumps(&s(args));
    let call = format!(
        r#"{{"choices":[{{"index":0,"delta":{{"role":"assistant","tool_calls":[{{"index":0,"id":"{call_id}","type":"function","function":{{"name":"{name}","arguments":{args}}}}}]}},"finish_reason":null}}]}}"#
    );
    let finish = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#;
    Reply::sse(&[call.as_str(), finish], true)
}

fn chat_completions_answer(text: &str) -> Reply {
    let delta = format!(
        r#"{{"choices":[{{"index":0,"delta":{{"role":"assistant","content":{}}},"finish_reason":null}}]}}"#,
        dumps(&s(text))
    );
    let finish = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#;
    Reply::sse(&[delta.as_str(), finish], true)
}

const PROXY_TOOLS: &str = r#"{"model": "claude-sonnet-5-5", "tools_enabled": true, "tool_profile": "full", "system_prompt_kind": "raw", "system_prompt": "Use tools.", "options": {"reasoning_effort": "xhigh"}, "messages": [{"role": "user", "content": "process the journals"}]}"#;

#[test]
fn chat_completions_can_calculate_then_request_a_reviewed_write() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "chat/completions",
        vec![
            chat_completions_call_with_args(
                "calc",
                "execute_javascript",
                r#"{"input":"none","body":"return decimal.div('40000000000','645467',2)"}"#,
            ),
            chat_completions_call("call_mut", "ui_journals_process"),
            chat_completions_answer("Processed."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "call_mut", "allow_once"));
    Worker::new(proxy_turn(&provider, &registry, "chat_completions",
        r#"{"model":"test-model","tools_enabled":true,"tool_profile":"full","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate the rate, then process the journals."}]}"#
    )).run(&mut host);
    let bodies = provider.bodies("chat/completions");
    assert_eq!(bodies.len(), 3);
    let body = load(std::str::from_utf8(&bodies[1]).unwrap());
    let Some(Value::List(messages)) = get(&body, "messages") else {
        panic!()
    };
    let result = messages.last().unwrap();
    assert_eq!(get(result, "role"), Some(&s("tool")));
    assert_eq!(get(result, "tool_call_id"), Some(&s("calc")));
    assert!(dumps(result).contains("61970.64"));
    assert!(host
        .kinds()
        .contains(&"ai.chat.tool_consent_required".into()));
    assert_eq!(
        host.reads.log.operations(),
        ["mutate:ui.journals.process:ai_tool"]
    );
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
}

#[test]
fn a_cli_proxy_chat_asks_consent_and_writes_through_chat_completions() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "chat/completions",
        vec![
            chat_completions_call("call_mut", "ui_journals_process"),
            chat_completions_answer("Processed."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "call_mut", "allow_once"));
    Worker::new(proxy_turn(
        &provider,
        &registry,
        "chat_completions",
        PROXY_TOOLS,
    ))
    .run(&mut host);
    assert!(host
        .kinds()
        .contains(&"ai.chat.tool_consent_required".into()));
    assert_eq!(
        get(&host.result("call_mut"), "ok"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        host.reads.log.operations(),
        ["mutate:ui.journals.process:ai_tool"]
    );
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
    // Every leg went to the model's format, never the Responses API, with
    // the proxy's own effort level and the key.
    let requests = provider.requests();
    assert!(requests.iter().all(|r| r.path == "/v1/chat/completions"));
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].authorization.as_deref(),
        Some("Bearer sk-proxy")
    );
    for body in provider.bodies("chat/completions") {
        let body = load(&String::from_utf8_lossy(&body));
        assert_eq!(get(&body, "reasoning_effort"), Some(&s("xhigh")));
        assert_eq!(get(&body, "store"), Some(&Value::Bool(false)));
    }
}

#[test]
fn auto_sharing_addresses_shows_the_range_and_waits_for_consent() {
    let provider = ScriptedProvider::new().unwrap();
    let args = r#"{"wallet":"cold","branch":1,"index":87,"count":12}"#;
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call_with("range", "ui_wallets_addresses", args)],
                None,
            ),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "range", "deny"));
    let task = turn(&provider, &registry, TOOLS);
    task.chat.consent.set_permission_mode("auto");
    Worker::new(task).run(&mut host);
    let card = consent_card(&host, "range");
    assert_eq!(get(&card, "can_allow_session"), Some(&Value::Bool(false)));
    let mut expected = load(args);
    kassiber_envelope::set(&mut expected, "provider", s("tool-local"));
    assert_eq!(get(&card, "arguments_preview"), Some(&expected));
    let summary = kassiber_envelope::py_str(get(&card, "summary").unwrap());
    for detail in ["cold", "change", "87", "12", "balances", "tool-local"] {
        assert!(summary.contains(detail), "{summary}");
    }
    assert_eq!(
        get(&host.result("range"), "reason"),
        Some(&s("user_denied"))
    );
}

#[test]
fn sharing_signers_waits_for_each_answer_in_approval_and_auto() {
    for (mode, name, args, id) in [
        (
            "auto",
            "ui_transactions_signatures",
            r#"{"transaction":"payment-7"}"#,
            "payment-7",
        ),
        (
            "auto",
            "ui_wallets_signers",
            r#"{"wallet":"treasury"}"#,
            "treasury",
        ),
        (
            "approval",
            "ui_wallets_signers",
            r#"{"wallet":"treasury"}"#,
            "treasury",
        ),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call_with("signers", name, args)], None),
                answer("ok"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.on_record = Some(answer_consent(&registry, "signers", "deny"));
        let mut task = turn(&provider, &registry, TOOLS);
        task.validated.permission_mode = mode;
        task.chat.consent.set_permission_mode(mode);
        Worker::new(task).run(&mut host);
        let card = consent_card(&host, "signers");
        assert!(host.reads.log.operations().is_empty());
        assert_eq!(get(&card, "can_allow_session"), Some(&Value::Bool(false)));
        let summary = kassiber_envelope::py_str(get(&card, "summary").unwrap());
        assert_eq!(
            get(get(&card, "arguments_preview").unwrap(), "provider"),
            Some(&s("tool-local"))
        );
        for detail in [
            id,
            "names",
            "provider",
            "tool-local",
            "required signatures",
            "total keys",
            "source",
            "time",
        ] {
            assert!(summary.contains(detail), "{summary}");
        }
        assert_eq!(
            get(&host.result("signers"), "reason"),
            Some(&s("user_denied"))
        );
    }
}

#[test]
fn approved_signer_read_shares_the_rule_with_the_named_provider() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call_with(
                    "signers",
                    "ui_wallets_signers",
                    r#"{"wallet":"treasury"}"#,
                )],
                None,
            ),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    host.on_record = Some(answer_consent(&registry, "signers", "allow_once"));
    let mut task = turn(&provider, &registry, TOOLS);
    task.validated.permission_mode = "auto";
    task.validated.private = true;
    task.provider.full_access = true;
    task.chat.consent.set_permission_mode("auto");
    Worker::new(task).run(&mut host);
    let card = consent_card(&host, "signers");
    assert_eq!(
        get(get(&card, "arguments_preview").unwrap(), "provider"),
        Some(&s("tool-local"))
    );
    assert_eq!(host.reads.log.operations(), ["read:ui.wallets.signers"]);
    assert_eq!(
        host.kinds()
            .iter()
            .filter(|k| *k == "ai.chat.tool_consent_required")
            .count(),
        1
    );
    let bodies = provider.bodies("responses");
    assert_eq!(bodies.len(), 2);
    assert!(!String::from_utf8_lossy(&bodies[0]).contains("secret-contact"));
    let reply = String::from_utf8_lossy(&bodies[1]);
    for field in ["secret-contact", "required", "total"] {
        assert!(reply.contains(field), "{field}");
    }
}

#[test]
fn auto_still_requires_each_account_group_decision() {
    for (name, args, warning) in [
        (
            "ui_wallets_groups_dissolve",
            r#"{"group":"existing","revision":"reviewed","expected_input_version":1}"#,
            "all memberships",
        ),
        (
            "ui_wallets_groups_save",
            r#"{"members":["one","two"],"label":"Family","revision":"reviewed","expected_input_version":1}"#,
            "any book in this project database",
        ),
        (
            "ui_wallets_groups_save",
            r#"{"group":"existing","members":["one","two"],"label":"Family","revision":"reviewed","expected_input_version":1}"#,
            "Omitted accounts leave the group",
        ),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call_with("group", name, args)], None),
                answer("ok"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.on_record = Some(answer_consent(&registry, "group", "deny"));
        let task = turn(&provider, &registry, TOOLS);
        task.chat.consent.set_permission_mode("auto");
        Worker::new(task).run(&mut host);
        assert_eq!(approvals(&host, "group"), [s("required")], "{name}");
        let card = consent_card(&host, "group");
        assert_eq!(get(&card, "can_allow_session"), Some(&Value::Bool(false)));
        let summary = kassiber_envelope::py_str(get(&card, "summary").unwrap());
        assert!(summary.contains(warning), "{summary}");
        assert_eq!(
            get(&host.result("group"), "reason"),
            Some(&s("user_denied"))
        );
    }
}

#[test]
fn auto_still_shows_recomputed_workbook_confirmations() {
    for name in [
        "ui_chat_files_wallets_apply",
        "ui_chat_files_reference_apply",
    ] {
        let provider = ScriptedProvider::new().unwrap();
        let args = r#"{"file":"file-1","plan_digest":"recomputed"}"#;
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call_with("call_book", name, args)], None),
                answer("ok"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.on_record = Some(answer_consent(&registry, "call_book", "deny"));
        let mut task = turn(&provider, &registry, TOOLS);
        kassiber_envelope::set(
            &mut task.state,
            "chat_files",
            load(
                r#"[{"id":"file-1","kind":"delimited","filename":"old.csv","source_file":"/unused/old.csv","new":true}]"#,
            ),
        );
        task.chat.consent.set_permission_mode("auto");
        Worker::new(task).run(&mut host);
        let card = consent_card(&host, "call_book");
        assert_eq!(get(&card, "can_allow_session"), Some(&Value::Bool(false)));
        let preview = get(&card, "arguments_preview").unwrap();
        assert_eq!(get(preview, "status"), Some(&s("ready")));
        assert_eq!(get(get(preview, "plan").unwrap(), "source"), Some(&s("C2")));
        assert_eq!(
            get(&host.result("call_book"), "reason"),
            Some(&s("user_denied"))
        );
    }
}

#[test]
fn extension_handoff_uses_only_the_current_request_without_tools_or_provider() {
    let provider = ScriptedProvider::new().unwrap();
    let registry = ActiveChats::default();
    for message in [
        "/extension Print invoices",
        "Make me an extension for invoice totals",
        "/extension password=hunter2",
    ] {
        let mut host = Host::new();
        let args = r#"{"model":"test-model","tools_enabled":true,"messages":[{"role":"user","content":"private history"},{"role":"assistant","content":"private previous answer"},{"role":"user","content":"MESSAGE"}]}"#.replace("MESSAGE", message);
        let mut request = turn(&provider, &registry, &args);
        request.provider.kind = Some("remote".into());
        request.validated.screen_context = Some(dict([("route", s("private screen"))]));
        Worker::new(request).run(&mut host);
        assert!(provider.requests().is_empty());
        assert!(host.reads.log.operations().is_empty());
        assert_eq!(host.kinds(), ["ai.chat.status", "ai.chat.delta", "ai.chat"]);
        let delta = get(get(&host.records[1], "data").unwrap(), "delta").unwrap();
        let Some(Value::Str(answer)) = get(delta, "content") else {
            panic!()
        };
        let answer = answer.as_str().unwrap();
        assert!(!answer.contains("private history") && !answer.contains("private previous answer"));
        assert!(!answer.contains("hunter2"));
        if !message.contains("hunter2") {
            assert!(answer.ends_with(
                &kassiber_ai::authoring::prompt(message.trim_start_matches("/extension ")).unwrap()
            ));
        }
        let provenance = get(host.terminal(), "provenance").unwrap();
        let receipt = get(provenance, "privacy_receipt").unwrap();
        assert_eq!(get(receipt, "remote_provider"), Some(&Value::Bool(false)));
        assert_eq!(get(receipt, "screen_route"), Some(&Value::Null));
        assert_eq!(get(receipt, "egress_records"), Some(&Value::from(0)));
        assert_eq!(
            get(provenance, "local_response"),
            Some(&s("extension_authoring"))
        );
    }
}

#[test]
fn cancelling_the_local_extension_reply_ends_the_turn_as_cancelled() {
    let provider = ScriptedProvider::new().unwrap();
    let registry = ActiveChats::default();
    let cancelling = registry.clone();
    let mut host = Host::new();
    host.on_record = Some(Box::new(move |record| {
        if get(record, "kind") == Some(&s("ai.chat.delta")) {
            cancelling.cancel(KEY);
        }
    }));
    let args = r#"{"model":"test-model","tools_enabled":true,"messages":[{"role":"user","content":"/extension Split sats"}]}"#;
    Worker::new(turn(&provider, &registry, args)).run(&mut host);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
    assert!(provider.requests().is_empty());
}

#[test]
fn raw_chat_does_not_intercept_extension_requests() {
    let provider = ScriptedProvider::new().unwrap();
    provider.queue("POST", "responses", vec![answer("raw answer")]);
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider, &registry, r#"{"model":"test-model","system_prompt_kind":"raw","system_prompt":"Reply briefly.","messages":[{"role":"user","content":"Make me an extension for invoices"}]}"#)).run(&mut host);
    assert_eq!(provider.requests().len(), 1);
    assert!(get(
        get(host.terminal(), "provenance").unwrap(),
        "local_response"
    )
    .is_none());
}

#[test]
fn language_and_wording_never_choose_the_permission_or_catalog() {
    let provider = ScriptedProvider::new().unwrap();
    let registry = ActiveChats::default();
    let mut previous = None;
    for prompt in [
        "How many unpriced transactions? Only counts. Do not edit. No network.",
        "Nichts ändern. Keine Einzelbuchungen. Nur lokal prüfen.",
        "Ne change rien.",
        "書き込まないでください。",
        "Explain the phrase 'do not read my book'.",
        "Show my books.",
    ] {
        provider.queue("POST", "responses", vec![answer("done")]);
        let mut host = Host::new();
        let args = r#"{"model":"test-model","permission_mode":"full_access","tools_enabled":true,"tool_profile":"scoped","messages":[{"role":"user","content":"earlier message"},{"role":"assistant","content":"earlier answer"},{"role":"user","content":"QUESTION"}]}"#.replace("QUESTION",prompt);
        let request = turn(&provider, &registry, &args);
        assert!(!request.validated.private);
        Worker::new(request).run(&mut host);
        assert!(host.reads.log.operations().is_empty());
        let requests = provider.requests();
        let raw = std::str::from_utf8(&requests.last().unwrap().body).unwrap();
        assert!(raw.contains("earlier answer"));
        let body = kassiber_pytext::loads(raw).unwrap();
        // Static tool guidance belongs in the system instructions, not
        // in an extra message attributed to this user.
        assert!(dumps(get(&body, "instructions").unwrap()).contains("view=price_count"));
        let Some(Value::List(input)) = get(&body, "input") else {
            panic!("input")
        };
        assert_eq!(input.len(), 3);
        assert_eq!(get(input.last().unwrap(), "content"), Some(&s(prompt)));
        let tools = get(&body, "tools").unwrap().clone();
        assert!(dumps(&tools).contains("price_count"));
        assert!(dumps(&tools).contains("ui_transactions_metadata_update"));
        if let Some(expected) = previous.replace(tools.clone()) {
            assert_eq!(tools, expected)
        }
    }
}

#[test]
fn private_sharing_requires_a_fresh_decision_in_auto() {
    for decision in ["deny", "allow_once", "allow_session"] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    &[
                        function_call("first", "status"),
                        function_call("next", "status"),
                    ],
                    None,
                ),
                answer("done"),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let answering = registry.clone();
        host.on_record = Some(Box::new(move |record| {
            if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
                let card = get(record, "data").unwrap();
                assert_eq!(get(card, "name"), Some(&s("ai.share_result")));
                assert_eq!(get(card, "can_allow_session"), Some(&Value::Bool(false)));
                assert!(dumps(card).contains("active-book-label"));
                let id = kassiber_envelope::py_str(get(card, "call_id").unwrap());
                assert!(answering.record_consent(
                    KEY,
                    &id,
                    if id.ends_with("-0-0") {
                        decision
                    } else {
                        "deny"
                    }
                ));
            }
        }));
        let args = TOOLS.replacen('{', r#"{"sharing":"private","#, 1);
        let mut request = turn(&provider, &registry, &args);
        assert!(!request.validated.keeps_provider_session());
        request.chat.consent.set_permission_mode("auto");
        request.validated.screen_context = Some(load(
            r#"{"route":"/transactions","entity_id":"canary-screen"}"#,
        ));
        kassiber_envelope::set(
            &mut request.state,
            "chat_files",
            load(
                r#"[{"kind":"image","filename":"canary-image.png","label":"canary-label","id":"file-1","source_file":"/unused"}]"#,
            ),
        );
        Worker::new(request).run(&mut host);
        assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
        assert!(dumps(&host.result("next")).contains("active-book-label"));
        let denied = host
            .records
            .iter()
            .filter(|r| get(r, "kind") == Some(&s("ai.chat.tool_result")))
            .filter_map(|r| get(r, "data"))
            .find(|r| get(r, "shared") == Some(&Value::Bool(false)))
            .expect("second disclosure denied");
        assert_eq!(get(denied, "reason"), Some(&s("user_denied")));
        let bodies = provider.bodies("responses");
        assert_eq!(bodies.len(), 2);
        for body in &bodies {
            assert!(!String::from_utf8_lossy(body).contains("canary-"));
        }
        let followup = String::from_utf8_lossy(&bodies[1]);
        assert_eq!(
            followup.matches("active-book-label").count(),
            usize::from(decision != "deny")
        );
        assert!(followup.contains("sharing_declined"));
    }
}

#[test]
fn general_help_does_not_open_the_book() {
    for prompt in [
        "Please explain again.",
        "What is cost basis?",
        "How does chat history work?",
        "What model am I currently using?",
        "Was ist eine Steuererklärung?",
    ] {
        let message = dict([("role", s("user")), ("content", s(prompt))]);
        assert!(
            kassiber_ai::planner::planned_auto_reads(Some("kassiber"), &[message]).is_empty(),
            "{prompt}"
        );
    }
    assert!(validate(&load(&TOOLS.replacen('{', r#"{"sharing":"unknown","#, 1))).is_err());
}

#[test]
fn auto_shares_the_wallet_list_only_with_an_unrestricted_provider() {
    for mode in ["approval", "full_access"] {
        let args = TOOLS.replacen(
            '{',
            &format!(r#"{{"permission_mode":"{mode}","sharing":"book","#),
            1,
        );
        assert!(validate(&load(&args)).is_err());
    }
    for (mode, full, sharing, persist, automatic) in [
        ("auto", true, None, false, true),
        ("auto", true, Some("book"), true, true),
        ("auto", true, Some("private"), false, false),
        ("auto", false, Some("book"), false, false),
        ("approval", true, None, true, false),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        let registry = ActiveChats::default();
        let mut host = Host::new();
        host.encrypted = true;
        let answering = registry.clone();
        host.on_record = Some(Box::new(move |record| {
            if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
                let card = get(record, "data").unwrap();
                assert_eq!(get(card, "can_allow_session"), Some(&Value::Bool(false)));
                let id = kassiber_envelope::py_str(get(card, "call_id").unwrap());
                assert!(answering.record_consent(KEY, &id, "deny"));
            }
        }));
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call("wallets", "ui_wallets_list")], None),
                answer("done"),
            ],
        );
        let mut args = load(TOOLS);
        kassiber_envelope::set(&mut args, "permission_mode", s(mode));
        if let Some(value) = sharing {
            kassiber_envelope::set(&mut args, "sharing", s(value));
        }
        let mut request = turn(&provider, &registry, &dumps(&args));
        request.provider.full_access = full;
        request.provider.on_device = false;
        request.validated.bind_provider(&request.provider);
        assert!(request.validated.private);
        request.validated.persist = Value::Bool(persist);
        request.chat.consent.set_permission_mode(mode);
        Worker::new(request).run(&mut host);
        assert_eq!(
            host.kinds()
                .iter()
                .filter(|k| *k == "ai.chat.tool_consent_required")
                .count(),
            usize::from(!automatic),
            "{mode} {full} {sharing:?}"
        );
        let bodies = provider.bodies("responses");
        assert_eq!(bodies.len(), 2);
        let sent = String::from_utf8_lossy(&bodies[1]);
        assert_eq!(
            sent.contains("local-vault"),
            automatic,
            "{mode} {full} {sharing:?}"
        );
    }
}

#[test]
fn grant_scope_changes_with_recipient_or_sharing() {
    let provider = ScriptedProvider::new().unwrap();
    let mut request = turn(&provider, &ActiveChats::default(), TOOLS);
    let binding =
        |r: &Turn| kassiber_ai::chat::turn::recipient(&r.provider, &r.validated, &r.state);
    let old = binding(&request);
    request.validated.private = true;
    assert_ne!(old, binding(&request));
    request.validated.private = false;
    request.provider.full_access = true;
    assert_ne!(old, binding(&request));
    request.provider.full_access = false;
    request.provider.base_url.push_str("/changed");
    assert_ne!(old, binding(&request));
}

#[test]
fn private_continuation_requires_an_explicit_request_on_the_same_branch() {
    let provider = ScriptedProvider::new().unwrap();
    let registry = ActiveChats::default();
    let mut host = Host::new();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("private-call", "ui_report_blockers")], None),
            answer("new"),
            answer("other"),
            answer("continued"),
        ],
    );
    let first = TOOLS.replacen(
        '{',
        r#"{"sharing":"private","conversation_id":"first","tool_loop_max_iterations":1,"#,
        1,
    );
    Worker::new(turn(&provider, &registry, &first)).run(&mut host);
    assert_eq!(
        get(host.terminal(), "finish_reason"),
        Some(&s("tool_loop_max_iterations"))
    );
    for (id, resume) in [("first", false), ("second", true), ("first", true)] {
        let args = first.replace("first", id).replace(
            "]}",
            &format!(r#",{{"role":"user","content":"continue"}}],"resume_work":{resume}}}"#),
        );
        Worker::new(turn(&provider, &registry, &args)).run(&mut host);
        let wire = String::from_utf8(provider.bodies("responses").last().unwrap().clone()).unwrap();
        assert_eq!(
            wire.contains("stopped at its round limit"),
            id == "first" && resume
        );
        assert!(!wire.contains("private-call"));
    }
}

#[test]
fn inspecting_a_statement_is_confined_to_new_files_even_with_full_access() {
    let provider = ScriptedProvider::new().unwrap();
    let registry = ActiveChats::default();
    let mut host = Host::new();

    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call_with(
                    "reader",
                    "ui_wallets_read_document",
                    r#"{"file":"file-1"}"#,
                )],
                None,
            ),
            answer("Skipped"),
        ],
    );
    let args = r#"{"model":"test-model","permission_mode":"full_access","tools_enabled":true,"inspect_files":true,"messages":[{"role":"user","content":"canary-old-message"},{"role":"assistant","content":"canary-answer"},{"role":"user","content":"Check this statement."}]}"#;
    for flag in ["analyze_tables", "resume_work"] {
        assert!(validate(&load(&args.replacen(
            '{',
            &format!(r#"{{"{flag}":true,"#),
            1
        )))
        .is_err());
    }
    let mut task = turn(&provider, &registry, args);
    task.chat.consent.set_permission_mode("full_access");
    kassiber_envelope::set(
        &mut task.state,
        "chat_files",
        load(
            r#"[{"id":"file-1","kind":"pdf","filename":"canary-new.pdf","source_file":"/unused/canary.pdf","new":true},{"id":"file-2","kind":"delimited","filename":"canary-old.csv","new":false}]"#,
        ),
    );
    Worker::new(task).run(&mut host);
    assert_eq!(
        approvals(&host, "reader"),
        [s("full_access"), s("full_access")]
    );
    assert!(!host
        .records
        .iter()
        .any(|r| get(r, "kind") == Some(&s("ai.chat.tool_consent_required"))));
    let bodies = provider.bodies("responses");
    assert_eq!(bodies.len(), 2);
    for body in bodies {
        let wire = String::from_utf8(body).unwrap();
        assert!(!wire.contains("canary") && !wire.contains("file-2"));
        assert!(wire.contains("file-1 (PDF)"));
        let request = load(&wire);
        let Some(Value::List(tools)) = get(&request, "tools") else {
            panic!()
        };
        assert_eq!(tools.len(), 1);
        assert_eq!(get(&tools[0], "name"), Some(&s("ui_wallets_read_document")));
    }
}

#[test]
fn ordinary_chat_can_choose_local_signing_rule_analysis() {
    for mode in ["approval", "auto", "full_access"] {
        let provider = ScriptedProvider::new().unwrap();
        let body = "const p=reads[0].wallets[0]; return [p.wallet,p.total-p.required,typeof process,typeof fetch,typeof require,typeof tools,p.signers]";
        let args = dumps(&dict([
            ("input", s("wallet_signing_rules")),
            ("body", s(body)),
        ]));
        let item = function_call_with("calc", "execute_javascript", &args);
        provider.queue("POST", "responses", vec![responses(&[item], None)]);
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let args = r#"{"model":"test-model","tools_enabled":true,"sharing":"private","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"How many keys can each wallet lose?"}]}"#;
        let mut task = turn(&provider, &registry, args);
        task.validated.permission_mode = mode;
        task.chat.consent.set_permission_mode(mode);
        Worker::new(task).run(&mut host);
        let terminal = host.terminal();
        assert_eq!(provider.requests().len(), 1);
        let request = String::from_utf8(provider.bodies("responses")[0].clone()).unwrap();
        assert!(request.contains("execute_javascript"));
        assert!(!host
            .kinds()
            .contains(&"ai.chat.tool_consent_required".to_owned()));
        let calls: Vec<_> = host
            .records
            .iter()
            .filter(|r| get(r, "kind") == Some(&s("ai.chat.tool_call")))
            .filter_map(|r| get(r, "data"))
            .filter(|d| get(d, "call_id") == Some(&s("code-W1")))
            .map(|d| {
                assert_eq!(get(d, "approval"), Some(&s("not_needed")));
                assert_eq!(get(d, "arguments"), Some(&Value::Dict(vec![])));
                get(d, "needs_consent") == Some(&Value::Bool(true))
            })
            .collect();
        assert_eq!(calls, [false]);
        for marker in ["local-id", "local-vault", "secret-contact"] {
            assert!(!request.contains(marker));
        }
        let body = load(&request);
        let Value::List(offered) = get(&body, "tools").unwrap() else {
            panic!()
        };
        assert!(offered.len() > 1);
        let result = dumps(terminal);
        assert!(!result.contains("secret-contact"));
        let receipt = get(get(terminal, "provenance").unwrap(), "privacy_receipt").unwrap();
        assert_eq!(
            get(receipt, "advertised_tool_count"),
            Some(&Value::from(offered.len()))
        );
        assert_eq!(get(receipt, "tools_denied"), Some(&Value::from(0)));
        assert_eq!(
            host.reads.log.operations(),
            ["read:ui.wallets.list", "read:ui.wallets.signers"]
        );
        assert!(
            result.contains("W1-K3") && result.contains("local-vault"),
            "{result}"
        );
        assert_eq!(result.matches("undefined").count(), 4);
        assert!(!host.kinds().iter().any(|k| k == "ai.chat.delta"));
    }
}

#[test]
fn cancelling_a_local_read_prevents_dispatch() {
    let provider = ScriptedProvider::new().unwrap();
    let item = function_call_with(
        "calc",
        "execute_javascript",
        r#"{"input":"wallet_signing_rules","body":"return 1"}"#,
    );
    provider.queue("POST", "responses", vec![responses(&[item], None)]);
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let cancelling = registry.clone();
    host.on_record = Some(Box::new(move |record| {
        if get(record, "kind") == Some(&s("ai.chat.tool_call")) {
            let d = get(record, "data").unwrap();
            if get(d, "name") == Some(&s("ui.wallets.signers")) {
                assert_eq!(get(d, "approval"), Some(&s("not_needed")));
                assert_eq!(get(d, "needs_consent"), Some(&Value::Bool(false)));
                cancelling.cancel(KEY);
            } else {
                assert_eq!(get(d, "approval"), Some(&s("not_needed")));
            }
        }
    }));
    let request = turn(
        &provider,
        &registry,
        r#"{"model":"test-model","tools_enabled":true,"permission_mode":"full_access","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Check quorum"}]}"#,
    );
    request.chat.consent.set_permission_mode("full_access");
    Worker::new(request).run(&mut host);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("cancelled")));
    assert_eq!(host.reads.log.operations(), ["read:ui.wallets.list"]);
    assert!(!host
        .kinds()
        .iter()
        .any(|k| k == "ai.chat.tool_consent_required"));
}

#[test]
fn local_calculation_failures_stay_out_of_saved_session_diagnostics() {
    use kassiber_ai::failures::{visible, Viewer};
    let provider = ScriptedProvider::new().unwrap();
    let item = function_call_with(
        "calc",
        "execute_javascript",
        r#"{"input":"book_reads","reads":[{"name":"ui_transactions_list","arguments":{"limit":46}}],"body":"return 1"}"#,
    );
    provider.queue("POST", "responses", vec![responses(&[item], None)]);
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let session = "local-read-failure";
    let mut task = turn(
        &provider,
        &registry,
        r#"{"model":"test-model","tools_enabled":true,"system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate locally"}]}"#,
    );
    task.validated.session_id = Some(session.into());
    Worker::new(task).run(&mut host);
    assert_eq!(host.reads.log.operations(), ["read:ui.transactions.list"]);
    assert!(get(host.records.last().unwrap(), "error").is_some());
    assert_eq!(provider.requests().len(), 1);
    let later = Viewer::Chat {
        turn: None,
        session: Some(session.to_owned()),
    };
    assert!(visible("/unused", "w1", "p1", &later).is_empty());
}

#[test]
fn arithmetic_errors_can_be_corrected_but_signing_analysis_is_local() {
    for (name, args, reads) in [
        (
            "execute_javascript",
            r#"{"input":"files","body":"return 1"}"#,
            false,
        ),
        // Even a caught ArrayBuffer allocation failure must not publish
        // a result. The host must remain able to handle other turns.
        (
            "execute_javascript",
            r#"{"input":"none","body":"try { new ArrayBuffer(512 * 1024 * 1024) } catch (_) { return 'partial' } return 'too large'"}"#,
            false,
        ),
        (
            "execute_javascript",
            r#"{"input":"wallet_signing_rules","body":"return tools.call('wallets_sync', {})"}"#,
            true,
        ),
        (
            "execute_javascript",
            r#"{"input":"wallet_signing_rules","body":"while(true) {}"}"#,
            true,
        ),
        (
            "execute_javascript",
            r#"{"input":"wallet_signing_rules","body":"return 'x'.repeat(9000)"}"#,
            true,
        ),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call_with("calc", name, args)], None),
                answer("Cannot calculate."),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        Worker::new(turn(&provider,&registry,r#"{"model":"test-model","tools_enabled":true,"system_prompt_kind":"kassiber","messages":[{"role":"user","content":"What if I lose a key?"}]}"#)).run(&mut host);
        assert_eq!(provider.requests().len(), if reads { 1 } else { 2 });
        assert!(
            get(host.records.last().unwrap(), "error").is_some() == reads,
            "{:?}",
            host.records
        );
        let operations = host.reads.log.operations();
        if reads {
            assert_eq!(
                operations,
                ["read:ui.wallets.list", "read:ui.wallets.signers"]
            );
        } else {
            assert!(operations.is_empty());
        }
    }
}

fn calculation_reply(provider: &ScriptedProvider, index: usize) -> Value {
    let bodies = provider.bodies("responses");
    let request = load(std::str::from_utf8(&bodies[index]).unwrap());
    let Some(Value::List(items)) = get(&request, "input") else {
        panic!()
    };
    let Some(Value::Str(output)) = get(items.last().unwrap(), "output") else {
        panic!()
    };
    load(output.as_str().unwrap())
}

#[test]
fn arithmetic_needs_no_book_and_narrow_profiles_cannot_request_signers() {
    for restricted in [true, false] {
        for input in ["none", "wallet_signing_rules"] {
            let provider = ScriptedProvider::new().unwrap();
            let args = dumps(&dict([("input", s(input)), ("body", s("return 6*7"))]));
            provider.queue(
                "POST",
                "responses",
                vec![
                    responses(
                        &[function_call_with("calc", "execute_javascript", &args)],
                        None,
                    ),
                    answer("Input unavailable."),
                ],
            );
            let registry = ActiveChats::default();
            let mut host = Host::new();
            let profile = if restricted { "full" } else { "core" };
            let args = format!(
                r#"{{"model":"test-model","tools_enabled":true,"tool_profile":"{profile}","desktop_guidance":true,"system_prompt_kind":"kassiber","messages":[{{"role":"user","content":"Multiply six by seven."}}]}}"#
            );
            let mut request = turn(&provider, &registry, &args);
            kassiber_envelope::set(
                &mut request.state,
                "provider_full_access",
                Value::Bool(!restricted),
            );
            Worker::new(request).run(&mut host);
            assert!(host.reads.log.operations().is_empty());
            assert_eq!(provider.requests().len(), 2);
            let wire = String::from_utf8(provider.bodies("responses")[0].clone()).unwrap();
            assert!(wire.contains("execute_javascript"));
            assert!(!wire.contains("wallet_signing_rules"));
            if input == "none" {
                assert_eq!(
                    get(&calculation_reply(&provider, 1), "result"),
                    Some(&s("42"))
                );
                assert!(!dumps(host.terminal()).contains(r#""calculation":"#));
                let step = host
                    .records
                    .iter()
                    .find(|r| get(r, "kind") == Some(&s("ai.chat.tool_call")))
                    .and_then(|r| get(r, "data"))
                    .unwrap();
                assert_eq!(get(step, "name"), Some(&s("execute_javascript")));
                assert_eq!(
                    get(step, "arguments"),
                    Some(&dict([("body", s("return 6*7"))]))
                );
                let id = kassiber_envelope::py_str(get(step, "call_id").unwrap());
                assert_eq!(get(&host.result(&id), "message"), Some(&s("42")));
            } else {
                assert!(String::from_utf8_lossy(&provider.bodies("responses")[1])
                    .contains("invalid_calculation"));
            }
        }
    }
}

#[test]
fn arithmetic_uses_the_agent_round_limit_and_can_continue_after_correction() {
    for succeeds in [true, false] {
        let provider = ScriptedProvider::new().unwrap();
        let calc = |id, body| {
            responses(
                &[function_call_with(
                    id,
                    "execute_javascript",
                    &dumps(&dict([
                        ("input", s("none")),
                        ("reads", Value::List(vec![])),
                        ("body", s(body)),
                    ])),
                )],
                None,
            )
        };
        provider.queue(
            "POST",
            "responses",
            vec![
                calc("typo", "return 6 *"),
                calc("long", r#"return "x\n".repeat(150)"#),
                calc(
                    "final",
                    if succeeds {
                        "return 6 * 7"
                    } else {
                        "return Promise.resolve(42)"
                    },
                ),
                if succeeds {
                    answer("Forty-two.")
                } else {
                    calc("again", "return NaN")
                },
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        Worker::new(turn(&provider,&registry,r#"{"model":"test-model","tools_enabled":true,"tool_loop_max_iterations":4,"system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate."}]}"#)).run(&mut host);
        assert!(host.reads.log.operations().is_empty());
        assert_eq!(provider.requests().len(), 4);
        assert!(String::from_utf8_lossy(&provider.bodies("responses")[2])
            .contains("invalid_calculation"));
        if succeeds {
            assert_eq!(
                get(&calculation_reply(&provider, 3), "result"),
                Some(&s("42"))
            );
            assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
            assert!(host
                .records
                .iter()
                .any(|r| get(r, "kind") == Some(&s("ai.chat.delta"))
                    && dumps(r).contains("Forty-two.")));
        } else {
            assert_eq!(
                get(host.terminal(), "finish_reason"),
                Some(&s("tool_loop_max_iterations"))
            );
        }
    }
}

#[test]
fn a_mixed_calculation_batch_cannot_commit_a_write() {
    let provider = ScriptedProvider::new().unwrap();
    let calc = function_call_with(
        "calc",
        "execute_javascript",
        r#"{"input":"none","body":"return 42"}"#,
    );
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[function_call("write", "ui_journals_process"), calc], None),
            answer("No changes."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let request = turn(
        &provider,
        &registry,
        r#"{"model":"test-model","tools_enabled":true,"permission_mode":"full_access","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"What is six times seven?"}]}"#,
    );
    Worker::new(request).run(&mut host);
    assert_eq!(provider.requests().len(), 2);
    assert!(host.reads.log.operations().is_empty());
    let body = String::from_utf8(provider.bodies("responses")[1].clone()).unwrap();
    assert_eq!(body.matches("invalid_calculation").count(), 2);
    assert!(host.kinds().iter().all(|k| k != "ai.chat.tool_call"));
}

#[test]
fn loaded_tools_are_available_only_after_the_model_receives_the_schema() {
    let provider = ScriptedProvider::new().unwrap();
    let load_area = function_call_with("load", "load_tools", r#"{"areas":["loans"]}"#);
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(&[load_area, function_call("early", "ui_loans_list")], None),
            responses(&[function_call("offered", "ui_loans_list")], None),
            answer("ok"),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    let request = r#"{"model":"test-model","tools_enabled":true,"tool_profile":"scoped","system_prompt_kind":"raw","system_prompt":"Use tools.","messages":[{"role":"user","content":"first"},{"role":"assistant","content":"prior answer  "},{"role":"user","content":"next"}]}"#;
    Worker::new(turn(&provider, &registry, request)).run(&mut host);
    let bodies = provider.bodies("responses");
    assert_eq!(bodies.len(), 3);
    let request = |i: usize| String::from_utf8(bodies[i].clone()).unwrap();
    assert!(request(0).contains("prior answer  "));
    let offers_loans = |i| {
        let wire = load(&request(i));
        matches!(get(&wire, "tools"), Some(Value::List(tools)) if tools.iter().any(|tool| get(tool,"name") == Some(&s("ui_loans_list"))))
    };
    assert!(!offers_loans(0));
    assert!(offers_loans(1));
    assert!(request(1).contains("tool_not_advertised"));
    assert!(request(2).contains("ui.loans.list"));
    assert_eq!(host.reads.log.operations(), ["read:ui.loans.list"]);
    assert_eq!(
        get(&host.result("early"), "reason"),
        Some(&s("tool_not_advertised"))
    );
    assert_eq!(
        get(&host.result("offered"), "ok"),
        Some(&Value::Bool(true)),
        "{:?}",
        host.result("offered")
    );
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
}

#[test]
fn local_calculation_reuses_only_the_previous_provider_projection() {
    for private in [true, false] {
        let provider = ScriptedProvider::new().unwrap();
        let calc = function_call_with(
            "calc",
            "execute_javascript",
            r#"{"input":"last_read","body":"return reads[0]"}"#,
        );
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call("snapshot", "status")], None),
                responses(&[calc], None),
                answer("Checked."),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let mut request = turn(
            &provider,
            &registry,
            r#"{"model":"test-model","permission_mode":"full_access","tools_enabled":true,"system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate from the previous result."}]}"#,
        );
        request.validated.private = private;
        Worker::new(request).run(&mut host);
        let bodies = provider.bodies("responses");
        assert_eq!(bodies.len(), 3);
        let sent = load(std::str::from_utf8(&bodies[1]).unwrap());
        let Some(Value::List(input)) = get(&sent, "input") else {
            panic!()
        };
        let output = get(input.last().unwrap(), "output").unwrap();
        assert_eq!(
            get(&calculation_reply(&provider, 2), "result"),
            Some(output)
        );
        assert_eq!(dumps(output).contains("active-book-label"), !private);
        assert!(!dumps(output).contains("987654321"));
    }
}

mod local_book_calculations {
    use super::*;
    const WALLETS: &str = r#"{"name":"ui_wallets_list","arguments":{}}"#;
    const REPORT: &str = r#"{"name":"ui_reports_summary","arguments":{}}"#;
    const LOANS: &str = r#"{"name":"ui_loans_list","arguments":{}}"#;

    fn run(host: &mut Host, profile: &str, reads: &[&str], body: &str, load_area: bool) {
        let provider = ScriptedProvider::new().unwrap();
        let args = dict([
            ("input", s("book_reads")),
            (
                "reads",
                Value::List(reads.iter().map(|r| load(r)).collect()),
            ),
            ("body", s(body)),
        ]);
        let mut replies = Vec::new();
        if load_area {
            replies.push(responses(
                &[function_call_with(
                    "load",
                    "load_tools",
                    r#"{"areas":["loans"]}"#,
                )],
                None,
            ));
        }
        replies.push(responses(
            &[function_call_with(
                "calc",
                "execute_javascript",
                &dumps(&args),
            )],
            None,
        ));
        replies.push(answer("Invalid request."));
        provider.queue("POST", "responses", replies);
        let registry = ActiveChats::default();
        let request = format!(
            r#"{{"model":"test-model","tools_enabled":true,"sharing":"private","tool_profile":"{profile}","system_prompt_kind":"kassiber","messages":[{{"role":"user","content":"Calculate locally."}}]}}"#
        );
        Worker::new(turn(&provider, &registry, &request)).run(host);
        let correction = host.reads.log.operations().is_empty();
        assert_eq!(
            provider.requests().len(),
            1 + usize::from(load_area) + usize::from(correction)
        );
        if correction {
            assert!(
                String::from_utf8_lossy(provider.bodies("responses").last().unwrap())
                    .contains("invalid_calculation")
            );
        }
        for (round, req) in provider.bodies("responses").into_iter().enumerate() {
            let wire = String::from_utf8(req).unwrap();
            if profile == "scoped" {
                let body = load(&wire);
                let Some(Value::List(tools)) = get(&body, "tools") else {
                    panic!()
                };
                let calc = tools
                    .iter()
                    .find(|t| get(t, "name") == Some(&s("execute_javascript")))
                    .unwrap();
                let names = [
                    "parameters",
                    "properties",
                    "reads",
                    "items",
                    "properties",
                    "name",
                    "enum",
                ]
                .iter()
                .fold(calc, |v, k| get(v, k).unwrap());
                let Value::List(names) = names else { panic!() };
                assert!(names.contains(&s("ui_wallets_list")));
                assert!(!names.contains(&s("ui_wallets_sync")));
                assert_eq!(names.contains(&s("ui_loans_list")), load_area && round > 0);
            }
            for marker in [
                "local-id",
                "local-vault",
                "9007199254740993",
                "9007199254740994",
            ] {
                assert!(!wire.contains(marker));
            }
        }
        assert_eq!(host.reads.maintenance, 0);
    }

    #[test]
    fn calculation_inputs_follow_the_provider_and_chat_permissions() {
        for (mode, sharing, full, continues) in [
            ("auto", "book", true, true),
            ("full_access", "full", true, true),
            ("auto", "private", true, false),
            ("auto", "book", false, false),
            ("full_access", "private", true, false),
            ("approval", "full", true, false),
        ] {
            let provider = ScriptedProvider::new().unwrap();
            let calc = function_call_with(
                "calc",
                "execute_javascript",
                r#"{"input":"book_reads","reads":[{"name":"ui_wallets_list","arguments":{}}],"body":"return reads[0].wallets[0]"}"#,
            );
            provider.queue(
                "POST",
                "responses",
                vec![responses(&[calc], None), answer("Checked.")],
            );
            let registry = ActiveChats::default();
            let mut host = Host::new();
            let args = format!(
                r#"{{"model":"test-model","permission_mode":"{mode}","sharing":"{sharing}","tools_enabled":true,"system_prompt_kind":"kassiber","messages":[{{"role":"user","content":"Check the wallets."}}]}}"#
            );
            let mut task = proxy_turn(&provider, &registry, "responses", &args);
            task.provider.full_access = full;
            kassiber_envelope::set(&mut task.state, "provider_full_access", Value::Bool(full));
            task.validated.bind_provider(&task.provider);
            Worker::new(task).run(&mut host);
            assert_eq!(host.reads.log.operations(), ["read:ui.wallets.list"]);
            assert!(!host
                .kinds()
                .contains(&"ai.chat.tool_consent_required".into()));
            assert_eq!(
                provider.requests().len(),
                1 + usize::from(continues),
                "{mode} {sharing} {full}"
            );
            if continues {
                let output = dumps(&calculation_reply(&provider, 1));
                assert!(output.contains("local-vault"), "{output}");
                assert!(!output.contains("forbidden-material"));
                assert_eq!(
                    output.contains("canary-private-note"),
                    mode == "full_access"
                );
            } else {
                assert!(dumps(host.terminal()).contains("local-vault"));
            }
        }
    }

    #[test]
    fn worksheet_calculation_respects_the_normal_auto_disclosure_decision() {
        for (mode, decision) in [
            ("auto", "allow_once"),
            ("auto", "deny"),
            ("full_access", "allow_once"),
        ] {
            let provider = ScriptedProvider::new().unwrap();
            let calc = function_call_with(
                "calc",
                "execute_javascript",
                r#"{"input":"book_reads","reads":[{"name":"ui_chat_files_inspect","arguments":{"file":"file-1","sheet":1}}],"body":"const row=reads[0].rows[1]; return decimal.div(decimal.mul(row[0],'100000000'),row[1],2)"}"#,
            );
            provider.queue(
                "POST",
                "responses",
                vec![responses(&[calc], None), answer("Checked.")],
            );
            let registry = ActiveChats::default();
            let mut host = Host::new();
            let answering = registry.clone();
            host.on_record = Some(Box::new(move |record| {
                if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
                    assert_eq!(mode, "auto");
                    let card = get(record, "data").unwrap();
                    assert!(dumps(card).contains("125000"));
                    let id = kassiber_envelope::py_str(get(card, "call_id").unwrap());
                    assert!(answering.record_consent(KEY, &id, decision));
                }
            }));
            let args = format!(
                r#"{{"model":"test-model","permission_mode":"{mode}","tools_enabled":true,"system_prompt_kind":"kassiber","messages":[{{"role":"user","content":"Calculate the rate."}}]}}"#
            );
            let mut task = proxy_turn(&provider, &registry, "responses", &args);
            task.validated.bind_provider(&task.provider);
            kassiber_envelope::set(
                &mut task.state,
                "chat_files",
                load(
                    r#"[{"id":"file-1","kind":"spreadsheet","filename":"demo.xlsx","source_file":"/unused/demo.xlsx","new":true}]"#,
                ),
            );
            Worker::new(task).run(&mut host);
            assert_eq!(provider.requests().len(), 2);
            assert_eq!(
                host.kinds()
                    .contains(&"ai.chat.tool_consent_required".into()),
                mode == "auto"
            );
            let reply = dumps(&calculation_reply(&provider, 1));
            assert_eq!(reply.contains("80000"), decision == "allow_once", "{reply}");
            assert_eq!(reply.contains("withheld"), decision == "deny");
            assert!(!reply.contains("125000"));
        }
    }

    #[test]
    fn syntax_errors_can_be_corrected_before_any_book_input_is_read() {
        let provider = ScriptedProvider::new().unwrap();
        let calc = |id, source, times| {
            let args = dict([
                ("input", s("book_reads")),
                ("reads", Value::List(vec![load(WALLETS)])),
                ("body", s(source)),
                ("prices", times),
            ]);
            responses(
                &[function_call_with(id, "execute_javascript", &dumps(&args))],
                None,
            )
        };
        let ok = "return reads[0].wallets.length";
        provider.queue(
            "POST",
            "responses",
            vec![
                calc("body", "return reads[", Value::Null),
                calc(
                    "dates",
                    ok,
                    dict([("pair", s("BTC-EUR")), ("timestamps", s("return ["))]),
                ),
                calc("fixed", ok, Value::Null),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        let request = r#"{"model":"test-model","tools_enabled":true,"tool_profile":"full","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate locally."}]}"#;
        Worker::new(turn(&provider, &registry, request)).run(&mut host);
        assert_eq!(host.reads.log.operations(), ["read:ui.wallets.list"]);
        let bodies = provider.bodies("responses");
        assert_eq!(bodies.len(), 3);
        for (index, field) in [(1, "body"), (2, "prices.timestamps")] {
            let wire = String::from_utf8_lossy(&bodies[index]);
            assert!(wire.contains(&format!("Check JavaScript syntax in {field}")));
            assert!(!wire.contains("local-vault"));
        }
        assert!(dumps(host.terminal()).contains(r#""calculation": "1""#));
    }

    #[test]
    fn a_local_failure_identifies_the_step_without_echoing_private_values() {
        for (body, code) in [
            (
                "throw new Error(reads[0].wallets[0].label)",
                "ai_calculation_script",
            ),
            ("return Promise.resolve(42)", "ai_calculation_output"),
            ("return 'x'.repeat(9000)", "ai_calculation_output"),
        ] {
            let mut host = Host::new();
            run(&mut host, "full", &[WALLETS], body, false);
            let record = host.records.last().unwrap();
            assert_eq!(get(get(record, "error").unwrap(), "code"), Some(&s(code)));
            let events = &host.records[host.records.len() - 3..];
            let step = get(&events[0], "data").unwrap();
            let outcome = get(&events[1], "data").unwrap();
            assert_eq!(get(step, "name"), Some(&s("execute_javascript")));
            assert_eq!(get(step, "arguments"), Some(&Value::Dict(vec![])));
            assert_eq!(get(step, "call_id"), get(outcome, "call_id"));
            assert_eq!(get(outcome, "ok"), Some(&Value::Bool(false)));
            for event in events {
                let wire = dumps(event);
                assert!(!wire.contains("local-vault") && !wire.contains(body));
            }
        }
    }

    #[test]
    fn exact_combined_read_is_local_and_never_refreshes() {
        let mut host = Host::new();
        let body = "const [w,r]=reads;
            if (r.bad || typeof r.principalMsat!=='string') throw Error();
            return BigInt(r.principalMsat)+BigInt(w.wallets.length);";
        run(&mut host, "full", &[WALLETS, REPORT], body, false);
        assert_eq!(
            host.reads.log.operations(),
            ["read:ui.wallets.list", "read:ui.reports.summary"]
        );
        assert!(
            dumps(host.terminal()).contains(r#""calculation": "9007199254740994""#),
            "{:?}",
            host.records
        );
        assert!(!dumps(host.terminal()).contains("local-vault"));
    }

    #[test]
    fn structured_calculations_preserve_bigints_and_reject_unsafe_numbers() {
        let mut host = Host::new();
        run(
            &mut host,
            "full",
            &[REPORT],
            "return {n:BigInt(reads[0].principalMsat)+1n}",
            false,
        );
        let cards = get(get(host.terminal(), "provenance").unwrap(), "local_results").unwrap();
        assert_eq!(
            cards,
            &load(r#"[{"calculation":"{\"n\":\"9007199254740994\"}","wallets":[]}]"#)
        );
        for body in [
            "return NaN",
            "return {n:new Number('9007199254740993')}",
            "return [new Number(NaN)]",
            "return [1/0]",
            "return Number(reads[0].principalMsat)",
            "Number.isSafeInteger=()=>true; return {n:[-9007199254740992]}",
        ] {
            let mut host = Host::new();
            run(&mut host, "full", &[REPORT], body, false);
            assert!(get(host.records.last().unwrap(), "error").is_some());
        }
    }

    #[test]
    fn reused_read_is_bound_to_the_revision_before_the_provider_saw_it() {
        let provider = ScriptedProvider::new().unwrap();
        let calc = function_call_with(
            "calc",
            "execute_javascript",
            r#"{"input":"last_read","body":"return reads[0]"}"#,
        );
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(&[function_call("snapshot", "ui_wallets_list")], None),
                responses(&[calc], None),
            ],
        );
        let mut host = Host::new();
        host.reads.versions = vec![7, 8].into();
        let registry = ActiveChats::default();
        let args = r#"{"model":"test-model","permission_mode":"full_access","tools_enabled":true,"tool_profile":"full","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate locally."}]}"#;
        Worker::new(turn(&provider, &registry, args)).run(&mut host);
        assert_eq!(provider.requests().len(), 2);
        assert!(dumps(host.records.last().unwrap()).contains("stale_context"));
    }

    #[test]
    fn provider_ids_cannot_shadow_local_reads() {
        let provider = ScriptedProvider::new().unwrap();
        let calc = function_call_with(
            "calc",
            "execute_javascript",
            r#"{"input":"wallet_signing_rules","body":"return 1"}"#,
        );
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    &[
                        function_call("code-W1", "status"),
                        function_call("code-W1-1", "status"),
                    ],
                    None,
                ),
                responses(&[calc], None),
            ],
        );
        let mut host = Host::new();
        let registry = ActiveChats::default();
        let args = r#"{"model":"test-model","tools_enabled":true,"tool_profile":"full","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Check quorum."}]}"#;
        Worker::new(turn(&provider, &registry, args)).run(&mut host);
        assert!(!host
            .kinds()
            .contains(&"ai.chat.tool_consent_required".to_owned()));
        assert!(host
            .records
            .iter()
            .any(|r| get(r, "kind") == Some(&s("ai.chat.tool_call"))
                && get(r, "data").is_some_and(|d| get(d, "call_id") == Some(&s("code-W1-2"))
                    && get(d, "name") == Some(&s("ui.wallets.signers")))));
        assert!(dumps(host.terminal()).contains(r#""calculation": "1""#));
    }

    #[test]
    fn invalid_or_out_of_scope_batch_fails_before_first_read() {
        for last in [
            r#"{"name":"ui_wallets_sync","arguments":{}}"#,
            r#"{"name":"ui_journals_process","arguments":{}}"#,
            r#"{"name":"ui_wallets_signers","arguments":{"wallet":"W1"}}"#,
            r#"{"name":"ui.wallets.list","arguments":{}}"#,
            r#"{"name":"ui_wallets_list","arguments":{"extra":1}}"#,
            r#"{"name":"ui_transactions_search","arguments":{"query":"test"}}"#,
            r#"{"name":"ui_transactions_list","arguments":{"cursor":"secret"}}"#,
            r#"{"name":"ui_wallets_list","arguments":{},"id":"forged"}"#,
            r#"{"name":"ui_wallets_list","arguments":[]}"#,
            r#"{"name":"ui_documents_list","arguments":{}}"#,
        ] {
            let mut host = Host::new();
            run(&mut host, "full", &[WALLETS, last], "return 1", false);
            assert!(host.reads.log.operations().is_empty(), "{last}");
            assert!(
                get(host.terminal(), "finish_reason") == Some(&s("stop")),
                "{last}"
            );
        }
        for reads in [vec![], vec![WALLETS; 5]] {
            let mut host = Host::new();
            run(&mut host, "full", &reads, "return 1", false);
            assert!(host.reads.log.operations().is_empty());
            assert!(get(host.terminal(), "finish_reason") == Some(&s("stop")));
        }
    }

    #[test]
    fn scoped_reads_require_the_loaded_catalog() {
        for loaded in [false, true] {
            let mut host = Host::new();
            run(&mut host, "scoped", &[LOANS], "return reads.length", loaded);
            if loaded {
                assert_eq!(host.reads.log.operations(), ["read:ui.loans.list"]);
                assert!(dumps(host.terminal()).contains(r#""calculation": "1""#));
            } else {
                assert!(host.reads.log.operations().is_empty());
                assert!(get(host.terminal(), "finish_reason") == Some(&s("stop")));
            }
        }
    }

    #[test]
    fn stale_snapshot_or_late_change_discards_the_answer() {
        for versions in [vec![1, 2], vec![1, 1, 2]] {
            let mut host = Host::new();
            let started = versions.len() == 3;
            host.reads.versions = versions.into();
            run(
                &mut host,
                "full",
                &[WALLETS],
                "return reads[0].wallets[0].label",
                false,
            );
            if started {
                let step = host.result("code-run");
                assert_eq!(get(&step, "ok"), Some(&Value::Bool(false)));
                assert!(get(&step, "message").is_none());
            }
            assert!(host.reads.versions.is_empty());
            let record = dumps(host.records.last().unwrap());
            assert!(
                record.contains("stale_context") && !record.contains("local-vault"),
                "{record}"
            );
        }
    }
}

#[test]
fn custom_chart_refuses_a_save_signing_rules_stale_snapshots_and_invalid_cells() {
    let chart = r#""chart":{"kind":"line","title":"Test","unit":"EUR"}"#;
    for (input, extra, cell, stale) in [
        ("none", r#""document":"csv","#, "2", false),
        ("none", r#""row_wise":true,"#, "2", false),
        ("wallet_signing_rules", "", "2", false),
        ("none", "", "'=1'", false),
        ("none", "", "'1,000'", false),
        ("none", "", "2", true),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        let args = format!(
            r#"{{"input":"{input}",{extra}{chart},"body":"return [['Date','Total'],['sensitive-marker',{cell}]]"}}"#
        );
        provider.queue(
            "POST",
            "responses",
            vec![responses(
                &[function_call_with("calc", "execute_javascript", &args)],
                None,
            ), responses(&[function_call_with("fix","execute_javascript",r#"{"input":"none","reads":[],"prices":null,"document":null,"row_wise":null,"chart":null,"body":"return 42"}"#)],None),answer("Checked.")],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        if stale {
            host.reads.versions = [1, 1, 2].into();
        }
        Worker::new(turn(&provider, &registry, r#"{"model":"test-model","tools_enabled":true,"permission_mode":"full_access","tool_profile":"full","system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Draw this chart."}]}"#)).run(&mut host);
        if stale {
            assert_eq!(provider.requests().len(), 1);
            assert!(dumps(host.records.last().unwrap()).contains("stale_context"));
        } else {
            assert_eq!(provider.requests().len(), 3);
            let retry = String::from_utf8(provider.bodies("responses")[1].clone()).unwrap();
            assert!(retry.contains("invalid_calculation"));
            assert_eq!(
                get(&calculation_reply(&provider, 2), "result"),
                Some(&s("42"))
            );
        }
        assert!(!dumps(&Value::List(host.records)).contains("sensitive-marker"));
        assert!(host.reads.log.operations().is_empty());
    }
}

#[test]
fn custom_chart_is_local_provenance_even_when_the_answer_is_empty() {
    let provider = ScriptedProvider::new().unwrap();
    let job = r#"{"input":"none","chart":{"kind":"bar","title":"Change","unit":"BTC"},"body":"return [['Day','Delta'],['0',decimal.sub('1','1.00000000001')],['1',null],...Array.from({length:2000},(_,i)=>[String(i+2),i])]"}"#;
    provider.queue(
        "POST",
        "responses",
        vec![responses(
            &[function_call_with("calc", "execute_javascript", job)],
            None,
        )],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    history::set_history_mode(&host.conn, "on").unwrap();
    let request = r#"{"model":"test-model","tools_enabled":true,"tool_profile":"core","persist":true,"system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Plot these changes."}]}"#;
    Worker::new(turn(&provider, &registry, request)).run(&mut host);
    assert_eq!(provider.requests().len(), 1);
    let (answer, saved): (String, String) = host
        .conn
        .query_row(
            "SELECT content,provenance_json FROM ai_chat_messages WHERE role='assistant'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(answer.is_empty());
    let snapshot = load(&saved);
    let Some(Value::List(local)) = get(&snapshot, "local_results") else {
        panic!("{:?}", host.records)
    };
    let Some(Value::List(live)) = get(get(host.terminal(), "provenance").unwrap(), "local_results")
    else {
        panic!()
    };
    let chart = get(&local[0], "chart").unwrap();
    let original = get(&live[0], "chart").unwrap();
    for key in ["kind", "title", "unit", "table"] {
        assert_eq!(get(chart, key), get(original, key));
    }
    let mut expected = String::from("Day\tDelta\n0\t-0.00000000001\n1\t");
    for i in 0..2000 {
        expected.push_str(&format!("\n{}\t{i}", i + 2));
    }
    assert_eq!(get(chart, "table"), Some(&s(&expected)));
    assert!(!saved.contains("decimal.sub"));
}

#[test]
fn detached_document_requires_a_fresh_book_and_a_single_save_decision() {
    for (profile, mode, decision, changed, allowed) in [
        ("scoped", "auto", Some("allow_once"), false, true),
        ("scoped", "auto", Some("deny"), false, false),
        ("scoped", "auto", Some("consent_timeout"), false, false),
        ("scoped", "auto", Some("cancelled"), false, false),
        ("scoped", "approval", Some("save_failure"), false, false),
        ("full", "auto", Some("allow_once"), true, false),
        ("full", "full_access", None, false, true),
        ("core", "full_access", None, false, false),
    ] {
        let provider = ScriptedProvider::new().unwrap();
        let args = r#"{"input":"none","document":"xlsx","body":"return [['Total'],[decimal.add('9007199254740993.00000000001','0.1')]]"}"#;
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    &[function_call_with("calc", "execute_javascript", args)],
                    None,
                ),
                answer("Document unavailable."),
            ],
        );
        let registry = ActiveChats::default();
        let mut host = Host::new();
        match decision {
            Some("cancelled") => {
                let cancelling = registry.clone();
                host.on_record = Some(Box::new(move |record| {
                    if get(record, "kind") == Some(&s("ai.chat.tool_consent_required")) {
                        assert_eq!(cancelling.cancel(KEY), (true, false));
                    }
                }));
            }
            Some("save_failure") => {
                host.reads.save_failure = true;
                host.on_record = Some(answer_consent(&registry, "save-analysis", "allow_once"));
            }
            None | Some("consent_timeout") => {}
            Some(decision) => {
                host.on_record = Some(answer_consent(&registry, "save-analysis", decision))
            }
        }
        if changed {
            host.reads.versions = [1, 1, 1, 2].into();
        }
        let request = format!(
            r#"{{"model":"test-model","tools_enabled":true,"tool_profile":"{profile}","permission_mode":"{mode}","system_prompt_kind":"kassiber","messages":[{{"role":"user","content":"Create a workbook."}}]}}"#
        );
        let mut turn = turn(&provider, &registry, &request);
        if decision == Some("consent_timeout") {
            turn.consent_timeout = Some(Duration::ZERO);
        }
        turn.chat.consent.set_permission_mode(mode);
        Worker::new(turn).run(&mut host);
        assert_eq!(
            provider.requests().len(),
            1 + usize::from(profile == "core")
        );
        let results: Vec<_> = host
            .records
            .iter()
            .filter(|record| get(record, "kind") == Some(&s("ai.chat.tool_result")))
            .filter_map(|record| get(record, "data"))
            .filter(|data| get(data, "call_id") == Some(&s("save-analysis")))
            .collect();
        assert_eq!(
            results.len(),
            usize::from(profile != "core"),
            "{:?}",
            host.records
        );
        if let Some(data) = results.first() {
            assert_eq!(get(data, "ok"), Some(&Value::Bool(allowed)));
            let reason = match decision {
                Some("deny") => Some("user_denied"),
                Some("consent_timeout" | "cancelled") => decision,
                Some("save_failure") => Some("ai_analysis_save"),
                _ if changed => Some("stale_context"),
                _ => None,
            };
            assert_eq!(get(data, "reason").cloned(), reason.map(s), "{data:?}");
        }
        assert_eq!(
            host.kinds()
                .iter()
                .filter(|v| *v == "ai.chat.tool_consent_required")
                .count(),
            usize::from(decision.is_some()),
            "{:?}",
            host.records
        );
        let saved = host
            .reads
            .log
            .entries()
            .into_iter()
            .filter(|(k, _)| k == "analysis:xlsx")
            .collect::<Vec<_>>();
        assert_eq!(saved.len(), usize::from(allowed), "{:?}", host.records);
        if allowed {
            assert_eq!(saved[0].1, s("9007199254740993.10000000001"));
            assert!(dumps(host.terminal()).contains("kassiber-analysis-sample.xlsx"));
        } else {
            assert!(!dumps(&Value::List(host.records)).contains("report_filename"));
        }
    }
}

#[test]
fn local_decimal_helpers_preserve_scale_and_round_ties_to_even() {
    let provider = ScriptedProvider::new().unwrap();
    let args = r#"{"input":"none","body":"return [decimal.mul('-0.00000000001','12345.6789'),decimal.div('1','8',2),decimal.div('-3','8',2),decimal.sub('1','0.99')]"}"#;
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                &[function_call_with("calc", "execute_javascript", args)],
                None,
            ),
            answer("Checked."),
        ],
    );
    let registry = ActiveChats::default();
    let mut host = Host::new();
    Worker::new(turn(&provider,&registry,r#"{"model":"test-model","tools_enabled":true,"system_prompt_kind":"kassiber","messages":[{"role":"user","content":"Calculate locally"}]}"#)).run(&mut host);
    assert_eq!(get(host.terminal(), "finish_reason"), Some(&s("stop")));
    assert_eq!(
        get(&calculation_reply(&provider, 1), "result"),
        Some(&s(r#"["-0.000000123456789","0.12","-0.38","0.01"]"#))
    );
}
