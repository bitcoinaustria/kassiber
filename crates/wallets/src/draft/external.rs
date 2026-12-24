//! Reconstruct an external unsigned transaction from trusted local inputs.
//! The supplied metadata never reaches a device. Reject layouts that our
//! normal BDK path cannot reproduce byte for byte.
use super::*;
use bitcoin::Psbt;

fn mismatch() -> AppError {
    AppError::new("draft_external","Cannot reproduce this PSBT with the current wallet. Check its inputs, fee, change and transaction format.")
}
pub(super) fn open(conn: &Connection, args: &Value) -> Result<Value> {
    if args.as_object().is_none_or(|m| m.len() != 2) {
        return Err(invalid());
    }
    let id = args["wallet"].as_str().ok_or_else(invalid)?;
    let source = signatures::decode(&args["open"])?;
    let tx = &source.unsigned_tx;
    if source.version != 0
        || !(1..=payment::MAX_INPUTS).contains(&tx.input.len())
        || !(1..=payment::MAX_PAYEES + 1).contains(&tx.output.len())
    {
        return Err(mismatch());
    }
    kassiber_setup::networks::read_snapshot(conn, || reconstruct(conn, id, &source, args))
}
fn reconstruct(conn: &Connection, id: &str, source: &Psbt, args: &Value) -> Result<Value> {
    let tx = &source.unsigned_tx;
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
    let (network, instance) = network::binding(conn, &profile)?.ok_or_else(unsupported)?;
    let wallet = setup::synced(conn, &profile, id, &network, instance.as_deref())?;
    let inputs = tx
        .input
        .iter()
        .map(|i| i.previous_output)
        .collect::<Vec<_>>();
    let mut total = Amount::ZERO;
    for (point, input) in inputs.iter().zip(&source.inputs) {
        let coin = wallet.get_utxo(*point).ok_or_else(mismatch)?;
        if input
            .witness_utxo
            .as_ref()
            .is_some_and(|o| o != &coin.txout)
            || input.non_witness_utxo.as_ref().is_some_and(|t| {
                t.compute_txid() != point.txid
                    || t.output.get(point.vout as usize) != Some(&coin.txout)
            })
            || input.sighash_type.is_some_and(|s| {
                if coin.txout.script_pubkey.is_p2tr() {
                    s.taproot_hash_ty() != Ok(bitcoin::sighash::TapSighashType::Default)
                } else {
                    s.ecdsa_hash_ty() != Ok(bitcoin::EcdsaSighashType::All)
                }
            })
            || input.redeem_script.is_some()
            || input.final_script_sig.is_some()
            || input.tap_key_sig.is_some() && !coin.txout.script_pubkey.is_p2tr()
            || !input.tap_script_sigs.is_empty()
        {
            return Err(mismatch());
        }
        total = total.checked_add(coin.txout.value).ok_or_else(mismatch)?;
    }
    let mut outputs = Vec::new();
    for output in &tx.output {
        total = total.checked_sub(output.value).ok_or_else(mismatch)?;
        let address = Address::from_script(&output.script_pubkey, wallet.network())
            .map_err(|_| mismatch())?;
        outputs.push(
            json!({"recipient":address.to_string(),"amount_sat":output.value.to_sat().to_string()}),
        );
    }
    let mut proposal = json!({"wallet":id,"outpoint":inputs[0].to_string(),"fee_sat":total.to_sat().to_string(),"external":true});
    if inputs.len() > 1 {
        proposal["additional"] = json!(inputs[1..]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>());
    }
    if tx.lock_time == bitcoin::absolute::LockTime::ZERO {
        proposal["zero_lock"] = json!(true);
    } else {
        proposal["lock_height"] = json!(tx.lock_time.to_consensus_u32());
    }
    if !tx.is_explicitly_rbf() {
        proposal["rbf"] = json!(false);
    }
    if outputs.len() == 1 {
        proposal["recipient"] = outputs[0]["recipient"].clone();
        proposal["send_max"] = json!(true);
    } else {
        // Only a final, locally re-derived change output may be omitted.
        outputs.pop();
        if outputs.len() == 1 {
            proposal["recipient"] = outputs[0]["recipient"].clone();
            proposal["amount_sat"] = outputs[0]["amount_sat"].clone();
        } else {
            proposal["recipients"] = json!(outputs);
        }
    }
    let view = build(conn, &proposal, false).map_err(|_| mismatch())?;
    proposal["review_id"] = view["review_id"].clone();
    let canonical = build(conn, &proposal, false).map_err(|_| mismatch())?;
    let base: Psbt = signatures::decode(&canonical["psbt"])?;
    if base.unsigned_tx != *tx
        || source
            .inputs
            .iter()
            .zip(&base.inputs)
            .any(|(i, b)| i.witness_script.is_some() && i.witness_script != b.witness_script)
    {
        return Err(mismatch());
    }
    let mut result = json!({"proposal":proposal});
    if source.inputs.iter().any(|i| {
        !i.partial_sigs.is_empty() || i.tap_key_sig.is_some() || i.final_script_witness.is_some()
    }) {
        result["signed"] = args["open"].clone();
    }
    Ok(result)
}
