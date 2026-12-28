//! Local restore points preserve the project's encryption mode. AI writes
//! always require SQLCipher. Manual exports remain self-contained.
use crate::*;
mod objects;
mod recovery;
pub use recovery::agent_summary;
pub(super) use recovery::restore as restore_objects;

pub(crate) fn plain_archive(path: &Path) -> bool {
    path.extension().is_some_and(|x| x == "kassiber")
        && path
            .file_stem()
            .and_then(|x| x.to_str())
            .is_some_and(|id| valid(id) && plain(id))
        // An export can carry any file name.
        && !sealed(path)
}

fn sealed(path: &Path) -> bool {
    const MAGIC: &[u8] = b"age-encryption.org/";
    let mut head = vec![];
    File::open(path)
        .and_then(|file| file.take(MAGIC.len() as u64).read_to_end(&mut head))
        .is_ok()
        && head == MAGIC
}
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

const KEEP: usize = 5;
const KEEP_UPGRADES: usize = 3;
const UPGRADE: &str = "-upgrade";
const SUFFIX: &str = ".kassiber";
const STAGE: &str = ".capture";
const PENDING: &str = "pending.age";

fn invalid() -> AppError {
    AppError::new(
        "checkpoint_unavailable",
        "This restore point is unavailable",
    )
}

fn folder(data: &Path, upgrade: bool) -> Result<PathBuf> {
    let path = kassiber_paths::canonicalize_allow_missing(data)
        .map_err(service::restore_error)?
        .join(if upgrade {
            kassiber_store::upgrade::FOLDER
        } else {
            "ai-checkpoints"
        });
    if path.is_symlink() || (path.try_exists().map_err(io_error)? && !path.is_dir()) {
        return Err(invalid());
    }
    Ok(path)
}

pub(crate) fn plain(id: &str) -> bool {
    id.ends_with("-plain-upgrade")
}

fn valid(id: &str) -> bool {
    id.strip_suffix("-plain-upgrade")
        .or_else(|| id.strip_suffix(UPGRADE))
        .unwrap_or(id)
        .split_once('-')
        .is_some_and(|(stamp, nonce)| {
            stamp.len() == 13
                && stamp.bytes().all(|c| c.is_ascii_digit())
                && nonce.len() == 32
                && nonce
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
}

pub(crate) fn resolve(data: &Path, id: &str) -> Result<PathBuf> {
    if !valid(id) {
        return Err(invalid());
    }
    let file = folder(data, id.ends_with(UPGRADE))?.join(format!("{id}{SUFFIX}"));
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return Err(invalid());
    }
    Ok(file)
}

fn binding(data: &Path, id: &str) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(
        folder(data, id.ends_with(UPGRADE))?
            .as_os_str()
            .as_encoded_bytes(),
    );
    hash.update(id.as_bytes());
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn verify(manifest: &Value, data: &Path, id: &str) -> Result<()> {
    if get(manifest, "checkpoint") != Some(&s(binding(data, id)?)) {
        return Err(invalid());
    }
    Ok(())
}

fn entries(data: &Path, upgrade: bool) -> Result<Vec<(String, u64)>> {
    let root = folder(data, upgrade)?;
    let mut out = vec![];
    if root.try_exists().map_err(io_error)? {
        for entry in fs::read_dir(root).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|n| n.strip_suffix(SUFFIX))
                .filter(|n| valid(n) && n.ends_with(UPGRADE) == upgrade)
            {
                let meta = fs::symlink_metadata(entry.path()).map_err(io_error)?;
                if meta.is_file() {
                    out.push((id.to_owned(), meta.len()));
                }
            }
        }
        out.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    }
    Ok(out)
}

// Never descend through links, even for accounting disk usage.
fn bytes(root: &Path, strict: bool) -> Result<u64> {
    let mut size = 0u64;
    let mut stack = vec![root.to_owned()];
    while let Some(path) = stack.pop() {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if path == root && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_error(e)),
        };
        if strict
            && path != root
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_none_or(|n| n.contains('\\'))
        {
            return Err(invalid());
        }
        if metadata.is_dir() {
            for entry in fs::read_dir(path).map_err(io_error)? {
                stack.push(entry.map_err(io_error)?.path());
            }
        } else if metadata.is_file() {
            if strict && (path == root || metadata.len() > archive::MAX_MEMBER) {
                return Err(invalid());
            }
            size = size.saturating_add(metadata.len());
        } else if strict {
            return Err(invalid());
        }
    }
    Ok(size)
}

