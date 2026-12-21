use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, inject_ticket, quiet_app},
};
fn app() -> App {
    let mut a = quiet_app();
    a.route = Route(ROUTE.into());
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
    assert!(poll(&mut a));
    a
}
fn pending(a: &mut App, kind: &str, key: &'static str) -> String {
    let (id, ticket) = inject_ticket(a, kind, key);
    let p = a.review.payments.as_mut().unwrap();
    p.bind();
    p.pending = Some(ticket);
    p.result = None;
    id
}
#[test]
fn estimate_has_no_payment_and_changing_the_date_invalidates_it() {
    let mut a = app();
    choose(&mut a, Source::Estimate);
    let p = edit(&mut a);
    p.booking = TextEdit::new("2025-03-08");
    p.radius = Some(31);
    assert_eq!(
        estimate_args(p, "sell"),
        json!({"booking_date":"2025-03-08","currency":"EUR","estimate":"sell","days":31})
    );
    let stale = pending(&mut a, COMPARE, SEARCH);
    edit(&mut a).booking = TextEdit::new("2025-03-09");
    answer(
        &mut a,
        &stale,
        COMPARE,
        json!({"advisory_only":true,"candidate_count":1}),
    );
    a.pump();
    assert!(current(&a).unwrap().result.is_none());
}

fn respond(a: &mut App, kind: &str, data: Value) {
    let id = a
        .pending
        .iter()
        .find(|(_, (_, k, _))| k == kind)
        .unwrap()
        .0
        .clone();
    crate::app::tests::drop_answers(a);
    answer(a, &id, kind, data);
    a.pump();
}

#[test]
fn statement_compares_every_row_once_and_only_selects_unique_offers() {
    let mut a = app();
    a.onboarding.identity = Some(Default::default());
    let (mut rows, batch) = sample_batch();
    rows[0]["remittance"] = json!("private");
    open_statement(&mut a, &rows);
    let payments = a
        .sent
        .iter()
        .filter(|(k, _)| k == COMPARE)
        .collect::<Vec<_>>();
    assert_eq!(payments.len(), 1);
    assert_eq!(
        payments[0].1["payments"].as_array().unwrap().len(),
        rows.as_array().unwrap().len()
    );
    assert!(!payments[0].1.to_string().contains("private"));
    respond(&mut a, COMPARE, batch);
    let p = current(&a).unwrap();
    assert_eq!(p.checked, BTreeSet::from([0, 2, 4, 5]));
    assert!(p.result.is_none() && p.plan.is_none());
    assert!(a.provenance.sof.case.is_none());
    compare_line(&mut a, 1);
    clear_result(&mut a);
    respond(
        &mut a,
        COMPARE,
        json!({"advisory_only":true,"candidate_count":1}),
    );
    assert!(current(&a).unwrap().result.is_none());
    assert_eq!(current(&a).unwrap().checked.len(), 4);
    assert!(a.read(COMPARE).is_none());
}

#[test]
fn capped_previews_need_explicit_selection_even_after_rescanning() {
    let (sample_lines, sample) = sample_batch();
    for count in [LIMIT - 1, LIMIT, LIMIT + 1] {
        let visible = count.min(LIMIT);
        let mut lines = (0..count)
            .map(|i| json!({"position":i+1, "id":format!("line-{i}"), "amount":"-1", "booking_date":"2025-01-01","currency":"EUR"}))
            .collect::<Vec<_>>();
        lines[0] = sample_lines[0].clone();
        lines[0]["id"] = json!("first");
        if count > LIMIT {
            // This payment would compete with the visible first payment.
            lines[LIMIT] = lines[0].clone();
            lines[LIMIT]["id"] = json!("rival");
        }
        let result = |len| {
            let rows = (0..len)
                .map(|i| {
                    if i == 0 {
                        sample["results"][0].clone()
                    } else {
                        json!({"index":i,"status":"none"})
                    }
                })
                .collect::<Vec<_>>();
            json!({"advisory_only":true,"input_version":4,"results":rows})
        };
        for source in ["handoff", FILE, LINES] {
            let mut a = app();
            a.onboarding.identity = Some(Default::default());
            match source {
                FILE => {
                    let id = pending(&mut a, bank::IMPORT, FILE);
                    answer(
                        &mut a,
                        &id,
                        bank::IMPORT,
                        json!({"dry_run":true,"payment_rows":lines[..visible],"lines_total":count}),
                    );
                    a.pump();
                }
                LINES => {
                    choose(&mut a, Source::Saved);
                    respond(&mut a, bank::LIST, json!({"lines":lines[..visible]}));
                }
                _ => open_statement(&mut a, &json!(lines[..visible])),
            }
            respond(&mut a, COMPARE, result(visible));
            let p = current(&a).unwrap();
            assert_eq!(p.incomplete, count >= LIMIT);
            assert_eq!(p.checked.contains(&0), count < LIMIT);
            assert_eq!(p.lines.as_ref().unwrap().len(), visible);
            if count >= LIMIT {
                list::toggle(&mut a, Some(0));
                assert!(edit(&mut a).checked.contains(&0));
                edit(&mut a).lines.as_mut().unwrap().pop();
                compare_all(&mut a);
                respond(&mut a, COMPARE, result(visible - 1));
                assert!(edit(&mut a).checked.is_empty());
            }
        }
    }
}

