//! USB reads and server probes have separate user actions. No account is
//! attached until the normal policy and address review completes.
use super::*;
use bitcoin::bip32::{ChildNumber, Fingerprint, Xpub};

pub(super) const TAG: &str = "wallets.pro.discovery";
const METHOD: &str = "ui.wallets.detect_script_types";
const COUNT: usize = 10;

#[derive(Default)]
pub(super) struct Scan {
    model: Option<usb::Device>,
    keys: Option<(Fingerprint, Vec<Xpub>)>,
    history: Vec<bool>,
    server: String,
}

pub(super) fn available(s: &Setup) -> bool {
    !s.simulation
        && s.network != "regtest"
        && s.slots.len() == 1
        && s.adding
        && s.slots[0].source == Source::Connected
        && !s.slots[0].custom
        && s.slots[0].key.text.is_empty()
        && s.usb.is_none()
        && s.busy.is_none()
        && s.review.is_none()
}

pub(super) fn open(a: &mut App) {
    if !visible(a) || !available(&a.wallets.pro) {
        return;
    }
    let s = &mut a.wallets.pro;
    s.error = None;
    s.discovery = Some(Scan::default());
}
pub(super) fn back(a: &mut App) {
    let s = &mut a.wallets.pro;
    if s.discovery.take().is_some() {
        s.usb = None;
        s.busy = None;
        s.error = None;
    }
}
fn read(a: &mut App, model: usb::Device) {
    if !visible(a) || !available(&a.wallets.pro) {
        return;
    }
    let s = &mut a.wallets.pro;
    let Some(scan) = s.discovery.as_mut() else {
        return;
    };
    if scan.keys.is_some() || s.slots[0].model.is_some_and(|m| m != model) {
        return;
    }
    let paths = (0..COUNT)
        .map(|i| path_text(s.script, s.network == "main", i as u32).parse())
        .collect::<Result<Vec<_>, _>>();
    let Ok(paths) = paths else { return };
    scan.model = Some(model);
    s.error = None;
    s.usb = Some(usb::Job::start(model, &s.network, usb::Action::Read(paths)));
}

pub(super) fn accept(s: &mut Setup, fp: Fingerprint, keys: Vec<Xpub>) {
    let Some(scan) = s.discovery.as_mut() else {
        return;
    };
    if keys.len() != COUNT
        || keys.iter().enumerate().any(|(i, k)| {
            k.depth != 3
                || k.child_number != (ChildNumber::Hardened { index: i as u32 })
                || k.network.is_mainnet() != (s.network == "main")
                || keys[..i].iter().any(|p| p.public_key == k.public_key)
        })
    {
        s.error = Some(t("connections:pro.usbError"));
        return;
    }
    scan.keys = Some((fp, keys));
}

fn online(a: &App) -> bool {
    !crate::shell::offline(a) && a.demo.active.is_none() && !a.demo.preview
}
fn start(a: &mut App) {
    if !visible(a) || !online(a) || !available(&a.wallets.pro) {
        return;
    }
    let s = &mut a.wallets.pro;
    let Some(scan) = s.discovery.as_mut() else {
        return;
    };
    if s.backend.is_empty() || scan.keys.is_none() {
        return;
    }
    scan.server.clone_from(&s.backend);
    scan.history.clear();
    s.error = None;
    next(a);
}
fn next(a: &mut App) {
    let s = &a.wallets.pro;
    let Some(scan) = s.discovery.as_ref() else {
        return;
    };
    let Some((_, keys)) = scan.keys.as_ref() else {
        return;
    };
    let Some(key) = keys.get(scan.history.len()) else {
        return;
    };
    let args = json!({"backend":scan.server,"network":s.network,"chain":"bitcoin","wallet_material":key.to_string(),"account_script":s.script.id()});
    let ticket = a.send_ticket(METHOD, args, TAG);
    a.wallets.pro.busy = Some(ticket);
}
pub(super) fn reply(a: &mut App, r: &Reply) {
    if !visible(a) {
        close(a);
        return;
    }
    let ok = online(a) && r.kind == METHOD && r.error.is_none() && r.data["probed"] == true;
    let s = &mut a.wallets.pro;
    let Some(scan) = s.discovery.as_mut() else {
        return;
    };
    let Some(found) = r.data["has_history"]
        .as_bool()
        .filter(|_| ok && !scan.server.is_empty() && scan.server == s.backend)
    else {
        scan.history.clear();
        s.error = Some(t("connections:explorer.scanFailed"));
        return;
    };
    scan.history.push(found);
    next(a);
}
fn choose(s: &mut Setup, i: usize) -> bool {
    if !available(s) {
        return false;
    }
    let Some(scan) = s.discovery.as_ref().filter(|v| v.history.len() == COUNT) else {
        return false;
    };
    let Some((fp, keys)) = &scan.keys else {
        return false;
    };
    let Some(key) = keys.get(i) else { return false };
    let path = path_text(s.script, s.network == "main", i as u32);
    let account = i.to_string();
    s.slots[0].model = scan.model;
    s.slots[0].account = TextEdit::new(&account);
    s.shared_index = TextEdit::new(account);
    s.slots[0].path = TextEdit::new(path);
    let (fp, key) = (*fp, *key);
    accept_account(s, fp, key);
    s.discovery = None;
    true
}

