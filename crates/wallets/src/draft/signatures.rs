//! A device/file may supply signatures only. Reconstruct everything else from
//! the reviewed BDK proposal on each round, including immediately before send.
use super::*;
#[cfg(feature = "pro")]
use bitcoin::Transaction;
use bitcoin::{
    ecdsa, secp256k1::Secp256k1, sighash::SighashCache, EcdsaSighashType, Psbt, PublicKey,
};
#[cfg(feature = "pro")]
use kassiber_chain::{genesis, Backend, Consent, ElectrumClient};
#[cfg(feature = "pro")]
use kassiber_net::Gate;
use miniscript::psbt::PsbtExt;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "pro")]
use std::time::{Duration, Instant};

fn refused() -> AppError {
    AppError::new(
        "signature_invalid",
        "This PSBT does not supply valid signatures for the reviewed payment.",
    )
}
#[cfg(feature = "pro")]
pub(super) fn wire_bytes(value: &Value) -> Result<Vec<u8>> {
    use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
    if let Some(text) = value.as_str() {
        if text.len() > (128_usize * 1024).div_ceil(3) * 4 {
            return Err(refused());
        }
        return STANDARD
            .decode(text)
            .ok()
            .filter(|v| v.len() <= 128 * 1024)
            .ok_or_else(refused);
    }
    let bytes = value
        .as_array()
        .filter(|v| v.len() <= 128 * 1024)
        .ok_or_else(refused)?;
    let bytes = bytes
        .iter()
        .map(|b| {
            b.as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .ok_or_else(refused)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(bytes)
}
#[cfg(feature = "pro")]
pub(super) fn decode(value: &Value) -> Result<Psbt> {
    let bytes = wire_bytes(value)?;
    let mut reader = &bytes[..];
    let psbt = Psbt::deserialize_from_reader(&mut reader).map_err(|_| refused())?;
    if !reader.is_empty() {
        return Err(refused());
    }
    Ok(psbt)
}

// A key-path approval is a complete one-key quorum. Only BIP341 DEFAULT
// signatures over every input, no annex, no script path or alternative sighash.
// Finalize and verify with the locally regenerated PSBT and prevouts.
fn key_path(base: &mut Psbt, supplied: &Psbt) -> Result<()> {
    use bitcoin::{sighash::TapSighashType, taproot::Signature};
    for (ours, other) in base.inputs.iter_mut().zip(&supplied.inputs) {
        let key = ours.tap_internal_key.ok_or_else(refused)?;
        if ours.tap_merkle_root.is_some()
            || ours.tap_key_origins.len() != 1
            || ours
                .tap_key_origins
                .get(&key)
                .is_none_or(|(leaves, _)| !leaves.is_empty())
            || ours
                .witness_utxo
                .as_ref()
                .is_none_or(|o| !o.script_pubkey.is_p2tr())
            || other.witness_utxo.is_some() && other.witness_utxo != ours.witness_utxo
            || other.non_witness_utxo.is_some() && other.non_witness_utxo != ours.non_witness_utxo
            || other.tap_internal_key.is_some() && other.tap_internal_key != Some(key)
            || other
                .sighash_type
                .is_some_and(|h| h.taproot_hash_ty() != Ok(TapSighashType::Default))
            || !other.partial_sigs.is_empty()
            || other.witness_script.is_some()
            || other.redeem_script.is_some()
            || other.final_script_sig.is_some()
            || !other.tap_script_sigs.is_empty()
            || !other.tap_scripts.is_empty()
            || other.tap_merkle_root.is_some()
        {
            return Err(refused());
        }
        let sig = match (&other.final_script_witness, other.tap_key_sig) {
            (Some(w), None) if w.len() == 1 && w[0].len() == 64 => {
                Signature::from_slice(&w[0]).map_err(|_| refused())?
            }
            (None, Some(sig)) => sig,
            _ => return Err(refused()),
        };
        if sig.sighash_type != TapSighashType::Default {
            return Err(refused());
        }
        ours.tap_key_sig = Some(sig);
    }
    let secp = Secp256k1::verification_only();
    let mut check = base.clone();
    check.finalize_mut(&secp).map_err(|_| refused())?;
    check.extract(&secp).map_err(|_| refused())?;
    Ok(())
}

fn merge(base: &mut Psbt, supplied: Psbt) -> Result<()> {
    if supplied.unsigned_tx != base.unsigned_tx
        || supplied.version != 0
        || supplied.inputs.len() != base.inputs.len()
    {
        return Err(refused());
    }
    if base
        .inputs
        .first()
        .is_some_and(|i| i.tap_internal_key.is_some())
    {
        return key_path(base, &supplied);
    }
    let secp = Secp256k1::verification_only();
    if supplied
        .inputs
        .iter()
        .any(|i| i.final_script_witness.is_some())
    {
        // Validate the entire finalized transaction with our own prevouts.
        let mut check = Psbt::from_unsigned_tx(base.unsigned_tx.clone()).map_err(|_| refused())?;
        for ((input, ours), other) in check
            .inputs
            .iter_mut()
            .zip(&base.inputs)
            .zip(&supplied.inputs)
        {
            input.witness_utxo = ours.witness_utxo.clone();
            input.final_script_witness = other.final_script_witness.clone();
        }
        check.extract(&secp).map_err(|_| refused())?;
    }
    let mut cache = SighashCache::new(&base.unsigned_tx);
    for (index, other) in supplied.inputs.iter().enumerate() {
        let (msg, kind) = base
            .sighash_ecdsa(index, &mut cache)
            .map_err(|_| refused())?;
        let ours = &mut base.inputs[index];
        if kind != EcdsaSighashType::All
            || other
                .sighash_type
                .is_some_and(|s| s.ecdsa_hash_ty() != Ok(kind))
            || other.witness_utxo.is_some() && other.witness_utxo != ours.witness_utxo
            || other.non_witness_utxo.is_some() && other.non_witness_utxo != ours.non_witness_utxo
            || other.witness_script.is_some() && other.witness_script != ours.witness_script
            || other
                .final_script_sig
                .as_ref()
                .is_some_and(|s| !s.is_empty())
            || other.redeem_script.is_some()
        {
            return Err(refused());
        }
        let mut sigs = other.partial_sigs.clone();
        if let Some(w) = &other.final_script_witness {
            let skip = usize::from(ours.witness_script.is_some());
            for item in w.iter().skip(skip).take(w.len().saturating_sub(1 + skip)) {
                let sig = ecdsa::Signature::from_slice(item).map_err(|_| refused())?;
                let mut candidates = ours
                    .bip32_derivation
                    .keys()
                    .filter(|pk| secp.verify_ecdsa(&msg, &sig.signature, pk).is_ok());
                let pk = candidates.next().ok_or_else(refused)?;
                if candidates.next().is_some() {
                    return Err(refused());
                }
                sigs.insert(PublicKey::new(*pk), sig);
            }
        }
        if sigs.is_empty() {
            return Err(refused());
        }
        for (pk, sig) in sigs {
            if !pk.compressed
                || !ours.bip32_derivation.contains_key(&pk.inner)
                || sig.sighash_type != kind
                || secp.verify_ecdsa(&msg, &sig.signature, &pk.inner).is_err()
            {
                return Err(refused());
            }
            ours.partial_sigs.entry(pk).or_insert(sig);
        }
    }
    Ok(())
}

fn approvals(i: &bitcoin::psbt::Input) -> usize {
    i.partial_sigs.len() + usize::from(i.tap_key_sig.is_some())
}
fn quorum(psbt: &Psbt, k: usize) -> Result<BTreeSet<String>> {
    // Each approval covers every selected input. Never count the union of
    // different partial quorums, or trust origins carried in a returned file.
    let signers = |i: &bitcoin::psbt::Input| {
        i.partial_sigs
            .keys()
            .map(|pk| i.bip32_derivation[&pk.inner].0.to_string())
            .chain(
                i.tap_key_sig
                    .and_then(|_| i.tap_key_origins.get(&i.tap_internal_key?))
                    .map(|(_, (fp, _))| fp.to_string()),
            )
            .collect::<BTreeSet<_>>()
    };
    let signed = signers(psbt.inputs.first().ok_or_else(refused)?);
    let count = signed.len();
    if count > k || psbt.inputs.iter().any(|i| approvals(i) != count) {
        return Err(refused());
    }
    // At this point merge has verified every signature with our own origins.
    // Individually valid inputs may still have different sets of approvers.
    if psbt.inputs.iter().skip(1).any(|i| signers(i) != signed) {
        return Err(AppError::new(
            "signature_mixed_keys",
            "Different keys signed different inputs. No common approval was recorded.",
        ));
    }
    Ok(signed)
}

// A payment finished in another coordinator can be attributed after sync.
// Reconstruct every prevout and key origin from this wallet, including spent
// coins. A foreign input or missing witness makes the whole result unknown.
pub(super) fn observed(
    wallet: &Wallet,
    txid: bitcoin::Txid,
    k: usize,
) -> Result<(String, BTreeSet<String>)> {
    let tx = wallet.get_tx(txid).ok_or_else(refused)?.tx_node.tx;
    let mut unsigned = (*tx).clone();
    // Keep an index of this payment's inputs only. list_output includes all
    // spent outputs since the account was created, even on a one-input spend.
    let mut needed = BTreeMap::new();
    for (index, input) in unsigned.input.iter_mut().enumerate() {
        if input.witness.is_empty()
            || !input.script_sig.is_empty()
            || needed.insert(input.previous_output, index).is_some()
        {
            return Err(refused());
        }
        input.witness.clear();
    }
    let mut base = Psbt::from_unsigned_tx(unsigned).map_err(|_| refused())?;
    let mut supplied = base.clone();
    for local in wallet.list_output() {
        let Some(index) = needed.remove(&local.outpoint) else {
            continue;
        };
        base.inputs[index] = wallet
            .get_psbt_input(local, None, true)
            .map_err(|_| refused())?;
        supplied.inputs[index].final_script_witness = Some(tx.input[index].witness.clone());
        if needed.is_empty() {
            break;
        }
    }
    if !needed.is_empty() {
        return Err(refused());
    }
    merge(&mut base, supplied)?;
    let signed = quorum(&base, k)?;
    if signed.len() != k {
        return Err(refused());
    }
    Ok((tx.compute_wtxid().to_string(), signed))
}

#[cfg(feature = "pro")]
pub(super) fn checked(
    conn: &Connection,
    args: &Value,
    usb: bool,
) -> Result<(Value, Option<Transaction>)> {
    let mut review = build(conn, &args["proposal"], usb)?;
    let mut psbt = decode(&review["psbt"])?;
    if !args["previous"].is_null() {
        merge(&mut psbt, decode(&args["previous"])?)?;
    }
    if !args["signed"].is_null() {
        let before = approvals(&psbt.inputs[0]);
        merge(&mut psbt, decode(&args["signed"])?)?;
        if approvals(&psbt.inputs[0]) == before {
            return Err(refused());
        }
    }
    let k = review["required"].as_u64().ok_or_else(stale)? as usize;
    let signed = quorum(&psbt, k)?;
    let count = signed.len();
    review["signed_by"] = json!(signed);
    let bytes = psbt.serialize();
    if bytes.len() > 128 * 1024 {
        return Err(refused());
    }
    review["psbt"] = json!(bytes);
    let mut tx = None;
    if count == k {
        let secp = Secp256k1::verification_only();
        psbt.finalize_mut(&secp).map_err(|_| refused())?;
        let payment = psbt.extract(&secp).map_err(|_| refused())?;
        if payment.vsize() as u64 > review["max_vbytes"].as_u64().ok_or_else(stale)? {
            return Err(refused());
        }
        review["vbytes"] = json!(payment.vsize());
        review["txid"] = json!(payment.compute_txid().to_string());
        tx = Some(payment);
    }
    Ok((review, tx))
}

#[cfg(feature = "pro")]
fn backend(
    conn: &Connection,
    config: &kassiber_setup::backends::Config,
    review: &Value,
) -> Result<Value> {
    let name = review["backend"].as_str().ok_or_else(stale)?;
    let b = crate::sync::resolve_backend(conn, config, name)?;
    if b["name"] != name
        || b["kind"] != "electrum"
        || b["network"]
            .as_str()
            .is_some_and(|network_id| !network_id.is_empty() && network_id != review["network"])
        || b["chain"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != "bitcoin")
    {
        return Err(stale());
    }
    Ok(b)
}

#[cfg(feature = "pro")]
fn commitment(b: &Value, tx: &Transaction, review: &Value) -> String {
    let mut h = Sha256::new();
    h.update(b.to_string());
    h.update(review["review_id"].to_string());
    h.update(bitcoin::consensus::serialize(tx));
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Report only positions in the already reviewed transaction. Never expose
/// unrelated scripts or earlier transaction identities to the editor.
#[cfg(feature = "pro")]
pub(super) fn reused_outputs(
    wallet: &Wallet,
    psbt: &Psbt,
    replaced: Option<bitcoin::Txid>,
) -> Vec<usize> {
    let id = psbt.unsigned_tx.compute_txid();
    let mut pending = BTreeMap::<_, Vec<usize>>::new();
    for (index, out) in psbt.unsigned_tx.output.iter().enumerate() {
        pending
            .entry(out.script_pubkey.as_script())
            .or_default()
            .push(index);
    }
    let mut matched = Vec::new();
    for tx in wallet.transactions() {
        if tx.tx_node.txid == id || Some(tx.tx_node.txid) == replaced {
            continue;
        }
        for out in &tx.tx_node.tx.output {
            if let Some(position) = pending.remove(out.script_pubkey.as_script()) {
                matched.extend(position);
            }
        }
        if pending.is_empty() {
            break;
        }
    }
    matched.sort_unstable();
    matched
}

#[cfg(feature = "pro")]
pub fn inspect(
    conn: &Connection,
    config: &kassiber_setup::backends::Config,
    args: &Value,
) -> Result<Value> {
    if let Some(action) = args.get("document") {
        if args.as_object().is_none_or(|m| {
            m.keys()
                .any(|k| !matches!(k.as_str(), "document" | "proposal" | "previous"))
        }) {
            return Err(invalid());
        }
        return kassiber_setup::networks::read_snapshot(conn, || {
            let (review, _) = checked(conn, args, false)?;
            if action == "privacy" {
                use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
                let context = kassiber_setup::context::snapshot(conn)?;
                let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
                let (network, instance) =
                    network::binding(conn, &profile)?.ok_or_else(unsupported)?;
                let reused = {
                    let wallet = setup::synced(
                        conn,
                        &profile,
                        review["wallet"].as_str().ok_or_else(stale)?,
                        &network,
                        instance.as_deref(),
                    )?;
                    // An RBF necessarily carries the original recipient forward.
                    let replaced = if review["fee_bump"]["method"] == "rbf" {
                        review["fee_bump"]["txid"]
                            .as_str()
                            .and_then(|v| v.parse().ok())
                    } else {
                        None
                    };
                    reused_outputs(&wallet, &decode(&review["psbt"])?, replaced)
                };
                let graph = crate::psbt_privacy::history::capture(conn, &profile)?;
                let proposal = crate::psbt_privacy::Proposal::decode(
                    &STANDARD.encode(wire_bytes(&review["psbt"])?),
                )?;
                let result = proposal.analyze(&graph)?;
                let summary = &result["summary"];
                return Ok(
                    json!({"wallet":review["wallet"],"review_id":review["review_id"],
                "privacy":{"seen":reused,"links":summary["cluster_merge_delta"],"reuse":summary["receive_reuse_output_count"],
                "unknown":summary["unknown_input_count"],"complete":result["unknowns"]["coverage_complete"]}}),
                );
            }
            if matches!(action.as_str(), Some("de" | "en")) {
                return Ok(review);
            }
            Err(invalid())
        });
    }
    let opened;
    let args = if args.get("open").is_some() {
        opened = external::open(conn, args)?;
        &opened
    } else {
        args
    };
    let (mut review, tx) = checked(conn, args, args["hardware"] == true)?;
    if args["export_tx"] == true {
        // Only release the exact final transaction for an already reviewed
        // quorum. No import, backend connection or submission on this path.
        let payment = tx.as_ref().ok_or_else(refused)?;
        if !args["signed"].is_null() || args["hardware"] == true || args["txid"] != review["txid"] {
            return Err(refused());
        }
        review["transaction_hex"] = json!(bitcoin::consensus::encode::serialize_hex(payment));
        return Ok(review);
    }
    if let Some(tx) = tx {
        let b = backend(conn, config, &review)?;
        review["confirmation"] = json!(commitment(&b, &tx, &review));
    }
    if !args["signed"].is_null() {
        let txid = decode(&review["psbt"])?.unsigned_tx.compute_txid();
        signers::record(conn, &review, &txid.to_string())?;
    }
    Ok(review)
}

#[cfg(feature = "pro")]
pub fn broadcast(
    conn: &Connection,
    config: &kassiber_setup::backends::Config,
    args: &Value,
    gate: &Gate,
) -> Result<Value> {
    if args["confirm"] != "SEND" || !args["signed"].is_null() {
        return Err(refused());
    }
    let (review, tx) = checked(conn, args, false)?;
    let tx = tx.ok_or_else(refused)?;
    if review["waiting_height"] == true {
        return Err(stale());
    }
    let b = backend(conn, config, &review)?;
    if args["txid"] != review["txid"] || args["confirmation"] != commitment(&b, &tx, &review) {
        return Err(stale());
    }
    let network = review["network"].as_str().ok_or_else(stale)?;
    let genesis = genesis::hash("bitcoin", network).ok_or_else(stale)?;
    let psbt = decode(&review["psbt"])?;
    let transport = Backend::new(&b, true)?;
    let consent = Consent::explicit_trigger(transport.request());
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut client = ElectrumClient::connect(transport, gate, Some(consent), deadline)?;
    let mut read = |method: &str, params: Value| {
        client
            .call(method, Some(&params), deadline)
            .map_err(|_| stale())
    };
    let header = read("blockchain.block.header", json!([0]))?;
    if header
        .as_str()
        .and_then(genesis::bitcoin_header_hash)
        .as_deref()
        != Some(genesis)
    {
        return Err(stale());
    }
    let anchor = read("blockchain.block.header", json!([review["tip_height"]]))?;
    if anchor
        .as_str()
        .and_then(genesis::bitcoin_header_hash)
        .as_deref()
        != review["tip_hash"].as_str()
    {
        return Err(stale());
    }
    let checked = bump::preflight(&review, &psbt, &mut read)?;
    for (txin, input) in tx.input.iter().zip(psbt.inputs).skip(checked) {
        let prev = input.witness_utxo.ok_or_else(stale)?;
        let point = txin.previous_output;
        let script_hash = bump::script_hash(&prev);
        let coins = read("blockchain.scripthash.listunspent", json!([script_hash]))?;
        if !coins.as_array().is_some_and(|rows| {
            rows.iter().any(|u| {
                u["tx_hash"] == point.txid.to_string()
                    && u["tx_pos"] == point.vout
                    && u["value"] == prev.value.to_sat()
                    && u["height"].as_i64().is_some_and(|h| h > 0)
            })
        }) {
            return Err(stale());
        }
    }
    let txid = client.submit_payment(bitcoin::consensus::encode::serialize_hex(&tx), deadline)?;
    if txid != review["txid"] {
        return Err(AppError::new(
            "broadcast_unknown",
            "Verify the transaction ID before retrying.",
        ));
    }
    Ok(json!({"review_id":review["review_id"],"txid":txid,"broadcast":true}))
}
