//! Re-importing a newer export (docs/reference/imports.md#re-importing-a-newer-export).
//!
//! A row that matches no stored row is normally new. Two kinds of unmatched
//! rows look like a stored row instead, and neither is merged by guessing:
//!
//! - **re-identified**: the same date, direction, asset, amount and fee as a
//!   row an earlier run of the same file format stored in this wallet, under
//!   another id. An optional id column that appeared or disappeared, or a
//!   changed date format can do this when the original receipt is insufficient
//!   to prove it is the same row (see `repeat`).
//! - **corrected**: the id, direction and asset of a stored row, with another
//!   amount or fee: the provider corrected the row, or it is a second row
//!   under that id.
//!
//! Without the user's choice (`changed_rows`) the import refuses and writes
//! nothing. `skip` keeps what the book has and imports the other rows;
//! `import` stores them as separate transactions. A stored row answers for
//! at most one file row, and only rows stored before this import count.
//!
//! Every identical copy of a row in the export gets the same answer. A
//! `skip` is remembered for that stored row and that exact incoming row (the
//! wallet's `changed_rows_kept`), so the same difference does not ask again
//! on the next import or sync; a new difference does, and so does the same
//! one once the batch that recorded the answer is rolled back. Runs with
//! no inserted rows have no rollback members and retain their answers.
//!
//! A matched row whose provider values differ where the import never
//! overwrites them (a fee an exchange price relaxed, a date, a kind) is
//! reported in `corrections_ignored`, as is the amount and fee of a corrected
//! row the user chose to skip.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::collections::BTreeSet;

/// The user's answer to rows that match no stored row but look like one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangedRows {
    /// Keep the stored rows; the export's copies are not imported.
    Skip,
    /// The rows are separate transactions; import them.
    Import,
    /// Interactive answers name the unresolved differences the user saw.
    ReviewedSkip([u8; 32]),
    ReviewedImport([u8; 32]),
}

