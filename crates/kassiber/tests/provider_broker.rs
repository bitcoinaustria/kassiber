//! `kassiber --provider-broker` and `kassiber --provider-broker-mcp` as the
//! daemon and a provider CLI start them (plan 23): the JSONL status answer
//! for a runtime whose CLI cannot be found, a malformed scope refused,
//! termination signals, and the MCP child forwarding a call through a real
//! tool-bridge socket.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kassiber_provider_broker::bridge::mcp_command;
use kassiber_provider_broker::protocol::{BrokerToolDefinition, EventSink};
use kassiber_provider_broker::ToolBridge;
use serde_json::{json, Value};

/// The product binary with nothing of this process's environment but a
/// `PATH` holding no provider CLI, a private `HOME` and temporary root.
fn broker(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kassiber"));
    let empty = home.join("empty-bin");
    std::fs::create_dir_all(&empty).unwrap();
    command
        .args(args)
        .env_clear()
        .env("PATH", &empty)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("KASSIBER_AI_BROKER_TMPDIR", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// One JSON-RPC exchange with the MCP child.
fn exchange(
    stdin: &mut std::process::ChildStdin,
    stdout: &mut BufReader<std::process::ChildStdout>,
    message: Value,
) -> Value {
    stdin.write_all(format!("{message}\n").as_bytes()).unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn the_mcp_child_forwards_calls_through_the_bridge_socket() {
    let tools = vec![BrokerToolDefinition::new(
        "ui_reports_summary",
        "Read the summary",
        r#"{"type":"object","properties":{"year":{"type":"integer"}}}"#,
    )
    .unwrap()];
    let (events, captured) = EventSink::capture();
    let bridge = std::sync::Arc::new(ToolBridge::start(&tools, events).unwrap());
    let cwd = tempfile::tempdir().unwrap();
    let command = mcp_command(cwd.path(), &tools, &bridge).unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut child = broker(
        home.path(),
        &["--provider-broker-mcp", &command[2], &command[3]],
    )
    .spawn()
    .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let init = exchange(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "fake-cli", "version": "1"}}}),
    );
    assert_eq!(
        init["result"]["serverInfo"],
        json!({"name": "kassiber", "version": "1.0.0"})
    );
    assert_eq!(
        init["result"]["instructions"],
        "Typed, capability-scoped Kassiber accounting tools."
    );
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
        .unwrap();

    let listed = exchange(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    assert_eq!(
        listed["result"]["tools"],
        json!([{
            "name": "ui_reports_summary",
            "description": "Read the summary",
            "inputSchema": {"type": "object", "properties": {"year": {"type": "integer"}}},
            "annotations": {"readOnlyHint": false, "destructiveHint": false},
        }])
    );

    // The call blocks until the daemon answers through the bridge.
    let answering = std::sync::Arc::clone(&bridge);
    let answer = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(event) = captured.events().pop() {
                let call_id = event["call_id"].as_str().unwrap().to_owned();
                answering.resolve(&[json!({"call_id": call_id, "output": "{\"total\":\"1\"}"})]);
                return event;
            }
            assert!(Instant::now() < deadline, "no tool_call event");
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let called = exchange(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
               "params": {"name": "ui_reports_summary", "arguments": {"year": 2025}}}),
    );
    let event = answer.join().unwrap();
    assert_eq!(event["type"], "tool_call");
    assert_eq!(event["name"], "ui_reports_summary");
    assert_eq!(event["arguments"], json!({"year": 2025}));
    assert_eq!(
        called["result"],
        json!({"content": [{"type": "text", "text": "{\"total\":\"1\"}"}]})
    );

    let refused = exchange(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
               "params": {"name": "ui_wallets_sync", "arguments": {}}}),
    );
    assert_eq!(refused["error"]["code"], -32602);
    assert_eq!(refused["error"]["message"], "Unknown tool: ui_wallets_sync");

    drop(stdin);
    assert_eq!(child.wait().unwrap().code(), Some(0));
    bridge.close().unwrap();
}

// GitHub Copilot over ACP against a fake `copilot` (plan 23, step 2).
#[path = "provider_broker/acp.rs"]
mod acp;
