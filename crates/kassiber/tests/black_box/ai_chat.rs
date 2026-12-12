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

fn broker_log(sandbox: &Sandbox) -> String {
    std::fs::read_to_string(sandbox.path("broker/fake_broker.sh.log")).unwrap_or_default()
}

fn chat(args: Value) -> Value {
    json!({"kind": "ai.chat", "args": args})
}

#[test]
fn test_broker_chat_tool_round_and_resumed_cursor() {
    let sandbox = book();
    let before = sandbox.dump();
    let mut t = Transcript::new("ai_chat/broker_chat_tool_round_and_resumed_cursor");
    let hello = json!({"role": "user", "content": "hello"});
    let shown = json!({"role": "assistant", "content": "Checking all good"});
    let thanks = json!({"role": "user", "content": "thanks"});
    let more = json!({"role": "user", "content": "more"});
    let last_leg = json!({"role": "assistant", "content": "all good"});
    let turn = |messages: Value, tools: bool| Step {
        request: Box::new(move |seen| {
            let mut args = json!({"provider": "codex", "model": "default",
                "session_id": seen["session_id"], "messages": messages});
            if tools {
                args["tools_enabled"] = json!(true);
            }
            chat(args)
        }),
        consent: Vec::new(),
    };
    session(
        &mut t,
        &sandbox,
        vec![
            step(json!({"kind": "ai.providers.acknowledge", "args": {"name": "codex"}})),
            step(
                json!({"kind": "ai.providers.update", "args": {"name": "codex", "enabled": true}}),
            ),
            step(json!({"kind": "ui.chat.history.configure", "args": {"history": "on"}})),
            step(chat(
                json!({"provider": "codex", "model": "default", "tools_enabled": true,
                "persist": true, "options": {"fast_mode": true}, "messages": [hello]}),
            )),
            // A tool turn in the saved session: the broker streams
            // "Checking ", runs a tool, then "all good".
            turn(json!([hello, shown, thanks]), true),
            // The next prompt resumes the cursor: it was bound to every
            // leg's text the user saw, the transcript before the prompt.
            turn(json!([hello, shown, thanks, shown, more]), false),
            // A branch holding only the tool turn's last leg is not the
            // answer the user saw.
            turn(json!([hello, shown, thanks, last_leg, more]), false),
            // The plain turn's cursor resumes on the prompt after it.
            turn(
                json!([hello, shown, thanks, last_leg, more,
                    {"role": "assistant", "content": "plain answer"},
                    {"role": "user", "content": "again"}]),
                false,
            ),
            step(chat(
                json!({"provider": "codex", "model": "default", "persist": false,
                "messages": [{"role": "user", "content": "private"}]}),
            )),
        ],
    );
    let log = broker_log(&sandbox);
    t.section("broker log", &sandbox.scrub(&log));
    t.changes(&sandbox, &before, "after the session");
    let chats: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["command"] == "chat")
        .collect();
    assert_eq!(chats.len(), 6);
    let cursors: Vec<Value> = chats
        .iter()
        .map(|chat| chat["options"]["provider_session_id"].clone())
        .collect();
    assert_eq!(
        cursors,
        [
            Value::Null,
            Value::Null,
            json!("native-cursor-1"),
            Value::Null,
            json!("native-cursor-2"),
            Value::Null
        ]
    );
    assert_eq!(chats[5]["options"]["stateless_session"], true);
    t.finish();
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
            let undo = &outputs[*id]["envelope"]["data"]["undo"];
            function_call(
                &format!("undo_{id}"),
                undo["tool"].as_str().unwrap(),
                &python_dumps(&undo["arguments"]),
            )
        })
        .collect();
    responses(calls, None)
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
    let mut sent = String::new();
    for request in provider.requests() {
        let _ = writeln!(
            sent,
            "{} {} {:?}\n{}",
            request.method,
            request.path,
            request.authorization,
            String::from_utf8_lossy(&request.body)
        );
    }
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
            "tool_profile": "full", "system_prompt_kind": "kassiber",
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
            "tool_profile": "full", "system_prompt_kind": "kassiber",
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

