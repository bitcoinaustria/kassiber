use super::super::tests::{begin_stream, page, press, scene, settle, timeline_answer};
use super::*;
use crate::app::Privacy;
use crate::app::tests::{answer, answer_error, drop_answers};
use crate::i18n::Lang;
use rune::{Key, KeyEvent, Runtime};

/// The move of the payment `sent` with these arrivals.
fn moved(late: bool, received: &[(&str, &str, &str, i64)]) -> Value {
    let side = |(id, wallet, at, sats): (&str, &str, &str, i64)| json!({"id":id,"account":wallet,"occurredAt":at,"amountSat":sats,"feeSat":0});
    json!({"sent":side(("sent", "Vault", "2024-09-12T16:45:00Z", -3400000)),
        "received":received.iter().copied().map(side).collect::<Vec<_>>(), "late":late})
}

pub(super) fn rows(changed: &[(&str, Value)]) -> Value {
    let whole = moved(
        false,
        &[("got", "Sparrow", "2024-09-12T17:05:00Z", 3400000)],
    );
    let mut rows = json!([
        {"id":"in","account":"Vault","amountSat":5100000,"asset":"BTC","type":"Deposit","date":"2023-04-20 14:20","eur":1310.0,"conf":1,"question":true},
        {"id":"sent","account":"Vault","amountSat":-3400000,"asset":"BTC","type":"Withdrawal","date":"2024-09-12 16:45","conf":1,"question":true,
            "match":whole},
        {"id":"got","account":"Sparrow","amountSat":3400000,"asset":"BTC","type":"Deposit","date":"2024-09-12 17:05","conf":1,"question":true,
            "match":whole},
        {"id":"out","account":"Phoenix","amountSat":-240000,"asset":"BTC","type":"Withdrawal","date":"2024-11-22 18:05","conf":1,"question":true},
        {"id":"shop","account":"Phoenix","amountSat":-30000,"asset":"BTC","counter":"Café","type":"Spend","date":"2025-03-02 09:15","conf":1}
    ]);
    for row in rows.as_array_mut().unwrap() {
        for (id, change) in changed {
            if row["id"] == *id {
                for (key, value) in change.as_object().unwrap() {
                    row[key] = value.clone();
                }
            }
        }
    }
    rows
}

pub(super) fn asking() -> Runtime<App> {
    let mut rt = scene(1080., Lang::De);
    rt.update(|a, _| {
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        page(a, rows(&[]), false);
        a.sent.clear();
    });
    settle(&mut rt);
    rt
}

fn tick(rt: &mut Runtime<App>) {
    rt.update(|a, tx| {
        poll(a, tx);
    });
    settle(rt);
}

/// Answers the latest request of `kind` and returns its arguments.
pub(super) fn respond(rt: &mut Runtime<App>, kind: &str, data: Result<Value, Value>) -> Value {
    let mut args = Value::Null;
    rt.update(|a, _| {
        args = a
            .sent
            .iter()
            .rev()
            .find(|(k, _)| k == kind)
            .unwrap_or_else(|| panic!("{kind} not sent: {:?}", a.sent))
            .1
            .clone();
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, k, _))| tag.starts_with(TAG) && k == kind)
            .expect("pending")
            .0
            .clone();
        drop_answers(a);
        match data.clone() {
            Ok(v) => answer(a, &id, kind, v),
            Err(e) => answer_error(a, &id, e),
        }
        a.pump();
    });
    settle(rt);
    args
}

fn current(rt: &Runtime<App>) -> &str {
    &rt.state
        .txs
        .answers
        .open
        .as_ref()
        .expect("open card")
        .row
        .id
}

pub(super) fn sent(rt: &Runtime<App>, kind: &str) -> usize {
    rt.state.sent.iter().filter(|(k, _)| k == kind).count()
}

const UPDATE: &str = "ui.transactions.metadata.update";

pub(super) fn cases() -> Value {
    json!({"workspace_id":"w","profile_id":"p","input_version":7,"fiat_currency":"EUR"})
}

pub(super) fn plan(years: Value) -> Value {
    json!({"artifact":{"workspace_id":"w","profile_id":"p","base_input_version":7,
        "before":{"accounting_totals":[],"quarantines":[]},
        "after":{"accounting_totals":[],"quarantines":[]},
        "delta":{"years":years}}})
}

