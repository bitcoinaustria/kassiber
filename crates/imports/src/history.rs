//! Durable file-import receipts inherit the book's encryption setting.
//! Public projections include only receipt identifiers, dates and counts.
use super::*;
use kassiber_envelope::set;
use kassiber_store::{evidence, optional};
use kassiber_wallets::inbox::trace::Trace;
use rusqlite::{params, OptionalExtension};

fn store_error(e: kassiber_store::Error) -> AppError {
    AppError::new(e.code, e.message)
}

fn present(conn: &Connection) -> Result<bool, AppError> {
    optional::present(conn, optional::IMPORT_HISTORY).map_err(store_error)
}

fn changed() -> AppError {
    refused("changed_since")
}

// Bind both the book and the ordered, typed before-images. Never use a
// persisted SQL statement. The write trace supplies only quoted identifiers.
fn checksum(lock: &WriteLock<'_>, undo: &Undo) -> Result<[u8; 32], AppError> {
    let mut digest = Sha256::new();
    digest.update(b"import-history-v1");
    for key in [&undo.book.0, &undo.book.1, &undo.id] {
        hash(&mut digest, &Sql::Text(key.clone()));
    }
    digest.update(undo.settled);
    bind_rows(
        lock,
        &mut digest,
        "import_history_changes",
        "profile_id=? AND history_id=?",
        [&undo.book.1, &undo.id],
    )?;
    Ok(digest.finalize().into())
}

