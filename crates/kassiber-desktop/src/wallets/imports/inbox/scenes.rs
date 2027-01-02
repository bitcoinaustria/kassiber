//! SYNTHETIC. States of Smart Import with the answers the daemon gives, for snapshots.
use rune::TextEdit;
use serde_json::{Value, json};

use super::{Choice, batch, statement};
use crate::app::App;

/// A file as the preview reports it.
fn file(index: usize, name: &str, format: &str, rows: usize, from: &str, to: &str) -> Value {
    json!({"index":index,"name":name,"format":format,"status":"ready","reason":"recognized",
        "rows":rows,"digest":format!("scene-{index}"),
        "coverage":{"first_date":from,"last_date":to,"asset_count":1}})
}

fn with(mut file: Value, more: Value) -> Value {
    if let (Some(file), Value::Object(more)) = (file.as_object_mut(), more) {
        file.extend(more);
    }
    file
}

fn item(index: usize, format: &str, label: &str, wallet: Option<&str>, imported: usize) -> Value {
    json!({"index":index,"format":format,"label":label,"wallet_id":wallet,
        "new_wallet":wallet.is_none(),"destination":if wallet.is_some() {"matched"} else {"new"},
        "save_sync_path":false,"crypto":false,"imported":imported,"updated":0,"skipped":0,
        "left_out":[]})
}

/// Rows that wait for the user: a repeat of another source, and one nobody can place.
fn held() -> Value {
    let like = |label: &str, date: &str, amount: &str| json!({"label":label,"date":date,"amount":amount,"asset":"BTC"});
    json!([
        {"transaction_id":"h2","date":"2024-07-09T08:12:00Z","direction":"outbound","amount":"0.005",
            "asset":"BTC","reason":"other_amount","other":like("Cold Storage 2024", "2024-07-09T08:12:00Z", "0.0045")},
    ])
}

fn wallets() -> Value {
    json!([
        {"id":"w1","label":"Bitstamp","format_match":true},
        {"id":"w2","label":"Bitstamp business","format_match":true},
        {"id":"w3","label":"Bitvavo","format_match":false},
        {"id":"w4","label":"Cold Storage 2024","format_match":false},
        {"id":"w5","label":"Spending","format_match":false}
    ])
}

/// Shows `files` and `plan`. No paths: nothing here can send a request.
fn show(app: &mut App, files: Vec<Value>, items: Vec<Value>, decisions: Vec<Value>) {
    crate::wallets::scene_route(app, "/imports");
    let scope = app.expected_scope();
    let st = &mut app.wallets.imports.inbox;
    st.preview = serde_json::from_value(json!({"files":files,"truncated":false})).ok();
    st.plan = serde_json::from_value(json!({"token":"scene","items":items,
        "wallets":wallets(),"decisions":decisions}))
    .ok();
    if let Some(plan) = &mut st.plan {
        plan.scene(scope);
    }
    assert!(st.preview.is_some() && st.plan.is_some(), "synthetic plan");
}

/// Puts what the plan holds for `files` into the book, as an import does.
fn import(app: &mut App, files: &[usize]) {
    let st = &mut app.wallets.imports.inbox;
    let mut keys = Vec::new();
    for entry in st.plan.iter().flat_map(|p| &p.items) {
        if files.contains(&entry.index) {
            let mut entry = entry.clone();
            entry
                .wallet_id
                .get_or_insert_with(|| format!("new-{}", entry.label));
            let key = format!("scene-{}", entry.index);
            st.results.insert(key.clone(), Some(entry));
            keys.push(key);
        }
    }
    st.runs.push(batch::Run {
        undo: "scene".into(),
        files: keys,
        created: Default::default(),
    });
}

fn one(app: &mut App, name: &str) {
    let source = file(1, name, "cointracking_csv", 362, "2019-01-03", "2022-10-12");
    let brought = item(1, "cointracking_csv", "CoinTracking", None, 362);
    show(app, vec![source], vec![brought], vec![]);
}

pub(in crate::wallets::imports) fn scene_one(app: &mut App) {
    one(app, "cointracking-trades.csv");
    import(app, &[1]);
}

