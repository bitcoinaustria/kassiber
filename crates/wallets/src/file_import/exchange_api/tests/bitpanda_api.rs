//! Bitpanda's public API over a loopback fake built from the documented
//! response shapes (docs/reference/bitpanda.md). Bitpanda is Rust only, so
//! these tests pin the mapping itself rather than a Python reference.
use super::*;
use serde_json::Value as J;
use std::sync::Mutex;

const BTC: &str = "b86c034b-efe3-11eb-b56f-0691764446a7";
const ETH: &str = "b86c0a4c-efe3-11eb-b56f-0691764446a7";
const GOLD: &str = "b86c0e8a-efe3-11eb-b56f-0691764446a7";
const BEST: &str = "b86c12c8-efe3-11eb-b56f-0691764446a7";
const EUR: &str = "b88b8466-efe3-11eb-b56f-0691764446a7";
const USD: &str = "b88b8aa4-efe3-11eb-b56f-0691764446a7";

fn btc(value: &str) -> J {
    json!({"value": value, "asset_id": BTC, "currency_id": null})
}
fn eur(value: &str) -> J {
    json!({"value": value, "asset_id": null, "currency_id": EUR})
}
fn asset(id: &str, value: &str) -> J {
    json!({"value": value, "asset_id": id, "currency_id": null})
}

/// One transaction as `/v1/operations` documents it.
fn tx(id: &str, amount: J, flow: &str, at: &str, wallet: &str) -> J {
    json!({
        "transaction_id": id,
        "status": "BOOKED_BALANCE_CHANGED",
        "asset_id": amount["asset_id"],
        "currency_id": amount["currency_id"],
        "wallet_id": wallet,
        "wallet_owner": "user",
        "asset_amount": amount,
        "fee_amount": null,
        "transaction_type": "",
        "flow": flow,
        "order_id": null,
        "credited_at": at,
        "asset_balance_after": null,
        "compensates": null,
        "compensates_info": null,
        "index_asset_id": null,
        "trade": null,
    })
}
fn with(mut value: J, key: &str, item: J) -> J {
    value[key] = item;
    value
}
fn after(value: J, balance: &str) -> J {
    with(value, "asset_balance_after", btc(balance))
}
fn traded(value: J, id: &str) -> J {
    with(
        value,
        "trade",
        json!({"trade_id": id, "fee": eur("1.49"), "fee_percentage": "0.0149", "rate": "40000", "rate_with_fee": "40149", "to_eur_rate": "1"}),
    )
}
fn op(id: &str, kind: &str, transactions: Vec<J>) -> J {
    json!({"operation_id": id, "operation_type": kind, "transactions": transactions})
}

/// Every event kind Kassiber maps, one of each, plus what it skips.
fn history() -> Vec<J> {
    vec![
        op(
            "op-buy",
            "BUY",
            vec![
                after(
                    traded(
                        tx(
                            "t-buy",
                            btc("0.01"),
                            "INCOMING",
                            "2024-01-02T10:00:00+01:00",
                            "w-btc",
                        ),
                        "trade-1",
                    ),
                    "0.01",
                ),
                tx(
                    "t-buy-eur",
                    eur("401.49"),
                    "OUTGOING",
                    "2024-01-02T10:00:00+01:00",
                    "w-eur",
                ),
            ],
        ),
        op(
            "op-deposit",
            "DEPOSIT",
            vec![after(
                tx(
                    "t-deposit",
                    btc("0.005"),
                    "INCOMING",
                    "2024-01-03T00:00:00Z",
                    "w-btc",
                ),
                "0.015",
            )],
        ),
        op(
            "op-internal",
            "TRANSFER",
            vec![
                after(
                    tx(
                        "t-out",
                        btc("0.005"),
                        "OUTGOING",
                        "2024-01-04T00:00:00Z",
                        "w-btc",
                    ),
                    "0.010",
                ),
                after(
                    tx(
                        "t-in",
                        btc("0.005"),
                        "INCOMING",
                        "2024-01-04T00:00:00Z",
                        "w-earn",
                    ),
                    "0.005",
                ),
            ],
        ),
        op(
            "op-withdrawal",
            "WITHDRAWAL",
            vec![with(
                after(
                    tx(
                        "t-withdrawal",
                        btc("0.004"),
                        "OUTGOING",
                        "2024-01-05T12:30:45.999Z",
                        "w-btc",
                    ),
                    "0.0059",
                ),
                "fee_amount",
                btc("0.0001"),
            )],
        ),
        op(
            "op-sell",
            "SELL",
            vec![
                after(
                    traded(
                        tx(
                            "t-sell",
                            btc("0.002"),
                            "OUTGOING",
                            "2024-01-06T00:00:00Z",
                            "w-btc",
                        ),
                        "trade-2",
                    ),
                    "0.0039",
                ),
                tx(
                    "t-sell-eur",
                    eur("84.00"),
                    "INCOMING",
                    "2024-01-06T00:00:00Z",
                    "w-eur",
                ),
            ],
        ),
        op(
            "op-reward",
            "REWARD",
            vec![after(
                tx(
                    "t-reward",
                    btc("0.00001"),
                    "INCOMING",
                    "2024-01-07T00:00:00Z",
                    "w-btc",
                ),
                "0.00391",
            )],
        ),
        op(
            "op-fiat",
            "DEPOSIT",
            vec![tx(
                "t-fiat",
                eur("500"),
                "INCOMING",
                "2024-01-01T00:00:00Z",
                "w-eur",
            )],
        ),
        op(
            "op-eth",
            "BUY",
            vec![
                traded(
                    tx(
                        "t-eth",
                        asset(ETH, "1"),
                        "INCOMING",
                        "2024-01-02T00:00:00Z",
                        "w-eth",
                    ),
                    "trade-3",
                ),
                tx(
                    "t-eth-eur",
                    eur("2000"),
                    "OUTGOING",
                    "2024-01-02T00:00:00Z",
                    "w-eur",
                ),
            ],
        ),
        op(
            "op-savings",
            "SAVINGS_PLAN",
            vec![
                after(
                    traded(
                        tx(
                            "t-savings",
                            btc("0.001"),
                            "INCOMING",
                            "2024-01-08T00:00:00Z",
                            "w-btc",
                        ),
                        "trade-4",
                    ),
                    "0.00491",
                ),
                tx(
                    "t-savings-eur",
                    eur("25"),
                    "OUTGOING",
                    "2024-01-08T00:00:00Z",
                    "w-eur",
                ),
            ],
        ),
        op(
            "op-gold",
            "BUY",
            vec![
                traded(
                    tx(
                        "t-gold",
                        asset(GOLD, "0.5"),
                        "INCOMING",
                        "2024-01-09T00:00:00Z",
                        "w-gold",
                    ),
                    "trade-5",
                ),
                tx(
                    "t-gold-eur",
                    eur("30"),
                    "OUTGOING",
                    "2024-01-09T00:00:00Z",
                    "w-eur",
                ),
            ],
        ),
    ]
}

