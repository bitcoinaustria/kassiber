//! A tax tool's export is in the book and the exchange's API sync comes
//! later. The coins count once, whoever told them first.
use super::bitstamp_api::{serve_script, sync_into, tx, Script};
use super::kraken_api::{kraken, row, wallet};
use super::*;
use crate::file_import::tests::import_into;
use kassiber_transactions::metadata::{self, Command};
use kassiber_transactions::Scope;

const HEADER: &str = "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Fee,Fee Currency,Exchange,Trade-Group,Comment,Date,Tx-ID\n";

/// Stores a CoinTracking export in a wallet of its own.
fn tool(conn: &Connection, rows: &str) {
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('ct','ws','p','CoinTracking','cointracking',
           '{\"asset_scope\":\"crypto\",\"source_file\":\"/x.csv\",\"source_format\":\"cointracking_csv\"}','2025')",
        [],
    )
    .unwrap();
    let text = format!("{HEADER}{rows}");
    import_into(conn, &text, Format::CoinTracking, "CoinTracking").unwrap();
}

/// What the book counts, by asset.
fn balances(conn: &Connection) -> Vec<(String, i64)> {
    conn.prepare(
        "SELECT asset, sum(CASE direction WHEN 'inbound' THEN amount-CASE WHEN kind='fee' THEN fee ELSE 0 END
             ELSE -amount-CASE WHEN amount_includes_fee THEN 0 ELSE fee END END)
         FROM transactions WHERE excluded=0 GROUP BY asset ORDER BY asset",
    )
    .unwrap()
    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// Rows in the review queue, by exchange id, with what their tags say.