impl ChangedRows {
    pub fn parse(value: &str) -> Result<Self, AppError> {
        match kassiber_pytext::lower(kassiber_pytext::strip(value)).as_str() {
            "skip" => Ok(Self::Skip),
            "import" => Ok(Self::Import),
            _ => Err(AppError::new(
                "validation",
                "changed_rows must be 'skip' or 'import'",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip | Self::ReviewedSkip(_) => "skip",
            Self::Import | Self::ReviewedImport(_) => "import",
        }
    }

    /// The paired desktop sends both fields. Keep an unbound explicit
    /// choice available to older JSONL clients and the CLI.
    pub fn desktop(args: &Py) -> Result<Option<Self>, AppError> {
        use kassiber_envelope::get;
        let invalid = || AppError::new("validation", "Invalid answer to the import review");
        let value = match get(args, "changed_rows") {
            None | Some(Py::Null) => None,
            Some(Py::Str(s)) => Some(Self::parse(s.as_str().ok_or_else(invalid)?)?),
            _ => return Err(AppError::new("validation", "changed_rows must be a string")),
        };
        let Some(token) = get(args, "changed_rows_digest") else {
            return Ok(value);
        };
        let Py::Str(text) = token else {
            return Err(invalid());
        };
        let token = text
            .as_str()
            .filter(|s| s.len() == 43)
            .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(invalid)?;
        match value {
            Some(Self::Skip) => Ok(Some(Self::ReviewedSkip(token))),
            Some(Self::Import) => Ok(Some(Self::ReviewedImport(token))),
            _ => Err(invalid()),
        }
    }

    fn token(self) -> Option<[u8; 32]> {
        match self {
            Self::ReviewedImport(token) | Self::ReviewedSkip(token) => Some(token),
            Self::Skip | Self::Import => None,
        }
    }
}

/// What a re-import screens: the format whose earlier runs a re-identified
/// row is compared with (`None` for an API sync, whose ids are the
/// exchange's own), and the user's answer, if any.
pub(super) struct Screen<'a> {
    pub format: Option<&'a str>,
    pub changed_rows: Option<ChangedRows>,
    /// An exchange API sync rather than a file import (the refusal's advice).
    pub sync: bool,
}

#[derive(Clone)]
pub(super) enum Conflict {
    Reidentified(Fields),
    Corrected(Fields),
}

impl Conflict {
    pub fn stored(&self) -> &Fields {
        match self {
            Conflict::Reidentified(stored) | Conflict::Corrected(stored) => stored,
        }
    }
}

/// A conflict and whether an earlier `skip` already answered it.
#[derive(Clone)]
pub(super) struct Found {
    pub conflict: Conflict,
    pub remembered: bool,
    /// The incoming row's identity and values (`incoming_key`).
    pub key: String,
}

/// The wallet config key holding remembered `skip` answers:
/// `{stored transaction id: [{"key": incoming_key, "batch": import run}, ...]}`.
/// An answer stands while its run is in the book (`batch` null: the run
/// stored no row, so there is nothing to roll back).
pub const KEPT: &str = "changed_rows_kept";
/// Remembered answers per stored row; older ones are dropped first.
const KEPT_PER_ROW: usize = 16;

/// The incoming row's identity and values, shared by saved and interactive
/// answers. A legacy digest cannot attest to the price or payment identity.
fn incoming_key(r: &Record, format: Option<&str>) -> (String, String) {
    let identity = json!([
        string(&r.fields, "external_id"),
        string(&r.fields, "occurred_at"),
        string(&r.fields, "direction"),
        string(&r.fields, "asset"),
        integer_or_zero(r.fields.get("amount")),
        integer_or_zero(r.fields.get("fee")),
        format
            .and_then(Format::from_source_format)
            .map(|f| repeat::account(f, &r.fields))
            .unwrap_or_default(),
    ]);
    let value = json!([
        "incoming-v2",
        identity,
        string(&r.fields, "kind"),
        string(&r.fields, "payment_hash"),
        integer_or_zero(r.fields.get("amount_includes_fee")),
        string(&r.fields, "fiat_currency"),
        repeat::decimal(&string(&r.fields, "fiat_rate_exact")),
        repeat::decimal(&string(&r.fields, "fiat_value_exact")),
    ]);
    let digest = Sha256::digest(value.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (identity.to_string(), digest)
}

fn wallet_config(conn: &Connection, wallet: &str) -> Result<Json, AppError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    Ok(stored
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Json::is_object)
        .unwrap_or_else(|| json!({})))
}

/// Remembers `skip` answers (stored transaction id, incoming key) on the
/// wallet, each bound to `batch`, the import run that recorded it (`None`
/// when the run inserted no rows and has no rollback members). The caller's
/// write transaction holds it. Answers whose run was rolled back go.
pub(super) fn remember(
    conn: &Connection,
    wallet: &str,
    answers: &[(String, String)],
    batch: Option<&str>,
) -> Result<(), AppError> {
    if answers.is_empty() {
        return Ok(());
    }
    let mut config = wallet_config(conn, wallet)?;
    let live = live_batches(conn, config.get(KEPT))?;
    let kept = config
        .as_object_mut()
        .expect("object config")
        .entry(KEPT)
        .or_insert_with(|| json!({}));
    if !kept.is_object() {
        *kept = json!({});
    }
    for (id, key) in answers {
        let keys = kept
            .as_object_mut()
            .expect("object")
            .entry(id.clone())
            .or_insert_with(|| json!([]));
        if !keys.is_array() {
            *keys = json!([]);
        }
        let list = keys.as_array_mut().expect("array");
        list.retain(|k| kept_key(k, &live).is_some_and(|k| k != key));
        list.push(json!({"key": key, "batch": batch}));
        let excess = list.len().saturating_sub(KEPT_PER_ROW);
        list.drain(..excess);
    }
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id=?",
        params![config::stored_json(&config), wallet],
    )
    .map_err(database_error)?;
    Ok(())
}

