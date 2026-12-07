//! Touch ID credentials (secret_store.rs's `touch_id_*` and `operator_touch_id_*`), over a
//! [`Keychain`]: the generic store plus [`Biometric`].
//!
//! Touch ID works only in the signed app. The passphrase is a data-protection Keychain item bound
//! to the current biometry set (`BiometryCurrentSet`), and that Keychain needs the release's
//! access group, which only the Developer ID build with its provisioning profile carries.
//! Unsigned, ad-hoc and development builds do not offer Touch ID at all: they have no store that
//! is as strong, and a weaker copy of the passphrase is not worth the convenience.
//!
//! The item is the enrollment: its existence is looked up without a prompt, and reading it shows
//! the item's own Touch ID sheet. A fingerprint change makes it unreadable; saving again replaces
//! it.
//!
//! Desktop Touch ID is per data root: the canonical data-root path is the Keychain account. The
//! passphrase-change stale guard is the CLI's managed setting (`desktop.rs`).
//!
//! Earlier builds also kept login-Keychain items: an app-gated copy of the passphrase (preview
//! builds), enrollment markers, and an item shared with the CLI. Nothing reads them now. Saving
//! and forgetting remove the ones this build may remove; login-Keychain items belong to the build
//! that wrote them, so another build's are refused without a prompt and stay until deleted in
//! Keychain Access.

use zeroize::Zeroizing;

use super::biometric::{Biometric, ProtectedError, TOUCH_ID_DESKTOP_ONLY};
use super::store::{SecretStore, SecretStorePlatform, current_secret_store_platform, zero};

pub const DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE: &str = "Kassiber Desktop Biometric Passphrase";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE: &str = "Kassiber Operator Biometric Passphrase";
#[allow(dead_code)] // the CLI's own item: named so the namespaces stay distinct (tests)
pub const CLI_REMEMBERED_PASSPHRASE_SERVICE: &str = "Kassiber CLI Database Passphrase";

/// Login-Keychain items earlier builds wrote; only removed now.
pub const LEGACY_SHARED_PASSPHRASE_SERVICE: &str = "Kassiber Database Passphrase";
pub const DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE: &str = "Kassiber Desktop Biometric Invalidated";
pub const DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE: &str =
    "Kassiber Desktop Biometric Enrollment (Current Set)";
pub const DESKTOP_APPLICATION_GATE_MARKER_SERVICE: &str =
    "Kassiber Desktop Biometric Enrollment (Application Gate)";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const OPERATOR_BIOMETRIC_MARKER_SERVICE: &str = "Kassiber Operator Biometric Enrollment";

#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
const OPERATOR_DESKTOP_ONLY: &str =
    "Touch ID operator unlock is only available in the macOS desktop app.";

/// `TouchIdPassphraseStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TouchIdPassphraseStatus {
    pub platform: SecretStorePlatform,
    pub available: bool,
    pub configured: bool,
    pub stale: bool,
    pub reason: Option<String>,
    pub stale_generation: Option<String>,
    /// A credential is held for these books, even when `configured` is false because the
    /// passphrase changed elsewhere (`stale`): Forget has something to remove.
    pub held: bool,
}

impl TouchIdPassphraseStatus {
    fn new(platform: SecretStorePlatform, available: bool) -> Self {
        TouchIdPassphraseStatus {
            platform,
            available,
            configured: false,
            stale: false,
            reason: None,
            stale_generation: None,
            held: false,
        }
    }
}

/// The stores Touch ID works against. `macos` is false off a Mac (and in tests that say so).
pub struct Keychain<'a> {
    pub store: &'a dyn SecretStore,
    pub bio: &'a dyn Biometric,
    pub macos: bool,
}

