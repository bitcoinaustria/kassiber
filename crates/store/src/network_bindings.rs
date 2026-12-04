//! The testnet4 layout of `book_network_bindings`.
//!
//! The manifest's table allows the environments `main`, `test` (testnet3),
//! `signet` and `regtest`. A book gets the wider definition, which also allows
//! `testnet4`, only when it is first bound to testnet4: [`ensure_testnet4`]
//! rebuilds the table inside the binder's write transaction and copies every
//! existing row, rowid included, unchanged. Every other book keeps exactly the
//! manifest's layout. This build's structural gate accepts either definition
//! ([`expected`]); older Rust builds know only the manifest's and refuse a
//! testnet4 book. See
//! `docs/reference/database-compatibility.md#testnet4-network-bindings`.
use crate::{map_sqlite_error, Result};
use rusqlite::Connection;
use serde_json::Value;
use std::sync::OnceLock;

const TABLE: &str = "book_network_bindings";
const NARROW: &str = "CHECK(environment IN ('main','test','signet','regtest'))";
const WIDE: &str = "CHECK(environment IN ('main','test','testnet4','signet','regtest'))";
const COLUMNS: &str = "rowid,profile_id,environment_id,environment,revision,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at";
/// Where the old table waits while its rows are copied; dropped before the
/// rebuild returns.
const RETIRED: &str = "book_network_bindings_narrow";

fn manifest() -> &'static Value {
    static MANIFEST: OnceLock<Value> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        serde_json::from_str(crate::schema::MANIFEST).expect("checked-in schema manifest")
    })
}

/// The manifest's objects on the table, `[type, name, tbl_name, sql]`.
fn manifest_objects() -> impl Iterator<Item = &'static Value> {
    manifest()["objects"]
        .as_array()
        .expect("schema objects")
        .iter()
        .filter(|o| o[2] == TABLE)
}

fn narrow_sql() -> &'static str {
    manifest_objects()
        .find(|o| o[0] == "table")
        .and_then(|o| o[3].as_str())
        .expect("book_network_bindings definition")
}

/// The wider table definition: the manifest's, with `testnet4` allowed.
pub fn wide_sql() -> &'static str {
    static WIDE_SQL: OnceLock<String> = OnceLock::new();
    WIDE_SQL.get_or_init(|| {
        let narrow = narrow_sql();
        assert_eq!(narrow.matches(NARROW).count(), 1, "environment CHECK");
        narrow.replacen(NARROW, WIDE, 1)
    })
}

fn stored_sql(conn: &Connection) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
        [TABLE],
        |r| r.get(0),
    )
    .optional()
    .map_err(map_sqlite_error)
}

/// Whether this book's bindings table allows `testnet4`.
pub fn testnet4_allowed(conn: &Connection) -> Result<bool> {
    Ok(stored_sql(conn)?.as_deref() == Some(wide_sql()))
}

/// Allow `testnet4` bindings in this book. Call inside the caller's write
/// transaction, so a failed bind leaves the manifest's layout. A book that
/// already allows them is left untouched.
pub fn ensure_testnet4(conn: &Connection) -> Result<()> {
    if testnet4_allowed(conn)? {
        return Ok(());
    }
    let mut script = format!(
        "ALTER TABLE {TABLE} RENAME TO {RETIRED};\n{};\nINSERT INTO {TABLE}({COLUMNS}) SELECT {COLUMNS} FROM {RETIRED};\nDROP TABLE {RETIRED};\n",
        wide_sql()
    );
    // Renaming carried the triggers to the retired table and dropping it
    // removed them; restore the manifest's definitions after the copy, so it
    // records no index change and fires no immutability guard.
    for object in manifest_objects().filter(|o| o[0] != "table") {
        if let Some(sql) = object[3].as_str() {
            script.push_str(sql);
            script.push_str(";\n");
        }
    }
    conn.execute_batch(&script).map_err(map_sqlite_error)
}

