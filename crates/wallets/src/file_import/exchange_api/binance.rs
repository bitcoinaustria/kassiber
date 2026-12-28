//! `fetch_binance_records`: the Python reference's BTC history reads
//! (card buys, BTC deposits, withdrawals and dividends), read in the time
//! windows Binance allows, plus Convert orders and the spot BTC balance
//! (docs/reference/imports.md#binance-api-and-supplemental-csv). Binance
//! serves spot trades only per market, so the API never reads them: every
//! sync says so, and its BTC balance check shows what they moved. The
//! Transaction History CSV export is Binance's complete ledger.
use super::*;
use assets::Class;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "user_id",
    "utc_time",
    "account",
    "operation",
    "coin",
    "change",
    "remark",
]];

pub(super) mod history;

/// Binance.com spot trading launched in July 2017; Python reads from there.
const START: u64 = 1_498_867_200_000;
const DAY: u64 = 86_400_000;
/// A window that is still full at this span cannot be read completely.
const SPLIT_FLOOR: u64 = 60_000;
/// Each UID-limited endpoint allows 180,000 weight a minute. Convert history
/// weighs 3,000 a read and withdrawal history 18,000, so withdrawal reads
/// (one per 89-day window, about 39 for the full history) fit ten a
/// minute: reads of either are spaced so one sync stays inside both budgets
/// rather than run into HTTP 429, which the shared retry cannot outlast.
const CONVERT_PACE: Duration = Duration::from_millis(1_100);
const WITHDRAW_PACE: Duration = Duration::from_millis(6_100);

#[cfg(test)]
thread_local! {
    /// Tests keep a virtual clock: each wait advances it, and every read is
    /// logged with the time it would start, so pacing is checked without
    /// sleeping.
    pub(super) static PACED: std::cell::RefCell<(Duration, Vec<(String, Duration)>)> =
        const { std::cell::RefCell::new((Duration::ZERO, Vec::new())) };
}
#[cfg(test)]
fn logged(path: &str) {
    PACED.with(|paced| {
        let mut paced = paced.borrow_mut();
        let at = paced.0;
        paced.1.push((path.to_owned(), at));
    });
}
#[cfg(not(test))]
fn logged(_path: &str) {}

#[cfg(test)]
thread_local! {
    /// A test's history `(start, end)` in ms, in place of Binance's launch
    /// and now, so its window walks stay a few reads long.
    pub(super) static SPAN: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

/// The history a sync reads, `(start, end)` in ms: from Binance's launch
/// until now.
fn span() -> Result<(u64, u64), AppError> {
    #[cfg(test)]
    if let Some(span) = SPAN.get() {
        return Ok(span);
    }
    let end = u64::try_from(now()?.as_millis()).map_err(|_| limit())?;
    Ok((START, end))
}

/// What the balance check compares: the spot account's BTC, free plus locked
/// in open orders (`GET /api/v3/account`); Funding, Earn and other wallets
/// are not in it.
const BALANCE_SCOPE: &str = "spot_free_plus_locked";
/// Every sync's `next_step`: what the API never reads.
const SPOT_TRADES: &str = "Kassiber does not read Binance spot trades through the API (Binance lists them only per market, so no read can prove them complete): import Binance's Transaction History CSV export instead, which is the complete ledger, and compare provider_balance";

pub(super) static EXCHANGE: Descriptor = Descriptor {
    kind: "binance",
    provider: "Binance",
    reads: contract::Reads::BitcoinOnly,
    default_url: "https://api.binance.com",
    key_only: false,
    fetch,
    probe,
    skipped: None,
    files: &[contract::registry::FileFormat {
        format: Format::BinanceHistory,
        reads: contract::Reads::AllAssets,
        load: history::load,
    }],
    shared_ids: false,
    provider_ids: false,
    same_second_tags: false,
    after_insert: None,
    before_insert: None,
    after_sync: None,
    stored_ids: None,
};

fn fetch(client: &Client<'_>, mapper: &mut Mapper) -> Result<Option<Balance>, AppError> {
    // A previous connection test cannot establish today's permissions.
    check_key(client)?;
    let (start, end) = span()?;
    let mut reads = Reads {
        client,
        start,
        pages: 0,
        rows: 0,
    };
    let fiat = reads.fiat(end)?;
    let btc = [("coin", "BTC")];
    let deposits = reads.offset("/sapi/v1/capital/deposit/hisrec", end, Duration::ZERO, &btc)?;
    let withdrawals = reads.offset(
        "/sapi/v1/capital/withdraw/history",
        end,
        WITHDRAW_PACE,
        &btc,
    )?;
    let dividends = reads.split(
        "/sapi/v1/asset/assetDividend",
        end,
        Split::DIVIDENDS,
        &[("asset", "BTC")],
    )?;
    let converts = reads.split("/sapi/v1/convert/tradeFlow", end, Split::CONVERTS, &[])?;
    normalize(
        &[
            (History::Fiat, fiat),
            (History::Deposit, deposits),
            (History::Withdrawal, withdrawals),
            (History::Dividend, dividends),
            (History::Convert, converts),
        ],
        mapper,
    )?;
    mapper.notice(SPOT_TRADES.into());
    // Read last, so the balance is never older than the history.
    Ok(Some(balance(client)?))
}

/// `GET /api/v3/account`: the spot account's BTC, free plus locked, each
/// whole msat by its own digits. An account without a BTC entry holds none.
fn balance(client: &Client<'_>) -> Result<Balance, AppError> {
    let payload = signed_get(client, "/api/v3/account", &[("omitZeroBalances", "true")])?;
    let as_of = utc_iso(now()?.as_secs() as f64)?;
    let protocol = |message: &str| AppError::new("protocol_error", message.to_owned());
    let Py::List(rows) = at(&payload, "balances") else {
        return Err(protocol("Binance account balances were not a JSON list"));
    };
    let mut btc = rows.iter().filter(|row| asset(at(row, "asset")) == "BTC");
    let mut msat: i64 = 0;
    if let Some(row) = btc.next() {
        for key in ["free", "locked"] {
            let value = match at(row, key) {
                Py::Str(text) => text.as_str().and_then(|text| strict_decimal(text, false)),
                _ => None,
            }
            .ok_or_else(|| protocol("Binance BTC balance is not a plain decimal"))?;
            let part = exact_msat(&value)
                .ok_or_else(|| protocol("Binance BTC balance is finer than a millisatoshi"))?;
            msat = msat
                .checked_add(part)
                .ok_or_else(|| protocol("Binance BTC balance is out of range"))?;
        }
    }
    if btc.next().is_some() {
        return Err(protocol("Binance listed its BTC balance twice"));
    }
    Ok(Balance {
        msat: Ok(msat),
        as_of,
        scope: BALANCE_SCOPE,
    })
}

/// `[start, end]` windows of at most `span` milliseconds, oldest first,
/// from `start` (Binance's launch) to `end`.
fn windows(start: u64, end: u64, span: u64) -> Vec<(u64, u64)> {
    let (mut windows, mut start) = (vec![], start);
    while start <= end {
        let stop = (start + span - 1).min(end);
        windows.push((start, stop));
        start = stop + 1;
    }
    windows
}

/// A history read without a cursor: each window is read whole, and a full
/// window is halved until every part fits.
struct Split {
    span: u64,
    limit: usize,
    field: &'static str,
    pace: Duration,
    paging: Paging,
}

/// How an answer says whether its window holds more rows than it returned.
#[derive(Clone, Copy)]
enum Paging {
    /// `total`: the window's row count.
    Total,
    /// `moreData`: true when rows were left out.
    MoreData,
}
impl Split {
    /// Dividends: at most 180 days apart, 500 rows, no paging; `total` is
    /// the window's count.
    const DIVIDENDS: Split = Split {
        span: 179 * DAY,
        limit: 500,
        field: "rows",
        pace: Duration::ZERO,
        paging: Paging::Total,
    };
    /// Convert history: at most 30 days apart, 1,000 rows, `moreData` when
    /// the window holds more.
    const CONVERTS: Split = Split {
        span: 29 * DAY,
        limit: 1000,
        field: "list",
        pace: CONVERT_PACE,
        paging: Paging::MoreData,
    };
}

/// A count Binance states (`total`): a non-negative integer.
fn stated_count(value: &Py) -> Option<usize> {
    match value {
        Py::Int(count) => count.to_string().parse().ok(),
        _ => None,
    }
}

fn unpaged(path: &str, field: &str) -> AppError {
    AppError::new(
        "protocol_error",
        format!("Binance {path} answered without a valid {field}; Kassiber cannot tell whether it read every row"),
    )
}

/// The live API always returns rows as objects. A malformed item cannot
/// count towards the total and then disappear in the mapper.
fn page_rows<'a>(path: &str, data: &'a Py, maximum: usize) -> Result<&'a [Py], AppError> {
    let Py::List(rows) = data else {
        return Err(unpaged(path, "row list"));
    };
    if rows.len() > maximum || rows.iter().any(|row| !matches!(row, Py::Dict(_))) {
        return Err(unpaged(path, "row list"));
    }
    Ok(rows)
}

