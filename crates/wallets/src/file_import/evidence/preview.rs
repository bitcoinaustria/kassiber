//! A window onto the original, in memory. An import position is an order
//! among *insertions*, never a CSV record number.
use super::*;
use std::collections::BTreeSet;

const PAGE: usize = 9;
type Table = Vec<(usize, Vec<String>)>;
fn table(bytes: &[u8], format: Format, item: &Json) -> Result<Table, AppError> {
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(unavailable());
    }
    let mut rows = Vec::new();
    if bytes.starts_with(b"PK\x03\x04") {
        let book = workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".into())?;
        let mapped = format == Format::Ledger && item.get("sheet").is_some();
        let (sheet, header) = if mapped {
            let coordinate = |key: &str| {
                item[key]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(unavailable)
            };
            let sheet = book.sheet(coordinate("sheet")?).ok_or_else(unavailable)?;
            let header = coordinate("header_row")?;
            if header > 0 && !sheet.rows.contains_key(&header) {
                return Err(unavailable());
            }
            (sheet, header)
        } else {
            match inbox::detect::provider_sheet(&book) {
                Some((sheet, header, Some(reader))) if reader == format => (sheet, header),
                _ if book.sheets.len() == 1 || format == Format::Ledger => {
                    let mut visible = book
                        .sheets
                        .iter()
                        .filter(|s| !s.rows.is_empty() && s.state == workbook::SheetState::Visible);
                    let sheet = visible.next().ok_or_else(unavailable)?;
                    if visible.next().is_some() {
                        return Err(unavailable());
                    }
                    (sheet, 1)
                }
                _ => return Err(unavailable()),
            }
        };
        if sheet.state != workbook::SheetState::Visible
            || sheet.kind != workbook::SheetKind::Worksheet
        {
            return Err(unavailable());
        }
        if header == 0 {
            rows.push((0, Vec::new()));
        }
        let mut total = 0;
        for (&n, row) in sheet.rows.range(header..) {
            let width = row.keys().next_back().copied().unwrap_or_default();
            total += width;
            if width > inbox::MAX_COLUMNS
                || rows.len() >= inbox::MAX_ROWS + inbox::MAX_TITLE_ROWS
                || total > inbox::MAX_CELLS
            {
                return Err(unavailable());
            }
            let cells = (1..=width)
                .map(|i| {
                    row.get(&i).map_or_else(String::new, |c| {
                        c.iso.clone().unwrap_or_else(|| c.text.clone())
                    })
                })
                .collect();
            rows.push((n, cells));
        }
        if mapped {
            let width = rows
                .iter()
                .map(|(_, row)| row.len())
                .max()
                .unwrap_or_default();
            if let Some((_, names)) = rows.first_mut() {
                names.resize(width, String::new());
            }
            return Ok(rows);
        }
    } else {
        let (text, _) = workbook::decoded(bytes)?;
        if format == Format::Ledger {
            return table_match::original_rows(&text);
        }
        let mut body = text.as_str();
        if format == Format::Bitpanda {
            body = exchange_api::bitpanda::export::table(body).unwrap_or(body);
        }
        let mut ordinal = text[..text.len() - body.len()].lines().count();
        platform_csv::visit_inbox(body, None, |row| {
            ordinal += 1;
            if !row.is_empty() {
                rows.push((ordinal, row));
            }
            Ok(())
        })?;
    }
    let at = rows
        .iter()
        .take(21)
        .position(|(_, row)| {
            let names: BTreeSet<_> = row.iter().map(|s| river::column(s)).collect();
            signatures::all()
                .any(|(f, keys)| f == format && keys.iter().all(|k| names.contains(*k)))
        })
        .unwrap_or(0);
    rows.drain(..at);
    Ok(rows)
}

