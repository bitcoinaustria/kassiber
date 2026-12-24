use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, answer_error, drop_answers, inject_ticket, quiet_app},
};

pub(super) fn history() -> App {
    let mut a = quiet_app();
    a.prefs.experimental_pro = cfg!(feature = "pro");
    a.route = Route("/connections/w".into());
    a.prefs.privacy = Privacy::Normal;
    let d = &mut a.wallets.detail;
    d.wallet = "w".into();
    d.generation = a.book_generation;
    d.tab = Tab::Details;
    d.roster = Some(History {
        serial: 12,
        data: json!({"wallet":"w","policy":"original","names":{"aa0000bb":"Finance"}}),
        ..Default::default()
    });
    a
}

pub(super) fn pending(a: &mut App) -> String {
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

#[test]
fn a_refused_name_keeps_the_draft_and_a_changed_policy_closes_it() {
    for (code, kept) in [("signer_name", true), ("draft_stale", false)] {
        let mut a = history();
        edit(&mut a, "aa0000bb");
        a.wallets.detail.roster.as_mut().unwrap().name = TextEdit::new("Office");
        save(&mut a);
        let (_, sent) = a.sent.iter().find(|(k, _)| k == SIGNERS).unwrap();
        assert_eq!(sent["action"], "rename");
        assert_eq!(sent["policy"], "original");
        assert_eq!(sent["names"]["aa0000bb"], "Office");
        let id = pending(&mut a);
        answer_error(&mut a, &id, json!({"code":code,"message":"refused"}));
        a.pump();
        let h = a.wallets.detail.roster.as_ref().unwrap();
        assert_eq!(h.editing.is_some() && h.data.is_object(), kept, "{code}");
        assert!(h.error.is_some());
    }
}

#[test]
fn only_a_complete_transaction_id_can_be_checked() {
    assert_eq!(txid(&"AB".repeat(32)), Some("ab".repeat(32)));
    assert!(txid(&"ab".repeat(31)).is_none());
    assert!(txid(&"gz".repeat(32)).is_none());
}

#[test]
fn wallet_summary_is_private_and_bound_to_the_visible_wallet() {
    let kind = POLICY;
    for condition in [
        "visible",
        "masked",
        "locked",
        "switched",
        "refreshed",
        "left",
        "wrong-wallet",
    ] {
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.prefs.privacy = Privacy::Normal;
        let (id, ticket) = inject_ticket(&mut a, kind, "wallets.detail.policy");
        let d = &mut a.wallets.detail;
        d.generation = a.book_generation;
        d.wallet = "w".into();
        d.policy = Policy::Pending(ticket);
        match condition {
            "masked" => a.prefs.privacy = Privacy::HideAmounts,
            "locked" => a.locked = true,
            "switched" => a.route = Route("/connections/other".into()),
            "refreshed" => a.book_generation += 1,
            "left" => d.leave(),
            _ => {}
        }
        let wallet = if condition == "wrong-wallet" {
            "other"
        } else {
            "w"
        };
        answer(
            &mut a,
            &id,
            kind,
            json!({"wallet":wallet,"required":1,"total":1,"names":{"aa00bb11":"Finance"}}),
        );
        a.pump();
        assert!(a.read(kind).is_none());
        if condition == "visible" {
            assert!(matches!(
                &a.wallets.detail.policy,
                Policy::Ready {
                    required: 1,
                    total: 1
                }
            ));
            a.wallets.detail.selected.insert("test:0".into(), 42);
            super::super::addresses::scene(&mut a);
            #[cfg(feature = "pro")]
            super::super::draft::scene_address(&mut a, 1);
            a.prefs.privacy = Privacy::HideAll;
            assert!(poll(&mut a, &mut rune::Tx::default()));
            assert!(a.wallets.detail.selected.is_empty());
            #[cfg(feature = "pro")]
            assert!(a.wallets.detail.draft.is_none());
            assert_eq!(a.wallets.detail.tab, super::super::Tab::Transactions);
        }
        assert!(
            !matches!(a.wallets.detail.policy, Policy::Ready { .. }),
            "{condition}"
        );
    }
}

#[test]
fn only_a_successful_current_file_export_records_a_local_event() {
    for case in ["success", "exists", "stale", "masked"] {
        let mut a = history();
        local::fixture(&mut a);
        let dir = crate::persist::file::temp_dir("check-export");
        local::enable_exports(&mut a);
        let output = dir.join("private-filename.txt");
        if case == "exists" {
            std::fs::write(&output, "original").unwrap();
        }
        let kind = crate::wallets::pro::CONFIG;
        let (id, ticket) = inject_ticket(&mut a, kind, TAG);
        let h = a.wallets.detail.roster.as_mut().unwrap();
        h.pending = Some(ticket);
        h.export = true;
        h.save = Some((output.clone(), provision::Payload::Field("descriptor")));
        let policy = if case == "stale" { "b" } else { "a" }.repeat(64);
        if case == "masked" {
            a.prefs.privacy = Privacy::HideAll;
        }
        answer(
            &mut a,
            &id,
            kind,
            json!({"wallet":"w","policy":policy,"descriptor":"public material"}),
        );
        a.pump();
        let edits = local::sent(&a);
        let raw = json!(edits).to_string();
        assert!(!raw.contains("private-filename") && !raw.contains("public material"));
        assert_eq!(edits.len(), usize::from(case == "success"), "{case}");
        match case {
            "success" => {
                assert_eq!(std::fs::read_to_string(output).unwrap(), "public material");
                assert_eq!(edits[0]["edit"]["Export"]["format"], "Branches");
            }
            "exists" => assert_eq!(std::fs::read_to_string(output).unwrap(), "original"),
            _ => assert!(!output.exists()),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn public_exports_require_the_original_wallet_and_policy_and_stay_out_of_reads() {
    let kind = crate::wallets::pro::CONFIG;
    for scenario in ["normal", "masked", "stale", "switched"] {
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.locked = false;
        a.prefs.privacy = Privacy::Normal;
        let (id, ticket) = inject_ticket(&mut a, kind, TAG);
        let d = &mut a.wallets.detail;
        d.generation = a.book_generation;
        d.wallet = "w".into();
        d.roster = Some(History {
            pending: Some(ticket),
            data: json!({"policy":"original"}),
            export: true,
            ..Default::default()
        });
        if scenario == "masked" {
            a.prefs.privacy = Privacy::HideAll;
        }
        if scenario == "switched" {
            a.route = Route("/connections/other".into());
        }
        let policy = if scenario == "stale" {
            "changed"
        } else {
            "original"
        };
        answer(
            &mut a,
            &id,
            kind,
            json!({"wallet":"w","policy":policy,"descriptor":"public material","names":{}}),
        );
        a.pump();
        assert!(a.read(kind).is_none());
        assert_eq!(
            a.wallets
                .detail
                .roster
                .as_ref()
                .is_some_and(|h| h.config["descriptor"].is_string()),
            scenario == "normal",
            "{scenario}"
        );
    }
}

#[test]
fn names_stay_in_the_active_dialog_and_never_enter_shared_reads() {
    let mut a = quiet_app();
    for condition in [
        "visible",
        "masked",
        "locked",
        "switched",
        "refreshed",
        "closed",
    ] {
        a.route = Route("/connections/w".into());
        a.prefs.privacy = Privacy::Normal;
        a.locked = false;
        let (id, ticket) = inject_ticket(&mut a, SIGNERS, TAG);
        let d = &mut a.wallets.detail;
        d.generation = a.book_generation;
        d.wallet = "w".into();
        d.roster = Some(History {
            pending: Some(ticket),
            ..Default::default()
        });
        match condition {
            "masked" => a.prefs.privacy = Privacy::HideAll,
            "locked" => a.locked = true,
            "switched" => a.route = Route("/connections/other".into()),
            "refreshed" => a.book_generation += 1,
            "closed" => close(&mut a),
            _ => {}
        }
        answer(
            &mut a,
            &id,
            SIGNERS,
            json!({"wallet":"w","names":{"deadbeef":"Finance"}}),
        );
        a.pump();
        assert!(a.read(SIGNERS).is_none());
        if condition == "visible" {
            edit(&mut a, "deadbeef");
            assert_eq!(
                a.wallets.detail.roster.as_ref().unwrap().name.text,
                "Finance"
            );
            a.prefs.privacy = Privacy::HideAll;
            assert!(poll(&mut a, &mut rune::Tx::default()));
        }
        assert!(a.wallets.detail.roster.is_none(), "{condition}");
    }
}
