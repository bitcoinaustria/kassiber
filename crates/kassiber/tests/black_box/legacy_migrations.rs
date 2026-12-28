//! Books from before authored custody components open in the shipped
//! binary: its migrating open runs the custody steps (legacy pair/payout
//! consolidation, the legacy pair fee review) that the store hands to the
//! custody layer. The exact rows are pinned by
//! `crates/transfers/tests/legacy_migrations.rs`; this proves the binary
//! installs that layer for its command paths.
use super::support::*;
use std::io::Read;

fn legacy_book(name: &str) -> Sandbox {
    let sandbox = Sandbox::empty();
    let path = repo().join(format!(
        "crates/transfers/tests/data/legacy_migrations/{name}.input.sqlite3.gz"
    ));
    let mut book = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&path).unwrap())
        .read_to_end(&mut book)
        .unwrap();
    std::fs::create_dir_all(&sandbox.root).unwrap();
    std::fs::write(sandbox.root.join("kassiber.sqlite3"), book).unwrap();
    sandbox
}

#[test]
fn legacy_reviews_migrate_on_the_first_command() {
    let sandbox = legacy_book("scenario-mixed");
    let status = sandbox.machine(&["status"]).json();
    assert_eq!(status["kind"], "status", "{status}");
    let rows = |sql: &str| sandbox.query_strings(sql);
    // Every reachable legacy review is linked to a component or held by a
    // migration issue (a journal quarantine); the fee review ran once.
    assert_eq!(
        rows("SELECT id FROM transaction_pairs WHERE component_id IS NULL ORDER BY id"),
        ["amb-1", "amb-2", "big"]
    );
    assert_eq!(
        rows("SELECT legacy_source_id FROM custody_authored_migration_issues WHERE resolved_at IS NULL ORDER BY legacy_source_id"),
        ["amb-1", "amb-2", "big", "po-deleted", "po-negative"]
    );
    assert_eq!(
        rows("SELECT migration_name FROM schema_migration_audits WHERE migration_name='custody-legacy-pair-fee-review-v1'"),
        ["custody-legacy-pair-fee-review-v1"]
    );
    // A second command retries only the unresolved issues, as Python does:
    // the same issues, stamped again (unchanged within the same second).
    let before = sandbox.dump();
    assert_eq!(sandbox.machine(&["status"]).json()["kind"], "status");
    let after = sandbox.dump();
    let changed: Vec<_> = before
        .lines()
        .zip(after.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(before.lines().count(), after.lines().count());
    assert!(changed.len() <= 5, "{changed:#?}");
    for (a, b) in changed {
        assert!(a.starts_with("custody_authored_migration_issues:"), "{a}");
        let strip = |line: &str| line.split(" | updated_at=").next().unwrap().to_owned();
        assert_eq!(strip(a), strip(b));
    }
}

#[test]
fn legacy_pair_fee_books_are_reviewed_and_invalidated_on_open() {
    let sandbox = legacy_book("historical-pre_pair_fee_c0a015de");
    let status = sandbox.machine(&["status"]).json();
    assert_eq!(status["kind"], "status", "{status}");
    let impact = sandbox.query_strings(
        "SELECT impact_json FROM schema_migration_audits WHERE migration_name='custody-legacy-pair-fee-review-v1'",
    );
    let impact: serde_json::Value = serde_json::from_str(&impact[0]).unwrap();
    assert_eq!(impact["affected_component_count"], 1);
    let required = sandbox
        .query_strings("SELECT CAST(required_journal_semantics_version AS TEXT) FROM profiles");
    assert!(
        required.iter().all(|v| v.parse::<i64>().unwrap() >= 7),
        "{required:?}"
    );
}

#[test]
fn first_migration_after_an_update_protects_the_project_even_outside_desktop() {
    const PASS: &str = "disposable project password";
    let mut sandbox = Sandbox::encrypted_book(
        PASS,
        "INSERT OR REPLACE INTO settings(key,value) VALUES('app_version','1.0.0-alpha.8')",
    );
    sandbox.set("KASSIBER_RUST_TEST_VERSION", "1.0.0-alpha.9");
    let folder = sandbox.root.join("upgrade-checkpoints");
    assert_eq!(sandbox.run(&["--version"], None).code, 0);
    assert!(!folder.exists());

    assert_eq!(sandbox.machine(&["status"]).json()["kind"], "status");
    assert!(!folder.exists());
    sandbox.with_book(false, |conn| {
        conn.execute_batch("DROP INDEX idx_chain_observer_instances_profile")
            .unwrap()
    });
    std::fs::write(&folder, b"blocked").unwrap();
    let failure = sandbox.machine(&["status"]).json();
    assert_eq!(
        failure["error"]["code"], "upgrade_restore_point_failed",
        "{failure}"
    );
    std::fs::remove_file(&folder).unwrap();
    for _ in 0..2 {
        let reply = sandbox.machine(&["status"]).json();
        assert_eq!(reply["kind"], "status", "{reply}");
        let points = std::fs::read_dir(&folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "kassiber")
            })
            .count();
        assert_eq!(points, 1);
    }
    assert_eq!(
        sandbox.query_strings(
            "SELECT name FROM sqlite_master WHERE name='idx_chain_observer_instances_profile'"
        ),
        ["idx_chain_observer_instances_profile"]
    );

    // The desktop must be able to review the same point without restoring it.
    let rows = sandbox.daemon(&[serde_json::json!({
        "request_id": "points", "kind": "ui.backup.checkpoints"
    })]);
    let inventory: serde_json::Value = serde_json::from_str(&rows[1]).unwrap();
    assert_eq!(inventory["data"]["database_encrypted"], true, "{inventory}");
    let point = &inventory["data"]["checkpoints"][0];
    assert_eq!(point["upgrade"], true, "{inventory}");
    let id = point["id"].as_str().unwrap();
    let rows = sandbox.daemon(&[serde_json::json!({
        "request_id": "preview", "kind": "ui.backup.preview",
        "args": {"checkpoint_id": id, "database_passphrase_secret": PASS}
    })]);
    let preview: serde_json::Value = serde_json::from_str(&rows[1]).unwrap();
    assert!(preview["data"]["token"].is_string(), "{preview}");

    // Run the documented rescue command with the original project unreadable.
    let damaged = sandbox.root.join("kassiber.sqlite3");
    std::fs::write(&damaged, b"broken").unwrap();
    let restored = Sandbox::empty();
    let result = sandbox.raw(
        &[
            "--machine".into(),
            "--data-root".into(),
            sandbox.root.display().to_string(),
            "backup".into(),
            "import".into(),
            folder.join(format!("{id}.kassiber")).display().to_string(),
            "--backup-passphrase-fd".into(),
            "0".into(),
            "--install".into(),
            "--target-data-root".into(),
            restored.root.display().to_string(),
        ],
        Some(format!("{PASS}\n").as_bytes()),
    );
    assert_eq!(result.code, 0, "{}", result.text());
    assert_eq!(std::fs::read(damaged).unwrap(), b"broken");
    let copy = kassiber_store::encryption::open_container(
        &restored.root.join("kassiber.sqlite3"),
        Some(PASS),
    )
    .unwrap();
    assert_eq!(
        copy.query_row(
            "SELECT value FROM settings WHERE key='app_version'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "1.0.0-alpha.8"
    );
}

