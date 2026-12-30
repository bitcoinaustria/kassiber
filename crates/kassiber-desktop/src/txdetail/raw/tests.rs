use super::*;
use crate::{
    app::{
        Privacy, Route,
        tests::{answer, drop_answers, quiet_app},
    },
    txdetail::{Tab, TabSlot},
};

/// Version, one input, one output, locktime: 4 + 1 + 6 + 1 + 9 + 4 bytes.
const HEX: &str = "02000000012a2a2a2a2a2a01d2040000000000000000000000";

fn data() -> Value {
    json!({"supported": true, "row": "row", "txid": "ab".repeat(32), "source": "local", "hex": HEX, "fields": [
        {"at": 0, "len": 4, "kind": "version", "value": 2},
        {"at": 4, "len": 1, "kind": "input_count", "value": 1},
        {"at": 5, "len": 6, "kind": "previous_txid", "part": "input", "index": 0, "value": "cd".repeat(32)},
        {"at": 11, "len": 1, "kind": "output_count", "value": 1},
        {"at": 12, "len": 8, "kind": "amount_sat", "part": "output", "index": 0, "value": 1234},
        {"at": 20, "len": 1, "kind": "script_length", "part": "output", "index": 0, "value": 0},
        {"at": 21, "len": 4, "kind": "locktime_off", "value": 0},
    ]})
}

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
    o.record = Some(
        json!({"id": "row", "asset": "BTC", "chain": "bitcoin", "network": "signet",
        "externalId": "ab".repeat(32), "amountSat": 1234, "conf": 7}),
    );
    a.detail.open = Some(Box::new(o));
    a.sent.clear();
    a
}

fn press(a: &mut App) {
    let panel = a.detail.open.as_ref().unwrap().serial;
    toggle(a, panel);
}

fn state(a: &App) -> Option<&State> {
    a.detail.open.as_ref().unwrap().raw.as_ref()
}

fn respond(a: &mut App, data: Value) {
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == TAG)
        .unwrap()
        .0
        .clone();
    drop_answers(a);
    answer(a, &id, KIND, data);
    a.pump();
    assert!(
        !a.reads.contains_key(KIND),
        "raw bytes stay out of the shared cache"
    );
}

#[test]
fn the_section_reads_on_request_and_explains_each_field() {
    let size = (390., 810.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "tx-raw",
        size,
        app,
        |a: &App, _: &mut rune::Cx<App>| {
            let o = a.detail.open.as_deref().unwrap();
            crate::txdetail::tabs::details(a, &a.tk(), o, o.record.as_ref().unwrap(), 390.)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.state.sent.is_empty() && rt.find("txd-raw-bytes").is_none());
    rt.click("txd-raw");
    assert_eq!(rt.state.sent.len(), 1);
    assert_eq!(rt.state.sent[0].0, KIND);
    assert_eq!(rt.state.sent[0].1["row"], "row");
    assert!(rt.state.sent[0].1.get("lookup").is_none());
    rt.update(|a, _| respond(a, data()));
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("txd-raw-copy").is_some());
    let (x, y) = rt.find("txd-raw-field-4").unwrap();
    rt.pointer_move(x, y);
    rt.frame(1. / 60.);
    rt.frame(0.25);
    let tip = rt.help_tooltip().unwrap().0;
    assert!(tip.contains(&t("transactions:raw.output")), "{tip}");
    assert!(tip.contains("sat") && tip.contains("12–19"), "{tip}");
    rt.click("txd-raw-field-4");
    rt.frame(1. / 60.);
    let shown = state(&rt.state).unwrap().shown.as_ref().unwrap();
    assert_eq!(shown.selected, Some(4));
    assert!(shown.fields[4].related(&shown.fields[5]));
    assert!(!shown.fields[4].related(&shown.fields[2]));
    rt.click("txd-raw");
    assert!(state(&rt.state).is_none());
    assert_eq!(rt.state.sent.len(), 1);
}

