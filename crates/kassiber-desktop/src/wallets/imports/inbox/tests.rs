use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, drop_answers, quiet_app, refuse, refuse_as},
};

const PLAN: &str = "ui.wallets.inbox_plan";
const APPLY: &str = "ui.wallets.inbox_apply";
const UNDO: &str = "ui.wallets.inbox_undo";
const SETTLE: &str = "ui.transactions.metadata.update";

fn start() -> App {
    let mut a = quiet_app();
    a.route = Route("/imports".into());
    a.locked = false;
    // The shell knows the page, as after its first frame.
    crate::shell::on_leave(&mut a);
    a.sent.clear();
    a
}

fn st(a: &mut App) -> &mut State {
    &mut a.wallets.imports.inbox
}

fn drop_in(a: &mut App, paths: &[&str]) {
    let paths: Vec<_> = paths.iter().map(PathBuf::from).collect();
    inspect(a, &paths);
}

/// The requests of a kind on their way, oldest first.
fn waiting(a: &App, kind: &str) -> Vec<String> {
    let ids = a.pending.iter().filter(|(_, (_, k, _))| k == kind);
    let mut ids: Vec<_> = ids.map(|(id, _)| id.clone()).collect();
    ids.sort_by_key(|id| (id.len(), id.clone()));
    ids
}

fn pending(a: &App, kind: &str) -> String {
    waiting(a, kind).pop().unwrap()
}

/// Answers the newest request. The daemon answers in order: those given up come first.
fn deliver(a: &mut App, kind: &str, data: Value) {
    let mut ids = waiting(a, kind);
    let id = ids.pop().unwrap();
    drop_answers(a);
    for old in ids {
        answer(a, &old, kind, json!({}));
    }
    answer(a, &id, kind, data);
    a.pump();
    assert!(a.read(kind).is_none());
}

/// [`deliver`] for a kind whose answer other parts of the app keep too.
fn answered(a: &mut App, kind: &str, data: Value) {
    let id = pending(a, kind);
    drop_answers(a);
    answer(a, &id, kind, data);
    a.pump();
}

fn reject(a: &mut App, kind: &str, code: &str) {
    let id = pending(a, kind);
    drop_answers(a);
    refuse(a, &id, code);
    a.pump();
}

fn sent<'a>(a: &'a App, kind: &str) -> Vec<&'a Value> {
    let sent = a.sent.iter();
    sent.filter(|(k, _)| k == kind).map(|(_, v)| v).collect()
}

/// A ready file `n`: its name, digest and place in the selection.
fn ready(n: usize, format: &str) -> Value {
    json!({"index":n,"name":format!("export-{n}.csv"),"format":format,"status":"ready",
        "reason":"recognized","rows":3,"digest":format!("hash-{n}")})
}

fn planned(n: usize, format: &str, label: &str, wallet: Option<&str>) -> Value {
    json!({"index":n,"format":format,"label":label,"wallet_id":wallet,"new_wallet":wallet.is_none(),
        "destination":"new","save_sync_path":false,"crypto":false,
        "imported":3,"updated":1,"skipped":4,"left_out":[]})
}

fn plan(items: Vec<Value>, decisions: Vec<Value>) -> Value {
    json!({"token":"verified","items":items,"decisions":decisions,"wallets":[
        {"id":"w1","label":"Bitstamp","format_match":true},
        {"id":"w2","label":"Savings","format_match":false}]})
}

/// Two exports in one folder, read and planned, with their import on its way.
fn two() -> App {
    two_in(start())
}

fn two_in(mut a: App) -> App {
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(
        &mut a,
        PLAN,
        plan(
            vec![
                planned(1, "bitstamp_csv", "Bitstamp", Some("w1")),
                planned(2, "cointracking_csv", "CoinTracking", None),
            ],
            vec![],
        ),
    );
    a
}

#[test]
fn coverage_localizes_both_endpoints_and_shows_a_single_day_once() {
    use crate::i18n::{Lang, lang, set_lang};
    let original = lang();
    let mut coverage = Coverage {
        first_date: "2023-02-01".into(),
        last_date: "2024-01-02".into(),
    };
    set_lang(Lang::De);
    assert_eq!(coverage.dates(), "01.02.2023 – 02.01.2024");
    set_lang(Lang::En);
    assert_eq!(coverage.dates(), "2023-02-01 – 2024-01-02");
    coverage.last_date.clone_from(&coverage.first_date);
    assert_eq!(coverage.dates(), "2023-02-01");
    set_lang(original);
}

/// The daemon's answer to an import of `files`, which `undo` takes back.
fn done(files: &[usize], undo: &str) -> Value {
    let items: Vec<_> = files
        .iter()
        .map(|n| {
            let mut item = planned(*n, "bitstamp_csv", "Bitstamp", None);
            item["wallet_id"] = json!("made");
            item
        })
        .collect();
    json!({"items":items,"imported":3,"updated":1,"skipped":4,"undo":undo,
        "journals":{"status":"ok"}})
}

/// Both imported.
fn imported() -> App {
    let mut a = two();
    deliver(&mut a, APPLY, done(&[1, 2], "u1"));
    a
}

/// The first imported, the second asks for its wallet.
fn half() -> App {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let first = planned(1, "bitstamp_csv", "Bitstamp", None);
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![first], vec![question]));
    a
}

/// One file read, its plan on its way.
fn planning() -> App {
    let mut a = start();
    drop_in(&mut a, &["/one.csv"]);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    a
}

fn one_item() -> Value {
    plan(
        vec![planned(1, "bitstamp_csv", "Bitstamp", Some("w1"))],
        vec![],
    )
}

fn stopped(a: &mut App) -> Vec<String> {
    st(a).stopped.iter().cloned().collect()
}

/// Whatever is polled and answered from here on, nothing is written.
fn writes_nothing(a: &mut App) {
    for _ in 0..3 {
        poll(a);
        if a.pending.values().any(|(_, kind, _)| kind == PLAN) {
            deliver(a, PLAN, one_item());
        }
    }
    assert!(sent(a, APPLY).is_empty());
}

#[test]
fn a_drop_is_read_planned_and_imported_once() {
    let mut a = two();
    let scope = a.expected_scope();
    let refs = json!([{"index":1,"digest":"hash-1"},{"index":2,"digest":"hash-2"}]);
    let args = json!({"paths":["/exports"],"files":refs,"expected_scope":scope});
    let mut write = args.clone();
    write["token"] = json!("verified");
    write["selected"] = json!([1, 2]);
    write["confirm"] = json!(true);
    let all = vec![
        (KIND.to_owned(), json!({"paths":["/exports"]})),
        (PLAN.to_owned(), args),
        (APPLY.to_owned(), write),
    ];
    assert_eq!(a.sent, all);
    // While it runs, neither the page nor another drop or answer sends anything.
    poll(&mut a);
    batch::go(&mut a);
    batch::undo(&mut a);
    drop_in(&mut a, &["/more.csv"]);
    batch::choose(&mut a, 1, |c| c.wallet = Some("w2".into()));
    assert_eq!(a.sent, all);
    deliver(&mut a, APPLY, done(&[1, 2], "u1"));
    poll(&mut a);
    batch::go(&mut a);
    assert_eq!(sent(&a, APPLY).len(), 1);
    assert_eq!(st(&mut a).total().imported, 6);
    assert!(!st(&mut a).open() && st(&mut a).left() == 0);
}

/// A drop on Wallets & sources is the same go. Behind a dialog or privacy mode it is none.
#[test]
fn files_dropped_on_wallets_and_sources_go_to_smart_import() {
    let book = crate::onboarding::model::Identity {
        name: "Book".into(),
        ..Default::default()
    };
    let drop = |a: &mut App| {
        a.route = Route("/connections".into());
        list::dropped(a, &[PathBuf::from("/one.csv")]);
    };
    let mut a = start();
    a.onboarding.identity = Some(book);
    a.ov.add_open = true;
    drop(&mut a);
    a.ov.add_open = false;
    a.prefs.privacy = Privacy::HideAmounts;
    drop(&mut a);
    assert!(a.sent.is_empty() && a.route.path() == "/connections");
    a.prefs.privacy = Privacy::Normal;
    drop(&mut a);
    assert_eq!(a.route.path(), "/imports");
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, one_item());
    assert_eq!(sent(&a, APPLY).len(), 1);
}

/// The column page keeps the list, not a go: nothing is written there or on the way back.
#[test]
fn the_column_page_ends_the_go_and_keeps_the_list() {
    let mut a = planning();
    a.onboarding.identity = Some(Default::default());
    let source = columns::Source::File("/one.csv".into());
    columns::open_row(&mut a, source, None, (None, None));
    assert_eq!(a.route.path(), columns::ROUTE);
    a.navigate("/imports");
    assert!(st(&mut a).go.is_none() && st(&mut a).rows().len() == 1);
    writes_nothing(&mut a);
}

/// Imported, with rows held for review.
fn holding() -> App {
    let mut a = two();
    let mut answer = done(&[1, 2], "u1");
    let row = |id: &str| {
        json!({"transaction_id":id,"date":"2024-01-02","direction":"inbound","amount":"0.02",
        "asset":"BTC","reason":"amount","other":{"label":"CoinTracking","date":"2024-01-02",
        "amount":"0.0201","asset":"BTC"}})
    };
    answer["items"][0]["held"] = json!(3);
    answer["items"][0]["held_rows"] = json!([row("t1"), row("t2")]);
    answer["items"][1]["held"] = json!(1);
    answer["items"][1]["held_rows"] = json!([row("t3")]);
    deliver(&mut a, APPLY, answer);
    a
}

fn held(a: &mut App) -> Vec<String> {
    let held = st(a).held();
    held.iter().map(|(h, _)| h.transaction_id.clone()).collect()
}

#[test]
fn next_drop_keeps_pending_decisions_but_replaces_totals_and_undo() {
    let mut a = holding();
    batch::settle(&mut a, "t2", false);
    drop_in(&mut a, &["/later.csv"]);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert_eq!(held(&mut a), ["t1", "t2", "t3"]);
    assert!(list::review_overflow(&a));
    assert!(st(&mut a).runs.is_empty() && st(&mut a).results.is_empty());
    answered(&mut a, SETTLE, json!({"updated":true}));
    a.send(SETTLE, json!({}), "txd.save");
    answered(
        &mut a,
        SETTLE,
        json!({"transaction_id":"t1","review_status":"completed","excluded":false}),
    );
    assert_eq!(held(&mut a), ["t3"]);
    deliver(&mut a, PLAN, one_item());
    deliver(&mut a, APPLY, done(&[1], "u2"));
    assert_eq!(st(&mut a).total().imported, 3);
    assert_eq!(st(&mut a).runs.len(), 1);
    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/review".into());
    assert!(list::review_card(&a, &a.tk()).is_some());
    batch::settle(&mut a, "t3", true);
    assert_eq!(sent(&a, SETTLE).last().unwrap()["keep_other"], true);
    answered(&mut a, SETTLE, json!({"updated":true}));
    assert!(held(&mut a).is_empty());
    assert!(list::review_overflow(&a));
}

#[test]
fn direct_table_keeps_earlier_review_actions_bounded_and_reachable() {
    let mut a = two();
    let mut result = done(&[1, 2], "u1");
    for (i, entry) in result["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        entry["held"] = json!(30);
        entry["held_rows"] = (0..30)
            .map(|j| json!({"transaction_id": format!("{i}-{j}")}))
            .collect();
    }
    deliver(&mut a, APPLY, result);
    assert!(!list::review_overflow(&a));
    assert!(import_table(&mut a, table("own", Some("/my/otc.csv"))));
    assert!(list::review_overflow(&a));
    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/review".into());
    assert_eq!(held(&mut a).len(), 50);
    assert!(list::review_card(&a, &a.tk()).is_some());
}

#[test]
fn confirmed_wallet_deletion_retires_only_its_current_and_earlier_questions() {
    const DELETE: &str = "ui.wallets.delete";
    let mut a = two();
    let mut first = done(&[1, 2], "u1");
    for (entry, wallet, row) in [(0, "removed", "earlier"), (1, "kept", "other")] {
        let item = &mut first["items"][entry];
        item["wallet_id"] = json!(wallet);
        item["label"] = json!("Same name");
        item["held"] = json!(1);
        item["held_rows"] = json!([{"transaction_id":row}]);
    }
    deliver(&mut a, APPLY, first);
    drop_in(&mut a, &["/next.csv"]);
    deliver(
        &mut a,
        KIND,
        json!({"files":[ready(1, "bitstamp_csv")],"truncated":false}),
    );
    deliver(&mut a, PLAN, one_item());
    let mut next = done(&[1], "u2");
    next["items"][0]["wallet_id"] = json!("removed");
    next["items"][0]["held"] = json!(2);
    next["items"][0]["held_rows"] = json!([{"transaction_id":"current"}]);
    deliver(&mut a, APPLY, next);
    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/connections/removed".into());
    let request = |a: &mut App, id: &str| {
        a.send(
            DELETE,
            json!({"wallet":id,"cascade":true}),
            "wallets.detail.delete",
        );
    };
    request(&mut a, "removed");
    reject(&mut a, DELETE, "conflict");
    request(&mut a, "removed");
    answered(
        &mut a,
        DELETE,
        json!({"wallet":{"id":"removed","deleted":false}}),
    );
    assert_eq!(held(&mut a), ["current", "earlier", "other"]);
    assert!(list::review_overflow(&a));

    request(&mut a, "removed");
    answered(
        &mut a,
        DELETE,
        json!({"wallet":{"id":"removed","deleted":true}}),
    );
    a.route = Route("/review".into());
    assert_eq!(held(&mut a), ["other"]);
    assert_eq!(st(&mut a).summary().held, 1);
    assert!(!list::review_overflow(&a));
    batch::settle(&mut a, "earlier", true);
    batch::settle(&mut a, "current", false);
    assert!(sent(&a, SETTLE).is_empty());
    batch::settle(&mut a, "other", false);
    answered(&mut a, SETTLE, json!({"updated":true}));
    assert!(list::review_card(&a, &a.tk()).is_none());
}

#[test]
fn decisions_in_other_views_retire_receipt_actions_only_after_confirmation() {
    let mut a = holding();
    a.route = Route("/transactions".into());
    let record = |id: &str, status: &str, excluded| json!({"transaction_id":id, "review_status":status, "excluded":excluded});
    a.send(SETTLE, json!({}), "txd.save");
    reject(&mut a, SETTLE, "conflict");
    a.send(SETTLE, json!({}), "txd.save");
    answered(&mut a, SETTLE, record("t1", "review", true));
    assert_eq!(held(&mut a), ["t1", "t2", "t3"]);
    for (id, excluded) in [("t1", true), ("t1", true), ("t3", false)] {
        a.send(SETTLE, json!({}), "txs.exclude");
        answered(&mut a, SETTLE, record(id, "completed", excluded));
    }
    a.route = Route("/review".into());
    assert_eq!(held(&mut a), ["t2"]);
    let entry = st(&mut a).results["hash-1"].as_ref().unwrap();
    assert_eq!((entry.held, entry.excluded), (2, 1));
    a.send(SETTLE, json!({}), "txd.review_note");
    answered(
        &mut a,
        SETTLE,
        json!({"transaction_id":"t2","review_status":null,"excluded":true}),
    );
    assert!(held(&mut a).is_empty());
    a.sent.clear();
    batch::settle(&mut a, "t1", true);
    batch::settle(&mut a, "t3", false);
    assert!(sent(&a, SETTLE).is_empty());
}

