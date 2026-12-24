//! CPU-only local execution. No default prover selection, dev receipts,
//! private request files, guest output logging or remote fallback.
#![forbid(unsafe_code)]
use kassiber_verify::Result;
use risc0_zkvm::Digest;

pub const INPUT_LIMIT: usize = 16 * 1024 * 1024;

pub fn program(user: &[u8]) -> Result<(Vec<u8>, Digest)> {
    let elf = risc0_binfmt::ProgramBinary::new(user, risc0_zkos_v1compat::V1COMPAT_ELF).encode();
    let id = risc0_binfmt::compute_image_id(&elf).map_err(|_| "invalid guest")?;
    Ok((elf, id))
}

#[cfg(feature = "cpu")]
mod cpu;
#[cfg(feature = "cpu")]
pub use cpu::{has_release, measure, pdf, prove, release_files, Files};

#[cfg(feature = "cpu")]
pub static EMBEDDED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ledger.elf"));
