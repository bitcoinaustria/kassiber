//! Who may sign a release: `packaging/release/signing-policy.json`.
//!
//! The policy lists every release signer, and one signature from any of them
//! makes a release genuine. Every build carries the reviewed file itself, so
//! the update check, `verify-download` and the release workflows trust the
//! same keys, and a new signer needs no code change. A retired signer keeps a
//! `last_version`: its signature counts up to that release and no further.
use std::cmp::Ordering;
use std::path::{Component, Path, PathBuf};

use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value;

use crate::publish::{resolve, user_path};
use crate::verify::{
    fingerprint, key_fields, normalize_fingerprint, parse_public_key, release_version, small_file,
    verify_signature, MAX_PUBLIC_KEY_BYTES, NAMESPACE, PRINCIPAL,
};
use crate::version::{compare, parse_version};
use crate::{splitlines, strip, Result};

const BUILT_IN_POLICY: &str = include_str!("../../../packaging/release/signing-policy.json");
const SCHEMA_VERSION: i64 = 3;
const MAX_POLICY_BYTES: u64 = 64 * 1024;

/// One release key and the releases its signature counts for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    /// Also the name of its `packaging/release/<name>.pub`.
    pub name: String,
    pub fingerprint: String,
    /// One OpenSSH public key line.
    pub public_key: Vec<u8>,
    /// The last release a retired key counts for; `None` while it is active.
    pub last_version: Option<String>,
}

impl Signer {
    fn covers(&self, version: &str) -> bool {
        let Some(last) = &self.last_version else {
            return true;
        };
        match (parse_version(version), parse_version(last)) {
            (Some(version), Some(last)) => compare(&version, &last) != Ordering::Greater,
            _ => false,
        }
    }

    fn require(&self, version: &str) -> Result<()> {
        if self.covers(version) {
            return Ok(());
        }
        Err(AppError::new(
            "release_signature_verification_failed",
            "Release manifest is signed by a retired Kassiber release key",
        )
        .with_hint("Do not install or run the release artifact.")
        .with_details(dict([
            ("signer_fingerprint", s(self.fingerprint.as_str())),
            (
                "last_version",
                s(self.last_version.as_deref().unwrap_or_default()),
            ),
            ("version", s(version)),
        ])))
    }
}

/// The keys a check trusts: the policy's signers, or the one key the user gave.
#[derive(Clone, Debug)]
pub struct TrustedKeys {
    signers: Vec<Signer>,
    pub built_in: bool,
}

impl TrustedKeys {
    /// The reviewed policy this build carries. A policy that does not parse
    /// trusts nobody; a test keeps the committed one valid.
    pub fn built_in() -> Self {
        let signers = parse_policy(BUILT_IN_POLICY.as_bytes())
            .map(|policy| policy.signers)
            .unwrap_or_default();
        Self {
            signers,
            built_in: true,
        }
    }

    /// `--public-key` and `--fingerprint`: exactly that key, for any version.
    pub fn given(public_key: Vec<u8>, fingerprint: &str) -> Self {
        Self {
            signers: vec![Signer {
                name: String::new(),
                fingerprint: fingerprint.to_owned(),
                public_key,
                last_version: None,
            }],
            built_in: false,
        }
    }

    /// The same policy authorizes tags and manifests. Their SSH namespaces
    /// are disjoint. A key removed for compromise is never eligible.
    pub(crate) fn verify_tag(
        &self,
        message: &[u8],
        signature: &[u8],
        version: &str,
    ) -> Result<String> {
        for signer in &self.signers {
            if let Ok(id) = crate::verify::verify_in_namespace(
                message,
                signature,
                &signer.public_key,
                &signer.fingerprint,
                "git",
            ) {
                signer.require(version)?;
                return Ok(id);
            }
        }
        Err(AppError::new(
            "release_tag_untrusted",
            "The Git tag has no signature from an authorized release key",
        ))
    }

    /// The fingerprint of the trusted key that signed `manifest` for `version`.
    pub fn verify(&self, manifest: &[u8], signature: &[u8], version: &str) -> Result<String> {
        let mut refusal = None;
        for signer in &self.signers {
            match verify_signature(manifest, signature, &signer.public_key, &signer.fingerprint) {
                Ok(fingerprint) => return signer.require(version).map(|()| fingerprint),
                Err(error) => {
                    refusal.get_or_insert(error);
                }
            }
        }
        let mut refusal = refusal.unwrap_or_else(|| policy_error("No release key is trusted"));
        // A given key keeps the refusal that names its one fingerprint.
        if self.signers.len() > 1 {
            let expected = self
                .signers
                .iter()
                .map(|signer| s(signer.fingerprint.as_str()))
                .collect();
            refusal =
                refusal.with_details(dict([("expected_fingerprints", Value::List(expected))]));
        }
        Err(refusal)
    }
}

