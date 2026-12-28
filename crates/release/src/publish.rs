//! Release publication: the deterministic SHA-256 manifest, its OpenSSH
//! signature through the agent (by a signer of `crate::signers`' policy), and the
//! checks that a release directory matches its authenticated manifest.
//! Ported from `scripts/release_manifest.py` and the parts of
//! `kassiber/release_verification.py` it used; `kassiber-release manifest`
//! prints what that script printed.
//!
//! One deliberate difference: signatures are checked in process, as
//! `kassiber verify-download` does (`verify::verify_signature`), instead of
//! through `ssh-keygen -Y verify`. Signing still asks `ssh-keygen -Y sign`,
//! because the release key lives in an SSH agent.
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;

use crate::signers::TrustedKeys;
use crate::verify::{
    expand, fingerprint, manifest_entries, manifest_line, manifest_version, name,
    normalize_fingerprint, parse_public_key, release_version, sha256_file, small_file,
    verify_signature, MANIFEST_HEADER, MANIFEST_VERSION_PREFIX, MAX_MANIFEST_BYTES,
    MAX_PUBLIC_KEY_BYTES, MAX_SIGNATURE_BYTES, NAMESPACE, PRINCIPAL,
};
use crate::Result;

pub const SIGNATURE_SUFFIX: &str = ".sig";
/// Generous: the Bitwarden SSH agent waits for a per-use approval click.
const SIGNING_TIMEOUT: Duration = Duration::from_secs(600);

