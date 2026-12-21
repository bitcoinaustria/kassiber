//! Coinos invoices as merchant evidence (`GET /invoices`, which the
//! read-only token may read): what each invoice asked, what it received,
//! its fiat price and POS items, and the payments that paid it. Evidence
//! only, stored apart from the rows ([`merchant_evidence`]); it never sets
//! a price, basis or ownership.
//!
//! Coinos stores no exact fiat amount: an invoice priced in fiat keeps the
//! sats it converted to and the rate, so the fiat price is derived
//! (amount × rate) and marked so. An invoice keeps an allowlist: never its
//! webhook `secret` or URL, `preimage`, invoice strings (`hash`, `text`),
//! `paymentHash`, `request_id`, owner (also not as the main account's id,
//! which is the owner's user id), or a memo that is not plain text (a Nostr
//! zap request is JSON naming pubkeys). docs/reference/coinos.md.
use super::*;
use kassiber_pydecimal::{Context, Decimal, Rounding};
use kassiber_transactions::merchant_evidence::{Basis, Batch, Item, Record, Status};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

/// The payments (`coinos:<id>`) that paid each invoice, by invoice id.
pub(super) type Paid = BTreeMap<String, BTreeSet<String>>;

/// Every invoice of the account, each with the stored payments that paid
/// it. An invoice Kassiber cannot read is skipped, counted and named in a
/// warning; it never stops the payments. One invoice listed twice (older
/// accounts list some repeatedly) is kept once; two different records under
/// one id are both skipped. Only an answer that is not a list refuses.
pub(super) fn read_all(client: &Client<'_>, paid: &Paid) -> Result<Batch, AppError> {
    let Py::List(rows) = read_json(client, "/invoices")? else {
        return Err(protocol("Coinos invoices were not a JSON array"));
    };
    if rows.len() > MAX_ROWS {
        return Err(limit());
    }
    let mut batch = Batch::default();
    let mut kept: Vec<Record> = Vec::with_capacity(rows.len());
    let mut seen: BTreeMap<String, Option<usize>> = BTreeMap::new();
    for row in &rows {
        let record = match invoice(row, paid) {
            Ok(record) => record,
            Err(error) => {
                batch.skipped += 1;
                batch
                    .warnings
                    .push(format!("{}; its evidence was skipped", error.message));
                continue;
            }
        };
        match seen.get(&record.external_id).copied() {
            None => {
                seen.insert(record.external_id.clone(), Some(kept.len()));
                kept.push(record);
            }
            Some(Some(at)) if kept[at] == record => {}
            Some(Some(_)) => {
                seen.insert(record.external_id.clone(), None);
                batch.warnings.push(format!(
                    "Coinos listed two different invoices under the id '{}'; the evidence of both was skipped",
                    record.external_id
                ));
            }
            Some(None) => {}
        }
    }
    for record in kept {
        if seen.get(&record.external_id) == Some(&None) {
            batch.skipped += 1;
        } else {
            batch.records.push(record);
        }
    }
    Ok(batch)
}

/// Whether a failed invoice read only skips the evidence: an error answer
/// (reported by its status), a rate limit, or an answer that is not a list
/// of invoices. Anything else (a refused token, consent, the offline gate,
/// a transport failure) stops the sync.
pub(super) fn unreadable(error: &AppError) -> bool {
    match error.code.as_str() {
        "protocol_error" | "rate_limited" => true,
        "upstream_error" => error
            .details
            .as_ref()
            .is_some_and(|details| at(details, "http_status") != &Py::Null),
        _ => false,
    }
}

/// No invoice evidence this sync, and why.
pub(super) fn unavailable(error: &AppError) -> Batch {
    Batch {
        unavailable: true,
        warnings: vec![format!(
            "{}; no invoice evidence was stored this sync",
            error.message
        )],
        ..Batch::default()
    }
}

fn bad(id: &str, what: &str) -> AppError {
    AppError::new("validation", format!("Coinos invoice '{id}' has {what}"))
}

/// The rail an invoice is paid on, as Coinos names it.
fn rail(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "lightning" => "lightning",
        "bolt12" => "bolt12",
        "bitcoin" => "bitcoin",
        "liquid" => "liquid",
        "internal" => "internal",
        "ecash" => "ecash",
        _ => return None,
    })
}

/// A JSON number as an exact decimal: an integer, or a finite float by its
/// shortest repr (`2.5`, `95000.5`).
fn number(value: &Py) -> Option<Decimal> {
    let text = match value {
        Py::Int(n) => n.to_string(),
        Py::Float(f) if f.is_finite() => kassiber_pyjson::float_repr(*f),
        _ => return None,
    };
    text.parse().ok()
}

fn fixed(value: &Decimal) -> Option<String> {
    value.to_fixed_string().ok()
}

/// Whole sats as msat, refusing a negative or oversized value.
fn msat(sats: i64) -> Option<i64> {
    (sats >= 0).then(|| sats.checked_mul(1000)).flatten()
}