pub(super) fn undo(rt: &mut Runtime<App>) {
    let toast = rt
        .state
        .toasts
        .iter()
        .find(|t| t.key == Some("tx-answer"))
        .expect("toast");
    let run = toast.actions[0].run.clone();
    rt.update(|a, _| run(a));
}

#[test]
fn a_match_shows_reasons_and_effect_and_is_linked_with_one_press() {
    let mut rt = asking();
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    // The two payments are one question, apart from those without a match.
    assert_eq!((index.matches, index.questions), (1, 2));
    press(&mut rt, "history-gap-next");
    assert_eq!(current(&rt), "sent");
    // Nothing can be confirmed before its effect is known.
    rt.update(|a, _| apply(a));
    assert_eq!(sent(&rt, "ui.review.apply"), 0);
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    let years = json!([{"year":2024,"income":"0","realized_gain_loss":"-897.52","estimated_tax_eur_cents":-24682},
        {"year":2025,"income":"0","realized_gain_loss":"0.34","estimated_tax_eur_cents":9}]);
    let args = respond(&mut rt, "ui.review.plan", Ok(plan(years)));
    assert_eq!(
        args["operations"][0],
        json!({"type":"pair","out_transaction_id":"sent","in_transaction_id":"got",
            "pair_kind":"manual","policy":"carrying-value","reason":"Confirmed on the timeline"})
    );
    let q = rt.state.txs.answers.open.as_ref().unwrap();
    let Step::Match(plan) = &q.step else {
        panic!("still a match")
    };
    let (phrase, better) = effect(plan, plan.artifact.as_ref().unwrap()).unwrap();
    assert!(better && phrase.contains("247"), "{phrase}");
    assert_eq!(reasons(q.row.matched.as_ref().unwrap()).len(), 3);
    press(&mut rt, "history-answer-yes-sent");
    let done = json!({"operations":[{"result":{"pair_id":"pair-1"}}]});
    respond(&mut rt, "ui.review.apply", Ok(done));
    // Both sides are settled, and only matches were being walked through.
    assert!(!rt.state.txs.answers.showing());
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!((index.matches, index.questions), (0, 2));
    undo(&mut rt);
    let args = respond(&mut rt, "ui.transfers.unpair", Ok(json!({})));
    assert_eq!(args["pair_id"], "pair-1");
}

#[test]
fn what_got_lost_on_the_way_is_named_and_counts_as_a_fee() {
    let mut rt = asking();
    rt.update(|a, _| {
        let mut whole = moved(
            false,
            &[("got", "Sparrow", "2024-09-12T17:05:00Z", 3398000)],
        );
        whole["missingSat"] = json!(2000);
        let got = json!({"match":whole, "amountSat":3398000});
        page(
            a,
            rows(&[("sent", json!({"match":whole})), ("got", got)]),
            false,
        );
        a.sent.clear();
    });
    settle(&mut rt);
    press(&mut rt, "history-gap-next");
    assert!(rt.elements().into_iter().any(|e| {
        e.text
            .is_some_and(|s| s == "Die Differenz von 0,00002 BTC zählt als Netzwerkgebühr.")
    }));
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    let args = respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    // Without it the reports would be held after the confirmation.
    assert_eq!(args["operations"][0]["residual"], "network_fee");
}

#[test]
fn a_late_match_asks_carefully_and_says_how_much_later() {
    let mut rt = asking();
    for (arrived, late, title, apart) in [
        (
            "2024-09-17T17:05:00Z",
            true,
            "Kam das hier an?",
            "Kam 5 Tage später an",
        ),
        (
            "2024-09-15T16:00:00Z",
            false,
            "Vermutlich dein eigener Übertrag",
            "Kam 3 Tage später an",
        ),
        (
            "2024-09-13T22:45:00Z",
            false,
            "Vermutlich dein eigener Übertrag",
            "Nur 30 Stunden Abstand",
        ),
    ] {
        rt.update(|a, _| {
            a.txs.answers.close();
            let whole = moved(late, &[("got", "Sparrow", arrived, 3400000)]);
            let date = arrived.replace('T', " ");
            let got = json!({"match":whole, "date":date.trim_end_matches(":00Z")});
            page(
                a,
                rows(&[("sent", json!({"match":whole})), ("got", got)]),
                false,
            );
        });
        settle(&mut rt);
        press(&mut rt, "history-gap-next");
        assert_eq!(current(&rt), "sent");
        let q = rt.state.txs.answers.open.as_ref().unwrap();
        assert_eq!(super::title(q), title);
        assert_eq!(reasons(q.row.matched.as_ref().unwrap())[1], apart);
    }
}

