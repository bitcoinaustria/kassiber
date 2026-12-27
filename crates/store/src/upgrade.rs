//! Book upgrades run below the CLI, daemon and operator. The product installs
//! the archive service once, as it does for custody migrations. Standalone
//! schema probes and private in-memory rehearsals never create archives.
use crate::{map_sqlite_error, version, Error, ErrorKind, Result};
use rusqlite::{Connection, OptionalExtension};
use std::{path::Path, sync::OnceLock};

/// Holds the capture lock and defers rotation until the real gate succeeds.
pub type Complete = Box<dyn FnOnce()>;
type Capture = fn(&Connection, &Path, &str) -> Result<Complete>;
static CAPTURE: OnceLock<Capture> = OnceLock::new();

pub fn install(capture: Capture) {
    let _ = CAPTURE.set(capture);
}

// Keep the receipt inside the encrypted database. Restoring an older archive
// restores its own receipt, even at the same path and with the same identity.
pub(crate) fn record(conn: &Connection) -> Result<()> {
    if CAPTURE.get().is_none() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO settings(key,value) VALUES('upgrade_restore_version',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [version::current()],
    )
    .map_err(map_sqlite_error)?;
    Ok(())
}

pub(crate) fn prepare(
    conn: &Connection,
    data: &Path,
    pass: &str,
    pending: bool,
) -> Result<Option<Complete>> {
    let Some(capture) = CAPTURE.get() else {
        return Ok(None);
    };
    // A real compatibility change takes precedence over any version marker.
    // Old releases set app_version only at initialization. Unknown versions
    // are protected on their first authenticated open too.
    if !pending {
        let last = conn
            .query_row(
                "SELECT value FROM settings WHERE key IN ('upgrade_restore_version','app_version')
             ORDER BY key='upgrade_restore_version' DESC LIMIT 1",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(map_sqlite_error)?;
        if last.as_deref() == Some(version::current()) {
            return Ok(None);
        }
    }
    capture(conn, data, pass).map(Some)
}

pub(crate) fn finish(conn: &Connection, complete: Complete) -> Result<()> {
    let result: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(map_sqlite_error)?;
    if result != "ok" {
        return Err(Error::new(
            ErrorKind::MigrationVerificationFailed,
            "The upgraded project failed its integrity check. Keep its upgrade restore point.",
        ));
    }
    record(conn)?;
    complete();
    Ok(())
}
