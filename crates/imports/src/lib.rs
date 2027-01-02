//! File import-run listing and rollback, from `core/import_batches.py`.
//! Import parsers and observation insertion remain separate, unported services.
use std::collections::BTreeMap;

use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::{self, Connection, OptionalExtension, Row};
use kassiber_store::WriteLock;
use kassiber_wallets::{database_error, invalidate_journals};
use sha2::{Digest, Sha256};

pub mod undo;

/// Python's `max(1,min(int(limit or 50),200))`, including string zero (1)
/// versus numeric zero (50), Unicode decimal digits and arbitrary integers.
pub fn list_limit(value: Option<&Value>) -> Result<i64, AppError> {
    use kassiber_envelope::{truthy, type_name};
    let Some(value) = value.filter(|v| truthy(v)) else {
        return Ok(50);
    };
    let integer = match value {
        Value::Int(n) => n.clone(),
        Value::Bool(b) => i64::from(*b).into(),
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(AppError::new(
                    "internal_error",
                    if f.is_nan() {
                        "cannot convert float NaN to integer"
                    } else {
                        "cannot convert float infinity to integer"
                    },
                ));
            }
            return Ok((*f as i64).clamp(1, 200));
        }
        Value::Str(text) => {
            let parsed = text
                .as_str()
                .map(kassiber_pytext::parse_int)
                .unwrap_or(Err(kassiber_pytext::NumberError::Invalid));
            parsed.map_err(|error| AppError::new("internal_error", match error {
                kassiber_pytext::NumberError::Invalid => format!("invalid literal for int() with base 10: {}",kassiber_pytext::repr_py(text)),
                kassiber_pytext::NumberError::TooManyDigits(n) => format!("Exceeds the limit (4300 digits) for integer string conversion: value has {n} digits; use sys.set_int_max_str_digits() to increase the limit"),
            }))?
        }
        other => {
            return Err(AppError::new(
                "internal_error",
                format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                type_name(other)
            ),
            ))
        }
    };
    Ok(if integer < 1.into() {
        1
    } else if integer > 200.into() {
        200
    } else {
        i64::try_from(integer).expect("bounded")
    })
}

/// Operations expose only run identities and redacted projections to transports.
pub enum Operation {
    History {
        /// Only for the local desktop, never set from a tool argument.
        include_sources: bool,
        before: Option<String>,
        profile_id: String,
        limit: Value,
    },
    List {
        profile_id: String,
        wallet: Option<String>,
        limit: Value,
    },
    Plan {
        profile_id: String,
        batch: String,
    },
    /// `input_version(conn, profile_id)`: the profile's journal input
    /// version, which assistant plans and handoffs are bound to.
    InputVersion {
        profile_id: String,
    },
    Rollback {
        profile_id: String,
        batch: String,
        plan_digest: String,
    },
}

/// Execute against a connection admitted by the real store. Rollback has its own
/// savepoint, so a failed cascade or invalidation cannot leave partial writes.
pub fn execute(conn: &Connection, operation: Operation) -> Result<Value, AppError> {
    match operation {
        Operation::History {
            profile_id,
            limit,
            before,
            include_sources,
        } => undo::history::list(
            conn,
            &profile_id,
            list_limit(Some(&limit))?,
            before.as_deref(),
            include_sources,
        ),
        Operation::Plan { profile_id, batch } if batch.starts_with("whole:") => {
            undo::history::rollback(conn, &profile_id, &batch[6..], None)
        }
        Operation::Rollback {
            profile_id,
            batch,
            plan_digest,
        } if batch.starts_with("whole:") => {
            undo::history::rollback(conn, &profile_id, &batch[6..], Some(&plan_digest))
        }
        Operation::List {
            profile_id,
            wallet,
            limit,
        } => {
            let wallet_id = wallet
                .map(|w| kassiber_wallets::resolve(conn, &profile_id, &w).map(|w| w.id))
                .transpose()?;
            list(
                conn,
                &profile_id,
                wallet_id.as_deref(),
                list_limit(Some(&limit))?,
            )
        }
        Operation::Plan { profile_id, batch } => plan(conn, &profile_id, &batch),
        Operation::InputVersion { profile_id } => {
            Ok(Value::from(input_version(conn, &profile_id)?))
        }
        Operation::Rollback {
            profile_id,
            batch,
            plan_digest,
        } => rollback(conn, &profile_id, &batch, &plan_digest),
    }
}

