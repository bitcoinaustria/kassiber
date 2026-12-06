//! Coinos (coinos.io, custodial), Rust only: the read-only REST API. One
//! sats balance per account, moved over Lightning, on-chain Bitcoin, Liquid,
//! transfers between Coinos users, ecash and funds; every payment is a
//! deposit or a withdrawal of BTC, marked with the rail it moved on.
//!
//! The read-only token is a JWT whose payload `id` ends in `-ro`; the main
//! token can spend. The payload is decoded locally before any request and
//! anything but a current read-only token is refused, so a spending token
//! never leaves the machine. Fields that are secrets or name other people
//! (the Lightning preimage, invoices, the counterparty) are dropped here;
//! raw_json keeps only [`raw`]'s allowlist. docs/reference/coinos.md.
use super::*;
use crate::file_import::markers;
use contract::PaymentHash;
use std::collections::BTreeSet;

mod invoices;

/// A token the server refuses (401) or a route it does not grant.
const REFUSED: &[u16] = &[401, 403];
const TOKEN_HINT: &str = "Sign in at coinos.io, open coinos.io/docs and copy the read-only token (its id ends in -ro); never paste the main token, which can spend.";

pub(super) static EXCHANGE: Descriptor = Descriptor {
    kind: "coinos",
    provider: "Coinos",
    reads: contract::Reads::BitcoinOnly,
    default_url: "https://coinos.io/api",
    key_only: true,
    fetch,
    probe,
    skipped: None,
    files: &[],
    shared_ids: true,
    same_second_tags: true,
    after_insert: None,
    before_insert: None,
    after_sync: None,
    stored_ids: None,
};

/// What a payment type is: the rail it moved on (`None` on chain, where its
/// txid is kept instead) and the noun its description uses.
fn rail(kind: &str) -> Option<(Option<&'static str>, &'static str)> {
    Some(match kind {
        "lightning" => (Some("lightning"), "Lightning"),
        "bolt12" => (Some("lightning"), "BOLT12"),
        "bitcoin" => (None, "on-chain"),
        "liquid" => (Some("liquid"), "Liquid"),
        "internal" => (Some("internal"), "internal"),
        "fund" => (Some("internal"), "fund"),
        "ecash" => (Some("ecash"), "ecash"),
        "reconcile" => (Some("internal"), "balance correction"),
        _ => return None,
    })
}

/// The whole payment list (no `limit`: Coinos then also reads its archive),
/// every confirmed payment mapped. The read-only token cannot read the
/// account balance (`/me`), so there is none.
fn fetch(client: &Client<'_>, mapper: &mut Mapper) -> Result<Option<Balance>, AppError> {
    read_only_token(client.key, now()?.as_secs())?;
    let page = read(client, "/payments")?;
    let Py::List(rows) = at(&page, "payments") else {
        return Err(protocol("Coinos payments were not a JSON array"));
    };
    if rows.len() > MAX_ROWS {
        return Err(limit());
    }
    if let Some(count) = integer(at(&page, "count")) {
        if count != rows.len() as i64 {
            return Err(protocol("Coinos listed another count than its payments"));
        }
    }
    let (mut seen, mut unconfirmed) = (BTreeSet::new(), 0i64);
    let mut paid = invoices::Paid::new();
    // Coinos lists the newest first; records are stored oldest first.
    for row in rows.iter().rev() {
        if identifier(at(row, "id")).is_some_and(|id| !seen.insert(id)) {
            return Err(protocol("Coinos listed one payment twice"));
        }
        match payment(row)? {
            None => unconfirmed += 1,
            Some(event) => {
                if let Some(invoice) = identifier(at(row, "iid")) {
                    paid.entry(invoice)
                        .or_default()
                        .insert(lossy(&event.external_id));
                }
                mapper.admit(&["BTC"]);
                mapper.push(event)?;
            }
        }
    }
    mapper.counted(dict([("unconfirmed_payments", Py::from(unconfirmed))]));
    // The invoices are evidence the sync adds; the desktop's setup preview
    // reads the payments only.
    if mapper.enriches() {
        mapper.merchant(match invoices::read_all(client, &paid) {
            Ok(batch) => batch,
            // An error answer or a broken list never blocks the payments
            // (owner, 2026-12-06): no evidence this sync, said why. A refused
            // token, consent, the offline gate or a transport failure still
            // stops the sync.
            Err(error) if invoices::unreadable(&error) => invoices::unavailable(&error),
            Err(error) => return Err(error),
        });
    }
    Ok(None)
}

