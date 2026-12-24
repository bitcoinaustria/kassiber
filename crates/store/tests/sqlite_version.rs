//! The SQLite that SQLCipher bundles, not the newer one `rusqlite` may name:
//! `rusqlite` 0.41 shipped SQLite 3.54.1, but its SQLCipher feature still
//! compiled 3.53.4.
use kassiber_store::rusqlite::Connection;

#[test]
fn bundled_sqlcipher_has_the_wal_page_size_fix() {
    let conn = Connection::open_in_memory().unwrap();
    let text = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
    assert!(text("PRAGMA cipher_version").starts_with("4."));
    // RUSTSEC-2026-0459: before 3.54.0 a crafted `-wal` file beside a
    // database could put unrelated process memory into query results.
    let version: Vec<u32> = text("SELECT sqlite_version()")
        .split('.')
        .map(|part| part.parse().unwrap())
        .collect();
    assert!(version >= vec![3, 54, 0], "SQLite {version:?}");
}
