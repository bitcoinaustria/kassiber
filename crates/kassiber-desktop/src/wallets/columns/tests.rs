use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::model::{self, Answer, Choice, Column, Question};
use super::*;
use crate::app::Privacy;
use crate::app::tests::{drop_answers, quiet_app};

const PLAN: &str = "ui.wallets.inbox_plan";

fn choice(field: &str, unit: Option<&str>) -> Choice {
    Choice {
        field: field.into(),
        unit: unit.map(str::to_owned),
    }
}

fn book() -> App {
    let mut app = quiet_app();
    app.locked = false;
    app.onboarding.identity = Some(Default::default());
    app
}

/// The page open on the synthetic trades, its first answer in.
fn page() -> App {
    let mut app = book();
    scenes::show(&mut app, "otc-trades.csv", scenes::trades());
    drop_answers(&mut app);
    app.sent.clear();
    app
}

/// The requests with `tag` still out, oldest first.
fn out(app: &App, tag: &str) -> Vec<String> {
    let mut ids: Vec<_> = app.pending.iter().filter(|(_, p)| p.0 == tag).collect();
    ids.sort_by_key(|(_, p)| p.2);
    ids.into_iter().map(|(id, _)| id.clone()).collect()
}

fn deliver(app: &mut App, tag: &'static str, id: &str, data: Value, error: Option<Value>) {
    let reply = Reply {
        kind: String::new(),
        data,
        error: error
            .as_ref()
            .map(|e| e["message"].as_str().unwrap_or("").to_owned()),
        error_detail: error.unwrap_or(Value::Null),
        elapsed: Duration::ZERO,
    };
    app.pending.remove(id);
    app.deliver_as(tag, id, reply);
    drop_answers(app);
}

fn newest(app: &App, tag: &str) -> String {
    out(app, tag).pop().expect("a request")
}

fn sent<'a>(app: &'a App, kind: &str) -> Vec<&'a Value> {
    let sent = app.sent.iter().filter(|(k, _)| k == kind);
    sent.map(|(_, args)| args).collect()
}

fn ready(app: &App) -> usize {
    st(app).answer.as_ref().unwrap().counts.ready
}

fn with_ready(n: usize) -> Value {
    let mut answer = scenes::trades();
    answer["counts"]["ready"] = json!(n);
    answer
}

#[test]
fn a_field_moves_to_the_column_the_user_picks_and_the_whole_list_goes_out() {
    let mut app = page();
    set_column(&mut app, 5, &choice("amount", Some("SATS")));
    let args = sent(&app, KIND)[0].clone();
    let columns = args["plan"]["columns"].as_array().unwrap();
    assert_eq!(columns.len(), 6);
    assert_eq!(columns[2], json!({"index": 2, "field": "ignore"}));
    assert_eq!(
        columns[5],
        json!({"index": 5, "field": "amount", "unit": "SATS"})
    );
    // What the plan already settled goes along.
    assert_eq!(args["plan"]["kinds"]["Ankauf"], "Buy");
    // Any number of columns can be left out.
    set_column(&mut app, 3, &choice("ignore", None));
    let plan = &st(&app).plan;
    let ignored = plan["columns"].as_array().unwrap().iter();
    assert_eq!(ignored.filter(|c| c["field"] == "ignore").count(), 2);
}

#[test]
fn only_the_newest_answer_counts_and_nothing_is_imported_meanwhile() {
    let mut app = page();
    set_column(&mut app, 5, &choice("note", None));
    let first = newest(&app, TAG);
    set_column(&mut app, 5, &choice("txid", None));
    let second = newest(&app, TAG);
    assert_ne!(first, second);

    // The rows on screen stay until the answer is in, and are not what would be imported.
    assert_eq!(ready(&app), 39);
    import(&mut app);
    assert!(sent(&app, PLAN).is_empty());

    deliver(&mut app, TAG, &first, with_ready(1), None);
    assert_eq!(ready(&app), 39);
    assert!(!can_import(&app));
    deliver(&mut app, TAG, &second, with_ready(40), None);
    assert_eq!(ready(&app), 40);
    assert!(can_import(&app));
}

