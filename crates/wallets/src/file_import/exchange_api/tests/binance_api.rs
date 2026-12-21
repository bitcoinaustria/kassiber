//! The Binance API sync over the signed loopback fake: Binance reads only
//! BTC through its API, in either asset scope (docs/reference/imports.md#binance-api-and-supplemental-csv).
//! The fake answers each history within the query's time window, as Binance
//! does, and records every read.
use super::*;
use serde_json::Value as J;

const DAY: u64 = 86_400_000;
/// Mid-2023, inside one window of every history.
const T: u64 = 1_700_000_000_000;

/// The histories one fake Binance holds, by endpoint.
#[derive(Clone, Default)]
struct Histories {
    fiat: Vec<J>,
    deposits: Vec<J>,
    withdrawals: Vec<J>,
    dividends: Vec<J>,
    converts: Vec<J>,
    /// Convert pages report `moreData` whenever a window holds more rows.
    convert_page: usize,
    /// The spot account's `balances`.
    balances: Vec<J>,
    /// Rows per fiat payment page and per dividend page, when Binance
    /// serves fewer than the query asks for (0: as many as asked).
    fiat_page: usize,
    dividend_page: usize,
    /// Leave `total` out of the fiat payment and dividend answers.
    no_total: bool,
}

/// Milliseconds since the epoch as Binance's `YYYY-MM-DD HH:MM:SS` UTC text.
fn utc_text(ms: u64) -> String {
    let seconds = (ms / 1000) as i64;
    let (year, month, day) = kassiber_pytext::zone::civil_from_days(seconds.div_euclid(86_400));
    let second = seconds.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}

fn param(target: &str, key: &str) -> Option<u64> {
    target
        .split(['?', '&'])
        .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
        .and_then(|v| v.parse().ok())
}

fn binance(histories: Histories) -> loopback::Fake {
    serve("binance", move |_, _, target| {
        let path = target.split('?').next().unwrap();
        let (start, end) = (
            param(target, "startTime").unwrap_or(0),
            param(target, "endTime").unwrap_or(u64::MAX),
        );
        let within = |rows: &[J], key: &str| -> Vec<J> {
            rows.iter()
                .filter(|row| row[key].as_u64().is_none_or(|t| (start..=end).contains(&t)))
                .cloned()
                .collect()
        };
        let paged = |rows: Vec<J>| -> Vec<J> {
            let offset = param(target, "offset").unwrap_or(0) as usize;
            let limit = param(target, "limit").unwrap_or(1000) as usize;
            rows.into_iter().skip(offset).take(limit).collect()
        };
        let body = match path {
            "/sapi/v1/account/apiRestrictions" => json!({"enableReading":true}),
            "/sapi/v1/fiat/payments" => {
                let rows = histories.fiat.len();
                let size = param(target, "rows").unwrap_or(100) as usize;
                let size = match histories.fiat_page {
                    0 => size,
                    page => size.min(page),
                };
                let page = param(target, "page").unwrap_or(1) as usize;
                let data: Vec<J> = histories
                    .fiat
                    .iter()
                    .skip((page - 1) * size)
                    .take(size)
                    .cloned()
                    .collect();
                match histories.no_total {
                    true => json!({"data": data}),
                    false => json!({"data": data, "total": rows}),
                }
            }
            "/sapi/v1/capital/deposit/hisrec" => {
                J::Array(paged(within(&histories.deposits, "insertTime")))
            }
            "/sapi/v1/capital/withdraw/history" => {
                // Binance answers `applyTime` as UTC text to the second; a
                // row given as text is answered in every window, as given.
                let rows = paged(within(&histories.withdrawals, "applyTime"));
                J::Array(
                    rows.into_iter()
                        .map(|mut row| {
                            if let Some(ms) = row["applyTime"].as_u64() {
                                row["applyTime"] = json!(utc_text(ms));
                            }
                            row
                        })
                        .collect(),
                )
            }
            "/sapi/v1/asset/assetDividend" => {
                // One page of at most `limit` rows, as Binance answers.
                let mut rows = within(&histories.dividends, "divTime");
                let total = rows.len();
                let size = param(target, "limit").unwrap_or(500) as usize;
                rows.truncate(match histories.dividend_page {
                    0 => size,
                    page => size.min(page),
                });
                match histories.no_total {
                    true => json!({"rows": rows}),
                    false => json!({"rows": rows, "total": total}),
                }
            }
            "/sapi/v1/convert/tradeFlow" => {
                let rows = within(&histories.converts, "createTime");
                let page = histories.convert_page.max(1000);
                let page = if histories.convert_page > 0 {
                    histories.convert_page
                } else {
                    page
                };
                let more = rows.len() > page;
                json!({"list": rows.into_iter().take(page).collect::<Vec<_>>(), "moreData": more})
            }
            "/api/v3/account" => json!({"balances": histories.balances}),
            _ => return (404, "{}".into()),
        };
        (200, body.to_string())
    })
}

