//! An assistant's tabular analysis is a user document. It never completes,
//! attests to or replaces a book report. No guest paths, formulas or markup.
use super::{report_design as design, AppError, Result};
use std::path::Path;

fn invalid() -> AppError {
    AppError::new("validation", "Invalid analysis table")
}
fn failed() -> AppError {
    AppError::new(
        "analysis_save",
        "Could not save the analysis. Check the reports folder before retrying.",
    )
}

pub fn save(
    root: &Path,
    format: &str,
    rows: &[Vec<String>],
    stamp: &str,
    still_current: impl FnOnce() -> Result<bool>,
) -> Result<String> {
    let bytes = render(format, rows, stamp)?;
    if !still_current()? {
        return Err(AppError::new(
            "stale_context",
            "Book inputs changed while rendering the analysis.",
        ));
    }
    let dir = kassiber_store::layout::receipt_directory(root).map_err(|_| failed())?;
    let target = super::export_request::managed_name(
        &dir,
        "kassiber-analysis",
        &format!(".{format}"),
        stamp,
    );
    kassiber_store::new_export::write_new(&target, &bytes).map_err(|_| failed())?;
    Ok(target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(failed)?
        .to_owned())
}

pub fn render(format: &str, rows: &[Vec<String>], stamp: &str) -> Result<Vec<u8>> {
    let (header, data) = rows.split_first().ok_or_else(invalid)?;
    let mut budget = kassiber_envelope::analysis_table::Budget::new(format == "pdf");
    if data.is_empty()
        || !(1..=32).contains(&header.len())
        || header.iter().any(|s| s.trim().is_empty())
        || rows.iter().any(|r| r.len() != header.len())
        || rows
            .iter()
            .flatten()
            .any(|s| s.len() > 512 || s.chars().any(char::is_control))
        || !rows.iter().all(|row| budget.accept(row))
    {
        return Err(invalid());
    }
    match format {
        "csv" => {
            let headings: Vec<_> = header.iter().map(|s| csv_text(s)).collect();
            Ok(design::csv_table(
                &headings.iter().map(String::as_str).collect::<Vec<_>>(),
                data.iter().map(|r| r.iter().map(|c| csv_text(c)).collect()),
            ))
        }
        "xlsx" => workbook(rows, stamp),
        "pdf" if header.len() <= 8 => pdf(header, data, stamp),
        _ => Err(invalid()),
    }
}

// CSV quoting alone doesn't stop a spreadsheet from evaluating a formula.
fn csv_text(value: &str) -> String {
    let first = value.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if first.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
        && !first.strip_prefix('-').is_some_and(|s| {
            !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && s.matches('.').count() <= 1
        })
    {
        format!("'{value}")
    } else {
        value.to_owned()
    }
}

fn workbook(rows: &[Vec<String>], stamp: &str) -> Result<Vec<u8>> {
    use kassiber_xlsx::{Cell, Document, Operation, Sheet};
    let mut ops = vec![Operation::Freeze { row: 1, col: 0 }];
    for i in 0..rows[0].len() {
        let width = rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
        ops.push(Operation::Column {
            first: i as u16,
            last: i as u16,
            width: (width + 3).clamp(12, 48) as f64,
        });
    }
    for (row, values) in rows.iter().enumerate() {
        for (col, text) in values.iter().enumerate() {
            ops.push(Operation::Cell {
                row: row as u32,
                col: col as u16,
                value: Cell::String(text.clone()),
                style: if row == 0 { 1 } else { 2 },
            });
        }
    }
    design::render_workbook(&Document {
        title: "Assistant analysis".into(),
        subject: String::new(),
        author: "Kassiber Assistant".into(),
        comments: String::new(),
        created: stamp.into(),
        formats: super::artifact_xlsx::styles(),
        sheets: vec![Sheet {
            name: "Analysis".into(),
            operations: ops,
        }],
        names: vec![],
    })
}

fn pdf(header: &[String], data: &[Vec<String>], stamp: &str) -> Result<Vec<u8>> {
    use design::{Block, Cell, Column, Document, Kind, Lang, Section, Table};
    let columns = ["a", "b", "c", "d", "e", "f", "g", "h"]
        .into_iter()
        .zip(header)
        .map(|(key, label)| Column::new(key, label, Kind::Text, 1.0))
        .collect();
    let table = Table {
        id: "analysis",
        title: String::new(),
        columns,
        rows: data
            .iter()
            .map(|r| r.iter().cloned().map(Cell::Text).collect())
            .collect(),
        total: None,
        note: String::new(),
    };
    let doc = Document {
        kind: "analysis",
        title: "Assistant analysis".into(),
        kicker: "Kassiber".into(),
        book: String::new(),
        period: String::new(),
        period_start: String::new(),
        period_end: String::new(),
        generated_at: stamp.into(),
        input_version: None,
        fiat: String::new(),
        country: String::new(),
        lang: Lang::En,
        watermark: None,
        privacy_mode: false,
        sections: vec![Section {
            id: "analysis",
            title: "Results".into(),
            lead:
                "Generated by the assistant. Check the assumptions before relying on these figures."
                    .into(),
            page_break: false,
            landscape: header.len() > 4,
            blocks: vec![Block::Table(table)],
        }],
    };
    let rendered = design::rendered_pdf(&doc)?;
    if !rendered.off_page.is_empty() {
        return Err(invalid());
    }
    Ok(rendered.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    const STAMP: &str = "2026-01-02T03:04:05Z";
    #[test]
    fn compact_tables_above_a_thousand_rows_render_in_every_format() {
        let mut rows = vec![vec!["Index".to_owned(), "Total".to_owned()]];
        rows.extend((1..=1201).map(|i| vec![i.to_string(), "12.3456".to_owned()]));
        let csv = String::from_utf8(render("csv", &rows, STAMP).unwrap()).unwrap();
        assert_eq!(csv.lines().last(), Some("1201,12.3456"));
        assert!(render("xlsx", &rows, STAMP).unwrap().starts_with(b"PK"));
        assert!(render("pdf", &rows, STAMP).unwrap().starts_with(b"%PDF"));
    }
    #[test]
    fn inert_cells_and_managed_documents() {
        let rows = vec![
            vec!["=danger".into(), "Value".into()],
            vec!["  +cmd".into(), "-0.00000000001".into()],
        ];
        assert_eq!(
            render("csv", &rows, STAMP).unwrap(),
            b"'=danger,Value\n'  +cmd,-0.00000000001\n"
        );
        assert!(render("xlsx", &rows, STAMP).unwrap().starts_with(b"PK"));
        assert!(render("pdf", &rows, STAMP).unwrap().starts_with(b"%PDF"));
        assert!(render("../csv", &rows, STAMP).is_err());
        assert!(render("csv", &[rows[0].clone(), vec!["short".into()]], STAMP).is_err());
    }
}
