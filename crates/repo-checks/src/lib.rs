//! Repository contracts checked by this crate's tests: GitHub Actions pins,
//! the generated test-data lock, repository metadata (no JavaScript package
//! manager), documentation links, dependency rules, the watch-only boundary,
//! and the agent instruction files. Nothing here ships.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The repository root.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// Every tracked path, relative to the root, with `/` separators.
pub fn tracked_files() -> Vec<String> {
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root())
        .output()
        .expect("git ls-files");
    assert!(output.status.success(), "git ls-files failed");
    output
        .stdout
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8(path.to_vec()).expect("UTF-8 path"))
        .collect()
}

/// The paths `tests/test-data.lock` pins: generated files that exist once
/// `scripts/fetch-test-data.sh` ran, but are never tracked.
pub fn locked_test_data() -> Vec<String> {
    let lock =
        std::fs::read_to_string(root().join("tests/test-data.lock")).expect("test-data lock");
    lock.lines()
        .filter_map(|line| {
            let (hash, path) = line.split_once(' ')?;
            (hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then(|| path.to_string())
        })
        .collect()
}
