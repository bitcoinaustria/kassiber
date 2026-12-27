//! Kraken's ledger in each asset scope (docs/plan/24-crypto-assets.md), over
//! the signed loopback fake. `bitcoin` scope is the reference mapping the
//! Python vectors pin; these tests pin the tally and the `crypto` scope.
use super::*;
use serde_json::Value as J;

/// A Kraken that answers `Ledgers` with `ledger` and `TradesHistory` with
/// `trades`, each in one page.
pub(super) fn kraken(ledger: Vec<(&str, J)>, trades: Vec<(&str, J)>) -> loopback::Fake {
    let page = |rows: &[(&str, J)]| {
        let rows: serde_json::Map<String, J> = rows
            .iter()
            .map(|(id, row)| ((*id).into(), row.clone()))
            .collect();
        (rows.len(), J::Object(rows))
    };
    let (ledger, trades) = (page(&ledger), page(&trades));
    serve("kraken", move |_, _, target| {
        let (field, (count, rows)) = if target.starts_with("/0/private/TradesHistory") {
            ("trades", &trades)
        } else {
            ("ledger", &ledger)
        };
        (
            200,
            json!({"error": [], "result": {field: rows, "count": count}}).to_string(),
        )
    })
}

/// A ledger row at `time`.
pub(super) fn row(kind: &str, asset: &str, amount: &str, fee: &str, refid: &str, time: i64) -> J {
    let mut row = json!({"type": kind, "asset": asset, "amount": amount, "fee": fee, "time": time, "aclass": "currency"});
    if !refid.is_empty() {
        row["refid"] = json!(refid);
    }
    row
}
fn with(mut row: J, key: &str, value: &str) -> J {
    row[key] = json!(value);
    row
}

/// The Kraken wallet a sync finds by label, in `scope`.
pub(super) fn wallet(scope: &'static str) -> impl Fn(&Connection) {
    move |conn: &Connection| {
        conn.execute(
            "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('kw','ws','p','Kraken','kraken',?,'2025-01-01')",
            [json!({"backend": "fixture", "asset_scope": scope}).to_string()],
        )
        .unwrap();
        conn.execute_batch("UPDATE profiles SET tax_country='at' WHERE id='p'")
            .unwrap();
    }
}

fn sync(fake: &loopback::Fake, scope: &'static str) -> loopback::Run {
    loopback::run_prepared(
        &backend("kraken", &fake.url),
        "kraken",
        "",
        true,
        online(),
        &wallet(scope),
    )
}

fn dumped(value: &Py) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap()
}

/// `(asset, direction, kind, amount, fee, fiat_value)` of one stored row.
fn stored(conn: &Connection, id: &str) -> (String, String, String, i64, i64, Option<String>) {
    conn.query_row(
        "SELECT asset,direction,kind,amount,fee,CAST(fiat_value_exact AS TEXT) FROM transactions WHERE external_id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    )
    .unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn pairs(conn: &Connection) -> String {
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    let listed = kassiber_transfers::execute(
        conn,
        &scope,
        "transfers.list",
        &dict(Vec::<(&str, Py)>::new()),
    )
    .unwrap();
    dumped(&listed)
}

/// A BTC buy, a BTC deposit and every other kind of row Kraken reports.
fn mixed_ledger() -> Vec<(&'static str, J)> {
    vec![
        ("D1", row("deposit", "XXBT", "0.02", "0", "", 1_700_000_000)),
        ("L1", row("trade", "XXBT", "0.01", "0", "T1", 1_700_000_100)),
        (
            "L1E",
            row("trade", "ZEUR", "-400", "1.2", "T1", 1_700_000_100),
        ),
        ("L1K", row("trade", "KFEE", "0", "120", "T1", 1_700_000_100)),
        ("D2", row("deposit", "XETH", "1.5", "0", "", 1_700_000_200)),
        (
            "S1",
            row("staking", "DOT.S", "0.25", "0", "", 1_700_000_300),
        ),
        ("ZE", row("deposit", "ZEUR", "1000", "0", "", 1_700_000_400)),
        (
            "E1",
            with(
                row("earn", "XBT.M", "0.0001", "0", "", 1_700_000_500),
                "subtype",
                "reward",
            ),
        ),
    ]
}
fn fiat_trade() -> Vec<(&'static str, J)> {
    vec![(
        "T1",
        json!({"pair": "XXBTZEUR", "cost": "400.00", "fee": "1.20", "price": "40000.00"}),
    )]
}

#[test]
fn kraken_bitcoin_scope_keeps_btc_and_counts_every_other_asset() {
    let fake = kraken(mixed_ledger(), fiat_trade());
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    // The BTC deposit, the BTC buy and the BTC earn reward (`XBT.M`): a
    // BTC row is read the same way in every scope.
    assert_eq!(at(&result, "imported"), &Py::from(3), "{result:?}");
    assert_eq!(
        dumped(at(&result, "assets")),
        r#"{"scope": "bitcoin", "skipped": {"DOT": 1, "ETH": 1, "KFEE": 1}, "excluded": {}, "next_step": "kassiber wallets update --wallet 'Kraken' --config '{\"asset_scope\": \"crypto\"}', then sync or import again to keep DOT, ETH, KFEE"}"#
    );
    assert_eq!(at(&result, "swap_pairs"), &Py::from(0));
    // Nothing moved between Kraken balances; the euro deposit is fiat only.
    assert_eq!(
        dumped(at(&result, "skipped")),
        r#"{"fiat_only_entries": 1, "other_asset_entries": 2, "internal_moves": 0}"#
    );
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM transactions WHERE asset<>'BTC'"
        ),
        0
    );

    // Turning the scope on and syncing again keeps the BTC rows as they are
    // and adds the rest.
    let btc = |conn: &Connection| (stored(conn, "kraken:D1"), stored(conn, "kraken:L1"));
    let before = btc(&run.conn);
    assets::Scope::Crypto.store(&run.conn, "p", "kw").unwrap();
    let again = loopback::sync(
        &run.conn,
        &backend("kraken", &fake.url),
        "kraken",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(3), "{again:?}");
    assert_eq!(btc(&run.conn), before);
    assert_eq!(
        dumped(at(&again, "assets")),
        r#"{"scope": "crypto", "skipped": {}, "excluded": {}}"#
    );
}

