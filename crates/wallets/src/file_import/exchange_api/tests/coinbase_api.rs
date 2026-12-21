//! Coinbase's v2 accounts and transactions over a loopback fake, for the
//! asset scopes of docs/plan/24-crypto-assets.md. Shapes follow Coinbase's
//! documented transaction resource; the Bitcoin-scope rows stay pinned by the
//! Python reference vectors.
use super::*;
use serde_json::Value as J;

fn money(amount: &str, currency: &str) -> J {
    json!({"amount": amount, "currency": currency})
}
fn account(id: &str, code: &str, kind: &str) -> J {
    json!({"id": id, "type": "wallet", "currency": {"code": code, "type": kind}})
}
/// One transaction: `amount` in `currency`, valued at `native` EUR.
fn tx(id: &str, kind: &str, at: &str, amount: &str, currency: &str, native: Option<&str>) -> J {
    let mut row = json!({"id": id, "type": kind, "status": "completed", "created_at": at,
        "amount": money(amount, currency)});
    if let Some(native) = native {
        row["native_amount"] = money(native, "EUR");
    }
    row
}
fn with(mut value: J, key: &str, item: J) -> J {
    value[key] = item;
    value
}
fn fill(id: &str, at: &str, amount: &str, currency: &str, order: &str, price: &str) -> J {
    with(
        tx(
            id,
            "advanced_trade_fill",
            at,
            amount,
            currency,
            Some("-100"),
        ),
        "advanced_trade_fill",
        json!({"fill_price": price, "product_id": "ETH-BTC", "order_id": order,
            "commission": "0.00001", "order_side": "BUY"}),
    )
}
fn page(rows: Vec<J>) -> String {
    json!({"data": rows, "pagination": {"next_uri": null}}).to_string()
}

/// The accounts list and each account's transactions, by path.
fn serve_accounts(accounts: Vec<J>, history: Vec<(&'static str, Vec<J>)>) -> loopback::Fake {
    let accounts = page(accounts);
    let history: Vec<(String, String)> = history
        .into_iter()
        .map(|(id, rows)| (format!("/v2/accounts/{id}/transactions"), page(rows)))
        .collect();
    serve("coinbase", move |_, _, target| {
        if target == "/v2/accounts" {
            return (200, accounts.clone());
        }
        match history.iter().find(|(path, _)| path == target) {
            Some((_, body)) => (200, body.clone()),
            None => (404, "{\"errors\":[{\"id\":\"not_found\"}]}".into()),
        }
    })
}

/// A Coinbase wallet in `scope` on an Austrian EUR book.
fn book(scope: &str) -> Connection {
    let conn = crate::file_import::tests::fixture();
    conn.execute_batch(&format!(
        "UPDATE profiles SET fiat_currency='EUR', tax_country='at';
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('cb','ws','p','Coinbase','coinbase','{{\"backend\":\"fixture\",\"asset_scope\":\"{scope}\"}}','2025-01-01');"
    ))
    .unwrap();
    conn
}

fn sync(conn: &Connection, url: &str) -> Result<Py, AppError> {
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    execute(
        conn,
        "p",
        "",
        &backend("coinbase", url),
        "coinbase",
        &gate,
        "test",
        &mut |route| Some(Consent::explicit_trigger(route.request())),
        None,
    )
}

fn dump(value: &Py) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap()
}

fn requested(fake: &loopback::Fake) -> Vec<String> {
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|r| r.signed), "{seen:?}");
    seen.into_iter().map(|r| r.target).collect()
}

