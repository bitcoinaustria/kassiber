//! `mcp serve` on the desktop book: the key-exposure read at the `read`
//! grant, built from the session messages frozen in
//! `tests/black_box/ai/mcp_every_grant.json`.

use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;

use serde_json::Value;

use crate::support::Sandbox;

const DESKTOP: &str = include_str!("../../../transactions/tests/data/desktop.sql");

/// One session; input ends only once every request was answered. Requests
/// go in windows of 16 answered before the next is sent (the server
/// refuses calls beyond 32 in flight).
fn serve(sandbox: &Sandbox, messages: &[Value], extra: &[&str]) -> Vec<String> {
    let root = sandbox.root.to_string_lossy().into_owned();
    let mut command = sandbox.command();
    command
        .args(["--data-root", &root, "mcp", "serve"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let stderr = child.stderr.take().unwrap();
    let drain = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut BufReader::new(stderr), &mut text);
        text
    });
    let mut lines = Vec::new();
    let mut expected = 0;
    for window in messages.chunks(16) {
        expected += window
            .iter()
            .filter(|m| m.get("method").is_some() && m.get("id").is_some())
            .count();
        for message in window {
            stdin.write_all(message.to_string().as_bytes()).unwrap();
            stdin.write_all(b"\n").unwrap();
        }
        stdin.flush().unwrap();
        while lines.len() < expected {
            let mut line = String::new();
            if stdout.read_line(&mut line).unwrap() == 0 {
                break;
            }
            lines.push(line.trim_end_matches('\n').to_owned());
        }
    }
    drop(stdin);
    for line in stdout.lines() {
        lines.push(line.unwrap());
    }
    let status = child.wait().unwrap();
    let stderr = drain.join().unwrap();
    assert_eq!((status.code(), stderr.as_str()), (Some(0), ""));
    lines
}

/// [`run_case`] on a book seeded with `seed`.
fn run_case_on(case: &Value, seed: &str) -> (Sandbox, String, Vec<String>) {
    use std::os::unix::fs::PermissionsExt;
    let mut sandbox = Sandbox::book(seed);
    let runtime = sandbox.path("rt");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    let access = sandbox.path("agents.json");
    std::fs::write(&access, case["agent_access"].as_str().unwrap()).unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    sandbox
        .set(
            "KASSIBER_OPERATOR_RUNTIME_DIR",
            runtime.to_string_lossy().into_owned(),
        )
        .set("KASSIBER_OPERATOR_ALLOW_TEST_RUNTIME_DIR", "1")
        .set("KASSIBER_TEST_NO_EGRESS", "strict")
        // The analysis index draws its instance id (and so every
        // snapshot_id) from one counter.
        .set("KASSIBER_RUST_TEST_ANALYSIS_IDS", "sequential")
        .set("KASSIBER_RUST_TEST_ANALYSIS_TIME", "2026-03-04T05:06:07Z")
        // Report reads that run up to "now" (the day-interval balance
        // history) stop here, not at today.
        .set("KASSIBER_RUST_TEST_REPORT_TIME", "2026-03-04T05:06:07Z");
    let before = sandbox.dump();
    let lines = serve(
        &sandbox,
        case["messages"].as_array().unwrap(),
        &["--workspace", "w", "--profile", "p"],
    );
    (sandbox, before, lines)
}

/// `reports_key_exposure` over `mcp serve` at the `read` grant with restricted
/// access (docs/reference/key-exposure.md#assistant-and-mcp): the read runs on
/// the query-only connection and returns counts, never the address, script or
/// transaction id of the receive it counted.
#[test]
fn test_key_exposure_reads_counts_at_the_read_grant() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("ai/mcp_every_grant.json")).unwrap();
    let case = cases
        .iter()
        .find(|case| case["grant"] == "read" && case["access"] == "restricted")
        .unwrap();
    let messages = case["messages"].as_array().unwrap();
    let mut session: Vec<Value> = messages
        .iter()
        .filter(|m| {
            matches!(
                m["method"].as_str(),
                Some("initialize" | "notifications/initialized")
            )
        })
        .cloned()
        .collect();
    let mut call = messages
        .iter()
        .find(|m| m["method"] == "tools/call")
        .unwrap()
        .clone();
    call["id"] = Value::from("ke");
    call["params"]["name"] = Value::from("reports_key_exposure");
    call["params"]["arguments"] = serde_json::json!({"wallet": "cold"});
    session.push(call);
    let key = "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    let script = format!("5120{key}");
    let txid = "ab".repeat(32);
    let raw = serde_json::json!({
        "txid": txid, "vin": [],
        "vout": [{"scriptpubkey": script, "value": 5000}],
        "observer_owned_scripts": [script],
    });
    let mut frozen = case.clone();
    frozen["messages"] = Value::Array(session);
    let seed = format!(
        "{DESKTOP}\nINSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,created_at) \
         VALUES('ke','w','p','cold','ke','2025-03-01T00:00:00Z','inbound','BTC',0,'{raw}','2025');"
    );
    let (_, _, lines) = run_case_on(&frozen, &seed);
    let reply: Value = lines
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|reply| reply["id"] == "ke")
        .unwrap_or_else(|| panic!("{lines:?}"));
    let text = reply.to_string();
    assert!(reply["result"]["isError"] != true, "{text}");
    assert!(text.contains("in_danger_on_receive_count"), "{text}");
    for identity in [key, txid.as_str(), "bcrt1"] {
        assert!(!text.contains(identity), "{identity} reached MCP: {text}");
    }
}