#[test]
fn batch_is_bounded_and_rejects_reordered_responses() {
    let mut a = app();
    a.onboarding.identity = Some(Default::default());
    let (rows, mut batch) = sample_batch();
    open_statement(&mut a, &json!(vec![&rows[0]; LIMIT + 1]));
    assert_eq!(
        a.sent.iter().find(|(k, _)| k == COMPARE).unwrap().1["payments"]
            .as_array()
            .unwrap()
            .len(),
        LIMIT
    );
    clear_result(&mut a);
    respond(&mut a, COMPARE, batch.clone());
    assert!(current(&a).unwrap().batch.is_none());
    open_statement(&mut a, &rows);
    batch["results"][0]["index"] = json!(1);
    respond(&mut a, COMPARE, batch);
    let p = current(&a).unwrap();
    assert!(p.batch.is_none() && p.checked.is_empty());
    assert_eq!(p.error, Some("batchError"));
}

#[test]
fn compares_without_a_source_of_funds_case_and_rejects_stale_answers() {
    let mut a = app();
    assert!(a.provenance.sof.case.is_none());
    let first = pending(&mut a, COMPARE, SEARCH);
    let latest = pending(&mut a, COMPARE, SEARCH);
    let _ = edit(&mut a); // focus alone leaves the request valid
    let data = json!({"advisory_only":true,"candidate_count":1});
    answer(&mut a, &first, COMPARE, data.clone());
    a.pump();
    assert!(current(&a).unwrap().result.is_none());
    answer(&mut a, &latest, COMPARE, data.clone());
    a.pump();
    assert_eq!(current(&a).unwrap().result.as_ref(), Some(&data));
    let stale = pending(&mut a, COMPARE, SEARCH);
    a.book_generation += 1;
    answer(&mut a, &stale, COMPARE, data);
    a.pump();
    assert!(poll(&mut a));
    assert!(current(&a).unwrap().result.is_none());
    assert!(a.read(COMPARE).is_none());
}
#[test]
fn file_preview_keeps_only_the_manual_fields_and_never_uses_an_import_id() {
    let mut a = app();
    a.route = Route(FILE_ROUTE.into());
    a.review.payments = None;
    poll(&mut a);
    assert!(current(&a).unwrap().source == Source::File);
    let id = pending(&mut a, bank::IMPORT, FILE);
    let row = json!({"id":"secret","booking_date":"2025-03-05","currency":"EUR","amount":"-398.22","position":3,"remittance":"private"});
    answer(
        &mut a,
        &id,
        bank::IMPORT,
        json!({"dry_run":true,"preview":[row.clone()]}),
    );
    a.pump();
    assert!(a.read(bank::IMPORT).is_none());
    let lines = current(&a).unwrap().lines.as_ref().unwrap();
    assert_eq!(
        lines[0].args(),
        json!({"booking_date":"2025-03-05","currency":"EUR","amount":"-398.22"})
    );
    assert_eq!(Line::read(&row, true).args(), json!({"line_id":"secret"}));
}
#[test]
fn privacy_navigation_and_edits_revoke_pending_comparisons() {
    let mut a = app();
    let id = pending(&mut a, COMPARE, SEARCH);
    edit(&mut a).amount = TextEdit::new("−1234,56");
    answer(&mut a, &id, COMPARE, json!({"advisory_only":true}));
    a.pump();
    assert!(current(&a).unwrap().result.is_none());
    assert_eq!(
        manual_args(current(&a).unwrap(), true)["amount"],
        "-1234.56"
    );
    edit(&mut a).amount = TextEdit::new("-1.234");
    assert_eq!(manual_args(current(&a).unwrap(), true)["amount"], "");
    for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
        pending(&mut a, COMPARE, SEARCH);
        a.prefs.privacy = privacy;
        assert!(poll(&mut a));
        assert!(a.review.payments.is_none());
        a.prefs.privacy = Privacy::Normal;
        poll(&mut a);
    }
    a.onboarding.identity = Some(Default::default());
    crate::shell::on_leave(&mut a);
    a.navigate(crate::custody::route::HOME);
    assert!(a.review.payments.is_none());
}