/// A longer version of an existing export.
pub(in crate::wallets::imports) fn scene_update(app: &mut App) {
    let source = file(
        1,
        "kraken-spot-ledgers.csv",
        "kraken_csv",
        612,
        "2022-11-09",
        "2026-12-24",
    );
    let brought = with(
        item(1, "kraken_csv", "Kraken", Some("w6"), 12),
        json!({"skipped":600}),
    );
    show(app, vec![source], vec![brought], vec![]);
    import(app, &[1]);
}

pub(in crate::wallets::imports) fn scene_actions(app: &mut App) {
    scene_update(app);
    app.wallets.imports.inbox.menu = Some(super::list::Menu::Actions);
}

/// Every kind of row at once, planned and not imported.
fn mixed(app: &mut App) {
    let needs = |reason: &str| json!({"status":"needs_input","reason":reason,"coverage":null});
    let out = |status: &str, reason: &str| json!({"status":status,"reason":reason,"rows":null,"coverage":null,"digest":null});
    let files = vec![
        with(
            file(1, "kontoauszug-2024.csv", "bank_csv", 84, "", ""),
            needs("review_evidence"),
        ),
        with(
            file(2, "vault-descriptor.txt", "wallet_export", 0, "", ""),
            with(needs("wallet_export"), json!({"rows":null})),
        ),
        with(
            file(3, "otc-trades-2023.xlsx", "generic_ledger", 41, "", ""),
            needs("map_columns"),
        ),
        with(
            file(4, "bisq-tradeHistory.csv", "bisq_csv", 17, "", ""),
            needs("choose_timezone"),
        ),
        file(
            5,
            "cointracking-2019-2022.csv",
            "cointracking_csv",
            362,
            "2019-01-03",
            "2022-10-12",
        ),
        file(
            6,
            "bitstamp-transactions.csv",
            "bitstamp_csv",
            543,
            "2023-01-02",
            "2025-12-01",
        ),
        with(
            file(
                7,
                "bitvavo-export.csv",
                "bitvavo_csv",
                107,
                "2024-01-02",
                "2025-12-01",
            ),
            json!({"coverage":{"first_date":"2024-01-02","last_date":"2025-12-01","asset_count":3}}),
        ),
        file(
            8,
            "bitstamp-business.csv",
            "bitstamp_csv",
            96,
            "2024-03-11",
            "2025-11-28",
        ),
        with(
            file(
                9,
                "blockpit-2022.csv",
                "blockpit_csv",
                219,
                "2022-07-12",
                "2023-08-03",
            ),
            json!({"suggested_source":5,"overlaps":[{"index":5,"matches":219,"conflicts":0}]}),
        ),
        file(
            10,
            "river-activity.csv",
            "river_csv",
            58,
            "2023-05-04",
            "2025-10-30",
        ),
        with(
            file(11, "bitvavo-export (1).csv", "bitvavo_csv", 0, "", ""),
            with(out("duplicate", "identical"), json!({"duplicate_of":7})),
        ),
        with(
            file(12, "electrum-backup.dat", "unknown", 0, "", ""),
            out("blocked", "private_material"),
        ),
        with(
            file(13, "IMG_2041.heic", "unknown", 0, "", ""),
            out("unsupported", "unknown"),
        ),
        file(14, "bisq-transactions.csv", "bisq_csv", 21, "", ""),
    ];
    let items = vec![
        with(
            item(4, "bisq_csv", "Bisq", None, 12),
            json!({"timezone":"Europe/Vienna","export_group":[4,14]}),
        ),
        with(
            item(14, "bisq_csv", "Bisq", None, 0),
            json!({"timezone":"Europe/Vienna","export_group":[4,14]}),
        ),
        with(
            item(5, "cointracking_csv", "CoinTracking", None, 362),
            json!({"skipped":179,"in_book":179,"in_book_wallets":["Bitstamp","Cold Storage 2024"],
                "left_out":[{"reason":"cancelled","count":3}]}),
        ),
        with(
            item(6, "bitstamp_csv", "Bitstamp", Some("w1"), 123),
            json!({"updated":4,"skipped":416,"held":1,"held_rows":held()}),
        ),
        with(
            item(7, "bitvavo_csv", "Bitvavo 2", None, 107),
            json!({"save_sync_path":true,"crypto":true,
                "left_out":[{"reason":"fiat_only","count":12},{"reason":"unsupported_asset","count":2}]}),
        ),
        with(
            item(
                9,
                "blockpit_csv",
                "CoinTracking",
                Some("new-CoinTracking"),
                0,
            ),
            json!({"skipped":219,"in_book":219,"in_book_wallets":["CoinTracking"]}),
        ),
    ];
    let decisions = vec![
        json!({"index":8,"need":"wallet","wallets":["w1","w2"]}),
        json!({"index":10,"need":"rows","detail":{"row":14,"reason":"amount"}}),
    ];
    show(app, files, items, decisions);
}

