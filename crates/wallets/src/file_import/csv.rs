//! CPython's default, non-strict csv.reader dialect, with newline="".
//! Quoted CR/LF are retained and short rows get None. Validate the header
//! before constructing any dictionary, including for a header-only file.
use super::*;

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub data: Json,
    pub headers: Vec<String>,
    pub rest: Option<Vec<String>>,
    pub original: Option<Py>,
}
pub(super) fn rows(text: &str) -> Result<Vec<Row>, AppError> {
    rows_delimited(text, ',')
}
/// [`rows`] with another field delimiter (Bitcoin.de exports use `;`).
pub(super) fn rows_delimited(text: &str, delimiter: char) -> Result<Vec<Row>, AppError> {
    dictionaries(platform_csv::provider_rows(text, delimiter)?)
}

/// Extra annotations in otherwise fixed layouts. Accept complete names only.
/// In particular, "extra fee" and "payment status" must reach the reader.
pub(super) fn annotation(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = prefix.trim_end_matches([' ', '_', '-']);
    let numbered = prefix.len() < name.len();
    matches!(
        stem,
        "metadata"
            | "meta"
            | "annotation"
            | "label"
            | "tag"
            | "tags"
            | "export note"
            | "export label"
            | "export_note"
            | "export_label"
            | "extra"
            | "custom field"
            | "custom_field"
    ) || numbered
        && (stem == "column"
            || stem
                .strip_suffix("col")
                .is_some_and(|s| s.len() <= 1 && s.bytes().all(|c| c.is_ascii_alphabetic())))
}

/// Check the original width before projecting annotations out of a fixed
/// layout. Keep the original file separately for evidence. In particular,
/// new metadata must not change row identities or positional fields.
pub(super) fn export_rows(text: &str, delimiter: char) -> Result<Vec<Row>, AppError> {
    dictionaries(export_records(text, delimiter)?)
}

