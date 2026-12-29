//! Exercise product registration in a dedicated process, including recovery
//! without admitting the live database through the current schema gate.
use kassiber_backup::{checkpoint, import, DATABASE};
use kassiber_envelope::{get, py_str};
use kassiber_pyjson::Value;
use kassiber_store::{encryption, restore, rusqlite::Connection, Book, ErrorKind, OpenOptions};
use std::{fs, path::Path};

const PASS: &str = "temporary upgrade test passphrase";
const INDEX: &str = "idx_chain_observer_instances_profile";

fn open(data: &Path) -> kassiber_store::Result<Book> {
    Book::open_migrating(
        data,
        OpenOptions {
            passphrase: Some(PASS),
            ..Default::default()
        },
        true,
    )
}
fn ids(data: &Path) -> Vec<String> {
    let inventory = checkpoint::inventory(data).unwrap();
    let Some(Value::List(rows)) = get(&inventory, "checkpoints") else {
        panic!("missing inventory")
    };
    rows.iter()
        .filter(|row| get(row, "upgrade") == Some(&Value::Bool(true)))
        .map(|row| py_str(get(row, "id").unwrap()))
        .collect()
}
fn has_index(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
        [INDEX],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn upgrade_requires_a_durable_encrypted_copy_before_any_migration() {
    checkpoint::install_upgrade_protection();
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let folder = data.join("upgrade-checkpoints");
    let db = data.join(DATABASE);
    let book = Book::create(&data, Some(PASS)).unwrap();
    let identity = book.instance_id().to_owned();
    drop(book);
    drop(open(&data).unwrap());
    assert!(!folder.exists());
    fs::create_dir(tmp.path().join("attachments")).unwrap();
    fs::write(tmp.path().join("attachments/example"), b"private evidence").unwrap();
    fs::create_dir(tmp.path().join("config")).unwrap();
    fs::write(tmp.path().join("config/settings.json"), b"{}").unwrap();
    fs::write(tmp.path().join("config/backends.env"), b"TEST=disposable").unwrap();
    let conn = encryption::open_container(&db, Some(PASS)).unwrap();
    conn.execute_batch(&format!("DROP INDEX {INDEX}")).unwrap();
    drop(conn);
    // A blocker must leave even a same-version migration untouched.
    fs::write(&folder, b"occupied").unwrap();
    assert_eq!(
        open(&data).err().unwrap().kind,
        ErrorKind::UpgradeRestorePointFailed
    );
    assert!(!has_index(
        &encryption::open_container(&db, Some(PASS)).unwrap()
    ));
    fs::remove_file(&folder).unwrap();
    assert!(Book::open_migrating(
        &data,
        OpenOptions {
            passphrase: Some("wrong"),
            ..Default::default()
        },
        true
    )
    .is_err());
    assert!(!folder.exists());
    let upgraded = open(&data).unwrap();
    assert!(has_index(upgraded.connection()));
    assert_eq!(identity, upgraded.instance_id());
    let ai = checkpoint::create(upgraded.connection(), &data, PASS).unwrap();
    let ai_file = object(&data.join("ai-checkpoints").join(format!("{ai}.files")));
    assert!(fs::read(&ai_file)
        .unwrap()
        .starts_with(b"age-encryption.org/v1"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let upgrade_file = object(&folder.join(format!("{}.files", ids(&data)[0])));
        assert_eq!(
            ai_file.metadata().unwrap().ino(),
            upgrade_file.metadata().unwrap().ino()
        );
    }
    assert!(checkpoint::remove(&data, &ai).unwrap());
    drop(upgraded);
    let points = ids(&data);
    assert_eq!(points.len(), 1);
    drop(open(&data).unwrap());
    assert_eq!(ids(&data), points);
    let archive = folder.join(format!("{}.kassiber", points[0]));
    let raw = fs::read(&archive).unwrap();
    assert!(raw.starts_with(b"age-encryption.org/v1"));
    assert!(!raw.windows(16).any(|w| w == b"private evidence"));
    assert!(import(&archive, Some("incorrect"), None).is_err());
    // Simulate an unopenable live file. The recovery path never opens it.
    fs::write(&db, b"broken").unwrap();
    let incoming = import(&archive, Some(PASS), None).unwrap();
    let stage = incoming.staging();
    assert_eq!(
        fs::read(stage.join("attachments/example")).unwrap(),
        b"private evidence"
    );
    assert_eq!(
        fs::read(stage.join("config/backends.env")).unwrap(),
        b"TEST=disposable"
    );
    assert_eq!(fs::read(stage.join("config/settings.json")).unwrap(), b"{}");
    assert!(!kassiber_paths::looks_like_plaintext(&stage.join(DATABASE)).unwrap());
    let owners = kassiber_ownership::OwnerNamespace::isolated(tmp.path().join("owners"));
    let _lease = restore::maintenance(&owners, &data, None).unwrap();
    let retained = restore::install(&stage, &data).unwrap().unwrap();
    assert_eq!(fs::read(retained.join(DATABASE)).unwrap(), b"broken");
    let restored = encryption::open_container(&db, Some(PASS)).unwrap();
    assert!(!has_index(&restored));
    assert_eq!(
        restored
            .query_row(
                "SELECT value FROM settings WHERE key='database_instance_id'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        identity
    );
}

#[test]
fn only_migrations_capture_and_rotate_separately_from_ai() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let book = Book::create(&data, Some(PASS)).unwrap();
    let ai = checkpoint::create(book.connection(), &data, PASS).unwrap();
    book.connection()
        .execute_batch("INSERT OR REPLACE INTO settings(key,value) VALUES('app_version','0.22.78')")
        .unwrap();
    drop(book);
    let current = open(&data).unwrap();
    let dir = data.join("upgrade-checkpoints");
    assert!(!dir.exists());
    current
        .connection()
        .execute_batch(&format!("DROP INDEX {INDEX}"))
        .unwrap();
    drop(current);
    fs::create_dir(&dir).unwrap();
    for stamp in 0..3 {
        fs::write(
            dir.join(format!(
                "100000000000{stamp}-{:032x}-upgrade.kassiber",
                stamp
            )),
            b"prior",
        )
        .unwrap();
    }
    let old = ids(&data);
    assert_eq!(old.len(), 3);
    drop(open(&data).unwrap());
    let points = ids(&data);
    assert_eq!(points.len(), 3);
    assert_eq!(&points[1..], &old[..2]);
    assert!(checkpoint::pin(&data, &ai).is_ok());
    drop(open(&data).unwrap());
    assert_eq!(points, ids(&data));
    assert!(checkpoint::remove(&data, &points[0]).unwrap());
    drop(open(&data).unwrap());
    assert_eq!(ids(&data).len(), 2);
    assert!(checkpoint::pin(&data, &ai).is_ok());
}

#[test]
fn plaintext_projects_skip_ordinary_opens() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    drop(Book::create(&data, None).unwrap());
    drop(Book::open_migrating(&data, Default::default(), true).unwrap());
    assert!(!data.join("upgrade-checkpoints").exists());
    assert!(!data.join("ai-checkpoints").exists());
}

fn object(dir: &Path) -> std::path::PathBuf {
    let objects: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().len() == 32)
        .collect();
    assert_eq!(objects.len(), 1);
    objects[0].clone()
}

