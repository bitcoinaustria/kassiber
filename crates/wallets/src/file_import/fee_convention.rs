//! Whether a send's amount already includes its fee, as the file states it.
//!
//! A row with an amount and a fee fits both readings: 25,418 sat with a
//! 418 sat fee is either the whole debit (25,000 left) or what was sent with
//! the fee on top (25,836 left). Dedicated importers know their export's
//! reading; the generic routes (CSV/JSON, the column-mapped or template
//! ledger, document drafts) cannot know it, so an
//! outgoing row with a fee in its own asset must say it: a valid
//! `amount_includes_fee` in the row, or the file-wide statement the import
//! passes ([`FILE_STATEMENT`]) for rows that leave it blank. Kassiber never
//! picks one for them (`fee_convention_unstated`).
use super::*;
use kassiber_envelope::{dict, s};

/// The file-wide statement a run puts on each row it reads, for rows whose
/// own `amount_includes_fee` is blank. Never stored.
pub(super) const FILE_STATEMENT: &str = "_kassiber_file_amount_includes_fee";
/// The statement a row took from the file-wide one, kept in its stored raw
/// record: the file said it, so a later reader does not mistake the blank
/// cell for the old default.
pub(super) const STAMP: &str = "_kassiber_amount_includes_fee";

/// `amount_includes_fee` from a file row: `Some` for an explicit true or
/// false, `None` for a blank or absent value. Anything else is refused, so a
/// spelled-out "false" or "0" never moves the fee into the amount.
pub(super) fn statement(value: &str) -> Result<Option<bool>, AppError> {
    match kassiber_pytext::lower(kassiber_pytext::strip(value)).as_str() {
        "" => Ok(None),
        "false" | "0" | "no" => Ok(Some(false)),
        "true" | "1" | "yes" => Ok(Some(true)),
        _ => Err(AppError::new(
            "validation",
            format!(
                "amount_includes_fee must be true or false, not '{}'",
                kassiber_pytext::strip(value)
            ),
        )
        // The hint text is pinned by the frozen Python vectors; a blank
        // cell now falls back to the file's statement (TODO.md).
        .with_hint("Write true, false, 1, 0, yes or no, or leave the column blank for false.")),
    }
}

/// The formats whose files must state the reading of a fee-bearing send.
/// CoinTracking and Blockpit exports define their own reading, which their
/// importer owns (TODO.md).
pub(super) fn required(format: Format) -> bool {
    matches!(
        format,
        Format::Csv | Format::Json | Format::Ledger | Format::Document
    )
}

/// Puts the file-wide statement on every row of a format that reads one;
/// any other format states its own reading and refuses the option.
pub(super) fn apply(
    format: Format,
    stated: Option<bool>,
    rows: &mut [csv::Row],
) -> Result<(), AppError> {
    let Some(stated) = stated else {
        return Ok(());
    };
    if !required(format) {
        return Err(AppError::new(
            "validation",
            format!(
                "{} reads its own export's fees; amount_includes_fee applies only to generic imports",
                format.name()
            ),
        )
        .with_hint("Import the file without amount_includes_fee."));
    }
    for row in rows {
        if let Some(object) = row.data.as_object_mut() {
            object.insert(FILE_STATEMENT.into(), Json::Bool(stated));
        }
    }
    Ok(())
}

/// The refusal for outgoing rows with a fee in their own asset whose file
/// says nothing about the fee's reading.
pub(super) fn require(format: Format, records: &[Record]) -> Result<(), AppError> {
    if !required(format) {
        return Ok(());
    }
    let rows: Vec<usize> = records
        .iter()
        .enumerate()
        // A fee-only row (no amount) reads the same either way.
        .filter(|(_, r)| {
            !r.fee_stated
                && string(&r.fields, "direction") == "outbound"
                && integer_or_zero(r.fields.get("fee")) > 0
                && integer_or_zero(r.fields.get("amount")) > 0
        })
        .map(|(index, _)| index + 1)
        .collect();
    let Some(first) = rows.first() else {
        return Ok(());
    };
    Err(AppError::new(
        "fee_convention_unstated",
        format!(
            "{} outgoing row(s) have a fee, but the file does not say whether the amount already includes it (first: row {first})",
            rows.len()
        ),
    )
    .with_hint("State it for the file: amount_includes_fee true when the amount is the whole debit with the fee in it (as most wallet exports write sends), false when the fee was paid on top. On the CLI pass --amount-includes-fee true|false; a row's own amount_includes_fee column wins over it.")
    .with_details(dict([
        ("format", s(format.name())),
        ("rows", Py::from(rows.len() as i64)),
        ("first_row", Py::from(*first as i64)),
    ])))
}

