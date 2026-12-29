//! Match repeat exports without rewriting persisted IDs or fingerprints.
//! Only known quantity cells can lose insignificant decimal padding. Account
//! fields, references, fees and the original evidence stay part of the match.
use super::*;
use std::collections::BTreeSet;

mod generic;
use generic::{claim_payments, free_position, verified_generic};

pub(super) type Proof = [u8; 32];

/// Preserve every significant digit, even in old BTC exports which were
/// rounded to msat on storage. Never parse an identifier as a number.
pub(super) fn decimal(s: &str) -> String {
    let Ok(value) = s.parse::<Decimal>() else {
        return s.to_owned();
    };
    // Decimal::normalize also applies the arithmetic context. Accept a
    // different spelling only when the exact, unrounded values are equal.
    match value.normalize(&CTX) {
        Ok(reduced) if reduced == value => reduced.to_string(),
        _ => s.to_owned(),
    }
}

fn money(format: Format, name: &str) -> bool {
    match format {
        Format::Csv | Format::Json => matches!(name, "amount" | "fee" | "fiat_rate" | "fiat_value"),
        Format::LedgerLive => matches!(name, "operation amount" | "operation fees"),
        Format::Ledger => matches!(
            name,
            "sent amount"
                | "received amount"
                | "buy amount"
                | "sell amount"
                | "fee amount"
                | "fee"
                | "fiat value"
                | "fiat rate"
        ),
        Format::River => matches!(
            name,
            "sent amount" | "received amount" | "fee amount" | "bitcoin price amount"
        ),
        Format::CoinTracking | Format::History(_) => {
            matches!(name, "buy amount" | "sell amount" | "fee" | "fee amount")
        }
        Format::Blockpit => matches!(
            name,
            "outgoing amount" | "incoming amount" | "fee amount" | "fee amount (optional)"
        ),
        Format::Coinfinity => matches!(
            name,
            "amount eur" | "amount crypto" | "rate eur" | "mining fee crypto" | "total fee eur"
        ),
        Format::Pocket => matches!(
            name,
            "cost.amount" | "value.amount" | "fee.amount" | "price.amount"
        ),
        Format::Relai => matches!(
            name,
            "btc amount" | "btc price" | "fiat amount (excl. fees)" | "fee"
        ),
        Format::TradeRepublic => matches!(name, "shares" | "price" | "amount" | "fee" | "tax"),
        Format::BinanceHistory => name == "change",
        Format::Bitpanda => matches!(
            name,
            "amount fiat" | "amount asset" | "asset market price" | "fee"
        ),
        Format::Binance => matches!(name, "amount" | "fee"),
        Format::Bitstamp => matches!(name, "amount" | "value" | "fee" | "rate"),
        Format::Bitvavo => matches!(
            name,
            "amount" | "quote price" | "received / paid amount" | "fee amount"
        ),
        Format::Bitfinex => matches!(name, "amount" | "fees"),
        _ => false,
    }
}

/// The database clock is second-granular. Keep the finer instant supplied
/// by the statement, and leave dates and sub-microsecond precision intact.
pub(super) fn receipt_time(value: &str) -> Option<i64> {
    let value = value.trim();
    if !matches!(value.as_bytes().get(10), Some(b'T' | b' '))
        || value.split(['.', ',']).skip(1).any(|s| {
            s.bytes()
                .take_while(u8::is_ascii_digit)
                .skip(6)
                .any(|b| b != b'0')
        })
    {
        return None;
    }
    crate::time::instant(value).ok().flatten()
}

