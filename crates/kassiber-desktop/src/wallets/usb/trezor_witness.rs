//! Trezor transport for BDK's native SegWit proposals. The high-level
//! trezor-client 0.1.6 PSBT adapter leaves multisig inputs unspecified.
//! Use its typed TxAck for those inputs and keep the original PSBT intact.
use super::{Output, Receive, account, matches_account, one};
use bitcoin::{
    Network, Psbt, ScriptBuf,
    bip32::{DerivationPath, Fingerprint},
    secp256k1::{PublicKey, Secp256k1},
};
use std::sync::atomic::{AtomicBool, Ordering};
use trezor_client::{
    Trezor,
    client::handle_interaction,
    protos::{
        self,
        multisig_redeem_script_type::HDNodePathType,
        tx_ack::{TransactionType, transaction_type::TxInputType},
        tx_request::RequestType,
    },
    utils,
};

// As in Bitcoin Core HWI for a PSBT without global xpubs, send the
// *derived* compressed keys, in witness-script order. Never attach an
// account xpub to a PSBT. The device signs only its own full path.
fn multisig(
    required: usize,
    mut keys: Vec<PublicKey>,
) -> Option<(ScriptBuf, protos::MultisigRedeemScriptType)> {
    if !(2..=16).contains(&keys.len()) || !(1..=keys.len()).contains(&required) {
        return None;
    }
    keys.sort_by_key(PublicKey::serialize);
    if keys.windows(2).any(|p| p[0] == p[1]) {
        return None;
    }
    let mut script = bitcoin::script::Builder::new().push_int(required as i64);
    let mut multi = protos::MultisigRedeemScriptType::new();
    multi.set_m(required as u32);
    multi.signatures = vec![vec![]; keys.len()];
    for pk in keys {
        let mut node = protos::HDNodeType::new();
        node.set_public_key(pk.serialize().to_vec());
        node.set_depth(0);
        node.set_child_num(0);
        node.set_fingerprint(0);
        node.set_chain_code(vec![0; 32]);
        let mut child = HDNodePathType::new();
        child.node = Some(node).into();
        multi.pubkeys.push(child);
        script = script.push_key(&bitcoin::PublicKey::new(pk));
    }
    let script = script
        .push_int(multi.pubkeys.len() as i64)
        .push_opcode(bitcoin::opcodes::all::OP_CHECKMULTISIG)
        .into_script();
    Some((script, multi))
}

fn address_request(
    r: &Receive,
    path: &DerivationPath,
    network: Network,
) -> Option<protos::GetAddress> {
    let mut req = protos::GetAddress::new();
    req.address_n = utils::convert_path(path);
    req.set_coin_name(utils::coin_name(network).ok()?);
    req.set_show_display(true);
    req.set_script_type(protos::InputScriptType::SPENDWITNESS);
    req.set_chunkify(true);
    if r.accounts.len() > 1 {
        let ctx = Secp256k1::verification_only();
        let children = r
            .accounts
            .iter()
            .map(|(fp, (base, key))| {
                let full = r.account(*fp, *key)?;
                let child = full.as_ref().strip_prefix(base.as_ref())?;
                Some(key.derive_pub(&ctx, &child).ok()?.public_key)
            })
            .collect::<Option<Vec<_>>>()?;
        let (script, policy) = multisig(r.required, children)?;
        if bitcoin::Address::p2wsh(&script, network).to_string() != r.address {
            return None;
        }
        req.multisig = Some(policy).into();
    }
    Some(req)
}

pub(super) fn display(
    dev: &mut Trezor,
    network: Network,
    r: &Receive,
    path: &DerivationPath,
) -> Option<Output> {
    let req = address_request(r, path, network)?;
    let response = dev
        .call(req, Box::new(|_, m: protos::Address| Ok(m)))
        .ok()?;
    let addr = handle_interaction(response).ok()?;
    (addr.address() == r.address).then_some(Output::Displayed)
}

struct Input {
    key: PublicKey,
    message: Option<protos::TxAck>,
}