/// The import runs that remembered answers name and the book still has.
fn live_batches(conn: &Connection, kept: Option<&Json>) -> Result<BTreeSet<String>, AppError> {
    let named: BTreeSet<&str> = kept
        .and_then(Json::as_object)
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(Json::as_array)
        .flatten()
        .filter_map(|k| k.get("batch").and_then(Json::as_str))
        .collect();
    let mut live = BTreeSet::new();
    for batch in named {
        let found: Option<i64> = conn
            .query_row("SELECT 1 FROM import_batches WHERE id=?", [batch], |r| {
                r.get(0)
            })
            .optional()
            .map_err(database_error)?;
        if found.is_some() {
            live.insert(batch.to_owned());
        }
    }
    Ok(live)
}

/// A remembered answer's key while it stands: its run is still in the book,
/// or the run inserted no rows and the answer has no batch binding.
fn kept_key<'k>(entry: &'k Json, live: &BTreeSet<String>) -> Option<&'k str> {
    let key = entry.get("key")?.as_str()?;
    match entry.get("batch")? {
        Json::Null => Some(key),
        Json::String(batch) if live.contains(batch) => Some(key),
        _ => None,
    }
}

/// The refusal's hint, shared by the CLI and the desktop.
pub const HINT: &str = "Nothing was imported. Run the import again with --changed-rows skip to keep what the book has and import only the other rows, or with --changed-rows import if they are separate transactions. To take the export's values instead, roll back the earlier import (kassiber imports list, then imports rollback) and import this file again.";
/// [`HINT`] for an exchange API sync (`wallets sync-<kind>`).
pub const SYNC_HINT: &str = "Nothing was imported. Compare these amounts with the exchange. Run the sync again with --changed-rows skip to keep the stored rows. Use --changed-rows import only for separate transactions. An API sync has no file import to roll back.";

/// Stored rows of this wallet under the row's id, direction and asset.
fn same_id(conn: &Connection, wallet: &str, r: &Record) -> Result<Vec<Fields>, AppError> {
    query_fields(
        conn,
        "SELECT * FROM transactions WHERE wallet_id=? AND external_id=? AND direction=? AND asset=? ORDER BY created_at, id",
        params![
            wallet,
            string(&r.fields, "external_id"),
            r.fields["direction"],
            r.fields["asset"],
        ],
    )
}

/// Rows an earlier run of `format` stored in this wallet with the row's
/// date, direction, asset, amount and fee under another id.
fn same_economics(
    conn: &Connection,
    wallet: &str,
    format: &str,
    r: &Record,
) -> Result<Vec<Fields>, AppError> {
    let mut candidates = query_fields(
        conn,
        "SELECT DISTINCT t.* FROM transactions t \
         JOIN import_batch_transactions bt ON bt.transaction_id=t.id \
         JOIN import_batches b ON b.id=bt.batch_id \
         WHERE t.wallet_id=?1 AND t.profile_id=(SELECT profile_id FROM wallets WHERE id=?1) \
           AND b.source_format=? AND t.occurred_at=? AND t.direction=? \
           AND t.asset=? AND t.amount=? AND t.fee=? AND COALESCE(t.external_id,'')!=? \
         ORDER BY t.created_at, t.id",
        params![
            wallet,
            format,
            r.fields["occurred_at"],
            r.fields["direction"],
            r.fields["asset"],
            r.fields["amount"],
            r.fields["fee"],
            string(&r.fields, "external_id"),
        ],
    )?;
    if history::by_name(format).is_some() {
        if let Some(reference) = history::Reference::of(&r.fields) {
            candidates.retain(|row| {
                !history::Reference::distinct(
                    Some(&reference),
                    history::Reference::of(row).as_ref(),
                )
            });
        }
    }
    if let Some(venue) = history::HistoryVenue::of(&r.fields) {
        candidates.retain(|row| {
            !history::HistoryVenue::distinct(Some(&venue), history::HistoryVenue::of(row).as_ref())
        });
    }
    Ok(candidates)
}

