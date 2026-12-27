use super::*;
use crate::app::{Privacy, Reply, Route};
use crate::i18n::{self, Lang};
use crate::transactions;
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use serde_json::{Value, json};

pub(super) fn page(app: &mut App, rows: Value, more: bool) {
    app.txs
        .queue
        .push_back((Some(app.txs.list_key.clone()), more));
    transactions::on_reply(
        app,
        "txs.list",
        &Reply {
            kind: "ui.transactions.list".into(),
            data: json!({"txs":rows}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
}

#[test]
fn locally_indexed_events_use_the_utc_key_and_sort_fractions_after_whole_seconds() {
    let mut a = crate::app::tests::quiet_app();
    page(
        &mut a,
        json!([
            {"id":"a","account":"Vault","date":"2027-01-01 00:00","occurredAt":"2027-01-01T00:00:59Z"},
            {"id":"b","account":"Vault","date":"2027-01-01 00:00","occurredAt":"2027-01-01T00:00:01.000001Z"},
            {"id":"z","account":"Vault","date":"2026-12-31 23:00","occurredAt":"2026-12-31T23:00:01-01:00","timelineAt":"2027-01-01T00:00:01Z"}
        ]),
        false,
    );
    let index = Index::build(&a.txs.rows, &a.txs.filtered, Scale::Day);
    assert_eq!(index.columns.len(), 1);
    assert_eq!(index.columns[0].lanes[&0].rows, [2, 1, 0]);
}

#[test]
fn filtered_lanes_keep_real_legs_and_unknown_time_across_pages_and_replacements() {
    let mut a = crate::app::tests::quiet_app();
    page(
        &mut a,
        json!([
            {"id":"pending","account":"A -> B","date":"1970-01-01 00:00"},
            {"id":"paired","type":"Transfer","date":"2026-03-15 05:12","account":"A -> B -> C",
                "pair":{"type":"transfer","outWallet":"A -> B","inWallet":"C"}},
            {"id":"same","date":"2026-03-15 05:10","pair":{"outWallet":"C","inWallet":"C"}},
            {"id":"missing","date":"2025-02-29","account":"C"}
        ]),
        false,
    );
    let ui = &a.txs;
    let index = ui.timeline.index(ui);
    assert_eq!(index.wallets, ["A -> B", "C"]);
    assert_eq!(index.columns.len(), 2);
    assert_eq!(index.columns[0].lanes[&0].rows, [1]);
    assert_eq!(index.columns[0].lanes[&1].rows, [2, 1]);
    assert_eq!(index.columns[1].slot, Slot::Unknown);
    assert_eq!(index.columns[1].lanes[&0].rows, [0]);
    assert_eq!(index.columns[1].lanes[&1].rows, [3]);
    page(
        &mut a,
        json!([
            {"id":"paired","account":"duplicate"},
            {"id":"late","date":"2016-01-01 09:00","account":"C","queueStatus":"review"}
        ]),
        true,
    );
    let ui = &mut a.txs;
    let i = ui.timeline.index(ui);
    assert_eq!(i.columns.len(), 3);
    assert!(
        i.columns[1]
            .slot
            .follows_gap(i.columns[0].slot, Scale::Month)
    );
    assert!(i.columns[0].lanes[&1].review);
    assert_eq!(i.wallets.len(), 2);
    ui.filters.txids = vec!["late".into()];
    ui.refilter(false);
    assert_eq!(ui.timeline.index(ui).wallets, ["C"]);
    page(
        &mut a,
        json!([{"id":"late","date":"2025-03-01","account":"Renamed"}]),
        false,
    );
    assert_eq!(a.txs.timeline.index(&a.txs).wallets, ["Renamed"]);
}

pub(super) fn scene(width: f32, lang: Lang) -> Runtime<App> {
    let size = (width, 850.);
    let mut spec = AppSpec::new("timeline", size, crate::app::tests::quiet_app, |a, cx| {
        i18n::set_lang(a.prefs.lang);
        let mut layer = vec![];
        let body = transactions::view(a, cx, &a.tk(), &mut layer);
        let main = col()
            .key("app-main")
            .w_full()
            .h_full()
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(body);
        rune_kit::root(main, layer)
    });
    spec.poll = Some(|a, _, tx| a.txs.timeline.fold.poll(tx, a.shell.marks.reduced_motion()));
    let mut rt = rune::App::new(spec).headless_runtime(size, Env::new(true, 1.));
    rt.update(|a, _| {
        a.route = Route("/transactions".into());
        a.prefs.lang = lang;
        a.prefs.privacy = Privacy::Normal;
        a.prefs.ai_features = false;
        a.sent.clear();
        a.txs.timeline.open = true;
        let rows: Vec<_> = (0..200)
            .rev()
            .map(|i| {
                json!({
                    "id":format!("private-id-{i}"),"account":"private-wallet",
                    "counter":"private-counter","date":"2016-12-24 13:15",
                    "paymentMethod":"Lightning","asset":"BTC","amountSat":1990000,
                    "queueStatus":"review"
                })
            })
            .collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    rt
}

pub(super) fn settle(rt: &mut Runtime<App>) {
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
}

pub(super) fn press(rt: &mut Runtime<App>, key: &str) {
    assert!(
        rt.accessibility_action(key, rune::rune_a11y::Action::Focus, None),
        "{key} {:?}",
        rt.elements()
            .iter()
            .filter_map(|e| e.key.as_ref())
            .collect::<Vec<_>>()
    );
    settle(rt);
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Default::default(),
    });
    settle(rt);
}

/// Slides the navigator's window to one end of the history.
fn to_edge(rt: &mut Runtime<App>, key: Key) {
    let window = "brush-window-history";
    assert!(rt.accessibility_action(window, rune::rune_a11y::Action::Focus, None));
    settle(rt);
    rt.key(KeyEvent {
        key,
        mods: Default::default(),
    });
    settle(rt);
}

fn opacity(rt: &Runtime<App>, key: &str) -> f32 {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .opacity
}

#[test]
fn tracing_a_movement_lights_its_two_wallets_and_pins_without_a_detail_read() {
    let mut rt = scene(1150., Lang::De);
    rt.update(|a, _| {
        page(
            a,
            json!([
                {"id":"left","type":"Transfer","date":"2025-01-03 08:15",
                    "pair":{"type":"transfer","outWallet":"A","inWallet":"B"}},
                {"id":"right","type":"Swap","date":"2025-02-04 13:15",
                    "pair":{"type":"swap","outWallet":"B","inWallet":"C"}},
                {"id":"gap","account":"C","date":"2025-01-05 13:15",
                    "queueStatus":"review","quarantineReason":"missing_cost_basis"},
            ]),
            false,
        )
    });
    settle(&mut rt);
    let point = rt.find("history-cell-1-0").unwrap();
    assert!((0.3..0.8).contains(&opacity(&rt, "history-path-0-0")));
    rt.pointer_move(point.0, point.1);
    rt.frame(0.2);
    rt.frame(0.2);
    assert_eq!(rt.find("history-cell-1-0"), Some(point));
    for key in [
        "history-wallet-0-0",
        "history-wallet-1-0",
        "history-path-0-0",
        "history-cell-2-0",
    ] {
        assert!(opacity(&rt, key) > 0.99, "{key}");
    }
    assert!(opacity(&rt, "history-wallet-1-1") < 0.01);
    assert!(opacity(&rt, "history-path-1-1") < 0.8);
    assert!(rt.find("history-selection").is_none());
    rt.pointer_move(0., 0.);
    assert!(rt.accessibility_action("history-cell-2-1", rune::rune_a11y::Action::Focus, None));
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(opacity(&rt, "history-path-1-1") > 0.99);
    assert!(opacity(&rt, "history-wallet-0-0") < 0.01);
    press(&mut rt, "history-cell-2-1");
    assert!(rt.find("history-selection").is_some());
    assert!(rt.accessibility_action("history-show-0", rune::rune_a11y::Action::Focus, None));
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(opacity(&rt, "history-path-1-1") > 0.99);
    assert!(opacity(&rt, "history-wallet-1-1") > 0.99);
    press(&mut rt, "history-cell-2-1");
    assert!(rt.state.txs.timeline.selected.is_none());
    assert!(rt.find("history-selection").is_none());
    assert!(rt.state.sent.is_empty());
    assert!(rt.state.pending.is_empty());
}

#[test]
fn several_moves_out_of_one_cell_each_keep_their_arrow() {
    let mut rt = scene(1150., Lang::De);
    let to = |id: &str, day: &str, wallet: &str| {
        json!({"id":id,"type":"Transfer","date":format!("2025-01-{day} 08:15"),
            "pair":{"type":"transfer","outWallet":"A","inWallet":wallet}})
    };
    let paths = |rt: &Runtime<App>| {
        let keys = rt.elements().into_iter().filter_map(|e| e.key);
        keys.filter(|k| k.starts_with("history-path-0-")).count()
    };
    for (rows, arrows) in [
        (json!([to("one", "03", "B"), to("two", "04", "C")]), 2),
        // The arrow to B already stands for both.
        (json!([to("one", "03", "B"), to("two", "04", "B")]), 1),
        // The cell shows a payment, so it cannot stand for the move.
        (
            json!([{"id":"paid","account":"A","type":"Spend","amountSat":-5,"date":"2025-01-02 08:15"},
                to("two", "04", "C")]),
            1,
        ),
    ] {
        rt.update(|a, _| page(a, rows, false));
        settle(&mut rt);
        assert_eq!(paths(&rt), arrows);
        assert!(rt.find("history-path-2-0").is_none());
    }
    // Each end names the amount of its own move, not of the one A shows.
    let move_of = |id: &str, day: &str, wallet: &str, sats: i64| {
        json!({"id":id,"type":"Transfer","asset":"BTC","date":format!("2025-01-{day} 08:15"),
            "pair":{"type":"transfer","outWallet":"A","inWallet":wallet,"outAsset":"BTC","inAsset":"BTC",
                "outAmountSat":sats,"inAmountSat":sats}})
    };
    let rows = json!([
        move_of("one", "03", "B", 1_000_000),
        move_of("two", "04", "C", 2_000_000)
    ]);
    rt.update(|a, _| page(a, rows, false));
    settle(&mut rt);
    for (wallet, amount) in [("B", "0,01"), ("C", "0,02")] {
        let way = format!("A {amount} BTC → {wallet} {amount} BTC");
        let named = rt.elements().into_iter().any(|e| {
            let said = [e.label, e.help].into_iter().flatten();
            said.into_iter().any(|s| s.contains(&way))
        });
        assert!(named, "{way}");
    }
}

#[test]
fn traces_do_not_join_a_hidden_transfer_or_a_suggested_pair() {
    let mut rt = scene(1150., Lang::En);
    rt.update(|a, _| {
        page(
            a,
            json!([
                {"id":"earlier","account":"B","date":"2025-01-02 08:12","amountSat":100},
                {"id":"hidden","type":"Transfer","date":"2025-01-03 08:15",
                    "pair":{"type":"transfer","outWallet":"A","inWallet":"B"}},
                {"id":"candidate","type":"Transfer","date":"2025-02-04 13:15",
                    "pair":{"type":"candidate","outWallet":"A","inWallet":"B"}},
            ]),
            false,
        )
    });
    settle(&mut rt);
    for c in 0..=1 {
        press(&mut rt, &format!("history-cell-0-{c}"));
        assert!(rt.find(&format!("history-path-0-{c}")).is_none());
        assert!(opacity(&rt, &format!("history-wallet-1-{c}")) < 0.01);
    }
}

#[test]
fn keyboard_drilldown_is_bounded_and_reveals_the_selected_virtual_row_without_a_detail_read() {
    let mut rt = scene(1150., Lang::En);
    assert!(rt.find("history-time-next").is_none());
    press(&mut rt, "history-day");
    assert!(rt.state.txs.timeline.scale == Scale::Day);
    press(&mut rt, "history-cell-0-0");
    assert!(rt.find("history-show-0").is_some());
    assert!(rt.find("history-show-150").is_none());
    assert!(rt.find("history-events-next").is_none());
    assert!(rt.find("history-show-4").is_some());
    let id = rt.state.txs.rows
        [rt.state.txs.timeline.index(&rt.state.txs).columns[0].lanes[&0].rows[4]]
        .id
        .clone();
    press(&mut rt, "history-show-4");
    assert!(rt.state.txs.expanded);
    assert!(rt.state.txs.highlighted.contains(&id));
    assert!(rt.find(&format!("txs-rowmenu-{id}")).is_some());
    assert!(rt.state.pending.is_empty());
    assert!(rt.state.sent.is_empty());
    assert_eq!(rt.state.route.0, "/transactions");
    press(&mut rt, "txs-expand");
    assert!(rt.find("history-show-4").is_some());
}

#[test]
fn long_wallet_labels_distinguish_the_middle_and_leave_room_for_dates() {
    let mut rt = scene(420., Lang::De);
    let prefix = "Gemeinsame Rücklagen Familie Österreich ";
    let suffix = " · 2026 / langfristige Aufbewahrung";
    let names = ["Graz", "Wien"].map(|city| format!("{prefix}{city}{suffix}"));
    let id = format!("🔒 e\u{301} → {}007", "X".repeat(300));
    rt.update(|a, _| {
        let rows: Vec<_> = names
            .iter()
            .chain([&id])
            .enumerate()
            .map(|(i, name)| {
                json!({
                    "id":format!("tx-{i}"), "date":"2025-01-15 12:00", "account":name,
                    "amountSat":11122,"asset":"BTC"
                })
            })
            .collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let els = rt.elements();
    for (i, city) in ["Graz", "Wien"].iter().enumerate() {
        let label = els
            .iter()
            .find(|e| e.text.as_deref().is_some_and(|s| s.starts_with(city)))
            .unwrap();
        let [x, _, w, _] = rt.presented(&format!("history-lane-{i}")).unwrap().0;
        assert!(label.rect[0] + label.rect[2] <= x + w + 1.);
        assert!(els.iter().any(|e| e.help.as_ref() == Some(&names[i])));
    }
    press(&mut rt, "history-cell-2-0");
    assert_eq!(rt.state.txs.timeline.selected.as_ref().unwrap().1, id);
    let [x, _, w, h] = rt.presented("history-selected-wallet").unwrap().0;
    let [date, _, date_w, _] = rt.presented("history-selected-date").unwrap().0;
    assert!(
        x + w <= date && date + date_w <= 420.5 && h <= 46.,
        "{x} {w} {date} {date_w} {h}"
    );
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    let mut shown = rt.accessibility_json().to_string();
    for e in rt.elements() {
        for value in [e.key, e.text, e.label, e.help].into_iter().flatten() {
            shown.push_str(&value);
        }
    }
    for private in ["Graz", "Wien", "Gemeinsame", "XXXXX"] {
        assert!(!shown.contains(private));
    }
}

#[test]
fn narrow_scene_has_named_controls_and_no_private_text_or_tooltips_after_masking() {
    let mut rt = scene(420., Lang::De);
    press(&mut rt, "history-cell-0-0");
    let tree = rt.accessibility_json();
    let els = rt.elements();
    let findings = crate::checks::a11y_findings(&rt, &els);
    assert!(findings.is_empty(), "{findings:?}");
    assert!(tree.to_string().contains("private-counter"));
    let show = els
        .iter()
        .find(|e| e.key.as_deref() == Some("history-show-0"))
        .unwrap();
    assert!(show.rect[0] >= 0. && show.rect[0] + show.rect[2] <= 420.5);
    for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
        rt.update(|a, _| a.prefs.privacy = privacy);
        settle(&mut rt);
        let mut shown = rt.accessibility_json().to_string();
        for e in rt.elements() {
            for s in [e.key, e.label, e.text, e.help].into_iter().flatten() {
                shown.push_str(&s);
            }
        }
        for secret in ["private-", "2016", "13:15", "1990000", "Lightning"] {
            assert!(!shown.contains(secret), "{privacy:?} reveals {secret}");
        }
        assert_eq!(
            rt.find("history-cell-0-0").is_some(),
            privacy == Privacy::HideAmounts
        );
    }
    assert!(i18n::missing().is_empty(), "{:?}", i18n::missing());
}

#[test]
fn older_pages_and_scale_changes_follow_the_selected_date_and_failed_reloads_hide_old_rows() {
    let mut rt = scene(520., Lang::En);
    rt.update(|a, _| {
        let rows: Vec<_> = (2011..=2026).map(|year| json!({
            "id":format!("tx-{year}"), "date":format!("{year}-05-04 10:45"),"account":"Savings"
        })).collect();
        page(a, json!(rows), false);
        a.txs.has_more = true;
        a.txs.next_cursor = Some("old-cursor".into());
    });
    settle(&mut rt);
    assert!(rt.find("history-more").is_none());
    assert!(rt.find("history-cell-0-15").is_some());
    assert!(rt.accessibility_action("history-plot", rune::rune_a11y::Action::Focus, None));
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::Left,
        mods: Default::default(),
    });
    settle(&mut rt);
    assert!(rt.find("history-cell-0-15").is_none());
    let key = rt
        .elements()
        .iter()
        .filter_map(|e| e.key.clone())
        .find(|k| k.starts_with("history-cell-"))
        .unwrap();
    press(&mut rt, &key);
    let anchor = rt.state.txs.timeline.selected.clone().unwrap().0;
    press(&mut rt, "history-year");
    assert_eq!(
        rt.state.txs.timeline.start,
        Some(anchor.at_scale(Scale::Year))
    );
    assert!(rt.find(&key).is_some());
    assert!(rt.state.sent.is_empty());
    rt.update(|a, _| {
        a.txs.queue.push_back((Some(a.txs.list_key.clone()), false));
        transactions::on_reply(
            a,
            "txs.list",
            &Reply {
                kind: "ui.transactions.list".into(),
                data: Value::Null,
                error: Some("read failed".into()),
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
    });
    settle(&mut rt);
    assert!(rt.find("history-retry").is_some());
    assert!(rt.find(&key).is_none());
    assert!(rt.state.txs.next_cursor.is_none());
    rt.update(|a, _| {
        a.txs.timeline.open = false;
        a.txs.list_key = "failed-filter".into();
        a.clock += 30.;
    });
    settle(&mut rt);
    assert!(!rt.state.txs.rows.is_empty());
    assert!(rt.find("txs-scroll").is_none());
    press(&mut rt, "txs-list-retry");
    assert!(rt.state.txs.list_key.is_empty());
    rt.update(|a, _| {
        page(
            a,
            json!([{"id":"fresh","account":"Vault","date":"2026-03-16"}]),
            false,
        )
    });
    settle(&mut rt);
    assert!(rt.find("txs-list-retry").is_none());
    assert_eq!(rt.state.txs.rows[0].id, "fresh");
}

#[test]
fn principal_and_accessible_cell_use_the_same_localized_decimal() {
    for (lang, expected) in [(Lang::En, "0.5 BTC"), (Lang::De, "0,5 BTC")] {
        let mut rt = scene(860., lang);
        rt.update(|a,_| page(a,json!([{"id":"half","account":"Vault","date":"2026-02-01 09:00","asset":"BTC","amountSat":50000000}]),false));
        settle(&mut rt);
        assert_eq!(board::amount(&rt.state.txs.rows[0], None), expected);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.label.as_deref().is_some_and(|s| s.contains(expected)))
        );
    }
}

#[test]
fn amounts_keep_leg_units_separate_and_do_not_show_the_pair_fee_as_principal() {
    let move_row = Row::parse(
        &json!({"id":"paired","type":"Transfer","asset":"BTC","amountSat":-22,
      "pair":{"type":"transfer","outWallet":"Savings","inWallet":"Vault","outAmountSat":1000022,
              "outAsset":"BTC","inAmountSat":1000000,"inAsset":"BTC"}}),
    );
    assert_eq!(board::amount(&move_row, Some("Savings")), "0.01000022 BTC");
    assert_eq!(board::amount(&move_row, Some("Vault")), "0.01 BTC");
    let swap = Row::parse(
        &json!({"type":"Swap","asset":"USDT","amountSat":-210000000000_i64,
      "pair":{"type":"swap","outWallet":"Exchange","inWallet":"Exchange","outAmountSat":210000000000_i64,
              "outAsset":"USDT","inAmountSat":5000000,"inAsset":"BTC"}}),
    );
    assert_eq!(
        board::amount(&swap, Some("Exchange")),
        "2100 USDT → 0.05 BTC"
    );
    let fee = Row::parse(&json!({"type":"Fee","amountSat":-0.001,"asset":"BNB"}));
    assert_eq!(board::amount(&fee, None), "0.00000000001 BNB");
}

#[test]
fn zoom_stays_beside_the_scale_and_only_reveals_in_that_group() {
    for (width, lang) in [(540., Lang::De), (1350., Lang::En)] {
        let mut rt = scene(width, lang);
        let day = rt.find("history-day").unwrap();
        let month = rt.find("history-month").unwrap();
        let year = rt.find("history-year").unwrap();
        let fit = rt.find("history-fit").unwrap();
        assert!(day.0 < month.0 && month.0 < year.0 && year.0 < fit.0);
        assert!(fit.0 - year.0 < 60. && (fit.1 - year.1).abs() <= 1.);
        let cell = rt.find("history-cell-0-0").unwrap();
        rt.pointer_move(cell.0, cell.1);
        rt.frame(0.2);
        rt.frame(0.2);
        assert!(opacity(&rt, "history-zoom") < 0.01);
        rt.pointer_move(month.0, month.1);
        rt.frame(0.2);
        rt.frame(0.2);
        assert!(opacity(&rt, "history-zoom") > 0.99);
        assert_eq!(rt.find("history-fit"), Some(fit));
        rt.pointer_leave();
        rt.update(|_, tx| tx.focus("history-day", true));
        rt.frame(0.2);
        rt.frame(0.2);
        assert!(opacity(&rt, "history-zoom") > 0.99);
    }
}

#[test]
fn timeline_has_one_toolbar_and_shares_the_period_with_the_table() {
    let mut rt = scene(870., Lang::De);
    rt.update(|a, _| {
        a.txs.dash = Some(transactions::Dash {
            years: vec![transactions::model::BookYear {
                year: 2016,
                count: 200,
                ..Default::default()
            }],
            ..Default::default()
        });
    });
    settle(&mut rt);
    assert!(rt.find("history-toolbar").is_some());
    for key in ["history-toggle", "txs-export"] {
        assert!(rt.find(key).is_some());
    }
    for key in ["transactions-period-nav", "txs-year-trigger"] {
        assert!(rt.find(key).is_none());
    }
    press(&mut rt, "txs-filters");
    press(&mut rt, "txs-menu-sub-period");
    press(&mut rt, "txs-menu-period-4");
    assert_eq!(rt.state.txs.period, transactions::model::Period::Year(2016));
    assert!(rt.state.txs.popup.is_none());
    assert!(rt.state.route.0.contains("period=2016"));
    press(&mut rt, "history-toggle");
    assert!(rt.find("history-toolbar").is_none());
    assert!(rt.find("txs-export").is_some());
    assert!(rt.find("txs-year-trigger").is_some());
    press(&mut rt, "history-toggle");
    assert!(rt.find("history-toolbar").is_some());
    assert_eq!(rt.state.txs.period, transactions::model::Period::Year(2016));
    rt.update(|a, _| a.txs.expanded = true);
    settle(&mut rt);
    assert!(rt.find("history-toggle").is_none());
    assert!(rt.find("txs-export").is_none());
    assert!(rt.find("transactions-period-nav").is_some());
    assert!(rt.find("history-toolbar").is_none());
}

#[test]
fn navigator_sits_below_wallets_and_dragging_it_scrolls_forward_in_time() {
    let mut rt = scene(780., Lang::De);
    rt.update(|a, _| {
        let rows: Vec<_> = (2011..=2026).map(|year| json!({
            "id":format!("tx-{year}"), "date":format!("{year}-05-04 10:45"),"account":"Savings"
        })).collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let [_, grid_y, _, grid_h] = rt.presented("history-grid").unwrap().0;
    let [_, nav_y, _, _] = rt.presented("history-overview").unwrap().0;
    assert!(nav_y >= grid_y + grid_h);
    // A press on the dimmed history brings the window there and can slide on.
    let [x, y, _, h] = rt.presented("brush-track-history").unwrap().0;
    let (x, y) = (x + 4., y + h / 2.);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.find("history-cell-0-0").is_some());
    rt.frame(1.);
    rt.pointer_move(x + 30., y);
    settle(&mut rt);
    rt.pointer_down(x + 30., y);
    rt.pointer_move(x + 200., y);
    settle(&mut rt);
    rt.pointer_up(x + 200., y);
    settle(&mut rt);
    assert!(rt.find("history-cell-0-0").is_none());
    let h = &rt.state.txs.timeline;
    assert!(!h.brush.active());
    assert_eq!(h.fraction, 0.);
    assert!(h.selected.is_none());
    assert!(rt.state.sent.is_empty());
}

fn drag(rt: &mut Runtime<App>, key: &str, dx: f32) {
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + dx / 2., y);
    settle(rt);
    rt.pointer_move(x + dx, y);
    settle(rt);
    rt.pointer_up(x + dx, y);
    settle(rt);
}

#[test]
fn limiters_choose_the_visible_range_and_change_the_period_past_its_limits() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| {
        let rows: Vec<_> = (2019..=2026)
            .flat_map(|year| (1..=12).map(move |month| (year, month)))
            .map(|(year, month)| {
                json!({"id":format!("{year}-{month}"),"account":"Savings","asset":"BTC","amountSat":100,
                "date":format!("{year}-{month:02}-04 10:45")})
            })
            .collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let visible = |rt: &Runtime<App>| rt.state.txs.timeline.visible.get();
    let first = |rt: &Runtime<App>| {
        let h = &rt.state.txs.timeline;
        h.index(&rt.state.txs).columns[h.position(h.index(&rt.state.txs), h.visible.get()) as usize]
            .slot
    };
    let before = visible(&rt);
    let home = rt.presented("history-overview").unwrap().0;
    // Eight equal years of twelve months share the track.
    let month = rt.presented("brush-track-history").unwrap().0[2] / 96.;
    drag(&mut rt, "brush-traveller-history-start", 3. * month);
    assert_eq!(visible(&rt), before - 3);
    assert_eq!(rt.presented("history-overview").unwrap().0, home);
    let h = &rt.state.txs.timeline;
    assert_eq!(
        h.position(h.index(&rt.state.txs), before - 3) as usize,
        96 - (before - 3)
    );
    // Double-click returns to the usual size at the latest dates.
    let (x, y) = rt.find("brush-window-history").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!((rt.state.txs.timeline.zoom, visible(&rt)), (0., before));
    // Pressing a limiter without moving it changes nothing.
    drag(&mut rt, "brush-traveller-history-start", 0.);
    assert_eq!(visible(&rt), before);
    // More months than fit become years, starting where the hand let go.
    drag(&mut rt, "brush-traveller-history-start", -48. * month);
    assert!(rt.state.txs.timeline.scale == Scale::Year);
    assert_eq!(first(&rt).label(Scale::Year), "2022");
    // The keyboard reaches shorter periods the same way.
    rt.update(|a, _| {
        a.txs.timeline.rescale(Scale::Month, None, MAX_ZOOM);
    });
    settle(&mut rt);
    for _ in 0..MAX_COLUMNS_IN_TEST {
        if rt.state.txs.timeline.scale == Scale::Day {
            break;
        }
        let limiter = "brush-traveller-history-start";
        assert!(rt.accessibility_action(limiter, rune::rune_a11y::Action::Focus, None));
        settle(&mut rt);
        rt.key(KeyEvent {
            key: Key::Right,
            mods: Default::default(),
        });
        settle(&mut rt);
    }
    assert!(rt.state.txs.timeline.scale == Scale::Day);
    assert!(rt.find("brush-window-history").is_some());
}

const MAX_COLUMNS_IN_TEST: usize = 12;

#[test]
fn dragging_moves_the_window_wheel_keeps_the_target_and_click_pins() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        let rows: Vec<_> = (2011..=2026).map(|year| json!({
            "id":format!("tx-{year}"), "date":format!("{year}-05-04 10:45"),"account":"Savings"
        })).collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let (x, y) = rt.find("history-cell-0-13").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 195., y);
    settle(&mut rt);
    rt.pointer_up(x + 195., y);
    settle(&mut rt);
    assert!(rt.find("history-cell-0-15").is_none());
    assert!(rt.find("history-selection").is_none());
    let (x, y) = rt.find("history-cell-0-13").unwrap();
    rt.wheel_event(rune::WheelEvent::new(0., 60.).at(x, y));
    settle(&mut rt);
    assert_eq!(rt.state.txs.timeline.zoom, ZOOM_STEP);
    let (x, y) = rt.find("history-cell-0-13").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.find("history-selection").is_some());
    assert!(rt.state.sent.is_empty());
}

