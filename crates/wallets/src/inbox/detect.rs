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
    let public = crate::interchange::output_descriptor(&config).ok()?;
    let check = |value: &str| crate::preview::preview(&json!({"wallet_material":value}));
    (check(&material).ok()? == check(&public).ok()?).then_some(public)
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
    if bytes.starts_with(b"PK\x03\x04") {
        let Ok(book) = workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".to_owned())
        else {
            return Candidate::blocked("unsupported_archive");
        };
        if workbook::Artifacts::extract(&book).contains_wallet_material(&book) {
            return Candidate::blocked("private_material");
        }
        return Candidate::ask(Format::Ledger.name(), "map_columns");
    }
    if bytes.starts_with(b"%PDF-")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
    {
        return Candidate::ask("document", "review_evidence");
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Candidate::blocked("opaque_backup");
    };
    if text.contains('\0') {
        return Candidate::blocked("opaque_backup");
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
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
    static PRIVATE: OnceLock<regex::Regex> = OnceLock::new();
    let private = PRIVATE.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?i)(?:[xtyuzv]prv|\b(?:seed|mnemonic|passphrase|password|",
            r"encrypted[_ -]?(?:secret|seed)|private[_ -]?key|api[_ -]?(?:key|secret))\b)"
        ))
        .unwrap()
    });
    if private.is_match(text) {
        return Candidate::blocked("private_material");
    }
    let masked = workbook::keys::masked(text);
    if masked != text {
        if text.len() <= 65536
            && !masked.contains("[redacted-private-key]")
            && !masked.contains("[redacted-secret]")
            && !masked.contains("[withheld:")
            && crate::preview::preview(&json!({"wallet_material":trimmed})).is_ok()
        {
            return Candidate::ask("wallet_material", "setup_wallet");
        }
        return Candidate::blocked("private_material");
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

fn delimited(text: &str) -> Candidate {
    let mut records = Vec::new();
    let mut cells = 0;
    if let Err(error) = platform_csv::visit_inbox(text, 128, false, |row| {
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
    if names.len() != header.len() || names.contains("") && format != Format::CoinosV3 {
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
    if !matches!(
        format,
        Format::CoinTracking | Format::Blockpit | Format::Bitstamp
    ) {
        return review();
    }
    if format == Format::Bitstamp {
        let Some(account) = header
            .iter()
            .position(|key| river::column(key) == "account")
        else {
            return review();
        };
        if records[1..]
            .iter()
            .any(|row| row[account].trim().is_empty())
        {
            return review();
        }
        let mut expected = records.iter();
        if platform_csv::visit_inbox(text, 128, true, |row| {
            if !row.is_empty() && expected.next() != Some(&row) {
                return Err(workbook::too_large());
            }
            Ok(())
        })
        .is_err()
            || expected.next().is_some()
            || text.starts_with(['\r', '\n'])
        {
            return review();
        }
    }
    let parse = |scope| {
        if format == Format::Bitstamp {
            exchange_api::bitstamp::preview_rows(csv::rows(text)?, scope, "")
        } else {
            tax_platform::parse_table(
                platform_csv::table(records.clone()),
                format,
                Some(tax_platform::Target { scope, wallet: "" }),
            )
        }
    };
    let crypto = || {
        let Ok((rows, tally)) = parse(assets::Scope::Crypto) else {
            return review();
        };
        let scope = assets::Preview::from_tally(&tally);
        if rows.is_empty()
            || !scope.unread.is_empty()
            || !scope.excluded.is_empty()
            || !scope.other.is_empty()
        {
            return review();
        }
        Candidate {
            parsed: rows,
            table_hash: Some(table_hash(&records)),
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
    if rows.len() != count || !scope.excluded.is_empty() || !scope.unread.is_empty() {
        return review();
    }
    Candidate {
        parsed: rows,
        table_hash: Some(table_hash(&records)),
        ..Candidate::new(format.name(), "ready", "recognized").with_rows(count)
    }
}
