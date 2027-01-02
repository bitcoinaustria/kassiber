//! Whole `ai.chat` streams through the daemon: a CLI agent through the
//! provider broker, and writes asked, applied and undone through the
//! executor against a scripted loopback provider. Replaces the kill-holding
//! tests of `tests/test_rust_ai_chat.py`.
//!
//! The fake broker is an executable POSIX shell script, which
//! `KASSIBER_AI_PROVIDER_BROKER` runs in place of `kassiber --provider-broker`:
//! it logs every line it reads, runs one tool round when the chat offers
//! tools, and answers with a provider session cursor.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use kassiber_backup::import as import_backup;
use kassiber_net::test_support::{Reply, ScriptedProvider};
use serde_json::{json, Value};

use crate::support::{Live, Sandbox, Transcript};

#[path = "ai_chat_boundaries.rs"]
mod boundaries;

const TIME: &str = "2026-11-05T12:00:00Z";
const CHECKED_AT: &str = "2026-11-05T12:00:00.123456Z";
const DESKTOP: &str = include_str!("../../../transactions/tests/data/desktop.sql");

const FAKE_BROKER: &str = r#"#!/bin/sh
# A CLI agent run through the broker: one tool round, then an answer, and a
# provider session cursor. It logs every request line it reads.
LOG="$0.log"
IFS= read -r line || exit 0
printf '%s\n' "$line" >> "$LOG"
if ! printf '%s' "$line" | grep -Eq '"command": ?"chat"'; then
  printf '%s\n' '{"type": "result", "data": []}'
  exit 0
fi
if printf '%s' "$line" | grep -Eq '"tools": ?\[ *[^] ]'; then
  printf '%s\n' '{"type": "status", "phase": "fast_mode_unavailable"}'
  printf '%s\n' '{"type": "delta", "content": "Checking ", "reasoning": "plan"}'
  printf '%s\n' '{"type": "tool_call", "call_id": "broker-call-1", "name": "status", "arguments": {}}'
  IFS= read -r reply
  printf '%s\n' "$reply" >> "$LOG"
  printf '%s\n' '{"type": "delta", "content": "all good"}'
  printf '%s\n' '{"type": "done", "finish_reason": "stop", "provider_session_id": "native-cursor-1"}'
else
  printf '%s\n' '{"type": "delta", "content": "plain answer"}'
  printf '%s\n' '{"type": "done", "provider_session_id": "native-cursor-2"}'
fi
"#;

/// A book made by `init`, `workspaces create Demo` and `profiles create
/// Main`, with the AI clocks pinned and the fake broker in place.
fn book() -> Sandbox {
    let mut sandbox = Sandbox::empty();
    let broker = sandbox.path("broker/fake_broker.sh");
    std::fs::create_dir_all(broker.parent().unwrap()).unwrap();
    kassiber_test_support::write_executable(&broker, FAKE_BROKER).unwrap();
    let broker = broker.to_string_lossy().into_owned();
    sandbox
        .set("KASSIBER_RUST_TEST_AI_TIME", TIME)
        .set("KASSIBER_RUST_TEST_AI_CHECKED_AT", CHECKED_AT)
        // AI keeps its own online gate; the observer admits loopback.
        .set("KASSIBER_NO_EGRESS", "1")
        .set("KASSIBER_AI_PROVIDER_BROKER", broker.clone())
        .set("KASSIBER_RUST_TEST_AI_BROKER_FIXTURE", broker);
    for argv in [
        &["init"][..],
        &["workspaces", "create", "Demo"],
        &["profiles", "create", "Main"],
    ] {
        let out = sandbox.machine(argv);
        assert_eq!(out.code, 0, "{argv:?}: {}", out.text());
    }
    sandbox
}

/// One scenario step: a request (built from what earlier steps saw), the
/// consent decisions its chat answers in order.
/// Builds a request from the values earlier records showed.
type Build = Box<dyn Fn(&BTreeMap<String, Value>) -> Value>;

struct Step {
    request: Build,
    consent: Vec<&'static str>,
}

fn step(request: Value) -> Step {
    Step {
        request: Box::new(move |_| request.clone()),
        consent: Vec::new(),
    }
}

fn is_terminal(kind: &str) -> bool {
    matches!(kind, "ai.chat" | "error" | "auth_required")
}

/// Run the steps on one daemon, waiting for each request's terminal record
/// and answering consent prompts as the step says. Records are grouped by
/// request id in arrival order and recorded group by group.
fn session(
    t: &mut Transcript,
    sandbox: &Sandbox,
    steps: Vec<Step>,
) -> BTreeMap<String, Vec<Value>> {
    let mut live = Live::start(sandbox);
    let mut seen: BTreeMap<String, Value> = BTreeMap::new();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let shutdown = step(json!({"kind": "daemon.shutdown"}));
    for (index, step) in steps.iter().chain(std::iter::once(&shutdown)).enumerate() {
        let rid = format!("r{index}");
        let mut request = (step.request)(&seen);
        request["request_id"] = json!(rid);
        live.write(&request);
        let streaming = request["kind"] == "ai.chat";
        let mut waiting = vec![rid.clone()];
        let mut consent = step.consent.clone();
        let mut extra = 0;
        while !waiting.is_empty() {
            let line = live.read();
            let record: Value = serde_json::from_str(&line).unwrap();
            let record_id = record["request_id"].as_str().unwrap_or_default().to_owned();
            let kind = record["kind"].as_str().unwrap_or_default().to_owned();
            match groups.iter_mut().find(|(id, _)| *id == record_id) {
                Some((_, lines)) => lines.push(line.clone()),
                None => groups.push((record_id.clone(), vec![line.clone()])),
            }
            if record_id == rid && streaming {
                if is_terminal(&kind) {
                    waiting.retain(|w| *w != rid);
                    if kind == "ai.chat" {
                        seen.insert("session_id".into(), record["data"]["session_id"].clone());
                    }
                } else if kind == "ai.chat.tool_consent_required" && !consent.is_empty() {
                    let decision = consent.remove(0);
                    extra += 1;
                    let control = format!("{rid}c{extra}");
                    live.write(
                        &json!({"request_id": control, "kind": "ai.tool_call.consent",
                        "args": {"target_request_id": rid, "call_id": record["data"]["call_id"],
                            "decision": decision}}),
                    );
                    waiting.push(control);
                }
            } else if let Some(at) = waiting.iter().position(|w| *w == record_id) {
                waiting.remove(at);
            }
        }
    }
    live.finish();
    let order = |rid: &str| -> (u64, String) {
        let digits: String = rid
            .chars()
            .skip(1)
            .take_while(char::is_ascii_digit)
            .collect();
        (
            digits.parse().unwrap_or(u64::MAX),
            rid[1 + digits.len()..].to_owned(),
        )
    };
    groups.sort_by_key(|(rid, _)| order(rid));
    let mut records = BTreeMap::new();
    for (rid, lines) in groups {
        let _ = writeln!(t.text_mut(), "## {rid}");
        for line in &lines {
            let _ = writeln!(t.text_mut(), "< {}", sandbox.scrub(line));
        }
        records.insert(
            rid,
            lines
                .iter()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect(),
        );
    }
    records
}

fn chat(args: Value) -> Value {
    json!({"kind": "ai.chat", "args": args})
}

