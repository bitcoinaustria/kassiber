//! `mcp serve` on the desktop book: the key-exposure read at the `read`
//! grant, built from the session messages frozen in
//! `tests/black_box/ai/mcp_every_grant.json`.

use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;

use serde_json::Value;

use crate::support::Sandbox;

const DESKTOP: &str = include_str!("../../../transactions/tests/data/desktop.sql");

#[test]
fn encrypted_mcp_protects_each_write_without_granting_restore_or_file_access() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::encrypted_book(
        "temporary mcp test",
        &DESKTOP.replace("INSERT INTO settings", "INSERT OR REPLACE INTO settings"),
    );
    let access = sandbox.path("agents.json");
    std::fs::write(&access, r#"{"agent_access":"full","grant":"accounting_decisions","mcp_enabled":true,"schema_version":1}"#).unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    let call = |tool: &str, args: &str| {
        sandbox.machine(&[
            "mcp",
            "call",
            "--workspace",
            "w",
            "--profile",
            "p",
            "--tool",
            tool,
            "--arguments",
            args,
        ])
    };
    let root = sandbox.root.join("ai-checkpoints");
    for tool in [
        "chat_files_inspect",
        "backup_checkpoints",
        "backup_apply",
        "imports_rollback",
    ] {
        let out = call(tool, "{}");
        assert_eq!(
            out.json()["error"]["code"],
            "unknown_tool",
            "{}",
            out.text()
        );
    }
    assert!(!root.exists());
    for (i, note) in ["First", "Second"].iter().enumerate() {
        let out = call(
            "transactions_metadata_update",
            &serde_json::json!({"transaction":"b","note":note}).to_string(),
        );
        assert_eq!(out.code, 0, "{}", out.text());
        assert!(!out.text().contains("restore_point"));
        let mut archives = 0;
        for entry in std::fs::read_dir(&root).unwrap().map(Result::unwrap) {
            assert!(entry.file_type().unwrap().is_file());
            if entry.file_name() != ".capture.lock" {
                assert!(entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "kassiber"));
                archives += 1;
            }
        }
        assert_eq!(archives, i + 1);
        assert_eq!(
            sandbox.with_book(false, |conn| conn
                .query_row("SELECT note FROM transactions WHERE id='b'", [], |r| r
                    .get::<_, String>(
                    0
                ))
                .unwrap()),
            *note
        );
    }
}

/// One session; input ends only once every request was answered. Requests
/// go in windows of 16 answered before the next is sent (the server
/// refuses calls beyond 32 in flight).
pub(super) fn serve(sandbox: &Sandbox, messages: &[Value], extra: &[&str]) -> Vec<String> {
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

#[test]
fn annual_export_requires_operator_and_returns_only_confirmed_files() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("ai/mcp_every_grant.json")).unwrap();
    let seed = "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','fixed');
        INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
        VALUES('p','w','Book','EUR','at','fixed');
        INSERT OR REPLACE INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');";
    for grant in ["read", "operator"] {
        let mut case = cases.iter().find(|c| c["grant"] == grant).unwrap().clone();
        let messages = case["messages"].as_array_mut().unwrap();
        messages.retain(|m| {
            matches!(
                m["method"].as_str(),
                Some("initialize" | "notifications/initialized")
            )
        });
        if grant == "operator" {
            messages.push(
                serde_json::json!({"jsonrpc":"2.0","id":"process","method":"tools/call",
                "params":{"name":"journals_process","arguments":{}}}),
            );
        }
        messages.push(serde_json::json!({"jsonrpc":"2.0","id":"annual","method":"tools/call",
            "params":{"name":"reports_export","arguments":{"report":"austrian_e1kv","year":2025,"format":"all"}}}));
        let (sandbox, _, lines) = run_case_on(&case, seed);
        let reply = lines
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|reply| reply["id"] == "annual")
            .unwrap();
        let text = reply.to_string();
        assert!(!text.contains(sandbox.root.to_string_lossy().as_ref()));
        if grant == "read" {
            assert!(text.contains("mcp_grant_insufficient"), "{text}");
            continue;
        }
        assert!(reply["result"]["isError"] != true, "{text}");
        let content = &reply["result"]["structuredContent"];
        assert_eq!(content["data"]["complete"], true, "{text}");
        assert_eq!(content["data"]["artifacts"].as_array().unwrap().len(), 3);
    }
}

#[test]
fn tax_settings_read_is_bound_and_excludes_local_history() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("ai/mcp_every_grant.json")).unwrap();
    let mut case = cases
        .into_iter()
        .find(|c| c["grant"] == "read" && c["access"] == "restricted")
        .unwrap();
    let messages = case["messages"].as_array_mut().unwrap();
    messages.retain(|m| {
        matches!(
            m["method"].as_str(),
            Some("initialize" | "notifications/initialized")
        )
    });
    for (id, args) in [
        ("settings", serde_json::json!({})),
        ("foreign", serde_json::json!({"profile_id":"x"})),
        ("compare", serde_json::json!({"pool":"wallet"})),
    ] {
        messages.push(serde_json::json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"profiles_settings","arguments":args}}));
    }
    let seed=format!("{DESKTOP}\nINSERT INTO settings(key,value) VALUES('tax.history.profile.p','[{{\"note\":\"PRIVATE_SENTINEL\"}}]');");
    let (_, before, lines) = run_case_on(&case, &seed);
    assert!(!before.is_empty());
    let reply = |id: &str| {
        lines
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|r| r["id"] == id)
            .unwrap()
    };
    let settings = reply("settings").to_string();
    assert!(settings.contains("cost_basis_pool_scopes"), "{settings}");
    assert!(!settings.contains("PRIVATE_SENTINEL"));
    let refused = reply("foreign");
    assert!(
        refused["result"]["isError"] == true || !refused["error"].is_null(),
        "{refused}"
    );
    let compare = reply("compare").to_string();
    assert!(
        compare.contains("journals_stale")
            || compare.contains("No finalized tax rows")
            || compare.contains("planning_only"),
        "{compare}"
    );
}
