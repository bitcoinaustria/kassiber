use super::*;
use crate::app::{
    Privacy, Route,
    tests::{answer, drop_answers, quiet_app, refuse},
};

const PLAN: &str = "ui.wallets.inbox_plan";
const APPLY: &str = "ui.wallets.inbox_apply";

fn start() -> App {
    let mut a = quiet_app();
    a.route = Route("/imports".into());
    a.locked = false;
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

fn pending(a: &App, kind: &str) -> String {
    a.pending
        .iter()
        .find(|(_, (_, k, _))| k == kind)
        .unwrap()
        .0
        .clone()
}

fn deliver(a: &mut App, kind: &str, data: Value) {
    let id = pending(a, kind);
    drop_answers(a);
    answer(a, &id, kind, data);
    a.pump();
    assert!(a.read(kind).is_none());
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

/// Two exports read and planned from one folder.
fn two() -> App {
    let mut a = start();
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
        asset_count: 1,
    };
    set_lang(Lang::De);
    assert_eq!(coverage.dates(), "01.02.2023 – 02.01.2024");
    set_lang(Lang::En);
    assert_eq!(coverage.dates(), "2023-02-01 – 2024-01-02");
    coverage.last_date.clone_from(&coverage.first_date);
    assert_eq!(coverage.dates(), "2023-02-01");
    set_lang(original);
}

#[test]
fn dropped_files_are_read_and_planned_at_once_then_imported_only_when_confirmed() {
    let mut a = two();
    let scope = a.expected_scope();
    let refs = json!([{"index":1,"digest":"hash-1"},{"index":2,"digest":"hash-2"}]);
    let args = json!({"paths":["/exports"],"files":refs,"expected_scope":scope});
    assert_eq!(
        a.sent,
        vec![
            (KIND.to_owned(), json!({"paths":["/exports"]})),
            (PLAN.to_owned(), args.clone()),
        ]
    );
    batch::toggle(&mut a, None);
    batch::apply(&mut a);
    assert!(sent(&a, APPLY).is_empty());
    batch::toggle(&mut a, None);
    batch::toggle(&mut a, Some(2));
    batch::apply(&mut a);
    batch::apply(&mut a);
    let mut confirmed = args;
    confirmed["token"] = json!("verified");
    confirmed["selected"] = json!([1]);
    confirmed["confirm"] = json!(true);
    assert_eq!(sent(&a, APPLY), vec![&confirmed]);
    // Escape and Clear leave a running import alone.
    st(&mut a).clear();
    assert!(st(&mut a).applying.is_some());
}

#[test]
fn an_import_reports_its_result_and_the_other_files_stay_with_a_new_plan() {
    let mut a = two();
    batch::toggle(&mut a, Some(2));
    batch::apply(&mut a);
    deliver(
        &mut a,
        APPLY,
        json!({"items":[{"index":1,"batch_id":"run"}],"imported":3,"updated":1,"skipped":4,
            "journals":{"status":"failed","error":{"message":"Journal unavailable"}}}),
    );
    assert!(a.shell.journals_failed.is_some());
    assert!(a.sent.iter().any(|(kind, _)| kind == "status"));
    let receipt = st(&mut a).receipt.as_ref().unwrap();
    assert!(receipt.warning);
    assert_eq!(receipt.wallet.as_deref(), Some("Bitstamp"));
    let rows: Vec<_> = st(&mut a).rows().iter().map(|i| i.index).collect();
    assert_eq!(rows, [2]);
    assert_eq!(
        sent(&a, PLAN)[1]["files"],
        json!([{"index":2,"digest":"hash-2"}])
    );
    // More files replace a finished selection, and join an open one.
    st(&mut a).complete("hash-2".into());
    st(&mut a).planning = None;
    drop_in(&mut a, &["/later.csv"]);
    assert_eq!(sent(&a, KIND)[1], &json!({"paths":["/later.csv"]}));
}

#[test]
fn added_files_join_the_selection_and_keep_what_was_decided() {
    let mut a = two();
    batch::choose(&mut a, 2, |c| c.label = Some("Old trades".into()));
    batch::toggle(&mut a, Some(1));
    drop_in(&mut a, &["/exports", "/more.csv"]);
    assert_eq!(
        sent(&a, KIND)[1],
        &json!({"paths":["/exports","/more.csv"]})
    );
    // The list stays while the files are read, and after a failed read.
    assert_eq!(st(&mut a).rows().len(), 2);
    let files = json!([
        ready(1, "bitstamp_csv"),
        ready(2, "cointracking_csv"),
        ready(3, "river_csv")
    ]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let asked = *sent(&a, PLAN).last().unwrap();
    assert_eq!(asked["files"].as_array().unwrap().len(), 3);
    assert_eq!(asked["choices"], json!([{"index":2,"label":"Old trades"}]));
    assert!(st(&mut a).selected().iter().all(|e| e.index != 1));
}

#[test]
fn a_selection_that_cannot_be_read_leaves_the_list_as_it_was() {
    let mut a = two();
    drop_in(&mut a, &["/gone.csv"]);
    reject(&mut a, KIND, "validation");
    let st = st(&mut a);
    assert!(st.failed);
    assert_eq!(st.paths, ["/exports"]);
    assert_eq!(st.rows().len(), 2);
}

#[test]
fn a_choice_asks_for_a_new_plan_and_cannot_be_imported_before_it() {
    let mut a = two();
    batch::choose(&mut a, 1, |c| c.wallet = Some("w2".into()));
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":1,"wallet":"w2"}])
    );
    // The rows keep what they show meanwhile.
    assert_eq!(st(&mut a).planned().len(), 2);
    batch::apply(&mut a);
    assert!(sent(&a, APPLY).is_empty());
    // A second choice before the answer: only the newest plan counts.
    let first = pending(&a, PLAN);
    batch::choose(&mut a, 2, |c| c.label = Some("Trades".into()));
    drop_answers(&mut a);
    answer(&mut a, &first, PLAN, plan(vec![], vec![]));
    a.pump();
    assert_eq!(st(&mut a).planned().len(), 2);
    assert!(st(&mut a).planning.is_some());
    let choices = json!([{"index":1,"wallet":"w2"},{"index":2,"label":"Trades"}]);
    assert_eq!(sent(&a, PLAN)[2]["choices"], choices);
}

#[test]
fn a_refused_choice_goes_back_to_the_last_one_that_worked() {
    let mut a = two();
    batch::choose(&mut a, 1, |c| c.timezone = Some("Nowhere".into()));
    reject(&mut a, PLAN, "validation");
    assert!(sent(&a, PLAN)[2].get("choices").is_none());
    assert!(!st(&mut a).failed);
    // A refusal without a choice to blame is said, and nothing asks again by itself.
    reject(&mut a, PLAN, "import_preview_stale");
    assert!(st(&mut a).failed);
    assert!(!poll(&mut a));
    again(&mut a);
    assert_eq!(sent(&a, KIND)[1], &json!({"paths":["/exports"]}));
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
    assert!(!st(&mut a).failed);
    reject(&mut a, PLAN, "daemon_exited");
    assert_eq!(sent(&a, PLAN).len(), 2);
    assert!(st(&mut a).failed);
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
    assert_eq!(bound, [1, 2, 3, 4, 5]);
    let decisions = vec![
        json!({"index":1,"need":"wallet","wallets":["w1","w2"]}),
        json!({"index":2,"need":"timezone"}),
        json!({"index":3,"need":"overlap"}),
        json!({"index":4,"need":"rows","detail":{"row":14,"reason":"amount"}}),
    ];
    deliver(&mut a, PLAN, plan(vec![], decisions));
    let list = st(&mut a);
    let needs: Vec<_> = (1..=12)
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
            // The core left it to individual review without a reason.
            Some(Need::Setup),
            Some(Need::Columns),
            Some(Need::Review),
            Some(Need::Review),
            Some(Need::Setup),
            None,
            None,
            None,
        ]
    );
    let order: Vec<_> = st(&mut a).rows().iter().map(|i| i.index).collect();
    assert_eq!(order, [2, 6, 7, 8, 9, 1, 3, 4, 5, 10, 11, 12]);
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
    assert_eq!(st.selected().len(), 1);
    assert!(matches!(
        st.status(st.item(2).unwrap()),
        batch::Status::Needs(Need::Setup, _)
    ));
}

