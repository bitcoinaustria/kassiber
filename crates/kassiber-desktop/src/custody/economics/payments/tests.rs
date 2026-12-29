use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, answer_error, drop_answers, quiet_app},
};

fn app() -> App {
    let mut a = quiet_app();
    a.route = Route(crate::custody::route::PAYMENTS.into());
    a.reads.insert(
        "ui.profiles.snapshot".into(),
        Reply {
            kind: "ui.profiles.snapshot".into(),
            data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        },
    );
    a.onboarding.identity = Some(Default::default());
    crate::custody::poll(&mut a, &mut Tx::default());
    a
}

/// A statement of three payments with trades, read into the page.
fn listed() -> App {
    let mut a = app();
    change(&mut a, |p| p.file = Some("/private/statement.csv".into()));
    assert!(poll(&mut a));
    respond(&mut a, STATEMENT, super::super::scenes::statement());
    a
}

fn asked(a: &App, kind: &str) -> Vec<Value> {
    let sent = a.sent.iter().filter(|(k, _)| k == kind);
    sent.map(|(_, args)| args.clone()).collect()
}

fn waiting(a: &App, kind: &str) -> String {
    let mut found = a.pending.iter().filter(|(_, (_, k, _))| k == kind);
    found.next().unwrap().0.clone()
}

fn respond(a: &mut App, kind: &str, data: Value) {
    let id = waiting(a, kind);
    drop_answers(a);
    answer(a, &id, kind, data);
    a.pump();
}

fn fail(a: &mut App, kind: &str, code: &str) {
    let id = waiting(a, kind);
    drop_answers(a);
    answer_error(a, &id, json!({"code":code,"message":"No answer"}));
    a.pump();
}

fn all(a: &App) -> Vec<Trade> {
    trades(a.custody.payments.data.as_ref().unwrap())
}

fn artifact(a: &App) -> Value {
    let args = asked(a, "ui.review.plan").pop().unwrap();
    let effects =
        json!({"entries_count":1,"quarantine_count":0,"report_ready":true,"quarantines":[]});
    json!({"schema_version":1,"workspace_id":"w","profile_id":"p","digest":"a".repeat(64),
        "base_input_version":args["expected_input_version"],"operations":args["operations"],
        "before":effects,"after":effects})
}

/// The two ordinary trades, ticked, approved and sent to be booked.
fn booking() -> App {
    let mut a = listed();
    let some: Vec<_> = all(&a).into_iter().filter(|t| !t.alone()).collect();
    a.custody.payments.picked = some.iter().map(|t| t.operation().clone()).collect();
    prepare(&mut a, some);
    let plan = artifact(&a);
    respond(&mut a, "ui.review.plan", plan);
    book(&mut a);
    assert!(a.custody.payments.plan.as_ref().unwrap().applying);
    a
}

fn refresh(a: &mut App) {
    a.book_generation += 1;
    crate::custody::poll(a, &mut Tx::default());
}

fn page(a: App, width: f32) -> Vec<rune::ElementInfo> {
    crate::ui::oneline::probe::elements(width, move || {
        let (tk, marks) = (Tk::new(true, 1.), AssetMarks { app: &a, scale: 1. });
        let p = &a.custody.payments;
        match &p.plan {
            Some(plan) => super::approval(&tk, marks, p, plan, width),
            None => super::listed(&tk, marks, p, all(&a), width),
        }
    })
}

#[test]
fn nothing_is_ticked_and_every_trade_names_its_payer_wallet_and_both_days() {
    for approval in [false, true] {
        let mut a = listed();
        assert!(a.custody.payments.picked.is_empty());
        if approval {
            let trades = all(&a);
            prepare(&mut a, trades);
        }
        let items = page(a, 1100.);
        let has = |want: &str| items.iter().any(|e| e.text.as_deref() == Some(want));
        for want in [
            "Alice Example",
            &tr("review:payments.paid", &[("date", &date("2026-03-03"))]),
            &format!("Savings · {}", date("2026-03-02")),
            &count("rivals", 1),
        ] {
            assert!(has(want), "{want}");
        }
        // A doubtful trade offers its own check instead of a tick.
        let keys = |prefix: &str| {
            let named = items.iter().filter_map(|e| e.key.as_deref());
            named.filter(|k| k.starts_with(prefix)).count()
        };
        let named = |e: &&rune::ElementInfo| {
            e.label
                .as_deref()
                .is_some_and(|l| l.contains("Alice Example, "))
        };
        assert_eq!(items.iter().filter(named).count(), usize::from(!approval));
        let expected = if approval { (0, 0) } else { (2, 1) };
        assert_eq!((keys("payments-pick-"), keys("payments-check-")), expected);
    }
}