#[test]
fn a_refused_change_goes_back_to_the_plan_behind_the_rows() {
    let mut app = page();
    let before = st(&app).plan.clone();
    set_column(&mut app, 5, &choice("date", None));
    let id = newest(&app, TAG);
    let refusal = json!({"code": "validation", "message": "Invalid plan"});
    deliver(&mut app, TAG, &id, Value::Null, Some(refusal));
    assert_eq!(st(&app).plan, before);
    assert_eq!(st(&app).error.as_deref(), Some("Invalid plan"));
    assert_eq!(ready(&app), 39);
}

#[test]
fn a_suggestion_enters_the_plan_only_when_it_is_pressed() {
    let mut app = page();
    let question = Question {
        id: "date".into(),
        kind: "date_order".into(),
        options: vec![json!("dmy"), json!("mdy")],
        suggestion: Some(json!("dmy")),
        ..Question::default()
    };
    stm(&mut app).answer.as_mut().unwrap().questions = vec![question.clone()];
    set_column(&mut app, 5, &choice("note", None));
    assert!(st(&app).plan.get("date_order").is_none());
    let id = newest(&app, TAG);
    let mut answer = scenes::trades();
    answer["questions"] = json!([{"id": "date", "kind": "date_order", "options": ["dmy", "mdy"],
        "suggestion": "dmy"}]);
    deliver(&mut app, TAG, &id, answer, None);

    settle(&mut app, &question, &json!("mdy"));
    assert_eq!(sent(&app, KIND)[1]["plan"]["date_order"], "mdy");
    // Answered: gone at once, and there to be changed.
    assert!(questions(st(&app)).is_empty());
    let settled = settled(st(&app));
    assert!(settled.iter().any(|(q, v)| q.id == "date" && v == "mdy"));
}

#[test]
fn an_answer_lands_in_the_part_of_the_plan_its_question_is_about() {
    let columns = model::Answer::deserialize(&scenes::trades())
        .unwrap()
        .columns;
    let ask = |kind: &str| Question {
        kind: kind.into(),
        value: Some("Umbuchung".into()),
        column: Some(2),
        ..Question::default()
    };
    let to = |kind: &str, option: Value| model::answer(&json!({}), &columns, &ask(kind), &option);
    assert_eq!(to("label", json!("skip"))["kinds"]["Umbuchung"], "skip");
    assert_eq!(
        to("fee_included", json!(false))["amount_includes_fee"],
        false
    );
    assert_eq!(to("decimal", json!(","))["decimal"], ",");
    assert_eq!(to("no_type", json!("sign"))["no_type"], "sign");
    let unit = to("unit", json!("SATS"));
    assert_eq!(unit["columns"][2]["unit"], "SATS");
    // A unit the daemon only read off the rows shows, but the user has not confirmed it.
    assert_eq!(
        model::shown(&unit, &columns[3]),
        choice("total", Some("EUR"))
    );
    assert!(unit["columns"][3].get("unit").is_none());
}

#[test]
fn a_columns_menu_starts_short_and_keeps_every_field_within_reach() {
    let columns = model::Answer::deserialize(&scenes::trades())
        .unwrap()
        .columns;
    let (near, far) = model::choices(&json!({}), &columns[2]);
    assert_eq!(near[0], choice("amount", Some("BTC")));
    assert_eq!(near[1], choice("amount", Some("SATS")));
    assert_eq!(near.last(), Some(&choice("ignore", None)));
    assert!(near.len() <= 6);
    for field in model::FIELDS {
        let all = near.iter().chain(&far);
        assert!(all.clone().any(|c| c.field == field), "{field}");
    }
    // A coin unit never lands on a money field.
    let total = far.iter().find(|c| c.field == "total").unwrap();
    assert_eq!(total.unit, None);
}

