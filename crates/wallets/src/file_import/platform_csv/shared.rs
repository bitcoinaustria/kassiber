//! CSV dialect detection and record boundaries shared with the desktop grid.
//! Keep physical blank records and embedded newlines so ranges refer to the same cells.
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(crate) struct Dialect {
    pub(crate) delimiter: char,
    pub(crate) quote: char,
    pub(crate) double: bool,
    pub(crate) spaces: bool,
}
fn candidate(c: char) -> bool {
    c != '\n' && c != '\"' && c != '\'' && !super::word(c)
}
fn doubled(chars: &[char], quote: char, delimiter: char) -> bool {
    for at in 0..chars.len() {
        if at > 0 && chars[at - 1] != delimiter && chars[at - 1] != '\n' {
            continue;
        }
        let mut q = at;
        while chars.get(q) == Some(&' ') {
            q += 1;
        }
        if chars.get(q) != Some(&quote) {
            continue;
        }
        let mut end = q + 1;
        let mut pair = false;
        while end < chars.len() {
            if chars[end] == quote {
                if chars.get(end + 1) == Some(&quote) {
                    pair = true;
                    end += 2;
                } else {
                    break;
                }
            } else {
                end += 1;
            }
        }
        if pair
            && end < chars.len()
            && (end + 1 == chars.len()
                || chars
                    .get(end + 1)
                    .is_some_and(|c| *c == delimiter || *c == '\n'))
        {
            return true;
        }
    }
    false
}
/// The sniffed dialect, falling back to excel's when undecided.
pub(crate) fn sniff_decided(text: &str) -> (Dialect, bool) {
    let sample = text
        .chars()
        .take(8192)
        .collect::<String>()
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let chars: Vec<char> = sample.chars().collect();
    for pattern in 0..4 {
        let mut quotes: Vec<(char, usize)> = vec![];
        let mut delims: Vec<(char, usize)> = vec![];
        let mut spaces = 0;
        let mut at = 0;
        while at < chars.len() {
            let mut q = at;
            let mut delim = None;
            let mut space = false;
            if pattern == 0 || pattern == 2 {
                if !candidate(chars[at]) {
                    at += 1;
                    continue;
                }
                delim = Some(chars[at]);
                q += 1;
                if chars.get(q) == Some(&' ') {
                    space = true;
                    q += 1;
                }
            } else if at > 0 && chars[at - 1] != '\n' {
                at += 1;
                continue;
            }
            let Some(&quote @ ('\"' | '\'')) = chars.get(q) else {
                at += 1;
                continue;
            };
            let mut end = q + 1;
            while end < chars.len() {
                if chars[end] == quote {
                    if chars.get(end + 1) == Some(&quote) {
                        end += 2;
                    } else {
                        break;
                    }
                } else {
                    end += 1;
                }
            }
            if end == chars.len() {
                at += 1;
                continue;
            }
            let valid = match pattern {
                0 => chars.get(end + 1) == delim.as_ref(),
                1 => {
                    delim = chars.get(end + 1).copied().filter(|c| candidate(*c));
                    space = chars.get(end + 2) == Some(&' ');
                    delim.is_some()
                }
                _ => end + 1 == chars.len() || chars.get(end + 1) == Some(&'\n'),
            };
            if !valid {
                at += 1;
                continue;
            }
            let count = |items: &mut Vec<(char, usize)>, key| {
                if let Some((_, count)) = items.iter_mut().find(|(k, _)| *k == key) {
                    *count += 1;
                } else {
                    items.push((key, 1));
                }
            };
            count(&mut quotes, quote);
            if let Some(d) = delim.filter(|d| ",;\t|".contains(*d)) {
                count(&mut delims, d);
            }
            spaces += usize::from(space);
            at = end
                + if pattern < 2 {
                    2 + usize::from(pattern == 1 && space)
                } else {
                    1
                };
        }
        if !quotes.is_empty() {
            let quote = quotes.iter().rev().max_by_key(|(_, n)| *n).unwrap().0;
            if let Some((delimiter, n)) = delims.iter().rev().max_by_key(|(_, n)| *n) {
                let double = doubled(&chars, quote, *delimiter);
                return (
                    Dialect {
                        delimiter: *delimiter,
                        quote,
                        double,
                        spaces: *n == spaces,
                    },
                    true,
                );
            }
            break;
        }
    }
    let lines: Vec<&str> = sample.split('\n').filter(|s| !s.is_empty()).collect();
    let chunk = lines.len().min(10);
    let mut frequency: BTreeMap<char, Vec<(usize, i64)>> = BTreeMap::new();
    let mut delims = BTreeMap::new();
    if chunk > 0 {
        for end in (chunk..lines.len() + chunk).step_by(chunk) {
            for line in &lines[end - chunk..end.min(lines.len())] {
                for d in [',', ';', '\t', '|'] {
                    let n = line.chars().filter(|c| *c == d).count();
                    let entries = frequency.entry(d).or_default();
                    if let Some((_, count)) = entries.iter_mut().find(|(key, _)| *key == n) {
                        *count += 1;
                    } else {
                        entries.push((n, 1));
                    }
                }
            }
            let total = end.min(lines.len()) as f64;
            let mut consistency = 1.0;
            while delims.is_empty() && consistency >= 0.9 {
                for (&d, entries) in &frequency {
                    let (n, count) = entries.iter().rev().max_by_key(|(_, n)| *n).unwrap();
                    let adjusted = *count
                        - entries
                            .iter()
                            .filter(|(key, _)| key != n)
                            .map(|(_, n)| n)
                            .sum::<i64>();
                    if *n > 0 && adjusted > 0 && adjusted as f64 / total >= consistency {
                        delims.insert(d, (*n, adjusted));
                    }
                }
                consistency -= 0.01;
            }
            if delims.len() == 1 {
                break;
            }
        }
    }
    let delimiter = [',', '\t', ';', '|']
        .into_iter()
        .find(|d| delims.contains_key(d))
        .unwrap_or(',');
    (
        Dialect {
            delimiter,
            quote: '"',
            double: delims.is_empty(),
            spaces: lines.first().is_some_and(|line| {
                line.matches(delimiter).count() == line.matches(&format!("{delimiter} ")).count()
            }) && !delims.is_empty(),
        },
        !delims.is_empty(),
    )
}
pub(crate) enum ParseError {
    TooWide,
    InvalidQuote,
    BareCr,
    LongField,
    UnclosedQuote,
}