#[test]
fn kraken_crypto_scope_maps_trades_swaps_rewards_fees_and_internal_moves() {
    let mut ledger = mixed_ledger();
    ledger.extend([
        (
            "W1",
            row("withdrawal", "XETH", "-0.5", "0.001", "", 1_700_001_000),
        ),
        // An ETH sell against EUR, priced from its trade.
        ("L2", row("trade", "XETH", "-0.2", "0", "T2", 1_700_001_100)),
        ("L2E", row("trade", "ZEUR", "600", "1", "T2", 1_700_001_100)),
        // BTC for DOT: a swap, each leg with its own fee, and a KFEE fee.
        (
            "L3",
            row("trade", "XXBT", "-0.005", "0.00001", "T3", 1_700_001_200),
        ),
        (
            "L3D",
            row("trade", "DOT", "100", "0.1", "T3", 1_700_001_200),
        ),
        ("L3K", row("trade", "KFEE", "0", "25", "T3", 1_700_001_200)),
        // Buy Crypto: EUR spent, SOL received.
        (
            "R1",
            row("spend", "ZEUR", "-100", "1.5", "B1", 1_700_001_300),
        ),
        ("R2", row("receive", "SOL", "0.5", "0", "B1", 1_700_001_300)),
        // Moves between the user's own spot, staking and earn balances.
        (
            "X1",
            with(
                row("transfer", "DOT", "-50", "0", "M1", 1_700_001_400),
                "subtype",
                "spottostaking",
            ),
        ),
        (
            "X2",
            with(
                row("transfer", "DOT28.S", "50", "0", "M1", 1_700_001_400),
                "subtype",
                "stakingfromspot",
            ),
        ),
        (
            "A1",
            with(
                row("earn", "XBT.M", "0.001", "0", "", 1_700_001_500),
                "subtype",
                "allocation",
            ),
        ),
    ]);
    let mut trades = fiat_trade();
    trades.extend([
        (
            "T2",
            json!({"pair": "XETHZEUR", "cost": "600", "fee": "1", "price": "3000"}),
        ),
        ("T3", json!({"pair": "DOTXBT", "cost": "0.005", "fee": "0"})),
    ]);
    let fake = kraken(ledger, trades);
    let run = sync(&fake, "crypto");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(12), "{result:?}");
    assert_eq!(at(&result, "swap_pairs"), &Py::from(1));
    assert_eq!(dumped(at(at(&result, "assets"), "skipped")), "{}");
    // The allocation's other side is not in the ledger: it is named.
    assert!(notices(&result).contains("0.001 BTC"), "{result:?}");
    assert_eq!(
        dumped(at(&result, "skipped")),
        r#"{"fiat_only_entries": 1, "other_asset_entries": 0, "internal_moves": 3}"#
    );
    let conn = &run.conn;
    let unit = 100_000_000_000;
    let row = |id: &str| stored(conn, &format!("kraken:{id}"));
    // BTC rows are what the bitcoin scope stores.
    assert_eq!(
        row("L1"),
        (
            "BTC".into(),
            "inbound".into(),
            "buy".into(),
            unit / 100,
            0,
            Some("401.2".into())
        )
    );
    assert_eq!(
        row("D2"),
        (
            "ETH".into(),
            "inbound".into(),
            "deposit".into(),
            15 * unit / 10,
            0,
            None
        )
    );
    assert_eq!(
        row("W1"),
        (
            "ETH".into(),
            "outbound".into(),
            "withdrawal".into(),
            unit / 2,
            unit / 1000,
            None
        )
    );
    // A sell is valued net of the trade fee, as BTC sells are.
    assert_eq!(
        row("L2"),
        (
            "ETH".into(),
            "outbound".into(),
            "sell".into(),
            unit / 5,
            0,
            Some("599".into())
        )
    );
    assert_eq!(
        row("L3"),
        (
            "BTC".into(),
            "outbound".into(),
            "swap".into(),
            unit / 200,
            unit / 100_000,
            None
        )
    );
    assert_eq!(
        row("L3D"),
        (
            "DOT".into(),
            "inbound".into(),
            "swap".into(),
            100 * unit - unit / 10,
            0,
            None
        )
    );
    // Third-asset fees are their own outbound fee-only rows.
    assert_eq!(
        row("L3K"),
        (
            "KFEE".into(),
            "outbound".into(),
            "fee".into(),
            0,
            25 * unit,
            None
        )
    );
    assert_eq!(
        row("L1K"),
        (
            "KFEE".into(),
            "outbound".into(),
            "fee".into(),
            0,
            120 * unit,
            None
        )
    );
    assert_eq!(
        row("R2"),
        (
            "SOL".into(),
            "inbound".into(),
            "buy".into(),
            unit / 2,
            0,
            Some("101.5".into())
        )
    );
    // Staking and earn rewards are income in the base asset, unpriced.
    assert_eq!(
        row("S1"),
        (
            "DOT".into(),
            "inbound".into(),
            "income".into(),
            unit / 4,
            0,
            None
        )
    );
    assert_eq!(
        row("E1"),
        (
            "BTC".into(),
            "inbound".into(),
            "income".into(),
            unit / 10_000,
            0,
            None
        )
    );
    for skipped in [
        "kraken:X1",
        "kraken:X2",
        "kraken:A1",
        "kraken:ZE",
        "kraken:L1E",
        "kraken:R1",
    ] {
        assert_eq!(
            count(
                conn,
                &format!("SELECT count(*) FROM transactions WHERE external_id='{skipped}'")
            ),
            0,
            "{skipped}"
        );
    }
    let rate: String = conn
        .query_row(
            "SELECT CAST(fiat_rate_exact AS TEXT) FROM transactions WHERE external_id='kraken:R2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(rate.starts_with("203"), "{rate}");
    let listed = pairs(conn);
    assert!(listed.contains(r#""pair_source": "provider""#), "{listed}");
    assert!(listed.contains(r#""policy": "carrying-value""#), "{listed}");

    // A re-sync stores nothing new and authors no second pair.
    let again = loopback::sync(
        conn,
        &backend("kraken", &fake.url),
        "kraken",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
    assert_eq!(at(&again, "swap_pairs"), &Py::from(0));
    assert_eq!(pairs(conn), listed);
}

#[test]
fn kraken_asset_codes_map_exactly_or_not_at_all() {
    for (raw, expected) in [
        ("XXBT", Some("BTC")),
        ("XBT.M", Some("BTC")),
        ("XETH", Some("ETH")),
        ("ZEUR", Some("EUR")),
        ("ZCHF", Some("CHF")),
        ("XXDG", Some("DOGE")),
        ("ZEUS", Some("ZEUS")),
        ("XTZ", Some("XTZ")),
        ("DOT.S", Some("DOT")),
        ("DOT28.S", Some("DOT")),
        ("ETH2.S", Some("ETH2")),
        ("ETH2", Some("ETH2")),
        ("USD.HOLD", Some("USD")),
        ("ADA.P", Some("ADA")),
        ("SOL.F", Some("SOL")),
        ("KSM.B", Some("KSM")),
        ("1INCH", Some("1INCH")),
        // Bonding days or part of the ticker: not guessed.
        ("ABC12.S", None),
        ("DOT.X", None),
        ("DOT28", Some("DOT28")),
        ("ET-H", None),
        ("", None),
    ] {
        assert_eq!(kraken::code(&s(raw)).as_deref(), expected, "{raw}");
    }
}

/// One `crypto`-scope sync that must be refused with `message`, storing
/// nothing.
fn refused(ledger: Vec<(&str, J)>, trades: Vec<(&str, J)>, message: &str) {
    let fake = kraken(ledger, trades);
    let run = sync(&fake, "crypto");
    let error = run.result.unwrap_err();
    assert_eq!(error.code, "validation", "{message}: {error:?}");
    assert!(
        error.message.contains(message),
        "{message}: {}",
        error.message
    );
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn kraken_refuses_an_unproven_payout_before_writing_any_rows() {
    refused(
        vec![
            ("D", row("deposit", "XXBT", "1", "0", "fund", 1_700_000_000)),
            (
                "S",
                row("trade", "XXBT", "-0.001", "0", "order", 1_700_000_001),
            ),
        ],
        vec![("order", json!({"pair":"XXBTZEUR","cost":"10","fee":"20"}))],
        "no confirmed positive proceeds",
    );
}

#[test]
fn kraken_crypto_scope_refuses_rows_it_cannot_map_exactly() {
    let t = 1_700_000_000;
    refused(
        vec![("M1", row("margin", "XETH", "1", "0", "", t))],
        vec![],
        "Kraken ledger row 'M1' has unsupported type 'margin'",
    );
    refused(
        vec![("F1", row("transfer", "XETH", "0", "0.1", "", t))],
        vec![],
        "Kraken ledger row 'F1' has unsupported type 'transfer'",
    );
    refused(
        vec![("U1", row("deposit", "ABC12.S", "1", "0", "", t))],
        vec![],
        "Kraken ledger row 'U1' has asset 'ABC12.S', which Kassiber cannot map exactly",
    );
    refused(
        vec![(
            "C1",
            with(row("deposit", "XETH", "1", "0", "", t), "aclass", "futures"),
        )],
        vec![],
        "Kraken ledger row 'C1' has asset class 'futures'",
    );
    refused(
        vec![
            ("A", row("trade", "XXBT", "0.01", "0", "T1", t)),
            ("B", row("trade", "ZUSD", "-400", "1.2", "T1", t)),
        ],
        fiat_trade(),
        "conflicting quote currencies",
    );
    // A swap is one asset out and another in, and nothing else.
    refused(
        vec![
            ("A", row("trade", "XETH", "-1", "0", "T", t)),
            ("B", row("trade", "DOT", "50", "0", "T", t)),
            ("C", row("trade", "SOL", "2", "0", "T", t)),
        ],
        vec![],
        "Kraken trade 'T' has 3 crypto legs",
    );
    refused(
        vec![
            ("A", row("trade", "XETH", "-1", "0", "T", t)),
            ("B", row("trade", "DOT", "-50", "0", "T", t)),
        ],
        vec![],
        "Kraken swap 'T' needs one asset out and another in",
    );
    refused(
        vec![
            ("A", row("trade", "XETH", "-1", "0", "T", t)),
            ("B", row("trade", "DOT", "50", "0", "T", t)),
            ("C", row("trade", "ZEUR", "-5", "0", "T", t)),
        ],
        vec![],
        "Kraken swap 'T' also moves fiat in row 'C'",
    );
    refused(
        vec![
            ("A", row("trade", "XETH", "-1", "0", "T", t)),
            ("B", row("trade", "DOT", "50", "0", "T", t)),
            ("C", row("trade", "DOT", "0", "0.1", "T", t)),
        ],
        vec![],
        "has a separate fee row 'C' in a traded asset",
    );
    refused(
        vec![
            ("A", row("trade", "XETH", "-1", "0", "T", t)),
            ("B", row("receive", "DOT", "50", "0", "T", t)),
        ],
        vec![],
        "Kraken trade 'T' mixes trade and spend/receive rows",
    );
    refused(
        vec![("A", row("trade", "XETH", "-1", "0", "", t))],
        vec![],
        "Kraken trade row 'A' has no refid",
    );
    // A single crypto leg still needs its fiat-quoted trade, as for BTC.
    refused(
        vec![("A", row("trade", "XETH", "-1", "0", "T", t))],
        vec![("T", json!({"pair": "XETHXXBT", "cost": "0.05"}))],
        "Kraken ETH trade 'A' is not fiat-quoted",
    );
    refused(
        vec![("A", row("trade", "XETH", "-1", "0", "T", t))],
        vec![],
        "Kraken trade ledger row 'A' is missing its TradesHistory row",
    );
    refused(
        vec![
            ("A", row("spend", "ZEUR", "-10", "0", "B", t)),
            ("B", row("receive", "SOL", "1", "0", "B", t)),
            ("C", row("spend", "ZUSD", "-10", "0", "B", t)),
        ],
        vec![],
        "Kraken trade 'B' has 2 moving fiat legs; expected one",
    );
    refused(
        vec![("S", row("staking", "DOT.S", "-1", "0", "", t))],
        vec![],
        "Kraken reward row 'S' does not credit a positive amount",
    );
    refused(
        vec![(
            "X",
            with(
                row("transfer", "DOT", "-1", "0.01", "", t),
                "subtype",
                "spottostaking",
            ),
        )],
        vec![],
        "Kraken transfer row 'X' charges a fee on a move between Kraken balances",
    );
    // Finer than the 11 decimals the book stores, named by row.
    refused(
        vec![("D", row("deposit", "XETH", "0.000000000001", "0", "", t))],
        vec![],
        "Kraken ledger row 'D': ETH amount 1E-12 has more than 11 decimal places",
    );
    refused(
        vec![
            ("A", row("trade", "XETH", "-1", "0", "T", t)),
            ("B", row("trade", "DOT", "50", "0", "T", t)),
            ("C", row("trade", "KFEE", "0", "0.000000000001", "T", t)),
        ],
        vec![],
        "Kraken ledger row 'C': KFEE fee",
    );
    // A tokenized asset paid for with crypto cannot drop its crypto side.
    refused(
        vec![
            ("A", row("trade", "USDC", "-200", "0", "T", t)),
            (
                "B",
                with(
                    row("trade", "AAPLX", "1", "0", "T", t),
                    "aclass",
                    "tokenized_asset",
                ),
            ),
        ],
        vec![],
        "Kraken trade 'T' exchanges crypto for a tokenized asset",
    );
}

#[test]
fn kraken_tokenized_assets_are_excluded_by_their_own_asset_class() {
    let t = 1_700_000_000;
    let tokenized = |row: J| with(row, "aclass", "tokenized_asset");
    let ledger = vec![
        ("A", row("trade", "ZUSD", "-200", "0", "T", t)),
        ("B", tokenized(row("trade", "AAPLX", "1", "0", "T", t))),
        ("C", tokenized(row("deposit", "TSLAX", "2", "0", "", t))),
        ("D", row("deposit", "XETH", "1", "0", "", t)),
    ];
    for (scope, expected) in [
        (
            "crypto",
            r#"{"scope": "crypto", "skipped": {}, "excluded": {"AAPLX": 1, "TSLAX": 1}}"#,
        ),
        (
            "bitcoin",
            r#"{"scope": "bitcoin", "skipped": {"ETH": 1}, "excluded": {"AAPLX": 1, "TSLAX": 1}, "next_step": "kassiber wallets update --wallet 'Kraken' --config '{\"asset_scope\": \"crypto\"}', then sync or import again to keep ETH"}"#,
        ),
    ] {
        let fake = kraken(ledger.clone(), vec![]);
        let run = sync(&fake, scope);
        let result = run.result.unwrap();
        assert_eq!(dumped(at(&result, "assets")), expected, "{scope}");
        assert_eq!(
            count(
                &run.conn,
                "SELECT count(*) FROM transactions WHERE asset IN ('AAPLX','TSLAX')"
            ),
            0
        );
    }
}

/// A Bitcoin-only answer binds no history: the preview is the `crypto`
/// scope's read, and the `bitcoin` scope's sync keeps the BTC rows of that
/// same ledger (deposit, fiat buy and the BTC earn reward).
#[test]
fn kraken_bitcoin_only_answer_syncs_the_ledger_its_scope_reads() {
    let fake = kraken(mixed_ledger(), fiat_trade());
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    let conn = crate::file_import::tests::fixture();
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR'; INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let preview =
        desktop::preview(&conn, &backend("kraken", &fake.url), &gate, "test", consent).unwrap();
    let token = lossy(&text(at(&preview, "preview_token")));
    wallet("bitcoin")(&conn);
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let result = execute_with(
        &conn,
        "p",
        "",
        &backend("kraken", &fake.url),
        "kraken",
        &gate,
        "test",
        consent,
        None,
        None,
        Some(&token),
    )
    .unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(3), "{result:?}");
}

/// A ledger with valid BTC history and an ETH row the crypto scope cannot
/// map still previews: Bitcoin only, with the crypto scope's reason and no
/// asset choice, and its token lets the Bitcoin-only sync import.
#[test]
fn kraken_preview_falls_back_to_bitcoin_when_only_the_crypto_mapping_refuses() {
    let t = 1_700_000_000;
    let mut ledger = mixed_ledger();
    ledger.push(("M1", row("margin", "XETH", "1", "0", "", t)));
    let fake = kraken(ledger, fiat_trade());
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    let conn = crate::file_import::tests::fixture();
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR'; INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let preview =
        desktop::preview(&conn, &backend("kraken", &fake.url), &gate, "test", consent).unwrap();
    assert_eq!(at(&preview, "bitcoin_only"), &Py::Bool(true), "{preview:?}");
    assert_eq!(at(&preview, "choice"), &Py::Bool(false), "{preview:?}");
    assert_eq!(fake.seen.lock().unwrap().len(), 2, "one read per history");
    assert!(
        lossy(&text(at(&preview, "crypto_error"))).contains("unsupported type 'margin'"),
        "{preview:?}"
    );
    let token = lossy(&text(at(&preview, "preview_token")));
    wallet("bitcoin")(&conn);
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let result = execute_with(
        &conn,
        "p",
        "",
        &backend("kraken", &fake.url),
        "kraken",
        &gate,
        "test",
        consent,
        None,
        None,
        Some(&token),
    )
    .unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(3), "{result:?}");
}

/// The scope filters a trade by its principal legs: a Buy Crypto of ETH
/// that pays its fee in BTC is no BTC trade. Each scope books the BTC fee
/// as the same fee-only row; only the crypto scope books the ETH.
#[test]
fn kraken_a_btc_fee_of_another_assets_trade_is_its_own_row_in_both_scopes() {
    let t = 1_700_000_000;
    let ledger = || {
        vec![
            ("S1", row("spend", "ZEUR", "-1000", "0", "R", t)),
            ("S2", row("receive", "XETH", "0.5", "0", "R", t)),
            ("S3", row("receive", "XXBT", "0", "0.00001", "R", t)),
        ]
    };
    let fake = kraken(ledger(), vec![]);
    let bitcoin = sync(&fake, "bitcoin");
    bitcoin.result.unwrap();
    assert_eq!(
        count(
            &bitcoin.conn,
            "SELECT count(*) FROM transactions WHERE asset<>'BTC'"
        ),
        0
    );
    let fee = stored(&bitcoin.conn, "kraken:S3");
    assert_eq!(
        (fee.0.as_str(), fee.1.as_str(), fee.2.as_str(), fee.3, fee.4),
        ("BTC", "outbound", "fee", 0, 1_000_000)
    );
    let crypto = sync(&fake, "crypto");
    crypto.result.unwrap();
    assert_eq!(stored(&crypto.conn, "kraken:S3"), fee);
    assert_eq!(stored(&crypto.conn, "kraken:S2").0, "ETH");
}

const TX_OUT: &str = "AB01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01";
const TX_IN: &str = "cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02";
const TX_LN: &str = "ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03";
const TX_GROSS: &str = "0a040a040a040a040a040a040a040a040a040a040a040a040a040a040a040a04";

/// BTC deposits and withdrawals whose `refid` the funding status names.
fn funded_ledger() -> Vec<(&'static str, J)> {
    vec![
        (
            "LW1",
            row(
                "withdrawal",
                "XXBT",
                "-0.006",
                "0.0001",
                "FW1",
                1_700_000_000,
            ),
        ),
        (
            "LD1",
            row("deposit", "XXBT", "0.02", "0", "FD1", 1_700_000_100),
        ),
        // Paid over Lightning: the status lists a payment hash, not a txid.
        (
            "LWL",
            row("withdrawal", "XXBT", "-0.001", "0", "FWL", 1_700_000_200),
        ),
        // The status words this one differently from the ledger.
        (
            "LWG",
            row(
                "withdrawal",
                "XXBT",
                "-0.003",
                "0.0001",
                "FWG",
                1_700_000_300,
            ),
        ),
    ]
}

fn entry(method: &str, refid: &str, txid: &str, amount: &str, fee: &str) -> J {
    json!({"method": method, "aclass": "currency", "asset": "XXBT", "refid": refid,
        "txid": txid, "info": "bc1q...", "amount": amount, "fee": fee,
        "time": 1_700_000_000, "status": "Success"})
}

/// Kraken with `funded_ledger`, answering the funding status with `status`
/// (`None`: Kraken's permission error).
fn funded_kraken(status: Option<(J, Vec<J>)>) -> loopback::Fake {
    funded_kraken_with(funded_ledger(), status)
}

/// `funded_kraken` with another `ledger`.
fn funded_kraken_with(
    ledger: Vec<(&'static str, J)>,
    status: Option<(J, Vec<J>)>,
) -> loopback::Fake {
    let rows: serde_json::Map<String, J> = ledger
        .iter()
        .map(|(id, row)| ((*id).into(), row.clone()))
        .collect();
    serve("kraken", move |_, _, target| {
        let path = target.split('?').next().unwrap();
        let result = match (path, &status) {
            ("/0/private/TradesHistory", _) => json!({"trades": {}, "count": 0}),
            ("/0/private/Ledgers", _) => json!({"ledger": rows, "count": rows.len()}),
            (_, None) => {
                return (
                    200,
                    json!({"error": ["EGeneral:Permission denied"]}).to_string(),
                )
            }
            ("/0/private/WithdrawStatus", Some((withdrawals, _))) => withdrawals.clone(),
            ("/0/private/DepositStatus", Some((_, pages))) => {
                // Paged by cursor: `true` first, then the cursor the last
                // page named.
                let at = if target.contains("cursor=true") { 0 } else { 1 };
                pages[at].clone()
            }
            _ => panic!("{target}"),
        };
        (200, json!({"error": [], "result": result}).to_string())
    })
}

fn answered() -> (J, Vec<J>) {
    let mut lightning = entry("Bitcoin Lightning", "FWL", TX_LN, "0.001", "0");
    lightning["network"] = json!("Lightning");
    let withdrawals = J::Array(vec![
        entry("Bitcoin", "FW1", TX_OUT, "0.006", "0.0001"),
        lightning,
        entry("Bitcoin", "FWG", TX_GROSS, "0.0029", "0.0001"),
    ]);
    let deposits = vec![
        json!({"deposit": [], "next_cursor": "c+1/="}),
        json!({"deposit": [entry("Bitcoin", "FD1", TX_IN, "0.02", "0")], "next_cursor": null}),
    ];
    (withdrawals, deposits)
}

/// The stored row's `raw_json`.
fn raw(conn: &Connection, id: &str) -> J {
    let raw: String = conn
        .query_row(
            "SELECT raw_json FROM transactions WHERE external_id=?",
            [id],
            |r| r.get(0),
        )
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    serde_json::from_str(&raw).unwrap()
}

fn txid(conn: &Connection, id: &str) -> Option<String> {
    raw(conn, id)["txid"].as_str().map(str::to_owned)
}

/// The rail the stored row's `raw_json` names.
fn rail(conn: &Connection, id: &str) -> Option<String> {
    raw(conn, id)["normalized_network"]
        .as_str()
        .map(str::to_owned)
}

fn requests(fake: &loopback::Fake) -> Vec<String> {
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|r| r.signed), "{seen:?}");
    seen.iter()
        .map(|r| {
            let (path, body) = r.target.split_once('?').unwrap();
            let form: Vec<&str> = body
                .split('&')
                .filter(|p| !p.starts_with("nonce="))
                .collect();
            format!("{path} {}", form.join("&"))
        })
        .collect()
}

#[test]
fn kraken_funding_status_gives_on_chain_btc_movements_their_txid_by_refid() {
    let fake = funded_kraken(Some(answered()));
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(4), "{result:?}");
    // The status is read after the ledger, BTC only; both directions page
    // by cursor, a later page sending the cursor alone.
    assert_eq!(
        requests(&fake),
        [
            "/0/private/TradesHistory with_cursor=true&limit=100&ofs=0",
            "/0/private/Ledgers with_cursor=true&ofs=0",
            "/0/private/WithdrawStatus asset=XBT&cursor=true",
            "/0/private/DepositStatus asset=XBT&cursor=true",
            "/0/private/DepositStatus cursor=c%2B1%2F%3D",
        ]
    );
    assert_eq!(txid(&run.conn, "kraken:LW1"), Some(TX_OUT.to_lowercase()));
    assert_eq!(txid(&run.conn, "kraken:LD1"), Some(TX_IN.into()));
    // A Lightning payout names no chain transaction, and its row says it
    // moved over Lightning, so custody never pairs it with an on-chain
    // receipt of the same amount (kassiber-journals'
    // `a_kraken_lightning_withdrawal_never_links` books this very row). An
    // entry whose amount is not the ledger row's own still names the row's
    // txid: custody then finds the row's amount is not what the chain paid
    // and holds the pair for review instead of booking a sale and a new
    // purchase.
    assert_eq!(txid(&run.conn, "kraken:LWL"), None);
    assert_eq!(
        raw(&run.conn, "kraken:LWL"),
        json!({"ledger_id": "LWL", "type": "withdrawal", "asset": "XXBT",
            "amount": "-0.001", "fee": "0", "time": 1_700_000_200,
            "aclass": "currency", "refid": "FWL", "normalized_network": "lightning"})
    );
    for id in ["kraken:LW1", "kraken:LD1", "kraken:LWG"] {
        assert_eq!(rail(&run.conn, id), None, "{id}");
    }
    assert_eq!(txid(&run.conn, "kraken:LWG"), Some(TX_GROSS.into()));
    // Nothing else of the rows changes.
    assert_eq!(
        stored(&run.conn, "kraken:LW1"),
        (
            "BTC".into(),
            "outbound".into(),
            "withdrawal".into(),
            600_000_000,
            10_000_000,
            None
        )
    );
    assert!(
        get(at(&result, "assets"), "next_step").is_none(),
        "{result:?}"
    );
}

#[test]
fn kraken_sync_without_funding_permission_imports_every_row_and_says_why() {
    // Preserve an optional field from the original ledger even if a later
    // response omits it. The rail must be learned independently of whether
    // the provider returned an otherwise byte-for-byte identical record.
    let mut ledger = funded_ledger();
    ledger.iter_mut().find(|(id, _)| *id == "LWL").unwrap().1["balance"] = json!("0.01");
    let fake = funded_kraken_with(ledger, None);
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(4), "{result:?}");
    for id in ["kraken:LW1", "kraken:LD1"] {
        assert_eq!(txid(&run.conn, id), None);
    }
    let note = dumped(at(&result, "assets"));
    assert!(
        note.contains("Kraken refused the deposit and withdrawal status")
            && note.contains("Query funds"),
        "{note}"
    );
    // Kraken's own error text is not repeated.
    assert!(!note.contains("Permission denied"), "{note}");

    // Once the key may read it, the next sync gives the stored rows their
    // txid in place: no duplicate, nothing else rewritten.
    let fixed = funded_kraken(Some(answered()));
    let again = loopback::sync(
        &run.conn,
        &backend("kraken", &fixed.url),
        "kraken",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
    assert_eq!(at(&again, "updated"), &Py::from(4), "{again:?}");
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 4);
    assert_eq!(txid(&run.conn, "kraken:LW1"), Some(TX_OUT.to_lowercase()));
    assert_eq!(txid(&run.conn, "kraken:LD1"), Some(TX_IN.into()));
    assert_eq!(rail(&run.conn, "kraken:LWL"), Some("lightning".into()));
    assert_eq!(raw(&run.conn, "kraken:LWL")["balance"], "0.01");

    // A later sync that no longer gets the status keeps the txids.
    let refused = funded_kraken(None);
    let later = loopback::sync(
        &run.conn,
        &backend("kraken", &refused.url),
        "kraken",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&later, "imported"), &Py::from(0), "{later:?}");
    assert_eq!(txid(&run.conn, "kraken:LW1"), Some(TX_OUT.to_lowercase()));
    assert_eq!(rail(&run.conn, "kraken:LWL"), Some("lightning".into()));
}

