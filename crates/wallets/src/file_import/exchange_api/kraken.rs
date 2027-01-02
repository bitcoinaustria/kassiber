//! `fetch_kraken_records`: signed `TradesHistory` then `Ledgers` pages, and
//! the ledger's rows as events (docs/reference/imports.md#kraken-api): the
//! rows of one trade or Buy Crypto (`refid`) together, every other row alone.
//! A BTC row keeps the Python reference's reading in every asset scope.
use super::*;
use assets::{Class, Scope};

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "txid", "refid", "time", "type", "aclass", "asset", "amount", "fee", "balance",
]];

mod export;
mod funding;
pub(super) use funding::Funding;

pub(super) static EXCHANGE: Descriptor = Descriptor {
    kind: "kraken",
    provider: "Kraken",
    reads: contract::Reads::AllAssets,
    default_url: "https://api.kraken.com",
    key_only: false,
    fetch,
    probe,
    skipped: Some(&["fiat_only_entries", "other_asset_entries", "internal_moves"]),
    files: &[contract::registry::FileFormat {
        format: Format::Kraken,
        reads: contract::Reads::AllAssets,
        load: export::load,
    }],
    shared_ids: true,
    provider_ids: true,
    same_second_tags: false,
    after_insert: None,
    before_insert: None,
    after_sync: None,
    stored_ids: None,
};

fn fetch(client: &Client<'_>, mapper: &mut Mapper) -> Result<Option<Balance>, AppError> {
    let mut pages = 0;
    let api = Session::new(client)?;
    let trades = paginated(&api, "/0/private/TradesHistory", "trades", &mut pages)?;
    let ledgers = paginated(&api, "/0/private/Ledgers", "ledger", &mut pages)?;
    let funding = if mapper.enriches() && funded(&ledgers) {
        // Without these reads a sync still imports every row; its BTC
        // deposits and withdrawals just carry no txid to link by.
        let (funding, failed) = funding::read(&api, &mut pages);
        if let Some(note) = funding::unread(&failed) {
            mapper.notice(note);
        }
        funding
    } else {
        Funding::default()
    };
    // The reference's hint for a crypto-quoted trade sends the user to the
    // generic ledger, which refuses the other asset's leg; a sync knows the
    // wallet, so it names the scope command that imports both legs.
    mapper.map_history(|mapper| normalize(&ledgers, &trades, &funding, mapper)).map_err(|error| {
        if error.hint.as_deref() != Some(CROSS_ASSET) {
            return error;
        }
        error.with_hint(match mapper.scope() {
            Scope::Bitcoin => format!(
                "Kassiber does not book one leg of a swap as a sale or purchase. To import both legs, run {} and sync again.",
                mapper.keep_command()
            ),
            Scope::Crypto => "Kassiber did not find this trade's other leg; record the trade yourself with the generic CSV/JSON import, a swap as two rows sharing a swap_ref.".into(),
        })
    })?;
    Ok(None)
}
const CROSS_ASSET: &str =
    "Cross-asset Kraken trades need explicit user review through the generic ledger.";

/// An API sale needs evidence of positive proceeds. The order fee can
/// be a fiat equivalent of a crypto fee. Without a cash leg, zero cannot
/// establish what the customer actually received.
pub(super) fn check_sales(records: &[Py]) -> Result<(), AppError> {
    for record in records {
        if at(record, "kind") == &s("sell") && !positive(&decimal(at(record, "fiat_value"), "0")?)?
        {
            return Err(AppError::new(
                "validation",
                "Kraken sale has no confirmed positive proceeds",
            )
            .with_hint(
                "Check the trade fee against the fiat ledger and import the complete spot ledger.",
            ));
        }
    }
    Ok(())
}

/// The desktop key check: the first page of both histories the sync reads,
/// so a key without either query permission fails here. Kraken does not say
/// what else a key may do.
fn probe(client: &Client<'_>) -> Result<Option<bool>, AppError> {
    let api = Session::new(client)?;
    for path in ["/0/private/TradesHistory", "/0/private/Ledgers"] {
        let field = if path.ends_with("Ledgers") {
            "ledger"
        } else {
            "trades"
        };
        let page = post(&api, path, &[("ofs", "0")])?;
        history_rows(at(&page, "result"), field)?;
    }
    Ok(None)
}

fn history_rows<'a>(result: &'a Py, field: &str) -> Result<&'a [(Key, Py)], AppError> {
    match at(result, field) {
        Py::Dict(rows) => Ok(rows),
        _ => Err(AppError::new(
            "protocol_error",
            format!("Kraken response result.{field} was not a JSON object"),
        )),
    }
}

/// Offset-only servers may report a high-water mark on a full page,
/// then report the number of rows read plus one. At the boundary itself
/// a full page with the marker still needs a look ahead. An actual total
/// on an earlier page remains binding.
fn more_offsets(
    field: &str,
    announced: &mut Option<usize>,
    count: usize,
    seen: usize,
    page: usize,
) -> Result<bool, AppError> {
    let full_count = if field == "trades" { 150_000 } else { 250_000 };
    if announced.is_some_and(|total| total != count) {
        return Err(inconsistent(field));
    }
    let marker = announced.is_none()
        && page >= 50
        && (count == full_count || (seen >= full_count && count == seen + 1));
    if (!marker && count == seen) || (seen == page && count == 0) {
        return Ok(false);
    }
    if page == 0 || count < seen {
        return Err(inconsistent(field));
    }
    if !marker {
        *announced = Some(count);
    }
    Ok(true)
}

fn inconsistent(field: &str) -> AppError {
    AppError::new(
        "protocol_error",
        format!("Kraken returned inconsistent {field} history pages"),
    )
}

#[cfg(test)]
#[test]
fn kraken_full_boundary_pages_need_one_more_offset() {
    for (field, boundary) in [("trades", 150_000), ("ledger", 250_000)] {
        let mut total = None;
        assert!(more_offsets(field, &mut total, boundary, boundary, 50).unwrap());
        assert!(more_offsets(field, &mut total, boundary + 51, boundary + 50, 50).unwrap());
        assert!(!more_offsets(field, &mut total, boundary + 50, boundary + 50, 0).unwrap());
        assert!(!more_offsets(field, &mut total, boundary, boundary, 49).unwrap());
        assert!(!more_offsets(field, &mut Some(boundary), boundary, boundary, 50).unwrap());
    }
}

