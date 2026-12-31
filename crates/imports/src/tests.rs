use super::*;
use kassiber_envelope::get;

fn digest(plan: &Value) -> String {
    kassiber_envelope::py_str(get(plan, "plan_digest").unwrap())
}

#[test]
fn rollback_binds_restored_originals_and_only_removes_the_last_copy() {
    let conn = fixture(1);
    let old = digest(&plan(&conn, "p", "b").unwrap());
    kassiber_store::optional::ensure(&conn, kassiber_store::optional::IMPORT_EVIDENCE).unwrap();
    conn.execute_batch(
        "INSERT INTO import_originals VALUES ('p','a',x'01'),('p','unused',x'02');
        INSERT INTO import_sources VALUES ('p','b','a','private.csv')",
    )
    .unwrap();
    assert_eq!(
        rollback(&conn, "p", "b", &old).unwrap_err().code,
        "rollback_plan_stale"
    );
    let only = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(&only, "import_originals_removed"),
        Some(&Value::from(1))
    );
    assert!(!format!("{only:?}").contains("private.csv"));
    conn.execute_batch("INSERT INTO import_sources VALUES ('p','c','a','second.csv')")
        .unwrap();
    assert_eq!(
        rollback(&conn, "p", "b", &digest(&only)).unwrap_err().code,
        "rollback_plan_stale"
    );
    let shared = plan(&conn, "p", "b").unwrap();
    assert!(get(&shared, "import_originals_removed").is_none());
    rollback(&conn, "p", "b", &digest(&shared)).unwrap();
    assert_eq!(count(&conn, "import_originals"), 2);
    let last = plan(&conn, "p", "c").unwrap();
    let receipt = rollback(&conn, "p", "c", &digest(&last)).unwrap();
    assert_eq!(
        get(&receipt, "import_originals_removed"),
        Some(&Value::from(1))
    );
    assert_eq!(count(&conn, "import_originals"), 1);
    let remaining: String = conn
        .query_row("SELECT sha256 FROM import_originals", [], |r| r.get(0))
        .unwrap();
    assert_eq!(remaining, "unused");
}

#[test]
fn rollback_refuses_new_and_replaced_attachments_and_stale_inputs() {
    let conn = fixture(2);
    for edit in [
        "UPDATE pair_attachments SET filename='changed.pdf'",
        "INSERT INTO pair_attachments SELECT id,'new.pdf' FROM transaction_pairs",
        "UPDATE transactions SET raw_json='{}' WHERE id='tx-0'",
        "UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p'",
    ] {
        let reviewed = plan(&conn, "p", "b").unwrap();
        conn.execute_batch(edit).unwrap();
        let err = rollback(&conn, "p", "b", &digest(&reviewed)).unwrap_err();
        assert_eq!(err.code, "rollback_plan_stale", "{edit}");
        assert_eq!(count(&conn, "transactions"), 4);
        assert_eq!(count(&conn, "import_batches"), 2);
        assert!(conn.is_autocommit());
    }
    assert_eq!(count(&conn, "pair_attachments"), 2);
}