fn highlights(
    rows: &Table,
    format: Format,
    name: &str,
    facts: &(String, String, String),
    row_hash: Option<&str>,
) -> Vec<usize> {
    let Some((_, header)) = rows.first() else {
        return vec![];
    };
    if format == Format::Bitfinex {
        // The three Reports use independent number spaces.
        let kind = if header.iter().any(|h| h == "PAIR") {
            "trade"
        } else if header.iter().any(|h| h == "STARTED") {
            "movement"
        } else {
            "ledger"
        };
        if let (Some(at), Some(id)) = (
            header.iter().position(|h| h == "#"),
            facts.1.strip_prefix(&format!("bitfinex:{kind}:")),
        ) {
            let mut matching = rows
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(_, (_, cells))| cells.get(at).is_some_and(|s| s.trim() == id));
            if let Some((i, _)) = matching.next() {
                return if matching.next().is_none() {
                    vec![i]
                } else {
                    vec![]
                };
            }
        }
        return vec![];
    }
    let raw: Json = serde_json::from_str(&facts.0).unwrap_or_default();
    if let Format::History(source) = format {
        let mut prepared: Vec<_> = rows.iter().map(|(_, cells)| cells.clone()).collect();
        if history::prepare(source, Path::new(name), &mut prepared).is_err() {
            return vec![];
        }
        let hits: Vec<_> = prepared
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, r)| history::same_event(source, &prepared[0], r, &raw))
            .map(|(i, _)| i)
            .collect();
        if hits.len() == 1 {
            return hits;
        }
        return vec![];
    }
    if format == Format::Ledger {
        if let Some(mark) = raw[table_match::SOURCE_ROW].as_str() {
            let key = (rows[0].0 != 0)
                .then(|| table_match::header_key(header))
                .flatten();
            let mut matching =
                rows.iter().enumerate().skip(1).filter(|(_, (_, cells))| {
                    table_match::source_row(key.as_deref(), cells) == mark
                });
            return match (matching.next(), matching.next()) {
                (Some((i, _)), None) => vec![i],
                _ => vec![],
            };
        }
    }
    let names: Vec<_> = header.iter().map(|s| river::column(s)).collect();
    let mut hits = vec![];
    let mut exact = vec![];
    for (i, (_, cells)) in rows.iter().enumerate().skip(1) {
        if let Some(expected) = row_hash {
            let digest = row_digest(
                header
                    .iter()
                    .zip(cells)
                    .map(|(h, v)| (h.as_str(), v.as_str())),
            );
            if digest == expected {
                exact.push(i);
                continue;
            }
        }
        let by_id = names.iter().zip(cells).any(|(key, value)| {
            let id = value.trim();
            !id.is_empty()
                && matches!(
                    key.replace([' ', '_', '-'], "").as_str(),
                    "txid"
                        | "transactionid"
                        | "transactionhash"
                        | "txhash"
                        | "id"
                        | "tradeid"
                        | "orderid"
                        | "paymenthash"
                        | "hash"
                        | "externalid"
                        | "operationid"
                        | "reference"
                        | "transactionreference"
                )
                && (facts.1 == id
                    || facts.1.strip_suffix(id).is_some_and(|s| s.ends_with(':'))
                    || facts.2 == id)
        });
        let matches_raw = |raw: &Json| {
            let mut count = 0;
            let same = header.iter().zip(cells).all(|(key, v)| {
                if let Some(value) = raw[key.trim()].as_str() {
                    if !value.is_empty() {
                        count += 1;
                    }
                    value == v
                } else {
                    true
                }
            });
            same && count >= 3
        };
        if matches_raw(&raw) || (format == Format::Bisq && matches_raw(&raw["bisq_transaction"])) {
            exact.push(i);
        }
        if by_id {
            hits.push(i);
        }
    }
    if !exact.is_empty() {
        hits = exact;
    }
    if hits.len() != 1 {
        return vec![];
    }
    if format == Format::Kraken {
        let cell = |n: usize, k: &str| {
            names
                .iter()
                .position(|v| v == k)
                .and_then(|j| rows[n].1.get(j))
                .map_or("", String::as_str)
        };
        let id = cell(hits[0], "refid");
        let trade = |n| matches!(cell(n, "type"), "spend" | "receive" | "trade");
        if !id.is_empty() && trade(hits[0]) {
            return (1..rows.len())
                .filter(|&n| trade(n) && cell(n, "refid") == id)
                .collect();
        }
    }
    hits
}

fn clipped(s: &str) -> String {
    let mut out: String = s
        .chars()
        .take(160)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if out.len() < s.len() {
        out.push('…');
    }
    out
}

pub(in crate::file_import) fn wallet_page(
    bytes: &[u8],
    item: &Json,
    args: &Json,
) -> Result<Json, AppError> {
    let format = Format::from_source_format(item["format"].as_str().ok_or_else(unavailable)?)
        .ok_or_else(unavailable)?;
    let table = if format == Format::Bitfinex && bytes.starts_with(b"PK\x03\x04") {
        let archive = ledger::xlsx::unpack(bytes.to_vec()).map_err(|_| unavailable())?;
        let mut files = archive
            .into_iter()
            .filter(|(name, _)| name.to_ascii_lowercase().ends_with(".csv"))
            .collect::<Vec<_>>();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let member = args["member"].as_u64().unwrap_or_default() as usize;
        let (_, body) = files.get(member).ok_or_else(unavailable)?;
        // A report with just its headings is valid. Keep navigation to
        // sibling reports even when this member has no previewable rows.
        let mut page = match table(body, format, item) {
            Ok(rows) if rows.len() < 2 => json!({"empty":true}),
            Ok(rows) => page(&rows, &[], args)?,
            Err(_) => json!({"unavailable":true}),
        };
        page["members"] = json!(files.len());
        page["member"] = json!(member);
        return Ok(page);
    } else {
        table(bytes, format, item).map_err(|_| unavailable())?
    };
    page(&table, &[], args)
}

