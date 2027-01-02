use super::*;

pub(super) mod shared;
use shared::{sniff_decided, Dialect, ParseError};

fn visit(
    text: &str,
    d: Dialect,
    bare_cr: bool,
    max_columns: usize,
    strict: bool,
    emit: impl FnMut(Vec<String>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    shared::visit(text, d, bare_cr, max_columns, strict, emit, |error| {
        parse_error(error, max_columns)
    })
}

fn parse_error(error: ParseError, max_columns: usize) -> AppError {
    match error {
        ParseError::TooWide => too_wide(max_columns),
        ParseError::InvalidQuote => AppError::new("inbox_invalid_quotes", "Invalid quoted field"),
        ParseError::BareCr => AppError::new(
            "internal_error",
            "new-line character seen in unquoted field - do you need to open the file with newline=''?",
        ),
        ParseError::LongField => AppError::new(
            "internal_error",
            "field larger than field limit (131072)",
        ),
        ParseError::UnclosedQuote => AppError::new("inbox_invalid_quotes", "Unclosed quoted field"),
    }
}

fn word(c: char) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(&format!("^{}$", kassiber_pytext::REGEX_WORD)).unwrap())
        .is_match(&c.to_string())
}
fn sniff(text: &str) -> Dialect {
    sniff_decided(text).0
}
/// [`text_rows`] with a delimiter the caller has settled.
pub(super) fn rows_with(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, AppError> {
    let dialect = fixed(delimiter);
    match parse(text, dialect, true) {
        (records, None) => Ok(records),
        (_, Some(error)) => Err(error),
    }
}
/// `csv.Sniffer().sniff(text[:8192], delimiters=",;\t|").delimiter`, or
/// `None` where the Sniffer raises "Could not determine delimiter".
pub(crate) fn sniffed_delimiter(text: &str) -> Option<char> {
    let (dialect, decided) = sniff_decided(text);
    decided.then_some(dialect.delimiter)
}
pub(super) fn raw_rows(file: &str) -> Result<Vec<Vec<String>>, AppError> {
    text_rows(&csv::read_text(file)?)
}
/// [`raw_rows`] over text that is already decoded.
pub(super) fn text_rows(text: &str) -> Result<Vec<Vec<String>>, AppError> {
    if kassiber_pytext::strip(text).is_empty() {
        return Ok(vec![]);
    }
    let mut records = Vec::new();
    bounded(text, inbox_dialect(text), false, |row| {
        records.push(row);
        Ok(())
    })?;
    Ok(records)
}
/// `csv.Sniffer().sniff(text[:8192], delimiters=",;\t|")`, falling back to
/// the excel dialect when it cannot decide, then `csv.reader` over
/// `io.StringIO(text)`. A csv.Error keeps the records completed before it.
pub(crate) fn sniffed_rows(text: &str) -> (Vec<Vec<String>>, Option<AppError>) {
    parse(text, sniff(text), false)
}
/// `bare_cr` reads lines as `io.StringIO(text, newline="")` does (any of
/// `\r`, `\n`, `\r\n` ends one); otherwise only `\n` ends a line, so a
/// carriage return must be followed by a line feed.
fn parse(text: &str, d: Dialect, bare_cr: bool) -> (Vec<Vec<String>>, Option<AppError>) {
    let mut records = vec![];
    let result = visit(text, d, bare_cr, usize::MAX, false, |row| {
        records.push(row);
        Ok(())
    });
    (records, result.err())
}

pub(super) fn visit_delimited(
    text: &str,
    max_columns: usize,
    row: impl FnMut(Vec<String>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    visit(text, sniff(text), true, max_columns, false, row)
}

/// Rank delimiters by the number of records of equal width, then width.
/// A clipped sample from the short dialect sniffer can end mid-record in
/// a wide export, leaving it without a usable delimiter.
pub(super) fn table_delimiter(text: &str) -> char {
    // A single malformed line can otherwise allocate millions of candidate
    // fields before the strict reader has a chance to check the width.
    let prefix = &text[..text.floor_char_boundary((128 * 1024).min(text.len()))];
    let sample: String = prefix.split_inclusive('\n').take(200).collect();
    let score = |delimiter: char| {
        let rows = rows_with(&sample, delimiter).unwrap_or_default();
        let mut widths: BTreeMap<usize, usize> = BTreeMap::new();
        for row in rows.iter().filter(|row| row.len() > 1) {
            *widths.entry(row.len()).or_default() += 1;
        }
        widths.into_iter().map(|(width, n)| (n, width)).max()
    };
    let mut best = (',', None);
    for delimiter in [',', ';', '\t', '|'] {
        let found = score(delimiter);
        if found > best.1 {
            best = (delimiter, found);
        }
    }
    best.0
}

fn inbox_dialect(text: &str) -> Dialect {
    let (dialect, decided) = sniff_decided(text);
    if decided {
        dialect
    } else {
        fixed(table_delimiter(text))
    }
}

pub(super) fn inbox_delimiter(text: &str) -> char {
    inbox_dialect(text).delimiter
}

/// Refuse truncated quoted fields during inbox inspection. The provider
/// importers retain their existing non-strict csv.reader dialect.
pub(super) fn visit_inbox(
    text: &str,
    fixed_delimiter: Option<char>,
    row: impl FnMut(Vec<String>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let dialect = fixed_delimiter.map_or_else(|| inbox_dialect(text), fixed);
    bounded(text, dialect, true, row)
}

fn fixed(delimiter: char) -> Dialect {
    Dialect {
        delimiter,
        quote: '"',
        double: true,
        spaces: false,
    }
}

/// Screen records as they are read, before allocating a table. Count blank
/// records too, so both a correction and its evidence use the same ordinal.
fn bounded(
    text: &str,
    dialect: Dialect,
    strict: bool,
    mut emit: impl FnMut(Vec<String>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let (mut rows, mut cells) = (0, 0);
    visit(text, dialect, true, inbox::MAX_COLUMNS, strict, |row| {
        rows += 1;
        cells += row.len();
        if rows > inbox::CSV_ROWS + 1 || cells > inbox::MAX_CELLS {
            return Err(AppError::new(
                "validation",
                format!(
                    "A CSV can have up to {} data rows and {} cells including the header",
                    inbox::CSV_ROWS,
                    inbox::MAX_CELLS
                ),
            )
            .with_details(dict([(
                "limit",
                s(if rows > inbox::CSV_ROWS + 1 {
                    "rows"
                } else {
                    "cells"
                }),
            )]))
            .with_hint("Export a shorter date range or remove unused columns."));
        }
        emit(row)
    })
}

/// Provider CSVs keep their fixed dialect and legacy quote handling.
pub(super) fn provider_rows(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, AppError> {
    let mut rows = vec![];
    bounded(text, fixed(delimiter), false, |row| {
        if !row.is_empty() || rows.is_empty() {
            rows.push(row);
        }
        Ok(())
    })?;
    Ok(rows)
}

fn too_wide(max_columns: usize) -> AppError {
    AppError::new(
        "validation",
        format!("This table has more than {max_columns} columns"),
    )
    .with_details(dict([("limit", s("columns"))]))
    .with_hint("Remove unused columns and export the transactions again.")
}

pub(super) fn load(file: &str) -> Result<(Vec<String>, Vec<csv::Row>), AppError> {
    table(raw_rows(file)?)
}

/// Use the same header normalization for a bounded, already-read inbox selection.
pub(super) fn table(records: Vec<Vec<String>>) -> Result<(Vec<String>, Vec<csv::Row>), AppError> {
    let mut records = records;
    records.retain(|r| r.iter().any(|s| !kassiber_pytext::strip(s).is_empty()));
    let mut records = records.into_iter();
    let header: Vec<String> = records
        .next()
        .unwrap_or_default()
        .iter()
        .map(|s| kassiber_pytext::strip(s).to_owned())
        .collect();
    csv::check_expansion(&header, records.len())?;
    csv::validate_columns(header.iter().enumerate().filter(|(_, s)| !s.is_empty()))?;
    let rows = records
        .map(|r| {
            let mut data = serde_json::Map::new();
            for (i, key) in header.iter().enumerate().filter(|(_, k)| !k.is_empty()) {
                data.insert(
                    key.clone(),
                    json!(r.get(i).map(String::as_str).unwrap_or_default()),
                );
            }
            csv::Row {
                data: Json::Object(data),
                headers: header.iter().filter(|k| !k.is_empty()).cloned().collect(),
                rest: None,
                original: None,
            }
        })
        .collect();
    Ok((header, rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ledger_records_end_at_any_line_break_like_python() {
        // csv.reader(io.StringIO(text, newline="")) on the same text.
        let text = "Type,Date\rtrade,2025\r\r\nx,\"a\rb\"\r";
        let rows = |bare_cr| parse(text, sniff(text), bare_cr);
        assert_eq!(
            rows(true),
            (
                vec![
                    vec!["Type".to_owned(), "Date".to_owned()],
                    vec!["trade".to_owned(), "2025".to_owned()],
                    vec![],
                    vec!["x".to_owned(), "a\rb".to_owned()],
                ],
                None
            )
        );
        // io.StringIO(text) splits lines only at "\n": a bare return is an
        // unquoted newline the csv module refuses within the first record.
        let (records, error) = rows(false);
        assert!(records.is_empty() && error.is_some());
    }
}