fn message_item(text: &str) -> Value {
    json!({"type": "message", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": text}]})
}

fn function_call(call_id: &str, name: &str, arguments: &str) -> Value {
    json!({"type": "function_call", "id": format!("fc_{call_id}"), "call_id": call_id,
        "name": name, "arguments": arguments})
}

/// `responses_stream`: an optional text delta, then the completed response.
fn responses(output: Vec<Value>, text: Option<&str>) -> Reply {
    let mut events = Vec::new();
    if let Some(text) = text {
        events.push(python_dumps(&json!({"type": "response.output_text.delta",
            "output_index": 0, "delta": text})));
    }
    events.push(python_dumps(&json!({"type": "response.completed",
        "response": {"id": "resp_1", "status": "completed", "output": output}})));
    let events: Vec<&str> = events.iter().map(String::as_str).collect();
    Reply::sse(&events, true)
}

fn answer(text: &str) -> Reply {
    responses(vec![message_item(text)], Some(text))
}

/// `json.dumps` with its default separators (keys in insertion order are
/// not kept by serde_json; the provider reads JSON, not bytes).
fn python_dumps(value: &Value) -> String {
    match value {
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", Value::from(k.as_str()), python_dumps(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(python_dumps)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => other.to_string(),
    }
}

/// The model follows each applied call's undo hint, as the prompt tells it.
fn undo_calls(body: &[u8], call_ids: &[&str]) -> Reply {
    let request: Value = serde_json::from_slice(body).unwrap();
    let outputs: BTreeMap<String, Value> = request["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .map(|item| {
            (
                item["call_id"].as_str().unwrap().to_owned(),
                serde_json::from_str(item["output"].as_str().unwrap()).unwrap(),
            )
        })
        .collect();
    let calls = call_ids
        .iter()
        .map(|id| {
            let undo = &outputs[*id]["undo"];
            assert!(undo["arguments"].to_string().contains("undo-"));
            function_call(
                &format!("undo_{id}"),
                undo["tool"].as_str().unwrap(),
                &python_dumps(&undo["arguments"]),
            )
        })
        .collect();
    responses(calls, None)
}

/// The frozen requests include the full catalog. Verify transaction views
/// and the chat-only plan reference before comparing the original catalog.
fn frozen_chat_catalog(body: &[u8], minimized: Option<&[Value]>) -> String {
    use kassiber_envelope::{get, s, set};
    use kassiber_pyjson::{dumps, Key, Options, Value as Py};

    fn field<'a>(v: &'a mut Py, key: &str) -> &'a mut Py {
        let Py::Dict(fields) = v else {
            panic!("expected object")
        };
        &mut fields
            .iter_mut()
            .find(|(k, _)| *k == Key::from(key))
            .unwrap()
            .1
    }

    let mut request = kassiber_pytext::loads(std::str::from_utf8(body).unwrap()).unwrap();
    assert_eq!(
        dumps(&request, &Options::default()).unwrap().as_bytes(),
        body
    );
    // The historical first turn sent full receipts. Check the minimized
    // wire content separately, then compare the resolved local records
    // against that frozen transcript without changing the golden.
    if let Some(records) = minimized {
        let Py::List(input) = field(&mut request, "input") else {
            panic!("input")
        };
        let context = input.remove(0);
        assert!(
            matches!(get(&context,"content"),Some(Py::Str(v)) if v.as_str().unwrap().starts_with("Private sharing."))
        );
        assert_eq!(get(&input[0], "content"), Some(&s("note it")));
        for item in input {
            let Some(Py::Str(id)) = get(item, "call_id") else {
                continue;
            };
            let id = id.as_str().unwrap().to_owned();
            let local = |kind: &str| {
                records
                    .iter()
                    .find(|r| r["kind"] == kind && r["data"]["call_id"] == id)
                    .unwrap()["data"]
                    .clone()
            };
            if get(item, "type") == Some(&s("function_call_output")) {
                let Py::Str(text) = field(item, "output") else {
                    panic!("receipt")
                };
                let mut receipt: Value = serde_json::from_str(text.as_str().unwrap()).unwrap();
                let mut data = local("ai.chat.tool_result");
                data.as_object_mut().unwrap().remove("call_id");
                if data["ok"] == true {
                    if !id.starts_with("undo_") {
                        let undo = receipt.as_object_mut().unwrap().remove("undo").unwrap();
                        let hint = &data["envelope"]["data"]["undo"];
                        assert_eq!(undo["tool"], hint["tool"]);
                        assert_eq!(
                            undo["arguments"].as_object().unwrap().len(),
                            hint["arguments"].as_object().unwrap().len()
                        );
                        for k in hint["arguments"].as_object().unwrap().keys() {
                            assert!(undo["arguments"][k].as_str().unwrap().starts_with("undo-"));
                        }
                    }
                    let summary = match id.as_str() {
                        "call_note" => {
                            assert_eq!(
                                receipt.as_object_mut().unwrap().remove("verification"),
                                Some(json!("The book verified these fields against the requested values. No further read is needed to confirm this edit."))
                            );
                            assert_eq!(
                                data["envelope"]["data"]
                                    .as_object_mut()
                                    .unwrap()
                                    .remove("verified_fields"),
                                Some(json!(["note"]))
                            );
                            json!({"updated":true,"verified_fields":["note"]})
                        }
                        "call_view" => json!({}),
                        "undo_call_note" => json!({"updated":true,"reverted_fields":["note"]}),
                        _ => panic!("unexpected call"),
                    };
                    assert_eq!(
                        receipt,
                        json!({"details_withheld":true,"ok":true,"summary":summary})
                    );
                    let py = kassiber_pytext::loads(&data.to_string()).unwrap();
                    set(item, "output", s(kassiber_ai::planner::model_json(&py)));
                }
            } else if id.starts_with("undo_") {
                set(
                    item,
                    "arguments",
                    s(python_dumps(&local("ai.chat.tool_call")["arguments"])),
                );
            }
        }
    }
    let Py::List(tools) = field(&mut request, "tools") else {
        panic!("tools")
    };
    // Review plans replaced direct quarantine resolution in chat.
    let resolve = kassiber_ai::get_tool("ui.journals.quarantine.resolve").unwrap();
    assert_eq!(tools.len(), 206);
    assert!(!tools
        .iter()
        .any(|t| get(t, "name") == Some(&s(resolve.provider_name()))));
    let index = tools
        .iter()
        .position(|t| get(t, "name") == Some(&s("ui_journals_quarantine_groups")))
        .unwrap();
    tools.insert(index + 1, resolve.to_responses_tool());
    let bulk = kassiber_ai::get_tool("ui.transfers.bulk_pair").unwrap();
    let tool = tools
        .iter_mut()
        .find(|t| get(t, "name") == Some(&s(bulk.provider_name())))
        .unwrap();
    assert!(
        matches!(get(tool,"description"),Some(Py::Str(d)) if d.as_str().unwrap().contains("previously unpaired edges"))
    );
    set(tool, "description", s(bulk.description.as_str()));
    assert_eq!(tool, &bulk.to_responses_tool());
    let metadata = kassiber_ai::get_tool("ui.transactions.metadata.update").unwrap();
    let tool = tools
        .iter_mut()
        .find(|t| get(t, "name") == Some(&s(metadata.provider_name())))
        .unwrap();
    assert_eq!(tool, &metadata.to_responses_tool());
    let suffix = metadata
        .description
        .strip_prefix("Update transaction metadata under the active permission mode.")
        .unwrap();
    set(
        tool,
        "description",
        s(format!(
            "Update reviewed transaction metadata after explicit consent.{suffix}"
        )),
    );
    let rollback = kassiber_ai::get_tool("ui.imports.rollback.plan").unwrap();
    let tool = tools
        .iter_mut()
        .find(|t| get(t, "name") == Some(&s(rollback.provider_name())))
        .unwrap();
    assert!(
        matches!(get(tool,"description"),Some(Py::Str(d)) if d.as_str().unwrap().contains("batch=latest"))
    );
    set(tool, "description", s(rollback.description.as_str()));
    assert_eq!(tool, &rollback.to_responses_tool());

    // Chat offers a smaller view by default. Validate the additional
    // selector and restore the old shape for the historical transcript.
    for (name, projection, views) in [
        (
            "ui.review.cases",
            "page counts by reason",
            vec![s("summary"), s("details")],
        ),
        (
            "ui.review.worklist",
            "review counts",
            vec![s("summary"), s("details")],
        ),
        (
            "ui.report.blockers",
            "Only readiness flags, counts",
            vec![s("summary"), s("price_count"), s("details")],
        ),
        (
            "ui.journals.quarantine.groups",
            "No amounts or individual records",
            vec![s("summary"), s("details")],
        ),
    ] {
        let entry = kassiber_ai::get_tool(name).unwrap();
        let tool = tools
            .iter_mut()
            .find(|t| get(t, "name") == Some(&s(entry.provider_name())))
            .unwrap();
        assert!(
            matches!(get(tool, "description"), Some(Py::Str(d)) if d.as_str().unwrap().contains(projection))
        );
        let params = field(tool, "parameters");
        if name == "ui.report.blockers" {
            assert_eq!(get(params, "required"), Some(&Py::List(vec![s("view")])));
            let Py::Dict(fields) = params else {
                panic!("parameters")
            };
            fields.retain(|(k, _)| *k != Key::from("required"));
        }
        let properties = field(params, "properties");
        assert_eq!(
            field(properties, "view"),
            &kassiber_envelope::dict([("type", s("string")), ("enum", Py::List(views))])
        );
        let Py::Dict(fields) = properties else {
            panic!("properties")
        };
        fields.retain(|(k, _)| *k != Key::from("view"));
        set(tool, "description", s(entry.description.as_str()));
        assert_eq!(tool, &entry.to_responses_tool());
    }
    for (name, apply) in [
        ("ui.wallets.import_attachment.plan", false),
        ("ui.wallets.import_attachment.apply", true),
        ("ui.review.apply", true),
    ] {
        let entry = kassiber_ai::get_tool(name).unwrap();
        let tool = tools
            .iter_mut()
            .find(|t| get(t, "name") == Some(&s(entry.provider_name())))
            .unwrap();
        let Py::Str(description) = field(tool, "description") else {
            panic!("description")
        };
        assert!(description.as_str().unwrap().contains("apply_with"));
        let original = entry.to_responses_tool();
        if apply {
            let schema = field(tool, "parameters");
            let expected = kassiber_pytext::loads(r#"{"type":"object","additionalProperties":false,"required":["plan_ref"],"properties":{"plan_ref":{"type":"string"}}}"#).unwrap();
            assert_eq!(schema, &expected);
            *schema = entry.parameters.clone();
        }
        set(tool, "description", s(entry.description.as_str()));
        assert_eq!(tool, &original);
    }
    let review = kassiber_ai::get_tool("ui.review.plan").unwrap();
    let tool = tools
        .iter_mut()
        .find(|t| get(t, "name") == Some(&s(review.provider_name())))
        .unwrap();
    assert_eq!(
        get(
            field(
                field(field(tool, "parameters"), "properties"),
                "include_effects"
            ),
            "type"
        ),
        Some(&s("boolean"))
    );
    assert!(
        matches!(get(tool,"description"),Some(Py::Str(v)) if v.as_str().unwrap().contains("apply_with"))
    );
    set(tool, "description", s(review.description.as_str()));
    *field(tool, "parameters") = review.parameters.clone();
    assert_eq!(*tool, review.to_responses_tool());
    // The frozen catalog predates mode-specific cross-book consent.
    for (name, guidance, original) in [
        ("ui_profiles_snapshot", "only when the user asks about multiple books", "Ask to include other books in this answer. After approval, read the current workspace's profiles and active profile summary."),
        ("ui_workspace_overview_snapshot", "Full access already grants permission", "Request the overview across books in this chat's workspace. Kassiber asks once per answer before reading other books. Preserves per-book boundaries and never sums mixed fiat currencies. Each fiat row and the rollup carry completeness."),
    ] {
        let tool = tools.iter_mut().find(|t| get(t, "name") == Some(&s(name))).unwrap();
        let Py::Str(text) = field(tool, "description") else { panic!("description") };
        assert!(text.as_str().unwrap().contains(guidance));
        set(tool, "description", s(original));
    }
    // The full catalog now offers the annual bundle, states the scope
    // of verification and explains when a year is accepted. Check those
    // changes before comparing the unchanged portion of the old request.
    let export = kassiber_ai::get_tool("ui.reports.export").unwrap();
    let tool = tools
        .iter_mut()
        .find(|t| get(t, "name") == Some(&s(export.provider_name())))
        .unwrap();
    assert_eq!(tool, &export.to_responses_tool());
    set(tool, "description", s("Export a deterministic report or advisor handoff artifact after explicit consent. The AI receives only artifact metadata, never the managed local path."));
    let props = field(field(tool, "parameters"), "properties");
    for (name, scope) in [
        ("format", "annual"),
        ("year", "annual"),
        ("verify", "ALL wallets"),
    ] {
        let prop = field(props, name);
        assert!(
            matches!(get(prop,"description"),Some(Py::Str(v)) if v.as_str().unwrap().contains(scope))
        );
        let Py::Dict(fields) = prop else {
            panic!("property")
        };
        fields.retain(|(k, _)| *k != Key::from("description"));
    }
    let Py::List(formats) = field(field(props, "format"), "enum") else {
        panic!("formats")
    };
    assert!(formats.contains(&s("all")));
    formats.retain(|f| f != &s("all"));
    let Py::List(reports) = field(field(props, "report"), "enum") else {
        panic!("reports")
    };
    assert!(reports.contains(&s("annual")));
    reports.retain(|r| r != &s("annual"));
    for (name, description) in [
        ("ui_transactions_list", "Read a bounded list of transactions or aggregate the filtered history by UTC period. Timeline buckets count observations and documented gaps, not balances or wallet coverage."),
        ("ui_transactions_search", "Search transactions by id, txid, wallet, note, description, counterparty, kind, or tag with safe bounded filters."),
        ("ui_transactions_extremes", "Read exact largest and smallest transactions by amount for the active profile, with sorting applied before the limit."),
    ] {
        let tool = tools.iter_mut().find(|t| get(t,"name")==Some(&s(name))).unwrap();
        let Py::Str(text) = field(tool, "description") else { panic!("description") };
        let extremes = name == "ui_transactions_extremes";
        assert!(text.as_str().unwrap().contains(if extremes {"exact unsigned principal"} else {"view=summary"}));
        set(tool, "description", s(description));
        let params = field(tool, "parameters");
        if name == "ui_transactions_search" {
            assert_eq!(field(params,"required"), &Py::List(vec![s("query"),s("query_field")]));
            set(params, "required", Py::List(vec![s("query")]));
        }
        let props = field(params, "properties");
        assert_eq!(field(field(props, "kind"), "type"), &s("string"));
        let added: &[&str] = if extremes {
            assert_eq!(field(field(props,"which"), "enum"), &Py::List(vec![s("largest"),s("smallest"),s("both")]));
            assert_eq!(field(field(props,"until"), "type"), &s("string"));
            &["kind", "which", "flow", "until"]
        } else {
            assert_eq!(field(field(props,"view"), "enum"), &Py::List(vec![s("count"),s("summary"),s("observations")]));
            assert_eq!(field(field(props,"group_by"), "enum"), &Py::List(vec![s("wallet"),s("year"),s("month")]));
            if name == "ui_transactions_search" {
                assert_eq!(field(field(props,"query_field"), "enum"), &Py::List(vec![s("description"),s("note"),s("counterparty"),s("any")]));
                assert_eq!(field(field(props,"cursor"),"type"), &s("string"));
                &["kind", "view", "group_by", "query_field", "cursor"]
            } else {
                &["kind", "view", "group_by"]
            }
        };
        if name != "ui_transactions_search" {
            let Py::List(choices) = field(field(props,"flow"),"enum") else { panic!("flow") };
            assert_eq!(choices.pop(), Some(s("payments")));
        }
        let Py::Dict(props) = props else { panic!("properties") };
        props.retain(|(k,_)| !added.iter().any(|name| *k==Key::from(*name)));
    }
    dumps(&request, &Options::default()).unwrap()
}

