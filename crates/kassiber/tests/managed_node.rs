//! Desktop node setup runs without a wallet, peer, public preset or real cookie.
#![cfg(feature = "test-harness")]
mod support;

use support::{kind_of, path, text, Desk};

#[test]
fn explicit_start_and_local_status() {
    let desk = Desk::with_seed("node", None);
    let status = desk.ask("ui.node.status", "{}");
    assert_eq!(
        path(&status, &["data", "txindex_offer"]),
        Some(&kassiber_pyjson::Value::Null)
    );
    let refused = desk.ask(
        "ui.node.enable_txindex",
        r#"{"confirm":true,"token":"no-running-child"}"#,
    );
    assert_eq!(kind_of(&refused), "error");
    assert_eq!(
        path(&status, &["data", "tor_only"]),
        Some(&kassiber_pyjson::Value::Bool(true))
    );
    assert_eq!(
        path(&status, &["data", "stage"]).and_then(text),
        Some("idle"),
        "{status:?}"
    );
    for flag in ["autostart", "background"] {
        assert_eq!(
            path(&status, &["data", flag]),
            Some(&kassiber_pyjson::Value::Bool(false))
        );
    }
    for args in [
        r#"{"enabled":true}"#,
        r#"{"enabled":false,"path":"/tmp"}"#,
        r#"{"enabled":1}"#,
    ] {
        assert_eq!(kind_of(&desk.ask("ui.node.login", args)), "error");
    }
    for (args, code) in [
        (
            r#"{"pruned":false,"download":true,"confirm":true,"background":true}"#,
            "network_egress_disabled",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"background":"true"}"#,
            "validation",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":false,"autostart":true}"#,
            "validation",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":true,"tor_setup":"install","autostart":true,"background":true}"#,
            "network_egress_disabled",
        ),
        ("{}", "validation"),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":false,"tor_setup":"install"}"#,
            "validation",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":true,"tor_setup":"install"}"#,
            "network_egress_disabled",
        ),
        (
            r#"{"pruned":false,"download":false,"confirm":true,"tor_only":true,"tor_setup":"start"}"#,
            "network_egress_disabled",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":"false"}"#,
            "validation",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":true,"proxy":"localhost:9999"}"#,
            "validation",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":false}"#,
            "network_egress_disabled",
        ),
        (
            r#"{"pruned":false,"download":true,"confirm":true,"tor_only":true}"#,
            "network_egress_disabled",
        ),
        (
            r#"{"pruned":true,"download":true,"confirm":false}"#,
            "validation",
        ),
        (
            r#"{"pruned":true,"download":true,"confirm":true,"path":"/tmp"}"#,
            "validation",
        ),
        (
            r#"{"pruned":true,"download":true,"confirm":true}"#,
            "network_egress_disabled",
        ),
    ] {
        let response = desk.ask("ui.node.start", args);
        assert_eq!(
            path(&response, &["error", "code"]).and_then(text),
            Some(code),
            "{response:?}"
        );
    }
    assert_eq!(kind_of(&desk.ask("ui.node.stop", "{}")), "ui.node.stop");
    assert!(!desk
        .base_path()
        .join("xdg-data/kassiber/bitcoin-core")
        .exists());
}