#[test]
fn a_refresh_reads_again_and_keeps_the_file_the_page_and_the_ticks() {
    let mut a = listed();
    let op = all(&a)[0].operation().clone();
    a.custody.payments.picked = vec![op.clone()];
    refresh(&mut a);
    let questions = asked(&a, STATEMENT);
    assert_eq!(questions.len(), 2);
    assert_eq!(questions[0], questions[1]);
    // The rows stay on the screen while they are read again.
    assert!(a.custody.payments.data.is_some());
    respond(&mut a, STATEMENT, super::super::scenes::statement());
    assert_eq!(a.custody.payments.picked, [op]);
    // One failed refresh takes nothing away.
    refresh(&mut a);
    fail(&mut a, STATEMENT, "daemon_timeout");
    let p = &a.custody.payments;
    assert!(p.data.is_some() && p.picked.len() == 1 && p.unread.is_some());
    // A trade that is gone cannot stay ticked.
    refresh(&mut a);
    let mut fewer = super::super::scenes::statement();
    fewer["rows"].as_array_mut().unwrap().remove(0);
    respond(&mut a, STATEMENT, fewer);
    let p = &a.custody.payments;
    assert!(p.picked.is_empty() && p.unread.is_none());
}

#[test]
fn a_typed_payment_is_asked_when_complete_and_survives_a_refresh() {
    let mut a = app();
    change(&mut a, |p| p.source = Source::Typed);
    a.custody.payments.amount = TextEdit::new("1,000.50");
    poll(&mut a);
    assert!(asked(&a, PAYMENT).is_empty());
    change(&mut a, |p| p.date = "2026-03-03".into());
    refresh(&mut a);
    refresh(&mut a);
    assert_eq!(a.custody.payments.amount.text, "1,000.50");
    let last = asked(&a, PAYMENT).pop().unwrap();
    assert_eq!(last["payments"][0]["amount"], "-1000.50");
    assert_eq!(last["payments"][0]["booking_date"], "2026-03-03");
    change(&mut a, |p| p.sold = true);
    poll(&mut a);
    let last = asked(&a, PAYMENT).pop().unwrap();
    assert_eq!(last["payments"][0]["amount"], "1000.50");
}

#[test]
fn a_refresh_during_the_booking_still_reports_it_and_reads_the_rest() {
    let mut a = booking();
    let read = asked(&a, STATEMENT).len();
    refresh(&mut a);
    assert_eq!(asked(&a, STATEMENT).len(), read);
    respond(&mut a, "ui.review.apply", json!({"status":"verified"}));
    let p = &a.custody.payments;
    assert_eq!(p.booked, 2);
    assert!(p.plan.is_none() && p.picked.is_empty() && p.file.is_some());
    assert!(a.custody.refresh_at.is_some());
    poll(&mut a);
    assert_eq!(asked(&a, STATEMENT).len(), read + 1);
}

#[test]
fn a_booking_that_ends_after_leaving_refreshes_the_book_and_keeps_nothing() {
    for leave in [true, false] {
        let mut a = booking();
        if leave {
            forget(&mut a);
            a.route = Route("/transactions".into());
        } else {
            a.prefs.privacy = Privacy::HideAll;
        }
        poll(&mut a);
        assert!(a.custody.payments.file.is_none());
        respond(&mut a, "ui.review.apply", json!({"status":"verified"}));
        assert!(a.custody.refresh_at.is_some());
        assert!(a.custody.payments.plan.is_none());
        assert_eq!(a.custody.payments.booked, 0);
    }
}

#[test]
fn a_failed_booking_is_repeated_under_the_same_key() {
    let mut a = booking();
    fail(&mut a, "ui.review.apply", "daemon_timeout");
    assert!(a.custody.payments.error.is_some());
    book(&mut a);
    let sent = asked(&a, "ui.review.apply");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent.first(), sent.last());
    assert!(!a.custody.payments.stale);
}

/// The book moved on after the user approved: the same trades are shown again in the book as it
/// is, and wait for a new yes. A trade that is gone needs the user.
#[test]
fn a_booking_the_book_moved_under_is_shown_again_and_waits_for_a_new_press() {
    for gone in [false, true] {
        let mut a = booking();
        let trades = a.custody.payments.plan.as_ref().unwrap().trades.len();
        fail(&mut a, "ui.review.apply", "review_plan_stale");
        poll(&mut a);
        let mut newer = super::super::scenes::statement();
        newer["input_version"] = json!(8);
        if gone {
            newer["rows"] = json!([]);
        }
        respond(&mut a, STATEMENT, newer);
        assert_eq!(a.custody.payments.error.is_some(), gone);
        assert_eq!(a.custody.payments.plan.is_none(), gone);
        if !gone {
            let plan = artifact(&a);
            assert_eq!(plan["base_input_version"], 8);
            respond(&mut a, "ui.review.plan", plan);
            let p = &a.custody.payments;
            assert_eq!(p.plan.as_ref().unwrap().trades.len(), trades);
            assert!(p.moved.replaced && !p.plan.as_ref().unwrap().applying);
        }
        assert_eq!(asked(&a, "ui.review.apply").len(), 1, "only the user books");
    }
}