fn waiting(conn: &Connection) -> Vec<(String, String)> {
    conn.prepare(
        "SELECT t.external_id, group_concat(g.label, ', ' ORDER BY g.code) FROM transactions t
         JOIN transaction_tags tt ON tt.transaction_id=t.id JOIN tags g ON g.id=tt.tag_id
         WHERE t.excluded=1 AND t.review_status='review' GROUP BY t.id ORDER BY t.external_id",
    )
    .unwrap()
    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// Includes or excludes a row, as the user does in the app.
fn answer(conn: &Connection, external: &str, excluded: bool) {
    let transaction = conn
        .query_row(
            "SELECT id FROM transactions WHERE external_id=?",
            [external],
            |r| r.get(0),
        )
        .unwrap();
    let command = Command::Excluded {
        transaction,
        excluded,
        reason: None,
    };
    let scope = Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    metadata::execute(conn, &scope, &command).unwrap();
}

/// Every stored row of the exchange's wallet, without the random ids.
fn stored(conn: &Connection, kind: &str) -> Vec<String> {
    conn.prepare(
        "SELECT t.external_id||'|'||t.direction||'|'||t.asset||'|'||t.amount||'|'||t.fee||'|'||t.kind
           ||'|'||t.excluded||'|'||coalesce(t.review_status,'') FROM transactions t
         JOIN wallets w ON w.id=t.wallet_id WHERE w.kind=? ORDER BY 1",
    )
    .unwrap()
    .query_map([kind], |r| r.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn at_utc(time: i64) -> String {
    crate::time::iso_seconds((719_162 * 86_400 + time) * 1_000_000)
}

/// Trades, movements and two swaps, one of them with a fee in a third asset.
fn history() -> loopback::Fake {
    let t = 1_700_000_000;
    kraken(
        vec![
            ("D1", row("deposit", "XXBT", "0.02", "0", "", t)),
            ("L1", row("trade", "XXBT", "0.01", "0", "T1", t + 100)),
            ("L1E", row("trade", "ZEUR", "-400", "1.2", "T1", t + 100)),
            // Finer than the eight decimals a tax tool writes.
            (
                "L2",
                row("trade", "XETH", "0.1234567891", "0", "T2", t + 200),
            ),
            ("L2E", row("trade", "ZEUR", "-300", "0", "T2", t + 200)),
            (
                "L3",
                row("trade", "XXBT", "-0.005", "0.00001", "T3", t + 300),
            ),
            ("L3D", row("trade", "DOT", "100", "0.1", "T3", t + 300)),
            ("L3K", row("trade", "KFEE", "0", "25", "T3", t + 300)),
            // The tool has neither of these.
            ("S1", row("staking", "DOT.S", "0.25", "0", "", t + 400)),
            ("L4", row("trade", "XXBT", "-0.002", "0", "T4", t + 500)),
            ("L4S", row("trade", "SOL", "2", "0", "T4", t + 500)),
            (
                "W1",
                row("withdrawal", "XXBT", "-0.001", "0", "", t + 9 * 86_400),
            ),
        ],
        vec![
            (
                "T1",
                json!({"pair": "XXBTZEUR", "cost": "400", "fee": "1.2", "price": "40000"}),
            ),
            (
                "T2",
                json!({"pair": "XETHZEUR", "cost": "300", "fee": "0", "price": "2430"}),
            ),
            ("T3", json!({"pair": "DOTXBT", "cost": "0.005", "fee": "0"})),
            ("T4", json!({"pair": "SOLXBT", "cost": "0.002", "fee": "0"})),
        ],
    )
}

/// The same history by the tool's own clock, an hour ahead and without ids.
fn told(account: &str) -> String {
    let at = |offset: i64| at_utc(1_700_003_600 + offset);
    format!(
        "Deposit,0.02,BTC,,,,,{account},,,{},\nTrade,0.01,BTC,401.2,EUR,,,{account},,,{},\nTrade,0.12345679,ETH,300,EUR,,,{account},,,{},\nTrade,99.9,DOT,0.00501,BTC,,,{account},,,{},\n",
        at(0), at(100), at(200), at(300)
    )
}

fn sync_kraken(conn: &Connection, fake: &loopback::Fake) -> Result<Py, AppError> {
    let backend = backend("kraken", &fake.url);
    loopback::sync(conn, &backend, "kraken", "", true, online())
}

fn kraken_book() -> Connection {
    let conn = super::bitstamp_api::book();
    wallet("crypto")(&conn);
    conn
}

#[test]
fn a_sync_after_a_matched_table_holds_what_the_table_told() {
    let conn = kraken_book();
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('table','ws','p','Table','custom','{}','2025')",
        [],
    )
    .unwrap();
    let at = |offset: i64| at_utc(1_700_003_600 + offset);
    let text = format!(
        "Date,Type,Received Amount,Received Asset,Sent Amount,Sent Asset\n{},Deposit,0.02,BTC,,\n{},Buy,0.01,BTC,401.2,EUR\n",
        at(0),
        at(100)
    );
    import_into(&conn, &text, Format::Ledger, "Table").unwrap();
    let fake = history();
    sync_kraken(&conn, &fake).unwrap();
    let why = "Import review, Also in an imported table";
    let told: Vec<_> = ["kraken:D1", "kraken:L1"]
        .map(|id| (id.to_owned(), why.to_owned()))
        .into();
    assert_eq!(waiting(&conn), told);
    // 0.02 and 0.01 once, less what the sync alone knows.
    let btc = balances(&conn)
        .into_iter()
        .find(|(asset, _)| asset == "BTC");
    assert_eq!(btc, Some(("BTC".into(), 2_199_000_000)));
}

#[test]
fn a_sync_after_a_tax_tool_counts_no_trade_twice() {
    for account in ["Kraken", "My first account"] {
        let conn = kraken_book();
        tool(&conn, &told(account));
        let before = balances(&conn);
        let fake = history();
        let result = sync_kraken(&conn, &fake).unwrap();
        // A named account is not proof of complete history. The missing
        // staking reward, swap, separate fee and later withdrawal all count.
        let unit = 100_000_000_000;
        let mut expected: std::collections::BTreeMap<_, _> = before.iter().cloned().collect();
        *expected.get_mut("BTC").unwrap() -= unit / 1000 + unit / 500;
        *expected.get_mut("DOT").unwrap() += unit / 4;
        expected.insert("SOL".into(), 2 * unit);
        expected.insert("KFEE".into(), -25 * unit);
        let expected: Vec<_> = expected.into_iter().collect();
        assert_eq!(balances(&conn), expected, "{account} {result:?}");
        // They say why. Excluded legs cannot be paired, so a swap the tool has
        // stays out, and one it may have is left out by name.
        let why = "Import review, Also in CoinTracking";
        let held = ["kraken:D1", "kraken:L1", "kraken:L2"];
        let told: Vec<_> = held
            .iter()
            .map(|id| (id.to_string(), why.to_owned()))
            .collect();
        assert_eq!(waiting(&conn), told, "{account}");
        let count_of = |key: &str| at(&result, key).clone();
        assert_eq!(count_of("held_for_review"), Py::from(held.len() as i64));
        assert_eq!(count_of("in_tax_tool"), Py::from(2), "{result:?}");
        assert_eq!(count_of("unclear_swaps"), Py::Null, "{result:?}");
        assert_eq!(count_of("swap_pairs"), Py::from(1), "{result:?}");
        // The tool's file would bring them once more on its next refresh.
        let saved = "SELECT count(*) FROM wallets WHERE config_json LIKE '%source_file%'";
        assert_eq!(count(&conn, saved), 0);

        // Taken or left out, no later sync asks again or changes the answer.
        answer(&conn, "kraken:L1", false);
        answer(&conn, "kraken:D1", true);
        let answered = (stored(&conn, "kraken"), balances(&conn));
        for _ in 0..2 {
            let again = sync_kraken(&conn, &fake).unwrap();
            assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
            assert_eq!(at(&again, "held_for_review"), &Py::Null, "{again:?}");
            assert_eq!((stored(&conn, "kraken"), balances(&conn)), answered);
            let left = told
                .iter()
                .filter(|(id, _)| !id.ends_with("L1") && !id.ends_with("D1"));
            assert_eq!(waiting(&conn), left.cloned().collect::<Vec<_>>());
        }
    }
}

#[test]
fn a_bitstamp_sync_matches_each_tool_row_only_once() {
    let conn = super::bitstamp_api::book();
    let rows = "Trade,0.01,BTC,401.2,EUR,,,Bitstamp,,,2024-01-02 11:00:00,\nWithdrawal,,,0.0041,BTC,0.0001,BTC,Bitstamp,,,2024-01-04 13:30:00,\n";
    tool(&conn, rows);
    let before = balances(&conn);
    let trade = |id, at: &str, btc: &str| {
        let fields = [
            ("btc", json!(btc)),
            ("eur", json!("-400.00")),
            ("btc_eur", json!(40000.0)),
            ("fee", json!("1.20")),
        ];
        tx(id, "2", at, &fields)
    };
    let history = vec![
        trade(2, "2024-01-02 10:00:00", "0.01000000"),
        tx(
            4,
            "1",
            "2024-01-04 12:30:45",
            &[("btc", json!("-0.00400000")), ("fee", json!("0.00010000"))],
        ),
        // The tool covers this day but lacks a second purchase on it.
        trade(5, "2024-01-02 16:00:00", "0.01000000"),
        // It says nothing of the next week.
        trade(6, "2024-01-12 16:00:00", "0.01000000"),
    ];
    let fake = serve_script(Script::with(history)).0;
    let result = sync_into(&conn, &fake);
    assert_eq!(at(&result, "held_for_review"), &Py::from(2), "{result:?}");
    assert_eq!(balances(&conn)[0].1, before[0].1 + 2_000_000_000);
    let first: Vec<_> = waiting(&conn).into_iter().map(|(id, _)| id).collect();
    assert_eq!(first, [2, 4].map(|id| format!("bitstamp:{id:0>20}")));
    let kept = stored(&conn, "bitstamp");
    sync_into(&conn, &fake);
    assert_eq!(stored(&conn, "bitstamp"), kept);
}

#[test]
fn sync_skips_one_fee_inclusive_withdrawal_but_keeps_real_conflicts() {
    let conn = super::bitstamp_api::book();
    tool(&conn, "Withdrawal,,,0.0201,BTC,0.0001,BTC,Bitstamp,,,2024-01-02 10:00:00,\nWithdrawal,,,0.0045,BTC,,,Bitstamp,,,2024-01-03 10:00:00,\n");
    let before = balances(&conn);
    let history = vec![
        tx(
            1,
            "1",
            "2024-01-02 10:00:00",
            &[("btc", json!("-0.02")), ("fee", json!("0.0001"))],
        ),
        tx(
            2,
            "1",
            "2024-01-03 10:00:00",
            &[("btc", json!("-0.005")), ("fee", json!("0"))],
        ),
    ];
    let fake = serve_script(Script::with(history)).0;
    for _ in 0..2 {
        let result = sync_into(&conn, &fake);
        assert_eq!(at(&result, "in_tax_tool"), &Py::from(1), "{result:?}");
        let held = waiting(&conn);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].0, "bitstamp:00000000000000000002");
        assert_eq!(balances(&conn), before);
    }
    // Sharing a timestamp does not let the 0.005 BTC withdrawal replace
    // the tool's separate 0.0045 BTC withdrawal.
    answer(&conn, "bitstamp:00000000000000000002", false);
    let expected = vec![("BTC".into(), before[0].1 - 500_000_000)];
    assert_eq!(balances(&conn), expected);
    assert!(waiting(&conn).is_empty());
    sync_into(&conn, &fake);
    assert_eq!(balances(&conn), expected);
}

