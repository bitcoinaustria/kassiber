//! Local restore points. The active database stays in SQLCipher, and managed
//! evidence goes directly into the age stream. No plaintext tar is created.
use crate::*;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

const KEEP: usize = 5;
const SUFFIX: &str = ".kassiber";

fn invalid() -> AppError {
    AppError::new(
        "checkpoint_unavailable",
        "This restore point is unavailable",
    )
}

fn folder(data: &Path) -> Result<PathBuf> {
    let path = kassiber_paths::canonicalize_allow_missing(data)
        .map_err(service::restore_error)?
        .join("ai-checkpoints");
    if path.is_symlink() || (path.try_exists().map_err(io_error)? && !path.is_dir()) {
        return Err(invalid());
    }
    Ok(path)
}

fn valid(id: &str) -> bool {
    id.split_once('-').is_some_and(|(stamp, nonce)| {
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
    let file = folder(data)?.join(format!("{id}{SUFFIX}"));
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return Err(invalid());
    }
    Ok(file)
}

fn binding(data: &Path, id: &str) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(folder(data)?.as_os_str().as_encoded_bytes());
    hash.update(id.as_bytes());
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn verify(manifest: &Value, data: &Path, id: &str) -> Result<()> {
    if get(manifest, "checkpoint") != Some(&s(binding(data, id)?)) {
        return Err(invalid());
    }
    Ok(())
}

fn entries(data: &Path) -> Result<Vec<(String, u64)>> {
    let root = folder(data)?;
    let mut out = vec![];
    if root.try_exists().map_err(io_error)? {
        for entry in fs::read_dir(root).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|n| n.strip_suffix(SUFFIX))
                .filter(|n| valid(n))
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

pub fn inventory(data: &Path) -> Result<Value> {
    let targets = kassiber_store::restore::targets(data).map_err(service::restore_error)?;
    let rows = entries(data)?;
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
                rows.into_iter()
                    .map(|(id, size)| {
                        dict([
                            (
                                "created_ms",
                                Value::from(id[..13].parse::<i64>().expect("validated timestamp")),
                            ),
                            ("id", s(id)),
                            ("size_bytes", Value::from(size)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]))
}

pub fn remove(data: &Path, id: &str) -> Result<()> {
    let path = resolve(data, id)?;
    fs::remove_file(&path).map_err(io_error)?;
    sync_parent_directory(&path)
}

/// Reserve writes across the SQLCipher hot copy and sidecar snapshot. Publish
/// atomically before pruning, so a failed capture cannot evict a usable copy.
pub fn create(conn: &Connection, data: &Path, pass: &str) -> Result<String> {
    let root = folder(data)?;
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
    let _guard = kassiber_store::WriteLock::begin(conn, "ai_restore_point").map_err(sql_error)?;
    let targets = kassiber_store::restore::targets(data).map_err(service::restore_error)?;
    let database = &targets[0].1;
    if pass.is_empty()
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
    bytes(&targets[4].1, true)?;
    let before = entries(data)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io_error)?
        .as_millis();
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(io_error)?;
    let id = format!("{now:013}-{:032x}", u128::from_be_bytes(random));
    if !valid(&id) {
        return Err(invalid());
    }
    let output = root.join(format!("{id}{SUFFIX}"));
    let stage = tempfile::tempdir_in(&root).map_err(io_error)?;
    let copy = stage.path().join(DATABASE);
    kassiber_store::encryption::backup_encrypted(database, &copy, pass)
        .map_err(service::restore_error)?;
    if copy.metadata().map_err(io_error)?.len() > archive::MAX_MEMBER {
        return Err(invalid());
    }

    let mut pending = tempfile::NamedTempFile::new_in(&root).map_err(io_error)?;
    let recipient = age::scrypt::Recipient::new(pass.to_owned().into());
    #[cfg(test)]
    let recipient = {
        let mut r = recipient;
        r.set_work_factor(10);
        r
    };
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .map_err(io_error)?;
    let writer = encryptor
        .wrap_output(pending.as_file_mut())
        .map_err(io_error)?;
    let mut tar = tar::Builder::new(writer);
    archive::append_file(&mut tar, &copy, DATABASE)?;
    let count = archive::append_tree(&mut tar, &targets[4].1, "attachments")?;
    for (name, path) in &targets[5..7] {
        if path.is_symlink() || path.try_exists().map_err(io_error)? {
            let meta = fs::symlink_metadata(path).map_err(io_error)?;
            if !meta.is_file() || meta.len() > archive::MAX_MEMBER {
                return Err(invalid());
            }
            archive::append_file(&mut tar, path, name)?;
        }
    }
    let manifest = dict([
        ("schema_version", Value::from(1)),
        ("checkpoint", s(binding(data, &id)?)),
        (
            "entries",
            dict([
                ("database", s(DATABASE)),
                ("attachments_files", Value::from(count)),
                ("backends_env", Value::Bool(targets[5].1.exists())),
                ("settings_json", Value::Bool(targets[6].1.exists())),
            ]),
        ),
        (
            "secret_refs",
            dict([("ai_provider_refs", Value::List(collect_secret_refs(conn)?))]),
        ),
    ]);
    archive::append_bytes(
        &mut tar,
        "manifest.json",
        dumps(&manifest, &Options::default())
            .map_err(io_error)?
            .as_bytes(),
    )?;
    tar.into_inner()
        .map_err(io_error)?
        .finish()
        .map_err(io_error)?;
    publish(pending, &output)?;
    for (old, _) in before.iter().skip(KEEP - 1) {
        remove(data, old)?;
    }
    Ok(id)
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