/// The scripted server: documented shapes, two operations per page.
#[derive(Clone)]
struct Script {
    key: (u16, String),
    assets: J,
    operations: Vec<J>,
    page: usize,
    /// Replies served instead of the scripted one, by request ordinal.
    faults: Vec<(usize, u16, String)>,
}
impl Script {
    fn new() -> Self {
        Self {
            key: (200, r#"{"data":{"scopes":["transaction","trading"],"label":"private-label","allowed_ips":["192.0.2.1"],"short_token":"not-for-storage"}}"#.into()),
            assets: json!([
                {"id": "f0f13b6a-0000-4000-8000-000000000001", "name": "Grayscale Bitcoin Mini Trust", "symbol": "BTC", "type": "equity_security", "group": "ETF"},
                {"id": BTC.to_uppercase(), "name": "Bitcoin", "symbol": "BTC", "type": "CRYPTO", "group": "CRYPTOCOIN"},
                {"id": ETH, "name": "Ethereum", "symbol": "ETH", "type": "crypto", "group": "cryptocoin"},
                {"id": BEST, "name": "Bitpanda Ecosystem Token", "symbol": "BEST", "type": "crypto", "group": "cryptocoin"},
                {"id": GOLD, "name": "Gold", "symbol": "XAU", "type": "metal", "group": "metal"},
            ]),
            operations: history(),
            page: 2,
            faults: vec![],
        }
    }
    fn reply(&self, ordinal: usize, target: &str) -> (u16, String) {
        if let Some((_, status, body)) = self.faults.iter().find(|(at, _, _)| *at == ordinal) {
            return (*status, body.clone());
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let param = |name: &str| {
            query
                .split('&')
                .find_map(|p| p.strip_prefix(&format!("{name}=")))
                .map(str::to_owned)
        };
        match path {
            "/v1/api-keys/current" => self.key.clone(),
            "/v1/assets" => {
                let requested = param("id");
                let mut assets = self.assets.clone();
                if let Some(rows) = assets.as_array_mut() {
                    rows.retain(|row| match &requested {
                        None => row["available"] != false,
                        Some(ids) => ids.split("%2C").any(|id| row["id"] == id),
                    });
                }
                (200, json!({"data": assets, "self_cursor": "", "next_cursor": "", "has_next_page": false}).to_string())
            }
            "/v1/currencies" => (
                200,
                json!({"data": [{"id": EUR, "symbol": "EUR", "name": "Euro"}, {"id": USD, "symbol": "USD", "name": "US Dollar"}]})
                    .to_string(),
            ),
            "/v1/operations" => {
                // The cursor is the next offset, base64-like so it needs escaping.
                let start: usize = param("cursor")
                    .map(|c| {
                        c.trim_start_matches("c%2B")
                            .trim_end_matches("%3D%3D")
                            .parse()
                            .unwrap()
                    })
                    .unwrap_or(0);
                let end = (start + self.page).min(self.operations.len());
                let more = end < self.operations.len();
                (
                    200,
                    json!({
                        "data": self.operations[start..end],
                        "self_cursor": format!("c+{start}=="),
                        "next_cursor": if more { json!(format!("c+{end}==")) } else { json!(null) },
                        "has_next_page": more,
                    })
                    .to_string(),
                )
            }
            _ => (404, r#"{"error":{"code":"not_found"}}"#.into()),
        }
    }
}

struct Served {
    fake: loopback::Fake,
}
impl Served {
    fn targets(&self) -> Vec<String> {
        self.fake
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.target.clone())
            .collect()
    }
}
fn serve_script(script: Script) -> Served {
    let script = Mutex::new(script);
    Served {
        fake: serve("bitpanda", move |ordinal, _, target| {
            script.lock().unwrap().reply(ordinal, target)
        }),
    }
}
fn sync(script: Script) -> (Served, loopback::Run) {
    let served = serve_script(script);
    let run = run(
        &backend("bitpanda", &served.fake.url),
        "bitpanda",
        "",
        true,
        online(),
    );
    (served, run)
}
fn refusal(script: Script) -> AppError {
    let (_, run) = sync(script);
    run.result.unwrap_err()
}

type Row = (
    String,
    String,
    i64,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);
fn rows(conn: &Connection) -> Vec<Row> {
    let mut statement = conn
        .prepare(
            "SELECT external_id, kind, amount, fee, fiat_value_exact, fiat_currency, pricing_method, occurred_at
             FROM transactions ORDER BY occurred_at",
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
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn bitpanda_reads_only_and_maps_every_btc_event() {
    let (served, run) = sync(Script::new());
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(6), "{result:?}");
    assert_eq!(at(&result, "fetched"), &Py::from(6));
    assert_eq!(at(&result, "source"), &s("bitpanda:api:fixture"));
    assert_eq!(at(&result, "input_format"), &s("bitpanda_api"));
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "skipped"), &Default::default()).unwrap(),
        r#"{"fiat_only_operations": 1, "non_btc_operations": 2, "internal_btc_moves": 1}"#
    );
    // The bitcoin scope names what it left out, and how to keep the crypto.
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "assets"), &Default::default()).unwrap(),
        r#"{"scope": "bitcoin", "skipped": {"ETH": 1}, "excluded": {"XAU": 1}, "next_step": "kassiber wallets update --wallet 'Bitpanda' --config '{\"asset_scope\": \"crypto\"}', then sync or import again to keep ETH"}"#
    );
    assert_eq!(at(&result, "swap_pairs"), &Py::from(0));
    // Bitpanda's balance (w-btc 0.00491 + w-earn 0.005) equals the book's.
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "provider_balance"), &Default::default()).unwrap(),
        r#"{"status": "matches", "asset": "BTC", "provider_msat": 991000000, "book_msat": 991000000, "difference_msat": 0}"#
    );
    // Only reads, each carrying the key, in this order; cursors escaped.
    assert!(served.fake.seen.lock().unwrap().iter().all(|r| r.signed));
    assert_eq!(
        served.targets(),
        [
            "/v1/api-keys/current",
            "/v1/assets?page_size=100",
            "/v1/currencies",
            "/v1/operations?page_size=100",
            "/v1/operations?page_size=100&cursor=c%2B2%3D%3D",
            "/v1/operations?page_size=100&cursor=c%2B4%3D%3D",
            "/v1/operations?page_size=100&cursor=c%2B6%3D%3D",
            "/v1/operations?page_size=100&cursor=c%2B8%3D%3D",
        ]
    );
    let some = |v: &str| Some(v.to_owned());
    let row = |id: &str, kind: &str, amount, fee, value: Option<String>, at: &str| -> Row {
        let priced = value.is_some();
        (
            format!("bitpanda:{id}"),
            kind.into(),
            amount,
            fee,
            value,
            // An unpriced row still carries the book's currency.
            Some("EUR".to_owned()),
            priced.then(|| "bitpanda_api".to_owned()),
            at.into(),
        )
    };
    assert_eq!(
        rows(&run.conn),
        vec![
            // 10:00 at +01:00 is 09:00 UTC; the cash leg is the exact cost.
            row(
                "t-buy",
                "buy",
                1_000_000_000,
                0,
                some("401.49"),
                "2024-01-02T09:00:00Z"
            ),
            row(
                "t-deposit",
                "deposit",
                500_000_000,
                0,
                None,
                "2024-01-03T00:00:00Z"
            ),
            // Balance 0.010 -> 0.0059: the 0.004 left besides the 0.0001 fee.
            row(
                "t-withdrawal",
                "withdrawal",
                400_000_000,
                10_000_000,
                None,
                "2024-01-05T12:30:45Z"
            ),
            row(
                "t-sell",
                "sell",
                200_000_000,
                0,
                some("84.00"),
                "2024-01-06T00:00:00Z"
            ),
            row(
                "t-reward",
                "income",
                1_000_000,
                0,
                None,
                "2024-01-07T00:00:00Z"
            ),
            row(
                "t-savings",
                "buy",
                100_000_000,
                0,
                some("25"),
                "2024-01-08T00:00:00Z"
            ),
        ]
    );
    let (kind, config): (String, String) = run
        .conn
        .query_row(
            "SELECT kind, config_json FROM wallets WHERE label='Bitpanda'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (kind.as_str(), config.as_str()),
        ("bitpanda", r#"{"backend": "fixture"}"#)
    );
    // The stored evidence keeps the operation, the BTC leg and the cash leg.
    let raw: String = run
        .conn
        .query_row(
            "SELECT raw_json FROM transactions WHERE external_id='bitpanda:t-buy'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(raw.contains(r#""cash_transaction": {"#), "{raw}");
    assert!(raw.contains(r#""operation_id": "op-buy""#), "{raw}");
    assert!(!raw.contains(loopback::KEY));
    let reference: String = run
        .conn
        .query_row(
            "SELECT pricing_external_ref FROM transactions WHERE external_id='bitpanda:t-sell'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reference, "trade-2");
}

/// The scripted history with one leg's transaction rewritten.
fn edited(id: &str, edit: impl Fn(&mut J)) -> Script {
    let mut script = Script::new();
    let leg = script
        .operations
        .iter_mut()
        .flat_map(|op| op["transactions"].as_array_mut().unwrap())
        .find(|tx| tx["transaction_id"] == id)
        .unwrap();
    edit(leg);
    script
}
fn provider_balance(script: Script) -> String {
    let (_, run) = sync(script);
    let result = run.result.unwrap();
    let card =
        kassiber_pyjson::dumps(at(&result, "provider_balance"), &Default::default()).unwrap();
    // Only a known balance becomes a checkpoint; an unknown one stores none.
    let stored = count(
        &run.conn,
        "SELECT count(*) FROM balance_checkpoints WHERE origin='api'",
    );
    let known = at(at(&result, "provider_balance"), "status") != &s("unavailable");
    assert_eq!(stored, i64::from(known), "{card}");
    card
}

#[test]
fn bitpanda_reports_a_balance_mismatch_without_changing_the_book() {
    // Bitpanda says w-btc holds 0.001 BTC more than the rows add up to.
    let script = edited("t-savings", |tx| tx["asset_balance_after"] = btc("0.00591"));
    let (_, run) = sync(script);
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(6));
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "provider_balance"), &Default::default()).unwrap(),
        r#"{"status": "mismatch", "asset": "BTC", "provider_msat": 1091000000, "book_msat": 991000000, "difference_msat": -100000000}"#
    );
}

#[test]
fn bitpanda_balance_is_unavailable_rather_than_guessed() {
    let unavailable = |reason: &str| {
        format!(r#"{{"status": "unavailable", "asset": "BTC", "reason": "{reason}"}}"#)
    };
    let no_balance = "a BTC wallet's latest transaction has no whole-msat BTC balance";
    // The latest w-btc leg carries no balance; an earlier one does not stand in.
    assert_eq!(
        provider_balance(edited("t-savings", |tx| tx["asset_balance_after"] = J::Null)),
        unavailable(no_balance)
    );
    // Finer than a msat, or in another asset.
    assert_eq!(
        provider_balance(edited("t-savings", |tx| tx["asset_balance_after"] =
            btc("0.004910000001"))),
        unavailable(no_balance)
    );
    assert_eq!(
        provider_balance(edited("t-savings", |tx| tx["asset_balance_after"] = eur("0.00491"))),
        unavailable(no_balance)
    );
    // A leg without a wallet cannot be placed.
    assert_eq!(
        provider_balance(edited("t-reward", |tx| tx["wallet_id"] = J::Null)),
        unavailable("a BTC transaction names no Bitpanda wallet")
    );
    // Two legs at w-earn's latest time that disagree: neither is the balance.
    let mut script = Script::new();
    script.operations.push(op(
        "op-earn",
        "DEPOSIT",
        vec![after(
            tx(
                "t-earn",
                btc("0.001"),
                "INCOMING",
                "2024-01-04T00:00:00Z",
                "w-earn",
            ),
            "0.006",
        )],
    ));
    assert_eq!(
        provider_balance(script),
        unavailable("a BTC wallet's latest transactions show different balances")
    );
}

#[test]
fn bitpanda_resync_is_idempotent() {
    let served = serve_script(Script::new());
    let backend = backend("bitpanda", &served.fake.url);
    let conn = crate::file_import::tests::fixture();
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR';
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');")
        .unwrap();
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    for expected in [6, 0] {
        let result = execute(
            &conn,
            "p",
            "",
            &backend,
            "bitpanda",
            &gate,
            "test",
            &mut |route| Some(Consent::explicit_trigger(route.request())),
            None,
        )
        .unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(expected), "{result:?}");
    }
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 6);
    assert_eq!(
        count(&conn, "SELECT count(*) FROM wallets WHERE kind='bitpanda'"),
        1
    );
}

