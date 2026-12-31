use super::{
    failed, unavailable, Error, ErrorKind, Result, Slot, Zeroizing, MAX_ID_LEN, PUBLIC_KEY_LEN,
};
use std::ffi::{c_char, c_int, CStr};
use std::{ptr, slice};

mod ffi;
#[cfg(test)]
mod tests;
mod usb;

const RP: &CStr = c"db.kassiber.invalid";
const NAME: &CStr = c"Kassiber";
const COSE_ES256: c_int = -7;
const HMAC_SECRET: c_int = 0x01;
const OPT_TRUE: c_int = 2;
const OPT_FALSE: c_int = 1;
const DISABLE_U2F_FALLBACK: c_int = 0x02;
const USER_PRESENT_AND_VERIFIED: u8 = 0x01 | 0x04;
const TIMEOUT_MS: c_int = 30_000;

fn check(status: c_int) -> Result<()> {
    // No device strings, OS errors, or library diagnostics cross this boundary.
    match status {
        0 => Ok(()),
        0x31 => Err(Error::new(
            ErrorKind::UnlockFailed,
            "Incorrect security key PIN. Repeated attempts can block the key.",
        )),
        0x32 | 0x34 => Err(Error::new(
            ErrorKind::UnlockFailed,
            "Security key PIN is blocked. Consult the manufacturer's instructions.",
        )),
        _ => Err(failed()),
    }
}

fn random() -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| failed())?;
    Ok(bytes)
}

struct Owned<T> {
    ptr: *mut T,
    free: unsafe extern "C" fn(*mut *mut T),
}

impl<T> Owned<T> {
    // SAFETY: ptr must be a fresh allocation from the matching libfido2
    // constructor, or null on allocation failure.
    unsafe fn new(ptr: *mut T, free: unsafe extern "C" fn(*mut *mut T)) -> Result<Self> {
        if ptr.is_null() {
            return Err(failed());
        }
        Ok(Self { ptr, free })
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: unique owner, library remains loaded. fido_assert_free
        // also clears the decrypted hmac-secret before freeing its buffer.
        unsafe { (self.free)(&mut self.ptr) }
    }
}

pub(super) struct Device<'a> {
    api: &'a ffi::Api,
    dev: Owned<ffi::Dev>,
}

impl Drop for Device<'_> {
    fn drop(&mut self) {
        // SAFETY: only successfully opened devices reach this type.
        unsafe { (self.api.fido_dev_close)(self.dev.ptr) };
    }
}

extern "C" fn discard_log(_: *const c_char) {}

