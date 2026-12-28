//! Regtest only. Confirm a payment and fresh signatures covering every input.
#![cfg_attr(feature = "guest", no_std)]
extern crate alloc;

use alloc::vec::Vec;
use jolt::UntrustedAdvice;
use jolt_inlines_secp256k1::{ecdsa_verify, Secp256k1Fr, Secp256k1Point, UnwrapOrSpoilProof};
use jolt_inlines_sha2::Sha256;
use ripemd::Ripemd160;
use sha2::Digest;

#[path = "../../bytes.rs"]
mod bytes;
#[allow(dead_code)]
#[path = "../../chain.rs"]
mod chain;
use bytes::Bytes;
use chain::{Chain, Reader, Tx};

fn limbs(bytes: &[u8]) -> [u64; 4] {
    core::array::from_fn(|i| u64::from_be_bytes(bytes[24 - 8 * i..32 - 8 * i].try_into().unwrap()))
}

fn check_signature(script: &[u8], z: &Secp256k1Fr, input: &mut Reader<'_>) {
    let x = input.hash();
    let y = input.hash();
    let (a, b) = (limbs(&x), limbs(&y));
    let key = Secp256k1Point::from_u64_arr(&[a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]])
        .unwrap_or_spoil_proof();
    assert!(!key.is_infinity());
    let mut compressed = [0u8; 33];
    compressed[0] = 2 + (y[31] & 1);
    compressed[1..].copy_from_slice(&x);
    let hash: [u8; 20] = Ripemd160::digest(Sha256::digest(&compressed)).into();
    assert!(matches!(script, [0, 20, h @ ..] if h == hash));
    let scalar = |v: &[u8]| Secp256k1Fr::from_u64_arr(&limbs(v)).unwrap_or_spoil_proof();
    let r = scalar(input.take(32));
    let s = scalar(input.take(32));
    ecdsa_verify(z.clone(), r, s, key).unwrap_or_spoil_proof();
}

// Derive the required keys from the confirmed transaction. A holder cannot
// choose a subset. Two inputs can spend different outputs of the same parent,
// and the same script can occur across several parents.
fn check_inputs<'a>(paid: &Tx<'a>, digest: &[u8; 32], input: &mut Reader<'a>) {
    assert!((1..=4).contains(&paid.outpoints.len()));
    let count = usize::from(input.u8());
    let mut parents: Vec<Tx<'a>> = Vec::new();
    let mut scripts = Vec::new();
    for (i, &(id, index)) in paid.outpoints.iter().enumerate() {
        assert!(id != [0; 32] && !paid.outpoints[..i].contains(&(id, index)));
        let previous = match parents.iter().position(|tx| tx.id == id) {
            Some(p) => &parents[p],
            None => {
                assert!(parents.len() < count);
                let tx = Tx::read(input);
                assert!(tx.id == id);
                parents.push(tx);
                parents.last().unwrap()
            }
        };
        let (_, script) = previous.outputs[index as usize];
        if !scripts.contains(&script) {
            scripts.push(script);
        }
    }
    assert!(parents.len() == count && scripts.len() == usize::from(input.u8()));
    let z = Secp256k1Fr::from_u64_arr(&limbs(digest)).unwrap_or_spoil_proof();
    for script in scripts {
        check_signature(script, &z, input);
    }
}

#[jolt::provable(
    max_input_size = 4096,
    max_output_size = 4096,
    max_untrusted_advice_size = 32768,
    heap_size = 65536,
    stack_size = 32768,
    max_trace_length = 1048576
)]
fn payment(
    evidence: UntrustedAdvice<Bytes>,
    checkpoint: [u8; 32],
    destination: [u8; 20],
    minimum: u64,
    challenge_digest: [u8; 32],
) -> bool {
    assert!((1..=2_100_000_000_000_000).contains(&minimum));
    let mut input = Reader(&evidence.0);
    let paid = Tx::read(&mut input);
    assert!(paid.outputs.iter().any(|(sats, script)| {
        *sats >= minimum && matches!(*script, [0, 20, h @ ..] if h == destination)
    }));
    check_inputs(&paid, &challenge_digest, &mut input);

    // Only the listed branch is admissible. Construct its tag and depth here
    // so private bytes cannot select the work-only fallback in Tx::confirm.
    let position = input.u32();
    let depth = input.u8();
    assert!(position > 0 && (1..=20).contains(&depth));
    let mut path = position.to_le_bytes().to_vec();
    path.push(depth);
    path.extend(input.take(32 * usize::from(depth) + 80));
    path.push(0);
    path.extend(input.take(4));
    path.push(4);
    path.extend(input.take(4 * 32));
    assert!(input.0.is_empty());
    let mut proof = Reader(&path);
    paid.confirm(
        &Chain {
            checkpoint,
            target: [0; 32],
        },
        &mut proof,
    );
    assert!(proof.0.is_empty());
    true
}
