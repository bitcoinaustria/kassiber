//! The signed release files a Kassiber Proof carries. Nothing is fetched here.
use std::{fs, io::Read, path::Path};

type Pair = (Vec<u8>, Vec<u8>);

/// Whether a proof made now would name a signed release of `version`. This
/// only looks for the files; the signature is checked when the proof is made.
pub fn known(version: &str) -> bool {
    files(version).is_ok_and(|(manifest, _)| !manifest.is_empty())
}

/// The manifest of `version` and its signature. A portable install can carry
/// both next to the executable. Otherwise an earlier update check stored
/// them. Without either, both come back empty and the proof says unsigned.
pub fn files(version: &str) -> Result<Pair, &'static str> {
    const INVALID: &str = "The signed release files cannot be read.";
    let exe = std::env::current_exe().map_err(|_| INVALID)?;
    let name = format!("kassiber-{version}-manifest.txt");
    let paths = [
        exe.with_file_name(&name),
        exe.with_file_name(format!("{name}.sig")),
    ];
    if paths.iter().all(|p| {
        p.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    }) {
        // Sealed applications cannot add files next to their executable.
        // Never start an update check for this.
        let cached = crate::Context::from_env()
            .ok()
            .and_then(|ctx| crate::release_cache::find(&ctx, &name));
        return cached.map_or(Ok((vec![], vec![])), |m| {
            pair(
                version,
                m.manifest.into_bytes(),
                m.manifest_signature.into_bytes(),
            )
        });
    }
    let small = |path: &Path, max: u64| {
        let meta = path.symlink_metadata().map_err(|_| INVALID)?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > max {
            return Err(INVALID);
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(|_| INVALID)?
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| INVALID)?;
        if bytes.len() as u64 != meta.len() {
            return Err(INVALID);
        }
        Ok(bytes)
    };
    pair(version, small(&paths[0], 65536)?, small(&paths[1], 4096)?)
}

/// A matching file name is only a hint. The proof checks the signature.
fn pair(version: &str, manifest: Vec<u8>, signature: Vec<u8>) -> Result<Pair, &'static str> {
    if signature.is_empty()
        || manifest.len() > 65536
        || signature.len() > 4096
        || std::str::from_utf8(&manifest)
            .ok()
            .and_then(|s| s.lines().nth(1))
            .and_then(|s| s.strip_prefix("# Version: "))
            != Some(version)
    {
        return Err("The signed release files belong to another version.");
    }
    Ok((manifest, signature))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_files_must_name_this_version_and_be_signed() {
        let manifest = b"# Kassiber release manifest v1\n# Version: 1.0.0\n".to_vec();
        assert!(pair("2.0.0", manifest.clone(), vec![1]).is_err());
        assert!(pair("1.0.0", manifest.clone(), vec![]).is_err());
        assert!(pair("1.0.0", manifest, vec![1]).is_ok());
    }
}
