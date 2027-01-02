//! Build the sandbox executable in its own Cargo graph. In particular Goose's
//! serde_json/preserve_order must never change accounting serialization.
use std::{env, path::PathBuf, process::Command};

fn main() {
    // The macOS packaging script builds the same worker as a separate
    // Mach-O so it can be signed before the app is sealed.
    println!("cargo:rustc-check-cfg=cfg(kassiber_bundled_oi)");
    println!("cargo:rerun-if-env-changed=KASSIBER_BUNDLED_OI");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && env::var("KASSIBER_BUNDLED_OI").as_deref() == Ok("1")
    {
        println!("cargo:rustc-cfg=kassiber_bundled_oi");
        return;
    }
    for input in [
        "../oi-worker/src",
        "../oi-worker/Cargo.toml",
        "../oi-worker/Cargo.lock",
        "../ipc/src",
        "../ipc/Cargo.toml",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    let target = env::var("TARGET").unwrap();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let release = env::var("PROFILE").unwrap() == "release";
    // Cargo does not propagate --offline to build scripts. Always use
    // the dependencies fetched explicitly during setup, even on clean builds.
    let mut cargo = Command::new(env::var_os("CARGO").unwrap());
    cargo
        .current_dir("../oi-worker")
        .args(["build", "--frozen", "--target", &target, "--target-dir"])
        .arg(&out);
    // With a single shared build directory (e.g. the mutation runner),
    // nested Cargo would wait for the lock held by this very build.
    // Override build.build-dir from Cargo config as well as the environment.
    cargo.env("CARGO_BUILD_BUILD_DIR", &out);
    if release {
        cargo.arg("--release");
    }
    assert!(
        cargo.status().unwrap().success(),
        "OI Kit worker build failed. If the cache is incomplete, run cargo fetch --locked --manifest-path crates/oi-worker/Cargo.toml"
    );
    let name = if target.contains("windows") {
        "kassiber-oi.exe"
    } else {
        "kassiber-oi"
    };
    let worker = out
        .join(target)
        .join(if release { "release" } else { "debug" })
        .join(name);
    println!("cargo:rustc-env=KASSIBER_OI_IMAGE={}", worker.display());
}
