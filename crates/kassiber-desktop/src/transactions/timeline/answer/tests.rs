use super::super::tests::{begin_stream, page, press, scene, settle, timeline_answer};
use super::*;
use crate::app::Privacy;
use crate::app::tests::{answer, answer_error, drop_answers};
use crate::i18n::Lang;
use rune::{Key, KeyEvent, Runtime};

fn rows(answered: &[&str]) -> Value {
    let open = |id: &str| !answered.contains(&id);
    json!([
        {"id":"in","account":"Vault","amountSat":5100000,"asset":"BTC","type":"Deposit","date":"2023-04-20 14:20","conf":1,"question":open("in")},
        {"id":"out","account":"Phoenix","amountSat":-240000,"asset":"BTC","type":"Withdrawal","date":"2024-11-22 18:05","conf":1,"question":open("out")},
        {"id":"shop","account":"Phoenix","amountSat":-30000,"asset":"BTC","counter":"Café","type":"Spend","date":"2025-03-02 09:15","conf":1}
    ])
}

fn asking() -> Runtime<App> {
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
fn respond(rt: &mut Runtime<App>, kind: &str, data: Result<Value, Value>) -> Value {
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

const UPDATE: &str = "ui.transactions.metadata.update";

#[test]
fn an_answer_saves_one_edit_moves_on_and_can_be_undone() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    assert_eq!(rt.state.txs.answers.open.as_ref().unwrap().row.id, "in");
    assert!(rt.find(CARD).is_some());
    rt.update(|a, _| *edit(a) = TextEdit::new(" Kraken "));
    press(&mut rt, "history-answer-buy-in");
    // A second press while saving sends nothing.
    rt.update(|a, _| choose(a, "buy"));
    let sent = |rt: &Runtime<App>| rt.state.sent.iter().filter(|(k, _)| k == UPDATE).count();
    assert_eq!(sent(&rt), 1);
    let args = respond(
        &mut rt,
        UPDATE,
        Ok(json!({"transaction_id":"in","history_event_id":"e1"})),
    );
    assert_eq!(
        args,
        json!({"transaction":"in","kind":"buy","note":"Kraken",
            "expected_scope":{"workspace_id":"w","profile_id":"p"}})
    );
    // The next question is asked and the answered payment names its source.
    assert_eq!(rt.state.txs.answers.open.as_ref().unwrap().row.id, "out");
    assert_eq!(rt.state.txs.timeline.index(&rt.state.txs).questions, 1);
    assert_eq!(rt.state.txs.rows[0].counterparty, "Kraken");
    assert_eq!(names(&rt.state, Flow::Incoming), ["Kraken"]);
    assert!(names(&rt.state, Flow::Outgoing).is_empty());
    assert!(rt.find("history-answer-spend-out").is_some());
    assert!(rt.find("history-answer-buy-out").is_none());
    let toast = rt
        .state
        .toasts
        .iter()
        .find(|t| t.key == Some("tx-answer"))
        .unwrap();
    let undo = toast.actions[0].run.clone();
    rt.update(|a, _| undo(a));
    let args = respond(
        &mut rt,
        "ui.transactions.history.revert",
        Ok(json!({"updated":true})),
    );
    assert_eq!(args["event"], "e1");
    assert_eq!(args["require_current"], true);
    assert!(args.get("field").is_none());
}

#[test]
fn a_failed_save_keeps_the_question_and_the_typed_name() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    rt.update(|a, _| *edit(a) = TextEdit::new("Bisq"));
    press(&mut rt, "history-answer-buy-in");
    respond(
        &mut rt,
        UPDATE,
        Err(json!({"code":"locked","message":"busy"})),
    );
    let q = rt.state.txs.answers.open.as_ref().unwrap();
    assert_eq!(
        (q.row.id.as_str(), rt.state.txs.answers.name.text.as_str()),
        ("in", "Bisq")
    );
    assert_eq!(q.error.as_deref(), Some("busy"));
    assert!(rt.state.txs.rows[0].question);
    assert!(rt.state.toasts.iter().all(|t| t.key != Some("tx-answer")));
}

