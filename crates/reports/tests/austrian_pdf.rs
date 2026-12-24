//! The Austrian E 1kv report in the shared design: Python's report model,
//! refusals, the section column and a deterministic rendering.
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value;
use kassiber_reports::report_design;
use kassiber_store::{rusqlite::Connection, Book};

struct Fixed;
impl kassiber_setup::Sources for Fixed {
    fn now(&self, _: &Connection) -> Result<String, kassiber_envelope::AppError> {
        Ok("2026-01-02T03:04:05Z".into())
    }
    fn uuid(&self, _: &Connection) -> Result<String, kassiber_envelope::AppError> {
        panic!("PDF preparation requested an identity")
    }
}

fn error(e: kassiber_envelope::AppError) -> serde_json::Value {
    let value = dict([(
        "error",
        dict([
            ("code", s(e.code)),
            ("message", s(e.message)),
            ("hint", e.hint.map(s).unwrap_or(Value::Null)),
            ("details", e.details.unwrap_or(Value::Null)),
            ("retryable", Value::Bool(e.retryable)),
        ]),
    )]);
    serde_json::from_str(&kassiber_pyjson::dumps(&value, &Default::default()).unwrap()).unwrap()
}

/// The case whose layout is the point (long Unicode text). Only it and the
/// first ordinary case are rendered; every case's report model and figures
/// are checked without rendering. A long wallet name has its own test below.
const RENDERED: [&str; 1] = ["xlsx-unicode-long"];

#[test]
fn austrian_model_matches_python_and_renders_deterministically() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("data/austrian_pdf.json")).unwrap();
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    let conn = book.connection();
    let mut modelled = 0;
    let mut rendered = 0;
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        conn.execute_batch("SAVEPOINT oracle_fixture").unwrap();
        conn.execute_batch(include_str!("data/book.sql")).unwrap();
        conn.execute_batch(case["sql"].as_str().unwrap()).unwrap();
        let args = kassiber_pytext::loads(case["args_json"].as_str().unwrap()).unwrap();
        let expected = &case["expected"];
        let command = "reports.export-austrian-e1kv-pdf";
        let ok = &expected["ok"];
        if !ok.is_object() {
            match kassiber_reports::artifact_csv::prepare(conn, command, &args, &Fixed) {
                Ok(_) => panic!("{name}: Python failed with {expected}"),
                Err(e) => assert_eq!(error(e), *expected, "{name}"),
            }
            conn.execute_batch("ROLLBACK TO oracle_fixture; RELEASE oracle_fixture")
                .unwrap();
            continue;
        }
        let (workspace, profile) = kassiber_setup::references::scope(conn, &args).unwrap();
        let model =
            kassiber_reports::austrian_pdf::model(conn, &workspace, &profile, &args, &Fixed)
                .unwrap();
        let document = report_design::austrian(&model);
        let model: serde_json::Value =
            serde_json::from_str(&kassiber_pyjson::dumps(&model, &Default::default()).unwrap())
                .unwrap();
        assert_eq!(model, ok["model"], "{name}: report model");
        check_sections(&document, &ok["model"], name);
        modelled += 1;
        if rendered > 0 && !RENDERED.contains(&name) {
            conn.execute_batch("ROLLBACK TO oracle_fixture; RELEASE oracle_fixture")
                .unwrap();
            continue;
        }
        // A table wider than its page draws its last columns past the
        // edge: the Disposals table once showed Kennzahl 174 as "17".
        let shown = report_design::rendered_pdf(&document).unwrap();
        assert_eq!(
            shown.off_page,
            Vec::<String>::new(),
            "{name}: text past the page edge"
        );
        let prepared = kassiber_reports::artifact_csv::prepare(conn, command, &args, &Fixed)
            .unwrap_or_else(|e| panic!("{name}: {}", e.message));
        let [file] = prepared.files.as_slice() else {
            panic!("{name}: one PDF")
        };
        assert!(file.bytes.starts_with(b"%PDF-"), "{name}");
        // Prove byte-for-byte repeat rendering once.
        if rendered == 0 {
            let again =
                kassiber_reports::artifact_csv::prepare(conn, command, &args, &Fixed).unwrap();
            assert!(
                again.files[0].bytes == file.bytes,
                "{name}: PDF bytes repeat"
            );
        }
        let metadata = kassiber_pyjson::dumps(&prepared.metadata, &Default::default()).unwrap();
        let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
        assert_eq!(metadata["title"], ok["title"], "{name}");
        assert_eq!(
            metadata["transactions"].as_u64().unwrap() as usize,
            ok["model"]["transactions"].as_array().unwrap().len(),
            "{name}"
        );
        rendered += 1;
        conn.execute_batch("ROLLBACK TO oracle_fixture; RELEASE oracle_fixture")
            .unwrap();
    }
    assert!(modelled >= 30, "{modelled}");
    assert_eq!(rendered, RENDERED.len() + 1, "every layout case rendered");
}

