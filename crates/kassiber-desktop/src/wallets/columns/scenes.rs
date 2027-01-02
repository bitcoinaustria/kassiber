//! Named states over synthetic answers (nothing is read or written): a small trade list, a
//! 60-column export, and what surrounds them.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Menu, Source, State, model, stm};
use crate::app::{App, Privacy, Scene, ThemeMode};

/// `[date, word, amount, total, fee, reference]` as the file writes them, and the Type they
/// become ("" for a word still open).
const TRADES: [([&str; 6], &str); 8] = [
    (
        [
            "03.04.2025",
            "Ankauf",
            "0,01000000",
            "600,00",
            "1,20",
            "A-1041",
        ],
        "Buy",
    ),
    (
        [
            "15.05.2025",
            "Abverkauf",
            "0,00500000",
            "350,00",
            "0,70",
            "A-1077",
        ],
        "Sell",
    ),
    (
        ["02.06.2025", "Umbuchung", "0,00250000", "", "", "A-1102"],
        "",
    ),
    (
        [
            "19.06.2025",
            "Ankauf",
            "0,02000000",
            "1.820,00",
            "3,10",
            "A-1130",
        ],
        "Buy",
    ),
    (
        [
            "04.07.2025",
            "Ankauf",
            "0,00750000",
            "690,00",
            "1,40",
            "A-1163",
        ],
        "Buy",
    ),
    (
        [
            "21.07.2025",
            "Abverkauf",
            "0,01200000",
            "1.176,00",
            "2,35",
            "A-1188",
        ],
        "Sell",
    ),
    (
        ["09.08.2025", "Umbuchung", "0,01800000", "", "", "A-1204"],
        "",
    ),
    (
        [
            "30.08.2025",
            "Ankauf",
            "0,00400000",
            "372,00",
            "0,75",
            "A-1219",
        ],
        "Buy",
    ),
];

fn decimal(german: &str) -> String {
    german.replace('.', "").replace(',', ".")
}

fn column(index: usize, header: &str, field: &str, unit: Option<&str>, likely: &[&str]) -> Value {
    json!({
        "index": index, "header": header, "field": field, "unit": unit, "from": "header",
        "fields": likely, "units": match unit {
            Some("BTC" | "mBTC") => {
                vec!["BTC", "SATS", "mBTC", "bits", "kSats", "msat", "1M sats", "LBTC"]
            }
            Some(_) => vec!["EUR", "USD", "CHF", "GBP"],
            None => vec![],
        },
    })
}

fn booked(n: usize, cells: &[&str; 6], kind: &str) -> Value {
    let [day, month, year] = [&cells[0][..2], &cells[0][3..5], &cells[0][6..]];
    let mut b = json!({
        "row": n, "status": if kind.is_empty() { "open" } else { "ready" },
        "date": format!("{year}-{month}-{day}"), "asset": "BTC", "amount": decimal(cells[2]),
    });
    if kind.is_empty() {
        b["reason"] = json!("label");
    } else {
        b["type"] = json!(kind);
        b["direction"] = json!(if kind == "Buy" { "inbound" } else { "outbound" });
        b["total"] = json!(decimal(cells[3]));
        b["currency"] = json!("EUR");
        b["fee"] = json!(decimal(cells[4]));
        b["fee_asset"] = json!("EUR");
    }
    b
}

