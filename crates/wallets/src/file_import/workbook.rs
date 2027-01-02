//! A workbook read as evidence: every sheet of an .xlsx/.xlsm (or a delimited
//! file as one sheet) with its cells, formulas, links, comments and merged
//! ranges, and a list of what was not read.
//!
//! Local and deterministic: no network, no clock, no logging. Nothing in the
//! file is executed or recalculated and no external reference is followed;
//! a link target is text. The zip and XML machinery and its bounds are the
//! generic ledger reader's (`ledger::xlsx`).
use super::ledger::xlsx::{self, Budget, Node};
use super::*;

pub mod artifacts;
pub mod key_wallets;
pub mod keys;
pub mod matching;
pub mod reference;
pub mod structure;
mod view;
pub use artifacts::Artifacts;
pub use view::{
    artifacts, artifacts_of, inspect, inspect_of, Access, DEFAULT_ARTIFACTS, DEFAULT_ROWS,
    MAX_ARTIFACTS, MAX_ROWS,
};

/// The open book that a workbook plan is bound to.
pub struct Book<'a> {
    pub conn: &'a kassiber_store::rusqlite::Connection,
    pub workspace_id: &'a str,
    pub profile_id: &'a str,
}

#[cfg(test)]
mod tests;

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONSHIP_ID: &str =
    "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id";
/// Excel's grid: a coordinate past it is not a cell.
const MAX_ROW: usize = 1_048_576;
const MAX_COLUMN: usize = 16_384;
/// A delimited file larger than this is refused, like `analysis`.
const MAX_DELIMITED_BYTES: u64 = super::analysis::MAX_ANALYZE_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    Text,
    Number,
    Date,
    Bool,
    Error,
    Blank,
}
impl CellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Date => "date",
            Self::Bool => "bool",
            Self::Error => "error",
            Self::Blank => "blank",
        }
    }
}

/// One stored cell. `text` is the value exactly as the file holds it: a
/// number is the text of `<v>`, never passed through a float.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub kind: CellKind,
    pub text: String,
    /// Validated ISO date/time or the ledger reader's reading of a date-styled number.
    pub iso: Option<String>,
    /// The formula as stored, without the leading `=`. The cached value stays
    /// in `text`; nothing is recalculated.
    pub formula: Option<String>,
    /// The cell holding the formula this one shares, where the file stores it
    /// only once.
    pub shared_formula: Option<String>,
    /// The custom number format of the cell's style. It is not applied.
    pub number_format: Option<String>,
}
impl Cell {
    pub fn is_blank(&self) -> bool {
        kassiber_pytext::strip(&self.text).is_empty()
    }
    pub fn has_formula(&self) -> bool {
        self.formula.is_some() || self.shared_formula.is_some()
    }
    fn text(text: &str) -> Self {
        Self {
            kind: CellKind::Text,
            text: text.to_owned(),
            iso: None,
            formula: None,
            shared_formula: None,
            number_format: None,
        }
    }
}

/// An inclusive 1-based rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Range {
    pub first_row: usize,
    pub first_column: usize,
    pub last_row: usize,
    pub last_column: usize,
}
impl Range {
    pub fn cell(row: usize, column: usize) -> Self {
        Self {
            first_row: row,
            first_column: column,
            last_row: row,
            last_column: column,
        }
    }
    /// `A1` or `A1:B2`, absolute markers allowed.
    pub fn parse(text: &str) -> Option<Self> {
        let (first, last) = text.split_once(':').unwrap_or((text, text));
        let (a, b) = (coordinate(first)?, coordinate(last)?);
        Some(Self {
            first_row: a.0.min(b.0),
            first_column: a.1.min(b.1),
            last_row: a.0.max(b.0),
            last_column: a.1.max(b.1),
        })
    }
    pub fn a1(&self) -> String {
        let first = a1(self.first_row, self.first_column);
        if (self.first_row, self.first_column) == (self.last_row, self.last_column) {
            first
        } else {
            format!("{first}:{}", a1(self.last_row, self.last_column))
        }
    }
    pub fn touches_rows(&self, first: usize, last: usize) -> bool {
        self.first_row <= last && self.last_row >= first
    }
}

/// `A`, `Z`, `AA` … for a 1-based column.
pub fn column_letters(mut column: usize) -> String {
    let mut out = vec![];
    while column > 0 {
        out.push(b'A' + ((column - 1) % 26) as u8);
        column = (column - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}
pub fn a1(row: usize, column: usize) -> String {
    format!("{}{row}", column_letters(column))
}
/// `(row, column)` of `A1` or `$A$1`, inside Excel's grid.
pub fn coordinate(text: &str) -> Option<(usize, usize)> {
    let text = kassiber_pytext::strip(text);
    let text = text.strip_prefix('$').unwrap_or(text);
    let split = text.find(|c: char| !c.is_ascii_alphabetic())?;
    let (letters, digits) = text.split_at(split);
    let digits = digits.strip_prefix('$').unwrap_or(digits);
    if letters.is_empty() || letters.len() > 3 || digits.is_empty() || digits.len() > 7 {
        return None;
    }
    let column = letters.bytes().fold(0usize, |n, b| {
        n * 26 + (b.to_ascii_uppercase() - b'A' + 1) as usize
    });
    let row = digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse::<usize>().ok())
        .flatten()?;
    ((1..=MAX_ROW).contains(&row) && (1..=MAX_COLUMN).contains(&column)).then_some((row, column))
}

/// A link on a sheet. `target` is the raw external target and never leaves
/// this crate in model-facing output; `location` is a place in this workbook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hyperlink {
    pub range: Range,
    pub target: Option<String>,
    pub location: Option<String>,
    pub display: String,
    /// From a `HYPERLINK()` formula rather than the sheet's link list.
    pub formula: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub row: usize,
    pub column: usize,
    /// Who wrote it, for a legacy comment that names its writer.
    pub by: Option<String>,
    pub text: String,
    pub threaded: bool,
}

