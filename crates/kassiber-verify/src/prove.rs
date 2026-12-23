//! Experimental single-party setup. Do not treat these keys as release-approved.
//! Only use proving parameters obtained independently of the untrusted report.
use super::kz174::{opening_tag, pdf_tag};
use super::*;
use base64::Engine;
use bellman::groth16::{create_random_proof, generate_random_parameters, Parameters};
use bls12_381::Bls12;
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

pub fn setup() -> Result<(Vec<u8>, Vec<u8>)> {
    let params = generate_random_parameters::<Bls12, _, _>(
        circuit::Sum {
            opening: None,
            total: None,
        },
        &mut OsRng,
    )
    .map_err(|_| "setup failed")?;
    let mut vk = Vec::new();
    params
        .vk
        .write(&mut vk)
        .map_err(|_| "cannot serialize key")?;
    let mut pk = Vec::new();
    params
        .write(&mut pk)
        .map_err(|_| "cannot serialize parameters")?;
    Ok((pk, vk))
}

pub fn create(
    mut parameters: &[u8],
    claim: &Claim,
    manifest: &[u8],
    gains: &[u64; ROWS],
    pdf: &[u8],
) -> Result<String> {
    if !pdf.starts_with(b"%PDF-") {
        return Err("expected PDF");
    }
    if gains.iter().try_fold(0u64, |sum, n| sum.checked_add(*n)) != Some(claim.total_cents) {
        return Err("gain rows do not reconcile");
    }
    let mut nonce = [0u8; 16];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| "randomness unavailable")?;
    let mut bytes = claim.header(&nonce, &pdf_tag(&nonce, pdf))?;
    let opening = circuit::opening(&bytes, &opening_tag(&nonce, manifest), gains);
    let params = Parameters::<Bls12>::read(&mut parameters, true)
        .map_err(|_| "invalid proving parameters")?;
    if !parameters.is_empty() {
        return Err("unexpected trailing data");
    }
    let proof = create_random_proof(
        circuit::Sum {
            opening: Some(opening),
            total: Some(claim.total_cents),
        },
        &params,
        &mut OsRng,
    )
    .map_err(|_| "cannot prove sum")?;
    bytes.extend(Sha256::digest(opening));
    proof
        .write(&mut bytes)
        .map_err(|_| "cannot serialize proof")?;
    let payload = format!("KZ174.{}", B64.encode(bytes));
    let mut key = Vec::new();
    params
        .vk
        .write(&mut key)
        .map_err(|_| "cannot serialize key")?;
    verify(&key, &payload)?;
    Ok(payload)
}
