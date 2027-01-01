//! Rebuilds the list of known blocks from the headers of a Bitcoin node:
//! `kassiber-proof blocks < headers > mainnet-blocks.bin`.
use kassiber_verify::{
    chain::{branch, double_sha, GROUP},
    proof::hex,
};

use crate::Result;

const GENESIS: &str = "6fe28c0ab6f1b372c1a6a246ae63f74f931e8365e15a089c68d6190000000000";

/// Whether `hash` shows the work its compact target `bits` asks for.
fn works(hash: &[u8; 32], bits: u32) -> bool {
    let (size, digits) = ((bits >> 24) as usize, bits & 0x00ff_ffff);
    if !(3..=32).contains(&size) || digits == 0 || digits > 0x007f_ffff {
        return false;
    }
    let mut target = [0u8; 32];
    target[size - 3..size].copy_from_slice(&digits.to_le_bytes()[..3]);
    hash.iter().rev().le(target.iter().rev())
}

/// Checks that `headers`, 80 bytes for each block from the first one on, are
/// one chain with its work, and returns the list. Compare the last block, the
/// second value, with a source you trust.
pub fn list(headers: &[u8]) -> Result<(Vec<u8>, String)> {
    let (mut hashes, mut parent) = (Vec::new(), [0u8; 32]);
    for (height, header) in headers.chunks(80).enumerate() {
        let hash = double_sha(header);
        let linked = header.len() == 80
            && header[4..36] == parent
            && (height > 0 || hex(&hash) == GENESIS)
            && works(
                &hash,
                u32::from_le_bytes([header[72], header[73], header[74], header[75]]),
            );
        if !linked {
            return Err(format!("block {height} does not follow the one before"));
        }
        hashes.push(hash);
        parent = hash;
    }
    let mut list = Vec::new();
    for group in hashes.as_chunks::<GROUP>().0 {
        list.extend(branch(group.to_vec(), 0)?.1);
    }
    parent.reverse();
    Ok((
        list,
        format!("{} blocks, the last is {}", hashes.len(), hex(&parent)),
    ))
}