/// The current API returns count=0 (trades) or null (ledger) in cursor
/// mode. An older endpoint may ignore with_cursor and answer with its
/// offset count. Never switch back to offsets after following a cursor.
fn paginated(
    api: &Session<'_, '_>,
    path: &str,
    field: &str,
    pages: &mut usize,
) -> Result<Py, AppError> {
    let mut rows = vec![];
    let mut ids = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut cursor: Option<String> = None;
    let mut offset = 0usize;
    let mut announced = None;
    let invalid = || inconsistent(field);
    loop {
        *pages += 1;
        if *pages > MAX_PAGES {
            return Err(limit());
        }
        let start = offset.to_string();
        let mut form = vec![];
        if cursor.is_some() || rows.is_empty() {
            form.push(("with_cursor", "true"));
            if field == "trades" {
                form.push(("limit", "100"));
            }
        }
        // Kraken permits zero on the initial cursor request.
        form.push(match cursor.as_deref() {
            Some(next) => ("cursor", next),
            None => ("ofs", &start),
        });
        let payload = post(api, path, &form)?;
        let result = at(&payload, "result");
        let page = history_rows(result, field)?;
        if page.is_empty() && (cursor.is_some() || announced.is_some()) {
            return Err(invalid());
        }
        if rows.len().saturating_add(page.len()) > MAX_ROWS {
            return Err(limit());
        }
        for (id, row) in page {
            let id = key_text(id);
            if id.as_str().is_none_or(|value| value.trim().is_empty())
                || !matches!(row, Py::Dict(_))
                || !ids.insert(id.clone())
            {
                return Err(invalid());
            }
            rows.push((Key::Str(id), row.clone()));
        }
        let next = match at(result, "cursor") {
            Py::Null => &Py::Null,
            c @ Py::Dict(_) => at(c, "next"),
            _ => return Err(invalid()),
        };
        let count = match at(result, "count") {
            Py::Null => None,
            Py::Int(n) => Some(usize::try_from(n.clone()).map_err(|_| invalid())?),
            Py::Str(n) => Some(
                n.as_str()
                    .and_then(|v| v.parse::<usize>().ok())
                    .ok_or_else(invalid)?,
            ),
            _ => return Err(invalid()),
        };
        // Zero and null are cursor placeholders. A positive total binds
        // the entire walk, even if a later page returns a placeholder.
        if cursor.is_some() || !matches!(next, Py::Null) {
            if let Some(total) = count.filter(|n| *n > 0) {
                if announced.replace(total).is_some_and(|prior| prior != total) {
                    return Err(invalid());
                }
            }
            if announced.is_some_and(|total| match next {
                Py::Null => rows.len() != total,
                _ => rows.len() >= total,
            }) {
                return Err(invalid());
            }
        }
        match next {
            Py::Str(value) => {
                let value = value
                    .as_str()
                    .filter(|v| !v.trim().is_empty() && v.len() <= 4096)
                    .ok_or_else(invalid)?;
                if offset != 0 || page.is_empty() || !cursors.insert(value.to_owned()) {
                    return Err(invalid());
                }
                cursor = Some(value.to_owned());
            }
            Py::Null if cursor.is_some() => break,
            Py::Null => {
                let count = match count {
                    None if offset == 0 => break,
                    None => return Err(invalid()),
                    Some(n) => n,
                };
                if !more_offsets(field, &mut announced, count, rows.len(), page.len())? {
                    break;
                }
                offset = rows.len();
            }
            _ => return Err(invalid()),
        }
    }
    let count = Py::from(rows.len() as i64);
    Ok(dict([(
        "result",
        dict([(field, Py::Dict(rows)), ("count", count)]),
    )]))
}

/// After the first throttle, give the Starter call counter time to decay
/// between pages (two units per history read, one per funding read).
struct Session<'c, 'a> {
    client: &'c Client<'a>,
    secret: zeroize::Zeroizing<Vec<u8>>,
    limited_at: std::cell::Cell<Option<Instant>>,
}

impl<'c, 'a> Session<'c, 'a> {
    fn new(client: &'c Client<'a>) -> Result<Self, AppError> {
        Ok(Self {
            client,
            secret: decode_secret(client.secret)?,
            limited_at: std::cell::Cell::new(None),
        })
    }
}

/// A corrupted paste must fail locally. Silently dropping characters
/// can otherwise turn even a nonempty credential into an empty key.
pub(super) fn decode_secret(secret: &str) -> Result<zeroize::Zeroizing<Vec<u8>>, AppError> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    STANDARD
        .decode(secret)
        .ok()
        .filter(|bytes| !bytes.is_empty())
        .map(zeroize::Zeroizing::new)
        .ok_or_else(|| {
            AppError::new("config_error", "Kraken API secret must be base64 encoded")
                .with_hint(
                    "Paste the full private API secret shown by Kraken when the key was created.",
                )
                .with_details(dict([("reason", s("kraken_secret"))]))
        })
}

fn post(api: &Session<'_, '_>, path: &str, form: &[(&str, &str)]) -> Result<Py, AppError> {
    let client = api.client;
    if let Some(last) = api.limited_at.get() {
        let cost = if path.ends_with("Status") { 1 } else { 2 };
        let pace = Duration::from_millis(3100 * cost);
        if let Some(wait) = pace.checked_sub(last.elapsed()) {
            client.wait(wait, client.limited())?;
        }
    }
    let url = format!("{}{path}", client.base);
    let result = client.page(
        || {
            client.ordered(&url, &[], || {
                // Keep the nanosecond scale used by existing keys.
                static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
                let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
                let nanos = u64::try_from(now()?.as_nanos()).map_err(|_| limit())?;
                *last = nanos.max(last.checked_add(1).ok_or_else(limit)?);
                let nonce = last.to_string();
                let mut body = format!("nonce={nonce}");
                for (name, value) in form {
                    body.push_str(&format!("&{name}={}", funding::form_value(value)));
                }
                let digest = sha256::Hash::hash(format!("{nonce}{body}").as_bytes());
                let signature = kassiber_chain::encode_base64(&hmac_sha512(
                    &api.secret,
                    &[path.as_bytes(), digest.as_byte_array()],
                ));
                let request = HttpRequest::new("POST", &url)
                    .and_then(|r| r.header("API-Key", client.key))
                    .and_then(|r| r.header("API-Sign", &signature))
                    .and_then(|r| r.header("Content-Type", "application/x-www-form-urlencoded"))
                    .map_err(|e| e.app_error())?;
                Ok((request.body(body.into_bytes()), last))
            })
        },
        |response| {
            let payload = json_body(&response)
                .ok_or_else(|| AppError::new("protocol_error", "Kraken response was not JSON"))?;
            let errors = at(&payload, "error");
            if !truthy(errors) {
                return Ok(payload);
            }
            let error = refusal(client, errors);
            if error.code == "rate_limited" {
                api.limited_at.set(Some(Instant::now()));
            }
            Err(error)
        },
    );
    if api.limited_at.get().is_some() {
        api.limited_at.set(Some(Instant::now()));
    }
    result
}

