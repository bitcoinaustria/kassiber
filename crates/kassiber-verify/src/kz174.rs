//! KZ 174 arithmetic proofs. Supply an independently trusted, circuit-specific
//! verification key.
use super::{circuit, payload, Result, B64, ROWS};
use base64::Engine;
use bellman::groth16::{prepare_verifying_key, verify_proof, Proof, VerifyingKey};
use bls12_381::Bls12;
use sha2::{Digest, Sha256};

const MAGIC: &[u8] = b"KZ174/1/";
const MAX_VERSION: usize = 48;
const PROOF_BYTES: usize = 192;

/// Public output, in euro cents. Even a match with authenticated release
/// metadata cannot establish which program the prover actually ran.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Claim {
    pub year: u16,
    pub total_cents: u64,
    pub version: String,
    pub revision: String,
}

impl Claim {
    fn validate(&self) -> Result<()> {
        if !(2022..=9999).contains(&self.year)
            || self.version.is_empty()
            || self.version.len() > MAX_VERSION
            || !self.version.as_bytes()[0].is_ascii_digit()
            || !self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            || self.revision.len() != 7
            || !self.revision.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("unsupported period or build label");
        }
        Ok(())
    }

    pub(crate) fn header(&self, nonce: &[u8; 16], pdf_hash: &[u8; 32]) -> Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = MAGIC.to_vec();
        bytes.extend(self.year.to_be_bytes());
        bytes.extend(self.total_cents.to_be_bytes());
        bytes.extend(nonce);
        bytes.extend(pdf_hash);
        bytes.extend(self.revision.as_bytes());
        bytes.extend(self.version.as_bytes());
        Ok(bytes)
    }
}

/// A verified sum only. Opening it against a local report also checks the
/// exact ordered values and context, without sharing those with the scanner.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub struct Verified {
    claim: Claim,
    nonce: [u8; 16],
    pdf_hash: [u8; 32],
    commitment: [u8; 32],
}

impl Verified {
    pub fn claim(&self) -> &Claim {
        &self.claim
    }

    pub fn matches(&self, claim: &Claim, manifest: &[u8], gains: &[u64; ROWS]) -> bool {
        if claim != &self.claim {
            return false;
        }
        let Ok(header) = claim.header(&self.nonce, &self.pdf_hash) else {
            return false;
        };
        let witness = circuit::opening(&header, &opening_tag(&self.nonce, manifest), gains);
        self.commitment == <[u8; 32]>::from(Sha256::digest(witness))
    }
}

// Detached QR only. This binds the chosen bytes, without interpreting the PDF.
pub(crate) fn pdf_tag(nonce: &[u8; 16], pdf: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"KZ174/1/pdf")
        .chain_update(nonce)
        .chain_update(pdf)
        .finalize()
        .into()
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
impl Verified {
    pub fn matches_pdf(&self, pdf: &[u8]) -> bool {
        pdf.starts_with(b"%PDF-") && self.pdf_hash == pdf_tag(&self.nonce, pdf)
    }

    #[cfg(feature = "web")]
    pub fn fields(&self) -> String {
        let c = self.claim();
        format!(
            "{}|{}.{:02}|{}|{}",
            c.year,
            c.total_cents / 100,
            c.total_cents % 100,
            c.version,
            c.revision
        )
    }
}

// The private manifest includes the member hashes. A new public nonce per
// proof randomizes the commitment. Someone who already has a candidate
// bundle can check for a match. Never treat this as recipient anonymity.
pub(crate) fn opening_tag(nonce: &[u8; 16], manifest: &[u8]) -> [u8; 16] {
    let digest = Sha256::new()
        .chain_update(b"KZ174/1/manifest")
        .chain_update(nonce)
        .chain_update(manifest)
        .finalize();
    digest[..16].try_into().unwrap()
}

/// Verify one complete QR payload under a locally selected trusted key.
/// Neither a key nor a link to a key is accepted from the code.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn verify(trusted_key: &[u8], text: &str) -> Result<Verified> {
    let invalid = "invalid KZ 174 payload";
    let payload = payload(text)?;
    let bytes = B64
        .decode(payload.strip_prefix("KZ174.").ok_or(invalid)?)
        .map_err(|_| invalid)?;
    let len = bytes.len().checked_sub(32 + PROOF_BYTES).ok_or(invalid)?;
    let (header, tail) = bytes.split_at(len);
    let h = header.strip_prefix(MAGIC).ok_or(invalid)?;
    if h.len() <= 65 {
        return Err(invalid);
    }
    let claim = Claim {
        year: u16::from_be_bytes(h[..2].try_into().unwrap()),
        total_cents: u64::from_be_bytes(h[2..10].try_into().unwrap()),
        revision: std::str::from_utf8(&h[58..65]).map_err(|_| invalid)?.into(),
        version: std::str::from_utf8(&h[65..]).map_err(|_| invalid)?.into(),
    };
    claim.validate()?;
    let nonce = h[10..26].try_into().unwrap();
    let pdf_hash = h[26..58].try_into().unwrap();
    let (digest, seal) = tail.split_at(32);
    let inputs = circuit::inputs(header, claim.total_cents, digest);
    let mut key = trusted_key;
    let vk = VerifyingKey::<Bls12>::read(&mut key).map_err(|_| "invalid verification key")?;
    if !key.is_empty() || vk.ic.len() != inputs.len() + 1 {
        return Err("unexpected verification key");
    }
    let proof = Proof::read(seal).map_err(|_| invalid)?;
    verify_proof(&prepare_verifying_key(&vk), &proof, &inputs)
        .map_err(|_| "proof does not match this key and statement")?;
    Ok(Verified {
        claim,
        nonce,
        pdf_hash,
        commitment: digest.try_into().unwrap(),
    })
}

#[cfg(feature = "scan")]
pub fn scan(key: &[u8], width: usize, height: usize, pixels: &[u8]) -> Result<Verified> {
    verify(key, &super::decode_qr(width, height, pixels)?)
}
