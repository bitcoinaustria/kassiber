//! Synthetic exports with two distinct purchases, two cross-source
//! overlaps and one renamed copy. Only a reviewed import can write the book.
#![cfg(feature = "test-harness")]

#[path = "../../../tests/fixtures/history_samples.rs"]
mod history_samples;
mod support;
#[path = "smart_import/versions.rs"]
mod versions;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use support::Desk;

const BITSTAMP: &str = include_str!("../../../docs/exchanges/samples/bitstamp/purchase.csv");
const BLOCKPIT: &str = include_str!("../../../docs/exchanges/samples/blockpit/transactions.csv");
const COINTRACKING: &str =
    include_str!("../../../docs/exchanges/samples/cointracking/transactions.csv");
const WORDS: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const PREVIEW: &str = "ui.wallets.inbox_preview";
const PLAN: &str = "ui.wallets.inbox_plan";
const APPLY: &str = "ui.wallets.inbox_apply";

fn ask(desk: &Desk, kind: &str, args: &Value) -> Value {
    let record = desk.ask(kind, &args.to_string());
    serde_json::from_str(&kassiber_pyjson::dumps(&record, &Default::default()).unwrap()).unwrap()
}

#[test]
fn same_private_offline_preview_on_both_surfaces() {
    let desk = Desk::new("smart_import_unrecorded");
    let folder = desk.base_path().join("private-path-marker");
    fs::create_dir(&folder).unwrap();
    let original = folder.join("a");
    fs::write(&original, BITSTAMP).unwrap();
    fs::write(folder.join("b.renamed"), BITSTAMP).unwrap();
    fs::write(folder.join("c"), BLOCKPIT).unwrap();
    fs::write(folder.join("d"), COINTRACKING).unwrap();
    fs::write(folder.join("e.csv"), b"\x00\xffopaque-marker").unwrap();
    fs::write(folder.join("f"), format!("private-content-marker {WORDS}")).unwrap();
    let before = desk.tables();
    let result = desk
        .command(&[
            "wallets",
            "inbox-preview",
            "--path",
            folder.to_str().unwrap(),
        ])
        .env("KASSIBER_NO_EGRESS", "1")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let cli: Value = serde_json::from_slice(&result.stdout).unwrap();
    let args = json!({"paths":[folder]});
    let mut daemon = ask(&desk, PREVIEW, &args);
    assert_eq!(daemon["kind"], PREVIEW, "{daemon}");
    // Only the desktop that chose the files gets their base names back.
    for (row, name) in daemon["data"]["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(["a", "b.renamed", "c", "d", "e.csv", "f"])
    {
        assert_eq!(
            row.as_object_mut().unwrap().remove("name"),
            Some(json!(name))
        );
    }
    assert_eq!(cli["data"], daemon["data"]);
    for response in [&cli, &daemon] {
        assert!(!response.to_string().contains("marker"));
    }
    let files = daemon["data"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 6);
    for (i, format, count) in [
        (0, "bitstamp_csv", 1),
        (2, "blockpit_csv", 2),
        (3, "cointracking_csv", 1),
    ] {
        assert_eq!(files[i]["status"], "ready", "{files:?}");
        assert_eq!(files[i]["format"], format);
        assert_eq!(files[i]["rows"], count);
    }
    assert_eq!(files[1]["duplicate_of"], 1);
    assert_eq!(
        files[2]["coverage"],
        json!({
            "first_date":"2023-02-01","last_date":"2024-01-02","asset_count":1
        })
    );
    assert_eq!(
        files[2]["overlaps"],
        json!([
            {"index":1,"matches":1,"conflicts":0},
            {"index":4,"matches":1,"conflicts":0}
        ]),
        "{files:?}"
    );
    assert!(files[1].get("overlaps").is_none());
    for row in &files[4..] {
        assert_eq!(row["status"], "blocked");
        assert!(row.get("digest").is_none());
    }
    assert_eq!(before, desk.tables());
}

fn fresh_book() -> Desk {
    let desk = Desk::with_seed(
        "smart_import_unrecorded",
        Some(
            "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
         VALUES('p','w','Book','EUR','at','2025');
         INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');",
        ),
    );
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) SELECT 'treasury',workspace_id,id,'treasury','Treasury','asset','BTC','fixed' FROM profiles LIMIT 1");
    desk
}

fn folder(desk: &Desk, sources: &[&str]) -> std::path::PathBuf {
    let path = desk.base_path().join("private-path-marker");
    fs::create_dir(&path).unwrap();
    for (i, body) in sources.iter().enumerate() {
        fs::write(path.join((i + 1).to_string()), body).unwrap();
    }
    path
}

fn folder_plan(desk: &Desk, path: &std::path::Path) -> (Value, Value) {
    selection_plan(desk, json!([path]))
}

fn selection_plan(desk: &Desk, paths: Value) -> (Value, Value) {
    chosen_plan(desk, paths, json!([]))
}

/// The plan for every readable file under the user's choices, and the
/// request that confirms all of it.
fn chosen_plan(desk: &Desk, paths: Value, choices: Value) -> (Value, Value) {
    plan_by(&mut |kind, args| ask(desk, kind, args), paths, choices)
}

fn plan_by(
    ask: &mut dyn FnMut(&str, &Value) -> Value,
    paths: Value,
    choices: Value,
) -> (Value, Value) {
    let preview = ask(PREVIEW, &json!({"paths":paths}));
    let files = preview["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["digest"].is_string())
        .map(|f| json!({"index":f["index"],"digest":f["digest"]}))
        .collect::<Vec<_>>();
    let mut args = json!({"paths":paths, "files":files, "choices":choices,
        "expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let result = ask(PLAN, &args);
    check_private(&result);
    assert_eq!(result["kind"], PLAN, "{result}");
    let data = &result["data"];
    // The plain list and the decisions name the same files.
    let undecided: Vec<_> = data["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|decision| decision["index"].clone())
        .collect();
    assert_eq!(data["review"], json!(undecided));
    args["token"] = data["token"].clone();
    args["confirm"] = json!(true);
    args["selected"] = Value::Array(
        data["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["index"].clone())
            .collect(),
    );
    (data.clone(), args)
}

/// Plans, confirms and returns the receipt.
fn import(desk: &Desk, paths: Value, choices: Value) -> Value {
    let (plan, args) = chosen_plan(desk, paths, choices);
    let result = apply_folder(desk, &args);
    assert_eq!(result["kind"], APPLY, "{plan} {result}");
    result["data"].clone()
}

/// The transactions the book counts: number and total amount.
fn counted(desk: &Desk) -> (i64, i64) {
    desk.connection()
        .query_row(
            "SELECT count(*),COALESCE(sum(amount),0) FROM transactions WHERE excluded=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn check_private(result: &Value) {
    let text = result.to_string();
    for private in [
        "private-",
        "sample-note",
        "sample-token",
        "Main Account",
        "source_file",
        "raw_json",
    ] {
        assert!(!text.contains(private), "unexpected private field or value");
    }
}

fn apply_folder(desk: &Desk, args: &Value) -> Value {
    let result = write_once(desk, APPLY, args);
    check_private(&result);
    result
}

/// A request that ends the daemon's session with its write.
fn write_once(desk: &Desk, kind: &str, args: &Value) -> Value {
    let mut daemon = support::Daemon::spawn(desk, &[("KASSIBER_NO_EGRESS", "1")]);
    daemon.request(kind, "apply", Some(&args.to_string()));
    let result = serde_json::from_str(&daemon.terminal("apply")).unwrap();
    daemon.exit_cleanly();
    result
}

#[test]
fn folder_approval_covers_only_selected_sources_and_reopens_without_duplicates() {
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[
            BITSTAMP,
            BLOCKPIT,
            COINTRACKING,
            include_str!("../../../docs/exchanges/samples/binance/history.csv"),
            include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv"),
            BITSTAMP,
            WORDS,
        ],
    );
    let before = desk.tables();
    let (plan, mut args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([1, 2, 3, 4, 5]), "{plan}");
    assert_eq!(plan["review"], json!([]));
    // The exchange's own export comes first, each tax tool adds what is still
    // missing, and the second one has nothing left to add.
    for (row, [imported, in_book]) in
        (plan["items"].as_array().unwrap().iter()).zip([[1, 0], [1, 1], [0, 1], [2, 0], [2, 0]])
    {
        assert_eq!(row["imported"], imported, "{plan}");
        assert_eq!(row["in_book"].as_i64().unwrap_or(0), in_book, "{plan}");
        assert_eq!(row["new_wallet"], imported > 0);
        assert_eq!(row["crypto"], row["index"].as_u64() > Some(3));
    }
    assert_eq!(desk.tables(), before);
    args["selected"] = json!([1, 2, 3, 4]);
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["kind"], APPLY, "{receipt}");
    let data = &receipt["data"];
    assert_eq!(data["imported"], 4);
    assert_ne!(data["journals"]["status"], "failed", "{receipt}");
    let items = data["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[2]["batch_id"], Value::Null, "{receipt}");
    for (at, expected) in [(0, 1), (1, 1), (3, 2)] {
        let row = &items[at];
        assert_eq!(row["index"], at + 1);
        assert_eq!(row["imported"], expected);
        let count: i64 = desk
            .connection()
            .query_row(
                "SELECT count(*) FROM import_batch_transactions WHERE batch_id=?",
                [row["batch_id"].as_str().unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, expected);
    }
    let after = desk.tables();
    assert_eq!(after["wallets"].len(), 3);
    assert_eq!(after["transactions"].len(), 4);
    assert_eq!(after["import_batches"].len(), 3);
    assert_eq!(apply_folder(&desk, &args)["kind"], "error");
    assert_eq!(desk.tables(), after);

    // A fresh review can add the deferred Ledger file without duplicating
    // either of the wallets from the first approval.
    let (next, args) = folder_plan(&desk, &path);
    for row in next["items"].as_array().unwrap() {
        if row["index"] != 5 {
            assert_eq!(row["new_wallet"], false, "{next}");
            assert_eq!(row["imported"], 0, "{next}");
            assert_eq!(row["updated"], 0, "{next}");
        }
    }
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["data"]["imported"], 2, "{receipt}");
    assert_eq!(receipt["data"]["skipped"], 6, "{receipt}");
    let after = desk.tables();
    assert_eq!(after["wallets"].len(), 4);
    assert_eq!(after["transactions"].len(), 6);
    desk.change("UPDATE wallets SET config_json=json_set(config_json,'$.deprecated',1) WHERE kind='ledgerlive'");
    let (plan, _) = folder_plan(&desk, &path);
    assert!(plan["review"].as_array().unwrap().contains(&json!(5)));
}

#[test]
fn folder_conflicts_stay_out_of_bulk_selection_and_stale_or_invalid_requests_do_not_write() {
    let desk = fresh_book();
    let ledger = include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv");
    let path = folder(
        &desk,
        &[
            BITSTAMP,
            &BLOCKPIT.replace(",600,", ",601,"),
            include_str!("../../../docs/exchanges/samples/binance/history.csv"),
            ledger,
        ],
    );
    let before = desk.tables();
    let (plan, args) = folder_plan(&desk, &path);
    // The first export goes in. The second tells the same purchase at another
    // price, so only its other one does.
    assert_eq!(plan["review"], json!([]), "{plan}");
    assert_eq!(plan["items"][1]["imported"], 1, "{plan}");
    assert_eq!(plan["items"][1]["in_book"], 1, "{plan}");
    assert_eq!(args["selected"], json!([1, 2, 3, 4]));
    for (key, value) in [
        ("confirm", json!(false)),
        ("token", json!("tampered")),
        (
            "expected_scope",
            json!({"workspace_id":"w","profile_id":"other"}),
        ),
        ("selected", json!([2, 3])),
        ("selected", json!([3, 3])),
        ("selected", json!([])),
    ] {
        let mut bad = args.clone();
        bad[key] = value;
        let response = apply_folder(&desk, &bad);
        assert_eq!(response["kind"], "error", "{response}");
    }
    fs::write(path.join("4"), ledger.replace("0.023", "0.024")).unwrap();
    assert_eq!(apply_folder(&desk, &args)["kind"], "error");
    assert_eq!(desk.tables(), before);
    fs::write(path.join("4"), ledger).unwrap();
    desk.change("UPDATE profiles SET journal_input_version=journal_input_version+1");
    let changed = desk.tables();
    assert_eq!(apply_folder(&desk, &args)["kind"], "error");
    assert_eq!(desk.tables(), changed);
}

#[test]
fn bitvavo_and_blockpit_compare_the_original_reference_within_the_venue() {
    let desk = fresh_book();
    let native = include_str!("../../../docs/exchanges/samples/bitvavo/transactions.csv");
    let export = format!(
        "{}\n2024-01-02T09:00:00Z,Bitvavo,Trade,EUR,401,BTC,0.01,,,,sample-btc\n",
        BLOCKPIT.lines().next().unwrap()
    );
    let path = folder(&desk, &[native, &export]);
    let shifted = export.replace("09:00", "09:01");
    // The purchase both files name is booked once, whatever the clocks say.
    for told in [export, shifted.clone()] {
        fs::write(path.join("2"), told).unwrap();
        let (plan, _) = folder_plan(&desk, &path);
        assert_eq!(plan["decisions"], json!([]), "{plan}");
        assert_eq!(plan["items"][1]["imported"], 0, "{plan}");
        assert_eq!(plan["items"][1]["skipped"], 1);
        assert_eq!(plan["items"][1]["in_book"], 1);
    }

    // Another exchange's purchase is another one, even with that id.
    fs::write(path.join("2"), shifted.replace("Bitvavo", "Kraken")).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][1]["imported"], 1, "{plan}");
    // An account of an unknown name with the same amount that day is taken
    // for the same one: the file stays out and names the wallet.
    fs::write(path.join("2"), shifted.replace("Bitvavo", "Mine")).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][1]["in_book_wallets"], json!(["Bitvavo"]));
}

#[test]
fn bitvavo_buy_and_swap_with_a_shifted_principal_count_once() {
    let desk = fresh_book();
    let header = BLOCKPIT.lines().next().unwrap();
    let buy =
        format!("{header}\n2024-01-02T09:00:00Z,Bitvavo,Trade,EUR,401,BTC,0.01,,,,sample-btc\n");
    let swap =
        format!("{header}\n2024-01-02T09:01:00Z,Bitvavo,Trade,ETH,0.2,BTC,0.01,,,,sample-btc\n");
    let path = folder(&desk, &[&buy, &swap]);
    // One bitcoin leg under one trade id: the whole swap stays out with it.
    let (plan, mut args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([]), "{plan}");
    assert_eq!(plan["items"][1]["imported"], 0, "{plan}");
    assert_eq!(plan["items"][1]["skipped"], 2);
    args["selected"] = json!([2]);
    assert_eq!(apply_folder(&desk, &args)["kind"], "error");

    // The same reference on the other side of a swap is a different leg.
    fs::write(
        path.join("2"),
        swap.replace("ETH,0.2,BTC,0.01", "BTC,0.01,ETH,0.2"),
    )
    .unwrap();
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([1, 2]), "{plan}");
}

#[test]
fn bitfinex_trade_and_movement_numbers_are_independent() {
    let desk = fresh_book();
    let native = include_str!("../../../docs/exchanges/samples/bitfinex/deposit.csv");
    let export = format!(
        "{}\n2024-01-02T09:00:00Z,Bitfinex,Trade,EUR,2000,BTC,0.05,,,,301\n",
        BLOCKPIT.lines().next().unwrap()
    );
    let path = folder(&desk, &[native, &export]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([1, 2]), "{plan}");

    fs::write(
        path.join("2"),
        export.replace("Trade,EUR,2000", "Deposit,,"),
    )
    .unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][1]["imported"], 0, "{plan}");
    assert_eq!(plan["items"][1]["in_book"], 1, "{plan}");
}

#[test]
fn a_provider_reference_with_another_time_is_the_same_movement() {
    let desk = fresh_book();
    let moved = BITSTAMP.replace("2024-01-02", "2024-01-03");
    let path = folder(&desk, &[BITSTAMP, &moved]);
    // Another buy in the same time slot must not hide the reused ID.
    let another = BITSTAMP.replace("2,Main", "3,Main");
    let multiple = format!("{BITSTAMP}{}\n", another.lines().nth(1).unwrap());
    for first in [BITSTAMP, &multiple] {
        fs::write(path.join("1"), first).unwrap();
        let (plan, _) = folder_plan(&desk, &path);
        assert_eq!(plan["review"], json!([]), "{plan}");
        assert_eq!(plan["items"][1]["imported"], 0, "{plan}");
    }
    // With another amount it is a question: one wallet cannot hold both.
    let more = moved
        .replace("0.02000000", "0.03000000")
        .replace("600.00", "900.00");
    fs::write(path.join("2"), more).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([2]), "{plan}");
    assert_eq!(plan["decisions"][0]["detail"]["reason"], "changed");
}

#[test]
fn folder_import_rolls_back_the_first_run_and_new_wallets_if_the_last_run_fails() {
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[
            BITSTAMP,
            include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv"),
        ],
    );
    let (_, args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([1, 2]));
    // Fail only on the live writer, after a successful simulation. A TEMP
    // trigger keeps the book schema and the planning connection unchanged.
    let before = desk.tables();
    let conn = desk.connection();
    let copy = kassiber_journals::pipeline::memory_snapshot(&conn, || {
        Ok(conn.query_row("SELECT lower(hex(randomblob(32)))", [], |row| row.get(0))?)
    })
    .unwrap();
    conn.execute_batch(
        "CREATE TEMP TRIGGER reject_later_run BEFORE INSERT ON main.import_batches
        WHEN EXISTS (SELECT 1 FROM import_batches)
        BEGIN SELECT RAISE(ABORT,'private-error-marker'); END;",
    )
    .unwrap();
    let mut request = args.clone();
    request.as_object_mut().unwrap().remove("expected_scope");
    let request = kassiber_custody::codec::from_json(&request).unwrap();
    let changes = conn.total_changes();
    let error =
        kassiber_wallets::inbox::batch::execute(&conn, copy, "p", &request, true).unwrap_err();
    assert!(!error.message.contains("private-error-marker"));
    assert!(conn.total_changes() > changes);
    assert!(conn.is_autocommit());
    assert_eq!(desk.tables(), before);
    drop(conn);
    assert_eq!(apply_folder(&desk, &args)["kind"], APPLY);
}

#[test]
fn differences_and_repeated_idless_purchases_require_review() {
    let desk = Desk::new("smart_import_unrecorded");
    let a = desk.base_path().join("a");
    let b = desk.base_path().join("b");
    fs::write(&a, BLOCKPIT).unwrap();
    let repeated = format!("{COINTRACKING}{}\n", COINTRACKING.lines().nth(1).unwrap());
    for (variant, reason) in [
        (COINTRACKING.replace(",200,", ",201,"), "execution_value"),
        (COINTRACKING.replace("0.01,", "0.02,"), "amount"),
        (COINTRACKING.replace("EUR,,,", "EUR,0.00001,BTC,"), "fee"),
        (COINTRACKING.replace("EUR,", "USD,"), "currency"),
        (repeated, "multiple_records"),
    ] {
        fs::write(&b, variant).unwrap();
        let response = ask(&desk, PREVIEW, &json!({"paths":[a,b]}));
        assert!(response["data"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("suggested_source").is_none()));
        assert_eq!(
            response["data"]["files"][0]["overlaps"],
            json!([{"index":2,"matches":0,"conflicts":1,"reasons":[reason]}]),
            "{response}"
        );
        assert_eq!(
            response["data"]["files"][1]["overlaps"],
            json!([{"index":1,"matches":0,"conflicts":1,"reasons":[reason]}]),
            "{response}"
        );
    }
}

fn trade_workbook(csv: &str) -> Vec<u8> {
    let rows = csv
        .lines()
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let rows = rows.iter().map(Vec::as_slice).collect::<Vec<_>>();
    kassiber_test_support::xlsx::workbook(&[("Trades", &rows)])
}

#[test]
fn a_folder_plan_cannot_be_upgraded_to_save_a_sync_path() {
    let desk = fresh_book();
    let root = desk.base_path().join("chosen");
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let file = nested.join("trades.csv");
    fs::write(&file, COINTRACKING).unwrap();
    let (direct, direct_args) = folder_plan(&desk, &file);
    assert_eq!(direct["items"][0]["save_sync_path"], true);
    let before = desk.tables();
    for directory in [&nested, &root] {
        let (plan, mut args) = folder_plan(&desk, directory);
        assert_eq!(args["files"], direct_args["files"]);
        assert_eq!(plan["items"][0]["save_sync_path"], false);
        assert_ne!(plan["token"], direct["token"]);
        args["paths"] = json!([file]);
        assert_eq!(apply_folder(&desk, &args)["kind"], "error");
        assert_eq!(desk.tables(), before);
    }

    // Desktop sends the approved index separately from the original roots.
    let (_, args) = folder_plan(&desk, &root);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
    let (replay, args) = folder_plan(&desk, &file);
    assert_eq!(replay["items"][0]["new_wallet"], false);
    assert_eq!(replay["items"][0]["save_sync_path"], false);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 0);
    let config: String = desk
        .connection()
        .query_row(
            "SELECT config_json FROM wallets WHERE kind='cointracking'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let config: Value = serde_json::from_str(&config).unwrap();
    assert!(config.get("source_file").is_none());
    assert!(config.get("source_format").is_none());
}

#[cfg(unix)]
#[test]
fn a_linked_parent_is_blocked_on_inspection_planning_and_confirmation() {
    let desk = fresh_book();
    let folder = folder(&desk, &[COINTRACKING]);
    let path = folder.join("1");
    let (_, args) = folder_plan(&desk, &path);
    let before = desk.tables();
    let moved = desk.base_path().join("moved");
    fs::rename(&folder, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &folder).unwrap();
    let preview = ask(&desk, PREVIEW, &json!({"paths":[path]}));
    check_private(&preview);
    assert_eq!(preview["data"]["files"][0]["reason"], "unsafe_path");
    let plan = ask(
        &desk,
        PLAN,
        &json!({
            "paths":[path], "files":args["files"], "expected_scope":args["expected_scope"]
        }),
    );
    check_private(&plan);
    assert_eq!(plan["kind"], "error");
    assert_eq!(apply_folder(&desk, &args)["kind"], "error");
    assert_eq!(desk.tables(), before);
}

#[test]
fn a_direct_duplicate_binds_its_own_number_path_and_bytes_in_either_order() {
    for direct_first in [false, true] {
        let desk = fresh_book();
        let copies = folder(&desk, &[COINTRACKING, COINTRACKING]);
        let direct = desk.base_path().join("selected.csv");
        let other = desk.base_path().join("different.csv");
        let bytes = format!("\u{feff}{}", COINTRACKING.replace('\n', "\r\n"));
        fs::write(&direct, &bytes).unwrap();
        fs::write(&other, &bytes).unwrap();
        let (paths, index, root) = if direct_first {
            (json!([direct, copies]), 1usize, 0usize)
        } else {
            (json!([copies, direct]), 3, 1)
        };
        let (plan, args) = selection_plan(&desk, paths);
        assert_eq!(args["selected"], json!([index]), "{plan}");
        assert_eq!(plan["items"][0]["save_sync_path"], true);
        let digest = &plan["files"][index - 1]["digest"];
        assert_eq!(
            *digest,
            ask(&desk, PREVIEW, &json!({"paths":[direct]}))["data"]["files"][0]["digest"]
        );
        for (i, row) in plan["files"].as_array().unwrap().iter().enumerate() {
            assert_eq!(row["index"], i + 1);
            if i + 1 != index {
                assert_eq!(row["duplicate_of"], index);
                assert!(row.get("digest").is_none());
            }
        }
        let before = desk.tables();
        let mut changed = args.clone();
        changed["paths"][root] = json!(other);
        assert_eq!(apply_folder(&desk, &changed)["kind"], "error");
        changed["paths"] = json!([copies]);
        assert_eq!(apply_folder(&desk, &changed)["kind"], "error");
        fs::write(&direct, COINTRACKING).unwrap();
        assert_eq!(apply_folder(&desk, &args)["kind"], "error");
        assert_eq!(desk.tables(), before);
        fs::write(&direct, &bytes).unwrap();
        assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
        let (config, name, hash, size): (String, String, String, i64) = desk.connection().query_row(
            "SELECT w.config_json,b.source_filename,b.file_sha256,b.file_size FROM import_batches b JOIN wallets w ON w.id=b.wallet_id",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&config).unwrap()["source_file"],
            json!(direct)
        );
        assert_eq!(name, "selected.csv");
        assert_eq!(hash, digest.as_str().unwrap());
        assert_eq!(size, bytes.len() as i64);
    }
}

#[test]
fn only_delimited_exports_become_repeat_sync_sources() {
    for (csv, kind) in [(COINTRACKING, "cointracking"), (BLOCKPIT, "blockpit")] {
        let xlsx = trade_workbook(csv);
        for (source, repeatable) in [(csv.as_bytes(), true), (xlsx.as_slice(), false)] {
            let desk = fresh_book();
            let file = desk.base_path().join("trades");
            fs::write(&file, source).unwrap();
            let (plan, args) = folder_plan(&desk, &file);
            assert_eq!(plan["items"][0]["save_sync_path"], repeatable);
            let result = apply_folder(&desk, &args);
            assert_eq!(
                result["data"]["imported"],
                csv.lines().count() - 1,
                "{result}"
            );
            let wallet_config = || {
                let raw: String = desk
                    .connection()
                    .query_row(
                        "SELECT config_json FROM wallets WHERE kind=?1",
                        [kind],
                        |r| r.get(0),
                    )
                    .unwrap();
                serde_json::from_str::<Value>(&raw).unwrap()
            };
            let config = wallet_config();
            if repeatable {
                assert_eq!(config["source_file"], json!(file));
                assert_eq!(config["source_format"], format!("{kind}_csv"));
            } else {
                assert!(config.get("source_file").is_none());
                assert!(config.get("source_format").is_none());
            }
            // Replaying the same bytes elsewhere must preserve the wallet's
            // configured source, even if the new filename suggests CSV.
            let directory = desk.base_path().join("later");
            fs::create_dir(&directory).unwrap();
            let copy = directory.join("renamed.csv");
            fs::write(&copy, source).unwrap();
            let (plan, args) = folder_plan(&desk, if repeatable { &directory } else { &copy });
            assert_eq!(plan["items"][0]["new_wallet"], false, "{plan}");
            assert_eq!(plan["items"][0]["save_sync_path"], false);
            let result = apply_folder(&desk, &args);
            assert_eq!(result["data"]["imported"], 0, "{result}");
            assert_eq!(wallet_config(), config);
            if !repeatable {
                // A purchase that only moved is stored for review.
                fs::write(&copy, trade_workbook(&csv.replace("2023-", "2025-"))).unwrap();
                let (changed, _) = folder_plan(&desk, &copy);
                assert_eq!(changed["review"], json!([]), "{changed}");
                assert_eq!(changed["items"][0]["imported"], 1, "{changed}");
                assert_eq!(changed["items"][0]["held"], 1, "{changed}");
                // Keeping the earlier trade proves this is a second purchase.
                let new = csv.lines().last().unwrap().replace("2023-", "2025-");
                fs::write(&copy, trade_workbook(&format!("{csv}{new}\n"))).unwrap();
                let (grown, args) = folder_plan(&desk, &copy);
                assert_eq!(grown["items"][0]["imported"], 1, "{grown}");
                assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
                assert_eq!(wallet_config(), config);
            }
        }
    }
}

#[test]
fn trade_republic_detects_a_crypto_only_export_without_a_scope_question() {
    let desk = fresh_book();
    let file = desk.base_path().join("transactions.csv");
    fs::write(&file, TRADEREPUBLIC.replace("Bitcoin;BTC", "Ethereum;ETH")).unwrap();
    let preview = ask(
        &desk,
        "ui.wallets.import_preview",
        &json!({
            "source_file": file, "source_format": "traderepublic_csv", "label": "Trade Republic"
        }),
    );
    assert_eq!(preview["data"]["other_assets"]["ETH"], 1, "{preview}");
    assert_eq!(preview["data"]["choice"], true, "{preview}");
    let (plan, args) = folder_plan(&desk, &file);
    assert_eq!(plan["items"][0]["crypto"], true, "{plan}");
    let result = apply_folder(&desk, &args);
    assert_eq!(result["data"]["imported"], 1, "{result}");
    let count: i64 = desk.connection().query_row("SELECT count(*) FROM transactions WHERE asset='ETH' AND amount=200000000 AND pricing_pair='ETH-EUR' AND CAST(fiat_value_exact AS REAL)=101", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 1);
}

