//! Read-only previews of Kassiber's saved CSV and XLSX reports. Decode
//! stored text and cached cell values. Never evaluate formulas, open links,
//! extract files to disk, or pass numeric text through floating point.
use bitcoin::hashes::{Hash, sha256};
use roxmltree::{Document, Node, ParsingOptions};
use std::io::{Cursor, Read};
use std::sync::Arc;
use zip::ZipArchive;

const MAX_COLUMNS: usize = 256;
const MAX_ROWS: usize = 100_000;
const MAX_CELLS: usize = 500_000;
const MAX_TEXT: usize = 24 * 1024 * 1024;
const MAX_FIELD: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct Sheet {
    pub name: String,
    pub source: Option<Arc<Vec<u8>>>,
    pub frozen_header: bool,
    pub rows: Vec<Vec<String>>,
    pub widths: Vec<usize>,
    pub(super) appearance: Vec<Vec<Appearance>>,
    pub formulas: std::collections::HashMap<(usize, usize), String>,
}
pub(crate) struct Table {
    pub sheets: Vec<Arc<Sheet>>,
    pub selected: usize,
    pub csv: bool,
    pub id: u64,
    pub scroll: Vec<[f32; 2]>,

    pub selection: Option<super::grid::Selection>,
    pub zoom: i32,
}

struct Budget {
    xml: usize,
    cells: usize,
    text: usize,
}

impl Sheet {
    fn push(&mut self, row: Vec<String>, budget: &mut Budget) -> Option<()> {
        if row.len() > MAX_COLUMNS || self.rows.len() >= MAX_ROWS {
            return None;
        }
        budget.cells = budget.cells.checked_sub(row.len().max(1))?;
        self.widths.resize(self.widths.len().max(row.len()), 0);
        for (column, (width, cell)) in self.widths.iter_mut().zip(&row).enumerate() {
            if cell.len() > MAX_FIELD || cell.contains('\0') {
                return None;
            }
            budget.text = budget.text.checked_sub(cell.len())?;
            let length = if self.formulas.get(&(self.rows.len(), column)) == Some(cell) {
                2 // The interactive grid shows ƒx and puts the expression in the formula bar.
            } else {
                cell.chars().take(40).count()
            };
            *width = (*width).max(length);
        }
        self.rows.push(row);
        Some(())
    }
}

// Use the same dialect, record boundaries and legacy encodings as the
// workbook reader. The original bytes accompany ranges sent to chat.
#[path = "../../../../wallets/src/file_import/platform_csv/shared.rs"]
mod delimited;

fn word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn imported_sheet(bytes: &[u8], budget: &mut Budget) -> Option<Sheet> {
    let owned;
    let text = if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        std::str::from_utf8(rest).ok()?
    } else if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
        owned = delimited::utf16(&bytes[2..], bytes[0] == 0xff)?;
        &owned
    } else if let Ok(utf8) = std::str::from_utf8(bytes) {
        utf8
    } else {
        owned = delimited::windows_1252(bytes);
        &owned
    };
    if text.starts_with('\u{feff}') || text.contains('\0') {
        return None;
    }
    let mut sheet = Sheet::default();
    let (dialect, _) = delimited::sniff_decided(text);
    delimited::visit(
        text,
        dialect,
        true,
        MAX_COLUMNS,
        false,
        |row| {
            if !row.is_empty() && !sheet.widths.is_empty() && row.len() != sheet.widths.len() {
                return Err(());
            }
            sheet.push(row, budget).ok_or(())
        },
        |_| (),
    )
    .ok()?;
    (!sheet.widths.is_empty()).then_some(sheet)
}

// Generated report bundles have a fixed comma-delimited UTF-8 contract.
fn csv_sheet(mut bytes: &[u8], budget: &mut Budget) -> Option<Sheet> {
    use csv_core::ReadFieldResult;
    let mut sheet = Sheet::default();
    let mut input = csv_core::Reader::new();
    let mut field = vec![0; MAX_FIELD + 1];
    let mut used = 0;
    let mut row = vec![];
    loop {
        let (result, consumed, written) = input.read_field(bytes, &mut field[used..]);
        bytes = &bytes[consumed..];
        used += written;
        match result {
            ReadFieldResult::InputEmpty => continue,
            ReadFieldResult::OutputFull => return None,
            ReadFieldResult::End => break,
            ReadFieldResult::Field { record_end } => {
                if row.len() == MAX_COLUMNS {
                    return None;
                }
                row.push(std::str::from_utf8(&field[..used]).ok()?.to_owned());
                used = 0;
                if record_end {
                    if !sheet.rows.is_empty() && row.len() != sheet.widths.len() {
                        return None;
                    }
                    sheet.push(std::mem::take(&mut row), budget)?;
                }
            }
        }
    }
    (!sheet.rows.is_empty()).then_some(sheet)
}

