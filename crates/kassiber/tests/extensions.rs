//! Run the real worker against small, fixed-reply Wasm modules under the strict
//! socket observer. The host owns validation, accounting projections and storage.
#![cfg(feature = "test-harness")]

use serde_json::{json, Value};
mod support;
#[path = "../../extensions/tests/fixtures/wasm.rs"]
mod wasm;

const HISTORY: &str = include_str!("../../extensions/tests/fixtures/history.json");
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../extensions/tests/fixtures/");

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
fn encrypted_records_delivery_upgrade_and_erasure_without_a_book() {
    let mut desk = support::Desk::with_seed("extension-apps", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk.env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    desk.root = desk.base_path().join("no-book");
    let modules = desk.base_path().join("modules");
    let dir = modules.to_str().unwrap();
    let run = |args: &[&str], ok: bool| {
        let output = desk.run(args, b"disposable history secret\n");
        assert_eq!(output.status.success(), ok, "{output:?}");
        let mut reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        if !ok {
            assert_eq!(reply["error"]["code"], "extension_error", "{reply}");
        }
        reply["data"].take()
    };
    let wasm = desk.base_path().join("history.wasm");
    std::fs::write(&wasm, wasm::reply(HISTORY, json!({}))).unwrap();
    let install = |path: &std::path::Path| {
        let file = path.to_str().unwrap();
        let data = run(&["ext", "validate", "--file", file], true);
        let pin = data["sha256"].as_str().unwrap();
        run(
            &[
                "ext",
                "install",
                "--directory",
                dir,
                "--file",
                file,
                "--sha256",
                pin,
            ],
            true,
        );
        pin.to_owned()
    };
    let invoice = install(&wasm);
    let bills = desk.base_path().join("bills.age");
    let manifest: kassiber_extension_sdk::Manifest = serde_json::from_str(HISTORY).unwrap();
    let schema = manifest.records.unwrap();
    let command = |pin: &str,
                   state: &std::path::Path,
                   action: &str,
                   file: &str,
                   approval: Option<&str>,
                   ok: bool| {
        let verb = if approval.is_some() {
            "apply"
        } else {
            "preview"
        };
        let mut args = vec![
            "ext",
            verb,
            "--directory",
            dir,
            "--sha256",
            pin,
            "--state",
            state.to_str().unwrap(),
            "--passphrase-fd",
            "0",
            "--action",
            action,
        ];
        let grant = schema.read(action).map(|p| p.grant());
        if let Some(g) = grant.as_deref().filter(|_| pin == invoice) {
            args.extend(["--grant", g]);
        }
        if !file.is_empty() {
            args.extend(["--input", file]);
        }
        if let Some(token) = approval {
            args.extend(["--approval", token]);
        }
        run(&args, ok)
    };
    let append = |pin: &str, state: &std::path::Path, action: &str, file: &str| {
        let preview = command(pin, state, action, file, None, true);
        let token = preview["approval"].as_str().unwrap();
        assert_eq!(preview["applied"], false);
        if !state.exists() {
            command(pin, state, action, file, Some("incorrect"), false);
            assert!(!state.exists());
        }
        let applied = command(pin, state, action, file, Some(token), true);
        assert_eq!(applied["applied"], true);
        assert_eq!(applied["result"], preview["result"]);
        applied
    };
    let issue = &*format!("{FIXTURES}issue.json");
    let partial = &*format!("{FIXTURES}partial.json");
    let select = &*format!("{FIXTURES}select.json");
    let preview = command(&invoice, &bills, "issue", issue, None, true);
    assert_eq!(
        preview["proposed"]["data"]["customer"],
        "Orchard Books, Graz"
    );
    assert_eq!(preview["disclosed_records"], 0);
    command(
        &invoice,
        &bills,
        "issue",
        issue,
        preview["approval"].as_str(),
        true,
    );
    let first = command(&invoice, &bills, "status", select, None, true);
    let mut other: Value = serde_json::from_slice(&std::fs::read(issue).unwrap()).unwrap();
    other["key"] = json!("other");
    other["number"] = json!("other-number");
    other["customer"] = json!("Unrelated customer");
    let other_path = desk.base_path().join("other.json");
    std::fs::write(&other_path, other.to_string()).unwrap();
    append(&invoice, &bills, "issue", other_path.to_str().unwrap());
    let after = command(&invoice, &bills, "status", select, None, true);
    assert_eq!(first["request_sha256"], after["request_sha256"]);
    assert_eq!(after["disclosed_records"], 1);
    let html = desk.base_path().join("invoice.html");
    let terms = desk.base_path().join("terms.json");
    std::fs::write(
        &terms,
        include_bytes!("../../extensions/tests/fixtures/confirm-terms.json"),
    )
    .unwrap();
    let invoice_args = |destination| {
        vec![
            "ext",
            "share",
            "--state",
            bills.to_str().unwrap(),
            "--passphrase-fd",
            "0",
            "--document",
            "invoice",
            "--record-key",
            "E7WY9QN3",
            "--destination",
            destination,
        ]
    };
    let mut print = invoice_args(html.to_str().unwrap());
    let doc = run(&print, true);
    assert!(!html.exists());
    print.extend(["--approval", doc["approval"].as_str().unwrap()]);
    run(&print, false);
    print.extend(["--confirm-terms", terms.to_str().unwrap()]);
    run(&print, true);
    let bytes = std::fs::read_to_string(&html).unwrap();
    assert_eq!(doc["document"], bytes);
    assert!(bytes.contains("Orchard Books") && !bytes.contains("Unrelated customer"));
    let sealed = std::fs::read(&bills).unwrap();
    assert!(sealed.starts_with(b"age-encryption.org/v1"));
    let preview = command(&invoice, &bills, "receive", partial, None, true);
    let token = preview["approval"].as_str().unwrap();
    command(
        &invoice,
        &bills,
        "receive",
        &format!("{FIXTURES}final.json"),
        Some(token),
        false,
    );
    assert_eq!(std::fs::read(&bills).unwrap(), sealed);
    let applied = command(&invoice, &bills, "receive", partial, Some(token), true);
    assert_eq!(applied["applied"], true);
    command(&invoice, &bills, "receive", partial, Some(token), false);
    append(
        &invoice,
        &bills,
        "receive",
        &format!("{FIXTURES}final.json"),
    );
    // Even a fully paid invoice needs independent confirmation of zero due.
    let paid = desk.base_path().join("paid.html");
    let mut paid_args = invoice_args(paid.to_str().unwrap());
    let reviewed = run(&paid_args, true);
    assert_eq!(reviewed["terms"]["due_msat"], "0");
    assert!(reviewed["terms"]["payment_instructions"].is_null());
    paid_args.extend(["--approval", reviewed["approval"].as_str().unwrap()]);
    run(&paid_args, false);
    assert!(!paid.exists());
    std::fs::write(&terms, br#"{"due_msat":"0","payment_instructions":null}"#).unwrap();
    paid_args.extend(["--confirm-terms", terms.to_str().unwrap()]);
    assert_eq!(run(&paid_args, true)["exported"], true);
    let path = desk.base_path().join("sale.json");
    let mut args = vec![
        "ext",
        "share",
        "--state",
        bills.to_str().unwrap(),
        "--passphrase-fd",
        "0",
        "--document",
        "sale",
        "--record-key",
        "E7WY9QN3",
        "--destination",
        path.to_str().unwrap(),
    ];
    let proposal = run(&args, true);
    assert!(!path.exists());
    args.extend(["--approval", proposal["approval"].as_str().unwrap()]);
    assert_eq!(run(&args, true)["exported"], true);
    let sale = std::fs::read(&path).unwrap();
    assert_eq!(proposal["document"].as_str().unwrap().as_bytes(), sale);
    let recovered = run(
        &[
            "ext",
            "recover",
            "--state",
            bills.to_str().unwrap(),
            "--passphrase-fd",
            "0",
        ],
        true,
    );
    assert_eq!(recovered["records"][0]["author"], invoice);
    assert_eq!(recovered["records"].as_array().unwrap().len(), 4);
    assert_eq!(
        serde_json::from_slice::<Value>(&sale).unwrap(),
        json!({
            "schema":"kassiber.sale.v1","key":"E7WY9QN3","issued":"2026-12-01",
            "currency":"EUR","net_units":"100000","vat_units":"20000","due_msat":"1200000000",
            "receipts":[{"date":"2026-12-03","msat":"300000000"},{"date":"2026-12-04","msat":"900000000"}],"voided":null
        })
    );

    // Same code and self-declared ID, different custom section and hash.
    let mut candidate = std::fs::read(&wasm).unwrap();
    candidate.extend([0, 2, 1, b'x']);
    let new_file = desk.base_path().join("candidate.wasm");
    std::fs::write(&new_file, candidate).unwrap();
    let candidate_pin = install(&new_file);
    let new_pin = candidate_pin.as_str();
    command(new_pin, &bills, "issue", issue, None, false);
    let upgraded = desk.base_path().join("upgraded.age");
    let mut upgrade = vec![
        "ext",
        "upgrade",
        "--state",
        bills.to_str().unwrap(),
        "--passphrase-fd",
        "0",
        "--directory",
        dir,
        "--sha256",
        new_pin,
        "--destination",
        upgraded.to_str().unwrap(),
    ];
    let inspection = run(&upgrade, true);
    upgrade.extend(["--access", inspection["access"].as_str().unwrap()]);
    let stage = run(&upgrade, true);
    assert_eq!(stage["diff"]["copied"], 4);
    assert!(!upgraded.exists());
    upgrade.extend(["--approval", stage["approval"].as_str().unwrap()]);
    let committed = run(&upgrade, true);
    assert_ne!(committed["new_history_id"], recovered["history_id"]);
    assert!(upgraded.exists());
    // Erase the upgraded copy only. Its parent and receipts must disappear
    // together, without changing the original, the sale or the other key.
    let original = std::fs::read(&bills).unwrap();
    let erase = [
        "ext",
        "erase",
        "--state",
        upgraded.to_str().unwrap(),
        "--passphrase-fd",
        "0",
        "--record-key",
        "E7WY9QN3",
    ];
    let preview = run(&erase, true);
    assert_eq!(preview["count"], 3);
    let mut commit = erase.to_vec();
    commit.extend(["--approval", preview["approval"].as_str().unwrap()]);
    let done = run(&commit, true);
    assert_eq!(done["erased"], true);
    assert!(done.get("affected").is_none());
    assert_eq!(std::fs::read(&bills).unwrap(), original);
    let restored = run(
        &[
            "ext",
            "recover",
            "--state",
            upgraded.to_str().unwrap(),
            "--passphrase-fd",
            "0",
        ],
        true,
    );
    assert!(!restored.to_string().contains("Orchard Books"));
    assert_eq!(restored["erased"], json!([1, 3, 4]));
    assert!(!desk.root.exists());
}

#[test]
fn an_error_cannot_overwrite_private_history_with_output_or_diagnostics() {
    let desk = support::Desk::with_seed("extension-outputs", None);
    let history = desk.base_path().join("business.age");
    std::fs::write(&history, b"preserve").unwrap();
    let path = history.to_str().unwrap();
    for flag in ["--output", "--diagnostics-out"] {
        let output = desk.run(
            &[
                flag,
                path,
                "ext",
                "preview",
                "--directory",
                ".",
                "--sha256",
                "bad",
                "--state",
                path,
                "--action",
                "list",
                "--passphrase-fd",
                "0",
            ],
            b"",
        );
        assert!(!output.status.success());
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["error"]["code"], "invalid_flag_combination");
        assert_eq!(std::fs::read(&history).unwrap(), b"preserve");
    }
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
