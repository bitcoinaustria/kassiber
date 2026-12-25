//! `demo.create` writes a private or business example into a fresh directory
//! (docs/reference/demo.md). Private starts with an empty book. Business
//! restores the bundled roastery from a gzip'd SQL dump built by
//! `scripts/build-demo-payload.sh`: no backend rows, no default backend,
//! manual backend setup with the built-ins tombstoned, attachment files in
//! the staging table `demo_payload_files`. Nothing here opens a socket.
//!
//! Each call writes a new generation `<base>/<stamp>-<hex>/` and then removes
//! earlier generations of that example and unfinished copies under `<base>`.
//! Only marked demo directories are eligible. A copy that cannot be removed
//! (still open on Windows) stays until the next call for that example.
mod samples;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};

use kassiber_envelope::{dict, s, AppError};
use kassiber_paths::Context;
use kassiber_pyjson::Value;
use kassiber_store::map_sqlite_error;
use kassiber_store::rusqlite::Connection;

/// The bundled demo book.
static PAYLOAD: &[u8] = include_bytes!("../../assets/demo-book.sql.gz");
/// Marks a finished copy (`config/demo.json`).
const MARKER: &str = kassiber_paths::DEMO_MARKER;
/// Marks a copy still being written (`<tmp>/.kassiber-demo-partial`).
const PARTIAL: &str = ".kassiber-demo-partial";
/// A finished reset copy whose daemon the desktop has yet to adopt.
const PENDING_RESET: &str = ".kassiber-demo-reset-pending";
/// Keep this file between runs. Single-example writers refuse a base
/// containing a non-copy entry before carrying providers or pruning.
const WRITER_LOCK: &str = ".kassiber-demo-v2.lock";
const STAGING: &str = "demo_payload_files";

fn io_error(context: &str) -> impl Fn(std::io::Error) -> AppError + '_ {
    move |e| AppError::new("demo_write_failed", format!("{context}: {e}"))
}

fn sql_error(e: kassiber_store::rusqlite::Error) -> AppError {
    let mapped = map_sqlite_error(e);
    AppError::new("demo_write_failed", mapped.message.to_string())
}

/// Owner-only directory, as the state root's own directories are.
fn make_dir(path: &Path) -> Result<(), AppError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(io_error("could not create a demo directory"))
}

/// Owner-only file, created new.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(io_error("could not write a demo file"))?;
    std::io::Write::write_all(&mut file, bytes).map_err(io_error("could not write a demo file"))
}

/// A stored attachment path: relative, plain components only.
fn safe_relpath(relpath: &str) -> Option<PathBuf> {
    if relpath.is_empty() || relpath.contains('\\') {
        return None;
    }
    let path = Path::new(relpath);
    path.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| path.to_path_buf())
}

/// Whether `dir` is a finished or partial demo copy this module wrote. A
/// symlink is never one.
fn copy_example(dir: &Path) -> Option<String> {
    if !fs::symlink_metadata(dir).ok()?.is_dir() {
        return None;
    }
    if dir.join(PARTIAL).is_file() {
        return Some("partial".into());
    }
    kassiber_paths::demo_copy(&dir.join("data")).map(|(_, example)| example.to_owned())
}

/// The directory that holds demo copies: `--path`, or `demo/` under the
/// state root.
fn base(context: &Context, args: &Value) -> Result<PathBuf, AppError> {
    let requested = match kassiber_envelope::get(args, "path") {
        Some(Value::Str(text)) => text
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .map(str::to_owned),
        _ => None,
    };
    let path = match requested {
        Some(path) => context
            .expand_user(Path::new(&path))
            .map_err(|e| AppError::new("invalid_path", e.message.to_owned()))?,
        None => context
            .default_state_root()
            .map_err(|e| AppError::new("invalid_path", e.message.to_owned()))?
            .join("demo"),
    };
    kassiber_paths::abspath(&path).map_err(io_error("could not resolve the demo path"))
}

/// Copies the current machine-wide preference into the demo, so the user's
/// offline and agent choices carry in while changes made in the demo stay
/// there. An absent preference stays absent (its default applies).
fn seed_preference(source: PathBuf, target: &Path) -> Result<bool, AppError> {
    if kassiber_paths::preference_path_is_absent(&source) {
        return Ok(false);
    }
    // A symlink or an unreadable file must not widen access by silently
    // substituting the missing-file defaults in the demo.
    let bytes = kassiber_paths::read_small_regular_file(&source, 64 * 1024).ok_or_else(|| {
        AppError::new(
            "demo_preference_unreadable",
            "Could not safely copy a privacy preference into the demo",
        )
    })?;
    write_private(target, &bytes).map(|_| true)
}

/// Chunk size for executing a decompressed SQLite dump.
///
/// Passing an entire multi-megabyte SQL script to `Connection::execute_batch`
/// triggers SQLite's `sqlite3_exec` loop calling `sqlite3_prepare_v2(..., -1)`
/// (which `strlen`s the remaining script on every statement: O(N^2) over 25k+
/// statements). Executing in ~32 KiB statement-aligned batches keeps every
/// `sqlite3_exec` scan tiny while preserving the dump's own outer transaction.
const SQL_DUMP_BATCH_BYTES: usize = 32 * 1024;

#[derive(Default)]
struct DumpSplitter {
    in_single: bool,
    in_double: bool,
    in_backtick: bool,
    in_bracket: bool,
    in_block_comment: bool,
    /// First three SQL words of the current statement, to detect `CREATE [TEMP] TRIGGER`.
    head: [Option<String>; 3],
    head_len: usize,
    in_trigger: bool,
    block_depth: usize,
}

