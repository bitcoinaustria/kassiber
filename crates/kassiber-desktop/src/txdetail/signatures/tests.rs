use super::*;
use crate::{
    app::{
        Privacy, Route,
        tests::{answer, answer_error, drop_answers, quiet_app},
    },
    txdetail::Tab,
};

fn app() -> App {
    let mut a = quiet_app();
    a.locked = false;
    a.prefs.privacy = Privacy::Normal;
    a.route = Route("/transactions".into());
    a.reads.insert(
        "ui.profiles.snapshot".into(),
        Reply {
            kind: "ui.profiles.snapshot".into(),
            data: json!({"activeProfileId": "p", "activeWorkspaceId": "space"}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
    let mut o = Open::new("row", Tab::Details, vec![]);
    o.scope = Some(a.expected_scope());
    o.generation = Some(a.book_generation);
    o.loading = false;
    o.record = Some(json!({"id": "row", "asset": "BTC", "chain": "bitcoin",
        "externalId": "ab".repeat(32), "amountSat": -1234}));
    a.detail.open = Some(Box::new(o));
    a.sent.clear();
    a
}

fn check(id: u8, key: &str) -> Value {
    json!({"source": "witness", "wtxid": format!("{id:02x}").repeat(32), "time": "2026-11-03T16:32:00Z",
        "keys": [{"fingerprint": "c7d82f40", "name": key}]})
}

fn data(checks: Vec<Value>, count: u64, next: Value) -> Value {
    json!({"supported": true, "row": "row", "wallet": "w", "policy": "rule", "required": 1, "total": 1,
        "count": count, "versions": false, "checks": checks, "next": next,
        "unchecked": count == 0, "stored": null})
}

fn respond(a: &mut App, kind: &str, data: Value) {
    let id = pending(a);
    answer(a, &id, kind, data);
    a.pump();
    assert!(
        !a.reads.contains_key(kind),
        "names stay out of the shared cache"
    );
}

fn pending(a: &mut App) -> String {
    let id = a
        .pending
        .iter()
        .find(|(_, (t, _, _))| *t == TAG)
        .unwrap()
        .0
        .clone();
    drop_answers(a);
    id
}

fn open_read(a: &mut App) {
    let to = a.detail.open.as_ref().unwrap().target(Value::Null);
    read(a, &to);
}

fn state(a: &App) -> &State {
    &a.detail.open.as_ref().unwrap().signatures
}

fn drawn(a: &App) -> bool {
    view(a, &a.tk(), a.detail.open.as_ref().unwrap()).is_some()
}

#[test]
fn opening_reads_saved_checks_and_only_the_button_verifies() {
    let size = (420., 900.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "tx-signatures",
        size,
        app,
        |a: &App, _: &mut rune::Cx<App>| {
            let o = a.detail.open.as_deref().unwrap();
            crate::txdetail::tabs::details(a, &a.tk(), o, o.record.as_ref().unwrap(), 420.)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        open_read(a);
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].0, KIND);
        assert_eq!(a.sent[0].1["row"], "row");
        assert!(a.sent[0].1["expected_scope"].is_object());
        respond(a, KIND, data(vec![], 0, Value::Null));
    });
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("txd-signature-0").is_none());
    rt.click("txd-signatures-verify");
    rt.frame(1. / 60.);
    rt.click("txd-signatures-verify");
    assert_eq!(rt.state.sent.len(), 2, "one check at a time");
    assert_eq!(rt.state.sent[1].0, VERIFY);
    assert_eq!(rt.state.sent[1].1["policy"], "rule");
    rt.update(|a, _| {
        let mut reply = data(vec![check(1, "Alice")], 1, Value::Null);
        reply["stored"] = json!("01".repeat(32));
        respond(a, VERIFY, reply);
    });
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("txd-signature-0").is_some());
    assert!(!state(&rt.state).busy());
    let button = "txd-signatures-verify";
    assert!(
        rt.find(button).is_none(),
        "a verified payment needs no recheck"
    );
    // A sync brought another version of the same payment.
    rt.update(|a, _| {
        let signatures = &mut a.detail.open.as_mut().unwrap().signatures;
        signatures.data["unchecked"] = json!(true);
    });
    rt.frame(1. / 60.);
    rt.frame(1. / 60.);
    assert!(rt.find(button).is_some());
}

