//! Delete one book of the open set: its wallets, transactions, journals,
//! reports, evidence, saved chats and attachment files. The daemon has checked
//! the named book and the passphrase (`sensitive`) before this runs.
use super::*;
use std::collections::BTreeSet;
use std::fs;

/// The book `profile_id` names, for the confirmation: `(id, label)`.
pub fn target(conn: &Connection, args: &Value) -> Result<(String, String)> {
    let id = profile_desktop::required(
        args,
        "profile_id",
        "Book selection is missing.",
        "Choose the book to delete.",
    )?;
    let label = rows(conn, "SELECT label FROM profiles WHERE id=?", [&id])?
        .pop()
        .map(|p| text(&p, "label"))
        .ok_or_else(|| {
            AppError::new("not_found", "Book not found.")
                .with_hint("Refresh the books and choose an existing book.")
        })?;
    Ok((id, label))
}

/// The book's own files under `attachments`, those a reset parked for its
/// resync included. A path outside that folder, or one another book names
/// too, is never touched.
fn files(conn: &Connection, id: &str, root: &Path) -> Result<Vec<PathBuf>> {
    let mut named: Vec<(String, String)> = rows(
        conn,
        "SELECT profile_id,stored_relpath FROM attachments WHERE coalesce(stored_relpath,'')<>''",
        [],
    )?
    .iter()
    .map(|row| (text(row, "profile_id"), text(row, "stored_relpath")))
    .collect();
    named.extend(crate::book_reset::parked_attachment_owners(conn)?);
    let mut own = BTreeSet::new();
    let mut others = BTreeSet::new();
    for (profile, path) in named {
        let path =
            kassiber_paths::canonicalize_allow_missing(&root.join(path)).map_err(storage_error)?;
        if path.starts_with(root) {
            if profile == id { &mut own } else { &mut others }.insert(path);
        }
    }
    Ok(own.difference(&others).cloned().collect())
}