pub(crate) fn visit<E>(
    text: &str,
    d: Dialect,
    bare_cr: bool,
    max_columns: usize,
    strict: bool,
    mut emit: impl FnMut(Vec<String>) -> Result<(), E>,
    error: impl Fn(ParseError) -> E,
) -> Result<(), E> {
    let mut row = vec![];
    let mut field = String::new();
    let (mut quoted, mut start, mut touched, mut count) = (false, true, false, 0);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == d.quote {
                if d.double && chars.peek() == Some(&d.quote) {
                    chars.next();
                } else {
                    if strict
                        && chars
                            .peek()
                            .is_some_and(|&ch| ![d.delimiter, '\r', '\n'].contains(&ch))
                    {
                        return Err(error(ParseError::InvalidQuote));
                    }
                    quoted = false;
                    continue;
                }
            }
        } else {
            if start && d.spaces && ch == ' ' {
                touched = true;
                continue;
            }
            if start && ch == d.quote {
                quoted = true;
                start = false;
                touched = true;
                continue;
            }
            if ch == d.delimiter || ch == '\r' || ch == '\n' {
                if ch == d.delimiter || touched || !row.is_empty() {
                    if row.len() >= max_columns {
                        return Err(error(ParseError::TooWide));
                    }
                    row.push(std::mem::take(&mut field));
                }
                if ch != d.delimiter {
                    if ch == '\r' && !bare_cr {
                        let mut ahead = chars.clone();
                        while ahead.peek() == Some(&'\r') {
                            ahead.next();
                        }
                        if ahead.next().is_some_and(|c| c != '\n') {
                            return Err(error(ParseError::BareCr));
                        }
                    }
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    emit(std::mem::take(&mut row))?;
                    touched = false;
                } else {
                    touched = true;
                }
                start = true;
                count = 0;
                continue;
            }
        }
        field.push(ch);
        count += 1;
        start = false;
        touched = true;
        if count > 131072 {
            return Err(error(ParseError::LongField));
        }
    }
    if strict && quoted {
        return Err(error(ParseError::UnclosedQuote));
    }
    if touched || !row.is_empty() {
        if row.len() >= max_columns {
            return Err(error(ParseError::TooWide));
        }
        row.push(field);
        emit(row)?;
    }
    Ok(())
}

pub(crate) fn utf16(rest: &[u8], little: bool) -> Option<String> {
    let (pairs, tail) = rest.as_chunks::<2>();
    if !tail.is_empty() {
        return None;
    }
    let units = pairs.iter().map(|pair| {
        if little {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

pub(crate) fn windows_1252(bytes: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    bytes
        .iter()
        .map(|b| match b {
            0x80..=0x9f => HIGH[(b - 0x80) as usize],
            _ => char::from(*b),
        })
        .collect()
}