#[test]
fn refusals_name_the_next_step_and_keep_saved_checks() {
    for (code, key) in [
        ("signature_sync_required", "syncFirst"),
        ("signature_mixed_keys", "mixedKeys"),
        ("signature_invalid", "notVerified"),
        ("signature_stale", "failed"),
    ] {
        let mut a = app();
        open_read(&mut a);
        respond(&mut a, KIND, data(vec![check(1, "Alice")], 1, Value::Null));
        verify(&mut a);
        let id = pending(&mut a);
        answer_error(&mut a, &id, json!({"code": code, "message": "x"}));
        a.pump();
        let s = state(&a);
        assert_eq!(s.error, Some(t(&format!("transactions:signatures.{key}"))));
        assert_eq!(s.data["checks"].as_array().unwrap().len(), 1);
        assert!(!s.busy());
    }
}

#[test]
fn older_checks_are_added_once_and_only_for_the_same_rule() {
    for same in [true, false] {
        let mut a = app();
        open_read(&mut a);
        respond(&mut a, KIND, data(vec![check(2, "Bob")], 2, json!(7)));
        older(&mut a);
        older(&mut a);
        assert_eq!(a.sent.len(), 2);
        assert_eq!(a.sent[1].1["through"], 7);
        let mut page = data(vec![check(1, "Alice")], 2, Value::Null);
        if !same {
            page["policy"] = json!("another");
        }
        respond(&mut a, KIND, page);
        let list = state(&a).data["checks"].as_array().unwrap();
        assert_eq!(list.len(), if same { 2 } else { 1 });
    }
}

#[test]
fn other_rows_and_hidden_amounts_show_nothing() {
    for change in [
        json!({"amountSat": 5}),
        json!({"asset": "LBTC"}),
        json!({"chain": "liquid"}),
        json!({"paymentMethod": "Lightning"}),
        json!({"externalId": "strike:1"}),
    ] {
        let mut a = app();
        let r = a.detail.open.as_mut().unwrap().record.as_mut().unwrap();
        for (key, value) in change.as_object().unwrap() {
            r[key] = value.clone();
        }
        open_read(&mut a);
        assert!(a.sent.is_empty(), "{change}");
        assert!(!drawn(&a));
    }
    let mut a = app();
    open_read(&mut a);
    respond(&mut a, KIND, data(vec![check(1, "Alice")], 1, Value::Null));
    assert!(drawn(&a));
    a.prefs.privacy = Privacy::HideAmounts;
    assert!(!drawn(&a));
    a.prefs.privacy = Privacy::Normal;
    // A reply for a row the panel no longer shows is dropped.
    a.detail.open.as_mut().unwrap().record.as_mut().unwrap()["id"] = json!("other");
    assert!(!drawn(&a));
    let mut a = app();
    open_read(&mut a);
    let mut unsupported = data(vec![], 0, Value::Null);
    unsupported["supported"] = json!(false);
    respond(&mut a, KIND, unsupported);
    assert!(!drawn(&a));
}

#[test]
fn an_answer_reaches_the_panel_that_asked_and_nobody_once_it_is_gone() {
    use crate::txdetail::TabSlot;
    // Parked behind another tab, the panel still takes its answer.
    let mut a = app();
    open_read(&mut a);
    let parked = a.detail.open.take();
    a.detail.tabs = vec![TabSlot {
        parked,
        pinned: true,
    }];
    let mut other = app();
    a.detail.open = other.detail.open.take();
    respond(&mut a, KIND, data(vec![check(1, "Alice")], 1, Value::Null));
    let slot = a.detail.tabs[0].parked.as_ref().unwrap();
    assert_eq!(slot.signatures.data["count"], 1);
    assert!(
        state(&a).data.is_null(),
        "never another panel of the same row"
    );

    // Once the panel dropped the request, its answer reaches nobody and the
    // next request is not held up.
    let mut a = app();
    open_read(&mut a);
    let old = pending(&mut a);
    a.detail.open.as_mut().unwrap().signatures = State::default();
    open_read(&mut a);
    let new = a
        .pending
        .iter()
        .find(|(id, (tag, _, _))| *tag == TAG && **id != old)
        .unwrap()
        .0
        .clone();
    drop_answers(&mut a);
    answer(
        &mut a,
        &old,
        KIND,
        data(vec![check(1, "Old")], 1, Value::Null),
    );
    a.pump();
    assert!(state(&a).data.is_null());
    answer(
        &mut a,
        &new,
        KIND,
        data(vec![check(2, "New")], 2, Value::Null),
    );
    a.pump();
    assert_eq!(state(&a).data["count"], 2);
}