/// The bounded windowed reads of one sync.
struct Reads<'a, 'b> {
    client: &'a Client<'b>,
    /// Where every history starts (Binance's launch).
    start: u64,
    pages: usize,
    rows: usize,
}
impl Reads<'_, '_> {
    fn get(&mut self, path: &str, params: &[(&str, &str)], pace: Duration) -> Result<Py, AppError> {
        self.pages += 1;
        if self.pages > MAX_PAGES {
            return Err(limit());
        }
        if self.pages > 1 && !pace.is_zero() {
            self.client.wait(pace, limit())?;
            #[cfg(test)]
            PACED.with(|paced| paced.borrow_mut().0 += pace);
        }
        logged(path);
        signed_get(self.client, path, params)
    }

    /// Card and bank buys: pages of 500 (Binance's most) until the answer's
    /// `total` is read. An answer without a `total`, or one that ends
    /// before it, refuses.
    fn fiat(&mut self, end: u64) -> Result<Py, AppError> {
        const PATH: &str = "/sapi/v1/fiat/payments";
        let (start, end) = (self.start.to_string(), end.to_string());
        let mut expected = None;
        let mut orders = BTreeSet::new();
        let mut rows = vec![];
        for page in 1.. {
            let number = page.to_string();
            let reply = self.get(
                PATH,
                &[
                    ("transactionType", "0"),
                    ("beginTime", start.as_str()),
                    ("endTime", end.as_str()),
                    ("page", number.as_str()),
                    ("rows", "500"),
                ],
                Duration::ZERO,
            )?;
            let total = stated_count(at(&reply, "total")).ok_or_else(|| unpaged(PATH, "total"))?;
            let data = page_rows(PATH, at(&reply, "data"), 500)?;
            if *expected.get_or_insert(total) != total || rows.len() + data.len() > total {
                return Err(unpaged(PATH, "total"));
            }
            for row in data {
                let key = either(row, &["orderNo", "orderId"]);
                if !truthy(key) || !orders.insert(text(key)) {
                    return Err(unpaged(PATH, "unique payment id"));
                }
            }
            self.keep(data.len())?;
            rows.extend_from_slice(data);
            if rows.len() == total {
                break;
            }
            if data.is_empty() {
                return Err(AppError::new(
                    "protocol_error",
                    format!(
                        "Binance {PATH} stated {total} rows but returned {}",
                        rows.len()
                    ),
                ));
            }
        }
        Ok(Py::List(rows))
    }