fn canonical_cells(format: Format, row: &mut Json) {
    let Some(cells) = row.as_object_mut() else {
        return;
    };
    if format == Format::Csv {
        // A pre-fix reader kept the BOM and sometimes quotes on the
        // first header. Compare the same cell without changing its value
        // or overwriting another heading on an ambiguous old receipt.
        if let Some(old) = cells.keys().find(|k| k.starts_with('\u{feff}')).cloned() {
            let name = old.trim_start_matches('\u{feff}');
            let name = name
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(name);
            if !cells.contains_key(name) {
                if let Some(v) = cells.remove(&old) {
                    cells.insert(name.to_owned(), v);
                }
            }
        }
    }
    if format == Format::Ledger {
        // The file row's mark is no statement of the row.
        cells.remove(table_match::SOURCE_ROW);
    }
    for (column, cell) in cells {
        let name = column.to_ascii_lowercase();
        if money(format, &name) {
            if let Json::Number(number) = cell {
                *cell = json!(decimal(&number.to_string()));
                continue;
            }
            let Some(value) = cell.as_str() else { continue };
            *cell = Json::String(decimal(value));
        } else if matches!(
            (format, name.as_str()),
            (Format::LedgerLive, "operation date")
                | (
                    Format::Pocket
                        | Format::Coinfinity
                        | Format::River
                        | Format::Ledger
                        | Format::CoinTracking,
                    "date"
                )
                | (Format::Ledger, "timestamp" | "time")
                | (Format::Blockpit, "date (utc)" | "date")
                | (Format::Binance, "timestamp utc" | "timestamp")
                | (
                    Format::Csv | Format::Json,
                    "date" | "timestamp" | "occurred_at"
                )
        ) {
            let Some(value) = cell.as_str() else { continue };
            if let Some(instant) = receipt_time(value) {
                *cell = json!(["instant", instant]);
            }
        }
    }
}

/// The export row alone, whatever was made of it.
pub(super) fn original(format: Format, raw: &str) -> Option<Proof> {
    let mut original: Json = serde_json::from_str(raw).ok()?;
    original.as_object()?;
    canonical_cells(format, &mut original);
    original.sort_all_objects();
    Some(Sha256::digest(original.to_string().as_bytes()).into())
}

/// Tax-tool swap IDs incorporate the original spelling of every amount.
/// All legs, including any third-asset fee, must match as a single unit.
fn swap(format: Format, id: &str) -> Option<(&str, &str)> {
    if !format.migration() && !matches!(format, Format::History(_)) {
        return None;
    }
    let (base, role) = id.rsplit_once(':')?;
    let (digest, occurrence) = base
        .strip_prefix(format.migration_kind())?
        .strip_prefix("-swap:")?
        .split_once(':')?;
    (digest.len() == 64
        && digest.bytes().all(|c| c.is_ascii_hexdigit())
        && occurrence.parse::<usize>().is_ok_and(|n| n > 0)
        && matches!(role, "in" | "out" | "fee"))
    .then_some((base, role))
}

pub(super) fn account_column(format: Format) -> Option<&'static str> {
    match format {
        Format::LedgerLive => Some("Account Name"),
        Format::BinanceHistory => Some("User_ID"),
        Format::Bitstamp => Some("Account"),
        Format::History(source) if source.filename_account() => Some("Exchange"),
        _ => None,
    }
}

/// [`proof`] and [`account`] of one row, reading its evidence once.
pub(super) fn receipt(format: Format, fields: &Fields) -> (Option<Proof>, String) {
    let raw = string(fields, "raw_json");
    let Ok(original) = serde_json::from_str::<Json>(&raw) else {
        return (None, String::new());
    };
    let account = account_column(format)
        .map(|name| named_account(format, name, &original))
        .unwrap_or_default();
    (proof_of(format, fields, &raw, original), account)
}

/// An explicit account column can disprove a match even when a provider
/// generated no record ID. Never return the account value to the preview.
pub(super) fn account(format: Format, fields: &Fields) -> String {
    let Some(name) = account_column(format) else {
        return String::new();
    };
    let raw = serde_json::from_str::<Json>(&string(fields, "raw_json")).unwrap_or_default();
    named_account(format, name, &raw)
}

fn named_account(format: Format, name: &str, raw: &Json) -> String {
    let row = raw.as_array().and_then(|a| a.first()).unwrap_or(raw);
    if format == Format::LedgerLive {
        if let Some(key) = row
            .as_object()
            .and_then(|obj| obj.keys().find(|k| river::column(k) == "account name"))
        {
            return kassiber_pytext::strip(&text(row, key)).to_owned();
        }
    }
    text(row, name)
}

/// An older BTC parser may round finer values for storage. Never infer
/// equivalence from that rounded amount or fee.
pub(super) fn precise(r: &Record) -> bool {
    if r.deferred.is_some() || !r.binding_errors.is_empty() {
        return false;
    }
    let asset = string(&r.fields, "asset");
    assets::class(&asset) != assets::Class::Bitcoin
        || [("amount", &r.amount), ("fee", &r.fee)]
            .iter()
            .all(|(field, quantity)| {
                assets::exact_units(&asset, field, quantity).ok()
                    == Some(integer_or_zero(r.fields.get(*field)))
            })
}

