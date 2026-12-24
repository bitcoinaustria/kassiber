//! Read only the public manifest fields of the local update cache.
//! These are untrusted bytes. Every caller must verify the signature.
use super::{read_small_regular_file, Context, Result};
use std::path::{Path, PathBuf};

/// The cache's field for the manifest of the version that ran the check.
pub const INSTALLED: &str = "installed";

#[derive(serde::Deserialize)]
pub struct CachedManifest {
    pub manifest_name: String,
    pub manifest: String,
    pub manifest_signature: String,
}

pub fn path(context: &Context) -> Result<PathBuf> {
    if let Some(p) = context
        .environ
        .get(std::ffi::OsStr::new("KASSIBER_UPDATE_CACHE_FILE"))
        .filter(|v| !v.is_empty())
    {
        return context.expand_user(Path::new(p));
    }
    Ok(context
        .default_state_root()?
        .join("config")
        .join("update-check.json"))
}

fn raw(context: &Context) -> Option<serde_json::Value> {
    let raw = read_small_regular_file(&path(context).ok()?, 2 * 1024 * 1024)?;
    serde_json::from_slice(&raw).ok()
}

/// The manifest of the newest release the last check verified.
pub fn read(context: &Context) -> Option<CachedManifest> {
    serde_json::from_value(raw(context)?).ok()
}

/// The manifest called `name`. A newer release takes the first place, so the installed
/// version's own manifest is kept beside it under [`INSTALLED`].
pub fn find(context: &Context, name: &str) -> Option<CachedManifest> {
    let mut cache = raw(context)?;
    let installed = cache.get_mut(INSTALLED).map(serde_json::Value::take);
    [Some(cache), installed]
        .into_iter()
        .flatten()
        .filter_map(|v| serde_json::from_value::<CachedManifest>(v).ok())
        .find(|m| m.manifest_name == name)
}