#[test]
fn kraken_funding_status_is_read_only_inside_the_consented_sync() {
    // Without consent, offline, or in the desktop's key check, no status
    // read is sent.
    let fake = funded_kraken(Some(answered()));
    let refused = loopback::run_prepared(
        &backend("kraken", &fake.url),
        "kraken",
        "",
        false,
        online(),
        &wallet("bitcoin"),
    );
    assert_eq!(refused.result.unwrap_err().code, "interaction_required");
    let offline = Arc::new(AtomicBool::new(true));
    let blocked = loopback::run_prepared(
        &backend("kraken", &fake.url),
        "kraken",
        "",
        true,
        offline,
        &wallet("bitcoin"),
    );
    assert!(blocked.result.is_err());
    assert!(fake.seen.lock().unwrap().is_empty());

    // Going offline after the ledger: the status reads are never sent, and
    // the sync publishes nothing rather than a book without them.
    let offline = online();
    let flag = offline.clone();
    let watched = serve("kraken", move |_, _, target| {
        if target.starts_with("/0/private/Ledgers") {
            flag.store(true, Ordering::SeqCst);
        }
        let path = target.split('?').next().unwrap();
        let rows: serde_json::Map<String, J> = funded_ledger()
            .into_iter()
            .map(|(id, row)| (id.into(), row))
            .collect();
        let result = match path {
            "/0/private/TradesHistory" => json!({"trades": {}, "count": 0}),
            "/0/private/Ledgers" => json!({"ledger": rows, "count": rows.len()}),
            other => panic!("{other} was sent offline"),
        };
        (200, json!({"error": [], "result": result}).to_string())
    });
    let run = loopback::run_prepared(
        &backend("kraken", &watched.url),
        "kraken",
        "",
        true,
        offline,
        &wallet("bitcoin"),
    );
    assert_eq!(run.result.unwrap_err().code, "network_egress_disabled");
    assert_eq!(watched.seen.lock().unwrap().len(), 2);
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn kraken_funding_status_stops_at_the_row_cap_and_keeps_the_sync() {
    // More withdrawal entries than one command reads (`MAX_ROWS`): that
    // read fails closed like every other reader, the deposits are still
    // read, and the sync imports every ledger row, the withdrawals without
    // a txid and with the note.
    let oversized = J::Array(vec![json!(0); super::super::MAX_ROWS + 1]);
    let fake = funded_kraken(Some((oversized, answered().1)));
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(4), "{result:?}");
    assert_eq!(
        requests(&fake),
        [
            "/0/private/TradesHistory with_cursor=true&limit=100&ofs=0",
            "/0/private/Ledgers with_cursor=true&ofs=0",
            "/0/private/WithdrawStatus asset=XBT&cursor=true",
            "/0/private/DepositStatus asset=XBT&cursor=true",
            "/0/private/DepositStatus cursor=c%2B1%2F%3D",
        ]
    );
    for id in ["kraken:LW1", "kraken:LWL"] {
        assert_eq!(raw(&run.conn, id)["txid"], J::Null, "{id}");
        assert_eq!(rail(&run.conn, id), None, "{id}");
    }
    assert_eq!(txid(&run.conn, "kraken:LD1"), Some(TX_IN.into()));
    let note = dumped(at(&result, "assets"));
    assert!(
        note.contains("could not read Kraken's withdrawal status, so this sync's BTC withdrawals carry no on-chain txid")
            && note.contains("only when exactly one receipt matches their amount and time"),
        "{note}"
    );
}

