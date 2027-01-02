//! Reverse a file import in one transaction, newest first. The book keeps
//! the prior values. A later dependency prevents reversal.
#[path = "history.rs"]
pub mod history;

use crate::bind_rows;
use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::{self, params_from_iter, types::Value as Sql, Connection};
use kassiber_store::WriteLock;
use kassiber_wallets::inbox::trace::{derived, quote, row, Change, Kind};
use kassiber_wallets::{database_error, invalidate_journals};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Only the inbox that applied this import can use its quick Undo.
/// A saved receipt from history requires a new preview and confirmation.
#[derive(Default)]
pub struct Undos(BTreeSet<String>);

impl Undos {
    pub fn remember(&mut self, id: &str) {
        self.0.insert(id.to_owned());
    }

    pub fn undo(&mut self, conn: &Connection, profile: &str, id: &str) -> Result<Value, AppError> {
        if !self.0.contains(id) {
            return Err(expired());
        }
        let result = history::undo(conn, profile, id)?;
        self.0.remove(id);
        Ok(result)
    }
}

/// One recorded import, including all its file runs.
struct Undo {
    id: String,
    book: (String, String),
    changes: Vec<Change>,
    /// The rows it wrote and their dependencies at the end of the import.
    settled: [u8; 32],
}

fn refused(cause: &'static str) -> AppError {
    let (message, hint) = match cause {
        "expired" => (
            "This import can no longer be undone here.",
            "Open the source's imports to roll back a single run.",
        ),
        _ => (
            "Something in the book has changed since this import, so it was not undone.",
            "Nothing was changed. Open the source's imports to roll back a single run.",
        ),
    };
    AppError::new("inbox_undo_unavailable", message)
        .with_hint(hint)
        .with_details(dict([("cause", s(cause))]))
}

fn expired() -> AppError {
    refused("expired")
}