fn movement(fields: &Fields) -> Json {
    json!([
        string(fields, "occurred_at"),
        string(fields, "direction"),
        string(fields, "asset"),
        integer_or_zero(fields.get("amount")),
        integer_or_zero(fields.get("fee")),
        integer_or_zero(fields.get("amount_includes_fee")),
    ])
}

/// Native exports retain their original price, venue and account in the raw
/// statement. The book's description and valuation can have been edited since.
/// Generic importers accept separate, user-supplied raw data and must also
/// compare the actual fields which need not appear in that data.
fn extra_fields(format: Format, fields: &Fields) -> Json {
    if !matches!(
        format,
        Format::Csv | Format::Json | Format::Ledger | Format::River
    ) {
        return Json::Null;
    }
    let text = |name| string(fields, name);
    let value = text("fiat_value_exact");
    let rate = text("fiat_rate_exact");
    let currency = (!value.is_empty() || !rate.is_empty()).then(|| text("fiat_currency"));
    json!([
        text("kind"),
        text("counterparty"),
        text("description"),
        text("payment_hash"),
        text("payment_hash_source"),
        text("privacy_boundary"),
        text("confirmed_at"),
        text("swap_refund_funding_txid"),
        fields
            .get("swap_refund_funding_vout")
            .and_then(|v| match v {
                Sql::Integer(n) => Some(*n),
                _ => None,
            }),
        [currency, decimal(&value), decimal(&rate)],
    ])
}

/// A date-free tax statement comparison can flag a possible correction.
/// It must never be used to match two payments or discard either of them.
pub(super) fn without_date(format: Format, raw: &str) -> Option<Proof> {
    let mut original: Json = serde_json::from_str(raw).ok()?;
    let cells = original.as_object_mut()?;
    let size = cells.len();
    cells.retain(|name, _| !matches!(river::column(name).as_str(), "date" | "date (utc)"));
    if cells.len() == size {
        return None;
    }
    // A note says nothing of the movement and can be edited in the tool.
    cells.retain(|name, _| !river::column(name).starts_with("comment"));
    canonical_cells(format, &mut original);
    original.sort_all_objects();
    Some(Sha256::digest(original.to_string().as_bytes()).into())
}

pub(super) fn proof(format: Format, fields: &Fields) -> Option<Proof> {
    let raw = string(fields, "raw_json");
    let original: Json = serde_json::from_str(&raw).ok()?;
    proof_of(format, fields, &raw, original)
}

fn proof_of(format: Format, fields: &Fields, raw: &str, mut original: Json) -> Option<Proof> {
    match &mut original {
        Json::Object(_) => canonical_cells(format, &mut original),
        Json::Array(rows) if format == Format::BinanceHistory => {
            for row in rows.iter_mut() {
                canonical_cells(format, row);
            }
            rows.sort_by_cached_key(Json::to_string);
        }
        _ => return None,
    }
    original.sort_all_objects();
    let external = string(fields, "external_id");
    let key = if let Some((_, role)) = swap(format, &external) {
        tax_platform::trade_reference(format, &mut original);
        json!(["swap", role])
    } else if (format == Format::BinanceHistory && external.starts_with("binance:csv:"))
        || synthetic_csv_identity(&external, raw).is_some()
    {
        json!(["synthetic"])
    } else {
        json!(["source", external])
    };
    let data = json!([
        original,
        key,
        movement(fields),
        extra_fields(format, fields)
    ]);
    Some(Sha256::digest(data.to_string().as_bytes()).into())
}

/// An explicit or generated ID can resolve to the original row even when
/// the decimal spellings in its fingerprint changed. Keep its original
/// fingerprint and evidence in that case. Real enrichments still pass
/// through the usual merge and review rules.
pub(super) fn merge_fingerprint<'a>(
    format: Option<&str>,
    stored: &'a Fields,
    incoming: &Record,
    requested: &'a str,
) -> &'a str {
    let Some(Sql::Text(old)) = stored.get("fingerprint") else {
        return requested;
    };
    if old == requested
        || !truthy(stored.get("external_id"))
        || stored.get("external_id") != incoming.fields.get("external_id")
    {
        return requested;
    }
    let Some(format) = format.and_then(Format::from_source_format) else {
        return requested;
    };
    if same_receipt(format, stored, incoming)
        || (matches!(format, Format::Csv | Format::Json)
            && precise(incoming)
            && movement(stored) == movement(&incoming.fields)
            && generic::referenced_quantities(stored, old))
    {
        old
    } else {
        requested
    }
}

