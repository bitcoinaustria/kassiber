//! The signed manifest the release notes carry, and `verify-download` without
//! hand-supplied key or manifest paths.
//!
//! The update check believes a release only when the release notes carry its
//! manifest with a signature from a release key built into this copy
//! ([`TrustedKeys::built_in`]), as Sparrow believes only a version file signed
//! by its pinned address. The same manifest then lets the user check a
//! downloaded file against the release they were told about. Everything here is
//! local; nothing fetches or runs anything.
use std::path::{Path, PathBuf};

use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;

use crate::signers::TrustedKeys;
use crate::verify::{
    expand, manifest_entries, manifest_version, name, open_regular, sha256_file, small_file,
    MAX_MANIFEST_BYTES, MAX_PUBLIC_KEY_BYTES, MAX_SIGNATURE_BYTES, NAMESPACE, PRINCIPAL,
};
use crate::Result;

const BLOCK_BEGIN: &str = "<!-- kassiber-signed-manifest:begin -->";
const BLOCK_END: &str = "<!-- kassiber-signed-manifest:end -->";
const FENCE_OPEN: &str = "```text";
const FENCE_CLOSE: &str = "```";
/// How many manifests next to a download are looked at, newest first.
const MAX_FOLDER_MANIFESTS: usize = 32;

/// A manifest and its detached signature, as signed (LF line ends).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedManifest {
    /// `kassiber-<version>-manifest.txt`.
    pub name: String,
    pub manifest: Vec<u8>,
    pub signature: Vec<u8>,
}

/// The block the release workflow appends to the release notes: the manifest
/// and its signature in two fenced blocks, folded away under a summary.
pub fn render_block(signed: &SignedManifest) -> String {
    let body = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .replace("\r\n", "\n")
            .trim_end_matches('\n')
            .to_owned()
    };
    format!(
        "{BLOCK_BEGIN}\n<details>\n<summary>Signed release manifest ({name})</summary>\n\n\
         Kassiber checks this manifest with its built-in release key before it reports this \
         release, and you can check a download against it in Kassiber.\n\n\
         {FENCE_OPEN}\n{manifest}\n{FENCE_CLOSE}\n\n{FENCE_OPEN}\n{signature}\n{FENCE_CLOSE}\n\n\
         </details>\n{BLOCK_END}\n",
        name = signed.name,
        manifest = body(&signed.manifest),
        signature = body(&signed.signature),
    )
}

/// Release notes with any earlier block replaced by this one, or `None` when an
/// earlier block has no end marker: removing it would take the notes after it
/// along, so the notes must be fixed by hand first.
pub fn notes_with_block(notes: &str, signed: &SignedManifest) -> Option<String> {
    let notes = notes.replace("\r\n", "\n");
    let mut kept = notes.as_str().to_owned();
    while let Some(start) = kept.find(BLOCK_BEGIN) {
        let end = start + kept[start..].find(BLOCK_END)?;
        // Another begin marker before this block's end: an earlier block is torn, and pairing
        // it with a later end would delete the notes in between.
        if kept[start + BLOCK_BEGIN.len()..end].contains(BLOCK_BEGIN) {
            return None;
        }
        kept.replace_range(start..end + BLOCK_END.len(), "");
    }
    let kept = kept.trim_end_matches('\n');
    Some(if kept.is_empty() {
        render_block(signed)
    } else {
        format!("{kept}\n\n{}", render_block(signed))
    })
}

/// The manifest and signature from release notes, as signed, or `None` when
/// the notes carry no well-formed block. The tag names the version: the
/// signature still has to be checked.
pub fn block_from_notes(notes: &str, version: &str) -> Option<SignedManifest> {
    let notes = notes.replace("\r\n", "\n");
    let start = notes.find(BLOCK_BEGIN)? + BLOCK_BEGIN.len();
    let end = start + notes[start..].find(BLOCK_END)?;
    let mut blocks: Vec<String> = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in notes[start..end].split('\n') {
        match open.as_mut() {
            None if line.trim_end() == FENCE_OPEN => open = Some(Vec::new()),
            None => {}
            Some(lines) if line.trim_end() == FENCE_CLOSE => {
                blocks.push(format!("{}\n", lines.join("\n")));
                open = None;
            }
            Some(lines) => lines.push(line),
        }
    }
    let [manifest, signature] = <[String; 2]>::try_from(blocks).ok()?;
    if manifest.len() as u64 > MAX_MANIFEST_BYTES || signature.len() as u64 > MAX_SIGNATURE_BYTES {
        return None;
    }
    Some(SignedManifest {
        name: format!("kassiber-{version}-manifest.txt"),
        manifest: manifest.into_bytes(),
        signature: signature.into_bytes(),
    })
}