/// The database and the profile, so a record never meets another book.
fn book(conn: &Connection, profile: &str) -> Result<(String, String), AppError> {
    let instance = conn
        .query_row(
            "SELECT value FROM settings WHERE key='database_instance_id'",
            [],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    Ok((instance, profile.to_owned()))
}

/// What the journals fill in by themselves, whenever they run.
const PRICE: [&str; 4] = [
    "fiat_rate",
    "fiat_value",
    "fiat_rate_exact",
    "fiat_value_exact",
];

fn automatic(columns: &[(String, Sql)]) -> bool {
    let value = |name: &str| columns.iter().find(|(key, _)| key == name).map(|(_, v)| v);
    let empty = |name: &&str| matches!(value(name), None | Some(Sql::Null));
    matches!(value("fiat_price_source"), Some(Sql::Text(source)) if source == "rates_cache")
        || PRICE.iter().all(empty)
}

fn hash(scope: &mut Sha256, value: &Sql) {
    let (tag, bytes) = match value {
        Sql::Null => (0, vec![]),
        Sql::Integer(n) => (1, n.to_le_bytes().to_vec()),
        Sql::Real(n) => (2, n.to_le_bytes().to_vec()),
        Sql::Text(text) => (3, text.as_bytes().to_vec()),
        Sql::Blob(bytes) => (4, bytes.clone()),
    };
    scope.update([tag]);
    scope.update((bytes.len() as u64).to_le_bytes());
    scope.update(bytes);
}

/// Every foreign key to one of the tables whose new rows others can rest on.
fn references(conn: &Connection) -> Result<Vec<(String, String, String)>, AppError> {
    let query = "SELECT m.name, f.\"from\", f.\"table\" FROM sqlite_master m
        JOIN pragma_foreign_key_list(m.name) f
        WHERE m.type='table' AND f.\"table\" IN ('transactions','wallets','import_batches','tags')
        ORDER BY 1,2,3";
    conn.prepare(query)
        .and_then(|mut found| {
            found
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .map_err(database_error)
}

const IDS: &str = "temp._inbox_undo_ids";

fn state(lock: &WriteLock<'_>, profile: &str, changes: &[Change]) -> Result<[u8; 32], AppError> {
    let mut scope = Sha256::new();
    scope.update(b"inbox-undo-v1");
    lock.execute_batch(&format!(
        "DROP TABLE IF EXISTS {IDS};
         CREATE TEMP TABLE _inbox_undo_ids(parent TEXT, id TEXT, PRIMARY KEY(parent,id));"
    ))
    .map_err(database_error)?;
    for change in changes {
        scope.update(change.table.as_bytes());
        scope.update(change.rowid.to_le_bytes());
        let Some(columns) = row(lock, &change.table, change.rowid)? else {
            scope.update([0]);
            continue;
        };
        scope.update([1]);
        // A source keeps its history under another name.
        let named = &*change.table == "wallets";
        let priced = &*change.table == "transactions" && automatic(&columns);
        for (name, value) in &columns {
            let price = name.starts_with("pricing_")
                || name.starts_with("fiat_") && name != "fiat_currency";
            match value {
                _ if priced && price || named && name == "label" => scope.update([5]),
                value => hash(&mut scope, value),
            }
            if name == "id" && matches!(change.kind, Kind::Inserted) {
                lock.execute(
                    &format!("INSERT OR IGNORE INTO {IDS} VALUES(?,?)"),
                    rusqlite::params![&*change.table, value],
                )
                .map_err(database_error)?;
            }
        }
    }
    for (table, column, parent) in references(lock)? {
        if derived(&table) {
            continue;
        }
        let of = format!(
            "{} IN (SELECT id FROM {IDS} WHERE parent='{parent}')",
            quote(&column)
        );
        if table == "transactions" {
            // Only which ones: their own values were compared above, and the
            // journals may price them at any time.
            let ids: Vec<String> = lock
                .prepare(&format!(
                    "SELECT id FROM transactions WHERE {of} ORDER BY id"
                ))
                .and_then(|mut found| found.query_map([], |r| r.get(0))?.collect())
                .map_err(database_error)?;
            ids.iter().for_each(|id| scope.update(id.as_bytes()));
        } else {
            bind_rows(lock, &mut scope, &table, &of, [])?;
        }
    }
    // A later journal refresh may find a new connection to an imported
    // transaction. The edit points to the source only through copy_of.
    bind_rows(
        lock,
        &mut scope,
        "transaction_edit_fields",
        "event_id IN (SELECT id FROM transaction_edit_events
                      WHERE profile_id=? AND reason IN (?,?))
         AND EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(diff_json) THEN diff_json END,'$.copy_of') j
                     JOIN temp._inbox_undo_ids i ON i.parent='transactions' AND i.id=j.value)",
        [profile, kassiber_wallets::CARRY_REASON, kassiber_wallets::KIND_REASON],
    )?;
    // A later file was compared with these rows, and a later sync of a wallet
    // they are in may have skipped what they already said.
    // API runs can omit movements represented by a tax tool or a mapped
    // table in another wallet. A run with zero inserts still matters.
    let files = "profile_id=? AND (COALESCE(source_filename,'')<>'' OR
        (source_format='json' AND EXISTS (
            SELECT 1 FROM transactions t JOIN temp._inbox_undo_ids i
                ON i.parent='transactions' AND i.id=t.id
            JOIN wallets w ON w.id=t.wallet_id
            LEFT JOIN import_batch_transactions bt ON bt.transaction_id=t.id
            LEFT JOIN import_batches b ON b.id=bt.batch_id
            WHERE w.kind IN ('cointracking','blockpit') OR b.source_format='generic_ledger'
               OR b.source_format GLOB 'history_*')))";
    bind_rows(lock, &mut scope, "import_batches", files, [profile])?;
    let configured: Vec<String> = lock
        .prepare(&format!(
            "SELECT id||coalesce(config_json,'') FROM wallets WHERE id IN (
               SELECT wallet_id FROM transactions t JOIN {IDS} i
                 ON i.parent='transactions' AND i.id=t.id) ORDER BY id"
        ))
        .and_then(|mut found| found.query_map([], |r| r.get(0))?.collect())
        .map_err(database_error)?;
    configured
        .iter()
        .for_each(|row| scope.update(row.as_bytes()));
    lock.execute_batch(&format!("DROP TABLE {IDS}"))
        .map_err(database_error)?;
    Ok(scope.finalize().into())
}

impl Undo {
    /// Whether the import brought nothing: such a run only notes what its
    /// file covers.
    fn quiet(&self) -> bool {
        self.changes.iter().all(|change| {
            matches!(
                &*change.table,
                "import_batches" | "import_sources" | "import_originals" | "import_evidence_links"
            )
        })
    }