/// The Binance wallet a sync finds by label, in `scope`.
fn wallet(scope: &'static str) -> impl Fn(&Connection) {
    move |conn: &Connection| {
        conn.execute(
            "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('bw','ws','p','Binance','binance',?,'2025-01-01')",
            [json!({"backend": "fixture", "asset_scope": scope}).to_string()],
        )
        .unwrap();
    }
}

fn sync(fake: &loopback::Fake, scope: &'static str, consent: bool) -> loopback::Run {
    loopback::run_prepared(
        &backend("binance", &fake.url),
        "binance",
        "",
        consent,
        online(),
        &wallet(scope),
    )
}

fn dumped(value: &Py) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap()
}

fn convert(order: &str, from: &str, from_amount: &str, to: &str, to_amount: &str, at: u64) -> J {
    json!({"quoteId": format!("q{order}"), "orderId": order, "orderStatus": "SUCCESS",
        "fromAsset": from, "fromAmount": from_amount, "toAsset": to, "toAmount": to_amount,
        "ratio": "1", "inverseRatio": "1", "createTime": at})
}

fn every_kind() -> Histories {
    Histories {
        fiat: vec![
            json!({"orderNo": "F1", "status": "Completed", "cryptoCurrency": "BTC", "fiatCurrency": "EUR",
                "obtainAmount": "0.01", "sourceAmount": "-400", "createTime": T}),
            json!({"orderNo": "F2", "status": "Completed", "cryptoCurrency": "ETH", "fiatCurrency": "EUR",
                "obtainAmount": "1", "sourceAmount": "-2000", "createTime": T}),
        ],
        deposits: vec![
            json!({"coin": "BTC", "status": 1, "amount": "0.02", "insertTime": T + DAY, "txId": "d1"}),
        ],
        withdrawals: vec![
            json!({"coin": "BTC", "status": 6, "amount": "0.005", "transactionFee": "0.0001", "applyTime": T + 2 * DAY, "id": "w1"}),
        ],
        dividends: vec![
            json!({"id": 7, "asset": "BTC", "amount": "0.0001", "divTime": T + 3 * DAY, "enInfo": "Simple Earn"}),
        ],
        converts: vec![
            convert("C1", "EUR", "100", "BTC", "0.0025", T + 4 * DAY),
            convert("C2", "ETH", "1", "USDT", "2000", T + 5 * DAY),
            json!({"orderId": "C3", "orderStatus": "PROCESS", "fromAsset": "BTC", "fromAmount": "1",
                "toAsset": "ETH", "toAmount": "20", "createTime": T + 6 * DAY}),
        ],
        convert_page: 0,
        balances: vec![json!({"asset": "BTC", "free": "0.0275", "locked": "0"})],
        ..Histories::default()
    }
}

/// Both scopes read the same BTC histories and Convert orders and book the
/// same rows; other coins are counted as unread, and every sync names the
/// spot trades the API never reads. Without consent nothing is requested.
#[test]
fn binance_reads_the_same_btc_histories_in_either_scope() {
    let fake = binance(every_kind());
    let refused = sync(&fake, "bitcoin", false);
    assert!(refused.result.is_err());
    assert!(fake.seen.lock().unwrap().is_empty());

    let mut stored = vec![];
    for scope in ["bitcoin", "crypto"] {
        let fake = binance(every_kind());
        let run = sync(&fake, scope, true);
        let result = run.result.unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(5), "{result:?}");
        let assets = dumped(at(&result, "assets"));
        assert!(
            assets.starts_with(&format!(
                r#"{{"scope": "{scope}", "skipped": {{}}, "excluded": {{}}, "unread": {{"ETH": 2, "USDT": 1}}"#
            )),
            "{assets}"
        );
        assert!(
            assets.contains("does not read Binance spot trades"),
            "{assets}"
        );
        assert_eq!(
            dumped(at(&result, "provider_balance")),
            r#"{"status": "matches", "asset": "BTC", "provider_msat": 2750000000, "book_msat": 2750000000, "difference_msat": 0}"#
        );
        let mut rows: Vec<(String, String, i64)> = run
            .conn
            .prepare("SELECT external_id, kind, amount FROM transactions ORDER BY external_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort();
        stored.push(rows);
    }
    assert_eq!(stored[0], stored[1]);
    let kinds: Vec<&str> = stored[0].iter().map(|r| r.1.as_str()).collect();
    assert_eq!(kinds, ["income", "buy", "buy", "deposit", "withdrawal"]);
}