#[test]
fn trackpad_pan_and_pinch_keep_the_target_and_vertical_swipes_do_not_zoom() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        let rows: Vec<_> = (2011..=2026).map(|year| json!({
            "id":format!("tx-{year}"), "date":format!("{year}-05-04 10:45"),"account":"Savings"
        })).collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let key = "history-cell-0-13";
    press(&mut rt, key);
    let (x, y) = rt.find(key).unwrap();
    rt.wheel_event(
        rune::WheelEvent::new(0., -40.)
            .precise(true)
            .at(x, y)
            .phase(rune::GesturePhase::Began),
    );
    rt.wheel_event(
        rune::WheelEvent::new(0., 0.)
            .precise(true)
            .at(x, y)
            .phase(rune::GesturePhase::Ended),
    );
    settle(&mut rt);
    assert_eq!(rt.state.txs.timeline.zoom, 0.);
    rt.wheel_event(
        rune::WheelEvent::new(30., 2.)
            .precise(true)
            .at(x, y)
            .phase(rune::GesturePhase::Began),
    );
    rt.wheel_event(
        rune::WheelEvent::new(0., 0.)
            .precise(true)
            .at(x, y)
            .phase(rune::GesturePhase::Ended),
    );
    settle(&mut rt);
    let (after, y) = rt.find(key).unwrap();
    assert!((after - x - 30.).abs() < 1., "{x} -> {after}");
    assert!(rt.find("history-selection").is_some());
    rt.magnify_event(rune::MagnifyEvent::new(0.35).at(after, y));
    settle(&mut rt);
    assert!(rt.state.txs.timeline.zoom > ZOOM_STEP);
    let [left, _, width, _] = rt.presented(key).unwrap().0;
    assert!(
        left <= after && after <= left + width,
        "{left} {after} {width}"
    );
    assert!(rt.find("history-selection").is_some());
    assert!(rt.state.sent.is_empty());
}

