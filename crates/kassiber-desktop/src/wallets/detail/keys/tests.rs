use super::*;
use crate::app::{
    Route,
    tests::{answer, answer_error, drop_answers, quiet_app},
};

fn app() -> App {
    let mut a = quiet_app();
    a.locked = false;
    a.onboarding.identity = Some(Default::default());
    a.route = Route("/connections/w".into());
    let connections = json!([
        {"id": "w", "kind": "wasabi", "chain": "bitcoin", "label": "Everyday"},
        {"id": "older", "kind": "wasabi", "chain": "bitcoin", "label": "Older"},
        {"id": "k", "kind": "kraken", "chain": "bitcoin", "label": "Kraken"},
    ]);
    a.reads.insert(
        "ui.overview.snapshot".into(),
        Reply {
            kind: "ui.overview.snapshot".into(),
            data: json!({ "connections": connections }),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
    a.wallets.detail.wallet = "w".into();
    a.wallets.detail.generation = a.book_generation;
    a.wallets.detail.tab = Tab::Details;
    a.sent.clear();
    a
}

fn pending(a: &mut App) -> String {
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == TAG)
        .expect("a request")
        .0
        .clone();
    drop_answers(a);
    id
}

fn respond(a: &mut App, kind: &str, data: Value) {
    let id = pending(a);
    answer(a, &id, kind, data);
    a.pump();
}

fn data() -> Value {
    json!({"sources": {"takes_keys": true, "histories": ["wasabi_bundle"], "unexplained": 3,
        "keys": [{"id": "k1", "script_types": ["p2wpkh"], "used": true, "removable": true}],
        "twice": {"wallet_id": "older", "wallet": "Older", "certain": true}}})
}

fn opened() -> App {
    let mut a = app();
    assert!(
        poll(&mut a) && !poll(&mut a),
        "one read per wallet and book state"
    );
    respond(&mut a, KIND, data());
    a.sent.clear();
    a
}

#[test]
fn only_wallets_that_can_hold_keys_are_asked() {
    let mut a = app();
    a.route = Route("/connections/k".into());
    a.wallets.detail.wallet = "k".into();
    assert!(!poll(&mut a) && a.sent.is_empty());
    let a = opened();
    assert!(card(&a, &a.tk()).is_some());
    assert_eq!(status_rows(&a, &a.tk()).len(), 2);
}

#[test]
fn a_key_is_added_once_bound_to_the_wallet_and_never_kept() {
    let mut a = opened();
    open_add(&mut a);
    submit(&mut a);
    assert!(a.sent.is_empty(), "an empty field sends nothing");
    if let Some(Ask::Add(key)) = a.wallets.detail.keys.dialog.as_mut().map(|d| &mut d.ask) {
        **key = TextEdit::new(" xpub-fixture ");
    }
    submit(&mut a);
    submit(&mut a);
    assert_eq!(a.sent.len(), 1, "one request at a time");
    let (kind, args) = a.sent[0].clone();
    assert_eq!(kind, ADD);
    assert_eq!(args["wallet_material"], "xpub-fixture");
    assert_eq!(
        (&args["wallet"], &args["expected_wallet_id"]),
        (&json!("w"), &json!("w"))
    );
    assert!(args.get("expected_scope").is_some());

    // The daemon's refusal stays in the dialog.
    let id = pending(&mut a);
    let refused = json!({"code": "validation", "message": "This wallet already has that key"});
    answer_error(&mut a, &id, refused);
    a.pump();
    let d = a.wallets.detail.keys.dialog.as_ref().unwrap();
    assert!(d.pending.is_none() && d.error.as_ref().unwrap() == &t(&k("badKey")));
}

/// Codex review on #1160: a change answered after its dialog closed is still the wallet's.
#[test]
fn a_change_outlives_its_dialog() {
    let mut a = opened();
    open_merge(&mut a);
    submit(&mut a);
    assert!(close(&mut a));
    // Another dialog, opened meanwhile, is not the one that asked.
    open_add(&mut a);
    respond(
        &mut a,
        MERGE,
        json!({"wallet": {"id": "older", "label": "Older"}}),
    );
    assert_eq!(a.toasts.last().unwrap().tone, ToastTone::Success);
    assert_eq!(a.route.0, "/connections/older");

    let mut a = opened();
    open(&mut a, Ask::Remove(None));
    submit(&mut a);
    assert!(close(&mut a));
    let id = pending(&mut a);
    answer_error(
        &mut a,
        &id,
        json!({"code": "app_error", "message": "refused"}),
    );
    a.pump();
    assert_eq!(a.toasts.last().unwrap().tone, ToastTone::Error);
    assert!(a.wallets.detail.source_changes.is_empty());
}

#[test]
fn keys_go_one_by_one_or_together() {
    for (id, field, value) in [
        (Some("k1".to_owned()), "key", json!("k1")),
        (None, "all", json!(true)),
    ] {
        let mut a = opened();
        open(&mut a, Ask::Remove(id));
        assert!(a.sent.is_empty(), "removing asks first");
        submit(&mut a);
        assert_eq!(a.sent[0].0, REMOVE);
        assert_eq!(a.sent[0].1[field], value);
    }
}

#[test]
fn a_merge_ends_on_the_wallet_that_stays() {
    let mut a = opened();
    open_merge(&mut a);
    submit(&mut a);
    assert_eq!(a.sent[0].0, MERGE);
    assert_eq!(a.sent[0].1["into"], "older");
    respond(
        &mut a,
        MERGE,
        json!({"wallet": {"id": "older", "label": "Older"}}),
    );
    assert_eq!(a.route.0, "/connections/older");
    assert!(a.wallets.detail.keys.dialog.is_none());
}