/// `str(Path(value))`: collapse repeated separators and `.` segments and
/// drop a trailing separator, as `pathlib` does; `..` stays.
pub fn py_path(value: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in value.components() {
        match component {
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// `Path(value).expanduser()` with `pathlib`'s normalization.
pub fn user_path(value: &str) -> PathBuf {
    py_path(&expand(value))
}

/// `Path.resolve()` (non-strict): follow symlinks of the existing prefix,
/// then apply the rest lexically.
pub fn resolve(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if let Ok(real) = std::fs::canonicalize(&resolved) {
                    resolved = real;
                }
            }
        }
    }
    resolved
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn file_error(message: String) -> AppError {
    AppError::new("release_verification_file_error", message)
}

/// `release_manifest_name(version)`.
pub fn manifest_name(version: &str) -> Result<String> {
    Ok(format!(
        "kassiber-{}-manifest.txt",
        release_version(version)?
    ))
}

/// `_parse_release_manifest_bytes`: the entries, never empty.
fn entries(raw: &[u8], source: &str, expected: &str) -> Result<Vec<(String, String)>> {
    let entries = manifest_entries(raw, source, expected)?;
    if entries.is_empty() {
        return Err(
            AppError::new("invalid_release_manifest", "Release manifest is empty")
                .with_details(dict([("path", s(source))])),
        );
    }
    Ok(entries)
}

/// `parse_release_manifest(path)`.
pub fn parse_manifest(path: &Path) -> Result<Vec<(String, String)>> {
    let raw = small_file(path, MAX_MANIFEST_BYTES, "release manifest")?;
    entries(&raw, &text(path), &manifest_version(&name(path))?)
}

/// `generate_release_manifest(release_dir, version, excluded_names)`.
pub fn generate(directory: &Path, version: &str, excluded: &[String]) -> Result<PathBuf> {
    if !directory.is_dir() {
        return Err(file_error(format!(
            "Release directory does not exist: {}",
            text(directory)
        )));
    }
    let output = directory.join(manifest_name(version)?);
    let output_name = name(&output);
    let signature_name = format!("{output_name}{SIGNATURE_SUFFIX}");
    let mut artifacts = Vec::new();
    let listing = std::fs::read_dir(directory).map_err(|_| {
        file_error(format!(
            "Release directory does not exist: {}",
            text(directory)
        ))
    })?;
    for candidate in listing {
        let candidate = candidate
            .map_err(|_| {
                file_error(format!(
                    "Could not inspect release directory: {}",
                    text(directory)
                ))
            })?
            .path();
        let candidate_name = name(&candidate);
        if excluded.contains(&candidate_name)
            || candidate_name == output_name
            || candidate_name == signature_name
        {
            continue;
        }
        if manifest_line(&format!("{}  {candidate_name}", "0".repeat(64))).is_none() {
            return Err(AppError::new(
                "invalid_release_artifact_name",
                format!("Release artifact filename is not manifest-safe: {candidate_name}"),
            ));
        }
        if candidate.is_symlink() || !candidate.is_file() {
            return Err(file_error(format!(
                "Release artifact is not a regular non-symlink file: {candidate_name}"
            )));
        }
        artifacts.push((candidate_name, candidate));
    }
    if artifacts.is_empty() {
        return Err(AppError::new(
            "empty_release_artifact_set",
            "No release artifacts found",
        ));
    }
    let normalized = manifest_version(&output_name)?;
    artifacts.sort_by(|a, b| a.0.cmp(&b.0));
    let mut lines = format!("{MANIFEST_HEADER}\n{MANIFEST_VERSION_PREFIX}{normalized}\n");
    for (artifact, path) in &artifacts {
        lines.push_str(&format!("{}  {artifact}\n", sha256_file(path)?));
    }
    let temporary = output.with_file_name(format!(".{output_name}.{}.tmp", std::process::id()));
    let written = (|| -> std::io::Result<()> {
        let mut handle = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        handle.write_all(lines.as_bytes())?;
        handle.flush()?;
        handle.sync_all()?;
        std::fs::rename(&temporary, &output)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
        return Err(file_error(format!(
            "Could not write release manifest: {}",
            text(&output)
        )));
    }
    Ok(output)
}

/// `_verify_release_artifact_entries`.
fn verify_entries(
    release_dir: &Path,
    entries: &[(String, String)],
    manifest_name: &str,
    require_complete: bool,
) -> Result<Vec<(&'static str, Value)>> {
    if release_dir.is_symlink() || !release_dir.is_dir() {
        return Err(file_error(format!(
            "Release directory does not exist: {}",
            text(release_dir)
        )));
    }
    let metadata = [
        manifest_name.to_owned(),
        format!("{manifest_name}{SIGNATURE_SUFFIX}"),
    ];
    let listing = std::fs::read_dir(release_dir).map_err(|_| {
        file_error(format!(
            "Could not inspect release directory: {}",
            text(release_dir)
        ))
    })?;
    let mut actual = std::collections::BTreeSet::new();
    for candidate in listing {
        let candidate = candidate
            .map_err(|_| {
                file_error(format!(
                    "Could not inspect release directory: {}",
                    text(release_dir)
                ))
            })?
            .path();
        let candidate_name = name(&candidate);
        if metadata.contains(&candidate_name) {
            continue;
        }
        if candidate.is_symlink() || !candidate.is_file() {
            return Err(AppError::new(
                "release_artifact_set_mismatch",
                format!("Unexpected non-regular release asset: {candidate_name}"),
            )
            .with_hint("Do not publish this release."));
        }
        actual.insert(candidate_name);
    }
    let expected: std::collections::BTreeSet<String> =
        entries.iter().map(|(file, _)| file.clone()).collect();
    let missing: Vec<Value> = expected
        .difference(&actual)
        .map(|n| s(n.as_str()))
        .collect();
    let unexpected: Vec<Value> = actual
        .difference(&expected)
        .map(|n| s(n.as_str()))
        .collect();
    if !unexpected.is_empty() || (require_complete && !missing.is_empty()) || actual.is_empty() {
        let message = if require_complete {
            "Release assets do not exactly match the authenticated manifest"
        } else {
            "Release assets are not a non-empty subset of the authenticated manifest"
        };
        return Err(AppError::new("release_artifact_set_mismatch", message)
            .with_hint("Do not publish this release.")
            .with_details(dict([
                ("missing", Value::List(missing)),
                ("unexpected", Value::List(unexpected)),
            ])));
    }
    for filename in &actual {
        let digest = &entries.iter().find(|(file, _)| file == filename).unwrap().1;
        let observed = sha256_file(&release_dir.join(filename))?;
        if observed != *digest {
            return Err(AppError::new(
                "release_artifact_hash_mismatch",
                format!("SHA-256 mismatch for {filename}"),
            )
            .with_hint("Do not install or run this file. Delete it and download the release again.")
            .with_details(dict([
                ("artifact", s(filename.as_str())),
                ("expected_sha256", s(digest.as_str())),
                ("actual_sha256", s(observed)),
            ])));
        }
    }
    Ok(vec![
        ("verified", Value::Bool(true)),
        ("artifact_count", Value::Int(actual.len().into())),
        ("complete", Value::Bool(require_complete)),
        ("manifest", s(manifest_name)),
    ])
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let parent = a.parent().map(|p| {
        if p.as_os_str().is_empty() {
            Path::new(".")
        } else {
            p
        }
    });
    parent.is_some_and(|parent| resolve(parent) == resolve(b))
}

/// `verify_release_artifacts(release_dir, manifest, require_complete)`.
pub fn verify_artifacts(
    release_dir: &Path,
    manifest: &Path,
    require_complete: bool,
) -> Result<Vec<(&'static str, Value)>> {
    if !same_dir(manifest, release_dir) {
        return Err(AppError::new(
            "release_artifact_set_mismatch",
            "Release manifest must be inside the release directory",
        ));
    }
    let raw = small_file(manifest, MAX_MANIFEST_BYTES, "release manifest")?;
    let manifest_file = name(manifest);
    let entries = entries(&raw, &text(manifest), &manifest_version(&manifest_file)?)?;
    verify_entries(release_dir, &entries, &manifest_file, require_complete)
}

fn signature_result(signer: String) -> [(&'static str, Value); 3] {
    [
        ("signer_fingerprint", s(signer)),
        ("signer_principal", s(PRINCIPAL)),
        ("signature_namespace", s(NAMESPACE)),
    ]
}

/// `manifest announce`: the release notes with the signed manifest block
/// (`crate::signed`) the update check believes. The signature must verify
/// with a trusted key first; the notes keep everything else and lose only
/// an earlier block.
pub fn announce(
    manifest: &Path,
    signature: &Path,
    keys: &TrustedKeys,
    notes: &Path,
    output: &Path,
) -> Result<Vec<(&'static str, Value)>> {
    let manifest_file = name(manifest);
    if name(signature) != format!("{manifest_file}{SIGNATURE_SUFFIX}") {
        return Err(AppError::new(
            "release_artifact_set_mismatch",
            "Release signature filename does not match the manifest",
        ));
    }
    let signed = crate::signed::SignedManifest {
        manifest: small_file(manifest, MAX_MANIFEST_BYTES, "release manifest")?,
        signature: small_file(signature, MAX_SIGNATURE_BYTES, "release signature")?,
        name: manifest_file.clone(),
    };
    let (entries, signer) = crate::signed::authenticate(&signed, keys)?;
    let version = manifest_version(&manifest_file)?;
    let current = std::fs::read(notes).map_err(|e| {
        AppError::new(
            "release_notes_unreadable",
            format!("Could not read release notes: {e}"),
        )
    })?;
    let current = String::from_utf8(current)
        .map_err(|_| AppError::new("release_notes_unreadable", "Release notes are not UTF-8"))?;
    let rendered = crate::signed::notes_with_block(&current, &signed).ok_or_else(|| {
        AppError::new(
            "release_notes_block_invalid",
            "The release notes carry an earlier signed manifest block without its end marker",
        )
        .with_hint("Fix or remove the earlier block in the release notes, then run again.")
    })?;
    // The block must read back as exactly the manifest authenticated above.
    if crate::signed::block_from_notes(&rendered, &version).as_ref() != Some(&signed) {
        return Err(AppError::new(
            "release_notes_block_invalid",
            "The signed manifest does not read back from the rendered release notes",
        ));
    }
    if let Some(body) = crate::signed::verified_notes(&rendered, &version, &entries)? {
        let input = current.replace("\r\n", "\n");
        if input != body && input != rendered {
            return Err(AppError::new(
                "release_notes_mismatch",
                "Draft must contain exactly the signed notes or the complete signed announcement",
            ));
        }
    }
    std::fs::write(output, rendered.as_bytes()).map_err(|e| {
        AppError::new(
            "release_notes_unwritable",
            format!("Could not write release notes: {e}"),
        )
    })?;
    Ok(vec![
        ("notes", s(output.to_string_lossy().as_ref())),
        ("manifest", s(manifest_file)),
        ("version", s(version)),
        ("entries", Value::Int(entries.len().into())),
        ("signer_fingerprint", s(signer)),
    ])
}

/// `verify_release_directory(...)`: authenticate the manifest, then the set.
pub fn verify_release(
    release_dir: &Path,
    manifest: &Path,
    signature: &Path,
    keys: &TrustedKeys,
    require_complete: bool,
) -> Result<Vec<(&'static str, Value)>> {
    if !(same_dir(manifest, release_dir) && same_dir(signature, release_dir)) {
        return Err(AppError::new(
            "release_artifact_set_mismatch",
            "Release manifest and signature must be inside the release directory",
        ));
    }
    let manifest_file = name(manifest);
    if name(signature) != format!("{manifest_file}{SIGNATURE_SUFFIX}") {
        return Err(AppError::new(
            "release_artifact_set_mismatch",
            "Release signature filename does not match the manifest",
        ));
    }
    let manifest_bytes = small_file(manifest, MAX_MANIFEST_BYTES, "release manifest")?;
    let signature_bytes = small_file(signature, MAX_SIGNATURE_BYTES, "release signature")?;
    let version = manifest_version(&manifest_file)?;
    let signer = keys.verify(&manifest_bytes, &signature_bytes, &version)?;
    let entries = entries(&manifest_bytes, &text(manifest), &version)?;
    let mut result = verify_entries(release_dir, &entries, &manifest_file, require_complete)?;
    result.push(("signature", s(name(signature))));
    result.extend(signature_result(signer));
    Ok(result)
}

/// `ssh_keygen_command(executable)`.
fn ssh_keygen(executable: Option<&str>) -> Result<PathBuf> {
    match executable {
        Some(path) if !path.is_empty() => Ok(PathBuf::from(path)),
        _ => which("ssh-keygen").ok_or_else(|| {
            AppError::new(
                "ssh_keygen_unavailable",
                "OpenSSH's ssh-keygen is required to verify this release signature",
            )
            .with_hint("Install OpenSSH 8.1 or newer, then run kassiber verify-download again.")
        }),
    }
}

/// `shutil.which(name)`.
fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                candidate.is_file()
                    && candidate
                        .metadata()
                        .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            {
                candidate.is_file()
            }
        })
}