fn refusal(client: &Client<'_>, errors: &Py) -> AppError {
    // One error string is one item, so an echoed credential stays whole.
    let items: Vec<PyStr> = match errors {
        Py::List(items) => items.iter().map(text).collect(),
        Py::Str(text) => vec![text.clone()],
        Py::Dict(items) => items.iter().map(|(k, _)| key_text(k)).collect(),
        _ => return AppError::new("protocol_error", "Kraken returned an invalid error list"),
    };
    let mut auth = None;
    let mut auth_reason = None;
    let mut limited = false;
    let mut unavailable = false;
    let mut other = false;
    let mut until = None;
    for item in &items {
        let item = lossy(item).to_ascii_lowercase();
        let (class, reason) = item.trim().split_once(':').unwrap_or(("", item.trim()));
        let reason = reason.trim();
        if reason.contains("permission") {
            auth = Some("Check the key's query permissions for trades, ledgers and funds.");
        } else if class == "eapi" && reason.starts_with("invalid nonce") {
            auth_reason = Some("invalid_nonce");
            auth = Some("Check the system clock and use a separate Kraken API key for Kassiber.");
        } else if class == "egeneral" && reason.starts_with("temporary lockout") {
            auth_reason = Some("temporary_lockout");
            auth = Some(
                "Check for expired or deleted keys and wait for Kraken's temporary lockout to end.",
            );
        } else if matches!(class, "eapi" | "eauth" | "eservice" | "")
            && (reason.starts_with("rate limit")
                || reason.starts_with("too many requests")
                || reason.starts_with("throttled"))
        {
            limited = true;
            if let Some(timestamp) = reason
                .strip_prefix("throttled")
                .and_then(|s| s.trim().strip_prefix(':'))
                .and_then(|v| v.trim().trim_matches(['[', ']']).parse::<u64>().ok())
            {
                until = Some(timestamp.max(until.unwrap_or(0)));
            }
        } else if class == "eauth" || (class == "eapi" && reason.starts_with("invalid")) {
            auth = Some("Check the Kraken API key, its secret and the account status.");
        } else if (class == "eservice"
            && (reason.starts_with("unavailable") || reason.starts_with("deadline elapsed")))
            || (class == "egeneral" && reason.starts_with("internal error"))
        {
            unavailable = true;
        } else {
            // A throttle beside a permanent error cannot be fixed by retrying.
            other = true;
        }
    }
    let mut details = dict([(
        "kraken_errors",
        Py::List(items.into_iter().map(Py::Str).collect()),
    )]);
    let error = if let Some(hint) = auth {
        if let Some(reason) = auth_reason {
            kassiber_envelope::set(&mut details, "reason", s(reason));
        }
        AppError::new("auth_error", "Kraken refused the API request").with_hint(hint)
    } else if other {
        AppError::new("protocol_error", "Kraken API returned an error")
    } else if limited {
        if let (Some(until), Ok(now)) = (until, now()) {
            let seconds = until.saturating_sub(now.as_secs()).saturating_add(1);
            kassiber_envelope::set(&mut details, "retry_after_seconds", Py::Int(seconds.into()));
        }
        client.limited()
    } else if unavailable {
        client.unavailable()
    } else {
        AppError::new("protocol_error", "Kraken API returned an error")
    };
    error.with_details(details)
}

/// `_mapping_rows(payload, *keys)`. Paging always assembles mappings, so the
/// reference's list form is unreachable here.
fn mapping_rows(payload: &Py, keys: &[&str]) -> Vec<(PyStr, Py)> {
    let mut value = payload;
    for key in keys {
        if let Some(found) = get(value, key) {
            value = found;
        }
    }
    match value {
        Py::Dict(items) => items
            .iter()
            .filter(|(_, item)| matches!(item, Py::Dict(_)))
            .map(|(key, item)| (key_text(key), item.clone()))
            .collect(),
        _ => vec![],
    }
}

/// `normalize_kraken_records(ledger_payload, trades_payload)` for every
/// asset: each event's assets are read first, and only an event the wallet's
/// scope keeps is read further, in ledger order.
pub(super) fn normalize(
    ledgers: &Py,
    trades: &Py,
    funding: &Funding,
    mapper: &mut Mapper,
) -> Result<(), AppError> {
    let mut trade_rows = mapping_rows(trades, &["result", "trades"]);
    if trade_rows.is_empty() {
        trade_rows = mapping_rows(trades, &["trades"]);
    }
    // The trade lookup is by id alone. Collect keeps the last value just
    // like dict(rows), without scanning the whole history for each ledger row.
    let by_id: BTreeMap<_, _> = trade_rows.into_iter().collect();
    let mut rows = mapping_rows(ledgers, &["result", "ledger"]);
    if rows.is_empty() {
        rows = mapping_rows(ledgers, &["ledger"]);
    }
    map_ledger(&rows, Some(&by_id), funding, mapper)
}

/// Only the API has TradesHistory. The export must prove both legs itself.
fn map_ledger(
    rows: &[(PyStr, Py)],
    trades: Option<&BTreeMap<PyStr, Py>>,
    funding: &Funding,
    mapper: &mut Mapper,
) -> Result<(), AppError> {
    // The rows of one trade or Buy Crypto share a `refid`: one event. So do
    // a deposit or withdrawal and the row that reverses it.
    let reversed = reversals(rows);
    let booked_back: BTreeSet<_> = reversed.values().copied().collect();
    let uneven = uneven_moves(rows);
    let mut moves = Moves::default();
    let mut events: Vec<Vec<usize>> = vec![];
    let mut by_refid: BTreeMap<PyStr, usize> = BTreeMap::new();
    for (index, (_, row)) in rows.iter().enumerate() {
        let refid = at(row, "refid");
        if let Some(&reversal) = reversed.get(&index) {
            events.push(vec![index, reversal]);
        } else if booked_back.contains(&index) {
            continue;
        } else if matches!(token(row).as_str(), "trade" | "spend" | "receive") && truthy(refid) {
            match by_refid.get(&text(refid)) {
                Some(&event) => events[event].push(index),
                None => {
                    by_refid.insert(text(refid), events.len());
                    events.push(vec![index]);
                }
            }
        } else {
            events.push(vec![index]);
        }
    }
    for event in &events {
        let heads: Vec<(String, Class)> = event.iter().map(|&i| head(&rows[i].1)).collect();
        // A trade is filtered by the assets it trades, never by a fee row
        // (no amount, a fee in a third asset): a BTC fee of another asset's
        // trade is booked on its own.
        let fee_row = |i: usize| event.len() > 1 && fee_only(&rows[i].1);
        let classed: Vec<(&str, Class)> = heads
            .iter()
            .zip(event)
            .filter(|(_, &i)| !fee_row(i))
            .map(|((c, k), _)| (c.as_str(), *k))
            .collect();
        let fees_only = if mapper.admit_classed(&classed) {
            false
        } else if heads
            .iter()
            .zip(event)
            .any(|((_, class), &i)| fee_row(i) && *class == Class::Bitcoin)
        {
            true
        } else {
            // Left out with its trade, a fee row's asset is counted too.
            for ((code, class), _) in heads.iter().zip(event).filter(|(_, &i)| fee_row(i)) {
                mapper.keeps(code, *class);
            }
            continue;
        };
        if reversed.contains_key(&event[0]) {
            reversal(rows, [event[0], event[1]], mapper)?;
            continue;
        }
        let legs = event
            .iter()
            .map(|&i| leg(&rows[i].0, &rows[i].1))
            .collect::<Result<Vec<_>, _>>()?;
        match legs.as_slice() {
            [leg] if uneven.contains(&event[0]) => mapper.push(unclassified(leg)?)?,
            // The CSV may contain only the second half of a reversal.
            // Never turn it into a new movement in the opposite direction.
            [leg]
                if trades.is_none()
                    && matches!(leg.token(), "deposit" | "withdrawal")
                    && (is_zero(&leg.parsed.amount)?
                        || at_least_zero(&leg.parsed.amount)? != (leg.token() == "deposit")
                        || !at_least_zero(&leg.parsed.fee)?) =>
            {
                return Err(refused(
                    "Unmatched Kraken movement or reversal".into(),
                    "Export the original movement and its reversal together.",
                ))
            }
            [leg] if trades.is_none() && matches!(leg.token(), "trade" | "spend" | "receive") => {
                return Err(refused("Incomplete Kraken trade".into(), MAPPED))
            }
            [leg] => single(
                leg,
                trades.unwrap_or(&BTreeMap::new()),
                funding,
                &mut moves,
                mapper,
            )?,
            legs => {
                let group: Vec<&Leg> = legs.iter().collect();
                let refid = text(at(group[0].row, "refid"));
                for event in trade(&refid, &group, trades, fees_only, mapper)? {
                    mapper.push(event)?;
                }
            }
        }
    }
    moves.notices(mapper);
    Ok(())
}

