//! Bitvavo, Rust only: the signed REST API (`api.bitvavo.com/v2`) and the
//! transaction-history CSV export share one mapping, so a transaction in
//! both gets the same record and id (`bitvavo:<transactionId>`). Reads
//! `/account/history`, every page, then `/balance?symbol=BTC`, then, when the
//! history holds a BTC deposit or withdrawal, `/depositHistory` and
//! `/withdrawalHistory` for BTC, whose chain txid (and payout address) a
//! ledger row gains only on a unique correlation. Bitvavo does not reveal a
//! key's permissions; Kassiber never calls a write endpoint.
//! The wallet's asset scope decides which assets are kept
//! (docs/plan/24-crypto-assets.md); a row Kassiber cannot book exactly, and
//! every type it does not map, refuses the import by name.
//! docs/reference/bitvavo.md.
use super::*;
use assets::Scope;
use std::collections::HashMap;
use std::ops::RangeInclusive;

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "timezone",
    "quote currency",
    "received / paid amount",
    "transaction id",
]];

mod export;

const PROVIDER: &str = "Bitvavo";
/// `maxItems`' documented maximum.
const PAGE_SIZE: usize = 100;
/// A key Bitvavo refuses: wrong, inactive, IP-restricted or without View access.
const REFUSED: &[u16] = &[401, 403];
/// `Bitvavo-Access-Window`, Bitvavo's default (milliseconds).
const WINDOW: &str = "10000";
/// How far a trade's quote amount may sit from amount × price (± the fee):
/// Bitvavo rounds the CSV's paid/received amount to cents.
const TOLERANCE: &str = "0.01";
/// What `/balance` reports: `available` plus `inOrder` for BTC.
pub(super) const BALANCE_SCOPE: &str = "spot_available_plus_in_order";
/// Bitvavo's documented error codes (<https://docs.bitvavo.com/docs/errors/>).
const ERROR_CODES: [RangeInclusive<i64>; 4] = [101..=112, 200..=240, 300..=317, 400..=430];
const REVIEW: &str = "Kassiber imports buys and sells for fiat, swaps, deposits and withdrawals, and staking and affiliate rewards from Bitvavo; record this transaction yourself (generic ledger import) after checking it in Bitvavo.";
const SWAP_FEE: &str = "Kassiber places a swap's fee only where Bitvavo's transaction-history CSV export states it, in the quote asset of a trade; record this transaction yourself (generic ledger import).";
/// The API does not place such a fee, and every sync reads the whole history
/// again, so it would refuse the same trade on every run.
const API_SWAP_FEE: &str = "Bitvavo's API does not say whether this swap's amounts include its fee, and every sync reads the whole history again, so this wallet cannot be synced while it holds this trade. Import Bitvavo's transaction-history CSV export into it instead, which states the fee, and import a newer export for later history.";
/// A fiat trade whose cash amount fits both fee readings (a fee under two
/// cents) has no execution value Kassiber can know. Stored unpriced,
/// `journals process` would value it from the rates cache, so the sync
/// refuses it, as it does an API swap with a fee.
const API_TRADE_FEE: &str = "Bitvavo's API does not say whether this trade's cash amount includes its fee, and with a fee this small both readings fit, so Kassiber cannot know what it cost or earned; every sync reads the whole history again, so this wallet cannot be synced while it holds this trade. Import Bitvavo's transaction-history CSV export into it instead, which states the fee, and import a newer export for later history.";

pub(super) static EXCHANGE: Descriptor = Descriptor {
    kind: "bitvavo",
    provider: PROVIDER,
    reads: contract::Reads::AllAssets,
    default_url: "https://api.bitvavo.com",
    key_only: false,
    fetch,
    probe,
    skipped: Some(&[
        "fiat_only_transactions",
        "non_btc_transactions",
        "cancelled_withdrawals",
    ]),
    files: &[contract::registry::FileFormat {
        format: Format::Bitvavo,
        reads: contract::Reads::AllAssets,
        load: export::load,
    }],
    shared_ids: true,
    provider_ids: true,
    same_second_tags: true,
    after_insert: None,
    before_insert: None,
    after_sync: None,
    stored_ids: None,
};

fn fetch(client: &Client<'_>, mapper: &mut Mapper) -> Result<Option<Balance>, AppError> {
    // One fixed end for every page, so the page count cannot shift while a
    // sync reads. Without a range Bitvavo returns only recent history.
    let until = now()?.as_millis().to_string();
    let events = history(client, &until)?
        .iter()
        .map(event)
        .collect::<Result<Vec<_>, _>>()?;
    let events = unique(events)?;
    let mapped = |m: &mut Mapper| map(&events, "bitvavo_api", FeeReading::Unknown, m);
    if !client.sync {
        // Building the records also checks the precision of other assets.
        // Include that check in the preview's local Bitcoin fallback.
        mapper.map_history(|m| {
            let records = mapped(m)?;
            push(m, records)
        })?;
        return Ok(None);
    }
    let mut mapped = mapped(mapper)?;
    let balance = balance(client)?;
    // Only the user's own sync reads the funding histories; the desktop's
    // asset preview needs no txid.
    for inbound in [true, false] {
        if mapped
            .iter()
            .any(|m| m.funding.as_ref().is_some_and(|f| f.inbound == inbound))
        {
            let entries = funding(client, inbound, &until)?;
            correlate(&mut mapped, inbound, &entries);
        }
    }
    push(mapper, mapped)?;
    Ok(Some(balance))
}

/// The desktop key check: the BTC balance and one history row, the two reads
/// the sync makes. Bitvavo does not tell whether the key could also trade.
fn probe(client: &Client<'_>) -> Result<Option<bool>, AppError> {
    balance(client)?;
    let until = now()?.as_millis().to_string();
    let query = [
        ("fromDate", "0"),
        ("toDate", &until),
        ("page", "1"),
        ("maxItems", "1"),
    ];
    items(&read(client, "/account/history", &query)?)?;
    Ok(None)
}

/// `timestamp + method + path + body`, HMAC-SHA256 with the secret, as hex.
/// The path includes the base URL's own path, `/v2` and the query; a GET has
/// an empty body.
pub(super) fn signature(secret: &str, timestamp: &str, path: &str) -> String {
    hmac_sha256_hex(
        secret.as_bytes(),
        format!("{timestamp}GET{path}").as_bytes(),
    )
}