impl DumpSplitter {
    fn reset_statement(&mut self) {
        self.head = [None, None, None];
        self.head_len = 0;
        self.in_trigger = false;
        self.block_depth = 0;
    }

    fn on_word(&mut self, word: &str) {
        if self.head_len < 3 {
            self.head[self.head_len] = Some(word.to_ascii_uppercase());
            self.head_len += 1;
            if (self.head_len == 2
                && self.head[0].as_deref() == Some("CREATE")
                && self.head[1].as_deref() == Some("TRIGGER"))
                || (self.head_len == 3
                    && self.head[0].as_deref() == Some("CREATE")
                    && matches!(self.head[1].as_deref(), Some("TEMP" | "TEMPORARY"))
                    && self.head[2].as_deref() == Some("TRIGGER"))
            {
                self.in_trigger = true;
            }
        }
        if self.in_trigger {
            if word.eq_ignore_ascii_case("begin") || word.eq_ignore_ascii_case("case") {
                self.block_depth += 1;
            } else if word.eq_ignore_ascii_case("end") {
                self.block_depth = self.block_depth.saturating_sub(1);
            }
        }
    }

    /// Scans one line of a SQLite `.dump` and returns whether the line ends
    /// cleanly at a top-level statement boundary (outside strings, comments,
    /// and trigger bodies).
    fn feed_line(&mut self, line: &str) -> bool {
        let bytes = line.as_bytes();
        let mut i = 0;
        let mut ended_statement = false;
        while i < bytes.len() {
            let b = bytes[i];
            if self.in_block_comment {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    self.in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if self.in_single {
                if b == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                    } else {
                        self.in_single = false;
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                continue;
            }
            if self.in_double {
                if b == b'"' {
                    if bytes.get(i + 1) == Some(&b'"') {
                        i += 2;
                    } else {
                        self.in_double = false;
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                continue;
            }
            if self.in_backtick {
                if b == b'`' {
                    if bytes.get(i + 1) == Some(&b'`') {
                        i += 2;
                    } else {
                        self.in_backtick = false;
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                continue;
            }
            if self.in_bracket {
                if b == b']' {
                    self.in_bracket = false;
                }
                i += 1;
                continue;
            }
            if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
                // Rest of line is a comment; preserve `ended_statement`.
                break;
            }
            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                self.in_block_comment = true;
                i += 2;
                continue;
            }
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            ended_statement = false;
            match b {
                b'\'' => {
                    self.in_single = true;
                    i += 1;
                }
                b'"' => {
                    self.in_double = true;
                    i += 1;
                }
                b'`' => {
                    self.in_backtick = true;
                    i += 1;
                }
                b'[' => {
                    self.in_bracket = true;
                    i += 1;
                }
                b';' => {
                    if !self.in_trigger || self.block_depth == 0 {
                        self.reset_statement();
                        ended_statement = true;
                    }
                    i += 1;
                }
                c if c.is_ascii_alphabetic() || c == b'_' => {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    self.on_word(&line[start..i]);
                }
                _ => {
                    i += 1;
                }
            }
        }
        ended_statement
            && !self.in_single
            && !self.in_double
            && !self.in_backtick
            && !self.in_bracket
            && !self.in_block_comment
    }
}

fn execute_sql_dump(conn: &Connection, reader: impl BufRead) -> Result<(), AppError> {
    let mut reader = reader;
    let mut line = String::new();
    let mut batch = String::with_capacity(SQL_DUMP_BATCH_BYTES + 4096);
    let mut splitter = DumpSplitter::default();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).map_err(|e| {
            AppError::new("demo_payload_invalid", format!("bundled demo book: {e}"))
        })?;
        if read == 0 {
            break;
        }
        let at_boundary = splitter.feed_line(&line);
        batch.push_str(&line);
        if at_boundary && batch.len() >= SQL_DUMP_BATCH_BYTES {
            conn.execute_batch(&batch).map_err(sql_error)?;
            batch.clear();
        }
    }
    if !batch.trim().is_empty() {
        conn.execute_batch(&batch).map_err(sql_error)?;
    }
    Ok(())
}

fn restore(database: &Path, attachments: &Path) -> Result<(), AppError> {
    let conn = Connection::open(database).map_err(sql_error)?;
    // This file lives inside an uncommitted `.tmp-*` staging directory with a
    // partial marker: skip rollback-journal disk syncs while loading the dump,
    // then restore durable settings before closing.
    conn.execute_batch("PRAGMA synchronous = OFF; PRAGMA journal_mode = MEMORY;")
        .map_err(sql_error)?;
    execute_sql_dump(&conn, BufReader::new(flate2::read::GzDecoder::new(PAYLOAD)))?;
    let files: Vec<(String, Vec<u8>)> = {
        let mut statement = conn
            .prepare(&format!(
                "SELECT relpath, content FROM {STAGING} ORDER BY relpath"
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql_error)?;
        rows.collect::<Result<_, _>>().map_err(sql_error)?
    };
    for (relpath, content) in files {
        let rel = safe_relpath(&relpath).ok_or_else(|| {
            AppError::new(
                "demo_payload_invalid",
                "bundled demo attachment path is not relative",
            )
        })?;
        let target = attachments.join(rel);
        if let Some(parent) = target.parent() {
            make_dir(parent)?;
        }
        write_private(&target, &content)?;
    }
    // A fresh identity per copy: copies never look like the same database to
    // device sync or the operator broker. Skip VACUUM: the staging table's
    // freed pages are immediately reused by the sample builder, journals, and
    // local analysis index.
    conn.execute_batch(&format!(
        "BEGIN IMMEDIATE;
         DROP TABLE {STAGING};
         UPDATE settings SET value = lower(hex(randomblob(16))) WHERE key = 'database_instance_id';
         COMMIT;
         PRAGMA journal_mode = DELETE;
         PRAGMA synchronous = FULL;"
    ))
    .map_err(sql_error)?;
    conn.close().map_err(|(_, e)| sql_error(e))
}

/// The AI provider state a demo copy hands to the next one: the providers
/// set up in the demo, their key references (keys stay in the keychain under
/// the example's shared namespace, `kassiber_paths::demo_copy`), their
/// checks, and which default and seeded rows the demo already settled.
/// Chats and everything else start fresh with the bundled book.
const CARRIED_TABLES: &[&str] = &[
    "ai_providers",
    "ai_provider_secret_refs",
    "ai_provider_checks",
];
const CARRIED_SETTINGS: &[&str] = &[
    "default_ai_provider",
    "ai_providers_seeded",
    "ai_native_broker_providers_seeded",
    "ai_acp_broker_providers_seeded",
];

/// A failed or abandoned reset leaves a snapshot alongside the live copy.
/// Prefer the live copy, which may have received further provider edits.
fn newest_finished(earlier: &[PathBuf]) -> Option<&PathBuf> {
    earlier
        .iter()
        .filter(|dir| !dir.join(PARTIAL).exists() && dir.join("config").join(MARKER).is_file())
        .max_by_key(|dir| (!dir.join(PENDING_RESET).exists(), dir.file_name()))
}

/// The earlier copy's database, only as a regular file inside that copy: never through a
/// symlink, so a tampered copy cannot hand another book's providers to the demo.
fn earlier_database(copy: &Path) -> Result<PathBuf, AppError> {
    let refused = || {
        AppError::new(
            "demo_carry_failed",
            "the earlier demo copy's database is missing or not inside that copy",
        )
    };
    let path = kassiber_paths::resolve_database_path(&copy.join("data"));
    let meta = fs::symlink_metadata(&path).map_err(|_| refused())?;
    if !meta.is_file() {
        return Err(refused());
    }
    let (inside, root) = (fs::canonicalize(&path), fs::canonicalize(copy));
    match (inside, root) {
        (Ok(inside), Ok(root)) if inside.starts_with(&root) => Ok(path),
        _ => Err(refused()),
    }
}

/// The columns of `schema.table` (none when that schema has no such table). The schema is the
/// table-valued function's own argument: qualifying the function name instead
/// (`earlier.pragma_table_info(...)`) still reads `main`.
fn columns(conn: &Connection, schema: &str, table: &str) -> Result<Vec<String>, AppError> {
    let mut statement = conn
        .prepare("SELECT name FROM pragma_table_info(?1, ?2)")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([table, schema], |r| r.get(0))
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}

/// Copies [`CARRIED_TABLES`] and [`CARRIED_SETTINGS`] from the earlier
/// copy's database into the new one, column by column where both have the
/// column (the earlier copy may have been migrated by another build).
/// Returns the number of providers carried.
fn carry_ai_providers(from: &Path, to: &Path) -> Result<i64, AppError> {
    if !from.is_file() {
        // A finished copy without its database lost its providers; ATTACH would create one.
        return Err(AppError::new(
            "demo_carry_failed",
            "the earlier demo copy has no database",
        ));
    }
    let conn = Connection::open(to).map_err(sql_error)?;
    conn.execute("ATTACH DATABASE ?1 AS earlier", [from.to_string_lossy()])
        .map_err(sql_error)?;
    let carried = (|| {
        conn.execute_batch("BEGIN IMMEDIATE").map_err(sql_error)?;
        for table in CARRIED_TABLES {
            let theirs = columns(&conn, "earlier", table)?;
            let shared: Vec<String> = columns(&conn, "main", table)?
                .into_iter()
                .filter(|c| theirs.contains(c))
                .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
                .collect();
            if shared.is_empty() {
                continue;
            }
            let list = shared.join(", ");
            conn.execute(
                &format!(
                    "INSERT OR REPLACE INTO main.{table}({list}) SELECT {list} FROM earlier.{table}"
                ),
                [],
            )
            .map_err(sql_error)?;
        }
        let keys = CARRIED_SETTINGS
            .iter()
            .map(|k| format!("'{k}'"))
            .collect::<Vec<_>>()
            .join(", ");
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO main.settings(key, value) \
                 SELECT key, value FROM earlier.settings WHERE key IN ({keys})"
            ),
            [],
        )
        .map_err(sql_error)?;
        let count: i64 = conn
            .query_row("SELECT count(*) FROM main.ai_providers", [], |r| r.get(0))
            .map_err(sql_error)?;
        conn.execute_batch("COMMIT").map_err(sql_error)?;
        Ok::<_, AppError>(count)
    })();
    if carried.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    let _ = conn.execute_batch("DETACH DATABASE earlier");
    carried
}