/// `ssh_keygen_output_is_unsupported(output)`.
fn keygen_unsupported(output: &str) -> bool {
    let lower = output.to_lowercase();
    lower.contains("usage: ssh-keygen")
        || ["unknown", "illegal", "invalid", "unrecognized"]
            .iter()
            .any(|word| lower.contains(&format!("{word} option")))
}

fn signing_failed(message: &str) -> AppError {
    AppError::new("release_signing_failed", message)
}

/// A `--public-key` file's bytes.
pub fn public_key(path: &Path) -> Result<Vec<u8>> {
    small_file(path, MAX_PUBLIC_KEY_BYTES, "release public key")
}

/// The version a manifest's filename carries.
pub fn version_of(manifest: &Path) -> Result<String> {
    manifest_version(&name(manifest))
}

/// Sign only the complete snapshot for the approved tag and reviewed changelog.
pub fn sign(
    manifest: &Path,
    public_key: &Path,
    reviewed_notes: &str,
    output: Option<&Path>,
    ssh_keygen_executable: Option<&str>,
    overwrite: bool,
    source: &crate::provenance::Source,
) -> Result<PathBuf> {
    let expected = normalize_fingerprint(&source.signer)?;
    let public_key_bytes = self::public_key(public_key)?;
    if fingerprint(&parse_public_key(&public_key_bytes)?.1) != expected {
        return Err(AppError::new(
            "release_fingerprint_mismatch",
            "Release public key does not match the pinned policy fingerprint",
        )
        .with_hint("Select the Kassiber release public key named in the signing policy.")
        .with_details(dict([("expected_fingerprint", s(expected.as_str()))])));
    }
    let manifest_bytes = small_file(manifest, MAX_MANIFEST_BYTES, "release manifest")?;
    let dir = manifest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    source.check(dir, &manifest_bytes, &expected)?;
    source.check_notes(&manifest_bytes, reviewed_notes)?;
    let entries = entries(&manifest_bytes, &text(manifest), &source.version)?;
    verify_entries(dir, &entries, &name(manifest), true)?;
    let signature = match output {
        Some(path) => path.to_path_buf(),
        None => manifest.with_file_name(format!("{}{SIGNATURE_SUFFIX}", name(manifest))),
    };
    let exists = || {
        AppError::new(
            "release_signature_exists",
            format!("Signature already exists: {}", text(&signature)),
        )
        .with_hint("Pass --overwrite only when intentionally replacing this signature.")
    };
    if signature.exists() && !overwrite {
        return Err(exists());
    }
    let keygen = ssh_keygen(ssh_keygen_executable)?;
    // -U makes ssh-keygen use only the agent key: it must never fall back to
    // a private-key file that happens to sit next to the release .pub. The
    // manifest goes over stdin and the signature comes back on stdout, so
    // ssh-keygen never names, prompts for, or overwrites a file itself.
    let spawned = Command::new(&keygen)
        .args(["-Y", "sign", "-n", NAMESPACE, "-U", "-f"])
        .arg(public_key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child =
        spawned.map_err(|_| signing_failed("ssh-keygen could not sign the release manifest"))?;
    let mut stdin = child.stdin.take().unwrap();
    let payload = manifest_bytes.clone();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&payload);
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < SIGNING_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(signing_failed(
                    "ssh-keygen could not sign the release manifest",
                ));
            }
        }
    };
    let _ = writer.join();
    let read_all = |stream: Option<&mut dyn std::io::Read>| {
        let mut bytes = Vec::new();
        if let Some(stream) = stream {
            let _ = stream.read_to_end(&mut bytes);
        }
        bytes
    };
    let signature_bytes = read_all(child.stdout.as_mut().map(|s| s as &mut dyn std::io::Read));
    let stderr = read_all(child.stderr.as_mut().map(|s| s as &mut dyn std::io::Read));
    if !status.success() || signature_bytes.is_empty() {
        let stderr = &stderr[..stderr.len().min(4096)];
        if keygen_unsupported(&String::from_utf8_lossy(stderr)) {
            return Err(AppError::new(
                "ssh_keygen_unsupported",
                "This ssh-keygen cannot create OpenSSH signatures",
            )
            .with_hint("Install OpenSSH 8.1 or newer."));
        }
        return Err(signing_failed("ssh-keygen could not sign the release manifest")
            .with_hint("Check that SSH_AUTH_SOCK points at the agent holding the release key and approve the request."));
    }
    if signature_bytes.len() as u64 > MAX_SIGNATURE_BYTES {
        return Err(signing_failed(
            "ssh-keygen produced an unexpectedly large signature",
        ));
    }
    if small_file(manifest, MAX_MANIFEST_BYTES, "release manifest")? != manifest_bytes {
        return Err(signing_failed("Release manifest changed during signing"));
    }
    if let Err(error) = verify_signature(
        &manifest_bytes,
        &signature_bytes,
        &public_key_bytes,
        &expected,
    ) {
        return Err(signing_failed(
            "The new release signature did not verify against the pinned fingerprint",
        )
        .with_details(dict([
            ("expected_fingerprint", s(expected.as_str())),
            ("verification_error", s(error.code.as_str())),
        ])));
    }
    let temporary =
        signature.with_file_name(format!(".{}.{}.tmp", name(&signature), std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let write_failed = || {
        signing_failed(&format!(
            "Could not write release signature: {}",
            text(&signature)
        ))
    };
    let written = (|| -> std::io::Result<()> {
        let mut handle = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        handle.write_all(&signature_bytes)?;
        handle.flush()?;
        handle.sync_all()
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
        return Err(write_failed());
    }
    let installed = if overwrite {
        std::fs::rename(&temporary, &signature).map_err(|_| write_failed())
    } else {
        // Atomic no-clobber publication: fails if the signature appeared meanwhile.
        match std::fs::hard_link(&temporary, &signature) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(exists()),
            Err(_) => Err(write_failed()),
        }
    };
    let _ = std::fs::remove_file(&temporary);
    installed?;
    Ok(signature)
}

/// `manifest check-notes`: published release notes carry a block that reads back as a manifest
/// a policy key signed for `version`, exactly as the update check will read it.
pub fn check_notes(
    notes: &Path,
    version: &str,
    keys: &TrustedKeys,
    release_dir: Option<&Path>,
) -> Result<Vec<(&'static str, Value)>> {
    let version = crate::verify::release_version(version)?;
    let raw = std::fs::read(notes).map_err(|e| {
        AppError::new(
            "release_notes_unreadable",
            format!("Could not read release notes: {e}"),
        )
    })?;
    let text = String::from_utf8(raw)
        .map_err(|_| AppError::new("release_notes_unreadable", "Release notes are not UTF-8"))?;
    let signed = crate::signed::block_from_notes(&text, &version).ok_or_else(|| {
        AppError::new(
            "release_notes_block_invalid",
            "The release notes carry no signed manifest block",
        )
    })?;
    let (entries, signer) = crate::signed::authenticate(&signed, keys)?;
    crate::signed::verified_notes(&text, &version, &entries)?;
    if let Some(dir) = release_dir {
        if signed.manifest != small_file(&dir.join(&signed.name), MAX_MANIFEST_BYTES, "manifest")?
            || signed.signature
                != small_file(
                    &dir.join(format!("{}.sig", signed.name)),
                    MAX_SIGNATURE_BYTES,
                    "signature",
                )?
        {
            return Err(AppError::new(
                "release_notes_mismatch",
                "Announcement differs from the downloaded manifest or signature",
            ));
        }
    }
    Ok(vec![
        ("manifest", s(signed.name)),
        ("version", s(version)),
        ("entries", Value::Int(entries.len().into())),
        ("signer_fingerprint", s(signer)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announce_adds_only_a_block_the_release_key_signed() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/real_release");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = std::env::temp_dir().join(format!("kassiber-announce-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("kassiber-1.0.0-alpha.2-manifest.txt");
        let signature = dir.join("kassiber-1.0.0-alpha.2-manifest.txt.sig");
        std::fs::copy(data.join(name(&manifest)), &manifest).unwrap();
        std::fs::copy(data.join(name(&signature)), &signature).unwrap();
        let notes = dir.join("notes.md");
        std::fs::write(&notes, "### Fixed\n\n- Something.\n").unwrap();
        let output = dir.join("out.md");
        let keys = &crate::signers::load_policy(
            &root.join("packaging/release/signing-policy.json"),
            &root,
            true,
        )
        .unwrap()
        .trusted();
        announce(&manifest, &signature, keys, &notes, &output).unwrap();
        let written = std::fs::read_to_string(&output).unwrap();
        assert!(written
            .starts_with("### Fixed\n\n- Something.\n\n<!-- kassiber-signed-manifest:begin -->"));
        assert_eq!(
            crate::signed::notes_status(&written, "1.0.0-alpha.2", keys).0,
            "verified"
        );
        let entries = check_notes(&output, "v1.0.0-alpha.2", keys, None).unwrap();
        assert_eq!(entries[2].1, Value::Int(12.into()));
        // A block GitHub (or anyone) altered no longer passes.
        let altered = output.with_extension("altered.md");
        std::fs::write(&altered, written.replace("b46be99a", "b46be99b")).unwrap();
        assert!(check_notes(&altered, "1.0.0-alpha.2", keys, None).is_err());
        std::fs::write(&altered, "### Fixed\n").unwrap();
        assert!(check_notes(&altered, "1.0.0-alpha.2", keys, None).is_err());
        let mut forged = std::fs::read(&manifest).unwrap();
        forged[100] ^= 1;
        std::fs::write(&manifest, forged).unwrap();
        std::fs::remove_file(&output).unwrap();
        let error = announce(&manifest, &signature, keys, &notes, &output).unwrap_err();
        assert_eq!(error.code, "release_signature_verification_failed");
        assert!(!output.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