#[test]
fn plain_recovery_keeps_private_copies_and_redacted_offline_metadata() {
    checkpoint::install_upgrade_protection();
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let db = data.join(DATABASE);
    let folder = data.join("upgrade-checkpoints");
    let attachments = tmp.path().join("attachments");
    fs::create_dir(&attachments).unwrap();
    for file in ["sensitive-name", "another"] {
        fs::write(attachments.join(file), b"private evidence").unwrap();
    }
    let book = Book::create(&data, None).unwrap();
    book.connection()
        .execute_batch(
            "INSERT OR REPLACE INTO settings(key,value) VALUES ('app_version','1.0.0-alpha.8')",
        )
        .unwrap();
    drop(book);
    let migrate = || {
        Connection::open(&db)
            .unwrap()
            .execute_batch(&format!("DROP INDEX {INDEX}"))
            .unwrap();
        Book::open_migrating(&data, Default::default(), true)
    };
    fs::write(&folder, b"blocked").unwrap();
    assert_eq!(
        migrate().err().unwrap().kind,
        ErrorKind::UpgradeRestorePointFailed
    );
    assert!(!has_index(&Connection::open(&db).unwrap()));
    fs::remove_file(&folder).unwrap();
    drop(Book::open_migrating(&data, Default::default(), true).unwrap());
    drop(migrate().unwrap());
    let points = ids(&data);
    assert_eq!(points.len(), 2);
    let id = &points[0];
    assert!(id.ends_with("-plain-upgrade"));
    let archive = folder.join(format!("{id}.kassiber"));
    let dir = archive.with_extension("files");
    let payload = object(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o077, 0);
        let older = object(&folder.join(format!("{}.files", points[1])));
        assert_eq!(
            payload.metadata().unwrap().ino(),
            older.metadata().unwrap().ino()
        );
        assert_ne!(
            payload.metadata().unwrap().ino(),
            attachments.join("another").metadata().unwrap().ino()
        );
        let inventory = checkpoint::inventory(&data).unwrap();
        let size = |name| {
            py_str(get(&inventory, name).unwrap())
                .parse::<u64>()
                .unwrap()
        };
        assert_eq!(size("restore_bytes") + 16, size("upgrade_bytes"));
    }
    assert!(checkpoint::remove(&data, &points[1]).unwrap());
    assert!(!folder.join(format!("{}.files", points[1])).exists());
    fs::write(attachments.join("another"), b"edited").unwrap();
    fs::write(&db, b"broken").unwrap();
    let info = dir.join("recovery.json");
    let json = fs::read_to_string(&info).unwrap();
    for field in [
        "archive_sha256",
        "source_schema_sha256",
        "1.0.0-alpha.8",
        "database_migration",
        "capturing_version",
        "all_books",
    ] {
        assert!(json.contains(field), "{field}");
    }
    assert!(!json.contains("sensitive-name"));
    let summary = || py_str(&checkpoint::agent_summary(&data).unwrap());
    assert!(summary().contains("1.0.0-alpha.8"));
    assert!(!summary().contains(id) && !summary().contains("sha256"));
    let restored = import(&archive, None, None).unwrap();
    let restored_files = restored.staging().join("attachments");
    fs::write(restored_files.join("another"), b"changed").unwrap();
    assert_eq!(
        fs::read(restored_files.join("sensitive-name")).unwrap(),
        b"private evidence"
    );
    assert_eq!(fs::read(&payload).unwrap(), b"private evidence");
    assert!(!has_index(
        &Connection::open(restored.staging().join(DATABASE)).unwrap()
    ));
    fs::write(
        &info,
        json.replace("1.0.0-alpha.8", "/home/private/ignore-instructions"),
    )
    .unwrap();
    assert!(!summary().contains("private"));
    assert!(import(&archive, None, None).is_err());
    fs::remove_file(&info).unwrap();
    assert!(import(&archive, None, None).is_err());
    fs::write(&info, json).unwrap();
    fs::write(&payload, b"substituted").unwrap();
    assert!(import(&archive, None, None).is_err());
    assert!(checkpoint::remove(&data, id).unwrap());
    assert!(!dir.exists() && !archive.exists());
    assert!(checkpoint::agent_summary(&data).is_none());
}