// A process crash releases the lock but can leave staged files.
// Only touch reserved names, never an arbitrary temporary file or subtree.
fn capture_lock(root: &Path) -> Result<Option<File>> {
    let path = root.join(".capture.lock");
    if path.is_symlink() || (path.try_exists().map_err(io_error)? && !path.is_file()) {
        return Err(invalid());
    }
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io_error)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(None),
        Err(fs::TryLockError::Error(e)) => return Err(io_error(e)),
    }
    let stage = root.join(STAGE);
    if stage.is_symlink() {
        return Err(invalid());
    }
    if stage.try_exists().map_err(io_error)? {
        objects::clean(&stage.join("files"))?;
        for name in [
            DATABASE,
            "kassiber.sqlite3-wal",
            "kassiber.sqlite3-shm",
            "kassiber.sqlite3-journal",
            PENDING,
        ] {
            let member = stage.join(name);
            if fs::symlink_metadata(&member).is_ok_and(|m| m.is_file()) {
                fs::remove_file(member).map_err(io_error)?;
            }
        }
        fs::remove_dir(stage).map_err(io_error)?;
    }
    // A crash between publishing the companion and its archive, or during
    // deletion, can leave an orphan. Only reclaim our reserved point names.
    for e in fs::read_dir(root).map_err(io_error)? {
        let path = e.map_err(io_error)?.path();
        if path.extension().is_some_and(|x| x == "files")
            && path.file_stem().and_then(|x| x.to_str()).is_some_and(valid)
            && !path
                .with_extension("kassiber")
                .try_exists()
                .map_err(io_error)?
        {
            objects::clean(&path)?;
        }
    }
    Ok(Some(lock))
}