#[test]
fn an_approval_is_made_again_when_the_book_changed_and_the_ticks_stay() {
    let mut a = listed();
    let trade = all(&a).remove(0);
    a.custody.payments.picked = vec![trade.operation().clone()];
    prepare(&mut a, vec![trade]);
    let plan = artifact(&a);
    // A refresh may also arrive before the preview does.
    let same = super::super::scenes::statement();
    refresh(&mut a);
    respond(&mut a, STATEMENT, same.clone());
    respond(&mut a, "ui.review.plan", plan);
    assert!(a.custody.payments.plan.as_ref().unwrap().artifact.is_some());
    refresh(&mut a);
    respond(&mut a, STATEMENT, same.clone());
    assert!(a.custody.payments.plan.is_some());
    refresh(&mut a);
    let mut newer = same;
    newer["input_version"] = json!(8);
    respond(&mut a, STATEMENT, newer);
    let p = &a.custody.payments;
    let plan = p.plan.as_ref().unwrap();
    assert!(plan.artifact.is_none() && plan.version == 8 && p.error.is_none());
    assert_eq!(p.picked.len(), 1);
}

#[test]
fn a_repaired_file_of_the_same_name_is_read_again() {
    let mut a = app();
    for read in 1..=2 {
        // What the file dialog does with its answer.
        picked(&mut a, "/private/statement.csv".into());
        poll(&mut a);
        assert_eq!(asked(&a, STATEMENT).len(), read);
        fail(&mut a, STATEMENT, "validation");
        assert!(a.custody.payments.unread.is_some());
    }
}

#[test]
fn a_payment_that_many_movements_fit_shows_their_number_instead() {
    let mut a = listed();
    let row = &mut a.custody.payments.data.as_mut().unwrap()["rows"][2];
    row["candidates"] = json!(11);
    row["movements"] = Value::Array(vec![row["movements"][0].clone(); 11]);
    assert_eq!(all(&a).len(), 2);
    let items = page(a, 1100.);
    let has = |want: String| items.iter().any(|e| e.text.as_ref() == Some(&want));
    assert!(has(count("crowded", 11)) && has(amount("500", "EUR")));
}

#[test]
fn ticks_come_before_the_next_page() {
    for ticked in [false, true] {
        let mut a = listed();
        if ticked {
            a.custody.payments.picked = vec![all(&a)[0].operation().clone()];
        }
        let items = crate::ui::oneline::probe::elements(700., move || {
            let p = &a.custody.payments;
            pages(&Tk::new(true, 1.), p, p.data.as_ref().unwrap())
        });
        let next = items
            .iter()
            .find(|e| e.key.as_deref() == Some("payments-page-true"));
        assert_eq!(next.unwrap().focusable, !ticked);
        let told = items.iter().any(|e| e.text == Some(txt("ticksFirst")));
        assert_eq!(told, ticked);
    }
}

#[test]
fn a_long_statement_goes_on_and_hiding_amounts_or_leaving_forgets_it() {
    let mut a = listed();
    a.custody.payments.picked = vec![all(&a)[0].operation().clone()];
    a.custody.payments.starts.push(1000);
    poll(&mut a);
    assert_eq!(asked(&a, STATEMENT).pop().unwrap()["offset"], 1000);
    let p = &a.custody.payments;
    assert!(p.picked.is_empty() && p.data.is_none());
    // The answer names people. It stays out of the read cache and the address.
    respond(&mut a, STATEMENT, super::super::scenes::statement());
    assert!(a.read(STATEMENT).is_none());
    a.navigate("/transfers?section=payments&amount=1000");
    assert_eq!(a.route.0, crate::custody::route::HOME);
    for hide in [Privacy::HideAmounts, Privacy::HideAll] {
        let mut a = listed();
        a.prefs.privacy = hide;
        poll(&mut a);
        let p = &a.custody.payments;
        assert!(p.file.is_none() && p.data.is_none());
    }
    let mut a = listed();
    crate::custody::on_leave(&mut a);
    assert!(a.custody.payments.file.is_none());
}
