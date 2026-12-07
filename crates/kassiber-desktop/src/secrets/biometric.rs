//! What Touch ID needs beyond a generic store (secret_store.rs's macOS half): LocalAuthentication
//! (`LAContext`) and the data-protection Keychain's biometry-bound items.
//!
//! The native implementation is the Tauri shell's, call for call: `canEvaluatePolicy` /
//! `evaluatePolicy` with `LAPolicyDeviceOwnerAuthenticationWithBiometrics` through objc2, and
//! generic passwords in the data-protection Keychain (`kSecUseDataProtectionKeychain`) with a
//! `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` + `biometryCurrentSet` access control, built
//! with `security-framework`'s `PasswordOptions` exactly as the Tauri shell builds them (no
//! explicit access group: the item lands in the app's default group, the first entry of its
//! `keychain-access-groups` entitlement, `6Q4R2C3GJK.at.bitcoinaustria.kassiber` in releases).
//!
//! Data-protection items need that entitlement, which only a build signed with the Developer ID
//! provisioning profile has; any other build gets `errSecMissingEntitlement` (-34018) and offers
//! no Touch ID (`touch`).

/// Why a data-protection Keychain operation failed (`security_framework::base::Error` codes the
/// Tauri shell tells apart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectedError {
    /// `errSecMissingEntitlement` (-34018): the build has no Keychain access group.
    MissingEntitlement,
    /// `errSecItemNotFound` (-25300).
    NotFound,
    /// Any other OSStatus (a cancelled or failed biometric prompt among them).
    Status(i32),
    /// Not a Mac.
    Unsupported,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const ERR_SEC_ITEM_NOT_FOUND: i32 = -25_300;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const ERR_SEC_MISSING_ENTITLEMENT: i32 = -34_018;

impl ProtectedError {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    pub fn from_code(code: i32) -> ProtectedError {
        match code {
            ERR_SEC_MISSING_ENTITLEMENT => ProtectedError::MissingEntitlement,
            ERR_SEC_ITEM_NOT_FOUND => ProtectedError::NotFound,
            code => ProtectedError::Status(code),
        }
    }

    /// `security_framework_error_for_user`.
    pub fn for_user(&self) -> String {
        match self {
            ProtectedError::MissingEntitlement => TOUCH_ID_SIGNED_ONLY.to_string(),
            ProtectedError::NotFound => {
                "No saved desktop biometric passphrase was found.".to_string()
            }
            ProtectedError::Status(code) => {
                format!("macOS protected Keychain rejected the operation ({code}).")
            }
            ProtectedError::Unsupported => TOUCH_ID_DESKTOP_ONLY.to_string(),
        }
    }
}

