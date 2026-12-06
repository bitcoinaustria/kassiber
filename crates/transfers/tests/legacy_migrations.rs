//! Legacy book migrations the Rust store runs through the custody layer
//! (`legacy_migration::install`): reviewed pair/payout consolidation, the
//! legacy pair fee review and componentless dismissal recovery.
//!
//! Each vector is a frozen input book and the complete typed dump Python's
//! `open_db` produced from it (`tests/rust_port/gen_legacy_migration_vectors.py`,
//! frozen while the Python oracle existed): every schema object, table and
//! row, each value with its storage class. The product's migrating open must
//! produce the identical dump, plaintext and SQLCipher, and a second open must
//! change nothing.
use kassiber_store::{rusqlite, rusqlite::Connection, Book, OpenOptions};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

const IDENTITY: &str = "0123456789ab4def8123456789abcdef";
const TIMESTAMP: &str = "2026-10-27T12:34:56.789Z";
const PASSPHRASE: &str = "legacy migration '🔑";

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/legacy_migrations")
}

fn gunzip(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_end(&mut out)
        .unwrap();
    out
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `balance_checkpoints` is newer than these frozen dumps
/// (docs/reference/balance-checkpoints.md): left out only while it holds no
/// row, so a step that writes one still shows.
fn newer_and_empty(conn: &Connection, table: &str) -> bool {
    table == "balance_checkpoints"
        && conn
            .query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM balance_checkpoints)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(true)
}

