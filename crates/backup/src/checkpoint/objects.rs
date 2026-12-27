//! Each point owns an independent directory of immutable evidence files.
//! Only private copies can share an inode. Restores always write fresh files.
use super::*;
use age::{secrecy::ExposeSecret, x25519::Identity};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use zeroize::Zeroizing;

const INDEX: &str = "objects";
pub(super) const INFO: &str = "recovery.json";
const MAX_INDEX: u64 = 32 * 1024 * 1024;
const RESERVE: u64 = 64 * 1024 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn random() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(io_error)?;
    Ok(hex(&bytes))
}
fn valid_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
pub(super) fn regular(path: &Path, max: u64) -> Result<File> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= max) {
        return Err(invalid());
    }
    File::open(path).map_err(io_error)
}
fn small(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    regular(path, max)?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > max {
        return Err(invalid());
    }
    Ok(bytes)
}
fn private_file(path: &Path) -> Result<File> {
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error)
}

pub(super) fn save(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = private_file(path)?;
    file.write_all(data)
        .and_then(|_| file.sync_all())
        .map_err(io_error)
}

fn stream(reader: impl Read, mut target: impl Write, limit: u64) -> Result<(String, u64)> {
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut input = reader.take(limit.saturating_add(1));
    let mut size = 0;
    loop {
        let n = input.read(&mut buffer).map_err(io_error)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > limit {
            return Err(invalid());
        }
        hash.update(&buffer[..n]);
        target.write_all(&buffer[..n]).map_err(io_error)?;
    }
    Ok((hex(&hash.finalize()), size))
}

pub(super) fn checksum(path: &Path) -> Result<String> {
    stream(regular(path, u64::MAX)?, io::sink(), u64::MAX).map(|p| p.0)
}

struct Object {
    id: String,
    key: Option<Identity>,
}
impl Object {
    fn restore(&self, dir: &Path, digest: &str, output: impl Write) -> Result<()> {
        let file = regular(&dir.join(&self.id), archive::MAX_MEMBER + 2 * 1024 * 1024)?;
        let (actual, _) = if let Some(key) = &self.key {
            let age = age::Decryptor::new(file).map_err(|_| invalid())?;
            let plain = age
                .decrypt(std::iter::once(key as &dyn age::Identity))
                .map_err(|_| invalid())?;
            stream(plain, output, archive::MAX_MEMBER)?
        } else {
            stream(file, output, archive::MAX_MEMBER)?
        };
        if actual != digest {
            return Err(invalid());
        }
        Ok(())
    }
}