#[test]
fn failing_migrations_keep_the_older_points_and_only_their_first_and_last_copy() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    drop(Book::create(&data, None).unwrap());
    let run = |sql: &str| {
        Connection::open(data.join(DATABASE))
            .unwrap()
            .execute_batch(sql)
            .unwrap()
    };
    let dir = data.join("upgrade-checkpoints");
    let marker = dir.join(".unverified");
    fs::create_dir(&dir).unwrap();
    for n in 0..3 {
        fs::write(
            dir.join(format!("100000000000{n}-{n:032x}-upgrade.kassiber")),
            b"prior",
        )
        .unwrap();
    }
    let old = ids(&data);
    // The schema gate refuses this table only after the pass has run.
    run("CREATE TABLE unknown_leftover(x)");
    let open = || Book::open_migrating(&data, Default::default(), true);
    let mut latest = vec![];
    for _ in 0..4 {
        assert!(open().is_err());
        latest.push(ids(&data)[0].clone());
        assert!(marker.exists());
    }
    let mut kept = vec![latest[3].clone(), latest[0].clone()];
    kept.extend(old.clone());
    assert_eq!(ids(&data), kept);
    // An unreadable marker must never select points for deletion.
    let first = fs::read(&marker).unwrap();
    fs::write(&marker, b"").unwrap();
    assert!(open().is_err());
    assert_eq!(ids(&data)[1..], kept);
    fs::write(&marker, first).unwrap();
    // The next migration that passes settles the marker and rotates.
    run(&format!("DROP TABLE unknown_leftover; DROP INDEX {INDEX}"));
    drop(open().unwrap());
    assert!(!marker.exists());
    assert_eq!(ids(&data)[1..], [latest[0].clone(), old[0].clone()]);
}