#[test]
fn a_resolved_money_column_can_switch_to_any_offered_currency() {
    let codes = [
        "EUR", "USD", "CHF", "GBP", "AED", "ARS", "AUD", "JPY", "SEK",
    ];
    for field in ["total", "price"] {
        let column = Column {
            field: field.into(),
            unit: Some("EUR".into()),
            units: codes.map(str::to_owned).to_vec(),
            ..Column::default()
        };
        let (near, more) = model::choices(&Value::Null, &column);
        assert_eq!(near[0], choice(field, Some("EUR")));
        for code in &codes[1..] {
            let to = choice(field, Some(code));
            assert!(more.contains(&to), "{field} {code}");
            let plan = model::set_column(&Value::Null, std::slice::from_ref(&column), 0, &to);
            assert_eq!(plan["columns"][0]["unit"], *code);
        }
    }
}

/// Import hands Smart Import the plan on screen: no wallet is made first and nothing is written
/// before its answer.
#[test]
fn import_hands_the_table_over_with_its_plan() {
    let mut app = page();
    import(&mut app);
    let wanted = json!([{"index": 1, "label": "otc-trades",
        "columns": st(&app).plan}]);
    let args = sent(&app, PLAN)[0];
    assert_eq!(args["paths"], json!(["/synthetic/otc-trades.csv"]));
    assert_eq!(args["files"], json!([{"index": 1, "digest": "synthetic"}]));
    assert_eq!(args["choices"], wanted);
    // On its way: neither a second press nor a change goes out.
    import(&mut app);
    let plan = st(&app).plan.clone();
    change(&mut app, plan);
    assert_eq!(app.sent.len(), 1);
}

/// The rows the book has with other values are asked about; whatever changes the import takes
/// the question back.
#[test]
fn the_question_about_the_others_ends_with_a_change() {
    let mut app = page();
    asked(&mut app, true);
    assert_eq!(says(&app), (true, false));
    let plan = st(&app).plan.clone();
    change(&mut app, plan);
    assert_eq!(says(&app), (false, false));
    let mut app = page();
    asked(&mut app, true);
    send(&mut app, true);
    assert_eq!(sent(&app, PLAN)[0]["choices"][0]["overlap"], "import");
    let mut app = page();
    asked(&mut app, false);
    assert_eq!(says(&app), (false, true));
}

#[test]
fn a_question_cut_off_by_the_end_of_an_import_session_is_asked_once_more() {
    let mut app = page();
    ask(&mut app, Value::Null);
    let gone = json!({"code": "daemon_exited", "message": "exited"});
    let id = newest(&app, TAG);
    deliver(&mut app, TAG, &id, Value::Null, Some(gone.clone()));
    assert_eq!(sent(&app, KIND).len(), 2);
    let id = newest(&app, TAG);
    deliver(&mut app, TAG, &id, Value::Null, Some(gone));
    assert_eq!(sent(&app, KIND).len(), 2);
    assert!(st(&app).error.is_some());
}

#[test]
fn the_table_hides_only_when_a_remembered_matching_leaves_nothing_open() {
    let mut app = page();
    assert!(!folded(st(&app)));
    let answer = stm(&mut app).answer.as_mut().unwrap();
    answer.remembered = true;
    assert!(!folded(st(&app)));
    let answer = stm(&mut app).answer.as_mut().unwrap();
    answer.questions.clear();
    answer.counts.open = 0;
    assert!(folded(st(&app)));
    stm(&mut app).show_table = Some(true);
    assert!(!folded(st(&app)));
}

#[test]
fn a_new_wallet_takes_the_files_name_and_never_one_in_use() {
    let taken = ["Trades".to_owned(), "trades 2".to_owned()];
    assert_eq!(model::wallet_name("trades.csv", &taken), "trades 3");
    assert_eq!(model::wallet_name("trades.csv", &[]), "trades");
    assert_eq!(model::wallet_name(".csv", &[]), ".csv");
}

