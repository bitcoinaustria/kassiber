//! Synthetic exports with two distinct purchases, two cross-source
//! overlaps and one renamed copy. Only a reviewed import can write the book.
#![cfg(feature = "test-harness")]

mod support;

use serde_json::{json, Value};
use std::fs;
use support::Desk;

const BITSTAMP: &str = include_str!("fixtures/smart_import/bitstamp.csv");
const BLOCKPIT: &str = include_str!("fixtures/smart_import/blockpit.csv");
const COINTRACKING: &str = include_str!("fixtures/smart_import/cointracking.csv");
const PREVIEW: &str = "ui.wallets.inbox_preview";
const SELECT: &str = "ui.wallets.inbox_select";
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
    fs::write(folder.join("f"), "seed,private-content-marker").unwrap();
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
    let daemon = ask(&desk, PREVIEW, &args);
    assert_eq!(daemon["kind"], PREVIEW, "{daemon}");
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
    let preview = ask(desk, PREVIEW, &json!({"paths":paths}));
    let files = preview["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["status"] == "ready")
        .map(|f| json!({"index":f["index"],"digest":f["digest"]}))
        .collect::<Vec<_>>();
    let mut args = json!({"paths":paths, "files":files,
        "expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let result = ask(desk, PLAN, &args);
    check_private(&result);
    assert_eq!(result["kind"], PLAN, "{result}");
    let data = &result["data"];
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
    let mut daemon = support::Daemon::spawn(desk, &[("KASSIBER_NO_EGRESS", "1")]);
    daemon.request(APPLY, "apply", Some(&args.to_string()));
    let result = serde_json::from_str(&daemon.terminal("apply")).unwrap();
    daemon.exit_cleanly();
    check_private(&result);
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
            include_str!("fixtures/smart_providers/binance.csv"),
            include_str!("fixtures/smart_providers/ledger.csv"),
            BITSTAMP,
            "seed,private-content-marker",
        ],
    );
    let before = desk.tables();
    let (plan, mut args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([2, 4, 5]), "{plan}");
    assert_eq!(plan["review"], json!([1, 3]));
    for row in plan["items"].as_array().unwrap() {
        assert_eq!(row["new_wallet"], true);
        assert_eq!(row["crypto"], row["index"] != 2);
        assert_eq!(row["imported"], 2);
    }
    assert_eq!(desk.tables(), before);
    args["selected"] = json!([2, 4]);
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["kind"], APPLY, "{receipt}");
    let data = &receipt["data"];
    assert_eq!(data["imported"], 4);
    assert_ne!(data["journals"]["status"], "failed", "{receipt}");
    let items = data["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for (row, expected) in items.iter().zip([2, 4]) {
        assert_eq!(row["index"], expected);
        assert_eq!(row["imported"], 2);
        let count: i64 = desk
            .connection()
            .query_row(
                "SELECT count(*) FROM import_batch_transactions WHERE batch_id=?",
                [row["batch_id"].as_str().unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);
    }
    let after = desk.tables();
    assert_eq!(after["wallets"].len(), 2);
    assert_eq!(after["transactions"].len(), 4);
    assert_eq!(after["import_batches"].len(), 2);
    assert_eq!(apply_folder(&desk, &args)["kind"], "error");
    assert_eq!(desk.tables(), after);

    // A fresh review can add the deferred Ledger file without duplicating
    // either of the wallets from the first approval.
    let (next, args) = folder_plan(&desk, &path);
    for row in next["items"].as_array().unwrap() {
        if row["index"] != 5 {
            assert_eq!(row["new_wallet"], false, "{next}");
            assert_eq!(row["imported"], 0, "{next}");
            assert_eq!(
                row["updated"].as_u64().unwrap() + row["skipped"].as_u64().unwrap(),
                2,
                "{next}"
            );
        }
    }
    let receipt = apply_folder(&desk, &args);
    assert_eq!(receipt["data"]["imported"], 2, "{receipt}");
    assert_eq!(
        receipt["data"]["updated"].as_u64().unwrap() + receipt["data"]["skipped"].as_u64().unwrap(),
        4
    );
    for row in receipt["data"]["items"].as_array().unwrap() {
        assert!(row["batch_id"].is_string());
    }
    let after = desk.tables();
    assert_eq!(after["wallets"].len(), 3);
    assert_eq!(after["transactions"].len(), 6);
    desk.change("UPDATE wallets SET config_json=json_set(config_json,'$.deprecated',1) WHERE kind='ledgerlive'");
    let (plan, _) = folder_plan(&desk, &path);
    assert!(plan["review"].as_array().unwrap().contains(&json!(5)));
}

