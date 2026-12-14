//! An explicit user-owned directory of immutable, hash-addressed packages.
//! No startup scan, writable plugin directories on the search path or
//! implicit grants. An installation holds only the supplied module bytes.
use super::{sha256, Extension, Result, MAX_MODULE, MIB};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const IO: &str = "Cannot read extension file or directory";
const PIN: &str = "Expected the exact lowercase SHA-256 of the extension";
const WRITE: &str = "Cannot create extension file or directory, choose a new path";

pub(super) fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    if !path.symlink_metadata().map_err(|_| IO)?.is_file() {
        return Err(IO);
    }
    let file = File::open(path).map_err(|_| IO)?;
    if !file.metadata().map_err(|_| IO)?.is_file() {
        return Err(IO);
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| IO)?;
    if bytes.len() > max {
        return Err("Extension or input exceeds its size limit");
    }
    Ok(bytes)
}

pub fn input(path: &Path) -> Result<super::sdk::Input> {
    Ok(super::sdk::Input::file(&read(path, 2 * MIB)?))
}

pub fn inspect(path: &Path) -> Result<Extension> {
    Extension::validate(&read(path, MAX_MODULE)?)
}

pub(super) fn valid_pin(pin: &str) -> bool {
    pin.len() == 64
        && pin
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn pinned_path(dir: &Path, pin: &str) -> Result<PathBuf> {
    if !valid_pin(pin) {
        return Err(PIN);
    }
    Ok(dir.join(format!("{pin}.wasm")))
}

fn directory(dir: &Path) -> Result<()> {
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(IO);
    }
    Ok(())
}

fn pinned_bytes(dir: &Path, pin: &str) -> Result<(PathBuf, Vec<u8>)> {
    directory(dir)?;
    let path = pinned_path(dir, pin)?;
    let bytes = read(&path, MAX_MODULE)?;
    if sha256(&bytes) != pin {
        return Err(PIN);
    }
    Ok((path, bytes))
}

pub fn load(dir: &Path, pin: &str) -> Result<Extension> {
    let (_, bytes) = pinned_bytes(dir, pin)?;
    Extension::validate(&bytes)
}

fn create(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create_new(path).map_err(|_| WRITE)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| WRITE)
}

pub fn install(dir: &Path, source: &Path, pin: &str) -> Result<Extension> {
    let path = pinned_path(dir, pin)?;
    let bytes = read(source, MAX_MODULE)?;
    if sha256(&bytes) != pin {
        return Err(PIN);
    }
    let extension = Extension::validate(&bytes)?;
    if !dir.exists() {
        fs::create_dir(dir).map_err(|_| WRITE)?;
    }
    directory(dir)?;
    let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(|_| WRITE)?;
    staged
        .write_all(&bytes)
        .and_then(|_| staged.as_file().sync_all())
        .map_err(|_| WRITE)?;
    staged.persist_noclobber(path).map_err(|_| WRITE)?;
    Ok(extension)
}

/// Return sorted pins. Do not compile every package in the directory.
pub fn list(dir: &Path) -> Result<Vec<String>> {
    directory(dir)?;
    let mut pins = Vec::new();
    for entry in fs::read_dir(dir).map_err(|_| IO)? {
        let entry = entry.map_err(|_| IO)?;
        let name = entry.file_name();
        if let Some(pin) = name.to_str().and_then(|s| s.strip_suffix(".wasm")) {
            if pinned_path(dir, pin).is_ok() && entry.file_type().map_err(|_| IO)?.is_file() {
                if pins.len() >= 1024 {
                    return Err("Too many installed extensions");
                }
                pins.push(pin.to_string());
            }
        }
    }
    pins.sort();
    Ok(pins)
}

pub fn uninstall(dir: &Path, pin: &str) -> Result<()> {
    let (path, _) = pinned_bytes(dir, pin)?;
    fs::remove_file(path).map_err(|_| "Cannot remove extension")
}

/// Write a standalone Cargo project without executing build tools or
/// replacing any pre-existing directory.
pub fn scaffold(dir: &Path, sdk: &Path) -> Result<()> {
    let sdk = sdk.canonicalize().map_err(|_| IO)?;
    if !sdk.join("Cargo.toml").is_file() {
        return Err("Expected the extension SDK crate directory");
    }
    let path = sdk
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(IO)?;
    let literal = serde_json::to_string(path).map_err(|_| IO)?;
    let version = super::sdk::SDK_VERSION;
    let cargo = format!(
        r#"[workspace]

[package]
name = "hello-kassiber"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
kassiber-extension-sdk = {{ path = {literal}, version = "={version}" }}
"#
    );
    fs::create_dir(dir).map_err(|_| WRITE)?;
    fs::create_dir(dir.join("src")).map_err(|_| WRITE)?;
    create(&dir.join("Cargo.toml"), cargo.as_bytes())?;
    create(
        &dir.join("extension.json"),
        include_bytes!("../template/extension.json"),
    )?;
    create(
        &dir.join("src/lib.rs"),
        include_bytes!("../template/lib.rs"),
    )
}