#[test]
fn test_writes_ask_apply_and_undo_through_the_executor() {
    let sandbox = book();
    // The fixture book's rows beside the driver's workspace; its context
    // replaces the driver's.
    sandbox.sql(&DESKTOP.replace("INSERT INTO settings", "INSERT OR REPLACE INTO settings"));
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                vec![
                    message_item("Updating."),
                    function_call(
                        "call_note",
                        "ui_transactions_metadata_update",
                        r#"{"transaction": "b", "note": "from chat"}"#,
                    ),
                    function_call(
                        "call_view",
                        "ui_saved_views_create",
                        r#"{"surface": "transactions", "name": "Chat view"}"#,
                    ),
                ],
                Some("Updating."),
            ),
            Reply::computed(|body| undo_calls(body, &["call_note", "call_view"])),
            answer("Done and undone."),
            // `auto`: a reversible local write runs at once; a plan-bound
            // rollback still asks, and shows the book's plan.
            responses(
                vec![
                    function_call(
                        "call_auto",
                        "ui_transactions_metadata_update",
                        r#"{"transaction": "b", "note": "auto"}"#,
                    ),
                    function_call(
                        "call_rollback",
                        "ui_imports_rollback",
                        &format!(
                            r#"{{"batch": "missing", "plan_digest": "{}", "expected_input_version": 0}}"#,
                            "0".repeat(64)
                        ),
                    ),
                    function_call(
                        "call_unsaved",
                        "ui_saved_views_delete",
                        r#"{"view_id": "missing"}"#,
                    ),
                ],
                None,
            ),
            answer("Auto."),
            // `full_access`: nothing asks, not even a once-only change.
            responses(
                vec![
                    function_call("call_process", "ui_journals_process", "{}"),
                    function_call(
                        "call_configure",
                        "ui_maintenance_configure",
                        r#"{"bitcoin_rail_carrying_value": true}"#,
                    ),
                ],
                None,
            ),
            answer("Processed."),
        ],
    );
    let base_url = provider.base_url();
    let before = sandbox.dump();
    let mut t = Transcript::new("ai_chat/writes_ask_apply_and_undo");
    t.mask(move |text| text.replace(&base_url, "<PROVIDER>"));
    let turn = |text: &str, mode: Option<&str>, consent: Vec<&'static str>| {
        let mut args = json!({"model": "test-model", "tools_enabled": true, "tool_profile": "full",
            "persist": true, "system_prompt_kind": "raw", "system_prompt": "Use tools.",
            "messages": [{"role": "user", "content": text}]});
        if let Some(mode) = mode {
            args["permission_mode"] = json!(mode);
        }
        Step {
            request: Box::new(move |_| chat(args.clone())),
            consent,
        }
    };
    let records = session(
        &mut t,
        &sandbox,
        vec![
            step(
                json!({"kind": "ai.providers.create", "args": {"name": "tool-local",
                "base_url": provider.base_url(), "kind": "local", "default_model": "test-model"}}),
            ),
            step(json!({"kind": "ai.providers.set_default", "args": {"name": "tool-local"}})),
            step(json!({"kind": "ui.chat.history.configure", "args": {"history": "on"}})),
            turn(
                "note it",
                None,
                vec!["allow_once", "allow_session", "allow_once", "deny"],
            ),
            turn("auto", Some("auto"), vec!["deny", "deny"]),
            turn("process", Some("full_access"), vec![]),
        ],
    );
    // Check the new local receipts, including their order and exact undo
    // references, before comparing the rest with the frozen transcript.
    t.mask(|text| {
        let mut text = text.to_owned();
        for actions in [
            r#"[{"tool":"ui.transactions.metadata.update","transaction":"b","event":"<uuid#1>"},{"tool":"ui.saved_views.create"},{"tool":"ui.transactions.history.revert","transaction":"b","event":"<uuid#3>"}]"#,
            r#"[{"tool":"ui.transactions.metadata.update","transaction":"b","event":"<uuid#5>"}]"#,
            r#"[{"tool":"ui.maintenance.configure"}]"#,
        ] {
            let stored = python_dumps(&serde_json::from_str(actions).unwrap());
            for field in [
                format!(r#","write_actions":{actions}"#),
                format!(r#", "write_actions": {stored}"#).replace('"', "\\\""),
            ] {
                assert_eq!(text.matches(&field).count(), 1, "{field}");
                text = text.replace(&field, "");
            }
        }
        text
    });
    // Each live and stored receipt must count the catalog verified above.
    t.mask(|text| {
        let mut text = text.to_owned();
        for prefix in [
            r#""advertised_tool_count":"#,
            r#"\"advertised_tool_count\": "#,
        ] {
            let key = format!("{prefix}206,");
            assert_eq!(text.matches(&key).count(), 3);
            text = text.replace(&key, &format!("{prefix}207,"));
        }
        text
    });
    // Session grants no longer cover metadata edits. Resolving a local
    // undo handle also preserves the original hint's field order.
    let text = t.text_mut();
    let once =
        r#""note":"from chat"},"reversible":true,"egresses":false,"can_allow_session":false"#;
    assert_eq!(text.matches(once).count(), 1);
    *text = text
        .replace(once, &once.replace("session\":false", "session\":true"))
        .replace(r#","verified_fields":["note"]"#, "");
    t.mask(|text| {
        text.replace(
            r#"{"transaction":"b","event":"<uuid#1>"},""#,
            r#"{"event":"<uuid#1>","transaction":"b"},""#,
        )
    });
    let mut sent = String::new();
    let requests = provider.requests();
    let mut legs = requests.iter();
    for (rid, count) in [("r3", 3), ("r4", 2), ("r5", 2)] {
        let mut actual = 0;
        let mut frozen = 0;
        for request in legs.by_ref().take(count) {
            let body =
                frozen_chat_catalog(&request.body, (rid == "r3").then_some(&records[rid][..]));
            // Same method, target and explicit headers in each SSE request.
            let overhead = request.method.len() + request.path.len()
                + "Accept: text/event-stream\r\nUser-agent: kassiber/ai\r\nContent-type: application/json\r\n".len();
            actual += overhead + request.body.len();
            frozen += overhead + body.len();
            let _ = writeln!(
                sent,
                "{} {} {:?}\n{}",
                request.method, request.path, request.authorization, body
            );
        }
        // Both the live and persisted receipts count the actual wire bytes.
        let receipt = &records[rid].last().unwrap()["data"]["provenance"]["privacy_receipt"];
        assert_eq!(receipt["advertised_tool_count"], 206);
        assert_eq!(receipt["egress_records"], count);
        assert_eq!(receipt["egress_bytes_out"], actual);
        t.mask(move |text| {
            let mut result = text.to_owned();
            for prefix in [r#""egress_bytes_out":"#, r#"\"egress_bytes_out\": "#] {
                let key = format!("{prefix}{actual},");
                assert!(result.contains(&key), "{rid} {key}");
                result = result.replace(&key, &format!("{prefix}{frozen},"));
            }
            result
        });
    }
    assert!(legs.next().is_none());
    t.section("provider requests", &sandbox.scrub(&sent));
    t.changes(&sandbox, &before, "after the session");
    let results = |rid: &str| -> BTreeMap<String, Value> {
        records[rid]
            .iter()
            .filter(|r| r["kind"] == "ai.chat.tool_result")
            .map(|r| {
                (
                    r["data"]["call_id"].as_str().unwrap().to_owned(),
                    r["data"].clone(),
                )
            })
            .collect()
    };
    let approvals = |rid: &str| -> Vec<(Value, Value, Value)> {
        records[rid]
            .iter()
            .filter(|r| r["kind"] == "ai.chat.tool_call")
            .map(|r| {
                (
                    r["data"]["call_id"].clone(),
                    r["data"]["approval"].clone(),
                    r["data"]["needs_consent"].clone(),
                )
            })
            .collect()
    };
    let first = results("r3");
    for call_id in ["call_note", "call_view", "undo_call_note"] {
        assert_eq!(first[call_id]["ok"], true, "{}", first[call_id]);
    }
    assert_eq!(
        first["call_note"]["envelope"]["data"]["undo"]["tool"],
        "ui_transactions_history_revert"
    );
    assert_eq!(first["undo_call_view"]["reason"], "user_denied");
    let second = results("r4");
    assert_eq!(second["call_auto"]["ok"], true, "{}", second["call_auto"]);
    assert_eq!(second["call_rollback"]["reason"], "user_denied");
    assert_eq!(second["call_unsaved"]["reason"], "user_denied");
    assert!(approvals("r4").contains(&(json!("call_auto"), json!("auto"), json!(false))));
    let third = results("r5");
    // The fixture mixes networks: the rebuild is refused.
    assert_eq!(
        third["call_process"]["reason"],
        "book_network_review_required"
    );
    assert_eq!(third["call_configure"]["ok"], true);
    assert!(approvals("r5").contains(&(json!("call_process"), json!("full_access"), json!(false))));
    assert!(!records["r5"]
        .iter()
        .any(|r| r["kind"] == "ai.chat.tool_consent_required"));
    t.finish();
}

/// A single-network book for the pinned read (two of the desktop fixture's
/// rows on its regtest wallet).
const PINNED_BOOK: &str = "\
INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','at','2025');
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('cold','w','p','Cold','address','{\"network\":\"regtest\"}','2025');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,occurred_at,confirmed_at,created_at,kind,kind_override,fiat_rate,fiat_value,review_status,note,description,counterparty,fiat_currency) VALUES
 ('b','w','p','cold','b','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','BTC','inbound',100001000,0,'2025-02-01T00:00:00Z','2025','2025-02-02','deposit',NULL,2,3,'completed','','','','EUR'),
 ('g','w','p','cold','g','external-g','BTC','outbound',100001,3,'2025-01-02T00:00:00Z',NULL,'2025-02-01','deposit',NULL,1,1,'review','','','',NULL);
INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
";

/// The automatic reads of request `rid`: (tool, arguments, needs_consent).
fn auto_reads(records: &BTreeMap<String, Vec<Value>>, rid: &str) -> Vec<(String, Value, Value)> {
    records[rid]
        .iter()
        .filter(|r| {
            r["kind"] == "ai.chat.tool_call"
                && r["data"]["call_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("auto_read_"))
        })
        .map(|r| {
            (
                r["data"]["name"].as_str().unwrap().to_owned(),
                r["data"]["arguments"].clone(),
                r["data"]["needs_consent"].clone(),
            )
        })
        .collect()
}

/// "Ask about this": with `read_pinned_entity`, the pinned transaction's
/// local review packet is read before the provider is called and reaches the
/// model; without the flag, or for an id the open book does not have, the
/// turn reads exactly as before.
#[test]
fn test_pinned_transaction_is_read_for_the_model() {
    // One regtest wallet: journal-backed reads refuse a book that mixes
    // network histories, as the desktop fixture's Liquid testnet wallet does.
    let mut sandbox = crate::desktop::book_with(PINNED_BOOK);
    sandbox
        .set("KASSIBER_RUST_TEST_AI_TIME", TIME)
        .set("KASSIBER_RUST_TEST_AI_CHECKED_AT", CHECKED_AT);
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![answer("One."), answer("Two."), answer("Three.")],
    );
    // The records are asserted below; this scenario keeps no golden.
    let mut t = Transcript::new("ai_chat/pinned_transaction_read");
    let pinned = |id: &str, read: bool| {
        let mut args = json!({"model": "test-model", "tools_enabled": true,
            "tool_profile": "full", "permission_mode":"auto", "system_prompt_kind": "kassiber",
            "messages": [{"role": "user", "content": "Explain this transaction."}],
            "screen_context": {"route": "/transactions", "entity_type": "transaction",
                "entity_id": id}});
        if read {
            args["read_pinned_entity"] = json!(true);
        }
        step(chat(args))
    };
    let records = session(
        &mut t,
        &sandbox,
        vec![
            step(
                json!({"kind": "ai.providers.create", "args": {"name": "tool-local",
                "base_url": provider.base_url(), "kind": "local", "default_model": "test-model"}}),
            ),
            step(json!({"kind": "ai.providers.set_default", "args": {"name": "tool-local"}})),
            pinned("b", true),
            pinned("b", false),
            pinned("not-in-this-book", true),
        ],
    );
    let auto_reads = |rid: &str| auto_reads(&records, rid);
    let review = "ui.transactions.review_context";
    let first = auto_reads("r2");
    assert_eq!(
        first.first(),
        Some(&(review.to_owned(), json!({"transaction": "b"}), json!(false))),
        "{first:?}"
    );
    let packet = records["r2"]
        .iter()
        .find(|r| r["kind"] == "ai.chat.tool_result" && r["data"]["call_id"] == "auto_read_1")
        .unwrap();
    assert_eq!(packet["data"]["ok"], true, "{packet}");
    assert_eq!(
        packet["data"]["envelope"]["data"]["safety"]["network_contacted"],
        false
    );
    assert!(auto_reads("r3").iter().all(|(name, _, _)| name != review));
    assert!(auto_reads("r4").iter().all(|(name, _, _)| name != review));
    // One provider request per turn, and only the pinned turn carries the
    // packet (its `local_reference` names no tool schema).
    let bodies: Vec<String> = provider
        .requests()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect();
    assert_eq!(bodies.len(), 3);
    assert!(bodies[0].contains("local_reference"));
    assert!(!bodies[1].contains("local_reference"));
    assert!(!bodies[2].contains("local_reference"));
}

/// A single-network book with one custody gap: 10 BTC leave the old wallet
/// and 9.9 BTC arrive in the new one a year later.
const GAP_BOOK: &str = "\
INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','at','2025');
INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
 ('old','w','p','Old','address','{\"network\":\"regtest\"}','2025'),
 ('new','w','p','New','address','{\"network\":\"regtest\"}','2025');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,occurred_at,confirmed_at,created_at,kind,kind_override,fiat_rate,fiat_value,review_status,note,description,counterparty,fiat_currency) VALUES
 ('out','w','p','old','out','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','BTC','outbound',1000000000000,0,'2024-01-01T00:00:00Z','2024','2024-01-02','withdrawal',NULL,20000,200000,'completed','','','','EUR'),
 ('return','w','p','new','return','cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc','BTC','inbound',990000000000,0,'2025-01-01T00:00:00Z','2025','2025-01-02','deposit',NULL,20000,198000,'completed','','','','EUR');
INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
";

/// `cg_` and the first 24 hex digits of the SHA-256 of the gap's identity
/// (profile, asset, sources, `->`, returns).
const GAP_ID: &str = "cg_e0a0c61895569958efc21027";

/// "Ask about this" on a custody gap: with `read_pinned_entity`, the gap's
/// local review packet is read first and reaches the model. Without the flag
/// nothing is read and the gap stays in the context as before; a gap the
/// book's gap search does not find is unbound and not read.
#[test]
fn test_pinned_custody_gap_is_read_for_the_model() {
    let mut sandbox = crate::desktop::book_with(GAP_BOOK);
    sandbox
        .set("KASSIBER_RUST_TEST_AI_TIME", TIME)
        .set("KASSIBER_RUST_TEST_AI_CHECKED_AT", CHECKED_AT);
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![answer("One."), answer("Two."), answer("Three.")],
    );
    // The records are asserted below; this scenario keeps no golden.
    let mut t = Transcript::new("ai_chat/pinned_custody_gap_read");
    let pinned = |id: &str, read: bool| {
        let mut args = json!({"model": "test-model", "tools_enabled": true,
            "tool_profile": "full", "permission_mode":"auto", "system_prompt_kind": "kassiber",
            "messages": [{"role": "user", "content": "Explain this."}],
            "screen_context": {"route": "/transfers", "entity_type": "custody_gap",
                "entity_id": id, "filters": {"tab": "gaps"}}});
        if read {
            args["read_pinned_entity"] = json!(true);
        }
        step(chat(args))
    };
    let records = session(
        &mut t,
        &sandbox,
        vec![
            step(json!({"kind": "ui.custody.gaps.list", "args": {}})),
            step(
                json!({"kind": "ai.providers.create", "args": {"name": "tool-local",
                "base_url": provider.base_url(), "kind": "local", "default_model": "test-model"}}),
            ),
            step(json!({"kind": "ai.providers.set_default", "args": {"name": "tool-local"}})),
            pinned(GAP_ID, true),
            pinned(GAP_ID, false),
            pinned("cg_000000000000000000000000", true),
        ],
    );
    let listed = records["r0"].last().unwrap();
    assert_eq!(listed["data"]["gaps"][0]["gap_id"], GAP_ID, "{listed}");
    let review = "ui.custody.gaps.review_context";
    let first = auto_reads(&records, "r3");
    assert_eq!(
        first.first(),
        Some(&(review.to_owned(), json!({"gap_id": GAP_ID}), json!(false))),
        "{first:?}"
    );
    let packet = records["r3"]
        .iter()
        .find(|r| r["kind"] == "ai.chat.tool_result" && r["data"]["call_id"] == "auto_read_1")
        .unwrap();
    assert_eq!(packet["data"]["ok"], true, "{packet}");
    assert_eq!(
        packet["data"]["envelope"]["data"]["gaps"][0]["gap_id"], GAP_ID,
        "{packet}"
    );
    assert!(auto_reads(&records, "r4")
        .iter()
        .all(|(name, _, _)| name != review));
    assert!(auto_reads(&records, "r5")
        .iter()
        .all(|(name, _, _)| name != review));
    let bodies: Vec<String> = provider
        .requests()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect();
    assert_eq!(bodies.len(), 3);
    // The packet reaches the model only on the pinned turn; the unpinned
    // turn still names the gap in its context, the unbound one does not.
    assert!(bodies[0].contains("990000000000"), "{}", bodies[0]);
    assert!(!bodies[1].contains("990000000000"));
    assert!(bodies[1].contains(GAP_ID));
    assert!(!bodies[2].contains("990000000000"));
    assert!(!bodies[2].contains("cg_000000000000000000000000"));
}

