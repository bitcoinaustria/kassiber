//! Strict, bounded delimited records shared by checkpoint imports and the
//! native payment editor. No filesystem, UI or book access.
#[derive(Debug)]
pub enum Error {
    AfterQuote(usize),
    TooManyFields(usize),
    TooManyRows,
    Unclosed,
}
/// One CSV field, quoted when it holds a separator, quote or line break.
pub fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) || text.starts_with([' ', '\t']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// RFC 4180 records: quoted fields may hold separators, quotes and breaks.
pub fn records(
    text: &str,
    separator: char,
    max_rows: usize,
    max_columns: usize,
) -> Result<Vec<Vec<String>>, Error> {
    let mut records = vec![];
    let mut record = vec![];
    let mut field = String::new();
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut quoted = false;
    let mut started = false;
    // Set when a quoted field closed: only a separator, a line break or the
    // end may follow, so `"0"5` can't become the amount `05`.
    let mut closed = false;
    while let Some(c) = chars.next() {
        if closed && c != separator && !matches!(c, '\n' | '\r') {
            return Err(Error::AfterQuote(records.len() + 1));
        }
        closed = false;
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => {
                    quoted = false;
                    closed = true;
                }
                other => field.push(other),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                quoted = true;
                started = true;
            }
            delim if delim == separator => {
                if record.len() + 1 >= max_columns {
                    return Err(Error::TooManyFields(records.len() + 1));
                }
                record.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                record.push(std::mem::take(&mut field));
                if !(record.len() == 1 && record[0].is_empty() && !started) {
                    records.push(std::mem::take(&mut record));
                } else {
                    record.clear();
                }
                started = false;
            }
            other => {
                field.push(other);
                started = true;
            }
        }
        if records.len() > max_rows {
            return Err(Error::TooManyRows);
        }
    }
    if quoted {
        return Err(Error::Unclosed);
    }
    if started || !field.is_empty() {
        record.push(field);
        records.push(record);
    }
    if records.len() > max_rows {
        return Err(Error::TooManyRows);
    }
    Ok(records)
}