/// One signed read of `/v2{endpoint}?{query}`, as JSON.
fn read(client: &Client<'_>, endpoint: &str, query: &[(&str, &str)]) -> Result<Py, AppError> {
    let encoded: Vec<String> = query
        .iter()
        .map(|(key, value)| format!("{key}={}", bitpanda::escape(value)))
        .collect();
    let target = match encoded.is_empty() {
        true => format!("/v2{endpoint}"),
        false => format!("/v2{endpoint}?{}", encoded.join("&")),
    };
    let url = format!("{}{target}", client.base);
    let rest = client
        .base
        .split_once("://")
        .map_or(client.base, |(_, rest)| rest);
    let signed = format!("{}{target}", rest.find('/').map_or("", |at| &rest[at..]));
    client.page(
        || {
            client.signed_response(&url, REFUSED, || {
                let timestamp = now()?.as_millis().to_string();
                Ok(vec![
                    ("Accept", "application/json".to_owned()),
                    ("Bitvavo-Access-Key", client.key.to_owned()),
                    (
                        "Bitvavo-Access-Signature",
                        signature(client.secret, &timestamp, &signed),
                    ),
                    ("Bitvavo-Access-Timestamp", timestamp),
                    ("Bitvavo-Access-Window", WINDOW.to_owned()),
                ])
            })
        },
        |response| {
            let payload = json_body(&response);
            let code = payload
                .as_ref()
                .map(|p| at(p, "errorCode"))
                .unwrap_or(&Py::Null);
            if *code == Py::from(105) {
                let reset = HttpClient::exchange_reset_seconds(&response);
                return Err(client.limited().with_details(dict([
                    ("bitvavo_error_code", Py::from(105)),
                    (
                        "retry_after_seconds",
                        reset.map_or(Py::Null, |seconds| Py::Int(seconds.into())),
                    ),
                ])));
            }
            if REFUSED.contains(&response.status)
                || matches!(code, Py::Int(n) if matches!(i64::try_from(n.clone()), Ok(300..=317)))
            {
                return Err(refused(response.status, payload.unwrap_or(Py::Null)));
            }
            payload.ok_or_else(|| AppError::new("protocol_error", "Bitvavo response was not JSON"))
        },
    )
}

/// 401/403. Only Kassiber's own values reach the error: the status and a
/// documented `errorCode`, "unknown", or null; never Bitvavo's text.
fn refused(status: u16, payload: Py) -> AppError {
    let number = match at(&payload, "errorCode") {
        Py::Int(n) => i64::try_from(n.clone()).ok(),
        _ => None,
    };
    let hint = match number {
        Some(302 | 304) => "Check that the system clock is correct, then sync again.",
        Some(311) => "This key lacks View access. Create a Bitvavo API key with only View access ticked and store it in this backend.",
        Some(307) => "This key only works from the IP addresses on its whitelist; add this computer's address in Bitvavo, or create a new View-only key.",
        Some(305 | 306) => "Activate the key in Bitvavo (confirm the e-mail Bitvavo sent), then sync again.",
        _ => "Check that the key is active, allowed from this IP address, and has View access.",
    };
    AppError::new(
        "auth_error",
        format!("Bitvavo refused the API key (HTTP {status})"),
    )
    .with_hint(hint)
    .with_details(dict([
        ("http_status", Py::from(i64::from(status))),
        (
            "bitvavo_error_code",
            known_number(at(&payload, "errorCode"), &ERROR_CODES),
        ),
    ]))
}

fn protocol(message: &str) -> AppError {
    AppError::new("protocol_error", message.to_owned())
}

fn items(page: &Py) -> Result<&[Py], AppError> {
    if !matches!(page, Py::Dict(_)) {
        return Err(protocol("Bitvavo history page was not a JSON object"));
    }
    match at(page, "items") {
        Py::List(items) if items.len() <= PAGE_SIZE => Ok(items),
        Py::List(_) => Err(protocol(
            "Bitvavo history page holds more rows than requested",
        )),
        _ => Err(protocol("Bitvavo history items were not a JSON array")),
    }
}

/// Every `/account/history` row from the first transaction to `until`. The
/// page count is fixed by the first page; a page that is not the one asked
/// for, or a count that moves, fails closed.
fn history(client: &Client<'_>, until: &str) -> Result<Vec<Py>, AppError> {
    let whole = |value: &Py| match value {
        Py::Int(n) => i64::try_from(n.clone()).ok(),
        _ => None,
    };
    let (size, mut rows, mut total, mut page) = (PAGE_SIZE.to_string(), vec![], None, 1i64);
    loop {
        if page as usize > MAX_PAGES {
            return Err(limit());
        }
        let number = page.to_string();
        let query = [
            ("fromDate", "0"),
            ("toDate", until),
            ("page", &number),
            ("maxItems", &size),
        ];
        let payload = read(client, "/account/history", &query)?;
        let data = items(&payload)?;
        if whole(at(&payload, "currentPage")) != Some(page) {
            return Err(protocol("Bitvavo returned a different history page"));
        }
        let pages = whole(at(&payload, "totalPages"))
            .filter(|n| *n >= 0)
            .ok_or_else(|| protocol("Bitvavo history page has no page count"))?;
        if *total.get_or_insert(pages) != pages {
            return Err(protocol(
                "Bitvavo history changed while it was read; sync again",
            ));
        }
        if (pages == 0 && !data.is_empty()) || (pages > 1 && data.is_empty()) {
            return Err(protocol("Bitvavo history items contradict the page count"));
        }
        rows.extend(data.iter().cloned());
        if rows.len() > MAX_ROWS {
            return Err(limit());
        }
        if page >= pages {
            return Ok(rows);
        }
        page += 1;
    }
}

/// `/depositHistory` (`inbound`) or `/withdrawalHistory` for BTC up to
/// `until`, every entry: Bitvavo lists the newest first, at most
/// [`FUNDING_LIMIT`] a read, so the next read ends at the oldest time read
/// (inclusive; identical repeats collapse). Only the sync that needs it
/// reads it, after the history and the balance.
fn funding(client: &Client<'_>, inbound: bool, until: &str) -> Result<Vec<Py>, AppError> {
    let endpoint = if inbound {
        "/depositHistory"
    } else {
        "/withdrawalHistory"
    };
    let (size, mut end, mut rows) = (
        FUNDING_LIMIT.to_string(),
        until.to_owned(),
        Vec::<Py>::new(),
    );
    let mut seen = std::collections::HashSet::<String>::new();
    for _ in 0..MAX_PAGES {
        let query = [
            ("symbol", "BTC"),
            ("limit", size.as_str()),
            ("start", "0"),
            ("end", end.as_str()),
        ];
        let Py::List(page) = read(client, endpoint, &query)? else {
            return Err(protocol("Bitvavo funding history was not a JSON array"));
        };
        if page.len() > FUNDING_LIMIT {
            return Err(protocol(
                "Bitvavo funding history holds more rows than requested",
            ));
        }
        let before = rows.len();
        for row in &page {
            let text = kassiber_pyjson::dumps(row, &Default::default())
                .map_err(|e| AppError::new("internal_error", e.to_string()))?;
            if seen.insert(text) {
                rows.push(row.clone());
            }
        }
        if rows.len() > MAX_ROWS {
            return Err(limit());
        }
        if page.len() < FUNDING_LIMIT {
            return Ok(rows);
        }
        let oldest = page
            .iter()
            .filter_map(|row| millis(at(row, "timestamp")))
            .min();
        match oldest {
            Some(oldest) if rows.len() > before => end = oldest.to_string(),
            _ => {
                return Err(protocol(
                    "Bitvavo funding history repeats a full page; sync again",
                ))
            }
        }
    }
    Err(limit())
}

