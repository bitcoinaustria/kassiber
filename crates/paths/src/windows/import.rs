//! Windows handles for a local Smart Import selection. Open each component
//! without following a reparse point and keep the directories open while
//! listing children or validating the reader.
use super::{handle_info, python_resolved_path, wide};
use std::ffi::OsString;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Component, Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileType, GetFinalPathNameByHandleW, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_TRAVERSE, FILE_TYPE_DISK, VOLUME_NAME_DOS,
};

fn refused() -> io::Error {
    ErrorKind::PermissionDenied.into()
}

fn checked_identity(file: &File, expected: &Path) -> io::Result<(u32, u32, u32)> {
    let handle = file.as_raw_handle();
    // SAFETY: the File owns the live handle for both calls.
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
        return Err(refused());
    }
    let info = handle_info(file).map_err(|_| refused())?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(refused());
    }
    let mut buffer = vec![0u16; 32768];
    // SAFETY: the buffer is writable for exactly the supplied UTF-16 capacity.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            handle,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(refused());
    }
    let actual = PathBuf::from(OsString::from_wide(&buffer[..len]));
    if python_resolved_path(&actual) != expected {
        return Err(refused());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

/// Keep the checked path components pinned until the caller finishes its visit.
pub struct ImportEntry<'a> {
    path: &'a Path,
    _parents: Vec<File>,
    entry: File,
    identity: (u32, u32, u32),
}

impl<'a> ImportEntry<'a> {
    pub fn inspect(path: &'a Path) -> io::Result<Self> {
        if !crate::core_storage::local_path(path)
            || path.components().any(
                |c| matches!(c, Component::Normal(name) if name.as_encoded_bytes().contains(&b':')),
            )
        {
            return Err(refused());
        }
        let mut components = path.ancestors().collect::<Vec<_>>();
        let root = wide(components.last().ok_or_else(refused)?);
        // SAFETY: local_path requires an absolute disk path, wide adds the NUL.
        // Accept removable, fixed, optical and RAM drives, never mapped shares.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6) {
            return Err(refused());
        }
        let mut parents = Vec::new();
        while let Some(component) = components.pop() {
            // Deny writes and deletion while walking each checked parent.
            let mut options = OpenOptions::new();
            options
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
            if components.is_empty() {
                let entry = options.read(true).open(component)?;
                let identity = checked_identity(&entry, component)?;
                return Ok(Self {
                    path,
                    _parents: parents,
                    entry,
                    identity,
                });
            }
            let parent = options
                .access_mode(FILE_READ_ATTRIBUTES | FILE_TRAVERSE)
                .open(component)?;
            checked_identity(&parent, component)?;
            if !parent.metadata()?.is_dir() {
                return Err(refused());
            }
            parents.push(parent);
        }
        Err(refused())
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        self.entry.metadata()
    }

    /// Read through the very handle that supplied the size. Check its current
    /// name, attributes and identity again immediately before returning it.
    pub fn reader(&self) -> io::Result<&File> {
        if !self.entry.metadata()?.is_file()
            || checked_identity(&self.entry, self.path)? != self.identity
        {
            return Err(refused());
        }
        Ok(&self.entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::Read,
        os::windows::fs::{symlink_dir, symlink_file},
    };

    #[test]
    fn checked_import_reads_only_the_inspected_local_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::canonicalize(dir.path()).unwrap();
        let selected = root.join("selected");
        fs::create_dir(&selected).unwrap();
        let path = selected.join("history.csv");
        let other = root.join("other.csv");
        fs::write(&path, "inside").unwrap();
        assert!(ImportEntry::inspect(&selected).unwrap().reader().is_err());
        let mut checked = ImportEntry::inspect(&path).unwrap();
        assert!(fs::rename(&selected, root.join("moved")).is_err());
        let mut text = String::new();
        checked.reader().unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "inside");
        // A different handle fails even when the file is the same size.
        fs::write(&other, "second").unwrap();
        let wrong = File::open(&other).unwrap();
        assert!(checked_identity(&wrong, &path).is_err());
        checked.identity = checked_identity(&wrong, &other).unwrap();
        assert!(checked.reader().is_err());
        assert!(ImportEntry::inspect(&selected.join("..").join("other.csv")).is_err());
        assert!(ImportEntry::inspect(&selected.join("history.csv:stream")).is_err());
    }

    #[test]
    fn checked_import_refuses_reparse_points_at_the_leaf_and_in_parents() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::canonicalize(dir.path()).unwrap();
        let actual = root.join("actual");
        fs::create_dir(&actual).unwrap();
        fs::write(actual.join("export.csv"), "rows").unwrap();
        let parent = root.join("linked");
        if let Err(error) = symlink_dir(&actual, &parent) {
            // Windows without Developer Mode may lack the symlink privilege.
            assert_eq!(error.raw_os_error(), Some(1314));
            return;
        }
        let leaf = root.join("leaf.csv");
        symlink_file(actual.join("export.csv"), &leaf).unwrap();
        for path in [&leaf, &parent, &parent.join("export.csv")] {
            assert!(ImportEntry::inspect(path).is_err());
        }
    }
}
