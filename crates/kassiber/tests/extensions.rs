//! Exercise the release-built example under the strict socket observer.
//! See docs/reference/extensions.md for the two commands.
#![cfg(feature = "test-harness")]

use serde_json::{json, Value};
mod support;

#[test]
#[ignore = "requires the wasm32-unknown-unknown example in KASSIBER_EXTENSION_EXAMPLE"]
fn extension_lifecycle_with_a_disposable_book() {
    let wasm = std::env::var("KASSIBER_EXTENSION_EXAMPLE").expect("path to portfolio example");
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../extensions/portfolio/");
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
    let validation = invoke(&["ext", "validate", "--file", &wasm]);
    let pin = validation["sha256"].as_str().unwrap();
    let installed = invoke(&[
        "ext",
        "install",
        "--file",
        &wasm,
        "--directory",
        dir,
        "--sha256",
        pin,
    ]);
    assert_eq!(validation, installed);
    let run = |action: &str, file: &str| {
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
            &format!("{fixtures}{file}"),
        ])
    };
    let preview = run("statement", "statement.csv");
    assert_eq!(preview["positions"][1]["market_value"], "175.35");
    assert_eq!(
        preview["positions"][2]["quantity"],
        "1000000000.00000000001"
    );
    assert!(preview.get("transactions").is_none());
    let draft = run("transfers", "transfers.csv");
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
    assert_eq!(
        report["result"]["tables"][0]["rows"],
        json!([
            ["BONK", "inbound", "false", "1"],
            ["BONK", "outbound", "false", "1"]
        ])
    );
    invoke(&["ext", "uninstall", "--directory", dir, "--sha256", pin]);
    assert_eq!(
        invoke(&["ext", "list", "--directory", dir])["installed"],
        json!([])
    );
}