#[test]
fn too_many_same_instant_conflicts_leave_the_sync_untouched() {
    let conn = kraken_book();
    let time = 1_700_000_000;
    let instant = at_utc(time);
    let mut rows = String::new();
    let ids: Vec<_> = (0..640).map(|i| format!("D{i}")).collect();
    for id in &ids {
        rows.push_str(&format!(
            "Deposit,0.01,BTC,,,,,Kraken,,,{instant},tool-{id}\n"
        ));
    }
    tool(&conn, &rows);
    let before = balances(&conn);
    assert_eq!(before, [("BTC".into(), 640_000_000_000)]);
    let ledger = ids
        .iter()
        .map(|id| (id.as_str(), row("deposit", "XXBT", "0.02", "0", "", time)))
        .collect();
    let error = sync_kraken(&conn, &kraken(ledger, vec![])).unwrap_err();
    assert_eq!(error.code, "import_comparison_limit", "{error:?}");
    assert_eq!(balances(&conn), before);
    assert!(stored(&conn, "kraken").is_empty());
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM wallets WHERE config_json LIKE '%source_file%'"
        ),
        1
    );
}

#[test]
fn a_sync_the_tax_tool_says_nothing_about_is_as_before() {
    let plain = kraken_book();
    let expected = sync_kraken(&plain, &history()).unwrap();
    let shown = |result: &Py| {
        let keys = [
            "imported",
            "swap_pairs",
            "held_for_review",
            "in_tax_tool",
            "skipped",
            "assets",
        ];
        keys.map(|key| format!("{:?}", at(result, key)))
    };
    // Another exchange with the very same trades, an account of its own with
    // other ones, and a wallet the coins only passed through that day.
    let through = "Deposit,0.02,BTC,,,,,Ledger,,,2023-11-14 21:00:00,\nWithdrawal,,,0.02,BTC,,,Ledger,,,2023-11-14 22:00:00,\n";
    let other = "Trade,0.5,BTC,9000,EUR,,,Mine,,,2023-11-14 22:00:00,\n";
    for rows in [&told("Coinbase"), other, through] {
        let conn = kraken_book();
        tool(&conn, rows);
        let result = sync_kraken(&conn, &history()).unwrap();
        assert_eq!(shown(&result), shown(&expected), "{rows}");
        assert_eq!(stored(&conn, "kraken"), stored(&plain, "kraken"), "{rows}");
        let saved = "SELECT count(*) FROM wallets WHERE config_json LIKE '%source_file%'";
        assert_eq!(count(&conn, saved), 1, "{rows}");
    }

    // The exchange's own history came first: the tool's rows for it are in
    // the book by a mistake of the past, and no stored row changes for them.
    let conn = kraken_book();
    sync_kraken(&conn, &history()).unwrap();
    tool(&conn, &told("Kraken"));
    let before = (stored(&conn, "kraken"), waiting(&conn));
    let again = sync_kraken(&conn, &history()).unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
    assert_eq!((stored(&conn, "kraken"), waiting(&conn)), before);
}