/// How many entries one funding-history read asks for (Bitvavo's maximum).
const FUNDING_LIMIT: usize = 1000;
/// How far a funding-history entry and its ledger row may lie apart.
const FUNDING_WINDOW_MS: i64 = 86_400_000;

/// A whole number of milliseconds.
fn millis(value: &Py) -> Option<i64> {
    match value {
        Py::Int(n) => i64::try_from(n.clone()).ok(),
        _ => None,
    }
}

/// One completed BTC funding-history entry, in whole msat.
struct Settled {
    at: i64,
    amount: i64,
    fee: i64,
    txid: String,
    address: Option<String>,
}
/// A BTC funding-history entry, read strictly: `Some(None)` for one Bitvavo
/// has not completed (another status, or none: only `completed` supplies a
/// txid), `None` for one Kassiber cannot read.
fn settled(row: &Py) -> Option<Option<Settled>> {
    match at(row, "status") {
        Py::Str(status) if kassiber_pytext::lower(&lossy(status)) == "completed" => {}
        Py::Str(_) | Py::Null => return Some(None),
        _ => return None,
    }
    let msat = |value: &Py| plain(value).and_then(|d| exact_msat(&d));
    let fee = match at(row, "fee") {
        Py::Null => Some(0),
        value => msat(value),
    }?;
    let txid = match at(row, "txId") {
        Py::Str(text) => kassiber_pytext::lower(kassiber_pytext::strip(&lossy(text))),
        _ => return None,
    };
    let hex = txid.len() == 64 && txid.bytes().all(|b| b.is_ascii_hexdigit());
    Some(Some(Settled {
        at: millis(at(row, "timestamp"))?,
        amount: msat(at(row, "amount"))?,
        fee,
        txid: hex.then_some(txid)?,
        address: address(row),
    }))
}

/// Whether a completed funding-history entry fits a ledger row: the same
/// amount (a withdrawal's with or without its fee, and the same fee), at
/// most [`FUNDING_WINDOW_MS`] apart, and no other address.
fn fits(funding: &Funding, entry: &Settled) -> bool {
    let near = entry.at.abs_diff(funding.at) <= FUNDING_WINDOW_MS.unsigned_abs();
    let other = matches!((&funding.address, &entry.address), (Some(a), Some(b)) if a != b);
    let amount = match funding.inbound {
        true => entry.amount == funding.amount,
        false => {
            entry.fee == funding.fee
                && (entry.amount == funding.amount
                    || funding.amount.checked_add(funding.fee) == Some(entry.amount))
        }
    };
    near && !other && amount
}

/// The amounts a funding-history entry of `funding` may state.
fn keys(funding: &Funding) -> Vec<i64> {
    let mut keys = vec![funding.amount];
    if let (false, Some(gross)) = (funding.inbound, funding.amount.checked_add(funding.fee)) {
        if gross != funding.amount {
            keys.push(gross);
        }
    }
    keys
}

/// Gives each BTC deposit (`inbound`) or withdrawal its chain txid, and a
/// withdrawal its address where the ledger row names none, from the one
/// completed funding-history entry that [`fits`] it while fitting no other
/// row. Anything else stays as the ledger states it; a BTC entry Kassiber
/// cannot read correlates nothing. Entries and rows are indexed by amount
/// and time, so a long history stays linear apart from equal neighbours.
fn correlate(mapped: &mut [Mapped], inbound: bool, entries: &[Py]) {
    let mut read: Vec<Settled> = vec![];
    for row in entries {
        if asset(at(row, "symbol")) != "BTC" {
            continue;
        }
        match settled(row) {
            Some(Some(entry)) => read.push(entry),
            Some(None) => {}
            None => return,
        }
    }
    read.sort_by_key(|entry| entry.at);
    let mut by_amount: HashMap<i64, Vec<usize>> = HashMap::new();
    for (index, entry) in read.iter().enumerate() {
        by_amount.entry(entry.amount).or_default().push(index);
    }
    let mut rows: Vec<usize> = (0..mapped.len())
        .filter(|&i| {
            mapped[i]
                .funding
                .as_ref()
                .is_some_and(|f| f.inbound == inbound)
        })
        .collect();
    rows.sort_by_key(|&i| mapped[i].funding.as_ref().map_or(0, |f| f.at));
    let mut rows_by_key: HashMap<i64, Vec<usize>> = HashMap::new();
    for &row in &rows {
        for key in keys(mapped[row].funding.as_ref().expect("funding row")) {
            rows_by_key.entry(key).or_default().push(row);
        }
    }
    let window = |at: i64| {
        (
            at.saturating_sub(FUNDING_WINDOW_MS),
            at.saturating_add(FUNDING_WINDOW_MS),
        )
    };
    let funding_at = |row: usize| mapped[row].funding.as_ref().map_or(0, |f| f.at);
    let mut found = vec![];
    for &row in &rows {
        let funding = mapped[row].funding.as_ref().expect("funding row");
        let (from, to) = window(funding.at);
        let mut candidates = vec![];
        for key in keys(funding) {
            let bucket = by_amount.get(&key).map_or(&[][..], Vec::as_slice);
            let first = bucket.partition_point(|&e| read[e].at < from);
            for &e in bucket[first..].iter().take_while(|&&e| read[e].at <= to) {
                if fits(funding, &read[e]) && !candidates.contains(&e) {
                    candidates.push(e);
                }
            }
            if candidates.len() > 1 {
                break;
            }
        }
        let &[entry] = candidates.as_slice() else {
            continue;
        };
        let entry = &read[entry];
        let (from, to) = window(entry.at);
        let bucket = rows_by_key
            .get(&entry.amount)
            .map_or(&[][..], Vec::as_slice);
        let first = bucket.partition_point(|&r| funding_at(r) < from);
        let rivals = bucket[first..]
            .iter()
            .take_while(|&&r| funding_at(r) <= to)
            .filter(|&&r| fits(mapped[r].funding.as_ref().expect("funding row"), entry))
            .take(2)
            .count();
        if rivals == 1 {
            found.push((row, entry.txid.clone(), entry.address.clone()));
        }
    }
    for (row, txid, address) in found {
        let record = &mut mapped[row];
        kassiber_envelope::set(&mut record.event.raw, "txid", s(txid));
        let named = record.funding.as_ref().and_then(|f| f.address.clone());
        if let (false, None, Some(address)) = (inbound, named, address) {
            kassiber_envelope::set(&mut record.event.raw, ADDRESS, s(address));
        }
    }
}