#[test]
fn bitpanda_withdrawal_amount_may_include_its_fee() {
    let mut script = Script::new();
    // Balance 0.010 -> 0.006: the 0.004 included the 0.0001 fee.
    script.operations[3]["transactions"][0]["asset_balance_after"] = btc("0.006");
    let (_, run) = sync(script);
    run.result.unwrap();
    let (amount, fee): (i64, i64) = run
        .conn
        .query_row(
            "SELECT amount, fee FROM transactions WHERE external_id='bitpanda:t-withdrawal'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((amount, fee), (390_000_000, 10_000_000));
}

#[test]
fn bitpanda_refuses_keys_that_can_trade() {
    for scope in ["trading-write", "earn-write", "card-write", "unknown", ""] {
        let mut script = Script::new();
        script.key = (
            200,
            json!({"data":{"scopes":["trading","transaction",scope]}}).to_string(),
        );
        let (served, run) = sync(script);
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "auth_error", "{scope}");
        assert_eq!(
            at(error.details.as_ref().unwrap(), "reason"),
            &s("bitpanda_write_scope")
        );
        assert_eq!(served.targets(), ["/v1/api-keys/current"]);
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
    for (status, body, code) in [
        (200, r#"{"data":{"scopes":["trading"]}}"#, "auth_error"),
        (200, r#"{"data":{"scopes":["transaction"]}}"#, "auth_error"),
        (200, r#"{"data":{}}"#, "protocol_error"),
        (401, "{}", "auth_error"),
        (403, "{}", "auth_error"),
        (404, "{}", "protocol_error"),
    ] {
        let mut script = Script::new();
        script.key = (status, body.into());
        let (served, run) = sync(script);
        assert_eq!(run.result.unwrap_err().code, code);
        assert_eq!(served.targets(), ["/v1/api-keys/current"]);
    }
    let mut script = Script::new();
    script.key = (500, "oops".into());
    let (served, run) = sync(script);
    let error = run.result.unwrap_err();
    assert_eq!(error.code, "upstream_error");
    assert!(error.retryable);
    assert_eq!(served.targets(), ["/v1/api-keys/current"; 3]);
}

#[test]
fn bitpanda_counts_only_booked_transactions_in_history_and_balance() {
    let mut script = Script::new();
    let deposit = |id: &str| {
        after(
            tx(
                id,
                btc("0.001"),
                "INCOMING",
                "2024-01-01T00:00:00Z",
                "w-btc",
            ),
            "0.001",
        )
    };
    let mut legs = vec![deposit("real")];
    for status in [
        "BOOKED_BALANCE_UNCHANGED",
        "CANCELLED",
        "REJECTED",
        "REFUNDED",
        "OTHER",
    ] {
        legs.push(with(after(deposit(status), "-1"), "status", json!(status)));
    }
    script.operations = vec![
        op("op-1", "DEPOSIT", legs),
        op("op-2", "WITHDRAWAL", vec![json!({"status":"CANCELLED"})]),
    ];
    let run = sync(script).1;
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(1));
    assert_eq!(at(at(&result, "provider_balance"), "status"), &s("matches"));
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM transactions WHERE external_id='bitpanda:real'"
        ),
        1
    );
    for status in [J::Null, json!("pending"), json!(1)] {
        let mut script = Script::new();
        script.operations[1]["transactions"][0]["status"] = status;
        let run = sync(script).1;
        assert!(run.result.unwrap_err().message.contains("booking status"));
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn bitpanda_refuses_one_transaction_that_is_both_booked_and_cancelled() {
    let deposit = tx(
        "same",
        btc("0.001"),
        "INCOMING",
        "2024-01-01T00:00:00Z",
        "w-btc",
    );
    let voided = with(deposit.clone(), "status", json!("CANCELLED"));
    for operations in [
        vec![op("one", "DEPOSIT", vec![deposit.clone(), voided.clone()])],
        vec![
            op("one", "DEPOSIT", vec![voided]),
            op("two", "DEPOSIT", vec![deposit]),
        ],
    ] {
        let mut script = Script::new();
        script.operations = operations;
        let run = sync(script).1;
        assert_eq!(run.result.unwrap_err().code, "protocol_error");
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn bitpanda_resync_stops_if_an_old_booking_did_not_change_the_balance() {
    let mut script = Script::new();
    let deposit = |id| {
        tx(
            id,
            btc("0.001"),
            "INCOMING",
            "2024-01-01T00:00:00Z",
            "w-btc",
        )
    };
    script.operations = vec![op("first", "DEPOSIT", vec![deposit("old")])];
    let (_, run) = sync(script.clone());
    run.result.unwrap();
    let conn = run.conn;
    script.operations[0]["transactions"][0]["status"] = json!("BOOKED_BALANCE_UNCHANGED");
    script
        .operations
        .push(op("second", "DEPOSIT", vec![deposit("new")]));
    let server = serve_script(script);
    let again = || {
        loopback::sync(
            &conn,
            &backend("bitpanda", &server.fake.url),
            "bitpanda",
            "",
            true,
            online(),
        )
    };
    let error = again().unwrap_err();
    assert_eq!(error.code, "validation");
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 1);
    conn.execute(
        "UPDATE transactions SET excluded=1 WHERE external_id='bitpanda:old'",
        [],
    )
    .unwrap();
    assert_eq!(at(&again().unwrap(), "imported"), &Py::from(1));
}

#[test]
fn bitpanda_never_treats_throttling_as_proof_of_read_only_access() {
    let limited = r#"{"error":{"code":"rate_limit_exceeded"}}"#;
    let mut script = Script::new();
    script.faults = vec![(0, 403, limited.into()), (5, 200, limited.into())];
    let (served, run) = sync(script);
    run.result.unwrap();
    let requests = served.targets();
    assert_eq!(&requests[..2], &["/v1/api-keys/current"; 2]);
    assert!(requests[5].contains("cursor="));
    assert_eq!(requests[5], requests[6]);
    let mut writable = Script::new();
    writable.key = (
        200,
        r#"{"data":{"scopes":["trading","transaction","card-write"]}}"#.into(),
    );
    writable.faults = vec![(0, 401, limited.into())];
    let (served, run) = sync(writable);
    assert_eq!(run.result.unwrap_err().code, "auth_error");
    assert_eq!(served.targets(), ["/v1/api-keys/current"; 2]);
}

#[test]
fn bitpanda_malformed_pages_fail_closed() {
    let page = |body: &str| {
        let mut script = Script::new();
        script.faults = vec![(3, 200, body.to_owned())];
        refusal(script)
    };
    for (body, message) in [
        ("not json", "Bitpanda response was not JSON"),
        ("[]", "Bitpanda response was not a JSON object"),
        (
            r#"{"data":{}}"#,
            "Bitpanda response data was not a JSON array",
        ),
        (
            r#"{"data":[]}"#,
            "Bitpanda page did not say whether another follows",
        ),
        (
            r#"{"data":[],"has_next_page":"no"}"#,
            "Bitpanda page did not say whether another follows",
        ),
        (
            r#"{"data":[],"has_next_page":true}"#,
            "Bitpanda page announced another page without a cursor",
        ),
        (
            r#"{"data":[],"has_next_page":true,"next_cursor":""}"#,
            "Bitpanda page announced another page without a cursor",
        ),
        (
            r#"{"data":[],"has_next_page":true,"next_cursor":"c+2=="}"#,
            "Bitpanda returned an empty page with a continuation",
        ),
        (
            r#"{"data":[{"transactions":[]}],"has_next_page":false}"#,
            "Bitpanda operation without an id",
        ),
    ] {
        let error = page(body);
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("protocol_error", message),
            "{body}"
        );
    }
    let oversized = json!({"data":vec![json!({});101], "has_next_page":false});
    assert_eq!(page(&oversized.to_string()).code, "protocol_error");
    let mut empty = Script::new();
    empty.faults = vec![(4, 200, r#"{"data":[],"has_next_page":false}"#.into())];
    assert_eq!(refusal(empty).code, "protocol_error");
    // A cursor seen before would loop forever.
    let mut script = Script::new();
    script.faults = vec![(
        4,
        200,
        r#"{"data":[],"has_next_page":true,"next_cursor":"c+2=="}"#.into(),
    )];
    assert_eq!(refusal(script).message, "Bitpanda paging repeated a cursor");
    // An operation repeated across pages must be identical.
    let mut script = Script::new();
    let mut changed = script.operations[0].clone();
    changed["operation_type"] = json!("SELL");
    script.operations.push(changed);
    assert!(refusal(script)
        .message
        .contains("twice with different contents"));
    let mut script = Script::new();
    let same = script.operations[0].clone();
    script.operations.push(same);
    assert!(sync(script).1.result.is_ok());
}

#[test]
fn bitpanda_needs_one_btc_crypto_asset() {
    for assets in [
        json!([]),
        json!([{"id": BTC, "symbol": "BTC", "type": "CRYPTO"}, {"id": ETH, "symbol": "BTC", "group": "cryptocoin"}]),
        json!([{"symbol": "BTC", "type": "CRYPTO"}]),
        json!([{"id": BTC, "symbol": "BTC", "type": "equity_security", "group": "ETF"}]),
        json!([{"id": BTC, "symbol": "BTC", "group": "ETF", "available": false}]),
    ] {
        let mut script = Script::new();
        script.assets = assets.clone();
        let error = refusal(script);
        assert_eq!(
            error.message, "Bitpanda did not list exactly one BTC crypto asset",
            "{assets}"
        );
    }
    // A stock sharing the ticker narrows to the crypto asset.
    let mut script = Script::new();
    script.assets = json!([
        {"id": ETH, "symbol": "BTC", "type": "equity_security", "group": "ETF"},
        {"id": BTC, "symbol": "BTC", "type": "crypto"},
    ]);
    assert!(sync(script).1.result.is_ok());
    // A single match needs no type to decide.
    let mut script = Script::new();
    script.assets = json!([{"id": BTC, "symbol": " btc "}]);
    assert!(sync(script).1.result.is_ok());
}

/// Each ambiguous BTC event refuses the whole sync and imports nothing.
#[test]
fn bitpanda_refuses_ambiguous_btc_events() {
    type Change = fn(&mut Vec<J>);
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "unknown type",
            |o| o[1]["operation_type"] = json!("STAKE"),
            "has unsupported type 'STAKE'",
        ),
        (
            "missing type",
            |o| o[1]["operation_type"] = json!(null),
            "has unsupported type 'None'",
        ),
        (
            "flow against type",
            |o| o[1]["transactions"][0]["flow"] = json!("OUTGOING"),
            "flows the other way",
        ),
        (
            "unknown flow",
            |o| o[1]["transactions"][0]["flow"] = json!("SIDEWAYS"),
            "flow other than INCOMING or OUTGOING",
        ),
        (
            "contradicting transaction type",
            |o| o[1]["transactions"][0]["transaction_type"] = json!("withdrawal"),
            "but transaction type 'withdrawal'",
        ),
        (
            "reversal",
            |o| o[1]["transactions"][0]["compensates"] = json!("t-deposit-0"),
            "reverses an earlier transaction",
        ),
        (
            "swap",
            |o| {
                o[0]["transactions"][1] = tx(
                    "t-buy-eth",
                    asset(ETH, "0.2"),
                    "OUTGOING",
                    "2024-01-02T09:00:00Z",
                    "w-eth",
                )
            },
            "alongside another asset",
        ),
        (
            "index trade",
            |o| {
                let extra = tx(
                    "t-buy-eth",
                    asset(ETH, "0.2"),
                    "INCOMING",
                    "2024-01-02T09:00:00Z",
                    "w-eth",
                );
                o[0]["transactions"].as_array_mut().unwrap().push(extra);
            },
            "alongside another asset",
        ),
        (
            "BEST fee",
            |o| o[0]["transactions"][0]["fee_amount"] = asset(BEST, "1"),
            "charges a separate fee",
        ),
        (
            "trade fee on the cash leg",
            |o| o[0]["transactions"][1]["fee_amount"] = eur("1.49"),
            "charges a separate fee",
        ),
        (
            "trade fee in BTC",
            |o| o[0]["transactions"][0]["fee_amount"] = btc("0.00001"),
            "charges a separate fee",
        ),
        (
            "trade without cash",
            |o| {
                o[0]["transactions"].as_array_mut().unwrap().pop();
            },
            "is not one BTC leg against one cash leg",
        ),
        (
            "cash both ways",
            |o| o[0]["transactions"][1]["flow"] = json!("INCOMING"),
            "moves BTC and cash the same way",
        ),
        (
            "unknown currency",
            |o| {
                o[0]["transactions"][1]["asset_amount"]["currency_id"] =
                    json!("b88b0000-0000-0000-0000-000000000000")
            },
            "currency Kassiber does not price",
        ),
        (
            "zero cash",
            |o| o[0]["transactions"][1]["asset_amount"]["value"] = json!("0"),
            "has no cash value",
        ),
        (
            "trade typed as deposit",
            |o| o[0]["operation_type"] = json!("DEPOSIT"),
            "carries trade details",
        ),
        (
            "cash without trade",
            |o| o[0]["transactions"][0]["trade"] = json!(null),
            "moves BTC and cash without trade details",
        ),
        (
            "unbalanced internal move",
            |o| o[2]["transactions"][1]["asset_amount"]["value"] = json!("0.004"),
            "do not balance",
        ),
        (
            "deposit fee",
            |o| o[1]["transactions"][0]["fee_amount"] = btc("0.0001"),
            "charges a fee Kassiber cannot place",
        ),
        (
            "withdrawal fee in cash",
            |o| o[3]["transactions"][0]["fee_amount"] = eur("1"),
            "charges a fee Kassiber cannot place",
        ),
        (
            "withdrawal without balances",
            |o| o[3]["transactions"][0]["asset_balance_after"] = json!(null),
            "balances do not show",
        ),
        (
            "withdrawal balance off",
            |o| o[3]["transactions"][0]["asset_balance_after"] = btc("0.005"),
            "balances do not show",
        ),
        (
            "withdrawal at a tie",
            |o| {
                // Without the tie the 01-03 balance would place this fee.
                let leg = &mut o[3]["transactions"][0];
                leg["credited_at"] = json!("2024-01-04T00:00:00Z");
                leg["asset_balance_after"] = btc("0.0109");
            },
            "balances do not show",
        ),
        (
            "first withdrawal",
            |o| {
                o.drain(0..3);
            },
            "balances do not show",
        ),
        (
            "naive time",
            |o| o[1]["transactions"][0]["credited_at"] = json!("2024-01-03T00:00:00"),
            "credit time without a time zone",
        ),
        (
            "garbage time",
            |o| o[1]["transactions"][0]["credited_at"] = json!("yesterday"),
            "credit time without a time zone",
        ),
        (
            "negative amount",
            |o| o[1]["transactions"][0]["asset_amount"]["value"] = json!("-0.005"),
            "plain non-negative decimal",
        ),
        (
            "number amount",
            |o| o[1]["transactions"][0]["asset_amount"]["value"] = json!(0.005),
            "plain non-negative decimal",
        ),
        (
            "exponent amount",
            |o| o[1]["transactions"][0]["asset_amount"]["value"] = json!("5E-3"),
            "plain non-negative decimal",
        ),
        (
            "NaN amount",
            |o| o[1]["transactions"][0]["asset_amount"]["value"] = json!("NaN"),
            "plain non-negative decimal",
        ),
        (
            "sub-msat amount",
            |o| o[1]["transactions"][0]["asset_amount"]["value"] = json!("0.000000000001"),
            "finer than a millisatoshi",
        ),
        (
            "zero BTC",
            |o| o[1]["transactions"][0]["asset_amount"]["value"] = json!("0"),
            "zero or finer than a millisatoshi",
        ),
        (
            "disagreeing asset",
            |o| o[1]["transactions"][0]["asset_id"] = json!(ETH),
            "asset and amount disagree",
        ),
        (
            "BTC only as a fee",
            |o| o[6]["transactions"][0]["fee_amount"] = btc("0.0001"),
            "involves BTC only as a fee",
        ),
        (
            "no transaction id",
            |o| o[1]["transactions"][0]["transaction_id"] = json!(""),
            "a transaction without an id",
        ),
        (
            "no transaction list",
            |o| o[1]["transactions"] = json!({}),
            "has no transaction list",
        ),
    ];
    // The pages as the sync reads them, through the mapping alone.
    let read = |value: &J| kassiber_pytext::loads(&value.to_string()).unwrap();
    let pages = |rows: &[J]| rows.iter().map(read).collect::<Vec<_>>();
    for (name, change, message) in &cases {
        let mut script = Script::new();
        change(&mut script.operations);
        let listed = pages(script.assets.as_array().unwrap());
        let currencies = kassiber_pytext::loads(&script.reply(0, "/v1/currencies").1).unwrap();
        let mut mapper = Mapper::new(&bitpanda::EXCHANGE, assets::Scope::Bitcoin, "Bitpanda");
        let error = bitpanda::normalize_pages(
            &listed,
            &currencies,
            &pages(&script.operations),
            &mut mapper,
        )
        .unwrap_err();
        assert_eq!(error.code, "validation", "{name}: {error:?}");
        assert!(error.message.contains(message), "{name}: {}", error.message);
        assert!(error.message.starts_with("Bitpanda operation '"), "{name}");
    }
    // One end to end: the refusal fails the whole sync and stores nothing.
    let (name, change, message) = &cases[0];
    let mut script = Script::new();
    change(&mut script.operations);
    let (_, run) = sync(script);
    let error = run.result.unwrap_err();
    assert_eq!(error.code, "validation", "{name}: {error:?}");
    assert!(error.message.contains(message), "{name}: {}", error.message);
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn bitpanda_refusals_withhold_echoed_credentials() {
    let mut script = Script::new();
    script.operations[1]["operation_type"] = json!(format!("X {}", loopback::KEY));
    let error = refusal(script);
    assert!(
        error.message.contains("'X <redacted>'"),
        "{}",
        error.message
    );
    // Withheld before the quote is cut to 80 characters: a key crossing the
    // cut leaves no prefix the error's own scrub could no longer match.
    let pad = "x".repeat(76);
    let mut script = Script::new();
    script.operations[1]["operation_type"] = json!(format!("{pad}{}", loopback::KEY));
    let error = refusal(script);
    assert!(
        error.message.contains(&format!("'{pad}<red'")),
        "{}",
        error.message
    );
}

#[test]
fn bitpanda_query_values_are_escaped() {
    assert_eq!(
        bitpanda::escape("eyJsYXN0SWQiOiIxMjM0NTYifQ=="),
        "eyJsYXN0SWQiOiIxMjM0NTYifQ%3D%3D"
    );
    assert_eq!(bitpanda::escape("a+b/c d~-._"), "a%2Bb%2Fc%20d~-._");
}

/// A Bitpanda wallet that keeps other crypto assets.
fn crypto_wallet(conn: &Connection) {
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('bp','ws','p','Bitpanda','bitpanda',?,'2025-01-01')",
        [r#"{"asset_scope": "crypto", "backend": "fixture"}"#],
    )
    .unwrap();
}
fn sync_crypto(script: Script) -> (Served, loopback::Run) {
    let served = serve_script(script);
    let run = loopback::run_prepared(
        &backend("bitpanda", &served.fake.url),
        "bitpanda",
        "",
        true,
        online(),
        &crypto_wallet,
    );
    (served, run)
}
/// A BTC -> ETH swap with a BEST fee, after the scripted history.
fn swap_op() -> J {
    op(
        "op-swap",
        "SWAP",
        vec![
            with(
                after(
                    traded(
                        tx(
                            "t-swap-btc",
                            btc("0.001"),
                            "OUTGOING",
                            "2024-01-10T00:00:00Z",
                            "w-btc",
                        ),
                        "trade-6",
                    ),
                    "0.00391",
                ),
                "fee_amount",
                asset(BEST, "0.5"),
            ),
            tx(
                "t-swap-eth",
                asset(ETH, "0.05"),
                "INCOMING",
                "2024-01-10T00:00:00Z",
                "w-eth",
            ),
        ],
    )
}
fn amount_of(conn: &Connection, external_id: &str) -> (String, String, i64) {
    conn.query_row(
        "SELECT kind, asset, amount FROM transactions WHERE external_id=?",
        [external_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

#[test]
fn bitpanda_resolves_delisted_holdings_and_fees_only_by_their_missing_ids() {
    let mut script = Script::new();
    script.assets[2]["available"] = json!(false);
    script.assets[3]["available"] = json!(false);
    script.operations.push(swap_op());
    // A cancelled movement cannot trigger another asset lookup.
    script.operations.push(op(
        "skipped",
        "DEPOSIT",
        vec![json!({
            "status":"CANCELLED", "asset_id":"b86c8888-0000-0000-0000-000000000000"
        })],
    ));
    let (served, run) = sync_crypto(script);
    run.result.unwrap();
    assert_eq!(amount_of(&run.conn, "bitpanda:t-eth").1, "ETH");
    let paths = served.targets();
    let requested = paths
        .iter()
        .filter(|target| target.starts_with("/v1/assets?id="))
        .collect::<Vec<_>>();
    assert_eq!(
        requested,
        [&format!("/v1/assets?id={ETH}%2C{BEST}&page_size=100")]
    );
}

/// docs/plan/24-crypto-assets.md: in crypto scope other crypto assets are
/// imported (buys priced, swaps paired once, a BEST fee as its own row),
/// metals are still left out, and the BTC balance check is unchanged.
#[test]
fn bitpanda_crypto_scope_imports_other_crypto_assets() {
    let mut script = Script::new();
    script.operations.push(swap_op());
    let served = serve_script(script);
    let backend = backend("bitpanda", &served.fake.url);
    let run = loopback::run_prepared(&backend, "bitpanda", "", true, online(), &crypto_wallet);
    let result = run.result.unwrap();
    // 6 BTC rows, the ETH buy, two swap legs and the BEST fee.
    assert_eq!(at(&result, "imported"), &Py::from(10), "{result:?}");
    assert_eq!(at(&result, "swap_pairs"), &Py::from(1));
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "assets"), &Default::default()).unwrap(),
        r#"{"scope": "crypto", "skipped": {}, "excluded": {"XAU": 1}}"#
    );
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "provider_balance"), &Default::default()).unwrap(),
        r#"{"status": "matches", "asset": "BTC", "provider_msat": 891000000, "book_msat": 891000000, "difference_msat": 0}"#
    );
    let conn = &run.conn;
    assert_eq!(
        amount_of(conn, "bitpanda:t-eth"),
        ("buy".into(), "ETH".into(), 100_000_000_000)
    );
    let priced: (String, String, String) = conn
        .query_row(
            "SELECT fiat_value_exact, fiat_currency, pricing_method FROM transactions WHERE external_id='bitpanda:t-eth'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(priced, ("2000".into(), "EUR".into(), "bitpanda_api".into()));
    assert_eq!(
        amount_of(conn, "bitpanda:t-swap-btc"),
        ("swap".into(), "BTC".into(), 100_000_000)
    );
    assert_eq!(
        amount_of(conn, "bitpanda:t-swap-eth"),
        ("swap".into(), "ETH".into(), 5_000_000_000)
    );
    assert_eq!(
        amount_of(conn, "bitpanda:t-swap-btc:fee"),
        ("fee".into(), "BEST".into(), 0)
    );
    // A fee-only spend: the whole BEST quantity is the fee.
    assert_eq!(
        count(
            conn,
            "SELECT fee FROM transactions WHERE external_id='bitpanda:t-swap-btc:fee'"
        ),
        50_000_000_000
    );
    // The swap legs carry no invented price.
    assert_eq!(
        count(
            conn,
            "SELECT count(*) FROM transactions WHERE kind='swap' AND fiat_value_exact IS NULL"
        ),
        2
    );
    // A second sync imports nothing and keeps the one pair.
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    let again = execute(
        conn,
        "p",
        "",
        &backend,
        "bitpanda",
        &gate,
        "test",
        &mut |route| Some(Consent::explicit_trigger(route.request())),
        None,
    )
    .unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0), "{again:?}");
    assert_eq!(at(&again, "swap_pairs"), &Py::from(0));
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    let pairs = kassiber_transfers::paired_transaction_ids(conn, &scope).unwrap();
    assert_eq!(pairs.len(), 2, "{pairs:?}");
}

