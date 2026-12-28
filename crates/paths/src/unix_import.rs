//! Keep the selected directory chain open throughout a Smart Import visit.
//! Every lookup after `/` uses a single name relative to an open directory.
use nix::{
    dir::Dir,
    fcntl::{open, openat, AtFlags, OFlag},
    sys::stat::{fstat, fstatat, FileStat, Mode, SFlag},
};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, Metadata},
    io::{self, ErrorKind},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    rc::Rc,
};

fn refused() -> io::Error {
    ErrorKind::PermissionDenied.into()
}

fn flags() -> OFlag {
    OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY
}

fn check(opened: &File, expected: FileStat) -> io::Result<()> {
    let actual = fstat(opened)?;
    if (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino) {
        return Err(refused());
    }
    Ok(())
}

/// The selected file or directory and each parent paired with its child's name.
#[derive(Clone)]
pub struct ImportEntry {
    parents: Vec<(Rc<File>, OsString)>,
    entry: Rc<File>,
    path: PathBuf,
}

impl ImportEntry {
    pub fn inspect(path: &Path) -> io::Result<Self> {
        if !crate::core_storage::local_path(path) {
            return Err(refused());
        }
        let root = open("/", flags() | OFlag::O_DIRECTORY, Mode::empty())?;
        let mut selected = Self {
            parents: Vec::new(),
            entry: Rc::new(root.into()),
            path: PathBuf::from("/"),
        };
        let mut components = path.components().skip(1).peekable();
        let raw = path.as_os_str().as_bytes();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err(refused());
            };
            let directory =
                components.peek().is_some() || raw.ends_with(b"/") || raw.ends_with(b"/.");
            selected.descend(name, directory)?;
        }
        selected.verify()?;
        Ok(selected)
    }

    fn descend(&mut self, name: &OsStr, directory: bool) -> io::Result<()> {
        let parent = self.entry.as_ref();
        let before = fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW)?;
        let kind = SFlag::from_bits_truncate(before.st_mode) & SFlag::S_IFMT;
        let mut options = flags();
        if kind == SFlag::S_IFDIR {
            options |= OFlag::O_DIRECTORY;
        } else if directory || kind != SFlag::S_IFREG {
            return Err(refused());
        }
        let file = File::from(openat(parent, name, options, Mode::empty())?);
        check(&file, before)?;
        self.parents.push((self.entry.clone(), name.to_owned()));
        self.entry = Rc::new(file);
        self.path.push(name);
        Ok(())
    }

    // Renames do not redirect pinned handles. Also refuse a selection if a
    // name no longer identifies its pinned object when we use it.
    pub fn verify(&self) -> io::Result<()> {
        let mut child = &self.entry;
        for (parent, name) in self.parents.iter().rev() {
            check(
                child,
                fstatat(
                    parent.as_ref(),
                    name.as_os_str(),
                    AtFlags::AT_SYMLINK_NOFOLLOW,
                )?,
            )?;
            child = parent;
        }
        Ok(())
    }

    /// Remove a verified regular file from its pinned directory. Used only
    /// after durably storing and comparing the managed attachment's bytes.
    pub fn unlink_verified_file(self) -> io::Result<()> {
        self.reader()?;
        let (parent, name) = self.parents.last().ok_or_else(refused)?;
        nix::unistd::unlinkat(
            parent.as_ref(),
            name.as_os_str(),
            nix::unistd::UnlinkatFlags::NoRemoveDir,
        )?;
        parent.sync_all()
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        self.entry.metadata()
    }

    pub fn reader(&self) -> io::Result<&File> {
        self.verify()?;
        if !self.metadata()?.is_file() {
            return Err(refused());
        }
        Ok(&self.entry)
    }

    /// Iterate lazily so the caller can enforce its entry and time budgets.
    pub fn children(&self) -> io::Result<impl Iterator<Item = io::Result<(PathBuf, u64)>> + '_> {
        self.verify()?;
        let dir = Dir::openat(
            self.entry.as_ref(),
            ".",
            flags() | OFlag::O_DIRECTORY,
            Mode::empty(),
        )?;
        Ok(dir.into_iter().filter_map(|entry| {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => return Some(Err(error.into())),
            };
            let name = entry.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                return None;
            }
            Some(Ok((self.path.join(OsStr::from_bytes(name)), entry.ino())))
        }))
    }

    pub fn child(&self, path: &Path, inode: u64) -> io::Result<Self> {
        if !crate::core_storage::local_path(path) || path.parent() != Some(&self.path) {
            return Err(refused());
        }
        self.verify()?;
        let mut child = self.clone();
        child.descend(path.file_name().ok_or_else(refused)?, false)?;
        if child.metadata()?.ino() != inode {
            return Err(refused());
        }
        Ok(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn renamed_ancestor_cannot_redirect_enumeration_or_reading() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let selected = root.join("selected");
        let nested = selected.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("export"), "first").unwrap();
        let folder = ImportEntry::inspect(&nested).unwrap();
        let mut entries = folder.children().unwrap();
        let (path, inode) = folder.children().unwrap().next().unwrap().unwrap();
        let file = folder.child(&path, inode).unwrap();
        assert_eq!(file.reader().unwrap().metadata().unwrap().ino(), inode);

        fs::rename(&selected, root.join("moved")).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::write(&path, "other").unwrap();
        // The iterator still observes the original directory. Fresh operations
        // on either inspected entry reject the changed parent binding.
        assert_eq!(entries.next().unwrap().unwrap().1, inode);
        assert!(folder.children().is_err());
        assert!(folder.child(&path, inode).is_err());
        assert!(file.reader().is_err());
    }

    #[test]
    fn replaced_children_links_and_special_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("export");
        fs::write(&path, "first").unwrap();
        let folder = ImportEntry::inspect(&root).unwrap();
        let (_, inode) = folder.children().unwrap().next().unwrap().unwrap();
        let file = folder.child(&path, inode).unwrap();
        fs::rename(&path, root.join("original")).unwrap();
        fs::write(&path, "other").unwrap();
        assert!(folder.child(&path, inode).is_err());
        assert!(file.reader().is_err());
        let link = root.join("link");
        symlink(&root, &link).unwrap();
        let pipe = root.join("pipe");
        nix::unistd::mkfifo(&pipe, Mode::S_IRUSR).unwrap();
        for entry in [
            link.join("export"),
            link,
            pipe,
            path.join("."),
            root.join("../export"),
        ] {
            assert!(ImportEntry::inspect(&entry).is_err());
        }
    }
}