    /// Capture the import under the writer lock. `None` when it wrote nothing.
    fn settle(
        conn: &Connection,
        profile: &str,
        changes: Vec<Change>,
    ) -> Result<Option<Self>, AppError> {
        if changes.is_empty() {
            return Ok(None);
        }
        let lock = WriteLock::begin(conn, "inbox_undo_settle").map_err(database_error)?;
        let settled = state(&lock, profile, &changes)?;
        let id = lock
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
            .map_err(database_error)?;
        let book = book(&lock, profile)?;
        lock.rollback().map_err(database_error)?;
        Ok(Some(Self {
            id,
            book,
            changes,
            settled,
        }))
    }
}

/// Explain one concrete dependency only after the guarded comparison
/// failed. Do not copy any edited value, note or audit diff into the error.
fn changed_dependency(
    conn: &Connection,
    profile: &str,
    rows: &BTreeSet<i64>,
    imported_edits: &BTreeSet<i64>,
) -> Result<AppError, AppError> {
    let mut query = conn
        .prepare(
            "SELECT t.rowid, e.rowid, t.id, f.field
         FROM transaction_edit_events e JOIN transactions t ON t.id=e.transaction_id
         JOIN transaction_edit_fields f ON f.event_id=e.id
         WHERE e.profile_id=?1 AND t.profile_id=?1 ORDER BY e.rowid DESC",
        )
        .map_err(database_error)?;
    let mut events = query.query([profile]).map_err(database_error)?;
    while let Some(event) = events.next().map_err(database_error)? {
        if rows.contains(&event.get(0).map_err(database_error)?)
            && !imported_edits.contains(&event.get(1).map_err(database_error)?)
        {
            let field: String = event.get(3).map_err(database_error)?;
            let blocker = if field.starts_with("fiat_") || field.starts_with("pricing_") {
                "price_edit"
            } else {
                "transaction_edit"
            };
            return Ok(refused("changed_since").with_details(dict([
                ("cause", s("changed_since")),
                ("blocker", s(blocker)),
                (
                    "transaction_id",
                    s(event.get::<_, String>(2).map_err(database_error)?),
                ),
            ])));
        }
    }
    Ok(refused("changed_since"))
}

/// Restores the book as it was before the first of `undos`, newest first. The
/// caller runs the journals afterwards.
fn apply(undos: &[Undo], conn: &Connection, profile: &str) -> Result<Value, AppError> {
    let lock = WriteLock::begin(conn, "inbox_undo").map_err(database_error)?;
    let here = book(&lock, profile)?;
    // A pair the import made is a custody component, which only a purge can
    // remove.
    let purge = |sql: &str| lock.execute(sql, [profile]).map_err(database_error);
    let mut counts = BTreeMap::<&str, i64>::new();
    // The journals are built again below. Without these, which name their
    // transactions without an index, each deleted row would search them all.
    for table in [
        "journal_quantity_postings",
        "journal_custody_decisions",
        "journal_custody_economic_relations",
    ] {
        purge(&format!("DELETE FROM {table} WHERE profile_id=?"))?;
    }
    for undo in undos.iter().rev() {
        if undo.book != here {
            return Err(expired());
        }
        // Whether a held row counts goes with the row.
        let wrote = |table: &str| -> BTreeSet<i64> {
            let new = undo
                .changes
                .iter()
                .filter(|change| &*change.table == table && matches!(change.kind, Kind::Inserted));
            new.map(|change| change.rowid).collect()
        };
        let (rows, edits) = (wrote("transactions"), wrote("transaction_edit_events"));
        let withdrawn = kassiber_transactions::metadata::withdraw_answers(
            &lock,
            profile,
            &rows,
            &edits,
            kassiber_wallets::COPY_REASON,
        )?;
        *counts.entry("restored").or_default() += withdrawn.restored;
        *counts.entry("answers").or_default() += withdrawn.answered;
        purge(
            "INSERT OR IGNORE INTO custody_component_purge_authorizations(profile_id) VALUES(?)",
        )?;
        unlink(&lock, profile, &rows, &wrote("custody_components"))?;
        if state(&lock, profile, &undo.changes)? != undo.settled {
            return Err(changed_dependency(&lock, profile, &rows, &edits)?);
        }
        lock.execute_batch("PRAGMA defer_foreign_keys=ON")
            .map_err(database_error)?;
        for change in undo.changes.iter().rev() {
            restore(&lock, change)?;
            let removed = matches!(change.kind, Kind::Inserted);
            match &*change.table {
                "transactions" if removed => *counts.entry("removed").or_default() += 1,
                "transactions" => *counts.entry("restored").or_default() += 1,
                "wallets" if removed => *counts.entry("wallets_removed").or_default() += 1,
                _ => {}
            }
        }
        purge("DELETE FROM custody_component_purge_authorizations WHERE profile_id=?")?;
    }
    invalidate_journals(&lock, profile)?;
    lock.commit().map_err(|_| refused("changed_since"))?;
    let count = |key| Value::from(counts.get(key).copied().unwrap_or_default());
    let mut result = dict([
        ("removed", count("removed")),
        ("restored", count("restored")),
        ("wallets_removed", count("wallets_removed")),
    ]);
    if counts.get("answers").is_some_and(|n| *n > 0) {
        kassiber_envelope::set(
            &mut result,
            "also_removed",
            dict([("review_answers", count("answers"))]),
        );
    }
    Ok(result)
}

