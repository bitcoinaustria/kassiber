//! KPROOF1. The guest journal *is* the report. Never infer that a different
//! file, a GUI, a person's identity or the private inputs were authenticated.
use crate::Result;
use bincode::Options;
use risc0_zkvm::{Digest, InnerReceipt, Receipt, ReceiptClaim, SuccinctReceipt};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use ssh_key::{PublicKey, SshSig};

pub const MAGIC: &[u8] = b"KPROOF1\n";
pub const MAX_BYTES: usize = 1024 * 1024;
pub const LOCAL_IMAGE: &str = include_str!("ledger-image.txt");
// Keep existing unsigned exports readable after the exact-division optimization.
const FIRST_EXPORT_IMAGE: &str = "2b18c92cc8d8cbbd9ffdde04d37bfdd3d1e2c4e3fe357054162ca5828780a6cf";
// Original, calculation-only development image. It cannot issue export proofs.
const LEGACY_IMAGE: &str = "7ff1811ca8b184fcbe7ebf0bc02cff4f878bf3a739fbcecad1329fe432bfc53e";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILAm3bbSbPI3QCjLFDrMPP1vGhqt3O3BieWJhTGToVBy kassiber-release";
const INVALID: &str = "invalid calculation proof";
const UNSIGNED: &str = "unrecognized calculation program or invalid release signature";

/// The exact bytes published beside the other release assets. The asset name
/// supplies the commit. The existing signature covers its name and SHA-256.
pub fn program_record(id: Digest) -> String {
    format!("KLEDGER1\n{id}\n")
}

fn release(key: &str, id: Digest, manifest: &[u8], signature: &[u8]) -> Result<Value> {
    let signer = PublicKey::from_openssh(key).map_err(|_| UNSIGNED)?;
    let signature = SshSig::from_pem(signature).map_err(|_| UNSIGNED)?;
    signer
        .verify("kassiber-release", manifest, &signature)
        .map_err(|_| UNSIGNED)?;
    let mut lines = std::str::from_utf8(manifest).map_err(|_| UNSIGNED)?.lines();
    if lines.next() != Some("# Kassiber release manifest v1") {
        return Err(UNSIGNED);
    }
    let version = lines
        .next()
        .and_then(|v| v.strip_prefix("# Version: "))
        .ok_or(UNSIGNED)?;
    if version.is_empty()
        || version.len() > 80
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return Err(UNSIGNED);
    }
    let expected = format!("{:x}", Sha256::digest(program_record(id)));
    let mut commit = None;
    for line in lines {
        let (hash, name) = line.split_once("  ").ok_or(UNSIGNED)?;
        let Some(suffix) = name.strip_prefix("kassiber-ledger-v1-") else {
            continue;
        };
        let revision = suffix.strip_suffix(".txt").ok_or(UNSIGNED)?;
        if commit.is_some()
            || hash != expected
            || revision.len() != 40
            || !revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(UNSIGNED);
        }
        commit = Some(revision);
    }
    Ok(json!({"version":version,"commit":commit.ok_or(UNSIGNED)?,
        "key":signer.fingerprint(ssh_key::HashAlg::Sha256).to_string()}))
}

fn field<'a>(input: &mut &'a [u8], max: usize) -> Result<&'a [u8]> {
    let (length, rest) = input.split_at_checked(4).ok_or(INVALID)?;
    let size = u32::from_le_bytes(length.try_into().map_err(|_| INVALID)?) as usize;
    if size > max {
        return Err(INVALID);
    }
    let (part, rest) = rest.split_at_checked(size).ok_or(INVALID)?;
    *input = rest;
    Ok(part)
}

/// Verify only a succinct, unconditional, successful execution. No arbitrary
/// Receipt enum (fake, composite, assumptions) is decoded from the wire.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn verify_ledger(bytes: &[u8]) -> Result<String> {
    verify_with_key(bytes, KEY, false)
}

/// Check the receipt first, then compare its code against the actual files.
/// The receipt alone never determines whether a separate file matches.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn verify_export(bytes: &[u8]) -> Result<String> {
    verify_with_key(bytes, KEY, true)
}

fn verify_with_key(bytes: &[u8], key: &str, export: bool) -> Result<String> {
    if bytes.len() > MAX_BYTES {
        return Err(INVALID);
    }
    let mut rest = bytes.strip_prefix(MAGIC).ok_or(INVALID)?;
    let id = Digest::try_from(field(&mut rest, 32)?).map_err(|_| INVALID)?;
    let manifest = field(&mut rest, 64 * 1024)?;
    let signature = field(&mut rest, 4096)?;
    let release = if manifest.is_empty()
        && signature.is_empty()
        && (id.to_string() == LOCAL_IMAGE.trim()
            || id.to_string() == FIRST_EXPORT_IMAGE
            || (!export && id.to_string() == LEGACY_IMAGE))
    {
        Value::Null
    } else {
        release(key, id, manifest, signature)?
    };
    let journal = field(&mut rest, 256 * 1024)?;
    let proof: SuccinctReceipt<ReceiptClaim> = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(MAX_BYTES as u64)
        .reject_trailing_bytes()
        .deserialize(rest)
        .map_err(|_| INVALID)?;
    let receipt = Receipt::new(InnerReceipt::Succinct(proof), journal.to_vec());
    receipt.verify(id).map_err(|_| INVALID)?;
    let report: Value = serde_json::from_slice(journal).map_err(|_| INVALID)?;
    let calculation = |v: &Value| {
        v["format"] == "KLEDGER1" && v["summary"].as_array().is_some_and(|s| !s.is_empty())
    };
    if export {
        if report["format"] != "KEXPORT1"
            || report["files"].as_u64().is_none_or(|n| n == 0)
            || report["bytes"].as_u64().is_none()
            || report.get("calculation").is_some_and(|v| !calculation(v))
        {
            return Err(INVALID);
        }
        crate::export::ExportCheck::parse(report["code"].as_str().ok_or(INVALID)?)?;
    } else if !calculation(&report) {
        return Err(INVALID);
    }
    Ok(json!({"release":release,"image":id.to_string(),"report":report}).to_string())
}

