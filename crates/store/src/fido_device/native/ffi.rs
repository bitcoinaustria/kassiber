//! libfido2 ABI 1 (fido.h and fido/es256.h). Signed Apple builds bind
//! directly to the pinned static archives, with no external library lookup.
use super::{unavailable, Result};
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;
#[cfg(not(all(target_os = "macos", feature = "macos-static-fido")))]
use std::{ffi::CString, os::unix::fs::MetadataExt, path::Path};

// Opaque C allocation types. Only the matching libfido2 functions access them.
pub(super) enum Dev {}
pub(super) enum Cred {}
pub(super) enum Assertion {}
pub(super) enum PublicKey {}

type Str = *const c_char;
type Bytes = *const u8;

macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub(super) struct Api {
            $(pub(super) $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }
        impl Api {
            #[cfg(test)]
            pub(super) fn stub() -> Self {
                Self {
                    $($name: {
                        extern "C" fn stub($(_: $arg),*) $(-> $ret)? { Default::default() }
                        stub
                    },)*
                }
            }

            #[cfg(all(target_os = "macos", feature = "macos-static-fido"))]
            fn linked() -> Self {
                #[link(name = "fido2", kind = "static")]
                #[link(name = "cbor", kind = "static")]
                #[link(name = "crypto", kind = "static")]
                #[link(name = "z")]
                #[link(name = "CoreFoundation", kind = "framework")]
                #[link(name = "IOKit", kind = "framework")]
                unsafe extern "C" {
                    $(fn $name($(_: $arg),*) $(-> $ret)?;)*
                }
                Self { $($name,)* }
            }

            #[cfg(not(all(target_os = "macos", feature = "macos-static-fido")))]
            // SAFETY: handle must refer to the trusted ABI-1 library and
            // remain loaded for the entire lifetime of these function pointers.
            unsafe fn resolve(handle: *mut c_void) -> Option<Self> {
                Some(Self {
                    $($name: {
                        // SAFETY: each literal is a terminated symbol name.
                        let symbol = unsafe {
                            libc::dlsym(handle, concat!(stringify!($name), "\0").as_ptr().cast())
                        };
                        if symbol.is_null() {
                            return None;
                        }
                        // SAFETY: POSIX dlsym supports function pointers. The
                        // declarations below match the corresponding C headers.
                        unsafe { std::mem::transmute::<*mut c_void,
                            unsafe extern "C" fn($($arg),*) $(-> $ret)?>(symbol) }
                    },)*
                })
            }
        }
    };
}