/// `_input_version(conn, profile_id)`.
fn input_version(conn: &Connection, profile_id: &str) -> Result<i64, AppError> {
    let version: Option<Option<i64>> = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id = ?",
            [profile_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(database_error)?;
    Ok(version.flatten().unwrap_or(0))
}

struct Batch {
    id: String,
    wallet_id: Option<String>,
    source_format: String,
    source_filename: Option<String>,
    column_map: Option<String>,
    imported_at: String,
    inserted: i64,
    updated: i64,
    skipped: i64,
}

impl Batch {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let raw: Option<String> = row.get("column_map_json")?;
        Ok(Self {
            id: row.get("id")?,
            wallet_id: row.get("wallet_id")?,
            source_format: row.get("source_format")?,
            source_filename: row.get("source_filename")?,
            column_map: raw,
            imported_at: row.get("imported_at")?,
            inserted: row.get::<_, Option<i64>>("rows_inserted")?.unwrap_or(0),
            updated: row.get::<_, Option<i64>>("rows_updated")?.unwrap_or(0),
            skipped: row.get::<_, Option<i64>>("rows_skipped")?.unwrap_or(0),
        })
    }

    fn wasabi(&self) -> bool {
        self.source_format == "wasabi_bundle"
    }

    fn payload(&self, conn: &Connection, profile: &str, remaining: i64) -> Result<Value, AppError> {
        let column_map = match self.column_map.as_deref().map(kassiber_pytext::loads) {
            Some(Ok(value)) => value,
            Some(Err(error))
                if matches!(error.kind, kassiber_pytext::JsonErrorKind::TooDeep { .. }) =>
            {
                return Err(AppError::new("internal_error", error.to_string()));
            }
            _ => Value::Null,
        };
        let mut payload = dict([
            ("id", s(self.id.as_str())),
            (
                "wallet_id",
                self.wallet_id.as_deref().map_or(Value::Null, s),
            ),
            ("source_format", s(self.source_format.as_str())),
            (
                "source_filename",
                self.source_filename.as_deref().map_or(Value::Null, s),
            ),
            ("column_map", column_map),
            ("imported_at", s(self.imported_at.as_str())),
            ("rows_inserted", Value::from(self.inserted)),
            ("rows_updated", Value::from(self.updated)),
            ("rows_skipped", Value::from(self.skipped)),
            ("rows_present", Value::from(remaining)),
            // A run that created nothing (a re-import) has nothing to roll back.
            (
                "rolled_back",
                Value::Bool(self.inserted > 0 && remaining == 0),
            ),
        ]);
        if let Some(reference) = undo::history::reference(conn, profile, &self.id)? {
            kassiber_envelope::set(&mut payload, "whole_import", s(reference));
        }
        if remaining > 0 {
            if let Some(review) = kassiber_wallets::file_import::legacy::review(
                conn,
                profile,
                &self.source_format,
                &self.id,
            )? {
                kassiber_envelope::set(&mut payload, "import_review", review);
            }
        }
        Ok(payload)
    }
}

fn batch(conn: &Connection, profile: &str, reference: &str) -> Result<Batch, AppError> {
    conn.query_row(
        "SELECT * FROM import_batches WHERE profile_id=? AND id=?",
        [profile, reference],
        Batch::read,
    )
    .optional()
    .map_err(database_error)?
    .ok_or_else(|| {
        AppError::new("not_found", format!("Import batch not found: {reference}"))
            .with_hint("Run `imports list` to see this book's import runs.")
    })
}