fn same_receipt(format: Format, stored: &Fields, incoming: &Record) -> bool {
    precise(incoming)
        && proof(format, stored).is_some_and(|prior| proof(format, &incoming.fields) == Some(prior))
}

/// The merge proposes a complete quote at equal price priority. A repeat
/// of the same exchange or statement row must not invalidate journals
/// just for writing the same values. Keep changes to quote provenance,
/// settlement and newly learned evidence. Mapped ledger, reconciliation
/// and document imports have separate refresh and attachment semantics. An
/// import that keeps the book's rows, as Smart Import does, counts no repeat
/// of any reader as an update.
pub(super) fn unchanged(
    screen: Option<&changed::Screen<'_>>,
    stored: &Fields,
    incoming: &Record,
    changes: &Fields,
) -> bool {
    if changes.is_empty() {
        return true;
    }
    let Some(screen) = screen else { return false };
    let format = screen.format.and_then(Format::from_source_format);
    let statement = format.is_some_and(|f| {
        matches!(
            f,
            Format::Csv | Format::Json | Format::LedgerLive | Format::History(_)
        ) || f.migration()
            || exchange_api::file_exchange(f)
    });
    let keeps = screen.changed_rows == Some(ChangedRows::Skip);
    if !(screen.sync || statement || keeps) || !incoming.binding_errors.is_empty() {
        return false;
    }
    changes.iter().all(|(field, proposed)| {
        if stored.get(field) == Some(proposed) {
            return true;
        }
        match field.as_str() {
            "fiat_rate_exact" | "fiat_value_exact" => {
                matches!((stored.get(field), proposed),
                    (Some(Sql::Text(a)), Sql::Text(b)) if decimal(a) == decimal(b))
            }
            "raw_json" if incoming.fields.get(field) == Some(proposed) => {
                format.is_some_and(|f| same_receipt(f, stored, incoming))
            }
            _ => false,
        }
    })
}

/// Query by indexed profile time. Only original members of this format's
/// batches can supply evidence, never a skipped import or another profile.
pub(super) fn previous(
    conn: &Connection,
    profile: &str,
    wallet: Option<&str>,
    format: Format,
    at: &str,
) -> Result<Vec<Fields>, AppError> {
    query_fields(conn,
        "SELECT t.id,t.wallet_id,t.external_id,t.fingerprint,t.occurred_at,t.direction,t.asset,t.amount,t.fee,
                t.amount_includes_fee,t.kind,t.counterparty,t.description,t.payment_hash,t.payment_hash_source,
                t.privacy_boundary,t.confirmed_at,t.swap_refund_funding_txid,
                t.swap_refund_funding_vout,t.fiat_currency,t.fiat_value_exact,t.fiat_rate_exact,
                t.pricing_source_kind,t.raw_json,t.excluded
         FROM transactions t WHERE t.profile_id=?1 AND t.occurred_at=?2 AND (?3 IS NULL OR t.wallet_id=?3)
           AND EXISTS (SELECT 1 FROM import_batch_transactions bt
             JOIN import_batches b ON b.id=bt.batch_id WHERE bt.transaction_id=t.id
             AND b.profile_id=t.profile_id AND b.wallet_id=t.wallet_id AND (b.source_format=?4
               OR (?3 IS NOT NULL AND ?4 IN ('csv','json') AND b.source_format IN ('csv','json')
                 AND t.payment_hash IS NOT NULL AND COALESCE(t.external_id,'')='')))
         ORDER BY t.created_at,t.id",
         params![profile,at,wallet,format.name()])
}

pub(super) fn conflicting_export() -> AppError {
    AppError::new("validation", "This export conflicts with an earlier transaction.")
        .with_hint("Check the original account, reference, date and amounts. Use separate wallets for different accounts. For a corrected statement, review the earlier import before replacing it.")
}