pub fn record(
    lock: &WriteLock<'_>,
    profile: &str,
    trace: &Trace,
    before: &Connection,
) -> Result<Option<String>, AppError> {
    let changes = trace.changes(lock, before)?.ok_or_else(changed)?;
    let Some(undo) = Undo::settle(lock, profile, changes)? else {
        return Ok(None);
    };
    optional::ensure(lock, optional::IMPORT_HISTORY).map_err(store_error)?;
    let count = |table: &str, added: bool| {
        undo.changes
            .iter()
            .filter(|c| &*c.table == table && matches!(c.kind, Kind::Inserted) == added)
            .count() as i64
    };
    let quiet = undo.quiet();
    lock.execute("INSERT INTO import_history(profile_id,id,instance,created_at,quiet,runs,inserted,modified,settled,checksum)
        VALUES(?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?,?,?,?,?,x'')",
        params![profile,undo.id,undo.book.0,quiet,count("import_batches",true),count("transactions",true),count("transactions",false),undo.settled.as_slice()]).map_err(database_error)?;
    {
        let mut insert=lock.prepare("INSERT INTO import_history_changes(profile_id,history_id,ordinal,table_name,original_rowid,action,column_name,prior,batch_id)
            VALUES(?,?,?,?,?,?,?,?,?)").map_err(database_error)?;
        let mut at = 0_i64;
        for change in &undo.changes {
            let name = &*change.table;
            let batch: Option<String> =
                if name == "import_batches" && matches!(change.kind, Kind::Inserted) {
                    Some(
                        lock.query_row(
                            "SELECT id FROM import_batches WHERE rowid=? AND profile_id=?",
                            params![change.rowid, profile],
                            |r| r.get(0),
                        )
                        .map_err(database_error)?,
                    )
                } else {
                    None
                };
            let mut add =
                |action: &str, column: Option<&str>, value: &Sql| -> Result<(), AppError> {
                    insert
                        .execute(params![
                            profile,
                            undo.id,
                            at,
                            name,
                            change.rowid,
                            action,
                            column,
                            value,
                            batch
                        ])
                        .map_err(database_error)?;
                    at += 1;
                    Ok(())
                };
            match &change.kind {
                Kind::Inserted => add("insert", None, &Sql::Null)?,
                Kind::Updated(cols) | Kind::Deleted(cols) => {
                    let action = if matches!(change.kind, Kind::Updated(_)) {
                        "update"
                    } else {
                        "delete"
                    };
                    // Keep the wallet identity beside the old configuration. Moving
                    // a profile can renumber rows, even though its keys must still
                    // be removable from the copied history.
                    if name == "wallets"
                        && cols.iter().any(|(key, _)| key == "config_json")
                        && !cols.iter().any(|(key, _)| key == "id")
                    {
                        let id: String = before
                            .query_row(
                                "SELECT id FROM wallets WHERE rowid=? AND profile_id=?",
                                params![change.rowid, profile],
                                |r| r.get(0),
                            )
                            .map_err(database_error)?;
                        add(action, Some("id"), &Sql::Text(id))?;
                    }
                    for (column, value) in cols {
                        add(action, Some(column), value)?;
                    }
                }
            }
        }
    }
    lock.execute(
        "UPDATE import_history SET checksum=? WHERE profile_id=? AND id=?",
        params![checksum(lock, &undo)?.as_slice(), profile, undo.id],
    )
    .map_err(database_error)?;
    evidence::check_backup_size(lock).map_err(store_error)?;
    Ok((!quiet).then_some(undo.id))
}

fn read(
    lock: &WriteLock<'_>,
    profile: &str,
    id: &str,
    digest: &mut Sha256,
) -> Result<Undo, AppError> {
    let (instance, settled, expected, quiet): (String,Vec<u8>,Vec<u8>,bool)=lock.query_row(
        "SELECT instance,settled,checksum,quiet FROM import_history WHERE profile_id=? AND id=? AND undone_at IS NULL",
        [profile,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(database_error)?.ok_or_else(expired)?;
    let mut undo = Undo {
        id: id.to_owned(),
        book: (instance, profile.to_owned()),
        settled: settled.try_into().map_err(|_| changed())?,
        changes: vec![],
    };
    if expected.len() != 32
        || undo.book != book(lock, profile)?
        || checksum(lock, &undo)?.as_slice() != expected
    {
        return Err(changed());
    }
    digest.update(expected);
    let mut query = lock
        .prepare(
            "SELECT table_name,original_rowid,action,column_name,prior
           FROM import_history_changes WHERE profile_id=? AND history_id=? ORDER BY ordinal",
        )
        .map_err(database_error)?;
    let mut rows = query.query([profile, id]).map_err(database_error)?;
    while let Some(r) = rows.next().map_err(database_error)? {
        let table: String = r.get(0).map_err(database_error)?;
        let rowid: i64 = r.get(1).map_err(database_error)?;
        let action: String = r.get(2).map_err(database_error)?;
        if undo
            .changes
            .last()
            .is_none_or(|c| *c.table != table || c.rowid != rowid)
        {
            let kind = match action.as_str() {
                "insert" => Kind::Inserted,
                "update" => Kind::Updated(vec![]),
                "delete" => Kind::Deleted(vec![]),
                _ => return Err(changed()),
            };
            undo.changes.push(Change {
                table: table.into(),
                rowid,
                kind,
            });
        }
        let change = undo.changes.last_mut().ok_or_else(changed)?;
        if let Kind::Updated(cols) | Kind::Deleted(cols) = &mut change.kind {
            cols.push((
                r.get(3).map_err(database_error)?,
                r.get(4).map_err(database_error)?,
            ));
        }
    }
    if undo.changes.is_empty() || undo.quiet() != quiet {
        return Err(changed());
    }
    Ok(undo)
}

/// Preview executes the same guarded reversal as confirmation, then rolls
/// back the enclosing savepoint. Only the original inbox action can confirm
/// with its session receipt instead of a reviewed plan digest.
enum Mode<'a> {
    Preview,
    Confirm(&'a str),
    Inbox,
}
fn reverse(conn: &Connection, profile: &str, id: &str, mode: Mode<'_>) -> Result<Value, AppError> {
    let lock = WriteLock::begin(conn, "import_history_reverse").map_err(database_error)?;
    if !present(&lock)? {
        return Err(expired());
    }
    let sequence:i64=lock.query_row(
        "SELECT sequence FROM import_history WHERE profile_id=? AND id=? AND quiet=0 AND undone_at IS NULL",
        [profile,id],|r|r.get(0)
    ).optional().map_err(database_error)?.ok_or_else(expired)?;
    let ids:Vec<String>=lock.prepare(
        "SELECT id FROM import_history WHERE profile_id=? AND sequence>=? AND undone_at IS NULL ORDER BY sequence"
    ).and_then(|mut q|q.query_map(params![profile,sequence],|r|r.get(0))?.collect()).map_err(database_error)?;
    if ids.first().map(String::as_str) != Some(id) {
        return Err(changed());
    }
    let mut undos = vec![];
    let mut digest = Sha256::new();
    let version = crate::input_version(&lock, profile)?;
    digest.update(b"whole-import-preview-v1");
    digest.update(version.to_le_bytes());
    for name in &ids {
        let undo = read(&lock, profile, name, &mut digest)?;
        if !undos.is_empty() && !undo.quiet() {
            return Err(changed().with_details(dict([
                ("cause", s("changed_since")),
                ("blocker", s("newer_import")),
            ])));
        }
        undos.push(undo);
    }
    let digest: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Mode::Confirm(expected) = mode {
        if expected != digest {
            return Err(AppError::new(
                "rollback_plan_stale",
                "Preview this import again before undoing it.",
            ));
        }
    }
    let mut result = apply(&undos, &lock, profile)?;
    let originals = undos
        .iter()
        .flat_map(|u| &u.changes)
        .filter(|c| &*c.table == "import_originals" && matches!(c.kind, Kind::Inserted))
        .count();
    let removed = kassiber_envelope::get(&result, "removed")
        .cloned()
        .unwrap_or(Value::Null);
    let runs = undos
        .iter()
        .flat_map(|u| &u.changes)
        .filter(|c| &*c.table == "import_batches" && matches!(c.kind, Kind::Inserted))
        .count();
    set(&mut result, "runs", Value::from(runs as i64));
    set(&mut result, "transactions_to_delete", removed);
    set(
        &mut result,
        "import_originals_removed",
        Value::from(originals as i64),
    );
    set(&mut result, "input_version", Value::from(version));
    set(
        &mut result,
        "batch",
        dict([("id", s(format!("whole:{id}")))]),
    );
    set(&mut result, "whole_import", Value::Bool(true));
    set(&mut result, "plan_digest", s(digest));
    if matches!(mode, Mode::Preview) {
        lock.rollback().map_err(database_error)?;
    } else {
        for name in &ids {
            lock.execute(
                "DELETE FROM import_history_changes WHERE profile_id=? AND history_id=?",
                [profile, name],
            )
            .map_err(database_error)?;
            lock.execute("UPDATE import_history SET undone_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE profile_id=? AND id=?",[profile,name]).map_err(database_error)?;
        }
        lock.commit().map_err(|_| changed())?;
    }
    Ok(result)
}
pub(super) fn undo(conn: &Connection, profile: &str, id: &str) -> Result<Value, AppError> {
    reverse(conn, profile, id, Mode::Inbox)
}
pub(crate) fn rollback(
    conn: &Connection,
    profile: &str,
    id: &str,
    expected: Option<&str>,
) -> Result<Value, AppError> {
    reverse(
        conn,
        profile,
        id,
        expected.map_or(Mode::Preview, Mode::Confirm),
    )
}

pub(crate) fn reference(
    conn: &Connection,
    profile: &str,
    batch: &str,
) -> Result<Option<String>, AppError> {
    if !present(conn)? {
        return Ok(None);
    }
    conn.query_row("SELECT 'whole:'||h.id FROM import_history_changes c JOIN import_history h ON h.id=c.history_id AND h.profile_id=c.profile_id
        WHERE c.profile_id=? AND c.batch_id=? AND h.quiet=0 AND h.undone_at IS NULL AND length(h.checksum)=32 AND h.instance=(SELECT value FROM settings WHERE key='database_instance_id')",
        [profile,batch],|r|r.get(0)).optional().map_err(database_error)
}

/// Active batches already hold these details. Never retain another copy
/// after Undo or return directory names, even for a book moved across OSes.
fn sources(conn: &Connection, profile: &str, id: &str) -> rusqlite::Result<Value> {
    let mut query = conn.prepare_cached(
        "SELECT w.label, b.source_filename, b.first_row_at, b.last_row_at
         FROM import_history_changes c
         JOIN import_batches b ON b.id=c.batch_id AND b.profile_id=c.profile_id
         LEFT JOIN wallets w ON w.id=b.wallet_id AND w.profile_id=b.profile_id
         WHERE c.profile_id=? AND c.history_id=? AND c.batch_id IS NOT NULL
         ORDER BY c.ordinal LIMIT 3",
    )?;
    let items = query
        .query_map([profile, id], |row| {
            let filename = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            let basename = filename.rsplit(['/', '\\']).next().unwrap_or_default();
            Ok(dict([
                (
                    "label",
                    row.get::<_, Option<String>>(0)?.map_or(Value::Null, s),
                ),
                ("filename", s(basename)),
                (
                    "first_row_at",
                    row.get::<_, Option<String>>(2)?.map_or(Value::Null, s),
                ),
                (
                    "last_row_at",
                    row.get::<_, Option<String>>(3)?.map_or(Value::Null, s),
                ),
            ]))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::List(items))
}

/// Keyset pagination stays stable when another process imports a new file.
pub(crate) fn list(
    conn: &Connection,
    profile: &str,
    limit: i64,
    before: Option<&str>,
    include_sources: bool,
) -> Result<Value, AppError> {
    if !present(conn)? {
        return Ok(Value::List(vec![]));
    }
    let before = before
        .map(|name| name.strip_prefix("whole:").ok_or_else(expired))
        .transpose()?;
    let sql = "SELECT id,created_at,undone_at,runs,inserted,modified,
                    sequence=(SELECT max(sequence) FROM import_history
                               WHERE profile_id=?1 AND quiet=0 AND undone_at IS NULL)
                    AND length(checksum)=32 AND instance=(SELECT value FROM settings WHERE key='database_instance_id'),
                    quiet
               FROM import_history WHERE profile_id=?1
                AND (?2 IS NULL OR sequence<(SELECT sequence FROM import_history
                                              WHERE profile_id=?1 AND id=?2))
             ORDER BY sequence DESC LIMIT ?3";
    let mut query = conn.prepare(sql).map_err(database_error)?;
    let entries = query
        .query_map(params![profile, before, limit], |r| {
            let done: Option<String> = r.get(2)?;
            let available = r.get::<_, Option<bool>>(6)?.unwrap_or(false);
            let id: String = r.get(0)?;
            let mut item = dict([
                ("id", s(format!("whole:{id}"))),
                ("imported_at", s(r.get::<_, String>(1)?)),
                ("undone_at", done.map_or(Value::Null, s)),
                ("runs", Value::from(r.get::<_, i64>(3)?)),
                ("inserted", Value::from(r.get::<_, i64>(4)?)),
                ("modified", Value::from(r.get::<_, i64>(5)?)),
                ("can_preview", Value::Bool(available)),
                ("coverage_only", Value::Bool(r.get(7)?)),
            ]);
            if include_sources {
                set(&mut item, "sources", sources(conn, profile, &id)?);
            }
            Ok(item)
        })
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    Ok(Value::List(entries))
}