/// A failed or returned movement: Kraken books it, then books it back
/// (`rows[pair]`, in ledger order). Both rows are read and checked as any
/// movement is (asset, exact units, time), then stored excluded from
/// accounting, each naming the other in `raw_json._kassiber_reversed_by`:
/// the account's holdings never changed. A row an earlier sync stored
/// before Kraken reversed it learns the marker on this sync and is excluded
/// the same way (`file_import::merge`).
fn reversal(rows: &[(PyStr, Py)], pair: [usize; 2], mapper: &mut Mapper) -> Result<(), AppError> {
    let legs = pair.map(|i| leg(&rows[i].0, &rows[i].1));
    let [first, second] = legs;
    let legs = [first?, second?];
    let kind = legs[0].token().to_owned();
    // The original moves the way its type does; Kraken lists the newest
    // row first.
    let original = match at_least_zero(&legs[0].parsed.amount)? == (kind == "deposit") {
        true => 0,
        false => 1,
    };
    for (index, leg) in legs.iter().enumerate() {
        let other = lossy(&legs[1 - index].parsed.ledger_id);
        let mut parsed = leg.parsed.clone();
        parsed.raw = merged(&[], &parsed.raw, &[("_kassiber_reversed_by", s(other))]);
        mapper.push(movement(parsed, leg.code.clone(), None)?)?;
    }
    let [original, reversal] = [original, 1 - original].map(|i| lossy(&legs[i].parsed.ledger_id));
    mapper.notice(format!(
        "Kraken reversed ledger row '{original}' with '{reversal}' (a failed or returned {kind}): both are stored excluded from accounting, and a sync that stored '{original}' before is excluded now unless a custody review anchors it"
    ));
    Ok(())
}

/// The deposit and withdrawal rows a second row of the same `refid` books
/// back (a failed or returned withdrawal, as rotki reads Kraken's ledger),
/// by position: the first row's and its reversal's. Only an exact pair
/// cancels: the only two funding rows of that `refid`, of one type,
/// subtype and asset, with opposite nonzero amounts and opposite fees.
fn reversals(rows: &[(PyStr, Py)]) -> BTreeMap<usize, usize> {
    let mut by_refid: BTreeMap<PyStr, Vec<usize>> = BTreeMap::new();
    for (index, (_, row)) in rows.iter().enumerate() {
        if matches!(token(row).as_str(), "deposit" | "withdrawal") && truthy(at(row, "refid")) {
            by_refid
                .entry(text(at(row, "refid")))
                .or_default()
                .push(index);
        }
    }
    by_refid
        .values()
        .filter_map(|group| match group.as_slice() {
            [first, second] if cancels(&rows[*first].1, &rows[*second].1) => {
                Some((*first, *second))
            }
            _ => None,
        })
        .collect()
}

/// Whether `second` books `first` back exactly.
fn cancels(first: &Py, second: &Py) -> bool {
    let read = |row: &Py, key: &str| decimal(at(row, key), "0").ok().filter(|value| !nan(value));
    let opposite = |key: &str| {
        let (Some(a), Some(b)) = (read(first, key), read(second, key)) else {
            return false;
        };
        arithmetic(&a, &b, '+')
            .ok()
            .and_then(|sum| is_zero(&sum).ok())
            .unwrap_or(false)
    };
    let moved = read(first, "amount")
        .and_then(|amount| is_zero(&amount).ok())
        .is_some_and(|zero| !zero);
    token(first) == token(second)
        && ["subtype", "asset", "aclass"]
            .iter()
            .all(|key| at(first, key) == at(second, key))
        && moved
        && opposite("amount")
        && opposite("fee")
}

/// Whether the ledger has a BTC deposit or withdrawal whose `refid` the
/// funding status could name; only then does a sync read it.
fn funded(ledgers: &Py) -> bool {
    let mut rows = mapping_rows(ledgers, &["result", "ledger"]);
    if rows.is_empty() {
        rows = mapping_rows(ledgers, &["ledger"]);
    }
    rows.iter().any(|(_, row)| {
        matches!(token(row).as_str(), "deposit" | "withdrawal")
            && truthy(at(row, "refid"))
            && head(row).0 == "BTC"
    })
}

/// A row of a trade that moves no amount, only a fee: a fee in a third
/// asset (`KFEE` credits, a BTC fee). Read before the row's type, so an
/// amount that is not a number counts as moving.
fn fee_only(row: &Py) -> bool {
    let zero = |key: &str| {
        let value = at(row, key);
        truthy(value) && decimal(value, "0").is_ok_and(|v| is_zero(&v).unwrap_or(false))
    };
    zero("amount") && !zero("fee")
}

/// A ledger row's type, as the reference reads it.
fn token(row: &Py) -> String {
    let kind = at(row, "type");
    let kind = lower(&kassiber_pytext::strip_py(&if truthy(kind) {
        text(kind)
    } else {
        "".into()
    }));
    lossy(&kind)
}

/// A row's asset and class, read before anything else of it: the canonical
/// code (or the code as written when it cannot be mapped) and Kraken's own
/// class for a tokenized asset.
fn head(row: &Py) -> (String, Class) {
    let raw = at(row, "asset");
    let code = code(raw).unwrap_or_else(|| normalized(raw));
    let class = match aclass(row) {
        Some(Some(class)) => class,
        _ => assets::class(&code),
    };
    (code, class)
}

