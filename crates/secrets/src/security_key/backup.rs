//! An additional credential wraps the existing printable factor. Neither the
//! SQLCipher input nor the first registration changes. Both credentials use
//! the set's salt so one CTAP allow list can select the attached device.
use super::*;
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305,
};
use fido_device::Slot;

pub(super) const BACKUP: &str = "backup_v1";

/// Display hint only, without contacting any authenticator.
pub fn has_backup(root: &Path) -> bool {
    settings(root)
        .and_then(|path| kassiber_paths::load_settings(&path))
        .is_ok_and(|settings| settings.get(SETTING).and_then(|v| v.get(BACKUP)).is_some())
}

fn context(primary: &Registration, backup: &[u8]) -> Vec<u8> {
    let mut aad = b"kassiber.fido2.backup.v1".to_vec();
    aad.extend_from_slice(&primary.salt);
    aad.extend_from_slice(&(primary.credential.len() as u32).to_be_bytes());
    aad.extend_from_slice(&primary.credential);
    aad.extend_from_slice(backup);
    aad
}

fn unwrap_code(
    primary: &Registration,
    backup: &[u8],
    secret: &[u8; 32],
    value: &Value,
) -> Result<Zeroizing<Vec<u8>>> {
    let nonce: [u8; 24] = serde_json::from_value(value["nonce"].clone()).map_err(|_| invalid())?;
    let data = value["ciphertext"]
        .as_array()
        .filter(|data| data.len() == PREFIX.len() + 64 + 16)
        .ok_or_else(invalid)?;
    let ciphertext: Vec<u8> =
        serde_json::from_value(Value::Array(data.clone())).map_err(|_| invalid())?;
    XChaCha20Poly1305::new(secret.into())
        .decrypt(
            (&nonce).into(),
            Payload {
                msg: &ciphertext,
                aad: &context(primary, backup),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| invalid())
}

pub(super) fn unlock_with(
    value: &Value,
    pass: &str,
    derive: impl FnOnce(&[u8], Option<&[u8]>, &[u8; 32]) -> Result<(Slot, Zeroizing<[u8; 32]>)>,
) -> Result<Passphrase> {
    let primary = Registration::from_json(value)?;
    let backup = value
        .get(BACKUP)
        .map(Registration::credential)
        .transpose()?;
    let (slot, secret) = derive(&primary.credential, backup.as_deref(), &primary.salt)?;
    match slot {
        Slot::Primary => recovery(pass, &encode(&secret)),
        Slot::Backup => {
            let code = unwrap_code(
                &primary,
                &backup.ok_or_else(invalid)?,
                &secret,
                &value[BACKUP],
            )?;
            recovery(pass, std::str::from_utf8(&code).map_err(|_| invalid())?)
        }
    }
}

pub(super) fn wrap(
    primary: &Registration,
    credential: &[u8],
    secret: &[u8; 32],
    code: &str,
) -> Result<Value> {
    let mut nonce = [0; 24];
    getrandom::fill(&mut nonce)
        .map_err(|_| AppError::new("internal_error", "OS randomness unavailable"))?;
    let ciphertext = XChaCha20Poly1305::new(secret.into())
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: code.as_bytes(),
                aad: &context(primary, credential),
            },
        )
        .map_err(|_| invalid())?;
    let wrapped = json!({"credential":credential, "nonce":nonce, "ciphertext":ciphertext});
    if unwrap_code(primary, credential, secret, &wrapped)?.as_slice() != code.as_bytes() {
        return Err(invalid());
    }

    Ok(wrapped)
}

#[cfg(test)]
mod tests {
    use super::manager::fixtures::add_with;
    use super::*;
    use kassiber_store::{verify_passphrase, Book};

    fn primary() -> Registration {
        Registration {
            credential: vec![4; 96],
            salt: [12; 32],
        }
    }

    fn simulated(value: &Value, pass: &str, slot: Slot, secret: u8) -> Result<Passphrase> {
        unlock_with(value, pass, |_, _, _| {
            Ok((slot, Zeroizing::new([secret; 32])))
        })
    }

