//! Run the real worker against small, fixed-reply Wasm modules under the strict
//! socket observer. The host owns validation, accounting projections and storage.
#![cfg(feature = "test-harness")]

use serde_json::{json, Value};
mod support;
#[path = "../../extensions/tests/fixtures/wasm.rs"]
mod wasm;

fn page_module() -> Vec<u8> {
    versioned_page_module("1", "2026-01")
}

fn versioned_page_module(version: &str, month: &str) -> Vec<u8> {
    wasm::reply(&json!({
        "api":1, "id":"test.pages", "publisher":"Test", "version":version,
        "actions":[
            {"name":"statement","description":"File","page":{"title":"Statement"},"input":"file","outputs":["portfolio"]},
            {"name":"transfers","description":"Draft","input":"file","outputs":["portfolio","crypto_draft"]},
            {"name":"activity","description":"Report","input":"wallet","wallet_fields":["asset","direction","excluded"],"outputs":["portfolio"]}
        ]
    }).to_string(), json!({
        "assets":[{"key":"token","symbol":"BONK","class":"crypto","decimals":11}],
        "movements":[
            {"id":"a","asset":"token","account":"bank","event":"deposit","units":"100000000001","occurred_at":format!("{month}-01T10:00:00Z")},
            {"id":"b","asset":"token","account":"bank","event":"withdrawal","units":"-100000000000","occurred_at":format!("{month}-02T10:00:00Z")}
        ]
    }))
}

