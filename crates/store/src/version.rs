//! The Kassiber version the product reports: in `--version` and status, the
//! MCP and daemon handshakes, HTTP User-Agents, stored settings, record
//! fingerprints and exports (the XLSX Verify sheet, the year handoff). Every
//! use reads it here.
//!
//! Test builds (feature `test-version`, which `kassiber/test-harness` and
//! `kassiber-reports/test-harness` enable) report `KASSIBER_RUST_TEST_VERSION`
//! instead when it is set, so a recorded session replays with the version it
//! was recorded at and a version bump changes no recording
//! (docs/reference/testing.md#test-builds). A release build never reads the
//! variable; `scripts/check-no-test-tape.sh` checks that it does not carry
//! its name.

/// The test-only override of the reported version.
#[cfg(feature = "test-version")]
pub const OVERRIDE: &str = "KASSIBER_RUST_TEST_VERSION";

/// The version of the `kassiber` package, the product's release version:
/// the first `version = "..."` line of its manifest (this crate's own
/// version is not the product's).
pub fn package() -> &'static str {
    include_str!("../../kassiber/Cargo.toml")
        .lines()
        .find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"'))
        .expect("the kassiber package version")
}

/// The version every caller reports. In a test build an override that is
/// not a version like `1.2.3` ends the process with exit 78, before it can
/// write the value anywhere.
pub fn current() -> &'static str {
    #[cfg(feature = "test-version")]
    {
        use std::sync::OnceLock;
        static REPORTED: OnceLock<&'static str> = OnceLock::new();
        REPORTED.get_or_init(|| {
            let value = std::env::var(OVERRIDE).ok();
            match reported(value.as_deref()) {
                Ok(version) => version,
                Err(message) => {
                    eprintln!("{message}");
                    std::process::exit(78);
                }
            }
        })
    }
    #[cfg(not(feature = "test-version"))]
    {
        package()
    }
}

/// The version a test build reports for an override value: the package
/// version when there is none, the value when it is a release version, and
/// an error for anything else.
#[cfg(feature = "test-version")]
fn reported(value: Option<&str>) -> Result<&'static str, String> {
    let Some(value) = value else {
        return Ok(package());
    };
    let plausible = value.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && value.contains('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte));
    if !plausible {
        return Err(format!("{OVERRIDE} is not a version like 1.2.3: {value:?}"));
    }
    Ok(Box::leak(value.to_owned().into_boxed_str()))
}