#[test]
fn linked_exports_are_ticked_and_directed_together() {
    for missing in [true, false] {
        let mut a = start();
        drop_in(&mut a, &["/exports"]);
        let files = [1, 2].map(|n| ready(n, "bitstamp_csv"));
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        let mut items = [1, 2]
            .map(|n| {
                let mut item = planned(n, "bitstamp_csv", "Bitstamp", None);
                item["export_group"] = json!([1, 2]);
                item
            })
            .to_vec();
        if missing {
            items.pop();
        }
        deliver(&mut a, PLAN, plan(items, vec![]));
        if missing {
            assert!(st(&mut a).plan.is_none() && st(&mut a).failed);
            continue;
        }
        batch::toggle(&mut a, Some(2));
        batch::apply(&mut a);
        assert!(sent(&a, APPLY).is_empty());
        batch::choose(&mut a, 2, |c| c.wallet = Some("w1".into()));
        assert_eq!(
            sent(&a, PLAN)[1]["choices"],
            json!([{"index":1,"wallet":"w1"},{"index":2,"wallet":"w1"}])
        );
    }
}

#[test]
fn files_linked_across_wallets_are_ticked_together_but_directed_apart() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = [ready(1, "bitstamp_csv"), ready(2, "cointracking_csv")];
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let mut items = vec![
        planned(1, "bitstamp_csv", "Bitstamp", None),
        planned(2, "cointracking_csv", "CoinTracking", None),
    ];
    for item in &mut items {
        item["export_group"] = json!([1, 2]);
    }
    items[1]["held"] = json!(2);
    deliver(&mut a, PLAN, plan(items, vec![]));
    assert_eq!(st(&mut a).selected().len(), 2);
    batch::toggle(&mut a, Some(1));
    assert!(st(&mut a).selected().is_empty());
    batch::toggle(&mut a, Some(1));
    batch::choose(&mut a, 1, |c| c.wallet = Some("w1".into()));
    assert_eq!(
        sent(&a, PLAN)[1]["choices"],
        json!([{"index":1,"wallet":"w1"}])
    );
}

