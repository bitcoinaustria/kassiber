use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, drop_answers, quiet_app},
};

fn book(app: &mut App, profile: &str) {
    app.reads.insert(
        "ui.profiles.snapshot".into(),
        Reply {
            kind: "ui.profiles.snapshot".into(),
            data: json!({"activeWorkspaceId":"w","activeProfileId":profile}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
}

fn start() -> App {
    let mut app = quiet_app();
    app.route = Route(ROUTE.into());
    app.locked = false;
    app.sent.clear();
    book(&mut app, "a");
    app
}

fn inventory() -> Value {
    json!({"schema_version":1,"snapshot":"reviewed","network":"main","omitted_inventory_rows":0,
        "holdings":[{"outpoint":"A:0","wallet_id":"one","amount_msat":"9007199254740995"},
        {"outpoint":"B:1","wallet_id":"two","amount_msat":"2000"},
        {"outpoint":"C:2","wallet_id":"three","amount_msat":"15000"}]})
}

fn response() -> Value {
    json!({"schema_version":1,"snapshot":"reviewed","network":"main","comparison":{
        "collaborative":false,"pairs":[{"inputs":["A:0","B:1"],"public_observer":"new_link_possible",
        "owner_history":"different_identity_exposure"}]}})
}

fn deliver(app: &mut App, data: Value) {
    let id = app
        .pending
        .iter()
        .find(|(_, (_, kind, _))| kind == KIND)
        .unwrap()
        .0
        .clone();
    drop_answers(app);
    answer(app, &id, KIND, data);
    app.pump();
    assert!(app.read(KIND).is_none());
}

#[test]
fn scoped_inspection_and_pair_do_not_touch_mirror_or_ai() {
    let mut a = start();
    a.provenance.mirror.payload = Some(json!({"public":true}));
    inspect(&mut a);
    assert_eq!(
        a.sent,
        vec![(KIND.into(), json!({"expected_scope":a.expected_scope()}))]
    );
    deliver(&mut a, inventory());
    edit(&mut a, |s| s.toggle(1));
    compare(&mut a);
    assert_eq!(a.sent.len(), 1);
    edit(&mut a, |s| {
        s.toggle(0);
        s.toggle(2);
    });
    compare(&mut a);
    let review = &a.sent.last().unwrap().1["review"];
    assert_eq!(review["selected"], json!(["B:1", "A:0"]));
    assert_eq!(review["snapshot"], "reviewed");
    assert_eq!(review["network"], "main");
    assert!(review.get("batches").is_none());
    edit(&mut a, |s| {
        s.picks[0].verification = Some("none");
        s.picks[0].exposed = true;
    });
    // A reply from the old review must not be applied after editing.
    deliver(&mut a, response());
    assert!(
        a.provenance
            .mirror
            .origins
            .as_ref()
            .unwrap()
            .outcome
            .is_none()
    );
    compare(&mut a);
    let changes = &a.sent.last().unwrap().1["review"]["batches"][0]["changes"];
    assert_eq!(
        *changes,
        json!([{"subject":"B:1","action":"confirm","verification":"none","other_exposure":true,"payment":"unknown","method":"unknown"}])
    );
    deliver(&mut a, response());
    assert!(
        a.provenance
            .mirror
            .origins
            .as_ref()
            .unwrap()
            .outcome
            .is_some()
    );
    edit(&mut a, |s| s.collaborative = true);
    assert!(
        a.provenance
            .mirror
            .origins
            .as_ref()
            .unwrap()
            .outcome
            .is_none()
    );
    compare(&mut a);
    assert_eq!(a.sent.last().unwrap().1["review"]["collaborative"], true);
    deliver(&mut a, response());
    // An answer to something else: the coins are read again, and the picks stay for them.
    let s = a.provenance.mirror.origins.as_ref().unwrap();
    assert!(!s.failed && s.inventory.is_none() && s.outcome.is_none());
    assert!(a.sent.last().unwrap().1.get("review").is_none());
    deliver(&mut a, inventory());
    let review = &a.sent.last().unwrap().1["review"];
    assert_eq!(review["selected"], json!(["B:1", "A:0"]));
    assert_eq!(review["collaborative"], true);
    assert_eq!(a.provenance.mirror.payload, Some(json!({"public":true})));
    assert!(a.sent.iter().all(|(kind, _)| kind == KIND));
}

#[test]
fn leaving_or_hiding_cannot_restore_an_old_inventory() {
    for invalidate in [
        close as fn(&mut App),
        |a| a.locked = true,
        |a| a.prefs.privacy = Privacy::HideAll,
        |a| a.prefs.privacy = Privacy::HideAmounts,
        |a| book(a, "b"),
        |a| a.route = Route("/connections".into()),
    ] {
        let mut a = start();
        inspect(&mut a);
        invalidate(&mut a);
        deliver(&mut a, inventory());
        assert!(a.provenance.mirror.origins.is_none());
        if a.prefs.hide_sensitive() {
            inspect(&mut a);
            assert_eq!(a.sent.len(), 1);
        }
    }
}

#[test]
fn identity_evidence_does_not_require_guessing_a_verification_answer() {
    let mut s = Session::default();
    let mut data = inventory();
    for i in 3..=PAGE {
        data["holdings"].as_array_mut().unwrap().push(json!({
            "wallet_id":"other","outpoint":format!("X:{i}"),"amount_msat":"1000"
        }));
    }
    s.accept(&data).unwrap();
    s.toggle(0);
    s.page = 1;
    s.toggle(PAGE);
    s.picks[1].exposed = true;
    let review = s.review().unwrap();
    assert_eq!(review["selected"], json!(["A:0", format!("X:{PAGE}")]));
    let changes = review["batches"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["verification"], "unknown");
    assert_eq!(changes[0]["other_exposure"], true);
}

#[test]
fn book_refresh_discards_private_answers_before_the_generation_changes() {
    let mut a = start();
    a.provenance.mirror.payload = Some(json!({"public":true}));
    inspect(&mut a);
    deliver(&mut a, inventory());
    edit(&mut a, |s| {
        s.toggle(0);
        s.toggle(1);
        s.picks[0].verification = Some("full");
    });
    compare(&mut a);
    let generation = a.book_generation;
    a.refresh_book(false);
    assert!(a.busy.syncing);
    assert_eq!(a.book_generation, generation);
    assert!(a.provenance.mirror.origins.is_none());
    assert!(panel(&a, &a.tk(), true).is_none());
    let sent = a.sent.len();
    inspect(&mut a);
    assert_eq!(a.sent.len(), sent);
    deliver(&mut a, response());
    assert!(a.provenance.mirror.origins.is_none());
    assert_eq!(a.provenance.mirror.payload, Some(json!({"public":true})));

    let id = a
        .pending
        .iter()
        .find(|(_, (_, kind, _))| kind == "ui.freshness.run")
        .unwrap()
        .0
        .clone();
    answer(&mut a, &id, "ui.freshness.run", json!({}));
    a.pump();
    assert!(!a.busy.syncing);
    assert!(a.provenance.mirror.origins.is_none());
    inspect(&mut a);
    deliver(&mut a, inventory());
    let fresh = a.provenance.mirror.origins.as_ref().unwrap();
    assert!(fresh.inventory.is_some());
    assert!(fresh.picks.is_empty() && fresh.outcome.is_none());
}

#[test]
fn a_completed_comparison_is_discarded_on_refresh_and_privacy_changes() {
    for invalidate in [
        super::super::refresh as fn(&mut App),
        |a| a.prefs.privacy = Privacy::HideAmounts,
        |a| a.prefs.privacy = Privacy::HideAll,
        |a| a.route = Route("/connections".into()),
    ] {
        let mut a = start();
        let scope = a.expected_scope().to_string();
        st(&mut a).mounted_for = Some(scope.clone());
        st(&mut a).book = Some(scope);
        scene(&mut a);
        invalidate(&mut a);
        super::super::poll(&mut a, &mut rune::Tx::default());
        assert!(a.provenance.mirror.origins.is_none());
        assert!(a.sent.iter().all(|(kind, _)| kind != KIND));
    }
}

/// A refreshed book, for example after a sync of Kassiber's own, never shows the old coins, and
/// the comparison goes on with the same ones.
#[test]
fn a_refreshed_book_is_read_again_and_keeps_the_picked_coins() {
    let mut a = start();
    inspect(&mut a);
    a.book_generation += 1;
    deliver(&mut a, inventory());
    assert!(
        a.provenance
            .mirror
            .origins
            .as_ref()
            .unwrap()
            .inventory
            .is_none()
    );
    deliver(&mut a, inventory());
    edit(&mut a, |s| {
        s.toggle(1);
        s.toggle(0);
        s.picks[1].exposed = true;
    });
    let scope = a.expected_scope().to_string();
    st(&mut a).mounted_for = Some(scope.clone());
    st(&mut a).book = Some(scope);
    a.book_generation += 1;
    // As in the app: the page reads its report again at the same time.
    let mut tx = rune::Tx::default();
    for _ in 0..3 {
        super::super::poll(&mut a, &mut tx);
    }
    assert!(a.provenance.mirror.loading);
    assert!(
        a.provenance
            .mirror
            .origins
            .as_ref()
            .unwrap()
            .inventory
            .is_none()
    );
    // One of the coins was spent meanwhile.
    let mut newer = inventory();
    newer["snapshot"] = json!("newer");
    newer["holdings"].as_array_mut().unwrap().remove(1);
    deliver(&mut a, newer);
    let s = a.provenance.mirror.origins.as_ref().unwrap();
    assert_eq!(s.picks.len(), 1);
    assert!(s.picks[0].exposed && s.inventory.as_ref().unwrap().snapshot == "newer");
}

#[test]
fn selection_rejects_a_mismatched_response() {
    let mut s = Session::default();
    s.accept(&inventory()).unwrap();
    s.toggle(0);
    s.toggle(1);
    for (field, value) in [
        ("snapshot", json!("stale")),
        ("network", json!("regtest")),
        (
            "comparison",
            json!({
        "collaborative":false,"pairs":[{"inputs":["A:0","C:2"],"public_observer":"already_linked","owner_history":"different_identity_exposure"}]}),
        ),
    ] {
        let mut reply = response();
        reply[field] = value;
        assert!(s.accept(&reply).is_none());
        assert!(s.outcome.is_none());
    }
}

#[test]
#[cfg(feature = "tooling")]
fn the_two_views_are_visible_only_in_normal_mode() {
    use crate::i18n::{self, Lang};
    let size = (820., 1100.);
    let spec = rune::AppSpec::new("origins", size, start, |a, _| {
        i18n::set_lang(a.prefs.lang);
        panel(a, &a.tk(), true).unwrap_or_else(col)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    scene(&mut rt.state);
    for lang in [Lang::En, Lang::De] {
        for mode in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
            rt.state.prefs.lang = lang;
            rt.state.prefs.privacy = mode;
            rt.invalidate();
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            let tree = rt.accessibility_json();
            let findings = crate::checks::a11y_findings(&rt, &els);
            assert!(findings.is_empty(), "{findings:?}");
            let shown = mode == Privacy::Normal;
            assert_eq!(
                els.iter()
                    .any(|e| e.key.as_deref() == Some("pm-origins-result")),
                shown
            );
            assert!(!tree.to_string().contains(&"a".repeat(64)));
            for key in ["new", "different"] {
                assert_eq!(
                    els.iter()
                        .any(|e| e.text.as_deref() == Some(label(key).as_str())),
                    shown
                );
            }
        }
    }
}

#[test]
#[cfg(feature = "tooling")]
fn pair_reflows_and_details_are_local_to_the_selection() {
    for (width, wide) in [(420., false), (1140., true)] {
        let size = (width, 1300.);
        let spec = rune::AppSpec::new("origins", size, start, |a, _| {
            crate::i18n::set_lang(crate::i18n::Lang::De);
            panel(a, &a.tk(), a.shell.window_w >= 864.).unwrap_or_else(col)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_w = width;
        scene(&mut rt.state);
        let settle = |rt: &mut rune::Runtime<App>| {
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
        };
        settle(&mut rt);
        let elements = rt.elements();
        let bounds = |key: &str| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        };
        let (a, b) = (bounds("pm-coin-0"), bounds("pm-coin-1"));
        assert!(bounds("pm-origins-result")[1] < a[1]);
        if wide {
            assert!(a[0] + a[2] < b[0]);
        } else {
            assert!(a[1] + a[3] < b[1]);
        }
        for e in elements.iter().filter(|e| e.focusable) {
            assert!(
                e.rect[0] >= 0. && e.rect[0] + e.rect[2] <= width + 0.5,
                "{:?} at {:?}",
                e.key,
                e.rect
            );
        }
        let press = |rt: &mut rune::Runtime<App>, key: &str| {
            assert!(rt.accessibility_action(key, rune::rune_a11y::Action::Focus, None));
            settle(rt);
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(" ".into()),
                mods: Default::default(),
            });
            settle(rt);
        };
        press(&mut rt, "pm-details-0");
        assert!(
            rt.accessibility_json()
                .to_string()
                .contains(&"a".repeat(64))
        );
        assert!(rt.find("pm-origins-result").is_some());
        press(&mut rt, "pm-pick-1");
        assert!(rt.find("pm-origins-result").is_none());
        assert!(
            !rt.accessibility_json()
                .to_string()
                .contains(&"a".repeat(64))
        );
        assert!(rt.state.sent.is_empty());
    }
}
