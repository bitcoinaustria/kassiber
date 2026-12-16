//! Public Signet fixtures derived at each standard path from synthetic
//! 32-byte test vectors (0x51 for BitBox02, 0x52 for Trezor). Account 0 only.
use super::{Method, Script, Setup, usb::Device};
use bitcoin::bip32::{Fingerprint, Xpub};

pub(super) fn model(s: &Setup) -> Option<Device> {
    let slot = s.slots.get(s.index)?;
    if !s.simulation
        || s.network != "signet"
        || s.review.is_some()
        || slot.custom
        || slot.source != super::Source::Connected
        || !slot.key.text.is_empty()
        || (s.script != Script::Sh && slot.account.text != "0")
    {
        return None;
    }
    let (_, Method::Usb(first)) = s.catalog? else {
        return None;
    };
    match (first, s.index) {
        (Device::BitBox, 0) | (Device::Trezor, 1) => Some(Device::BitBox),
        (Device::Trezor, 0) | (Device::BitBox, 1) => Some(Device::Trezor),
        _ => None,
    }
}

pub(super) fn account(model: Device, script: Script) -> Option<(Fingerprint, Xpub)> {
    let (fp, key) = match (model, script) {
        (Device::BitBox, Script::Wpkh) => (
            "f2051ff2",
            "tpubDDHy3ZNMbm3iyEB47fDuzW1yNh39Fmt5CsDuS4mu8cse7YgoG2AouuesAXE1tzmufpM2MckUASRmFdDqLCnBwfK4G3LKX4ABgK2GXZERvcn",
        ),
        (Device::BitBox, Script::Tr) => (
            "f2051ff2",
            "tpubDCDWUU27i8cRjHgKkoXkEAvyMHnprP7z3aJkQYp7xoufsG8s2UPHigrNvTvz4zkjVRfY6RcnvFLkZ3EVL3KmJvU8k8Y4wXFP8hSF7wGeCz9",
        ),
        (Device::BitBox, Script::ShWpkh) => (
            "f2051ff2",
            "tpubDDGNGQFrFyuYEb6RDaxJsv8XxNLjX2vnheafxk8sagvfB6rZWgf4M3xHydZiDxABUtFGLzjVN6EHxgDQyeSM1JsVaSLVbFYiC3ibt4m67Ft",
        ),
        (Device::BitBox, Script::Pkh) => (
            "f2051ff2",
            "tpubDCv51qGt26XoYoRr3rVYe18di9Wb7pe8969LaM7RDxtoWuki1NPL7aZ1ePVSHaezPosQKZyAfrZtVxKsMZgMGoWSBgxENgWxgx1gBavnp54",
        ),
        (Device::BitBox, Script::Sh) => (
            "f2051ff2",
            "tpubDA3JYMnXhXqvpk99rwUxCTioXHxBvuy89TsJrG1ghsPvsVLRJ2G4qcHf5Cn8pj9BcAXgnVDuRRCAEnV9RmKGqWBUY8TTrdQVc5ug6a5fZr4",
        ),
        (Device::BitBox, Script::ShWsh) => (
            "f2051ff2",
            "tpubDF531jPfPLvXdFKK7SNJKfNHsyDDnqULoA48wUzaYZH94Ztof4Sa4ooqD6E9rZViLSUVKoHBES7ZpSosEPzoFR6KhfVx7SBSvXLtnk2gpxa",
        ),
        (Device::BitBox, Script::Wsh) => (
            "f2051ff2",
            "tpubDF531jPfPLvXezk5fiqYhopXZX8q9hsAFBTZPzPbVGbkCU95gDK37xuuRUBQjwfvXEKXRiCUCeEqo2YNaKhNRa7rdPqUDKrpYtCKvAkwQxV",
        ),
        (Device::Trezor, Script::Wpkh) => (
            "b49f4083",
            "tpubDCfauQ3QZ16w52BiSXT88hqgyVYYGqs92uDdR2bir94mcE2pyzLvBqg1RBmjJQ7wGTQkUbmEnmrRj5mirxizkhH4WchTkXxmhJ9Ww1yRnXX",
        ),
        (Device::Trezor, Script::Tr) => (
            "b49f4083",
            "tpubDDYDBTfUaUmA8b9Yt4ngykgKK9RVDaqHtQ2wdmnmX1TYQKk4MtkAgTFugfXLoqaBUn1nmezfKFpqd8MKrnteHsgGF8HHuaMevH2ia9LT3TR",
        ),
        (Device::Trezor, Script::ShWpkh) => (
            "b49f4083",
            "tpubDCeYdL2zqjWNk2L6yZwJZBEgLX4x7Kppn7X2wFd9gXZRBaJ11GXAkUFL9LsnDN35SdcX2HZR7x2FWbmz2RzRVvvBivtyJ4tARoSwras8gJX",
        ),
        (Device::Trezor, Script::Pkh) => (
            "b49f4083",
            "tpubDCLEc4TdesptcrBTQM36HfCKJWmYv7yDWvWzTaWU25qT3qmp3u22s3GhA5Gs9xJFkWkFucbUxSjEv6kJc5xALXqjtop5qz6wFDqELqAtVYq",
        ),
        (Device::Trezor, Script::Sh) => (
            "b49f4083",
            "tpubD9b8R3mmnWRmMzFr1bu9CWDdy3eCev2sTSuvRoR9WHWh46zA41z2MsM96WWZMzSfCm3oE4DmifFhuMebBr3Ab5xQ2oWjUGBQ77BUWuY9Sra",
        ),
        (Device::Trezor, Script::ShWsh) => (
            "b49f4083",
            "tpubDEXmxX1wmYbGpSWmMGPiteSEQCE3YPhRv3XEjURRdRbZeTFDVBqqibvkmi1Pu3QRJrDh8JHKsbp8ooyDHgT5UMGSQnkUmTMLM2wRKApfNRq",
        ),
        (Device::Trezor, Script::Wsh) => (
            "b49f4083",
            "tpubDEXmxX1wmYbGtQgdUwjys4gCMZKpGB8tEDSf1k78kmMfdYedKLeAYuL5Muqi7pyTyo5DzWWQPjS8tddn7ahZRcpzSANm9LAxpu9pvHa4Jqh",
        ),
        _ => return None,
    };
    Some((fp.parse().ok()?, key.parse().ok()?))
}

#[test]
fn public_accounts_match_each_script_path() {
    for device in [Device::BitBox, Device::Trezor] {
        for &script in Script::choices(false).iter().chain(Script::choices(true)) {
            let (fp, key) = account(device, script).unwrap();
            let path = script.standard(1, 0);
            assert_eq!(key.depth as usize, path.len());
            assert_eq!(
                u32::from(key.child_number),
                (1 << 31) + path.last().unwrap()
            );
            if script == Script::Sh {
                assert_eq!(key.parent_fingerprint, fp);
            }
        }
    }
}
