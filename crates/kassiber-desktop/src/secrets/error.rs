//! Touch ID and Keychain failures, typed. `Display` is the English text: what the RAM log ring
//! keeps and what the operator helper prints after `kassiber native auth: ` (those texts are on
//! the log's secret-floor allowlist, so they stay word for word). [`TouchError::text`] is what
//! the screen shows, in the user's language. Text macOS wrote (LocalAuthentication's localized
//! reasons, such as "no fingerprints enrolled") is already in the user's language and is shown
//! as it is.

use std::fmt;

use crate::i18n::{t, tr};

use super::biometric::{
    ProtectedError, TOUCH_ID_CANCELLED, TOUCH_ID_DESKTOP_ONLY, TOUCH_ID_FAILED,
    TOUCH_ID_SIGNED_ONLY,
};

/// `errSecUserCanceled`: the protected item's own Touch ID sheet was cancelled.
const ERR_SEC_USER_CANCELED: i32 = -128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TouchError {
    /// Not a Mac.
    DesktopOnly,
    /// A build without the release's Keychain group (`errSecMissingEntitlement`).
    SignedOnly,
    /// `errSecItemNotFound` where an item was expected.
    NotFound,
    /// Any other OSStatus from the protected Keychain (`errSecUserCanceled` is a cancel).
    Protected(i32),
    /// The Touch ID sheet was closed (Cancel, "Enter Password", or the system took it away).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // LocalAuthentication only
    Cancelled,
    /// The sheet ended without a match.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // LocalAuthentication only
    Failed,
    /// The sheet's callback never came.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // LocalAuthentication only
    NoResult,
    /// LocalAuthentication is missing on this Mac.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // LocalAuthentication only
    Unavailable,
    /// Touch ID cannot be evaluated, and macOS gave no reason.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // LocalAuthentication only
    NotEnrolled,
    /// LocalAuthentication's own reason, already in the user's language.
    System(String),
    EmptyPassphrase,
    MissingAccount,
    NotUtf8,
    /// The stale guard moved since the status the caller saw.
    StateChanged,
    /// The managed settings could not be read or written: the English detail.
    Settings(String),
    /// The lifecycle lock is poisoned.
    Lifecycle,
    /// The credential read from the pre-migration account could not be saved under the
    /// current one, or the old one could not be removed.
    FollowMigration(Box<TouchError>),
    MigrationCleanup(Box<TouchError>),
    /// An earlier build's login-Keychain copy of the passphrase stayed after Forget (another
    /// build owns it).
    CopyRemains,
    /// The operator helper off a Mac.
    OperatorDesktopOnly,
    /// The broker named the operator item by something other than a SHA-256 digest.
    OperatorAccount,
}

impl From<ProtectedError> for TouchError {
    fn from(e: ProtectedError) -> Self {
        match e {
            ProtectedError::MissingEntitlement => TouchError::SignedOnly,
            ProtectedError::NotFound => TouchError::NotFound,
            ProtectedError::Status(code) => TouchError::Protected(code),
            ProtectedError::Unsupported => TouchError::DesktopOnly,
        }
    }
}

impl fmt::Display for TouchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TouchError::DesktopOnly => f.write_str(TOUCH_ID_DESKTOP_ONLY),
            TouchError::SignedOnly => f.write_str(TOUCH_ID_SIGNED_ONLY),
            TouchError::NotFound => f.write_str("No saved desktop biometric passphrase was found."),
            TouchError::Protected(code) => {
                write!(f, "macOS protected Keychain rejected the operation ({code}).")
            }
            TouchError::Cancelled => f.write_str(TOUCH_ID_CANCELLED),
            TouchError::Failed => f.write_str(TOUCH_ID_FAILED),
            TouchError::NoResult => f.write_str("Touch ID authentication did not return a result."),
            TouchError::Unavailable => f.write_str("LocalAuthentication is unavailable on this Mac"),
            TouchError::NotEnrolled => {
                f.write_str("Touch ID is not available or not enrolled for this Mac user.")
            }
            TouchError::System(text) => f.write_str(text),
            TouchError::EmptyPassphrase => f.write_str("database passphrase must not be empty"),
            TouchError::MissingAccount => f.write_str("Touch ID account is missing."),
            TouchError::NotUtf8 => f.write_str("stored database passphrase is not UTF-8"),
            TouchError::StateChanged => f.write_str(
                "Touch ID enrollment state changed; refresh status and verify the current passphrase again.",
            ),
            TouchError::Settings(detail) => f.write_str(detail),
            TouchError::Lifecycle => f.write_str("Touch ID credential lifecycle lock is poisoned."),
            TouchError::FollowMigration(e) => {
                write!(f, "Touch ID credential could not follow the migrated books: {e}")
            }
            TouchError::MigrationCleanup(e) => {
                write!(f, "migrated Touch ID credential cleanup failed: {e}")
            }
            TouchError::OperatorDesktopOnly => {
                f.write_str("Touch ID operator unlock is only available in the macOS desktop app.")
            }
            TouchError::OperatorAccount => f.write_str("Touch ID operator account is invalid."),
            TouchError::CopyRemains => {
                f.write_str("The credential remained in the native store after deletion.")
            }
        }
    }
}