    fn keep(&mut self, rows: usize) -> Result<(), AppError> {
        self.rows += rows;
        if self.rows > MAX_ROWS {
            return Err(limit());
        }
        Ok(())
    }

    /// Deposit and withdrawal history: 89-day windows (Binance allows less
    /// than 90), each paged by `offset` in pages of 1,000 until one is short.
    fn offset(
        &mut self,
        path: &str,
        end: u64,
        pace: Duration,
        filter: &[(&str, &str)],
    ) -> Result<Py, AppError> {
        let mut rows = vec![];
        for (start, stop) in windows(self.start, end, 89 * DAY) {
            let mut offset = 0usize;
            loop {
                let (start, stop, offset_text) =
                    (start.to_string(), stop.to_string(), offset.to_string());
                let mut params = filter.to_vec();
                params.extend([
                    ("startTime", start.as_str()),
                    ("endTime", stop.as_str()),
                    ("offset", offset_text.as_str()),
                    ("limit", "1000"),
                ]);
                let page = self.get(path, &params, pace)?;
                let page = page_rows(path, &page, 1000)?;
                if page.iter().any(|row| match at(row, "status") {
                    Py::Int(_) => false,
                    status @ Py::Str(_) => folded(status).is_empty(),
                    _ => true,
                }) {
                    return Err(unpaged(path, "transfer status"));
                }
                self.keep(page.len())?;
                let short = page.len() < 1000;
                rows.extend_from_slice(page);
                if short {
                    break;
                }
                offset += 1000;
            }
        }
        Ok(Py::List(rows))
    }

    /// A read with no cursor (`Split`): a window that comes back full, or
    /// states more rows than it returned, is read again as two halves, down
    /// to a minute; a minute that is still full fails closed rather than
    /// drop rows, and so does an answer without its paging field.
    fn split(
        &mut self,
        path: &str,
        end: u64,
        how: Split,
        filter: &[(&str, &str)],
    ) -> Result<Py, AppError> {
        let mut rows = vec![];
        let mut pending: Vec<(u64, u64)> = windows(self.start, end, how.span)
            .into_iter()
            .rev()
            .collect();
        while let Some((start, stop)) = pending.pop() {
            let limit = how.limit.to_string();
            let (from, to) = (start.to_string(), stop.to_string());
            let mut params = filter.to_vec();
            params.extend([
                ("startTime", from.as_str()),
                ("endTime", to.as_str()),
                ("limit", limit.as_str()),
            ]);
            let reply = self.get(path, &params, how.pace)?;
            let page = page_rows(path, at(&reply, how.field), how.limit)?;
            let more = match how.paging {
                Paging::Total => {
                    let total = stated_count(at(&reply, "total"))
                        .filter(|&count| count >= page.len())
                        .ok_or_else(|| unpaged(path, "total"))?;
                    total > page.len()
                }
                Paging::MoreData => match at(&reply, "moreData") {
                    Py::Bool(more) => *more,
                    _ => return Err(unpaged(path, "moreData")),
                },
            };
            if page.len() >= how.limit || more {
                if stop - start < SPLIT_FLOOR {
                    return Err(AppError::new(
                        "protocol_error",
                        format!(
                            "Binance {path} holds more than {} rows within one minute; Kassiber cannot read them all",
                            how.limit
                        ),
                    ));
                }
                let middle = start + (stop - start) / 2;
                pending.push((middle + 1, stop));
                pending.push((start, middle));
                continue;
            }
            self.keep(page.len())?;
            rows.extend_from_slice(page);
        }
        Ok(Py::List(rows))
    }
}

/// Restrictions that only let a key read.
const READ_FLAGS: [&str; 2] = ["enableReading", "enableFixReadOnly"];

fn probe(client: &Client<'_>) -> Result<Option<bool>, AppError> {
    check_key(client)?;
    Ok(Some(true))
}

/// `GET /sapi/v1/account/apiRestrictions` says what
/// the key may do. It must read, and every other `enable*`/`permits*` flag
/// (trading, margin, futures, options, withdrawals, transfers, and any flag
/// Binance adds later) must be off.
fn check_key(client: &Client<'_>) -> Result<(), AppError> {
    let restrictions = signed_get(client, "/sapi/v1/account/apiRestrictions", &[])?;
    let Py::Dict(flags) = &restrictions else {
        return Err(AppError::new(
            "protocol_error",
            "Binance API restrictions were not a JSON object",
        ));
    };
    if at(&restrictions, "enableReading") != &Py::Bool(true) {
        return Err(AppError::new(
            "auth_error",
            "This Binance API key cannot read account history",
        )
        .with_hint("Turn on Enable Reading for the key in Binance API Management."));
    }
    let mut granted: Vec<String> = flags
        .iter()
        .map(|(name, value)| (lossy(&key_text(name)), value))
        .filter(|(name, value)| {
            (name.starts_with("enable") || name.starts_with("permits"))
                && !READ_FLAGS.contains(&name.as_str())
                && **value != Py::Bool(false)
        })
        .map(|(name, _)| name)
        .collect();
    if !granted.is_empty() {
        granted.sort();
        return Err(AppError::new(
            "auth_error",
            "This Binance API key can do more than read; Kassiber only accepts read-only keys",
        )
        .with_hint(
            "Edit the key's restrictions in Binance API Management so only Enable Reading is on, or create a new read-only key.",
        )
        .with_details(dict([(
            "permissions",
            Py::List(granted.into_iter().map(s).collect()),
        )])));
    }
    Ok(())
}

/// `normalize_binance_records(payload)` for an assembled payload dict.
#[cfg(test)]
pub(super) fn normalize_payload(payload: &Py, mapper: &mut Mapper) -> Result<(), AppError> {
    let value = |key| get(payload, key).cloned().unwrap_or(Py::List(vec![]));
    normalize(
        &[
            (History::Fiat, value("fiat_payments")),
            (History::Deposit, value("deposits")),
            (History::Withdrawal, value("withdrawals")),
            (History::Dividend, value("dividends")),
        ],
        mapper,
    )
}

