//! Guesses about how a sheet is laid out: its tables and their columns row,
//! what kind of row each row is, and what kind of document the sheet looks
//! like. Every result here is a heuristic over layout and a few German and
//! English keywords. Nothing is converted: decimal commas, units and date
//! formats are only named as they stand.
use super::{Cell, CellKind, Range, Sheet};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Rows of a block searched for its columns row.
const COLUMNS_ROW_SEARCH: usize = 10;
/// Blank rows a table may continue across without repeating its columns row.
const CONTINUATION_GAP: usize = 3;
/// Data rows read per table for column observations and the address guess.
const OBSERVED_ROWS: usize = 500;
/// Leading rows whose headings count as titles for the document guess.
const TITLE_ROWS: usize = 15;
/// Tables of a sheet whose labels and cells feed the document guess.
const HINT_TABLES: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowClass {
    Header,
    Data,
    Blank,
    SectionHeading,
    Subtotal,
    Total,
    OpeningBalance,
    ClosingBalance,
}
impl RowClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Data => "data",
            Self::Blank => "blank",
            Self::SectionHeading => "section_heading",
            Self::Subtotal => "subtotal",
            Self::Total => "total",
            Self::OpeningBalance => "opening_balance",
            Self::ClosingBalance => "closing_balance",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub column: usize,
    /// The text of the columns row above this column, if there is one.
    pub label: Option<String>,
    /// How the column's values are written, as they stand
    /// (`decimal_comma`, `unit_btc`, `date_dmy_dots` …).
    pub observed: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// From the columns row (or the first row) to the last row.
    pub range: Range,
    pub columns_row: Option<usize>,
    pub columns: Vec<Column>,
    /// The heading found directly above the table.
    pub title: Option<String>,
    pub data_rows: usize,
    /// Why this is taken for a table.
    pub basis: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hint {
    /// `einnahmen_ausgaben_rechnung`, `bilanz`, `invoice_list`,
    /// `ledger_export`, `address_list` or `unknown`.
    pub hint: &'static str,
    /// `sheet_name`, `title`, `columns`, `cells` or `none`.
    pub basis: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    pub tables: Vec<Table>,
    /// Every non-blank row; a row not listed is blank.
    pub classes: BTreeMap<usize, RowClass>,
    pub hints: Vec<Hint>,
}
impl Structure {
    pub fn class(&self, row: usize) -> RowClass {
        self.classes.get(&row).copied().unwrap_or(RowClass::Blank)
    }
    /// The table around a row. Tables are in row order and never overlap.
    pub fn table_at(&self, row: usize) -> Option<&Table> {
        let after = self
            .tables
            .partition_point(|table| table.range.first_row <= row);
        self.tables[..after]
            .last()
            .filter(|table| row <= table.range.last_row)
    }
    /// The columns-row text above a cell, for a row below that columns row.
    pub fn label(&self, row: usize, column: usize) -> Option<&str> {
        let table = self.table_at(row)?;
        if table.columns_row? >= row {
            return None;
        }
        table
            .columns
            .iter()
            .find(|c| c.column == column)?
            .label
            .as_deref()
    }
}

fn pattern(cell: &'static OnceLock<regex::Regex>, source: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(source).expect("static pattern"))
}

/// How a date is written at the start of `text`.
pub(super) fn date_shape(text: &str) -> Option<&'static str> {
    static CELLS: OnceLock<[(regex::Regex, &str); 4]> = OnceLock::new();
    CELLS
        .get_or_init(|| {
            [
                (r"^\d{4}-\d{2}-\d{2}", "date_iso"),
                (
                    r"^\d{1,2}\.\s?\d{1,2}\.\s?(?:\d{4}|\d{2})\b",
                    "date_dmy_dots",
                ),
                (r"^\d{1,2}/\d{1,2}/(?:\d{4}|\d{2})\b", "date_slashes"),
                (r"^\d{1,2}-\d{1,2}-\d{4}\b", "date_dashes"),
            ]
            .map(|(source, name)| (regex::Regex::new(source).expect("static pattern"), name))
        })
        .iter()
        .find(|(regex, _)| regex.is_match(text))
        .map(|(_, name)| *name)
}

