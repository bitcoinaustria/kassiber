//! Where the ledger table is in a file, when the caller says so, and what
//! the workbook reader's layout heuristics say about it.
//!
//! Without a selection the importer reads one sheet and takes its first
//! non-empty row for the column labels. A caller that has looked at the file
//! can name the sheet, the row holding the labels and the table's last row,
//! and say what to do with rows that are not entries (subtotals, totals,
//! headings, balances). Row numbers are the file's own, 1-based, as
//! `workbook::view` shows them; a delimited file is one sheet whose rows are
//! its records.
use super::*;
use crate::file_import::workbook::structure::RowClass;
use crate::file_import::workbook::Workbook;
use kassiber_envelope::{get, py_str};

/// Rows named per class in a report.
const ROWS_SHOWN: usize = 10;
/// Tables named in a report.
const TABLES_SHOWN: usize = 12;

/// A workbook sheet as the caller names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SheetRef {
    /// 1-based, in workbook order, counting every sheet.
    Index(usize),
    Name(String),
}

/// What happens to rows of the table that the layout heuristics take for
/// something other than an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonEntryRows {
    /// Leave them out of the import.
    Skip,
    /// They are entries: read them like every other row.
    Import,
}
impl NonEntryRows {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Import => "import",
        }
    }
}

/// The caller's selection. The default reads the file as the importer always
/// has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub sheet: Option<SheetRef>,
    /// The row holding the column labels; rows above it are ignored.
    pub columns_row: Option<usize>,
    /// The table's last row; rows below it are ignored.
    pub last_row: Option<usize>,
    pub non_entry_rows: Option<NonEntryRows>,
}

fn refused(message: impl Into<String>, hint: &str) -> AppError {
    AppError::new("validation", message).with_hint(hint)
}

/// A 1-based row argument: a JSON integer, or digits in a string.
fn row(args: &Py, name: &str) -> Result<Option<usize>, AppError> {
    let refusal = || {
        refused(
            format!("{name} must be a row number from 1"),
            "Pass the row's number as the sheet shows it (the first row is 1).",
        )
    };
    let number = match get(args, name) {
        None | Some(Py::Null) => return Ok(None),
        Some(Py::Int(number)) => usize::try_from(number.clone()).ok(),
        Some(text @ Py::Str(_)) => {
            let text = py_str(text);
            let text = kassiber_pytext::strip(&text);
            text.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| text.parse().ok())
                .flatten()
        }
        Some(_) => None,
    };
    number
        .filter(|row| (1..=1_048_576).contains(row))
        .map(Some)
        .ok_or_else(refusal)
}