/// The payment `sent` arrived in Sparrow and in Phoenix.
fn in_parts() -> Runtime<App> {
    let mut rt = asking();
    rt.update(|a, _| {
        let whole = moved(
            false,
            &[
                ("got", "Sparrow", "2024-09-12T17:05:00Z", 2000000),
                ("rest", "Phoenix", "2024-09-12T21:45:00Z", 1400000),
            ],
        );
        let part = |sats: i64| json!({"match":whole, "amountSat":sats});
        let mut list = rows(&[("sent", json!({"match":whole})), ("got", part(2000000))]);
        let mut rest = list[2].clone();
        rest["id"] = json!("rest");
        rest["account"] = json!("Phoenix");
        rest["amountSat"] = json!(1400000);
        rest["date"] = json!("2024-09-12 21:45");
        list.as_array_mut().unwrap().push(rest);
        page(a, list, false);
        a.sent.clear();
    });
    settle(&mut rt);
    rt
}

#[test]
fn a_move_that_arrived_in_parts_is_one_question_with_one_answer() {
    let mut rt = in_parts();
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!((index.matches, index.questions), (1, 2));
    press(&mut rt, "history-gap-next");
    // An arrow from the payment to each part.
    let arrows = |rt: &Runtime<App>| {
        let lanes = 0..rt.state.txs.timeline.index(&rt.state.txs).wallets.len();
        let end = |lane| format!("history-path-{lane}-");
        let all: Vec<_> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        lanes
            .map(|lane| all.iter().filter(|k| k.starts_with(&end(lane))).count())
            .max()
    };
    assert!(arrows(&rt) >= Some(2));
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    let args = respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    let pairs: Vec<_> = args["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| (&op["out_transaction_id"], &op["in_transaction_id"]))
        .collect();
    let (sent_id, got, rest) = (json!("sent"), json!("got"), json!("rest"));
    assert_eq!(pairs, [(&sent_id, &got), (&sent_id, &rest)]);
    let q = rt.state.txs.answers.open.as_ref().unwrap();
    let why = reasons(q.row.matched.as_ref().unwrap());
    assert_eq!(why[0], "2 Teile ergeben zusammen genau den Betrag");
    assert_eq!(why[1], "Nur 5 Stunden Abstand");
    // The dialog behind Details could only show one of the parts.
    assert!(rt.find("history-answer-details").is_none());
    press(&mut rt, "history-answer-yes-sent");
    let done = json!({"operations":[{"result":{"pair_id":"one"}},{"result":{"pair_id":"two"}}]});
    respond(&mut rt, "ui.review.apply", Ok(done));
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!((index.matches, index.questions), (0, 2));
    // Undo takes both links back.
    undo(&mut rt);
    for id in ["one", "two"] {
        let args = respond(&mut rt, "ui.transfers.unpair", Ok(json!({})));
        assert_eq!(args["pair_id"], id);
    }
    assert!(rt.state.txs.answers.undoing.is_none());
}

#[test]
fn declining_a_move_in_parts_declines_every_part_and_undo_restores_them() {
    let mut rt = in_parts();
    // Any part asks about the whole move.
    rt.update(|a, _| {
        let slot = Slot::new("2024-09-12", super::super::Scale::Month);
        open(a, slot, "Phoenix", 0);
    });
    settle(&mut rt);
    assert_eq!(current(&rt), "rest");
    press(&mut rt, "history-answer-no-rest");
    for (part, id) in [("got", "d1"), ("rest", "d2")] {
        let args = respond(&mut rt, "ui.transfers.dismiss", Ok(json!({"id":id})));
        assert_eq!(
            (&args["tx_out"], &args["tx_in"]),
            (&json!("sent"), &json!(part))
        );
    }
    assert!(rt.state.txs.answers.saving.is_none());
    assert_eq!(current(&rt), "rest");
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!((index.matches, index.questions), (0, 5));
    undo(&mut rt);
    for id in ["d1", "d2"] {
        let args = respond(&mut rt, "ui.transfers.dismissals.delete", Ok(json!({})));
        assert_eq!(args["dismissal_id"], id);
    }
}

#[test]
fn a_decline_that_fails_halfway_leaves_no_part_declined() {
    halfway(false);
}

#[test]
fn a_decline_that_fails_halfway_waits_for_an_undo_under_way() {
    halfway(true);
}

fn halfway(busy: bool) {
    let mut rt = in_parts();
    if busy {
        rt.update(|a, _| revert(a, vec![("ui.transfers.unpair", json!({"pair_id":"older"}))]));
    }
    press(&mut rt, "history-gap-next");
    press(&mut rt, "history-answer-no-sent");
    respond(&mut rt, "ui.transfers.dismiss", Ok(json!({"id":"d1"})));
    let error = json!({"code":"internal_error","message":"disk full"});
    respond(&mut rt, "ui.transfers.dismiss", Err(error));
    if busy {
        assert_eq!(sent(&rt, "ui.transfers.dismissals.delete"), 0);
        respond(&mut rt, "ui.transfers.unpair", Ok(json!({})));
    }
    let args = respond(&mut rt, "ui.transfers.dismissals.delete", Ok(json!({})));
    assert_eq!(args["dismissal_id"], "d1");
    // The question is still open, and so is the answer.
    let answers = &rt.state.txs.answers;
    assert!(answers.saving.is_none() && answers.undoing.is_none());
    assert!(!rt.state.toasts.iter().any(|t| t.key == Some("tx-answer")));
}

#[test]
fn declining_a_match_asks_the_open_question_and_never_expires() {
    let mut rt = asking();
    // The arrow's other end asks the same thing.
    rt.update(|a, _| {
        let slot = Slot::new("2024-09-12", super::super::Scale::Month);
        open(a, slot, "Sparrow", 0);
    });
    settle(&mut rt);
    assert_eq!(current(&rt), "got");
    press(&mut rt, "history-answer-no-got");
    let args = respond(&mut rt, "ui.transfers.dismiss", Ok(json!({"id":"d1"})));
    assert_eq!(
        (&args["tx_out"], &args["tx_in"]),
        (&json!("sent"), &json!("got"))
    );
    // The daemon would turn 0 into its default of 90 days.
    assert_eq!(args["expires_in_days"], 3650);
    assert_eq!(current(&rt), "got");
    assert!(rt.find("history-answer-income-got").is_some());
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!((index.matches, index.questions), (0, 4));
    undo(&mut rt);
    let args = respond(&mut rt, "ui.transfers.dismissals.delete", Ok(json!({})));
    assert_eq!(args["dismissal_id"], "d1");
}

#[test]
fn a_plain_answer_saves_one_edit_and_leads_on_only_while_walking() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    assert_eq!(current(&rt), "in");
    press(&mut rt, "history-answer-buy-in");
    // A second press while saving sends nothing.
    rt.update(|a, _| choose(a, "buy"));
    assert_eq!(sent(&rt, UPDATE), 1);
    let done = json!({"transaction_id":"in","history_event_id":"e1"});
    let args = respond(&mut rt, UPDATE, Ok(done));
    assert_eq!(
        args,
        json!({"transaction":"in","kind":"buy",
            "expected_scope":{"workspace_id":"w","profile_id":"p"}})
    );
    assert_eq!(current(&rt), "out");
    assert_eq!(recorded(&rt.state.txs.rows[0]).as_deref(), Some("Kauf"));
    undo(&mut rt);
    let args = respond(
        &mut rt,
        "ui.transactions.history.revert",
        Ok(json!({"updated":true})),
    );
    assert_eq!(
        (&args["event"], &args["require_current"]),
        (&json!("e1"), &json!(true))
    );
    assert!(args.get("field").is_none());
    // Opened from the board, one answer is all that was asked for.
    rt.update(|a, _| {
        a.txs.answers.close();
        let slot = Slot::new("2024-11-22", super::super::Scale::Month);
        open(a, slot, "Phoenix", 0);
    });
    settle(&mut rt);
    press(&mut rt, "history-answer-unknown-out");
    let done = json!({"transaction_id":"out","history_event_id":"e2"});
    let args = respond(&mut rt, UPDATE, Ok(done));
    // Not knowing says nothing about the books.
    assert_eq!(args["note"], "Empfänger unbekannt");
    assert!(args.get("kind").is_none());
    assert!(!rt.state.txs.answers.showing());
}

