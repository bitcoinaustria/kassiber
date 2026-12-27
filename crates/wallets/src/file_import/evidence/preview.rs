//! A window onto the original, in memory. An import position is an order
//! among *insertions*, never a CSV record number.
use super::*;
use std::collections::BTreeSet;

const PAGE: usize = 9;
type Table = Vec<(usize, Vec<String>)>;
fn table(bytes: &[u8], format: Format) -> Result<Table, AppError> {
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(unavailable());
    }
    let mut rows = Vec::new();
    if bytes.starts_with(b"PK\x03\x04") {
        let book = workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".into())?;
        let mut sheets = book
            .sheets
            .iter()
            .filter(|s| !s.rows.is_empty() && s.state == workbook::SheetState::Visible);
        let sheet = sheets.next().ok_or_else(unavailable)?;
        if sheets.next().is_some() {
            return Err(unavailable());
        }
        for (n, row) in &sheet.rows {
            let width = row.keys().next_back().copied().unwrap_or_default();
            if width > 256 || rows.len() > 50000 {
                return Err(unavailable());
            }
            let cells = (1..=width)
                .map(|i| {
                    row.get(&i).map_or_else(String::new, |c| {
                        c.iso.clone().unwrap_or_else(|| c.text.clone())
                    })
                })
                .collect();
            rows.push((*n, cells));
        }
    } else {
        let (text, _) = workbook::decoded(bytes)?;
        let mut body = text.as_str();
        if format == Format::Bitpanda {
            body = exchange_api::bitpanda::export::table(body).unwrap_or(body);
        }
        let mut ordinal = text[..text.len() - body.len()].lines().count();
        let mut cells = 0;
        platform_csv::visit_inbox(body, 256, None, |row| {
            ordinal += 1;
            cells += row.len();
            if cells > 2_000_000 || ordinal > 50021 {
                return Err(unavailable());
            }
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
            let sheet = table(&body, format).map_err(|_| unavailable())?;
            if !highlights(&sheet, format, &name, facts, None).is_empty()
                && selected.replace(sheet).is_some()
            {
                return Err(unavailable());
            }
        }
        selected.ok_or_else(unavailable)?
    } else {
        table(bytes, format).map_err(|_| unavailable())?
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
