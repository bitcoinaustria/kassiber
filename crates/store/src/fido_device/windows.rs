//! Windows brokers USB FIDO access. Use its PIN/verification UI, with a
//! cross-platform authenticator and raw CTAP salts, never Windows Hello.
use super::{
    failed, split_credential, unavailable, webauthn, Credential, Error, ErrorKind, Result, Slot,
    Zeroizing, MAX_ID_LEN,
};
use std::{
    ptr,
    sync::{Mutex, OnceLock},
};
// The SDK groups WebAuthn data types with web services. Import no clients
// or functions from that namespace (enforced by the network guard).
use windows_sys::Win32::Networking::WindowsWebServices::{
    WEBAUTHN_API_VERSION_6, WEBAUTHN_ASSERTION, WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
    WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM, WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_6,
    WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG, WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_6, WEBAUTHN_CLIENT_DATA,
    WEBAUTHN_COSE_ALGORITHM_ECDSA_P256_WITH_SHA256, WEBAUTHN_COSE_CREDENTIAL_PARAMETER,
    WEBAUTHN_COSE_CREDENTIAL_PARAMETERS, WEBAUTHN_CREDENTIAL_ATTESTATION, WEBAUTHN_CREDENTIAL_EX,
    WEBAUTHN_CREDENTIAL_LIST, WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY, WEBAUTHN_CTAP_TRANSPORT_USB,
    WEBAUTHN_EXTENSION, WEBAUTHN_EXTENSIONS, WEBAUTHN_EXTENSIONS_IDENTIFIER_HMAC_SECRET,
    WEBAUTHN_HASH_ALGORITHM_SHA_256, WEBAUTHN_HMAC_SECRET_SALT, WEBAUTHN_HMAC_SECRET_SALT_VALUES,
    WEBAUTHN_RP_ENTITY_INFORMATION, WEBAUTHN_USER_ENTITY_INFORMATION,
    WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        UI::WindowsAndMessaging::GetForegroundWindow,
    },
};

type Create = unsafe extern "system" fn(
    HWND,
    *const WEBAUTHN_RP_ENTITY_INFORMATION,
    *const WEBAUTHN_USER_ENTITY_INFORMATION,
    *const WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    *mut *mut WEBAUTHN_CREDENTIAL_ATTESTATION,
) -> i32;
type Get = unsafe extern "system" fn(
    HWND,
    *const u16,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    *mut *mut WEBAUTHN_ASSERTION,
) -> i32;
type FreeRegistration = unsafe extern "system" fn(*const WEBAUTHN_CREDENTIAL_ATTESTATION);
type FreeAssertion = unsafe extern "system" fn(*const WEBAUTHN_ASSERTION);
struct Api {
    create: Create,
    get: Get,
    free_registration: FreeRegistration,
    free_assertion: FreeAssertion,
}

fn load() -> Option<Api> {
    // SAFETY: Load only the OS DLL, retained for the process lifetime. The
    // signatures match webauthn.h. Older systems must still open by recovery.
    unsafe {
        let dll = LoadLibraryExW(
            w!("webauthn.dll"),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if dll.is_null() {
            return None;
        }
        macro_rules! function {
            ($ty:ty, $name:literal) => {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(GetProcAddress(
                    dll,
                    $name.as_ptr().cast(),
                )?)
            };
        }
        let version: unsafe extern "system" fn() -> u32 = function!(
            unsafe extern "system" fn() -> u32,
            c"WebAuthNGetApiVersionNumber"
        );
        if version() < WEBAUTHN_API_VERSION_6 {
            return None;
        }
        Some(Api {
            create: function!(Create, c"WebAuthNAuthenticatorMakeCredential"),
            get: function!(Get, c"WebAuthNAuthenticatorGetAssertion"),
            free_registration: function!(FreeRegistration, c"WebAuthNFreeCredentialAttestation"),
            free_assertion: function!(FreeAssertion, c"WebAuthNFreeAssertion"),
        })
    }
}

fn prompt<T>(perform: impl FnOnce(&Api, HWND) -> Result<T>) -> Result<T> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    static BUSY: Mutex<()> = Mutex::new(());
    let _guard = BUSY
        .try_lock()
        .map_err(|_| Error::new(ErrorKind::InteractionRequired, "Security key is busy."))?;
    let api = API.get_or_init(load).as_ref().ok_or_else(unavailable)?;
    // SAFETY: The foreground window anchors the system modal prompt. Never
    // send any book data, passphrase or recovery code to that window.
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return Err(failed());
    }
    perform(api, window)
}