#[test]
fn failures_keep_the_question_and_a_changed_book_is_calculated_again() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    press(&mut rt, "history-answer-buy-in");
    let busy = json!({"code":"locked","message":"busy"});
    respond(&mut rt, UPDATE, Err(busy));
    let q = rt.state.txs.answers.open.as_ref().unwrap();
    assert_eq!(
        (q.row.id.as_str(), q.error.as_deref()),
        ("in", Some("busy"))
    );
    assert!(rt.state.txs.rows[0].question);
    press(&mut rt, "history-gap-next");
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    press(&mut rt, "history-answer-yes-sent");
    let before = sent(&rt, "ui.review.cases");
    let stale = json!({"code":"review_plan_stale","message":"stale"});
    respond(&mut rt, "ui.review.apply", Err(stale));
    assert_eq!(sent(&rt, "ui.review.cases"), before + 1);
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    let q = rt.state.txs.answers.open.as_ref().unwrap();
    assert!(q.error.is_none() && q.moved.replaced);
    assert_eq!(sent(&rt, "ui.review.apply"), 1, "only the user confirms");
    assert!(rt.state.toasts.iter().all(|t| t.key != Some("tx-answer")));
}

/// The list can say something else about the open payment once the book was read again: the card
/// and the plan follow it.
#[test]
fn a_reread_with_other_facts_replaces_them_on_the_card_and_plans_again() {
    let mut rt = asking();
    press(&mut rt, "history-gap-next");
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    let before = sent(&rt, "ui.review.cases");
    let shown = |rt: &Runtime<App>| rt.state.txs.answers.open.as_ref().unwrap().row.fee_sat;
    let fee = shown(&rt);
    rt.update(|a, _| {
        page(
            a,
            rows(&[("sent", json!({"feeSat": 4321, "eur": 5.0}))]),
            false,
        )
    });
    tick(&mut rt);
    assert!(fee != 4321. && shown(&rt) == 4321., "{fee} {}", shown(&rt));
    assert_eq!(sent(&rt, "ui.review.cases"), before + 1);
    tick(&mut rt);
    assert_eq!(sent(&rt, "ui.review.cases"), before + 1, "once");
}