/// Something the file holds that this reader does not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotRead {
    pub what: &'static str,
    pub count: Option<usize>,
    pub note: &'static str,
}
fn not_read(what: &'static str, count: usize, note: &'static str) -> NotRead {
    NotRead {
        what,
        count: Some(count),
        note,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetState {
    Visible,
    Hidden,
    VeryHidden,
}
impl SheetState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::VeryHidden => "veryHidden",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetKind {
    Worksheet,
    Chartsheet,
    /// A dialog or macro sheet, or a sheet whose part is missing.
    Other,
}
impl SheetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Worksheet => "worksheet",
            Self::Chartsheet => "chartsheet",
            Self::Other => "other",
        }
    }
}

pub struct Sheet {
    pub name: String,
    /// 1-based, in workbook order, counting every sheet.
    pub index: usize,
    pub state: SheetState,
    pub kind: SheetKind,
    /// Non-empty cells only, by row then column (both 1-based).
    pub rows: BTreeMap<usize, BTreeMap<usize, Cell>>,
    pub hyperlinks: Vec<Hyperlink>,
    // Source cells of assembled links can hold credentials in plain text.
    private_link_cells: std::collections::BTreeSet<(usize, usize)>,
    pub comments: Vec<Comment>,
    pub merged: Vec<Range>,
    /// Rows the file marks hidden; they are read like any other.
    pub hidden_rows: usize,
    /// A table handoff needs one visible value per position. Evidence
    /// inspection still shows the cells from irregular worksheets.
    pub(super) plain_grid: bool,
    pub not_read: Vec<NotRead>,
    /// Guesses about the sheet's tables and rows (`structure`).
    pub structure: structure::Structure,
}
impl Sheet {
    fn new(name: &str, index: usize) -> Self {
        Self {
            name: name.to_owned(),
            index,
            state: SheetState::Visible,
            kind: SheetKind::Worksheet,
            rows: BTreeMap::new(),
            hyperlinks: vec![],
            private_link_cells: Default::default(),
            comments: vec![],
            merged: vec![],
            hidden_rows: 0,
            plain_grid: true,
            not_read: vec![],
            structure: Default::default(),
        }
    }
    pub fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        self.rows.get(&row)?.get(&column)
    }
    pub(super) fn has_private_link_cells(&self) -> bool {
        !self.private_link_cells.is_empty()
    }
    pub fn cell_count(&self) -> usize {
        self.rows.values().map(BTreeMap::len).sum()
    }
    pub fn formula_count(&self) -> usize {
        self.rows
            .values()
            .flat_map(BTreeMap::values)
            .filter(|cell| cell.has_formula())
            .count()
    }
    /// The rectangle around every stored cell.
    pub fn used_range(&self) -> Option<Range> {
        let first_row = *self.rows.keys().next()?;
        let last_row = *self.rows.keys().next_back()?;
        let columns = || self.rows.values().flat_map(|row| row.keys().copied());
        Some(Range {
            first_row,
            first_column: columns().min()?,
            last_row,
            last_column: columns().max()?,
        })
    }
}

/// One cell of a row's context: the column, the label a table's columns row
/// gives it (a guess) and the cell.
pub struct ContextCell<'a> {
    pub row: usize,
    pub column: usize,
    pub label: Option<&'a str>,
    pub cell: &'a Cell,
}