fn xml(s: &str) -> Option<Document<'_>> {
    Document::parse_with_options(
        s,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
            ..Default::default()
        },
    )
    .ok()
}

fn member(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    budget: &mut Budget,
) -> Option<String> {
    let file = archive.by_name(name).ok()?;
    let size = usize::try_from(file.size()).ok()?;
    if file.encrypted()
        || !file.is_file()
        || file.is_symlink()
        || size > 24 * 1024 * 1024
        || file.size() > file.compressed_size().saturating_mul(200)
    {
        return None;
    }
    budget.xml = budget.xml.checked_sub(size)?;
    let mut text = String::new();
    file.take(size as u64 + 1).read_to_string(&mut text).ok()?;
    (text.len() == size).then_some(text)
}

fn rich_text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.has_tag_name("t"))
        .filter_map(|n| n.text())
        .collect()
}

// Only interpret number formats emitted by the Kassiber report writer.
// In particular an unstyled integer must never be guessed to be a date.
#[derive(Clone, Copy)]
enum Format {
    Plain,
    Date(fn(i32, u32, u32) -> String),
    Percent,
    Euro,
    Fixed(usize),
}

// Apply a workbook's display precision directly to the decimal text. Keep
// unsupported notation and sub-unit values visible instead of showing zero.
fn fixed(value: &str, digits: usize) -> Option<String> {
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if !whole
        .bytes()
        .chain(fraction.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = 10u128.pow(digits as u32);
    let mut units = whole.parse::<u128>().ok()?.checked_mul(scale)?;
    for (i, b) in fraction.bytes().take(digits).enumerate() {
        units = units.checked_add(u128::from(b - b'0') * 10u128.pow((digits - i - 1) as u32))?;
    }
    if fraction.as_bytes().get(digits).is_some_and(|b| *b >= b'5') {
        units = units.checked_add(1)?;
    }
    if units == 0 && fraction.bytes().any(|b| b != b'0') {
        return None;
    }
    let sign = if unsigned != value { "-" } else { "" };
    Some(format!(
        "{sign}{}.{:0digits$}",
        units / scale,
        units % scale
    ))
}

#[derive(Clone, Copy, Default)]
pub(super) struct Appearance {
    pub bold: bool,
    pub fill: Option<u32>,
    pub ink: Option<u32>,
}

struct Style {
    format: Format,
    appearance: Appearance,
}

fn rgb(n: Node<'_, '_>) -> Option<u32> {
    let v = n.attribute("rgb")?;
    matches!(v.len(), 6 | 8).then(|| u32::from_str_radix(v, 16).ok().map(|n| n & 0xFFFFFF))?
}

fn styles(source: &str) -> Option<Vec<Style>> {
    let doc = xml(source)?;
    let mut formats = std::collections::HashMap::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("numFmt")) {
        let kind = match node.attribute("formatCode")? {
            "dd mmm yyyy" => Format::Date(|y, m, d| {
                format!(
                    "{d:02} {} {y:04}",
                    [
                        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct",
                        "Nov", "Dec"
                    ][m as usize - 1]
                )
            }),
            "\"€\"#,##0.00" | "€#,##0.00" => Format::Euro,
            "0.00000000;[Red]-0.00000000" => Format::Fixed(8),
            "yyyy-mm-dd" => Format::Date(|y, m, d| format!("{y:04}-{m:02}-{d:02}")),
            "yyyy-mm" => Format::Date(|y, m, _| format!("{y:04}-{m:02}")),
            "dd.mm.yyyy" => Format::Date(|y, m, d| format!("{d:02}.{m:02}.{y:04}")),
            "mm.yyyy" => Format::Date(|y, m, _| format!("{m:02}.{y:04}")),
            "dd/mm/yyyy" => Format::Date(|y, m, d| format!("{d:02}/{m:02}/{y:04}")),
            "mm/yyyy" => Format::Date(|y, m, _| format!("{m:02}/{y:04}")),
            "yyyy/mm/dd" => Format::Date(|y, m, d| format!("{y:04}/{m:02}/{d:02}")),
            "yyyy/mm" => Format::Date(|y, m, _| format!("{y:04}/{m:02}")),
            "0.0\"%\"" => Format::Percent,
            "#,##0.00" | "0.00" => Format::Fixed(2),
            "#,##0.00000000" | "0.00000000" => Format::Fixed(8),
            _ => continue,
        };
        formats.insert(node.attribute("numFmtId")?, kind);
    }
    // Keep only inert solid colours and emphasis. Ignore external themes,
    // conditional expressions and workbook-provided font names.
    let mut fonts = Vec::new();
    let mut fills = Vec::new();
    for group in doc.root_element().children() {
        if group.has_tag_name("fonts") {
            for font in group.children().filter(|n| n.has_tag_name("font")) {
                let bold = font.children().any(|n| {
                    n.has_tag_name("b") && !matches!(n.attribute("val"), Some("0" | "false"))
                });
                let ink = font
                    .children()
                    .find(|n| n.has_tag_name("color"))
                    .and_then(rgb);
                fonts.push((bold, ink));
            }
        } else if group.has_tag_name("fills") {
            for fill in group.children().filter(|n| n.has_tag_name("fill")) {
                fills.push(
                    fill.children()
                        .find(|n| {
                            n.has_tag_name("patternFill")
                                && n.attribute("patternType") == Some("solid")
                        })
                        .and_then(|n| n.children().find(|c| c.has_tag_name("fgColor")))
                        .and_then(rgb),
                );
            }
        }
    }
    let xfs = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("cellXfs"))?;
    Some(
        xfs.children()
            .filter(|n| n.has_tag_name("xf"))
            .map(|xf| {
                let index = |name| xf.attribute(name).and_then(|s| s.parse::<usize>().ok());
                let (bold, ink) = index("fontId")
                    .and_then(|i| fonts.get(i))
                    .copied()
                    .unwrap_or_default();
                let fill = index("fillId")
                    .and_then(|i| fills.get(i))
                    .copied()
                    .flatten();
                Style {
                    format: xf
                        .attribute("numFmtId")
                        .and_then(|id| formats.get(id))
                        .copied()
                        .unwrap_or(Format::Plain),
                    appearance: Appearance { bold, fill, ink },
                }
            })
            .collect(),
    )
}

