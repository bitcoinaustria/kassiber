//! Bitvavo's REST API over a loopback fake built from the documented
//! response shapes: `GET /v2/account/history`
//! <https://docs.bitvavo.com/docs/rest-api/get-transaction-history/>,
//! `GET /v2/balance` <https://docs.bitvavo.com/docs/rest-api/get-account-balance/>
//! and the errors <https://docs.bitvavo.com/docs/errors/> lists. Kept out of
//! rustfmt (tests.rs) so its fixture tables stay one row per line.
use super::*;
use crate::file_import::tests::{import_into, BITVAVO_CSV as CSV};
use serde_json::Value as J;
use std::sync::Mutex;

/// One `/account/history` item; Bitvavo omits the legs a transaction lacks.
fn item(id: &str, kind: &str, at: &str, legs: &[(&str, &str, &str)]) -> J {
    let mut row = json!({"transactionId": id, "executedAt": at, "type": kind});
    for (prefix, currency, amount) in legs {
        row[format!("{prefix}Currency")] = json!(currency);
        row[format!("{prefix}Amount")] = json!(amount);
    }
    row
}

/// Every event kind Kassiber maps, one of each, plus what it skips. The buys
/// state their cash amount once before the fee and once after it.
fn history() -> Vec<J> {
    vec![
        item("dep-eur", "deposit", "2024-01-01T08:00:00.000Z", &[("received", "EUR", "1000"), ("fees", "EUR", "0")]),
        item("buy-gross", "buy", "2024-01-02T09:00:00.250Z", &[("sent", "EUR", "400.00"), ("received", "BTC", "0.01"), ("fees", "EUR", "1.00"), ("price", "EUR", "40000")]),
        item("buy-net", "buy", "2024-01-02T10:00:00.000Z", &[("sent", "EUR", "25.00"), ("received", "BTC", "0.0009999"), ("fees", "EUR", "0.062494"), ("price", "EUR", "24940")]),
        item("dep-btc", "deposit", "2024-01-03T00:00:00.000Z", &[("received", "BTC", "0.005"), ("fees", "BTC", "0")]),
        item("wd-btc", "withdrawal", "2024-07-05T12:30:45.999Z", &[("sent", "BTC", "0.004"), ("fees", "BTC", "0.0001")]),
        item("sell", "sell", "2024-07-06T00:00:00.000Z", &[("sent", "BTC", "0.002"), ("received", "EUR", "84.00"), ("fees", "EUR", "0.21"), ("price", "EUR", "42000")]),
        item("stake", "staking", "2024-07-07T00:00:00.000Z", &[("received", "BTC", "0.00001")]),
        item("aff-eur", "affiliate", "2024-07-08T00:00:00.000Z", &[("received", "EUR", "1.5")]),
        item("buy-eth", "buy", "2024-07-09T00:00:00.000Z", &[("sent", "EUR", "100"), ("received", "ETH", "0.04"), ("fees", "EUR", "0.25"), ("price", "EUR", "2500")]),
    ]
}

/// The scripted server: documented shapes, `page` items per page.
#[derive(Clone)]
struct Script {
    history: Vec<J>,
    page: usize,
    balance: String,
    /// `/depositHistory` and `/withdrawalHistory` entries, newest first.
    deposits: Vec<J>,
    withdrawals: Vec<J>,
    /// Replies served instead of the scripted one, by request ordinal.
    faults: Vec<(usize, u16, String)>,
}
impl Script {
    fn new() -> Self {
        Self {
            history: history(),
            page: 4,
            balance: r#"[{"symbol":"BTC","available":"0.0038999","inOrder":"0.0001"}]"#.into(),
            deposits: vec![],
            withdrawals: vec![],
            faults: vec![],
        }
    }
    fn reply(&self, ordinal: usize, target: &str) -> (u16, String) {
        if let Some((_, status, body)) = self.faults.iter().find(|(at, _, _)| *at == ordinal) {
            return (*status, body.clone());
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let param = |name: &str| -> usize {
            let value = query.split('&').find_map(|p| p.strip_prefix(&format!("{name}=")));
            value.unwrap().parse().unwrap()
        };
        match path {
            "/v2/account/history" => {
                let (page, size) = (param("page"), self.page.min(param("maxItems")));
                let end = (page * size).min(self.history.len());
                let rows = &self.history[((page - 1) * size).min(end)..end];
                let total = self.history.len().div_ceil(size);
                let body = json!({"items": rows, "currentPage": page, "totalPages": total, "maxItems": size});
                (200, body.to_string())
            }
            "/v2/balance" => (200, self.balance.clone()),
            "/v2/depositHistory" | "/v2/withdrawalHistory" => {
                let rows = if path == "/v2/depositHistory" { &self.deposits } else { &self.withdrawals };
                let end: i64 = query.split('&').find_map(|p| p.strip_prefix("end=")).unwrap().parse().unwrap();
                let limit = param("limit");
                let page: Vec<&J> = rows.iter().filter(|r| r["timestamp"].as_i64().unwrap() <= end).take(limit).collect();
                (200, json!(page).to_string())
            }
            _ => (404, r#"{"errorCode":110,"error":"Invalid endpoint."}"#.into()),
        }
    }
}

fn serve_script(script: Script) -> loopback::Fake {
    let script = Mutex::new(script);
    serve("bitvavo", move |ordinal, _, target| script.lock().unwrap().reply(ordinal, target))
}
fn targets(fake: &loopback::Fake) -> Vec<String> {
    fake.seen.lock().unwrap().iter().map(|r| r.target.clone()).collect()
}
fn sync(script: Script) -> (loopback::Fake, loopback::Run) {
    let fake = serve_script(script);
    let run = run(&backend("bitvavo", &fake.url), "bitvavo", "", true, online());
    (fake, run)
}
fn refusal(script: Script) -> AppError {
    sync(script).1.result.unwrap_err()
}
fn with_item(row: J) -> Script {
    let mut script = Script::new();
    script.history.push(row);
    script
}
/// A EUR book with a BTC account, for syncs and imports into one wallet.
fn book() -> Connection {
    let conn = crate::file_import::tests::fixture();
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR';
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
    conn
}
fn sync_into(conn: &Connection, fake: &loopback::Fake) -> Py {
    let gate = Gate::new(|| kassiber_net::Offline::Online, kassiber_net::Ledger::default());
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    execute(conn, "p", "", &backend("bitvavo", &fake.url), "bitvavo", &gate, "test", consent, None).unwrap()
}

type Row = (String, String, i64, i64, Option<String>, Option<String>, String);
fn rows(conn: &Connection) -> Vec<Row> {
    let sql = "SELECT external_id, kind, amount, fee, fiat_value_exact, pricing_method, occurred_at
        FROM transactions ORDER BY occurred_at, external_id";
    let mut statement = conn.prepare(sql).unwrap();
    let read = |r: &kassiber_store::rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?));
    statement.query_map([], read).unwrap().collect::<Result<_, _>>().unwrap()
}
/// What both sources import, with `method` on the priced rows.
fn expected(method: &str) -> Vec<Row> {
    let row = |id: &str, kind: &str, amount, fee, value: Option<&str>, at: &str| -> Row {
        let priced = value.map(|_| method.to_owned());
        (format!("bitvavo:{id}"), kind.into(), amount, fee, value.map(Into::into), priced, at.into())
    };
    vec![
        // The cash amount before the fee: the fee is added to the cost.
        row("buy-gross", "buy", 1_000_000_000, 0, Some("401"), "2024-01-02T09:00:00Z"),
        // The cash amount after the fee is the cost as it stands.
        row("buy-net", "buy", 99_990_000, 0, Some("25"), "2024-01-02T10:00:00Z"),
        row("dep-btc", "deposit", 500_000_000, 0, None, "2024-01-03T00:00:00Z"),
        // 0.004 left on chain, the 0.0001 fee on top.
        row("wd-btc", "withdrawal", 400_000_000, 10_000_000, None, "2024-07-05T12:30:45Z"),
        // Proceeds net of the fee.
        row("sell", "sell", 200_000_000, 0, Some("83.79"), "2024-07-06T00:00:00Z"),
        row("stake", "staking", 1_000_000, 0, None, "2024-07-07T00:00:00Z"),
    ]
}