#[test]
fn a_whole_folder_is_one_selection_and_a_refused_import_reads_it_again() {
    let mut a = start();
    drop_in(&mut a, &["/folder"]);
    let files: Vec<_> = (1..=120).map(|n| ready(n, "cointracking_csv")).collect();
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let items = (1..=120)
        .map(|n| planned(n, "cointracking_csv", &format!("History {n}"), None))
        .collect();
    deliver(&mut a, PLAN, plan(items, vec![]));
    batch::toggle(&mut a, Some(119));
    batch::apply(&mut a);
    let selected = sent(&a, APPLY)[0]["selected"].as_array().unwrap();
    assert_eq!(selected.len(), 119);
    assert!(selected.contains(&json!(120)) && !selected.contains(&json!(119)));
    reject(&mut a, APPLY, "import_preview_stale");
    assert!(st(&mut a).plan.is_none());
    assert_eq!(sent(&a, KIND).len(), 2);
    batch::apply(&mut a);
    assert_eq!(sent(&a, APPLY).len(), 1);
}

#[test]
fn privacy_mode_holds_the_plan_until_it_is_off() {
    let mut a = start();
    a.prefs.privacy = Privacy::HideAmounts;
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    assert!(sent(&a, PLAN).is_empty() && !poll(&mut a));
    a.prefs.privacy = Privacy::Normal;
    assert!(poll(&mut a) && !poll(&mut a));
    // Turned on while the plan was out: its answer is not shown, and asked for again.
    a.prefs.privacy = Privacy::HideAmounts;
    let item = || planned(1, "bitstamp_csv", "Bitstamp", Some("w1"));
    deliver(&mut a, PLAN, plan(vec![item()], vec![]));
    assert!(st(&mut a).plan.is_none() && !st(&mut a).failed);
    a.prefs.privacy = Privacy::Normal;
    assert!(poll(&mut a));
    deliver(&mut a, PLAN, plan(vec![item()], vec![]));
    a.prefs.privacy = Privacy::HideAmounts;
    batch::toggle(&mut a, Some(1));
    batch::choose(&mut a, 1, |c| c.wallet = Some("w2".into()));
    batch::apply(&mut a);
    assert!(sent(&a, APPLY).is_empty() && st(&mut a).choices.is_empty());
    assert_eq!(st(&mut a).selected().len(), 1);
}