/// `_binance_signed_get`: the query in insertion order, a fresh millisecond
/// timestamp and an HMAC-SHA256 signature over exactly that query.
fn signed_get(client: &Client<'_>, path: &str, params: &[(&str, &str)]) -> Result<Py, AppError> {
    let route = format!("{}{path}", client.base);
    let last = std::cell::Cell::new(0);
    client.page(
        || {
            let response = client.http.authenticated_response(
                &route, client.consent, client.deadline, client.source, &[400, 401, 403, 418], || {
                    let millis = now()?.as_millis().max(last.get() + 1);
                    last.set(millis);
                    let timestamp = millis.to_string();
                    let query = params
                        .iter()
                        .copied()
                        .chain([("timestamp", timestamp.as_str())])
                        .map(|(key, value)| format!("{key}={value}"))
                        .collect::<Vec<_>>()
                        .join("&");
                    let signature = hmac_sha256_hex(client.secret.as_bytes(), query.as_bytes());
                    let url = format!("{route}?{query}&signature={signature}");
                    HttpRequest::new("GET", &url)
                        .and_then(|r| r.header("Accept", "application/json"))
                        .and_then(|r| r.header("X-MBX-APIKEY", client.key))
                        .map_err(|e| e.app_error())
                },
            )?;
            // HTTP 418 means the IP is already blocked. A further request
            // can prolong that block. Stop this action even on a short ban.
            if response.status == 418 {
                let wait = response.header("Retry-After").and_then(|s| s.trim().parse::<u64>().ok());
                return Err(client.limited()
                    .with_hint("Binance has temporarily blocked this IP address. Wait for the block to expire before syncing again.")
                    .with_details(dict([
                        ("http_status", Py::from(418)),
                        ("retry_after_seconds", wait.map_or(Py::Null, |v| Py::Int(v.into()))),
                    ])));
            }
            Ok(response)
        },
        |response| {
            let payload = json_body(&response);
            let code = payload.as_ref().and_then(|p| match at(p, "code") {
                Py::Int(n) => i64::try_from(n.clone()).ok(),
                Py::Str(n) => n.as_str()?.parse::<i64>().ok(),
                _ => None,
            });
            let auth = || AppError::new("auth_error", "Binance refused the API key")
                .with_hint("Check the API key, its secret, IP restrictions and Enable Reading.");
            let error = match code {
                Some(-1021) => auth().with_hint("Synchronize the system clock with UTC, then try again."),
                Some(-1022 | -2014 | -2015 | -1002) => auth(),
                Some(-1003 | -1015) => client.limited(),
                Some(-1001 | -1007 | -1008) => client.unavailable(),
                _ if matches!(response.status, 401 | 403) => auth(),
                _ if response.status == 400 || code.is_some_and(|n| n != 0)
                    || payload.as_ref().is_some_and(|p| *at(p, "success") == Py::Bool(false)) =>
                    AppError::new("protocol_error", "Binance refused the request"),
                _ => return payload.ok_or_else(|| AppError::new("protocol_error", "Binance response was not JSON")),
            };
            let safe = code.filter(|n| matches!(*n, -1021 | -1022 | -2014 | -2015 | -1002 | -1003 | -1015 | -1001 | -1007 | -1008));
            Err(error.with_details(dict([
                ("http_status", Py::from(i64::from(response.status))),
                ("binance_code", safe.map_or(Py::Null, Py::from)),
            ])))
        },
    )
}

#[derive(Clone, Copy, PartialEq)]
enum History {
    Fiat,
    Deposit,
    Withdrawal,
    Dividend,
    Convert,
}

/// `normalize_binance_records(payload)`: each history's rows in order, as
/// `for row in payload.get(key, []) or []` iterates them.
fn normalize(payload: &[(History, Py)], mapper: &mut Mapper) -> Result<(), AppError> {
    // Settled BTC transfers on a token network.
    let mut tokens = 0;
    for (kind, rows) in payload {
        let rows = match rows {
            Py::List(rows) => rows.as_slice(),
            // Iterating a dict or str yields keys or characters, never rows.
            Py::Dict(_) | Py::Str(_) => &[],
            other if !truthy(other) => &[],
            other => {
                return Err(AppError::new(
                    "internal_error",
                    format!(
                        "'{}' object is not iterable",
                        kassiber_envelope::type_name(other)
                    ),
                ))
            }
        };
        for row in rows.iter().filter(|row| matches!(row, Py::Dict(_))) {
            let event = match kind {
                History::Fiat => fiat_payment(row, mapper)?,
                History::Deposit => transfer(row, true, mapper, &mut tokens)?,
                History::Withdrawal => transfer(row, false, mapper, &mut tokens)?,
                History::Dividend => dividend(row, mapper)?,
                History::Convert => convert(row, mapper)?,
            };
            if let Some(event) = event {
                mapper.push(event)?;
            }
        }
    }
    // Only the count reaches the envelope: the provider's network text is
    // never echoed (docs/reference/credential-echo.md).
    mapper.other_network(tokens);
    Ok(())
}

/// The rail a Binance BTC transfer moved on, from its `network`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rail {
    /// Bitcoin on chain: `BTC`, `SEGWITBTC` (Binance's former native-segwit
    /// rail).
    Chain,
    /// `LIGHTNING`: bitcoin, off chain.
    Lightning,
    /// No network named. Binance names one on every deposit and withdrawal;
    /// a row without one (an older payload) imports, but nothing about it
    /// says it moved on chain, so it never names a txid custody links by.
    Unnamed,
    /// Any other network (`BSC`, `ETH`, ...), where BTC is a token.
    Token,
}