#[test]
fn folder_conflicts_stay_out_of_bulk_selection_and_stale_or_invalid_requests_do_not_write() {
    let desk = fresh_book();
    let ledger = include_str!("fixtures/smart_providers/ledger.csv");
    let path = folder(
        &desk,
        &[
            BITSTAMP,
            &BLOCKPIT.replace(",600,", ",601,"),
            include_str!("fixtures/smart_providers/binance.csv"),
            ledger,
        ],
    );
    let before = desk.tables();
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    assert_eq!(args["selected"], json!([3, 4]));
    for (key, value) in [
        ("confirm", json!(false)),
        ("token", json!("tampered")),
        (
            "expected_scope",
            json!({"workspace_id":"w","profile_id":"other"}),
        ),
        ("selected", json!([1, 3])),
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
    let native = include_str!("fixtures/smart_providers/bitvavo.csv");
    let export = format!(
        "{}\n2024-01-02T09:00:00Z,Bitvavo,Trade,EUR,401,BTC,0.01,,,,sample-btc\n",
        BLOCKPIT.lines().next().unwrap()
    );
    let path = folder(&desk, &[native, &export]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(args["selected"], json!([1]), "{plan}");
    assert_eq!(plan["review"], json!([2]));

    let shifted = export.replace("09:00", "09:01");
    fs::write(path.join("2"), &shifted).unwrap();
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    assert_eq!(args["selected"], json!([]));

    for different in [
        shifted.replace("Bitvavo", "Kraken"),
        shifted.replace("sample-btc", "other:sample-btc"),
    ] {
        fs::write(path.join("2"), different).unwrap();
        let (plan, args) = folder_plan(&desk, &path);
        assert_eq!(args["selected"], json!([1, 2]), "{plan}");
    }
}

#[test]
fn bitvavo_buy_and_swap_with_a_shifted_principal_require_review() {
    let desk = fresh_book();
    let header = BLOCKPIT.lines().next().unwrap();
    let buy =
        format!("{header}\n2024-01-02T09:00:00Z,Bitvavo,Trade,EUR,401,BTC,0.01,,,,sample-btc\n");
    let swap =
        format!("{header}\n2024-01-02T09:01:00Z,Bitvavo,Trade,ETH,0.2,BTC,0.01,,,,sample-btc\n");
    let path = folder(&desk, &[&buy, &swap]);
    let (plan, mut args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    assert_eq!(args["selected"], json!([]));
    for index in [1, 2] {
        args["selected"] = json!([index]);
        assert_eq!(apply_folder(&desk, &args)["kind"], "error");
    }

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
    let native = include_str!("fixtures/smart_providers/bitfinex.csv");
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
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    assert_eq!(args["selected"], json!([]));
}

#[test]
fn folder_leaves_reused_provider_references_with_different_times_for_review() {
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[BITSTAMP, &BITSTAMP.replace("2024-01-02", "2024-01-03")],
    );
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]));
    assert_eq!(args["selected"], json!([]));

    // Another buy in the same time slot must not hide the reused ID.
    let another = BITSTAMP.replace("2,Main", "3,Main");
    let multiple = format!("{BITSTAMP}{}\n", another.lines().nth(1).unwrap());
    fs::write(path.join("1"), multiple).unwrap();
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]));
    assert_eq!(args["selected"], json!([]));
}

