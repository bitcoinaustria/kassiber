//! Plan 25. Synthetic exports with two distinct purchases, two cross-source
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

fn ask(desk: &Desk, kind: &str, args: &Value) -> Value {
    let record = desk.ask(kind, &args.to_string());
    serde_json::from_str(&kassiber_pyjson::dumps(&record, &Default::default()).unwrap()).unwrap()
}

#[test]
fn same_offline_preview_on_both_surfaces_then_handoff_rejects_stale_bytes() {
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
    let select = json!({"paths":[folder],"index":1,"digest":files[0]["digest"]});
    let selected = ask(&desk, SELECT, &select);
    assert_eq!(selected["kind"], SELECT, "{selected}");
    let handoff = &selected["data"];
    assert_eq!(handoff["source_file"], json!(original));
    assert_eq!(handoff["source_format"], "bitstamp_csv");
    let preview = ask(&desk, "ui.wallets.import_preview", handoff);
    assert_eq!(
        preview["data"]["preview_token"], handoff["preview_token"],
        "{preview}"
    );
    fs::write(original, BITSTAMP.replace("600.00", "610.00")).unwrap();
    for response in [
        ask(&desk, SELECT, &select),
        ask(&desk, "ui.wallets.import_preview", handoff),
    ] {
        assert_eq!(
            response["error"]["code"], "import_preview_stale",
            "{response}"
        );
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
    let args = json!({"paths":[file],"index":1,"digest":item["digest"]});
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
    let args = json!({"paths":[file],"index":1,"digest":item["digest"]});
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
fn choose_one_complete_source_then_repeat_in_every_order() {
    let desk = fresh_book();
    let mut files = vec![];
    for (name, body) in [("stamp", BITSTAMP), ("ct", COINTRACKING), ("bp", BLOCKPIT)] {
        let file = desk.base_path().join(name);
        fs::write(&file, body).unwrap();
        files.push(file);
    }
    let orders = [
        [0, 1, 2],
        [2, 1, 0],
        [1, 0, 2],
        [0, 2, 1],
        [1, 2, 0],
        [2, 0, 1],
    ];
    for (attempt, order) in orders.into_iter().enumerate() {
        let index = order.iter().position(|&i| i == 2).unwrap() + 1;
        let files = order.map(|i| &files[i]);
        let response = ask(&desk, PREVIEW, &json!({"paths":files}));
        let item = &response["data"]["files"][index - 1];
        assert_eq!(item["format"], "blockpit_csv");
        assert_eq!(item["overlaps"].as_array().unwrap().len(), 2);
        for row in response["data"]["files"].as_array().unwrap() {
            assert_eq!(row["suggested_source"], index, "{response}");
        }
        // The owner chooses Blockpit alone, deferring both competing exports.
        let selected = ask(
            &desk,
            SELECT,
            &json!({"paths":files,"index":index,"digest":item["digest"]}),
        );
        let mut args = selected["data"].clone();
        if attempt == 0 {
            let mut create = args.clone();
            create["kind"] = json!("blockpit");
            create["label"] = json!("Past purchases");
            let result = ask(&desk, "ui.wallets.create", &create);
            assert_eq!(result["kind"], "ui.wallets.create", "{result}");
        }
        args["wallet"] = json!("Past purchases");
        // The import closes its daemon. Reopen for the repeat.
        let mut daemon = support::Daemon::spawn(&desk, &[]);
        daemon.request("ui.wallets.import_file", "apply", Some(&args.to_string()));
        let applied: Value = serde_json::from_str(&daemon.terminal("apply")).unwrap();
        daemon.exit_cleanly();
        assert_eq!(applied["kind"], "ui.wallets.import_file", "{applied}");
        assert_eq!(
            applied["data"]["imported"],
            if attempt == 0 { 2 } else { 0 }
        );
        assert_ne!(applied["data"]["journals"]["status"], "failed", "{applied}");
        let amounts: (i64, i64, i64) = desk.connection().query_row(
            "SELECT count(*),sum(amount),sum(CAST(fiat_value_exact AS INTEGER))
             FROM transactions WHERE wallet_id IN (SELECT id FROM wallets WHERE label='Past purchases')
             AND asset='BTC' AND direction='inbound' AND fiat_currency='EUR' AND fee=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(amounts, (2, 3_000_000_000, 800));
    }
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

#[test]
fn historical_swaps_infer_scope_and_never_invent_prices() {
    let csv = include_str!("fixtures/smart_import/mixed.csv");
    let rows = csv
        .lines()
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let rows = rows.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let xlsx = kassiber_test_support::xlsx::workbook(&[("Trades", &rows)]);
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
        let selected = ask(
            &desk,
            SELECT,
            &json!({"paths":[file],"index":1,"digest":item["digest"]}),
        );
        let mut args = selected["data"].clone();
        let review = ask(&desk, "ui.wallets.import_preview", &args);
        assert_eq!(review["data"]["choice"], true, "{review}");
        assert_eq!(review["data"]["bitcoin_only"], false, "{review}");
        assert_eq!(before, desk.tables());
        let mut create = args.clone();
        create["label"] = json!("Past trades");
        create["kind"] = json!("cointracking");
        create["asset_scope"] = json!("crypto");
        let result = ask(&desk, "ui.wallets.create", &create);
        assert_eq!(result["kind"], "ui.wallets.create", "{result}");
        args["wallet"] = json!("Past trades");
        for expected in [6, 0] {
            let mut daemon = support::Daemon::spawn(&desk, &[]);
            daemon.request("ui.wallets.import_file", "apply", Some(&args.to_string()));
            let result: Value = serde_json::from_str(&daemon.terminal("apply")).unwrap();
            daemon.exit_cleanly();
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
    let args = json!({"paths":[hot,other],"index":1,"digest":items[0]["digest"]});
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

#[test]
fn more_sources_repeat_into_the_matched_wallet_without_changing_scope() {
    for (source, format, kind, count, crypto) in [
        (
            include_str!("fixtures/smart_providers/binance.csv"),
            "binance_history_csv",
            "binance",
            2,
            true,
        ),
        (
            include_str!("fixtures/smart_providers/bitvavo.csv"),
            "bitvavo_csv",
            "bitvavo",
            2,
            true,
        ),
        (
            include_str!("fixtures/smart_providers/bitcoinde.csv"),
            "bitcoinde_csv",
            "bitcoinde",
            1,
            false,
        ),
        (
            include_str!("fixtures/smart_providers/bitfinex.csv"),
            "bitfinex_csv",
            "bitfinex",
            1,
            false,
        ),
        (
            include_str!("fixtures/smart_providers/ledger.csv"),
            "ledgerlive_csv",
            "ledgerlive",
            2,
            true,
        ),
    ] {
        let desk = fresh_book();
        let file = desk.base_path().join("pick");
        fs::write(&file, source).unwrap();
        let before = desk.tables();
        let inspection = ask(&desk, PREVIEW, &json!({"paths":[file]}));
        let item = &inspection["data"]["files"][0];
        assert_eq!(item["format"], format, "{inspection}");
        assert_eq!(item["status"], "ready", "{inspection}");
        assert_eq!(item["reason"] == "crypto_history", crypto, "{inspection}");
        let pick = json!({"paths":[file],"index":1,"digest":item["digest"]});
        let selected = ask(&desk, SELECT, &pick);
        let mut args = selected["data"].clone();
        assert!(args.get("suggested_wallet").is_none());
        let check = ask(&desk, "ui.wallets.import_preview", &args);
        assert_eq!(
            check["data"]["preview_token"], args["preview_token"],
            "{format} {check}"
        );
        assert_eq!(before, desk.tables());
        let mut create = args.clone();
        create["kind"] = json!(kind);
        create["label"] = json!("History");
        if crypto {
            create["asset_scope"] = json!("crypto");
        }
        let result = ask(&desk, "ui.wallets.create", &create);
        assert_eq!(result["kind"], "ui.wallets.create", "{format} {result}");
        args["wallet"] = json!("History");
        for expected in [count, 0] {
            let mut daemon = support::Daemon::spawn(&desk, &[]);
            daemon.request("ui.wallets.import_file", "apply", Some(&args.to_string()));
            let applied: Value = serde_json::from_str(&daemon.terminal("apply")).unwrap();
            daemon.exit_cleanly();
            assert_eq!(applied["data"]["imported"], expected, "{format} {applied}");
            let repeat = ask(&desk, SELECT, &pick);
            let id: String = desk
                .connection()
                .query_row("SELECT id FROM wallets WHERE label='History'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(repeat["data"]["suggested_wallet"], id, "{format} {repeat}");
            assert_eq!(repeat["data"]["match_reason"], "same_file");
            args["wallet"] = json!(id);
        }
        fs::write(&file, format!("{source}\n")).unwrap();
        assert_eq!(
            ask(&desk, SELECT, &pick)["error"]["code"],
            "import_preview_stale"
        );
    }
}

#[test]
fn exchange_account_matching_uses_provider_ids_and_refuses_competing_wallets() {
    let desk = fresh_book();
    let file = desk.base_path().join("history");
    let inspect = |body: &str| {
        fs::write(&file, body).unwrap();
        let preview = ask(&desk, PREVIEW, &json!({"paths":[file]}));
        let digest = &preview["data"]["files"][0]["digest"];
        assert!(digest.is_string(), "{preview}");
        let selected = ask(
            &desk,
            SELECT,
            &json!({"paths":[file],"digest":digest,"index":1}),
        );
        assert_eq!(selected["kind"], SELECT, "{selected}");
        selected["data"].clone()
    };
    let mut args = inspect(BITSTAMP);
    let mut create = args.clone();
    create["label"] = json!("Bitstamp first");
    create["kind"] = json!("bitstamp");
    let result = ask(&desk, "ui.wallets.create", &create);
    assert_eq!(result["kind"], "ui.wallets.create", "{result}");
    args["wallet"] = json!("Bitstamp first");
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    daemon.request("ui.wallets.import_file", "apply", Some(&args.to_string()));
    let result: Value = serde_json::from_str(&daemon.terminal("apply")).unwrap();
    daemon.exit_cleanly();
    assert_eq!(result["data"]["imported"], 1, "{result}");
    let repriced = BITSTAMP
        .replace("600.00", "800.00")
        .replace("30000.00", "40000.00");
    assert!(inspect(&repriced).get("suggested_wallet").is_none());
    let other = BITSTAMP.replace("2,Main", "3,Main");
    assert!(inspect(&other).get("suggested_wallet").is_none());
    let more = format!(
        "{BITSTAMP}{}\n",
        other
            .lines()
            .nth(1)
            .unwrap()
            .replace("2024-01-02", "2024-02-02")
    );
    let expanded = inspect(&more);
    assert_eq!(expanded["match_reason"], "provider_id", "{expanded}");
    let second = other.replace("2024-01-02", "2024-02-02");
    let mut args = inspect(&second);
    create = args.clone();
    create["label"] = json!("Bitstamp second");
    create["kind"] = json!("bitstamp");
    let result = ask(&desk, "ui.wallets.create", &create);
    assert_eq!(result["kind"], "ui.wallets.create", "{result}");
    args["wallet"] = json!("Bitstamp second");
    let mut daemon = support::Daemon::spawn(&desk, &[]);
    daemon.request("ui.wallets.import_file", "apply", Some(&args.to_string()));
    let result: Value = serde_json::from_str(&daemon.terminal("apply")).unwrap();
    daemon.exit_cleanly();
    assert_eq!(result["data"]["imported"], 1, "{result}");
    assert!(inspect(&more).get("suggested_wallet").is_none());
}