#[test]
fn only_a_chosen_wallet_overrides_transaction_matching() {
    let mut app = book();
    open(&mut app, Source::File("another.csv".into()), None);
    assert!(sent(&app, "ui.imports.list").is_empty());
    let id = newest(&app, TAG);
    deliver(&mut app, TAG, &id, scenes::trades(), None);
    import(&mut app);
    assert!(sent(&app, PLAN)[0]["choices"][0].get("wallet").is_none());

    for (target, wallet) in [
        (Target::New(None), "new"),
        (Target::Wallet("w1".into()), "w1"),
    ] {
        let mut app = page();
        stm(&mut app).target = Some(target);
        import(&mut app);
        assert_eq!(sent(&app, PLAN)[0]["choices"][0]["wallet"], wallet);
    }
}

/// Everything the page draws or says, on a real render.
fn drawn(privacy: Privacy) -> String {
    let spec = rune::App::new(rune::AppSpec::<App> {
        fonts: crate::FONTS,
        families: (crate::sans_stack(), crate::MONO),
        setup: Some(crate::setup),
        ..rune::AppSpec::new("Kassiber", (1440., 900.), page, |a: &App, _| {
            let tk = crate::theme::Tk::new(true, 1.);
            let mut layer = vec![];
            let page = view(a, &tk, &mut layer);
            rune::col().w_full().child(page).children(layer)
        })
    });
    let mut rt = spec.headless_runtime((1440., 900.), rune::Env::new(true, 1.));
    rt.state.prefs.privacy = privacy;
    let s = stm(&mut rt.state);
    let answer = s.answer.as_mut().unwrap();
    answer.file.sheets = vec!["PrivateOne".into(), "PrivateTwo".into()];
    answer.booked.iter_mut().find(|b| b.ready()).unwrap().kind = Some("Salary".into());
    s.menu = Some(Menu::Sheet);
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    let shown = rt
        .elements()
        .into_iter()
        .flat_map(|e| [e.text, e.label, e.accessible_name].into_iter().flatten());
    let mut all = rt.accessibility_json().to_string();
    all.extend(shown);
    all
}

#[test]
fn hidden_amounts_and_names_are_neither_drawn_nor_read_out() {
    let open = drawn(Privacy::Normal);
    let salary = questions::kind_label("Salary");
    assert!(open.contains("PrivateOne") && open.contains("PrivateTwo"));
    let private = [
        salary.as_str(),
        "0,01000000",
        "0.01000000",
        "1.820,00",
        "A-1041",
        "Umbuchung",
        "Ankauf",
    ];
    for value in private {
        assert!(open.contains(value), "{value} is not on the page at all");
    }
    let hidden = drawn(Privacy::HideAmounts);
    for value in private {
        assert!(!hidden.contains(value), "{value} shows through");
    }
    // Hiding everything takes the file's rows and its name away.
    let all = drawn(Privacy::HideAll);
    assert!(!all.contains("otc-trades") && !all.contains("03.04.2025"));
    assert!(!all.contains("PrivateOne") && !all.contains("PrivateTwo"));
}