impl Keychain<'_> {
    /// Touch ID exists in this build: a Mac, and the signed app's Keychain group.
    pub fn supported(&self) -> Result<(), String> {
        if !self.macos {
            return Err(TOUCH_ID_DESKTOP_ONLY.to_string());
        }
        if !self.bio.entitled() {
            return Err(ProtectedError::MissingEntitlement.for_user());
        }
        Ok(())
    }

    // ---- Desktop Touch ID -------------------------------------------------------------------

    pub fn status(&self, account: &str) -> TouchIdPassphraseStatus {
        let platform = if self.macos {
            SecretStorePlatform::Macos
        } else {
            current_secret_store_platform()
        };
        if let Err(reason) = self.supported() {
            let mut s = TouchIdPassphraseStatus::new(platform, false);
            s.reason = Some(reason);
            return s;
        }
        // The enrollment is read either way (attributes only, no prompt): a book saved for
        // Touch ID while the sensor is unavailable (clamshell, no fingerprints) still says so,
        // and one never saved stays quiet.
        let available = self.bio.available();
        let mut s = TouchIdPassphraseStatus::new(platform, available.is_ok());
        match self.saved(account) {
            Ok(saved) => {
                s.configured = saved;
                s.held = saved;
            }
            Err(reason) => s.reason = Some(reason),
        }
        if let Err(reason) = available {
            s.reason = Some(reason);
        }
        s
    }

    /// `touch_id_store_passphrase`. `cli_owns_legacy`: the shared legacy item is the CLI's (its
    /// remembered unlock), so it is not the desktop's to remove.
    pub fn store_passphrase(
        &self,
        account: &str,
        passphrase: &str,
        cli_owns_legacy: bool,
    ) -> Result<(), String> {
        validate_touch_id_account(account)?;
        if passphrase.is_empty() {
            return Err("database passphrase must not be empty".to_string());
        }
        self.supported()?;
        self.bio.available()?;
        let set = || {
            self.bio.protected_set(
                DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
                account,
                passphrase.as_bytes(),
            )
        };
        // An item the update path cannot reach (invalidated by a fingerprint change, say) is
        // replaced: removed, then written again once. Only for the answers such an item gives
        // (authentication failed, interaction not allowed): a cancel or any other failure leaves
        // the working item alone.
        let saved = match set() {
            Err(ProtectedError::Status(-25_293 | -25_308)) => {
                let _ = self
                    .bio
                    .protected_delete(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account);
                set()
            }
            other => other,
        };
        saved.map_err(|e| e.for_user())?;
        self.remove_leftovers(account, cli_owns_legacy);
        Ok(())
    }

    /// `touch_id_get_passphrase`: None when nothing is saved. Reading shows the Touch ID sheet.
    pub fn get_passphrase(&self, account: &str) -> Result<Option<Zeroizing<String>>, String> {
        validate_touch_id_account(account)?;
        self.supported()?;
        match self
            .bio
            .protected_get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
        {
            Ok(secret) => utf8(secret).map(Some),
            Err(ProtectedError::NotFound) => Ok(None),
            Err(error) => Err(error.for_user()),
        }
    }

    /// `touch_id_delete_passphrase`. A build without Touch ID has no item to remove; it still
    /// clears the login-Keychain leftovers it owns. Forgetting promises the passphrase is gone,
    /// so an earlier build's login-Keychain copy that stays (another build owns it) is an error:
    /// the caller tells the user which entry to delete in Keychain Access.
    pub fn delete_passphrase(&self, account: &str, cli_owns_legacy: bool) -> Result<(), String> {
        validate_touch_id_account(account)?;
        if !self.macos {
            return Ok(());
        }
        if self.bio.entitled() {
            match self
                .bio
                .protected_delete(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
            {
                Ok(()) | Err(ProtectedError::NotFound) => {}
                Err(error) => return Err(error.for_user()),
            }
        }
        self.remove_leftovers(account, cli_owns_legacy);
        if self
            .store
            .exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
            .unwrap_or(false)
        {
            return Err("The credential remained in the native store after deletion.".to_string());
        }
        Ok(())
    }

    /// The protected item exists (attributes only: never a prompt).
    fn saved(&self, account: &str) -> Result<bool, String> {
        validate_touch_id_account(account)?;
        self.bio
            .protected_exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
            .map_err(|e| e.for_user())
    }

    /// Removes what earlier builds kept in the login Keychain for this account, where this build
    /// may. Best effort: another build's items are refused without a prompt and stay, harmless,
    /// since nothing reads them.
    fn remove_leftovers(&self, account: &str, cli_owns_legacy: bool) {
        let legacy = (!cli_owns_legacy).then_some(LEGACY_SHARED_PASSPHRASE_SERVICE);
        for service in [
            Some(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE),
            Some(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE),
            Some(DESKTOP_APPLICATION_GATE_MARKER_SERVICE),
            Some(DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE),
            legacy,
        ]
        .into_iter()
        .flatten()
        {
            if self.store.exists(service, account).unwrap_or(false) {
                let _ = self.store.delete(service, account);
            }
        }
    }

    // ---- Operator Touch ID (the broker's helper) --------------------------------------------

    /// `operator_touch_id_store_passphrase`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    pub fn operator_store(&self, account: &str, passphrase: &[u8]) -> Result<(), String> {
        if !self.macos {
            return Err(OPERATOR_DESKTOP_ONLY.to_string());
        }
        validate_operator_touch_id_account(account)?;
        if passphrase.is_empty() {
            return Err("database passphrase must not be empty".to_string());
        }
        self.bio.available()?;
        self.bio
            .protected_set(OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE, account, passphrase)
            .map_err(|e| e.for_user())?;
        self.remove_operator_marker(account);
        Ok(())
    }

    /// `operator_touch_id_get_passphrase`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    pub fn operator_get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        if !self.macos {
            return Err(OPERATOR_DESKTOP_ONLY.to_string());
        }
        validate_operator_touch_id_account(account)?;
        self.bio.available()?;
        match self
            .bio
            .protected_get(OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE, account)
        {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(ProtectedError::NotFound) => Ok(None),
            Err(error) => Err(error.for_user()),
        }
    }

    /// `operator_touch_id_delete_passphrase`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    pub fn operator_delete(&self, account: &str) -> Result<(), String> {
        if !self.macos {
            return Err(OPERATOR_DESKTOP_ONLY.to_string());
        }
        validate_operator_touch_id_account(account)?;
        match self
            .bio
            .protected_delete(OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE, account)
        {
            Ok(()) | Err(ProtectedError::NotFound) => {}
            Err(error) => return Err(error.for_user()),
        }
        self.remove_operator_marker(account);
        Ok(())
    }

    /// `operator_touch_id_configured`: the item exists (attributes only: never a prompt).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    pub fn operator_configured(&self, account: &str) -> Result<bool, String> {
        validate_operator_touch_id_account(account)?;
        if !self.macos {
            return Err(OPERATOR_DESKTOP_ONLY.to_string());
        }
        self.bio
            .protected_exists(OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE, account)
            .map_err(|e| e.for_user())
    }

    /// The marker earlier builds kept beside the operator item; best effort, as for the desktop.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    fn remove_operator_marker(&self, account: &str) {
        if self
            .store
            .exists(OPERATOR_BIOMETRIC_MARKER_SERVICE, account)
            .unwrap_or(false)
        {
            let _ = self
                .store
                .delete(OPERATOR_BIOMETRIC_MARKER_SERVICE, account);
        }
    }
}

