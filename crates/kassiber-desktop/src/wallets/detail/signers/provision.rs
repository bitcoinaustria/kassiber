//! Explicit handoff of public configuration. No automatic registration, upload
//! or access to a device. Re-fetch the same policy after the native picker.
use super::*;
use crate::wallets::{frames::Frames, usb};
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Target {
    #[default]
    App,
    Cosigner,
    Hardware,
    Key,
    Backup,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Field {
    Destination,
    Format,
    Method,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Payload {
    Field(&'static str),
    Account(usize),
}
impl Payload {
    pub(super) fn format(self) -> Option<local::Format> {
        use local::Format::*;
        Some(match self {
            Self::Account(_) => Account,
            Self::Field("combined") => Combined,
            Self::Field("descriptor") => Branches,
            Self::Field("core") => Core,
            Self::Field("specter") => Specter,
            Self::Field("electrum") => Electrum,
            Self::Field("caravan") => Caravan,
            Self::Field("coldcard") => Multisig,
            Self::Field("diy") => Diy,
            Self::Field("bsms") => Bsms,
            _ => return None,
        })
    }
    pub(super) fn get(self, v: &Value) -> Option<&str> {
        match self {
            Self::Field(name) => v[name].as_str(),
            Self::Account(i) => v["accounts"][i]["account"].as_str(),
        }
    }
}
pub(super) fn export(a: &mut App) {
    if !visible(a) {
        return;
    }
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    if h.pending.is_some() || !h.data["policy"].is_string() {
        return;
    }
    a.wallets.detail.saved = None;
    h.export = true;
    let policy = h.data["policy"].clone();
    request(a, json!({"action":"export","policy":policy}));
}
fn save_config(a: &mut App, tx: &mut rune::Tx, key: Payload, filename: &str) {
    if !visible(a) {
        return;
    }
    let Some(h) = &a.wallets.detail.signers else {
        return;
    };
    let token = (
        a.book_generation,
        h.serial,
        h.data["policy"].clone(),
        h.destination,
        h.option,
        h.method,
    );
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some(filename.into()),
            ..Default::default()
        },
        move |a: &mut App, result, _: &mut rune::Tx| {
            if !visible(a) {
                return;
            }
            let Some(h) = &mut a.wallets.detail.signers else {
                return;
            };
            if !h.export
                || h.pending.is_some()
                || token
                    != (
                        a.book_generation,
                        h.serial,
                        h.data["policy"].clone(),
                        h.destination,
                        h.option,
                        h.method,
                    )
            {
                return;
            }
            match result {
                Ok(Some(path)) => {
                    h.save = Some((path, key));
                    export(a);
                }
                Ok(None) => {}
                Err(_) => h.error = Some(t("connections:pro.exportError")),
            }
        },
    )
}

fn tr_key(s: &str) -> String {
    t(&format!("connections:pro.{s}"))
}
struct OptionRow {
    title: String,
    key: Payload,
    file: &'static str,
    logo: Option<&'static str>,
}
fn choices(h: &History) -> Vec<OptionRow> {
    let mut list = Vec::new();
    let mut add = |title: &str, key, file, logo| {
        let key = Payload::Field(key);
        if key.get(&h.config).is_some() {
            list.push(OptionRow {
                title: title.to_owned(),
                key,
                file,
                logo,
            });
        }
    };
    match h.destination {
        Target::App | Target::Backup => {
            add(&tr_key("combined"), "combined", "wallet.txt", None);
            add(
                &tr_key("separate"),
                "descriptor",
                "wallet-branches.txt",
                None,
            );
            if h.destination == Target::App {
                add("Bitcoin Core · JSON", "core", "descriptors.json", None);
                add("Specter Desktop", "specter", "specter.json", None);
                add("Electrum · Watch-only", "electrum", "electrum.json", None);
                add("Caravan", "caravan", "caravan.json", None);
                add("BlueWallet Vault", "coldcard", "vault.txt", None);
            } else {
                add("BSMS 1.0", "bsms", "wallet.bsms", None);
            }
        }
        Target::Cosigner => {
            add("BSMS 1.0", "bsms", "wallet.bsms", None);
            add(&tr_key("combined"), "combined", "wallet.txt", None);
        }
        Target::Hardware => {
            for (id, title) in [
                ("coldcard", "COLDCARD"),
                ("foundation-passport", "Passport"),
                ("jade", "Jade"),
                ("keystone", "Keystone"),
            ] {
                add(title, "coldcard", "multisig.txt", Some(id));
            }
            add("Specter DIY", "diy", "specter.txt", Some("specter-diy"));
        }
        Target::Key => {
            for (i, key) in h.config["accounts"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                if let Some(fp) = key["fingerprint"].as_str() {
                    let name = h.config["names"][fp].as_str().unwrap_or_default();
                    list.push(OptionRow {
                        title: format!("{fp}  {name}"),
                        key: Payload::Account(i),
                        file: "account.txt",
                        logo: None,
                    })
                }
            }
        }
    }
    list
}
fn leave(a: &mut App) {
    if let Some(h) = &mut a.wallets.detail.signers
        && h.qr.take().is_some()
    {
        return;
    }
    end_export(a)
}
fn end_export(a: &mut App) {
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    if !h.export {
        return;
    }
    a.wallets.detail.saved = None;
    a.wallets.detail.dialogs += 1;
    h.serial = a.wallets.detail.dialogs;
    h.pending = None;
    h.save = None;
    h.config = Value::Null;
    h.qr = None;
    h.menu = None;
    h.export = false;
    h.error = None;
    h.addresses = false;
    h.destination = Target::App;
    h.option = 0;
    h.method = 0;
}
fn selected(a: &mut App) -> Option<&mut History> {
    if !visible(a) {
        return None;
    }
    a.wallets
        .detail
        .signers
        .as_mut()
        .filter(|h| h.export && h.pending.is_none())
}
fn send(a: &mut App, tx: &mut rune::Tx, method: &str) {
    let Some(h) = selected(a) else { return };
    let opts = choices(h);
    let Some(entry) = opts.get(h.option) else {
        return;
    };
    if methods(entry, &h.config).get(h.method).map(|v| v.0) != Some(method) {
        return;
    }
    let Some(value) = entry.key.get(&h.config) else {
        return;
    };
    h.error = None;
    match method {
        "file" => save_config(a, tx, entry.key, entry.file),
        "copy" => {
            let data = value.to_string();
            crate::osleaks::clipboard::copy(a, tx, data);
            if let Some(format) = entry.key.format() {
                local::export(a, format, local::Channel::ClipboardRequested);
            }
        }
        _ => {
            h.qr = if method == "crypto-output" {
                crate::wallets::airgap::output::encode(&h.config)
                    .and_then(|bytes| Frames::registry(&bytes, "crypto-output"))
            } else if method == "QR" {
                Frames::plain(value.trim_end())
            } else {
                Frames::wallet(value.trim_end(), method == "BC-UR")
            };
            if h.qr.is_none() {
                h.error = Some(tr_key("qrTooLarge"))
            } else if let Some(format) = entry.key.format() {
                let channel = match method {
                    "QR" => local::Channel::Qr,
                    "BBQr" => local::Channel::Bbqr,
                    "BC-UR" => local::Channel::Ur,
                    "crypto-output" => local::Channel::CryptoOutput,
                    _ => return,
                };
                local::export(a, format, channel);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Pick {
    Destination(Target),
    Labels,
    Format(usize),
    Method(usize),
}
struct Entry {
    title: String,
    logo: Option<&'static str>,
    pick: Pick,
}
fn pick(a: &mut App, pick: Pick) {
    let Some(h) = selected(a) else { return };
    h.menu = None;
    h.error = None;
    match pick {
        Pick::Destination(target) => {
            h.destination = target;
            h.option = 0;
            h.method = 0;
            h.addresses = false;
        }
        Pick::Format(index) => {
            h.option = index;
            h.method = 0;
        }
        Pick::Method(index) => h.method = index,
        Pick::Labels => {
            if a.ov.add_open {
                return;
            }
            let wallet = a.wallets.detail.wallet.clone();
            close(a);
            crate::wallets::add::open(a, Some("bip329"));
            a.wallets.add.form.bip329_wallet = wallet;
        }
    }
    a.wallets.detail.saved = None;
}
fn dismiss(a: &mut App) {
    if let Some(h) = selected(a) {
        h.menu = None
    }
}
struct Form<'a> {
    app: &'a App,
    tk: &'a Tk,
    h: &'a History,
    popups: Vec<El>,
}
impl Form<'_> {
    fn select(&mut self, field: Field, name: &str, entries: Vec<Entry>, index: usize) -> El {
        let tk = self.tk;
        let label = tr_key(name);
        let anchor = format!("provide-{name}");
        let open = self.h.menu == Some(field);
        let Some(current) = entries.get(index) else {
            return ui::helper(tk, &tr_key("unavailable"));
        };
        let icon = |id| usb::logo(self.app, tk, id);
        let mut control = row().w_full().gap(tk.r(0.55)).center_y();
        if let Some(id) = current.logo {
            control = control.child(icon(id))
        }
        let trigger = ui::select_trigger(
            tk,
            &anchor,
            &label,
            &current.title,
            crate::ui::oneline::Cut::End,
            open,
        )
        .grow(1.)
        .w(0.)
        .min_w(0.);
        let trigger = crate::ui::popup::trigger(
            trigger,
            crate::ui::popup::Kind::Listbox,
            open,
            move |a: &mut App| {
                if let Some(h) = selected(a) {
                    h.menu = (!open).then_some(field)
                }
            },
        );
        control = control.child(trigger);
        if open {
            let mut menu = crate::ui::popup::Popup::listbox(&anchor, dismiss);
            for (i, entry) in entries.into_iter().enumerate() {
                let chosen = i == index;
                let mut line = row()
                    .w_full()
                    .min_h(tk.r(2.2))
                    .px(tk.r(0.65))
                    .center_y()
                    .gap(tk.r(0.65))
                    .radius(tk.r(0.35))
                    .hover(tk.accent)
                    .focus_highlight(tk.accent)
                    .role("option")
                    .checked(chosen)
                    .label(entry.title.clone())
                    .focusable(true)
                    .focus_selected(chosen);
                if let Some(id) = entry.logo {
                    line = line.child(icon(id))
                }
                line = line.child(
                    text(entry.title.clone())
                        .font(tk.tsm(450.))
                        .color(tk.fg)
                        .grow(1.)
                        .min_w(0.)
                        .wrap_anywhere(),
                );
                if chosen {
                    line = line.child(ic(&I::CHECK, tk.r(1.), tk.good.text))
                }
                menu.item(
                    line.on_press(move |a: &mut App| pick(a, entry.pick)),
                    format!("{anchor}-{i}"),
                    entry.title,
                    true,
                    chosen,
                );
            }
            menu.max_h(tk.r(17.)).mount(
                tk,
                &mut self.popups,
                col().w(tk.r(25.)).padding(tk.r(0.25)).label(label.clone()),
                |list| crate::shell::glass(tk, col().min_h(0.).child(list)),
                rune_kit::Placement::BottomStart,
                4.,
            );
        }
        ui::group(tk, vec![ui::label(tk, &label), control]).key(format!("provide-field-{name}"))
    }
}
fn methods(row: &OptionRow, data: &Value) -> Vec<(&'static str, String)> {
    let mut list = vec![("file", tr_key("localFile")), ("copy", tr_key("clipboard"))];
    let ur = ("BC-UR", "BC-UR · bytes".to_string());
    if row.logo == Some("jade") {
        return vec![ur];
    }
    if matches!(
        row.key,
        Payload::Field("core" | "caravan" | "electrum" | "specter")
    ) {
        return list;
    }
    if row.key == Payload::Field("combined")
        && crate::wallets::airgap::output::encode(data).is_some()
    {
        list.push(("crypto-output", "BC-UR · crypto-output".into()))
    }
    if row.key.get(data).is_some_and(|s| s.len() <= 1400) {
        list.push(("QR", tr_key("plainQr")));
    }
    if row.logo != Some("specter-diy") {
        list.push(("BBQr", "BBQr".into()));
        list.push(ur);
    }
    list
}
pub(super) fn export_dialog(a: &App, tk: &Tk, layer: &mut Vec<El>, h: &History) {
    let mut form = Form {
        app: a,
        tk,
        h,
        popups: Vec::new(),
    };
    let title = tr_key("config");
    let mut body = col()
        .w_full()
        .gap(tk.r(0.92))
        .child(view::heading(tk, &title));
    if h.pending.is_some() {
        body = body.child(ui::helper(tk, &tr_key("checking")).key("provide-pending"));
    } else if let Some(qr) = &h.qr {
        body = body.child(qr.display(tk)).child(ui::dialog_footer(
            tk,
            vec![action(tk, "export-return", "connections:pro.back").on_press(leave)],
        ));
    } else {
        body = body.children(super::super::files::card(
            a,
            tk,
            &[super::super::files::Kind::Configuration],
        ));
        let mut targets = vec![];
        let mut target = 0;
        for (dest, label, show) in [
            (Target::App, "otherApp", true),
            (
                Target::Hardware,
                "launch",
                h.config["coldcard"].is_string() || h.config["diy"].is_string(),
            ),
            (Target::Cosigner, "cosigner", h.config["bsms"].is_string()),
            (
                Target::Key,
                "publicKey",
                h.config["accounts"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty()),
            ),
            (Target::Backup, "backup", true),
        ] {
            if show {
                if dest == h.destination {
                    target = targets.len()
                }
                targets.push(Entry {
                    title: tr_key(label),
                    logo: None,
                    pick: Pick::Destination(dest),
                })
            }
        }
        targets.push(Entry {
            title: tr_key("labelExport"),
            logo: None,
            pick: Pick::Labels,
        });
        body = body.child(form.select(Field::Destination, "exportTo", targets, target));
        let options = choices(h);
        if let Some(choice) = options.get(h.option) {
            let label = match h.destination {
                Target::Key => "publicKey",
                Target::Hardware => "deviceLabel",
                _ => "formatLabel",
            };
            let entries = options
                .iter()
                .enumerate()
                .map(|(i, o)| Entry {
                    title: o.title.clone(),
                    logo: o.logo,
                    pick: Pick::Format(i),
                })
                .collect();
            body = body.child(form.select(Field::Format, label, entries, h.option));
            let ways = methods(choice, &h.config);
            if ways.len() > 1 {
                let entries = ways
                    .iter()
                    .enumerate()
                    .map(|(i, (_, s))| Entry {
                        title: s.clone(),
                        logo: None,
                        pick: Pick::Method(i),
                    })
                    .collect();
                body = body.child(form.select(Field::Method, "via", entries, h.method));
            }
            let hint = match h.destination {
                Target::Hardware => "deviceHint",
                Target::Cosigner => "cosignerHint",
                Target::App => "configHelp",
                Target::Key => "keyHint",
                Target::Backup => "backupHint",
            };
            body = body.child(ui::helper(tk, &tr_key(hint)));
            if h.addresses && h.destination != Target::Key {
                for (key, label) in [("first", "receive"), ("change", "change")] {
                    if let Some(address) = h.config[key].as_str() {
                        body = body.child(ui::group(
                            tk,
                            vec![
                                ui::helper(tk, &tr_key(label)),
                                crate::ui::address::text(address)
                                    .font(tk.txs(500.).mono())
                                    .color(tk.fg)
                                    .wrap()
                                    .w_full(),
                            ],
                        ));
                    }
                }
            }
            let mut foot = row().w_full().gap(tk.r(0.55)).center_y();
            if h.destination != Target::Key {
                foot = foot.child(
                    button(
                        tk,
                        "provide-check",
                        Variant::Ghost,
                        Size::Sm,
                        Some(if h.addresses {
                            &I::CHEVRON_UP
                        } else {
                            &I::CHEVRON_DOWN
                        }),
                        &tr_key("controlAddresses"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        if let Some(h) = selected(a) {
                            h.addresses = !h.addresses
                        }
                    }),
                );
            }
            foot = foot.child(rune::el().grow(1.));
            if let Some(&(method, _)) = ways.get(h.method) {
                let (title, icon) = match method {
                    "file" => (tr_key("saveFile"), &I::FILE_DOWN),
                    "copy" => (t("chrome:copyButton.copy"), &I::COPY),
                    _ => (tr_key("showQr"), &I::SCAN_LINE),
                };
                foot = foot.child(
                    button(
                        tk,
                        "provide-send",
                        Variant::Default,
                        Size::Sm,
                        Some(icon),
                        &title,
                        true,
                    )
                    .on_press(move |a: &mut App, tx: &mut rune::Tx| send(a, tx, method)),
                );
            }
            body = body.child(foot.key("provide-actions"));
        }
    }
    if let Some(error) = &h.error {
        body = body.child(crate::ui::error_line(tk, error))
    }
    ui::dialog(
        a,
        tk,
        layer,
        "wd-policy-export",
        tk.r(30.),
        &title,
        body,
        end_export,
    );
    layer.extend(form.popups);
}

#[test]
fn changing_the_handoff_method_discards_the_local_filename() {
    let mut a = super::super::menu::test_wallet();
    a.wallets.detail.signers = Some(History {
        export: true,
        ..Default::default()
    });
    let dir = crate::persist::file::temp_dir("configuration-receipt");
    let path = dir.join("wallet.txt");
    std::fs::write(&path, "demo").unwrap();
    use super::super::files;
    files::saved(&mut a, &path, files::Kind::Configuration);
    assert!(a.wallets.detail.saved.is_some());
    pick(&mut a, Pick::Method(1));
    assert!(a.wallets.detail.saved.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