/// `/balance?symbol=BTC`: `available` plus `inOrder`, each whole msat by its
/// own digits. An empty list is a zero balance (Bitvavo lists only assets
/// above zero).
fn balance(client: &Client<'_>) -> Result<Balance, AppError> {
    let payload = read(client, "/balance", &[("symbol", "BTC")])?;
    let as_of = utc_iso(now()?.as_secs() as f64)?;
    let Py::List(rows) = &payload else {
        return Err(protocol("Bitvavo balance was not a JSON array"));
    };
    let mut btc = rows.iter().filter(|row| asset(at(row, "symbol")) == "BTC");
    let mut total: i64 = 0;
    if let Some(row) = btc.next() {
        for key in ["available", "inOrder"] {
            let value = plain(at(row, key))
                .ok_or_else(|| protocol("Bitvavo BTC balance is not a plain decimal"))?;
            let part = exact_msat(&value)
                .ok_or_else(|| protocol("Bitvavo BTC balance is finer than a millisatoshi"))?;
            total = total
                .checked_add(part)
                .ok_or_else(|| protocol("Bitvavo BTC balance is out of range"))?;
        }
    }
    if btc.next().is_some() {
        return Err(protocol("Bitvavo listed its BTC balance twice"));
    }
    Ok(Balance {
        msat: Ok(total),
        as_of,
        scope: BALANCE_SCOPE,
    })
}

/// An unsigned plain decimal JSON string, as the API writes amounts.
fn plain(value: &Py) -> Option<Decimal> {
    match value {
        Py::Str(text) => strict_decimal(text.as_str()?, false),
        _ => None,
    }
}

/// One side of a transaction: an asset code and a non-negative amount.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Leg {
    pub asset: String,
    pub amount: Decimal,
}

/// One Bitvavo transaction in the shape both sources share. `sent` and
/// `received` are what left and reached the account besides `fee`.
#[derive(Debug)]
pub(super) struct Event {
    pub id: PyStr,
    pub kind: Py,
    /// Unix milliseconds, UTC: the order transactions are stored in.
    pub at: i64,
    pub sent: Option<Leg>,
    pub received: Option<Leg>,
    pub fee: Option<Leg>,
    /// The unit price, in the quote currency.
    pub price: Option<Leg>,
    /// A withdrawal's `sent` includes its fee (the CSV export); the record
    /// keeps what left on chain and the fee apart, as the API states them.
    pub fee_included: bool,
    /// A CSV withdrawal whose status is `Canceled`: booked never, but its
    /// `withdrawal_cancelled` credit may still pair with it.
    pub cancelled: bool,
    pub raw: Py,
}

/// One `/account/history` row, read strictly.
pub(super) fn event(row: &Py) -> Result<Event, AppError> {
    if !matches!(row, Py::Dict(_)) {
        return Err(protocol("Bitvavo history row was not a JSON object"));
    }
    let id = match at(row, "transactionId") {
        Py::Str(id) if !kassiber_pytext::strip(&lossy(id)).is_empty() => id.clone(),
        _ => return Err(protocol("Bitvavo history row without a transactionId")),
    };
    let shown = shown(&Py::Str(id.clone()));
    let blank = |v: &Py| {
        matches!(v, Py::Null) || matches!(v, Py::Str(t) if t.code_points().next().is_none())
    };
    let leg = |currency: &str, amount: &str| -> Result<Option<Leg>, AppError> {
        let (code, value) = (at(row, currency), at(row, amount));
        match (blank(code), blank(value)) {
            (true, true) => Ok(None),
            (false, false) => Ok(Some(Leg {
                asset: asset(code),
                amount: plain(value).ok_or_else(|| {
                    malformed(
                        PROVIDER,
                        &shown,
                        &format!("a {amount} that is not a plain decimal"),
                    )
                })?,
            })),
            _ => Err(malformed(
                PROVIDER,
                &shown,
                &format!("{currency} and {amount} that do not come together"),
            )),
        }
    };
    let executed = match at(row, "executedAt") {
        Py::Str(text) => text
            .as_str()
            .and_then(kassiber_pytext::iso_datetime)
            .filter(|parsed| parsed.offset_us.is_some())
            .map(|parsed| parsed.utc_us()),
        _ => None,
    }
    .ok_or_else(|| malformed(PROVIDER, &shown, "an execution time without a time zone"))?;
    Ok(Event {
        id,
        kind: at(row, "type").clone(),
        // Microseconds since 0001-01-01 to Unix milliseconds.
        at: executed.div_euclid(1_000) - 719_162 * 86_400_000,
        sent: leg("sentCurrency", "sentAmount")?,
        received: leg("receivedCurrency", "receivedAmount")?,
        fee: leg("feesCurrency", "feesAmount")?,
        price: leg("priceCurrency", "priceAmount")?,
        fee_included: false,
        cancelled: false,
        raw: row.clone(),
    })
}

/// Server or file text in an error, cut short. Credentials are withheld from
/// every sync error afterwards.
fn shown(value: &Py) -> String {
    let text = match value {
        Py::Str(text) => lossy(text),
        Py::Null => "None".into(),
        other => kassiber_envelope::py_str(other),
    };
    text.chars().take(80).collect()
}

/// What a Bitvavo transaction type means: the one place that maps a type.
/// A type not listed refuses the import.
enum Kind {
    Trade {
        buy: bool,
    },
    Convert,
    Movement {
        inbound: bool,
        kind: &'static str,
    },
    /// `withdrawal_cancelled`: credits back a withdrawal that never left
    /// ([`cancellations`] pairs the two; neither books a payment).
    Cancellation,
    /// `internal_transfer` (between Bitvavo accounts) and
    /// `external_transferred_funds` (a balance brought over from LiteBit):
    /// moves the side Bitvavo fills, off chain.
    Transfer {
        description: &'static str,
    },
}
fn kind(name: &str) -> Result<Kind, &'static str> {
    Ok(match name {
        "buy" => Kind::Trade { buy: true },
        "sell" => Kind::Trade { buy: false },
        "deposit" => Kind::Movement {
            inbound: true,
            kind: "deposit",
        },
        "withdrawal" => Kind::Movement {
            inbound: false,
            kind: "withdrawal",
        },
        "staking" | "fixed_staking" => Kind::Movement {
            inbound: true,
            kind: "staking",
        },
        "affiliate" => Kind::Movement {
            inbound: true,
            kind: "income",
        },
        "convert_buy" | "convert_sell" => Kind::Convert,
        "withdrawal_cancelled" => Kind::Cancellation,
        "internal_transfer" => Kind::Transfer {
            description: "Bitvavo internal transfer",
        },
        "external_transferred_funds" => Kind::Transfer {
            description: "Bitvavo transferred funds",
        },
        _ if name.starts_with("margin_") => {
            return Err("is a margin entry; margin trading is out of scope")
        }
        "loan" => return Err("is a loan entry; lending is out of scope"),
        _ => return Err("has a type Kassiber does not map"),
    })
}

/// How a source states a trade's quote amount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FeeReading {
    /// After the fee: paid for a buy, received for a sale (the CSV export).
    AfterFee,
    /// Not documented (the API): the amounts decide, or nothing does.
    Unknown,
}