#[test]
fn navigation_revokes_statement_and_estimate_requests_even_before_poll() {
    let mut a = app();
    a.onboarding.identity = Some(Default::default());
    let (rows, batch) = sample_batch();
    open_statement(&mut a, &rows);
    assert_eq!(a.route.0, FILE_ROUTE);
    a.navigate(crate::custody::route::HOME);
    a.go_back();
    assert_eq!(a.route.0, FILE_ROUTE);
    assert!(a.review.payments.is_none());
    poll(&mut a);
    respond(&mut a, COMPARE, batch);
    let p = current(&a).unwrap();
    assert!(p.lines.is_none() && p.batch.is_none());
    a.navigate(crate::custody::route::HOME);
    open_estimate(&mut a, "private-tx", true, 4);
    assert_eq!(a.route.0, ROUTE);
    assert!(!a.route.0.contains("private-tx"));
    respond(&mut a, COMPARE, json!({"input_version":4,"trades":[]}));
    assert_eq!(current(&a).unwrap().error, Some("changed"));
    assert!(!a.sent.iter().any(|(kind, _)| kind == "ui.review.plan"));
}
fn preview(a: &App) -> Value {
    let args = &a.sent.last().unwrap().1;
    let effects =
        json!({"report_ready":false,"entries_count":0,"quarantines":[],"quarantine_count":1});
    json!({
        "schema_version":1,"workspace_id":"w","profile_id":"p",
        "digest":"e".repeat(64),"base_input_version":args["expected_input_version"],
        "operations":args["operations"],"before":effects,"after":effects
    })
}

fn load_batch(a: &mut App) {
    a.onboarding.identity = Some(Default::default());
    let (rows, batch) = sample_batch();
    open_statement(a, &rows);
    respond(a, COMPARE, batch);
}