#[test]
fn focused_plot_zooms_and_resets_even_when_all_dates_fit() {
    let mut rt = scene(870., Lang::De);
    let (x, y) = rt.find("history-cell-0-0").unwrap();
    for level in [1., 0.] {
        rt.smart_magnify(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.txs.timeline.zoom, level);
    }
    rt.update(|_, tx| tx.focus("history-plot", true));
    settle(&mut rt);
    for (key, zoom) in [("+", ZOOM_STEP), ("0", 0.), ("-", -ZOOM_STEP)] {
        rt.key(KeyEvent {
            key: Key::Text(key.into()),
            mods: Default::default(),
        });
        settle(&mut rt);
        assert_eq!(rt.state.txs.timeline.zoom, zoom);
    }
}

#[test]
fn pinch_changes_density_even_at_one_period_and_keeps_the_selection() {
    let mut rt = scene(870., Lang::De);
    press(&mut rt, "history-cell-0-0");
    let selection = rt.state.txs.timeline.selected.clone();
    let height = |rt: &Runtime<App>, key: &str| rt.presented(key).unwrap().0[3];
    let card = height(&rt, "history-cell-0-0");
    let board = height(&rt, "history-grid");
    let (x, y) = rt.find("history-cell-0-0").unwrap();
    rt.magnify_event(rune::MagnifyEvent::new(0.08).at(x, y));
    settle(&mut rt);
    assert!((0.01..ZOOM_STEP).contains(&rt.state.txs.timeline.zoom));
    rt.magnify_event(rune::MagnifyEvent::new(-0.75).at(x, y));
    settle(&mut rt);
    assert_eq!(rt.state.txs.timeline.zoom, MIN_ZOOM);
    assert!(height(&rt, "history-cell-0-0") < card);
    // Whatever sits below the board stays under the hand.
    assert_eq!(height(&rt, "history-grid"), board);
    assert_eq!(rt.state.txs.timeline.selected, selection);
    assert!(rt.find("history-selection").is_some());
    assert!(rt.state.sent.is_empty());
}

#[test]
fn keyboard_zoom_and_review_visit_individual_events_without_loading_a_detail() {
    let mut rt = scene(1150., Lang::En);
    press(&mut rt, "history-zoom-in");
    assert_eq!(rt.state.txs.timeline.zoom, ZOOM_STEP);
    press(&mut rt, "history-fit");
    assert_eq!(rt.state.txs.timeline.zoom, MIN_ZOOM);
    press(&mut rt, "history-review-next");
    assert!(rt.find("history-classify-0").is_some());
    press(&mut rt, "history-review-next");
    assert_eq!(rt.state.txs.timeline.event_pos, 1);
    assert!(rt.find("history-classify-1").is_some());
    assert!(rt.state.sent.is_empty());
    assert!(rt.state.pending.is_empty());
}

#[test]
fn unknown_source_opens_the_local_event_and_pairs_visit_only_one_review_destination() {
    let mut rt = scene(1150., Lang::En);
    rt.update(|a,_| page(a,json!([
        {"id":"unknown","account":"Vault","amountSat":10000,"asset":"BTC","date":"2025-01-03 08:15"},
        {"id":"move","type":"Transfer","date":"2025-01-06 13:15","queueStatus":"review",
         "pair":{"type":"transfer","outWallet":"Vault","inWallet":"Watch",
             "outAmountSat":9000,"outAsset":"BTC","inAmountSat":8900,"inAsset":"BTC"}}
    ]),false));
    settle(&mut rt);
    press(&mut rt, "history-day");
    rt.frame(0.2);
    assert!(opacity(&rt, "history-path-0-0") < 0.01);
    let source = rt.find("history-end-0-0").unwrap();
    rt.pointer_move(source.0, source.1);
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(opacity(&rt, "history-path-0-0") > 0.99);
    rt.pointer_move(0., 0.);
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(opacity(&rt, "history-path-0-0") < 0.01);
    press(&mut rt, "history-end-0-0");
    rt.frame(0.2);
    assert!(opacity(&rt, "history-path-0-0") > 0.99);
    assert!(rt.find("history-classify-0").is_some());
    press(&mut rt, "history-review-next");
    let sel = rt.state.txs.timeline.selected.clone().unwrap();
    assert_eq!(sel.1, "Vault");
    press(&mut rt, "history-review-next");
    assert_eq!(rt.state.txs.timeline.selected.as_ref(), Some(&sel));
    assert!(rt.state.sent.is_empty());
    assert!(rt.state.pending.is_empty());
}