type Row = (String, String, String, String, i64, Option<String>);
fn rows(conn: &Connection) -> Vec<Row> {
    let mut statement = conn
        .prepare(
            "SELECT external_id, asset, direction, kind, amount, CAST(fiat_value_exact AS TEXT)
             FROM transactions ORDER BY external_id",
        )
        .unwrap();
    statement
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn coinbase_bitcoin_scope_reads_every_crypto_account_and_counts_other_assets() {
    let fake = serve_accounts(
        vec![
            account("btc", "BTC", "crypto"),
            account("eth", "ETH", "crypto"),
            account("usdc", "USDC", "crypto"),
            account("eur", "EUR", "fiat"),
            account("aapl", "AAPL", "equity"),
        ],
        vec![
            (
                "btc",
                vec![
                    tx(
                        "b1",
                        "buy",
                        "2025-01-02T10:00:00Z",
                        "0.01",
                        "BTC",
                        Some("-400"),
                    ),
                    // A fill against EUR is a sale.
                    with(
                        fill("f1", "2025-01-03T10:00:00Z", "-0.005", "BTC", "O1", "40000"),
                        "advanced_trade_fill",
                        json!({"product_id": "BTC-EUR", "order_id": "O1", "fill_price": "40000"}),
                    ),
                ],
            ),
            (
                "eth",
                vec![
                    tx(
                        "e1",
                        "buy",
                        "2025-01-04T10:00:00Z",
                        "1",
                        "ETH",
                        Some("-2000"),
                    ),
                    tx("e2", "send", "2025-01-05T10:00:00Z", "-0.5", "ETH", None),
                ],
            ),
            (
                "usdc",
                vec![tx(
                    "u1",
                    "buy",
                    "2025-01-06T10:00:00Z",
                    "100",
                    "USDC",
                    Some("-90"),
                )],
            ),
        ],
    );
    let conn = book("bitcoin");
    let result = sync(&conn, &fake.url).unwrap();
    // The same reads as the crypto scope; fiat and equity accounts are never
    // read.
    assert_eq!(
        requested(&fake),
        [
            "/v2/accounts",
            "/v2/accounts/btc/transactions",
            "/v2/accounts/eth/transactions",
            "/v2/accounts/usdc/transactions"
        ]
    );
    assert_eq!(at(&result, "imported"), &Py::from(2), "{result:?}");
    assert_eq!(
        dump(at(&result, "assets")),
        r#"{"scope": "bitcoin", "skipped": {"ETH": 2, "USDC": 1}, "excluded": {"AAPL": 1}, "next_step": "kassiber wallets update --wallet 'Coinbase' --config '{\"asset_scope\": \"crypto\"}', then sync or import again to keep ETH, USDC"}"#
    );
    assert_eq!(at(&result, "swap_pairs"), &Py::from(0));
    let kinds: Vec<_> = rows(&conn).into_iter().map(|r| (r.0, r.3)).collect();
    assert_eq!(
        kinds,
        [("coinbase:b1", "buy"), ("coinbase:f1", "sell")]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
}

#[test]
fn coinbase_bitcoin_scope_refuses_a_btc_trade_fee_in_another_crypto_asset() {
    let fake = serve_accounts(
        vec![account("btc", "BTC", "crypto")],
        vec![(
            "btc",
            vec![with(
                tx(
                    "b1",
                    "buy",
                    "2025-01-02T10:00:00Z",
                    "0.01",
                    "BTC",
                    Some("-400"),
                ),
                "buy",
                json!({"id": "B1", "fee": money("0.2", "SOL")}),
            )],
        )],
    );
    let conn = book("bitcoin");
    let error = sync(&conn, &fake.url).unwrap_err();
    assert_eq!(error.message, "Coinbase BTC buy 'b1' pays its fee in SOL");
    assert!(error.hint.unwrap().contains("asset_scope"));
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
}

/// Every row kind the crypto scope maps, across BTC, ETH and SOL accounts.
fn crypto_history() -> (Vec<J>, Vec<(&'static str, Vec<J>)>) {
    let convert = |id: &str, amount: &str, currency: &str, native: &str, trade: &str| {
        with(
            tx(
                id,
                "trade",
                "2025-02-01T10:00:00Z",
                amount,
                currency,
                Some(native),
            ),
            "trade",
            json!({"id": trade, "fee": money("0.1", "SOL")}),
        )
    };
    let accounts = vec![
        account("btc", "BTC", "crypto"),
        account("eth", "ETH", "crypto"),
        account("sol", "SOL", "crypto"),
        account("eur", "EUR", "fiat"),
    ];
    let history = vec![
        (
            "btc",
            vec![
                with(
                    tx(
                        "b1",
                        "buy",
                        "2025-01-02T10:00:00Z",
                        "0.01",
                        "BTC",
                        Some("-400"),
                    ),
                    "buy",
                    json!({"id": "B1", "commission": "1.5"}),
                ),
                convert("c-btc", "-0.005", "BTC", "-200", "T1"),
                fill(
                    "f-btc",
                    "2025-03-01T10:00:00Z",
                    "-0.02",
                    "BTC",
                    "O1",
                    "0.04",
                ),
                fill(
                    "g-btc-1",
                    "2025-03-02T10:00:00Z",
                    "-0.01",
                    "BTC",
                    "O2",
                    "0.05",
                ),
                fill(
                    "g-btc-2",
                    "2025-03-02T10:00:01Z",
                    "-0.02",
                    "BTC",
                    "O2",
                    "0.05",
                ),
            ],
        ),
        (
            "eth",
            vec![
                convert("c-eth", "0.1", "ETH", "199", "T1"),
                fill("f-eth", "2025-03-01T10:00:00Z", "0.5", "ETH", "O1", "0.04"),
                fill(
                    "g-eth-1",
                    "2025-03-02T10:00:00Z",
                    "0.2",
                    "ETH",
                    "O2",
                    "0.05",
                ),
                fill(
                    "g-eth-2",
                    "2025-03-02T10:00:01Z",
                    "0.4",
                    "ETH",
                    "O2",
                    "0.05",
                ),
                // A convert to EUR: its other leg is in the fiat account.
                with(
                    tx(
                        "c-fiat",
                        "trade",
                        "2025-04-01T10:00:00Z",
                        "-0.02",
                        "ETH",
                        Some("-40"),
                    ),
                    "trade",
                    json!({"id": "T2"}),
                ),
                tx(
                    "s-eth",
                    "sell",
                    "2025-04-02T10:00:00Z",
                    "-0.05",
                    "ETH",
                    Some("-100"),
                ),
                with(
                    tx(
                        "b-eth",
                        "buy",
                        "2025-04-03T10:00:00Z",
                        "0.3",
                        "ETH",
                        Some("-600"),
                    ),
                    "buy",
                    json!({"id": "B9", "fee": money("0.5", "SOL")}),
                ),
                with(
                    tx(
                        "o-eth",
                        "send",
                        "2025-05-01T10:00:00Z",
                        "-0.01",
                        "ETH",
                        None,
                    ),
                    "network",
                    json!({"status": "confirmed", "hash": "0xabc"}),
                ),
                tx(
                    "i-eth",
                    "receive",
                    "2025-05-02T10:00:00Z",
                    "0.2",
                    "ETH",
                    None,
                ),
                tx(
                    "r-eth",
                    "staking_reward",
                    "2025-05-03T10:00:00Z",
                    "0.001",
                    "ETH",
                    None,
                ),
            ],
        ),
        (
            "sol",
            vec![
                tx(
                    "r-sol",
                    "inflation_reward",
                    "2025-06-01T10:00:00Z",
                    "1.5",
                    "SOL",
                    None,
                ),
                tx(
                    "n-sol",
                    "interest",
                    "2025-06-02T10:00:00Z",
                    "0.25",
                    "SOL",
                    None,
                ),
            ],
        ),
    ];
    (accounts, history)
}

#[test]
fn coinbase_crypto_scope_maps_every_row_kind_and_pairs_swaps_once() {
    let (accounts, history) = crypto_history();
    let fake = serve_accounts(accounts, history);
    let conn = book("crypto");
    let result = sync(&conn, &fake.url).unwrap();
    // The fiat account is never read.
    assert_eq!(
        requested(&fake),
        [
            "/v2/accounts",
            "/v2/accounts/btc/transactions",
            "/v2/accounts/eth/transactions",
            "/v2/accounts/sol/transactions"
        ]
    );
    assert_eq!(
        dump(at(&result, "assets")),
        r#"{"scope": "crypto", "skipped": {}, "excluded": {}}"#
    );
    assert_eq!(at(&result, "swap_pairs"), &Py::from(4), "{result:?}");
    let row =
        |id: &str, asset: &str, direction: &str, kind: &str, amount: i64, value: Option<&str>| {
            (
                id.to_owned(),
                asset.to_owned(),
                direction.to_owned(),
                kind.to_owned(),
                amount,
                value.map(str::to_owned),
            )
        };
    assert_eq!(
        rows(&conn),
        [
            row(
                "coinbase:b-eth",
                "ETH",
                "inbound",
                "buy",
                30_000_000_000,
                Some("600")
            ),
            row(
                "coinbase:b1",
                "BTC",
                "inbound",
                "buy",
                1_000_000_000,
                Some("401.5")
            ),
            row("coinbase:buy:B9:fee", "SOL", "outbound", "fee", 0, None),
            row(
                "coinbase:c-btc",
                "BTC",
                "outbound",
                "swap",
                500_000_000,
                Some("200")
            ),
            row(
                "coinbase:c-eth",
                "ETH",
                "inbound",
                "swap",
                10_000_000_000,
                Some("199")
            ),
            row(
                "coinbase:c-fiat",
                "ETH",
                "outbound",
                "sell",
                2_000_000_000,
                Some("40")
            ),
            row(
                "coinbase:f-btc",
                "BTC",
                "outbound",
                "swap",
                2_000_000_000,
                Some("100")
            ),
            row(
                "coinbase:f-eth",
                "ETH",
                "inbound",
                "swap",
                50_000_000_000,
                Some("100")
            ),
            row(
                "coinbase:g-btc-1",
                "BTC",
                "outbound",
                "swap",
                1_000_000_000,
                Some("100")
            ),
            row(
                "coinbase:g-btc-2",
                "BTC",
                "outbound",
                "swap",
                2_000_000_000,
                Some("100")
            ),
            row(
                "coinbase:g-eth-1",
                "ETH",
                "inbound",
                "swap",
                20_000_000_000,
                Some("100")
            ),
            row(
                "coinbase:g-eth-2",
                "ETH",
                "inbound",
                "swap",
                40_000_000_000,
                Some("100")
            ),
            row(
                "coinbase:i-eth",
                "ETH",
                "inbound",
                "deposit",
                20_000_000_000,
                None
            ),
            row(
                "coinbase:n-sol",
                "SOL",
                "inbound",
                "interest",
                25_000_000_000,
                None
            ),
            row(
                "coinbase:o-eth",
                "ETH",
                "outbound",
                "withdrawal",
                1_000_000_000,
                None
            ),
            row(
                "coinbase:r-eth",
                "ETH",
                "inbound",
                "staking",
                100_000_000,
                None
            ),
            row(
                "coinbase:r-sol",
                "SOL",
                "inbound",
                "staking",
                150_000_000_000,
                None
            ),
            row(
                "coinbase:s-eth",
                "ETH",
                "outbound",
                "sell",
                5_000_000_000,
                Some("100")
            ),
            row("coinbase:trade:T1:fee", "SOL", "outbound", "fee", 0, None),
        ]
    );
    // Third-asset fees are fee-only spends: the whole SOL quantity is the fee.
    let fees: Vec<(String, i64)> = conn
        .prepare("SELECT external_id, fee FROM transactions WHERE kind='fee' ORDER BY external_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        fees,
        [
            ("coinbase:buy:B9:fee".to_owned(), 50_000_000_000),
            ("coinbase:trade:T1:fee".to_owned(), 10_000_000_000),
        ]
    );
    // Each fill's legs pair by their order, then by their time and price.
    let pairs: Vec<(String, String)> = conn
        .prepare(
            "SELECT min(t.external_id), max(t.external_id)
             FROM custody_component_transaction_memberships m
             JOIN transactions t ON t.id = m.transaction_id
             GROUP BY m.component_id ORDER BY 1",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        pairs,
        [
            ("coinbase:c-btc", "coinbase:c-eth"),
            ("coinbase:f-btc", "coinbase:f-eth"),
            ("coinbase:g-btc-1", "coinbase:g-eth-1"),
            ("coinbase:g-btc-2", "coinbase:g-eth-2"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );

    // A re-sync imports nothing and authors no second pair.
    let again = sync(&conn, &fake.url).unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
    assert_eq!(at(&again, "swap_pairs"), &Py::from(0));
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 19);
    assert_eq!(
        count(
            &conn,
            "SELECT count(DISTINCT component_id) FROM custody_component_transaction_memberships"
        ),
        4
    );
}

/// The crypto-scope error for one edited ETH history, with nothing stored.
fn crypto_refusal(eth: Vec<J>) -> AppError {
    let fake = serve_accounts(
        vec![
            account("btc", "BTC", "crypto"),
            account("eth", "ETH", "crypto"),
        ],
        vec![
            (
                "btc",
                vec![
                    with(
                        tx(
                            "c-btc",
                            "trade",
                            "2025-02-01T10:00:00Z",
                            "-0.005",
                            "BTC",
                            Some("-200"),
                        ),
                        "trade",
                        json!({"id": "T1"}),
                    ),
                    fill(
                        "f-btc",
                        "2025-03-01T10:00:00Z",
                        "-0.02",
                        "BTC",
                        "O1",
                        "0.04",
                    ),
                ],
            ),
            ("eth", eth),
        ],
    );
    let conn = book("crypto");
    let error = sync(&conn, &fake.url).unwrap_err();
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    error
}

#[test]
fn coinbase_crypto_scope_refuses_what_it_cannot_map_exactly() {
    let leg = |id: &str, amount: &str, trade: J| {
        with(
            tx(
                id,
                "trade",
                "2025-02-01T10:00:00Z",
                amount,
                "ETH",
                Some("199"),
            ),
            "trade",
            trade,
        )
    };
    let paired = || leg("c-eth", "0.1", json!({"id": "T1"}));
    let matched = || fill("f-eth", "2025-03-01T10:00:00Z", "0.5", "ETH", "O1", "0.04");
    let plain = |id: &str, kind: &str, amount: &str| {
        tx(id, kind, "2025-05-01T10:00:00Z", amount, "ETH", None)
    };
    let product = |product: &str| {
        with(
            matched(),
            "advanced_trade_fill",
            json!({"product_id": product, "order_id": "O1"}),
        )
    };
    let id = |id: &str| json!({ "id": id });
    for (eth, message) in [
        (
            vec![paired(), matched(), plain("e1", "earn_payout", "0.1")],
            "Coinbase ETH transaction 'e1' has unsupported type 'earn_payout'",
        ),
        (
            vec![paired(), leg("c-2", "0.1", id("T1")), matched()],
            "Coinbase trade 'T1' needs one leg in each of two crypto accounts and has 3",
        ),
        (
            vec![leg("c-eth", "-0.1", id("T1")), matched()],
            "Coinbase trade 'T1' does not have one leg out and one leg in",
        ),
        (
            vec![paired(), matched(), leg("c-3", "0.1", json!({}))],
            "Coinbase ETH trade 'c-3' has no trade id to find its other leg",
        ),
        (
            vec![paired()],
            "Coinbase order 'O1' fill at 2025-03-01T10:00:00Z for 0.04 needs one leg in each of two crypto accounts and has 1",
        ),
        (
            vec![paired(), product("SOL-BTC")],
            "Coinbase ETH fill 'f-eth' names product 'SOL-BTC', which is not a pair of its asset",
        ),
        (
            vec![paired(), matched(), leg("x1", "-0.1", id("T5")), leg("x2", "0.1", id("T5"))],
            "Coinbase trade 'T5' has both legs in ETH",
        ),
        (
            vec![paired(), matched(), plain("i1", "receive", "-0.2")],
            "Coinbase ETH receive 'i1' has a negative amount",
        ),
        (
            vec![paired(), matched(), plain("i2", "receive", "0.000000000001")],
            "Coinbase transaction 'coinbase:i2': ETH amount 1E-12 has more than 11 decimal places",
        ),
        // Forty digits would round to exactly 1 ETH at the decimal
        // context's 32 digits; the row is refused before any rounding.
        (
            vec![
                paired(),
                matched(),
                plain("i3", "receive", "1.0000000000000000000000000000000000000001"),
            ],
            "Coinbase transaction 'coinbase:i3': ETH amount 1.0000000000000000000000000000000000000001 has more than 11 decimal places",
        ),
    ] {
        let error = crypto_refusal(eth);
        assert_eq!(error.message, message, "{error:?}");
        assert_eq!(error.code, "validation", "{message}");
    }
}

#[test]
fn coinbase_bitcoin_scope_never_silently_skips_an_unreadable_account() {
    for row in [account("", "BTC", "crypto"), json!({"id":"unknown"})] {
        let fake = serve_accounts(vec![row], vec![]);
        let conn = book("bitcoin");
        assert_eq!(sync(&conn, &fake.url).unwrap_err().code, "protocol_error");
        assert!(rows(&conn).is_empty());
        assert_eq!(requested(&fake), ["/v2/accounts"]);
    }
}

#[test]
fn coinbase_crypto_scope_refuses_accounts_it_cannot_name() {
    for (listed, message) in [
        (
            json!({"id": "", "currency": {"code": "ETH", "type": "crypto"}}),
            "Coinbase listed an account in ETH without an id",
        ),
        (
            json!({"id": "x", "currency": {"type": "crypto"}}),
            "Coinbase listed an account without a currency",
        ),
    ] {
        let fake = serve_accounts(vec![listed], vec![]);
        let conn = book("crypto");
        let error = sync(&conn, &fake.url).unwrap_err();
        assert_eq!(error.message, message);
        assert_eq!(requested(&fake), ["/v2/accounts"]);
    }
}

/// The bitcoin scope refuses a BTC row that may be one leg of a
/// crypto-to-crypto trade, naming it and the scope command, instead of
/// booking a tax-neutral swap as a fiat-priced sale (an Austrian book would
/// realize a gain). A fill on a fiat-quoted product stays a sale.
#[test]
fn coinbase_bitcoin_scope_refuses_a_btc_leg_of_a_crypto_trade() {
    let convert = with(
        tx(
            "c1",
            "trade",
            "2025-01-03T10:00:00Z",
            "-0.005",
            "BTC",
            Some("-200"),
        ),
        "trade",
        json!({"id": "T1"}),
    );
    let quoted = |product: &str| {
        with(
            fill("f1", "2025-01-03T10:00:00Z", "-0.005", "BTC", "O1", "1"),
            "advanced_trade_fill",
            json!({"product_id": product, "order_id": "O1", "fill_price": "1"}),
        )
    };
    // The other leg, in the other crypto account the sync reads in every
    // scope.
    let other_convert = with(
        tx(
            "c2",
            "trade",
            "2025-01-03T10:00:00Z",
            "0.1",
            "ETH",
            Some("200"),
        ),
        "trade",
        json!({"id": "T1"}),
    );
    let other_fill = |product: &str, amount: &str, currency: &str| {
        with(
            fill("f2", "2025-01-03T10:00:00Z", amount, currency, "O1", "1"),
            "advanced_trade_fill",
            json!({"product_id": product, "order_id": "O1", "fill_price": "1"}),
        )
    };
    for (row, other, message) in [
        (
            convert,
            ("eth", other_convert),
            "Coinbase BTC convert 'c1' trades against ETH, which the bitcoin asset scope does not import",
        ),
        (
            quoted("ETH-BTC"),
            ("eth", other_fill("ETH-BTC", "0.1", "ETH")),
            "Coinbase BTC fill 'f1' trades against ETH, which the bitcoin asset scope does not import",
        ),
        (
            quoted("BTC-USDC"),
            ("usdc", other_fill("BTC-USDC", "200", "USDC")),
            "Coinbase BTC fill 'f1' trades against USDC, which the bitcoin asset scope does not import",
        ),
    ] {
        let fake = serve_accounts(
            vec![
                account("btc", "BTC", "crypto"),
                account(other.0, &other.0.to_uppercase(), "crypto"),
            ],
            vec![("btc", vec![row]), (other.0, vec![other.1])],
        );
        let conn = book("bitcoin");
        let error = sync(&conn, &fake.url).unwrap_err();
        assert_eq!(error.message, message);
        assert_eq!(
            error.hint.as_deref(),
            Some(r#"Kassiber does not book one leg of a swap as a sale or purchase. To import both legs, run kassiber wallets update --wallet 'Coinbase' --config '{"asset_scope": "crypto"}' and sync again."#)
        );
        assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    }
}

/// An Austrian book's BTC -> ETH convert: the bitcoin scope refuses it and
/// stores nothing; the crypto scope stores it as two paired swap legs (no
/// sale, so no realized gain), once.
#[test]
fn coinbase_austrian_convert_is_a_swap_only_in_the_crypto_scope() {
    let convert = |id: &str, amount: &str, currency: &str, native: &str| {
        with(
            tx(
                id,
                "trade",
                "2025-02-01T10:00:00Z",
                amount,
                currency,
                Some(native),
            ),
            "trade",
            json!({"id": "T1"}),
        )
    };
    let fake = serve_accounts(
        vec![
            account("btc", "BTC", "crypto"),
            account("eth", "ETH", "crypto"),
        ],
        vec![
            ("btc", vec![convert("c-btc", "-0.005", "BTC", "-200")]),
            ("eth", vec![convert("c-eth", "0.1", "ETH", "199")]),
        ],
    );
    let conn = book("bitcoin");
    sync(&conn, &fake.url).unwrap_err();
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    assets::Scope::Crypto.store(&conn, "p", "cb").unwrap();
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(2), "{result:?}");
    assert_eq!(at(&result, "swap_pairs"), &Py::from(1));
    let kinds: Vec<_> = rows(&conn).into_iter().map(|r| (r.0, r.3)).collect();
    assert_eq!(
        kinds,
        [("coinbase:c-btc", "swap"), ("coinbase:c-eth", "swap")]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
    let again = sync(&conn, &fake.url).unwrap();
    assert_eq!(at(&again, "swap_pairs"), &Py::from(0));
}

/// An ETH buy paying its fee in BTC: the bitcoin scope leaves the ETH out
/// but books the BTC fee, as the same row the crypto scope books.
#[test]
fn coinbase_books_a_btc_fee_of_another_assets_trade_in_both_scopes() {
    let history = || {
        vec![(
            "eth",
            vec![with(
                tx(
                    "e1",
                    "buy",
                    "2025-01-02T10:00:00Z",
                    "1",
                    "ETH",
                    Some("-2000"),
                ),
                "buy",
                json!({"id": "E1", "fee": money("0.0001", "BTC")}),
            )],
        )]
    };
    let accounts = || vec![account("eth", "ETH", "crypto")];
    let mut fees = vec![];
    for scope in ["bitcoin", "crypto"] {
        let fake = serve_accounts(accounts(), history());
        let conn = book(scope);
        sync(&conn, &fake.url).unwrap();
        let btc: Vec<Row> = rows(&conn).into_iter().filter(|r| r.1 == "BTC").collect();
        assert_eq!(btc.len(), 1, "{scope}: {btc:?}");
        fees.push((
            btc,
            count(&conn, "SELECT fee FROM transactions WHERE asset='BTC'"),
        ));
    }
    assert_eq!(fees[0], fees[1]);
    assert_eq!(fees[0].1, 10_000_000);
}

/// Two fills of one order at the same time and price pair by size, each
/// outgoing leg with the incoming leg of its own fill.
#[test]
fn coinbase_pairs_fills_sharing_a_time_and_price_by_size() {
    let at = "2025-03-01T10:00:00Z";
    let fake = serve_accounts(
        vec![
            account("btc", "BTC", "crypto"),
            account("eth", "ETH", "crypto"),
        ],
        vec![
            (
                "btc",
                vec![
                    fill("b-1", at, "-0.04", "BTC", "O2", "0.04"),
                    fill("b-2", at, "-0.02", "BTC", "O2", "0.04"),
                ],
            ),
            (
                "eth",
                vec![
                    fill("e-1", at, "0.5", "ETH", "O2", "0.04"),
                    fill("e-2", at, "1", "ETH", "O2", "0.04"),
                ],
            ),
        ],
    );
    let conn = book("crypto");
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at_key(&result, "swap_pairs"), Py::from(2), "{result:?}");
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    let external = |id: &str| -> String {
        conn.query_row(
            "SELECT external_id FROM transactions WHERE id=?",
            [id],
            |r| r.get(0),
        )
        .unwrap()
    };
    let mut pairs: Vec<(String, String)> = kassiber_transfers::transaction_pairs(&conn, &scope)
        .unwrap()
        .iter()
        .map(|(out, into)| (external(out), external(into)))
        .collect();
    pairs.sort();
    assert_eq!(
        pairs,
        [
            ("coinbase:b-1", "coinbase:e-2"),
            ("coinbase:b-2", "coinbase:e-1")
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
}

fn at_key(value: &Py, key: &str) -> Py {
    at(value, key).clone()
}

/// A BTC send as Coinbase documents it: `amount` includes the network fee.
fn send(id: &str, status: &str, network: J) -> J {
    let mut row = with(
        tx(id, "send", "2025-03-01T10:00:00Z", "-0.00133", "BTC", None),
        "network",
        network,
    );
    row["status"] = json!(status);
    row["to"] = json!({"resource": "bitcoin_address", "address": "bc1q"});
    row
}
fn on_chain(hash: &str) -> J {
    json!({"status": "confirmed", "name": "bitcoin", "hash": hash,
        "transaction_fee": money("0.00033", "BTC"),
        "transaction_amount": money("0.001", "BTC")})
}
fn btc_history(rows: Vec<J>) -> loopback::Fake {
    serve_accounts(vec![account("btc", "BTC", "crypto")], vec![("btc", rows)])
}
type Stored = (String, String, i64, i64, String);
fn stored(conn: &Connection) -> Vec<Stored> {
    let mut statement = conn
        .prepare("SELECT external_id, direction, amount, fee, raw_json FROM transactions ORDER BY external_id")
        .unwrap();
    statement
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A completed send is what it sent with the network fee apart, keyed by
/// Coinbase's id; its hash stays in the stored row for custody.
#[test]
fn coinbase_send_books_what_it_sent_and_its_network_fee() {
    let hash = "ab".repeat(32);
    let fake = btc_history(vec![send("s-1", "completed", on_chain(&hash))]);
    let conn = book("bitcoin");
    sync(&conn, &fake.url).unwrap();
    let rows = stored(&conn);
    assert_eq!(rows.len(), 1);
    let (id, direction, amount, fee, raw) = &rows[0];
    assert_eq!(
        (id.as_str(), direction.as_str(), *amount, *fee),
        ("coinbase:s-1", "outbound", 100_000_000, 33_000_000)
    );
    let raw: J = serde_json::from_str(raw).unwrap();
    assert_eq!(raw["network"]["hash"], json!(hash));
    assert!(raw.get("normalized_network").is_none());
}

#[test]
fn coinbase_waits_for_completed_orders_and_their_fees() {
    let at = "2025-02-01T10:00:00Z";
    let conn = book("crypto");
    let order = |id, kind, status| {
        with(
            tx(id, kind, at, "0.001", "BTC", Some("-100")),
            "status",
            json!(status),
        )
    };
    let fake = btc_history(vec![
        with(
            order("b", "buy", "pending"),
            "buy",
            json!({"fee":money("0.5", "ETH")}),
        ),
        order("s", "sell", "canceled"),
        order("r", "staking_reward", "expired"),
        order("f", "advanced_trade_fill", "failed"),
        order("c", "trade", "waiting_for_clearing"),
    ]);
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at_key(&result, "imported"), Py::from(0));
    assert_eq!(
        at_key(&result, "skipped"),
        dict([("unsettled_orders", Py::from(5))])
    );
    assert!(rows(&conn).is_empty());
    let fake = btc_history(vec![order("b", "buy", "completed")]);
    sync(&conn, &fake.url).unwrap();
    sync(&conn, &fake.url).unwrap();
    assert_eq!(rows(&conn).len(), 1);
    for (status, error) in [
        (Some("unrecognized"), "validation"),
        (None, "protocol_error"),
    ] {
        let mut row = order("new", "buy", status.unwrap_or_default());
        if status.is_none() {
            row.as_object_mut().unwrap().remove("status");
        }
        let fake = btc_history(vec![row]);
        assert_eq!(sync(&conn, &fake.url).unwrap_err().code, error);
        assert_eq!(rows(&conn).len(), 1);
    }
}

#[test]
fn coinbase_resync_flags_stored_cancelled_amounts_and_fees_even_if_the_fee_disappears() {
    let at = "2025-02-01T10:00:00Z";
    let conn = book("crypto");
    let buy = with(
        tx("b", "buy", at, "0.001", "BTC", Some("-100")),
        "buy",
        json!({"id":"B1","fee":money("0.5","ETH")}),
    );
    let reward = tx("r", "staking_reward", at, "0.01", "BTC", None);
    let fake = btc_history(vec![buy.clone(), reward.clone()]);
    sync(&conn, &fake.url).unwrap();
    assert_eq!(rows(&conn).len(), 3);
    let mut cancelled = with(buy, "status", json!("canceled"));
    // Neither the fee nor its buy id is present on the final answer.
    // The earlier fee's raw transaction still carries the Coinbase id.
    cancelled.as_object_mut().unwrap().remove("buy");
    let fake = btc_history(vec![
        cancelled,
        with(reward, "status", json!("expired")),
        tx("other", "staking_reward", at, "0.002", "BTC", None),
    ]);
    let blocked = |expected| {
        let error = sync(&conn, &fake.url).unwrap_err();
        assert_eq!(error.code, "validation");
        let Py::List(ids) = at_key(error.details.as_ref().unwrap(), "transaction_ids") else {
            panic!("expected local transaction ids");
        };
        assert_eq!(ids.len(), expected);
        assert_eq!(rows(&conn).len(), 3);
    };
    blocked(3);
    // A replacement connection shares no active rows with the old one.
    // The cancelled ids must still find the old wallet, including its fee.
    conn.execute_batch(r#"UPDATE wallets SET label='Earlier' WHERE id='cb';
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('fresh','ws','p','Coinbase','coinbase','{"backend":"fixture","asset_scope":"crypto"}','2025-01-01');"#).unwrap();
    blocked(3);
    // Excluding just the old principal and reward still leaves the fee.
    conn.execute(
        "UPDATE transactions SET excluded=1 WHERE external_id IN ('coinbase:b','coinbase:r')",
        [],
    )
    .unwrap();
    blocked(1);
    conn.execute(
        "UPDATE transactions SET excluded=1 WHERE external_id='coinbase:buy:B1:fee'",
        [],
    )
    .unwrap();
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at_key(&result, "imported"), Py::from(1));
    let owner: String = conn
        .query_row(
            "SELECT wallet_id FROM transactions WHERE external_id='coinbase:other'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        owner, "fresh",
        "cancelled ids must never redirect a new import"
    );
}

#[test]
fn coinbase_cancellations_do_not_cross_profiles_or_platforms() {
    let conn = book("crypto");
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('outside','ws','q','Elsewhere','coinbase','{}','2025'),
               ('different','ws','p','Other type','kraken','{}','2025');
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,
              direction,asset,amount,fee,counterparty,created_at)
         VALUES('foreign','ws','q','outside','coinbase:x','f1','2025','inbound','BTC',100,0,'Coinbase','2025'),
               ('other','ws','p','different','coinbase:x','f2','2025','inbound','BTC',100,0,'Coinbase','2025'),
               ('custom','ws','p','wallet','coinbase:x','f3','2025','inbound','BTC',100,0,NULL,'2025');",
    ).unwrap();
    let time = "2025-02-01T10:00:00Z";
    let fake = btc_history(vec![
        with(
            tx("x", "staking_reward", time, "0.001", "BTC", None),
            "status",
            json!("canceled"),
        ),
        tx("fresh", "staking_reward", time, "0.001", "BTC", None),
    ]);
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at_key(&result, "imported"), Py::from(1));
    conn.execute(
        "UPDATE transactions SET counterparty='Coinbase' WHERE id='custom'",
        [],
    )
    .unwrap();
    let error = sync(&conn, &fake.url).unwrap_err();
    assert_eq!(
        at_key(error.details.as_ref().unwrap(), "transaction_ids"),
        Py::List(vec![s("custom")])
    );
}

#[test]
fn coinbase_does_not_book_one_side_of_a_pending_convert() {
    let convert = |id, asset, amount, status| {
        let tx = tx(
            id,
            "trade",
            "2025-02-01T10:00:00Z",
            amount,
            asset,
            Some("100"),
        );
        with(
            with(tx, "trade", json!({"id":"T"})),
            "status",
            json!(status),
        )
    };
    for scope in ["bitcoin", "crypto"] {
        let conn = book(scope);
        for (from, to) in [
            ("completed", "pending"),
            ("pending", "completed"),
            ("pending", "pending"),
        ] {
            let fake = serve_accounts(
                vec![
                    account("btc", "BTC", "crypto"),
                    account("eth", "ETH", "crypto"),
                ],
                vec![
                    ("btc", vec![convert("left", "BTC", "-0.01", from)]),
                    ("eth", vec![convert("right", "ETH", "0.1", to)]),
                ],
            );
            let result = sync(&conn, &fake.url);
            if from == to {
                assert_eq!(at_key(&result.unwrap(), "imported"), Py::from(0));
            } else {
                assert_eq!(result.unwrap_err().code, "validation");
            }
            assert!(rows(&conn).is_empty());
        }
    }
}

/// Only completed movements are booked. An unknown status refuses the sync.
/// A missing one is read as earlier builds read it.
#[test]
fn coinbase_books_only_completed_movements() {
    let mut receive = tx("r-1", "receive", "2025-03-02T10:00:00Z", "0.1", "BTC", None);
    receive["status"] = json!("pending");
    let fake = btc_history(vec![
        send("s-1", "pending", json!({"status": "pending"})),
        send("s-2", "canceled", json!({"status": "pending"})),
        send("s-3", "expired", json!({"status": "pending"})),
        send("s-4", "failed", json!({"status": "pending"})),
        send("s-5", "waiting_for_signature", json!({"status": "pending"})),
        send("s-6", " Completed ", on_chain(&"cd".repeat(32))),
        receive,
    ]);
    let conn = book("bitcoin");
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(
        dump(at(&result, "skipped")),
        r#"{"unsettled_movements": 6}"#
    );
    let ids: Vec<String> = stored(&conn).into_iter().map(|r| r.0).collect();
    assert_eq!(ids, ["coinbase:s-6"]);

    for status in [json!("settled"), json!(""), json!(1)] {
        let mut row = send("s-1", "completed", on_chain(&"ab".repeat(32)));
        row["status"] = status.clone();
        let fake = btc_history(vec![row]);
        let conn = book("bitcoin");
        let error = sync(&conn, &fake.url).unwrap_err();
        assert!(
            error
                .message
                .starts_with("Coinbase BTC send 's-1' has status '"),
            "{status}: {}",
            error.message
        );
        assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    }
    // Coinbase documents the status as required: none, or null, proves no
    // settlement, so the row is left out like a pending one.
    let mut missing = send("s-1", "completed", on_chain(&"ab".repeat(32)));
    missing.as_object_mut().unwrap().remove("status");
    let mut null = send("s-2", "completed", on_chain(&"cd".repeat(32)));
    null["status"] = J::Null;
    let fake = btc_history(vec![missing, null]);
    let conn = book("bitcoin");
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(
        dump(at(&result, "skipped")),
        r#"{"unsettled_movements": 2}"#
    );
    assert!(stored(&conn).is_empty());
}

/// A send synced while pending is booked under the same id once it
/// completes, whatever hash it then names.
#[test]
fn coinbase_send_keeps_its_id_from_pending_to_completed() {
    let conn = book("bitcoin");
    let pending = btc_history(vec![send("s-1", "pending", json!({"status": "pending"}))]);
    sync(&conn, &pending.url).unwrap();
    assert!(stored(&conn).is_empty());
    let done = btc_history(vec![send("s-1", "completed", on_chain(&"ab".repeat(32)))]);
    sync(&conn, &done.url).unwrap();
    sync(&conn, &done.url).unwrap();
    let ids: Vec<String> = stored(&conn).into_iter().map(|r| r.0).collect();
    assert_eq!(ids, ["coinbase:s-1"]);
}

/// A fee that is not exactly in the send's asset, one on a deposit, one not
/// less than the send, or one that does not add up with the stated amount
/// sent refuses the sync.
#[test]
fn coinbase_refuses_a_network_fee_it_cannot_book_exactly() {
    let hash = "ab".repeat(32);
    let fee = |amount: &str, currency: &str| {
        let mut network = on_chain(&hash);
        network["transaction_fee"] = money(amount, currency);
        network
            .as_object_mut()
            .unwrap()
            .remove("transaction_amount");
        network
    };
    let mut sent = on_chain(&hash);
    sent["transaction_amount"] = money("0.0011", "BTC");
    let mut deposit = with(
        tx("r-1", "send", "2025-03-02T10:00:00Z", "0.1", "BTC", None),
        "network",
        fee("0.0001", "BTC"),
    );
    deposit["from"] = json!({"resource": "bitcoin_network"});
    let mut unstated = on_chain(&hash);
    unstated["transaction_fee"] = json!({"currency": "BTC"});
    unstated
        .as_object_mut()
        .unwrap()
        .remove("transaction_amount");
    let mut finer = send("s-1", "completed", fee("0.00033", "BTC"));
    finer["amount"] = money("-0.001330000005", "BTC");
    for (row, message) in [
        (send("s-1", "completed", unstated), "Coinbase BTC send 's-1' states a network fee without an amount"),
        (finer, "Coinbase BTC send 's-1' sent 0.001000000005, finer than 1 msat, after its network fee of 0.00033"),
        (send("s-1", "completed", fee("0.00033", "ETH")), "Coinbase BTC send 's-1' states its network fee in ETH"),
        (send("s-1", "completed", fee("-0.00033", "BTC")), "Coinbase BTC send 's-1' states a network fee of -0.00033"),
        (send("s-1", "completed", fee("0.00133", "BTC")), "Coinbase BTC send 's-1' states a network fee of 0.00133, not less than its amount 0.00133"),
        (send("s-1", "completed", fee("0.000000000001", "BTC")), "Coinbase BTC send 's-1' pays a network fee of 1E-12, finer than 1 msat"),
        (send("s-1", "completed", sent), "Coinbase BTC send 's-1' sent 0.0011 with a network fee of 0.00033, which does not add up to its amount 0.00133"),
        (deposit, "Coinbase BTC send 'r-1' arrives with a network fee of 0.0001"),
    ] {
        let fake = btc_history(vec![row]);
        let conn = book("bitcoin");
        let error = sync(&conn, &fake.url).unwrap_err();
        assert_eq!(error.message, message);
        assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    }
    // A zero fee, in any spelling, leaves the amount as it is.
    let fake = btc_history(vec![send("s-1", "completed", fee("0", "BTC"))]);
    let conn = book("bitcoin");
    sync(&conn, &fake.url).unwrap();
    assert_eq!(stored(&conn)[0].2, 133_000_000);
}

/// A move Coinbase states stayed inside Coinbase is marked off chain.
#[test]
fn coinbase_marks_moves_inside_coinbase() {
    let mut user = send(
        "s-1",
        "completed",
        json!({"status": "off_blockchain", "name": "bitcoin"}),
    );
    user["to"] = json!({"id": "u", "resource": "user"});
    let mut account = send(
        "s-2",
        "completed",
        json!({"status": "confirmed", "name": "bitcoin"}),
    );
    account["to"] = json!({"resource": "account"});
    let mut email = send("s-3", "completed", json!({"status": "pending"}));
    email["status"] = json!("completed");
    email["to"] = json!({"resource": "email", "email": "a@example.org"});
    let chain = send("s-4", "completed", on_chain(&"ab".repeat(32)));
    let fake = btc_history(vec![user, account, email, chain]);
    let conn = book("bitcoin");
    sync(&conn, &fake.url).unwrap();
    let marks: Vec<(String, J, J)> = stored(&conn)
        .into_iter()
        .map(|r| {
            let raw: J = serde_json::from_str(&r.4).unwrap();
            (
                r.0,
                raw["normalized_network"].clone(),
                raw["_kassiber_address"].clone(),
            )
        })
        .collect();
    // A send on chain names its destination for custody's address veto.
    assert_eq!(
        marks,
        [
            ("coinbase:s-1", json!("internal"), J::Null),
            ("coinbase:s-2", json!("internal"), J::Null),
            ("coinbase:s-3", json!("internal"), J::Null),
            ("coinbase:s-4", J::Null, json!("bc1q")),
        ]
        .map(|(id, mark, address)| (id.to_owned(), mark, address))
    );
}

/// A movement an earlier build stored under its chain hash keeps that id
/// on a re-sync instead of being stored twice: a fee-free one matches, a
/// fee-bearing one is a changed row the user decides about.
#[test]
fn coinbase_resync_finds_movements_stored_under_their_hash() {
    let hash = "ab".repeat(32);
    let conn = book("bitcoin");
    let receive = with(
        with(
            tx("r-1", "send", "2025-03-02T10:00:00Z", "0.1", "BTC", None),
            "network",
            json!({"status": "confirmed", "name": "bitcoin", "hash": hash.to_uppercase()}),
        ),
        "from",
        json!({"resource": "bitcoin_network"}),
    );
    let old_send = send("s-1", "completed", on_chain(&"cd".repeat(32)));
    // What an earlier build stored: the hash as id, the whole debit, no fee.
    for (id, external, direction, amount, row) in [
        ("t-r", hash.clone(), "inbound", 10_000_000_000_i64, &receive),
        ("t-s", "cd".repeat(32), "outbound", 133_000_000, &old_send),
    ] {
        conn.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at)
             VALUES(?1,'ws','p','cb',?1,?2,?3,?4,'BTC',?5,0,?6,?7,'2025-04-01')",
            params![
                id,
                external,
                row["created_at"].as_str().unwrap(),
                direction,
                amount,
                if direction == "inbound" { "deposit" } else { "withdrawal" },
                row.to_string()
            ],
        )
        .unwrap();
    }
    let fake = btc_history(vec![receive.clone()]);
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(0), "{result:?}");
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 2);

    let fake = btc_history(vec![receive, old_send]);
    let error = sync(&conn, &fake.url).unwrap_err();
    assert_eq!(error.code, "import_changed_rows");
    let details = error.details.as_ref().unwrap();
    assert_eq!(at_key(details, "corrected"), Py::from(1));
    let Py::List(rows) = at_key(details, "rows") else {
        panic!("missing changed rows");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(at_key(&rows[0], "stored_external_id"), s("cd".repeat(32)));
    assert_eq!(at_key(&rows[0], "stored_amount"), s("0.00133"));
    assert_eq!(at_key(&rows[0], "file_amount"), s("0.001"));
    assert!(error.message.contains("0.001 at the exchange"));
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 2);
}