#[test]
fn the_cores_own_reply_is_readable_and_every_field_has_a_name() {
    let mut reply: Value = serde_json::from_str(include_str!("example.json")).unwrap();
    reply["row"] = json!("row");
    let mut a = app();
    press(&mut a);
    respond(&mut a, reply);
    let shown = state(&a).unwrap().shown.as_ref().unwrap();
    for field in &shown.fields {
        let text = field.describe();
        assert!(!text.contains("transactions:raw"), "{text}");
        assert!(crate::i18n::has(&format!(
            "transactions:raw.fields.{}",
            field.kind
        )));
    }
    // Every kind the core can send, not only the ones in this example.
    let core = include_str!("../../../../wallets/src/transaction_bytes.rs");
    let annotate = core.split_once("fn witness_kind").unwrap().1;
    for kind in [
        "public_key",
        "witness_script",
        "witness_data",
        "schnorr_signature",
        "ecdsa_signature",
        "sighash",
        "sequence_rbf",
        "locktime_off",
        "locktime_height",
        "locktime_time",
    ] {
        assert!(annotate.contains(&format!("\"{kind}\"")), "{kind}");
        assert!(
            crate::i18n::has(&format!("transactions:raw.fields.{kind}")),
            "{kind}"
        );
    }
}

#[test]
fn only_an_expansion_with_the_setting_on_asks_for_a_lookup() {
    for (on, offline) in [(false, false), (true, true), (true, false)] {
        let mut a = app();
        a.graph.auto_source = Some(None);
        a.graph.auto_enabled = on;
        a.reads.insert(
            "ui.network.offline".into(),
            Reply {
                kind: "ui.network.offline".into(),
                data: json!({"offline": offline}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        assert!(!drop_stale(&mut a) && a.sent.is_empty());
        press(&mut a);
        let expected = on && !offline && super::super::graph::auto::allowed_here();
        assert_eq!(a.sent[0].1["lookup"] == "wallet_electrum", expected);
    }
}

#[test]
fn a_changed_panel_or_a_malformed_reply_shows_no_bytes() {
    for case in [
        "hidden",
        "closed",
        "other",
        "scope",
        "generation",
        "tab",
        "row",
        "hex",
        "gap",
        "short",
        "unavailable",
        "server",
    ] {
        let mut a = app();
        press(&mut a);
        let mut reply = data();
        let o = a.detail.open.as_mut().unwrap();
        match case {
            "hidden" => a.prefs.privacy = Privacy::HideAmounts,
            "closed" => press(&mut a),
            "other" => o.record.as_mut().unwrap()["id"] = json!("another"),
            "scope" => o.scope = None,
            "generation" => a.book_generation += 1,
            "tab" => o.tab = Tab::Classify,
            "row" => reply["row"] = json!("another"),
            "hex" => reply["hex"] = json!("zz"),
            "gap" => reply["fields"][3]["at"] = json!(12),
            "short" => {
                reply["fields"].as_array_mut().unwrap().pop();
            }
            "unavailable" => reply = json!({"supported": false}),
            _ => reply = json!({"supported": false, "reason": "electrum_failed"}),
        }
        respond(&mut a, reply);
        assert!(state(&a).is_none_or(|s| s.shown.is_none()), "{case}");
        let error = state(&a).and_then(|s| s.error);
        match case {
            "unavailable" => assert_eq!(error, Some("transactions:raw.unavailable")),
            "server" => assert_eq!(error, Some("transactions:raw.serverFailed")),
            "row" | "hex" | "gap" | "short" => {
                assert_eq!(error, Some("transactions:raw.failed"), "{case}");
            }
            _ => assert!(state(&a).is_none(), "{case}"),
        }
    }
}

#[test]
fn a_parked_tab_keeps_no_bytes_and_payment_hashes_offer_none() {
    let mut a = app();
    press(&mut a);
    respond(&mut a, data());
    assert!(state(&a).unwrap().shown.is_some());
    let parked = a.detail.open.take();
    a.detail.tabs = vec![TabSlot {
        parked,
        pinned: true,
    }];
    drop_stale(&mut a);
    assert!(a.detail.tabs[0].parked.as_ref().unwrap().raw.is_none());

    let mut a = app();
    let open = |a: &App| target(a, a.detail.open.as_ref().unwrap()).is_some();
    assert!(open(&a));
    a.detail.open.as_mut().unwrap().record.as_mut().unwrap()["paymentMethod"] = json!("Lightning");
    assert!(!open(&a));
}

#[test]
fn original_exports_deliver_each_result_when_two_are_pending() {
    use crate::{app::tests::answer_error, txdetail::originals};
    let mut a = app();
    let serial = a.detail.open.as_ref().unwrap().serial;
    let save = "ui.attachments.export_evidence";
    let mut ids = Vec::new();
    for path in ["first.csv", "second.csv"] {
        originals::request(
            &mut a,
            serial,
            save,
            &json!({"batch":"b","sha256":"sha"}),
            json!({"path":path}),
        );
        let id = a
            .pending
            .iter()
            .find(|(id, (_, k, _))| k == save && !ids.contains(*id))
            .unwrap()
            .0
            .clone();
        ids.push(id);
    }
    drop_answers(&mut a);
    answer_error(
        &mut a,
        &ids[0],
        json!({"code":"io_error","message":"write failed"}),
    );
    a.pump();
    assert_eq!(
        a.toasts.last().unwrap().title,
        crate::i18n::t("transactions:original.saveError")
    );
    answer(&mut a, &ids[1], save, json!({}));
    a.pump();
    assert_eq!(
        a.toasts.last().unwrap().title,
        crate::i18n::t("transactions:original.saved")
    );
}

#[test]
fn original_restore_refreshes_other_tabs_in_the_same_batch_without_opening_them() {
    check_sibling_refresh(false);
    check_sibling_refresh(true);
}

fn check_sibling_refresh(close_source: bool) {
    use crate::txdetail::{activate, originals};
    let list = "ui.attachments.import_sources";
    let restore = "ui.attachments.restore_original";
    let mut a = app();
    a.detail.tabs.push(TabSlot {
        parked: None,
        pinned: true,
    });
    for (id, batch) in [("sibling", "b"), ("unrelated", "other"), ("loading", "b")] {
        let mut tab = app().detail.open.take().unwrap();
        tab.record.as_mut().unwrap()["id"] = json!(id);
        let to = tab.target(Value::Null);
        a.detail.tabs.push(TabSlot {
            parked: Some(tab),
            pinned: true,
        });
        originals::read(&mut a, &to);
        if id != "loading" {
            let request = a
                .pending
                .iter()
                .find(|(_, (_, k, _))| k == list)
                .unwrap()
                .0
                .clone();
            drop_answers(&mut a);
            answer(
                &mut a,
                &request,
                list,
                json!({"encrypted":true,"sources":[
                    {"name":"old.csv","batch":batch,"sha256":"old","saved":false}
                ]}),
            );
            a.pump();
        }
    }
    let serial = a.detail.open.as_ref().unwrap().serial;
    originals::request(
        &mut a,
        serial,
        restore,
        &json!({"batch":"b","sha256":"old"}),
        json!({"path":"old.csv"}),
    );
    let request = a
        .pending
        .iter()
        .find(|(_, (_, k, _))| k == restore)
        .unwrap()
        .0
        .clone();
    activate(&mut a, 1);
    if close_source {
        crate::txdetail::close_tab(&mut a, 0);
    }
    a.sent.clear();
    drop_answers(&mut a);
    answer(&mut a, &request, restore, json!({"saved":true}));
    a.pump();
    let mut reads: Vec<_> = a
        .sent
        .iter()
        .map(|(kind, args)| {
            assert_eq!(kind, list);
            assert_eq!(args["expected_scope"], a.expected_scope());
            args["transaction"].as_str().unwrap()
        })
        .collect();
    reads.sort();
    if close_source {
        assert_eq!(reads, ["loading", "sibling"]);
    } else {
        assert_eq!(reads, ["loading", "row", "sibling"]);
    }
}

#[test]
fn original_restore_survives_refresh_but_cannot_follow_a_book_switch() {
    use crate::txdetail::originals;
    let restore = "ui.attachments.restore_original";
    for changed_book in [false, true] {
        let mut a = app();
        let serial = a.detail.open.as_ref().unwrap().serial;
        let start = |a: &mut App| {
            originals::request(
                a,
                serial,
                restore,
                &json!({"batch":"b","sha256":"old"}),
                json!({"path":"old.csv"}),
            )
        };
        start(&mut a);
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == restore)
            .unwrap()
            .0
            .clone();
        let before = a.sent.len();
        a.book_generation += 1;
        if changed_book {
            a.detail.open.as_mut().unwrap().scope =
                Some(json!({"workspace_id":"other","profile_id":"p"}));
        }
        drop_answers(&mut a);
        answer(&mut a, &id, restore, json!({}));
        a.pump();
        if changed_book {
            assert_eq!(a.sent.len(), before);
            continue;
        }
        assert_eq!(a.sent.len(), before + 1);
        assert_eq!(a.sent.last().unwrap().0, "ui.attachments.import_sources");
        a.detail.open.as_mut().unwrap().generation = Some(a.book_generation);
        start(&mut a);
        assert_eq!(a.sent.len(), before + 2);
        assert_eq!(a.sent.last().unwrap().0, restore);
    }
}

fn original_panel() -> rune::Runtime<App> {
    let size = (390., 810.);
    rune::App::new(rune::AppSpec::new(
        "tx-original",
        size,
        app,
        |a: &App, _: &mut rune::Cx<App>| {
            let o = a.detail.open.as_deref().unwrap();
            crate::txdetail::tabs::details(a, &a.tk(), o, o.record.as_ref().unwrap(), 390.)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.))
}

fn deliver(a: &mut App, kind: &str, data: Value) {
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, k, _))| *tag == crate::txdetail::originals::TAG && k == kind)
        .unwrap()
        .0
        .clone();
    drop_answers(a);
    answer(a, &id, kind, data);
    a.pump();
    assert!(!a.reads.contains_key(kind));
}