pub fn execute(conn: &Connection, args: &Value, attachments: &Path) -> Result<Value> {
    let tx = kassiber_store::write_transaction(conn).map_err(sql_error)?;
    let db = &*tx;
    let (id, label) = target(db, args)?;
    if get(args, "confirm_profile") != Some(&s(label.as_str())) {
        return Err(AppError::new(
            "stale_context",
            "The book changed. Review it again before deleting it.",
        ));
    }
    let ws = text(
        &one(db, "SELECT workspace_id FROM profiles WHERE id=?", [&id])?,
        "workspace_id",
    );
    let current = context::snapshot(db)?;
    let active = text(&current, "profile_id");
    // The open book stays open; deleting it opens another one, of its group first.
    let next = if active != id && !active.is_empty() {
        dict([
            ("id", s(active.as_str())),
            ("workspace_id", s(text(&current, "workspace_id"))),
        ])
    } else {
        rows(
            db,
            "SELECT id,workspace_id FROM profiles WHERE id<>?
             ORDER BY workspace_id=? DESC,created_at,id LIMIT 1",
            [&id, &ws],
        )?
        .pop()
        .ok_or_else(|| {
            AppError::new("last_book", "This is the only book in the set.")
                .with_hint("Delete the books set in Settings instead.")
        })?
    };
    sensitive::require_no_legacy(db, std::slice::from_ref(&id), "deleting this book")?;
    let root = kassiber_paths::canonicalize_allow_missing(attachments).map_err(storage_error)?;
    let paths = files(db, &id, &root)?;
    let removed = one(
        db,
        "SELECT (SELECT count(*) FROM wallets WHERE profile_id=?1) wallets,
                (SELECT count(*) FROM transactions WHERE profile_id=?1) transactions,
                (SELECT count(*) FROM attachments WHERE profile_id=?1) attachments",
        [&id],
    )?;
    let tables = separate::queries(db)?;
    separate::remove_original(db, &id, &ws, &tables, &next)?;
    // A group exists for its books: the last one takes it along.
    db.execute(
        "DELETE FROM workspaces WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM profiles WHERE workspace_id=?1)",
        [&ws],
    )
    .map_err(sql_error)?;
    tx.commit().map_err(sql_error)?;

    // Only after the commit: a file that stays behind is reported, never a book without files.
    let mut left = 0_i64;
    for path in &paths {
        if path.symlink_metadata().is_ok() && fs::remove_file(path).is_err() {
            left += 1;
        }
        let mut parent = path.parent();
        while let Some(dir) = parent.filter(|dir| *dir != root && dir.starts_with(&root)) {
            if fs::remove_dir(dir).is_err() {
                break;
            }
            parent = dir.parent();
        }
    }
    Ok(dict([
        ("deleted", Value::Bool(true)),
        (
            "profile",
            dict([("id", s(id.as_str())), ("label", s(label))]),
        ),
        ("removed", removed),
        ("files_left", Value::Int(left.into())),
        ("activeProfileId", get(&next, "id").unwrap().clone()),
        (
            "activeWorkspaceId",
            get(&next, "workspace_id").unwrap().clone(),
        ),
        ("activeChanged", Value::Bool(active == id)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_store::Book;

    fn args(id: &str, label: &str) -> Value {
        dict([("profile_id", s(id)), ("confirm_profile", s(label))])
    }

    fn fixture() -> (tempfile::TempDir, Book, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let book = Book::create(&home.path().join("data"), None).unwrap();
        book.connection()
            .execute_batch(
                "INSERT INTO workspaces VALUES('w','Group','2026'),('v','Other','2026');
            INSERT INTO profiles(id,workspace_id,label,created_at) VALUES
             ('a','w','One','2026'),('b','w','Two','2026'),('c','v','Three','2026');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
             ('wa','w','a','A','address','{}','2026'),('wb','w','b','B','address','{}','2026');
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,created_at)
            VALUES('ta','w','a','wa','fa','2026','in','BTC',1,'2026'),('tb','w','b','wb','fb','2026','in','BTC',2,'2026');
            INSERT INTO ai_chat_sessions(id,workspace_id,profile_id,title,created_at,updated_at) VALUES('chat','w','a','t','2026','2026');
            INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,label,stored_relpath,created_at) VALUES
             ('f1','w','a','ta','file','x','a/f1-invoice.pdf','2026'),('f2','w','b','tb','file','x','b/f2-invoice.pdf','2026'),
             ('f3','w','a','ta','file','x','../outside.pdf','2026');
            INSERT INTO settings VALUES('context_workspace','w'),('context_profile','a'),
             ('tax.rate_age.profile.a','45'),('tax.rate_age.profile.b','75');",
            )
            .unwrap();
        let root = home.path().join("attachments");
        for path in ["a/f1-invoice.pdf", "b/f2-invoice.pdf", "../outside.pdf"] {
            let path = root.join(path);
            fs::create_dir_all(root.join("a")).unwrap();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        (home, book, root)
    }

    fn exists(conn: &Connection, sql: &str) -> bool {
        conn.query_row(&format!("SELECT EXISTS({sql})"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_book_goes_with_every_row_and_its_own_files_only() {
        let (home, book, root) = fixture();
        let conn = book.connection();
        let done = execute(conn, &args("a", "One"), &root).unwrap();
        assert_eq!(get(&done, "activeChanged"), Some(&Value::Bool(true)));
        assert_eq!(get(&done, "activeProfileId"), Some(&s("b")));
        assert_eq!(get(&done, "files_left"), Some(&Value::Int(0.into())));
        // No table keeps a row of it, whatever tables exist.
        for table in rows(
            conn,
            "SELECT m.name FROM sqlite_master m WHERE m.type='table' AND EXISTS(SELECT 1 FROM pragma_table_info(m.name) WHERE name='profile_id')",
            [],
        )
        .unwrap()
        {
            let table = text(&table, "name");
            assert!(
                !exists(conn, &format!("SELECT 1 FROM {table} WHERE profile_id='a'")),
                "{table}"
            );
        }
        assert!(!exists(
            conn,
            "SELECT 1 FROM settings WHERE key LIKE '%.profile.a'"
        ));
        assert!(!root.join("a").exists());
        // The sibling, its file and a path outside the attachments stay.
        assert!(exists(conn, "SELECT 1 FROM transactions WHERE id='tb'"));
        assert!(exists(
            conn,
            "SELECT 1 FROM settings WHERE key='tax.rate_age.profile.b'"
        ));
        assert!(root.join("b/f2-invoice.pdf").exists());
        assert!(home.path().join("outside.pdf").exists());
    }

    #[test]
    fn files_a_reset_parked_go_too_and_shared_ones_stay() {
        let (_home, book, root) = fixture();
        let conn = book.connection();
        for name in ["a/parked.pdf", "a/shared.pdf"] {
            fs::write(root.join(name), "x").unwrap();
        }
        for (id, profile, path) in [
            ("p1", "a", "a/parked.pdf"),
            ("p2", "a", "a/shared.pdf"),
            ("p3", "b", "a/shared.pdf"),
        ] {
            let row = kassiber_pyjson::dumps(
                &dict([("id", s(id)), ("stored_relpath", s(path))]),
                &Default::default(),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO book_reset_parked_rows(workspace_id,profile_id,table_name,row_json,created_at)
                 VALUES('w',?1,'attachments',?2,'2026')",
                [profile, &row],
            )
            .unwrap();
        }
        execute(conn, &args("a", "One"), &root).unwrap();
        assert!(!root.join("a/parked.pdf").exists());
        assert!(root.join("a/shared.pdf").exists());
    }

    #[test]
    fn another_book_can_go_while_the_open_one_stays_and_the_last_never() {
        let (_home, book, root) = fixture();
        let conn = book.connection();
        assert_eq!(
            execute(conn, &args("c", "Wrong"), &root).unwrap_err().code,
            "stale_context"
        );
        let done = execute(conn, &args("c", "Three"), &root).unwrap();
        assert_eq!(get(&done, "activeChanged"), Some(&Value::Bool(false)));
        assert_eq!(get(&done, "activeProfileId"), Some(&s("a")));
        assert!(!exists(conn, "SELECT 1 FROM workspaces WHERE id='v'"));
        execute(conn, &args("b", "Two"), &root).unwrap();
        let last = execute(conn, &args("a", "One"), &root).unwrap_err();
        assert_eq!(last.code, "last_book");
        assert!(exists(conn, "SELECT 1 FROM transactions WHERE id='ta'"));
        assert!(root.join("a/f1-invoice.pdf").exists());
    }
}
