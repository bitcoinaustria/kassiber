//! `fetch_coinbase_records`: signed v2 account and transaction pages, then
//! `normalize_coinbase_records`, extended to other crypto assets
//! (docs/plan/24-crypto-assets.md).
//!
//! The accounts list names each account's currency and Coinbase's own type
//! for it (`crypto` or `fiat`). Both scopes read crypto accounts, so a
//! Bitcoin swap cannot appear to be a sale. Fiat accounts are never read: a buy or sell carries its
//! fiat value on the crypto side.
use super::*;
use crate::file_import::assets::{self, Class, Scope};
use kassiber_net::HttpUrl;
use std::collections::BTreeSet;

mod auth;
use auth::Auth;

/// Validate a pasted key before saving it, without contacting Coinbase.
pub(super) fn validate_key(base: &str, name: &str, secret: &str) -> Result<(), AppError> {
    Auth::new(base, name, secret).map(drop)
}

const TRADES: [&str; 4] = ["buy", "sell", "trade", "advanced_trade_fill"];
const MOVEMENTS: [&str; 7] = [
    "send",
    "receive",
    "exchange_deposit",
    "exchange_withdrawal",
    "pro_deposit",
    "pro_withdrawal",
    "prime_withdrawal",
];
const INCOME: [&str; 3] = ["interest", "staking_reward", "inflation_reward"];

/// One account whose transactions were read.
pub(super) struct Account {
    /// The currency code as Coinbase spells it.
    pub currency: PyStr,
    /// What Coinbase's own currency type makes it.
    pub class: Class,
    pub rows: Vec<Py>,
}

pub(super) static EXCHANGE: Descriptor = Descriptor {
    kind: "coinbase",
    provider: "Coinbase",
    reads: contract::Reads::AllAssets,
    default_url: "https://api.coinbase.com",
    key_only: false,
    fetch,
    probe,
    skipped: None,
    files: &[],
    shared_ids: true,
    provider_ids: true,
    same_second_tags: false,
    after_insert: None,
    before_insert: None,
    after_sync: None,
    stored_ids: Some(stored_ids),
};

/// Every crypto account's transactions, in every asset scope; the scope only
/// filters which are kept. Fiat accounts are never read (a buy or sell
/// carries its fiat value on the crypto side), and an account in an asset
/// no scope keeps is counted, not read.
fn fetch(client: &Client<'_>, mapper: &mut Mapper) -> Result<Option<Balance>, AppError> {
    let mut budget = Budget::default();
    let auth = Auth::new(client.base, client.key, client.secret)?;
    let accounts = paginated(client, &auth, "/v2/accounts", &mut budget)?;
    let mut read = vec![];
    let mut excluded = vec![];
    for account in &accounts {
        let currency = at(account, "currency");
        let code = match currency {
            Py::Dict(_) => at(currency, "code"),
            other => other,
        };
        let canonical = asset(code);
        let class = account_class(currency, &canonical);
        if canonical.is_empty() {
            return Err(AppError::new(
                "protocol_error",
                "Coinbase listed an account without a currency",
            ));
        }
        if matches!(class, Class::Fiat | Class::Excluded) {
            excluded.push((canonical, class));
            continue;
        }
        let Some(Py::Str(id)) = get(account, "id").filter(|value| truthy(value)) else {
            return Err(AppError::new(
                "protocol_error",
                format!("Coinbase listed an account in {canonical} without an id"),
            ));
        };
        let path = format!(
            "/v2/accounts/{}/transactions",
            quote(id)?.replace('/', "%2F")
        );
        let rows = paginated(client, &auth, &path, &mut budget)?;
        // str(item.get("currency") or ...): the code was truthy to get here.
        read.push(Account {
            currency: text(code),
            class,
            rows,
        });
    }
    mapper.map_history(|mapper| {
        for (code, class) in &excluded {
            mapper.admit_classed(&[(code, *class)]);
        }
        map(&read, mapper)
    })?;
    Ok(None)
}

/// Gives a deposit or withdrawal the id an earlier build stored it under in
/// this wallet. Builds before 2026-12-01 keyed a movement naming
/// `network.hash` by that hash; this one keys every row `coinbase:<id>`, so
/// a re-sync would otherwise store the same movement twice. It runs inside
/// the sync's write reservation. A stored row counts when it is active, its
/// own provider row has the same Coinbase id and its id is that row's hash
/// (copies the owner imported as corrections share that id); failing that,
/// a "Reset book data" reservation of this wallet under the record's hash
/// keeps the reset's decisions bound. The stored row is never rewritten,
/// and the ordinary re-sync rules then match it or report it changed.
///
/// A movement an earlier build stored before Coinbase completed it is
/// refreshed by the ordinary re-sync (`settled_since`); one a reviewed
/// custody component anchors keeps its stored evidence, stays held, and is
/// named in the envelope's `coinbase_repair_kept`.
fn stored_ids(
    conn: &Connection,
    wallet: &str,
    records: &mut [Record],
) -> Result<Option<(&'static str, Py)>, AppError> {
    let mut live = conn
        .prepare(
            "SELECT DISTINCT external_id FROM transactions
             WHERE wallet_id=?1 AND direction=?2 AND asset=?3 AND excluded=0
               AND external_id IS NOT NULL AND external_id!=?4 AND json_valid(raw_json)
               AND json_extract(raw_json,'$.id')=?5
               AND json_type(raw_json,'$.network')='object'
               AND lower(trim(external_id))=lower(trim(json_extract(raw_json,'$.network.hash')))",
        )
        .map_err(database_error)?;
    let mut reviewed = conn
        .prepare(
            "SELECT t.id FROM transactions t
             WHERE t.wallet_id=?1 AND t.external_id=?2 AND t.direction=?3 AND t.asset=?4
               AND json_valid(t.raw_json)
               AND lower(trim(coalesce(json_extract(t.raw_json,'$.status'),''))) != 'completed'
               AND EXISTS (SELECT 1 FROM custody_component_legs l
                   JOIN custody_components c ON c.id = l.component_id
                   WHERE c.state = 'active' AND t.id IN (l.transaction_id, l.anchor_transaction_id))
             ORDER BY t.id",
        )
        .map_err(database_error)?;
    let mut kept: Vec<Py> = Vec::new();
    let reset: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='book_reset_transactions')",
            [],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    for record in records.iter_mut() {
        let raw = kassiber_pytext::loads(&string(&record.fields, "raw_json")).unwrap_or(Py::Null);
        let Py::Str(id) = at(&raw, "id") else {
            continue;
        };
        if !MOVEMENTS.contains(&kind(&raw).as_str().unwrap_or("")) {
            continue;
        }
        let current = string(&record.fields, "external_id");
        let (direction, asset) = (
            string(&record.fields, "direction"),
            string(&record.fields, "asset"),
        );
        let mut stored: Vec<String> = live
            .query_map(
                params![wallet, direction, asset, current, lossy(id)],
                |row| row.get(0),
            )
            .and_then(|rows| rows.collect())
            .map_err(database_error)?;
        let network = at(&raw, "network");
        let hash = match network {
            Py::Dict(_) => str_or_none(at(network, "hash"))
                .map(|hash| kassiber_pytext::lower(kassiber_pytext::strip(&lossy(&hash))))
                .filter(|hash| !hash.is_empty()),
            _ => None,
        };
        if let (true, true, Some(hash)) = (stored.is_empty(), reset, hash) {
            stored = conn
                .prepare_cached(
                    "SELECT DISTINCT r.external_id FROM book_reset_transactions r
                     WHERE r.wallet_id=?1 AND r.direction=?2 AND r.asset=?3 AND r.state='pending'
                       AND lower(trim(r.external_id))=?4
                       AND NOT EXISTS (SELECT 1 FROM transactions t WHERE t.id=r.transaction_id)",
                )
                .and_then(|mut statement| {
                    statement
                        .query_map(params![wallet, direction, asset, hash], |row| row.get(0))?
                        .collect()
                })
                .map_err(database_error)?;
        }
        match stored.as_slice() {
            [] => {}
            [stored] => {
                record
                    .fields
                    .insert("external_id".into(), Sql::Text(stored.clone()));
            }
            _ => {
                // Never the provider's id or hash: an error leaves the sync.
                return Err(AppError::new(
                    "validation",
                    format!(
                        "A Coinbase movement is stored under {} different chain-hash ids in this wallet",
                        stored.len()
                    ),
                )
                .with_hint("Kassiber does not pick one of several stored rows for one Coinbase transaction; exclude the extra copies (kassiber metadata records excluded set) and sync again."));
            }
        }
        let id = string(&record.fields, "external_id");
        let rows: Vec<String> = reviewed
            .query_map(params![wallet, id, direction, asset], |row| row.get(0))
            .and_then(|rows| rows.collect())
            .map_err(database_error)?;
        kept.extend(rows.into_iter().map(|row| s(row.as_str())));
    }
    Ok((!kept.is_empty()).then_some(("coinbase_repair_kept", Py::List(kept))))
}