/// Income that changes nothing is saved by the choice itself, but only in the book it was chosen
/// in: made again for a changed one, it waits for a press.
#[test]
fn income_planned_again_for_a_changed_book_waits_for_a_press() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    press(&mut rt, "history-answer-income-in");
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    assert_eq!(sent(&rt, "ui.review.apply"), 1);
    let stale = json!({"code":"review_plan_stale","message":"stale"});
    respond(&mut rt, "ui.review.apply", Err(stale));
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    assert_eq!(sent(&rt, "ui.review.apply"), 1, "only the user confirms");
    press(&mut rt, "history-answer-apply");
    assert_eq!(sent(&rt, "ui.review.apply"), 2);
}

#[test]
fn income_shows_its_effect_unless_there_is_none() {
    for (years, confirms) in [
        (
            json!([{"year":2023,"income":"1310.00","realized_gain_loss":"0.00"}]),
            true,
        ),
        (json!([]), false),
    ] {
        let mut rt = asking();
        press(&mut rt, "history-question-next");
        press(&mut rt, "history-answer-income-in");
        respond(&mut rt, "ui.review.cases", Ok(cases()));
        let args = respond(&mut rt, "ui.review.plan", Ok(plan(years)));
        assert_eq!(args["expected_input_version"], 7);
        assert_eq!(args["operations"][0]["kind"], "income");
        assert_eq!(sent(&rt, "ui.review.apply"), usize::from(!confirms));
        if confirms {
            press(&mut rt, "history-answer-apply");
        }
        // The undo takes back the edit the plan made, and no later one.
        let done = json!({"operations":[{"result":{"history_event_id":"e9"}}]});
        let args = respond(&mut rt, "ui.review.apply", Ok(done));
        assert_eq!(
            args["expected_scope"],
            json!({"workspace_id":"w","profile_id":"p"})
        );
        assert_eq!(current(&rt), "out");
        undo(&mut rt);
        let args = respond(&mut rt, "ui.transactions.history.revert", Ok(json!({})));
        assert_eq!(args["event"], "e9");
    }
}