fn prepare(p: &Psbt, fp: Fingerprint, required: usize) -> Option<Vec<Input>> {
    if p.inputs.is_empty()
        || p.inputs.len() != p.unsigned_tx.input.len()
        || p.outputs.len() != p.unsigned_tx.output.len()
    {
        return None;
    }
    let prefix = account(p, fp)?;
    p.inputs
        .iter()
        .zip(&p.unsigned_tx.input)
        .map(|(i, txin)| {
            let (&key, (_, path)) = one(i.bip32_derivation.iter().filter(|(_, (f, _))| *f == fp))?;
            let branches = path.as_ref().strip_prefix(prefix.as_ref())?;
            use bitcoin::bip32::ChildNumber::Normal;
            if !matches!(branches, [Normal { index: 0 | 1 }, Normal { .. }])
                || i.redeem_script.is_some()
                || i.partial_sigs.contains_key(&bitcoin::PublicKey::new(key))
                || i.sighash_type
                    .is_some_and(|t| t.ecdsa_hash_ty() != Ok(bitcoin::EcdsaSighashType::All))
            {
                return None;
            }
            let prev = i.witness_utxo.as_ref()?;
            if let Some(tx) = &i.non_witness_utxo
                && (tx.compute_txid() != txin.previous_output.txid
                    || tx.output.get(txin.previous_output.vout as usize) != Some(prev))
            {
                return None;
            }
            if i.bip32_derivation.len() == 1 {
                let expected =
                    ScriptBuf::new_p2wpkh(&bitcoin::CompressedPublicKey(key).wpubkey_hash());
                return (required == 1
                    && i.witness_script.is_none()
                    && prev.script_pubkey == expected
                    && prefix.as_ref().len() == 3)
                    .then_some(Input { key, message: None });
            }
            let (script, policy) =
                multisig(required, i.bip32_derivation.keys().copied().collect())?;
            if prefix.as_ref().len() != 4
                || i.witness_script.as_ref() != Some(&script)
                || script.to_p2wsh() != prev.script_pubkey
            {
                return None;
            }
            let mut item = TxInputType::new();
            item.address_n = utils::convert_path(path);
            item.set_script_type(protos::InputScriptType::SPENDWITNESS);
            item.set_amount(prev.value.to_sat());
            item.set_prev_hash(
                utils::to_rev_bytes(txin.previous_output.txid.as_raw_hash()).to_vec(),
            );
            item.set_prev_index(txin.previous_output.vout);
            item.set_sequence(txin.sequence.to_consensus_u32());
            item.multisig = Some(policy).into();
            let mut data = TransactionType::new();
            data.inputs.push(item);
            let mut ack = protos::TxAck::new();
            ack.tx = Some(data).into();
            Some(Input {
                key,
                message: Some(ack),
            })
        })
        .collect()
}

// The client panics on unsupported requests. Only use its PSBT adapter
// for supported variants. Previous transactions are indexed independently.
fn response(req: &protos::TxRequest, inputs: &[Input]) -> Option<Option<protos::TxAck>> {
    match req.request_type.as_ref()?.enum_value().ok()? {
        RequestType::TXINPUT if req.details.is_some() && !req.details.has_tx_hash() => {
            let index = req.details.request_index? as usize;
            Some(inputs.get(index)?.message.clone())
        }
        RequestType::TXINPUT | RequestType::TXOUTPUT | RequestType::TXMETA => Some(None),
        _ => None,
    }
}

fn finish(
    mut p: Psbt,
    inputs: &[Input],
    signatures: Vec<Option<bitcoin::ecdsa::Signature>>,
) -> Option<Output> {
    if p.inputs.len() != inputs.len() || signatures.len() != inputs.len() {
        return None;
    }
    let ctx = Secp256k1::verification_only();
    let mut cache = bitcoin::sighash::SighashCache::new(&p.unsigned_tx);
    for (i, (entry, sig)) in inputs.iter().zip(&signatures).enumerate() {
        let sig = sig.as_ref()?;
        let (message, kind) = p.sighash_ecdsa(i, &mut cache).ok()?;
        if kind != bitcoin::EcdsaSighashType::All || sig.sighash_type != kind {
            return None;
        }
        ctx.verify_ecdsa(&message, &sig.signature, &entry.key)
            .ok()?;
    }
    for ((input, entry), sig) in p.inputs.iter_mut().zip(inputs).zip(signatures) {
        if input
            .partial_sigs
            .insert(bitcoin::PublicKey::new(entry.key), sig?)
            .is_some()
        {
            return None;
        }
    }
    Some(Output::Signed(p.serialize()))
}

