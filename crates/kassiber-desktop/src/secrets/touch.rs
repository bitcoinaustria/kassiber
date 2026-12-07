//! Touch ID credentials (secret_store.rs's `touch_id_*` and `operator_touch_id_*`), over a
//! [`Keychain`]: the generic store plus [`Biometric`]. The logic, service names, markers, the
//! preview fallback, legacy-item migration and rollback rules are the Tauri shell's, so items it
//! wrote are read, migrated and removed the same way.
//!
//! Desktop Touch ID (per data root, the canonical data-root path is the Keychain account):
//! - Production-entitled builds keep the passphrase as a data-protection item bound to the
//!   current biometry set (`BiometryCurrentSet`).
//! - Builds without the Keychain access group (unsigned, ad-hoc, or signed without the
//!   provisioning profile) get `errSecMissingEntitlement` and fall back to a login-Keychain
//!   copy that the app reads only after its own LocalAuthentication check
//!   (`ApplicationLocalAuthentication`), never replacing a protected enrollment.
//! - A legacy item shared with the CLI (`Kassiber Database Passphrase`) belongs to the desktop
//!   only while the CLI's remembered unlock is off; its first use migrates it.
//!
//! The saved credential itself is the enrollment: a protected item (looked up without a prompt),
//! else the login copy, else the legacy item. The login-Keychain marker only tells a build that
//! cannot see the protected Keychain that an entitled build enrolled, so it does not overwrite
//! that enrollment with a fallback. Login-Keychain items are owned by the build that wrote them:
//! another build (an older or ad-hoc one) cannot delete them (`errSecInvalidOwnerEdit`), so a
//! leftover marker must never decide whether Touch ID is set up or block enrolling again. The
//! passphrase-change stale guard is the CLI's managed setting (`desktop.rs`).

use serde::Serialize;
use zeroize::Zeroizing;

use super::biometric::{Biometric, ProtectedError};
use super::store::{SecretStore, SecretStorePlatform, current_secret_store_platform, zero};

pub const LEGACY_SHARED_PASSPHRASE_SERVICE: &str = "Kassiber Database Passphrase";
#[allow(dead_code)] // the CLI's own item: named so the namespaces stay distinct (tests)
pub const CLI_REMEMBERED_PASSPHRASE_SERVICE: &str = "Kassiber CLI Database Passphrase";
pub const DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE: &str = "Kassiber Desktop Biometric Passphrase";
/// Written by earlier builds; only removed now.
pub const DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE: &str = "Kassiber Desktop Biometric Invalidated";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE: &str = "Kassiber Operator Biometric Passphrase";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const OPERATOR_BIOMETRIC_MARKER_SERVICE: &str = "Kassiber Operator Biometric Enrollment";
pub const DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE: &str =
    "Kassiber Desktop Biometric Enrollment (Current Set)";
/// Written by earlier builds; only removed now.
pub const DESKTOP_APPLICATION_GATE_MARKER_SERVICE: &str =
    "Kassiber Desktop Biometric Enrollment (Application Gate)";

/// A build without the Keychain group found an entitled build's enrollment marker and will not
/// add a second copy beside it. The app words it (with the Keychain Access way out, since the
/// marker can outlive the item when another build owns it).
pub const PROTECTED_ENROLLMENT_ELSEWHERE: &str = "This preview build cannot replace an existing protected Touch ID item; reopen a production-entitled build to update or remove it.";

#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
const OPERATOR_DESKTOP_ONLY: &str =
    "Touch ID operator unlock is only available in the macOS desktop app.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchIdProtection {
    BiometryCurrentSet,
    ApplicationLocalAuthentication,
    LegacyShared,
}

/// `TouchIdPassphraseStatus`, field for field (the web's `TouchIdPassphraseStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TouchIdPassphraseStatus {
    pub platform: SecretStorePlatform,
    pub available: bool,
    pub configured: bool,
    pub stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protection: Option<TouchIdProtection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(rename = "staleGeneration", skip_serializing_if = "Option::is_none")]
    pub stale_generation: Option<String>,
    /// Enrolled in the protected Keychain, but a login-Keychain copy of the passphrase is still
    /// there (another build owns it, so this one could not remove it).
    #[serde(skip)]
    pub retained_copy: Option<&'static str>,
    /// A credential is held for these books, even when `configured` is false because the
    /// passphrase changed elsewhere (`stale`): Forget has something to remove.
    #[serde(skip)]
    pub held: bool,
    /// Held by a signed build in the protected Keychain, which this build (without the Keychain
    /// group) cannot read: Touch ID works only in that build.
    #[serde(skip)]
    pub elsewhere: bool,
}

