//! Matching a table and importing it, through the daemon and the CLI: what
//! is booked once is never booked again, however the file is read later.
#![cfg(feature = "test-harness")]

mod support;

use serde_json::{json, Value};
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
fn match_file(desk: &Desk, plan: Option<&Value>) -> Value {
    let bytes = base64(FILE.as_bytes());
    let args = json!({"filename": "otc.csv", "source_bytes_base64": bytes, "plan": plan});
    let answer = ask(desk, MATCH, &args);
    assert_eq!(answer["kind"], MATCH, "{answer}");
    answer["data"].clone()
}
fn import(desk: &Desk, plan: &Value, changed: Option<&str>) -> Value {
    let path = desk.base_path().join("otc.csv");
    std::fs::write(&path, FILE).unwrap();
    let args = json!({
        "source_format": "generic_ledger", "source_file": path, "wallet": "OTC",
        "plan": plan, "changed_rows": changed,
    });
    // An import that succeeds ends the daemon's session.
    let mut daemon = Daemon::spawn(desk, &[]);
    let done = daemon.step("import", "ui.wallets.import_file", Some(&args.to_string()));
    drop(daemon);
    serde_json::from_str(&kassiber_pyjson::dumps(&done, &Default::default()).unwrap()).unwrap()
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
    assert_eq!(done["data"]["imported"], 4, "{done}");
    assert_eq!(
        done["data"]["left_out"],
        json!([{"reason": "label", "count": 1}])
    );
    let booked = stored(&desk);
    assert_eq!(booked.len(), 4);

    // A plan made for another file is refused.
    let path = desk.base_path().join("otc.csv");
    let read = ask(&desk, MATCH, &json!({"source_file": path}))["data"].clone();
    assert_eq!(read["digest"], first["digest"]);
    assert_eq!(read["file"]["name"], "otc.csv");
    assert!(!read
        .to_string()
        .contains(desk.base_path().to_str().unwrap()));
    let stale = json!({
        "source_format": "generic_ledger", "source_file": path, "wallet": "OTC",
        "plan": read["plan"], "digest": "0".repeat(64),
    });
    let refused = ask(&desk, "ui.wallets.import_file", &stale);
    assert_eq!(
        refused["error"]["code"], "import_preview_stale",
        "{refused}"
    );

    // The same file again: known columns, nothing new.
    let again = match_file(&desk, None);
    assert_eq!(again["remembered"], true);
    let repeat = import(&desk, &again["plan"], None);
    assert_eq!(repeat["data"]["imported"], 0, "{repeat}");
    assert_eq!(stored(&desk), booked);

    // The answer adds only the row that was missing, and is remembered.
    let mut plan = again["plan"].clone();
    plan["kinds"] = json!({"Umbuchung": "Withdrawal"});
    let answered = match_file(&desk, Some(&plan));
    assert_eq!(answered["counts"]["ready"], 5);
    let added = import(&desk, &answered["plan"], None);
    assert_eq!(added["data"]["imported"], 1, "{added}");
    let five = stored(&desk);
    assert_eq!(five.len(), 5);
    assert_eq!(five.iter().filter(|r| r.contains("withdrawal")).count(), 1);
    assert_eq!(match_file(&desk, None)["questions"], json!([]));

    // Another reading of the same rows is no set of new rows: another unit,
    // another direction, another clock.
    let mut sats = answered["plan"].clone();
    sats["columns"][2]["unit"] = json!("SATS");
    let mut inbound = answered["plan"].clone();
    inbound["kinds"] = json!({"Umbuchung": "Deposit"});
    // As sats the row of 0.0025 is finer than a millisatoshi and stays out.
    for (reading, rows) in [(&sats, 4), (&inbound, 1)] {
        let refused = import(&desk, reading, None);
        assert_eq!(refused["error"]["code"], "import_changed_rows", "{refused}");
        assert_eq!(refused["error"]["details"]["corrected"], rows, "{refused}");
        assert_eq!(stored(&desk), five);
        let kept = import(&desk, reading, Some("skip"));
        assert_eq!(kept["data"]["imported"], 0, "{kept}");
        assert_eq!(stored(&desk), five);
    }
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
}