#[test]
fn explicit_history_gaps_jump_to_the_affected_event_and_keep_the_target_open() {
    let mut rt = scene(870., Lang::De);
    rt.update(|a, _| {
        let mut rows: Vec<_> = (0..1000).map(|i|json!({
            "id":format!("tiny-{i}"), "account":"Phoenix", "paymentMethod":"Lightning",
            "conf":1,"date":"2011-01-03 14:31","amountSat":2100,"asset":"BTC"
        })).collect();
        rows.extend((2012..=2026).map(|year| json!({
            "id":format!("tx-{year}"), "account":"Vault","conf":1,"date":format!("{year}-05-04 10:45"),
        })));
        rows.extend([
            json!({"id":"gap","account":"Phoenix","queueStatus":"review","date":"2011-01-04 11:10","amountSat":10000,
                   "quarantineReason":"ownership_transfer_source_missing","asset":"BTC"}),
            json!({"id":"gap-pair","type":"Transfer","date":"2019-10-12 08:04","queueStatus":"review",
                "quarantineReason":"insufficient_lots","pair":{"type":"transfer","outWallet":"Vault","inWallet":"Phoenix"}}),
            json!({"id":"missing-ref","account":"Vault","date":"1970-01-01 00:00","queueStatus":"review",
                "quarantineReason":"ownership_transfer_destination_missing_ref"}),
        ]);
        page(a, json!(rows), false);
        a.txs.has_more=true;
    });
    settle(&mut rt);
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!(index.gaps, 3);
    assert_eq!(index.counts(0..index.columns.len()), (1018, 3));
    assert_eq!(index.gap_targets.len(), 3);
    assert!(rt.find("history-review-next").is_none());
    assert_eq!(index.gap_targets[0].2, 1000);
    assert_eq!(index.gap_targets[2].0, Slot::Unknown);
    assert!(rt.find("history-more").is_none());
    assert!(rt.find("history-overview").is_some());
    press(&mut rt, "history-gap-next");
    assert!(rt.find("history-recover-1000").is_some());
    assert_eq!(rt.state.txs.timeline.event_pos, 1000);
    press(&mut rt, "history-gap-next");
    assert_eq!(rt.state.txs.timeline.selected.as_ref().unwrap().1, "Vault");
    press(&mut rt, "history-gap-next");
    assert_eq!(
        rt.state.txs.timeline.selected.as_ref().unwrap().0,
        Slot::Unknown
    );
    assert!(rt.state.sent.is_empty());
    assert!(rt.state.pending.is_empty());
    press(&mut rt, "history-recover-0");
    assert_eq!(rt.state.wallets.add.form_for, "descriptor");
    assert!(!rt.state.wallets.add.form.sync_after);
    assert!(rt.find("add-connection-dialog").is_some());
    press(&mut rt, "add-close");
    assert!(rt.find("add-connection-dialog").is_none());
    press(&mut rt, "history-gap-next");
    assert!(rt.find("history-recover-1000").is_some());
    press(&mut rt, "history-recover-1000");
    assert!(crate::wallets::add::history_import(&rt.state));
    assert!(rt.find("add-connection-dialog").is_some());
    press(&mut rt, "add-close");
    assert!(rt.find("history-recover-1000").is_some());
    assert!(rt.find("add-connection-dialog").is_none());
    assert!(!rt.state.sent.iter().any(|(kind, _)| kind.contains("sync")
        || kind.contains("create")
        || kind.contains("apply")));
}

#[test]
fn gap_markers_do_not_infer_history_from_blank_dates_missing_prices_or_ambiguous_evidence() {
    let mut rt = scene(420., Lang::En);
    rt.update(|a, _| {
        page(a,json!([
            {"id":"old","account":"secret-wallet","date":"2010-01-01 13:15","queueStatus":"review","quarantineReason":"missing_spot_price"},
            {"id":"new","account":"secret-wallet","date":"2025-01-02 13:15","queueStatus":"review","quarantineReason":"custody_quantity_unresolved"},
            {"id":"later","account":"secret-wallet","date":"2025-02-02 13:15","queueStatus":"review","quarantineReason":"privacy_hop_unresolved"},
            {"id":"held","account":"secret-wallet","date":"2025-03-02 13:15","queueStatus":"review","quarantineReason":"missing_cost_basis","excluded":true},
            {"id":"unknown","account":"secret-wallet","date":"","amountSat":100},
        ]),false);
        a.txs.has_more=true;
    });
    settle(&mut rt);
    assert!(rt.find("history-gap-next").is_none());
    assert!(rt.find("history-review-next").is_some());
    rt.update(|a,_| page(a,json!([
        {"id":"gap","account":"secret-wallet","date":"2008-02-03 09:00","queueStatus":"review","quarantineReason":"missing_cost_basis"}
    ]),true));
    settle(&mut rt);
    press(&mut rt, "history-gap-next");
    assert!(rt.find("history-recover-0").is_some());
    let findings = crate::checks::a11y_findings(&rt, &rt.elements());
    assert!(findings.is_empty(), "{findings:?}");
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    assert!(rt.find("history-gap-next").is_none());
    assert!(rt.find("history-recover-0").is_none());
    let mut visible = rt.accessibility_json().to_string();
    for e in rt.elements() {
        for s in [e.key, e.label, e.text, e.help].into_iter().flatten() {
            visible.push_str(&s);
        }
    }
    for value in [
        "secret-wallet",
        "2008",
        "2010",
        "2025",
        "missing_cost_basis",
        "cost basis",
        "1 gap",
    ] {
        assert!(!visible.contains(value), "masked timeline leaked {value}");
    }
    rt.update(|a,_| {
        a.prefs.privacy=Privacy::Normal;
        page(a,json!([{"id":"gap","account":"secret-wallet","date":"2008-02-03 09:00","queueStatus":"completed"}]),false);
    });
    settle(&mut rt);
    assert!(rt.find("history-gap-next").is_none());
    assert!(rt.find("history-recover-0").is_none());
}

pub(super) fn begin_stream(a: &mut App) {
    a.txs.list_key = r#"{"limit":100}"#.into();
    a.txs.has_more = true;
    a.txs.next_cursor = Some("cursor".into());
}

fn deliver(a: &mut App, rows: Value, cursor: Option<&str>, error: Option<&str>) {
    transactions::on_reply(
        a,
        "txs.list",
        &Reply {
            kind: "ui.transactions.list".into(),
            data: json!({"txs":rows, "hasMore":cursor.is_some(), "nextCursor":cursor}),
            error: error.map(str::to_owned),
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
}

#[test]
fn scrolling_prefetches_once_preserves_the_calendar_and_stops_at_a_stuck_cursor() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        let rows: Vec<_> = (2011..=2026).rev().map(|year| json!({
            "id":format!("tx-{year}"), "date":format!("{year}-05-04 10:45"),"account":"Savings"
        })).collect();
        page(a, json!(rows), false);
        begin_stream(a);
    });
    settle(&mut rt);
    let (x, y) = rt.find("history-cell-0-13").unwrap();
    rt.wheel_event(rune::WheelEvent::new(30., 0.).at(x, y));
    settle(&mut rt);
    assert!((rt.find("history-cell-0-13").unwrap().0 - x - 30.).abs() < 1.);
    rt.update(|a, _| assert!(!prefetch(a)));
    assert!(rt.accessibility_action("history-plot", rune::rune_a11y::Action::Focus, None));
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::Home,
        mods: Default::default(),
    });
    settle(&mut rt);
    let (x, y) = rt.find("history-cell-0-1").unwrap();
    rt.wheel_event(rune::WheelEvent::new(-30., 0.).at(x, y));
    settle(&mut rt);
    let before = rt.find("history-cell-0-1").unwrap();
    rt.update(|a, _| {
        assert!(prefetch(a));
        assert!(!prefetch(a));
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].0, "ui.transactions.list");
        assert_eq!(a.sent[0].1, json!({"limit":500,"cursor":"cursor"}));
        deliver(
            a,
            json!([
                {"id":"tx-2011","account":"duplicate"},
                {"id":"older","date":"2010-03-14 08:55","account":"Savings"},
                {"id":"oldest","date":"2009-01-03 09:00","account":"Savings"}
            ]),
            Some("next"),
            None,
        );
        assert_eq!(a.txs.rows.len(), 18);
        assert!(!prefetch(a));
    });
    settle(&mut rt);
    assert!((rt.find("history-cell-0-3").unwrap().0 - before.0).abs() < 1.);
    to_edge(&mut rt, Key::Home);
    rt.update(|a, _| {
        assert!(prefetch(a));
        deliver(a, json!([]), Some("next"), None);
        assert!(!prefetch(a));
    });
    settle(&mut rt);
    press(&mut rt, "history-retry-more");
    rt.update(|a, _| {
        assert!(a.txs.loading_more);
        deliver(a, json!([]), None, Some("read failed"));
        assert!(!prefetch(a));
    });
    settle(&mut rt);
    press(&mut rt, "history-retry-more");
    rt.update(|a, _| {
        deliver(a, json!([]), None, None);
        assert!(!prefetch(a));
    });
    settle(&mut rt);
    assert!(rt.find("history-retry-more").is_none());
}

#[test]
fn ascending_history_grows_on_the_right_and_hidden_views_do_not_fetch() {
    use transactions::model::{Dir, SortKey};
    let mut rt = scene(870., Lang::En);
    rt.update(|a,_|{
        begin_stream(a);
        a.txs.filters.sort=Some((SortKey::Date,Dir::Asc));
        a.prefs.privacy=Privacy::HideAll;
        assert!(!prefetch(a));
        a.prefs.privacy=Privacy::Normal;
        a.txs.expanded=true;
        assert!(!prefetch(a));
        a.txs.expanded=false;
        a.locked=true;
        assert!(!prefetch(a));
        a.locked=false;
        assert!(prefetch(a));
        let rows:Vec<_>=(2017..=2026).map(|year|json!({
            "id":format!("tx-{year}"), "date":format!("{year}-05-04 10:45"),"account":"private-wallet"
        })).collect();
        deliver(a,json!(rows),Some("next"),None);
    });
    settle(&mut rt);
    assert!(rt.find("history-cell-0-0").is_some());
    rt.update(|a, _| assert!(!prefetch(a)));
    to_edge(&mut rt, Key::End);
    rt.update(|a, _| assert!(prefetch(a)));
}

#[test]
fn wallet_lanes_scroll_and_jump_to_offscreen_gaps() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        let mut rows:Vec<_>=(0..14).map(|i|json!({
            "id":format!("tx-{i}"), "date":"2025-01-01 10:45","account":format!("Wallet {i:02}")
        })).collect();
        rows[13]["queueStatus"] = json!("review");
        rows[13]["quarantineReason"] = json!("missing_cost_basis");
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let scroll = "history-wallet-scroll";
    let dates = rt.find("history-dates").unwrap();
    let (x, y) = rt.find(scroll).unwrap();
    rt.wheel_event(rune::WheelEvent::new(0., -90.).precise(true).at(x, y));
    settle(&mut rt);
    let offset = rt.scroll_offset_f64(scroll).unwrap().1;
    assert!(offset > 0.);
    assert_eq!(rt.find("history-dates").unwrap(), dates);
    assert_eq!(rt.state.txs.timeline.zoom, 0.);
    press(&mut rt, "history-gap-next");
    assert!(rt.scroll_offset_f64(scroll).unwrap().1 > offset);
    assert!(rt.find("history-recover-0").is_some());
}