/// One legacy row as an earlier build stored it: the hash as id.
fn store_legacy(conn: &Connection, id: &str, external: &str, row: &J, amount: i64, excluded: bool) {
    let direction = if row["amount"]["amount"].as_str().unwrap().starts_with('-') {
        "outbound"
    } else {
        "inbound"
    };
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,occurred_at,direction,asset,amount,fee,kind,raw_json,excluded,created_at)
         VALUES(?1,'ws','p','cb',?1,?2,?3,?4,'BTC',?5,0,?6,?7,?8,'2025-04-01')",
        params![
            id,
            external,
            row["created_at"].as_str().unwrap(),
            direction,
            amount,
            if direction == "inbound" { "deposit" } else { "withdrawal" },
            row.to_string(),
            excluded as i64,
        ],
    )
    .unwrap();
}

/// The documented repair of a legacy fee-bearing send converges: once the
/// owner imported Coinbase's values as a correction and excluded the
/// stored gross row, the next sync matches the correction; excluding the
/// gross row alone lets the sync store the movement under its Coinbase id.
#[test]
fn coinbase_legacy_repair_by_correction_or_exclusion_converges() {
    let hash = "cd".repeat(32);
    let old_send = send("s-1", "completed", on_chain(&hash));
    let conn = book("bitcoin");
    store_legacy(&conn, "t-s", &hash, &old_send, 133_000_000, false);
    let fake = btc_history(vec![old_send.clone()]);
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    execute_with(
        &conn,
        "p",
        "",
        &backend("coinbase", &fake.url),
        "coinbase",
        &gate,
        "test",
        &mut |route| Some(Consent::explicit_trigger(route.request())),
        None,
        Some(ChangedRows::Import),
        None,
    )
    .unwrap();
    conn.execute("UPDATE transactions SET excluded=1 WHERE id='t-s'", [])
        .unwrap();
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(0), "{result:?}");
    let active: Vec<(String, i64, i64)> = conn
        .prepare("SELECT external_id, amount, fee FROM transactions WHERE excluded=0")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(active, [(hash.clone(), 100_000_000, 33_000_000)]);

    let conn = book("bitcoin");
    store_legacy(&conn, "t-s", &hash, &old_send, 133_000_000, true);
    sync(&conn, &fake.url).unwrap();
    let active: Vec<String> = conn
        .prepare("SELECT external_id FROM transactions WHERE excluded=0")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(active, ["coinbase:s-1"]);
}