/// One ledger row that is its own event.
fn single(
    leg: &Leg,
    by_id: &BTreeMap<PyStr, Py>,
    funding: &Funding,
    moves: &mut Moves,
    mapper: &mut Mapper,
) -> Result<(), AppError> {
    let bitcoin = leg.class == Class::Bitcoin;
    match leg.token() {
        token @ ("deposit" | "withdrawal") => {
            let proof = (leg.code == "BTC")
                .then(|| funding.proof(leg.row, token == "deposit", &leg.parsed.amount))
                .flatten();
            mapper.push(movement(leg.parsed.clone(), leg.code.clone(), proof)?)
        }
        // A BTC trade row the reference reads alone, priced from its
        // `TradesHistory` row.
        "trade" if bitcoin => mapper.push(fiat_trade(leg, &[], by_id)?),
        "trade" | "spend" | "receive" => {
            if !truthy(at(leg.row, "refid")) {
                return Err(refused(
                    format!("Kraken {} row '{}' has no refid", leg.token(), leg.id()),
                    "Kraken groups the legs of a trade by refid; without it the legs cannot be matched.",
                ));
            }
            let refid = text(at(leg.row, "refid"));
            for event in trade(&refid, &[leg], Some(by_id), false, mapper)? {
                mapper.push(event)?;
            }
            Ok(())
        }
        "staking" => mapper.push(reward(leg)?),
        "earn" | "transfer" if leg.subtype == "reward" => mapper.push(reward(leg)?),
        token if own_move(token, &leg.subtype) => {
            moves.add(leg)?;
            mapper.internal();
            Ok(())
        }
        // Any other `transfer` changed the balance for a reason the row does
        // not state: an airdrop, a fork, an OTC deal, a Futures move.
        "transfer" if !is_zero(&leg.parsed.amount)? => mapper.push(unclassified(leg)?),
        "transfer" if is_zero(&leg.parsed.fee)? => {
            mapper.internal();
            Ok(())
        }
        _ if bitcoin => Err(AppError::new("validation", "")
            .with_python_message(concat(&[
                "Kraken BTC ledger row '".into(),
                leg.parsed.ledger_id.clone(),
                "' has unsupported type '".into(),
                leg.parsed.kind.clone(),
                "'".into(),
            ]))
            .with_hint(
                "Only BTC/LBTC deposits, withdrawals, and fiat-quoted trades are imported automatically.",
            )),
        other => {
            let subtype = if leg.subtype.is_empty() {
                String::new()
            } else {
                format!(" (subtype '{}')", leg.subtype)
            };
            Err(refused(
                format!(
                    "Kraken ledger row '{}' has unsupported type '{other}'{subtype}",
                    leg.id()
                ),
                MAPPED,
            ))
        }
    }
}

/// One ledger row's common fields, read in the reference's order so a bad
/// value reports the same error first.
#[derive(Clone)]
struct Parsed {
    ledger_id: PyStr,
    kind: PyStr,
    amount: PriceNumber,
    fee: PriceNumber,
    occurred_at: Option<PyStr>,
    external_id: PyStr,
    raw: Py,
}
fn parse(ledger_id: &PyStr, row: &Py) -> Result<Parsed, AppError> {
    let kind = at(row, "type");
    let kind = lower(&kassiber_pytext::strip_py(&if truthy(kind) {
        text(kind)
    } else {
        "".into()
    }));
    let amount = decimal(at(row, "amount"), "0")?;
    let fee = decimal(at(row, "fee"), "0")?;
    let occurred_at = epoch(at(row, "time"), false)?;
    Ok(Parsed {
        external_id: concat(&["kraken:".into(), ledger_id.clone()]),
        raw: merged(&[("ledger_id", Py::Str(ledger_id.clone()))], row, &[]),
        ledger_id: ledger_id.clone(),
        kind,
        amount,
        fee,
        occurred_at,
    })
}

/// Kraken's own asset class (`aclass`): `Some(None)` for a currency (crypto
/// or fiat, told apart by code), `Some(Some(Excluded))` for a tokenized
/// asset such as an xStock, `None` for a class Kassiber does not know.
fn aclass(row: &Py) -> Option<Option<assets::Class>> {
    let class = at(row, "aclass");
    if !truthy(class) {
        return Some(None);
    }
    match lossy(&text(class)).as_str() {
        "currency" => Some(None),
        "tokenized_asset" => Some(Some(assets::Class::Excluded)),
        _ => None,
    }
}

/// A deposit or withdrawal: wallet movement, unpriced. A BTC one Kraken's
/// funding status names on chain keeps that txid in `raw_json.txid`; one it
/// lists as Lightning says so in `raw_json.normalized_network`.
fn movement(
    parsed: Parsed,
    currency: String,
    proof: Option<funding::Proof>,
) -> Result<Event, AppError> {
    let inbound = at_least_zero(&parsed.amount)?;
    let raw = match proof {
        Some(funding::Proof::Txid(txid)) => merged(&[], &parsed.raw, &[("txid", s(txid))]),
        Some(funding::Proof::Lightning) => {
            merged(&[], &parsed.raw, &[("normalized_network", s("lightning"))])
        }
        None => parsed.raw,
    };
    emit(Entry {
        provider: "Kraken",
        external_id: parsed.external_id,
        occurred_at: parsed.occurred_at,
        inbound,
        asset: currency,
        amount: parsed.amount,
        fee: parsed.fee,
        kind: if inbound { "deposit" } else { "withdrawal" },
        raw,
        description: None,
        pricing: None,
    })
}

/// Verify the order-book pair even when the ledger supplies the cash amount.
fn fiat_trade(leg: &Leg, cash: &[&Leg], by_id: &BTreeMap<PyStr, Py>) -> Result<Event, AppError> {
    let currency = leg.code.clone();
    let Parsed {
        ledger_id,
        amount,
        fee,
        occurred_at,
        external_id,
        raw,
        ..
    } = leg.parsed.clone();
    let refid = at(leg.row, "refid");
    let refid = truthy(refid).then(|| text(refid));
    let wanted = refid.clone().unwrap_or_else(|| "".into());
    let trade = by_id.get(&wanted).filter(|trade| truthy(trade));
    let Some(trade) = trade else {
        return Err(AppError::new("validation", "")
            .with_python_message(concat(&[
                "Kraken trade ledger row '".into(),
                ledger_id,
                "' is missing its TradesHistory row".into(),
            ]))
            .with_hint(
                "Provide both Kraken ledger and trade history so execution prices can be verified.",
            ));
    };
    let pair = at(trade, "pair");
    let pair = if truthy(pair) {
        lossy(&text(pair))
    } else {
        String::new()
    };
    let Some(fiat_currency) = quote(&pair, &currency)
        .map(|quote| fiat_code(asset(&s(quote.as_str()))))
        .filter(|code| is_fiat(code))
    else {
        let named = if is_bitcoin(&currency) {
            "BTC"
        } else {
            &currency
        };
        return Err(AppError::new("validation", "")
            .with_python_message(concat(&[
                format!("Kraken {named} trade '").into(),
                ledger_id,
                "' is not fiat-quoted".into(),
            ]))
            .with_hint(CROSS_ASSET));
    };
    // The trade fee is quoted in fiat even if paid in crypto. Only the
    // ledger tells us how much fiat actually moved, just as in the CSV.
    if !cash.is_empty() {
        let name = lossy(&wanted);
        let mut event = cash_trade(&name, leg, cash, "kraken_api")?;
        if !event
            .pricing
            .as_ref()
            .is_some_and(|p| p.fiat_currency == fiat_currency)
        {
            return Err(refused(
                format!("Kraken trade '{name}' has conflicting quote currencies"),
                MAPPED,
            ));
        }
        event.raw = merged(&[], &event.raw, &[("trade", trade.clone())]);
        return Ok(event);
    }
    let cost = abs(decimal(at(trade, "cost"), "0")?)?;
    let trade_fee = abs(decimal(at(trade, "fee"), "0")?)?;
    let inbound = at_least_zero(&amount)?;
    let fiat_value = if inbound {
        cost.clone()
    } else {
        // This legacy API projection has no cash ledger leg. Its zero
        // represents an unresolved payout, which check_sales rejects
        // before either a preview or a sync can use the projection.
        let proceeds = arithmetic(&cost, &trade_fee, '-')?;
        if positive(&proceeds)? {
            proceeds
        } else {
            river::zero()
        }
    };
    let raw = merged(&[], &raw, &[("trade", trade.clone())]);
    // Kraken's price is cost / volume; without it, rebuild that rather
    // than divide a sell's net-of-fee proceeds.
    let price = at(trade, "price");
    let fiat_rate = if *price != Py::Null && *price != s("") {
        Some(decimal(price, "0")?)
    } else if truth(&cost) && truth(&amount) {
        Some(divide(&cost, &abs(amount.clone())?)?)
    } else {
        None
    };
    emit(Entry {
        provider: "Kraken",
        external_id,
        occurred_at,
        inbound,
        asset: currency,
        amount,
        fee,
        kind: if inbound { "buy" } else { "sell" },
        raw,
        description: None,
        pricing: Some(Pricing {
            fiat_currency,
            fiat_value,
            fiat_rate,
            method: "kraken_api",
            external_ref: refid.unwrap_or(ledger_id),
        }),
    })
}

