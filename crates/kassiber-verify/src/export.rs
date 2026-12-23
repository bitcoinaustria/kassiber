//! Unsigned, salted file comparisons. A match never authenticates the
//! producer, claims, readiness, or calculations. No country or format gate.
use super::{payload, Result, B64};
use base64::Engine;
#[cfg(all(feature = "guest", target_os = "zkvm"))]
use risc0_zkvm::sha::rust_crypto::{Digest, Sha256};
#[cfg(not(all(feature = "guest", target_os = "zkvm")))]
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PREFIX: &str = "KFILE1.";
const DOMAIN: &[u8] = b"Kassiber/file-check/1\0";
const MAX_FILES: usize = 100_000;

/// The header has a mode byte, a public 16-byte nonce and optional public
/// labels. No automatic extraction of names, book IDs or financial data.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub struct ExportCheck {
    header: Vec<u8>,
    expected: Option<[u8; 32]>,
    current: Sha256,
    pending: bool,
    members: BTreeMap<String, [u8; 32]>,
}

fn validate(labels: &str) -> Result<()> {
    let invalid = "invalid public export labels";
    let mut parts = labels.split('|');
    let country = parts.next().ok_or(invalid)?;
    let kind = parts.next().ok_or(invalid)?;
    let version = parts.next().ok_or(invalid)?;
    let commit = parts.next().ok_or(invalid)?;
    if parts.next().is_some()
        || !(matches!(country, "" | "generic" | "none")
            || country.len() == 2 && country.bytes().all(|b| b.is_ascii_lowercase()))
        || kind.len() > 64
        || !kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
        || (!version.is_empty()
            && (!version.as_bytes()[0].is_ascii_digit()
                || version.len() > 48
                || !version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))))
        || (!commit.is_empty()
            && (version.is_empty()
                || commit.len() != 7
                || !commit.bytes().all(|b| b.is_ascii_hexdigit())))
    {
        return Err(invalid);
    }
    Ok(())
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
impl ExportCheck {
    /// Supply fresh OS randomness for each new QR. Labels are public,
    /// self-reported country|kind|version|commit. Use "|||" for none.
    pub fn create(folder: bool, nonce: &[u8], labels: &str) -> Result<ExportCheck> {
        validate(labels)?;
        if nonce.len() != 16 {
            return Err("expected 16 random bytes");
        }
        let mut header = vec![u8::from(folder)];
        header.extend(nonce);
        header.extend(labels.as_bytes());
        Ok(Self {
            header,
            expected: None,
            current: Sha256::new(),
            pending: false,
            members: BTreeMap::new(),
        })
    }

    /// Parse only. No match until finish succeeds against independent bytes.
    pub fn parse(text: &str) -> Result<ExportCheck> {
        let invalid = "invalid file check";
        let bytes = B64
            .decode(payload(text)?.strip_prefix(PREFIX).ok_or(invalid)?)
            .map_err(|_| invalid)?;
        if bytes.len() < 17 + 3 + 32 || bytes[0] > 1 {
            return Err(invalid);
        }
        let (header, digest) = bytes.split_at(bytes.len() - 32);
        let mut check = Self::create(
            header[0] == 1,
            &header[1..17],
            std::str::from_utf8(&header[17..]).map_err(|_| invalid)?,
        )?;
        check.expected = Some(digest.try_into().map_err(|_| invalid)?);
        Ok(check)
    }
    pub fn folder(&self) -> bool {
        self.header[0] == 1
    }
    pub fn labels(&self) -> String {
        String::from_utf8(self.header[17..].to_vec()).expect("validated ASCII")
    }

    /// Stream one file at a time, then call end_file even for an empty file.
    pub fn update(&mut self, chunk: &[u8]) {
        self.current.update(chunk);
        self.pending = true;
    }
    pub fn end_file(&mut self, path: &str) -> Result<()> {
        if self.members.len() >= MAX_FILES
            || path.len() > 4096
            || self.members.contains_key(path)
            || if self.folder() {
                path.contains(['\\', '\0']) || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            } else {
                !path.is_empty()
            }
        {
            return Err("invalid or duplicate relative file path, or too many files");
        }
        self.members.insert(
            path.into(),
            std::mem::take(&mut self.current).finalize().into(),
        );
        self.pending = false;
        Ok(())
    }

    /// Return the canonical offline payload. A mismatched parsed code fails.
    pub fn finish(self) -> Result<String> {
        if self.pending || self.members.is_empty() {
            return Err("incomplete export");
        }
        let mut hash = Sha256::new()
            .chain_update(DOMAIN)
            .chain_update((self.header.len() as u32).to_be_bytes())
            .chain_update(&self.header);
        for (path, digest) in self.members {
            hash.update((path.len() as u32).to_be_bytes());
            hash.update(path.as_bytes());
            hash.update(digest);
        }
        let digest: [u8; 32] = hash.finalize().into();
        if self.expected.is_some_and(|expected| expected != digest) {
            return Err("export mismatch");
        }
        let mut data = self.header;
        data.extend(digest);
        Ok(format!("{PREFIX}{}", B64.encode(data)))
    }
}

/// A square bitmap of dark modules. The caller adds the four-module margin.
#[cfg(feature = "qr")]
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn qr_modules(text: &str) -> Result<Vec<u8>> {
    let code = qr_code::QrCode::new(format!("{}{}", super::VERIFY_LINK, payload(text)?))
        .map_err(|_| "QR encoding failed")?;
    let width = code.width();
    Ok((0..width * width)
        .map(|i| u8::from(code[(i % width, i / width)] == qr_code::Color::Dark))
        .collect())
}