fn rail(row: &Py) -> Rail {
    let network = at(row, "network");
    if !truthy(network) {
        return Rail::Unnamed;
    }
    match lossy(&text(network)).as_str() {
        "BTC" | "SEGWITBTC" => Rail::Chain,
        "LIGHTNING" => Rail::Lightning,
        _ => Rail::Token,
    }
}

/// The mainnet address a Binance on-chain BTC withdrawal names as its
/// destination, as given; anything that is not one (an invoice, a tag) is
/// not an address.
fn destination(row: &Py) -> Option<PyStr> {
    let address = str_or_none(at(row, "address"))?;
    bitcoin::Address::from_str(&lossy(&address))
        .ok()?
        .require_network(bitcoin::Network::Bitcoin)
        .ok()?;
    Some(address)
}

/// The on-chain txid a Binance BTC transfer on the chain rail names in
/// `txId`, unless it moved between Binance accounts (`transferType` other
/// than 0, whose `txId` reads "Off-chain transfer ...").
fn chain_txid(row: &Py) -> Option<PyStr> {
    let internal = match at(row, "transferType") {
        Py::Null => false,
        Py::Int(n) => n.to_string() != "0",
        Py::Str(s) => lossy(s).trim() != "0",
        _ => true,
    };
    let txid = str_or_none(at(row, "txId"))?;
    (!internal && txid_shaped(&txid)).then_some(txid)
}