/// The tax readers derive swap IDs from the complete row. A shifted date
/// therefore changes every leg's ID. Compare the original trade reference
/// across the entire history, independently of prices subsequently edited.
#[derive(Default)]
pub(super) struct SwapReferences(BTreeMap<(String, String), BTreeSet<Proof>>);

impl SwapReferences {
    fn supported(format: Format) -> bool {
        // Poloniex reports the parent order, not a unique execution.
        format.migration()
            || matches!(format, Format::History(source) if source != history::Source::Poloniex)
    }

    fn receipt(format: Format, value: &str) -> Option<((String, String), Proof)> {
        let mut original: Json = serde_json::from_str(value).ok()?;
        let key = tax_platform::trade_reference(format, &mut original)?;
        if matches!(format, Format::History(_)) {
            // Every leg has a different display mark for the same execution.
            let cells = original.as_object_mut()?;
            cells.remove(table_match::SOURCE_ROW);
            cells.remove(history::OFFSET);
        }
        canonical_cells(format, &mut original);
        original.sort_all_objects();
        Some((key, Sha256::digest(original.to_string().as_bytes()).into()))
    }

    pub(super) fn load(
        conn: &Connection,
        profile: &str,
        wallet: Option<&str>,
        format: Format,
    ) -> Result<Self, AppError> {
        let mut references = Self::default();
        if Self::supported(format) {
            let mut query = conn.prepare_cached(
                "SELECT DISTINCT t.raw_json FROM transactions t
                 WHERE t.profile_id=?1 AND (?2 IS NULL OR t.wallet_id=?2)
                   AND t.external_id GLOB ?3 AND EXISTS (
                     SELECT 1 FROM import_batch_transactions bt
                     JOIN import_batches b ON b.id=bt.batch_id WHERE bt.transaction_id=t.id
                       AND b.profile_id=t.profile_id AND b.wallet_id=t.wallet_id AND b.source_format=?4)"
            ).map_err(database_error)?;
            let rows = query
                .query_map(
                    params![
                        profile,
                        wallet,
                        format!("{}-swap:*", format.migration_kind()),
                        format.name()
                    ],
                    |r| r.get::<_, Option<String>>(0),
                )
                .map_err(database_error)?;
            for row in rows {
                if let Some((key, proof)) = row
                    .map_err(database_error)?
                    .and_then(|v| Self::receipt(format, &v))
                {
                    references.0.entry(key).or_default().insert(proof);
                }
            }
        }
        Ok(references)
    }

    pub(super) fn conflicts(&mut self, format: Format, fields: &Fields) -> bool {
        if !Self::supported(format) || swap(format, &string(fields, "external_id")).is_none() {
            return false;
        }
        Self::receipt(format, &string(fields, "raw_json")).is_some_and(|(key, proof)| {
            // Use the same rule for two versions in one file and for
            // versions submitted in separate runs.
            let prior = self.0.entry(key).or_insert_with(|| BTreeSet::from([proof]));
            !prior.contains(&proof)
        })
    }
}

type Evidence<T> = BTreeMap<Vec<Proof>, Vec<Vec<T>>>;

/// A swap is one occurrence even though it has several transactions. Normal
/// rows are independent, including repeated payments at the same instant.
fn occurrences<'a, T>(format: Format, input: impl Iterator<Item = (T, &'a Fields)>) -> Evidence<T> {
    let mut swaps: BTreeMap<String, Vec<(Proof, T)>> = BTreeMap::new();
    let mut map = Evidence::new();
    for (id, fields) in input {
        let Some(key) = proof(format, fields) else {
            continue;
        };
        if let Some((reference, _)) = swap(format, &string(fields, "external_id")) {
            swaps
                .entry(reference.to_owned())
                .or_default()
                .push((key, id));
        } else {
            map.entry(vec![key]).or_default().push(vec![id]);
        }
    }
    for mut parts in swaps.into_values() {
        parts.sort_by_key(|(key, _)| *key);
        let (key, ids) = parts.into_iter().unzip();
        map.entry(key).or_default().push(ids);
    }
    map
}