#[test]
fn onboarding_binds_the_reference_without_contacting_core() {
    let desk = Desk::with_seed("node", None);
    let args = r#"{"workspace_label":"Main","profile_label":"Book","backend_setup_mode":"custom","backend":{"kind":"bitcoinrpc","name":"kassiber-core","chain":"bitcoin","network":"main","url":"http://127.0.0.1:38329","credential_ref":"kassiber-core-v1"}}"#;
    for invalid in [
        args.replace("38329", "8332"),
        args.replace("\"main\"", "\"regtest\""),
        args.replace("\"main\"", "\"main\",\"tor_proxy\":\"127.0.0.1:9050\""),
    ] {
        assert_eq!(
            kind_of(&desk.ask("ui.onboarding.complete", &invalid)),
            "error"
        );
    }
    let complete = desk.ask("ui.onboarding.complete", args);
    assert_eq!(kind_of(&complete), "ui.onboarding.complete", "{complete:?}");
    let second = args.replace("Main", "Second");
    let mismatch = desk.ask("ui.onboarding.complete", &second.replace("38329", "8332"));
    assert_eq!(kind_of(&mismatch), "error");
    let shared = desk.ask("ui.onboarding.complete", &second);
    assert_eq!(kind_of(&shared), "ui.onboarding.complete", "{shared:?}");
    assert_eq!(
        path(&shared, &["data", "backend", "name"]).and_then(text),
        Some("kassiber-core")
    );
    assert!(!format!("{shared:?}").contains(".cookie"));
    let list = desk.ask("ui.backends.settings.list", "{}");
    // The first Overview locates the configured node from the public settings row.
    assert!(
        support::list(&list, &["data", "backends"])
            .iter()
            .any(
                |b| path(b, &["name"]).and_then(text) == Some("kassiber-core")
                    && path(b, &["kind"]).and_then(text) == Some("bitcoinrpc")
                    && path(b, &["url"]).and_then(text) == Some("http://127.0.0.1:38329")
            ),
        "{list:?}"
    );
    let display = format!("{complete:?} {list:?}");
    assert!(display.contains("kassiber-core"), "{display}");
    for forbidden in [".cookie", "kassiber-core-v1", "fulcrum", "mempool"] {
        assert!(!display.contains(forbidden), "{display}");
    }
    let update = desk.ask(
        "ui.backends.update",
        r#"{"name":"kassiber-core","tor_proxy":"127.0.0.1:9050"}"#,
    );
    assert_eq!(kind_of(&update), "error", "{update:?}");
}

#[test]
fn existing_book_attaches_only_a_direct_mainnet_backend() {
    let desk = Desk::new("node");
    let args = r#"{"name":"kassiber-core","kind":"bitcoinrpc","chain":"bitcoin","network":"main","url":"http://127.0.0.1:38329","credential_ref":"kassiber-core-v1"}"#;
    for invalid in [
        args.replace("38329", "8332"),
        args.replace("\"main\"", "\"regtest\""),
        args.replace(
            "\"main\"",
            "\"main\",\"config\":{\"proxy\":\"127.0.0.1:9050\"}",
        ),
    ] {
        assert_eq!(kind_of(&desk.ask("ui.backends.create", &invalid)), "error");
    }
    let saved = desk.ask("ui.backends.create", args);
    assert_eq!(kind_of(&saved), "ui.backends.create", "{saved:?}");
    assert!(!format!("{saved:?}").contains(".cookie"));
}

#[test]
fn core_status_resolves_only_the_scoped_status_backend() {
    let desk = Desk::new("node");
    let saved = desk.ask(
        "ui.backends.create",
        r#"{"name":"home","kind":"bitcoinrpc","chain":"bitcoin","network":"main","url":"http://127.0.0.1:8332","username":"fixture","password":"fixture"}"#,
    );
    assert_eq!(kind_of(&saved), "ui.backends.create", "{saved:?}");
    let status = "ui.backends.bitcoinrpc.test";
    let args = r#"{"status_only":true,"status_backend":"home","expected_url":"http://127.0.0.1:8332","expected_proxy":"","expected_scope":{"workspace_id":"w","profile_id":"p"}}"#;
    for invalid in [
        args.replace("status_backend", "backend"),
        args.replace("8332", "8333"),
        args.replace("\"p\"", "\"foreign\""),
    ] {
        assert_eq!(kind_of(&desk.ask(status, &invalid)), "error");
    }
    let reply = desk.ask(status, args);
    assert_eq!(
        path(&reply, &["data", "error", "code"]).and_then(text),
        Some("network_egress_disabled"),
        "{reply:?}"
    );
}

#[test]
fn manual_rpc_exposes_the_pending_login_on_the_default_backend() {
    use kassiber_pyjson::Value;
    let desk = Desk::with_seed("node", None);
    let args = r#"{"workspace_label":"Main","profile_label":"Book","backend_setup_mode":"custom","backend":{"kind":"bitcoinrpc","name":"home-node","chain":"bitcoin","network":"main","url":"http://127.0.0.1:8332"}}"#;
    let saved = desk.ask("ui.onboarding.complete", args);
    assert_eq!(kind_of(&saved), "ui.onboarding.complete", "{saved:?}");
    let result = desk.ask("ui.backends.settings.list", "{}");
    let row = support::list(&result, &["data", "backends"])
        .iter()
        .find(|b| path(b, &["is_default"]) == Some(&Value::Bool(true)))
        .expect("manual RPC is the default");
    for (field, expected) in [
        ("name", "home-node"),
        ("kind", "bitcoinrpc"),
        ("network", "main"),
        ("chain", "bitcoin"),
    ] {
        assert_eq!(path(row, &[field]).and_then(text), Some(expected));
    }
    for flag in [
        "has_cookiefile",
        "has_username",
        "has_password",
        "has_auth_header",
        "has_token",
    ] {
        assert_eq!(path(row, &[flag]), Some(&Value::Bool(false)));
    }
}