#[test]
fn a_reread_keeps_the_card_until_the_payment_is_explained() {
    let mut rt = asking();
    press(&mut rt, "history-gap-next");
    rt.update(|a, _| a.txs.refreshing = true);
    tick(&mut rt);
    assert!(rt.find(CARD).is_some() && rt.find("history-plot").is_some());
    let alone = || json!({"match":null});
    rt.update(|a, _| page(a, rows(&[("sent", alone()), ("got", alone())]), false));
    tick(&mut rt);
    assert!(rt.find("history-answer-spend-sent").is_some());
    rt.update(|a, _| page(a, rows(&[("sent", json!({"question":false}))]), false));
    tick(&mut rt);
    assert!(!rt.state.txs.answers.showing());
}

#[test]
fn skipping_escape_and_privacy_leave_no_card_behind() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    press(&mut rt, "history-answer-skip-in");
    assert_eq!(current(&rt), "out");
    // From the last question back to the first.
    press(&mut rt, "history-answer-skip-out");
    assert_eq!(current(&rt), "in");
    rt.update(|a, tx| {
        let key = KeyEvent {
            key: Key::Escape,
            mods: Default::default(),
        };
        assert!(crate::transactions::on_key(a, &key, tx));
    });
    assert!(!rt.state.txs.answers.showing());
    press(&mut rt, "history-gap-next");
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    for key in [CARD, "history-question-next", "history-gap-next"] {
        assert!(rt.find(key).is_none(), "{key}");
    }
    tick(&mut rt);
    assert!(!rt.state.txs.answers.showing());
    assert_eq!(sent(&rt, UPDATE), 0);
}

#[test]
fn a_question_outside_the_loaded_dates_is_read_before_it_is_asked() {
    let mut rt = asking();
    let poll_calendar = |rt: &mut Runtime<App>| {
        rt.update(|a, _| {
            assert!(super::super::poll(a));
        });
    };
    rt.update(|a, _| begin_stream(a));
    poll_calendar(&mut rt);
    rt.update(|a, _| {
        let buckets: Vec<_> = (2000..=2026)
            .map(|y| json!({"slot":format!("{y}-01"),"count":if y==2000 {2} else {1},"gaps":0,"reviews":0,"questions":u8::from(y==2000)}))
            .collect();
        timeline_answer(a, json!({"snapshot":"s","scale":"month","buckets":buckets,"txs":[]}));
    });
    settle(&mut rt);
    press(&mut rt, "history-question-next");
    assert!(!rt.state.txs.answers.showing());
    let tx = |id: &str, question: bool| json!({"id":id,"account":"Vault","amountSat":100,"asset":"BTC","date":"2000-01-02 10:00","question":question});
    poll_calendar(&mut rt);
    rt.update(|a, _| {
        timeline_answer(a, json!({"snapshot":"s","scale":"month","txs":[tx("known",false)],"cells":[
            {"slot":"2000-01","lane":"Vault","count":2,"review":0,"firstQuestion":1,"id":"known"}]}));
    });
    tick(&mut rt);
    assert!(!rt.state.txs.answers.showing());
    poll_calendar(&mut rt);
    rt.update(|a, _| {
        timeline_answer(a, json!({"snapshot":"s","scale":"month","txs":[tx("known",false),tx("lost",true)],"events":[
            {"slot":"2000-01","lane":"Vault","pos":0,"id":"known","nextQuestion":1},
            {"slot":"2000-01","lane":"Vault","pos":1,"id":"lost"}]}));
    });
    tick(&mut rt);
    assert_eq!(current(&rt), "lost");
    press(&mut rt, "history-answer-buy-lost");
    let done = json!({"transaction_id":"lost","history_event_id":"e"});
    respond(&mut rt, UPDATE, Ok(done));
    assert!(!rt.state.txs.answers.showing());
    assert_eq!(rt.state.txs.timeline.index(&rt.state.txs).questions, 0);
    // The re-read replaces the calendar only once it can show the same dates.
    rt.update(|a, _| {
        page(a, rows(&[]), false);
        begin_stream(a);
        assert!(super::super::poll(a));
        let h = &a.txs.timeline;
        assert!(h.retained.is_some());
        assert_eq!(h.index(&a.txs).columns.len(), 27);
    });
}