fn plan(years: Value) -> Value {
    json!({"artifact":{"workspace_id":"w","profile_id":"p","base_input_version":7,
        "before":{"accounting_totals":[],"quarantines":[]},
        "after":{"accounting_totals":[],"quarantines":[]},
        "delta":{"years":years}}})
}

#[test]
fn income_shows_its_effect_before_it_is_applied() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    press(&mut rt, "history-answer-income-in");
    let cases =
        json!({"workspace_id":"w","profile_id":"p","input_version":7,"fiat_currency":"EUR"});
    respond(&mut rt, "ui.review.cases", Ok(cases));
    let years = json!([{"year":2023,"income":"1310.00","realized_gain_loss":"0.00"}]);
    let args = respond(&mut rt, "ui.review.plan", Ok(plan(years)));
    assert_eq!(args["expected_input_version"], 7);
    assert_eq!(args["operations"][0]["kind"], "income");
    assert!(rt.state.sent.iter().all(|(k, _)| k != "ui.review.apply"));
    press(&mut rt, "history-answer-apply");
    let args = respond(&mut rt, "ui.review.apply", Ok(json!({})));
    assert_eq!(
        args["expected_scope"],
        json!({"workspace_id":"w","profile_id":"p"})
    );
    // The undo needs the edit the plan made.
    let args = respond(
        &mut rt,
        "ui.transactions.history",
        Ok(json!({"events":[{"id":"e9"}]})),
    );
    assert_eq!(args["field"], "kind");
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.key == Some("tx-answer") && t.actions.len() == 1)
    );
    assert_eq!(rt.state.txs.answers.open.as_ref().unwrap().row.id, "out");
}

#[test]
fn income_without_an_effect_needs_no_second_press() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    press(&mut rt, "history-answer-income-in");
    let cases = json!({"workspace_id":"w","profile_id":"p","input_version":7});
    respond(&mut rt, "ui.review.cases", Ok(cases));
    respond(&mut rt, "ui.review.plan", Ok(plan(json!([]))));
    assert!(rt.state.sent.iter().any(|(k, _)| k == "ui.review.apply"));
}

#[test]
fn a_reread_keeps_the_board_and_the_card_until_the_payment_is_explained() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    rt.update(|a, _| {
        *edit(a) = TextEdit::new("Kra");
        a.txs.refreshing = true;
    });
    tick(&mut rt);
    assert!(rt.find(CARD).is_some() && rt.find("history-plot").is_some());
    rt.update(|a, _| page(a, rows(&["out"]), false));
    tick(&mut rt);
    assert_eq!(rt.state.txs.answers.name.text, "Kra");
    rt.update(|a, _| page(a, rows(&["in"]), false));
    tick(&mut rt);
    assert!(!rt.state.txs.answers.showing());
}

#[test]
fn skipping_escape_and_privacy_leave_no_card_behind() {
    let mut rt = asking();
    press(&mut rt, "history-question-next");
    press(&mut rt, "history-answer-skip-in");
    assert_eq!(rt.state.txs.answers.open.as_ref().unwrap().row.id, "out");
    // From the last question back to the first.
    press(&mut rt, "history-answer-skip-out");
    assert_eq!(rt.state.txs.answers.open.as_ref().unwrap().row.id, "in");
    rt.update(|a, tx| {
        let key = KeyEvent {
            key: Key::Escape,
            mods: Default::default(),
        };
        assert!(crate::transactions::on_key(a, &key, tx));
    });
    assert!(!rt.state.txs.answers.showing());
    press(&mut rt, "history-question-next");
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    settle(&mut rt);
    assert!(rt.find(CARD).is_none() && rt.find("history-question-next").is_none());
    tick(&mut rt);
    assert!(!rt.state.txs.answers.showing());
    assert!(rt.state.sent.iter().all(|(k, _)| k != UPDATE));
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
    assert_eq!(rt.state.txs.answers.open.as_ref().unwrap().row.id, "lost");
    press(&mut rt, "history-answer-buy-lost");
    respond(
        &mut rt,
        UPDATE,
        Ok(json!({"transaction_id":"lost","history_event_id":"e"})),
    );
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
