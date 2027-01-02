//! The shared report design's summary prototype: the data handed to the
//! renderers equals Python's summary model, and the PDF, XLSX and CSV bundle
//! are deterministic and machine-clean.
use kassiber_pyjson::Value;
use kassiber_reports::report_design;
use kassiber_store::{rusqlite::Connection, Book};

struct Fixed;
impl kassiber_setup::Sources for Fixed {
    fn now(&self, _: &Connection) -> Result<String, kassiber_envelope::AppError> {
        Ok("2026-01-02T03:04:05Z".into())
    }
    fn uuid(&self, _: &Connection) -> Result<String, kassiber_envelope::AppError> {
        panic!("rendering minted an identity")
    }
}

fn encode(v: &Value) -> String {
    kassiber_pyjson::dumps(v, &Default::default()).unwrap()
}
fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    kassiber_envelope::get(v, key).unwrap_or(&Value::Null)
}

fn check_csv(files: &[(String, Vec<u8>)], name: &str) {
    let manifest: serde_json::Value =
        serde_json::from_slice(&files.last().unwrap().1).expect("manifest.json");
    assert_eq!(files.last().unwrap().0, "manifest.json");
    assert_eq!(manifest["schema"], "kassiber.report/1");
    assert_eq!(
        manifest["kassiber_version"],
        kassiber_store::version::current()
    );
    let commit = env!("KASSIBER_SHORT_COMMIT");
    assert_eq!(
        manifest.get("kassiber_commit"),
        (commit != "unknown")
            .then(|| serde_json::json!(commit))
            .as_ref()
    );
    let listed = manifest["files"].as_array().unwrap();
    assert_eq!(listed.len(), files.len() - 1, "{name}");
    for ((file, bytes), entry) in files.iter().zip(listed) {
        assert_eq!(entry["name"], file.as_str());
        let digest = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes));
        assert_eq!(entry["sha256"], digest.as_str(), "{name}: {file}");
        let text = String::from_utf8(bytes.clone()).expect("UTF-8");
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().unwrap().split(',').collect();
        for column in &header {
            assert!(
                column
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{name}: {file}: header {column}"
            );
        }
        assert_eq!(
            entry["rows"].as_u64().unwrap() as usize,
            lines.clone().count()
        );
        for line in lines {
            for field in line.split(',') {
                // Plain decimals: no exponent, no grouping, ASCII minus.
                if field
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit() || c == '-')
                {
                    assert!(!field.contains(['e', 'E', ',']), "{name}: {file}: {field}");
                }
            }
        }
        for (i, column) in header.iter().enumerate() {
            if column.ends_with("_msat") {
                for line in text.lines().skip(1) {
                    let field = line.split(',').nth(i).unwrap_or("");
                    assert!(
                        field.is_empty() || field.parse::<i64>().is_ok(),
                        "{name}: {file}: {field}"
                    );
                }
            }
        }
    }
}

/// The cases' golden. `KASSIBER_GOLDEN_WRITE=1` (refused under CI) rewrites
/// each successful case's expected model from the current output, in the
/// file's own compact form; review the diff, then publish the test data.
const SUMMARY_GOLDEN: &str = "tests/data/summary_model.json";

/// The widest summaries: the most wallets and the longest history. Only
/// these and the first ordinary case are rendered.
const RENDERED: [&str; 2] = ["many-wallets", "rich-thirty-months"];