/// An omitted Gemini output index changes the generated ID. Index the opposite
/// form once per wallet so a corrected amount or date cannot hide the overlap.
fn gemini_credits(
    conn: &Connection,
    wallet: &str,
) -> Result<BTreeMap<(String, String, bool), String>, AppError> {
    let mut statement = conn
        .prepare_cached(
            "SELECT t.id, t.asset, t.raw_json FROM transactions t
             WHERE t.wallet_id=?1 AND t.direction='inbound'
               AND EXISTS (SELECT 1 FROM import_batch_transactions bt
                 JOIN import_batches b ON b.id=bt.batch_id WHERE bt.transaction_id=t.id
                   AND b.wallet_id=t.wallet_id AND b.profile_id=t.profile_id AND b.source_format=?2)
             ORDER BY t.created_at, t.id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![wallet, history::Source::Gemini.name()], read_fields)
        .map_err(database_error)?;
    let mut credits = BTreeMap::new();
    for row in rows {
        let row = row.map_err(database_error)?;
        if let Some((asset, hash, indexed)) = history::gemini_credit(&row) {
            credits
                .entry((asset, hash, !indexed))
                .or_insert_with(|| string(&row, "id"));
        }
    }
    Ok(credits)
}

/// The rows of this import that look like an unclaimed stored row, keyed by
/// their index. `matched` holds, per record, the stored row its ordinary
/// lookup matched (`Some(None)` for a row matched without a stored id at
/// hand), or `None` for an unmatched row.
pub(super) fn conflicts(
    conn: &Connection,
    wallet: &str,
    records: &[Record],
    matched: &[Option<Option<String>>],
    screen: &Screen<'_>,
    mut payment_corrections: BTreeMap<usize, Fields>,
) -> Result<BTreeMap<usize, Found>, AppError> {
    let mut claimed: BTreeSet<String> = matched.iter().flatten().flatten().cloned().collect();
    let kept = wallet_config(conn, wallet)?
        .get(KEPT)
        .cloned()
        .unwrap_or(Json::Null);
    // An answer whose import run was rolled back asks again.
    let live = live_batches(conn, Some(&kept))?;
    let remembered = |conflict: &Conflict, key: &str| {
        kept.get(string(conflict.stored(), "id"))
            .and_then(Json::as_array)
            .is_some_and(|keys| keys.iter().any(|k| kept_key(k, &live) == Some(key)))
    };
    let mut found = BTreeMap::new();
    let credits = if screen.format == Some(history::Source::Gemini.name())
        && records
            .iter()
            .zip(matched)
            .any(|(r, m)| m.is_none() && history::gemini_credit(&r.fields).is_some())
    {
        Some(gemini_credits(conn, wallet)?)
    } else {
        None
    };
    // The stored rows a matched table's file rows became, read once and only
    // when such a row is new under its present reading (`table_match`).
    let marks: Vec<Option<String>> = records
        .iter()
        .zip(matched)
        .map(|(r, m)| {
            m.is_none()
                .then(|| table_match::source_key(&r.fields))
                .flatten()
        })
        .collect();
    let sources = if marks.iter().any(Option::is_some) {
        table_match::same_source_rows(conn, wallet)?
    } else {
        Default::default()
    };
    // Every identical copy of an incoming row gets the first copy's answer.
    let mut by_key: BTreeMap<String, Found> = BTreeMap::new();
    for (index, r) in records.iter().enumerate() {
        if matched[index].is_some() {
            continue;
        }
        let (key, digest) = incoming_key(r, screen.format);
        if let Some(first) = by_key.get(&key) {
            // The first revision already claimed its stored row. A second,
            // contradictory revision must not slip through as a new payment.
            if first.key != digest {
                return Err(repeat::conflicting_export());
            }
            found.insert(index, first.clone());
            continue;
        }
        let mut record = |index: usize, conflict: Conflict| {
            let item = Found {
                remembered: remembered(&conflict, &digest),
                conflict,
                key: digest.clone(),
            };
            by_key.insert(key.clone(), item.clone());
            found.insert(index, item);
        };
        if let Some(row) = payment_corrections.remove(&index) {
            claimed.insert(string(&row, "id"));
            record(index, Conflict::Corrected(row));
            continue;
        }
        let mut free = |candidates: Vec<Fields>| {
            let row = candidates
                .into_iter()
                .find(|row| !claimed.contains(&string(row, "id")));
            if let Some(row) = &row {
                claimed.insert(string(row, "id"));
            }
            row
        };
        if !string(&r.fields, "external_id").is_empty() {
            if let Some(row) = free(same_id(conn, wallet, r)?) {
                record(index, Conflict::Corrected(row));
                continue;
            }
        }
        if let Some(format) = screen.format {
            if let Some(row) = free(same_economics(conn, wallet, format, r)?) {
                record(index, Conflict::Reidentified(row));
                continue;
            }
        }
        // A Gemini credit with a missing output, or the same file row
        // booked earlier under another reading.
        let credit = credits
            .as_ref()
            .and_then(|c| c.get(&history::gemini_credit(&r.fields)?));
        let previous = marks[index].iter().filter_map(|m| sources.get(m)).flatten();
        for id in credit.into_iter().chain(previous) {
            if let Some(row) = free(stored_row(conn, id)?.into_iter().collect()) {
                record(index, Conflict::Corrected(row));
                break;
            }
        }
    }
    Ok(found)
}