#[test]
fn historical_swaps_infer_scope_and_never_invent_prices() {
    let csv = include_str!("../../../docs/exchanges/samples/cointracking/mixed.csv");
    let xlsx = trade_workbook(csv);
    for source in [csv.as_bytes(), xlsx.as_slice()] {
        let desk = fresh_book();
        let file = desk.base_path().join("mixed");
        fs::write(&file, source).unwrap();
        let before = desk.tables();
        let inspection = ask(&desk, PREVIEW, &json!({"paths":[file]}));
        let item = &inspection["data"]["files"][0];
        assert_eq!(item["status"], "ready", "{inspection}");
        assert_eq!(item["reason"], "crypto_history", "{inspection}");
        assert_eq!(item["coverage"]["asset_count"], 4);
        for expected in [6, 0] {
            let (plan, args) = folder_plan(&desk, &file);
            assert_eq!(plan["items"][0]["crypto"], true, "{plan}");
            if expected == 6 {
                assert_eq!(before, desk.tables());
            }
            let result = apply_folder(&desk, &args);
            assert_eq!(result["data"]["imported"], expected, "{result}");
            let conn = desk.connection();
            let stats: (i64, i64, i64, i64) = conn
                .query_row(
                    "SELECT count(*),sum(kind='swap' AND fiat_value_exact IS NULL),
             sum(asset='BNB' AND kind='fee' AND amount=0 AND fee=1000000000),
             sum(asset='BTC' AND amount=5000000000) FROM transactions",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!(stats, (6, 4, 1, 1));
        }
    }
}

#[test]
fn cli_plan_requires_explicit_confirmation_and_the_same_selection() {
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[
            BITSTAMP,
            BLOCKPIT,
            COINTRACKING,
            include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv"),
        ],
    );
    let command = |name: &str, extra: &[&str]| {
        desk.command(&["wallets", name, "--path", path.to_str().unwrap()])
            .args(extra)
            .env("KASSIBER_NO_EGRESS", "1")
            .output()
            .unwrap()
    };
    let before = desk.tables();
    let output = command("inbox-plan", &[]);
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    check_private(&result);
    let planned = &result["data"];
    assert_eq!(planned["review"], json!([]));
    let labels: Vec<_> = (planned["items"].as_array().unwrap().iter())
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Bitstamp", "Blockpit", "Blockpit", "Ledger Live"]);
    assert!(planned["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["save_sync_path"] == false));
    let token = planned["token"].as_str().unwrap();
    let chosen = [
        "--token", token, "--select", "1", "--select", "2", "--select", "3", "--select", "4",
    ];
    assert!(!command("inbox-apply", &chosen).status.success());
    assert_eq!(before, desk.tables());
    let mut args = chosen.to_vec();
    args.push("--confirm");
    let output = command("inbox-apply", &args);
    assert!(output.status.success(), "{output:?}");
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    check_private(&receipt);
    assert_eq!(receipt["data"]["imported"], 4);
    let totals: (i64, i64, i64) = desk
        .connection()
        .query_row(
            "SELECT count(*),sum(amount),sum(CAST(fiat_value_exact AS INTEGER))
         FROM transactions WHERE wallet_id IN (SELECT id FROM wallets WHERE kind<>'ledgerlive')
         AND asset='BTC' AND direction='inbound' AND fiat_currency='EUR' AND fee=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(totals, (2, 3_000_000_000, 800));
    let after = desk.tables();
    assert!(!command("inbox-apply", &args).status.success());
    assert_eq!(desk.tables(), after);
}

#[test]
fn existing_wallet_needs_matching_provider_ids_and_consistent_movements() {
    let desk = fresh_book();
    let path = folder(&desk, &[BITSTAMP]);
    let (_, args) = folder_plan(&desk, &path);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
    let inspect = |body: &str| {
        fs::write(path.join("1"), body).unwrap();
        folder_plan(&desk, &path).0
    };
    let other = BITSTAMP
        .replace("2,Main", "3,Main")
        .replace("2024-01-02", "2024-02-02");
    let repriced = BITSTAMP
        .replace("600.00", "800.00")
        .replace("30000.00", "40000.00");
    // No shared record: the only Bitstamp wallet is proposed, not assumed.
    let plan = inspect(&other);
    assert_eq!(plan["items"][0]["destination"], "suggested", "{plan}");
    assert_eq!(plan["items"][0]["label"], "Bitstamp");
    // Another price for a trade the book has: the book keeps its own.
    let plan = inspect(&repriced);
    assert_eq!(plan["review"], json!([]), "{plan}");
    assert_eq!(plan["items"][0]["imported"], 0, "{plan}");
    let more = format!("{BITSTAMP}{}\n", other.lines().nth(1).unwrap());
    let plan = inspect(&more);
    assert_eq!(plan["items"][0]["new_wallet"], false, "{plan}");
    assert_eq!(plan["items"][0]["destination"], "matched");
    assert_eq!(plan["items"][0]["imported"], 1);
    assert_eq!(plan["items"][0]["label"], "Bitstamp");
    assert_eq!(desk.tables()["transactions"].len(), 1);
    // A BTC-only export does not narrow an existing destination's scope.
    desk.change("UPDATE wallets SET config_json=json_set(config_json,'$.asset_scope','crypto')");
    assert_eq!(inspect(&more)["items"][0]["crypto"], true);
}

#[test]
fn newer_exports_reuse_the_importing_wallet_after_a_rename_and_reordering() {
    for (before, extra, old_count) in [
        (COINTRACKING, "Trade,0.02,BTC,410,EUR,,,Cash,,,2023-02-02T10:00:00Z,", 1),
        (BLOCKPIT, "2024-01-03T10:00:00Z,Bitstamp,Trade,EUR,620,BTC,0.02,,,,3", 2),
        (include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv"), "2024-01-05T02:00:00Z,BTC,IN,0.023,0,sample-added", 2),
        (include_str!("../../../docs/exchanges/samples/binance/history.csv"), "100,2025-01-09 10:00:00,Spot,Deposit,BTC,0.03,", 2),
        (BITSTAMP, "3,Main Account,Market,Buy,2024-01-04T10:00:00Z,0.02000000,BTC,600.00,EUR,30000.00,EUR,0.00,EUR,9002", 1),
        (include_str!("../../../docs/exchanges/samples/bitvavo/transactions.csv"), "Europe/Amsterdam,2024-07-12,02:00:00,buy,BTC,0.01,EUR,40000,EUR,-401.00,EUR,1.00,Completed,sample-added", 2),
        (include_str!("../../../docs/exchanges/samples/bitfinex/deposit.csv"), "302,2024-12-31 23:50:00,2025-01-01 00:00:00,BTC,COMPLETED,0.05,0,bc1qsyntheticdestination,BB00000000000000000000000000000000000000000000000000000000000002,", 1),
        (include_str!("../../../docs/exchanges/samples/bitcoinde/transactions.csv"), "2024-02-02 10:00:00;Kauf;BTC;TRADE2;;40000.00;BTC / EUR;0.01000000;400.00;EUR;0.00990000;398.00;EUR;0.00990000;0.01980000", 1),
    ] {
        let desk = fresh_book();
        let path = folder(&desk, &[before]);
        let (_, args) = folder_plan(&desk, &path);
        let receipt = apply_folder(&desk, &args);
        assert_eq!(receipt["data"]["imported"], old_count, "{receipt}");
        let (header, rows) = before.split_once('\n').unwrap();
        fs::rename(path.join("1"), path.join("more")).unwrap();
        fs::write(path.join("more"), format!("{header}\n{extra}\n{rows}")).unwrap();

        let (plan, args) = folder_plan(&desk, &path);
        let item = &plan["items"][0];
        assert_eq!(item["new_wallet"], false, "{header}: {plan}");
        assert_eq!(item["imported"], 1, "{plan}");
        assert_eq!(item["updated"], 0, "{header}: {plan}");
        assert_eq!(item["skipped"], old_count, "{header}: {plan}");
        let result = apply_folder(&desk, &args);
        assert_eq!(result["data"]["imported"], 1, "{header}: {result}");
        assert_eq!(desk.tables()["wallets"].len(), 1);
        assert_eq!(desk.tables()["transactions"].len(), old_count as usize + 1);
    }
}

fn stamp_history(ids: &[usize]) -> String {
    let (header, row) = BITSTAMP.split_once('\n').unwrap();
    let mut out = format!("{header}\n");
    for id in ids {
        out.push_str(
            &row.replace("2,Main", &format!("{id},Main"))
                .replace("01-02T", &format!("01-{id:02}T"))
                .replace("9001", &format!("91{id}")),
        );
    }
    out
}

#[test]
fn two_partial_versions_in_one_selection_offer_a_single_wallet_and_count_the_intersection_once() {
    for order in [
        [&[1, 2, 3][..], &[4, 3, 2][..]],
        [&[4, 3, 2][..], &[1, 2, 3][..]],
    ] {
        let desk = fresh_book();
        let path = folder(&desk, &[&stamp_history(order[0]), &stamp_history(order[1])]);
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["review"], json!([]), "{plan}");
        assert_eq!(args["selected"], json!([1, 2]), "{plan}");
        assert_eq!(plan["items"][0]["imported"], 3);
        assert_eq!(plan["items"][1]["imported"], 1);
        assert_eq!(plan["items"][0]["label"], plan["items"][1]["label"]);
        assert_eq!(plan["items"][0]["export_group"], json!([1, 2]));
        let before = desk.tables();
        let mut partial = args.clone();
        partial["selected"] = json!([2]);
        assert_eq!(apply_folder(&desk, &partial)["kind"], "error");
        assert_eq!(desk.tables(), before);
        let receipt = apply_folder(&desk, &args);
        assert_eq!(receipt["data"]["imported"], 4, "{receipt}");
        assert_eq!(receipt["data"]["skipped"], 2, "{receipt}");
        let after = desk.tables();
        assert_eq!(after["import_batches"].len(), 2);
        assert_eq!(after["wallets"].len(), 1);
        assert_eq!(after["transactions"].len(), 4);
        let (again, args) = folder_plan(&desk, &path);
        assert_eq!(again["review"], json!([]), "{again}");
        let repeated = apply_folder(&desk, &args);
        assert_eq!(repeated["data"]["imported"], 0);
        assert_eq!(repeated["data"]["updated"], 0);
        assert_eq!(repeated["data"]["skipped"], 6);
        assert_eq!(desk.tables()["transactions"], after["transactions"]);
    }
}

#[test]
fn complementary_exports_cannot_cover_a_different_account() {
    let desk = fresh_book();
    let bridge = stamp_history(&[2, 3]).replace("Main Account", "private-second");
    let path = folder(
        &desk,
        &[&stamp_history(&[1, 2]), &bridge, &stamp_history(&[3, 4])],
    );
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([2]), "{plan}");
    assert_eq!(args["selected"], json!([1, 3]));
}

#[test]
fn an_ambiguous_or_moved_tax_tool_purchase_is_held() {
    let (header, row) = COINTRACKING.split_once('\n').unwrap();
    let a = format!("{header}\n{row}{}", row.replace("02-01T", "01-01T"));
    let b = format!("{header}\n{row}{row}{}", row.replace("02-01T", "03-01T"));
    let desk = fresh_book();
    let path = folder(&desk, &[&a, &b]);
    let receipt = import(&desk, json!([path]), json!([]));
    // The purchase that left one date and appeared on another may be one
    // purchase, and two equal ones at one instant are ambiguous. Both are
    // stored for review and count nothing yet.
    assert_eq!(receipt["items"][1]["imported"], 2, "{receipt}");
    assert_eq!(receipt["items"][1]["held"], 2, "{receipt}");
    assert_eq!(counted(&desk).0, 2);
}

#[test]
fn returning_idless_windows_keep_repeated_movements_and_skip_only_the_shared_occurrences() {
    let header = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash";
    let row = "2023-02-01T10:00:00Z,BTC,IN,0.01,0,\n";
    let older = row.replace("02-01T", "01-01T");
    let later = row.replace("02-01T", "03-01T");
    let a = format!("{header}\n{row}{older}");
    let b = format!("{header}\n{later}{row}{row}");
    for files in [[&a[..], &b[..]], [&b[..], &a[..]]] {
        let desk = fresh_book();
        let path = folder(&desk, &files);
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["review"], json!([]), "{plan}");
        let result = apply_folder(&desk, &args);
        assert_eq!(result["data"]["imported"], 4, "{result}");
        assert_eq!(desk.tables()["wallets"].len(), 1);
        let n: i64 = desk.connection().query_row(
            "SELECT count(*) FROM transactions WHERE occurred_at LIKE '2023-02-01%' AND excluded=0",
            [],|r|r.get(0)).unwrap();
        assert_eq!(n, 2);
        // Later a single rolling export drops the oldest purchase.
        fs::write(
            path.join("1"),
            format!(
                "{header}\n{later}{row}{row}{}",
                row.replace("02-01T", "04-01T")
            )
            .replace("0.01,", "0.010000,"),
        )
        .unwrap();
        fs::rename(path.join("2"), desk.base_path().join("archive")).unwrap();
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["items"][0]["new_wallet"], false, "{plan}");
        assert_eq!(plan["items"][0]["updated"], 0, "{plan}");
        assert_eq!(plan["items"][0]["skipped"], 3, "{plan}");
        let applied = apply_folder(&desk, &args);
        assert_eq!(applied["data"]["imported"], 1);
        assert_eq!(applied["data"]["updated"], 0);
        assert_eq!(applied["data"]["skipped"], 3);
        assert_eq!(desk.tables()["transactions"].len(), 5);
    }
}

#[test]
fn alternate_spellings_names_and_prices_of_a_purchase_count_once() {
    for original in [COINTRACKING, BLOCKPIT] {
        let desk = fresh_book();
        let (_, row) = COINTRACKING.split_once('\n').unwrap();
        let second = if original == COINTRACKING {
            row.replace("02-01T", "02-02T")
        } else {
            String::new()
        };
        let first = format!("{original}{second}");
        let path = folder(&desk, &[&first]);
        let (_, args) = folder_plan(&desk, &path);
        assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 2);
        let padded = first
            .replace("0.01,", "0.01000,")
            .replace("0.02,", "0.020,")
            .replace(",200,", ",200.00,")
            .replace(",600,", ",600.0,");
        fs::write(path.join("1"), &padded).unwrap();

        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["items"][0]["imported"], 0, "{plan}");
        assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 0);
        let before = counted(&desk);
        for change in [
            first.replacen(",Cash,", ",Elsewhere,", 1),
            first.replacen(",200,", ",510,", 1),
        ] {
            fs::write(path.join("1"), &change).unwrap();
            let receipt = import(&desk, json!([path]), json!([]));
            assert_eq!(receipt["imported"], 0, "{receipt}");
            assert_eq!(counted(&desk), before);
        }
    }
}

#[test]
fn a_new_period_with_the_same_binance_user_prefers_the_identified_wallet() {
    let desk = fresh_book();
    let original = include_str!("../../../docs/exchanges/samples/binance/history.csv");
    let path = folder(&desk, &[original]);
    let first = import(&desk, json!([path]), json!([]));
    let known = &first["items"][0]["wallet_id"];
    assert!(known.is_string());
    add_wallet(&desk, "empty", "New account", "binance");
    fs::write(path.join("1"), original.replace("2025-", "2026-")).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(&plan["items"][0]["wallet_id"], known, "{plan}");
    assert_eq!(plan["decisions"], json!([]));
}

#[test]
fn the_same_movement_in_another_binance_account_is_not_an_export_version() {
    let desk = fresh_book();
    let original = include_str!("../../../docs/exchanges/samples/binance/history.csv");
    let second = format!(
        "{}200,2025-01-09 10:00:00,Spot,Deposit,BTC,0.03,\n",
        original.replace("100,2025-", "200,2025-")
    );
    let path = folder(&desk, &[original, &second]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([2]), "{plan}");
    assert_eq!(args["selected"], json!([1]));
    fs::rename(path.join("2"), desk.base_path().join("second")).unwrap();
    let (_, args) = folder_plan(&desk, &path);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 2);
    fs::write(path.join("1"), &second).unwrap();
    assert_eq!(folder_plan(&desk, &path).0["review"], json!([1]));
}

#[test]
fn a_later_version_keeps_the_stored_price_and_every_exclusion() {
    let desk = fresh_book();
    let original = stamp_history(&[1, 2, 3]);
    let changed = stamp_history(&[2, 3, 4]).replacen("0.00,EUR,912", "1.00,EUR,912", 1);
    let path = folder(&desk, &[&original, &changed]);
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 4, "{receipt}");
    assert_eq!(counted(&desk).0, 4);
    // What the user excluded stays out by itself, and only it.
    desk.change("UPDATE transactions SET excluded=1");
    fs::write(path.join("1"), stamp_history(&[3, 4, 5])).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(counted(&desk).0, 1);
}

#[test]
fn a_chain_hash_alone_cannot_identify_a_receipt_across_wallets() {
    for (time, choices) in [
        ("10:00:00", json!([])),
        ("11:00:00", json!([])),
        ("10:00:00", json!([{"index":1,"wallet":"new"}])),
        ("11:00:00", json!([{"index":1,"wallet":"new"}])),
    ] {
        let desk = fresh_book();
        let hash = "ab".repeat(32);
        add_wallet(&desk, "sync", "Synced", "descriptor");
        received(&desk, &hash, "sync", "2025-01-02T10:00:00Z", 10_000_000_000);
        let csv = format!("Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name\n2025-01-02T{time}Z,BTC,IN,0.10,0,{hash},Second\n");
        let path = folder(&desk, &[&csv]);
        let receipt = import(&desk, json!([path]), choices);
        assert_ne!(receipt["items"][0]["wallet_id"], "sync", "{receipt}");
        assert_eq!(receipt["items"][0]["held"], 1, "{receipt}");
        assert_eq!(counted(&desk), (1, 10_000_000_000));
        let held = waiting(&desk);
        assert_eq!(held.len(), 1);
        let answer = ask(
            &desk,
            "ui.transactions.metadata.update",
            &json!({"transaction":held[0],"excluded":false,"keep_other":true}),
        );
        assert_eq!(counted(&desk), (2, 20_000_000_000), "{answer}");
    }
}

#[test]
fn shared_chain_hash_does_not_merge_different_ledger_accounts_across_wallets() {
    let desk = fresh_book();
    let a = format!("Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name\n2025-01-02T10:00:00Z,BTC,IN,0.10,0,{},Main Account\n","a".repeat(64));
    one_by_one(&desk, &[&a]);
    let other = folder(&desk, &[&a.replace("Main Account", "Second Account")]);
    let receipt = import(&desk, json!([other]), json!([{"index":1,"wallet":"new"}]));
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(counted(&desk), (2, 20_000_000_000));
    assert_eq!(desk.tables()["wallets"].len(), 2);
}

#[test]
fn a_held_ledger_amount_compares_with_the_right_planned_account() {
    let head = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name\n";
    let row = format!("2025-01-02T10:00:00Z,BTC,IN,0.10,0,{}", "a".repeat(64));
    let changed = row.replace("01-02", "01-03").replace("0.10", "0.15");
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[
            &format!("{head}{row},A\n"),
            &format!("{head}{row},B\n"),
            &format!("{head}{changed},B\n"),
        ],
    );
    let receipt = import(
        &desk,
        json!([path]),
        json!([
            {"index":1,"wallet":"new"}, {"index":2,"wallet":"new"}, {"index":3,"wallet":"new"}
        ]),
    );
    let items = &receipt["items"];
    let held = &items[2]["held_rows"][0];
    assert_eq!(held["reason"], "other_amount", "{receipt}");
    assert_ne!(items[0]["label"], items[1]["label"]);
    assert_eq!(held["other"]["label"], items[1]["label"], "{receipt}");
    assert_eq!(counted(&desk), (2, 20_000_000_000));
    // Another amount is a comparison, not a confirmed repeat.
    include(&desk, &waiting(&desk), true);
    assert_eq!(counted(&desk), (3, 35_000_000_000));
}

#[test]
fn skipped_ledger_receipts_cannot_claim_a_second_occurrence() {
    let desk = fresh_book();
    let first = one_by_one(&desk, &[LEDGER_IN]);
    let wallet = &first["items"][0]["wallet_id"];
    let row = LEDGER_IN.lines().nth(1).unwrap();
    let a = format!("{LEDGER_IN}{}\n", row.replace("01-02", "01-03"));
    let b = format!("{LEDGER_IN}{row}\n{}\n", row.replace("01-02", "01-04"));
    let path = folder(&desk, &[&a, &b]);
    let receipt = import(
        &desk,
        json!([path]),
        json!([{"index":1,"wallet":wallet},{"index":2,"wallet":"new"}]),
    );
    assert_eq!(receipt["imported"], 3, "{receipt}");
    assert_eq!(waiting(&desk).len(), 1, "{receipt}");
    assert_eq!(counted(&desk).0, 3);
}

#[test]
fn ledger_live_smart_import_preserves_equal_outputs_to_two_accounts() {
    let head = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash,Account Name";
    let a = format!(
        "2025-01-02T10:00:00Z,BTC,IN,0.10,0,{},Main Account\n",
        "a".repeat(64)
    );
    let b = a.replace("Main Account", "Second Account");
    for initial in [false, true] {
        let desk = fresh_book();
        let path = folder(&desk, &[&format!("{head}\n{a}")]);
        if initial {
            let (_, args) = folder_plan(&desk, &path);
            assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
        }
        for (export, added) in [
            (format!("{b}{a}"), if initial { 1 } else { 2 }),
            (format!("{a}{b}"), 0),
            (b.clone(), 0),
        ] {
            fs::write(path.join("1"), format!("{head}\n{export}")).unwrap();
            let (plan, args) = folder_plan(&desk, &path);
            assert_eq!(plan["review"], json!([]), "{plan}");
            assert_eq!(plan["items"][0]["imported"], added, "{plan}");
            assert_eq!(apply_folder(&desk, &args)["data"]["imported"], added);
            assert_eq!(desk.tables()["wallets"].len(), 1);
            assert_eq!(desk.tables()["transactions"].len(), 2);
        }
    }
}

const BITPANDA: &str = include_str!("../../../docs/exchanges/samples/bitpanda/transactions.csv");
const RELAI: &str = include_str!("../../../docs/exchanges/samples/relai/orders.csv");
const TRADEREPUBLIC: &str =
    include_str!("../../../docs/exchanges/samples/traderepublic/transactions.csv");
const RIVER: &str = include_str!("../../../docs/exchanges/samples/river/transactions.csv");
const STRIKE: &str = include_str!("../../../docs/exchanges/samples/strike/transactions.csv");
const TWENTYONE: &str = include_str!("../../../docs/exchanges/samples/21bitcoin/tax-report.csv");
const PHOENIX: &str = include_str!("../../../docs/exchanges/samples/phoenix/payments.csv");
const POCKET: &str = include_str!("../../../docs/exchanges/samples/pocketbitcoin/orders.csv");
const COINFINITY: &str = include_str!("../../../docs/exchanges/samples/coinfinity/orders.csv");
const DIVIDEND: &str = include_str!("../../../docs/exchanges/samples/binance/dividends.csv");
const COINOS: &str =
    include_str!("../../../docs/exchanges/samples/coinosv3/coinos-history-2026-01-15.csv");
const BISQ_TRADES: &str = include_str!("../../../docs/exchanges/samples/bisq/tradeHistory.csv");
const BISQ_CHAIN: &str = include_str!("../../../docs/exchanges/samples/bisq/transactions.csv");

const BULL_ORDERS: &str = include_str!("../../../docs/exchanges/samples/bullbitcoin/orders.csv");

const BULL_WALLET: &str = include_str!("../../../docs/exchanges/samples/bullbitcoin/wallet.csv");

const BTCPAY: &str = include_str!("../../../docs/exchanges/samples/btcpay/transactions.csv");

fn wasabi(txid: &str) -> String {
    json!([{"tx":txid,"datetime":"2024-05-01T10:00:00+00:00","amount":200000,"height":1,"label":"sample-note"}])
        .to_string()
}

#[test]
fn every_recognized_export_joins_the_plan_and_a_second_run_adds_nothing() {
    let txid = "ab".repeat(32);
    let reasons = |list: &[(&str, i64)]| -> Value {
        list.iter()
            .map(|(reason, count)| json!({"reason": reason, "count": count}))
            .collect()
    };
    let fiat = [("fiat_only", 1)];
    let cancelled = [("cancelled", 1)];
    // Format, export, wallet label and kind, rows stored, of these held for
    // review, rows left out.
    type Case<'a> = (
        &'a str,
        String,
        &'a str,
        &'a str,
        i64,
        i64,
        &'a [(&'a str, i64)],
    );
    let cases: Vec<Case> = vec![
        ("strike_csv", STRIKE.into(), "Strike", "strike", 1, 0, &fiat),
        ("river_csv", RIVER.into(), "River", "river", 1, 0, &fiat),
        (
            "bitpanda_csv",
            BITPANDA.into(),
            "Bitpanda",
            "bitpanda",
            3,
            0,
            &fiat,
        ),
        (
            "21bitcoin_csv",
            TWENTYONE.into(),
            "21bitcoin",
            "21bitcoin",
            1,
            0,
            &fiat,
        ),
        (
            "phoenix_csv",
            PHOENIX.into(),
            "Phoenix",
            "phoenix",
            1,
            0,
            &[],
        ),
        ("btcpay_csv", BTCPAY.into(), "BTCPay", "custom", 1, 0, &[]),
        (
            "wasabi_bundle",
            wasabi(&txid),
            "Wasabi",
            "wasabi",
            1,
            0,
            &[],
        ),
        (
            "bullbitcoin_wallet_csv",
            BULL_WALLET.into(),
            "Bull Bitcoin wallet",
            "bullbitcoin",
            1,
            0,
            &cancelled,
        ),
        // An exchange's order proves a price, not a holding: held for review.
        (
            "bullbitcoin_csv",
            BULL_ORDERS.into(),
            "Bull Bitcoin",
            "bullbitcoin",
            1,
            1,
            &cancelled,
        ),
        ("relai_csv", RELAI.into(), "Relai", "relai", 1, 1, &[]),
        (
            "traderepublic_csv",
            TRADEREPUBLIC.into(),
            "Trade Republic",
            "traderepublic",
            1,
            0,
            &[("other", 1)],
        ),
        (
            "pocketbitcoin_csv",
            POCKET.into(),
            "Pocket Bitcoin",
            "pocketbitcoin",
            1,
            1,
            &[],
        ),
        (
            "coinfinity_csv",
            COINFINITY.into(),
            "Coinfinity",
            "coinfinity",
            1,
            1,
            &[],
        ),
        (
            "binance_supplemental_csv",
            DIVIDEND.into(),
            "Binance",
            "binance",
            1,
            1,
            &[],
        ),
    ];
    std::thread::scope(|scope| {
        for (format, export, label, kind, stored, held, left_out) in cases {
            let left_out = reasons(left_out);
            scope.spawn(move || {
                let desk = fresh_book();
                let path = folder(&desk, &[&export]);
                let (plan, args) = folder_plan(&desk, &path);
                assert_eq!(plan["decisions"], json!([]), "{format} {plan}");
                let item = &plan["items"][0];
                assert_eq!(item["format"], format, "{plan}");
                assert_eq!(item["label"], label, "{plan}");
                assert_eq!(item["destination"], "new");
                assert_eq!(item["wallet_id"], Value::Null);
                assert_eq!(item["imported"], stored, "{plan}");
                assert_eq!(item["held"].as_i64().unwrap_or(0), held, "{plan}");
                assert_eq!(item["left_out"], left_out, "{plan}");
                let receipt = apply_folder(&desk, &args);
                assert_eq!(receipt["data"]["imported"], stored, "{format} {receipt}");
                assert_eq!(counted(&desk).0, stored - held, "{format}");
                let stored_kind: String = desk
                    .connection()
                    .query_row("SELECT kind FROM wallets", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(stored_kind, kind);
                let before = desk.tables()["transactions"].len();
                let again = import(&desk, json!([path]), json!([]));
                assert_eq!(again["imported"], 0, "{format} {again}");
                assert_eq!(again["items"][0]["new_wallet"], false, "{format} {again}");
                assert_eq!(desk.tables()["transactions"].len(), before);
                assert_eq!(desk.tables()["wallets"].len(), 1);
            });
        }
    });
}

#[test]
fn bitpanda_reimport_fills_missing_market_values_without_replacing_manual_prices() {
    let desk = fresh_book();
    let header = BITPANDA
        .lines()
        .find(|line| line.starts_with("Transaction ID;"))
        .unwrap();
    let file = desk.base_path().join("bitpanda.csv");
    fs::write(&file, format!("{header}\n\
        A1;2022-01-28T10:31:00+01:00;transfer;incoming;329.69;EUR;329.691978;ADA;1.00;EUR;Cryptocurrency;7;-;-;-;-;-;-\n\
        A2;2022-02-01T10:31:00+01:00;deposit;incoming;90.00;EUR;100;USDC;0.90;EUR;Cryptocurrency;8;-;-;-;-;-;-\n"
    )).unwrap();
    let (_, args) = folder_plan(&desk, &file);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 2);
    // An older import left one price empty and the user supplied the other.
    desk.change("UPDATE transactions SET fiat_value=NULL, fiat_value_exact=NULL, fiat_rate=NULL,
        fiat_rate_exact=NULL, fiat_price_source=NULL, pricing_source_kind=NULL, pricing_provider=NULL,
        pricing_quality=NULL, pricing_timestamp=NULL, pricing_external_ref=NULL, pricing_method=NULL,
        pricing_pair=NULL WHERE asset='ADA';
        UPDATE transactions SET pricing_source_kind='manual_override', fiat_price_source='manual',
        fiat_rate=0.91, fiat_rate_exact='0.91', fiat_value=91, fiat_value_exact='91' WHERE asset='USDC';");
    let (plan, args) = folder_plan(&desk, &file);
    assert_eq!(plan["items"][0]["new_wallet"], false, "{plan}");
    let result = apply_folder(&desk, &args);
    assert_eq!(result["data"]["imported"], 0, "{result}");
    assert_eq!(counted(&desk).0, 2);
    let correct: i64 = desk
        .connection()
        .query_row(
            "SELECT count(*) FROM transactions WHERE
          (asset='ADA' AND kind='unclassified_movement' AND pricing_source_kind='fmv_provider'
           AND pricing_method='bitpanda_csv_market' AND fiat_value_exact='329.69197800')
          OR (asset='USDC' AND pricing_source_kind='manual_override' AND fiat_rate_exact='0.91')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(correct, 2);
}

#[test]
fn coinos_history_and_its_held_coin_import_without_the_savings_rows() {
    let desk = fresh_book();
    let path = folder(&desk, &[COINOS]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"], json!([]), "{plan}");
    let item = &plan["items"][0];
    let left: i64 = item["left_out"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["count"].as_i64().unwrap())
        .sum();
    let rows = COINOS.lines().count() as i64 - 1;
    assert_eq!(item["imported"].as_i64().unwrap() + left, rows, "{plan}");
    let held = item["held"].as_i64().unwrap();
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["data"]["imported"], item["imported"], "{receipt}");
    assert_eq!(counted(&desk).0, item["imported"].as_i64().unwrap() - held);
}

#[test]
fn bisq_defaults_to_the_local_clock_and_only_asks_on_conflict() {
    let mut desk = fresh_book();
    // The on-chain side of the first trade, from the wallet's own export.
    let (deposit, payout) = ("a1".repeat(32), "b1".repeat(32));
    let chain = format!("Amount,Comment,Currency,Labels,Timestamp,TransactionId\n-0.00605,,BTC,,2024-03-15T13:45:00Z,{deposit}\n0.031,,BTC,,2024-03-16T09:05:00Z,{payout}\n");
    let path = folder(&desk, &[BISQ_TRADES]);
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"][0]["need"], "review", "{plan}");
    assert_eq!(plan["decisions"][0]["detail"]["reason"], "companion");
    fs::write(path.join("2"), BISQ_CHAIN).unwrap();
    desk.env.insert("TZ".into(), "Nowhere/Known".into());
    let (unknown, _) = folder_plan(&desk, &path);
    assert_eq!(unknown["decisions"][0]["need"], "timezone");
    desk.env.insert("TZ".into(), "Europe/Vienna".into());
    let (plan, automatic) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([]), "{plan}");
    for index in 0..2 {
        assert_eq!(plan["items"][index]["timezone"], "Europe/Vienna");
    }
    // Changing the system clock between planning and applying cannot
    // silently change the approved instants.
    desk.env.insert("TZ".into(), "Europe/London".into());
    assert_eq!(
        apply_folder(&desk, &automatic)["error"]["details"]["cause"],
        "plan_changed"
    );
    let (conflict, _) = chosen_plan(
        &desk,
        json!([path]),
        json!([
            {"index":1,"timezone":"Europe/Vienna"}, {"index":2,"timezone":"UTC"}
        ]),
    );
    assert_eq!(conflict["review"], json!([1, 2]));
    assert_eq!(conflict["decisions"][0]["need"], "timezone");
    let zone = |name: &str| json!([{"index":1,"timezone":name}]);
    let (plan, _) = chosen_plan(&desk, json!([path]), zone("Nowhere/Known"));
    assert_eq!(plan["decisions"][0]["need"], "timezone", "{plan}");
    let (plan, args) = chosen_plan(&desk, json!([path]), zone("Europe/Vienna"));
    assert_eq!(args["selected"], json!([1, 2]), "{plan}");
    assert_eq!(plan["items"][0]["timezone"], "Europe/Vienna");
    assert_eq!(plan["items"][0]["export_group"], json!([1, 2]));
    assert_eq!(plan["items"][0]["imported"], 0);
    assert_eq!(plan["items"][0]["held"], 3);
    assert_eq!(
        plan["items"][0]["left_out"],
        json!([{"reason":"cancelled","count":1}])
    );
    drop(args);
    fs::write(path.join("3"), chain).unwrap();
    desk.env.insert("TZ".into(), "Europe/Vienna".into());
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["export_group"], json!([1, 2, 3]), "{plan}");
    assert_eq!(plan["items"][0]["imported"], 3, "{plan}");
    assert_eq!(plan["items"][1]["imported"], 0);
    let mut half = args.clone();
    half["selected"] = json!([1]);
    assert_eq!(
        apply_folder(&desk, &half)["error"]["details"]["cause"],
        "linked_files"
    );
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["data"]["imported"], 5, "{receipt}");
    let balance: i64 = desk
        .connection()
        .query_row(
            "SELECT sum(CASE direction WHEN 'inbound' THEN amount ELSE -amount END) FROM transactions
             WHERE external_id LIKE 'bisq:%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // An escrow returns everything it took.
    assert_eq!(balance, 0);
    assert_eq!(receipt["data"]["items"][0]["timezone"], "Europe/Vienna");
    desk.env.insert("TZ".into(), "Europe/London".into());
    // The book knows that trade's moment now, so the zone is no question any
    // more, unless the export shows it at another one.
    let before = desk.tables();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 0, "{receipt}");
    assert_eq!(desk.tables()["transactions"], before["transactions"]);
    fs::write(
        path.join("1"),
        BISQ_TRADES.replace("2:30:45 PM", "1:30:45 PM"),
    )
    .unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"][0]["need"], "timezone", "{plan}");
}

#[test]
fn an_order_prices_the_transaction_the_book_has_instead_of_adding_one() {
    let desk = fresh_book();
    let path = folder(&desk, &[BTCPAY]);
    import(&desk, json!([path]), json!([]));
    fs::write(path.join("1"), BULL_ORDERS).unwrap();
    let (plan, args) = folder_plan(&desk, &path);
    let item = &plan["items"][0];
    assert_eq!(item["wallet_id"], Value::Null, "{plan}");
    assert_eq!(item["new_wallet"], false);
    assert_eq!(
        (&item["imported"], &item["updated"]),
        (&json!(0), &json!(1))
    );
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["kind"], APPLY, "{receipt}");
    assert_eq!(counted(&desk), (1, 200_000_000));
    assert_eq!(desk.tables()["wallets"].len(), 1);
    let price: String = desk
        .connection()
        .query_row("SELECT fiat_value_exact FROM transactions", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(price, "100");
}