#[test]
fn summary_model_matches_python_and_renders_deterministically() {
    let write = std::env::var_os("KASSIBER_GOLDEN_WRITE").is_some_and(|v| v == "1");
    assert!(
        !write || std::env::var_os("CI").is_none(),
        "KASSIBER_GOLDEN_WRITE is refused in CI"
    );
    let cases = kassiber_pytext::loads(include_str!("data/summary_model.json")).unwrap();
    let Value::List(mut cases) = cases else {
        panic!()
    };
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    let conn = book.connection();
    let mut modelled = 0;
    let mut rendered = 0;
    for case in &mut cases {
        let name = kassiber_envelope::py_str(get(case, "name"));
        conn.execute_batch("SAVEPOINT oracle_fixture").unwrap();
        conn.execute_batch(include_str!("data/book.sql")).unwrap();
        conn.execute_batch(&kassiber_envelope::py_str(get(case, "sql")))
            .unwrap();
        let args =
            kassiber_pytext::loads(&kassiber_envelope::py_str(get(case, "args_json"))).unwrap();
        if write {
            if let Ok(model) = report_design::summary_model(conn, &args, &Fixed) {
                let expected = kassiber_envelope::dict([("ok", get(&model, "summary").clone())]);
                kassiber_envelope::set(case, "expected", expected);
            }
        }
        let expected = get(case, "expected");
        match report_design::summary_model(conn, &args, &Fixed) {
            Ok(model) => {
                let ok = get(expected, "ok");
                assert!(
                    !matches!(ok, Value::Null),
                    "{name}: Python failed with {}",
                    encode(expected)
                );
                assert_eq!(
                    encode(get(&model, "summary")),
                    encode(ok),
                    "{name}: summary model"
                );
                let document = report_design::summary(&model);
                let csv = report_design::csv(&document).unwrap();
                check_csv(&csv, &name);
                modelled += 1;
                // Only the first ordinary case and the widest ones render
                // the PDF, XLSX and ZIP; the model above is every case's.
                if rendered > 0 && !RENDERED.contains(&name.as_str()) {
                    conn.execute_batch("ROLLBACK TO oracle_fixture; RELEASE oracle_fixture")
                        .unwrap();
                    continue;
                }
                let (pdf, pages) = report_design::pdf(&document).unwrap();
                assert!(pages >= 1 && pdf.starts_with(b"%PDF-"), "{name}");
                let xlsx = report_design::xlsx(&document).unwrap();
                // The single-file bundle holds the same members, in order.
                let zip = report_design::csv_zip(&document).unwrap();
                assert!(zip.starts_with(b"PK\x03\x04"), "{name}: ZIP");
                if rendered == 0 {
                    assert_eq!(
                        report_design::pdf(&document).unwrap().0,
                        pdf,
                        "{name}: PDF bytes"
                    );
                    assert_eq!(
                        report_design::xlsx(&document).unwrap(),
                        xlsx,
                        "{name}: XLSX bytes"
                    );
                    assert_eq!(
                        report_design::csv(&document).unwrap(),
                        csv,
                        "{name}: CSV bytes"
                    );
                    assert_eq!(
                        report_design::csv_zip(&document).unwrap(),
                        zip,
                        "{name}: ZIP bytes"
                    );
                }
                let mut at = 0;
                for (member, _) in &csv {
                    let found = zip[at..]
                        .windows(member.len())
                        .position(|w| w == member.as_bytes())
                        .unwrap_or_else(|| panic!("{name}: {member} missing from the ZIP"));
                    at += found + member.len();
                }
                rendered += 1;
            }
            Err(e) => {
                let error = get(expected, "error");
                assert!(
                    !matches!(error, Value::Null),
                    "{name}: Rust failed with {e:?}"
                );
                assert_eq!(
                    e.code,
                    kassiber_envelope::py_str(get(error, "code")),
                    "{name}"
                );
                assert_eq!(
                    e.message,
                    kassiber_envelope::py_str(get(error, "message")),
                    "{name}"
                );
            }
        }
        conn.execute_batch("ROLLBACK TO oracle_fixture; RELEASE oracle_fixture")
            .unwrap();
    }
    assert!(modelled >= 15, "{modelled}");
    assert_eq!(rendered, RENDERED.len() + 1, "every layout case rendered");
    if write {
        let compact = kassiber_pyjson::Options {
            ensure_ascii: false,
            separators: Some((",".into(), ":".into())),
            ..Default::default()
        };
        let lines: Vec<String> = cases
            .iter()
            .map(|case| kassiber_pyjson::dumps(case, &compact).unwrap())
            .collect();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SUMMARY_GOLDEN);
        std::fs::write(path, format!("[\n{}\n]\n", lines.join(",\n"))).unwrap();
    }
}