fn cell_value(cell: Node<'_, '_>, strings: &[String], formats: &[Style]) -> Option<String> {
    let value = cell
        .children()
        .find(|c| c.has_tag_name("v"))
        .and_then(|c| c.text());
    if value.is_none()
        && let Some(formula) = cell.children().find(|c| c.has_tag_name("f"))
    {
        return Some(format!("={}", formula.text()?));
    }
    let v = value.unwrap_or_default();
    match cell.attribute("t").unwrap_or("n") {
        "s" => strings.get(v.parse::<usize>().ok()?).cloned(),
        "inlineStr" => Some(rich_text(cell)),
        "b" => Some(
            match v {
                "1" => "TRUE",
                "0" => "FALSE",
                _ => return None,
            }
            .into(),
        ),
        "n" if !v.is_empty() => {
            let style = cell.attribute("s").unwrap_or("0").parse::<usize>().ok()?;
            match formats
                .get(style)
                .map(|s| s.format)
                .unwrap_or(Format::Plain)
            {
                Format::Plain => Some(v.into()),
                Format::Euro => Some(
                    fixed(v, 2)
                        .map(|amount| format!("€{amount}"))
                        .unwrap_or_else(|| v.into()),
                ),
                Format::Fixed(digits) => Some(fixed(v, digits).unwrap_or_else(|| v.into())),
                Format::Percent => Some(format!("{}%", fixed(v, 1).unwrap_or_else(|| v.into()))),
                Format::Date(render) => {
                    // Excel's 1900 calendar includes a fictitious leap day at 60.
                    // These formats display only the day. A decimal fraction
                    // represents the time of day and must never round up.
                    let day = match v.split_once('.') {
                        Some((day, time))
                            if !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit()) =>
                        {
                            day
                        }
                        _ => v,
                    };
                    let serial = day.parse::<i64>().ok()?;
                    if !(1..=2_958_465).contains(&serial) || serial == 60 {
                        return None;
                    }
                    let (y, m, d) =
                        crate::ui::date_picker::civil(serial - 25569 + i64::from(serial < 60));
                    Some(render(y, m, d))
                }
            }
        }
        "n" | "str" | "e" | "d" => Some(v.into()),
        _ => None,
    }
}