pub struct Workbook {
    /// `analysis::file_kind`: `spreadsheet` or `delimited`.
    pub kind: &'static str,
    /// Lowercase, with its dot.
    pub extension: String,
    pub size_bytes: u64,
    /// Of the file's bytes.
    pub sha256: String,
    /// How a delimited file was decoded.
    pub encoding: Option<&'static str>,
    pub sheets: Vec<Sheet>,
    pub not_read: Vec<NotRead>,
}
impl Workbook {
    /// Reads `path` (.xlsx, .xlsm, .csv, .tsv, .txt) in full, within the
    /// ledger reader's archive, XML, cell and memory bounds.
    pub fn read(path: &str) -> Result<Self, AppError> {
        let kind = super::analysis::file_kind(path);
        if !["spreadsheet", "delimited"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Only .xlsx, .xlsm, .csv, .tsv and .txt files can be read as a workbook",
            )
            .with_hint("Re-save the file as .xlsx or CSV and try again."));
        }
        let file = std::path::Path::new(path);
        if kassiber_paths::upload::bytes(file).is_none() && !file.is_file() {
            return Err(
                AppError::new("not_found", format!("File not found: {path}"))
                    .with_hint("Check the path."),
            );
        }
        let extension = super::analysis::splitext(path).to_lowercase();
        if kind == "spreadsheet" {
            let bytes = xlsx::file_bytes(path).map_err(reworded)?;
            return Self::spreadsheet_bytes(bytes, extension);
        }
        let bytes = delimited_bytes(path)?;
        let (text, encoding) = decoded(&bytes)?;
        let mut sheet = Sheet::new("data", 1);
        let mut budget = Budget::default();
        let mut row = 0;
        super::platform_csv::visit_delimited(&text, MAX_COLUMN, |record| {
            row += 1;
            if row > MAX_ROW {
                return Err(too_large());
            }
            for (column, value) in record.iter().enumerate() {
                if value.is_empty() {
                    continue;
                }
                budget.cells += 1;
                if budget.cells > xlsx::MAX_CELLS {
                    return Err(too_large());
                }
                budget
                    .charge(128 + 2 * (std::mem::size_of::<Cell>() + value.len()))
                    .map_err(|_| too_large())?;
                sheet
                    .rows
                    .entry(row)
                    .or_default()
                    .insert(column + 1, Cell::text(value));
            }
            Ok(())
        })?;
        sheet.structure = structure::analyze(&sheet);
        Ok(Self {
            kind,
            extension,
            size_bytes: bytes.len() as u64,
            sha256: digest(&bytes),
            encoding: Some(encoding),
            sheets: vec![sheet],
            not_read: vec![NotRead {
                what: "delimited_rows",
                count: None,
                note: "A delimited file has no types, formulas, links or comments: every cell is text, and a row is a record, which a quoted line break makes longer than one line.",
            }],
        })
    }
    /// Also used by the inbox on an already-bounded local file. No path is reopened.
    pub(super) fn spreadsheet_bytes(bytes: Vec<u8>, extension: String) -> Result<Self, AppError> {
        let (size_bytes, sha256) = (bytes.len() as u64, digest(&bytes));
        let (sheets, not_read) = spreadsheet(bytes).map_err(reworded)?;
        Ok(Self {
            kind: "spreadsheet",
            extension,
            size_bytes,
            sha256,
            encoding: None,
            sheets,
            not_read,
        })
    }

    /// A sheet by its 1-based index.
    pub fn sheet(&self, index: usize) -> Option<&Sheet> {
        self.sheets.get(index.checked_sub(1)?)
    }
    /// The non-empty cells of one row with the labels of the table around
    /// them, where a columns row was found.
    pub fn row_context(&self, sheet_index: usize, row: usize) -> Vec<ContextCell<'_>> {
        let Some(sheet) = self.sheet(sheet_index) else {
            return vec![];
        };
        let Some(cells) = sheet.rows.get(&row) else {
            return vec![];
        };
        cells
            .iter()
            .filter(|(_, cell)| !cell.is_blank())
            .map(|(column, cell)| ContextCell {
                row,
                column: *column,
                label: sheet.structure.label(row, *column),
                cell,
            })
            .collect()
    }
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(super) fn too_large() -> AppError {
    AppError::new(
        "validation",
        "Could not read workbook: File exceeds bounded reader limits",
    )
    .with_hint("Split the file, or keep only the sheets that matter.")
}
fn unreadable(error: std::io::Error) -> AppError {
    AppError::new(
        "validation",
        format!("Could not read workbook: {}", error.kind()),
    )
    .with_hint("Check the file and try again.")
}
/// The shared reader words its refusals for a ledger import.
fn reworded(mut error: AppError) -> AppError {
    if let Some(rest) = error
        .message
        .strip_prefix("Could not read .xlsx ledger file: ")
    {
        error.message = format!("Could not read workbook: {rest}");
        error.hint = Some("Re-save the file as .xlsx or CSV and try again.".into());
    }
    error
}