#[test]
fn display_rounding_and_csv_text_come_from_one_exact_value() {
    use report_design::{Cell, Lang};
    let value = |raw: &str| raw.parse::<kassiber_pydecimal::Decimal>().unwrap();
    let (en, de) = (Lang::En, Lang::De);
    assert_eq!(
        Cell::Fiat(value("-1234.565")).display(en),
        "\u{2212}1,234.56"
    );
    assert_eq!(
        Cell::Fiat(value("-1234.565")).display(de),
        "\u{2212}1.234,56"
    );
    assert_eq!(Cell::Fiat(value("-1234.565")).csv(), "-1234.565");
    assert_eq!(Cell::Fiat(value("-0.001")).display(en), "0.00");
    assert_eq!(Cell::Btc(value("1.6473E-7")).display(de), "0,00000016");
    assert_eq!(Cell::Btc(value("1.6473E-7")).csv(), "0.00000016473");
    // CSV BTC text: eight places, more only for sub-satoshi digits.
    for (raw, csv) in [
        ("0.05", "0.05000000"),
        ("0.05000000000", "0.05000000"),
        ("12", "12.00000000"),
        ("-0.00000001", "-0.00000001"),
        ("0.000000015", "0.000000015"),
        ("0.00000000001", "0.00000000001"),
        ("0", "0.00000000"),
        ("0E-11", "0.00000000"),
    ] {
        assert_eq!(Cell::Btc(value(raw)).csv(), csv, "{raw}");
        assert_eq!(report_design::btc_text(&value(raw)), csv, "{raw}");
    }
    assert_eq!(Cell::Percent(value("59.25")).display(en), "59.2%");
    assert_eq!(Cell::Date("2025-03-15".into()).display(de), "15.03.2025");
    assert_eq!(Cell::Date("2025-03".into()).display(de), "März 2025");
    assert_eq!(Cell::Date("2025-03-15".into()).csv(), "2025-03-15");
    assert_eq!(Cell::Count(-1234).display(de), "\u{2212}1.234");
    assert_eq!(
        report_design::msat_of(&value("0.00000016473")),
        Cell::Msat(16473.into())
    );
    assert_eq!(
        report_design::msat_of(&value("0.000000000001")),
        Cell::Empty
    );
    assert_eq!(
        report_design::from_float(&Value::Float(1.6473e-07)),
        value("0.00000016473")
    );
}