fn worksheet(
    name: &str,
    source: &str,
    strings: &[String],
    formats: &[Style],
    budget: &mut Budget,
) -> Option<Sheet> {
    let mut sheet = Sheet {
        name: name.into(),
        ..Default::default()
    };
    let doc = xml(source)?;
    sheet.frozen_header = doc.descendants().any(|n| {
        n.has_tag_name("pane")
            && n.attribute("ySplit") == Some("1")
            && n.attribute("state") == Some("frozen")
    });
    let data = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("sheetData"))?;
    for row in data.children().filter(|n| n.has_tag_name("row")) {
        let index = row.attribute("r")?.parse::<usize>().ok()?;
        if index <= sheet.rows.len() || index > MAX_ROWS {
            return None;
        }
        while sheet.rows.len() + 1 < index {
            sheet.push(vec![], budget)?;
        }
        let mut cells = vec![];
        let mut appearance = vec![];
        for cell in row.children().filter(|n| n.has_tag_name("c")) {
            let at = cell.attribute("r")?;
            let (letters, number) = at.split_at(at.find(|c: char| c.is_ascii_digit())?);
            if number.parse::<usize>().ok()? != index {
                return None;
            }
            let mut column = 0;
            for b in letters.bytes() {
                if !b.is_ascii_uppercase() {
                    return None;
                }
                column = column * 26 + usize::from(b - b'A' + 1);
                if column > MAX_COLUMNS {
                    return None;
                }
            }
            if column <= cells.len() {
                return None;
            }
            cells.resize(column - 1, String::new());
            if let Some(style) = cell
                .attribute("s")
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| formats.get(i))
            {
                appearance.resize(column - 1, Appearance::default());
                appearance.push(style.appearance);
            }
            if let Some(source) = cell
                .children()
                .find(|c| c.has_tag_name("f"))
                .and_then(|n| n.text())
            {
                if source.len() > MAX_FIELD {
                    return None;
                }
                budget.text = budget.text.checked_sub(source.len())?;
                sheet
                    .formulas
                    .insert((index - 1, cells.len()), format!("={source}"));
            }
            cells.push(cell_value(cell, strings, formats)?);
        }
        sheet.push(cells, budget)?;
        sheet.appearance.resize_with(index - 1, Vec::new);
        sheet.appearance.push(appearance);
    }
    Some(sheet)
}

fn workbook(bytes: &[u8], budget: &mut Budget) -> Option<Vec<Arc<Sheet>>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    if archive.len() > 4096 {
        return None;
    }
    archive.validate_header_consistency().ok()?;
    let manifest = member(&mut archive, "xl/workbook.xml", budget)?;
    let links = member(&mut archive, "xl/_rels/workbook.xml.rels", budget)?;
    let workbook = xml(&manifest)?;
    let rels = xml(&links)?;
    if workbook.descendants().any(|n| {
        n.has_tag_name("workbookPr") && matches!(n.attribute("date1904"), Some("true" | "1"))
    }) {
        return None;
    }
    let formats = if archive.index_for_name("xl/styles.xml").is_some() {
        styles(&member(&mut archive, "xl/styles.xml", budget)?)?
    } else {
        vec![]
    };
    let mut strings = Vec::new();
    if archive.index_for_name("xl/sharedStrings.xml").is_some() {
        let shared = member(&mut archive, "xl/sharedStrings.xml", budget)?;
        for node in xml(&shared)?
            .root_element()
            .children()
            .filter(|n| n.has_tag_name("si"))
        {
            let s = rich_text(node);
            if s.len() > MAX_FIELD || strings.len() >= MAX_CELLS {
                return None;
            }
            strings.push(s);
        }
    }
    let mut sheets = vec![];
    for sheet in workbook.descendants().filter(|n| n.has_tag_name("sheet")) {
        if sheet.attribute("state").is_some_and(|s| s != "visible") {
            // Add to chat stages the entire workbook, including hidden sheets.
            return None;
        }
        let name = sheet.attribute("name")?;
        if sheets.len() >= 64 || name.len() > 256 {
            return None;
        }
        let id = sheet.attribute((
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
            "id",
        ))?;
        let rel = rels
            .root_element()
            .children()
            .find(|n| n.has_tag_name("Relationship") && n.attribute("Id") == Some(id))?;
        if rel
            .attribute("TargetMode")
            .is_some_and(|mode| mode != "Internal")
        {
            return None;
        }
        let target = rel.attribute("Target")?;
        let target = target.strip_prefix("/xl/").unwrap_or(target);
        let file = target
            .strip_prefix("worksheets/")?
            .strip_prefix("sheet")?
            .strip_suffix(".xml")?;
        if file.is_empty() || !file.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let data = member(&mut archive, &format!("xl/{target}"), budget)?;
        sheets.push(Arc::new(worksheet(
            name, &data, &strings, &formats, budget,
        )?));
    }
    (!sheets.is_empty()).then_some(sheets)
}