/// A stored passphrase as text; the bytes are cleared either way.
fn utf8(mut secret: Vec<u8>) -> Result<Zeroizing<String>, String> {
    match std::str::from_utf8(&secret) {
        Ok(text) => {
            let out = Zeroizing::new(text.to_owned());
            zero(&mut secret);
            Ok(out)
        }
        Err(_) => {
            zero(&mut secret);
            Err("stored database passphrase is not UTF-8".to_string())
        }
    }
}

pub fn validate_touch_id_account(account: &str) -> Result<(), String> {
    if account.trim().is_empty() {
        return Err("Touch ID account is missing.".to_string());
    }
    Ok(())
}

/// The broker names an operator item by a lowercase SHA-256 digest.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub fn validate_operator_touch_id_account(account: &str) -> Result<(), String> {
    if account.len() != 64
        || !account
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("Touch ID operator account is invalid.".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::biometric::Fake;
    use super::super::store::{
        IdentityStrength, MemoryStore, SecretStoreAvailability, SecretStoreEntryRef,
    };
    use super::*;

    fn store() -> MemoryStore {
        MemoryStore::new(SecretStoreAvailability::Available {
            identity_strength: IdentityStrength::Production,
        })
    }

    const ACCOUNT: &str = "/books/demo/data";

    fn keychain<'a>(store: &'a dyn SecretStore, bio: &'a Fake) -> Keychain<'a> {
        Keychain {
            store,
            bio,
            macos: true,
        }
    }

    fn read(kc: &Keychain) -> Option<String> {
        kc.get_passphrase(ACCOUNT)
            .unwrap()
            .map(|s| s.as_str().to_owned())
    }

    /// Every login-Keychain service an earlier build wrote for one desktop account.
    const LEFTOVERS: [&str; 4] = [
        DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
        DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE,
        DESKTOP_APPLICATION_GATE_MARKER_SERVICE,
        DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE,
    ];

    #[test]
    fn desktop_and_cli_passphrase_namespaces_are_distinct() {
        assert_eq!(
            LEGACY_SHARED_PASSPHRASE_SERVICE,
            "Kassiber Database Passphrase"
        );
        assert_eq!(
            CLI_REMEMBERED_PASSPHRASE_SERVICE,
            "Kassiber CLI Database Passphrase"
        );
        assert_eq!(
            DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
            "Kassiber Desktop Biometric Passphrase"
        );
        assert_eq!(
            DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE,
            "Kassiber Desktop Biometric Invalidated"
        );
        assert_eq!(
            OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE,
            "Kassiber Operator Biometric Passphrase"
        );
        assert_eq!(
            OPERATOR_BIOMETRIC_MARKER_SERVICE,
            "Kassiber Operator Biometric Enrollment"
        );
        assert_eq!(
            DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE,
            "Kassiber Desktop Biometric Enrollment (Current Set)"
        );
        assert_eq!(
            DESKTOP_APPLICATION_GATE_MARKER_SERVICE,
            "Kassiber Desktop Biometric Enrollment (Application Gate)"
        );
        assert_ne!(
            CLI_REMEMBERED_PASSPHRASE_SERVICE,
            DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE
        );
        assert_ne!(
            OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE,
            DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE
        );
    }

    #[test]
    fn off_a_mac_touch_id_is_unavailable() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: false,
        };
        let status = kc.status(ACCOUNT);
        assert!(!status.available && !status.configured);
        assert!(status.reason.unwrap().contains("macOS desktop app"));
        assert!(kc.operator_configured(&"a".repeat(64)).is_err());
        assert_eq!(kc.delete_passphrase(ACCOUNT, false), Ok(()));
    }

    /// Unsigned, ad-hoc and development builds have no protected Keychain: Touch ID is not
    /// offered, nothing is saved anywhere, and Forget has nothing to fail on.
    #[test]
    fn a_build_without_the_keychain_group_has_no_touch_id() {
        let s = store();
        let bio = Fake::new(Ok(()), false);
        let kc = keychain(&s, &bio);
        let status = kc.status(ACCOUNT);
        assert!(!status.available && !status.configured);
        assert_eq!(
            status.reason,
            Some(ProtectedError::MissingEntitlement.for_user())
        );
        assert_eq!(
            kc.store_passphrase(ACCOUNT, "pass", false),
            Err(ProtectedError::MissingEntitlement.for_user())
        );
        assert!(
            s.list(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE)
                .unwrap()
                .is_empty()
        );
        assert!(kc.get_passphrase(ACCOUNT).is_err());
        // Its own leftovers from an earlier preview build still go.
        s.set(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, ACCOUNT, b"old")
            .unwrap();
        assert_eq!(kc.delete_passphrase(ACCOUNT, false), Ok(()));
        assert!(
            !s.exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, ACCOUNT)
                .unwrap()
        );
    }

    #[test]
    fn unavailable_biometrics_report_the_system_reason() {
        let s = store();
        let bio = Fake::new(Err("Biometry is not enrolled.".into()), true);
        let kc = keychain(&s, &bio);
        let status = kc.status(ACCOUNT);
        assert_eq!((status.available, status.configured), (false, false));
        assert_eq!(status.reason.as_deref(), Some("Biometry is not enrolled."));
        assert_eq!(
            kc.store_passphrase(ACCOUNT, "pass", false),
            Err("Biometry is not enrolled.".into())
        );
    }

    #[test]
    fn the_signed_build_enrolls_a_biometry_bound_item_and_reads_it_back() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        let kc = keychain(&s, &bio);
        assert!(!kc.status(ACCOUNT).configured);
        assert_eq!(read(&kc), None);
        kc.store_passphrase(ACCOUNT, "correct horse", false)
            .unwrap();
        let status = kc.status(ACCOUNT);
        assert!(status.available && status.configured);
        // The secret lives only in the protected item; the login Keychain holds nothing.
        for service in LEFTOVERS {
            assert!(s.list(service).unwrap().is_empty(), "{service}");
        }
        assert_eq!(read(&kc).as_deref(), Some("correct horse"));
        kc.delete_passphrase(ACCOUNT, false).unwrap();
        assert!(!kc.status(ACCOUNT).configured);
        assert!(bio.items.lock().unwrap().is_empty());
    }

    #[test]
    fn a_cancelled_read_is_an_error_not_a_missing_passphrase() {
        let s = store();
        let mut bio = Fake::new(Ok(()), true);
        bio.authenticate = Err("cancelled".into());
        let kc = keychain(&s, &bio);
        kc.store_passphrase(ACCOUNT, "p", false).unwrap();
        assert_eq!(
            kc.get_passphrase(ACCOUNT).map(|o| o.is_some()),
            Err(ProtectedError::Status(-128).for_user())
        );
    }

    /// What earlier builds left in the login Keychain never decides anything: an Application Gate
    /// marker without a passphrase (the wedge seen on a real Mac), a Current Set marker, a preview
    /// copy. Saving removes them where this build may, and leaves another build's in place.
    #[test]
    fn leftovers_from_earlier_builds_never_decide_and_go_when_they_may() {
        for foreign in [false, true] {
            let s = store();
            for service in LEFTOVERS {
                s.set(service, ACCOUNT, b"1").unwrap();
            }
            let owned = ForeignOwned {
                inner: &s,
                services: if foreign { &LEFTOVERS } else { &[] },
            };
            let bio = Fake::new(Ok(()), true);
            let kc = keychain(&owned, &bio);
            let status = kc.status(ACCOUNT);
            assert!(status.available && !status.configured && !status.stale);
            assert_eq!(read(&kc), None);

            kc.store_passphrase(ACCOUNT, "correct horse", false)
                .unwrap();
            assert!(kc.status(ACCOUNT).configured);
            assert_eq!(read(&kc).as_deref(), Some("correct horse"));
            for service in LEFTOVERS {
                assert_eq!(s.exists(service, ACCOUNT).unwrap(), foreign, "{service}");
            }

            // Forgetting promises the passphrase is gone: a copy another build owns is reported
            // (the markers it leaves are harmless and are not).
            assert_eq!(
                kc.delete_passphrase(ACCOUNT, false).is_err(),
                foreign,
                "a remaining copy is an error"
            );
            assert!(!kc.status(ACCOUNT).configured);
            assert!(bio.items.lock().unwrap().is_empty());
        }
    }

    /// The shared legacy item is the desktop's to remove only while the CLI does not remember
    /// its unlock with it.
    #[test]
    fn the_shared_legacy_item_goes_only_when_the_cli_does_not_use_it() {
        for cli_owns_legacy in [true, false] {
            let s = store();
            s.set(LEGACY_SHARED_PASSPHRASE_SERVICE, ACCOUNT, b"shared")
                .unwrap();
            let bio = Fake::new(Ok(()), true);
            let kc = keychain(&s, &bio);
            // Never an enrollment.
            assert!(!kc.status(ACCOUNT).configured);
            kc.store_passphrase(ACCOUNT, "p", cli_owns_legacy).unwrap();
            assert_eq!(
                s.exists(LEGACY_SHARED_PASSPHRASE_SERVICE, ACCOUNT).unwrap(),
                cli_owns_legacy
            );
        }
    }

    /// Only "authentication failed" or "interaction not allowed" (an item a fingerprint change
    /// invalidated) replaces the existing item; a cancel leaves it alone.
    #[test]
    fn only_an_unreachable_item_is_replaced_on_save() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        let kc = keychain(&s, &bio);
        kc.store_passphrase(ACCOUNT, "first", false).unwrap();
        bio.fail_set
            .lock()
            .unwrap()
            .push(ProtectedError::Status(-128));
        assert!(kc.store_passphrase(ACCOUNT, "second", false).is_err());
        assert_eq!(read(&kc).as_deref(), Some("first"));
        bio.fail_set
            .lock()
            .unwrap()
            .push(ProtectedError::Status(-25_293));
        kc.store_passphrase(ACCOUNT, "third", false).unwrap();
        assert_eq!(read(&kc).as_deref(), Some("third"));
    }

    /// Items another build wrote: this one may read their attributes but not change them
    /// (`errSecInvalidOwnerEdit`, without a prompt).
    struct ForeignOwned<'a> {
        inner: &'a MemoryStore,
        services: &'a [&'a str],
    }

    impl SecretStore for ForeignOwned<'_> {
        fn availability(&self) -> SecretStoreAvailability {
            self.inner.availability()
        }
        fn get(&self, s: &str, a: &str) -> Result<Option<Vec<u8>>, String> {
            self.inner.get(s, a)
        }
        fn exists(&self, s: &str, a: &str) -> Result<bool, String> {
            self.inner.exists(s, a)
        }
        fn set(&self, s: &str, a: &str, v: &[u8]) -> Result<(), String> {
            if self.services.contains(&s) && self.inner.exists(s, a)? {
                return Err("secret_store_locked_or_denied".into());
            }
            self.inner.set(s, a, v)
        }
        fn delete(&self, s: &str, a: &str) -> Result<(), String> {
            if self.services.contains(&s) && self.inner.exists(s, a)? {
                return Err("secret_store_locked_or_denied".into());
            }
            self.inner.delete(s, a)
        }
        fn list(&self, s: &str) -> Result<Vec<SecretStoreEntryRef>, String> {
            self.inner.list(s)
        }
    }

    #[test]
    fn operator_touch_id_lives_in_the_protected_item_alone() {
        let s = store();
        let account = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        // A marker an earlier build left is no enrollment, and goes with the next save.
        s.set(OPERATOR_BIOMETRIC_MARKER_SERVICE, account, b"1")
            .unwrap();
        let bio = Fake::new(Ok(()), true);
        let kc = keychain(&s, &bio);
        assert!(!kc.operator_configured(account).unwrap());
        kc.operator_store(account, b"pass").unwrap();
        assert!(kc.operator_configured(account).unwrap());
        assert!(
            !s.exists(OPERATOR_BIOMETRIC_MARKER_SERVICE, account)
                .unwrap()
        );
        assert_eq!(
            kc.operator_get(account)
                .unwrap()
                .as_deref()
                .map(Vec::as_slice),
            Some(&b"pass"[..])
        );
        kc.operator_delete(account).unwrap();
        assert!(!kc.operator_configured(account).unwrap());
        assert_eq!(kc.operator_get(account).unwrap(), None);
        // A build without the Keychain group cannot enroll one.
        let unentitled = Fake::new(Ok(()), false);
        let kc = keychain(&s, &unentitled);
        assert_eq!(
            kc.operator_store(account, b"pass"),
            Err(ProtectedError::MissingEntitlement.for_user())
        );
    }

    /// The operator helper prints its failures after `kassiber native auth: `, and the log's
    /// secret floor lets only its known texts through (`NATIVE_AUTH_ERROR_MESSAGES`): a reworded
    /// one would reach the log redacted.
    #[test]
    fn operator_helper_texts_pass_the_secret_floor() {
        let allowed = include_str!("../../../envelope/src/redaction.rs");
        for text in [
            ProtectedError::MissingEntitlement.for_user(),
            ProtectedError::NotFound.for_user(),
            OPERATOR_DESKTOP_ONLY.to_string(),
            validate_operator_touch_id_account("x").unwrap_err(),
            "database passphrase must not be empty".to_string(),
        ] {
            assert!(allowed.contains(&format!("\"{text}\"")), "{text}");
        }
    }

    #[test]
    fn operator_touch_id_account_is_a_lowercase_sha256_digest() {
        assert!(validate_operator_touch_id_account(&"a".repeat(64)).is_ok());
        assert!(validate_operator_touch_id_account(&"A".repeat(64)).is_err());
        assert!(validate_operator_touch_id_account("short").is_err());
        assert!(validate_operator_touch_id_account(&format!("{}\n", "a".repeat(64))).is_err());
    }
}
