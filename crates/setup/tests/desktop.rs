mod support;
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::{dumps, Options, Value};
use kassiber_setup::{profile_reset, sensitive};
use kassiber_store::rusqlite::types::ValueRef;
use support::*;

fn canonical(value: &Value) -> String {
    dumps(
        value,
        &Options {
            sort_keys: true,
            ..Default::default()
        },
    )
    .unwrap()
}
#[test]
fn frozen_python_desktop_responses_and_database_states() {
    let fixture = kassiber_pytext::loads(include_str!("../fixtures/python_desktop.json")).unwrap();
    let Value::List(records) = get(&fixture, "records").unwrap() else {
        panic!()
    };
    let f = Fixture::new();
    for (index, record) in records.iter().enumerate() {
        let sql = text(record, "sql");
        if !sql.is_empty() {
            f.book.connection().execute_batch(&sql).unwrap();
        }
        let kind = text(record, "kind");
        let args = get(record, "args").unwrap();
        let result = if kind == "ui.profiles.reset_data" {
            profile_reset::execute(
                f.book.connection(),
                args,
                &f._root.path().join("attachments"),
                &f.sources,
            )
        } else {
            kassiber_setup::execute(f.book.connection(), &kind, args, &f.sources)
        };
        let outcome = match result {
            Ok(v) => dict([("ok", v)]),
            Err(e) => dict([(
                "error",
                dict([
                    ("code", s(e.code)),
                    ("message", s(e.message)),
                    ("hint", e.hint.map_or(Value::Null, s)),
                    ("details", e.details.unwrap_or(Value::Null)),
                    ("retryable", Value::Bool(e.retryable)),
                ]),
            )]),
        };
        let expected = if let Some(v) = get(record, "ok") {
            dict([("ok", v.clone())])
        } else {
            dict([("error", get(record, "error").unwrap().clone())])
        };
        assert_eq!(
            canonical(&legacy_profile_projection(&outcome)),
            canonical(&expected),
            "{index} {kind}"
        );
        let Value::Dict(tables) = get(record, "state").unwrap() else {
            panic!()
        };
        for (table, expected) in tables {
            let kassiber_pyjson::Key::Str(table) = table else {
                panic!()
            };
            let table = table.as_str().unwrap();
            let sql = if table == "context" {
                "SELECT * FROM settings WHERE key IN ('context_workspace','context_profile') ORDER BY key".into()
            } else {
                format!("SELECT * FROM {table} ORDER BY rowid")
            };
            let mut stmt = f.book.connection().prepare(&sql).unwrap();
            let values = stmt
                .query_map([], |r| {
                    Ok(dict(r.as_ref().column_names().iter().enumerate().map(
                        |(i, k)| {
                            (
                                *k,
                                match r.get_ref(i).unwrap() {
                                    ValueRef::Null => Value::Null,
                                    ValueRef::Integer(n) => Value::Int(n.into()),
                                    ValueRef::Real(n) => Value::Float(n),
                                    ValueRef::Text(t) => s(std::str::from_utf8(t).unwrap()),
                                    _ => panic!(),
                                },
                            )
                        },
                    )))
                })
                .unwrap()
                .collect::<std::result::Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(
                canonical(&legacy_profile_projection(&Value::List(values))),
                canonical(expected),
                "state {index} {kind} {table}"
            );
        }
    }
}

#[test]
fn sensitive_selection_requires_exact_current_names_and_boolean_rate_scope() {
    let context = dict([("workspace_label", s("Main")), ("profile_label", s("Book"))]);
    for (kind, confirm, key, name) in [
        ("ui.workspace.delete", "DELETE", "confirm_workspace", "Main"),
        ("ui.profiles.reset_data", "RESET", "confirm_profile", "Book"),
    ] {
        for args in [
            dict::<&str>([]),
            dict([("confirm", s(confirm)), (key, s(name.to_lowercase()))]),
            dict([("confirm", s(confirm)), (key, Value::Int(1.into()))]),
        ] {
            assert!(sensitive::prepare(kind, &args, &context).is_err());
        }
        let args = dict([("confirm", s(confirm)), (key, s(name))]);
        assert_eq!(
            sensitive::prepare(kind, &args, &context).unwrap().ack_value,
            "DELETE LOCAL DATA"
        );
    }
    for flag in [s("false"), Value::Int(1.into()), Value::List(vec![])] {
        let args = dict([
            ("confirm", s("RESET")),
            ("confirm_profile", s("Book")),
            ("clear_shared_rates", flag.clone()),
        ]);
        assert!(sensitive::prepare("ui.profiles.reset_data", &args, &context).is_err());
        let args = dict([
            ("confirm", s("RESET")),
            ("confirm_profile", s("Book")),
            ("wipe_everything", flag.clone()),
        ]);
        let Err(error) = sensitive::prepare("ui.profiles.reset_data", &args, &context) else {
            panic!("a non-boolean wipe flag must be refused")
        };
        assert_eq!(error.message, "Wipe-everything flag must be a boolean.");
    }
    for flag in [Value::Bool(true), Value::Null] {
        let args = dict([
            ("confirm", s("RESET")),
            ("confirm_profile", s("Book")),
            ("wipe_everything", flag),
        ]);
        assert!(sensitive::prepare("ui.profiles.reset_data", &args, &context).is_ok());
    }
    for args in [
        dict::<&str>([]),
        dict([("name", Value::Int(1.into())), ("backend", s("private"))]),
    ] {
        assert!(sensitive::prepare("backends.reveal_token", &args, &context).is_err());
    }
    let a = sensitive::prepare(
        "backends.reveal_token",
        &dict([("name", s("one")), ("backend", s("two"))]),
        &context,
    )
    .unwrap();
    assert!(a.label.ends_with("'one'"));
    assert_eq!(a.ack_value, "COPY LOCAL SECRET");
}