pub(super) fn trades() -> Value {
    let columns = [
        column(0, "Zeitpunkt", "date", None, &["date", "time"]),
        column(1, "Vorgang", "type", None, &["type", "note"]),
        column(
            2,
            "Stück",
            "amount",
            Some("BTC"),
            &["amount", "received", "sent"],
        ),
        column(
            3,
            "Kurswert",
            "total",
            Some("EUR"),
            &["total", "price", "fee"],
        ),
        column(4, "Entgelt", "fee", Some("EUR"), &["fee", "total"]),
        column(5, "Beleg", "ignore", None, &["note", "txid"]),
    ];
    let rows = TRADES.iter().enumerate();
    let settled = columns.iter().map(|c| {
        let mut entry = json!({"index": c["index"], "field": c["field"]});
        if !c["unit"].is_null() {
            entry["unit"] = c["unit"].clone();
        }
        entry
    });
    let settled: Vec<Value> = settled.collect();
    json!({
        "file": {"name": "otc-trades.csv"}, "header_row": 1, "digest": "synthetic",
        "plan": {"header_row": 1, "columns": settled,
            "kinds": {"Ankauf": "Buy", "Abverkauf": "Sell"}},
        "remembered": false,
        "kind_options": ["Buy", "Sell", "Deposit", "Withdrawal", "Income", "Salary", "skip"],
        "columns": columns,
        "rows": rows.clone().map(|(i, (c, _))| json!({"row": i + 2, "cells": c}))
            .collect::<Vec<_>>(),
        "booked": rows.map(|(i, (c, kind))| booked(i + 2, c, kind)).collect::<Vec<_>>(),
        "questions": [{
            "id": "label-umbuchung", "kind": "label", "value": "Umbuchung", "count": 2,
            "options": ["Buy", "Sell", "Deposit", "Withdrawal", "skip"],
        }],
        "counts": {"rows": 41, "ready": 39, "open": 2, "skipped": 0, "error": 0},
    })
}

/// A broker's export: 60 columns, eight of them read, the date not even first.
fn export() -> Value {
    let mut a = trades();
    let names = [
        "Order ID",
        "Account",
        "Zeitpunkt",
        "Status",
        "Vorgang",
        "Venue",
        "Stück",
        "Kurs",
        "Kurswert",
        "Entgelt",
        "Referenz",
        "Channel",
    ];
    let columns: Vec<Value> = (0..60)
        .map(|i| match names.get(i) {
            Some(&"Zeitpunkt") => column(i, "Zeitpunkt", "date", None, &["date"]),
            Some(&"Vorgang") => column(i, "Vorgang", "type", None, &["type"]),
            Some(&"Stück") => column(i, "Stück", "amount", Some("BTC"), &["amount"]),
            Some(&"Kurs") => column(i, "Kurs", "price", Some("EUR"), &["price"]),
            Some(&"Kurswert") => column(i, "Kurswert", "total", Some("EUR"), &["total"]),
            Some(&"Entgelt") => column(i, "Entgelt", "fee", Some("EUR"), &["fee"]),
            Some(name) => column(i, name, "ignore", None, &["note"]),
            None if i == 34 => column(i, "Hash", "txid", None, &["txid"]),
            None => column(i, &format!("custom_{i:02}"), "ignore", None, &["note"]),
        })
        .collect();
    let rows: Vec<Value> = (0..50)
        .map(|n| {
            let cells = TRADES[n % TRADES.len()].0;
            let cell = |i: usize| match i {
                0 => format!("{}", 80211 + n * 7),
                1 => "main".into(),
                2 => cells[0].into(),
                3 => "settled".into(),
                4 => cells[1].into(),
                5 => "OTC desk".into(),
                6 => cells[2].into(),
                7 => "60.000,00".into(),
                8 => cells[3].into(),
                9 => cells[4].into(),
                10 => cells[5].into(),
                11 => "web".into(),
                34 => format!("{n:02x}").repeat(32),
                i if i % 5 == 0 => String::new(),
                i => format!("{}", (i * 37 + n * 11) % 100),
            };
            json!({"row": n + 2, "cells": (0..60).map(cell).collect::<Vec<_>>()})
        })
        .collect();
    let books: Vec<Value> = (0..50)
        .map(|n| {
            let (cells, kind) = &TRADES[n % TRADES.len()];
            booked(n + 2, cells, kind)
        })
        .collect();
    a["plan"] = json!({"header_row": 1});
    a["columns"] = json!(columns);
    a["rows"] = json!(rows);
    a["booked"] = json!(books);
    a["counts"] = json!({"rows": 1284, "ready": 1221, "open": 63});
    a
}