fn wallet_ids(plan: &Value) -> BTreeMap<String, Value> {
    plan["wallets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["label"].as_str().unwrap().to_owned(), w["id"].clone()))
        .collect()
}

#[test]
fn the_only_wallet_of_a_provider_is_suggested_and_the_user_can_choose_another() {
    let desk = fresh_book();
    let path = folder(&desk, &[&stamp_history(&[1])]);
    import(&desk, json!([path]), json!([]));
    fs::write(path.join("1"), stamp_history(&[2])).unwrap();
    let paths = json!([path]);
    let (plan, _) = folder_plan(&desk, &path);
    let first = wallet_ids(&plan)["Bitstamp"].clone();
    assert_eq!(plan["wallets"][0]["format_match"], true, "{plan}");
    assert_eq!(plan["items"][0]["destination"], "suggested");
    assert_eq!(plan["items"][0]["wallet_id"], first);
    assert_eq!(plan["items"][0]["new_wallet"], false);
    // A wallet of their own, by the provider's name or one they give.
    for (label, name) in [(Value::Null, "Bitstamp 2"), (json!("Company"), "Company")] {
        let choice = json!([{"index":1,"wallet":"new","label":label}]);
        let (plan, _) = chosen_plan(&desk, paths.clone(), choice);
        assert_eq!(plan["items"][0]["label"], name, "{plan}");
        assert_eq!(plan["items"][0]["destination"], "chosen");
        assert_eq!(plan["items"][0]["new_wallet"], true);
    }
    let receipt = import(
        &desk,
        paths.clone(),
        json!([{"index":1,"wallet":"new","label":"Company"}]),
    );
    assert_eq!(receipt["imported"], 1);
    // Two wallets fit now, so Kassiber asks instead of picking one.
    fs::write(path.join("1"), stamp_history(&[3])).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"], json!([]), "{plan}");
    assert_eq!(plan["decisions"][0]["need"], "wallet");
    let ids = wallet_ids(&plan);
    assert_eq!(plan["decisions"][0]["wallets"].as_array().unwrap().len(), 2);
    for unknown in [json!("no-such-wallet"), json!("Company")] {
        let (plan, _) = chosen_plan(&desk, paths.clone(), json!([{"index":1,"wallet":unknown}]));
        assert_eq!(
            plan["decisions"][0]["detail"]["reason"], "unknown_wallet",
            "{plan}"
        );
    }
    let choice = json!([{"index":1,"wallet":ids["Company"]}]);
    let (plan, args) = chosen_plan(&desk, paths, choice);
    assert_eq!(plan["items"][0]["label"], "Company", "{plan}");
    // The confirmation is bound to the choice it was made with.
    for other in [json!([]), json!([{"index":1,"wallet":first}])] {
        let mut changed = args.clone();
        changed["choices"] = other;
        let refused = apply_folder(&desk, &changed);
        assert_eq!(
            refused["error"]["details"]["cause"], "plan_changed",
            "{refused}"
        );
    }
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
    assert_eq!(counted(&desk).0, 3);
}

#[test]
fn yearly_exports_of_one_provider_fill_one_new_wallet() {
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[
            &stamp_history(&[1, 2]),
            &stamp_history(&[3]),
            &stamp_history(&[4]),
        ],
    );
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"], json!([]), "{plan}");
    for item in plan["items"].as_array().unwrap() {
        assert_eq!(item["label"], "Bitstamp");
        assert_eq!(item["export_group"], json!([1, 2, 3]));
    }
    // A name given to one file names its wallet; the same name shares it.
    let names = |second: &str, third: &str| {
        let choices = json!([{"index":2,"label":second},{"index":3,"label":third}]);
        let (plan, _) = chosen_plan(&desk, json!([path]), choices);
        let items = plan["items"].as_array().unwrap().clone();
        let labels: Vec<_> = items.iter().map(|item| item["label"].clone()).collect();
        let groups: Vec<_> = items
            .iter()
            .map(|item| item["export_group"].clone())
            .collect();
        (labels, groups)
    };
    let (labels, groups) = names("Company", "company");
    assert_eq!(labels, ["Bitstamp", "Company", "Company"]);
    assert_eq!(groups, [Value::Null, json!([2, 3]), json!([2, 3])]);
    let (labels, groups) = names("Company", "Savings");
    assert_eq!(labels, ["Bitstamp", "Company", "Savings"]);
    assert_eq!(groups, [Value::Null, Value::Null, Value::Null]);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 4);
    assert_eq!(desk.tables()["wallets"].len(), 1);
    // Another customer's statement is another account, never the same wallet.
    let binance = include_str!("../../../docs/exchanges/samples/binance/history.csv");
    let other = "User_ID,UTC_Time,Account,Operation,Coin,Change,Remark\n200,2025-02-09 10:00:00,Spot,Deposit,BTC,0.03,\n";
    for (file, export) in [("1", binance), ("2", other)] {
        fs::write(path.join(file), export).unwrap();
    }
    fs::rename(path.join("3"), desk.base_path().join("done")).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["label"], "Binance", "{plan}");
    assert_eq!(plan["items"][1]["label"], "Binance 2", "{plan}");
    // Two providers never share a wallet, whatever it is called.
    fs::write(
        path.join("2"),
        include_str!("../../../docs/exchanges/samples/bitvavo/transactions.csv"),
    )
    .unwrap();
    let same = json!([{"index":1,"label":"Exchange"},{"index":2,"label":"Exchange"}]);
    let (plan, _) = chosen_plan(&desk, json!([path]), same);
    assert_eq!(plan["items"][0]["label"], "Exchange", "{plan}");
    assert_eq!(plan["items"][1]["label"], "Exchange 2", "{plan}");
}

#[test]
fn a_bitcoin_wallet_takes_the_bitcoin_of_a_mixed_export() {
    let desk = fresh_book();
    let vavo = include_str!("../../../docs/exchanges/samples/bitvavo/transactions.csv");
    let mut lines = vavo.lines();
    let (head, eth, btc) = (
        lines.next().unwrap(),
        lines.next().unwrap(),
        lines.next().unwrap(),
    );
    let path = folder(&desk, &[&format!("{head}\n{btc}\n")]);
    import(&desk, json!([path]), json!([]));
    let later = btc
        .replace("2024-01-02", "2024-02-02")
        .replace("sample-btc", "sample-later");
    fs::write(path.join("1"), format!("{head}\n{btc}\n{eth}\n{later}\n")).unwrap();
    let (plan, args) = folder_plan(&desk, &path);
    let item = &plan["items"][0];
    assert_eq!(item["destination"], "matched", "{plan}");
    assert_eq!(
        (&item["crypto"], &item["imported"]),
        (&json!(false), &json!(1))
    );
    assert_eq!(
        item["left_out"],
        json!([{"reason":"unsupported_asset","count":1}])
    );
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
    assert_eq!(counted(&desk), (2, 2_000_000_000));
}

#[test]
fn repeats_in_another_wallet_count_once_and_other_amounts_are_held() {
    let desk = fresh_book();
    // The tax tool has the exchange's purchase and one of its own. The
    // exchange has a second purchase the tax tool lacks.
    let exchange = format!(
        "{BITSTAMP}{}\n",
        BITSTAMP
            .lines()
            .nth(1)
            .unwrap()
            .replace("2,Main", "3,Main")
            .replace("01-02T", "01-05T")
    );
    let path = folder(&desk, &[&exchange, BLOCKPIT]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"], json!([]), "{plan}");
    let second = &plan["items"][1];
    assert_eq!(
        (&second["imported"], &second["skipped"]),
        (&json!(1), &json!(1)),
        "{plan}"
    );
    assert_eq!(second["export_group"], json!([1, 2]));
    assert_eq!(second["save_sync_path"], false);
    let mut half = args.clone();
    half["selected"] = json!([2]);
    assert_eq!(
        apply_folder(&desk, &half)["error"]["details"]["cause"],
        "linked_files"
    );
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 3);
    assert_eq!(counted(&desk), (3, 5_000_000_000));

    // The same purchase at another price, from a third tool.
    let other = COINTRACKING.replace(",200,", ",201,");
    fs::write(path.join("1"), &other).unwrap();
    fs::rename(path.join("2"), desk.base_path().join("done")).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"], json!([]), "{plan}");
    assert_eq!(plan["items"][0]["in_book_wallets"], json!(["Blockpit"]));
    let answer = |text: &str| json!([{"index":1,"overlap":text}]);
    let (plan, _) = chosen_plan(&desk, json!([path]), answer("skip"));
    assert_eq!(
        (&plan["items"], &plan["decisions"]),
        (&json!([]), &json!([]))
    );
    let (plan, _) = chosen_plan(&desk, json!([path]), answer("import"));
    assert_eq!(plan["items"][0]["imported"], 0, "{plan}");
    assert_eq!(plan["items"][0]["skipped"], 1);

    // Another amount at that moment, from an export of a wallet, is stored
    // for review, and is another movement at once if the user says so.
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2023-02-01T10:00:00Z,BTC,IN,0.03,0,\n";
    fs::write(path.join("1"), ledger).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["held"], 1, "{plan}");
    let receipt = import(&desk, json!([path]), answer("import"));
    assert_eq!(receipt["items"][0]["held"], Value::Null, "{receipt}");
    assert_eq!(counted(&desk), (4, 8_000_000_000));
}

#[test]
fn a_covered_or_changed_export_can_be_taken_without_booking_anything_twice() {
    let desk = fresh_book();
    let path = folder(&desk, &[BITSTAMP, BLOCKPIT]);
    let taken = json!([{"index":1,"overlap":"import"}]);
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 2, "{receipt}");
    assert_eq!(counted(&desk), (2, 3_000_000_000));

    // The exchange corrects a stored trade: the book keeps its own version.
    let desk = fresh_book();
    let path = folder(&desk, &[&stamp_history(&[1, 2])]);
    import(&desk, json!([path]), json!([]));
    let corrected =
        stamp_history(&[1, 2, 3]).replacen("0.02000000,BTC,600.00", "0.02500000,BTC,750.00", 1);
    fs::write(path.join("1"), corrected).unwrap();
    // Another amount for a stored trade is the one thing left to ask: the
    // wallet cannot hold both, and neither is known to be right.
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(
        plan["decisions"][0]["detail"]["reason"], "changed",
        "{plan}"
    );
    let receipt = import(&desk, json!([path]), taken.clone());
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(counted(&desk), (3, 6_000_000_000));

    // What the user excluded stays excluded.
    desk.change("UPDATE transactions SET excluded=1");
    let receipt = import(&desk, json!([path]), taken);
    assert_eq!(receipt["imported"], 0, "{receipt}");
    assert_eq!(counted(&desk).0, 0);
    // Not even in another wallet.
    fs::write(path.join("1"), stamp_history(&[1, 2])).unwrap();
    let other = |overlap: Value| json!([{"index":1,"wallet":"new","overlap":overlap}]);
    for overlap in [Value::Null, json!("import")] {
        let (plan, _) = chosen_plan(&desk, json!([path]), other(overlap));
        assert_eq!(plan["items"][0]["imported"], 0, "{plan}");
        assert_eq!(plan["decisions"], json!([]), "{plan}");
    }
}

#[test]
fn a_chosen_wallet_never_doubles_an_account_another_wallet_holds() {
    let desk = fresh_book();
    let path = folder(&desk, &[&stamp_history(&[1, 2])]);
    import(&desk, json!([path]), json!([]));
    fs::write(path.join("1"), stamp_history(&[1, 2, 3])).unwrap();
    let choice = json!([{"index":1,"wallet":"new","label":"Mine","overlap":"import"}]);
    let receipt = import(&desk, json!([path]), choice);
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(counted(&desk), (3, 6_000_000_000));
}

#[test]
fn a_shared_receipt_needs_confirmation_before_routing_wasabi_to_a_store() {
    let desk = fresh_book();
    let txid = "ab".repeat(32);
    let path = folder(&desk, &[BTCPAY]);
    let receipt = import(&desk, json!([path]), json!([]));
    let wallet = &receipt["items"][0]["wallet_id"];
    // The same hash and amount could also describe a different output.
    fs::write(path.join("1"), wasabi(&txid)).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1]), "{plan}");
    assert_eq!(plan["decisions"][0]["detail"]["reason"], "partly_booked");
    assert_eq!(plan["items"], json!([]));
    let choice = json!([{"index":1,"wallet":wallet}]);
    let (plan, args) = chosen_plan(&desk, json!([path]), choice);
    assert_eq!(plan["items"][0]["label"], "BTCPay", "{plan}");
    assert_eq!(plan["items"][0]["destination"], "chosen");
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 0);
    assert_eq!(counted(&desk), (1, 200_000_000));
}

#[test]
fn an_unreadable_row_is_named_and_the_other_files_still_import() {
    let desk = fresh_book();
    let broken = format!(
        "{BITSTAMP}{}\n",
        BITSTAMP
            .lines()
            .nth(1)
            .unwrap()
            .replace("2,Main", "3,Main")
            .replace("0.02000000", "private-value")
    );
    let bank = "Booking Date;Amount;Currency;Description\n2024-01-01;-50.00;EUR;private-note\n";
    let table = "When,Coins in,Remark\n2024-01-01,2,private-note\n";
    let labels = "{\"type\":\"tx\",\"ref\":\"example\",\"label\":\"private-label\"}";
    let path = folder(&desk, &[&broken, BLOCKPIT, bank, table, labels]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([2]), "{plan}");
    let decision = |i: usize| &plan["decisions"][i];
    assert_eq!(
        *decision(0),
        json!({"index":1,"need":"rows","detail":{"row":2,"reason":"amount"}})
    );
    for (at, need) in [(1, "review"), (2, "columns"), (3, "review")] {
        assert_eq!(decision(at)["need"], need, "{plan}");
    }
    // Nothing of the broken file goes in, whatever the user answers.
    for answer in [json!({"overlap":"import"}), json!({"wallet":"new"})] {
        let mut choice = answer;
        choice["index"] = json!(1);
        let (plan, _) = chosen_plan(&desk, json!([path]), json!([choice]));
        assert_eq!(plan["decisions"][0]["need"], "rows", "{plan}");
    }
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 2);
}

#[test]
fn a_selection_beyond_the_entry_limit_imports_the_files_that_were_read() {
    let desk = fresh_book();
    let path = folder(&desk, &[COINTRACKING]);
    for index in 0..520 {
        fs::write(path.join(format!("x{index}")), "").unwrap();
    }
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["truncated"], true);
    assert_eq!(args["selected"], json!([1]), "{:?}", plan["items"]);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
}

#[test]
fn malformed_requests_name_their_cause() {
    let desk = fresh_book();
    let path = folder(&desk, &[COINTRACKING]);
    let (_, args) = folder_plan(&desk, &path);
    let before = desk.tables();
    for (key, value, cause) in [
        ("choices", json!([{"index":1,"wallet":""}]), "choices"),
        (
            "choices",
            json!([{"index":1,"path":"private-path"}]),
            "choices",
        ),
        ("choices", json!([{"index":1,"overlap":"both"}]), "choices"),
        ("choices", json!([{"index":1},{"index":1}]), "choices"),
        ("choices", json!([{"index":9}]), "choices"),
        ("files", json!([]), "files"),
        (
            "files",
            json!([{"index":1,"digest":"other"}]),
            "files_changed",
        ),
        ("selected", json!([]), "selection"),
        ("selected", json!([2]), "not_planned"),
        ("confirm", json!(false), "confirmation"),
        ("token", json!("a".repeat(64)), "plan_changed"),
        ("extra", json!(1), "fields"),
    ] {
        let mut bad = args.clone();
        bad[key] = value;
        let refused = apply_folder(&desk, &bad);
        assert_eq!(
            refused["error"]["details"]["cause"], cause,
            "{key} {refused}"
        );
    }
    assert_eq!(desk.tables(), before);
}

#[test]
fn the_command_line_answers_a_plan_by_file_number() {
    let desk = fresh_book();
    let path = folder(&desk, &[&stamp_history(&[1]), BISQ_TRADES, BISQ_CHAIN]);
    let run = |name: &str, extra: &[&str]| {
        let output = desk
            .command(&["wallets", name, "--path", path.to_str().unwrap()])
            .args(extra)
            .env("KASSIBER_NO_EGRESS", "1")
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&output.stdout)
            .or_else(|_| serde_json::from_slice(&output.stderr))
            .unwrap()
    };
    let answers = [
        "--wallet",
        "1=new",
        "--label",
        "1=Company",
        "--timezone",
        "2=Europe/Vienna",
    ];
    let plan = run("inbox-plan", &answers);
    check_private(&plan);
    assert_eq!(plan["data"]["items"][0]["label"], "Company", "{plan}");
    assert_eq!(plan["data"]["items"].as_array().unwrap().len(), 3);
    let token = plan["data"]["token"].as_str().unwrap();
    let confirm = ["--token", token, "--select", "1", "--confirm"];
    let without = run("inbox-apply", &confirm);
    assert_eq!(
        without["error"]["details"]["cause"], "plan_changed",
        "{without}"
    );
    let receipt = run("inbox-apply", &[&confirm[..], &answers[..]].concat());
    assert_eq!(receipt["data"]["imported"], 1, "{receipt}");
    for bad in [
        ["--wallet", "new"],
        ["--overlap", "0=import"],
        ["--label", "1="],
    ] {
        assert_eq!(run("inbox-plan", &bad)["error"]["code"], "validation");
    }
}

#[test]
fn the_setup_opens_a_file_of_the_preview_only_while_it_is_unchanged() {
    let desk = fresh_book();
    let folder = desk.base_path().join("path-marker");
    fs::create_dir(&folder).unwrap();
    let table = "Date,Amount,Asset,Direction\n2024-01-02,0.02,BTC,inbound\n";
    let file = folder.join("own-table.csv");
    fs::write(&file, table).unwrap();
    let labels = folder.join("p-labels");
    let line = json!({"type":"tx","ref":"ab".repeat(32),"label":"sample"});
    fs::write(&labels, line.to_string()).unwrap();
    let preview = ask(&desk, PREVIEW, &json!({"paths":[folder]}));
    let pick = |index: usize| {
        let digest = &preview["data"]["files"][index - 1]["digest"];
        json!({"paths":[folder],"index":index,"digest":digest})
    };
    const COLUMNS: &str = "ui.wallets.ledger_preview";
    const LABELS: &str = "ui.metadata.bip329.preview";
    let opened = ask(&desk, COLUMNS, &json!({"inbox":pick(1)}));
    assert_eq!(opened["kind"], COLUMNS, "{opened}");
    assert_eq!(opened["data"]["mapped"], 1, "{opened}");
    let created = ask(
        &desk,
        "ui.wallets.create",
        &json!({"label":"Own","kind":"custom"}),
    );
    assert_eq!(created["kind"], "ui.wallets.create", "{created}");
    let imported = write_once(
        &desk,
        "ui.wallets.import_file",
        &json!({"inbox":pick(1),"wallet":"Own","source_format":"generic_ledger"}),
    );
    assert_eq!(imported["data"]["imported"], 1, "{imported}");
    let opened = ask(&desk, LABELS, &json!({"inbox":pick(2)}));
    assert_eq!(opened["kind"], LABELS, "{opened}");
    for (kind, args) in [
        (
            COLUMNS,
            json!({"inbox":pick(1),"source_bytes_base64":"YQ=="}),
        ),
        (LABELS, json!({"inbox":pick(2),"file":labels})),
        (COLUMNS, json!({"inbox":{"paths":[folder],"index":1}})),
        (
            COLUMNS,
            json!({"inbox":{"paths":[folder],"index":1,"digest":pick(2)["digest"]}}),
        ),
    ] {
        assert_eq!(ask(&desk, kind, &args)["kind"], "error");
    }
    let selection = pick(1);
    fs::write(&file, table.replace("0.02", "0.03")).unwrap();
    let stale = ask(&desk, COLUMNS, &json!({"inbox":selection}));
    assert_eq!(stale["error"]["code"], "import_preview_stale", "{stale}");
    assert!(!stale.to_string().contains("marker"));
}

const POLICY: &str = "wpkh(xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A/0/*)";

/// The preview's numbered row as the daemon takes it back, and what it must not say.
fn picked(desk: &Desk, paths: &Value, index: usize) -> Value {
    let preview = ask(desk, PREVIEW, &json!({"paths":paths}));
    for marker in ["marker", "xpub", "-395"] {
        assert!(!preview.to_string().contains(marker), "{preview}");
    }
    let row = &preview["data"]["files"][index - 1];
    assert_eq!(row["status"], "needs_input", "{preview}");
    json!({"paths":paths,"index":index,"digest":row["digest"]})
}

#[test]
fn a_public_wallet_export_opens_the_same_review_as_the_wallet_setup() {
    const READ: &str = "ui.wallets.read_public_export";
    let desk = fresh_book();
    let before = desk.tables();
    let scope = json!({"workspace_id":"w","profile_id":"p"});
    let folder = desk.base_path().join("path-marker");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("export");
    fs::write(&file, POLICY).unwrap();
    let selection = picked(&desk, &json!([folder]), 1);
    let args = json!({"inbox":selection,"expected_scope":scope});
    let review = ask(&desk, READ, &args);
    let direct = ask(
        &desk,
        READ,
        &json!({"source_file":file,"expected_scope":scope}),
    );
    assert_eq!(review["kind"], READ, "{review}");
    assert_eq!(review["data"], direct["data"]);
    assert!(!review.to_string().contains("marker"));
    for bad in [
        json!({"inbox":selection}),
        json!({"inbox":selection,"source_file":file,"expected_scope":scope}),
        json!({"inbox":{"paths":[folder],"index":1},"expected_scope":scope}),
    ] {
        assert_eq!(ask(&desk, READ, &bad)["kind"], "error");
    }
    // The same place now holds a seed: refused, and nothing of it repeated.
    fs::write(&file, format!("{POLICY}\nseed: marker")).unwrap();
    let stale = ask(&desk, READ, &args);
    assert_eq!(stale["error"]["code"], "import_preview_stale");
    assert!(!stale.to_string().contains("marker"));
    assert_eq!(before, desk.tables());
}

#[test]
fn a_statement_from_a_folder_imports_only_as_reviewed_and_never_as_transactions() {
    const IMPORT: &str = "ui.documents.import_statement";
    let desk = fresh_book();
    let before = desk.tables();
    let folder = desk.base_path().join("path-marker");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("statement.csv");
    // Latin-1, as many banks export it.
    let csv = "Buchungstag;Betrag;Währung;Verwendungszweck\n03.04.2025;-395,00;EUR;text-marker\n";
    let csv: Vec<u8> = csv.chars().map(|c| c as u8).collect();
    fs::write(&file, &csv).unwrap();
    let selection = picked(&desk, &json!([folder]), 1);
    let args = json!({"inbox":selection,"account":"Giro"});
    // Changed after the review, or a second source beside it: nothing is written.
    fs::write(&file, [&csv[..], b"\n"].concat()).unwrap();
    let stale = ask(&desk, IMPORT, &args);
    assert_eq!(stale["error"]["code"], "import_preview_stale", "{stale}");
    fs::write(&file, &csv).unwrap();
    let mut both = args.clone();
    both["file_path"] = json!(file);
    assert_eq!(ask(&desk, IMPORT, &both)["error"]["code"], "validation");
    assert_eq!(before, desk.tables());
    let done = ask(&desk, IMPORT, &args);
    assert_eq!(done["data"]["lines_new"], 1, "{done}");
    assert!(!done.to_string().contains("path-marker"));
    let again = ask(&desk, IMPORT, &args);
    assert_eq!(again["data"]["already_imported"], true);
    assert_eq!(fs::read(&file).unwrap(), csv);
    let lines = ask(&desk, "ui.source_funds.bank_lines.list", &json!({}));
    assert_eq!(lines["data"]["lines"].as_array().unwrap().len(), 1);
    let rows = ask(&desk, "ui.transactions.list", &json!({}));
    assert!(!rows.to_string().contains("395"));
}

fn add_wallet(desk: &Desk, id: &str, label: &str, kind: &str) {
    desk.change(&format!(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('{id}','w','p','{label}','{kind}','{{}}','2025')"
    ));
}

/// A Blockpit export of these rows.
fn blockpit(rows: &[&str]) -> String {
    let header = BLOCKPIT.lines().next().unwrap();
    format!("{header}\n{}\n", rows.join("\n"))
}

/// An unpriced payment into or out of a wallet of the owner's.
fn moved(desk: &Desk, id: &str, wallet: &str, way: &str, at: &str, amount: i64) {
    let kind = if way == "inbound" {
        "deposit"
    } else {
        "withdrawal"
    };
    desk.change(&format!(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at)
         VALUES('{id}','w','p','{wallet}','{id}','{id}','{at}','{way}','BTC',{amount},0,'{kind}','{{}}','2025')"
    ));
}

fn received(desk: &Desk, id: &str, wallet: &str, at: &str, amount: i64) {
    moved(desk, id, wallet, "inbound", at, amount);
}

/// The counted BTC of the whole book in msat.
fn balance(desk: &Desk) -> i64 {
    desk.connection()
        .query_row(
            "SELECT COALESCE(sum(CASE direction WHEN 'inbound' THEN amount ELSE -amount END),0)
             FROM transactions WHERE excluded=0 AND asset='BTC'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

const SHARED: &str = "2024-01-02T10:00:00Z,Bitstamp,Trade,EUR,600,BTC,0.02,,,,2";
const BUY: &str = "2022-05-01T10:00:00Z,Kraken,Trade,EUR,350,BTC,0.01,,,,";
const SEND: &str = "2022-05-01T18:00:00Z,Kraken,Withdrawal,BTC,0.01,,,,,,";

#[test]
fn a_tax_tool_fills_the_accounts_the_book_does_not_have() {
    let desk = fresh_book();
    let tool = blockpit(&[SHARED, BUY, SEND]);
    let more = BITSTAMP.lines().last().unwrap();
    let native = format!(
        "{BITSTAMP}{}\n",
        more.replace("2,Main", "3,Main")
            .replace("2024-01-02", "2024-02-02")
    );
    add_wallet(&desk, "cold", "Cold", "address");
    received(&desk, "in", "cold", "2022-05-01T18:20:00Z", 1_000_000_000);
    // The exchange's own export goes first, whatever its number is. The
    // payment Kraken sent on is no second purchase.
    let path = folder(&desk, &[&tool, &native]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"], json!([]), "{plan}");
    let item = &plan["items"][0];
    assert_eq!(item["label"], "Blockpit", "{plan}");
    assert_eq!(
        (&item["imported"], &item["skipped"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(item["in_book"], 1, "{plan}");
    assert_eq!(item["in_book_wallets"], json!(["Bitstamp"]));
    assert_eq!(item["save_sync_path"], false);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 4);
    let tool_rows = || {
        desk.connection()
            .query_row(
                "SELECT count(*), sum(counterparty='Kraken') FROM transactions t
                 JOIN wallets w ON w.id=t.wallet_id WHERE w.kind='blockpit'",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .unwrap()
    };
    assert_eq!(tool_rows(), (2, 2));

    // Again, and with a newer row, nothing enters twice.
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["imported"], 0, "{plan}");
    let later = "2022-06-01T10:00:00Z,Kraken,Trade,EUR,300,BTC,0.011,,,,";
    fs::write(path.join("1"), blockpit(&[SHARED, BUY, SEND, later])).unwrap();
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["imported"], 1, "{plan}");
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 1);
    assert_eq!(tool_rows(), (3, 3));
}

#[test]
fn clocks_an_hour_apart_never_book_an_account_twice() {
    // One hour off and without an id, so only the amount and the day agree.
    let shifted = SHARED.replace("T10:", "T11:").replace(",,,,2", ",,,,");
    let tool = blockpit(&[&shifted, BUY]);
    let desk = fresh_book();
    let path = folder(&desk, &[BITSTAMP, &tool]);
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["items"][1]["in_book"], 1, "{receipt}");
    assert_eq!(balance(&desk), 3_000_000_000);

    // The tool first and the exchange's own export later: the row that fits
    // is stored for review, and the one the tool lacks counts.
    let desk = fresh_book();
    let path = folder(&desk, &[&tool]);
    import(&desk, json!([path]), json!([]));
    let own = BITSTAMP.lines().last().unwrap();
    let own = own.replace("2,Main", "3,Main").replace("01-02T", "02-02T");
    fs::write(path.join("1"), format!("{BITSTAMP}{own}\n")).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    let item = &receipt["items"][0];
    assert_eq!((&item["imported"], &item["held"]), (&json!(2), &json!(1)));
    assert_eq!(balance(&desk), 5_000_000_000);
    // Nor does the same drop again bring it back.
    let again = import(&desk, json!([path]), json!([]));
    assert_eq!(again["imported"], 0, "{again}");
    assert_eq!(balance(&desk), 5_000_000_000);
    // Coins that passed through a wallet to an exchange the tool knows are
    // told once by each, on both ends.
    let desk = fresh_book();
    let deposit = "2022-05-01T18:00:00Z,Kraken,Deposit,,,BTC,0.01,,,,";
    let path = folder(&desk, &[&blockpit(&[deposit])]);
    import(&desk, json!([path]), json!([]));
    let through = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2022-05-01T10:00:00Z,BTC,IN,0.01,0,\n2022-05-01T17:00:00Z,BTC,OUT,0.01,0,\n";
    fs::write(path.join("1"), through).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["items"][0]["imported"], 2, "{receipt}");
    assert_eq!(receipt["items"][0]["held"], Value::Null, "{receipt}");
    // A purchase at another exchange with the same amount is another one.
    let desk = fresh_book();
    let path = folder(&desk, &[&tool.replace("Bitstamp", "Coinbase")]);
    import(&desk, json!([path]), json!([]));
    fs::write(path.join("1"), BITSTAMP).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["items"][0]["held"], Value::Null, "{receipt}");
}

#[test]
fn a_second_wallet_of_one_tax_tool_never_doubles_the_first() {
    let desk = fresh_book();
    let path = folder(&desk, &[&blockpit(&[BUY, SEND])]);
    import(&desk, json!([path]), json!([]));
    add_wallet(&desk, "second", "Second", "blockpit");
    desk.change("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at) VALUES('b','w','p','second','blockpit_csv','2025')");
    let own: String = desk
        .connection()
        .query_row("SELECT id FROM wallets WHERE label='Blockpit'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let counted = balance(&desk);
    // New rows and old ones, into the wallet that has none of them.
    let newer = blockpit(&[
        BUY,
        SEND,
        "2023-06-01T10:00:00Z,Relai,Trade,EUR,300,BTC,0.011,,,,",
    ]);
    fs::write(path.join("1"), &newer).unwrap();
    for wallet in ["second", "new"] {
        let choice = json!([{"index":1,"wallet":wallet}]);
        let (plan, _) = chosen_plan(&desk, json!([path]), choice);
        let item = &plan["items"][0];
        assert_eq!(item["imported"], 1, "{plan}");
        assert_eq!((&item["in_book"], &item["skipped"]), (&json!(2), &json!(2)));
        assert_eq!(item["in_book_wallets"], json!(["Blockpit"]));
    }
    let choice = json!([{"index":1,"wallet":"second"}]);
    import(&desk, json!([path]), choice);
    assert_eq!(balance(&desk), counted + 1_100_000_000);
    // Several wallets the tool feeds are the one thing it still asks about.
    let other = blockpit(&["2025-06-01T10:00:00Z,Relai,Trade,EUR,300,BTC,0.012,,,,"]);
    fs::write(path.join("1"), other).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(
        plan["decisions"][0]["detail"]["reason"], "several",
        "{plan}"
    );
    assert!(plan["decisions"][0]["wallets"]
        .as_array()
        .unwrap()
        .contains(&json!(own)));

    // A wallet that keeps only bitcoin takes the bitcoin of a later export.
    let desk = fresh_book();
    let path = folder(&desk, &[&blockpit(&[BUY])]);
    import(&desk, json!([path]), json!([]));
    let coins = "2022-07-01T10:00:00Z,Kraken,Trade,EUR,300,ETH,0.2,,,,";
    fs::write(path.join("1"), blockpit(&[BUY, coins, SEND])).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["items"][0]["new_wallet"], false, "{receipt}");
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(balance(&desk), 0);
}

#[test]
fn a_transfer_that_recurs_every_year_is_no_changed_one() {
    let desk = fresh_book();
    let year = |year: &str| SEND.replace("2022", year);
    let first = blockpit(&[BUY, &year("2022")]);
    let later = blockpit(&[
        "2023-04-01T10:00:00Z,Kraken,Trade,EUR,300,BTC,0.012,,,,",
        &year("2023"),
        "2023-07-01T10:00:00Z,Kraken,Trade,EUR,300,BTC,0.013,,,,",
    ]);
    let path = folder(&desk, &[&first, &later]);
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 5, "{receipt}");
    assert_eq!(counted(&desk).0, 5, "{receipt}");
}

#[test]
fn a_transit_wallet_at_the_exact_deposit_time_does_not_hide_other_purchases() {
    for history in [
        blockpit(&[
            "2022-05-01T18:00:00Z,Kraken,Deposit,,,BTC,0.01,,,,",
            "2022-06-01T10:00:00Z,Kraken,Trade,EUR,350,BTC,0.011,,,,",
        ]),
        cointracking(&[
            "Deposit,0.01,BTC,,,,,Kraken,,,2022-05-01T18:00:00Z,",
            "Trade,0.011,BTC,350,EUR,,,Kraken,,,2022-06-01T10:00:00Z,",
        ]),
    ] {
        let desk = fresh_book();
        add_wallet(&desk, "cold", "Cold", "address");
        received(&desk, "in", "cold", "2022-05-01T18:00:00Z", 1_000_000_000);
        moved(
            &desk,
            "out",
            "cold",
            "outbound",
            "2022-05-01T18:10:00Z",
            1_000_000_000,
        );
        let path = folder(&desk, &[&history]);
        let receipt = import(&desk, json!([path]), json!([]));
        assert_eq!(receipt["imported"], 2, "{receipt}");
        assert_eq!(balance(&desk), 2_100_000_000);
        let cost: String = desk
            .connection()
            .query_row(
                "SELECT fiat_value_exact FROM transactions WHERE amount=1100000000
             AND asset='BTC' AND fiat_currency='EUR' AND excluded=0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(cost, "350");
    }
}

#[test]
fn a_payment_passed_on_the_same_day_does_not_hide_the_exchange_it_came_from() {
    let desk = fresh_book();
    add_wallet(&desk, "cold", "Cold", "address");
    received(&desk, "in", "cold", "2022-05-01T18:20:00Z", 1_000_000_000);
    let sent = "2022-05-01T20:00:00Z";
    moved(&desk, "out", "cold", "outbound", sent, 1_000_000_000);
    let later = "2022-06-01T10:00:00Z,Kraken,Trade,EUR,300,BTC,0.011,,,,";
    let path = folder(&desk, &[&blockpit(&[BUY, SEND, later])]);
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 3, "{receipt}");
}

