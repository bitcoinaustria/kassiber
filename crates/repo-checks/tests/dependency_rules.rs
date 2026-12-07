//! Dependency rules that used to be prose in AGENTS.md:
//!
//! - `kassiber-custody` is pure computation over versioned raw facts: no
//!   storage, network, clock or logging dependency;
//! - domain crates stay independent of the CLI and daemon layers;
//! - logs stay in the bounded, redacted RAM ring, so no file-logging crate;
//! - every direct third-party dependency of either workspace has a row in
//!   THIRD_PARTY_LICENSES.md.

use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

use kassiber_repo_checks::root;
use serde_json::Value;

/// `cargo metadata --no-deps` for one workspace manifest.
fn metadata(manifest: &str) -> Value {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
            "--manifest-path",
        ])
        .arg(root().join(manifest))
        .output()
        .expect("cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata {manifest}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("metadata JSON")
}

fn packages(metadata: &Value) -> &Vec<Value> {
    metadata["packages"].as_array().expect("packages")
}

fn name(value: &Value) -> &str {
    value["name"].as_str().expect("name")
}

/// Normal and build dependencies (`kind` null or `build`).
fn shipped_dependencies(package: &Value) -> impl Iterator<Item = &Value> {
    package["dependencies"]
        .as_array()
        .expect("dependencies")
        .iter()
        .filter(|dependency| dependency["kind"].is_null() || dependency["kind"] == "build")
}

#[test]
fn custody_stays_pure_computation() {
    // Review any addition: custody may not gain storage, network, a clock,
    // logging or I/O. Its timing spans are behind the opt-in `timing`
    // feature and use only `std`.
    const ALLOWED: [&str; 8] = [
        "bitcoin",
        "bitcoin_hashes",
        "kassiber-pydecimal",
        "kassiber-pyjson",
        "kassiber-tax-countries",
        "serde",
        "serde_json",
        "sha2",
    ];
    let metadata = metadata("Cargo.toml");
    let custody = packages(&metadata)
        .iter()
        .find(|package| name(package) == "kassiber-custody")
        .expect("kassiber-custody");
    let extra: Vec<&str> = shipped_dependencies(custody)
        .map(name)
        .filter(|dependency| !ALLOWED.contains(dependency))
        .collect();
    assert!(
        extra.is_empty(),
        "kassiber-custody is pure computation over versioned raw facts (no storage, network, clock or logging); \
         it gained {extra:?}. Keep that work in kassiber-journals or the caller."
    );
}

#[test]
fn domain_crates_do_not_depend_on_the_cli_or_daemon() {
    let metadata = metadata("Cargo.toml");
    let mut wrong = Vec::new();
    for package in packages(&metadata) {
        for dependency in package["dependencies"].as_array().expect("dependencies") {
            let allowed: &[&str] = match name(dependency) {
                "kassiber" => &[],
                "kassiber-cli" => &["kassiber"],
                "kassiber-daemon" => &["kassiber", "kassiber-cli"],
                _ => continue,
            };
            if !allowed.contains(&name(package)) {
                wrong.push(format!("{} -> {}", name(package), name(dependency)));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "domain crates own the behavior the CLI and daemon share and must not depend on those layers \
         (handlers adapt requests; they do not host domain rules): {wrong:?}"
    );
}

#[test]
fn no_file_logging_crate_is_locked() {
    const FILE_LOGGERS: [&str; 10] = [
        "tracing-appender",
        "log4rs",
        "flexi_logger",
        "simplelog",
        "fern",
        "syslog",
        "tracing-journald",
        "systemd-journal-logger",
        "file-rotate",
        "rolling-file",
    ];
    for lock in ["Cargo.lock", "crates/kassiber-desktop/Cargo.lock"] {
        let text = fs::read_to_string(root().join(lock)).expect("lockfile");
        for line in text.lines() {
            let Some(package) = line
                .strip_prefix("name = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            else {
                continue;
            };
            assert!(
                !FILE_LOGGERS.contains(&package),
                "{lock} locks {package}: logs stay in the bounded, redacted RAM ring and are written only \
                 when the user exports them (docs/reference/logging.md)"
            );
        }
    }
}

/// The package names in the first column of THIRD_PARTY_LICENSES.md's
/// tables: backticked names (`a` / `b`) and link labels ([a](url)).
fn license_rows() -> BTreeSet<String> {
    let text = fs::read_to_string(root().join("THIRD_PARTY_LICENSES.md")).expect("licenses");
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let Some(cell) = line
            .strip_prefix('|')
            .and_then(|rest| rest.split('|').next())
        else {
            continue;
        };
        for (open, close) in [('`', '`'), ('[', ']')] {
            let mut rest = cell;
            while let Some(start) = rest.find(open) {
                rest = &rest[start + 1..];
                let Some(end) = rest.find(close) else { break };
                names.insert(rest[..end].trim().to_string());
                rest = &rest[end + 1..];
            }
        }
    }
    names
}

#[test]
fn every_direct_dependency_has_a_license_row() {
    let listed = license_rows();
    let mut missing = BTreeSet::new();
    for manifest in ["Cargo.toml", "crates/kassiber-desktop/Cargo.toml"] {
        let metadata = metadata(manifest);
        let workspace: BTreeSet<&str> = packages(&metadata).iter().map(name).collect();
        for package in packages(&metadata) {
            for dependency in package["dependencies"].as_array().expect("dependencies") {
                let dependency_name = name(dependency);
                if dependency["path"].is_string() || workspace.contains(dependency_name) {
                    continue;
                }
                if !listed.contains(dependency_name) {
                    missing.insert(format!("{dependency_name} (from {})", name(package)));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "direct dependencies without a THIRD_PARTY_LICENSES.md row (package, version policy, role, license); \
         add one and say why existing code or std cannot do the job: {missing:?}"
    );
}

#[test]
fn license_rows_read_both_spellings() {
    // The parser sees `a` / `b` cells and [label](url) cells.
    let rows = license_rows();
    assert!(rows.contains("typst-pdf"), "combined backtick cell");
    assert!(rows.contains("serde_yaml"), "link-label cell");
}
