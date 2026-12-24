use super::*;
use bitcoin::{
    hashes::sha256,
    key::{Keypair, TapTweak},
    secp256k1::{Secp256k1, SecretKey},
    KnownHrp, PrivateKey, PublicKey,
};

fn answer(address: &str, message: &str, signature: &str) -> String {
    execute(&json!({"address": address, "message": message, "signature": signature})).unwrap()
        ["result"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn spaced(text: &str, every: usize) -> String {
    text.as_bytes()
        .chunks(every)
        .map(|part| std::str::from_utf8(part).unwrap())
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// The vectors of BIP322 itself, on what this check covers, what it leaves
/// open and what the BIP calls wrong.
#[test]
fn the_official_vectors_are_valid_open_or_refused_as_the_bip_says() {
    let vectors: Value =
        serde_json::from_str(include_str!("../tests/vectors/bip322.json")).unwrap();
    for hashes in vectors["message_hashes"].as_array().unwrap() {
        let script = hashes["address"]
            .as_str()
            .unwrap()
            .parse::<Address<NetworkUnchecked>>()
            .unwrap()
            .assume_checked()
            .script_pubkey();
        let (spend, sign) = virtual_spend(&script, hashes["message"].as_str().unwrap());
        assert_eq!(spend.compute_txid().to_string(), hashes["to_spend"]);
        assert_eq!(sign.compute_txid().to_string(), hashes["to_sign"]);
    }
    let signatures = vectors["signatures"].as_array().unwrap();
    let mut valid = 0;
    for vector in signatures {
        let text = |key: &str| vector[key].as_str().unwrap();
        let result = answer(text("address"), text("message"), text("signature"));
        let case = text("case");
        match text("expected") {
            "never valid" => assert_ne!(result, "valid", "{case}"),
            expected => assert_eq!(result, expected, "{case}"),
        }
        if result == "valid" {
            valid += 1;
            // In the message every character counts, spaces included.
            for message in [format!("{} ", text("message")), "other".into()] {
                let changed = answer(text("address"), &message, text("signature"));
                assert_eq!(changed, "invalid", "{case}");
            }
            // In the other two, breaks from a mail or an address in groups do not.
            let (address, signature) = (spaced(text("address"), 4), spaced(text("signature"), 76));
            assert_eq!(answer(&address, text("message"), &signature), "valid");
        }
    }
    assert_eq!(valid, 7);
}

/// BIP341 allows one encoding of the default type; spelling it out makes the
/// same signature invalid in a transaction, and so here.
#[test]
fn a_taproot_signature_may_not_spell_out_the_default_type() {
    let address = "bc1pss0zhytly75awhm6x2hhvd5lnzv3vssgrf9axfheq8ldyzn88ges79fler";
    let message = "No prefix fallback";
    let official =
        "AUCJYOwOjxYAvatTAGYaVlNXBVyFuc4MwNQkOuK2tl8xhfKDONd0NjfYyNSYcRqeCp8hsAnCEPHAVEkO9h6vbQ/R";
    assert_eq!(answer(address, message, official), "valid");
    let mut raw = STANDARD.decode(official).unwrap();
    raw[1] = 65;
    raw.push(0);
    assert_eq!(answer(address, message, &STANDARD.encode(raw)), "invalid");
}

/// A classic signature fits exactly the addresses of the key that made it,
/// whichever of the two header conventions the signer uses.
#[test]
fn a_classic_signature_fits_only_its_own_keys_addresses() {
    let secp = Secp256k1::new();
    let secret = SecretKey::from_slice(&sha256::Hash::hash(b"test key").to_byte_array()).unwrap();
    let other = SecretKey::from_slice(&sha256::Hash::hash(b"other key").to_byte_array()).unwrap();
    let network = bitcoin::Network::Bitcoin;
    let addresses = |secret: SecretKey| {
        let key = PublicKey::new(secret.public_key(&secp));
        let compressed = CompressedPublicKey(key.inner);
        [
            Address::p2pkh(key, network),
            Address::p2shwpkh(&compressed, network),
            Address::p2wpkh(&compressed, network),
        ]
    };
    let message = "Zahlung für Jänner\nzweite Zeile";
    let sign = |compressed: bool| {
        let digest = Message::from_digest(signed_msg_hash(message).to_byte_array());
        let signature = secp.sign_ecdsa_recoverable(&digest, &secret);
        MessageSignature::new(signature, compressed).serialize()
    };
    let raw = sign(true);
    for (own, foreign) in addresses(secret).iter().zip(&addresses(other)) {
        // Electrum's header, then BIP137's for wrapped and native SegWit.
        for header in [0, 4, 8] {
            let mut raw = raw;
            raw[0] += header;
            let signature = STANDARD.encode(raw);
            assert_eq!(answer(&own.to_string(), message, &signature), "valid");
            assert_eq!(
                answer(&own.to_string(), "Zahlung für Jänner", &signature),
                "invalid"
            );
            assert_eq!(answer(&foreign.to_string(), message, &signature), "invalid");
        }
    }
    // An uncompressed key has only its legacy address.
    let old = PrivateKey::new_uncompressed(secret, network).public_key(&secp);
    let signature = STANDARD.encode(sign(false));
    assert_eq!(
        answer(
            &Address::p2pkh(old, network).to_string(),
            message,
            &signature
        ),
        "valid"
    );
    for own in addresses(secret) {
        assert_eq!(answer(&own.to_string(), message, &signature), "invalid");
    }
    // The classic format has no rule for Taproot.
    let (internal, _) = Keypair::from_secret_key(&secp, &secret)
        .tap_tweak(&secp, None)
        .to_keypair()
        .x_only_public_key();
    let taproot = Address::p2tr_tweaked(
        bitcoin::key::TweakedPublicKey::dangerous_assume_tweaked(internal),
        KnownHrp::Mainnet,
    );
    let signature = STANDARD.encode(raw);
    assert_eq!(
        answer(&taproot.to_string(), message, &signature),
        "unsupported"
    );
}

#[test]
fn incomplete_requests_are_refused_and_nothing_else_is_accepted() {
    let address = "bc1q9vza2e8x573nczrlzms0wvx3gsqjx7vavgkx0l";
    for args in [
        json!({}),
        json!({"address": address, "message": "m"}),
        json!({"address": address, "message": "m", "signature": " "}),
        json!({"address": address, "message": "m", "signature": "AA==", "wallet": "w"}),
        json!({"address": address, "message": "m".repeat(MESSAGE_LIMIT + 1), "signature": "AA=="}),
    ] {
        assert_eq!(execute(&args).unwrap_err().code, "validation");
    }
    let wrong = json!({"address": "bc1qwrong", "message": "", "signature": "AA=="});
    assert_eq!(execute(&wrong).unwrap_err().code, "invalid_address");
    // An empty message is a message.
    assert_eq!(answer(address, "", "AA=="), "invalid");
    // Damaged is not the same as unknown, whatever the address.
    for address in [address, "1MZPxUBqc5DS3RTC8WTh1VYxJp65AHG5X"] {
        for damaged in ["hello", "AkcwRAI", "AA=", "H/8="] {
            assert_eq!(answer(address, "m", damaged), "invalid", "{damaged}");
        }
    }
}
