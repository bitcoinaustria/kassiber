//! A data folder another Bitcoin Core created. Kassiber runs its own Core on it
//! and must not cost the user any blocks: the folder keeps its prune target, an
//! archive is never pruned, and settings Kassiber cannot honor are refused.
use super::*;
use kassiber_paths::{read_small_regular_file, Context};
use kassiber_setup::core_credentials::main_settings;
use std::collections::BTreeMap;

/// Where one network's data lies. Tests run Core on regtest.
fn chain_dir(data: &Path) -> PathBuf {
    #[cfg(test)]
    let data = data.join("regtest");
    data.to_path_buf()
}

pub fn holds_node(folder: &Path) -> bool {
    kassiber_paths::bitcoin_core::is_data_dir(&chain_dir(folder))
}

/// The `-prune` value that keeps every block the folder has: 0 for an archive,
/// 1 where the user prunes by hand, else a target in MiB.
pub fn prune_target(data: &Path) -> Result<u64> {
    let settings = settings(data)?;
    // Kassiber's Core reads neither file, so blocks kept elsewhere or options
    // included from another file would be missed.
    if ["blocksdir", "includeconf"]
        .iter()
        .any(|key| settings.contains_key(*key))
    {
        return Err("existing_settings");
    }
    let configured = match settings.get("prune").map(String::as_str) {
        None | Some("" | "0" | "false") => 0,
        Some(value) => value.parse::<u64>().map_err(|_| "existing_settings")?,
    };
    let blocks = chain_dir(data).join("blocks");
    let mut first = false;
    let mut bytes = 0;
    for entry in fs::read_dir(&blocks).map_err(|_| "storage")? {
        let entry = entry.map_err(|_| "storage")?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| {
            (name.starts_with("blk") || name.starts_with("rev")) && name.ends_with(".dat")
        }) else {
            continue;
        };
        first |= name == "blk00000.dat";
        bytes += entry.metadata().map_err(|_| "storage")?.len();
    }
    if bytes == 0 {
        return Err("storage");
    }
    Ok(match configured {
        0 if first => 0,
        // Core deletes the oldest file first. The folder was pruned with a
        // target nobody wrote down, so allow at least what it holds now.
        0 => (bytes >> 20).saturating_add(1).max(PRUNED_MIB),
        target => target,
    })
}

/// Options the folder's own Core ran with: `settings.json` (written by the Core
/// app) over the `bitcoin.conf` in the folder or the one that names it.
fn settings(data: &Path) -> Result<BTreeMap<String, String>> {
    let read = |path: &Path| -> Result<Option<Vec<u8>>> {
        if path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        // Follow a link here: the file is only read, for two options.
        let path = kassiber_paths::canonicalize(path).map_err(|_| "existing_settings")?;
        read_small_regular_file(&path, 1024 * 1024)
            .map(Some)
            .ok_or("existing_settings")
    };
    let conf = |path: &Path| -> Result<Option<BTreeMap<String, String>>> {
        Ok(read(path)?.map(|bytes| main_settings(&String::from_utf8_lossy(&bytes))))
    };
    let context = Context::from_env().map_err(|_| "storage")?;
    let mut found = BTreeMap::new();
    for dir in context.bitcoin_core_dirs() {
        let Some(options) = conf(&dir.join("bitcoin.conf"))? else {
            continue;
        };
        let names_it = options
            .get("datadir")
            .and_then(|raw| context.expand_user(Path::new(raw)).ok())
            .and_then(|path| kassiber_paths::canonicalize(&path).ok())
            .is_some_and(|path| path == data);
        if names_it {
            found.extend(options);
        }
    }
    found.extend(conf(&data.join("bitcoin.conf"))?.unwrap_or_default());
    if let Some(bytes) = read(&chain_dir(data).join("settings.json"))? {
        let saved: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| "existing_settings")?;
        for (key, value) in saved.as_object().ok_or("existing_settings")? {
            let value = match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            found.insert(key.clone(), value);
        }
    }
    Ok(found)
}

