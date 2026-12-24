use super::super::tests::{asking, cases, plan as planned, respond, rows, sent, undo};
use super::*;
use crate::transactions::timeline::tests::{page, press, settle};
use rune::Runtime;

/// The card of a payment that left Vault, with its choices open.
fn payment() -> Runtime<App> {
    let mut rt = asking();
    rt.update(|a, _| {
        let change = json!({"match":null, "explorerId":"ab".repeat(32)});
        let list = rows(&[("sent", change), ("got", json!({"match":null}))]);
        page(a, list, false);
        a.sent.clear();
    });
    settle(&mut rt);
    rt.update(|a, _| {
        let slot = Slot::new("2024-09-12", super::super::super::Scale::Month);
        super::super::open(a, slot, "Vault", 0);
    });
    settle(&mut rt);
    rt
}

fn server(hops: i64) -> Value {
    json!({"plan_id":"p1","max_hops":hops,"server":{"host":"node.example","wallet_syncs_here":false}})
}

fn found(status: &str, more: Value) -> Value {
    let mut found = json!({"status":status,"whole":false,"max_hops":3,"furthest_hops":6,"returned":[],
        "resting":[],"stopped":[],"returned_sat":0,"resting_sat":0,"moved_on_sat":0,"fee_sat":0});
    for (key, value) in more.as_object().unwrap() {
        found[key] = value.clone();
    }
    found
}

fn says(rt: &Runtime<App>, text: &str) -> bool {
    let mut all = rt.elements().into_iter().filter_map(|e| e.text);
    all.any(|said| said.contains(text))
}

fn says_label(rt: &Runtime<App>, text: &str) -> bool {
    let mut all = rt.elements().into_iter().filter_map(|e| e.label);
    all.any(|said| said.contains(text))
}

fn receipt(status: &str, result: Value) -> Value {
    json!({"job_id":"j1","status":status,"progress":{},"result":result,"error_code":null})
}

/// The lookup runs in the core. The card asks for its answer after a while.
fn finish(rt: &mut Runtime<App>, result: Value) -> Value {
    let args = respond(rt, START, Ok(receipt("running", Value::Null)));
    later(rt);
    respond(rt, JOB, Ok(receipt("completed", result)));
    args
}

fn later(rt: &mut Runtime<App>) {
    rt.update(|a, tx| {
        a.clock += 1.;
        super::super::poll(a, tx);
    });
    settle(rt);
}

/// Goes as far as the server's answer.
fn followed(answer: Value) -> Runtime<App> {
    let mut rt = payment();
    press(&mut rt, "history-answer-follow-sent");
    respond(&mut rt, PLAN, Ok(server(3)));
    press(&mut rt, "history-follow-look-sent");
    finish(&mut rt, answer);
    rt
}

#[test]
fn the_server_is_named_and_asked_only_after_the_press() {
    let mut rt = payment();
    press(&mut rt, "history-answer-follow-sent");
    let args = respond(&mut rt, PLAN, Ok(server(3)));
    assert_eq!(args["transaction"], "sent");
    assert!(args["expected_scope"].is_object() && args.get("max_hops").is_none());
    assert!(says(&rt, "node.example") && says(&rt, "keinen eigenen Server"));
    assert_eq!(sent(&rt, START), 0);
    // Going back leaves it at that.
    press(&mut rt, "history-answer-back");
    assert!(rt.find("history-answer-spend-sent").is_some());
    assert_eq!(sent(&rt, START), 0);
    press(&mut rt, "history-answer-follow-sent");
    respond(&mut rt, PLAN, Ok(server(3)));
    press(&mut rt, "history-follow-look-sent");
    // One press asks once.
    rt.update(|a, _| look(a));
    assert_eq!(sent(&rt, START), 1);
    let args = finish(&mut rt, found("resting", json!({})));
    assert_eq!(
        (&args["plan_id"], &args["max_hops"]),
        (&json!("p1"), &json!(3))
    );
}

