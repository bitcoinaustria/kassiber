use super::super::exchange_api::bitpanda::export as bitpanda;
use super::*;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use workbook::keys;

fn unknown() -> Candidate {
    Candidate::new("unknown", "unsupported", "unknown")
}

/// Sparrow's own wallet file, recognized by its header or JSON field names.
/// Nothing in it is decoded: it may hold a seed. The owner exports the
/// descriptor in Sparrow instead.
pub(super) fn sparrow_wallet(path: &Path, bytes: &[u8]) -> bool {
    let has = |part: &[u8], within: usize| {
        bytes[..bytes.len().min(within)]
            .windows(part.len())
            .any(|w| w == part)
    };
    // Encrypted database; plain database (H2 is not Sparrow's alone, so its
    // file ending counts too); encrypted and plain files of older versions.
    bytes.starts_with(b"H2encrypt\n") && bytes.get(18..24) == Some(b"SPRW1\n")
        || bytes.starts_with(b"H:2,")
            && has(b"blockSize:", 256)
            && path.to_string_lossy().ends_with(".mv.db")
        || bytes.starts_with(b"U1BSVz") && !has(b",", 256)
        || bytes.trim_ascii_start().starts_with(b"{")
            && ["\"keystores\"", "\"scriptType\"", "\"policyType\""]
                .iter()
                .all(|key| has(key.as_bytes(), usize::MAX))
}

fn pattern(cell: &'static OnceLock<regex::Regex>, source: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(source).expect("static pattern"))
}

/// Material that can spend bitcoin: an extended private key (whole or cut
/// off), a WIF or BIP38 key, a Nostr secret key or a BIP39 word list. A note
/// that only says "password" or "seed" is no such material.
pub(in crate::file_import) fn signing_material(text: &str) -> bool {
    static FRAGMENT: OnceLock<regex::Regex> = OnceLock::new();
    keys::has_signing_material(text)
        || pattern(
            &FRAGMENT,
            r"[xyztuvYZUV]prv[1-9A-HJ-NP-Za-km-z]{20,}|\b6P[1-9A-HJ-NP-Za-km-z]{56}\b|\bnsec1[02-9ac-hj-np-z]{58}\b",
        )
        .is_match(text)
}

