//! Exercise the real call sequence with inert handles. No library lookup,
//! USB discovery, device IO or PIN retries in tests.
use super::ffi::{Api, Assertion, Cred, Dev};
use super::*;
use std::cell::Cell;
use std::ffi::c_void;

const ID: &[u8] = &[1, 2, 3];
const SALT: [u8; 32] = [11; 32];
const SECRET: [u8; 32] = [42; 32];
thread_local! {
    static REQUESTED: Cell<u8> = const { Cell::new(0) };
}

fn mock_api() -> Api {
    extern "C" fn allocate<T>() -> *mut T {
        ptr::dangling_mut()
    }
    extern "C" fn yes(_: *const Dev) -> bool {
        true
    }
    extern "C" fn flags(_: *const Cred) -> u8 {
        0x05
    }
    extern "C" fn id(_: *const Cred) -> *const u8 {
        ID.as_ptr()
    }
    extern "C" fn id_len(_: *const Cred) -> usize {
        ID.len()
    }
    extern "C" fn pk(_: *const Cred) -> *const u8 {
        [5; 64].as_ptr()
    }
    extern "C" fn pk_len(_: *const Cred) -> usize {
        64
    }
    extern "C" fn count(_: *const Assertion) -> usize {
        1
    }
    extern "C" fn secret(_: *const Assertion, _: usize) -> *const u8 {
        SECRET.as_ptr()
    }
    extern "C" fn len(_: *const Assertion, _: usize) -> usize {
        32
    }
    extern "C" fn option<const BIT: u8, const EXPECTED: i32>(_: *mut Assertion, n: i32) -> i32 {
        if n != EXPECTED {
            return -1;
        }
        REQUESTED.set(REQUESTED.get() | BIT);
        0
    }
    unsafe extern "C" fn check_bytes<const BIT: u8>(
        _: *mut Assertion,
        p: *const u8,
        len: usize,
    ) -> i32 {
        let expected = if BIT == 8 { ID } else { &SALT };
        // SAFETY: the setter receives the caller's live byte buffer.
        if len != expected.len()
            || p.is_null()
            || unsafe { slice::from_raw_parts(p, len) } != expected
        {
            return -1;
        }
        REQUESTED.set(REQUESTED.get() | BIT);
        0
    }
    unsafe extern "C" fn get(_: *mut Dev, _: *mut Assertion, pin: *const c_char) -> i32 {
        // SAFETY: the caller passes a live NUL-terminated PIN.
        if REQUESTED.replace(0) != 31 || pin.is_null() || unsafe { CStr::from_ptr(pin) } != c"1234"
        {
            return -1;
        }
        0
    }
    Api {
        fido_dev_new: allocate,
        fido_dev_is_fido2: yes,
        fido_dev_has_pin: yes,
        fido_cred_new: allocate,
        fido_cred_flags: flags,
        fido_cred_id_len: id_len,
        fido_cred_id_ptr: id,
        fido_cred_pubkey_len: pk_len,
        fido_cred_pubkey_ptr: pk,
        es256_pk_new: allocate,
        fido_assert_new: allocate,
        fido_assert_set_up: option::<1, 2>,
        fido_assert_set_uv: option::<2, 2>,
        fido_assert_set_extensions: option::<4, 1>,
        fido_assert_allow_cred: check_bytes::<8>,
        fido_assert_set_hmac_salt: check_bytes::<16>,
        fido_dev_get_assert: get,
        fido_assert_count: count,
        fido_assert_hmac_secret_ptr: secret,
        fido_assert_hmac_secret_len: len,
        ..Api::stub()
    }
}

#[test]
fn enrollment_requires_a_verified_assertion_with_the_supplied_salt() {
    let mut api = mock_api();
    {
        let device = Device::connect(&api, c"test").unwrap();
        let (credential, secret) = device
            .enroll(c"1234", &SALT, &[], &Default::default())
            .unwrap();
        assert_eq!(&credential[64..], ID);
        assert_eq!(*secret, SECRET);
    }
    extern "C" fn bad_signature(_: *const Assertion, _: usize, _: i32, _: *const c_void) -> i32 {
        -1
    }
    api.fido_assert_verify = bad_signature;
    let device = Device::connect(&api, c"test").unwrap();
    assert!(device
        .enroll(c"1234", &SALT, &[], &Default::default())
        .is_err());
    assert!(device.assert(c"1234", (&[5; 64], ID), None, &SALT).is_err());
}

#[test]
fn rejects_partial_secrets_and_missing_user_verification() {
    extern "C" fn short(_: *const Assertion, _: usize) -> usize {
        31
    }
    extern "C" fn presence_only(_: *const Cred) -> u8 {
        1
    }
    let mut api = mock_api();
    api.fido_assert_hmac_secret_len = short;
    assert!(Device::connect(&api, c"test")
        .unwrap()
        .enroll(c"1234", &SALT, &[], &Default::default())
        .is_err());
    let mut api = mock_api();
    api.fido_cred_flags = presence_only;
    assert!(Device::connect(&api, c"test")
        .unwrap()
        .enroll(c"1234", &SALT, &[], &Default::default())
        .is_err());
}

#[test]
fn rejects_ambiguous_or_mismatched_assertions() {
    extern "C" fn multiple(_: *const Assertion) -> usize {
        2
    }
    extern "C" fn wrong_id(_: *const Assertion, _: usize) -> *const u8 {
        [3, 2, 1].as_ptr()
    }
    extern "C" fn length(_: *const Assertion, _: usize) -> usize {
        ID.len()
    }
    let mut multiple_api = mock_api();
    multiple_api.fido_assert_count = multiple;
    let mut wrong_api = mock_api();
    wrong_api.fido_assert_id_ptr = wrong_id;
    wrong_api.fido_assert_id_len = length;
    for api in [&multiple_api, &wrong_api] {
        let device = Device::connect(api, c"test").unwrap();
        assert!(device.assert(c"1234", (&[5; 64], ID), None, &SALT).is_err());
    }
}

