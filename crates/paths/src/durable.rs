//! Explicit storage publication, separate from read-only path resolution.
use std::{io, path::Path};

/// Rename atomically without replacing any existing file or directory.
/// No copy/delete or check-then-overwriting-rename fallback is permitted.
pub fn rename_noreplace(source: &Path, target: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use nix::fcntl::{renameat2, RenameFlags, AT_FDCWD};
        renameat2(
            AT_FDCWD,
            source,
            AT_FDCWD,
            target,
            RenameFlags::RENAME_NOREPLACE,
        )
        .map_err(io::Error::from)
    }
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let source = CString::new(source.as_os_str().as_bytes())?;
        let target = CString::new(target.as_os_str().as_bytes())?;
        // SAFETY: both paths are live NUL-terminated strings. RENAME_EXCL
        // refuses every pre-existing target, including dangling symlinks.
        if unsafe {
            nix::libc::renamex_np(source.as_ptr(), target.as_ptr(), nix::libc::RENAME_EXCL)
        } == 0
        {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        move_write_through(source, target, false)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (source, target);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "exclusive rename is unavailable",
        ))
    }
}

#[cfg(windows)]
fn move_write_through(source: &Path, target: &Path, replace: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let target: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    if source[..source.len() - 1].contains(&0) || target[..target.len() - 1].contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains NUL",
        ));
    }
    // Never allow a cross-volume copy/delete fallback.
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    // SAFETY: both UTF-16 buffers are NUL-terminated and live throughout the call.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), flags) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Publish a same-directory temporary file with a write-through rename.
/// Only request replacement after locking and verifying the old revision.
#[cfg(windows)]
pub fn publish_write_through(
    staged: tempfile::NamedTempFile,
    target: &Path,
    replace: bool,
) -> io::Result<()> {
    // keep clears FILE_ATTRIBUTE_TEMPORARY. Re-arm cleanup until the move
    // succeeds, since the staged artifact may contain plaintext.
    let (file, path) = staged.keep().map_err(|e| e.error)?;
    let mut source = tempfile::TempPath::try_from_path(path)?;
    file.sync_all()?;
    move_write_through(&source, target, replace)?;
    source.disable_cleanup(true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn write_through_creation_is_exclusive_and_replacement_clears_temporary_attributes() {
        use std::{io::Write, os::windows::fs::MetadataExt};
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TEMPORARY;
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("history.age");
        let stage = |bytes: &[u8]| {
            let mut file = tempfile::NamedTempFile::new_in(root.path()).unwrap();
            file.write_all(bytes).unwrap();
            file
        };
        publish_write_through(stage(b"one"), &target, false).unwrap();
        let conflict = stage(b"unexpected");
        let temporary = conflict.path().to_owned();
        assert!(publish_write_through(conflict, &target, false).is_err());
        assert!(!temporary.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"one");
        publish_write_through(stage(b"two"), &target, true).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"two");
        assert_eq!(
            target.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_TEMPORARY,
            0
        );
    }

    #[test]
    fn publication_never_replaces_an_existing_copy() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let target = root.path().join("target");
        std::fs::write(&source, b"new").unwrap();
        std::fs::write(&target, b"retained").unwrap();
        assert!(rename_noreplace(&source, &target).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), b"new");
        assert_eq!(std::fs::read(&target).unwrap(), b"retained");
        std::fs::remove_file(&target).unwrap();
        rename_noreplace(&source, &target).unwrap();
        assert!(!source.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }
}