impl TouchIdPassphraseStatus {
    fn new(platform: SecretStorePlatform, available: bool) -> Self {
        TouchIdPassphraseStatus {
            platform,
            available,
            configured: false,
            stale: false,
            protection: None,
            reason: None,
            stale_generation: None,
            retained_copy: None,
            held: false,
            elsewhere: false,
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
    // ---- Desktop Touch ID -------------------------------------------------------------------

    pub fn status(
        &self,
        account: &str,
        cli_remembered_unlock_enabled: bool,
    ) -> TouchIdPassphraseStatus {
        let platform = if self.macos {
            SecretStorePlatform::Macos
        } else {
            current_secret_store_platform()
        };
        if !self.macos {
            let mut s = TouchIdPassphraseStatus::new(platform, false);
            s.reason = Some(
                "Touch ID passphrase unlock is only available in the macOS desktop app."
                    .to_string(),
            );
            return s;
        }
        // The enrollment is read either way (attributes only, no prompt): a book saved for
        // Touch ID while the sensor is unavailable (clamshell, no fingerprints) still says so,
        // and one never saved stays quiet.
        let available = self.bio.available();
        let mut s = TouchIdPassphraseStatus::new(platform, available.is_ok());
        match self.enrollment(account, cli_remembered_unlock_enabled) {
            Ok(protection) => {
                s.configured = protection.is_some();
                s.held = protection.is_some();
                s.protection = protection;
                // Inferred from the signed build's marker: this build cannot read the item.
                s.elsewhere = protection == Some(TouchIdProtection::BiometryCurrentSet)
                    && matches!(
                        self.bio
                            .protected_exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account),
                        Err(ProtectedError::MissingEntitlement)
                    );
                // Attributes only: no prompt, even for an item another build owns.
                s.retained_copy = (protection == Some(TouchIdProtection::BiometryCurrentSet))
                    .then(|| self.retained_copy(account, cli_remembered_unlock_enabled))
                    .flatten();
            }
            Err(reason) => s.reason = Some(reason),
        }
        if let Err(reason) = available {
            s.reason = Some(reason);
        }
        s
    }

    /// `touch_id_store_passphrase`.
    pub fn store_passphrase(&self, account: &str, passphrase: &str) -> Result<(), String> {
        validate_touch_id_account(account)?;
        if passphrase.is_empty() {
            return Err("database passphrase must not be empty".to_string());
        }
        if !self.macos {
            return Err(ProtectedError::Unsupported.for_user());
        }
        self.bio.available()?;
        let set = || {
            self.bio.protected_set(
                DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
                account,
                passphrase.as_bytes(),
            )
        };
        // An item the update path cannot reach (invalidated by a fingerprint change, say) is
        // replaced: removed, then written again once.
        // Only for the answers such an item gives (authentication failed, interaction not
        // allowed): a cancel or any other failure leaves the working item alone.
        let saved = match set() {
            Err(ProtectedError::Status(-25_293 | -25_308)) => {
                let _ = self
                    .bio
                    .protected_delete(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account);
                set()
            }
            other => other,
        };
        match saved {
            Ok(()) => {
                // The protected item wins over a login copy when both exist, so a copy another
                // build owns (and this one cannot delete) does not undo the enrollment; it is
                // still removed when possible so no second copy of the passphrase lingers.
                let _ = self
                    .store
                    .delete(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account);
                // Only a hint for builds that cannot see the protected item.
                let _ = self.write_protected_marker(account);
            }
            Err(ProtectedError::MissingEntitlement) => {
                if self.protected_marker(account)? {
                    return Err(PROTECTED_ENROLLMENT_ELSEWHERE.to_string());
                }
                self.store.set(
                    DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
                    account,
                    passphrase.as_bytes(),
                )?;
            }
            Err(error) => return Err(error.for_user()),
        }
        self.delete_legacy_markers(account);
        Ok(())
    }

    /// `touch_id_get_passphrase`: None when nothing (current) is saved.
    pub fn get_passphrase(
        &self,
        account: &str,
        cli_remembered_unlock_enabled: bool,
    ) -> Result<Option<Zeroizing<String>>, String> {
        validate_touch_id_account(account)?;
        let Some(protection) = self.enrollment(account, cli_remembered_unlock_enabled)? else {
            return Ok(None);
        };
        let Some(secret) = self.read_for_protection(account, protection)? else {
            return Ok(None);
        };
        utf8(secret).map(Some)
    }

    /// `touch_id_delete_passphrase`.
    pub fn delete_passphrase(
        &self,
        account: &str,
        cli_remembered_unlock_enabled: bool,
    ) -> Result<(), String> {
        validate_touch_id_account(account)?;
        let enrollment = self.enrollment(account, cli_remembered_unlock_enabled)?;
        self.delete_copies(account, enrollment == Some(TouchIdProtection::LegacyShared))?;
        // Markers are not credentials: one another build owns may stay behind harmlessly.
        let _ = self
            .store
            .delete(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, account);
        self.delete_legacy_markers(account);
        Ok(())
    }

    fn enrollment(
        &self,
        account: &str,
        cli_remembered_unlock_enabled: bool,
    ) -> Result<Option<TouchIdProtection>, String> {
        validate_touch_id_account(account)?;
        // A build that can see the protected Keychain keeps Touch ID there only: a login copy
        // (a preview build's, or one left beside a protected item) is never its enrollment, so
        // losing the protected item never falls back to the weaker, app-gated copy.
        let mut sees_protected = false;
        if self.macos {
            match self
                .bio
                .protected_exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
            {
                Ok(true) => return Ok(Some(TouchIdProtection::BiometryCurrentSet)),
                // A marker without its item is a leftover, not an enrollment. This build can see
                // the protected Keychain, so it removes the leftover (when it may): otherwise
                // every build without the group would keep reading it as a signed enrollment.
                Ok(false) => {
                    sees_protected = true;
                    if self.protected_marker(account).unwrap_or(false) {
                        let _ = self
                            .store
                            .delete(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, account);
                    }
                }
                // This build cannot look: an entitled build's marker stands for its item.
                Err(ProtectedError::MissingEntitlement | ProtectedError::Unsupported) => {
                    if self.protected_marker(account)? {
                        return Ok(Some(TouchIdProtection::BiometryCurrentSet));
                    }
                }
                Err(error) => return Err(error.for_user()),
            }
        }
        if !sees_protected
            && self
                .store
                .exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)?
        {
            return Ok(Some(TouchIdProtection::ApplicationLocalAuthentication));
        }
        if legacy_shared_item_belongs_to_desktop(cli_remembered_unlock_enabled)
            && self
                .store
                .exists(LEGACY_SHARED_PASSPHRASE_SERVICE, account)?
        {
            return Ok(Some(TouchIdProtection::LegacyShared));
        }
        Ok(None)
    }

