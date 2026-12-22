use kassiber_envelope::{get, py_str, s};
use kassiber_setup::core_credentials::{candidates, reference, resolve};
#[test]
fn core_references_reselect_current_local_credentials_without_password_in_identity() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(".bitcoin");
    std::fs::create_dir(&dir).unwrap();
    let conf = dir.join("bitcoin.conf");
    std::fs::write(&conf,"rpcuser=alice\nrpcpassword=synthetic-old\n[main]\nrpcport=18444\n[test]\nrpcconnect=example.test\n").unwrap();
    let found = candidates(root.path(), None).unwrap();
    // main, testnet4, regtest and signet; `[test]` points off this machine.
    assert_eq!(found.len(), 4);
    assert_eq!(get(&found[0], "url"), Some(&s("http://127.0.0.1:18444")));
    assert_eq!(reference(&found[0]), "local-core:6f4c276aca76e7d5258e05f0");
    let id = reference(&found[0]);
    std::fs::write(
        &conf,
        "rpcuser=alice\nrpcpassword=synthetic-new\nmain.rpcport=18444\n",
    )
    .unwrap();
    assert_eq!(
        get(&resolve(root.path(), None, &id).unwrap(), "password"),
        Some(&s("synthetic-new"))
    );
    std::fs::write(
        &conf,
        "rpcuser=bob\nrpcpassword=synthetic-new\nmain.rpcport=18444\n",
    )
    .unwrap();
    assert_eq!(
        resolve(root.path(), None, &id).unwrap_err().code,
        "validation"
    );
    std::fs::write(
        &conf,
        "rpcuser=alice\nrpcpassword=synthetic-new\nrpcconnect=example.test\n",
    )
    .unwrap();
    assert!(candidates(root.path(), None).unwrap().is_empty());
    std::fs::write(
        &conf,
        "rpcuser=alice\nrpcpassword=synthetic-new\nrpcurl=http://127.0.0.1%invalid:8332\n",
    )
    .unwrap();
    assert!(candidates(root.path(), None).unwrap().is_empty());
}

#[test]
fn core_candidate_alias_precedence_cookie_dedup_and_ipv6_match_python() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(".bitcoin");
    std::fs::create_dir_all(dir.join("testnet3")).unwrap();
    std::fs::create_dir_all(dir.join("testnet4")).unwrap();
    std::fs::write(dir.join("testnet3/.cookie"), "synthetic-cookie").unwrap();
    std::fs::write(dir.join("testnet4/.cookie"), "synthetic-cookie").unwrap();
    std::fs::write(dir.join("bitcoin.conf"),"rpcuser=alice\nrpcpassword=synthetic-secret\n[main]\nrpcconnect=[::1]:18445\n[test]\nrpcport=18333\n[testnet4]\nrpcport=18334\n").unwrap();
    let found = candidates(root.path(), None).unwrap();
    // `test` is testnet3 only: its own `[test]` section and `testnet3`
    // cookie. Testnet4 is its own network with its own section and cookie.
    let summary: Vec<_> = found
        .iter()
        .map(|c| {
            (
                py_str(get(c, "network").unwrap()),
                py_str(get(c, "url").unwrap()),
                py_str(get(c, "auth_source").unwrap()),
                get(c, "cookiefile").map(py_str).unwrap_or_default(),
            )
        })
        .collect();
    let cookie = |part: &str| {
        dir.join(part)
            .join(".cookie")
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(
        summary,
        [
            (
                "main".into(),
                "http://[::1]:18445".into(),
                "basic".into(),
                String::new()
            ),
            (
                "test".into(),
                "http://127.0.0.1:18333".into(),
                "basic".into(),
                String::new()
            ),
            (
                "test".into(),
                "http://127.0.0.1:18333".into(),
                "cookiefile".into(),
                cookie("testnet3")
            ),
            (
                "testnet4".into(),
                "http://127.0.0.1:18334".into(),
                "basic".into(),
                String::new()
            ),
            (
                "testnet4".into(),
                "http://127.0.0.1:18334".into(),
                "cookiefile".into(),
                cookie("testnet4")
            ),
            (
                "regtest".into(),
                "http://127.0.0.1:18443".into(),
                "basic".into(),
                String::new()
            ),
            (
                "signet".into(),
                "http://127.0.0.1:38332".into(),
                "basic".into(),
                String::new()
            ),
        ]
    );
}

