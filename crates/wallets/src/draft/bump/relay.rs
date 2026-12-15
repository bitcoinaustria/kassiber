//! Used only inside the already confirmed send, on the same connection as
//! the genesis, anchor and submission calls. Never on review or PSBT export.
use super::*;
use bitcoin::Psbt;

pub(in crate::draft) fn script_hash(output: &TxOut) -> String {
    Sha256::digest(output.script_pubkey.as_bytes())
        .iter()
        .rev()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Return the count of inputs whose spendability is established via the
/// parent instead of the usual confirmed listunspent lookup. This is decided
/// from the reconstructed transaction and exact parent, never a request flag.
pub(in crate::draft) fn preflight(
    review: &Value,
    psbt: &Psbt,
    read: &mut impl FnMut(&str, Value) -> Result<Value>,
) -> Result<usize> {
    let Some(source) = review.get("fee_bump") else {
        return Ok(0);
    };
    let acceleration = &review["acceleration"];
    let txid = source["txid"].as_str().ok_or_else(stale)?;
    let raw = read("blockchain.transaction.get", json!([txid]))?;
    let parent: Transaction = bitcoin::consensus::encode::deserialize_hex(
        raw.as_str()
            .filter(|s| s.len() <= 800_000)
            .ok_or_else(stale)?,
    )
    .map_err(|_| stale())?;
    if parent.compute_txid().to_string() != txid
        || parent.compute_wtxid().to_string() != acceleration["parent_wtxid"]
        || parent.vsize() != acceleration["parent_vbytes"]
        || parent.input.is_empty()
    {
        return Err(stale());
    }
    let inputs = &psbt.unsigned_tx.input;
    let tracked = acceleration["tracked_vout"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok());
    let skip = match source["method"].as_str() {
        Some("rbf" | "cancel")
            if inputs.len()
                == parent.input.len() + usize::from(source.get("additional").is_some())
                && inputs
                    .iter()
                    .zip(&parent.input)
                    .all(|(new, old)| new.previous_output == old.previous_output) =>
        {
            parent.input.len()
        }
        Some("cpfp" | "spend")
            if inputs.len() == 1
                && tracked == Some(inputs[0].previous_output.vout)
                && inputs[0].previous_output.txid == parent.compute_txid() =>
        {
            1
        }
        _ => return Err(stale()),
    };
    let output = match tracked {
        Some(vout) => parent.output.get(vout as usize).ok_or_else(stale)?,
        None => psbt
            .inputs
            .first()
            .and_then(|i| i.witness_utxo.as_ref())
            .ok_or_else(stale)?,
    };
    let hash = script_hash(output);
    let history = read("blockchain.scripthash.get_history", json!([hash]))?;
    let mut matching = history
        .as_array()
        .ok_or_else(stale)?
        .iter()
        .filter(|r| r["tx_hash"] == txid);
    let entry = matching.next().ok_or_else(stale)?;
    // Electrum -1 means at least one ancestor is still unconfirmed.
    if matching.next().is_some()
        || entry["height"].as_i64() != Some(0)
        || entry
            .get("fee")
            .is_some_and(|fee| fee != &acceleration["parent_fee_sat"])
    {
        return Err(stale());
    }
    if let Some(vout) = tracked {
        let coins = read("blockchain.scripthash.listunspent", json!([hash]))?;
        let mut rows = coins
            .as_array()
            .ok_or_else(stale)?
            .iter()
            .filter(|r| r["tx_hash"] == txid && r["tx_pos"] == vout);
        let coin = rows.next().ok_or_else(stale)?;
        if rows.next().is_some()
            || coin["value"] != output.value.to_sat()
            || coin["height"].as_i64() != Some(0)
        {
            return Err(stale());
        }
    }
    Ok(skip)
}
