use super::{
    dict, empty, field, integer, json, or_text, put, redact, s, truthy, Queue, Result, Value,
    TERMINAL,
};
use crate::publication::wallet::Sources;
use kassiber_envelope::{
    redaction::{redact_operational_text, redact_operational_value},
    AppError,
};
use kassiber_store::rusqlite::{self, params, Connection};
use kassiber_store::WriteLock;
use sha2::{Digest, Sha256};

/// Bark history can be published by both a direct sync and a freshness job.
/// Track only successful reads, since progress writes also touch these rows.
#[derive(Clone)]
pub(crate) struct BarkRead {
    profile: String,
    wallet: String,
    direct: Option<[u8; 32]>,
    native: Option<[u8; 32]>,
    restart: bool,
}

impl BarkRead {
    pub(crate) fn capture(conn: &Connection, profile: &str, wallet: &str) -> Result<Self> {
        let mut query = conn
            .prepare(
                "SELECT source_key,last_success_at,checkpoint_json,julianday(last_success_at)
                 FROM freshness_source_states
                 WHERE profile_id=?1 AND last_success_at IS NOT NULL
                   AND source_key IN ('onchain_wallet:'||?2, 'btcpay_wallet:'||?2)
                 ORDER BY source_key",
            )
            .map_err(crate::database_error)?;
        let mut rows = query
            .query([profile, wallet])
            .map_err(crate::database_error)?;
        let mut native = None;
        let mut direct = None;
        let mut native_time = None;
        let mut direct_time = None;
        while let Some(row) = rows.next().map_err(crate::database_error)? {
            let instant: Option<f64> = row.get(3).map_err(crate::database_error)?;
            let mut hash = Sha256::new();
            for index in 1..3 {
                let value = row
                    .get_ref(index)
                    .map_err(crate::database_error)?
                    .as_bytes()
                    .map_err(|_| AppError::new("internal_error", "Invalid Bark checkpoint"))?;
                hash.update(value.len().to_le_bytes());
                hash.update(value);
            }
            if row
                .get::<_, String>(0)
                .map_err(crate::database_error)?
                .starts_with("onchain_wallet:")
            {
                direct = Some(hash.finalize().into());
                direct_time = Some(instant);
            } else {
                native = Some(hash.finalize().into());
                native_time = instant;
            }
        }
        Ok(Self {
            profile: profile.to_owned(),
            wallet: wallet.to_owned(),
            direct,
            native,
            restart: direct_time.is_some_and(|time| time.is_none() || time >= native_time),
        })
    }

    /// Incremental reads carry unvisited pages forward. They cannot start
    /// from a native checkpoint superseded by a direct read or tied with it.
    pub(crate) fn resume(read: Option<&Self>, mut checkpoint: Value) -> Value {
        if read.is_some_and(|read| read.restart) {
            // Invoice hydration has its own cursor, independent of wallet movements.
            super::remove(&mut checkpoint, "btcpay_pages");
            super::remove(&mut checkpoint, "btcpay_pagination");
        }
        checkpoint
    }

    /// A concurrent conversion can also supersede a Lightning ledger after
    /// it imported payments and before it publishes its sync metadata.
    pub(super) fn guards(result: &Value) -> bool {
        use kassiber_chain::btcpay::payment_methods as methods;
        if field(field(result, "freshness_checkpoint"), "payment_method_id")
            == &s(methods::BARK_PAYMENT_METHOD_ID)
        {
            return true;
        }
        field(result, "source_mode") == &s(crate::btcpay::ledger::SOURCE_MODE)
            && matches!(field(result, "payment_method_ids"), Value::List(ids) if ids.iter().any(|id| {
                let id = or_text(id);
                id == methods::BARK_PAYMENT_METHOD_ID || methods::ledger_group(&id).as_deref() == Some("lightning")
            }))
    }

    pub(crate) fn check(&self, lock: &WriteLock<'_>) -> Result<()> {
        let current = Self::capture(lock, &self.profile, &self.wallet)?;
        if current.direct != self.direct || current.native != self.native {
            return Err(AppError::new(
                "source_changed",
                "Bark wallet history changed during refresh",
            )
            .with_hint("Sync the wallet again."));
        }
        Ok(())
    }