impl TouchError {
    /// What the screen shows, in the current language.
    pub fn text(&self) -> String {
        match (self, self.key()) {
            (TouchError::Protected(code), Some(key)) => tr(key, &[("code", &code.to_string())]),
            (_, Some(key)) => t(key),
            (_, None) => self.to_string(),
        }
    }

    /// The translation key; None for macOS's own text.
    fn key(&self) -> Option<&'static str> {
        Some(match self {
            TouchError::System(_) => return None,
            TouchError::Protected(_) => "settings:touchIdErrors.protectedRejected",
            TouchError::DesktopOnly | TouchError::OperatorDesktopOnly => {
                "settings:touchIdErrors.desktopOnly"
            }
            TouchError::SignedOnly => "settings:touchIdErrors.missingEntitlement",
            TouchError::CopyRemains => "settings:touchId.removeFailedBody",
            TouchError::NotFound => "settings:touchIdErrors.notFound",
            TouchError::Cancelled => "settings:touchIdErrors.cancelled",
            TouchError::Failed => "settings:touchIdErrors.failed",
            TouchError::NoResult => "settings:touchIdErrors.noResult",
            TouchError::Unavailable => "settings:touchIdErrors.unavailable",
            TouchError::NotEnrolled => "settings:touchIdErrors.notEnrolled",
            TouchError::EmptyPassphrase => "settings:touchIdEnroll.errorPassphrase",
            TouchError::StateChanged => "settings:touchIdErrors.stateChanged",
            TouchError::Settings(_) => "settings:touchIdErrors.settingsUnreadable",
            TouchError::FollowMigration(_) | TouchError::MigrationCleanup(_) => {
                "settings:touchIdErrors.legacyRemains"
            }
            TouchError::MissingAccount
            | TouchError::NotUtf8
            | TouchError::Lifecycle
            | TouchError::OperatorAccount => "settings:touchIdErrors.keychainFailed",
        })
    }

    /// This app wrote it (its English detail belongs in the log); macOS's own text did not.
    pub fn app_written(&self) -> bool {
        !matches!(self, TouchError::System(_))
    }

    /// The user closed the Touch ID sheet: nothing failed, the lock screen returns to the field.
    pub fn is_cancel(&self) -> bool {
        matches!(
            self,
            TouchError::Cancelled | TouchError::Protected(ERR_SEC_USER_CANCELED)
        )
    }

    /// The protected item is there but the Keychain refused to hand it back (anything but a
    /// cancel): the saved passphrase cannot be used and should be saved again.
    pub fn is_protected_failure(&self) -> bool {
        matches!(self, TouchError::Protected(_)) && !self.is_cancel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_lang};

    fn every() -> Vec<TouchError> {
        use TouchError as E;
        vec![
            E::DesktopOnly,
            E::SignedOnly,
            E::NotFound,
            E::Protected(-25_291),
            E::Cancelled,
            E::Failed,
            E::NoResult,
            E::Unavailable,
            E::NotEnrolled,
            E::EmptyPassphrase,
            E::MissingAccount,
            E::NotUtf8,
            E::StateChanged,
            E::Settings("Managed settings could not be read: denied".into()),
            E::Lifecycle,
            E::FollowMigration(Box::new(E::Failed)),
            E::MigrationCleanup(Box::new(E::Failed)),
            E::OperatorDesktopOnly,
            E::OperatorAccount,
            E::CopyRemains,
        ]
    }

    #[test]
    fn app_written_failures_are_translated_and_system_text_passes() {
        set_lang(Lang::En);
        assert_eq!(
            TouchError::SignedOnly.text(),
            t("settings:touchIdErrors.missingEntitlement")
        );
        assert_eq!(
            TouchError::Protected(-25_291).text(),
            tr(
                "settings:touchIdErrors.protectedRejected",
                &[("code", "-25291")]
            )
        );
        assert!(TouchError::Protected(-128).is_cancel());
        assert!(!TouchError::Protected(-25_293).is_cancel());
        assert!(TouchError::Protected(-25_293).is_protected_failure());
        assert!(TouchError::Cancelled.is_cancel());
        assert!(!TouchError::Failed.is_cancel());
        // LocalAuthentication's own, already localized reason.
        let system =
            TouchError::System("Für Touch ID sind keine Fingerabdrücke registriert.".into());
        assert_eq!(system.text(), system.to_string());
        assert!(!system.app_written());
        for e in every() {
            assert!(e.app_written(), "{e:?}");
            assert_ne!(e.text(), e.to_string(), "{e:?} is shown untranslated");
        }
    }

    /// Every key a failure is shown with exists in both bundles (a missing German one would
    /// fall back to English silently).
    #[test]
    fn every_translation_key_exists_in_both_languages() {
        let bundles = [
            include_str!("../../../../assets/i18n/locales/en/settings.json"),
            include_str!("../../../../assets/i18n/locales/de/settings.json"),
        ];
        for e in every() {
            let key = e.key().expect("app-written");
            let path = key.strip_prefix("settings:").expect("settings namespace");
            for bundle in bundles {
                let json: serde_json::Value = serde_json::from_str(bundle).expect("bundle");
                let found = path
                    .split('.')
                    .try_fold(&json, |v, part| v.get(part))
                    .and_then(|v| v.as_str());
                assert!(found.is_some_and(|s| !s.is_empty()), "{key} missing");
            }
        }
    }
}
