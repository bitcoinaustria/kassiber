use super::artifacts::{LinkClass, Via};
use super::structure::RowClass;
use super::*;
use crate::file_import::document::files::Temp;

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
/// BOLT11's "please make a donation of any amount" example.
pub(super) const BOLT11: &str = "lnbc1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdpl2pkx2ctnv5sxxmmwwd5kgetjypeh2ursdae8g6twvus8g6rfwvs8qun0dfjkxaq9qrsgq357wnc5r2ueh7ck6q93dj32dlqnls087fxdwk8qakdyafkq3yap9us6v52vjjsrvywa6rt52cm9r9zqt8r2t7mlcwspyetp5h2tztugp9lfyql";
pub(super) const PAYMENT_HASH: &str =
    "0001020304050607080900010203040506070809000102030405060708090102";
/// The first block: a hash with 43 leading zero bits.
const BLOCK: &str = "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f";

/// A transaction id made up for the test: the hash of a label.
pub(super) fn txid(label: &str) -> String {
    digest(label.as_bytes())
}
pub(super) fn segwit(byte: u8) -> String {
    use bitcoin::hashes::Hash;
    let script = bitcoin::ScriptBuf::new_p2wpkh(&bitcoin::WPubkeyHash::from_byte_array([byte; 20]));
    bitcoin::Address::from_script(&script, bitcoin::Network::Bitcoin)
        .unwrap()
        .to_string()
}
fn legacy(byte: u8) -> String {
    use bitcoin::hashes::Hash;
    let script = bitcoin::ScriptBuf::new_p2pkh(&bitcoin::PubkeyHash::from_byte_array([byte; 20]));
    bitcoin::Address::from_script(&script, bitcoin::Network::Bitcoin)
        .unwrap()
        .to_string()
}
/// `address` with its last character changed: the checksum no longer holds.
fn mistyped(address: &str) -> String {
    let (body, last) = address.split_at(address.len() - 1);
    format!("{body}{}", if last == "q" { "p" } else { "q" })
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
pub(super) fn text(at: &str, value: &str) -> String {
    format!(
        r#"<c r="{at}" t="inlineStr"><is><t>{}</t></is></c>"#,
        esc(value)
    )
}
fn shared(at: &str, index: usize) -> String {
    format!(r#"<c r="{at}" t="s"><v>{index}</v></c>"#)
}
fn number(at: &str, value: &str, style: usize) -> String {
    format!(r#"<c r="{at}" s="{style}"><v>{value}</v></c>"#)
}
fn formula(at: &str, formula: &str, cached: &str) -> String {
    format!(
        r#"<c r="{at}" t="str"><f>{}</f><v>{}</v></c>"#,
        esc(formula),
        esc(cached)
    )
}
pub(super) fn sheet(rows: &[(usize, Vec<String>)], tail: &str) -> String {
    let rows: String = rows
        .iter()
        .map(|(row, cells)| format!(r#"<row r="{row}">{}</row>"#, cells.concat()))
        .collect();
    format!(
        r#"<worksheet xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheetData>{rows}</sheetData>{tail}</worksheet>"#
    )
}
pub(super) fn relationships(entries: &[(&str, &str, &str, bool)]) -> String {
    let entries: String = entries
        .iter()
        .map(|(id, kind, target, external)| {
            format!(
                r#"<Relationship Id="{id}" Type="{REL_NS}/{kind}" Target="{}"{}/>"#,
                esc(target),
                if *external {
                    r#" TargetMode="External""#
                } else {
                    ""
                }
            )
        })
        .collect();
    format!(r#"<Relationships xmlns="{PACKAGE_RELS}">{entries}</Relationships>"#)
}

/// A workbook of `sheets` (name, state, worksheet XML) and `extra` members.
pub(super) fn xlsx(sheets: &[(&str, &str, String)], extra: &[(&str, String)]) -> Vec<u8> {
    build_xlsx(sheets, extra, true)
}

fn build_xlsx(
    sheets: &[(&str, &str, String)],
    extra: &[(&str, String)],
    external: bool,
) -> Vec<u8> {
    let mut members = vec![];
    let mut overrides = String::new();
    let mut list = String::new();
    let mut targets = vec![];
    for (at, (name, state, content)) in sheets.iter().enumerate() {
        let n = at + 1;
        overrides.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        let state = if state.is_empty() {
            String::new()
        } else {
            format!(r#" state="{state}""#)
        };
        list.push_str(&format!(
            r#"<sheet name="{}" sheetId="{n}"{state} r:id="rId{n}"/>"#,
            esc(name)
        ));
        targets.push((format!("rId{n}"), format!("worksheets/sheet{n}.xml")));
        members.push((format!("xl/worksheets/sheet{n}.xml"), content.clone()));
    }
    let targets: Vec<(&str, &str, &str, bool)> = targets
        .iter()
        .map(|(id, target)| (id.as_str(), "worksheet", target.as_str(), false))
        .collect();
    members.push((
        "[Content_Types].xml".to_owned(),
        format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{overrides}</Types>"#),
    ));
    let links = if external {
        r#"<externalReferences><externalReference r:id="rId90"/></externalReferences>"#
    } else {
        ""
    };
    members.push((
        "xl/workbook.xml".to_owned(),
        format!(r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets>{list}</sheets>{links}</workbook>"#),
    ));
    members.push((
        "xl/_rels/workbook.xml.rels".to_owned(),
        relationships(&targets),
    ));
    members.push((
        "xl/sharedStrings.xml".to_owned(),
        format!(r#"<sst xmlns="{MAIN_NS}"><si><t>Aktiva</t></si><si><r><t>Bet</t></r><r><t>rag</t></r></si></sst>"#),
    ));
    // Style 1 is a date, style 2 a euro amount.
    members.push((
        "xl/styles.xml".to_owned(),
        format!(r##"<styleSheet xmlns="{MAIN_NS}"><numFmts count="1"><numFmt numFmtId="164" formatCode="#,##0.00 &quot;€&quot;"/></numFmts><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/></cellXfs></styleSheet>"##),
    ));
    for (name, content) in extra {
        members.push(((*name).to_owned(), content.clone()));
    }
    kassiber_xlsx::archive(
        &members
            .into_iter()
            .map(|(name, content)| (name, content.into_bytes()))
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

struct Evidence {
    sale: String,
    payout: String,
    noted: String,
    cold: String,
    old: String,
    typo: String,
}
fn evidence() -> Evidence {
    let cold = segwit(7);
    Evidence {
        sale: txid("sale"),
        payout: txid("payout"),
        noted: txid("noted"),
        typo: mistyped(&cold),
        cold,
        old: legacy(9),
    }
}

/// A statement sheet with a title, two tables, links and a comment; a hidden
/// balance sheet; and a very hidden sheet of links.
fn evidence_workbook() -> Vec<u8> {
    let e = evidence();
    let statement = sheet(
        &[
            (1, vec![text("A1", "Einnahmen-Ausgaben-Rechnung 2023")]),
            (
                2,
                vec![
                    text("A2", "Datum"),
                    text("B2", "Text"),
                    text("C2", "Betrag"),
                    text("D2", "Tx"),
                    text("E2", "Beleg"),
                ],
            ),
            (
                3,
                vec![
                    number("A3", "44927", 1),
                    text("B3", "Verkauf Hardware"),
                    text("C3", "1.234,56 €"),
                    text("D3", "link"),
                    formula(
                        "E3",
                        r#"HYPERLINK("https://files.example.org/rechnungen/R-2023-001.pdf?sig=TOPSECRET","Rechnung 1")"#,
                        "Rechnung 1",
                    ),
                ],
            ),
            (
                4,
                vec![
                    text("A4", "15.02.2023"),
                    text("B4", "Mining Auszahlung"),
                    text("C4", "0,015 BTC"),
                    text("D4", &e.payout),
                    formula(
                        "E4",
                        r#"HYPERLINK("https://mempool.space/tx/"&D4,"tx")"#,
                        "tx",
                    ),
                ],
            ),
            (
                5,
                vec![text("A5", "Zwischensumme"), number("C5", "1234.5", 2)],
            ),
            (
                6,
                vec![
                    text("A6", "03.03.2023"),
                    text("B6", "Miete"),
                    text("C6", "-800,00"),
                ],
            ),
            (
                7,
                vec![
                    text("A7", "Summe"),
                    r#"<c r="C7"><f>SUM(C5:C6)</f><v>434.5</v></c>"#.to_owned(),
                ],
            ),
            (9, vec![text("A9", "Wallet Adressen")]),
            (
                10,
                vec![text("A10", "Adresse"), text("B10", "Private Notiz")],
            ),
            (11, vec![text("A11", &e.cold), text("B11", "Cold storage")]),
            (12, vec![text("A12", &e.typo), text("B12", "Tippfehler")]),
            (13, vec![text("A13", &e.old), text("B13", "Alt")]),
            (14, vec![text("A14", BOLT11), text("B14", "LN Rechnung")]),
        ],
        r#"<mergeCells count="1"><mergeCell ref="A1:E1"/></mergeCells><hyperlinks><hyperlink ref="D3" r:id="rId1"/><hyperlink ref="B13" location="Bilanz!A1" display="zur Bilanz"/></hyperlinks><drawing r:id="rId3"/>"#,
    );
    let balance = sheet(
        &[
            (1, vec![shared("A1", 0), shared("B1", 1)]),
            (
                2,
                vec![text("A2", "Anfangsbestand"), number("B2", "100", 0)],
            ),
            (3, vec![text("A3", "Bitcoin"), text("B3", "0,5")]),
            (4, vec![text("A4", "Endbestand"), number("B4", "150", 0)]),
        ],
        "",
    );
    let links = sheet(
        &[
            (
                1,
                vec![text(
                    "A1",
                    &format!("https://blockstream.info/block/{BLOCK}"),
                )],
            ),
            (
                2,
                vec![text(
                    "A2",
                    &format!("see https://mempool.space/address/{} for details", e.cold),
                )],
            ),
            (
                3,
                vec![text("A3", "https://example.com/page?token=SECRETVALUE")],
            ),
            (
                4,
                vec![text("A4", "https://mempool.space/block-height/800000")],
            ),
            (5, vec![number("A5", "0.30000000000000004", 0)]),
            (
                6,
                vec![text(
                    "A6",
                    &format!("https://mempool.space/de/tx/{}#flow=&vout=1", e.sale),
                )],
            ),
        ],
        "",
    );
    xlsx(
        &[
            ("EAR 2023", "", statement),
            ("Bilanz", "hidden", balance),
            ("Links", "veryHidden", links),
        ],
        &[
            (
                "xl/worksheets/_rels/sheet1.xml.rels",
                relationships(&[
                    (
                        "rId1",
                        "hyperlink",
                        &format!("https://mempool.space/tx/{}?utm=secretquery", e.sale),
                        true,
                    ),
                    ("rId2", "comments", "../comments1.xml", false),
                    ("rId3", "drawing", "../drawings/drawing1.xml", false),
                ]),
            ),
            (
                "xl/comments1.xml",
                format!(
                    r#"<comments xmlns="{MAIN_NS}"><authors><author>Steuerberater</author></authors><commentList><comment ref="B4" authorId="0"><text><r><t>siehe tx </t></r><r><t>{} laut Bank</t></r></text></comment></commentList></comments>"#,
                    e.noted
                ),
            ),
            (
                "xl/worksheets/_rels/sheet3.xml.rels",
                format!(
                    r#"<Relationships xmlns="{PACKAGE_RELS}"><Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2017/10/relationships/threadedComment" Target="../threadedComments/threadedComment1.xml"/><Relationship Id="rId2" Type="{REL_NS}/comments" Target="../comments2.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/threadedComments/threadedComment1.xml",
                r#"<ThreadedComments xmlns="http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"><threadedComment ref="A5" id="{1}"><text>Rundungsfehler</text></threadedComment></ThreadedComments>"#.to_owned(),
            ),
            (
                "xl/comments2.xml",
                format!(
                    r#"<comments xmlns="{MAIN_NS}"><authors><author>tc={{1}}</author></authors><commentList><comment ref="A5" authorId="0"><text><t>[Threaded comment] Your version of Excel allows you to read this threaded comment.</t></text></comment></commentList></comments>"#
                ),
            ),
            ("xl/vbaProject.bin", "never run".to_owned()),
        ],
    )
}

/// The file's bytes in a private temporary directory, removed on drop.
pub(super) fn written(name: &str, bytes: &[u8]) -> (Temp, String) {
    let temp = Temp::new("workbook-test").unwrap();
    let path = temp.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    let path = path.to_string_lossy().into_owned();
    (temp, path)
}
fn read(name: &str, bytes: &[u8]) -> Workbook {
    let (_temp, path) = written(name, bytes);
    Workbook::read(&path).unwrap()
}

pub(super) fn chat_state(path: &str, kind: &str, full_access: bool) -> kassiber_pyjson::Value {
    kassiber_custody::codec::from_json(&json!({
        "provider_full_access": full_access,
        "chat_files": [{"id": "file-1", "source_file": path, "kind": kind,
            "filename": "Buchhaltung Mustermann.xlsx", "new": true}]
    }))
    .unwrap()
}

#[test]
fn every_sheet_is_listed_with_its_state_cells_and_what_was_not_read() {
    let book = read("evidence.xlsx", &evidence_workbook());
    assert_eq!(
        (book.kind, book.extension.as_str()),
        ("spreadsheet", ".xlsx")
    );
    assert_eq!(book.sha256, digest(&evidence_workbook()));
    assert_eq!(book.size_bytes, evidence_workbook().len() as u64);
    let listed: Vec<_> = book
        .sheets
        .iter()
        .map(|s| (s.index, s.name.as_str(), s.state.as_str(), s.kind.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            (1, "EAR 2023", "visible", "worksheet"),
            (2, "Bilanz", "hidden", "worksheet"),
            (3, "Links", "veryHidden", "worksheet"),
        ]
    );
    let statement = &book.sheets[0];
    assert_eq!(statement.used_range().unwrap().a1(), "A1:E14");
    assert_eq!(statement.merged, [Range::parse("A1:E1").unwrap()]);
    // A date-styled number keeps its stored text and gains an ISO reading.
    let date = statement.cell(3, 1).unwrap();
    assert_eq!(
        (date.kind, date.text.as_str(), date.iso.as_deref()),
        (CellKind::Date, "44927", Some("2023-01-01T00:00:00"))
    );
    // Text is verbatim: decimal commas, grouping dots and units as written.
    assert_eq!(statement.cell(3, 3).unwrap().text, "1.234,56 €");
    assert_eq!(statement.cell(4, 3).unwrap().text, "0,015 BTC");
    assert_eq!(statement.cell(6, 3).unwrap().text, "-800,00");
    // A number is the stored text, and its unit lives in the number format.
    let subtotal = statement.cell(5, 3).unwrap();
    assert_eq!(
        (
            subtotal.kind,
            subtotal.text.as_str(),
            subtotal.number_format.as_deref()
        ),
        (CellKind::Number, "1234.5", Some("#,##0.00 \"€\""))
    );
    assert_eq!(
        book.sheets[2].cell(5, 1).unwrap().text,
        "0.30000000000000004"
    );
    // A formula is text beside its cached value.
    let total = statement.cell(7, 3).unwrap();
    assert_eq!(
        (total.text.as_str(), total.formula.as_deref()),
        ("434.5", Some("SUM(C5:C6)"))
    );
    assert_eq!(statement.formula_count(), 3);
    // Shared strings, plain and rich.
    assert_eq!(book.sheets[1].cell(1, 1).unwrap().text, "Aktiva");
    assert_eq!(book.sheets[1].cell(1, 2).unwrap().text, "Betrag");
    let missing = |items: &[NotRead]| items.iter().map(|n| n.what).collect::<Vec<_>>();
    assert_eq!(missing(&statement.not_read), ["drawings"]);
    assert_eq!(
        missing(&book.not_read),
        [
            "formatting",
            "formulas",
            "macros",
            "external_workbook_links"
        ]
    );
}

#[test]
fn links_come_from_the_sheet_list_and_from_hyperlink_formulas() {
    let e = evidence();
    let book = read("evidence.xlsx", &evidence_workbook());
    let links = &book.sheets[0].hyperlinks;
    let seen: Vec<_> = links
        .iter()
        .map(|l| (l.range.a1(), l.display.as_str(), l.formula))
        .collect();
    assert_eq!(
        seen,
        [
            ("D3".to_owned(), "link", false),
            ("E3".to_owned(), "Rechnung 1", true),
            ("E4".to_owned(), "tx", true),
            ("B13".to_owned(), "Alt", false),
        ]
    );
    assert_eq!(
        links[0].target.as_deref(),
        Some(format!("https://mempool.space/tx/{}?utm=secretquery", e.sale).as_str())
    );
    // A target joined from a literal and a cell of the same sheet.
    assert_eq!(
        links[2].target.as_deref(),
        Some(format!("https://mempool.space/tx/{}", e.payout).as_str())
    );
    assert_eq!(
        (links[3].target.as_deref(), links[3].location.as_deref()),
        (None, Some("Bilanz!A1"))
    );
    let resolve = |formula: &str| {
        hyperlink_formula(formula, &mut Budget::default(), (0, 0), |_, _| Ok("")).unwrap()
    };
    assert_eq!(resolve(r#""HYPERLINK(A1)""#), None);
    let mut budget = Budget {
        remaining: 2 * 64 + 10, // two source records but only one expanded value
        cells: 0,
    };
    assert!(
        hyperlink_formula("HYPERLINK(A1&A1)", &mut budget, (0, 0), |_, _| Ok("12345")).is_err()
    );
    assert_eq!(
        resolve(r#"IF(A1="","",hyperlink("a""b";"x"))"#),
        Some((Some("a\"b".into()), Some("x".into())))
    );
    // Anything that would need evaluating leaves the target unresolved.
    assert_eq!(
        resolve(r#"HYPERLINK(CONCAT("https://a/",B2),"x")"#),
        Some((None, Some("x".into())))
    );
    assert_eq!(resolve(r#"HYPERLINK("unclosed""#), None);
}

#[test]
fn comments_are_read_and_a_threaded_comment_replaces_its_legacy_stand_in() {
    let e = evidence();
    let book = read("evidence.xlsx", &evidence_workbook());
    assert_eq!(
        book.sheets[0].comments,
        [Comment {
            row: 4,
            column: 2,
            by: Some("Steuerberater".into()),
            text: format!("siehe tx {} laut Bank", e.noted),
            threaded: false,
        }]
    );
    assert_eq!(
        book.sheets[2].comments,
        [Comment {
            row: 5,
            column: 1,
            by: None,
            text: "Rundungsfehler".into(),
            threaded: true,
        }]
    );
    assert_eq!(
        book.sheets[2]
            .not_read
            .iter()
            .map(|n| n.what)
            .collect::<Vec<_>>(),
        ["threaded_comment_writers"]
    );
}

#[test]
fn tables_titles_and_row_classes_are_guessed_from_layout_and_keywords() {
    let book = read("evidence.xlsx", &evidence_workbook());
    let structure = &book.sheets[0].structure;
    let tables: Vec<_> = structure
        .tables
        .iter()
        .map(|t| (t.range.a1(), t.columns_row, t.title.as_deref(), t.data_rows))
        .collect();
    assert_eq!(
        tables,
        [
            (
                "A2:E7".to_owned(),
                Some(2),
                Some("Einnahmen-Ausgaben-Rechnung 2023"),
                3
            ),
            ("A10:B14".to_owned(), Some(10), Some("Wallet Adressen"), 4),
        ]
    );
    let labels: Vec<_> = structure.tables[0]
        .columns
        .iter()
        .map(|c| c.label.as_deref().unwrap())
        .collect();
    assert_eq!(labels, ["Datum", "Text", "Betrag", "Tx", "Beleg"]);
    // How the amounts are written, named and left alone.
    assert_eq!(
        structure.tables[0].columns[2].observed,
        [
            "decimal_comma",
            "number",
            "thousands_dot",
            "unit_btc",
            "unit_eur"
        ]
    );
    assert_eq!(
        structure.tables[0].columns[0].observed,
        ["date", "date_dmy_dots", "text"]
    );
    let classes: Vec<_> = (1..=14).map(|row| structure.class(row)).collect();
    use RowClass::*;
    assert_eq!(
        classes,
        [
            SectionHeading,
            Header,
            Data,
            Data,
            Subtotal,
            Data,
            Total,
            Blank,
            SectionHeading,
            Header,
            Data,
            Data,
            Data,
            Data,
        ]
    );
    assert_eq!(structure.label(4, 3), Some("Betrag"));
    assert_eq!(structure.label(2, 3), None);
    assert_eq!(structure.label(12, 1), Some("Adresse"));
    let balance = &book.sheets[1].structure;
    assert_eq!(
        (1..=4).map(|row| balance.class(row)).collect::<Vec<_>>(),
        [Header, OpeningBalance, Data, ClosingBalance]
    );
    let hints = |sheet: usize| {
        book.sheets[sheet]
            .structure
            .hints
            .iter()
            .map(|h| (h.hint, h.basis))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        hints(0),
        [
            ("einnahmen_ausgaben_rechnung", "sheet_name"),
            ("ledger_export", "columns"),
            ("address_list", "columns"),
        ]
    );
    assert_eq!(hints(1), [("bilanz", "sheet_name")]);
    assert_eq!(hints(2), [("unknown", "none")]);
}

#[test]
fn a_dated_entry_or_a_wordy_row_is_not_a_total() {
    let rows = sheet(
        &[
            (
                1,
                vec![
                    text("A1", "Datum"),
                    text("B1", "Text"),
                    text("C1", "Betrag"),
                ],
            ),
            (
                2,
                vec![
                    text("A2", "01.02.2023"),
                    text("B2", "Summe Lieferung"),
                    text("C2", "5,00"),
                ],
            ),
            (
                3,
                vec![
                    text("A3", "Total"),
                    text("B3", "Tankstelle"),
                    text("C3", "Wien"),
                ],
            ),
            (4, vec![text("A4", "Einnahmen")]),
            (5, vec![text("A5", "Gesamt BTC"), text("C5", "0,5")]),
            (6, vec![text("A6", "Übertrag"), text("C6", "0,5")]),
            (
                7,
                vec![
                    text("A7", "Datum"),
                    text("B7", "Text"),
                    text("C7", "Betrag"),
                ],
            ),
        ],
        "",
    );
    let book = read("totals.xlsx", &xlsx(&[("Tabelle1", "", rows)], &[]));
    use RowClass::*;
    assert_eq!(
        (1..=7)
            .map(|row| book.sheets[0].structure.class(row))
            .collect::<Vec<_>>(),
        [
            Header,
            Data,
            Data,
            SectionHeading,
            Total,
            ClosingBalance,
            Header
        ]
    );
}

#[test]
fn a_table_continues_past_a_blank_row_and_a_second_columns_row_starts_another() {
    let rows = sheet(
        &[
            (1, vec![text("A1", "Datum"), text("B1", "Betrag")]),
            (2, vec![text("A2", "01.02.2023"), text("B2", "1,00")]),
            (4, vec![text("A4", "02.02.2023"), text("B4", "2,00")]),
            (5, vec![text("A5", "03.02.2023"), text("B5", "3,00")]),
            (7, vec![text("A7", "Rechnungsnummer"), text("B7", "Kunde")]),
            (8, vec![text("A8", "R-1"), text("B8", "Muster GmbH")]),
            (10, vec![number("D10", "1", 0), number("E10", "2", 0)]),
            (11, vec![number("D11", "3", 0), number("E11", "4", 0)]),
        ],
        "",
    );
    let book = read("tables.xlsx", &xlsx(&[("Tabelle1", "", rows)], &[]));
    let structure = &book.sheets[0].structure;
    let tables: Vec<_> = structure
        .tables
        .iter()
        .map(|t| (t.range.a1(), t.columns_row, t.data_rows, t.basis))
        .collect();
    assert_eq!(
        tables,
        [
            ("A1:B5".to_owned(), Some(1), 3, "label_row_above_values"),
            ("A7:B8".to_owned(), Some(7), 1, "label_row_above_values"),
            ("D10:E11".to_owned(), None, 2, "rows_without_a_label_row"),
        ]
    );
    assert_eq!(structure.label(5, 2), Some("Betrag"));
    assert_eq!(structure.label(11, 4), None);
    assert!(structure
        .hints
        .iter()
        .any(|h| (h.hint, h.basis) == ("invoice_list", "columns")));
}

#[test]
fn artifacts_carry_every_source_and_are_listed_once() {
    let e = evidence();
    let book = read("evidence.xlsx", &evidence_workbook());
    let found = Artifacts::extract(&book);
    let at = |s: &artifacts::Source| {
        (
            s.sheet_index,
            s.range.a1(),
            s.via,
            s.link.clone().unwrap_or_default(),
            s.host.clone().unwrap_or_default(),
        )
    };
    let txids: Vec<_> = found
        .txids
        .iter()
        .map(|t| {
            (
                t.txid.as_str(),
                t.sources.iter().map(at).collect::<Vec<_>>(),
            )
        })
        .collect();
    let mempool = || "mempool.space".to_owned();
    assert_eq!(
        txids,
        [
            (
                e.sale.as_str(),
                vec![
                    (
                        1,
                        "D3".to_owned(),
                        Via::LinkTarget,
                        "L1".to_owned(),
                        mempool()
                    ),
                    (
                        3,
                        "A6".to_owned(),
                        Via::CellText,
                        "L8".to_owned(),
                        mempool()
                    ),
                ]
            ),
            (
                e.noted.as_str(),
                vec![(
                    1,
                    "B4".to_owned(),
                    Via::Comment,
                    String::new(),
                    String::new()
                )]
            ),
            (
                e.payout.as_str(),
                vec![
                    (
                        1,
                        "D4".to_owned(),
                        Via::CellText,
                        String::new(),
                        String::new()
                    ),
                    (1, "E4".to_owned(), Via::Formula, "L3".to_owned(), mempool()),
                ]
            ),
        ]
    );
    let addresses: Vec<_> = found
        .addresses
        .iter()
        .map(|a| {
            (
                a.address.as_str(),
                a.kind.chain,
                a.kind.network,
                a.kind.script_type,
                a.sources.len(),
            )
        })
        .collect();
    assert_eq!(
        addresses,
        [
            (e.cold.as_str(), "bitcoin", "main", "p2wpkh", 2),
            (e.old.as_str(), "bitcoin", "main", "p2pkh", 1),
        ]
    );
    assert_eq!(
        found
            .invalid
            .iter()
            .map(|i| (i.kind, i.text.as_str(), i.reason, at(&i.sources[0]).1))
            .collect::<Vec<_>>(),
        [(
            "address",
            e.typo.as_str(),
            "checksum_or_format_invalid",
            "A12".to_owned()
        )]
    );
    assert_eq!(found.invoices.len(), 1);
    assert_eq!(
        (
            found.invoices[0].payment_hash.as_str(),
            found.invoices[0].network
        ),
        (PAYMENT_HASH, "main")
    );
    assert_eq!(found.invoices[0].shown, "lnbc1pvjluez…9lfyql");
    let blocks: Vec<_> = found
        .blocks
        .iter()
        .map(|b| (b.hash.as_deref(), b.height))
        .collect();
    assert_eq!(blocks, [(Some(BLOCK), None), (None, Some(800_000))]);
    let links: Vec<_> = found
        .links
        .iter()
        .map(|l| {
            (
                l.reference.as_str(),
                l.class,
                l.host.as_deref().unwrap(),
                l.extension.as_deref(),
                l.has_query,
                l.display.as_deref(),
            )
        })
        .collect();
    use LinkClass::*;
    assert_eq!(
        links,
        [
            ("L1", ExplorerTx, "mempool.space", None, true, Some("link")),
            (
                "L2",
                Document,
                "files.example.org",
                Some("pdf"),
                true,
                Some("Rechnung 1")
            ),
            ("L3", ExplorerTx, "mempool.space", None, false, Some("tx")),
            ("L4", ExplorerBlock, "blockstream.info", None, false, None),
            ("L5", ExplorerAddress, "mempool.space", None, false, None),
            ("L6", Web, "example.com", None, true, None),
            ("L7", ExplorerBlock, "mempool.space", None, false, None),
            ("L8", ExplorerTx, "mempool.space", None, false, None),
        ]
    );
    // The raw target stays reachable in Rust, by reference.
    assert_eq!(
        found.link_target("L2"),
        Some("https://files.example.org/rechnungen/R-2023-001.pdf?sig=TOPSECRET")
    );
    assert_eq!(found.link_target("L9"), None);
    assert_eq!(found.link_target("L0"), None);
    // The same file gives the same references.
    let again = Artifacts::extract(&read("evidence.xlsx", &evidence_workbook()));
    assert!(found.links == again.links);
    // The row around a source, with the labels of its table.
    let context: Vec<_> = book
        .row_context(1, 4)
        .iter()
        .map(|c| (a1(c.row, c.column), c.label, c.cell.text.clone()))
        .collect();
    assert_eq!(
        context,
        [
            ("A4".to_owned(), Some("Datum"), "15.02.2023".to_owned()),
            (
                "B4".to_owned(),
                Some("Text"),
                "Mining Auszahlung".to_owned()
            ),
            ("C4".to_owned(), Some("Betrag"), "0,015 BTC".to_owned()),
            ("D4".to_owned(), Some("Tx"), e.payout.clone()),
            ("E4".to_owned(), Some("Beleg"), "tx".to_owned()),
        ]
    );
    assert!(book.row_context(1, 8).is_empty() && book.row_context(9, 1).is_empty());
}

#[test]
fn a_hash_is_a_block_by_its_path_or_its_leading_zero_bits() {
    let tx = txid("any");
    let kind = |run: &str, after: Option<&str>| match artifacts::token(run, after) {
        Some(artifacts::Found::Txid(_)) => "txid",
        Some(artifacts::Found::Block(..)) => "block",
        Some(_) => "other",
        None => "none",
    };
    assert_eq!(kind(&tx, None), "txid");
    assert_eq!(kind(&tx.to_uppercase(), Some("tx")), "txid");
    assert_eq!(kind(&tx, Some("block")), "block");
    assert_eq!(kind(BLOCK, None), "block");
    assert_eq!(kind(BLOCK, Some("address")), "block");
    // A path that says transaction is believed over the zero bits.
    assert_eq!(kind(BLOCK, Some("tx")), "txid");
    assert_eq!(kind(&"0".repeat(64), None), "none");
    assert_eq!(kind(&tx[..63], None), "none");
    assert_eq!(artifacts::zero_bits(BLOCK), 43);
    // Liquid segwit validates through its own decoder; a word that only
    // starts like an address is nothing.
    let liquid = elements_miniscript::elements::Address::from_script(
        &elements_miniscript::elements::Script::from([&[0x00, 0x14][..], &[5u8; 20][..]].concat()),
        None,
        &elements_miniscript::elements::AddressParams::LIQUID,
    )
    .unwrap()
    .to_string();
    let kind = artifacts::address(&liquid).unwrap();
    assert_eq!(
        (kind.chain, kind.network, kind.script_type),
        ("liquid", "main", "p2wpkh")
    );
    assert!(artifacts::address("ex1ampleofaword").is_none());
    assert!(artifacts::address(&mistyped(&legacy(3))).is_none());
    let taproot = "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr";
    assert_eq!(artifacts::address(taproot).unwrap().script_type, "p2tr");
}

#[test]
fn the_manifest_names_sheets_tables_and_limits_without_any_link_text() {
    let (_temp, path) = written("evidence.xlsx", &evidence_workbook());
    let manifest = inspect(&path, &json!({}), Access::Full).unwrap();
    assert_eq!(manifest["kind"], "workbook_manifest");
    assert_eq!(manifest["file"]["kind"], "spreadsheet");
    assert_eq!(manifest["file"]["sha256"], digest(&evidence_workbook()));
    assert_eq!(manifest["sheet_count"], 3);
    assert_eq!(
        manifest["document_hint_guesses"],
        json!([
            "einnahmen_ausgaben_rechnung",
            "ledger_export",
            "address_list",
            "bilanz"
        ])
    );
    let first = &manifest["sheets"][0];
    assert_eq!(first["name"], "EAR 2023");
    assert_eq!(first["used_range"], "A1:E14");
    assert_eq!(
        first["counts"],
        json!({"cells": 34, "formulas": 3, "links": 4, "comments": 1, "merged_ranges": 1, "hidden_rows": 0, "tables_guess": 2})
    );
    assert_eq!(first["tables_guess"][1]["columns_row"], 10);
    assert_eq!(
        first["tables_guess"][1]["columns"],
        json!([
            {"column": "A", "label": "Adresse", "observed": ["text"]},
            {"column": "B", "label": "Private Notiz", "observed": ["text"]},
        ])
    );
    assert_eq!(
        first["row_classes_guess"],
        json!([
            {"class": "data", "count": 7},
            {"class": "header", "count": 2},
            {"class": "section_heading", "count": 2},
            {"class": "subtotal", "count": 1},
            {"class": "total", "count": 1},
        ])
    );
    assert_eq!(first["not_read"][0]["what"], "drawings");
    assert_eq!(manifest["sheets"][1]["state"], "hidden");
    assert_eq!(manifest["sheets"][2]["state"], "veryHidden");
    assert_eq!(
        manifest["found"],
        json!({"txids": 3, "addresses": 2, "invoices": 1, "blocks": 2, "links": 8, "invalid": 1, "keys": 0, "signing_material": 0})
    );
    assert_eq!(manifest["not_read"][2]["what"], "macros");
}

#[test]
fn windows_include_evidence_only_rows_and_bound_wide_cells() {
    let xml = sheet(
        &[
            (2, vec![text("A2", "first")]),
            (4, vec![text("A4", "last")]),
        ],
        r#"<hyperlinks><hyperlink ref="B5" location="Links!A2"/></hyperlinks>"#,
    );
    let mut book = read("sparse.xlsx", &xlsx(&[("Links", "", xml)], &[]));
    book.sheets[0].comments.push(Comment {
        row: 3,
        column: 1,
        by: None,
        text: "note".into(),
        threaded: false,
    });
    let found = Artifacts::extract(&book);
    let page = |start| {
        inspect_of(
            &book,
            &found,
            &json!({"sheet":1,"start_row":start,"max_rows":1}),
            Access::Full,
        )
        .unwrap()
    };
    assert_eq!(page(2)["next_start_row"], 3);
    assert_eq!(page(3)["comments"][0]["text"], "note");
    assert_eq!(page(4)["next_start_row"], 5);
    assert_eq!(page(5)["links"][0]["cell"], "B5");
    let row = book.sheets[0].rows.get_mut(&2).unwrap();
    for col in 1..=60 {
        let mut cell = Cell::text(&"\u{1}".repeat(500));
        cell.formula = Some("\u{1}".repeat(300));
        row.insert(col, cell);
    }
    let out = inspect_of(&book, &found, &json!({"sheet":1}), Access::Full).unwrap();
    assert!(out.to_string().len() <= view::MAX_OUTPUT_BYTES);
    assert_eq!(out["rows"][1]["cells_truncated"], true);
    assert!(out["next_start_row"] == 3 || out["returned"].as_u64().unwrap() > 1);

    let note = |row, column| Comment {
        row,
        column,
        by: None,
        text: format!("{row}/{column}"),
        threaded: false,
    };
    book.sheets[0].comments = (10..=60).map(|row| note(row, 1)).collect();
    let args = json!({"sheet":1,"start_row":10,"max_rows":51});
    let page = inspect_of(&book, &found, &args, Access::Full).unwrap();
    assert_eq!(page["returned"], 50);
    assert_eq!(page["next_start_row"], 60);
    assert_eq!(page["comments"][49]["text"], "59/1");
    book.sheets[0].comments = (1..=51).map(|column| note(10, column)).collect();
    let page = inspect_of(&book, &found, &args, Access::Full).unwrap();
    assert_eq!(page["next_start_row"], 10);
    assert_eq!(page["next_evidence_offset"], 50);
    let rest = inspect_of(
        &book,
        &found,
        &json!({"sheet":1,"start_row":10,"evidence_offset":50}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(rest["comments"][0]["text"], "10/51");
    assert_eq!(rest["truncated"], false);
    book.sheets[0].comments.clear();
    book.sheets[0].hyperlinks = (10..=110)
        .map(|row| Hyperlink {
            range: Range::cell(row.max(11), row),
            target: None,
            location: Some("Links!A2".into()),
            display: "go".into(),
            formula: false,
        })
        .collect();
    let page = inspect_of(
        &book,
        &found,
        &json!({"sheet":1,"start_row":11,"max_rows":100}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(page["links"].as_array().unwrap().len(), 100);
    assert_eq!(page["next_start_row"], 110);
}

#[test]
fn a_window_pages_rows_with_their_links_comments_and_merged_ranges() {
    let e = evidence();
    let (_temp, path) = written("evidence.xlsx", &evidence_workbook());
    let window = inspect(
        &path,
        &json!({"sheet": "EAR 2023", "max_rows": 4}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(window["kind"], "workbook_rows");
    assert_eq!(
        (
            &window["start_row"],
            &window["max_rows"],
            &window["returned"]
        ),
        (&json!(1), &json!(4), &json!(4))
    );
    assert_eq!(
        (&window["truncated"], &window["next_start_row"]),
        (&json!(true), &json!(5))
    );
    assert_eq!(window["rows"][0]["class_guess"], "section_heading");
    assert_eq!(
        window["rows"][2],
        json!({
            "row": 3,
            "class_guess": "data",
            "cells": {
                "A": {"type": "date", "text": "44927", "iso": "2023-01-01T00:00:00"},
                "B": {"type": "text", "text": "Verkauf Hardware"},
                "C": {"type": "text", "text": "1.234,56 €"},
                "D": {"type": "text", "text": "link"},
                "E": {
                    "type": "text",
                    "text": "Rechnung 1",
                    "formula": true,
                },
            },
        })
    );
    assert_eq!(
        window["links"],
        json!([
            {"cell": "D3", "ref": "L1", "class": "explorer_tx", "host": "mempool.space", "via": "link_target", "display": "link"},
            {"cell": "E3", "ref": "L2", "class": "document", "host": "files.example.org", "via": "formula", "display": "Rechnung 1"},
            {"cell": "E4", "ref": "L3", "class": "explorer_tx", "host": "mempool.space", "via": "formula", "display": "tx"},
        ])
    );
    assert_eq!(
        window["comments"],
        json!([{"cell": "B4", "by": "Steuerberater", "threaded": false, "text": format!("siehe tx {} laut Bank", e.noted)}])
    );
    assert_eq!(window["merged_ranges"], json!(["A1:E1"]));
    assert_eq!(window["tables_guess"][0]["range"], "A2:E7");
    // The next page starts where this one stopped, by index as well as name.
    let next = inspect(
        &path,
        &json!({"sheet": 1, "start_row": 5, "max_rows": "1000"}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(next["max_rows"], MAX_ROWS);
    assert_eq!(
        (
            &next["returned"],
            &next["truncated"],
            &next["next_start_row"]
        ),
        (&json!(9), &json!(false), &Json::Null)
    );
    assert_eq!(
        next["rows"][3],
        json!({"row": 8, "through_row": 8, "class_guess": "blank"})
    );
    assert_eq!(next["rows"][2]["class_guess"], "total");
    assert_eq!(
        next["rows"][2]["cells"]["C"],
        json!({"type": "number", "text": "434.5", "formula": "=SUM(C5:C6)"})
    );
    assert_eq!(
        next["links"],
        json!([{"cell": "B13", "class": "internal", "location": "Bilanz!A1", "display": "Alt"}])
    );
    // A typed web address is shown as its reference.
    let links = inspect(&path, &json!({"sheet": "links"}), Access::Full).unwrap();
    assert_eq!(links["rows"][2]["cells"]["A"]["text"], "[link L6]");
    assert_eq!(
        links["rows"][1]["cells"]["A"]["text"],
        "see [link L5] for details"
    );
    assert_eq!(
        links["rows"][4]["cells"]["A"]["text"],
        "0.30000000000000004"
    );
    let past = inspect(&path, &json!({"sheet": 2, "start_row": 99}), Access::Full).unwrap();
    assert_eq!(
        (&past["rows"], &past["truncated"], &past["max_rows"]),
        (&json!([]), &json!(false), &json!(DEFAULT_ROWS))
    );
    for args in [
        json!({"sheet": "Nope"}),
        json!({"sheet": 4}),
        json!({"sheet": 0}),
        json!({"sheet": 1, "start_row": -1}),
        json!({"sheet": 1, "max_rows": 1.5}),
        json!({"sheet": 1, "max_rows": "many"}),
    ] {
        assert_eq!(
            inspect(&path, &args, Access::Full).unwrap_err().code,
            "validation",
            "{args}"
        );
    }
}

#[test]
fn artifacts_are_typed_paged_and_carry_their_row() {
    let e = evidence();
    let (_temp, path) = written("evidence.xlsx", &evidence_workbook());
    let all = artifacts(&path, &json!({}), Access::Full).unwrap();
    assert_eq!(all["kind"], "workbook_artifacts");
    assert_eq!(
        all["counts"],
        json!({"txids": 3, "addresses": 2, "invoices": 1, "blocks": 2, "links": 8, "invalid": 1, "keys": 0, "signing_material": 0})
    );
    assert_eq!(
        all["link_classes"],
        json!({"explorer_tx": 3, "explorer_block": 2, "explorer_address": 1, "document": 1, "web": 1})
    );
    assert_eq!(
        (
            &all["returned"],
            &all["truncated"],
            &all["next_offset"],
            &all["limit"]
        ),
        (
            &json!(17),
            &json!(false),
            &Json::Null,
            &json!(DEFAULT_ARTIFACTS)
        )
    );
    assert_eq!(
        all["txids"][0],
        json!({
            "txid": e.sale,
            "sources_total": 2,
            "sources": [
                {
                    "sheet": "EAR 2023", "sheet_index": 1, "cell": "D3", "via": "link_target",
                    "link": "L1", "host": "mempool.space", "label": "Tx",
                    "context": [
                        {"cell": "A3", "label": "Datum", "type": "date", "text": "44927", "iso": "2023-01-01T00:00:00"},
                        {"cell": "B3", "label": "Text", "type": "text", "text": "Verkauf Hardware"},
                        {"cell": "C3", "label": "Betrag", "type": "text", "text": "1.234,56 €"},
                        {"cell": "E3", "label": "Beleg", "type": "text", "text": "Rechnung 1"},
                    ],
                },
                {
                    "sheet": "Links", "sheet_index": 3, "cell": "A6", "via": "cell_text",
                    "link": "L8", "host": "mempool.space", "context": [],
                },
            ],
        })
    );
    assert_eq!(
        all["addresses"][0]["sources"][0]["context"],
        json!([{"cell": "B11", "label": "Private Notiz", "type": "text", "text": "Cold storage"}])
    );
    assert_eq!(
        all["links"][1],
        json!({
            "ref": "L2", "class": "document", "host": "files.example.org", "extension": "pdf",
            "has_query": true, "display": "Rechnung 1", "sources_total": 1,
            "sources": [{
                "sheet": "EAR 2023", "sheet_index": 1, "cell": "E3", "via": "formula", "label": "Beleg",
                "context": [
                    {"cell": "A3", "label": "Datum", "type": "date", "text": "44927", "iso": "2023-01-01T00:00:00"},
                    {"cell": "B3", "label": "Text", "type": "text", "text": "Verkauf Hardware"},
                    {"cell": "C3", "label": "Betrag", "type": "text", "text": "1.234,56 €"},
                    {"cell": "D3", "label": "Tx", "type": "text", "text": "link"},
                ],
            }],
        })
    );
    assert_eq!(all["invalid"][0]["text"], e.typo);
    assert_eq!(all["invoices"][0]["payment_hash"], PAYMENT_HASH);
    assert_eq!(
        all["blocks"][1],
        json!({"block_hash": null, "height": 800000, "sources_total": 1, "sources": all["blocks"][1]["sources"]})
    );
    // Paging walks the chosen lists in their fixed order, one bound at a time.
    let mut seen = vec![];
    let mut offset = json!(0);
    while !offset.is_null() {
        let page = artifacts(
            &path,
            &json!({"types": ["links", "txids"], "offset": offset, "limit": 4}),
            Access::Full,
        )
        .unwrap();
        assert!(page["returned"].as_u64().unwrap() <= 4);
        assert!(page.get("addresses").is_none());
        for list in ["txids", "links"] {
            for entry in page[list].as_array().unwrap() {
                seen.push(entry.get("txid").or(entry.get("ref")).unwrap().clone());
            }
        }
        assert_eq!(page["truncated"], !page["next_offset"].is_null());
        offset = page["next_offset"].clone();
    }
    assert_eq!(
        seen,
        json!([e.sale, e.noted, e.payout, "L1", "L2", "L3", "L4", "L5", "L6", "L7", "L8"])
            .as_array()
            .unwrap()
            .clone()
    );
    let clamped = artifacts(
        &path,
        &json!({"types": "invoices", "limit": 100000}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(
        (&clamped["limit"], &clamped["returned"]),
        (&json!(MAX_ARTIFACTS), &json!(1))
    );
    let past = artifacts(&path, &json!({"offset": 500}), Access::Full).unwrap();
    assert_eq!(
        (&past["returned"], &past["truncated"]),
        (&json!(0), &json!(false))
    );
    for args in [
        json!({"types": ["seeds"]}),
        json!({"types": 3}),
        json!({"limit": -1}),
    ] {
        assert_eq!(
            artifacts(&path, &args, Access::Full).unwrap_err().code,
            "validation",
            "{args}"
        );
    }
}

/// Every view of the fixture a model may be shown.
fn views(path: &str, access: Access) -> Vec<Json> {
    let mut out = vec![
        inspect(path, &json!({}), access).unwrap(),
        artifacts(path, &json!({}), access).unwrap(),
    ];
    for sheet in 1..=3 {
        out.push(inspect(path, &json!({"sheet": sheet, "max_rows": 100}), access).unwrap());
    }
    out
}

#[test]
fn no_view_writes_a_link_a_query_string_or_a_key_the_secret_floor_blanks() {
    let (_temp, path) = written("evidence.xlsx", &evidence_workbook());
    for access in [Access::Full, Access::Restricted] {
        for view in views(&path, access) {
            let payload = kassiber_custody::codec::from_json(&view).unwrap();
            assert_eq!(
                kassiber_ai::redact::floor_blanked_keys(&payload),
                Vec::<String>::new()
            );
            let written = view.to_string();
            for withheld in [
                "://",
                "TOPSECRET",
                "SECRETVALUE",
                "secretquery",
                "sig=",
                "rechnungen/",
            ] {
                assert!(!written.contains(withheld), "{withheld}");
            }
        }
    }
    // A column whose letters the floor would blank is keyed by its number.
    assert_eq!(
        view::column_key(coordinate("WIF1").unwrap().1),
        "column_15788"
    );
    assert_eq!(view::column_key(28), "AB");
}

#[test]
fn a_sensitive_header_beyond_the_display_limit_withholds_the_whole_row() {
    let labels = format!(
        "{}DE12345678901234567890\n{}1\n",
        "Private,".repeat(40),
        "1,".repeat(40)
    );
    let (_temp, path) = written("wide.csv", labels.as_bytes());
    let out = inspect(&path, &json!({}), Access::Restricted)
        .unwrap()
        .to_string();
    assert!(
        out.contains("withheld") && !out.contains("Private"),
        "{out}"
    );
}

#[test]
fn the_restricted_views_show_structure_and_counts_and_no_value() {
    let e = evidence();
    let book = read("evidence.xlsx", &evidence_workbook());
    let (_temp, path) = written("evidence.xlsx", &evidence_workbook());
    let views = views(&path, Access::Restricted);
    let texts: Vec<String> = views.iter().map(Json::to_string).collect();
    let mut withheld: Vec<String> = vec![
        e.sale.clone(),
        e.payout.clone(),
        e.noted.clone(),
        e.cold.clone(),
        e.old.clone(),
        e.typo.clone(),
        PAYMENT_HASH.into(),
        BLOCK.into(),
        "mempool.space".into(),
        "example".into(),
        "blockstream".into(),
        "Steuerberater".into(),
        "Rundungsfehler".into(),
        digest(&evidence_workbook()),
        "lnbc1".into(),
    ];
    for sheet in &book.sheets {
        // Quoted, so that a sheet called "Links" is not confused with a key.
        withheld.push(format!("\"{}\"", sheet.name));
        for (row, cells) in &sheet.rows {
            if sheet.structure.class(*row) == RowClass::Header {
                continue;
            }
            for cell in cells.values() {
                withheld.push(format!("\"{}\"", cell.text));
                if let Some(formula) = &cell.formula {
                    withheld.push(formula.replace('"', "\\\""));
                }
            }
        }
    }
    for text in &texts {
        for value in &withheld {
            assert!(!text.contains(value.as_str()), "{value}");
        }
    }
    let manifest = &views[0];
    assert_eq!(manifest["access"], "restricted");
    assert!(manifest["file"].get("sha256").is_none());
    assert_eq!(manifest["sheets"][0]["name_withheld"], true);
    assert_eq!(
        manifest["sheets"][0]["tables_guess"][0]["title_withheld"],
        true
    );
    // A columns row of plain words survives, as for a ledger preview.
    assert_eq!(
        manifest["sheets"][0]["tables_guess"][0]["columns"][2],
        json!({"column": "C", "label": "Betrag", "observed": ["decimal_comma", "number", "thousands_dot", "unit_btc", "unit_eur"]})
    );
    assert_eq!(manifest["found"]["txids"], 3);
    assert_eq!(
        views[1],
        json!({
            "kind": "workbook_artifacts",
            "access": "restricted",
            "file": {"kind": "spreadsheet", "extension": ".xlsx", "size_bytes": evidence_workbook().len()},
            "counts": {"txids": 3, "addresses": 2, "invoices": 1, "blocks": 2, "links": 8, "invalid": 1, "keys": 0, "signing_material": 0},
            "link_classes": {"explorer_tx": 3, "explorer_block": 2, "explorer_address": 1, "document": 1, "web": 1},
            "reading": views[1]["reading"],
        })
    );
    let window = &views[2];
    assert_eq!(
        window["rows"][2],
        json!({
            "row": 3,
            "class_guess": "data",
            "cells": {
                "A": {"type": "date"}, "B": {"type": "text"}, "C": {"type": "text"},
                "D": {"type": "text"}, "E": {"type": "text", "formula": true},
            },
        })
    );
    assert_eq!(
        window["link_counts"],
        json!({"explorer_tx": 2, "document": 1, "internal": 1})
    );
    assert_eq!(window["comment_count"], 1);
    assert!(window.get("links").is_none() && window.get("comments").is_none());
    // A columns row that holds a value is withheld as a whole.
    let rows = sheet(
        &[
            (
                1,
                vec![text("A1", "Konto"), text("B1", "AT611904300234573201")],
            ),
            (2, vec![text("A2", "Miete"), text("B2", "Wien")]),
        ],
        "",
    );
    let (_temp, path) = written("iban.xlsx", &xlsx(&[("Tabelle1", "", rows)], &[]));
    let manifest = inspect(&path, &json!({}), Access::Restricted).unwrap();
    assert_eq!(
        manifest["sheets"][0]["tables_guess"][0]["columns"],
        json!([
            {"column": "A", "label": "[withheld]", "observed": ["text"]},
            {"column": "B", "label": "[withheld]", "observed": ["text"]},
        ])
    );
}

#[test]
fn text_from_the_file_passes_the_secret_floor_before_it_is_shown() {
    let key = "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4stbPy6cq3jPPqjiChkVvvNKmPGJxWUtg6LnF5kejMRNNU3TGtRBeJgk33yuGBxrMPHi";
    let rows = sheet(
        &[
            (1, vec![text("A1", "Notiz"), text("B1", "Wert")]),
            (
                2,
                vec![
                    text("A2", &format!("Backup {key}")),
                    text("B2", &"x".repeat(900)),
                ],
            ),
        ],
        "",
    );
    let (_temp, path) = written("keys.xlsx", &xlsx(&[("Tabelle1", "", rows)], &[]));
    let window = inspect(&path, &json!({"sheet": 1}), Access::Full).unwrap();
    assert!(!window.to_string().contains("xprv9s21"));
    assert_eq!(
        window["rows"][1]["cells"]["A"]["text"],
        "Backup [redacted-private-key]"
    );
    // Long text is cut, and says so.
    let long = &window["rows"][1]["cells"]["B"];
    assert_eq!(long["text"].as_str().unwrap().len(), 500);
    assert_eq!(long["text_cut"], true);
}

#[test]
fn a_delimited_file_is_one_sheet_read_through_the_same_views() {
    let tx = txid("kauf");
    let content = format!(
        "Datum;Text;Betrag;TxID\r\n01.01.2023;Übertrag;0,50000000;\r\n05.01.2023;Kauf;0,10000000;{tx}\r\nSumme;;0,60000000;\r\n"
    );
    // What a German Excel saves as "CSV": Windows-1252, semicolons.
    let bytes: Vec<u8> = content
        .chars()
        .map(|c| if c == 'Ü' { 0xdc } else { c as u8 })
        .collect();
    let (_temp, path) = written("konto.csv", &bytes);
    let book = Workbook::read(&path).unwrap();
    assert_eq!(
        (book.kind, book.encoding, book.sheets.len()),
        ("delimited", Some("windows-1252 (assumed)"), 1)
    );
    assert_eq!(book.sha256, digest(&bytes));
    let only = &book.sheets[0];
    assert_eq!(only.used_range().unwrap().a1(), "A1:D4");
    assert_eq!(only.cell(2, 2).unwrap().text, "Übertrag");
    assert_eq!(only.cell(2, 3).unwrap().text, "0,50000000");
    use RowClass::*;
    assert_eq!(
        (1..=4)
            .map(|row| only.structure.class(row))
            .collect::<Vec<_>>(),
        [Header, Data, Data, Total]
    );
    assert_eq!(
        only.structure.tables[0].columns[2].observed,
        ["decimal_comma"]
    );
    assert!(only
        .structure
        .hints
        .iter()
        .any(|h| h.hint == "ledger_export"));
    let manifest = inspect(&path, &json!({}), Access::Full).unwrap();
    assert_eq!(manifest["file"]["kind"], "delimited");
    assert_eq!(manifest["file"]["encoding"], "windows-1252 (assumed)");
    assert_eq!(manifest["not_read"][0]["what"], "delimited_rows");
    let found = artifacts(&path, &json!({"types": ["txids"]}), Access::Full).unwrap();
    assert_eq!(
        found["txids"],
        json!([{
            "txid": tx,
            "sources_total": 1,
            "sources": [{
                "sheet": "data", "sheet_index": 1, "cell": "D3", "via": "cell_text", "label": "TxID",
                "context": [
                    {"cell": "A3", "label": "Datum", "type": "text", "text": "05.01.2023"},
                    {"cell": "B3", "label": "Text", "type": "text", "text": "Kauf"},
                    {"cell": "C3", "label": "Betrag", "type": "text", "text": "0,10000000"},
                ],
            }],
        }])
    );
    // UTF-8 with a signature, tab-separated.
    let (_temp, path) = written(
        "utf8.tsv",
        "\u{feff}Adresse\tNotiz\nbc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq\tÜbertrag\n".as_bytes(),
    );
    let book = Workbook::read(&path).unwrap();
    assert_eq!(book.encoding, Some("utf-8"));
    assert_eq!(book.sheets[0].cell(1, 1).unwrap().text, "Adresse");
    assert_eq!(book.sheets[0].cell(2, 2).unwrap().text, "Übertrag");
    assert_eq!(Artifacts::extract(&book).addresses.len(), 1);
}

#[test]
fn a_file_that_is_not_a_workbook_is_refused() {
    let (_temp, path) = written("scan.pdf", b"%PDF-1.7");
    assert_eq!(Workbook::read(&path).err().unwrap().code, "validation");
    let missing = Workbook::read("/nonexistent/kassiber-workbook-test.xlsx")
        .err()
        .unwrap();
    assert_eq!(missing.code, "not_found");
    let (_temp, path) = written("broken.xlsx", b"not a zip at all, but long enough to scan");
    let broken = Workbook::read(&path).err().unwrap();
    assert_eq!(
        (broken.code.as_str(), broken.message.as_str()),
        (
            "validation",
            "Could not read workbook: File is not a zip file"
        )
    );
}

#[test]
fn an_inflating_or_oversized_workbook_is_refused_by_the_ledger_readers_bounds() {
    // Eight megabytes of padding deflate past the ratio a member may have.
    let padded = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData>{}</sheetData></worksheet>"#,
        " ".repeat(8 * 1024 * 1024)
    );
    let (_temp, path) = written("bomb.xlsx", &xlsx(&[("Tabelle1", "", padded)], &[]));
    for refusal in [
        Workbook::read(&path).err().unwrap(),
        inspect(&path, &json!({}), Access::Full).unwrap_err(),
        artifacts(&path, &json!({}), Access::Restricted).unwrap_err(),
    ] {
        assert_eq!(
            (refusal.code.as_str(), refusal.message.as_str()),
            (
                "validation",
                "Could not read workbook: Workbook exceeds bounded XLSX reader limits"
            )
        );
    }
    // The ledger reader refuses the same file in its own words.
    assert_eq!(
        crate::file_import::ledger::preview(&path, None, 5)
            .unwrap_err()
            .message,
        "Could not read .xlsx ledger file: Workbook exceeds bounded XLSX reader limits"
    );
    // The cell bound is the ledger reader's, counted across the workbook.
    let archive = xlsx::unpack(xlsx(&[("Tabelle1", "", sheet(&[], ""))], &[])).unwrap();
    let package = xlsx::package(&archive, &mut Budget::default()).unwrap();
    let node = xlsx::xml(
        sheet(&[(1, vec![number("A1", "1", 0), number("B1", "2", 0)])], "").as_bytes(),
        &mut Budget::default(),
    )
    .unwrap();
    let relations =
        relations(&archive, "xl/worksheets/sheet1.xml", &mut Budget::default()).unwrap();
    let fill = |cells: usize| {
        let mut budget = Budget {
            cells,
            ..Budget::default()
        };
        let mut target = Sheet::new("Tabelle1", 1);
        worksheet(
            &mut target,
            &node,
            &relations,
            &package,
            &archive,
            &mut budget,
        )
        .map(|()| target.cell_count())
    };
    assert_eq!(fill(xlsx::MAX_CELLS - 2).unwrap(), 2);
    assert!(fill(xlsx::MAX_CELLS - 1)
        .err()
        .unwrap()
        .message
        .contains("bounded XLSX reader limits"));
    // A cell outside the grid is not a cell.
    let outside = xlsx::xml(
        sheet(&[(1, vec![number("XFE1", "1", 0)])], "").as_bytes(),
        &mut Budget::default(),
    )
    .unwrap();
    let mut target = Sheet::new("Tabelle1", 1);
    assert!(worksheet(
        &mut target,
        &outside,
        &relations,
        &package,
        &archive,
        &mut Budget::default()
    )
    .err()
    .unwrap()
    .message
    .contains("Invalid cell coordinates"));
}

#[test]
fn a_sheet_that_is_not_a_worksheet_is_listed_and_not_read() {
    let bytes = xlsx(
        &[("Daten", "", sheet(&[(1, vec![text("A1", "x")])], ""))],
        &[],
    );
    // Point the only sheet at a chart sheet part.
    let archive = xlsx::unpack(bytes).unwrap();
    let members: Vec<(String, Vec<u8>)> = archive
        .into_iter()
        .map(|(name, content)| {
            let content = if name == "xl/_rels/workbook.xml.rels" {
                String::from_utf8(content)
                    .unwrap()
                    .replace("/worksheet\"", "/chartsheet\"")
                    .into_bytes()
            } else {
                content
            };
            (name, content)
        })
        .collect();
    let book = read("chart.xlsx", &kassiber_xlsx::archive(&members).unwrap());
    assert_eq!(book.sheets[0].kind, SheetKind::Chartsheet);
    assert_eq!(book.sheets[0].cell_count(), 0);
    assert_eq!(book.sheets[0].not_read[0].what, "chartsheet");
    assert!(Artifacts::extract(&book).txids.is_empty());
}

#[test]
fn a_workbook_from_a_real_writer_reads_as_the_ledger_reader_reads_it() {
    // The generic-ledger template: shared strings, styles and a validation
    // list, written by the workbook renderer rather than by hand.
    let bytes = kassiber_xlsx::render(&crate::file_import::ledger::template::workbook(
        "2025-01-01T00:00:00Z",
    ))
    .unwrap();
    let (_temp, path) = written("template.xlsx", &bytes);
    let book = Workbook::read(&path).unwrap();
    let names: Vec<_> = book.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Transactions", "Legend"]);
    let table = &book.sheets[0].structure.tables[0];
    assert_eq!(
        (table.range.a1().as_str(), table.columns_row),
        ("A1:P8", Some(1))
    );
    let labels: Vec<Json> = table
        .columns
        .iter()
        .map(|column| json!(column.label))
        .collect();
    let preview = crate::file_import::ledger::preview(&path, None, 5).unwrap();
    let preview: Json =
        serde_json::from_str(&kassiber_pyjson::dumps(&preview, &Default::default()).unwrap())
            .unwrap();
    assert_eq!(preview["template"], true);
    assert_eq!(json!(labels), preview["headers"]);
    assert_eq!(
        book.sheets[0].structure.hints[0],
        structure::Hint {
            hint: "ledger_export",
            basis: "columns"
        }
    );
    assert_eq!(book.sheets[0].not_read[0].what, "data_validations");
}

#[test]
fn links_merges_and_formulas_written_by_a_real_writer_are_found() {
    use kassiber_xlsx::{Cell as Value, Document, Operation, Sheet as Page, Style};
    let tx = txid("rendered");
    let cell = |row, col, value| Operation::Cell {
        row,
        col,
        value,
        style: 0,
    };
    let bytes = kassiber_xlsx::render(&Document {
        created: "2025-01-01T00:00:00Z".into(),
        formats: vec![Style::default()],
        sheets: vec![Page {
            name: "Zahlungen".into(),
            operations: vec![
                Operation::Merge {
                    first_row: 0,
                    first_col: 0,
                    last_row: 0,
                    last_col: 2,
                    text: "Zahlungen 2024".into(),
                    style: 0,
                },
                cell(1, 0, Value::String("Datum".into())),
                cell(1, 1, Value::String("Betrag".into())),
                cell(1, 2, Value::String("Nachweis".into())),
                cell(2, 0, Value::String("02.01.2024".into())),
                cell(2, 1, Value::Number(0.015)),
                cell(
                    2,
                    2,
                    Value::Link {
                        url: format!("https://mempool.space/tx/{tx}"),
                        text: "link".into(),
                    },
                ),
                cell(3, 0, Value::String("Summe".into())),
                cell(
                    3,
                    1,
                    Value::Formula {
                        expression: "=SUM(B3:B3)".into(),
                        result: "0.015".into(),
                    },
                ),
                cell(3, 2, Value::Boolean(true)),
            ],
        }],
        ..Document::default()
    })
    .unwrap();
    let book = read("rendered.xlsx", &bytes);
    let page = &book.sheets[0];
    assert_eq!(page.merged, [Range::parse("A1:C1").unwrap()]);
    assert_eq!(page.cell(3, 2).unwrap().text, "0.015");
    let total = page.cell(4, 2).unwrap();
    assert_eq!(
        (total.kind, total.text.as_str(), total.formula.as_deref()),
        (CellKind::Number, "0.015", Some("SUM(B3:B3)"))
    );
    let flag = page.cell(4, 3).unwrap();
    assert_eq!((flag.kind, flag.text.as_str()), (CellKind::Bool, "TRUE"));
    use RowClass::*;
    assert_eq!(
        (1..=4)
            .map(|row| page.structure.class(row))
            .collect::<Vec<_>>(),
        [SectionHeading, Header, Data, Total]
    );
    assert_eq!(
        page.structure.tables[0].title.as_deref(),
        Some("Zahlungen 2024")
    );
    let found = Artifacts::extract(&book);
    assert_eq!(found.txids.len(), 1);
    assert_eq!(found.txids[0].txid, tx);
    let source = &found.txids[0].sources[0];
    assert_eq!(
        (source.range.a1(), source.via, source.host.as_deref()),
        ("C3".to_owned(), Via::LinkTarget, Some("mempool.space"))
    );
    assert_eq!(found.links[0].display.as_deref(), Some("link"));
}

#[test]
fn shared_formulas_hidden_rows_and_other_encodings_are_reported_as_they_stand() {
    let rows = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B2" si="0">A1*2</f><v>2</v></c></row><row r="2" hidden="1"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/><v>4</v></c><c r="C2" s="1"><v>99999999</v></c><c r="D2" s="2"/></row><row r="3"><c r="B3"><f>A1+2</f></c></row></sheetData></worksheet>"#
    );
    let (_temp, path) = written("shared.xlsx", &xlsx(&[("Tabelle1", "", rows)], &[]));
    let book = Workbook::read(&path).unwrap();
    let only = &book.sheets[0];
    assert_eq!(
        (only.hidden_rows, only.cell_count(), only.formula_count()),
        (1, 6, 3)
    );
    assert_eq!(only.cell(1, 2).unwrap().formula.as_deref(), Some("A1*2"));
    let dependent = only.cell(2, 2).unwrap();
    assert_eq!(
        (
            dependent.text.as_str(),
            dependent.formula.as_deref(),
            dependent.shared_formula.as_deref()
        ),
        ("4", None, Some("B1"))
    );
    // A date-styled number outside the calendar keeps its text and has no
    // reading; a styled cell without a value is not a cell.
    let undated = only.cell(2, 3).unwrap();
    assert_eq!(
        (undated.kind, undated.text.as_str(), undated.iso.as_deref()),
        (CellKind::Date, "99999999", None)
    );
    assert!(only.cell(2, 4).is_none());
    let window = inspect(&path, &json!({"sheet": 1}), Access::Full).unwrap();
    assert_eq!(window["rows"][2]["cells"]["B"]["formula"], "=A1+2");
    assert_eq!(
        window["rows"][1]["cells"]["B"],
        json!({"type": "number", "text": "4", "formula_shared_with": "B1"})
    );
    assert_eq!(window["sheet"]["counts"]["hidden_rows"], 1);
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("Übertrag;1,5".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(
        decoded(&utf16).unwrap(),
        ("Übertrag;1,5".to_owned(), "utf-16")
    );
    assert_eq!(
        decoded(b"\x80 1,50").unwrap(),
        ("€ 1,50".to_owned(), "windows-1252 (assumed)")
    );
    assert_eq!(decoded("€".as_bytes()).unwrap(), ("€".to_owned(), "utf-8"));
}

mod ledger_tables;

#[test]
fn copied_links_mask_shifted_sources_and_refuse_indirect_credentials() {
    let make = |source| {
        let xml = sheet(&[
            (1, vec![text("A1", "first-token"), text("B1", "fixed-row"),
                r#"<c r="C1" t="str"><f t="shared" ref="C1:D2" si="0">HYPERLINK("https://files.example.org/"&amp;$A1&amp;A$1,"Invoice")</f><v>Invoice</v></c>"#.into()]),
            (2, vec![source, text("B2", "ordinary-note"),
                r#"<c r="D2" t="str"><f t="shared" si="0"/><v>Invoice</v></c>"#.into()]),
        ], "");
        xlsx(&[("Links", "", xml)], &[])
    };
    let book = read("shared.xlsx", &make(text("A2", "second-token")));
    let found = Artifacts::extract(&book);
    let rows = inspect_of(&book, &found, &json!({"sheet":1}), Access::Full).unwrap();
    assert_eq!(rows["rows"][1]["cells"]["B"]["text"], "ordinary-note");
    for view in [
        rows,
        artifacts_of(&book, &found, &json!({}), Access::Full).unwrap(),
    ] {
        let text = view.to_string();
        assert!(!text.contains("second-token") && !text.contains("fixed-row"));
    }
    let bytes = make(formula("A2", r#""id-"&B2"#, "id-ordinary-note"));
    let (_temp, path) = written("indirect.xlsx", &bytes);
    assert_eq!(
        inspect(&path, &json!({"sheet":1}), Access::Full)
            .unwrap_err()
            .code,
        "workbook_private_link_cells"
    );
}

#[test]
fn opaque_share_tokens_never_become_transaction_hashes() {
    let opaque = "f1".repeat(32);
    let xml = sheet(
        &[(
            1,
            vec![
                text("B1", &opaque),
                text("D1", "private-source-credential"),
                formula(
                    "E1",
                    r#"HYPERLINK(CONCAT("https://files.example.org/s/",$D$1),"Invoice")"#,
                    "Invoice",
                ),
                formula(
                    "F1",
                    r#"HYPERLINK("https://files.example.org/s/"&"private-literal-credential","Invoice")"#,
                    "Invoice",
                ),
                number("G1", "1", 0),
                formula(
                    "H1",
                    r#"HYPERLINK("https://files.example.org/s/"&G1,"Invoice")"#,
                    "Invoice",
                ),
                number("I1", "0.01", 0),
                formula(
                    "C1",
                    r#"HYPERLINK("https://files.example.org/s/"&B1,"Invoice")"#,
                    "Invoice",
                ),
            ],
        )],
        "",
    );
    let (_temp, path) = written("links.xlsx", &xlsx(&[("Links", "", xml)], &[]));
    let private = Workbook::read(&path).unwrap();
    let refusal =
        crate::file_import::attachment::with_checked_table(&path, |_| Ok(())).unwrap_err();
    assert_eq!(refusal.code, "workbook_private_link_cells");
    let found = Artifacts::extract(&private);
    assert!(found.txids.is_empty());
    let rows = inspect_of(&private, &found, &json!({"sheet":1}), Access::Full).unwrap();
    assert_eq!(rows["rows"][0]["cells"]["G"]["text"], "[withheld]");
    assert_eq!(rows["rows"][0]["cells"]["I"]["text"], "0.01");
    for view in [
        Ok(rows),
        artifacts_of(&private, &found, &json!({}), Access::Full),
    ] {
        let text = view.unwrap().to_string();
        assert!(!text.contains(&opaque));
        assert!(!text.contains("credential"));
    }
    let xml = sheet(
        &[(
            1,
            vec![
                text("A1", &opaque.to_uppercase()),
                formula(
                    "B1",
                    r#"HYPERLINK("https://mempool.space/tx/"&A1,"tx")"#,
                    "tx",
                ),
            ],
        )],
        "",
    );
    let public = read("public.xlsx", &xlsx(&[("Links", "", xml)], &[]));
    assert!(!public.sheets[0].has_private_link_cells());
    let relative = format!("private docs/note.pdf?txid={opaque}");
    let xml = sheet(
        &[(
            1,
            vec![formula(
                "A1",
                &format!("HYPERLINK(\"{relative}\")"),
                &relative,
            )],
        )],
        "",
    );
    let mut book = read("relative.xlsx", &xlsx(&[("Links", "", xml)], &[]));
    let links = Artifacts::extract(&book);
    assert_eq!(view::shown(&relative, &links, 80).0, "[link L1]");
    assert!(links.txids.is_empty());
    book.sheets[0].hyperlinks[0].target = Some("about".into());
    let words = format!("{}about", "abandon ".repeat(11));
    let links = Artifacts::extract(&book);
    assert!(!view::shown(&words, &links, 120).0.contains("abandon"));
    let known = "b3".repeat(32);
    let csv = format!("Link\nhttps://drive.example/tx/{opaque}?txid={opaque}#{opaque}\nhttps://mempool.space/?txid={known}\n");
    let (_temp, path) = written("links.csv", csv.as_bytes());
    let workbook = Workbook::read(&path).unwrap();
    let found = Artifacts::extract(&workbook);
    assert_eq!(found.txids.len(), 1);
    assert_eq!(found.txids[0].txid, known);
    for access in [Access::Full, Access::Restricted] {
        let data = artifacts_of(&workbook, &found, &json!({}), access).unwrap();
        assert!(!data.to_string().contains(&opaque));
    }
}

#[test]
fn original_previews_follow_the_unique_provider_sheet_past_notes() {
    use crate::file_import::evidence::preview::{show, wallet_page};
    let columns = "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Date";
    let trade = "Trade,0.01,BTC,210,EUR,2024-01-02T00:00:00";
    let cells = |row, line: &str| {
        line.split(',')
            .enumerate()
            .map(|(i, value)| text(&a1(row, i + 1), value))
            .collect()
    };
    let data = sheet(
        &[
            (1, vec![text("A1", "History")]),
            (3, cells(3, columns)),
            (5, cells(5, trade)),
        ],
        "",
    );
    let notes = sheet(
        &[
            (1, vec![text("A1", "Notes")]),
            (2, vec![text("A2", "For my records")]),
        ],
        "",
    );
    let file = json!({"format": Format::CoinTracking.name()});
    let raw = json!({"Type":"Trade","Buy Amount":"0.01","Buy Currency":"BTC"});
    let facts = (raw.to_string(), String::new(), String::new());
    let trades = ("Trades", "", data.clone());
    let notes = ("Notes", "", notes);
    for pair in [
        [trades.clone(), notes.clone()],
        [notes.clone(), trades.clone()],
    ] {
        let bytes = build_xlsx(&pair, &[], false);
        let page = wallet_page(&bytes, &file, &Json::Null).unwrap();
        assert_eq!(page["header"][0], "Type");
        assert_eq!(page["total"], 1);
        assert_eq!(page["rows"][0]["number"], 5);
        let source = show(&bytes, &file, &facts, &Json::Null, None).unwrap();
        assert_eq!(source["matched"], 1);
        assert_eq!(source["rows"][0]["hit"], true);
        assert_eq!(source["rows"][0]["number"], 5);
    }
    for pair in [
        [trades, ("More", "", data.clone())],
        [notes, ("Trades", "hidden", data)],
    ] {
        let bytes = build_xlsx(&pair, &[], false);
        assert!(wallet_page(&bytes, &file, &Json::Null).is_err());
        assert!(show(&bytes, &file, &facts, &Json::Null, None).is_err());
    }
}

#[test]
fn inbox_tax_sheet_shares_csv_identity_validation_and_reviewed_cells() {
    use crate::file_import::inbox;
    let cointracking = concat!(
        "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Date,Comment\n",
        "Trade,0.01000000001,BTC,210,EUR,2024-01-02T00:00:00,example\n"
    );
    let blockpit = concat!("Date (UTC),Integration Name,Label,Outgoing Asset,Outgoing Amount,Incoming Asset,Incoming Amount,Comments\n","2024-01-02T00:00:00,Broker,Trade,EUR,210,BTC,0.01000000001,example\n");
    for (format, csv) in [
        (Format::CoinTracking, cointracking),
        (Format::Blockpit, blockpit),
    ] {
        let rows: Vec<_> = csv
            .lines()
            .enumerate()
            .map(|(i, line)| {
                let cells = line
                    .split(',')
                    .enumerate()
                    .map(|(j, value)| {
                        let at = a1(i + 1, j + 1);
                        match value {
                            "0.01000000001" | "210" => number(&at, value, 0),
                            "2024-01-02T00:00:00" => number(&at, "45293", 1),
                            _ => text(&at, value),
                        }
                    })
                    .collect();
                (i + 1, cells)
            })
            .collect();
        let data = sheet(&rows, "");
        let archive = |xml: String| build_xlsx(&[("Trades", "", xml)], &[], false);
        let bytes = archive(data.clone());
        let (_temp, path) = written("tax.xlsx", &bytes);
        let (_csv_temp, csv_path) = written("tax.csv", csv.as_bytes());
        let preview = inbox::preview(&[path.clone().into(), csv_path.clone().into()]);
        let files = &preview["files"];
        assert_eq!(files[0]["status"], "ready", "{preview}");
        assert_eq!(files[0]["format"], format.name());
        assert_eq!(files[1]["duplicate_of"], 1, "{preview}");
        // What changes no value the table holds is no reason to refuse it.
        let titled = |rows: &str| {
            let cells = |row: usize| {
                data.split_once(&format!(r#"<row r="{row}">"#))
                    .unwrap()
                    .1
                    .split_once("</row>")
                    .unwrap()
                    .0
                    .to_owned()
            };
            let moved = |row: usize| {
                let to = row + 2;
                let cells = regex::Regex::new(&format!(r#"r="([A-Z]+){row}""#))
                    .unwrap()
                    .replace_all(&cells(row), format!(r#"r="${{1}}{to}""#))
                    .into_owned();
                format!(r#"<row r="{to}">{cells}</row>"#)
            };
            data.split_once("<sheetData>").unwrap().0.to_owned()
                + "<sheetData>"
                + rows
                + &moved(1)
                + &moved(2)
                + "</sheetData>"
                + data.split_once("</sheetData>").unwrap().1
        };
        let title = format!(r#"<row r="1">{}</row>"#, text("A1", "Account history"));
        let notes = sheet(&[(1, vec![text("A1", "Exported for my records")])], "");
        for (case, accepted) in [
            archive(data.replace("example", "password")),
            archive(data.replace("<v>210</v>", "<f>200+10</f><v>210</v>")),
            archive(data.replace("</sheetData>", r#"<row r="9" hidden="1"/></sheetData>"#)),
            build_xlsx(
                &[("Trades", "", data.clone()), ("Notes", "", notes)],
                &[],
                false,
            ),
            build_xlsx(
                &[("Trades", "", data.clone()), ("Empty", "", sheet(&[], ""))],
                &[],
                false,
            ),
            xlsx(&[("Trades", "", data.clone())], &[]),
            archive(titled(&title)),
        ]
        .into_iter()
        .enumerate()
        {
            std::fs::write(&path, accepted).unwrap();
            let preview = inbox::preview(&[path.clone().into(), csv_path.clone().into()]);
            let files = &preview["files"];
            assert_eq!(files[0]["status"], "ready", "case {case} {preview}");
            if case > 0 {
                assert_eq!(files[1]["duplicate_of"], 1, "case {case} {preview}");
            }
        }
        for (case, invalid) in [
            archive(data.replace(r#"<row r="2">"#, r#"<row r="2" hidden="1">"#)),
            archive(data.replace(
                "<sheetData>",
                r#"<cols><col min="2" max="2" hidden="1"/></cols><sheetData>"#,
            )),
            // A formula without its result, and one that failed.
            archive(data.replace("<v>210</v>", "<f>200+10</f>")),
            archive(data.replace("<v>210</v>", "<v>oops</v>")),
            archive(
                data.replace("<v>210</v>", "<v>0.000000000001</v>")
                    .replace("0.01000000001", "0.000000000001"),
            ),
            build_xlsx(
                &[
                    ("First", "", data.clone()),
                    ("Second", "hidden", data.clone()),
                ],
                &[],
                false,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            std::fs::write(&path, invalid).unwrap();
            let preview = inbox::preview(&[path.clone().into()]);
            assert_ne!(
                preview["files"][0]["status"], "ready",
                "case {case} {preview}"
            );
        }
    }
}

#[test]
fn calculation_distinguishes_empty_and_unread_grids() {
    let empty = sheet(&[], "");
    let unread = empty.replace(MAIN_NS, "urn:unsupported");
    let bytes = xlsx(&[("Empty", "", empty), ("Unread", "", unread)], &[]);
    let (_temp, path) = written("grids.xlsx", &bytes);
    assert_eq!(
        view::calculation(&path, &json!({"sheet":1}), Access::Full).unwrap(),
        json!({"rows":[]})
    );
    assert!(view::calculation(&path, &json!({"sheet":2}), Access::Full).is_err());
}

#[test]
fn calculation_selects_aligned_ranges_without_evaluating_other_cells() {
    let xml = sheet(
        &[
            (1, vec![text("A1", "Summary")]),
            (
                4,
                vec![
                    text("B4", "Units"),
                    text("C4", "Notes"),
                    text("D4", "Price"),
                ],
            ),
            (
                5,
                vec![
                    number("B5", "3", 0),
                    formula("C5", "IF(B5>0,\"\",1)", ""),
                    number("D5", "0.125", 0),
                ],
            ),
            (6, vec![number("B6", "2", 0)]),
        ],
        "",
    );
    let (_temp, path) = written("mixed.xlsx", &xlsx(&[("Sheet", "", xml)], &[]));
    let read =
        |ranges: Json| view::calculation(&path, &json!({"sheet":1,"ranges":ranges}), Access::Full);
    assert!(view::calculation(&path, &json!({"sheet":1}), Access::Full).is_err());
    assert_eq!(
        read(json!(["B4:B6", "D4:D6"])).unwrap()["rows"],
        json!([["Units", "Price"], ["3", "0.125"], ["2", ""]])
    );
    for bad in [
        json!(["B4:D6"]),
        json!(["B4:B5", "D4:D6"]),
        json!(["B4:B6", "B4:B6"]),
        json!(["A1:ZZ1"]),
        json!([]),
        json!(["bad"]),
        json!(null),
    ] {
        assert!(read(bad).is_err());
    }
}

#[test]
fn calculation_uses_complete_plain_tables_only() {
    let args = json!({"sheet":1});
    let (_temp, path) = written(
        "data.csv",
        b"time,amount\n2025-01-01T10:00:00Z,0.00000000001\n",
    );
    assert_eq!(
        view::calculation(&path, &args, Access::Full).unwrap(),
        json!({"rows":[["time","amount"],["2025-01-01T10:00:00Z","0.00000000001"]]})
    );
    assert!(view::calculation(&path, &args, Access::Restricted).is_err());
    let (_temp, path) = written("evidence.xlsx", &evidence_workbook());
    // Formulas and hyperlinks contribute only cached display values.
    let values = view::calculation(&path, &args, Access::Full).unwrap();
    assert_eq!(values["rows"][2][4], "Rechnung 1");
    assert_eq!(values["rows"][6][2], "434.5");
    assert!(!values.to_string().contains("TOPSECRET"));
    assert!(view::calculation(&path, &json!({"sheet":3}), Access::Full).is_err());
    let large = format!("a,b\n{}", "foo,1\n".repeat(1001));
    let (_temp, path) = written("data.csv", large.as_bytes());
    assert_eq!(
        view::calculation(&path, &args, Access::Full).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        1002
    );
    for bytes in [
        format!("a,b\n{},1\n", "x".repeat(501)),
        format!("a,b\n{},1\n", "1,".repeat(64)),
    ] {
        let (_temp, path) = written("data.csv", bytes.as_bytes());
        assert!(view::calculation(&path, &args, Access::Full).is_err());
    }
}

#[test]
fn uploaded_workbook_reads_and_saves_from_the_same_in_memory_bytes() {
    let rows = sheet(
        &[
            (1, vec![text("A1", "Payment")]),
            (2, vec![text("A2", "100.00")]),
        ],
        "",
    );
    let bytes = xlsx(&[("Reconciliation", "", rows)], &[]);
    let upload =
        crate::file_import::document::files::memory_snapshot("payment.xlsx", bytes.clone())
            .unwrap();
    let key = upload.key();
    assert!(!std::path::Path::new(key).exists());
    let workbook = Workbook::read(key).unwrap();
    assert_eq!(workbook.sheets[0].cell(2, 1).unwrap().text, "100.00");
    assert!(can_keep(key, &bytes));
    assert!(!can_keep(key, b"changed"));
}