/// Claim the actual matching occurrence before the weaker positional
/// fingerprint. A move to another slot must not transfer its price.
fn claim_receipts(
    mut stored: Evidence<String>,
    copies: Evidence<usize>,
    matched: &mut [Option<Option<String>>],
    slots: &mut [Option<String>],
) -> BTreeMap<String, usize> {
    let mut claimed = BTreeMap::new();
    for (key, groups) in copies {
        let Some(candidates) = stored.remove(&key) else {
            continue;
        };
        // Preserve exact existing IDs, even if a later record in the
        // export is the one that claims the stored occurrence.
        let mut available: BTreeSet<_> = candidates.into_iter().collect();
        let mut needs = Vec::new();
        for indices in groups {
            let exact = indices
                .iter()
                .map(|&i| matched[i].clone().flatten())
                .collect::<Option<Vec<_>>>();
            match exact {
                Some(ids) if available.remove(&ids) => {
                    claimed.extend(ids.into_iter().zip(indices));
                }
                _ => needs.push(indices),
            }
        }
        for (indices, ids) in needs.into_iter().zip(available) {
            for (i, id) in indices.into_iter().zip(ids) {
                claimed.insert(id.clone(), i);
                slots[i] = Some(id.clone());
                matched[i] = Some(Some(id));
            }
        }
    }
    claimed
}

fn series(format: Format, id: &str) -> Option<&str> {
    if format == Format::BinanceHistory && id.starts_with("binance:csv:") {
        return Some(
            id.rsplit_once('#')
                .filter(|(_, n)| n.parse::<usize>().is_ok())
                .map_or(id, |(key, _)| key),
        );
    }
    let (base, n) = id.rsplit_once(':')?;
    (base.contains(":economic:") && n.parse::<usize>().is_ok()).then_some(base)
}

/// Only two otherwise equal movements can exchange their generated
/// positions. An account label or remark distinguishes the occurrences,
/// but does not enter the provider's original numbering scheme.
fn numbering_group(format: Format, fields: &Fields) -> Option<String> {
    let external = string(fields, "external_id");
    let base = series(format, &external)?;
    let ignored = match format {
        Format::LedgerLive => "account name",
        Format::BinanceHistory => "remark",
        _ => return Some(base.to_owned()),
    };
    let mut raw = serde_json::from_str::<Json>(&string(fields, "raw_json")).ok()?;
    canonical_cells(format, &mut raw);
    raw.as_object_mut()?
        .retain(|name, _| river::column(name) != ignored);
    raw.sort_all_objects();
    Some(json!([movement(fields), raw]).to_string())
}

/// When B, A replaces an earlier A, the first ordinal belongs to A. Allocate
/// B one of the positions actually witnessed by the new statement, even when
/// the older occurrence now uses another spelling of its date or quantity.
fn displaced(
    format: Format,
    records: &mut std::borrow::Cow<'_, [Record]>,
    incoming: &[usize],
    rows: &[Fields],
    matched: &mut [Option<Option<String>>],
    slots: &mut [Option<String>],
    claimed: &BTreeMap<String, usize>,
) -> Result<(), AppError> {
    let owner = |i: usize| {
        matched[i]
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|id| claimed.get(id))
            .copied()
    };
    let moves: Vec<_> = incoming
        .iter()
        .copied()
        .filter(|&i| {
            owner(i).is_some_and(|j| i != j) && truthy(records[i].fields.get("external_id"))
        })
        .collect();
    if moves.is_empty() {
        return Ok(());
    }

    let mut used: BTreeSet<_> = rows.iter().map(|row| string(row, "external_id")).collect();
    let mut counts = BTreeMap::<_, usize>::new();
    for &i in incoming {
        let fields = &records[i].fields;
        if let Some(key) = numbering_group(format, fields) {
            *counts.entry(key).or_default() += 1;
        }
        // A receipt that has moved to an earlier stored position releases
        // its incoming ordinal. Keep any slot already reserved by another row.
        if owner(i).is_none() {
            used.insert(string(fields, "external_id"));
        }
    }

    let mut next = BTreeMap::new();
    for i in moves {
        let record = &records[i];
        let id = string(&record.fields, "external_id");
        let base = series(format, &id).ok_or_else(conflicting_export)?;
        let key = numbering_group(format, &record.fields).ok_or_else(conflicting_export)?;
        let last = counts[&key];
        let index = next.entry(base.to_owned()).or_insert(1);
        let replacement = loop {
            if *index > last {
                return Err(conflicting_export());
            }
            let number = *index;
            *index += 1;
            let position = match (format, number) {
                (Format::BinanceHistory, 1) => base.to_string(),
                (Format::BinanceHistory, _) => format!("{base}#{number}"),
                _ => format!("{base}:{number}"),
            };
            if used.insert(position.clone()) {
                break position;
            }
        };
        let mut copy = record.with_external_id(&replacement);
        let reference = string(&record.fields, "pricing_external_ref");
        if reference == id {
            copy.fields
                .insert("pricing_external_ref".into(), Sql::Text(replacement));
        } else if let Some(price_base) =
            series(format, &reference).filter(|_| reference.contains(":economic:"))
        {
            copy.fields.insert(
                "pricing_external_ref".into(),
                Sql::Text(format!("{price_base}:{}", *index - 1)),
            );
        }
        records.to_mut()[i] = copy;
        slots[i] = None;
        matched[i] = None;
    }
    Ok(())
}