fn collection(sheets: Vec<Arc<Sheet>>, csv: bool) -> Option<Table> {
    if sheets.is_empty() {
        return None;
    }
    Some(Table {
        id: super::next_jump(),
        scroll: vec![[0.; 2]; sheets.len()],

        selection: None,
        zoom: 100,
        sheets,
        selected: 0,
        csv,
    })
}

pub(super) fn bundle(
    manifest: &[u8],
    mut file: impl FnMut(&str) -> Option<Arc<Vec<u8>>>,
) -> Option<Table> {
    if manifest.len() > 512 * 1024 {
        return None;
    }
    let manifest: serde_json::Value = serde_json::from_slice(manifest).ok()?;
    if manifest["schema"] != "kassiber.report/1" {
        return None;
    }
    let files = manifest["files"].as_array()?;
    if files.len() > 64 {
        return None;
    }
    let mut budget = Budget {
        xml: 0,
        cells: MAX_CELLS,
        text: MAX_TEXT,
    };
    let mut remaining = 32usize * 1024 * 1024;
    let mut sheets = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for entry in files {
        let name = entry["name"].as_str()?;
        let stem = name.strip_suffix(".csv")?;
        if stem.is_empty()
            || stem.len() > 128
            || !stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || !seen.insert(name)
        {
            return None;
        }
        let data = file(name)?;
        remaining = remaining.checked_sub(data.len())?;
        // A directory can change between pinned reads. Never combine members
        // from different exports, or attach a substituted CSV to the draft.
        if entry["sha256"] != sha256::Hash::hash(&data).to_string() {
            return None;
        }
        let mut sheet = csv_sheet(&data, &mut budget)?;
        sheet.name = name.into();
        sheet.source = Some(data);
        sheets.push(Arc::new(sheet));
    }
    collection(sheets, true)
}

pub(super) fn zip_bundle(bytes: &[u8]) -> Option<Table> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    if archive.len() > 128 {
        return None;
    }
    archive.validate_header_consistency().ok()?;
    let mut budget = Budget {
        xml: 32 * 1024 * 1024,
        cells: 0,
        text: 0,
    };
    let manifest = member(&mut archive, "manifest.json", &mut budget)?;
    bundle(manifest.as_bytes(), |name| {
        Some(Arc::new(
            member(&mut archive, name, &mut budget)?.into_bytes(),
        ))
    })
}

