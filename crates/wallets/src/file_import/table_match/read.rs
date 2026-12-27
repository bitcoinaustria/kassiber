//! The table in a file: its sheet, delimiter, header row and cells.
use super::*;
use crate::file_import::workbook;

pub(super) use inbox::MAX_COLUMNS;
/// Rows searched for the header, below a title or an account's own lines.
const HEADER_WITHIN: usize = 60;
const MAX_SHEETS: usize = 12;

pub(super) struct Table {
    /// 1-based, for a workbook.
    pub sheet: Option<usize>,
    pub sheets: Vec<String>,
    /// 1-based; 0 when the table has no header row.
    pub header_row: usize,
    /// One per column; empty for a column without a name.
    pub headers: Vec<String>,
    /// The non-empty rows below the header, each with its 1-based file row.
    pub rows: Vec<(usize, Vec<String>)>,
    /// Cells a workbook stores as numbers with three decimals: `1.825` there
    /// is never 1825. By file row and column.
    typed: BTreeSet<(usize, usize)>,
    /// What the remembered matching is stored under; `None` without a header.
    pub key: Option<String>,
}
impl Table {
    /// The cells of file row `at`, one per column.
    pub fn shown(&self, at: usize) -> Vec<&str> {
        let row = self
            .rows
            .binary_search_by_key(&at, |(row, _)| *row)
            .map(|i| self.rows[i].1.as_slice())
            .unwrap_or_default();
        (0..self.headers.len())
            .map(|i| row.get(i).map_or("", String::as_str))
            .collect()
    }
    pub fn column(&self, index: usize) -> impl Iterator<Item = &str> {
        self.rows
            .iter()
            .map(move |(_, cells)| cells.get(index).map_or("", String::as_str))
    }
    pub fn lines<'a>(&'a self, plan: &'a Plan) -> impl Iterator<Item = Line<'a>> {
        self.rows.iter().map(move |(at, cells)| Line {
            plan,
            at: *at,
            cells,
            typed: &self.typed,
        })
    }
}

/// One row of the table.
#[derive(Clone, Copy)]
pub(super) struct Line<'a> {
    plan: &'a Plan,
    pub at: usize,
    pub cells: &'a [String],
    typed: &'a BTreeSet<(usize, usize)>,
}
impl<'a> Line<'a> {
    pub fn get(&self, index: Option<usize>) -> &'a str {
        index
            .and_then(|i| {
                self.plan
                    .edits
                    .get(&(self.at, i))
                    .or_else(|| self.cells.get(i))
            })
            .map_or("", String::as_str)
    }
    pub fn number(&self, index: Option<usize>) -> Option<values::Number> {
        let index = index?;
        let original = self.cells.get(index)?;
        // Inference and booking must see the same signed figure. A correction
        // changes neither the original denomination nor the file's locale.
        if let Some(edit) = self.plan.edits.get(&(self.at, index)) {
            return Some(values::Number {
                text: edit.replace(',', "."),
                unit: values::number(original).and_then(|n| n.unit),
                ambiguous: None,
                proves: None,
            });
        }
        let mut number = values::number(original)?;
        if number.ambiguous.is_some() && self.typed.contains(&(self.at, index)) {
            number.ambiguous = None;
        }
        Some(number)
    }
}

type Rows = Vec<Vec<String>>;

/// A delimited file, by the delimiter that splits most of its rows into the
/// same number of cells. A sniffer reads `600,00;1,20` rows as commas.
fn delimited_rows(text: &str) -> Result<Rows, AppError> {
    let mut rows = vec![];
    platform_csv::visit_inbox(text, Some(platform_csv::table_delimiter(text)), |row| {
        rows.push(row);
        Ok(())
    })?;
    Ok(rows)
}