fn delimited_bytes(path: &str) -> Result<Vec<u8>, AppError> {
    use std::io::Read;
    let mut bytes = vec![];
    kassiber_paths::upload::open(path)
        .and_then(|f| f.take(MAX_DELIMITED_BYTES + 1).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_DELIMITED_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

/// A BOM is an encoding declaration. Never retry a malformed signed file
/// as an unsigned spreadsheet or discard a partial code unit.
pub(super) fn table_text(bytes: &[u8]) -> Result<(String, &'static str), AppError> {
    for (mark, little) in [([0xff, 0xfe], true), ([0xfe, 0xff], false)] {
        if let Some(rest) = bytes.strip_prefix(&mark) {
            let invalid = || {
                AppError::new("validation", "Invalid UTF-16 table")
                    .with_hint("Save the table as UTF-8 or UTF-16 with a byte order mark.")
            };
            let (pairs, tail) = rest.as_chunks::<2>();
            if !tail.is_empty() {
                return Err(invalid());
            }
            let units = pairs.iter().map(|pair| {
                if little {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            });
            let text = char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .map_err(|_| invalid())?;
            csv::check_text(&text)?;
            return Ok((text, "utf-16"));
        }
    }
    Ok((csv::utf8(bytes)?.to_owned(), "utf-8"))
}

/// Only the evidence viewer can label an unsigned workbook as an assumed
/// encoding. A ledger never books rows on that assumption.
fn decoded(bytes: &[u8]) -> Result<(String, &'static str), AppError> {
    if bytes.starts_with(b"\xef\xbb\xbf")
        || bytes.starts_with(b"\xff\xfe")
        || bytes.starts_with(b"\xfe\xff")
        || std::str::from_utf8(bytes).is_ok()
    {
        return table_text(bytes);
    }
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    let text: String = bytes
        .iter()
        .map(|b| match b {
            0x80..=0x9f => HIGH[(b - 0x80) as usize],
            _ => char::from(*b),
        })
        .collect();
    csv::check_text(&text)?;
    Ok((text, "windows-1252 (assumed)"))
}

struct Relations {
    /// Relationship id to an external target.
    external: BTreeMap<String, String>,
    comments: Vec<String>,
    threaded: Vec<String>,
    /// Relationship type suffix to how many the sheet has.
    kinds: BTreeMap<String, usize>,
}
fn relations(
    archive: &BTreeMap<String, Vec<u8>>,
    part: &str,
    budget: &mut Budget,
) -> Result<Relations, AppError> {
    let mut out = Relations {
        external: BTreeMap::new(),
        comments: vec![],
        threaded: vec![],
        kinds: BTreeMap::new(),
    };
    let (directory, name) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(content) = archive.get(&format!("{directory}/_rels/{name}.rels")) else {
        return Ok(out);
    };
    let node = xlsx::metadata_xml(content, budget)?;
    for relation in node.children("Relationship") {
        let kind = relation.attr("Type").rsplit('/').next().unwrap_or_default();
        let target = relation.attr("Target");
        budget.charge(128 + 2 * target.len())?;
        *out.kinds.entry(kind.to_owned()).or_default() += 1;
        if relation.attr("TargetMode") == "External" {
            if kind == "hyperlink" {
                out.external
                    .insert(relation.attr("Id").to_owned(), target.to_owned());
            }
        } else if kind == "comments" {
            out.comments.push(xlsx::path(directory, target));
        } else if kind == "threadedComment" {
            out.threaded.push(xlsx::path(directory, target));
        }
    }
    Ok(out)
}

fn spreadsheet(bytes: Vec<u8>) -> Result<(Vec<Sheet>, Vec<NotRead>), AppError> {
    let archive = xlsx::unpack(bytes)?;
    let mut budget = Budget::default();
    let package = xlsx::package(&archive, &mut budget)?;
    let mut sheets = vec![];
    for (position, entry) in package
        .workbook
        .child("sheets")
        .into_iter()
        .flat_map(|list| list.children("sheet"))
        .enumerate()
    {
        let mut sheet = Sheet::new(entry.attr("name"), position + 1);
        budget.charge(256 + 2 * sheet.name.len())?;
        sheet.state = match entry.attr("state") {
            "hidden" => SheetState::Hidden,
            "veryHidden" => SheetState::VeryHidden,
            _ => SheetState::Visible,
        };
        let part = package.targets.get(entry.attr(RELATIONSHIP_ID));
        sheet.kind = match part {
            Some((_, kind)) if kind.ends_with("/worksheet") => SheetKind::Worksheet,
            Some((_, kind)) if kind.ends_with("/chartsheet") => SheetKind::Chartsheet,
            _ => SheetKind::Other,
        };
        match (sheet.kind, part.and_then(|(part, _)| archive.get(part))) {
            (SheetKind::Worksheet, Some(content)) => {
                let part = &part.unwrap().0;
                let node = xlsx::xml(content, &mut budget)?;
                let relations = relations(&archive, part, &mut budget)?;
                worksheet(
                    &mut sheet,
                    &node,
                    &relations,
                    &package,
                    &archive,
                    &mut budget,
                )?;
            }
            (SheetKind::Chartsheet, _) => sheet.not_read.push(NotRead {
                what: "chartsheet",
                count: None,
                note: "A chart sheet holds a chart, which is not read.",
            }),
            _ => sheet.not_read.push(NotRead {
                what: "sheet_part",
                count: None,
                note: "This sheet is not a worksheet (a dialog or macro sheet, or its part is missing) and is not read.",
            }),
        }
        sheet.structure = structure::analyze(&sheet);
        sheets.push(sheet);
    }
    let mut missing = vec![
        NotRead {
            what: "formatting",
            count: None,
            note: "Fonts, colours and displayed number formatting are not applied: a value is the stored one, and a currency or unit that only the number format shows is reported as number_format, not in the text.",
        },
    ];
    let formulas: usize = sheets.iter().map(Sheet::formula_count).sum();
    if formulas > 0 {
        missing.push(not_read(
            "formulas",
            formulas,
            "Formulas are reported as text next to the value the file cached; nothing is recalculated.",
        ));
    }
    let count_of = |name: &str| {
        package
            .workbook
            .child(name)
            .map_or(0, |node| node.children.len())
    };
    let members = |prefix: &str| {
        archive
            .keys()
            .filter(|name| name.starts_with(prefix))
            .count()
    };
    for (what, count, note) in [
        (
            "macros",
            archive
                .keys()
                .filter(|name| name.ends_with("vbaProject.bin"))
                .count(),
            "A macro project is present. Macros are never read or run.",
        ),
        (
            "external_workbook_links",
            count_of("externalReferences"),
            "Links to other workbooks are never followed; cells keep the values the file cached.",
        ),
        (
            "data_connections",
            members("xl/connections"),
            "Data connections and queries are never refreshed.",
        ),
        (
            "pivot_caches",
            count_of("pivotCaches"),
            "Pivot caches are not read.",
        ),
        (
            "defined_names",
            count_of("definedNames"),
            "Defined names are not read.",
        ),
        (
            "embedded_files",
            members("xl/embeddings/") + members("xl/media/"),
            "Embedded images and files are not read.",
        ),
    ] {
        if count > 0 {
            missing.push(not_read(what, count, note));
        }
    }
    Ok((sheets, missing))
}

fn worksheet(
    sheet: &mut Sheet,
    node: &Node,
    relations: &Relations,
    package: &xlsx::Package,
    archive: &BTreeMap<String, Vec<u8>>,
    budget: &mut Budget,
) -> Result<(), AppError> {
    if node.namespace != MAIN {
        sheet.not_read.push(NotRead {
            what: "worksheet_dialect",
            count: None,
            note: "This sheet is not in the standard spreadsheet namespace (a Strict Open XML file) and is not read.",
        });
        return Ok(());
    }
    sheet.plain_grid = node.children("sheetData").count() == 1
        && !node
            .children("cols")
            .flat_map(|cols| cols.children("col"))
            .any(|col| matches!(col.attr("hidden"), "true" | "1"));
    // Shared formulas: the cell that holds the text, by shared index.
    let mut masters: BTreeMap<String, String> = BTreeMap::new();
    let mut dependents = vec![];
    let mut current = 0;
    for row in node
        .child("sheetData")
        .into_iter()
        .flat_map(|data| data.children("row"))
    {
        let next = row.integer("r", current + 1)?;
        sheet.plain_grid &= next > current;
        current = next;
        if ["1", "true"].contains(&row.attr("hidden")) {
            sheet.hidden_rows += 1;
        }
        let mut column = 0usize;
        for c in row.children("c") {
            let (r, at) = if c.attr("r").is_empty() {
                (current, column + 1)
            } else {
                coordinate(c.attr("r")).ok_or_else(|| xlsx::error("Invalid cell coordinates"))?
            };
            sheet.plain_grid &= r == current && at > column && c.child("f").is_none();
            column = at;
            if r == 0 || r > MAX_ROW || column > MAX_COLUMN {
                return Err(xlsx::error("Invalid cell coordinates"));
            }
            budget.cells += 1;
            if budget.cells > xlsx::MAX_CELLS {
                return Err(xlsx::bounded());
            }
            let Some(cell) = cell(c, package, budget)? else {
                continue;
            };
            let formula = c.child("f");
            if let Some(shared) = formula
                .filter(|f| f.attr("t") == "shared")
                .map(|f| f.attr("si"))
            {
                if cell.formula.is_some() {
                    if masters.insert(shared.to_owned(), a1(r, column)).is_some() {
                        return Err(unknown_link_sources());
                    }
                } else {
                    dependents.push((r, column, shared.to_owned()));
                }
            }
            if cell.kind == CellKind::Blank && cell.formula.is_none() && formula.is_none() {
                continue;
            }
            sheet.rows.entry(r).or_default().insert(column, cell);
        }
    }
    for (row, column, shared) in dependents {
        if let Some(cell) = sheet.rows.get_mut(&row).and_then(|r| r.get_mut(&column)) {
            cell.shared_formula = Some(
                masters
                    .get(&shared)
                    .ok_or_else(unknown_link_sources)?
                    .clone(),
            );
        }
    }
    for merge in node
        .child("mergeCells")
        .into_iter()
        .flat_map(|list| list.children("mergeCell"))
    {
        if let Some(range) = Range::parse(merge.attr("ref")) {
            budget.charge(2 * std::mem::size_of::<Range>())?;
            sheet.merged.push(range);
        }
    }
    for link in node
        .child("hyperlinks")
        .into_iter()
        .flat_map(|list| list.children("hyperlink"))
    {
        let Some(range) = Range::parse(link.attr("ref")) else {
            continue;
        };
        let location = Some(link.attr("location")).filter(|s| !s.is_empty());
        let external = relations.external.get(link.attr(RELATIONSHIP_ID));
        let (target, location) = match (external, location) {
            (Some(target), Some(fragment)) => (Some(format!("{target}#{fragment}")), None),
            (Some(target), None) => (Some(target.clone()), None),
            (None, location) => (None, location.map(str::to_owned)),
        };
        if target.is_none() && location.is_none() {
            continue;
        }
        let display = sheet
            .cell(range.first_row, range.first_column)
            .map(|cell| cell.text.clone())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| link.attr("display").to_owned());
        budget.charge(256 + 2 * (target.as_ref().map_or(0, String::len) + display.len()))?;
        sheet.hyperlinks.push(Hyperlink {
            range,
            target,
            location,
            display,
            formula: false,
        });
    }
    let mut formula_links = vec![];
    let mut private_link_cells = std::collections::BTreeSet::new();
    for (row, cells) in &sheet.rows {
        for (column, cell) in cells {
            // Excel stores a copied formula only at its master. Charge repeated
            // parsing before scanning the same expression for each dependent.
            let (formula, shift) = if let Some(master) = &cell.shared_formula {
                let (r, c) = coordinate(master).ok_or_else(unknown_link_sources)?;
                let formula = sheet
                    .cell(r, c)
                    .and_then(|m| m.formula.as_deref())
                    .ok_or_else(unknown_link_sources)?;
                budget.charge(formula.len())?;
                (
                    formula,
                    (*row as isize - r as isize, *column as isize - c as isize),
                )
            } else if let Some(formula) = cell.formula.as_deref() {
                (formula, (0, 0))
            } else {
                continue;
            };
            let mut sources = vec![];
            let Some((target, display)) = hyperlink_formula(formula, budget, shift, |r, c| {
                let Some(source) = sheet.cell(r, c) else {
                    return Ok("");
                };
                // Masking a cached result alone would expose its inputs.
                if source.has_formula() {
                    return Err(unknown_link_sources());
                }
                let value = source.text.as_str();
                sources.push(((r, c), value));
                Ok(value)
            })?
            else {
                continue;
            };
            let public = target
                .as_deref()
                .filter(|_| !sources.is_empty())
                .map(artifacts::public_link_values)
                .unwrap_or_default();
            for (at, value) in sources {
                let disclosed = public.contains(value)
                    || (value.len() == 64
                        && value.bytes().all(|b| b.is_ascii_hexdigit())
                        && public.contains(&value.to_ascii_lowercase()));
                if !value.is_empty() && !disclosed && private_link_cells.insert(at) {
                    budget.charge(64)?;
                }
            }
            let Some(target) = target else {
                continue;
            };
            budget.charge(256 + 2 * display.as_ref().unwrap_or(&cell.text).len())?;
            let display = display.unwrap_or_else(|| cell.text.clone());
            formula_links.push(Hyperlink {
                range: Range::cell(*row, *column),
                target: Some(target),
                location: None,
                display,
                formula: true,
            });
        }
    }
    sheet.private_link_cells = private_link_cells;
    sheet.hyperlinks.extend(formula_links);
    sheet
        .hyperlinks
        .sort_by_key(|link| (link.range, link.formula));
    comments(sheet, relations, archive, budget)?;
    let children = |name: &str| node.children(name).count();
    let kinds = |name: &str| relations.kinds.get(name).copied().unwrap_or(0);
    for (what, count, note) in [
        (
            "drawings",
            kinds("drawing"),
            "Charts, images and shapes on the sheet are not read.",
        ),
        (
            "pivot_tables",
            kinds("pivotTable"),
            "Pivot tables are not read; cells they filled are read as values.",
        ),
        (
            "structured_tables",
            kinds("table"),
            "Structured table definitions (names, filters, totals settings) are not read; their cells are.",
        ),
        (
            "embedded_objects",
            kinds("oleObject") + kinds("control") + kinds("package"),
            "Embedded objects and form controls are not read or run.",
        ),
        (
            "data_validations",
            children("dataValidations"),
            "Data validation rules are not read.",
        ),
        (
            "conditional_formats",
            children("conditionalFormatting"),
            "Conditional formatting is not read.",
        ),
        (
            "threaded_comment_writers",
            sheet.comments.iter().filter(|c| c.threaded).count(),
            "Who wrote a threaded comment is not resolved.",
        ),
    ] {
        if count > 0 {
            sheet.not_read.push(not_read(what, count, note));
        }
    }
    Ok(())
}

/// A date tag alone says nothing about the contents of `<v>`. Keep arbitrary
/// text solely in the masked text path, including in an artefact's context.
fn typed_date(raw: &str) -> Option<String> {
    let value = raw.strip_suffix('Z').unwrap_or(raw);
    if value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || b"-+:T.,".contains(&b))
    {
        return None;
    }
    // Validate a time-only cell against a fixed day without adding it to the result.
    if value.as_bytes().get(2) == Some(&b':') {
        crate::time::instant(&format!("2000-01-01T{value}")).ok()??;
    } else {
        crate::time::instant(value).ok()??;
    }
    Some(value.to_owned())
}

/// One `<c>`: `None` for a cell with neither a value nor a formula.
fn cell(c: &Node, package: &xlsx::Package, budget: &mut Budget) -> Result<Option<Cell>, AppError> {
    let raw = c
        .child("v")
        .map(|v| v.text.as_str())
        .filter(|s| !s.is_empty());
    let formula = c
        .child("f")
        .map(|f| f.text.as_str())
        .filter(|s| !s.is_empty());
    let kind = c.attr("t");
    if raw.is_none() && formula.is_none() && kind != "inlineStr" && c.child("f").is_none() {
        return Ok(None);
    }
    let style = c.integer("s", 0).unwrap_or(0);
    let shared = (kind == "s")
        .then(|| {
            raw.map(|raw| {
                raw.parse::<usize>()
                    .map_err(|_| xlsx::error("invalid shared string index"))
                    .and_then(|index| {
                        package
                            .shared
                            .get(index)
                            .ok_or_else(|| xlsx::error("list index out of range"))
                    })
            })
            .transpose()
        })
        .transpose()?
        .flatten();
    let (kind, text, iso) = match (kind, raw) {
        ("inlineStr", _) => (
            CellKind::Text,
            c.child("is").map(xlsx::rich).unwrap_or_default(),
            None,
        ),
        ("s", _) => (CellKind::Text, shared.cloned().unwrap_or_default(), None),
        (_, None) => (CellKind::Blank, String::new(), None),
        ("b", Some(raw)) => (
            CellKind::Bool,
            if kassiber_pytext::strip(raw) == "0" {
                "FALSE"
            } else {
                "TRUE"
            }
            .to_owned(),
            None,
        ),
        ("e", Some(raw)) => (CellKind::Error, raw.to_owned(), None),
        ("d", Some(raw)) => (CellKind::Date, raw.to_owned(), typed_date(raw)),
        ("" | "n", Some(raw)) => match raw.parse::<f64>() {
            Ok(number) => match package.styles.get(style).copied().unwrap_or_default() {
                (true, duration) => (
                    CellKind::Date,
                    raw.to_owned(),
                    // A serial outside the calendar has no reading.
                    xlsx::serial(number, package.mac, duration)
                        .as_str()
                        .filter(|reading| !reading.starts_with('#'))
                        .map(str::to_owned),
                ),
                _ => (CellKind::Number, raw.to_owned(), None),
            },
            Err(_) => (CellKind::Text, raw.to_owned(), None),
        },
        (_, Some(raw)) => (CellKind::Text, raw.to_owned(), None),
    };
    let kind = if kind == CellKind::Text && text.is_empty() {
        CellKind::Blank
    } else {
        kind
    };
    let number_format = matches!(kind, CellKind::Number | CellKind::Date)
        .then(|| package.formats.get(style).and_then(Option::as_deref))
        .flatten();
    budget.charge(
        128 + 2 * std::mem::size_of::<Cell>()
            + 2 * (text.len().max(64)
                + formula.map_or(0, str::len)
                + number_format.map_or(0, str::len)),
    )?;
    Ok(Some(Cell {
        kind,
        text,
        iso,
        formula: formula.map(str::to_owned),
        shared_formula: None,
        number_format: number_format.map(str::to_owned),
    }))
}

fn comments(
    sheet: &mut Sheet,
    relations: &Relations,
    archive: &BTreeMap<String, Vec<u8>>,
    budget: &mut Budget,
) -> Result<(), AppError> {
    let mut found = vec![];
    for content in relations.threaded.iter().filter_map(|p| archive.get(p)) {
        let node = xlsx::xml(content, budget)?;
        for comment in node.children("threadedComment") {
            let Some((row, column)) = coordinate(comment.attr("ref")) else {
                continue;
            };
            let text = comment
                .child("text")
                .map(|t| t.text.clone())
                .unwrap_or_default();
            budget.charge(256 + 2 * text.len())?;
            found.push(Comment {
                row,
                column,
                by: None,
                text,
                threaded: true,
            });
        }
    }
    let threaded: std::collections::BTreeSet<_> = found.iter().map(|c| (c.row, c.column)).collect();
    for content in relations.comments.iter().filter_map(|p| archive.get(p)) {
        let node = xlsx::xml(content, budget)?;
        let writers: Vec<&str> = node
            .child("authors")
            .into_iter()
            .flat_map(|list| list.children("author"))
            .map(|writer| writer.text.as_str())
            .collect();
        for comment in node
            .child("commentList")
            .into_iter()
            .flat_map(|list| list.children("comment"))
        {
            let Some((row, column)) = coordinate(comment.attr("ref")) else {
                continue;
            };
            let text = comment.child("text").map(xlsx::rich).unwrap_or_default();
            // Excel leaves a legacy stand-in beside each threaded comment.
            if threaded.contains(&(row, column)) && text.starts_with("[Threaded comment]") {
                continue;
            }
            let by = comment
                .attr("authorId")
                .parse::<usize>()
                .ok()
                .and_then(|index| writers.get(index))
                .filter(|name| !name.is_empty() && !name.starts_with("tc={"))
                .map(|name| (*name).to_owned());
            budget.charge(256 + 2 * (text.len() + by.as_ref().map_or(0, String::len)))?;
            found.push(Comment {
                row,
                column,
                by,
                text,
                threaded: false,
            });
        }
    }
    found.sort_by_key(|c| (c.row, c.column, c.threaded));
    sheet.comments = found;
    Ok(())
}

// Never project a hyperlink expression or interpret its individual operands
// as evidence. Only the assembled target has a meaningful explorer route.
fn link_expression(formula: &str) -> bool {
    formula
        .as_bytes()
        .windows(9)
        .any(|s| s.eq_ignore_ascii_case(b"hyperlink"))
}

fn unknown_link_sources() -> AppError {
    AppError::new(
        "workbook_private_link_cells",
        "Cannot safely identify all source cells of a workbook hyperlink.",
    )
}

/// The arguments of the first `HYPERLINK(` in a formula: the target and the
/// display text. A target is resolved only from string literals joined with
/// `&` and references to plain cells of the same sheet;
/// anything else leaves it `None`. Nothing is evaluated.
type FormulaLink = (Option<String>, Option<String>);
fn hyperlink_formula<'a>(
    formula: &str,
    budget: &mut Budget,
    shift: (isize, isize),
    mut lookup: impl FnMut(usize, usize) -> Result<&'a str, AppError>,
) -> Result<Option<FormulaLink>, AppError> {
    const CALL: &str = "HYPERLINK";
    let mut quote = None;
    let mut start = None;
    let mut identifier = false;
    for (i, c) in formula.char_indices() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() {
            if matches!(c, '"' | '\'') {
                quote = Some(c);
            } else if !identifier
                && formula[i..]
                    .get(..CALL.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(CALL))
            {
                let tail = formula[i + CALL.len()..].trim_start();
                if tail.starts_with('(') {
                    start = Some(formula.len() - tail.len() + 1);
                    break;
                }
            }
        }
        identifier = c.is_alphanumeric() || c == '_';
    }
    let Some(start) = start else {
        return Ok(None);
    };
    let args = &formula[start..];
    let (mut quoted, mut depth, mut from) = (false, 0usize, 0);
    let mut arguments = vec![];
    let mut closed = false;
    for (i, c) in args.char_indices() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => (),
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ',' | ';' | ')' if depth == 0 => {
                arguments.push(&args[from..i]);
                if c == ')' {
                    closed = true;
                    break;
                }
                if arguments.len() == 2 {
                    return Ok(None);
                }
                from = i + 1;
            }
            _ => (),
        }
    }
    if !closed {
        return Ok(None);
    }
    let literal = |text: &str| {
        let inner = kassiber_pytext::strip(text)
            .strip_prefix('"')?
            .strip_suffix('"')?;
        let unescaped = inner.replace("\"\"", "\u{0}");
        (!unescaped.contains('"')).then(|| unescaped.replace('\u{0}', "\""))
    };
    let display = arguments.get(1).and_then(|s| literal(s));
    let mut operand = |token: &str, budget: &mut Budget| -> Result<Option<&'a str>, AppError> {
        let Some((row, column)) = coordinate(token) else {
            return Ok(None);
        };
        // A dollar before the letters fixes the column, one before the digits fixes the row.
        let index = |n: usize, delta, fixed, max| {
            n.checked_add_signed(if fixed { 0 } else { delta })
                .filter(|i| (1..=max).contains(i))
                .ok_or_else(unknown_link_sources)
        };
        let row = index(
            row,
            shift.0,
            token.trim_start_matches('$').contains('$'),
            MAX_ROW,
        )?;
        let column = index(column, shift.1, token.starts_with('$'), MAX_COLUMN)?;
        // Each occurrence can add a coordinate and borrowed value to sources,
        // even in an unresolved concatenation with no output string.
        budget.charge(64)?;
        lookup(row, column).map(Some)
    };
    if args.split('"').step_by(2).any(link_expression) {
        return Err(unknown_link_sources());
    }
    let mut out = String::new();
    let mut quoted = false;
    for piece in arguments[0].split(|c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == '&' && !quoted
    }) {
        let piece = kassiber_pytext::strip(piece);
        let value = literal(piece);
        let part = if let Some(text) = &value {
            text.as_str()
        } else if let Some(text) = operand(piece, budget)? {
            text
        } else {
            // An unsupported expression can still read private cells. Collect
            // all direct references, including those after the first function.
            // Indirection, ranges and other sheets have no safe local scope.
            for part in arguments[0].split('"').step_by(2) {
                for token in part.split(|c: char| c.is_whitespace() || "(),;&".contains(c)) {
                    if operand(token, budget)?.is_none()
                        && !token.bytes().all(|b| b.is_ascii_digit())
                        && ![
                            "CONCAT",
                            "_xlfn.CONCAT",
                            "CONCATENATE",
                            "TEXTJOIN",
                            "_xlfn.TEXTJOIN",
                            "TRUE",
                            "FALSE",
                        ]
                        .iter()
                        .any(|name| token.eq_ignore_ascii_case(name))
                    {
                        return Err(unknown_link_sources());
                    }
                }
            }
            return Ok(Some((None, display)));
        };
        budget.charge(2 * part.len())?;
        out.push_str(part);
    }
    Ok(Some(((!out.is_empty()).then_some(out), display)))
}