api! {
    fido_init(c_int);
    fido_set_log_handler(extern "C" fn(Str));
    fido_dev_new() -> *mut Dev;
    fido_dev_free(*mut *mut Dev);
    fido_dev_set_timeout(*mut Dev, c_int) -> c_int;
    fido_dev_open(*mut Dev, Str) -> c_int;
    fido_dev_close(*mut Dev) -> c_int;
    fido_dev_is_fido2(*const Dev) -> bool;
    fido_dev_has_pin(*const Dev) -> bool;
    fido_cred_new() -> *mut Cred;
    fido_cred_free(*mut *mut Cred);
    fido_cred_set_type(*mut Cred, c_int) -> c_int;
    fido_cred_set_rp(*mut Cred, Str, Str) -> c_int;
    fido_cred_set_user(*mut Cred, Bytes, usize, Str, Str, Str) -> c_int;
    fido_cred_set_clientdata_hash(*mut Cred, Bytes, usize) -> c_int;
    fido_cred_set_extensions(*mut Cred, c_int) -> c_int;
    fido_cred_set_uv(*mut Cred, c_int) -> c_int;
    fido_cred_set_rk(*mut Cred, c_int) -> c_int;
    fido_cred_exclude(*mut Cred, Bytes, usize) -> c_int;
    fido_dev_make_cred(*mut Dev, *mut Cred, Str) -> c_int;
    fido_cred_flags(*const Cred) -> u8;
    fido_cred_id_len(*const Cred) -> usize;
    fido_cred_id_ptr(*const Cred) -> Bytes;
    fido_cred_pubkey_len(*const Cred) -> usize;
    fido_cred_pubkey_ptr(*const Cred) -> Bytes;
    es256_pk_new() -> *mut PublicKey;
    es256_pk_free(*mut *mut PublicKey);
    es256_pk_from_ptr(*mut PublicKey, *const c_void, usize) -> c_int;
    fido_assert_new() -> *mut Assertion;
    fido_assert_free(*mut *mut Assertion);
    fido_assert_set_rp(*mut Assertion, Str) -> c_int;
    fido_assert_set_clientdata_hash(*mut Assertion, Bytes, usize) -> c_int;
    fido_assert_allow_cred(*mut Assertion, Bytes, usize) -> c_int;
    fido_assert_set_extensions(*mut Assertion, c_int) -> c_int;
    fido_assert_set_hmac_salt(*mut Assertion, Bytes, usize) -> c_int;
    fido_assert_set_up(*mut Assertion, c_int) -> c_int;
    fido_assert_set_uv(*mut Assertion, c_int) -> c_int;
    fido_dev_get_assert(*mut Dev, *mut Assertion, Str) -> c_int;
    fido_assert_count(*const Assertion) -> usize;
    fido_assert_id_len(*const Assertion, usize) -> usize;
    fido_assert_id_ptr(*const Assertion, usize) -> Bytes;
    fido_assert_verify(*const Assertion, usize, c_int, *const c_void) -> c_int;
    fido_assert_hmac_secret_len(*const Assertion, usize) -> usize;
    fido_assert_hmac_secret_ptr(*const Assertion, usize) -> Bytes;
}

#[cfg(target_os = "linux")]
const LIBRARIES: &[&str] = &[
    "/usr/lib/libfido2.so.1",
    "/usr/lib64/libfido2.so.1",
    "/usr/lib/x86_64-linux-gnu/libfido2.so.1",
    "/usr/lib/aarch64-linux-gnu/libfido2.so.1",
];

#[cfg(all(target_os = "macos", not(feature = "macos-static-fido")))]
const LIBRARIES: &[&str] = &[
    "/opt/local/lib/libfido2.1.dylib",
    "/usr/local/lib/libfido2.1.dylib",
    "/opt/homebrew/lib/libfido2.1.dylib",
];

#[cfg(not(all(target_os = "macos", feature = "macos-static-fido")))]
fn trusted_path(path: &Path) -> Option<CString> {
    // Resolve the package manager's version symlink once. Never search by
    // soname, read a user-supplied path, or load from a writable directory.
    let resolved = path.canonicalize().ok()?;
    if !resolved.is_file() {
        return None;
    }
    for entry in path.ancestors().chain(resolved.ancestors()) {
        let metadata = entry.metadata().ok()?;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return None;
        }
    }
    CString::new(resolved.as_os_str().as_encoded_bytes()).ok()
}

#[cfg(all(target_os = "macos", feature = "macos-static-fido"))]
fn load() -> Option<Api> {
    Some(Api::linked())
}

#[cfg(not(all(target_os = "macos", feature = "macos-static-fido")))]
fn load() -> Option<Api> {
    for path in LIBRARIES {
        let Some(path) = trusted_path(Path::new(path)) else {
            continue;
        };
        // SAFETY: fixed system library, validated absolute path. A successful
        // load is kept for the life of the process. No pointers escape a
        // failed lookup, so its handle can be released immediately.
        unsafe {
            let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if !handle.is_null() {
                if let Some(api) = Api::resolve(handle) {
                    return Some(api);
                }
                libc::dlclose(handle);
            }
        }
    }
    None
}

pub(super) fn api() -> Result<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(load).as_ref().ok_or_else(unavailable)
}

#[cfg(not(all(target_os = "macos", feature = "macos-static-fido")))]
#[cfg(test)]
#[test]
fn rejects_libraries_in_writable_directories() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("libfido2.so.1");
    std::fs::write(&path, b"").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o770)).unwrap();
    assert!(trusted_path(&path).is_none());
}
