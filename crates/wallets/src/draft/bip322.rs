//! BIP322 Simple. Only the two supported single-key scripts can be proven.
//! Rebuild both virtual transactions locally, even for an external signed PSBT.
use super::*;
use bitcoin::{
    absolute,
    base64::{engine::general_purpose::STANDARD, Engine},
    consensus,
    hashes::Hash,
    secp256k1::{Message, Secp256k1, XOnlyPublicKey},
    sighash::{Prevouts, SighashCache},
    transaction, EcdsaSighashType, Psbt, ScriptBuf, Sequence, TapSighashType, Transaction, TxIn,
    TxOut, Witness,
};

// BIP322's PSBT_GLOBAL_GENERIC_SIGNED_MESSAGE is not yet a named field
// in rust-bitcoin 0.32. It carries UTF-8 bytes with no key data.
fn message_key() -> bitcoin::psbt::raw::Key {
    bitcoin::psbt::raw::Key {
        type_value: 0x09,
        key: Vec::new(),
    }
}

fn challenge(address: &Address, message: &str) -> (Transaction, Transaction) {
    let tag = Sha256::digest(b"BIP0322-signed-message");
    let digest: [u8; 32] = Sha256::new()
        .chain_update(tag)
        .chain_update(tag)
        .chain_update(message.as_bytes())
        .finalize()
        .into();
    let make = |previous_output, script_sig, script_pubkey| Transaction {
        version: transaction::Version(0),
        lock_time: absolute::LockTime::ZERO,
        input: vec![TxIn {
            previous_output,
            script_sig,
            sequence: Sequence::ZERO,
            witness: Witness::new(),
        }],
        output: vec![TxOut {
            value: Amount::ZERO,
            script_pubkey,
        }],
    };
    let spend = make(
        OutPoint::null(),
        ScriptBuf::builder()
            .push_int(0)
            .push_slice(digest)
            .into_script(),
        address.script_pubkey(),
    );
    let sign = make(
        OutPoint::new(spend.compute_txid(), 0),
        ScriptBuf::new(),
        ScriptBuf::builder()
            .push_opcode(bitcoin::opcodes::all::OP_RETURN)
            .into_script(),
    );
    (spend, sign)
}

pub(super) fn request(
    address: &Address,
    message: &str,
    key: &DescriptorPublicKey,
    branch: u32,
    index: u32,
) -> Result<String> {
    let DescriptorPublicKey::XPub(x) = key else {
        return Err(unsupported());
    };
    let (fp, path) = x.origin.as_ref().ok_or_else(unsupported)?;
    let suffix = [
        ChildNumber::from_normal_idx(branch).map_err(|_| invalid())?,
        ChildNumber::from_normal_idx(index).map_err(|_| invalid())?,
    ];
    let child = x
        .xkey
        .derive_pub(&Secp256k1::verification_only(), &suffix)
        .map_err(|_| invalid())?
        .public_key;
    let origin = (*fp, path.extend(suffix));
    let (spend, sign) = challenge(address, message);
    let mut request = Psbt::from_unsigned_tx(sign).map_err(|_| invalid())?;
    request
        .unknown
        .insert(message_key(), message.as_bytes().to_vec());
    let input = &mut request.inputs[0];
    input.witness_utxo = Some(spend.output[0].clone());
    input.non_witness_utxo = Some(spend);
    if address.script_pubkey().is_p2tr() {
        let internal = child.x_only_public_key().0;
        input.tap_internal_key = Some(internal);
        input.tap_key_origins.insert(internal, (vec![], origin));
    } else {
        input.bip32_derivation.insert(child, origin);
    }
    Ok(STANDARD.encode(request.serialize()))
}

fn witness(proof: &str, sign: &Transaction, spend: &Transaction, message: &str) -> Option<Witness> {
    if proof.len() > 16384 {
        return None;
    }
    let encoded = proof.strip_prefix("smp").unwrap_or(proof);
    let raw = STANDARD.decode(encoded).ok()?;
    if STANDARD.encode(&raw) != encoded {
        return None;
    }
    if !raw.starts_with(b"psbt\xff") {
        return (raw.len() <= 110)
            .then(|| consensus::deserialize(&raw).ok())
            .flatten();
    }
    if encoded != proof {
        return None;
    }
    let signed = Psbt::deserialize(&raw).ok()?;
    if signed.unsigned_tx != *sign
        || signed.inputs.len() != 1
        || signed
            .unknown
            .iter()
            .any(|(k, v)| k.type_value == 0x09 && (!k.key.is_empty() || v != message.as_bytes()))
    {
        return None;
    }
    let input = &signed.inputs[0];
    if input
        .final_script_sig
        .as_ref()
        .is_some_and(|s| !s.is_empty())
        || input
            .non_witness_utxo
            .as_ref()
            .is_some_and(|tx| tx != spend)
        || input
            .witness_utxo
            .as_ref()
            .is_some_and(|out| out != &spend.output[0])
    {
        return None;
    }
    if let Some(w) = &input.final_script_witness {
        return Some(w.clone());
    }
    if let Some(sig) = input.tap_key_sig {
        return Some(Witness::from_slice(&[sig.to_vec()]));
    }
    if input.partial_sigs.len() != 1 {
        return None;
    }
    let (pk, sig) = input.partial_sigs.first_key_value()?;
    Some(Witness::from_slice(&[sig.to_vec(), pk.to_bytes()]))
}