/// The completed exports stay in the receipt, the others ask.
pub(in crate::wallets::imports) fn scene(app: &mut App) {
    mixed(app);
    import(app, &[4, 5, 6, 7, 9, 14]);
}

/// The drop as it is imported.
pub(in crate::wallets::imports) fn scene_importing(app: &mut App) {
    few(app);
    let scope = app.expected_scope();
    app.wallets.imports.inbox.go = Some(scope);
}

/// Five files, nothing to ask: new and known wallets, one with nothing new, prices only.
fn few(app: &mut App) {
    let files = vec![
        file(
            1,
            "cointracking-2019-2022.csv",
            "cointracking_csv",
            544,
            "2019-01-03",
            "2022-10-12",
        ),
        file(
            2,
            "bitstamp-transactions.csv",
            "bitstamp_csv",
            543,
            "2023-01-02",
            "2025-12-01",
        ),
        file(
            3,
            "bitvavo-export.csv",
            "bitvavo_csv",
            119,
            "2024-01-02",
            "2025-12-01",
        ),
        file(
            4,
            "river-activity.csv",
            "river_csv",
            58,
            "2023-05-04",
            "2025-10-30",
        ),
        file(
            5,
            "pocket-orders.csv",
            "pocketbitcoin_csv",
            12,
            "2024-02-01",
            "2025-01-01",
        ),
    ];
    let items = vec![
        with(
            item(1, "cointracking_csv", "CoinTracking", None, 362),
            json!({"skipped":179,"in_book":179,"in_book_wallets":["Bitstamp","Cold Storage 2024"],
                "left_out":[{"reason":"cancelled","count":3}]}),
        ),
        with(
            item(2, "bitstamp_csv", "Bitstamp", Some("w1"), 123),
            json!({"updated":4,"skipped":416,"held":1,"held_rows":held()}),
        ),
        with(
            item(3, "bitvavo_csv", "Bitvavo 2", None, 107),
            json!({"save_sync_path":true,"crypto":true,"left_out":[{"reason":"fiat_only","count":12}]}),
        ),
        with(
            item(4, "river_csv", "River", Some("w6"), 0),
            json!({"skipped":58}),
        ),
        with(
            item(5, "pocketbitcoin_csv", "Pocket Bitcoin", None, 0),
            json!({"updated":12,"new_wallet":false}),
        ),
    ];
    show(app, files, items, vec![]);
}

pub(in crate::wallets::imports) fn scene_result(app: &mut App) {
    few(app);
    import(app, &[1, 2, 3, 4]);
    // Prices only: no wallet, before and after.
    let st = &mut app.wallets.imports.inbox;
    let entry = st
        .plan
        .as_ref()
        .and_then(|p| p.items.iter().find(|e| e.index == 5));
    let entry = entry.cloned();
    st.results.insert("scene-5".into(), entry);
}

fn opened(app: &mut App, index: usize) {
    scene_result(app);
    app.wallets.imports.inbox.opened = Some(format!("scene-{index}"));
}

pub(in crate::wallets::imports) fn scene_opened(app: &mut App) {
    opened(app, 1);
}

pub(in crate::wallets::imports) fn scene_opened_wallet(app: &mut App) {
    opened(app, 2);
}

