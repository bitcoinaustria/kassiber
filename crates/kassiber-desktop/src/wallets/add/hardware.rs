//! Ways from the connection dialog into the wallet setup, which builds one
//! watch-only wallet from the public keys of one or more signers. The import
//! form reads or opens a finished account. Browsing never opens a device.
use super::super::usb::Device;
use super::{Step, picker, public, st, stm};
use crate::{app::App, i18n::t, icons as I, theme::Tk};
use rune::El;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(in crate::wallets) enum Method {
    Usb(Device),
    Airgap,
    Keys,
}

/// Where the setup was opened from, for its Back.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub(in crate::wallets) enum Entry {
    #[default]
    Catalog,
    Devices,
    Form,
}

fn available(a: &App) -> bool {
    a.ov.add_open
        && !a.locked
        && !a.prefs.hide_sensitive()
        && !super::history_import(a)
        && !super::submitting(a)
        && !super::scanner::is_open(a)
}

/// How a catalog device hands a key to the setup.
fn method(brand: &str) -> Option<Method> {
    Device::of(brand)
        .map(Method::Usb)
        .or((brand == "foundation-passport").then_some(Method::Airgap))
}

pub(in crate::wallets) fn entry(a: &App) -> Entry {
    match st(a).step {
        Step::Setup => Entry::Form,
        Step::Source if st(a).hardware => Entry::Devices,
        Step::Source => Entry::Catalog,
    }
}

pub(in crate::wallets) fn offers(a: &App, id: &str, wanted: Method) -> bool {
    available(a)
        && match entry(a) {
            Entry::Catalog => id == "descriptor" && wanted == Method::Keys,
            Entry::Devices => id == "descriptor" && wanted == Method::Airgap,
            Entry::Form => {
                public::editable(a) && st(a).import.brand == Some(id) && method(id) == Some(wanted)
            }
        }
}

/// The dialog on the device catalog, or on the form of one device.
pub(in crate::wallets) fn show(a: &mut App, device: Option<&'static str>) {
    if !a.ov.add_open {
        super::open(a, None);
    }
    if !available(a) || entry(a) == Entry::Form {
        return;
    }
    stm(a).hardware = true;
    if let Some(id) = device {
        picker::open_device(a, id);
    }
}

fn tile(tk: &Tk, key: &str, icon: &'static rune::Icon, title: &str, hint: &str) -> El {
    super::super::signer_view::tile(tk, key, icon, &t(title), &t(hint), false)
}

/// Below the search and the device grid: any other signer that exports a key.
pub(super) fn offline(tk: &Tk) -> El {
    tile(
        tk,
        "add-method-air",
        &I::SCAN_LINE,
        "connections:pro.offlineKey",
        "connections:pro.offlineHint",
    )
    .on_press(|a: &mut App| {
        super::super::pro::from_catalog(a, "descriptor", Method::Airgap);
    })
}

/// On a device's form: combine its key with others, or name the signer.
pub(super) fn combine(a: &App, tk: &Tk) -> Option<El> {
    let id = st(a).import.brand?;
    let wanted = method(id).filter(|m| offers(a, id, *m))?;
    Some(
        tile(
            tk,
            "add-method-signers",
            &I::KEY_ROUND,
            "connections:pro.setup",
            "connections:pro.combineHint",
        )
        .on_press(move |a: &mut App| super::super::pro::from_catalog(a, id, wanted)),
    )
}

/// In the wallet category: start from account keys, without a device.
pub(super) fn keys(a: &App, tk: &Tk) -> Option<El> {
    offers(a, "descriptor", Method::Keys).then(|| {
        picker::action_row(
            tk,
            "add-method-keys",
            &I::KEY_ROUND,
            t("connections:pro.publicSetup"),
        )
        .on_press(|a: &mut App| {
            super::super::pro::from_catalog(a, "descriptor", Method::Keys);
        })
    })
}

/// Whether a search of the catalog means the setup from account keys.
pub(super) fn keys_match(query: &str) -> bool {
    "multisig qr microsd xpub bsms keystone krux seedsigner public keys öffentliche schlüssel"
        .contains(query)
        || t("connections:pro.publicSetup")
            .to_lowercase()
            .contains(query)
        || t("connections:pro.multi").to_lowercase().contains(query)
}

#[cfg(feature = "tooling")]
pub(in crate::wallets) fn scene_found(a: &mut App) {
    show(a, None);
    super::usb::scene_found(a);
}

#[cfg(all(test, feature = "tooling"))]
mod tests {
    use super::*;

    fn dialog() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.navigate("/connections");
        super::super::open(&mut a, None);
        a
    }

    #[test]
    fn each_step_offers_only_its_own_way_into_the_setup() {
        let usb = Method::Usb(Device::Trezor);
        let mut a = dialog();
        assert!(offers(&a, "descriptor", Method::Keys));
        assert!(!offers(&a, "descriptor", Method::Airgap) && !offers(&a, "trezor", usb));
        show(&mut a, None);
        assert_eq!(entry(&a), Entry::Devices);
        assert!(offers(&a, "descriptor", Method::Airgap));
        assert!(!offers(&a, "descriptor", Method::Keys) && !offers(&a, "trezor", usb));
        show(&mut a, Some("trezor"));
        assert_eq!(entry(&a), Entry::Form);
        assert!(offers(&a, "trezor", usb));
        assert!(!offers(&a, "bitbox", Method::Usb(Device::BitBox)));
        assert!(!offers(&a, "trezor", Method::Airgap));
        a.prefs.privacy = crate::app::Privacy::HideAll;
        assert!(!offers(&a, "trezor", usb));
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.locked = true;
        assert!(!offers(&a, "trezor", usb));
    }

    #[test]
    fn every_usb_model_opens_the_setup_from_its_form_and_back_returns_there() {
        for &model in super::super::super::usb::DEVICES {
            let mut a = dialog();
            show(&mut a, Some(model.source()));
            super::super::super::pro::from_catalog(&mut a, "descriptor", Method::Keys);
            assert!(!a.wallets.pro.open);
            super::super::super::pro::from_catalog(&mut a, model.source(), Method::Usb(model));
            assert!(a.wallets.pro.open && !a.ov.add_open, "{model:?}");
            assert!(!super::super::submitting(&a));
            a.go_back();
            assert!(!a.wallets.pro.open);
            assert_eq!(entry(&a), Entry::Form);
            assert_eq!(st(&a).import.brand, Some(model.source()));
        }
        let mut a = dialog();
        show(&mut a, None);
        super::super::super::pro::from_catalog(&mut a, "descriptor", Method::Airgap);
        assert!(a.wallets.pro.open);
        a.go_back();
        assert_eq!(entry(&a), Entry::Devices);
    }
}