    // Keep an obsolete job visible, but do not give it a second veto over
    // exports when a successful direct read covered this exact wallet.
    fn superseded(&self, lock: &WriteLock<'_>) -> Result<bool> {
        let current = Self::capture(lock, &self.profile, &self.wallet)?;
        if !current.restart || current.direct == self.direct {
            return Ok(false);
        }
        lock.query_row(
            "SELECT EXISTS(SELECT 1 FROM freshness_source_states s
             JOIN wallets w ON w.profile_id=s.profile_id AND w.id=?2
             WHERE s.profile_id=?1 AND s.source_key='onchain_wallet:'||?2
               AND s.source_type='onchain_wallet' AND s.blocking_reports=0
               AND (s.status='fresh' OR (s.status='paused' AND s.paused=1
                    AND (s.stale_reason IS NULL OR s.stale_reason='paused')))
               AND julianday(s.last_success_at) IS NOT NULL
               AND CASE WHEN json_valid(w.config_json) AND json_valid(s.checkpoint_json) THEN
                 json_extract(w.config_json,'$.sync_source')='btcpay'
                 AND json_extract(w.config_json,'$.payment_method_id')='BTC-ARK'
                 AND coalesce(json_extract(w.config_json,'$.source_mode'),'')!='payments'
                 AND json_extract(s.checkpoint_json,'$.payment_method_id')='BTC-ARK'
                 AND json_extract(s.checkpoint_json,'$.backend.kind')='btcpay'
                 AND json_extract(s.checkpoint_json,'$.backend.name')=json_extract(w.config_json,'$.backend')
                 AND json_extract(s.checkpoint_json,'$.store_id')=json_extract(w.config_json,'$.store_id')
                 AND json_type(s.checkpoint_json,'$.btcpay_pages')='object' END)",
            [&self.profile, &self.wallet], |r| r.get(0),
        ).map_err(crate::database_error)
    }

    pub(crate) fn write<T>(
        conn: &Connection,
        name: &'static str,
        read: Option<&Self>,
        apply: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let lock = WriteLock::begin(conn, name).map_err(crate::database_error)?;
        if let Some(read) = read {
            read.check(&lock)?;
        }
        let value = apply()?;
        lock.commit().map_err(crate::database_error)?;
        Ok(value)
    }
}

pub enum Failure {
    App(AppError),
    Database(rusqlite::Error),
    Unexpected { message: String, class: String },
}

impl From<AppError> for Failure {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}
impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

pub trait Handler {
    fn supports(&self, job_type: &str) -> bool;
    /// The user did not start this run.
    fn unattended(&self) -> bool {
        false
    }
    fn prefetch(
        &mut self,
        _conn: &Connection,
        _jobs: &[Value],
        _observer: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        Ok(())
    }
    fn run(
        &mut self,
        conn: &mut Connection,
        job: &Value,
        progress: &mut Progress<'_>,
    ) -> std::result::Result<Value, Failure>;
    /// `_wallets_sync_payload`'s direct `sync_wallet` when the freshness run
    /// produced nothing: the rows, or `None` when this handler has no route.
    fn direct_sync(
        &mut self,
        _conn: &mut Connection,
        _action: &crate::sync::Sync,
        _sources: &mut dyn Sources,
    ) -> Result<Option<Vec<Value>>> {
        Ok(None)
    }
}

pub struct Progress<'a> {
    job: Value,
    pub(super) bark_read: Option<BarkRead>,
    pub(super) sources: &'a mut dyn Sources,
    observer: &'a mut dyn FnMut(&Value) -> Result<()>,
}

pub(super) fn begin(conn: &Connection) -> Result<()> {
    if conn.is_autocommit() {
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(crate::database_error)?;
    }
    Ok(())
}
pub(super) fn commit(conn: &Connection) -> Result<()> {
    if !conn.is_autocommit() {
        conn.execute_batch("COMMIT")
            .map_err(crate::database_error)?;
    }
    Ok(())
}
pub(super) fn rollback(conn: &Connection) -> Result<()> {
    if !conn.is_autocommit() {
        conn.execute_batch("ROLLBACK")
            .map_err(crate::database_error)?;
    }
    Ok(())
}
fn removed() -> AppError {
    AppError::new("state_not_ready", "Freshness job disappeared")
}
fn is_removed(error: &AppError) -> bool {
    error == &removed()
}