#[test]
fn kraken_withdrawal_status_pages_by_cursor_and_survives_a_refused_deposit_read() {
    // Kraken lists at most a page of withdrawals (500 by default) unless
    // asked to page: every page is read, and a deposit read Kraken refuses
    // leaves the withdrawals' txids and rails in use.
    let pages = [
        json!({"withdrawals": [entry("Bitcoin", "FW1", TX_OUT, "0.006", "0.0001")],
            "next_cursor": "w2"}),
        // Named Lightning by its method alone, and not settled: the row
        // still never moved on chain.
        json!({"withdrawals": [{"method": "Bitcoin Lightning",
            "aclass": "currency", "asset": "XXBT", "refid": "FWL", "txid": TX_LN,
            "amount": "0.001", "fee": "0", "time": 1_700_000_200, "status": "Pending"}],
            "next_cursor": null}),
    ];
    let rows: serde_json::Map<String, J> = funded_ledger()
        .into_iter()
        .map(|(id, row)| (id.into(), row))
        .collect();
    let fake = serve("kraken", move |_, _, target| {
        let path = target.split('?').next().unwrap();
        let result = match path {
            "/0/private/TradesHistory" => json!({"trades": {}, "count": 0}),
            "/0/private/Ledgers" => json!({"ledger": rows, "count": rows.len()}),
            "/0/private/WithdrawStatus" if target.contains("cursor=true") => pages[0].clone(),
            "/0/private/WithdrawStatus" => pages[1].clone(),
            _ => {
                return (
                    200,
                    json!({"error": ["EGeneral:Permission denied"]}).to_string(),
                )
            }
        };
        (200, json!({"error": [], "result": result}).to_string())
    });
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(4), "{result:?}");
    assert_eq!(
        requests(&fake),
        [
            "/0/private/TradesHistory with_cursor=true&limit=100&ofs=0",
            "/0/private/Ledgers with_cursor=true&ofs=0",
            "/0/private/WithdrawStatus asset=XBT&cursor=true",
            "/0/private/WithdrawStatus cursor=w2",
            "/0/private/DepositStatus asset=XBT&cursor=true",
        ]
    );
    assert_eq!(txid(&run.conn, "kraken:LW1"), Some(TX_OUT.to_lowercase()));
    assert_eq!(rail(&run.conn, "kraken:LWL"), Some("lightning".into()));
    assert_eq!(txid(&run.conn, "kraken:LD1"), None);
    let note = dumped(at(&result, "assets"));
    assert!(
        note.contains("Kraken refused the deposit status for this API key, so its BTC deposits carry no on-chain txid"),
        "{note}"
    );
}