#[test]
fn a_payment_that_came_back_whole_is_joined_and_undone() {
    let back = json!({"whole":true,"returned_sat":3390000,"fee_sat":10000,
        "returned":[{"id":"got","account":"Sparrow","occurredAt":"2025-01-12T10:00:00Z","amountSat":3390000,"hops":2,"mixed":false}]});
    let mut rt = followed(found("returned", back));
    respond(&mut rt, "ui.review.cases", Ok(cases()));
    let years = json!([{"year":2024,"income":"0","realized_gain_loss":"-897.52","estimated_tax_eur_cents":-24682}]);
    let args = respond(&mut rt, "ui.review.plan", Ok(planned(years)));
    let op = &args["operations"][0];
    assert_eq!(
        (
            &op["out_transaction_id"],
            &op["in_transaction_id"],
            &op["residual"]
        ),
        (&json!("sent"), &json!("got"), &json!("network_fee"))
    );
    assert!(says(&rt, "Alles kam zu dir zurück") && says(&rt, "0,0001 BTC"));
    press(&mut rt, "history-follow-join-sent");
    let done = json!({"operations":[{"result":{"pair_id":"pair-1"}}]});
    respond(&mut rt, "ui.review.apply", Ok(done));
    // While another Undo is under way, this one waits for a second press.
    rt.update(|a, _| {
        let ticket = a.send_ticket("ui.transfers.unpair", json!({}), "other");
        a.txs.answers.undoing = Some((ticket, vec![]));
    });
    undo(&mut rt);
    assert_eq!(sent(&rt, "ui.transfers.unpair"), 1);
    rt.update(|a, _| a.txs.answers.undoing = None);
    undo(&mut rt);
    let args = respond(&mut rt, "ui.transfers.unpair", Ok(json!({})));
    assert_eq!(args["pair_id"], "pair-1");
}

#[test]
fn a_part_that_came_back_is_never_joined_as_the_whole() {
    let address = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
    let part = json!({"returned_sat":3000000,"resting_sat":390000,
        "returned":[{"id":"got","account":"Sparrow","occurredAt":"2025-01-12T10:00:00Z","amountSat":3000000,"hops":1,"mixed":false}],
        "resting":[{"address":address,"amountSat":390000,"hops":1,"mixed":false}],"addresses":[address,"1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2"]});
    let mut rt = followed(found("returned", part));
    assert_eq!(sent(&rt, "ui.review.cases"), 0);
    assert!(rt.find("history-follow-join-sent").is_none());
    assert!(says(
        &rt,
        "0,0039 BTC liegen noch auf einer anderen Adresse"
    ));
    // The missing wallet starts with every address on the way. The one the
    // rest sits on alone would leave the payment itself unexplained.
    assert!(says_label(&rt, "2 Adressen vom Weg"));
    press(&mut rt, "history-follow-add-sent");
    assert!(rt.state.ov.add_open && !rt.state.txs.answers.showing());
    assert_eq!(rt.state.ov.add_selected, Some("address-list"));
    // The form shows addresses in groups of four, so the gaps do not count.
    assert!(rt.elements().into_iter().any(|e| {
        [e.text, e.label].into_iter().flatten().any(|s| {
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            s.contains(address) && s.contains("1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2")
        })
    }));
}

#[test]
fn nothing_found_offers_a_further_look_that_names_the_server_again() {
    let mut rt = followed(found(
        "moved_on",
        json!({"stopped":["hops","many_people"],"moved_on_sat":3400000}),
    ));
    assert!(
        says(&rt, "Nichts kam zurück")
            && says(&rt, "Sammelzahlung")
            && says(&rt, "3 Schritte weiter")
    );
    press(&mut rt, "history-follow-more-sent");
    let args = respond(&mut rt, PLAN, Ok(server(6)));
    assert_eq!(args["max_hops"], 6);
    assert_eq!(sent(&rt, START), 1);
    press(&mut rt, "history-follow-look-sent");
    let mut last = found("moved_on", json!({"stopped":["hops"]}));
    last["max_hops"] = json!(6);
    finish(&mut rt, last);
    assert!(rt.find("history-follow-more-sent").is_none());
    // It was a payment after all.
    press(&mut rt, "history-follow-spend-sent");
    let args = respond(
        &mut rt,
        "ui.transactions.metadata.update",
        Ok(json!({"history_event_id":"e1"})),
    );
    assert_eq!(args["kind"], "spend");
}

