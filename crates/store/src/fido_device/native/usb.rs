//! libfido2's general manifest can also contact NFC and PC/SC services.
//! Only pass a local USB HID path to fido_dev_open.
use super::{Error, ErrorKind, Result};
use std::ffi::CString;

fn selection_error() -> Error {
    Error::new(
        ErrorKind::InteractionRequired,
        "Connect exactly one accessible USB FIDO2 security key and try again.",
    )
}

#[cfg(target_os = "linux")]
pub(super) fn select() -> Result<CString> {
    linux_path(std::path::Path::new("/sys/class/hidraw"))
}

#[cfg(target_os = "linux")]
fn linux_path(class: &std::path::Path) -> Result<CString> {
    use std::fs;

    let mut selected = None;
    for entry in fs::read_dir(class).map_err(|_| selection_error())? {
        let entry = entry.map_err(|_| selection_error())?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(selection_error)?;
        if !name
            .strip_prefix("hidraw")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let device = entry.path().join("device");
        // Linux HID device names begin with the four-digit bus type. Reject
        // virtual HID devices even if they advertise BUS_USB (0003).
        let device = device.canonicalize().map_err(|_| selection_error())?;
        if !device
            .file_name()
            .is_some_and(|s| s.as_encoded_bytes().starts_with(b"0003:"))
            || !device.ancestors().any(|p| {
                p.file_name().is_some_and(|s| {
                    s.to_str()
                        .and_then(|s| s.strip_prefix("usb"))
                        .is_some_and(|n| n.parse::<u32>().is_ok())
                })
            })
        {
            continue;
        }
        // FIDO usage page 0xf1d0, authenticator usage 1, application collection.
        let descriptor =
            fs::read(device.join("report_descriptor")).map_err(|_| selection_error())?;
        if descriptor.starts_with(&[0x06, 0xd0, 0xf1, 0x09, 0x01, 0xa1, 0x01]) {
            if selected.is_some() {
                return Err(selection_error());
            }
            selected = Some(CString::new(format!("/dev/{name}")).map_err(|_| selection_error())?);
        }
    }
    selected.ok_or_else(selection_error)
}

#[cfg(target_os = "macos")]
pub(super) fn select() -> Result<CString> {
    // hidapi binds its IOHIDManager to the first caller's run loop. Keep it
    // alive across daemon worker changes, including when swapping keys.
    use std::sync::{mpsc, OnceLock};
    type Reply = mpsc::Sender<Result<CString>>;
    static REQUESTS: OnceLock<mpsc::Sender<Reply>> = OnceLock::new();
    let requests = REQUESTS.get_or_init(|| {
        let (send, receive) = mpsc::channel::<Reply>();
        let _ = std::thread::Builder::new()
            .name("fido-usb".into())
            .spawn(move || {
                for reply in receive {
                    let _ = reply.send(mac_path());
                }
            });
        send
    });
    let (send, receive) = mpsc::channel();
    requests.send(send).map_err(|_| selection_error())?;
    receive.recv().map_err(|_| selection_error())?
}

#[cfg(target_os = "macos")]
fn mac_path() -> Result<CString> {
    let hid = hidapi::HidApi::new().map_err(|_| selection_error())?;
    let mut keys = hid.device_list().filter(|device| {
        matches!(device.bus_type(), hidapi::BusType::Usb)
            && device.usage_page() == 0xf1d0
            && device.usage() == 1
    });
    let device = keys.next().ok_or_else(selection_error)?;
    if keys.next().is_some() {
        return Err(selection_error());
    }
    // Both libraries address an IOHIDDevice by IORegistryEntryID.
    let id = device
        .path()
        .to_str()
        .ok()
        .and_then(|s| s.strip_prefix("DevSrvsID:"))
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(selection_error)?;
    CString::new(format!("ioreg://{id}")).map_err(|_| selection_error())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn only_a_single_usb_authenticator_can_receive_the_pin() {
        let root = tempfile::tempdir().unwrap();
        let class = root.path().join("hidraw");
        let add = |index, bus: &str, descriptor: &[u8]| {
            let device = root.path().join(format!("{bus}:{index}"));
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("report_descriptor"), descriptor).unwrap();
            let entry = class.join(format!("hidraw{index}"));
            fs::create_dir_all(&entry).unwrap();
            symlink(device, entry.join("device")).unwrap();
        };
        let fido = &[6, 0xd0, 0xf1, 9, 1, 0xa1, 1];
        add(0, "usb1/0003", &[0x05, 0x01]);
        add(1, "virtual/0003", fido);
        add(2, "bluetooth/0005", fido);
        assert!(linux_path(&class).is_err());
        add(3, "usb1/0003", fido);
        assert_eq!(linux_path(&class).unwrap().as_c_str(), c"/dev/hidraw3");
        add(4, "usb2/0003", fido);
        assert!(linux_path(&class).is_err());
    }
}
