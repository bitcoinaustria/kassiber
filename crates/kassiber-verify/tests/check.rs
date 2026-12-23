#![cfg(feature = "kz174")]
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use kassiber_verify::{verify, Claim};
use sha2::{Digest, Sha256};

const EXAMPLE: &str = include_str!("data/example.txt");

fn key() -> Vec<u8> {
    STANDARD
        .decode(include_str!("data/test-key.txt").trim())
        .unwrap()
}

#[test]
fn experimental_vector() {
    let key = key();
    assert_eq!(
        format!("{:x}", Sha256::digest(&key)),
        "8023009fa5ff5b9dba6a52f7f77077fc5d97ba56a8eec42c427eaafdc34acc60"
    );
    let v = verify(&key, EXAMPLE.trim()).unwrap();
    assert_eq!(
        v.claim(),
        &Claim {
            year: 2025,
            total_cents: 110,
            version: "1.0.0-alpha.6".into(),
            revision: "2c9dafe".into()
        }
    );
    assert!(!v.matches_pdf(b"%PDF-1.7"));
    assert!(!v.matches(v.claim(), b"other", &[110, 0, 0, 0, 0, 0, 0, 0]));
}

#[test]
fn reject_edits_to_each_public_field_and_proof() {
    let bytes = URL_SAFE_NO_PAD
        .decode(EXAMPLE.trim().strip_prefix("KZ174.").unwrap())
        .unwrap();
    // Year, cents, nonce, PDF digest, revision, version, commitment and proof.
    for index in [9, 17, 18, 34, 66, 73, bytes.len() - 224, bytes.len() - 1] {
        let mut changed = bytes.clone();
        changed[index] ^= 1;
        let payload = format!("KZ174.{}", URL_SAFE_NO_PAD.encode(changed));
        assert!(
            verify(&key(), &payload).is_err(),
            "accepted edit at {index}"
        );
    }
}

#[test]
fn reject_invalid_key_and_framing() {
    let payload = EXAMPLE.trim();
    let mut vk = key();
    for invalid in [
        "",
        "KZ174.",
        &payload[..60],
        &"A".repeat(513),
        &format!("{payload}="),
    ] {
        assert!(verify(&vk, invalid).is_err());
    }
    vk.push(0);
    assert!(verify(&vk, payload).is_err());
    vk.pop();
    vk[0] ^= 1;
    assert!(verify(&vk, payload).is_err());
}