#[test]
fn plain_migration_previews_without_password_and_rescues_only_to_an_empty_project() {
    let sandbox = Sandbox::book("");
    sandbox.sql_raw("DROP INDEX idx_chain_observer_instances_profile");
    let rows = sandbox.daemon(&[
        serde_json::json!({"request_id":"open","kind":"status"}),
        serde_json::json!({
            "request_id": "points", "kind": "ui.backup.checkpoints"
        }),
    ]);
    let inventory: serde_json::Value = serde_json::from_str(&rows[1]).unwrap();
    let point = &inventory["data"]["checkpoints"][0];
    assert_eq!(point["encrypted"], false, "{inventory}");
    let id = point["id"].as_str().unwrap();
    let rows = sandbox.daemon(&[
        serde_json::json!({"request_id":"open","kind":"status"}),
        serde_json::json!({
            "request_id": "preview", "kind": "ui.backup.preview", "args":{"checkpoint_id":id}
        }),
    ]);
    let preview: serde_json::Value = serde_json::from_str(&rows[1]).unwrap();
    assert!(preview["data"]["token"].is_string(), "{preview}");
    let archive = sandbox
        .root
        .join("upgrade-checkpoints")
        .join(format!("{id}.kassiber"));
    let damaged = sandbox.root.join("kassiber.sqlite3");
    std::fs::write(&damaged, b"broken").unwrap();
    let rescue = |dest: &std::path::Path| {
        sandbox.machine(&[
            "backup",
            "import",
            archive.to_str().unwrap(),
            "--install",
            "--target-data-root",
            dest.to_str().unwrap(),
        ])
    };
    assert_ne!(rescue(&sandbox.root).code, 0);
    let restored = Sandbox::empty();
    let data = restored.root.join("recovered/data");
    let config = data.parent().unwrap().join("config");
    std::fs::create_dir_all(&config).unwrap();
    assert_ne!(rescue(&data).code, 0);
    std::fs::remove_dir(&config).unwrap();
    // A failed install must leave the target ready for another attempt.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            |bits| std::fs::set_permissions(&data, std::fs::Permissions::from_mode(bits)).unwrap();
        for role in ["", ".admission", ".broker", ".desktop"] {
            let lock = data.join(format!(".operator-owner.lock{role}"));
            std::fs::write(&lock, b"").unwrap();
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        mode(0o500);
        let failure = rescue(&data).json();
        mode(0o700);
        assert_eq!(
            failure["error"]["code"], "restore_install_failed",
            "{failure}"
        );
        assert!(!config.exists());
    }
    let result = rescue(&data);
    assert_eq!(result.code, 0, "{}", result.text());
    assert_eq!(std::fs::read(damaged).unwrap(), b"broken");
    let recovered =
        kassiber_store::encryption::open_container(&data.join("kassiber.sqlite3"), None).unwrap();
    assert_eq!(recovered.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='idx_chain_observer_instances_profile'",[], |r|r.get::<_,i64>(0)).unwrap(),0);
}
