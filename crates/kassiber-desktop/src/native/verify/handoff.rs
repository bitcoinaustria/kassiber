//! The OS chooses a handler by name and may read the file after Kassiber
//! exits. Never dispatch the original path, even for a user-picked download.
use super::{Verified, can_install};
use bitcoin::hashes::{Hash, sha256};
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub struct Installer {
    // Hold the checked inode (and on Windows deny writes/deletion) until launch.
    _file: File,
    checked: Metadata,
    path: PathBuf,
    dir: tempfile::TempDir,
}

impl Installer {
    pub(super) fn prepare(source: &Path, verified: &Verified) -> io::Result<Self> {
        if !can_install(verified) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let source = kassiber_paths::open_regular_nofollow(source)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix("Kassiber-install-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir()?;
        let path = dir.path().join(&verified.artifact);
        let mut copy = File::create_new(&path)?;
        const LIMIT: u64 = 1024 * 1024 * 1024;
        if io::copy(&mut source.take(LIMIT + 1), &mut copy)? > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        drop(copy);
        super::super::update::mark_download(&path).map_err(io::Error::other)?;

        #[cfg(windows)]
        let mut file = {
            use std::os::windows::fs::OpenOptionsExt;
            File::options()
                .read(true)
                .share_mode(1 /* FILE_SHARE_READ */)
                .open(&path)?
        };
        #[cfg(not(windows))]
        let mut file = kassiber_paths::open_regular_nofollow(&path)?;
        let checked = file.metadata()?;
        let mut engine = sha256::Hash::engine();
        io::copy(&mut file, &mut engine)?;
        if sha256::Hash::from_engine(engine).to_string() != verified.sha256 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            _file: file,
            checked,
            path,
            dir,
        })
    }

    fn intact(&self) -> bool {
        let Ok(current) = self.path.symlink_metadata() else {
            return false;
        };
        if !current.is_file() || current.len() != self.checked.len() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            current.dev() == self.checked.dev()
                && current.ino() == self.checked.ino()
                && current.ctime() == self.checked.ctime()
                && current.ctime_nsec() == self.checked.ctime_nsec()
        }
        #[cfg(not(unix))]
        {
            current
                .modified()
                .is_ok_and(|t| self.checked.modified().ok() == Some(t))
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn open_linux(self) -> Option<std::sync::mpsc::Receiver<bool>> {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("kassiber-open-installer".into())
            .spawn(move || {
                let opened = self.intact()
                    && !crate::persist::file::tooling_run()
                    && std::process::Command::new("xdg-open")
                        .arg(&self.path)
                        .status()
                        .is_ok_and(|status| status.success());
                if opened {
                    let _ = self.dir.keep();
                }
                let _ = send.send(opened);
            })
            .ok()?;
        Some(receive)
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn open(self) -> bool {
        if !self.intact() || !crate::txdetail::open_external(&self.path) {
            return false;
        }
        // The system opener is asynchronous. Let the OS clean its temporary
        // directory. All refusal, cancellation and closed-dialog paths drop it.
        let _ = self.dir.keep();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_private_copy_with_the_signed_name_and_bytes_can_open() {
        let Some(&artifact) = super::super::installers().first() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("renamed.download");
        std::fs::write(&original, b"installer").unwrap();
        let mut verified = Verified {
            artifact: artifact.into(),
            file: "renamed.download".into(),
            sha256: sha256::Hash::hash(b"installer").to_string(),
            version: "2.0.0".into(),
            signer_fingerprint: "SHA256:second".into(),
            built_in_key: true,
            manifest_source: "files".into(),
            newer_than_running: true,
        };
        let staged = Installer::prepare(&original, &verified).unwrap();
        let path = staged.path.clone();
        assert_eq!(path.file_name().unwrap(), artifact);
        std::fs::write(&original, b"different").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"installer");
        assert!(staged.intact());
        assert!(Installer::prepare(&original, &verified).is_err());
        #[cfg(unix)]
        {
            std::fs::remove_file(&path).unwrap();
            std::fs::write(&path, b"different").unwrap();
            assert!(!staged.intact());
        }
        drop(staged);
        assert!(!path.exists());
        verified.artifact = "../outside".into();
        assert!(Installer::prepare(&original, &verified).is_err());
    }
}