#[test]
fn reverting_an_import_answer_reopens_review_through_the_live_queue() {
    const REVERT: &str = "ui.transactions.history.revert";
    let queue = "ui.transactions.list";
    for counts in [true, false] {
        let mut a = two();
        let mut result = done(&[1, 2], "u1");
        result["items"][0]["held"] = json!(1);
        result["items"][0]["held_rows"] = json!([{"transaction_id":"t1"}]);
        deliver(&mut a, APPLY, result);
        batch::settle(&mut a, "t1", counts);
        answered(&mut a, SETTLE, json!({"updated":true}));
        assert!(held(&mut a).is_empty());
        crate::wallets::on_leave(&mut a, "/imports");
        a.route = Route("/transactions".into());
        let revert = |a: &mut App, tag: &str, field: &str| {
            a.send(REVERT, json!({}), "txd.revert");
            answered(
                a,
                REVERT,
                json!({"reverted_fields":[field],"transaction":{
                    "transaction_id":"t1","review_status":"review","excluded":true,
                    "tags":[{"code":tag}]}}),
            );
        };
        revert(&mut a, "other", "review_status");
        revert(&mut a, "import-review", "note");
        assert!(!list::review_overflow(&a));
        revert(&mut a, "import-review", "review_status");
        a.route = Route("/review".into());
        crate::review::poll(&mut a, &mut rune::Tx::default());
        assert_eq!(sent(&a, queue).len(), 1);
        answered(
            &mut a,
            queue,
            json!({"total":1,"txs":[{"transaction_id":"t1"}]}),
        );
        assert!(list::review_card(&a, &a.tk()).is_some());
        a.book_generation += 1;
        crate::review::poll(&mut a, &mut rune::Tx::default());
        answered(&mut a, queue, json!({"total":0,"txs":[]}));
        assert!(list::review_card(&a, &a.tk()).is_none());
    }
}

/// Each held row is one question: its answer is saved, and the row goes.
#[test]
fn held_rows_are_answered_on_the_page() {
    let mut a = holding();
    assert!(st(&mut a).reviewing);
    assert_eq!(held(&mut a), ["t1", "t2", "t3"]);
    batch::settle(&mut a, "t1", false);
    batch::settle(&mut a, "t1", true);
    batch::settle(&mut a, "t3", true);
    let scope = a.expected_scope();
    // Beside the row it may repeat, counting it means that both are real.
    let out = json!({"transaction":"t1","excluded":true,"expected_scope":scope});
    let both =
        json!({"transaction":"t3","excluded":false,"keep_other":true,"expected_scope":scope});
    assert_eq!(sent(&a, SETTLE), vec![&out, &both]);
    // The second answer comes first, and the first is refused: that row stays.
    let ids = waiting(&a, SETTLE);
    drop_answers(&mut a);
    answer(&mut a, &ids[1], SETTLE, json!({"updated":true}));
    refuse(&mut a, &ids[0], "conflict");
    a.pump();
    assert_eq!(held(&mut a), ["t1", "t2"]);
    assert!(st(&mut a).answering.is_empty());
    let entry = st(&mut a).results["hash-2"].as_ref().unwrap();
    assert_eq!((entry.held, entry.held_rows.len()), (0, 0));
    // Answered here, not in another place, and only in view.
    a.prefs.privacy = Privacy::HideAmounts;
    batch::settle(&mut a, "t2", false);
    assert_eq!(sent(&a, SETTLE).len(), 2);
    assert_eq!(sent(&a, APPLY).len(), 1);
}

/// Alone, a row just counts. Where the core set another aside for it, the user hears of it.
#[test]
fn a_held_row_without_another_is_simply_counted() {
    let mut a = two();
    let mut answer = done(&[1, 2], "u1");
    answer["items"][0]["held"] = json!(1);
    answer["items"][0]["held_rows"] = json!([{"transaction_id":"t1","date":"2024-01-02",
        "direction":"inbound","amount":"0.02","asset":"BTC","reason":"order","other":null}]);
    deliver(&mut a, APPLY, answer);
    batch::settle(&mut a, "t1", true);
    let scope = a.expected_scope();
    let args = json!({"transaction":"t1","excluded":false,"expected_scope":scope});
    assert_eq!(sent(&a, SETTLE), vec![&args]);
    let toasts = a.toasts.len();
    answered(&mut a, SETTLE, json!({"updated":true,"set_aside":"t9"}));
    assert_eq!(a.toasts.len(), toasts + 1);
    assert!(held(&mut a).is_empty());
}

/// An answer still counts when the page was left before it came.
#[test]
fn a_held_row_answered_before_leaving_is_gone_on_coming_back() {
    let mut a = holding();
    batch::settle(&mut a, "t2", false);
    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/overview".into());
    answered(&mut a, SETTLE, json!({"updated":true}));
    a.route = Route("/imports".into());
    assert_eq!(held(&mut a), ["t1", "t3"]);
}

/// Beyond the rows an answer lists, the review queue of the transactions has the rest.
#[test]
fn held_rows_beyond_the_list_lead_to_the_review_queue() {
    use crate::transactions::model::Quick;
    let route = list::review_route("A & B");
    assert_eq!(
        route,
        "/transactions?period=all&quick=review_queue&wallet=A%20%26%20B#transactions-table"
    );
    assert_eq!(Quick::ReviewQueue.param(), "review_queue");
}

/// Neither an opened setup nor one closed undone keeps the other files from their import.
#[test]
fn a_setup_neither_blocks_nor_clears_the_list() {
    let mut a = start();
    drop_in(&mut a, &["/private"]);
    let labels = json!({"index":2,"name":"labels.jsonl","format":"bip329","status":"needs_input",
        "reason":"match_labels","digest":"hash-2"});
    let files = json!([ready(1, "bitstamp_csv"), labels]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let question = || json!({"index":1,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question()]));
    open_file(&mut a, 2);
    assert!(a.ov.add_open);
    poll(&mut a);
    a.ov.add_open = false;
    poll(&mut a);
    deliver(&mut a, PLAN, plan(vec![], vec![question()]));
    assert_eq!(st(&mut a).rows().len(), 2);
    batch::choose(&mut a, 1, |c| c.wallet = Some("w1".into()));
    deliver(&mut a, PLAN, one_item());
    assert_eq!(sent(&a, APPLY).len(), 1);
}

#[test]
fn opening_the_page_writes_nothing() {
    let mut a = start();
    for _ in 0..3 {
        assert!(!poll(&mut a));
    }
    assert!(a.sent.is_empty());
}

#[test]
fn coming_back_to_the_page_writes_nothing() {
    // Left while the files were read, or planned.
    let mut a = start();
    drop_in(&mut a, &["/one.csv"]);
    crate::wallets::on_leave(&mut a, "/imports");
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert!(st(&mut a).preview.is_none());
    writes_nothing(&mut a);
    let mut a = planning();
    crate::wallets::on_leave(&mut a, "/imports");
    deliver(&mut a, PLAN, one_item());
    writes_nothing(&mut a);
    // Left with a file that waits: it is there again, still waiting.
    let mut a = half();
    deliver(&mut a, APPLY, done(&[1], "u1"));
    crate::wallets::on_leave(&mut a, "/imports");
    poll(&mut a);
    let item = planned(2, "cointracking_csv", "CoinTracking", None);
    deliver(&mut a, PLAN, plan(vec![item], vec![]));
    poll(&mut a);
    assert_eq!(sent(&a, APPLY).len(), 1);
    assert_eq!((st(&mut a).left(), st(&mut a).runs.len()), (1, 1));
}

#[test]
fn privacy_mode_ends_the_go() {
    for mode in [Privacy::HideAmounts, Privacy::HideAll] {
        // On from the start: nothing is even read.
        let mut a = start();
        a.prefs.privacy = mode;
        drop_in(&mut a, &["/one.csv"]);
        assert!(a.sent.is_empty());
        // Turned on while the files are read, or while they are planned.
        a.prefs.privacy = Privacy::Normal;
        drop_in(&mut a, &["/one.csv"]);
        a.prefs.privacy = mode;
        let files = json!([ready(1, "bitstamp_csv")]);
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        a.prefs.privacy = Privacy::Normal;
        writes_nothing(&mut a);
        let mut a = planning();
        a.prefs.privacy = mode;
        deliver(&mut a, PLAN, one_item());
        a.prefs.privacy = Privacy::Normal;
        writes_nothing(&mut a);
        // On and off again between two answers.
        let mut a = planning();
        a.prefs.privacy = mode;
        poll(&mut a);
        a.prefs.privacy = Privacy::Normal;
        writes_nothing(&mut a);
        // The file is there and waits for the user. No button works while it is hidden.
        assert_eq!(st(&mut a).left(), 1);
        a.prefs.privacy = mode;
        batch::go(&mut a);
        batch::choose(&mut a, 1, |c| c.wallet = Some("w2".into()));
        assert!(sent(&a, APPLY).is_empty() && st(&mut a).choices.is_empty());
        a.prefs.privacy = Privacy::Normal;
        batch::go(&mut a);
        assert_eq!(sent(&a, APPLY).len(), 1);
    }
}

#[test]
fn another_book_ends_the_go() {
    const BOOK: &str = "ui.profiles.snapshot";
    let book = Reply {
        kind: BOOK.into(),
        data: json!({"activeWorkspaceId":"w","activeProfileId":"other"}),
        error: None,
        error_detail: Value::Null,
        elapsed: std::time::Duration::ZERO,
    };
    let mut a = planning();
    a.reads.insert(BOOK.into(), book.clone());
    deliver(&mut a, PLAN, one_item());
    writes_nothing(&mut a);
    // Also when the switch is there and back before the plan is.
    let mut a = planning();
    a.reads.insert(BOOK.into(), book);
    poll(&mut a);
    a.reads.remove(BOOK);
    writes_nothing(&mut a);
    // The app's own switch drops the list with everything in it.
    let mut a = imported();
    a.reset_book_state();
    assert!(st(&mut a).preview.is_none() && st(&mut a).runs.is_empty());
}

#[test]
fn a_dialog_over_the_page_ends_the_go() {
    let mut a = planning();
    a.ov.add_open = true;
    poll(&mut a);
    a.ov.add_open = false;
    writes_nothing(&mut a);
    let mut a = planning();
    assert!(dismiss(&mut a));
    writes_nothing(&mut a);
}

#[test]
fn receipt_separates_prices_known_rows_and_all_holds_including_overflow() {
    let mut a = holding();
    let receipt = st(&mut a).summary();
    assert_eq!(receipt.held, 4);
    assert_eq!(
        receipt.title,
        crate::i18n::tc("connections:inbox.saved", 6, &[])
    );
    assert!(
        receipt
            .detail
            .contains(&crate::i18n::tc("connections:inbox.inBook", 8, &[]))
    );
    batch::settle(&mut a, "t2", false);
    answered(&mut a, SETTLE, json!({"updated":true}));
    assert_eq!(st(&mut a).summary().held, 3);
    assert!(st(&mut a).summary().detail.contains(&crate::i18n::tc(
        "connections:inbox.excluded",
        1,
        &[]
    )));

    let mut a = two();
    let mut receipt = done(&[1, 2], "u1");
    receipt["items"][0]["in_book"] = json!(2);
    let prices = &mut receipt["items"][1];
    prices["wallet_id"] = Value::Null;
    prices["new_wallet"] = json!(false);
    prices["imported"] = json!(0);
    prices["updated"] = json!(5);
    // Both the plan and the result must agree that this was price evidence.
    st(&mut a).plan.as_mut().unwrap().items[1].new_wallet = false;
    deliver(&mut a, APPLY, receipt);
    let text = st(&mut a).summary().detail;
    for (key, n) in [("updated", 1), ("pricesAdded", 5), ("inBook", 8)] {
        assert!(
            text.contains(&crate::i18n::tc(
                &format!("connections:inbox.{key}"),
                n,
                &[]
            )),
            "{text}"
        );
    }
}

#[test]
fn selection_distinguishes_questions_blockers_and_harmless_copies() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1,"bisq_csv"),ready(2,"bitfinex_csv"),ready(3,"river_csv"),
        {"index":4,"format":"unknown","status":"blocked","reason":"limit",
            "detail":{"reason":"columns","maximum":512}},
        {"index":5,"format":"bisq_csv","status":"duplicate","reason":"identical","duplicate_of":1},
        {"index":6,"format":"kraken_csv","status":"skipped","reason":"no_movements"}]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let mut decisions = [1, 2]
        .map(|index| json!({"index":index,"need":"review","detail":{"reason":"companion"}}))
        .to_vec();
    decisions.push(json!({"index":3,"need":"rows","detail":{"reason":"date","row":4}}));
    deliver(&mut a, PLAN, plan(vec![], decisions));
    let receipt = st(&mut a).summary();
    assert_eq!((receipt.questions, receipt.failed), (1, 3));
    st(&mut a).preview.as_mut().unwrap().files[2].can_skip = true;
    let receipt = st(&mut a).summary();
    assert_eq!((receipt.questions, receipt.failed), (2, 2));
    assert!(sent(&a, APPLY).is_empty());
}

#[test]
fn stale_replies_explain_the_specific_cause_and_never_repeat_a_write() {
    for (cause, expected) in [
        ("files_changed", batch::Notice::FileChanged),
        ("book_changed", batch::Notice::BookChanged),
        ("linked_files", batch::Notice::LinkedFiles),
        ("other", batch::Notice::PlanChanged),
    ] {
        let mut a = two();
        let id = pending(&a, APPLY);
        drop_answers(&mut a);
        refuse_as(
            &mut a,
            &id,
            json!({"code":"import_preview_stale","message":"private",
            "details":{"cause":cause}}),
        );
        a.pump();
        assert_eq!(st(&mut a).notice, Some(expected));
        assert_eq!(sent(&a, APPLY).len(), 1);
        assert_eq!(sent(&a, KIND).len(), 2);
    }
}

#[test]
fn a_refused_or_lost_import_is_read_again_and_waits_for_the_user() {
    for (code, notice) in [
        ("import_preview_stale", batch::Notice::PlanChanged),
        ("validation", batch::Notice::Refused),
        ("import_changed_rows", batch::Notice::Conflict),
        ("daemon_exited", batch::Notice::Lost),
    ] {
        let mut a = two();
        reject(&mut a, APPLY, code);
        assert_eq!(st(&mut a).notice, Some(notice));
        assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
        assert_eq!(sent(&a, KIND).len(), 2);
        let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        // The first file is in the book after all.
        let mut known = planned(1, "bitstamp_csv", "Bitstamp", Some("w1"));
        known["imported"] = json!(0);
        known["updated"] = json!(0);
        let open = planned(2, "cointracking_csv", "CoinTracking", None);
        deliver(&mut a, PLAN, plan(vec![known, open], vec![]));
        poll(&mut a);
        assert_eq!(sent(&a, APPLY).len(), 1);
        assert_eq!(st(&mut a).left(), 1);
        batch::go(&mut a);
        batch::go(&mut a);
        assert_eq!(sent(&a, APPLY).len(), 2);
        assert!(st(&mut a).notice.is_none());
    }
}

#[test]
fn only_an_unanswered_import_needs_the_live_queue_after_replanning() {
    for (code, uncertain) in [("daemon_exited", true), ("validation", false)] {
        let mut a = two();
        reject(&mut a, APPLY, code);
        let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        deliver(&mut a, PLAN, plan(vec![], vec![]));
        assert!(held(&mut a).is_empty());
        crate::wallets::on_leave(&mut a, "/imports");
        a.route = Route("/review".into());
        crate::review::poll(&mut a, &mut rune::Tx::default());
        let queue = "ui.transactions.list";
        assert_eq!(sent(&a, queue).len(), usize::from(uncertain));
        if uncertain {
            answered(&mut a, queue, json!({"total":1,"txs":[{"id":"t1"}]}));
            assert!(list::review_card(&a, &a.tk()).is_some());
        }
        assert_eq!(sent(&a, APPLY).len(), 1);
    }
}