/// `manifest` with the table's definition replaced by the wider one when this
/// book has it, for the structural gate.
pub(crate) fn expected(conn: &Connection, mut manifest: Value) -> Result<Value> {
    if testnet4_allowed(conn)? {
        for object in manifest["objects"]
            .as_array_mut()
            .expect("schema objects")
            .iter_mut()
            .filter(|o| o[0] == "table" && o[1] == TABLE)
        {
            object[3] = Value::String(wide_sql().to_owned());
        }
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> (tempfile::TempDir, crate::Book) {
        let root = tempfile::tempdir().unwrap();
        let book = crate::Book::create(root.path(), None).unwrap();
        (root, book)
    }

    const SEED: &str = "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Main','2026-01-01');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p1','ws','One','2026-01-01');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p2','ws','Two','2026-01-01');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p3','ws','Three','2026-01-01');
        INSERT INTO book_network_bindings(rowid,profile_id,environment_id,environment,revision,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at)
          VALUES(7,'p1','env-1','test',1,NULL,'[{\"chain\": \"bitcoin\", \"network\": \"test\"}]','[]','digest-1','2026-01-02T00:00:00Z');
        INSERT INTO book_network_bindings(rowid,profile_id,environment_id,environment,revision,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at)
          VALUES(9,'p2','env-2','main',1,NULL,'[]','[\"w\"]','digest-2','2026-01-03T00:00:00Z');";

    fn rows(conn: &Connection) -> Vec<Vec<rusqlite::types::Value>> {
        let mut statement = conn
            .prepare(&format!("SELECT {COLUMNS} FROM {TABLE} ORDER BY rowid"))
            .unwrap();
        statement
            .query_map([], |r| {
                (0..10)
                    .map(|i| r.get::<_, rusqlite::types::Value>(i))
                    .collect()
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn table_objects(conn: &Connection) -> Vec<(String, String, Option<String>)> {
        let mut statement = conn
            .prepare("SELECT type,name,sql FROM sqlite_master WHERE tbl_name=? ORDER BY type,name")
            .unwrap();
        statement
            .query_map([TABLE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn fresh_books_keep_the_manifest_layout() {
        let (_root, book) = book();
        let conn = book.connection();
        assert!(!testnet4_allowed(conn).unwrap());
        assert_eq!(stored_sql(conn).unwrap().as_deref(), Some(narrow_sql()));
        conn.execute(
            "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Main','2026-01-01')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','B','2026-01-01')",
            [],
        )
        .unwrap();
        assert!(conn
            .execute(
                "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','e','testnet4','[]','[]','d','t')",
                [],
            )
            .is_err());
    }

    #[test]
    fn the_rebuild_copies_rows_unchanged_verifies_and_is_idempotent() {
        let (_root, book) = book();
        let conn = book.connection();
        conn.execute_batch(SEED).unwrap();
        let before_rows = rows(conn);
        let before_objects = table_objects(conn);
        let clock: i64 = conn
            .query_row(
                "SELECT revision FROM chain_index_clock WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        ensure_testnet4(conn).unwrap();
        conn.execute_batch("COMMIT").unwrap();
        assert!(testnet4_allowed(conn).unwrap());
        assert_eq!(rows(conn), before_rows);
        // Only the table's own definition changed; triggers and indexes match.
        let after_objects = table_objects(conn);
        assert_eq!(after_objects.len(), before_objects.len());
        for (before, after) in before_objects.iter().zip(&after_objects) {
            if before.0 == "table" {
                assert_eq!(after.2.as_deref(), Some(wide_sql()));
            } else {
                assert_eq!(before, after);
            }
        }
        // The copy recorded no index change.
        let after_clock: i64 = conn
            .query_row(
                "SELECT revision FROM chain_index_clock WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(after_clock, clock);
        crate::schema::verify(conn).unwrap();
        // A second call changes nothing.
        let fingerprint = crate::schema::fingerprint(conn).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        ensure_testnet4(conn).unwrap();
        conn.execute_batch("COMMIT").unwrap();
        assert_eq!(crate::schema::fingerprint(conn).unwrap(), fingerprint);
        // Testnet4 rows are allowed now; bindings stay immutable.
        conn.execute(
            "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p3','env-3','testnet4','[]','[]','d','t')",
            [],
        )
        .unwrap();
        assert!(conn
            .execute(
                "UPDATE book_network_bindings SET environment='testnet4' WHERE profile_id='p1'",
                []
            )
            .is_err());
        // A value the wider CHECK does not list is still refused, for a profile
        // without a binding (so only the CHECK can refuse it).
        conn.execute(
            "INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p4','ws','Four','2026-01-01')",
            [],
        )
        .unwrap();
        let refused = conn
            .execute(
                "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p4','env-4','testnet5','[]','[]','d','t')",
                [],
            )
            .unwrap_err();
        assert!(
            refused.to_string().contains("CHECK constraint failed"),
            "{refused}"
        );
    }

    #[test]
    fn a_failed_bind_rolls_the_rebuild_back() {
        let (_root, book) = book();
        let conn = book.connection();
        conn.execute_batch(SEED).unwrap();
        let fingerprint = crate::schema::fingerprint(conn).unwrap();
        let before = rows(conn);
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        ensure_testnet4(conn).unwrap();
        conn.execute_batch("ROLLBACK").unwrap();
        assert!(!testnet4_allowed(conn).unwrap());
        assert_eq!(crate::schema::fingerprint(conn).unwrap(), fingerprint);
        // As `networks bind` does: widen inside its savepoint, then the
        // binding insert fails (here a second binding for a bound profile);
        // dropping the write rolls the savepoint back and restores the manifest's
        // table and rows.
        {
            let lock = crate::WriteLock::begin(conn, "setup_network_bind").unwrap();
            ensure_testnet4(&lock).unwrap();
            assert!(testnet4_allowed(&lock).unwrap());
            assert!(lock
                .execute(
                    "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p1','env-9','testnet4','[]','[]','d','t')",
                    [],
                )
                .is_err());
            // Dropped without commit: the savepoint rolls back.
        }
        assert!(!testnet4_allowed(conn).unwrap());
        assert_eq!(stored_sql(conn).unwrap().as_deref(), Some(narrow_sql()));
        assert_eq!(rows(conn), before);
        assert_eq!(crate::schema::fingerprint(conn).unwrap(), fingerprint);
        crate::schema::verify(conn).unwrap();
    }

    #[test]
    fn a_rebuilt_book_reopens_and_older_rust_builds_refuse_it() {
        let root = tempfile::tempdir().unwrap();
        let before;
        {
            let book = crate::Book::create(root.path(), None).unwrap();
            let conn = book.connection();
            conn.execute_batch(SEED).unwrap();
            before = rows(conn);
            conn.execute_batch("BEGIN IMMEDIATE").unwrap();
            ensure_testnet4(conn).unwrap();
            conn.execute_batch("COMMIT").unwrap();
            // A build that knows only the manifest refuses the wider table.
            let manifest: Value = serde_json::from_str(crate::schema::MANIFEST).unwrap();
            assert!(crate::schema_structure::verify(conn, &manifest).is_err());
        }
        let book = crate::Book::open(root.path(), Default::default()).unwrap();
        let conn = book.connection();
        assert!(testnet4_allowed(conn).unwrap());
        assert_eq!(rows(conn), before);
        crate::schema::verify(conn).unwrap();
    }

    #[test]
    fn a_drifted_definition_still_fails_the_gate() {
        let (_root, book) = book();
        let conn = book.connection();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        ensure_testnet4(conn).unwrap();
        conn.execute_batch("DROP TRIGGER trg_book_network_binding_immutable")
            .unwrap();
        conn.execute_batch("COMMIT").unwrap();
        assert!(crate::schema::verify(conn).is_err());
    }
}
