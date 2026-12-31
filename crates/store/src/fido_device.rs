//! Offline USB FIDO2 hmac-secret for explicit enrollment and unlock only.
//! No device selection by trial PIN, retry, polling or software fallback.
use crate::{Error, ErrorKind, Result};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use zeroize::Zeroizing;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod native;
#[cfg(any(windows, test))]
mod webauthn;
#[cfg(windows)]
mod windows;

/// Windows Security owns the verification prompt. Never send a placeholder
/// PIN, silently switch methods, or interpret a missing factor as consent.
#[derive(Clone, Copy)]
pub struct Verification<'a> {
    method: Method<'a>,
    cancelled: Option<&'a dyn Fn() -> bool>,
}

#[derive(Clone, Copy)]
enum Method<'a> {
    Pin(&'a str),
    #[cfg(windows)]
    Windows,
}

enum DeviceAuth {
    Pin(Zeroizing<[u8; 64]>),
    #[cfg(windows)]
    Windows,
}

impl<'a> Verification<'a> {
    pub fn pin(pin: &'a str) -> Self {
        Self {
            method: Method::Pin(pin),
            cancelled: None,
        }
    }
    #[cfg(windows)]
    pub fn windows() -> Self {
        Self {
            method: Method::Windows,
            cancelled: None,
        }
    }
    pub fn until(mut self, cancelled: &'a dyn Fn() -> bool) -> Self {
        self.cancelled = Some(cancelled);
        self
    }

    // Only the device operation leaves the daemon thread. Neither the book,
    // passphrase nor the management plan can be accessed by a late completion.
    fn run<T: Send + 'static>(
        self,
        operation: impl FnOnce(DeviceAuth, &AtomicBool) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let auth = match self.method {
            Method::Pin(pin) => DeviceAuth::Pin(pin_bytes(pin)?),
            #[cfg(windows)]
            Method::Windows => DeviceAuth::Windows,
        };
        let Some(cancelled) = self.cancelled else {
            return operation(auth, &AtomicBool::new(false));
        };
        if cancelled() {
            return Err(failed());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("security-key".into())
            .spawn(move || {
                if !flag.load(Ordering::Acquire) {
                    let _ = send.send(operation(auth, &flag));
                }
            })
            .map_err(|_| unavailable())?;
        loop {
            let result = receive.recv_timeout(std::time::Duration::from_millis(15));
            if cancelled() {
                // A native call can outlive us. Drop its reply channel and
                // prevent enrollment from starting a follow-up assertion.
                stop.store(true, Ordering::Release);
                return Err(failed());
            }
            match result {
                Ok(value) => return value,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(failed()),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        }
    }
}

const PUBLIC_KEY_LEN: usize = 64; // libfido2 ES256 x || y
const MAX_ID_LEN: usize = 1023; // WebAuthn credential ID limit

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Primary,
    Backup,
}

fn failed() -> Error {
    Error::new(
        ErrorKind::UnlockFailed,
        "Security key verification failed. Check the key and PIN before retrying.",
    )
}

fn unavailable() -> Error {
    Error::new(
        ErrorKind::SecretStoreUnavailable,
        if cfg!(windows) {
            "USB security keys require Windows WebAuthn API version 6 or later."
        } else {
            "USB security key support requires a compatible libfido2 installation."
        },
    )
}

fn pin_bytes(pin: &str) -> Result<Zeroizing<[u8; 64]>> {
    // CTAP PINs contain at least four Unicode code points and at most
    // 63 UTF-8 bytes. Never truncate, trim, or pass NULL for a missing PIN.
    if pin.len() > 63 || pin.contains('\0') || pin.chars().count() < 4 {
        return Err(Error::new(
            ErrorKind::Validation,
            "Invalid security key PIN.",
        ));
    }
    let mut buffer = Zeroizing::new([0; 64]);
    buffer[..pin.len()].copy_from_slice(pin.as_bytes());
    Ok(buffer)
}