/// In crypto scope, what cannot be placed exactly still refuses the sync.
#[test]
fn bitpanda_crypto_scope_refuses_what_it_cannot_place() {
    type Change = fn(&mut Script);
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "unlisted asset",
            |s| {
                let leg = &mut s.operations[7]["transactions"][0];
                leg["asset_id"] = json!("b86c9999-0000-0000-0000-000000000000");
                leg["asset_amount"]["asset_id"] = json!("b86c9999-0000-0000-0000-000000000000");
            },
            "which Bitpanda does not list",
        ),
        (
            "finer than 11 decimals",
            |s| {
                s.operations[7]["transactions"][0]["asset_amount"]["value"] =
                    json!("1.000000000001")
            },
            "finer than 11 decimal places",
        ),
        (
            "40-digit third-asset fee",
            |s| {
                let mut swap = swap_op();
                swap["transactions"][0]["fee_amount"] =
                    asset(BEST, "1.0000000000000000000000000000000000000001");
                s.operations.push(swap);
            },
            // Rounded to 32 digits it would be stored as exactly 1 BEST.
            "Bitpanda transaction 'bitpanda:t-swap-btc:fee': BEST fee 1.0000000000000000000000000000000000000001 has more than 11 decimal places",
        ),
        (
            "shared ticker",
            |s| {
                s.assets.as_array_mut().unwrap().push(json!({"id": "b86c0000-1111-4000-8000-000000000000", "symbol": "ETH", "type": "crypto"}));
            },
            "a ticker several Bitpanda assets share",
        ),
        (
            "swap fee in a leg's asset",
            |s| {
                let mut swap = swap_op();
                swap["transactions"][0]["fee_amount"] = btc("0.00001");
                s.operations.push(swap);
            },
            "charges a separate fee",
        ),
        (
            "swap legs the same way",
            |s| {
                let mut swap = swap_op();
                swap["transactions"][1]["flow"] = json!("OUTGOING");
                s.operations.push(swap);
            },
            "the same way",
        ),
        (
            "crypto against a metal",
            |s| {
                let mut swap = swap_op();
                swap["transactions"][1] = tx(
                    "t-swap-xau",
                    asset(GOLD, "1"),
                    "INCOMING",
                    "2024-01-10T00:00:00Z",
                    "w-gold",
                );
                s.operations.push(swap);
            },
            "involves XAU alongside another asset",
        ),
    ];
    for (name, change, message) in cases {
        let mut script = Script::new();
        change(&mut script);
        let (_, run) = sync_crypto(script);
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "validation", "{name}: {error:?}");
        assert!(error.message.contains(message), "{name}: {}", error.message);
        assert_eq!(
            count(&run.conn, "SELECT count(*) FROM transactions"),
            0,
            "{name}"
        );
    }
}

