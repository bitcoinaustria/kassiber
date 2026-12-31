//! Per-database FIDO2. SQLCipher's own salted KDF takes a versioned,
//! unambiguous pair. This keeps emergency recovery possible with stock
//! SQLCipher, even without Kassiber, the device or the public settings file.
use crate::{policy, service::storage_error, Passphrase, MAX_PASSPHRASE_BYTES};
use kassiber_envelope::AppError;
use kassiber_ownership::{OwnerKind, OwnerNamespace};
use kassiber_paths::{Context, Error, ErrorKind};
use kassiber_store::{encryption, fido_device, layout};
use serde_json::{json, Value};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub use fido_device::Verification;
mod backup;
pub use backup::has_backup;
pub mod manager;

type Result<T> = std::result::Result<T, AppError>;
pub(crate) const SETTING: &str = "fido2_v1";
const PENDING: &str = "fido2_transition";
const PREFIX: &str = "KSK1-";

fn settings(root: &Path) -> kassiber_paths::Result<PathBuf> {
    Ok(Context::from_env()?
        .state_root_for_data(root)?
        .join("config/settings.json"))
}

/// A hint for the lock screen only. SQLCipher enforces the actual key, even
/// when this public credential is removed or replaced.
pub fn configured(root: &Path) -> bool {
    settings(root)
        .and_then(|path| kassiber_paths::load_settings(&path))
        .is_ok_and(|settings| settings.contains_key(SETTING))
}

/// An interrupted rekey can leave either credential valid. The registration
/// is available for an explicit attempt, but cannot make a PIN mandatory.
pub fn pending(root: &Path) -> bool {
    settings(root)
        .and_then(|path| kassiber_paths::load_settings(&path))
        .is_ok_and(|settings| settings.contains_key(PENDING) && !settings.contains_key(SETTING))
}

fn invalid() -> AppError {
    AppError::new(
        "security_key_invalid",
        "Check the recovery code or security key registration.",
    )
}

fn encode(secret: &[u8; 32]) -> Zeroizing<String> {
    let mut code = Zeroizing::new(String::with_capacity(PREFIX.len() + 64));
    code.push_str(PREFIX);
    for b in secret {
        write!(code, "{b:02x}").expect("write to string");
    }
    code
}