fn btc(value: Option<&Sql>) -> String {
    msat_to_btc(integer_or_zero(value))
}

/// One `corrections_ignored` entry.
pub(super) fn entry(stored: &Fields, field: &str, kept: String, file: String) -> Py {
    dict([
        ("transaction_id", s(string(stored, "id"))),
        ("external_id", s(string(stored, "external_id"))),
        ("field", s(field)),
        ("stored", s(kept)),
        ("file", s(file)),
    ])
}

/// The provider values of `r` the stored row keeps: the amount and fee of a
/// skipped correction, and for a matched row under the same id any fee,
/// date or kind the import did not write (`changes`).
pub(super) fn ignored(stored: &Fields, r: &Record, changes: Option<&Fields>) -> Vec<Py> {
    let incoming = &r.fields;
    let written = |key: &str| changes.is_some_and(|c| c.contains_key(key));
    let external = string(incoming, "external_id");
    if changes.is_some() && external.is_empty() && !truthy(incoming.get("payment_hash")) {
        return if written("amount_includes_fee") {
            vec![]
        } else {
            fee_flag_kept(stored, r).into_iter().collect()
        };
    }
    if changes.is_some() && external != string(stored, "external_id") {
        return vec![];
    }
    let mut out = vec![];
    for key in ["amount", "fee"] {
        if changes.is_none() || key == "fee" {
            let (old, new) = (
                integer_or_zero(stored.get(key)),
                integer_or_zero(incoming.get(key)),
            );
            if old != new && !written(key) {
                out.push(entry(
                    stored,
                    key,
                    btc(stored.get(key)),
                    btc(incoming.get(key)),
                ));
            }
        }
    }
    let (old, new) = (
        string(stored, "occurred_at"),
        string(incoming, "occurred_at"),
    );
    if !new.is_empty() && old != new && !written("occurred_at") {
        out.push(entry(stored, "occurred_at", old, new));
    }
    let (old, new) = (string(stored, "kind"), string(incoming, "kind"));
    if !old.is_empty() && !new.is_empty() && old != new && !written("kind") {
        out.push(entry(stored, "kind", old, new));
    }
    if changes.is_some() && !written("amount_includes_fee") {
        out.extend(fee_flag_kept(stored, r));
    }
    out
}