#[test]
fn onboarding_resolves_an_existing_core_cookie_locally() {
    use kassiber_setup::core_credentials::{candidates, reference};
    let desk = Desk::with_seed("node", None);
    let home = desk.base_path().join("home");
    let dir = home.join(".bitcoin");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(".cookie"), "__cookie__:synthetic").unwrap();
    let detected = reference(&candidates(&home, None).unwrap()[0]);
    let args = r#"{"workspace_label":"Main","profile_label":"Book","backend_setup_mode":"custom","backend":{"kind":"bitcoinrpc","name":"home","chain":"bitcoin","network":"main","url":"http://127.0.0.1:8332","credential_ref":"REF"}}"#.replace("REF",&detected);
    let saved = desk.ask("ui.onboarding.complete", &args);
    assert_eq!(kind_of(&saved), "ui.onboarding.complete", "{saved:?}");
    let display = format!("{saved:?}");
    assert!(!display.contains(".cookie") && !display.contains("synthetic"));

    // Use the same public settings row and book scope as the desktop status request.
    let list = desk.ask("ui.backends.settings.list", "{}");
    let row = support::list(&list, &["data", "backends"])
        .iter()
        .find(|b| path(b, &["name"]).and_then(text) == Some("home"))
        .unwrap();
    let profiles = desk.ask("ui.profiles.snapshot", "{}");
    let mut watch = serde_json::json!({
        "status_backend":"home", "status_only":true,
        "expected_url":path(row,&["url"]).and_then(text).unwrap(),
        "expected_proxy":path(row,&["tor_proxy"]).and_then(text).unwrap_or(""),
        "expected_scope":{
            "workspace_id":path(&profiles,&["data","activeWorkspaceId"]).and_then(text).unwrap(),
            "profile_id":path(&profiles,&["data","activeProfileId"]).and_then(text).unwrap()
        }
    });
    let status = desk.ask("ui.backends.bitcoinrpc.test", &watch.to_string());
    assert_eq!(
        path(&status, &["data", "error", "code"]).and_then(text),
        Some("network_egress_disabled"),
        "{status:?}"
    );
    watch["expected_url"] = serde_json::json!("http://127.0.0.1:8333");
    let refused = desk.ask("ui.backends.bitcoinrpc.test", &watch.to_string());
    assert_eq!(kind_of(&refused), "error");
}

/// The folder a user picks is not under `~/.bitcoin`. Its cookie is accepted
/// only beside node data, so no other file can be sent to a backend.
#[test]
fn a_picked_data_folder_connects_only_when_it_holds_a_node() {
    use kassiber_setup::core_credentials::{candidates, reference};
    let desk = Desk::with_seed("node", None);
    let home = desk.base_path().join("home");
    let drive = kassiber_paths::canonicalize(&desk.base_path())
        .unwrap()
        .join("drive");
    std::fs::create_dir(&drive).unwrap();
    std::fs::write(drive.join(".cookie"), "__cookie__:synthetic").unwrap();
    let folder = drive.to_str().unwrap();
    let login = reference(&candidates(&home, Some(folder)).unwrap()[0]);
    let create = |name: &str, picked: bool| {
        let mut args = serde_json::json!({"name":name,"kind":"bitcoinrpc","chain":"bitcoin",
            "network":"main","url":"http://127.0.0.1:8332","credential_ref":login});
        if picked {
            args["core_folder"] = folder.into();
        }
        desk.ask("ui.backends.create", &args.to_string())
    };
    assert_eq!(kind_of(&create("no-node", true)), "error");
    std::fs::create_dir(drive.join("blocks")).unwrap();
    std::fs::create_dir(drive.join("chainstate")).unwrap();
    assert_eq!(kind_of(&create("no-folder", false)), "error");
    let saved = create("drive", true);
    assert_eq!(kind_of(&saved), "ui.backends.create", "{saved:?}");
    assert!(!format!("{saved:?}").contains("synthetic"));
}