impl Progress<'_> {
    pub fn check(&self, conn: &Connection) -> Result<()> {
        check_job(conn, &or_text(field(&self.job, "id")))
    }

    pub fn emit(&mut self, conn: &Connection, value: &Value) -> Result<()> {
        self.check(conn)?;
        // An event inside a caller's transaction persists with it.
        let owned = conn.is_autocommit();
        begin(conn)?;
        Queue::new(conn, self.sources).progress(&self.job, value)?;
        let mut event = dict(
            [
                "job_id",
                "job_type",
                "source_key",
                "source_type",
                "source_label",
            ]
            .map(|key| {
                (
                    key,
                    field(&self.job, if key == "job_id" { "id" } else { key }).clone(),
                )
            }),
        );
        if let Value::Dict(pairs) = redact(value) {
            for (key, value) in pairs {
                put(&mut event, &super::key_text(&key), value);
            }
        }
        (self.observer)(&event)?;
        if owned {
            commit(conn)?;
        }
        Ok(())
    }
}

pub(super) fn check_job(conn: &Connection, id: &str) -> Result<()> {
    let row = super::first(
        conn,
        "SELECT cancel_requested,status FROM freshness_jobs WHERE id=?",
        [id],
    )?
    .ok_or_else(removed)?;
    if truthy(field(&row, "cancel_requested")) || field(&row, "status") == &s("cancelled") {
        return Err(AppError::new("cancelled", "Freshness job was cancelled"));
    }
    Ok(())
}

pub fn retry_time(seconds: i64) -> Result<String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| AppError::new("internal_error", "Invalid system time"))?
        .as_secs();
    kassiber_chain::format_unix_time((now as i64).saturating_add(seconds.max(0)))
        .ok_or_else(|| AppError::new("internal_error", "Invalid freshness retry time"))
}

fn backoff(job: &Value, busy: bool) -> Result<i64> {
    let attempts = integer(field(job, "attempts"))?
        .max(if busy { 1 } else { 0 })
        .saturating_add(i64::from(!busy));
    let base = 30_i64
        .saturating_mul(
            1_i64
                .checked_shl((attempts - 1).clamp(0, 10) as u32)
                .unwrap_or(i64::MAX),
        )
        .min(21600);
    let seed = format!(
        "{}{}:{attempts}",
        if busy { "database-busy:" } else { "" },
        or_text(field(job, "id"))
    );
    let digest = Sha256::digest(seed.as_bytes());
    let jitter = u16::from_be_bytes([digest[0], digest[1]]) as i64 % ((base / 4).min(300) + 1);
    Ok(base + jitter)
}

fn retry(
    error: &AppError,
    job: &Value,
    clock: &dyn Fn(i64) -> Result<String>,
) -> Result<(Option<String>, Option<String>)> {
    let details = error.details.as_ref().unwrap_or(&Value::Null);
    let after = if truthy(field(details, "retry_after_seconds")) {
        field(details, "retry_after_seconds")
    } else {
        field(details, "retry_after")
    };
    if !matches!(after, Value::Null) {
        if let Ok(seconds) = integer(after) {
            let reason = if truthy(field(details, "retry_reason")) {
                or_text(field(details, "retry_reason"))
            } else {
                "retry-after".into()
            };
            return Ok((Some(clock(seconds)?), Some(reason)));
        }
    }
    if error.message.to_lowercase().contains("429") || error.code.to_lowercase().contains("rate") {
        return Ok((
            Some(clock(backoff(job, false)?)?),
            Some("exponential-backoff".into()),
        ));
    }
    Ok((None, None))
}