#[test]
fn a_plan_about_other_files_is_refused() {
    let mut a = start();
    drop_in(&mut a, &["/exports"]);
    let files = json!([ready(1, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    let items = vec![planned(4, "bitstamp_csv", "Bitstamp", None)];
    deliver(&mut a, PLAN, plan(items, vec![]));
    assert!(st(&mut a).plan.is_none() && st(&mut a).failed);
}

#[test]
fn leaving_drops_the_files_but_keeps_a_submitted_import() {
    let mut a = two();
    batch::apply(&mut a);
    crate::wallets::on_leave(&mut a, "/imports");
    assert!(st(&mut a).paths.is_empty() && st(&mut a).preview.is_none());
    deliver(
        &mut a,
        APPLY,
        json!({"items":[{"index":1},{"index":2}],"imported":8,"updated":1,"skipped":4,
            "journals":{"status":"failed","error":{"message":"Journal unavailable"}}}),
    );
    assert!(a.shell.journals_failed.is_some());
    assert_eq!(a.wallets.imports_done, 1);
    assert!(st(&mut a).receipt.is_none() && !st(&mut a).busy());
}

#[test]
fn private_and_stale_selections_are_ignored_and_leaving_discards_answers() {
    let mut a = start();
    let token = Arc::new(());
    st(&mut a).picker = Some(token.clone());
    assert!(dismiss(&mut a) && !dismiss(&mut a));
    st(&mut a).picker = Some(Arc::new(()));
    picked(&mut a, token, Ok(Some(vec![PathBuf::from("/old")])));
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
    assert!(st(&mut a).completed.is_empty());
    assert!(st(&mut a).statement.is_some());
    assert_eq!(stale(&a), [false, false]);
    statement::submit(&mut a);
    let done = json!({"lines_new":2,"lines_existing":0,"already_imported":false});
    let id = pending(&a, IMPORT);
    drop_answers(&mut a);
    answer(&mut a, &id, IMPORT, done);
    a.pump();
    assert!(st(&mut a).completed.contains("hash-1"));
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

/// An unknown table opens the column page with the file already read, and its import takes it off
/// the list.
#[test]
fn an_unknown_table_opens_its_columns_and_leaves_the_list_once_imported() {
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
    assert!(st(&mut a).item(4).is_some() && !st(&mut a).completed.contains("hash-4"));
    // Chosen directly, the daemon reads the path itself, whatever the size.
    st(&mut a).paths = vec!["/private/otc.csv".into(), "/other".into()];
    a.sent.clear();
    open_file(&mut a, 4);
    assert_eq!(
        sent(&a, MATCH),
        vec![&json!({"source_file":"/private/otc.csv"})]
    );
    finished(&mut a, "hash-4");
    assert!(st(&mut a).completed.contains("hash-4"));
}

/// A file found in a folder has no path to sync from: its setup creates the wallet, imports the
/// reviewed selection once and takes the file off the list.
#[test]
fn a_folder_file_set_up_by_hand_is_imported_once_from_its_selection() {
    const CREATE: &str = "ui.wallets.create";
    const FILE: &str = "ui.wallets.import_file";
    let mut a = start();
    drop_in(&mut a, &["/private"]);
    let files = json!([ready(1, "river_csv"), ready(2, "bitstamp_csv")]);
    deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
    deliver(&mut a, PLAN, plan(vec![], vec![]));
    open_file(&mut a, 1);
    assert_eq!(a.wallets.add.form_for, "river");
    assert_eq!(a.wallets.add.form.source_file.text, "export-1.csv");
    a.wallets.add.form.label = rune::TextEdit::new("River");
    crate::wallets::add::submit::submit(&mut a);
    let create = sent(&a, CREATE)[0];
    assert!(create.get("source_file").is_none() && create.get("inbox").is_none());
    let answered = |a: &mut App, kind: &str, data: Value| {
        let id = pending(a, kind);
        drop_answers(a);
        answer(a, &id, kind, data);
        a.pump();
    };
    answered(&mut a, CREATE, json!({"id":"new","label":"River"}));
    let import = sent(&a, FILE)[0];
    assert!(import.get("source_file").is_none());
    assert_eq!(
        import["inbox"],
        json!({"paths":["/private"],"index":1,"digest":"hash-1"})
    );
    answered(&mut a, FILE, json!({"imported":3,"skipped":0}));
    assert!(st(&mut a).completed.contains("hash-1"));
    let rows: Vec<_> = st(&mut a).rows().iter().map(|i| i.index).collect();
    assert_eq!(rows, [2]);
}

/// A setup that imported its file takes it off the list; closing it undone does not. Either way
/// the book may have changed, so the plan is asked for again.
#[test]
fn closing_a_setup_renews_the_plan() {
    let mut a = two();
    a.ov.add_open = true;
    assert!(!poll(&mut a));
    a.ov.add_open = false;
    assert!(poll(&mut a));
    assert_eq!(sent(&a, PLAN).len(), 2);
    finished(&mut a, "hash-1");
    assert!(poll(&mut a));
    assert_eq!(
        sent(&a, PLAN)[2]["files"],
        json!([{"index":2,"digest":"hash-2"}])
    );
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
    assert!(st(&mut a).paths.is_empty() && st(&mut a).planned().is_empty());
    assert_eq!(st(&mut a).rows().len(), 201);
}