fn list(
    conn: &Connection,
    profile: &str,
    wallet: Option<&str>,
    limit: i64,
) -> Result<Value, AppError> {
    let limit = if limit == 0 { 50 } else { limit }.clamp(1, 200);
    let mut stmt = conn.prepare("SELECT b.*,(SELECT COUNT(*) FROM import_batch_transactions bt WHERE bt.batch_id=b.id) AS rows_present
        FROM import_batches b WHERE b.profile_id=?1 AND (?2 IS NULL OR b.wallet_id=?2) ORDER BY b.imported_at DESC,b.id DESC LIMIT ?3").map_err(database_error)?;
    let batches = stmt
        .query_map(rusqlite::params![profile, wallet, limit], |row| {
            Ok((Batch::read(row)?, row.get::<_, i64>("rows_present")?))
        })
        .map_err(database_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(database_error)?;
    let payloads = batches
        .into_iter()
        .map(|(batch, remaining)| batch.payload(conn, profile, remaining))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Value::List(payloads))
}

// Quote schema-owned identifiers, including unusual user-created table names.
fn quote(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn primary_key(conn: &Connection, table: &str) -> Result<Option<String>, AppError> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({})", quote(table)))
        .map_err(database_error)?;
    let keys = stmt
        .query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, i64>(5)?)))
        .map_err(database_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(database_error)?
        .into_iter()
        .filter(|(_, pk)| *pk != 0)
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    Ok((keys.len() == 1).then(|| keys[0].clone()))
}