fn wrap(conn: &Connection, job: &Value, failure: Failure) -> Result<AppError> {
    match failure {
        Failure::App(error) => Ok(error),
        Failure::Unexpected { message, class } => {
            let message = if message.is_empty() {
                class.rsplit('.').next().unwrap_or(&class).to_owned()
            } else {
                message
            };
            Ok(AppError::new("freshness_job_failed", message)
                .retryable(true)
                .with_details(dict([("error_class", s(class))])))
        }
        Failure::Database(error) => {
            let mut details = empty();
            if let rusqlite::Error::SqliteFailure(code, _) = &error {
                let name = match code.extended_code.get() {
                    5 => "SQLITE_BUSY",
                    6 => "SQLITE_LOCKED",
                    261 => "SQLITE_BUSY_RECOVERY",
                    517 => "SQLITE_BUSY_SNAPSHOT",
                    773 => "SQLITE_BUSY_TIMEOUT",
                    262 => "SQLITE_LOCKED_SHAREDCACHE",
                    518 => "SQLITE_LOCKED_VTAB",
                    1 => "SQLITE_ERROR",
                    19 => "SQLITE_CONSTRAINT",
                    787 => "SQLITE_CONSTRAINT_FOREIGNKEY",
                    1555 => "SQLITE_CONSTRAINT_PRIMARYKEY",
                    1811 => "SQLITE_CONSTRAINT_TRIGGER",
                    2067 => "SQLITE_CONSTRAINT_UNIQUE",
                    _ => "",
                };
                let class =
                    match code.code {
                        rusqlite::ErrorCode::ConstraintViolation
                        | rusqlite::ErrorCode::TypeMismatch => "sqlite3.IntegrityError",
                        rusqlite::ErrorCode::TooBig => "sqlite3.DataError",
                        rusqlite::ErrorCode::InternalMalfunction
                        | rusqlite::ErrorCode::NotFound => "sqlite3.InternalError",
                        rusqlite::ErrorCode::ApiMisuse
                        | rusqlite::ErrorCode::ParameterOutOfRange => "sqlite3.ProgrammingError",
                        rusqlite::ErrorCode::OutOfMemory => "builtins.MemoryError",
                        rusqlite::ErrorCode::DatabaseCorrupt
                        | rusqlite::ErrorCode::NotADatabase
                        | rusqlite::ErrorCode::AuthorizationForStatementDenied => {
                            "sqlite3.DatabaseError"
                        }
                        _ => "sqlite3.OperationalError",
                    };
                put(&mut details, "error_class", s(class));
                put(
                    &mut details,
                    "sqlite_error_code",
                    Value::from(code.extended_code.get()),
                );
                if !name.is_empty() {
                    put(&mut details, "sqlite_error_name", s(name));
                }
                if matches!(
                    code.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) {
                    rollback(conn)?;
                    put(
                        &mut details,
                        "retry_after_seconds",
                        Value::from(backoff(job, true)?),
                    );
                    put(&mut details, "retry_reason", s("database-busy"));
                    return Ok(AppError::new("database_busy","The local database is busy; this freshness job will retry automatically.").with_hint("No action is required unless retries continue after other Kassiber work finishes.").retryable(true).with_details(details));
                }
            }
            Ok(AppError::new("freshness_job_failed", error.to_string())
                .retryable(true)
                .with_details(details))
        }
    }
}