/// Extra checks before explicitly retaining an uploaded working copy.
/// Only inspect the exact bounded bytes the daemon intends to store.
pub fn can_keep(path: &str, bytes: &[u8]) -> bool {
    let clean = |text: &str| super::ecash::without_tokens(text).is_none();
    let name = std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name.is_empty()
        || !keys::scan(name).is_empty()
        || !clean(name)
        || !clean(&String::from_utf8_lossy(bytes))
    {
        return false;
    }
    match super::analysis::file_kind(path) {
        "spreadsheet" => {
            let Ok(entries) = xlsx::unpack(bytes.to_vec()) else {
                return false;
            };
            if entries
                .values()
                .any(|b| !clean(&String::from_utf8_lossy(b)))
            {
                return false;
            }
            drop(entries);
        }
        "delimited" => {
            if !decoded(bytes).is_ok_and(|(text, _)| clean(&text)) {
                return false;
            }
        }
        "pdf" | "image" => return true,
        _ => return false,
    }
    Workbook::read(path).is_ok_and(|w| {
        w.sha256 == digest(bytes)
            && !Artifacts::extract(&w).contains_wallet_material(&w)
            && w.sheets.iter().all(|s| {
                s.rows
                    .values()
                    .flat_map(|r| r.values())
                    .all(|c| clean(&c.text))
            })
    })
}