fn generation_name() -> Result<String, AppError> {
    let conn = Connection::open_in_memory().map_err(sql_error)?;
    conn.query_row(
        "SELECT strftime('%Y%m%dT%H%M%SZ', 'now') || '-' || lower(hex(randomblob(4)))",
        [],
        |r| r.get(0),
    )
    .map_err(sql_error)
}

/// The demo copy's own wallet-backend lookup preference ("Fill in
/// transaction details from the wallet's backend"), seeded from the user's
/// like offline mode and agent access, so a change inside the demo never
/// reaches the user's books.
const LOOKUP_FILE: &str = "wallet-backend-lookup.json";

fn earlier_copies(base: &Path, example: &str) -> Result<Vec<PathBuf>, AppError> {
    let mut earlier = Vec::new();
    for entry in fs::read_dir(base).map_err(io_error("could not list the demo path"))? {
        let entry = entry.map_err(io_error("could not list the demo path"))?;
        if entry.file_name() == WRITER_LOCK && entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Some(previous) = copy_example(&path) {
            if previous == example || previous == "partial" {
                earlier.push(path);
            }
        } else if entry.file_name() != ".DS_Store" {
            return Err(AppError::new(
                "demo_path_not_empty",
                "The demo path holds files that are not Kassiber demo copies",
            )
            .with_hint("Choose an empty directory for `--path`; Kassiber only replaces its own demo copies."));
        }
    }
    Ok(earlier)
}

