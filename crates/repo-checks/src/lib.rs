//! Repository contracts checked by this crate's tests: GitHub Actions pins,
//! dependency rules, executable scripts, the macOS candidate workflow and the
//! watch-only boundary. Nothing here ships.

use std::path::{Path, PathBuf};

/// The repository root.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}