impl Table {
    /// The request fields a selection is read from.
    pub const FIELDS: [&'static str; 4] = ["sheet", "columns_row", "last_row", "non_entry_rows"];

    /// `sheet`, `columns_row`, `last_row` and `non_entry_rows` of a request.
    pub fn from_python(args: &Py) -> Result<Self, AppError> {
        let sheet_refusal = || {
            refused(
                "sheet must be a sheet name or a sheet number from 1",
                "Pass the sheet's name, or its position in the workbook (the first sheet is 1).",
            )
        };
        let sheet = match get(args, "sheet") {
            None | Some(Py::Null) => None,
            Some(Py::Int(number)) => Some(SheetRef::Index(
                usize::try_from(number.clone())
                    .ok()
                    .filter(|index| *index >= 1)
                    .ok_or_else(sheet_refusal)?,
            )),
            Some(name @ Py::Str(_)) => {
                let name = py_str(name);
                if kassiber_pytext::strip(&name).is_empty() {
                    return Err(sheet_refusal());
                }
                Some(SheetRef::Name(name))
            }
            Some(_) => return Err(sheet_refusal()),
        };
        let columns_row = row(args, "columns_row")?;
        let last_row = row(args, "last_row")?;
        if let (Some(columns), Some(last)) = (columns_row, last_row) {
            if last <= columns {
                return Err(refused(
                    "last_row must be below columns_row",
                    "last_row is the table's last row of entries; columns_row is the row of column labels above them.",
                ));
            }
        }
        let non_entry_rows = match get(args, "non_entry_rows") {
            None | Some(Py::Null) => None,
            Some(Py::Str(text)) if text.is("skip") => Some(NonEntryRows::Skip),
            Some(Py::Str(text)) if text.is("import") => Some(NonEntryRows::Import),
            Some(_) => {
                return Err(refused(
                    "non_entry_rows must be \"skip\" or \"import\"",
                    "\"skip\" leaves subtotal, total, heading and balance rows out; \"import\" reads them as entries.",
                ))
            }
        };
        Ok(Self {
            sheet,
            columns_row,
            last_row,
            non_entry_rows,
        })
    }

    /// Nothing is selected: the file is read as the importer always has.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The selection as a plan, a digest and an import run record carry it.
    pub fn to_json(&self) -> Json {
        json!({
            "sheet": match &self.sheet {
                None => Json::Null,
                Some(SheetRef::Index(index)) => json!(index),
                Some(SheetRef::Name(name)) => json!(name),
            },
            "columns_row": self.columns_row,
            "last_row": self.last_row,
            "non_entry_rows": self.non_entry_rows.map(NonEntryRows::as_str),
        })
    }
}

/// What an import run records about how its file was read
/// (`import_batches.column_map_json`): the column map as the caller gave it,
/// and a selection, if there was one, beside it under `source_table`.
pub(in crate::file_import) fn stored_plan(
    mapping: Option<&ColumnMap>,
    table: &Table,
) -> Option<String> {
    if table.is_default() {
        return mapping.map(|map| config::stored_json(&map.raw));
    }
    let mut plan = match mapping.map(|map| &map.raw) {
        Some(Json::Object(fields)) => Json::Object(fields.clone()),
        _ => json!({}),
    };
    plan[STORED_KEY] = table.to_json();
    Some(config::stored_json(&plan))
}

/// The key a run's stored column map carries its selection under. Not a
/// ledger field: `validate_map` refuses it in a `column_map`.
pub const STORED_KEY: &str = "source_table";

/// A row class that is not an entry: everything but data and blank rows.
fn not_an_entry(class: RowClass) -> bool {
    !matches!(class, RowClass::Data | RowClass::Blank)
}

/// The class the layout gives a row, when that class is not an entry.
pub(super) fn non_entry(workbook: &Workbook, sheet: usize, row: usize) -> Option<RowClass> {
    let class = workbook.sheet(sheet)?.structure.class(row);
    not_an_entry(class).then_some(class)
}

/// The rows of the table that are not entries, by class in the order the
/// classes first appear, with the first rows of each: `None` when there are
/// none. `decision` is the caller's; `null` means the rows wait for one.
pub(super) fn non_entry_report(
    rows: &[(usize, RowClass)],
    decision: Option<NonEntryRows>,
) -> Option<Json> {
    if rows.is_empty() {
        return None;
    }
    let mut classes: Vec<(RowClass, Vec<usize>)> = vec![];
    for (row, class) in rows {
        match classes.iter_mut().find(|(known, _)| known == class) {
            Some((_, found)) => found.push(*row),
            None => classes.push((*class, vec![*row])),
        }
    }
    // A list, not a map: a class name is not a key the secret floor is
    // known to let through.
    let classes: Vec<Json> = classes
        .iter()
        .map(|(class, found)| {
            let mut entry = json!({
                "class": class.as_str(),
                "count": found.len(),
                "rows": found.iter().take(ROWS_SHOWN).collect::<Vec<_>>(),
            });
            if found.len() > ROWS_SHOWN {
                entry["rows_truncated"] = json!(true);
            }
            entry
        })
        .collect();
    Some(json!({
        "count": rows.len(),
        "decision": decision.map(NonEntryRows::as_str),
        "classes": classes,
    }))
}

/// The tables the layout heuristics found, sheet by sheet: where each is,
/// its row of column labels, and whether those labels read as a ledger's
/// (a date column and an amount column).
pub(super) fn tables_guess(workbook: &Workbook) -> Vec<Json> {
    let mut out = vec![];
    for sheet in &workbook.sheets {
        for table in &sheet.structure.tables {
            let labels: Vec<String> = table
                .columns
                .iter()
                .filter_map(|column| column.label.clone())
                .collect();
            let (plan, _) = infer_columns(&labels);
            let mut entry = json!({
                "sheet": sheet.index,
                "range": table.range.a1(),
                "columns_row": table.columns_row,
                "data_rows": table.data_rows,
                "ledger_columns": table.columns_row.is_some() && usable(&plan),
            });
            // A delimited file's one sheet has no name of its own.
            if workbook.kind == "spreadsheet" {
                entry["sheet_name"] = json!(sheet.name);
            }
            out.push(entry);
        }
    }
    out
}

/// The first place the layout suggests reading instead: a table whose labels
/// read as a ledger's, on the sheet that was read before any other, or else
/// the first row of labels on that sheet. `None` when that is where the
/// importer already read.
pub(super) fn table_guess(
    tables: &[Json],
    sheet: usize,
    columns_row: Option<usize>,
) -> Option<Json> {
    let labelled = |table: &&Json| !table["columns_row"].is_null();
    let ledger = |table: &&Json| table["ledger_columns"] == true;
    let here = |table: &&Json| table["sheet"] == json!(sheet);
    let (found, basis) = tables
        .iter()
        .find(|table| here(table) && ledger(table))
        .or_else(|| tables.iter().find(ledger))
        .map(|table| (table, "ledger_columns"))
        .or_else(|| {
            tables
                .iter()
                .find(|table| here(table) && labelled(table))
                .map(|table| (table, "first_label_row"))
        })?;
    if here(&found) && found["columns_row"] == json!(columns_row) {
        return None;
    }
    Some(json!({
        "sheet": found["sheet"],
        "columns_row": found["columns_row"],
        "basis": basis,
    }))
}

/// `tables_guess` as a result carries it: at most [`TABLES_SHOWN`] tables.
pub(super) fn tables_shown(tables: Vec<Json>) -> (Vec<Json>, bool) {
    let truncated = tables.len() > TABLES_SHOWN;
    (tables.into_iter().take(TABLES_SHOWN).collect(), truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(raw: &str) -> Py {
        kassiber_pytext::loads(raw).unwrap()
    }

    #[test]
    fn a_selection_is_read_from_a_request_and_refuses_what_it_cannot_mean() {
        assert!(Table::from_python(&args(r#"{"wallet": "w"}"#))
            .unwrap()
            .is_default());
        let table = Table::from_python(&args(
            r#"{"sheet": 2, "columns_row": "3", "last_row": 9, "non_entry_rows": "skip"}"#,
        ))
        .unwrap();
        assert_eq!(
            table,
            Table {
                sheet: Some(SheetRef::Index(2)),
                columns_row: Some(3),
                last_row: Some(9),
                non_entry_rows: Some(NonEntryRows::Skip),
            }
        );
        assert_eq!(
            table.to_json(),
            json!({"sheet": 2, "columns_row": 3, "last_row": 9, "non_entry_rows": "skip"})
        );
        let named = Table::from_python(&args(r#"{"sheet": "Buchungen"}"#)).unwrap();
        assert_eq!(named.sheet, Some(SheetRef::Name("Buchungen".into())));
        assert_eq!(named.to_json()["sheet"], "Buchungen");
        for (raw, message) in [
            (r#"{"sheet": 0}"#, "sheet must be"),
            (r#"{"sheet": " "}"#, "sheet must be"),
            (r#"{"sheet": true}"#, "sheet must be"),
            (r#"{"columns_row": 0}"#, "columns_row must be"),
            (r#"{"columns_row": 1.5}"#, "columns_row must be"),
            (r#"{"columns_row": "three"}"#, "columns_row must be"),
            (r#"{"last_row": -4}"#, "last_row must be"),
            (
                r#"{"columns_row": 5, "last_row": 5}"#,
                "last_row must be below",
            ),
            (r#"{"non_entry_rows": true}"#, "non_entry_rows must be"),
            (r#"{"non_entry_rows": "drop"}"#, "non_entry_rows must be"),
        ] {
            let error = Table::from_python(&args(raw)).unwrap_err();
            assert_eq!(error.code, "validation", "{raw}");
            assert!(error.message.starts_with(message), "{raw}: {error:?}");
        }
    }

    #[test]
    fn a_run_stores_its_selection_beside_the_column_map() {
        let map = ColumnMap::from_json(&json!({"date": "Datum", "amount": "Betrag"}));
        // No selection: the stored text is the column map's, as before.
        assert_eq!(stored_plan(None, &Table::default()), None);
        assert_eq!(
            stored_plan(Some(&map), &Table::default()).unwrap(),
            r#"{"amount": "Betrag", "date": "Datum"}"#
        );
        let table = Table {
            sheet: Some(SheetRef::Index(2)),
            columns_row: Some(3),
            ..Default::default()
        };
        assert_eq!(
            stored_plan(Some(&map), &table).unwrap(),
            r#"{"amount": "Betrag", "date": "Datum", "source_table": {"columns_row": 3, "last_row": null, "non_entry_rows": null, "sheet": 2}}"#
        );
        assert_eq!(
            stored_plan(None, &table).unwrap(),
            r#"{"source_table": {"columns_row": 3, "last_row": null, "non_entry_rows": null, "sheet": 2}}"#
        );
        // The stored key is not a ledger field a column map may carry.
        assert!(!strings("plan_fields").contains(&STORED_KEY));
    }

    #[test]
    fn non_entry_rows_are_reported_by_class_with_their_first_rows() {
        assert_eq!(non_entry_report(&[], None), None);
        let mut rows = vec![(6, RowClass::Subtotal), (8, RowClass::Total)];
        rows.extend((20..35).map(|row| (row, RowClass::Subtotal)));
        let report = non_entry_report(&rows, Some(NonEntryRows::Skip)).unwrap();
        assert_eq!(report["count"], 17);
        assert_eq!(report["decision"], "skip");
        assert_eq!(report["classes"][0]["class"], "subtotal");
        assert_eq!(report["classes"][0]["count"], 16);
        assert_eq!(
            report["classes"][0]["rows"],
            json!([6, 20, 21, 22, 23, 24, 25, 26, 27, 28])
        );
        assert_eq!(report["classes"][0]["rows_truncated"], true);
        assert_eq!(
            report["classes"][1],
            json!({"class": "total", "count": 1, "rows": [8]})
        );
        assert_eq!(
            non_entry_report(&rows[..1], None).unwrap()["decision"],
            Json::Null
        );
    }

    #[test]
    fn the_suggestion_prefers_ledger_labels_and_is_silent_where_the_importer_read() {
        let table = |sheet: usize, row: Option<usize>, ledger: bool| json!({"sheet": sheet, "columns_row": row, "ledger_columns": ledger});
        let tables = [
            table(1, Some(4), false),
            table(2, Some(3), true),
            table(3, Some(1), true),
        ];
        // The sheet that was read has no ledger table: the first that has.
        assert_eq!(
            table_guess(&tables, 1, Some(1)).unwrap(),
            json!({"sheet": 2, "columns_row": 3, "basis": "ledger_columns"})
        );
        // The sheet that was read comes first when it has one.
        assert_eq!(table_guess(&tables, 3, Some(2)).unwrap()["sheet"], json!(3));
        // Already read there: nothing to suggest.
        assert_eq!(table_guess(&tables, 2, Some(3)), None);
        // No ledger labels anywhere: the first row of labels on that sheet.
        assert_eq!(
            table_guess(&tables[..1], 1, Some(1)).unwrap(),
            json!({"sheet": 1, "columns_row": 4, "basis": "first_label_row"})
        );
        assert_eq!(table_guess(&[table(1, None, false)], 1, Some(1)), None);
    }
}
