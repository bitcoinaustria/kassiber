mod support;
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::{dumps, Options, Value};
use kassiber_setup::backends::Config;
use support::*;
fn canonical(v: &Value) -> String {
    dumps(
        v,
        &Options {
            sort_keys: true,
            ..Default::default()
        },
    )
    .unwrap()
}
fn config(f: &Fixture) -> Config {
    let mut c =
        Config::load_with_env(&f._root.path().join("absent.env"), &Default::default()).unwrap();
    c.merge(f.book.connection()).unwrap();
    c
}
fn run(f: &Fixture, c: &mut Config, op: &str, args: Value) -> Value {
    c.merge(f.book.connection()).unwrap();
    c.execute(f.book.connection(), op, &args, &f.sources)
        .unwrap()
}
fn create(f: &Fixture, c: &mut Config, name: &str, kind: &str, chain: &str) -> Value {
    run(
        f,
        c,
        "backends.create",
        dict([
            ("name", s(name)),
            ("kind", s(kind)),
            ("chain", s(chain)),
            ("url", s("https://example.test/api")),
        ]),
    )
}

#[test]
fn onboarding_refuses_an_unreportable_name_before_writing_a_workspace() {
    let f = Fixture::new();
    let mut c = config(&f);
    let db = f.book.connection();
    let args = dict([
        ("workspace_label", s("Main")),
        ("profile_label", s("Personal:2026")),
    ]);
    let err = c.onboard(db, &args, &f.sources).unwrap_err();
    assert_eq!(err.code, "validation");
    assert!(err.message.contains("Book name"));
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM workspaces", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn onboarding_only_gets_an_opt_in_migration_flag() {
    let f = Fixture::new();
    let file = f._root.path().join("backends.env");
    std::fs::write(
        &file,
        "KASSIBER_BACKEND_FULCRUM_TOKEN=sample-private-value\n",
    )
    .unwrap();
    let mut c = Config::load_with_env(&file, &Default::default()).unwrap();
    let op = "ui.backends.public_defaults";
    let ordinary = run(&f, &mut c, op, Value::Null);
    assert!(get(&ordinary, "can_migrate_credentials").is_none());
    let setup = run(
        &f,
        &mut c,
        op,
        dict([("include_migration_status", Value::Bool(true))]),
    );
    assert_eq!(
        get(&setup, "can_migrate_credentials"),
        Some(&Value::Bool(true))
    );
    assert!(!canonical(&setup).contains("sample-private-value"));
    assert_eq!(get(&ordinary, "backends"), get(&setup, "backends"));
}