#[test]
fn folder_import_rolls_back_the_first_run_and_new_wallets_if_the_last_run_fails() {
    let desk = fresh_book();
    let path = folder(
        &desk,
        &[
            BITSTAMP,
            include_str!("fixtures/smart_providers/ledger.csv"),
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
                let before = desk.tables();
                fs::write(&copy, trade_workbook(&csv.replace("2023-", "2025-"))).unwrap();
                let (changed, args) = folder_plan(&desk, &copy);
                assert_eq!(changed["files"][0]["status"], "ready", "{changed}");
                assert_eq!(changed["review"], json!([1]), "{changed}");
                assert_eq!(args["selected"], json!([]));
                assert_eq!(desk.tables(), before);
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
fn historical_swaps_infer_scope_and_never_invent_prices() {
    let csv = include_str!("fixtures/smart_import/mixed.csv");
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
            include_str!("fixtures/smart_providers/ledger.csv"),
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
    assert_eq!(planned["review"], json!([1, 3]));
    assert_eq!(planned["items"][0]["label"], "Blockpit");
    assert_eq!(planned["items"][1]["label"], "Ledger Live");
    assert!(planned["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["save_sync_path"] == false));
    let token = planned["token"].as_str().unwrap();
    let chosen = ["--token", token, "--select", "2", "--select", "4"];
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
         FROM transactions WHERE wallet_id IN (SELECT id FROM wallets WHERE kind='blockpit')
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
    for export in [&other, &repriced] {
        assert_eq!(inspect(export)["review"], json!([1]));
    }
    let more = format!("{BITSTAMP}{}\n", other.lines().nth(1).unwrap());
    let plan = inspect(&more);
    assert_eq!(plan["items"][0]["new_wallet"], false, "{plan}");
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
        (include_str!("fixtures/smart_providers/ledger.csv"), "2024-01-05T02:00:00Z,BTC,IN,0.023,0,sample-added", 2),
        (include_str!("fixtures/smart_providers/binance.csv"), "100,2025-01-09 10:00:00,Spot,Deposit,BTC,0.03,", 2),
        (BITSTAMP, "3,Main Account,Market,Buy,2024-01-04T10:00:00Z,0.02000000,BTC,600.00,EUR,30000.00,EUR,0.00,EUR,9002", 1),
        (include_str!("fixtures/smart_providers/bitvavo.csv"), "Europe/Amsterdam,2024-07-12,02:00:00,buy,BTC,0.01,EUR,40000,EUR,-401.00,EUR,1.00,Completed,sample-added", 2),
        (include_str!("fixtures/smart_providers/bitfinex.csv"), "302,2024-12-31 23:50:00,2025-01-01 00:00:00,BTC,COMPLETED,0.05,0,bc1qsyntheticdestination,BB00000000000000000000000000000000000000000000000000000000000002,", 1),
        (include_str!("fixtures/smart_providers/bitcoinde.csv"), "2024-02-02 10:00:00;Kauf;BTC;TRADE2;;40000.00;BTC / EUR;0.01000000;400.00;EUR;0.00990000;398.00;EUR;0.00990000;0.01980000", 1),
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
    assert_eq!(plan["review"], json!([1, 2, 3]), "{plan}");
    assert_eq!(args["selected"], json!([]));
}

#[test]
fn ambiguous_tax_tool_purchases_in_one_export_stay_out_of_bulk_import() {
    let (header, row) = COINTRACKING.split_once('\n').unwrap();
    let a = format!("{header}\n{row}{}", row.replace("02-01T", "01-01T"));
    let b = format!("{header}\n{row}{row}{}", row.replace("02-01T", "03-01T"));
    let desk = fresh_book();
    let path = folder(&desk, &[&a, &b]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    assert_eq!(args["selected"], json!([]));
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
fn alternate_decimal_spelling_matches_but_a_second_changed_purchase_stops_the_plan() {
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
        let before = desk.tables();
        for change in [
            first.replacen(",Cash,", ",Elsewhere,", 1),
            first.replacen(",200,", ",510,", 1),
        ] {
            fs::write(path.join("1"), &change).unwrap();

            assert_eq!(folder_plan(&desk, &path).0["review"], json!([1]));
            assert_eq!(desk.tables(), before);
        }
    }
}

#[test]
fn the_same_movement_in_another_binance_account_is_not_an_export_version() {
    let desk = fresh_book();
    let original = include_str!("fixtures/smart_providers/binance.csv");
    let second = format!(
        "{}200,2025-01-09 10:00:00,Spot,Deposit,BTC,0.03,\n",
        original.replace("100,2025-", "200,2025-")
    );
    let path = folder(&desk, &[original, &second]);
    let (plan, args) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    assert_eq!(args["selected"], json!([]));
    fs::rename(path.join("2"), desk.base_path().join("second")).unwrap();
    let (_, args) = folder_plan(&desk, &path);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 2);
    fs::write(path.join("1"), &second).unwrap();
    assert_eq!(folder_plan(&desk, &path).0["review"], json!([1]));
}

#[test]
fn a_later_version_cannot_hide_a_changed_leg_or_an_excluded_match() {
    let desk = fresh_book();
    let original = stamp_history(&[1, 2, 3]);
    let changed = stamp_history(&[2, 3, 4]).replacen("0.00,EUR,912", "1.00,EUR,912", 1);
    let path = folder(&desk, &[&original, &changed]);
    let (plan, _) = folder_plan(&desk, &path);
    assert_eq!(plan["review"], json!([1, 2]), "{plan}");
    fs::rename(path.join("2"), desk.base_path().join("later")).unwrap();
    let (_, args) = folder_plan(&desk, &path);
    assert_eq!(apply_folder(&desk, &args)["data"]["imported"], 3);
    desk.change("UPDATE transactions SET excluded=1");
    fs::write(path.join("1"), stamp_history(&[3, 4])).unwrap();
    assert_eq!(folder_plan(&desk, &path).0["review"], json!([1]));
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

#[test]
fn public_wallet_selection_returns_only_a_rechecked_watch_only_policy() {
    let desk = fresh_book();
    let before = desk.tables();
    let file = desk.base_path().join("private-path.txt");
    let policy = "wpkh(xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A/0/*)";
    fs::write(&file, format!("# password: private-comment\n{policy}")).unwrap();
    let result = ask(&desk, PREVIEW, &json!({"paths":[file]}));
    let item = &result["data"]["files"][0];
    assert_eq!(item["format"], "wallet_material", "{result}");
    assert!(!result.to_string().contains("xpub"));
    assert!(!result.to_string().contains("private-"));
    let args = json!({"paths":[file],"index":1,"digest":item["digest"],"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let selected = ask(&desk, SELECT, &args);
    assert_eq!(selected["data"]["source_format"], "wallet_material");
    assert!(selected["data"]["wallet_material"]
        .as_str()
        .unwrap()
        .starts_with("wpkh(xpub"));
    assert_eq!(selected["data"].as_object().unwrap().len(), 2);
    assert!(!selected.to_string().contains("private-"));
    fs::write(&file, format!("{policy}\nseed: private-new")).unwrap();
    assert_eq!(
        ask(&desk, SELECT, &args)["error"]["code"],
        "import_preview_stale"
    );
    assert_eq!(before, desk.tables());
}

#[test]
fn statement_selection_returns_only_transient_payments_and_rechecks_bytes() {
    let desk = fresh_book();
    let before = desk.tables();
    let file = desk.base_path().join("private-path.csv");
    let csv = "Booking Date;Amount;Currency;Reference\n2025-04-03;-395.00;EUR;private-text\n";
    fs::write(&file, csv).unwrap();
    let result = ask(&desk, PREVIEW, &json!({"paths":[file]}));
    let item = &result["data"]["files"][0];
    assert_eq!(item["format"], "bank_csv", "{result}");
    assert_eq!(item["status"], "needs_input");
    assert!(!result.to_string().contains("private-"));
    let args = json!({"paths":[file],"index":1,"digest":item["digest"],"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let selected = ask(&desk, SELECT, &args);
    assert_eq!(
        selected["data"],
        json!({"source_format":"bank_csv","payment_rows":[
            {"position":2,"booking_date":"2025-04-03","amount":"-395.00","currency":"EUR"}
        ]}),
        "{selected}"
    );
    fs::write(&file, csv.replace("395", "396")).unwrap();
    assert_eq!(
        ask(&desk, SELECT, &args)["error"]["code"],
        "import_preview_stale"
    );
    assert_eq!(before, desk.tables());
}

#[test]
fn isolated_reader_returns_only_public_policy_and_never_opens_sparrow_secrets() {
    let desk = fresh_book();
    let before = desk.tables();
    let root = desk.base_path();
    let hot = root.join("private-marker");
    let other = root.join("encrypted.mv.db");
    let xpub = "xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A";
    let payload = json!({"wallet_type":"standard","use_encryption":true,
        "keystore":{"type":"bip32","xpub":xpub,"seed":"private-seed","xprv":"private-key","passphrase":"private-phrase"},
        "labels":{"addr":"private-label"}});
    fs::write(&hot, payload.to_string()).unwrap();
    fs::write(
        &other,
        b"H2encrypt\n12345678SPRW1\n0123456789abcdefprivate-marker",
    )
    .unwrap();
    let files = json!({"paths":[hot,other]});
    let result = ask(&desk, PREVIEW, &files);
    let cli = desk
        .command(&[
            "wallets",
            "inbox-preview",
            "--path",
            hot.to_str().unwrap(),
            "--path",
            other.to_str().unwrap(),
        ])
        .env("KASSIBER_NO_EGRESS", "1")
        .output()
        .unwrap();
    assert!(cli.status.success());
    for bytes in [&cli.stdout, &cli.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains("private-") && !text.contains("xpub"));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()["data"],
        result["data"]
    );
    assert!(!result.to_string().contains("private-"));
    assert!(!result.to_string().contains("xpub"));
    let items = &result["data"]["files"];
    assert_eq!(items[0]["reason"], "public_only", "{result}");
    assert_eq!(items[1]["reason"], "unlock_sparrow");
    assert!(items[1].get("digest").is_none());
    let args = json!({"paths":[hot,other],"index":1,"digest":items[0]["digest"],"expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let selected = ask(&desk, SELECT, &args);
    assert!(!selected.to_string().contains("private-"));
    let data = &selected["data"];
    assert_eq!(data.as_object().unwrap().len(), 2);
    assert_eq!(data["source_format"], "wallet_material");
    assert!(data["wallet_material"]
        .as_str()
        .unwrap()
        .starts_with(&format!("pkh({xpub}/<0;1>/*)#")));
    assert_eq!(fs::read_to_string(&hot).unwrap(), payload.to_string());
    fs::write(&hot, json!({"seed":"private-seed"}).to_string()).unwrap();
    let stale = ask(&desk, SELECT, &args);
    assert_eq!(stale["error"]["code"], "import_preview_stale");
    assert!(!stale.to_string().contains("private-"));
    assert_eq!(before, desk.tables());
}