/// Units written next to a figure, or in a number format.
fn units(text: &str) -> Vec<&'static str> {
    static CELLS: OnceLock<[(regex::Regex, &str); 6]> = OnceLock::new();
    CELLS
        .get_or_init(|| {
            [
                (r"(?i)(?:\bBTC\b|\bXBT\b|₿)", "unit_btc"),
                (r"(?i)\bmsats?\b", "unit_msat"),
                (r"(?i)\b(?:sats?|satoshis?)\b", "unit_sat"),
                (r"(?i)(?:\bEUR\b|€)", "unit_eur"),
                (r"(?i)(?:\bUSD\b|\$)", "unit_usd"),
                (r"(?i)\bCHF\b", "unit_chf"),
            ]
            .map(|(source, name)| (regex::Regex::new(source).expect("static pattern"), name))
        })
        .iter()
        .filter(|(regex, _)| regex.is_match(text))
        .map(|(_, name)| *name)
        .collect()
}

/// A figure with its unit and sign stripped: digits and separators only.
fn figure(text: &str) -> Option<String> {
    static UNIT: OnceLock<regex::Regex> = OnceLock::new();
    static FIGURE: OnceLock<regex::Regex> = OnceLock::new();
    let bare = pattern(
        &UNIT,
        r"(?i)(?:\b(?:BTC|XBT|msats?|sats?|satoshis?|EUR|USD|CHF)\b|[₿€$%])",
    )
    .replace_all(text, "");
    let bare = kassiber_pytext::strip(&bare);
    pattern(&FIGURE, r"^[+\-\u{2212}(]?\s?\d[\d.,'\u{2019}\u{a0} ]*\)?$")
        .is_match(bare)
        .then(|| bare.to_owned())
}

/// How one cell's value is written.
fn observations(cell: &Cell) -> Vec<&'static str> {
    let mut out = vec![];
    match cell.kind {
        CellKind::Number => out.push("number"),
        CellKind::Date => out.push("date"),
        CellKind::Bool => out.push("bool"),
        CellKind::Error => out.push("error"),
        CellKind::Blank => {}
        CellKind::Text => {
            static COMMA: OnceLock<regex::Regex> = OnceLock::new();
            static POINT: OnceLock<regex::Regex> = OnceLock::new();
            static GROUPED: OnceLock<regex::Regex> = OnceLock::new();
            let text = kassiber_pytext::strip(&cell.text);
            if let Some(shape) = date_shape(text) {
                out.push(shape);
            } else if let Some(figure) = figure(text) {
                if pattern(&COMMA, r",\d+\)?$").is_match(&figure) {
                    out.push("decimal_comma");
                    if pattern(&GROUPED, r"\d\.\d{3}").is_match(&figure) {
                        out.push("thousands_dot");
                    }
                } else if pattern(&POINT, r"\.\d+\)?$").is_match(&figure) {
                    // `1.234` reads as a decimal point or as German grouping.
                    out.push(if figure.contains(',') {
                        "decimal_point_thousands_comma"
                    } else {
                        "decimal_point"
                    });
                } else {
                    out.push("integer_text");
                }
                out.extend(units(text));
            } else {
                out.push("text");
            }
        }
    }
    if let Some(format) = &cell.number_format {
        out.extend(units(format));
    }
    out
}

/// A link, or a long run of letters and digits such as a transaction id or
/// an address: never a label or a total.
fn identifier(text: &str) -> bool {
    text.contains("://")
        || text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|run| run.len() >= 26 && run.bytes().any(|b| b.is_ascii_digit()))
}

/// Text that reads as a value rather than as a label.
fn data_like(text: &str) -> bool {
    let text = kassiber_pytext::strip(text);
    text.chars().count() > 64
        || figure(text).is_some()
        || date_shape(text).is_some()
        || identifier(text)
}

/// A cell that reads as a word or a label.
fn wordy(cell: &Cell) -> bool {
    cell.kind == CellKind::Text && !data_like(&cell.text)
}