#[test]
fn malformed_backend_locations_never_echo_embedded_credentials() {
    let f = Fixture::new();
    let mut c = config(&f);
    for (i, (field, location)) in [
        (
            "url",
            "https://alice:synthetic-password@[invalid]/api?token=synthetic-token",
        ),
        (
            "url",
            "https://alice:synthetic-password@/api?token=synthetic-token",
        ),
        (
            "url",
            "https://alice:synthetic-password@example.test:synthetic-token/api",
        ),
        (
            "url",
            "https:alice:synthetic-password@example.test?token=synthetic-token",
        ),
        (
            "tor_proxy",
            "socks5h://alice:synthetic-password@[invalid]:9050",
        ),
        ("tor_proxy", "socks5h://alice:synthetic-password@:9050"),
        (
            "tor_proxy",
            "alice:synthetic-password@example.test:synthetic-token",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args = dict([
            ("name", s(format!("malformed-{i}"))),
            ("kind", s("electrum")),
            ("url", s("ssl://example.test:50002")),
        ]);
        if let Value::Dict(fields) = &mut args {
            fields.retain(|(key, _)| *key != field.into());
            fields.push((field.into(), s(location)));
        }
        let result = run(&f, &mut c, "backends.create", args);
        assert_eq!(get(&result, field), Some(&s("<redacted>")), "{field}");
        let encoded = canonical(&result);
        assert!(!encoded.contains("synthetic-password"));
        assert!(!encoded.contains("synthetic-token"));
    }
}

#[test]
fn backend_default_replacement_stays_on_chain_and_prefers_user_sync_backends() {
    let f = Fixture::new();
    f.book.connection().execute_batch("INSERT INTO settings(key,value) VALUES('backend_bootstrap_mode','manual'),('bootstrap_backend_tombstones','[\"fulcrum\", \"liquid\", \"liquid-blockstream\", \"mempool\"]')").unwrap();
    let mut c = config(&f);
    for (name, kind, chain) in [
        ("aa-commerce", "btcpay", "bitcoin"),
        ("ab-liquid", "electrum", "liquid"),
        ("zz-bitcoin", "electrum", "bitcoin"),
        ("chosen", "esplora", "bitcoin"),
    ] {
        create(&f, &mut c, name, kind, chain);
    }
    run(
        &f,
        &mut c,
        "backends.set-default",
        dict([("name", s("chosen"))]),
    );
    let deleted = run(&f, &mut c, "backends.delete", dict([("name", s("chosen"))]));
    assert_eq!(get(&deleted, "default_backend"), Some(&s("zz-bitcoin")));
    c.merge(f.book.connection()).unwrap();
    let err = c
        .execute(
            f.book.connection(),
            "backends.delete",
            &dict([("name", s("zz-bitcoin"))]),
            &f.sources,
        )
        .unwrap_err();
    assert_eq!(err.code, "conflict");
    assert!(err.message.contains("No bitcoin backend"));
    assert!(f
        .book
        .connection()
        .query_row("SELECT 1 FROM backends WHERE name='zz-bitcoin'", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok());
}

#[test]
fn backend_wallet_and_btcpay_provenance_references_block_deletion() {
    let f = Fixture::seed();
    let mut c = config(&f);
    create(&f, &mut c, "private", "esplora", "bitcoin");
    let p = f.profile();
    let pid = text(&p, "id");
    let wid = text(&p, "workspace_id");
    f.book.connection().execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('wallet',?,?,'Settlement','address_list','{\"btcpay_provenance\":[{\"backend\":\" PRIVATE \"}]}','t')",[wid,pid]).unwrap();
    // Routing ignores the name's case, so its references do too.
    f.book.connection().execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('direct',?,?,'Till','address_list','{\"backend\":\"Private\"}','t')",[text(&p, "workspace_id"),text(&p, "id")]).unwrap();
    let err = c
        .execute(
            f.book.connection(),
            "backends.delete",
            &dict([("name", s("private"))]),
            &f.sources,
        )
        .unwrap_err();
    assert_eq!(err.code, "conflict");
    assert_eq!(
        get(err.details.as_ref().unwrap(), "wallet_refs"),
        Some(&Value::List(vec![
            s("Main/Book/Settlement"),
            s("Main/Book/Till")
        ]))
    );
}

fn local_core(f: &Fixture) -> std::path::PathBuf {
    let dir = f._root.path().join("custom core data");
    for subdir in ["blocks", "chainstate"] {
        std::fs::create_dir_all(dir.join(subdir)).unwrap();
    }
    let cookie = dir.join(".cookie");
    std::fs::write(&cookie, "__cookie__:synthetic-cookie").unwrap();
    dir
}

fn core_onboarding(overrides: serde_json::Value) -> Value {
    let mut backend = serde_json::json!({"name":"local","kind":"bitcoinrpc","chain":"bitcoin","network":"main","url":"http://127.0.0.1:8332"});
    backend
        .as_object_mut()
        .unwrap()
        .extend(overrides.as_object().unwrap().clone());
    kassiber_pytext::loads(&serde_json::json!({
        "workspace_label":"Main","profile_label":"Book","backend_setup_mode":"custom","backend":backend
    }).to_string()).unwrap()
}

#[test]
fn onboarding_saves_manual_core_login_and_returns_only_presence_flags() {
    use serde_json::json;
    for cookie in [true, false] {
        let f = Fixture::new();
        let db = f.book.connection();
        let args = if cookie {
            json!({"cookiefile":local_core(&f).join(".cookie")})
        } else {
            json!({"username":"synthetic-user","password":"synthetic-password"})
        };
        let result = config(&f)
            .onboard(db, &core_onboarding(args.clone()), &f.sources)
            .unwrap();
        assert_eq!(get(&result, "default_backend"), Some(&s("local")));
        let backend = get(&result, "backend").unwrap();
        assert_eq!(get(backend, "has_cookiefile"), Some(&Value::Bool(cookie)));
        assert_eq!(get(backend, "has_username"), Some(&Value::Bool(!cookie)));
        assert_eq!(get(backend, "has_password"), Some(&Value::Bool(!cookie)));
        let text = canonical(&result);
        assert!(!text.contains("custom core data") && !text.contains("synthetic-"));
        let saved: String = db
            .query_row(
                "SELECT config_json FROM backends WHERE name='local'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&saved).unwrap(),
            args
        );
    }
}

#[test]
fn onboarding_name_conflict_suggests_a_free_name_without_overwriting() {
    let f = Fixture::new();
    let db = f.book.connection();
    let args = core_onboarding(
        serde_json::json!({"username":"synthetic-user","password":"synthetic-password"}),
    );
    let mut c = config(&f);
    c.onboard(db, &args, &f.sources).unwrap();
    let err = c.onboard(db, &args, &f.sources).unwrap_err();
    assert_eq!(err.code, "conflict");
    let details = err.details.unwrap();
    assert_eq!(get(&details, "field"), Some(&s("backend_name")));
    assert_eq!(get(&details, "suggestion"), Some(&s("local-2")));
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM workspaces", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn invalid_core_login_rolls_back_onboarding() {
    use serde_json::json;
    let f = Fixture::new();
    let db = f.book.connection();
    let cookie = local_core(&f).join(".cookie");
    let mut c = config(&f);
    for login in [
        json!({"cookiefile":cookie, "url":"https://example.test"}),
        json!({"cookiefile":cookie, "url":r"http://example.test\@127.0.0.1:8332"}),
        json!({"cookiefile":cookie, "tor_proxy":"socks5://localhost:9050"}),
        json!({"cookiefile":cookie, "kind":"electrum"}),
        json!({"cookiefile":cookie, "username":"synthetic-user","password":"synthetic-password"}),
        json!({"cookiefile":cookie, "credential_ref":"local-core:stale"}),
        json!({"cookiefile":f._root.path().join("unrelated")}),
        json!({"username":"synthetic-user"}),
        json!({"password":"synthetic-password"}),
    ] {
        let err = c
            .onboard(db, &core_onboarding(login), &f.sources)
            .unwrap_err();
        assert_eq!(err.code, "validation");
        assert!(!err.message.contains("synthetic-") && !err.message.contains("custom core data"));
    }
    let vars = [
        ("KASSIBER_BACKEND_LOCAL_KIND".into(), "bitcoinrpc".into()),
        (
            "KASSIBER_BACKEND_LOCAL_URL".into(),
            "https://example.test".into(),
        ),
    ]
    .into_iter()
    .collect();
    let mut overridden = Config::load_with_env(&f._root.path().join("absent.env"), &vars).unwrap();
    let err = overridden
        .onboard(
            db,
            &core_onboarding(json!({"cookiefile":cookie})),
            &f.sources,
        )
        .unwrap_err();
    assert_eq!(err.code, "conflict");
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM workspaces", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM backends", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn settings_rechecks_detected_login_before_replacing_saved_auth() {
    use kassiber_setup::core_credentials::{candidates, reference};
    use serde_json::json;
    let f = Fixture::new();
    let db = f.book.connection();
    let mut c = config(&f);
    let dir = local_core(&f);
    std::fs::write(
        dir.join("bitcoin.conf"),
        "rpcuser=synthetic-user\nrpcpassword=synthetic-pass\n",
    )
    .unwrap();
    let choices = candidates(f._root.path(), dir.to_str()).unwrap();
    let select = |mode: &str| {
        let candidate = choices
            .iter()
            .find(|row| {
                get(row, "network") == Some(&s("main")) && get(row, "auth_source") == Some(&s(mode))
            })
            .unwrap();
        json!({"name":"local","credential_ref":reference(candidate),"core_folder":dir})
    };
    let args = |value: &serde_json::Value| kassiber_pytext::loads(&value.to_string()).unwrap();
    run(
        &f,
        &mut c,
        "ui.backends.create",
        args(&json!({
            "name":"local","kind":"bitcoinrpc","chain":"bitcoin","network":"main","url":"http://127.0.0.1:8332",
            "token":"synthetic-token","auth_header":"synthetic-header","tor_proxy":"socks5://localhost:9050"
        })),
    );
    c.merge(db).unwrap();
    let op = "ui.backends.update";
    let mut selected = select("basic");
    assert!(c.execute(db, op, &args(&selected), &f.sources).is_err());
    selected["clear"] = json!(["tor_proxy"]);
    for (field, wrong) in [
        ("url", json!("http://127.0.0.1:9999")),
        ("network", json!("regtest")),
        ("credential_ref", json!("local-core:stale")),
        ("config", json!({"rpc_password":"synthetic-override"})),
    ] {
        let mut bad = selected.clone();
        bad[field] = wrong;
        assert!(c.execute(db, op, &args(&bad), &f.sources).is_err());
    }
    assert_eq!(
        db.query_row("SELECT token FROM backends WHERE name='local'", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap(),
        "synthetic-token"
    );
    for (login, cookie) in [
        (selected, false),
        (select("cookiefile"), true),
        (select("basic"), false),
    ] {
        let result = run(&f, &mut c, op, args(&login));
        for field in ["has_token", "has_auth_header"] {
            assert_eq!(get(&result, field), Some(&Value::Bool(false)));
        }
        assert_eq!(get(&result, "has_cookiefile"), Some(&Value::Bool(cookie)));
        assert_eq!(get(&result, "has_username"), Some(&Value::Bool(!cookie)));
        assert_eq!(get(&result, "has_password"), Some(&Value::Bool(!cookie)));
        let text = canonical(&result);
        assert!(!text.contains("custom core data") && !text.contains("synthetic-"));
    }
}

#[test]
fn desktop_core_cookie_switches_auth_without_disclosing_the_path() {
    let f = Fixture::new();
    let mut c = config(&f);
    let cookie = local_core(&f).join(".cookie");
    let login = dict([("username", s("user")), ("password", s("synthetic-login"))]);
    run(
        &f,
        &mut c,
        "ui.backends.create",
        dict([
            ("name", s("local")),
            ("kind", s("bitcoinrpc")),
            ("url", s("http://127.0.0.1:8332")),
            ("config", login.clone()),
        ]),
    );
    let result = run(
        &f,
        &mut c,
        "ui.backends.update",
        dict([
            ("name", s("local")),
            (
                "config",
                dict([("cookiefile", s(cookie.to_str().unwrap()))]),
            ),
            ("clear", Value::List(vec![s("username"), s("password")])),
        ]),
    );
    assert_eq!(get(&result, "has_cookiefile"), Some(&Value::Bool(true)));
    for field in ["has_username", "has_password"] {
        assert_eq!(get(&result, field), Some(&Value::Bool(false)));
    }
    for view in [
        result,
        run(&f, &mut c, "ui.backends.settings.list", Value::Null),
    ] {
        let text = canonical(&view);
        assert!(!text.contains("custom core data") && !text.contains("synthetic-"));
    }
    let result = run(
        &f,
        &mut c,
        "ui.backends.update",
        dict([
            ("name", s("local")),
            ("config", login),
            ("clear", Value::List(vec![s("cookiefile")])),
        ]),
    );
    assert_eq!(get(&result, "has_cookiefile"), Some(&Value::Bool(false)));
    assert_eq!(get(&result, "has_password"), Some(&Value::Bool(true)));
}

#[test]
fn wallet_options_distinguish_managed_core_without_disclosing_urls() {
    let f = Fixture::new();
    let mut c = config(&f);
    for (name, port) in [("kassiber-core", 38329), ("bitcoin-core", 8332)] {
        run(
            &f,
            &mut c,
            "backends.create",
            dict([
                ("name", s(name)),
                ("kind", s("bitcoinrpc")),
                ("url", s(format!("http://127.0.0.1:{port}"))),
            ]),
        );
    }
    let options = run(&f, &mut c, "ui.backends.options", dict::<&str>([]));
    let Some(Value::List(rows)) = get(&options, "backends") else {
        panic!("missing backend options");
    };
    for name in ["kassiber-core", "bitcoin-core"] {
        let row = rows
            .iter()
            .find(|r| get(r, "name") == Some(&s(name)))
            .unwrap();
        assert!(get(row, "url").is_none());
        assert_eq!(get(row, "managed_core").is_some(), name == "kassiber-core");
    }
}

#[test]
fn backend_secrets_are_stored_exactly_and_allowlisted_output_never_discloses_them() {
    let f = Fixture::new();
    let mut c = config(&f);
    let args=kassiber_pytext::loads(r#"{"name":"private","kind":"bitcoinrpc","url":"https://alice:synthetic-secret@EXAMPLE.test:8443/api?key=synthetic-query#synthetic-fragment","token":" synthetic-token ","auth_header":"Bearer synthetic-header","tor_proxy":"bob:synthetic-proxy@localhost:9050","config":{"rpc_password":"  synthetic-password  ","macaroon":"synthetic-macaroon","unknown":"synthetic-unknown","certificate":"/private/ca.pem","rpc_user":"synthetic-user"}}"#).unwrap();
    let result = run(&f, &mut c, "backends.create", args);
    let raw = f
        .book
        .connection()
        .query_row(
            "SELECT token,auth_header,config_json FROM backends WHERE name='private'",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(raw.0, " synthetic-token ");
    assert_eq!(raw.1, "Bearer synthetic-header");
    assert!(raw.2.contains("synthetic-macaroon"));
    assert!(raw.2.contains("\"password\": \"synthetic-password\""));
    for out in [
        result,
        run(&f, &mut c, "backends.get", dict([("name", s("private"))])),
        run(&f, &mut c, "backends.list", dict::<&str>([])),
        run(&f, &mut c, "ui.backends.options", dict::<&str>([])),
    ] {
        let rendered = canonical(&out);
        assert!(!rendered.contains("synthetic-"), "{rendered}");
        assert!(!rendered.contains("/private/ca.pem"));
    }
    let settings = canonical(&run(
        &f,
        &mut c,
        "ui.backends.settings.list",
        dict::<&str>([]),
    ));
    assert!(settings.contains("/private/ca.pem"));
    assert!(!settings.contains("synthetic-"));
    let revealed = run(
        &f,
        &mut c,
        "backends.reveal-token",
        dict([("name", s("private"))]),
    );
    assert_eq!(get(&revealed, "token"), Some(&s(" synthetic-token ")));
    assert_eq!(get(&revealed, "password"), Some(&s("synthetic-password")));
}

#[test]
fn backend_environment_overrides_are_ephemeral_and_cannot_be_deleted_or_defaulted() {
    let f = Fixture::new();
    let env = [
        ("KASSIBER_BACKEND_EPHEMERAL_KIND", "electrum"),
        ("KASSIBER_BACKEND_EPHEMERAL_URL", "ssl://example.test:50002"),
        ("KASSIBER_BACKEND_EPHEMERAL_TOKEN", "synthetic-env-token"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .into_iter()
    .collect();
    let mut c = Config::load_with_env(&f._root.path().join("absent.env"), &env).unwrap();
    c.seed_configuration(f.book.connection()).unwrap();
    c.merge(f.book.connection()).unwrap();
    assert_eq!(
        f.book
            .connection()
            .query_row(
                "SELECT count(*) FROM backends WHERE name='ephemeral'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    for op in ["backends.set-default", "backends.delete"] {
        let err = c
            .execute(
                f.book.connection(),
                op,
                &dict([("name", s("ephemeral"))]),
                &f.sources,
            )
            .unwrap_err();
        assert_eq!(err.code, "conflict");
    }
    create(&f, &mut c, "ephemeral", "electrum", "bitcoin");
    let out = run(&f, &mut c, "backends.get", dict([("name", s("ephemeral"))]));
    assert_eq!(get(&out, "source"), Some(&s("environment")));
    assert_eq!(get(&out, "has_token"), Some(&Value::Bool(true)));
    assert_eq!(
        f.book
            .connection()
            .query_row(
                "SELECT token FROM backends WHERE name='ephemeral'",
                [],
                |r| r.get::<_, Option<String>>(0)
            )
            .unwrap(),
        None
    );
}

#[test]
fn backend_deleted_presets_stay_deleted_after_restart_and_seed() {
    let f = Fixture::new();
    let mut c = config(&f);
    c.seed_configuration(f.book.connection()).unwrap();
    c.merge(f.book.connection()).unwrap();
    run(
        &f,
        &mut c,
        "backends.delete",
        dict([("name", s("mempool"))]),
    );
    let mut reopened = config(&f);
    reopened.seed_configuration(f.book.connection()).unwrap();
    reopened.merge(f.book.connection()).unwrap();
    let listed = canonical(&run(&f, &mut reopened, "backends.list", dict::<&str>([])));
    assert!(!listed.contains("\"name\": \"mempool\""));
    assert_eq!(
        f.book
            .connection()
            .query_row(
                "SELECT count(*) FROM backends WHERE name='mempool'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    create(&f, &mut reopened, "mempool", "esplora", "bitcoin");
    assert_eq!(
        get(
            &run(
                &f,
                &mut reopened,
                "backends.get",
                dict([("name", s("mempool"))])
            ),
            "source"
        ),
        Some(&s("database"))
    );
}

#[test]
fn desktop_bitcoin_pair_stays_bitcoin_only_until_a_liquid_server_is_added() {
    let f = Fixture::new();
    let db = f.book.connection();
    let mut c = config(&f);
    c.seed_configuration(db).unwrap();
    c.merge(db).unwrap();
    let args = dict([
        ("workspace_label", s("Main")),
        ("profile_label", s("Book")),
        ("backend_setup_mode", s("default")),
        ("include_liquid_backends", Value::Bool(false)),
    ]);
    c.onboard(db, &args, &f.sources).unwrap();
    let after_restart = || {
        let mut reopened = config(&f);
        reopened.seed_configuration(db).unwrap();
        let options = run(&f, &mut reopened, "ui.backends.options", Value::Null);
        let Some(Value::List(rows)) = get(&options, "backends") else {
            panic!("missing backend options");
        };
        let mut names: Vec<_> = rows.iter().map(|r| text(r, "name")).collect();
        names.sort();
        names
    };
    assert_eq!(after_restart(), ["fulcrum", "mempool"]);
    run(
        &f,
        &mut c,
        "ui.backends.create",
        dict([
            ("name", s("my-liquid")),
            ("kind", s("electrum")),
            ("url", s("ssl://les.bullbitcoin.com:995")),
            ("chain", s("liquid")),
            ("network", s("liquidv1")),
        ]),
    );
    assert_eq!(after_restart(), ["fulcrum", "mempool", "my-liquid"]);
}

/// Built-in setup with one chosen public server: it replaces the bundled Bitcoin pair and
/// becomes the default, the Liquid opt-in still applies, and nothing else may stand in for it.
#[test]
fn onboarding_built_in_setup_takes_one_chosen_public_bitcoin_server() {
    fn onboard(liquid: bool, backend: Value) -> (Fixture, Config, Result<Value, String>) {
        let f = Fixture::new();
        let mut c = config(&f);
        c.seed_configuration(f.book.connection()).unwrap();
        c.merge(f.book.connection()).unwrap();
        let args = dict([
            ("workspace_label", s("Main")),
            ("profile_label", s("Book")),
            ("backend_setup_mode", s("default")),
            ("include_liquid_backends", Value::Bool(liquid)),
            ("backend", backend),
        ]);
        let result = c
            .onboard(f.book.connection(), &args, &f.sources)
            .map_err(|e| format!("{}: {}", e.code, e.message));
        (f, c, result)
    }
    let server = |name: &str, kind: &str, url: &str, chain: &str| {
        dict([
            ("name", s(name)),
            ("kind", s(kind)),
            ("url", s(url)),
            ("chain", s(chain)),
            ("network", s("main")),
        ])
    };
    let listed = |f: &Fixture, c: &mut Config| -> Vec<String> {
        let list = run(f, c, "backends.list", dict::<&str>([]));
        let Value::List(rows) = &list else {
            panic!("backends.list: {}", canonical(&list))
        };
        rows.iter().map(|r| text(r, "name")).collect()
    };

    let blockstream = server(
        "electrum-blockstream",
        "electrum",
        "ssl://electrum.blockstream.info:50002",
        "bitcoin",
    );
    let (f, mut c, done) = onboard(false, blockstream.clone());
    let done = done.unwrap();
    assert_eq!(
        get(&done, "default_backend"),
        Some(&s("electrum-blockstream"))
    );
    assert_eq!(get(&done, "backend_setup_mode"), Some(&s("default")));
    assert_eq!(listed(&f, &mut c), ["electrum-blockstream"]);
    // Still a public setup: the explorer-link fallback and later seeds follow it.
    assert_eq!(
        f.book
            .connection()
            .query_row(
                "SELECT value FROM settings WHERE key='backend_bootstrap_mode'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "public"
    );
    c.seed_configuration(f.book.connection()).unwrap();
    assert_eq!(listed(&f, &mut c), ["electrum-blockstream"]);

    let (f, mut c, done) = onboard(true, blockstream);
    done.unwrap();
    let mut names = listed(&f, &mut c);
    names.sort();
    assert_eq!(
        names,
        ["electrum-blockstream", "liquid", "liquid-blockstream"]
    );

    for refused in [
        server("node", "bitcoinrpc", "http://127.0.0.1:8332", "bitcoin"),
        server("lq", "electrum", "ssl://blockstream.info:995", "liquid"),
        server(
            "fulcrum",
            "electrum",
            "ssl://electrum.blockstream.info:50002",
            "bitcoin",
        ),
        dict([("name", s("half"))]),
    ] {
        let (f, _c, done) = onboard(false, refused.clone());
        let err = done.unwrap_err();
        assert!(
            err.starts_with("validation") || err.starts_with("conflict"),
            "{}: {err}",
            canonical(&refused)
        );
        assert!(
            f.book
                .connection()
                .query_row("SELECT 1 FROM workspaces", [], |_| Ok(()))
                .is_err(),
            "a refused setup writes nothing"
        );
    }
}

#[test]
fn core_files_suggests_only_local_paths_and_opaque_logins_without_a_running_node() {
    let f = Fixture::new();
    let dir = f._root.path().join("core");
    std::fs::create_dir_all(dir.join("blocks")).unwrap();
    std::fs::create_dir(dir.join("chainstate")).unwrap();
    std::fs::write(dir.join(".cookie"), "__cookie__:never-return-this").unwrap();
    std::fs::write(dir.join("bitcoin.conf"), "[main]\nrpcport=19876\nrpcuser=private-login\nrpcpassword=private-password\n[signet]\nrpcuser=x\nrpcpassword=y\nrpcurl=http://localhost:1234/private-token\n[test]\nrpcconnect=remote.invalid\nrpcuser=x\nrpcpassword=y\n").unwrap();
    let mut c = config(&f);
    let args = dict([("core_folder", s(dir.to_str().unwrap()))]);
    let response = run(&f, &mut c, "ui.backends.core_files", args);
    let Value::List(rows) = get(&response, "candidates").unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(get(row, "url"), Some(&s("http://127.0.0.1:19876")));
        assert_eq!(get(row, "network"), Some(&s("main")));
    }
    assert!(rows
        .iter()
        .any(|r| get(r, "cookiefile") == Some(&s(dir.join(".cookie").to_str().unwrap()))));
    assert!(rows.iter().any(|r| get(r, "credential_ref").is_some()));
    let wire = canonical(&response);
    for secret in [
        "never-return-this",
        "private-login",
        "private-password",
        "private-token",
        "remote.invalid",
    ] {
        assert!(!wire.contains(secret));
    }
}

#[test]
fn desktop_liquid_picker_recognizes_environment_network_aliases() {
    let f = Fixture::new();
    for (input, expected) in [("mainnet", "liquidv1"), ("testnet", "liquidtestnet")] {
        let env = [("KASSIBER_BACKEND_LIQUID_NETWORK".into(), input.into())].into();
        let mut c = Config::load_with_env(&f._root.path().join("absent.env"), &env).unwrap();
        let options = run(&f, &mut c, "ui.backends.options", Value::Null);
        let Some(Value::List(rows)) = get(&options, "backends") else {
            panic!("missing backend options");
        };
        let liquid = rows.iter().find(|r| text(r, "name") == "liquid").unwrap();
        assert_eq!(text(liquid, "network"), expected);
    }
}

#[test]
fn desktop_liquid_picker_resolves_the_network_after_a_saved_chain_change() {
    let f = Fixture::new();
    let mut c = config(&f);
    for (network, expected) in [
        ("main", "liquidv1"),
        ("test", "liquidtestnet"),
        ("regtest", "elementsregtest"),
    ] {
        let name = format!("custom-{network}");
        run(
            &f,
            &mut c,
            "backends.create",
            dict([
                ("name", s(name.as_str())),
                ("kind", s("electrum")),
                ("chain", s("bitcoin")),
                ("network", s(network)),
                ("url", s("ssl://bitcoin.example.test:50002")),
            ]),
        );
        run(
            &f,
            &mut c,
            "backends.update",
            dict([
                ("name", s(name.as_str())),
                ("chain", s("liquid")),
                ("url", s("ssl://liquid.example.test:50002")),
            ]),
        );
        let options = run(&f, &mut c, "ui.backends.options", Value::Null);
        let Some(Value::List(rows)) = get(&options, "backends") else {
            panic!("missing backend options");
        };
        let backend = rows.iter().find(|r| text(r, "name") == name).unwrap();
        assert_eq!(text(backend, "network"), expected);
    }
}
