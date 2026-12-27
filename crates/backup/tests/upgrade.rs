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
fn version_change_captures_once_and_rotates_separately_from_ai() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let book = Book::create(&data, Some(PASS)).unwrap();
    let ai = checkpoint::create(book.connection(), &data, PASS).unwrap();
    book.connection()
        .execute_batch(
            "DELETE FROM settings WHERE key='upgrade_restore_version';
        INSERT OR REPLACE INTO settings(key,value) VALUES('app_version','0.22.78')",
        )
        .unwrap();
    drop(book);
    let dir = data.join("upgrade-checkpoints");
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
fn plaintext_projects_never_leave_an_automatic_copy() {
    checkpoint::install_upgrade_protection();
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    drop(Book::create(&data, None).unwrap());
    drop(Book::open_migrating(&data, Default::default(), true).unwrap());
    assert!(!data.join("upgrade-checkpoints").exists());
    assert!(!data.join("ai-checkpoints").exists());
}
