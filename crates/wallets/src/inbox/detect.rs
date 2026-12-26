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
fn signing_material(text: &str) -> bool {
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

/// A workbook's one provider table, read as the cells store it. Empty and
/// note sheets, links, comments and titles above the table are left aside.
/// What could change an amount or hide a row leaves the file to the mapping.
fn spreadsheet(book: workbook::Workbook, skip: bool) -> Candidate {
    use workbook::{SheetKind, SheetState};
    let mapping = || Candidate::ask(Format::Ledger.name(), "map_columns");
    if workbook::Artifacts::extract(&book).holds_signing_material(&book, signing_material) {
        return Candidate::blocked("private_material");
    }
    let mut tables = book.sheets.iter().filter_map(|sheet| {
        let (&header, _) = sheet.rows.iter().take(MAX_TITLE_ROWS).find(|(_, cells)| {
            let names = cells.values().map(|c| river::column(&c.text)).collect();
            !matches!(recognize(&names), Recognized::Nothing)
        })?;
        Some((sheet, header))
    });
    let (Some((sheet, header)), None) = (tables.next(), tables.next()) else {
        return mapping();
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
    if width > MAX_COLUMNS
        || sheet.rows.len() > MAX_ROWS + MAX_TITLE_ROWS
        || width * sheet.rows.len() > MAX_CELLS
    {
        return Candidate::blocked("limit");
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
    let candidate = table(None, records, skip);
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
    inspect(bytes, false)
}

/// The file without the rows its reader cannot read, as the user asked for.
pub(super) fn classify_readable(bytes: &[u8]) -> Candidate {
    inspect(bytes, true)
}

/// A table with the columns the user matched. Key material and files beyond
/// the limits stay blocked, whatever was matched.
pub(super) fn matched_table(
    path: &Path,
    bytes: &[u8],
    plan: &table_match::Plan,
    memory: &table_match::Memory,
) -> Result<Candidate, AppError> {
    let plain = classify(bytes);
    if matches!(plain.reason, "private_material" | "limit") {
        return Ok(plain);
    }
    let (reading, rows, settled) = matched(bytes, path, plan, memory)?;
    if rows > MAX_ROWS {
        return Ok(Candidate::blocked("limit"));
    }
    Ok(Candidate {
        crypto: reading.scope == assets::Scope::Crypto,
        reading: Some(reading),
        matched: Some(settled),
        ..Candidate::new(Format::Ledger.name(), "ready", "recognized").with_rows(rows)
    })
}

fn inspect(bytes: &[u8], skip: bool) -> Candidate {
    if has_zip_header(bytes) {
        let Ok(book) = workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".to_owned())
        else {
            return Candidate::blocked("unsupported_archive");
        };
        return spreadsheet(book, skip);
    }
    if bytes.starts_with(b"%PDF-")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
    {
        return Candidate::ask("document", "review_evidence");
    }
    match csv::utf8(bytes) {
        Ok(text) => classify_text(text, skip),
        Err(_) => latin1_statement(bytes),
    }
}

/// Banks also export Latin-1, which the statement importer reads. It is no
/// other source's encoding here, so anything else stays opaque.
fn latin1_statement(bytes: &[u8]) -> Candidate {
    if !bytes.contains(&0) {
        let text: String = bytes.iter().map(|&b| char::from(b)).collect();
        let item = classify_text(&zeroize::Zeroizing::new(text), false);
        if is_statement(item.format) {
            return item;
        }
    }
    Candidate::blocked("opaque_backup")
}

fn classify_text(text: &str, skip: bool) -> Candidate {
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
            if line.len() > 65536 || count >= MAX_ROWS {
                return Candidate::blocked("limit");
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
    delimited(text, skip)
}

fn wasabi(text: &str, count: usize) -> Candidate {
    let format = Format::Wasabi;
    if count > MAX_ROWS {
        return Candidate::blocked("limit");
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

const SIGNATURES: &[(Format, &[&str])] = &[
    (
        Format::Bitstamp,
        &[
            "account",
            "type",
            "datetime",
            "amount currency",
            "rate currency",
        ],
    ),
    (
        Format::Bitstamp,
        &["account", "type", "datetime", "sub type", "rate"],
    ),
    (
        Format::Blockpit,
        &[
            "date (utc)",
            "integration name",
            "label",
            "outgoing asset",
            "outgoing amount",
            "incoming asset",
            "incoming amount",
        ],
    ),
    (
        Format::CoinTracking,
        &[
            "type",
            "buy amount",
            "buy currency",
            "sell amount",
            "sell currency",
            "date",
        ],
    ),
    (Format::Phoenix, &["date", "id", "type", "amount_msat"]),
    (
        Format::BtcpayCsv,
        &["transactionid", "timestamp", "amount", "labels"],
    ),
    (
        Format::Binance,
        &[
            "timestamp utc",
            "base asset symbol",
            "quote asset amount + symbol",
            "trading fee (in quote asset)",
            "base asset amount + symbol",
        ],
    ),
    (Format::Binance, &["id", "amount", "asset", "divtime"]),
    (
        Format::Bitfinex,
        &[
            "#",
            "description",
            "currency",
            "amount",
            "balance",
            "date",
            "wallet",
        ],
    ),
    (
        Format::Bitfinex,
        &[
            "#",
            "started",
            "updated",
            "currency",
            "status",
            "amount",
            "fees",
            "transaction id",
        ],
    ),
    (
        Format::Bitfinex,
        &[
            "#",
            "pair",
            "amount",
            "price",
            "fee perc",
            "fee currency",
            "date",
            "order id",
        ],
    ),
    (
        Format::Strike,
        &[
            "reference",
            "date & time (utc)",
            "transaction type",
            "amount btc",
        ],
    ),
    (
        Format::LedgerLive,
        &[
            "operation date",
            "currency ticker",
            "operation type",
            "operation amount",
            "operation hash",
        ],
    ),
    (
        Format::Bitpanda,
        &[
            "transaction id",
            "in/out",
            "amount fiat",
            "amount asset",
            "asset class",
        ],
    ),
    (
        Format::Bitvavo,
        &[
            "timezone",
            "quote currency",
            "received / paid amount",
            "transaction id",
        ],
    ),
    (
        Format::Bisq,
        &["trade id", "date/time", "buyer deposit", "seller deposit"],
    ),
    (
        Format::Bisq,
        &[
            "trade id",
            "date/time",
            "details",
            "transaction id",
            "amount in btc",
        ],
    ),
    (
        Format::Bisq,
        &[
            "handels-id",
            "datum/zeit",
            "käufer-kaution",
            "verkäufer-kaution",
        ],
    ),
    (
        Format::Bisq,
        &[
            "handels-id",
            "datum/zeit",
            "details",
            "transaktions-id",
            "betrag in btc",
        ],
    ),
    (
        Format::BinanceHistory,
        &[
            "user_id",
            "utc_time",
            "account",
            "operation",
            "coin",
            "change",
            "remark",
        ],
    ),
    (
        Format::River,
        &[
            "date",
            "sent amount",
            "sent currency",
            "received amount",
            "received currency",
        ],
    ),
    (
        Format::Bull,
        &[
            "order_status",
            "payin_amount",
            "payout_amount",
            "completed_at (utc)",
        ],
    ),
    (
        Format::BullWallet,
        &[
            "date",
            "type",
            "amount_sats",
            "swap_id",
            "total_swap_fees_sats",
        ],
    ),
    (
        Format::Coinfinity,
        &[
            "order id",
            "type",
            "mining fee crypto",
            "amount eur",
            "amount crypto",
        ],
    ),
    (
        Format::TwentyOne,
        &[
            "transaction_date",
            "buy_asset",
            "sell_asset",
            "transaction_type",
        ],
    ),
    (
        Format::Relai,
        &[
            "transaction type",
            "btc amount",
            "fiat amount (excl. fees)",
            "operation id",
        ],
    ),
    (
        Format::TradeRepublic,
        &["datetime", "asset_class", "shares", "transaction_id"],
    ),
    (
        Format::Pocket,
        &["date", "price.currency", "cost.amount", "value.amount"],
    ),
    (
        Format::CoinosV3,
        &[
            "date (utc)",
            "rail",
            "amount (sats)",
            "transaction / payment hash",
        ],
    ),
    (
        Format::Bitcoinde,
        &["datum", "zu- / abgang", "menge nach bitcoin.de-gebühr"],
    ),
    (
        Format::Bitcoinde,
        &["date", "incoming / outgoing", "amount after bitcoin.de-fee"],
    ),
];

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

fn delimited(text: &str, skip: bool) -> Candidate {
    // Bitpanda writes the owner's name and email address above its header.
    let text = bitpanda::table(text).unwrap_or(text);
    let mut records = Vec::new();
    let mut cells = 0;
    if let Err(error) = platform_csv::visit_inbox(text, MAX_COLUMNS, None, |row| {
        cells += row.len();
        if records.len() > MAX_ROWS || cells > MAX_CELLS {
            return Err(workbook::too_large());
        }
        if !row.is_empty() {
            records.push(row);
        }
        Ok(())
    }) {
        if error.code == "inbox_invalid_quotes" {
            return Candidate::ask("unknown", "review_rows");
        }
        return Candidate::blocked("limit");
    }
    table(Some(text), records, skip)
}

enum Recognized {
    Nothing,
    Several,
    Provider(Format),
}

fn recognize(names: &BTreeSet<String>) -> Recognized {
    let mut found = Recognized::Nothing;
    for &(format, signature) in SIGNATURES {
        if signature.iter().all(|&column| names.contains(column)) {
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

/// CoinTracking's transaction export names all three currency columns
/// "Cur.". Each follows the amount it belongs to, and gets the name its
/// import template and the reader use.
fn cointracking_names(header: &mut [String]) -> bool {
    let is = |cell: &String, name: &str| river::column(cell) == name;
    let columns = ["buy", "sell", "fee"].map(|name| {
        let at = header.iter().position(|cell| is(cell, name))?;
        (header.get(at + 1))
            .is_some_and(|cell| is(cell, "cur."))
            .then_some(at)
    });
    let currencies = header.iter().filter(|cell| is(cell, "cur.")).count();
    let [Some(buy), Some(sell), Some(fee)] = columns else {
        return false;
    };
    if currencies != 3 || !header.iter().any(|cell| is(cell, "type")) {
        return false;
    }
    for (at, amount, currency) in [
        (buy, "Buy Amount", "Buy Currency"),
        (sell, "Sell Amount", "Sell Currency"),
        (fee, "Fee", "Fee Currency"),
    ] {
        header[at] = amount.into();
        header[at + 1] = currency.into();
    }
    if let Some(group) = header.iter_mut().find(|cell| is(cell, "group")) {
        *group = "Trade-Group".into();
    }
    true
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
    platform_csv::visit_inbox(
        text,
        MAX_COLUMNS,
        Some(native_delimiter(format, text)),
        |row| {
            if !row.is_empty() && expected.next() != Some(&row) {
                return Err(workbook::too_large());
            }
            Ok(())
        },
    )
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

fn table(text: Option<&str>, mut records: Vec<Vec<String>>, skip: bool) -> Candidate {
    let total = records.len();
    records.retain(|r| r.iter().any(|cell| !cell.trim().is_empty()));
    // Its other reader does not know those names, so no path is saved for it.
    let headings = records.iter_mut().take(MAX_TITLE_ROWS);
    let mut trimmed = { headings }.any(|row| cointracking_names(row));
    // A title or note above the table is no part of it.
    if let Some(start) = records
        .iter()
        .take(MAX_TITLE_ROWS)
        .position(|row| matches!(recognize(&names(row)), Recognized::Provider(_)))
    {
        records.drain(..start);
    }
    let Some(header) = records.first() else {
        return unknown();
    };
    let size: usize = header.iter().map(String::len).sum();
    if size > 4096 || size * records.len() > MAX_HEADINGS {
        return Candidate::blocked("limit");
    }
    let names = names(header);
    let count = records.len() - 1;
    let recognized = recognize(&names);
    let format = match recognized {
        Recognized::Several => return Candidate::ask("unknown", "ambiguous"),
        Recognized::Provider(_) if bank(&names) => return Candidate::ask("unknown", "ambiguous"),
        Recognized::Provider(format) => format,
        Recognized::Nothing => {
            return match unknown_table(&records) {
                Some((at, format, reason)) => {
                    Candidate::ask(format, reason).with_rows(records.len() - at - 1)
                }
                // Any other table the column matching can show.
                None => match text.and_then(table_match::heading) {
                    // It splits rows whose amounts have a comma correctly.
                    Some((header, rows)) if bank(&self::names(&header)) => {
                        Candidate::ask("bank_csv", "review_evidence").with_rows(rows)
                    }
                    Some((_, rows)) => {
                        Candidate::ask(Format::Ledger.name(), "map_columns").with_rows(rows)
                    }
                    None => unknown(),
                },
            };
        }
    };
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
            && blanks.iter().any(|&i| {
                records[1..]
                    .iter()
                    .any(|r| r.get(i).is_some_and(|v| !v.trim().is_empty()))
            })
    {
        return Candidate::ask(format.name(), "ambiguous").with_rows(count);
    }
    if count == 0 {
        return Candidate::issue(format, 0, None, "empty");
    }
    // A missing or extra cell may have shifted every value after it.
    let mut shifted = BTreeSet::new();
    for (index, row) in records.iter_mut().enumerate().skip(1) {
        if row.len() > width && row[width..].iter().all(|cell| cell.trim().is_empty()) {
            row.truncate(width);
            trimmed = true;
        }
        if row.len() != width {
            shifted.insert(index);
        }
    }
    let hash = Some(table_hash(&records));
    let can_skip = one_by_one(format);
    let mut unreadable = 0;
    let mut drop = |records: &mut Vec<Vec<String>>, rows: &BTreeSet<usize>| {
        let mut at = 0..;
        records.retain(|_| !rows.contains(&at.next().expect("a row")));
        unreadable += rows.len();
    };
    if let Some(&first) = shifted.first() {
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
            validate(format, text, &records)
        };
        item.native = own.is_some();
        item.text = rewritten;
        // A row is only left out alone where no other row belongs to it.
        item.can_skip = can_skip
            && item.reason == "review_rows"
            && item.issue.is_some_and(|(row, _)| row.is_some());
        if !(skip && item.can_skip) {
            break item;
        }
        let alone = issues::unreadable(format, &records);
        let named = item.issue.and_then(|(row, _)| row).into_iter().collect();
        drop(&mut records, if alone.is_empty() { &named } else { &alone });
        trimmed = true;
    };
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
fn validate(format: Format, text: &str, records: &[Vec<String>]) -> Candidate {
    let count = records.len() - 1;
    let attempt = |scope| {
        let input = Input {
            text,
            table: format.migration().then_some(records),
        };
        let target = tax_platform::Target { scope, wallet: "" };
        read(format, input, Some(target))
    };
    let skips = |reading: &Reading| {
        reading
            .tally
            .as_ref()
            .is_some_and(|tally| !assets::Preview::from_tally(tally).other.is_empty())
    };
    let bitcoin = match attempt(assets::Scope::Bitcoin) {
        // Only a fallback for the wider reading below.
        Ok(reading) if skips(&reading) => Ok((reading, true)),
        read => read
            .and_then(Reading::normalized)
            .map(|reading| (reading, false)),
    };
    let (reading, crypto) = match bitcoin {
        Ok((reading, false)) => (reading, false),
        bitcoin => {
            let wide = attempt(assets::Scope::Crypto).and_then(Reading::normalized);
            // Where the other coins cannot be read exactly, the bitcoin in
            // the same export still can, and the rest is left out by count.
            let narrow = |bitcoin: Result<(Reading, bool), AppError>| {
                let reading = bitcoin.ok()?.0.normalized().ok()?;
                (!reading.records.is_empty()).then_some(reading)
            };
            match wide {
                Ok(reading) => (reading, true),
                Err(error) => match narrow(bitcoin) {
                    Some(reading) => (reading, false),
                    None => {
                        let (row, reason) = issues::locate(format, records, &error);
                        return Candidate::issue(format, count, row, reason);
                    }
                },
            }
        }
    };
    if reading.records.is_empty() {
        return Candidate::issue(format, count, None, "nothing_to_import");
    }
    let reason = if crypto {
        "crypto_history"
    } else {
        "recognized"
    };
    Candidate {
        reading: Some(reading),
        crypto,
        ..Candidate::new(format.name(), "ready", reason).with_rows(count)
    }
}