/// Check an accompanying release before starting an expensive computation.
/// The final bundle repeats the signature and receipt checks independently.
pub fn verify_release(id: Digest, manifest: &[u8], signature: &[u8]) -> Result<()> {
    if manifest.len() > 64 * 1024 || signature.len() > 4096 {
        return Err(UNSIGNED);
    }
    release(KEY, id, manifest, signature).map(|_| ())
}

pub fn pack(receipt: &Receipt, id: Digest, manifest: &[u8], signature: &[u8]) -> Result<Vec<u8>> {
    let InnerReceipt::Succinct(proof) = &receipt.inner else {
        return Err(INVALID);
    };
    let mut out = MAGIC.to_vec();
    for field in [id.as_bytes(), manifest, signature, &receipt.journal.bytes] {
        if field.len() > MAX_BYTES {
            return Err(INVALID);
        }
        out.extend_from_slice(&(field.len() as u32).to_le_bytes());
        out.extend_from_slice(field);
    }
    bincode::serialize_into(&mut out, proof).map_err(|_| INVALID)?;
    let journal: Value = serde_json::from_slice(&receipt.journal.bytes).map_err(|_| INVALID)?;
    verify_with_key(&out, KEY, journal["format"] == "KEXPORT1")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssh_key::{private::Ed25519Keypair, HashAlg, LineEnding, PrivateKey};

    #[test]
    fn release_identity_and_program_are_both_required() {
        assert_eq!(
            KEY,
            include_str!("../../../packaging/release/kassiber-release.pub").trim()
        );
        let key = PrivateKey::from(Ed25519Keypair::from_seed(&[23; 32]));
        let public = key.public_key().to_openssh().unwrap();
        check_signed_receipt(
            &key,
            &public,
            include_bytes!("../testdata/ledger.kproof"),
            false,
        );
        check_signed_receipt(
            &key,
            &public,
            include_bytes!("../testdata/export.kproof"),
            true,
        );
    }

    fn check_signed_receipt(key: &PrivateKey, public: &str, sample: &[u8], export: bool) {
        let id = Digest::try_from(&sample[12..44]).unwrap();
        let hash = format!("{:x}", Sha256::digest(program_record(id)));
        let name = format!("kassiber-ledger-v1-{}.txt", "a".repeat(40));
        let manifest =
            format!("# Kassiber release manifest v1\n# Version: 2.4.0-alpha.7\n{hash}  {name}\n");
        let sign = |namespace, data: &str| {
            key.sign(namespace, HashAlg::Sha512, data.as_bytes())
                .unwrap()
                .to_pem(LineEnding::LF)
                .unwrap()
        };
        let sig = sign("kassiber-release", &manifest);
        let check =
            |key, id, raw: &str, sig: &str| release(key, id, raw.as_bytes(), sig.as_bytes());
        assert_eq!(
            check(public, id, &manifest, &sig).unwrap()["version"],
            "2.4.0-alpha.7"
        );
        let mut signed = sample[..44].to_vec();
        for part in [manifest.as_bytes(), sig.as_bytes()] {
            signed.extend_from_slice(&(part.len() as u32).to_le_bytes());
            signed.extend_from_slice(part);
        }
        signed.extend_from_slice(&sample[52..]);
        let result = verify_with_key(&signed, public, export).unwrap();
        let data: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(data["release"]["commit"], "a".repeat(40));
        assert_eq!(data["release"]["version"], "2.4.0-alpha.7");
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        assert_eq!(data["release"]["key"], fingerprint);
        #[cfg(feature = "qr")]
        if !export {
            crate::ledger_pdf::check_test_release(&signed, &result, &fingerprint);
        }
        assert!(
            verify_with_key(&signed, KEY, export).is_err(),
            "production must never accept the test signer"
        );
        assert!(check(KEY, id, &manifest, &sig).is_err());
        assert!(check(public, Digest::from_bytes([8; 32]), &manifest, &sig).is_err());
        assert!(check(public, id, &manifest.replace("2.4", "2.5"), &sig).is_err());
        assert!(check(public, id, &manifest, &sign("other", &manifest)).is_err());
        for text in [
            manifest.replace(&name, "kassiber-cli.tar.gz"),
            format!("{manifest}{hash}  {name}\n"),
        ] {
            assert!(check(public, id, &text, &sign("kassiber-release", &text)).is_err());
        }
    }
}