#[test]
fn an_answer_imports_its_file_at_once() {
    let mut a = planning();
    let question = json!({"index":1,"need":"wallet","wallets":["w1","w2"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    assert!(sent(&a, APPLY).is_empty() && st(&mut a).go.is_none());
    batch::choose(&mut a, 1, |c| c.wallet = Some("w1".into()));
    batch::choose(&mut a, 1, |c| c.wallet = Some("w2".into()));
    assert_eq!(sent(&a, PLAN).len(), 2);
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":1,"wallet":"w1"}])
    );
    deliver(&mut a, PLAN, one_item());
    assert_eq!(sent(&a, APPLY).len(), 1);
    assert_eq!(sent(&a, APPLY)[0]["choices"], sent(&a, PLAN)[1]["choices"]);
}

/// The same contents again bring nothing new, even beside files that still ask.
#[test]
fn a_file_dropped_again_is_already_there() {
    let mut a = start();
    drop_in(&mut a, &["/one.csv", "/two.csv"]);
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(
        &mut a,
        KIND,
        json!({"files":files.clone(),"truncated":false}),
    );
    st(&mut a).preview.as_mut().unwrap().files[0].name = Some("one.csv".into());
    let question = || json!({"index":2,"need":"wallet","wallets":["w1"]});
    let first = planned(1, "bitstamp_csv", "Bitstamp", None);
    deliver(&mut a, PLAN, plan(vec![first], vec![question()]));
    deliver(&mut a, APPLY, done(&[1], "u1"));
    assert_eq!(st(&mut a).total().imported, 3);
    drop_in(&mut a, &["/one.csv"]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let mut nothing = planned(1, "bitstamp_csv", "Bitstamp", Some("made"));
    nothing["imported"] = json!(0);
    nothing["updated"] = json!(0);
    deliver(&mut a, PLAN, plan(vec![nothing.clone()], vec![question()]));
    assert_eq!(sent(&a, APPLY)[1]["selected"], json!([1]));
    deliver(&mut a, APPLY, json!({"items":[nothing],"undo":null}));
    let total = st(&mut a).total();
    assert_eq!((total.imported, total.updated), (0, 0));
    assert!(st(&mut a).results["hash-1"].as_ref().unwrap().idle());
    // The earlier import can still be undone, and then the file is new again.
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    assert!(st(&mut a).undone.contains("hash-1"));
}

/// What a second import found in the book is gone again with the first one's Undo.
#[test]
fn undo_takes_an_import_that_brought_nothing_along() {
    let mut a = half();
    deliver(&mut a, APPLY, done(&[1], "u1"));
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    batch::choose(&mut a, 2, |c| c.wallet = Some("w1".into()));
    let mut nothing = planned(2, "cointracking_csv", "Bitstamp", Some("w1"));
    nothing["imported"] = json!(0);
    nothing["updated"] = json!(0);
    deliver(&mut a, PLAN, plan(vec![nothing.clone()], vec![]));
    deliver(&mut a, APPLY, json!({"items":[nothing],"undo":null}));
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    assert_eq!(sent(&a, UNDO).len(), 1);
    assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
    assert!(st(&mut a).results.is_empty() && !st(&mut a).working());
}

#[test]
fn history_undo_stops_the_matching_drop_without_sending_another_request() {
    let mut a = imported();
    super::super::reversed(&mut a, "other");
    assert_eq!(st(&mut a).runs.len(), 1);
    super::super::reversed(&mut a, "u1");
    assert!(st(&mut a).runs.is_empty());
    assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
    assert!(sent(&a, UNDO).is_empty());
}

#[test]
fn history_undo_retires_questions_across_drops_and_expires_the_current_plan() {
    let mut a = holding();
    st(&mut a).clear_files();
    st(&mut a).clear_files();
    assert_eq!(held(&mut a).len(), 3);
    super::super::reversed(&mut a, "u1");
    assert!(held(&mut a).is_empty());

    let mut a = planning();
    let question = json!({"index":1,"need":"wallet","wallets":["w1","w2"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    assert!(st(&mut a).plan.as_ref().unwrap().current());
    super::super::reversed(&mut a, "other");
    assert!(!st(&mut a).plan.as_ref().unwrap().current());
}

#[test]
fn undone_files_are_told_from_those_that_never_were_in() {
    let mut a = imported();
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":6}));
    let items = || {
        vec![
            planned(1, "bitstamp_csv", "Bitstamp", Some("w1")),
            planned(2, "cointracking_csv", "CoinTracking", None),
        ]
    };
    deliver(&mut a, PLAN, plan(items(), vec![]));
    assert!(st(&mut a).all_undone());
    batch::go(&mut a);
    reject(&mut a, APPLY, "validation");
    assert!(st(&mut a).undone.contains("hash-1"));
    let mut a = two();
    reject(&mut a, APPLY, "validation");
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, plan(items(), vec![]));
    assert!(st(&mut a).left() == 2 && !st(&mut a).all_undone());
}

/// A bad row keeps its file out until the user says to go on without it.
#[test]
fn the_other_rows_of_a_file_are_imported_when_asked() {
    let mut a = planning();
    // Only where the core says that no other row depends on it.
    let can = |a: &mut App| st(a).item(1).unwrap().can_skip;
    assert!(!can(&mut a));
    st(&mut a).preview.as_mut().unwrap().files[0].can_skip = true;
    assert!(can(&mut a));
    let bad = json!({"index":1,"need":"rows","detail":{"row":2,"reason":"date"}});
    deliver(&mut a, PLAN, plan(vec![], vec![bad]));
    assert!(sent(&a, APPLY).is_empty());
    batch::choose(&mut a, 1, |c| c.skip_rows = true);
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":1,"rows":"skip"}])
    );
    let mut item = planned(1, "bitstamp_csv", "Bitstamp", Some("w1"));
    item["left_out"] = json!([{"reason":"unreadable","count":1}]);
    deliver(&mut a, PLAN, plan(vec![item], vec![]));
    assert_eq!(sent(&a, APPLY).len(), 1);
}

/// One of Bisq's exports asks for the other, which joins it; then both ask one question.
#[test]
fn the_missing_bisq_export_joins_the_list() {
    let mut a = start();
    drop_in(&mut a, &["/transactions.csv"]);
    let files = json!([ready(1, "bisq_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let alone = json!({"index":1,"need":"review","detail":{"reason":"companion"}});
    deliver(&mut a, PLAN, plan(vec![], vec![alone]));
    let list = st(&mut a);
    assert!(matches!(
        list.status(list.item(1).unwrap()),
        batch::Status::Needs(Need::Companion, _)
    ));
    drop_in(&mut a, &["/tradeHistory.csv"]);
    let both = json!({"paths":["/transactions.csv","/tradeHistory.csv"]});
    assert_eq!(sent(&a, KIND)[1], &both);
    let files = json!([ready(1, "bisq_csv"), ready(2, "bisq_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let zones = [1, 2].map(|n| json!({"index":n,"need":"timezone","files":[1,2]}));
    deliver(&mut a, PLAN, plan(vec![], zones.to_vec()));
    let list = st(&mut a);
    assert_eq!(list.questions(), 1);
    let from = list.question_from(list.item(2).unwrap());
    assert_eq!(from.map(|i| i.index), Some(1));
    assert!(list.question_from(list.item(1).unwrap()).is_none());
}

#[cfg(feature = "tooling")]
#[test]
fn bisq_imports_without_a_clock_prompt_and_undo_allows_a_correction() {
    let size = (920., 700.);
    let spec = rune::AppSpec::new("imports", size, start, |a, cx| {
        let mut layer = Vec::new();
        let body = super::super::view(a, cx, &a.tk(), &mut layer);
        rune_kit::root(body, layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.onboarding.identity = Some(Default::default());
    rt.frame(1. / 60.);
    let items = || {
        [1, 2].map(|n| {
            let mut item = planned(n, "bisq_csv", "Bisq", Some("w1"));
            item["export_group"] = json!([1, 2]);
            item["timezone"] = json!("Europe/Vienna");
            item
        })
    };
    rt.update(move |a, _| {
        drop_in(a, &["/exports"]);
        let files = [1, 2].map(|n| ready(n, "bisq_csv"));
        deliver(a, KIND, json!({"files":files,"truncated":false}));
        deliver(a, PLAN, plan(items().to_vec(), vec![]));
        assert_eq!(sent(a, APPLY)[0]["selected"], json!([1, 2]));
        deliver(a, APPLY, json!({"items":items(),"undo":"u1"}));
    });
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-need-1").is_none());
    rt.click("inbox-receipts");
    rt.frame(1. / 60.);
    rt.click("inbox-file-1");
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-clock-1").is_some());
    rt.click("inbox-actions");
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    rt.click("inbox-actions-list-item3");
    assert_eq!(sent(&rt.state, UNDO).len(), 1);
    rt.update(move |a, _| {
        deliver(a, UNDO, json!({"removed":3}));
        deliver(a, PLAN, plan(items().to_vec(), vec![]));
    });
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-zone-1").is_some());
    rt.click("inbox-zone-1");
    rt.frame(1. / 60.);
    assert_eq!(
        rt.state.wallets.imports.inbox.menu,
        Some(list::Menu::Zone(1))
    );
    rt.update(|a, _| batch::choose(a, 1, |c| c.timezone = Some("UTC".into())));
    assert_eq!(sent(&rt.state, APPLY).len(), 1);
    assert_eq!(
        sent(&rt.state, PLAN).last().unwrap()["choices"],
        json!([{"index":1,"timezone":"UTC"},{"index":2,"timezone":"UTC"}])
    );
}

#[test]
fn provider_exports_that_need_correction_stay_in_smart_import() {
    for format in [
        "kraken_csv",
        "river_csv",
        "bitstamp_csv",
        "cointracking_csv",
        "relai_csv",
        "bisq_csv",
        "strike_csv",
        "coinosv3_csv",
    ] {
        for need in [Some("review"), Some("setup"), Some("rows"), None] {
            let mut a = start();
            drop_in(&mut a, &["/export-1.csv"]);
            let files = [ready(1, format)];
            deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
            let questions = need
                .into_iter()
                .map(|n| json!({"index":1,"need":n}))
                .collect();
            deliver(&mut a, PLAN, plan(vec![], questions));
            let list = st(&mut a);
            assert!(matches!(
                list.status(list.item(1).unwrap()),
                batch::Status::Needs(Need::Rows, _)
            ));
            open_file(&mut a, 1);
            assert!(!a.ov.add_open);
            assert!(sent(&a, APPLY).is_empty());
        }
    }
}

#[test]
fn a_linked_bisq_pair_asks_for_its_wallet_once() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = [1, 2].map(|n| ready(n, "bisq_csv"));
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let questions =
        [1, 2].map(|n| json!({"index":n,"need":"wallet","wallets":["w1","w2"],"files":[1,2]}));
    deliver(&mut a, PLAN, plan(vec![], questions.to_vec()));
    assert_eq!(st(&mut a).questions(), 1);
    batch::choose(&mut a, 1, |c| c.wallet = Some("w1".into()));
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":1,"wallet":"w1"},{"index":2,"wallet":"w1"}])
    );
}

#[test]
fn a_history_repair_uses_the_zone_that_revealed_the_bad_amount() {
    let mut a = start();
    a.onboarding.identity = Some(Default::default());
    drop_in(&mut a, &["/files/export-1.csv"]);
    let mut file = ready(1, "history_revolut");
    file["status"] = json!("needs_input");
    file["reason"] = json!("choose_timezone");
    deliver(&mut a, KIND, json!({"files":[file],"truncated":false}));
    deliver(
        &mut a,
        PLAN,
        plan(vec![], vec![json!({"index":1,"need":"timezone"})]),
    );
    assert!(!st(&mut a).item(1).unwrap().correctable());
    batch::choose(&mut a, 1, |c| c.timezone = Some("Europe/Vienna".into()));
    file["reason"] = json!("review_rows");
    file["can_repair"] = json!(true);
    let mut next = plan(
        vec![],
        vec![json!({"index":1,"need":"rows","detail":{"reason":"amount","row":1}})],
    );
    next["files"] = json!([file]);
    deliver(&mut a, PLAN, next);
    assert!(st(&mut a).item(1).unwrap().correctable());
    open_file(&mut a, 1);
    assert_eq!(
        sent(&a, "ui.wallets.table_match")[0]["plan"],
        json!({"repair":"hash-1","timezone":"Europe/Vienna"})
    );
    assert!(sent(&a, APPLY).is_empty());
}

/// Bisq's two exports ask for one time zone: one answer imports both.
#[test]
fn one_time_zone_answers_for_the_exports_that_go_together() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = [1, 2].map(|n| ready(n, "bisq_csv"));
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let questions = [1, 2].map(|n| json!({"index":n,"need":"timezone"}));
    deliver(&mut a, PLAN, plan(vec![], questions.to_vec()));
    batch::choose(&mut a, 2, |c| c.timezone = Some("Europe/Vienna".into()));
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":1,"timezone":"Europe/Vienna"},{"index":2,"timezone":"Europe/Vienna"}])
    );
    let items = [1, 2].map(|n| {
        let mut item = planned(n, "bisq_csv", "Bisq", None);
        item["export_group"] = json!([1, 2]);
        item
    });
    deliver(&mut a, PLAN, plan(items.to_vec(), vec![]));
    assert_eq!(sent(&a, APPLY)[0]["selected"], json!([1, 2]));
}

/// A file that privacy mode kept out waits for Import: an answer or a drop is for its own file.
#[test]
fn a_go_for_one_file_leaves_the_waiting_ones() {
    let waiting = || planned(1, "bitstamp_csv", "Bitstamp", Some("w1"));
    let question = || json!({"index":2,"need":"wallet","wallets":["w1"]});
    let start = || {
        let mut a = start();
        drop_in(&mut a, &["/one.csv", "/two.csv"]);
        let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        a.prefs.privacy = Privacy::HideAmounts;
        deliver(&mut a, PLAN, plan(vec![waiting()], vec![question()]));
        a.prefs.privacy = Privacy::Normal;
        poll(&mut a);
        deliver(&mut a, PLAN, plan(vec![waiting()], vec![question()]));
        assert!(sent(&a, APPLY).is_empty());
        a
    };
    let mut a = start();
    batch::choose(&mut a, 2, |c| c.wallet = Some("w1".into()));
    let two = planned(2, "cointracking_csv", "Bitstamp", Some("w1"));
    deliver(&mut a, PLAN, plan(vec![waiting(), two], vec![]));
    assert_eq!(sent(&a, APPLY)[0]["selected"], json!([2]));
    let mut a = start();
    drop_in(&mut a, &["/three.csv"]);
    let files = json!([
        ready(1, "bitstamp_csv"),
        ready(2, "cointracking_csv"),
        ready(3, "river_csv")
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let three = planned(3, "river_csv", "River", None);
    deliver(&mut a, PLAN, plan(vec![waiting(), three], vec![question()]));
    assert_eq!(sent(&a, APPLY)[0]["selected"], json!([3]));
}

#[test]
fn retry_reads_the_failed_drop_and_preserves_the_visible_list_until_success() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    reject(&mut a, KIND, "validation");
    retry(&mut a);
    retry(&mut a);
    assert_eq!(sent(&a, KIND).len(), 2);
    assert_eq!(sent(&a, KIND)[1], &json!({"paths":["/exports"]}));
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let question = json!({"index":1,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    drop_in(&mut a, &["/more.csv"]);
    reject(&mut a, KIND, "validation");
    assert_eq!(st(&mut a).paths, ["/exports"]);
    assert_eq!(st(&mut a).rows().len(), 1);
    retry(&mut a);
    assert_eq!(
        sent(&a, KIND)[3],
        &json!({"paths":["/exports","/more.csv"]})
    );
}

#[test]
fn changed_files_stay_stopped_across_folder_rescans_even_with_duplicate_names() {
    let mut a = imported();
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":6}));
    deliver(&mut a, PLAN, one_item());
    drop_in(&mut a, &["/more.csv"]);
    let mut changed = ready(1, "bitstamp_csv");
    changed["digest"] = json!("changed");
    let mut other = ready(2, "bitstamp_csv");
    other["name"] = changed["name"].clone();
    other["digest"] = json!("ambiguous");
    let files = json!([changed, other, ready(3, "river_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let items = vec![
        planned(1, "bitstamp_csv", "Bitstamp", Some("w1")),
        planned(2, "bitstamp_csv", "Bitstamp", Some("w1")),
        planned(3, "river_csv", "River", None),
    ];
    deliver(&mut a, PLAN, plan(items, vec![]));
    assert_eq!(sent(&a, APPLY)[1]["selected"], json!([3]));
}

#[test]
fn undo_takes_back_the_import_and_nothing_goes_again_by_itself() {
    let mut a = imported();
    batch::undo(&mut a);
    batch::undo(&mut a);
    let scope = a.expected_scope();
    let args = json!({"undo":"u1","expected_scope":scope,"confirm":true});
    assert_eq!(sent(&a, UNDO), vec![&args]);
    let taken = json!({"removed":6,"restored":2,"wallets_removed":1,
        "journals":{"status":"failed","error":{"message":"Journal unavailable"}}});
    deliver(&mut a, UNDO, taken);
    assert!(a.shell.journals_failed.is_some() && st(&mut a).behind);
    assert!(st(&mut a).results.is_empty() && st(&mut a).runs.is_empty());
    let items = vec![
        planned(1, "bitstamp_csv", "Bitstamp", Some("w1")),
        planned(2, "cointracking_csv", "CoinTracking", None),
    ];
    deliver(&mut a, PLAN, plan(items.clone(), vec![]));
    poll(&mut a);
    assert_eq!((sent(&a, APPLY).len(), st(&mut a).left()), (1, 2));
    // Its wallet can be changed first; that alone imports nothing.
    batch::choose(&mut a, 2, |c| c.label = Some("Old trades".into()));
    deliver(&mut a, PLAN, plan(items.clone(), vec![]));
    assert_eq!(sent(&a, APPLY).len(), 1);
    // Another file goes alone, the undone ones stay.
    drop_in(&mut a, &["/more.csv"]);
    let files = json!([
        ready(1, "bitstamp_csv"),
        ready(2, "cointracking_csv"),
        ready(3, "river_csv")
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let mut more = items;
    more.push(planned(3, "river_csv", "River", None));
    deliver(&mut a, PLAN, plan(more, vec![]));
    assert_eq!(sent(&a, APPLY)[1]["selected"], json!([3]));
    deliver(&mut a, APPLY, done(&[3], "u2"));
    let items = vec![
        planned(1, "bitstamp_csv", "Bitstamp", Some("w1")),
        planned(2, "cointracking_csv", "Old trades", None),
    ];
    deliver(&mut a, PLAN, plan(items, vec![]));
    batch::go(&mut a);
    let again = sent(&a, APPLY)[2];
    assert_eq!(again["selected"], json!([1, 2]));
    assert_eq!(again["choices"], json!([{"index":2,"label":"Old trades"}]));
}

/// A drop with a question is two imports; one Undo takes both back, the newest first.
#[test]
fn undo_takes_back_every_import_of_the_list() {
    let mut a = half();
    deliver(&mut a, APPLY, done(&[1], "u1"));
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    batch::choose(&mut a, 2, |c| c.wallet = Some("made".into()));
    let item = planned(2, "cointracking_csv", "Bitstamp", Some("made"));
    deliver(&mut a, PLAN, plan(vec![item], vec![]));
    deliver(&mut a, APPLY, done(&[2], "u2"));
    batch::undo(&mut a);
    reject(&mut a, UNDO, "database_busy");
    assert_eq!(st(&mut a).notice, Some(batch::Notice::UndoRetry));
    assert_eq!(st(&mut a).runs.len(), 2);
    assert!(!st(&mut a).undoing);
    assert_eq!(sent(&a, UNDO).len(), 1);
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    deliver(&mut a, UNDO, json!({"removed":3}));
    let ids: Vec<_> = sent(&a, UNDO).iter().map(|v| v["undo"].clone()).collect();
    assert_eq!(ids, ["u2", "u2", "u1"]);
    assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
    // The answer named a wallet the Undo removed.
    assert!(st(&mut a).choices.is_empty());
}

fn expire_undo(a: &mut App) {
    let id = pending(a, UNDO);
    drop_answers(a);
    refuse_as(
        a,
        &id,
        json!({"code":"inbox_undo_unavailable","message":"Expired",
        "details":{"cause":"expired"}}),
    );
    a.pump();
}

#[test]
fn history_still_identifies_receipts_after_quick_undo_expires() {
    for replace in [false, true] {
        let mut a = holding();
        batch::undo(&mut a);
        expire_undo(&mut a);
        st(&mut a).leave();
        batch::undo(&mut a);
        assert_eq!(sent(&a, UNDO).len(), 1);
        if replace {
            st(&mut a).clear_files();
        }
        super::super::reversed(&mut a, "other");
        assert_eq!(held(&mut a), ["t1", "t2", "t3"]);
        super::super::reversed(&mut a, "u1");
        assert!(held(&mut a).is_empty());
        if !replace {
            assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
        }
    }
}

#[test]
fn a_refused_undo_changes_nothing_and_names_the_import_runs() {
    let mut a = imported();
    batch::undo(&mut a);
    let id = pending(&a, UNDO);
    drop_answers(&mut a);
    let error = json!({"code":"conflict","message":"Changed since",
        "details":{"cause":"changed_since"}});
    refuse_as(&mut a, &id, error);
    a.pump();
    let wallets = || ["made".to_owned()].into();
    let list = st(&mut a);
    assert_eq!(list.notice, Some(batch::Notice::Changed(wallets())));
    assert_eq!((list.runs.len(), list.results.len()), (1, 2));
    assert!(!list.working());
    // The daemon explicitly reports the token expired.
    batch::undo(&mut a);
    expire_undo(&mut a);
    let list = st(&mut a);
    assert_eq!(list.notice, Some(batch::Notice::Gone(wallets())));
    assert_eq!((list.runs.len(), list.results.len()), (0, 2));
    assert_eq!((sent(&a, KIND).len(), sent(&a, APPLY).len()), (1, 1));
}

/// A core that remembers only the last import: that one is undone, the one before stays as it is.
#[test]
fn an_undo_that_covers_only_the_last_import_leaves_the_others_as_they_are() {
    let mut a = half();
    deliver(&mut a, APPLY, done(&[1], "u1"));
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    batch::choose(&mut a, 2, |c| c.wallet = Some("w1".into()));
    let item = planned(2, "cointracking_csv", "Bitstamp", Some("w1"));
    deliver(&mut a, PLAN, plan(vec![item.clone()], vec![]));
    deliver(&mut a, APPLY, done(&[2], "u2"));
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    expire_undo(&mut a);
    deliver(&mut a, PLAN, plan(vec![item], vec![]));
    assert_eq!(stopped(&mut a), ["hash-2"]);
    let list = st(&mut a);
    assert!(list.results.contains_key("hash-1") && !list.working());
    assert_eq!(list.left(), 1);
    assert!(matches!(list.notice, Some(batch::Notice::Gone(_))));
    assert_eq!(sent(&a, APPLY).len(), 2);
}

/// A lost Undo is not sent again, and one half done does not go on behind privacy mode.
#[test]
fn an_undo_goes_on_only_in_view_and_never_twice() {
    let mut a = imported();
    batch::undo(&mut a);
    reject(&mut a, UNDO, "daemon_exited");
    assert_eq!(st(&mut a).notice, Some(batch::Notice::Lost));
    assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
    assert_eq!((sent(&a, KIND).len(), sent(&a, UNDO).len()), (2, 1));
    let mut a = imported();
    st(&mut a).runs.insert(
        0,
        batch::Run {
            undo: "u0".into(),
            files: vec![],
            created: Default::default(),
        },
    );
    batch::undo(&mut a);
    a.prefs.privacy = Privacy::HideAmounts;
    deliver(&mut a, UNDO, json!({"removed":6}));
    a.prefs.privacy = Privacy::Normal;
    poll(&mut a);
    assert_eq!((sent(&a, UNDO).len(), sent(&a, APPLY).len()), (1, 1));
    assert!(!st(&mut a).working());
}

#[test]
fn a_lost_undo_checks_live_review_even_for_one_held_row() {
    for replaced in [false, true] {
        let mut a = half();
        let mut result = done(&[1], "u1");
        result["items"][0]["held"] = json!(1);
        result["items"][0]["held_rows"] = json!([{"transaction_id":"t1"}]);
        deliver(&mut a, APPLY, result);
        if replaced {
            drop_in(&mut a, &["/other.csv"]);
            let mut changed = ready(1, "bitstamp_csv");
            changed["digest"] = json!("changed");
            let files = json!([
                changed,
                ready(2, "cointracking_csv"),
                ready(3, "kraken_csv")
            ]);
            deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
            deliver(&mut a, PLAN, plan(vec![], vec![]));
        }
        assert_eq!(held(&mut a), ["t1"]);
        assert!(!list::review_overflow(&a));
        batch::undo(&mut a);
        reject(&mut a, UNDO, "daemon_exited");
        assert!(list::review_overflow(&a));
        // The row may no longer exist. Don't send an answer from the old receipt.
        assert!(held(&mut a).is_empty());
        crate::wallets::on_leave(&mut a, "/imports");
        a.route = Route("/review".into());
        crate::review::poll(&mut a, &mut rune::Tx::default());
        let queue = "ui.transactions.list";
        assert_eq!(sent(&a, queue).last().unwrap()["status"], "review");
        answered(&mut a, queue, json!({"total":1,"txs":[{"id":"t1"}]}));
        assert!(list::review_card(&a, &a.tk()).is_some());
        a.book_generation += 1;
        crate::review::poll(&mut a, &mut rune::Tx::default());
        answered(&mut a, queue, json!({"total":0,"txs":[]}));
        assert!(list::review_card(&a, &a.tk()).is_none());
        assert_eq!(sent(&a, UNDO).len(), 1);
    }
}

#[test]
fn a_lost_undo_rechecks_the_renamed_destination_without_creating_a_second_wallet() {
    let mut a = imported();
    batch::rename(&mut a, 1, "Old trades");
    answered(&mut a, "ui.wallets.update", json!({"id":"made"}));
    batch::undo(&mut a);
    reject(&mut a, UNDO, "daemon_exited");
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let choices = &sent(&a, PLAN).last().unwrap()["choices"];
    for i in [0, 1] {
        assert_eq!(choices[i]["wallet"], "made");
    }
    // If Undo did commit, the core asks for a destination. Import cannot
    // silently create another wallet in response to that question.
    let missing =
        |index| json!({"index":index,"need":"wallet","detail":{"reason":"unknown_wallet"}});
    deliver(&mut a, PLAN, plan(vec![], vec![missing(1), missing(2)]));
    batch::go(&mut a);
    assert_eq!(sent(&a, APPLY).len(), 1);
    assert_eq!(st(&mut a).questions(), 2);
}

#[test]
fn losing_the_latest_undo_keeps_the_earlier_import_and_its_destination() {
    let mut a = half();
    deliver(&mut a, APPLY, done(&[1], "u1"));
    batch::rename(&mut a, 1, "Old trades");
    answered(&mut a, "ui.wallets.update", json!({"id":"made"}));
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    batch::choose(&mut a, 2, |c| c.wallet = Some("new".into()));
    let item = planned(2, "cointracking_csv", "Second", None);
    deliver(&mut a, PLAN, plan(vec![item], vec![]));
    let mut second = done(&[2], "u2");
    second["items"][0]["wallet_id"] = json!("second");
    deliver(&mut a, APPLY, second);
    batch::undo(&mut a);
    reject(&mut a, UNDO, "daemon_exited");
    assert_eq!(sent(&a, UNDO).len(), 1);
    assert_eq!(stopped(&mut a), ["hash-2"]);
    assert!(st(&mut a).results.contains_key("hash-1"));
    assert_eq!(st(&mut a).choices["hash-1"].wallet.as_deref(), Some("made"));
    assert_eq!(
        st(&mut a).choices["hash-2"].wallet.as_deref(),
        Some("second")
    );
}

/// All of an import or nothing: a file its answer leaves out, as one without a new row, is done.
#[test]
fn every_file_of_an_import_is_done() {
    let mut a = two();
    deliver(&mut a, APPLY, done(&[2], "u1"));
    assert!(!st(&mut a).open());
    let known = st(&mut a).results["hash-1"].as_ref().unwrap();
    assert_eq!(known.label, "Bitstamp");
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
}

/// A core that says nothing to undo, or that knows no Undo yet, leaves the button away.
#[test]
fn an_import_without_an_undo_id_cannot_be_undone() {
    let mut a = two();
    let mut answer = done(&[1, 2], "u1");
    answer["undo"] = Value::Null;
    deliver(&mut a, APPLY, answer);
    assert!(st(&mut a).runs.is_empty());
    batch::undo(&mut a);
    assert!(sent(&a, UNDO).is_empty());
}

#[test]
fn redropping_a_folder_preserves_outstanding_receipt_questions() {
    let mut a = half();
    let mut answer = done(&[1], "u1");
    answer["items"][0]["held"] = json!(2);
    answer["items"][0]["held_rows"] = json!([{"transaction_id":"t1"}]);
    deliver(&mut a, APPLY, answer);
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert_eq!(
        sent(&a, PLAN).last().unwrap()["files"],
        json!([{"index":2,"digest":"hash-2"}])
    );
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    assert_eq!(held(&mut a), ["t1"]);
    assert_eq!(st(&mut a).summary().held, 2);
    assert_eq!(sent(&a, APPLY).len(), 1);
}

#[test]
fn adding_an_unrelated_file_keeps_questions_from_a_changed_previous_export() {
    let mut a = half();
    let mut answer = done(&[1], "u1");
    answer["items"][0]["held"] = json!(1);
    answer["items"][0]["held_rows"] = json!([{"transaction_id":"t1"}]);
    deliver(&mut a, APPLY, answer);

    drop_in(&mut a, &["/other.csv"]);
    assert_eq!(
        sent(&a, KIND).last().unwrap()["paths"],
        json!(["/exports", "/other.csv"])
    );
    let mut changed = ready(1, "bitstamp_csv");
    changed["digest"] = json!("changed");
    let files = json!([
        changed,
        ready(2, "cointracking_csv"),
        ready(3, "kraken_csv")
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert_eq!(held(&mut a), ["t1"]);
    assert_eq!(st(&mut a).summary().held, 1);
    assert!(!list::review_overflow(&a));

    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/review".into());
    assert!(list::review_card(&a, &a.tk()).is_some());
    batch::settle(&mut a, "t1", false);
    answered(&mut a, SETTLE, json!({"updated":true}));
    assert!(list::review_card(&a, &a.tk()).is_none());
}

#[test]
fn replacing_an_export_keeps_its_questions_until_the_import_is_undone() {
    let mut a = half();
    let mut answer = done(&[1], "u1");
    answer["items"][0]["held"] = json!(1);
    answer["items"][0]["held_rows"] = json!([{"transaction_id":"t1"}]);
    deliver(&mut a, APPLY, answer);
    drop_in(&mut a, &["/exports"]);
    let mut replacement = ready(1, "bitstamp_csv");
    replacement["digest"] = json!("changed");
    let files = json!([replacement, ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    let first = planned(1, "bitstamp_csv", "Bitstamp", Some("made"));
    deliver(&mut a, PLAN, plan(vec![first], vec![question]));
    deliver(&mut a, APPLY, done(&[1], "u2"));
    assert_eq!(held(&mut a), ["t1"]);
    assert_eq!(st(&mut a).total().imported, 3);
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    assert_eq!(held(&mut a), ["t1"]);
    deliver(&mut a, UNDO, json!({"removed":3}));
    assert!(held(&mut a).is_empty());
}

#[test]
fn undo_remembers_a_renamed_wallet_after_redrop_replaces_its_receipt() {
    let mut a = half();
    deliver(&mut a, APPLY, done(&[1], "u1"));
    batch::rename(&mut a, 1, "Old trades");
    answered(&mut a, "ui.wallets.update", json!({"id":"made"}));
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let mut same = planned(1, "bitstamp_csv", "Old trades", Some("made"));
    same["imported"] = json!(0);
    same["updated"] = json!(0);
    let question = json!({"index":2,"need":"wallet","wallets":["w1"]});
    deliver(&mut a, PLAN, plan(vec![same.clone()], vec![question]));
    deliver(&mut a, APPLY, json!({"items":[same],"undo":null}));
    assert!(!st(&mut a).results["hash-1"].as_ref().unwrap().new_wallet);
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":3}));
    assert_eq!(
        sent(&a, PLAN).last().unwrap()["choices"][0],
        json!({"index":1,"wallet":"new","label":"Old trades"})
    );
}

#[test]
fn a_joined_import_does_not_offer_to_rename_the_existing_wallet() {
    let mut a = half();
    let mut joined = planned(1, "bitstamp_csv", "Existing", Some("w1"));
    joined["destination"] = json!("matched");
    deliver(&mut a, APPLY, json!({"items":[joined],"undo":"u1"}));
    assert!(!st(&mut a).results["hash-1"].as_ref().unwrap().new_wallet);
    batch::rename(&mut a, 1, "New name");
    assert!(sent(&a, "ui.wallets.update").is_empty());
}

#[test]
fn a_new_wallet_is_named_in_its_row() {
    const UPDATE: &str = "ui.wallets.update";
    let mut a = imported();
    batch::rename(&mut a, 1, "Bitstamp");
    assert!(sent(&a, UPDATE).is_empty());
    batch::rename(&mut a, 1, "Old trades");
    let scope = a.expected_scope();
    assert_eq!(
        sent(&a, UPDATE),
        vec![
            &json!({"wallet":"made","label":"Old trades","expected_wallet_id":"made",
            "expected_scope":scope})
        ]
    );
    answered(&mut a, UPDATE, json!({"id":"made"}));
    let labels: Vec<_> = st(&mut a).results.values().flatten().collect();
    assert!(labels.iter().all(|e| e.label == "Old trades"));
    for key in ["hash-1", "hash-2"] {
        assert_eq!(st(&mut a).choices[key].wallet.as_deref(), Some("made"));
    }
    // After Undo and Import again it keeps the name.
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({"removed":6}));
    let named = json!({"index":1,"wallet":"new","label":"Old trades"});
    assert_eq!(sent(&a, PLAN).last().unwrap()["choices"][0], named);
}

#[test]
fn an_import_reports_its_result_and_what_the_journals_did() {
    let mut a = half();
    let mut answer = done(&[1], "u1");
    answer["items"][0]["held"] = json!(2);
    answer["journals"] = json!({"status":"failed","error":{"message":"Journal unavailable"}});
    deliver(&mut a, APPLY, answer);
    assert!(a.shell.journals_failed.is_some() && st(&mut a).behind);
    assert!(a.sent.iter().any(|(kind, _)| kind == "status"));
    assert_eq!(st(&mut a).total().imported, 3);
    assert_eq!(
        sent(&a, PLAN)[1]["files"],
        json!([{"index":2,"digest":"hash-2"}])
    );
}

/// A finished list gives way to the next drop, but only once that is read.
#[test]
fn more_files_replace_a_finished_list() {
    let mut a = imported();
    drop_in(&mut a, &["/later.csv"]);
    assert_eq!(sent(&a, KIND)[1], &json!({"paths":["/later.csv"]}));
    reject(&mut a, KIND, "validation");
    assert!(st(&mut a).failed.is_some() && st(&mut a).go.is_none());
    assert_eq!((st(&mut a).rows().len(), st(&mut a).runs.len()), (2, 1));
    drop_in(&mut a, &["/later.csv"]);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert!(st(&mut a).runs.is_empty() && st(&mut a).results.is_empty());
    // The same contents again are planned again: the book says what is there.
    deliver(&mut a, PLAN, one_item());
    assert_eq!(sent(&a, APPLY).len(), 2);
}

#[test]
fn a_refused_choice_goes_back_to_the_last_one_that_worked() {
    let mut a = planning();
    let question = json!({"index":1,"need":"timezone"});
    deliver(&mut a, PLAN, plan(vec![], vec![question]));
    batch::choose(&mut a, 1, |c| c.timezone = Some("Nowhere".into()));
    reject(&mut a, PLAN, "validation");
    assert!(sent(&a, PLAN)[2].get("choices").is_none());
    assert!(st(&mut a).failed.is_none() && st(&mut a).go.is_none());
    // A refusal without a choice to blame is said, and nothing asks again by itself.
    reject(&mut a, PLAN, "import_preview_stale");
    assert!(st(&mut a).failed.is_some());
    assert!(!poll(&mut a));
    // Try again is the user's go.
    retry(&mut a);
    assert_eq!(sent(&a, KIND)[1], &json!({"paths":["/one.csv"]}));
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, one_item());
    assert_eq!(sent(&a, APPLY).len(), 1);
}

/// An import ends the daemon's session: what was asked right behind it is asked once more, not
/// for ever.
#[test]
fn a_read_cut_off_by_the_daemons_exit_is_sent_once_more() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    reject(&mut a, KIND, "daemon_exited");
    assert_eq!(sent(&a, KIND).len(), 2);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    reject(&mut a, PLAN, "daemon_exited");
    assert_eq!(sent(&a, PLAN).len(), 2);
    assert!(st(&mut a).failed.is_none());
    reject(&mut a, PLAN, "daemon_exited");
    assert_eq!(sent(&a, PLAN).len(), 2);
    assert!(st(&mut a).failed.is_some());
}

#[test]
fn every_undecided_file_names_its_one_need() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let own = |n: usize, format: &str, reason: &str| {
        json!({"index":n,"name":format!("file-{n}"),"format":format,"status":"needs_input",
            "reason":reason,"digest":format!("hash-{n}")})
    };
    let files = json!([
        ready(1, "bitstamp_csv"),
        own(2, "bisq_csv", "choose_timezone"),
        ready(3, "blockpit_csv"),
        ready(4, "river_csv"),
        ready(5, "strike_csv"),
        own(6, "generic_ledger", "map_columns"),
        own(7, "bank_csv", "review_evidence"),
        own(8, "bip329", "match_labels"),
        own(9, "sparrow_wallet", "own_wallet_file"),
        {"index":10,"format":"unknown","status":"blocked","reason":"private_material"},
        {"index":11,"format":"bitstamp_csv","status":"duplicate","reason":"identical","duplicate_of":1},
        {"index":12,"format":"document","status":"needs_input","reason":"review_evidence"},
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":true}));
    // What was read of a selection over the limit can still be planned.
    let bound: Vec<_> = sent(&a, PLAN)[0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["index"].as_u64())
        .collect();
    assert_eq!(bound, [1, 2, 3, 4, 5, 6]);
    let decisions = vec![
        json!({"index":1,"need":"wallet","wallets":["w1","w2"]}),
        json!({"index":2,"need":"timezone"}),
        json!({"index":3,"need":"overlap"}),
        json!({"index":4,"need":"rows","detail":{"row":14,"reason":"amount"}}),
    ];
    deliver(&mut a, PLAN, plan(vec![], decisions));
    let list = st(&mut a);
    let needs: Vec<_> = (1..=9)
        .map(|n| match list.status(list.item(n).unwrap()) {
            batch::Status::Needs(need, _) => Some(need),
            _ => None,
        })
        .collect();
    assert_eq!(
        needs,
        [
            Some(Need::Wallet),
            Some(Need::Timezone),
            Some(Need::Overlap),
            Some(Need::Rows),
            // Missing decisions stay on the page.
            Some(Need::Rows),
            Some(Need::Columns),
            Some(Need::Review),
            Some(Need::Review),
            Some(Need::Setup),
        ]
    );
    let order: Vec<_> = st(&mut a).rows().iter().map(|i| i.index).collect();
    assert_eq!(order, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert!(sent(&a, APPLY).is_empty());
    batch::choose(&mut a, 3, |c| c.overlap = true);
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":3,"overlap":"import"}])
    );
}

#[test]
fn todays_core_without_choices_still_plans_and_leads_on() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let mut files = [ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")];
    for file in &mut files {
        file.as_object_mut().unwrap().remove("name");
    }
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(
        &mut a,
        PLAN,
        json!({"token":"verified","review":[2],"items":[
        {"index":1,"format":"bitstamp_csv","label":"Bitstamp","new_wallet":true,"save_sync_path":true,
            "crypto":false,"imported":5,"updated":0,"skipped":0}]}),
    );
    let st = st(&mut a);
    assert!(st.plan.as_ref().unwrap().wallets.is_none());
    assert!(matches!(
        st.status(st.item(2).unwrap()),
        batch::Status::Needs(Need::Rows, _)
    ));
    assert_eq!(sent(&a, APPLY)[0]["selected"], json!([1]));
}

/// Files of one group fill one wallet or build on each other: all of them go, or none.
#[test]
fn linked_files_are_imported_and_directed_together() {
    for missing in [true, false] {
        let mut a = start();
        drop_in(&mut a, &["/exports"]);
        let files = [1, 2, 3].map(|n| ready(n, "bitstamp_csv"));
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        st(&mut a).stopped.insert("hash-2".into());
        let mut items = [1, 2, 3]
            .map(|n| planned(n, "bitstamp_csv", "Bitstamp", None))
            .to_vec();
        items[2]["label"] = json!("Bitstamp 2");
        for item in &mut items[..2] {
            item["export_group"] = json!([1, 2]);
        }
        if missing {
            items.remove(1);
        }
        deliver(&mut a, PLAN, plan(items, vec![]));
        if missing {
            assert!(st(&mut a).plan.is_none() && st(&mut a).failed.is_some());
            assert!(sent(&a, APPLY).is_empty());
            continue;
        }
        assert_eq!(sent(&a, APPLY)[0]["selected"], json!([3]));
        reject(&mut a, APPLY, "validation");
        st(&mut a).ticket = None;
        let mut items = [1, 2]
            .map(|n| planned(n, "bitstamp_csv", "Bitstamp", None))
            .to_vec();
        // Linked, but into wallets of their own: each is directed alone.
        for item in &mut items {
            item["export_group"] = json!([1, 2]);
        }
        for (label, both) in [("Bitstamp", true), ("Bitstamp 2", false)] {
            items[1]["label"] = json!(label);
            st(&mut a).choices.clear();
            batch::renew(&mut a);
            batch::request(&mut a);
            deliver(&mut a, PLAN, plan(items.clone(), vec![]));
            batch::choose(&mut a, 2, |c| c.wallet = Some("w1".into()));
            let choices = &sent(&a, PLAN).last().unwrap()["choices"];
            assert_eq!(choices.as_array().unwrap().len(), 1 + usize::from(both));
            deliver(&mut a, PLAN, plan(items.clone(), vec![]));
        }
    }
}

#[test]
fn a_plan_about_other_files_is_refused() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let items = vec![planned(4, "bitstamp_csv", "Bitstamp", None)];
    deliver(&mut a, PLAN, plan(items, vec![]));
    assert!(st(&mut a).plan.is_none() && st(&mut a).failed.is_some());
    assert!(sent(&a, APPLY).is_empty());
}

/// An import on its way ends well without the page: its result and Undo are there on coming back.
#[test]
fn a_running_import_outlives_the_page() {
    let mut a = two();
    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/overview".into());
    let mut answer = done(&[1, 2], "u1");
    answer["journals"] = json!({"status":"failed","error":{"message":"Journal unavailable"}});
    deliver(&mut a, APPLY, answer);
    assert!(a.shell.journals_failed.is_some());
    assert_eq!(a.wallets.imports_done, 1);
    a.route = Route("/imports".into());
    poll(&mut a);
    assert_eq!((st(&mut a).results.len(), st(&mut a).runs.len()), (2, 1));
    assert_eq!(sent(&a, APPLY).len(), 1);
    batch::undo(&mut a);
    assert_eq!(sent(&a, UNDO).len(), 1);
    // Lost while away: nothing is read or written until the user is back and says so.
    let mut a = two();
    crate::wallets::on_leave(&mut a, "/imports");
    a.route = Route("/overview".into());
    reject(&mut a, APPLY, "daemon_exited");
    a.route = Route("/imports".into());
    poll(&mut a);
    let item = planned(1, "bitstamp_csv", "Bitstamp", Some("w1"));
    deliver(&mut a, PLAN, plan(vec![item], vec![]));
    poll(&mut a);
    assert_eq!(sent(&a, APPLY).len(), 1);
    assert_eq!(stopped(&mut a), ["hash-1", "hash-2"]);
}

#[test]
fn custom_table_cancel_changed_book_or_privacy_never_read_or_import() {
    for case in ["cancel", "profile", "privacy", "dismissed"] {
        let mut a = start();
        let token = Arc::new(());
        st(&mut a).picker = Some(token.clone());
        let mut scope = a.expected_scope();
        let mut files = Some(vec![PathBuf::from("/example.csv")]);
        match case {
            "cancel" => files = None,
            "profile" => scope["profile_id"] = json!("previous"),
            "privacy" => a.prefs.privacy = Privacy::HideAll,
            _ => assert!(dismiss(&mut a)),
        }
        picked(&mut a, token, scope, Pick::Table(None), Ok(files));
        assert_eq!(a.route.path(), "/imports");
        assert!(a.sent.is_empty() && !a.ov.add_open && !st(&mut a).working());
    }
}

#[test]
fn private_and_stale_selections_are_ignored_and_leaving_discards_answers() {
    let mut a = start();
    let token = Arc::new(());
    st(&mut a).picker = Some(token.clone());
    assert!(dismiss(&mut a) && !dismiss(&mut a));
    st(&mut a).picker = Some(Arc::new(()));
    let scope = a.expected_scope();
    picked(
        &mut a,
        token,
        scope,
        Pick::Files,
        Ok(Some(vec![PathBuf::from("/old")])),
    );
    assert!(dismiss(&mut a));
    a.prefs.privacy = Privacy::HideAll;
    drop_in(&mut a, &["/hidden"]);
    assert!(a.sent.is_empty());
    a.prefs.privacy = Privacy::Normal;
    drop_in(&mut a, &["/new"]);
    crate::wallets::on_leave(&mut a, "/imports");
    deliver(&mut a, KIND, json!({"files":[],"truncated":false}));
    assert!(st(&mut a).preview.is_none() && st(&mut a).paths.is_empty());
}

#[test]
fn document_viewer_only_offers_unambiguous_direct_non_wallet_picks() {
    let mut a = start();
    drop_in(
        &mut a,
        &[
            "/a/same.csv",
            "/b/same.csv",
            "/a/blocked.csv",
            "/a/wallet.csv",
            "/a/statement.pdf",
            "/folder",
        ],
    );
    let files = json!([
        {"index":1,"name":"same.csv","format":"bank_csv","status":"needs_input","reason":"review_evidence"},
        {"index":2,"name":"blocked.csv","format":"unknown","status":"blocked","reason":"private_material"},
        {"index":3,"name":"wallet.csv","format":"wallet_export","status":"needs_input","reason":"wallet_export"},
        {"index":4,"name":"statement.pdf","format":"document","status":"needs_input","reason":"review_evidence"},
        {"index":5,"name":"nested.csv","format":"bank_csv","status":"needs_input","reason":"review_evidence"}
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert_eq!(
        st(&mut a).documents.as_slice(),
        [PathBuf::from("/a/statement.pdf")]
    );
}

#[test]
fn opening_an_import_and_asking_stages_the_viewed_file_without_sending() {
    use crate::reports::viewer::document;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    let size = (960., 600.);
    let spec = rune::AppSpec::new("Imports", size, start, |a, cx| {
        let tk = a.tk();
        if document::active(a) {
            document::view(a, cx, &tk)
        } else {
            view(a, cx, &tk, &mut Vec::new())
        }
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    let a = &mut rt.state;
    a.prefs.ai_features = true;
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
    let dir = tempfile::tempdir().unwrap();
    let path = kassiber_paths::canonicalize(dir.path())
        .unwrap()
        .join("chat-import.csv");
    let data = b"date,amount\n2026-04-04,1250\n2026-04-05,1350\n";
    fs::write(&path, data).unwrap();
    inspect(a, std::slice::from_ref(&path));
    deliver(
        a,
        KIND,
        json!({"files":[{"index":1,"name":path.file_name().unwrap().to_str().unwrap(),"format":"bank_csv","status":"needs_input","reason":"review_evidence","rows":2,"digest":"test"}],"truncated":false}),
    );
    if !waiting(a, PLAN).is_empty() {
        deliver(a, PLAN, plan(vec![], vec![]));
    }
    a.sent.clear();
    rt.try_click("inbox-document-0").unwrap();
    assert!(document::active(&rt.state));
    let start = Instant::now();
    while rt.find("document-ask").is_none() {
        assert!(start.elapsed() < Duration::from_secs(5));
        rt.update(|a, tx| {
            document::poll(a, tx);
        });
        rt.frame(0.1);
    }
    fs::remove_file(path).unwrap();
    assert!(rt.state.sent.is_empty());
    let tk = rt.state.tk();
    let x = tk.r(4.);
    let y = tk.r(2.5 + 2.25 + 1.55 * 2.5);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + tk.r(1.55));
    rt.pointer_up(x, y + tk.r(1.55));
    rt.frame(0.1);
    rt.try_click("asst-ask-range").unwrap();
    assert!(rt.state.assistant.draft.text.contains("A2:A3"));
    assert_eq!(rt.state.assistant.uploads[0].bytes.as_slice(), data);
    assert!(
        rt.state
            .sent
            .iter()
            .all(|(k, _)| k == "ui.chat.attachments.upload")
    );
    rt.try_click("document-close").unwrap();
    assert!(rt.state.wallets.imports.inbox.preview.is_some());
    assert!(!document::active(&rt.state));
}

fn reviews() -> App {
    let mut a = start();
    drop_in(&mut a, &["/private"]);
    let file = |n: usize, name: &str, format: &str, reason: &str| {
        json!({"index":n,"name":name,"format":format,"status":"needs_input","reason":reason,
            "digest":format!("hash-{n}")})
    };
    let files = json!([
        file(1, "bank.csv", "bank_csv", "review_evidence"),
        file(2, "vault.txt", "wallet_export", "wallet_export"),
        file(3, "wallet.db", "sparrow_wallet", "own_wallet_file"),
        file(4, "otc.csv", "generic_ledger", "map_columns"),
        file(5, "labels.jsonl", "bip329", "match_labels"),
        file(6, "wasabi.json", "wasabi_bundle", "review_rows"),
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, plan(vec![], vec![]));
    a.sent.clear();
    a
}

#[test]
fn a_statement_imports_once_by_its_reviewed_digest_and_only_when_confirmed() {
    const IMPORT: &str = "ui.documents.import_statement";
    let mut a = reviews();
    // The bank panel was open before: its reads outlive leaving the page.
    let reads = &mut a.provenance.sof.bank;
    for q in [&mut reads.suggest, &mut reads.lines] {
        q.current = "asked".into();
        q.cache.insert("asked".into(), json!({}));
    }
    let stale = |a: &App| {
        let reads = &a.provenance.sof.bank;
        [&reads.suggest, &reads.lines].map(|q| q.stale.contains("asked"))
    };
    open_file(&mut a, 1);
    assert!(a.sent.is_empty());
    let form = st(&mut a).statement.as_mut().unwrap();
    form.account = rune::TextEdit::new(" Giro ");
    statement::submit(&mut a);
    statement::submit(&mut a);
    let scope = a.expected_scope();
    assert_eq!(
        a.sent,
        vec![(
            IMPORT.to_owned(),
            json!({"inbox":{"paths":["/private"],"index":1,"digest":"hash-1"},"account":"Giro","expected_scope":scope})
        )]
    );
    // A refusal keeps the form open for another try.
    reject(&mut a, IMPORT, "validation");
    assert!(st(&mut a).results.is_empty());
    assert!(st(&mut a).statement.is_some());
    assert_eq!(stale(&a), [false, false]);
    statement::submit(&mut a);
    let done = json!({"lines_new":2,"lines_existing":0,"already_imported":false});
    answered(&mut a, IMPORT, done);
    assert!(st(&mut a).results.contains_key("hash-1"));
    assert!(st(&mut a).statement.is_none());
    assert_eq!(stale(&a), [true, true]);
}

#[test]
fn a_wallet_export_opens_the_descriptor_review_without_its_path() {
    const READ: &str = "ui.wallets.read_public_export";
    let mut a = reviews();
    a.prefs.privacy = Privacy::HideAmounts;
    open_file(&mut a, 2);
    assert!(a.sent.is_empty());
    a.prefs.privacy = Privacy::Normal;
    open_file(&mut a, 2);
    let (kind, args) = a.sent.last().unwrap();
    assert_eq!(kind, READ);
    assert_eq!(
        args["inbox"],
        json!({"paths":["/private"],"index":2,"digest":"hash-2"})
    );
    assert!(a.ov.add_open && a.wallets.add.form.source_file.text.is_empty());
    assert!(!a.wallets.add.form.sync_after);
}

#[test]
fn a_sparrow_wallet_file_opens_an_empty_descriptor_form_and_is_never_sent() {
    let mut a = reviews();
    open_file(&mut a, 3);
    assert_eq!(a.wallets.add.form_for, "descriptor");
    assert!(a.wallets.add.form.wallet_material.text.is_empty());
    assert!(a.wallets.add.form.inbox.is_none());
    assert!(
        a.sent
            .iter()
            .all(|(_, args)| !args.to_string().contains("private"))
    );
}

#[test]
fn retrying_a_folder_bundle_import_reuses_the_committed_wallet() {
    let mut a = reviews();
    open_file(&mut a, 6);
    a.wallets.add.form.label = rune::TextEdit::new("History");
    add::submit_setup(&mut a);
    let create = "ui.wallets.create";
    let import = "ui.wallets.import_file";
    assert!(sent(&a, create)[0].get("source_file").is_none());
    answered(
        &mut a,
        create,
        json!({"wallet":{"id":"created","label":"History"}}),
    );
    reject(&mut a, import, "database_busy");
    assert!(!st(&mut a).results.contains_key("hash-6"));
    add::submit_setup(&mut a);
    assert_eq!(sent(&a, create).len(), 1);
    let requests = sent(&a, import);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
    assert_eq!(requests[1]["wallet"], "created");
    assert_eq!(requests[1]["inbox"]["digest"], "hash-6");
    answered(&mut a, import, json!({"imported":1}));
    assert!(st(&mut a).results.contains_key("hash-6"));
}

#[test]
fn saving_without_sync_or_switching_wasabi_inputs_leaves_the_bundle_pending() {
    let mut a = reviews();
    st(&mut a).paths = vec!["/private/wasabi.json".into()];
    open_file(&mut a, 6);
    a.wallets.add.form.label = rune::TextEdit::new("History");
    a.wallets.add.form.sync_after = false;
    add::submit_setup(&mut a);
    answered(
        &mut a,
        "ui.wallets.create",
        json!({"wallet":{"id":"created"}}),
    );
    assert!(!st(&mut a).results.contains_key("hash-6"));
    for mode in ["connect", "rpc"] {
        let mut a = reviews();
        open_file(&mut a, 6);
        a.wallets.add.form.wasabi_mode = mode;
        add::inputs_changed(&mut a);
        assert!(a.wallets.add.form.inbox.is_none());
        assert!(a.wallets.add.form.source_file.text.is_empty());
    }
}

#[test]
fn label_preview_and_import_both_use_the_reviewed_selection() {
    for paths in [vec!["/private"], vec!["/private/labels.jsonl"]] {
        let mut a = reviews();
        st(&mut a).paths = paths.iter().map(|path| path.to_string()).collect();
        open_file(&mut a, 5);
        for kind in ["ui.metadata.bip329.preview", "ui.metadata.bip329.import"] {
            add::submit_setup(&mut a);
            let args = sent(&a, kind)[0];
            assert_eq!(
                args["inbox"],
                json!({"paths":paths,"index":5,"digest":"hash-5"})
            );
            assert!(args.get("file").is_none());
            if kind.ends_with(".preview") {
                answered(&mut a, kind, json!({"rows":[]}));
            }
        }
    }
}

/// Column mapping and labels start with the file loaded: by its path when it was chosen itself,
/// by the reviewed selection when it was found in a folder.
#[test]
fn a_setup_opens_with_the_file_already_in_it() {
    let mut a = reviews();
    open_file(&mut a, 5);
    assert_eq!(a.wallets.add.form_for, "bip329");
    assert_eq!(a.wallets.add.form.bip329_file.text, "labels.jsonl");
    let mut a = reviews();
    open_file(&mut a, 6);
    assert_eq!(a.wallets.add.form_for, "wasabi");
    assert_eq!(a.wallets.add.form.wasabi_mode, "bundle-file");
    // Chosen directly.
    let mut a = reviews();
    st(&mut a).paths = vec!["/private/labels.jsonl".into(), "/other".into()];
    open_file(&mut a, 5);
    assert_eq!(a.wallets.add.form.bip329_file.text, "/private/labels.jsonl");
    // Two files of that name: neither path can be told apart.
    let mut a = reviews();
    st(&mut a).paths = vec!["/a/labels.jsonl".into(), "/b/labels.jsonl".into()];
    open_file(&mut a, 5);
    assert_eq!(a.wallets.add.form.bip329_file.text, "labels.jsonl");
}

#[cfg(feature = "tooling")]
#[test]
fn the_regular_file_picker_opens_unfamiliar_tables_without_a_connection() {
    let size = (1024., 768.);
    for (name, offline, blocked) in [
        ("own.csv", false, false),
        ("own.tsv", true, false),
        ("own.xlsx", false, true),
    ] {
        let spec = rune::AppSpec::new("imports", size, start, |a, cx| {
            list::view(a, cx, &a.tk(), &mut Vec::new())
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.onboarding.identity = Some(Default::default());
        price_book(&mut rt.state, "p", offline, blocked);
        rt.frame(1. / 60.);
        assert!(rt.find("inbox-files").is_some() && rt.find("inbox-folder").is_some());
        assert!(rt.find("inbox-table").is_none());
        assert_eq!(
            rt.find("import-prices-offline").is_some(),
            offline || blocked
        );
        rt.click("inbox-files");
        assert!(rt.file_dialog_multiple());
        let path = format!("/files/{name}");
        rt.resolve_file_dialog_files(Some(vec![path.clone().into()]))
            .unwrap();
        rt.frame(1. / 60.);
        assert!(rt.file_dialog().is_none());
        let a = &mut rt.state;
        let file = json!({"index":1,"name":name,"format":"generic_ledger",
            "status":"needs_input","reason":"map_columns","digest":"hash-1"});
        deliver(a, KIND, json!({"files":[file],"truncated":false}));
        deliver(
            a,
            PLAN,
            plan(vec![], vec![json!({"index":1,"need":"columns"})]),
        );
        assert_eq!(a.route.path(), columns::ROUTE);
        assert_eq!(
            sent(a, "ui.wallets.table_match"),
            [&json!({"source_file":path,"expected_scope":a.expected_scope()})]
        );
        assert!(!a.ov.add_open && sent(a, APPLY).is_empty());
        assert!(sent(a, "ui.rates.history.fetch").is_empty());
    }
}

#[test]
fn dropping_a_single_unfamiliar_csv_goes_straight_to_columns_without_a_connection() {
    for route in ["/imports", "/connections"] {
        let mut a = start();
        a.onboarding.identity = Some(Default::default());
        a.navigate(route);
        list::dropped(&mut a, &[PathBuf::from("/files/otc.csv")]);
        let file = json!({"index":1,"name":"otc.csv","format":"generic_ledger",
            "status":"needs_input","reason":"map_columns","digest":"hash-1"});
        deliver(&mut a, KIND, json!({"files":[file],"truncated":false}));
        deliver(
            &mut a,
            PLAN,
            plan(vec![], vec![json!({"index":1,"need":"columns"})]),
        );
        assert_eq!(a.route.path(), columns::ROUTE);
        assert_eq!(
            sent(&a, "ui.wallets.table_match"),
            [&json!({"source_file":"/files/otc.csv"})]
        );
        assert!(!a.ov.add_open && st(&mut a).go.is_none());
        assert!(sent(&a, "ui.wallets.ledger_preview").is_empty());
        assert_eq!(sent(&a, PLAN).len(), 1);
        assert!(sent(&a, APPLY).is_empty());
        a.navigate("/imports");
        // Returning can refresh the plan, never the permission to import or navigate.
        assert!(poll(&mut a));
        deliver(
            &mut a,
            PLAN,
            plan(vec![], vec![json!({"index":1,"need":"columns"})]),
        );
        assert_eq!(a.route.path(), "/imports");
        assert!(st(&mut a).item(1).is_some());
        assert_eq!(sent(&a, "ui.wallets.table_match").len(), 1);
        assert!(sent(&a, APPLY).is_empty());
    }
}

#[test]
fn generic_review_and_missing_decisions_never_route_to_the_custom_connection_form() {
    for format in ["unknown", "generic_ledger", "csv"] {
        for decisions in [vec![], vec![json!({"index":1,"need":"review"})]] {
            let mut a = start();
            a.onboarding.identity = Some(Default::default());
            drop_in(&mut a, &["/exports"]);
            let file = json!({"index":1,"name":"otc.csv","format":format,
                "status":"needs_input","reason":"ambiguous","digest":"hash-1"});
            deliver(&mut a, KIND, json!({"files":[file],"truncated":false}));
            deliver(&mut a, PLAN, plan(vec![], decisions));
            let list = st(&mut a);
            assert!(matches!(
                list.status(list.item(1).unwrap()),
                batch::Status::Needs(Need::Columns, _)
            ));
            assert_eq!(a.route.path(), "/imports");
            open_file(&mut a, 1);
            assert_eq!(a.route.path(), columns::ROUTE);
            assert!(!a.ov.add_open);
            let selection = json!({"paths":["/exports"],"index":1,"digest":"hash-1"});
            assert_eq!(
                sent(&a, "ui.wallets.table_match"),
                [&json!({"inbox":selection})]
            );
            assert!(sent(&a, APPLY).is_empty());
        }
    }
}

#[test]
fn a_rejected_file_cannot_open_an_importer_even_with_a_csv_name() {
    for status in ["unsupported", "blocked"] {
        let mut a = start();
        a.onboarding.identity = Some(Default::default());
        drop_in(&mut a, &["/files/backup.csv"]);
        let file = json!({"index":1,"name":"backup.csv","format":"unknown",
            "status":status,"reason":"unknown"});
        deliver(&mut a, KIND, json!({"files":[file],"truncated":false}));
        open_file(&mut a, 1);
        assert_eq!(a.route.path(), "/imports");
        assert!(!a.ov.add_open && st(&mut a).paths.is_empty());
        assert!(sent(&a, "ui.wallets.table_match").is_empty());
        assert!(sent(&a, PLAN).is_empty() && sent(&a, APPLY).is_empty());
    }
}

/// An unknown table opens the column page with the file already read.
#[test]
fn an_unknown_table_opens_its_columns() {
    const MATCH: &str = "ui.wallets.table_match";
    let mut a = reviews();
    a.onboarding.identity = Some(Default::default());
    open_file(&mut a, 4);
    assert_eq!(a.route.path(), columns::ROUTE);
    let picked = json!({"paths":["/private"],"index":4,"digest":"hash-4"});
    assert_eq!(sent(&a, MATCH), vec![&json!({"inbox":picked})]);
    assert!(!a.ov.add_open);
    // Back undone: it still waits.
    a.navigate("/imports");
    assert!(st(&mut a).item(4).is_some() && !st(&mut a).results.contains_key("hash-4"));
    // Chosen directly, the daemon reads the path itself, whatever the size.
    st(&mut a).paths = vec!["/private/otc.csv".into(), "/other".into()];
    a.sent.clear();
    open_file(&mut a, 4);
    assert_eq!(
        sent(&a, MATCH),
        vec![&json!({"source_file":"/private/otc.csv"})]
    );
}

/// A table the column page hands over.
fn table(digest: &str, path: Option<&str>) -> Table {
    Table {
        digest: digest.into(),
        name: "otc.csv".into(),
        rows: 5,
        path: path.map(str::to_owned),
        plan: json!({"header_row":1}),
        wallet: Some("new".into()),
        label: Some("otc".into()),
        overlap: false,
    }
}

/// A drop with an exchange's file left to import and a table, on the table's column page.
fn on_columns() -> App {
    let mut a = start();
    a.onboarding.identity = Some(Default::default());
    drop_in(&mut a, &["/private"]);
    let otc = json!({"index":4,"name":"otc.csv","format":"generic_ledger","status":"needs_input",
        "reason":"map_columns","digest":"hash-4"});
    let files = json!([ready(1, "bitstamp_csv"), otc]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, one_item());
    reject(&mut a, APPLY, "validation");
    let files = json!([ready(1, "bitstamp_csv"), otc]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, one_item());
    open_file(&mut a, 4);
    assert_eq!(a.route.path(), columns::ROUTE);
    a.sent.clear();
    a
}

/// The plan's answer for that table.
fn planned_table(index: usize, wallet: Option<&str>) -> Value {
    let mut item = planned(index, "generic_ledger", "otc", wallet);
    item["left_out"] = json!([{"reason":"label","count":2}]);
    plan(vec![item], vec![])
}

/// What the import of that table answers.
fn done_table(
    index: usize,
    imported: usize,
    skipped: usize,
    undo: &str,
    new_wallet: bool,
) -> Value {
    let mut item = planned(index, "generic_ledger", "otc", Some("made"));
    item["new_wallet"] = json!(new_wallet);
    item["imported"] = json!(imported);
    item["skipped"] = json!(skipped);
    json!({"items":[item],"undo":undo,"journals":{"status":"ok"}})
}

/// The table goes in alone and like any other file, and the list shows it opened, with the one
/// Undo for all of it. What the user has not said go for stays out.
#[test]
fn a_matched_table_is_imported_as_a_file_of_its_drop() {
    let mut a = on_columns();
    assert!(import_table(&mut a, table("hash-4", None)));
    assert!(importing_table(&a));
    let args = sent(&a, PLAN)[0].clone();
    assert_eq!(args["paths"], json!(["/private"]));
    assert_eq!(args["files"], json!([{"index":4,"digest":"hash-4"}]));
    assert_eq!(
        args["choices"],
        json!([{"index":4,"wallet":"new","label":"otc","columns":{"header_row":1}}])
    );
    deliver(&mut a, PLAN, planned_table(4, None));
    let write = sent(&a, APPLY)[0];
    assert_eq!(write["choices"], args["choices"]);
    assert_eq!(
        (&write["selected"], &write["confirm"]),
        (&json!([4]), &json!(true))
    );
    assert_eq!(a.route.path(), columns::ROUTE);
    deliver(&mut a, APPLY, done_table(4, 3, 0, "u1", true));
    assert_eq!(a.route.path(), "/imports");
    let inbox = st(&mut a);
    assert_eq!(inbox.opened.as_deref(), Some("hash-4"));
    assert_eq!((inbox.total().imported, inbox.runs.len()), (3, 1));
    assert!(inbox.matching.is_none() && inbox.stopped.contains("hash-1"));
    // The rest of the drop is planned again, and still waits.
    let files = &sent(&a, PLAN).last().unwrap()["files"];
    assert_eq!(*files, json!([{"index":1,"digest":"hash-1"}]));
    deliver(&mut a, PLAN, one_item());
    assert_eq!(sent(&a, APPLY).len(), 1);
    batch::undo(&mut a);
    assert_eq!(sent(&a, UNDO)[0]["undo"], "u1");
    deliver(&mut a, UNDO, json!({}));
    // Its columns are still matched: Import again needs nothing more.
    let last = sent(&a, PLAN).last().unwrap()["choices"].clone();
    assert_eq!(last[0]["columns"], json!({"header_row":1}));
    assert_eq!(
        (&last[0]["wallet"], &last[0]["label"]),
        (&json!("new"), &json!("otc"))
    );
}

#[test]
fn ambiguous_table_wallet_waits_for_a_choice_in_the_mapper() {
    let mut a = on_columns();
    let mut automatic = table("hash-4", None);
    automatic.wallet = None;
    import_table(&mut a, automatic);
    let asks = json!({"index":4,"need":"wallet","detail":{"reason":"several"}});
    deliver(&mut a, PLAN, plan(vec![], vec![asks]));
    assert_eq!(columns::says(&a), (false, false));
    assert_eq!(a.route.path(), columns::ROUTE);
    assert!(!importing_table(&a) && sent(&a, APPLY).is_empty());
}

/// Rows the book has with other values: nothing is stored before the user's answer.
#[test]
fn a_table_read_another_way_asks_first() {
    let mut a = on_columns();
    import_table(&mut a, table("hash-4", None));
    let asks = json!({"index":4,"need":"overlap","detail":{"reason":"changed_rows"}});
    deliver(&mut a, PLAN, plan(vec![], vec![asks]));
    assert_eq!(columns::says(&a), (true, false));
    assert!(!importing_table(&a) && sent(&a, APPLY).is_empty());
    let again = Table {
        overlap: true,
        ..table("hash-4", None)
    };
    assert!(import_table(&mut a, again));
    assert_eq!(sent(&a, PLAN)[1]["choices"][0]["overlap"], "import");
    deliver(&mut a, PLAN, planned_table(4, None));
    assert_eq!(sent(&a, APPLY).len(), 1);
}

/// A refused table says so on its page and leaves the list as it was.
#[test]
fn a_refused_table_stays_on_its_page() {
    let mut a = on_columns();
    import_table(&mut a, table("hash-4", None));
    reject(&mut a, PLAN, "validation");
    assert_eq!(columns::says(&a), (false, true));
    assert!(!importing_table(&a) && a.toasts.is_empty());
    assert!(st(&mut a).choices.is_empty());
    let asks = json!({"index":4,"need":"columns"});
    import_table(&mut a, table("hash-4", None));
    deliver(&mut a, PLAN, plan(vec![], vec![asks]));
    assert_eq!(columns::says(&a), (false, true));
    // Back in the list the other files have their plan again.
    a.navigate("/imports");
    poll(&mut a);
    let files = &sent(&a, PLAN).last().unwrap()["files"];
    assert_eq!(files.as_array().unwrap().len(), 2);
    assert!(sent(&a, APPLY).is_empty());
}

/// Leaving the page, privacy mode or another book ends the go before anything is written.
#[test]
fn a_table_loses_its_go_with_its_page() {
    let ends: [fn(&mut App); 4] = [
        |a| a.navigate("/imports"),
        |a| a.navigate("/connections"),
        |a| a.prefs.privacy = Privacy::HideAll,
        |a| a.ov.add_open = true,
    ];
    for end in ends {
        let mut a = on_columns();
        import_table(&mut a, table("hash-4", None));
        end(&mut a);
        poll(&mut a);
        assert!(!importing_table(&a));
        a.prefs.privacy = Privacy::Normal;
        a.ov.add_open = false;
        a.navigate("/imports");
        for _ in 0..3 {
            poll(&mut a);
            if a.pending.values().any(|(_, kind, _)| kind == PLAN) {
                deliver(&mut a, PLAN, planned_table(4, None));
            }
        }
        assert!(sent(&a, APPLY).is_empty());
    }
}

/// A table picked in a setup is a drop of that one file, also one the preview cannot read. A
/// list still open keeps its files and takes the table in.
#[test]
fn a_table_from_a_setup_becomes_a_file_of_the_list() {
    let mut a = start();
    a.onboarding.identity = Some(Default::default());
    columns::open(&mut a, columns::Source::File("/my/otc.csv".into()), None);
    assert!(import_table(&mut a, table("own", Some("/my/otc.csv"))));
    assert!(sent(&a, KIND).is_empty());
    let args = sent(&a, PLAN)[0];
    assert_eq!(args["paths"], json!(["/my/otc.csv"]));
    assert_eq!(args["files"], json!([{"index":1,"digest":"own"}]));
    deliver(&mut a, PLAN, planned_table(1, None));
    deliver(&mut a, APPLY, done_table(1, 3, 0, "u1", true));
    assert_eq!(a.route.path(), "/imports");
    assert_eq!(st(&mut a).total().imported, 3);

    let mut a = on_columns();
    assert!(import_table(&mut a, table("own", Some("/my/otc.csv"))));
    assert!(importing_table(&a) && sent(&a, PLAN).is_empty());
    assert_eq!(
        sent(&a, KIND)[0]["paths"],
        json!(["/private", "/my/otc.csv"])
    );
    let blocked = json!({"index":2,"name":"otc.csv","format":"unknown","status":"blocked",
        "reason":"opaque_backup"});
    let files = json!([ready(1, "bitstamp_csv"), blocked]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let args = sent(&a, PLAN)[0];
    assert_eq!(args["files"], json!([{"index":2,"digest":"own"}]));
    deliver(&mut a, PLAN, planned_table(2, None));
    assert_eq!(sent(&a, APPLY)[0]["selected"], json!([2]));
}

/// More of a table settled later joins what it brought before, in the same wallet. One Undo
/// takes back both, and a refusal takes away neither.
#[test]
fn a_table_imported_once_more_adds_to_its_row() {
    let mut a = on_columns();
    import_table(&mut a, table("hash-4", None));
    deliver(&mut a, PLAN, planned_table(4, None));
    deliver(&mut a, APPLY, done_table(4, 3, 0, "u1", true));
    deliver(&mut a, PLAN, one_item());
    a.sent.clear();
    open_file(&mut a, 4);
    let asked = sent(&a, "ui.wallets.table_match")[0];
    assert_eq!(asked["plan"], json!({"header_row":1}));
    let more = || Table {
        wallet: Some("made".into()),
        label: None,
        ..table("hash-4", None)
    };
    import_table(&mut a, more());
    deliver(&mut a, PLAN, planned_table(4, Some("made")));
    reject(&mut a, APPLY, "validation");
    assert_eq!(st(&mut a).total().imported, 3);
    let files = json!([ready(1, "bitstamp_csv"), {"index":4,"name":"otc.csv",
        "format":"generic_ledger","status":"needs_input","reason":"map_columns",
        "digest":"hash-4"}]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, one_item());
    open_file(&mut a, 4);
    import_table(&mut a, more());
    deliver(&mut a, PLAN, planned_table(4, Some("made")));
    deliver(&mut a, APPLY, done_table(4, 2, 3, "u2", false));
    let inbox = st(&mut a);
    let entry = inbox.results["hash-4"].as_ref().unwrap();
    assert_eq!((entry.counts.imported, entry.counts.skipped), (5, 0));
    assert!(entry.new_wallet && inbox.runs.len() == 2);
    deliver(&mut a, PLAN, one_item());
    batch::undo(&mut a);
    deliver(&mut a, UNDO, json!({}));
    deliver(&mut a, UNDO, json!({}));
    let choice = &st(&mut a).choices["hash-4"];
    // The wallet is gone, so Import again makes it once more.
    assert_eq!(choice.wallet.as_deref(), Some("new"));
    assert_eq!(choice.label.as_deref(), Some("otc"));
}

#[test]
fn remembered_tables_follow_the_same_bound_plan_for_files_and_folders() {
    for path in ["/private/otc.csv", "/private"] {
        let mut a = start();
        drop_in(&mut a, &[path]);
        let file = json!({"index":1,"name":"otc.csv","format":"generic_ledger",
            "status":"needs_input","reason":"map_columns","digest":"hash-1"});
        deliver(&mut a, KIND, json!({"files":[file],"truncated":false}));
        assert_eq!(
            sent(&a, PLAN)[0]["files"],
            json!([{"index":1,"digest":"hash-1"}])
        );
        deliver(&mut a, PLAN, planned_table(1, Some("otc")));
        assert_eq!(sent(&a, APPLY)[0]["selected"], json!([1]));
        assert!(sent(&a, "ui.wallets.table_match").is_empty());
        assert!(!a.ov.add_open);
        assert_eq!(a.route.path(), "/imports");
    }
}

#[test]
fn an_empty_export_is_explained_without_a_question_or_wallet() {
    let mut a = start();
    drop_in(&mut a, &["/private"]);
    let files = json!([
        {"index":1,"format":"river_csv","status":"skipped","reason":"empty","rows":0},
        {"index":2,"format":"kraken_csv","status":"skipped","reason":"no_movements","rows":3}
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert_eq!(st(&mut a).questions(), 0);
    assert!(sent(&a, PLAN).is_empty() && sent(&a, APPLY).is_empty());
    assert!(st(&mut a).go.is_none());
}

/// A setup that imported its file takes it off the list; closing it undone does not. Either way
/// the book may have changed, so the plan is asked for again.
#[test]
fn closing_a_setup_renews_the_plan() {
    let mut a = two();
    reject(&mut a, APPLY, "validation");
    dismiss(&mut a);
    batch::request(&mut a);
    let items = vec![planned(1, "bitstamp_csv", "Bitstamp", Some("w1"))];
    deliver(&mut a, PLAN, plan(items, vec![]));
    let before = sent(&a, PLAN).len();
    a.ov.add_open = true;
    assert!(!poll(&mut a));
    a.ov.add_open = false;
    assert!(poll(&mut a));
    assert_eq!(sent(&a, PLAN).len(), before + 1);
    finished(&mut a, "hash-1");
    assert!(poll(&mut a));
    assert_eq!(
        sent(&a, PLAN).last().unwrap()["files"],
        json!([{"index":2,"digest":"hash-2"}])
    );
    assert_eq!(sent(&a, APPLY).len(), 1);
}

#[test]
fn files_that_cannot_be_imported_send_nothing_and_keep_no_path() {
    let mut a = start();
    drop_in(&mut a, &["/photos"]);
    let mut files: Vec<_> = (1..=200)
        .map(|n| json!({"index":n,"format":"unknown","status":"unsupported","reason":"unknown"}))
        .collect();
    files.push(
        json!({"index":201,"format":"unknown","status":"blocked","reason":"private_material"}),
    );
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert!(sent(&a, PLAN).is_empty() && !poll(&mut a));
    assert!(st(&mut a).paths.is_empty());
    assert!(st(&mut a).rows().is_empty() && st(&mut a).go.is_none());
}

#[test]
fn review_keeps_a_route_to_rows_beyond_the_receipt_and_masks_details() {
    let size = (810., 600.);
    let spec = rune::AppSpec::new("questions", size, holding, |a, _| {
        list::review_card(a, &a.tk()).unwrap_or_else(rune::col)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| a.route = Route("/review".into()));
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-count-review-t1").is_some());
    assert!(rt.find("inbox-leave-review-t3").is_some());
    assert!(rt.find("rv-import-overflow").is_some());
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-count-review-t1").is_none());
    assert!(rt.find("rv-import-overflow").is_none());
    let tree = rt.accessibility_json().to_string();
    assert!(!tree.contains("CoinTracking") && !tree.contains("BTC"));
    rt.update(|a, _| {
        a.prefs.privacy = Privacy::Normal;
        for entry in st(a).results.values_mut().flatten() {
            entry.held -= entry.held_rows.len();
            entry.held_rows.clear();
        }
    });
    rt.frame(1. / 60.);
    assert!(rt.find("rv-open-import").is_none());
    assert!(rt.find("rv-import-overflow").is_some());
    rt.update(|a, _| st(a).results.clear());
    rt.frame(1. / 60.);
    assert!(rt.find("rv-import-questions").is_none());
}

#[test]
fn only_a_current_empty_transaction_queue_retires_the_overflow_card() {
    let mut a = holding();
    a.route = Route("/review".into());
    let load = |a: &mut App| {
        crate::review::poll(a, &mut rune::Tx::default());
    };
    let card = |a: &App| list::review_card(a, &a.tk()).is_some();
    let queue = "ui.transactions.list";
    let clear = json!({"total":0,"txs":[]});
    load(&mut a);
    let args = sent(&a, queue);
    assert_eq!(args.len(), 1);
    assert_eq!(
        *args[0],
        json!({"period":"all","status":"review","limit":1,"expected_scope":a.expected_scope()})
    );
    answered(&mut a, queue, clear.clone());
    assert!(card(&a)); // No aggregate can answer a listed question.
    for id in ["t1", "t2", "t3", "outside-the-receipt"] {
        a.send(SETTLE, json!({}), "txs.exclude");
        answered(
            &mut a,
            SETTLE,
            json!({"transaction_id":id,"review_status":"completed","excluded":true}),
        );
    }
    assert!(held(&mut a).is_empty());
    a.book_generation += 1;
    assert!(card(&a));
    load(&mut a);
    a.book_generation += 1;
    answered(&mut a, queue, clear.clone());
    assert!(card(&a));
    load(&mut a);
    reject(&mut a, queue, "unavailable");
    assert!(card(&a));
    for data in [
        json!({}),
        json!({"total":1,"txs":[{}]}),
        json!({"total":0,"txs":[{}]}),
    ] {
        a.book_generation += 1;
        load(&mut a);
        answered(&mut a, queue, data);
        assert!(card(&a));
    }
    a.book_generation += 1;
    load(&mut a);
    answered(&mut a, queue, clear);
    assert!(!card(&a));
    let reads = sent(&a, queue).len();
    st(&mut a).results.clear();
    a.book_generation += 1;
    load(&mut a);
    assert_eq!(sent(&a, queue).len(), reads);
}

#[test]
fn review_reopens_the_same_questions_without_another_import() {
    let mut a = holding();
    a.onboarding.identity = Some(Default::default());
    a.navigate("/review");
    assert!(list::review_card(&a, &a.tk()).is_some());
    a.prefs.privacy = Privacy::HideAmounts;
    list::open_review(&mut a);
    assert_eq!(a.route.path(), "/review");
    a.prefs.privacy = Privacy::Normal;
    list::open_review(&mut a);
    assert_eq!(a.route.path(), "/imports");
    assert!(st(&mut a).reviewing);
    assert_eq!(held(&mut a), ["t1", "t2", "t3"]);
    assert!(st(&mut a).go.is_none());
    assert_eq!(sent(&a, APPLY).len(), 1);
    assert!(sent(&a, SETTLE).is_empty());
}

#[test]
fn review_answers_the_actual_receipt_without_reimporting() {
    let mut a = holding();
    a.route = Route("/review".into());
    batch::settle(&mut a, "not-in-the-receipt", true);
    batch::settle(&mut a, "t1", false);
    batch::settle(&mut a, "t1", true);
    assert_eq!(
        sent(&a, SETTLE),
        [&json!({
            "transaction": "t1", "excluded": true, "expected_scope": a.expected_scope()
        })]
    );
    answered(&mut a, SETTLE, json!({"updated":true}));
    assert_eq!(held(&mut a), ["t2", "t3"]);
    assert_eq!(a.route.path(), "/review");
    assert_eq!(sent(&a, APPLY).len(), 1);
}

fn price_book(a: &mut App, profile: &str, offline: bool, blocked: bool) {
    for (kind, data) in [
        (
            "ui.profiles.snapshot",
            json!({"activeWorkspaceId":"w", "activeProfileId":profile}),
        ),
        (
            "ui.network.offline",
            json!({"offline":offline, "environment_blocked":blocked}),
        ),
    ] {
        a.reads.insert(
            kind.into(),
            Reply {
                kind: kind.into(),
                data,
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
    }
}

#[test]
fn automatic_history_only_follows_a_changed_import_in_the_same_online_book() {
    use crate::settings::prices;
    const LOCAL: &str = "ui.rates.history.status";
    const FETCH: &str = "ui.rates.history.fetch";
    let need = |available| json!({"pairs":[{"pair":"ETH-EUR","available":available,"approximate":true,"transactions":2}]});
    for case in [
        "started_offline",
        "allowed",
        "before",
        "rough",
        "switch",
        "offline",
        "blocked",
        "unknown_network",
        "empty",
        "locked",
        "duplicate",
    ] {
        let mut a = start();
        price_book(
            &mut a,
            if case == "before" { "before" } else { "p" },
            case == "started_offline",
            false,
        );
        let mut a = two_in(a);
        price_book(&mut a, "p", false, false);
        // Opening Review or Market data must never fetch.
        prices::load(&mut a);
        answered(&mut a, LOCAL, need(true));
        assert!(sent(&a, FETCH).is_empty());
        let mut data = done(&[1, 2], "u");
        if case == "duplicate" {
            for entry in data["items"].as_array_mut().unwrap() {
                entry["imported"] = json!(0);
                entry["updated"] = json!(0);
            }
        }
        deliver(&mut a, APPLY, data);
        match case {
            "offline" => price_book(&mut a, "p", true, false),
            "blocked" => price_book(&mut a, "p", false, true),
            "switch" => price_book(&mut a, "another", false, false),
            "unknown_network" => {
                a.reads.remove("ui.network.offline");
            }
            "locked" => a.locked = true,
            "duplicate" | "before" | "started_offline" => {
                assert!(waiting(&a, LOCAL).is_empty());
                assert!(sent(&a, FETCH).is_empty());
                continue;
            }
            _ => {}
        }
        let status = if case == "empty" {
            json!({"pairs":[]})
        } else {
            need(case != "rough")
        };
        answered(&mut a, LOCAL, status);
        if case == "allowed" {
            assert_eq!(
                sent(&a, FETCH),
                [&json!({"provider":"kraken","expected_scope":a.expected_scope()})]
            );
        } else {
            assert!(sent(&a, FETCH).is_empty(), "{case}");
        }
    }
}

#[test]
fn a_changed_import_fills_existing_gaps_once_and_refreshes_open_review() {
    use crate::settings::prices;
    let mut a = start();
    price_book(&mut a, "p", false, false);
    a.route = Route("/review".into());
    crate::review::poll(&mut a, &mut rune::Tx::default());
    let local = "ui.rates.history.status";
    let fetch = "ui.rates.history.fetch";
    answered(&mut a, local, json!({"pairs":[]}));
    let before = sent(&a, "ui.journals.quarantine").len();
    let book = prices::online_book(&a);
    prices::after_import(&mut a, book);
    answered(
        &mut a,
        local,
        json!({"pairs":[{"pair":"ETH-EUR","available":true,"transactions":1}]}),
    );
    assert_eq!(sent(&a, fetch).len(), 1);
    answered(
        &mut a,
        fetch,
        json!({"pairs":[{"pair":"ETH-EUR","status":"loaded","transactions":1}],
        "journals":{"result":{"auto_priced":1}}}),
    );
    assert_eq!(sent(&a, "ui.journals.quarantine").len(), before + 1);
    answered(&mut a, local, json!({"pairs":[]}));
    assert_eq!(sent(&a, fetch).len(), 1);
}

#[test]
fn an_import_during_a_fetch_can_extend_the_same_pairs_date_range_only_once() {
    use crate::settings::prices;
    let local = "ui.rates.history.status";
    let fetch = "ui.rates.history.fetch";
    for case in ["loaded", "not_listed", "offline"] {
        let mut a = start();
        price_book(&mut a, "p", false, false);
        let book = prices::online_book(&a);
        let gap = json!({"pairs":[{"pair":"ETH-EUR","available":true,"transactions":1}]});
        prices::after_import(&mut a, book.clone());
        answered(&mut a, local, gap.clone());
        prices::after_import(&mut a, book);
        answered(&mut a, local, gap.clone());
        assert_eq!(sent(&a, fetch).len(), 1);
        let status = if case == "not_listed" { case } else { "loaded" };
        let result = json!({"pairs":[{"pair":"ETH-EUR","status":status,"transactions":1}]});
        answered(&mut a, fetch, result.clone());
        price_book(&mut a, "p", case == "offline", false);
        answered(&mut a, local, gap.clone());
        if case == "loaded" {
            assert_eq!(sent(&a, fetch).len(), 2);
            answered(&mut a, fetch, result);
            answered(&mut a, local, gap);
            assert_eq!(sent(&a, fetch).len(), 2);
        } else {
            assert_eq!(sent(&a, fetch).len(), 1);
        }
    }
}

#[test]
fn only_counting_a_held_row_checks_prices_again() {
    for counts in [false, true] {
        let mut a = holding();
        a.route = Route("/review".into());
        price_book(&mut a, "p", false, false);
        batch::settle(&mut a, "t1", counts);
        answered(&mut a, SETTLE, json!({"updated":true}));
        assert_eq!(
            waiting(&a, "ui.rates.history.status").len(),
            usize::from(counts)
        );
    }
}

#[cfg(feature = "tooling")]
#[test]
fn import_receipt_keeps_blockers_visible_and_copies_in_details() {
    let size = (920., 700.);
    let spec = rune::AppSpec::new("imports", size, start, |a, cx| {
        super::super::view(a, cx, &a.tk(), &mut Vec::new())
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.state.onboarding.identity = Some(Default::default());
    rt.update(|a, _| {
        scenes::scene_one(a);
        let more = json!([
            {"index":2,"name":"copy.csv","format":"cointracking_csv",
                "status":"duplicate","reason":"identical","duplicate_of":1},
            {"index":3,"name":"wide.csv","format":"unknown","status":"blocked",
                "reason":"limit","detail":{"reason":"columns","maximum":512}}
        ]);
        st(a)
            .preview
            .as_mut()
            .unwrap()
            .files
            .extend(Vec::<Item>::deserialize(more).unwrap());
    });
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-attention").is_some());
    assert!(rt.find("inbox-foot").is_some());
    assert!(rt.find("inbox-ignored").is_none());
    rt.click("inbox-receipts");
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-ignored").is_some());
    rt.update(|a, _| {
        *st(a) = State::default();
        scenes::scene_gaps(a);
    });
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-need-1").is_some());
    assert!(rt.find("inbox-need-14").is_none());
    assert!(rt.find("inbox-correct-15").is_some());
    assert!(rt.find("inbox-need-15").is_some());
    rt.update(|a, _| {
        let files = &mut st(a).preview.as_mut().unwrap().files;
        files.iter_mut().find(|f| f.index == 15).unwrap().can_skip = false;
    });
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-correct-15").is_some());
    assert!(rt.find("inbox-need-15").is_none());
}

#[cfg(feature = "tooling")]
#[test]
fn smart_import_keeps_completed_files_out_of_the_way() {
    let size = (920., 700.);
    for scene in [scenes::scene_one, scenes::scene, scenes::scene_review] {
        let spec = rune::AppSpec::new("imports", size, start, |a, cx| {
            super::super::view(a, cx, &a.tk(), &mut Vec::new())
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.onboarding.identity = Some(Default::default());
        rt.frame(1. / 60.);
        assert!(rt.find("inbox-drop").is_some());
        assert!(rt.find("imports-sources").is_none());
        rt.update(move |a, _| scene(a));
        rt.frame(1. / 60.);
        assert!(rt.find("inbox-receipts").is_some());
        assert!(rt.find("inbox-actions").is_some());
        assert!(rt.find("inbox-undo").is_none());
        assert!(rt.find("inbox-files").is_none());
        let st = &rt.state.wallets.imports.inbox;
        assert_eq!(
            rt.find("inbox-transactions").is_some(),
            st.questions() == 0 && st.held().is_empty()
        );
        let done = st.rows().into_iter().find(|i| st.done(i)).unwrap().index;
        let file = format!("inbox-file-{done}");
        assert!(rt.find(&file).is_none());
        if !st.held().is_empty() {
            assert!(rt.find("inbox-reviewing").is_some());
        }
        if st.questions() > 0 {
            assert!(rt.find("inbox-need-1").is_some());
        }
        rt.click("inbox-receipts");
        rt.frame(1. / 60.);
        assert!(rt.find(&file).is_some());
        rt.click("inbox-receipts");
        rt.frame(1. / 60.);
        assert!(rt.find(&file).is_none());
    }
}

#[cfg(feature = "tooling")]
#[test]
fn receipt_reveals_one_file_directly_and_offline_only_explains_actual_gaps() {
    let size = (920., 700.);
    let spec = rune::AppSpec::new("imports", size, start, |a, cx| {
        let mut layer = Vec::new();
        let body = super::super::view(a, cx, &a.tk(), &mut layer);
        rune_kit::root(body, layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        a.onboarding.identity = Some(Default::default());
        price_book(a, "p", true, false);
        scenes::scene_update(a);
    });
    rt.frame(1. / 60.);
    assert!(rt.find("import-prices-offline").is_none());
    rt.click("inbox-receipts");
    rt.frame(1. / 60.);
    assert_eq!(st(&mut rt.state).opened.as_deref(), Some("scene-1"));
    rt.click("inbox-receipts");
    rt.frame(1. / 60.);
    assert!(st(&mut rt.state).opened.is_none());
    for (index, multiple) in [(0, true), (1, false)] {
        rt.click("inbox-actions");
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        rt.click(&format!("inbox-actions-list-item{index}"));
        assert!(rt.file_dialog().is_some());
        assert_eq!(rt.file_dialog_multiple(), multiple);
        rt.resolve_file_dialog_files(None).unwrap();
        rt.frame(1. / 60.);
        assert!(st(&mut rt.state).menu.is_none());
        assert!(rt.find("inbox-transactions").is_some());
    }
    rt.update(|a, _| {
        crate::settings::prices::load(a);
        answered(
            a,
            "ui.rates.history.status",
            json!({"pairs":[{"pair":"ETH-EUR","available":true,"transactions":2}]}),
        );
    });
    rt.frame(1. / 60.);
    assert!(rt.find("import-prices-offline").is_some());
    assert!(rt.find("inbox-price-gaps").is_some());
    assert!(rt.find("import-kraken-once").is_none());
    assert!(sent(&rt.state, "ui.rates.history.fetch").is_empty());
    rt.click("inbox-transactions");
    assert_eq!(rt.state.route.0, "/transactions?period=all&wallet=Kraken");
}

#[cfg(feature = "tooling")]
#[test]
fn pending_review_keeps_the_transactions_link_in_the_menu() {
    let size = (920., 700.);
    let spec = rune::AppSpec::new("imports", size, start, |a, cx| {
        let mut layer = Vec::new();
        let body = super::super::view(a, cx, &a.tk(), &mut layer);
        rune_kit::root(body, layer)
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        a.onboarding.identity = Some(Default::default());
        scenes::scene_review(a);
    });
    rt.frame(1. / 60.);
    assert!(rt.find("inbox-transactions").is_none());
    assert!(rt.find("inbox-reviewing").is_some());
    rt.click("inbox-actions");
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    rt.click("inbox-actions-list-item0");
    assert_eq!(rt.state.route.0, "/transactions?period=all");
    assert!(sent(&rt.state, SETTLE).is_empty());
}