#[test]
fn bitvavo_reads_only_and_maps_every_btc_event() {
    let (fake, run) = sync(Script::new());
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(6), "{result:?}");
    assert_eq!(at(&result, "source"), &s("bitvavo:api:fixture"));
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "skipped"), &Default::default()).unwrap(),
        r#"{"fiat_only_transactions": 2, "non_btc_transactions": 1, "cancelled_withdrawals": 0}"#
    );
    // Only signed GETs: three history pages with one fixed end, the balance,
    // then the BTC funding histories the deposit and withdrawal need.
    assert!(fake.seen.lock().unwrap().iter().all(|r| r.signed));
    let targets = targets(&fake);
    let until = targets[0].split("toDate=").nth(1).unwrap().split('&').next().unwrap();
    assert_eq!(until.len(), 13);
    for (page, target) in targets[..3].iter().enumerate() {
        let page = page + 1;
        assert_eq!(target, &format!("/v2/account/history?fromDate=0&toDate={until}&page={page}&maxItems=100"));
    }
    assert_eq!(targets[3..], [
        "/v2/balance?symbol=BTC".to_owned(),
        format!("/v2/depositHistory?symbol=BTC&limit=1000&start=0&end={until}"),
        format!("/v2/withdrawalHistory?symbol=BTC&limit=1000&start=0&end={until}"),
    ]);
    assert_eq!(rows(&run.conn), expected("bitvavo_api"));
    // 0.0038999 available plus 0.0001 in orders.
    let balance = kassiber_pyjson::dumps(at(&result, "reported_balance"), &Default::default()).unwrap();
    assert!(balance.starts_with(r#"{"asset": "BTC", "amount_msat": 399990000, "as_of": ""#), "{balance}");
    assert!(balance.ends_with(r#"Z", "scope": "spot_available_plus_in_order"}"#), "{balance}");
    let sql = "SELECT raw_json, pricing_pair FROM transactions WHERE external_id='bitvavo:sell'";
    let (raw, pair): (String, String) = run.conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(raw.contains(r#""transactionId": "sell""#), "{raw}");
    assert_eq!(pair, "BTC-EUR");
    // A second sync adds nothing.
    assert_eq!(at(&sync_into(&run.conn, &fake), "imported"), &Py::from(0));
    assert_eq!(count(&run.conn, "SELECT count(*) FROM wallets WHERE kind='bitvavo'"), 1);
}

/// The export and the API name one transaction alike, so importing both
/// into one wallet, in either order, keeps one record per transaction.
#[test]
fn bitvavo_csv_and_api_dedupe_in_either_order() {
    for csv_first in [true, false] {
        let (conn, fake) = (book(), serve_script(Script::new()));
        let file = || import_into(&conn, CSV, crate::file_import::Format::Bitvavo, "").unwrap();
        let (first, second) = match csv_first {
            true => (file(), sync_into(&conn, &fake)),
            false => (sync_into(&conn, &fake), file()),
        };
        assert_eq!(at(&first, "imported"), &Py::from(6), "{first:?}");
        assert_eq!(at(&second, "imported"), &Py::from(0), "{second:?}");
        let Py::List(updated) = at(&second, "updated_records") else {
            panic!("updated records")
        };
        for record in updated {
            let fields = kassiber_pyjson::dumps(at(record, "changed_fields"), &Default::default()).unwrap();
            let moved = ["fingerprint", "\"amount", "\"fee\""].iter().any(|f| fields.contains(f));
            assert!(!moved, "{fields}");
        }
        // The later source refreshes only the pricing provenance.
        let method = if csv_first { "bitvavo_csv" } else { "bitvavo_api" };
        let mut stored = rows(&conn);
        stored.iter_mut().for_each(|row| row.5 = row.5.as_ref().map(|_| method.to_owned()));
        assert_eq!(stored, expected(method), "csv first: {csv_first}");
        assert_eq!(count(&conn, "SELECT count(*) FROM transactions WHERE excluded=1"), 0);
    }
}

/// An API answer that corrects a row the export stored (same id, another
/// amount) is never a second row: the sync refuses until the user chooses,
/// and skipping keeps the stored row and names the amount it kept.
#[test]
fn bitvavo_api_correction_of_an_exported_row_waits_for_the_users_choice() {
    let mut script = Script::new();
    script.history[3] = item("dep-btc", "deposit", "2024-01-03T00:00:00.000Z", &[("received", "BTC", "0.006"), ("fees", "BTC", "0")]);
    let (conn, fake) = (book(), serve_script(script));
    import_into(&conn, CSV, crate::file_import::Format::Bitvavo, "").unwrap();
    let gate = Gate::new(|| kassiber_net::Offline::Online, kassiber_net::Ledger::default());
    let sync = |choice| {
        let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
        execute_with(&conn, "p", "", &backend("bitvavo", &fake.url), "bitvavo", &gate, "test", consent, None, choice, None)
    };
    let error = sync(None).unwrap_err();
    assert_eq!(error.code, "import_changed_rows");
    assert_eq!(error.message, "1 row has the id of a stored row with another amount or fee; first 'bitvavo:dep-btc': amount 0.005 in the book, 0.006 in the file");
    // A sync is synced again, not imported as a file.
    assert_eq!(error.hint.as_deref(), Some(crate::file_import::changed::SYNC_HINT));
    let result = sync(Some(ChangedRows::Skip)).unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(0));
    let ignored = kassiber_pyjson::dumps(at(&result, "corrections_ignored"), &kassiber_pyjson::Options::new().sort_keys(true)).unwrap();
    assert!(ignored.contains(r#""external_id": "bitvavo:dep-btc", "field": "amount", "file": "0.006", "stored": "0.005""#), "{ignored}");
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions WHERE external_id='bitvavo:dep-btc'"), 1);
    // The answer is remembered: the next sync of the same history asks nothing.
    let again = sync(None).unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(0));
}

/// `ui.connections.exchange.preview`: the history a pasted key reads, counted
/// by asset before any wallet exists; nothing is written, nothing is sent
/// without consent, and an exchange Kassiber reads only BTC from is not asked.
#[test]
fn bitvavo_preview_counts_other_assets_before_a_wallet_exists() {
    let (conn, fake) = (book(), serve_script(Script::new()));
    let gate = Gate::new(|| kassiber_net::Offline::Online, kassiber_net::Ledger::default());
    let before = count(&conn, "SELECT count(*) FROM wallets") + count(&conn, "SELECT count(*) FROM transactions");
    let refused = desktop::preview(&conn, &backend("bitvavo", &fake.url), &gate, "test", &mut |_| None);
    assert!(refused.is_err());
    assert!(fake.seen.lock().unwrap().is_empty());
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let mut result = desktop::preview(&conn, &backend("bitvavo", &fake.url), &gate, "test", consent).unwrap();
    assert!(lossy(&text(at(&result, "preview_token"))).starts_with("v1."));
    if let Py::Dict(pairs) = &mut result {
        pairs.retain(|(k, _)| *k != Key::from("preview_token"));
    }
    assert_eq!(
        kassiber_pyjson::dumps(&result, &kassiber_pyjson::Options::new().sort_keys(true)).unwrap(),
        r#"{"bitcoin_only": true, "choice": true, "exchange": "bitvavo", "excluded": {}, "other_assets": {"ETH": 1}, "unread": {}}"#
    );
    assert!(fake.seen.lock().unwrap().iter().all(|r| r.signed));
    // The preview needs no txid: it never reads the funding histories, which
    // only the user's sync does (the script holds a BTC deposit and withdrawal).
    assert!(targets(&fake).iter().all(|t| !t.contains("History")), "{:?}", targets(&fake));
    assert_eq!(count(&conn, "SELECT count(*) FROM wallets") + count(&conn, "SELECT count(*) FROM transactions"), before);
    let quiet = serve_script(Script::new());
    let bitfinex = desktop::preview(&conn, &backend("bitfinex", &quiet.url), &gate, "test", consent).unwrap();
    assert_eq!(at(&bitfinex, "choice"), &Py::Bool(false));
    assert!(quiet.seen.lock().unwrap().is_empty());
}

/// The sync after the asset question imports only the history the user
/// answered for when the wallet keeps other assets: new Bitcoin activity or
/// new other assets refuse it unwritten until the question is asked again.
/// A Bitcoin-only answer binds no history, so new activity imports.
#[test]
fn bitvavo_sync_with_a_preview_token_refuses_a_changed_history() {
    let gate = Gate::new(|| kassiber_net::Offline::Online, kassiber_net::Ledger::default());
    let token_for = |conn: &Connection, script: Script| {
        let fake = serve_script(script);
        let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
        let preview = desktop::preview(conn, &backend("bitvavo", &fake.url), &gate, "test", consent).unwrap();
        lossy(&text(at(&preview, "preview_token")))
    };
    let sync = |conn: &Connection, script: Script, token: &str| {
        let fake = serve_script(script);
        let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
        execute_with(conn, "p", "", &backend("bitvavo", &fake.url), "bitvavo", &gate, "test", consent, None, None, Some(token))
    };
    // A new BTC deposit between the check and the sync, and a new ETH buy.
    let mut newer = Script::new();
    newer.history.push(item("dep-late", "deposit", "2024-07-10T00:00:00.000Z", &[("received", "BTC", "0.001"), ("fees", "BTC", "0")]));
    let mut eth = Script::new();
    eth.history.push(item("buy-eth-2", "buy", "2024-07-11T00:00:00.000Z", &[("sent", "EUR", "50"), ("received", "ETH", "0.02"), ("fees", "EUR", "0.1"), ("price", "EUR", "2500")]));
    let conn = book();
    let token = token_for(&conn, Script::new());
    assert_eq!(at(&sync(&conn, newer.clone(), &token).unwrap(), "imported"), &Py::from(7));
    let conn = book();
    let token = token_for(&conn, Script::new());
    assert_eq!(at(&sync(&conn, eth.clone(), &token).unwrap(), "imported"), &Py::from(6));
    let conn = book();
    let token = token_for(&conn, Script::new());
    scoped(&conn, "crypto");
    for changed in [newer, eth] {
        assert_eq!(sync(&conn, changed, &token).unwrap_err().code, "import_preview_stale");
        assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    }
    assert_eq!(sync(&conn, Script::new(), "v1.x.y").unwrap_err().code, "import_preview_stale");
    // The previewed history itself imports.
    assert_eq!(at(&sync(&conn, Script::new(), &token).unwrap(), "imported"), &Py::from(7));
}

/// One BTC row Kassiber cannot book exactly refuses the whole sync by name,
/// after the history and before the balance.
#[test]
fn bitvavo_refuses_btc_rows_it_cannot_book_by_name() {
    let at = "2024-08-01T00:00:00Z";
    for (row, message) in [
        (item("usdc", "buy", at, &[("sent", "USDC", "60000"), ("received", "BTC", "1"), ("fees", "USDC", "15"), ("price", "USDC", "60000")]),
            "(type 'buy') trades BTC against USDC, which is not a fiat currency"),
        (item("eth", "sell", at, &[("sent", "BTC", "0.1"), ("received", "ETH", "2"), ("price", "ETH", "20")]),
            "(type 'sell') trades BTC against ETH, which is not a fiat currency"),
        (item("altfee", "buy", at, &[("sent", "EUR", "100"), ("received", "ETH", "0.04"), ("fees", "BTC", "0.0001"), ("price", "EUR", "2500")]),
            "(type 'buy') pays a BTC fee on a trade between EUR and ETH"),
        (item("convert", "convert_buy", at, &[("sent", "ETH", "2"), ("received", "BTC", "0.1")]),
            "(type 'convert_buy') is a Convert swap between BTC and another asset"),
        (item("margin", "margin_loan_borrow", at, &[("received", "BTC", "0.1")]),
            "(type 'margin_loan_borrow') is a margin entry; margin trading is out of scope"),
        (item("loan", "loan", at, &[("received", "BTC", "0.1")]), "(type 'loan') is a loan entry; lending is out of scope"),
        (item("rebate", "rebate", at, &[("received", "BTC", "0.0001")]), "(type 'rebate') has a type Kassiber does not map"),
        (item("btcfee", "buy", at, &[("sent", "EUR", "100"), ("received", "BTC", "0.001"), ("fees", "BTC", "0.00001"), ("price", "EUR", "100000")]),
            "(type 'buy') charges its fee in BTC instead of EUR; Kassiber cannot place it exactly"),
        (item("off", "buy", at, &[("sent", "EUR", "102"), ("received", "BTC", "0.001"), ("fees", "EUR", "1"), ("price", "EUR", "100000")]),
            "(type 'buy') has a cash amount that does not match its amount, price and fee"),
        (item("noprice", "sell", at, &[("sent", "BTC", "0.001"), ("received", "EUR", "100")]),
            "(type 'sell') has no EUR price to check its amounts against"),
        (item("fine", "deposit", at, &[("received", "BTC", "0.000000000001")]),
            "(type 'deposit') has a BTC amount that is not a whole number of millisatoshi"),
    ] {
        let id = row["transactionId"].as_str().unwrap().to_owned();
        let (fake, run) = sync(with_item(row));
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "validation");
        assert_eq!(error.message, format!("Bitvavo transaction '{id}' {message}"));
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
        assert!(targets(&fake).iter().all(|t| t.starts_with("/v2/account/history")));
    }
}

/// A fiat trade whose cash amount fits both fee readings (a fee under two
/// cents) refuses the sync: stored unpriced, `journals process` would value
/// it from the rates cache instead of what it cost. The CSV states the fee.
#[test]
fn bitvavo_api_refuses_a_fiat_trade_whose_fee_reading_is_ambiguous() {
    let tiny = item("tiny", "buy", "2024-08-01T00:00:00Z", &[("sent", "EUR", "10.00"), ("received", "BTC", "0.0002"), ("fees", "EUR", "0.004"), ("price", "EUR", "50000")]);
    let error = sync(with_item(tiny)).1.result.unwrap_err();
    assert_eq!(error.code, "validation");
    assert_eq!(error.message, "Bitvavo transaction 'tiny' (type 'buy') has a cash amount that fits its price both with and without its fee");
    assert!(error.hint.as_deref().unwrap().contains("this wallet cannot be synced while it holds this trade. Import Bitvavo's transaction-history CSV export"), "{error:?}");
}

/// A refused key reports only Kassiber's values: the status, a documented
/// `errorCode` and its hint, never Bitvavo's text (which echoes the key).
#[test]
fn bitvavo_auth_errors_keep_the_documented_code_and_none_of_the_text() {
    let mut script = Script::new();
    let body = format!(r#"{{"errorCode":311,"error":"No View access for {}"}}"#, loopback::KEY);
    script.faults = vec![(0, 403, body)];
    let error = refusal(script);
    assert_eq!((error.code.as_str(), error.message.as_str()), ("auth_error", "Bitvavo refused the API key (HTTP 403)"));
    assert!(error.hint.unwrap().contains("lacks View access"));
    let details = kassiber_pyjson::dumps(error.details.as_ref().unwrap(), &Default::default()).unwrap();
    assert_eq!(details, r#"{"http_status": 403, "bitvavo_error_code": 311}"#);
    // Another status keeps the shared transport's withheld body prefix.
    let mut script = Script::new();
    script.faults = vec![(1, 400, format!("{}{}", "x".repeat(195), loopback::SECRET))];
    let error = refusal(script);
    assert!(error.message.ends_with("x<reda"), "{}", error.message);
}

#[test]
fn bitvavo_throttling_is_retried_with_a_fresh_signature_then_imports() {
    let mut script = Script::new();
    script.faults = vec![(1, 429, r#"{"errorCode":105,"error":"Rate limit"}"#.into())];
    let (fake, run) = sync(script);
    assert_eq!(at(&run.result.unwrap(), "imported"), &Py::from(6));
    let targets = targets(&fake);
    assert_eq!(targets[1], targets[2]);
    // The fake checks every signature, the retry's too.
    assert!(fake.seen.lock().unwrap().iter().all(|r| r.signed));
    let mut script = Script::new();
    script.faults = (1..4).map(|n| (n, 429, "{}".to_owned())).collect();
    let (_, run) = sync(script);
    let error = run.result.unwrap_err();
    assert_eq!((error.code.as_str(), error.retryable), ("rate_limited", true));
    assert!(error.message.starts_with("Bitvavo rate limited"), "{}", error.message);
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn bitvavo_malformed_pages_fail_closed() {
    let page = |rows: &str| format!(r#"{{"items":[{rows}],"currentPage":1,"totalPages":1}}"#);
    let deposit = |fields: &str| page(&format!(r#"{{"transactionId":"x","type":"deposit",{fields}}}"#));
    let full = vec!["{}"; 101].join(",");
    for (ordinal, body, message) in [
        (0, "not json".to_owned(), "Bitvavo response was not JSON"),
        (0, "[]".to_owned(), "Bitvavo history page was not a JSON object"),
        (0, r#"{"items":{},"currentPage":1,"totalPages":1}"#.to_owned(), "Bitvavo history items were not a JSON array"),
        (0, r#"{"items":[],"currentPage":2,"totalPages":3}"#.to_owned(), "Bitvavo returned a different history page"),
        (0, r#"{"items":[],"currentPage":1}"#.to_owned(), "Bitvavo history page has no page count"),
        (1, r#"{"items":[],"currentPage":2,"totalPages":4}"#.to_owned(), "Bitvavo history changed while it was read; sync again"),
        (0, page(&full), "Bitvavo history page holds more rows than requested"),
        (0, page(r#"{"type":"buy"}"#), "Bitvavo history row without a transactionId"),
        (0, deposit(r#""executedAt":"2024-01-01T00:00:00","receivedCurrency":"BTC","receivedAmount":"1""#),
            "Bitvavo transaction 'x' has an execution time without a time zone"),
        (0, deposit(r#""executedAt":"2024-01-01T00:00:00Z","receivedCurrency":"BTC","receivedAmount":"-1""#),
            "Bitvavo transaction 'x' has a receivedAmount that is not a plain decimal"),
        (0, deposit(r#""executedAt":"2024-01-01T00:00:00Z","receivedCurrency":"BTC","receivedAmount":0.001"#),
            "Bitvavo transaction 'x' has a receivedAmount that is not a plain decimal"),
        (0, deposit(r#""executedAt":"2024-01-01T00:00:00Z","receivedCurrency":"BTC""#),
            "Bitvavo transaction 'x' has receivedCurrency and receivedAmount that do not come together"),
        (3, r#"{"symbol":"BTC"}"#.to_owned(), "Bitvavo balance was not a JSON array"),
        (3, r#"[{"symbol":"BTC","available":"1e-3","inOrder":"0"}]"#.to_owned(), "Bitvavo BTC balance is not a plain decimal"),
        (3, r#"[{"symbol":"BTC","available":"0.000000000001","inOrder":"0"}]"#.to_owned(), "Bitvavo BTC balance is finer than a millisatoshi"),
        (3, r#"[{"symbol":"BTC","available":"1","inOrder":"0"},{"symbol":"BTC","available":"1","inOrder":"0"}]"#.to_owned(),
            "Bitvavo listed its BTC balance twice"),
    ] {
        let mut script = Script::new();
        script.faults = vec![(ordinal, 200, body)];
        assert_eq!(refusal(script).message, message, "{ordinal}");
    }
    // A repeated transaction must be identical; an identical one is read once.
    let mut script = Script::new();
    let mut twin = script.history[1].clone();
    script.history.push(twin.clone());
    assert_eq!(at(&sync(script.clone()).1.result.unwrap(), "imported"), &Py::from(6));
    twin["receivedAmount"] = json!("0.02");
    *script.history.last_mut().unwrap() = twin;
    assert_eq!(refusal(script).message, "Bitvavo returned transaction 'buy-gross' twice with different contents");
}

/// No request before consent, with the egress switch closed, or without both
/// credentials. The wallet itself is created first, as for every exchange.
#[test]
fn bitvavo_needs_consent_an_open_gate_and_both_credentials_before_any_request() {
    let fake = serve("bitvavo", |_, _, _| (200, "[]".into()));
    let refused = run(&backend("bitvavo", &fake.url), "bitvavo", "", false, online());
    assert_eq!(refused.result.unwrap_err().code, "interaction_required");
    assert_eq!(count(&refused.conn, "SELECT count(*) FROM wallets WHERE label='Bitvavo'"), 1);
    let offline = Arc::new(AtomicBool::new(true));
    assert!(run(&backend("bitvavo", &fake.url), "bitvavo", "", true, offline).result.is_err());
    for field in ["token", "auth_header"] {
        let mut missing = backend("bitvavo", &fake.url);
        missing[field] = json!(" ");
        let error = run(&missing, "bitvavo", "", true, online()).result.unwrap_err();
        assert_eq!((error.code.as_str(), error.message.as_str()), ("config_error", "Bitvavo backend is missing API key/secret"));
    }
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[test]
fn bitvavo_signs_the_path_the_base_url_carries() {
    let path = "/v2/account/history?fromDate=0&toDate=1700000000000&page=1&maxItems=100";
    // `printf %s '1700000000000GET/v2/...' | openssl dgst -sha256 -hmac secret`
    assert_eq!(
        bitvavo::signature("secret", "1700000000000", path),
        "493ae6ba224a2d72d129a26a62f346fd6b2d50770fb6b72cccbe38e8c8066a15"
    );
}

/// The export's quote amount is after the fee; the API's is whichever single
/// reading fits within a cent, and both fitting imports unpriced.
#[test]
fn bitvavo_trade_values_follow_the_source_reading() {
    use bitvavo::{FeeReading::*, TradeValue::*};
    let d = |v: &str| v.parse::<Decimal>().unwrap();
    for (btc, price, cash, fee, buy, reading, expected) in [
        ("0.01", "40000", "400.00", "1.00", true, Unknown, Exact(d("401.00"))),
        ("0.002", "42000", "84.00", "0.21", false, Unknown, Exact(d("83.79"))),
        ("0.0009999", "24940", "25.00", "0.062494", true, Unknown, Exact(d("25.00"))),
        ("0.0002", "50000", "10.00", "0.004", true, Unknown, Ambiguous),
        ("0.001", "50000", "50.02", "0", true, Unknown, Mismatch),
        ("0.00054923", "34580", "19.03", "0.0376266", true, AfterFee, Exact(d("19.03"))),
        ("0.0002", "50000", "10.00", "0.004", false, AfterFee, Exact(d("10.00"))),
        ("0.01", "40000", "400.00", "1.00", true, AfterFee, Mismatch),
        ("0.0000001", "50000", "0.00", "0.005", false, AfterFee, Mismatch),
    ] {
        let value = bitvavo::trade_value(&d(btc), &d(price), &d(cash), &d(fee), buy, reading).unwrap();
        assert_eq!(value, expected, "{btc} {price} {cash} {fee} {reading:?}");
    }
}

/// Within one second the sync stores rows in the order they happened, and a
/// row in a second that holds an opposite-direction row, from the same sync
/// or an earlier one, is tagged for review with it.
#[test]
fn bitvavo_api_orders_same_second_rows_and_tags_them_across_syncs() {
    let buy = [("sent", "EUR", "60.00"), ("received", "BTC", "0.001"), ("fees", "EUR", "0.15"), ("price", "EUR", "60000")];
    let sell = [("sent", "BTC", "0.001"), ("received", "EUR", "60.00"), ("fees", "EUR", "0.15"), ("price", "EUR", "60000")];
    let earlier = item("zzz-earlier", "buy", "2024-08-01T10:00:00.100Z", &buy);
    let later = item("aaa-later", "sell", "2024-08-01T10:00:00.900Z", &sell);
    let mut script = Script::new();
    script.history = vec![later.clone(), earlier.clone()];
    let result = sync(script).1.result.unwrap();
    let Py::List(inserted) = at(&result, "inserted_records") else {
        panic!("inserted records")
    };
    let order: Vec<&Py> = inserted.iter().map(|r| at(r, "external_id")).collect();
    assert_eq!(order, [&s("bitvavo:zzz-earlier"), &s("bitvavo:aaa-later")]);
    let tagged = "SELECT group_concat(id) FROM (SELECT t.external_id AS id FROM transactions t JOIN transaction_tags x
        ON x.transaction_id=t.id JOIN tags g ON g.id=x.tag_id WHERE g.code='same-second-order-uncertain' ORDER BY 1)";
    // Inserted together they are tagged too: the journals order a second's
    // rows by id, not by the milliseconds the sync stored them in.
    let mut script = Script::new();
    script.history = vec![later.clone(), earlier.clone()];
    let together = book();
    sync_into(&together, &serve_script(script));
    let both: String = together.query_row(tagged, [], |r| r.get(0)).unwrap();
    assert_eq!(both, "bitvavo:aaa-later,bitvavo:zzz-earlier");
    let conn = book();
    for history in [vec![later.clone()], vec![later, earlier]] {
        let mut script = Script::new();
        script.history = history;
        sync_into(&conn, &serve_script(script));
    }
    let tagged: String = conn.query_row(tagged, [], |r| r.get(0)).unwrap();
    assert_eq!(tagged, "bitvavo:aaa-later,bitvavo:zzz-earlier");
}

/// Two buys in one second at different unit costs are tagged too, in one
/// sync or across two: a later partial disposal's FIFO/LIFO basis depends on
/// their order, which the journals take from ids. Buys at the same cost per
/// unit are interchangeable lots and stay untagged.
#[test]
fn bitvavo_api_tags_same_second_buys_at_different_unit_costs() {
    let cheap = item("zzz-cheap", "buy", "2024-08-01T10:00:00.100Z", &[("sent", "EUR", "60.00"), ("received", "BTC", "0.001"), ("fees", "EUR", "0.15"), ("price", "EUR", "60000")]);
    let dear = item("aaa-dear", "buy", "2024-08-01T10:00:00.900Z", &[("sent", "EUR", "70.00"), ("received", "BTC", "0.001"), ("fees", "EUR", "0.17"), ("price", "EUR", "70000")]);
    let twin = item("mmm-twin", "buy", "2024-08-01T10:00:00.500Z", &[("sent", "EUR", "120.00"), ("received", "BTC", "0.002"), ("fees", "EUR", "0.30"), ("price", "EUR", "60000")]);
    let tagged = "SELECT coalesce(group_concat(id), '') FROM (SELECT t.external_id AS id FROM transactions t JOIN transaction_tags x
        ON x.transaction_id=t.id JOIN tags g ON g.id=x.tag_id WHERE g.code='same-second-order-uncertain' ORDER BY 1)";
    for syncs in [vec![vec![dear.clone(), cheap.clone()]], vec![vec![dear.clone()], vec![dear.clone(), cheap.clone()]]] {
        let conn = book();
        for history in syncs {
            let mut script = Script::new();
            script.history = history;
            sync_into(&conn, &serve_script(script));
        }
        let both: String = conn.query_row(tagged, [], |r| r.get(0)).unwrap();
        assert_eq!(both, "bitvavo:aaa-dear,bitvavo:zzz-cheap");
    }
    let conn = book();
    let mut script = Script::new();
    script.history = vec![twin, cheap];
    sync_into(&conn, &serve_script(script));
    let none: String = conn.query_row(tagged, [], |r| r.get(0)).unwrap();
    assert_eq!(none, "");
}

/// The Bitvavo wallet a sync or an import finds by label, in `scope`.
fn scoped(conn: &Connection, scope: &str) {
    let config = json!({"backend": "fixture", "asset_scope": scope}).to_string();
    conn.execute("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('bv','ws','p','Bitvavo','bitvavo',?,'2025-01-01')", [config]).unwrap();
}
fn sync_scoped(script: Script, scope: &'static str) -> loopback::Run {
    let fake = serve_script(script);
    loopback::run_prepared(&backend("bitvavo", &fake.url), "bitvavo", "", true, online(), &|conn| scoped(conn, scope))
}
fn dumped(value: &Py) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap()
}
/// `(external_id, asset, direction, kind, amount, fee, fiat_value)`, in store order.
type Stored = (String, String, String, String, i64, i64, Option<String>);
fn stored(conn: &Connection) -> Vec<Stored> {
    let sql = "SELECT external_id, asset, direction, kind, amount, fee, CAST(fiat_value_exact AS TEXT) FROM transactions ORDER BY occurred_at, external_id";
    let mut statement = conn.prepare(sql).unwrap();
    let read = |r: &kassiber_store::rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?));
    statement.query_map([], read).unwrap().collect::<Result<_, _>>().unwrap()
}
fn row(id: &str, asset: &str, direction: &str, kind: &str, amount: i64, fee: i64, value: Option<&str>) -> Stored {
    (format!("bitvavo:{id}"), asset.into(), direction.into(), kind.into(), amount, fee, value.map(Into::into))
}
const KEEP: &str = r#"kassiber wallets update --wallet 'Bitvavo' --config '{"asset_scope": "crypto"}'"#;

/// `bitcoin` scope keeps the BTC rows, counts each other asset a skipped
/// transaction moves, in the sync and the export alike, and refuses a BTC
/// trade against another crypto asset naming the command that keeps both.
#[test]
fn bitvavo_bitcoin_scope_counts_other_assets_and_names_the_scope_command() {
    let run = sync_scoped(Script::new(), "bitcoin");
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(6));
    let skipped = format!(r#"{{"scope": "bitcoin", "skipped": {{"ETH": 1}}, "excluded": {{}}, "next_step": "{}, then sync or import again to keep ETH"}}"#, KEEP.replace('"', "\\\""));
    assert_eq!(dumped(at(&result, "assets")), skipped);
    assert_eq!(at(&result, "swap_pairs"), &Py::from(0));
    let conn = book();
    scoped(&conn, "bitcoin");
    let file = import_into(&conn, CSV, crate::file_import::Format::Bitvavo, "").unwrap();
    assert_eq!(at(&file, "imported"), &Py::from(6));
    assert_eq!(dumped(at(&file, "assets")), skipped.replace(r#""ETH": 1"#, r#""ETH": 2"#));
    let at = "2024-08-01T00:00:00Z";
    for row in [
        item("eth", "sell", at, &[("sent", "BTC", "0.1"), ("received", "ETH", "2"), ("price", "ETH", "20")]),
        item("convert", "convert_buy", at, &[("sent", "ETH", "2"), ("received", "BTC", "0.1")]),
        item("altfee", "buy", at, &[("sent", "EUR", "100"), ("received", "BTC", "0.001"), ("fees", "ETH", "0.01"), ("price", "EUR", "100000")]),
    ] {
        let error = sync_scoped(with_item(row), "bitcoin").result.unwrap_err();
        assert!(error.hint.as_deref().unwrap().contains(KEEP), "{error:?}");
    }
}

/// `crypto` scope keeps every crypto asset exactly: fiat trades priced,
/// crypto-quoted trades and Converts as paired swap legs, a third-asset fee
/// as a fee-only row, movements and rewards in their own asset.
#[test]
fn bitvavo_crypto_scope_maps_trades_swaps_fees_and_movements_of_every_asset() {
    let at = |day: u32| format!("2024-09-{day:02}T00:00:00Z");
    let mut script = Script::new();
    script.history = vec![
        item("dep-eur", "deposit", &at(1), &[("received", "EUR", "1000")]),
        item("buy-eth", "buy", &at(2), &[("sent", "EUR", "100"), ("received", "ETH", "0.04"), ("fees", "EUR", "0.25"), ("price", "EUR", "2500")]),
        item("btc-eth", "buy", &at(3), &[("sent", "BTC", "0.05"), ("received", "ETH", "1"), ("price", "BTC", "0.05")]),
        item("conv", "convert_sell", &at(4), &[("sent", "ETH", "0.5"), ("received", "SOL", "10"), ("fees", "BTC", "0.0001")]),
        item("wd-eth", "withdrawal", &at(5), &[("sent", "ETH", "0.2"), ("fees", "ETH", "0.001")]),
        item("stake-sol", "staking", &at(6), &[("received", "SOL", "0.5")]),
    ];
    let script_again = script.clone();
    let run = sync_scoped(script, "crypto");
    let result = run.result.unwrap();
    assert_eq!(dumped(at_key(&result, "assets")), r#"{"scope": "crypto", "skipped": {}, "excluded": {}}"#);
    assert_eq!(at_key(&result, "swap_pairs"), &Py::from(2));
    assert_eq!(dumped(at_key(&result, "skipped")), r#"{"fiat_only_transactions": 1, "non_btc_transactions": 0, "cancelled_withdrawals": 0}"#);
    assert_eq!(stored(&run.conn), [
        // The API's EUR amount is before the fee: the cost adds it.
        row("buy-eth", "ETH", "inbound", "buy", 4_000_000_000, 0, Some("100.25")),
        row("btc-eth:in", "ETH", "inbound", "swap", 100_000_000_000, 0, None),
        row("btc-eth:out", "BTC", "outbound", "swap", 5_000_000_000, 0, None),
        // A BTC fee on an ETH-SOL Convert is a fee-only BTC spend.
        row("conv:fee", "BTC", "outbound", "fee", 0, 10_000_000, None),
        row("conv:in", "SOL", "inbound", "swap", 1_000_000_000_000, 0, None),
        row("conv:out", "ETH", "outbound", "swap", 50_000_000_000, 0, None),
        row("wd-eth", "ETH", "outbound", "withdrawal", 20_000_000_000, 100_000_000, None),
        row("stake-sol", "SOL", "inbound", "staking", 50_000_000_000, 0, None),
    ]);
    // A re-sync adds nothing and pairs nothing again.
    let again = sync_into(&run.conn, &serve_script(script_again));
    assert_eq!(at_key(&again, "imported"), &Py::from(0));
    assert_eq!(at_key(&again, "swap_pairs"), &Py::from(0));
}
fn at_key<'a>(value: &'a Py, key: &str) -> &'a Py {
    at(value, key)
}

/// What `crypto` scope cannot book exactly still refuses the sync by name.
#[test]
fn bitvavo_crypto_scope_refuses_what_it_cannot_place() {
    let at = "2024-08-01T00:00:00Z";
    for (row, message, hint) in [
        (item("feeswap", "buy", at, &[("sent", "BTC", "0.05"), ("received", "ETH", "1"), ("fees", "BTC", "0.0001"), ("price", "BTC", "0.05")]),
            "(type 'buy') charges a BTC fee Kassiber cannot place on a swap", "this wallet cannot be synced while it holds this trade. Import Bitvavo's transaction-history CSV export"),
        (item("cash", "convert_buy", at, &[("sent", "EUR", "100"), ("received", "ETH", "0.04")]),
            "(type 'convert_buy') is a Convert without two crypto assets", "generic ledger import"),
        (item("odd", "deposit", at, &[("received", "ETH.S", "1")]), "(type 'deposit') names an asset 'ETH.S' that is not a ticker", "generic ledger import"),
        (item("basefee", "buy", at, &[("sent", "EUR", "100"), ("received", "ETH", "0.04"), ("fees", "ETH", "0.0001"), ("price", "EUR", "2500")]),
            "(type 'buy') charges its fee in ETH instead of EUR; Kassiber cannot place it exactly", "generic ledger import"),
    ] {
        let id = row["transactionId"].as_str().unwrap().to_owned();
        let run = sync_scoped(with_item(row), "crypto");
        let error = run.result.unwrap_err();
        assert_eq!(error.message, format!("Bitvavo transaction '{id}' {message}"));
        assert!(error.hint.as_deref().unwrap().contains(hint), "{error:?}");
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
    let fine = item("fine", "deposit", at, &[("received", "ETH", "0.000000000001")]);
    let error = sync_scoped(with_item(fine), "crypto").result.unwrap_err();
    assert!(error.message.contains("has more than 11 decimal places"), "{}", error.message);
}

/// The export states where a swap's fee is: its paid amount includes the
/// fee, its received amount is net of it, and a withdrawal's Amount includes
/// its fee for every asset. A padded Type reads as the type.
#[test]
fn bitvavo_csv_crypto_scope_places_swap_and_withdrawal_fees_as_the_export_states() {
    let conn = book();
    scoped(&conn, "crypto");
    let header = CSV.lines().next().unwrap();
    let csv = format!("{header}
Europe/Amsterdam,2024-09-02,10:00:00,buy,ETH,1,BTC,0.05,BTC,-0.0501,BTC,0.0001,Completed,s1,
Europe/Amsterdam,2024-09-03,10:00:00,sell,ETH,-1,BTC,0.05,BTC,0.0499,BTC,0.0001,Completed,s2,
Europe/Amsterdam,2024-09-04,10:00:00,withdrawal,ETH,-0.2,,,,,ETH,0.001,Completed,w1,0xsynthetic
Europe/Amsterdam,2024-09-05,10:00:00, withdrawal ,BTC,-0.0041,,,,,BTC,0.0001,Completed,w2,bc1qsynthetic
");
    let result = import_into(&conn, &csv, crate::file_import::Format::Bitvavo, "").unwrap();
    assert_eq!(at(&result, "swap_pairs"), &Py::from(2));
    assert_eq!(stored(&conn), [
        row("s1:in", "ETH", "inbound", "swap", 100_000_000_000, 0, None),
        row("s1:out", "BTC", "outbound", "swap", 5_000_000_000, 10_000_000, None),
        row("s2:in", "BTC", "inbound", "swap", 4_990_000_000, 0, None),
        row("s2:out", "ETH", "outbound", "swap", 100_000_000_000, 0, None),
        row("w1", "ETH", "outbound", "withdrawal", 19_900_000_000, 100_000_000, None),
        row("w2", "BTC", "outbound", "withdrawal", 400_000_000, 10_000_000, None),
    ]);
}

fn raw_of(conn: &Connection, id: &str) -> J {
    let raw: String = conn.query_row("SELECT raw_json FROM transactions WHERE external_id=?", [id], |r| r.get(0)).unwrap();
    serde_json::from_str(&raw).unwrap()
}
const WD_AT: &str = "2024-08-01T10:00:00.000Z";
const BACK_AT: &str = "2024-08-02T10:00:00.000Z";
fn withdrawal(id: &str, at: &str, sent: &str, fee: &str) -> J {
    item(id, "withdrawal", at, &[("sent", "BTC", sent), ("fees", "BTC", fee)])
}
fn credit(id: &str, at: &str, amount: &str) -> J {
    item(id, "withdrawal_cancelled", at, &[("received", "BTC", amount)])
}

/// Bitvavo credits a cancelled withdrawal back as its own ledger entry. The
/// pair books nothing when the whole debit returns; when only the amount
/// returns, the kept fee is a fee-only row beside both ledger entries. The
/// sync counts the pairs.
#[test]
fn bitvavo_cancelled_withdrawal_books_nothing_or_its_kept_fee() {
    let mut script = Script::new();
    script.history.extend([
        withdrawal("wd-back", WD_AT, "0.003", "0.0001"),
        credit("back", BACK_AT, "0.0031"),
        withdrawal("wd-kept", "2024-08-03T10:00:00.000Z", "0.002", "0.0001"),
        credit("kept", "2024-08-03T11:00:00.000Z", "0.002"),
    ]);
    let (_, run) = sync(script);
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(7), "{result:?}");
    let skipped = kassiber_pyjson::dumps(at(&result, "skipped"), &Default::default()).unwrap();
    assert_eq!(skipped, r#"{"fiat_only_transactions": 2, "non_btc_transactions": 1, "cancelled_withdrawals": 2}"#);
    let mut want = expected("bitvavo_api");
    want.push(("bitvavo:wd-kept:fee".into(), "fee".into(), 0, 10_000_000, None, None, "2024-08-03T10:00:00Z".into()));
    assert_eq!(rows(&run.conn), want);
    let raw = raw_of(&run.conn, "bitvavo:wd-kept:fee");
    assert_eq!((raw["transactionId"].as_str(), raw["_kassiber_cancelled_by"]["transactionId"].as_str()), (Some("wd-kept"), Some("kept")));
}

/// A credit that fits no earlier withdrawal, or several, refuses the sync:
/// Kassiber does not guess which payment never left.
#[test]
fn bitvavo_cancellation_without_one_withdrawal_refuses() {
    let other = |mut row: J, address: &str| {
        row["address"] = json!(address);
        row
    };
    for (rows, message) in [
        (vec![credit("lone", BACK_AT, "0.0031")],
            "Bitvavo transaction 'lone' (type 'withdrawal_cancelled') credits back no withdrawal of the same asset and amount from the 14 days before it"),
        (vec![withdrawal("old", "2024-07-01T10:00:00.000Z", "0.003", "0.0001"), credit("late", BACK_AT, "0.0031")],
            "Bitvavo transaction 'late' (type 'withdrawal_cancelled') credits back no withdrawal of the same asset and amount from the 14 days before it"),
        (vec![withdrawal("a", WD_AT, "0.003", "0.0001"), withdrawal("b", WD_AT, "0.003", "0.0001"), credit("which", BACK_AT, "0.0031")],
            "Bitvavo transaction 'which' (type 'withdrawal_cancelled') fits 2 withdrawals (a, b); Kassiber cannot tell which one Bitvavo cancelled"),
        (vec![other(withdrawal("a", WD_AT, "0.003", "0.0001"), "bc1qa"), credit("odd", BACK_AT, "0.0032")],
            "Bitvavo transaction 'odd' (type 'withdrawal_cancelled') credits back no withdrawal of the same asset and amount from the 14 days before it"),
    ] {
        let mut script = Script::new();
        script.history.extend(rows);
        let error = refusal(script);
        assert_eq!(error.message, message);
    }
    // Their addresses tell two otherwise equal withdrawals apart.
    let mut script = Script::new();
    script.history.extend([
        other(withdrawal("a", WD_AT, "0.003", "0.0001"), "bc1qa"),
        other(withdrawal("b", WD_AT, "0.003", "0.0001"), "bc1qb"),
        other(credit("back", BACK_AT, "0.0031"), "bc1qb"),
    ]);
    let (_, run) = sync(script);
    run.result.unwrap();
    let ids: Vec<String> = rows(&run.conn).into_iter().map(|r| r.0).filter(|id| id.len() == 9).collect();
    assert_eq!(ids, ["bitvavo:a"]);
}

/// A withdrawal an earlier sync stored stays a payment once Bitvavo cancels
/// it, so the sync refuses until the user excludes the stored row; it never
/// rewrites it.
#[test]
fn bitvavo_cancelled_withdrawal_already_stored_waits_for_its_exclusion() {
    let conn = book();
    let mut script = Script::new();
    script.history.push(withdrawal("wd-later", WD_AT, "0.003", "0.0001"));
    sync_into(&conn, &serve_script(script.clone()));
    script.history.push(credit("back", BACK_AT, "0.0031"));
    let fake = serve_script(script);
    let gate = Gate::new(|| kassiber_net::Offline::Online, kassiber_net::Ledger::default());
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let backend = backend("bitvavo", &fake.url);
    let error = execute(&conn, "p", "", &backend, "bitvavo", &gate, "test", consent, None).unwrap_err();
    let id: String = conn.query_row("SELECT id FROM transactions WHERE external_id='bitvavo:wd-later'", [], |r| r.get(0)).unwrap();
    // Kassiber's own id only: no provider text after the credential scrub.
    assert_eq!(error.message, format!("This wallet stores 1 transaction(s) the exchange has since cancelled (first: {id})"));
    assert!(!format!("{error:?}").contains("wd-later"));
    assert!(error.hint.as_deref().unwrap().contains(&format!("--transaction {id} ")), "{:?}", error.hint);
    conn.execute("UPDATE transactions SET excluded=1 WHERE id=?", [&id]).unwrap();
    let result = execute(&conn, "p", "", &backend, "bitvavo", &gate, "test", consent, None).unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(0));
}

/// An import or sync sent to the wallet holding the account
/// (`exchange_api::account_wallet`) refuses while that wallet, or the one it
/// named, still books a withdrawal Bitvavo shows cancelled, as an import
/// naming either wallet would.
#[test]
fn bitvavo_redirected_import_guards_both_wallets_cancelled_rows() {
    let debit = "Europe/Amsterdam,2024-08-01,10:00:00,withdrawal,BTC,-0.0031,,,,,BTC,0.0001,Completed,wd-x,bc1qx";
    let back = "Europe/Amsterdam,2024-08-02,10:00:00,withdrawal_cancelled,BTC,0.0031,,,,,,,Completed,back-x,";
    let second = "INSERT INTO wallets(id,workspace_id,profile_id,account_id,label,kind,config_json,created_at) VALUES('w2','ws','p','treasury','Bitvavo 2023','bitvavo','{}','fixed');";
    let cancelled = |message: &str| message.starts_with("This wallet stores 1 transaction(s) the exchange has since cancelled");
    // The wallet holding the account stores the withdrawal.
    let conn = book();
    conn.execute_batch(second).unwrap();
    import_into(&conn, &format!("{CSV}{debit}\n"), crate::file_import::Format::Bitvavo, "Bitvavo 2023").unwrap();
    let before = rows(&conn);
    let error = import_into(&conn, &format!("{CSV}{debit}\n{back}\n"), crate::file_import::Format::Bitvavo, "").unwrap_err();
    assert!(cancelled(&error.message), "{}", error.message);
    assert_eq!(rows(&conn), before);
    conn.execute("UPDATE transactions SET excluded=1 WHERE external_id='bitvavo:wd-x'", []).unwrap();
    let result = import_into(&conn, &format!("{CSV}{debit}\n{back}\n"), crate::file_import::Format::Bitvavo, "").unwrap();
    assert_eq!(at(at(&result, "merged_into"), "wallet"), &Py::from("Bitvavo 2023"));
    // The named wallet stores it; the sync goes to the wallet holding the account.
    let conn = book();
    let mut script = Script::new();
    script.history = vec![withdrawal("wd-later", WD_AT, "0.003", "0.0001")];
    sync_into(&conn, &serve_script(script));
    conn.execute_batch(second).unwrap();
    import_into(&conn, CSV, crate::file_import::Format::Bitvavo, "Bitvavo 2023").unwrap();
    let mut script = Script::new();
    script.history.extend([withdrawal("wd-later", WD_AT, "0.003", "0.0001"), credit("back", BACK_AT, "0.0031")]);
    let fake = serve_script(script);
    let gate = Gate::new(|| kassiber_net::Offline::Online, kassiber_net::Ledger::default());
    let consent = &mut |route: &Route| Some(Consent::explicit_trigger(route.request()));
    let backend = backend("bitvavo", &fake.url);
    let error = execute(&conn, "p", "", &backend, "bitvavo", &gate, "test", consent, None).unwrap_err();
    assert!(cancelled(&error.message), "{}", error.message);
    conn.execute("UPDATE transactions SET excluded=1 WHERE external_id='bitvavo:wd-later'", []).unwrap();
    let result = execute(&conn, "p", "", &backend, "bitvavo", &gate, "test", consent, None).unwrap();
    assert_eq!(at(at(&result, "merged_into"), "wallet"), &Py::from("Bitvavo 2023"));
}

/// Transfers between Bitvavo accounts and balances brought over from LiteBit
/// move the side Bitvavo fills, marked off chain so no Bitcoin receipt
/// matches them by amount.
#[test]
fn bitvavo_internal_transfers_import_off_chain() {
    let mut script = Script::new();
    script.history.extend([
        item("in", "internal_transfer", WD_AT, &[("received", "BTC", "0.01")]),
        item("out", "internal_transfer", BACK_AT, &[("sent", "BTC", "0.002")]),
        item("litebit", "external_transferred_funds", BACK_AT, &[("received", "BTC", "0.003")]),
    ]);
    let (fake, run) = sync(script);
    run.result.unwrap();
    for (id, kind, amount) in [("in", "deposit", 1_000_000_000), ("out", "withdrawal", 200_000_000), ("litebit", "deposit", 300_000_000)] {
        let id = format!("bitvavo:{id}");
        let (stored, value): (String, i64) = run.conn.query_row("SELECT kind, amount FROM transactions WHERE external_id=?", [&id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((stored.as_str(), value), (kind, amount), "{id}");
        assert_eq!(raw_of(&run.conn, &id)["normalized_network"], "internal");
    }
    // Only the ordinary deposit and withdrawal ask the funding histories.
    assert_eq!(targets(&fake).len(), 6);
    let mut script = Script::new();
    script.history.push(item("both", "internal_transfer", WD_AT, &[("received", "BTC", "0.01"), ("sent", "EUR", "1")]));
    assert_eq!(refusal(script).message, "Bitvavo transaction 'both' (type 'internal_transfer') does not move one asset one way");
}

/// Depositing digital assets is free at Bitvavo: a deposit's fee is the
/// sender's network fee, so the deposit stores what was credited and no fee.
#[test]
fn bitvavo_deposit_with_a_network_fee_stores_the_credit() {
    let script = with_item(item("dep-fee", "deposit", WD_AT, &[("received", "BTC", "0.02"), ("fees", "BTC", "0.000063")]));
    let (_, run) = sync(script);
    run.result.unwrap();
    let stored: (i64, i64) = run.conn.query_row("SELECT amount, fee FROM transactions WHERE external_id='bitvavo:dep-fee'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(stored, (2_000_000_000, 0));
    assert_eq!(raw_of(&run.conn, "bitvavo:dep-fee")["feesAmount"], "0.000063");
}

const TX_A: &str = "927B3EA50C5BB52C6854152D305DFA1E27FC01D10464CF10825D96D69D235EB3";
const TX_B: &str = "aa7b3ea50c5bb52c6854152d305dfa1e27fc01d10464cf10825d96d69d235eb3";
/// 2024-01-03T00:00:00Z and 2024-07-05T12:30:45.999Z, dep-btc's and wd-btc's times.
const DEP_MS: i64 = 1_704_240_000_000;
const WD_MS: i64 = 1_720_182_645_999;

/// The funding histories name each BTC deposit's and withdrawal's chain txid
/// and payout address; a ledger row gains them only from the one settled
/// entry that fits it and no other row.
#[test]
fn bitvavo_funding_history_gives_a_unique_row_its_txid_and_address() {
    let mut script = Script::new();
    // Documented shapes, the deposit's txId with its trailing newline.
    script.deposits = vec![json!({"timestamp": DEP_MS + 60_000, "symbol": "BTC", "amount": "0.005", "address": "bc1qbitvavodeposit", "txId": format!("{TX_A}\n"), "fee": "0.000063", "status": "completed"})];
    script.withdrawals = vec![json!({"timestamp": WD_MS - 5_000, "symbol": "BTC", "amount": "0.004", "address": "bc1qpayout", "txId": TX_B, "fee": "0.0001", "status": "completed"})];
    let (_, run) = sync(script.clone());
    run.result.unwrap();
    assert_eq!(rows(&run.conn), expected("bitvavo_api"));
    let deposit = raw_of(&run.conn, "bitvavo:dep-btc");
    // A deposit's address is Bitvavo's own, never the sender's.
    assert_eq!((deposit["txid"].as_str(), deposit.get("_kassiber_address")), (Some(TX_A.to_lowercase().as_str()), None));
    let payout = raw_of(&run.conn, "bitvavo:wd-btc");
    assert_eq!((payout["txid"].as_str(), payout["_kassiber_address"].as_str()), (Some(TX_B), Some("bc1qpayout")));
    // A second fitting entry, an unsettled status, another fee or address,
    // or a time a day away correlates nothing.
    let changes: [fn(&mut Script); 8] = [
        |s| s.deposits.push(json!({"timestamp": DEP_MS - 60_000, "symbol": "BTC", "amount": "0.005", "txId": TX_B, "fee": "0", "status": "completed"})),
        // Only a completed entry supplies a txid; none or null never does.
        |s| { s.deposits[0].as_object_mut().unwrap().remove("status"); },
        |s| s.withdrawals[0]["status"] = J::Null,
        // An extreme time neither panics nor matches.
        |s| s.withdrawals[0]["timestamp"] = json!(i64::MIN),
        |s| s.withdrawals[0]["status"] = json!("sending"),
        |s| s.withdrawals[0]["fee"] = json!("0.0002"),
        |s| s.withdrawals[0]["timestamp"] = json!(WD_MS + 86_400_001),
        |s| s.deposits[0]["amount"] = json!("0.0051"),
    ];
    for change in changes {
        let mut script = script.clone();
        change(&mut script);
        let (_, run) = sync(script);
        run.result.unwrap();
        let (deposit, payout) = (raw_of(&run.conn, "bitvavo:dep-btc"), raw_of(&run.conn, "bitvavo:wd-btc"));
        assert!(deposit.get("txid").is_none() || payout.get("txid").is_none(), "{deposit} {payout}");
    }
    // The ledger's own payout address wins; another one in the history
    // means another payment.
    let mut script = script.clone();
    script.history[4]["address"] = json!("bc1qledger");
    let (_, run) = sync(script.clone());
    run.result.unwrap();
    let payout = raw_of(&run.conn, "bitvavo:wd-btc");
    assert_eq!((payout.get("txid"), payout["_kassiber_address"].as_str()), (None, Some("bc1qledger")));
    script.withdrawals[0]["address"] = json!("bc1qledger");
    let (_, run) = sync(script);
    run.result.unwrap();
    assert_eq!(raw_of(&run.conn, "bitvavo:wd-btc")["txid"].as_str(), Some(TX_B));
}

/// The funding histories are read only inside the consented sync, after the
/// history and the balance, and never by a sync the history refuses.
#[test]
fn bitvavo_funding_history_needs_the_sync_consent() {
    let mut script = Script::new();
    script.deposits = vec![json!({"timestamp": DEP_MS, "symbol": "BTC", "amount": "0.005", "txId": TX_A, "fee": "0", "status": "completed"})];
    let fake = serve_script(script.clone());
    let refused = run(&backend("bitvavo", &fake.url), "bitvavo", "", false, online());
    assert_eq!(refused.result.unwrap_err().code, "interaction_required");
    let offline = Arc::new(AtomicBool::new(true));
    assert!(run(&backend("bitvavo", &fake.url), "bitvavo", "", true, offline).result.is_err());
    assert!(fake.seen.lock().unwrap().is_empty());
    script.history.push(item("rebate", "rebate", WD_AT, &[("received", "BTC", "0.0001")]));
    let (fake, run) = sync(script);
    assert!(run.result.is_err());
    assert!(targets(&fake).iter().all(|t| t.starts_with("/v2/account/history")));
}

/// The export names a payout's address in `Address`; a deposit's is
/// Bitvavo's own. A file import keeps it only as an address of the book's
/// network.
#[test]
fn bitvavo_csv_payout_address_is_the_shared_marker() {
    let conn = book();
    let csv = CSV.replace("bc1qwithdrawalsynthetic", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    import_into(&conn, &csv, crate::file_import::Format::Bitvavo, "").unwrap();
    assert_eq!(raw_of(&conn, "bitvavo:wd-btc")["_kassiber_address"], "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    assert!(raw_of(&conn, "bitvavo:dep-btc").get("_kassiber_address").is_none());
}

/// Funding histories are BTC only: an LBTC row of the same amount and time
/// never takes a BTC txid, nor makes the BTC match ambiguous.
#[test]
fn bitvavo_funding_history_matches_the_ledger_asset() {
    let mut script = Script::new();
    script.history.push(item("dep-lbtc", "deposit", "2024-01-03T00:00:00.000Z", &[("received", "LBTC", "0.005")]));
    script.deposits = vec![json!({"timestamp": DEP_MS, "symbol": "BTC", "amount": "0.005", "txId": TX_A, "fee": "0", "status": "completed"})];
    let (_, run) = sync(script);
    run.result.unwrap();
    assert_eq!(raw_of(&run.conn, "bitvavo:dep-btc")["txid"].as_str(), Some(TX_A.to_lowercase().as_str()));
    assert!(raw_of(&run.conn, "bitvavo:dep-lbtc").get("txid").is_none());
}

/// Amounts are read exactly before a reversal pairs them away, and a
/// withdrawal that states no fee pairs with its full refund.
#[test]
fn bitvavo_cancellation_reads_amounts_exactly_first() {
    let mut script = Script::new();
    script.history.extend([
        withdrawal("fine", WD_AT, "0.003000000000001", "0.0001"),
        credit("back", BACK_AT, "0.003100000000001"),
    ]);
    assert_eq!(refusal(script).message, "Bitvavo transaction 'fine' (type 'withdrawal') has a BTC amount that is not a whole number of millisatoshi");
    let mut script = Script::new();
    script.history.extend([
        item("nofee", "withdrawal", WD_AT, &[("sent", "BTC", "0.003")]),
        credit("back", BACK_AT, "0.003"),
    ]);
    let (_, run) = sync(script);
    run.result.unwrap();
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions WHERE external_id='bitvavo:nofee'"), 0);
}

/// The export pairs a reversal too: with a completed withdrawal, or with
/// one it lists as `Canceled`. A re-import that newly shows the reversal
/// waits for the stored withdrawal's exclusion, checked under the import's
/// write lock.
#[test]
fn bitvavo_csv_pairs_reversals_and_guards_stored_withdrawals() {
    let header = CSV.lines().next().unwrap();
    let debit = "Europe/Amsterdam,2024-08-01,10:00:00,withdrawal,BTC,-0.0031,,,,,BTC,0.0001,Completed,wd-x,bc1qx";
    let back = "Europe/Amsterdam,2024-08-02,10:00:00,withdrawal_cancelled,BTC,0.0031,,,,,,,Completed,back-x,";
    let canceled = "Europe/Amsterdam,2024-08-03,10:00:00,withdrawal,BTC,-0.0021,,,,,BTC,0.0001,Canceled,wd-y,bc1qy";
    let back_y = "Europe/Amsterdam,2024-08-04,10:00:00,withdrawal_cancelled,BTC,0.0021,,,,,,,Completed,back-y,";
    let conn = book();
    import_into(&conn, &format!("{header}\n{debit}\n{back}\n{canceled}\n{back_y}\n"), crate::file_import::Format::Bitvavo, "").unwrap();
    assert_eq!(count(&conn, "SELECT count(*) FROM transactions"), 0);
    let conn = book();
    import_into(&conn, &format!("{header}\n{debit}\n"), crate::file_import::Format::Bitvavo, "").unwrap();
    let error = import_into(&conn, &format!("{header}\n{debit}\n{back}\n"), crate::file_import::Format::Bitvavo, "").unwrap_err();
    assert!(error.message.starts_with("This wallet stores 1 transaction(s) the exchange has since cancelled"), "{}", error.message);
    conn.execute("UPDATE transactions SET excluded=1 WHERE external_id='bitvavo:wd-x'", []).unwrap();
    import_into(&conn, &format!("{header}\n{debit}\n{back}\n"), crate::file_import::Format::Bitvavo, "").unwrap();
}
