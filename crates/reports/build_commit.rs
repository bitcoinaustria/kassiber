//! Shared by the desktop and the report renderers in the CLI/daemon.
//! Only the seven hexadecimal characters may reach a report.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

pub fn stamp() {
    // Packaged CLI builds supply the full commit. The desktop and containers
    // without Git can supply its short form instead.
    println!("cargo:rerun-if-env-changed=KASSIBER_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=KASSIBER_COMMIT");
    let commit = ["KASSIBER_BUILD_COMMIT", "KASSIBER_COMMIT"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|s| !s.trim().is_empty())
        .or_else(|| {
            // Rebuild when HEAD moves (a worktree's HEAD lives outside `.git/`, so ask git where).
            for path in ["HEAD", "packed-refs"] {
                if let Some(p) = git(&["rev-parse", "--git-path", path]) {
                    println!("cargo:rerun-if-changed={p}");
                }
            }
            if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"])
                .and_then(|r| git(&["rev-parse", "--git-path", &r]))
            {
                println!("cargo:rerun-if-changed={r}");
            }
            git(&["rev-parse", "HEAD"])
        });
    let short = commit
        .as_deref()
        .map(str::trim)
        .filter(|s| (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or("unknown", |s| &s[..7]);
    println!("cargo:rustc-env=KASSIBER_SHORT_COMMIT={short}");
}