/// Picking a folder that already holds a node previews that node's own mode, and
/// nothing is written before a start.
#[test]
fn a_folder_with_a_node_is_previewed_with_the_mode_it_has() {
    let desk = Desk::with_seed("node", None);
    let drive = kassiber_paths::canonicalize(&desk.base_path())
        .unwrap()
        .join("Bitcoin");
    std::fs::create_dir_all(drive.join("blocks")).unwrap();
    std::fs::create_dir(drive.join("chainstate")).unwrap();
    std::fs::write(drive.join("blocks/blk00000.dat"), [0; 8]).unwrap();
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let mut ask = |kind: &str, args: &str| {
        daemon.request(kind, "ask", Some(args));
        kassiber_pytext::loads(&daemon.terminal("ask")).unwrap()
    };
    let folder = serde_json::json!({"folder":drive}).to_string();
    let flag = |reply: &kassiber_pyjson::Value, key: &str| {
        path(reply, &["data", key]) == Some(&kassiber_pyjson::Value::Bool(true))
    };
    let archive = ask("ui.node.location", &folder);
    assert!(flag(&archive, "existing") && !flag(&archive, "pruned"));
    assert!(!flag(&archive, "configured"), "{archive:?}");
    assert_eq!(
        path(&archive, &["data", "data_dir"]).and_then(text),
        drive.to_str()
    );
    // The blocks decide, whatever the owner's settings say.
    std::fs::write(drive.join("bitcoin.conf"), "prune=2000\n").unwrap();
    assert!(!flag(&ask("ui.node.location", &folder), "pruned"));
    std::fs::rename(
        drive.join("blocks/blk00000.dat"),
        drive.join("blocks/blk00007.dat"),
    )
    .unwrap();
    let pruned = ask("ui.node.location", &folder);
    assert!(flag(&pruned, "existing") && flag(&pruned, "pruned"));
    assert_ne!(
        path(&archive, &["data", "location_id"]),
        path(&pruned, &["data", "location_id"]),
        "a changed mode needs a new confirmation"
    );
    // A node that keeps its blocks elsewhere cannot be used from here.
    std::fs::rename(
        drive.join("blocks/blk00007.dat"),
        desk.base_path().join("blk00007.dat"),
    )
    .unwrap();
    assert_eq!(kind_of(&ask("ui.node.location", &folder)), "error");
    let mut names: Vec<_> = std::fs::read_dir(&drive)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["bitcoin.conf", "blocks", "chainstate"]);
}

