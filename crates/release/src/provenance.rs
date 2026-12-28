//! Release-only source identity. The operator approves the raw tag object
//! and its direct commit, independently of the draft supplied by GitHub.
use std::path::Path;

use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;
use sha2::{Digest, Sha256};

use crate::signers::TrustedKeys;
use crate::verify::{
    manifest_entries, release_version, small_file, MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES,
};
use crate::Result;

pub const MAX_TAG: u64 = 64 * 1024;
const REPOSITORY: &str = "https://github.com/bitcoinaustria/kassiber";
const PACKAGES: &[&str] = &[
    "kassiber-cli-linux-x64.deb",
    "kassiber-cli-linux-x64.rpm",
    "kassiber-cli-linux-x64.tar.gz",
    "kassiber-cli-macos-arm64.tar.gz",
    "kassiber-cli-windows-x64.zip",
    "kassiber-linux-x64.AppImage",
    "kassiber-linux-x64.deb",
    "kassiber-linux-x64.rpm",
    "kassiber-macos-arm64.app.zip",
    "kassiber-macos-arm64.dmg",
    "kassiber-proof-programs.tar.gz",
    "kassiber-windows-x64.exe",
    "kassiber-windows-x64.msi",
];

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn invalid(reason: &str) -> AppError {
    AppError::new("release_source_mismatch", reason)
}

pub fn oid(value: &str) -> Result<&str> {
    if value.len() != 40
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(invalid("Expected a full lowercase Git object ID"));
    }
    Ok(value)
}

pub struct Source {
    pub version: String,
    pub signer: String,
    pub commit: String,
    pub tag_object: String,
    tree: String,
    raw: Vec<u8>,
}

impl Source {
    /// The caller resolves the object IDs in the local repository without
    /// replace refs. Verify the signed header, never an abbreviated ref name.
    pub fn from_git(
        version: &str,
        commit: &str,
        tag_object: &str,
        tree: &str,
        raw: Vec<u8>,
        keys: &TrustedKeys,
    ) -> Result<Self> {
        let version = release_version(version)?;
        oid(commit)?;
        oid(tag_object)?;
        oid(tree)?;
        if raw.len() as u64 > MAX_TAG || raw.contains(&0) {
            return Err(invalid("Invalid Git tag object"));
        }
        let text =
            std::str::from_utf8(&raw).map_err(|_| invalid("Expected a UTF-8 annotated Git tag"))?;
        let (header, _) = text
            .split_once("\n\n")
            .ok_or_else(|| invalid("Expected an annotated Git tag"))?;
        let prefix = format!("object {commit}\ntype commit\ntag v{version}\ntagger ");
        if !header
            .strip_prefix(&prefix)
            .is_some_and(|tagger| !tagger.is_empty() && !tagger.contains('\n'))
        {
            return Err(invalid(
                "Signed tag name, object type or target differs from the approved release",
            ));
        }
        let marker = "\n-----BEGIN SSH SIGNATURE-----\n";
        let offset = text
            .find(marker)
            .ok_or_else(|| invalid("The release tag must be SSH signed"))?
            + 1;
        if !crate::verify::single_armor(&raw[offset..]) {
            return Err(invalid("Expected one final SSH signature on the Git tag"));
        }
        let signer = keys.verify_tag(&raw[..offset], &raw[offset..], &version)?;
        Ok(Self {
            version,
            signer,
            commit: commit.into(),
            tag_object: tag_object.into(),
            tree: tree.into(),
            raw,
        })
    }

    pub fn fields(&self) -> Vec<(&'static str, Value)> {
        vec![
            ("schema_version", Value::Int(1.into())),
            ("repository", s(REPOSITORY)),
            ("version", s(self.version.as_str())),
            ("tag", s(format!("v{}", self.version))),
            ("commit", s(self.commit.as_str())),
            ("tag_object", s(self.tag_object.as_str())),
            ("tree", s(self.tree.as_str())),
        ]
    }

    fn files(&self) -> [(String, Vec<u8>); 2] {
        let json = kassiber_pyjson::dumps(
            &dict(self.fields()),
            &kassiber_pyjson::Options::new().indent(2),
        )
        .expect("fixed source fields");
        [
            (
                format!("kassiber-{}-source.json", self.version),
                format!("{json}\n").into_bytes(),
            ),
            (
                format!("kassiber-{}-tag.txt", self.version),
                self.raw.clone(),
            ),
        ]
    }

    pub fn stage(&self, dir: &Path) -> Result<()> {
        use std::io::Write;
        for (name, data) in self.files() {
            std::fs::File::create_new(dir.join(name))
                .and_then(|mut file| file.write_all(&data))
                .map_err(|_| invalid("Cannot create source assets in release directory"))?;
        }
        Ok(())
    }

    pub fn compare(&self, dir: &Path) -> Result<()> {
        for (name, data) in self.files() {
            if small_file(&dir.join(&name), MAX_TAG, "source asset")? != data {
                return Err(invalid(
                    "Source metadata or archived tag differs from the authorized Git objects",
                ));
            }
        }
        Ok(())
    }

    /// Check the exact manifest snapshot that will be signed or has just
    /// authenticated. Subset downloads must still check both provenance files.
    pub(crate) fn check(&self, dir: &Path, manifest: &[u8], signer: &str) -> Result<()> {
        if self.signer != signer {
            return Err(invalid(
                "The Git tag and manifest must have the same authorized signer",
            ));
        }
        let entries = manifest_entries(manifest, "release manifest", &self.version)?;
        let notes = format!("kassiber-{}-notes.md", self.version);
        let files = self.files();
        let names = PACKAGES
            .iter()
            .copied()
            .chain([notes.as_str(), &files[0].0, &files[1].0]);
        if entries.len() != PACKAGES.len() + 3
            || !names
                .into_iter()
                .all(|name| entries.iter().any(|(n, _)| n == name))
        {
            return Err(invalid("Release manifest must list exactly the supported packages, proof archive, notes, source and signed tag"));
        }
        self.compare(dir)?;
        for (name, bytes) in files {
            let hash = digest(&bytes);
            if !entries.contains(&(name, hash)) {
                return Err(invalid(
                    "Signed source digests do not match the approved Git objects",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn check_notes(&self, manifest: &[u8], reviewed: &str) -> Result<()> {
        let entries = manifest_entries(manifest, "release manifest", &self.version)?;
        let name = format!("kassiber-{}-notes.md", self.version);
        crate::signed::upgrade_notice(reviewed)?;
        let digest = digest(reviewed.as_bytes());
        if !entries.contains(&(name, digest)) {
            return Err(invalid(
                "Draft notes differ from the approved changelog and verification appendix",
            ));
        }
        Ok(())
    }

    pub fn verify(&self, dir: &Path, keys: &TrustedKeys) -> Result<()> {
        let name = crate::publish::manifest_name(&self.version)?;
        let manifest = small_file(&dir.join(&name), MAX_MANIFEST_BYTES, "manifest")?;
        let signature = small_file(
            &dir.join(format!("{name}.sig")),
            MAX_SIGNATURE_BYTES,
            "signature",
        )?;
        if !crate::verify::single_armor(&signature) {
            return Err(invalid("Expected one complete manifest signature"));
        }
        let signer = keys.verify(&manifest, &signature, &self.version)?;
        self.check(dir, &manifest, &signer)
    }
}
