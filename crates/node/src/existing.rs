//! A data folder another Bitcoin Core created. Kassiber runs its own Core on it
//! and must not cost the user any blocks. How the owner prunes can depend on two
//! configuration files, the app's settings and the command line, so Kassiber does
//! not interpret it: its Core never deletes a block here by itself.
use super::*;

/// Where one network's data lies. Tests run Core on regtest.
fn chain_dir(data: &Path) -> PathBuf {
    #[cfg(test)]
    let data = data.join("regtest");
    data.to_path_buf()
}

pub fn holds_node(folder: &Path) -> bool {
    kassiber_paths::bitcoin_core::is_data_dir(&chain_dir(folder))
}

/// Whether the blocks lie in the folder itself. A node with `-blocksdir` keeps
/// only their index here.
pub fn has_blocks(data: &Path) -> bool {
    fs::read_dir(chain_dir(data).join("blocks")).is_ok_and(|mut entries| {
        entries.any(|entry| {
            entry.is_ok_and(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("blk") && name.ends_with(".dat"))
            })
        })
    })
}

/// Whether old blocks are gone. Core deletes the oldest file first.
pub fn pruned(data: &Path) -> bool {
    !chain_dir(data).join("blocks/blk00000.dat").is_file()
}

/// Core's `-prune` for the folder. 1 allows deleting blocks only on request,
/// which Kassiber never makes. 0 is refused by Core once blocks are gone.
pub fn prune_flag(pruned: bool) -> u64 {
    u64::from(pruned)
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

    #[test]
    fn only_the_blocks_decide_the_mode_and_no_mode_prunes_by_itself() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("Bitcoin");
        let blocks = data.join("regtest/blocks");
        fs::create_dir_all(&blocks).unwrap();
        assert!(!holds_node(&data));
        fs::create_dir_all(data.join("regtest/chainstate")).unwrap();
        assert!(holds_node(&data) && !holds_node(temp.path()));
        assert!(!has_blocks(&data), "blocks kept in another folder");
        fs::write(blocks.join("blk00007.dat"), "").unwrap();
        assert!(has_blocks(&data) && pruned(&data));
        fs::write(blocks.join("blk00000.dat"), "").unwrap();
        // Whatever the owner configured, and for whichever start.
        fs::write(data.join("bitcoin.conf"), "prune=550\n").unwrap();
        assert!(!pruned(&data));
        // Core prunes by itself from 550 upwards.
        assert_eq!((prune_flag(false), prune_flag(true)), (0, 1));
    }
}
