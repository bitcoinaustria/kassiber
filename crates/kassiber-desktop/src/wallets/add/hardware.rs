//! Connection methods for a selected catalog entry. A choice is scoped to
//! its source and rechecked on Continue. Browsing never opens a device.
use super::super::usb::{DEVICES, Device};
use crate::ui::ic;
use crate::{app::App, i18n::t, icons as I, overview::add_connection::Source, theme::Tk};
use rune::{El, col, el, row, text};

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

pub(in crate::wallets) fn selected(app: &App, id: &str) -> Option<Method> {
    if !available(app) {
        return None;
    }
    super::st(app)
        .method
        .filter(|(source, m)| *source == id && methods(id).any(|option| option == *m))
        .map(|(_, m)| m)
        .or_else(|| methods(id).next())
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
    let selected = selected(app, id)?;
    let mut panel = col().w_full().gap(tk.r(0.2));
    let mut detail = String::new();
    for method in methods(id) {
        let (key, icon, title, hint) = match method {
            Method::Usb(_) => ("usb", &I::CABLE, "usb", "usbHint"),
            Method::Airgap => ("air", &I::SCAN_LINE, "offlineKey", "offlineHint"),
            Method::Keys => ("keys", &I::KEY_ROUND, "combine", "combineHint"),
            Method::Import if id == "ledger" => ("csv", &I::FILE_INPUT, "csv", "csvHint"),
            Method::Import => ("import", &I::FILE_INPUT, "import", "importHint"),
        };
        let active = method == selected;
        let title = t(&format!("connections:pro.{title}"));
        let hint = t(&format!("connections:pro.{hint}"));
        if active {
            detail = hint.clone();
        }
        let mut line = row()
            .key(format!("add-method-{key}"))
            .w_full()
            .min_h(tk.r(2.8))
            .px(tk.r(0.65))
            .py(tk.r(0.5))
            .gap(tk.r(0.65))
            .center_y()
            .radius(tk.r(0.5))
            .role("radio")
            .label(title.clone())
            .help(hint)
            .checked(active)
            .focusable(true)
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .child(ic(icon, tk.r(1.1), tk.muted_fg))
            .child(
                text(title)
                    .font(tk.tsm(if active { 550. } else { 450. }))
                    .color(tk.fg)
                    .grow(1.)
                    .min_w(0.)
                    .wrap(),
            );
        if active {
            line = line.fill(tk.accent).child(ic(&I::CHECK, tk.r(1.), tk.fg));
        }
        panel = panel.child(line.on_press(move |a: &mut App| {
            if available(a) {
                a.wallets.add.method = Some((id, method));
            }
        }));
    }
    Some(
        panel.child(el().h(tk.r(0.4))).child(
            text(detail)
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .px(tk.r(0.65))
                .wrap(),
        ),
    )
}