/// Removes the links the journals made by the user's own rule with these rows
/// since, such as a transfer of a held row that counts now. One the user made
/// or changed stays, and stands in the way.
fn unlink(
    lock: &WriteLock<'_>,
    profile: &str,
    rows: &BTreeSet<i64>,
    made: &BTreeSet<i64>,
) -> Result<(), AppError> {
    let linked: Vec<(i64, String, i64)> = lock
        .prepare(
            "SELECT DISTINCT c.rowid,c.id,t.rowid FROM custody_components c
             JOIN custody_component_transaction_memberships m ON m.component_id=c.id
             JOIN transactions t ON t.id=m.transaction_id
             WHERE c.profile_id=?1
               AND EXISTS (SELECT 1 FROM custody_component_economic_terms e
                           WHERE e.component_id=c.id AND e.review_source='rule_auto')
               AND NOT EXISTS (SELECT 1 FROM custody_components other
                               WHERE other.lineage_id=c.lineage_id AND other.id<>c.id)",
        )
        .and_then(|mut found| {
            found
                .query_map([profile], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .map_err(database_error)?;
    for (component, id, row) in linked {
        if rows.contains(&row) && !made.contains(&component) {
            for sql in [
                "DELETE FROM custody_authored_evidence_snapshots
                 WHERE subject_kind='custody_component' AND subject_id=?",
                "DELETE FROM custody_components WHERE id=?",
            ] {
                lock.execute(sql, [&id]).map_err(database_error)?;
            }
        }
    }
    Ok(())
}

/// Puts one row back.
fn restore(lock: &WriteLock<'_>, change: &Change) -> Result<(), AppError> {
    let table = quote(&change.table);
    let rowid = Sql::Integer(change.rowid);
    let (sql, values) = match &change.kind {
        Kind::Inserted => (format!("DELETE FROM {table} WHERE rowid=?"), vec![rowid]),
        Kind::Updated(columns) => {
            let set: Vec<_> = columns
                .iter()
                .map(|(name, _)| format!("{}=?", quote(name)))
                .collect();
            let mut values: Vec<_> = columns.iter().map(|(_, v)| v.clone()).collect();
            values.push(rowid);
            let set = set.join(",");
            (format!("UPDATE {table} SET {set} WHERE rowid=?"), values)
        }
        Kind::Deleted(columns) => {
            let names: Vec<_> = columns.iter().map(|(name, _)| quote(name)).collect();
            let marks = vec!["?"; columns.len() + 1].join(",");
            let mut values = vec![rowid];
            values.extend(columns.iter().map(|(_, v)| v.clone()));
            let names = names.join(",");
            let sql = format!("INSERT INTO {table}(rowid,{names}) VALUES({marks})");
            (sql, values)
        }
    };
    // A rule of the schema that forbids it means others rest on the row.
    lock.prepare_cached(&sql)
        .and_then(|mut statement| statement.execute(params_from_iter(values)))
        .map_err(|_| refused("changed_since"))?;
    Ok(())
}