/// Match Python's insertion-ordered, bounded FK fixpoint. Each table has one OR
/// predicate so a pair reachable through both legs is counted only once.
fn cascade_predicates(conn: &Connection) -> Result<Vec<(String, String)>, AppError> {
    let tables = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .map_err(database_error)?
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(database_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(database_error)?;
    let mut edges = Vec::new();
    for table in tables {
        let mut stmt = conn
            .prepare(&format!("PRAGMA foreign_key_list({})", quote(&table)))
            .map_err(database_error)?;
        let foreign_keys = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .map_err(database_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(database_error)?;
        let mut links = Vec::new();
        for (parent, column, key, on_delete) in foreign_keys {
            if on_delete.to_uppercase() != "CASCADE" {
                continue;
            }
            let key = match key.filter(|s| !s.is_empty()) {
                Some(key) => Some(key),
                None => primary_key(conn, &parent)?,
            };
            if let Some(key) = key {
                links.push((column, parent, key));
            }
        }
        if !links.is_empty() {
            edges.push((table, links));
        }
    }
    let mut resolved = BTreeMap::from([(
        "transactions".to_owned(),
        "id IN (SELECT id FROM temp._import_rollback_ids)".to_owned(),
    )]);
    let mut order = Vec::new();
    for _ in 0..6 {
        let mut changed = false;
        for (table, links) in &edges {
            if matches!(table.as_str(), "transactions" | "import_batch_transactions") {
                continue;
            }
            let usable = links
                .iter()
                .filter(|(_, parent, _)| parent != table && resolved.contains_key(parent))
                .collect::<Vec<_>>();
            if usable.is_empty() {
                continue;
            }
            let predicate = usable
                .into_iter()
                .map(|(column, parent, key)| {
                    format!(
                        "{} IN (SELECT {} FROM {} WHERE {})",
                        quote(column),
                        quote(key),
                        quote(parent),
                        resolved[parent]
                    )
                })
                .collect::<Vec<_>>()
                .join(" OR ");
            if resolved.get(table) != Some(&predicate) {
                if !resolved.contains_key(table) {
                    order.push(table.clone());
                }
                resolved.insert(table.clone(), predicate);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(order
        .into_iter()
        .map(|table| {
            let predicate = resolved.remove(&table).expect("resolved path");
            (table, predicate)
        })
        .collect())
}

/// Include the actual records, so replacing or editing an attachment with
/// the same count invalidates the plan too. Only fixed-size hashes are
/// sorted in memory. No row contents are returned to the caller.
fn bind_rows(
    conn: &WriteLock<'_>,
    scope: &mut Sha256,
    table: &str,
    predicate: &str,
    params: impl rusqlite::Params,
) -> Result<i64, AppError> {
    use rusqlite::types::ValueRef;
    let mut statement = conn
        .prepare(&format!("SELECT * FROM {} WHERE {predicate}", quote(table)))
        .map_err(database_error)?;
    let columns = statement.column_count();
    let mut rows = statement.query(params).map_err(database_error)?;
    let mut hashes = Vec::new();
    while let Some(row) = rows.next().map_err(database_error)? {
        let mut hash = Sha256::new();
        for i in 0..columns {
            match row.get_ref(i).map_err(database_error)? {
                ValueRef::Null => hash.update([0]),
                ValueRef::Integer(n) => {
                    hash.update([1]);
                    hash.update(n.to_le_bytes());
                }
                ValueRef::Real(n) => {
                    hash.update([2]);
                    hash.update(n.to_le_bytes());
                }
                value @ (ValueRef::Text(bytes) | ValueRef::Blob(bytes)) => {
                    hash.update([if matches!(value, ValueRef::Text(_)) {
                        3
                    } else {
                        4
                    }]);
                    hash.update((bytes.len() as u64).to_le_bytes());
                    hash.update(bytes);
                }
            }
        }
        hashes.push(hash.finalize());
    }
    let count = hashes.len() as i64;
    if count > 0 {
        hashes.sort_unstable();
        scope.update((table.len() as u64).to_le_bytes());
        scope.update(table.as_bytes());
        scope.update(count.to_le_bytes());
        for hash in hashes {
            scope.update(hash);
        }
    }
    Ok(count)
}

// Evaluate before deleting the run. Only siblings that will have no surviving
// members lose file coverage. Preview and UPDATE use the same predicate.
const REIMPORT_RANGES: &str = "id <> ?1 AND (profile_id, wallet_id, file_sha256) =
    (SELECT profile_id, wallet_id, file_sha256 FROM import_batches WHERE id=?1)
    AND (first_row_at IS NOT NULL OR last_row_at IS NOT NULL OR rows_read IS NOT NULL)
    AND NOT EXISTS (SELECT 1 FROM import_batch_transactions bt
                    WHERE bt.batch_id=import_batches.id
                    AND bt.transaction_id NOT IN (SELECT id FROM temp._import_rollback_ids))";

/// The coins Wasabi reported for the wallet of a Wasabi run. They describe the
/// history the run brought, so they go with it; the next read lists them again.
const WASABI_COINS: &str = "backend_name='wasabi' AND backend_kind='wasabi_bundle' AND wallet_id=
    (SELECT wallet_id FROM import_batches WHERE id=?)";

// Evaluate while the batch still exists. Shared copies and unrelated
// orphans must survive. Use exactly the same set for preview and deletion.
const LAST_ORIGINALS: &str = "(profile_id,sha256) IN
    (SELECT profile_id,sha256 FROM import_sources WHERE batch_id=?1)
    AND NOT EXISTS (SELECT 1 FROM import_sources s WHERE s.batch_id<>?1
        AND s.profile_id=import_originals.profile_id AND s.sha256=import_originals.sha256)";

struct RollbackScope {
    removed: Value,
    detached: i64,
    checkpoints: i64,
    ranges: i64,
    coins: i64,
    originals: i64,
    digest: String,
}

impl RollbackScope {
    fn with_effects(self, mut payload: Value, staged: i64) -> Value {
        kassiber_envelope::set(&mut payload, "also_removed", self.removed);
        kassiber_envelope::set(
            &mut payload,
            "journals_invalidated",
            Value::Bool(staged != 0),
        );
        for (key, count) in [
            ("custody_legs_detached", self.detached),
            ("checkpoint_attachments_detached", self.checkpoints),
            ("reimport_ranges_cleared", self.ranges),
            ("wasabi_coins_cleared", self.coins),
            ("import_originals_removed", self.originals),
        ] {
            if count > 0 {
                kassiber_envelope::set(&mut payload, key, Value::from(count));
            }
        }
        payload
    }
}

fn rollback_scope(
    conn: &WriteLock<'_>,
    row: &Batch,
    staged: i64,
    version: i64,
) -> Result<RollbackScope, AppError> {
    let batch = row.id.as_str();
    let mut scope = Sha256::new();
    scope.update(b"import-rollback-v1");
    scope.update(version.to_le_bytes());
    bind_rows(conn, &mut scope, "import_batches", "id=?", [batch])?;
    bind_rows(
        conn,
        &mut scope,
        "import_batch_transactions",
        "batch_id=?",
        [batch],
    )?;
    let mut counts = Vec::new();
    let mut detached = 0;
    let mut checkpoints = 0;
    let mut ranges = 0;
    let mut coins = 0;
    let mut originals = 0;
    if kassiber_store::optional::present(conn, kassiber_store::optional::IMPORT_EVIDENCE)
        .map_err(|e| AppError::new(e.code, e.message))?
    {
        for table in ["import_sources", "import_evidence_links"] {
            bind_rows(conn, &mut scope, table, "batch_id=?", [batch])?;
        }
        originals = bind_rows(
            conn,
            &mut scope,
            "import_originals",
            LAST_ORIGINALS,
            [batch],
        )?;
    }
    if staged != 0 {
        bind_rows(
            conn,
            &mut scope,
            "transactions",
            "id IN (SELECT id FROM temp._import_rollback_ids)",
            [],
        )?;
        for (table, predicate) in cascade_predicates(conn)? {
            let count = bind_rows(conn, &mut scope, &table, &predicate, [])?;
            if count != 0 {
                if table == "attachments" {
                    // The checkpoint survives ON DELETE SET NULL. Bind the
                    // exact evidence links to the same confirmation as the file.
                    checkpoints = bind_rows(
                        conn,
                        &mut scope,
                        "balance_checkpoints",
                        &format!("attachment_id IN (SELECT id FROM attachments WHERE {predicate})"),
                        [],
                    )?;
                }
                counts.push((table, Value::from(count)));
            }
        }
        if row.wasabi() {
            coins = bind_rows(conn, &mut scope, "wallet_utxos", WASABI_COINS, [batch])?;
            bind_rows(
                conn,
                &mut scope,
                "wallet_utxo_refreshes",
                WASABI_COINS,
                [batch],
            )?;
        }
        // SET NULL preserves the historical anchor but retracts the live
        // link. These legs survive, so keep them out of deletion counts.
        detached = bind_rows(
            conn,
            &mut scope,
            "custody_component_legs",
            "transaction_id IN (SELECT id FROM temp._import_rollback_ids)",
            [],
        )?;
        ranges = bind_rows(conn, &mut scope, "import_batches", REIMPORT_RANGES, [batch])?;
    }
    let digest = scope
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(RollbackScope {
        removed: dict(counts),
        detached,
        checkpoints,
        ranges,
        coins,
        originals,
        digest,
    })
}

fn with_staged<T>(
    conn: &Connection,
    batch: &str,
    run: impl FnOnce(i64) -> Result<T, AppError>,
) -> Result<T, AppError> {
    conn.execute_batch("DROP TABLE IF EXISTS temp._import_rollback_ids;CREATE TEMP TABLE _import_rollback_ids(id TEXT PRIMARY KEY)").map_err(database_error)?;
    let result = (|| {
        conn.execute("INSERT OR IGNORE INTO temp._import_rollback_ids(id) SELECT transaction_id FROM import_batch_transactions WHERE batch_id=?",[batch]).map_err(database_error)?;
        let staged = conn
            .query_row("SELECT COUNT(*) FROM temp._import_rollback_ids", [], |r| {
                r.get(0)
            })
            .map_err(database_error)?;
        run(staged)
    })();
    let cleaned = conn
        .execute_batch("DROP TABLE IF EXISTS temp._import_rollback_ids")
        .map_err(database_error);
    let result = result?;
    cleaned?;
    Ok(result)
}

fn plan(conn: &Connection, profile: &str, reference: &str) -> Result<Value, AppError> {
    let lock = WriteLock::begin(conn, "import_run_plan").map_err(database_error)?;
    let row = batch(&lock, profile, reference)?;
    let version = input_version(&lock, profile)?;
    let result = with_staged(&lock, &row.id, |staged| {
        use kassiber_transactions::metadata::{guard_replacements, Removal};
        guard_replacements(&lock, profile, Removal::Batch(&row.id))?;
        let scope = rollback_scope(&lock, &row, staged, version)?;
        let payload = dict([
            ("batch", row.payload(&lock, profile, staged)?),
            ("transactions_to_delete", Value::from(staged)),
        ]);
        let digest = s(scope.digest.as_str());
        let mut preview = scope.with_effects(payload, staged);
        kassiber_envelope::set(&mut preview, "input_version", Value::from(version));
        kassiber_envelope::set(&mut preview, "plan_digest", digest);
        Ok(preview)
    })?;
    lock.commit().map_err(database_error)?;
    Ok(result)
}

fn rollback(
    conn: &Connection,
    profile: &str,
    reference: &str,
    expected: &str,
) -> Result<Value, AppError> {
    let lock = WriteLock::begin(conn, "import_run_rollback").map_err(database_error)?;
    let result = {
        let conn = lock.conn();
        let row = batch(conn, profile, reference)?;
        let (staged, scope) = with_staged(conn, &row.id, |staged| {
            use kassiber_transactions::metadata::{guard_replacements, Removal};
            guard_replacements(&lock, profile, Removal::Batch(&row.id))?;
            let scope = rollback_scope(&lock, &row, staged, input_version(conn, profile)?)?;
            if scope.digest != expected {
                return Err(AppError::new(
                    "rollback_plan_stale",
                    "The import run or its dependent data changed since the preview.",
                )
                .with_hint(
                    "Preview the rollback again and review all effects before confirming.",
                ));
            }
            if scope.ranges > 0 {
                conn.execute(
                    &format!("UPDATE import_batches SET first_row_at=NULL, last_row_at=NULL, rows_read=NULL WHERE {REIMPORT_RANGES}"),
                    [&row.id],
                )
                .map_err(database_error)?;
            }
            if staged != 0 && row.wasabi() {
                for table in ["wallet_utxos", "wallet_utxo_refreshes"] {
                    conn.execute(
                        &format!("DELETE FROM {table} WHERE {WASABI_COINS}"),
                        [&row.id],
                    )
                    .map_err(database_error)?;
                }
            }
            conn.execute(
                "DELETE FROM transactions WHERE id IN (SELECT id FROM temp._import_rollback_ids)",
                [],
            )
            .map_err(database_error)?;
            Ok((staged, scope))
        })?;
        if scope.originals > 0 {
            let hashes = conn
                .prepare(&format!(
                    "SELECT sha256 FROM import_originals WHERE {LAST_ORIGINALS}"
                ))
                .map_err(database_error)?
                .query_map([&row.id], |r| r.get::<_, String>(0))
                .map_err(database_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(database_error)?;
            conn.execute("DELETE FROM import_sources WHERE batch_id=?", [&row.id])
                .map_err(database_error)?;
            for hash in hashes {
                conn.execute(
                    "DELETE FROM import_originals WHERE profile_id=? AND sha256=?",
                    [profile, &hash],
                )
                .map_err(database_error)?;
            }
        }
        conn.execute("DELETE FROM import_batches WHERE id=?", [&row.id])
            .map_err(database_error)?;
        if staged != 0 {
            invalidate_journals(conn, profile)?;
        }
        let receipt = dict([
            ("id", s(row.id)),
            ("source_format", s(row.source_format)),
            (
                "source_filename",
                row.source_filename.map_or(Value::Null, s),
            ),
            ("wallet_id", row.wallet_id.map_or(Value::Null, s)),
            ("rolled_back", Value::Bool(true)),
            ("transactions_deleted", Value::from(staged)),
        ]);
        scope.with_effects(receipt, staged)
    };
    lock.commit().map_err(database_error)?;
    Ok(result)
}

#[cfg(test)]
mod tests;