fn split_credential(credential: &[u8]) -> Result<(&[u8], &[u8])> {
    if !(PUBLIC_KEY_LEN + 1..=PUBLIC_KEY_LEN + MAX_ID_LEN).contains(&credential.len()) {
        return Err(failed());
    }
    Ok(credential.split_at(PUBLIC_KEY_LEN))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn with_device<T>(
    pin: &[u8; 64],
    operation: impl FnOnce(&native::Device<'_>, &std::ffi::CStr) -> Result<T>,
) -> Result<T> {
    // Refuse concurrent PIN attempts instead of queueing another one behind
    // a touch prompt. Some libfido2 builds also have global log settings.
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = BUSY
        .try_lock()
        .map_err(|_| Error::new(ErrorKind::InteractionRequired, "Security key is busy."))?;
    let pin = std::ffi::CStr::from_bytes_until_nul(pin).map_err(|_| failed())?;
    operation(&native::Device::open()?, pin)
}

/// Create a credential and prove possession before returning metadata.
pub fn enroll(
    verification: Verification<'_>,
    salt: &[u8; 32],
) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
    enroll_excluding(verification, &[], salt)
}

type Credential<'a> = (&'a [u8], &'a [u8]);

/// A replacement needs exclusion of the retiring device as well as the
/// retained one. Put the retained credential first for the paired assertion.
pub fn enroll_excluding(
    verification: Verification<'_>,
    credentials: &[&[u8]],
    salt: &[u8; 32],
) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
    if credentials.len() > 2 {
        return Err(failed());
    }
    let credentials = credentials
        .iter()
        .map(|c| {
            split_credential(c)?;
            Ok(c.to_vec())
        })
        .collect::<Result<Vec<_>>>()?;
    let salt = *salt;
    verification.run(move |auth, stop| {
        let exclude = credentials
            .iter()
            .map(|c| split_credential(c))
            .collect::<Result<Vec<_>>>()?;
        let result = match auth {
            #[cfg(windows)]
            DeviceAuth::Windows => windows::enroll(&exclude, &salt, stop),
            DeviceAuth::Pin(pin) => {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                {
                    with_device(&pin, |device, pin| {
                        device.enroll(pin, &salt, &exclude, stop)
                    })
                }
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                {
                    let _ = (pin, &exclude, salt, stop);
                    Err(unavailable())
                }
            }
        }?;
        let (key, id) = split_credential(&result.0)?;
        if exclude.iter().any(|&(k, i)| k == key || i == id) {
            return Err(failed());
        }
        Ok(result)
    })
}

/// One device, one assertion. Never try the PIN again to select a key.
pub fn derive_one_of(
    verification: Verification<'_>,
    credential: &[u8],
    backup: Option<&[u8]>,
    salt: &[u8; 32],
) -> Result<(Slot, Zeroizing<[u8; 32]>)> {
    split_credential(credential)?;
    backup.map(split_credential).transpose()?;
    let credential = credential.to_vec();
    let backup = backup.map(<[u8]>::to_vec);
    let salt = *salt;
    verification.run(move |auth, _| {
        let credential = split_credential(&credential)?;
        let backup = backup.as_deref().map(split_credential).transpose()?;
        match auth {
            #[cfg(windows)]
            DeviceAuth::Windows => windows::assert(credential, backup, &salt),
            DeviceAuth::Pin(pin) => {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                {
                    with_device(&pin, |device, pin| {
                        device.assert(pin, credential, backup, &salt)
                    })
                }
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                {
                    let _ = (pin, credential, backup, salt);
                    Err(unavailable())
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_discards_late_device_success() {
        let (start, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let cancelled = || started.try_recv().is_ok();
        let result = Verification::pin("1234")
            .until(&cancelled)
            .run(move |_, stop| {
                start.send(()).unwrap();
                wait.recv().unwrap();
                done.send(stop.load(Ordering::Acquire)).unwrap();
                Ok(Zeroizing::new([1u8; 32]))
            });
        assert!(result.is_err());
        release.send(()).unwrap();
        assert!(finished.recv().unwrap());
        assert!(Verification::pin("1234")
            .until(&|| true)
            .run::<()>(|_, _| panic!())
            .is_err());
    }

    #[test]
    fn rejects_bad_inputs_before_discovery_without_echoing_them() {
        for pin in ["", "abc", "éé", "1234\0hidden", &"x".repeat(64)] {
            let error = pin_bytes(pin).unwrap_err();
            assert_eq!(error.code, "validation");
            if !pin.is_empty() {
                assert!(!format!("{error:?}").contains(pin));
            }
        }
        assert_eq!(&pin_bytes(" 123 ").unwrap()[..6], b" 123 \0");
        for len in [0, PUBLIC_KEY_LEN, PUBLIC_KEY_LEN + MAX_ID_LEN + 1] {
            assert!(split_credential(&vec![1; len]).is_err());
        }
    }
}