impl<'a> Device<'a> {
    pub(super) fn open() -> Result<Device<'static>> {
        let api = ffi::api()?;
        let path = usb::select()?;
        Device::connect(api, &path)
    }

    fn connect(api: &'a ffi::Api, path: &CStr) -> Result<Self> {
        // SAFETY: libfido2 settings may be thread-local. Install the silent
        // callback after initialization (FIDO_DEBUG can enable stderr logs).
        // The device is exclusively owned and path is a live C string.
        unsafe {
            (api.fido_init)(DISABLE_U2F_FALLBACK);
            (api.fido_set_log_handler)(discard_log);
            let dev = Owned::new((api.fido_dev_new)(), api.fido_dev_free)?;
            check((api.fido_dev_set_timeout)(dev.ptr, TIMEOUT_MS))?;
            check((api.fido_dev_open)(dev.ptr, path.as_ptr()))?;
            let device = Self { api, dev };
            if !(api.fido_dev_is_fido2)(device.dev.ptr) || !(api.fido_dev_has_pin)(device.dev.ptr) {
                return Err(Error::new(
                    ErrorKind::InteractionRequired,
                    "Use a FIDO2 security key with a configured PIN and hmac-secret support.",
                ));
            }
            Ok(device)
        }
    }

    pub(super) fn enroll(
        &self,
        pin: &CStr,
        salt: &[u8; 32],
        exclude: &[super::Credential<'_>],
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
        let primary = exclude.first().copied();
        let credential = self.create(pin, exclude)?;
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err(failed());
        }
        let new = super::split_credential(&credential)?;
        let (slot, secret) =
            self.assert(pin, primary.unwrap_or(new), primary.map(|_| new), salt)?;
        if primary.is_some() && slot != Slot::Backup {
            return Err(failed());
        }
        Ok((credential, secret))
    }

    fn create(&self, pin: &CStr, exclude: &[super::Credential<'_>]) -> Result<Vec<u8>> {
        let api = self.api;
        let challenge = random()?;
        let user = random()?;
        // SAFETY: the credential and device stay live through all calls.
        // Setters copy the given buffers. The returned pointers borrow the
        // credential, and are checked and copied before it is freed.
        unsafe {
            let credential = Owned::new((api.fido_cred_new)(), api.fido_cred_free)?;
            let c = credential.ptr;
            check((api.fido_cred_set_type)(c, COSE_ES256))?;
            check((api.fido_cred_set_rp)(c, RP.as_ptr(), NAME.as_ptr()))?;
            check((api.fido_cred_set_user)(
                c,
                user.as_ptr(),
                user.len(),
                NAME.as_ptr(),
                NAME.as_ptr(),
                ptr::null(),
            ))?;
            check((api.fido_cred_set_clientdata_hash)(
                c,
                challenge.as_ptr(),
                challenge.len(),
            ))?;
            check((api.fido_cred_set_extensions)(c, HMAC_SECRET))?;
            check((api.fido_cred_set_rk)(c, OPT_FALSE))?;
            check((api.fido_cred_set_uv)(c, OPT_TRUE))?;
            for (_, id) in exclude {
                check((api.fido_cred_exclude)(c, id.as_ptr(), id.len()))?;
            }
            let status = (api.fido_dev_make_cred)(self.dev.ptr, c, pin.as_ptr());
            if status == 0x19 {
                // FIDO_ERR_CREDENTIAL_EXCLUDED
                return Err(Error::new(
                    ErrorKind::InteractionRequired,
                    "Use a different physical security key.",
                ));
            }
            check(status)?;
            let flags = (api.fido_cred_flags)(c);
            let id_len = (api.fido_cred_id_len)(c);
            let id = (api.fido_cred_id_ptr)(c);
            let pk = (api.fido_cred_pubkey_ptr)(c);
            if flags & USER_PRESENT_AND_VERIFIED != USER_PRESENT_AND_VERIFIED
                || !(1..=MAX_ID_LEN).contains(&id_len)
                || id.is_null()
                || (api.fido_cred_pubkey_len)(c) != PUBLIC_KEY_LEN
                || pk.is_null()
            {
                return Err(failed());
            }
            let mut out = Vec::with_capacity(PUBLIC_KEY_LEN + id_len);
            out.extend_from_slice(slice::from_raw_parts(pk, PUBLIC_KEY_LEN));
            out.extend_from_slice(slice::from_raw_parts(id, id_len));
            Ok(out)
        }
    }

    pub(super) fn assert(
        &self,
        pin: &CStr,
        (primary_key, id): (&[u8], &[u8]),
        backup: Option<(&[u8], &[u8])>,
        salt: &[u8; 32],
    ) -> Result<(Slot, Zeroizing<[u8; 32]>)> {
        if backup.is_some_and(|(key, other)| key == primary_key || other == id) {
            return Err(failed());
        }
        let api = self.api;
        let challenge = random()?;
        // SAFETY: all inputs live for the duration of these synchronous
        // calls. Only use statement 0 after checking the count, and copy
        // borrowed output while the assertion is alive.
        unsafe {
            let assertion = Owned::new((api.fido_assert_new)(), api.fido_assert_free)?;
            let a = assertion.ptr;
            check((api.fido_assert_set_rp)(a, RP.as_ptr()))?;
            check((api.fido_assert_set_clientdata_hash)(
                a,
                challenge.as_ptr(),
                challenge.len(),
            ))?;
            check((api.fido_assert_allow_cred)(a, id.as_ptr(), id.len()))?;
            if let Some((_, other)) = backup {
                check((api.fido_assert_allow_cred)(a, other.as_ptr(), other.len()))?;
            }
            check((api.fido_assert_set_extensions)(a, HMAC_SECRET))?;
            check((api.fido_assert_set_hmac_salt)(
                a,
                salt.as_ptr(),
                salt.len(),
            ))?;
            check((api.fido_assert_set_up)(a, OPT_TRUE))?;
            check((api.fido_assert_set_uv)(a, OPT_TRUE))?;
            check((api.fido_dev_get_assert)(self.dev.ptr, a, pin.as_ptr()))?;
            if (api.fido_assert_count)(a) != 1 {
                return Err(failed());
            }
            // CTAP may omit the descriptor for a single-entry allow list.
            let returned_len = (api.fido_assert_id_len)(a, 0);
            let returned = (api.fido_assert_id_ptr)(a, 0);
            let (slot, public_key) = if returned_len == 0 && backup.is_none() {
                (Slot::Primary, primary_key)
            } else if returned.is_null() || !(1..=MAX_ID_LEN).contains(&returned_len) {
                return Err(failed());
            } else {
                let returned = slice::from_raw_parts(returned, returned_len);
                if returned == id {
                    (Slot::Primary, primary_key)
                } else if let Some((key, _)) = backup.filter(|(_, other)| *other == returned) {
                    (Slot::Backup, key)
                } else {
                    return Err(failed());
                }
            };
            let pk = Owned::new((api.es256_pk_new)(), api.es256_pk_free)?;
            check((api.es256_pk_from_ptr)(
                pk.ptr,
                public_key.as_ptr().cast(),
                public_key.len(),
            ))?;
            // Verifies the challenge signature, RP ID hash, hmac-secret
            // extension and requested presence and verification flags.
            check((api.fido_assert_verify)(a, 0, COSE_ES256, pk.ptr.cast()))?;
            let secret = (api.fido_assert_hmac_secret_ptr)(a, 0);
            if secret.is_null() || (api.fido_assert_hmac_secret_len)(a, 0) != 32 {
                return Err(failed());
            }
            let mut out = Zeroizing::new([0; 32]);
            out.copy_from_slice(slice::from_raw_parts(secret, 32));
            Ok((slot, out))
        }
    }
}