// Rust replacements for tests/test_import_batches.py::RollbackScaleTests and
// core.import_batches.demo. CLI subprocess cases remain hybrid boundary tests.
fn fixture(rows: usize) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON;
        CREATE TABLE profiles(id TEXT PRIMARY KEY,last_processed_at TEXT,last_processed_tx_count INTEGER,journal_input_version INTEGER,ownership_review_counts_json TEXT);
        INSERT INTO profiles VALUES('p','fresh',12,7,'{}'),('q','fresh',1,20,'{}');
        CREATE TABLE accounts(id TEXT PRIMARY KEY,code TEXT);
        CREATE TABLE wallets(id TEXT PRIMARY KEY,profile_id TEXT,account_id TEXT,label TEXT);
        INSERT INTO wallets VALUES('w','p',NULL,'Source'),('v','p',NULL,'Other');
        CREATE TABLE transactions(id TEXT PRIMARY KEY,profile_id TEXT,wallet_id TEXT REFERENCES wallets(id) ON DELETE CASCADE);
        CREATE TABLE import_batches(id TEXT PRIMARY KEY,profile_id TEXT,wallet_id TEXT REFERENCES wallets(id) ON DELETE CASCADE,source_format TEXT,source_filename TEXT,column_map_json TEXT,imported_at TEXT,rows_inserted INTEGER,rows_updated INTEGER,rows_skipped INTEGER,first_row_at TEXT,last_row_at TEXT,rows_read INTEGER,file_sha256 TEXT,file_size INTEGER);
        CREATE TABLE import_batch_transactions(batch_id TEXT REFERENCES import_batches(id) ON DELETE CASCADE,transaction_id TEXT REFERENCES transactions(id) ON DELETE CASCADE,PRIMARY KEY(batch_id,transaction_id));
        CREATE TABLE transaction_tags(transaction_id TEXT REFERENCES transactions(id) ON DELETE CASCADE,tag TEXT);
        CREATE TABLE loose_notes(transaction_id TEXT REFERENCES transactions(id) ON DELETE SET NULL,note TEXT);
        CREATE TABLE custody_component_legs(id TEXT PRIMARY KEY,transaction_id TEXT REFERENCES transactions(id) ON DELETE SET NULL,anchor_transaction_id TEXT);
        CREATE INDEX batch_transaction ON import_batch_transactions(transaction_id);
        CREATE INDEX tag_transaction ON transaction_tags(transaction_id);
        CREATE TABLE transaction_pairs(id TEXT PRIMARY KEY,in_transaction_id TEXT REFERENCES transactions(id) ON DELETE CASCADE,out_transaction_id TEXT REFERENCES transactions(id) ON DELETE CASCADE);
        CREATE INDEX pair_in ON transaction_pairs(in_transaction_id);
        CREATE INDEX pair_out ON transaction_pairs(out_transaction_id);
        CREATE TABLE pair_attachments(pair_id TEXT REFERENCES transaction_pairs(id) ON DELETE CASCADE,filename TEXT);
        CREATE INDEX attachment_pair ON pair_attachments(pair_id);
        INSERT INTO transactions VALUES('old','p','w'),('other','p','v');
        INSERT INTO import_batches(id,profile_id,wallet_id,source_format,source_filename,column_map_json,imported_at,rows_inserted,rows_updated,rows_skipped) VALUES('b','p','w','csv','source.csv','{\"date\": \"Datum\"}','2024-01-01',1,1,1),('c','p','v','json','other.json',NULL,'2024-02-01',1,0,0);
        INSERT INTO import_batch_transactions VALUES('c','other');").unwrap();
    conn.execute_batch(
        "ALTER TABLE transactions ADD COLUMN raw_json TEXT;
        ALTER TABLE transactions ADD COLUMN occurred_at TEXT;
        ALTER TABLE transactions ADD COLUMN external_id TEXT;
        ALTER TABLE transactions ADD COLUMN excluded INTEGER DEFAULT 0;
        CREATE TABLE transaction_edit_events(id TEXT PRIMARY KEY,profile_id TEXT,transaction_id TEXT,reason TEXT);
        CREATE TABLE transaction_edit_fields(event_id TEXT,field TEXT,before_value TEXT);
        BEGIN",
    )
    .unwrap();
    for index in 0..rows {
        let id = format!("tx-{index}");
        conn.execute(
            "INSERT INTO transactions(id,profile_id,wallet_id) VALUES(?,'p','w')",
            [&id],
        )
        .unwrap();
        conn.execute("INSERT INTO import_batch_transactions VALUES('b',?)", [&id])
            .unwrap();
        conn.execute("INSERT INTO transaction_tags VALUES(?,'reviewed')", [&id])
            .unwrap();
    }
    for index in (0..rows.saturating_sub(1)).step_by(2) {
        let pair = format!("pair-{index}");
        conn.execute(
            "INSERT INTO transaction_pairs VALUES(?,?,?)",
            rusqlite::params![pair, format!("tx-{index}"), format!("tx-{}", index + 1)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO pair_attachments VALUES(?,'receipt.pdf')",
            [&pair],
        )
        .unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();
    conn
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {}", quote(table)), [], |r| {
        r.get(0)
    })
    .unwrap()
}