/// A payout that never arrived, and one that came back over an unknown wallet.
fn with_gaps() -> Runtime<App> {
    let mut rt = asking();
    rt.update(|a, _| {
        let mut list = rows(&[]);
        list.as_array_mut().unwrap().extend([
            json!({"id":"buy","account":"Kraken","amountSat":9000000,"asset":"BTC","counter":"Kraken","type":"Buy","date":"2025-01-09 10:00","conf":1}),
            json!({"id":"gone","account":"Kraken","amountSat":-5000000,"asset":"BTC","type":"Withdrawal","date":"2025-01-12 10:00","conf":1,"question":true,"missing":true}),
            json!({"id":"away","account":"Sparrow","amountSat":-900000,"asset":"BTC","type":"Withdrawal","date":"2024-10-08 09:00","conf":1,"question":true}),
            json!({"id":"back","account":"Vault","amountSat":895000,"asset":"BTC","type":"Deposit","date":"2025-03-20 18:20","conf":1,"question":true}),
        ]);
        page(a, list, false);
        a.txs.list_key = "{}".into();
        paths::poll(a);
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "txs.timeline.paths")
            .expect("path read")
            .0
            .clone();
        drop_answers(a);
        let path = |out: &str, input: &str, asks: Value| {
            json!({"out_id":out,"in_id":input,"hops":2,"competing":true,"gap_id":format!("cg_{out}"),
                "difference_msat":"5000000","asks":asks,
                "out_at":"2024-10-08T09:00:00Z","in_at":"2025-03-20T18:20:00Z"})
        };
        answer(
            a,
            &id,
            "ui.transfers.list",
            json!({"input_version":7,"limited":false,"paths":[
                path("away", "back", json!("question")),
                // Settled already, and two ways to one receipt.
                path("told", "x", Value::Null),
                path("either", "same", json!("question")),
                path("or", "same", json!("question")),
            ]}),
        );
        a.pump();
        a.sent.clear();
    });
    settle(&mut rt);
    rt
}

/// The gaps of a selection too large to load, of which `missing` payments in
/// October 2024 are selected.
fn streamed(rt: &mut Runtime<App>, missing: usize) {
    rt.update(|a, _| {
        begin_stream(a);
        assert!(super::super::poll(a));
        let read = &a.sent.last().unwrap().1["timeline"];
        assert_eq!(read["detours"], json!(["away"]));
        timeline_answer(
            a,
            json!({"snapshot":"s","scale":"month","txs":[],"buckets":[
                {"slot":"2024-10","count":1,"gaps":0,"reviews":0,"questions":1,"missing":missing}]}),
        );
    });
}

#[test]
fn a_detour_outside_the_selection_is_no_gap() {
    let mut rt = with_gaps();
    streamed(&mut rt, 0);
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!(open_gaps(&rt.state.txs, index), (0, 0));
    settle(&mut rt);
    assert!(rt.find("history-gap-next").is_none());
}

#[test]
fn a_detour_outside_the_loaded_dates_is_read_before_it_is_asked() {
    let mut rt = with_gaps();
    streamed(&mut rt, 1);
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!(open_gaps(&rt.state.txs, index), (0, 1));
    settle(&mut rt);
    press(&mut rt, "history-gap-next");
    rt.update(|a, _| {
        assert!(super::super::poll(a));
        let row = json!({"id":"away","account":"Sparrow","amountSat":-900000,"asset":"BTC","date":"2024-10-08 09:00","question":true});
        timeline_answer(
            a,
            json!({"snapshot":"s","scale":"month","txs":[row],"cells":[
                {"slot":"2024-10","lane":"Sparrow","count":1,"review":0,"firstQuestion":0,"firstMissing":0,"id":"away"}]}),
        );
    });
    tick(&mut rt);
    assert_eq!(current(&rt), "away");
    assert!(rt.state.txs.answers.open.as_ref().unwrap().detour.is_some());
    // Its answer settles the question and the gap at once.
    rt.update(|a, _| {
        let h = &mut a.txs.timeline;
        let at = (h.selected.clone().unwrap(), h.scale);
        let c = h.calendar.as_mut().unwrap();
        c.answered("away", &at.0, 0, at.1, Goal::Missing);
        let index = c.index(at.1);
        assert_eq!((index.questions, index.missing), (0, 0));
        assert!(index.question_targets.is_empty() && index.missing_targets.is_empty());
    });
}

