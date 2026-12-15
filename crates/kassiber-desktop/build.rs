//! Stamps the build with its source commit (`KASSIBER_COMMIT`), shown in the sidebar's version
//! line. A release pipeline may set `KASSIBER_COMMIT` itself; otherwise git is asked, and a
//! build outside a checkout says "unknown" rather than a stale hash.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn main() {
    // Direct cargo runs have no .app bundle to supply the camera usage string.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=packaging/macos/Info.plist.in");
        let plist = include_str!("packaging/macos/Info.plist.in");
        let key = "<key>NSCameraUsageDescription</key>";
        let (_, rest) = plist.split_once(key).expect("camera usage description");
        let (value, _) = rest.split_once("</string>").expect("camera usage string");
        let out =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("camera.plist");
        std::fs::write(&out,format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>{key}{value}</string></dict></plist>"#)).unwrap();
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            out.display()
        );
    }
    // Windows gives the main thread a 1 MB stack, where macOS and Linux give 8 MB, and the app
    // runs its whole UI there: opening the window, layout, and every event. Link the same 8 MB
    // so Windows doesn't run on an eighth of the stack the other platforms are tested with
    // (#1009: the app overflowed it before the first frame). Only the binary's reserved size
    // changes; the memory is committed as the stack grows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:8388608"),
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608"),
            _ => {}
        }
    }

    println!("cargo:rerun-if-env-changed=KASSIBER_COMMIT");
    let commit = std::env::var("KASSIBER_COMMIT")
        .ok()
        .filter(|s| !s.trim().is_empty())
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
            git(&["rev-parse", "--short=7", "HEAD"])
        });
    println!(
        "cargo:rustc-env=KASSIBER_COMMIT={}",
        commit.as_deref().unwrap_or("unknown")
    );
}