/// The manifest's entries and the fingerprint that signed it, once a key in
/// `keys` signed it for the version its name and header carry.
pub fn authenticate(
    signed: &SignedManifest,
    keys: &TrustedKeys,
) -> Result<(Vec<(String, String)>, String)> {
    let version = manifest_version(&signed.name)?;
    let signer = keys.verify(&signed.manifest, &signed.signature, &version)?;
    let entries = manifest_entries(&signed.manifest, &signed.name, &version)?;
    if entries.is_empty() {
        return Err(
            AppError::new("invalid_release_manifest", "Release manifest is empty")
                .with_details(dict([("path", s(signed.name.as_str()))])),
        );
    }
    Ok((entries, signer))
}

/// One complete plain-text instruction can appear directly on the offer.
/// Never truncate an instruction or strip a qualification from it.
pub(crate) fn upgrade_notice(body: &str) -> Result<Option<&str>> {
    let invalid = || {
        AppError::new(
            "invalid_upgrade_warning",
            "Use one plain bullet of at most 96 bytes under Upgrade warning",
        )
    };
    let mut notice = None;
    let mut lines = body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .peekable();
    while let Some(line) = lines.next() {
        if line.trim_end() != "### Upgrade warning" {
            continue;
        }
        let text = lines
            .next()
            .and_then(|line| line.strip_prefix("- "))
            .ok_or_else(invalid)?;
        if notice.is_some()
            || text.trim().is_empty()
            || text.len() > 96
            || !text
                .chars()
                .all(|c| c.is_alphanumeric() || " .,!?:()-'’".contains(c))
            || lines.peek().is_some_and(|line| !line.starts_with("### "))
        {
            return Err(invalid());
        }
        notice = Some(text);
    }
    Ok(notice)
}

/// Check the exact text to be displayed against the already authenticated
/// asset list. Older releases have no notes asset. The finalizer appends a
/// blank line and the manifest block to the LF-terminated Markdown file.
pub(crate) fn verified_notes(
    notes: &str,
    version: &str,
    entries: &[(String, String)],
) -> Result<Option<String>> {
    use sha2::{Digest, Sha256};
    let file = format!("kassiber-{version}-notes.md");
    let Some((_, expected)) = entries.iter().find(|(name, _)| name == &file) else {
        return Ok(None);
    };
    let mismatch = || {
        AppError::new(
            "release_notes_mismatch",
            format!("Release notes do not match {file} in the signed manifest"),
        )
    };
    let normalized = notes.replace("\r\n", "\n");
    let signed = block_from_notes(notes, version).ok_or_else(mismatch)?;
    if !crate::verify::single_armor(&signed.signature) {
        return Err(mismatch());
    }
    let prefix = normalized
        .strip_suffix(&render_block(&signed))
        .ok_or_else(mismatch)?;
    let body = prefix.strip_suffix('\n').ok_or_else(mismatch)?;

    let digest: String = Sha256::digest(body.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !body.ends_with('\n')
        || body.ends_with("\n\n")
        || body.contains(['\r', '\0'])
        || body.contains(BLOCK_BEGIN)
        || body.contains(BLOCK_END)
        || digest != *expected
    {
        return Err(mismatch());
    }
    upgrade_notice(body)?;
    Ok(Some(body.to_owned()))
}

/// A mismatch in the notes suppresses the excerpt alone. The manifest
/// still authenticates the packages independently.
pub fn notes_status(
    notes: &str,
    version: &str,
    key: &TrustedKeys,
) -> (&'static str, Option<SignedManifest>, Option<String>) {
    let Some(signed) = block_from_notes(notes, version) else {
        return ("missing", None, None);
    };
    match authenticate(&signed, key) {
        Ok((entries, _)) => {
            let body = verified_notes(notes, version, &entries).ok().flatten();
            ("verified", Some(signed), body)
        }
        Err(_) => ("invalid", None, None),
    }
}

/// `kassiber-<version>-manifest.txt` files with a `.sig` beside them in the
/// download's folder, newest version first.
fn folder_manifests(artifact: &Path) -> Vec<SignedManifest> {
    let folder = match artifact.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let Ok(listing) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut found: Vec<(crate::version::Version, PathBuf, String)> = listing
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let file = entry.file_name().to_str()?.to_owned();
            // Regular files only (not following links): opening a FIFO that happens to carry a
            // manifest's name would block the check.
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let version = manifest_version(&file).ok()?;
            let parsed = crate::version::parse_version(&version)?;
            Some((parsed, entry.path(), file))
        })
        .collect();
    found.sort_by(|a, b| crate::version::compare(&b.0, &a.0));
    found
        .into_iter()
        .filter_map(|(_, path, file)| {
            let signature = PathBuf::from(format!("{}.sig", path.to_string_lossy()));
            if !std::fs::symlink_metadata(&signature)
                .ok()?
                .file_type()
                .is_file()
            {
                return None;
            }
            Some(SignedManifest {
                manifest: small_file(&path, MAX_MANIFEST_BYTES, "release manifest").ok()?,
                signature: small_file(&signature, MAX_SIGNATURE_BYTES, "release signature").ok()?,
                name: file,
            })
        })
        .take(MAX_FOLDER_MANIFESTS)
        .collect()
}