/// The reason the Touch ID sheet gives, in the user's language: set on the UI thread before a
/// read (`secrets::start_touch_unlock`), read by the worker that shows the sheet.
static PROMPT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_prompt(text: String) {
    if let Ok(mut prompt) = PROMPT.lock() {
        *prompt = text;
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path
fn prompt() -> String {
    PROMPT
        .lock()
        .ok()
        .map(|p| p.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "unlock your books".to_string())
}

pub const TOUCH_ID_DESKTOP_ONLY: &str =
    "Touch ID passphrase unlock is only available in the macOS desktop app.";
/// A build without the release's Keychain group (unsigned, ad-hoc, development). The operator
/// helper prints it after `kassiber native auth: `, so it is one of the texts the log's secret
/// floor lets through unchanged (`NATIVE_AUTH_ERROR_MESSAGES`): keep the two in step.
pub const TOUCH_ID_SIGNED_ONLY: &str = "This build cannot access the protected Keychain item; reopen a production-entitled build to manage it.";

/// The user closed the Touch ID sheet (Cancel, "Enter Password", or the system took it away):
/// nothing failed.
pub const TOUCH_ID_CANCELLED: &str = "Touch ID authentication was cancelled.";
/// The sheet ended without a match.
pub const TOUCH_ID_FAILED: &str = "Touch ID authentication failed.";

/// LocalAuthentication and the protected Keychain.
pub trait Biometric: Send + Sync {
    /// The build carries the release's Keychain group, so the protected Keychain is there.
    fn entitled(&self) -> bool;
    /// Touch ID can be evaluated now (`touch_id_biometrics_available`); the error is the system's
    /// localized reason.
    fn available(&self) -> Result<(), String>;
    /// Shows the Touch ID sheet and waits for it (`authenticate_touch_id_for_passphrase`).
    fn authenticate(&self) -> Result<(), String>;
    /// Writes a biometry-current-set item (`store_biometry_current_set_passphrase`).
    fn protected_set(
        &self,
        service: &str,
        account: &str,
        secret: &[u8],
    ) -> Result<(), ProtectedError>;
    /// Reads one (the system asks for Touch ID).
    fn protected_get(&self, service: &str, account: &str) -> Result<Vec<u8>, ProtectedError>;
    /// Whether the item exists, without ever showing a prompt (an attributes-only query that
    /// may not interact).
    fn protected_exists(&self, service: &str, account: &str) -> Result<bool, ProtectedError>;
    fn protected_delete(&self, service: &str, account: &str) -> Result<(), ProtectedError>;
}

/// Not a Mac: everything says so.
pub struct Unsupported;

impl Biometric for Unsupported {
    fn entitled(&self) -> bool {
        false
    }
    fn available(&self) -> Result<(), String> {
        Err(TOUCH_ID_DESKTOP_ONLY.to_string())
    }
    fn authenticate(&self) -> Result<(), String> {
        Err(TOUCH_ID_DESKTOP_ONLY.to_string())
    }
    fn protected_set(&self, _: &str, _: &str, _: &[u8]) -> Result<(), ProtectedError> {
        Err(ProtectedError::Unsupported)
    }
    fn protected_get(&self, _: &str, _: &str) -> Result<Vec<u8>, ProtectedError> {
        Err(ProtectedError::Unsupported)
    }
    fn protected_exists(&self, _: &str, _: &str) -> Result<bool, ProtectedError> {
        Err(ProtectedError::Unsupported)
    }
    fn protected_delete(&self, _: &str, _: &str) -> Result<(), ProtectedError> {
        Err(ProtectedError::Unsupported)
    }
}

/// A scripted Touch ID for tests and scenes: no sheet, no Keychain.
pub struct Fake {
    /// `available()`'s answer.
    pub available: Result<(), String>,
    /// `authenticate()`'s answer.
    pub authenticate: Result<(), String>,
    /// The build has the Keychain access group (else protected writes fail with -34018).
    pub entitled: bool,
    pub items: std::sync::Mutex<std::collections::BTreeMap<(String, String), Vec<u8>>>,
    /// Answers for the next protected writes, in order (tests of a refused write).
    pub fail_set: std::sync::Mutex<Vec<ProtectedError>>,
}

impl Fake {
    pub fn new(available: Result<(), String>, entitled: bool) -> Fake {
        Fake {
            available,
            authenticate: Ok(()),
            entitled,
            items: Default::default(),
            fail_set: Default::default(),
        }
    }
}

impl Biometric for Fake {
    fn entitled(&self) -> bool {
        self.entitled
    }
    fn available(&self) -> Result<(), String> {
        self.available.clone()
    }
    fn authenticate(&self) -> Result<(), String> {
        self.available.clone()?;
        self.authenticate.clone()
    }
    fn protected_set(
        &self,
        service: &str,
        account: &str,
        secret: &[u8],
    ) -> Result<(), ProtectedError> {
        if !self.entitled {
            return Err(ProtectedError::MissingEntitlement);
        }
        {
            let mut fails = self.fail_set.lock().expect("fake fails");
            if !fails.is_empty() {
                return Err(fails.remove(0));
            }
        }
        self.items
            .lock()
            .expect("fake items")
            .insert((service.into(), account.into()), secret.to_vec());
        Ok(())
    }
    fn protected_get(&self, service: &str, account: &str) -> Result<Vec<u8>, ProtectedError> {
        if !self.entitled {
            return Err(ProtectedError::MissingEntitlement);
        }
        self.authenticate()
            .map_err(|_| ProtectedError::Status(-128))?;
        self.items
            .lock()
            .expect("fake items")
            .get(&(service.into(), account.into()))
            .cloned()
            .ok_or(ProtectedError::NotFound)
    }
    fn protected_exists(&self, service: &str, account: &str) -> Result<bool, ProtectedError> {
        if !self.entitled {
            return Err(ProtectedError::MissingEntitlement);
        }
        Ok(self
            .items
            .lock()
            .expect("fake items")
            .contains_key(&(service.into(), account.into())))
    }
    fn protected_delete(&self, service: &str, account: &str) -> Result<(), ProtectedError> {
        if !self.entitled {
            return Err(ProtectedError::MissingEntitlement);
        }
        self.items
            .lock()
            .expect("fake items")
            .remove(&(service.into(), account.into()))
            .map(|_| ())
            .ok_or(ProtectedError::NotFound)
    }
}

#[cfg(target_os = "macos")]
pub use macos::{Native, entitled};

/// Not a Mac: no Keychain access group.
#[cfg(not(target_os = "macos"))]
pub fn entitled() -> bool {
    false
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{Biometric, ProtectedError};

    // `LAContext` lives in LocalAuthentication.framework (the Tauri shell links it from build.rs).
    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {}

    /// `errSecInteractionNotAllowed`: the item exists but reading it would need the user.
    const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25_308;

    /// LocalAuthentication.framework `LAPolicy.deviceOwnerAuthenticationWithBiometrics`.
    const LAPOLICY_DEVICE_OWNER_AUTHENTICATION_WITH_BIOMETRICS: i64 = 1;

    pub struct Native;

    /// The running process carries a `keychain-access-groups` entitlement (the Developer ID
    /// build with its provisioning profile). Without one the data-protection Keychain answers
    /// queries with "not found" rather than errSecMissingEntitlement, so a lookup could not tell
    /// "nothing saved" from "cannot see it".
    pub fn entitled() -> bool {
        use core_foundation::array::CFArray;
        use core_foundation::base::{CFRelease, CFType, CFTypeRef, TCFType};
        use core_foundation::string::{CFString, CFStringRef};
        use std::sync::OnceLock;

        unsafe extern "C" {
            fn SecTaskCreateFromSelf(allocator: CFTypeRef) -> CFTypeRef;
            fn SecTaskCopyValueForEntitlement(
                task: CFTypeRef,
                entitlement: CFStringRef,
                error: *mut CFTypeRef,
            ) -> CFTypeRef;
        }

        static ENTITLED: OnceLock<bool> = OnceLock::new();
        *ENTITLED.get_or_init(|| {
            let task = unsafe { SecTaskCreateFromSelf(std::ptr::null()) };
            if task.is_null() {
                return false;
            }
            let key = CFString::new("keychain-access-groups");
            let value = unsafe {
                SecTaskCopyValueForEntitlement(
                    task,
                    key.as_concrete_TypeRef(),
                    std::ptr::null_mut(),
                )
            };
            unsafe { CFRelease(task) };
            if value.is_null() {
                return false;
            }
            // Kassiber's own group, not merely some group: a build provisioned for another one
            // can reach none of Kassiber's protected items and is not the signed release.
            let value = unsafe { CFType::wrap_under_create_rule(value) };
            if value.type_of() != CFArray::<CFType>::type_id() {
                return false;
            }
            let groups: CFArray<CFType> =
                unsafe { CFArray::wrap_under_get_rule(value.as_CFTypeRef() as _) };
            groups.iter().any(|group| {
                group
                    .downcast::<CFString>()
                    .is_some_and(|g| g == KASSIBER_KEYCHAIN_GROUP)
            })
        })
    }

    /// The release's `keychain-access-groups` entry (packaging/macos/Kassiber.entitlements).
    const KASSIBER_KEYCHAIN_GROUP: &str = "6Q4R2C3GJK.at.bitcoinaustria.kassiber";

    fn protected_password_options(
        service: &str,
        account: &str,
    ) -> security_framework::passwords::PasswordOptions {
        use security_framework::passwords::PasswordOptions;
        let mut options = PasswordOptions::new_generic_password(service, account);
        options.use_protected_keychain();
        options
    }

    fn context_if_available() -> Result<objc2::rc::Retained<objc2::runtime::AnyObject>, String> {
        use objc2::msg_send;
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject, Bool};

        let class = AnyClass::get(c"LAContext")
            .ok_or_else(|| "LocalAuthentication is unavailable on this Mac".to_string())?;
        let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
        let mut can_evaluate_error: *mut AnyObject = std::ptr::null_mut();
        let can_evaluate: Bool = unsafe {
            msg_send![&*context, canEvaluatePolicy: LAPOLICY_DEVICE_OWNER_AUTHENTICATION_WITH_BIOMETRICS, error: &mut can_evaluate_error]
        };
        if can_evaluate.as_bool() {
            Ok(context)
        } else {
            Err(
                ns_error_localized_description(can_evaluate_error).unwrap_or_else(|| {
                    "Touch ID is not available or not enrolled for this Mac user.".to_string()
                }),
            )
        }
    }

    fn ns_error_localized_description(error: *mut objc2::runtime::AnyObject) -> Option<String> {
        if error.is_null() {
            return None;
        }
        use objc2::msg_send;
        use objc2_foundation::NSString;
        let description: *mut NSString = unsafe { msg_send![error, localizedDescription] };
        if description.is_null() {
            return None;
        }
        Some(unsafe { &*description }.to_string())
    }

    impl Biometric for Native {
        fn entitled(&self) -> bool {
            entitled()
        }

        fn available(&self) -> Result<(), String> {
            context_if_available().map(|_| ())
        }

        fn authenticate(&self) -> Result<(), String> {
            use block2::RcBlock;
            use objc2::msg_send;
            use objc2::runtime::{AnyObject, Bool};
            use objc2_foundation::NSString;
            use std::sync::mpsc;

            let context = context_if_available()?;
            let reason = NSString::from_str(&super::prompt());
            let (sender, receiver) = mpsc::channel();
            let reply = RcBlock::new(move |success: Bool, error: *mut AnyObject| {
                // LAError: userCancel -2, userFallback -3, systemCancel -4, appCancel -9.
                let code: isize = if error.is_null() {
                    0
                } else {
                    unsafe { msg_send![error, code] }
                };
                let _ = sender.send((success.as_bool(), code));
            });
            unsafe {
                let _: () = msg_send![&*context, evaluatePolicy: LAPOLICY_DEVICE_OWNER_AUTHENTICATION_WITH_BIOMETRICS, localizedReason: &*reason, reply: &*reply];
            }
            match receiver.recv() {
                Ok((true, _)) => Ok(()),
                Ok((false, -2 | -3 | -4 | -9)) => Err(super::TOUCH_ID_CANCELLED.to_string()),
                Ok((false, _)) => Err(super::TOUCH_ID_FAILED.to_string()),
                Err(_) => Err("Touch ID authentication did not return a result.".to_string()),
            }
        }

        fn protected_set(
            &self,
            service: &str,
            account: &str,
            secret: &[u8],
        ) -> Result<(), ProtectedError> {
            use security_framework::access_control::{ProtectionMode, SecAccessControl};
            use security_framework::passwords::{
                AccessControlOptions, set_generic_password_options,
            };

            let mut options = protected_password_options(service, account);
            let access_control = SecAccessControl::create_with_protection(
                Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
                AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
            )
            .map_err(|e| ProtectedError::from_code(e.code()))?;
            options.set_access_control(access_control);
            set_generic_password_options(secret, options)
                .map_err(|e| ProtectedError::from_code(e.code()))
        }

        fn protected_get(&self, service: &str, account: &str) -> Result<Vec<u8>, ProtectedError> {
            // Without the Keychain group a read answers "not found", which would read a signed
            // build's enrollment as gone.
            if !entitled() {
                return Err(ProtectedError::MissingEntitlement);
            }
            use core_foundation::base::{CFRelease, CFType, CFTypeRef, TCFType};
            use core_foundation::boolean::CFBoolean;
            use core_foundation::data::CFData;
            use core_foundation::dictionary::CFDictionary;
            use core_foundation::string::CFString;
            use objc2::msg_send;
            use objc2::rc::Retained;
            use objc2::runtime::{AnyClass, AnyObject};
            use objc2_foundation::NSString;
            use security_framework_sys::item::{kSecReturnData, kSecUseAuthenticationContext};
            use security_framework_sys::keychain_item::SecItemCopyMatching;

            // The item's own Touch ID prompt, with the reason in the user's language.
            let class = AnyClass::get(c"LAContext").ok_or(ProtectedError::Unsupported)?;
            let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
            let reason = NSString::from_str(&super::prompt());
            unsafe {
                let _: () = msg_send![&*context, setLocalizedReason: &*reason];
            }
            let context =
                unsafe { CFType::wrap_under_get_rule(Retained::as_ptr(&context) as CFTypeRef) };
            #[allow(deprecated)] // `query` is the only way to add keys the builder lacks
            let mut query = protected_password_options(service, account).query;
            unsafe {
                query.push((
                    CFString::wrap_under_get_rule(kSecReturnData),
                    CFBoolean::true_value().into_CFType(),
                ));
                query.push((
                    CFString::wrap_under_get_rule(kSecUseAuthenticationContext),
                    context,
                ));
            }
            let params = CFDictionary::from_CFType_pairs(&query);
            let mut found: CFTypeRef = std::ptr::null();
            let status = unsafe { SecItemCopyMatching(params.as_concrete_TypeRef(), &mut found) };
            if status != 0 {
                if !found.is_null() {
                    unsafe { CFRelease(found) };
                }
                return Err(ProtectedError::from_code(status));
            }
            if found.is_null() {
                return Err(ProtectedError::NotFound);
            }
            let data = unsafe { CFData::wrap_under_create_rule(found as _) };
            Ok(data.bytes().to_vec())
        }

        fn protected_delete(&self, service: &str, account: &str) -> Result<(), ProtectedError> {
            security_framework::passwords::delete_generic_password_options(
                protected_password_options(service, account),
            )
            .map_err(|e| ProtectedError::from_code(e.code()))
        }

        fn protected_exists(&self, service: &str, account: &str) -> Result<bool, ProtectedError> {
            use core_foundation::base::{CFRelease, CFType, CFTypeRef, TCFType};
            use core_foundation::boolean::CFBoolean;
            use core_foundation::dictionary::CFDictionary;
            use core_foundation::string::CFString;
            use objc2::msg_send;
            use objc2::rc::Retained;
            use objc2::runtime::{AnyClass, AnyObject, Bool};
            use security_framework_sys::item::{
                kSecReturnAttributes, kSecUseAuthenticationContext,
            };
            use security_framework_sys::keychain_item::SecItemCopyMatching;

            if !entitled() {
                return Err(ProtectedError::MissingEntitlement);
            }
            // A context that may not interact: an item that would need Touch ID answers
            // errSecInteractionNotAllowed instead of showing the sheet.
            let class = AnyClass::get(c"LAContext").ok_or(ProtectedError::Unsupported)?;
            let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
            unsafe {
                let _: () = msg_send![&*context, setInteractionNotAllowed: Bool::YES];
            }
            let context =
                unsafe { CFType::wrap_under_get_rule(Retained::as_ptr(&context) as CFTypeRef) };
            let options = protected_password_options(service, account);
            #[allow(deprecated)] // `query` is the only way to add keys the builder lacks
            let mut query = options.query;
            unsafe {
                query.push((
                    CFString::wrap_under_get_rule(kSecReturnAttributes),
                    CFBoolean::true_value().into_CFType(),
                ));
                query.push((
                    CFString::wrap_under_get_rule(kSecUseAuthenticationContext),
                    context,
                ));
            }
            let params = CFDictionary::from_CFType_pairs(&query);
            let mut found: CFTypeRef = std::ptr::null();
            let status = unsafe { SecItemCopyMatching(params.as_concrete_TypeRef(), &mut found) };
            if !found.is_null() {
                unsafe { CFRelease(found) };
            }
            match status {
                0 | ERR_SEC_INTERACTION_NOT_ALLOWED => Ok(true),
                code => match ProtectedError::from_code(code) {
                    ProtectedError::NotFound => Ok(false),
                    error => Err(error),
                },
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Asks LocalAuthentication whether Touch ID could be evaluated (no sheet, no Keychain).
        /// Ignored by default; run explicitly to see this Mac's answer.
        #[test]
        #[ignore]
        fn native_availability_answers_without_a_prompt() {
            match Native.available() {
                Ok(()) => println!("touch id: available"),
                Err(reason) => println!("touch id: unavailable ({reason})"),
            }
        }

        /// The protected item's lifecycle as an entitled build sees it: written, found without
        /// a prompt, replaced on re-enrolment, read back behind Touch ID (with
        /// `KASSIBER_TOUCH_ID_READ=1`; the sheet appears), deleted. Needs the Keychain group, so it
        /// only passes inside a bundle signed with the Developer ID provisioning profile:
        ///
        /// ```text
        /// cargo test --manifest-path crates/kassiber-desktop/Cargo.toml --no-run
        /// mkdir -p Probe.app/Contents/MacOS
        /// cp <the test executable> Probe.app/Contents/MacOS/probe
        /// cp <a release Kassiber.app>/Contents/embedded.provisionprofile Probe.app/Contents/
        /// # Info.plist: CFBundleIdentifier at.bitcoinaustria.kassiber, CFBundleExecutable probe
        /// codesign -d --entitlements - --xml <a release Kassiber.app> > ent.plist
        /// codesign --force --timestamp=none --options runtime --entitlements ent.plist \
        ///   -s "Developer ID Application: …" Probe.app
        /// Probe.app/Contents/MacOS/probe entitled_bundle_protected_lifecycle --ignored --nocapture
        /// ```
        #[test]
        #[ignore]
        fn entitled_bundle_protected_lifecycle() {
            // The signed release knows it is one, from its own signature.
            assert!(entitled());
            assert_eq!(
                crate::secrets::store::default_secret_store_availability(),
                crate::secrets::store::SecretStoreAvailability::Available {
                    identity_strength: crate::secrets::store::IdentityStrength::Production
                }
            );
            let service = "Kassiber Rune Desktop Test Only (Protected)";
            let account = "rune-protected-probe";
            let _ = Native.protected_delete(service, account);
            assert_eq!(Native.protected_exists(service, account), Ok(false));
            assert_eq!(Native.protected_set(service, account, b"value-one"), Ok(()));
            assert_eq!(Native.protected_exists(service, account), Ok(true));
            assert_eq!(Native.protected_set(service, account, b"value-two"), Ok(()));
            if std::env::var_os("KASSIBER_TOUCH_ID_READ").is_some() {
                assert_eq!(
                    Native.protected_get(service, account),
                    Ok(b"value-two".to_vec())
                );
            }
            assert_eq!(Native.protected_delete(service, account), Ok(()));
            assert_eq!(Native.protected_exists(service, account), Ok(false));
        }

        /// An unsigned build has no Keychain access group: a protected write under a test-only
        /// service must fail with errSecMissingEntitlement (why such a build offers no Touch ID)
        /// and leave nothing behind.
        #[test]
        #[ignore]
        fn unsigned_build_has_no_protected_keychain() {
            let service = "Kassiber Rune Desktop Test Only (Protected)";
            let r =
                Native.protected_set(service, "rune-protected-probe", b"test-value-not-a-secret");
            println!("protected_set: {r:?}");
            if r.is_ok() {
                let _ = Native.protected_delete(service, "rune-protected-probe");
            }
            assert_eq!(r, Err(ProtectedError::MissingEntitlement));
            assert!(!Native.entitled());
            // Nor can it look: the existence check says so instead of "not found".
            assert_eq!(
                Native.protected_exists(service, "rune-protected-probe"),
                Err(ProtectedError::MissingEntitlement)
            );
        }
    }
}