/// A fee-inclusive send (`FEE_INCLUSIVE_REPAIR`) the stored row keeps with
/// its fee on top.
pub(super) fn fee_flag_kept(stored: &Fields, r: &Record) -> Option<Py> {
    let flag = |fields: &Fields| integer_or_zero(fields.get("amount_includes_fee")) != 0;
    (r.fee_inclusive_repair && flag(&r.fields) && !flag(stored))
        .then(|| entry(stored, "amount_includes_fee", "false".into(), "true".into()))
}

/// Bind a desktop answer to every unresolved difference, including those
/// beyond the examples in the error. A retry may reorder provider pages.
/// Count repeated rows and bind both the stored and incoming economics.
fn review_token(wallet: &str, screen: &Screen<'_>, found: &BTreeMap<usize, Found>) -> [u8; 32] {
    let mut entries = Vec::new();
    for item in found.values().filter(|item| !item.remembered) {
        let stored = item.conflict.stored();
        let row = json!([
            string(stored, "profile_id"),
            string(stored, "wallet_id"),
            string(stored, "id"),
            string(stored, "external_id"),
            string(stored, "occurred_at"),
            integer_or_zero(stored.get("amount")),
            integer_or_zero(stored.get("fee")),
            integer_or_zero(stored.get("amount_includes_fee")),
            matches!(item.conflict, Conflict::Corrected(_)),
            item.key,
        ]);
        entries.push(Sha256::digest(row.to_string().as_bytes()));
    }
    entries.sort_unstable();
    let mut digest = Sha256::new();
    digest.update(json!(["changed-rows-v1", wallet, screen.format, screen.sync]).to_string());
    for entry in entries {
        digest.update(entry);
    }
    digest.finalize().into()
}

/// A saved skip does not appear in a later question. Only an explicit
/// unbound import with no open question can override it.
pub(super) fn review(
    wallet: &str,
    screen: &Screen<'_>,
    records: &[Record],
    found: &BTreeMap<usize, Found>,
) -> Result<(), AppError> {
    let expected = screen.changed_rows.and_then(ChangedRows::token);
    if !found.values().any(|item| !item.remembered) {
        if expected.is_some() {
            return Err(AppError::new(
                "validation",
                "The rows awaiting review have changed. Start the import again.",
            ));
        }
        return Ok(());
    }
    if screen.changed_rows.is_some() && expected.is_none() {
        return Ok(());
    }
    let token = review_token(wallet, screen, found);
    if expected != Some(token) {
        return Err(refusal(records, found, screen.sync, token));
    }
    Ok(())
}