/// A trade's fiat value under a [`FeeReading`].
#[derive(Debug, PartialEq)]
pub(super) enum TradeValue {
    /// A buy's cost including the fee, a sale's proceeds net of it.
    Exact(Decimal),
    /// Both readings fit the amounts: imported without exact pricing.
    Ambiguous,
    /// The amounts fit no reading, or the proceeds are not positive.
    Mismatch,
}

/// A mapped record, and for a BTC deposit or withdrawal what the funding
/// histories correlate it by.
pub(super) struct Mapped {
    pub event: contract::Event,
    pub funding: Option<Funding>,
}
/// A BTC deposit's or withdrawal's own amounts in msat, as its ledger row
/// states them.
pub(super) struct Funding {
    pub inbound: bool,
    /// Unix milliseconds, UTC.
    pub at: i64,
    /// Received, or sent besides the fee.
    pub amount: i64,
    pub fee: i64,
    /// The ledger row's own address, if any.
    pub address: Option<String>,
}

/// Hands the mapped records to the mapper, in order.
pub(super) fn push(mapper: &mut Mapper, mapped: Vec<Mapped>) -> Result<(), AppError> {
    for record in mapped {
        mapper.push(record.event)?;
    }
    Ok(())
}

/// The same chronological, deduplicated events for every scope.
pub(super) fn unique(events: Vec<Event>) -> Result<Vec<Event>, AppError> {
    // A page boundary may repeat a transaction; a repeat must be identical.
    let mut unique: Vec<Event> = Vec::with_capacity(events.len());
    let mut index = HashMap::<String, usize>::new();
    for event in events {
        let id = lossy(&event.id);
        match index.get(&id) {
            Some(&at) if unique[at].raw == event.raw => continue,
            Some(_) => {
                return Err(protocol(&format!(
                    "Bitvavo returned transaction '{}' twice with different contents",
                    shown(&Py::Str(event.id.clone()))
                )))
            }
            None => index.insert(id, unique.len()),
        };
        unique.push(event);
    }
    // Both sources list the newest first; records are stored oldest first by
    // the millisecond time, so rows in one second keep the order they
    // happened in. The sort is stable for exact ties.
    unique.sort_by_key(|event| event.at);
    Ok(unique)
}

/// Both sources' transactions to events under the wallet's asset scope. The
/// contract's filter leaves out and counts one without an asset the scope
/// keeps, before its type is read. An admitted event must map completely.
pub(super) fn map(
    unique: &[Event],
    method: &'static str,
    reading: FeeReading,
    mapper: &mut Mapper,
) -> Result<Vec<Mapped>, AppError> {
    let scope = mapper.scope();
    let keep = format!(
        "A wallet whose asset_scope is bitcoin keeps no other crypto asset. To import both sides, run {}, then sync or import again.",
        mapper.keep_command()
    );
    let kept = |code: &str| is_bitcoin(code) || (scope == Scope::Crypto && !is_fiat(code));
    let admitted: Vec<bool> = unique
        .iter()
        .map(|event| {
            let codes: Vec<&str> = [&event.sent, &event.received, &event.fee]
                .into_iter()
                .flatten()
                .map(|leg| leg.asset.as_str())
                .collect();
            // A `Canceled` CSV debit was never counted; it only pairs.
            match event.cancelled {
                true => codes.iter().any(|code| kept(code)),
                false => mapper.admit(&codes),
            }
        })
        .collect();
    // Every amount is read exactly before a reversal can pair it away.
    for (event, _) in unique.iter().zip(&admitted).filter(|(_, kept)| **kept) {
        exact_btc(event)?;
    }
    let paired = cancellations(unique, &admitted)?;
    let mut mapped = vec![];
    for (index, event) in unique.iter().enumerate() {
        if event.cancelled {
            mapper.left_out("cancelled", 1);
        }
        if !admitted[index] {
            continue;
        }
        if paired.credits.contains(&index) {
            // The pair nets to nothing; the withdrawal is voided below.
            mapper.internal();
            continue;
        }
        if let Some(kept) = paired.withdrawals.get(&index) {
            mapper.void(concat(&["bitvavo:".into(), event.id.clone()]));
            if let Some((credit, fee)) = kept {
                let mut raw = event.raw.clone();
                kassiber_envelope::set(&mut raw, CANCELLED_BY, unique[*credit].raw.clone());
                let shaped = Shaped {
                    description: "Bitvavo withdrawal fee (withdrawal cancelled)",
                    ..row(":fee", false, fee.clone(), Decimal::zero(), "fee")
                };
                mapped.extend(records(event, vec![shaped], raw)?);
            }
            continue;
        }
        if event.cancelled {
            continue;
        }
        mapped.extend(record_for(event, method, reading, scope, &keep)?);
    }
    Ok(mapped)
}

/// Refuses a transaction with a BTC amount finer than a millisatoshi.
fn exact_btc(event: &Event) -> Result<(), AppError> {
    let inexact = [&event.sent, &event.received, &event.fee]
        .into_iter()
        .flatten()
        .any(|leg| is_bitcoin(&leg.asset) && exact_msat(&leg.amount).is_none());
    match inexact {
        false => Ok(()),
        true => Err(refusal(
            PROVIDER,
            &shown(&Py::Str(event.id.clone())),
            &shown(&event.kind),
            "has a BTC amount that is not a whole number of millisatoshi",
            "Bitvavo returned a transaction Kassiber cannot read exactly; nothing was imported.",
        )),
    }
}

/// Where a cancelled withdrawal's kept fee row holds the cancellation's own
/// ledger entry, beside the withdrawal's.
const CANCELLED_BY: &str = "_kassiber_cancelled_by";
/// How long before its `withdrawal_cancelled` credit a withdrawal may lie.
const CANCEL_WINDOW_MS: i64 = 14 * 86_400_000;

/// Withdrawals Bitvavo cancelled, each paired with its credit.
#[derive(Default)]
struct Paired {
    /// The credits' indices.
    credits: std::collections::BTreeSet<usize>,
    /// Each cancelled withdrawal's index, and, when the credit returned the
    /// amount without the fee, the credit's index and the fee Bitvavo kept.
    withdrawals: std::collections::BTreeMap<usize, Option<(usize, Leg)>>,
}

/// Lowercased, stripped transaction type.
fn type_name(event: &Event) -> String {
    match &event.kind {
        Py::Str(text) => kassiber_pytext::lower(kassiber_pytext::strip(&lossy(text))),
        _ => String::new(),
    }
}