impl Queue<'_> {
    fn running(&mut self, job: &Value) -> Result<Value> {
        let now = self.sources.now();
        self.conn.execute("UPDATE freshness_jobs SET status='running',phase='discovery',attempts=attempts+1,started_at=COALESCE(started_at,?),updated_at=? WHERE id=? AND status IN ('queued','rate_limited')",params![now,now,or_text(field(job,"id"))]).map_err(crate::database_error)?;
        self.progress(job, &dict([("phase", s("discovery"))]))?;
        self.job(&or_text(field(job, "id")))
    }

    fn success(&mut self, job: &Value, result: &Value) -> Result<Value> {
        let redacted = redact(result);
        let state = self
            .state(
                &or_text(field(job, "profile_id")),
                &or_text(field(job, "source_key")),
            )?
            .unwrap_or_else(empty);
        let checkpoint = match field(result, "freshness_checkpoint") {
            value @ Value::Dict(_) => value,
            _ => field(&state, "checkpoint"),
        };
        let now = self.sources.now();
        let count = self.conn.execute("UPDATE freshness_jobs SET status='done',phase='done',result_json=?,finished_at=?,updated_at=? WHERE id=?",params![json(&redacted)?,now,now,or_text(field(job,"id"))]).map_err(crate::database_error)?;
        if count == 0 {
            return Err(removed());
        }
        let partial = truthy(field(&redacted, "partial_success"));
        let mut state = Self::state_input(job, if partial { "partially_stale" } else { "fresh" });
        for (key, value) in [
            (
                "stale_reason",
                if partial {
                    s("partial_success")
                } else {
                    Value::Null
                },
            ),
            (
                "blocking_reports",
                Value::Bool(truthy(field(&redacted, "blocking_reports"))),
            ),
            ("retry_count", Value::from(0)),
            ("last_success_at", s(now)),
            ("last_phase", s("done")),
            ("progress", dict([("phase", s("done"))])),
            ("checkpoint", checkpoint.clone()),
        ] {
            put(&mut state, key, value);
        }
        self.upsert(&state)?;
        self.job(&or_text(field(job, "id")))
    }

    fn error(
        &mut self,
        job: &Value,
        error: &AppError,
        clock: &dyn Fn(i64) -> Result<String>,
        superseded: bool,
    ) -> Result<Value> {
        let (cooldown, reason) = retry(error, job, clock)?;
        let now = self.sources.now();
        let code = if error.code.is_empty() {
            "freshness_job_failed"
        } else {
            &error.code
        };
        let payload = redact(&dict([
            ("code", s(code)),
            ("message", s(redact_operational_text(&error.message))),
            (
                "hint",
                error
                    .hint
                    .as_ref()
                    .map_or(Value::Null, |v| s(redact_operational_text(v))),
            ),
            ("retryable", Value::Bool(error.retryable)),
            (
                "details",
                error
                    .details
                    .as_ref()
                    .map_or(Value::Null, redact_operational_value),
            ),
            (
                "rate_limited_until",
                cooldown.as_ref().map_or(Value::Null, |v| s(v.as_str())),
            ),
        ]));
        let status = if cooldown.is_some() {
            "rate_limited"
        } else {
            "error"
        };
        let count = self.conn.execute("UPDATE freshness_jobs SET status=?,phase='error',error_json=?,cooldown_until=?,run_after=?,finished_at=CASE WHEN ? IS NULL THEN ? ELSE finished_at END,updated_at=? WHERE id=?",params![status,json(&payload)?,cooldown,cooldown,cooldown,now,now,or_text(field(job,"id"))]).map_err(crate::database_error)?;
        if count == 0 {
            return Err(removed());
        }
        let mut state = Self::state_input(
            job,
            if cooldown.is_some() {
                "rate_limited"
            } else {
                "failed"
            },
        );
        for (key, value) in [
            ("stale_reason", s(code)),
            (
                "blocking_reports",
                Value::Bool(!superseded && field(job, "job_type") != &s("wallet_graph_references")),
            ),
            (
                "rate_limited_until",
                cooldown.as_ref().map_or(Value::Null, |v| s(v.as_str())),
            ),
            (
                "cooldown_reason",
                reason.as_ref().map_or(Value::Null, |v| s(v.as_str())),
            ),
            ("retry_count", field(job, "attempts").clone()),
            ("last_error_at", s(now)),
            ("last_error_code", s(code)),
            (
                "last_error_message",
                s(redact_operational_text(&error.message)),
            ),
            ("last_phase", s("error")),
            ("progress", dict([("phase", s("error"))])),
        ] {
            put(&mut state, key, value);
        }
        self.note(job, &state)?;
        self.job(&or_text(field(job, "id")))
    }
}