/// Core cannot build its block filter index once old blocks are gone, and
/// refuses to start when asked to. Wallet scans work without it.
pub fn can_index(data: &Path, target: u64) -> bool {
    target == 0 || chain_dir(data).join("indexes/blockfilter/basic").is_dir()
}

/// Whether another Core has the folder open.
pub fn in_use(data: &Path) -> Result<bool> {
    let path = chain_dir(data).join(".lock");
    let file = match fs::File::options().read(true).write(true).open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("storage"),
    };
    #[cfg(unix)]
    {
        // Core holds a POSIX record lock, which `File::try_lock` does not see.
        use nix::{fcntl, libc};
        let mut lock = libc::flock {
            l_type: libc::F_WRLCK as _,
            l_whence: libc::SEEK_SET as _,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        fcntl::fcntl(&file, fcntl::FcntlArg::F_GETLK(&mut lock)).map_err(|_| "storage")?;
        Ok(lock.l_type != libc::F_UNLCK as libc::c_short)
    }
    #[cfg(not(unix))]
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(_) => Err("storage"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(root: &Path, files: &[&str]) -> PathBuf {
        let data = kassiber_paths::canonicalize(root).unwrap().join("Bitcoin");
        fs::create_dir_all(data.join("regtest/blocks")).unwrap();
        fs::create_dir_all(data.join("regtest/chainstate")).unwrap();
        for file in files {
            fs::write(data.join("regtest/blocks").join(file), [0; 64]).unwrap();
        }
        data
    }

    #[test]
    fn an_existing_folder_keeps_every_block_it_has() {
        let archive = tempfile::tempdir().unwrap();
        let data = node(archive.path(), &["blk00000.dat", "rev00000.dat"]);
        assert!(holds_node(&data) && !holds_node(archive.path()));
        assert_eq!(prune_target(&data), Ok(0));
        assert!(can_index(&data, 0));
        // Pruning that has not deleted anything yet is still the user's choice.
        fs::write(data.join("bitcoin.conf"), "[main]\nprune=50000\n").unwrap();
        assert_eq!(prune_target(&data), Ok(50000));
        // The app's own setting wins over bitcoin.conf, as in Core.
        fs::write(data.join("regtest/settings.json"), r#"{"prune":"1"}"#).unwrap();
        assert_eq!(prune_target(&data), Ok(1));

        let pruned = tempfile::tempdir().unwrap();
        let data = node(pruned.path(), &["blk00007.dat", "rev00007.dat"]);
        assert_eq!(prune_target(&data), Ok(PRUNED_MIB));
        assert!(!can_index(&data, PRUNED_MIB));
        fs::create_dir_all(data.join("regtest/indexes/blockfilter/basic")).unwrap();
        assert!(can_index(&data, PRUNED_MIB));
        // An unknown target never drops below what the folder holds.
        let large = fs::File::create(data.join("regtest/blocks/blk00008.dat")).unwrap();
        large.set_len(20 << 30).unwrap();
        assert_eq!(prune_target(&data), Ok((20 << 10) + 1));
    }

    #[test]
    fn settings_kassiber_would_ignore_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let data = node(temp.path(), &["blk00000.dat"]);
        for conf in [
            "blocksdir=/elsewhere",
            "includeconf=more.conf",
            "prune=lots",
        ] {
            fs::write(data.join("bitcoin.conf"), conf).unwrap();
            assert_eq!(prune_target(&data), Err("existing_settings"), "{conf}");
        }
        fs::remove_file(data.join("bitcoin.conf")).unwrap();
        fs::write(data.join("regtest/settings.json"), "not json").unwrap();
        assert_eq!(prune_target(&data), Err("existing_settings"));
        fs::remove_file(data.join("regtest/settings.json")).unwrap();
        fs::remove_file(data.join("regtest/blocks/blk00000.dat")).unwrap();
        assert_eq!(prune_target(&data), Err("storage"));
    }
}