/// The desktop key check: the local token check, one payment, then `/me`,
/// which a read-only token must be refused; a token that reads it can spend.
fn probe(client: &Client<'_>) -> Result<Option<bool>, AppError> {
    read_only_token(client.key, now()?.as_secs())?;
    if !matches!(
        at(&read(client, "/payments?limit=1")?, "payments"),
        Py::List(_)
    ) {
        return Err(protocol("Coinos payments were not a JSON array"));
    }
    let bearer = format!("Bearer {}", client.key);
    let url = format!("{}/me", client.base);
    let me = client.response(&url, &headers(&bearer), REFUSED)?;
    if !REFUSED.contains(&me.status) {
        return Err(spending());
    }
    Ok(Some(true))
}

fn protocol(message: &str) -> AppError {
    AppError::new("protocol_error", message.to_owned())
}

fn spending() -> AppError {
    AppError::new(
        "auth_error",
        "This Coinos token can spend; Kassiber only accepts the read-only token",
    )
    .with_hint(TOKEN_HINT)
}

/// Refuses, before any request, anything but a current read-only token: a
/// JWT (`header.payload.signature`, base64url) whose payload is an object
/// with an `id` ending in `-ro` and, if it has one, an `exp` after `now`
/// (Unix seconds). No part of the token is ever quoted.
pub(super) fn read_only_token(token: &str, now: u64) -> Result<(), AppError> {
    let malformed =
        || AppError::new("auth_error", "This is not a Coinos API token").with_hint(TOKEN_HINT);
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, signature] = parts[..] else {
        return Err(malformed());
    };
    let object = |part: &str| {
        base64url(part)
            .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
            .filter(Json::is_object)
    };
    if parts.iter().any(|part| part.is_empty())
        || object(header).is_none()
        || base64url(signature).is_none()
    {
        return Err(malformed());
    }
    let payload = base64url(payload)
        .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
        .ok_or_else(malformed)?;
    let id = payload
        .get("id")
        .and_then(Json::as_str)
        .ok_or_else(malformed)?;
    if !id.ends_with("-ro") {
        return Err(spending());
    }
    match payload.get("exp") {
        None => Ok(()),
        Some(exp) => {
            match exp.as_f64() {
                Some(exp) if exp > now as f64 => Ok(()),
                Some(_) => Err(AppError::new("auth_error", "This Coinos token has expired")
                    .with_hint(TOKEN_HINT)),
                None => Err(malformed()),
            }
        }
    }
}

/// Unpadded base64url (RFC 4648 §5), strictly: any other character, or
/// leftover bits, is `None`.
fn base64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    (bits < 6 && buffer == 0).then_some(out)
}

