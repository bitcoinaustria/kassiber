//! Makes and checks Kassiber Proofs on this computer. There is no remote
//! prover, no account and no network code.
#![forbid(unsafe_code)]

#[cfg(feature = "prove")]
pub mod blocks;
#[cfg(feature = "browser")]
pub mod browser;
pub mod program;
#[cfg(feature = "prove")]
pub mod prove;
#[cfg(feature = "prove")]
pub mod schedules;
pub mod verify;

/// The proof programs of this build, empty in one that can only check.
#[cfg(feature = "prove")]
pub const PROGRAMS: [(&str, &[u8]); 3] = [
    (
        "report",
        include_bytes!(concat!(env!("OUT_DIR"), "/report.elf")),
    ),
    (
        "funds",
        include_bytes!(concat!(env!("OUT_DIR"), "/funds.elf")),
    ),
    (
        "owned",
        include_bytes!(concat!(env!("OUT_DIR"), "/owned.elf")),
    ),
];

macro_rules! tables {
    ($($name:literal),* $(,)?) => {
        /// The public tables of proof version 1.
        pub const TABLES: &[(&str, &[u8])] =
            &[$(($name, include_bytes!(concat!("../schedules/v1/", $name)))),*];
    };
}
tables!(
    "jolt-fp128-zk-completion-aux2.aks",
    "jolt-fp128-zk-completion-z19.aks",
    "jolt-fp128-zk-completion-z20.aks",
    "jolt-fp128-zk-dense-bounded.aks",
    "jolt-fp128-zk-dense-full.aks",
    "jolt-fp128-zk-mode.akzm",
    "jolt-fp128-zk-onehot-k16.aks",
    "jolt-fp128-zk-onehot-k256.aks",
    "jolt-fp128-zk-setup-prefixes.akp",
);

/// The work a block above the known list must show: half of what the last
/// listed block needed. In wire order, like every hash here.
#[cfg(feature = "prove")]
const WORK: &str = "0000000000000000000000000000000000000000122e04000000000000000000";

/// The text a release signs: which programs and which blocks its proofs use.
/// A program is named by the SHA-256 of its file.
#[cfg(feature = "prove")]
pub fn describe() -> Result<String> {
    use kassiber_verify::chain::{branch, nodes, GROUP, MAINNET};
    use sha2::{Digest, Sha256};
    let mut text = "KASSIBER PROOF 1\n".to_string();
    for (name, elf) in PROGRAMS {
        text += &format!("{name} {:x}\n", Sha256::digest(elf));
    }
    let blocks = nodes(MAINNET);
    let count = blocks.len() * GROUP;
    let root = kassiber_verify::proof::hex(&branch(blocks, 0)?.1);
    Ok(text + &format!("mainnet {count} {root} {WORK}\n"))
}

/// Errors never quote private input.
pub type Result<T> = std::result::Result<T, String>;

#[cfg(feature = "prove")]
pub(crate) fn encode<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    bincode::serde::encode_to_vec(value, bincode::config::standard())
        .map_err(|error| error.to_string())
}

pub(crate) fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    // No length in the input can ask for more memory than this.
    let config = bincode::config::standard().with_limit::<{ 8 * 1024 * 1024 }>();
    match bincode::serde::decode_from_slice(bytes, config) {
        Ok((value, used)) if used == bytes.len() => Ok(value),
        _ => Err("damaged proof".into()),
    }
}
