//! Publish a private file under a new name in an existing directory.
//! Compiled by both Store and the standalone desktop workspace.
use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    NotSaved(io::ErrorKind),
    /// The complete file was published, but its directory sync failed.
    DirectorySync,
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::NotSaved(error.kind())
    }
}

pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), SaveError> {
    publish_new(path, |file| file.write_all(bytes), sync_directory)
}

fn sync_directory(parent: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    std::fs::File::open(parent)?.sync_all()?;
    #[cfg(windows)]
    let _ = parent; // Same directory sync contract as layout::write_export.
    Ok(())
}

pub(super) fn publish_new(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
    sync: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), SaveError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    write(staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    // The target may have appeared since the picker or name allocator ran.
    staged.persist_noclobber(path).map_err(|e| e.error)?;
    sync(parent).map_err(|_| SaveError::DirectorySync)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_competing_writer_keeps_the_name_even_after_staging_started() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("receipt.pdf");
        let result = publish_new(
            &path,
            |file| {
                file.write_all(b"receipt")?;
                std::fs::write(&path, b"other")
            },
            |_| panic!("no directory sync on collision"),
        );
        assert_eq!(
            result,
            Err(SaveError::NotSaved(io::ErrorKind::AlreadyExists))
        );
        assert_eq!(std::fs::read(path).unwrap(), b"other");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn sync_failure_after_publication_leaves_the_complete_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("receipt.pdf");
        let result = publish_new(
            &path,
            |file| file.write_all(b"receipt"),
            |parent| {
                assert_eq!(parent, dir.path());
                assert_eq!(std::fs::read(&path)?, b"receipt");
                Err(io::Error::other("sync failed"))
            },
        );
        assert_eq!(result, Err(SaveError::DirectorySync));
        assert_eq!(std::fs::read(path).unwrap(), b"receipt");
    }
}