pub(super) fn sign(
    dev: &mut Trezor,
    network: Network,
    p: Psbt,
    fp: Fingerprint,
    required: usize,
    live: &AtomicBool,
) -> Option<Output> {
    let path = account(&p, fp)?;
    let xpub = handle_interaction(dev.get_public_key(&path, network, false).ok()?).ok()?;
    if !live.load(Ordering::Acquire) || !matches_account(&p, fp, &path, xpub) {
        return None;
    }
    let inputs = prepare(&p, fp, required)?;
    // Present all outputs, including change, as explicit addresses.
    // Avoid the client's legacy change heuristic and retain all BDK data.
    let mut display = p.clone();
    for output in &mut display.outputs {
        output.bip32_derivation.clear();
    }
    let mut progress = handle_interaction(dev.sign_tx(&display, network).ok()?).ok()?;
    let mut signatures = vec![None; p.inputs.len()];
    // Several passes over a large batch, plus the inputs and outputs of
    // requested funding transactions. Bound requests even for a faulty device.
    let prev = p
        .inputs
        .iter()
        .filter_map(|i| i.non_witness_utxo.as_ref())
        .map(|t| t.input.len() + t.output.len())
        .sum::<usize>();
    let budget = 1024 + 8 * (p.inputs.len() + p.outputs.len() + prev);
    for _ in 0..budget {
        if !live.load(Ordering::Acquire) {
            return None;
        }
        if let Some((index, sig)) = progress.get_signature() {
            let slot = signatures.get_mut(index)?;
            if slot.is_some() {
                return None;
            }
            *slot = Some(bitcoin::ecdsa::Signature::sighash_all(
                bitcoin::secp256k1::ecdsa::Signature::from_der(sig).ok()?,
            ));
        }
        if progress.finished() {
            return finish(p, &inputs, signatures);
        }
        let reply = match response(progress.tx_request(), &inputs)? {
            Some(ack) => progress.ack_msg(ack),
            None => progress.ack_psbt(&display, network),
        };
        progress = handle_interaction(reply.ok()?).ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    mod transport;
    use bitcoin::base64::{Engine as _, engine::general_purpose::STANDARD};
    // Two-input, two-of-two BDK Signet fixture with simulated funding and
    // external signatures. This test never opens USB or holds a private key.
    fn example() -> Psbt {
        let bytes=STANDARD.decode(concat!(
            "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",
            "AAAA",
        )).unwrap();
        Psbt::deserialize(&bytes).unwrap()
    }
    const KEYS: [(&str, &str); 2] = [
        (
            "4ba43603",
            "tpubDDwf2gdFxFahr9RUtDQCuZmsx34CfdZ7RALAirwC2FGeLBzW1TDiEpqFeRdxLdZD7rfsbZHYwSaT6CLM3TAcYRw6xfRv4U6KCQt4Zuhvjkz",
        ),
        (
            "8dfc9b34",
            "tpubDEXiq2SVhhqALktxfVFgj3C9M3T2G7xL11iezYg2LJAf245YkNyqp2K9TrvHABDCp2232k34UegU4aKEtUZNigit8EEqoLNe2JKMzMiLwYq",
        ),
    ];

    #[test]
    fn typed_requests_preserve_indices_order_and_each_existing_signature() {
        for (finger, public) in KEYS {
            let signed = example();
            let fp = finger.parse().unwrap();
            let mut p = signed.clone();
            let signatures = p
                .inputs
                .iter_mut()
                .map(|i| {
                    let pk = *i
                        .bip32_derivation
                        .iter()
                        .find(|(_, (f, _))| *f == fp)
                        .unwrap()
                        .0;
                    i.partial_sigs.remove(&bitcoin::PublicKey::new(pk))
                })
                .collect::<Vec<_>>();
            let path = account(&p, fp).unwrap();
            assert!(matches_account(&p, fp, &path, public.parse().unwrap()));
            let inputs = prepare(&p, fp, 2).unwrap();
            let mut req = protos::TxRequest::new();
            req.set_request_type(RequestType::TXINPUT);
            assert!(response(&req, &inputs).unwrap().is_none());
            let mut details = protos::tx_request::TxRequestDetailsType::new();
            for index in [1, 0] {
                details.set_request_index(index as u32);
                req.details = Some(details.clone()).into();
                let ack = response(&req, &inputs).unwrap().unwrap();
                let msg = &ack.tx.inputs[0];
                assert_eq!(msg.script_type(), protos::InputScriptType::SPENDWITNESS);
                let current = &p.inputs[index];
                assert_eq!(
                    msg.amount(),
                    current.witness_utxo.as_ref().unwrap().value.to_sat()
                );
                assert_eq!(
                    msg.address_n,
                    current.bip32_derivation[&inputs[index].key].1.to_u32_vec()
                );
                assert_eq!(msg.multisig.m(), 2);
                assert_eq!(msg.multisig.signatures, vec![Vec::<u8>::new(); 2]);
                let keys = msg
                    .multisig
                    .pubkeys
                    .iter()
                    .map(|k| k.node.public_key().to_vec())
                    .collect::<Vec<_>>();
                assert!(keys[0] < keys[1]);
                assert!(keys.contains(&inputs[index].key.serialize().to_vec()));
                assert!(
                    msg.multisig
                        .pubkeys
                        .iter()
                        .all(|k| !k.node.has_private_key() && k.address_n.is_empty())
                );
                assert_eq!(current.partial_sigs.len(), 1);
            }
            details.set_request_index(2);
            req.details = Some(details.clone()).into();
            assert!(response(&req, &inputs).is_none());
            details.set_tx_hash(vec![0; 32]);
            req.details = Some(details).into();
            assert!(response(&req, &inputs).unwrap().is_none());
            req.set_request_type(RequestType::TXPAYMENTREQ);
            assert!(response(&req, &inputs).is_none());
            let mut swapped = signatures.clone();
            swapped.reverse();
            assert!(finish(p.clone(), &inputs, swapped).is_none());
            assert!(finish(p.clone(), &inputs, vec![None, None]).is_none());
            let Some(Output::Signed(result)) = finish(p, &inputs, signatures) else {
                panic!()
            };
            assert_eq!(Psbt::deserialize(&result).unwrap(), signed);
        }
    }

    #[test]
    fn rejected_threshold_scripts_keys_and_origin() {
        let mut p = example();
        for row in &mut p.inputs {
            row.partial_sigs.clear();
        }
        let fp = KEYS[0].0.parse().unwrap();
        assert!(prepare(&p, fp, 2).is_some());
        assert!(prepare(&p, fp, 1).is_none());
        assert!(prepare(&p, fp, 3).is_none());
        assert!(prepare(&p, "00000000".parse().unwrap(), 2).is_none());
        let mut changed = p.clone();
        changed.inputs[0].witness_script = Some(ScriptBuf::new());
        assert!(prepare(&changed, fp, 2).is_none());
        let mut changed = p.clone();
        changed.inputs[0]
            .witness_utxo
            .as_mut()
            .unwrap()
            .script_pubkey = ScriptBuf::new();
        assert!(prepare(&changed, fp, 2).is_none());
        p.inputs[1].sighash_type = Some(bitcoin::EcdsaSighashType::None.into());
        assert!(prepare(&p, fp, 2).is_none());
    }

    #[test]
    fn displayed_multisig_binds_the_actual_receive_or_change_address() {
        let p = example();
        let mut r = Receive {
            address: String::new(),
            required: 2,
            policy: String::new(),
            index: 0,
            branch: 0,
            accounts: KEYS
                .iter()
                .map(|(fp, k)| {
                    (
                        fp.parse().unwrap(),
                        ("48'/1'/0'/2'".parse().unwrap(), k.parse().unwrap()),
                    )
                })
                .collect(),
        };
        for i in p.inputs {
            r.address = bitcoin::Address::from_script(
                &i.witness_utxo.unwrap().script_pubkey,
                Network::Signet,
            )
            .unwrap()
            .to_string();
            let path = &i.bip32_derivation.values().next().unwrap().1;
            let indices = path.to_u32_vec();
            r.branch = indices[4];
            r.index = indices[5];
            let req = address_request(&r, path, Network::Signet).unwrap();
            assert!(req.show_display() && req.chunkify());
            assert_eq!(req.multisig.m(), 2);
            assert_eq!(req.address_n, indices);
            r.index += 1;
            assert!(address_request(&r, path, Network::Signet).is_none());
        }
    }
}