#[cfg(feature = "tooling")]
#[test]
fn custom_table_buttons_open_one_picker_then_only_the_preview() {
    use crate::wallets::add;
    for button in ["add-source-generic-ledger", "add-continue"] {
        let spec = rune::AppSpec {
            poll: Some(crate::poll),
            ..rune::AppSpec::new("tables", (1440., 900.), book, crate::view)
        };
        let mut rt = rune::App::new(spec).headless_runtime((1440., 900.), rune::Env::new(true, 1.));
        rt.state.navigate("/review");
        add::open_history(&mut rt.state, Some("wallet-7".to_owned()));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find(button).is_some(), "{button}");
        for old in [
            "add-source-custom-import",
            "add-source-csv",
            "imports-source-csv",
            "imports-source-custom-import",
            "imports-source-generic-ledger",
        ] {
            assert!(rt.find(old).is_none(), "{old}");
        }
        rt.click(button);
        assert!(!rt.state.ov.add_open, "{button}");
        assert_eq!(rt.state.route.path(), "/imports");
        assert!(
            rt.file_dialog().is_some() && !rt.file_dialog_multiple(),
            "{button}"
        );
        rt.resolve_file_dialog(Some("/synthetic/own.tsv".into()))
            .unwrap();
        rt.frame(1. / 60.);
        assert_eq!(rt.state.route.path(), ROUTE, "{button}");
        assert!(!rt.state.ov.add_open && rt.file_dialog().is_none());
        assert_eq!(
            sent(&rt.state, KIND)[0]["source_file"],
            "/synthetic/own.tsv"
        );
        assert!(sent(&rt.state, PLAN).is_empty());
        assert!(sent(&rt.state, "ui.wallets.inbox_apply").is_empty());
        assert!(matches!(&st(&rt.state).target, Some(Target::Wallet(id)) if id == "wallet-7"));
    }
}

#[cfg(feature = "tooling")]
#[test]
fn fixed_format_picker_replaces_the_form_and_cancel_restores_it() {
    use crate::wallets::add;
    let spec = rune::AppSpec {
        poll: Some(crate::poll),
        ..rune::AppSpec::new("tables", (1440., 900.), book, crate::view)
    };
    let mut rt = rune::App::new(spec).headless_runtime((1440., 900.), rune::Env::new(true, 1.));
    rt.state.navigate("/connections");
    add::open_files(&mut rt.state);
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    rt.click("add-template");
    rt.frame(1. / 60.);
    assert!(rt.find("add-template-xlsx").is_some());
    assert!(rt.find("add-template-csv").is_some());
    rt.click("add-back");
    rt.frame(1. / 60.);
    rt.click("add-fixed-format");
    rt.frame(1. / 60.);
    assert_eq!(add::selected(&rt.state).id, "csv");
    rt.click("connection-source-browse");
    rt.frame(1. / 60.);
    assert!(rt.file_dialog().is_some());
    assert!(rt.find("add-connection-dialog").is_none());
    rt.resolve_file_dialog(None).unwrap();
    rt.frame(1. / 60.);
    assert!(rt.find("connection-source-browse").is_some());
    assert!(add::st(&rt.state).form.source_file.text.is_empty());
}

#[test]
fn a_table_that_is_not_the_template_opens_the_matcher_for_the_chosen_wallet() {
    use crate::wallets::add::ledger_preview as ledger;
    let mut app = book();
    let path = std::env::temp_dir().join("kassiber-columns-hook.csv");
    std::fs::write(&path, "foo,bar\n1,2\n").unwrap();
    let source = ledger::Source {
        filename: path.to_string_lossy().into_owned(),
        bytes_base64: String::new(),
        importable: true,
    };
    let preview = |app: &mut App, confident: bool| {
        crate::wallets::add::open(app, Some("generic-ledger"));
        ledger::set_source(app, Some(source.clone()));
        let id = newest(app, "wallets.ledger.preview");
        let data = json!({"confident": confident, "mapped": 0});
        deliver(app, "wallets.ledger.preview", &id, data, None);
    };
    preview(&mut app, true);
    assert!(app.ov.add_open && st(&app).source.is_none());
    preview(&mut app, false);
    assert!(!app.ov.add_open);
    assert_eq!(app.route.path(), ROUTE);
    let args = sent(&app, KIND)[0];
    assert_eq!(args["source_file"], path.to_string_lossy().as_ref());
    std::fs::remove_file(path).unwrap();
}