#[test]
fn formula_cells_name_their_own_row_and_cache_the_value() {
    use kassiber_xlsx::{Cell as XCell, Operation};
    use report_design::{Block, Cell, Column, Document, Kind, Lang, Section, Table};
    let value = |raw: &str| raw.parse::<kassiber_pydecimal::Decimal>().unwrap();
    let row = |a: &str, b: &str, check: &str| {
        vec![
            Cell::Btc(value(a)),
            Cell::Btc(value(b)),
            Cell::Formula {
                expression: "=ROUND({opening}-{closing},8)".into(),
                cached: Box::new(Cell::Btc(value(check))),
            },
        ]
    };
    let document = Document {
        kind: "test",
        title: "Test".into(),
        kicker: String::new(),
        book: String::new(),
        period: String::new(),
        period_start: String::new(),
        period_end: String::new(),
        generated_at: "2026-01-02T03:04:05Z".into(),
        input_version: None,
        fiat: "EUR".into(),
        country: String::new(),
        lang: Lang::En,
        watermark: None,
        privacy_mode: false,
        sections: vec![Section {
            id: "checks",
            title: "Checks".into(),
            lead: String::new(),
            page_break: false,
            landscape: false,
            blocks: vec![Block::Table(Table {
                id: "checks",
                title: String::new(),
                columns: vec![
                    Column::new("opening", "Opening", Kind::Btc, 1.0),
                    Column::new("closing", "Closing", Kind::Btc, 1.0),
                    Column::new("check", "Check", Kind::Btc, 1.0),
                ],
                rows: vec![row("1", "0.5", "0.5"), row("2", "2", "0")],
                total: None,
                note: String::new(),
            })],
        }],
    };
    let workbook = report_design::xlsx_document(&document);
    let formulas: Vec<(u32, String, String)> = workbook.sheets[1]
        .operations
        .iter()
        .filter_map(|op| match op {
            Operation::Cell {
                row,
                value: XCell::Formula { expression, result },
                ..
            } => Some((*row, expression.clone(), result.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        formulas,
        [
            (1, "=ROUND(A2-B2,8)".into(), "0.5".into()),
            (2, "=ROUND(A3-B3,8)".into(), "0.0".into())
        ]
    );
    // Every table sheet keeps its header row in view.
    assert!(workbook.sheets[1]
        .operations
        .iter()
        .any(|op| matches!(op, Operation::Freeze { row: 1, col: 0 })));
    // PDF and CSV show the cached value.
    assert_eq!(document_display(&document), "0.50000000");
}

fn document_display(document: &report_design::Document) -> String {
    match &document.sections[0].blocks[0] {
        report_design::Block::Table(t) => t.rows[0][2].display(report_design::Lang::En),
        _ => unreachable!(),
    }
}

#[test]
fn summary_pdf_renders_the_method_for_every_registered_country() {
    use kassiber_envelope::{dict, s};
    for country in kassiber_tax_countries::codes() {
        let model = dict([
            ("profile", dict([("tax_country", s(country))])),
            (
                "summary",
                dict([
                    ("fiat_currency", s("EUR")),
                    ("generated_at", s("2025-02-01T00:00:00Z")),
                    (
                        "timeframe",
                        dict([("start", s("2025-01-01")), ("end", s("2025-01-31"))]),
                    ),
                ]),
            ),
        ]);
        let doc = report_design::summary(&model);
        let (pdf, pages) = report_design::pdf(&doc).unwrap();
        assert!(pages > 0 && pdf.starts_with(b"%PDF-"), "{country}");
    }
}

#[test]
fn one_month_keeps_the_balance_in_the_table_without_empty_charts() {
    use report_design::Block;
    let model = kassiber_pytext::loads(
        r#"{
        "profile":{"tax_country":"generic"},
        "summary":{
            "fiat_currency":"EUR",
            "timeframe":{"start":"2025-01-01","end":"2025-01-31"},
            "balance_history":[{"period":"2025-01","quantity":0.5,"market_value":123.0}],
            "flow_periods":[{"period":"2025-01","inflow_volume":0,"outflow_volume":0}]
        }
    }"#,
    )
    .unwrap();
    let doc = report_design::summary(&model);
    let activity = doc.sections.iter().find(|s| s.id == "activity").unwrap();
    let [Block::Table(table)] = activity.blocks.as_slice() else {
        panic!("one month with no flows should only show a table");
    };
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].last().unwrap().display(doc.lang), "123.00");
}

#[test]
fn private_summary_explains_repeated_custody_labels_and_keeps_each_basis() {
    use report_design::{Block, Cell, Document};
    let holdings = |doc: &Document| {
        let section = doc.sections.iter().find(|s| s.id == "holdings").unwrap();
        let Block::Table(table) = &section.blocks[0] else {
            panic!()
        };
        (section.lead.clone(), table.rows.clone())
    };
    for country in ["generic", "at", "es", "jp"] {
        for scope in ["global", "wallet", "global_then_wallet"] {
            let model = kassiber_pytext::loads(
                &serde_json::json!({
                    "profile":{"tax_country":country,"cost_basis_pool_scope":scope},
                    "summary":{"fiat_currency":"EUR","wallet_holdings":[
                        {"wallet":"First","quantity":0.5,"cost_basis":10.0},
                        {"wallet":"Second","quantity":1.0,"cost_basis":20.0}
                    ]}
                })
                .to_string(),
            )
            .unwrap();
            let mut doc = report_design::summary(&model);
            let (lead, rows) = holdings(&doc);
            assert_eq!(
                lead,
                doc.lang.t(if scope == "global" {
                    "holdings.lead"
                } else {
                    "holdings.lead_wallet"
                })
            );
            doc.apply_privacy_mode();
            let (private, redacted) = holdings(&doc);
            assert_eq!(
                private,
                format!("{} {lead}", doc.lang.t("holdings.custody"))
            );
            assert_eq!(redacted.len(), 2);
            for (row, original) in redacted.iter().zip(rows) {
                assert_eq!(
                    row[0],
                    Cell::Text(doc.lang.t("privacy.self_custody").into())
                );
                // Privacy also removes scope and transaction count.
                assert_eq!(row[1..], original[2..7]);
            }
        }
    }
}