/// A Convert between BTC and another coin cannot be booked from the API in
/// either scope; the sync is refused and names the CSV export.
#[test]
fn binance_btc_swap_convert_is_refused_in_either_scope() {
    for scope in ["bitcoin", "crypto"] {
        let fake = binance(Histories {
            converts: vec![convert("C9", "BTC", "0.01", "ETH", "0.2", T)],
            ..Default::default()
        });
        let run = sync(&fake, scope, true);
        let error = run.result.unwrap_err();
        assert_eq!(error.message, "Binance convert 'C9' swaps BTC for ETH");
        assert!(
            error
                .hint
                .as_deref()
                .unwrap()
                .contains("Transaction History CSV"),
            "{error:?}"
        );
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn binance_full_windows_are_paged_or_split_and_fail_closed_when_they_cannot_be() {
    // 1,001 deposits in one window: a second page at offset 1000.
    let deposits: Vec<J> = (0..1001)
        .map(|i| json!({"id": format!("d{i}"), "txId": format!("t{i}"), "coin": "BTC", "status": 1, "amount": "0.001", "insertTime": T + i}))
        .collect();
    // Converts a day apart, served one per page: each window is halved
    // until every part holds one.
    let converts: Vec<J> = (0..3)
        .map(|i| convert(&format!("C{i}"), "EUR", "10", "BTC", "0.0002", T + i * DAY))
        .collect();
    let fake = binance(Histories {
        deposits,
        converts,
        convert_page: 1,
        ..Default::default()
    });
    let run = sync(&fake, "bitcoin", true);
    assert_eq!(at(&run.result.unwrap(), "imported"), &Py::from(1004));
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen
        .iter()
        .any(|r| r.target.starts_with("/sapi/v1/capital/deposit/hisrec?")
            && r.target.contains("&offset=1000&")));
    let windows = seen
        .iter()
        .filter(|r| r.target.starts_with("/sapi/v1/convert/tradeFlow?"))
        .count();
    assert!(windows > 120, "{windows}");

    // Two converts in the same minute that never fit one page: refused.
    let fake = binance(Histories {
        converts: vec![
            convert("X1", "EUR", "10", "BTC", "0.0002", T),
            convert("X2", "EUR", "10", "BTC", "0.0002", T + 1),
        ],
        convert_page: 1,
        ..Default::default()
    });
    let run = sync(&fake, "bitcoin", true);
    let error = run.result.unwrap_err();
    assert_eq!(error.code, "protocol_error");
    assert!(
        error
            .message
            .contains("more than 1000 rows within one minute"),
        "{}",
        error.message
    );
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

/// The spot balance is whole msat by its own digits or the sync fails closed.
#[test]
fn binance_balance_must_be_exact() {
    for (free, message) in [
        (
            "0.000000000001",
            "Binance BTC balance is finer than a millisatoshi",
        ),
        ("1e-3", "Binance BTC balance is not a plain decimal"),
    ] {
        let fake = binance(Histories {
            balances: vec![json!({"asset": "BTC", "free": free, "locked": "0"})],
            ..Default::default()
        });
        let run = sync(&fake, "bitcoin", true);
        let error = run.result.unwrap_err();
        assert_eq!(error.message, message);
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

/// Binance's API sync reads only BTC, so its desktop check asks no asset
/// question and hands out no history token: a wallet in either scope syncs
/// the same BTC rows, past one dividend page of 500 rows.
#[test]
fn binance_preview_asks_nothing_and_both_scopes_sync_every_dividend() {
    let dividends = (0..600_u64)
        .map(|i| json!({"id": i, "tranId": 10_000 + i, "asset": "BTC", "amount": "0.00001", "divTime": T - i * DAY, "enInfo": "BTC Mining Pool"}))
        .collect();
    let fake = binance(Histories {
        dividends,
        ..Histories::default()
    });
    let gate = Gate::new(
        || kassiber_net::Offline::Online,
        kassiber_net::Ledger::default(),
    );
    let conn = crate::file_import::tests::fixture();
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let preview = desktop::preview(
        &conn,
        &backend("binance", &fake.url),
        &gate,
        "test",
        consent,
    )
    .unwrap();
    assert_eq!(at(&preview, "choice"), &Py::Bool(false), "{preview:?}");
    assert_eq!(at(&preview, "bitcoin_only"), &Py::Bool(true), "{preview:?}");
    assert!(
        !format!("{preview:?}").contains("preview_token"),
        "{preview:?}"
    );
    for scope in ["bitcoin", "crypto"] {
        let conn = crate::file_import::tests::fixture();
        wallet(scope)(&conn);
        let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
        let result = execute_with(
            &conn,
            "p",
            "",
            &backend("binance", &fake.url),
            "binance",
            &gate,
            "test",
            consent,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(600), "{scope}");
    }
}

/// Fiat payments are read page by page until Binance's `total`, and a
/// dividend window that holds more than its answer returned is split: a
/// short page never ends a read early.
#[test]
fn binance_reads_every_fiat_payment_and_dividend_past_a_short_page() {
    let fiat = (0..5_u64)
        .map(|i| json!({"orderNo": format!("F{i}"), "status": "Completed", "cryptoCurrency": "BTC", "fiatCurrency": "EUR",
            "obtainAmount": "0.001", "sourceAmount": "-40", "createTime": T + i}))
        .collect();
    let dividends = (0..30_u64)
        .map(|i| json!({"id": i, "asset": "BTC", "amount": "0.00001", "divTime": T - i * DAY, "enInfo": "Simple Earn"}))
        .collect();
    let fake = binance(Histories {
        fiat,
        dividends,
        fiat_page: 2,
        dividend_page: 10,
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    assert_eq!(at(&run.result.unwrap(), "imported"), &Py::from(35));
}

/// An answer without its paging total refuses: Kassiber cannot tell
/// whether it holds every row.
#[test]
fn binance_refuses_a_page_without_its_total() {
    for histories in [
        Histories {
            no_total: true,
            ..Histories::default()
        },
        Histories {
            no_total: true,
            dividends: vec![
                json!({"id": 1, "asset": "BTC", "amount": "0.00001", "divTime": T, "enInfo": "Simple Earn"}),
            ],
            ..Histories::default()
        },
    ] {
        let run = sync(&binance(histories), "bitcoin", true);
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "protocol_error", "{error:?}");
        assert!(error.message.contains("total"), "{}", error.message);
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

#[test]
fn binance_rechecks_permissions_before_sync() {
    for grant in [json!(true), json!("yes")] {
        let fake = serve("binance", move |_, _, _| {
            (
                200,
                json!({"enableReading":true,"enableWithdrawals":grant}).to_string(),
            )
        });
        let run = sync(&fake, "bitcoin", true);
        assert_eq!(run.result.unwrap_err().code, "auth_error");
        let requests = fake.seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0]
            .target
            .starts_with("/sapi/v1/account/apiRestrictions?"));
    }
}

#[test]
fn binance_refuses_repeated_or_malformed_history_pages() {
    const FIAT: &str = "/sapi/v1/fiat/payments";
    let order = &every_kind().fiat[0];
    for (path, body) in [
        (FIAT, json!({"total":2, "data":[order]})),
        (FIAT, json!({"total":1, "data":[order, order]})),
        (FIAT, json!({"total":3, "data":[{"orderNo":"F2"}]})),
        (FIAT, json!({"total":2, "data":[]})),
        (FIAT, json!({"total":2, "data":[null]})),
        ("/sapi/v1/capital/deposit/hisrec", json!([null])),
        ("/sapi/v1/capital/withdraw/history", json!([1])),
        (
            "/sapi/v1/asset/assetDividend",
            json!({"rows":[{}],"total":0}),
        ),
        ("/sapi/v1/asset/assetDividend", json!({"total":0})),
        ("/sapi/v1/convert/tradeFlow", json!({"moreData":false})),
    ] {
        binance::SPAN.set(Some((T - 1, T + 1)));
        let first = json!({"total":2, "data":[order]});
        let fake = serve("binance", move |_, _, target| {
            if target.split('?').next() != Some(path) {
                (200, binance_body(target, &[]))
            } else if path == FIAT && param(target, "page") == Some(1) {
                (200, first.to_string())
            } else {
                (200, body.to_string())
            }
        });
        let run = sync(&fake, "bitcoin", true);
        assert_eq!(run.result.unwrap_err().code, "protocol_error", "{path}");
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

/// Deposit and withdrawal statuses are Binance's own per direction: a
/// cancelled withdrawal (1) or a pending deposit (0) books nothing, and a
/// status Binance does not document refuses.
#[test]
fn binance_books_only_settled_deposits_and_withdrawals() {
    let fake = binance(Histories {
        deposits: vec![
            json!({"coin": "BTC", "status": 1, "amount": "0.02", "insertTime": T, "txId": "settled-in"}),
            json!({"coin": "BTC", "status": 0, "amount": "0.03", "insertTime": T + 1, "txId": "pending-in"}),
        ],
        withdrawals: vec![
            json!({"coin": "BTC", "status": 6, "amount": "0.005", "transactionFee": "0.0001", "applyTime": T + 2, "id": "w-done"}),
            json!({"coin": "BTC", "status": 1, "amount": "0.004", "transactionFee": "0.0001", "applyTime": T + 3, "id": "w-cancelled"}),
            json!({"coin": "BTC", "status": 7, "amount": "0.004", "applyTime": T + 4, "id": "w-pending-top-up"}),
        ],
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let ids: Vec<String> = run
        .conn
        .prepare("SELECT external_id FROM transactions ORDER BY external_id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ids, ["settled-in", "w-done"]);
    for (deposits, withdrawals) in [
        (
            vec![json!({"coin":"BTC", "amount":"0.02", "insertTime":T, "txId":"missing"})],
            vec![],
        ),
        (
            vec![],
            vec![json!({"coin":"BTC", "amount":"0.01", "applyTime":T, "id":"null","status":null})],
        ),
        (
            vec![],
            vec![json!({"coin":"BTC", "amount":"0.01", "applyTime":T, "id":"blank","status":" "})],
        ),
        (
            vec![
                json!({"coin": "BTC", "status": 9, "amount": "0.02", "insertTime": T, "txId": "odd"}),
            ],
            vec![],
        ),
        (
            vec![],
            vec![
                json!({"coin": "BTC", "status": 9, "amount": "0.02", "applyTime": T, "id": "odd"}),
            ],
        ),
        (
            vec![
                json!({"coin": "BTC", "status": "confirming", "amount": "0.02", "insertTime": T, "txId": "odd"}),
            ],
            vec![],
        ),
    ] {
        let run = sync(
            &binance(Histories {
                deposits,
                withdrawals,
                ..Histories::default()
            }),
            "bitcoin",
            true,
        );
        let error = run.result.unwrap_err();
        assert!(error.message.contains("status"), "{}", error.message);
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

/// A full-history sync of an empty account reads withdrawal history once per
/// 89-day window (about 39 reads at 18,000 UID weight each) and Convert
/// history once per 29-day window (3,000 each); either endpoint allows
/// 180,000 a minute. On the test's virtual clock no minute may exceed it,
/// or Binance answers HTTP 429 part way through a normal sync.
#[test]
fn binance_paces_withdrawal_and_convert_reads_inside_the_minute_budget() {
    super::super::binance::PACED.with(|paced| *paced.borrow_mut() = Default::default());
    let fake = binance(Histories::default());
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let reads = super::super::binance::PACED.with(|paced| paced.borrow().1.clone());
    for (path, weight) in [
        ("/sapi/v1/capital/withdraw/history", 18_000u64),
        ("/sapi/v1/convert/tradeFlow", 3_000),
    ] {
        let starts: Vec<Duration> = reads
            .iter()
            .filter(|(read, _)| read == path)
            .map(|(_, at)| *at)
            .collect();
        assert!(starts.len() > 30, "{path}: {}", starts.len());
        for (i, first) in starts.iter().enumerate() {
            let in_minute = starts[i..]
                .iter()
                .take_while(|at| **at < *first + Duration::from_secs(60))
                .count() as u64;
            assert!(
                in_minute * weight <= 180_000,
                "{path}: {in_minute} reads within a minute from {first:?}"
            );
        }
    }
}

/// Binance's withdraw history names `applyTime` as UTC text, which the sync
/// books to the second; text that is no such time refuses the sync.
#[test]
fn binance_reads_withdrawal_apply_time_as_utc_text() {
    let fake = binance(Histories {
        withdrawals: vec![
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": "0.005", "transactionFee": "0.0001", "applyTime": T + 2 * DAY + 999, "id": "w-1"}),
        ],
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let at: String = run
        .conn
        .query_row("SELECT occurred_at FROM transactions", [], |r| r.get(0))
        .unwrap();
    // T + 2 days is 2023-11-16 22:13:20 UTC; the milliseconds Binance drops.
    assert_eq!(at, "2023-11-16T22:13:20Z");
    for text in [
        "2023-02-29 10:00:00",
        "2023-11-16 24:00:00",
        "2023-11-16T22:13:20",
        "2023-11-16 22:13",
        "16.11.2023 22:13:20",
    ] {
        let run = sync(
            &binance(Histories {
                withdrawals: vec![
                    json!({"coin": "BTC", "status": 6, "amount": "0.005", "transactionFee": "0.0001", "applyTime": text, "id": "w-1"}),
                ],
                ..Histories::default()
            }),
            "bitcoin",
            true,
        );
        assert!(run.result.is_err(), "{text}");
    }
}

/// A Binance BTC transfer that moved on chain names its txid in the book's
/// network, so custody can link it to the owner's own wallet; a transfer
/// between Binance accounts never does, even beside a txid-shaped id.
#[test]
fn binance_on_chain_transfers_carry_their_txid_and_internal_ones_do_not() {
    let out = "ab".repeat(32);
    let back = "cd".repeat(32);
    let fake = binance(Histories {
        deposits: vec![
            json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.02", "insertTime": T,
                "txId": back, "transferType": 0}),
            json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.01", "insertTime": T + 1,
                "txId": "Off-chain transfer 4711", "transferType": 1}),
        ],
        withdrawals: vec![
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": "0.005", "transactionFee": "0.0001",
                "applyTime": T + 2, "id": "w-chain", "txId": out, "transferType": 0}),
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": "0.004", "transactionFee": "0",
                "applyTime": T + 3, "id": "w-internal", "txId": "ef".repeat(32), "transferType": 1}),
        ],
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let rows: Vec<(String, J)> = run
        .conn
        .prepare(
            "SELECT t.external_id, t.asset, t.raw_json, t.external_id_kind, w.kind, w.config_json
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id ORDER BY t.external_id",
        )
        .unwrap()
        .query_map([], |r| {
            let row = json!({"asset": r.get::<_, String>(1)?, "raw_json": r.get::<_, String>(2)?,
                "external_id": r.get::<_, String>(0)?, "external_id_kind": r.get::<_, Option<String>>(3)?,
                "wallet_kind": r.get::<_, String>(4)?, "config_json": r.get::<_, String>(5)?});
            Ok((r.get(0)?, row))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let keys: Vec<(String, Option<String>)> = rows
        .iter()
        .map(|(id, row)| {
            let key = kassiber_custody::evidence::event_key(row).ok();
            let chain = key
                .filter(|k| k.native_namespace == "chain" && k.network == "main")
                .map(|k| k.native_event_id);
            (id.clone(), chain)
        })
        .collect();
    assert_eq!(
        keys,
        [
            ("Off-chain transfer 4711".into(), None),
            (back.clone(), Some(back.clone())),
            // A movement Binance names by its own id keeps the txid apart.
            ("w-chain".into(), Some(out.clone())),
            ("w-internal".into(), None),
        ]
    );
}

/// Two Binance withdrawals paid out in one transaction are two movements:
/// each is stored under Binance's own id, and each names the txid. A book
/// an earlier build synced holds the first under the txid; a re-sync
/// recognises it by its id, keeps it, and stores only the second.
#[test]
fn binance_movements_sharing_a_txid_stay_apart_and_rows_stored_under_the_txid_are_kept() {
    let txid = "ab".repeat(32);
    let withdrawal = |id: &str, at: u64| {
        json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": "0.005",
            "transactionFee": "0.0001", "applyTime": at, "id": id, "txId": txid, "transferType": 0})
    };
    let fake = binance(Histories {
        withdrawals: vec![withdrawal("w-1", T), withdrawal("w-2", T)],
        ..Histories::default()
    });
    let stored = |conn: &Connection| -> Vec<(String, String)> {
        conn.prepare(
            "SELECT external_id, coalesce(json_extract(raw_json,'$.txid'),'') FROM transactions ORDER BY external_id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    };
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    assert_eq!(
        stored(&run.conn),
        [("w-1".into(), txid.clone()), ("w-2".into(), txid.clone())]
    );

    // An earlier build stored one movement under the txid, without the
    // second movement of its transaction.
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    run.conn
        .execute_batch(&format!(
            "DELETE FROM transactions WHERE external_id='w-2';
             UPDATE transactions SET external_id='{txid}', external_id_kind='txid',
               raw_json=json_remove(raw_json,'$.txid') WHERE external_id='w-1';"
        ))
        .unwrap();
    let legacy: String = run
        .conn
        .query_row("SELECT id FROM transactions", [], |r| r.get(0))
        .unwrap();
    let result = loopback::sync(
        &run.conn,
        &backend("binance", &fake.url),
        "binance",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(1), "{}", dumped(&result));
    assert_eq!(
        stored(&run.conn),
        [(txid.clone(), txid.clone()), ("w-2".into(), txid.clone())]
    );
    let kept: String = run
        .conn
        .query_row(
            "SELECT id FROM transactions WHERE external_id=?",
            [&txid],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, legacy);
    // Synced again, nothing changes.
    let again = loopback::sync(
        &run.conn,
        &backend("binance", &fake.url),
        "binance",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0), "{}", dumped(&again));
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 2);
}

/// A Lightning row and a row naming no rail never store their hash as a
/// txid, and a Lightning row never stores its invoice; an on-chain
/// withdrawal names the mainnet address it paid, and only a mainnet address.
#[test]
fn binance_off_chain_rows_name_no_txid_and_on_chain_withdrawals_their_address() {
    let hash = "ab".repeat(32);
    let unnamed = "cd".repeat(32);
    let invoice = "lnbc10u1pjsecretinvoicepaymentsecret";
    let mainnet = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    let testnet = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
    let fake = binance(Histories {
        deposits: vec![
            json!({"coin": "BTC", "network": "LIGHTNING", "status": 1, "amount": "0.001",
                "insertTime": T, "txId": hash, "address": invoice, "transferType": 0}),
            json!({"coin": "BTC", "status": 1, "amount": "0.002", "insertTime": T + 1,
                "txId": unnamed, "transferType": 0}),
        ],
        withdrawals: vec![
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": "0.003",
                "transactionFee": "0.0001", "applyTime": T + 2, "id": "w-main",
                "txId": "ef".repeat(32), "address": mainnet, "transferType": 0}),
            json!({"coin": "BTC", "network": "BTC", "status": 6, "amount": "0.004",
                "transactionFee": "0.0001", "applyTime": T + 3, "id": "w-test",
                "txId": "12".repeat(32), "address": testnet, "transferType": 0}),
        ],
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let stored: Vec<(String, Option<String>, String)> = run
        .conn
        .prepare("SELECT external_id, external_id_kind, raw_json FROM transactions ORDER BY amount")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let raw = |i: usize| serde_json::from_str::<J>(&stored[i].2).unwrap();
    // Lightning: its payment hash is no txid; the invoice is not kept.
    assert_eq!(stored[0].0, format!("binance:{hash}"));
    assert_eq!(stored[0].1, None);
    assert!(!stored[0].2.contains("lnbc"), "{}", stored[0].2);
    assert_eq!(raw(0)["normalized_network"], "lightning");
    assert!(raw(0).get("txid").is_none());
    // No rail named: imported under its txId as earlier builds stored it,
    // but nothing says it moved on chain: no `raw_json.txid`, and custody
    // gives it no chain identity (below).
    assert_eq!(stored[1].0, unnamed);
    assert!(raw(1).get("txid").is_none());
    // An on-chain withdrawal names its mainnet destination.
    assert_eq!(raw(2)["_kassiber_address"], mainnet);
    assert_eq!(raw(2)["txid"], "ef".repeat(32));
    assert!(raw(3).get("_kassiber_address").is_none());
    for (id, _, raw) in &stored[..2] {
        let row = json!({"asset": "BTC", "raw_json": raw, "external_id": id,
            "wallet_id": "w-binance", "wallet_kind": "binance"});
        let key = kassiber_custody::evidence::event_key(&row).unwrap();
        assert_ne!(key.native_namespace, "chain", "{id}");
    }
}

/// A movement an earlier build stored under its txid without Binance's
/// movement id is recognised by its amount when exactly one such row could
/// be it; two such rows refuse the sync rather than guess, and nothing is
/// stored twice.
#[test]
fn binance_rows_stored_without_an_id_are_kept_when_unique_and_refuse_when_not() {
    let txid = "ab".repeat(32);
    let fake = binance(Histories {
        deposits: vec![
            json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.005",
                "insertTime": T, "id": "d-1", "txId": txid, "transferType": 0}),
        ],
        ..Histories::default()
    });
    let legacy = |conn: &Connection, copies: usize| {
        let raw = json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.005",
            "insertTime": T, "txId": txid, "transferType": 0})
        .to_string();
        conn.execute_batch(&format!(
            "UPDATE transactions SET external_id='{txid}', external_id_kind='txid', raw_json='{raw}';"
        ))
        .unwrap();
        for copy in 1..copies {
            conn.execute_batch(&format!(
                "INSERT INTO transactions(id, workspace_id, profile_id, wallet_id, external_id, external_id_kind,
                   fingerprint, occurred_at, direction, asset, amount, fee, kind, raw_json, created_at)
                 SELECT 'copy-{copy}', workspace_id, profile_id, wallet_id, external_id, external_id_kind,
                   'fp-{copy}', occurred_at, direction, asset, amount, fee, kind, raw_json, created_at
                 FROM transactions LIMIT 1"
            ))
            .unwrap_or_else(|e| panic!("copy: {e}"));
        }
    };
    let resync = |conn: &Connection| {
        loopback::sync(
            conn,
            &backend("binance", &fake.url),
            "binance",
            "",
            true,
            online(),
        )
    };
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    legacy(&run.conn, 1);
    let result = resync(&run.conn).unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(0), "{}", dumped(&result));
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 1);

    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    legacy(&run.conn, 2);
    let before = count(&run.conn, "SELECT count(*) FROM transactions");
    let error = resync(&run.conn).unwrap_err();
    assert!(error.message.contains("matches 2 rows"), "{error:?}");
    assert_eq!(
        count(&run.conn, "SELECT count(*) FROM transactions"),
        before
    );
}

/// A movement an earlier build stored under its txid, kept by "Reset book
/// data" (only its pending reservation remains): the re-sync recognises it
/// by its txid, direction, asset and exact amount, takes the stored id back
/// and so reclaims the old transaction id, its kept note and the decision
/// keyed by it. Another amount of the same txid keeps Binance's own id.
#[test]
fn binance_resync_after_a_reset_reclaims_the_legacy_id() {
    let txid = "ab".repeat(32);
    let deposit = |id: &str, amount: &str| {
        json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": amount,
            "insertTime": T, "id": id, "txId": txid, "transferType": 0})
    };
    let fake = binance(Histories {
        deposits: vec![deposit("d-1", "0.005"), deposit("d-2", "0.007")],
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let conn = &run.conn;
    // An earlier build stored the first movement under the txid, without
    // Binance's id, and not the second; the owner noted it and decided on it.
    let raw = json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.005",
        "insertTime": T, "txId": txid, "transferType": 0})
    .to_string();
    conn.execute_batch(&format!(
        "DELETE FROM transactions WHERE external_id='d-2';
         UPDATE transactions SET external_id='{txid}', external_id_kind='txid', raw_json='{raw}', note='Kept';"
    ))
    .unwrap();
    let legacy: String = conn
        .query_row("SELECT id FROM transactions", [], |r| r.get(0))
        .unwrap();
    conn.execute(
        "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,role,created_at) VALUES('mark','ws','p',?,'collateral','t')",
        [&legacy],
    )
    .unwrap();
    // "Reset book data": the decisions and identities are kept, the rows go.
    kassiber_setup::book_reset::park_profile(conn, "ws", "p", "2026-01-01T00:00:00Z").unwrap();
    conn.execute("DELETE FROM transactions WHERE profile_id='p'", [])
        .unwrap();
    assert_eq!(count(conn, "SELECT count(*) FROM loan_legs"), 0);
    let result = loopback::sync(
        conn,
        &backend("binance", &fake.url),
        "binance",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(2), "{}", dumped(&result));
    let rows: Vec<(String, String, Option<String>)> = conn
        .prepare("SELECT id, external_id, note FROM transactions ORDER BY amount")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(
        rows[0],
        (legacy.clone(), txid.clone(), Some("Kept".to_owned()))
    );
    assert_eq!((&*rows[1].1, rows[1].2.as_deref()), ("d-2", None));
    assert_ne!(rows[1].0, legacy);
    let leg: String = conn
        .query_row("SELECT transaction_id FROM loan_legs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(leg, legacy);
    assert_eq!(
        count(
            conn,
            "SELECT count(*) FROM book_reset_transactions WHERE state='pending'"
        ),
        0
    );
}

