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
/// 1 to never prune on its own, else the user's target in MiB.
pub fn prune_target(data: &Path) -> Result<u64> {
    let settings = settings(data)?;
    // Kassiber's Core reads neither file, so blocks kept elsewhere or options
    // included from another file would be missed.
    if ["blocksdir", "includeconf", "noprune", "noblocksdir"]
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
    match configured {
        0 if first => Ok(0),
        // The folder was pruned with a target nobody wrote down. Core prunes
        // before it reaches a target, so any guess could delete blocks.
        0 => Ok(1),
        // Core refuses automatic targets below 550 MiB.
        2..550 => Err("existing_settings"),
        // Core deletes the oldest file first. Files that outgrew the target with
        // the oldest still here were never pruned with it: the setting is new or
        // was overridden, and applying it would delete an archive.
        target if target > 1 && first && bytes >> 20 >= target => Err("existing_settings"),
        target => Ok(target),
    }
}

/// The target for this start. The owner may have run their own Core and changed
/// its limit since the last one, and an old, lower limit would delete the blocks
/// kept since. A folder that changed between archive and pruned is refused.
pub fn current_target(data: &Path, saved: u64) -> Result<u64> {
    let target = prune_target(data)?;
    if (target > 0) != (saved > 0) {
        return Err("existing_settings");
    }
    Ok(target)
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
    let own = conf(&data.join("bitcoin.conf"))?;
    let mut found = own.clone().unwrap_or_default();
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
            // Core ignores the folder's own file when another one names the
            // folder, but reads it after `-datadir`. How the node was started is
            // unknown, so both must say the same about pruning.
            if own
                .as_ref()
                .is_some_and(|own| own.get("prune") != options.get("prune"))
            {
                return Err("existing_settings");
            }
            found.extend(options);
        }
    }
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

/// The indexes Core must maintain. A pruned node cannot build one later, so it
/// keeps exactly those its owner runs: without them, pruning would delete blocks
/// an index still needs. Wallet scans work without the block filter index.
pub fn indexes(data: &Path, target: u64) -> Result<Vec<&'static str>> {
    if target == 0 {
        return Ok(vec!["-blockfilterindex=1"]);
    }
    let settings = settings(data)?;
    let enabled = |key: &str| {
        settings
            .get(key)
            .is_some_and(|value| !matches!(value.as_str(), "" | "0" | "false"))
    };
    Ok([
        ("blockfilterindex", "-blockfilterindex=1"),
        ("coinstatsindex", "-coinstatsindex=1"),
    ]
    .into_iter()
    .filter(|(key, _)| enabled(key))
    .map(|(_, flag)| flag)
    .collect())
}

/// Kassiber's own wallet folder beside the node's. Core loads an unnamed wallet
/// it finds in its wallet folder by itself, and that one may hold spending keys.
pub fn wallet_dir(data: &Path) -> Result<PathBuf> {
    let dir = data.join("kassiber-wallets");
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err("storage"),
    }
    check_owned(&dir)?;
    Ok(dir)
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
        assert_eq!(indexes(&data, 0), Ok(vec!["-blockfilterindex=1"]));
        // Pruning that has not deleted anything yet is still the user's choice.
        fs::write(data.join("bitcoin.conf"), "[main]\nprune=50000\n").unwrap();
        assert_eq!(prune_target(&data), Ok(50000));
        // The app's own setting wins over bitcoin.conf, as in Core.
        fs::write(data.join("regtest/settings.json"), r#"{"prune":"1"}"#).unwrap();
        assert_eq!(prune_target(&data), Ok(1));

        let pruned = tempfile::tempdir().unwrap();
        let data = node(pruned.path(), &["blk00007.dat", "rev00007.dat"]);
        assert_eq!(prune_target(&data), Ok(1), "an unknown target never prunes");
        // A leftover index folder may lag behind; only one in use is kept.
        fs::create_dir_all(data.join("regtest/indexes/blockfilter/basic")).unwrap();
        assert_eq!(indexes(&data, 1), Ok(vec![]));
        fs::write(
            data.join("bitcoin.conf"),
            "blockfilterindex=basic\ncoinstatsindex=1\n",
        )
        .unwrap();
        assert_eq!(
            indexes(&data, 1),
            Ok(vec!["-blockfilterindex=1", "-coinstatsindex=1"])
        );
    }

    #[test]
    fn every_start_follows_the_owners_current_limit() {
        let temp = tempfile::tempdir().unwrap();
        let data = node(temp.path(), &["blk00007.dat"]);
        let conf = |text: &str| fs::write(data.join("bitcoin.conf"), text).unwrap();
        conf("prune=10000\n");
        let saved = prune_target(&data).unwrap();
        assert_eq!(current_target(&data, saved), Ok(10000));
        conf("prune=50000\n");
        assert_eq!(current_target(&data, saved), Ok(50000));
        conf("");
        assert_eq!(current_target(&data, saved), Ok(1), "no limit, no pruning");
        // Rebuilt as an archive, and the other way round.
        fs::write(data.join("regtest/blocks/blk00000.dat"), [0; 64]).unwrap();
        assert_eq!(current_target(&data, saved), Err("existing_settings"));
        assert_eq!(current_target(&data, 0), Ok(0));
        conf("prune=50000\n");
        assert_eq!(current_target(&data, 0), Err("existing_settings"));
    }

    #[test]
    fn a_prune_value_that_would_delete_an_archive_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let data = node(temp.path(), &["blk00000.dat"]);
        let conf = |text: &str| fs::write(data.join("bitcoin.conf"), text).unwrap();
        // Core takes the first value, and [main] before the global section.
        conf("prune=0\nprune=10240\n");
        assert_eq!(prune_target(&data), Ok(0));
        conf("prune=10240 # soon\n[main]\nprune=0\n");
        assert_eq!(prune_target(&data), Ok(0));
        conf("[test]\nprune=10240\n");
        assert_eq!(prune_target(&data), Ok(0));
        let blocks = fs::File::create(data.join("regtest/blocks/blk00001.dat")).unwrap();
        blocks.set_len(20 << 30).unwrap();
        conf("prune=10240\n");
        assert_eq!(prune_target(&data), Err("existing_settings"));
        conf("prune=30000\n");
        assert_eq!(prune_target(&data), Ok(30000));
    }

    #[test]
    fn settings_kassiber_would_ignore_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let data = node(temp.path(), &["blk00000.dat"]);
        for conf in [
            "blocksdir=/elsewhere",
            "includeconf=more.conf",
            "prune=lots",
            "prune=549",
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
