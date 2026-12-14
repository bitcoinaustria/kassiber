use super::*;
use serde_json::{json, Value};

const MANIFEST: &str = r#"{"api":1,"id":"example","version":"1","publisher":"Local","actions":[{"name":"demo","description":"Example","input":"none","outputs":["portfolio"]}]}"#;

// Minimal real WebAssembly guest for hermetic host tests. No compiler target
// required. The request starts at 4096 and the response at 0.
fn length(mut n: usize) -> Vec<u8> {
    let mut bytes = vec![];
    while n >= 128 {
        bytes.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    bytes.push(n as u8);
    bytes
}
fn section(module: &mut Vec<u8>, id: u8, payload: &[u8]) {
    module.push(id);
    module.extend(length(payload.len()));
    module.extend(payload);
}
fn module(manifest: &str, reply: &[u8], code: &[u8]) -> Vec<u8> {
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    section(
        &mut bytes,
        0,
        &[b"\x0bkassiber.v1", manifest.as_bytes()].concat(),
    );
    section(
        &mut bytes,
        1,
        &[2, 0x60, 1, 0x7f, 1, 0x7f, 0x60, 0, 1, 0x7e],
    );
    section(&mut bytes, 3, &[2, 0, 1]);
    section(&mut bytes, 5, &[1, 0, 1]);
    section(
        &mut bytes,
        7,
        b"\x03\x06memory\x02\0\x0ekassiber_alloc\0\0\x0ckassiber_run\0\x01",
    );
    let mut body = vec![2, 5, 0, 0x41, 0x80, 0x20, 0x0b, (code.len() + 2) as u8, 0];
    body.extend(code);
    body.push(0x0b);
    section(&mut bytes, 10, &body);
    let mut data = vec![1, 0, 0x41, 0, 0x0b];
    data.extend(length(reply.len()));
    data.extend(reply);
    section(&mut bytes, 11, &data);
    bytes
}
pub(crate) fn guest(manifest: &str, response: Value) -> Extension {
    let reply = serde_json::to_vec(&json!({"Ok":response})).unwrap();
    // Two-byte signed LEB128 for this small fixture length.
    let code = [0x42, (reply.len() as u8) | 128, (reply.len() >> 7) as u8];
    Extension::validate(&module(manifest, &reply, &code)).unwrap()
}
fn sample() -> Value {
    json!({
        "assets":[{"key":"X.A","symbol":"A","class":"stock","decimals":6,
            "quote":{"currency":"USD","price":"200.40","as_of":"2026-01-03T00:00:00Z"}},
            {"key":"token","symbol":"A","class":"crypto","decimals":11}],
        "movements":[
            {"id":"a","asset":"X.A","account":"bank","event":"purchase","units":"1125000","occurred_at":"2026-01-01T10:00:00Z"},
            {"id":"b","asset":"X.A","account":"bank","event":"sale","units":"-250000","occurred_at":"2026-01-02T10:00:00Z"},
            {"id":"c","asset":"token","account":"bank","event":"deposit","units":"100000000000000000001","occurred_at":"2026-01-02T11:00:00Z"}
        ]
    })
}

#[test]
fn same_symbol_two_instruments_and_no_guessed_price() {
    let guest = guest(MANIFEST, sample());
    let preview = guest.run("demo", Input::None).unwrap();
    assert_eq!(preview.positions.len(), 2);
    assert_eq!(preview.positions[0].asset_id, "ext:example:X.A");
    assert_eq!(preview.positions[0].quantity, "0.875");
    assert_eq!(preview.positions[0].market_value.as_deref(), Some("175.35"));
    assert_eq!(preview.positions[1].quantity, "1000000000.00000000001");
    assert!(preview.positions[1].market_value.is_none());
    assert!(preview.transactions.is_none());
    assert!(guest.run("demo", Input::Wallet(vec![])).is_err());
    assert!(guest.run("other", Input::None).is_err());
}

#[test]
fn rejects_broken_manifests_and_outputs() {
    for invalid in [
        MANIFEST.replace("api\":1", "api\":2"),
        MANIFEST.replace("portfolio", "network"),
        MANIFEST.replace("example", "../bad"),
        MANIFEST.replace("portfolio", "crypto_draft"),
    ] {
        assert!(Extension::validate(&module(&invalid, b"", &[0x42, 0])).is_err());
    }
    for (path, bad) in [
        ("/assets/1/decimals", json!(18)),
        ("/assets/1/key", json!("X.A")),
        ("/assets/0/quote/price", json!("0")),
        ("/assets/0/quote/as_of", json!("2025-01-01T00:00:00Z")),
        ("/movements/0/units", json!(0.1)),
        ("/movements/0/units", json!("1e2")),
        ("/movements/0/asset", json!("BTC")),
        ("/movements/0/id", json!("b")),
        ("/movements/0/occurred_at", json!("yesterday")),
    ] {
        let mut data = sample();
        *data.pointer_mut(path).unwrap() = bad;
        assert!(
            guest(MANIFEST, data).run("demo", Input::None).is_err(),
            "{path}"
        );
    }
    for value in [
        json!({"wallet":true}),
        json!({"artifact":"YWJj"}),
        json!({"tables":[{"title":"t","columns":["c"],"rows":[]}]}),
    ] {
        assert!(guest(MANIFEST, value).run("demo", Input::None).is_err());
    }
}

#[test]
fn draft_is_explicit_and_never_blends_stocks_or_accounts() {
    let manifest = MANIFEST
        .replace("none", "file")
        .replace("\"portfolio\"", "\"portfolio\",\"crypto_draft\"");
    let mut data = sample();
    let input = || Input::file(b"statement");
    assert!(guest(&manifest, data.clone()).run("demo", input()).is_err());
    data["assets"] = json!([data["assets"][1]]);
    data["movements"] = json!([data["movements"][2]]);
    assert!(guest(&manifest, data.clone()).run("demo", input()).is_err());
    data["movements"][0]["units"] = json!("1");
    let ext = guest(&manifest, data.clone());
    let rows = ext.run("demo", input()).unwrap().transactions.unwrap();
    assert_eq!(rows[0].amount, "0.00000000001");
    assert_eq!(rows[0].id, "ext:example:bank:c");
    assert!(rows[0].description.contains(ext.inspect().sha256));
    for (key, value) in [("class", "stock"), ("symbol", "EUR"), ("symbol", "SAT")] {
        let mut bad = data.clone();
        bad["assets"][0][key] = json!(value);
        assert!(guest(&manifest, bad).run("demo", input()).is_err());
    }
    let other = data["movements"][0].clone();
    data["movements"].as_array_mut().unwrap().push(other);
    data["movements"][1]["account"] = json!("other");
    assert!(guest(&manifest, data).run("demo", input()).is_err());
}

#[test]
fn no_imports_start_functions_or_unbounded_execution() {
    let mut imported = b"\0asm\x01\0\0\0".to_vec();
    section(&mut imported, 1, &[1, 0x60, 0, 0]);
    section(&mut imported, 2, b"\x01\x03env\x04open\0\0");
    assert_eq!(
        Extension::validate(&imported).err(),
        Some("Extension imports are forbidden")
    );
    let mut start = b"\0asm\x01\0\0\0".to_vec();
    section(&mut start, 8, &[0]);
    assert_eq!(
        Extension::validate(&start).err(),
        Some("Extension start functions are forbidden")
    );
    for code in [
        &[0x03, 0x40, 0x0c, 0, 0x0b, 0x42, 0][..], // infinite loop
        &[0x41, 0x80, 0x04, 0x40, 0, 0x1a, 0x42, 0], // grow by 512 pages
    ] {
        let ext = Extension::validate(&module(MANIFEST, b"", code)).unwrap();
        assert_eq!(ext.run("demo", Input::None).err(), Some(TRAP));
    }
    let ext = Extension::validate(&module(MANIFEST, b"", &[0x42, 0x7f])).unwrap();
    assert_eq!(
        ext.run("demo", Input::None).err(),
        Some("Extension reply exceeds 2 MiB")
    );
}

#[test]
fn immutable_installation_tamper_and_removal() {
    let home = tempfile::tempdir().unwrap();
    let src = home.path().join("input.wasm");
    let dir = home.path().join("installed");
    let bytes = module(MANIFEST, b"", &[0x00]); // traps if executed
    let pin = sha256(&bytes);
    std::fs::write(&src, &bytes).unwrap();
    assert!(registry::install(&dir, &src, &"0".repeat(64)).is_err());
    assert!(!dir.exists());
    registry::install(&dir, &src, &pin).unwrap();
    assert!(registry::install(&dir, &src, &pin).is_err());
    assert!(registry::load(&dir, "../input").is_err());
    assert_eq!(registry::list(&dir).unwrap(), std::slice::from_ref(&pin));
    let installed = dir.join(format!("{pin}.wasm"));
    std::fs::write(&installed, b"changed").unwrap();
    assert!(registry::load(&dir, &pin).is_err());
    assert!(registry::uninstall(&dir, &pin).is_err());
    std::fs::write(&installed, &bytes).unwrap();
    registry::uninstall(&dir, &pin).unwrap();
    assert!(registry::list(&dir).unwrap().is_empty());
}

#[test]
fn scaffold_keeps_existing_files_and_matches_the_manifest_contract() {
    let home = tempfile::tempdir().unwrap();
    let sdk = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../extension-sdk");
    let dir = home.path().join("starter");
    registry::scaffold(&dir, &sdk).unwrap();
    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(dir.join("extension.json")).unwrap()).unwrap();
    validate_manifest(&manifest).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "local edits").unwrap();
    assert!(registry::scaffold(&dir, &sdk).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("src/lib.rs")).unwrap(),
        "local edits"
    );
}

