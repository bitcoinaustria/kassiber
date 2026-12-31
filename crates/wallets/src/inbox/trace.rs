//! What one confirmed Smart Import wrote, row by row, so that it can be taken
//! back whole. SQLite names every row a statement, a trigger or a cascade
//! touches; the snapshot the plan ran on has the same rows as they were.
//! The trace holds no value of a new row. The book saves the changes for Undo.
use super::super::{database_error, Connection};
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::{hooks::Action, types::Value as Sql, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// Tables that only repeat what the others say, or count changes. They are
/// built again, never restored.
pub fn derived(table: &str) -> bool {
    table == "profiles"
        || ["journal_", "chain_index_", "freshness_"]
            .iter()
            .any(|prefix| table.starts_with(prefix))
}

/// Where a row was: its table and rowid, in the order of the first change.
type Rows = Vec<(String, i64)>;

/// Records the rows this connection writes until [`Trace::stop`].
pub struct Trace {
    rows: Arc<Mutex<Rows>>,
    version: i64,
}

fn data_version(conn: &Connection) -> Result<i64, AppError> {
    conn.pragma_query_value(None, "data_version", |r| r.get(0))
        .map_err(database_error)
}

impl Trace {
    /// Start before the snapshot is taken.
    pub fn start(conn: &mut Connection) -> Result<Self, AppError> {
        let version = data_version(conn)?;
        let rows = Arc::new(Mutex::new(Rows::new()));
        let seen = rows.clone();
        conn.update_hook(Some(move |_: Action, database: &str, table: &str, row| {
            if database == "main" && !derived(table) {
                if let Ok(mut seen) = seen.lock() {
                    seen.push((table.to_owned(), row));
                }
            }
        }))
        .map_err(database_error)?;
        Ok(Self { rows, version })
    }

    pub fn stop(conn: &mut Connection) -> Result<(), AppError> {
        conn.update_hook(None::<fn(Action, &str, &str, i64)>)
            .map_err(database_error)
    }

    /// Transaction rows written by this import before journal reconciliation.
    pub fn transaction_rows(&self) -> Result<BTreeSet<i64>, AppError> {
        let rows = self
            .rows
            .lock()
            .map_err(|_| AppError::new("internal_error", "Could not record import changes."))?;
        Ok(rows
            .iter()
            .filter(|(table, _)| table == "transactions")
            .map(|(_, row)| *row)
            .collect())
    }

    /// The changes so far. `None` when another connection wrote since the
    /// snapshot, which then says nothing certain about the rows as they were.
    pub fn changes(
        &self,
        live: &Connection,
        before: &Connection,
    ) -> Result<Option<Vec<Change>>, AppError> {
        if data_version(live)? != self.version {
            return Ok(None);
        }
        let rows = self.rows.lock().map(|rows| rows.clone());
        let mut seen = BTreeSet::new();
        let mut names = BTreeMap::<String, Arc<str>>::new();
        // A first encrypted file import creates optional evidence tables
        // inside the write. They have no rows in the earlier snapshot.
        let mut existing = before
            .prepare("SELECT name FROM sqlite_master WHERE type='table'")
            .map_err(database_error)?;
        let existing = existing
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(database_error)?
            .collect::<Result<BTreeSet<_>, _>>()
            .map_err(database_error)?;
        let mut changes = Vec::new();
        let rows =
            rows.map_err(|_| AppError::new("internal_error", "Could not record import changes."))?;
        for (table, rowid) in rows {
            if !seen.insert((table.clone(), rowid)) {
                continue;
            }
            let was = if existing.contains(&table) {
                row(before, &table, rowid)?
            } else {
                None
            };
            let is = row(live, &table, rowid)?;
            let kind = match (was, is) {
                (None, None) => continue,
                (None, Some(_)) => Kind::Inserted,
                (Some(was), None) => Kind::Deleted(was),
                (Some(was), Some(is)) => {
                    let changed = |(was, is): (Column, Column)| (was != is).then_some(was);
                    let was: Vec<_> = was.into_iter().zip(is).filter_map(changed).collect();
                    if was.is_empty() {
                        continue;
                    }
                    Kind::Updated(was)
                }
            };
            let name = names
                .entry(table)
                .or_insert_with_key(|name| name[..].into());
            changes.push(Change {
                table: name.clone(),
                rowid,
                kind,
            });
        }
        Ok(Some(changes))
    }
}

pub type Column = (String, Sql);

pub enum Kind {
    Inserted,
    /// The columns that changed, as they were.
    Updated(Vec<Column>),
    Deleted(Vec<Column>),
}

pub struct Change {
    pub table: Arc<str>,
    pub rowid: i64,
    pub kind: Kind,
}

/// A schema table's name as an identifier.
pub fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn row(conn: &Connection, table: &str, rowid: i64) -> Result<Option<Vec<Column>>, AppError> {
    let mut statement = conn
        .prepare_cached(&format!("SELECT * FROM {} WHERE rowid=?", quote(table)))
        .map_err(database_error)?;
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    statement
        .query_row([rowid], |r| {
            (names.iter().enumerate())
                .map(|(at, name)| Ok((name.clone(), r.get(at)?)))
                .collect()
        })
        .optional()
        .map_err(database_error)
}