#[test]
fn rollback_rechecks_which_transaction_counts_after_preview() {
    let conn = fixture(1);
    let earlier = digest(&plan(&conn, "p", "b").unwrap());
    conn.execute_batch(
        "UPDATE transactions SET excluded=1 WHERE id='old';
         INSERT INTO transaction_edit_events VALUES('answer','p','old','Set aside: transaction tx-0 counts instead');
         INSERT INTO transaction_edit_fields VALUES('answer','excluded','false');",
    )
    .unwrap();
    assert_eq!(plan(&conn, "p", "b").unwrap_err().code, "conflict");
    assert_eq!(
        rollback(&conn, "p", "b", &earlier).unwrap_err().code,
        "conflict"
    );
    assert_eq!(count(&conn, "transactions"), 3);

    // A later independent exclusion supersedes the answer.
    conn.execute_batch(
        "INSERT INTO transaction_edit_events VALUES('revert','p','old','Counts again'),
                                                   ('manual','p','old','Manual exclusion');
         INSERT INTO transaction_edit_fields VALUES('revert','excluded','true'),
                                                   ('manual','excluded','false');",
    )
    .unwrap();
    let fresh = digest(&plan(&conn, "p", "b").unwrap());
    rollback(&conn, "p", "b", &fresh).unwrap();
    assert_eq!(count(&conn, "transactions"), 2);
}

#[test]
fn suspect_rows_are_counted_once_in_the_run_and_rollback_plan() {
    let conn = fixture(5);
    conn.execute_batch(
        r#"UPDATE transactions SET raw_json=CASE id
        WHEN 'tx-0' THEN '{"\ufefffee":"private","\ufeffasset":"private"}'
        WHEN 'tx-1' THEN '{"memo":"\ufefftext"}'
        WHEN 'tx-2' THEN 'invalid json'
        WHEN 'tx-3' THEN '{"nested":{"\ufefftxid":"private"}}'
        ELSE '{"\ufeffdirection":"private"}' END;
        UPDATE transactions SET excluded=1 WHERE id='tx-4'"#,
    )
    .unwrap();
    let listed = list(&conn, "p", Some("w"), 50).unwrap();
    let Value::List(batches) = &listed else {
        panic!()
    };
    let warning = dict([("reason", s("csv_bom")), ("rows", Value::from(1))]);
    assert_eq!(get(&batches[0], "import_review"), Some(&warning));
    let plan = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(get(&plan, "batch").unwrap(), "import_review"),
        Some(&warning)
    );
    assert_eq!(get(&plan, "transactions_to_delete"), Some(&Value::from(5)));
    assert_eq!(input_version(&conn, "p").unwrap(), 7);
    conn.execute_batch(r#"UPDATE import_batches SET source_format='binance_supplemental_csv';
        UPDATE transactions SET raw_json='{"divTime":"1576568069"}', occurred_at='1970-01-19T05:56:08Z' WHERE id='tx-1';"#).unwrap();
    let Value::List(batches) = list(&conn, "p", Some("w"), 50).unwrap() else {
        panic!()
    };
    assert_eq!(
        get(&batches[0], "import_review"),
        Some(&dict([
            ("reason", s("dividend_time")),
            ("rows", Value::from(1))
        ]))
    );
}

