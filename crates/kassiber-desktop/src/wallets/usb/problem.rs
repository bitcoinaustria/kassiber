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
    Locked,
    /// Ledger only: unlocked, but the Bitcoin app is not open.
    App,
    NotSetUp,
    Refused,
    Network,
    Timeout,
    Other,
}

impl Problem {
    /// The text after reading an account key: an export is the way around.
    pub fn read_text(self, model: Device) -> String {
        match self {
            Self::Other => tr(
                "connections:usb.problem.other",
                &[("device", model.label())],
            ),
            _ => self.text(model),
        }
    }

    pub fn text(self, model: Device) -> String {
        let key = match self {
            Self::NotFound => "notFound",
            Self::Multiple => "multiple",
            Self::Busy => "busy",
            Self::Locked if model == Device::Jade => "lockedJade",
            Self::Locked => "locked",
            Self::App => "app",
            Self::NotSetUp => "notSetUp",
            Self::Refused => "refused",
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::Other => return t("connections:pro.usbError"),
        };
        tr(
            &format!("connections:usb.problem.{key}"),
            &[("device", model.label())],
        )
    }
}

/// What to do before connecting this model.
pub fn prepare(model: Device, test: bool) -> String {
    t(&format!(
        "connections:usb.prepare.{}",
        match model {
            Device::Ledger if test => "ledgerTest",
            Device::Specter => "specter",
            _ => model.source(),
        }
    ))
}

impl From<HwiError> for Problem {
    fn from(error: HwiError) -> Self {
        match error {
            HwiError::DeviceNotFound | HwiError::DeviceDisconnected => Self::NotFound,
            HwiError::UserRefused => Self::Refused,
            HwiError::NetworkMismatch => Self::Network,
            // The libraries pass everything else on as text. Match only the
            // fixed names in it, never show it.
            HwiError::Device(text) => Self::from_text(&text),
            _ => Self::Other,
        }
    }
}

impl Problem {
    fn from_text(text: &str) -> Self {
        // Ledger status words. The home screen knows none of the Bitcoin
        // commands; a locked device answers with a word its library calls Unknown.
        if text.contains("ClaNotSupported")
            || text.contains("InsNotSupported")
            || text.contains("status: Unknown")
        {
            Self::App
        // Jade's JSON-RPC code for a locked device.
        } else if text.contains("-32002") {
            Self::Locked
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

impl From<async_hwi::bitbox::api::error::Error> for Problem {
    fn from(error: async_hwi::bitbox::api::error::Error) -> Self {
        HwiError::from(error).into()
    }
}

impl From<trezor_client::Error> for Problem {
    fn from(error: trezor_client::Error) -> Self {
        use trezor_client::{Error, protos::failure::FailureType};
        match error {
            Error::NoDeviceFound => Self::NotFound,
            Error::DeviceNotUnique => Self::Multiple,
            Error::TransportConnect(_) | Error::TransportBeginSession(_) => Self::Busy,
            // handle_interaction reports a PIN request from the host this way.
            // Kassiber never collects a PIN, so the device has to be unlocked first.
            Error::UnsupportedNetwork => Self::Locked,
            Error::FailureResponse(failure) => match failure.code() {
                FailureType::Failure_ActionCancelled | FailureType::Failure_PinCancelled => {
                    Self::Refused
                }
                FailureType::Failure_PinExpected | FailureType::Failure_PinInvalid => Self::Locked,
                FailureType::Failure_NotInitialized => Self::NotSetUp,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }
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
        let jade = HwiError::Device("Error { code: -32002, message: None, data: None }".into());
        assert_eq!(Problem::from(jade), Problem::Locked);
        assert_eq!(Problem::from(HwiError::UserRefused), Problem::Refused);
        assert_eq!(
            Problem::from(HwiError::Device(bitbox_abort())),
            Problem::Refused
        );
        assert_eq!(Problem::from(HwiError::NetworkMismatch), Problem::Network);
        let other = Problem::from(HwiError::Device("/dev/tty.secret".into()));
        assert!(!other.text(Device::Jade).contains("secret"));
    }

    #[test]
    fn a_trezor_pin_request_and_a_declined_action_are_told_apart() {
        use trezor_client::{Error, protos};
        assert_eq!(Problem::from(Error::UnsupportedNetwork), Problem::Locked);
        let mut failure = protos::Failure::new();
        failure.set_code(protos::failure::FailureType::Failure_ActionCancelled);
        assert_eq!(
            Problem::from(Error::FailureResponse(failure)),
            Problem::Refused
        );
    }

    #[test]
    fn every_problem_and_hint_has_a_text() {
        use Problem::*;
        for &model in super::super::DEVICES {
            for p in [
                NotFound, Multiple, Busy, Locked, App, NotSetUp, Refused, Network, Timeout, Other,
            ] {
                assert!(!p.text(model).contains("usb.problem"), "{p:?}");
                assert!(!p.read_text(model).contains("usb.problem"), "{p:?}");
            }
            for test in [false, true] {
                assert!(!prepare(model, test).contains("usb.prepare"), "{model:?}");
            }
        }
    }
}