pub(super) fn verify(address: &Address, message: &str, proof: &str) -> Option<String> {
    let (spend, sign) = challenge(address, message);
    let w = witness(proof, &sign, &spend, message)?;
    let script = &spend.output[0].script_pubkey;
    let mut cache = SighashCache::new(&sign);
    let secp = Secp256k1::verification_only();
    if script.is_p2wpkh() && w.len() == 2 {
        let pk = bitcoin::CompressedPublicKey::from_slice(&w[1]).ok()?;
        if ScriptBuf::new_p2wpkh(&pk.wpubkey_hash()) != *script {
            return None;
        }
        let sig = bitcoin::ecdsa::Signature::from_slice(&w[0]).ok()?;
        if sig.sighash_type != EcdsaSighashType::All {
            return None;
        }
        let hash = cache
            .p2wpkh_signature_hash(0, script, Amount::ZERO, sig.sighash_type)
            .ok()?;
        secp.verify_ecdsa(
            &Message::from_digest(hash.to_byte_array()),
            &sig.signature,
            &pk.0,
        )
        .ok()?;
    } else if script.is_p2tr() && w.len() == 1 {
        let pk = XOnlyPublicKey::from_slice(&script.as_bytes()[2..]).ok()?;
        let sig = bitcoin::taproot::Signature::from_slice(&w[0]).ok()?;
        if !matches!(
            (w[0].len(), sig.sighash_type),
            (64, TapSighashType::Default) | (65, TapSighashType::All)
        ) {
            return None;
        }
        let hash = cache
            .taproot_key_spend_signature_hash(0, &Prevouts::All(&spend.output), sig.sighash_type)
            .ok()?;
        secp.verify_schnorr(
            &sig.signature,
            &Message::from_digest(hash.to_byte_array()),
            &pk,
        )
        .ok()?;
    } else {
        return None;
    }
    Some(format!("smp{}", STANDARD.encode(consensus::serialize(&w))))
}

#[test]
fn simple_vectors_bind_the_message_and_script() {
    // bitcoin/bips, bip-0322/basic-test-vectors.json
    for (address,msg,proof) in [
        ("bc1q9vza2e8x573nczrlzms0wvx3gsqjx7vavgkx0l","Hello World","smpAkcwRAIgZRfIY3p7/DoVTty6YZbWS71bc5Vct9p9Fia83eRmw2QCICK/ENGfwLtptFluMGs2KsqoNSk89pO7F29zJLUx9a/sASECx/EgAxlkQpQ9hYjgGu6EBCPMVPwVIVJqO4XCsMvViHI="),
        ("bc1pss0zhytly75awhm6x2hhvd5lnzv3vssgrf9axfheq8ldyzn88ges79fler","No prefix fallback","AUCJYOwOjxYAvatTAGYaVlNXBVyFuc4MwNQkOuK2tl8xhfKDONd0NjfYyNSYcRqeCp8hsAnCEPHAVEkO9h6vbQ/R"),
    ]{
        let addr=address.parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>().unwrap().require_network(bitcoin::Network::Bitcoin).unwrap();
        let checked=verify(&addr,msg,proof).unwrap();
        assert!(verify(&addr,"different",proof).is_none());
        let (spend,tx)=challenge(&addr,msg);
        let mut psbt=Psbt::from_unsigned_tx(tx.clone()).unwrap();
        psbt.inputs[0].final_script_witness=witness(proof,&tx,&spend,msg);
        assert_eq!(verify(&addr,msg,&STANDARD.encode(psbt.serialize())),Some(checked));
        psbt.unknown.insert(message_key(),b"other text".to_vec());
        assert!(verify(&addr,msg,&STANDARD.encode(psbt.serialize())).is_none());
        psbt.unknown.clear();
        psbt.unsigned_tx.version=transaction::Version::TWO;
        assert!(verify(&addr,msg,&STANDARD.encode(psbt.serialize())).is_none());
    }
}