pub fn inventory(data: &Path) -> Result<Value> {
    for upgrade in [false, true] {
        let root = folder(data, upgrade)?;
        if root.join(STAGE).try_exists().map_err(io_error)? {
            // A live capture owns the lock and cleans up its own staging area.
            drop(capture_lock(&root)?);
        }
    }
    let targets = kassiber_store::restore::targets(data).map_err(service::restore_error)?;
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut usage = |upgrade| -> Result<_> {
        let mut rows = entries(data, upgrade)?;
        for (id, size) in &mut rows {
            let dir = folder(data, upgrade)?.join(format!("{id}.files"));
            let (logical, unique) = objects::usage(&dir, &mut seen)?;
            total = total.saturating_add(*size).saturating_add(unique);
            *size = size.saturating_add(logical);
        }
        Ok(rows)
    };
    let rows = usage(false)?;
    let upgrades = usage(true)?;
    // Report only the presence of conventional rollback artifacts. Never
    // inspect a credential file or traverse a retained recovery tree.
    let has_entry = |dir: &Path, prefix: &str, suffix: &str, directory: bool| {
        !dir.is_symlink()
            && fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .any(|entry| {
                    entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix))
                        && entry.file_type().is_ok_and(|f| {
                            if directory {
                                f.is_dir()
                            } else {
                                f.is_file()
                            }
                        })
                })
    };
    let plain_backup = fs::symlink_metadata(
        targets[0]
            .1
            .with_file_name("kassiber.pre-encryption.sqlite3.bak"),
    )
    .is_ok_and(|m| m.is_file());
    let credentials = has_entry(
        targets[5].1.parent().expect("config"),
        "backends.env.pre-credentials-migration-",
        ".bak",
        false,
    );
    let recovery = has_entry(
        targets[4].1.parent().expect("project"),
        "pre-restore-",
        "",
        true,
    );
    let size = |path: &Path| bytes(path, false).map_or(Value::Null, Value::from);
    Ok(dict([
        ("limit", Value::from(KEEP)),
        ("restore_bytes", Value::from(total)),
        ("upgrade_limit", Value::from(KEEP_UPGRADES)),
        (
            "upgrade_bytes",
            Value::from(upgrades.iter().map(|(_, size)| *size).sum::<u64>()),
        ),
        (
            "upgrade_retention_pending",
            Value::Bool(upgrades.len() > KEEP_UPGRADES),
        ),
        ("retention_pending", Value::Bool(rows.len() > KEEP)),
        ("migration_copies", Value::Bool(plain_backup || credentials)),
        ("recovery_copies", Value::Bool(recovery)),
        ("attachments_bytes", size(&targets[4].1)),
        ("exports_bytes", size(&targets[7].1)),
        (
            "checkpoint_bytes",
            Value::from(rows.iter().map(|(_, size)| *size).sum::<u64>()),
        ),
        (
            "checkpoints",
            Value::List(
                upgrades
                    .into_iter()
                    .chain(rows)
                    .map(|(id, size)| {
                        dict([
                            (
                                "created_ms",
                                Value::from(id[..13].parse::<i64>().expect("validated timestamp")),
                            ),
                            ("upgrade", Value::Bool(id.ends_with(UPGRADE))),
                            ("encrypted", Value::Bool(!plain(&id))),
                            ("id", s(id)),
                            ("size_bytes", Value::from(size)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]))
}

/// A chat turn or an upgrade keeps this shared lock until it exits.
pub struct Pin {
    _file: File,
}

pub fn pin(data: &Path, id: &str) -> Result<Pin> {
    let file = File::open(resolve(data, id)?).map_err(io_error)?;
    file.try_lock_shared().map_err(|_| invalid())?;
    resolve(data, id)?;
    Ok(Pin { _file: file })
}

fn removable(data: &Path, id: &str) -> Result<Option<(PathBuf, File)>> {
    let path = resolve(data, id)?;
    let file = File::options()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(io_error)?;
    match file.try_lock() {
        Ok(()) => Ok(Some((path, file))),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(io_error(e)),
    }
}

/// Success means the archive was unlinked. The flag says whether the
/// directory update was also confirmed durable.
pub fn remove(data: &Path, id: &str) -> Result<bool> {
    let (path, _lock) = removable(data, id)?.ok_or_else(invalid)?;
    fs::remove_file(&path).map_err(io_error)?;
    Ok(objects::clean(&path.with_extension("files")).is_ok()
        && sync_parent_directory(&path).is_ok())
}

/// Reserve writes across the SQLCipher hot copy and sidecar snapshot. Publish
/// atomically before pruning, so a failed capture cannot evict a usable copy.
pub fn create(conn: &Connection, data: &Path, pass: &str) -> Result<String> {
    let (id, complete) = capture(conn, data, Some(pass), false)?;
    complete();
    Ok(id)
}

/// Register only in the product, before opening the first project.
pub fn install_upgrade_protection() {
    kassiber_store::upgrade::install(|conn, data, pass| {
        capture(conn, data, pass, true).map_err(|_| {
            kassiber_store::Error::new(kassiber_store::ErrorKind::UpgradeRestorePointFailed,
                "Could not save a local restore point. The project upgrade was stopped.")
                .hint("Check free space and project permissions, close other copies of Kassiber and try again.")
        })
    });
}

fn capture(
    conn: &Connection,
    data: &Path,
    pass: Option<&str>,
    upgrade: bool,
) -> Result<(String, kassiber_store::upgrade::Complete)> {
    let root = folder(data, upgrade)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if !root.try_exists().map_err(io_error)? {
        builder.create(&root).map_err(io_error)?;
        sync_parent_directory(&root)?;
    }
    let _guard = kassiber_store::WriteLock::begin(conn, "restore_point").map_err(sql_error)?;
    let targets = kassiber_store::restore::targets(data).map_err(service::restore_error)?;
    let database = &targets[0].1;
    if (!upgrade && pass.is_none())
        || pass.is_some_and(str::is_empty)
        || database.is_symlink()
        || targets[5].1.parent().is_some_and(Path::is_symlink)
        || conn
            .path()
            .and_then(|p| kassiber_paths::canonicalize_allow_missing(Path::new(p)).ok())
            .as_ref()
            != Some(database)
    {
        return Err(invalid());
    }
    let lock = capture_lock(&root)?.ok_or_else(invalid)?;
    bytes(&targets[4].1, true)?;
    let mut before = entries(data, upgrade)?;
    // While a migration keeps failing, its first copy and the newest one are
    // enough. Collect the attempts in between, so retries cannot fill the disk.
    let mut retries = vec![];
    let first = kassiber_store::upgrade::unverified(data).map_err(service::restore_error)?;
    if let Some(first) = first.filter(|id| upgrade && valid(id)) {
        let (later, rest): (Vec<_>, _) = before.into_iter().partition(|(id, _)| *id > first);
        before = rest;
        for (id, _) in &later {
            retries.extend(removable(data, id)?);
        }
    }
    let keep = if upgrade { KEEP_UPGRADES } else { KEEP };
    let needed = before.len().saturating_sub(keep - 1);
    let mut prune = vec![];
    for (old, _) in before.iter().rev() {
        if prune.len() == needed {
            break;
        }
        if let Some(entry) = removable(data, old)? {
            prune.push(entry);
        }
    }
    if prune.len() != needed {
        return Err(invalid());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io_error)?
        .as_millis();
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(io_error)?;
    let suffix = if pass.is_none() {
        "-plain-upgrade"
    } else if upgrade {
        UPGRADE
    } else {
        ""
    };
    let id = format!("{now:013}-{:032x}{suffix}", u128::from_be_bytes(random));
    if !valid(&id) {
        return Err(invalid());
    }
    let output = root.join(format!("{id}{SUFFIX}"));
    let stage = tempfile::Builder::new()
        .prefix(STAGE)
        .rand_bytes(0)
        .tempdir_in(&root)
        .map_err(io_error)?;
    let copy = stage.path().join(DATABASE);
    let files = stage.path().join("files");
    builder.create(&files).map_err(io_error)?;
    // SQLCipher returns cipher_page_size as text, SQLite returns an integer.
    let page_size = conn
        .query_row("PRAGMA page_size", [], |row| {
            use kassiber_store::rusqlite::types::ValueRef;
            Ok(match row.get_ref(0)? {
                ValueRef::Integer(n) => u64::try_from(n).ok(),
                ValueRef::Text(s) => std::str::from_utf8(s).ok().and_then(|s| s.parse().ok()),
                _ => None,
            })
        })
        .map_err(sql_error)?
        .filter(|n| *n > 0)
        .ok_or_else(invalid)?;
    let pages: u32 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .map_err(sql_error)?;
    let db_size = page_size.saturating_mul(u64::from(pages));
    let mut base = db_size.saturating_mul(2);
    for (_, path) in &targets[5..=6] {
        if path.try_exists().map_err(io_error)? {
            base = base.saturating_add(
                objects::regular(path, archive::MAX_MEMBER)?
                    .metadata()
                    .map_err(io_error)?
                    .len(),
            );
        }
    }
    let plan = objects::prepare(data, &files, &targets[4].1, pass, base)?;
    match pass {
        Some(p) => kassiber_store::encryption::backup_encrypted(database, &copy, p),
        None => kassiber_store::encryption::backup_plaintext(database, &copy),
    }
    .map_err(service::restore_error)?;
    if copy.metadata().map_err(io_error)?.len() > archive::MAX_MEMBER {
        return Err(invalid());
    }
    if upgrade {
        let saved = match pass {
            Some(p) => kassiber_store::encryption::open_backup_container(&copy, p),
            None => kassiber_store::encryption::open_container(&copy, None),
        }
        .map_err(service::restore_error)?;
        let check: String = saved
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(sql_error)?;
        if check != "ok" {
            return Err(invalid());
        }
        saved.close().map_err(|(_, e)| sql_error(e))?;
    }

    let mut pending = tempfile::Builder::new()
        .prefix(PENDING)
        .rand_bytes(0)
        .tempfile_in(stage.path())
        .map_err(io_error)?;
    let companion = upgrade || plan.len() > 0;
    let package = |writer: &mut dyn Write| -> Result<Value> {
        let mut tar = tar::Builder::new(writer);
        archive::append_file(&mut tar, &copy, DATABASE)?;
        plan.append(&mut tar)?;
        let has_env = archive::append_optional(&mut tar, &targets[5].1, targets[5].0)?;
        let has_settings = archive::append_optional(&mut tar, &targets[6].1, targets[6].0)?;
        let info = recovery::describe(conn, &id, plan.len(), has_env, has_settings)?;
        let mut manifest = dict([
            ("schema_version", Value::from(if companion { 2 } else { 1 })),
            ("checkpoint", s(binding(data, &id)?)),
            (
                "entries",
                dict([
                    ("database", s(DATABASE)),
                    ("attachments_files", Value::from(plan.len())),
                    ("backends_env", Value::Bool(has_env)),
                    ("settings_json", Value::Bool(has_settings)),
                ]),
            ),
            (
                "secret_refs",
                dict([("ai_provider_refs", Value::List(collect_secret_refs(conn)?))]),
            ),
        ]);
        if companion {
            kassiber_envelope::set(&mut manifest, "recovery", info.clone());
            if let Some(hash) = &plan.index_hash {
                kassiber_envelope::set(&mut manifest, "objects_sha256", s(hash.as_str()));
            }
        }
        archive::append_bytes(
            &mut tar,
            "manifest.json",
            dumps(&manifest, &Options::default())
                .map_err(io_error)?
                .as_bytes(),
        )?;
        tar.finish().map_err(io_error)?;
        Ok(info)
    };
    let info = if let Some(password) = pass {
        let recipient = age::scrypt::Recipient::new(password.to_owned().into());
        #[cfg(test)]
        let recipient = {
            let mut r = recipient;
            r.set_work_factor(10);
            r
        };
        let enc =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .map_err(io_error)?;
        let mut writer = enc.wrap_output(pending.as_file_mut()).map_err(io_error)?;
        let info = package(&mut writer)?;
        writer.finish().map_err(io_error)?;
        info
    } else {
        package(pending.as_file_mut())?
    };
    if companion {
        recovery::publish(&files, &output, pending.path(), info)?;
    }
    if upgrade {
        publish(pending, &output)?;
        let held = pin(data, &id)?;
        retire(retries);
        // Only retire older copies once the migrated project has passed its
        // integrity checks. A failed migration keeps all of them.
        return Ok((
            id,
            Box::new(move || {
                let _held = (held, lock);
                retire(prune);
            }),
        ));
    }
    // A failed cleanup can leave an extra point. Clear any excess first.
    let rotate = prune.pop();
    for (path, _lock) in prune {
        fs::remove_file(&path).map_err(io_error)?;
        objects::clean(&path.with_extension("files"))?;
        sync_parent_directory(&path)?;
    }
    publish(pending, &output)?;
    retire(rotate);
    Ok((id, Box::new(|| {})))
}

/// Remove copies a newer durable point replaces. A failed unlink or directory
/// sync leaves an extra archive, reported by inventory until a later capture.
fn retire(points: impl IntoIterator<Item = (PathBuf, File)>) {
    for (path, _lock) in points {
        if fs::remove_file(&path).is_ok() {
            let _ = objects::clean(&path.with_extension("files"));
            let _ = sync_parent_directory(&path);
        }
    }
}

/// Compare the whole container, including other books the restore would replace.
pub fn counts(conn: &Connection) -> Result<Value> {
    let count = |table: &str| {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .map(Value::from)
        .map_err(sql_error)
    };
    Ok(dict([
        ("wallets", count("wallets")?),
        ("transactions", count("transactions")?),
        ("attachments", count("attachments")?),
        ("quarantines", count("journal_quarantines")?),
    ]))
}

#[test]
fn interrupted_upgrade_retains_the_originals_and_the_pre_migration_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let pass = "temporary encrypted project";
    let book = kassiber_store::Book::create(&data, Some(pass)).unwrap();
    let root = folder(&data, true).unwrap();
    fs::create_dir(&root).unwrap();
    for n in 0..KEEP_UPGRADES {
        fs::write(
            root.join(format!("100000000000{n}-{n:032x}-upgrade.kassiber")),
            b"older",
        )
        .unwrap();
    }
    let originals = entries(&data, true).unwrap();
    let (id, complete) = capture(book.connection(), &data, Some(pass), true).unwrap();
    assert!(remove(&data, &id).is_err());
    // An error in the migration path drops the completion handler.
    drop(complete);
    let remaining = entries(&data, true).unwrap();
    assert_eq!(remaining[0].0, id);
    assert_eq!(remaining[1..], originals);
    assert!(remove(&data, &id).unwrap());
}

#[test]
fn inventory_reclaims_interrupted_captures_only_after_the_lock_is_released() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let root = folder(&data, false).unwrap();
    fs::create_dir_all(&root).unwrap();
    let lock = capture_lock(&root).unwrap().unwrap();
    let stage = root.join(STAGE);
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join(DATABASE), b"copy").unwrap();
    fs::write(stage.join(PENDING), b"partial").unwrap();
    inventory(&data).unwrap();
    assert!(stage.join(PENDING).exists() && stage.join(DATABASE).exists());
    drop(lock);
    inventory(&data).unwrap();
    assert!(!stage.exists());
}