fn headers(bearer: &str) -> [(&'static str, &str); 2] {
    [("Accept", "application/json"), ("Authorization", bearer)]
}

/// One authenticated GET of `path` (with its query), as a JSON object.
fn read(client: &Client<'_>, path: &str) -> Result<Py, AppError> {
    match read_json(client, path)? {
        payload @ Py::Dict(_) => Ok(payload),
        _ => Err(protocol("Coinos response was not a JSON object")),
    }
}

/// One authenticated GET of `path` (with its query), as JSON.
fn read_json(client: &Client<'_>, path: &str) -> Result<Py, AppError> {
    let bearer = format!("Bearer {}", client.key);
    let url = format!("{}{path}", client.base);
    // Every status comes back here, so no part of an error body (which could
    // name a webhook or other payment data) reaches an error: only the status.
    let response = client.response(&url, &headers(&bearer), &ANY_STATUS)?;
    if REFUSED.contains(&response.status) {
        // Coinos answers a refused token with its own text: never shown.
        return Err(AppError::new(
            "auth_error",
            format!("Coinos refused the token (HTTP {})", response.status),
        )
        .with_hint(TOKEN_HINT)
        .with_details(dict([(
            "http_status",
            Py::from(i64::from(response.status)),
        )])));
    }
    if !(200..300).contains(&response.status) {
        let route = path.split('?').next().unwrap_or(path);
        return Err(AppError::new(
            "app_error",
            format!("Coinos answered HTTP {} for {route}", response.status),
        )
        .with_details(dict([(
            "http_status",
            Py::from(i64::from(response.status)),
        )])));
    }
    std::str::from_utf8(&response.body)
        .ok()
        .and_then(|text| kassiber_pytext::loads(text).ok())
        .ok_or_else(|| protocol("Coinos response was not JSON"))
}

/// Every HTTP status, so the transport returns each to [`read_json`]
/// instead of quoting the body (429 and 503 are still retried there).
static ANY_STATUS: [u16; 500] = {
    let mut statuses = [0u16; 500];
    let mut at = 0;
    while at < 500 {
        statuses[at] = 100 + at as u16;
        at += 1;
    }
    statuses
};

/// A JSON integer, exactly.
fn integer(value: &Py) -> Option<i64> {
    match value {
        Py::Int(number) => i64::try_from(number.clone()).ok(),
        _ => None,
    }
}

/// A Coinos id (a UUID): hex digits and dashes.
fn identifier(value: &Py) -> Option<String> {
    let text = lossy(&str_or_none(value)?);
    let shaped =
        (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    shaped.then(|| text.to_ascii_lowercase())
}

/// A 64-hex txid or payment hash, lowercased.
fn hex64(text: &str) -> Option<String> {
    (text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

/// One `/payments` record as its event; `None` while it is not settled (an
/// on-chain or Liquid receipt waiting for its confirmation, a Lightning
/// payment waiting for its preimage).
fn payment(row: &Py) -> Result<Option<Event>, AppError> {
    let Some(id) = identifier(at(row, "id")) else {
        return Err(protocol("Coinos listed a payment without a readable id"));
    };
    let bad = |what: &str| malformed("Coinos", &id, what);
    let kind = lossy(&text(at(row, "type")));
    let Some((rail, noun)) = rail(&kind) else {
        // Only a type-shaped value is quoted; anything else could be an echo.
        let shown = match kind.len() <= 20 && kind.bytes().all(|b| b.is_ascii_lowercase()) {
            true => kind.as_str(),
            false => "unknown",
        };
        return Err(refusal(
            "Coinos",
            &id,
            shown,
            "is a payment type Kassiber does not map",
            "Kassiber imports Coinos Lightning, BOLT12, on-chain, Liquid, internal, fund, ecash and balance-correction payments; record this one yourself (generic import) after checking it in Coinos.",
        ));
    };
    match at(row, "confirmed") {
        Py::Bool(true) => {}
        Py::Bool(false) => return Ok(None),
        _ => return Err(bad("no confirmed flag")),
    }
    let sats = |key: &str| match at(row, key) {
        Py::Null => Some(0),
        value => integer(value),
    };
    let (Some(amount), Some(fee), Some(ourfee), Some(tip)) = (
        integer(at(row, "amount")),
        sats("fee"),
        sats("ourfee"),
        sats("tip"),
    ) else {
        return Err(bad("an amount, fee or tip that is not whole sats"));
    };
    if fee < 0 || ourfee < 0 || tip < 0 {
        return Err(bad("a negative fee or tip"));
    }
    // Today only an internal send carries a tip. A negative non-internal row
    // with one is either a send from before Coinos limited tips to internal
    // sends (upstream fd1617ea) or a receipt from before it clamped a
    // receipt's tip (a9268a81): the stored fields cannot tell which.
    if amount < 0 && tip > 0 && kind != "internal" {
        return Err(bad(
            "a negative amount with a tip, whose direction is unknown (an old send or receipt)",
        ));
    }
    let inbound = amount > 0 || (amount == 0 && tip > 0);
    let (principal, fee) = match inbound {
        // A receipt's tip is kept apart from its amount; both arrived.
        true if fee == 0 && ourfee == 0 => (amount.checked_add(tip), Some(0)),
        true => return Err(bad("a fee on a receipt")),
        false if amount == 0 => return Err(bad("an amount of zero")),
        // A send's tip (internal sends only) left with its fees.
        false => (
            amount.checked_neg(),
            fee.checked_add(ourfee).and_then(|f| f.checked_add(tip)),
        ),
    };
    let msat = |sats: Option<i64>| {
        sats.and_then(|sats| sats.checked_mul(1000))
            .ok_or_else(|| bad("an amount Kassiber cannot hold"))
            .and_then(btc_decimal)
            .and_then(|btc| canonical(&btc))
    };
    let (principal, fee) = (msat(principal)?, msat(fee)?);
    let occurred_at = match integer(at(row, "created")) {
        Some(ms) if ms > 0 => epoch(&Py::from(ms), true)?,
        _ => return Err(bad("no creation time")),
    };
    let raw =
        raw(row, &kind, rail, inbound).ok_or_else(|| bad("no transaction id Kassiber can read"))?;
    let payment_hash = match kind.as_str() {
        "lightning" | "bolt12" => lightning_hash(row, &kind, &id, inbound)?,
        // An internal transfer stays inside Coinos, also when it carries the
        // bolt11 Coinos minted for it: no other wallet saw that payment.
        _ => None,
    };
    let direction = if inbound { "deposit" } else { "withdrawal" };
    Ok(Some(Event {
        occurred_at,
        fee,
        description: Some(format!("Coinos {noun} {direction}").into()),
        raw,
        payment_hash,
        ..Event::one(
            format!("coinos:{id}").into(),
            Kind::Movement(direction),
            inbound,
            "BTC".into(),
            principal,
        )
    }))
}

/// A settled Lightning payment's hash, from every place the record names it,
/// which must agree: a receipt's `payment_hash`, the bolt11 in a `lightning`
/// row's `hash` (a send's paid invoice, a receipt's own; its network is
/// checked against the book's) and the SHA-256 of the preimage in `ref`.
/// The preimage proves the hash where Kassiber decodes no invoice: a BOLT12
/// invoice (`lni1…`; Coinos books a BOLT12 send as `lightning`, a receipt
/// as `bolt12`) or a keysend (`hash` is its 64-hex label); such a send
/// takes a hash only from its preimage, never from a stated one alone. Any
/// other `hash` on a `lightning` row must decode as a bolt11, and a `ref`
/// must be a 64-hex preimage, or the payment is refused. The invoice and
/// the preimage are never kept.
fn lightning_hash(
    row: &Py,
    kind: &str,
    id: &str,
    inbound: bool,
) -> Result<Option<PaymentHash>, AppError> {
    let bad = |what: &str| malformed("Coinos", id, what);
    let stated = match str_or_none(at(row, "payment_hash")) {
        None => None,
        Some(text) => Some(
            hex64(&lossy(&text)).ok_or_else(|| bad("a payment hash that is not 64 hex digits"))?,
        ),
    };
    let invoice = lossy(&text(at(row, "hash")));
    let invoice = kassiber_pytext::strip(&invoice);
    let folded = invoice.to_ascii_lowercase();
    let decoded = if kind == "bolt12"
        || invoice.is_empty()
        || folded.starts_with("lni1")
        || hex64(invoice).is_some()
    {
        None
    } else {
        Some(
            crate::identify::decode_invoice(invoice)
                .ok_or_else(|| bad("a Lightning invoice Kassiber cannot read"))?,
        )
    };
    let proven = match str_or_none(at(row, "ref")).map(|preimage| lossy(&preimage)) {
        None => None,
        Some(preimage) if preimage.is_empty() => None,
        Some(preimage) => Some(
            hex64(&preimage)
                .and_then(|preimage| <[u8; 32] as bitcoin::hex::FromHex>::from_hex(&preimage).ok())
                .map(|preimage| sha256::Hash::hash(&preimage).to_string())
                .ok_or_else(|| bad("a preimage that is not 64 hex digits"))?,
        ),
    };
    // A send whose invoice Kassiber does not decode: only the preimage
    // proves which payment it was.
    if !inbound && decoded.is_none() && proven.is_none() {
        return Ok(None);
    }
    let named = [
        stated,
        decoded.as_ref().map(|invoice| invoice.payment_hash.clone()),
        proven,
    ];
    let mut hashes = named.into_iter().flatten();
    let Some(hash) = hashes.next() else {
        return Ok(None);
    };
    if hashes.any(|other| other != hash) {
        return Err(bad("a payment hash its invoice or preimage does not name"));
    }
    Ok(Some(PaymentHash {
        hash,
        network: decoded.map(|invoice| invoice.network),
    }))
}

/// The payment's evidence, by allowlist: its own ids (the account's only
/// when it is not the owner's user id), amounts, flags, time
/// and display rate, the rail, and what links it to a chain: an on-chain
/// row's txid (and a receipt's output and address), a Liquid row's txid as
/// `liquid_txid` (never `txid`, which custody reads as a Bitcoin
/// transaction), a Lightning receipt's payment hash. Never the preimage or
/// counterparty (`ref`), an invoice (`hash` on Lightning rows), the memo,
/// `with`, `path`, `items` or `uid`. `None` when an on-chain or Liquid row
/// names no txid.
fn raw(row: &Py, kind: &str, rail: Option<&'static str>, inbound: bool) -> Option<Py> {
    let mut items: Vec<(&str, Py)> = vec![];
    // The main account's id is the owner's user id: only another
    // account's id is kept.
    let owner = str_or_none(at(row, "uid")).map(|uid| lossy(&uid).to_ascii_lowercase());
    for key in ["id", "aid", "iid", "currency"] {
        if let Py::Str(value) = at(row, key) {
            let own_id = owner
                .as_deref()
                .is_none_or(|uid| lossy(value).trim().to_ascii_lowercase() == uid);
            if key == "aid" && own_id {
                continue;
            }
            items.push((key, Py::Str(value.clone())));
        }
    }
    for key in [
        "amount",
        "fee",
        "ourfee",
        "tip",
        "created",
        "rate",
        "confirmed",
    ] {
        if let value @ (Py::Int(_) | Py::Float(_) | Py::Bool(_)) = at(row, key) {
            items.push((key, value.clone()));
        }
    }
    items.push(("type", s(kind)));
    if let Some(rail) = rail {
        items.push((markers::RAIL, s(rail)));
    }
    let hash = lossy(&text(at(row, "hash")));
    let reference = lossy(&text(at(row, "ref")));
    match kind {
        "bitcoin" | "liquid" => {
            let txid_key = if kind == "bitcoin" {
                "txid"
            } else {
                "liquid_txid"
            };
            if inbound {
                // `ref` is `…:txid:vout`, `hash` the address paid.
                let mut parts = reference.rsplit(':');
                let (vout, txid) = (parts.next()?, parts.next().and_then(hex64)?);
                let vout: i64 = vout
                    .parse()
                    .ok()
                    .filter(|_| vout.bytes().all(|b| b.is_ascii_digit()))?;
                items.extend([(txid_key, s(txid)), ("vout", Py::from(vout))]);
                let address_key = if kind == "bitcoin" {
                    markers::ADDRESS
                } else {
                    "liquid_address"
                };
                // Only an address is kept: a Bitcoin address of any network
                // (custody compares it with the paying transaction), a
                // Liquid address by its shape.
                let address = kassiber_pytext::strip(&hash);
                let shaped = match kind {
                    "bitcoin" => markers::bitcoin_address(address),
                    _ => {
                        (1..=128).contains(&address.len())
                            && address.bytes().all(|b| b.is_ascii_alphanumeric())
                    }
                };
                if shaped {
                    items.push((address_key, s(address)));
                }
            } else {
                items.push((txid_key, s(hex64(&hash)?)));
            }
        }
        "lightning" | "bolt12" if inbound => {
            if let Some(hash) = str_or_none(at(row, "payment_hash")).and_then(|h| hex64(&lossy(&h)))
            {
                items.push(("payment_hash", s(hash)));
            }
        }
        _ => {}
    }
    Some(dict(items))
}