/// Whether `value` is 64 hex digits, as a txid (or a payment hash) is.
fn txid_shaped(value: &PyStr) -> bool {
    let hex = lossy(value);
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `str(value or "").strip().casefold()`.
fn folded(value: &Py) -> String {
    let text = if truthy(value) {
        lossy(&text(value))
    } else {
        String::new()
    };
    kassiber_pytext::casefold(kassiber_pytext::strip(&text))
}

/// `normalize_binance_fiat_payment(row)`.
fn fiat_payment(row: &Py, mapper: &mut Mapper) -> Result<Option<Event>, AppError> {
    if folded(at(row, "status")) != "completed" {
        return Ok(None);
    }
    let currency = asset(at(row, "cryptoCurrency"));
    if !mapper.admit(&[&currency]) {
        return Ok(None);
    }
    let fiat_currency = fiat_code(asset(at(row, "fiatCurrency")));
    if !is_fiat(&fiat_currency) {
        return Err(AppError::new(
            "validation",
            "Binance fiat payment is not fiat-denominated",
        ));
    }
    let amount = decimal(at(row, "obtainAmount"), "0")?;
    let fiat_value = abs(decimal(at(row, "sourceAmount"), "0")?)?;
    let occurred_at = epoch(at(row, "createTime"), true)?;
    let reference = either(row, &["orderNo", "orderId"]);
    let reference = if truthy(reference) {
        text(reference)
    } else {
        occurred_at.clone().unwrap_or_else(|| "None".into())
    };
    let price = at(row, "price");
    let fiat_rate = if *price == Py::Null || *price == s("") {
        None
    } else {
        Some(decimal(price, "0")?)
    };
    let external_id = concat(&["binance:".into(), reference.clone()]);
    Ok(Some(Event {
        occurred_at,
        raw: row.clone(),
        pricing: Some(Pricing {
            fiat_currency,
            fiat_value,
            fiat_rate,
            method: "binance_api",
            external_ref: reference,
        }),
        ..Event::one(external_id, Kind::Trade, true, currency, amount)
    }))
}

/// Binance's documented transfer statuses: deposits 0 pending, 1 success,
/// 2 rejected, 6 credited (not yet withdrawable), 7 wrong deposit, 8
/// waiting for the user; withdrawals 0 email sent, 1 cancelled, 2 awaiting
/// approval, 3 rejected, 4 processing, 5 failure, 6 completed, 7 pending
/// top-up. `Some(true)`
/// for a settled one, `Some(false)` for one that moved nothing (yet),
/// `None` for a status Binance does not document. The Python reference's
/// words keep their reading where they name a settled transfer (`success`,
/// `completed`, and `credited` for a deposit). Only historical assembled
/// inputs may omit the field. The live reader requires a transfer status.
fn settled(inbound: bool, status: &Py) -> Option<bool> {
    let code = match status {
        Py::Null => return Some(true),
        Py::Int(code) => code.to_string(),
        Py::Str(_) => folded(status),
        _ => return None,
    };
    match (inbound, code.as_str()) {
        (_, "" | "success" | "completed") | (true, "1" | "6" | "credited") | (false, "6") => {
            Some(true)
        }
        (true, "0" | "2" | "7" | "8") | (false, "0" | "1" | "2" | "3" | "4" | "5" | "7") => {
            Some(false)
        }
        _ => None,
    }
}

/// `normalize_binance_transfer(row, inbound=...)`: a settled deposit or
/// withdrawal; one Binance has not settled is left out, and one whose
/// status Binance does not document refuses the sync.
fn transfer(
    row: &Py,
    inbound: bool,
    mapper: &mut Mapper,
    tokens: &mut i64,
) -> Result<Option<Event>, AppError> {
    let currency = asset(either(row, &["coin", "asset"]));
    if !mapper.admit(&[&currency]) {
        return Ok(None);
    }
    let direction = if inbound { "deposit" } else { "withdrawal" };
    match settled(inbound, at(row, "status")) {
        Some(true) => {}
        Some(false) => return Ok(None),
        None => {
            let reference = str_or_none(either(row, &["txId", "id", "withdrawOrderId"]))
                .map_or_else(String::new, |id| format!(" '{}'", lossy(&id)));
            return Err(AppError::new(
                "validation",
                format!(
                    "Binance {direction}{reference} has status {}, which Binance does not document for a {direction}",
                    kassiber_pyjson::dumps(at(row, "status"), &Default::default())
                        .unwrap_or_default()
                ),
            )
            .with_hint("Nothing was imported. Check the transfer in Binance and record it yourself with the generic CSV/JSON import if it settled."));
        }
    }
    // A BTC row names its rail: on chain it names the txid custody links
    // by and its destination address, on Lightning it never moved on chain,
    // and on a token network it is not bitcoin and is left out, counted.
    let mut raw = row.clone();
    let rail = if currency == "BTC" {
        rail(row)
    } else {
        Rail::Unnamed
    };
    match rail {
        Rail::Token => {
            *tokens += 1;
            return Ok(None);
        }
        Rail::Lightning => {
            kassiber_envelope::set(&mut raw, "normalized_network", s("lightning"));
            // The invoice (and the payment secret it embeds) is never
            // stored (docs/reference/lightning-opsec.md).
            if let Py::Dict(fields) = &mut raw {
                fields.retain(|(key, _)| {
                    *key != Key::from("address") && *key != Key::from("addressTag")
                });
            }
        }
        Rail::Chain => {
            if let Some(txid) = chain_txid(row) {
                kassiber_envelope::set(&mut raw, "txid", Py::Str(txid));
            }
            if !inbound {
                if let Some(address) = destination(row) {
                    kassiber_envelope::set(&mut raw, "_kassiber_address", Py::Str(address));
                }
            }
        }
        Rail::Unnamed => {}
    }
    let amount = decimal(at(row, "amount"), "0")?;
    let fee = decimal(either(row, &["transactionFee", "fee"]), "0")?;
    let time = either(row, &["insertTime", "applyTime", "successTime"]);
    let occurred_at = match utc_text(time) {
        Some(seconds) => Some(utc_iso(seconds as f64)?.into()),
        None => epoch(time, true)?,
    };
    // Binance's own id of the movement: two movements of one batch share
    // the txid (kept apart above). Rows stored under the txid before keep
    // it (`stored_ids`). Without an id, a row is named by its `txId`; on
    // Lightning a txid-shaped one is a payment hash and is prefixed, so it is
    // never stored as a txid. (A row naming no rail keeps its bare `txId`, as
    // books and the Python reference store it; custody gives it no chain
    // identity.)
    let external_id = str_or_none(at(row, "id"))
        .or_else(|| {
            str_or_none(at(row, "txId")).map(|txid| {
                if rail == Rail::Lightning && txid_shaped(&txid) {
                    concat(&["binance:".into(), txid])
                } else {
                    txid
                }
            })
        })
        .or_else(|| str_or_none(at(row, "withdrawOrderId")))
        .unwrap_or_else(|| {
            concat(&[
                "binance:".into(),
                occurred_at.clone().unwrap_or_else(|| "None".into()),
                format!(":{currency}:{}", repr(&amount)).into(),
            ])
        });
    let (kind, description) = match inbound {
        true => ("deposit", "Binance deposit"),
        false => ("withdrawal", "Binance withdrawal"),
    };
    Ok(Some(Event {
        occurred_at,
        fee: if inbound {
            PriceNumber::Finite(Decimal::zero())
        } else {
            fee
        },
        raw,
        description: Some(description.into()),
        ..Event::one(external_id, Kind::Movement(kind), inbound, currency, amount)
    }))
}

/// Two Binance `amount` values are the same number, whatever their spelling
/// (`0.005`, `"0.00500000"`); an unreadable value matches nothing.
fn same_amount(stored: &Py, fetched: &Py) -> bool {
    match (decimal(stored, ""), decimal(fetched, "")) {
        (Ok(PriceNumber::Finite(a)), Ok(PriceNumber::Finite(b))) => a == b,
        _ => false,
    }
}

/// Earlier builds stored a Binance deposit or withdrawal under its `txId`
/// rather than its own `id`. A fetched movement whose stored row in `wallet`
/// (that txid, direction and asset) is the same movement keeps the stored
/// external id, so a sync enriches the row instead of storing the movement
/// twice: the stored raw row names the same `id`, or, stored without one,
/// the same `amount` as exactly one such row. Each stored row answers for
/// one movement; another movement of the same transaction, which earlier
/// builds never stored, keeps its own id. Two stored rows without an id that
/// could be the movement refuse the sync rather than guess.
///
/// After "Reset book data" the stored row is gone and only its pending
/// reservation (`book_reset_transactions`) remains, without its raw row: a
/// movement of the same txid, direction and asset whose amount is exactly
/// the reservation's takes the stored id back, so the re-sync reclaims the
/// old transaction id and its kept metadata and decisions bind again (as
/// Coinbase's compatibility path does). Two such reservations refuse the
/// sync like two stored rows. A reservation two fetched movements fit is
/// not reclaimed: it keeps no movement id, so the response order would pick
/// which movement inherits it; both keep Binance's own ids and the
/// reservation stays pending. Whether any record changed. Runs inside the
/// sync's write.
pub(super) fn stored_ids(
    conn: &Connection,
    wallet: &str,
    records: &mut [Py],
) -> Result<bool, AppError> {
    let mut changed = false;
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut statement = conn
        .prepare(
            "SELECT id, raw_json FROM transactions WHERE wallet_id=?1 AND external_id=?2 AND direction=?3 AND asset=?4 ORDER BY created_at, id",
        )
        .map_err(database_error)?;
    let reset: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='book_reset_transactions')",
            [],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    // After a reset, how many fetched movements each reservation shape fits.
    let mut fits: BTreeMap<ReservationKey, usize> = BTreeMap::new();
    if reset {
        for record in records.iter() {
            if let Some(key) = reservation_key(record)? {
                *fits.entry(key).or_default() += 1;
            }
        }
    }
    for record in records.iter_mut() {
        if !matches!(
            lossy(&text(at(record, "kind"))).as_str(),
            "deposit" | "withdrawal"
        ) {
            continue;
        }
        let raw = kassiber_pytext::loads(&lossy(&text(at(record, "raw_json")))).unwrap_or(Py::Null);
        let Some(legacy) = str_or_none(either(&raw, &["txId", "id", "withdrawOrderId"])) else {
            continue;
        };
        if text(at(record, "txid")) == legacy {
            continue;
        }
        let id = str_or_none(at(&raw, "id"));
        let stored: Vec<(String, Option<String>)> = statement
            .query_map(
                [
                    wallet.to_owned(),
                    lossy(&legacy),
                    lossy(&text(at(record, "direction"))),
                    lossy(&text(at(record, "asset"))),
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .and_then(|rows| rows.collect())
            .map_err(database_error)?;
        let mut same = vec![];
        let mut idless = vec![];
        for (row, stored_raw) in stored {
            if taken.contains(&row) {
                continue;
            }
            let stored_raw = stored_raw
                .and_then(|text| kassiber_pytext::loads(&text).ok())
                .unwrap_or(Py::Null);
            match str_or_none(at(&stored_raw, "id")) {
                Some(stored_id) if Some(&stored_id) == id.as_ref() => same.push(row),
                Some(_) => {}
                // The same amount by value: `0.005` is `0.00500000`.
                None if same_amount(at(&stored_raw, "amount"), at(&raw, "amount")) => {
                    idless.push(row)
                }
                None => {}
            }
        }
        if same.is_empty() && idless.is_empty() && reset {
            idless = reserved(conn, wallet, &legacy, record, &raw)?
                .into_iter()
                .filter(|row| !taken.contains(row))
                .collect();
            // A reservation keeps no movement id: when two fetched movements
            // fit it, the response order would pick which inherits it, so
            // neither does (both keep Binance's own ids).
            let fitting = match reservation_key(record)? {
                Some(key) => fits.get(&key).copied().unwrap_or(0),
                None => 0,
            };
            if fitting > 1 {
                idless.clear();
            }
        }
        let row = match (same.first(), idless.as_slice()) {
            (Some(row), _) => row.clone(),
            (None, [row]) => row.clone(),
            (None, []) => continue,
            (None, _) => {
                return Err(AppError::new(
                    "validation",
                    format!(
                        "Binance {} '{}' matches {} rows an earlier sync stored without Binance's movement id",
                        lossy(&text(at(record, "kind"))),
                        lossy(&legacy),
                        idless.len()
                    ),
                )
                .with_hint("Nothing was imported. Review the stored rows of this transaction in the wallet, remove the duplicate, and sync again."));
            }
        };
        taken.insert(row);
        kassiber_envelope::set(record, "txid", Py::Str(legacy));
        changed = true;
    }
    Ok(changed)
}

/// The txid, direction, asset and amount (msat) a pending reset reservation
/// is matched by ([`reserved`]).
type ReservationKey = (String, String, String, i64);

/// The [`ReservationKey`] of a fetched deposit or withdrawal that carries a
/// legacy txid other than its stored external id; `None` for any other
/// record or an amount that is not a number.
fn reservation_key(record: &Py) -> Result<Option<ReservationKey>, AppError> {
    if !matches!(
        lossy(&text(at(record, "kind"))).as_str(),
        "deposit" | "withdrawal"
    ) {
        return Ok(None);
    }
    let raw = kassiber_pytext::loads(&lossy(&text(at(record, "raw_json")))).unwrap_or(Py::Null);
    let Some(legacy) = str_or_none(either(&raw, &["txId", "id", "withdrawOrderId"])) else {
        return Ok(None);
    };
    if text(at(record, "txid")) == legacy {
        return Ok(None);
    }
    let Ok(PriceNumber::Finite(amount)) = decimal(at(&raw, "amount"), "") else {
        return Ok(None);
    };
    Ok(Some((
        lossy(&legacy),
        lossy(&text(at(record, "direction"))),
        lossy(&text(at(record, "asset"))),
        crate::file_import::msat(&amount)?,
    )))
}

/// The pending reset reservations of rows an earlier build stored under the
/// txid `legacy` (that direction and asset) whose row is not back yet and
/// whose amount is exactly the fetched movement's (`raw`'s `amount`).
fn reserved(
    conn: &Connection,
    wallet: &str,
    legacy: &PyStr,
    record: &Py,
    raw: &Py,
) -> Result<Vec<String>, AppError> {
    let Ok(PriceNumber::Finite(amount)) = decimal(at(raw, "amount"), "") else {
        return Ok(vec![]);
    };
    let amount = crate::file_import::msat(&amount)?;
    conn.prepare_cached(
        "SELECT r.transaction_id FROM book_reset_transactions r
         WHERE r.wallet_id=?1 AND r.external_id=?2 AND r.direction=?3 AND r.asset=?4
           AND r.amount=?5 AND r.state='pending'
           AND NOT EXISTS (SELECT 1 FROM transactions t WHERE t.id=r.transaction_id)
         ORDER BY r.transaction_id",
    )
    .and_then(|mut statement| {
        statement
            .query_map(
                kassiber_store::rusqlite::params![
                    wallet,
                    lossy(legacy),
                    lossy(&text(at(record, "direction"))),
                    lossy(&text(at(record, "asset"))),
                    amount,
                ],
                |r| r.get(0),
            )?
            .collect()
    })
    .map_err(database_error)
}

/// Seconds since the epoch of Binance's withdraw-history `applyTime`, a
/// `YYYY-MM-DD HH:MM:SS` UTC string (the deposit history's `insertTime` is
/// milliseconds). Anything else, an impossible date included, is `None` and
/// left to `epoch`, which refuses it.
fn utc_text(value: &Py) -> Option<i64> {
    let Py::Str(text) = value else {
        return None;
    };
    let text = text.as_str()?.as_bytes();
    let shape = b"dddd-dd-dd dd:dd:dd";
    if text.len() != shape.len()
        || !text.iter().zip(shape).all(|(c, s)| match s {
            b'd' => c.is_ascii_digit(),
            s => c == s,
        })
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| {
        text[range]
            .iter()
            .fold(0_i64, |n, c| n * 10 + i64::from(c - b'0'))
    };
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let (hour, minute, second) = (number(11..13), number(14..16), number(17..19));
    let days = kassiber_pytext::zone::days_from_civil(year, month, day);
    (kassiber_pytext::zone::civil_from_days(days) == (year, month, day)
        && (1..=12).contains(&month)
        && hour < 24
        && minute < 60
        && second < 60)
        .then_some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// `normalize_binance_dividend(row)`.
fn dividend(row: &Py, mapper: &mut Mapper) -> Result<Option<Event>, AppError> {
    let currency = asset(either(row, &["asset", "coinName"]));
    if !mapper.admit(&[&currency]) {
        return Ok(None);
    }
    let amount = decimal(either(row, &["amount", "profitAmount"]), "0")?;
    if is_zero(&amount)? {
        return Ok(None);
    }
    let reference = text(either(row, &["id", "tranId", "time", "divTime"]));
    let occurred_at = epoch(either(row, &["divTime", "time"]), true)?;
    if let Some(utc) = &occurred_at {
        crate::time::check_crypto_epoch(&lossy(utc), "Binance divTime (milliseconds)")?;
    }
    let info = str_or_none(either(row, &["enInfo", "type"]));
    let mining = info
        .as_ref()
        .is_some_and(|info| kassiber_pytext::casefold(&lossy(info)).contains("mining"));
    let description = match &info {
        Some(info) => concat(&["Binance income - ".into(), info.clone()]),
        None => "Binance income".into(),
    };
    let kind = Kind::Movement(if mining { "mining" } else { "income" });
    let external_id = concat(&["binance:".into(), reference]);
    Ok(Some(Event {
        occurred_at,
        raw: row.clone(),
        description: Some(description),
        ..Event::one(external_id, kind, true, currency, amount)
    }))
}

/// Binance's renamed coins, from its own listing history.
const RENAMES: [(&str, &str); 3] = [("BCC", "BCH"), ("HSR", "HC"), ("RPX", "PHX")];

/// The canonical code of a Binance coin, or `None` when it is no ticker.
fn code(value: &Py) -> Option<String> {
    let code = normalized(value);
    let code = RENAMES
        .iter()
        .find(|(old, _)| *old == code)
        .map_or(code, |(_, new)| (*new).to_owned());
    (code == "LBTC" || ticker(&code)).then_some(code)
}

/// One Convert order (`/sapi/v1/convert/tradeFlow`). Only `SUCCESS` orders
/// are read; others are still open or failed. BTC against fiat is a buy or
/// sell priced at the fiat side (Convert's price includes its fee). An order
/// without BTC is counted as unread. BTC against another crypto asset is
/// refused in either scope: the API never books the other asset, so the BTC
/// leg alone would be a fiat-priced sale or purchase of a swap.
fn convert(row: &Py, mapper: &mut Mapper) -> Result<Option<Event>, AppError> {
    if folded(at(row, "orderStatus")) != "success" {
        return Ok(None);
    }
    let Some(order) = str_or_none(at(row, "orderId")) else {
        return Err(AppError::new(
            "validation",
            "Binance convert order has no orderId",
        ));
    };
    let what = format!("convert '{}'", lossy(&order));
    let side = |asset: &str| {
        let value = at(row, asset);
        code(value).ok_or_else(|| {
            AppError::new(
                "validation",
                format!(
                    "Binance {what} has coin '{}', which Kassiber cannot map exactly",
                    lossy(&text(value))
                ),
            )
            .with_hint("Record this row yourself with the generic CSV/JSON import.")
        })
    };
    let (from, to) = (side("fromAsset")?, side("toAsset")?);
    if !mapper.admit(&[&from, &to]) {
        return Ok(None);
    }
    let (from_class, to_class) = (assets::class(&from), assets::class(&to));
    let (inbound, coin, amount, fiat, value) = match (from_class, to_class) {
        (Class::Fiat, _) => (true, &to, "toAmount", &from, "fromAmount"),
        (_, Class::Fiat) => (false, &from, "fromAmount", &to, "toAmount"),
        _ => {
            return Err(AppError::new(
                "validation",
                format!("Binance {what} swaps {from} for {to}"),
            )
            .with_hint("The Binance API reads only BTC, so it cannot book the other side of this swap. Import Binance's Transaction History CSV export into a wallet whose asset_scope is crypto instead, which books both sides."))
        }
    };
    let positive_amount = |key: &str, code: &str| -> Result<PriceNumber, AppError> {
        let amount = decimal(at(row, key), "0")?;
        if !positive(&amount)? {
            return Err(AppError::new(
                "validation",
                format!("Binance {what} has no positive {code} amount"),
            ));
        }
        Ok(amount)
    };
    let quantity = positive_amount(amount, coin)?;
    let fiat_value = positive_amount(value, fiat)?;
    let external_id = concat(&["binance:convert:".into(), order.clone()]);
    Ok(Some(Event {
        occurred_at: epoch(at(row, "createTime"), true)?,
        raw: row.clone(),
        description: Some("Binance convert".into()),
        pricing: Some(Pricing {
            fiat_currency: fiat.clone(),
            fiat_value,
            fiat_rate: None,
            method: "binance_api",
            external_ref: order,
        }),
        ..Event::one(external_id, Kind::Trade, inbound, coin.clone(), quantity)
    }))
}

pub(in crate::file_import) fn optional_remark(header: &[String]) -> bool {
    header.iter().map(|h| h.trim().to_ascii_lowercase()).eq([
        "user_id",
        "utc_time",
        "account",
        "operation",
        "coin",
        "change",
        "remark",
    ]
    .map(String::from))
}
