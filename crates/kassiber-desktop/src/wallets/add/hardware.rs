//! Catalog actions open setup forms. Browsing never opens a device.
use super::super::usb::{
    DEVICES, Device,
    search::{Found, State},
};
use crate::ui::button::{Size, Variant, button};
use crate::{app::App, i18n::t, icons as I, theme::Tk};
use rune::{El, Tx, col, row, text};
use std::sync::mpsc;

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
    DEVICES.iter().copied().find(|d| d.source() == id)
}

pub(super) fn methods(id: &str) -> impl Iterator<Item = Method> {
    let usb = device(id).map(Method::Usb);
    let airgap = matches!(
        id,
        "descriptor" | "coldcard" | "foundation-passport" | "jade" | "specter-diy"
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

pub(super) fn matches(method: Method, id: &str, query: &str) -> bool {
    match method {
        Method::Usb(model) => "usb hardware".contains(query) || model.label().to_lowercase().contains(query),
        Method::Airgap => "airgap hardware qr microsd".contains(query) || t("connections:pro.offlineKey").to_lowercase().contains(query),
        Method::Keys => "multisig qr microsd xpub bsms keystone krux seedsigner public keys öffentliche schlüssel".contains(query)
            || t("connections:pro.publicSetup").to_lowercase().contains(query),
        Method::Import if id=="ledger" => "ledger live csv".contains(query),
        Method::Import => id=="descriptor" && ("caravan bluewallet vault specter desktop bitcoin core electrum watch-only bsms xpub descriptor".contains(query)
            || t("connections:pro.importWallet").to_lowercase().contains(query)),
    }
}

#[derive(Default)]
pub(super) enum Devices {
    #[default]
    Closed,
    Ready,
    Finding(mpsc::Receiver<Vec<Found>>),
    Found(Vec<Found>),
}

pub(in crate::wallets) fn active(a: &App) -> bool {
    available(a) && !matches!(super::st(a).devices, Devices::Closed)
}

pub(in crate::wallets) fn show(a: &mut App) {
    if available(a) {
        super::stm(a).devices = Devices::Ready;
    }
}
pub(super) fn back(a: &mut App) {
    super::stm(a).devices = Devices::Closed;
    super::stm(a).device_search = Default::default();
}
fn find(a: &mut App) {
    if !active(a) || matches!(super::st(a).devices, Devices::Finding(_)) {
        return;
    }
    let (send, rx) = mpsc::channel();
    super::stm(a).devices = Devices::Finding(rx);
    std::thread::spawn(move || {
        let _ = send.send(super::super::usb::search::devices());
    });
}
pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if matches!(super::st(a).devices, Devices::Closed) {
        return false;
    }
    if !active(a) {
        back(a);
        return false;
    }
    let Devices::Finding(rx) = &super::st(a).devices else {
        return false;
    };
    match rx.try_recv() {
        Err(mpsc::TryRecvError::Empty) => {
            tx.wake_after(std::time::Duration::from_millis(80));
            false
        }
        result => {
            super::stm(a).devices = Devices::Found(result.unwrap_or_default());
            true
        }
    }
}

fn matches_device(model: Device, query: &str) -> bool {
    model.label().to_lowercase().contains(query)
        || model.source().contains(query)
        || "usb".contains(query)
        || crate::overview::catalog::DEVICES
            .iter()
            .any(|s| s.id == model.source() && s.title().to_lowercase().contains(query))
}

fn matches_offline(query: &str) -> bool {
    matches(Method::Airgap, "descriptor", query)
        || "foundation passport keystone krux seedsigner".contains(query)
        || DEVICES.iter().any(|&model| {
            matches_device(model, query)
                && methods(model.source()).any(|m| m == Method::Airgap)
                && !"usb".contains(query)
        })
}

fn offline(a: &mut App) {
    if active(a) {
        a.ov.add_selected = Some("descriptor");
        choose(a, "descriptor", Method::Airgap);
    }
}

pub(super) fn submit_search(a: &mut App) {
    let query = super::st(a).device_search.text.trim().to_lowercase();
    let mut hits = DEVICES
        .iter()
        .copied()
        .filter(|&m| matches_device(m, &query));
    match (hits.next(), hits.next(), matches_offline(&query)) {
        (Some(model), None, false) => select(a, model),
        (None, None, true) => offline(a),
        _ => {}
    }
}

fn select(a: &mut App, model: Device) {
    if !active(a) || matches!(super::st(a).devices, Devices::Finding(_)) {
        return;
    }
    if let Devices::Found(found) = &super::st(a).devices
        && found.iter().any(|f| f.model == model && f.count != 1)
    {
        return;
    }
    a.ov.add_selected = Some(model.source());
    choose(a, model.source(), Method::Usb(model));
}

pub(super) fn panel(a: &App, tk: &Tk, width: f32) -> El {
    let query = super::st(a).device_search.text.trim().to_lowercase();
    let mut models: Vec<_> = DEVICES
        .iter()
        .copied()
        .filter(|&m| matches_device(m, &query))
        .collect();
    models.sort_by_key(|d| d.label().to_ascii_lowercase());
    let devices = &super::st(a).devices;
    let searching = matches!(devices, Devices::Finding(_));
    let scan = button(
        tk,
        "add-find-usb",
        // A device that was found is the next step, not another search.
        if matches!(devices, Devices::Found(found) if !found.is_empty()) {
            Variant::Outline
        } else {
            Variant::Default
        },
        Size::Sm,
        Some(&I::CABLE),
        &t(match devices {
            Devices::Finding(_) => "connections:pro.searchingUsb",
            Devices::Found(_) => "connections:pro.rescanUsb",
            _ => "connections:pro.findUsb",
        }),
        !searching,
    );
    let muted = |key| text(t(key)).font(tk.tsm(400.)).color(tk.muted_fg).wrap();
    let mut body = col()
        .w_full()
        .gap(tk.r(0.9))
        .padding(tk.r(0.65))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .flex_wrap()
                .child(
                    text(t("connections:pro.hardwareWallet"))
                        .font(tk.tlg(600.))
                        .color(tk.fg)
                        .role("heading"),
                )
                .child(rune::el().grow(1.))
                .child(if searching { scan } else { scan.on_press(find) }),
        )
        .child(muted("connections:pro.scanUsbHelp"));
    if let Devices::Found(found) = devices {
        if found.is_empty() {
            body = body.child(muted("connections:pro.noUsb").role("status"));
        }
        models.retain(|model| !found.iter().any(|f| f.model == *model));
        body = body.child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .children(found.iter().map(|f| found_row(a, tk, f))),
        );
    }
    if !searching && !models.is_empty() {
        let columns = if width >= tk.r(33.) {
            3
        } else if width >= tk.r(20.) {
            2
        } else {
            1
        };
        body = body.child(super::super::usb::grid(a, tk, &models, columns, select));
    }
    if !matches_offline(&query) {
        if !searching && !DEVICES.iter().any(|&m| matches_device(m, &query)) {
            body = body.child(muted("connections:add.noSearchMatch"));
        }
        return body;
    }
    body.child(
        super::super::signer_view::tile(
            tk,
            "add-method-air",
            &I::SCAN_LINE,
            &t("connections:pro.offlineKey"),
            &t("connections:pro.offlineHint"),
            false,
        )
        .on_press(offline),
    )
}