#[test]
#[ignore = "requires both business guests in the portfolio Wasm directory"]
fn encrypted_invoice_to_ledger_without_a_book() {
    let wasm = std::path::PathBuf::from(std::env::var("KASSIBER_EXTENSION_EXAMPLE").unwrap());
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
    let install = |app: &str| {
        let path = wasm.with_file_name(format!("kassiber_{app}.wasm"));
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
    let invoice = install("invoicing");
    let ledger = install("accounting");
    let bills = desk.base_path().join("bills.age");
    let books = desk.base_path().join("ledger.age");
    let manifest: kassiber_extension_sdk::Manifest =
        serde_json::from_str(include_str!("../../../extensions/invoicing/extension.json")).unwrap();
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
    let issue = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../extensions/invoicing/issue.json"
    );
    let partial = "extensions/invoicing/partial.json";
    let select = "extensions/invoicing/select.json";
    let preview = command(&invoice, &bills, "issue", issue, None, true);
    assert_eq!(
        preview["proposed"]["data"]["customer"],
        "Orchard Books, Graz"
    );
    assert_eq!(preview["disclosed_records"], 0);
    // CLI and native desktop must present and authorize the identical record.
    let encode = |path: &std::path::Path| {
        let kassiber_extension_sdk::Input::File(s) =
            kassiber_extension_sdk::Input::file(&std::fs::read(path).unwrap())
        else {
            unreachable!()
        };
        s
    };
    let mut native = support::Desk::with_seed("extension-history-native", None);
    native.env.remove("KASSIBER_NO_EGRESS");
    native
        .env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    native.root = native.base_path().join("no-book");
    let mut daemon = support::Daemon::spawn(&native, &[]);
    let mut args = json!({"module_base64":encode(&wasm.with_file_name("kassiber_invoicing.wasm")),"sha256":invoice,"action":"issue","state":bills,"input_base64":encode(issue.as_ref()),"passphrase_secret":"disposable history secret"});
    daemon.request("ui.extensions.preview", "pre", Some(&args.to_string()));
    let response: Value = serde_json::from_str(&daemon.terminal("pre")).unwrap();
    assert_eq!(response["data"], preview, "{response}");
    args["approval"] = preview["approval"].clone();
    daemon.request("ui.extensions.apply", "apply", Some(&args.to_string()));
    let applied: Value = serde_json::from_str(&daemon.terminal("apply")).unwrap();
    assert_eq!(applied["data"]["applied"], true, "{applied}");
    let (status, err) = daemon.wait();
    assert_eq!(status, Some(0), "{err}");
    assert!(!err.contains("disposable history secret"));
    assert!(!native.root.join("kassiber.sqlite3").exists());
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
        include_bytes!("../../../extensions/invoicing/confirm-terms.json"),
    )
    .unwrap();
    let mut print = vec![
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
        html.to_str().unwrap(),
    ];
    let doc = run(&print, true);
    assert!(!html.exists());
    let mut daemon = support::Daemon::spawn(&native, &[]);
    let mut invoke = |kind: &str, id: &str, args: &Value, ok: bool| {
        daemon.require_kind(kind);
        daemon.request(kind, id, Some(&args.to_string()));
        let response: Value = serde_json::from_str(&daemon.terminal(id)).unwrap();
        assert_eq!(
            response["kind"],
            if ok { kind } else { "error" },
            "{response}"
        );
        response["data"].clone()
    };
    let mut delivery = json!({"state":bills,"passphrase_secret":"disposable history secret",
        "document":"invoice","record_key":"E7WY9QN3","destination":html});
    assert_eq!(
        invoke("ui.extensions.share", "review", &delivery, true),
        doc
    );
    delivery["approval"] = doc["approval"].clone();
    invoke("ui.extensions.share", "missing-terms", &delivery, false);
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
    command(&ledger, &bills, "statements", "", None, false);
    let preview = command(&invoice, &bills, "receive", partial, None, true);
    let token = preview["approval"].as_str().unwrap();
    command(
        &invoice,
        &bills,
        "receive",
        "extensions/invoicing/final.json",
        Some(token),
        false,
    );
    assert_eq!(std::fs::read(&bills).unwrap(), sealed);
    let applied = command(&invoice, &bills, "receive", partial, Some(token), true);
    assert_eq!(applied["result"]["tables"][0]["rows"][0][1], "partial");
    command(&invoice, &bills, "receive", partial, Some(token), false);
    append(
        &invoice,
        &bills,
        "receive",
        "extensions/invoicing/final.json",
    );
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
    let mut candidate = std::fs::read(wasm.with_file_name("kassiber_invoicing.wasm")).unwrap();
    candidate.extend([0, 2, 1, b'x']);
    let new_file = desk.base_path().join("candidate.wasm");
    std::fs::write(&new_file, candidate).unwrap();
    let file = new_file.to_str().unwrap();
    let module = run(&["ext", "validate", "--file", file], true);
    let new_pin = module["sha256"].as_str().unwrap();
    run(
        &[
            "ext",
            "install",
            "--directory",
            dir,
            "--file",
            file,
            "--sha256",
            new_pin,
        ],
        true,
    );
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
    let mut adoption = json!({"state":bills,"passphrase_secret":"disposable history secret",
        "destination":upgraded,"module_base64":encode(&new_file),"sha256":invoice});
    invoke("ui.extensions.upgrade", "changed-pin", &adoption, false);
    adoption["sha256"] = new_pin.into();
    assert_eq!(
        invoke("ui.extensions.upgrade", "probe", &adoption, true),
        inspection
    );
    adoption["access"] = inspection["access"].clone();
    upgrade.extend(["--access", inspection["access"].as_str().unwrap()]);
    let stage = run(&upgrade, true);
    assert_eq!(
        invoke("ui.extensions.upgrade", "stage", &adoption, true),
        stage
    );
    assert_eq!(stage["diff"]["copied"], 4);
    assert!(!upgraded.exists());
    upgrade.extend(["--approval", stage["approval"].as_str().unwrap()]);
    let committed = run(&upgrade, true);
    assert_ne!(committed["new_history_id"], recovered["history_id"]);
    assert!(upgraded.exists());
    let file = path.to_str().unwrap();
    let posted = append(&ledger, &books, "import", file);
    assert_eq!(
        posted["result"]["tables"][0]["rows"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    command(&ledger, &books, "import", file, None, false);
    let statements = command(&ledger, &books, "statements", "", None, true);
    assert_eq!(
        statements["result"]["tables"][2]["rows"],
        json!([["EUR", "1200.00", "200.00", "0.00", "1000.00", "1000.00"]])
    );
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
    let mut removal = json!({"state":upgraded,"passphrase_secret":"disposable history secret","record_key":"E7WY9QN3"});
    assert_eq!(
        invoke("ui.extensions.erase", "erase-preview", &removal, true),
        preview
    );
    removal["approval"] = preview["approval"].clone();
    let done = invoke("ui.extensions.erase", "erase-commit", &removal, true);
    assert_eq!(done["erased"], true);
    assert!(done.get("affected").is_none());
    assert_eq!(std::fs::read(&bills).unwrap(), original);
    let rescue = desk.base_path().join("recover.json");
    let mut export = json!({"state":upgraded,"passphrase_secret":"disposable history secret","destination":rescue,"module_base64":"forbidden"});
    invoke("ui.extensions.recover", "reject-module", &export, false);
    export.as_object_mut().unwrap().remove("module_base64");
    let summary = invoke("ui.extensions.recover", "summary", &export, true);
    assert_eq!(summary["records"], 1);
    assert_eq!(summary["erased_slots"], 3);
    assert!(!rescue.exists());
    export["approval"] = summary["approval"].clone();
    assert_eq!(
        invoke("ui.extensions.recover", "export", &export, true)["exported"],
        true
    );
    invoke("ui.extensions.recover", "no-clobber", &export, false);
    let contents = std::fs::read_to_string(rescue).unwrap();
    assert!(!contents.contains("Orchard Books") && !contents.contains("E7WY9QN3"));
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
    assert_eq!(restored, serde_json::from_str::<Value>(&contents).unwrap());
    assert_eq!(restored["erased"], json!([1, 3, 4]));
    let (status, err) = daemon.wait();
    assert_eq!(status, Some(0), "{err}");
    assert!(!err.contains("disposable history secret"));
    assert!(!native.root.join("kassiber.sqlite3").exists());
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

#[test]
#[ignore = "requires the portfolio Wasm package in KASSIBER_EXTENSION_EXAMPLE"]
fn desktop_pages_use_the_worker_without_opening_a_book() {
    use kassiber_extension_sdk::Input;
    let encode = |bytes: &[u8]| {
        let Input::File(encoded) = Input::file(bytes) else {
            unreachable!()
        };
        encoded
    };
    let module =
        encode(&std::fs::read(std::env::var("KASSIBER_EXTENSION_EXAMPLE").unwrap()).unwrap());
    let file = encode(include_bytes!(
        "../../../extensions/portfolio/statement.csv"
    ));
    let mut desk = support::Desk::with_seed("extension-pages", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk.env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    desk.root = desk.base_path().join("no-book");
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let mut call = |kind: &str, id: &str, args: Value| {
        daemon.require_kind(kind);
        daemon.request(kind, id, Some(&args.to_string()));
        serde_json::from_str::<Value>(&daemon.terminal(id)).unwrap()
    };
    let inspect = call(
        "ui.extensions.inspect",
        "inspect",
        json!({"module_base64": module}),
    );
    assert_eq!(inspect["kind"], "ui.extensions.inspect", "{inspect}");
    assert_eq!(
        inspect["data"]["manifest"]["actions"][0]["page"]["title"],
        "Portfolio statement"
    );
    let pin = &inspect["data"]["sha256"];
    let args =
        json!({"module_base64": module, "input_base64": file, "sha256":pin, "action":"statement"});
    let result = call("ui.extensions.run", "run", args.clone());
    assert_eq!(result["kind"], "ui.extensions.run", "{result}");
    assert_eq!(result["data"]["positions"][1]["market_value"], "175.35");
    assert_eq!(
        result["data"]["positions"][2]["quantity"],
        "1000000000.00000000001"
    );
    assert!(result["data"].get("movements").is_none());
    for (key, value) in [
        ("sha256", "changed"),
        ("action", "transfers"),
        ("action", "activity"),
        ("path", "private-source"),
    ] {
        let mut bad = args.clone();
        bad[key] = json!(value);
        let refused = call("ui.extensions.run", value, bad);
        assert_eq!(refused["kind"], "error", "{refused}");
        assert!(!refused["error"].to_string().contains(&file));
    }
    let (status, err) = daemon.wait();
    assert_eq!(status, Some(0), "{err}");
    assert!(!err.contains(&file));
    assert!(!desk.root.join("kassiber.sqlite3").exists());
}

#[test]
fn extension_prompt_without_a_book_or_network() {
    let mut desk = support::Desk::with_seed("authoring", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    desk.env
        .insert("KASSIBER_TEST_NO_EGRESS".into(), "strict".into());
    desk.root = desk.base_path().join("unused/data");
    let idea = "Track synthetic invoice totals in sats";
    let expected = kassiber_ai::authoring::prompt(idea).unwrap();
    let output = desk.run(&["ext", "prompt", "--request", "-"], idea.as_bytes());
    assert!(output.status.success(), "{output:?}");
    let payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(payload["kind"], "ext.prompt");
    assert_eq!(payload["data"]["prompt"], expected);
    let plain = desk
        .raw_command(&["--format", "plain", "ext", "prompt", "--request", idea])
        .output()
        .unwrap();
    assert_eq!(plain.stdout, expected.as_bytes());
    for bad in [b"password=hunter2".as_slice(), &[0xff], &[b'x'; 4097]] {
        let error = desk.run(&["ext", "prompt", "--request", "-"], bad);
        assert!(!error.status.success());
        assert!(!format!("{error:?}").contains("hunter2"));
    }
    let frame = json!({"jsonrpc":"2.0","id":1,"method":"prompts/get","params":{
        "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},
        "name":"build_extension","arguments":{"request":idea}
    }});
    let mcp = desk.run(&["mcp", "serve"], format!("{frame}\n").as_bytes());
    assert!(mcp.status.success(), "{mcp:?}");
    let response: Value = serde_json::from_slice(&mcp.stdout).unwrap();
    assert_eq!(
        response["result"]["messages"][0]["content"]["text"],
        expected
    );
    assert!(!desk.root.exists());
}
