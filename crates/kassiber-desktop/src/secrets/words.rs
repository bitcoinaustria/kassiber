//! The user's language for Touch ID failures. The Keychain and Touch ID layers word their
//! failures in English for the log (`touch`, `biometric`, `desktop`, the native store's error
//! codes); what reaches the screen is the translated sentence for each one this app writes, and
//! the English detail goes to the RAM log ring instead. Text macOS wrote (LocalAuthentication's
//! localized reasons, such as "no fingerprints enrolled") is already in the user's language and
//! passes through.

use crate::i18n::{t, tr};

use super::biometric::{TOUCH_ID_CANCELLED, TOUCH_ID_DESKTOP_ONLY, TOUCH_ID_FAILED};
use super::touch::PROTECTED_ENROLLMENT_ELSEWHERE;

/// (how the English failure begins, its translation key).
const PREFIXES: &[(&str, &str)] = &[
    (
        PROTECTED_ENROLLMENT_ELSEWHERE,
        "settings:touchIdEnroll.errorProtectedElsewhere",
    ),
    (
        "This build cannot access the protected Keychain item",
        "settings:touchIdErrors.missingEntitlement",
    ),
    (
        "No saved desktop biometric passphrase was found",
        "settings:touchIdErrors.notFound",
    ),
    (TOUCH_ID_DESKTOP_ONLY, "settings:touchIdErrors.desktopOnly"),
    (TOUCH_ID_CANCELLED, "settings:touchIdErrors.cancelled"),
    (TOUCH_ID_FAILED, "settings:touchIdErrors.failed"),
    (
        "Touch ID authentication did not return a result",
        "settings:touchIdErrors.noResult",
    ),
    (
        "LocalAuthentication is unavailable on this Mac",
        "settings:touchIdErrors.unavailable",
    ),
    (
        "Touch ID is not available or not enrolled for this Mac user",
        "settings:touchIdErrors.notEnrolled",
    ),
    (
        "secret_store_locked_or_denied",
        "settings:touchIdErrors.keychainDenied",
    ),
    ("secret_ref_missing", "settings:touchIdErrors.notFound"),
    (
        "The credential remained in the native store after deletion",
        "settings:touchId.removeFailedBody",
    ),
    (
        "Desktop credential cleanup is incomplete",
        "settings:touchIdErrors.cleanupIncomplete",
    ),
    (
        "Touch ID enrollment state changed",
        "settings:touchIdErrors.stateChanged",
    ),
    (
        "Managed settings",
        "settings:touchIdErrors.settingsUnreadable",
    ),
    (
        "System clock could not",
        "settings:touchIdErrors.settingsUnreadable",
    ),
    (
        "The legacy shared credential could not be removed",
        "settings:touchIdErrors.legacyRemains",
    ),
    (
        "Touch ID credential could not follow the migrated books",
        "settings:touchIdErrors.legacyRemains",
    ),
    (
        "migrated Touch ID credential cleanup failed",
        "settings:touchIdErrors.legacyRemains",
    ),
    (
        "database passphrase must not be empty",
        "settings:touchIdEnroll.errorPassphrase",
    ),
    (
        "Touch ID credential lifecycle lock",
        "settings:touchIdErrors.keychainFailed",
    ),
    (
        "Touch ID account is missing",
        "settings:touchIdErrors.keychainFailed",
    ),
    (
        "stored database passphrase is not UTF-8",
        "settings:touchIdErrors.keychainFailed",
    ),
];

/// `biometric::ProtectedError::Status`'s text, which carries the OSStatus.
const PROTECTED_REJECTED: &str = "macOS protected Keychain rejected the operation (";

/// The user cancelled the Touch ID sheet (`errSecUserCanceled`, -128, from the protected
/// item's own prompt): nothing failed, the lock screen just returns to the field.
pub fn is_cancel(error: &str) -> bool {
    let error = error.trim();
    error == TOUCH_ID_CANCELLED
        || error
            .strip_prefix(PROTECTED_REJECTED)
            .is_some_and(|rest| rest.starts_with("-128)"))
}