/// What `verify-download` may use besides the download itself.
pub struct Inputs<'a> {
    /// `--manifest`; its signature is `--signature` or the manifest path plus `.sig`.
    pub manifest: Option<&'a str>,
    pub signature: Option<&'a str>,
    /// `--public-key` and `--fingerprint`, which come together.
    pub public_key: Option<&'a str>,
    pub fingerprint: Option<&'a str>,
    /// Local file checks discover sibling manifests. The clicked downloader
    /// must authenticate only the signed announcement it has in memory.
    pub discover_siblings: bool,
    /// The manifest the last update check authenticated, if any.
    pub update_check: Option<SignedManifest>,
}

fn arguments_error(message: &str) -> AppError {
    AppError::new("validation", message)
}

/// `verify-download` when some inputs are left out: the built-in keys stand
/// in for `--public-key`/`--fingerprint`, and without `--manifest` the signed
/// manifests beside the download (and the one the last update check
/// authenticated) are tried. The file is matched by its SHA-256, so a browser
/// that renamed it (`… (1).dmg`) does not matter; the manifest names it.
pub fn verify_download_auto(artifact: &str, inputs: Inputs<'_>) -> Result<Value> {
    let keys = match (inputs.public_key, inputs.fingerprint) {
        (None, None) => TrustedKeys::built_in(),
        (Some(public_key), Some(fingerprint)) => TrustedKeys::given(
            small_file(
                &expand(public_key),
                MAX_PUBLIC_KEY_BYTES,
                "release public key",
            )?,
            fingerprint,
        ),
        _ => {
            return Err(arguments_error(
                "--public-key and --fingerprint must be given together",
            ))
        }
    };
    if inputs.signature.is_some() && inputs.manifest.is_none() {
        return Err(arguments_error("--signature needs --manifest"));
    }
    let artifact_path = expand(artifact);
    // Refuse a missing, symlinked or non-regular download before reading anything else.
    open_regular(&artifact_path, "release artifact")?;
    let file = name(&artifact_path);
    let mut candidates: Vec<(SignedManifest, &'static str)> = Vec::new();
    let explicit = inputs.manifest.is_some();
    if let Some(manifest) = inputs.manifest {
        let manifest_path = expand(manifest);
        let signature_path = match inputs.signature {
            Some(signature) => expand(signature),
            None => PathBuf::from(format!("{}.sig", manifest_path.to_string_lossy())),
        };
        candidates.push((
            SignedManifest {
                manifest: small_file(&manifest_path, MAX_MANIFEST_BYTES, "release manifest")?,
                signature: small_file(&signature_path, MAX_SIGNATURE_BYTES, "release signature")?,
                name: name(&manifest_path),
            },
            "files",
        ));
    } else {
        if inputs.discover_siblings {
            candidates.extend(
                folder_manifests(&artifact_path)
                    .into_iter()
                    .map(|m| (m, "files")),
            );
        }
        // The cached manifest stays a candidate unless a file beside the download is the same
        // signed manifest: a stale or broken same-named copy must not hide it.
        if let Some(cached) = inputs.update_check {
            if !candidates.iter().any(|(m, _)| *m == cached) {
                candidates.push((cached, "update_check"));
            }
        }
    }
    if candidates.is_empty() {
        return Err(AppError::new(
            "release_manifest_not_found",
            format!("No signed Kassiber release manifest found for {file}"),
        )
        .with_hint(
            "Download kassiber-<version>-manifest.txt and its .sig from the same release into the \
             folder of the download, or check for updates first.",
        )
        .with_details(dict([("artifact", s(file.as_str()))])));
    }
    // Every signature is checked before the download is read, as with explicit inputs.
    let mut first_refusal: Option<AppError> = None;
    let mut authenticated = Vec::new();
    for (signed, source) in &candidates {
        match authenticate(signed, &keys) {
            Ok((entries, signer)) => authenticated.push((signed, *source, entries, signer)),
            Err(error) if explicit => return Err(error),
            Err(error) => {
                first_refusal.get_or_insert(error);
            }
        }
    }
    if authenticated.is_empty() {
        if let Some(error) = first_refusal {
            return Err(error);
        }
    }
    let actual = sha256_file(&artifact_path)?;
    let mut mismatch: Option<(String, String)> = None;
    for (signed, source, entries, signer) in &authenticated {
        if let Some((entry, _)) = entries.iter().find(|(_, digest)| *digest == actual) {
            return Ok(dict([
                ("verified", Value::Bool(true)),
                ("artifact", s(entry.as_str())),
                ("file", s(file.as_str())),
                ("sha256", s(actual.as_str())),
                ("version", s(manifest_version(&signed.name)?)),
                ("manifest", s(signed.name.as_str())),
                ("manifest_source", s(*source)),
                ("signature", s(format!("{}.sig", signed.name))),
                ("signer_fingerprint", s(signer.as_str())),
                ("signer_principal", s(PRINCIPAL)),
                ("signature_namespace", s(NAMESPACE)),
                ("built_in_key", Value::Bool(keys.built_in)),
            ]));
        }
        if mismatch.is_none() {
            if let Some((_, digest)) = entries.iter().find(|(entry, _)| *entry == file) {
                mismatch = Some((signed.name.clone(), digest.clone()));
            }
        }
    }
    if let Some((manifest, expected)) = mismatch {
        return Err(AppError::new(
            "release_artifact_hash_mismatch",
            format!("SHA-256 mismatch for {file}"),
        )
        .with_hint("Do not install or run this file. Delete it and download the release again.")
        .with_details(dict([
            ("artifact", s(file.as_str())),
            ("manifest", s(manifest)),
            ("expected_sha256", s(expected)),
            ("actual_sha256", s(actual)),
        ])));
    }
    Err(AppError::new(
        "artifact_not_in_release_manifest",
        format!("No signed Kassiber release manifest lists {file}"),
    )
    .with_hint("Do not install or run this file unless you can verify it another way.")
    .with_details(dict([
        ("artifact", s(file.as_str())),
        ("actual_sha256", s(actual)),
    ])))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &[u8] =
        include_bytes!("../tests/data/real_release/kassiber-1.0.0-alpha.2-manifest.txt");
    const SIGNATURE: &[u8] =
        include_bytes!("../tests/data/real_release/kassiber-1.0.0-alpha.2-manifest.txt.sig");

    fn real() -> SignedManifest {
        SignedManifest {
            name: "kassiber-1.0.0-alpha.2-manifest.txt".into(),
            manifest: MANIFEST.to_vec(),
            signature: SIGNATURE.to_vec(),
        }
    }

    #[test]
    fn a_published_release_verifies_with_the_built_in_key() {
        let (entries, _) = authenticate(&real(), &TrustedKeys::built_in()).unwrap();
        assert!(entries
            .iter()
            .any(|(name, _)| name == "kassiber-macos-arm64.dmg"));
        let mut forged = real();
        forged.manifest[200] ^= 1;
        assert!(authenticate(&forged, &TrustedKeys::built_in()).is_err());
        // A genuine manifest under another version's name is refused.
        let mut renamed = real();
        renamed.name = "kassiber-1.0.0-manifest.txt".into();
        assert!(authenticate(&renamed, &TrustedKeys::built_in()).is_err());
    }

    fn status(notes: &str, version: &str) -> &'static str {
        notes_status(notes, version, &TrustedKeys::built_in()).0
    }

    #[test]
    fn the_notes_block_round_trips_and_replaces_an_earlier_one() {
        let notes = notes_with_block("### Added\n\n- A thing.\n", &real()).unwrap();
        assert!(
            notes.starts_with("### Added\n\n- A thing.\n\n<!-- kassiber-signed-manifest:begin -->")
        );
        assert_eq!(block_from_notes(&notes, "1.0.0-alpha.2"), Some(real()));
        assert_eq!(status(&notes, "1.0.0-alpha.2"), "verified");
        // GitHub's web editor stores CRLF; the signed bytes are LF.
        assert_eq!(
            status(&notes.replace('\n', "\r\n"), "1.0.0-alpha.2"),
            "verified"
        );
        let again = notes_with_block(&notes, &real()).unwrap();
        assert_eq!(again, notes);
        assert_eq!(again.matches(BLOCK_BEGIN).count(), 1);
        // The tag names the version the signed manifest must carry.
        assert_eq!(status(&notes, "1.0.0-alpha.3"), "invalid");
        assert_eq!(status("just notes", "1.0.0-alpha.2"), "missing");
        let tampered = notes.replace("b46be99a", "b46be99b");
        assert_eq!(status(&tampered, "1.0.0-alpha.2"), "invalid");
        let one_block = notes.replacen(FENCE_OPEN, "", 1);
        assert_eq!(status(&one_block, "1.0.0-alpha.2"), "missing");
        // A start marker without its end is refused rather than cutting the notes after it.
        let torn = format!("{BLOCK_BEGIN}\nhalf a block\n\n### Fixed\n\n- Keep me.\n");
        assert_eq!(notes_with_block(&torn, &real()), None);
        // Also when a complete block follows the torn one.
        let torn_then_whole = format!("{torn}\n{}", render_block(&real()));
        assert_eq!(notes_with_block(&torn_then_whole, &real()), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kassiber-signed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn inputs(update_check: Option<SignedManifest>) -> Inputs<'static> {
        Inputs {
            manifest: None,
            signature: None,
            public_key: None,
            fingerprint: None,
            discover_siblings: true,
            update_check,
        }
    }

    #[test]
    fn download_cannot_substitute_a_valid_sibling_for_the_clicked_signature() {
        let dir = scratch("offer-only");
        let mut clicked = real();
        std::fs::write(dir.join(&clicked.name), &clicked.manifest).unwrap();
        std::fs::write(
            dir.join(format!("{}.sig", clicked.name)),
            &clicked.signature,
        )
        .unwrap();
        clicked.signature.clear();
        let dmg = dir.join("kassiber-macos-arm64.dmg");
        std::fs::write(&dmg, b"not the release").unwrap();
        let mut offer = inputs(Some(clicked));
        offer.discover_siblings = false;
        let error = verify_download_auto(&dmg.to_string_lossy(), offer).unwrap_err();
        assert_eq!(error.code, "release_signature_verification_failed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A broken same-named copy beside the download does not hide the cached manifest. The fake
    /// dmg cannot match, so reaching the hash comparison (a mismatch against the real manifest)
    /// proves the cached manifest authenticated.
    #[test]
    fn a_broken_sibling_does_not_hide_the_cached_manifest() {
        let dir = scratch("sibling");
        std::fs::write(dir.join("kassiber-1.0.0-alpha.2-manifest.txt"), MANIFEST).unwrap();
        std::fs::write(
            dir.join("kassiber-1.0.0-alpha.2-manifest.txt.sig"),
            b"not a signature\n",
        )
        .unwrap();
        let dmg = dir.join("kassiber-macos-arm64.dmg");
        std::fs::write(&dmg, b"not the release").unwrap();
        let error = verify_download_auto(&dmg.to_string_lossy(), inputs(Some(real()))).unwrap_err();
        assert_eq!(error.code, "release_artifact_hash_mismatch");
        let error = verify_download_auto(&dmg.to_string_lossy(), inputs(None)).unwrap_err();
        assert_eq!(error.code, "release_signature_verification_failed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A FIFO named like a manifest is skipped, not opened (which would block).
    #[cfg(unix)]
    #[test]
    fn a_manifest_named_fifo_is_skipped() {
        let dir = scratch("fifo");
        nix::unistd::mkfifo(
            &dir.join("kassiber-9.9.9-manifest.txt"),
            nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
        )
        .unwrap();
        std::fs::write(dir.join("kassiber-9.9.9-manifest.txt.sig"), b"x").unwrap();
        let dmg = dir.join("kassiber-macos-arm64.dmg");
        std::fs::write(&dmg, b"not the release").unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        let path = dmg.to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let _ = send.send(verify_download_auto(&path, inputs(None)).unwrap_err().code);
        });
        let code = recv
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the scan must not block on the FIFO");
        assert_eq!(code, "release_manifest_not_found");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A FIFO named as the download (or the manifest) is refused at once: no writer needed.
    #[cfg(unix)]
    #[test]
    fn a_fifo_named_by_the_user_is_refused_without_blocking() {
        let dir = scratch("fifo-named");
        let fifo = dir.join("kassiber-macos-arm64.dmg");
        nix::unistd::mkfifo(
            &fifo,
            nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
        )
        .unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        let path = fifo.to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let _ = send.send(verify_download_auto(&path, inputs(None)).unwrap_err().code);
        });
        let code = recv
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("opening the FIFO must not block");
        assert_eq!(code, "release_verification_file_error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
