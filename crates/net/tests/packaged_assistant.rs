//! Exercise the actual release CLI and its sandbox, including the separately
//! signed macOS worker. The only provider is this test's loopback fixture.
#![cfg(feature = "test-support")]

use kassiber_net::test_support::{Reply, ScriptedProvider};
use serde_json::{json, Value};
use std::process::Command;

#[test]
#[ignore = "requires KASSIBER_PACKAGED_CLI pointing at a native product build"]
fn packaged_assistant() {
    let binary = std::fs::canonicalize(std::env::var_os("KASSIBER_PACKAGED_CLI").unwrap()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path();
    // Windows resolves the owner directory with SHGetFolderPathW, which
    // verifies that the profile's known folder exists. Setting LOCALAPPDATA
    // alone does not create %USERPROFILE%\\AppData\\Local.
    let local = home.join("AppData").join("Local");
    let roaming = home.join("AppData").join("Roaming");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::create_dir_all(&roaming).unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(&binary);
        cmd.env_clear();
        for key in ["SystemRoot", "SystemDrive", "WINDIR", "TEMP", "TMP", "PATH"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        for key in [
            "HOME",
            "USERPROFILE",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_STATE_HOME",
        ] {
            cmd.env(key, home);
        }
        let output = cmd
            .env("LOCALAPPDATA", &local)
            .env("APPDATA", &roaming)
            .current_dir(home)
            .env("KASSIBER_NO_EGRESS", "1")
            .arg("--data-root")
            .arg(home.join("book"))
            .args(args)
            .output()
            .unwrap();
        if !output.status.success() {
            // Machine errors go to stdout. Report the code without dumping
            // the book, the command arguments or a provider response.
            let record = serde_json::Deserializer::from_slice(&output.stdout)
                .into_iter::<Value>()
                .filter_map(Result::ok)
                .last();
            let code = record
                .as_ref()
                .and_then(|v| v["error"]["code"].as_str())
                .filter(|s| {
                    s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .unwrap_or("unknown");
            let action = args.strip_prefix(&["--machine"]).unwrap_or(args)[0];
            panic!("{action} failed ({}), error code {code}", output.status);
        }
        // Machine commands emit a pretty-printed object, chat emits JSONL.
        let last = serde_json::Deserializer::from_slice(&output.stdout)
            .into_iter::<Value>()
            .map(Result::unwrap)
            .inspect(|record| assert_ne!(record["kind"], "ai.chat.tool_consent_required"))
            .last()
            .unwrap();
        assert_ne!(last["kind"], "error", "{last}");
        last["data"].clone()
    };
    run(&["--machine", "init"]);
    run(&["--machine", "workspaces", "create", "Demo"]);
    run(&["--machine", "profiles", "create", "Main"]);
    let policy = home.join("fixture.txt");
    std::fs::write(&policy, "wsh(sortedmulti(1,tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6/<0;1>/*,tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92/<0;1>/*))").unwrap();
    run(&[
        "--machine",
        "wallets",
        "create",
        "--label",
        "CanaryVault",
        "--kind",
        "descriptor",
        "--descriptor-file",
        policy.to_str().unwrap(),
        "--network",
        "signet",
    ]);
    let provider = ScriptedProvider::new().unwrap();
    run(&[
        "--machine",
        "ai",
        "providers",
        "create",
        "fixture",
        "--kind",
        "local",
        "--base-url",
        &provider.base_url(),
        "--api-format",
        "responses",
        "--default-model",
        "test-model",
        "--agent-access",
        "full",
    ]);
    let args = json!({"input":"wallet_signing_rules","body":"return reads[0].wallets"});
    let event = json!({"type":"response.completed","response":{"status":"completed","id":"resp_1","output":[
        {"type":"function_call","id":"fc_test","call_id":"test","name":"execute_javascript","arguments":args.to_string()}
    ]}});
    for (bound, mode) in [
        (false, "approval"),
        (true, "approval"),
        (true, "auto"),
        (true, "full_access"),
    ] {
        if bound && mode == "approval" {
            let plan = run(&["--machine", "networks", "plan", "--environment", "signet"]);
            assert_eq!(plan["can_apply"], true, "{}", plan["blockers"]);
            run(&[
                "--machine",
                "networks",
                "bind",
                "--environment",
                "signet",
                "--plan-id",
                plan["plan_id"].as_str().unwrap(),
            ]);
            run(&[
                "--machine",
                "wallets",
                "create",
                "--label",
                "CanaryOther",
                "--kind",
                "custom",
            ]);
        }
        provider.queue(
            "POST",
            "responses",
            vec![Reply::sse(&[&event.to_string()], true)],
        );
        let answer = run(&[
            "chat",
            "--incognito",
            "--stream-json",
            "--provider",
            "fixture",
            "--permission-mode",
            mode,
            "--timeout",
            "30",
            "--prompt",
            "Show the local signing rules.",
        ]);
        let card = &answer["provenance"]["local_results"][0];
        let rows: Vec<Value> = serde_json::from_str(card["calculation"].as_str().unwrap()).unwrap();
        let labels = card["wallets"].as_array().unwrap();
        assert_eq!(labels.len(), 1 + usize::from(bound));
        assert_eq!(rows.len(), labels.len());
        let mut wallets = std::collections::BTreeSet::new();
        for (i, label) in labels.iter().enumerate() {
            let (alias, name) = label.as_str().unwrap().split_once(" = ").unwrap();
            assert!(wallets.insert(name));
            assert_eq!(alias, format!("W{}", i + 1));
            let expected = if bound && name == "CanaryVault" {
                json!({"wallet":alias, "supported":true,"required":1,"total":2,
                    "signers":[format!("{alias}-K1"),format!("{alias}-K2")]})
            } else {
                json!({"wallet":alias, "supported":false,"required":null,"total":null,"signers":[]})
            };
            assert_eq!(rows[i], expected);
        }
        assert!(wallets.contains("CanaryVault"));
        assert_eq!(wallets.contains("CanaryOther"), bound);
        let requests = provider.requests();
        assert_eq!(requests.len(), 1);
        let wire = String::from_utf8_lossy(&requests[0].body);
        assert!(!wire.contains("Canary") && !wire.contains("tpubD6Nz"));
        provider.clear_requests();
    }

    // The local receipt lets desktop chat open this exact file even if the
    // answer omits its name. The provider must never receive the directory.
    let export = json!({"report":"wealth","format":"pdf","as_of":"2026-12-31","privacy_mode":true});
    let call = json!({"type":"response.completed","response":{"status":"completed","id":"resp_export","output":[
        {"type":"function_call","id":"fc_export","call_id":"export","name":"ui_reports_export","arguments":export.to_string()}
    ]}});
    let done = json!({"type":"response.completed","response":{"status":"completed","id":"resp_done","output":[
        {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Saved."}]}
    ]}});
    provider.queue(
        "POST",
        "responses",
        vec![
            Reply::sse(&[&call.to_string()], true),
            Reply::sse(&[&done.to_string()], true),
        ],
    );
    let answer = run(&[
        "chat",
        "--incognito",
        "--stream-json",
        "--provider",
        "fixture",
        "--permission-mode",
        "full_access",
        "--timeout",
        "30",
        "--prompt",
        "Export a minimal wealth report PDF for my holdings.",
    ]);
    let name = answer["provenance"]["local_results"][0]["report_filename"]
        .as_str()
        .expect("local report receipt");
    assert!(name.starts_with("kassiber-wealth-") && name.ends_with(".pdf"));
    let pdf = std::fs::read(home.join("book/exports/reports").join(name)).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let wire = String::from_utf8_lossy(&requests[1].body);
    assert!(wire.contains(name));
    let marker = home.file_name().unwrap().to_str().unwrap();
    for request in &requests {
        let body = String::from_utf8_lossy(&request.body);
        assert!(!body.contains(marker) && !body.contains("report_filename"));
    }
}
