use super::super::{open, picker, setup_back};
use super::*;
use crate::app::{
    Privacy,
    tests::{answer, answer_error, drop_answers, quiet_app},
};
use device::Event;

const KEY: &str = "wpkh([4ba43603/84h/0h/0h]xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A/<0;1>/*)";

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
fn waiting(a: &mut App) -> mpsc::Sender<Event> {
    let bound = bound(a).unwrap();
    let (job, send) = Job::waiting(bound.model, None);
    stm(a).usb.read = Read::Device(job, bound);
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
    send.send(Event::Done(Ok(KEY.into()))).unwrap();
    rt.frame(1. / 60.);
    let a = &rt.state;
    assert!(!busy(a) && st(a).preview_pending);
    let review = sent(a, "ui.wallets.read_public_export");
    assert_eq!(review.len(), 1);
    assert_eq!(review[0]["wallet_material"], KEY);
    assert!(sent(a, "ui.wallets.create").is_empty());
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
        assert!(send.send(Event::Done(Ok(KEY.into()))).is_err());
    }
    let send = waiting(&mut a);
    let mut rt = runtime(a);
    send.send(Event::Done(Err(Problem::App))).unwrap();
    rt.frame(1. / 60.);
    assert!(!busy(&rt.state));
    assert!(st(&rt.state).usb.error.as_ref().unwrap().contains("Ledger"));
    assert!(sent(&rt.state, "ui.wallets.read_public_export").is_empty());
}

#[test]
fn a_missing_device_is_named_while_the_read_goes_on() {
    let mut a = form("ledger");
    let send = waiting(&mut a);
    let mut rt = runtime(a);
    let line = |rt: &rune::Runtime<App>| match &st(&rt.state).usb.read {
        Read::Device(job, _) => job.looking(),
        _ => panic!("the read ended"),
    };
    for problem in [Problem::NotFound, Problem::Busy, Problem::App] {
        send.send(Event::Look(problem)).unwrap();
        rt.frame(1. / 60.);
        assert_eq!(line(&rt), Some(problem.waiting(Device::Ledger)));
        assert!(busy(&rt.state) && st(&rt.state).usb.error.is_none());
    }
    send.send(Event::Done(Ok(KEY.into()))).unwrap();
    rt.frame(1. / 60.);
    assert!(!busy(&rt.state) && st(&rt.state).preview_pending);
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
        assert!(send.send(Event::Done(Ok(KEY.into()))).is_err());
        assert!(sent(&rt.state, "ui.wallets.read_public_export").is_empty());
    }
}

#[test]
fn two_devices_of_one_model_keep_the_way_to_an_export() {
    let mut a = quiet_app();
    a.locked = false;
    a.prefs.privacy = Privacy::Normal;
    a.route = crate::app::Route("/connections".into());
    (a.shell.window_w, a.shell.window_h) = (1280., 900.);
    open(&mut a, None);
    stm(&mut a).hardware = true;
    let found = |model, count| Found {
        model,
        count,
        state: search::State::Connected,
    };
    stm(&mut a).usb.search =
        Search::Done(vec![found(Device::Coldcard, 2), found(Device::Ledger, 1)]);
    let mut rt = runtime(a);
    rt.frame(1. / 60.);
    assert!(searchable(&rt.state));
    // The single Ledger opens from its row, so its tile is gone.
    assert!(rt.find("add-hardware-ledger").is_none());
    rt.click("add-hardware-coldcard");
    rt.frame(1. / 60.);
    assert_eq!(st(&rt.state).import.brand, Some("coldcard"));
    assert!(public::editable(&rt.state));
}