#[test]
fn a_refusal_says_what_is_missing_and_keeps_the_question() {
    let mut rt = payment();
    press(&mut rt, "history-answer-follow-sent");
    let error = json!({"code":"follow_unavailable","message":"x","details":{"reason":"no_server"}});
    respond(&mut rt, PLAN, Err(error));
    assert!(says(&rt, "kein passender Bitcoin-Server"));
    assert!(rt.find("history-answer-spend-sent").is_some());
    press(&mut rt, "history-answer-follow-sent");
    respond(&mut rt, PLAN, Ok(server(3)));
    press(&mut rt, "history-follow-look-sent");
    let refused = json!({"status":"refused","code":"network_egress_disabled","reason":null});
    finish(&mut rt, refused);
    // Offline can be turned off, so the same button works afterwards.
    assert!(says(&rt, "Kassiber ist offline"));
    assert!(rt.find("history-follow-look-sent").is_some());
}

#[test]
fn only_sent_bitcoin_with_a_transaction_can_be_followed() {
    let mut rt = asking();
    // `out` names no transaction, and `in` was received.
    for (day, wallet, id) in [
        ("2024-11-22", "Phoenix", "out"),
        ("2023-04-20", "Vault", "in"),
    ] {
        rt.update(|a, _| {
            let slot = Slot::new(day, super::super::super::Scale::Month);
            super::super::open(a, slot, wallet, 0);
        });
        settle(&mut rt);
        assert!(rt.state.txs.answers.showing());
        assert!(rt.find(&format!("history-answer-follow-{id}")).is_none());
    }
}

#[test]
fn a_running_lookup_can_be_stopped_and_asks_again_only_after_a_press() {
    let mut rt = payment();
    press(&mut rt, "history-answer-follow-sent");
    respond(&mut rt, PLAN, Ok(server(3)));
    press(&mut rt, "history-follow-look-sent");
    respond(&mut rt, START, Ok(receipt("running", Value::Null)));
    assert!(says(&rt, "Sucht"));
    // It is asked about now and then, not with every frame.
    rt.update(|a, tx| {
        super::super::poll(a, tx);
    });
    assert_eq!(sent(&rt, JOB), 0);
    later(&mut rt);
    respond(&mut rt, JOB, Ok(receipt("running", Value::Null)));
    press(&mut rt, "history-follow-cancel");
    assert_eq!(sent(&rt, CANCEL), 1);
    assert!(!says(&rt, "Sucht"));
    later(&mut rt);
    assert_eq!((sent(&rt, JOB), sent(&rt, START)), (1, 1));
    press(&mut rt, "history-follow-look-sent");
    assert_eq!(sent(&rt, START), 2);
}

#[test]
fn going_back_before_the_lookup_starts_is_not_undone_by_its_answer() {
    let mut rt = payment();
    press(&mut rt, "history-answer-follow-sent");
    respond(&mut rt, PLAN, Ok(server(3)));
    press(&mut rt, "history-follow-look-sent");
    press(&mut rt, "history-answer-back");
    let back = json!({"whole":true,"returned_sat":3390000,"fee_sat":10000,
        "returned":[{"id":"got","account":"Sparrow","occurredAt":"2025-01-12T10:00:00Z","amountSat":3390000,"hops":2,"mixed":false}]});
    let answer = receipt("completed", found("returned", back));
    respond(&mut rt, START, Ok(answer));
    let q = rt.state.txs.answers.open.as_ref().unwrap();
    assert!(matches!(q.step, Step::Ask));
    assert_eq!(sent(&rt, "ui.review.plan"), 0);
}

#[test]
fn a_kept_answer_is_shown_without_the_server_until_a_new_look_is_asked_for() {
    let address = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
    let rest = json!({"resting_sat":3400000,"looked_up_at":"2026-12-23T08:00:00Z","addresses":[address],
        "resting":[{"address":address,"amountSat":3400000,"hops":0,"mixed":false}]});
    let mut plan = server(3);
    plan["last"] = found("resting", rest);
    let mut rt = payment();
    press(&mut rt, "history-answer-follow-sent");
    respond(&mut rt, PLAN, Ok(plan.clone()));
    assert!(says(&rt, "Die Coins liegen noch dort"));
    assert!(says_label(&rt, "Zuletzt nachgesehen am 23. Dez. 2026"));
    press(&mut rt, "history-follow-anew-sent");
    let args = respond(&mut rt, PLAN, Ok(plan));
    // As far as the kept one went, and it names the server first.
    assert_eq!(args["max_hops"], 3);
    assert!(says(&rt, "node.example"));
    assert_eq!(sent(&rt, START), 0);
}