/// The entry's event, after the exact-unit check names the ledger row.
fn emit(entry: Entry) -> Result<Event, AppError> {
    let id = entry.external_id.clone();
    let id = lossy(&id);
    exact(
        &entry,
        &format!("ledger row '{}'", id.trim_start_matches("kraken:")),
    )?;
    Ok(Event::from_entry(entry))
}

/// Kraken's own names for an asset (`/0/public/Assets`): the legacy X/Z
/// four-letter codes and the short forms its pairs use.
const ALIASES: [(&str, &str); 24] = [
    ("XXBT", "BTC"),
    ("XBT", "BTC"),
    ("XXDG", "DOGE"),
    ("XDG", "DOGE"),
    ("XETH", "ETH"),
    ("XETC", "ETC"),
    ("XLTC", "LTC"),
    ("XXLM", "XLM"),
    ("XXMR", "XMR"),
    ("XXRP", "XRP"),
    ("XZEC", "ZEC"),
    ("XREP", "REP"),
    ("XMLN", "MLN"),
    ("XICN", "ICN"),
    ("XNMC", "NMC"),
    ("XXVN", "XVN"),
    ("XDAO", "DAO"),
    ("ZEUR", "EUR"),
    ("ZUSD", "USD"),
    ("ZGBP", "GBP"),
    ("ZCAD", "CAD"),
    ("ZJPY", "JPY"),
    ("ZAUD", "AUD"),
    ("ZCHF", "CHF"),
];
/// Kraken's balance suffixes: staked (`.S`), opt-in rewards (`.M`),
/// flexible (`.F`), bonded (`.B`), parachain (`.P`) and held (`.HOLD`). The
/// balance is still the base asset.
const SUFFIXES: [&str; 6] = ["S", "M", "F", "B", "P", "HOLD"];
/// Bonded staking balances that carry their bonding days in the code.
const BONDED: [(&str, &str); 7] = [
    ("ATOM21", "ATOM"),
    ("DOT28", "DOT"),
    ("FLOW14", "FLOW"),
    ("KAVA21", "KAVA"),
    ("KSM07", "KSM"),
    ("SCRT21", "SCRT"),
    ("SOL03", "SOL"),
];

/// The canonical code of a Kraken asset, or `None` when it cannot be mapped
/// exactly: an unknown suffix, a staked code whose trailing digits might be
/// bonding days or part of the ticker, or text that is no ticker.
pub(super) fn code(value: &Py) -> Option<String> {
    let code = normalized(value);
    let (base, suffixed) = match code.split_once('.') {
        Some((base, suffix)) if SUFFIXES.contains(&suffix) => (base, true),
        Some(_) => return None,
        None => (code.as_str(), false),
    };
    let base = match BONDED.iter().find(|(bonded, _)| *bonded == base) {
        Some((_, unbonded)) if suffixed => *unbonded,
        _ if suffixed
            && base.len() > 2
            && base.bytes().rev().take(2).all(|b| b.is_ascii_digit()) =>
        {
            return None
        }
        _ => base,
    };
    let base = ALIASES
        .iter()
        .find(|(alias, _)| *alias == base)
        .map_or(base, |(_, canonical)| *canonical);
    (base == "LBTC" || ticker(base)).then(|| base.to_owned())
}

/// One ledger row in `crypto` scope.
struct Leg<'a> {
    parsed: Parsed,
    row: &'a Py,
    code: String,
    class: assets::Class,
    subtype: String,
}
impl Leg<'_> {
    fn token(&self) -> &str {
        self.parsed.kind.as_str().unwrap_or("")
    }
    fn id(&self) -> String {
        lossy(&self.parsed.ledger_id)
    }
}

fn refused(message: String, hint: &str) -> AppError {
    AppError::new("validation", message).with_hint(hint.to_owned())
}
const MAPPED: &str = "Kassiber imports Kraken deposits, withdrawals, trades, Buy Crypto (spend/receive), staking and earn rewards, transfers, and moves between your own Kraken balances; anything else needs review: record it yourself with the generic CSV/JSON import (a swap as two rows sharing a swap_ref).";

fn leg<'a>(ledger_id: &PyStr, row: &'a Py) -> Result<Leg<'a>, AppError> {
    let parsed = parse(ledger_id, row)?;
    let id = lossy(ledger_id);
    let raw = at(row, "asset");
    let Some(code) = code(raw) else {
        return Err(refused(
            format!(
                "Kraken ledger row '{id}' has asset '{}', which Kassiber cannot map exactly",
                lossy(&text(raw))
            ),
            "Kassiber maps Kraken's asset codes, including its X/Z codes and staking suffixes, without guessing; record this row yourself with the generic CSV/JSON import.",
        ));
    };
    let class = match aclass(row) {
        Some(class) => class,
        None => {
            return Err(refused(
                format!(
                    "Kraken ledger row '{id}' has asset class '{}'",
                    lossy(&text(at(row, "aclass")))
                ),
                "Kassiber imports Kraken currency balances (crypto and fiat) and leaves out tokenized assets; any other asset class is not mapped.",
            ))
        }
    }
    .unwrap_or_else(|| assets::class(&code));
    Ok(Leg {
        parsed,
        row,
        class,
        code,
        subtype: subtype(row),
    })
}

fn subtype(row: &Py) -> String {
    let subtype = at(row, "subtype");
    if truthy(subtype) {
        kassiber_pytext::lower(kassiber_pytext::strip(&lossy(&text(subtype))))
    } else {
        String::new()
    }
}

/// A staking or earn reward: income, unpriced until reviewed.
fn reward(leg: &Leg) -> Result<Event, AppError> {
    if !positive(&leg.parsed.amount)? {
        return Err(refused(
            format!(
                "Kraken reward row '{}' does not credit a positive amount",
                leg.id()
            ),
            MAPPED,
        ));
    }
    let parsed = leg.parsed.clone();
    emit(Entry {
        provider: "Kraken",
        external_id: parsed.external_id,
        occurred_at: parsed.occurred_at,
        inbound: true,
        asset: leg.code.clone(),
        amount: parsed.amount,
        fee: parsed.fee,
        kind: "income",
        raw: parsed.raw,
        description: Some("Kraken reward".into()),
        pricing: None,
    })
}