#[test]
fn extension_lifecycle_with_a_disposable_book() {
    let mut desk = support::Desk::with_seed("extensions", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk.env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    desk.root = desk.base_path().join("book/data");
    let modules = desk.base_path().join("modules");
    let dir = modules.to_str().unwrap();
    let invoke = |args: &[&str]| {
        let output = desk.run(args, b"");
        assert!(output.status.success(), "{output:?}");
        let mut envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(envelope["kind"], args[..args.len().min(2)].join("."));
        envelope["data"].take()
    };
    let source = desk.base_path().join("test.wasm");
    std::fs::write(&source, page_module()).unwrap();
    let wasm = source.to_str().unwrap();
    let input = desk.base_path().join("input");
    std::fs::write(&input, b"fixture").unwrap();
    let validation = invoke(&["ext", "validate", "--file", wasm]);
    let pin = validation["sha256"].as_str().unwrap();
    let installed = invoke(&[
        "ext",
        "install",
        "--file",
        wasm,
        "--directory",
        dir,
        "--sha256",
        pin,
    ]);
    assert_eq!(validation, installed);
    let run = |action: &str| {
        invoke(&[
            "ext",
            "run",
            "--directory",
            dir,
            "--sha256",
            pin,
            "--action",
            action,
            "--input",
            input.to_str().unwrap(),
        ])
    };
    let preview = run("statement");
    assert_eq!(preview["positions"][0]["quantity"], "0.00000000001");
    assert!(preview.get("transactions").is_none());
    let draft = run("transfers");
    assert!(!desk.root.exists());
    let path = desk.base_path().join("draft.json");
    std::fs::write(&path, serde_json::to_vec(&draft["transactions"]).unwrap()).unwrap();
    invoke(&["init"]);
    invoke(&["workspaces", "create", "Example"]);
    invoke(&["profiles", "create", "Test", "--workspace", "Example"]);
    invoke(&[
        "wallets",
        "create",
        "--workspace",
        "Example",
        "--profile",
        "Test",
        "--label",
        "Demo",
        "--kind",
        "custom",
        "--config",
        r#"{"asset_scope":"crypto"}"#,
    ]);
    let import = || {
        invoke(&[
            "wallets",
            "import-json",
            "--workspace",
            "Example",
            "--profile",
            "Test",
            "--wallet",
            "Demo",
            "--file",
            path.to_str().unwrap(),
        ])
    };
    assert_eq!(import()["imported"], 2);
    assert_eq!(import()["unchanged"], 2);
    let report = invoke(&[
        "ext",
        "report",
        "--directory",
        dir,
        "--sha256",
        pin,
        "--action",
        "activity",
        "--fields",
        "asset,direction,excluded",
        "--workspace",
        "Example",
        "--profile",
        "Test",
        "--wallet",
        "Demo",
    ]);
    assert_eq!(report["positions"], preview["positions"]);
    // Digest of only the two BONK rows (inbound then outbound, both included),
    // with asset, direction and excluded as the only disclosed fields.
    assert_eq!(
        report["request_sha256"],
        "110571aba9886444f007ef166bf815e07dc0b2904b21bc3ea06c9a4bfd68e032"
    );
    // A second binary can declare the same IDs. Only the operator can
    // deliberately reuse the original import identity on an upgrade.
    std::fs::write(&source, versioned_page_module("2", "2026-01")).unwrap();
    let mut args = vec![
        "ext",
        "test",
        "--file",
        wasm,
        "--action",
        "transfers",
        "--input",
        input.to_str().unwrap(),
    ];
    let separate = invoke(&args);
    // An unset shell variable must not silently switch to a new source.
    let mut empty = args.clone();
    empty.extend(["--draft-source-sha256", ""]);
    let rejected = desk.run(&empty, b"");
    assert!(!rejected.status.success());
    let reply: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(reply["error"]["code"], "extension_error");

    args.extend(["--draft-source-sha256", pin]);
    let upgrade = invoke(&args);
    assert_eq!(separate["request_sha256"], upgrade["request_sha256"]);
    assert_ne!(separate["extension"]["sha256"], pin);
    assert_eq!(separate["extension"], upgrade["extension"]);
    assert_ne!(
        separate["transactions"][0]["id"],
        draft["transactions"][0]["id"]
    );
    assert_eq!(
        upgrade["transactions"][0]["id"],
        draft["transactions"][0]["id"]
    );
    assert_ne!(
        upgrade["transactions"][0]["description"],
        draft["transactions"][0]["description"]
    );
    std::fs::write(&path, serde_json::to_vec(&upgrade["transactions"]).unwrap()).unwrap();
    assert_eq!(import()["unchanged"], 2);
    // Independent source, same manifest (even the version), different dates.
    std::fs::write(&source, versioned_page_module("1", "2026-02")).unwrap();
    let independent = invoke(&args[..args.len() - 2]);
    std::fs::write(
        &path,
        serde_json::to_vec(&independent["transactions"]).unwrap(),
    )
    .unwrap();
    assert_eq!(import()["imported"], 2);
    invoke(&["ext", "uninstall", "--directory", dir, "--sha256", pin]);
    assert_eq!(
        invoke(&["ext", "list", "--directory", dir])["installed"],
        json!([])
    );
}

#[test]
fn worker_refuses_malformed_frames_and_imports_without_a_book() {
    let mut desk = support::Desk::with_seed("extension-worker", None);
    desk.root = desk.base_path().join("no-book");
    for frame in [&[0xff, 0xff, 0xff, 0xff][..], &[0, 0, 0, 8, 1, 2], &[]] {
        let mut child = desk.raw_command(&["--extension-worker"]).spawn().unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), frame).unwrap();
        let reply = child.wait_with_output().unwrap();
        assert!(!reply.status.success());
        assert!(reply.stdout.is_empty() && reply.stderr.is_empty());
    }
    let file = desk.base_path().join("imports.wasm");
    std::fs::write(
        &file,
        b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0\x02\x0c\x01\x03env\x04open\0\0",
    )
    .unwrap();
    let result = desk.run(&["ext", "validate", "--file", file.to_str().unwrap()], b"");
    assert!(!result.status.success());
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reply["error"]["message"], "Extension imports are forbidden");
    assert!(!desk.root.exists());
}