fn eligible(r: &Record, format: Format) -> bool {
    let external = string(&r.fields, "external_id");
    if external.is_empty() {
        matches!(
            format,
            Format::Csv
                | Format::Json
                | Format::Ledger
                | Format::River
                | Format::CoinTracking
                | Format::Blockpit
        )
    } else {
        swap(format, &external).is_some()
            || (format == Format::BinanceHistory && external.starts_with("binance:csv:"))
            || synthetic_csv_identity(&external, &string(&r.fields, "raw_json")).is_some()
    }
}

#[derive(Default)]
pub(super) struct Alignment {
    pub positions: BTreeMap<usize, String>,
    pub corrections: BTreeMap<usize, Fields>,
    pub excluded: BTreeMap<String, Py>,
}

pub(super) fn align(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    records: &mut std::borrow::Cow<'_, [Record]>,
    matched: &mut [Option<Option<String>>],
    slots: &mut [Option<String>],
    format: Option<&str>,
) -> Result<Alignment, AppError> {
    let mut positions = BTreeMap::new();
    let Some(format) = format.and_then(Format::from_source_format) else {
        return Ok(Alignment::default());
    };
    if format == Format::LedgerLive {
        ledgerlive::align_accounts(conn, wallet, records, matched, &mut positions)?;
    }
    let mut references = SwapReferences::load(conn, profile, Some(wallet), format)?;
    let mut groups = BTreeMap::<String, Vec<usize>>::new();
    let generic = matches!(format, Format::Csv | Format::Json);
    let mut payments = BTreeMap::new();
    let mut copies = BTreeMap::new();
    let mut expected = BTreeMap::new();
    let mut corrections = BTreeMap::new();
    for (i, r) in records.iter().enumerate() {
        if references.conflicts(format, &r.fields) {
            return Err(conflicting_export());
        }
        if eligible(r, format) && precise(r) {
            let f = &r.fields;
            let mut at = string(f, "occurred_at");
            let hash = string(f, "payment_hash");
            if generic
                && !truthy(f.get("external_id"))
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                let key = (hash, string(f, "direction"), string(f, "asset"));
                let first = *payments.entry(key).or_insert(i);
                if first != i {
                    let other = &records[first].fields;
                    if generic::payment_key(other) != generic::payment_key(f)
                        || other.get("amount_includes_fee") != f.get("amount_includes_fee")
                        || extra_fields(format, other) != extra_fields(format, f)
                    {
                        return Err(conflicting_export());
                    }
                    copies.insert(i, first);
                    continue;
                }
                if let Some(old) = generic::previous_payment(conn, wallet, f)? {
                    if generic::payment_key(&old) != generic::payment_key(f) {
                        if matched[i].is_some() {
                            // An explicit choice to add this leg must never
                            // update an unrelated payment at the new time.
                            positions.insert(
                                i,
                                free_position(
                                    conn,
                                    wallet,
                                    r,
                                    &mut BTreeMap::new(),
                                    &mut BTreeSet::new(),
                                )?,
                            );
                        }
                        matched[i] = None;
                        corrections.insert(i, old);
                        continue;
                    }
                    // Reuse the full receipt and decimal verification at
                    // the original instant. Require this particular row.
                    at = string(&old, "occurred_at");
                    expected.insert(i, string(&old, "id"));
                }
            }
            groups.entry(at).or_default().push(i);
        }
    }
    // Bound attempts to reconstruct old positional fingerprints. Direct
    // matches and the ordinary source-cell check do not spend this budget.
    let mut budget = 100_000usize.saturating_add(records.len().saturating_mul(64));
    let mut excluded = BTreeMap::new();
    for (at, incoming) in groups {
        let mut rows = previous(conn, profile, Some(wallet), format, &at)?;
        if rows.is_empty() {
            continue;
        }
        if generic {
            verified_generic(conn, &mut rows, records, &incoming, matched, &mut budget)?;
        }
        let stored = occurrences(format, rows.iter().map(|row| (string(row, "id"), row)));
        let copies = occurrences(format, incoming.iter().map(|&i| (i, &records[i].fields)));
        let mut claimed = claim_receipts(stored, copies, matched, slots);
        if generic || matches!(format, Format::Ledger | Format::River) {
            claim_payments(
                format,
                &rows,
                &incoming,
                matched,
                &mut claimed,
                &mut positions,
                records,
            )?;
        }
        displaced(format, records, &incoming, &rows, matched, slots, &claimed)?;
        let by_id: BTreeMap<_, _> = rows.iter().map(|row| (string(row, "id"), row)).collect();
        let remaining: BTreeSet<_> = rows
            .iter()
            .filter(|row| {
                !truthy(row.get("external_id")) && !claimed.contains_key(&string(row, "id"))
            })
            .map(|row| movement(row).to_string())
            .collect();
        let mut reserved = None;
        let mut next = BTreeMap::new();
        for &i in &incoming {
            let r = &records[i];
            let hit = matched[i].as_ref().and_then(Option::as_ref);
            // A receipt match bypasses the later fingerprint lookup. Keep
            // the exclusion notice while the original row is available.
            if let Some(id) = &slots[i] {
                if let Some(notice) = by_id
                    .get(id)
                    .and_then(|row| legacy::excluded_notice(Some(format.name()), row))
                {
                    excluded.insert(id.clone(), notice);
                }
            }
            if hit.is_some_and(|id| claimed.get(id) == Some(&i)) {
                continue;
            }
            if format.migration()
                && !truthy(r.fields.get("external_id"))
                && remaining.contains(&movement(&r.fields).to_string())
            {
                return Err(conflicting_export());
            }
            let Some(id) = hit else { continue };
            let old = by_id.get(id);
            if truthy(r.fields.get("external_id")) {
                if let Some(old) = old {
                    let prior = account(format, old);
                    let current = account(format, &r.fields);
                    if !prior.is_empty() && !current.is_empty() && prior != current {
                        return Err(conflicting_export());
                    }
                }
                continue;
            }

            // A new payment may have another payment hash yet exactly the same
            // timestamp, amount and fee. A positional hit cannot override that
            // evidence, or absorb a row another receipt has already claimed.
            let payment = string(&r.fields, "payment_hash");
            let different = !payment.is_empty()
                && old.is_some_and(|row| {
                    truthy(row.get("payment_hash")) && string(row, "payment_hash") != payment
                });
            if different || claimed.get(id).is_some_and(|&owner| owner != i) {
                let taken = reserved.get_or_insert_with(|| {
                    incoming
                        .iter()
                        // A receipt redirected to an older occurrence has
                        // released its position for the new payment.
                        .filter(|&&j| slots[j].is_none() && !positions.contains_key(&j))
                        .map(|&j| fingerprint(wallet, &records[j]))
                        .collect()
                });
                positions.insert(i, free_position(conn, wallet, r, &mut next, taken)?);
                matched[i] = None;
            }
        }
    }
    for (i, id) in expected {
        if matched[i].as_ref().and_then(Option::as_ref) != Some(&id) {
            return Err(conflicting_export());
        }
    }
    for (i, first) in copies {
        matched[i] = matched[first].clone();
        slots[i] = slots[first].clone();
        let fp = positions
            .get(&first)
            .cloned()
            .unwrap_or_else(|| fingerprint(wallet, &records[first]));
        positions.insert(i, fp);
        if let Some(row) = corrections.get(&first).cloned() {
            corrections.insert(i, row);
        }
    }
    Ok(Alignment {
        positions,
        corrections,
        excluded,
    })
}