/// The generator's `dump`: objects by (type, name); rows by primary key,
/// then every column; values as [storage class, value], REAL as its bits.
fn dump(conn: &Connection) -> Value {
    let objects: Vec<Value> = conn
        .prepare("SELECT type,name,tbl_name,sql FROM sqlite_master ORDER BY type,name")
        .unwrap()
        .query_map([], |r| {
            Ok(json!([
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?
            ]))
        })
        .unwrap()
        .collect::<Result<Vec<Value>, _>>()
        .unwrap()
        .into_iter()
        .filter(|object| !newer_and_empty(conn, object[2].as_str().unwrap_or("")))
        .collect();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<String>, _>>()
        .unwrap()
        .into_iter()
        .filter(|table| !newer_and_empty(conn, table))
        .collect();
    let mut out = serde_json::Map::new();
    for table in tables {
        let columns: Vec<(String, i64)> = conn
            .prepare(&format!("PRAGMA table_info({})", quote(&table)))
            .unwrap()
            .query_map([], |r| Ok((r.get(1)?, r.get(5)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut primary: Vec<_> = columns.iter().filter(|c| c.1 != 0).collect();
        primary.sort_by_key(|c| c.1);
        let mut order: Vec<&str> = Vec::new();
        for name in primary
            .iter()
            .map(|c| c.0.as_str())
            .chain(columns.iter().map(|c| c.0.as_str()))
        {
            if !order.contains(&name) {
                order.push(name);
            }
        }
        let kinds: Vec<String> = columns
            .iter()
            .map(|c| format!("typeof({})", quote(&c.0)))
            .collect();
        let order: Vec<String> = order.iter().map(|c| quote(c)).collect();
        let sql = format!(
            "SELECT *,{} FROM {} ORDER BY {}",
            kinds.join(","),
            quote(&table),
            order.join(",")
        );
        let width = columns.len();
        let mut statement = conn.prepare(&sql).unwrap();
        let rows: Vec<Value> = statement
            .query_map([], |r| {
                let mut row = Vec::new();
                for i in 0..width {
                    let kind: String = r.get(width + i)?;
                    use kassiber_store::rusqlite::types::ValueRef;
                    let value = match r.get_ref(i)? {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(n) => json!(n),
                        ValueRef::Real(f) => json!(f
                            .to_be_bytes()
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>()),
                        ValueRef::Text(t) => json!(std::str::from_utf8(t).unwrap()),
                        ValueRef::Blob(b) => {
                            json!(b.iter().map(|b| format!("{b:02x}")).collect::<String>())
                        }
                    };
                    row.push(json!([kind, value]));
                }
                Ok(Value::Array(row))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        out.insert(
            table,
            json!({"columns": columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), "rows": rows}),
        );
    }
    json!({"objects": objects, "tables": out})
}

/// The first difference, named well enough to find it.
fn difference(expected: &Value, actual: &Value) -> Option<String> {
    if expected["objects"] != actual["objects"] {
        let e = expected["objects"].as_array().unwrap();
        let a = actual["objects"].as_array().unwrap();
        for (i, (x, y)) in e.iter().zip(a).enumerate() {
            if x != y {
                return Some(format!("schema object {i}: expected {x}, got {y}"));
            }
        }
        return Some(format!("schema object count {} vs {}", e.len(), a.len()));
    }
    let (e, a) = (
        expected["tables"].as_object().unwrap(),
        actual["tables"].as_object().unwrap(),
    );
    let mut found = Vec::new();
    for (table, x) in e {
        let Some(y) = a.get(table) else {
            found.push(format!("table {table} missing"));
            continue;
        };
        if x == y {
            continue;
        }
        let (xr, yr) = (x["rows"].as_array().unwrap(), y["rows"].as_array().unwrap());
        if let Some((i, (p, q))) = xr.iter().zip(yr).enumerate().find(|(_, (p, q))| p != q) {
            found.push(format!(
                "{table} row {i} (of {} vs {}):\n expected {p}\n got      {q}\ncolumns {}",
                xr.len(),
                yr.len(),
                x["columns"]
            ));
        } else {
            found.push(format!(
                "{table}: expected {} rows, got {}\nexpected tail {}\ngot tail {}",
                xr.len(),
                yr.len(),
                xr.last().cloned().unwrap_or_default(),
                yr.last().cloned().unwrap_or_default()
            ));
        }
    }
    if a.len() != e.len() {
        found.push("extra tables".into());
    }
    (!found.is_empty()).then(|| found.join("\n"))
}

fn ensure_sqlcipher_initialized() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let _ = Connection::open_in_memory();
    });
}

fn encrypt(plain: &Path, cipher: &Path) {
    ensure_sqlcipher_initialized();
    // SQLCipher registers sqlcipher_export only after SQLite already counts
    // as initialized (sqlite3_initialize runs SQLITE_EXTRA_INIT last), so a
    // connection another thread opens in that window lacks the function.
    for _ in 0..50 {
        match try_encrypt(plain, cipher) {
            Err(error) if format!("{error:?}").contains("no such function: sqlcipher_export") => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            other => return other.unwrap(),
        }
    }
    try_encrypt(plain, cipher).unwrap()
}

fn try_encrypt(plain: &Path, cipher: &Path) -> rusqlite::Result<()> {
    let conn = Connection::open(plain)?;
    conn.execute(
        &format!(
            "ATTACH DATABASE ?1 AS encrypted KEY '{}'",
            PASSPHRASE.replace('\'', "''")
        ),
        [cipher.to_str().unwrap()],
    )?;
    conn.execute_batch(
        "PRAGMA encrypted.cipher_compatibility=4; PRAGMA encrypted.kdf_iter=256000;
         PRAGMA encrypted.cipher_page_size=4096; SELECT sqlcipher_export('encrypted');
         DETACH DATABASE encrypted;",
    )
}

/// Writes newer than these frozen dumps that the migrating open makes: the
/// `profiles.disposal_order` column it adds to every book, and the
/// `at-wallet-disposal-slices-v1` audit it records on a book with an Austrian
/// profile. Each applies only when `expected` predates it.
fn newer_than(expected: &Value, conn: &Connection) -> Vec<&'static str> {
    let mut newer = Vec::new();
    let has_column: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('profiles') WHERE name='disposal_order')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if has_column
        && expected["tables"]["profiles"]["columns"]
            .as_array()
            .is_some_and(|columns| !columns.iter().any(|column| column == "disposal_order"))
    {
        newer.push("ALTER TABLE profiles DROP COLUMN disposal_order");
    }
    if expected["tables"]["schema_migration_audits"]["rows"]
        .as_array()
        .is_some_and(|rows| {
            !rows
                .iter()
                .any(|row| row[0][1] == "at-wallet-disposal-slices-v1")
        })
    {
        newer.push("DELETE FROM schema_migration_audits WHERE id='at-wallet-disposal-slices-v1'");
    }
    newer
}