#[test]
fn original_list_can_retry_an_initial_failure_and_keeps_the_last_success() {
    use crate::txdetail::originals;
    let mut rt = original_panel();
    let list = "ui.attachments.import_sources";
    let read = |a: &mut App| {
        let to = a.detail.open.as_ref().unwrap().target(Value::Null);
        originals::read(a, &to);
    };
    let draw = |rt: &mut rune::Runtime<App>| {
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
    };
    rt.update(|a, _| {
        read(a);
        let id = a
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == list)
            .unwrap()
            .0
            .clone();
        drop_answers(a);
        crate::app::tests::refuse(a, &id, "io_error");
        a.pump();
    });
    draw(&mut rt);
    assert!(rt.find("txd-src-retry").is_some());
    rt.click("txd-src-retry");
    assert_eq!(rt.state.sent.len(), 2);
    assert_eq!(rt.state.sent[1].1["transaction"], "row");
    assert_eq!(
        rt.state.sent[1].1["expected_scope"],
        rt.state.expected_scope()
    );
    rt.update(|a, _| {
        deliver(
            a,
            list,
            json!({"sources":[{"name":"old.csv","batch":"b","saved":false}]}),
        );
        read(a);
        deliver(a, list, Value::Null);
    });
    draw(&mut rt);
    assert!(rt.find("txd-src-toggle").is_some());
    assert!(rt.find("txd-src-retry").is_some());
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    draw(&mut rt);
    assert!(rt.find("txd-src-retry").is_none());
    rt.update(|a, _| a.prefs.privacy = Privacy::Normal);
    draw(&mut rt);
    rt.click("txd-src-retry");
    rt.update(|a, _| deliver(a, list, json!({"sources":[]})));
    draw(&mut rt);
    assert!(rt.find("txd-src-retry").is_none());
    assert!(rt.find("txd-src-toggle").is_none());
}