/// Eligible wallets in `profile` holding this Coinbase movement under its
/// legacy chain-hash `external_id`, matched strictly by Coinbase's
/// account-scoped movement id (`raw_json.id`) rather than the chain hash
/// alone. Returns `(wallet_id, stored_external_id)` pairs ordered by wallet.
pub(super) fn legacy_holders(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    record: &Record,
) -> Result<Vec<(String, String)>, AppError> {
    let raw = kassiber_pytext::loads(&string(&record.fields, "raw_json")).unwrap_or(Py::Null);
    let Py::Str(id) = at(&raw, "id") else {
        return Ok(vec![]);
    };
    if !MOVEMENTS.contains(&kind(&raw).as_str().unwrap_or("")) {
        return Ok(vec![]);
    }
    let current = string(&record.fields, "external_id");
    let (direction, asset) = (
        string(&record.fields, "direction"),
        string(&record.fields, "asset"),
    );
    let mut stmt = conn
        .prepare_cached(
            "SELECT DISTINCT t.wallet_id, t.external_id FROM transactions t \
             JOIN wallets w ON w.id=t.wallet_id \
             WHERE t.profile_id=?1 AND t.direction=?2 AND t.asset=?3 \
               AND COALESCE(t.excluded,0)=0 \
               AND t.external_id IS NOT NULL AND t.external_id!=?4 AND json_valid(t.raw_json) \
               AND json_extract(t.raw_json,'$.id')=?5 \
               AND json_type(t.raw_json,'$.network')='object' \
               AND lower(trim(t.external_id))=lower(trim(json_extract(t.raw_json,'$.network.hash'))) \
               AND (t.wallet_id=?6 OR lower(trim(w.kind))='coinbase' OR t.counterparty='Coinbase') \
             ORDER BY t.wallet_id, t.external_id",
        )
        .map_err(database_error)?;
    let rows: Vec<(String, String)> = stmt
        .query_map(
            params![profile, direction, asset, current, lossy(id), wallet],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .and_then(|rows| rows.collect())
        .map_err(database_error)?;
    let mut eligible = Vec::new();
    for (holder_id, ext_id) in rows {
        if holder_id == wallet {
            eligible.push((holder_id, ext_id));
            continue;
        }
        let candidate = crate::resolve(conn, profile, &holder_id)?;
        if super::super::exchange::require_platform(
            conn,
            &candidate,
            EXCHANGE.provider,
            EXCHANGE.kind,
        )
        .is_ok()
        {
            eligible.push((holder_id, ext_id));
        }
    }
    Ok(eligible)
}

/// Whether a stored Coinbase deposit or withdrawal (`existing`, its raw
/// row) that an earlier build stored before Coinbase completed it (its
/// status other than `completed`, or none) is the movement the sync now
/// reads `completed` (`incoming`): the same Coinbase id and type. The
/// ordinary re-sync then refreshes the stored row's raw evidence and
/// includes it again if the owner excluded it while it was unsettled
/// (`file_import::merge`), unless a custody review anchors it.
pub(in crate::file_import) fn settled_since(
    existing: &serde_json::Value,
    incoming: &serde_json::Value,
) -> bool {
    let folded = |raw: &serde_json::Value, key: &str| {
        raw.get(key)
            .and_then(serde_json::Value::as_str)
            .map(|text| kassiber_pytext::lower(kassiber_pytext::strip(text)))
    };
    let movement = folded(incoming, "type").is_some_and(|kind| MOVEMENTS.contains(&kind.as_str()));
    movement
        && folded(existing, "type") == folded(incoming, "type")
        && existing.get("id").is_some_and(|id| id.is_string())
        && existing.get("id") == incoming.get("id")
        && folded(incoming, "status").as_deref() == Some("completed")
        && folded(existing, "status").as_deref() != Some("completed")
}

/// An account's class from Coinbase's own currency type: `crypto` or `fiat`,
/// and anything else (a security or other holding) excluded. BTC is always
/// Bitcoin; a currency without a type falls back to its code.
fn account_class(currency: &Py, code: &str) -> Class {
    if is_bitcoin(code) {
        return Class::Bitcoin;
    }
    let kind = match currency {
        Py::Dict(_) => str_or_none(at(currency, "type")),
        _ => None,
    };
    match kind.map(|kind| kassiber_pytext::lower(&lossy(&kind))) {
        None => assets::class(code),
        Some(kind) if kind == "crypto" => Class::Crypto,
        Some(kind) if kind == "fiat" => Class::Fiat,
        Some(_) => Class::Excluded,
    }
}

/// `normalize_coinbase_records` over `{"currency", "transactions"}` items:
/// the Bitcoin-scope mapping the Python reference vectors pin.
#[cfg(test)]
pub(super) fn records(accounts: &[(PyStr, Vec<Py>)], mapper: &mut Mapper) -> Result<(), AppError> {
    let accounts: Vec<Account> = accounts
        .iter()
        .map(|(currency, rows)| Account {
            currency: currency.clone(),
            class: assets::class(&asset(&Py::Str(currency.clone()))),
            rows: rows.clone(),
        })
        .collect();
    map(&accounts, mapper)
}

/// One kept row and its canonical asset.
struct Row<'a> {
    tx: &'a Py,
    currency: String,
}