/// Two stored rows under different spellings of one movement's hash refuse
/// the sync without naming Coinbase's id or the hash, and a response that
/// echoes the key is refused before any stored id is read.
#[test]
fn coinbase_stored_id_refusals_name_no_provider_value() {
    let hash = "ab".repeat(32);
    let receive = with(
        with(
            tx("r-1", "send", "2025-03-02T10:00:00Z", "0.1", "BTC", None),
            "network",
            json!({"status": "confirmed", "name": "bitcoin", "hash": hash}),
        ),
        "from",
        json!({"resource": "bitcoin_network"}),
    );
    let conn = book("bitcoin");
    store_legacy(&conn, "t-1", &hash, &receive, 10_000_000_000, false);
    store_legacy(
        &conn,
        "t-2",
        &hash.to_uppercase(),
        &receive,
        10_000_000_000,
        false,
    );
    let fake = btc_history(vec![receive.clone()]);
    let error = sync(&conn, &fake.url).unwrap_err();
    let text = format!("{} {:?} {:?}", error.message, error.hint, error.details);
    assert!(
        error.message.contains("2 different chain-hash ids"),
        "{text}"
    );
    assert!(
        !text.contains("r-1") && !text.to_lowercase().contains(&hash),
        "{text}"
    );

    let mut echoed = receive;
    echoed["description"] = json!(loopback::KEY);
    let fake = btc_history(vec![echoed]);
    let error = sync(&conn, &fake.url).unwrap_err();
    assert_eq!(error.code.as_str(), "credential_echo", "{}", error.message);
    assert!(!format!("{error:?}").contains(loopback::KEY));
}