/// Columns nobody needs fold into one, unless one was just changed or the table still lacks one.
#[test]
fn unused_columns_fold_until_they_are_wanted() {
    let column = |index: usize, field: &str| Column {
        index,
        field: field.into(),
        ..Column::default()
    };
    let mut answer = Answer {
        columns: vec![
            column(0, "ignore"),
            column(1, "date"),
            column(2, "ignore"),
            column(3, "ignore"),
        ],
        ..Answer::default()
    };
    let mut touched = std::collections::BTreeSet::new();
    let folded = |answer: &Answer, touched: &_| model::folded(answer, &Value::Null, touched);
    assert_eq!(folded(&answer, &touched), [0, 2, 3]);
    touched.insert(2);
    assert!(folded(&answer, &touched).is_empty());
    touched.clear();
    answer.blocked = Some("amount".into());
    assert!(folded(&answer, &touched).is_empty());
    answer.blocked = Some("amount_choice".into());
    answer.columns.extend((4..512).map(|i| column(i, "ignore")));
    answer.columns[0].candidate = true;
    answer.columns[511].candidate = true;
    let hidden = folded(&answer, &touched);
    assert_eq!(hidden.len(), 509);
    assert!(!hidden.contains(&0) && !hidden.contains(&511));
}

/// In, out and between the user's own wallets come first; the daemon says which it knows.
#[test]
fn a_word_is_first_asked_for_its_plain_meaning() {
    let options = ["Buy", "Deposit", "Withdrawal", "Mining", "skip"];
    let mut q = Question {
        options: options.map(Value::from).to_vec(),
        ..Question::default()
    };
    let names = |v: Vec<&Value>| -> Vec<String> {
        v.iter()
            .filter_map(|o| Some(o.as_str()?.to_owned()))
            .collect()
    };
    let (first, rest) = q.meanings();
    assert_eq!(names(first), ["Deposit", "Withdrawal"]);
    assert_eq!(names(rest), ["Buy", "Mining", "skip"]);
    q.options.push("Transfer".into());
    assert_eq!(names(q.meanings().0), ["Deposit", "Withdrawal", "Transfer"]);
}

#[test]
fn the_mapping_menu_only_carries_compatible_units_to_another_field() {
    for (unit, fiat) in [
        ("ETH", false),
        ("USDT", false),
        ("EUR", true),
        ("ZAR", true),
    ] {
        let column = Column {
            field: "fee".into(),
            unit: Some(unit.into()),
            ..Column::default()
        };
        let (mut menu, more) = model::choices(&Value::Null, &column);
        menu.extend(more);
        for field in ["received", "sent", "amount", "price", "total"] {
            let compatible = match field {
                "price" | "total" => fiat,
                "amount" => !fiat,
                _ => true,
            };
            assert!(
                menu.contains(&choice(field, compatible.then_some(unit))),
                "{field} {unit}"
            );
            assert_eq!(menu.contains(&choice(field, Some(unit))), compatible);
        }
    }
}

/// Every unit bitcoin is counted in fits an amount and a fee, never a price. BTC and sats come
/// first, the rest further down, and the choice goes out as the daemon's own code.
#[test]
fn a_column_offers_and_sends_every_unit_of_bitcoin() {
    let units = [
        "BTC", "SATS", "mBTC", "bits", "kSats", "msat", "1M sats", "LBTC",
    ];
    let column = Column {
        index: 2,
        field: "amount".into(),
        unit: Some("mBTC".into()),
        units: units.map(str::to_owned).to_vec(),
        ..Column::default()
    };
    let (near, far) = model::choices(&Value::Null, &column);
    let now = choice("amount", Some("mBTC"));
    assert_eq!(near[0], now);
    for unit in ["BTC", "SATS"] {
        assert!(near.contains(&choice("amount", Some(unit))), "{unit}");
    }
    for unit in ["bits", "kSats", "msat", "1M sats", "LBTC"] {
        assert!(far.contains(&choice("amount", Some(unit))), "{unit}");
    }
    assert!(far.contains(&choice("fee", Some("mBTC"))));
    assert!(far.contains(&choice("price", None)));
    let sats = choice("amount", Some("1M sats"));
    let plan = model::set_column(&Value::Null, std::slice::from_ref(&column), 2, &sats);
    assert_eq!(plan["columns"][0]["unit"], "1M sats");
    let labels = units.map(table::unit_label);
    assert_eq!(
        labels,
        [
            "BTC", "sats", "mBTC", "bits", "kSats", "msat", "1M sats", "L-BTC"
        ]
    );
    assert_eq!(
        units.map(model::coin)[2..],
        [
            Some("BTC"),
            Some("BTC"),
            Some("BTC"),
            Some("BTC"),
            Some("BTC"),
            Some("LBTC")
        ]
    );
    assert_eq!(model::coin("EUR"), None);
}