/// Open the migrated book once, verify integrity and foreign keys, and return
/// both the full dump and (when `like` predates newer schema additions) the
/// comparable dump without those newer additions.
fn open_dumps(database: &Path, passphrase: Option<&str>, like: Option<&Value>) -> (Value, Value) {
    let conn = Connection::open(database).unwrap();
    if let Some(passphrase) = passphrase {
        conn.execute_batch(&format!(
            "PRAGMA key='{}'; PRAGMA cipher_compatibility=4; PRAGMA kdf_iter=256000; PRAGMA cipher_page_size=4096;",
            passphrase.replace('\'', "''")
        ))
        .unwrap();
    }
    assert_eq!(
        conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert!(!conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .exists([])
        .unwrap());
    let full = dump(&conn);
    let newer = like
        .map(|expected| newer_than(expected, &conn))
        .unwrap_or_default();
    if newer.is_empty() {
        return (full.clone(), full);
    }
    conn.execute_batch(&format!("BEGIN; {};", newer.join(";")))
        .unwrap();
    let compared = dump(&conn);
    conn.execute_batch("ROLLBACK").unwrap();
    (compared, full)
}

fn open_dump(database: &Path, passphrase: Option<&str>, like: Option<&Value>) -> Value {
    open_dumps(database, passphrase, like).0
}

fn migrate(root: &Path, passphrase: Option<&str>) -> Result<(), String> {
    let book = Book::open_migrating_with_sources(
        root,
        OpenOptions {
            passphrase,
            ..Default::default()
        },
        true,
        IDENTITY,
        TIMESTAMP,
    )
    .map_err(|e| format!("{e:?}"))?;
    book.close().map_err(|f| format!("{:?}", f.error))
}

fn names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(vectors())
        .unwrap_or_else(|e| {
            panic!(
                "{}: {e}; run scripts/fetch-test-data.sh",
                vectors().display()
            )
        })
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".input.sqlite3.gz").map(str::to_owned)
        })
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no legacy migration vectors");
    names
}

fn check(name: &str, encrypted: bool) -> Option<String> {
    kassiber_transfers::legacy_migration::install();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    std::fs::create_dir(&root).unwrap();
    let database = root.join("kassiber.sqlite3");
    let input = gunzip(&vectors().join(format!("{name}.input.sqlite3.gz")));
    let passphrase = encrypted.then_some(PASSPHRASE);
    if encrypted {
        let plain = dir.path().join("plain.sqlite3");
        std::fs::write(&plain, input).unwrap();
        encrypt(&plain, &database);
    } else {
        std::fs::write(&database, input).unwrap();
    }
    let expected: Value =
        serde_json::from_slice(&gunzip(&vectors().join(format!("{name}.expected.json.gz"))))
            .unwrap();
    if let Err(error) = migrate(&root, passphrase) {
        return Some(format!(
            "{name} (encrypted={encrypted}): open refused: {error}"
        ));
    }
    let (compared, first) = open_dumps(&database, passphrase, Some(&expected));
    if let Some(diff) = difference(&expected, &compared) {
        return Some(format!("{name} (encrypted={encrypted}): {diff}"));
    }
    // A migrated book opens again without any change, its newer columns too.
    if let Err(error) = migrate(&root, passphrase) {
        return Some(format!(
            "{name} reopen (encrypted={encrypted}): refused: {error}"
        ));
    }
    let again = open_dump(&database, passphrase, None);
    difference(&first, &again).map(|diff| format!("{name} reopen (encrypted={encrypted}): {diff}"))
}