/// A table back from its columns, with rows still open there.
pub(in crate::wallets::imports) fn scene_table(app: &mut App) {
    let files = vec![
        with(
            file(1, "otc-trades-2023.xlsx", "generic_ledger", 41, "", ""),
            json!({"coverage":null}),
        ),
        file(
            2,
            "bitstamp-transactions.csv",
            "bitstamp_csv",
            543,
            "2023-01-02",
            "2025-12-01",
        ),
    ];
    let left = json!({"left_out":[{"reason":"label","count":2},
        {"reason":"unsupported_asset","count":5}]});
    let items = vec![
        with(item(1, "generic_ledger", "otc-trades-2023", None, 34), left),
        item(2, "bitstamp_csv", "Bitstamp", Some("w1"), 123),
    ];
    show(app, files, items, vec![]);
    import(app, &[1, 2]);
    let st = &mut app.wallets.imports.inbox;
    let columns = Some(json!({}));
    st.choices.insert(
        "scene-1".into(),
        Choice {
            columns,
            ..Choice::default()
        },
    );
    st.opened = Some("scene-1".into());
}

pub(in crate::wallets::imports) fn scene_rename(app: &mut App) {
    opened(app, 3);
    app.wallets.imports.inbox.edit = Some(super::list::Edit {
        index: 3,
        zone: false,
        back: "inbox-rename-3".into(),
        text: TextEdit::new("Bitvavo archive"),
    });
}

/// The rows held for review, under the headline.
pub(in crate::wallets::imports) fn scene_review(app: &mut App) {
    scene_result(app);
    app.wallets.imports.inbox.reviewing = true;
}

/// The same folder dropped once more.
pub(in crate::wallets::imports) fn scene_again(app: &mut App) {
    few(app);
    let st = &mut app.wallets.imports.inbox;
    for entry in st.plan.iter_mut().flat_map(|p| &mut p.items) {
        entry.counts = batch::Counts {
            skipped: 40,
            ..batch::Counts::default()
        };
        entry.held = 0;
        entry.held_rows.clear();
        entry.in_book = 0;
        entry.new_wallet = false;
        entry.wallet_id.get_or_insert_with(|| "w".into());
    }
    import(app, &[1, 2, 3, 4, 5]);
    app.wallets.imports.inbox.runs.clear();
}

/// One of Bisq's two exports, a file with a row that cannot be read, and files that are none.
pub(in crate::wallets::imports) fn scene_gaps(app: &mut App) {
    let out = |index: usize, name: &str| {
        let more = json!({"status":"unsupported","reason":"unknown","rows":null,"coverage":null,
            "digest":null});
        with(file(index, name, "unknown", 0, "", ""), more)
    };
    let names = [
        "IMG_2041.heic",
        "notes.md",
        "readme.txt",
        "logo.svg",
        "budget.key",
        "scan-03.tiff",
        "scan-04.tiff",
        "scan-05.tiff",
    ];
    let mut files = vec![
        file(1, "bisq-transactions.csv", "bisq_csv", 7, "", ""),
        with(
            file(2, "bitstamp-2024.csv", "bitstamp_csv", 48, "", ""),
            json!({"can_skip":true}),
        ),
    ];
    files.extend((3..).zip(names).map(|(index, name)| out(index, name)));
    files.push(with(
        out(11, "barclays.csv"),
        json!({"format":"barclays_smart_investor","reason":"securities"}),
    ));
    files.push(with(
        out(12, "jupiter.csv"),
        json!({"format":"jupiter_futures","reason":"futures"}),
    ));
    files.push(with(
        out(13, "wide.csv"),
        json!({"status":"blocked","reason":"limit",
        "detail":{"reason":"columns","maximum":512}}),
    ));
    files.push(file(14, "trades.csv", "bitfinex_csv", 8, "", ""));
    files.push(with(
        file(15, "orders.csv", "21bitcoin_csv", 71, "", ""),
        json!({"can_skip":true,"can_repair":true}),
    ));
    let decisions = vec![
        json!({"index":14,"need":"review","detail":{"reason":"companion"}}),
        json!({"index":15,"need":"rows","detail":{"row":42,"reason":"amount"}}),
        json!({"index":1,"need":"review","detail":{"reason":"companion"}}),
        json!({"index":2,"need":"rows","detail":{"row":2,"reason":"date"}}),
    ];
    show(app, files, vec![], decisions);
    app.wallets.imports.inbox.opened = Some("scene-2".into());
}