/// Every detail row of every Austrian section appears once, in section
/// order, in Disposals or Income with its section number; the Kennzahl page
/// indexes all sections.
fn check_sections(document: &report_design::Document, model: &serde_json::Value, name: &str) {
    use report_design::{Block, Cell};
    let table = |id: &str| {
        document
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Table(t) if t.id == id => Some(t.clone()),
                _ => None,
            })
    };
    let report = &model["report"];
    let mut disposals = Vec::new();
    let mut income = Vec::new();
    for id in report["section_order"].as_array().unwrap() {
        let id = id.as_str().unwrap();
        for row in report["sections"][id]["detail_rows"].as_array().unwrap() {
            let entry = (id.to_owned(), row["date"].as_str().unwrap().to_owned());
            if row["entry_type"] == "income" {
                income.push(entry);
            } else {
                disposals.push(entry);
            }
        }
    }
    let rows = |id: &str| -> Vec<(String, String)> {
        table(id)
            .map(|t| {
                t.rows
                    .iter()
                    .map(|r| match (&r[0], &r[1]) {
                        (Cell::Text(s), Cell::Date(d)) => (s.clone(), d.clone()),
                        other => panic!("{other:?}"),
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(rows("disposals"), disposals, "{name}: disposals");
    assert_eq!(rows("income"), income, "{name}: income");
    let index = table("e1kv_sections").unwrap();
    assert_eq!(
        index.rows.len(),
        report["section_order"].as_array().unwrap().len(),
        "{name}"
    );
    check_values(document, report, name);
}

/// Euros of Python's integer cents, as a float (exact for a float's range);
/// a missing amount is zero.
fn euros(cents: &serde_json::Value) -> f64 {
    cents.as_i64().unwrap_or(0) as f64 / 100.0
}

fn number(cell: &report_design::Cell) -> f64 {
    cell.csv().parse().unwrap_or_else(|_| panic!("{cell:?}"))
}

/// The design shows Python's figures: every detail row's amounts, quantity
/// and Kennzahl in its column, the totals, the Kennzahl headline and form
/// fields, the disclosed Kennzahl mismatches and every assumption.
fn check_values(document: &report_design::Document, report: &serde_json::Value, name: &str) {
    use report_design::{Block, Cell};
    let blocks = || document.sections.iter().flat_map(|s| &s.blocks);
    let table = |id: &str| {
        blocks().find_map(|b| match b {
            Block::Table(t) if t.id == id => Some(t.clone()),
            _ => None,
        })
    };
    let mut detail = (Vec::new(), Vec::new());
    for id in report["section_order"].as_array().unwrap() {
        for row in report["sections"][id.as_str().unwrap()]["detail_rows"]
            .as_array()
            .unwrap()
        {
            if row["entry_type"] == "income" {
                detail.1.push(row);
            } else {
                detail.0.push(row);
            }
        }
    }
    let kennzahl = |row: &serde_json::Value| match &row["kennzahl"] {
        serde_json::Value::Null => String::new(),
        v => v.to_string(),
    };
    for (id, rows, amounts, code_column) in [
        (
            "disposals",
            &detail.0,
            &[
                (8, "cost_basis_eur_cents"),
                (9, "proceeds_eur_cents"),
                (10, "gain_loss_eur_cents"),
            ][..],
            11,
        ),
        ("income", &detail.1, &[(7, "income_eur_cents")][..], 8),
    ] {
        let Some(shown) = table(id) else {
            assert!(rows.is_empty(), "{name}: {id} missing");
            continue;
        };
        for (cells, row) in shown.rows.iter().zip(rows.iter()) {
            assert_eq!(
                number(&cells[4]),
                row["quantity"].as_f64().unwrap(),
                "{name}: {id} quantity"
            );
            // The msat column is written only for a whole-msat quantity.
            if !matches!(cells[5], Cell::Empty) {
                assert_eq!(
                    cells[5].csv(),
                    row["qty_msat"].to_string(),
                    "{name}: {id} msat"
                );
            }
            for (column, key) in amounts {
                assert_eq!(
                    number(&cells[*column]),
                    euros(&row[key]),
                    "{name}: {id} {key}"
                );
            }
            assert_eq!(
                cells[code_column].csv(),
                kennzahl(row),
                "{name}: {id} Kennzahl"
            );
        }
        let total = shown.total.as_ref().unwrap();
        for (column, key) in amounts {
            let sum: i64 = rows.iter().map(|row| row[key].as_i64().unwrap_or(0)).sum();
            assert_eq!(
                number(&total[*column]),
                sum as f64 / 100.0,
                "{name}: {id} {key} total"
            );
        }
    }
    let totals = &report["kennzahl_totals"];
    let kpis: Vec<_> = blocks()
        .filter_map(|b| match b {
            Block::Kpis(kpis) => Some(kpis),
            _ => None,
        })
        .flatten()
        .collect();
    for code in ["172", "174", "176"] {
        let kpi = kpis.iter().find(|k| k.key == format!("kz_{code}")).unwrap();
        assert_eq!(
            number(&kpi.value),
            euros(&totals[code]["amount_eur_cents"]),
            "{name}: KPI {code}"
        );
    }
    for row in &table("e1kv_kennzahlen").unwrap().rows {
        let code = row[0].csv();
        if !matches!(row[3], Cell::Empty) {
            assert_eq!(
                number(&row[3]),
                euros(&totals[&code]["amount_eur_cents"]),
                "{name}: form {code}"
            );
        }
    }
    let mismatches = report["data_quality"]["kennzahl_mismatches"]
        .as_array()
        .unwrap();
    let shown = table("kennzahl_mismatches").map_or(0, |t| t.rows.len());
    assert_eq!(shown, mismatches.len(), "{name}: Kennzahl mismatches");
    let assumptions: Vec<String> = table("assumptions")
        .unwrap()
        .rows
        .iter()
        .map(|row| row[0].csv())
        .collect();
    let expected: Vec<String> = report["assumptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["code"].as_str().unwrap().to_owned())
        // Advice to the reader and to the book's owner, not assumptions.
        .filter(|code| {
            !matches!(
                code.as_str(),
                "AT-REVIEW-GATE" | "AT-E1KV-KENNZAHL-REPROCESS"
            )
        })
        .collect();
    assert_eq!(assumptions, expected, "{name}: assumptions");
    // A section Kassiber does not calculate has no figure, never a zero.
    for row in &table("e1kv_sections").unwrap().rows {
        let data = &report["sections"][row[0].csv()];
        let unknown = data["status"] == "not_modelled" && data["totals"]["row_count"] == 0;
        assert_eq!(matches!(row[4], Cell::Empty), unknown, "{name}: {row:?}");
        assert_eq!(matches!(row[5], Cell::Empty), unknown, "{name}: {row:?}");
        // Sales state gains less losses, not the two form amounts added up.
        if row[0].csv() == "1.1" {
            let rows = data["detail_rows"].as_array().unwrap();
            let expected: i64 = rows
                .iter()
                .map(|r| r["gain_loss_eur_cents"].as_i64().unwrap())
                .sum();
            assert_eq!(
                number(&row[5]),
                expected as f64 / 100.0,
                "{name}: section 1.1"
            );
        }
    }
    // The year is still running exactly while the report's clock is in it.
    let year = report["tax_year"].as_i64().unwrap();
    let made: i64 = document.generated_at[..4].parse().unwrap();
    let scope = document.sections.iter().find(|s| s.id == "scope").unwrap();
    let notice = report_design::Lang::De.tf("at.open_year", &[("year", &year.to_string())]);
    assert_eq!(
        scope
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Note { text, .. } if *text == notice)),
        made <= year,
        "{name}: open year"
    );
    // The spreadsheet and the CSV say the same as the PDF, and carry the one
    // general note.
    let files = report_design::csv(document).unwrap();
    let file = |wanted: &str| {
        let (_, bytes) = files.iter().find(|(n, _)| n == wanted).unwrap();
        String::from_utf8_lossy(bytes).into_owned()
    };
    let xlsx = serde_json::to_string(&report_design::xlsx_document(document)).unwrap();
    for text in [&file("summary.csv"), &file("manifest.json"), &xlsx] {
        assert_eq!(text.contains(&notice), made <= year, "{name}: open year");
    }
    let general = report_design::Lang::De.t("doc.disclaimer");
    for text in [&file("summary.csv"), &xlsx] {
        assert_eq!(text.matches(general).count(), 1, "{name}: one disclaimer");
    }
}

/// The session's book named its wallet `AustrianE1kv`: one word the
/// Disposals table cannot wrap. Its headers then no longer fit the page
/// side by side, and the last column, the Kennzahl, was drawn past the
/// right edge, so a reader saw Kennzahl 174 as "17". Every figure of such a
/// table stays on the page, the Kennzahl whole.
#[test]
fn a_long_wallet_name_keeps_every_disposal_column_on_the_page() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("data/austrian_pdf.json")).unwrap();
    let case = cases.iter().find(|c| c["name"] == "at-base").unwrap();
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/book.sql")).unwrap();
    conn.execute_batch(case["sql"].as_str().unwrap()).unwrap();
    let args = kassiber_pytext::loads(case["args_json"].as_str().unwrap()).unwrap();
    let (workspace, profile) = kassiber_setup::references::scope(conn, &args).unwrap();
    let model =
        kassiber_reports::austrian_pdf::model(conn, &workspace, &profile, &args, &Fixed).unwrap();
    let text = kassiber_pyjson::dumps(&model, &Default::default()).unwrap();
    assert!(text.contains("\"Cold\""), "the fixture's wallet");
    let model = kassiber_pytext::loads(&text.replace("\"Cold\"", "\"AustrianE1kv\"")).unwrap();
    let document = report_design::austrian(&model);
    let disposals = document
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .find_map(|b| match b {
            report_design::Block::Table(t) if t.id == "disposals" => Some(t),
            _ => None,
        })
        .unwrap();
    let kennzahl = disposals
        .columns
        .iter()
        .position(|c| c.key == "kennzahl")
        .unwrap();
    assert!(
        disposals
            .rows
            .iter()
            .any(|r| r[kennzahl] == report_design::Cell::Text("174".into())),
        "the fixture disposes under Kennzahl 174"
    );
    let rendered = report_design::rendered_pdf(&document).unwrap();
    assert_eq!(rendered.off_page, Vec::<String>::new());
}

/// Even a range spanning multiple filing years must stay inside the selected portfolio.
#[test]
fn portfolio_periods_never_append_book_wide_filing_totals() {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/book.sql")).unwrap();
    conn.execute_batch("UPDATE profiles SET tax_country='at' WHERE id='p';")
        .unwrap();
    for period in [
        r#""start":"2019-01-01T00:00:00Z","end":"2023-06-30T00:00:00Z""#,
        r#""year":2024"#,
    ] {
        let args = kassiber_pytext::loads(&format!(
            r#"{{"workspace":"ws","profile":"p","wallets":["cold"],{period}}}"#
        ))
        .unwrap();
        let model = report_design::summary_model(conn, &args, &Fixed).unwrap();
        assert!(kassiber_envelope::get(&model, "kennzahlen").is_none());
        let doc = report_design::summary(&model);
        assert!(doc
            .sections
            .iter()
            .all(|section| section.id != "country_at"));
    }
}