/// Use the same dialect and heading detection for a saved custom CSV.
/// The original cells stay intact, including whitespace and record numbers.
pub(in crate::file_import) fn original_rows(
    text: &str,
) -> Result<Vec<(usize, Vec<String>)>, AppError> {
    let rows = delimited_rows(text)?;
    let (at, _) = header(&rows, &Memory::default());
    let mut table = Vec::new();
    if at.is_none() {
        table.push((0, Vec::new()));
    }
    table.extend(
        rows.into_iter()
            .enumerate()
            .skip(at.unwrap_or(0))
            .filter(|(_, row)| filled(row) > 0)
            .map(|(i, row)| (i + 1, row)),
    );
    let width = table
        .iter()
        .map(|(_, row)| row.len())
        .max()
        .unwrap_or_default();
    if let Some((_, header)) = table.first_mut() {
        header.resize(width, String::new());
    }
    Ok(table)
}

fn delimited(text: &str) -> Result<Rows, AppError> {
    let mut rows = delimited_rows(text)?;
    for row in &mut rows {
        for cell in row {
            let clean = kassiber_pytext::strip(cell);
            if clean.len() != cell.len() {
                *cell = clean.to_owned();
            }
        }
    }
    Ok(rows)
}

fn data(cell: &str) -> bool {
    values::number(cell).is_some()
        || values::when(cell).is_some()
        || values::clock(cell).is_some()
        || values::txid(cell)
}
fn filled(row: &[String]) -> usize {
    row.iter().filter(|c| !c.is_empty()).count()
}

/// The header row (0-based), and how many columns it names. A header holds
/// words only and is about as wide as the rows below it.
fn header(rows: &Rows, memory: &Memory) -> (Option<usize>, usize) {
    let mut widths: BTreeMap<usize, usize> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.iter().any(|c| data(c))).take(400) {
        *widths.entry(filled(row)).or_default() += 1;
    }
    let usual = widths
        .into_iter()
        .max_by_key(|(width, n)| (*n, *width))
        .map_or(0, |(width, _)| width);
    let mut best: Option<(usize, usize, usize)> = None;
    let (mut last_words, mut data_seen) = (None, false);
    for (at, row) in rows.iter().enumerate().take(HEADER_WITHIN) {
        let width = filled(row);
        if width == 0 {
            continue;
        }
        if memory.plan(&book::key(row)).is_some() {
            return (Some(at), usize::MAX);
        }
        if row.iter().any(|c| !c.is_empty() && data(c)) {
            data_seen |= width >= 3;
            continue;
        }
        if width < 2 {
            continue;
        }
        let named = row
            .iter()
            .filter(|cell| {
                let words = words::split(cell);
                let score = words::header(&words);
                FIELDS.iter().any(|(f, _)| score(*f) >= 60)
            })
            .count();
        if !data_seen {
            last_words = Some(at);
        }
        let score = named * 4 + usize::from(width + 1 >= usual) * 3;
        if named > 0 && best.is_none_or(|(_, seen, _)| score > seen) {
            best = Some((at, score, named));
        }
    }
    match best {
        Some((at, _, named)) => (Some(at), named),
        None => (last_words, 0),
    }
}

/// The heading of the table in a text and how many rows are below it, if it
/// holds one: columns of about one width with figures or dates in them.
pub(in crate::file_import) fn heading(text: &str) -> Option<(Vec<String>, usize)> {
    let rows = delimited(text).ok()?;
    let (at, _) = header(&rows, &Memory::default());
    let below: Vec<_> = (rows.iter().skip(at.map_or(0, |at| at + 1)))
        .filter(|row| filled(row) > 0)
        .collect();
    let width = match at {
        Some(at) => filled(&rows[at]),
        None => below.iter().map(|row| filled(row)).max()?,
    };
    let entry = |row: &&&Vec<String>| filled(row) >= 2 && row.iter().any(|cell| data(cell));
    let entries = below.iter().filter(entry).count();
    let rows_below = below.len();
    (width >= 3 && entries > 0 && 2 * entries >= rows_below).then(|| {
        let heading = at.map(|at| rows[at].clone()).unwrap_or_default();
        (heading, rows_below)
    })
}