/// One representative vector per distinct migration prefix, so SQLCipher
/// exercises every legacy migration path without running 256,000-iteration
/// PBKDF2 five times on every duplicate historical snapshot.
fn sqlcipher_representative_names(all: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut picked = Vec::new();
    for name in all {
        let family = name
            .rsplit_once('_')
            .filter(|(_, tail)| tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|(prefix, _)| prefix)
            .unwrap_or(name.as_str());
        if seen.insert(family.to_owned()) {
            picked.push(name.clone());
        }
    }
    picked
}

#[test]
fn rust_migration_matches_frozen_python_dumps_plaintext() {
    check_all(false);
}

#[test]
fn rust_migration_matches_frozen_python_dumps_sqlcipher() {
    check_all(true);
}

/// A copy of the vector's input, migrated until the pass reaches `point`,
/// where an injected failure interrupts it; returns the book's dump.
fn interrupt_at(name: &str, point: &str) -> (tempfile::TempDir, PathBuf, Value) {
    kassiber_transfers::legacy_migration::install();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join("kassiber.sqlite3"),
        gunzip(&vectors().join(format!("{name}.input.sqlite3.gz"))),
    )
    .unwrap();
    let mut reached = false;
    let error = kassiber_store::test_hooks::migrate(&root, None, IDENTITY, TIMESTAMP, &mut |at| {
        if at == point {
            reached = true;
            return Err(kassiber_store::Error::new(
                kassiber_store::ErrorKind::Io,
                "injected interruption",
            ));
        }
        Ok(())
    })
    .unwrap_err();
    assert!(
        reached && error.message == "injected interruption",
        "{name}: {error:?}"
    );
    let dump = open_dump(&root.join("kassiber.sqlite3"), None, None);
    (dir, root, dump)
}

/// An interruption at the step's commit leaves the book exactly as an
/// interruption just before the step does (the earlier steps of the pass
/// stay committed, as in Python); the next open completes the identical
/// migration.
fn interrupted(name: &str, before: &str, commit: &str) {
    let (_dir, _, untouched) = interrupt_at(name, before);
    let (_dir, root, interrupted) = interrupt_at(name, commit);
    if let Some(diff) = difference(&untouched, &interrupted) {
        panic!("{name}: the interrupted step left writes: {diff}");
    }
    migrate(&root, None).unwrap();
    let expected: Value =
        serde_json::from_slice(&gunzip(&vectors().join(format!("{name}.expected.json.gz"))))
            .unwrap();
    if let Some(diff) = difference(
        &expected,
        &open_dump(&root.join("kassiber.sqlite3"), None, Some(&expected)),
    ) {
        panic!("{name} after interruption: {diff}");
    }
}

#[test]
fn interrupted_consolidation_leaves_no_partial_component_and_resumes() {
    interrupted(
        "scenario-mixed",
        "legacy_authored_components.before",
        "legacy_authored_components.before_commit",
    );
}

#[test]
fn interrupted_pair_fee_review_keeps_journals_and_audit_together() {
    interrupted(
        "historical-pre_pair_fee_c0a015de",
        "custody-legacy-pair-fee-review-v1.before_audit",
        "custody-legacy-pair-fee-review-v1.before_commit",
    );
}

/// Without the custody layer the pass refuses a pending book before the
/// step writes anything (library opens that did not install it).
#[test]
fn every_product_open_installs_the_custody_migrations() {
    let main = include_str!("../../kassiber/src/main.rs");
    let install = main
        .find("kassiber_transfers::legacy_migration::install();")
        .expect("main installs the legacy custody migrations");
    let dispatch = main.find("let mut argv").expect("argument parsing");
    assert!(install < dispatch, "install before any command runs");
}

/// Every vector (or one per migration family on SQLCipher), four at a time.
fn check_all(encrypted: bool) {
    ensure_sqlcipher_initialized();
    let all = names();
    let selected = if encrypted {
        sqlcipher_representative_names(&all)
    } else {
        all
    };
    let failures: Vec<String> = std::thread::scope(|scope| {
        selected
            .chunks(selected.len().div_ceil(4).max(1))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|n| check(n, encrypted))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    });
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
