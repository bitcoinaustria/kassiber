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
}
