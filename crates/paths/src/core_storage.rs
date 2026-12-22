//! Machine-local storage selection shared by the Core supervisor and wallet RPC.
//! A missing volume is distinct from a node that has never been configured.
use super::{canonicalize, read_small_regular_file};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DIR: &str = "Kassiber Bitcoin Core";
pub const MARKER: &str = ".kassiber-core-id";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub data: PathBuf,
    pub id: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    pub pruned: bool,
    pub volume: Option<Volume>,
    /// Set for a data folder another Bitcoin Core created: the prune target in
    /// MiB it keeps, 0 for a full archive. Such a folder has its own name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing: Option<u64>,
}

pub fn local_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    if raw.starts_with("//") || raw.starts_with(r"\\") || raw.chars().any(char::is_control) {
        return false;
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return false;
    }
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

impl Volume {
    pub fn connected(&self) -> bool {
        canonicalize(&self.data).is_ok_and(|p| p == self.data)
            && read_small_regular_file(&self.data.join(MARKER), 32).as_deref() == Some(&self.id)
    }
}

impl Storage {
    pub fn read(root: &Path) -> std::io::Result<Option<Self>> {
        use std::io::{Error, ErrorKind};
        let path = root.join("storage");
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(m) if !m.is_file() => return Err(ErrorKind::InvalidData.into()),
            Ok(_) => {}
        }
        let bytes = read_small_regular_file(&path, 65536)
            .ok_or_else(|| Error::from(ErrorKind::InvalidData))?;
        let storage = match bytes.as_slice() {
            b"archive" | b"pruned" => Self {
                pruned: bytes == b"pruned",
                volume: None,
                existing: None,
            },
            _ => {
                let storage: Self = serde_json::from_slice(&bytes)?;
                if !storage.volume.as_ref().is_some_and(|v| {
                    local_path(&v.data)
                        && match storage.existing {
                            None => v.data.file_name().is_some_and(|name| name == DIR),
                            Some(target) => storage.pruned == (target > 0),
                        }
                        && !v.data.starts_with(root)
                }) {
                    return Err(ErrorKind::InvalidData.into());
                }
                storage
            }
        };
        Ok(Some(storage))
    }
}