/// The refusal for rows the user has not decided on.
fn refusal(
    records: &[Record],
    found: &BTreeMap<usize, Found>,
    sync: bool,
    token: [u8; 32],
) -> AppError {
    // Rows an earlier answer covers do not ask again.
    let found: BTreeMap<usize, Conflict> = found
        .iter()
        .filter(|(_, f)| !f.remembered)
        .map(|(i, f)| (*i, f.conflict.clone()))
        .collect();
    let found = &found;
    let reidentified = found
        .values()
        .filter(|c| matches!(c, Conflict::Reidentified(_)))
        .count();
    let corrected = found.len() - reidentified;
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut parts = vec![];
    if reidentified > 0 {
        parts.push(format!(
            "this export identifies {} differently from the earlier import (same date, direction, asset, amount and fee as a stored row under another id)",
            plural(reidentified, "row", "rows")
        ));
    }
    if corrected > 0 {
        let first = found.iter().find_map(|(index, c)| match c {
            Conflict::Corrected(stored) => Some((&records[*index], stored)),
            Conflict::Reidentified(_) => None,
        });
        let example = first
            .map(|(r, stored)| {
                let field = if integer_or_zero(stored.get("amount"))
                    != integer_or_zero(r.fields.get("amount"))
                {
                    "amount"
                } else {
                    "fee"
                };
                format!(
                    "; first '{}': {} {} in the book, {} {}",
                    if truthy(stored.get("external_id")) {
                        string(stored, "external_id")
                    } else {
                        "payment".to_owned()
                    },
                    field,
                    btc(stored.get(field)),
                    btc(r.fields.get(field)),
                    if sync {
                        "at the exchange"
                    } else {
                        "in the file"
                    },
                )
            })
            .unwrap_or_default();
        parts.push(format!(
            "{}{example}",
            if found
                .keys()
                .any(|i| table_match::source_key(&records[*i].fields).is_some())
            {
                format!(
                    "{} imported before with another amount, date, fee or direction",
                    plural(corrected, "row was", "rows were")
                )
            } else {
                format!(
                    "{} the id of a stored row with another amount or fee",
                    plural(corrected, "row has", "rows have")
                )
            }
        ));
    }
    let mut message = parts.join("; ");
    if let Some(first) = message.get(..1) {
        message = first.to_uppercase() + &message[1..];
    }
    let shown = found
        .iter()
        .take(20)
        .map(|(index, c)| {
            let (kind, stored) = match c {
                Conflict::Reidentified(stored) => ("reidentified", stored),
                Conflict::Corrected(stored) => ("corrected", stored),
            };
            let r = &records[*index];
            dict([
                ("row", Py::from(*index as i64 + 1)),
                ("kind", s(kind)),
                ("external_id", s(string(&r.fields, "external_id"))),
                ("transaction_id", s(string(stored, "id"))),
                ("stored_external_id", s(string(stored, "external_id"))),
                ("asset", s(string(&r.fields, "asset"))),
                ("occurred_at", s(string(&r.fields, "occurred_at"))),
                ("stored_amount", s(btc(stored.get("amount")))),
                ("file_amount", s(btc(r.fields.get("amount")))),
                ("stored_fee", s(btc(stored.get("fee")))),
                ("file_fee", s(btc(r.fields.get("fee")))),
            ])
        })
        .collect();
    AppError::new("import_changed_rows", message)
        .with_hint(if sync { SYNC_HINT } else { HINT })
        .with_details(dict([
            ("reidentified", Py::from(reidentified as i64)),
            ("corrected", Py::from(corrected as i64)),
            ("rows", Py::List(shown)),
            // Use an opaque local digest. Hex digests resemble chain
            // transaction IDs in the daemon's private error projection.
            ("changed_rows_digest", s(URL_SAFE_NO_PAD.encode(token))),
        ]))
}

/// The result's `changed_rows` block, when the import met any.
pub(super) fn summary(
    choice: Option<ChangedRows>,
    reidentified: i64,
    corrected: i64,
) -> Option<Py> {
    let choice = choice.filter(|_| reidentified + corrected > 0)?;
    Some(dict([
        ("action", s(choice.as_str())),
        ("reidentified", Py::from(reidentified)),
        ("corrected", Py::from(corrected)),
    ]))
}

/// Numbers identical ID-less rows of a generic file (docs/reference/imports.md#generic-transaction-imports):
/// the first occurrence keeps the identity earlier builds gave every copy,
/// so re-importing an already imported file adds only the copies they
/// merged; later ones become `occurrence:<n>`.
pub(super) fn number_occurrences(records: &mut [Record]) {
    let mut seen: BTreeMap<String, i64> = BTreeMap::new();
    for r in records.iter_mut() {
        if r.deferred.is_some()
            || r.fingerprint_identity.is_some()
            || !string(&r.fields, "external_id").is_empty()
        {
            continue;
        }
        let n = seen.entry(fingerprint("", r)).or_default();
        *n += 1;
        if *n > 1 {
            r.fingerprint_identity = Some(format!("occurrence:{n}"));
        }
    }
}
