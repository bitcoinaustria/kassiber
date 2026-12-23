//! Recover the full source revision from signed archive bytes, never by
//! guessing it from the version or trusting a report-supplied public key.
use super::*;
use kassiber_release::signed::{authenticate, SignedManifest, TrustedKey, RELEASE_FINGERPRINT};
use serde::Deserialize;

const ARCHIVE: &str = "kassiber-cli-linux-x64.tar.gz";

#[derive(Deserialize)]
struct Build {
    schema_version: u32,
    version: String,
    commit: String,
}

pub fn check(dir: &Path, version: &str) -> Result<String> {
    if version.len() > 48
        || !version.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || version.trim() != version
        || kassiber_release::version::parse_version(version).is_none()
    {
        return Err("invalid product version".into());
    }
    let name = format!("kassiber-{version}-manifest.txt");
    let signed = SignedManifest {
        manifest: read(&dir.join(&name), 1 << 20)?,
        signature: read(&dir.join(format!("{name}.sig")), 16384)?,
        name,
    };
    let entries =
        authenticate(&signed, &TrustedKey::built_in()).map_err(|_| "untrusted release manifest")?;
    let bytes = read(&dir.join(ARCHIVE), 160 << 20)?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    if !entries
        .iter()
        .any(|(file, sha)| file == ARCHIVE && sha == &hash)
    {
        return Err("archive differs from signed release".into());
    }
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()).take(512 << 20));
    let mut found = None;
    for entry in archive.entries()? {
        let file = entry?;
        if file.path()?.as_ref() != Path::new("kassiber-cli-linux-x64/BUILD_INFO.json") {
            continue;
        }
        if found.is_some() || !file.header().entry_type().is_file() || file.size() > 8192 {
            return Err("invalid build info".into());
        }
        let build: Build = serde_json::from_reader(file)?;
        if build.schema_version != 1
            || build.version != version
            || build.commit.len() != 40
            || !build.commit.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid release identity".into());
        }
        found = Some(build.commit);
    }
    let commit = found.ok_or("missing build info")?;
    println!("Release manifest verified with Ed25519 {RELEASE_FINGERPRINT}");
    println!("Authenticated Linux CLI v{version} ({commit})");
    Ok(commit)
}
