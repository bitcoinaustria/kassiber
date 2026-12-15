//! Preview a native picker choice without writing to it. Only a confirmed start
//! can create the dedicated child. Never create a missing parent or reuse a
//! pre-existing child, even if a different device has taken the same path.
use super::*;
use kassiber_paths::core_storage::{local_path, Volume, DIR, MARKER};
use sha2::{Digest, Sha256};
use std::io::Write;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Location {
    #[default]
    Local,
    Picked {
        data: PathBuf,
        identity: String,
    },
    Bound(Volume),
}

impl Location {
    pub fn pick(root: &Path, parent: &Path) -> Result<Self> {
        if !local_path(parent)
            || parent.starts_with(root)
            || !kassiber_paths::canonicalize(parent).is_ok_and(|p| p == parent)
        {
            return Err("storage");
        }
        let data = parent.join(DIR);
        if root.starts_with(&data)
            || !data
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err("storage");
        }
        let meta = fs::metadata(parent).map_err(|_| "storage")?;
        if !meta.is_dir() || meta.permissions().readonly() {
            return Err("storage");
        }
        let mut digest = Sha256::new();
        digest.update(data.as_os_str().as_encoded_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            digest.update(meta.dev().to_le_bytes());
            digest.update(meta.ino().to_le_bytes());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            digest.update(meta.creation_time().to_le_bytes());
        }
        Ok(Self::Picked {
            data,
            identity: STANDARD.encode(digest.finalize()),
        })
    }

    pub fn data(&self, root: &Path) -> PathBuf {
        match self {
            Self::Picked { data, .. } => data.clone(),
            Self::Bound(volume) => volume.data.clone(),
            Self::Local => root.join("main"),
        }
    }

    pub fn id(&self) -> Option<String> {
        match self {
            Self::Local => None,
            Self::Picked { identity, .. } => Some(identity.clone()),
            Self::Bound(v) => Some(STANDARD.encode(Sha256::digest(v.id))),
        }
    }

    pub fn connected(&self, root: &Path) -> bool {
        match self {
            Self::Local => true,
            Self::Picked { data, .. } => data
                .parent()
                .is_some_and(|p| Self::pick(root, p).is_ok_and(|new| &new == self)),
            Self::Bound(volume) => volume.connected(),
        }
    }

    pub fn free_space(&self, root: &Path) -> Value {
        if !self.connected(root) {
            return Value::Null;
        }
        match self {
            Self::Picked { data, .. } => available_gb(data.parent().unwrap()),
            Self::Bound(volume) => available_gb(&volume.data),
            Self::Local => available_gb(root.ancestors().find(|p| p.exists()).unwrap_or(root)),
        }
    }

    // Called with the machine supervisor lock held, after the binary check.
    pub fn bind(&self, root: &Path, pruned: bool) -> Result<Self> {
        let saved = storage(root)?;
        if let Some(saved) = saved {
            if saved.pruned != pruned || Self::from(saved.volume) != *self {
                return Err("storage");
            }
            return self.connected(root).then(|| self.clone()).ok_or("drive");
        }
        if !self.connected(root) {
            return Err("drive");
        }
        let mut config = tempfile::NamedTempFile::new_in(root).map_err(|_| "storage")?;
        let location = match self {
            Self::Local => {
                config
                    .write_all(if pruned { b"pruned" } else { b"archive" })
                    .map_err(|_| "storage")?;
                Self::Local
            }
            Self::Bound(_) => return Err("storage"),
            Self::Picked { data, .. } => {
                let mut id = [0; 32];
                getrandom::fill(&mut id).map_err(|_| "storage")?;
                let volume = Volume {
                    data: data.clone(),
                    id,
                };
                serde_json::to_writer(
                    &mut config,
                    &Storage {
                        pruned,
                        volume: Some(volume.clone()),
                    },
                )
                .map_err(|_| "storage")?;
                let builder = fs::DirBuilder::new();
                #[cfg(unix)]
                let mut builder = builder;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                builder.create(data).map_err(|_| "storage")?;
                check_private(data)?;
                let mut file = fs::File::create_new(data.join(MARKER)).map_err(|_| "storage")?;
                file.write_all(&id)
                    .and_then(|_| file.sync_all())
                    .map_err(|_| "storage")?;
                if !volume.connected() {
                    return Err("drive");
                }
                Self::Bound(volume)
            }
        };
        config.as_file().sync_all().map_err(|_| "storage")?;
        config
            .persist_noclobber(root.join("storage"))
            .map_err(|_| "storage")?;
        Ok(location)
    }
}

impl From<Option<Volume>> for Location {
    fn from(volume: Option<Volume>) -> Self {
        volume.map(Self::Bound).unwrap_or_default()
    }
}

pub(super) fn storage(root: &Path) -> Result<Option<Storage>> {
    Storage::read(root).map_err(|_| "storage")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_original_drive_can_resume_and_a_missing_parent_is_never_created() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("core");
        private_dir(&root).unwrap();
        let drive = temp.path().join("SSD");
        let unplugged = temp.path().join("unplugged");
        fs::create_dir(&drive).unwrap();
        let pick = Location::pick(&root, &drive).unwrap();
        assert!(matches!(pick.free_space(&root), Value::Int(_)));
        assert!(!pick.data(&root).exists());
        fs::rename(&drive, &unplugged).unwrap();
        assert_eq!(pick.bind(&root, false), Err("drive"));
        assert!(!drive.exists());
        fs::rename(&unplugged, &drive).unwrap();
        let bound = pick.bind(&root, false).unwrap();
        assert!(bound.connected(&root));
        assert!(Location::pick(&root, &drive).is_err());
        assert_eq!(Location::Local.bind(&root, false), Err("storage"));
        fs::rename(&drive, &unplugged).unwrap();
        fs::create_dir_all(drive.join(DIR)).unwrap();
        fs::write(drive.join(DIR).join(MARKER), [9; 32]).unwrap();
        assert_eq!(bound.bind(&root, false), Err("drive"));
        assert_eq!(bound.free_space(&root), Value::Null);
        assert!(storage(&root).unwrap().unwrap().volume.is_some());
        #[cfg(unix)]
        {
            fs::rename(&drive, temp.path().join("impostor")).unwrap();
            std::os::unix::fs::symlink(&unplugged, &drive).unwrap();
            assert!(!bound.connected(&root));
            assert!(Location::pick(&root, &drive).is_err());
        }
    }

    #[test]
    fn never_adopt_an_existing_folder_or_override_the_internal_node() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("core");
        private_dir(&root).unwrap();
        for path in [
            Path::new("../relative"),
            Path::new("//server/share"),
            root.as_path(),
        ] {
            assert!(Location::pick(&root, path).is_err());
        }
        let pick = Location::pick(&root, temp.path()).unwrap();
        fs::create_dir(temp.path().join(DIR)).unwrap();
        assert_eq!(pick.bind(&root, false), Err("drive"));
        assert!(storage(&root).unwrap().is_none());
        Location::Local.bind(&root, false).unwrap();
        assert_eq!(pick.bind(&root, false), Err("storage"));
    }
}