/// A connected device with what it needs next.
fn found_row(a: &App, tk: &Tk, f: &Found) -> El {
    let model = f.model;
    let one = f.count == 1;
    let (key, ink) = match f.state {
        _ if !one => ("connections:pro.multipleUsb", tk.muted_fg),
        State::Ready => ("connections:usb.state.ready", tk.good.text),
        State::Connected => ("connections:usb.state.connected", tk.muted_fg),
        State::Locked => ("connections:usb.state.locked", tk.warn.text),
        State::App => ("connections:usb.state.app", tk.warn.text),
        State::NotSetUp => ("connections:usb.state.notSetUp", tk.warn.text),
        State::Busy => ("connections:usb.state.busy", tk.warn.text),
    };
    let status = t(key);
    let item = row()
        .key(format!("detected-{}", model.source()))
        .w_full()
        .gap(tk.r(0.9))
        .center_y()
        .padding(tk.r(0.85))
        .radius(tk.r(0.5))
        .border(1., tk.border)
        .fill(tk.background)
        .child(super::super::usb::logo(a, tk, model.source()))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .min_w(0.)
                .gap(tk.r(0.2))
                .child(text(model.label()).color(tk.fg).font(tk.tsm(600.)))
                .child(text(status.clone()).color(ink).font(tk.txs(450.)).wrap()),
        );
    if !one {
        return item;
    }
    item.role("button")
        .focusable(true)
        .label(format!("{} · {status}", model.label()))
        .hover(tk.accent)
        .child(crate::ui::ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
        .on_press(move |a: &mut App| select(a, model))
}

#[cfg(feature = "tooling")]
pub(in crate::wallets) fn scene_found(a: &mut App) {
    show(a);
    let found = |model, state| Found {
        model,
        count: 1,
        state,
    };
    super::stm(a).devices = Devices::Found(vec![
        found(Device::BitBox, State::Connected),
        found(Device::Ledger, State::App),
        found(Device::Trezor, State::Ready),
    ]);
}

#[cfg(all(test, feature = "tooling"))]
mod tests {
    use super::*;

    fn picker() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        super::super::open(&mut a, None);
        show(&mut a);
        a
    }

    #[test]
    fn ambiguous_devices_cannot_be_chosen_by_enter() {
        let mut a = picker();
        super::super::stm(&mut a).devices = Devices::Found(vec![
            Found {
                model: Device::BitBox,
                count: 2,
                state: State::Connected,
            },
            Found {
                model: Device::Trezor,
                count: 1,
                state: State::Locked,
            },
        ]);
        a.wallets.add.device_search = rune::TextEdit::new("bitbox");
        submit_search(&mut a);
        assert!(active(&a));
        a.wallets.add.device_search = rune::TextEdit::new("trezor");
        submit_search(&mut a);
        assert!(a.wallets.pro.open);
    }

    #[test]
    fn device_filter_includes_offline_methods_and_back_discards_results() {
        for query in ["passport", "qr", "microsd"] {
            let mut a = picker();
            a.wallets.add.device_search = rune::TextEdit::new(query);
            submit_search(&mut a);
            assert!(a.wallets.pro.open, "{query}");
        }
        let mut a = picker();
        let (send, rx) = mpsc::channel();
        super::super::stm(&mut a).devices = Devices::Finding(rx);
        a.go_back();
        assert!(
            send.send(vec![Found {
                model: Device::Ledger,
                count: 1,
                state: State::Ready,
            }])
            .is_err()
        );
    }
}