pub(super) fn show(app: &mut App, name: &str, answer: Value) {
    crate::wallets::scene_route(app, "/connections");
    let answer = model::Answer::deserialize(&answer).expect("a synthetic answer");
    app.wallets.columns = State {
        source: Some(Source::File(format!("/synthetic/{name}"))),
        name: name.into(),
        scope: app.expected_scope(),
        plan: answer.plan.clone(),
        answer: Some(answer),
        ..State::default()
    };
    app.send("ui.wallets.list", Value::Null, "wallets.columns.wallets");
    app.navigate(super::ROUTE);
    crate::wallets::common::settle(app);
}

fn scene(app: &mut App) {
    show(app, "otc-trades.csv", trades());
}

fn scene_questions(app: &mut App) {
    let mut a = trades();
    a["questions"] = json!([
        {"id": "date", "kind": "date_order", "example": "03.04.2025", "count": 41,
         "options": ["dmy", "mdy"], "suggestion": "dmy"},
        {"id": "unit", "kind": "unit", "value": "Stück", "column": 2, "count": 41,
         "options": ["BTC", "SATS"]},
        {"id": "label-umbuchung", "kind": "label", "value": "Umbuchung", "count": 2,
         "options": ["Buy", "Sell", "Deposit", "Withdrawal", "skip"], "suggestion": "Deposit"},
        {"id": "decimal", "kind": "decimal", "example": "1.820", "count": 6,
         "options": [",", "."]},
        {"id": "fee", "kind": "fee_included", "count": 6, "options": [false, true]},
    ]);
    a["counts"] = json!({"rows": 41, "ready": 0, "open": 38, "skipped": 3});
    for row in a["booked"].as_array_mut().into_iter().flatten() {
        row["status"] = json!("open");
        row["reason"] = json!("date");
        row["date"] = Value::Null;
    }
    show(app, "otc-trades.csv", a);
}

/// A table in mBTC with a unit nobody knows, and two states of a row.
fn scene_units(app: &mut App) {
    let mut a = trades();
    a["columns"][2] = column(2, "Amount mBTC", "amount", Some("mBTC"), &["amount"]);
    a["columns"][4] = column(4, "Fee MSats", "fee", None, &["fee"]);
    a["plan"] = json!({"header_row": 1});
    a["questions"] = json!([
        {"id": "unit:4", "kind": "unit", "column": 4, "example": "1,20", "count": 41,
         "options": ["BTC", "SATS", "mBTC", "bits", "kSats", "msat", "1M sats"]},
        {"id": "status:teilweise", "kind": "label", "value": "Teilweise", "column": 5, "count": 3,
         "options": ["final", "skip"]},
        {"id": "status:", "kind": "label", "value": "", "column": 5, "count": 2,
         "options": ["final", "skip"]},
    ]);
    for row in a["booked"].as_array_mut().into_iter().flatten() {
        if row["status"] == "ready" {
            // Whole coins, under the file's own unit, as the daemon sends a fee.
            row["fee"] = json!("0.0002");
            row["fee_asset"] = json!("mBTC");
        }
    }
    show(app, "broker-mbtc.csv", a);
}

fn scene_settled(app: &mut App) {
    scene(app);
    stm(app).show_settled = true;
}

fn scene_remembered(app: &mut App) {
    let mut a = trades();
    a["remembered"] = json!(true);
    a["questions"] = json!([]);
    a["counts"] = json!({"rows": 41, "ready": 41});
    for (b, kind) in [(2, "Deposit"), (6, "Withdrawal")] {
        let row = &mut a["booked"][b];
        row["status"] = json!("ready");
        row["type"] = json!(kind);
        row["direction"] = json!(if kind == "Deposit" {
            "inbound"
        } else {
            "outbound"
        });
    }
    show(app, "otc-trades-2026.csv", a);
}