/// In the default scope a swap into another crypto asset is refused, and the
/// hint says how to import it.
#[test]
fn bitpanda_bitcoin_scope_points_swaps_at_the_asset_scope() {
    let mut script = Script::new();
    script.operations.push(swap_op());
    let error = refusal(script);
    assert!(
        error
            .message
            .contains("involves ETH alongside another asset"),
        "{}",
        error.message
    );
    assert!(
        error.hint.as_deref().unwrap_or("").contains("asset_scope"),
        "{error:?}"
    );
}

/// An ETH buy after the BTC history that pays its fee in BTC.
fn eth_buy_with_btc_fee(fee: &str) -> J {
    op(
        "op-eth-btc-fee",
        "BUY",
        vec![
            with(
                traded(
                    tx(
                        "t-eth-2",
                        asset(ETH, "1"),
                        "INCOMING",
                        "2024-02-01T00:00:00Z",
                        "w-eth",
                    ),
                    "trade-9",
                ),
                "fee_amount",
                btc(fee),
            ),
            tx(
                "t-eth-2-eur",
                eur("2000"),
                "OUTGOING",
                "2024-02-01T00:00:00Z",
                "w-eur",
            ),
        ],
    )
}

/// A BTC fee on another asset's trade after the latest BTC transaction is
/// in no reported BTC balance: the balance is unavailable, not a mismatch.
#[test]
fn bitpanda_btc_fee_after_the_latest_btc_transaction_leaves_the_balance_unknown() {
    let mut script = Script::new();
    script.operations.push(eth_buy_with_btc_fee("0.01"));
    let (_, run) = sync_crypto(script);
    let result = run.result.unwrap();
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "provider_balance"), &Default::default()).unwrap(),
        r#"{"status": "unavailable", "asset": "BTC", "reason": "a BTC fee after a BTC wallet's latest transaction is in no reported balance"}"#
    );
}

/// A BTC fee must not bring the ETH trade into a Bitcoin-only wallet.
#[test]
fn bitpanda_bitcoin_scope_refuses_an_eth_trade_with_a_btc_fee() {
    let mut script = Script::new();
    script.operations.push(eth_buy_with_btc_fee("0.01"));
    let (_, run) = sync(script);
    let error = run.result.unwrap_err();
    assert_eq!(error.code, "validation");
    assert!(error
        .hint
        .as_deref()
        .is_some_and(|hint| hint.contains("asset_scope")));
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

/// A third-asset BTC fee finer than 1 msat refuses the sync instead of
/// being rounded.
#[test]
fn bitpanda_refuses_a_btc_fee_finer_than_one_msat() {
    let mut script = Script::new();
    script
        .operations
        .push(eth_buy_with_btc_fee("0.000000000005"));
    let (_, run) = sync_crypto(script);
    let error = run.result.unwrap_err();
    assert!(
        error.message.contains("finer than 1 msat"),
        "{}",
        error.message
    );
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}