#[test]
fn one_confirmation_books_only_the_selected_rows_and_retries_with_the_same_key() {
    let mut a = app();
    load_batch(&mut a);
    list::toggle(&mut a, None);
    assert!(edit(&mut a).checked.is_empty());
    list::toggle(&mut a, None);
    list::toggle(&mut a, Some(0));
    list::toggle(&mut a, Some(1)); // ambiguous cannot be added
    edit(&mut a).platform = Some("peach");
    booking::prepare(&mut a, booking::Choice::Batch);
    let args = &a.sent.last().unwrap().1;
    assert_eq!(args["expected_scope"], a.expected_scope());
    assert_eq!(args["expected_input_version"], 4);
    let ops = args["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 3);
    assert!(ops.iter().all(|op| op["platform"] == "peach"));
    assert_eq!(ops[0]["transaction_id"], "example-p2p-2");
    let artifact = preview(&a);
    respond(&mut a, "ui.review.plan", artifact.clone());
    assert!(a.read("ui.review.plan").is_none());
    assert!(!a.sent.iter().any(|(k, _)| k == "ui.review.apply"));
    booking::confirm(&mut a);
    let args = a.sent.last().unwrap().1.clone();
    assert_eq!(args["artifact"], artifact);
    assert_eq!(args["expected_scope"], a.expected_scope());
    respond(
        &mut a,
        "ui.review.apply",
        json!({"status":"verified","artifact_digest":"wrong"}),
    );
    assert_eq!(edit(&mut a).error, Some("applyError"));
    booking::confirm(&mut a);
    assert_eq!(a.sent.last().unwrap().1, args);
    respond(
        &mut a,
        "ui.review.apply",
        json!({
            "status":"verified","workspace_id":"w","profile_id":"p",
            "artifact_digest":artifact["digest"],"idempotency_key":args["idempotency_key"]
        }),
    );
    assert!(a.read("ui.review.apply").is_none());
    a.book_generation += 1;
    assert!(poll(&mut a));
    let p = current(&a).unwrap();
    assert!(p.saved.is_some() && p.batch.is_none() && p.plan.is_none());
    assert_eq!(
        p.lines
            .as_ref()
            .unwrap()
            .iter()
            .map(|l| &l.index)
            .collect::<Vec<_>>(),
        ["1", "2", "4"]
    );
}

#[test]
fn changed_selection_and_hidden_previews_cannot_be_applied() {
    let mut a = app();
    load_batch(&mut a);
    booking::prepare(&mut a, booking::Choice::Batch);
    let mut artifact = preview(&a);
    artifact["operations"][0]["platform"] = json!("cash");
    respond(&mut a, "ui.review.plan", artifact);
    assert_eq!(edit(&mut a).error, Some("changed"));
    assert!(edit(&mut a).plan.is_none());
    booking::confirm(&mut a);
    booking::prepare(&mut a, booking::Choice::Batch);
    let artifact = preview(&a);
    a.prefs.privacy = Privacy::HideAll;
    poll(&mut a);
    respond(&mut a, "ui.review.plan", artifact);
    booking::confirm(&mut a);
    assert!(a.read("ui.review.plan").is_none());
    assert!(!a.sent.iter().any(|(k, _)| k == "ui.review.apply"));
}

#[test]
fn an_estimate_can_be_retracted_or_completed_only_for_its_movement() {
    let mut a = app();
    a.onboarding.identity = Some(Default::default());
    a.navigate(crate::custody::route::HOME);
    let retract =
        json!({"type":"p2p_retract","transaction_id":"example-p2p-2","receipt_id":"example"});
    let history = json!({"input_version":4,"trades":[{"transaction_id":"other"},{
        "transaction_id":"example-p2p-2","booking_date":"2025-03-15","currency":"EUR","platform":"cash",
        "amount":null,"estimated_market_value":"395.00","retract_operation":retract
    }]});
    crate::custody::open_estimate(&mut a, "example-p2p-2", true, 3);
    respond(&mut a, COMPARE, history.clone());
    assert_eq!(current(&a).unwrap().error, Some("changed"));
    assert!(!a.sent.iter().any(|(kind, _)| kind == "ui.review.plan"));
    a.navigate(crate::custody::route::HOME);
    crate::custody::open_estimate(&mut a, "example-p2p-2", true, 4);
    assert_eq!(a.sent.last().unwrap().1["history"], true);
    respond(&mut a, COMPARE, history.clone());
    assert_eq!(a.sent.last().unwrap().1["operations"], json!([retract]));
    let artifact = preview(&a);
    respond(&mut a, "ui.review.plan", artifact);
    assert!(escape(&mut a));
    assert_eq!(a.route.0, crate::custody::route::HOME);
    crate::custody::open_estimate(&mut a, "example-p2p-2", false, 4);
    respond(&mut a, COMPARE, history);
    let p = current(&a).unwrap();
    assert!(p.amount.text.is_empty());
    assert_eq!(p.booking.text, "2025-03-15");
    assert_eq!(p.platform, Some("cash"));
    let (_, batch) = sample_batch();
    let stale = pending(&mut a, COMPARE, SEARCH);
    answer(
        &mut a,
        &stale,
        COMPARE,
        json!({"advisory_only":true,"input_version":5,"movements":[batch["results"][2]["movement"]]}),
    );
    a.pump();
    let p = current(&a).unwrap();
    assert_eq!(p.error, Some("changed"));
    assert!(p.result.is_none());
    let id = pending(&mut a, COMPARE, SEARCH);
    answer(
        &mut a,
        &id,
        COMPARE,
        json!({"advisory_only":true,"input_version":4,"movements":[batch["results"][0]["movement"],batch["results"][2]["movement"]]}),
    );
    a.pump();
    booking::prepare(&mut a, booking::Choice::One(0));
    assert!(edit(&mut a).plan.is_none());
    booking::prepare(&mut a, booking::Choice::One(1));
    assert_eq!(
        a.sent.last().unwrap().1["operations"][0]["transaction_id"],
        "example-p2p-2"
    );
}

#[test]
fn inspecting_rates_keeps_batch_selection_and_row_positions() {
    let size = (820., 680.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "payments",
        size,
        || {
            let mut a = app();
            load_batch(&mut a);
            a.sent.clear();
            a
        },
        |a: &App, _| {
            let p = current(a).unwrap();
            list::batch(
                &a.tk(),
                AssetMarks { app: a, scale: 1. },
                p,
                p.batch.as_ref().unwrap(),
                true,
            )
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    rt.frame(1. / 60.);
    let pos = rt.find("rc-check-0").unwrap();
    let selected = current(&rt.state).unwrap().checked.clone();
    for step in 0..4 {
        match step {
            1 => rt.pointer_move(pos.0, pos.1),
            2 => rt.pointer_move(0., 0.),
            3 => rt.update(|_, tx| tx.focus("rc-inspect-0", true)),
            _ => {}
        }
        for _ in 0..12 {
            rt.frame(1. / 60.);
        }
        let elements = rt.elements();
        for rate in ["47000", "46442.69", "49375"] {
            let quote = elements
                .iter()
                .find(|e| e.text.as_deref().is_some_and(|v| v.contains(&number(rate))))
                .unwrap();
            assert_eq!(
                quote.opacity > 0.99,
                matches!(step, 1 | 3) && rate != "49375",
                "{rate} at step {step}"
            );
        }
        assert_eq!(rt.find("rc-check-0"), Some(pos));
        assert_eq!(current(&rt.state).unwrap().checked, selected);
        assert!(rt.state.sent.is_empty());
    }
}

#[test]
fn outgoing_amount_precedes_receipt_in_selection_and_approval() {
    use crate::ui::oneline::probe;
    for (i, buying) in [(0, false), (2, true)] {
        for wide in [false, true] {
            for approval in [false, true] {
                let items = probe::elements(if wide { 810. } else { 430. }, move || {
                    let tk = Tk::new(true, 1.);
                    let app = quiet_app();
                    let marks = AssetMarks {
                        app: &app,
                        scale: 1.,
                    };
                    let (rows, batch) = sample_batch();
                    let trade = &batch["results"][i]["movement"]["operation"]["trade"];
                    if approval {
                        list::preview_row(&tk, marks, trade, "peach", wide, row())
                    } else {
                        let mut p = State {
                            lines: Some(
                                rows.as_array()
                                    .unwrap()
                                    .iter()
                                    .map(|r| Line::read(r, false))
                                    .collect(),
                            ),
                            ..Default::default()
                        };
                        list::receive(&mut p, &batch);
                        list::batch(&tk, marks, &p, &batch, wide)
                    }
                });
                let pos = |prefix: &str| {
                    items
                        .iter()
                        .find(|it| {
                            it.text
                                .as_deref()
                                .is_some_and(|s| s.replace(',', ".").starts_with(prefix))
                        })
                        .unwrap()
                        .rect
                };
                let fiat = pos(if buying { "395.00 EUR" } else { "940.00 EUR" });
                let btc = pos(if buying { "0.008 BTC" } else { "0.02 BTC" });
                let (from, to) = if buying { (fiat, btc) } else { (btc, fiat) };
                assert!(
                    from[0] + from[2] <= to[0],
                    "overlap or reversed payment {i} {wide} {approval}"
                );
            }
        }
    }
}

#[test]
fn history_is_scoped_private_and_cleared_on_book_change() {
    let mut a = app();
    let scope = a.expected_scope();
    assert!(crate::kinds::is_private_read(COMPARE));
    assert!(!crate::kinds::is_read(COMPARE));
    assert!(!crate::kinds::is_book_mutation(COMPARE));
    assert_eq!(
        crate::app::scope_args(COMPARE, json!({"history":true}), &scope)["expected_scope"],
        scope
    );
    request(&mut a, COMPARE, json!({"history":true}), HISTORY);
    let history = json!({"input_version":4,"trades":[{"transaction_id":"private-id"}]});
    respond(&mut a, COMPARE, history.clone());
    assert_eq!(current(&a).unwrap().history.as_ref(), Some(&history));
    assert!(a.read(COMPARE).is_none());
    a.book_generation += 1;
    assert!(poll(&mut a));
    assert!(current(&a).unwrap().history.is_none());
}

#[test]
fn leaving_payments_for_transfer_tools_discards_the_private_preview() {
    let mut a = app();
    a.onboarding.identity = Some(Default::default());
    crate::shell::on_leave(&mut a);
    edit(&mut a).amount = TextEdit::new("125.00");
    a.navigate(crate::custody::route::TOOLS);
    assert_eq!(a.route.0, crate::custody::route::TOOLS);
    assert!(a.review.payments.is_none());
    a.go_back();
    assert_eq!(a.route.0, ROUTE);
    poll(&mut a);
    assert!(current(&a).unwrap().amount.text.is_empty());
}
