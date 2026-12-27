//! Book upgrades run below the CLI, daemon and operator. The product installs
//! the archive service once, as it does for custody migrations. Standalone
//! schema probes and private in-memory rehearsals never create archives.
use crate::{map_sqlite_error, Error, ErrorKind, Result};
use rusqlite::Connection;
use std::{path::Path, sync::OnceLock};

/// Holds the capture lock and defers rotation until the real gate succeeds.
pub type Complete = Box<dyn FnOnce()>;
type Capture = fn(&Connection, &Path, Option<&str>) -> Result<Complete>;
static CAPTURE: OnceLock<Capture> = OnceLock::new();

pub fn install(capture: Capture) {
    let _ = CAPTURE.set(capture);
}

pub(crate) fn prepare(
    conn: &Connection,
    data: &Path,
    pass: Option<&str>,
) -> Result<Option<Complete>> {
    CAPTURE
        .get()
        .map(|capture| capture(conn, data, pass))
        .transpose()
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
    complete();
    Ok(())
}