/// A legacy movement "Reset book data" kept takes its old transaction id
/// back on the re-sync, so the decisions kept with it bind again.
#[test]
fn coinbase_resync_after_a_reset_reclaims_the_legacy_id() {
    let hash = "ab".repeat(32);
    let receive = with(
        with(
            tx("r-1", "send", "2025-03-02T10:00:00Z", "0.1", "BTC", None),
            "network",
            json!({"status": "confirmed", "name": "bitcoin", "hash": hash}),
        ),
        "from",
        json!({"resource": "bitcoin_network"}),
    );
    let conn = book("bitcoin");
    conn.execute(
        "INSERT INTO book_reset_transactions(transaction_id,workspace_id,profile_id,wallet_id,fingerprint,external_id,occurred_at,direction,asset,amount,fee,amount_includes_fee,created_at)
         VALUES('t-old','ws','p','cb','fp-old',?1,'2025-03-02T10:00:00Z','inbound','BTC',10000000000,0,0,'2025-04-01')",
        [&hash],
    )
    .unwrap();
    let fake = btc_history(vec![receive]);
    sync(&conn, &fake.url).unwrap();
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT id, external_id FROM transactions")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, [("t-old".to_owned(), hash)]);
}

/// The import guard reads Coinbase's network object as custody does: a BTC
/// send naming the bitcoin network is mainnet evidence, refused in a book
/// bound to testnet; an object naming no network declares nothing.
#[test]
fn coinbase_bitcoin_network_objects_are_mainnet_evidence_at_import() {
    let testnet = |conn: &Connection| {
        conn.execute_batch(
            "INSERT INTO book_network_bindings(profile_id,environment_id,environment,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env','test',NULL,'[{\"chain\":\"bitcoin\",\"network\":\"test\",\"domain_id\":\"bound-test\",\"chain_instance_id\":null}]','[]','d','fixed');",
        )
        .unwrap();
    };
    let conn = book("bitcoin");
    testnet(&conn);
    let fake = btc_history(vec![send("s-1", "completed", on_chain(&"ab".repeat(32)))]);
    let error = sync(&conn, &fake.url).unwrap_err();
    assert_eq!(
        error.message, "Observation belongs to a different book environment",
        "{error:?}"
    );
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);

    let conn = book("bitcoin");
    testnet(&conn);
    let mut unnamed = on_chain(&"ab".repeat(32));
    unnamed.as_object_mut().unwrap().remove("name");
    let fake = btc_history(vec![send("s-1", "completed", unnamed)]);
    sync(&conn, &fake.url).unwrap();
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 1);
}