#[test]
fn restoring_a_newer_export_refreshes_the_default_and_keeps_its_preview() {
    use crate::txdetail::originals;
    let mut rt = original_panel();
    let list = "ui.attachments.import_sources";
    let restore = "ui.attachments.restore_original";
    let preview = "ui.attachments.preview_original";
    let old = json!({"name":"old.csv","batch":"prior","sha256":"old","saved":true});
    let mut new = json!({"name":"new.csv","batch":"latest","sha256":"new","saved":false});
    rt.update(|a, _| {
        let to = a.detail.open.as_ref().unwrap().target(Value::Null);
        originals::read(a, &to);
        deliver(a, list, json!({"encrypted":true,"sources":[old,new]}));
    });
    rt.settle_all();
    rt.frame(1. / 60.);
    rt.click("txd-src-toggle");
    rt.update(|a, _| {
        assert_eq!(a.sent.last().unwrap().1["batch"], "prior");
        deliver(a, preview, json!({}));
        let panel = a.detail.open.as_ref().unwrap().serial;
        originals::request(a, panel, restore, &new, json!({"path":"new.csv"}));
        deliver(a, restore, json!({"saved":true}));
        assert_eq!(a.sent.iter().filter(|(k, _)| k == list).count(), 2);
        new["saved"] = json!(true);
        deliver(a, list, json!({"encrypted":true,"sources":[new,old]}));
        assert_eq!(
            a.sent.iter().rev().find(|(k, _)| k == preview).unwrap().1["batch"],
            "latest"
        );
        deliver(
            a,
            preview,
            json!({"header":["ID"],"start":1,"end":1,"total":1,"matched":1,
            "rows":[{"number":2,"cells":["match"],"hit":true}]}),
        );
    });
    rt.settle_all();
    rt.frame(1. / 60.);
    assert!(rt.find("txd-evidence-hit-0").is_some());
    rt.click("txd-src-toggle");
    rt.settle_all();
    rt.frame(1. / 60.);
    assert!(rt.find("txd-src-list").is_none());
    rt.click("txd-src-toggle");
    assert_eq!(rt.state.sent.last().unwrap().1["batch"], "latest");
}