pub(in crate::file_import) fn show(
    bytes: &[u8],
    item: &Json,
    facts: &(String, String, String),
    args: &Json,
    row_hash: Option<&str>,
) -> Result<Json, AppError> {
    let format = Format::from_source_format(item["format"].as_str().ok_or_else(unavailable)?)
        .ok_or_else(unavailable)?;
    let table = if format == Format::Bitfinex && bytes.starts_with(b"PK\x03\x04") {
        let members = ledger::xlsx::unpack(bytes.to_vec()).map_err(|_| unavailable())?;
        let mut selected = None;
        for (name, body) in members {
            if !name.to_ascii_lowercase().ends_with(".csv") {
                continue;
            }
            let sheet = table(&body, format, item).map_err(|_| unavailable())?;
            if !highlights(&sheet, format, &name, facts, None).is_empty()
                && selected.replace(sheet).is_some()
            {
                return Err(unavailable());
            }
        }
        selected.ok_or_else(unavailable)?
    } else {
        table(bytes, format, item).map_err(|_| unavailable())?
    };
    if table.len() < 2 {
        return Err(unavailable());
    }
    let hits = highlights(
        &table,
        format,
        item["name"].as_str().unwrap_or_default(),
        facts,
        row_hash,
    );
    page(&table, &hits, args)
}