#[test]
fn eight_wallets_share_the_available_height_before_scrolling() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        let rows:Vec<_>=(0..8).map(|i|json!({
            "id":format!("tx-{i}"), "date":"2025-01-01 10:45","account":format!("Wallet {i:02}")
        })).collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    assert!(!scrolls(&rt));
    let pitch = rt.find("history-lane-1").unwrap().1 - rt.find("history-lane-0").unwrap().1;
    assert!(pitch >= 65., "{pitch}");
    let [_, y, _, h] = rt.presented("history-scope").unwrap().0;
    assert!(y + h <= 850.);
    press(&mut rt, "history-cell-0-0");
    let single = rt.presented("history-grid").unwrap().0[3];
    let [_, y, _, h] = rt.presented("history-selection").unwrap().0;
    assert!(y + h <= 850.);
    rt.update(|a, _| {
        let rows: Vec<_> = (0..32).map(|i|json!({
            "id":format!("tx-{i}"), "date":"2025-01-01 10:45","account":format!("Wallet {:02}", i%8)
        })).collect();
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    if rt.find("history-selection").is_none() {
        press(&mut rt, "history-cell-0-0");
    }
    let multiple = rt.presented("history-grid").unwrap().0[3];
    assert!(single > multiple + 80., "{single} {multiple}");
}

#[test]
fn long_event_lists_scroll_with_bounded_widgets_and_keep_the_review_target_on_append() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        let mut rows: Vec<_> = (0..10000)
            .map(|i| {
                json!({
                    "id":format!("tx-{i:05}"), "date":"2025-01-02 10:45","account":"Phoenix"
                })
            })
            .collect();
        rows[7000]["queueStatus"] = json!("review");
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    press(&mut rt, "history-cell-0-0");
    let scroll = "history-event-scroll";
    let (x, y) = rt.find(scroll).unwrap();
    rt.wheel_event(rune::WheelEvent::new(0., -500.).at(x, y));
    settle(&mut rt);
    assert!(rt.scroll_offset_f64(scroll).unwrap().1 > 0.);
    press(&mut rt, "history-review-next");
    assert!(rt.find("history-show-7000").is_some());
    rt.update(|a, _| {
        page(
            a,
            json!([{"id":"older","date":"2025-01-01 10:45","account":"Phoenix"}]),
            true,
        );
        assert_eq!(a.txs.timeline.event_pos, 7001);
        assert_eq!(a.txs.timeline.selected_event(), Some(7000));
    });
    settle(&mut rt);
    assert!(rt.find("history-show-7001").is_some());
    let viewport = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(scroll))
        .unwrap()
        .rect;
    assert!(viewport[3] > rt.state.tk().r(11.25), "{viewport:?}");
    assert!(viewport[1] + viewport[3] <= 850.5, "{viewport:?}");
    assert!(
        rt.elements()
            .iter()
            .filter(|e| e
                .key
                .as_deref()
                .is_some_and(|k| k.starts_with("history-show-")))
            .count()
            < 40
    );
}

#[test]
fn empty_local_filter_continues_scanning_until_a_match_or_end() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        a.txs.filters.txids = vec!["wanted".into()];
        a.txs.refilter(false);
        begin_stream(a);
        assert!(poll(a));
        assert_eq!(a.sent.last().unwrap().1["cursor"], "cursor");
        deliver(a, json!([{"id":"other"}]), Some("new"), None);
        assert!(a.txs.filtered.is_empty());
        assert!(prefetch(a));
        deliver(
            a,
            json!([{"id":"wanted","date":"2013-01-01","account":"Vault"}]),
            None,
            None,
        );
        assert!(!prefetch(a));
        assert_eq!(a.sent.len(), 2);
    });
    settle(&mut rt);
    assert!(rt.find("history-cell-0-0").is_some());
}

pub(super) fn timeline_answer(a: &mut App, data: Value) {
    let (id, _) = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == "txs.timeline")
        .expect("pending timeline");
    let id = id.clone();
    crate::app::tests::drop_answers(a);
    crate::app::tests::answer(a, &id, "ui.transactions.list", data);
    a.pump();
}

fn load_loans(a: &mut App) {
    let mut reply = Reply {
        kind: "ui.profiles.snapshot".into(),
        data: json!({"activeProfileId":"p","activeWorkspaceId":"w"}),
        error: None,
        error_detail: Value::Null,
        elapsed: Default::default(),
    };
    a.reads.insert(reply.kind.clone(), reply.clone());
    assert!(transactions::loans::poll(a));
    let id = a
        .pending
        .iter()
        .find(|(_, (tag, _, _))| *tag == "txs.loans")
        .unwrap()
        .0
        .clone();
    reply.kind = "ui.loans.list".into();
    reply.data = json!({"groups":[
        {"transaction":"first","name":"private-pledge","payments":2,"date":"2025-01-01","status":"open",
         "history":[{"transaction":"first","kind":"initial"},{"transaction":"added","kind":"topup"}]},
        {"transaction":"other","name":"private-pledge","payments":1,"date":"2025-02-01","status":"open",
         "history":[{"transaction":"other","kind":"initial"}]}
    ]});
    a.deliver_as("txs.loans", &id, reply);
}

#[test]
fn unnamed_collateral_still_identifies_the_outgoing_payment() {
    let mut rt = scene(1000., Lang::De);
    rt.update(|a, _| {
        page(
            a,
            json!([{"id":"first","date":"2025-01-01","account":"A","asset":"BTC","amountSat":-5000}]),
            false,
        );
        load_loans(a);
        a.txs.loans.groups[0].name = None;
    });
    settle(&mut rt);
    let tree = rt.accessibility_json().to_string();
    assert!(tree.contains(&format!(
        "{} · {} ·",
        t("transactions:timeline.destinations"),
        t("transactions:collateral.initial")
    )));
}

#[test]
fn timeline_keeps_same_name_loans_separate_and_opens_only_the_filtered_payment() {
    let mut rt = scene(1000., Lang::De);
    rt.update(|a, _| {
        page(
            a,
            json!([
                {"id":"first","date":"2025-01-01","account":"A"},
                {"id":"added","date":"2025-02-01","account":"B"},
                {"id":"other","date":"2025-02-02","account":"B"}
            ]),
            false,
        );
        load_loans(a);
    });
    settle(&mut rt);
    for key in ["history-loan-0-0", "history-loan-0-1", "history-loan-1-1"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    press(&mut rt, "history-year");
    assert!(rt.find("history-loan-0-1").is_none());
    assert!(rt.find("history-loan-1-0").is_some());
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains(&tc("transactions:loans.count", 2, &[]))
    );
    for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
        rt.update(|a, _| a.prefs.privacy = privacy);
        settle(&mut rt);
        assert!(rt.find("history-loans").is_none());
        assert!(
            !rt.accessibility_json()
                .to_string()
                .contains("private-pledge")
        );
    }
    rt.update(|a, _| {
        a.prefs.privacy = Privacy::Normal;
        a.txs.filters.txids = vec!["added".into()];
        a.txs.refilter(false);
    });
    settle(&mut rt);
    assert!(rt.find("history-loan-1-0").is_none());
    press(&mut rt, "history-loan-0-0");
    let detail = rt.state.detail.open.as_ref().unwrap();
    assert_eq!(detail.query, "added");
    assert_eq!(rt.state.detail.nav, ["added"]);
    assert_eq!(detail.tab, crate::txdetail::Tab::Classify);
}

#[test]
fn whole_history_skips_the_table_cursor_and_opens_an_unloaded_gap_in_a_dense_year() {
    let mut rt = scene(870., Lang::De);
    rt.update(|a, _| {
        load_loans(a);
        a.sent.clear();
        begin_stream(a);
        assert!(poll(a));
        assert!(!poll(a));
        assert_eq!(
            a.sent[0].1,
            json!({"timeline":{"scale":"month"},"limit":500})
        );
        let buckets: Vec<_> = (2013..=2026)
            .map(|year| {
                json!({
                    "slot":format!("{year}-01"), "count":if year==2013 {10000}else{1},
                    "reviews":if year==2013 {2}else{0}, "gaps":if year==2013{2}else{0}
                })
            })
            .collect();
        timeline_answer(
            a,
            json!({"snapshot":"snapshot","scale":"month","buckets":buckets,"txs":[]}),
        );
    });
    settle(&mut rt);
    let summary = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!(summary.counts(0..14), (10013, 2));
    assert!(rt.find("history-gap-next").is_some());
    press(&mut rt, "history-gap-next");
    rt.update(|a,_|{
        assert!(poll(a));
        let sent=&a.sent.last().unwrap().1;
        assert_eq!(sent["timeline"]["slots"][0],"2013-01");
        assert_eq!(sent["timeline"]["collateral"],true);
        assert_eq!(sent["timeline"]["snapshot"],"snapshot");
        assert!(sent.get("cursor").is_none());
        assert!(!sent["timeline"]["slots"].as_array().unwrap().contains(&json!("2026-01")));
        timeline_answer(a,json!({"snapshot":"snapshot","scale":"month","cells":[
            {"slot":"2013-01","lane":"Phoenix","count":10000,"firstGap":7000,"review":1,"jumpGap":7000,"jumpReview":7000,"id":"gap","collateral":["added"]}
        ],"txs":[{"id":"gap","date":"2013-01-02","account":"Phoenix","queueStatus":"review","quarantineReason":"missing_cost_basis"}]}));
        assert_eq!(a.txs.timeline.event_pos,7000);
    });
    settle(&mut rt);
    assert!(rt.find("history-loan-0-0").is_some());
    assert!(rt.find("history-recover-7000").is_some());
    rt.update(|a,_|{
        assert!(poll(a));
        let sent=&a.sent.last().unwrap().1;
        let start=sent["timeline"]["offset"].as_u64().unwrap() as usize;
        assert!((start..start+128).contains(&7000),"{sent}");
        let mut events=vec![];
        let mut rows=vec![];
        for pos in start..start+128 {
            let id=if pos==7000{"gap".to_owned()}else{format!("ln-{pos}")};
            events.push(json!({"slot":"2013-01","lane":"Phoenix","id":id,"pos":pos,"nextGap":9600,"nextReview":9600}));
            rows.push(json!({"id":id,"account":"Phoenix","date":"2013-01-02","queueStatus":"review","quarantineReason":"missing_cost_basis"}));
        }
        timeline_answer(a,json!({"snapshot":"snapshot","scale":"month","events":events,"txs":rows,"hasMore":true}));
    });
    settle(&mut rt);
    assert!(rt.find("history-recover-7000").is_some());
    assert!(rt.find("history-show-7001").is_some());
    rt.update(|a, _| assert!(!poll(a)));
    press(&mut rt, "history-show-7001");
    assert!(rt.state.txs.expanded);
    assert_eq!(rt.state.txs.filters.txids, ["ln-7001"]);
    press(&mut rt, "txs-expand");
    assert!(rt.state.txs.filters.txids.is_empty());
    assert_eq!(rt.state.txs.timeline.event_pos, 7000);
    press(&mut rt, "history-gap-next");
    assert_eq!(rt.state.txs.timeline.event_pos, 9600);
    rt.update(|a, _| {
        assert!(poll(a));
        let sent = &a.sent.last().unwrap().1;
        let start = sent["timeline"]["offset"].as_u64().unwrap() as usize;
        assert!((start..start + 128).contains(&9600), "{sent}");
        assert_eq!(a.txs.rows.len(), 200);
        assert_eq!(a.txs.next_cursor.as_deref(), Some("cursor"));
        assert!(a.sent.iter().all(|(k, _)| k == "ui.transactions.list"));
    });
}