#[test]
fn rollback_large_run_uses_staged_ids_and_preserves_enriched_rows() {
    let conn = fixture(33_000);
    let plan = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(&plan, "transactions_to_delete"),
        Some(&Value::from(33_000))
    );
    assert_eq!(
        get(get(&plan, "also_removed").unwrap(), "transaction_tags"),
        Some(&Value::from(33_000))
    );
    assert_eq!(count(&conn, "transactions"), 33_002);
    let result = rollback(&conn, "p", "b", &digest(&plan)).unwrap();
    assert_eq!(
        get(&result, "transactions_deleted"),
        Some(&Value::from(33_000))
    );
    assert_eq!(count(&conn, "transactions"), 2);
    assert_eq!(count(&conn, "wallets"), 2);
    assert_eq!(count(&conn, "import_batches"), 1);
    assert_eq!(count(&conn, "import_batch_transactions"), 1);
    let readiness: (Option<String>,i64,i64,Option<String>) = conn.query_row("SELECT last_processed_at,last_processed_tx_count,journal_input_version,ownership_review_counts_json FROM profiles WHERE id='p'",[],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
    assert_eq!(readiness, (None, 0, 8, None));
    assert_eq!(
        conn.query_row(
            "SELECT journal_input_version FROM profiles WHERE id='q'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        20
    );
    assert_eq!(count(&conn, "pragma_foreign_key_check"), 0);
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_temp_master WHERE name='_import_rollback_ids'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn collateral_counts_once_and_follows_transitive_cascades() {
    let conn = fixture(4);
    conn.execute_batch("INSERT INTO transaction_pairs VALUES('mixed','tx-0','old');INSERT INTO pair_attachments VALUES('mixed','mixed.pdf');
        INSERT INTO loose_notes VALUES('tx-0','retain');").unwrap();
    let plan = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(&plan, "also_removed"),
        Some(&dict([
            ("transaction_tags", Value::from(4)),
            ("transaction_pairs", Value::from(3)),
            ("pair_attachments", Value::from(3)),
        ]))
    );
    let result = rollback(&conn, "p", "b", &digest(&plan)).unwrap();
    assert_eq!(get(&result, "also_removed"), get(&plan, "also_removed"));
    assert_eq!(count(&conn, "loose_notes"), 1);
    assert!(conn
        .query_row("SELECT transaction_id IS NULL FROM loose_notes", [], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap());
}

#[test]
fn rollback_binds_checkpoint_links_even_when_their_count_does_not_change() {
    let conn = fixture(1);
    conn.execute_batch("CREATE TABLE attachments(id TEXT PRIMARY KEY,transaction_id TEXT REFERENCES transactions(id) ON DELETE CASCADE);
        CREATE TABLE balance_checkpoints(id TEXT PRIMARY KEY,attachment_id TEXT REFERENCES attachments(id) ON DELETE SET NULL);
        INSERT INTO attachments VALUES('private-file','tx-0'),('retained','other');
        INSERT INTO balance_checkpoints VALUES('first','private-file'),('second','retained');").unwrap();
    let first = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(&first, "checkpoint_attachments_detached"),
        Some(&Value::from(1))
    );
    assert!(!format!("{first:?}").contains("private-file"));
    conn.execute_batch("UPDATE balance_checkpoints SET attachment_id=CASE id WHEN 'first' THEN 'retained' ELSE 'private-file' END").unwrap();
    assert_eq!(
        rollback(&conn, "p", "b", &digest(&first)).unwrap_err().code,
        "rollback_plan_stale"
    );
    let next = plan(&conn, "p", "b").unwrap();
    let receipt = rollback(&conn, "p", "b", &digest(&next)).unwrap();
    assert_eq!(
        get(&receipt, "checkpoint_attachments_detached"),
        Some(&Value::from(1))
    );
    assert_eq!(count(&conn, "balance_checkpoints"), 2);
    assert!(conn
        .query_row(
            "SELECT attachment_id IS NULL FROM balance_checkpoints WHERE id='second'",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap());
}

#[test]
fn rollback_binds_live_custody_links_separately_from_deletions() {
    let conn = fixture(1);
    conn.execute_batch(
        "DELETE FROM transaction_tags;
         INSERT INTO custody_component_legs VALUES
            ('private-1','tx-0','tx-0'), ('private-2','tx-0','tx-0'),
            ('private-3',NULL,'tx-0'), ('private-4','other','other');",
    )
    .unwrap();
    let first = plan(&conn, "p", "b").unwrap();
    assert_eq!(get(&first, "also_removed"), Some(&Value::Dict(vec![])));
    assert_eq!(get(&first, "custody_legs_detached"), Some(&Value::from(2)));
    assert!(!format!("{first:?}").contains("private-"));
    conn.execute_batch(
        "UPDATE custody_component_legs SET transaction_id=NULL WHERE id='private-1';
         UPDATE custody_component_legs SET transaction_id='tx-0' WHERE id='private-3';",
    )
    .unwrap();
    let err = rollback(&conn, "p", "b", &digest(&first)).unwrap_err();
    assert_eq!(err.code, "rollback_plan_stale");
    assert_eq!(count(&conn, "transactions"), 3);
    let reviewed = plan(&conn, "p", "b").unwrap();
    let receipt = rollback(&conn, "p", "b", &digest(&reviewed)).unwrap();
    assert_eq!(
        get(&receipt, "custody_legs_detached"),
        Some(&Value::from(2))
    );
    assert!(!format!("{receipt:?}").contains("private-"));
    assert_eq!(count(&conn, "custody_component_legs"), 4);
    assert_eq!(conn.query_row(
        "SELECT COUNT(*) FROM custody_component_legs WHERE transaction_id IS NULL AND anchor_transaction_id='tx-0'",
        [], |r| r.get::<_, i64>(0)
    ).unwrap(), 3);
}

#[test]
fn rollback_is_profile_bound_and_failures_are_atomic() {
    let conn = fixture(2);
    assert_eq!(plan(&conn, "q", "b").unwrap_err().code, "not_found");
    let reviewed = digest(&plan(&conn, "p", "b").unwrap());
    assert_eq!(
        rollback(&conn, "q", "b", &reviewed).unwrap_err().code,
        "not_found"
    );
    assert_eq!(
        plan(&conn, "p", "missing").unwrap_err().message,
        "Import batch not found: missing"
    );
    conn.execute_batch("CREATE TRIGGER refuse_invalidation BEFORE UPDATE ON profiles BEGIN SELECT RAISE(ABORT,'failure');END;").unwrap();
    assert!(rollback(&conn, "p", "b", &reviewed).is_err());
    assert!(conn.is_autocommit());
    assert_eq!(count(&conn, "transactions"), 4);
    assert_eq!(count(&conn, "transaction_tags"), 2);
    assert_eq!(count(&conn, "transaction_pairs"), 1);
    assert_eq!(count(&conn, "pair_attachments"), 1);
    assert_eq!(count(&conn, "import_batches"), 2);
    assert_eq!(count(&conn, "import_batch_transactions"), 3);
    conn.execute_batch("DROP TRIGGER refuse_invalidation")
        .unwrap();
    rollback(&conn, "p", "b", &reviewed).unwrap();
    assert_eq!(count(&conn, "transactions"), 2);
}

#[test]
fn empty_run_does_not_invalidate_and_lists_actual_remaining_rows() {
    let conn = fixture(0);
    let plan = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(&plan, "journals_invalidated"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        get(get(&plan, "batch").unwrap(), "rows_present"),
        Some(&Value::from(0))
    );
    assert_eq!(
        get(get(&plan, "batch").unwrap(), "rolled_back"),
        Some(&Value::Bool(true))
    );
    let result = rollback(&conn, "p", "b", &digest(&plan)).unwrap();
    assert_eq!(
        get(&result, "journals_invalidated"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        conn.query_row(
            "SELECT journal_input_version FROM profiles WHERE id='p'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        7
    );
}

#[test]
fn list_is_ordered_scoped_and_filters_wallet_without_exposing_config() {
    let conn = fixture(2);
    conn.execute_batch("UPDATE import_batches SET column_map_json='broken' WHERE id='c';
        INSERT INTO import_batches(id,profile_id,wallet_id,source_format,source_filename,column_map_json,imported_at,rows_inserted,rows_updated,rows_skipped) VALUES('d','q',NULL,'csv',NULL,NULL,'2025-01-01',0,0,0);
        INSERT INTO import_batches(id,profile_id,wallet_id,source_format,source_filename,column_map_json,imported_at,rows_inserted,rows_updated,rows_skipped) VALUES('z','p',NULL,'csv',NULL,'123456789012345678901234567890','2024-02-01',0,0,0);").unwrap();
    let Value::List(all) = list(&conn, "p", None, 0).unwrap() else {
        panic!()
    };
    assert_eq!(all.len(), 3);
    assert_eq!(get(&all[0], "id"), Some(&s("z")));
    assert_eq!(
        get(&all[0], "column_map"),
        Some(&kassiber_pytext::loads("123456789012345678901234567890").unwrap())
    );
    assert_eq!(get(&all[1], "id"), Some(&s("c")));
    assert_eq!(get(&all[1], "column_map"), Some(&Value::Null));
    let Value::List(one) = execute(
        &conn,
        Operation::List {
            profile_id: "p".into(),
            wallet: Some(" source ".into()),
            limit: Value::from(-1),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(one.len(), 1);
    assert_eq!(
        get(&one[0], "column_map"),
        Some(&dict([("date", s("Datum"))]))
    );
    assert_eq!(get(&one[0], "rows_inserted"), Some(&Value::from(1)));
    assert_eq!(get(&one[0], "rows_present"), Some(&Value::from(2)));
    assert_eq!(
        execute(
            &conn,
            Operation::List {
                profile_id: "q".into(),
                wallet: Some("w".into()),
                limit: Value::from(50)
            }
        )
        .unwrap_err()
        .code,
        "not_found"
    );
}

#[test]
fn column_map_decode_errors_are_null_but_recursion_errors_fail_closed() {
    let conn = fixture(0);
    for raw in ["broken".to_owned(), "1".repeat(4301)] {
        conn.execute(
            "UPDATE import_batches SET column_map_json=? WHERE id='b'",
            [raw],
        )
        .unwrap();
        let payload = plan(&conn, "p", "b").unwrap();
        assert_eq!(
            get(get(&payload, "batch").unwrap(), "column_map"),
            Some(&Value::Null)
        );
    }
    let raw = format!("{}0{}", "[".repeat(2000), "]".repeat(2000));
    conn.execute(
        "UPDATE import_batches SET column_map_json=? WHERE id='b'",
        [raw],
    )
    .unwrap();
    assert_eq!(plan(&conn, "p", "b").unwrap_err().code, "internal_error");
    assert_eq!(
        list(&conn, "p", None, 50).unwrap_err().code,
        "internal_error"
    );
    assert_eq!(count(&conn, "import_batches"), 2);
}

/// A re-import that added no rows records a run with no members
/// (docs/reference/imports.md#import-runs-and-rolling-one-back): there was
/// nothing to roll back, so the list must not call it rolled back.
#[test]
fn a_run_that_created_no_rows_is_not_listed_as_rolled_back() {
    let conn = fixture(0);
    conn.execute_batch(
        "INSERT INTO import_batches(id,profile_id,wallet_id,source_format,source_filename,column_map_json,imported_at,rows_inserted,rows_updated,rows_skipped) VALUES('z','p','w','csv','again.csv',NULL,'2024-03-01',0,0,2)",
    )
    .unwrap();
    let listed = list(&conn, "p", Some("w"), 50).unwrap();
    let Value::List(runs) = listed else { panic!() };
    let rerun = runs
        .iter()
        .find(|run| get(run, "id") == Some(&Value::from("z")))
        .unwrap();
    assert_eq!(get(rerun, "rows_present"), Some(&Value::from(0)));
    assert_eq!(get(rerun, "rolled_back"), Some(&Value::Bool(false)));
    // A run whose created rows are all gone still reads as rolled back.
    let emptied = runs
        .iter()
        .find(|run| get(run, "id") == Some(&Value::from("b")))
        .unwrap();
    assert_eq!(get(emptied, "rolled_back"), Some(&Value::Bool(true)));
}

/// Second review, finding 1: rolling a run back also drops the file range
/// of re-imports of the same file that created nothing, since they only
/// re-observed the rows the rollback removed. Other files keep theirs.
#[test]
fn rollback_clears_the_ranges_of_re_imports_of_the_same_file() {
    let conn = fixture(1);
    conn.execute_batch(
        "UPDATE import_batches SET first_row_at='2025-01-01',last_row_at='2025-12-31',rows_read=2,file_sha256='aa' WHERE id='b';
         INSERT INTO import_batches(id,profile_id,wallet_id,source_format,imported_at,rows_inserted,rows_updated,rows_skipped,first_row_at,last_row_at,rows_read,file_sha256)
           VALUES('again','p','w','csv','2025-02-01',0,0,2,'2025-01-01','2025-12-31',2,'aa'),
                 ('other-file','p','w','csv','2025-02-02',0,0,1,'2024-01-01','2024-12-31',1,'bb'),
                 ('other-wallet','p','v','csv','2025-02-03',0,0,1,'2025-01-01','2025-12-31',1,'aa');",
    )
    .unwrap();
    let first = plan(&conn, "p", "b").unwrap();
    assert_eq!(
        get(&first, "reimport_ranges_cleared"),
        Some(&Value::from(1))
    );
    conn.execute("UPDATE import_batches SET rows_read=3 WHERE id='again'", [])
        .unwrap();
    let err = rollback(&conn, "p", "b", &digest(&first)).unwrap_err();
    assert_eq!(err.code, "rollback_plan_stale");
    let reviewed = digest(&plan(&conn, "p", "b").unwrap());
    let receipt = rollback(&conn, "p", "b", &reviewed).unwrap();
    assert_eq!(
        get(&receipt, "reimport_ranges_cleared"),
        Some(&Value::from(1))
    );
    let range = |id: &str| -> (Option<String>, Option<i64>) {
        conn.query_row(
            "SELECT last_row_at, rows_read FROM import_batches WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    assert_eq!(range("again"), (None, None));
    assert_eq!(range("other-file"), (Some("2024-12-31".into()), Some(1)));
    assert_eq!(range("other-wallet"), (Some("2025-12-31".into()), Some(1)));
}

#[test]
fn removing_an_empty_run_keeps_other_runs_coverage() {
    let conn = fixture(0);
    conn.execute_batch(
        "DELETE FROM import_batch_transactions;
         UPDATE import_batches SET wallet_id='w', file_sha256='aa', rows_read=1;",
    )
    .unwrap();
    let preview = plan(&conn, "p", "b").unwrap();
    assert!(get(&preview, "reimport_ranges_cleared").is_none());
    rollback(&conn, "p", "b", &digest(&preview)).unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT rows_read FROM import_batches WHERE id='c'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}