fn scene_blocked(app: &mut App) {
    let mut a = trades();
    a["columns"][0]["field"] = json!("ignore");
    a["plan"]["columns"][0]["field"] = json!("ignore");
    a["blocked"] = json!("date");
    a["questions"] = json!([]);
    a["booked"] = json!([]);
    a["counts"] = json!({"rows": 41, "open": 41});
    show(app, "otc-trades.csv", a);
}

/// The book has some of the rows with other values.
fn scene_overlap(app: &mut App) {
    scene(app);
    stm(app).overlap = true;
}

pub(super) fn repair() -> Value {
    json!({
        "digest":"example","file":{},"plan":{"repair":"example"},
        "columns":[{"index":0,"header":"Date","field":"note"},
            {"index":1,"header":"Ticker","field":"note"},
            {"index":2,"header":"Amount","field":"amount"}],
        "rows":[{"row":41,"cells":["2025-01-08","BTC","0.001"]},
            {"row":42,"cells":["2025-01-09","BTC","0,001,23"]},
            {"row":43,"cells":["2025-01-10","BTC","0.012"]}],
        "booked":[{"row":41,"status":"context"},{"row":42,"status":"error"},
            {"row":43,"status":"context"}],
        "counts":{"rows":1283,"error":1,"ready":0},"repair_row":42
    })
}

pub const SCENES: &[Scene] = &[
    ("wallets-columns-repair", |a| {
        show(a, "transactions.csv", repair());
        super::edit::begin(a, 2, Some(42));
    }),
    ("wallets-columns", scene),
    ("wallets-columns-wide", |a| {
        show(a, "broker-export-2025.xlsx", export())
    }),
    ("wallets-columns-wide-all", |a| {
        show(a, "broker-export-2025.xlsx", export());
        stm(a).all_columns = true;
    }),
    ("wallets-columns-menu", |a| {
        scene(a);
        stm(a).menu = Some(Menu::Column(2));
    }),
    ("wallets-columns-menu-more", |a| {
        scene(a);
        stm(a).menu = Some(Menu::Column(2));
        stm(a).menu_rest = true;
    }),
    ("wallets-columns-wallet", |a| {
        scene(a);
        stm(a).menu = Some(Menu::Wallet);
    }),
    ("wallets-columns-questions", scene_questions),
    ("wallets-columns-units", scene_units),
    ("wallets-columns-units-column", |a| {
        scene_units(a);
        stm(a).menu = Some(Menu::Column(2));
        stm(a).menu_rest = true;
    }),
    ("wallets-columns-units-menu", |a| {
        scene_units(a);
        stm(a).menu = Some(Menu::Question("unit:4".into()));
    }),
    ("wallets-columns-settled", scene_settled),
    ("wallets-columns-remembered", scene_remembered),
    ("wallets-columns-blocked", scene_blocked),
    ("wallets-columns-ambiguous", |app| {
        let mut a = export();
        for (i, header) in [(6, "Stück"), (59, "Menge")] {
            a["columns"][i] = column(i, header, "ignore", None, &["amount"]);
            a["columns"][i]["candidate"] = json!(true);
        }
        a["blocked"] = json!("amount_choice");
        a["questions"] = json!([]);
        a["booked"] = json!([]);
        a["counts"] = json!({"rows": 50, "open": 50});
        show(app, "broker.csv", a);
    }),
    ("wallets-columns-overlap", scene_overlap),
    ("wallets-columns-private-workbook", |a| {
        let mut answer = trades();
        answer["file"]["sheets"] = json!(["PrivateOne", "PrivateTwo"]);
        show(a, "example.xlsx", answer);
        stm(a).menu = Some(Menu::Sheet);
        a.prefs.privacy = Privacy::HideAll;
    }),
    ("wallets-columns-hidden", |a| {
        scene(a);
        a.prefs.privacy = Privacy::HideAmounts;
    }),
    ("wallets-columns-light", |a| {
        a.prefs.theme = ThemeMode::Light;
        scene(a);
    }),
];