#[test]
fn hiding_an_account_name_never_infers_custody_from_it() {
    use report_design::{Block, Cell};
    let model = kassiber_pytext::loads(
        r#"{
        "profile":{"tax_country":"generic"},
        "balances":[{"account":"Secret account","asset":"BTC","quantity":0.5}],
        "portfolio":[{"wallet":"Hosted","account":"Secret account","asset":"BTC","quantity":0.5}]
    }"#,
    )
    .unwrap();
    let mut doc = report_design::full(&model);
    doc.apply_privacy_mode_for(&[("Hosted".to_owned(), "platform")].into());
    let holdings = doc.sections.iter().find(|s| s.id == "holdings").unwrap();
    let [Block::Table(accounts), Block::Table(wallets)] = holdings.blocks.as_slice() else {
        panic!("expected both holdings tables");
    };
    assert_eq!(accounts.rows[0][0], Cell::Text("Hidden".into()));
    assert_eq!(
        accounts.total.as_ref().unwrap()[0],
        Cell::Text("Total".into())
    );
    assert_eq!(
        wallets.rows[0][0],
        Cell::Text(doc.lang.t("privacy.platform").into())
    );
    assert_eq!(wallets.title, doc.lang.t("wealth.custody.title"));
    assert!(wallets.columns.iter().all(|c| c.key != "account"));
    assert!(!format!("{holdings:?}").contains("Secret account"));
}

#[test]
fn summary_labels_an_open_year_and_keeps_real_activity_at_utc_boundaries() {
    use report_design::Block;
    for (fees, months) in [("0", 1), ("0.00000001", 2)] {
        let model = kassiber_pytext::loads(
            &r#"{
            "profile":{"tax_country":"at"},
            "summary":{
                "fiat_currency":"EUR","generated_at":"2026-12-15T12:00:00Z",
                "timeframe":{"start":"2025-12-31T23:00:00Z","end":"2026-12-31T22:59:59Z",
                    "first_day":"2026-01-01","last_day":"2026-12-31"},
                "flow_periods":[{"period":"2025-12","fees_btc":FEE},{"period":"2026-01"}]
            }
        }"#
            .replace("FEE", fees),
        )
        .unwrap();
        let doc = report_design::summary(&model);
        assert!(doc.sections[0].blocks.iter().any(
            |b| matches!(b, Block::Note { text, accent: true } if text.contains("Vorläufig"))
        ));
        let activity = doc.sections.iter().find(|s| s.id == "activity").unwrap();
        assert!(activity
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Table(t) if t.rows.len() == months)));
    }
}

#[test]
fn private_exit_table_names_the_visible_custody_column() {
    use report_design::Block;
    let model = kassiber_pytext::loads(r#"{"report":{"jurisdictionCode":"at","walletHoldings":[{"wallet":"Hosted","asset":"BTC"}]}}"#).unwrap();
    let mut doc = report_design::exit_tax(&model);
    doc.apply_privacy_mode_for(&[("Hosted".to_owned(), "platform")].into());
    let table = doc
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .find_map(|block| match block {
            Block::Table(table) if table.id == "wallet_holdings" => Some(table),
            _ => None,
        })
        .unwrap();
    assert_eq!(table.title, doc.lang.t("wealth.custody.title"));
    assert_eq!(table.columns[0].label, doc.lang.t("privacy.col.custody"));
    assert_eq!(
        table.rows[0][0].display(doc.lang),
        doc.lang.t("privacy.platform")
    );
}

#[test]
fn incomplete_departure_estimates_have_a_visible_watermark() {
    for (missing, expected) in [("[]", None), (r#"["BTC"]"#, Some("ENTWURF"))] {
        let model = kassiber_pytext::loads(
            &r#"{"report":{"jurisdictionCode":"at","status":{"missingFmvAssets":MISSING}}}"#
                .replace("MISSING", missing),
        )
        .unwrap();
        assert_eq!(
            report_design::exit_tax(&model).watermark.as_deref(),
            expected
        );
    }
}