    #[test]
    fn both_devices_and_original_recovery_open_the_same_encrypted_book() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let ns = OwnerNamespace::isolated(tmp.path().join("owners"));
        let pass = "test book phrase: 🗝️ ";
        let code = encode(&[17; 32]);
        let current = recovery(pass, &code).unwrap();
        drop(Book::create(&data, Some(pass)).unwrap());
        rotate(&ns, &data, pass, current.expose(), Some(&primary()), None).unwrap();
        let file = settings(&data).unwrap();
        let original = kassiber_paths::load_settings(&file).unwrap()[SETTING].clone();
        assert!(!has_backup(&data));
        assert_eq!(
            simulated(&original, pass, Slot::Primary, 17)
                .unwrap()
                .expose(),
            current.expose()
        );
        assert!(simulated(&original, pass, Slot::Backup, 19).is_err());
        add_with(&data, current.expose(), |first| {
            assert_eq!(first.credential, primary().credential);
            assert_eq!(first.salt, primary().salt);
            Ok((vec![5; 96], Zeroizing::new([19; 32])))
        })
        .unwrap();
        assert!(has_backup(&data));
        assert!(add_with(&data, current.expose(), |_| panic!(
            "never enroll a third key"
        ))
        .is_err());
        let serialized = std::fs::read_to_string(&file).unwrap();
        assert!(!serialized.contains(code.as_str()) && !serialized.contains(pass));
        let pair = kassiber_paths::load_settings(&file).unwrap()[SETTING].clone();
        assert_eq!(pair["credential"], original["credential"]);
        assert_eq!(pair["salt"], original["salt"]);
        for key in [
            simulated(&pair, pass, Slot::Primary, 17).unwrap(),
            simulated(&pair, pass, Slot::Backup, 19).unwrap(),
            recovery(pass, &code).unwrap(),
        ] {
            assert_eq!(key.expose(), current.expose());
            assert!(verify_passphrase(&data, key.expose()).unwrap());
        }
        let wrong = simulated(&pair, "wrong", Slot::Backup, 19).unwrap();
        assert!(!verify_passphrase(&data, wrong.expose()).unwrap());
        assert!(!verify_passphrase(&data, pass).unwrap());
        assert!(simulated(&pair, pass, Slot::Backup, 20).is_err());
        for path in [
            "/credential/0",
            "/salt/0",
            "/backup_v1/credential/0",
            "/backup_v1/ciphertext/0",
            "/backup_v1/nonce/0",
        ] {
            let mut changed = pair.clone();
            let byte = changed.pointer_mut(path).unwrap();
            *byte = json!(byte.as_u64().unwrap() ^ 1);
            assert!(
                simulated(&changed, pass, Slot::Backup, 19).is_err(),
                "{path}"
            );
        }
        stage(&file, None).unwrap();
        let staged = kassiber_paths::load_settings(&file).unwrap()[PENDING].clone();
        let backup = simulated(&staged, pass, Slot::Backup, 19).unwrap();
        rotate(&ns, &data, backup.expose(), "new passphrase", None, None).unwrap();
        assert!(!has_backup(&data) && !configured(&data) && !pending(&data));
        assert!(verify_passphrase(&data, "new passphrase").unwrap());
        assert!(!verify_passphrase(&data, current.expose()).unwrap());
    }

    #[test]
    fn stale_or_failed_registration_does_not_replace_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        let file = settings(data).unwrap();
        let key = recovery("test passphrase", &encode(&[17; 32])).unwrap();
        publish(&file, Some(&primary())).unwrap();
        assert!(add_with(data, key.expose(), |_| Err(invalid())).is_err());
        assert_eq!(
            kassiber_paths::load_settings(&file).unwrap()[SETTING],
            primary().public()
        );
        assert!(add_with(data, key.expose(), |_| {
            stage(&file, None).unwrap();
            Ok((vec![5; 96], Zeroizing::new([19; 32])))
        })
        .is_err());
        assert!(pending(data) && !has_backup(data));
        assert_eq!(
            kassiber_paths::load_settings(&file).unwrap()[PENDING],
            primary().public()
        );
        assert!(add_with(data, key.expose(), |_| panic!("pending transition")).is_err());
    }
}
