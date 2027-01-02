//! Managed originals live inside SQLCipher. Never use a caller-supplied flag
//! or the project's catalog entry to decide whether bytes may be retained.
use crate::{map_sqlite_error as db, optional, Error, ErrorKind, Result};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub fn encrypted(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("PRAGMA main.cipher_status", [], |row| {
        Ok(row.get::<_, String>(0)? == "1")
    })
}

fn invalid() -> Error {
    Error::new(
        ErrorKind::Validation,
        "Could not verify managed evidence. Check the original file and its permissions.",
    )
}

pub fn digest(content: &[u8]) -> String {
    Sha256::digest(content)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn put_attachment(conn: &Connection, profile: &str, id: &str, content: &[u8]) -> Result<()> {
    insert_attachment(conn, profile, id, content)?;
    check_backup_size(conn)
}

fn insert_attachment(conn: &Connection, profile: &str, id: &str, content: &[u8]) -> Result<()> {
    if !encrypted(conn).map_err(db)? || conn.is_autocommit() {
        return Err(invalid());
    }
    optional::ensure(conn, optional::MANAGED_EVIDENCE)?;
    let n = conn
        .execute(
            "INSERT INTO attachment_contents(attachment_id,profile_id,content)
        SELECT id,profile_id,?3 FROM attachments WHERE id=?1 AND profile_id=?2
        AND size_bytes=length(?3) AND sha256=?4 AND attachment_type='file'",
            params![id, profile, content, digest(content)],
        )
        .map_err(db)?;
    if n != 1 {
        return Err(invalid());
    }
    Ok(())
}

pub fn attachment(conn: &Connection, profile: &str, id: &str) -> Result<Option<Vec<u8>>> {
    if !optional::present(conn, optional::MANAGED_EVIDENCE)? {
        return Ok(None);
    }
    let stored: Option<(Vec<u8>, i64, String)> = conn
        .query_row(
            "SELECT c.content,a.size_bytes,a.sha256 FROM attachment_contents c
         JOIN attachments a ON a.id=c.attachment_id AND a.profile_id=c.profile_id
         WHERE c.profile_id=? AND c.attachment_id=?",
            [profile, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(db)?;
    let Some((bytes, size, hash)) = stored else {
        return Ok(None);
    };
    if bytes.len() as i64 != size || digest(&bytes) != hash {
        return Err(invalid());
    }
    Ok(Some(bytes))
}

pub const MAX_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_BACKUP_MEMBER: u64 = 4 * 1024 * 1024 * 1024;
// Leave space for the remaining rows of the import and journal rebuild.
const EVIDENCE_LIMIT: u64 = MAX_BACKUP_MEMBER - MAX_BYTES as u64;

fn database_size(conn: &Connection) -> Result<u64> {
    // Include uncheckpointed pages and pages reserved by this write.
    let pages: u32 = conn
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .map_err(db)?;
    let size = if encrypted(conn).map_err(db)? {
        // SQLCipher returns the configured page size as decimal text.
        conn.pragma_query_value(None, "cipher_page_size", |r| r.get::<_, String>(0))
            .map_err(db)?
            .parse::<u32>()
            .map_err(|_| invalid())?
    } else {
        conn.pragma_query_value(None, "page_size", |r| r.get::<_, u32>(0))
            .map_err(db)?
    };
    Ok(u64::from(pages) * u64::from(size))
}

pub fn check_backup_size(conn: &Connection) -> Result<()> {
    if database_size(conn)? > EVIDENCE_LIMIT {
        return Err(Error::new(
            ErrorKind::Validation,
            "The project is too large to safely back up with this attachment or import file.",
        ));
    }
    Ok(())
}

fn read_verified(path: &Path, size: i64, hash: &str) -> std::io::Result<Vec<u8>> {
    let file = kassiber_paths::open_regular_nofollow(path)?;
    if !(0..=MAX_BYTES as i64).contains(&size) || file.metadata()?.len() != size as u64 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(size as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() as i64 != size || digest(&bytes) != hash {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

fn remove_verified(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    let entry = kassiber_paths::unix_import::ImportEntry::inspect(path)?;
    #[cfg(unix)]
    let mut reader = entry.reader()?;
    #[cfg(not(unix))]
    let mut reader = kassiber_paths::open_regular_nofollow(path)?;
    let mut buf = [0u8; 65536];
    for expected in bytes.chunks(buf.len()) {
        reader.read_exact(&mut buf[..expected.len()])?;
        if expected != &buf[..expected.len()] {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    if reader.read(&mut buf)? != 0 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    return entry.unlink_verified_file();
    #[cfg(not(unix))]
    std::fs::remove_file(path)
}

/// A keep-decisions reset may have parked the attachment before encryption.
/// Preserve the decision's identity while switching its backing storage.
struct Legacy {
    profile: String,
    id: String,
    relative: String,
    size: i64,
    hash: String,
    parked: Option<i64>,
}

impl Legacy {
    fn path(&self, root: &Path) -> Option<std::path::PathBuf> {
        let name = self
            .relative
            .strip_prefix(&format!("{}/{}-", self.profile, self.id))?;
        if [&self.profile, &self.id, name]
            .iter()
            .any(|s| s.is_empty() || matches!(*s, "." | "..") || s.contains(['/', '\\', ':']))
            || !(0..=MAX_BYTES as i64).contains(&self.size)
        {
            return None;
        }
        Some(root.join(&self.relative))
    }
    fn stored(&self, conn: &Connection) -> Result<Option<Vec<u8>>> {
        if !optional::present(conn, optional::MANAGED_EVIDENCE)? {
            return Ok(None);
        }
        let table = if self.parked.is_some() {
            "parked_attachment_contents"
        } else {
            "attachment_contents"
        };
        conn.query_row(
            &format!("SELECT content FROM {table} WHERE profile_id=? AND attachment_id=?"),
            [&self.profile, &self.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db)
    }

    fn keep(&self, conn: &Connection, bytes: &[u8]) -> Result<()> {
        if let Some(seq) = self.parked {
            optional::ensure(conn, optional::MANAGED_EVIDENCE)?;
            conn.execute(
                "INSERT INTO parked_attachment_contents(attachment_id,profile_id,content)
                SELECT ?1,?2,?3 FROM book_reset_parked_rows WHERE seq=?4 AND profile_id=?2
                AND table_name='attachments' AND json_extract(row_json,'$.id')=?1
                AND json_extract(row_json,'$.stored_relpath')=?5",
                params![self.id, self.profile, bytes, seq, self.relative],
            )
            .map_err(db)?;
            Ok(())
        } else {
            insert_attachment(conn, &self.profile, &self.id, bytes)
        }
    }

    fn clear(&self, conn: &Connection) -> Result<bool> {
        let n=if let Some(seq)=self.parked {
            conn.execute("UPDATE book_reset_parked_rows SET row_json=json_set(row_json,'$.stored_relpath',NULL)
                WHERE seq=? AND table_name='attachments' AND profile_id=?
                AND json_extract(row_json,'$.id')=? AND json_extract(row_json,'$.stored_relpath')=?
                AND json_extract(row_json,'$.sha256')=? AND json_extract(row_json,'$.size_bytes')=?",
                params![seq,self.profile,self.id,self.relative,self.hash,self.size])
        }else{
            conn.execute("UPDATE attachments SET stored_relpath=NULL WHERE profile_id=? AND id=? AND stored_relpath=? AND sha256=? AND size_bytes=?",
                params![self.profile,self.id,self.relative,self.hash,self.size])
        }.map_err(db)?;
        Ok(n == 1)
    }
}

// Commit the encrypted copy first. A remaining stored_relpath is the durable
// cleanup marker, including after a crash between unlink and commit. Unreadable
// or changed files remain visible to attachment verification, and retry later.
pub(crate) fn migrate(conn: &Connection, root: &Path) -> Result<()> {
    migrate_up_to(conn, root, EVIDENCE_LIMIT)
}

fn migrate_up_to(conn: &Connection, root: &Path, limit: u64) -> Result<()> {
    let files=conn.prepare("SELECT profile_id,id,stored_relpath,size_bytes,sha256,NULL FROM attachments
        WHERE attachment_type='file' AND coalesce(stored_relpath,'')<>'' AND size_bytes IS NOT NULL AND sha256 IS NOT NULL
        UNION ALL
        SELECT profile_id,json_extract(row_json,'$.id'),json_extract(row_json,'$.stored_relpath'),
          json_extract(row_json,'$.size_bytes'),json_extract(row_json,'$.sha256'),seq
        FROM book_reset_parked_rows WHERE table_name='attachments' AND json_valid(row_json)
          AND json_extract(row_json,'$.profile_id')=profile_id AND json_extract(row_json,'$.attachment_type')='file'
          AND json_extract(row_json,'$.stored_relpath')<>'' AND json_type(row_json,'$.id')='text'
          AND json_type(row_json,'$.size_bytes')='integer' AND json_type(row_json,'$.sha256')='text'").map_err(db)?
        .query_map([], |r|Ok(Legacy{profile:r.get(0)?,id:r.get(1)?,relative:r.get(2)?,size:r.get(3)?,hash:r.get(4)?,parked:r.get(5)?})).map_err(db)?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(db)?;
    for item in files {
        let Some(path) = item.path(root) else {
            continue;
        };
        let Ok(exists) = path.try_exists() else {
            continue;
        };
        if exists
            && [root.to_owned(), root.join(&item.profile)]
                .iter()
                .any(|dir| !dir.symlink_metadata().is_ok_and(|m| m.is_dir()))
        {
            continue;
        }
        if item.stored(conn)?.is_none() {
            if database_size(conn)? >= limit {
                continue;
            }
            let Ok(bytes) = read_verified(&path, item.size, &item.hash) else {
                continue;
            };
            let tx = crate::write_transaction(conn).map_err(db)?;
            item.keep(&tx, &bytes)?;
            if database_size(&tx)? > limit {
                // Roll back before touching the only verified copy.
                continue;
            }
            tx.commit().map_err(db)?;
        }
        let tx = crate::write_transaction(conn).map_err(db)?;
        let Some(bytes) = item.stored(&tx)? else {
            continue;
        };
        if bytes.len() as i64 != item.size || digest(&bytes) != item.hash || !item.clear(&tx)? {
            continue;
        }
        if exists && remove_verified(&path, &bytes).is_err() {
            continue;
        }
        tx.commit().map_err(db)?;
    }
    Ok(())
}

#[test]
fn plain_history_uses_the_books_sqlite_page_size_for_the_backup_limit() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA page_size=8192; CREATE TABLE example(value TEXT);")
        .unwrap();
    assert!(!encrypted(&conn).unwrap());
    assert_eq!(database_size(&conn).unwrap(), 2 * 8192);
}

#[test]
fn migration_keeps_the_file_when_its_copy_would_block_backups() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA key='test-only'; PRAGMA kdf_iter=4000;
        CREATE TABLE profiles(id TEXT PRIMARY KEY);
        INSERT INTO profiles VALUES('p');
        CREATE TABLE attachments(id TEXT PRIMARY KEY,profile_id TEXT,stored_relpath TEXT,
            size_bytes INTEGER,sha256 TEXT,attachment_type TEXT);
        CREATE TABLE book_reset_parked_rows(seq INTEGER,profile_id TEXT,table_name TEXT,row_json TEXT);").unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("p/a-file");
    std::fs::create_dir(root.path().join("p")).unwrap();
    let bytes = vec![42u8; 65536];
    std::fs::write(&path, &bytes).unwrap();
    conn.execute(
        "INSERT INTO attachments VALUES('a','p','p/a-file',?,?, 'file')",
        params![bytes.len() as i64, digest(&bytes)],
    )
    .unwrap();
    let before = database_size(&conn).unwrap();
    migrate_up_to(&conn, root.path(), before + 4096).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(attachment(&conn, "p", "a").unwrap().is_none());
    assert_eq!(database_size(&conn).unwrap(), before);
    migrate(&conn, root.path()).unwrap();
    assert_eq!(attachment(&conn, "p", "a").unwrap(), Some(bytes));
    assert!(!path.exists());
}
