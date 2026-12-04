//! Consensus genesis block hashes (Bitcoin Core v31 and Elements), keyed by the
//! network names Kassiber stores. A server's genesis block names the chain it
//! follows: testnet3 and testnet4, or mainnet and a signet, share address
//! formats but never a genesis block.
use sha2::{Digest, Sha256};

const KNOWN: &[(&str, &str, &str, &str)] = &[
    (
        "bitcoin",
        "main",
        "Bitcoin mainnet",
        "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f",
    ),
    (
        "bitcoin",
        "test",
        "Bitcoin testnet3",
        "000000000933ea01ad0ee984209779baaec3ced90fa3f408719526f8d77f4943",
    ),
    (
        "bitcoin",
        "testnet4",
        "Bitcoin testnet4",
        "00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043",
    ),
    (
        "bitcoin",
        "signet",
        "Bitcoin signet",
        "00000008819873e925422c1ff0f99f7cc9bbb232af63a077a480a3633bee1ef6",
    ),
    (
        "bitcoin",
        "regtest",
        "Bitcoin regtest",
        "0f9188f13cb7b2c71f2a335e3a4fc328bf5beb436012afca590b1a11466e2206",
    ),
    (
        "liquid",
        "liquidv1",
        "Liquid",
        "1466275836220db2944ca059a3a10ef6fd2ea684b0688d2c379296888a206003",
    ),
];

/// The genesis block hash of `chain`/`network`. Liquid mainnet answers to
/// both `liquidv1` and `main`.
pub fn hash(chain: &str, network: &str) -> Option<&'static str> {
    let network = match (chain, network) {
        ("liquid", "main") => "liquidv1",
        _ => network,
    };
    KNOWN
        .iter()
        .find(|(c, n, _, _)| *c == chain && *n == network)
        .map(|(_, _, _, hash)| *hash)
}

/// A readable name for the chain a genesis hash belongs to.
pub fn label(hash: &str) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|(_, _, _, known)| known.eq_ignore_ascii_case(hash))
        .map(|(_, _, label, _)| *label)
}

/// The block hash (display byte order) of a hex-encoded 80-byte Bitcoin header.
pub fn bitcoin_header_hash(header: &str) -> Option<String> {
    let header = header.trim();
    if header.len() != 160 || !header.is_ascii() {
        return None;
    }
    let raw = (0..80)
        .map(|i| u8::from_str_radix(&header[i * 2..i * 2 + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    let digest = Sha256::digest(Sha256::digest(&raw));
    Some(digest.iter().rev().map(|b| format!("{b:02x}")).collect())
}

/// A 64-digit hex hash, lowercased.
pub fn normalized(hash: &str) -> Option<String> {
    let hash = hash.trim();
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mainnet genesis header hashes to the mainnet genesis hash.
    #[test]
    fn mainnet_genesis_header_hashes_to_its_block_hash() {
        let header = "0100000000000000000000000000000000000000000000000000000000000000\
                      000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa\
                      4b1e5e4a29ab5f49ffff001d1dac2b7c";
        assert_eq!(
            bitcoin_header_hash(header).as_deref(),
            hash("bitcoin", "main")
        );
        assert_eq!(bitcoin_header_hash("00"), None);
    }

    #[test]
    fn networks_and_labels() {
        assert_eq!(hash("liquid", "main"), hash("liquid", "liquidv1"));
        assert_eq!(hash("bitcoin", "liquidv1"), None);
        assert_eq!(hash("liquid", "liquidtestnet"), None);
        assert_eq!(
            label(&hash("bitcoin", "testnet4").unwrap().to_uppercase()),
            Some("Bitcoin testnet4")
        );
        assert_ne!(hash("bitcoin", "test"), hash("bitcoin", "testnet4"));
        assert_eq!(normalized(" AB ").as_deref(), None);
    }
}