#[test]
fn an_exchanges_own_export_wins_over_a_tool_that_leaves_its_account_out() {
    let desk = fresh_book();
    let path = folder(&desk, &[&BITSTAMP.replace("2024-", "2023-")]);
    import(&desk, json!([path]), json!([]));
    // The tool's file covers the exchange's new one completely.
    let row = |id: &str| SHARED.replace(",,,,2", &format!(",,,,{id}"));
    let own = BITSTAMP.replace("2,Main", "7,Main");
    fs::write(path.join("1"), own).unwrap();
    fs::write(path.join("2"), blockpit(&[&row("7"), BUY])).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["items"][0]["imported"], 1, "{receipt}");
    assert_eq!(receipt["items"][1]["imported"], 1, "{receipt}");
    assert_eq!(balance(&desk), 5_000_000_000);
}

#[test]
fn an_account_the_book_has_stays_out_whole() {
    for (label, kind, at) in [
        // By name, although no entry matches.
        ("Kraken Spot", "custom", "2020-01-01T00:00:00Z"),
        // By one entry, an hour apart, in a wallet of any name.
        ("Alt", "custom", "2022-05-01T11:00:00Z"),
    ] {
        let desk = fresh_book();
        add_wallet(&desk, "own", label, kind);
        received(&desk, "a", "own", at, 1_000_000_000);
        desk.change("UPDATE transactions SET kind='buy'");
        let second = BUY.replace("05-01", "07-01").replace("0.01,", "0.03,");
        let path = folder(&desk, &[&blockpit(&[BUY, &second])]);
        let (plan, _) = folder_plan(&desk, &path);
        let item = &plan["items"][0];
        assert_eq!(
            (&item["imported"], &item["in_book"]),
            (&json!(0), &json!(2))
        );
        assert_eq!(item["in_book_wallets"], json!([label]), "{plan}");
        assert_eq!(item["new_wallet"], false);
        assert_eq!(plan["decisions"], json!([]));
        // Nothing to add makes no wallet and no import run.
        let before = desk.tables();
        import(&desk, json!([path]), json!([]));
        let after = desk.tables();
        for table in ["wallets", "transactions", "import_batches"] {
            assert_eq!(before[table], after[table]);
        }
    }
}

#[test]
fn a_tax_tool_prices_the_payment_its_purchase_became() {
    let desk = fresh_book();
    add_wallet(&desk, "cold", "Cold", "address");
    received(&desk, "in", "cold", "2022-05-01T18:20:00Z", 1_000_000_000);
    // Paid out at once: the export knows no withdrawal.
    let path = folder(&desk, &[&blockpit(&[&BUY.replace("Kraken", "Relai")])]);
    let (plan, args) = folder_plan(&desk, &path);
    let item = &plan["items"][0];
    assert_eq!(
        (&item["label"], &item["updated"], &item["imported"]),
        (&json!("Cold"), &json!(1), &json!(0)),
        "{plan}"
    );
    let done = apply_folder(&desk, &args);
    assert_eq!(done["data"]["updated"], 1, "{done}");
    let stored: (String, String, String, String) = desk
        .connection()
        .query_row(
            "SELECT fiat_value_exact,pricing_provider,counterparty,kind FROM transactions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    let expected = ["350", "Relai", "Relai", "deposit"].map(str::to_owned);
    assert_eq!([stored.0, stored.1, stored.2, stored.3], expected);
    assert_eq!(desk.tables()["wallets"].len(), 1);
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["updated"], 0, "{plan}");

    // Two purchases that fit one payment, one that fits two, or one made
    // after the payment, price none.
    for (rows, payments, hour) in [(2, 1, 18), (1, 2, 18), (1, 1, 6)] {
        let desk = fresh_book();
        add_wallet(&desk, "cold", "Cold", "address");
        for n in 0..payments {
            let at = format!("2022-05-01T{hour:02}:2{n}:00Z");
            received(&desk, &format!("in{n}"), "cold", &at, 1_000_000_000);
        }
        let buys = [BUY.to_owned(), BUY.replace("T10", "T11")];
        let buys: Vec<_> = buys.iter().take(rows).map(String::as_str).collect();
        let path = folder(&desk, &[&blockpit(&buys)]);
        let (plan, _) = folder_plan(&desk, &path);
        assert_eq!(plan["items"][0]["updated"], 0, "{plan}");
        assert_eq!(plan["items"][0]["imported"], 0, "{plan}");
    }
}

#[test]
fn a_tax_tool_has_one_wallet_and_never_asks_for_it() {
    for export in [BLOCKPIT, COINTRACKING] {
        // Other purchases, under their own reference. The same purchase on
        // another date is a changed one.
        let years = |a: &str, b: &str| {
            let moved = export.replace("2023-", a).replace("2024-", b);
            moved
                .replace(",200,", &format!(",{},", &a[..4]))
                .replace(",600,", &format!(",{},", &b[..4]))
                .replace(",,,,2\n", &format!(",,,,{b}2\n"))
        };
        let rows = export.lines().count() - 1;
        let desk = fresh_book();
        // A wallet that only shares the name cannot hold the export.
        add_wallet(&desk, "x", "Blockpit", "custom");
        // Two years without a shared entry.
        let first = export.to_owned();
        let path = folder(&desk, &[&first, &years("2025-", "2026-")]);
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["decisions"], json!([]), "{plan}");
        assert_eq!(plan["items"][0]["export_group"], json!([1, 2]), "{plan}");
        assert_eq!(plan["items"][0]["label"], plan["items"][1]["label"]);
        let done = apply_folder(&desk, &args);
        assert_eq!(done["data"]["imported"], 2 * rows, "{done}");
        assert_eq!(desk.tables()["wallets"].len(), 2);

        // Later years find it, alone or together.
        fs::write(path.join("1"), years("2027-", "2028-")).unwrap();
        fs::write(path.join("2"), years("2029-", "2030-")).unwrap();
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["decisions"], json!([]), "{plan}");
        assert_eq!(plan["items"][0]["new_wallet"], false, "{plan}");
        let done = apply_folder(&desk, &args);
        assert_eq!(done["data"]["imported"], 2 * rows, "{done}");
        assert_eq!(desk.tables()["wallets"].len(), 2);
    }
}