pub(super) fn panel(a: &App, tk: &Tk, scan: &Scan, actions: &mut Vec<El>) -> El {
    let s = &a.wallets.pro;
    actions.push(choice(tk, "scan-back", &t("connections:add.back"), false).on_press(back));
    let mut list = col()
        .w_full()
        .gap(tk.r(0.65))
        .child(workspace::heading(
            tk,
            &t("connections:explorer.findAccounts"),
        ))
        .child(ui::label(
            tk,
            &format!(
                "{} · {} – {}",
                s.script.id().to_uppercase(),
                path_text(s.script, s.network == "main", 0),
                path_text(s.script, s.network == "main", 9)
            ),
        ));
    if let Some(job) = &s.usb {
        actions.push(
            choice(tk, "cancel-usb", &t("common:actions.cancel"), false).on_press(cancel_usb),
        );
        return list.child(job.status(a, tk));
    }
    if scan.keys.is_none() {
        list = list.child(ui::helper(tk, &t("connections:explorer.readAccounts")));
        if let Some(model) = s.slots[0].model {
            actions.push(
                choice(tk, "scan-read", &t("connections:pro.usb"), true)
                    .on_press(move |a: &mut App| read(a, model)),
            );
        } else {
            list = list.child(usb::choices::<3>(a, tk, read));
        }
    } else if s.busy.is_some() {
        list = list.child(ui::label(
            tk,
            &format!("{} · {} / {COUNT}", scan.server, scan.history.len() + 1),
        ));
    } else if scan.history.len() == COUNT {
        list = list.child(ui::helper(tk, &t("connections:explorer.selectAccount")));
        for (i, &found) in scan.history.iter().enumerate() {
            let status = t(if found {
                "connections:explorer.historyFound"
            } else {
                "connections:explorer.noHistory"
            });
            let path = path_text(s.script, s.network == "main", i as u32);
            list = list.child(
                choice(
                    tk,
                    &format!("use-account-{i}"),
                    &format!("#{i}   {path}   ·   {status}"),
                    false,
                )
                .on_press(move |a: &mut App| {
                    if visible(a) && choose(&mut a.wallets.pro, i) {
                        review(a);
                    }
                }),
            );
        }
    } else {
        list = list
            .child(ui::helper(tk, &t("connections:explorer.scanDisclosure")))
            .child(verification::backend(a, tk, s));
        let enabled = online(a) && !s.backend.is_empty();
        let b = button(
            tk,
            "scan-start",
            Variant::Default,
            Size::Sm,
            None,
            &t("connections:explorer.scanAccounts"),
            enabled,
        );
        actions.push(if enabled { b.on_press(start) } else { b });
    }
    list
}

#[cfg(all(test, feature = "tooling"))]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers, quiet_app};

    fn setup() -> App {
        let mut a = quiet_app();
        a.route = crate::app::Route("/connections".into());
        a.locked = false;
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.sent.clear();
        let s = &mut a.wallets.pro;
        s.generation = a.book_generation;
        s.open = true;
        s.network = "signet".into();
        s.catalog = Some(("trezor", Method::Usb(usb::Device::Trezor)));
        s.resize(1);
        s.select(0);
        open(&mut a);
        let s = &mut a.wallets.pro;
        let (fp, key) = simulation::account(usb::Device::Trezor, Script::Wpkh).unwrap();
        accept(s, fp, vec![key; COUNT]);
        assert!(s.discovery.as_ref().unwrap().keys.is_none());
        let keys = (0..COUNT)
            .map(|i| {
                // Distinct public test fixtures with the shape of hardware responses.
                let mut k = key
                    .derive_pub(
                        &bitcoin::secp256k1::Secp256k1::verification_only(),
                        &[ChildNumber::Normal { index: i as u32 }],
                    )
                    .unwrap();
                k.depth = 3;
                k.child_number = ChildNumber::Hardened { index: i as u32 };
                k
            })
            .collect();
        accept(s, fp, keys);
        assert!(s.discovery.as_ref().unwrap().keys.is_some());
        assert!(a.sent.is_empty());
        start(&mut a);
        assert!(a.sent.is_empty());
        a.wallets.pro.backend = "fixture".into();
        start(&mut a);
        a
    }
    fn respond(a: &mut App, data: Value) {
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == METHOD)
            .unwrap()
            .0
            .clone();
        drop_answers(a);
        answer(a, &id, METHOD, data);
        a.pump();
    }
    #[test]
    fn only_a_complete_scan_can_supply_an_account_for_review() {
        let mut a = setup();
        for index in 0..COUNT {
            assert!(!choose(&mut a.wallets.pro, 0));
            assert_eq!(a.sent.len(), index + 1);
            assert_eq!(a.sent[index].0, METHOD);
            assert_eq!(a.sent[index].1["account_script"], "p2wpkh");
            respond(&mut a, json!({"probed":true,"has_history":index==7}));
        }
        let s = &mut a.wallets.pro;
        assert!(s.discovery.as_ref().unwrap().history[7]);
        assert!(choose(s, 7));
        assert_eq!(s.slots[0].path.text, "m/84'/1'/7'");
        assert_eq!(s.slots[0].key.text, a.sent[7].1["wallet_material"]);
        assert_eq!(s.shared_index.text, "7");
        assert_eq!(a.sent.len(), COUNT);
    }
    #[test]
    fn cancel_and_inconclusive_results_stop_discovery() {
        let mut a = setup();
        back(&mut a);
        respond(&mut a, json!({"probed":true,"has_history":true}));
        assert_eq!(a.sent.len(), 1);
        assert!(a.wallets.pro.discovery.is_none());
        let mut a = setup();
        respond(&mut a, json!({"probed":false,"has_history":false}));
        assert_eq!(a.sent.len(), 1);
        assert!(a.wallets.pro.error.is_some());
        assert!(!choose(&mut a.wallets.pro, 0));
    }
}