struct Owned<T>(*mut T, unsafe extern "system" fn(*const T));
impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: each successful OS result has exactly one matching owner.
        if !self.0.is_null() {
            unsafe { (self.1)(self.0) }
        }
    }
}

fn request(create: bool) -> Result<(Vec<u8>, WEBAUTHN_CLIENT_DATA)> {
    let mut challenge = [0; 32];
    getrandom::fill(&mut challenge).map_err(|_| failed())?;
    let mut bytes = webauthn::client_data(create, &challenge);
    let client = WEBAUTHN_CLIENT_DATA {
        dwVersion: 1,
        cbClientDataJSON: bytes.len() as u32,
        pbClientDataJSON: bytes.as_mut_ptr(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    };
    Ok((bytes, client))
}

fn descriptor(id: &[u8]) -> WEBAUTHN_CREDENTIAL_EX {
    WEBAUTHN_CREDENTIAL_EX {
        dwVersion: 1,
        cbId: id.len() as u32,
        pbId: id.as_ptr().cast_mut(),
        pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
        dwTransports: WEBAUTHN_CTAP_TRANSPORT_USB,
    }
}

// SAFETY: the OS-owned result must outlive the returned view.
unsafe fn bytes<'a>(p: *const u8, len: u32, limit: usize) -> Result<&'a [u8]> {
    if p.is_null() || len == 0 || len as usize > limit {
        return Err(failed());
    }
    Ok(unsafe { std::slice::from_raw_parts(p, len as usize) })
}

pub(super) fn enroll(
    credentials: &[Credential<'_>],
    salt: &[u8; 32],
    stop: &std::sync::atomic::AtomicBool,
) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
    prompt(|api, window| {
        let (_bytes, client) = request(true)?;
        let mut user_id = [0u8; 32];
        getrandom::fill(&mut user_id).map_err(|_| failed())?;
        let rp = WEBAUTHN_RP_ENTITY_INFORMATION {
            dwVersion: 1,
            pwszId: w!("db.kassiber.invalid"),
            pwszName: w!("Kassiber"),
            ..Default::default()
        };
        let user = WEBAUTHN_USER_ENTITY_INFORMATION {
            dwVersion: 1,
            cbId: 32,
            pbId: user_id.as_mut_ptr(),
            pwszName: w!("Kassiber"),
            pwszDisplayName: w!("Kassiber"),
            ..Default::default()
        };
        let mut alg = WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: 1,
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            lAlg: WEBAUTHN_COSE_ALGORITHM_ECDSA_P256_WITH_SHA256,
        };
        let algorithms = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
            cCredentialParameters: 1,
            pCredentialParameters: &mut alg,
        };
        let primary = credentials.first().copied();
        let mut excluded: Vec<_> = credentials.iter().map(|(_, id)| descriptor(id)).collect();
        let mut pointers: Vec<_> = excluded.iter_mut().map(ptr::from_mut).collect();
        let mut exclude = WEBAUTHN_CREDENTIAL_LIST {
            cCredentials: pointers.len() as u32,
            ppCredentials: pointers.as_mut_ptr(),
        };
        let mut enabled = 1i32;
        let mut extension = WEBAUTHN_EXTENSION {
            pwszExtensionIdentifier: WEBAUTHN_EXTENSIONS_IDENTIFIER_HMAC_SECRET,
            cbExtension: 4,
            pvExtension: ptr::from_mut(&mut enabled).cast(),
        };
        let options = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
            dwVersion: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_6,
            dwTimeoutMilliseconds: 60000,
            dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
            dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
            dwAttestationConveyancePreference: WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
            pExcludeCredentialList: if primary.is_some() {
                &mut exclude
            } else {
                ptr::null_mut()
            },
            Extensions: WEBAUTHN_EXTENSIONS {
                cExtensions: 1,
                pExtensions: &mut extension,
            },
            bEnablePrf: 1,
            ..Default::default()
        };
        let mut result = Owned(ptr::null_mut(), api.free_registration);
        // SAFETY: pointers reference live inputs through this synchronous
        // call. Copy only bounded data before releasing the OS allocation.
        let credential = unsafe {
            if (api.create)(
                window,
                &rp,
                &user,
                &algorithms,
                &client,
                &options,
                &mut result.0,
            ) != 0
            {
                return Err(failed());
            }
            // Read only the fields present in this OS version. API 6 can
            // return a shorter structure than the current SDK definition.
            let att = result.0;
            if att.is_null()
                || (*att).dwVersion < 3
                || (*att).dwUsedTransport != WEBAUTHN_CTAP_TRANSPORT_USB
            {
                return Err(failed());
            }
            webauthn::registration(
                bytes(
                    (*att).pbAuthenticatorData,
                    (*att).cbAuthenticatorData,
                    65536,
                )?,
                bytes((*att).pbCredentialId, (*att).cbCredentialId, MAX_ID_LEN)?,
            )?
        };
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err(failed());
        }
        let new = split_credential(&credential)?;
        let (chosen, secret) = assertion(
            api,
            window,
            primary.unwrap_or(new),
            primary.map(|_| new),
            salt,
        )?;
        if primary.is_some() && chosen != Slot::Backup {
            return Err(failed());
        }
        Ok((credential, secret))
    })
}