/// The stored row's `excluded` flag.
fn excluded(conn: &Connection, id: &str) -> bool {
    conn.query_row(
        "SELECT excluded FROM transactions WHERE external_id=?",
        [id],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or_else(|e| panic!("{id}: {e}"))
        != 0
}

/// Whether the stored row carries the reversed-funding review tag.
fn tagged_reversed(conn: &Connection, id: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM transaction_tags x JOIN tags g ON g.id=x.tag_id
           JOIN transactions t ON t.id=x.transaction_id
           WHERE t.external_id=? AND g.code='exchange-funding-reversed')",
        [id],
        |r| r.get(0),
    )
    .unwrap()
}

/// A failed BTC withdrawal (LWX) and the row booking it back (LWR).
fn reversed_pair() -> Vec<(&'static str, J)> {
    vec![
        (
            "LWX",
            row(
                "withdrawal",
                "XXBT",
                "-0.006",
                "0.0001",
                "FWX",
                1_700_000_000,
            ),
        ),
        (
            "LWR",
            row(
                "withdrawal",
                "XXBT",
                "0.006",
                "-0.0001",
                "FWX",
                1_700_090_000,
            ),
        ),
    ]
}

#[test]
fn kraken_reversed_funding_books_neither_row() {
    // A failed BTC withdrawal: Kraken books it, then books it back under
    // the same refid with the amount and fee reversed. Both rows are stored
    // excluded from accounting, each naming the other, and tagged; the note
    // names both. A pair that does not cancel exactly (another fee, a third
    // row of the refid) books as before.
    let mut ledger = reversed_pair();
    ledger.extend([
        (
            "LWA",
            row(
                "withdrawal",
                "XXBT",
                "-0.002",
                "0.0001",
                "FWA",
                1_700_000_100,
            ),
        ),
        (
            "LWB",
            row("withdrawal", "XXBT", "0.002", "0", "FWA", 1_700_090_100),
        ),
        (
            "LD1",
            row("deposit", "XXBT", "0.02", "0", "FD1", 1_700_000_200),
        ),
    ]);
    let fake = funded_kraken_with(ledger, Some(answered()));
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(5), "{result:?}");
    for (id, other) in [("kraken:LWX", "LWR"), ("kraken:LWR", "LWX")] {
        assert!(excluded(&run.conn, id), "{id}");
        assert!(tagged_reversed(&run.conn, id), "{id}");
        assert_eq!(
            raw(&run.conn, id)["_kassiber_reversed_by"],
            json!(other),
            "{id}"
        );
    }
    for id in ["kraken:LWA", "kraken:LWB", "kraken:LD1"] {
        assert!(!excluded(&run.conn, id), "{id}");
        assert_eq!(
            raw(&run.conn, id).get("_kassiber_reversed_by"),
            None,
            "{id}"
        );
    }
    let note = dumped(at(&result, "assets"));
    assert!(
        note.contains("Kraken reversed ledger row 'LWX' with 'LWR' (a failed or returned withdrawal): both are stored excluded from accounting"),
        "{note}"
    );
}