#[test]
fn journal_requires_declared_scope_approval_and_exact_history() {
    use journal::{execute, Source};
    let manifest = MANIFEST
        .replace("none", "journal")
        .replace("portfolio", "append");
    assert!(Extension::validate(&module(
        &MANIFEST.replace("portfolio", "append"),
        b"",
        &[0x42, 0]
    ))
    .is_err());
    let app = guest(&manifest, json!({}));
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("private.age");
    let other = home.path().join("different.age");
    let key = "disposable passphrase";
    let call = |path: &std::path::Path, bytes: &[u8], pass: &str, token: Option<&str>| {
        execute(
            &app,
            "demo",
            path,
            Some(Source::Stream(&mut &bytes[..])),
            pass,
            token,
            false,
        )
    };
    let token = call(&file, b"first", key, None).unwrap().approval.unwrap();
    assert!(call(&other, b"first", key, Some(&token)).is_err());
    assert!(call(&file, b"second", key, Some(&token)).is_err());
    assert!(call(&file, b"first", "", Some(&token)).is_err());
    assert!(!file.exists() && !other.exists());
    assert!(call(&file, b"first", key, Some(&token)).unwrap().applied);
    let sealed = std::fs::read(&file).unwrap();
    assert!(call(&file, b"first", key, Some(&token)).is_err());
    assert!(call(&file, b"first", "incorrect", None).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), sealed);
    let mut broken = sealed;
    *broken.last_mut().unwrap() ^= 1;
    std::fs::write(&file, &broken).unwrap();
    assert!(call(&file, b"first", key, None).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), broken);
    assert!(call(&other, &vec![0; MIB + 1], key, None).is_err());
}