#[test]
fn testnet4_core_uses_its_own_port_and_never_the_testnet3_cookie() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(".bitcoin");
    std::fs::create_dir_all(dir.join("testnet4")).unwrap();
    std::fs::write(dir.join("testnet4/.cookie"), "synthetic-cookie").unwrap();
    let found = candidates(root.path(), None).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(get(&found[0], "network"), Some(&s("testnet4")));
    assert_eq!(get(&found[0], "url"), Some(&s("http://127.0.0.1:48332")));
    assert_eq!(get(&found[0], "name"), Some(&s("local-core-testnet4")));
}

#[test]
fn the_platform_default_a_moved_datadir_and_a_picked_folder_are_all_found() {
    let temp = tempfile::tempdir().unwrap();
    let home = kassiber_paths::canonicalize(temp.path()).unwrap();
    let mut context = kassiber_paths::Context::from_env().unwrap();
    context.home = home.clone();
    let cookies = |picked: Option<&str>| -> Vec<String> {
        candidates(&home, picked)
            .unwrap()
            .iter()
            .map(|c| py_str(get(c, "cookiefile").unwrap()))
            .collect()
    };
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    // Core's own default folder on this platform.
    let default = context.bitcoin_core_dirs().remove(0);
    #[cfg(windows)]
    let default = {
        // The process's APPDATA is not under this test's home.
        let _ = default;
        home.join(".bitcoin")
    };
    std::fs::create_dir_all(&default).unwrap();
    std::fs::write(default.join(".cookie"), "__cookie__:a").unwrap();
    assert_eq!(cookies(None), [text(default.join(".cookie"))]);
    // `datadir=` in the default bitcoin.conf moves the cookie with the data.
    let drive = home.join("drive");
    std::fs::create_dir(&drive).unwrap();
    std::fs::write(drive.join(".cookie"), "__cookie__:b").unwrap();
    std::fs::write(
        default.join("bitcoin.conf"),
        format!("datadir={}\n", drive.display()),
    )
    .unwrap();
    assert_eq!(cookies(None), [text(drive.join(".cookie"))]);
    // A picked folder is the only one searched.
    std::fs::remove_file(default.join("bitcoin.conf")).unwrap();
    let picked = drive.to_str();
    assert_eq!(cookies(picked), [text(drive.join(".cookie"))]);
    let id = reference(&candidates(&home, picked).unwrap()[0]);
    assert!(resolve(&home, picked, &id).is_ok());
    assert_eq!(resolve(&home, None, &id).unwrap_err().code, "validation");
    assert_eq!(
        candidates(&home, Some("/missing/folder")).unwrap_err().code,
        "validation"
    );
}

/// Only one of two folders may hold the current password of a login. Both stay
/// selectable, under the references the node search reports.
#[cfg(target_os = "macos")]
#[test]
fn two_passwords_for_one_login_resolve_separately() {
    let temp = tempfile::tempdir().unwrap();
    let home = kassiber_paths::canonicalize(temp.path()).unwrap();
    for (dir, password) in [
        ("Library/Application Support/Bitcoin", "old"),
        (".bitcoin", "current"),
    ] {
        let dir = home.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("bitcoin.conf"),
            format!("[main]\nrpcuser=u\nrpcpassword={password}\n"),
        )
        .unwrap();
    }
    let found = candidates(&home, None).unwrap();
    let passwords: Vec<_> = found
        .iter()
        .filter(|c| get(c, "network") == Some(&s("main")))
        .map(|c| {
            let resolved = resolve(&home, None, &reference(c)).unwrap();
            py_str(get(&resolved, "password").unwrap())
        })
        .collect();
    assert_eq!(passwords, ["old", "current"]);
}
