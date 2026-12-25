//! Check primary summary fields, never a hidden "proof" sheet, formula
//! result, or a duplicate member. No workbook code is executed.
use super::{amount, currency, Json, Lang, Result, Totals, BAD, LABELS, RENDER};
use roxmltree::{Document, Node, ParsingOptions};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

type Members = Vec<(String, Vec<u8>)>;

// The spreadsheet and the CSV store more digits than the report prints, and
// not equally many. Read them the way it prints them.
fn agrees(input: &str, expected: &super::Decimal) -> Result<bool> {
    let shown = amount(input).map_err(|_| RENDER)?;
    let shown = Totals::printed(&shown, Lang::En)?;
    let fits = Totals::printed(expected, Lang::En)?;
    Ok(shown.iter().any(|text| fits.contains(text)))
}

pub(super) fn check(bytes: &[u8], totals: &Totals, lang: Lang, country: &str) -> Result<Json> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| RENDER)?;
    if archive.len() > 1024 {
        return Err(RENDER);
    }
    // The writer stamps all members with the exporting OS, which may
    // differ from the verifier's. Only replay the two native variants.
    let system = archive.by_index(0).map_err(|_| RENDER)?.system();
    if !matches!(system, zip::System::Dos | zip::System::Unix) {
        return Err(RENDER);
    }
    let mut left = 32 * 1024 * 1024u64;
    let mut members = Members::new();
    for i in 0..archive.len() {
        let f = archive.by_index(i).map_err(|_| RENDER)?;
        let name = f.name().map_err(|_| RENDER)?.into_owned();
        if name.len() > 256
            || !name.is_ascii()
            || name.contains(['\\', '\0'])
            || name.split('/').any(|p| matches!(p, "" | "." | ".."))
            || f.size() > left
            || members.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name))
        {
            return Err(RENDER);
        }
        let mut data = vec![];
        f.take(left + 1)
            .read_to_end(&mut data)
            .map_err(|_| RENDER)?;
        left = left.checked_sub(data.len() as u64).ok_or(RENDER)?;
        members.push((name, data));
    }
    // Require one canonical interpretation, including local headers, member
    // order, central directory, CRCs and the end of the archive.
    if kassiber_xlsx::archive_for_system(&members, system).map_err(|_| RENDER)? != bytes {
        return Err(RENDER);
    }
    let file = |name: &str| {
        members
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, b)| b.as_slice())
            .ok_or(RENDER)
    };
    if file("summary.csv").is_ok() {
        let manifest: Json = serde_json::from_slice(file("manifest.json")?).map_err(|_| RENDER)?;
        let listing = manifest["files"].as_array().ok_or(RENDER)?;
        if manifest["country"] != country || manifest.get("draft").is_some() {
            return Err(BAD);
        }
        if manifest["schema"] != "kassiber.report/1"
            || manifest["report"] != "full"
            || listing.len() + 1 != members.len()
            || listing[0]["name"] != "summary.csv"
        {
            return Err(RENDER);
        }
        for (entry, (name, data)) in listing.iter().zip(&members) {
            if !name.ends_with(".csv")
                || entry["name"] != *name
                || entry["sha256"] != format!("{:x}", Sha256::digest(data))
            {
                return Err(RENDER);
            }
        }
        check_csv(
            file("summary.csv")?,
            totals,
            lang,
            manifest["fiat_currency"].as_str().ok_or(RENDER)?,
        )?;
        Ok(serde_json::json!({"table":"summary.csv","unit_label":manifest["fiat_currency"]}))
    } else {
        let xml = |name: &str| {
            Document::parse_with_options(
                std::str::from_utf8(file(name)?).map_err(|_| RENDER)?,
                ParsingOptions {
                    nodes_limit: 250_000,
                    allow_dtd: false,
                    ..Default::default()
                },
            )
            .map_err(|_| RENDER)
        };
        let book = xml("xl/workbook.xml")?;
        let rels = xml("xl/_rels/workbook.xml.rels")?;
        let refs = xml("xl/sharedStrings.xml")?;
        let sheet = xml("xl/worksheets/sheet1.xml")?;
        let sheets = child(book.root_element(), "sheets")?;
        let first = sheets.first_element_child().ok_or(RENDER)?;
        if first.attribute("name") != Some("summary")
            || first.has_attribute("state")
            || first.attribute((
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                "id",
            )) != Some("rId1")
            || sheets
                .children()
                .filter(|n| {
                    n.attribute("name")
                        .is_some_and(|s| s.eq_ignore_ascii_case("summary"))
                })
                .count()
                != 1
        {
            return Err(RENDER);
        }
        let mut targets = rels
            .root_element()
            .children()
            .filter(|n| n.attribute("Id") == Some("rId1"));
        let target = targets.next().ok_or(RENDER)?;
        if targets.next().is_some()
            || target.attribute("Target") != Some("worksheets/sheet1.xml")
            || target.has_attribute("TargetMode")
        {
            return Err(RENDER);
        }
        check_sheet(&refs, &sheet, lang, totals)
    }
}