/// The protected item is there but the Keychain refused to hand it back (any OSStatus but a
/// cancel): the saved passphrase cannot be used and should be saved again.
pub fn is_protected_failure(error: &str) -> bool {
    error.trim().starts_with(PROTECTED_REJECTED) && !is_cancel(error)
}

/// The translated sentence for a failure this app wrote, or None for text macOS wrote.
pub fn translated(error: &str) -> Option<String> {
    let error = error.trim();
    if let Some(key) = PREFIXES
        .iter()
        .find(|(prefix, _)| error.starts_with(prefix))
        .map(|(_, key)| *key)
    {
        return Some(t(key));
    }
    if let Some(rest) = error.strip_prefix(PROTECTED_REJECTED) {
        let code = rest.split(')').next().unwrap_or_default();
        return Some(tr(
            "settings:touchIdErrors.protectedRejected",
            &[("code", code)],
        ));
    }
    // The native store's machine codes (`store::keyring_error_for_user`): `platform_failure: …`.
    let code = error.split(':').next().unwrap_or_default();
    if !code.is_empty()
        && code != error
        && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        return Some(t("settings:touchIdErrors.keychainFailed"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_lang};

    #[test]
    fn app_written_failures_are_translated_and_system_text_passes() {
        set_lang(Lang::En);
        assert_eq!(
            translated(PROTECTED_ENROLLMENT_ELSEWHERE),
            Some(t("settings:touchIdEnroll.errorProtectedElsewhere"))
        );
        assert_eq!(
            translated("macOS protected Keychain rejected the operation (-25291)."),
            Some(tr(
                "settings:touchIdErrors.protectedRejected",
                &[("code", "-25291")]
            ))
        );
        assert_eq!(
            translated(
                "platform_failure: Platform failure: A default keychain could not be found."
            ),
            Some(t("settings:touchIdErrors.keychainFailed"))
        );
        assert_eq!(
            translated("secret_store_locked_or_denied"),
            Some(t("settings:touchIdErrors.keychainDenied"))
        );
        assert_eq!(
            translated(
                "Desktop credential cleanup is incomplete (preview fallback: x). Enrollment markers were preserved; retry."
            ),
            Some(t("settings:touchIdErrors.cleanupIncomplete"))
        );
        assert!(is_cancel(
            "macOS protected Keychain rejected the operation (-128)."
        ));
        assert!(!is_cancel(
            "macOS protected Keychain rejected the operation (-25293)."
        ));
        assert!(is_cancel(TOUCH_ID_CANCELLED));
        assert!(!is_cancel(TOUCH_ID_FAILED));
        // LocalAuthentication's own, already localized reason.
        assert_eq!(translated("Biometry is not enrolled."), None);
        assert_eq!(
            translated("Für Touch ID sind keine Fingerabdrücke registriert."),
            None
        );
    }

    /// The prefixes are coupled to the producers' English: every message the native layers can
    /// write is recognized, so rewording one cannot silently skip the translation.
    #[test]
    fn every_message_the_native_layers_write_is_recognized() {
        use super::super::biometric::ProtectedError as E;
        for e in [
            E::MissingEntitlement,
            E::NotFound,
            E::Status(-25_291),
            E::Unsupported,
        ] {
            assert!(translated(&e.for_user()).is_some(), "{e:?}");
        }
        for message in [
            TOUCH_ID_CANCELLED,
            TOUCH_ID_FAILED,
            TOUCH_ID_DESKTOP_ONLY,
            PROTECTED_ENROLLMENT_ELSEWHERE,
        ] {
            assert!(translated(message).is_some(), "{message}");
        }
    }

    /// Every key this module uses exists in both bundles (a missing German one would fall back
    /// to English silently).
    #[test]
    fn every_translation_key_exists_in_both_languages() {
        let bundles = [
            include_str!("../../../../assets/i18n/locales/en/settings.json"),
            include_str!("../../../../assets/i18n/locales/de/settings.json"),
        ];
        let keys = PREFIXES
            .iter()
            .map(|(_, key)| *key)
            .chain(["settings:touchIdErrors.protectedRejected"]);
        for key in keys {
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