/// A failed tool call carries one trace id in its chat record, in the
/// model's copy of the result and in the daemon's log record, which names
/// the turn's request, the tool, the argument keys and the error code but
/// never an argument value (docs/reference/logging.md#ai-tool-failures). The
/// turn reads it back with ui_diagnostics_recent_failures; another chat cannot.
#[test]
fn test_failed_tool_call_is_traced_and_read_back_by_its_chat() {
    let mut sandbox = crate::desktop::book_with(PINNED_BOOK);
    sandbox
        .set("KASSIBER_RUST_TEST_AI_TIME", TIME)
        .set("KASSIBER_RUST_TEST_AI_CHECKED_AT", CHECKED_AT);
    let provider = ScriptedProvider::new().unwrap();
    provider.queue(
        "POST",
        "responses",
        vec![
            responses(
                vec![function_call(
                    "call_bad",
                    "ui_journals_quarantine",
                    r#"{"limit": 5, "bogus_field": "synthetic-value-73"}"#,
                )],
                None,
            ),
            responses(
                vec![function_call(
                    "call_recent",
                    "ui_diagnostics_recent_failures",
                    "{}",
                )],
                None,
            ),
            // A given but empty filter matches nothing.
            responses(
                vec![function_call(
                    "call_empty",
                    "ui_diagnostics_recent_failures",
                    r#"{"tool": ""}"#,
                )],
                None,
            ),
            answer("Done."),
            // A second chat: another turn and no saved session.
            responses(
                vec![function_call(
                    "call_other",
                    "ui_diagnostics_recent_failures",
                    "{}",
                )],
                None,
            ),
            answer("Nothing."),
        ],
    );
    // The records are asserted below; this scenario keeps no golden.
    let mut t = Transcript::new("ai_chat/failed_tool_traced");
    let records = session(
        &mut t,
        &sandbox,
        vec![
            step(
                json!({"kind": "ai.providers.create", "args": {"name": "tool-local",
                "base_url": provider.base_url(), "kind": "local", "default_model": "test-model"}}),
            ),
            step(json!({"kind": "ai.providers.set_default", "args": {"name": "tool-local"}})),
            step(chat(json!({"model": "test-model", "tools_enabled": true,
                "tool_profile": "full", "system_prompt_kind": "kassiber",
                "messages": [{"role": "user", "content": "Show the quarantine."}]}))),
            step(json!({"kind": "ui.logs.snapshot"})),
            step(chat(json!({"model": "test-model", "tools_enabled": true,
                "tool_profile": "full", "system_prompt_kind": "kassiber",
                "messages": [{"role": "user", "content": "Anything failing?"}]}))),
        ],
    );
    let result = records["r2"]
        .iter()
        .find(|r| r["kind"] == "ai.chat.tool_result" && r["data"]["call_id"] == "call_bad")
        .unwrap();
    assert_eq!(result["data"]["ok"], false, "{result}");
    let trace = result["data"]["trace_id"].as_str().unwrap().to_owned();
    assert!(trace.starts_with("tr-"), "{trace}");
    let bodies: Vec<String> = provider
        .requests()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect();
    assert!(bodies[1].contains(&trace), "the model sees the trace id");
    let snapshot = &records["r3"][0]["data"]["records"];
    let failure = snapshot
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["module"] == "kassiber.ai.failure")
        .unwrap_or_else(|| panic!("{snapshot}"));
    let fields = &failure["fields"];
    assert_eq!(fields["trace_id"]["value"], trace.as_str());
    assert_eq!(fields["request_id"]["value"], "r2");
    assert_eq!(fields["tool"]["value"], "ui.journals.quarantine");
    assert_eq!(fields["surface"]["value"], "chat");
    assert_eq!(fields["error_code"]["value"], "validation");
    assert_eq!(fields["arg_names"]["value"], "limit,bogus_field");
    let text = snapshot.to_string();
    assert!(!text.contains("synthetic-value-73"), "{text}");
    assert!(!text.contains("Show the quarantine"), "{text}");
    // The same turn reads its failure back by trace id, keys only.
    let recent = |rid: &str, call: &str| {
        records[rid]
            .iter()
            .find(|r| r["kind"] == "ai.chat.tool_result" && r["data"]["call_id"] == call)
            .unwrap()["data"]
            .clone()
    };
    let own = recent("r2", "call_recent");
    assert_eq!(own["ok"], true, "{own}");
    let data = &own["envelope"]["data"];
    assert_eq!(data["scope"], "chat_turn", "{data}");
    let listed = data["failures"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{data}");
    assert_eq!(listed[0]["trace_id"], trace.as_str());
    assert_eq!(listed[0]["tool"], "ui_journals_quarantine");
    assert_eq!(listed[0]["code"], "validation");
    assert_eq!(listed[0]["argument_keys"], json!(["limit", "bogus_field"]));
    assert!(!data.to_string().contains("synthetic-value-73"));
    let empty = recent("r2", "call_empty");
    assert_eq!(empty["envelope"]["data"]["failures"], json!([]), "{empty}");
    // Another chat in the same book and daemon sees none of it.
    let other = recent("r4", "call_other");
    assert_eq!(other["envelope"]["data"]["failures"], json!([]), "{other}");
}

#[test]
fn encrypted_chat_creates_one_local_point_before_two_writes_and_blocks_on_capture_failure() {
    let pass = "disposable encrypted test project";
    let mut sandbox = Sandbox::encrypted_book(
        pass,
        &DESKTOP.replace("INSERT INTO settings", "INSERT OR REPLACE INTO settings"),
    );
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
            responses(vec![note("one", "First"), note("two", "Second")], None),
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
    assert_eq!(
        records["r4"][0]["data"]["checkpoints"],
        json!([]),
        "{:?}",
        records["r4"]
    );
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
    assert_eq!(points.len(), 1);
    assert_eq!(points[0]["id"], id);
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
    for call in ["one", "two"] {
        assert!(records["r5"]
            .iter()
            .any(|r| r["kind"] == "ai.chat.tool_result"
                && r["data"]["call_id"] == call
                && r["data"]["ok"] == true));
    }
    assert!(provider.bodies("responses").iter().all(|body| [id, third]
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
    assert_ne!(read(&before).as_deref(), Some("Second"));
    assert_eq!(sandbox.with_book(false, read).as_deref(), Some("Third"));
}