fn lock_base(base: &Path) -> Result<fs::File, AppError> {
    let path = base.join(WRITER_LOCK);
    if !path
        .try_exists()
        .map_err(io_error("could not check the demo lock"))?
    {
        // Never install a lock in an unrelated directory supplied via --path.
        earlier_copies(base, "")?;
        write_private(&path, b"")?;
    }
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == 0)
        || kassiber_ownership::validate_database_file(&path).is_err()
    {
        return Err(AppError::new("demo_path_invalid", "Invalid demo lock file"));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(io_error("could not open the demo lock"))?;
    file.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => AppError::new(
            "demo_in_use",
            "Another demo is being created in this directory",
        )
        .with_hint("Wait until it finishes and try again."),
        std::fs::TryLockError::Error(e) => io_error("could not lock the demo directory")(e),
    })?;
    Ok(file)
}

pub(super) fn create_locked(
    context: &Context,
    args: &Value,
) -> Result<(Value, fs::File), AppError> {
    let example = match kassiber_envelope::get(args, "example") {
        None | Some(Value::Null) => "business",
        Some(Value::Str(v)) if v.as_str() == Some("private") => "private",
        Some(Value::Str(v)) if v.as_str() == Some("business") => "business",
        _ => return Err(AppError::new("invalid_argument", "Unknown demo example")),
    };
    let base = base(context, args)?;
    if base.exists() {
        let meta =
            fs::symlink_metadata(&base).map_err(io_error("could not inspect the demo path"))?;
        if !meta.is_dir() {
            return Err(AppError::new(
                "demo_path_invalid",
                "The demo path exists and is not a directory",
            )
            .with_hint("Choose an empty directory, or one that only holds earlier demo copies."));
        }
    }
    make_dir(&base)?;
    // Hold the same lock from discovery through publication and cleanup,
    // including across different examples sharing a directory.
    let writer = lock_base(&base)?;
    let earlier = earlier_copies(&base, example)?;
    // Only a validated generation of this example can be retained or
    // supply providers. Never open a path taken directly from the environment.
    let active = context
        .environ
        .get(std::ffi::OsStr::new("KASSIBER_DEMO_KEEP_ROOT"))
        .and_then(|root| {
            earlier
                .iter()
                .find(|p| p.as_os_str() == root && !p.join(PARTIAL).exists())
        })
        .cloned();
    let name = generation_name()?;
    let partial = base.join(format!(".tmp-{name}"));
    make_dir(&partial)?;
    let written = (|| {
        write_private(&partial.join(PARTIAL), b"")?;
        for dir in ["config", "data", "attachments", "exports"] {
            make_dir(&partial.join(dir))?;
        }
        let database = kassiber_paths::resolve_database_path(&partial.join("data"));
        if example == "private" {
            samples::private(&partial.join("data"))?;
        } else {
            restore(&database, &partial.join("attachments"))?;
            samples::business(&database)?;
        }
        // Providers set up in an earlier copy stay set up (docs/reference/demo.md#ai-providers).
        // A copy that cannot be read only costs them: the demo still opens.
        let carried = active
            .as_ref()
            .or_else(|| newest_finished(&earlier))
            .map(|dir| earlier_database(dir).and_then(|from| carry_ai_providers(&from, &database)));
        let offline = seed_preference(
            kassiber_setup::offline::preference_path(context)?,
            &partial.join("config").join("offline-mode.json"),
        )?;
        let agents = seed_preference(
            kassiber_setup::agent_access::preference_path(context)?,
            &partial.join("config").join("agent-access.json"),
        )?;
        let lookup = seed_preference(
            kassiber_setup::wallet_backend_lookup::preference_path(context)?,
            &partial.join("config").join(LOOKUP_FILE),
        )?;
        let marker = kassiber_pyjson::dumps(
            &dict([
                ("kassiber_demo", Value::Int(1.into())),
                ("example", s(example)),
                ("schema_version", Value::Int(1.into())),
                ("generation", s(name.as_str())),
            ]),
            &kassiber_pyjson::Options {
                sort_keys: true,
                ..Default::default()
            },
        )
        .map_err(|e| AppError::new("internal_error", e.to_string()))?;
        write_private(&partial.join("config").join(MARKER), marker.as_bytes())?;
        if active.is_some() {
            write_private(&partial.join(PENDING_RESET), b"")?;
        }
        fs::remove_file(partial.join(PARTIAL))
            .map_err(io_error("could not finish the demo copy"))?;
        Ok::<_, AppError>((offline, agents, lookup, carried))
    })();
    let (offline_seeded, agents_seeded, lookup_seeded, carried) = match written {
        Ok(seeded) => seeded,
        Err(error) => {
            let _ = fs::remove_dir_all(&partial);
            return Err(error);
        }
    };
    let root = base.join(&name);
    fs::rename(&partial, &root).map_err(io_error("could not finish the demo copy"))?;
    let mut removed = 0i64;
    let mut kept = 0i64;
    for path in earlier {
        if active.as_ref() != Some(&path) && fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        } else {
            kept += 1;
        }
    }
    let text = |p: &Path| s(p.to_string_lossy().as_ref());
    let data_root = root.join("data");
    let offline_file = root.join("config").join("offline-mode.json");
    let agents_file = root.join("config").join("agent-access.json");
    let lookup_file = root.join("config").join(LOOKUP_FILE);
    let preferences = dict([
        ("KASSIBER_OFFLINE_PREFERENCE_FILE", text(&offline_file)),
        ("KASSIBER_AGENT_ACCESS_FILE", text(&agents_file)),
        (
            kassiber_setup::wallet_backend_lookup::ENV,
            text(&lookup_file),
        ),
    ]);
    let payload = dict([
        ("schema_version", Value::Int(1.into())),
        ("generation", s(name.as_str())),
        ("example", s(example)),
        ("path", text(&base)),
        ("state_root", text(&root)),
        ("data_root", text(&data_root)),
        ("preference_environment", preferences.clone()),
        (
            "preferences_seeded",
            dict([
                ("offline_mode", Value::Bool(offline_seeded)),
                ("agent_access", Value::Bool(agents_seeded)),
                ("wallet_backend_lookup", Value::Bool(lookup_seeded)),
            ]),
        ),
        (
            "mcp_server",
            dict([
                ("command", s("kassiber")),
                (
                    "args",
                    Value::List(vec![
                        s("--data-root"),
                        text(&data_root),
                        s("mcp"),
                        s("serve"),
                    ]),
                ),
                ("env", preferences),
            ]),
        ),
        ("removed_copies", Value::Int(removed.into())),
        ("kept_copies", Value::Int(kept.into())),
        (
            "ai_providers_carried",
            match &carried {
                Some(Ok(count)) => Value::Int((*count).into()),
                _ => Value::Int(0.into()),
            },
        ),
        (
            "ai_providers_carry_failed",
            Value::Bool(matches!(carried, Some(Err(_)))),
        ),
    ]);
    Ok((payload, writer))
}

