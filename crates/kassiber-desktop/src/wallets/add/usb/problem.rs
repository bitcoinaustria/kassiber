//! What stopped a device action, and what to do about it. Texts name the
//! device and the next step; raw device or driver messages never reach the UI.
use super::Device;
use crate::i18n::{t, tr};
use async_hwi::Error as HwiError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NotFound,
    Multiple,
    /// Another app holds the device, or this account may not open it.
    Busy,
    /// An earlier request of Kassiber is still open on the device.
    Pending,
    /// Ledger only: locked, or the Bitcoin app is not open. It answers both alike.
    App,
    Locked,
    /// Trezor Model One only: it takes the passphrase from the computer.
    Passphrase,
    NotSetUp,
    Refused,
    Network,
    Timeout,
    /// Trezor Safe 7 only: it speaks a protocol this app does not.
    Unsupported,
    Other,
}

impl Problem {
    pub fn text(self, model: Device) -> String {
        let key = match self {
            Self::NotFound => "notFound",
            Self::Multiple if model == Device::Jade => "multipleJade",
            Self::Multiple => "multiple",
            Self::Busy => "busy",
            Self::Pending => "pending",
            Self::App => "app",
            Self::Locked if model == Device::Jade => "lockedJade",
            Self::Locked if model == Device::Specter => "lockedSpecter",
            Self::Locked => "locked",
            Self::Passphrase => "passphrase",
            Self::NotSetUp => "notSetUp",
            Self::Refused => "refused",
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::Unsupported => "unsupported",
            Self::Other => "other",
        };
        tr(
            &format!("connections:usb.problem.{key}"),
            &[("device", model.label())],
        )
    }
}

impl Problem {
    /// What to do while Kassiber keeps looking for the device.
    pub fn waiting(self, model: Device) -> String {
        let key = match self {
            Self::NotFound => "connections:usb.look.notFound",
            Self::Busy => "connections:usb.look.busy",
            other => return other.text(model),
        };
        tr(key, &[("device", model.label())])
    }
}

/// What to do before connecting this model.
pub fn prepare(model: Device) -> String {
    t(&format!("connections:usb.prepare.{}", model.source()))
}

impl From<HwiError> for Problem {
    fn from(error: HwiError) -> Self {
        match error {
            HwiError::DeviceNotFound | HwiError::DeviceDisconnected => Self::NotFound,
            HwiError::UserRefused => Self::Refused,
            HwiError::NetworkMismatch => Self::Network,
            // The library passes everything else on as text. Match only the
            // fixed names in it, never show it.
            HwiError::Device(text) => Self::from_text(&text),
            _ => Self::Other,
        }
    }
}

impl Problem {
    fn from_text(text: &str) -> Self {
        // Ledger status words. The home screen knows none of the Bitcoin
        // commands; a locked device answers with a word the library calls Unknown.
        if text.contains("ClaNotSupported")
            || text.contains("InsNotSupported")
            || text.contains("status: Unknown")
        {
            Self::App
        } else if text == bitbox_abort() {
            Self::Refused
        } else {
            Self::Other
        }
    }
}

// Reading a BitBox02 key loses the typed error; its text is the library's own.
fn bitbox_abort() -> String {
    use async_hwi::bitbox::api::error::{BitBoxError, Error};
    Error::BitBox(BitBoxError::UserAbort).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_answers_become_the_next_step_without_repeating_them() {
        // The exact shape async-hwi builds from a Ledger status word.
        let ledger = |word: &str| {
            HwiError::Device(format!(
                "Device {{\n    command: 5,\n    status: {word},\n}}"
            ))
        };
        for word in ["ClaNotSupported", "InsNotSupported", "Unknown"] {
            assert_eq!(Problem::from(ledger(word)), Problem::App);
        }
        assert_eq!(Problem::from(ledger("BadState")), Problem::Other);
        assert_eq!(Problem::from(HwiError::UserRefused), Problem::Refused);
        assert_eq!(
            Problem::from(HwiError::Device(bitbox_abort())),
            Problem::Refused
        );
        assert_eq!(Problem::from(HwiError::NetworkMismatch), Problem::Network);
        let other = Problem::from(HwiError::Device("/dev/tty.secret".into()));
        assert!(!other.text(Device::Coldcard).contains("secret"));
    }

    #[test]
    fn every_problem_and_hint_has_a_text() {
        use Problem::*;
        for &model in super::super::DEVICES {
            for p in [
                NotFound,
                Multiple,
                Busy,
                Pending,
                App,
                Locked,
                Passphrase,
                NotSetUp,
                Refused,
                Network,
                Timeout,
                Unsupported,
                Other,
            ] {
                assert!(!p.text(model).contains("usb.problem"), "{p:?}");
            }
            assert!(!prepare(model).contains("usb.prepare"), "{model:?}");
        }
    }
}