/// The other side of a crypto-to-crypto trade, from the leg's view.
struct Leg {
    /// The `swap_ref` both legs share.
    reference: String,
    /// The other leg's asset.
    other: String,
}

/// Every read account's rows as events, in order. Swap legs are paired
/// before the scope filter: in the `bitcoin` scope only BTC rows and the rows
/// that share a trade or order with one, so another coin's trades never stop
/// a Bitcoin wallet; a BTC leg of a crypto-to-crypto trade is refused there
/// with the command that sets the `crypto` scope.
pub(super) fn map(accounts: &[Account], mapper: &mut Mapper) -> Result<(), AppError> {
    let mut rows = vec![];
    for account in accounts {
        let account_code = asset(&Py::Str(account.currency.clone()));
        for tx in account.rows.iter().filter(|tx| matches!(tx, Py::Dict(_))) {
            let amount = at(tx, "amount");
            let currency = match amount {
                Py::Dict(_) => at(amount, "currency"),
                _ => &Py::Null,
            };
            let currency = if truthy(currency) {
                asset(currency)
            } else {
                account_code.clone()
            };
            if currency.is_empty() {
                continue;
            }
            let class = if currency == account_code {
                account.class
            } else {
                assets::class(&currency)
            };
            rows.push((Row { tx, currency }, class));
        }
    }
    let scope = mapper.scope();
    let pairable: Vec<usize> = match scope {
        Scope::Crypto => (0..rows.len())
            .filter(|&i| matches!(rows[i].1, Class::Bitcoin | Class::Crypto))
            .collect(),
        Scope::Bitcoin => {
            let btc: BTreeSet<String> = rows
                .iter()
                .filter(|(_, class)| *class == Class::Bitcoin)
                .filter_map(|(row, _)| trade_key(row))
                .collect();
            (0..rows.len())
                .filter(|&i| {
                    rows[i].1 == Class::Bitcoin
                        || (rows[i].1 == Class::Crypto
                            && trade_key(&rows[i].0).is_some_and(|key| btc.contains(&key)))
                })
                .collect()
        }
    };
    // A pending convert must not become a fiat-priced sale of the one
    // side Coinbase has already marked complete. Check before pairing,
    // including the other asset in a Bitcoin-only wallet.
    let mut skipped_orders = BTreeSet::new();
    let mut by_order = BTreeMap::new();
    for &index in &pairable {
        let row = &rows[index].0;
        if let Some(complete) = order_complete(row)? {
            if let Some(key) = trade_key(row) {
                if by_order
                    .insert(key, complete)
                    .is_some_and(|other| other != complete)
                {
                    return Err(AppError::new(
                        "validation",
                        "Coinbase reported different settlement states for the same trade",
                    )
                    .with_hint("Wait for both sides of the trade to settle, then sync again."));
                }
            }
            if !complete {
                skipped_orders.insert(index);
            }
        }
    }
    let mut pairable = pairable;
    pairable.retain(|i| !skipped_orders.contains(i));
    let selected: Vec<Row> = pairable
        .iter()
        .map(|&i| Row {
            tx: rows[i].0.tx,
            currency: rows[i].0.currency.clone(),
        })
        .collect();
    let legs: BTreeMap<usize, Leg> = swaps(&selected)?
        .into_iter()
        .map(|(at, leg)| (pairable[at], leg))
        .collect();
    let mut fees = BTreeMap::new();
    let mut unsettled = 0;
    let mut cancelled = BTreeSet::new();
    for (index, (row, class)) in rows.iter().enumerate() {
        // A prior import may have booked the order, including a BTC fee
        // in a wallet that never kept the order's other asset. A final
        // cancellation must be checked even if the current fee vanished.
        if matches!(
            status(row.tx).as_deref(),
            Some("canceled" | "expired" | "failed")
        ) {
            let token = kind(row.tx);
            let token = token.as_str().unwrap_or("");
            if TRADES.contains(&token) || INCOME.contains(&token) {
                let id = text(at(row.tx, "id"));
                cancelled.insert(concat(&["coinbase:".into(), id.clone()]));
                if matches!(token, "buy" | "sell" | "trade") {
                    let reference = fee_reference(row.tx, token, &id);
                    cancelled.insert(format!("{reference}:fee").into());
                }
            }
        }
        if skipped_orders.contains(&index) {
            continue;
        }
        if !mapper.admit_classed(&[(&row.currency, *class)]) {
            // The bitcoin scope leaves another asset's buy or sell out, but a
            // fee it paid in BTC is Bitcoin activity: the same fee row the
            // crypto scope books, never dropped.
            if scope == Scope::Bitcoin && !legs.contains_key(&index) && btc_fee(row)? {
                if order_complete(row)? == Some(false) {
                    skipped_orders.insert(index);
                    continue;
                }
                if let Some(fee) = third_asset_fee(row, None, Scope::Crypto, &mut fees)? {
                    mapper.push(fee)?;
                }
            }
            continue;
        }
        let leg = legs.get(&index);
        if scope == Scope::Bitcoin {
            if let Some(leg) = leg {
                crypto_trade(row, &leg.other, &mapper.keep_command())?;
            }
        }
        let event = match leg {
            Some(leg) => Some(swap(row, leg)?),
            None => normalize(row.tx, &row.currency, &mut unsettled)?,
        };
        let Some(event) = event else {
            continue;
        };
        mapper.push(event)?;
        if let Some(fee) = third_asset_fee(row, leg, scope, &mut fees)? {
            mapper.push(fee)?;
        }
    }
    for id in cancelled {
        mapper.void(id);
    }
    let mut skipped = vec![];
    if unsettled > 0 {
        skipped.push(("unsettled_movements", Py::from(unsettled)));
    }
    if !skipped_orders.is_empty() {
        skipped.push(("unsettled_orders", Py::from(skipped_orders.len() as i64)));
    }
    if !skipped.is_empty() {
        mapper.counted(dict(skipped));
    }
    Ok(())
}