#[test]
fn example_manifests_are_valid_and_business_guests_have_no_wallet_access() {
    for source in [
        include_str!("../../../extensions/invoicing/extension.json"),
        include_str!("../../../extensions/accounting/extension.json"),
    ] {
        let manifest: Manifest = serde_json::from_str(source).unwrap();
        validate_manifest(&manifest).unwrap();
        assert!(manifest.actions.iter().all(|a| a.input == Scope::Journal));
    }
}

#[test]
fn grant_matches_exact_fields_and_omits_everything_else_on_the_wire() {
    let manifest = MANIFEST.replace(
        "\"none\"",
        r#""wallet","wallet_fields":["asset","excluded"]"#,
    );
    let ext = guest(&manifest, json!({}));
    for fields in [
        "",
        "asset",
        "asset,excluded,amount_msat",
        "asset,asset",
        "asset,txid",
        "asset, excluded",
    ] {
        assert!(ext.authorize_wallet("demo", fields, false).is_err());
    }
    assert!(ext
        .authorize_wallet("demo", "asset,excluded", true)
        .is_err());
    assert!(ext.run("demo", Input::Wallet(vec![])).is_err());
    let make_row = || sdk::Observation {
        asset: Some("BTC".into()),
        excluded: Some(false),
        direction: Some("inbound".into()),
        occurred_at: Some("private date".into()),
        amount_msat: Some("98765".into()),
        fee_msat: Some("123".into()),
    };
    let grant = ext
        .authorize_wallet("demo", "excluded,asset", false)
        .unwrap();
    let preview = grant.run(vec![make_row()]).unwrap();
    assert_eq!(
        preview.request_sha256,
        sha256(
            br#"{"api":1,"action":"demo","input":{"wallet":[{"asset":"BTC","excluded":false}]}}"#
        )
    );
    let mut missing = make_row();
    missing.asset = None;
    assert!(ext
        .authorize_wallet("demo", "asset,excluded", false)
        .unwrap()
        .run(vec![missing])
        .is_err());
    for bad in [
        MANIFEST.replace("none", "wallet"),
        manifest.replace("excluded", "asset"),
        manifest.replace("excluded", "txid"),
        manifest.replace("\"wallet\"", "\"file\""),
    ] {
        assert!(Extension::validate(&module(&bad, b"", &[0x42, 0])).is_err());
    }
}