/// A plain-text memo, or nothing: JSON (a zap request), control
/// characters or an empty memo are dropped, never stored.
fn plain_memo(value: &Py) -> Option<String> {
    let Py::Str(text) = value else {
        return None;
    };
    let text = lossy(text);
    let memo = text.trim();
    let structured = memo.starts_with('{') || memo.starts_with('[');
    let control = memo
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t');
    (!memo.is_empty() && !structured && !control).then(|| memo.to_owned())
}

/// One POS line: its name, unit price and quantity; nothing else of it.
fn item(id: &str, value: &Py) -> Result<Item, AppError> {
    let Py::Str(name) = at(value, "name") else {
        return Err(bad(id, "an item without a name"));
    };
    let name = lossy(name).trim().to_owned();
    let price = number(at(value, "price"))
        .filter(|price| !price.is_negative())
        .and_then(|price| fixed(&price));
    let quantity = integer(at(value, "quantity")).filter(|q| *q > 0);
    match (name.is_empty(), price, quantity) {
        (false, Some(price), Some(quantity)) => Ok(Item {
            name,
            price,
            quantity,
        }),
        _ => Err(bad(
            id,
            "an item without a readable name, price or quantity",
        )),
    }
}

/// One `/invoices` record, reduced to its allowlist.
fn invoice(row: &Py, paid: &Paid) -> Result<Record, AppError> {
    let Some(id) = identifier(at(row, "id")) else {
        return Err(protocol("Coinos listed an invoice without a readable id"));
    };
    // The main account's id is the owner's user id: only another account's
    // id is kept.
    let account_ref = identifier(at(row, "aid"))
        .filter(|aid| identifier(at(row, "uid")).is_some_and(|uid| uid != *aid));
    let kind = lossy(&text(at(row, "type")));
    let Some(rail) = rail(&kind) else {
        // Only a type-shaped value is quoted; anything else could be an echo.
        let shown = match kind.len() <= 20 && kind.bytes().all(|b| b.is_ascii_lowercase()) {
            true => kind.as_str(),
            false => "unknown",
        };
        return Err(bad(
            &id,
            &format!("the type '{shown}', which Kassiber does not read"),
        ));
    };
    let sats = |key: &str| integer(at(row, key)).and_then(msat);
    let tip = match at(row, "tip") {
        Py::Null => Some(0),
        _ => sats("tip"),
    };
    let (Some(amount), Some(tip), Some(received), Some(pending)) =
        (sats("amount"), tip, sats("received"), sats("pending"))
    else {
        return Err(bad(
            &id,
            "an amount, tip or received sum that is not whole sats",
        ));
    };
    let occurred_at = match integer(at(row, "created")) {
        Some(ms) if ms > 0 => lossy(&epoch(&Py::from(ms), true)?.unwrap_or_default()),
        _ => return Err(bad(&id, "no creation time")),
    };
    let currency = match at(row, "currency") {
        Py::Null => None,
        Py::Str(code) => {
            let code = lossy(code);
            if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(bad(&id, "a currency that is not a currency code"));
            }
            Some(code)
        }
        _ => return Err(bad(&id, "a currency that is not a currency code")),
    };
    let rate = match at(row, "rate") {
        Py::Null => None,
        value => match number(value).filter(Decimal::is_positive) {
            Some(rate) => Some(rate),
            None => return Err(bad(&id, "a rate that is not a positive number")),
        },
    };
    // The price in fiat: amount × rate (fiat per BTC), without the tip.
    // Coinos keeps no fiat amount, so this is derived, never exact.
    let fiat_amount = match (&currency, &rate, amount) {
        (Some(_), Some(rate), sats) if sats > 0 => {
            let context = Context::new(60, Rounding::HalfEven);
            let value = Decimal::from_str(&(sats / 1000).to_string())
                .ok()
                .and_then(|sats| sats.mul(rate, &context).ok())
                .and_then(|value| {
                    value
                        .div(&Decimal::from_str("100000000").ok()?, &context)
                        .ok()
                })
                .and_then(|value| fixed(&value))
                .ok_or_else(|| bad(&id, "a fiat price Kassiber cannot compute"))?;
            Some((value, Basis::Derived))
        }
        _ => None,
    };
    let items = match at(row, "items") {
        Py::Null => vec![],
        Py::List(items) => items
            .iter()
            .map(|value| item(&id, value))
            .collect::<Result<_, _>>()?,
        _ => return Err(bad(&id, "items that are not a list")),
    };
    let due = amount
        .checked_add(tip)
        .ok_or_else(|| bad(&id, "an amount Kassiber cannot hold"))?;
    let status = match (received, pending) {
        (0, 0) => Status::Open,
        (0, _) => Status::Pending,
        (received, _) if amount == 0 || received >= due => Status::Paid,
        _ => Status::Partial,
    };
    Ok(Record {
        source: "coinos",
        record_type: "invoice",
        account_ref,
        rail: Some(rail),
        status,
        occurred_at,
        amount_msat: (amount > 0).then_some(amount),
        tip_msat: tip,
        received_msat: received,
        pending_msat: pending,
        fiat_currency: currency,
        fiat_amount,
        fiat_rate: rate.as_ref().and_then(fixed),
        memo: plain_memo(at(row, "memo")),
        items,
        transactions: paid.get(&id).cloned().unwrap_or_default(),
        external_id: id,
    })
}
