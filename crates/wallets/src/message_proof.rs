//! `ui.wallets.verify_message`: whether a signature made elsewhere fits a
//! Bitcoin address and a message. Purely local, and only a reading of the
//! three texts: it opens no book, stores nothing and changes no ownership
//! evidence.
//!
//! A valid signature shows that whoever made it could use the address's key
//! for this message. It says nothing about when, who, or any coins.
use bitcoin::{
    absolute,
    address::NetworkUnchecked,
    base64::{engine::general_purpose::STANDARD, Engine},
    consensus,
    hashes::Hash,
    secp256k1::{Message, Secp256k1, XOnlyPublicKey},
    sighash::{Prevouts, SighashCache},
    sign_message::{signed_msg_hash, MessageSignature},
    transaction, Address, Amount, CompressedPublicKey, EcdsaSighashType, OutPoint, Script,
    ScriptBuf, Sequence, TapSighashType, Transaction, TxIn, TxOut, Witness,
};
use kassiber_envelope::AppError;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, AppError>;

pub const KIND: &str = "ui.wallets.verify_message";
const MESSAGE_LIMIT: usize = 64 * 1024;
const SIGNATURE_LIMIT: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Valid,
    Invalid,
    /// The address or the kind of signature is one this check does not cover,
    /// so it may well be good.
    Unsupported,
}
use Outcome::{Invalid, Unsupported, Valid};

pub fn execute(args: &Value) -> Result<Value> {
    let refused = |text: &str| AppError::new("validation", text);
    let fields = args.as_object().filter(|fields| fields.len() == 3);
    let text = |key: &str| {
        fields
            .and_then(|fields| fields.get(key))
            .and_then(Value::as_str)
            .ok_or_else(|| refused("Give an address, a message and a signature"))
    };
    // The message counts exactly as given. The other two have no spaces, but
    // mail wraps them and some apps show an address in groups.
    let unspaced = |text: &str| text.split_whitespace().collect::<String>();
    let message = text("message")?;
    let (address, signature) = (unspaced(text("address")?), unspaced(text("signature")?));
    if message.len() > MESSAGE_LIMIT || signature.len() > SIGNATURE_LIMIT {
        return Err(refused("The message or the signature is too long"));
    }
    if signature.is_empty() {
        return Err(refused("Give an address, a message and a signature"));
    }
    let script = address
        .parse::<Address<NetworkUnchecked>>()
        .map_err(|_| AppError::new("invalid_address", "This is not a Bitcoin address"))?
        .assume_checked()
        .script_pubkey();
    let result = match check(&script, message, &signature) {
        Valid => "valid",
        Invalid => "invalid",
        Unsupported => "unsupported",
    };
    Ok(json!({"address": address, "result": result}))
}

fn check(script: &Script, message: &str, signature: &str) -> Outcome {
    // BIP322's full transaction and proof of funds.
    if signature.starts_with("ful") || signature.starts_with("pof") {
        return Unsupported;
    }
    let Ok(raw) = STANDARD.decode(signature.strip_prefix("smp").unwrap_or(signature)) else {
        return Invalid;
    };
    // A compact signature is 65 bytes. A BIP322 one can be as long, but then
    // starts with its witness item count.
    if raw.len() == 65 && (27..=42).contains(&raw[0]) {
        classic(script, message, raw)
    } else if script.is_p2pkh() {
        // Nothing else signs for these addresses.
        Invalid
    } else {
        simple(script, message, &raw)
    }
}

/// The two numbers of a signature in the format of Bitcoin Core and hardware
/// wallets, if it is valid.
pub(crate) fn compact(address: &str, message: &str, signature: &str) -> Option<[u8; 64]> {
    let script = address
        .parse::<Address<NetworkUnchecked>>()
        .ok()?
        .assume_checked()
        .script_pubkey();
    let signature: String = signature.split_whitespace().collect();
    let raw = STANDARD.decode(signature).ok()?;
    let numbers = raw.get(1..)?.try_into().ok()?;
    let format = (27..=42).contains(&raw[0]);
    (format && classic(&script, message, raw) == Valid).then_some(numbers)
}