pub(super) fn table(path: &str, plan: &Plan, memory: &Memory) -> Result<Table, AppError> {
    let kind = analysis::file_kind(path);
    let (mut sheet, mut sheets) = (None, vec![]);
    let mut typed = BTreeSet::new();
    let rows: Rows = match kind {
        "spreadsheet" => {
            sheets = ledger::xlsx::sheet_names(path)?;
            let read = |index: usize| -> Result<(Rows, BTreeSet<_>), AppError> {
                let name = ledger::SheetRef::Index(index);
                let (rows, ..) = ledger::xlsx::read_sheet(path, Some(&name))?;
                let mut typed = BTreeSet::new();
                let shown = rows
                    .iter()
                    .enumerate()
                    .map(|(at, row)| {
                        row.iter()
                            .enumerate()
                            .map(|(column, cell)| {
                                let text = values::shown(cell);
                                if cell.is_number()
                                    && values::number(&text).is_some_and(|n| n.ambiguous.is_some())
                                {
                                    typed.insert((at + 1, column));
                                }
                                text
                            })
                            .collect()
                    })
                    .collect();
                Ok((shown, typed))
            };
            if let Some(index) = plan.sheet {
                sheet = Some(index);
                let (rows, numbers) = read(index)?;
                typed = numbers;
                rows
            } else {
                // The sheet whose header names the most, the first on a tie.
                let mut best: Option<(usize, usize, Rows, BTreeSet<_>)> = None;
                for index in 1..=sheets.len().min(MAX_SHEETS) {
                    // A chart sheet has no cells.
                    let Ok((rows, numbers)) = read(index) else {
                        continue;
                    };
                    let (_, named) = header(&rows, memory);
                    if best.as_ref().is_none_or(|(_, seen, ..)| named > *seen) {
                        best = Some((index, named, rows, numbers));
                    }
                }
                let (index, _, rows, numbers) = best.ok_or_else(|| {
                    refuse(
                        "This workbook has no table",
                        "Export the history as CSV or XLSX.",
                    )
                })?;
                sheet = Some(index);
                typed = numbers;
                rows
            }
        }
        "delimited" => {
            if plan.sheet.is_some_and(|sheet| sheet != 1) {
                return Err(refuse("A delimited file has one sheet", "Leave sheet out."));
            }
            // Text in an assumed encoding is shown to the user before any
            // row is booked, and its figures are plain ASCII either way.
            delimited(&workbook::decoded(&csv::read_bytes(path)?)?.0)?
        }
        _ => {
            return Err(refuse(
                "Only CSV, TSV and XLSX tables can be matched",
                "Export the history as CSV or XLSX.",
            ))
        }
    };
    let at = match plan.header_row {
        Some(0) => None,
        Some(row) if rows.get(row - 1).is_some_and(|r| filled(r) > 0) => Some(row - 1),
        Some(row) => {
            return Err(refuse(
                format!("Row {row} is empty"),
                "Choose the row that names the columns.",
            ))
        }
        None => header(&rows, memory).0,
    };
    let key = at.and_then(|at| book::key(&rows[at]));
    let mut headers = at.map(|at| rows[at].clone()).unwrap_or_default();
    let body: Vec<(usize, Vec<String>)> = rows
        .into_iter()
        .enumerate()
        .skip(at.map_or(0, |at| at + 1))
        .filter(|(_, row)| filled(row) > 0)
        .map(|(at, row)| (at + 1, row))
        .collect();
    // Columns the header leaves unnamed still show; trailing empty ones go.
    let width = body
        .iter()
        .map(|(_, row)| row.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1))
        .chain([headers
            .iter()
            .rposition(|c| !c.is_empty())
            .map_or(0, |i| i + 1)])
        .max()
        .unwrap_or(0);
    if width > MAX_COLUMNS {
        return Err(refuse(
            format!("This table has more than {MAX_COLUMNS} columns"),
            "Export the transactions alone.",
        ));
    }
    // Shape analysis scans each column even for short, sparse rows.
    if width.saturating_mul(body.len()) > inbox::MAX_CELLS
        || sheet.is_some() && body.len() > inbox::MAX_ROWS
    {
        return Err(workbook::too_large());
    }
    headers.resize(width, String::new());
    Ok(Table {
        sheet,
        sheets,
        header_row: at.map_or(0, |at| at + 1),
        headers,
        rows: body,
        typed,
        key,
    })
}
