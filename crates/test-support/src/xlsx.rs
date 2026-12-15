//! Ordinary workbooks shared by the importer and daemon tests.
use kassiber_xlsx::{render, Cell, Document, Operation, Sheet, Style};

pub fn workbook(sheets: &[(&str, &[&[&str]])]) -> Vec<u8> {
    let mut document = Document {
        created: "2025-01-01T00:00:00Z".into(),
        formats: vec![Style::default()],
        ..Document::default()
    };
    for &(name, rows) in sheets {
        let mut operations = Vec::new();
        for (row, cells) in rows.iter().enumerate() {
            for (col, &text) in cells.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
                let value = text
                    .parse()
                    .map(Cell::Number)
                    .unwrap_or_else(|_| Cell::String(text.into()));
                operations.push(Operation::Cell {
                    row: row as u32,
                    col: col as u16,
                    value,
                    style: 0,
                });
            }
        }
        document.sheets.push(Sheet {
            name: name.into(),
            operations,
        });
    }
    render(&document).unwrap()
}

/// Identical tables on two sheets let us detect approvals bound to the wrong sheet.
pub fn journal_workbook() -> Vec<u8> {
    let journal: &[&[&str]] = &[
        &["Buchungsjournal 2025"],
        &["Konto: Hauptwallet"],
        &["Datum", "Typ", "Betrag", "Notiz"],
        &["2025-01-02", "Kauf", "0.01", "Erster Kauf"],
        &["2025-01-15", "Kauf", "0.02", "Zweiter Kauf"],
        &["Zwischensumme", "", "0.03"],
        &["2025-02-01", "Verkauf", "0.005", "Teilverkauf"],
        &["Summe", "", "0.025"],
    ];
    workbook(&[
        (
            "Deckblatt",
            &[&["Kunde Mustermann GmbH"], &["Steuerjahr 2025"]],
        ),
        ("Buchungen", journal),
        ("Kopie", journal),
    ])
}
