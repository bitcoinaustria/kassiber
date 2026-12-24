//! Preview a native picker choice without writing to it. Only a confirmed start
//! can create the dedicated child or mark an existing node's folder. Never create
//! a missing parent or reuse a pre-existing child, even if a different device has
//! taken the same path.
use super::*;
use kassiber_paths::core_storage::{local_path, Storage, Volume, DIR, MARKER};
use sha2::{Digest, Sha256};
use std::io::Write;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Location {
    #[default]
    Local,
    Picked {
        data: PathBuf,
        identity: String,
        /// Set when the folder already holds a node: whether old blocks are gone.
        existing: Option<bool>,
    },
    Bound {
        volume: Volume,
        existing: Option<bool>,
    },
}

impl Location {
    /// A folder that holds a node is used as it is. Any other gets a new child.
    pub fn pick(root: &Path, folder: &Path) -> Result<Self> {
        if !local_path(folder)
            || folder.starts_with(root)
            || !kassiber_paths::canonicalize(folder).is_ok_and(|p| p == folder)
        {
            return Err("storage");
        }
        let existing = existing::holds_node(folder).then(|| existing::pruned(folder));
        if existing.is_some() && !existing::has_blocks(folder) {
            return Err("storage");
        }
        let data = match existing {
            Some(_) => folder.to_owned(),
            None => folder.join(DIR),
        };
        if root.starts_with(&data)
            || (existing.is_none()
                && !data
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
        {
            return Err("storage");
        }
        let meta = fs::metadata(folder).map_err(|_| "storage")?;
        if !meta.is_dir() || meta.permissions().readonly() {
            return Err("storage");
        }
        let mut digest = Sha256::new();
        digest.update(data.as_os_str().as_encoded_bytes());
        if let Some(pruned) = existing {
            digest.update([u8::from(pruned)]);
        }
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
            existing,
        })
    }

    pub fn data(&self, root: &Path) -> PathBuf {
        match self {
            Self::Picked { data, .. } => data.clone(),
            Self::Bound { volume, .. } => volume.data.clone(),
            Self::Local => root.join("main"),
        }
    }

    /// The folder the user picked, until the first start binds it.
    pub fn picked(&self) -> Option<&Path> {
        match self {
            Self::Picked {
                data,
                existing: Some(_),
                ..
            } => Some(data),
            Self::Picked { data, .. } => data.parent(),
            _ => None,
        }
    }

    /// For a folder from another Core: whether old blocks are gone.
    pub fn existing(&self) -> Option<bool> {
        match self {
            Self::Local => None,
            Self::Picked { existing, .. } | Self::Bound { existing, .. } => *existing,
        }
    }

    pub fn id(&self) -> Option<String> {
        match self {
            Self::Local => None,
            Self::Picked { identity, .. } => Some(identity.clone()),
            Self::Bound { volume, .. } => Some(STANDARD.encode(Sha256::digest(volume.id))),
        }
    }

    pub fn connected(&self, root: &Path) -> bool {
        match self {
            Self::Local => true,
            Self::Picked { .. } => self
                .picked()
                .is_some_and(|p| Self::pick(root, p).is_ok_and(|new| &new == self)),
            Self::Bound { volume, .. } => volume.connected(),
        }
    }

    pub fn free_space(&self, root: &Path) -> Value {
        if !self.connected(root) {
            return Value::Null;
        }
        match self {
            Self::Picked { .. } => available_gb(self.picked().unwrap()),
            Self::Bound { volume, .. } => available_gb(&volume.data),
            Self::Local => available_gb(root.ancestors().find(|p| p.exists()).unwrap_or(root)),
        }
    }

    // Called with the machine supervisor lock held, after the binary check.
    pub fn bind(&self, root: &Path, pruned: bool) -> Result<Self> {
        if self.existing().is_some_and(|now| now != pruned) {
            return Err("storage");
        }
        let saved = storage(root)?;
        if let Some(saved) = saved {
            if saved.pruned != pruned || Self::from(saved) != *self {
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
            Self::Bound { .. } => return Err("storage"),
            Self::Picked { data, existing, .. } => {
                let mut id = [0; 32];
                getrandom::fill(&mut id).map_err(|_| "storage")?;
                let marker = data.join(MARKER);
                let mut marked = false;
                if existing.is_some() {
                    check_owned(data)?;
                    // An earlier Kassiber folder keeps its marker.
                    if let Some(saved) = kassiber_paths::read_small_regular_file(&marker, 32)
                        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
                    {
                        id = saved;
                        marked = true;
                    }
                }
                let volume = Volume {
                    data: data.clone(),
                    id,
                };
                serde_json::to_writer(
                    &mut config,
                    &Storage {
                        pruned,
                        volume: Some(volume.clone()),
                        existing: existing.is_some(),
                    },
                )
                .map_err(|_| "storage")?;
                if existing.is_none() {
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
                }
                if !marked {
                    let mut file = fs::File::create_new(marker).map_err(|_| "storage")?;
                    file.write_all(&id)
                        .and_then(|_| file.sync_all())
                        .map_err(|_| "storage")?;
                }
                if !volume.connected() {
                    return Err("drive");
                }
                Self::Bound {
                    volume,
                    existing: *existing,
                }
            }
        };
        config.as_file().sync_all().map_err(|_| "storage")?;
        config
            .persist_noclobber(root.join("storage"))
            .map_err(|_| "storage")?;
        Ok(location)
    }
}

impl From<Storage> for Location {
    fn from(storage: Storage) -> Self {
        match storage.volume {
            None => Self::Local,
            Some(volume) => Self::Bound {
                volume,
                existing: storage.existing.then_some(storage.pruned),
            },
        }
    }
}

pub(super) fn storage(root: &Path) -> Result<Option<Storage>> {
    let mut storage = Storage::read(root).map_err(|_| "storage")?;
    if let Some(storage) = storage.as_mut().filter(|s| s.existing) {
        // The owner's Core may have changed it since the last start.
        if let Some(volume) = storage.volume.as_ref().filter(|v| v.connected()) {
            storage.pruned = existing::pruned(&volume.data);
        }
    }
    Ok(storage)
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