#[test]
fn missing_wallets_get_a_lane_and_one_button_leads_through_every_gap() {
    let mut rt = with_gaps();
    assert!(rt.find("history-lane-missing").is_some());
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!(open_gaps(&rt.state.txs, index), (1, 2));
    // The payout stands for its month, although a purchase came first.
    let keys: Vec<_> = rt
        .elements()
        .iter()
        .filter_map(|e| e.key.as_deref())
        .filter(|k| k.starts_with("history-void-"))
        .map(str::to_owned)
        .collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
    // The longer stay lies below, so that no arrow runs through its card.
    let mut cards: Vec<_> = keys.iter().map(|k| rt.presented(k).unwrap().0).collect();
    cards.sort_by(|a, b| a[2].total_cmp(&b[2]));
    assert!(cards[0][2] < cards[1][2] && cards[0][1] < cards[1][1]);
    let mut seen = vec![];
    for _ in 0..4 {
        press(&mut rt, "history-gap-next");
        seen.push(current(&rt).to_owned());
    }
    assert_eq!(seen, ["sent", "away", "gone", "sent"]);
    // The receipt at the other end opens the same question.
    rt.update(|a, _| {
        a.txs.answers.close();
    });
    settle(&mut rt);
    press(&mut rt, &keys[0]);
    assert!(["away", "gone"].contains(&current(&rt)));
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    assert!(rt.find("history-lane-missing").is_none());
}

#[test]
fn a_proven_detour_is_joined_with_its_cost_and_reopened_against_the_current_book() {
    joined_and_reopened(false);
}

#[test]
fn a_detour_joined_after_its_card_was_closed_can_still_be_undone() {
    joined_and_reopened(true);
}

fn joined_and_reopened(closed: bool) {
    let mut rt = with_gaps();
    rt.update(|a, _| {
        let slot = Slot::new("2024-10-08", super::super::Scale::Month);
        open(a, slot, "Sparrow", 0);
    });
    settle(&mut rt);
    press(&mut rt, "history-answer-bridge-away");
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    let args = respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    let ops = args["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert_eq!(
        (&ops[0]["action"], &ops[0]["gap_id"]),
        (&json!("create"), &json!("cg_away"))
    );
    assert_eq!(ops[1]["classification"], "network_fee");
    press(&mut rt, "history-answer-join-away");
    if closed {
        press(&mut rt, "history-answer-close");
    }
    respond(&mut rt, "ui.review.apply", Ok(json!({})));
    assert!(!rt.state.txs.answers.showing());
    undo(&mut rt);
    let args = respond(
        &mut rt,
        "ui.custody.review.plan",
        Ok(json!({"gap_id":"cg_away","input_version":12})),
    );
    assert_eq!(args["action"], "reopen");
    let args = respond(&mut rt, "ui.custody.review.apply", Ok(json!({})));
    assert_eq!(
        (&args["gap_id"], &args["expected_input_version"]),
        (&json!("cg_away"), &json!(12))
    );
}

#[test]
fn an_unarrived_payout_offers_no_shortcut_without_the_other_end() {
    let mut rt = with_gaps();
    rt.update(|a, _| {
        let slot = Slot::new("2025-01-12", super::super::Scale::Month);
        open(a, slot, "Kraken", 1);
    });
    settle(&mut rt);
    assert_eq!(current(&rt), "gone");
    assert!(rt.find("history-answer-bridge-gone").is_none());
    assert!(rt.find("history-answer-add-gone").is_some());
    press(&mut rt, "history-answer-spend-gone");
    let done = json!({"transaction_id":"gone","history_event_id":"e"});
    let args = respond(&mut rt, UPDATE, Ok(done));
    assert_eq!(args["kind"], "spend");
    let index = rt.state.txs.timeline.index(&rt.state.txs);
    assert_eq!(open_gaps(&rt.state.txs, index), (1, 1));
}
