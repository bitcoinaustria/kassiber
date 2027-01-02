//! Read-only bridge for existing path-based parsers. A daemon grant owns
//! the bytes. A handle contains a random nonce and a NUL so it cannot name
//! a filesystem object, including after the last grant expires.
use std::{
    collections::HashMap,
    io::{self, Read},
    path::Path,
    sync::{Arc, LazyLock, Mutex, Weak},
};

static UPLOADS: LazyLock<Mutex<HashMap<String, Weak<Vec<u8>>>>> = LazyLock::new(Default::default);

pub struct Upload {
    key: String,
    _bytes: Arc<Vec<u8>>,
}
impl Upload {
    pub fn new(nonce: &str, name: &str, bytes: Vec<u8>) -> Self {
        let key = format!("\0upload/{nonce}/{name}");
        let bytes = Arc::new(bytes);
        UPLOADS
            .lock()
            .unwrap()
            .insert(key.clone(), Arc::downgrade(&bytes));
        Self { key, _bytes: bytes }
    }
    pub fn key(&self) -> &str {
        &self.key
    }
}
impl Drop for Upload {
    fn drop(&mut self) {
        UPLOADS.lock().unwrap().remove(&self.key);
    }
}
pub fn bytes(path: impl AsRef<Path>) -> Option<Arc<Vec<u8>>> {
    let key = path.as_ref().to_str()?;
    if !key.starts_with("\0upload/") {
        return None;
    }
    UPLOADS.lock().unwrap().get(key)?.upgrade()
}
pub fn len(path: impl AsRef<Path>) -> io::Result<u64> {
    bytes(&path).map_or_else(
        || std::fs::metadata(&path).map(|m| m.len()),
        |b| Ok(b.len() as u64),
    )
}
pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    bytes(&path).map_or_else(|| std::fs::read(&path), |b| Ok((*b).clone()))
}
pub fn open(path: impl AsRef<Path>) -> io::Result<Box<dyn Read>> {
    open_with(path.as_ref(), |p| std::fs::File::open(p))
}

/// Evidence reads must reject symlinks and special files on disk.
pub fn open_regular_nofollow(path: &Path) -> io::Result<Box<dyn Read>> {
    open_with(path, crate::open_regular_nofollow)
}

fn open_with(
    path: &Path,
    disk: impl FnOnce(&Path) -> io::Result<std::fs::File>,
) -> io::Result<Box<dyn Read>> {
    if let Some(b) = bytes(path) {
        struct Shared(Arc<Vec<u8>>);
        impl AsRef<[u8]> for Shared {
            fn as_ref(&self) -> &[u8] {
                &self.0
            }
        }
        return Ok(Box::new(io::Cursor::new(Shared(b))));
    }
    Ok(Box::new(disk(path)?))
}