#[test]
fn a_tool_wallet_stops_reading_its_file_whole_once_rows_stay_out() {
    let saved = |desk: &Desk| -> bool {
        desk.connection()
            .query_row(
                "SELECT json_extract(config_json,'$.source_file') IS NOT NULL FROM wallets
                 WHERE kind='blockpit'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    // Its rows stay out for the exchange's wallet, or the exchange's own
    // export arrives later: either way a refresh would book both.
    for native_first in [true, false] {
        let desk = fresh_book();
        let tool = desk.base_path().join("tool.csv");
        fs::write(&tool, blockpit(&[BUY])).unwrap();
        import(&desk, json!([tool]), json!([]));
        assert!(saved(&desk));
        let own = desk.base_path().join("own.csv");
        fs::write(&own, BITSTAMP).unwrap();
        fs::write(&tool, blockpit(&[SHARED, BUY])).unwrap();
        let order = if native_first {
            [&own, &tool]
        } else {
            [&tool, &own]
        };
        import(&desk, json!([order[0]]), json!([]));
        let receipt = import(&desk, json!([order[1]]), json!([]));
        assert_eq!(receipt["items"][0]["sync_stopped"], true, "{receipt}");
        assert!(!saved(&desk));
        assert_eq!(balance(&desk), 3_000_000_000);
    }
    // So would one that continues where the tool's file ended: the tool's next
    // export has those rows too.
    let desk = fresh_book();
    let tool = desk.base_path().join("tool.csv");
    fs::write(&tool, blockpit(&[SHARED, BUY])).unwrap();
    import(&desk, json!([tool]), json!([]));
    let own = desk.base_path().join("own.csv");
    fs::write(&own, stamp_history(&[20])).unwrap();
    let receipt = import(&desk, json!([own]), json!([]));
    assert_eq!(receipt["items"][0]["sync_stopped"], true, "{receipt}");
    assert!(!saved(&desk));
    assert_eq!(balance(&desk), 5_000_000_000);
}

#[test]
fn cointrackings_own_export_with_three_equal_headings_is_read() {
    let desk = fresh_book();
    let own = "\"Type\",\"Buy\",\"Cur.\",\"Sell\",\"Cur.\",\"Fee\",\"Cur.\",\"Exchange\",\"Group\",\"Comment\",\"Date\"\n\"Trade\",\"0.01000000\",\"BTC\",\"200.00\",\"EUR\",\"1.00\",\"EUR\",\"Kraken\",\"\",\"\",\"01.02.2023 10:00\"\n";
    let path = desk.base_path().join("tool.csv");
    fs::write(&path, own).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(
        receipt["items"][0]["format"], "cointracking_csv",
        "{receipt}"
    );
    assert_eq!(receipt["items"][0]["save_sync_path"], false);
    let row: (i64, String, String) = desk
        .connection()
        .query_row(
            "SELECT amount,fiat_value_exact,fiat_currency FROM transactions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, (1_000_000_000, "200.00".into(), "EUR".into()));
}

#[test]
fn a_wallet_waiting_for_its_first_export_receives_it() {
    let desk = fresh_book();
    add_wallet(&desk, "own", "Sparplan", "21bitcoin");
    let path = folder(&desk, &[TWENTYONE]);
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["items"][0]["label"], "Sparplan", "{receipt}");
    assert_eq!(receipt["imported"], 1);
    assert_eq!(desk.tables()["wallets"].len(), 1);
    // A second one leaves the choice to the owner.
    add_wallet(&desk, "b", "Zweitkonto", "21bitcoin");
    let newer = TWENTYONE.replace("one,01.01", "six,06.01");
    fs::write(path.join("1"), newer).unwrap();
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["decisions"][0]["need"], "wallet", "{plan}");
}

/// Everything the book says after its journals: entries, holdings, open
/// questions and the reports, without the random ids.
fn books(desk: &Desk) -> Vec<String> {
    let run = |args: &[&str]| {
        let output = desk
            .command(args)
            .env("KASSIBER_NO_EGRESS", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["journals", "process"]);
    let conn = desk.connection();
    let mut found = Vec::new();
    for query in [
        "SELECT occurred_at||'|'||entry_type||'|'||asset||'|'||quantity||'|'||COALESCE(cost_basis_exact,'')
           ||'|'||COALESCE(proceeds_exact,'')||'|'||COALESCE(gain_loss_exact,'') FROM journal_entries",
        "SELECT wallet_label||'|'||asset||'|'||quantity||'|'||cost_basis FROM journal_wallet_holdings",
        "SELECT asset||'|'||quantity||'|'||cost_basis FROM journal_account_holdings",
        "SELECT q.reason||'|'||t.occurred_at||'|'||t.asset||'|'||t.amount FROM journal_quarantines q
           JOIN transactions t ON t.id=q.transaction_id",
        "SELECT occurred_at||'|'||asset||'|'||location_kind||'|'||amount_msat||'|'||state
           FROM journal_quantity_postings",
        "SELECT last_processed_tx_count FROM profiles",
    ] {
        let mut rows: Vec<String> = conn
            .prepare(query)
            .unwrap()
            .query_map([], |r| {
                Ok(match r.get_ref(0)? {
                    kassiber_store::rusqlite::types::ValueRef::Integer(n) => n.to_string(),
                    other => other.as_str().unwrap_or_default().to_owned(),
                })
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort();
        found.push(format!("{query}: {rows:#?}"));
    }
    for report in ["balance-sheet", "capital-gains"] {
        let output: Value = serde_json::from_str(&run(&["reports", report])).unwrap();
        found.push(format!("{report}: {}", mask_ids(&output["data"])));
    }
    found
}

fn mask_ids(value: &Value) -> Value {
    match value {
        Value::Object(map) => map
            .iter()
            .filter(|(key, _)| !key.ends_with("id") && !key.ends_with("_at"))
            .map(|(key, value)| (key.clone(), mask_ids(value)))
            .collect(),
        Value::Array(rows) => rows.iter().map(mask_ids).collect(),
        other => other.clone(),
    }
}

fn include(desk: &Desk, ids: &[String], counts: bool) {
    for id in ids {
        let args = json!({"transaction":id,"excluded":!counts});
        let done = ask(desk, "ui.transactions.metadata.update", &args);
        assert_eq!(done["kind"], "ui.transactions.metadata.update", "{done}");
    }
}

/// The rows waiting for review, by the tag the review lists them under.
fn waiting(desk: &Desk) -> Vec<String> {
    desk.connection()
        .prepare(
            "SELECT t.id FROM transactions t JOIN transaction_tags tt ON tt.transaction_id=t.id
             JOIN tags g ON g.id=tt.tag_id WHERE g.code='import-review' AND t.excluded=1
             ORDER BY t.occurred_at,t.id",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn a_held_row_counts_nothing_until_it_is_taken_and_then_once() {
    let head = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n";
    // Another amount at the second of a stored purchase, and a row of its own.
    let differs = "2024-01-01T10:00:00Z,BTC,IN,0.03,0,\n";
    let own = "2024-01-05T10:00:00Z,BTC,IN,0.05,0,\n";
    let book = |rows: &[&str]| {
        let desk = fresh_book();
        let ledger = format!("{head}{}", rows.concat());
        let path = folder(&desk, &[&stamp_history(&[1, 2]), &ledger]);
        let receipt = import(&desk, json!([path]), json!([]));
        (desk, path, receipt)
    };
    let (without, ..) = book(&[own]);
    let (desk, path, receipt) = book(&[differs, own]);
    let item = &receipt["items"][1];
    assert_eq!((&item["imported"], &item["held"]), (&json!(2), &json!(1)));
    assert_eq!(waiting(&desk).len(), 1);
    assert_eq!(books(&without), books(&desk));

    // Left alone it stays out of every later import, also of a newer export.
    let again = |added: u64| {
        let receipt = import(&desk, json!([path]), json!([]));
        assert_eq!(receipt["imported"], added, "{receipt}");
        for item in receipt["items"].as_array().unwrap() {
            assert_eq!(item["held"], Value::Null, "{receipt}");
        }
    };
    let before = balance(&desk);
    again(0);
    let newer = "2024-01-06T10:00:00Z,BTC,IN,0.01,0,\n";
    fs::write(path.join("2"), format!("{head}{newer}{differs}{own}")).unwrap();
    again(1);
    assert_eq!(balance(&desk), before + 1_000_000_000);
    // Taken, it counts once, and an import never takes that back.
    include(&desk, &waiting(&desk), true);
    assert_eq!(balance(&desk), before + 4_000_000_000);
    again(0);
    books(&desk);
    assert_eq!(balance(&desk), before + 4_000_000_000);
    // Excluded again, no later import brings it back.
    let taken: Vec<String> = desk
        .connection()
        .prepare("SELECT id FROM transactions WHERE amount=3000000000")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    include(&desk, &taken, false);
    again(0);
    assert_eq!(balance(&desk), before + 1_000_000_000);
}

#[test]
fn a_swap_stays_whole_and_is_never_held() {
    let tool = include_str!("../../../docs/exchanges/samples/cointracking/mixed.csv");
    let desk = fresh_book();
    let path = folder(&desk, &[tool]);
    import(&desk, json!([path]), json!([]));
    // The exchange tells the same trades by a clock of its own, and one more
    // deposit. Both assets of each swap are in the book, so both stay out
    // with their fee.
    let header = "User_ID,UTC_Time,Account,Operation,Coin,Change,Remark\n";
    let swaps = "100,2021-02-02 01:00:00,Spot,Transaction Spend,ETH,-2,\n100,2021-02-02 01:00:00,Spot,Transaction Buy,USDT,2100,\n100,2021-02-02 01:00:00,Spot,Transaction Fee,BNB,-0.01,\n100,2021-02-25 01:00:00,Spot,Transaction Spend,USDT,-2100,\n100,2021-02-25 01:00:00,Spot,Transaction Buy,BTC,0.05,\n";
    let deposit = "100,2021-03-01 01:00:00,Spot,Deposit,BTC,0.07,\n";
    fs::write(path.join("1"), format!("{header}{swaps}{deposit}")).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    let item = &receipt["items"][0];
    assert_eq!(item["imported"], 1, "{receipt}");
    assert_eq!((&item["in_book"], &item["held"]), (&json!(5), &Value::Null));
    assert_eq!(item["skipped"], 5, "{receipt}");
    let control = fresh_book();
    let path = folder(&control, &[tool]);
    import(&control, json!([path]), json!([]));
    fs::write(path.join("1"), format!("{header}{deposit}")).unwrap();
    import(&control, json!([path]), json!([]));
    assert_eq!(books(&desk), books(&control));

    // Only one asset agrees: a held swap could not be paired once taken, so
    // it is left out by name, whatever was answered.
    let desk = fresh_book();
    let path = folder(&desk, &[tool]);
    import(&desk, json!([path]), json!([]));
    let other = swaps.replace(",2100,", ",2200,");
    fs::write(path.join("1"), format!("{header}{other}{deposit}")).unwrap();
    let answer = json!([{"index":1,"overlap":"import"}]);
    let receipt = import(&desk, json!([path]), answer);
    let left_out = json!([{"reason":"unclear_swap","count":3}]);
    assert_eq!(receipt["items"][0]["left_out"], left_out, "{receipt}");
    assert_eq!(receipt["imported"], 1, "{receipt}");
}

#[test]
fn an_order_taken_from_the_review_stays_taken() {
    let desk = fresh_book();
    let path = folder(&desk, &[COINFINITY]);
    import(&desk, json!([path]), json!([]));
    assert_eq!(counted(&desk).0, 0);
    let ids: Vec<String> = desk
        .connection()
        .prepare("SELECT id FROM transactions")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    include(&desk, &ids, true);
    let more = format!("{COINFINITY}later,sell,2025-02-02T10:00:00Z,100,0.003,BTC,,0,0,other\n");
    fs::write(path.join("1"), more).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(counted(&desk), (1, 200_000_000));
}

const UNDO: &str = "ui.wallets.inbox_undo";

/// One daemon session with its quick Undo IDs.
struct Session {
    daemon: support::Daemon,
    asked: usize,
}

impl Session {
    fn new(desk: &Desk) -> Self {
        let daemon = support::Daemon::spawn(desk, &[("KASSIBER_NO_EGRESS", "1")]);
        Self { daemon, asked: 0 }
    }

    fn ask(&mut self, kind: &str, args: &Value) -> Value {
        self.asked += 1;
        let id = format!("r{}", self.asked);
        self.daemon.request(kind, &id, Some(&args.to_string()));
        serde_json::from_str(&self.daemon.terminal(&id)).unwrap()
    }

    fn import_files(&mut self, paths: Value) -> Value {
        let (plan, args) = plan_by(&mut |kind, args| self.ask(kind, args), paths, json!([]));
        let receipt = self.ask(APPLY, &args);
        assert_eq!(receipt["kind"], APPLY, "{plan} {receipt}");
        receipt["data"].clone()
    }

    fn undo(&mut self, id: &Value) -> Value {
        let scope = json!({"workspace_id":"w","profile_id":"p"});
        self.ask(
            UNDO,
            &json!({"undo":id,"confirm":true,"expected_scope":scope}),
        )
    }
}

/// Compare book contents separately from retained reversal receipts,
/// derived tables and monotonic counters.
fn stored(desk: &Desk) -> BTreeMap<String, Vec<String>> {
    let mut tables = desk.tables();
    tables.retain(|name, _| {
        let rebuilt = [
            "journal_",
            "chain_index_",
            "freshness_",
            "profiles",
            "schema_migration_",
        ];
        name != "import_history"
            && name != "import_history_changes"
            && !rebuilt.iter().any(|prefix| name.starts_with(prefix))
    });
    tables
}

fn assert_restored(desk: &Desk, before: &BTreeMap<String, Vec<String>>) {
    for (table, rows) in stored(desk) {
        assert_eq!(rows, before[&table], "{table}");
    }
}

#[test]
fn an_undone_drop_restores_the_original_book_contents() {
    let desk = fresh_book();
    add_wallet(&desk, "cold", "Cold", "address");
    received(&desk, "in", "cold", "2022-05-01T18:20:00Z", 1_000_000_000);
    // An earlier import whose wallet saved its file.
    let tool = desk.base_path().join("tool.csv");
    let old = "2021-05-01T10:00:00Z,Mine,Trade,EUR,350,BTC,0.04,,,,";
    fs::write(&tool, blockpit(&[old])).unwrap();
    import(&desk, json!([tool]), json!([]));
    let before = stored(&desk);
    let said = books(&desk);
    // New wallets, a held row, a paired swap, a price for an earlier payment,
    // a saved file that is dropped and a file with nothing new.
    let swaps = include_str!("../../../docs/exchanges/samples/cointracking/mixed.csv");
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-01T10:00:00Z,BTC,IN,0.03,0,\n2024-01-05T10:00:00Z,BTC,IN,0.05,0,\n";
    let paid = BUY.replace("Kraken", "Relai");
    let path = folder(
        &desk,
        &[
            &stamp_history(&[1, 2]),
            ledger,
            &blockpit(&[old, &paid]),
            swaps,
            BISQ_TRADES,
            "Date,Type,Amount\n",
        ],
    );
    let mut session = Session::new(&desk);
    let receipt = session.import_files(json!([path]));
    assert_eq!(receipt["imported"], 10, "{receipt}");
    assert_eq!(receipt["updated"], 1, "{receipt}");
    assert_eq!(receipt["items"][2]["sync_stopped"], true, "{receipt}");
    let undo = receipt["undo"].clone();
    assert!(undo.is_string(), "{receipt}");
    assert_ne!(stored(&desk), before);
    let done = session.undo(&undo);
    assert_eq!(done["kind"], UNDO, "{done}");
    assert_eq!(
        (
            &done["data"]["removed"],
            &done["data"]["restored"],
            &done["data"]["wallets_removed"]
        ),
        (&json!(10), &json!(1), &json!(3)),
        "{done}"
    );
    assert_ne!(done["data"]["journals"]["status"], "failed", "{done}");
    assert_restored(&desk, &before);
    assert_eq!(books(&desk), said);
    // Once is enough, and the same drop can be made again.
    assert_eq!(session.undo(&undo)["error"]["details"]["cause"], "expired");
    let again = session.import_files(json!([path]));
    assert_eq!(again["imported"], 10, "{again}");
    session.daemon.exit_cleanly();
}

#[test]
fn undo_is_refused_once_anything_rests_on_the_import() {
    let trade = |n: usize| stamp_history(&[n]);
    fn rows(desk: &Desk) -> String {
        let first = "SELECT id FROM transactions ORDER BY occurred_at LIMIT 1";
        desk.connection()
            .query_row(first, [], |r| r.get(0))
            .unwrap()
    }
    type Change = (&'static str, fn(&Desk, &mut Session));
    let changes: [Change; 7] = [
        ("a price", |desk, session| {
            let args = json!({"transaction":rows(desk),"fiat_value":"90","pricing_source_kind":"manual_override"});
            let done = session.ask("ui.transactions.metadata.update", &args);
            assert_eq!(done["kind"], "ui.transactions.metadata.update", "{done}");
        }),
        ("a note", |desk, session| {
            let args = json!({"transaction":rows(desk),"note":"mine"});
            let done = session.ask("ui.transactions.metadata.update", &args);
            assert_eq!(done["kind"], "ui.transactions.metadata.update", "{done}");
        }),
        ("another exclusion", |desk, session| {
            let args = json!({"transaction":rows(desk),"excluded":true});
            let done = session.ask("ui.transactions.metadata.update", &args);
            assert_eq!(done["kind"], "ui.transactions.metadata.update", "{done}");
        }),
        ("a wallet in another account", |desk, _| {
            desk.change("UPDATE wallets SET account_id=NULL WHERE kind='bitstamp'");
        }),
        ("a row of another source in the wallet", |desk, _| {
            let id: String = desk
                .connection()
                .query_row("SELECT id FROM wallets WHERE kind='bitstamp'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            received(desk, "extra", &id, "2025-01-01T00:00:00Z", 1_000);
        }),
        ("a later import that left rows out", |desk, _| {
            desk.change("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at) SELECT 'b','w','p',id,'blockpit_csv','later.csv','2030' FROM wallets LIMIT 1");
        }),
        ("a checkpoint of the wallet", |desk, _| {
            desk.change("UPDATE wallets SET config_json=json_set(config_json,'$.synced','now') WHERE kind='bitstamp'");
        }),
    ];
    for (name, change) in changes {
        let desk = fresh_book();
        let path = folder(&desk, &[&trade(1)]);
        let mut session = Session::new(&desk);
        let receipt = session.import_files(json!([path]));
        change(&desk, &mut session);
        let before = desk.tables();
        let refused = session.undo(&receipt["undo"]);
        assert_eq!(refused["error"]["code"], "inbox_undo_unavailable", "{name}");
        assert_eq!(
            refused["error"]["details"]["cause"], "changed_since",
            "{name} {refused}"
        );
        if matches!(name, "a price" | "a note") {
            let details = &refused["error"]["details"];
            assert_eq!(details["transaction_id"], rows(&desk));
            assert_eq!(
                details["blocker"],
                if name == "a price" {
                    "price_edit"
                } else {
                    "transaction_edit"
                }
            );
            assert!(!details.to_string().contains("mine"));
            let tool = session.ask(
                "test.ai_tool",
                &json!({
                    "name":"ui_imports_rollback_plan",
                    "arguments":{"batch":format!("whole:{}",receipt["undo"].as_str().unwrap())},
                    "call_id":"plan","state":{"consented_call_ids":["plan"]}
                }),
            );
            let output = tool["data"]["output"].as_str().unwrap();
            assert!(output.contains("inbox_undo_unavailable"), "{output}");
            assert!(!output.contains("transaction_id") && !output.contains(&rows(&desk)));
        }
        assert_eq!(desk.tables(), before, "{name}");
        session.daemon.exit_cleanly();
    }

    // What the book does by itself is no reason: prices from the cache, and
    // the journals. Nor is another name for the new source.
    let desk = fresh_book();
    add_wallet(&desk, "cold", "Cold", "address");
    books(&desk);
    let before = stored(&desk);
    let path = folder(&desk, &[BTCPAY]);
    let mut session = Session::new(&desk);
    let receipt = session.import_files(json!([path]));
    desk.change(
        "UPDATE transactions SET fiat_rate=1,fiat_value=1,fiat_rate_exact='1',fiat_value_exact='1',
           fiat_price_source='rates_cache',pricing_method='x',pricing_quality='exact'",
    );
    desk.change("UPDATE wallets SET label='Company' WHERE label='BTCPay'");
    books(&desk);
    let done = session.undo(&receipt["undo"]);
    assert_eq!(done["data"]["removed"], 1, "{done}");
    assert_eq!(done["data"]["wallets_removed"], 1, "{done}");
    assert_restored(&desk, &before);
    session.daemon.exit_cleanly();
}

#[test]
fn a_session_undoes_its_imports_newest_first() {
    let desk = fresh_book();
    books(&desk);
    let empty = stored(&desk);
    let path = folder(&desk, &[&stamp_history(&[1])]);
    let mut session = Session::new(&desk);
    let first = session.import_files(json!([path]));
    let after_first = stored(&desk);
    // One more file with something new, and twice a drop without anything.
    let ledger = include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv");
    fs::write(path.join("1"), ledger).unwrap();
    let second = session.import_files(json!([path]));
    for _ in 0..2 {
        let nothing = session.import_files(json!([path]));
        assert_eq!(
            (&nothing["imported"], &nothing["undo"]),
            (&json!(0), &Value::Null)
        );
    }
    let scope = json!({"workspace_id":"w","profile_id":"p"});
    for bad in [
        json!({"undo":second["undo"],"expected_scope":scope}),
        json!({"undo":second["undo"],"confirm":"yes","expected_scope":scope}),
        json!({"undo":second["undo"],"confirm":true,"path":"x","expected_scope":scope}),
        json!({"confirm":true,"expected_scope":scope}),
    ] {
        assert_eq!(session.ask(UNDO, &bad)["error"]["code"], "validation");
    }
    let other = json!({"workspace_id":"w","profile_id":"other"});
    let args = json!({"undo":second["undo"],"confirm":true,"expected_scope":other});
    assert_eq!(session.ask(UNDO, &args)["kind"], "error");
    // The older one waits for the newer one.
    let early = session.undo(&first["undo"]);
    assert_eq!(
        early["error"]["details"]["cause"], "changed_since",
        "{early}"
    );
    assert_eq!(early["error"]["details"]["blocker"], "newer_import");
    let done = session.undo(&second["undo"]);
    assert_eq!(done["data"]["removed"], 2, "{done}");
    assert_restored(&desk, &after_first);
    let again = session.undo(&second["undo"]);
    assert_eq!(again["error"]["details"]["cause"], "expired", "{again}");
    let done = session.undo(&first["undo"]);
    assert_eq!(done["data"]["removed"], 1, "{done}");
    assert_restored(&desk, &empty);
    // A restart expires quick Undo. The saved receipt requires a preview.
    let last = session.import_files(json!([path]));
    session.daemon.exit_cleanly();
    let mut another = Session::new(&desk);
    let refused = another.undo(&last["undo"]);
    assert_eq!(refused["error"]["details"]["cause"], "expired", "{refused}");
    let list = another.ask("ui.imports.list", &json!({"history":true}));
    let name = &list["data"]["history"][0]["id"];
    assert_eq!(name, &format!("whole:{}", last["undo"].as_str().unwrap()));
    let preview = another.ask("ui.imports.rollback", &json!({"batch":name,"dry_run":true}));
    assert_eq!(preview["data"]["transactions_to_delete"], 2, "{preview}");
    let done = another.ask(
        "ui.imports.rollback",
        &json!({
            "batch":name, "confirm":"DELETE", "plan_digest":preview["data"]["plan_digest"],
            "expected_scope":scope
        }),
    );
    assert_eq!(done["data"]["applied"], true, "{done}");
    another.daemon.exit_cleanly();
    assert_restored(&desk, &empty);
    assert!(desk.tables()["import_history_changes"].is_empty());
}

#[test]
fn a_held_row_waits_in_the_review_queue_until_it_is_answered() {
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-01T10:00:00Z,BTC,IN,0.03,0,\n2024-01-02T10:00:00Z,BTC,IN,0.04,0,\n2024-01-03T10:00:00Z,BTC,IN,0.05,0,\n";
    let desk = fresh_book();
    let path = folder(&desk, &[&stamp_history(&[1, 2, 3]), ledger, COINFINITY]);
    let receipt = import(&desk, json!([path]), json!([]));
    let held: u64 = (receipt["items"].as_array().unwrap().iter())
        .map(|item| item["held"].as_u64().unwrap_or(0))
        .sum();
    assert_eq!(held, 4, "{receipt}");
    let queue = || {
        let args = json!({"quick":"review_queue","limit":50});
        let listed = ask(&desk, "ui.transactions.list", &args);
        let mut rows: Vec<String> = listed["data"]["txs"]
            .as_array()
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .filter(|row| row["reviewStatus"] == "review")
            .inspect(|row| assert_eq!(row["excluded"], true, "{row}"))
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect();
        rows.sort();
        rows
    };
    let mut open = waiting(&desk);
    open.sort();
    assert_eq!(queue(), open);
    assert_eq!(open.len(), 4);
    // Taken or left out, in the app or on the command line, it is answered.
    include(&desk, &open[..1], true);
    include(&desk, &open[1..2], false);
    for (command, id) in [("include", &open[2]), ("exclude", &open[3])] {
        let done = desk
            .command(&["metadata", command, "--transaction", id])
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    }
    assert_eq!(queue(), Vec::<String>::new());
    let counts: i64 = desk
        .connection()
        .query_row(
            &format!(
                "SELECT group_concat(excluded,'') FROM (SELECT excluded FROM transactions
                 WHERE id IN ('{}') ORDER BY id)",
                open.join("','")
            ),
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(counts, 101);
}

#[test]
fn a_decimal_comma_never_multiplies_an_amount() {
    // Each export with its bitcoin amount, retyped the way a German
    // spreadsheet saves it, with semicolons and with tabs.
    let cases = [
        (STRIKE, "0.001", "Strike"),
        (RIVER, "0.002", "River"),
        (TWENTYONE, "0.002", "21bitcoin"),
        (PHOENIX, "100000000", "Phoenix"),
        (POCKET, "0.00199", "Pocket"),
        (COINFINITY, "0.002", "Coinfinity"),
        (DIVIDEND, "0.002", "Binance"),
        (BITSTAMP, "0.02000000", "Bitstamp"),
        (BLOCKPIT, "0.02", "Blockpit"),
        (COINTRACKING, "0.01", "CoinTracking"),
        (
            include_str!("../../../docs/exchanges/samples/binance/history.csv"),
            "0.0025",
            "Binance",
        ),
        (
            include_str!("../../../docs/exchanges/samples/bitvavo/transactions.csv"),
            "0.01",
            "Bitvavo",
        ),
        (
            include_str!("../../../docs/exchanges/samples/bitfinex/deposit.csv"),
            "0.05",
            "Bitfinex",
        ),
        (
            include_str!("../../../docs/exchanges/samples/ledger-live/operations.csv"),
            "0.023",
            "Ledger",
        ),
        (
            include_str!("../../../docs/exchanges/samples/bitcoinde/transactions.csv"),
            "0.01000000",
            "Bitcoin.de",
        ),
        (BITPANDA, "0.00500000", "Bitpanda"),
        (COINOS, "0", "coinos"),
    ];
    std::thread::scope(|scope| {
        for (export, amount, name) in cases {
            scope.spawn(move || {
                let desk = fresh_book();
                let path = folder(&desk, &[""]);
                let largest = |desk: &Desk| -> i64 {
                    let sql = "SELECT COALESCE(max(max(amount,fee)),0) FROM transactions";
                    desk.connection().query_row(sql, [], |r| r.get(0)).unwrap()
                };
                fs::write(path.join("1"), export).unwrap();
                import(&desk, json!([path]), json!([]));
                let right = largest(&desk);
                assert!(right > 0, "{name}");
                let comma = amount.replace('.', ",");
                for delimiter in [";", "\t"] {
                    let desk = fresh_book();
                    let retyped = if export.contains(';') && !export.contains(",") {
                        export.replace(amount, &comma).replace(';', delimiter)
                    } else {
                        export.replace(',', delimiter).replace(amount, &comma)
                    };
                    let path = folder(&desk, &[&retyped]);
                    let (plan, args) = folder_plan(&desk, &path);
                    // Refused for its commas, it goes to the column match,
                    // which reads them right or leaves the row open.
                    for decision in plan["decisions"].as_array().unwrap() {
                        assert_eq!(decision["need"], "columns", "{name} {plan}");
                        assert_eq!(decision["detail"]["reason"], "decimal_comma");
                        let digest = &plan["files"][0]["digest"];
                        let file = json!({"paths":[path],"index":1,"digest":digest});
                        let matched = ask(&desk, "ui.wallets.table_match", &json!({"inbox":file}));
                        for row in matched["data"]["booked"].as_array().unwrap() {
                            let amount =
                                row["amount"].as_str().filter(|_| row["status"] == "ready");
                            let btc: f64 = amount.map_or(0.0, |n| n.parse().unwrap());
                            assert!(btc * 1e11 < 10.0 * right as f64, "{name} {row}");
                        }
                    }
                    if args["selected"] != json!([]) {
                        apply_folder(&desk, &args);
                    }
                    let stored = largest(&desk);
                    assert!(
                        stored < 10 * right,
                        "{name} {delimiter:?}: {stored} > {right}"
                    );
                }
            });
        }
    });
}

#[test]
fn overlapping_exports_give_the_same_holdings_in_any_order() {
    let own = stamp_history(&[1, 2, 3]);
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-02T10:00:00Z,BTC,IN,0.02,0,\n2024-01-07T10:00:00Z,BTC,IN,0.05,0,\n";
    let row =
        |day: usize| format!("2024-01-0{day}T10:00:00Z,Bitstamp,Trade,EUR,600,BTC,0.02,,,,{day}");
    let tool = blockpit(&[&row(1), &row(2), &row(3), BUY]);
    let files = [&own[..], ledger, &tool];
    std::thread::scope(|scope| {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            scope.spawn(move || {
                // One after the other, and in one drop.
                let desk = fresh_book();
                for index in order {
                    let path = desk.base_path().join(index.to_string());
                    fs::write(&path, files[index]).unwrap();
                    import(&desk, json!([path]), json!([]));
                }
                assert_eq!(balance(&desk), 12_000_000_000, "{order:?}");
                let desk = fresh_book();
                let path = folder(&desk, &order.map(|index| files[index]));
                import(&desk, json!([path]), json!([]));
                assert_eq!(balance(&desk), 12_000_000_000, "{order:?} in one drop");
                let before = desk.tables();
                let again = import(&desk, json!([path]), json!([]));
                assert_eq!(again["imported"], 0, "{order:?} {again}");
                assert_eq!(desk.tables()["transactions"], before["transactions"]);
            });
        }
    });
}

#[test]
fn undo_also_takes_back_the_transfer_the_journals_linked() {
    let desk = fresh_book();
    let hash = "ab".repeat(32);
    add_wallet(&desk, "node", "Node", "custom");
    received(&desk, "in", "node", "2024-05-01T10:00:05Z", 100_000_000);
    desk.change(&format!(
        "UPDATE transactions SET asset='LBTC',payment_hash='{hash}',payment_hash_source='importer'"
    ));
    // The owner lets the journals link such payments by themselves.
    let rule = [
        "transfers",
        "rules",
        "create",
        "--name",
        "Swaps",
        "--predicate",
    ];
    let done = desk
        .command(&[&rule[..], &["{\"min_confidence\":\"strong\"}"]].concat())
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    books(&desk);
    let before = stored(&desk);
    // The other end of that swap, from the wallet that paid it.
    let sent = PHOENIX
        .replace("lightning_received,100000000", "lightning_sent,-100000000")
        .replace(",,,,\n", &format!(",{hash},,,\n"));
    let path = folder(&desk, &[&sent]);
    let mut session = Session::new(&desk);
    let receipt = session.import_files(json!([path]));
    assert_eq!(receipt["imported"], 1, "{receipt}");
    let count = |table: &str| -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        desk.connection().query_row(&sql, [], |r| r.get(0)).unwrap()
    };
    assert_eq!(receipt["journals"]["auto_pair_applied"], 1, "{receipt}");
    assert_eq!(count("custody_components"), 1);
    let done = session.undo(&receipt["undo"]);
    assert_eq!(done["data"]["removed"], 1, "{done}");
    assert_eq!(count("custody_components"), 0);
    assert_restored(&desk, &before);
    session.daemon.exit_cleanly();
}

/// A CoinTracking export of these rows.
fn cointracking(rows: &[&str]) -> String {
    let header = COINTRACKING.lines().next().unwrap();
    format!("{header}\n{}\n", rows.join("\n"))
}

/// Drops these files one after the other and returns the last receipt.
fn one_by_one(desk: &Desk, files: &[&str]) -> Value {
    let mut receipt = Value::Null;
    for (at, body) in files.iter().enumerate() {
        let path = desk.base_path().join(format!("drop-{at}.csv"));
        fs::write(&path, body).unwrap();
        receipt = import(desk, json!([path]), json!([]));
    }
    receipt
}

/// The counted quantity of one asset in msat.
fn holding(desk: &Desk, asset: &str) -> i64 {
    desk.connection()
        .query_row(
            "SELECT COALESCE(sum(CASE direction WHEN 'inbound' THEN amount ELSE -amount END),0)
             FROM transactions WHERE excluded=0 AND asset=?",
            [asset],
            |r| r.get(0),
        )
        .unwrap()
}

const VAVO_ETH: &str = "Timezone,Date,Time,Type,Currency,Amount,Quote Currency,Quote Price,Received / Paid Currency,Received / Paid Amount,Fee currency,Fee amount,Status,Transaction ID\nUTC,2024-07-09,02:00:00,buy,ETH,1.2345678912,EUR,2500,EUR,-3086.67,EUR,0.25,Completed,a1\n";

#[test]
fn too_many_possible_matches_leave_the_whole_file_for_review() {
    let desk = fresh_book();
    let mut tool = format!("{}\n", COINTRACKING.lines().next().unwrap());
    let mut own = format!("{}\n", BITSTAMP.lines().next().unwrap());
    // 640 distinct purchases on each side, all within the matching window.
    for id in 1..=640 {
        let time = format!("{:02}:{:02}Z", id / 60, id % 60);
        tool.push_str(&format!(
            "Trade,0.02,BTC,600,EUR,,,Bitstamp,,,2024-01-02T11:{time},\n"
        ));
        own.push_str(&format!("{id},Main Account,Market,Buy,2024-01-02T10:{time},0.02,BTC,600,EUR,30000,EUR,0,EUR,{id}\n"));
    }
    one_by_one(&desk, &[&tool]);
    let path = desk.base_path().join("own.csv");
    fs::write(&path, own).unwrap();
    let (plan, _) = chosen_plan(&desk, json!([path]), json!([]));
    assert_eq!(plan["decisions"][0]["need"], "rows");
    assert_eq!(plan["decisions"][0]["detail"]["reason"], "limit");
    assert_eq!(plan["items"], json!([]));
    assert_eq!(holding(&desk, "BTC"), 1_280_000_000_000);
}

#[test]
fn a_tax_tool_first_only_holds_matching_rows_in_its_accounts_time() {
    // Rounded to eight decimals an hour later, under any account name.
    for account in ["Bitvavo", "My exchange", ""] {
        let row =
            format!("Trade,1.23456789,ETH,3086.42,EUR,0.25,EUR,{account},,,2024-07-09T03:00:00Z,");
        for files in [
            [&cointracking(&[&row])[..], VAVO_ETH],
            [VAVO_ETH, &cointracking(&[&row])],
        ] {
            let desk = fresh_book();
            one_by_one(&desk, &files);
            let counted = holding(&desk, "ETH");
            assert!(
                (counted - 123_456_789_000).abs() < 1000,
                "{account} {counted}"
            );
        }
    }
    // Only the January 5 purchase has a counterpart. Even inside the
    // covered period, both missing purchases count without a decision.
    let tool = cointracking(&[
        "Trade,0.01,BTC,400,EUR,2,EUR,Bitstamp,,,2024-01-05T10:30:00Z,",
        "Trade,0.03,BTC,900,EUR,2,EUR,Bitstamp,,,2024-01-20T10:30:00Z,",
    ]);
    let own =
        stamp_history(&[1, 5, 12, 19, 28]).replace("01-05T10:00:00Z,0.02", "01-05T10:00:00Z,0.01");
    let own = own.replace("0.01000000,BTC,600.00", "0.01000000,BTC,300.00");
    for overlap in [Value::Null, json!("import")] {
        let desk = fresh_book();
        one_by_one(&desk, &[&tool]);
        let path = desk.base_path().join("own.csv");
        fs::write(&path, &own).unwrap();
        let choice = json!([{"index":1,"overlap":overlap}]);
        let receipt = import(&desk, json!([path]), choice);
        assert_eq!(receipt["items"][0]["held"], 1, "{receipt}");
        assert_eq!(receipt["items"][0]["held_rows"][0]["reason"], "repeats");
        assert_eq!(balance(&desk), 12_000_000_000, "{receipt}");
    }
}

fn direct_file(desk: &Desk, command: &str, wallet: &str, csv: &str) -> Value {
    let path = desk.base_path().join("direct.csv");
    fs::write(&path, csv).unwrap();
    let result = desk
        .command(&[
            "wallets",
            command,
            "--wallet",
            wallet,
            "--file",
            path.to_str().unwrap(),
        ])
        .env("KASSIBER_NO_EGRESS", "1")
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(result.status.success(), "{reply}");
    reply["data"].clone()
}

#[test]
fn a_full_order_import_keeps_the_evidence_of_an_existing_purchase() {
    let desk = fresh_book();
    let tool = cointracking(&["Trade,0.002,BTC,100,EUR,,,Coinfinity,,,2025-01-02T10:00:00Z,match"]);
    one_by_one(&desk, &[&tool]);
    add_wallet(&desk, "orders", "Orders", "coinfinity");
    let path = desk.base_path().join("orders.csv");
    fs::write(&path, COINFINITY).unwrap();
    let receipt = import_cli(
        &desk,
        &[
            "wallets",
            "import-coinfinity",
            "--mode",
            "full",
            "--wallet",
            "orders",
            "--file",
            path.to_str().unwrap(),
        ],
    );
    assert_eq!(receipt["data"]["imported"], 1, "{receipt}");
    assert_eq!(counted(&desk), (1, 200_000_000));
    let orders: i64 = desk.connection().query_row(
        "SELECT count(*) FROM transactions t JOIN transaction_tags tt ON t.id=tt.transaction_id
         JOIN tags g ON g.id=tt.tag_id WHERE t.wallet_id='orders' AND t.excluded=1 AND g.code LIKE 'coinfinity-%'",
        [],|r|r.get(0)).unwrap();
    assert_eq!(orders, 1, "{receipt}");
}

#[test]
fn direct_strike_purchase_in_two_wallets_counts_once() {
    let desk = fresh_book();
    for id in ["first", "second"] {
        add_wallet(&desk, id, id, "strike");
        direct_file(&desk, "import-strike", id, STRIKE);
        assert_eq!(counted(&desk), (1, 100_000_000));
    }
}

#[test]
fn direct_tax_tool_duplicates_reach_the_queue() {
    let desk = fresh_book();
    add_wallet(&desk, "ct", "Source", "cointracking");
    let row = "Trade,0.01,BTC,200,EUR,,,Cash,,,2023-02-01T10:00:00Z,";
    let receipt = direct_file(
        &desk,
        "import-cointracking",
        "ct",
        &cointracking(&[row, row]),
    );
    assert_eq!(waiting(&desk).len(), 1, "{receipt}");
    assert_eq!(receipt["held_for_review"], 1);
    assert_eq!(counted(&desk), (1, 1_000_000_000));
}

#[test]
fn ambiguous_swap_leaves_its_third_asset_fee_out() {
    let desk = fresh_book();
    let header = "Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp";
    let deposit = format!("{header}\nDeposit,1,ETH,,,,,Account A,2024-01-03 11:00:00 +0000\n");
    let swap =
        format!("{header}\nTrade,1,ETH,2000,USDC,0.01,BNB,Account A,2024-01-03 12:00:00 +0000\n");
    let receipt = one_by_one(&desk, &[&deposit, &swap]);
    assert_eq!(counted(&desk), (1, 100_000_000_000), "{receipt}");
}

#[test]
fn direct_and_smart_exchange_imports_hold_the_same_purchase_and_fill_the_same_gap() {
    for (purchase, pending) in [
        (SHARED.to_owned(), 0),
        (
            SHARED.replace("T10:00", "T10:30").replace(",,,,2", ",,,,"),
            1,
        ),
    ] {
        for smart in [false, true] {
            let desk = fresh_book();
            one_by_one(&desk, &[&blockpit(&[&purchase])]);
            add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
            let csv = stamp_history(&[2, 8]);
            for _ in 0..2 {
                if smart {
                    one_by_one(&desk, &[&csv]);
                } else {
                    direct_file(&desk, "import-bitstamp", "stamp", &csv);
                }
                assert_eq!(counted(&desk), (2, 4_000_000_000), "smart={smart}");
                assert_eq!(waiting(&desk).len(), pending, "smart={smart} {purchase}");
            }
        }
    }
}

#[test]
fn files_preserve_coverage_when_the_tax_tool_included_a_withdrawal_fee() {
    for smart in [false, true] {
        let desk = fresh_book();
        add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
        desk.change("UPDATE wallets SET config_json=json_set(config_json,'$.asset_scope','crypto') WHERE id='stamp'");
        let tool =
            cointracking(&["Withdrawal,,,0.0201,BTC,0.0001,BTC,Bitstamp,,,2024-01-02T10:00:00Z,"]);
        one_by_one(&desk, &[&tool]);
        let header = BITSTAMP.lines().next().unwrap();
        let own = format!("{header}\n42,Main Account,Withdrawal,,2024-01-02T10:00:00Z,0.02,BTC,,,,,0.0001,BTC,\n43,Main Account,Deposit,,2024-01-12T10:00:00Z,1.25,ETH,,,,,,,\n");
        if smart {
            one_by_one(&desk, &[&own]);
        } else {
            let report = direct_file(&desk, "import-bitstamp", "stamp", &own);
            assert_eq!(report["already_in_book"], 1, "{report}");
        }
        assert!(waiting(&desk).is_empty());
        assert_eq!(holding(&desk, "BTC"), -2_010_000_000);
        assert_eq!(holding(&desk, "ETH"), 125_000_000_000);
        let coverage: (i64,i64,i64,String,String) = desk.connection().query_row(
       "SELECT rows_read,rows_inserted,rows_skipped,first_row_at,last_row_at FROM import_batches WHERE wallet_id='stamp'", [],
       |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
        assert_eq!((coverage.0, coverage.1, coverage.2), (2, 1, 1));
        assert!(coverage.3.starts_with("2024-01-02") && coverage.4.starts_with("2024-01-12"));
    }
}

#[test]
fn direct_tax_export_after_the_exchange_only_adds_unrepresented_accounts() {
    let desk = fresh_book();
    add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
    add_wallet(&desk, "tool", "Blockpit", "blockpit");
    direct_file(&desk, "import-bitstamp", "stamp", &stamp_history(&[2]));
    let more = SHARED
        .replace("Bitstamp", "Kraken")
        .replace("01-02T", "01-08T")
        .replace(",,,,2", ",,,,8");
    for _ in 0..2 {
        direct_file(
            &desk,
            "import-blockpit",
            "tool",
            &blockpit(&[SHARED, &more]),
        );
        assert_eq!(counted(&desk), (2, 4_000_000_000));
        assert!(waiting(&desk).is_empty());
    }
}

#[test]
fn a_missing_asset_counts_and_a_fee_inclusive_withdrawal_counts_once() {
    let tool = cointracking(&[
        "Withdrawal,,,0.0201,BTC,0.0001,BTC,Bitstamp,,,2024-01-02T10:00:00Z,",
        "Trade,0.03,BTC,900,EUR,,,Bitstamp,,,2024-01-20T10:30:00Z,",
    ]);
    let header = BITSTAMP.lines().next().unwrap();
    let own = format!("{header}\n42,Main Account,Withdrawal,,2024-01-02T10:00:00Z,0.02,BTC,,,,,0.0001,BTC,\n43,Main Account,Deposit,,2024-01-12T10:00:00Z,1.25,ETH,,,,,,,\n");
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[&tool, &own]);
    assert!(waiting(&desk).is_empty(), "{receipt}");
    assert_eq!(receipt["items"][0]["in_book"], 1, "{receipt}");
    assert_eq!(holding(&desk, "ETH"), 125_000_000_000);
    assert_eq!(holding(&desk, "BTC"), 990_000_000);
    let before = desk.tables()["transactions"].clone();
    let again = one_by_one(&desk, &[&own]);
    assert_eq!(again["imported"], 0, "{again}");
    assert!(waiting(&desk).is_empty());
    assert_eq!(desk.tables()["transactions"], before);

    // The same principal with a conflicting fee must not silently disappear.
    let desk = fresh_book();
    let conflict = own.replace("0.0001,BTC,", "0.0002,BTC,");
    let receipt = one_by_one(&desk, &[&tool, &conflict]);
    assert_eq!(waiting(&desk).len(), 1, "{receipt}");
    assert_eq!(holding(&desk, "ETH"), 125_000_000_000);
    assert_eq!(holding(&desk, "BTC"), 990_000_000);
}

#[test]
fn an_unmatched_swap_inside_a_tax_tools_period_counts_as_a_whole() {
    let bn = "User_ID,UTC_Time,Account,Operation,Coin,Change,Remark\n1,2021-02-02 10:00:00,Spot,Transaction Spend,ETH,-2.123456789,\n1,2021-02-02 10:00:00,Spot,Transaction Buy,BTC,0.1,\n1,2021-01-02 10:00:00,Spot,Deposit,ETH,5.123456789,\n1,2021-01-20 10:00:00,Spot,Transaction Spend,ETH,-1,\n1,2021-01-20 10:00:00,Spot,Transaction Buy,BTC,0.04,\n";
    let tool = cointracking(&[
        "Deposit,5.12345679,ETH,,,,,Binance,,,2021-01-02T11:00:00Z,",
        "Trade,0.1,BTC,2.12345679,ETH,,,Binance,,,2021-02-02T11:00:00Z,",
    ]);
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[&tool, bn]);
    let item = &receipt["items"][0];
    // The rounded swap is the tool's. The other swap is missing from it.
    assert_eq!(
        (&item["in_book"], &item["held"]),
        (&json!(2), &json!(1)),
        "{receipt}"
    );
    assert_eq!(item["left_out"], json!([]));
    assert_eq!(holding(&desk, "BTC"), 14_000_000_000);
    assert_eq!(holding(&desk, "ETH"), 200_000_000_000);
}

#[test]
fn a_tax_tool_with_another_clock_repeats_none_of_its_rows() {
    let rows = |hour: usize, note: &str| {
        cointracking(&[
            &format!("Deposit,1.5,BTC,,,,,Wallet A,,{note},2021-01-01T{hour}:00:00Z,"),
            &format!("Trade,0.01,BTC,200,EUR,,,Cash,,{note},2023-02-01T{hour}:00:00Z,"),
            &format!("Deposit,2,ETH,,,,,Wallet A,,,2023-02-02T{hour}:00:00Z,"),
            &format!("Trade,0.05,BTC,1,ETH,,,Wallet A,,,2023-02-03T{hour}:00:00Z,"),
            &format!("Withdrawal,,,0.5,BTC,,,Wallet A,,{note},2024-01-01T{hour}:00:00Z,"),
        ])
    };
    for (hour, note) in [(11, ""), (12, "my note")] {
        for one_drop in [false, true] {
            let desk = fresh_book();
            let (before, after) = (rows(10, ""), rows(hour, note));
            if one_drop {
                let path = folder(&desk, &[&before, &after]);
                import(&desk, json!([path]), json!([]));
            } else {
                one_by_one(&desk, &[&before, &after]);
            }
            assert_eq!(balance(&desk), 106_000_000_000, "{hour} {one_drop}");
            assert_eq!(holding(&desk, "ETH"), 100_000_000_000);
        }
    }
    // One withdrawal a year is no shifted one.
    let desk = fresh_book();
    let yearly = |year: &str| {
        rows(10, "")
            .replace("2024-", year)
            .replace("2023-", "2019-")
    };
    one_by_one(&desk, &[&yearly("2024-")]);
    let next = cointracking(&["Withdrawal,,,0.5,BTC,,,Wallet A,,,2025-01-01T10:00:00Z,"]);
    one_by_one(&desk, &[&next]);
    assert_eq!(balance(&desk), 56_000_000_000);
}

/// What the reports say the book holds and what it cost.
fn sheet(desk: &Desk) -> Vec<(String, f64, f64)> {
    let run = |args: &[&str]| {
        let output = desk.command(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    run(&["journals", "process"]);
    let rows = run(&["reports", "balance-sheet"]);
    let row = |row: &Value| {
        let number = |key: &str| row[key].as_f64().unwrap();
        let asset = row["asset"].as_str().unwrap().to_owned();
        (asset, number("quantity"), number("cost_basis"))
    };
    rows["data"].as_array().unwrap().iter().map(row).collect()
}

#[test]
fn counting_a_held_row_sets_the_one_it_repeats_aside() {
    let tool = cointracking(&["Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-02T11:00:00Z,"]);
    let desk = fresh_book();
    one_by_one(&desk, &[&tool, BITSTAMP]);
    let held = waiting(&desk);
    assert_eq!(held.len(), 1);
    assert_eq!(sheet(&desk), [("BTC".into(), 0.02, 590.0)]);
    let update = |args: Value| ask(&desk, "ui.transactions.metadata.update", &args);
    let excluded = |id: &str| -> bool {
        let sql = "SELECT excluded FROM transactions WHERE id=?";
        desk.connection()
            .query_row(sql, [id], |r| r.get(0))
            .unwrap()
    };
    let done = update(json!({"transaction":held[0],"excluded":false}));
    let other = done["data"]["set_aside"].as_str().unwrap().to_owned();
    assert!(excluded(&other) && !excluded(&held[0]), "{done}");
    assert_eq!(sheet(&desk), [("BTC".into(), 0.02, 600.0)]);
    let refused = import_cli(
        &desk,
        &["wallets", "delete", "--wallet", "Bitstamp", "--cascade"],
    );
    assert_eq!(refused["error"]["code"], "conflict", "{refused}");
    assert!(excluded(&other) && !excluded(&held[0]));
    // Neither file brings the other version back.
    one_by_one(&desk, &[&tool, BITSTAMP]);
    assert_eq!(balance(&desk), 2_000_000_000);

    // Taking the answer back counts the tool's row again, and so does
    // excluding the row by hand.
    let history = ask(
        &desk,
        "ui.transactions.history",
        &json!({"transaction":held[0]}),
    );
    let event = history["data"]["events"][0]["id"].clone();
    let undo = json!({"transaction":held[0],"event":event,"require_current":true,
        "expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let undone = ask(&desk, "ui.transactions.history.revert", &undo);
    assert_eq!(undone["data"]["counts_again"], json!(other), "{undone}");
    assert!(!excluded(&other) && excluded(&held[0]), "{undone}");
    assert_eq!(sheet(&desk), [("BTC".into(), 0.02, 590.0)]);
    update(json!({"transaction":held[0],"excluded":false}));
    let done = update(json!({"transaction":held[0],"excluded":true}));
    assert_eq!(done["data"]["counts_again"], json!(other), "{done}");
    // Counting the one again sets the other aside, whichever it is.
    update(json!({"transaction":held[0],"excluded":false}));
    let done = update(json!({"transaction":other,"excluded":false}));
    assert_eq!(done["data"]["set_aside"], json!(held[0]), "{done}");
    assert_eq!(balance(&desk), 2_000_000_000);
}

#[test]
fn a_held_row_that_could_repeat_several_says_so() {
    let row =
        |hour: usize| format!("Trade,0.02,BTC,600,EUR,,,Bitstamp,,,2024-01-02T{hour}:00:00Z,");
    let desk = fresh_book();
    one_by_one(&desk, &[&cointracking(&[&row(11), &row(15)]), BITSTAMP]);
    let held = waiting(&desk);
    let include = json!({"transaction":held[0],"excluded":false});
    let refused = ask(&desk, "ui.transactions.metadata.update", &include);
    assert_eq!(refused["error"]["code"], "held_row_unclear", "{refused}");
    let others = refused["error"]["details"]["transactions"]
        .as_array()
        .unwrap();
    assert_eq!(others.len(), 2, "{refused}");
    assert_eq!(
        (waiting(&desk), balance(&desk)),
        (held.clone(), 4_000_000_000)
    );
    // Saying which it was settles it.
    let which = json!({"transaction":others[1],"excluded":true});
    ask(&desk, "ui.transactions.metadata.update", &which);
    let done = ask(&desk, "ui.transactions.metadata.update", &include);
    assert_eq!(done["data"]["excluded"], false, "{done}");
    assert_eq!(balance(&desk), 4_000_000_000);
}

#[test]
fn alike_trades_at_two_exchanges_are_two_trades() {
    let strike = "Reference,Date & Time (UTC),Transaction Type,Amount EUR,Fee EUR,Amount BTC,Fee BTC,BTC Price,Destination,Description,Transaction Hash,Note\ns1,1/2/2024 10:00,Purchase,-601,1,0.02,,30000,,,,\n";
    let river = "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency,Tag\n2024-01-02 10:00:00,600,EUR,0.02,BTC,1,EUR,Buy\n";
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-02T10:00:00Z,BTC,IN,0.02,0,\n";
    for files in [[BITSTAMP, strike], [strike, river], [river, BITSTAMP]] {
        let desk = fresh_book();
        let path = folder(&desk, &files);
        let receipt = import(&desk, json!([path]), json!([]));
        assert_eq!(balance(&desk), 4_000_000_000, "{receipt}");
    }
    // A wallet's own history at that very moment may show the same coins: it
    // is stored where the user sees it, never dropped.
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[BITSTAMP, ledger]);
    assert_eq!(receipt["items"][0]["held"], 1, "{receipt}");
    assert_eq!(balance(&desk), 2_000_000_000);
}

#[test]
fn the_same_drop_makes_the_same_plan_every_time() {
    let desk = fresh_book();
    let tool = blockpit(&[
        &SHARED.replace("T10:", "T11:"),
        "2024-03-02T11:00:00Z,Kraken,Trade,EUR,600,BTC,0.03,,,,kk",
    ]);
    let second = cointracking(&[
        "Trade,0.02,BTC,600,EUR,,,Bitstamp,,,2024-01-02T12:00:00Z,",
        "Trade,0.03,BTC,600,EUR,,,Kraken,,,2024-03-02T12:00:00Z,",
    ]);
    let path = folder(&desk, &[BITSTAMP, &tool, &second]);
    let mut session = Session::new(&desk);
    let mut ask = |kind: &str, args: &Value| session.ask(kind, args);
    let (first, args) = plan_by(&mut ask, json!([path]), json!([]));
    for _ in 0..12 {
        let (again, _) = plan_by(&mut ask, json!([path]), json!([]));
        assert_eq!(again["items"], first["items"]);
        assert_eq!(again["token"], first["token"]);
    }
    let receipt = ask(APPLY, &args);
    assert_eq!(receipt["data"]["imported"], 2, "{receipt}");
    session.daemon.exit_cleanly();
}

#[test]
fn an_import_wallets_kind_is_no_account_name() {
    let desk = fresh_book();
    let tool = "2022-02-01T10:00:00Z,Custom,Trade,EUR,200,BTC,0.01,,,,";
    one_by_one(
        &desk,
        &[&BTCPAY.replace("0.002,", "0.1,"), &blockpit(&[tool])],
    );
    assert_eq!(balance(&desk), 11_000_000_000);
}

#[test]
fn a_confirmation_lists_the_rows_it_held_with_what_they_are_like() {
    let desk = fresh_book();
    let tool = cointracking(&[
        "Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-02T11:00:00Z,",
        "Trade,0.05,BTC,590,EUR,,,Bitstamp,,,2024-01-20T11:00:00Z,",
    ]);
    let receipt = one_by_one(&desk, &[&tool, &stamp_history(&[2, 9])]);
    let item = &receipt["items"][0];
    let ids = waiting(&desk);
    let row = |id: &str, day: &str, reason: &str, other: Value| {
        json!({"transaction_id":id,"date":format!("2024-01-{day}T10:00:00Z"),"direction":"inbound",
            "amount":"0.02","asset":"BTC","reason":reason,"other":other})
    };
    let other = json!({"label":"CoinTracking","date":"2024-01-02T11:00:00Z","direction":"inbound",
        "amount":"0.02","asset":"BTC"});
    assert_eq!(ids.len(), 1);
    let rows = json!([row(&ids[0], "02", "repeats", other)]);
    assert_eq!((&item["held"], &item["held_rows"]), (&json!(1), &rows));
    assert_eq!(balance(&desk), 9_000_000_000);

    // Another amount at the very same moment.
    let ledger = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-02T10:00:00Z,BTC,IN,0.03,0,\n";
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[BITSTAMP, ledger]);
    let held = &receipt["items"][0]["held_rows"][0];
    assert_eq!(held["reason"], "other_amount", "{receipt}");
    assert_eq!(held["other"]["label"], "Bitstamp", "{receipt}");
    // That row is no version of this one: both count once it is taken.
    include(&desk, &waiting(&desk), true);
    assert_eq!(balance(&desk), 5_000_000_000);

    // A long list is cut, its count is not.
    let time = |hour: usize, at: usize| format!("{hour}:{at:02}:00Z");
    let days: Vec<String> = (0..60)
        .map(|at| {
            let time = time(11, at);
            format!("Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-02T{time},")
        })
        .collect();
    let rows: Vec<&str> = days.iter().map(String::as_str).collect();
    let (header, stamp) = BITSTAMP.trim_end().split_once('\n').unwrap();
    let own: Vec<String> = (0..60)
        .map(|at| {
            stamp
                .replace("2,Main", &format!("{},Main", at + 2))
                .replace("10:00:00Z", &time(10, at))
                .replace("9001", &format!("91{at}"))
        })
        .collect();
    let desk = fresh_book();
    let own = format!("{header}\n{}\n", own.join("\n"));
    let receipt = one_by_one(&desk, &[&cointracking(&rows), &own]);
    let item = &receipt["items"][0];
    assert_eq!(item["held"], 60, "{receipt}");
    assert_eq!(item["held_rows"].as_array().unwrap().len(), 50);
}

#[test]
fn a_file_goes_in_without_its_unreadable_rows_only_when_asked() {
    let good = stamp_history(&[2, 5]);
    let wrong = |cell: &str| {
        stamp_history(&[7])
            .lines()
            .nth(1)
            .unwrap()
            .replace("2024-01-07T10:00:00Z", cell)
    };
    let short = "8,Main Account,Market,Buy";
    let body = format!(
        "{good}{}\n{short}\n{}\n",
        wrong("2024-13-45"),
        wrong("soon")
    );
    let desk = fresh_book();
    let path = desk.base_path().join("own.csv");
    fs::write(&path, &body).unwrap();
    let (plan, _) = selection_plan(&desk, json!([path]));
    assert_eq!(plan["files"][0]["can_skip"], true, "{plan}");
    assert_eq!(
        (&plan["files"][0]["reason"], &plan["items"]),
        (&json!("review_rows"), &json!([]))
    );

    let skip = json!([{"index":1,"rows":"skip"}]);
    let receipt = import(&desk, json!([path]), skip.clone());
    let item = &receipt["items"][0];
    assert_eq!(item["imported"], 2, "{receipt}");
    assert_eq!(item["left_out"], json!([{"reason":"unreadable","count":3}]));
    // A refresh of that file would stop at those rows.
    assert_eq!(item["save_sync_path"], false);
    assert_eq!(balance(&desk), 4_000_000_000);
    // Corrected, only the missing row is new.
    fs::write(&path, stamp_history(&[2, 5, 7])).unwrap();
    let receipt = import(&desk, json!([path]), json!([]));
    assert_eq!(receipt["imported"], 1, "{receipt}");

    // A tax tool's file the same way.
    let desk = fresh_book();
    let path = desk.base_path().join("tool.csv");
    let tool = cointracking(&[
        "Trade,0.02,BTC,600,EUR,,,Kraken,,,2024-01-02T10:00:00Z,",
        "Trade,x,BTC,600,EUR,,,Kraken,,,2024-01-03T10:00:00Z,",
    ]);
    fs::write(&path, tool).unwrap();
    let receipt = import(&desk, json!([path]), skip.clone());
    assert_eq!(
        receipt["items"][0]["left_out"],
        json!([{"reason":"unreadable","count":1}])
    );
    assert_eq!(balance(&desk), 2_000_000_000);

    // Half a trade is worse than none, so an export that writes one over
    // several rows is not taken in parts.
    let binance = "User_ID,UTC_Time,Account,Operation,Coin,Change,Remark\n1,2021-02-02 10:00:00,Spot,Deposit,BTC,1,\n1,2021-02-03 10:00:00,Spot,Transaction Spend,BTC,-0.1,\n1,2021-02-03 10:00:00,Spot,Transaction Buy,ETH,x,\n";
    let desk = fresh_book();
    let path = desk.base_path().join("own.csv");
    fs::write(&path, binance).unwrap();
    let (plan, _) = chosen_plan(&desk, json!([path]), skip);
    assert_eq!(
        (&plan["files"][0]["reason"], &plan["items"]),
        (&json!("review_rows"), &json!([])),
        "{plan}"
    );
    assert_eq!(plan["files"][0]["can_skip"], Value::Null, "{plan}");
}

#[test]
fn any_readable_table_can_be_matched_by_its_columns() {
    let desk = fresh_book();
    for (body, reason, rows) in [
        ("Kontoauszug Max Muster\nZeitraum 2025\n\nDatum,Typ,Betrag BTC,Wert EUR,Gebühr EUR\n2025-01-02,Kauf,0.01,600,1.2\n", "map_columns", 1),
        ("Report\nMade today\nWhen;What;How much;Note\n2.1.2025;x;0,01;a\n3.1.2025;x;0,01;b\n4.1.2025;y;0,01;c\n5.1.2025;y;0,01;d\n6.1.2025;x;0,01;e\n7.1.2025;x;0,01;f\nSum;;0,06\n", "map_columns", 7),
        ("My bank\nIBAN AT00\n\nBuchungstag;Betrag;Text\n02.01.2025;-600,00;Kraken\n", "review_evidence", 1),
        ("One, two, three\nand, so, on\n", "unknown", 0),
    ] {
        let path = desk.base_path().join("table.csv");
        fs::write(&path, body).unwrap();
        let plan = ask(&desk, PREVIEW, &json!({"paths":[path]}))["data"].clone();
        let file = &plan["files"][0];
        assert_eq!(file["reason"], reason, "{plan}");
        assert_eq!(file["rows"].as_u64().unwrap_or(0), rows, "{plan}");
    }
}

// An earlier transaction keeps its exclusion and reinstatement, including
// when the user had already brought it back before undoing the import.
fn assert_review_undo(desk: &Desk, before: &BTreeMap<String, Vec<String>>, pairs: usize) {
    let after = stored(desk);
    for (table, rows) in &after {
        if matches!(
            table.as_str(),
            "transaction_edit_events" | "transaction_edit_fields"
        ) {
            assert_eq!(rows.len(), before[table].len() + pairs * 2, "{table}");
            assert!(before[table].iter().all(|row| rows.contains(row)));
        } else {
            assert_eq!(rows, &before[table], "{table}");
        }
    }
    let sql = "SELECT e.transaction_id, f.before_value, f.after_value
               FROM transaction_edit_events e JOIN transaction_edit_fields f ON f.event_id=e.id
               JOIN transactions t ON t.id=e.transaction_id
               WHERE f.field='excluded' ORDER BY e.transaction_id,e.rowid";
    let history: Vec<(String, String, String)> = desk
        .connection()
        .prepare(sql)
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(history.len(), pairs * 2);
    for [excluded, restored] in history.as_chunks::<2>().0 {
        assert_eq!(excluded.0, restored.0);
        assert_eq!(
            (excluded.1.as_str(), excluded.2.as_str()),
            ("false", "true")
        );
        assert_eq!(
            (restored.1.as_str(), restored.2.as_str()),
            ("true", "false")
        );
    }
}

#[test]
fn undo_takes_the_answers_about_held_rows_back_too() {
    let tool = cointracking(&[
        "Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-02T11:00:00Z,",
        "Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-05T11:00:00Z,",
        "Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-08T11:00:00Z,",
    ]);
    let answer = |session: &mut Session, id: &str, excluded: bool| {
        let args = json!({"transaction":id,"excluded":excluded});
        let done = session.ask("ui.transactions.metadata.update", &args);
        assert_eq!(done["kind"], "ui.transactions.metadata.update", "{done}");
    };
    let desk = fresh_book();
    one_by_one(&desk, &[&tool]);
    let (before, said) = (stored(&desk), books(&desk));
    let path = desk.base_path().join("own.csv");
    fs::write(&path, stamp_history(&[2, 5, 8])).unwrap();
    let mut session = Session::new(&desk);
    // Counted, left out, and counted and taken back again.
    let receipt = session.import_files(json!([path]));
    let held = waiting(&desk);
    assert_eq!(held.len(), 3, "{receipt}");
    answer(&mut session, &held[0], false);
    answer(&mut session, &held[1], true);
    answer(&mut session, &held[2], false);
    answer(&mut session, &held[2], true);
    assert_eq!(balance(&desk), 6_000_000_000);
    let item = &receipt["items"][0];
    let partial = session.ask(
        "ui.imports.rollback",
        &json!({"batch":item["batch_id"],"dry_run":true}),
    );
    assert_eq!(partial["error"]["code"], "conflict", "{partial}");
    let preview = session.ask(
        "ui.imports.rollback",
        &json!({"batch":format!("whole:{}",receipt["undo"].as_str().unwrap()),"dry_run":true}),
    );
    assert_eq!(preview["data"]["restored"], 1, "{preview}");
    assert_eq!(
        preview["data"]["also_removed"]["review_answers"], 3,
        "{preview}"
    );
    let done = session.undo(&receipt["undo"]);
    assert_eq!(done["data"]["removed"], 3, "{done}");
    assert_eq!(done["data"]["restored"], 1, "{done}");
    assert_eq!(done["data"]["also_removed"]["review_answers"], 3, "{done}");
    assert_review_undo(&desk, &before, 2);
    assert_eq!(books(&desk), said);

    // Any other edit of a held row, or of the one it set aside, still stands
    // in the way.
    let receipt = session.import_files(json!([path]));
    let held = waiting(&desk);
    answer(&mut session, &held[0], false);
    let note = json!({"transaction":held[0],"note":"mine"});
    session.ask("ui.transactions.metadata.update", &note);
    let now = desk.tables();
    let refused = session.undo(&receipt["undo"]);
    assert_eq!(refused["error"]["details"]["cause"], "changed_since");
    assert_eq!(desk.tables(), now);
    session.daemon.exit_cleanly();
}

#[test]
fn undo_preserves_a_manual_exclusion_between_two_answers() {
    let desk = fresh_book();
    let tool = cointracking(&["Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-02T11:00:00Z,"]);
    one_by_one(&desk, &[&tool]);
    let mut session = Session::new(&desk);
    let receipt = drop_in(&desk, &mut session, "own.csv", BITSTAMP);
    let held = waiting(&desk);
    let include = json!({"transaction":held[0],"excluded":false});
    let first = say(&mut session, include.clone());
    let other = first["data"]["set_aside"].as_str().unwrap();
    say(&mut session, json!({"transaction":held[0],"excluded":true}));
    assert_eq!(balance(&desk), 2_000_000_000);
    say(&mut session, json!({"transaction":other,"excluded":true}));
    assert_eq!(balance(&desk), 0);
    let second = say(&mut session, include);
    assert_eq!(second["data"]["set_aside"], other, "{second}");
    let undone = session.undo(&receipt["undo"]);
    assert_eq!(undone["data"]["removed"], 1, "{undone}");
    assert_eq!(balance(&desk), 0);
    session.daemon.exit_cleanly();
}

#[test]
fn the_same_files_again_update_nothing() {
    let strike = "Reference,Date & Time (UTC),Transaction Type,Amount EUR,Fee EUR,Amount BTC,Fee BTC,BTC Price,Destination,Description,Transaction Hash,Note\ns1,1/2/2024 10:00,Purchase,-601,1,0.02,,30000,,,,\n";
    let river = "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency,Tag\n2024-01-03 10:00:00,600,EUR,0.02,BTC,1,EUR,Buy\n";
    let desk = fresh_book();
    let path = folder(&desk, &[strike, river, POCKET, COINFINITY, TWENTYONE]);
    let first = import(&desk, json!([path]), json!([]));
    assert!(first["imported"].as_u64().unwrap() > 4, "{first}");
    let before = stored(&desk)["transactions"].clone();
    let again = import(&desk, json!([path]), json!([]));
    let counts = |key: &str| again[key].as_u64().unwrap();
    assert_eq!((counts("imported"), counts("updated")), (0, 0), "{again}");
    assert_eq!(counts("skipped"), first["imported"].as_u64().unwrap());
    assert_eq!(stored(&desk)["transactions"], before);
}

const LEDGER_IN: &str = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-02T10:00:00Z,BTC,IN,0.03,0,\n";
const RIVER_IN: &str = "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency,Tag\n2024-01-02 10:00:00,,,0.03,BTC,,,Interest\n";
const STRIKE_IN: &str = "Reference,Date & Time (UTC),Transaction Type,Amount EUR,Fee EUR,Amount BTC,Fee BTC,BTC Price,Destination,Description,Transaction Hash,Note\ns1,1/2/2024 10:00,Purchase,-901,1,0.03,,30000,,,,\n";

/// Imports one file in a session.
fn drop_in(desk: &Desk, session: &mut Session, name: &str, body: &str) -> Value {
    let path = desk.base_path().join(name);
    fs::write(&path, body).unwrap();
    session.import_files(json!([path]))
}

fn say(session: &mut Session, args: Value) -> Value {
    session.ask("ui.transactions.metadata.update", &args)
}

#[test]
fn a_held_row_finds_the_one_it_repeats_when_it_is_counted() {
    // The ledger's row waits for another reason. The same coins come from a
    // third file later, which counts.
    for both in [false, true] {
        let desk = fresh_book();
        let mut session = Session::new(&desk);
        drop_in(&desk, &mut session, "a.csv", BITSTAMP);
        let empty = stored(&desk);
        let first = drop_in(&desk, &mut session, "b.csv", LEDGER_IN);
        assert_eq!(first["items"][0]["held_rows"][0]["reason"], "other_amount");
        let waits = stored(&desk);
        let later = drop_in(&desk, &mut session, "c.csv", RIVER_IN);
        assert_eq!(balance(&desk), 5_000_000_000, "{later}");
        let held = waiting(&desk);
        let mut answer = json!({"transaction":held[0],"excluded":false});
        if both {
            answer["keep_other"] = json!(true);
        }
        let done = say(&mut session, answer);
        assert_eq!(done["data"]["set_aside"].is_string(), !both, "{done}");
        let counted = if both { 8_000_000_000 } else { 5_000_000_000 };
        assert_eq!(balance(&desk), counted, "{done}");
        // Without the later file the held row still counts, and once its own
        // import goes too nothing is left of the answer.
        let undone = session.undo(&later["undo"]);
        assert_eq!(undone["data"]["removed"], 1, "{undone}");
        assert_eq!(balance(&desk), 5_000_000_000);
        let undone = session.undo(&first["undo"]);
        assert_eq!(undone["data"]["removed"], 1, "{undone}");
        assert_restored(&desk, &empty);
        assert_ne!(empty, waits);
        session.daemon.exit_cleanly();
    }

    // Two exchanges sold that amount at that moment: it could be either.
    let desk = fresh_book();
    let mut session = Session::new(&desk);
    for (at, body) in [BITSTAMP, LEDGER_IN, RIVER_IN, STRIKE_IN]
        .iter()
        .enumerate()
    {
        drop_in(&desk, &mut session, &format!("{at}.csv"), body);
    }
    assert_eq!(balance(&desk), 8_000_000_000);
    let held = waiting(&desk);
    let refused = say(
        &mut session,
        json!({"transaction":held[0],"excluded":false}),
    );
    assert_eq!(refused["error"]["code"], "held_row_unclear", "{refused}");
    assert_eq!(
        (waiting(&desk), balance(&desk)),
        (held.clone(), 8_000_000_000)
    );
    let both = json!({"transaction":held[0],"excluded":false,"keep_other":true});
    let done = say(&mut session, both);
    assert_eq!(done["data"]["excluded"], false, "{done}");
    assert_eq!(balance(&desk), 11_000_000_000);
    session.daemon.exit_cleanly();
}

#[test]
fn both_purchases_count_once_the_user_says_so() {
    let tool = cointracking(&["Trade,0.02,BTC,590,EUR,,,Bitstamp,,,2024-01-02T11:00:00Z,"]);
    let desk = fresh_book();
    one_by_one(&desk, &[&tool]);
    let (before, said) = (stored(&desk), books(&desk));
    let mut session = Session::new(&desk);
    let receipt = drop_in(&desk, &mut session, "own.csv", BITSTAMP);
    let held = waiting(&desk);
    let answer = |session: &mut Session, args: Value| {
        let mut all = json!({"transaction":held[0]});
        all.as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        say(session, all)
    };
    let done = answer(&mut session, json!({"excluded":false,"keep_other":true}));
    assert_eq!(done["data"]["set_aside"], Value::Null, "{done}");
    assert_eq!(sheet(&desk), [("BTC".into(), 0.04, 1190.0)]);
    // Said late, it brings back the row that was set aside.
    answer(&mut session, json!({"excluded":true}));
    let done = answer(&mut session, json!({"excluded":false}));
    let other = done["data"]["set_aside"].clone();
    assert!(other.is_string(), "{done}");
    assert_eq!(balance(&desk), 2_000_000_000);
    let done = answer(&mut session, json!({"excluded":false,"keep_other":true}));
    assert_eq!(done["data"]["counts_again"], other, "{done}");
    assert_eq!(balance(&desk), 4_000_000_000);
    // It says that a row counts, so it needs one that does.
    for args in [
        json!({"keep_other":true}),
        json!({"excluded":true,"keep_other":true}),
    ] {
        let refused = answer(&mut session, args);
        assert_eq!(refused["error"]["code"], "validation", "{refused}");
    }
    let undone = session.undo(&receipt["undo"]);
    assert_eq!(undone["data"]["removed"], 1, "{undone}");
    assert_review_undo(&desk, &before, 1);
    assert_eq!(books(&desk), said);
    session.daemon.exit_cleanly();
}

#[test]
fn one_excluded_row_stands_for_one_held_row() {
    // The tool and the exchange both tell the same two purchases of a day. The
    // user excludes one of the tool's and counts both of the exchange's.
    let row = |hour: usize| format!("Trade,0.02,BTC,600,EUR,,,,,,2024-01-02T{hour}:00:00Z,");
    let desk = fresh_book();
    one_by_one(&desk, &[&cointracking(&[&row(12), &row(13)])]);
    let own = format!(
        "{BITSTAMP}{}",
        BITSTAMP
            .lines()
            .nth(1)
            .unwrap()
            .replace("2,Main", "3,Main")
            .replace("T10:", "T11:")
            .replace("9001", "9002")
    );
    let path = desk.base_path().join("own.csv");
    fs::write(&path, own).unwrap();
    import(&desk, json!([path]), json!([]));
    let held = waiting(&desk);
    assert_eq!((held.len(), balance(&desk)), (2, 4_000_000_000));
    let first: String = desk
        .connection()
        .query_row(
            "SELECT id FROM transactions WHERE excluded=0 ORDER BY occurred_at LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    include(&desk, &[first], false);
    include(&desk, &held, true);
    assert_eq!(balance(&desk), 4_000_000_000);
}

#[test]
fn a_moved_purchase_counts_once_when_it_is_taken() {
    let at = |day: &str| {
        cointracking(&[&format!(
            "Trade,0.02,BTC,600,EUR,,,Kraken,,,2024-01-{day}T10:00:00Z,"
        )])
    };
    let desk = fresh_book();
    one_by_one(&desk, &[&at("02"), &at("22")]);
    let held = waiting(&desk);
    assert_eq!((held.len(), balance(&desk)), (1, 2_000_000_000));
    include(&desk, &held, true);
    assert_eq!(balance(&desk), 2_000_000_000);
}

#[test]
fn undo_takes_back_a_transfer_the_journals_made_of_an_answered_row() {
    let desk = fresh_book();
    let hash = "ab".repeat(32);
    add_wallet(&desk, "node", "Node", "custom");
    received(&desk, "in", "node", "2024-05-01T10:00:05Z", 100_000_000);
    desk.change(&format!(
        "UPDATE transactions SET asset='LBTC',payment_hash='{hash}',payment_hash_source='importer'"
    ));
    let rule = [
        "transfers",
        "rules",
        "create",
        "--name",
        "Swaps",
        "--predicate",
    ];
    let done = desk
        .command(&[&rule[..], &["{\"min_confidence\":\"strong\"}"]].concat())
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    // The tax tool told the payment first, without its hash.
    let sent = PHOENIX
        .replace("lightning_received,100000000", "lightning_sent,-100000000")
        .replace(",,,,\n", &format!(",{hash},,,\n"));
    let tool = cointracking(&["Withdrawal,,,0.001,BTC,,,My phone,,,2024-05-01T11:00:00Z,"]);
    one_by_one(&desk, &[&tool]);
    let (before, said) = (stored(&desk), books(&desk));
    let links = || -> i64 {
        let sql = "SELECT count(*) FROM custody_components";
        desk.connection().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let mut session = Session::new(&desk);
    let receipt = drop_in(&desk, &mut session, "own.csv", &sent);
    let held = waiting(&desk);
    assert_eq!((held.len(), links()), (1, 0), "{receipt}");
    let done = say(
        &mut session,
        json!({"transaction":held[0],"excluded":false}),
    );
    assert!(done["data"]["set_aside"].is_string(), "{done}");
    let run = session.ask("ui.journals.process", &json!({}));
    assert_eq!(links(), 1, "{run}");
    let undone = session.undo(&receipt["undo"]);
    assert_eq!(undone["data"]["removed"], 1, "{undone}");
    assert_eq!(links(), 0);
    assert_review_undo(&desk, &before, 1);
    assert_eq!(books(&desk), said);
    session.daemon.exit_cleanly();
}

#[test]
fn counting_both_equal_rows_survives_reimport_with_both_cost_bases() {
    let row = "Trade,0.01,BTC,200,EUR,,,Kraken,,,2023-02-01T10:00:00Z,";
    let tool = cointracking(&[row; 2]);
    let desk = fresh_book();
    let mut session = Session::new(&desk);
    drop_in(&desk, &mut session, "one.csv", &tool);
    let held = waiting(&desk);
    assert_eq!(held.len(), 1);
    assert_eq!(sheet(&desk), [("BTC".into(), 0.01, 200.0)]);
    let answer = say(
        &mut session,
        json!({"transaction":held[0],"excluded":false,"keep_other":true}),
    );
    assert_eq!(answer["data"]["excluded"], false, "{answer}");
    assert_eq!(answer["data"]["set_aside"], Value::Null, "{answer}");
    assert_eq!(sheet(&desk), [("BTC".into(), 0.02, 400.0)]);
    let again = drop_in(&desk, &mut session, "again.csv", &tool);
    assert_eq!(again["imported"], 0, "{again}");
    assert_eq!(sheet(&desk), [("BTC".into(), 0.02, 400.0)]);
    session.daemon.exit_cleanly();
}

#[test]
fn a_held_purchase_cannot_replace_one_at_another_exchange() {
    let desk = fresh_book();
    let row = "Trade,0.01,BTC,200,EUR,,,Bitstamp,,,2023-02-01T10:00:00Z,";
    let csv = cointracking(&[row, &row.replace("Bitstamp", "Kraken")]);
    one_by_one(&desk, &[&csv]);
    assert_eq!(counted(&desk), (1, 1_000_000_000));
    let held: String = desk
        .connection()
        .query_row("SELECT id FROM transactions WHERE excluded=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    include(&desk, &[held], true);
    assert_eq!(counted(&desk), (2, 2_000_000_000));
}

#[test]
fn of_equal_rows_in_a_tax_tools_export_the_first_counts_and_the_others_wait() {
    let row = "Trade,0.01,BTC,200,EUR,,,Cash,,,2023-02-01T10:00:00Z,";
    let blockpit = |rows: usize| {
        let header = BLOCKPIT.lines().next().unwrap();
        let row = "2023-02-01T10:00:00Z,Cash,Trade,EUR,200,BTC,0.01,,,,";
        format!("{header}\n{}\n", vec![row; rows].join("\n"))
    };
    for (two, three) in [
        (cointracking(&[row; 2]), cointracking(&[row; 3])),
        (blockpit(2), blockpit(3)),
    ] {
        let desk = fresh_book();
        let mut session = Session::new(&desk);
        let empty = stored(&desk);
        let first = drop_in(&desk, &mut session, "a.csv", &two);
        assert_eq!(balance(&desk), 1_000_000_000, "{first}");
        let held = first["items"][0]["held_rows"].as_array().unwrap();
        assert_eq!(held.len(), 1, "{first}");
        assert_eq!(held[0]["reason"], "repeats");
        assert_eq!(held[0]["other"]["amount"], "0.01", "{first}");
        // The same rows again, and one more of them.
        drop_in(&desk, &mut session, "a.csv", &two);
        let more = drop_in(&desk, &mut session, "b.csv", &three);
        assert_eq!(more["items"][0]["held"], 1, "{more}");
        assert_eq!((balance(&desk), waiting(&desk).len()), (1_000_000_000, 2));
        // Both are real, or the one stands for the other.
        let id = held[0]["transaction_id"].clone();
        let both = json!({"transaction":id,"excluded":false,"keep_other":true});
        say(&mut session, both);
        assert_eq!(balance(&desk), 2_000_000_000);
        say(&mut session, json!({"transaction":id,"excluded":true}));
        let done = say(&mut session, json!({"transaction":id,"excluded":false}));
        assert!(done["data"]["set_aside"].is_string(), "{done}");
        assert_eq!(balance(&desk), 1_000_000_000);
        session.undo(&more["undo"]);
        let undone = session.undo(&first["undo"]);
        assert_eq!(undone["data"]["removed"], 2, "{undone}");
        assert_restored(&desk, &empty);
        session.daemon.exit_cleanly();
    }
}

#[test]
fn kraken_ledger_drop_excludes_a_returned_deposit_on_first_import_or_update() {
    let first = "txid,refid,time,type,subtype,aclass,asset,amount,fee,balance\n\
        D1,R1,2024-01-03 10:00:00,deposit,,currency,XXBT,0.02,0,0.02\n";
    let both = format!("{first}D2,R1,2024-01-04 10:00:00,deposit,,currency,XXBT,-0.02,0,0\n");
    for update in [false, true] {
        let desk = fresh_book();
        let path = desk.base_path().join("spot-ledgers.csv");
        if update {
            fs::write(&path, first).unwrap();
            import(&desk, json!([path]), json!([]));
            assert_eq!(counted(&desk), (1, 2_000_000_000));
        }
        fs::write(&path, &both).unwrap();
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(plan["decisions"], json!([]), "{plan}");
        assert_eq!(plan["items"][0]["format"], "kraken_csv", "{plan}");
        let result = apply_folder(&desk, &args);
        assert_eq!(result["kind"], APPLY, "{result}");
        assert_eq!(counted(&desk), (0, 0), "{result}");
        assert_eq!(desk.connection().query_row(
            "SELECT count(*) FROM transactions WHERE excluded=1 AND json_extract(raw_json,'$._kassiber_reversed_by') IS NOT NULL", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
    }
}

#[test]
fn kraken_spot_ledger_imports_execution_and_movement_once() {
    let desk = fresh_book();
    let csv = include_str!("../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let paths = json!([folder(&desk, &[csv]).join("1")]);
    let result = import(&desk, paths.clone(), json!([]));
    assert_eq!(result["imported"], 2, "{result}");
    let conn = desk.connection();
    let purchase: (String, String, i64, String, String) = conn
        .query_row(
            "SELECT kind,asset,amount,fiat_currency,CAST(fiat_value_exact AS TEXT)
         FROM transactions WHERE external_id='kraken:b'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        purchase,
        (
            "buy".into(),
            "BTC".into(),
            100_000_000,
            "EUR".into(),
            "101".into()
        )
    );
    let fee: i64 = conn
        .query_row(
            "SELECT fee FROM transactions WHERE external_id='kraken:c' AND kind='withdrawal'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fee, 10_000_000);
    drop(conn);
    let (again, _) = selection_plan(&desk, paths);
    assert_eq!(again["items"][0]["imported"], 0, "{again}");
    assert_eq!(again["items"][0]["skipped"], 2, "{again}");
    assert_eq!(counted(&desk).0, 2);
}

#[test]
fn kraken_foreign_cash_stays_evidence_until_the_book_has_a_local_price() {
    let desk = fresh_book();
    let csv = "txid,refid,time,type,aclass,asset,amount,fee,balance\n\
        a,order,2025-01-02 12:00:00,trade,currency,USD,-100,1,0\n\
        b,order,2025-01-02 12:00:00,trade,currency,BTC,0.001,0,0.001\n";
    let paths = json!([folder(&desk, &[csv]).join("1")]);
    let result = import(&desk, paths.clone(), json!([]));
    assert_eq!(result["imported"], 1, "{result}");
    let missing: i64 = desk.connection().query_row("SELECT count(*) FROM transactions
        WHERE kind='buy' AND fiat_currency='EUR' AND pricing_quality='missing'
        AND fiat_value IS NULL AND fiat_rate IS NULL AND fiat_value_exact IS NULL AND fiat_rate_exact IS NULL
        AND json_extract(raw_json,'$.cash_leg.asset')='USD'
        AND json_extract(raw_json,'$.cash_leg.amount')='-100'
        AND json_extract(raw_json,'$.cash_leg.fee')='1'", [], |r|r.get(0)).unwrap();
    assert_eq!(missing, 1);
    let (again, _) = selection_plan(&desk, paths);
    assert_eq!(again["items"][0]["skipped"], 1, "{again}");
}

#[test]
fn history_files_book_exact_legs_in_csv_and_workbooks_and_repeat_cleanly() {
    let csv="Type,Buy Quantity,Buy Asset,Buy Value in GBP,Sell Quantity,Sell Asset,Sell Value in GBP,Fee Quantity,Fee Asset,Fee Value in GBP,Wallet,Timestamp,Note\n\
    Trade,0.01,BTC,999,500,EUR,,2,EUR,,Exchange,2024-01-02 12:00:00 +0100,private-note\n\
    Trade,600,EUR,,0.01,BTC,,2,EUR,,Exchange,2024-02-02 10:00:00 +0000,\n\
    Trade,0.5,ETH,,1234,USDC,,0.01,BNB,,Exchange,2024-03-02 10:00:00 +0000,\n\
    Staking-Reward,0.00000000002,ETH,100,,,,,,,Exchange,2024-04-02 10:00:00 +0000,\n";
    for contents in [csv.as_bytes(), trade_workbook(csv).as_slice()] {
        let desk = fresh_book();
        let file = desk.base_path().join("history");
        fs::write(&file, contents).unwrap();
        let (plan, args) = folder_plan(&desk, &file);
        assert_eq!(plan["decisions"], json!([]), "{plan}");
        assert_eq!(plan["items"][0]["format"], "history_bittytax", "{plan}");
        assert_eq!(plan["items"][0]["imported"], 6, "{plan}");
        assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 6);
        let again = import(&desk, json!([file]), json!([]));
        assert_eq!(again["imported"], 0, "{again}");
        let correct:i64=desk.connection().query_row("SELECT count(*) FROM transactions WHERE
            (kind='buy' AND asset='BTC' AND amount=1000000000 AND occurred_at='2024-01-02T11:00:00Z' AND fiat_value_exact='502')
            OR (kind='sell' AND fiat_value_exact='598')
            OR (kind='fee' AND asset='BNB' AND amount=0 AND fee=1000000000)
            OR (kind='swap' AND fiat_value_exact IS NULL)
            OR (kind='staking' AND amount=2 AND fiat_value_exact IS NULL)",[],|r|r.get(0)).unwrap();
        assert_eq!(correct, 6);
    }
}

#[test]
fn history_repair_keeps_the_chosen_clock_through_apply() {
    let mut desk = fresh_book();
    desk.env.insert("TZ".into(), "Nowhere/Known".into());
    let path = desk.base_path().join("revolut.csv");
    fs::write(&path,"Symbol,Type,Quantity,Price,Value,Fees,Date\nBTC,Buy,broken,€20000,€20000,€1,2024-01-03 12:00:00\n").unwrap();
    let preview = ask(&desk, PREVIEW, &json!({"paths":[path]}));
    let digest = &preview["data"]["files"][0]["digest"];
    let (review, _) = chosen_plan(
        &desk,
        json!([path]),
        json!([{"index":1,"timezone":"Europe/Vienna"}]),
    );
    assert_eq!(review["files"][0]["can_repair"], true, "{review}");
    let mut plan = json!({"repair":digest,"timezone":"Europe/Vienna"});
    let inspect = |plan: &Value| {
        ask(
            &desk,
            "ui.wallets.table_match",
            &json!({"source_file":path,"plan":plan}),
        )
    };
    let open = inspect(&plan);
    assert_eq!(open["data"]["repair_row"], 2, "{open}");
    assert_eq!(open["data"]["plan"], plan);
    plan["corrections"] = json!({"digest":digest,"cells":[{"row":2,"column":2,"value":"1"}]});
    let fixed = inspect(&plan);
    assert_eq!(fixed["data"]["counts"]["ready"], 1, "{fixed}");
    let receipt = import(&desk, json!([path]), json!([{"index":1,"columns":plan}]));
    assert_eq!(receipt["imported"], 1, "{receipt}");
    let at: String = desk
        .connection()
        .query_row("SELECT occurred_at FROM transactions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(at, "2024-01-03T11:00:00Z");
}

#[test]
fn history_local_clocks_only_ask_when_needed_and_bind_the_chosen_zone() {
    let rows = "time,status,address,amount,fee,txid\n2024-01-03 12:00:00,OUT,example,-1 BTC,0.001 BTC,winter\n2024-07-03T12:00:00,OUT,example,-2 BTC,0.001 BTC,summer\n2024-07-04T12:00:00+03:00,OUT,example,-3 BTC,0.001 BTC,explicit\n";
    for xlsx in [false, true] {
        let mut desk = fresh_book();
        let path = desk
            .base_path()
            .join(if xlsx { "volt.xlsx" } else { "volt.csv" });
        fs::write(
            &path,
            if xlsx {
                trade_workbook(rows)
            } else {
                rows.as_bytes().to_vec()
            },
        )
        .unwrap();
        let choice = |name| json!([{"index":1,"timezone":name}]);
        desk.env.insert("TZ".into(), "Nowhere/Known".into());
        for choices in [json!([]), choice("Unknown/Zone"), choice("../localtime")] {
            let (plan, _) = chosen_plan(&desk, json!([path]), choices);
            assert_eq!(plan["decisions"][0]["need"], "timezone", "{plan}");
            assert_eq!(plan["items"], json!([]));
        }
        desk.env.insert("TZ".into(), "Europe/Vienna".into());
        let (plan, automatic) = folder_plan(&desk, &path);
        assert_eq!(plan["items"][0]["timezone"], "Europe/Vienna", "{plan}");
        desk.env.insert("TZ".into(), "UTC".into());
        assert_eq!(
            apply_folder(&desk, &automatic)["error"]["details"]["cause"],
            "plan_changed"
        );
        desk.env.insert("TZ".into(), "Nowhere/Known".into());
        let receipt = import(&desk, json!([path]), choice("Europe/Vienna"));
        assert_eq!(receipt["imported"], 3, "{receipt}");
        let stamps = desk
            .connection()
            .prepare("SELECT occurred_at FROM transactions ORDER BY occurred_at")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            stamps,
            [
                "2024-01-03T11:00:00Z",
                "2024-07-03T10:00:00Z",
                "2024-07-04T09:00:00Z"
            ]
        );
        assert_eq!(
            import(&desk, json!([path]), choice("Europe/Vienna"))["imported"],
            0
        );
    }
}

#[test]
fn history_swaps_distinguish_venues_before_matching_equal_legs_and_fees() {
    for (header, id, separate) in [
        ("", "", false),
        (",Tx ID", ",same-id", false),
        ("", "", true),
    ] {
        let desk = fresh_book();
        let first = format!("Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp{header}\nTrade,1,ETH,2000,USDC,0.01,BNB,Account A,2024-01-03 12:00:00 +0000{id}\n");
        let second = first.replace("Account A", "Account B");
        let receipt = if separate {
            one_by_one(&desk, &[&first]);
            let path = desk.base_path().join("second.csv");
            fs::write(&path, &second).unwrap();
            import(&desk, json!([path]), json!([{"index":1,"wallet":"new"}]))
        } else {
            one_by_one(&desk, &[&first, &second])
        };
        assert_eq!(receipt["imported"], 3, "{receipt}");
        assert_eq!(holding(&desk, "ETH"), 200_000_000_000);
        assert_eq!(holding(&desk, "USDC"), -400_000_000_000_000);
        let fees: i64 = desk
            .connection()
            .query_row(
                "SELECT sum(fee) FROM transactions WHERE asset='BNB' AND kind='fee' AND excluded=0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fees, 2_000_000_000);
        assert_eq!(counted(&desk).0, 6);
        assert!(waiting(&desk).is_empty());
        for file in [&second, &first] {
            assert_eq!(one_by_one(&desk, &[file])["imported"], 0);
        }
        assert_eq!(counted(&desk).0, 6);
    }
}

#[test]
fn history_filename_accounts_route_equal_tips_and_both_sides_of_one_transfer() {
    let a = "a".repeat(48);
    let b = "b".repeat(48);
    let transfer=format!("Extrinsic ID,Date,Block,Hash,Symbol,From,To,Value,Result\nexample,2024-01-03,1,hash,DOT,{a},{b},1,true\n");
    let tip="On,From,To,When,Amount in Satoshi,mBTC,Status,Message\nexample,sender,alice,2024-01-03,100000000,1000,Delivered,\n";
    for (name, other, first, second, directions) in [
        (
            "changetip_user=alice.csv".into(),
            "changetip_user=bob.csv".into(),
            tip.to_owned(),
            tip.replace("alice", "bob"),
            1,
        ),
        (
            format!("subscan-{a}.csv"),
            format!("subscan-{b}.csv"),
            transfer.clone(),
            transfer,
            2,
        ),
    ] {
        let desk = fresh_book();
        let paths = [desk.base_path().join(name), desk.base_path().join(other)];
        for (path, csv) in paths.iter().zip([first, second]) {
            fs::write(path, csv).unwrap();
            let receipt = import(&desk, json!([path]), json!([]));
            assert_eq!(receipt["imported"], 1, "{receipt}");
        }
        let counts: (i64, i64, String) = desk
            .connection()
            .query_row(
                "SELECT count(DISTINCT wallet_id),count(DISTINCT direction),
             group_concat(raw_json || counterparty) FROM transactions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((counts.0, counts.1), (2, directions));
        for key in ["alice", "bob", &a, &b] {
            assert!(!counts.2.contains(key));
        }
        assert!(waiting(&desk).is_empty());
        for path in paths.iter().rev() {
            assert_eq!(import(&desk, json!([path]), json!([]))["imported"], 0);
        }
        assert_eq!(counted(&desk).0, 2);
        let together = fresh_book();
        let receipt = import(&together, json!(paths), json!([]));
        assert_eq!(receipt["imported"], 2, "{receipt}");
        assert!(waiting(&together).is_empty());
    }
}

#[test]
fn history_wallets_keep_equal_swaps_and_batch_receipts_separate() {
    for (first, legs) in [
        ("block,date,type,transaction_hash,hnt_amount,hnt_fee,usd_oracle_price,payer,payee\n1,2024-01-03,rewards_v1,same-batch,1,0,2,,private-A\n", 1),
        ("Tx number,Effect,Ticker,Amount fiat (USD),Asset rate (USD),Date,Transaction hash,Affected address/xpub\n1,1,BTC,20000,20000,2024-01-03,same-batch,private-A\n", 1),
        ("timestamp,tx_type,received_amount,received_currency,sent_amount,sent_currency,fee,fee_currency,exchange,wallet_address\n2024-01-03,TRANSFER,1,ATOM,,,,,Wallet,private-A\n", 1),
        ("timestamp,tx_type,received_amount,received_currency,sent_amount,sent_currency,fee,fee_currency,exchange,wallet_address,txid\n2024-01-03,TRANSFER,1,ATOM,,,,,Wallet,private-A,same-batch\n", 1),
        ("Date,Type,Transaction ID,Received Quantity,Received Currency,Sent Quantity,Sent Currency,Fee Amount,Fee Currency,Received Wallet,Sent Wallet\n2024-01-03,RECEIVE,same-batch,1,BTC,,,,,private-A,\n", 1),
        ("Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp\nDeposit,1,BTC,,,,,private-A,2024-01-03 12:00:00 +0000\n", 1),
        ("Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp\nTrade,1,BTC,20000,EUR,,,private-A,2024-01-03 12:00:00 +0000\n", 1),
        ("Date,Type,Sending Wallet,Receiving Wallet,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency\n2024-01-03,trade,private-A,private-A,2000,USDC,1,ETH,0.01,BNB\n", 3),
        ("AccountName,Value,Symbol,Fees,InternalTransfer,TransactionID,Time(ISO8601-UTC)\nprivate-A,1,BTC,0,false,same-batch,2024-01-03T10:00:00Z\n", 1),
    ] {
        let desk = fresh_book();
        let second = first.replace("private-A", "private-B");
        let receipt = one_by_one(&desk, &[first, &second]);
        assert_eq!(receipt["imported"], legs, "{receipt}");
        assert_eq!(counted(&desk).0, legs * 2);
        assert!(waiting(&desk).is_empty());
        for file in [second.as_str(), first] {
            assert_eq!(one_by_one(&desk, &[file])["imported"], 0);
        }
        assert_eq!(counted(&desk).0, legs * 2);
    }
}

#[test]
fn gemini_changed_credit_with_a_missing_output_requires_review() {
    let indexed = "Date,Time (UTC),Type,Symbol,Specification,Liquidity Indicator,Trade ID,Tx Hash,Deposit Tx Output,BTC Amount BTC\n2024-01-03,10:00:00,Credit,BTC,,,,hash,0,1\n";
    let bare = indexed.replace("hash,0,1", "hash,,2");
    let later = bare.replace("10:00:00", "12:00:00");
    for (first, next) in [
        (indexed, &bare[..]),
        (&bare[..], indexed),
        (indexed, &later[..]),
    ] {
        let desk = fresh_book();
        assert_eq!(one_by_one(&desk, &[first])["imported"], 1);
        if next == later {
            desk.change("UPDATE transactions SET kind='income', pricing_external_ref='manual'");
        }
        let before = holding(&desk, "BTC");
        let path = folder(&desk, &[next]);
        let (plan, _) = folder_plan(&desk, &path);
        assert_eq!(plan["review"], json!([1]), "{plan}");
        assert_eq!(plan["decisions"][0]["need"], "overlap");
        let receipt = import(
            &desk,
            json!([path]),
            json!([{"index":1,"overlap":"import"}]),
        );
        assert_eq!(receipt["imported"], 0, "{receipt}");
        assert_eq!(holding(&desk, "BTC"), before);
    }
}

#[test]
fn gemini_deposits_distinguish_outputs_across_exports() {
    let first = "Date,Time (UTC),Type,Symbol,Specification,Liquidity Indicator,Trade ID,Tx Hash,Deposit Tx Output,BTC Amount BTC\n2024-01-03,10:00:00,Credit,BTC,,,,hash,0,1\n";
    let second = first.replace("hash,0,", "hash,1,");
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[first, &second]);
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert!(waiting(&desk).is_empty());
    assert_eq!(counted(&desk).0, 2);
    for file in [second.as_str(), first] {
        assert_eq!(one_by_one(&desk, &[file])["imported"], 0);
    }
    assert_eq!(counted(&desk).0, 2);
    let bare = first.replace("hash,0,", "hash,,");
    for pair in [[first, &bare], [&bare, first]] {
        let desk = fresh_book();
        let receipt = one_by_one(&desk, &pair);
        assert_eq!(receipt["imported"], 0, "{receipt}");
        assert_eq!(counted(&desk).0, 1);
        let other = bare.replace("hash,,", "other,,");
        let receipt = one_by_one(&desk, &[&other]);
        assert_eq!(receipt["imported"], 1, "{receipt}");
        assert_eq!(counted(&desk).0, 2);
    }
}

#[test]
fn simultaneous_coinbase_pro_fills_keep_distinct_trade_ids() {
    let first = include_str!("../../../docs/exchanges/samples/coinbasepro/coinbasepro-buy.csv");
    let second = first.replace("example", "second");
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[first, &second]);
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert!(waiting(&desk).is_empty());
    assert_eq!(one_by_one(&desk, &[&second, first])["imported"], 0);
    assert_eq!(counted(&desk).0, 2);
}

#[test]
fn poloniex_withdrawals_keep_distinct_completed_hashes_across_exports() {
    let first = include_str!("../../../docs/exchanges/samples/poloniex/poloniex-withdrawal.csv");
    let second = first.replace("example", "second");
    let desk = fresh_book();
    let receipt = one_by_one(&desk, &[first, &second]);
    assert_eq!(receipt["imported"], 1, "{receipt}");
    let both = format!("{}\n{}\n", second.trim_end(), first.lines().nth(1).unwrap());
    for file in [both.as_str(), first, second.as_str()] {
        let receipt = one_by_one(&desk, &[file]);
        assert_eq!(receipt["imported"], 0, "{receipt}");
        assert!(waiting(&desk).is_empty());
    }
    assert_eq!(counted(&desk), (2, 200_000_000_000));
    assert_eq!(holding(&desk, "BTC"), -200_000_000_000);
}

#[test]
fn coinmetro_deposits_with_distinct_hashes_survive_partial_replays() {
    let first = include_str!("../../../docs/exchanges/samples/coinmetro/coinmetro-deposit.csv");
    let second = first.replace("example", "second");
    let desk = fresh_book();
    let initial = one_by_one(&desk, &[first]);
    let wallet = &initial["items"][0]["wallet_id"];
    assert!(wallet.is_string(), "{initial}");
    let path = desk.base_path().join("more.csv");
    let choice = json!([{"index":1,"wallet":wallet}]);
    // Pricing may later cite another source. It cannot change the payment ID.
    desk.change("UPDATE transactions SET pricing_external_ref='second'");
    fs::write(&path, &second).unwrap();
    let receipt = import(&desk, json!([path]), choice.clone());
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert!(waiting(&desk).is_empty());
    let both = format!("{}\n{}\n", first.trim_end(), second.lines().nth(1).unwrap());
    for file in [both.as_str(), second.as_str(), first] {
        fs::write(&path, file).unwrap();
        let receipt = import(&desk, json!([path]), choice.clone());
        assert_eq!(receipt["imported"], 0, "{receipt}");
        assert!(waiting(&desk).is_empty());
    }
    assert_eq!(counted(&desk).0, 2);
    assert_eq!(holding(&desk, "BTC"), 200_000_000_000);
}

#[test]
fn poloniex_orders_distinguish_equal_trades_and_allow_multiple_fills() {
    let desk = fresh_book();
    let first = include_str!("../../../docs/exchanges/samples/poloniex/poloniex-buy.csv");
    let second = first.replace("example", "other");
    let more = second.lines().nth(1).unwrap().replace("01-03", "01-04");
    let both = format!("{}\n{more}\n", second.trim_end());
    assert_eq!(one_by_one(&desk, &[first, &second])["imported"], 1);
    let receipt = one_by_one(&desk, &[&both]);
    assert_eq!(receipt["imported"], 1, "{receipt}");
    assert_eq!(one_by_one(&desk, &[&both])["imported"], 0);
    assert_eq!(counted(&desk).0, 3);
}

#[test]
fn a_corrected_history_swap_requires_review_even_if_both_amounts_changed() {
    let desk = fresh_book();
    let first = "tradeCreatedAt,id,symbol,side,price,size,funds,fee,liquidity,feeCurrency\n2024-01-03 12:00:00,fill-1,ETH-USDC,sell,2000,1,2000,0,taker,USDC\n";
    assert_eq!(one_by_one(&desk, &[first])["imported"], 2);
    assert_eq!(one_by_one(&desk, &[first])["imported"], 0);
    let corrected = first.replace(",1,2000,", ",2,4000,");
    let path = folder(&desk, &[&corrected]);
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1]), "{plan}");
    assert_eq!(counted(&desk).0, 2);
}

#[test]
fn simultaneous_kucoin_orders_have_independent_references() {
    for (pair, charge, legs) in [("ETH-USDC", "KCS", 3), ("BTC-EUR", "EUR", 1)] {
        let desk = fresh_book();
        let first = format!("Filled Time,Order ID,Symbol,Side,Filled Amount,Filled Volume,Fee,Fee Currency,Tax\n2024-01-03 12:00:00,order-1,{pair},SELL,1,2000,0.01,{charge},0\n");
        let second = first.replace("order-1", "order-2");
        let receipt = one_by_one(&desk, &[&first, &second]);
        assert_eq!(receipt["imported"], legs, "{receipt}");
        assert!(waiting(&desk).is_empty());
        assert_eq!(one_by_one(&desk, &[&first, &second])["imported"], 0);
        assert_eq!(counted(&desk).0, legs * 2);
    }
}

#[test]
fn distinct_kucoin_executions_keep_both_swaps_and_third_asset_fees() {
    let desk = fresh_book();
    let first = "Filled Time,Order ID,Symbol,Side,Filled Amount,Filled Volume,Fee,Fee Currency,Tax\n2024-01-03 12:00:00,order-1,ETH-USDC,SELL,1,2000,0.01,KCS,0\n";
    let second = first
        .replace("order-1", "order-2")
        .replace("12:00:00", "13:00:00");
    let receipt = one_by_one(&desk, &[first, &second]);
    assert_eq!(receipt["imported"], 3, "{receipt}");
    assert_eq!(holding(&desk, "ETH"), -200_000_000_000);
    assert_eq!(holding(&desk, "USDC"), 400_000_000_000_000);
    assert_eq!(counted(&desk).0, 6);
    assert!(waiting(&desk).is_empty());
    assert_eq!(one_by_one(&desk, &[&second])["imported"], 0);
    assert_eq!(counted(&desk).0, 6);
    let fees: i64 = desk
        .connection()
        .query_row(
            "SELECT sum(fee) FROM transactions WHERE asset='KCS' AND kind='fee' AND excluded=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fees, 2_000_000_000);
}

#[test]
fn native_history_layouts_import_and_replay_through_the_daemon() {
    let run = |cases: &[history_samples::Sample]| {
        let mut failures = Vec::new();
        for sample in cases {
            let expected = sample.filename;
            let desk = fresh_book();
            if sample.source == "cashapp" {
                // A USD execution belongs in a USD book.
                desk.change("UPDATE profiles SET fiat_currency='USD' WHERE id='p'");
            }
            let path = desk.base_path().join(sample.filename);
            fs::write(&path, sample.csv).unwrap();
            let (plan, args) = folder_plan(&desk, &path);
            let item = &plan["items"][0];
            if item["format"] != format!("history_{}", sample.source)
                || item["imported"] != 1
                || plan["decisions"] != json!([])
            {
                failures.push(format!("{expected} {plan}"));
                continue;
            }
            let receipt = apply_folder(&desk, &args);
            assert_eq!(receipt["data"]["imported"], 1, "{expected} {receipt}");
            let read: (String, String, i64, i64, Option<String>) = desk
                .connection()
                .query_row(
                    "SELECT kind,asset,amount,fee,fiat_value_exact FROM transactions",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .unwrap();
            // The samples use one whole coin. Network fees are additional
            // debits, while fiat fees change the cash consideration.
            let fee = match (sample.source, sample.kind) {
                ("exodus" | "cexio" | "poloniex" | "cryptopia", "withdrawal") => 1_000_000_000,
                ("yoroi", "withdrawal") => 20_000_000_000,
                ("handcash", "withdrawal") => 200_000,
                (
                    "mexc" | "tradeogre" | "robinhood" | "snowtrace" | "mercatox" | "volt"
                    | "trezor" | "electrum",
                    "withdrawal",
                ) => 100_000_000,
                _ => 0,
            };
            let cash = match (sample.source, sample.kind) {
                // Preserve both decimal places from the grouped cash fields.
                ("kinesis", "buy") => Some("20001.00"),
                ("paxful", "buy") => Some("20000.00"),
                (
                    // Blockchain.com already includes the fee in the debit.
                    "easycrypto" | "blockfi" | "bittylicious" | "circle" | "changelly"
                    | "blockchain",
                    "buy",
                ) => Some("20000"),
                (_, "buy") => Some("20001"),
                (_, "sell") => Some("19999"),
                _ => None,
            };
            assert_eq!(
                read,
                (
                    sample.kind.into(),
                    sample.asset.into(),
                    100_000_000_000,
                    fee,
                    cash.map(str::to_owned)
                ),
                "{expected}"
            );
            let again = import(&desk, json!([path]), json!([]));
            assert_eq!(again["imported"], 0, "{expected} {again}");
            assert_eq!(desk.tables()["wallets"].len(), 1);
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    };
    let cases = history_samples::SAMPLES;
    std::thread::scope(|scope| {
        for group in cases.chunks(cases.len().div_ceil(4)) {
            scope.spawn(move || run(group));
        }
    });
}

#[test]
fn history_and_the_native_exchange_file_count_one_deposit_in_either_order() {
    let kraken="txid,refid,time,type,subtype,aclass,asset,amount,fee,balance\nK1,R1,2024-01-03 10:00:00,deposit,,currency,XXBT,0.02,0,0.02\n";
    let report="Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp\nDeposit,0.02,BTC,,,,,Kraken,2024-01-03T10:00:00Z\n";
    for pair in [[kraken, report], [report, kraken]] {
        let desk = fresh_book();
        for (i, csv) in pair.iter().enumerate() {
            let file = desk.base_path().join(format!("{i}.csv"));
            fs::write(&file, csv).unwrap();
            let (plan, args) = folder_plan(&desk, &file);
            assert_eq!(plan["decisions"], json!([]), "{plan}");
            let receipt = apply_folder(&desk, &args);
            assert_eq!(receipt["kind"], APPLY, "{receipt}");
            assert_eq!(counted(&desk), (1, 2_000_000_000), "{plan}");
        }
    }
}

#[test]
fn securities_and_futures_never_offer_a_crypto_mapping() {
    let desk = fresh_book();
    let cases = [
        ("barclays_smart_investor","securities","Investment,Date,Order Status,Account,Buy/Sell,Quantity,Cost/Proceeds\nBTC,2024-01-03,Filled,Main,Buy,1,100"),
        ("cgtcalculator","securities","B/S,Date,Company,Shares,Price,Charges,Tax\nB,2024-01-03,BTC,1,100,0,0"),
        ("interactive_investor","securities","Settlement Date,Date,Symbol,Sedol,ISIN,Quantity,Price,Description,Reference,Debit,Credit,Running Balance\n2024-01-05,2024-01-03,BTC,,,1,100,Buy,abc,100,0,0"),
        ("jupiter_futures","futures","ID,Owner,Symbol,Created At,Updated At,Action,Order Type,Deposit/Withdrawal (USD),Price,Size (USD),PnL (USD),Fee (USD),Liquidation Fee (USD),Transaction ID\n1,example,BTC,2024-01-03,2024-01-03,Close,Market,0,100,500,50,1,0,abc"),
    ];
    let mut files = vec![];
    for (name, _, body) in cases {
        let csv = desk.base_path().join(format!("{name}.csv"));
        let sheet = csv.with_extension("xlsx");
        fs::write(&csv, format!("Statement\n{body}\n")).unwrap();
        fs::write(&sheet, trade_workbook(body)).unwrap();
        files.extend([csv, sheet]);
    }
    let before = desk.tables();
    let preview = ask(&desk, PREVIEW, &json!({"paths":files}));
    let rows = preview["data"]["files"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    for (name, reason, _) in cases {
        let matched = rows
            .iter()
            .filter(|row| row["format"] == name)
            .collect::<Vec<_>>();
        assert_eq!(matched.len(), 2, "{preview}");
        for row in matched {
            assert_eq!(row["status"], "unsupported", "{row}");
            assert_eq!(row["reason"], reason, "{row}");
            assert!(row.get("digest").is_none());
        }
    }
    assert_eq!(desk.tables(), before);
}

#[test]
fn cancelled_and_inconsistent_executions_never_reach_the_journals() {
    let desk = fresh_book();
    let before = desk.tables();
    let blockfi = "Trade ID,Date,Buy Quantity,Buy Currency,Sold Quantity,Sold Currency,Type\na,2024-01-03,1,BTC,20000,EUR,Trade";
    let kucoin = "tradeCreatedAt,orderId,symbol,side,price,size,funds,fee,liquidity,feeCurrency,orderType\n2024-02-04,b,BTC-EUR,sell,25000,1,25000,2,taker,EUR,market";
    let bad = [
        include_str!("../../../docs/exchanges/samples/hotbit/hotbit-buy.csv")
            .replace(",1 EUR,", ",+0.0005 BTC,"),
        include_str!("../../../docs/exchanges/samples/hitbtc/hitbtc-deposit.csv")
            .replace("example-hash", ""),
        include_str!("../../../docs/exchanges/samples/gravity/gravity-deposit.csv")
            .replace("00000000-0000-0000-0000-000000000000", "internal"),
        include_str!("../../../docs/exchanges/samples/bybit/bybit-deposit.csv").replace(
            "Transfer,2,Deposit",
            "Deposit,2,Transfer to Derivatives Account",
        ),
        include_str!("../../../docs/exchanges/samples/zerion/zerion-income.csv")
            .replace(",1,ETH,", ",-1,ETH,"),
        include_str!("../../../docs/exchanges/samples/circle/circle-buy.csv")
            .replace(",1,BTC,", ",-1,BTC,"),
        include_str!("../../../docs/exchanges/samples/bnktothefuture/bnktothefuture-income.csv")
            .replace(",example,1,", ",example,1,0.00000000001"),
        blockfi.replace(",Trade", ",CANCELLED"),
        blockfi.replace(",Trade", ",Unknown"),
        format!("{blockfi}\nb,2024-02-03,1,BTC,25000,EUR,CANCELLED"),
        kucoin.replace(",25000,2,", ",2,2,"),
        kucoin.replace(",25000,2,", ",25000,25001,"),
        kucoin.replace(",sell,25000,1,25000,", ",buy,20000,1,2,"),
    ];
    for (n, text) in bad.iter().enumerate() {
        for bytes in [text.as_bytes(), trade_workbook(text).as_slice()] {
            let path = desk.base_path().join(format!("case-{n}"));
            fs::write(&path, bytes).unwrap();
            let preview = ask(&desk, PREVIEW, &json!({"paths":[path]}));
            let file = &preview["data"]["files"][0];
            assert_eq!(file["status"], "needs_input", "{preview}");
            assert_eq!(file["reason"], "review_rows", "{preview}");
            let (plan, _) = folder_plan(&desk, &path);
            assert!(plan["items"].as_array().unwrap().is_empty(), "{plan}");
            assert_ne!(plan["decisions"], json!([]), "{plan}");
            assert_eq!(desk.tables(), before);
        }
    }
    // Keep each round trip in one wallet. A sale in another wallet
    // would need independent transfer evidence.
    let sale = format!(
        "{}\nb,2024-02-04,24998,EUR,1,BTC,Trade",
        blockfi.lines().next().unwrap()
    );
    let buy = format!(
        "{}\n2024-01-03,a,BTC-EUR,buy,19999,1,19999,1,taker,EUR,market",
        kucoin.lines().next().unwrap()
    );
    let gross = buy.replace("19999,1,19999,1,taker,EUR", "20000,1,20000,0.01,taker,BTC");
    let net_sale = kucoin.replace("25000,1,25000,2", "26000,0.99,25740,2");
    for (purchase, disposal, received, proceeds) in [
        (blockfi, sale.as_str(), 1.0, 24998.0),
        (buy.as_str(), kucoin, 1.0, 24998.0),
        (gross.as_str(), net_sale.as_str(), 0.99, 25738.0),
    ] {
        let desk = fresh_book();
        let mut session = Session::new(&desk);
        for pass in 0..2 {
            for (name, body) in [("buy.csv", purchase), ("sell.csv", disposal)] {
                let receipt = drop_in(&desk, &mut session, name, body);
                assert_eq!(receipt["imported"], 1 - pass, "{receipt}");
                if name == "buy.csv" && pass == 0 {
                    assert_eq!(sheet(&desk), [("BTC".into(), received, 20000.0)]);
                }
            }
            let run = |args: &[&str]| {
                let output = desk.command(args).output().unwrap();
                assert!(output.status.success(), "{output:?}");
                serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
            };
            let result = run(&["journals", "process"]);
            assert_eq!(result["quarantined"], 0, "{result}");
            let entries = run(&["journals", "list"]);
            let sales = entries
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["entry_type"] == "disposal")
                .collect::<Vec<_>>();
            assert_eq!(sales.len(), 1, "{entries}");
            assert_eq!(sales[0]["cost_basis"], 20000.0);
            assert_eq!(sales[0]["proceeds"], proceeds);
            assert_eq!(sales[0]["gain_loss"], proceeds - 20000.0);
        }
        session.daemon.exit_cleanly();
    }
}

#[test]
fn encrypted_original_links_the_two_kraken_legs_and_survives_source_deletion() {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
    let csv = include_str!("../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let file = folder(&desk, &[csv]).join("1");
    let (plan, params) = chosen_plan(&desk, json!([file]), json!([]));
    let receipt = ask(&desk, APPLY, &params);
    assert_eq!(receipt["kind"], APPLY, "{plan} {receipt}");
    let result = &receipt["data"];
    assert_eq!(result["imported"], 2);
    fs::remove_file(&file).unwrap();
    let tx: String = desk
        .connection()
        .query_row(
            "SELECT id FROM transactions WHERE external_id='kraken:b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let args = json!({"transaction":tx,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let list = ask(&desk, "ui.attachments.import_sources", &args);
    let source = &list["data"]["sources"][0];
    assert_eq!(source["saved"], true, "{list}");
    let dest = desk.base_path().join("export.csv");
    let mut args = args;
    args["batch"] = source["batch"].clone();
    args["sha256"] = source["sha256"].clone();
    let preview = ask(&desk, "ui.attachments.preview_original", &args);
    assert_eq!(preview["data"]["matched"], 2, "{preview}");
    assert_eq!(preview["data"]["first"], 3);
    let wallet: String = desk
        .connection()
        .query_row(
            "SELECT wallet_id FROM import_batches WHERE id=?",
            [args["batch"].as_str().unwrap()],
            |r| r.get(0),
        )
        .unwrap();
    let mut browse = json!({"wallet":wallet,"expected_scope":args["expected_scope"]});
    let refs = ask(&desk, "ui.attachments.import_sources", &browse);
    assert_eq!(refs["data"]["sources"][0]["sha256"], source["sha256"]);
    browse["batch"] = source["batch"].clone();
    browse["sha256"] = source["sha256"].clone();
    let page = ask(&desk, "ui.attachments.preview_original", &browse);
    assert_eq!(page["data"]["matched"], 0, "{page}");
    assert_eq!(page["data"]["rows"][0]["number"], 2);
    for field in ["batch", "wallet", "sha256", "transaction", "expected_scope"] {
        let mut bad = browse.clone();
        bad[field] = json!("wrong");
        assert!(
            ask(&desk, "ui.attachments.preview_original", &bad)["error"].is_object(),
            "{field}"
        );
    }
    assert!(ask(&desk, "ui.attachments.export_evidence", &browse)["error"].is_object());
    args["path"] = json!(dest);
    let result = ask(&desk, "ui.attachments.export_evidence", &args);
    assert_eq!(result["data"]["saved"], true, "{result}");
    assert_eq!(fs::read(&dest).unwrap(), csv.as_bytes());
    assert!(ask(&desk, "ui.attachments.export_evidence", &args)["error"].is_object());
    let mut unscoped = args.clone();
    unscoped.as_object_mut().unwrap().remove("expected_scope");
    assert!(ask(&desk, "ui.attachments.preview_original", &unscoped)["error"].is_object());
    // Simulate an older run which only retained its digest and memberships.
    desk.change("DELETE FROM import_sources; DELETE FROM import_originals; DELETE FROM import_evidence_links;");
    fs::write(&dest, format!("{csv}\n")).unwrap();
    assert!(ask(&desk, "ui.attachments.restore_original", &args)["error"].is_object());
    fs::write(&dest, csv).unwrap();
    let restored = ask(&desk, "ui.attachments.restore_original", &args);
    assert_eq!(restored["data"]["saved"], true, "{restored}");
    assert_eq!(
        ask(&desk, "ui.attachments.preview_original", &args)["data"]["matched"],
        2
    );
    args["sha256"] = json!("fake");
    assert!(ask(&desk, "ui.attachments.preview_original", &args)["error"].is_object());
}

#[test]
fn encrypted_managed_files_migrate_verify_and_copy_without_plaintext() {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
    let csv = include_str!("../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let file = folder(&desk, &[csv]).join("1");
    let (_, params) = chosen_plan(&desk, json!([file]), json!([]));
    let receipt = ask(&desk, APPLY, &params);
    assert_eq!(receipt["kind"], APPLY, "{receipt}");
    let tx = |key: &str| {
        desk.connection()
            .query_row(
                "SELECT id FROM transactions WHERE external_id=?",
                [key],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
    };
    let a = tx("kraken:b");
    let b = tx("kraken:c");
    let old = desk
        .base_path()
        .join("encrypted/attachments/p/abc-test.csv");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, csv).unwrap();
    let hash = kassiber_store::evidence::digest(csv.as_bytes());
    desk.change(&format!("INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,stored_relpath,original_filename,size_bytes,sha256,created_at) VALUES('abc','w','p','{a}','file','p/abc-test.csv','test.csv',{},'{hash}','2025')",csv.len()));
    assert!(!old.exists());
    let result = ask(
        &desk,
        "ui.attachments.add",
        &json!({"transaction":a,"file":file}),
    );
    assert!(result["data"]["id"].is_string(), "{result}");
    let copied = ask(
        &desk,
        "ui.attachments.copy",
        &json!({"transaction":b,"source_transaction":a,"attachments":["abc"]}),
    );
    assert_eq!(copied["kind"], "ui.attachments.copy", "{copied}");
    assert_eq!(
        desk.connection()
            .query_row("SELECT count(*) FROM attachment_contents", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        3
    );
    assert_eq!(fs::read_dir(old.parent().unwrap()).unwrap().count(), 0);
    let list = ask(&desk, "ui.attachments.list", &json!({"transaction":b}));
    let id = &list["data"]["attachments"][0]["id"];
    let artifact = desk.base_path().join("saved.csv");
    let result = ask(
        &desk,
        "ui.attachments.export_evidence",
        &json!({"transaction":b,"attachment":id,"path":artifact,"expected_scope":{"workspace_id":"w","profile_id":"p"}}),
    );
    assert_eq!(result["data"]["saved"], true, "{result} {list}");
    assert_eq!(fs::read(artifact).unwrap(), csv.as_bytes());
    let removed = ask(&desk, "ui.attachments.remove", &json!({"attachment":id}));
    assert_eq!(removed["kind"], "ui.attachments.remove", "{removed}");
    assert_eq!(removed["data"]["deleted_file"], true, "{removed}");
    assert_eq!(
        desk.connection()
            .query_row("SELECT count(*) FROM attachment_contents", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
    // Crash recovery after the durable copy, both before and after unlink.
    fs::write(&old, "altered").unwrap();
    desk.change("UPDATE attachments SET stored_relpath='p/abc-test.csv' WHERE id='abc'");
    assert_eq!(fs::read_to_string(&old).unwrap(), "altered");
    fs::write(&old, csv).unwrap();
    desk.change("");
    assert!(!old.exists());
    desk.change("UPDATE attachments SET stored_relpath='p/abc-test.csv' WHERE id='abc'");
    let conn = desk.connection();
    conn.execute_batch("PRAGMA foreign_keys=ON; BEGIN IMMEDIATE;")
        .unwrap();
    let count = |table: &str| {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(count("attachments WHERE stored_relpath IS NOT NULL"), 0);
    kassiber_setup::book_reset::park_profile(&conn, "w", "p", "2026").unwrap();
    conn.execute_batch("DELETE FROM attachments; DELETE FROM import_evidence_links; DELETE FROM book_reset_transactions;").unwrap();
    assert_eq!(count("attachment_contents"), 0);
    assert_eq!(count("parked_attachment_contents"), 2);
    kassiber_setup::book_reset::rebind_parked(&conn, "p").unwrap();
    assert_eq!(count("parked_attachment_contents"), 0);
    assert_eq!(count("attachment_contents"), 2);
    assert_eq!(count("import_evidence_links"), 2);
    assert_eq!(
        kassiber_store::evidence::attachment(&conn, "p", "abc")
            .unwrap()
            .unwrap(),
        csv.as_bytes()
    );
    kassiber_setup::book_reset::discard_profile(&conn, "p").unwrap();
    assert_eq!(count("import_originals"), 0);
    conn.execute_batch("ROLLBACK").unwrap();
    drop(conn);

    let db = kassiber_paths::resolve_database_path(&desk.root);
    let backup = desk.base_path().join("backup.sqlite3");
    kassiber_store::encryption::backup_encrypted(&db, &backup, "evidence-fixture").unwrap();
    let namespace = kassiber_ownership::OwnerNamespace::isolated(desk.base_path().join("owners"));
    kassiber_store::encryption::change_passphrase(
        &namespace,
        &desk.root,
        "evidence-fixture",
        "rotated",
        None,
        || Ok(()),
    )
    .unwrap();
    for (path, key) in [(&backup, "evidence-fixture"), (&db, "rotated")] {
        assert!(!kassiber_paths::looks_like_plaintext(path).unwrap());
        assert!(!fs::read(path)
            .unwrap()
            .windows(csv.len())
            .any(|part| part == csv.as_bytes()));
        let copy = kassiber_store::encryption::open_container(path, Some(key)).unwrap();
        assert_eq!(
            kassiber_store::evidence::attachment(&copy, "p", "abc")
                .unwrap()
                .unwrap(),
            csv.as_bytes()
        );
        let original: Vec<u8> = copy
            .query_row(
                "SELECT content FROM import_originals WHERE profile_id='p'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(original, csv.as_bytes());
    }
}

fn import_cli(desk: &Desk, args: &[&str]) -> Value {
    let result = desk
        .command(args)
        .env("KASSIBER_NO_EGRESS", "1")
        .output()
        .unwrap();
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn a_later_exchange_sync_can_depend_on_a_tax_export_in_another_wallet() {
    let desk = fresh_book();
    add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
    add_wallet(&desk, "ct", "Tool", "cointracking");
    let file =
        cointracking(&["Withdrawal,,,0.0201,BTC,0.0001,BTC,Bitstamp,,,2024-01-02T10:00:00Z,"]);
    direct_file(&desk, "import-cointracking", "ct", &file);
    let history = import_cli(&desk, &["imports", "list", "--history"]);
    let id = history["data"]["history"][0]["id"].as_str().unwrap();
    let plan = || import_cli(&desk, &["imports", "rollback", "--batch", id]);
    assert_eq!(plan()["data"]["transactions_to_delete"], 1);
    // A sync records a JSON run even if every withdrawal was accounted for.
    desk.change("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at) VALUES('sync','w','p','stamp','json','','2030')");
    let refused = plan();
    assert_eq!(
        refused["error"]["code"], "inbox_undo_unavailable",
        "{refused}"
    );
    assert_eq!(balance(&desk), -2_010_000_000);
}

#[test]
fn an_import_survives_encryption_with_gaps_in_the_books_row_numbers() {
    let mut desk = fresh_book();
    add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
    add_wallet(&desk, "older", "Older", "custom");
    received(&desk, "previous", "older", "2020-01-03T10:00:00Z", 50);
    desk.change("UPDATE transactions SET rowid=50 WHERE id='previous';
        INSERT INTO import_batches(rowid,id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at)
        VALUES(70,'existing','w','p','older','generic_ledger','older.csv','2020')");
    direct_file(&desk, "import-bitstamp", "stamp", BITSTAMP);
    let list = import_cli(&desk, &["imports", "list", "--history"]);
    let id = list["data"]["history"][0]["id"].as_str().unwrap();
    let owners =
        kassiber_ownership::OwnerNamespace::isolated(desk.base_path().join("encrypt-owners"));
    kassiber_store::encryption::encrypt_plaintext(&owners, &desk.root, "new passphrase", None)
        .unwrap();
    desk.passphrase = Some("new passphrase".into());
    let plan = import_cli(&desk, &["imports", "rollback", "--batch", id]);
    assert_eq!(plan["data"]["transactions_to_delete"], 1, "{plan}");
    let digest = plan["data"]["plan_digest"].as_str().unwrap();
    let done = import_cli(
        &desk,
        &[
            "imports",
            "rollback",
            "--batch",
            id,
            "--confirm",
            "--plan-digest",
            digest,
        ],
    );
    assert_eq!(done["data"]["removed"], 1, "{done}");
    assert_eq!(counted(&desk), (1, 50));
}

#[test]
fn journal_facts_from_a_duplicate_are_reversed_with_the_import() {
    check_journal_facts(false);
}

#[test]
fn journal_facts_only_linked_after_the_import_block_undo() {
    check_journal_facts(true);
}

fn check_journal_facts(later: bool) {
    use kassiber_imports::undo::{history, Undos};
    use kassiber_wallets::inbox::trace::Trace;
    let desk = fresh_book();
    for id in ["original", "copy"] {
        add_wallet(&desk, id, id, "custom");
    }
    let incoming = "a".repeat(64);
    let outgoing = "b".repeat(64);
    received(&desk, &incoming, "original", "2021-01-02T10:00:00Z", 500);
    moved(
        &desk,
        &outgoing,
        "original",
        "outbound",
        "2021-01-03T10:00:00Z",
        100,
    );
    let mut conn = desk.connection();
    let trace = Trace::start(&mut conn).unwrap();
    let before =
        kassiber_journals::pipeline::memory_snapshot(&conn, || Ok("fixture".into())).unwrap();
    let lock = kassiber_store::WriteLock::begin(&conn, "test_import").unwrap();
    lock.execute_batch(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at,fiat_currency,fiat_rate_exact,fiat_price_source)
         SELECT 'copy-'||id,workspace_id,profile_id,'copy',external_id,'copy-'||fingerprint,occurred_at,direction,asset,amount,fee,
                CASE WHEN direction='inbound' THEN 'income' ELSE kind END,raw_json,created_at,'EUR','40000','import'
         FROM transactions WHERE wallet_id='original';"
    ).unwrap();
    let record = || {
        history::record(&lock, "p", &trace, &before)
            .unwrap()
            .unwrap()
    };
    let early = later.then(record);
    kassiber_journals::prebuild::carry_import_facts(
        &lock,
        "p",
        &trace,
        &kassiber_transfers::SystemSources,
    )
    .unwrap();
    let id = early.unwrap_or_else(record);
    lock.commit().unwrap();
    Trace::stop(&mut conn).unwrap();
    let facts = || {
        conn.query_row(
            "SELECT kind_override,fiat_rate_exact FROM transactions WHERE id=?",
            [&incoming],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .unwrap()
    };
    assert_eq!(facts(), (Some("income".into()), Some("40000".into())));
    let preview = kassiber_imports::execute(
        &conn,
        kassiber_imports::Operation::Plan {
            profile_id: "p".into(),
            batch: format!("whole:{id}"),
        },
    );
    if later {
        assert_eq!(preview.unwrap_err().code, "inbox_undo_unavailable");
        assert_eq!(facts(), (Some("income".into()), Some("40000".into())));
        return;
    }
    assert_eq!(
        kassiber_envelope::get(&preview.unwrap(), "restored"),
        Some(&kassiber_pyjson::Value::from(2))
    );
    let mut undos = Undos::default();
    undos.remember(&id);
    undos.undo(&conn, "p", &id).unwrap();
    assert_eq!(facts(), (None, None));
    assert_eq!(counted(&desk), (2, 600));
}

#[test]
fn journal_facts_carried_onto_a_longer_import_do_not_block_undo() {
    use kassiber_wallets::inbox::trace::Trace;

    let desk = fresh_book();
    for id in ["original", "longer"] {
        add_wallet(&desk, id, id, "custom");
    }
    received(
        &desk,
        &"a".repeat(64),
        "original",
        "2021-01-02T10:00:00Z",
        500,
    );
    moved(
        &desk,
        &"b".repeat(64),
        "original",
        "outbound",
        "2021-01-03T10:00:00Z",
        100,
    );
    // Keep the archived wallet separate when the journals reconcile the two.
    desk.change(
        r#"UPDATE wallets SET config_json='{"deprecated":true}' WHERE id='original';
        UPDATE transactions SET kind='income',fiat_currency='EUR',fiat_rate_exact='40000',
            fiat_price_source='import' WHERE direction='inbound';"#,
    );

    let mut conn = desk.connection();
    let trace = Trace::start(&mut conn).unwrap();
    let before =
        kassiber_journals::pipeline::memory_snapshot(&conn, || Ok("fixture".into())).unwrap();
    let lock = kassiber_store::WriteLock::begin(&conn, "test_import").unwrap();
    lock.execute_batch(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at)
         SELECT 'new-'||id,workspace_id,profile_id,'longer',external_id,'new-'||fingerprint,occurred_at,direction,asset,amount,fee,
                CASE WHEN direction='inbound' THEN 'deposit' ELSE kind END,raw_json,created_at
         FROM transactions WHERE wallet_id='original';
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at)
         VALUES('extra','w','p','longer',lower(hex(zeroblob(32))),'extra','2021-01-04T10:00:00Z','inbound','BTC',50,0,'deposit','{}','2025');"
    ).unwrap();
    kassiber_journals::prebuild::carry_import_facts(
        &lock,
        "p",
        &trace,
        &kassiber_transfers::SystemSources,
    )
    .unwrap();
    let id = kassiber_imports::undo::history::record(&lock, "p", &trace, &before)
        .unwrap()
        .unwrap();
    lock.commit().unwrap();
    Trace::stop(&mut conn).unwrap();

    let lock = kassiber_store::WriteLock::begin(&conn, "refresh").unwrap();
    kassiber_journals::prebuild::repair_journal_inputs(
        &lock,
        &json!({"id":"p","workspace_id":"w"}),
        &mut || Ok("2026".into()),
        &mut || Ok(lock.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?),
    )
    .unwrap();
    lock.commit().unwrap();
    assert_eq!(counted(&desk), (3, 650));
    let priced_income = |wallet: &str| {
        conn.query_row(
            "SELECT count(*) FROM transactions WHERE wallet_id=? AND excluded=0
             AND coalesce(kind_override,kind)='income' AND fiat_rate_exact='40000'",
            [wallet],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(priced_income("longer"), 1);

    let batch = format!("whole:{id}");
    let plan = import_cli(&desk, &["imports", "rollback", "--batch", &batch]);
    assert_eq!(plan["data"]["transactions_to_delete"], 3, "{plan}");
    let digest = plan["data"]["plan_digest"].as_str().unwrap();
    let done = import_cli(
        &desk,
        &[
            "imports",
            "rollback",
            "--batch",
            &batch,
            "--confirm",
            "--plan-digest",
            digest,
        ],
    );
    assert_eq!(done["data"]["removed"], 3, "{done}");
    assert_eq!(counted(&desk), (2, 600));
    assert_eq!(priced_income("original"), 1);
}

#[test]
fn journal_wallet_join_is_reversed_with_the_import() {
    check_import_join(true);
}

#[test]
fn journal_wallet_join_respects_disabled_journals() {
    check_import_join(false);
}

fn check_import_join(enabled: bool) {
    let desk = fresh_book();
    if !enabled {
        desk.change(
            r#"INSERT INTO settings(key,value) VALUES('freshness.policy.profile.p',
            '{"source_classes":{"journals":false}}')"#,
        );
    }
    add_wallet(&desk, "original", "Original", "custom");
    let txid = "a".repeat(64);
    // The exported inventory proves this is the same wallet.
    desk.change(&format!("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,confirmations,first_seen_at,last_seen_at)
        VALUES('coin','w','p','original','bitcoin','main','BTC',200000000,'{txid}',0,'{txid}:0','confirmed',3,'2025','2025')"));
    let before = stored(&desk);
    let history = json!({
        "gethistory":[{"tx":txid,"datetime":"2024-05-01T10:00:00Z","height":1,"amount":200000,"label":"Deposit"}],
        "listcoins":[{"txid":txid,"index":0,"amount":200000,"address":"1BoatSLRHtKNngkdXEeobR76b53LETtpyT","confirmed":true,"confirmations":3}]
    });
    let mut session = Session::new(&desk);
    let receipt = drop_in(&desk, &mut session, "history.json", &history.to_string());
    assert_eq!(counted(&desk), (1, 200_000_000), "{receipt}");
    let item = &receipt["items"][0];
    if enabled {
        assert_eq!(desk.tables()["wallets"].len(), 1, "{receipt}");
        assert_eq!(item["wallet_id"], "original", "{receipt}");
        assert_eq!(item["new_wallet"], false);
    } else {
        assert_eq!(desk.tables()["wallets"].len(), 2, "{receipt}");
        assert_eq!(item["new_wallet"], true);
    }
    let done = session.undo(&receipt["undo"]);
    assert_eq!(done["data"]["removed"], 1, "{done} {receipt}");
    assert_restored(&desk, &before);
    session.daemon.exit_cleanly();
}

#[test]
fn journal_wallet_join_restores_an_existing_destination_after_reopen() {
    let desk = fresh_book();
    add_wallet(&desk, "original", "Original", "custom");
    add_wallet(&desk, "second", "Second", "custom");
    let incoming = "a".repeat(64);
    let outgoing = "b".repeat(64);
    received(
        &desk,
        &incoming,
        "original",
        "2024-05-01T10:00:00Z",
        200_000_000,
    );
    moved(
        &desk,
        &outgoing,
        "original",
        "outbound",
        "2024-05-02T10:00:00Z",
        100_000_000,
    );
    let before = stored(&desk);
    let path = desk.base_path().join("longer.csv");
    fs::write(&path, format!("date,txid,direction,asset,amount,fee\n2024-05-01T10:00:00Z,{incoming},inbound,BTC,0.002,0\n2024-05-02T10:00:00Z,{outgoing},outbound,BTC,0.001,0\n2024-05-03T10:00:00Z,{},inbound,BTC,0.0005,0\n", "c".repeat(64))).unwrap();
    let result = write_once(
        &desk,
        "ui.wallets.import_file",
        &json!({"source_format":"csv","source_file":path,"wallet":"second","amount_includes_fee":false}),
    );
    assert_eq!(desk.tables()["wallets"].len(), 1, "{result}");
    assert_eq!(counted(&desk), (3, 350_000_000), "{result}");
    assert_eq!(result["data"]["merged_into"]["wallet_id"], "original");
    let list = import_cli(&desk, &["imports", "list", "--history"]);
    let batch = list["data"]["history"][0]["id"].as_str().unwrap();
    let plan = import_cli(&desk, &["imports", "rollback", "--batch", batch]);
    assert_eq!(plan["data"]["transactions_to_delete"], 1, "{plan} {result}");
    let digest = plan["data"]["plan_digest"].as_str().unwrap();
    let done = import_cli(
        &desk,
        &[
            "imports",
            "rollback",
            "--batch",
            batch,
            "--confirm",
            "--plan-digest",
            digest,
        ],
    );
    assert_eq!(done["data"]["removed"], 1, "{done}");
    assert_restored(&desk, &before);
}

#[test]
fn journal_copy_exclusion_of_an_imported_row_does_not_block_undo() {
    check_copy_undo(false, false);
}

#[test]
fn journal_copy_restored_by_the_journal_can_be_undone_but_a_manual_edit_is_protected() {
    check_copy_undo(true, false);
    check_copy_undo(true, true);
}

fn check_copy_undo(restored: bool, manual: bool) {
    let desk = fresh_book();
    add_wallet(&desk, "older", "Older", "custom");
    received(&desk, "original", "older", "2020-02-01T10:00:00Z", 500);
    let mut session = Session::new(&desk);
    let receipt = drop_in(&desk, &mut session, "own.csv", BITSTAMP);
    // The automatic edit written by prebuild::same_wallet::count_once.
    desk.change(&format!(r#"INSERT INTO transaction_edit_events(id,workspace_id,profile_id,transaction_id,wallet_id,
        transaction_external_id,transaction_occurred_at,source,reason,changed_at,journal_input_version,journal_input_version_after)
        SELECT 'repair','w','p',id,wallet_id,external_id,occurred_at,'cli','{}','2026',1,2 FROM transactions WHERE id!='original';
        INSERT INTO transaction_edit_fields(id,event_id,field,before_value,after_value,diff_json)
        VALUES('copy','repair','excluded','false','true','{{"copy_of":["original"]}}');
        UPDATE transactions SET excluded=1 WHERE id!='original';"#,kassiber_wallets::COPY_REASON));
    if restored {
        // With no matching wallet left, the journal reinstates this copy.
        let run = session.ask("ui.journals.process", &json!({}));
        assert_eq!(run["kind"], "ui.journals.process", "{run}");
        assert_eq!(counted(&desk).0, 2, "{run}");
        if manual {
            let tx: String = desk
                .connection()
                .query_row(
                    "SELECT id FROM transactions WHERE id!='original'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let edit = session.ask(
                "ui.transactions.metadata.update",
                &json!({"transaction":tx,"excluded":true}),
            );
            assert_eq!(edit["kind"], "ui.transactions.metadata.update", "{edit}");
            let before = desk.tables();
            let refused = session.undo(&receipt["undo"]);
            assert_eq!(
                refused["error"]["details"]["cause"], "changed_since",
                "{refused}"
            );
            assert_eq!(desk.tables(), before);
            session.daemon.exit_cleanly();
            return;
        }
    }
    let done = session.undo(&receipt["undo"]);
    assert_eq!(done["data"]["removed"], 1, "{done}");
    assert_eq!(counted(&desk), (1, 500));
    session.daemon.exit_cleanly();
}

#[test]
fn direct_import_has_a_guarded_persistent_preview_and_a_reversal_receipt() {
    for encrypted in [false, true] {
        let mut desk = fresh_book();
        if encrypted {
            desk.encrypt("evidence-fixture");
            desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
        }
        add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
        direct_file(&desk, "import-bitstamp", "stamp", &stamp_history(&[2, 8]));
        let history = || import_cli(&desk, &["imports", "list", "--history"]);
        let latest = history();
        let item = &latest["data"]["history"][0];
        assert_eq!(item["inserted"], 2, "{latest}");
        assert_eq!(item["can_preview"], true);
        let id = item["id"].as_str().unwrap();
        let list = import_cli(&desk, &["imports", "list"]);
        assert_eq!(list["data"]["batches"][0]["whole_import"], id, "{list}");
        let preview = || import_cli(&desk, &["imports", "rollback", "--batch", id]);
        let plan = preview();
        assert_eq!(plan["data"]["transactions_to_delete"], 2, "{plan}");
        assert_eq!(counted(&desk), (2, 4_000_000_000));
        let apply = |digest: &str| {
            import_cli(
                &desk,
                &[
                    "imports",
                    "rollback",
                    "--batch",
                    id,
                    "--confirm",
                    "--plan-digest",
                    digest,
                ],
            )
        };
        assert_eq!(apply("stale")["error"]["code"], "rollback_plan_stale");
        assert_eq!(counted(&desk), (2, 4_000_000_000));
        let done = apply(plan["data"]["plan_digest"].as_str().unwrap());
        assert_eq!(done["data"]["removed"], 2, "{done}");
        assert_eq!(counted(&desk), (0, 0));
        let after = history();
        assert!(
            after["data"]["history"][0]["undone_at"].is_string(),
            "{after}"
        );
        assert_eq!(after["data"]["history"][0]["can_preview"], false);
        assert!(preview()["error"].is_object());
        assert!(!latest.to_string().contains("direct.csv"));
    }
}

#[test]
fn encrypted_history_protects_later_work_and_rejects_altered_receipts() {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
    add_wallet(&desk, "stamp", "Bitstamp", "bitstamp");
    direct_file(&desk, "import-bitstamp", "stamp", &stamp_history(&[2]));
    let history =
        || import_cli(&desk, &["imports", "list", "--history"])["data"]["history"].clone();
    let first = history()[0]["id"].as_str().unwrap().to_owned();
    let preview = |id: &str| import_cli(&desk, &["imports", "rollback", "--batch", id]);
    direct_file(&desk, "import-bitstamp", "stamp", &stamp_history(&[8]));
    assert_eq!(preview(&first)["error"]["code"], "inbox_undo_unavailable");
    let last = history()[0]["id"].as_str().unwrap().to_owned();
    let older = import_cli(
        &desk,
        &[
            "imports",
            "list",
            "--history",
            "--before",
            &last,
            "--limit",
            "1",
        ],
    );
    assert_eq!(older["data"]["history"][0]["id"], first, "{older}");
    assert_eq!(older["data"]["history"][0]["can_preview"], false);
    let plan = preview(&last);
    assert_eq!(plan["data"]["transactions_to_delete"], 1, "{plan}");
    desk.change(
        "UPDATE transactions SET description='later work' WHERE occurred_at GLOB '2024-01-08*'",
    );
    let result = import_cli(
        &desk,
        &[
            "imports",
            "rollback",
            "--batch",
            &last,
            "--confirm",
            "--plan-digest",
            plan["data"]["plan_digest"].as_str().unwrap(),
        ],
    );
    assert!(result["error"].is_object(), "{result}");
    assert_eq!(
        desk.connection()
            .query_row(
                "SELECT count(*) FROM transactions WHERE description='later work'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    desk.change(
        "UPDATE import_history_changes SET original_rowid=original_rowid+20 WHERE ordinal=0",
    );
    assert_eq!(preview(&last)["error"]["code"], "inbox_undo_unavailable");
    assert_eq!(counted(&desk), (2, 4_000_000_000));
    assert!(history()[0]["undone_at"].is_null());
}

#[test]
fn encrypted_repeat_and_undo_do_not_leave_orphan_originals() {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
    let csv = include_str!("../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let file = folder(&desk, &[csv]).join("1");
    let mut session = Session::new(&desk);
    session.ask(
        "daemon.unlock",
        &json!({"auth_response":{"passphrase_secret":"evidence-fixture"}}),
    );
    let receipt = session.import_files(json!([file]));
    let repeat = session.import_files(json!([file]));
    assert_eq!(repeat["imported"], 0, "{repeat}");
    let count = || {
        desk.connection()
            .query_row("SELECT count(*) FROM import_originals", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(count(), 1);
    let wallet: String = desk
        .connection()
        .query_row("SELECT wallet_id FROM import_batches LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let mut args = json!({"wallet":wallet,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let refs = session.ask("ui.attachments.import_sources", &args);
    let item = &refs["data"]["sources"][0];
    args["batch"] = item["batch"].clone();
    args["sha256"] = item["sha256"].clone();
    assert!(session.ask("ui.attachments.preview_original", &args)["data"]["rows"].is_array());
    session.daemon.exit_cleanly();
    let mut session = Session::new(&desk);
    session.ask(
        "daemon.unlock",
        &json!({"auth_response":{"passphrase_secret":"evidence-fixture"}}),
    );
    let list = session.ask("ui.imports.list", &json!({"history":true}));
    let source = &list["data"]["history"][1]["sources"][0];
    assert_eq!(source["filename"], "1", "{list}");
    assert!(source["label"].is_string());
    assert!(source["first_row_at"].is_string());
    let tool = session.ask(
        "test.ai_tool",
        &json!({"name":"ui_imports_list","arguments":{"history":true},
        "call_id":"read","state":{"consented_call_ids":["read"]}}),
    );
    let output = tool["data"]["output"].as_str().unwrap();
    assert!(output.contains("whole:"), "{output}");
    assert!(!output.contains("sources"), "{output}");
    let name = &list["data"]["history"][1]["id"];
    let preview = session.ask("ui.imports.rollback", &json!({"batch":name,"dry_run":true}));
    assert_eq!(preview["data"]["wallets_removed"], 1, "{preview}");
    assert_eq!(preview["data"]["import_originals_removed"], 1);
    assert_eq!(count(), 1);
    // Even a valid persisted inbox ID cannot bypass a new history preview.
    assert_eq!(
        session.undo(&receipt["undo"])["error"]["code"],
        "inbox_undo_unavailable"
    );
    assert_eq!(count(), 1);
    let undone = session.ask(
        "ui.imports.rollback",
        &json!({
            "batch":name, "confirm":"DELETE", "plan_digest":preview["data"]["plan_digest"],
            "expected_scope":{"workspace_id":"w","profile_id":"p"}
        }),
    );
    assert_eq!(undone["data"]["applied"], true, "{undone}");
    let refreshed = session.ask("ui.imports.list", &json!({"history":true}));
    let entries = refreshed["data"]["history"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .all(|item| item["undone_at"].is_string() && item["sources"] == json!([])));
    assert!(session.ask("ui.attachments.preview_original", &args)["error"].is_object());
    assert_eq!(count(), 0);
    assert_eq!(
        desk.connection()
            .query_row(
                "SELECT count(*) FROM import_history WHERE undone_at IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
    assert_eq!(
        desk.connection()
            .query_row("SELECT count(*) FROM import_history_changes", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    session.daemon.exit_cleanly();
    let mut session = Session::new(&desk);
    session.ask(
        "daemon.unlock",
        &json!({"auth_response":{"passphrase_secret":"evidence-fixture"}}),
    );
    assert!(session.ask("ui.attachments.preview_original", &args)["error"].is_object());
    let fresh = session.import_files(json!([file]));
    let quick = session.undo(&fresh["undo"]);
    assert_eq!(quick["kind"], UNDO, "{quick}");
    assert_eq!(count(), 0);
    session.daemon.exit_cleanly();
}

#[test]
fn plain_history_restores_previous_values_after_restart_without_saving_originals() {
    let desk = fresh_book();
    add_wallet(&desk, "cold", "Cold", "address");
    received(&desk, "in", "cold", "2022-05-01T18:20:00Z", 1_000_000_000);
    // A current estimate survives the journal refresh. A rate without a
    // timestamp would immediately expire when the journals rebuild.
    desk.change(
        "UPDATE transactions SET fiat_rate=21873, fiat_rate_exact='21873',
        fiat_value=218.73, fiat_value_exact='218.73', fiat_price_source='rates_cache',
        pricing_source_kind='fmv_provider', pricing_provider='kraken',
        pricing_quality='exact', pricing_timestamp='2022-05-01T18:20:00Z'",
    );
    let path = folder(&desk, &[&blockpit(&[&BUY.replace("Kraken", "Relai")])]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["items"][0]["updated"], 1, "{plan}");
    assert!(!desk.tables().contains_key("import_history"));
    let done = apply_folder(&desk, &args);
    assert_eq!(done["data"]["updated"], 1, "{done}");
    let price = || {
        desk.connection()
            .query_row(
                "SELECT fiat_value_exact FROM transactions WHERE id='in'",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
    };
    assert_eq!(price(), "350");
    let previous: String = desk.connection().query_row("SELECT prior FROM import_history_changes WHERE table_name='transactions' AND column_name='fiat_value_exact'", [], |r| r.get(0)).unwrap();
    assert_eq!(previous, "218.73");
    assert!(!desk.tables().contains_key("import_originals"));
    let list = import_cli(&desk, &["imports", "list", "--history"]);
    assert!(!list.to_string().contains("218.73"));
    let id = list["data"]["history"][0]["id"].as_str().unwrap();
    let preview = import_cli(&desk, &["imports", "rollback", "--batch", id]);
    assert_eq!(preview["data"]["restored"], 1, "{preview}");
    assert_eq!(price(), "350");
    let done = import_cli(
        &desk,
        &[
            "imports",
            "rollback",
            "--batch",
            id,
            "--confirm",
            "--plan-digest",
            preview["data"]["plan_digest"].as_str().unwrap(),
        ],
    );
    assert_eq!(done["data"]["restored"], 1, "{done}");
    assert_eq!(price(), "218.73");
    assert!(desk.tables()["import_history_changes"].is_empty());
}

#[test]
fn plain_books_keep_only_the_import_reference() {
    let desk = fresh_book();
    let csv = include_str!("../../../docs/exchanges/samples/kraken/spot-ledgers.csv");
    let file = folder(&desk, &[csv]).join("1");
    import(&desk, json!([file]), json!([]));
    let conn = desk.connection();
    assert!(
        !kassiber_store::optional::present(&conn, kassiber_store::optional::IMPORT_EVIDENCE)
            .unwrap()
    );
    let tx: String = conn
        .query_row(
            "SELECT id FROM transactions WHERE external_id='kraken:b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let args = json!({"transaction":tx,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let list = ask(&desk, "ui.attachments.import_sources", &args);
    assert_eq!(list["data"]["encrypted"], false, "{list}");
    assert_eq!(list["data"]["sources"][0]["saved"], false);
    let wallet: String = conn
        .query_row("SELECT wallet_id FROM import_batches LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let args = json!({"wallet":wallet,"expected_scope":args["expected_scope"]});
    assert_eq!(
        ask(&desk, "ui.attachments.import_sources", &args)["data"]["sources"],
        json!([])
    );
}

#[test]
fn encrypted_prices_open_the_order_that_enriched_a_payment() {
    for tool in [false, true] {
        let mut desk = fresh_book();
        desk.encrypt("evidence-fixture");
        desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')");
        let file = folder(&desk, &[]).join("1");
        let apply = |body: &str| {
            fs::write(&file, body).unwrap();
            let (_, params) = chosen_plan(&desk, json!([file]), json!([]));
            let done = ask(&desk, APPLY, &params);
            assert_eq!(done["kind"], APPLY, "{done}");
        };
        if tool {
            add_wallet(&desk, "cold", "Cold", "address");
            received(&desk, "in", "cold", "2022-05-01T18:20:00Z", 1_000_000_000);
            apply(&blockpit(&[&BUY.replace("Kraken", "Relai")]));
        } else {
            apply(BTCPAY);
            apply(BULL_ORDERS);
        }
        let tx: String = desk
            .connection()
            .query_row("SELECT id FROM transactions", [], |r| r.get(0))
            .unwrap();
        let mut args =
            json!({"transaction":tx,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
        let list = ask(&desk, "ui.attachments.import_sources", &args);
        let source = &list["data"]["sources"][0];
        assert_eq!(source["saved"], true, "{list}");
        assert_eq!(
            source["format"],
            if tool {
                "blockpit_csv"
            } else {
                "bullbitcoin_csv"
            }
        );
        args["batch"] = source["batch"].clone();
        args["sha256"] = source["sha256"].clone();
        let page = ask(&desk, "ui.attachments.preview_original", &args);
        assert_eq!(page["data"]["matched"], 1, "{page}");
        assert_eq!(page["data"]["first"], 2);
        let wallet: String = desk
            .connection()
            .query_row("SELECT wallet_id FROM transactions WHERE id=?", [tx], |r| {
                r.get(0)
            })
            .unwrap();
        args.as_object_mut().unwrap().remove("transaction");
        args["wallet"] = json!(wallet);
        let refs = ask(&desk, "ui.attachments.import_sources", &args);
        assert!(
            refs["data"]["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["batch"] == args["batch"] && s["prices"] == true),
            "{refs}"
        );
        let page = ask(&desk, "ui.attachments.preview_original", &args);
        assert_eq!(page["data"]["matched"], 0, "{page}");
        add_wallet(&desk, "other", "Other", "address");
        args["wallet"] = json!("other");
        assert!(ask(&desk, "ui.attachments.preview_original", &args)["error"].is_object());
    }
}

#[test]
fn encrypted_migration_covers_legacy_attachments_waiting_for_resync() {
    let mut desk = fresh_book();
    desk.encrypt("evidence-fixture");
    let file = desk
        .base_path()
        .join("encrypted/attachments/p/abc-proof.pdf");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let proof = b"synthetic invoice";
    fs::write(&file, proof).unwrap();
    let item = json!({"id":"abc","profile_id":"p","attachment_type":"file","stored_relpath":"p/abc-proof.pdf",
        "sha256":kassiber_store::evidence::digest(proof),"size_bytes":proof.len(),"label":"proof"});
    desk.change(&format!("INSERT INTO book_reset_parked_rows(workspace_id,profile_id,table_name,row_json,transaction_ids_json,created_at)
        VALUES('w','p','attachments','{item}','[\"waiting\"]','fixed')"));
    assert!(!file.exists());
    let conn = desk.connection();
    let (bytes, metadata): (Vec<u8>, String) = conn
        .query_row(
            "SELECT content,row_json FROM parked_attachment_contents,book_reset_parked_rows",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(bytes, proof);
    let mut expected = item;
    expected["stored_relpath"] = Value::Null;
    assert_eq!(serde_json::from_str::<Value>(&metadata).unwrap(), expected);
}
