//! Which side of the August 2026 BIP110 split a server is on.
//!
//! Nodes enforcing BIP110 rejected Bitcoin's block 961632 and continued from
//! their own. That chain (which later changed its proof of work) keeps
//! Bitcoin's genesis block, network name and address formats, so neither
//! `getblockchaininfo` nor the genesis check in [`crate::genesis`] tells the
//! two apart. Only the block at the split height does. History below it is the
//! same on both sides, so a server that has not reached it needs no check.
use super::*;

/// The first block on which the two chains differ.
pub const HEIGHT: u32 = 961_632;

/// Bitcoin's block at [`HEIGHT`], an ancestor of Bitcoin Core 32.1's
/// `assumevalid` block (966143).
const BITCOIN: &str = "00000000000000000000d1e01392faa65ceeaed307f0a3159144b84146ff24ba";

/// Whether `chain`/`network` is Bitcoin mainnet, the only network that split.
pub fn applies(chain: &str, network: &str) -> bool {
    chain == "bitcoin" && network == "main"
}

/// Whether a server at `tip` has a block at [`HEIGHT`] to compare.
pub fn reached(tip: u64) -> bool {
    tip >= u64::from(HEIGHT)
}

/// Refuse a server whose block at [`HEIGHT`] is not Bitcoin's.
pub fn verify(hash: Option<&str>) -> Result<()> {
    let hash = hash.and_then(genesis::normalized).ok_or_else(|| {
        AppError::new(
            "protocol_error",
            format!("The server returned an invalid block at height {HEIGHT}"),
        )
        .retryable(true)
    })?;
    if hash == BITCOIN {
        return Ok(());
    }
    Err(AppError::new(
        "backend_chain_split",
        format!("The server does not follow Bitcoin: its chain split off at block {HEIGHT}"),
    )
    .with_hint("Use a node or server that follows Bitcoin, for example one running Bitcoin Core. Some Bitcoin Knots releases follow the other chain.")
    .with_details(details(serde_json::json!({"height": HEIGHT, "block_hash": hash}))))
}

/// [`verify`] for the reply to Bitcoin Core's `getblockhash` at [`HEIGHT`]. A
/// node still below that height refuses it with -8 (block height out of range).
pub fn verify_core(reply: Result<Value>) -> Result<()> {
    match reply {
        Ok(hash) => verify(hash.as_str()),
        Err(error) if rpc_code(&error) == Some(-8) => Ok(()),
        Err(error) => Err(error),
    }
}

fn rpc_code(error: &AppError) -> Option<i64> {
    match kassiber_envelope::get(error.details.as_ref()?, "rpc_error_code")? {
        kassiber_pyjson::Value::Int(code) => i64::try_from(code.clone()).ok(),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// Bitcoin's header at [`HEIGHT`].
    pub(crate) const HEADER: &str = "006000208ace279314a28a2fbb9ed7260491672a4417c99d7f80000000000000000000003a968ebb07519923e332239f96bbf8e378514d4d577ba2f0ba6826d514f3c3311b85776a3d3502177afdc495";
    /// The other chain's block at [`HEIGHT`], as Bitcoin Knots pins it.
    pub(crate) const OTHER: &str =
        "0000000000000000000169eb6f811ddbd0daf343af7b62180cdb13e7c78dbc16";

    #[test]
    fn only_bitcoins_block_at_the_split_height_passes() {
        assert_eq!(
            genesis::bitcoin_header_hash(HEADER).as_deref(),
            Some(BITCOIN)
        );
        verify(Some(BITCOIN)).unwrap();
        verify(Some(&BITCOIN.to_uppercase())).unwrap();
        let error = verify(Some(OTHER)).unwrap_err();
        assert_eq!(error.code, "backend_chain_split");
        assert!(!error.retryable);
        for unreadable in [None, Some(""), Some("00")] {
            assert_eq!(verify(unreadable).unwrap_err().code, "protocol_error");
        }
    }

    #[test]
    fn a_core_node_below_the_split_passes_and_other_errors_do_not() {
        let failed = |code: i64| {
            Err(app("getblockhash failed").with_details(details(json!({"rpc_error_code": code}))))
        };
        verify_core(failed(-8)).unwrap();
        verify_core(Ok(json!(BITCOIN))).unwrap();
        assert!(verify_core(failed(-28)).is_err());
        assert!(verify_core(Err(app("connection reset"))).is_err());
        assert_eq!(
            verify_core(Ok(json!(OTHER))).unwrap_err().code,
            "backend_chain_split"
        );
    }

    #[test]
    fn only_mainnet_at_or_above_the_split_is_checked() {
        assert!(applies("bitcoin", "main"));
        for (chain, network) in [
            ("bitcoin", "test"),
            ("bitcoin", "regtest"),
            ("liquid", "main"),
        ] {
            assert!(!applies(chain, network));
        }
        assert!(!reached(u64::from(HEIGHT) - 1));
        assert!(reached(u64::from(HEIGHT)));
    }
}