#[test]
fn kraken_reversed_funding_still_validates_both_rows() {
    // A cancelling pair is read like any movement first: an amount finer
    // than the asset's units (an ETH pair in the `crypto` scope; a BTC row
    // keeps the reference's msat reading either way) or a time Kassiber
    // cannot read refuses the sync instead of being dropped as a reversal.
    let finer = vec![
        (
            "LWX",
            row(
                "withdrawal",
                "XETH",
                "-0.000000000001",
                "0",
                "FWX",
                1_700_000_000,
            ),
        ),
        (
            "LWR",
            row(
                "withdrawal",
                "XETH",
                "0.000000000001",
                "0",
                "FWX",
                1_700_090_000,
            ),
        ),
    ];
    let mut untimed = reversed_pair();
    untimed[1].1["time"] = json!("yesterday");
    for (case, ledger, scope) in [("finer", finer, "crypto"), ("untimed", untimed, "bitcoin")] {
        let fake = funded_kraken_with(ledger, Some(answered()));
        let run = sync(&fake, scope);
        assert!(run.result.is_err(), "{case}");
        assert_eq!(
            count(&run.conn, "SELECT count(*) FROM transactions"),
            0,
            "{case}"
        );
    }
}

#[test]
fn kraken_funding_direction_is_the_endpoint_that_listed_the_entry() {
    // `DepositStatus` names the refid of a withdrawal that reads positive,
    // and of a deposit whose `WithdrawStatus` twin also exists: neither
    // gets a txid, whatever the amounts' signs say. A status without a fee
    // still names a withdrawal's txid; custody compares the row's fee.
    let ledger = vec![
        (
            "LWP",
            row("withdrawal", "XXBT", "0.004", "0", "FWP", 1_700_000_000),
        ),
        (
            "LDN",
            row("deposit", "XXBT", "-0.005", "0", "FDN", 1_700_000_100),
        ),
        (
            "LWF",
            row(
                "withdrawal",
                "XXBT",
                "-0.007",
                "0.0002",
                "FWF",
                1_700_000_200,
            ),
        ),
    ];
    let mut feeless = entry("Bitcoin", "FWF", TX_GROSS, "0.007", "0");
    feeless.as_object_mut().unwrap().remove("fee");
    let status = (
        J::Array(vec![entry("Bitcoin", "FDN", TX_OUT, "0.005", "0"), feeless]),
        vec![
            json!({"deposit": [entry("Bitcoin", "FWP", TX_IN, "0.004", "0")],
            "next_cursor": null}),
        ],
    );
    let fake = funded_kraken_with(ledger, Some(status));
    let run = sync(&fake, "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(3), "{result:?}");
    assert_eq!(txid(&run.conn, "kraken:LWP"), None);
    assert_eq!(txid(&run.conn, "kraken:LDN"), None);
    assert_eq!(txid(&run.conn, "kraken:LWF"), Some(TX_GROSS.into()));
}

#[test]
fn kraken_withdrawal_a_later_sync_finds_reversed_is_excluded() {
    // The first sync stores LWX as a withdrawal; Kraken books it back
    // afterwards. The next sync excludes the stored row (and so invalidates
    // the journals), tags it and stores the reversal excluded too. A row a
    // custody review anchors keeps its evidence and stays booked.
    for reviewed in [false, true] {
        let first = funded_kraken_with(reversed_pair()[..1].to_vec(), Some(answered()));
        let run = sync(&first, "bitcoin");
        run.result.unwrap();
        assert!(!excluded(&run.conn, "kraken:LWX"));
        if reviewed {
            run.conn
                .execute_batch(
                    "INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at)
                       SELECT 'c1','l1',workspace_id,profile_id,1,'manual_bridge','draft','2026-11-30T00:00:00Z'
                       FROM transactions WHERE external_id='kraken:LWX';
                     INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,created_at)
                       SELECT 'leg1','c1',workspace_id,profile_id,0,'source','bitcoin','BTC','bitcoin','msat',amount,id,id,'2026-11-30T00:00:00Z'
                       FROM transactions WHERE external_id='kraken:LWX';
                     UPDATE custody_components SET state='active' WHERE id='c1';",
                )
                .unwrap();
        }
        let second = funded_kraken_with(reversed_pair(), Some(answered()));
        let again = loopback::sync(
            &run.conn,
            &backend("kraken", &second.url),
            "kraken",
            "",
            true,
            online(),
        )
        .unwrap();
        assert_eq!(at(&again, "imported"), &Py::from(1), "{again:?}");
        assert!(excluded(&run.conn, "kraken:LWR"));
        assert_eq!(
            excluded(&run.conn, "kraken:LWX"),
            !reviewed,
            "reviewed: {reviewed}"
        );
        assert_eq!(tagged_reversed(&run.conn, "kraken:LWX"), !reviewed);
        assert_eq!(
            raw(&run.conn, "kraken:LWX")
                .get("_kassiber_reversed_by")
                .is_some(),
            !reviewed
        );
        assert_eq!(
            at(&again, "journal_invalidated"),
            &Py::Bool(true),
            "{again:?}"
        );
        if !reviewed {
            let changed = dumped(at(&again, "updated_records"));
            assert!(changed.contains(r#""excluded", "raw_json""#), "{changed}");
        }
    }
}

/// A later sync naming another wallet goes to the wallet holding the account
/// (`exchange_api::account_wallet`): the reversal it finds excludes and tags
/// the row stored there, and the reversal is stored there too, never twice.
#[test]
fn kraken_reversal_found_by_a_sync_naming_another_wallet_excludes_the_held_row() {
    let first = funded_kraken_with(reversed_pair()[..1].to_vec(), Some(answered()));
    let run = sync(&first, "bitcoin");
    run.result.unwrap();
    run.conn
        .execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,account_id,label,kind,config_json,created_at) VALUES('w2','ws','p','treasury','Kraken 2023','kraken','{}','fixed');")
        .unwrap();
    let second = funded_kraken_with(reversed_pair(), Some(answered()));
    let again = loopback::sync(
        &run.conn,
        &backend("kraken", &second.url),
        "kraken",
        "Kraken 2023",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(
        at(at(&again, "merged_into"), "wallet"),
        &Py::from("Kraken"),
        "{again:?}"
    );
    assert_eq!(at(&again, "imported"), &Py::from(1), "{again:?}");
    for id in ["kraken:LWX", "kraken:LWR"] {
        assert!(excluded(&run.conn, id), "{id}");
        assert!(tagged_reversed(&run.conn, id), "{id}");
        let held: Vec<String> = run
            .conn
            .prepare("SELECT w.label FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.external_id=?")
            .unwrap()
            .query_map([id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(held, ["Kraken"], "{id}");
    }
    let changed = dumped(at(&again, "updated_records"));
    assert!(changed.contains(r#""wallet": "Kraken""#), "{changed}");
}

/// Kraken answering `WithdrawStatus` with `pages` (by cursor: `true` first,
/// then `w2`, `w3`), `DepositStatus` with no entries, and `funded_ledger`.
fn paged_withdrawals(pages: Vec<(u16, J)>) -> loopback::Fake {
    let rows: serde_json::Map<String, J> = funded_ledger()
        .into_iter()
        .map(|(id, row)| (id.into(), row))
        .collect();
    serve("kraken", move |_, _, target| {
        let path = target.split('?').next().unwrap();
        let result = match path {
            "/0/private/TradesHistory" => json!({"trades": {}, "count": 0}),
            "/0/private/Ledgers" => json!({"ledger": rows, "count": rows.len()}),
            "/0/private/DepositStatus" => json!({"deposit": [], "next_cursor": null}),
            _ => {
                let at = if target.contains("cursor=true") {
                    0
                } else if target.contains("cursor=w2") {
                    1
                } else {
                    2
                };
                let (status, page) = pages[at].clone();
                if status != 200 {
                    return (200, page.to_string());
                }
                page
            }
        };
        (200, json!({"error": [], "result": result}).to_string())
    })
}

#[test]
fn kraken_withdrawal_status_read_in_part_names_no_txid_but_keeps_lightning() {
    // The first page lists LW1 on chain and LWL over Lightning. When a
    // later page fails, the cursor repeats, or the cursor is no string, the
    // direction is unread: LW1 gets no txid (that page alone cannot show it
    // is the only entry of its refid), LWL stays marked Lightning, and the
    // note says the withdrawal status could not be read.
    let first = json!({"withdrawals": [entry("Bitcoin", "FW1", TX_OUT, "0.006", "0.0001"),
        {"method": "Bitcoin Lightning", "aclass": "currency", "asset": "XXBT", "refid": "FWL",
         "txid": TX_LN, "amount": "0.001", "fee": "0", "time": 1_700_000_200, "status": "Success"}],
        "next_cursor": "w2"});
    let refused = (200, json!({"error": ["EGeneral:Internal error"]}));
    let repeated = (200, json!({"withdrawals": [], "next_cursor": "w2"}));
    let cases = [
        (
            "later page fails",
            vec![
                (200, first.clone()),
                (500, refused.1.clone()),
                (200, J::Null),
            ],
            true,
        ),
        (
            "cursor repeats",
            vec![(200, first.clone()), repeated, (200, J::Null)],
            true,
        ),
        (
            "cursor not a string",
            vec![
                (200, {
                    let mut page = first.clone();
                    page["next_cursor"] = json!(5);
                    page
                }),
                (200, J::Null),
                (200, J::Null),
            ],
            false,
        ),
    ];
    for (case, pages, lightning) in cases {
        let fake = paged_withdrawals(pages);
        let run = sync(&fake, "bitcoin");
        let result = run.result.unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(4), "{case}: {result:?}");
        assert_eq!(txid(&run.conn, "kraken:LW1"), None, "{case}");
        let expected = lightning.then(|| "lightning".to_owned());
        assert_eq!(rail(&run.conn, "kraken:LWL"), expected, "{case}");
        let note = dumped(at(&result, "assets"));
        assert!(
            note.contains("could not read Kraken's withdrawal status"),
            "{case}: {note}"
        );
    }
}

#[test]
fn kraken_setup_preview_reads_no_funding_status() {
    // The desktop's setup preview reads the two histories only; the status
    // reads belong to the sync the user starts.
    let fake = funded_kraken(Some(answered()));
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    let conn = crate::file_import::tests::fixture();
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    desktop::preview(&conn, &backend("kraken", &fake.url), &gate, "test", consent).unwrap();
    let sent = requests(&fake);
    assert!(!sent.is_empty());
    assert!(
        sent.iter()
            .all(|r| r.starts_with("/0/private/TradesHistory")
                || r.starts_with("/0/private/Ledgers")),
        "{sent:?}"
    );
}

#[test]
fn kraken_resync_keeps_a_reviewed_row_without_the_txid_it_learns() {
    // The user reviewed LW1 (an authored-active custody component anchors
    // it) before the key could read the funding status. The txid would
    // re-key the row's canonical event and turn that review back into a
    // draft, so the row keeps its stored evidence; the unreviewed rows
    // learn theirs.
    let fake = funded_kraken(None);
    let run = sync(&fake, "bitcoin");
    run.result.unwrap();
    run.conn
        .execute_batch(
            "INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at)
               SELECT 'c1','l1',workspace_id,profile_id,1,'manual_bridge','draft','2026-11-30T00:00:00Z'
               FROM transactions WHERE external_id='kraken:LW1';
             INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,created_at)
               SELECT 'leg1','c1',workspace_id,profile_id,0,'source','bitcoin','BTC','bitcoin','msat',amount,id,id,'2026-11-30T00:00:00Z'
               FROM transactions WHERE external_id='kraken:LW1';
             UPDATE custody_components SET state='active' WHERE id='c1';",
        )
        .unwrap();
    let fixed = funded_kraken(Some(answered()));
    let again = loopback::sync(
        &run.conn,
        &backend("kraken", &fixed.url),
        "kraken",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&again, "updated"), &Py::from(3), "{again:?}");
    assert_eq!(txid(&run.conn, "kraken:LW1"), None);
    assert_eq!(txid(&run.conn, "kraken:LD1"), Some(TX_IN.into()));
    assert_eq!(txid(&run.conn, "kraken:LWG"), Some(TX_GROSS.into()));
    assert_eq!(rail(&run.conn, "kraken:LWL"), Some("lightning".into()));
}

fn transfer(subtype: &str, asset: &str, amount: &str, refid: &str, time: i64) -> J {
    with(
        row("transfer", asset, amount, "0", refid, time),
        "subtype",
        subtype,
    )
}
fn notices(result: &Py) -> String {
    dumped(at(at(result, "assets"), "next_step"))
}

/// A `transfer` that does not say what it was never stops the sync and is
/// never booked by its sign: it is stored for the owner to classify, in both
/// directions and scopes, and a re-sync keeps the owner's answer.
#[test]
fn kraken_transfers_without_a_reason_are_stored_unclassified() {
    for (scope, asset, code) in [("crypto", "XETH", "ETH"), ("bitcoin", "XXBT", "BTC")] {
        let t = 1_700_000_000;
        let fake = kraken(
            vec![
                ("D1", row("deposit", "XXBT", "0.02", "0", "", t)),
                ("T1", row("transfer", asset, "0.5", "0", "", t + 1)),
                ("T2", transfer("", asset, "-0.5", "R2", t + 2)),
                ("T3", transfer("spottofutures", asset, "-1", "R3", t + 3)),
                ("T4", transfer("spotfromfutures", asset, "1", "R4", t + 4)),
                ("T5", transfer("somethingnew", asset, "0.1", "R5", t + 5)),
                ("T6", transfer("", asset, "0", "R6", t + 6)),
            ],
            vec![],
        );
        let run = sync(&fake, scope);
        let result = run.result.unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(6), "{result:?}");
        let conn = &run.conn;
        let unit = 100_000_000_000;
        for (id, direction, amount) in [
            ("T1", "inbound", unit / 2),
            ("T2", "outbound", unit / 2),
            ("T3", "outbound", unit),
            ("T4", "inbound", unit),
            ("T5", "inbound", unit / 10),
        ] {
            assert_eq!(
                stored(conn, &format!("kraken:{id}")),
                (
                    code.into(),
                    direction.into(),
                    UNCLASSIFIED_MOVEMENT_KIND.into(),
                    amount,
                    0,
                    None
                ),
                "{scope} {id}"
            );
        }
        let held = || unclassified_movement_quarantines(conn, "p").unwrap();
        assert_eq!(held().len(), 5);
        assert!(dumped(&held()[2]).contains("spottofutures"));
        // An older build must not open a book it would book these rows in.
        assert_eq!(
            count(
                conn,
                "SELECT count(*) FROM schema_migration_audits WHERE id='unclassified-movements-v1'"
            ),
            1
        );
        conn.execute_batch(
            "UPDATE transactions SET kind_override='airdrop' WHERE external_id='kraken:T1';
             UPDATE transactions SET excluded=1 WHERE external_id='kraken:T2'",
        )
        .unwrap();
        let again = loopback::sync(
            conn,
            &backend("kraken", &fake.url),
            "kraken",
            "",
            true,
            online(),
        )
        .unwrap();
        assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
        assert_eq!(held().len(), 3);
    }
    let run = sync(
        &kraken(
            vec![("D1", row("deposit", "XXBT", "0.02", "0", "", 1))],
            vec![],
        ),
        "bitcoin",
    );
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM schema_migration_audits WHERE id='unclassified-movements-v1'"
        ),
        0
    );
}