#[test]
fn timeline_scope_privacy_and_superseded_scales_drop_old_answers() {
    let mut rt = scene(870., Lang::En);
    rt.update(|a, _| {
        begin_stream(a);
        assert_eq!(
            a.txs.resolved(),
            transactions::model::Period::Range(transactions::model::Range::All)
        );
        a.prefs.privacy = Privacy::HideAll;
        assert!(!poll(a));
        a.prefs.privacy = Privacy::Normal;
        assert!(poll(a));
    });
    settle(&mut rt);
    press(&mut rt, "history-day");
    rt.update(|a,_|{
        timeline_answer(a,json!({"snapshot":"old","scale":"month","buckets":[],"txs":[]}));
        assert!(a.txs.timeline.remote().is_none());
        assert!(poll(a));
        assert_eq!(a.sent.last().unwrap().1["timeline"]["scale"],"day");
        timeline_answer(a,json!({"snapshot":"new","scale":"day","buckets":[{"slot":"2020-05-01","count":201,"gaps":0,"reviews":0}],"txs":[]}));
        assert_eq!(a.txs.timeline.remote().unwrap().total,201);
        page(a,json!([{"id":"new","account":"Other","date":"2026-08-01"}]),false);
        poll(a);
        assert!(a.txs.timeline.remote().is_none());
    });
}

#[test]
fn summary_paging_keeps_dates_and_rejects_mixed_snapshots() {
    let mut rt = scene(1080., Lang::En);
    rt.update(|a, _| {
        begin_stream(a);
        assert!(poll(a));
        timeline_answer(
            a,
            json!({"snapshot":"v1","scale":"month","buckets":[
            {"slot":"2010-01","count":180,"gaps":0,"reviews":1}
        ],"txs":[],"hasMore":true,"nextCursor":"more-months"}),
        );
        assert!(a.txs.timeline.remote().is_none());
        assert!(poll(a));
        let sent = &a.sent.last().unwrap().1;
        assert_eq!(sent["cursor"], "more-months");
        assert_eq!(sent["timeline"]["snapshot"], "v1");
        timeline_answer(
            a,
            json!({"snapshot":"v1","scale":"month","buckets":[
            {"slot":"2026-01","count":220,"gaps":1,"reviews":1}
        ],"txs":[]}),
        );
        let index = a.txs.timeline.index(&a.txs);
        assert_eq!(index.counts(0..2), (400, 1));
        assert!(poll(a));
        timeline_answer(
            a,
            json!({"snapshot":"v2","scale":"month","cells":[],"txs":[]}),
        );
        assert!(!poll(a));
    });
    settle(&mut rt);
    press(&mut rt, "history-retry-summary");
    rt.update(|a, _| {
        assert!(poll(a));
        assert_eq!(
            a.sent.last().unwrap().1,
            json!({"timeline":{"scale":"month"},"limit":500})
        );
    });
}

#[test]
fn suggestion_folds_into_the_hovered_lane_and_keeps_each_original_transaction() {
    let mut rt = scene(950., Lang::De);
    rt.update(|a,_| {
        page(a,json!([
            {"id":"out","account":"Zulu","date":"2025-01-03 08:15","asset":"BTC","amountSat":-15000},
            {"id":"unrelated","account":"Other","date":"2025-01-03 08:15","asset":"BTC","amountSat":15000},
            {"id":"in","account":"Alpha","date":"2025-03-04 13:15","asset":"BTC","amountSat":14000},
        ]), false);
        a.txs.candidates=transactions::model::Candidates::from_dashboard(&[json!({"out_id":"out","in_id":"in","candidate_type":"transfer"})]);
    });
    settle(&mut rt);
    let from = rt.find("history-cell-2-0").unwrap();
    let to = rt.find("history-cell-0-1").unwrap();
    let between = rt.find("history-cell-1-0").unwrap();
    let axis = rt.find("history-date-0");
    let frame = rt.find("history-plot");
    let pitch = between.1 - to.1;
    assert!(opacity(&rt, "history-path-2-0") < 0.01);
    rt.pointer_move(to.0, to.1);
    for _ in 0..5 {
        rt.frame(0.016);
    }
    assert_eq!(
        rt.find("history-cell-2-0"),
        Some(from),
        "a quick pass should not fold"
    );
    for _ in 0..12 {
        rt.frame(0.016);
    }
    let middle = rt.find("history-cell-2-0").unwrap();
    assert!(
        middle.1 < from.1 && middle.1 > between.1,
        "{middle:?} {from:?} {between:?}"
    );
    for _ in 0..20 {
        rt.frame(0.016);
    }
    for key in [
        "history-wallet-2-0",
        "history-wallet-0-1",
        "history-path-2-0",
    ] {
        assert!(opacity(&rt, key) > 0.99, "{key}");
    }
    assert!(rt.find("history-cell-1-0").is_none());
    assert!(rt.find("history-lane-1").is_none());
    assert_eq!(rt.find("history-cell-0-1"), Some(to));
    let folded = rt.find("history-cell-2-0").unwrap();
    assert!((folded.1 - to.1 - pitch).abs() < 1.);
    assert_eq!(folded.0, from.0);
    assert_eq!(rt.find("history-plot"), frame);
    // Pausing to read the suggestion between the two months must not
    // unfold the rows or dim the arrow before the pointer reaches its peer.
    let mid = rt.find("history-annotation").unwrap();
    assert!((mid.1 - (folded.1 + to.1) / 2.).abs() < 1.);
    rt.pointer_move(mid.0, mid.1);
    for _ in 0..50 {
        rt.frame(0.016);
    }
    assert_eq!(rt.find("history-cell-2-0"), Some(folded));
    assert!(opacity(&rt, "history-path-2-0") > 0.99);
    // The pointer can overshoot the elbow slightly on the way onto a card.
    let [left, _, _, _] = rt.presented("history-cell-2-0").unwrap().0;
    rt.pointer_move(left - 6., folded.1 + 8.);
    for _ in 0..30 {
        rt.frame(0.016);
    }
    assert_eq!(rt.find("history-cell-2-0"), Some(folded));
    assert!(opacity(&rt, "history-path-2-0") > 0.99);
    // The compressed partner is a live target. Entering it must not swap
    // anchors and send both rows out from under the pointer.
    rt.pointer_move(folded.0, folded.1);
    for _ in 0..28 {
        rt.frame(0.016);
    }
    assert_eq!(rt.find("history-cell-2-0"), Some(folded));
    assert_eq!(rt.find("history-cell-0-1"), Some(to));
    assert!(rt.state.sent.is_empty());
    rt.pointer_move(0., 0.);
    for _ in 0..28 {
        rt.frame(0.016);
    }
    assert_eq!(rt.find("history-cell-2-0"), Some(from));
    assert_eq!(rt.find("history-cell-1-0"), Some(between));
    assert!(rt.find("history-crossing").is_none());
    assert!(opacity(&rt, "history-path-2-0") < 0.01);
    rt.pointer_move(from.0, from.1);
    for _ in 0..35 {
        rt.frame(0.016);
    }
    assert_eq!(rt.find("history-cell-2-0"), Some(from));
    assert!(rt.find("history-cell-1-0").is_none());
    assert_eq!(rt.find("history-date-0"), axis);
    assert_eq!(rt.find("history-plot"), frame);
    assert!((rt.find("history-cell-0-1").unwrap().1 - between.1).abs() < 1.);
    rt.pointer_move(0., 0.);
    for _ in 0..28 {
        rt.frame(0.016);
    }
    press(&mut rt, "history-cell-2-0");
    assert_eq!(rt.state.txs.timeline.selected_event(), Some(0));
    press(&mut rt, "history-cell-0-1");
    assert_eq!(rt.state.txs.timeline.selected_event(), Some(2));
    rt.update(|a, _| a.txs.dash_failed = true);
    settle(&mut rt);
    assert_eq!(rt.find("history-cell-1-0"), Some(between));
    rt.update(|a, _| {
        a.txs.dash_failed = false;
        a.prefs.privacy = Privacy::HideAmounts;
    });
    settle(&mut rt);
    assert!(rt.find("history-cell-1-0").is_some());
    assert!(rt.state.sent.is_empty());
}

#[test]
fn timeline_reports_only_a_recorded_transfer_fee_and_hides_it_in_privacy_mode() {
    let mut rt = scene(1050., Lang::De);
    rt.update(|a, _| {
        page(
            a,
            json!([
                {"id":"paid","type":"Transfer","date":"2025-01-03 08:15",
                  "pair":{"type":"transfer","outWallet":"A","inWallet":"C",
                          "outAmountSat":5001000,"inAmountSat":5000000,
                          "outAsset":"BTC","inAsset":"BTC","feeSat":420}},
                {"id":"missing","type":"Transfer","date":"2025-02-04 13:15",
                  "pair":{"type":"transfer","outWallet":"A","inWallet":"C",
                          "outAmountSat":5001000,"inAmountSat":5000000,
                          "outAsset":"BTC","inAsset":"BTC"}},
                {"id":"other","account":"B","date":"2025-01-05 13:15"}
            ]),
            false,
        );
    });
    settle(&mut rt);
    for (key, recorded) in [("history-cell-0-0", true), ("history-cell-0-1", false)] {
        let p = rt.find(key).unwrap();
        rt.pointer_move(p.0, p.1);
        for _ in 0..40 {
            rt.frame(0.016);
        }
        assert_eq!(rt.find("history-annotation").is_some(), recorded);
        let tree = rt.accessibility_json().to_string();
        assert!(tree.contains("Gebühr 420 sats"));
        assert!(!tree.contains("1000 sats"));
        rt.pointer_move(0., 0.);
        for _ in 0..30 {
            rt.frame(0.016);
        }
    }
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    assert!(!rt.accessibility_json().to_string().contains("420 sats"));
}

#[test]
fn selecting_the_folded_wallet_keeps_its_card_in_view() {
    let mut rt = scene(490., Lang::En);
    rt.set_system_reduced_motion(true);
    rt.update(|a, _| {
        a.shell.marks.set_reduced_for_test(true);
        let mut rows: Vec<_> = (0..24)
            .map(|i| {
                json!({"id":format!("other-{i}"),"account":format!("Middle {i}"),
                "date":"2025-01-03 08:15","amountSat":999})
            })
            .collect();
        rows.push(
            json!({"id":"move","type":"Transfer","date":"2025-01-03 08:15","pair":{
                "type":"transfer","outWallet":"Alpha","inWallet":"Zulu",
                "outAmountSat":1234000,"outAsset":"BTC","inAmountSat":1233000,"inAsset":"BTC"
            }}),
        );
        page(a, json!(rows), false);
    });
    settle(&mut rt);
    let first = rt.find("history-cell-0-0").unwrap();
    rt.pointer_move(first.0, first.1);
    for _ in 0..30 {
        rt.frame(0.016);
    }
    let partner = "history-cell-25-0";
    assert!(rt.find("history-lane-1").is_none());
    let folded = rt.find(partner).unwrap();
    assert!(folded.1 > first.1 && folded.1 - first.1 < 100.);
    press(&mut rt, partner);
    assert_eq!(rt.state.txs.timeline.selected.as_ref().unwrap().1, "Zulu");
    assert!(rt.find("history-lane-1").is_none());
    assert_eq!(rt.scroll_offset_f64("history-wallet-scroll").unwrap().1, 0.);
    assert!(rt.find(partner).unwrap().1 > first.1);
}