fn page(table: &Table, hits: &[usize], args: &Json) -> Result<Json, AppError> {
    if table.len() < 2 {
        return Err(unavailable());
    }
    let focus = hits.first().copied().unwrap_or(1);
    let last = table.len() - 1;
    let start = args["start"]
        .as_u64()
        .unwrap_or(focus.saturating_sub(3) as u64)
        .clamp(1, last.saturating_sub(PAGE - 1).max(1) as u64) as usize;
    let end = (start + PAGE).min(table.len());
    let cells = |row: &[String]| row.iter().map(|v| clipped(v)).collect::<Vec<_>>();
    let rows = (start..end)
        .map(|i| json!({"number":table[i].0,"hit":hits.contains(&i),"cells":cells(&table[i].1)}))
        .collect::<Vec<_>>();
    Ok(
        json!({"header":cells(&table[0].1),"rows":rows,"start":start,"end":end-1,"total":last,"focus":focus,"matched":hits.len(),"first":table[focus].0}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_bitfinex_report_keeps_the_other_members_accessible() {
        let zip = kassiber_xlsx::archive(&[
            ("a.csv".into(), b"#,AMOUNT,PAIR\n".to_vec()),
            ("b.csv".into(), b"#,AMOUNT,PAIR\n1,0.5,BTCUSD\n".to_vec()),
        ])
        .unwrap();
        let file = json!({"format":"bitfinex_csv"});
        let first = wallet_page(&zip, &file, &Json::Null).unwrap();
        assert_eq!(first, json!({"member":0,"members":2,"empty":true}));
        let next = wallet_page(&zip, &file, &json!({"member":1})).unwrap();
        assert_eq!(next["rows"][0]["cells"][2], "BTCUSD");
        assert!(wallet_page(&zip, &file, &json!({"member":2})).is_err());
    }

    #[test]
    fn mapped_sheets_never_guess_a_missing_selection_or_drop_a_headerless_row() {
        let book = kassiber_test_support::xlsx::workbook(&[
            ("Other", &[&["Summary"], &["Total"]]),
            ("Data", &[&["2025-01-03", "Deposit", "0.01"]]),
        ]);
        let mut item = json!({"format":"generic_ledger"});
        assert!(wallet_page(&book, &item, &Json::Null).is_err());
        for (sheet, header) in [(0, 0), (3, 0), (2, 4)] {
            item["sheet"] = json!(sheet);
            item["header_row"] = json!(header);
            assert!(wallet_page(&book, &item, &Json::Null).is_err());
        }
        item["header_row"] = json!(0);
        let page = wallet_page(&book, &item, &Json::Null).unwrap();
        assert_eq!(page["header"], json!(["", "", ""]));
        assert_eq!(page["rows"][0]["number"], 1);
        assert_eq!(page["rows"][0]["cells"][1], "Deposit");
    }

    #[test]
    fn custom_csv_keeps_the_first_booking_with_or_without_a_title_and_heading() {
        let file = json!({"format": "generic_ledger"});
        for (text, number, name) in [
            ("2025-01-03;Deposit;0,2;ETH\n", 1, ""),
            (
                "Overview\nDate;Type;Amount;Ticker\n2025-01-03;Deposit;0,2;ETH\n",
                3,
                "Date",
            ),
        ] {
            let page = wallet_page(text.as_bytes(), &file, &Json::Null).unwrap();
            assert_eq!(page["header"][0], name);
            assert_eq!(page["header"].as_array().unwrap().len(), 4);
            assert_eq!(page["rows"][0]["number"], number);
            assert_eq!(page["rows"][0]["cells"][2], "0,2");
            assert_eq!(page["total"], 1);
        }
    }

    #[test]
    fn native_pages_keep_record_numbers_and_refuse_ambiguous_ids() {
        let mut text = "txid,comment\r\n".to_owned();
        for n in 1..=25 {
            text.push_str(&format!("{n},\"line one\nline two\"\r\n"));
        }
        let facts = (String::new(), "17".to_owned(), String::new());
        let page = |s: &str, args: Json| {
            show(s.as_bytes(), &json!({"format":"csv"}), &facts, &args, None).unwrap()
        };
        let focused = page(&text, Json::Null);
        assert_eq!(focused["matched"], 1);
        assert_eq!(focused["rows"][3]["number"], 18);
        assert_eq!(focused["rows"][3]["hit"], true);
        assert_eq!(page(&text, json!({"start":1}))["rows"][0]["number"], 2);
        let file = json!({"format":"csv"});
        let browse = wallet_page(text.as_bytes(), &file, &json!({"start":10})).unwrap();
        assert_eq!(browse["total"], 25);
        assert_eq!(browse["matched"], 0);
        assert_eq!(browse["rows"][0]["number"], 11);
        assert_eq!(browse["rows"][8]["number"], 19);
        assert_eq!(browse["rows"][0]["cells"][1], "line one line two");
        assert!(browse["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["hit"] == false));
        text.push_str("17,another\r\n");
        assert_eq!(page(&text, Json::Null)["matched"], 0);
    }
    #[test]
    fn bitpanda_preamble_stays_out_of_the_page() {
        let file =
            include_bytes!("../../../../../docs/exchanges/samples/bitpanda/transactions.csv");
        let page = show(
            file,
            &json!({"format":"bitpanda_csv"}),
            &(String::new(), "bitpanda:Fsample-1".into(), String::new()),
            &Json::Null,
            None,
        )
        .unwrap();
        assert_eq!(page["first"], 7);
        assert_eq!(page["matched"], 1);
        assert!(!page.to_string().contains("example.org"));
    }
    #[test]
    fn bitfinex_reports_choose_the_correct_csv_by_kind_and_id() {
        let archive = kassiber_xlsx::archive(&[
            (
                "trades.csv".to_owned(),
                include_bytes!("../../../../../docs/exchanges/samples/bitfinex/trades.csv")
                    .to_vec(),
            ),
            (
                "movements.csv".to_owned(),
                include_bytes!("../../../../../docs/exchanges/samples/bitfinex/deposit.csv")
                    .to_vec(),
            ),
        ])
        .unwrap();
        assert!(safe_original(&archive));
        let page = show(
            &archive,
            &json!({"format":"bitfinex_csv"}),
            &(String::new(), "bitfinex:movement:301".into(), String::new()),
            &Json::Null,
            None,
        )
        .unwrap();
        assert_eq!(page["matched"], 1);
        assert_eq!(page["rows"][0]["cells"][0], "301");
        let file = json!({"format":"bitfinex_csv"});
        let page = wallet_page(&archive, &file, &Json::Null).unwrap();
        assert_eq!(page["members"], 2);
        assert_eq!(page["matched"], 0);
        let other = wallet_page(&archive, &file, &json!({"member":1})).unwrap();
        assert_ne!(other["header"], page["header"]);
        assert!(wallet_page(&archive, &file, &json!({"member":2})).is_err());
    }
    #[test]
    fn no_bearer_token_in_unused_columns_or_other_encodings() {
        let text = format!("date,id,notes\n2026-01-01,a,cashuB{}", "x".repeat(80));
        assert!(!safe_original(text.as_bytes()));
        let mut wide = vec![0xff, 0xfe];
        wide.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert!(!safe_original(&wide));
        assert!(safe_original(b"date,id,notes\n2026-01-01,a,cashuApp"));
    }
}