/// Kraken files earn moves under `transfer` too. They leave holdings alone
/// only while both sides agree; a missing side is named, a differing one is
/// stored for review instead of losing the difference.
#[test]
fn kraken_own_moves_are_skipped_only_when_nothing_goes_missing() {
    let t = 1_700_000_000;
    let run = sync(
        &kraken(
            vec![
                ("P1", transfer("reward", "XETH", "0.25", "E1", t)),
                // Balanced, across balance suffixes and Kraken's ETH2.
                ("A1", transfer("autoallocation", "XETH", "-1", "E1", t)),
                ("A2", transfer("autoallocation", "ETH.F", "1", "E1", t)),
                ("B1", transfer("migration", "SOL03.S", "-2", "E2", t)),
                ("B2", transfer("migration", "SOL.B", "2", "E2", t)),
                ("S1", transfer("spottostaking", "XETH", "-3", "E5", t)),
                ("S2", transfer("stakingfromspot", "ETH2.S", "3", "E5", t)),
                // One side only, and a transfer to another own account.
                ("C1", transfer("deallocation", "DOT", "0.000004", "E3", t)),
                (
                    "U1",
                    transfer("useraccounttransfer", "XXBT", "-0.00662858", "E4", t),
                ),
            ],
            vec![],
        ),
        "crypto",
    );
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(1), "{result:?}");
    assert_eq!(stored(&run.conn, "kraken:P1").2, "income");
    let named = notices(&result);
    assert!(named.contains("-0.00662858 BTC"), "{named}");
    assert!(named.contains("0.000004 DOT"), "{named}");
    assert!(!named.contains("ETH") && !named.contains("SOL"), "{named}");

    for (out, back) in [
        (("XETH", "-1"), ("ETH.F", "0.9")),
        (("XETH", "-1"), ("SOL.F", "1")),
    ] {
        for kind in ["transfer", "earn"] {
            let side = |(asset, amount): (&str, &str)| {
                with(
                    row(kind, asset, amount, "0", "E1", t),
                    "subtype",
                    "migration",
                )
            };
            let run = sync(
                &kraken(vec![("O", side(out)), ("I", side(back))], vec![]),
                "crypto",
            );
            assert_eq!(at(&run.result.unwrap(), "imported"), &Py::from(2));
            assert_eq!(
                unclassified_movement_quarantines(&run.conn, "p")
                    .unwrap()
                    .len(),
                2,
                "{kind} {back:?}"
            );
        }
    }
}