#[test]
fn keyboard_fold_works_across_the_scroll_window_without_motion_or_unmasking() {
    let mut rt = scene(490., Lang::De);
    rt.set_system_reduced_motion(true);
    rt.update(|a,_| {
        a.shell.marks.set_reduced_for_test(true);
        let mut rows:Vec<_> = (0..24).map(|i|json!({
            "id":format!("middle-{i}"),"account":format!("Some wallet {i}"),"date":"2025-01-03 08:15","amountSat":999
        })).collect();
        rows.push(json!({"id":"move","type":"Transfer","date":"2025-01-03 08:15","pair":{
            "type":"transfer","outWallet":"Alpha savings account with a very long name","inWallet":"Zulu savings account with a very long name",
            "outAmountSat":1234000,"outAsset":"BTC","inAmountSat":1233000,"inAsset":"BTC"
        }}));
        page(a,json!(rows),false);
    });
    settle(&mut rt);
    assert!(scrolls(&rt));
    assert!(rt.accessibility_action("history-cell-0-0", rune::rune_a11y::Action::Focus, None));
    rt.frame(0.2);
    rt.frame(0.2);
    assert!(rt.find("history-lane-1").is_none());
    let first = rt.find("history-cell-0-0").unwrap();
    let last = rt.find("history-cell-25-0").unwrap();
    assert!(
        last.1 > first.1 && last.1 - first.1 < 100.,
        "{first:?} {last:?}"
    );
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains("0,01234 BTC → Zulu")
    );
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    assert!(rt.find("history-lane-1").is_some());
    let tree = rt.accessibility_json().to_string();
    for secret in ["Alpha", "Zulu", "0.01234", "0.01233", "0,01234", "0,01233"] {
        assert!(!tree.contains(secret));
    }
    assert!(rt.state.sent.is_empty());
}

fn scrolls(rt: &Runtime<App>) -> bool {
    let bottom = |key: &str| {
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        y + h
    };
    bottom("history-rail") > bottom("history-wallet-scroll")
}

fn months(accounts: usize) -> Value {
    json!(
        (2019..=2026)
            .flat_map(|year| (1..=12).map(move |month| (year, month)))
            .flat_map(|(year, month)| (0..accounts).map(move |n| json!({
                "id":format!("{year}-{month}-{n}"),"account":format!("Wallet {n:02}"),
                "asset":"BTC","amountSat":100,"date":format!("{year}-{month:02}-04 10:45")
            })))
            .collect::<Vec<_>>()
    )
}

/// First and last period on the board.
fn shown(rt: &Runtime<App>) -> [String; 2] {
    let h = &rt.state.txs.timeline;
    let index = h.index(&rt.state.txs);
    let first = h.position(index, h.visible.get()) as usize;
    [first, first + h.visible.get() - 1].map(|n| index.columns[n].slot.label(h.scale))
}

#[test]
fn dragging_the_dates_squeezes_time_towards_the_last_one() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let before = shown(&rt);
    let usual = rt.state.txs.timeline.visible.get();
    let [left, y, width, h] = rt.presented("history-dates").unwrap().0;
    let grab = |rt: &mut Runtime<App>, from: f32, to: f32, up: bool| {
        let y = y + h / 2.;
        rt.pointer_down(left + width * from, y);
        for x in [(from + to) / 2., to] {
            rt.pointer_move(left + width * x, y);
            settle(rt);
        }
        if up {
            rt.pointer_up(left + width * to, y);
            settle(rt);
        }
    };
    // Away from the last date: fewer, wider periods up to the same end.
    grab(&mut rt, 0.4, 0.1, true);
    let near = rt.state.txs.timeline.visible.get();
    assert!(near < usual, "{near} {usual}");
    assert_eq!(shown(&rt)[1], before[1]);
    // And back towards it.
    grab(&mut rt, 0.1, 0.45, true);
    assert!(rt.state.txs.timeline.visible.get() > near);
    assert_eq!(shown(&rt)[1], before[1]);
    // A double-click restores the size and keeps the place.
    for _ in 0..2 {
        rt.pointer_down(left + width / 2., y + h / 2.);
        rt.pointer_up(left + width / 2., y + h / 2.);
    }
    settle(&mut rt);
    assert_eq!((shown(&rt), rt.state.txs.timeline.zoom), (before, 0.));
    // Far enough and the months become years.
    grab(&mut rt, 0.05, 0.9, false);
    assert!(rt.state.txs.timeline.scale == Scale::Month);
    rt.pointer_up(left + width * 0.9, y + h / 2.);
    settle(&mut rt);
    assert!(rt.state.txs.timeline.scale == Scale::Year);
    assert!(rt.state.sent.is_empty());
}

#[test]
fn dragging_the_wallets_squeezes_rows_and_survives_a_change_of_period() {
    let mut rt = scene(1080., Lang::En);
    rt.update(|a, _| page(a, months(14), false));
    settle(&mut rt);
    let pitch = |rt: &Runtime<App>| {
        rt.presented("history-lane-1").unwrap().0[1] - rt.presented("history-lane-0").unwrap().0[1]
    };
    let usual = pitch(&rt);
    assert!(scrolls(&rt));
    let [x, y, w, _] = rt.presented("history-rail").unwrap().0;
    let pull = |rt: &mut Runtime<App>, from: f32, to: f32| {
        rt.pointer_down(x + w / 2., y + from);
        rt.pointer_move(x + w / 2., y + to);
        settle(rt);
        rt.pointer_up(x + w / 2., y + to);
        settle(rt);
    };
    pull(&mut rt, 300., 220.);
    let small = pitch(&rt);
    assert!(
        (small / usual - 220. / 300.).abs() < 0.02,
        "{small} {usual}"
    );
    // The cards give up their second line before they would touch.
    let card = rt.presented("history-cell-0-95").unwrap().0;
    assert!(card[3] < small, "{card:?} {small}");
    press(&mut rt, "history-year");
    assert!((pitch(&rt) - small).abs() < 0.5);
    for _ in 0..2 {
        rt.pointer_down(x + w / 2., y + 200.);
        rt.pointer_up(x + w / 2., y + 200.);
    }
    settle(&mut rt);
    assert!((pitch(&rt) - usual).abs() < 0.5);
    // The keyboard does the same from the diagram, and 0 restores it.
    assert!(rt.accessibility_action("history-plot", rune::rune_a11y::Action::Focus, None));
    for key in [Key::Up, Key::Up] {
        rt.key(KeyEvent {
            key,
            mods: rune::Mods {
                alt: true,
                ..Default::default()
            },
        });
    }
    settle(&mut rt);
    assert!(pitch(&rt) > usual * 1.3);
    rt.key(KeyEvent {
        key: Key::Text("0".into()),
        mods: Default::default(),
    });
    settle(&mut rt);
    assert!((pitch(&rt) - usual).abs() < 0.5);
}

#[test]
fn stretched_rows_stay_in_the_hand_when_they_outgrow_the_board() {
    let mut rt = scene(1080., Lang::En);
    rt.update(|a, _| page(a, months(4), false));
    settle(&mut rt);
    assert!(!scrolls(&rt));
    let [x, y, w, h] = rt.presented("history-rail").unwrap().0;
    let x = x + w / 2.;
    rt.pointer_down(x, y + 200.);
    for to in [240., 300., 360.] {
        rt.pointer_move(x, y + to);
        settle(&mut rt);
        let now = rt.presented("history-rail").unwrap().0[3];
        assert!((now / h - to / 200.).abs() < 0.02, "{now} {h} {to}");
    }
    assert!(scrolls(&rt));
    // And all the way back in the same movement.
    rt.pointer_move(x, y + 200.);
    settle(&mut rt);
    rt.pointer_up(x, y + 200.);
    settle(&mut rt);
    assert!((rt.presented("history-rail").unwrap().0[3] - h).abs() < 1.);
}

#[test]
fn dragging_the_board_moves_through_wallets_and_dates_together() {
    let mut rt = scene(1080., Lang::En);
    rt.update(|a, _| page(a, months(14), false));
    settle(&mut rt);
    let before = shown(&rt);
    // Between two cards, where the board itself is under the pointer.
    let [x, y, _, h] = rt.presented("history-cell-1-90").unwrap().0;
    let (x, y) = (x - 4., y + h + 6.);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 60., y - 40.);
    settle(&mut rt);
    rt.pointer_move(x + 200., y - 90.);
    settle(&mut rt);
    rt.pointer_up(x + 200., y - 90.);
    settle(&mut rt);
    let offset = rt.scroll_offset_f64("history-wallet-scroll").unwrap().1;
    assert!((offset - 90.).abs() < 1., "{offset}");
    assert_ne!(shown(&rt), before);
}

#[test]
fn pinching_past_the_last_step_changes_the_period_under_the_pointer() {
    let mut rt = scene(1080., Lang::En);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let pinch = |rt: &mut Runtime<App>, by: f32| {
        let (x, y) = rt.find("history-plot").unwrap();
        rt.magnify_event(rune::MagnifyEvent::new(by).at(x, y));
        settle(rt);
    };
    // One pinch to the limit stops there. Pinching on crosses it.
    pinch(&mut rt, -0.35);
    assert!(rt.state.txs.timeline.scale == Scale::Month);
    assert_eq!(rt.state.txs.timeline.zoom, MIN_ZOOM);
    pinch(&mut rt, -0.15);
    assert!(rt.state.txs.timeline.scale == Scale::Month);
    pinch(&mut rt, -0.15);
    assert!(rt.state.txs.timeline.scale == Scale::Year);
    // All eight years fit, so there is nothing longer to change to.
    pinch(&mut rt, -0.6);
    pinch(&mut rt, -0.6);
    assert!(rt.state.txs.timeline.scale == Scale::Year);
    // The year under the pointer stays there as its months open.
    let under = |rt: &Runtime<App>| {
        let h = &rt.state.txs.timeline;
        let index = h.index(&rt.state.txs);
        let [left, _, width, _] = rt.presented("history-dates").unwrap().0;
        let share = (rt.find("history-plot").unwrap().0 - left) / width;
        let n = h.position(index, h.visible.get()) + share * h.visible.get() as f32;
        index.columns[n as usize].slot.at_scale(Scale::Year)
    };
    pinch(&mut rt, 2.);
    let year = under(&rt);
    pinch(&mut rt, 0.6);
    assert!(rt.state.txs.timeline.scale == Scale::Month);
    assert!(under(&rt) == year);
    assert!(rt.state.sent.is_empty());
}

/// Columns on the board, in parts, measured from two neighbouring dates.
fn columns_drawn(rt: &Runtime<App>) -> f32 {
    let count = rt.state.txs.timeline.index(&rt.state.txs).columns.len();
    let at = |n: usize| rt.presented(&format!("history-date-{n}")).unwrap().0[0];
    let [_, _, width, _] = rt.presented("history-dates").unwrap().0;
    width / (at(count - 1) - at(count - 2))
}

