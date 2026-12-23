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
