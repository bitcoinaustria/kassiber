use super::*;
use std::collections::BTreeSet;
use std::sync::OnceLock;

fn unknown() -> Candidate {
    Candidate::new("unknown", "unsupported", "unknown")
}

/// Plain output descriptor exports may have whole-line comments. Discard
/// those locally. Every remaining line must itself be a public descriptor,
/// including both branches of a Sparrow export. Never search a backup or
/// arbitrary text for a usable substring.
pub(super) fn public_export(text: &str) -> Option<String> {
    use miniscript::{Descriptor, DescriptorPublicKey};
    let mut lines = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if lines.len() == 3 || !line.contains('(') {
            return None;
        }
        let descriptor = line.parse::<Descriptor<DescriptorPublicKey>>().ok()?;
        descriptor.sanity_check().ok()?;
        lines.push(descriptor.to_string());
    }
    if lines.is_empty() {
        return None;
    }
    let material = lines.join("\n");
    let config = crate::material::normalize(&material, &Value::Null).ok()?;
    let public = crate::descriptors::encode_public(&config)?;
    let check = |value: &str| crate::preview::preview(&json!({"wallet_material":value}));
    (check(&material).ok()? == check(&public).ok()?).then_some(public)
}

/// MVStore is also used by other software. This hint can only open an empty
/// public export form, never the selected database.
pub(super) fn possible_sparrow_database(path: &Path, bytes: &[u8]) -> bool {
    bytes.starts_with(b"H:2,")
        && bytes[..bytes.len().min(256)]
            .windows(10)
            .any(|s| s == b"blockSize:")
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.ends_with(".mv.db"))
}

fn private_marker(text: &str) -> bool {
    static PRIVATE: OnceLock<regex::Regex> = OnceLock::new();
    PRIVATE
        .get_or_init(|| {
            regex::Regex::new(concat!(
                r"(?i)(?:[xtyuzv]prv|\b(?:seed|mnemonic|passphrase|password|",
                r"encrypted[_ -]?(?:secret|seed)|private[_ -]?key|api[_ -]?(?:key|secret))\b)"
            ))
            .unwrap()
        })
        .is_match(text)
}

/// Only a single, complete table can use the same tax reader as a delimited
/// export. Keep the exact stored decimal text, never the displayed value.
fn spreadsheet(book: workbook::Workbook) -> Candidate {
    use workbook::{CellKind, SheetKind, SheetState};
    let mapping = || Candidate::ask(Format::Ledger.name(), "map_columns");
    if workbook::Artifacts::extract(&book).contains_wallet_material(&book)
        || book.sheets.iter().any(|sheet| {
            sheet
                .rows
                .values()
                .flat_map(|r| r.values())
                .any(|cell| private_marker(&cell.text))
        })
    {
        return Candidate::blocked("private_material");
    }
    let [sheet] = book.sheets.as_slice() else {
        return mapping();
    };
    if !sheet.plain_grid
        || sheet.state != SheetState::Visible
        || sheet.kind != SheetKind::Worksheet
        || book.not_read.iter().any(|n| n.what != "formatting")
        || !sheet.not_read.is_empty()
        || sheet.hidden_rows != 0
        || !sheet.merged.is_empty()
        || !sheet.comments.is_empty()
        || !sheet.hyperlinks.is_empty()
    {
        return mapping();
    }
    let Some(range) = sheet.used_range() else {
        return mapping();
    };
    let width = range.last_column;
    if range.first_row != 1
        || range.first_column != 1
        || range.last_row != sheet.rows.len()
        || width > 128
        || range.last_row > 20001
        || width * range.last_row > 250000
        || sheet.rows[&1].len() != width
    {
        return mapping();
    }
    let mut records = Vec::with_capacity(range.last_row);
    let mut budget = MAX_FILE as usize;
    for (&row, cells) in &sheet.rows {
        let mut values = vec![String::new(); width];
        for (&column, cell) in cells {
            let value = match cell.kind {
                CellKind::Text => &cell.text,
                CellKind::Number if row > 1 => &cell.text,
                CellKind::Date
                    if row > 1
                        && matches!(
                            river::column(&sheet.rows[&1][&column].text).as_str(),
                            "date" | "date (utc)"
                        ) =>
                {
                    let Some(iso) = &cell.iso else {
                        return mapping();
                    };
                    iso
                }
                _ => return mapping(),
            };
            if value.len() > budget
                || value.len() > 65536
                || value.contains('\0')
                || cell.has_formula()
            {
                return mapping();
            }
            budget -= value.len();
            values[column - 1] = value.clone();
        }
        records.push(values);
    }
    let candidate = table(None, records);
    if matches!(candidate.format, "cointracking_csv" | "blockpit_csv")
        || candidate.status == "blocked"
    {
        candidate
    } else {
        mapping()
    }
}