pub fn run_job(
    conn: &mut Connection,
    id: &str,
    sources: &mut dyn Sources,
    handler: &mut dyn Handler,
    observer: &mut dyn FnMut(&Value) -> Result<()>,
    clock: &dyn Fn(i64) -> Result<String>,
    missing_ok: bool,
) -> Result<Option<Value>> {
    let job = match Queue::new(conn, sources).job(id) {
        Err(error) if missing_ok && error.code == "not_found" => return Ok(None),
        result => result?,
    };
    let result = (|| {
        if TERMINAL.contains(&or_text(field(&job, "status")).as_str()) {
            return Ok(job);
        }
        let kind = or_text(field(&job, "job_type"));
        if !handler.supports(&kind) {
            return Err(AppError::new(
                "config_error",
                format!("No freshness handler is configured for '{kind}'"),
            ));
        }
        begin(conn)?;
        let job = Queue::new(conn, sources).running(&job)?;
        commit(conn)?;
        let mut progress = Progress {
            job: job.clone(),
            bark_read: None,
            sources,
            observer,
        };
        let outcome = progress.check(conn).map_err(Failure::App).and_then(|()| {
            if kind == "btcpay_wallet_source" {
                progress.bark_read = Some(BarkRead::capture(
                    conn,
                    &or_text(field(&job, "profile_id")),
                    &or_text(field(field(&job, "payload"), "wallet_id")),
                )?);
            }
            let value = handler.run(conn, &job, &mut progress)?;
            progress.check(conn)?;
            Ok(value)
        });
        let result = match outcome {
            Ok(value) => {
                let read = progress
                    .bark_read
                    .as_ref()
                    .filter(|_| BarkRead::guards(&value));
                let mut queue = Queue::new(conn, progress.sources);
                let value = if truthy(&value) { value } else { empty() };
                if let Some(read) = read {
                    // The handler committed its import before returning. A direct
                    // sync could have superseded that read in the meantime.
                    let lock = WriteLock::begin(conn, "bark_publication")
                        .map_err(crate::database_error)?;
                    let result = match read.check(&lock) {
                        Ok(()) => queue.success(&job, &value)?,
                        Err(error) => queue.error(
                            &job,
                            &error,
                            clock,
                            error.code == "source_changed" && read.superseded(&lock)?,
                        )?,
                    };
                    lock.commit().map_err(crate::database_error)?;
                    result
                } else {
                    begin(conn)?;
                    queue.success(&job, &value)?
                }
            }
            Err(Failure::App(error))
                if is_removed(&error)
                    && super::first(conn, "SELECT id FROM freshness_jobs WHERE id=?", [id])?
                        .is_none() =>
            {
                return Err(error)
            }
            Err(Failure::App(error)) if error.code == "cancelled" => {
                begin(conn)?;
                Queue::new(conn, progress.sources).cancelled(&job)?
            }
            Err(failure) => {
                let error = wrap(conn, &job, failure)?;
                let lock =
                    WriteLock::begin(conn, "freshness_error").map_err(crate::database_error)?;
                let superseded = error.code == "source_changed"
                    && progress
                        .bark_read
                        .as_ref()
                        .map(|read| read.superseded(&lock))
                        .transpose()?
                        .unwrap_or(false);
                let result =
                    Queue::new(conn, progress.sources).error(&job, &error, clock, superseded)?;
                lock.commit().map_err(crate::database_error)?;
                result
            }
        };
        commit(conn)?;
        Ok(result)
    })();
    match result {
        Err(error) if is_removed(&error) => {
            rollback(conn)?;
            if missing_ok {
                Ok(None)
            } else {
                Err(removed())
            }
        }
        result => result.map(Some),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_requested(
    conn: &mut Connection,
    profile: &str,
    ids: &[String],
    limit: i64,
    sources: &mut dyn Sources,
    handler: &mut dyn Handler,
    observer: &mut dyn FnMut(&Value) -> Result<()>,
    clock: &dyn Fn(i64) -> Result<String>,
) -> Result<Vec<Value>> {
    let ordered = Queue::new(conn, sources).dispatch_order(profile, ids)?;
    let mut completed = Vec::new();
    for requested in ordered {
        if completed.len() >= limit.max(0) as usize {
            break;
        }
        let id = or_text(field(&requested, "id"));
        let Some(job) = Queue::new(conn, sources).dispatchable(profile, &id)? else {
            continue;
        };
        if TERMINAL.contains(&or_text(field(&job, "status")).as_str()) {
            completed.push(job);
        } else if let Some(outcome) = run_job(conn, &id, sources, handler, observer, clock, true)? {
            completed.push(outcome);
        }
    }
    Ok(completed)
}

pub struct Options {
    pub run: bool,
    pub limit: Option<i64>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            run: true,
            limit: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OverlappingBarkRead(&'static str);

    #[test]
    fn bark_resumes_native_pages_only_when_newer_than_the_direct_checkpoint() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE freshness_source_states(profile_id TEXT,source_key TEXT,last_success_at TEXT,checkpoint_json TEXT);
             INSERT INTO freshness_source_states VALUES('p','btcpay_wallet:main','2026-01-03T00:00:00Z','{}');
             INSERT INTO freshness_source_states VALUES('p','onchain_wallet:main',NULL,'{}');",
        ).unwrap();
        let invoices = dict([(
            "invoice_provenance",
            dict([("btcpay_invoice_pages", dict([("0", s("known"))]))]),
        )]);
        let mut checkpoint = invoices.clone();
        put(&mut checkpoint, "btcpay_pages", dict([("100", s("old"))]));
        put(
            &mut checkpoint,
            "btcpay_pagination",
            dict([("offset", Value::from(100))]),
        );
        for (direct, restart) in [
            ("2026-01-02T00:00:00Z", false),
            ("2026-01-03T01:00:00+01:00", true),
            ("2026-01-04T00:00:00Z", true),
            ("invalid", true),
        ] {
            conn.execute("UPDATE freshness_source_states SET last_success_at=? WHERE source_key='onchain_wallet:main'", [direct]).unwrap();
            let read = BarkRead::capture(&conn, "p", "main").unwrap();
            let resumed = BarkRead::resume(Some(&read), checkpoint.clone());
            assert_eq!(
                resumed,
                if restart {
                    invoices.clone()
                } else {
                    checkpoint.clone()
                }
            );
        }
    }

    impl Handler for OverlappingBarkRead {
        fn supports(&self, kind: &str) -> bool {
            kind == "btcpay_wallet_source"
        }

        fn run(
            &mut self,
            conn: &mut Connection,
            _job: &Value,
            progress: &mut Progress<'_>,
        ) -> std::result::Result<Value, Failure> {
            let confirmed = dict([
                ("payment_method_id", s("BTC-ARK")),
                (
                    "btcpay_pages",
                    dict([("0", dict([("stable_ids", Value::List(vec![s("send")]))]))]),
                ),
            ]);
            progress.emit(conn, &dict([("phase", s("import"))]))?;
            // A direct sync commits after the native read and before the
            // queue publishes it. Both direct reads fall in the same second.
            assert!(conn.is_autocommit());
            assert_eq!(
                conn.execute(
                    "UPDATE freshness_source_states SET checkpoint_json=json_set(
                    checkpoint_json,'$.btcpay_pages.0.pending_ids',json_array('send'))
                 WHERE source_key=?",
                    [self.0],
                )?,
                1
            );
            let guarded =
                BarkRead::write(conn, "test_import", progress.bark_read.as_ref(), || Ok(()));
            assert_eq!(guarded.is_err(), self.0 == "onchain_wallet:main");
            Ok(dict([("freshness_checkpoint", confirmed)]))
        }
    }

    struct Answers(Option<&'static str>);
    impl Handler for Answers {
        fn supports(&self, _kind: &str) -> bool {
            true
        }
        fn run(
            &mut self,
            conn: &mut Connection,
            _job: &Value,
            progress: &mut Progress<'_>,
        ) -> std::result::Result<Value, Failure> {
            progress.emit(conn, &dict([("phase", s("backend_fetch"))]))?;
            match self.0 {
                None => Ok(empty()),
                Some(code) => Err(Failure::App(AppError::new(code, "No answer"))),
            }
        }
    }

    /// Cancelled, without an answer, told to slow down, or left behind by a
    /// daemon that stopped: a sync nobody started leaves its source as it was.
    /// The user's own sync still says what went wrong.
    #[test]
    fn only_a_sync_the_user_started_worsens_its_source() {
        for (code, unattended) in [
            Some("cancelled"),
            Some("connection_failed"),
            Some("rate_limited"),
            Some("interrupted"),
            None,
        ]
        .into_iter()
        .flat_map(|code| [(code, true), (code, false)])
        {
            let mut conn = crate::publication::testbook::load(&empty());
            conn.execute_batch(
                "INSERT INTO chain_index_clock(id,revision) VALUES(1,0);
                 INSERT INTO workspaces(id,label,created_at) VALUES('w','Shop','2025');
                 INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2025');
                 INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,
                 last_success_at,updated_at,status,state,checkpoint_json) VALUES('p','onchain_wallet:a',
                 'onchain_wallet','A','2026-01-03T00:00:00Z','fixed','fresh','fresh','{}');",
            )
            .unwrap();
            let mut sources = crate::publication::wallet::SystemSources::default();
            let input = |unattended| {
                dict([
                    ("profile_id", s("p")),
                    ("source_key", s("onchain_wallet:a")),
                    ("source_type", s("onchain_wallet")),
                    ("job_type", s("onchain_wallet_history")),
                    ("source_label", s("A")),
                    (
                        "payload",
                        dict([(super::super::UNATTENDED, Value::Bool(unattended))]),
                    ),
                ])
            };
            let state = |conn: &Connection| {
                Queue::new(
                    conn,
                    &mut crate::publication::wallet::SystemSources::default(),
                )
                .state("p", "onchain_wallet:a")
                .unwrap()
                .unwrap()
            };
            let before = state(&conn);
            let job = Queue::new(&conn, &mut sources)
                .enqueue(&input(unattended))
                .unwrap();
            let id = or_text(field(&job, "id"));
            if code == Some("interrupted") {
                let mut queue = Queue::new(&conn, &mut sources);
                queue.running(&job).unwrap();
                assert_eq!(queue.recover(None, None).unwrap().is_empty(), unattended);
            } else {
                run_job(
                    &mut conn,
                    &id,
                    &mut sources,
                    &mut Answers(code),
                    &mut |_| Ok(()),
                    &retry_time,
                    false,
                )
                .unwrap();
            }
            let after = state(&conn);
            let case = format!("{code:?} unattended {unattended}");
            match (code, unattended) {
                (None, _) => assert_ne!(
                    field(&after, "last_success_at"),
                    field(&before, "last_success_at"),
                    "{case}"
                ),
                (_, true) => assert_eq!(after, before, "{case}"),
                (_, false) => {
                    assert_eq!(
                        field(&after, "blocking_reports"),
                        &Value::Bool(true),
                        "{case}"
                    )
                }
            }
            // What such a sync left in the queue does not stand in for the
            // user's own.
            let own = Queue::new(&conn, &mut sources)
                .enqueue(&input(false))
                .unwrap();
            assert!(!super::super::unattended(&own), "{case}");
        }
    }

    #[test]
    fn a_late_bark_job_cannot_restore_a_send_that_a_direct_sync_now_marks_pending() {
        for (key, store, paused, direct_block, status, blocks) in [
            ("onchain_wallet:main", "shop", false, false, "error", false),
            ("onchain_wallet:main", "shop", true, false, "error", false),
            ("onchain_wallet:main", "shop", true, true, "error", true),
            (
                "onchain_wallet:main",
                "unrelated",
                false,
                false,
                "error",
                true,
            ),
            ("onchain_wallet:other", "shop", false, false, "done", false),
        ] {
            let mut conn = crate::publication::testbook::load(&empty());
            conn.execute_batch(
                "INSERT INTO chain_index_clock(id,revision) VALUES(1,0);
                 INSERT INTO workspaces(id,label,created_at) VALUES('w','Shop','2025');
                 INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2025');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
                 VALUES('main','w','p','Bark','custom',json_object('sync_source','btcpay',
                 'payment_method_id','BTC-ARK','store_id','shop','backend','pay'),'2025');",
            ).unwrap();
            conn.execute(
                r#"INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,
                   last_success_at,updated_at,status,blocking_reports,checkpoint_json) VALUES('p',?,'onchain_wallet','Bark',
                   '2026-01-03T00:00:00Z','fixed','fresh',?,
                   json_set('{"backend":{"name":"pay","kind":"btcpay"},"payment_method_id":"BTC-ARK",
                   "btcpay_pages":{"0":{"rows":1,"stable_ids":["send"]}}}', '$.store_id', ?))"#,
                params![key,direct_block,store],
            ).unwrap();
            let mut sources = crate::publication::wallet::SystemSources::default();
            if paused {
                Queue::new(&conn, &mut sources)
                    .pause("p", key, true)
                    .unwrap();
            }
            let job = Queue::new(&conn, &mut sources)
                .enqueue(&dict([
                    ("profile_id", s("p")),
                    ("source_key", s("btcpay_wallet:main")),
                    ("source_type", s("btcpay_wallet")),
                    ("job_type", s("btcpay_wallet_source")),
                    ("source_label", s("Bark")),
                    ("payload", dict([("wallet_id", s("main"))])),
                ]))
                .unwrap();
            let result = run_job(
                &mut conn,
                &or_text(field(&job, "id")),
                &mut sources,
                &mut OverlappingBarkRead(key),
                &mut |_| Ok(()),
                &retry_time,
                false,
            )
            .unwrap()
            .unwrap();
            assert_eq!(field(&result, "status"), &s(status));
            let state = Queue::new(&conn, &mut sources)
                .state("p", "btcpay_wallet:main")
                .unwrap()
                .unwrap();
            assert_eq!(field(&state, "blocking_reports"), &Value::Bool(blocks));
            if status == "error" {
                assert_eq!(field(&state, "last_error_code"), &s("source_changed"));
                assert_eq!(field(&state, "last_success_at"), &Value::Null);
                assert_eq!(field(&state, "checkpoint"), &empty());
            } else {
                assert_eq!(
                    field(field(&state, "checkpoint"), "payment_method_id"),
                    &s("BTC-ARK")
                );
            }
        }
    }
}