/// The ledger's own text field (`address` in the API, `Address` in the CSV).
fn address(raw: &Py) -> Option<String> {
    match either(raw, &["address", "Address"]) {
        Py::Str(text) => {
            let text = kassiber_pytext::strip(&lossy(text)).to_owned();
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

/// Pairs every admitted `withdrawal_cancelled` credit with the one earlier
/// withdrawal of its asset it returns, within [`CANCEL_WINDOW_MS`]: the
/// whole debit (amount and fee), or, when the fee was kept, the amount
/// alone; both name the same address where both name one. A credit that
/// fits no withdrawal, or several, refuses the import: Kassiber does not
/// guess which payment never left.
fn cancellations(events: &[Event], admitted: &[bool]) -> Result<Paired, AppError> {
    let mut paired = Paired::default();
    for (index, credit) in events.iter().enumerate() {
        if !admitted[index] || type_name(credit) != "withdrawal_cancelled" {
            continue;
        }
        let (id, kind) = (shown(&Py::Str(credit.id.clone())), shown(&credit.kind));
        let refused = |reason: &str| refusal(PROVIDER, &id, &kind, reason, REVIEW);
        let (Some(back), None) = (&credit.received, &credit.sent) else {
            return Err(refused("does not credit back one asset"));
        };
        if credit.fee.as_ref().is_some_and(|fee| !fee.amount.is_zero()) {
            return Err(refused("charges a fee on a cancelled withdrawal"));
        }
        if exact_msat(&back.amount).is_none() {
            return Err(refused("has an amount finer than 11 decimal places"));
        }
        let mut fits = vec![];
        // Sorted by time: only the withdrawals of the window before it.
        for (at, withdrawal) in events[..index].iter().enumerate().rev() {
            if credit.at.saturating_sub(withdrawal.at) > CANCEL_WINDOW_MS {
                break;
            }
            let (Some(sent), None) = (&withdrawal.sent, &withdrawal.received) else {
                continue;
            };
            let eligible = admitted[at]
                && !paired.withdrawals.contains_key(&at)
                && type_name(withdrawal) == "withdrawal"
                && sent.asset == back.asset
                && exact_msat(&sent.amount).is_some();
            let addresses = (address(&withdrawal.raw), address(&credit.raw));
            if !eligible || matches!(&addresses, (Some(a), Some(b)) if a != b) {
                continue;
            }
            let fee = match &withdrawal.fee {
                None => Decimal::zero(),
                Some(fee) if fee.asset == sent.asset && exact_msat(&fee.amount).is_some() => {
                    fee.amount.clone()
                }
                Some(fee) if fee.amount.is_zero() => Decimal::zero(),
                _ => continue,
            };
            // The debit: the CSV's sent amount includes the fee, the API's not.
            let (debit, principal) = match withdrawal.fee_included {
                true => (Ok(sent.amount.clone()), sent.amount.sub(&fee, &CTX)),
                false => (sent.amount.add(&fee, &CTX), Ok(sent.amount.clone())),
            };
            let (debit, principal) = (
                debit.map_err(decimal_error)?,
                principal.map_err(decimal_error)?,
            );
            if back.amount == debit {
                fits.push((at, None));
            } else if !fee.is_zero() && !withdrawal.cancelled && back.amount == principal {
                let leg = Leg {
                    asset: sent.asset.clone(),
                    amount: fee,
                };
                fits.push((at, Some((index, leg))));
            }
        }
        fits.reverse();
        match <[_; 1]>::try_from(fits) {
            Ok([(at, kept)]) => {
                paired.credits.insert(index);
                paired.withdrawals.insert(at, kept);
            }
            Err(fits) if fits.is_empty() => {
                return Err(refused(
                    "credits back no withdrawal of the same asset and amount from the 14 days before it",
                ))
            }
            Err(fits) => {
                let ids: Vec<String> = fits
                    .iter()
                    .map(|(at, _)| shown(&Py::Str(events[*at].id.clone())))
                    .collect();
                return Err(refused(&format!(
                    "fits {} withdrawals ({}); Kassiber cannot tell which one Bitvavo cancelled",
                    fits.len(),
                    ids.join(", ")
                )));
            }
        }
    }
    Ok(paired)
}

fn record_for(
    event: &Event,
    method: &'static str,
    reading: FeeReading,
    scope: Scope,
    keep: &str,
) -> Result<Vec<Mapped>, AppError> {
    let name = type_name(event);
    let (id, shown_kind) = (shown(&Py::Str(event.id.clone())), shown(&event.kind));
    let refuse = |reason: &dyn std::fmt::Display, hint: &str| {
        refusal(PROVIDER, &id, &shown_kind, reason, hint)
    };
    let legs = [&event.sent, &event.received, &event.fee];
    exact_btc(event)?;
    if let Some(leg) = legs.into_iter().flatten().find(|leg| !ticker(&leg.asset)) {
        let code = shown(&s(leg.asset.as_str()));
        return Err(refuse(
            &format!("names an asset '{code}' that is not a ticker"),
            REVIEW,
        ));
    }
    // The assets this wallet keeps: Bitcoin, and in `crypto` scope every
    // other crypto asset.
    let kept = |code: &str| is_bitcoin(code) || (scope == Scope::Crypto && !is_fiat(code));
    let mut raw = event.raw.clone();
    let mut funding = None;
    let shaped = match kind(&name) {
        Ok(Kind::Trade { buy }) => trade(event, &refuse, buy, method, reading, &kept, keep)?,
        Ok(Kind::Convert) => match (&event.sent, &event.received) {
            (Some(sent), Some(received)) if kept(&sent.asset) && kept(&received.asset) => {
                swap(event, &refuse, sent, received, None, SWAP_FEE)?
            }
            _ if scope == Scope::Bitcoin => {
                return Err(refuse(
                    &"is a Convert swap between BTC and another asset",
                    keep,
                ))
            }
            _ => return Err(refuse(&"is a Convert without two crypto assets", REVIEW)),
        },
        Ok(Kind::Movement { inbound, kind }) => {
            let shaped = movement(event, &refuse, inbound, kind, &kept)?;
            // A BTC payout's destination, as Bitvavo names it. A deposit's
            // `address` is Bitvavo's own deposit address, not the sender's.
            // Only a BTC deposit or withdrawal correlates with the funding
            // histories, which are read for BTC (never LBTC).
            let btc = shaped.leg.asset == "BTC";
            if kind == "withdrawal" && btc {
                if let Some(to) = address(&event.raw) {
                    kassiber_envelope::set(&mut raw, ADDRESS, s(to));
                }
            }
            if matches!(kind, "deposit" | "withdrawal") && btc {
                if let (Some(amount), Some(fee)) =
                    (exact_msat(&shaped.leg.amount), exact_msat(&shaped.fee))
                {
                    funding = Some(Funding {
                        inbound,
                        at: event.at,
                        amount,
                        fee,
                        address: address(&event.raw),
                    });
                }
            }
            vec![shaped]
        }
        Ok(Kind::Transfer { description }) => {
            let inbound = match (&event.received, &event.sent) {
                (Some(_), None) => true,
                (None, Some(_)) => false,
                _ => return Err(refuse(&"does not move one asset one way", REVIEW)),
            };
            let kind = if inbound { "deposit" } else { "withdrawal" };
            let shaped = movement(event, &refuse, inbound, kind, &kept)?;
            // Never on chain: no Bitcoin receipt may match it by amount.
            kassiber_envelope::set(&mut raw, "normalized_network", s("internal"));
            vec![Shaped {
                description,
                ..shaped
            }]
        }
        Ok(Kind::Cancellation) => {
            return Err(refuse(&"cancels no withdrawal Kassiber read", REVIEW))
        }
        Err(reason) => return Err(refuse(&reason, REVIEW)),
    };
    let mut mapped = records(event, shaped, raw)?;
    if let [only] = mapped.as_mut_slice() {
        only.funding = funding;
    }
    Ok(mapped)
}

/// The shared marker for a payout's destination address (WORKER contract:
/// custody vetoes a candidate whose owned output pays another script).
const ADDRESS: &str = "_kassiber_address";

/// The records of one transaction's shaped rows, each with `raw` as its
/// evidence.
fn records(event: &Event, shaped: Vec<Shaped>, raw: Py) -> Result<Vec<Mapped>, AppError> {
    let reference = concat(&["bitvavo:".into(), event.id.clone()]);
    let occurred_at: PyStr = utc_iso(event.at.div_euclid(1_000) as f64)?.into();
    let mut records = vec![];
    for row in shaped {
        // A third-asset fee is a fee-only spend of that asset.
        let (amount, fee) = match row.kind {
            "fee" => assets::fee_only(canonical(&row.leg.amount)?),
            _ => (canonical(&row.leg.amount)?, canonical(&row.fee)?),
        };
        let entry = Entry {
            provider: PROVIDER,
            external_id: concat(&[reference.clone(), row.suffix.into()]),
            occurred_at: Some(occurred_at.clone()),
            inbound: row.inbound,
            asset: row.leg.asset,
            amount,
            fee,
            kind: row.kind,
            raw: raw.clone(),
            description: (!row.description.is_empty()).then(|| row.description.into()),
            pricing: row.pricing,
        };
        let kind = match row.kind {
            "swap" => Some(contract::Kind::Swap(reference.clone())),
            _ => None,
        };
        let event = contract::Event::from_entry(entry);
        let event = match kind {
            Some(kind) => contract::Event { kind, ..event },
            None => event,
        };
        records.push(Mapped {
            event,
            funding: None,
        });
    }
    Ok(records)
}

type Refuse<'a> = dyn Fn(&dyn std::fmt::Display, &str) -> AppError + 'a;
/// A mapped row: its id suffix, direction, leg, fee, kind, pricing and
/// description (empty: the record's own, "Bitvavo <kind>").
struct Shaped {
    suffix: &'static str,
    inbound: bool,
    leg: Leg,
    fee: Decimal,
    kind: &'static str,
    pricing: Option<Pricing>,
    description: &'static str,
}
/// An unpriced [`Shaped`] row with the record's own description.
fn row(suffix: &'static str, inbound: bool, leg: Leg, fee: Decimal, kind: &'static str) -> Shaped {
    let (pricing, description) = (None, "");
    Shaped {
        suffix,
        inbound,
        leg,
        fee,
        kind,
        pricing,
        description,
    }
}

/// A buy or sell of a kept asset against a fiat currency, its quote amount
/// checked against amount × price under the source's [`FeeReading`], or a
/// trade against another crypto asset as a [`swap`]. A fee in a third crypto
/// asset is its own `fee` row.
fn trade(
    event: &Event,
    refuse: &Refuse<'_>,
    buy: bool,
    method: &'static str,
    reading: FeeReading,
    kept: &dyn Fn(&str) -> bool,
    keep: &str,
) -> Result<Vec<Shaped>, AppError> {
    let (leg, cash) = match buy {
        true => (&event.received, &event.sent),
        false => (&event.sent, &event.received),
    };
    let (Some(leg), Some(cash)) = (leg, cash) else {
        return Err(refuse(
            &"does not move an asset and its counter asset",
            REVIEW,
        ));
    };
    let not_fiat = |code: &str| {
        format!(
            "trades {} against {code}, which is not a fiat currency",
            leg.asset
        )
    };
    if is_fiat(&leg.asset) {
        let reason = format!("trades the fiat currency {} as its asset", leg.asset);
        return Err(refuse(&reason, REVIEW));
    }
    if !kept(&leg.asset) {
        // `bitcoin` scope: BTC is the other side (an altcoin bought or sold
        // for BTC), or only the fee.
        let reason = match is_bitcoin(&cash.asset) {
            true => format!(
                "trades BTC against {}, which is not a fiat currency",
                leg.asset
            ),
            false => format!(
                "pays a BTC fee on a trade between {} and {}",
                cash.asset, leg.asset
            ),
        };
        return Err(refuse(&reason, keep));
    }
    if !is_fiat(&cash.asset) {
        if !kept(&cash.asset) {
            return Err(refuse(&not_fiat(&cash.asset), keep));
        }
        let (sent, received) = if buy { (cash, leg) } else { (leg, cash) };
        let quote = (reading == FeeReading::AfterFee).then_some(cash.asset.as_str());
        let hint = if quote.is_some() {
            SWAP_FEE
        } else {
            API_SWAP_FEE
        };
        return swap(event, refuse, sent, received, quote, hint);
    }
    if leg.amount.is_zero() || cash.amount.is_zero() {
        return Err(refuse(&"has no asset amount or no cash amount", REVIEW));
    }
    let mut rows = vec![];
    let fee = match &event.fee {
        Some(fee) if fee.amount.is_zero() || fee.asset == cash.asset => fee.amount.clone(),
        Some(fee) if fee.asset != leg.asset && kept(&fee.asset) => {
            rows.push(row(":fee", false, fee.clone(), Decimal::zero(), "fee"));
            Decimal::zero()
        }
        Some(fee) => {
            let reason = format!(
                "charges its fee in {} instead of {}; Kassiber cannot place it exactly",
                fee.asset, cash.asset
            );
            let hint = match is_fiat(&fee.asset) || fee.asset == leg.asset {
                true => REVIEW,
                false => keep,
            };
            return Err(refuse(&reason, hint));
        }
        None => Decimal::zero(),
    };
    let Some(price) = event.price.as_ref().filter(|p| p.asset == cash.asset) else {
        let reason = format!("has no {} price to check its amounts against", cash.asset);
        return Err(refuse(&reason, REVIEW));
    };
    let pricing = match trade_value(&leg.amount, &price.amount, &cash.amount, &fee, buy, reading)? {
        TradeValue::Exact(value) => Pricing {
            fiat_currency: cash.asset.clone(),
            fiat_value: canonical(&value)?,
            fiat_rate: None,
            method,
            external_ref: event.id.clone(),
        },
        TradeValue::Ambiguous => {
            return Err(refuse(
                &"has a cash amount that fits its price both with and without its fee",
                API_TRADE_FEE,
            ))
        }
        TradeValue::Mismatch => {
            return Err(refuse(
                &"has a cash amount that does not match its amount, price and fee",
                REVIEW,
            ))
        }
    };
    let description = if buy { "Bitvavo buy" } else { "Bitvavo sell" };
    let kind = if buy { "buy" } else { "sell" };
    let shaped = row("", buy, leg.clone(), Decimal::zero(), kind);
    rows.insert(
        0,
        Shaped {
            pricing: Some(pricing),
            description,
            ..shaped
        },
    );
    Ok(rows)
}

/// A crypto-to-crypto trade or a Convert: two unpriced `swap` legs sharing
/// the transaction's id, a fee in a third crypto asset as its own row. A fee
/// in a traded asset is placed only in the export's trades (`quote` set):
/// their paid amount includes the quote-asset fee, their received amount is
/// net of it. The API does not say, nor does either source for a Convert.
fn swap(
    event: &Event,
    refuse: &Refuse<'_>,
    sent: &Leg,
    received: &Leg,
    quote: Option<&str>,
    hint: &str,
) -> Result<Vec<Shaped>, AppError> {
    if sent.asset == received.asset || sent.amount.is_zero() || received.amount.is_zero() {
        return Err(refuse(&"does not swap one asset for another", REVIEW));
    }
    let (mut out, mut out_fee, mut rows) = (sent.amount.clone(), Decimal::zero(), vec![]);
    match &event.fee {
        Some(fee) if fee.amount.is_zero() => {}
        Some(fee) if quote == Some(sent.asset.as_str()) && fee.asset == sent.asset => {
            out = net_of_fee(&sent.amount, &fee.amount, refuse)?
                .ok_or_else(|| refuse(&"has a fee as large as its amount", REVIEW))?;
            out_fee = fee.amount.clone();
        }
        Some(fee) if quote == Some(received.asset.as_str()) && fee.asset == received.asset => {}
        Some(fee)
            if fee.asset != sent.asset && fee.asset != received.asset && !is_fiat(&fee.asset) =>
        {
            rows.push(row(":fee", false, fee.clone(), Decimal::zero(), "fee"))
        }
        Some(fee) => {
            let reason = format!(
                "charges a {} fee Kassiber cannot place on a swap",
                fee.asset
            );
            return Err(refuse(&reason, hint));
        }
        None => {}
    }
    let asset = sent.asset.clone();
    let legs = [
        row(":out", false, Leg { asset, amount: out }, out_fee, "swap"),
        row(":in", true, received.clone(), Decimal::zero(), "swap"),
    ];
    rows.splice(0..0, legs);
    Ok(rows)
}

/// `amount - fee` in the book's unit (msat for BTC, the same 10^-11 for
/// every other asset), never rounded; `None` when nothing is left.
fn net_of_fee(
    amount: &Decimal,
    fee: &Decimal,
    refuse: &Refuse<'_>,
) -> Result<Option<Decimal>, AppError> {
    let (Some(amount), Some(fee)) = (exact_msat(amount), exact_msat(fee)) else {
        return Err(refuse(
            &"has an amount finer than 11 decimal places",
            REVIEW,
        ));
    };
    (amount > fee)
        .then(|| btc_decimal(amount - fee))
        .transpose()
}

/// A trade's fiat value. The quote amount `cash` is read after the fee
/// (`AfterFee`), or, for the API, as whichever single reading fits amount ×
/// price within [`TOLERANCE`]; two fitting readings are ambiguous, none (or
/// proceeds that are not positive) a mismatch.
pub(super) fn trade_value(
    btc: &Decimal,
    price: &Decimal,
    cash: &Decimal,
    fee: &Decimal,
    buy: bool,
    reading: FeeReading,
) -> Result<TradeValue, AppError> {
    let e = decimal_error;
    let tolerance: Decimal = TOLERANCE.parse().expect("tolerance");
    // `a` with the fee added for a buy, taken off for a sale.
    let with_fee = |a: &Decimal| {
        if buy {
            a.add(fee, &CTX)
        } else {
            a.sub(fee, &CTX)
        }
        .map_err(e)
    };
    let gross = btc.mul(price, &CTX).map_err(e)?;
    let after_fee = with_fee(&gross)?;
    let fits = |expected: &Decimal| -> Result<bool, AppError> {
        let off = cash
            .sub(expected, &CTX)
            .and_then(|d| d.abs(&CTX))
            .map_err(e)?;
        Ok(!tolerance.sub(&off, &CTX).map_err(e)?.is_negative())
    };
    let value = match reading {
        FeeReading::AfterFee => fits(&after_fee)?.then(|| cash.clone()),
        FeeReading::Unknown if fee.is_zero() => fits(&gross)?.then(|| cash.clone()),
        FeeReading::Unknown => match (fits(&gross)?, fits(&after_fee)?) {
            (true, true) => return Ok(TradeValue::Ambiguous),
            (true, false) => Some(with_fee(cash)?),
            (false, true) => Some(cash.clone()),
            (false, false) => None,
        },
    };
    Ok(match value {
        Some(value) if value.is_positive() => TradeValue::Exact(value),
        _ => TradeValue::Mismatch,
    })
}

/// A deposit, withdrawal or reward of a kept asset: one leg on the side
/// `inbound` names and nothing on the other. A withdrawal's fee in its own
/// asset is stored apart. Depositing digital assets is free at Bitvavo
/// (bitvavo.com/en/fees), so a deposit's fee in its own asset is the
/// sender's network fee, which the sending wallet books: the deposit stores
/// what was credited and no fee; the ledger row keeps the figure.
fn movement(
    event: &Event,
    refuse: &Refuse<'_>,
    inbound: bool,
    kind: &'static str,
    kept: &dyn Fn(&str) -> bool,
) -> Result<Shaped, AppError> {
    let (leg, other) = match inbound {
        true => (&event.received, &event.sent),
        false => (&event.sent, &event.received),
    };
    let Some(leg) = leg.as_ref().filter(|leg| kept(&leg.asset)) else {
        return Err(refuse(&"moves BTC the other way or only as a fee", REVIEW));
    };
    if other.is_some() {
        return Err(refuse(&"moves BTC alongside another asset", REVIEW));
    }
    let fee = match &event.fee {
        None => Decimal::zero(),
        Some(fee) if fee.amount.is_zero() => Decimal::zero(),
        Some(fee) if !inbound && fee.asset == leg.asset => fee.amount.clone(),
        Some(fee) if kind == "deposit" && fee.asset == leg.asset => Decimal::zero(),
        Some(_) => return Err(refuse(&"charges a fee Kassiber cannot place", REVIEW)),
    };
    let mut amount = leg.amount.clone();
    if event.fee_included && !fee.is_zero() {
        amount = net_of_fee(&amount, &fee, refuse)?
            .ok_or_else(|| refuse(&"has a withdrawal fee as large as its amount", REVIEW))?;
    }
    if amount.is_zero() {
        return Err(refuse(&"has a zero amount", REVIEW));
    }
    let description = match kind {
        "deposit" => "Bitvavo deposit",
        "withdrawal" => "Bitvavo withdrawal",
        "staking" => "Bitvavo staking reward",
        _ => "Bitvavo affiliate reward",
    };
    let leg = Leg {
        asset: leg.asset.clone(),
        amount,
    };
    Ok(Shaped {
        description,
        ..row("", inbound, leg, fee, kind)
    })
}