/// A JSON field that holds a secret, as a wallet database writes it. A field
/// holding nothing (`"xprv": null`, as a watch-only wallet writes it) is none.
fn secret_field(json: &str) -> bool {
    static EMPTY: OnceLock<regex::Regex> = OnceLock::new();
    static PRIVATE: OnceLock<regex::Regex> = OnceLock::new();
    let json = pattern(&EMPTY, r#""[^"\\]*"\s*:\s*(?:null|"")\s*([,}])"#).replace_all(json, "$1");
    pattern(
        &PRIVATE,
        concat!(
            r#"(?i)"[^"]*(?:[xtyuzv]prv|\b(?:seed|mnemonic|passphrase|password|"#,
            r#"encrypted[_ -]?(?:secret|seed)|private[_ -]?key|api[_ -]?(?:key|secret))\b)[^"]*"\s*:"#
        ),
    )
    .is_match(&json)
}

/// Count hidden tables too. A visible table beside another provider sheet
/// is ambiguous even if the second one is hidden.
pub(in crate::file_import) fn provider_sheet(
    book: &workbook::Workbook,
) -> Option<(&workbook::Sheet, usize, Option<Format>)> {
    let mut tables = book.sheets.iter().filter_map(|sheet| {
        sheet
            .rows
            .iter()
            .take(MAX_TITLE_ROWS)
            .find_map(|(&header, cells)| {
                let names = cells.values().map(|c| river::column(&c.text)).collect();
                let format = match recognize(&names) {
                    Recognized::Nothing => return None,
                    Recognized::Provider(format) => Some(format),
                    _ => None,
                };
                Some((sheet, header, format))
            })
    });
    let table = tables.next()?;
    tables.next().is_none().then_some(table)
}

/// A workbook's one provider table, read as the cells store it. Empty and
/// note sheets, links, comments and titles above the table are left aside.
/// What could change an amount or hide a row leaves the file to the mapping.
fn spreadsheet(book: workbook::Workbook, skip: bool, path: &Path, zone: Option<&str>) -> Candidate {
    use workbook::{SheetKind, SheetState};
    let mapping = || Candidate::ask(Format::Ledger.name(), "map_columns");
    if workbook::Artifacts::extract(&book).holds_signing_material(&book, signing_material) {
        return Candidate::blocked("private_material");
    }
    let (sheet, header, plain) = match provider_sheet(&book) {
        Some((sheet, header, _)) => (sheet, header, false),
        None if book.sheets.len() == 1 => (&book.sheets[0], 1, true),
        _ => return mapping(),
    };
    let hidden = |row: &usize| *row >= header;
    if !sheet.plain_grid
        || sheet.state != SheetState::Visible
        || sheet.kind != SheetKind::Worksheet
        || sheet.not_read.iter().any(|n| n.what == "worksheet_dialect")
        || sheet.hidden_data_rows.iter().any(hidden)
        || sheet.merged.iter().any(|range| range.last_row >= header)
    {
        return mapping();
    }
    let Some(width) = sheet.used_range().map(|range| range.last_column) else {
        return mapping();
    };
    if width > MAX_COLUMNS {
        return Candidate::limited("columns", MAX_COLUMNS);
    }
    if sheet.rows.len() > MAX_ROWS + MAX_TITLE_ROWS {
        return Candidate::limited("rows", MAX_ROWS);
    }
    if width * sheet.rows.len() > MAX_CELLS {
        return Candidate::limited("cells", MAX_CELLS);
    }
    let mut records = Vec::with_capacity(sheet.rows.len());
    let mut budget = MAX_FILE as usize;
    for (&row, cells) in sheet.rows.range(header..) {
        let mut values = vec![String::new(); width];
        for (&column, cell) in cells {
            let Some(value) = stored(cell, row > header) else {
                return mapping();
            };
            if value.len() > budget || value.len() > 65536 || value.contains('\0') {
                return mapping();
            }
            budget -= value.len();
            values[column - 1] = value.to_owned();
        }
        records.push(values);
    }
    if plain {
        // A workbook without a provider still goes through the same safety
        // checks before a remembered layout may be tried.
        records.retain(|row| row.iter().any(|cell| !cell.trim().is_empty()));
        if records.len() < 2
            || records
                .iter()
                .take(MAX_TITLE_ROWS)
                .any(|row| bank(&names(row)))
        {
            return mapping();
        }
        return Candidate {
            plain_header: table_match::header_key(&records[0]),
            ..mapping().with_rows(records.len() - 1)
        };
    }
    let candidate = table(None, records, skip, path, zone);
    if candidate.format == "unknown" && candidate.status != "blocked" {
        return mapping();
    }
    candidate
}

/// The exact stored value of a cell: never the displayed one, and for a
/// formula the result the file holds. An error or a formula without a result
/// is no value.
fn stored(cell: &workbook::Cell, data: bool) -> Option<&str> {
    use workbook::CellKind;
    match cell.kind {
        CellKind::Text => Some(&cell.text),
        CellKind::Number if data => Some(&cell.text),
        CellKind::Date if data => cell.iso.as_deref(),
        CellKind::Blank if !cell.has_formula() => Some(""),
        _ => None,
    }
}

pub(super) fn has_zip_header(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

pub(super) fn classify(bytes: &[u8]) -> Candidate {
    inspect(bytes, false, Path::new(""))
}

/// The file without the rows its reader cannot read, as the user asked for.
#[cfg(test)]
pub(super) fn classify_readable(bytes: &[u8]) -> Candidate {
    inspect(bytes, true, Path::new(""))
}

/// A table with the columns the user matched. Key material and files beyond
/// the limits stay blocked, whatever was matched.
pub(super) fn matched_table(
    path: &Path,
    bytes: &[u8],
    plan: &table_match::Plan,
    memory: &table_match::Memory,
    zone: Option<&str>,
) -> Result<Candidate, AppError> {
    if plan.repair.is_some() {
        let (mut candidate, _) = repair::repaired(bytes, path, plan, false, zone)?;
        if candidate.status != "ready" || plan.edits.is_empty() {
            return Err(super::super::preview_stale("corrections"));
        }
        candidate.matched = Some(table_match::Settled::repair(plan));
        return Ok(candidate);
    }
    let plain = classify(bytes);
    if matches!(plain.reason, "private_material" | "limit") {
        return Ok(plain);
    }
    let (reading, rows, settled) = matched(bytes, path, plan, memory)?;
    let maximum = if has_zip_header(bytes) {
        MAX_ROWS
    } else {
        CSV_ROWS
    };
    if rows > maximum {
        return Ok(Candidate::limited("rows", maximum));
    }
    Ok(Candidate {
        crypto: reading.scope == assets::Scope::Crypto,
        reading: Some(reading),
        matched: Some(settled),
        ..Candidate::new(Format::Ledger.name(), "ready", "recognized").with_rows(rows)
    })
}

pub(super) fn inspect(bytes: &[u8], skip: bool, path: &Path) -> Candidate {
    inspect_in_zone(bytes, skip, path, None)
}

pub(super) fn inspect_in_zone(
    bytes: &[u8],
    skip: bool,
    path: &Path,
    zone: Option<&str>,
) -> Candidate {
    if has_zip_header(bytes) {
        let Ok(book) = workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".to_owned())
        else {
            return Candidate::blocked("unsupported_archive");
        };
        return spreadsheet(book, skip, path, zone);
    }
    if bytes.starts_with(b"%PDF-")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
    {
        return Candidate::ask("document", "review_evidence");
    }
    match csv::utf8(bytes) {
        Ok(text) => classify_text(text, skip, path, zone),
        Err(_) => latin1_statement(bytes),
    }
}

/// Banks also export Latin-1, which the statement importer reads. It is no
/// other source's encoding here, so anything else stays opaque.
fn latin1_statement(bytes: &[u8]) -> Candidate {
    if !bytes.contains(&0) {
        let text: String = bytes.iter().map(|&b| char::from(b)).collect();
        let item = classify_text(&zeroize::Zeroizing::new(text), false, Path::new(""), None);
        if is_statement(item.format) {
            return item;
        }
    }
    Candidate::blocked("opaque_backup")
}

fn classify_text(text: &str, skip: bool, path: &Path, zone: Option<&str>) -> Candidate {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return unknown();
    }
    let json = trimmed.starts_with(['{', '[']);
    if signing_material(text) || json && secret_field(text) {
        return Candidate::blocked("private_material");
    }
    if keys::masked(text) != text {
        // Keys Kassiber can watch and nothing else, by the wallet setup's
        // rules. Its isolated reader checks the file again before use.
        if let Some(hash) = crate::public_reader::fingerprint(trimmed) {
            return Candidate {
                table_hash: Some(hash),
                ..Candidate::ask(WALLET_EXPORT, "wallet_export")
            };
        }
    }
    if json && trimmed.contains("\"datetime\"") {
        if let Some(count) = super::super::wasabi::history_count(trimmed) {
            return wasabi(text, count);
        }
    }
    if trimmed.starts_with('{') {
        let mut count = 0;
        for line in trimmed.lines().filter(|l| !l.trim().is_empty()) {
            if line.len() > 65536 {
                return Candidate::limited("line_bytes", 65536);
            }
            if count >= MAX_ROWS {
                return Candidate::limited("rows", MAX_ROWS);
            }
            let Ok(item) = serde_json::from_str::<Value>(line) else {
                return unknown();
            };
            if !matches!(
                item["type"].as_str(),
                Some("tx" | "addr" | "output" | "input" | "pubkey")
            ) || item["ref"].as_str().is_none_or(|s| s.trim().is_empty())
            {
                return unknown();
            }
            count += 1;
        }
        return Candidate::ask("bip329", "match_labels").with_rows(count);
    }
    if trimmed.starts_with('<') {
        return if trimmed.contains("camt.053.") && trimmed.contains("BkToCstmrStmt") {
            Candidate::ask("camt053", "review_evidence")
        } else {
            unknown()
        };
    }
    if json || !text.contains([',', ';', '\t', '|']) {
        return unknown();
    }
    delimited(text, skip, path, zone)
}

fn wasabi(text: &str, count: usize) -> Candidate {
    let format = Format::Wasabi;
    if count > MAX_ROWS {
        return Candidate::limited("rows", MAX_ROWS);
    }
    let input = Input { text, table: None };
    match read(format, input, None).and_then(Reading::normalized) {
        Ok(reading) => Candidate {
            reading: Some(reading),
            ..Candidate::new(format.name(), "ready", "recognized").with_rows(count)
        },
        Err(_) => Candidate::issue(format, count, None, "other"),
    }
}

/// Compare every cell of validated exports, including headers, account
/// references, notes and repeated rows. Frame cell and row boundaries so
/// quoting, the BOM and record terminators alone cannot create a second source.
fn table_hash(records: &[Vec<String>]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for row in records {
        hash.update((row.len() as u64).to_le_bytes());
        for cell in row {
            hash.update((cell.len() as u64).to_le_bytes());
            hash.update(cell.as_bytes());
        }
    }
    hash.finalize().into()
}

fn delimited(text: &str, skip: bool, path: &Path, zone: Option<&str>) -> Candidate {
    // Bitpanda writes the owner's name and email address above its header.
    let text = bitpanda::table(text).unwrap_or(text);
    let mut records = Vec::new();
    if let Err(error) = platform_csv::visit_inbox(text, None, |row| {
        if !row.is_empty() {
            records.push(row);
        }
        Ok(())
    }) {
        if error.code == "inbox_invalid_quotes" {
            return Candidate::ask("unknown", "review_rows");
        }
        let details = error.details.as_ref().map(kassiber_custody::codec::to_json);
        return match details.as_ref().and_then(|d| d["limit"].as_str()) {
            Some("columns") => Candidate::limited("columns", MAX_COLUMNS),
            Some("rows") => Candidate::limited("rows", CSV_ROWS),
            Some("cells") => Candidate::limited("cells", MAX_CELLS),
            _ => Candidate::blocked("limit"),
        };
    }
    table(Some(text), records, skip, path, zone)
}

#[path = "repair.rs"]
mod repair;
pub(in crate::file_import) use repair::repair_preview;

const NON_SPOT: &[(&str, &str, &[&str])] = &[
    (
        "barclays_smart_investor",
        "securities",
        &[
            "investment",
            "date",
            "order status",
            "account",
            "buy/sell",
            "quantity",
            "cost/proceeds",
        ],
    ),
    (
        "cgtcalculator",
        "securities",
        &[
            "b/s", "date", "company", "shares", "price", "charges", "tax",
        ],
    ),
    (
        "interactive_investor",
        "securities",
        &[
            "settlement date",
            "date",
            "symbol",
            "sedol",
            "isin",
            "quantity",
            "price",
            "description",
            "reference",
            "debit",
            "credit",
            "running balance",
        ],
    ),
    (
        "jupiter_futures",
        "futures",
        &[
            "id",
            "owner",
            "symbol",
            "created at",
            "updated at",
            "action",
            "order type",
            "deposit/withdrawal (usd)",
            "price",
            "size (usd)",
            "pnl (usd)",
            "fee (usd)",
            "liquidation fee (usd)",
            "transaction id",
        ],
    ),
];

enum Recognized {
    Nothing,
    Several,
    Provider(Format),
    Unsupported(&'static str, &'static str),
}

fn recognize(names: &BTreeSet<String>) -> Recognized {
    // Equity symbols can also be crypto tickers. Never offer a remembered
    // crypto mapping for a brokerage statement or a derivatives report.
    for &(source, reason, signature) in NON_SPOT {
        if signature.iter().all(|&column| names.contains(column)) {
            return Recognized::Unsupported(source, reason);
        }
    }
    let mut found = Recognized::Nothing;
    for (format, signature) in super::super::signatures::all() {
        if signature.iter().all(|&column| names.contains(column))
            && super::super::history::accepts(format, names)
        {
            match found {
                Recognized::Provider(old) if old != format => return Recognized::Several,
                _ => found = Recognized::Provider(format),
            }
        }
    }
    found
}

fn names(header: &[String]) -> BTreeSet<String> {
    header.iter().map(|h| river::column(h)).collect()
}

/// Writes checked records in the dialect a provider's reader expects, for a
/// file whose own dialect that reader would not split the same way.
pub(super) fn written(format: Format, records: &[Vec<String>]) -> String {
    let delimiter = delimiter(format);
    let mut out = String::new();
    for record in records {
        for (index, cell) in record.iter().enumerate() {
            if index > 0 {
                out.push(delimiter);
            }
            if cell.contains([delimiter, '"', '\r', '\n']) || record.len() == 1 && cell.is_empty() {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
        out.push('\n');
    }
    out
}

fn delimiter(format: Format) -> char {
    if format == Format::Bitcoinde {
        ';'
    } else {
        ','
    }
}

/// The delimiter the provider's reader uses for this file.
fn native_delimiter(format: Format, text: &str) -> char {
    match format {
        Format::Bitpanda => bitpanda::delimiter(text),
        Format::TradeRepublic => super::super::traderepublic::delimiter(text),
        _ => delimiter(format),
    }
}

/// Whether the provider's own reader splits this file into the same records.
fn native(format: Format, text: &str, records: &[Vec<String>]) -> bool {
    let mut expected = records.iter();
    platform_csv::visit_inbox(text, Some(native_delimiter(format, text)), |row| {
        if !row.is_empty() && expected.next() != Some(&row) {
            return Err(workbook::too_large());
        }
        Ok(())
    })
    .is_ok()
        && expected.next().is_none()
        && !text.starts_with(['\r', '\n'])
}

/// Where a table no reader knows starts, by headings with a known meaning.
fn unknown_table(records: &[Vec<String>]) -> Option<(usize, &'static str, &'static str)> {
    let rows = records.iter().take(MAX_TITLE_ROWS).enumerate();
    // Titles stand above rows, not alone.
    let mut rows = rows.filter(|(at, _)| *at == 0 || at + 1 < records.len());
    rows.find_map(|(at, header)| {
        if bank(&names(header)) {
            return Some((at, "bank_csv", "review_evidence"));
        }
        let (map, _) = ledger::infer_columns(header);
        let known = |key: &&str| !map[*key].is_null();
        (known(&"date") && ["amount", "sent", "received"].iter().any(known)).then_some((
            at,
            Format::Ledger.name(),
            "map_columns",
        ))
    })
}

fn bank(names: &BTreeSet<String>) -> bool {
    ["booking date", "buchungstag", "buchungsdatum"]
        .iter()
        .any(|key| names.contains(*key))
        && (["amount", "betrag", "debit", "credit", "soll", "haben"]
            .iter()
            .any(|key| names.contains(*key))
            || names.iter().any(|name| name.starts_with("betrag (")))
}

fn table(
    text: Option<&str>,
    mut records: Vec<Vec<String>>,
    skip: bool,
    path: &Path,
    zone: Option<&str>,
) -> Candidate {
    let total = records.len();
    records.retain(|r| r.iter().any(|cell| !cell.trim().is_empty()));
    // Its other reader does not know those names, so no path is saved for it.
    let headings = records.iter_mut().take(MAX_TITLE_ROWS);
    let mut trimmed = { headings }.any(|row| tax_platform::cointracking::normalize_header(row));
    // A title or note above the table is no part of it.
    if let Some(start) = records.iter().take(MAX_TITLE_ROWS).position(|row| {
        matches!(
            recognize(&names(row)),
            Recognized::Provider(_) | Recognized::Unsupported(..)
        )
    }) {
        records.drain(..start);
    }
    let Some(header) = records.first() else {
        return unknown();
    };
    let names = names(header);
    let count = records.len() - 1;
    let recognized = recognize(&names);
    let format = match recognized {
        Recognized::Unsupported(source, reason) => {
            return Candidate::new(source, "unsupported", reason).with_rows(count)
        }
        Recognized::Several => return Candidate::ask("unknown", "ambiguous"),
        Recognized::Provider(_) if bank(&names) => return Candidate::ask("unknown", "ambiguous"),
        Recognized::Provider(format) => format,
        Recognized::Nothing => {
            return match unknown_table(&records) {
                Some((at, format, reason)) => Candidate {
                    plain_header: if format == Format::Ledger.name() && at == 0 {
                        table_match::header_key(header)
                    } else {
                        None
                    },
                    ..Candidate::ask(format, reason).with_rows(records.len() - at - 1)
                },
                // Any other table the column matching can show.
                None => match text.and_then(table_match::heading) {
                    // It splits rows whose amounts have a comma correctly.
                    Some((header, rows)) if bank(&self::names(&header)) => {
                        Candidate::ask("bank_csv", "review_evidence").with_rows(rows)
                    }
                    Some((header, rows)) => Candidate {
                        plain_header: table_match::header_key(&header),
                        ..Candidate::ask(Format::Ledger.name(), "map_columns").with_rows(rows)
                    },
                    None => unknown(),
                },
            };
        }
    };
    // Only the provider readers copy the header into every row.
    if csv::check_expansion(header, count).is_err() {
        return Candidate::limited("headings_mib", MAX_HEADINGS >> 20);
    }
    let width = header.len();
    let blanks = header
        .iter()
        .enumerate()
        .filter(|(_, h)| h.trim().is_empty())
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    // Alternative spellings of a logical column must never silently take
    // precedence over a competing fee, date or transaction ID.
    if names.len() + blanks.len().saturating_sub(1) != width
        || format.migration() && tax_platform::ambiguous_columns(format, &names)
        || (format != Format::CoinosV3 || blanks.len() > 1)
            && !matches!(format, Format::History(source) if source.allows_unnamed())
            && blanks.iter().any(|&i| {
                records[1..]
                    .iter()
                    .any(|r| r.get(i).is_some_and(|v| !v.trim().is_empty()))
            })
    {
        return Candidate::ask(format.name(), "ambiguous").with_rows(count);
    }
    if count == 0 {
        return Candidate::new(format.name(), "skipped", "empty").with_rows(0);
    }
    // A missing or extra cell may have shifted every value after it.
    // Binance sometimes omits the final empty Remark. Only repair the
    // known layout, never a missing amount or an arbitrary trailing field.
    let optional_remark = format == Format::BinanceHistory
        && super::super::exchange_api::binance::optional_remark(header);
    let mut shifted = BTreeSet::new();
    for (index, row) in records.iter_mut().enumerate().skip(1) {
        if optional_remark && row.len() + 1 == width {
            row.push(String::new());
            trimmed = true;
        }
        if row.len() > width && row[width..].iter().all(|cell| cell.trim().is_empty()) {
            row.truncate(width);
            trimmed = true;
        }
        if row.len() != width {
            shifted.insert(index);
        }
    }
    if let Format::History(source) = format {
        if shifted.is_empty() {
            match super::super::history::prepare(source, path, &mut records) {
                Ok(changed) => trimmed |= changed,
                Err(reason) => return Candidate::issue(format, count, None, reason),
            }
        }
    }
    let hash = Some(table_hash(&records));
    let can_skip = |records: &[Vec<String>], bad| {
        one_by_one(format) && issues::has_other_movement(format, records, bad)
    };
    let mut unreadable = 0;
    let mut drop = |records: &mut Vec<Vec<String>>, rows: &BTreeSet<usize>| {
        let mut at = 0..;
        records.retain(|_| !rows.contains(&at.next().expect("a row")));
        unreadable += rows.len();
    };
    if let Some(&first) = shifted.first() {
        let can_skip = can_skip(&records, first);
        if !(skip && can_skip) {
            return Candidate {
                table_hash: hash,
                can_skip,
                ..Candidate::issue(format, count, Some(first), "columns")
            };
        }
        drop(&mut records, &shifted);
        trimmed = true;
    }
    // Retry at most once through the same provider. Keep the original file,
    // hash and row identities, and never save the edited dialect for sync.
    let mut retried = false;
    let mut item = loop {
        let own = text.filter(|text| {
            !trimmed
                && total == records.len()
                && (format.migration() || native(format, text, &records))
        });
        let rewritten = (own.is_none() && !format.migration()).then(|| written(format, &records));
        let mut item = if format == Format::Bisq {
            Candidate::ask(format.name(), "choose_timezone").with_rows(count)
        } else {
            let text = rewritten.as_deref().or(own).unwrap_or_default();
            validate(format, text, &records, zone)
        };
        if !retried
            && item.reason == "map_columns"
            && item
                .issue
                .is_some_and(|(_, why)| why == issues::DECIMAL_COMMA)
            && issues::decimal_columns(&mut records)
        {
            trimmed = true;
            retried = true;
            continue;
        }
        item.native = own.is_some() && !matches!(format, Format::History(_));
        item.text = rewritten;
        // A row is only left out alone where no other row belongs to it.
        item.can_skip = item.reason == "review_rows"
            && item
                .issue
                .and_then(|(row, _)| row)
                .is_some_and(|row| can_skip(&records, row));
        if !(skip && item.can_skip) {
            break item;
        }
        let alone = issues::unreadable(format, &records);
        let named = item.issue.and_then(|(row, _)| row).into_iter().collect();
        drop(&mut records, if alone.is_empty() { &named } else { &alone });
        trimmed = true;
    };
    item.can_repair = text.is_some()
        && !skip
        && !format.migration()
        && item.issue.is_some_and(|(at, why)| {
            at.is_some() && matches!(why, "amount" | "fee" | "price" | issues::DECIMAL_COMMA)
        })
        && records[0].iter().any(|name| issues::decimal_header(name));
    item.table_hash = hash;
    item.unreadable = unreadable as i64;
    if let Some(reading) = &mut item.reading {
        reading.leave_unreadable(item.unreadable);
    }
    item.rows = Some(count);
    if format.migration() && item.status == "ready" {
        item.table = Some(records);
    }
    item
}

/// Readers that take one source row at a time. Elsewhere a trade, its fee and
/// its reversal can be rows of their own, and one of them read without the
/// others would book something that never happened.
pub(super) fn one_by_one(format: Format) -> bool {
    format.migration()
        || matches!(
            format,
            Format::LedgerLive
                | Format::Binance
                | Format::Coinfinity
                | Format::Bull
                | Format::BullWallet
                | Format::River
                | Format::Relai
                | Format::TradeRepublic
                | Format::TwentyOne
                | Format::Phoenix
                | Format::BtcpayCsv
                | Format::Bitstamp
        )
}

/// Reads the whole export the way an import will, for the widest assets it
/// can keep. A row no reader understands is named, never dropped.
fn validate(format: Format, text: &str, records: &[Vec<String>], zone: Option<&str>) -> Candidate {
    let clock = Clock::new(zone);
    let count = records.len() - 1;
    let attempt = |scope| {
        let input = Input {
            text,
            table: format.migration().then_some(records),
        };
        let target = tax_platform::Target { scope, wallet: "" };
        read_with_clock(format, input, Some(target), &clock)
    };
    let skips = |reading: &Reading| {
        reading
            .tally
            .as_ref()
            .is_some_and(|tally| !assets::Preview::from_tally(tally).other.is_empty())
    };
    // A failure in a mixed export must never silently discard the other
    // valid coins. Let the usual row review handle the wider reader's error.
    let (reading, crypto) = match attempt(assets::Scope::Bitcoin) {
        Ok(reading) if !skips(&reading) => (reading.normalized(), false),
        _ => (
            attempt(assets::Scope::Crypto).and_then(Reading::normalized),
            true,
        ),
    };
    let reading = match reading {
        Ok(reading) => reading,
        Err(error) if error.code == "choose_timezone" => {
            return Candidate::ask(format.name(), "choose_timezone").with_rows(count);
        }
        Err(error) => {
            let (row, reason) = issues::locate(format, records, &error);
            return Candidate::issue(format, count, row, reason);
        }
    };
    if reading.records.is_empty() {
        // Every row must be accounted for. A reversal, an unsupported
        // asset or an unexplained omission still needs attention.
        if reading.voided.is_empty()
            && reading.left_out.values().sum::<i64>() == count as i64
            && reading
                .left_out
                .keys()
                .all(|reason| matches!(*reason, "fiat_only" | "cancelled" | "zero"))
        {
            return Candidate::new(format.name(), "skipped", "no_movements").with_rows(count);
        }
        return Candidate::issue(format, count, None, "nothing_to_import");
    }
    let reason = if crypto {
        "crypto_history"
    } else {
        "recognized"
    };
    Candidate {
        reading: Some(reading),
        clock,
        crypto,
        ..Candidate::new(format.name(), "ready", reason).with_rows(count)
    }
}

#[test]
fn every_csv_provider_has_a_recognized_example() {
    use std::fs;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/exchanges/samples");
    let mut missing: BTreeSet<_> = super::super::signatures::all()
        .map(|(format, _)| format.name())
        .collect();
    for dir in fs::read_dir(&root).unwrap() {
        let dir = dir.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        let slug = dir.file_name().unwrap().to_str().unwrap();
        for file in fs::read_dir(&dir).unwrap() {
            let path = file.unwrap().path();
            if !path.extension().is_some_and(|ext| ext == "csv") {
                continue;
            }
            let name = path.file_name().unwrap().to_str().unwrap();
            let bytes = fs::read(&path).unwrap();
            let item = inspect(&bytes, false, &path);
            let expected = match (slug, name) {
                ("binance", "history.csv") => "binance_history_csv".to_owned(),
                ("binance", _) => "binance_supplemental_csv".to_owned(),
                ("bullbitcoin", "wallet.csv") => "bullbitcoin_wallet_csv".to_owned(),
                ("ledger-live", _) => "ledgerlive_csv".to_owned(),
                _ if super::super::history::by_name(&format!("history_{slug}")).is_some() => {
                    format!("history_{slug}")
                }
                _ => format!("{slug}_csv"),
            };
            assert_eq!(item.format, expected, "{slug}/{name}");
            if matches!(
                slug,
                "electrum" | "trezor" | "revolut" | "volt" | "qtwallet" | "neonwallet"
            ) {
                let sample = std::str::from_utf8(&bytes).unwrap();
                let local = match slug {
                    "trezor" => sample.replace("10:00:00Z", "10:00:00"),
                    "revolut" | "neonwallet" => sample.replace("2024-01-03", "2024-01-03 10:00:00"),
                    _ => sample.replace("T10:00:00Z", " 10:00:00"),
                };
                let inspect_zone =
                    |zone| inspect_in_zone(local.as_bytes(), false, &path, Some(zone));
                assert_eq!(
                    inspect_zone("Unknown/Zone").reason,
                    "choose_timezone",
                    "{slug}"
                );
                let resolved = inspect_zone("Europe/Vienna");
                assert_eq!(resolved.status, "ready", "{slug}");
                assert_eq!(
                    resolved.reading.unwrap().rows[0].data["occurred_at"],
                    "2024-01-03T09:00:00Z",
                    "{slug}"
                );
            }
            // Bisq pairs are planned together. Bitfinex needs supporting
            // exports to distinguish spot trades from margin trades.
            let status = match (slug, name) {
                ("bisq", _) | ("bitfinex", "trades.csv" | "ledgers.csv") => "needs_input",
                _ => "ready",
            };
            assert_eq!(item.status, status, "{slug}/{name} ({})", item.reason);
            let page = super::super::evidence::preview::wallet_page(
                &bytes,
                &serde_json::json!({"format": item.format}),
                &serde_json::Value::Null,
            )
            .unwrap_or_else(|err| panic!("{slug}/{name}: {err:?}"));
            assert!(page["header"][0].is_string(), "{slug}/{name}");
            assert!(page["rows"][0]["number"].is_number(), "{slug}/{name}");
            assert_eq!(page["matched"], 0, "{slug}/{name}");
            assert!(
                page["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row["hit"] == false),
                "{slug}/{name}"
            );
            check_extra_columns(&path, &bytes, &item);
            missing.remove(item.format);
        }
    }
    assert!(missing.is_empty(), "Missing sample CSVs for {missing:?}");
}

#[cfg(test)]
fn check_extra_columns(path: &Path, bytes: &[u8], original: &Candidate) {
    let source = csv::utf8(bytes).unwrap();
    let body = bitpanda::table(source).unwrap_or(source);
    let mut table = vec![];
    platform_csv::visit_inbox(body, None, |row| {
        if !row.is_empty() {
            table.push(row);
        }
        Ok(())
    })
    .unwrap();
    let delimiter = platform_csv::inbox_delimiter(body);
    let width = table[0].len();
    let facts = |item: &Candidate| {
        item.reading.as_ref().map(|reading| {
            let records = reading
                .records
                .iter()
                .map(|row| {
                    let fields = &row.record.fields;
                    [
                        "occurred_at",
                        "asset",
                        "amount",
                        "kind",
                        "direction",
                        "fee",
                        "amount_includes_fee",
                        "fiat_currency",
                        "fiat_value_exact",
                        "fiat_rate_exact",
                        "excluded",
                        "external_id",
                    ]
                    .map(|name| fields.get(name).cloned())
                })
                .collect::<Vec<_>>();
            (records, reading.left_out.clone())
        })
    };
    for columns in [width + 1, MAX_COLUMNS] {
        let mut extended = source[..source.len() - body.len()].to_owned();
        for (i, line) in body.lines().enumerate() {
            extended.push_str(line);
            for j in width..columns {
                extended.push(delimiter);
                extended.push_str(&if i == 0 {
                    format!("metadata_{j}")
                } else {
                    format!("zz{j}")
                });
            }
            extended.push('\n');
        }
        let item = inspect(extended.as_bytes(), false, path);
        assert_eq!(
            (
                item.format,
                item.status,
                item.reason,
                item.rows,
                item.issue,
                item.crypto
            ),
            (
                original.format,
                original.status,
                original.reason,
                original.rows,
                original.issue,
                original.crypto
            ),
            "{path:?} at {columns} columns"
        );
        assert_eq!(
            facts(&item),
            facts(original),
            "{path:?} at {columns} columns"
        );
    }
}
