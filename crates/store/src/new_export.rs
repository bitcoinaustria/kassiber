//! Publish a private file under a new name in an existing directory.
//! Compiled by both Store and the standalone desktop workspace.
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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

/// Save the check code of `export` beside it as `<its name>.verify-qr.png`,
/// with no wider permissions than the export's own. An existing file is kept
/// and the new one numbered; `true` reports that. A folder gets a sibling,
/// never a member.
pub fn write_companion(export: &Path, bytes: &[u8]) -> (PathBuf, bool, Result<(), SaveError>) {
    let mut path = export.to_owned();
    let (Some(name), Ok(like)) = (export.file_name(), std::fs::metadata(export)) else {
        let missing = SaveError::NotSaved(io::ErrorKind::NotFound);
        return (path, false, Err(missing));
    };
    for number in 1..1000 {
        let mut companion = name.to_owned();
        companion.push(".verify-qr");
        if number > 1 {
            companion.push(format!("-{number}"));
        }
        companion.push(".png");
        path = export.with_file_name(companion);
        let result = publish_new(
            &path,
            |file| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = like.permissions().mode() & 0o666;
                    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                }
                #[cfg(not(unix))]
                let _ = &like;
                file.write_all(bytes)
            },
            sync_directory,
        );
        if result != Err(SaveError::NotSaved(io::ErrorKind::AlreadyExists)) {
            return (path, number > 1, result);
        }
    }
    let taken = SaveError::NotSaved(io::ErrorKind::AlreadyExists);
    (path, true, Err(taken))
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
    fn companions_keep_earlier_ones_and_the_exports_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let export = dir.path().join("report.pdf");
        std::fs::write(&export, b"report").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&export, std::os::unix::fs::PermissionsExt::from_mode(0o640))
            .unwrap();
        let names = ["report.pdf.verify-qr.png", "report.pdf.verify-qr-2.png"];
        for (number, name) in names.into_iter().enumerate() {
            let (path, earlier, result) = write_companion(&export, &[number as u8]);
            assert_eq!(result, Ok(()));
            assert_eq!((path, earlier), (dir.path().join(name), number > 0));
        }
        let first = dir.path().join(names[0]);
        assert_eq!(std::fs::read(&first).unwrap(), [0]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = first.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o640);
        }
        assert_eq!(std::fs::read(&export).unwrap(), b"report");
        assert_eq!(dir.path().read_dir().unwrap().count(), 3);
        let gone = write_companion(&dir.path().join("gone.pdf"), b"");
        assert_eq!(gone.2, Err(SaveError::NotSaved(io::ErrorKind::NotFound)));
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