#[test]
fn import_original_expands_in_place_and_drops_private_rows_on_lock() {
    use crate::txdetail::originals;
    let mut rt = original_panel();
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("txd-src-toggle").is_none());
    let height = |a: &rune::Runtime<App>| {
        a.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("txd-details-grid"))
            .unwrap()
            .rect[3]
    };
    let before = height(&rt);
    rt.update(|a, _| {
        let to = a.detail.open.as_ref().unwrap().target(Value::Null);
        originals::read(a, &to);
        deliver(
            a,
            "ui.attachments.import_sources",
            json!({"encrypted":true,"sources":[
                {"name":"example.csv","batch":"b","sha256":"sha","saved":true}
            ]}),
        );
    });
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.state.sent.len(), 1);
    assert_eq!(height(&rt), before);
    assert!(rt.find("txd-src-list").is_none());
    assert!(rt.find("txd-src-save-0").is_none());
    rt.click("txd-src-toggle");
    assert_eq!(rt.state.sent[1].0, "ui.attachments.preview_original");
    assert_eq!(rt.state.sent[1].1["transaction"], "row");
    assert_eq!(rt.state.sent[1].1["expected_scope"]["profile_id"], "p");
    // Complete an export while the original is still loading. Its reply
    // must not cancel the pending preview or consume the highlighted rows.
    rt.update(|a, _| {
        let serial = a.detail.open.as_ref().unwrap().serial;
        originals::request(
            a,
            serial,
            "ui.attachments.export_evidence",
            &json!({"batch":"b","sha256":"sha"}),
            json!({"path":"example.csv"}),
        );
        deliver(a, "ui.attachments.export_evidence", json!({}));
        assert_eq!(
            a.toasts.last().unwrap().title,
            crate::i18n::t("transactions:original.saved")
        );
    });
    rt.update(|a,_|deliver(a,"ui.attachments.preview_original",json!({"header":["ID","Amount"],"start":1,"end":2,"total":2,"matched":1,"rows":[{"number":2,"cells":["other","2"],"hit":false},{"number":3,"cells":["match","1"],"hit":true}]})));
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("txd-evidence-hit-0").is_none());
    assert!(rt.find("txd-evidence-hit-1").is_some());
    assert!(rt.find("txd-src-save-0").is_some());
    rt.update(|a, _| {
        a.locked = true;
        assert!(drop_stale(a));
        a.locked = false;
    });
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("txd-evidence-hit-1").is_none());
    assert!(rt.find("txd-src-list").is_none());
    rt.update(|a, _| {
        let to = a.detail.open.as_ref().unwrap().target(Value::Null);
        originals::read(a, &to);
        deliver(
            a,
            "ui.attachments.import_sources",
            json!({"encrypted":true,"sources":[
                {"name":"old.csv","saved":false}, {"name":"other.csv","saved":true}
            ]}),
        );
    });
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert_eq!(height(&rt), before);
    assert!(rt.find("txd-src-find-0").is_none());
    rt.click("txd-src-toggle");
    rt.frame(1. / 60.);
    assert!(rt.find("txd-src-find-0").is_some());
    assert!(rt.find("txd-src-1").is_some());
    rt.update(|a, _| {
        let serial = a.detail.open.as_ref().unwrap().serial;
        originals::request(
            a,
            serial,
            "ui.attachments.restore_original",
            &json!({"batch":"b","sha256":"old"}),
            json!({"path":"old.csv"}),
        );
    });
    rt.click("txd-src-toggle");
    rt.frame(1. / 60.);
    assert!(rt.find("txd-src-list").is_none());
    rt.update(|a, _| {
        deliver(a, "ui.attachments.restore_original", json!({}));
        assert_eq!(a.sent.last().unwrap().0, "ui.attachments.import_sources");
        deliver(
            a,
            "ui.attachments.import_sources",
            json!({"encrypted":true,"sources":[
                {"name":"old.csv","sha256":"old","saved":true}, {"name":"other.csv","saved":true}
            ]}),
        );
    });
    rt.frame(1. / 60.);
    assert!(rt.find("txd-src-list").is_none());
    assert_eq!(rt.state.sent.len(), 6);
    rt.click("txd-src-toggle");
    rt.frame(1. / 60.);
    assert!(rt.find("txd-src-save-0").is_some());
    assert!(rt.find("txd-src-find-0").is_none());
    rt.click("txd-src-toggle");
    for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
        let item = json!({"name":"old.csv","batch":"b","sha256":"old","saved":false});
        rt.update(|a, _| {
            let to = a.detail.open.as_ref().unwrap().target(Value::Null);
            originals::read(a, &to);
            deliver(
                a,
                "ui.attachments.import_sources",
                json!({"encrypted":true,"sources":[item]}),
            );
        });
        rt.settle_all();
        rt.frame(1. / 60.);
        rt.click("txd-src-toggle");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-src-find-0").is_some());
        rt.update(|a, _| {
            let serial = a.detail.open.as_ref().unwrap().serial;
            let before = a.sent.len();
            for path in ["old.csv", "second.csv"] {
                originals::request(
                    a,
                    serial,
                    "ui.attachments.restore_original",
                    &item,
                    json!({"path":path}),
                );
            }
            assert_eq!(a.sent.len(), before + 1);
            a.prefs.privacy = privacy;
            deliver(a, "ui.attachments.restore_original", json!({}));
            assert_eq!(a.sent.len(), before + 2);
            assert_eq!(a.sent.last().unwrap().0, "ui.attachments.import_sources");
            deliver(
                a,
                "ui.attachments.import_sources",
                json!({"encrypted":true,"sources":[
                    {"name":"old.csv","batch":"b","sha256":"old","saved":true},
                    {"name":"other.csv","batch":"b","sha256":"other","saved":true}
                ]}),
            );
        });
        rt.settle_all();
        rt.frame(1. / 60.);
        assert!(rt.find("txd-src-toggle").is_none());
        rt.update(|a, _| a.prefs.privacy = Privacy::Normal);
        rt.settle_all();
        rt.frame(1. / 60.);
        assert!(rt.find("txd-src-list").is_none());
        rt.click("txd-src-toggle");
        rt.frame(1. / 60.);
        assert!(rt.find("txd-src-save-0").is_some());
        assert!(rt.find("txd-src-find-0").is_none());
        rt.click("txd-src-toggle");
    }
    rt.update(|a, _| {
        let to = a.detail.open.as_ref().unwrap().target(Value::Null);
        originals::read(a, &to);
        deliver(
            a,
            "ui.attachments.import_sources",
            json!({"encrypted":true,"sources":[
                {"name":"same.csv","batch":"latest","sha256":"new","saved":true},
                {"name":"same.csv","batch":"prior","sha256":"old","saved":true}
            ]}),
        );
    });
    // Let the previous list finish collapsing before measuring the grid.
    rt.settle_all();
    rt.frame(1. / 60.);
    assert_eq!(height(&rt), before);
    rt.click("txd-src-toggle");
    rt.frame(1. / 60.);
    assert_eq!(rt.state.sent.last().unwrap().1["batch"], "latest");
    assert!(rt.find("txd-src-1").is_some());
    rt.click("txd-src-1");
    assert_eq!(rt.state.sent.last().unwrap().1["batch"], "prior");
}
