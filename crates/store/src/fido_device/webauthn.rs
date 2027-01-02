//! Windows returns raw authenticator data. Keep decoding and signature
//! verification independent of Win32 so fixtures run on every host.
use super::{failed, Credential, Result, Slot, MAX_ID_LEN};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
use sha2::{Digest, Sha256};

pub(super) const RP: &str = "db.kassiber.invalid";

pub(super) fn client_data(create: bool, challenge: &[u8; 32]) -> Vec<u8> {
    let action = if create { "create" } else { "get" };
    let challenge = URL_SAFE_NO_PAD.encode(challenge);
    format!(r#"{{"type":"webauthn.{action}","challenge":"{challenge}","origin":"https://{RP}"}}"#)
        .into_bytes()
}

fn validate(data: &[u8], registration: bool) -> Result<()> {
    // RP hash, UP, UV, single-device credential (neither BE nor BS), AT.
    let flags = if registration { 0x45 } else { 0x05 };
    if data.len() < 37
        || data[..32] != Sha256::digest(RP).as_slice()[..]
        || data[32] & 0x5d != flags
    {
        return Err(failed());
    }
    Ok(())
}

pub(super) fn registration(data: &[u8], id: &[u8]) -> Result<Vec<u8>> {
    validate(data, true)?;
    // Skip the counter and AAGUID. The ID in the signed data must match
    // the one Windows returned alongside it.
    if !(1..=MAX_ID_LEN).contains(&id.len())
        || data.len() < 55 + id.len()
        || data[53..55] != (id.len() as u16).to_be_bytes()
        || data[55..55 + id.len()] != *id
    {
        return Err(failed());
    }
    // CTAP canonical COSE EC2, ES256, P-256, x and y. No private parameters.
    let mut d = minicbor::Decoder::new(&data[55 + id.len()..]);
    if d.map().ok() != Some(Some(5)) {
        return Err(failed());
    }
    for n in [1, 2, 3, -7, -1, 1, -2] {
        if d.i32().ok() != Some(n) {
            return Err(failed());
        }
    }
    let x = d.bytes().map_err(|_| failed())?;
    if d.i32().ok() != Some(-3) {
        return Err(failed());
    }
    let y = d.bytes().map_err(|_| failed())?;
    if x.len() != 32 || y.len() != 32 {
        return Err(failed());
    }
    let credential = [x, y, id].concat();
    public_key(&credential[..64])?;
    Ok(credential)
}

fn public_key(xy: &[u8]) -> Result<VerifyingKey> {
    VerifyingKey::from_sec1_bytes(&[&[4u8][..], xy].concat()).map_err(|_| failed())
}

pub(super) fn verify(
    primary: Credential<'_>,
    backup: Option<Credential<'_>>,
    id: &[u8],
    client: &[u8],
    data: &[u8],
    signature: &[u8],
) -> Result<Slot> {
    validate(data, false)?;
    let (slot, xy) = if id == primary.1 {
        (Slot::Primary, primary.0)
    } else if let Some((key, _)) = backup.filter(|(_, other)| *other == id) {
        (Slot::Backup, key)
    } else {
        return Err(failed());
    };
    let signed = [data, Sha256::digest(client).as_slice()].concat();
    let signature = Signature::from_der(signature).map_err(|_| failed())?;
    public_key(xy)?
        .verify(&signed, &signature)
        .map_err(|_| failed())?;
    Ok(slot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Signer, SigningKey};

    #[test]
    fn windows_registration_requires_verified_single_device_es256() {
        let sk = SigningKey::from_slice(&[21; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(false);
        let mut data = Sha256::digest(RP).to_vec();
        data.push(0x45);
        data.extend([0; 20]);
        data.extend([0, 2, 17, 18, 0xa5, 1, 2, 3, 0x26, 0x20, 1, 0x21, 0x58, 32]);
        data.extend_from_slice(pk.x().unwrap());
        data.extend([0x22, 0x58, 32]);
        data.extend_from_slice(pk.y().unwrap());
        let id = [17, 18];
        assert_eq!(
            registration(&data, &id).unwrap(),
            [&pk.as_bytes()[1..], &id].concat()
        );
        for len in 0..data.len() {
            assert!(registration(&data[..len], &id).is_err());
        }
        for i in [0, 32, 53, 55, 61, 63, 65] {
            let mut bad = data.clone();
            bad[i] ^= 1;
            assert!(registration(&bad, &id).is_err());
        }
    }

    #[test]
    fn windows_verifies_signature_with_the_selected_key_and_fresh_challenge() {
        let sk = SigningKey::from_slice(&[22; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(false);
        let spare = (&pk.as_bytes()[1..], b"second".as_slice());
        let first = (&[3; 64][..], b"first".as_slice());
        let client = client_data(false, &[10; 32]);
        let mut data = Sha256::digest(RP).to_vec();
        data.extend([5, 0, 0, 0, 0]);
        let sign =
            |d: &[u8]| -> Signature { sk.sign(&[d, Sha256::digest(&client).as_slice()].concat()) };
        let sig = sign(&data).to_der();
        let check =
            |id: &[u8], c: &[u8], d: &[u8], sig: &[u8]| verify(first, Some(spare), id, c, d, sig);
        assert_eq!(
            check(spare.1, &client, &data, sig.as_bytes()).unwrap(),
            Slot::Backup
        );
        for id in [first.1, b"", b"third"] {
            assert!(check(id, &client, &data, sig.as_bytes()).is_err());
        }
        assert!(check(
            spare.1,
            &client_data(false, &[11; 32]),
            &data,
            sig.as_bytes()
        )
        .is_err());
        assert!(check(
            spare.1,
            &client_data(true, &[10; 32]),
            &data,
            sig.as_bytes()
        )
        .is_err());
        for flag in [0x01, 0x04, 0x0d, 0x15, 0x45] {
            data[32] = flag;
            assert!(check(spare.1, &client, &data, sign(&data).to_der().as_bytes()).is_err());
        }
    }
}
