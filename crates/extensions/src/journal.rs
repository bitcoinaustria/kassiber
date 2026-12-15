//! User-selected, encrypted application history. A module can validate an
//! append and project views. It cannot replace history or choose the path.
use super::{
    registry,
    sdk::{Event, Input, Journal, Output, Scope},
    sha256, Extension, Preview, Result, MIB,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

pub(crate) const LOCK_NAME: &str = ".kassiber-history.lock";
/// The rename succeeded. Callers must distinguish this from a refused write.
pub const DURABILITY_UNCERTAIN: &str =
    "File published but durability uncertain. Check the destination before retrying";
const READ: &str = "Cannot unlock this extension history with this package and passphrase";
const WRITE: &str = "Cannot save encrypted extension history";
const STALE: &str = "History or proposal changed, preview again";
const LIMIT: &str = "Extension history exceeds its size limit";
const FORMAT: &str = "kassiber.extension.history.v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    format: String,
    package: String,
    events: Vec<Event>,
}

#[derive(Serialize)]
pub struct View<'a> {
    #[serde(flatten)]
    pub preview: Preview<'a>,
    pub destination: std::path::PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposed: Option<Event>,
    pub events: usize,
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

pub(crate) fn current(path: &Path) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Ok(m) if m.is_file() => registry::read(path, 98 * MIB).map(Some),
        _ => Err(READ),
    }
}

pub(crate) fn lock_current(path: &Path, expected: &[u8]) -> Result<fs::File> {
    let dir = path.parent().ok_or(WRITE)?;
    // Keep a stable lock across atomic replacement. Locking the state
    // itself would prevent a second handle from reading it on Windows.
    let guard = dir.join(LOCK_NAME);
    if guard
        .symlink_metadata()
        .is_ok_and(|m| !m.is_file() || m.len() != 0)
    {
        return Err(WRITE);
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(guard)
        .map_err(|_| WRITE)?;
    lock.try_lock().map_err(|_| STALE)?;
    if current(path)?.as_deref() != Some(expected) {
        return Err(STALE);
    }
    Ok(lock)
}

pub(crate) fn save(path: &Path, previous: Option<&[u8]>, sealed: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or(WRITE)?;
    let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(|_| WRITE)?;
    staged.write_all(sealed).map_err(|_| WRITE)?;
    #[cfg(not(windows))]
    staged.as_file().sync_all().map_err(|_| WRITE)?;
    // Keep the replacement lock through publication and its durability barrier.
    let _lock = previous
        .map(|expected| lock_current(path, expected))
        .transpose()?;
    #[cfg(windows)]
    kassiber_paths::durable::publish_write_through(staged, path, previous.is_some()).map_err(
        |error| match error.kind() {
            ErrorKind::AlreadyExists if previous.is_none() => STALE,
            _ => WRITE,
        },
    )?;
    #[cfg(not(windows))]
    if previous.is_some() {
        staged.persist(path).map_err(|_| WRITE)?;
    } else {
        staged.persist_noclobber(path).map_err(|_| STALE)?;
    }
    #[cfg(unix)]
    fs::File::open(dir)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| DURABILITY_UNCERTAIN)?;
    Ok(())
}

pub enum Source<'a> {
    File(&'a Path),
    Stream(&'a mut dyn Read),
}

impl Source<'_> {
    pub(crate) fn read(self) -> Result<Vec<u8>> {
        match self {
            Self::File(path) => registry::read(path, MIB),
            Self::Stream(reader) => {
                let mut bytes = Vec::new();
                reader
                    .take(MIB as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "Cannot read command")?;
                if bytes.len() > MIB {
                    return Err("Command exceeds 1 MiB");
                }
                Ok(bytes)
            }
        }
    }
}

/// Without approval this is always a read. Bind approval to the path, previous
/// ciphertext, package, request (including history) and complete response.
pub fn execute<'a>(
    extension: &'a Extension,
    name: &str,
    path: &Path,
    input: Option<Source<'_>>,
    passphrase: &str,
    approval: Option<&str>,
    allow_artifact: bool,
) -> Result<View<'a>> {
    let action = extension.action(name, Scope::Journal)?;
    if extension.manifest.records.is_some() {
        return Err("Typed history requires a record grant");
    }
    super::grants::check_artifact(action, allow_artifact)?;
    let append = action.outputs.contains(&Output::Append);
    if passphrase.trim().is_empty()
        || (append && input.is_none())
        || (!append && approval.is_some())
    {
        return Err("Expected a passphrase and an input for each append action");
    }
    let file = path.file_name().ok_or(READ)?;
    if file.eq_ignore_ascii_case(LOCK_NAME) {
        return Err(WRITE);
    }
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let path = dir.canonicalize().map_err(|_| READ)?.join(file);
    if !path.to_str().is_some_and(|s| crate::plain(s, 4096)) {
        return Err(READ);
    }
    let sealed = current(&path)?;
    let mut history = match &sealed {
        Some(bytes) => {
            if bytes.len() > 3 * MIB {
                return Err(LIMIT);
            }
            let plain = Zeroizing::new(
                kassiber_backup::open_with_passphrase(bytes, passphrase).map_err(|_| READ)?,
            );
            let h: History = serde_json::from_slice(&plain).map_err(|_| READ)?;
            if plain.len() > 2 * MIB
                || h.events.len() > 4096
                || h.format != FORMAT
                || h.package != extension.digest
            {
                return Err(READ);
            }
            h
        }
        None if append => History {
            format: FORMAT.into(),
            package: extension.digest.clone(),
            events: vec![],
        },
        None => return Err("No extension history at this path"),
    };
    let command = input
        .map(|p| p.read().map(|b| Event::new(name, &b)))
        .transpose()?;
    let journal = Journal {
        history: history.events.clone(),
        command: command.as_ref().map(|e| e.data.clone()),
    };
    let preview = extension.run_authorized(name, Input::Journal(journal))?;
    let mut view = View {
        preview,
        destination: path.clone(),
        proposed: None,
        events: history.events.len(),
        applied: false,
        approval: None,
    };
    if append {
        history.events.push(command.ok_or(WRITE)?);
        view.proposed = history.events.last().cloned();
        let plain = Zeroizing::new(serde_json::to_vec(&history).map_err(|_| WRITE)?);
        if plain.len() > 2 * MIB || history.events.len() > 4096 {
            return Err(LIMIT);
        }
        let token = sha256(
            &serde_json::to_vec(&(
                FORMAT,
                path.as_os_str().as_encoded_bytes(),
                sealed.as_deref().map(sha256),
                &view.preview,
            ))
            .map_err(|_| WRITE)?,
        );
        match approval {
            None => view.approval = Some(token),
            Some(value) if value == token => {
                let encrypted =
                    kassiber_backup::seal_with_passphrase(&plain, passphrase).map_err(|_| WRITE)?;
                save(&path, sealed.as_deref(), &encrypted)?;
                view.events += 1;
                view.applied = true;
            }
            Some(_) => return Err(STALE),
        }
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_replacements_and_create_races_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.age");
        save(&path, None, b"one").unwrap();
        assert_eq!(save(&path, None, b"two"), Err(STALE));
        save(&path, Some(b"one"), b"three").unwrap();
        assert_eq!(save(&path, Some(b"one"), b"four"), Err(STALE));
        assert_eq!(fs::read(path).unwrap(), b"three");
    }
}