/// The reviewed signing policy.
#[derive(Clone, Debug)]
pub struct Policy {
    pub enabled: bool,
    /// As written in the policy, or resolved once [`load_policy`] checked it.
    pub allowed_signers_path: String,
    pub signers: Vec<Signer>,
}

impl Policy {
    pub fn trusted(&self) -> TrustedKeys {
        TrustedKeys {
            signers: self.signers.clone(),
            built_in: false,
        }
    }

    /// The signer whose public key this is, if it may sign `version`.
    pub fn signer_for(&self, public_key: &[u8], version: &str) -> Result<&Signer> {
        let selected = fingerprint(&parse_public_key(public_key)?.1);
        let signer = self
            .signers
            .iter()
            .find(|signer| signer.fingerprint == selected)
            .ok_or_else(|| {
                AppError::new(
                    "release_fingerprint_mismatch",
                    "Release public key is not a signer in the signing policy",
                )
                .with_hint("Select a Kassiber release public key named in the signing policy.")
                .with_details(dict([("fingerprint", s(selected.as_str()))]))
            })?;
        signer.require(version)?;
        Ok(signer)
    }

    /// What `manifest policy` prints.
    pub fn pairs(&self) -> Vec<(&'static str, Value)> {
        let signers = self.signers.iter().map(|signer| {
            dict([
                ("name", s(signer.name.as_str())),
                ("fingerprint", s(signer.fingerprint.as_str())),
                (
                    "last_version",
                    signer.last_version.as_deref().map(s).unwrap_or(Value::Null),
                ),
            ])
        });
        vec![
            ("enabled", Value::Bool(self.enabled)),
            ("namespace", s(NAMESPACE)),
            ("principal", s(PRINCIPAL)),
            (
                "allowed_signers_path",
                s(self.allowed_signers_path.as_str()),
            ),
            ("signers", Value::List(signers.collect())),
        ]
    }
}

fn policy_error(message: impl Into<String>) -> AppError {
    AppError::new("invalid_release_signing_policy", message)
}

fn field<'a>(payload: &'a Value, key: &str) -> Option<&'a Value> {
    kassiber_envelope::get(payload, key)
}

fn text(payload: &Value, key: &str) -> Option<String> {
    match field(payload, key) {
        Some(Value::Str(text)) => text.as_str().filter(|t| !t.is_empty()).map(str::to_owned),
        _ => None,
    }
}

fn parse_signer(entry: &Value) -> Result<Signer> {
    // `last_version` is required, so a misspelled one cannot leave a retired key active.
    let last_version = match field(entry, "last_version") {
        Some(Value::Null) => Some(None),
        Some(Value::Str(_)) => text(entry, "last_version").map(Some),
        _ => None,
    };
    let (Some(name), Some(public_key), Some(pinned), Some(last_version)) = (
        text(entry, "name"),
        text(entry, "public_key"),
        text(entry, "fingerprint"),
        last_version,
    ) else {
        return Err(policy_error("Release signer fields are invalid"));
    };
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(policy_error(
            "Release signer names use only a-z, 0-9 and hyphens",
        ));
    }
    let pinned = normalize_fingerprint(&pinned)?;
    let (_, blob) = parse_public_key(public_key.as_bytes())?;
    if fingerprint(&blob) != pinned {
        return Err(policy_error(format!(
            "Release public key of {name} does not match its pinned fingerprint"
        ))
        .with_details(dict([("expected_fingerprint", s(pinned.as_str()))])));
    }
    Ok(Signer {
        name,
        fingerprint: pinned,
        public_key: public_key.into_bytes(),
        last_version: last_version
            .map(|version| release_version(&version))
            .transpose()?,
    })
}