#[test]
fn folder_preview_is_local_only_and_start_cannot_silently_change_drives() {
    let desk = Desk::with_seed("node", None);
    let drive = desk.base_path().join("External SSD");
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    let mut ask = |kind: &str, args: &str| {
        daemon.request(kind, "ask", Some(args));
        kassiber_pytext::loads(&daemon.terminal("ask")).unwrap()
    };
    std::fs::create_dir(&drive).unwrap();
    let folder = serde_json::json!({"folder":drive}).to_string();
    let selected = ask("ui.node.location", &folder);
    assert_eq!(kind_of(&selected), "ui.node.location", "{selected:?}");
    let id = path(&selected, &["data", "location_id"])
        .and_then(text)
        .unwrap();
    let data = drive.join("Kassiber Bitcoin Core");
    assert_eq!(
        path(&selected, &["data", "data_dir"]).and_then(text),
        data.to_str()
    );
    assert!(!data.exists());
    for bad in [
        r#"{"folder":"../escape"}"#,
        r#"{"folder":"//host/share"}"#,
        r#"{"folder":null,"path":"/tmp"}"#,
    ] {
        assert_eq!(kind_of(&ask("ui.node.location", bad)), "error");
    }
    let mut args = serde_json::json!({"pruned":false,"download":true,"confirm":true});
    for expected in ["validation", "network_egress_disabled"] {
        let reply = ask("ui.node.start", &args.to_string());
        assert_eq!(
            path(&reply, &["error", "code"]).and_then(text),
            Some(expected)
        );
        args["location_id"] = serde_json::json!(id);
    }
    assert!(!data.exists());
    std::fs::rename(&drive, desk.base_path().join("removed")).unwrap();
    let detached = ask("ui.node.status", "{}");
    assert_eq!(
        path(&detached, &["data", "stage"]).and_then(text),
        Some("drive")
    );
    assert!(!drive.exists());
    let reset = ask("ui.node.location", r#"{"folder":null}"#);
    assert_eq!(
        path(&reset, &["data", "stage"]).and_then(text),
        Some("idle")
    );
    let stale = ask("ui.node.start", &args.to_string());
    assert_eq!(
        path(&stale, &["error", "code"]).and_then(text),
        Some("validation")
    );
    daemon.request("daemon.shutdown", "stop", None);
    daemon.terminal("stop");
    daemon.exit_cleanly();
}

#[test]
#[cfg(target_os = "linux")]
fn sign_in_registration_is_local_reversible_and_respects_offline() {
    let desk = Desk::with_seed("node", None);
    let root = desk.base_path().join("xdg-data/kassiber/bitcoin-core");
    let file = desk
        .base_path()
        .join("xdg-config/autostart/at.bitcoinaustria.kassiber-node.desktop");
    assert!(!desk
        .raw_command(&["--node-login"])
        .status()
        .unwrap()
        .success());
    assert!(!file.exists() && !root.exists());
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)
        .unwrap();
    let status = desk.ask("ui.node.status", "{}");
    let version = path(&status, &["data", "version"]).and_then(text).unwrap();
    std::fs::write(root.join(format!("bitcoind-{version}")), []).unwrap();
    std::fs::write(root.join("tor-16.0.4.tar.gz"), []).unwrap();
    std::fs::write(root.join("storage"), "archive").unwrap();
    for enabled in [true, false] {
        let result = desk.ask("ui.node.login", &format!(r#"{{"enabled":{enabled}}}"#));
        assert_eq!(
            path(&result, &["data", "autostart"]),
            Some(&kassiber_pyjson::Value::Bool(enabled)),
            "{result:?}"
        );
        assert_eq!(file.exists(), enabled);
        assert!(!desk
            .raw_command(&["--node-login"])
            .status()
            .unwrap()
            .success());
        assert!(!root.join(".supervisor").exists());
    }
}

#[test]
#[cfg(target_os = "linux")]
fn helper_handshake_and_reopening_after_a_failed_launch() {
    // No executable, no download permission, no proxy. Keep the attempt observer armed.
    let mut desk = Desk::with_seed("node", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    let first = desk.ask(
        "ui.node.start",
        r#"{"pruned":false,"download":false,"confirm":true,"tor_only":false,"background":true}"#,
    );
    assert_eq!(kind_of(&first), "ui.node.start", "{first:?}");
    let mut last = first;
    for _ in 0..30 {
        if path(&last, &["data", "background"]) == Some(&kassiber_pyjson::Value::Bool(false)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        last = desk.ask("ui.node.status", "{}");
    }
    assert_eq!(
        path(&last, &["data", "stage"]).and_then(text),
        Some("missing"),
        "{last:?}"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn fresh_controllers_can_see_and_stop_a_session_during_handoff() {
    use std::io::{BufRead, BufReader, Write};
    let mut desk = Desk::with_seed("node", None);
    desk.env.remove("KASSIBER_NO_EGRESS");
    let mut child = desk.raw_command(&["--node-session"]).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(
            br#"{"confirm":true,"pruned":false,"download":false,"route":"Direct"}
"#,
        )
        .unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready, "ready\n");
    // Each ask shuts down that daemon. Only the explicit stop should take effect.
    for expected in ["starting", "starting", "stopping"] {
        let kind = if expected == "stopping" {
            "ui.node.stop"
        } else {
            "ui.node.status"
        };
        let row = desk.ask(kind, "{}");
        assert_eq!(
            path(&row, &["data", "stage"]).and_then(text),
            Some(expected),
            "{row:?}"
        );
        assert_eq!(
            path(&row, &["data", "background"]),
            Some(&kassiber_pyjson::Value::Bool(true))
        );
    }
    input.write_all(b"go\n").unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    let last = desk.ask("ui.node.status", "{}");
    assert_eq!(
        path(&last, &["data", "stage"]).and_then(text),
        Some("stopped")
    );
    assert!(!desk
        .base_path()
        .join("xdg-data/kassiber/bitcoin-core/main")
        .exists());
}

/// `kassiber node` asks for every choice the desktop shows before a first start,
/// downloads nothing unasked and changes nothing when it refuses.
#[test]
fn node_commands_refuse_before_anything_is_written_or_fetched() {
    let desk = Desk::with_seed("node", None);
    let run = |args: &[&str]| {
        let all: Vec<&str> = std::iter::once("node")
            .chain(args.iter().copied())
            .collect();
        let output = desk.run(&all, b"");
        let out = String::from_utf8(output.stdout).unwrap();
        kassiber_pytext::loads(out.trim()).unwrap_or_else(|_| panic!("{args:?}: {out}"))
    };
    let code = |reply: &kassiber_pyjson::Value| {
        path(reply, &["error", "code"])
            .and_then(text)
            .map(str::to_owned)
    };
    let message = |reply: &kassiber_pyjson::Value| {
        path(reply, &["error", "message"])
            .and_then(text)
            .unwrap_or_default()
            .to_owned()
    };
    let status = run(&["status"]);
    assert_eq!(kind_of(&status), "node.status", "{status:?}");
    for key in ["in_app", "configured", "background"] {
        assert_eq!(
            path(&status, &["data", key]),
            Some(&kassiber_pyjson::Value::Bool(false)),
            "{key}"
        );
    }
    let choose = run(&["start"]);
    assert_eq!(code(&choose).as_deref(), Some("validation"));
    assert!(message(&choose).contains("how many blocks"), "{choose:?}");
    let download = run(&["start", "--pruned", "--allow-low-space"]);
    assert_eq!(code(&download).as_deref(), Some("interaction_required"));
    let missing = run(&["start", "--pruned", "--folder", "/missing/folder"]);
    assert_eq!(code(&missing).as_deref(), Some("validation"));
    // A folder that holds a node decides its own mode.
    let drive = desk.base_path().join("Bitcoin");
    std::fs::create_dir_all(drive.join("blocks")).unwrap();
    std::fs::create_dir(drive.join("chainstate")).unwrap();
    std::fs::write(drive.join("blocks/blk00000.dat"), [0; 8]).unwrap();
    let folder = drive.to_str().unwrap();
    let prune = run(&["start", "--pruned", "--folder", folder]);
    assert_eq!(code(&prune).as_deref(), Some("validation"));
    assert!(message(&prune).contains("never pruned"), "{prune:?}");
    let existing = run(&["start", "--folder", folder]);
    assert_eq!(
        code(&existing).as_deref(),
        Some("interaction_required"),
        "an existing node needs no mode, only the download"
    );
    let stopped = run(&["stop"]);
    assert_eq!(kind_of(&stopped), "node.stop", "{stopped:?}");
    assert_eq!(kind_of(&run(&["sign-in", "on"])), "error");
    // An entry the app made is reported and left alone, but can be turned off.
    let elsewhere = |expected: bool| {
        assert_eq!(
            path(&run(&["status"]), &["data", "autostart_elsewhere"]),
            Some(&kassiber_pyjson::Value::Bool(expected))
        );
    };
    elsewhere(false);
    let marker = {
        let status = run(&["status"]);
        let data = path(&status, &["data", "data_dir"]).and_then(text).unwrap();
        let root = std::path::Path::new(data).parent().unwrap().to_owned();
        std::fs::create_dir_all(&root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        root.join("login-enabled")
    };
    std::fs::write(&marker, "another program").unwrap();
    elsewhere(true);
    assert_eq!(code(&run(&["sign-in", "on"])).as_deref(), Some("conflict"));
    assert_eq!(kind_of(&run(&["sign-in", "off"])), "node.sign-in");
    assert!(!marker.exists());
    elsewhere(false);
    // The same test build refuses egress, so a permitted download stops there.
    let refused = run(&[
        "start",
        "--pruned",
        "--allow-low-space",
        "--download",
        "--tor",
        "off",
    ]);
    assert_eq!(
        code(&refused).as_deref(),
        Some("network_egress_disabled"),
        "{refused:?}"
    );
    let status = run(&["status"]);
    assert_eq!(
        path(&status, &["data", "configured"]),
        Some(&kassiber_pyjson::Value::Bool(false))
    );
    assert_eq!(std::fs::read_dir(&drive).unwrap().count(), 2);
}
