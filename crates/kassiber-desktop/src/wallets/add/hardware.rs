//! Catalog actions open setup forms. Browsing never opens a device.
use super::super::usb::{DEVICES, Device};
use crate::{app::App, i18n::t, icons as I, overview::add_connection::Source, theme::Tk};
use rune::{El, col};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(in crate::wallets) enum Method {
    Import,
    Usb(Device),
    Airgap,
    Keys,
}

pub(super) fn available(app: &App) -> bool {
    app.ov.add_open
        && super::st(app).step == super::Step::Source
        && !app.locked
        && !app.prefs.hide_sensitive()
        && !super::history_import(app)
        && !super::submitting(app)
}

fn device(id: &str) -> Option<Device> {
    DEVICES.into_iter().flatten().find(|d| d.source() == id)
}

fn methods(id: &str) -> impl Iterator<Item = Method> {
    let usb = device(id).map(Method::Usb);
    let airgap = matches!(
        id,
        "coldcard" | "foundation-passport" | "jade" | "specter-diy"
    );
    let export = matches!(
        id,
        "descriptor"
            | "trezor"
            | "bitbox"
            | "coldcard"
            | "foundation-passport"
            | "ledger"
            | "jade"
            | "specter-diy"
    );
    [
        usb,
        airgap.then_some(Method::Airgap),
        export.then_some(Method::Import),
        (id == "descriptor").then_some(Method::Keys),
    ]
    .into_iter()
    .flatten()
}

pub(super) fn has_methods(app: &App, id: &str) -> bool {
    available(app) && methods(id).next().is_some()
}

pub(in crate::wallets) fn offers(app: &App, id: &str, method: Method) -> bool {
    available(app)
        && methods(id).any(|m| m == method)
        && super::picker::choice(app, &super::picker::visible(app)).is_some_and(|s| s.id == id)
}

pub(super) fn choose(app: &mut App, id: &'static str, method: Method) {
    if method == Method::Import {
        if offers(app, id, method) {
            super::continue_to_setup(app);
        }
    } else {
        super::super::pro::from_catalog(app, id, method);
    }
}

pub(super) fn ordered(app: &App, mut shown: Vec<&'static Source>) -> Vec<&'static Source> {
    if available(app) {
        shown.sort_by_key(|src| match src.id {
            "descriptor" | "address-list" => 0,
            id if device(id).is_some() || id == "foundation-passport" => 1,
            _ => 2,
        });
    }
    shown
}

pub(super) fn matches(app: &App, id: &str, query: &str) -> bool {
    available(app)
        && methods(id).any(|method| match method {
            Method::Usb(model) => {
                "usb hardware".contains(query) || model.label().to_lowercase().contains(query)
            }
            Method::Airgap => "airgap hardware qr microsd".contains(query),
            Method::Keys => {
                "multisig qr microsd xpub bsms keystone krux seedsigner".contains(query)
            }
            Method::Import => id == "descriptor"
                && "caravan bluewallet vault specter desktop bitcoin core electrum watch-only bsms"
                    .contains(query),
        })
}

pub(super) fn formats(app: &App, id: &str) -> Option<String> {
    if !available(app) {
        return None;
    }
    let label = match id {
        "ledger" => "USB · CSV",
        "coldcard" => "USB · QR · microSD",
        "jade" | "specter-diy" => "USB · QR",
        "foundation-passport" => "QR · microSD",
        "trezor" | "bitbox" => "USB · xpub",
        "descriptor" => "Descriptor · BSMS · xpub",
        _ => return None,
    };
    Some(label.to_owned())
}

pub(super) fn panel(app: &App, tk: &Tk, id: &'static str) -> Option<El> {
    if !has_methods(app, id) {
        return None;
    }
    let mut panel = col().w_full().gap(tk.r(0.6));
    for method in methods(id) {
        let (key, icon, title, hint) = match method {
            Method::Usb(_) => ("usb", &I::CABLE, "usb", "usbHint"),
            Method::Airgap => ("air", &I::SCAN_LINE, "offlineKey", "offlineHint"),
            Method::Keys => ("keys", &I::KEY_ROUND, "setup", "combineHint"),
            Method::Import if id == "ledger" => ("csv", &I::FILE_INPUT, "csv", "csvHint"),
            Method::Import => ("import", &I::FILE_INPUT, "importWallet", "importHint"),
        };
        let action = super::super::signer_view::tile(
            tk,
            &format!("add-method-{key}"),
            icon,
            &t(&format!("connections:pro.{title}")),
            &t(&format!("connections:pro.{hint}")),
            false,
        )
        .w_full()
        .focus_highlight(tk.accent)
        .on_press(move |a: &mut App| choose(a, id, method));
        panel = panel.child(action);
    }
    Some(panel)
}