// Run once in the workspace test pass rather than duplicating the 19 MB
// demo-book.sql.gz restore inside `cargo test -p kassiber --features test-harness`.
#[cfg(all(test, not(feature = "test-harness")))]
mod tests {
    use super::*;
    use std::io::Read;

    fn create(context: &Context, args: &Value) -> Result<Value, AppError> {
        create_locked(context, args).map(|(payload, _writer)| payload)
    }

    /// A context whose home and preferences live in `dir`: tests never read
    /// the user's state root.
    fn context(dir: &Path) -> Context {
        let mut environ = std::collections::BTreeMap::new();
        environ.insert(
            "KASSIBER_OFFLINE_PREFERENCE_FILE".into(),
            dir.join("offline.json").into_os_string(),
        );
        environ.insert(
            "KASSIBER_AGENT_ACCESS_FILE".into(),
            dir.join("agents.json").into_os_string(),
        );
        environ.insert(
            kassiber_setup::wallet_backend_lookup::ENV.into(),
            dir.join("lookup.json").into_os_string(),
        );
        Context {
            platform: kassiber_paths::Platform::current(),
            home: dir.join("home"),
            environ,
        }
    }

    #[test]
    fn the_demo_base_blocks_legacy_pruning_and_concurrent_writers() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = context(dir.path());
        for args in [
            dict::<&str>([]),
            dict([("path", s(dir.path().join("explicit").to_str().unwrap()))]),
        ] {
            let base = base(&ctx, &args).unwrap();
            make_dir(&base).unwrap();
            let writer = lock_base(&base).unwrap();
            let staging = base.join(".tmp-other");
            make_dir(&staging).unwrap();
            write_private(&staging.join(PARTIAL), b"").unwrap();
            assert_eq!(create(&ctx, &args).unwrap_err().code, "demo_in_use");
            assert!(staging.join(PARTIAL).exists());
            drop(writer);
            // Legacy writers reject any entry other than a copy or .DS_Store.
            let guard = base.join(WRITER_LOCK);
            assert!(guard.is_file());
            assert_eq!(copy_example(&guard), None);
            assert_ne!(guard.file_name().unwrap(), ".DS_Store");
            assert!(lock_base(&base).is_ok());
        }
    }

    #[test]
    fn the_writer_refuses_an_unrelated_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let guard = dir.path().join(WRITER_LOCK);
        fs::write(&guard, "keep").unwrap();
        assert_eq!(lock_base(dir.path()).unwrap_err().code, "demo_path_invalid");
        assert_eq!(fs::read(&guard).unwrap(), b"keep");
        #[cfg(unix)]
        {
            let link = dir.path().join("other");
            make_dir(&link).unwrap();
            let target = dir.path().join("empty");
            write_private(&target, b"").unwrap();
            std::os::unix::fs::symlink(target, link.join(WRITER_LOCK)).unwrap();
            assert_eq!(lock_base(&link).unwrap_err().code, "demo_path_invalid");
        }
    }

    #[test]
    fn resetting_keeps_the_active_generation_until_the_desktop_switches() {
        let dir = tempfile::tempdir().unwrap();
        let mut context = context(dir.path());
        let base = dir.path().join("demo");
        let args = dict([
            ("path", s(base.to_string_lossy().as_ref())),
            ("example", s("private")),
        ]);
        let create_root = |ctx: &Context| {
            PathBuf::from(kassiber_envelope::py_str(
                kassiber_envelope::get(&create(ctx, &args).unwrap(), "state_root").unwrap(),
            ))
        };
        let active = create_root(&context);
        context.environ.insert(
            "KASSIBER_DEMO_KEEP_ROOT".into(),
            active.clone().into_os_string(),
        );
        let replacement = create_root(&context);
        assert!(active.join("config").join(MARKER).is_file());
        assert_ne!(replacement, active);
        // A failed switch can be retried without losing the live generation.
        let retry = create_root(&context);
        assert!(active.is_dir() && retry.is_dir());
        assert!(!replacement.exists());
        assert!(retry.join(PENDING_RESET).is_file());

        // The retry also failed. Edit the surviving demo, leave it and open
        // it again without KEEP_ROOT. Force the stale snapshot to sort last.
        fs::rename(&retry, base.join("zzz-unused-reset")).unwrap();
        let db = |root: &Path| Connection::open(earlier_database(root).unwrap()).unwrap();
        db(&active).execute_batch(
            "INSERT OR REPLACE INTO settings(key, value) VALUES('default_ai_provider', 'changed-after-reset')",
        ).unwrap();
        context
            .environ
            .remove(std::ffi::OsStr::new("KASSIBER_DEMO_KEEP_ROOT"));
        let reopened = create_root(&context);
        assert!(!reopened.join(PENDING_RESET).exists());
        let provider: String = db(&reopened)
            .query_row(
                "SELECT value FROM settings WHERE key='default_ai_provider'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(provider, "changed-after-reset");
    }

    #[test]
    fn unreadable_preferences_never_fall_back_to_more_permissive_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("offline.json");
        let target = dir.path().join("copy.json");
        assert!(!seed_preference(source.clone(), &target).unwrap());
        fs::create_dir(&source).unwrap();
        assert_eq!(
            seed_preference(source, &target).unwrap_err().code,
            "demo_preference_unreadable"
        );
        assert!(!target.exists());
    }

    /// An earlier copy from another build: a column the new copy has is missing there (it keeps
    /// its default instead of taking the column's name as a literal), a column only the earlier
    /// copy has is left behind, and a carried table it lacks is skipped, not a failed carry.
    #[test]
    fn a_copy_from_another_build_carries_only_shared_columns() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from.db"), dir.path().join("to.db"));
        Connection::open(&from)
            .unwrap()
            .execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO settings VALUES('default_ai_provider', 'maple');
                 INSERT INTO settings VALUES('database_instance_id', 'earlier');
                 CREATE TABLE ai_providers (name TEXT PRIMARY KEY, base_url TEXT NOT NULL,
                     kind TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                     legacy_only TEXT);
                 INSERT INTO ai_providers VALUES('maple', 'http://127.0.0.1:8080/v1', 'tee',
                     't', 't', 'x');
                 CREATE TABLE ai_provider_secret_refs (provider_name TEXT PRIMARY KEY,
                     store_id TEXT NOT NULL, service TEXT NOT NULL, account TEXT NOT NULL,
                     state TEXT NOT NULL, created_at TEXT NOT NULL, rotated_at TEXT);",
            )
            .unwrap();
        Connection::open(&to)
            .unwrap()
            .execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO settings VALUES('database_instance_id', 'new');
                 CREATE TABLE ai_providers (name TEXT PRIMARY KEY, base_url TEXT NOT NULL,
                     kind TEXT NOT NULL, api_format TEXT NOT NULL DEFAULT 'auto',
                     created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
                 CREATE TABLE ai_provider_secret_refs (provider_name TEXT PRIMARY KEY,
                     store_id TEXT NOT NULL, service TEXT NOT NULL, account TEXT NOT NULL,
                     state TEXT NOT NULL, created_at TEXT NOT NULL, rotated_at TEXT);
                 CREATE TABLE ai_provider_checks (provider_name TEXT NOT NULL,
                     check_kind TEXT NOT NULL, base_url TEXT NOT NULL, checked_at TEXT NOT NULL,
                     stale INTEGER NOT NULL DEFAULT 0, error_json TEXT, value_json TEXT NOT NULL,
                     PRIMARY KEY (provider_name, check_kind));",
            )
            .unwrap();
        assert_eq!(carry_ai_providers(&from, &to).unwrap(), 1);
        let conn = Connection::open(&to).unwrap();
        let text = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(
            text("SELECT kind || ' ' || api_format FROM ai_providers"),
            "tee auto"
        );
        assert_eq!(
            text("SELECT value FROM settings WHERE key = 'default_ai_provider'"),
            "maple"
        );
        assert_eq!(
            text("SELECT value FROM settings WHERE key = 'database_instance_id'"),
            "new",
            "only the carried settings come over"
        );
    }

    /// The source must be the copy's own regular database: a missing one or a symlink out of
    /// the copy is a failed carry (reported, and the demo opens without providers).
    #[cfg(unix)]
    #[test]
    fn an_earlier_database_outside_its_copy_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("copy");
        fs::create_dir_all(copy.join("data")).unwrap();
        assert!(earlier_database(&copy).is_err(), "no database");
        let other = dir.path().join("other-book.sqlite3");
        fs::write(&other, b"").unwrap();
        let db = kassiber_paths::resolve_database_path(&copy.join("data"));
        std::os::unix::fs::symlink(&other, &db).unwrap();
        assert!(
            earlier_database(&copy).is_err(),
            "a symlink out of the copy"
        );
        fs::remove_file(&db).unwrap();
        fs::write(&db, b"").unwrap();
        assert_eq!(earlier_database(&copy).unwrap(), db);
        assert!(carry_ai_providers(&dir.path().join("gone.sqlite3"), &db).is_err());
    }

    #[test]
    fn attachment_paths_stay_relative() {
        assert!(safe_relpath("a/b.csv").is_some());
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a\\b", "./a"] {
            assert!(safe_relpath(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn payload_has_no_backend_configuration() {
        let mut sql = String::new();
        flate2::read::GzDecoder::new(PAYLOAD)
            .read_to_string(&mut sql)
            .unwrap();
        assert!(!sql.contains("INSERT INTO backends"), "a backend row ships");
        assert!(!sql.contains("\"password\": "), "a credential ships");
        assert!(!sql.contains("/var/folders/"), "a generator path ships");
        assert!(
            !sql.contains("'default_backend'"),
            "a default backend ships"
        );
        assert!(sql.contains("'backend_bootstrap_mode','manual'"));
        assert!(!sql.contains("INSERT INTO ai_providers"));
        assert!(!sql.contains("INSERT INTO ai_chat_sessions"));
        // The regtest stack's invented quote is labelled synthetic, never as
        // a provider's market data.
        let rates: Vec<&str> = sql
            .lines()
            .filter(|line| line.starts_with("INSERT INTO rates_cache"))
            .collect();
        assert!(!rates.is_empty());
        for row in rates {
            assert!(
                !row.contains("'mempool'") && !row.contains("'mempool_prices'"),
                "a rate claims mempool market data: {row}"
            );
        }
    }

    #[test]
    fn a_copy_restores_and_old_copies_go() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("demo");
        let context = context(dir.path());
        fs::write(
            dir.path().join("offline.json"),
            r#"{"schema_version": 1, "enabled": true}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("lookup.json"),
            r#"{"schema_version": 1, "enabled": false}"#,
        )
        .unwrap();
        let args = dict([("path", s(base.to_string_lossy().as_ref()))]);
        let first = create(&context, &args).unwrap();
        let first_root = PathBuf::from(kassiber_envelope::py_str(
            kassiber_envelope::get(&first, "state_root").unwrap(),
        ));
        let db = kassiber_paths::resolve_database_path(&first_root.join("data"));
        // The user's offline choice carries in; an absent agent file stays absent.
        assert!(kassiber_setup::offline::enabled(
            &first_root.join("config/offline-mode.json")
        ));
        assert!(!first_root.join("config/agent-access.json").exists());
        // The user's lookup choice (off) carries in too.
        assert!(!kassiber_setup::wallet_backend_lookup::enabled(
            &first_root.join("config/wallet-backend-lookup.json")
        ));
        assert_eq!(
            kassiber_envelope::get(
                kassiber_envelope::get(&first, "preference_environment").unwrap(),
                kassiber_setup::wallet_backend_lookup::ENV
            ),
            Some(&s(first_root
                .join("config/wallet-backend-lookup.json")
                .to_string_lossy()
                .as_ref()))
        );
        let conn = Connection::open(&db).unwrap();
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert!(count("SELECT count(*) FROM transactions") > 1000);
        let profile: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key='context_profile'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let loans = kassiber_transactions::loans::collateral(&conn, &profile).unwrap();
        assert!(loans.iter().all(|loan| !loan.needs_review()));
        assert!(loans
            .iter()
            .any(|loan| loan.loan.as_deref() == Some("regtest-loan-2")
                && loan.remaining > 0
                && loan.returns.is_empty()));
        assert!(loans
            .iter()
            .any(|loan| loan.loan.as_deref() == Some("regtest-loan-1")
                && loan.remaining == 0
                && !loan.returns.is_empty()));
        let mut stmt = conn.prepare(
            "SELECT id FROM transactions WHERE wallet_id IN ('demo-bitstamp','demo-bitvavo','demo-lnd','demo-bark')
             AND kind IN ('buy','customer_payment')"
        ).unwrap();
        let samples = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(samples.len(), 8);
        for id in samples
            .into_iter()
            .chain(["4f743a3b-9045-473b-afd8-d838b64bcbb4".to_owned()])
        {
            let report = kassiber_reports::execute(
                &conn,
                "reports.source-funds",
                &dict([("target_transaction", s(id.as_str()))]),
            )
            .unwrap();
            let gates = kassiber_envelope::get(&report, "explain_gates").unwrap();
            assert_eq!(
                kassiber_envelope::get(gates, "exportable"),
                Some(&Value::Bool(true)),
                "{id}"
            );
        }
        drop(stmt);
        let incomplete = kassiber_reports::execute(
            &conn,
            "reports.source-funds",
            &dict([(
                "target_transaction",
                s("014482a3-fac2-45d1-9e8a-ef2edc66804f"),
            )]),
        )
        .unwrap();
        let gates = kassiber_envelope::get(&incomplete, "explain_gates").unwrap();
        assert_eq!(
            kassiber_envelope::get(gates, "exportable"),
            Some(&Value::Bool(false))
        );
        assert_eq!(count("SELECT count(*) FROM backends"), 0);
        assert_eq!(
            count("SELECT count(*) FROM sqlite_master WHERE name = 'demo_payload_files'"),
            0
        );
        assert_eq!(
            count("SELECT count(*) FROM wallets WHERE json_extract(config_json, '$.source_file') IS NOT NULL
                   OR json_extract(config_json, '$.backend') IS NOT NULL AND NOT (
                       (id='demo-lnd' AND json_extract(config_json, '$.backend')='lnd.roastery.example')
                    OR (id='demo-bark' AND json_extract(config_json, '$.backend')='pay.roastery.example'))"),
            0
        );
        let attachment: String = conn
            .query_row("SELECT stored_relpath FROM attachments LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(first_root.join("attachments").join(attachment).is_file());
        assert_eq!(count("SELECT count(*) FROM ai_providers"), 0);
        // A provider paired in this copy (its key in the keychain, referenced by name).
        conn.execute_batch(
            "INSERT INTO ai_providers(name, display_name, base_url, kind, acknowledged_at, \
                 api_format, created_at, updated_at) \
             VALUES('maple', 'Maple', 'http://127.0.0.1:8080/v1', 'tee', '2026-12-01T00:00:00Z', \
                 'chat_completions', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'); \
             INSERT INTO ai_provider_secret_refs(provider_name, store_id, service, account, state, created_at) \
             VALUES('maple', 'macos_keychain', 'svc', 'maple', 'ok', '2026-12-01T00:00:00Z'); \
             INSERT INTO ai_provider_checks(provider_name, check_kind, base_url, checked_at, value_json) \
             VALUES('maple', 'models', 'http://127.0.0.1:8080/v1', '2026-12-01T00:00:00Z', '{}'); \
             INSERT INTO settings(key, value) VALUES('default_ai_provider', 'maple'); \
             INSERT INTO settings(key, value) VALUES('ai_providers_seeded', '1');",
        )
        .unwrap();
        drop(conn);
        assert_eq!(copy_example(&first_root).as_deref(), Some("business"));
        assert_eq!(
            kassiber_paths::demo_copy_base(&first_root.join("data")),
            Some(base.clone())
        );

        let second = create(&context, &args).unwrap();
        assert_eq!(
            kassiber_envelope::get(&second, "removed_copies"),
            Some(&Value::Int(1.into()))
        );
        assert_eq!(
            kassiber_envelope::get(&second, "ai_providers_carried"),
            Some(&Value::Int(1.into()))
        );
        assert_eq!(
            kassiber_envelope::get(&second, "ai_providers_carry_failed"),
            Some(&Value::Bool(false))
        );
        assert!(!first_root.exists());
        assert!(base.join(WRITER_LOCK).is_file());
        assert_eq!(earlier_copies(&base, "business").unwrap().len(), 1);
        // The provider, its key reference, its check and the demo's default carried over;
        // nothing else of the earlier copy did.
        let second_root = PathBuf::from(kassiber_envelope::py_str(
            kassiber_envelope::get(&second, "state_root").unwrap(),
        ));
        let conn = Connection::open(kassiber_paths::resolve_database_path(
            &second_root.join("data"),
        ))
        .unwrap();
        let text = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(
            text("SELECT kind || ' ' || base_url || ' ' || api_format FROM ai_providers"),
            "tee http://127.0.0.1:8080/v1 chat_completions"
        );
        assert_eq!(
            text("SELECT store_id || ' ' || account FROM ai_provider_secret_refs"),
            "macos_keychain maple"
        );
        assert_eq!(
            text("SELECT provider_name FROM ai_provider_checks"),
            "maple"
        );
        assert_eq!(
            text("SELECT value FROM settings WHERE key = 'default_ai_provider'"),
            "maple"
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM backends", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn foreign_content_is_never_removed() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("mine");
        fs::create_dir_all(base.join("photos")).unwrap();
        fs::write(base.join("notes.txt"), "keep").unwrap();
        let context = context(dir.path());
        let error = create(
            &context,
            &dict([("path", s(base.to_string_lossy().as_ref()))]),
        )
        .unwrap_err();
        assert_eq!(error.code, "demo_path_not_empty");
        assert!(!base.join(WRITER_LOCK).exists());
        assert!(base.join("notes.txt").is_file());
        assert!(base.join("photos").is_dir());
        // A directory that only claims a marker it lacks is foreign too.
        assert_eq!(copy_example(&base.join("photos")), None);
    }
}

#[cfg(test)]
mod dump_splitter_tests {
    use super::*;

    #[test]
    fn execute_sql_dump_handles_triggers_quotes_comments_and_batch_boundaries() {
        let conn = Connection::open_in_memory().unwrap();
        let padding = "x".repeat(SQL_DUMP_BATCH_BYTES);
        let script = format!(
            "PRAGMA foreign_keys=OFF;\n\
             BEGIN TRANSACTION;\n\
             CREATE TABLE items (id INTEGER PRIMARY KEY, \"note;col\" TEXT NOT NULL);\n\
             INSERT INTO items VALUES(1, 'hello; ''world'';\nstill string; {padding}');\n\
             -- trailing ; comment\n\
             /* block ; comment\n\
                with ; semicolons */\n\
             INSERT INTO items VALUES(2, 'second;row');\n\
             CREATE TRIGGER trg_items_guard\n\
             BEFORE INSERT ON items\n\
             BEGIN\n\
               SELECT CASE WHEN NEW.id = 99 THEN RAISE(ABORT, 'blocked;trigger') END;\n\
             END;\n\
             INSERT INTO items VALUES(3, 'after-trigger');\n\
             COMMIT;\n"
        );
        execute_sql_dump(&conn, BufReader::new(script.as_bytes())).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
        let err = conn
            .execute("INSERT INTO items VALUES(99, 'nope')", [])
            .unwrap_err();
        assert!(err.to_string().contains("blocked;trigger"), "{err}");
    }
}