struct Line<'a> {
    row: usize,
    cells: Vec<(usize, &'a Cell)>,
}
impl Line<'_> {
    fn wordy(&self) -> usize {
        self.cells.iter().filter(|(_, cell)| wordy(cell)).count()
    }
    fn first_text(&self) -> String {
        self.cells
            .first()
            .map(|(_, cell)| kassiber_pytext::strip(&cell.text).to_owned())
            .unwrap_or_default()
    }
}

/// Lowercase with German letters spelled out, so `Übertrag` and `Uebertrag`
/// read alike.
fn folded(text: &str) -> String {
    text.to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
}
fn tokens(text: &str) -> Vec<String> {
    folded(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

const SUBTOTAL: [&str; 7] = [
    "zwischensumme",
    "zwischen summe",
    "zwischenergebnis",
    "zwischensaldo",
    "teilsumme",
    "subtotal",
    "sub total",
];
const OPENING: [&str; 15] = [
    "anfangsbestand",
    "anfangssaldo",
    "anfangswert",
    "eroeffnungssaldo",
    "eroeffnungsbestand",
    "saldovortrag",
    "vortrag",
    "opening balance",
    "starting balance",
    "start balance",
    "beginning balance",
    "balance brought forward",
    "brought forward",
    "balance b f",
    "startsaldo",
];
const CLOSING: [&str; 11] = [
    "endbestand",
    "endsaldo",
    "endwert",
    "schlusssaldo",
    "schlussbestand",
    "closing balance",
    "ending balance",
    "end balance",
    "final balance",
    "balance carried forward",
    "carried forward",
];
const TOTAL: [&str; 13] = [
    "summe",
    "gesamtsumme",
    "gesamt",
    "gesamtbetrag",
    "gesamtergebnis",
    "insgesamt",
    "endsumme",
    "ergebnis",
    "total",
    "totals",
    "grand total",
    "sum",
    "sum total",
];
/// Opening where they stand first in a table, closing anywhere else.
const BALANCE: [&str; 6] = [
    "saldo",
    "balance",
    "kontostand",
    "bestand",
    "uebertrag",
    "carry over",
];

/// The class a row's label names. A total carries no date and no identifier;
/// a row with more than two text cells is an entry that happens to use the
/// word.
fn keyword(line: &Line, first: bool, date: Option<usize>) -> Option<RowClass> {
    let labels: Vec<&Cell> = line
        .cells
        .iter()
        .map(|(_, cell)| *cell)
        .filter(|cell| wordy(cell))
        .collect();
    if labels.is_empty() || labels.len() > 2 {
        return None;
    }
    let words = tokens(&labels[0].text);
    let names = |phrases: &[&str]| {
        phrases.iter().any(|phrase| {
            let phrase: Vec<&str> = phrase.split(' ').collect();
            (0..words.len().min(2)).any(|start| {
                words.len() >= start + phrase.len()
                    && phrase
                        .iter()
                        .zip(&words[start..])
                        .all(|(expected, word)| expected == word)
            })
        })
    };
    let dated = line.cells.iter().any(|(column, cell)| {
        let text = kassiber_pytext::strip(&cell.text);
        cell.kind == CellKind::Date
            || (date.is_none_or(|date| date == *column)
                && text.len() == 8
                && text.bytes().all(|c| c.is_ascii_digit())
                && crate::time::timestamp(&format!(
                    "{}-{}-{}",
                    &text[..4],
                    &text[4..6],
                    &text[6..]
                ))
                .is_ok())
            || cell.kind == CellKind::Text
                && date_shape(kassiber_pytext::strip(&cell.text)).is_some()
    });
    let identified = line
        .cells
        .iter()
        .any(|(_, cell)| cell.kind == CellKind::Text && identifier(&cell.text));
    if dated || identified {
        return None;
    }
    if names(&SUBTOTAL) {
        return Some(RowClass::Subtotal);
    }
    if names(&OPENING) {
        return Some(RowClass::OpeningBalance);
    }
    if names(&CLOSING) {
        return Some(RowClass::ClosingBalance);
    }
    if names(&TOTAL) {
        return Some(RowClass::Total);
    }
    names(&BALANCE).then_some(if first {
        RowClass::OpeningBalance
    } else {
        RowClass::ClosingBalance
    })
}

/// The row of a block that names its columns: the first of its leading rows
/// that is all labels, about as wide as the rows below it, and not a
/// `Key: value` pair.
fn columns_row(lines: &[Line]) -> Option<usize> {
    let mut widths: BTreeMap<usize, usize> = BTreeMap::new();
    for line in lines.iter().filter(|line| line.cells.len() >= 2) {
        *widths.entry(line.cells.len()).or_default() += 1;
    }
    let modal = widths
        .iter()
        .max_by_key(|(width, count)| (**count, **width))
        .map(|(width, _)| *width)?;
    let needed = (modal * 6).div_ceil(10).max(2);
    (0..lines.len().min(COLUMNS_ROW_SEARCH)).find(|&at| {
        let line = &lines[at];
        at + 1 < lines.len()
            && line.cells.len() >= needed
            && line.wordy() == line.cells.len()
            && !line
                .cells
                .iter()
                .any(|(_, cell)| kassiber_pytext::strip(&cell.text).ends_with(':'))
    })
}

fn classify(
    line: &Line,
    first: bool,
    labels: Option<&Line>,
    wide: bool,
    date: Option<usize>,
) -> RowClass {
    if labels.is_some_and(|labels| {
        labels.cells.len() == line.cells.len()
            && labels
                .cells
                .iter()
                .zip(&line.cells)
                .all(|(a, b)| a.0 == b.0 && a.1.text == b.1.text)
    }) {
        return RowClass::Header;
    }
    if let Some(class) = keyword(line, first, date) {
        return class;
    }
    if wide && line.cells.len() == 1 && line.wordy() == 1 {
        RowClass::SectionHeading
    } else {
        RowClass::Data
    }
}

fn span(lines: &[Line]) -> (usize, usize) {
    let columns = || lines.iter().flat_map(|l| l.cells.iter().map(|(c, _)| *c));
    (columns().min().unwrap_or(1), columns().max().unwrap_or(1))
}

fn columns(labels: Option<&Line>, rows: &[Line]) -> Vec<Column> {
    let mut observed: BTreeMap<usize, BTreeSet<&'static str>> = BTreeMap::new();
    for line in rows.iter().take(OBSERVED_ROWS) {
        for (column, cell) in &line.cells {
            observed
                .entry(*column)
                .or_default()
                .extend(observations(cell));
        }
    }
    let mut out: BTreeMap<usize, Column> = BTreeMap::new();
    for (column, cell) in labels.into_iter().flat_map(|line| &line.cells) {
        out.insert(
            *column,
            Column {
                column: *column,
                label: Some(kassiber_pytext::strip(&cell.text).to_owned()),
                observed: vec![],
            },
        );
    }
    for (column, seen) in observed {
        out.entry(column)
            .or_insert(Column {
                column,
                label: None,
                observed: vec![],
            })
            .observed = seen.into_iter().collect();
    }
    out.into_values().collect()
}

/// A heading block seen since the last table: its last row and its text.
type Heading = Option<(usize, String)>;

fn block(lines: &[Line], out: &mut Structure, heading: &mut Heading, date: Option<usize>) {
    let (first_row, last_row) = (lines[0].row, lines[lines.len() - 1].row);
    let (first_column, last_column) = span(lines);
    let wide = lines.iter().any(|line| line.cells.len() >= 2);
    let labels_at = if wide {
        columns_row(lines)
    } else {
        // One column: a label above values, or values alone.
        let values = |lines: &[Line]| lines.iter().filter(|l| l.wordy() == 0).count();
        if lines.len() >= 2 && lines[0].wordy() == 1 && values(&lines[1..]) * 2 >= lines.len() - 1 {
            Some(0)
        } else if lines.len() >= 2 && values(lines) * 2 >= lines.len() {
            None
        } else {
            for (at, line) in lines.iter().enumerate() {
                let class = keyword(line, at == 0, date).unwrap_or(if lines.len() <= 3 {
                    RowClass::SectionHeading
                } else {
                    RowClass::Data
                });
                out.classes.insert(line.row, class);
            }
            *heading = Some((last_row, lines[0].first_text()));
            return;
        }
    };
    let above = heading
        .take()
        .filter(|(row, _)| row + CONTINUATION_GAP + 1 >= first_row);
    if let Some(at) = labels_at {
        for line in &lines[..at] {
            out.classes.insert(line.row, RowClass::SectionHeading);
        }
        out.classes.insert(lines[at].row, RowClass::Header);
        let rows = &lines[at + 1..];
        let date = date.or_else(|| {
            lines[at].cells.iter().find_map(|(column, cell)| {
                crate::file_import::ledger::date_header(&cell.text).then_some(*column)
            })
        });
        let mut data_rows = 0;
        for (position, line) in rows.iter().enumerate() {
            let class = classify(line, position == 0, Some(&lines[at]), wide, date);
            data_rows += usize::from(class == RowClass::Data);
            out.classes.insert(line.row, class);
        }
        let (first_column, last_column) = span(&lines[at..]);
        out.tables.push(Table {
            range: Range {
                first_row: lines[at].row,
                first_column,
                last_row,
                last_column,
            },
            columns_row: Some(lines[at].row),
            columns: columns(Some(&lines[at]), rows),
            title: at
                .checked_sub(1)
                .map(|title| lines[title].first_text())
                .or(above.map(|(_, text)| text))
                .filter(|text| !text.is_empty()),
            data_rows,
            basis: "label_row_above_values",
        });
        return;
    }
    // No columns row of its own: the rest of the table above, or loose rows.
    let continued = above.is_none()
        && out.tables.last().is_some_and(|table| {
            table.columns_row.is_some()
                && table.range.last_row < first_row
                && first_row - table.range.last_row <= CONTINUATION_GAP + 1
                && table.range.first_column <= first_column
                && last_column <= table.range.last_column
        });
    let date = date.or_else(|| {
        out.tables
            .last()
            .filter(|_| continued)?
            .columns
            .iter()
            .find_map(|c| {
                crate::file_import::ledger::date_header(c.label.as_deref()?).then_some(c.column)
            })
    });
    let mut data_rows = 0;
    for (position, line) in lines.iter().enumerate() {
        let class = classify(line, position == 0 && !continued, None, wide, date);
        data_rows += usize::from(class == RowClass::Data);
        out.classes.insert(line.row, class);
    }
    if continued {
        let table = out.tables.last_mut().expect("checked above");
        table.range.last_row = last_row;
        table.data_rows += data_rows;
    } else if lines.len() >= 2 {
        out.tables.push(Table {
            range: Range {
                first_row,
                first_column,
                last_row,
                last_column,
            },
            columns_row: None,
            columns: columns(None, lines),
            title: above.map(|(_, text)| text).filter(|text| !text.is_empty()),
            data_rows,
            basis: "rows_without_a_label_row",
        });
    }
}

/// What kind of document a name, a title or a set of column labels suggests.
fn named(text: &str) -> Vec<&'static str> {
    let words = tokens(text);
    let compact = words.concat();
    let has = |word: &str| words.iter().any(|w| w == word);
    let mut out = vec![];
    let statement = compact.contains("einnahmenausgaben")
        || compact.contains("einnahmenueberschuss")
        || has("euer")
        || has("ear")
        || compact.contains("einnahmen") && compact.contains("ausgaben");
    if statement {
        out.push("einnahmen_ausgaben_rechnung");
    }
    if compact.contains("bilanz")
        || compact.contains("balancesheet")
        || has("aktiva")
        || has("passiva")
    {
        out.push("bilanz");
    }
    if !statement
        && words.iter().any(|w| {
            w.starts_with("rechnung")
                || w.starts_with("invoice")
                || w.ends_with("srechnung")
                || w.ends_with("srechnungen")
        })
    {
        out.push("invoice_list");
    }
    out
}

/// A label that names a column of addresses.
pub(super) fn address_label(label: &str) -> bool {
    let words = tokens(label);
    !words
        .iter()
        .any(|w| ["email", "mail", "ip"].contains(&w.as_str()))
        && words.iter().any(|w| {
            ["address", "addresses", "addr", "adresse", "adressen"].contains(&w.as_str())
                || w.ends_with("adresse")
                || w.ends_with("address")
        })
}

fn hints(sheet: &Sheet, structure: &Structure) -> Vec<Hint> {
    let mut out: Vec<Hint> = vec![];
    let mut add = |hint: &'static str, basis: &'static str| {
        if !out.iter().any(|known| known.hint == hint) {
            out.push(Hint { hint, basis });
        }
    };
    for hint in named(&sheet.name) {
        add(hint, "sheet_name");
    }
    let headings = structure
        .classes
        .iter()
        .filter(|(row, class)| **row <= TITLE_ROWS && **class == RowClass::SectionHeading)
        .filter_map(|(row, _)| sheet.rows.get(row)?.values().next())
        .map(|cell| cell.text.as_str());
    let titles = structure
        .tables
        .iter()
        .take(HINT_TABLES)
        .filter_map(|t| t.title.as_deref());
    for title in headings.chain(titles) {
        for hint in named(title) {
            add(hint, "title");
        }
    }
    for table in structure.tables.iter().take(HINT_TABLES) {
        let labels: Vec<String> = table
            .columns
            .iter()
            .filter_map(|column| column.label.clone())
            .collect();
        if labels.is_empty() {
            continue;
        }
        for hint in named(&labels.join(" | ")) {
            add(hint, "columns");
        }
        if labels.iter().any(|label| address_label(label)) {
            add("address_list", "columns");
        }
        let (plan, _) = super::super::ledger::infer_columns(&labels);
        if !plan["date"].is_null()
            && ["received", "sent", "amount"]
                .iter()
                .any(|field| !plan[field].is_null())
        {
            add("ledger_export", "columns");
        }
    }
    // A column that is mostly valid addresses, whatever it is called.
    for table in structure.tables.iter().take(HINT_TABLES) {
        let first = table
            .columns_row
            .map_or(table.range.first_row, |row| row + 1);
        let mut seen: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        for (_, cells) in sheet
            .rows
            .range(first..=table.range.last_row)
            .take(OBSERVED_ROWS)
        {
            for (column, cell) in cells.iter().filter(|(_, cell)| !cell.is_blank()) {
                let entry = seen.entry(*column).or_default();
                entry.0 += 1;
                entry.1 += usize::from(
                    cell.kind == CellKind::Text
                        && super::artifacts::address(kassiber_pytext::strip(&cell.text)).is_some(),
                );
            }
        }
        if seen
            .values()
            .any(|(filled, valid)| *valid >= 2 && valid * 10 >= filled * 6)
        {
            add("address_list", "cells");
        }
    }
    if out.is_empty() {
        out.push(Hint {
            hint: "unknown",
            basis: "none",
        });
    }
    out
}

pub fn analyze(sheet: &Sheet) -> Structure {
    analyze_with_date(sheet, None)
}

pub(in crate::file_import) fn analyze_with_date(sheet: &Sheet, date: Option<usize>) -> Structure {
    let lines: Vec<Line> = sheet
        .rows
        .iter()
        .map(|(row, cells)| Line {
            row: *row,
            cells: cells
                .iter()
                .filter(|(_, cell)| !cell.is_blank() || cell.has_formula())
                .map(|(column, cell)| (*column, cell))
                .collect(),
        })
        .filter(|line| !line.cells.is_empty())
        .collect();
    let mut out = Structure::default();
    let mut heading = None;
    let mut start = 0;
    while start < lines.len() {
        let mut end = start + 1;
        while end < lines.len() && lines[end].row == lines[end - 1].row + 1 {
            end += 1;
        }
        block(&lines[start..end], &mut out, &mut heading, date);
        start = end;
    }
    out.hints = hints(sheet, &out);
    out
}
