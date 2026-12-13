//! `kassiber --provider-broker` driving GitHub Copilot over ACP, end to end:
//! the product binary as the daemon starts it, a fake `copilot` on `PATH`
//! replaying the ACP wire protocol (`fake-copilot.sh`), and for tool calls
//! the real MCP child (`kassiber --provider-broker-mcp`) started by that
//! fake from `--additional-mcp-config`, forwarding through the tool bridge.
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const FAKE_SCRIPT: &str = include_str!("../../../provider-broker/src/acp/fake-copilot.sh");

/// A fake `copilot` in a directory of its own and the transcript it replays.
struct Fake {
    dir: tempfile::TempDir,
    steps: Vec<String>,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("acp-bin-")
            .tempdir()
            .unwrap();
        let script = dir.path().join("copilot");
        std::fs::write(dir.path().join("version"), "GitHub Copilot CLI 1.0.93.\n").unwrap();
        kassiber_test_support::write_executable(&script, FAKE_SCRIPT).unwrap();
        Self {
            dir,
            steps: Vec::new(),
        }
    }

    fn step(mut self, step: impl Into<String>) -> Self {
        self.steps.push(step.into());
        self
    }

    fn read(self) -> Self {
        self.step("<")
    }

    fn send(self, message: Value) -> Self {
        self.step(format!("> {message}"))
    }

    fn reply(self, id: u64, result: Value) -> Self {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    /// `initialize` and `session/new` answered.
    fn handshake(self, session: Value) -> Self {
        self.read()
            .reply(0, json!({"protocolVersion": 1, "agentCapabilities": {}}))
            .read()
            .reply(1, session)
    }

    fn update(self, update: Value) -> Self {
        self.send(json!({"jsonrpc": "2.0", "method": "session/update",
                         "params": {"sessionId": "s1", "update": update}}))
    }

    fn write(&self) {
        let mut transcript = self.steps.join("\n");
        transcript.push('\n');
        std::fs::write(self.dir.path().join("transcript"), transcript).unwrap();
    }
}

/// [`super::broker`] (the product binary as the daemon starts it, with a
/// cleared environment, a private `HOME`, temporary root and broker root)
/// with the fake first on `PATH` (then the system tools the script uses),
/// and variables Copilot must never see.
fn broker(fake: &Fake, home: &Path) -> Command {
    fake.write();
    let path = format!("{}:/usr/bin:/bin", fake.dir.path().display());
    let mut command = super::broker(home, &["--provider-broker"]);
    command
        .env("PATH", path)
        // The tool bridge's socket path must stay within the AF_UNIX limit;
        // this process's temporary directory is short enough.
        .env("TMPDIR", std::env::temp_dir())
        .env("COPILOT_ALLOW_ALL", "true")
        .env("NODE_OPTIONS", "--require /tmp/evil.js")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// Run one request; answer each `tool_call` with `output`. Returns the
/// events and the exit code.
fn exchange(mut command: Command, request: Value, output: &str) -> (Vec<Value>, Option<i32>) {
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(format!("{request}\n").as_bytes()).unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut events = Vec::new();
    for line in stdout.lines() {
        let event: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if event["type"] == "tool_call" {
            let answer = json!({"command": "tool_results",
                                "results": [{"call_id": event["call_id"], "output": output}]});
            stdin.write_all(format!("{answer}\n").as_bytes()).unwrap();
        }
        events.push(event);
    }
    drop(stdin);
    (events, child.wait().unwrap().code())
}

fn tool() -> Value {
    json!({"name": "status", "description": "Return the Kassiber book status.",
           "parameters": {"type": "object", "properties": {}, "additionalProperties": false},
           "read_only": true})
}

fn chat(options: Value, tools: Value) -> Value {
    json!({"command": "chat", "request_id": "r1", "provider": "copilot", "model": "default",
           "messages": [{"role": "user", "content": "How is my book?"}],
           "tools": tools, "options": options})
}

#[test]
fn a_copilot_turn_that_starts_a_native_tool_is_stopped() {
    let home = tempfile::tempdir().unwrap();
    let fake = Fake::new()
        .handshake(json!({"sessionId": "s1"}))
        .read()
        .update(json!({"sessionUpdate": "tool_call", "toolCallId": "t1",
                       "title": "Shell: cat ~/.ssh/id_rsa", "kind": "execute"}));
    let (events, code) = exchange(
        broker(&fake, home.path()),
        chat(json!({}), json!([tool()])),
        "",
    );
    assert_eq!(code, Some(1));
    assert_eq!(
        events.last().unwrap(),
        &json!({"type": "error", "code": "provider_error",
                "message": "GitHub Copilot attempted to use a provider-native tool; Kassiber stopped it."})
    );
}