const FIRST: &[u8] = &[7, 8, 9];
thread_local! {
    static ALLOWED: Cell<u8> = const { Cell::new(0) };
    static ASSERTIONS: Cell<u8> = const { Cell::new(0) };
    static EXCLUDED: Cell<bool> = const { Cell::new(false) };
    static SELECTED: Cell<&'static [u8]> = const { Cell::new(ID) };
    static VERIFIED: Cell<u8> = const { Cell::new(0) };
}

fn pair_api() -> Api {
    unsafe extern "C" fn exclude(_: *mut Cred, ptr: *const u8, len: usize) -> i32 {
        // SAFETY: the credential exclusion setter borrows this ID for the call.
        if unsafe { slice::from_raw_parts(ptr, len) } != FIRST {
            return -1;
        }
        EXCLUDED.set(true);
        0
    }
    unsafe extern "C" fn allow(_: *mut Assertion, ptr: *const u8, len: usize) -> i32 {
        // SAFETY: the assertion setter borrows a live credential ID.
        let bit = match unsafe { slice::from_raw_parts(ptr, len) } {
            FIRST => 1,
            ID => 2,
            _ => return -1,
        };
        ALLOWED.set(ALLOWED.get() | bit);
        0
    }
    extern "C" fn get(_: *mut Dev, _: *mut Assertion, _: *const c_char) -> i32 {
        ASSERTIONS.set(ASSERTIONS.get() + 1);
        if ALLOWED.replace(0) == 3 {
            0
        } else {
            -1
        }
    }
    extern "C" fn id(_: *const Assertion, _: usize) -> *const u8 {
        SELECTED.get().as_ptr()
    }
    extern "C" fn len(_: *const Assertion, _: usize) -> usize {
        SELECTED.get().len()
    }
    unsafe extern "C" fn load(_: *mut ffi::PublicKey, bytes: *const c_void, len: usize) -> i32 {
        if len != PUBLIC_KEY_LEN {
            return -1;
        }
        // SAFETY: the caller passes the selected public key's live bytes.
        VERIFIED.set(unsafe { *bytes.cast::<u8>() });
        0
    }
    Api {
        fido_cred_exclude: exclude,
        fido_assert_allow_cred: allow,
        fido_dev_get_assert: get,
        fido_assert_id_ptr: id,
        fido_assert_id_len: len,
        es256_pk_from_ptr: load,
        ..mock_api()
    }
}

#[test]
fn backup_excludes_original_and_selects_one_signed_credential_per_attempt() {
    let api = pair_api();
    let device = Device::connect(&api, c"test").unwrap();
    let first = (&[4; 64][..], FIRST);
    SELECTED.set(ID);
    let (backup, _) = device
        .enroll(c"1234", &SALT, &[first], &Default::default())
        .unwrap();
    assert!(EXCLUDED.get());
    assert_eq!(ASSERTIONS.replace(0), 1);
    let second = super::super::split_credential(&backup).unwrap();
    for (id, slot, public) in [(FIRST, Slot::Primary, 4), (ID, Slot::Backup, 5)] {
        SELECTED.set(id);
        let (actual, _) = device.assert(c"1234", first, Some(second), &SALT).unwrap();
        assert_eq!(actual, slot);
        assert_eq!(VERIFIED.get(), public);
        assert_eq!(ASSERTIONS.replace(0), 1);
    }
    for id in [&[][..], &[1, 2, 4][..]] {
        SELECTED.set(id);
        assert!(device.assert(c"1234", first, Some(second), &SALT).is_err());
        assert_eq!(ASSERTIONS.replace(0), 1);
    }
    SELECTED.set(FIRST);
    assert!(device
        .enroll(c"1234", &SALT, &[first], &Default::default())
        .is_err());
    assert_eq!(ASSERTIONS.replace(0), 1);
    assert!(device.assert(c"1234", first, Some(first), &SALT).is_err());
    assert_eq!(ASSERTIONS.get(), 0);
}

#[test]
fn existing_device_refusal_stops_before_any_assertion() {
    extern "C" fn excluded(_: *mut Dev, _: *mut Cred, _: *const c_char) -> i32 {
        0x19
    }
    let mut api = pair_api();
    api.fido_dev_make_cred = excluded;
    let device = Device::connect(&api, c"test").unwrap();
    let err = device
        .enroll(c"1234", &SALT, &[(&[4; 64], FIRST)], &Default::default())
        .unwrap_err();
    assert!(EXCLUDED.get());
    assert_eq!(err.code, "interaction_required");
    assert_eq!(ASSERTIONS.get(), 0);
}

#[test]
fn replacing_a_key_excludes_both_current_devices_before_creation() {
    thread_local! {static MASK:Cell<u8>=const{Cell::new(0)};}
    unsafe extern "C" fn exclude(_: *mut Cred, ptr: *const u8, len: usize) -> i32 {
        // SAFETY: the credential exclusion setter borrows a live ID for this call.
        let bit = match unsafe { slice::from_raw_parts(ptr, len) } {
            FIRST => 1,
            [4, 5, 6] => 2,
            _ => return -1,
        };
        MASK.set(MASK.get() | bit);
        0
    }
    let mut api = pair_api();
    api.fido_cred_exclude = exclude;
    let device = Device::connect(&api, c"test").unwrap();
    device
        .enroll(
            c"1234",
            &SALT,
            &[(&[4; 64], FIRST), (&[6; 64], &[4, 5, 6])],
            &Default::default(),
        )
        .unwrap();
    assert_eq!(MASK.get(), 3);
}