#[test]
fn remembered_type_can_be_changed_to_another_core_option() {
    let mut app = page();
    let mut answer = scenes::trades();
    answer["kind_options"] = json!(["Deposit", "Income", "Salary", "Mining", "Staking", "skip"]);
    answer["remembered"] = json!(true);
    answer["questions"] = json!([]);
    answer["plan"]["kinds"] = json!({"Bonus":"Income"});
    let s = stm(&mut app);
    s.plan = answer["plan"].clone();
    s.answer = Some(Answer::deserialize(&answer).unwrap());
    let (q, _) = settled(s)
        .into_iter()
        .find(|(q, _)| q.value.as_deref() == Some("Bonus"))
        .unwrap();
    assert_eq!(&q.options, answer["kind_options"].as_array().unwrap());
    settle(&mut app, &q, &json!("Salary"));
    assert_eq!(
        sent(&app, KIND).last().unwrap()["plan"]["kinds"]["Bonus"],
        "Salary"
    );
}

/// A status is asked and answered as one, also when a remembered plan holds the answer.
#[test]
fn a_status_is_no_kind_of_entry() {
    let mut app = page();
    let q = Question {
        id: "status:teilweise".into(),
        ..Question::status("Teilweise")
    };
    assert!(q.asks_status() && !Question::word("Ankauf", &[]).asks_status());
    settle(&mut app, &q, &json!("final"));
    assert_eq!(st(&app).plan["statuses"]["Teilweise"], "final");
    for word in ["", "Teilweise"] {
        let status = Question::status(word);
        let kind = Question::word(word, &[]);
        settle(&mut app, &kind, &json!("Deposit"));
        settle(&mut app, &status, &json!("skip"));
        let args = sent(&app, KIND);
        let plan = &args.last().unwrap()["plan"];
        assert_eq!(plan["kinds"][word], "Deposit");
        assert_eq!(plan["statuses"][word], "skip");
        assert_eq!(model::answered(plan, &kind), Some(json!("Deposit")));
        assert_eq!(model::answered(plan, &status), Some(json!("skip")));
        // A stored plan can be reopened without the original sample rows.
        for remembered in [false, true] {
            if remembered {
                stm(&mut app).settled.clear();
                stm(&mut app).answer.as_mut().unwrap().rows.clear();
            }
            let labels: Vec<_> = settled(st(&app))
                .into_iter()
                .filter(|(q, _)| q.value.as_deref() == Some(word))
                .map(|(q, to)| (q.asks_status(), to))
                .collect();
            assert_eq!(labels, [(false, json!("Deposit")), (true, json!("skip"))]);
        }
    }
}

#[test]
fn edits_wait_for_an_answer_and_cannot_follow_a_changed_file() {
    let mut app = page();
    edit::begin(&mut app, 2, None);
    stm(&mut app).edit_text = TextEdit::new("PEPE");
    assert!(!can_import(&app));
    edit::save(&mut app);
    assert_eq!(sent(&app, KIND)[0]["plan"]["columns"][2]["unit"], "PEPE");
    assert!(!can_import(&app));
    let ticket = newest(&app, TAG);
    let mut changed = scenes::trades();
    changed["digest"] = json!("new-file");
    deliver(&mut app, TAG, &ticket, changed, None);
    assert!(st(&app).answer.is_none());
    assert!(!can_import(&app));
}