    /// A copy of the passphrase left in the login Keychain beside a protected enrollment (one
    /// another build owns, which this one may not delete): the entry's name, for the user to
    /// remove it.
    fn retained_copy(
        &self,
        account: &str,
        cli_remembered_unlock_enabled: bool,
    ) -> Option<&'static str> {
        let exists = |service| self.store.exists(service, account).unwrap_or(false);
        if exists(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE) {
            Some(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE)
        } else if legacy_shared_item_belongs_to_desktop(cli_remembered_unlock_enabled)
            && exists(LEGACY_SHARED_PASSPHRASE_SERVICE)
        {
            Some(LEGACY_SHARED_PASSPHRASE_SERVICE)
        } else {
            None
        }
    }

    /// An entitled build enrolled this account (the marker builds without the Keychain group
    /// read instead of the protected item).
    fn protected_marker(&self, account: &str) -> Result<bool, String> {
        self.store
            .exists(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, account)
    }

    /// Records the protected enrollment for builds that cannot see it. An existing marker is
    /// kept as it is: rewriting one another build owns would ask for the login password.
    fn write_protected_marker(&self, account: &str) -> Result<(), String> {
        if self.protected_marker(account)? {
            return Ok(());
        }
        self.store
            .set(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, account, b"1")
    }

    /// Removes the markers earlier builds wrote and nothing reads any more, when this build may.
    fn delete_legacy_markers(&self, account: &str) {
        for service in [
            DESKTOP_APPLICATION_GATE_MARKER_SERVICE,
            DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE,
        ] {
            if self.store.exists(service, account).unwrap_or(false) {
                let _ = self.store.delete(service, account);
            }
        }
    }

    fn read_for_protection(
        &self,
        account: &str,
        protection: TouchIdProtection,
    ) -> Result<Option<Vec<u8>>, String> {
        match protection {
            TouchIdProtection::BiometryCurrentSet => self.read_biometry_current_set(account),
            TouchIdProtection::ApplicationLocalAuthentication => {
                self.bio.authenticate()?;
                self.store
                    .get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
            }
            TouchIdProtection::LegacyShared => {
                self.bio.authenticate()?;
                let Some(secret) = self.store.get(LEGACY_SHARED_PASSPHRASE_SERVICE, account)?
                else {
                    return Ok(None);
                };
                let decoded = utf8(secret.clone())?;
                self.store_passphrase(account, &decoded)?;
                drop(decoded);
                // A legacy item this build may not delete (another build owns it) stays: the new
                // enrollment takes precedence, and the status reports the copy left behind
                // (`retained_copy`) rather than refusing every unlock until it is gone.
                let _ = self.store.delete(LEGACY_SHARED_PASSPHRASE_SERVICE, account);
                Ok(Some(secret))
            }
        }
    }

    fn read_biometry_current_set(&self, account: &str) -> Result<Option<Vec<u8>>, String> {
        if !self.macos {
            return Err(ProtectedError::Unsupported.for_user());
        }
        match self
            .bio
            .protected_get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
        {
            Ok(secret) => Ok(Some(secret)),
            Err(ProtectedError::NotFound) => {
                let _ = self
                    .store
                    .delete(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, account);
                Ok(None)
            }
            Err(error) => Err(error.for_user()),
        }
    }

    fn delete_biometry_current_set(&self, account: &str) -> Result<(), String> {
        if !self.macos {
            return Err(ProtectedError::Unsupported.for_user());
        }
        match self
            .bio
            .protected_delete(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account)
        {
            Ok(()) | Err(ProtectedError::NotFound) => Ok(()),
            // A build without the Keychain group has no protected item of its own to remove
            // (a preview build's Forget used to fail on this every time); only a signed build's
            // enrollment, which its marker records, is left that this build cannot remove.
            Err(ProtectedError::MissingEntitlement) if !self.protected_marker(account)? => Ok(()),
            Err(error) => Err(error.for_user()),
        }
    }

    fn delete_copies(&self, account: &str, delete_legacy_shared: bool) -> Result<(), String> {
        let macos = self.macos;
        delete_desktop_passphrase_copies_with_store(
            self.store,
            account,
            delete_legacy_shared,
            |account| {
                if macos {
                    self.delete_biometry_current_set(account)
                } else {
                    Ok(())
                }
            },
        )
    }

    // ---- Operator Touch ID (the broker's helper) --------------------------------------------

    /// `operator_touch_id_store_passphrase`: no preview fallback, ever.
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
        // An existing marker is kept as it is: rewriting one another build owns would ask for
        // the login password, or fail and roll a working enrollment back.
        if self
            .store
            .exists(OPERATOR_BIOMETRIC_MARKER_SERVICE, account)
            .unwrap_or(false)
        {
            return Ok(());
        }
        if let Err(error) = self
            .store
            .set(OPERATOR_BIOMETRIC_MARKER_SERVICE, account, b"1")
        {
            let _ = self.operator_delete(account);
            return Err(error);
        }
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
        self.store
            .delete(OPERATOR_BIOMETRIC_MARKER_SERVICE, account)
    }

    /// `operator_touch_id_configured`: a non-prompting marker check.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
    pub fn operator_configured(&self, account: &str) -> Result<bool, String> {
        validate_operator_touch_id_account(account)?;
        if !self.macos {
            return Err(OPERATOR_DESKTOP_ONLY.to_string());
        }
        if !self
            .store
            .exists(OPERATOR_BIOMETRIC_MARKER_SERVICE, account)?
        {
            return Ok(false);
        }
        // Still non-prompting: where the protected Keychain is visible the item itself decides,
        // and a marker left without it (another build's, or a removed item's) is not an
        // enrollment.
        match self
            .bio
            .protected_exists(OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE, account)
        {
            Ok(false) => {
                let _ = self
                    .store
                    .delete(OPERATOR_BIOMETRIC_MARKER_SERVICE, account);
                Ok(false)
            }
            Ok(true) | Err(_) => Ok(true),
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

fn legacy_shared_item_belongs_to_desktop(cli_remembered_unlock_enabled: bool) -> bool {
    !cli_remembered_unlock_enabled
}

/// Marker state cannot prove that the other Keychain domain is empty: an interrupted mode
/// transition may have left both copies behind. Always attempt both current desktop stores,
/// then report every partial failure. The caller removes enrollment markers only after all
/// cleanup succeeds.
fn delete_desktop_passphrase_copies_with_store<F>(
    store: &dyn SecretStore,
    account: &str,
    delete_legacy_shared: bool,
    mut delete_protected: F,
) -> Result<(), String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    let mut failures = Vec::new();
    if let Err(error) = store.delete(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, account) {
        failures.push(format!("preview fallback: {error}"));
    }
    if let Err(error) = delete_protected(account) {
        failures.push(format!("protected biometric item: {error}"));
    }
    if delete_legacy_shared
        && let Err(error) = store.delete(LEGACY_SHARED_PASSPHRASE_SERVICE, account)
    {
        failures.push(format!("legacy shared item: {error}"));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Desktop credential cleanup is incomplete ({}). Enrollment markers were preserved; retry Forget Touch ID from a build that can access both stores.",
            failures.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::biometric::Fake;
    use super::super::store::{IdentityStrength, MemoryStore, SecretStoreAvailability};
    use super::*;

    fn store() -> MemoryStore {
        MemoryStore::new(SecretStoreAvailability::Available {
            identity_strength: IdentityStrength::Production,
        })
    }

    const ACCOUNT: &str = "/books/demo/data";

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
        assert_ne!(
            OPERATOR_BIOMETRIC_MARKER_SERVICE,
            OPERATOR_BIOMETRIC_PASSPHRASE_SERVICE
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
        let status = kc.status(ACCOUNT, false);
        assert!(!status.available && !status.configured);
        assert!(status.reason.unwrap().contains("macOS desktop app"));
        assert!(kc.operator_configured(&"a".repeat(64)).is_err());
    }

    #[test]
    fn unavailable_biometrics_report_the_system_reason() {
        let s = store();
        let bio = Fake::new(Err("Biometry is not enrolled.".into()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        let status = kc.status(ACCOUNT, false);
        assert_eq!((status.available, status.configured), (false, false));
        assert_eq!(status.reason.as_deref(), Some("Biometry is not enrolled."));
        assert_eq!(
            kc.store_passphrase(ACCOUNT, "pass"),
            Err("Biometry is not enrolled.".into())
        );
    }

    #[test]
    fn entitled_build_enrolls_a_biometry_bound_item_and_reads_it_back() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        assert!(!kc.status(ACCOUNT, false).configured);
        kc.store_passphrase(ACCOUNT, "correct horse").unwrap();
        let status = kc.status(ACCOUNT, false);
        assert!(status.available && status.configured);
        assert_eq!(
            status.protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
        // The secret lives only in the protected item; the login store holds the marker alone.
        assert_eq!(
            s.get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, ACCOUNT)
                .unwrap(),
            None
        );
        assert!(
            s.exists(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT)
                .unwrap()
        );
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("correct horse")
        );
        kc.delete_passphrase(ACCOUNT, false).unwrap();
        let status = kc.status(ACCOUNT, false);
        assert!(!status.configured);
        assert!(bio.items.lock().unwrap().is_empty());
        assert!(
            s.list(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn unentitled_build_falls_back_to_the_app_gated_login_item() {
        let s = store();
        let bio = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "preview pass").unwrap();
        let status = kc.status(ACCOUNT, false);
        assert_eq!(
            status.protection,
            Some(TouchIdProtection::ApplicationLocalAuthentication)
        );
        // The login copy is its own proof; no marker is written for it.
        assert!(
            s.list(DESKTOP_APPLICATION_GATE_MARKER_SERVICE)
                .unwrap()
                .is_empty()
        );
        assert!(
            s.list(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("preview pass")
        );
    }

    #[test]
    fn app_gated_read_requires_a_successful_touch_id_check() {
        let s = store();
        let mut bio = Fake::new(Ok(()), false);
        bio.authenticate = Err("Touch ID authentication was cancelled or failed.".into());
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "preview pass").unwrap();
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false).map(|o| o.is_some()),
            Err("Touch ID authentication was cancelled or failed.".into())
        );
    }

    #[test]
    fn preview_fallback_never_replaces_a_protected_enrollment() {
        // A production enrollment, then a preview build tries to re-enroll.
        let s = store();
        s.set(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT, b"1")
            .unwrap();
        let bio = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        assert!(
            kc.store_passphrase(ACCOUNT, "x")
                .unwrap_err()
                .contains("cannot replace an existing protected Touch ID item")
        );
        assert_eq!(
            s.get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, ACCOUNT)
                .unwrap(),
            None
        );
    }

    /// The wedge seen on a real Mac: an ad-hoc build left an Application Gate marker (and an
    /// old stale marker) without a passphrase, and the signed build may not delete items another
    /// build owns (errSecInvalidOwnerEdit). Status must say "not set up", and enrolling, reading
    /// and forgetting must all work around the leftovers.
    #[test]
    fn leftover_markers_another_build_owns_never_wedge_touch_id() {
        let s = store();
        for service in [
            DESKTOP_APPLICATION_GATE_MARKER_SERVICE,
            DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE,
        ] {
            s.set(service, ACCOUNT, b"1").unwrap();
        }
        let foreign = ForeignOwned {
            inner: &s,
            services: &[
                DESKTOP_APPLICATION_GATE_MARKER_SERVICE,
                DESKTOP_BIOMETRIC_STALE_MARKER_SERVICE,
            ],
        };
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &foreign,
            bio: &bio,
            macos: true,
        };
        let status = kc.status(ACCOUNT, false);
        assert!(status.available && !status.configured && !status.stale);
        assert_eq!(kc.get_passphrase(ACCOUNT, false).unwrap(), None);

        kc.store_passphrase(ACCOUNT, "correct horse").unwrap();
        assert_eq!(
            kc.status(ACCOUNT, false).protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("correct horse")
        );

        kc.delete_passphrase(ACCOUNT, false).unwrap();
        assert!(!kc.status(ACCOUNT, false).configured);
        assert!(bio.items.lock().unwrap().is_empty());
        // The leftovers are still there (nobody here may remove them) and still harmless.
        assert!(
            s.exists(DESKTOP_APPLICATION_GATE_MARKER_SERVICE, ACCOUNT)
                .unwrap()
        );
    }

    /// A login copy another build owns survives a protected enrollment: the enrollment stands
    /// and the status says a copy remains, so the app can tell the user.
    #[test]
    fn a_fallback_copy_another_build_owns_is_reported_after_protected_enrollment() {
        let s = store();
        s.set(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, ACCOUNT, b"old")
            .unwrap();
        let foreign = ForeignOwned {
            inner: &s,
            services: &[DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE],
        };
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &foreign,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "new").unwrap();
        let status = kc.status(ACCOUNT, false);
        assert_eq!(
            status.protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
        assert_eq!(
            status.retained_copy,
            Some(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE)
        );
        // The protected item is what unlocks.
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("new")
        );
        // Without a leftover the flag stays off.
        let clean = store();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &clean,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "p").unwrap();
        assert_eq!(kc.status(ACCOUNT, false).retained_copy, None);
    }

    /// Items another build wrote: this one may read their attributes but not change them.
    struct ForeignOwned<'a> {
        inner: &'a MemoryStore,
        services: &'a [&'a str],
    }

    impl SecretStore for ForeignOwned<'_> {
        fn availability(&self) -> super::super::store::SecretStoreAvailability {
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
        fn list(&self, s: &str) -> Result<Vec<super::super::store::SecretStoreEntryRef>, String> {
            self.inner.list(s)
        }
    }

    #[test]
    fn legacy_shared_item_is_assigned_conservatively_and_migrated_on_use() {
        assert!(legacy_shared_item_belongs_to_desktop(false));
        assert!(!legacy_shared_item_belongs_to_desktop(true));
        let s = store();
        s.set(LEGACY_SHARED_PASSPHRASE_SERVICE, ACCOUNT, b"shared")
            .unwrap();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        // While the CLI remembers the unlock, the shared item is the CLI's.
        assert!(!kc.status(ACCOUNT, true).configured);
        assert_eq!(
            kc.status(ACCOUNT, false).protection,
            Some(TouchIdProtection::LegacyShared)
        );
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("shared")
        );
        assert_eq!(
            s.get(LEGACY_SHARED_PASSPHRASE_SERVICE, ACCOUNT).unwrap(),
            None
        );
        assert_eq!(
            kc.status(ACCOUNT, false).protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
    }

    /// A legacy item this build may not delete no longer blocks the unlock or rolls the new
    /// enrollment back: the protected item takes precedence and the copy is reported.
    #[test]
    fn a_retained_legacy_item_keeps_the_new_enrollment_and_is_reported() {
        let s = store();
        s.set(LEGACY_SHARED_PASSPHRASE_SERVICE, ACCOUNT, b"shared")
            .unwrap();
        let bio = Fake::new(Ok(()), true);
        let failing = FailLegacyDelete { inner: &s };
        let kc = Keychain {
            store: &failing,
            bio: &bio,
            macos: true,
        };
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("shared")
        );
        assert!(s.exists(LEGACY_SHARED_PASSPHRASE_SERVICE, ACCOUNT).unwrap());
        let status = kc.status(ACCOUNT, false);
        assert_eq!(
            status.protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
        assert_eq!(status.retained_copy, Some(LEGACY_SHARED_PASSPHRASE_SERVICE));
    }

    /// A build that can see the protected Keychain never uses a login copy: losing the
    /// protected item does not fall back to the weaker, app-gated copy.
    #[test]
    fn a_signed_build_never_uses_a_login_copy() {
        let s = store();
        s.set(
            DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
            ACCOUNT,
            b"left behind",
        )
        .unwrap();
        let signed = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &signed,
            macos: true,
        };
        assert!(!kc.status(ACCOUNT, false).configured);
        assert_eq!(kc.get_passphrase(ACCOUNT, false).unwrap(), None);
        // The preview build that wrote it still uses it.
        let preview = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &preview,
            macos: true,
        };
        assert_eq!(
            kc.status(ACCOUNT, false).protection,
            Some(TouchIdProtection::ApplicationLocalAuthentication)
        );
    }

    /// Only "authentication failed" or "interaction not allowed" (an item a fingerprint change
    /// invalidated) replaces the existing item; a cancel leaves it alone.
    #[test]
    fn only_an_unreachable_item_is_replaced_on_save() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "first").unwrap();
        bio.fail_set
            .lock()
            .unwrap()
            .push(ProtectedError::Status(-128));
        assert!(kc.store_passphrase(ACCOUNT, "second").is_err());
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("first")
        );
        bio.fail_set
            .lock()
            .unwrap()
            .push(ProtectedError::Status(-25_293));
        kc.store_passphrase(ACCOUNT, "third").unwrap();
        assert_eq!(
            kc.get_passphrase(ACCOUNT, false)
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("third")
        );
    }

    struct FailLegacyDelete<'a> {
        inner: &'a MemoryStore,
    }

    impl SecretStore for FailLegacyDelete<'_> {
        fn availability(&self) -> super::super::store::SecretStoreAvailability {
            self.inner.availability()
        }
        fn get(&self, s: &str, a: &str) -> Result<Option<Vec<u8>>, String> {
            self.inner.get(s, a)
        }
        fn exists(&self, s: &str, a: &str) -> Result<bool, String> {
            self.inner.exists(s, a)
        }
        fn set(&self, s: &str, a: &str, v: &[u8]) -> Result<(), String> {
            self.inner.set(s, a, v)
        }
        fn delete(&self, s: &str, a: &str) -> Result<(), String> {
            if s == LEGACY_SHARED_PASSPHRASE_SERVICE {
                return Err("denied".into());
            }
            self.inner.delete(s, a)
        }
        fn list(&self, s: &str) -> Result<Vec<super::super::store::SecretStoreEntryRef>, String> {
            self.inner.list(s)
        }
    }

    #[test]
    fn a_protected_marker_without_its_item_is_not_an_enrollment() {
        let s = store();
        s.set(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT, b"1")
            .unwrap();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        assert!(!kc.status(ACCOUNT, false).configured);
        assert_eq!(kc.get_passphrase(ACCOUNT, false).unwrap(), None);
        // An entitled build may enroll over it, and forgetting removes it.
        kc.store_passphrase(ACCOUNT, "p").unwrap();
        assert!(kc.status(ACCOUNT, false).configured);
        kc.delete_passphrase(ACCOUNT, false).unwrap();
        assert!(
            !s.exists(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT)
                .unwrap()
        );
    }

    /// Measured on a Mac: without the Keychain group, deleting a protected item answers
    /// errSecMissingEntitlement even when none exists, and Forget in a preview build failed every
    /// time. Only a signed build's recorded enrollment stays as something it cannot remove.
    #[test]
    fn a_preview_build_forgets_its_own_copy_and_leaves_a_signed_enrollment_alone() {
        let s = store();
        let bio = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "preview pass").unwrap();
        kc.delete_passphrase(ACCOUNT, false).unwrap();
        assert!(!kc.status(ACCOUNT, false).configured);
        s.set(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT, b"1")
            .unwrap();
        assert!(kc.delete_passphrase(ACCOUNT, false).is_err());
        assert!(
            s.exists(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT)
                .unwrap()
        );
    }

    /// A signed build that finds its marker without the item removes the leftover on the status
    /// read, so builds without the group stop reading it as a signed enrollment.
    #[test]
    fn a_signed_build_clears_its_orphaned_marker() {
        let s = store();
        s.set(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT, b"1")
            .unwrap();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        assert!(!kc.status(ACCOUNT, false).configured);
        assert!(
            !s.exists(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT)
                .unwrap()
        );
        let preview = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &preview,
            macos: true,
        };
        assert!(!kc.status(ACCOUNT, false).configured);
    }

    #[test]
    fn an_unentitled_build_trusts_the_protected_marker_it_cannot_check() {
        let s = store();
        s.set(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT, b"1")
            .unwrap();
        let bio = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        assert_eq!(
            kc.status(ACCOUNT, false).protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
        // ...but knows it cannot read it: the item belongs to the signed build.
        let status = kc.status(ACCOUNT, false);
        assert!(status.elsewhere && status.held);
        // An entitled build reading its own item is not "elsewhere".
        let s2 = store();
        let bio2 = Fake::new(Ok(()), true);
        let kc2 = Keychain {
            store: &s2,
            bio: &bio2,
            macos: true,
        };
        kc2.store_passphrase(ACCOUNT, "p").unwrap();
        let own = kc2.status(ACCOUNT, false);
        assert!(own.held && !own.elsewhere);
    }

    #[test]
    fn protected_deletion_removes_preview_copy_before_protected_item() {
        let s = store();
        s.set(
            DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
            "book",
            b"preview-copy",
        )
        .unwrap();
        let mut protected_deleted = false;
        delete_desktop_passphrase_copies_with_store(&s, "book", false, |_| {
            protected_deleted = true;
            Ok(())
        })
        .unwrap();
        assert!(protected_deleted);
        assert_eq!(
            s.get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, "book").unwrap(),
            None
        );
    }

    #[test]
    fn protected_deletion_is_still_attempted_when_preview_cleanup_fails() {
        let s = store();
        s.set(
            DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
            "book",
            b"preview-copy",
        )
        .unwrap();
        s.fail_next_delete("preview cleanup failed");
        let mut protected_deleted = false;
        let result = delete_desktop_passphrase_copies_with_store(&s, "book", false, |_| {
            protected_deleted = true;
            Ok(())
        });
        assert!(
            result
                .unwrap_err()
                .contains("preview fallback: preview cleanup failed")
        );
        assert!(protected_deleted);
        assert_eq!(
            s.get(DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE, "book").unwrap(),
            Some(b"preview-copy".to_vec())
        );
    }

    #[test]
    fn a_failed_protected_marker_write_keeps_the_enrollment() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        // The marker is the first login-Keychain write of an entitled enrollment.
        let failing = FailNthSet {
            inner: &s,
            n: std::sync::atomic::AtomicUsize::new(0),
            fail_at: 0,
        };
        let kc = Keychain {
            store: &failing,
            bio: &bio,
            macos: true,
        };
        kc.store_passphrase(ACCOUNT, "p").unwrap();
        assert!(
            !s.exists(DESKTOP_BIOMETRY_CURRENT_SET_MARKER_SERVICE, ACCOUNT)
                .unwrap()
        );
        assert_eq!(
            kc.status(ACCOUNT, false).protection,
            Some(TouchIdProtection::BiometryCurrentSet)
        );
    }

    struct FailNthSet<'a> {
        inner: &'a MemoryStore,
        n: std::sync::atomic::AtomicUsize,
        fail_at: usize,
    }

    impl SecretStore for FailNthSet<'_> {
        fn availability(&self) -> super::super::store::SecretStoreAvailability {
            self.inner.availability()
        }
        fn get(&self, s: &str, a: &str) -> Result<Option<Vec<u8>>, String> {
            self.inner.get(s, a)
        }
        fn exists(&self, s: &str, a: &str) -> Result<bool, String> {
            self.inner.exists(s, a)
        }
        fn set(&self, s: &str, a: &str, v: &[u8]) -> Result<(), String> {
            if self.n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == self.fail_at {
                return Err("marker denied".into());
            }
            self.inner.set(s, a, v)
        }
        fn delete(&self, s: &str, a: &str) -> Result<(), String> {
            self.inner.delete(s, a)
        }
        fn list(&self, s: &str) -> Result<Vec<super::super::store::SecretStoreEntryRef>, String> {
            self.inner.list(s)
        }
    }

    #[test]
    fn operator_touch_id_status_uses_a_non_prompting_marker() {
        let s = store();
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &bio,
            macos: true,
        };
        let account = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert!(!kc.operator_configured(account).unwrap());
        kc.operator_store(account, b"pass").unwrap();
        assert!(kc.operator_configured(account).unwrap());
        // A marker left without its item (another build's, a removed item's) is no enrollment
        // where the item can be checked, and the leftover goes.
        bio.items.lock().unwrap().clear();
        assert!(!kc.operator_configured(account).unwrap());
        assert!(
            !s.exists(OPERATOR_BIOMETRIC_MARKER_SERVICE, account)
                .unwrap()
        );
        // A build that cannot check trusts the marker.
        s.set(OPERATOR_BIOMETRIC_MARKER_SERVICE, account, b"1")
            .unwrap();
        let preview = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &preview,
            macos: true,
        };
        assert!(kc.operator_configured(account).unwrap());
    }

    /// An operator marker another build owns cannot be rewritten: enrolling keeps it rather than
    /// rolling the new item back.
    #[test]
    fn operator_enrollment_survives_a_marker_another_build_owns() {
        let s = store();
        let account = "b".repeat(64);
        s.set(OPERATOR_BIOMETRIC_MARKER_SERVICE, &account, b"1")
            .unwrap();
        let foreign = ForeignOwned {
            inner: &s,
            services: &[OPERATOR_BIOMETRIC_MARKER_SERVICE],
        };
        let bio = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &foreign,
            bio: &bio,
            macos: true,
        };
        kc.operator_store(&account, b"pass").unwrap();
        assert!(kc.operator_configured(&account).unwrap());
    }

    #[test]
    fn operator_items_have_no_preview_fallback() {
        let s = store();
        let account = "a".repeat(64);
        let unentitled = Fake::new(Ok(()), false);
        let kc = Keychain {
            store: &s,
            bio: &unentitled,
            macos: true,
        };
        assert!(
            kc.operator_store(&account, b"pass")
                .unwrap_err()
                .contains("production-entitled")
        );
        assert!(
            !s.exists(OPERATOR_BIOMETRIC_MARKER_SERVICE, &account)
                .unwrap()
        );
        let entitled = Fake::new(Ok(()), true);
        let kc = Keychain {
            store: &s,
            bio: &entitled,
            macos: true,
        };
        kc.operator_store(&account, b"pass").unwrap();
        assert!(kc.operator_configured(&account).unwrap());
        assert_eq!(
            kc.operator_get(&account)
                .unwrap()
                .as_deref()
                .map(Vec::as_slice),
            Some(&b"pass"[..])
        );
        kc.operator_delete(&account).unwrap();
        assert!(!kc.operator_configured(&account).unwrap());
        assert_eq!(kc.operator_get(&account).unwrap(), None);
    }

    #[test]
    fn operator_touch_id_account_is_a_lowercase_sha256_digest() {
        assert!(validate_operator_touch_id_account(&"a".repeat(64)).is_ok());
        assert!(validate_operator_touch_id_account(&"A".repeat(64)).is_err());
        assert!(validate_operator_touch_id_account("short").is_err());
        assert!(validate_operator_touch_id_account(&format!("{}\n", "a".repeat(64))).is_err());
    }
}