#[test]
fn encrypted_chat_creates_one_local_point_before_two_writes_and_blocks_on_capture_failure() {
    let pass = "disposable encrypted test project";
    let mut sandbox = Sandbox::encrypted_book(
        pass,
        &DESKTOP.replace("INSERT INTO settings", "INSERT OR REPLACE INTO settings"),
    );
    sandbox.with_book(false, |conn| {
        conn.execute_batch("DROP INDEX idx_chain_observer_instances_profile")
            .unwrap()
    });
    sandbox.set("KASSIBER_NO_EGRESS", "1");
    let provider = ScriptedProvider::new().unwrap();
    let note = |id: &str, text: &str| {
        function_call(
            id,
            "ui_transactions_metadata_update",
            &json!({"transaction":"b","note":text}).to_string(),
        )
    };
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(vec![note("denied", "Declined")], None),
            answer("Declined."),
            responses(
                vec![
                    function_call("snapshot", "status", "{}"),
                    note("one", "First"),
                    note("two", "Second"),
                ],
                None,
            ),
            answer("Done."),
            responses(vec![note("three", "Third")], Some("Working.")),
            Reply::json(401, r#"{"error":{"message":"provider failed"}}"#),
            responses(vec![note("blocked", "Not written")], None),
            answer("Stopped."),
        ],
    );
    let turn = |mode: &str| {
        chat(
            json!({"model":"test-model","tools_enabled":true,"tool_profile":"full","persist":true,
        "system_prompt_kind":"raw","system_prompt":"Use tools.","permission_mode":mode,
        "messages":[{"role":"user","content":"Add notes."}]}),
        )
    };
    let unlock = || {
        step(json!({"kind":"daemon.unlock","args":{"auth_response":{"passphrase_secret":pass}}}))
    };
    let inventory = || step(json!({"kind":"ui.backup.checkpoints"}));
    let blocked = Sandbox::path(&sandbox, "data/ai-checkpoints");
    let mut refused = step(turn("approval"));
    refused.consent.push("deny");
    // All assertions are local. Never bless or persist an unlocked session.
    let mut capture = Transcript::new("unused");
    let records = session(
        &mut capture,
        &sandbox,
        vec![
            unlock(),
            step(
                json!({"kind":"ai.providers.create","args":{"name":"tool-local","base_url":provider.base_url(),"kind":"local","default_model":"test-model"}}),
            ),
            step(json!({"kind":"ai.providers.set_default","args":{"name":"tool-local"}})),
            refused,
            inventory(),
            step(turn("full_access")),
            inventory(),
            step(turn("full_access")),
        ],
    );
    // This fixture needs a migration. Unlock protects the
    // project, but the denied turn must leave no AI restore point.
    let initial = records["r4"][0]["data"]["checkpoints"].as_array().unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0]["upgrade"], true);
    let upgrade = initial[0]["id"].as_str().unwrap();
    assert!(
        records["r3"]
            .iter()
            .any(|r| r["data"]["reason"] == "user_denied"),
        "{:?}",
        records["r3"]
    );
    let id = records["r5"].last().unwrap()["data"]["provenance"]["restore_point"]
        .as_str()
        .expect("restore point");
    let points = records["r6"][0]["data"]["checkpoints"].as_array().unwrap();
    let actions = records["r5"].last().unwrap()["data"]["provenance"]["write_actions"]
        .as_array()
        .unwrap();
    assert_eq!(actions.len(), 2);
    for action in actions {
        assert_eq!(action["tool"], "ui.transactions.metadata.update");
        assert_eq!(action["transaction"], "b");
        assert!(action["event"].is_string());
        assert_eq!(action.as_object().unwrap().len(), 3);
    }
    assert_ne!(actions[0]["event"], actions[1]["event"]);
    assert_eq!(points.len(), 2);
    assert_eq!(points[0], initial[0]);
    assert_eq!(points[1]["upgrade"], false);
    assert_eq!(points[1]["id"], id);
    let failed = records["r7"].last().unwrap();
    assert_eq!(failed["kind"], "error");
    let recovery = &failed["data"]["provenance"];
    let third = recovery["restore_point"].as_str().unwrap();
    assert_ne!(third, id);
    assert_eq!(recovery["write_actions"].as_array().unwrap().len(), 1);
    let stored: String = sandbox.with_book(false, |conn| conn.query_row(
        "SELECT provenance_json FROM ai_chat_messages WHERE session_id=? AND finish_reason='error' AND content='Working.'",
        [failed["data"]["session_id"].as_str().unwrap()], |r| r.get(0)).unwrap());
    assert_eq!(
        serde_json::from_str::<Value>(&stored).unwrap()["restore_point"],
        third
    );
    assert!(
        provider
            .bodies("responses")
            .iter()
            .map(|body| String::from_utf8_lossy(body))
            .any(|body| body.contains("upgrade_restore_points")
                && body.contains("database_migration"))
    );
    for call in ["one", "two"] {
        assert!(records["r5"]
            .iter()
            .any(|r| r["kind"] == "ai.chat.tool_result"
                && r["data"]["call_id"] == call
                && r["data"]["ok"] == true));
    }
    assert!(provider
        .bodies("responses")
        .iter()
        .all(|body| [upgrade, id, third]
            .iter()
            .all(|point| !String::from_utf8_lossy(body).contains(point))));
    let restored =
        import_backup(&blocked.join(format!("{id}.kassiber")), Some(pass), None).unwrap();
    let before = kassiber_store::encryption::open_backup_container(
        &restored.staging().join(kassiber_backup::DATABASE),
        pass,
    )
    .unwrap();
    let history =
        "SELECT count(*) FROM ai_chat_messages WHERE provenance_json LIKE '%restore_point%'";
    assert_eq!(
        before
            .query_row(history, [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        sandbox.with_book(false, |conn| conn
            .query_row(history, [], |r| r.get::<_, i64>(0))
            .unwrap()),
        2
    );
    std::fs::rename(&blocked, sandbox.path("preserved")).unwrap();
    std::fs::write(&blocked, b"obstruction").unwrap();
    let review = |action: &Value| {
        step(json!({
            "kind":"ui.transactions.history",
            "args":{"transaction":"b","limit":1,"include_event":action["event"]}
        }))
    };
    let denied = session(
        &mut capture,
        &sandbox,
        vec![
            unlock(),
            step(turn("full_access")),
            review(&actions[0]),
            review(&actions[1]),
        ],
    );
    for (rid, action) in ["r2", "r3"].into_iter().zip(actions) {
        let history = &denied[rid][0]["data"];
        assert_eq!(history["events"].as_array().unwrap().len(), 1);
        assert!(
            history["events"][0]["id"] == action["event"]
                || history["included_event"]["id"] == action["event"]
        );
    }
    assert!(denied["r1"]
        .iter()
        .any(|r| r["kind"] == "ai.chat.tool_result" && r["data"]["reason"] == "checkpoint_failed"));
    assert_eq!(std::fs::read(blocked).unwrap(), b"obstruction");
    let note = "SELECT note FROM transactions WHERE id='b'";
    let read = |conn: &kassiber_store::rusqlite::Connection| {
        conn.query_row(note, [], |r| r.get::<_, Option<String>>(0))
            .unwrap()
    };
    assert_eq!(read(&before).as_deref(), Some(""));
    assert_eq!(sandbox.with_book(false, read).as_deref(), Some("Third"));
}

/// Compare a typed question, a bare drop and the CLI over the same file.
/// Measure serialized requests, never infer provider latency or model quality.
#[test]
fn table_sharing_benchmark() {
    let sandbox = book();
    let source = sandbox.path("canary-exchange.csv");
    std::fs::write(&source,"Date,Type,Amount,Asset,Note\n2025-01-02,Deposit,0.01012345,BTC,canary-private-1\n2025-01-03,Withdrawal,0.0007,BTC,canary-private-2\n").unwrap();
    let cli = sandbox.machine(&[
        "wallets",
        "analyze-file",
        "--file",
        source.to_str().unwrap(),
    ]);
    let cli = cli.json();
    assert_eq!(cli["data"]["mapped"], 2);
    let mcp = sandbox.machine(&["mcp", "tools"]).json();
    let catalog = mcp["data"]["tools"].as_array().unwrap();
    assert!(!catalog.iter().any(|t| t["name"] == "wallets_analyze_file"));
    eprintln!(
        "MCP {} / {}: {} tools, no chat attachment grant",
        mcp["data"]["grant"],
        mcp["data"]["agent_access"],
        catalog.len()
    );
    let provider = ScriptedProvider::new().unwrap();
    let mut t = Transcript::new("ai_chat/table_sharing");
    let mut live = Live::start(&sandbox);
    for request in [
        json!({"kind":"ai.providers.create","args":{"name":"tool-local","base_url":provider.base_url(),"kind":"local","default_model":"test-model"}}),
        json!({"kind":"ai.providers.set_default","args":{"name":"tool-local"}}),
    ] {
        let reply = live.send(&mut t, &sandbox, request);
        assert_ne!(reply["kind"], "error", "{reply}");
    }
    let stage=live.send(&mut t,&sandbox,json!({"kind":"internal.document_import.stage","args":{"source_file":source,"purpose":"chat_attachment"}}));
    let stale=live.send(&mut t,&sandbox,chat(json!({
        "model":"test-model", "expected_provider":{"name":"tool-local","kind":"local","base_url":"http://127.0.0.1:1"},
        "messages":[{"role":"user","content":"old conversation"}]
    })));
    assert_eq!(stale["error"]["code"], "ai_provider_changed", "{stale}");
    let changed = live.send(&mut t,&sandbox,chat(json!({
        "model":"test-model", "expected_provider":{"name":"tool-local","kind":"local","base_url":provider.base_url(),"agent_access":"restricted"},
        "messages":[{"role":"user","content":"stale permissions"}]
    })));
    assert_eq!(changed["error"]["code"], "ai_provider_changed", "{changed}");
    let token = stage["data"]["document_token"]
        .as_str()
        .expect("staged table");
    assert!(provider.requests().is_empty());
    for mode in ["full", "private"] {
        for bare in [false, true] {
            let start = provider.requests().len();
            let mut replies = vec![];
            if !bare {
                replies.push(responses(
                    vec![function_call(
                        "analysis",
                        "ui_wallets_analyze_file",
                        r#"{"file":"file-1"}"#,
                    )],
                    None,
                ));
            }
            replies.push(answer("Checked."));
            provider.queue("POST", "responses", replies);
            live.write(&json!({"request_id":"check","kind":"ai.chat","args":{
                "model":"test-model","system_prompt_kind":"kassiber","tools_enabled":true,
                "sharing":mode,"analyze_tables":bare,"permission_mode":"full_access",
                "messages":[{"role":"user","content":"Check this table."}],
                "attachments":[{"token":token,"new":true,"label":"canary-label"}]}}));
            let mut checked = false;
            loop {
                let record: Value = serde_json::from_str(&live.read()).unwrap();
                match record["kind"].as_str().unwrap() {
                    "ai.chat.tool_result" => {
                        let data = &record["data"]["envelope"]["data"];
                        for key in ["rows_read", "mapped", "errors", "next_step"] {
                            assert_eq!(data[key], cli["data"][key], "{record}");
                        }
                        checked = true;
                    }
                    "error" | "ai.chat.tool_consent_required" => panic!("{record}"),
                    "ai.chat" => break,
                    _ => {}
                }
            }
            assert!(checked);
            let requests = provider.requests();
            let requests = &requests[start..];
            assert_eq!(requests.len(), if bare { 1 } else { 2 });
            let body: Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();
            let tools = body["tools"].as_array().unwrap();
            if bare {
                assert_eq!(tools.len(), 1);
                assert_eq!(tools[0]["name"], "ui_wallets_analyze_file");
            }
            let wire = requests
                .iter()
                .map(|r| String::from_utf8_lossy(&r.body))
                .collect::<String>();
            assert!(wire.contains("rows_read") && wire.contains("mapped"));
            for marker in ["canary-private-1", "0.01012345", "canary-exchange.csv"] {
                assert_eq!(
                    wire.contains(marker),
                    mode == "full" && !bare,
                    "{mode} bare={bare} {marker}"
                );
            }
            assert!(!wire.contains(token));
            if mode == "private" || bare {
                assert!(!wire.contains("canary-label"));
            }
            eprintln!(
                "{mode} bare={bare}: {} requests, {} schemas, {} bytes",
                requests.len(),
                tools.len(),
                wire.len()
            );
        }
    }
    // A follow-up can plan and apply without receiving the cells. Give the
    // scripted model only what it could have read from the HTTP request.
    let start = provider.requests().len();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                vec![function_call(
                    "plan",
                    "ui_wallets_import_attachment_plan",
                    r#"{"file":"file-1","new_wallet":{"label":"Example"}}"#,
                )],
                None,
            ),
            Reply::computed(|body| {
                let input: Value = serde_json::from_slice(body).unwrap();
                let output = input["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["type"] == "function_call_output")
                    .unwrap();
                let plan: Value = serde_json::from_str(output["output"].as_str().unwrap()).unwrap();
                let args = plan["summary"]["apply_with"].clone();
                assert_eq!(args.as_object().unwrap().len(), 1);
                assert!(args["plan_ref"].as_str().unwrap().starts_with("import-"));
                assert!(!output.to_string().contains("plan_digest"));
                assert!(!output.to_string().contains("sha256"));
                responses(
                    vec![function_call(
                        "apply",
                        "ui_wallets_import_attachment_apply",
                        &args.to_string(),
                    )],
                    None,
                )
            }),
            answer("Done."),
        ],
    );
    live.write(&json!({"request_id":"import","kind":"ai.chat","args":{
        "model":"test-model","system_prompt_kind":"kassiber","tools_enabled":true,
        "sharing":"private","permission_mode":"approval",
        "messages":[{"role":"user","content":"Import the table into a new wallet Example."}],
        "attachments":[{"token":token}]}}));
    let mut approved = false;
    let mut applied = false;
    loop {
        let record: Value = serde_json::from_str(&live.read()).unwrap();
        let data = &record["data"];
        match record["kind"].as_str().unwrap() {
            "ai.chat.tool_consent_required" => {
                assert_eq!(data["name"], "ui.wallets.import_attachment.apply", "{data}");
                assert_eq!(data["arguments_preview"]["plan"]["rows"]["to_import"], 2);
                assert_eq!(
                    data["arguments_preview"]["plan"]["target"]["label"],
                    "Example"
                );
                live.write(&json!({"request_id":"approve","kind":"ai.tool_call.consent","args":{"target_request_id":"import","call_id":data["call_id"],"decision":"allow_once"}}));
                approved = true;
            }
            "ai.chat.tool_result" => {
                assert_eq!(data["ok"], true, "{data}");
                if data["call_id"] == "apply" {
                    applied = data["envelope"]["data"]["applied"] == true;
                    assert_eq!(data["envelope"]["data"]["wallet_transaction_count"], 2);
                }
            }
            "error" => panic!("{record}"),
            "ai.chat" => break,
            _ => {}
        }
    }
    assert!(approved && applied);
    assert!(
        String::from_utf8_lossy(&provider.requests().last().unwrap().body)
            .contains("wallet_transaction_count")
    );
    for request in &provider.requests()[start..] {
        let body = String::from_utf8_lossy(&request.body);
        assert!(!body.contains("canary-") && !body.contains("0.01012345"));
    }
    // A real read on the newly imported book. Withhold the first result,
    // then allow the second, and compare the rows with both external paths.
    let mut local = Value::Null;
    for decision in ["deny", "allow_once", "withhold"] {
        let start = provider.requests().len();
        provider.queue(
            "POST",
            "responses",
            vec![
                responses(
                    vec![function_call("txs", "ui_transactions_list", "{}")],
                    None,
                ),
                answer("Done."),
            ],
        );
        live.write(&json!({"request_id":decision,"kind":"ai.chat","args":{
            "model":"test-model","system_prompt_kind":"kassiber","tools_enabled":true,
            "sharing":"private","permission_mode":if decision=="withhold" {"full_access"} else {"auto"},
            "expected_provider":{"name":"tool-local","kind":"local","base_url":provider.base_url(),"agent_access":"full"},
            "messages":[{"role":"user","content":"List my transactions."}]}}));
        loop {
            let record: Value = serde_json::from_str(&live.read()).unwrap();
            let data = &record["data"];
            match record["kind"].as_str().unwrap() {
                "ai.chat.tool_consent_required" => {
                    assert_ne!(decision, "withhold");
                    assert_eq!(data["name"], "ai.share_result", "{data}");
                    assert_eq!(data["arguments_preview"]["source"], "ui.transactions.list");
                    live.write(&json!({"request_id":"share","kind":"ai.tool_call.consent","args":{"target_request_id":decision,"call_id":data["call_id"],"decision":decision}}));
                }
                "ai.chat.tool_result" if data["call_id"] == "txs" => {
                    assert_eq!(data["ok"], true, "{data}");
                    local = data["envelope"]["data"]["txs"].clone();
                    assert_eq!(local.as_array().map(Vec::len), Some(2), "{data}");
                }
                "error" => panic!("{record}"),
                "ai.chat" => break,
                _ => {}
            }
        }
        let requests = provider.requests();
        assert_eq!(requests.len(), start + 2);
        let wire = String::from_utf8_lossy(&requests[start + 1].body);
        assert_eq!(wire.contains("sharing_declined"), decision == "deny");
        assert_eq!(wire.contains("sharing_restricted"), decision == "withhold");
        for row in local.as_array().unwrap() {
            assert_eq!(
                wire.contains(row["id"].as_str().unwrap()),
                decision == "allow_once"
            );
        }
    }
    live.write(&json!({"request_id":"end","kind":"daemon.shutdown"}));
    live.finish();
    use std::os::unix::fs::PermissionsExt;
    let access = sandbox.path("agents.json");
    std::fs::write(
        &access,
        r#"{"agent_access":"full","grant":"read","mcp_enabled":true,"schema_version":1}"#,
    )
    .unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mcp = sandbox
        .machine(&[
            "mcp",
            "call",
            "--workspace",
            "Demo",
            "--profile",
            "Main",
            "--tool",
            "transactions_list",
            "--arguments",
            "{}",
        ])
        .json();
    let cli = sandbox.machine(&["transactions", "list"]).json();
    let ids = |rows: &Value| {
        let mut ids = rows
            .as_array()
            .expect("transaction rows")
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        ids.sort();
        ids
    };
    assert!(mcp["data"]["data"]["txs"].is_array(), "{mcp}");
    assert_eq!(ids(&local), ids(&mcp["data"]["data"]["txs"]));
    assert_eq!(ids(&local), ids(&cli["data"]));
}