#[test]
fn time_scales_smoothly_under_the_hand_and_rests_on_whole_columns() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let [left, y, width, h] = rt.presented("history-dates").unwrap().0;
    let (y, right) = (y + h / 2., left + width);
    let mut before = columns_drawn(&rt);
    rt.pointer_down(left + 200., y);
    let mut parts = 0;
    for step in 1..=12 {
        rt.pointer_move(left + 200. - 10. * step as f32, y);
        settle(&mut rt);
        let now = columns_drawn(&rt);
        // Every movement counts, however small, and none makes a jump.
        assert!(now < before && before - now < 0.4, "{before} {now}");
        parts += usize::from((now - now.round()).abs() > 0.05);
        let [x, _, w, _] = rt.presented("history-date-95").unwrap().0;
        assert!((x + w - right).abs() < 1.);
        before = now;
    }
    assert!(parts > 6, "{parts}");
    rt.pointer_up(left + 80., y);
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    let rest = columns_drawn(&rt);
    assert!((rest - rest.round()).abs() < 0.01, "{rest}");
    assert!((rest - before).abs() <= 0.51, "{rest} {before}");

    // A pinch does the same around the pointer.
    let (x, y) = rt.find("history-plot").unwrap();
    let pinch = |rt: &mut Runtime<App>, by: f32, phase| {
        rt.magnify_event(rune::MagnifyEvent::new(by).at(x, y).phase(phase));
        settle(rt);
    };
    pinch(&mut rt, 0., rune::GesturePhase::Began);
    let mut before = rest;
    for _ in 0..8 {
        pinch(&mut rt, -0.02, rune::GesturePhase::Moved);
        let [lo, hi] = rt.state.txs.timeline.live.unwrap();
        assert!(hi - lo > before && hi - lo - before < 0.4);
        before = hi - lo;
    }
    pinch(&mut rt, 0., rune::GesturePhase::Ended);
    let h = &rt.state.txs.timeline;
    assert!(h.live.is_none() && h.fraction == 0.);
    assert_eq!(h.visible.get(), before.round() as usize);
}

#[test]
fn a_pinch_survives_the_change_of_period_it_causes() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let (x, y) = rt.find("history-plot").unwrap();
    let pinch = |rt: &mut Runtime<App>, by: f32, phase| {
        rt.magnify_event(rune::MagnifyEvent::new(by).at(x, y).phase(phase));
        settle(rt);
    };
    pinch(&mut rt, 0., rune::GesturePhase::Began);
    for _ in 0..40 {
        if rt.state.txs.timeline.scale == Scale::Day {
            break;
        }
        pinch(&mut rt, 0.1, rune::GesturePhase::Moved);
    }
    assert!(rt.state.txs.timeline.scale == Scale::Day);
    // The board keeps its height until the fingers let go.
    assert!(rt.state.txs.timeline.moving());
    // The days are not there yet, and the fingers keep moving.
    rt.update(|a, _| a.txs.list = ListState::Loading);
    settle(&mut rt);
    assert!(rt.find("history-plot").is_none());
    pinch(&mut rt, 0.05, rune::GesturePhase::Moved);
    rt.update(|a, _| a.txs.list = ListState::Ready);
    settle(&mut rt);
    let zoom = rt.state.txs.timeline.zoom;
    pinch(&mut rt, 0.05, rune::GesturePhase::Moved);
    pinch(&mut rt, 0.05, rune::GesturePhase::Moved);
    let h = &rt.state.txs.timeline;
    assert!(h.zoom > zoom && h.live.is_some());
    pinch(&mut rt, 0., rune::GesturePhase::Ended);
    let h = &rt.state.txs.timeline;
    assert!(!h.pinching && h.live.is_none() && h.fraction == 0.);
}

#[test]
fn a_pinch_on_the_wallet_names_never_scales_the_dates() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let [x, y, w, h] = rt.presented("history-rail").unwrap().0;
    let (x, y) = (x + w / 2., y + h / 2.);
    let pinch = |rt: &mut Runtime<App>, by: f32, phase| {
        rt.magnify_event(rune::MagnifyEvent::new(by).at(x, y).phase(phase));
        settle(rt);
    };
    let zoom = rt.state.txs.timeline.zoom;
    pinch(&mut rt, 0., rune::GesturePhase::Began);
    // The rows stop at their limit well before the fingers do.
    for _ in 0..40 {
        pinch(&mut rt, 0.1, rune::GesturePhase::Moved);
    }
    pinch(&mut rt, 0., rune::GesturePhase::Ended);
    let h = &rt.state.txs.timeline;
    assert!(h.rows > 0.5 && h.zoom == zoom && h.live.is_none() && !h.pinching);
}

#[test]
fn a_drag_back_to_where_it_started_leaves_everything_as_it_was() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let before = columns_drawn(&rt);
    let [x, y, _, h] = rt.presented("history-dates").unwrap().0;
    let (x, y) = (x + 200., y + h / 2.);
    rt.pointer_down(x, y);
    for to in [-60., 0.] {
        rt.pointer_move(x + to, y);
        settle(&mut rt);
    }
    assert!(rt.state.txs.timeline.moving());
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(!rt.state.txs.timeline.moving());
    assert_eq!(columns_drawn(&rt), before);
}

#[test]
fn a_dragged_board_comes_to_rest_on_whole_columns() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| page(a, months(1), false));
    settle(&mut rt);
    let [_, y, _, h] = rt.presented("history-cell-0-90").unwrap().0;
    let (x, _) = rt.find("history-plot").unwrap();
    let y = y + h + 8.;
    rt.pointer_down(x, y);
    rt.pointer_move(x + 60., y);
    settle(&mut rt);
    rt.pointer_move(x + 130., y);
    settle(&mut rt);
    assert_ne!(rt.state.txs.timeline.fraction, 0.);
    rt.pointer_up(x + 130., y);
    settle(&mut rt);
    let h = &rt.state.txs.timeline;
    assert_eq!(h.fraction, 0.);
    assert!(h.start.is_some());
}

#[test]
fn rows_stay_while_the_hand_moves_and_leave_when_it_lets_go() {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| {
        let mut rows = months(1);
        // More wallets than there is room for, most only where the board starts.
        for n in 0..14 {
            rows.as_array_mut().unwrap().push(json!({
                "id":format!("once-{n}"),"account":format!("Zuletzt {n}"),"asset":"BTC","amountSat":100,
                "date":"2026-12-20 10:45"
            }));
        }
        page(a, rows, false);
    });
    settle(&mut rt);
    let (x, _) = rt.find("history-plot").unwrap();
    let [_, y, _, h] = rt.presented("history-cell-0-90").unwrap().0;
    let y = y + h + 8.;
    assert!(rt.find("history-lane-1").is_some());
    let home = rt.presented("history-overview").unwrap().0;
    rt.pointer_down(x, y);
    for to in [100., 200., 300.] {
        rt.pointer_move(x + to, y);
        settle(&mut rt);
    }
    assert!(rt.find("history-lane-1").is_some());
    assert_eq!(rt.presented("history-overview").unwrap().0, home);
    rt.pointer_up(x + 300., y);
    settle(&mut rt);
    assert!(rt.find("history-lane-1").is_none());
}

#[test]
fn a_pinch_outlives_a_filter_that_leaves_fewer_periods() {
    let undated = || json!([{"id":"u","account":"Wallet 00","asset":"BTC","amountSat":1,"date":"1970-01-01 00:00"}]);
    let few = || json!(months(1).as_array().unwrap()[..10]);
    // From the newest periods to a short history, and to a single undated column.
    for (rows, columns) in [(few(), 10), (undated(), 1)] {
        for reload_first in [false, true] {
            let mut rt = scene(1080., Lang::De);
            rt.update(|a, _| page(a, months(1), false));
            settle(&mut rt);
            let (x, y) = rt.find("history-plot").unwrap();
            let pinch = |rt: &mut Runtime<App>, by: f32, phase| {
                rt.magnify_event(rune::MagnifyEvent::new(by).at(x, y).phase(phase));
                settle(rt);
            };
            pinch(&mut rt, 0., rune::GesturePhase::Began);
            pinch(&mut rt, -0.05, rune::GesturePhase::Moved);
            assert!(rt.state.txs.timeline.live.is_some());
            if reload_first {
                rt.update(|a, _| a.txs.list = ListState::Loading);
                settle(&mut rt);
                pinch(&mut rt, -0.05, rune::GesturePhase::Moved);
            }
            rt.update(|a, _| page(a, rows.clone(), false));
            settle(&mut rt);
            let ui = &rt.state.txs;
            assert_eq!(ui.timeline.index(ui).columns.len(), columns);
            pinch(&mut rt, 0.05, rune::GesturePhase::Moved);
            pinch(&mut rt, -0.1, rune::GesturePhase::Moved);
            pinch(&mut rt, 0., rune::GesturePhase::Ended);
            assert!(!rt.state.txs.timeline.moving());
        }
    }
}

/// Wallets that come and go: one from the start, the others for a year each.
fn comers_and_goers() -> Vec<Value> {
    months(1)
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| {
            let mut other = row.clone();
            let year = &row["date"].as_str().unwrap()[..4];
            other["id"] = json!(format!("{}-b", row["id"].as_str().unwrap()));
            other["account"] = json!(format!("Year {}", year.parse::<i32>().unwrap() % 5));
            [row.clone(), other]
        })
        .collect()
}

/// Answers the calendar reads of a book too large for one page.
fn serve(rt: &mut Runtime<App>, rows: &[Value]) {
    rt.update(|a, _| {
        while poll(a) {
            let ask = a.sent.last().unwrap().1["timeline"].clone();
            let of = |slot: &str| {
                rows.iter()
                    .filter(|r| r["date"].as_str().unwrap().starts_with(slot))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let data = if let Some(slots) = ask["slots"].as_array() {
                let txs: Vec<_> = slots.iter().flat_map(|s| of(s.as_str().unwrap())).collect();
                let cells: Vec<_> = txs
                    .iter()
                    .map(|r| json!({"slot":r["date"].as_str().unwrap()[..7],"lane":r["account"],"count":1,"review":0,"id":r["id"]}))
                    .collect();
                json!({"snapshot":"s","scale":"month","cells":cells,"txs":txs})
            } else {
                let slots: std::collections::BTreeSet<_> =
                    rows.iter().map(|r| &r["date"].as_str().unwrap()[..7]).collect();
                let buckets: Vec<_> = slots
                    .iter()
                    .map(|s| json!({"slot":s,"count":of(s).len(),"gaps":0,"reviews":0}))
                    .collect();
                let wallets: std::collections::BTreeSet<_> =
                    rows.iter().map(|r| r["account"].as_str().unwrap()).collect();
                json!({"snapshot":"s","scale":"month","buckets":buckets,"txs":[],"wallets":wallets})
            };
            timeline_answer(a, data);
        }
    });
}

#[test]
fn the_navigator_stays_under_the_hand_that_drags_it() {
    let rows = comers_and_goers();
    for large in [false, true] {
        for part in [
            "brush-window-history",
            "brush-traveller-history-start",
            "brush-traveller-history-end",
        ] {
            let mut rt = scene(1080., Lang::De);
            rt.update(|a, _| {
                if large {
                    begin_stream(a);
                } else {
                    page(a, json!(rows), false);
                }
            });
            if large {
                serve(&mut rt, &rows);
            }
            settle(&mut rt);
            if part.ends_with("end") {
                drag(&mut rt, "brush-window-history", -300.);
                if large {
                    serve(&mut rt, &rows);
                }
                settle(&mut rt);
            }
            let place = |rt: &Runtime<App>| {
                ["history-overview", "history-grid"].map(|key| rt.presented(key).unwrap().0)
            };
            let home = place(&rt);
            let (x, y) = rt.find(part).unwrap();
            // Not far enough to change the period.
            let step = match part {
                "brush-window-history" => -60.,
                _ => -3.,
            };
            rt.pointer_down(x, y);
            for n in 1..=8 {
                rt.pointer_move(x + n as f32 * step, y);
                settle(&mut rt);
                assert_eq!(place(&rt), home, "{large} {part} {n}");
                if large {
                    serve(&mut rt, &rows);
                    settle(&mut rt);
                    assert_eq!(place(&rt), home, "{large} {part} {n} loaded");
                }
            }
            rt.pointer_up(x + 8. * step, y);
            settle(&mut rt);
            if large {
                serve(&mut rt, &rows);
                settle(&mut rt);
            }
            assert_eq!(place(&rt), home, "{large} {part} released");
        }
    }
}