/// Two fetched movements of one txid with the same amount both fit a
/// reservation "Reset book data" kept, which names no movement id: neither
/// inherits it by the response's order. Both keep Binance's own ids and the
/// reservation stays pending.
#[test]
fn binance_resync_after_a_reset_reclaims_nothing_two_movements_fit() {
    let txid = "cd".repeat(32);
    let deposit = |id: &str| {
        json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.005",
            "insertTime": T, "id": id, "txId": txid, "transferType": 0})
    };
    let fake = binance(Histories {
        deposits: vec![deposit("d-1"), deposit("d-2")],
        ..Histories::default()
    });
    let run = sync(&fake, "bitcoin", true);
    run.result.unwrap();
    let conn = &run.conn;
    // An earlier build stored one of them under the txid, without an id
    // (so under another fingerprint than either fetched movement's).
    let raw = json!({"coin": "BTC", "network": "BTC", "status": 1, "amount": "0.005",
        "insertTime": T, "txId": txid, "transferType": 0})
    .to_string();
    conn.execute_batch(&format!(
        "DELETE FROM transactions WHERE external_id='d-2';
         UPDATE transactions SET external_id='{txid}', external_id_kind='txid', raw_json='{raw}', fingerprint='legacy', note='Kept';"
    ))
    .unwrap();
    let legacy: String = conn
        .query_row("SELECT id FROM transactions", [], |r| r.get(0))
        .unwrap();
    kassiber_setup::book_reset::park_profile(conn, "ws", "p", "2026-01-01T00:00:00Z").unwrap();
    conn.execute("DELETE FROM transactions WHERE profile_id='p'", [])
        .unwrap();
    let result = loopback::sync(
        conn,
        &backend("binance", &fake.url),
        "binance",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(2), "{}", dumped(&result));
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT id, external_id FROM transactions ORDER BY external_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let ids: Vec<&str> = rows.iter().map(|(_, external)| external.as_str()).collect();
    assert_eq!(ids, ["d-1", "d-2"], "{rows:?}");
    assert!(rows.iter().all(|(id, _)| *id != legacy), "{rows:?}");
    assert_eq!(
        count(
            conn,
            &format!("SELECT count(*) FROM book_reset_transactions WHERE state='pending' AND transaction_id='{legacy}'")
        ),
        1
    );
}
