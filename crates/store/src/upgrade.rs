//! Book upgrades run below the CLI, daemon and operator. The product installs
//! the archive service once, as it does for custody migrations. Standalone
//! schema probes and private in-memory rehearsals never create archives.
use crate::{durable, map_sqlite_error, Error, ErrorKind, Result};
use rusqlite::Connection;
use std::{fs, io::Write, path::Path, sync::OnceLock};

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
    let folder = data.join(FOLDER);
    // A retry keeps the marker of the first attempt.
    if !pending(data) {
        fs::File::create_new(folder.join(UNVERIFIED))
            .and_then(|mut file| {
                file.write_all(id.as_bytes())?;
                file.sync_all()
            })
            .map_err(Error::io)?;
        durable::sync_directory(&folder)?;
    }
    Ok(Some(complete))
}

fn pending(data: &Path) -> bool {
    fs::symlink_metadata(data.join(FOLDER).join(UNVERIFIED)).is_ok()
}

/// The first restore point of a migration that has not passed its checks yet.
pub fn unverified(data: &Path) -> Option<String> {
    pending(data)
        .then(|| fs::read_to_string(data.join(FOLDER).join(UNVERIFIED)).ok())
        .flatten()
}

/// Check a migrated project before it is used, also when an earlier open
/// migrated it and failed. Only a migrating open settles the marker.
pub(crate) fn finish(
    conn: &Connection,
    data: &Path,
    migrate: bool,
    complete: Option<Complete>,
) -> Result<()> {
    if complete.is_none() && !pending(data) {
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