type Index = BTreeMap<String, Object>;
fn index(dir: &Path, pass: Option<&str>, expected: Option<&Value>) -> Result<Index> {
    if dir.is_symlink() || !dir.is_dir() {
        return Err(invalid());
    }
    let data = small(&dir.join(INDEX), MAX_INDEX)?;
    if expected.is_some_and(|digest| digest != &s(hex(&Sha256::digest(&data)))) {
        return Err(invalid());
    }
    let clear = Zeroizing::new(match pass {
        Some(p) => open_with_passphrase(&data, p)?,
        None => data,
    });
    let mut index = Index::new();
    for line in std::str::from_utf8(&clear).map_err(|_| invalid())?.lines() {
        let mut fields = line.split(' ');
        let digest = fields.next().ok_or_else(invalid)?;
        let id = fields.next().ok_or_else(invalid)?;
        let key = if pass.is_some() {
            Some(
                fields
                    .next()
                    .ok_or_else(invalid)?
                    .parse::<Identity>()
                    .map_err(|_| invalid())?,
            )
        } else {
            None
        };
        if fields.next().is_some()
            || !valid_hex(digest, 64)
            || !valid_hex(id, 32)
            || index
                .insert(
                    digest.to_owned(),
                    Object {
                        id: id.to_owned(),
                        key,
                    },
                )
                .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(index)
}

fn write_index(dir: &Path, map: Index, pass: Option<&str>) -> Result<String> {
    let mut data = Zeroizing::new(String::new());
    for (digest, obj) in map {
        data.push_str(&digest);
        data.push(' ');
        data.push_str(&obj.id);
        if let Some(key) = obj.key {
            data.push(' ');
            data.push_str(key.to_string().expose_secret());
        }
        data.push('\n');
    }
    let bytes = match pass {
        Some(p) => seal_with_passphrase(data.as_bytes(), p)?,
        None => data.as_bytes().to_vec(),
    };
    if bytes.len() as u64 > MAX_INDEX {
        return Err(invalid());
    }
    save(&dir.join(INDEX), &bytes)?;
    Ok(hex(&Sha256::digest(&bytes)))
}

fn budget(free: Option<u64>, needed: u64) -> Result<()> {
    if free
        .and_then(|n| n.checked_sub(RESERVE))
        .is_none_or(|n| n < needed)
    {
        return Err(AppError::new(
            "checkpoint_space",
            "Not enough available space to save a restore point",
        ));
    }
    Ok(())
}

pub(super) struct Plan {
    refs: Vec<(PathBuf, String)>,
    pub index_hash: Option<String>,
}
impl Plan {
    pub fn len(&self) -> usize {
        self.refs.len()
    }
    pub fn append(&self, tar: &mut tar::Builder<impl Write>) -> Result<()> {
        for (path, digest) in &self.refs {
            let name = path.to_str().ok_or_else(invalid)?;
            archive::append_bytes(tar, name, digest.as_bytes())?;
        }
        Ok(())
    }
}

/// Reserve space for the hot copy and archive, config, tar headers, encrypted
/// framing and all unique evidence that couldn't be linked. Nothing is evicted
/// to make a capture fit.
pub(super) fn prepare(
    data: &Path,
    dir: &Path,
    source: &Path,
    pass: Option<&str>,
    base: u64,
) -> Result<Plan> {
    let mut needed = base.saturating_add(base / 50);
    let mut paths = Vec::new();
    archive::tree(source, &mut paths)?;
    paths.sort();
    let mut refs = vec![];
    let mut missing = BTreeMap::new();
    for path in paths {
        let meta = fs::symlink_metadata(&path).map_err(io_error)?;
        if meta.is_dir() {
            continue;
        }
        let relative = path
            .strip_prefix(source)
            .map_err(io_error)?
            .to_str()
            .ok_or_else(invalid)?;
        #[cfg(windows)]
        let relative = relative.replace('\\', "/");
        let name = format!("attachments/{relative}");
        let (digest, size) = stream(
            regular(&path, archive::MAX_MEMBER)?,
            io::sink(),
            archive::MAX_MEMBER,
        )?;
        if size != meta.len() {
            return Err(invalid());
        }
        needed = needed.saturating_add(4096 + name.len() as u64);
        refs.push((PathBuf::from(name), digest.clone()));
        missing.insert(digest, (path, size));
    }
    let mut kept = Index::new();
    if !missing.is_empty() {
        let mut candidates = Vec::new();
        for upgrade in [true, false] {
            if let Ok(rows) = entries(data, upgrade) {
                for (id, _) in rows {
                    if plain(&id) == pass.is_none() {
                        candidates.push((id, folder(data, upgrade)?));
                    }
                }
            }
        }
        candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        for (id, root) in candidates {
            let old = root.join(format!("{id}.files"));
            let Ok(map) = index(&old, pass, None) else {
                continue;
            };
            for (digest, object) in map {
                if !missing.contains_key(&digest) {
                    continue;
                }
                let link = dir.join(&object.id);
                if fs::hard_link(old.join(&object.id), &link).is_err() {
                    continue;
                }
                if object.restore(dir, &digest, io::sink()).is_err() {
                    fs::remove_file(link).map_err(io_error)?;
                    continue;
                }
                missing.remove(&digest);
                kept.insert(digest, object);
            }
            if missing.is_empty() {
                break;
            }
        }
    }
    for (_, size) in missing.values() {
        needed = needed.saturating_add(*size).saturating_add(*size / 50);
    }
    budget(kassiber_paths::available_bytes(data), needed)?;
    for (digest, (path, size)) in missing {
        let id = random()?;
        let key = pass.map(|_| Identity::generate());
        let file = private_file(&dir.join(&id))?;
        let input = regular(&path, archive::MAX_MEMBER)?;
        let result = if let Some(key) = &key {
            let recipient = key.to_public();
            let encryptor =
                age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                    .map_err(io_error)?;
            let mut writer = encryptor.wrap_output(&file).map_err(io_error)?;
            let result = stream(input, &mut writer, size)?;
            writer.finish().map_err(io_error)?;
            result
        } else {
            stream(input, &file, size)?
        };
        if result.0 != digest || result.1 != size {
            return Err(invalid());
        }
        file.sync_all().map_err(io_error)?;
        kept.insert(digest, Object { id, key });
    }
    let index_hash = if kept.is_empty() {
        None
    } else {
        Some(write_index(dir, kept, pass)?)
    };
    Ok(Plan { refs, index_hash })
}

pub(super) fn restore(
    dir: &Path,
    staging: &Path,
    digest: &Value,
    pass: Option<&str>,
) -> Result<()> {
    let map = index(dir, pass, Some(digest))?;
    let mut paths = vec![];
    archive::tree(&staging.join("attachments"), &mut paths)?;
    // Multiple independent paths may reference the same payload. Reserve
    // for the fully expanded tree, even when the point uses very little space.
    let mut copies = Vec::new();
    let mut expanded = 0u64;
    for path in paths {
        if path.is_dir() {
            continue;
        }
        let raw = small(&path, 64)?;
        let hash = std::str::from_utf8(&raw).map_err(|_| invalid())?;
        let object = map.get(hash).ok_or_else(invalid)?;
        let size = regular(&dir.join(&object.id), archive::MAX_MEMBER + 2 * 1024 * 1024)?
            .metadata()
            .map_err(io_error)?
            .len();
        expanded = expanded.saturating_add(size);
        copies.push((path, hash.to_owned(), object));
    }
    budget(kassiber_paths::available_bytes(staging), expanded)?;
    for (path, hash, object) in copies {
        let file = File::create(&path).map_err(io_error)?;
        object.restore(dir, &hash, file)?;
    }
    Ok(())
}

/// Only unlink reserved files. Dropping one link never removes another
/// point's object, and the last deletion frees the underlying bytes.
pub(super) fn clean(dir: &Path) -> Result<()> {
    if dir.is_symlink() {
        return Err(invalid());
    }
    if !dir.try_exists().map_err(io_error)? {
        return Ok(());
    }
    for e in fs::read_dir(dir).map_err(io_error)? {
        let e = e.map_err(io_error)?;
        let name = e.file_name();
        let name = name.to_str().ok_or_else(invalid)?;
        if !(valid_hex(name, 32) || [INDEX, INFO].contains(&name))
            || !e.file_type().map_err(io_error)?.is_file()
        {
            return Err(invalid());
        }
        fs::remove_file(e.path()).map_err(io_error)?;
    }
    fs::remove_dir(dir).map_err(io_error)?;
    sync_parent_directory(dir)
}

// A copied project may have lost its hard links. Count actual inodes on
// Unix. Elsewhere our private, random object names identify shared files.
#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = String;

pub(super) fn usage(dir: &Path, seen: &mut HashSet<FileId>) -> Result<(u64, u64)> {
    if dir.is_symlink() {
        return Err(invalid());
    }
    if !dir.try_exists().map_err(io_error)? {
        return Ok((0, 0));
    }
    let mut logical = 0u64;
    let mut unique = 0u64;
    for e in fs::read_dir(dir).map_err(io_error)? {
        let e = e.map_err(io_error)?;
        if !e.file_type().map_err(io_error)?.is_file() {
            continue;
        }
        let meta = e.metadata().map_err(io_error)?;
        logical = logical.saturating_add(meta.len());
        #[cfg(unix)]
        let first = {
            use std::os::unix::fs::MetadataExt;
            seen.insert((meta.dev(), meta.ino()))
        };
        #[cfg(not(unix))]
        let first = {
            let name = e.file_name().to_string_lossy().to_string();
            !valid_hex(&name, 32) || seen.insert(name)
        };
        if first {
            unique = unique.saturating_add(meta.len());
        }
    }
    Ok((logical, unique))
}

#[test]
fn free_space_must_cover_the_capture_and_leave_a_reserve() {
    assert!(budget(None, 0).is_err());
    assert!(budget(Some(RESERVE + 9), 10).is_err());
    assert!(budget(Some(RESERVE + 10), 10).is_ok());
    assert!(budget(Some(u64::MAX), u64::MAX).is_err());
}