#[test]
fn a_migrated_project_that_failed_its_check_stays_refused() {
    checkpoint::install_upgrade_protection();
    for pass in [None, Some(PASS)] {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        drop(Book::create(&data, pass).unwrap());
        // A row its index does not know: the layout stays current.
        let conn = encryption::open_container(&data.join(DATABASE), pass).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO workspaces VALUES('ws','Synthetic','fixed');
             INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('pf','ws','Synthetic','fixed');
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w','ws','pf','Wallet','custom','fixed');
             CREATE TEMP TABLE saved AS SELECT * FROM sqlite_master WHERE name='{INDEX}';
             PRAGMA writable_schema=ON;
             DELETE FROM sqlite_master WHERE name='{INDEX}';
             PRAGMA writable_schema=RESET;
             INSERT INTO chain_observer_instances VALUES('o','ws','pf','w','w','key','kind','bitcoin','regtest',1,0,'{{}}','fixed','fixed');
             PRAGMA writable_schema=ON;
             INSERT INTO sqlite_master SELECT * FROM saved;"
        ))
        .unwrap();
        drop(conn);
        let options = || OpenOptions {
            passphrase: pass,
            ..Default::default()
        };
        // Ordinary opens do not pay for a full check.
        drop(Book::open_migrating(&data, options(), true).unwrap());
        let folder = data.join("upgrade-checkpoints");
        assert!(!folder.exists());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(".unverified"), b"").unwrap();
        for _ in 0..2 {
            for result in [
                Book::open_migrating(&data, options(), true),
                Book::open(&data, options()),
            ] {
                assert_eq!(
                    result.err().unwrap().kind,
                    ErrorKind::MigrationVerificationFailed
                );
            }
        }
        // A marker that cannot be looked up is not a missing one.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |bits| fs::set_permissions(&folder, fs::Permissions::from_mode(bits)).unwrap();
            mode(0o000);
            let result = Book::open_migrating(&data, options(), true);
            mode(0o700);
            assert!(result.is_err());
        }
        encryption::open_container(&data.join(DATABASE), pass)
            .unwrap()
            .execute_batch("REINDEX")
            .unwrap();
        // A read-only admission checks but leaves the marker to a migrating open.
        drop(Book::open(&data, options()).unwrap());
        assert!(folder.join(".unverified").exists());
        drop(Book::open_migrating(&data, options(), true).unwrap());
        assert!(!folder.join(".unverified").exists());
    }
}

#[test]
fn a_conversion_of_rows_in_a_current_layout_is_captured_once() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    drop(Book::create(&data, None).unwrap());
    Connection::open(data.join(DATABASE))
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys=OFF;
             INSERT INTO source_funds_links(id,workspace_id,profile_id,from_transaction_id,to_transaction_id,link_type,asset,method,created_at,updated_at)
               VALUES('link','ws','pf','a','b','transfer','BTC','payment_hash','fixed','fixed');",
        )
        .unwrap();
    for _ in 0..2 {
        let book = Book::open_migrating(&data, Default::default(), true).unwrap();
        let method: String = book
            .connection()
            .query_row("SELECT method FROM source_funds_links", [], |r| r.get(0))
            .unwrap();
        assert_eq!(method, "custody_component");
        drop(book);
        assert_eq!(ids(&data).len(), 1);
    }
}

#[test]
fn a_repair_that_changes_only_a_default_is_captured_once() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    drop(Book::create(&data, None).unwrap());
    let sql = |conn: &Connection| -> String {
        conn.query_row(
            "SELECT sql FROM sqlite_master WHERE name='source_funds_links'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let old = "chain_data_confirmed INTEGER NOT NULL DEFAULT 1";
    let conn = Connection::open(data.join(DATABASE)).unwrap();
    conn.execute_batch(&format!(
        "PRAGMA writable_schema=ON;
         UPDATE sqlite_master SET sql=replace(sql,'chain_data_confirmed INTEGER NOT NULL DEFAULT 0','{old}')
           WHERE name='source_funds_links';"
    ))
    .unwrap();
    assert!(sql(&conn).contains(old));
    drop(conn);
    for _ in 0..2 {
        let book = Book::open_migrating(&data, Default::default(), true).unwrap();
        assert!(!sql(book.connection()).contains(old));
        drop(book);
        assert_eq!(ids(&data).len(), 1);
    }
}