fn check_csv(bytes: &[u8], totals: &Totals, lang: Lang, unit: &str) -> Result<()> {
    let mut csv = csv::Reader::from_reader(bytes);
    if unit.len() != 3
        || !unit.bytes().all(|b| b.is_ascii_uppercase())
        || !csv
            .headers()
            .map_err(|_| RENDER)?
            .iter()
            .eq(["section", "key", "value", "unit"])
    {
        return Err(RENDER);
    }
    let mut found = [false; 3];
    let mut method = false;
    for row in csv.records() {
        let row = row.map_err(|_| RENDER)?;
        if (&row[0], &row[1]) == ("scope", "method") {
            if method {
                return Err(RENDER);
            }
            if !totals.used(&row[2], lang) {
                return Err(BAD);
            }
            method = true;
        }
        if let Some(i) = ["realized_proceeds", "realized_cost_basis", "realized_gain"]
            .iter()
            .position(|k| *k == &row[1])
        {
            if found[i] || &row[0] != "summary" || &row[3] != unit {
                return Err(RENDER);
            }
            if !agrees(&row[2], &totals.sums[i])? {
                return Err(BAD);
            }
            found[i] = true;
        }
    }
    if found != [true; 3] || !method {
        return Err(RENDER);
    }
    Ok(())
}

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Result<Node<'a, 'b>> {
    let mut children = n.children().filter(|c| c.has_tag_name(name));
    let c = children.next().ok_or(RENDER)?;
    if children.next().is_some() {
        return Err(RENDER);
    }
    Ok(c)
}
fn cell<'a, 'b>(n: Node<'a, 'b>) -> Result<&'a str> {
    if n.children().filter(Node::is_element).count() != 1 {
        return Err(RENDER);
    }
    let value = child(n, "v")?;
    if value.children().count() != 1 {
        return Err(RENDER);
    }
    value.text().ok_or(RENDER)
}

/// The text of a cell that names an entry of the shared strings.
fn shared<'a>(strings: &[Node<'a, '_>], label: Node<'_, '_>) -> Result<&'a str> {
    let i = cell(label)?.parse::<usize>().map_err(|_| RENDER)?;
    let entry = *strings.get(i).ok_or(RENDER)?;
    if !label.has_tag_name("c")
        || !entry.has_tag_name("si")
        || entry.children().filter(Node::is_element).count() != 1
    {
        return Err(RENDER);
    }
    let text = child(entry, "t")?;
    if text.children().count() > 1 {
        return Err(RENDER);
    }
    Ok(text.text().unwrap_or(""))
}

fn check_sheet(
    refs: &Document<'_>,
    sheet: &Document<'_>,
    lang: Lang,
    totals: &Totals,
) -> Result<Json> {
    let strings = refs
        .root_element()
        .children()
        .filter(Node::is_element)
        .collect::<Vec<_>>();
    let mut locations = [0; 3];
    let mut method = false;
    let mut unit = None;
    let mut previous = 0;
    for row in child(sheet.root_element(), "sheetData")?
        .children()
        .filter(Node::is_element)
    {
        let number = row
            .attribute("r")
            .ok_or(RENDER)?
            .parse::<u32>()
            .map_err(|_| RENDER)?;
        if number <= previous || row.has_attribute("hidden") {
            return Err(RENDER);
        }
        previous = number;
        let mut cells = row.children().filter(Node::is_element);
        let Some(label) = cells.next() else { continue };
        if label.attribute("r") != Some(format!("A{number}").as_str())
            || label.attribute("t") != Some("s")
        {
            return Err(RENDER);
        }
        let name = shared(&strings, label)?;
        // The scope comes first. Later sections may explain the method.
        if name == lang.t("scope.method") && !method {
            let v = cells.next().ok_or(RENDER)?;
            if cells.next().is_some()
                || v.attribute("r") != Some(format!("B{number}").as_str())
                || v.attribute("t") != Some("s")
            {
                return Err(RENDER);
            }
            if !totals.used(shared(&strings, v)?, lang) {
                return Err(BAD);
            }
            method = true;
            continue;
        }
        let Ok(currency) = currency(name) else {
            continue;
        };
        if let Some(index) = LABELS
            .iter()
            .position(|key| lang.tf(key, &[("fiat", &currency)]) == name)
        {
            let v = cells.next().ok_or(RENDER)?;
            if cells.next().is_some()
                || locations[index] != 0
                || !v.has_tag_name("c")
                || unit.as_ref().is_some_and(|old| old != &currency)
                || v.attribute("r") != Some(format!("B{number}").as_str())
                || v.has_attribute("t")
            {
                return Err(RENDER);
            }
            if !agrees(cell(v)?, &totals.sums[index])? {
                return Err(BAD);
            }
            unit = Some(currency);
            locations[index] = number;
        }
    }
    if !method
        || locations[0] == 0
        || locations
            .windows(2)
            .any(|p| p[0].checked_add(1) != Some(p[1]))
    {
        return Err(RENDER);
    }
    Ok(
        serde_json::json!({"table":"xl/worksheets/sheet1.xml","cells":locations.map(|r|format!("B{r}")),"unit_label":unit}),
    )
}
