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
    shared::visit(text, d, bare_cr, max_columns, strict, emit, parse_error)
}

fn parse_error(error: ParseError) -> AppError {
    match error {
        ParseError::TooWide => super::workbook::too_large(),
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
    // `io.StringIO(text, newline="")`: a bare carriage return ends a record.
    match parse(text, sniff(text), true) {
        (records, None) => Ok(records),
        (_, Some(error)) => Err(error),
    }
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

/// Refuse truncated quoted fields during inbox inspection. The provider
/// importers retain their existing non-strict csv.reader dialect.
pub(super) fn visit_inbox(
    text: &str,
    max_columns: usize,
    fixed_delimiter: Option<char>,
    row: impl FnMut(Vec<String>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let dialect = if let Some(delimiter) = fixed_delimiter {
        Dialect {
            delimiter,
            quote: '"',
            double: true,
            spaces: false,
        }
    } else {
        sniff(text)
    };
    visit(text, dialect, true, max_columns, true, row)
}

pub(super) fn load(file: &str) -> Result<(Vec<String>, Vec<csv::Row>), AppError> {
    table(raw_rows(file)?)
}

/// Use the same header normalization for a bounded, already-read inbox selection.
pub(super) fn table(records: Vec<Vec<String>>) -> Result<(Vec<String>, Vec<csv::Row>), AppError> {
    let mut records = records
        .into_iter()
        .filter(|r| r.iter().any(|s| !kassiber_pytext::strip(s).is_empty()));
    let header: Vec<String> = records
        .next()
        .unwrap_or_default()
        .iter()
        .map(|s| kassiber_pytext::strip(s).to_owned())
        .collect();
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
