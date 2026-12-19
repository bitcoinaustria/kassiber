//! A fresh Bitcoin Signed Message challenge for one policy key. Never
//! construct a transaction or write the proof to the signers journal.
use super::*;

pub(super) fn check(conn: &Connection, args: &Value) -> Result<Value> {
    let roster = Roster::load(conn, args["wallet"].as_str().ok_or_else(invalid)?)?;
    let fp = args["fingerprint"].as_str().ok_or_else(invalid)?;
    if args["policy"] != roster.policy || !roster.names.contains_key(fp) {
        return Err(stale());
    }
    let (_, keys) = policy(&roster.branches[0], 0)?;
    let Some(DescriptorPublicKey::XPub(x)) = keys
        .into_iter()
        .find(|k| k.master_fingerprint().to_string() == fp)
    else {
        return Err(unsupported());
    };
    let (_, path) = x.origin.ok_or_else(unsupported)?;
    if x.xkey.depth as usize != path.len() || path.is_empty() {
        return Err(unsupported());
    }
    let child = x
        .xkey
        .derive_pub(
            &bitcoin::secp256k1::Secp256k1::verification_only(),
            &[ChildNumber::Normal { index: 0 }; 2],
        )
        .map_err(|_| unsupported())?;
    let fields = args.as_object().ok_or_else(invalid)?;
    let nonce = match fields.len() {
        4 => {
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).map_err(|_| unsupported())?;
            format!("{:032x}", u128::from_be_bytes(random))
        }
        6 => args["nonce"]
            .as_str()
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(invalid)?
            .to_owned(),
        _ => return Err(invalid()),
    };
    let message = format!(
        "Kassiber signer test only | {} | {} | {fp} | {nonce}",
        roster.network, roster.policy
    );
    let mut out =
        json!({"wallet":roster.wallet,"policy":roster.policy,"fingerprint":fp,"nonce":nonce});
    let account = json!({"fingerprint":fp,"path":path.to_string(),"key":x.xkey.to_string()});
    let usb = roster.branches[0].starts_with("wpkh(")
        && roster.network != "regtest"
        && setup::key(&account, roster.network == "main", false).is_ok();
    if fields.len() == 4 {
        out["path"] = json!(format!("m/{path}/0/0"));
        out["message"] = json!(message);
        out["usb"] = json!(usb);
    } else if usb && args["device"] == true {
        let network = bdk_state::network(&roster.network)?;
        let address = Address::p2wpkh(&bitcoin::CompressedPublicKey(child.public_key), network);
        out["device"] = json!({"network":roster.network,"branch":0,"index":0,"total":1,"device_display":true,
            "address":address.to_string(),"accounts":{(fp):account},
            "policy":roster.branches[0].split('#').next().ok_or_else(unsupported)?.replace("/0/*","/<0;1>/*")});
    } else {
        let proof = args["signature"].as_str().ok_or_else(invalid)?;
        if setup::recover_message(&message, proof, false)?.inner != child.public_key {
            return Err(invalid());
        }
        out["verified"] = json!(true);
    }
    Ok(out)
}
