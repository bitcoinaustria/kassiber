use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, answer_error, drop_answers, quiet_app},
};

fn app() -> App {
    let mut a = quiet_app();
    a.locked = false;
    a.prefs.privacy = Privacy::Normal;
    a.route = Route("/connections/w".into());
    a.reads.insert(
        "ui.overview.snapshot".into(),
        Reply {
            kind: "ui.overview.snapshot".into(),
            data: json!({"connections": [{"id": "w", "kind": "descriptor", "chain": "bitcoin", "label": "Vault"}]}),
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

fn data(revision: i64, alice: &str) -> Value {
    json!({"supported": true, "wallet": "w", "policy": "rule", "revision": revision, "required": 2,
        "total": 2, "signers": [{"fingerprint": "ad9b6af1", "name": "Finance"},
            {"fingerprint": "c7d82f40", "name": alice}], "payments": [], "next": null})
}

fn pending(a: &mut App) -> String {
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == TAG)
        .unwrap()
        .0
        .clone();
    drop_answers(a);
    id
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

#[test]
fn the_card_reads_once_and_a_rename_sends_every_name_with_its_revision() {
    let mut a = app();
    assert!(poll(&mut a) && !poll(&mut a));
    assert_eq!(a.sent.len(), 1);
    assert_eq!(a.sent[0].1["wallet"], "w");
    respond(&mut a, KIND, data(3, ""));
    assert!(card(&a, &a.tk()).is_some());

    edit(&mut a, Some("c7d82f40".into()));
    a.wallets.detail.signers.name = TextEdit::new(" Alice ");
    save(&mut a);
    save(&mut a);
    assert_eq!(a.sent.len(), 2, "one save at a time");
    edit(&mut a, Some("ad9b6af1".into()));
    edit(&mut a, None);
    let s = &a.wallets.detail.signers;
    assert_eq!(
        s.editing.as_deref(),
        Some("c7d82f40"),
        "the save keeps its edit"
    );
    let (kind, args) = (&a.sent[1].0, &a.sent[1].1);
    assert_eq!(kind, RENAME);
    assert_eq!(
        (&args["policy"], &args["revision"]),
        (&json!("rule"), &json!(3))
    );
    assert_eq!(
        args["names"],
        json!({"ad9b6af1": "Finance", "c7d82f40": "Alice"})
    );

    // A refusal keeps the draft; the same draft then saves.
    let id = pending(&mut a);
    answer_error(&mut a, &id, json!({"code": "signer_name", "message": "x"}));
    a.pump();
    let s = &a.wallets.detail.signers;
    assert_eq!(s.error, Some(t("connections:signers.invalidName")));
    assert_eq!(
        (s.editing.as_deref(), s.name.text.as_str()),
        (Some("c7d82f40"), " Alice ")
    );
    save(&mut a);
    respond(&mut a, RENAME, data(4, "Alice"));
    let s = &a.wallets.detail.signers;
    assert!(s.editing.is_none() && s.error.is_none());
    assert_eq!(s.data["revision"], 4);
}

#[test]
fn leaving_hiding_or_switching_drops_names_and_late_replies() {
    for case in ["tab", "hidden", "wallet", "generation"] {
        let mut a = app();
        poll(&mut a);
        respond(&mut a, KIND, data(1, "Alice"));
        a.book_generation += 1;
        a.wallets.detail.generation = a.book_generation;
        poll(&mut a);
        match case {
            "tab" => a.wallets.detail.tab = Tab::Transactions,
            "hidden" => a.prefs.privacy = Privacy::HideAmounts,
            "wallet" => a.route = Route("/connections/other".into()),
            _ => a.book_generation += 1,
        }
        respond(&mut a, KIND, data(2, "Mallory"));
        assert!(card(&a, &a.tk()).is_none(), "{case}");
        assert_ne!(a.wallets.detail.signers.data["revision"], 2, "{case}");
    }
}

#[test]
fn wallets_without_a_supported_rule_show_no_card() {
    let mut a = app();
    poll(&mut a);
    respond(&mut a, KIND, json!({"supported": false, "wallet": "w"}));
    assert!(card(&a, &a.tk()).is_none());
}

#[test]
fn a_failed_first_read_says_so_and_can_be_repeated() {
    let mut a = app();
    poll(&mut a);
    assert!(card(&a, &a.tk()).is_none(), "nothing while it reads");
    let id = pending(&mut a);
    answer_error(
        &mut a,
        &id,
        json!({"code": "internal_error", "message": "x"}),
    );
    a.pump();
    assert!(card(&a, &a.tk()).is_some());
    assert!(!poll(&mut a), "never repeated on its own");
    a.wallets.detail.signers = State::default();
    assert!(poll(&mut a));
    respond(&mut a, KIND, data(1, "Alice"));
    assert_eq!(a.wallets.detail.signers.error, None);
}

#[test]
fn a_checked_payment_reloads_the_shown_card_but_never_a_pending_rename() {
    let mut a = app();
    reload(&mut a, "w");
    assert!(a.sent.is_empty(), "nothing shown yet");
    assert!(poll(&mut a));
    respond(&mut a, KIND, data(3, ""));
    reload(&mut a, "other");
    assert_eq!(a.sent.len(), 1);
    edit(&mut a, Some("c7d82f40".into()));
    reload(&mut a, "w");
    assert_eq!(a.sent.len(), 2);
    let mut page = data(3, "");
    page["payments"] = json!([{"row": "row"}]);
    respond(&mut a, KIND, page);
    let s = &a.wallets.detail.signers;
    assert_eq!(s.data["payments"][0]["row"], "row");
    assert!(s.editing.is_some(), "a name being typed stays");
    a.wallets.detail.signers.name = TextEdit::new("Alice");
    save(&mut a);
    reload(&mut a, "w");
    assert_eq!(a.sent.len(), 3);
    respond(&mut a, RENAME, data(4, "Alice"));
    assert!(a.wallets.detail.signers.editing.is_none());
}