#[test]
fn a_swap_the_tax_tool_tells_by_half_is_left_out_by_name() {
    let conn = kraken_book();
    tool(
        &conn,
        &told("My first account").replace("99.9,DOT", "50,DOT"),
    );
    let before = balances(&conn);
    let result = sync_kraken(&conn, &history()).unwrap();
    assert_eq!(at(&result, "unclear_swaps"), &Py::from(2), "{result:?}");
    assert_eq!(at(&result, "in_tax_tool"), &Py::Null, "{result:?}");
    let dot = |rows: &[(String, i64)]| rows.iter().find(|(asset, _)| asset == "DOT").unwrap().1;
    // Only the reward was added.
    assert_eq!(dot(&balances(&conn)), dot(&before) + 25_000_000_000);
}

#[test]
fn kraken_sync_does_not_duplicate_a_bittytax_history() {
    use crate::file_import::inbox::batch;
    use kassiber_custody::codec::{from_json, to_json};

    let book = || {
        let conn = kraken_book();
        conn.execute_batch("INSERT OR REPLACE INTO settings(key,value) VALUES ('database_instance_id','test'),('context_workspace','ws'),('context_profile','p')").unwrap();
        conn
    };
    let conn = book();
    let path = std::env::temp_dir().join(format!("history-sync-{}.csv", std::process::id()));
    let at = |offset: i64| at_utc(1_700_003_600 + offset);
    let history_csv=format!("Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp\nDeposit,0.02,BTC,,,,,Kraken,{}\nTrade,0.01,BTC,400,EUR,1.2,EUR,Kraken,{}\n",at(0),at(100));
    std::fs::write(&path, history_csv).unwrap();
    // Two fresh instances of the same deterministic in-memory fixture.
    let mut args = json!({"paths":[path],"choices":[]});
    let plan = batch::execute(&conn, book(), "p", &from_json(&args).unwrap(), false).unwrap();
    let plan = to_json(&plan);
    assert_eq!(plan["decisions"], json!([]), "{plan}");
    args["selected"] = json!([1]);
    args["token"] = plan["token"].clone();
    args["confirm"] = json!(true);
    let receipt = batch::execute(&conn, book(), "p", &from_json(&args).unwrap(), true).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(to_json(&receipt)["imported"], 2);
    let fake = history();
    sync_kraken(&conn, &fake).unwrap();
    assert_eq!(
        waiting(&conn)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        ["kraken:D1", "kraken:L1"]
    );
    assert_eq!(
        balances(&conn)
            .into_iter()
            .find(|(coin, _)| coin == "BTC")
            .unwrap()
            .1,
        2_199_000_000
    );
}