/// The signed message format of Bitcoin Core and hardware wallets. The key is
/// recovered from the signature and has to give this very address.
fn classic(script: &Script, message: &str, mut raw: Vec<u8>) -> Outcome {
    if !(script.is_p2pkh() || script.is_p2wpkh() || script.is_p2sh()) {
        return Unsupported;
    }
    // BIP137 raises the first byte for SegWit addresses, Electrum and others
    // do not. It only hints at the address type, which the script decides.
    if raw[0] >= 35 {
        raw[0] = 31 + (raw[0] - 27) % 4;
    }
    let Some(key) = MessageSignature::from_slice(&raw).ok().and_then(|sig| {
        sig.recover_pubkey(&Secp256k1::verification_only(), signed_msg_hash(message))
            .ok()
    }) else {
        return Invalid;
    };
    let mut fits = *script == ScriptBuf::new_p2pkh(&key.pubkey_hash());
    if let Ok(program) = key.wpubkey_hash() {
        let native = ScriptBuf::new_p2wpkh(&program);
        fits |= *script == native || *script == ScriptBuf::new_p2sh(&native.script_hash());
    }
    if fits {
        Valid
    } else {
        Invalid
    }
}

/// The two virtual transactions of BIP322; the signature spends the first one
/// in the second.
fn virtual_spend(script: &Script, message: &str) -> (Transaction, Transaction) {
    let tag = Sha256::digest(b"BIP0322-signed-message");
    let digest: [u8; 32] = Sha256::new()
        .chain_update(tag)
        .chain_update(tag)
        .chain_update(message.as_bytes())
        .finalize()
        .into();
    let transaction = |previous_output, script_sig, script_pubkey| Transaction {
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
    let to_spend = transaction(
        OutPoint::null(),
        ScriptBuf::builder()
            .push_int(0)
            .push_slice(digest)
            .into_script(),
        script.to_owned(),
    );
    let to_sign = transaction(
        OutPoint::new(to_spend.compute_txid(), 0),
        ScriptBuf::new(),
        ScriptBuf::builder()
            .push_opcode(bitcoin::opcodes::all::OP_RETURN)
            .into_script(),
    );
    (to_spend, to_sign)
}

/// BIP322 "simple": one witness, for an address with a single key. Other
/// spending rules would need a script interpreter.
fn simple(script: &Script, message: &str, raw: &[u8]) -> Outcome {
    if !(script.is_p2wpkh() || script.is_p2tr()) {
        return Unsupported;
    }
    let Ok(witness) = consensus::deserialize::<Witness>(raw) else {
        return Invalid;
    };
    let (to_spend, to_sign) = virtual_spend(script, message);
    let secp = Secp256k1::verification_only();
    let mut cache = SighashCache::new(&to_sign);
    let mut verify = || -> Option<()> {
        if script.is_p2wpkh() {
            let key = CompressedPublicKey::from_slice(&witness[1]).ok()?;
            let signature = bitcoin::ecdsa::Signature::from_slice(&witness[0]).ok()?;
            if ScriptBuf::new_p2wpkh(&key.wpubkey_hash()) != *script
                || signature.sighash_type != EcdsaSighashType::All
            {
                return None;
            }
            let hash = cache
                .p2wpkh_signature_hash(0, script, Amount::ZERO, EcdsaSighashType::All)
                .ok()?;
            let digest = Message::from_digest(hash.to_byte_array());
            secp.verify_ecdsa(&digest, &signature.signature, &key.0)
                .ok()
        } else {
            let key = XOnlyPublicKey::from_slice(script.as_bytes().get(2..)?).ok()?;
            let signature = bitcoin::taproot::Signature::from_slice(&witness[0]).ok()?;
            // The default type has only the 64-byte form (BIP341).
            if !matches!(
                (witness[0].len(), signature.sighash_type),
                (64, TapSighashType::Default) | (65, TapSighashType::All)
            ) {
                return None;
            }
            let hash = cache
                .taproot_key_spend_signature_hash(
                    0,
                    &Prevouts::All(&to_spend.output),
                    signature.sighash_type,
                )
                .ok()?;
            let digest = Message::from_digest(hash.to_byte_array());
            secp.verify_schnorr(&signature.signature, &digest, &key)
                .ok()
        }
    };
    match (script.is_p2tr(), witness.len()) {
        // An uncompressed key is unusual but allowed by the format.
        (false, 2) if witness[1].len() == 65 => Unsupported,
        (false, 2) | (true, 1) => verify().map_or(Invalid, |()| Valid),
        // A script path, which could be anything.
        (true, 2..) => Unsupported,
        _ => Invalid,
    }
}

#[cfg(test)]
#[path = "message_proof_tests.rs"]
mod tests;
