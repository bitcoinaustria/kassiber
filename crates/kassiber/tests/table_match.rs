//! Matching a table and importing it, through the daemon and the CLI: what
//! is booked once is never booked again, however the file is read later.
#![cfg(feature = "test-harness")]

mod support;

use serde_json::{json, Value};
use sha2::Digest;
use support::{Daemon, Desk};

const MATCH: &str = "ui.wallets.table_match";
const FILE: &str = "Zeitpunkt;Vorgang;Stück;Kurswert EUR;Entgelt EUR;Beleg
03.04.2025;Ankauf;0,01000000;600,00;1,20;A-1041
15.05.2025;Abverkauf;0,00500000;350,00;0,70;A-1077
02.06.2025;Umbuchung;0,00250000;;;A-1102
19.06.2025;Ankauf;0,02000000;1.820,00;3,10;A-1130
19.06.2025;Ankauf;0,02000000;1.820,00;3,10;A-1130
";

fn ask(desk: &Desk, kind: &str, args: &Value) -> Value {
    let record = desk.ask(kind, &args.to_string());
    serde_json::from_str(&kassiber_pyjson::dumps(&record, &Default::default()).unwrap()).unwrap()
}
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for part in bytes.chunks(3) {
        let n = part.iter().fold(0, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for at in 0..4 {
            out.push(if at <= part.len() {
                char::from(DIGITS[(n >> (18 - 6 * at) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}
fn book() -> Desk {
    let desk = Desk::with_seed(
        "table_match_unrecorded",
        Some(
            "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
         VALUES('p','w','Book','EUR','at','2025');
         INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('otc','w','p','OTC','custom','{}','2025');",
        ),
    );
    desk.change("INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) SELECT 'treasury',workspace_id,id,'treasury','Treasury','asset','BTC','fixed' FROM profiles LIMIT 1");
    desk
}
#[test]
fn bearer_tokens_cannot_be_kept_as_mapping_labels() {
    let token = format!("cashuB{}", "x".repeat(75));
    for encrypted in [false, true] {
        let mut desk = book();
        if encrypted {
            desk.encrypt("mapping-fixture");
        }
        for (key, answer) in [("kinds", "Deposit"), ("statuses", "final")] {
            let args = json!({"filename":"otc.csv","source_bytes_base64":base64(FILE.as_bytes()),"plan":{(key):{(token.clone()):answer}}});
            let reply = ask(&desk, MATCH, &args);
            assert_eq!(reply["kind"], "error", "{reply}");
            assert!(!reply.to_string().contains(&token));
        }
    }
}

fn match_file(desk: &Desk, plan: Option<&Value>) -> Value {
    let bytes = base64(FILE.as_bytes());
    let args = json!({"filename": "otc.csv", "source_bytes_base64": bytes, "plan": plan});
    let answer = ask(desk, MATCH, &args);
    assert_eq!(answer["kind"], MATCH, "{answer}");
    answer["data"].clone()
}
/// The files by number and digest, as a preview or a match names them.
fn bound(files: &[&std::path::Path]) -> Value {
    let digest = |path: &std::path::Path| -> String {
        let bytes = std::fs::read(path).unwrap();
        let hash = sha2::Sha256::digest(bytes);
        hash.iter().map(|b| format!("{b:02x}")).collect()
    };
    (1..)
        .zip(files)
        .map(|(at, path)| json!({"index": at, "digest": digest(path)}))
        .collect()
}
/// Requests of one daemon session.
struct Session(Daemon, usize);
impl Session {
    fn new(desk: &Desk) -> Self {
        Self(Daemon::spawn(desk, &[("KASSIBER_NO_EGRESS", "1")]), 0)
    }
    fn ask(&mut self, kind: &str, args: &Value) -> Value {
        self.1 += 1;
        let id = format!("r{}", self.1);
        self.0.request(kind, &id, Some(&args.to_string()));
        serde_json::from_str(&self.0.terminal(&id)).unwrap()
    }
    /// Plans a drop and confirms all of its items.
    fn drop(&mut self, files: &[&std::path::Path], choices: Value) -> Value {
        let mut args = json!({"paths": files, "choices": choices, "files": bound(files),
            "expected_scope": {"workspace_id": "w", "profile_id": "p"}});
        let plan = self.ask("ui.wallets.inbox_plan", &args);
        assert_eq!(plan["kind"], "ui.wallets.inbox_plan", "{plan}");
        let plan = &plan["data"];
        let items = plan["items"].as_array().unwrap();
        if items.is_empty() {
            return plan.clone();
        }
        args["token"] = plan["token"].clone();
        args["confirm"] = json!(true);
        args["selected"] = items.iter().map(|item| item["index"].clone()).collect();
        let done = self.ask("ui.wallets.inbox_apply", &args);
        assert_eq!(done["kind"], "ui.wallets.inbox_apply", "{done}");
        done["data"].clone()
    }
}
fn drop(desk: &Desk, files: &[&std::path::Path], choices: Value) -> Value {
    Session::new(desk).drop(files, choices)
}
fn file(desk: &Desk, name: &str, text: &str) -> std::path::PathBuf {
    let path = desk.base_path().join(name);
    std::fs::write(&path, text).unwrap();
    path
}
fn import(desk: &Desk, plan: &Value, overlap: Option<&str>) -> Value {
    let path = file(desk, "otc.csv", FILE);
    let choice = json!({"index": 1, "wallet": "otc", "columns": plan, "overlap": overlap});
    drop(desk, &[&path], json!([choice]))
}
/// What the book counts, in BTC: the rows it holds for review count nothing.
fn counted(desk: &Desk) -> f64 {
    let sum: i64 = desk
        .connection()
        .query_row(
            "SELECT COALESCE(SUM(CASE direction WHEN 'inbound' THEN amount ELSE -amount END),0)
             FROM transactions WHERE excluded=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    sum as f64 / 1e11
}
/// The book without what only repeats it or counts changes.
fn kept(desk: &Desk) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut tables = desk.tables();
    tables.retain(|name, _| {
        name != "profiles"
            && !["journal_", "chain_index_", "freshness_"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
    });
    tables
}
fn stored(desk: &Desk) -> Vec<String> {
    let conn = desk.connection();
    let mut query = conn
        .prepare("SELECT kind||' '||direction||' '||amount FROM transactions ORDER BY occurred_at,amount")
        .unwrap();
    let rows = query.query_map([], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

#[test]
fn a_file_is_booked_once_however_often_and_however_it_is_read() {
    let desk = book();
    let before = desk.tables();
    let first = match_file(&desk, None);
    assert_eq!(desk.tables(), before, "matching writes nothing");
    assert_eq!(first["remembered"], false);
    assert_eq!(first["counts"]["ready"], 4);
    assert_eq!(first["questions"][0]["value"], "Umbuchung");

    // The open row stays out; two equal rows are two purchases.
    let done = import(&desk, &first["plan"], None);
    assert_eq!(done["imported"], 4, "{done}");
    assert_eq!(
        done["items"][0]["left_out"],
        json!([{"reason": "label", "count": 1}])
    );
    assert_eq!(done["items"][0]["wallet_id"], "otc");
    let booked = stored(&desk);
    assert_eq!(booked.len(), 4);

    // The same file again: known columns, nothing new.
    let again = match_file(&desk, None);
    assert_eq!(again["remembered"], true);
    let repeat = import(&desk, &again["plan"], None);
    assert_eq!(repeat["imported"], 0, "{repeat}");
    assert_eq!(repeat["skipped"], 4, "{repeat}");
    assert_eq!(stored(&desk), booked);

    // The answer adds only the row that was missing, and is remembered.
    let mut plan = again["plan"].clone();
    plan["kinds"] = json!({"Umbuchung": "Withdrawal"});
    let answered = match_file(&desk, Some(&plan));
    assert_eq!(answered["counts"]["ready"], 5);
    let added = import(&desk, &answered["plan"], None);
    assert_eq!(added["imported"], 1, "{added}");
    let five = stored(&desk);
    assert_eq!(five.len(), 5);
    assert_eq!(five.iter().filter(|r| r.contains("withdrawal")).count(), 1);
    assert_eq!(match_file(&desk, None)["questions"], json!([]));

    // Another reading of the same rows is no set of new rows: another unit,
    // another direction. The book's version stands, or nothing is imported.
    let mut sats = answered["plan"].clone();
    sats["columns"][2]["unit"] = json!("SATS");
    let mut inbound = answered["plan"].clone();
    inbound["kinds"] = json!({"Umbuchung": "Deposit"});
    for reading in [&sats, &inbound] {
        let asked = import(&desk, reading, None);
        assert_eq!(asked["decisions"][0]["need"], "overlap", "{asked}");
        assert_eq!(stored(&desk), five);
        let left = import(&desk, reading, Some("import"));
        assert_eq!(left["imported"], 0, "{left}");
        assert_eq!(stored(&desk), five);
        // Into another wallet they are the same rows still.
        let path = desk.base_path().join("otc.csv");
        let other = json!([{"index": 1, "wallet": "new", "columns": reading}]);
        let before = counted(&desk);
        drop(&desk, &[&path], other);
        assert_eq!(counted(&desk), before);
        desk.change("DELETE FROM transactions WHERE wallet_id<>'otc'");
    }
}

const TABLE: &str = "Zeitpunkt,Vorgang,Menge BTC,Gegenwert EUR
2024-01-02 10:00:00,Kauf,0.02,600
2024-03-01 09:00:00,Kauf,0.01,500
";
#[test]
fn a_confirmed_layout_needs_a_prior_row_and_a_complete_reading_to_run_on_drop() {
    let desk = book();
    let mut session = Session::new(&desk);
    let path = file(&desk, "otc.csv", TABLE);
    let plain = session.drop(&[&path], json!([]));
    assert_eq!(plain["decisions"][0]["need"], "columns", "{plain}");
    let first = session.drop(&[&path], json!([{"index":1,"columns":{},"wallet":"otc"}]));
    assert_eq!(first["items"][0]["imported"], 2, "{first}");
    let more = format!("{TABLE}2024-04-04 10:00:00,Kauf,0.04,900\n");
    for other in [
        TABLE.replace("2024-", "2023-"),
        format!("{TABLE}2024-04-04,Kauf,?,900\n"),
        more.replace("Gegenwert EUR", "Gegenwert USD"),
    ] {
        let path = file(&desk, "otc.csv", &other);
        let unsure = session.drop(&[&path], json!([]));
        assert_eq!(unsure["decisions"][0]["need"], "columns", "{unsure}");
        assert_eq!(unsure["items"], json!([]));
    }
    let path = file(&desk, "another-name.csv", &more);
    let next = session.drop(&[&path], json!([]));
    assert_eq!(next["items"][0]["wallet_id"], "otc", "{next}");
    assert_eq!(next["items"][0]["imported"], 1, "{next}");
    assert_eq!(next["items"][0]["skipped"], 2, "{next}");
    let again = session.drop(&[&path], json!([]));
    assert_eq!(again["items"][0]["imported"], 0, "{again}");

    let rows = more
        .lines()
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let rows = rows.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let path = desk.base_path().join("export.xlsx");
    for sheets in [
        vec![("First", rows.as_slice()), ("Second", rows.as_slice())],
        vec![("First", rows.as_slice())],
    ] {
        std::fs::write(&path, kassiber_test_support::xlsx::workbook(&sheets)).unwrap();
        let sheet = session.drop(&[&path], json!([]));
        if sheets.len() == 1 {
            assert_eq!(sheet["items"][0]["skipped"], 3, "{sheet}");
        } else {
            assert_eq!(sheet["decisions"][0]["need"], "columns", "{sheet}");
        }
    }
}

#[test]
fn a_new_filename_and_a_shared_mapping_leave_the_destination_to_transaction_evidence() {
    let desk = book();
    let mut session = Session::new(&desk);
    let first = file(&desk, "earlier.csv", TABLE);
    let later = file(&desk, "later.csv", &TABLE.replace("2024-", "2023-"));
    session.drop(&[&first], json!([{"index":1,"columns":{},"wallet":"otc"}]));
    session.drop(
        &[&later],
        json!([{"index":1,"columns":{},"wallet":"new","label":"Other"}]),
    );
    let more = file(
        &desk,
        "renamed.csv",
        &format!("{TABLE}2024-06-01 10:00:00,Kauf,0.04,900\n"),
    );
    let result = session.drop(
        &[&more],
        json!([{"index":1,"columns":{},"label":"renamed"}]),
    );
    assert_eq!(result["items"][0]["imported"], 1, "{result}");
    assert_eq!(result["items"][0]["wallet_id"], "otc", "{result}");
    let totals: (i64, i64, i64) = desk
        .connection()
        .query_row(
            "SELECT count(*),sum(wallet_id='otc'),count(DISTINCT wallet_id) FROM transactions",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(totals, (5, 3, 2));
}

#[test]
fn remembered_columns_never_join_two_wallets_or_override_a_changed_file() {
    let desk = book();
    let mut session = Session::new(&desk);
    let path = file(&desk, "desk.csv", TABLE);
    let first = session.drop(&[&path], json!([{"index":1,"columns":{},"wallet":"otc"}]));
    assert_eq!(first["items"][0]["imported"], 2, "{first}");
    let more = format!("{TABLE}2024-06-01 10:00:00,Kauf,0.04,900\n");
    std::fs::write(&path, &more).unwrap();
    let mut args = json!({"paths":[path],"files":bound(&[&path]),
        "expected_scope":{"workspace_id":"w","profile_id":"p"}});
    let planned = session.ask("ui.wallets.inbox_plan", &args);
    assert_eq!(planned["data"]["items"][0]["imported"], 1, "{planned}");
    args["token"] = planned["data"]["token"].clone();
    args["confirm"] = json!(true);
    args["selected"] = json!([1]);
    let other = TABLE.replace("2024-", "2023-");
    std::fs::write(&path, &other).unwrap();
    let refused = session.ask("ui.wallets.inbox_apply", &args);
    assert_eq!(
        refused["error"]["details"]["cause"], "files_changed",
        "{refused}"
    );
    let second = session.drop(
        &[&path],
        json!([{"index":1,"columns":{},"wallet":"new","label":"Other"}]),
    );
    assert_eq!(second["items"][0]["imported"], 2, "{second}");
    let combined = format!("{more}{}", other.split_once('\n').unwrap().1);
    std::fs::write(&path, combined).unwrap();
    let conflict = session.drop(&[&path], json!([]));
    assert_eq!(conflict["items"], json!([]), "{conflict}");
    assert_eq!(conflict["decisions"][0]["need"], "columns", "{conflict}");
    assert_eq!(
        desk.connection()
            .query_row("SELECT COUNT(*) FROM transactions", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        4
    );
}

const EXCHANGE: &str = "ID,Account,Type,Subtype,Datetime,Amount,Amount currency,Value,Value currency,Rate,Rate currency,Fee,Fee currency,Order ID
2,Main Account,Market,Buy,2024-01-02T10:00:00Z,0.02000000,BTC,600.00,EUR,30000.00,EUR,0.00,EUR,9001
";

#[test]
fn a_table_and_the_exchanges_own_export_count_a_purchase_once() {
    for clock in ["10:00:00", "11:00:00", ""] {
        let text = match clock {
            "" => TABLE.replace(" 10:00:00", "").replace(" 09:00:00", ""),
            clock => TABLE.replace("10:00:00", clock),
        };
        for (table_first, same_wallet) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let case = format!("{clock:?} table first {table_first} same wallet {same_wallet}");
            let desk = book();
            let table = file(&desk, "table.csv", &text);
            let native = file(&desk, "exchange.csv", EXCHANGE);
            let wallet = if same_wallet { "otc" } else { "new" };
            let columns = json!([{"index": 1, "wallet": "otc", "columns": {}}]);
            let own = json!([{"index": 1, "wallet": wallet}]);
            let second = if table_first {
                drop(&desk, &[&table], columns);
                drop(&desk, &[&native], own)
            } else {
                drop(&desk, &[&native], own);
                drop(&desk, &[&table], columns)
            };
            assert_eq!(counted(&desk), 0.03, "{case} {second}");
            // The row is held with the one it repeats, or stays out.
            let item = &second["items"][0];
            if item["held"].is_null() {
                assert!(!same_wallet && clock == "10:00:00", "{case} {item}");
                assert_eq!(item["in_book"], 1, "{case} {item}");
            } else {
                assert_eq!(item["held"], 1, "{case} {item}");
                assert_eq!(item["held_rows"][0]["reason"], "repeats", "{case} {item}");
                assert_eq!(
                    item["held_rows"][0]["other"]["amount"], "0.02",
                    "{case} {item}"
                );
            }
            // Dropped again, nothing moves.
            drop(
                &desk,
                &[&table],
                json!([{"index": 1, "wallet": "otc", "columns": {}}]),
            );
            drop(&desk, &[&native], json!([]));
            assert_eq!(counted(&desk), 0.03, "{case} again");
        }
    }
}

#[test]
fn a_held_row_counts_in_place_of_the_one_it_repeats() {
    let held = |desk: &Desk| -> String {
        let sql = "SELECT id FROM transactions WHERE excluded<>0 AND review_status='review'";
        desk.connection().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let hour_off = TABLE.replace("10:00:00", "11:00:00");
    // The table's row waits, and stands for the exchange's once it is counted.
    let desk = book();
    let native = file(&desk, "exchange.csv", EXCHANGE);
    let table = file(&desk, "table.csv", &hour_off);
    drop(&desk, &[&native], json!([]));
    drop(&desk, &[&table], json!([{"index": 1, "columns": {}}]));
    let count = json!({"transaction": held(&desk), "excluded": false});
    let done = ask(&desk, "ui.transactions.metadata.update", &count);
    assert!(done["data"]["set_aside"].is_string(), "{done}");
    assert_eq!(counted(&desk), 0.03);
    // Dropped again, the answer stands.
    drop(&desk, &[&table], json!([{"index": 1, "columns": {}}]));
    drop(&desk, &[&native], json!([]));
    assert_eq!(counted(&desk), 0.03);

    // A row held for another reason meets the table that came after it.
    let desk = book();
    let native = file(&desk, "exchange.csv", EXCHANGE);
    let wallet = "Operation Date,Currency Ticker,Operation Type,Operation Amount,Operation Fees,Operation Hash\n2024-01-02T10:00:00Z,BTC,IN,0.03,0,\n";
    let wallet = file(&desk, "wallet.csv", wallet);
    let table = "Date,Type,Amount BTC\n2024-01-02 11:00,Deposit,0.03\n";
    let table = file(&desk, "table.csv", table);
    drop(&desk, &[&native], json!([]));
    drop(&desk, &[&wallet], json!([]));
    let waits = held(&desk);
    drop(&desk, &[&table], json!([{"index": 1, "columns": {}}]));
    assert_eq!(counted(&desk), 0.05);
    let count = json!({"transaction": waits, "excluded": false});
    let done = ask(&desk, "ui.transactions.metadata.update", &count);
    assert!(done["data"]["set_aside"].is_string(), "{done}");
    assert_eq!(counted(&desk), 0.05);
}

#[test]
fn coins_that_were_sent_on_are_no_repeat() {
    let desk = book();
    // Bought and paid out: the wallet's receipt is the end of that way.
    let bought =
        "Date,Type,Amount BTC\n2024-01-02 10:00,Buy,0.02\n2024-01-02 12:00,Withdrawal,0.02\n";
    let received = "Date,Type,Amount BTC\n2024-01-02 12:30,Deposit,0.02\n";
    let bought = file(&desk, "bought.csv", bought);
    let received = file(&desk, "received.csv", received);
    let table = |label: &str| json!([{"index": 1, "wallet": "new", "label": label, "columns": {}}]);
    drop(&desk, &[&bought], table("Broker"));
    let done = drop(&desk, &[&received], table("Safe"));
    assert_eq!(done["items"][0]["held"], Value::Null, "{done}");
    assert_eq!(counted(&desk), 0.02);
    // Without the withdrawal the purchase was paid out straight.
    let desk = book();
    let paid = file(
        &desk,
        "bought.csv",
        "Date,Type,Amount BTC\n2024-01-02 10:00,Buy,0.02\n",
    );
    let received = file(
        &desk,
        "received.csv",
        "Date,Type,Amount BTC\n2024-01-02 12:30,Deposit,0.02\n",
    );
    drop(&desk, &[&paid], table("Broker"));
    let done = drop(&desk, &[&received], table("Safe"));
    assert_eq!(done["items"][0]["held"], 1, "{done}");
}

#[test]
fn equal_cells_under_different_asset_headers_do_not_replace_each_other() {
    let desk = book();
    for asset in ["BTC", "ETH"] {
        let text = format!("Date,Type,Amount {asset}\n2025-01-03,Deposit,0.12\n");
        let path = file(&desk, &format!("{asset}.csv"), &text);
        let done = drop(
            &desk,
            &[&path],
            json!([{"index":1,"wallet":"new","label":asset,"columns":{}}]),
        );
        assert_eq!(done["imported"], 1, "{done}");
        assert_eq!(done["items"][0]["held"], Value::Null, "{done}");
    }
    let assets: i64 = desk
        .connection()
        .query_row(
            "SELECT count(DISTINCT asset) FROM transactions WHERE excluded=0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(assets, 2);
}

#[test]
fn reviewing_a_remapped_asset_cannot_exclude_the_original_asset() {
    let desk = book();
    let path = file(
        &desk,
        "coins.csv",
        "Date,Type,Amount\n2025-01-03,Deposit,0.12\n",
    );
    let mut plan = ask(&desk, MATCH, &json!({"source_file":path}))["data"]["plan"].clone();
    for asset in ["BTC", "ETH"] {
        plan["columns"][2]["unit"] = json!(asset);
        let done = drop(
            &desk,
            &[&path],
            json!([{"index":1,"wallet":"new","label":asset,"columns":plan}]),
        );
        assert_eq!(done["imported"], 1, "{done}");
    }
    let id: String = desk
        .connection()
        .query_row(
            "SELECT id FROM transactions WHERE asset='ETH' AND excluded=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let result = ask(
        &desk,
        "ui.transactions.metadata.update",
        &json!({"transaction":id,"excluded":false}),
    );
    let distinct: i64 = desk
        .connection()
        .query_row(
            "SELECT count(DISTINCT asset) FROM transactions WHERE excluded=0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(distinct, 2, "{result}");
}

#[test]
fn matched_tickers_set_a_new_wallet_scope_and_respect_an_existing_one() {
    let desk = book();
    let table = file(
        &desk,
        "coins.csv",
        "Date,Type,Amount,Ticker\n2025-01-03,Deposit,0.12,ETH\n2025-01-04,Deposit,2,SOL\n",
    );
    let existing = drop(
        &desk,
        &[&table],
        json!([{"index":1,"wallet":"otc","columns":{}}]),
    );
    assert_eq!(
        existing["decisions"][0]["detail"]["reason"], "asset_scope",
        "{existing}"
    );
    let new = drop(
        &desk,
        &[&table],
        json!([{"index":1,"wallet":"new","label":"Coins","columns":{}}]),
    );
    assert_eq!(new["imported"], 2, "{new}");
    let conn = desk.connection();
    let count: i64 = conn.query_row("SELECT count(*) FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.label='Coins' AND json_extract(w.config_json,'$.asset_scope')='crypto' AND ((t.asset='ETH' AND t.amount=12000000000) OR (t.asset='SOL' AND t.amount=200000000000))", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 2);
}

#[test]
fn undo_takes_a_table_back_with_its_wallet_and_its_matching() {
    let desk = book();
    let native = file(&desk, "exchange.csv", EXCHANGE);
    drop(&desk, &[&native], json!([]));
    let before = kept(&desk);
    let table = file(&desk, "table.csv", &TABLE.replace("10:00:00", "11:00:00"));
    let mut session = Session::new(&desk);
    let choices = json!([{"index": 1, "label": "OTC desk", "columns": {}}]);
    let done = session.drop(&[&table], choices.clone());
    assert_eq!(done["items"][0]["label"], "OTC desk", "{done}");
    assert_eq!(done["items"][0]["new_wallet"], true);
    assert_eq!(done["items"][0]["held"], 1);
    let undo = |session: &mut Session, id: &Value| {
        let args = json!({"undo": id, "confirm": true,
            "expected_scope": {"workspace_id": "w", "profile_id": "p"}});
        session.ask("ui.wallets.inbox_undo", &args)
    };
    let undone = undo(&mut session, &done["undo"]);
    assert_eq!(undone["data"]["wallets_removed"], 1, "{undone}");
    // Undo keeps one dated receipt. Even the prior import's saved values
    // must otherwise be identical to what was there before this drop.
    let mut after = kept(&desk);
    let history = after.get_mut("import_history").unwrap();
    let old = &before["import_history"];
    assert_eq!(history.len(), old.len() + 1);
    let reversed: String = desk
        .connection()
        .query_row(
            "SELECT id FROM import_history WHERE undone_at IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(done["undo"], reversed);
    history.retain(|row| old.contains(row));
    assert_eq!(after, before);
    // And in again.
    let again = session.drop(&[&table], choices);
    assert_eq!(again["imported"], done["imported"], "{again}");
}

#[test]
fn a_table_that_cannot_be_imported_leaves_no_source_behind() {
    let desk = book();
    let before = desk.tables();
    let dollars = file(
        &desk,
        "usd.csv",
        "Date,Type,BTC,Total USD\n2024-01-02,Buy,0.02,600\n",
    );
    let choices = json!([{"index": 1, "label": "Dollars", "columns": {}}]);
    let asked = drop(&desk, &[&dollars], choices);
    assert_eq!(asked["decisions"][0]["need"], "columns", "{asked}");
    assert_eq!(asked["items"], json!([]));
    let keys =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";
    let keys = file(
        &desk,
        "keys.csv",
        &format!("Date,Type,BTC,Note\n2024-01-02,Buy,0.02,{keys}\n"),
    );
    // A blocked file cannot be bound, so it cannot be planned either.
    let choices = json!([{"index": 1, "columns": {}}]);
    let args = json!({"paths": [&keys], "choices": choices, "files": bound(&[&keys]),
        "expected_scope": {"workspace_id": "w", "profile_id": "p"}});
    let blocked = ask(&desk, "ui.wallets.inbox_plan", &args);
    assert_eq!(
        blocked["error"]["code"], "import_preview_stale",
        "{blocked}"
    );
    // The column plan belongs to the plan the user confirms.
    let mut session = Session::new(&desk);
    let table = file(&desk, "table.csv", TABLE);
    let mut args = json!({"paths": [table], "choices": [{"index": 1, "columns": {}}],
        "files": bound(&[&table]),
        "expected_scope": {"workspace_id": "w", "profile_id": "p"}});
    let plan = session.ask("ui.wallets.inbox_plan", &args);
    args["token"] = plan["data"]["token"].clone();
    args["confirm"] = json!(true);
    args["selected"] = json!([1]);
    args["choices"][0]["columns"] = json!({"timezone": "Europe/Vienna"});
    let refused = session.ask("ui.wallets.inbox_apply", &args);
    assert_eq!(
        refused["error"]["details"]["cause"], "plan_changed",
        "{refused}"
    );
    // The old way is gone, and says so rather than guess.
    let old = json!({"source_format": "generic_ledger", "source_file": table, "wallet": "OTC", "plan": {}});
    let refused = session.ask("ui.wallets.import_file", &old);
    assert_eq!(refused["error"]["code"], "validation", "{refused}");
    std::mem::drop(session);
    assert_eq!(desk.tables(), before);
}

#[test]
fn a_fee_is_stored_in_the_unit_it_is_shown_in() {
    let desk = book();
    let text = "Date,Type,Amount BTC,Fee (mBTC)\n2024-01-03,Withdrawal,0.05,0.2\n";
    let table = file(&desk, "fee.csv", text);
    let args = json!({"source_file": table, "plan": {"amount_includes_fee": false}});
    let shown = ask(&desk, MATCH, &args)["data"].clone();
    assert_eq!(shown["booked"][0]["fee"], "0.0002", "{shown}");
    assert_eq!(shown["booked"][0]["fee_asset"], "BTC");
    assert_eq!(shown["columns"][3]["unit"], "mBTC");
    drop(
        &desk,
        &[&table],
        json!([{"index": 1, "wallet": "otc", "columns": shown["plan"]}]),
    );
    let fee: i64 = desk
        .connection()
        .query_row("SELECT fee FROM transactions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fee, 20_000_000);
}

#[test]
fn the_same_table_twice_counts_once_and_two_tables_never_drop_a_purchase() {
    let desk = book();
    let table = file(&desk, "one.csv", TABLE);
    let copy = file(&desk, "two.csv", TABLE);
    let both = json!([{"index": 1, "columns": {}}, {"index": 2, "columns": {}}]);
    // A copy has no digest of its own to bind.
    let mut args = json!({"paths": [&table, &copy], "choices": both, "files": bound(&[&table]),
        "expected_scope": {"workspace_id": "w", "profile_id": "p"}});
    let mut session = Session::new(&desk);
    let plan = session.ask("ui.wallets.inbox_plan", &args)["data"].clone();
    assert_eq!(plan["files"][1]["status"], "duplicate", "{plan}");
    args["token"] = plan["token"].clone();
    args["confirm"] = json!(true);
    args["selected"] = json!([1]);
    let done = session.ask("ui.wallets.inbox_apply", &args)["data"].clone();
    std::mem::drop(session);
    assert_eq!(done["imported"], 2, "{done}");
    assert_eq!(counted(&desk), 0.03);
    // Another desk's table with a purchase at the very same moment: it may be
    // the same one, so it waits and is not lost.
    let other = TABLE.replace("Vorgang", "Art").replace(",600", ",601");
    let other = file(&desk, "other.csv", &other);
    let choices = json!([{"index": 1, "wallet": "new", "columns": {}}]);
    let done = drop(&desk, &[&other], choices);
    assert_eq!(counted(&desk), 0.03, "{done}");
    assert_eq!(done["items"][0]["held"], 1, "{done}");
    assert_eq!(done["items"][0]["in_book"], 1, "{done}");
}

#[test]
fn cli_and_daemon_retain_separate_status_and_type_answers() {
    let desk = book();
    let path = file(
        &desk,
        "labels.csv",
        "Date,Type,Amount BTC,Status\n2025-01-01,,0.01,\n2025-01-02,Deposit,0.02,Completed\n",
    );
    let answers = json!({"kinds":{"":"Deposit"},"statuses":{"":"final"}});
    let output = desk
        .command(&[
            "wallets",
            "analyze-file",
            "--file",
            path.to_str().unwrap(),
            "--plan",
            &answers.to_string(),
        ])
        .output()
        .unwrap();
    let cli: Value = serde_json::from_slice(&output.stdout).unwrap();
    let matched = ask(&desk, MATCH, &json!({"source_file":path,"plan":answers}));
    let plan = &matched["data"]["plan"];
    assert_eq!(cli["data"]["plan"], *plan);
    assert_eq!(matched["data"]["counts"]["ready"], 2, "{matched}");
    let done = drop(
        &desk,
        &[&path],
        json!([{"index":1,"columns":plan,"wallet":"otc"}]),
    );
    assert_eq!(done["imported"], 2, "{done}");
    let again = ask(&desk, MATCH, &json!({"source_file":path}));
    assert_eq!(again["data"]["remembered"], true, "{again}");
    assert_eq!(again["data"]["plan"]["statuses"], answers["statuses"]);
    assert_eq!(again["data"]["plan"]["kinds"], answers["kinds"]);
    assert_eq!(again["data"]["counts"]["ready"], 2);
}

#[test]
fn the_command_line_matches_and_books_the_same_rows() {
    let desk = book();
    let path = desk.base_path().join("otc.csv");
    std::fs::write(&path, FILE).unwrap();
    let file = path.to_str().unwrap();
    let run = |args: &[&str]| -> Value {
        let output = desk.command(args).output().unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    };
    let shown = run(&[
        "wallets",
        "analyze-file",
        "--file",
        file,
        "--plan",
        "{}",
        "--sample-rows",
        "50",
    ]);
    let daemon = match_file(&desk, None);
    for part in ["plan", "booked", "rows", "questions", "counts", "digest"] {
        assert_eq!(shown["data"][part], daemon[part], "{part}");
    }
    // The saved answer is a plan as it is.
    let plan = desk.base_path().join("plan.json");
    std::fs::write(&plan, shown.to_string()).unwrap();
    let plan = format!("@{}", plan.to_str().unwrap());
    let import = [
        "wallets",
        "import-ledger",
        "--wallet",
        "OTC",
        "--file",
        file,
        "--plan",
        &plan,
    ];
    let dry = run(&[&import[..], &["--dry-run"]].concat());
    assert_eq!(dry["data"]["counts"]["ready"], 4, "{dry}");
    assert_eq!(stored(&desk).len(), 0);
    let done = run(&import);
    assert_eq!(done["data"]["imported"], 4, "{done}");
    assert_eq!(done["data"]["left_out"][0]["count"], 1);
    assert_eq!(match_file(&desk, None)["remembered"], true);
    // It compares with the book as well.
    let again = run(&import);
    assert_eq!(again["data"]["imported"], 0, "{again}");
    assert_eq!(again["data"]["skipped"], 4, "{again}");
    // And the drop takes the same plan by file number.
    let columns = format!("1={}", desk.base_path().join("plan.json").to_str().unwrap());
    let planned = run(&[
        "wallets",
        "inbox-plan",
        "--path",
        file,
        "--columns",
        &columns,
    ]);
    assert_eq!(
        planned["data"]["items"][0]["format"], "generic_ledger",
        "{planned}"
    );
    assert_eq!(planned["data"]["items"][0]["skipped"], 4, "{planned}");
}

#[test]
fn encrypted_workbook_previews_use_the_imported_sheet_and_physical_rows() {
    let mut desk = book();
    desk.encrypt("evidence-fixture");
    desk.change(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
         VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')",
    );
    let path = desk.base_path().join("two.xlsx");
    let header = &["Date", "Type", "Amount BTC"][..];
    let bytes = kassiber_test_support::xlsx::workbook(&[
        ("Other", &[header, &["2025-01-03", "Deposit", "0.25"]]),
        (
            "Chosen",
            &[&["Export"], header, &[], &["2025-01-04", "Deposit", "0.01"]],
        ),
    ]);
    std::fs::write(&path, bytes).unwrap();
    let mut session = Session::new(&desk);
    session.ask(
        "daemon.unlock",
        &json!({"auth_response":{"passphrase_secret":"evidence-fixture"}}),
    );
    let result = session.ask(
        MATCH,
        &json!({"source_file":path,"plan":{"sheet":2,"header_row":2}}),
    );
    assert_eq!(result["data"]["counts"]["ready"], 1, "{result}");
    let choice = json!([{"index":1,"columns":result["data"]["plan"],"wallet":"otc"}]);
    let done = session.drop(&[&path], choice);
    assert_eq!(done["imported"], 1, "{done}");
    let tx: String = desk
        .connection()
        .query_row("SELECT id FROM transactions", [], |row| row.get(0))
        .unwrap();
    for mut args in [json!({"wallet":"otc"}), json!({"transaction":tx})] {
        args["expected_scope"] = json!({"workspace_id":"w","profile_id":"p"});
        let refs = session.ask("ui.attachments.import_sources", &args);
        let source = &refs["data"]["sources"][0];
        assert_eq!(source["name"], "two.xlsx", "{refs}");
        assert!(source.get("sheet").is_none());
        args["batch"] = source["batch"].clone();
        args["sha256"] = source["sha256"].clone();
        let page = session.ask("ui.attachments.preview_original", &args);
        let data = &page["data"];
        assert_eq!(data["header"], json!(header), "{page}");
        assert_eq!(data["total"], 1);
        assert_eq!(data["rows"][0]["number"], 4);
        assert_eq!(data["rows"][0]["cells"][2], "0.01");
        assert_eq!(
            data["rows"][0]["hit"],
            args.get("transaction").is_some(),
            "{page}"
        );
    }
}

#[test]
fn fixed_and_per_row_altcoins_import_once_without_sync() {
    for (header, quantity, unit) in [
        ("Amount", "0.12000000001", true),
        ("Amount,Ticker", "0.12000000001,PEPE", false),
    ] {
        let mut desk = book();
        desk.encrypt("evidence-fixture");
        // encrypt() creates a new database from the seed, without book()'s later changes.
        desk.change(
            "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
             VALUES('treasury','w','p','treasury','Treasury','asset','BTC','fixed')",
        );
        // Put both the fixed and per-row units at the far end of a full
        // width export. Its header alone exceeds the former 4 KiB limit.
        let extra = if unit { 509 } else { 508 };
        let headings = (0..extra)
            .map(|i| format!("metadata_{i},"))
            .collect::<String>();
        let values = (0..extra).map(|i| format!("zz{i},")).collect::<String>();
        let body = format!("{headings}Date,Type,{header}\n{values}2025-01-03,Deposit,{quantity}\n");
        let path = file(&desk, "coins.csv", &body);
        let mut session = Session::new(&desk);
        session.ask(
            "daemon.unlock",
            &json!({"auth_response":{"passphrase_secret":"evidence-fixture"}}),
        );
        let mut plan = session.ask(MATCH, &json!({"source_file":path}))["data"]["plan"].clone();
        if unit {
            plan["columns"][extra + 2]["unit"] = json!("PEPE");
        }
        let result = session.ask(MATCH, &json!({"source_file":path,"plan":plan}));
        assert_eq!(result["data"]["booked"][0]["asset"], "PEPE", "{result}");
        let choice = json!([{"index":1,"columns":plan,"wallet":"new","label":"Tokens"}]);
        let done = session.drop(&[&path], choice);
        assert_eq!(done["imported"], 1, "{done}");
        let conn = desk.connection();
        let (wallet, asset, quantity, path_config): (String, String, i64, Option<String>) = conn
            .query_row(
                "SELECT w.id,t.asset,t.amount,json_extract(w.config_json,'$.source_file')
                 FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.label='Tokens'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            (asset.as_str(), quantity, path_config),
            ("PEPE", 12_000_000_001, None)
        );
        let mut args =
            json!({"wallet":wallet,"expected_scope":{"workspace_id":"w","profile_id":"p"}});
        let refs = session.ask("ui.attachments.import_sources", &args);
        let source = &refs["data"]["sources"][0];
        assert_eq!(source["name"], "coins.csv", "{refs}");
        args["batch"] = source["batch"].clone();
        args["sha256"] = source["sha256"].clone();
        let preview = session.ask("ui.attachments.preview_original", &args);
        let row = &preview["data"]["rows"][0];
        assert_eq!(row["cells"][extra + 2], "0.12000000001", "{preview}");
        // An entered ticker belongs to the booking, never the source file.
        assert_eq!(
            row["cells"][extra + 3],
            if unit { Value::Null } else { json!("PEPE") }
        );
        let again = session.drop(
            &[&path],
            json!([{"index":1,"columns":plan,"wallet":wallet}]),
        );
        assert_ne!(again["imported"], 1, "{again}");
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM transactions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
}

#[test]
fn numeric_repair_uses_the_provider_and_keeps_the_exact_original() {
    let desk = book();
    let source = include_str!("../../../docs/exchanges/samples/21bitcoin/tax-report.csv");
    let broken = source.replace("0.002", "broken");
    let path = file(&desk, "tax-report.csv", &broken);
    let digest = bound(&[&path])[0]["digest"].clone();
    let mut session = Session::new(&desk);
    let read = |session: &mut Session, plan: &Value| {
        session.ask(MATCH, &json!({"source_file":path,"plan":plan}))
    };
    let mut plan = json!({"repair":digest});
    let open = read(&mut session, &plan);
    assert_eq!(open["data"]["repair_row"], 2, "{open}");
    assert_eq!(open["data"]["counts"]["ready"], 0);
    assert_eq!(open["data"]["plan"], plan);
    plan["corrections"] = json!({"digest":digest,"cells":[{"row":2,"column":3,"value":"0,002"}]});
    let fixed = read(&mut session, &plan);
    assert_eq!(fixed["data"]["counts"]["ready"], 1, "{fixed}");
    assert_eq!(fixed["data"]["rows"][0]["cells"][3], "broken");
    for (key, value) in [("column", 0), ("column", 9), ("row", 1), ("row", 200)] {
        let mut invalid = plan.clone();
        invalid["corrections"]["cells"][0][key] = json!(value);
        assert!(read(&mut session, &invalid)["error"].is_object());
    }
    let accepted = session.drop(&[&path], json!([{"index":1,"columns":plan}]));
    assert_eq!(accepted["imported"], 1, "{accepted}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    let conn = desk.connection();
    let (id, amount, format): (String, i64, String) = conn
        .query_row(
            "SELECT external_id,amount,(SELECT source_format FROM import_batches LIMIT 1)
             FROM transactions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (id.as_str(), amount, format.as_str()),
        ("21bitcoin:one", 200_000_000, "21bitcoin_csv")
    );
    std::fs::write(&path, source).unwrap();
    assert!(read(&mut session, &plan)["error"].is_object());
    let again = session.drop(&[&path], json!([]));
    assert_ne!(again["imported"], 1, "{again}");
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM transactions", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn matched_epoch_milliseconds_order_fills_within_a_book_second() {
    let desk = book();
    let text = "Timestamp,Type,Amount BTC
1735689600900,Deposit,0.03
1735689600007,Deposit,0.02
1735689600,Deposit,0.01
";
    let table = file(&desk, "fills.csv", text);
    let shown = ask(&desk, MATCH, &json!({"source_file":table}))["data"].clone();
    assert_eq!(
        shown["booked"][1]["date"], "2025-01-01T00:00:00.007Z",
        "{shown}"
    );
    drop(
        &desk,
        &[&table],
        json!([{"index":1,"wallet":"otc","columns":shown["plan"]}]),
    );
    let conn = desk.connection();
    let mut query = conn
        .prepare(
            "SELECT t.amount, json_extract(t.raw_json,'$.Date') FROM transactions t
         JOIN import_batch_transactions b ON b.transaction_id=t.id ORDER BY b.source_position",
        )
        .unwrap();
    let rows = query
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            (1_000_000_000, "2025-01-01T00:00:00Z".into()),
            (2_000_000_000, "2025-01-01T00:00:00.007Z".into()),
            (3_000_000_000, "2025-01-01T00:00:00.900Z".into())
        ]
    );
}
