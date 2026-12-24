//! Proves that one holder has the keys of confirmed coins and signed the
//! recipient's message with each. No key, signature, address or transaction
//! id becomes public. Whether the coins are still unspent stays open.
#![cfg_attr(feature = "guest", no_std)]
extern crate alloc;

use alloc::vec::Vec;

use jolt::UntrustedAdvice;
use jolt_inlines_secp256k1::{ecdsa_verify, Secp256k1Fr, Secp256k1Point, UnwrapOrSpoilProof};
use jolt_inlines_sha2::Sha256;
use ripemd::{Digest, Ripemd160};

#[path = "../../bytes.rs"]
mod bytes;
#[path = "../../chain.rs"]
mod chain;
use bytes::Bytes;
use chain::{Chain, Reader, Tx};

fn limbs(bytes: &[u8]) -> [u64; 4] {
    core::array::from_fn(|i| u64::from_be_bytes(bytes[24 - 8 * i..32 - 8 * i].try_into().unwrap()))
}

/// Spoils the proof unless `signature` (r, s) is valid on `digest` for `key`
/// (x, y). A digest above the curve order, one in 2^128, spoils it too.
fn check(key: &[u8], signature: &[u8], digest: &[u8; 32]) {
    let z = Secp256k1Fr::from_u64_arr(&limbs(digest)).unwrap_or_spoil_proof();
    let r = Secp256k1Fr::from_u64_arr(&limbs(&signature[..32])).unwrap_or_spoil_proof();
    let s = Secp256k1Fr::from_u64_arr(&limbs(&signature[32..])).unwrap_or_spoil_proof();
    let (x, y) = (limbs(&key[..32]), limbs(&key[32..]));
    let q = Secp256k1Point::from_u64_arr(&[x[0], x[1], x[2], x[3], y[0], y[1], y[2], y[3]])
        .unwrap_or_spoil_proof();
    ecdsa_verify(z, r, s, q).unwrap_or_spoil_proof();
}

fn hash160(data: &[u8]) -> [u8; 20] {
    Ripemd160::digest(Sha256::digest(data)).into()
}

/// Whether `script` pays to `key`: P2WPKH, that nested in P2SH, or P2PKH.
fn pays(script: &[u8], key: &[u8; 20]) -> bool {
    match script {
        [0x00, 0x14, hash @ ..] => hash == key,
        [0x76, 0xa9, 0x14, hash @ .., 0x88, 0xac] => hash == key,
        [0xa9, 0x14, hash @ .., 0x87] => {
            let mut redeem = [0u8; 22];
            redeem[1] = 0x14;
            redeem[2..].copy_from_slice(key);
            *hash == hash160(&redeem)
        }
        _ => false,
    }
}

/// `digest` is the hash of the recipient's message. Returns the coins' total
/// in satoshis.
#[jolt::provable(
    max_input_size = 4096,
    max_output_size = 4096,
    max_untrusted_advice_size = 262144,
    heap_size = 1048576,
    stack_size = 65536,
    max_trace_length = 67108864
)]
fn owned(
    coins: UntrustedAdvice<Bytes>,
    binding: [u8; 32],
    checkpoint: [u8; 32],
    target: [u8; 32],
    digest: [u8; 32],
) -> u64 {
    let _ = binding;
    let chain = Chain { checkpoint, target };
    let mut input = Reader(&coins.0);
    let count = input.u16();
    assert!(count > 0);
    let mut total = 0u64;
    let mut last: Vec<u8> = Vec::new();
    for _ in 0..count {
        let tx = Tx::read(&mut input);
        let _time = tx.confirm(&chain, &mut input);
        let vout = input.u32();
        // Strictly rising outpoints: no coin counts twice.
        let mut outpoint = tx.id.to_vec();
        outpoint.extend(vout.to_be_bytes());
        assert!(outpoint > last, "coins out of order");
        last = outpoint;

        let (sats, script) = tx.outputs[vout as usize];
        total = total.checked_add(sats).expect("total");
        let key = input.take(64);
        let mut compressed = [0u8; 33];
        compressed[0] = 2 + (key[63] & 1);
        compressed[1..].copy_from_slice(&key[..32]);
        assert!(pays(script, &hash160(&compressed)), "not the holder's coin");
        check(key, input.take(64), &digest);
    }
    assert!(input.0.is_empty());
    total
}