#[test]
fn private_artifacts_require_a_separate_grant_on_every_call() {
    let manifest = MANIFEST
        .replace("\"none\"", r#""wallet","wallet_fields":["asset"]"#)
        .replace("portfolio", "artifact");
    let ext = guest(&manifest, json!({"artifact":"YQ=="}));
    assert!(ext.authorize_wallet("demo", "asset", false).is_err());
    let grant = ext.authorize_wallet("demo", "asset", true).unwrap();
    assert!(grant.run(vec![]).unwrap().result.artifact.is_some());
    assert!(ext.authorize_wallet("demo", "asset", false).is_err());
    let app = guest(
        &MANIFEST
            .replace("none", "journal")
            .replace("portfolio", "artifact"),
        json!({}),
    );
    assert!(app
        .run("demo", Input::Journal(sdk::Journal::default()))
        .is_err());
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("no-state");
    let err = journal::execute(&app, "demo", &state, None, "test", None, false)
        .err()
        .unwrap();
    assert!(err.contains("--allow-artifact"));
    assert!(!state.exists());
}

#[test]
fn desktop_page_scope_is_monotonic_and_form_is_checked_before_execution() {
    let source = include_str!("../template/extension.json");
    let mut manifest: Value = serde_json::from_str(source).unwrap();
    let app = guest(source, json!({}));
    let pin = app.inspect().sha256;
    let valid = r#"{"label":"A","unit":"BTC","amount":"0.00000000001","out":true}"#;
    let run = |s: &str| app.run_page(pin, "convert", Input::file(s.as_bytes()));
    assert!(run(valid).is_ok());
    assert!(app
        .run_page("changed", "convert", Input::file(valid.as_bytes()))
        .is_err());
    assert!(app.run_page(pin, "convert", Input::None).is_err());
    assert!(app
        .run_page(pin, "count", Input::file(&vec![0; sdk::ui::FILE_BYTES + 1]))
        .is_err());
    for bad in [
        valid.replace("0.00000000001", "0.000000000001"),
        valid.replace("BTC", "other"),
        valid.replace("true", r#""true""#),
        valid.replace(r#""A""#, r#""\u202e""#),
        valid.replace(r#""out":true"#, r#""unknown":true"#),
        valid.replace(r#""out":true"#, r#""out":false,"out":true"#),
        valid.replace(r#""out":true"#, r#""out":false,"\u006fut":true"#),
        valid.replace(r#""out":true"#, r#""out":false,"extra":"x""#),
        valid.replace(r#""0.00000000001""#, "0.1"),
    ] {
        assert_eq!(run(&bad).unwrap_err(), "Invalid extension form");
    }
    let base = manifest["actions"][0].clone();
    for (path, bad) in [
        ("/input", json!("none")),
        ("/input", json!("journal")),
        ("/outputs", json!(["artifact"])),
        ("/page/title", json!("\u{202e}")),
        ("/page/fields/1/id", json!("label")),
        ("/page/fields/1/control", json!("password")),
        ("/page/fields/1/control", json!({"decimal":{"scale":19}})),
        (
            "/page/fields/2/control",
            json!({"choice":{"options":["a","a"]}}),
        ),
        (
            "/page/fields/3/control",
            json!({"toggle":{"url":"https://invalid"}}),
        ),
        (
            "/page/fields",
            json!(vec![base["page"]["fields"][0].clone(); 17]),
        ),
    ] {
        let mut action = base.clone();
        *action.pointer_mut(path).unwrap() = bad;
        manifest["actions"][0] = action;
        assert!(
            Extension::validate(&module(&manifest.to_string(), b"", &[0x42, 0])).is_err(),
            "{path}"
        );
    }
}

#[test]
fn desktop_rejects_non_pages_and_oversized_results_without_truncating() {
    let app = guest(MANIFEST, sample());
    assert!(app
        .run_page(app.inspect().sha256, "demo", Input::None)
        .is_err());
    let source = include_str!("../template/extension.json");
    let app = guest(
        source,
        json!({"tables":[{"title":"t","columns":["col"],"rows":vec![vec!["x"];512]}]}),
    );
    assert!(app.run("count", Input::file(b"a")).is_ok());
    assert_eq!(
        app.run_page(app.inspect().sha256, "count", Input::file(b"a"))
            .unwrap_err(),
        "Extension result exceeds desktop limits"
    );
}