/// After Undo.
pub(in crate::wallets::imports) fn scene_undone(app: &mut App) {
    few(app);
    let st = &mut app.wallets.imports.inbox;
    st.stopped = (1..=5).map(|n| format!("scene-{n}")).collect();
    st.undone = st.stopped.clone();
    st.opened = Some("scene-3".into());
}

/// Undo came too late.
pub(in crate::wallets::imports) fn scene_changed(app: &mut App) {
    scene_result(app);
    let wallets = ["w1".to_owned()].into();
    app.wallets.imports.inbox.notice = Some(batch::Notice::Changed(wallets));
}

/// The answer to an import was lost and the book has nothing of it.
pub(in crate::wallets::imports) fn scene_lost(app: &mut App) {
    scene_undone(app);
    let st = &mut app.wallets.imports.inbox;
    st.opened = None;
    st.undone.clear();
    st.behind = true;
    st.notice = Some(batch::Notice::Lost);
}

fn batch_of(app: &mut App, count: usize) {
    const KINDS: [(&str, &str, &str); 6] = [
        ("bitstamp", "bitstamp_csv", "Bitstamp"),
        ("bitvavo", "bitvavo_csv", "Bitvavo"),
        ("cointracking", "cointracking_csv", "CoinTracking"),
        ("blockpit", "blockpit_csv", "Blockpit"),
        ("river", "river_csv", "River"),
        ("strike", "strike_csv", "Strike"),
    ];
    let (mut files, mut items) = (vec![], vec![]);
    for index in 1..=count {
        let (stem, format, label) = KINDS[index % KINDS.len()];
        let year = 2016 + index % 10;
        files.push(file(
            index,
            &format!("{stem}-{year}-{index:02}.csv"),
            format,
            40 + index * 7,
            &format!("{year}-01-04"),
            &format!("{year}-12-28"),
        ));
        let wallet = (label == "Bitstamp").then_some("w1");
        let label = match wallet {
            Some(_) => label.to_owned(),
            None => format!("{label} {index}"),
        };
        items.push(item(index, format, &label, wallet, 40 + index * 7));
    }
    show(app, files, items, vec![]);
    import(app, &(1..=count).collect::<Vec<_>>());
}

pub(in crate::wallets::imports) fn scene_twelve(app: &mut App) {
    batch_of(app, 12);
}

pub(in crate::wallets::imports) fn scene_many(app: &mut App) {
    batch_of(app, 60);
}

pub(in crate::wallets::imports) fn scene_long(app: &mut App) {
    one(
        app,
        "2024-12-31_full-year-statement_export_account-0042_multisig-vault-at-the-notary_final_v2.csv",
    );
    let st = &mut app.wallets.imports.inbox;
    st.opened = Some("scene-1".into());
    if let Some(entry) = st.plan.as_mut().and_then(|p| p.items.first_mut()) {
        entry.label = "CoinTracking export kept for the notary's office in Vienna".into();
    }
    import(app, &[1]);
}

pub(in crate::wallets::imports) fn scene_menu(app: &mut App) {
    scene(app);
    app.wallets.imports.inbox.menu = Some(super::list::Menu::Wallet(8));
}

pub(in crate::wallets::imports) fn scene_zone(app: &mut App) {
    mixed(app);
    let st = &mut app.wallets.imports.inbox;
    st.opened = Some("scene-4".into());
    st.menu = Some(super::list::Menu::Zone(4));
}

pub(in crate::wallets::imports) fn scene_statement(app: &mut App) {
    scene(app);
    app.wallets.imports.inbox.statement = Some(statement::Form::new(1));
}

pub(in crate::wallets::imports) fn scene_failed(app: &mut App) {
    one(app, "cointracking-trades.csv");
    let st = &mut app.wallets.imports.inbox;
    st.plan = None;
    st.paths = vec!["example".into()];
    st.failed = Some(st.current_selection());
}