/// A deposit an earlier build stored as `coinbase:r-1` while Coinbase still
/// had it pending, and the same deposit as Coinbase reads it once
/// completed.
fn pending_then_completed() -> (J, J) {
    let completed = with(
        with(
            tx("r-1", "send", "2025-03-02T10:00:00Z", "0.1", "BTC", None),
            "network",
            json!({"status": "confirmed", "name": "bitcoin"}),
        ),
        "from",
        json!({"resource": "bitcoin_network"}),
    );
    let mut pending = completed.clone();
    pending["status"] = json!("pending");
    pending["network"]["status"] = json!("pending");
    (pending, completed)
}

fn stored_status(conn: &Connection) -> Vec<(String, J, i64)> {
    conn.prepare("SELECT id, raw_json, excluded FROM transactions ORDER BY id")
        .unwrap()
        .query_map([], |r| {
            let raw: String = r.get(1)?;
            let raw: J = serde_json::from_str(&raw).unwrap();
            Ok((r.get(0)?, raw["status"].clone(), r.get(2)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The re-sync of a movement stored unsettled refreshes its stored evidence
/// once Coinbase completed it, which clears custody's repair hold (custody
/// reads the stored status); excluded while unsettled, it comes back into
/// the book once, as the same row.
#[test]
fn coinbase_resync_settles_a_movement_stored_unsettled() {
    for excluded in [false, true] {
        let (pending, completed) = pending_then_completed();
        let conn = book("bitcoin");
        store_legacy(
            &conn,
            "t-r",
            "coinbase:r-1",
            &pending,
            10_000_000_000,
            excluded,
        );
        let fake = btc_history(vec![completed]);
        let result = sync(&conn, &fake.url).unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(0), "{result:?}");
        assert_eq!(at(&result, "updated"), &Py::from(1), "{result:?}");
        assert_eq!(
            stored_status(&conn),
            [("t-r".to_owned(), json!("completed"), 0)],
            "excluded={excluded}"
        );
        // Settled once: the next sync changes nothing.
        let again = sync(&conn, &fake.url).unwrap();
        assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
        assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 1);
    }
}

/// A movement stored unsettled that a custody review anchors keeps its
/// stored evidence (and so its repair hold); the sync names it.
#[test]
fn coinbase_resync_keeps_a_reviewed_unsettled_movement() {
    let (pending, completed) = pending_then_completed();
    let conn = book("bitcoin");
    store_legacy(
        &conn,
        "t-r",
        "coinbase:r-1",
        &pending,
        10_000_000_000,
        false,
    );
    conn.execute_batch(
        "INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at)
           VALUES('c1','l1','ws','p',1,'manual_bridge','draft','2026-11-30T00:00:00Z');
         INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,created_at)
           VALUES('leg1','c1','ws','p',0,'destination','bitcoin','BTC','bitcoin','msat',10000000000,'t-r','t-r','2026-11-30T00:00:00Z');
         UPDATE custody_components SET state='active' WHERE id='c1';",
    )
    .unwrap();
    let fake = btc_history(vec![completed]);
    let result = sync(&conn, &fake.url).unwrap();
    assert_eq!(dump(at(&result, "coinbase_repair_kept")), r#"["t-r"]"#);
    assert_eq!(
        stored_status(&conn),
        [("t-r".to_owned(), json!("pending"), 0)]
    );
}

/// When a Coinbase sync redirects to another wallet (holding more rows), a
/// legacy movement still stored under its chain hash in the requested wallet
/// is recognized by its stored Coinbase movement id (`raw_json.id`) and
/// enriched in place rather than booked a second time.
#[test]
fn coinbase_redirect_preserves_legacy_hash_movement_identity() {
    let hash = "ab".repeat(32);
    let conn = book("bitcoin");
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
         VALUES('cb2','ws','p','Coinbase 2','coinbase','{}','2025-04-01');",
    )
    .unwrap();
    let legacy_receive = with(
        with(
            tx(
                "r-legacy",
                "send",
                "2025-03-02T10:00:00Z",
                "0.1",
                "BTC",
                None,
            ),
            "network",
            json!({"status": "confirmed", "name": "bitcoin", "hash": hash.to_uppercase()}),
        ),
        "from",
        json!({"resource": "bitcoin_network"}),
    );
    // Requested wallet `cb` holds the legacy deposit stored under its chain hash.
    store_legacy(
        &conn,
        "t-legacy",
        &hash,
        &legacy_receive,
        10_000_000_000,
        false,
    );
    // Other wallet `cb2` holds two provider-ID rows of the same Coinbase account.
    let buy1 = tx(
        "b-1",
        "buy",
        "2025-03-03T10:00:00Z",
        "0.02",
        "BTC",
        Some("1000.00"),
    );
    let buy2 = tx(
        "b-2",
        "buy",
        "2025-03-04T10:00:00Z",
        "0.03",
        "BTC",
        Some("1500.00"),
    );
    let fake_seed = btc_history(vec![buy1.clone(), buy2.clone()]);
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    execute(
        &conn,
        "p",
        "Coinbase 2",
        &backend("coinbase", &fake_seed.url),
        "coinbase",
        &gate,
        "test",
        consent,
        None,
    )
    .unwrap();
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 3);

    // Syncing `cb` with all 3 rows redirects to `cb2` (2 > 1) and must match
    // `cb`'s legacy hash-ID deposit in place without inserting a duplicate.
    let fake_all = btc_history(vec![legacy_receive, buy1, buy2]);
    let result = sync(&conn, &fake_all.url).unwrap();
    assert_eq!(
        at(at(&result, "merged_into"), "wallet"),
        &Py::from("Coinbase 2")
    );
    assert_eq!(at(&result, "imported"), &Py::from(0), "{result:?}");
    assert_eq!(
        at(&result, "already_in_other_wallets"),
        &Py::from(1),
        "{result:?}"
    );
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 3);
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM transactions WHERE wallet_id='cb'"
        ),
        1
    );
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM transactions WHERE wallet_id='cb2'"
        ),
        2
    );
}