fn parse_policy(raw: &[u8]) -> Result<Policy> {
    let payload = std::str::from_utf8(raw)
        .ok()
        .and_then(|text| kassiber_pytext::loads(text).ok())
        .ok_or_else(|| policy_error("Release signing policy is not valid JSON"))?;
    if !matches!(&payload, Value::Dict(_))
        || field(&payload, "schema_version") != Some(&Value::Int(SCHEMA_VERSION.into()))
    {
        return Err(policy_error(
            "Release signing policy has no supported schema",
        ));
    }
    let (Some(Value::Bool(enabled)), Some(allowed_signers_path), Some(Value::List(entries))) = (
        field(&payload, "enabled"),
        text(&payload, "allowed_signers_path"),
        field(&payload, "signers"),
    ) else {
        return Err(policy_error("Release signing policy fields are invalid"));
    };
    if field(&payload, "namespace") != Some(&s(NAMESPACE))
        || field(&payload, "principal") != Some(&s(PRINCIPAL))
    {
        return Err(policy_error(
            "Release signing policy must use the Kassiber release namespace and principal",
        )
        .with_details(dict([
            ("expected_namespace", s(NAMESPACE)),
            ("expected_principal", s(PRINCIPAL)),
        ])));
    }
    let signers = entries
        .iter()
        .map(parse_signer)
        .collect::<Result<Vec<_>>>()?;
    for (index, signer) in signers.iter().enumerate() {
        if signers[..index]
            .iter()
            .any(|other| other.name == signer.name || other.fingerprint == signer.fingerprint)
        {
            return Err(policy_error(format!(
                "Release signer {} is listed twice",
                signer.name
            )));
        }
    }
    if *enabled && !signers.iter().any(|signer| signer.last_version.is_none()) {
        return Err(policy_error(
            "Enabled release signing policy needs an active signer",
        ));
    }
    if !*enabled && !signers.is_empty() {
        return Err(policy_error(
            "Disabled release signing policy must not carry a signer",
        ));
    }
    Ok(Policy {
        enabled: *enabled,
        allowed_signers_path,
        signers,
    })
}

/// A repository-relative path that stays inside the repository.
fn policy_path(root: &Path, value: &str) -> Result<PathBuf> {
    let relative = Path::new(value);
    if relative
        .components()
        .any(|part| matches!(part, Component::Prefix(_) | Component::RootDir))
    {
        return Err(policy_error(
            "Release allowed_signers path must be repository-relative",
        ));
    }
    let resolved = resolve(&root.join(relative));
    if !resolved.starts_with(root) {
        return Err(policy_error(
            "Release allowed_signers path escapes the repository",
        ));
    }
    Ok(resolved)
}

/// The keys in `allowed_signers`: every entry names only the release principal
/// and namespace, with no other option.
fn allowed_keys(raw: &[u8]) -> Result<Vec<Vec<u8>>> {
    std::str::from_utf8(raw)
        .ok()
        .filter(|text| text.is_ascii())
        .ok_or_else(|| policy_error("Release allowed_signers file is not an OpenSSH text file"))
        .map(splitlines)?
        .into_iter()
        .map(strip)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let tokens: Vec<&str> = line
                .split(crate::is_space)
                .filter(|token| !token.is_empty())
                .collect();
            if tokens.len() < 4
                || tokens[0] != PRINCIPAL
                || tokens[1] != format!("namespaces=\"{NAMESPACE}\"")
            {
                return Err(policy_error(
                    "Release allowed_signers entry must name only the release principal and namespace",
                ));
            }
            key_fields(tokens[2], tokens[3]).ok_or_else(|| {
                policy_error("Release allowed_signers entry has no valid OpenSSH Ed25519 key")
            })
        })
        .collect()
}

