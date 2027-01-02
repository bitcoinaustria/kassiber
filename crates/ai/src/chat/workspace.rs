//! User-managed working copies. A chat grant is needed to keep a file, but
//! keeping it never grants another conversation (or a provider) access.
use crate::providers::{atomically, database_error as db};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_store::{
    optional::{self, ASSISTANT_FILES},
    rusqlite::{params, Connection},
};
use sha2::{Digest, Sha256};

fn invalid() -> AppError {
    AppError::new(
        "workspace_unavailable",
        "The file is unavailable for this book.",
    )
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, AppError> {
    match get(v, k) {
        Some(Value::Str(t)) => t.as_str().ok_or_else(invalid),
        _ => Err(invalid()),
    }
}
fn store_err(e: kassiber_store::Error) -> AppError {
    AppError::new(e.code, e.message)
}

fn insert(
    conn: &Connection,
    p: &str,
    name: &str,
    bytes: &[u8],
) -> Result<(usize, String), AppError> {
    if conn.is_autocommit() || !encrypted(conn)? {
        return Err(invalid());
    }
    if !(1..=25 * 1024 * 1024).contains(&bytes.len()) {
        return Err(invalid());
    }
    optional::ensure(conn, ASSISTANT_FILES).map_err(store_err)?;
    let digest: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let changed = conn
        .execute(
            "INSERT INTO assistant_files(profile_id,id,sha256,filename,content,created_at)
         VALUES(?,lower(hex(randomblob(16))),?,?,?,?)
         ON CONFLICT(profile_id,sha256) DO NOTHING",
            params![p, digest, name, bytes, crate::clock::now_iso()],
        )
        .map_err(db)?;
    let within: bool = conn
        .query_row(
            "SELECT count(*)<=256 AND sum(length(content))<=268435456
         FROM assistant_files WHERE profile_id=?",
            [p],
            |r| r.get(0),
        )
        .map_err(db)?;
    // Reserve 256 MiB below the 4 GiB backup limit.
    let pages: u32 = conn
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .map_err(db)?;
    let size = conn
        .pragma_query_value(None, "cipher_page_size", |r| r.get::<_, String>(0))
        .map_err(db)?
        .parse::<u32>()
        .map_err(|_| invalid())?;
    if !within || u64::from(pages) * u64::from(size) > 3840 * 1024 * 1024 {
        return Err(AppError::new(
            "workspace_full",
            "No room for this working copy.",
        ));
    }

    let id = conn
        .query_row(
            "SELECT id FROM assistant_files WHERE profile_id=? AND sha256=?",
            params![p, digest],
            |r| r.get(0),
        )
        .map_err(db)?;
    Ok((changed, id))
}
fn encrypted(conn: &Connection) -> Result<bool, AppError> {
    conn.query_row("PRAGMA main.cipher_status", [], |row| {
        Ok(row.get::<_, String>(0)? == "1")
    })
    .map_err(db)
}

/// A receipt names the immutable identity, never a user-controlled filename.
/// A duplicate or rename still opens the same snapshot.
pub fn save_generated(
    conn: &Connection,
    profile: &str,
    format: &str,
    bytes: &[u8],
    still_current: impl FnOnce() -> Result<bool, AppError>,
) -> Result<String, AppError> {
    if !matches!(format, "csv" | "xlsx" | "pdf") {
        return Err(invalid());
    }
    atomically(conn, || {
        if !still_current()? {
            return Err(AppError::new(
                "stale_context",
                "Book inputs changed while rendering the analysis.",
            ));
        }
        let time = crate::clock::now_iso()
            .chars()
            .take(19)
            .collect::<String>()
            .replace(':', "-");
        let (_, id) = insert(conn, profile, &format!("Analysis {time}.{format}"), bytes)?;
        Ok(format!("kassiber-workspace-{id}.{format}"))
    })
}

/// Only fetch one level. A recorded batch is a historical reference, never
/// authority to reopen the same filename on the user's computer.
fn imports(conn: &Connection, profile: &str, args: &Value) -> Result<Value, AppError> {
    let page = match get(args, "page") {
        Some(Value::Int(n)) => i64::try_from(n.clone()).map_err(|_| invalid())?,
        _ => return Err(invalid()),
    };
    if !(0..=i32::MAX as i64).contains(&page) {
        return Err(invalid());
    }
    let wallet = field(args, "wallet")?;
    let format = field(args, "format")?;
    let search = field(args, "search")?;
    let group = format.is_empty();
    let sql = if group {
        "SELECT coalesce(b.wallet_id,''),coalesce(w.label,''),b.source_format,count(*)
         FROM import_batches b LEFT JOIN wallets w ON w.id=b.wallet_id AND w.profile_id=b.profile_id
         WHERE b.profile_id=?1 AND b.source_filename IS NOT NULL AND b.source_filename!=''
         AND (instr(lower(w.label),lower(?2)) OR instr(lower(b.source_format),lower(?2))
              OR instr(lower(b.source_filename),lower(?2)) OR instr(b.imported_at,?2))
         GROUP BY b.wallet_id,b.source_format ORDER BY w.label COLLATE NOCASE,b.wallet_id,b.source_format
         LIMIT 51 OFFSET ?3"
    } else {
        "SELECT b.source_filename,b.imported_at,b.import_sequence,b.rows_inserted,b.rows_updated,b.rows_skipped,b.file_sha256
         FROM import_batches b WHERE b.profile_id=?1 AND coalesce(b.wallet_id,'')=?4
         AND b.source_format=?5 AND b.source_filename IS NOT NULL AND b.source_filename!=''
         AND (instr(lower(b.source_filename),lower(?2)) OR instr(b.imported_at,?2))
         ORDER BY b.import_sequence DESC,b.imported_at DESC,b.id DESC LIMIT 51 OFFSET ?3"
    };
    let mut statement = conn.prepare(sql).map_err(db)?;
    let mut cursor = if group {
        statement.query(params![profile, search, page * 50])
    } else {
        statement.query(params![profile, search, page * 50, wallet, format])
    }
    .map_err(db)?;
    let mut items = vec![];
    while let Some(row) = cursor.next().map_err(db)? {
        let text = |i: usize| {
            row.get::<_, Option<String>>(i)
                .map(|v| v.unwrap_or_default())
                .map_err(db)
        };
        let number = |i: usize| {
            row.get::<_, Option<i64>>(i)
                .map(|n| Value::from(n.unwrap_or(0)))
                .map_err(db)
        };
        items.push(if group {
            dict([
                ("wallet", s(text(0)?)),
                ("label", s(text(1)?)),
                ("format", s(text(2)?)),
                ("count", number(3)?),
            ])
        } else {
            let filename = text(0)?;
            dict([
                (
                    "name",
                    s(filename.rsplit(['/', '\\']).next().unwrap_or_default()),
                ),
                ("date", s(text(1)?)),
                ("version", number(2)?),
                ("added", number(3)?),
                ("updated", number(4)?),
                ("skipped", number(5)?),
                ("digest", s(text(6)?.chars().take(12).collect::<String>())),
            ])
        });
    }
    let more = items.len() > 50;
    items.truncate(50);
    Ok(dict([
        ("imports", Value::List(items)),
        ("more", Value::Bool(more)),
    ]))
}

pub(super) fn run(
    conn: &Connection,
    args: &Value,
    upload: Option<(&str, &[u8])>,
    scope: &mut dyn FnMut() -> Result<(String, String), AppError>,
) -> Result<Value, AppError> {
    let action = field(args, "action")?;
    let check = |scope: &mut dyn FnMut() -> Result<(String, String), AppError>| {
        let (w, p) = scope()?;
        let expected = get(args, "book").ok_or_else(invalid)?;
        if field(expected, "workspace_id")? != w || field(expected, "profile_id")? != p {
            return Err(invalid());
        }
        Ok(p)
    };
    let p = check(scope)?;
    if action == "imports" {
        return imports(conn, &p, args);
    }
    // Verify the live connection, independent of chat history preferences.
    let encrypted = encrypted(conn)?;
    if action == "list" {
        let mut files = vec![];
        if encrypted && optional::present(conn, ASSISTANT_FILES).map_err(store_err)? {
            let mut query = conn
                .prepare(
                    "SELECT id,filename,length(content),created_at FROM assistant_files
                 WHERE profile_id=? ORDER BY created_at DESC,id LIMIT 256",
                )
                .map_err(db)?;
            for item in query
                .query_map([&p], |r| {
                    Ok(dict([
                        ("id", s(r.get::<_, String>(0)?)),
                        ("name", s(r.get::<_, String>(1)?)),
                        ("size", Value::from(r.get::<_, i64>(2)?)),
                        ("created", s(r.get::<_, String>(3)?)),
                    ]))
                })
                .map_err(db)?
            {
                files.push(item.map_err(db)?);
            }
        }
        return Ok(dict([
            ("encrypted", Value::Bool(encrypted)),
            ("files", Value::List(files)),
        ]));
    }
    if !encrypted {
        return Err(invalid());
    }
    if action == "read" {
        let id = field(args, "id")?;
        let offset = match get(args, "offset") {
            Some(Value::Int(n)) => i64::try_from(n.clone()).map_err(|_| invalid())?,
            _ => return Err(invalid()),
        };
        if !(0..25 * 1024 * 1024).contains(&offset) {
            return Err(invalid());
        }
        return conn
            .query_row(
                "SELECT filename,length(content),hex(substr(content,?3+1,262144)),sha256
             FROM assistant_files WHERE profile_id=?1 AND id=?2 AND length(content)>?3",
                params![p, id, offset],
                |r| {
                    Ok(dict([
                        ("id", s(id)),
                        ("name", s(r.get::<_, String>(0)?)),
                        ("offset", Value::from(offset)),
                        ("size", Value::from(r.get::<_, i64>(1)?)),
                        ("hex", s(r.get::<_, String>(2)?)),
                        ("sha256", s(r.get::<_, String>(3)?)),
                    ]))
                },
            )
            .map_err(|_| invalid());
    }
    atomically(conn, || {
        let profile = check(scope)?;
        if p != profile {
            return Err(invalid());
        }
        if action == "keep" {
            let (name, bytes) = upload.ok_or_else(invalid)?;
            let (changed, _) = insert(conn, &p, name, bytes)?;
            return Ok(dict([("added", Value::Bool(changed == 1))]));
        }
        let id = field(args, "id")?;
        let old = field(args, "previous")?;
        let n = match action {
            "delete" => conn.execute(
                "DELETE FROM assistant_files WHERE profile_id=? AND id=? AND filename=?",
                params![p,id,old],
            ),
            "rename" => {
                let name = field(args,"name")?;
                if name.rsplit_once('.').map(|x|x.1)!=old.rsplit_once('.').map(|x|x.1){
                    return Err(invalid())
                }
                conn.execute(
                    "UPDATE assistant_files SET filename=? WHERE profile_id=? AND id=? AND filename=?",
                    params![name,p,id,old],
                )
            }
            _ => return Err(invalid()),
        }.map_err(db)?;
        if n != 1 {
            return Err(invalid());
        }
        Ok(dict([("changed", Value::Bool(true))]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(cipher: bool) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        if cipher {
            c.pragma_update(None, "key", "disposable test").unwrap();
        }
        c.execute_batch(
            "CREATE TABLE profiles(id TEXT PRIMARY KEY);INSERT INTO profiles VALUES('a'),('b');",
        )
        .unwrap();
        c
    }
    #[test]
    fn encrypted_only_scoped_and_independent_of_history() {
        for cipher in [false, true] {
            let c = fixture(cipher);
            let request = |profile: &str, action: &str, id: &str, name: &str| {
                let args = dict([
                    (
                        "book",
                        dict([("workspace_id", s("w")), ("profile_id", s(profile))]),
                    ),
                    ("action", s(action)),
                    ("id", s(id)),
                    ("name", s(name)),
                    ("previous", s("test.csv")),
                    ("offset", Value::from(0)),
                ]);
                run(&c, &args, Some(("test.csv", b"123")), &mut || {
                    Ok(("w".into(), profile.into()))
                })
            };
            assert_eq!(
                get(&request("a", "list", "", "").unwrap(), "encrypted"),
                Some(&Value::Bool(cipher))
            );
            let kept = request("a", "keep", "", "");
            if !cipher {
                assert!(kept.is_err());
                assert!(!optional::present(&c, ASSISTANT_FILES).unwrap());
                continue;
            }
            assert_eq!(get(&kept.unwrap(), "added"), Some(&Value::Bool(true)));
            assert_eq!(
                get(&request("a", "keep", "", "").unwrap(), "added"),
                Some(&Value::Bool(false))
            );
            let id: String = c
                .query_row("SELECT id FROM assistant_files", [], |r| r.get(0))
                .unwrap();
            assert!(request("b", "read", &id, "").is_err());
            assert!(request("b", "delete", &id, "").is_err());
            assert_eq!(
                get(&request("a", "read", &id, "").unwrap(), "hex"),
                Some(&s("313233"))
            );
            assert!(request("a", "rename", &id, "evil.exe").is_err());
            request("a", "rename", &id, "good.csv").unwrap();
            assert!(request("a", "delete", &id, "").is_err());
            c.execute("DELETE FROM profiles WHERE id='a'", []).unwrap();
            assert!(request("a", "read", &id, "").is_err());
        }
    }
    #[test]
    fn history_groups_and_pages_distinct_versions_without_returning_paths() {
        let c = fixture(true);
        c.execute_batch("CREATE TABLE wallets(id TEXT,profile_id TEXT,label TEXT);
        INSERT INTO wallets VALUES('wallet','a','Savings');
        CREATE TABLE import_batches(id INTEGER PRIMARY KEY,profile_id TEXT,wallet_id TEXT,source_format TEXT,source_filename TEXT,imported_at TEXT,import_sequence INTEGER,rows_inserted INTEGER,rows_updated INTEGER,rows_skipped INTEGER,file_sha256 TEXT);
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<101)
        INSERT INTO import_batches SELECT i,'a','wallet','ledger','/private/trades.csv','2025-01-01',i,1,2,3,NULL FROM n;").unwrap();
        let list = |p: &str, f: &str, page: i64| {
            let v = imports(
                &c,
                p,
                &dict([
                    ("wallet", s("wallet")),
                    ("format", s(f)),
                    ("search", s("trade")),
                    ("page", Value::from(page)),
                ]),
            )
            .unwrap();
            let Some(Value::List(items)) = get(&v, "imports") else {
                panic!()
            };
            items.clone()
        };
        assert_eq!(get(&list("a", "", 0)[0], "count"), Some(&Value::from(101)));
        assert!(list("b", "", 0).is_empty());
        for (page, version) in [(0, 101), (1, 51), (2, 1)] {
            let items = list("a", "ledger", page);
            assert_eq!(items.len(), if page == 2 { 1 } else { 50 });
            assert_eq!(get(&items[0], "version"), Some(&Value::from(version)));
            assert_eq!(get(&items[0], "name"), Some(&s("trades.csv")));
        }
    }
}