#[test]
fn archived_ledger_blocks_only_its_profile_and_unscoped_rows_block_all() {
    let f = Fixture::seed();
    let pid = text(&f.profile(), "id");
    f.book
        .connection()
        .execute_batch(
            "CREATE TABLE gl_archive(profile_id TEXT); INSERT INTO gl_archive VALUES('other');",
        )
        .unwrap();
    sensitive::require_no_legacy(
        f.book.connection(),
        std::slice::from_ref(&pid),
        "resetting its data",
    )
    .unwrap();
    f.book
        .connection()
        .execute("INSERT INTO gl_archive VALUES(?)", [&pid])
        .unwrap();
    assert_eq!(
        sensitive::require_no_legacy(
            f.book.connection(),
            std::slice::from_ref(&pid),
            "resetting its data"
        )
        .unwrap_err()
        .code,
        "legacy_ledger_present"
    );
    f.book.connection().execute_batch("DELETE FROM gl_archive;CREATE TABLE gl_global(value TEXT);INSERT INTO gl_global VALUES('retained');").unwrap();
    assert!(
        sensitive::require_no_legacy(f.book.connection(), &[pid], "deleting this books set")
            .is_err()
    );
}

#[test]
fn profile_reset_keeps_other_books_and_confines_attachment_cleanup() {
    let f = Fixture::seed();
    let p = f.profile();
    let pid = text(&p, "id");
    let wid = text(&p, "workspace_id");
    let other = f.run("profiles.create", dict([("label", s("Other"))]));
    let oid = text(&other, "id");
    f.run(
        "ui.profiles.switch",
        dict([("profile_id", s(pid.as_str()))]),
    );
    let attachments = f._root.path().join("attachments");
    std::fs::create_dir_all(attachments.join("managed")).unwrap();
    std::fs::write(attachments.join("managed/receipt"), "synthetic").unwrap();
    let outside = f._root.path().join("outside");
    std::fs::write(&outside, "preserved").unwrap();
    for (id, profile, path) in [
        ("owned", &pid, "managed/receipt"),
        ("other", &oid, "other/receipt"),
        ("escape", &pid, "../outside"),
    ] {
        f.book.connection().execute("INSERT INTO attachments(id,workspace_id,profile_id,attachment_type,stored_relpath,created_at) VALUES(?,?,?,'file',?,'t')",[id,&wid,profile,path]).unwrap();
    }
    for profile in [&pid, &oid] {
        f.book
            .connection()
            .execute(
                "INSERT INTO settings(key,value) VALUES(?,'[]')",
                [format!("tax.variants.profile.{profile}")],
            )
            .unwrap();
    }
    let has_variant = |profile: &str| {
        f.book
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?)",
                [format!("tax.variants.profile.{profile}")],
                |r| r.get::<_, bool>(0),
            )
            .unwrap()
    };
    // "Reset book data" keeps the book's documents and their files.
    let kept = profile_reset::execute(
        f.book.connection(),
        &dict::<&str>([]),
        &attachments,
        &f.sources,
    )
    .unwrap();
    assert_eq!(
        get(get(&kept, "removed").unwrap(), "attachment_files"),
        Some(&Value::Int(0.into()))
    );
    assert!(attachments.join("managed/receipt").exists());
    assert!(has_variant(&pid));
    // Only the wipe-everything reset deletes them.
    let result = profile_reset::execute(
        f.book.connection(),
        &dict([("wipe_everything", Value::Bool(true))]),
        &attachments,
        &f.sources,
    )
    .unwrap();
    assert_eq!(
        get(get(&result, "removed").unwrap(), "attachment_files"),
        Some(&Value::Int(1.into()))
    );
    assert!(!has_variant(&pid));
    assert!(has_variant(&oid));
    assert!(!attachments.join("managed").exists());
    assert!(outside.exists());
    assert_eq!(
        f.book
            .connection()
            .query_row("SELECT profile_id FROM attachments", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        oid
    );
    assert_eq!(
        f.book
            .connection()
            .query_row(
                "SELECT count(*) FROM accounts WHERE profile_id=?",
                [&pid],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}

/// Reset book data clears what would stop a full re-import: every wallet
/// source's checkpoint (keeping its user flags) and each wallet's last sync
/// time. Other books, market-rate state and unreadable configs stay as they are.
#[test]
fn profile_reset_clears_wallet_sync_checkpoints_and_times() {
    let f = Fixture::seed();
    let p = f.profile();
    let pid = text(&p, "id");
    let wid = text(&p, "workspace_id");
    let conn = f.book.connection();
    for (id, config) in [
        (
            "live",
            r#"{"addresses": ["bc1qlive"], "last_synced_at": "2026-01-02T00:00:00Z"}"#,
        ),
        (
            "old",
            r#"{"deprecated": true, "last_synced_at": "2026-01-02T00:00:00Z", "z": 1}"#,
        ),
        ("odd", "not json"),
    ] {
        conn.execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES(?,?,?,?,'address',?,'t')", [id, &wid, &pid, id, config]).unwrap();
    }
    for (key, kind, paused, blocking) in [
        ("onchain_wallet:live", "onchain_wallet", 1, 0),
        ("btcpay_wallet:live", "btcpay_wallet", 0, 1),
        ("btcpay_provenance:live", "btcpay_provenance", 0, 0),
        ("market_rates:BTC-EUR", "market_rates", 0, 0),
    ] {
        conn.execute("INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,status,state,paused,blocking_reports,retry_count,last_success_at,last_error_code,checkpoint_json,progress_json,updated_at) VALUES(?,?,?,?,'fresh','fresh',?,?,2,'s','e','{\"c\":1}','{\"p\":1}','u')", kassiber_store::rusqlite::params![pid, key, kind, key, paused, blocking]).unwrap();
    }
    let result = profile_reset::execute(
        conn,
        &dict::<&str>([]),
        &f._root.path().join("attachments"),
        &f.sources,
    )
    .unwrap();
    let removed = get(&result, "removed").unwrap();
    assert_eq!(
        get(removed, "sync_checkpoints"),
        Some(&Value::Int(3.into()))
    );
    assert_eq!(
        get(removed, "wallet_sync_times"),
        Some(&Value::Int(2.into()))
    );
    type SourceState = (
        String,
        String,
        String,
        String,
        i64,
        String,
        Option<String>,
        String,
    );
    let states: Vec<SourceState> = conn
        .prepare("SELECT source_key,status,coalesce(stale_reason,''),checkpoint_json,retry_count,coalesce(last_success_at,''),last_error_code,progress_json FROM freshness_source_states ORDER BY source_key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let cleared = |key: &str, status: &str| {
        (
            key.to_owned(),
            status.to_owned(),
            "book_data_reset".to_owned(),
            "{}".to_owned(),
            2,
            "s".to_owned(),
            None,
            "{}".to_owned(),
        )
    };
    assert_eq!(
        states,
        vec![
            cleared("btcpay_provenance:live", "partially_stale"),
            cleared("btcpay_wallet:live", "blocking_reports"),
            (
                "market_rates:BTC-EUR".into(),
                "fresh".into(),
                String::new(),
                "{\"c\":1}".into(),
                2,
                "s".into(),
                Some("e".into()),
                "{\"p\":1}".into()
            ),
            cleared("onchain_wallet:live", "paused"),
        ]
    );
    let configs: Vec<(String, String)> = conn
        .prepare("SELECT id,config_json FROM wallets WHERE id IN ('live','old','odd') ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        configs,
        vec![
            ("live".into(), r#"{"addresses": ["bc1qlive"]}"#.into()),
            ("odd".into(), "not json".into()),
            ("old".into(), r#"{"deprecated": true, "z": 1}"#.into()),
        ]
    );
}

#[test]
fn profile_display_uses_the_stored_method_for_each_country() {
    use kassiber_setup::profile_snapshot::{policy_method, tax_policy_label};
    for (country, method, expected) in [
        ("at", "FIFO", "Austria - FIFO - EUR"),
        ("at", "MOVING_AVERAGE_AT", "Austria - ATM - EUR"),
        (
            "generic",
            "HIFO",
            "Generic - HIFO - EUR - 730 day long-term",
        ),
    ] {
        let p = dict([
            ("tax_country", s(country)),
            ("gains_algorithm", s(method)),
            ("fiat_currency", s("EUR")),
            ("tax_long_term_days", Value::Int(730.into())),
        ]);
        assert_eq!(tax_policy_label(&p), expected);
        assert_eq!(policy_method(&p), method.to_lowercase());
    }
}

/// Second review, finding 1: "Reset book data" removes every row an import
/// run read, so it clears every run's file range; the runs and their file
/// identity stay.
#[test]
fn profile_reset_clears_import_run_ranges() {
    let f = Fixture::seed();
    let p = f.profile();
    let pid = text(&p, "id");
    let wid = text(&p, "workspace_id");
    f.book
        .connection()
        .execute(
            "INSERT INTO import_batches(id,workspace_id,profile_id,source_format,imported_at,first_row_at,last_row_at,rows_read,file_sha256,file_size) \
             VALUES('run',?,?,'csv','2025-04-01T00:00:00Z','2025-01-01T00:00:00Z','2025-12-31T00:00:00Z',2,'aa',10)",
            [&wid, &pid],
        )
        .unwrap();
    let attachments = f._root.path().join("attachments");
    profile_reset::execute(
        f.book.connection(),
        &dict::<&str>([]),
        &attachments,
        &f.sources,
    )
    .unwrap();
    let after: (Option<String>, Option<String>, Option<i64>, Option<String>) = f
        .book
        .connection()
        .query_row(
            "SELECT first_row_at,last_row_at,rows_read,file_sha256 FROM import_batches WHERE id='run'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(after, (None, None, None, Some("aa".into())));
}

#[test]
fn signer_history_survives_reset_but_is_removed_by_wipe() {
    let f = Fixture::seed();
    let conn = f.book.connection();
    let tx = kassiber_store::write_transaction(conn).unwrap();
    kassiber_store::optional::ensure(&tx, kassiber_store::optional::BITCOIN_ACCOUNTS).unwrap();
    kassiber_store::optional::ensure(&tx, kassiber_store::optional::BITCOIN_SIGNERS).unwrap();
    kassiber_store::optional::ensure(&tx, kassiber_store::optional::BITCOIN_CHECKS).unwrap();
    kassiber_store::optional::ensure(&tx, kassiber_store::optional::BITCOIN_PROPOSALS).unwrap();
    kassiber_store::optional::ensure(&tx, kassiber_store::optional::BITCOIN_WORKSPACE).unwrap();
    tx.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        SELECT 'vault',workspace_id,id,'Vault','descriptor','{}','2026' FROM profiles LIMIT 1;
        INSERT INTO bitcoin_account_memberships(wallet_id,profile_id,group_id,label,binding,revision)
        SELECT id,profile_id,'g','Test','binding','v' FROM wallets WHERE id='vault';
        INSERT INTO bitcoin_wallet_checks(profile_id,wallet_id,revision,history)
        SELECT profile_id,id,'v','{}' FROM wallets WHERE id='vault';
        INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,names_json,recorded_at)
        SELECT profile_id,id,'policy','names','{}','2026' FROM wallets WHERE id='vault';
        INSERT INTO bitcoin_pending(wallet_id,profile_id,review_id,revision,proposal,progress)
        SELECT id,profile_id,'r2','v2','{}','{}' FROM wallets WHERE id='vault';
        INSERT INTO bitcoin_workspace_events(wallet_id,profile_id,revision,kind,subject,detail)
        SELECT id,profile_id,1,'collection','reserve','{\"locked\":false,\"color\":1}' FROM wallets WHERE id='vault';
        INSERT INTO bitcoin_proposals(wallet_id,profile_id,review_id,revision,proposal,progress)
        SELECT id,profile_id,'r','v','{}','{}' FROM wallets WHERE id='vault';",
    )
    .unwrap();
    tx.commit().unwrap();
    for wipe in [false, true] {
        kassiber_setup::profile_reset::execute(
            conn,
            &dict([("wipe_everything", Value::Bool(wipe))]),
            &f._root.path().join("attachments"),
            &f.sources,
        )
        .unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM bitcoin_account_memberships",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            i64::from(!wipe)
        );
        for table in [
            "bitcoin_pending",
            "bitcoin_workspace_events",
            "bitcoin_wallet_checks",
        ] {
            assert_eq!(
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                i64::from(!wipe)
            );
        }
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM bitcoin_proposals", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            i64::from(!wipe)
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM bitcoin_signer_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            i64::from(!wipe)
        );
    }
}