#[test]
fn kraken_spot_csv_and_api_share_ids_and_charge_cash_fees_once() {
    let csv = "txid,refid,time,type,aclass,asset,amount,fee,balance\n\
        cash,order,2023-11-14 22:13:20,spend,currency,EUR,-100,1,0\n\
        coin,order,2023-11-14 22:13:20,receive,currency,BTC,0.001,0,0.001\n";
    for order_book in [false, true] {
        let (debit, credit, history) = if order_book {
            (
                "trade",
                "trade",
                vec![(
                    "order",
                    json!({"pair":"XXBTZEUR","cost":"100","fee":"1","price":"100000"}),
                )],
            )
        } else {
            ("spend", "receive", vec![])
        };
        let csv = csv.replace("spend", debit).replace("receive", credit);
        for csv_first in [true, false] {
            let conn = crate::file_import::tests::fixture();
            conn.execute_batch("UPDATE profiles SET fiat_currency='EUR';
            INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
            VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
            let fake = kraken(
                vec![
                    ("cash", row(debit, "ZEUR", "-100", "1", "order", 1700000000)),
                    (
                        "coin",
                        row(credit, "XXBT", "0.001", "0", "order", 1700000000),
                    ),
                ],
                history.clone(),
            );
            let file =
                || crate::file_import::tests::import_into(&conn, &csv, Format::Kraken, "").unwrap();
            let api = || {
                loopback::sync(
                    &conn,
                    &backend("kraken", &fake.url),
                    "kraken",
                    "",
                    true,
                    online(),
                )
                .unwrap()
            };
            let (first, second) = if csv_first {
                (file(), api())
            } else {
                (api(), file())
            };
            assert_eq!(at(&first, "imported"), &Py::from(1));
            assert_eq!(at(&second, "imported"), &Py::from(0));
            assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 1);
            assert_eq!(stored(&conn, "kraken:coin").5.as_deref(), Some("101"));
        }
    }
}