pub(super) fn assert(
    primary: Credential<'_>,
    backup: Option<Credential<'_>>,
    salt: &[u8; 32],
) -> Result<(Slot, Zeroizing<[u8; 32]>)> {
    prompt(|api, window| assertion(api, window, primary, backup, salt))
}

fn assertion(
    api: &Api,
    window: HWND,
    primary: Credential<'_>,
    backup: Option<Credential<'_>>,
    salt: &[u8; 32],
) -> Result<(Slot, Zeroizing<[u8; 32]>)> {
    if backup.is_some_and(|(key, id)| key == primary.0 || id == primary.1) {
        return Err(failed());
    }
    let (json, client) = request(false)?;
    let mut first = descriptor(primary.1);
    let mut second = backup.map(|(_, id)| descriptor(id));
    let mut entries = [
        ptr::from_mut(&mut first),
        second.as_mut().map_or(ptr::null_mut(), ptr::from_mut),
    ];
    let mut allow = WEBAUTHN_CREDENTIAL_LIST {
        cCredentials: 1 + u32::from(backup.is_some()),
        ppCredentials: entries.as_mut_ptr(),
    };
    let mut raw = WEBAUTHN_HMAC_SECRET_SALT {
        cbFirst: 32,
        pbFirst: salt.as_ptr().cast_mut(),
        ..Default::default()
    };
    let mut salts = WEBAUTHN_HMAC_SECRET_SALT_VALUES {
        pGlobalHmacSalt: &mut raw,
        ..Default::default()
    };
    let options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_6,
        dwTimeoutMilliseconds: 60000,
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
        dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
        pAllowCredentialList: &mut allow,
        pHmacSecretSaltValues: &mut salts,
        // Without this flag Windows applies a WebAuthn PRF hash to the salt.
        dwFlags: WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG,
        ..Default::default()
    };
    let mut result = Owned(ptr::null_mut(), api.free_assertion);
    // SAFETY: all inputs remain live. Borrow the response only until the
    // matching free and copy the verified output into a zeroizing buffer.
    unsafe {
        if (api.get)(
            window,
            w!("db.kassiber.invalid"),
            &client,
            &options,
            &mut result.0,
        ) != 0
        {
            return Err(failed());
        }
        let a = result.0;
        if a.is_null() || (*a).dwVersion < 4 || (*a).dwUsedTransport != WEBAUTHN_CTAP_TRANSPORT_USB
        {
            return Err(failed());
        }
        let slot = webauthn::verify(
            primary,
            backup,
            bytes((*a).Credential.pbId, (*a).Credential.cbId, MAX_ID_LEN)?,
            &json,
            bytes((*a).pbAuthenticatorData, (*a).cbAuthenticatorData, 65536)?,
            bytes((*a).pbSignature, (*a).cbSignature, 80)?,
        )?;
        let hmac = (*a).pHmacSecret.as_ref().ok_or_else(failed)?;
        if hmac.cbFirst != 32 || hmac.cbSecond != 0 {
            return Err(failed());
        }
        let mut out = Zeroizing::new([0; 32]);
        out.copy_from_slice(bytes(hmac.pbFirst, hmac.cbFirst, 32)?);
        Ok((slot, out))
    }
}