/// Load the policy and require the files users take their keys from to agree
/// with it: `allowed_signers` lists exactly the active signers, in order, and
/// every signer, retired ones included, has its `<name>.pub` beside it.
pub fn load_policy(path: &Path, repository_root: &Path, require_enabled: bool) -> Result<Policy> {
    let mut policy = parse_policy(&small_file(
        path,
        MAX_POLICY_BYTES,
        "release signing policy",
    )?)?;
    let root = resolve(&user_path(&repository_root.to_string_lossy()));
    let allowed_path = policy_path(&root, &policy.allowed_signers_path)?;
    policy.allowed_signers_path = allowed_path.to_string_lossy().into_owned();
    if !policy.enabled {
        if require_enabled {
            return Err(AppError::new(
                "release_signing_not_enabled",
                "Signed release publication is not enabled",
            )
            .with_hint(
                "Publish the release key and enable the code-reviewed signing policy first.",
            ));
        }
        return Ok(policy);
    }
    let blob = |raw: &[u8]| parse_public_key(raw).map(|(_, blob)| blob);
    let mut active = Vec::new();
    for signer in &policy.signers {
        let key = blob(&signer.public_key)?;
        let file = small_file(
            &allowed_path.with_file_name(format!("{}.pub", signer.name)),
            MAX_PUBLIC_KEY_BYTES,
            "release public key",
        )?;
        if blob(&file)? != key {
            return Err(policy_error(format!(
                "Release public key file of {} does not match the signing policy",
                signer.name
            )));
        }
        if signer.last_version.is_none() {
            active.push(key);
        }
    }
    let allowed = allowed_keys(&small_file(
        &allowed_path,
        MAX_POLICY_BYTES,
        "release allowed_signers file",
    )?)?;
    if allowed != active {
        return Err(policy_error(
            "Release allowed_signers must list exactly the active signers of the policy, in order",
        ));
    }
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::{authenticate, notes_status, render_block, SignedManifest};

    // Throwaway keys that both signed the same 9.8.7-rc.1 manifest.
    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../kassiber/tests/black_box/release/", $name))
        };
    }
    const FIRST: &[u8] = fixture!("release.pub");
    const SECOND: &[u8] = fixture!("other.pub");
    const VERSION: &str = "9.8.7-rc.1";

    fn signed(signature: &[u8]) -> SignedManifest {
        SignedManifest {
            name: format!("kassiber-{VERSION}-manifest.txt"),
            manifest: fixture!("kassiber-9.8.7-rc.1-manifest.txt").to_vec(),
            signature: signature.to_vec(),
        }
    }
    fn by_first() -> SignedManifest {
        signed(fixture!("kassiber-9.8.7-rc.1-manifest.txt.sig"))
    }
    fn by_second() -> SignedManifest {
        signed(fixture!("other.sig"))
    }

    fn print(key: &[u8]) -> String {
        fingerprint(&parse_public_key(key).unwrap().1)
    }

    /// One `signers` entry; `last` is JSON.
    fn entry(name: &str, key: &[u8], last: &str) -> String {
        let line = std::str::from_utf8(key).unwrap().trim();
        format!(
            r#"{{"name": "{name}", "public_key": "{line}", "fingerprint": "{}", "last_version": {last}}}"#,
            print(key)
        )
    }
    fn policy(enabled: bool, entries: &[String]) -> String {
        format!(
            r#"{{"schema_version": 3, "enabled": {enabled}, "namespace": "kassiber-release",
                "principal": "release@kassiber", "allowed_signers_path": "release/allowed_signers",
                "signers": [{}]}}"#,
            entries.join(", ")
        )
    }
    fn keys(entries: &[String]) -> TrustedKeys {
        parse_policy(policy(true, entries).as_bytes())
            .unwrap()
            .trusted()
    }
    fn refusal(text: &str) -> String {
        parse_policy(text.as_bytes()).unwrap_err().message
    }

    #[test]
    fn any_listed_signer_is_enough_and_a_stranger_is_not() {
        let both = keys(&[
            entry("first", FIRST, "null"),
            entry("second", SECOND, "null"),
        ]);
        for (release, key) in [(by_first(), FIRST), (by_second(), SECOND)] {
            assert_eq!(authenticate(&release, &both).unwrap().1, print(key));
            let notes = render_block(&release);
            assert_eq!(notes_status(&notes, VERSION, &both).0, "verified");
            // This build does not know the throwaway keys.
            let built_in = TrustedKeys::built_in();
            assert_eq!(notes_status(&notes, VERSION, &built_in).0, "invalid");
        }
        let error =
            authenticate(&by_second(), &keys(&[entry("first", FIRST, "null")])).unwrap_err();
        assert_eq!(error.code, "release_signature_verification_failed");
        let mut forged = by_second();
        forged.manifest[60] ^= 1;
        assert!(authenticate(&forged, &both).is_err());
    }

    #[test]
    fn a_retired_signer_counts_up_to_its_last_version() {
        for (last, verified) in [
            ("9.8.6", false),
            ("9.8.7-beta.9", false),
            ("9.8.7-rc.1", true),
            ("9.8.7", true),
        ] {
            let text = policy(
                true,
                &[
                    entry("first", FIRST, "null"),
                    entry("second", SECOND, &format!("\"{last}\"")),
                ],
            );
            let policy = parse_policy(text.as_bytes()).unwrap();
            let result = authenticate(&by_second(), &policy.trusted());
            assert_eq!(result.is_ok(), verified, "{last}");
            if let Err(error) = result {
                assert_eq!(error.code, "release_signature_verification_failed");
                assert!(error.message.contains("retired"));
            }
            // The release tool does not let it sign a later release either.
            assert_eq!(policy.signer_for(SECOND, VERSION).is_ok(), verified);
            assert!(authenticate(&by_first(), &policy.trusted()).is_ok());
        }
    }

    #[test]
    fn signing_needs_a_key_of_the_policy() {
        let text = policy(true, &[entry("first", FIRST, "null")]);
        let policy = parse_policy(text.as_bytes()).unwrap();
        assert_eq!(policy.signer_for(FIRST, VERSION).unwrap().name, "first");
        let error = policy.signer_for(SECOND, VERSION).unwrap_err();
        assert_eq!(error.code, "release_fingerprint_mismatch");
    }

    #[test]
    fn a_malformed_policy_is_refused() {
        let first = entry("first", FIRST, "null");
        let good = policy(true, std::slice::from_ref(&first));
        assert!(parse_policy(good.as_bytes()).is_ok());
        assert!(refusal("{").contains("not valid JSON"));
        assert!(refusal(&good.replace(": 3,", ": 2,")).contains("schema"));
        assert!(refusal(&good.replace("release@kassiber", "x@y")).contains("principal"));
        // A misspelled retirement must not leave the key active.
        assert!(refusal(&good.replace("last_version", "last_versoin")).contains("fields"));
        assert!(refusal(&good.replace("first", "../first")).contains("names"));
        assert!(refusal(&good.replace(&print(FIRST), &print(SECOND))).contains("does not match"));
        assert!(refusal(&policy(
            true,
            &[first.clone(), entry("again", FIRST, "null")]
        ))
        .contains("twice"));
        assert!(refusal(&policy(true, &[])).contains("active signer"));
        assert!(
            refusal(&policy(true, &[entry("first", FIRST, "\"1.0.0\"")])).contains("active signer")
        );
        assert!(refusal(&policy(false, &[first])).contains("must not carry"));
    }

    #[test]
    fn the_published_key_files_must_agree_with_the_policy() {
        let root = std::env::temp_dir().join(format!("kassiber-signers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("release")).unwrap();
        let write = |name: &str, content: &[u8]| std::fs::write(root.join(name), content).unwrap();
        let line = |key: &[u8]| {
            format!(
                "release@kassiber namespaces=\"kassiber-release\" {}",
                std::str::from_utf8(key).unwrap()
            )
        };
        let load = |require| load_policy(&root.join("policy.json"), &root, require);
        let refused = || load(true).unwrap_err().message;
        let two = policy(
            true,
            &[
                entry("first", FIRST, "null"),
                entry("second", SECOND, "null"),
            ],
        );
        write("policy.json", two.as_bytes());
        write("release/first.pub", FIRST);
        write("release/second.pub", SECOND);
        write(
            "release/allowed_signers",
            format!("# both\n{}{}", line(FIRST), line(SECOND)).as_bytes(),
        );
        assert_eq!(load(true).unwrap().signers.len(), 2);
        // A signer the policy does not know, or one missing from the file.
        write("release/allowed_signers", line(FIRST).as_bytes());
        assert!(refused().contains("exactly the active signers"));
        // Retiring the second key takes it out of the file but keeps its .pub.
        write(
            "policy.json",
            two.replacen("null}]", "\"1.0.0\"}]", 1).as_bytes(),
        );
        assert_eq!(load(true).unwrap().signers.len(), 2);
        write("release/second.pub", FIRST);
        assert!(refused().contains("of second does not match"));
        write("release/second.pub", SECOND);
        // No option may widen or narrow an entry.
        write(
            "release/allowed_signers",
            line(FIRST)
                .replace("namespaces=", "cert-authority,namespaces=")
                .as_bytes(),
        );
        assert!(refused().contains("only the release principal"));
        for (path, message) in [("../x", "escapes"), ("/etc/x", "repository-relative")] {
            write(
                "policy.json",
                two.replace("release/allowed_signers", path).as_bytes(),
            );
            assert!(refused().contains(message), "{path}");
        }
        write("policy.json", policy(false, &[]).as_bytes());
        assert!(!load(false).unwrap().enabled);
        assert_eq!(load(true).unwrap_err().code, "release_signing_not_enabled");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The committed policy, key files and `allowed_signers` agree, and it is
    /// the policy this build carries.
    #[test]
    fn the_built_in_policy_is_the_reviewed_one() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reviewed = load_policy(
            &root.join("packaging/release/signing-policy.json"),
            &root,
            true,
        )
        .unwrap();
        assert_eq!(TrustedKeys::built_in().signers, reviewed.signers);
    }
}
