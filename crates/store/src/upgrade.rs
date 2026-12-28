//! Book upgrades run below the CLI, daemon and operator. The product installs
//! the archive service once, as it does for custody migrations. Standalone
//! schema probes and private in-memory rehearsals never create archives.
use crate::{durable, map_sqlite_error, Error, ErrorKind, Result};
use rusqlite::Connection;
use std::{fs, io::ErrorKind as Io, path::Path, sync::OnceLock};

/// Upgrade restore points live here, in the data root.
pub const FOLDER: &str = "upgrade-checkpoints";
/// Written before a migration changes the project and removed once the result
/// passed its checks. It names the first restore point since then. A migrated
/// layout looks current, so without it a second open would skip the check.
const UNVERIFIED: &str = ".unverified";

/// Holds the capture lock and defers rotation until the real gate succeeds.
pub type Complete = Box<dyn FnOnce()>;
type Capture = fn(&Connection, &Path, Option<&str>) -> Result<(String, Complete)>;
static CAPTURE: OnceLock<Capture> = OnceLock::new();

pub fn install(capture: Capture) {
    let _ = CAPTURE.set(capture);
}

pub(crate) fn prepare(
    conn: &Connection,
    data: &Path,
    pass: Option<&str>,
) -> Result<Option<Complete>> {
    let Some(capture) = CAPTURE.get() else {
        return Ok(None);
    };
    let (id, complete) = capture(conn, data, pass)?;
    // A retry keeps the marker of the first attempt.
    if !pending(data)? {
        let marker = data.join(FOLDER).join(UNVERIFIED);
        durable::atomic_write(&marker, id.as_bytes(), &mut |_| Ok(()))?;
    }
    Ok(Some(complete))
}

/// Only a marker that is known to be absent lets a project skip the check.
fn pending(data: &Path) -> Result<bool> {
    match fs::symlink_metadata(data.join(FOLDER).join(UNVERIFIED)) {
        Ok(_) => Ok(true),
        Err(e) if [Io::NotFound, Io::NotADirectory].contains(&e.kind()) => Ok(false),
        Err(e) => Err(Error::io(e)),
    }
}

/// The first restore point of a migration that has not passed its checks yet.
pub fn unverified(data: &Path) -> Result<Option<String>> {
    if !pending(data)? {
        return Ok(None);
    }
    let id = fs::read(data.join(FOLDER).join(UNVERIFIED)).map_err(Error::io)?;
    Ok(String::from_utf8(id).ok())
}

/// Check a migrated project before it is used, also when an earlier open
/// migrated it and failed. Only a migrating open settles the marker.
pub(crate) fn finish(
    conn: &Connection,
    data: &Path,
    migrate: bool,
    complete: Option<Complete>,
) -> Result<()> {
    if complete.is_none() && !pending(data)? {
        return Ok(());
    }
    let result: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(map_sqlite_error)?;
    if result != "ok" {
        return Err(Error::new(
            ErrorKind::MigrationVerificationFailed,
            "The upgraded project failed its integrity check. Keep its upgrade restore point.",
        ));
    }
    if migrate {
        // A marker that stays only repeats this check on the next open.
        let _ = fs::remove_file(data.join(FOLDER).join(UNVERIFIED));
    }
    if let Some(complete) = complete {
        complete();
    }
    Ok(())
}
