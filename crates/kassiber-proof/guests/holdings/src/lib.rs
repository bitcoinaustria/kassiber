//! Synthetic BTC threshold experiment. Never included in the release program list.
#![cfg_attr(feature = "guest", no_std)]
extern crate alloc;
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
use chain::Reader;
type Hash = [u8; 32];
const MAX: u64 = 21_000_000 * 100_000_000;
fn limbs(bytes: &[u8]) -> [u64; 4] {
    core::array::from_fn(|i| u64::from_be_bytes(bytes[24 - 8 * i..32 - 8 * i].try_into().unwrap()))
}
#[jolt::provable(
    max_input_size = 4096,
    max_output_size = 4096,
    max_untrusted_advice_size = 262144,
    heap_size = 1048576,
    stack_size = 65536,
    max_trace_length = 2097152
)]
fn holdings(
    coins: UntrustedAdvice<Bytes>,
    root: Hash,
    minimum: u64,
    challenge_digest: Hash,
) -> bool {
    assert!((1..=MAX).contains(&minimum));
    let mut input = Reader(&coins.0);
    let count = input.u8();
    assert!((1..=4).contains(&count));
    let mut last = None;
    let mut sum = 0u64;
    for _ in 0..count {
        // Leaf = 0x00, wire txid, LE vout, LE sats, native SegWit P2WPKH script.
        // Test snapshot contains only mature outputs.
        let leaf: &[u8; 67] = input.take(67).try_into().unwrap();
        assert_eq!(leaf[0], 0);
        let id = &leaf[1..37];
        if let Some(prev) = last {
            assert!(prev < id);
        }
        last = Some(id);
        let sats = u64::from_le_bytes(leaf[37..45].try_into().unwrap());
        assert!(sats > 0 && sats <= MAX);
        sum = sum.checked_add(sats).unwrap();
        assert!(sum <= MAX);
        let mut node = Sha256::digest(leaf);
        let mut position = input.u32();
        for _ in 0..28 {
            let other = input.hash();
            let (left, right) = if position & 1 == 0 {
                (node, other)
            } else {
                (other, node)
            };
            let mut pair = [1u8; 65];
            pair[1..33].copy_from_slice(&left);
            pair[33..].copy_from_slice(&right);
            node = Sha256::digest(&pair);
            position >>= 1;
        }
        assert!(position == 0 && node == root);
        let x = input.hash();
        let y = input.hash();
        let (a, b) = (limbs(&x), limbs(&y));
        let key = Secp256k1Point::from_u64_arr(&[a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]])
            .unwrap_or_spoil_proof();
        assert!(!key.is_infinity());
        let mut pk = [0u8; 33];
        pk[0] = 2 + (y[31] & 1);
        pk[1..].copy_from_slice(&x);
        let pkh: [u8; 20] = Ripemd160::digest(Sha256::digest(&pk)).into();
        assert!(leaf[45..47] == [0, 20] && leaf[47..] == pkh);
        let scalar = |v: &[u8]| Secp256k1Fr::from_u64_arr(&limbs(v)).unwrap_or_spoil_proof();
        let r = scalar(input.take(32));
        let s = scalar(input.take(32));
        ecdsa_verify(scalar(&challenge_digest), r, s, key).unwrap_or_spoil_proof();
    }
    assert!(input.0.is_empty() && sum >= minimum);
    true
}
