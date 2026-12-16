use super::*;
use crate::{
    app::tests::{answer, answer_error, drop_answers, quiet_app},
    persist::file,
};

fn managed() -> App {
    let mut a = quiet_app();
    a.route = crate::app::Route("/connections/w".into());
    a.wallets.detail.wallet = "w".into();
    a.wallets.detail.generation = a.book_generation;
    a.locked = false;
    a.prefs.privacy = crate::app::Privacy::Normal;
    signers::scene_manage(&mut a, false);
    fixture(&mut a);
    a
}

fn receipt(a: &mut App, data: Option<Value>) {
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == signers::TAG)
        .unwrap()
        .0
        .clone();
    drop_answers(a);
    if let Some(data) = data {
        answer(a, &id, super::super::INSPECTION, data);
    } else {
        answer_error(a, &id, json!({"code":"stale"}));
    }
    a.pump();
}

fn response(l: &Log) -> Value {
    json!({"wallet":"w","account_id":l.account,"policy_id":l.policy,"checks_history":l,"checks_revision":"rev"})
}

#[test]
fn versioned_observations_do_not_revalidate_after_reverting_a_policy() {
    let mut a = managed();
    let mut snap = snapshot(bound(&a).unwrap()).unwrap();
    let s = &mut a.wallets.detail.local;
    let mut l = Log::new(&s.account, &s.policy);
    l.push(
        Check::Signer {
            key: snap.key_ids[0].clone(),
            usb: true,
        },
        1,
    );
    let event = l.events[0].clone();
    s.bind(&response(&l));
    assert!(s.current(&event, &snap));
    let keys = std::mem::take(&mut snap.key_ids);
    assert!(!s.current(&event, &snap));
    snap.key_ids = keys;
    l.observe(&"b".repeat(64), 2).unwrap();
    l.observe(&snap.policy_id, 3).unwrap();
    s.bind(&response(&l));
    assert!(!s.current(&event, &snap));
}

#[test]
fn metadata_is_typed_and_clear_requires_confirmation() {
    let mut a = managed();
    let dir = file::temp_dir("book-only");
    a.wallets.detail.local.fixture = Some(dir.clone());
    export(&mut a, Format::Bsms, Channel::File);
    assert!(sent(&a).is_empty());
    let meta = Metadata {
        device: 2,
        role: 1,
        label: 3,
    };
    assert!(save_metadata(&mut a, "aa0000bb", meta));
    assert_eq!(metadata(&a, "aa0000bb"), Some(Metadata::default()));
    let edit = sent(&a)[0];
    assert_eq!(
        edit["edit"],
        json!({"Metadata":{"key":"d".repeat(64),"value":meta}})
    );
    for field in [
        "path",
        "file_name",
        "descriptor",
        "aa0000bb",
        "Finance",
        "address",
        "signature",
        "xpub",
    ] {
        assert!(!edit.to_string().contains(field));
    }
    let mut l = Log::new(&"c".repeat(64), &"a".repeat(64));
    l.metadata.insert("d".repeat(64), meta);
    receipt(&mut a, Some(response(&l)));
    assert_eq!(metadata(&a, "aa0000bb"), Some(meta));
    clear(&mut a);
    assert!(a.wallets.detail.local.pending.is_empty());
    clear(&mut a);
    assert!(
        sent(&a)
            .iter()
            .any(|v| v["edit"] == "Clear" && v["revision"] == "rev")
    );
    receipt(
        &mut a,
        Some(json!({"wallet":"w","account_id":l.account,"policy_id":l.policy})),
    );
    assert!(a.wallets.detail.local.log.is_none());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_move_requires_consent_full_receipt_and_unchanged_source() {
    for case in [
        "success",
        "changed",
        "error",
        "wrong-wallet",
        "new-book",
        "incomplete",
        "locked",
    ] {
        let mut a = managed();
        let dir = file::temp_dir("legacy-move");
        let s = &mut a.wallets.detail.local;
        s.fixture = Some(dir.clone());
        let mut l = Log::new(&s.account, &s.policy);
        l.push(
            Check::Address {
                branch: 1,
                index: 7,
                device: false,
            },
            123,
        );
        let path = dir.join(&l.account);
        std::fs::write(dir.join(".wallet-checks.lock"), "").unwrap();
        let mut old = json!(l);
        old.as_object_mut().unwrap().remove("imported");
        file::write(&path, &old).unwrap();
        s.load(&l.account, &l.policy, &json!({"identity":{}}));
        assert_eq!(s.legacy, Some(l.clone()));
        assert!(s.log.is_none());
        assert!(sent(&a).is_empty());
        legacy::migrate(&mut a);
        assert!(path.exists());
        assert_eq!(sent(&a)[0]["edit"]["Import"], json!(l));
        l.imported = 1;
        let mut reply = response(&l);
        match case {
            "changed" => std::fs::write(&path, "changed").unwrap(),
            "wrong-wallet" => reply["wallet"] = json!("another"),
            "locked" => a.locked = true,
            "new-book" => a.book_generation += 1,
            "incomplete" => reply["checks_history"]["exports"] = json!(true),
            _ => {}
        }
        receipt(&mut a, (case != "error").then_some(reply));
        assert_eq!(path.exists(), case != "success", "{case}");
        if case == "success" {
            assert_eq!(a.wallets.detail.local.log, Some(l));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