pub(super) fn has_zip_header(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

pub(super) fn classify(bytes: &[u8]) -> Candidate {
    // Header recognition is routing only. Sparrow hot keystores omit
    // the xpub, so the owner chooses the passphrase in Sparrow itself.
    if bytes.len() >= 40
        && bytes.starts_with(b"H2encrypt\n")
        && bytes.get(18..24) == Some(b"SPRW1\n")
    {
        return Candidate::ask("sparrow_wallet", "unlock_sparrow");
    }
    if bytes.len() > 28 && bytes.starts_with(b"U1BSVz") {
        use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
        if STANDARD
            .decode(&bytes[..28])
            .is_ok_and(|header| header.len() == 21 && header.starts_with(b"SPRW1"))
        {
            return Candidate::ask("sparrow_wallet", "unlock_sparrow");
        }
    }
    if has_zip_header(bytes) {
        let Ok(book) = workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".to_owned())
        else {
            return Candidate::blocked("unsupported_archive");
        };
        return spreadsheet(book);
    }
    if bytes.starts_with(b"%PDF-")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
    {
        return Candidate::ask("document", "review_evidence");
    }
    let Ok(text) = csv::utf8(bytes) else {
        return Candidate::blocked("opaque_backup");
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return unknown();
    }
    if trimmed.starts_with('{') {
        if trimmed.contains("\"keystores\"")
            && trimmed.contains("\"scriptType\"")
            && trimmed.contains("\"policyType\"")
        {
            return Candidate::ask("sparrow_wallet", "check_sparrow");
        }
        if (trimmed.contains("\"wallet_type\"") && trimmed.contains("\"keystore\""))
            || (trimmed.contains("\"descriptor\"")
                && ["\"xprv\"", "\"seed\"", "\"private_key\"", "\"mnemonic\""]
                    .iter()
                    .any(|k| trimmed.contains(k)))
        {
            return match reader::read(trimmed.as_bytes()) {
                Some(public) => Candidate {
                    public: Some(public),
                    ..Candidate::ask("wallet_material", "public_only")
                },
                None => Candidate::blocked("private_material"),
            };
        }
    }
    if text.len() <= 65536 && trimmed.contains('(') {
        if let Some(public) = public_export(trimmed) {
            return Candidate {
                public: Some(public),
                ..Candidate::ask("wallet_material", "setup_wallet")
            };
        }
    }
    if private_marker(text) {
        return Candidate::blocked("private_material");
    }
    let masked = workbook::keys::masked(text);
    if masked != text {
        return Candidate::blocked("private_material");
    }
    if trimmed.starts_with(['{', '[']) && trimmed.contains("\"datetime\"") {
        if let Some(count) = super::super::wasabi::history_count(trimmed) {
            if count > 20_000 {
                return Candidate::blocked("limit");
            }
            return Candidate::ask(Format::Wasabi.name(), "review_rows").with_rows(count);
        }
    }
    if trimmed.starts_with('{') {
        let mut count = 0;
        for line in trimmed.lines().filter(|l| !l.trim().is_empty()) {
            if line.len() > 65536 || count >= 20000 {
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
    if !text.contains([',', ';', '\t', '|']) {
        return unknown();
    }
    delimited(text)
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

/// Additional requirements for a direct, unambiguous handoff. These
/// checks never replace the native provider's validation of every row.
fn complete_export(format: Format, records: &[Vec<String>]) -> bool {
    let header = &records[0];
    let data = &records[1..];
    let column = |key| header.iter().position(|name| river::column(name) == key);
    match format {
        Format::BinanceHistory => column("user_id").is_some_and(|id| {
            let user = data[0][id].trim();
            !user.is_empty() && data.iter().all(|row| row[id].trim() == user)
        }),
        Format::Bitstamp => {
            column("account").is_some_and(|i| data.iter().all(|row| !row[i].trim().is_empty()))
        }
        Format::Bitcoinde => column("währung")
            .or_else(|| column("currency"))
            .is_some_and(|i| {
                data.iter()
                    .all(|row| row[i].trim().eq_ignore_ascii_case("btc"))
            }),
        Format::Bitvavo => column("status").is_some_and(|i| {
            data.iter().all(|row| {
                let status = row[i].trim();
                status.eq_ignore_ascii_case("completed")
                    || status.eq_ignore_ascii_case("distributed")
            })
        }),
        Format::LedgerLive => column("operation date")
            .is_some_and(|i| data.iter().all(|row| !row[i].trim().is_empty())),
        _ => true,
    }
}

fn delimited(text: &str) -> Candidate {
    let mut records = Vec::new();
    let mut cells = 0;
    if let Err(error) = platform_csv::visit_inbox(text, 128, None, |row| {
        cells += row.len();
        if records.len() >= 20001 || cells > 250000 {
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
    table(Some(text), records)
}

fn table(text: Option<&str>, records: Vec<Vec<String>>) -> Candidate {
    let mut item = validate_table(text, &records);
    if item.status == "ready" && matches!(item.format, "cointracking_csv" | "blockpit_csv") {
        item.tax_table = Some(records);
    }
    item
}

fn validate_table(text: Option<&str>, records: &[Vec<String>]) -> Candidate {
    let Some(header) = records.first() else {
        return unknown();
    };
    let size: usize = header.iter().map(String::len).sum();
    if size > 2048 || size * records.len() > 4 * 1024 * 1024 {
        return Candidate::blocked("limit");
    }
    let names: BTreeSet<_> = header.iter().map(|h| river::column(h)).collect();
    let mut matched = None;
    for &(format, signature) in SIGNATURES {
        if signature.iter().all(|&column| names.contains(column)) {
            if matched.is_some_and(|old| old != format) {
                return Candidate::ask("unknown", "ambiguous");
            }
            matched = Some(format);
        }
    }
    let count = records.len() - 1;
    let bank = ["booking date", "buchungstag", "buchungsdatum"]
        .iter()
        .any(|key| names.contains(*key))
        && (["amount", "betrag", "debit", "credit", "soll", "haben"]
            .iter()
            .any(|key| names.contains(*key))
            || names.iter().any(|name| name.starts_with("betrag (")));
    if bank {
        if matched.is_some() {
            return Candidate::ask("unknown", "ambiguous");
        }
        return Candidate::ask("bank_csv", "review_evidence").with_rows(count);
    }
    let Some(format) = matched else {
        let (map, _) = ledger::infer_columns(header);
        if !map["date"].is_null()
            && ["amount", "sent", "received"]
                .iter()
                .any(|key| !map[*key].is_null())
        {
            return Candidate::ask(Format::Ledger.name(), "map_columns").with_rows(count);
        }
        return unknown();
    };
    let review = || Candidate::ask(format.name(), "review_rows").with_rows(count);
    let blanks = header
        .iter()
        .enumerate()
        .filter(|(_, h)| h.trim().is_empty())
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if names.len() + blanks.len().saturating_sub(1) != header.len()
        || (format != Format::CoinosV3 || blanks.len() > 1)
            && blanks.iter().any(|&i| {
                records[1..]
                    .iter()
                    .any(|r| r.get(i).is_some_and(|v| !v.trim().is_empty()))
            })
    {
        return Candidate::ask(format.name(), "ambiguous");
    }
    if count == 0
        || records
            .iter()
            .any(|r| r.len() != header.len() || r.iter().all(|s| s.trim().is_empty()))
    {
        return review();
    }
    if format == Format::Bisq {
        return Candidate::ask(format.name(), "choose_timezone").with_rows(count);
    }
    if !supports_handoff(format) {
        return review();
    }
    if format.migration() {
        // Alternative spellings of a logical column must never silently
        // take precedence over a competing fee, date or transaction ID.
        if tax_platform::ambiguous_columns(format, &names) {
            return Candidate::ask(format.name(), "ambiguous");
        }
    } else {
        let Some(text) = text else { return review() };
        // Verify that the exact native CSV dialect and the bounded probe
        // agree on every field before authorizing a second parser.
        let delimiter = if format == Format::Bitcoinde {
            ';'
        } else {
            ','
        };
        let mut expected = records.iter();
        if platform_csv::visit_inbox(text, 128, Some(delimiter), |row| {
            if !row.is_empty() && expected.next() != Some(&row) {
                return Err(workbook::too_large());
            }
            Ok(())
        })
        .is_err()
            || expected.next().is_some()
            || text.starts_with(['\r', '\n'])
            || !complete_export(format, records)
        {
            return review();
        }
    }
    let parse = |scope| {
        screened_rows(
            format,
            text.unwrap_or_default(),
            Some(records),
            tax_platform::Target { scope, wallet: "" },
        )
    };
    let crypto = || {
        let Ok((rows, tally)) = parse(assets::Scope::Crypto) else {
            return review();
        };
        let scope = assets::Preview::from_tally(&tally);
        if rows.is_empty()
            || (format == Format::LedgerLive && rows.len() != count)
            || !scope.unread.is_empty()
            || !scope.excluded.is_empty()
            || !scope.other.is_empty()
        {
            return review();
        }
        Candidate {
            parsed: rows,
            table_hash: Some(table_hash(records)),
            ..Candidate::new(format.name(), "ready", "crypto_history").with_rows(count)
        }
    };
    let Ok((rows, tally)) = parse(assets::Scope::Bitcoin) else {
        return crypto();
    };
    let scope = assets::Preview::from_tally(&tally);
    if !scope.other.is_empty() {
        return crypto();
    }
    // Binance groups the sides of each spot trade and reconciles internal
    // moves. Bitcoin.de combines withdrawal fees and omits registration.
    let grouped = matches!(format, Format::BinanceHistory | Format::Bitcoinde);
    if rows.is_empty()
        || (!grouped && rows.len() != count)
        || !scope.excluded.is_empty()
        || !scope.unread.is_empty()
    {
        return review();
    }
    Candidate {
        parsed: rows,
        table_hash: Some(table_hash(records)),
        ..Candidate::new(format.name(), "ready", "recognized").with_rows(count)
    }
}