pub(super) fn export_records(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, AppError> {
    let mut records = platform_csv::provider_rows(text, delimiter)?;
    if let Some(header) = records.first() {
        let keep: Vec<_> = header.iter().map(|h| !annotation(h)).collect();
        if keep.contains(&false) {
            validate_headers(header)?;
            for row in &mut records {
                if row.len() != keep.len() {
                    return Err(AppError::new(
                        "validation",
                        "CSV row does not match the header width",
                    ));
                }
                let mut columns = keep.iter();
                row.retain(|_| *columns.next().expect("checked row width"));
            }
        }
    }
    Ok(records)
}

/// A file already screened by Smart Import can have an extra, internal
/// column carrying the asset or direction derived from the filename.
pub(super) fn history_rows(text: &str) -> Result<Vec<Row>, AppError> {
    let mut rows = platform_csv::rows_with(text, ',')?;
    rows.retain(|row| !row.is_empty());
    dictionaries(rows)
}

/// Mapping by name creates a dictionary of this width even for a short
/// record. Bound both the number of entries and the repeated key bytes.
pub(super) fn check_expansion(header: &[String], rows: usize) -> Result<(), AppError> {
    let bytes = header.iter().map(String::len).sum::<usize>();
    if header.len().saturating_mul(rows) > inbox::MAX_CELLS
        || bytes.saturating_mul(rows) > inbox::MAX_HEADINGS
    {
        return Err(workbook::too_large());
    }
    Ok(())
}

pub(super) fn dictionaries(records: Vec<Vec<String>>) -> Result<Vec<Row>, AppError> {
    let mut records = records.into_iter();
    let Some(header) = records.next() else {
        return Ok(vec![]);
    };
    validate_headers(&header)?;
    check_expansion(&header, records.len())?;
    // Coinos v3 uses one unnamed column positionally. Multiple unnamed
    // columns are safe only if they are empty spreadsheet spacers.
    let spacers = header.iter().filter(|h| h.trim().is_empty()).count() > 1;
    let headers: Vec<_> = header
        .iter()
        .filter(|h| !spacers || !h.trim().is_empty())
        .cloned()
        .collect();
    records
        .map(|row| {
            let rest = (row.len() > header.len()).then(|| row[header.len()..].to_vec());
            let mut object = serde_json::Map::new();
            for (i, key) in header.iter().enumerate() {
                if spacers && key.trim().is_empty() {
                    if row.get(i).is_some_and(|v| !v.trim().is_empty()) {
                        return Err(AppError::new("validation", "Data in an unnamed CSV column")
                            .with_hint("Give each populated column a unique heading."));
                    }
                    continue;
                }
                object.insert(key.clone(), row.get(i).map_or(Json::Null, |v| json!(v)));
            }
            Ok(Row {
                data: Json::Object(object),
                headers: headers.clone(),
                rest,
                original: None,
            })
        })
        .collect()
}

pub(super) fn load(file: &str) -> Result<Vec<Row>, AppError> {
    rows(&read_text(file)?)
}

pub(super) fn read_text(file: &str) -> Result<String, AppError> {
    exists(file)?;
    read_text_direct(file)
}
fn exists(file: &str) -> Result<(), AppError> {
    if kassiber_paths::upload::bytes(file).is_none() && !std::path::Path::new(file).exists() {
        return Err(
            AppError::new("not_found", format!("Import file not found: {file}"))
                .with_hint("Check the wallet source_file or pass an existing --file path."),
        );
    }
    Ok(())
}

pub(super) fn read_text_direct(file: &str) -> Result<String, AppError> {
    utf8(&read_bytes(file)?).map(str::to_owned)
}

/// `_read_json_file(file_path, label)`: parse a JSON import file, refusing
/// one that is not UTF-8 JSON. A CSV export imported with a JSON format, or a
/// file in another encoding, is a wrong-format choice, not an internal error.
/// `checked` is the coordinator's missing-file check, which the Wasabi loader
/// does not make.
pub(super) fn read_json(file: &str, label: &str, checked: bool) -> Result<Py, AppError> {
    if checked {
        exists(file)?;
    }
    let refuse = || {
        AppError::new("validation", format!("{label} is not valid UTF-8 JSON"))
            .with_hint("Choose the import format that matches the file.")
    };
    let bytes = read_bytes(file)?;
    // open(..., encoding="utf-8") uses universal newlines.
    let text = utf8(&bytes)
        .map_err(|_| refuse())?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    kassiber_pytext::loads(&text).map_err(|error| match error.kind {
        // RecursionError is not a ValueError.
        kassiber_pytext::JsonErrorKind::TooDeep { .. } => {
            AppError::new("internal_error", error.to_string())
        }
        _ => refuse(),
    })
}

pub(super) fn read_bytes(file: &str) -> Result<Vec<u8>, AppError> {
    kassiber_paths::upload::read(file).map_err(|e| {
        let reason = e
            .raw_os_error()
            .map(|n| std::io::Error::from_raw_os_error(n).to_string());
        let reason = reason
            .as_deref()
            .unwrap_or("I/O error")
            .split(" (os error")
            .next()
            .unwrap();
        AppError::new(
            "internal_error",
            format!(
                "[Errno {}] {reason}: {}",
                e.raw_os_error().unwrap_or(5),
                kassiber_pytext::repr_str(file)
            ),
        )
    })
}

/// UTF-8 is the file contract unless the format explicitly allows more.
/// Remove one signature before parsing (even before a quoted first field).
pub(super) fn utf8(bytes: &[u8]) -> Result<&str, AppError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|e| {
        let at = e.valid_up_to();
        let n = e.error_len().unwrap_or(bytes.len() - at);
        let position = if n == 1 {
            format!("byte 0x{:02x} in position {at}", bytes[at])
        } else {
            format!("bytes in position {at}-{}", at + n - 1)
        };
        let reason = if e.error_len().is_none() {
            "unexpected end of data"
        } else if bytes[at] < 0xc2 || bytes[at] > 0xf4 {
            "invalid start byte"
        } else {
            "invalid continuation byte"
        };
        AppError::new(
            "internal_error",
            format!("'utf-8' codec can't decode {position}: {reason}"),
        )
    })?;
    check_text(text)?;
    Ok(text)
}

pub(super) fn check_text(text: &str) -> Result<(), AppError> {
    if text.starts_with('\u{feff}') || text.contains('\0') {
        return Err(AppError::new(
            "validation",
            "Unexpected byte order mark or NUL in import text",
        )
        .with_hint("Save the file as UTF-8 with at most one leading signature."));
    }
    Ok(())
}

pub(super) fn validate_headers(headers: &[String]) -> Result<(), AppError> {
    validate_columns(
        headers
            .iter()
            .enumerate()
            .filter(|(_, h)| !h.trim().is_empty()),
    )
}

pub(super) fn validate_columns<'a>(
    columns: impl Iterator<Item = (usize, &'a String)>,
) -> Result<(), AppError> {
    let mut seen = std::collections::BTreeSet::new();
    for (index, name) in columns {
        let key = ledger::key(name);
        if name.contains('\u{feff}') || !seen.insert(key) {
            return Err(AppError::new(
                "validation",
                format!(
                    "Duplicate column or misplaced byte order mark in column {}",
                    index + 1
                ),
            )
            .with_hint("Give each column a unique heading and remove embedded byte order marks."));
        }
    }
    Ok(())
}
