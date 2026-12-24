//! Ports of book-network service policy and consistent-read regressions.
mod support;
use kassiber_envelope::{dict, get, py_str, s};
use kassiber_pyjson::{dumps, Options, Value};
use kassiber_setup::networks::{self, partition};
use support::*;
fn member<'a>(v: &'a Value, k: &str) -> &'a Value {
    get(v, k).unwrap()
}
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
fn data() -> Value {
    kassiber_pytext::loads(include_str!("../fixtures/python_networks.json")).unwrap()
}
/// The Python inserts are positional. Bind them to the historical profile columns.
fn seed_statement(sql: &Value) -> String {
    py_str(sql).replace(
        r#"INSERT INTO "profiles" VALUES"#,
        concat!("INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,",
            "tax_long_term_days,gains_algorithm,require_coarse_review,bitcoin_rail_carrying_value,",
            "cost_basis_pool_scope,journal_input_version,last_processed_input_version,",
            "required_journal_semantics_version,journal_semantics_version,last_processed_at,",
            "last_processed_tx_count,ownership_review_counts_json,created_at,swap_candidate_count) VALUES"),
    )
}
fn seed(index: usize) -> Fixture {
    let f = Fixture::new();
    let v = data();
    let Value::List(scenarios) = member(&v, "scenarios") else {
        panic!()
    };
    let Value::List(sql) = member(&scenarios[index], "seed") else {
        panic!()
    };
    f.book
        .connection()
        .execute_batch("PRAGMA foreign_keys=OFF; BEGIN")
        .unwrap();
    for sql in sql {
        f.book
            .connection()
            .execute_batch(&seed_statement(sql))
            .unwrap();
    }
    f.book
        .connection()
        .execute_batch("COMMIT; PRAGMA foreign_keys=ON")
        .unwrap();
    f
}
fn args(environment: &str) -> Value {
    dict([
        ("environment", s(environment)),
        (
            "declared_wallet_ids",
            Value::List(
                ["wallet-a", "wallet-b", "wallet-c"]
                    .into_iter()
                    .map(s)
                    .collect(),
            ),
        ),
    ])
}
fn bound(f: &Fixture, environment: &str, instance: Option<&str>) -> Value {
    let mut args = args(environment);
    if let Value::Dict(v) = &mut args {
        v.push(("chain_instance_id".into(), instance.map_or(Value::Null, s)));
    }
    let plan = networks::plan(f.book.connection(), "profile-1", &args).unwrap();
    assert_eq!(member(&plan, "can_apply"), &Value::Bool(true));
    if let Value::Dict(v) = &mut args {
        v.push(("plan_id".into(), member(&plan, "plan_id").clone()));
    }
    networks::bind(f.book.connection(), "profile-1", &args, &f.sources).unwrap()
}
#[test]
fn network_evidence_matches_python_including_absence_and_contradictions() {
    let v = data();
    let Value::List(cases) = member(&v, "evidence") else {
        panic!()
    };
    for case in cases {
        let (environment, instance, valid) = networks::evidence(member(case, "row"));
        assert_eq!(
            Value::List(vec![
                environment.map_or(Value::Null, s),
                instance.map_or(Value::Null, s),
                Value::Bool(valid)
            ]),
            *member(case, "expected"),
            "{}",
            canonical(member(case, "row"))
        );
    }
}
#[test]
fn network_bind_recomputes_history_and_invalidates_journals_atomically() {
    let f = seed(1);
    let conn = f.book.connection();
    let mut args = args("main");
    let plan = networks::plan(conn, "profile-1", &args).unwrap();
    if let Value::Dict(v) = &mut args {
        v.push(("plan_id".into(), member(&plan, "plan_id").clone()));
    }
    conn.execute("UPDATE wallets SET label='Changed' WHERE id='wallet-a'", [])
        .unwrap();
    assert_eq!(
        networks::bind(conn, "profile-1", &args, &f.sources)
            .unwrap_err()
            .code,
        "stale_context"
    );
    assert_eq!(
        text(&networks::resolve(conn, "profile-1").unwrap(), "state"),
        "unbound"
    );
    conn.execute("UPDATE profiles SET last_processed_at='old',last_processed_tx_count=10,ownership_review_counts_json='{}'",[]).unwrap();
    let binding = bound(&f, "main", None);
    assert_eq!(text(&binding, "environment"), "main");
    let facts=conn.query_row("SELECT last_processed_at,last_processed_tx_count,journal_input_version,ownership_review_counts_json FROM profiles",[],|r| Ok((r.get::<_,Option<String>>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,Option<String>>(3)?))).unwrap();
    assert_eq!(facts, (None, 0, 1, None));
    assert!(conn
        .execute("UPDATE book_network_bindings SET environment='test'", [])
        .is_err());
    let plan = networks::plan(conn, "profile-1", &args).unwrap();
    if let Value::Dict(v) = &mut args {
        v.retain(|(k, _)| k != &"plan_id".into());
        v.push(("plan_id".into(), member(&plan, "plan_id").clone()));
    }
    assert_eq!(
        networks::bind(conn, "profile-1", &args, &f.sources)
            .unwrap_err()
            .code,
        "book_network_review_required"
    );
}
#[test]
fn network_unknown_declaration_cannot_override_conflicts_or_other_book_ids() {
    let f = seed(0);
    let conn = f.book.connection();
    let before: String = conn
        .query_row("SELECT config_json FROM wallets LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let plan = networks::plan(conn, "profile-1", &dict([("environment", s("main"))])).unwrap();
    assert_eq!(member(&plan, "can_apply"), &Value::Bool(false));
    bound(&f, "main", None);
    assert_eq!(
        conn.query_row("SELECT config_json FROM wallets LIMIT 1", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        before
    );
    let f = seed(3);
    assert_eq!(
        member(
            &networks::plan(f.book.connection(), "profile-1", &args("main")).unwrap(),
            "can_apply"
        ),
        &Value::Bool(false)
    );
    assert_eq!(
        networks::require_accounting(f.book.connection(), "profile-1")
            .unwrap_err()
            .code,
        "book_network_review_required"
    );
}
#[test]
fn network_regtest_cache_requires_exact_instance_and_never_relabels_wallet() {
    let f = seed(0);
    let conn = f.book.connection();
    let binding = bound(&f, "regtest", Some("00000000-0000-0000-0000-000000000001"));
    let row = dict([("config_json", dict([("network", s("regtest"))]))]);
    assert!(networks::observation_matches_binding(&binding, &row, false));
    assert!(!networks::observation_matches_binding(&binding, &row, true));
    let wrong = dict([(
        "config_json",
        dict([
            ("network", s("regtest")),
            ("chain_instance_id", s("different")),
        ]),
    )]);
    assert!(!networks::observation_matches_binding(
        &binding, &wrong, false
    ));
    assert_eq!(
        networks::guard_observation(conn, "profile-1", &wrong, "import")
            .unwrap_err()
            .code,
        "book_network_mismatch"
    );
    let old = dict([("network", s("main"))]);
    let new = dict([("network", s("regtest"))]);
    assert!(networks::guard_wallet(conn, "profile-1", &new, Some(&old), "wallet").is_err());
}
#[test]
fn network_chain_domains_preserve_bitcoin_lightning_liquid_and_signet_rules() {
    let f = seed(0);
    let conn = f.book.connection();
    assert_eq!(
        networks::require_chain_domain(conn, "profile-1", "bitcoin", &s("main"), None, "analysis")
            .unwrap_err()
            .code,
        "book_network_unbound"
    );
    bound(&f, "main", None);
    let btc =
        networks::require_chain_domain(conn, "profile-1", "bitcoin", &s("main"), None, "analysis")
            .unwrap();
    let ln = networks::require_chain_domain(
        conn,
        "profile-1",
        "lightning",
        &s("mainnet"),
        None,
        "analysis",
    )
    .unwrap();
    let liquid = networks::require_chain_domain(
        conn,
        "profile-1",
        "liquid",
        &s("liquidv1"),
        None,
        "analysis",
    )
    .unwrap();
    assert_eq!(member(&btc, "domain_id"), member(&ln, "domain_id"));
    assert_ne!(member(&btc, "domain_id"), member(&liquid, "domain_id"));
    assert!(networks::require_chain_domain(
        conn,
        "profile-1",
        "bitcoin",
        &s("regtest"),
        None,
        "analysis"
    )
    .is_err());
    conn.execute(
        "UPDATE wallets SET config_json='{\"network\":\"regtest\"}' WHERE id='wallet-a'",
        [],
    )
    .unwrap();
    assert_eq!(
        networks::require_accounting(conn, "profile-1")
            .unwrap_err()
            .code,
        "book_network_review_required"
    );
    let f = seed(0);
    bound(&f, "signet", None);
    assert!(networks::require_chain_domain(
        f.book.connection(),
        "profile-1",
        "liquid",
        &s("liquidtestnet"),
        None,
        "analysis"
    )
    .is_err());
    let f = seed(0);
    bound(&f, "regtest", Some("00000000-0000-0000-0000-000000000001"));
    assert!(networks::require_chain_domain(
        f.book.connection(),
        "profile-1",
        "bitcoin",
        &s("regtest"),
        Some("another-instance"),
        "analysis"
    )
    .is_err());
}
#[test]
fn network_read_snapshot_preserves_live_cursor_and_caller_transactions() {
    let f = seed(0);
    let conn = f.book.connection();
    for fail in [false, true] {
        let mut stmt = conn.prepare("SELECT id FROM wallets ORDER BY id").unwrap();
        let mut cursor = stmt.query([]).unwrap();
        assert_eq!(
            cursor.next().unwrap().unwrap().get::<_, String>(0).unwrap(),
            "wallet-a"
        );
        let result = networks::read_snapshot(conn, || {
            conn.execute("UPDATE wallets SET label='discard' WHERE id='wallet-a'", [])
                .unwrap();
            if fail {
                Err(kassiber_envelope::AppError::new("test", "test"))
            } else {
                Ok(())
            }
        });
        assert_eq!(result.is_err(), fail);
        assert!(conn.is_autocommit());
        assert_eq!(
            cursor.next().unwrap().unwrap().get::<_, String>(0).unwrap(),
            "wallet-b"
        );
        assert_eq!(
            conn.query_row("SELECT label FROM wallets WHERE id='wallet-a'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "Cold"
        );
    }
    conn.execute_batch("BEGIN; UPDATE wallets SET label='caller' WHERE id='wallet-a'")
        .unwrap();
    networks::read_snapshot(conn, || networks::read_snapshot(conn, || Ok(()))).unwrap();
    assert!(!conn.is_autocommit());
    conn.execute_batch("ROLLBACK").unwrap();
}
#[test]
fn network_read_snapshot_is_stable_across_concurrent_commit() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("snapshot.sqlite3");
    let conn = kassiber_store::rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE observations(id); INSERT INTO observations VALUES(1)").unwrap();
    let writer = kassiber_store::rusqlite::Connection::open(&path).unwrap();
    let count = || {
        Ok(conn
            .query_row("SELECT count(*) FROM observations", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap())
    };
    networks::read_snapshot(&conn, || {
        assert_eq!(count()?, 1);
        writer
            .execute("INSERT INTO observations VALUES(2)", [])
            .unwrap();
        assert_eq!(networks::read_snapshot(&conn, count)?, 1);
        Ok(())
    })
    .unwrap();
    assert_eq!(count().unwrap(), 2);
}
#[test]
fn partition_closure_and_legacy_rows_block_before_files() {
    let f = seed(5);
    let conn = f.book.connection();
    let args = dict([
        ("environment", s("main")),
        ("wallet_ids", Value::List(vec![s("wallet-a")])),
        ("declared_wallet_ids", Value::List(vec![])),
    ]);
    let plan = partition::plan(conn, "profile-1", &args).unwrap();
    assert_eq!(member(&plan, "can_apply"), &Value::Bool(true));
    conn.execute_batch("CREATE TABLE gl_books(profile_id); INSERT INTO gl_books VALUES('other')")
        .unwrap();
    assert_eq!(
        member(
            &partition::plan(conn, "profile-1", &args).unwrap(),
            "can_apply"
        ),
        &Value::Bool(true)
    );
    conn.execute("INSERT INTO gl_books VALUES('profile-1')", [])
        .unwrap();
    let blocked = partition::plan(conn, "profile-1", &args).unwrap();
    assert_eq!(member(&blocked, "can_apply"), &Value::Bool(false));
    assert_ne!(member(&blocked, "plan_id"), member(&plan, "plan_id"));
    conn.execute_batch("DELETE FROM gl_books; UPDATE transactions SET raw_json='{\"related\":\"other\",\"network\":\"main\"}' WHERE id='main'").unwrap();
    // Raw provider IDs are evidence and do not create authored relationships.
    assert_eq!(
        member(
            &partition::plan(conn, "profile-1", &args).unwrap(),
            "can_apply"
        ),
        &Value::Bool(true)
    );
    conn.execute("INSERT INTO transaction_pairs(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,kind,created_at) VALUES('pair','ws-1','profile-1','main','other','manual','2026-01-01')",[]).unwrap();
    assert_eq!(
        member(
            &partition::plan(conn, "profile-1", &args).unwrap(),
            "can_apply"
        ),
        &Value::Bool(false)
    );
}
#[test]
fn partition_public_wallet_material_drops_credentials_and_private_keys() {
    for private in [
        "xprvSYNTHETIC",
        "ct(slip77(secret),public)",
        "slip77(secret)",
        &"a".repeat(64),
        &format!("K{}", "1".repeat(51)),
    ] {
        let input = dict([
            ("descriptor", s(private)),
            ("token", s("synthetic-secret")),
            ("network", s("main")),
            ("xpub", s("xpub-public")),
        ]);
        let output = partition::public_wallet_config(&input).unwrap();
        assert!(get(&output, "descriptor").is_none());
        assert!(get(&output, "token").is_none());
        assert_eq!(member(&output, "xpub"), &s("xpub-public"));
        for (key, kept) in [("tr(xpub-other/<0;1>/*)", true), (private, false)] {
            let more = Value::List(vec![dict([("descriptor", s(key))])]);
            let input = dict([("network", s("main")), ("more_keys", more.clone())]);
            let output = partition::public_wallet_config(&input).unwrap();
            assert_eq!(get(&output, "more_keys"), kept.then_some(&more));
        }
    }
}
#[test]
fn partition_export_preserves_ids_encryption_attachments_and_source() {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Read};
    for encrypted in [false, true] {
        let mut f = seed(5);
        if encrypted {
            let path = f._root.path().join("keyed");
            f.book = kassiber_store::Book::create(&path, Some("inner-project-password")).unwrap();
            let v = data();
            let Value::List(scenarios) = member(&v, "scenarios") else {
                panic!()
            };
            let Value::List(sql) = member(&scenarios[5], "seed") else {
                panic!()
            };
            f.book
                .connection()
                .execute_batch("PRAGMA foreign_keys=OFF; BEGIN")
                .unwrap();
            for sql in sql {
                f.book
                    .connection()
                    .execute_batch(&seed_statement(sql))
                    .unwrap();
            }
            f.book
                .connection()
                .execute_batch("COMMIT; PRAGMA foreign_keys=ON")
                .unwrap();
        }
        let conn = f.book.connection();
        conn.execute_batch("ALTER TABLE transaction_edit_events ADD COLUMN sync_signature TEXT; INSERT INTO transaction_edit_events(id,workspace_id,profile_id,transaction_id,source,changed_at,sync_signature) VALUES('edit-main','ws-1','profile-1','main','user','2026-01-01','old-device-signature')").unwrap();
        kassiber_store::optional::ensure(conn, kassiber_store::optional::BITCOIN_ACCOUNTS).unwrap();
        conn.execute_batch("INSERT INTO bitcoin_account_memberships(wallet_id,profile_id,group_id,label,binding,revision)
        SELECT id,profile_id,'g','Display group','binding','rev' FROM wallets WHERE profile_id='profile-1'").unwrap();
        kassiber_store::optional::ensure(conn, kassiber_store::optional::BITCOIN_SIGNERS).unwrap();
        kassiber_store::optional::ensure(conn, kassiber_store::optional::BITCOIN_CHECKS).unwrap();
        conn.execute_batch("INSERT INTO bitcoin_wallet_checks(profile_id,wallet_id,revision,history)
        SELECT profile_id,id,'v','{}' FROM wallets WHERE profile_id='profile-1';
        INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,names_json,recorded_at)
        SELECT profile_id,id,'policy','names','{}','2026' FROM wallets WHERE profile_id='profile-1'").unwrap();
        let attachments = f._root.path().join("attachments");
        fs::create_dir(&attachments).unwrap();
        fs::write(attachments.join("document"), b"synthetic attachment").unwrap();
        let hash: String = Sha256::digest(b"synthetic attachment")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        conn.execute("INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,stored_relpath,sha256,created_at) VALUES('attachment','ws-1','profile-1','main','file','document',?,'2026-01-01')",[hash]).unwrap();
        let mut args = dict([
            ("environment", s("main")),
            ("wallet_ids", Value::List(vec![s("wallet-a")])),
        ]);
        let plan = partition::plan(conn, "profile-1", &args).unwrap();
        if let Value::Dict(v) = &mut args {
            v.push(("plan_id".into(), member(&plan, "plan_id").clone()));
        }
        let destination = f._root.path().join("export.kassiber");
        let source = f
            ._root
            .path()
            .join(if encrypted { "keyed" } else { "data" });
        let options = || partition::Export {
            data_root: &source,
            attachments_root: &attachments,
            destination: &destination,
            recipient: None,
            backup_passphrase: Some("partition-test-password"),
            db_passphrase: encrypted.then_some("inner-project-password"),
        };
        fs::write(attachments.join("document"), b"changed").unwrap();
        assert_eq!(
            partition::export(conn, "profile-1", &args, options(), &f.sources)
                .unwrap_err()
                .code,
            "attachment_changed"
        );
        assert!(!destination.exists());
        fs::write(attachments.join("document"), b"synthetic attachment").unwrap();
        // The book's own tax calendar travels with it; another book's does not.
        let calendar = r#"{"tax_year_start":"07-01","timezone":"Australia/Sydney"}"#;
        conn.execute_batch(&format!(
            "INSERT INTO settings(key,value) VALUES('tax.calendar.profile.profile-1','{calendar}'),('tax.calendar.profile.elsewhere','{calendar}'),('tax.rate_age.profile.profile-1','60')"
        ))
        .unwrap();
        assert_eq!(
            partition::export(conn, "profile-1", &args, options(), &f.sources)
                .unwrap_err()
                .code,
            "stale_context"
        );
        let updated = partition::plan(conn, "profile-1", &args).unwrap();
        conn.execute(
            "UPDATE settings SET value='90' WHERE key='tax.rate_age.profile.profile-1'",
            [],
        )
        .unwrap();
        let latest = partition::plan(conn, "profile-1", &args).unwrap();
        assert_ne!(member(&updated, "plan_id"), member(&latest, "plan_id"));
        if let Value::Dict(v) = &mut args {
            v.retain(|(k, _)| k != &"plan_id".into());
            v.push(("plan_id".into(), member(&latest, "plan_id").clone()));
        }
        let before = conn.total_changes();
        partition::export(conn, "profile-1", &args, options(), &f.sources).unwrap();
        assert_eq!(conn.total_changes(), before);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM wallets", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            partition::export(conn, "profile-1", &args, options(), &f.sources)
                .unwrap_err()
                .code,
            "conflict"
        );
        let identity = age::scrypt::Identity::new("partition-test-password".to_owned().into());
        let decryptor = age::Decryptor::new(fs::File::open(&destination).unwrap()).unwrap();
        let mut reader = decryptor
            .decrypt(std::iter::once(&identity as &dyn age::Identity))
            .unwrap();
        let mut plaintext = Vec::new();
        reader.read_to_end(&mut plaintext).unwrap();
        let restored = f._root.path().join("restored");
        fs::create_dir(&restored).unwrap();
        tar::Archive::new(plaintext.as_slice())
            .unpack(&restored)
            .unwrap();
        assert_eq!(
            fs::read(restored.join("attachments/document")).unwrap(),
            b"synthetic attachment"
        );
        let target = kassiber_store::Book::open(
            &restored,
            kassiber_store::OpenOptions {
                passphrase: encrypted.then_some("inner-project-password"),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(target.encrypted(), encrypted);
        assert_eq!(
            target
                .connection()
                .query_row(
                    "SELECT group_concat(wallet_id) FROM bitcoin_account_memberships",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "wallet-a"
        );
        for table in ["bitcoin_signer_events", "bitcoin_wallet_checks"] {
            let sql = format!("SELECT group_concat(wallet_id) FROM {table}");
            let kept: String = target
                .connection()
                .query_row(&sql, [], |row| row.get(0))
                .unwrap();
            assert_eq!(kept, "wallet-a", "{table}");
        }
        let age: String = target
            .connection()
            .query_row(
                "SELECT value FROM settings WHERE key='tax.rate_age.profile.profile-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(age, "90");
        let calendars: Vec<(String, String)> = target
            .connection()
            .prepare("SELECT key,value FROM settings WHERE key LIKE 'tax.calendar.%'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            calendars,
            [("tax.calendar.profile.profile-1".into(), calendar.into())]
        );
        assert_eq!(
            target
                .connection()
                .query_row("SELECT id FROM transaction_edit_events", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "edit-main"
        );
        assert!(target
            .connection()
            .prepare("SELECT sync_signature FROM transaction_edit_events")
            .is_err());
        assert_ne!(target.instance_id(), f.book.instance_id());
        assert_eq!(
            target
                .connection()
                .query_row("SELECT id FROM transactions", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "main"
        );
        assert_eq!(
            target
                .connection()
                .query_row("SELECT id FROM wallets", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "wallet-a"
        );
        assert_eq!(
            target
                .connection()
                .query_row("SELECT count(*) FROM backends", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            text(
                &networks::resolve(target.connection(), "profile-1").unwrap(),
                "environment"
            ),
            "main"
        );
        assert!(!target
            .connection()
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
    }
}

/// Bank-statement evidence is not split by network: a partition of a book
/// holding statements is refused by name, never exported without them.
#[test]
fn partition_refuses_a_book_with_bank_statements() {
    let f = seed(5);
    let conn = f.book.connection();
    let args = dict([
        ("environment", s("main")),
        ("wallet_ids", Value::List(vec![s("wallet-a")])),
    ]);
    assert!(
        partition::plan(conn, "profile-1", &args).is_ok(),
        "empty bank tables do not block"
    );
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    kassiber_store::optional::ensure_bank_statement_schema(conn).unwrap();
    conn.execute_batch("COMMIT").unwrap();
    conn.execute_batch("INSERT INTO external_documents(id,workspace_id,profile_id,document_type,label,created_at,updated_at) VALUES('doc','ws-1','profile-1','statement','Statement','2026','2026'); INSERT INTO bank_statement_imports(id,workspace_id,profile_id,document_id,source_format,file_sha256,file_key,account_keys,imported_at) VALUES('imp','ws-1','profile-1','doc','csv','a','k','a','2026');").unwrap();
    let error = partition::plan(conn, "profile-1", &args).unwrap_err();
    assert_eq!(
        get(error.details.as_ref().unwrap(), "reason"),
        Some(&s("bank_statements_partition"))
    );
}

#[test]
fn partition_refuses_a_book_that_holds_bisq_trades() {
    let f = seed(5);
    let conn = f.book.connection();
    let args = dict([
        ("environment", s("main")),
        ("wallet_ids", Value::List(vec![s("wallet-a")])),
    ]);
    kassiber_store::optional::ensure(conn, kassiber_store::optional::PROVIDER_TRADE_HOLDS).unwrap();
    partition::plan(conn, "profile-1", &args).unwrap();
    conn.execute(
        "INSERT INTO provider_trade_holds(id,workspace_id,profile_id,provider,trade_id,trade_status,reason,state,created_at,updated_at) VALUES('hold-1','ws-1','profile-1','bisq','trade-1','Mediated','not_completed','held','2026-01-01','2026-01-01')",
        [],
    )
    .unwrap();
    let refused = partition::plan(conn, "profile-1", &args).unwrap_err();
    assert!(
        refused.message.contains("holds Bisq trades"),
        "{}",
        refused.message
    );
    // A cleared hold refuses too, with or without the completed trade's
    // legs: the partition would not carry the hold, so rolling the
    // completing import back there could not reopen it.
    conn.execute("UPDATE provider_trade_holds SET state='cleared'", [])
        .unwrap();
    let refused = partition::plan(conn, "profile-1", &args).unwrap_err();
    assert!(refused.message.contains("holds Bisq trades"));
    conn.execute(
        "UPDATE transactions SET external_id='bisq:trade-1:trade' WHERE id=(SELECT min(id) FROM transactions WHERE profile_id='profile-1')",
        [],
    )
    .unwrap();
    let refused = partition::plan(conn, "profile-1", &args).unwrap_err();
    assert!(refused.message.contains("holds Bisq trades"));
}
#[test]
fn partition_refuses_a_book_that_holds_merchant_invoices() {
    let f = seed(5);
    let conn = f.book.connection();
    let args = dict([
        ("environment", s("main")),
        ("wallet_ids", Value::List(vec![s("wallet-a")])),
    ]);
    kassiber_store::optional::ensure(conn, kassiber_store::optional::MERCHANT_EVIDENCE).unwrap();
    partition::plan(conn, "profile-1", &args).unwrap();
    conn.execute(
        "INSERT INTO merchant_evidence_records(id,workspace_id,profile_id,wallet_id,source,record_type,external_id,status,occurred_at,tip_msat,received_msat,pending_msat,created_at,updated_at) VALUES('m-1','ws-1','profile-1','wallet-a','coinos','invoice','inv-1','open','2026-01-01T00:00:00Z',0,0,0,'2026','2026')",
        [],
    )
    .unwrap();
    let refused = partition::plan(conn, "profile-1", &args).unwrap_err();
    assert!(
        refused.message.contains("holds merchant invoices"),
        "{}",
        refused.message
    );
}
fn table_sql(f: &Fixture) -> String {
    f.book
        .connection()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='book_network_bindings'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}
fn domain(f: &Fixture, chain: &str, network: &str) -> kassiber_setup::Result<Value> {
    networks::require_chain_domain(
        f.book.connection(),
        "profile-1",
        chain,
        &s(network),
        None,
        "sync",
    )
}
/// Testnet4 is its own environment: binding to it allows only testnet4, and
/// the book is the first to get the wider bindings table. Testnet3 (`test`,
/// also spelled `testnet`) is refused in it, and Liquid has no domain there.
#[test]
fn testnet4_binding_is_its_own_environment_and_refuses_testnet3() {
    let f = seed(0);
    let narrow = table_sql(&f);
    assert!(!kassiber_store::network_bindings::testnet4_allowed(f.book.connection()).unwrap());
    let binding = bound(&f, "testnet4", None);
    assert_eq!(text(&binding, "environment"), "testnet4");
    let Value::List(domains) = member(&binding, "domains") else {
        panic!()
    };
    assert_eq!(domains.len(), 1);
    assert_eq!(text(&domains[0], "chain"), "bitcoin");
    assert_eq!(text(&domains[0], "network"), "testnet4");
    assert_eq!(table_sql(&f), kassiber_store::network_bindings::wide_sql());
    assert_ne!(table_sql(&f), narrow);
    domain(&f, "bitcoin", "testnet4").unwrap();
    domain(&f, "lightning", "testnet4").unwrap();
    for testnet3 in ["test", "testnet"] {
        assert_eq!(
            domain(&f, "bitcoin", testnet3).unwrap_err().code,
            "book_network_mismatch"
        );
    }
    assert!(domain(&f, "liquid", "liquidtestnet").is_err());
    assert!(domain(&f, "liquid", "testnet4").is_err());
    let testnet3 = dict([("config_json", dict([("network", s("test"))]))]);
    let testnet4 = dict([("config_json", dict([("network", s("testnet4"))]))]);
    assert!(networks::observation_matches_binding(
        &binding, &testnet4, false
    ));
    assert!(!networks::observation_matches_binding(
        &binding, &testnet3, false
    ));
    assert_eq!(
        networks::guard_observation(f.book.connection(), "profile-1", &testnet3, "sync")
            .unwrap_err()
            .code,
        "book_network_mismatch"
    );
    networks::guard_observation(f.book.connection(), "profile-1", &testnet4, "sync").unwrap();
    // The wider table passes this build's structural gate on reopen.
    let path = f._root.path().join("data");
    drop(f.book);
    let book = kassiber_store::Book::open(&path, Default::default()).unwrap();
    assert!(kassiber_store::network_bindings::testnet4_allowed(book.connection()).unwrap());
}
/// A testnet3 book keeps the manifest's table and its own domains: binding to
/// `test` never widens the table, and testnet4 is refused in it.
#[test]
fn testnet3_binding_keeps_the_layout_and_refuses_testnet4() {
    for environment in ["test", "main"] {
        let f = seed(0);
        let before = table_sql(&f);
        let binding = bound(&f, environment, None);
        assert_eq!(text(&binding, "environment"), environment);
        assert_eq!(table_sql(&f), before);
        assert!(!kassiber_store::network_bindings::testnet4_allowed(f.book.connection()).unwrap());
        assert_eq!(
            domain(&f, "bitcoin", "testnet4").unwrap_err().code,
            "book_network_mismatch"
        );
    }
    let f = seed(0);
    bound(&f, "test", None);
    domain(&f, "bitcoin", "test").unwrap();
    domain(&f, "bitcoin", "testnet").unwrap();
    domain(&f, "liquid", "liquidtestnet").unwrap();
}
/// A wallet's own network evidence keeps the two testnets apart: a testnet4
/// wallet blocks a testnet3 binding and the other way round.
#[test]
fn testnet3_and_testnet4_wallets_block_each_others_binding() {
    for (wallet, other) in [("testnet4", "test"), ("test", "testnet4")] {
        let f = seed(0);
        let conn = f.book.connection();
        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id='wallet-a'",
            [format!("{{\"network\":\"{wallet}\"}}")],
        )
        .unwrap();
        let plan = networks::plan(conn, "profile-1", &args(other)).unwrap();
        assert_eq!(member(&plan, "can_apply"), &Value::Bool(false), "{wallet}");
        let Value::List(blockers) = member(&plan, "blockers") else {
            panic!()
        };
        assert!(
            blockers
                .iter()
                .any(|b| text(b, "code") == "different_environment"),
            "{wallet} in {other}: {}",
            canonical(&plan)
        );
        let fine = networks::plan(conn, "profile-1", &args(wallet)).unwrap();
        assert_eq!(member(&fine, "can_apply"), &Value::Bool(true), "{wallet}");
    }
}
/// Testnet4 is Bitcoin only: a Liquid row claiming testnet4 is contradictory
/// evidence for inventory and imports, never a testnet4 wallet.
#[test]
fn liquid_rows_on_testnet4_are_contradictory() {
    let row = |raw: &str, asset: &str| {
        dict([
            ("raw_json", s(raw)),
            ("asset", s(asset)),
            ("config_json", s("{}")),
        ])
    };
    let (_, _, valid) = networks::evidence(&row(
        r#"{"chain": "liquid", "network": "testnet4"}"#,
        "LBTC",
    ));
    assert!(!valid);
    let (_, _, valid) = networks::evidence(&row(r#"{"network": "testnet4"}"#, "LBTC"));
    assert!(!valid);
    let (environment, _, valid) = networks::evidence(&row(
        r#"{"chain": "bitcoin", "network": "testnet4"}"#,
        "BTC",
    ));
    assert!(valid);
    assert_eq!(environment.as_deref(), Some("testnet4"));
}

#[test]
fn shared_answer_history_survives_reset_and_blocks_partition_until_wiped() {
    let f = Fixture::seed();
    let conn = f.book.connection();
    let pid: String = conn
        .query_row("SELECT id FROM profiles", [], |row| row.get(0))
        .unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    kassiber_store::optional::ensure(conn, kassiber_store::optional::SHARED_ANSWERS).unwrap();
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        SELECT 'wallet-a',workspace_id,id,'Wallet A','address','{\"network\":\"main\",\"chain\":\"bitcoin\"}','2026' FROM profiles;
        INSERT INTO shared_transaction_answers(id,workspace_id,profile_id,txid,revision,action,own_inputs_json,residual_msat,classification,created_at)
        SELECT 'answer',workspace_id,id,lower(hex(zeroblob(32))),1,'answer','[\"own:0\"]',300000,'network_fee','2026' FROM profiles;
        INSERT INTO shared_transaction_answers(id,workspace_id,profile_id,txid,revision,action,created_at)
        SELECT 'undo',workspace_id,id,lower(hex(zeroblob(32))),2,'undo','2026' FROM profiles;
        COMMIT;").unwrap();
    let reset = |wipe| {
        let args = dict([("wipe_everything", Value::Bool(wipe))]);
        kassiber_setup::profile_reset::execute(
            conn,
            &args,
            &f._root.path().join("attachments"),
            &f.sources,
        )
        .unwrap()
    };
    let plan = || {
        let args = dict([
            ("environment", s("main")),
            ("wallet_ids", Value::List(vec![s("wallet-a")])),
            ("declared_wallet_ids", Value::List(vec![])),
        ]);
        partition::plan(conn, &pid, &args)
    };
    let retained = |result: &Value| {
        member(
            member(member(result, "decisions"), "kept_in_place"),
            "shared_transaction_answers",
        )
        .clone()
    };
    assert_eq!(retained(&reset(false)), Value::Int(0.into()));
    assert!(plan().unwrap_err().message.contains("shared transactions"));
    conn.execute_batch("INSERT INTO shared_transaction_answers(id,workspace_id,profile_id,txid,revision,action,own_inputs_json,residual_msat,classification,created_at)
        SELECT 'again',workspace_id,id,lower(hex(zeroblob(32))),3,'answer','[\"own:0\"]',300000,'network_fee','2026' FROM profiles;").unwrap();
    assert_eq!(retained(&reset(false)), Value::Int(1.into()));
    let result = reset(true);
    assert_eq!(
        member(member(&result, "removed"), "shared_transaction_answers"),
        &Value::Int(3.into())
    );
    assert!(plan().is_ok());
}