/// A cancellation can omit the entire buy or sell object. The stored
/// fee's id may use that object's lost id, but its source row still names
/// the same Coinbase transaction. Scan this profile's active fees once.
pub(super) fn cancelled_fees(
    conn: &Connection,
    profile: &str,
    voided: &[PyStr],
    mut consider: impl FnMut(String, String, Option<String>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let ids: BTreeSet<_> = voided.iter().collect();
    let mut fees = conn
        .prepare(
            "SELECT id, wallet_id, counterparty, json_extract(raw_json,'$.id') FROM transactions
         WHERE profile_id=?1 AND coalesce(excluded,0)=0 AND external_id GLOB 'coinbase:*:fee'
           AND json_valid(raw_json) AND json_type(raw_json,'$.id')='text'",
        )
        .map_err(database_error)?;
    let rows = fees
        .query_map([profile], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(database_error)?;
    for row in rows {
        let (id, wallet, counterparty, transaction) = row.map_err(database_error)?;
        if ids.contains(&PyStr::from(format!("coinbase:{transaction}"))) {
            consider(id, wallet, counterparty)?;
        }
    }
    Ok(())
}

/// Coinbase requires status on live order and reward rows. Older assembled
/// records predate that field. Movement settlement is checked separately.
fn order_complete(row: &Row<'_>) -> Result<Option<bool>, AppError> {
    let kind = kind(row.tx);
    let kind = kind.as_str().unwrap_or("");
    if !(TRADES.contains(&kind) || INCOME.contains(&kind)) || get(row.tx, "status").is_none() {
        return Ok(None);
    }
    let what = || {
        format!(
            "Coinbase {} {kind} '{}'",
            label(&row.currency),
            lossy(&text(at(row.tx, "id")))
        )
    };
    settled(row.tx, &what).map(Some)
}

/// The convert or crypto-quoted fill a row may be one leg of.
fn trade_key(row: &Row<'_>) -> Option<String> {
    match kind(row.tx).as_str().unwrap_or("") {
        "trade" => Some(format!("trade:{}", detail_text(row.tx, "trade", "id"))),
        "advanced_trade_fill" => Some(format!(
            "order:{}",
            detail_text(row.tx, "advanced_trade_fill", "order_id")
        )),
        _ => None,
    }
}

#[derive(Default)]
struct Budget {
    pages: usize,
    rows: usize,
}

/// `_coinbase_get_paginated`. Python follows any `next_uri`; here a page
/// may only continue the collection it belongs to, on the same origin.
fn paginated(
    client: &Client<'_>,
    auth: &Auth,
    collection: &str,
    budget: &mut Budget,
) -> Result<Vec<Py>, AppError> {
    let mut rows = vec![];
    let mut seen = BTreeSet::new();
    let mut next = Some(collection.to_owned());
    let mut ids = BTreeSet::new();
    while let Some(path) = next {
        budget.pages += 1;
        if budget.pages > MAX_PAGES || !seen.insert(path.clone()) {
            return Err(limit());
        }
        let (data, pagination) = page(client, auth, collection, &path)?;
        budget.rows += data.len();
        if budget.rows > MAX_ROWS {
            return Err(limit());
        }
        if data.is_empty() && *at(&pagination, "next_uri") != Py::Null {
            return Err(AppError::new(
                "protocol_error",
                "Coinbase returned an empty page with a continuation",
            ));
        }
        for row in data {
            if collection != "/v2/accounts" {
                let kind = kind(&row);
                let kind = kind.as_str().unwrap_or("");
                if (TRADES.contains(&kind) || INCOME.contains(&kind))
                    && get(&row, "status").is_none()
                {
                    return Err(AppError::new(
                        "protocol_error",
                        "Coinbase omitted a transaction's settlement status",
                    ));
                }
                if !matches!(at(&row, "id"), Py::Str(id) if id.as_str().is_some_and(|v| !v.trim().is_empty()))
                    || !matches!(at(at(&row, "amount"), "amount"), Py::Str(value) if value.as_str().is_some_and(|v| !v.trim().is_empty()))
                {
                    return Err(AppError::new(
                        "protocol_error",
                        "Coinbase returned a transaction without an id or amount",
                    ));
                }
            }
            if let Py::Str(id) = at(&row, "id") {
                if !ids.insert(id.clone()) {
                    return Err(AppError::new(
                        "protocol_error",
                        "Coinbase returned a repeated row in one collection",
                    ));
                }
            }
            rows.push(row);
        }
        next = match at(&pagination, "next_uri") {
            Py::Null => None,
            Py::Str(uri) => {
                let uri = uri
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 8192)
                    .ok_or_else(|| {
                        AppError::new("protocol_error", "Coinbase returned an invalid next page")
                    })?;
                // Some API versions return a full URL. Only the exact
                // configured prefix may be removed. page_url checks the rest.
                Some(uri.strip_prefix(client.base).unwrap_or(uri).to_owned())
            }
            _ => {
                return Err(AppError::new(
                    "protocol_error",
                    "Coinbase returned an invalid next page",
                ))
            }
        };
    }
    Ok(rows)
}

/// One signed page of `collection`: its `data` rows and its `pagination`.
fn page(
    client: &Client<'_>,
    auth: &Auth,
    collection: &str,
    path: &str,
) -> Result<(Vec<Py>, Py), AppError> {
    let url = page_url(client.base, collection, path)?;
    client.page(
        || client.signed_response(&url, &[401, 403], || auth.headers(client, &url, path)),
        |response| {
            let payload = json_body(&response);
            let errors = payload.as_ref().map(|p| at(p, "errors")).unwrap_or(&Py::Null);
            if matches!(response.status, 401 | 403) {
                return Err(AppError::new("auth_error", format!("Coinbase refused the API key (HTTP {})", response.status))
                    .with_hint("Check the CDP key name and ECDSA private key, View permission, portfolio access, allowed IP addresses and the system clock.")
                    .with_details(dict([("http_status", Py::from(i64::from(response.status)))])));
            }
            if let Py::List(messages) = errors {
                if !messages.is_empty() && messages.iter().all(|m| at(m, "id") == &s("rate_limit_exceeded")) {
                    return Err(client.limited());
                }
            }
            if truthy(errors) {
                return Err(AppError::new("protocol_error", "Coinbase refused the request"));
            }
            let Some(payload @ Py::Dict(_)) = payload else {
                return Err(AppError::new("protocol_error", "Coinbase response was not a JSON object"));
            };
            let Py::List(data) = at(&payload, "data") else {
                return Err(AppError::new("protocol_error", "Coinbase response data was not a JSON array"));
            };
            let pagination = at(&payload, "pagination");
            if !matches!(pagination, Py::Null | Py::Dict(_)) || !data.iter().all(|row| matches!(row, Py::Dict(_))) {
                return Err(AppError::new("protocol_error", "Coinbase returned an invalid history page"));
            }
            Ok((data.clone(), pagination.clone()))
        }
    )
}

/// The desktop key check: the first accounts page, which needs
/// `wallet:accounts:read`. Coinbase does not say what else a key may do.
pub(super) fn probe(client: &Client<'_>) -> Result<Option<bool>, AppError> {
    let auth = Auth::new(client.base, client.key, client.secret)?;
    page(client, &auth, "/v2/accounts", "/v2/accounts")?;
    Ok(None)
}

/// `f"{base}{path}"`, refusing a path that leaves `collection` or that the
/// HTTP encoder would send differently from what was signed.
pub(super) fn page_url(base: &str, collection: &str, path: &str) -> Result<String, AppError> {
    let refused = || {
        AppError::new(
            "protocol_error",
            "Coinbase pagination left the requested history collection",
        )
    };
    let rest = path.strip_prefix(collection).ok_or_else(refused)?;
    if !(rest.is_empty() || rest.starts_with('?'))
        || !path.bytes().all(|b| b.is_ascii_graphic() && b != b'#')
    {
        return Err(refused());
    }
    let url = format!("{base}{path}");
    let parsed = HttpUrl::parse(&url).map_err(|_| refused())?;
    let prefix = HttpUrl::parse(base).map_err(|_| refused())?;
    let sent = format!(
        "{}{}",
        parsed.path(),
        parsed.query().map(|q| format!("?{q}")).unwrap_or_default()
    );
    if parsed.origin() != prefix.origin()
        || sent != format!("{}{path}", prefix.path().trim_end_matches('/'))
    {
        return Err(refused());
    }
    Ok(url)
}

/// `urllib.parse.quote(text)`: UTF-8 bytes, with `/` and `_.-~` kept.
pub(super) fn quote(text: &PyStr) -> Result<String, AppError> {
    let Some(text) = text.as_str() else {
        let (position, point) = text
            .code_points()
            .enumerate()
            .find(|(_, p)| char::from_u32(*p).is_none())
            .expect("a surrogate");
        return Err(AppError::new(
            "internal_error",
            format!(
                "'utf-8' codec can't encode character '\\u{point:04x}' in position {position}: surrogates not allowed"
            ),
        ));
    };
    let mut result = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/_.-~".contains(&b) {
            result.push(char::from(b));
        } else {
            result.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(result)
}

/// `_coinbase_money(tx, key)`.
fn money(tx: &Py, key: &str) -> Result<(PriceNumber, Option<String>), AppError> {
    let value = at(tx, key);
    if !matches!(value, Py::Dict(_)) {
        return Ok((PriceNumber::parse("0")?, None));
    }
    let amount = decimal(at(value, "amount"), "0")?;
    let currency = at(value, "currency");
    Ok((amount, truthy(currency).then(|| asset(currency))))
}

/// A row's lower-cased, stripped `type`.
fn kind(tx: &Py) -> PyStr {
    let kind = at(tx, "type");
    lower(&kassiber_pytext::strip_py(&if truthy(kind) {
        text(kind)
    } else {
        "".into()
    }))
}

/// `tx[detail][field]` as text, or empty.
fn detail_text(tx: &Py, detail: &str, field: &str) -> String {
    match at(tx, detail) {
        detail @ Py::Dict(_) => str_or_none(at(detail, field))
            .map(|value| lossy(&value))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// How messages name a row's asset: `BTC` for Bitcoin, as Python did.
fn label(currency: &str) -> &str {
    if is_bitcoin(currency) {
        "BTC"
    } else {
        currency
    }
}

/// The row's id, external id and time.
fn identity(tx: &Py, currency: &str, amount: &PriceNumber) -> (PyStr, PyStr, Option<PyStr>) {
    let occurred_at = str_or_none(either(tx, &["created_at", "createdAt"]));
    let id = at(tx, "id");
    let id = if truthy(id) { text(id) } else { "".into() };
    let external_id = if id.code_points().next().is_some() {
        concat(&["coinbase:".into(), id.clone()])
    } else {
        concat(&[
            "coinbase:".into(),
            occurred_at.clone().unwrap_or_else(|| "None".into()),
            format!(":{currency}:{}", repr(amount)).into(),
        ])
    };
    (id, external_id, occurred_at)
}

/// The crypto-to-crypto trades among the kept rows, by row index. A convert
/// (`trade`) shows up in both accounts with the same `trade.id`; one whose
/// other side is a fiat account has one leg here and stays a buy or sell. An
/// Advanced Trade fill on a crypto-quoted product shows up in both accounts
/// with the same `order_id`; an order with several fills pairs each fill's
/// legs by their shared time and fill price.
fn swaps(rows: &[Row<'_>]) -> Result<BTreeMap<usize, Leg>, AppError> {
    let mut trades: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut fills: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let (id, ..) = identity(row.tx, &row.currency, &PriceNumber::parse("0")?);
        let name =
            |what: &str| format!("Coinbase {} {what} '{}'", label(&row.currency), lossy(&id));
        match kind(row.tx).as_str().unwrap_or("") {
            "trade" => {
                let trade = detail_text(row.tx, "trade", "id");
                if trade.is_empty() {
                    return Err(AppError::new(
                        "validation",
                        format!("{} has no trade id to find its other leg", name("trade")),
                    ));
                }
                trades.entry(trade).or_default().push(index);
            }
            "advanced_trade_fill" => {
                let product = detail_text(row.tx, "advanced_trade_fill", "product_id");
                let pair = product
                    .split_once('-')
                    .map(|(base, quote)| (asset(&s(base)), asset(&s(quote))));
                let Some((base, quote)) = pair.filter(|(base, quote)| {
                    !base.is_empty() && !quote.is_empty() && [base, quote].contains(&&row.currency)
                }) else {
                    return Err(AppError::new(
                        "validation",
                        format!(
                            "{} names product '{product}', which is not a pair of its asset",
                            name("fill")
                        ),
                    ));
                };
                // Against fiat it is a buy or a sell.
                if [&base, &quote]
                    .iter()
                    .any(|code| assets::class(code) == Class::Fiat)
                {
                    continue;
                }
                let order = detail_text(row.tx, "advanced_trade_fill", "order_id");
                if order.is_empty() {
                    return Err(AppError::new(
                        "validation",
                        format!("{} has no order id to find its other leg", name("fill")),
                    ));
                }
                fills.entry(order).or_default().push(index);
            }
            _ => {}
        }
    }
    let mut legs = BTreeMap::new();
    for (trade, indexes) in trades {
        if indexes.len() > 1 {
            let name = format!("Coinbase trade '{trade}'");
            pair(
                rows,
                &indexes,
                format!("coinbase:trade:{trade}"),
                &name,
                &mut legs,
            )?;
        }
    }
    for (order, indexes) in fills {
        let name = format!("Coinbase order '{order}'");
        if indexes.len() == 2 {
            pair(
                rows,
                &indexes,
                format!("coinbase:order:{order}"),
                &name,
                &mut legs,
            )?;
            continue;
        }
        let mut by_fill: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for index in indexes {
            let tx = rows[index].tx;
            let time = str_or_none(either(tx, &["created_at", "createdAt"]))
                .map(|value| lossy(&value))
                .unwrap_or_default();
            let price = detail_text(tx, "advanced_trade_fill", "fill_price");
            by_fill.entry((time, price)).or_default().push(index);
        }
        for (fill, ((time, price), indexes)) in by_fill.into_iter().enumerate() {
            let name = format!("{name} fill at {time} for {price}");
            let reference = format!("coinbase:order:{order}:{fill}");
            if indexes.len() <= 2 {
                pair(rows, &indexes, reference, &name, &mut legs)?;
                continue;
            }
            // Several fills at one time and price: every fill keeps that
            // price, so ordered by size the n-th outgoing leg is the n-th
            // incoming leg's other side (fills of equal size are alike).
            let (mut sent, mut received) = (vec![], vec![]);
            for &index in &indexes {
                let (amount, _) = money(rows[index].tx, "amount")?;
                let PriceNumber::Finite(value) = amount else {
                    return Err(AppError::new(
                        "validation",
                        format!("{name} has a leg without an exact amount"),
                    ));
                };
                if value.is_sign_negative() {
                    sent.push((value.copy_abs(), index));
                } else {
                    received.push((value, index));
                }
            }
            if sent.len() != received.len() {
                return Err(AppError::new(
                    "validation",
                    format!(
                        "{name} has {} outgoing and {} incoming legs",
                        sent.len(),
                        received.len()
                    ),
                )
                .with_hint("Kassiber pairs a crypto-to-crypto trade only from the two legs Coinbase reports for it; check the trade in Coinbase."));
            }
            sent.sort();
            received.sort();
            for (n, ((_, out), (_, into))) in sent.iter().zip(&received).enumerate() {
                pair(
                    rows,
                    &[*out, *into],
                    format!("{reference}:{n}"),
                    &name,
                    &mut legs,
                )?;
            }
        }
    }
    Ok(legs)
}

/// In the `bitcoin` scope, refuses the BTC leg of a crypto-to-crypto trade:
/// booked alone it would be a fiat-priced sale or purchase, not the swap it
/// is; the `crypto` scope imports both legs.
fn crypto_trade(row: &Row<'_>, other: &str, keep: &str) -> Result<(), AppError> {
    let token = kind(row.tx);
    let what = match token.as_str().unwrap_or("") {
        "trade" => "convert",
        _ => "fill",
    };
    let (id, ..) = identity(row.tx, &row.currency, &PriceNumber::parse("0")?);
    Err(AppError::new(
        "validation",
        format!(
            "Coinbase {} {what} '{}' trades against {other}, which the bitcoin asset scope does not import",
            label(&row.currency),
            lossy(&id)
        ),
    )
    .with_hint(format!(
        "Kassiber does not book one leg of a swap as a sale or purchase. To import both legs, run {keep} and sync again."
    )))
}

/// Records the two legs of one crypto-to-crypto trade: one out, one in, in
/// two different assets, or the trade is refused.
fn pair(
    rows: &[Row<'_>],
    indexes: &[usize],
    reference: String,
    name: &str,
    legs: &mut BTreeMap<usize, Leg>,
) -> Result<(), AppError> {
    let hint = "Kassiber pairs a crypto-to-crypto trade only from the two legs Coinbase reports for it; check the trade in Coinbase.";
    let &[a, b] = indexes else {
        return Err(AppError::new(
            "validation",
            format!(
                "{name} needs one leg in each of two crypto accounts and has {}",
                indexes.len()
            ),
        )
        .with_hint(hint));
    };
    let sign = |index: usize| -> Result<Option<bool>, AppError> {
        let (amount, _) = money(rows[index].tx, "amount")?;
        Ok((!is_zero(&amount)?).then_some(positive(&amount)?))
    };
    let (Some(first), Some(second)) = (sign(a)?, sign(b)?) else {
        return Err(
            AppError::new("validation", format!("{name} has a leg without an amount"))
                .with_hint(hint),
        );
    };
    if first == second {
        return Err(AppError::new(
            "validation",
            format!("{name} does not have one leg out and one leg in"),
        )
        .with_hint(hint));
    }
    if rows[a].currency == rows[b].currency {
        return Err(AppError::new(
            "validation",
            format!("{name} has both legs in {}", rows[a].currency),
        )
        .with_hint(hint));
    }
    for (this, other) in [(a, b), (b, a)] {
        legs.insert(
            this,
            Leg {
                reference: reference.clone(),
                other: rows[other].currency.clone(),
            },
        );
    }
    Ok(())
}

/// One leg of a crypto-to-crypto trade: its own amount, valued at its fiat
/// `native_amount` when that is usable. Coinbase's fee for the trade is
/// already inside the two amounts.
fn swap(row: &Row<'_>, leg: &Leg) -> Result<Event, AppError> {
    let tx = row.tx;
    let (amount, _) = money(tx, "amount")?;
    let (native, native_currency) = money(tx, "native_amount")?;
    let native_currency = native_currency.map(fiat_code);
    let (_, external_id, occurred_at) = identity(tx, &row.currency, &amount);
    let pricing = match native_currency {
        Some(code) if is_fiat(&code) && !less_than_cent(&abs(native.clone())?)? => Some(Pricing {
            fiat_currency: code,
            fiat_value: abs(native)?,
            fiat_rate: None,
            method: "coinbase_api",
            external_ref: leg.reference.as_str().into(),
        }),
        _ => None,
    };
    let token = kind(tx);
    let description = format!("Coinbase {}", lossy(&token).replace('_', " "));
    let inbound = positive(&amount)?;
    let kind = Kind::Swap(leg.reference.as_str().into());
    Ok(Event {
        occurred_at,
        raw: tx.clone(),
        description: Some(description.into()),
        pricing,
        ..Event::one(external_id, kind, inbound, row.currency.clone(), amount)
    })
}

/// Whether a buy, sell or convert states its fee in BTC (or LBTC).
fn btc_fee(row: &Row<'_>) -> Result<bool, AppError> {
    let token = kind(row.tx);
    let token = token.as_str().unwrap_or("");
    if !["buy", "sell", "trade"].contains(&token) {
        return Ok(false);
    }
    let (fee, currency) = money(at(row.tx, token), "fee")?;
    Ok(currency.is_some_and(|code| kassiber_store::assets::is_bitcoin(&code)) && !is_zero(&fee)?)
}

/// A buy, sell or convert whose `fee` Coinbase states in a crypto asset that
/// is neither of the trade's assets: its own outbound `fee` row in the crypto
/// scope, once per trade. The Bitcoin scope refuses it rather than drop it.
fn third_asset_fee(
    row: &Row<'_>,
    leg: Option<&Leg>,
    scope: Scope,
    seen: &mut BTreeMap<String, String>,
) -> Result<Option<Event>, AppError> {
    let token = kind(row.tx);
    let token = token.as_str().unwrap_or("");
    if !["buy", "sell", "trade"].contains(&token) {
        return Ok(None);
    }
    let (fee, Some(currency)) = money(at(row.tx, token), "fee")? else {
        return Ok(None);
    };
    if is_zero(&fee)?
        || is_fiat(&currency)
        || currency == row.currency
        || leg.is_some_and(|leg| leg.other == currency)
    {
        return Ok(None);
    }
    let (id, _, occurred_at) = identity(row.tx, &row.currency, &fee);
    // A BTC fee must be whole msat: the record builder's exactness check
    // skips Bitcoin, and the coordinator would round it.
    if kassiber_store::assets::is_bitcoin(&currency) {
        if let PriceNumber::Finite(value) = &fee {
            if crate::file_import::assets::exact_units("BTC", "fee", value).is_err() {
                return Err(AppError::new(
                    "validation",
                    format!(
                        "Coinbase {token} '{}' pays a BTC fee of {}, finer than 1 msat",
                        lossy(&id),
                        repr(&fee)
                    ),
                ));
            }
        }
    }
    if scope == Scope::Bitcoin {
        return Err(AppError::new(
            "validation",
            format!(
                "Coinbase BTC {token} '{}' pays its fee in {currency}",
                lossy(&id)
            ),
        )
        .with_hint("In the bitcoin asset scope Kassiber does not drop a fee paid in another crypto asset; set the wallet's asset_scope to crypto to import it as its own fee row."));
    }
    let reference = leg.map_or_else(
        || fee_reference(row.tx, token, &id),
        |leg| leg.reference.clone(),
    );
    let stated = format!("{} {currency}", repr(&abs(fee.clone())?));
    match seen.get(&reference) {
        Some(previous) if *previous == stated => return Ok(None),
        Some(previous) => {
            return Err(AppError::new(
                "validation",
                format!("Coinbase {reference} states two different fees: {previous} and {stated}"),
            ))
        }
        None => {
            seen.insert(reference.clone(), stated);
        }
    }
    let external_id: PyStr = format!("{reference}:fee").into();
    Ok(Some(Event {
        occurred_at,
        raw: row.tx.clone(),
        description: Some(format!("Coinbase fee for {reference}").into()),
        ..Event::one(external_id, Kind::Fee, false, currency, fee)
    }))
}

fn fee_reference(tx: &Py, token: &str, id: &PyStr) -> String {
    match detail_text(tx, token, "id") {
        detail if detail.is_empty() => format!("coinbase:{}", lossy(id)),
        detail => format!("coinbase:{token}:{detail}"),
    }
}

/// `normalize_coinbase_transaction(tx, currency)`, for any kept asset. A
/// deposit or withdrawal Coinbase has not completed is counted in
/// `unsettled` and left out.
fn normalize(tx: &Py, currency: &str, unsettled: &mut i64) -> Result<Option<Event>, AppError> {
    let kind = kind(tx);
    let (amount, _) = money(tx, "amount")?;
    if is_zero(&amount)? {
        return Ok(None);
    }
    let (native, native_currency) = money(tx, "native_amount")?;
    let native_currency = native_currency.map(fiat_code);
    let (id, external_id, occurred_at) = identity(tx, currency, &amount);
    let raw = tx.clone();
    let token = kind.as_str().unwrap_or("");
    let name = label(currency);
    let event = |external_id, kind, inbound, description, pricing| Event {
        occurred_at: occurred_at.clone(),
        raw: raw.clone(),
        description,
        pricing,
        ..Event::one(
            external_id,
            kind,
            inbound,
            currency.to_owned(),
            amount.clone(),
        )
    };
    if TRADES.contains(&token) {
        let usable = match &native_currency {
            Some(code) if is_fiat(code) => !less_than_cent(&abs(native.clone())?)?,
            _ => false,
        };
        if !usable {
            return Err(
                AppError::new("validation", "").with_python_message(concat(&[
                    format!("Coinbase {name} trade '").into(),
                    id,
                    "' does not include usable fiat execution value".into(),
                ])),
            );
        }
        let inbound = positive(&amount)?;
        let detail = at(tx, token);
        let commission = if matches!(detail, Py::Dict(_)) {
            decimal(at(detail, "commission"), "0")?
        } else {
            PriceNumber::parse("0")?
        };
        let mut fiat_value = abs(native)?;
        if inbound && truth(&commission) {
            fiat_value = arithmetic(&fiat_value, &abs(commission)?, '+')?;
        }
        return Ok(Some(event(
            external_id,
            Kind::Trade,
            inbound,
            None,
            Some(Pricing {
                fiat_currency: native_currency.expect("fiat currency"),
                fiat_value,
                fiat_rate: None,
                method: "coinbase_api",
                external_ref: id,
            }),
        )));
    }
    let description = || Some(format!("Coinbase {}", token.replace('_', " ")).into());
    if INCOME.contains(&token) {
        let kind = if token == "interest" {
            "interest"
        } else {
            "staking"
        };
        let kind = Kind::Movement(kind);
        return Ok(Some(event(external_id, kind, true, description(), None)));
    }
    if MOVEMENTS.contains(&token) {
        let inbound = positive(&amount)?;
        // A send's sign says which way it went; a receive only comes in.
        if token == "receive" && !inbound {
            return Err(
                AppError::new("validation", "").with_python_message(concat(&[
                    format!("Coinbase {name} receive '").into(),
                    id,
                    "' has a negative amount".into(),
                ])),
            );
        }
        let what = || format!("Coinbase {name} {token} '{}'", lossy(&id));
        if !settled(tx, &what)? {
            *unsettled += 1;
            return Ok(None);
        }
        let (principal, fee) = network_fee(tx, currency, &amount, inbound, &what)?;
        let mut raw = raw;
        if off_chain(tx) {
            kassiber_envelope::set(&mut raw, "normalized_network", s("internal"));
        } else if let Some(address) = named_address(tx, inbound) {
            // The address Coinbase names for the send (or a deposit's
            // source), which custody's address veto compares with the
            // matched owned output.
            kassiber_envelope::set(&mut raw, "_kassiber_address", s(address.as_str()));
        }
        let kind = Kind::Movement(if inbound { "deposit" } else { "withdrawal" });
        return Ok(Some(Event {
            occurred_at,
            raw,
            description: description(),
            fee,
            ..Event::one(external_id, kind, inbound, currency.to_owned(), principal)
        }));
    }
    let hint = if is_bitcoin(currency) {
        "Unsupported Coinbase BTC rows are not guessed; export them through the generic ledger with explicit semantics."
    } else {
        "Unsupported Coinbase rows are not guessed; record them yourself with the generic CSV/JSON import with explicit semantics."
    };
    Err(AppError::new("validation", "")
        .with_python_message(concat(&[
            format!("Coinbase {name} transaction '").into(),
            id,
            "' has unsupported type '".into(),
            kind,
            "'".into(),
        ]))
        .with_hint(hint))
}

fn status(tx: &Py) -> Option<String> {
    match at(tx, "status") {
        Py::Null => None,
        Py::Str(text) => Some(kassiber_pytext::lower(kassiber_pytext::strip(&lossy(text)))),
        _ => Some(String::new()),
    }
}

/// Whether a transaction is settled: Coinbase states `completed`.
/// One it has not finished (`pending`, the vault's `waiting_for_*`) or never
/// will (`canceled`, `expired`, `failed`) moved nothing yet and is left out;
/// a later sync books it once it completes, under the same id. Coinbase
/// documents the field as required: a row without one, or with a null one,
/// proves no settlement and is left out the same way. A status Coinbase
/// does not document refuses the sync.
fn settled(tx: &Py, what: &dyn Fn() -> String) -> Result<bool, AppError> {
    let Some(status) = status(tx) else {
        return Ok(false);
    };
    match status.as_str() {
        "completed" => Ok(true),
        "pending" | "canceled" | "expired" | "failed" | "waiting_for_clearing"
        | "waiting_for_signature" => Ok(false),
        _ => Err(AppError::new(
            "validation",
            format!(
                "{} has status '{}', which Coinbase does not document",
                what(),
                status.chars().take(40).collect::<String>()
            ),
        )
        .with_hint("Kassiber books a Coinbase transaction only once Coinbase states it completed. Check the transaction in Coinbase.")),
    }
}

/// What a deposit or withdrawal moved besides its fee, and the fee: a send's
/// `amount` includes the network fee Coinbase states in
/// `network.transaction_fee` (and its `network.transaction_amount`, where
/// given in the same asset, is what was sent). A fee in another asset, one
/// larger than the send, or one on a deposit is refused.
fn network_fee(
    tx: &Py,
    currency: &str,
    amount: &PriceNumber,
    inbound: bool,
    what: &dyn Fn() -> String,
) -> Result<(PriceNumber, PriceNumber), AppError> {
    let zero = PriceNumber::Finite(Decimal::zero());
    let network = at(tx, "network");
    let refused = |problem: String| {
        AppError::new("validation", format!("{} {problem}", what())).with_hint(
            "Kassiber books a Coinbase send as what it moved plus its network fee only when both are stated exactly in the send's asset; check the transaction in Coinbase.",
        )
    };
    if !matches!(network, Py::Dict(_)) || matches!(at(network, "transaction_fee"), Py::Null) {
        return Ok((amount.clone(), zero));
    }
    // A fee object stating no amount is no zero fee.
    let stated_fee = at(network, "transaction_fee");
    if matches!(stated_fee, Py::Dict(_)) && !truthy(at(stated_fee, "amount")) {
        return Err(refused("states a network fee without an amount".into()));
    }
    let (fee, fee_currency) = money(network, "transaction_fee")?;
    if fee_currency.as_deref() != Some(currency) {
        return Err(refused(format!(
            "states its network fee in {}",
            fee_currency.as_deref().unwrap_or("no asset")
        )));
    }
    if is_zero(&fee)? {
        return Ok((amount.clone(), zero));
    }
    if inbound {
        return Err(refused(format!(
            "arrives with a network fee of {}",
            repr(&fee)
        )));
    }
    let PriceNumber::Finite(stated) = &fee else {
        return Err(refused(format!("states a network fee of {}", repr(&fee))));
    };
    if stated.is_sign_negative() {
        return Err(refused(format!("states a network fee of {}", repr(&fee))));
    }
    if kassiber_store::assets::is_bitcoin(currency) {
        crate::file_import::assets::exact_units("BTC", "network fee", stated).map_err(|_| {
            refused(format!(
                "pays a network fee of {}, finer than 1 msat",
                repr(&fee)
            ))
        })?;
    }
    let principal = arithmetic(&abs(amount.clone())?, &fee, '-')?;
    // What was sent must be exact too: a principal finer than 1 msat would
    // be stored rounded.
    if let PriceNumber::Finite(value) = &principal {
        if kassiber_store::assets::is_bitcoin(currency)
            && crate::file_import::assets::exact_units("BTC", "amount", value).is_err()
        {
            return Err(refused(format!(
                "sent {}, finer than 1 msat, after its network fee of {}",
                repr(&principal),
                repr(&fee)
            )));
        }
    }
    if !positive(&principal)? {
        return Err(refused(format!(
            "states a network fee of {}, not less than its amount {}",
            repr(&fee),
            repr(&abs(amount.clone())?)
        )));
    }
    let (sent, sent_currency) = money(network, "transaction_amount")?;
    if sent_currency.as_deref() == Some(currency)
        && !is_zero(&arithmetic(&abs(sent.clone())?, &principal, '-')?)?
    {
        return Err(refused(format!(
            "sent {} with a network fee of {}, which does not add up to its amount {}",
            repr(&sent),
            repr(&fee),
            repr(&abs(amount.clone())?)
        )));
    }
    Ok((principal, fee))
}

/// The chain address Coinbase names for a send (`to.address`) or a
/// deposit's source (`from.address`), as given.
fn named_address(tx: &Py, inbound: bool) -> Option<String> {
    let side = at(tx, if inbound { "from" } else { "to" });
    if !matches!(side, Py::Dict(_)) {
        return None;
    }
    match at(side, "address") {
        Py::Str(text) if !kassiber_pytext::strip(&lossy(text)).is_empty() => Some(lossy(text)),
        _ => None,
    }
}

/// Whether Coinbase states the movement stayed inside Coinbase: its network
/// status is `off_blockchain`, or the other side is a Coinbase user, account
/// or email address (`to`/`from` `resource`). Custody never matches such a
/// row to a chain transaction (`normalized_network` `internal`).
fn off_chain(tx: &Py) -> bool {
    let lower = |value: &Py| match value {
        Py::Str(text) => kassiber_pytext::lower(kassiber_pytext::strip(&lossy(text))),
        _ => String::new(),
    };
    let network = at(tx, "network");
    (matches!(network, Py::Dict(_)) && lower(at(network, "status")) == "off_blockchain")
        || ["to", "from"].iter().any(|side| {
            let side = at(tx, side);
            matches!(side, Py::Dict(_))
                && (truthy(at(side, "email"))
                    || matches!(
                        lower(at(side, "resource")).as_str(),
                        "user" | "account" | "email"
                    ))
        })
}

/// `value < Decimal("0.01")`: comparing a NaN raises.
fn less_than_cent(value: &PriceNumber) -> Result<bool, AppError> {
    match value {
        _ if nan(value) => Err(decimal_error(DecimalError::InvalidOperation)),
        PriceNumber::Finite(v) => Ok(*v < "0.01".parse::<Decimal>().expect("decimal")),
        PriceNumber::Special(v) => Ok(v.starts_with('-')),
    }
}