#[test]
fn a_name_given_after_the_check_says_so() {
    let key = json!({"fingerprint": "c7d82f40", "name": "Alice"});
    assert_eq!(key_name(&key), "Alice");
    let mut later = key;
    later["named_later"] = json!(true);
    let shown = key_name(&later);
    assert!(shown.contains("Alice") && shown != "Alice", "{shown}");
}

#[test]
fn a_rename_reads_the_wallets_open_and_parked_payments_again() {
    use crate::txdetail::TabSlot;
    let mut a = app();
    open_read(&mut a);
    respond(&mut a, KIND, data(vec![check(1, "")], 1, Value::Null));
    let parked = a.detail.open.take();
    a.detail.tabs = vec![TabSlot {
        parked,
        pinned: true,
    }];
    let mut other = app();
    a.detail.open = other.detail.open.take();
    a.sent.clear();
    reload(&mut a, "another");
    assert!(a.sent.is_empty());
    reload(&mut a, "w");
    assert_eq!(a.sent.len(), 1);
    respond(&mut a, KIND, data(vec![check(1, "Alice")], 1, Value::Null));
    let slot = a.detail.tabs[0].parked.as_ref().unwrap();
    let key = &slot.signatures.data["checks"][0]["keys"][0];
    assert_eq!(key["name"], "Alice");
}

#[test]
fn the_check_date_follows_the_language() {
    use crate::i18n::{Lang, lang, set_lang};
    let previous = lang();
    for (locale, date) in [
        (Lang::De, "03.11.2026, 16:32 UTC"),
        (Lang::En, "4:32\u{202f}PM UTC"),
    ] {
        set_lang(locale);
        let shown = checked_at(&check(1, "Alice"));
        assert!(shown.contains(date), "{shown}");
        assert!(!shown.contains("2026-11-03"), "{shown}");
    }
    set_lang(previous);
}

#[test]
fn only_a_proposal_key_missing_from_the_synced_payment_is_a_difference() {
    let signed = |source: &str, keys: &[&str]| {
        let keys: Vec<Value> = keys.iter().map(|k| json!({"fingerprint": k})).collect();
        json!({"source": source, "keys": keys})
    };
    let synced = signed("witness", &["a", "b"]);
    let partial = signed("psbt", &["a"]);
    let other = signed("psbt", &["a", "c"]);
    assert!(!proposal_differs(&[]));
    assert!(!proposal_differs(std::slice::from_ref(&other)));
    assert!(!proposal_differs(&[synced.clone(), partial.clone()]));
    assert!(proposal_differs(&[synced.clone(), other.clone()]));
    assert!(proposal_differs(&[other, partial, synced]));
}

#[test]
fn a_later_proposal_check_does_not_hide_the_synced_signatures() {
    let mut a = app();
    open_read(&mut a);
    let mut proposal = check(2, "Draft key");
    proposal["source"] = json!("psbt");
    proposal["wtxid"] = Value::Null;
    respond(
        &mut a,
        KIND,
        data(vec![proposal, check(1, "Alice")], 2, Value::Null),
    );
    let els = crate::ui::oneline::probe::elements(420., move || {
        view(&a, &a.tk(), a.detail.open.as_ref().unwrap()).unwrap()
    });
    let has = |s: &str| els.iter().any(|e| e.text.as_deref() == Some(s));
    assert!(has("Alice") && !has("Draft key"));
}