fn valid(code: &str) -> bool {
    code.strip_prefix(PREFIX).is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub fn protected(key: &str) -> bool {
    key.split_once(':')
        .is_some_and(|(code, pass)| valid(code) && !pass.is_empty())
}

pub fn recovery(pass: &str, code: &str) -> Result<Passphrase> {
    if !valid(code)
        || pass.is_empty()
        || pass.contains('\0')
        || pass.len() > MAX_PASSPHRASE_BYTES - code.len() - 1
    {
        return Err(invalid());
    }
    Passphrase::new(Zeroizing::new(format!("{code}:{pass}"))).map_err(storage_error)
}

/// Re-check a typed passphrase against SQLCipher inside an already unlocked
/// session. Never call this for a cold unlock or a change of security key.
pub fn session_key(session: &str, pass: &str) -> Result<Passphrase> {
    let (code, _) = session
        .split_once(':')
        .filter(|(s, _)| valid(s))
        .ok_or_else(invalid)?;
    recovery(pass, code)
}

struct Registration {
    credential: Vec<u8>,
    salt: [u8; 32],
}

impl Registration {
    fn from_json(value: &Value) -> Result<Self> {
        Ok(Self {
            credential: Self::credential(value)?,
            salt: serde_json::from_value(value["salt"].clone()).map_err(|_| invalid())?,
        })
    }

    fn credential(value: &Value) -> Result<Vec<u8>> {
        let bytes = value["credential"]
            .as_array()
            .filter(|v| (65..=1087).contains(&v.len()))
            .ok_or_else(invalid)?;
        bytes
            .iter()
            .map(|b| {
                b.as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(invalid)
            })
            .collect()
    }

    fn public(&self) -> Value {
        json!({"credential":self.credential, "salt":self.salt})
    }
}

pub fn rotating(root: &Path) -> bool {
    settings(root)
        .and_then(|path| kassiber_paths::load_settings(&path))
        .is_ok_and(|s| {
            s.get(PENDING)
                .and_then(|v| v.get(manager::PREVIOUS))
                .is_some()
        })
}

pub fn unlock(
    root: &Path,
    pass: &str,
    verification: Verification<'_>,
    previous: bool,
) -> Result<Passphrase> {
    let file = settings(root).map_err(storage_error)?;
    let settings = kassiber_paths::load_settings(&file).map_err(storage_error)?;
    let value = settings
        .get(SETTING)
        .or_else(|| settings.get(PENDING))
        .ok_or_else(invalid)?;
    let value = if previous {
        value.get(manager::PREVIOUS).ok_or_else(invalid)?
    } else {
        value
    };
    backup::unlock_with(value, pass, |primary, backup, salt| {
        fido_device::derive_one_of(verification, primary, backup, salt).map_err(storage_error)
    })
}

/// Call only after an interactive database prompt. Descriptor and machine
/// input always carries the complete SQLCipher secret and never probes USB.
pub fn prompt(root: &Path, pass: Passphrase) -> Result<Passphrase> {
    if protected(pass.expose()) {
        return Ok(pass);
    }
    let interrupted = pending(root);
    if !interrupted && !configured(root) {
        return Ok(pass);
    }
    let mut previous = false;
    if interrupted {
        let choice = Zeroizing::new(
            rpassword::prompt_password(
                if rotating(root){"Interrupted rotation. Type 'key' for the new registration or recovery, or 'previous' for the old registration: "} else {"Interrupted key change. Enter for passphrase only, or type 'key' for PIN or recovery: "},
            )
            .map_err(|_| AppError::new("interaction_required", "No terminal for key selection."))?,
        );
        if choice.is_empty() {
            return Ok(pass);
        }
        previous = choice.as_str() == "previous" && rotating(root);
        if !previous && choice.as_str() != "key" {
            return Err(invalid());
        }
    }
    #[cfg(windows)]
    let input = "Type 'key' for Windows Security, or press Enter for recovery code: ";
    #[cfg(not(windows))]
    let input = "Security key PIN (leave blank for recovery code): ";
    let answer = Zeroizing::new(rpassword::prompt_password(input).map_err(|_| {
        AppError::new(
            "interaction_required",
            "No terminal for security key selection.",
        )
    })?);
    if answer.is_empty() {
        let code = crate::service::prompt_passphrase("Recovery code: ")?;
        return recovery(pass.expose(), code.expose());
    }
    #[cfg(windows)]
    let verification = match answer.as_str() {
        "key" => Verification::windows(),
        _ => return Err(invalid()),
    };
    #[cfg(not(windows))]
    let verification = {
        eprintln!("Touch your security key.");
        Verification::pin(&answer)
    };
    unlock(root, pass.expose(), verification, previous)
}

#[cfg(test)]
use manager::fixtures::{publish, rotate, stage};
#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_store::{verify_passphrase, Book};

    #[test]
    fn interrupted_removal_keeps_the_public_credential_through_retries() {
        let tmp = tempfile::tempdir().unwrap();
        let file = settings(tmp.path()).unwrap();
        let registration = Registration {
            credential: vec![4; 96],
            salt: [8; 32],
        };
        stage(&file, Some(&registration)).unwrap();
        publish(&file, Some(&registration)).unwrap();
        for _ in 0..2 {
            stage(&file, None).unwrap();
            let metadata = kassiber_paths::load_settings(&file).unwrap();
            assert!(!metadata.contains_key(SETTING));
            assert_eq!(metadata[PENDING], registration.public());
            assert!(pending(tmp.path()));
            assert!(!configured(tmp.path()));
        }
        publish(&file, None).unwrap();
        assert!(!pending(tmp.path()));
        assert!(!kassiber_paths::load_settings(&file)
            .unwrap()
            .contains_key(PENDING));
    }

    #[test]
    fn copied_database_requires_both_inputs_and_backup_keeps_them_after_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let ns = OwnerNamespace::isolated(tmp.path().join("owners"));
        let pass = "don't trim: 🗝️ ";
        drop(Book::create(&data, Some(pass)).unwrap());
        let registration = Registration {
            credential: vec![4; 96],
            salt: [8; 32],
        };
        let code = encode(&[17; 32]);
        let key = recovery(pass, &code).unwrap();
        assert!(rotate(&ns, &data, "wrong", key.expose(), Some(&registration), None).is_err());
        assert!(!configured(&data));
        assert!(verify_passphrase(&data, pass).unwrap());
        rotate(&ns, &data, pass, key.expose(), Some(&registration), None).unwrap();
        let file = settings(&data).unwrap();
        let public = std::fs::read_to_string(&file).unwrap();
        assert!(configured(&data));
        assert!(!public.contains(code.as_str()) && !public.contains(pass));
        let parsed =
            Registration::from_json(&kassiber_paths::load_settings(&file).unwrap()[SETTING])
                .unwrap();
        assert_eq!(parsed.credential, registration.credential);
        assert_eq!(parsed.salt, registration.salt);
        let copy = tmp.path().join("copy");
        std::fs::create_dir(&copy).unwrap();
        encryption::backup_encrypted(
            &data.join("kassiber.sqlite3"),
            &copy.join("kassiber.sqlite3"),
            key.expose(),
        )
        .unwrap();
        for wrong in [
            pass,
            code.as_str(),
            &format!("{}:incorrect", code.as_str()),
            &format!("{}:{pass}", encode(&[18; 32]).as_str()),
        ] {
            assert!(!verify_passphrase(&copy, wrong).unwrap());
        }
        let restored = recovery(pass, &code).unwrap();
        assert!(verify_passphrase(&copy, restored.expose()).unwrap());
        assert_eq!(
            session_key(key.expose(), pass).unwrap().expose(),
            restored.expose()
        );
        rotate(&ns, &data, key.expose(), "different passphrase", None, None).unwrap();
        assert!(!configured(&data));
        assert!(verify_passphrase(&data, "different passphrase").unwrap());
        assert!(!verify_passphrase(&data, key.expose()).unwrap());
        assert!(verify_passphrase(&copy, key.expose()).unwrap());
    }

    #[test]
    fn reject_empty_inputs_malformed_registration_and_unrepresentable_pair() {
        let code = encode(&[0xAA; 32]);
        assert!(recovery("", &code).is_err());
        assert!(recovery("pass", "KSK1-1234").is_err());
        assert!(recovery("pass\0word", &code).is_err());
        assert!(recovery(&"a".repeat(MAX_PASSPHRASE_BYTES), &code).is_err());
        assert!(Registration::from_json(&json!({"credential":[255,0],"salt":1})).is_err());
        assert!(!protected("KSK1-test:pw"));
    }
}