#[test]
fn first_repair_focuses_only_a_unique_numeric_field_and_respects_privacy() {
    for (multiple, private) in [(false, false), (true, false), (false, true)] {
        let mut app = book();
        open_row(
            &mut app,
            Source::File("test.csv".into()),
            Some(json!({"repair":"example"})),
            (None, None),
        );
        let id = newest(&app, TAG);
        let mut data = scenes::repair();
        if multiple {
            data["columns"][1]["field"] = json!("amount");
        }
        if private {
            app.prefs.privacy = Privacy::HideAmounts;
        }
        deliver(&mut app, TAG, &id, data, None);
        let state = st(&app);
        assert_eq!(state.edit.is_some(), !private && !multiple);
        assert_eq!(
            state.edit_text.text,
            if private || multiple { "" } else { "0,001,23" }
        );
        assert!(!can_import(&app));
        assert!(sent(&app, PLAN).is_empty());
    }
}

#[test]
fn provider_repair_keeps_explicit_destinations_across_overlap() {
    for (target, wallet, label) in [
        (None, Value::Null, Value::Null),
        (Some(Target::Wallet("w1".into())), json!("w1"), Value::Null),
        (
            Some(Target::New(Some("Separate".into()))),
            json!("new"),
            json!("Separate"),
        ),
    ] {
        let mut app = page();
        let s = stm(&mut app);
        s.plan = json!({"repair":"synthetic"});
        s.target = target;
        asked(&mut app, true);
        send(&mut app, true);
        let choice = &sent(&app, PLAN)[0]["choices"][0];
        assert_eq!(choice["columns"]["repair"], "synthetic");
        assert_eq!(choice["wallet"], wallet);
        assert_eq!(choice["label"], label);
        assert_eq!(choice["overlap"], "import");
    }
}

#[test]
fn provider_repair_sends_the_file_binding_and_a_single_decimal() {
    let mut app = page();
    let digest = st(&app).answer.as_ref().unwrap().digest.clone();
    stm(&mut app).plan = json!({"repair":digest});
    edit::begin(&mut app, 2, Some(3));
    stm(&mut app).edit_text = TextEdit::new("0,002");
    edit::save(&mut app);
    assert_eq!(
        sent(&app, KIND)[0]["plan"],
        json!({"repair":digest,"corrections":{"digest":digest,"cells":[{"row":3,"column":2,"value":"0,002"}]}})
    );
    assert!(st(&app).edit.is_none());
    assert!(st(&app).edit_text.text.is_empty());
}

#[test]
fn reassigning_a_corrected_column_drops_the_old_numeric_override() {
    let app = page();
    let s = st(&app);
    let mut plan = s.plan.clone();
    plan["corrections"] = json!({"digest":"example","cells":[{"row":2,"column":2,"value":"0.02"}]});
    let columns = &s.answer.as_ref().unwrap().columns;
    let kept = model::set_column(&plan, columns, 5, &choice("note", None));
    assert_eq!(kept["corrections"], plan["corrections"]);
    for (i, field) in [(2, "total"), (5, "amount")] {
        let changed = model::set_column(&plan, columns, i, &choice(field, None));
        assert!(changed.get("corrections").is_none());
    }
}

#[test]
fn the_late_bad_row_and_its_booking_are_visible_together() {
    let mut a = page();
    let mut data = scenes::trades();
    let last = data["rows"].as_array().unwrap().len() - 1;
    data["rows"][last]["row"] = json!(100001);
    data["booked"][last]["row"] = json!(100001);
    data["booked"][last]["status"] = json!("error");
    data["counts"]["error"] = json!(1);
    matched(
        &mut a,
        &Reply {
            kind: KIND.into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Duration::ZERO,
        },
    );
    let answer = st(&a).answer.as_ref().unwrap();
    assert_eq!(answer.rows[0].row, 100001);
    assert_eq!(answer.booked[0].row, 100001);
}