/// Kraken's own word for a transfer between two accounts of one user; the
/// other account's ledger is not read.
const ACCOUNT_TRANSFER: &str = "useraccounttransfer";

/// Whether Kraken names the row a move between the user's own balances
/// (spot, staking, earn) or accounts. Kraken files the earn moves under
/// `earn` or under `transfer`.
fn own_move(token: &str, subtype: &str) -> bool {
    match subtype {
        "allocation" | "deallocation" | "autoallocation" | "migration" => {
            matches!(token, "earn" | "transfer")
        }
        "spottostaking" | "stakingfromspot" | "stakingtospot" | "spotfromstaking"
        | ACCOUNT_TRANSFER => token == "transfer",
        _ => false,
    }
}

/// The balance an own move's asset belongs to: Kraken redeems `ETH2` one for
/// one, so staked and unstaked ETH are one.
fn balance(code: &str) -> &str {
    match code {
        "ETH2" => "ETH",
        code => code,
    }
}

/// The own moves (by position) whose `refid` shows both sides, but not the
/// same amount on each: skipping them would lose the difference.
fn uneven_moves(rows: &[(PyStr, Py)]) -> BTreeSet<usize> {
    let mut by_refid: BTreeMap<PyStr, Vec<(usize, String, PriceNumber)>> = BTreeMap::new();
    for (index, (_, row)) in rows.iter().enumerate() {
        if !truthy(at(row, "refid")) || !own_move(&token(row), &subtype(row)) {
            continue;
        }
        // A value that is no number is refused when its row is read.
        let Ok(amount) = decimal(at(row, "amount"), "0") else {
            continue;
        };
        let code = balance(&head(row).0).to_owned();
        by_refid
            .entry(text(at(row, "refid")))
            .or_default()
            .push((index, code, amount));
    }
    let balanced = |group: &[(usize, String, PriceNumber)]| -> Result<bool, AppError> {
        let mut sums = BTreeMap::new();
        let (mut incoming, mut outgoing) = (false, false);
        for (_, code, amount) in group {
            incoming |= positive(amount)?;
            outgoing |= !at_least_zero(amount)?;
            add(&mut sums, code, amount)?;
        }
        for sum in sums.values() {
            if incoming && outgoing && !is_zero(sum)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    by_refid
        .values()
        .filter(|group| !balanced(group).unwrap_or(true))
        .flat_map(|group| group.iter().map(|(index, ..)| *index))
        .collect()
}

fn add(
    sums: &mut BTreeMap<String, PriceNumber>,
    code: &str,
    amount: &PriceNumber,
) -> Result<(), AppError> {
    let sum = match sums.get(code) {
        Some(sum) => arithmetic(sum, amount, '+')?,
        None => amount.clone(),
    };
    sums.insert(code.to_owned(), sum);
    Ok(())
}

/// The net change per asset of the own moves a sync left out, so a side
/// Kraken's history does not show is named instead of dropped silently.
#[derive(Default)]
struct Moves {
    balances: BTreeMap<String, PriceNumber>,
    accounts: BTreeMap<String, PriceNumber>,
}
impl Moves {
    /// A move that costs a fee is not balance-neutral and is refused.
    fn add(&mut self, leg: &Leg) -> Result<(), AppError> {
        if !is_zero(&leg.parsed.fee)? {
            return Err(refused(
                format!(
                    "Kraken {} row '{}' charges a fee on a move between Kraken balances",
                    leg.token(),
                    leg.id()
                ),
                "Moves between your own Kraken balances and accounts are skipped only when they cost nothing.",
            ));
        }
        let sums = match leg.subtype.as_str() {
            ACCOUNT_TRANSFER => &mut self.accounts,
            _ => &mut self.balances,
        };
        add(sums, balance(&leg.code), &leg.parsed.amount)
    }

    fn notices(&self, mapper: &mut Mapper) {
        let open = |sums: &BTreeMap<String, PriceNumber>| {
            sums.iter()
                .filter(|(_, sum)| !is_zero(sum).unwrap_or(false))
                .map(|(code, sum)| match sum.exact() {
                    Ok(sum) => format!("{sum} {code}"),
                    Err(_) => code.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let accounts = open(&self.accounts);
        if !accounts.is_empty() {
            mapper.notice(format!(
                "Kraken moved funds between your own Kraken accounts (net {accounts}). Kassiber left these moves out, because the coins are still yours, but it does not read the other account: anything sold or sent from there is missing"
            ));
        }
        let balances = open(&self.balances);
        if !balances.is_empty() {
            mapper.notice(format!(
                "Kraken's ledger shows only one side of some moves between your spot, staking and earn balances (net {balances}). Kassiber left them out, so compare your Kraken balance"
            ));
        }
    }
}

/// A `transfer` whose row does not say what it was, or an own move whose two
/// sides differ: stored with its sign, never booked by it
/// (`file_import::unclassified`).
fn unclassified(leg: &Leg) -> Result<Event, AppError> {
    let parsed = leg.parsed.clone();
    emit(Entry {
        provider: "Kraken",
        external_id: parsed.external_id,
        occurred_at: parsed.occurred_at,
        inbound: at_least_zero(&parsed.amount)?,
        asset: leg.code.clone(),
        amount: parsed.amount,
        fee: parsed.fee,
        kind: crate::file_import::UNCLASSIFIED_MOVEMENT_KIND,
        raw: parsed.raw,
        description: Some("Kraken transfer".into()),
        pricing: None,
    })
}

/// The legs of one `refid`: one crypto leg against fiat (a buy or a sell),
/// two crypto legs (a swap), and fee-only rows in a third asset (`KFEE`
/// credits, for instance) as their own `fee` rows. With `fees_only` (the
/// scope keeps no traded asset, but a fee is in BTC) only the kept fee rows.
fn trade(
    refid: &PyStr,
    group: &[&Leg],
    trades: Option<&BTreeMap<PyStr, Py>>,
    fees_only: bool,
    mapper: &mut Mapper,
) -> Result<Vec<Event>, AppError> {
    let name = lossy(refid);
    let buy_crypto = |leg: &Leg| leg.token() != "trade";
    if group
        .iter()
        .any(|leg| buy_crypto(leg) != buy_crypto(group[0]))
    {
        return Err(refused(
            format!("Kraken trade '{name}' mixes trade and spend/receive rows"),
            MAPPED,
        ));
    }
    let (mut holdings, mut fees, mut cash, mut excluded) = (vec![], vec![], vec![], 0);
    for leg in group {
        if leg.class == assets::Class::Excluded {
            excluded += 1;
        } else if leg.class == assets::Class::Fiat {
            cash.push(*leg);
        } else if !is_zero(&leg.parsed.amount)? {
            holdings.push(*leg);
        } else if !is_zero(&leg.parsed.fee)? {
            fees.push(*leg);
        }
    }
    if excluded > 0 {
        // Bought or sold for fiat, it is left out (and counted); paid for
        // with crypto, the crypto side is a disposal that cannot be dropped.
        if !holdings.is_empty() {
            return Err(refused(
                format!("Kraken trade '{name}' exchanges crypto for a tokenized asset"),
                "Kassiber does not import tokenized assets, so a crypto leg against one cannot be booked; record it yourself with the generic CSV/JSON import.",
            ));
        }
        return Ok(vec![]);
    }
    if let Some(fee) = fees
        .iter()
        .find(|fee| holdings.iter().any(|leg| leg.code == fee.code))
    {
        return Err(refused(
            format!(
                "Kraken trade '{name}' has a separate fee row '{}' in a traded asset",
                fee.id()
            ),
            MAPPED,
        ));
    }
    // A `bitcoin` wallet keeps no other crypto asset: a BTC trade against
    // one is refused as the reference refuses it (the sync names the scope
    // command), and a fee row in one is left out and counted.
    if mapper.scope() == Scope::Bitcoin {
        if let Some(btc) = holdings.iter().find(|leg| leg.class == Class::Bitcoin) {
            if holdings.iter().any(|leg| leg.class != Class::Bitcoin) {
                return Err(AppError::new("validation", "")
                    .with_python_message(concat(&[
                        "Kraken BTC trade '".into(),
                        btc.parsed.ledger_id.clone(),
                        "' is not fiat-quoted".into(),
                    ]))
                    .with_hint(CROSS_ASSET));
            }
        }
        fees.retain(|leg| mapper.keeps(&leg.code, leg.class));
    }
    let mut records = match holdings.as_slice() {
        _ if fees_only => vec![],
        [] => vec![],
        [leg] if !buy_crypto(leg) && trades.is_some() => {
            vec![fiat_trade(leg, &cash, trades.expect("API trade"))?]
        }
        [leg] => vec![cash_trade(
            &name,
            leg,
            &cash,
            if trades.is_some() {
                "kraken_api"
            } else {
                "kraken_csv"
            },
        )?],
        [first, second] => swap(refid, first, second, &cash)?,
        legs => {
            return Err(refused(
                format!(
                    "Kraken trade '{name}' has {} crypto legs; a trade has one, a swap two",
                    legs.len()
                ),
                MAPPED,
            ))
        }
    };
    for leg in fees {
        let parsed = leg.parsed.clone();
        let entry = Entry {
            provider: "Kraken",
            external_id: parsed.external_id,
            occurred_at: parsed.occurred_at,
            inbound: false,
            asset: leg.code.clone(),
            amount: PriceNumber::Finite(Decimal::zero()),
            fee: parsed.fee,
            kind: "fee",
            raw: parsed.raw,
            description: Some(format!("Kraken fee for trade {name}").into()),
            pricing: None,
        };
        records.push(emit(entry)?);
    }
    Ok(records)
}

/// One crypto leg against one fiat leg moving the other way. Include the
/// cash fee in the purchase cost or subtract it from sale proceeds.
fn cash_trade(
    name: &str,
    leg: &Leg,
    cash: &[&Leg],
    method: &'static str,
) -> Result<Event, AppError> {
    let inbound = at_least_zero(&leg.parsed.amount)?;
    let moving: Vec<&&Leg> = cash
        .iter()
        .filter(|cash| !is_zero(&cash.parsed.amount).unwrap_or(true))
        .collect();
    let [counter] = moving.as_slice() else {
        return Err(refused(
            format!(
                "Kraken trade '{name}' has {} moving fiat legs; expected one",
                moving.len()
            ),
            MAPPED,
        ));
    };
    if at_least_zero(&counter.parsed.amount)? == inbound {
        return Err(refused(
            format!("Kraken trade '{name}' moves its crypto and fiat legs the same way"),
            MAPPED,
        ));
    }
    let gross = abs(counter.parsed.amount.clone())?;
    let fiat_value = if inbound {
        arithmetic(&gross, &abs(counter.parsed.fee.clone())?, '+')?
    } else {
        nonnegative(arithmetic(&gross, &abs(counter.parsed.fee.clone())?, '-')?)?
    };
    let parsed = leg.parsed.clone();
    emit(Entry {
        provider: "Kraken",
        external_id: parsed.external_id,
        occurred_at: parsed.occurred_at,
        inbound,
        asset: leg.code.clone(),
        amount: parsed.amount,
        fee: parsed.fee,
        kind: if inbound { "buy" } else { "sell" },
        raw: merged(
            &[],
            &parsed.raw,
            &[("cash_leg", counter.parsed.raw.clone())],
        ),
        description: None,
        pricing: Some(Pricing {
            fiat_currency: counter.code.clone(),
            fiat_value,
            fiat_rate: None,
            method,
            external_ref: name.into(),
        }),
    })
}

/// A crypto-to-crypto trade: two `swap` legs sharing the trade's `refid`,
/// unpriced (Kraken states no fiat value for them). Each leg keeps its own
/// fee in its own asset.
fn swap(refid: &PyStr, first: &Leg, second: &Leg, cash: &[&Leg]) -> Result<Vec<Event>, AppError> {
    let name = lossy(refid);
    for leg in cash {
        if !is_zero(&leg.parsed.amount)? || !is_zero(&leg.parsed.fee)? {
            return Err(refused(
                format!("Kraken swap '{name}' also moves fiat in row '{}'", leg.id()),
                MAPPED,
            ));
        }
    }
    let first_in = at_least_zero(&first.parsed.amount)?;
    if first_in == at_least_zero(&second.parsed.amount)? || first.code == second.code {
        return Err(refused(
            format!("Kraken swap '{name}' needs one asset out and another in"),
            MAPPED,
        ));
    }
    let reference = concat(&["kraken:".into(), refid.clone()]);
    [first, second]
        .into_iter()
        .map(|leg| {
            let parsed = leg.parsed.clone();
            let entry = Entry {
                provider: "Kraken",
                external_id: parsed.external_id,
                occurred_at: parsed.occurred_at,
                inbound: at_least_zero(&parsed.amount)?,
                asset: leg.code.clone(),
                amount: parsed.amount,
                fee: parsed.fee,
                kind: "swap",
                raw: parsed.raw,
                description: Some(format!("Kraken swap {name}").into()),
                pricing: None,
            };
            exact(&entry, &format!("ledger row '{}'", leg.id()))?;
            Ok(Event {
                kind: Kind::Swap(reference.clone()),
                ..Event::from_entry(entry)
            })
        })
        .collect()
}

/// `_kraken_quote_from_pair(pair, base_asset)`. Of the fiat suffixes, the
/// four-character `Z` forms sort first; at most one suffix per length matches.
pub(super) fn quote(pair: &str, base: &str) -> Option<String> {
    let normalized = kassiber_pytext::upper(pair).replace('/', "");
    let alias = if base == "BTC" { "XBT" } else { base };
    for candidate in [base, alias] {
        for prefix in [candidate.to_owned(), format!("X{candidate}")] {
            if let Some(rest) = normalized.strip_prefix(&prefix) {
                return (!rest.is_empty()).then(|| rest.to_owned());
            }
        }
    }
    FIAT.iter()
        .map(|code| format!("Z{code}"))
        .chain(FIAT.iter().map(|code| (*code).to_owned()))
        .find(|code| normalized.ends_with(code.as_str()))
}