/// The stored raw record of a row that took the file-wide statement, with
/// [`STAMP`]: unchanged when the record is not an object.
pub(super) fn stamp(raw_json: String, raw: Json, stated: bool) -> Result<(String, Json), AppError> {
    let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
        return Ok((raw_json, raw));
    };
    items.retain(|(key, _)| key != &kassiber_pyjson::Key::from(STAMP));
    items.push((kassiber_pyjson::Key::from(STAMP), Py::Bool(stated)));
    let parsed = Py::Dict(items);
    Ok((
        generic_json::dump(&parsed)?,
        generic_json::projection(&parsed),
    ))
}

/// `text` with the fee-reading keys (the row's own `amount_includes_fee` and
/// [`STAMP`]) as the stored raw record has them, for a re-import whose
/// reading the stored row keeps.
pub(super) fn keep_statement(text: &str, stored: &str) -> Result<String, AppError> {
    let keys = ["amount_includes_fee", STAMP];
    let (Ok(Py::Dict(mut items)), Ok(Py::Dict(old))) =
        (kassiber_pytext::loads(text), kassiber_pytext::loads(stored))
    else {
        return Ok(text.to_owned());
    };
    let reading =
        |key: &kassiber_pyjson::Key| keys.iter().any(|k| key == &kassiber_pyjson::Key::from(*k));
    items.retain(|(key, _)| !reading(key));
    items.extend(old.into_iter().filter(|(key, _)| reading(key)));
    generic_json::dump(&Py::Dict(items))
}

/// Whether a stored raw record states the send's fee on top: its own
/// `amount_includes_fee` reads false, or it took a false file-wide
/// statement. A stated reading is never flipped by a re-import.
pub(super) fn stated_on_top(raw_json: &str) -> bool {
    let Ok(Json::Object(raw)) = serde_json::from_str::<Json>(raw_json) else {
        return false;
    };
    if raw.get(STAMP) == Some(&Json::Bool(false)) {
        return true;
    }
    match raw.get("amount_includes_fee") {
        Some(Json::Bool(false)) => true,
        Some(Json::Number(n)) => n.as_f64() == Some(0.0),
        Some(Json::String(text)) => matches!(statement(text), Ok(Some(false))),
        _ => false,
    }
}

/// Refuses unstated fee-bearing sends ([`require`]) and lets every send the
/// file states fee-inclusive repair the same row an earlier run of this
/// format stored with the old default (`repairs_fee_inclusion`).
pub(super) fn settle(format: Format, records: &mut [Record]) -> Result<(), AppError> {
    require(format, records)?;
    if required(format) {
        for record in records.iter_mut() {
            if record.fee_stated && integer_or_zero(record.fields.get("amount_includes_fee")) == 1 {
                record.fee_inclusive_repair = true;
            }
        }
    }
    Ok(())
}

/// The statement the user saved on a file wallet (`source_amount_includes_fee`)
/// for imports of the wallet's own source format: a re-import of the same
/// kind of file reads its sends the same way, another format asks anew.
pub(super) fn saved(
    conn: &Connection,
    wallet_id: &str,
    format: Format,
) -> Result<Option<bool>, AppError> {
    if !required(format) {
        return Ok(None);
    }
    let config: Option<String> = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [wallet_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?
        .flatten();
    let Some(Ok(Json::Object(config))) = config.map(|c| serde_json::from_str::<Json>(&c)) else {
        return Ok(None);
    };
    if config.get("source_format").and_then(Json::as_str) != Some(format.name()) {
        return Ok(None);
    }
    Ok(config
        .get("source_amount_includes_fee")
        .and_then(Json::as_bool))
}