pub(crate) fn read(bytes: &[u8], csv: bool) -> Option<Table> {
    let mut budget = Budget {
        xml: 48 * 1024 * 1024,
        cells: MAX_CELLS,
        text: MAX_TEXT,
    };
    let sheets = if csv {
        vec![Arc::new(imported_sheet(bytes, &mut budget)?)]
    } else {
        workbook(bytes, &mut budget)?
    };
    collection(sheets, csv)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_csv_values_and_inert_links() {
        let t = read(
            b"Amount,Note\r\n0.00000000001,\"A,B\nC\"\r\n=1+1,https://example.invalid",
            true,
        )
        .unwrap();
        assert_eq!(t.sheets[0].rows[1], ["0.00000000001", "A,B\nC"]);
        assert_eq!(t.sheets[0].rows[2][0], "=1+1");
        assert!(read(&vec![b','; MAX_COLUMNS], true).is_none());
        assert!(read(&vec![b'x'; MAX_FIELD + 1], true).is_none());
        assert!(read(b"one,two\ninvalid", true).is_none());
        let t = read(b"\xef\xbb\xbfamount,note\n1,", true).unwrap();
        assert_eq!(t.sheets[0].rows[0], ["amount", "note"]);
        assert_eq!(t.sheets[0].rows[1], ["1", ""]);
    }

    #[test]
    fn imported_csv_matches_workbook_coordinates_and_encoding() {
        let t = read(b"date;amount\r\n\r\n2026-04-04;1250\r\n", true).unwrap();
        assert!(t.sheets[0].rows[1].is_empty());
        assert_eq!(t.sheets[0].rows[2], ["2026-04-04", "1250"]);
        let t = read(b"Name;Betrag\n\"M\xfcller; A\";\x80 1,50", true).unwrap();
        assert_eq!(t.sheets[0].rows[1], ["Müller; A", "€ 1,50"]);
        let bytes: Vec<u8> = "\u{feff}date\tamount\n2026-04-04\t1250"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let t = read(&bytes, true).unwrap();
        assert_eq!(t.sheets[0].rows[1], ["2026-04-04", "1250"]);
        assert!(read(b"\xff\xfeA", true).is_none());
        assert!(read(b"\xef\xbb\xbf\xff", true).is_none());
    }

    #[test]
    fn fractional_serials_keep_the_displayed_day() {
        let formats = styles(
            r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="dd mmm yyyy"/></numFmts>
                <cellXfs><xf numFmtId="164"/></cellXfs></styleSheet>"#,
        )
        .unwrap();
        let source = r#"<worksheet><sheetData><row r="1">
            <c r="A1"><v>45664.0</v></c><c r="B1"><v>45664.5</v></c>
            <c r="C1"><v>45664.999999999999999999</v></c>
        </row></sheetData></worksheet>"#;
        let mut budget = Budget {
            xml: 0,
            cells: 3,
            text: 100,
        };
        let sheet = worksheet("dates", source, &[], &formats, &mut budget).unwrap();
        assert_eq!(sheet.rows[0], ["07 Jan 2025"; 3]);
    }

    #[test]
    fn worksheet_dates_follow_the_workbook_language() {
        for (day, month, expected) in [
            ("yyyy-mm-dd", "yyyy-mm", ["2025-01-07", "2025-01"]),
            ("dd.mm.yyyy", "mm.yyyy", ["07.01.2025", "01.2025"]),
            ("dd/mm/yyyy", "mm/yyyy", ["07/01/2025", "01/2025"]),
            ("yyyy/mm/dd", "yyyy/mm", ["2025/01/07", "2025/01"]),
        ] {
            let formats = styles(&format!(
                r#"<styleSheet><numFmts>
                <numFmt numFmtId="164" formatCode="{day}"/>
                <numFmt numFmtId="165" formatCode="{month}"/>
            </numFmts><cellXfs><xf numFmtId="164"/><xf numFmtId="165"/></cellXfs></styleSheet>"#
            ))
            .unwrap();
            let source = r#"<worksheet><sheetData><row r="1">
                <c r="A1"><v>45664</v></c><c r="B1" s="1"><v>45664</v></c>
            </row></sheetData></worksheet>"#;
            let mut budget = Budget {
                xml: 0,
                cells: 2,
                text: 100,
            };
            let sheet = worksheet("dates", source, &[], &formats, &mut budget).unwrap();
            assert_eq!(sheet.rows[0], expected);
        }
    }

    #[test]
    fn dates_and_percentages_follow_report_styles() {
        let formats = styles(
            r#"<styleSheet><numFmts>
            <numFmt numFmtId="164" formatCode="dd.mm.yyyy"/>
            <numFmt numFmtId="165" formatCode="yyyy-mm"/>
            <numFmt numFmtId="166" formatCode="0.0&quot;%&quot;"/>
        </numFmts><cellXfs><xf numFmtId="0"/><xf numFmtId="164"/>
        <xf numFmtId="165"/><xf numFmtId="166"/></cellXfs></styleSheet>"#,
        )
        .unwrap();
        let source = r#"<worksheet><sheetData><row r="1">
            <c r="A1"><v>45664</v></c><c r="B1" s="1"><v>45664</v></c>
            <c r="C1" s="2"><v>45664</v></c><c r="D1" s="3"><v>12.50</v></c>
        </row></sheetData></worksheet>"#;
        let mut budget = Budget {
            xml: 0,
            cells: 4,
            text: 100,
        };
        let sheet = worksheet("dates", source, &[], &formats, &mut budget).unwrap();
        assert_eq!(sheet.rows[0], ["45664", "07.01.2025", "2025-01", "12.5%"]);
        assert_eq!(fixed("94.09999999999999", 2).unwrap(), "94.10");
        assert_eq!(fixed("0.008683690000000001", 8).unwrap(), "0.00868369");
        assert_eq!(fixed("-9.995", 2).unwrap(), "-10.00");
        assert!(fixed("0.00000000001", 8).is_none());
    }

    #[test]
    fn bundle_only_reads_listed_csv_members_and_checks_their_bytes() {
        use std::io::Write;
        let data = b"amount\n0.00000000001\n";
        let listing = |name: &str| {
            serde_json::json!({
                "schema":"kassiber.report/1",
                "files":[{"name":name,"sha256":sha256::Hash::hash(data).to_string()}]
            })
            .to_string()
        };
        for bad in [
            "../other.csv",
            "sub/file.csv",
            "C:other.csv",
            "file.xlsx",
            "a.csv.csv",
        ] {
            assert!(bundle(listing(bad).as_bytes(), |_| panic!("unexpected read")).is_none());
        }
        let manifest = listing("summary.csv");
        assert!(bundle(manifest.as_bytes(), |_| Some(Arc::new(b"changed".to_vec()))).is_none());
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in [
            ("manifest.json", manifest.as_bytes()),
            ("summary.csv", data.as_slice()),
        ] {
            archive
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(bytes).unwrap();
        }
        let bytes = archive.finish().unwrap().into_inner();
        let table = zip_bundle(&bytes).unwrap();
        assert_eq!(table.sheets[0].name, "summary.csv");
        assert_eq!(table.sheets[0].source.as_ref().unwrap().as_slice(), data);
        assert_eq!(table.sheets[0].rows[1], ["0.00000000001"]);
    }
    #[test]
    fn kassiber_workbook_preserves_tabs_and_empty_cells() {
        let t = read(&kassiber_test_support::xlsx::journal_workbook(), false).unwrap();
        assert_eq!(t.sheets.len(), 3);
        assert_eq!(t.sheets[1].name, "Buchungen");
        assert_eq!(t.sheets[1].rows[5], ["Zwischensumme", "", "0.03"]);
        assert!(read(b"bad zip", false).is_none());
    }
    #[test]
    fn uncached_formula_has_a_compact_marker_and_retains_the_original_expression() {
        let mut b = Budget {
            xml: 0,
            cells: 4,
            text: 200,
        };
        let source = r#"<worksheet><sheetData><row r="1"><c r="A1"><f>SUM(B1:C1)</f><v/></c><c r="B1"><f>1+2</f><v>3</v></c></row></sheetData></worksheet>"#;
        let s = worksheet("Sheet", source, &[], &[], &mut b).unwrap();
        assert_eq!(s.formulas[&(0, 0)], "=SUM(B1:C1)");
        assert_eq!(s.formulas[&(0, 1)], "=1+2");
        assert_eq!(s.rows[0], ["=SUM(B1:C1)", "3"]);
        assert_eq!(s.widths, [2, 1]);
    }

    #[test]
    fn only_cached_formula_values_and_bounded_coordinates() {
        let mut b = Budget {
            xml: 0,
            cells: 10,
            text: 100,
        };
        let s = r#"<worksheet><sheetData><row r="2"><c r="B2"><f>WEBSERVICE("https://example.invalid")</f><v>42.0300</v></c></row></sheetData></worksheet>"#;
        assert_eq!(
            worksheet("sheet", s, &[], &[], &mut b).unwrap().rows[1][1],
            "42.0300"
        );
        assert!(worksheet("sheet", &s.replace("B2", "XFD2"), &[], &[], &mut b).is_none());
        assert!(xml("<!DOCTYPE x [<!ENTITY x 'test'>]><x>&x;</x>").is_none());
    }
}
