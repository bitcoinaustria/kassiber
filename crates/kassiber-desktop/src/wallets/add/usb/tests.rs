use super::super::{open, picker, setup_back};
use super::*;
use crate::app::{
    Privacy,
    tests::{answer, answer_error, drop_answers, quiet_app},
};
use crate::wallets::usb::Answer;

const KEY: &str = "xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A";
const FINGERPRINT: &str = "4ba43603";

fn accounts() -> Output {
    Output::Accounts(FINGERPRINT.parse().unwrap(), vec![KEY.parse().unwrap()])
}

fn form(device: &'static str) -> App {
    let mut a = quiet_app();
    a.locked = false;
    a.prefs.privacy = Privacy::Normal;
    open(&mut a, None);
    picker::open_device(&mut a, device);
    a.sent.clear();
    a
}

fn sent(a: &App, kind: &str) -> Vec<Value> {
    a.sent
        .iter()
        .filter(|(k, _)| k == kind)
        .map(|(_, v)| v.clone())
        .collect()
}

fn network(a: &mut App, result: Result<Value, &str>) {
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == TAG)
        .unwrap()
        .0
        .clone();
    drop_answers(a);
    match result {
        Ok(data) => answer(a, &id, "ui.networks.binding", data),
        Err(code) => answer_error(a, &id, json!({"code":code,"message":"Failed"})),
    }
    a.pump();
}

/// Puts a device that has not answered yet behind the open form.
fn waiting(a: &mut App) -> Answer {
    let bound = bound(a).unwrap();
    let (job, send) = Job::waiting(bound.model, None);
    let account = Account::new("p2wpkh", "main", "0").unwrap();
    stm(a).usb.read = Read::Device(job, account, bound);
    send
}

fn runtime(a: App) -> rune::Runtime<App> {
    let spec = rune::AppSpec {
        poll: Some(crate::poll),
        ..rune::AppSpec::new("usb", (1280., 900.), quiet_app, crate::view)
    };
    let mut rt = rune::App::new(spec).headless_runtime((1280., 900.), rune::Env::new(true, 1.));
    rt.state = a;
    rt
}

#[test]
fn opening_a_device_form_reads_nothing_and_exports_stay_available() {
    for (device, usb) in [
        ("coldcard", true),
        ("ledger", true),
        ("bitbox", true),
        ("specter-diy", true),
        ("trezor", true),
        ("jade", true),
        ("foundation-passport", false),
    ] {
        let a = form(device);
        assert_eq!(model(&a).is_some(), usb, "{device}");
        assert!(!busy(&a) && a.sent.is_empty());
        assert!(public::editable(&a));
    }
}

#[test]
fn a_read_needs_the_book_network_and_stops_when_it_is_unknown() {
    let mut a = form("coldcard");
    start(&mut a);
    assert!(busy(&a) && !public::editable(&a));
    assert_eq!(sent(&a, "ui.networks.binding").len(), 1);
    network(&mut a, Err("stale_context"));
    assert!(!busy(&a) && st(&a).usb.error.is_some());
    // Liquid-only or unknown answers never pick a Bitcoin network.
    start(&mut a);
    network(&mut a, Ok(json!({"state":"bound","environment":"other"})));
    assert!(!busy(&a) && st(&a).usb.error.is_some());
    // An account number that is no number starts nothing.
    a.sent.clear();
    stm(&mut a).usb.account = TextEdit::new("1/2");
    start(&mut a);
    assert!(!busy(&a) && a.sent.is_empty());
}

#[test]
fn the_key_goes_through_the_import_review_and_saves_nothing() {
    let mut a = form("coldcard");
    let send = waiting(&mut a);
    let mut rt = runtime(a);
    rt.frame(1. / 60.);
    assert!(busy(&rt.state));
    assert!(send.send(accounts()));
    rt.frame(1. / 60.);
    let a = &rt.state;
    assert!(!busy(a) && st(a).preview_pending);
    let review = sent(a, "ui.wallets.read_public_export");
    assert_eq!(review.len(), 1);
    assert_eq!(
        review[0]["wallet_material"],
        format!("wpkh([{FINGERPRINT}/84'/0'/0']{KEY}/<0;1>/*)")
    );
    assert!(sent(a, "ui.wallets.create").is_empty());
}

#[test]
fn a_key_of_another_account_never_reaches_the_review() {
    let mut a = form("trezor");
    let send = waiting(&mut a);
    let Output::Accounts(fingerprint, mut keys) = accounts() else {
        unreachable!()
    };
    keys[0].depth = 4;
    let mut rt = runtime(a);
    assert!(send.send(Output::Accounts(fingerprint, keys)));
    rt.frame(1. / 60.);
    assert!(!busy(&rt.state) && st(&rt.state).usb.error.is_some());
    assert!(sent(&rt.state, "ui.wallets.read_public_export").is_empty());
}

#[test]
fn cancel_back_and_a_device_error_keep_the_form() {
    let mut a = form("ledger");
    stm(&mut a).usb.account = TextEdit::new("3");
    for back in [false, true] {
        let send = waiting(&mut a);
        if back {
            setup_back(&mut a);
        } else {
            assert!(cancel(&mut a));
        }
        assert!(!busy(&a) && model(&a) == Some(Device::Ledger));
        assert!(st(&a).usb.note.as_ref().unwrap().contains("Ledger"));
        assert_eq!(st(&a).usb.account.text, "3");
        // The late answer has nowhere to go.
        assert!(!send.send(accounts()));
    }
    let send = waiting(&mut a);
    let mut rt = runtime(a);
    assert!(send.send(Output::Failed(Problem::App)));
    rt.frame(1. / 60.);
    assert!(!busy(&rt.state));
    assert!(st(&rt.state).usb.error.as_ref().unwrap().contains("Ledger"));
    assert!(sent(&rt.state, "ui.wallets.read_public_export").is_empty());
}

#[test]
fn locking_privacy_mode_closing_and_another_book_end_a_read() {
    let ends: [fn(&mut App); 4] = [
        |a| a.locked = true,
        |a| a.prefs.privacy = Privacy::HideAll,
        super::super::close,
        |a| a.book_generation += 1,
    ];
    for end in ends {
        let mut a = form("coldcard");
        let send = waiting(&mut a);
        end(&mut a);
        let mut rt = runtime(a);
        rt.frame(1. / 60.);
        assert!(!busy(&rt.state));
        assert!(!send.send(accounts()));
        assert!(sent(&rt.state, "ui.wallets.read_public_export").is_empty());
    }
}
