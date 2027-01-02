//! Why a recognized export cannot be planned yet: which row, and one fixed
//! code. A reader's message can quote the file, so it never leaves here.
use super::*;
use std::sync::OnceLock;

pub(super) fn detail(row: Option<usize>, reason: &str) -> Value {
    match row {
        Some(row) => json!({"row": row, "reason": reason}),
        None => json!({"reason": reason}),
    }
}

/// A spreadsheet wrote the file again with its own numbers. The provider's
/// reader cannot tell `1,234` apart, the column match asks.
pub(super) const DECIMAL_COMMA: &str = "decimal_comma";

pub(super) fn decimal_header(name: &str) -> bool {
    let header = river::column(name).replace('_', " ");
    let header = header.as_str();
    matches!(
        header,
        "amount"
            | "fee"
            | "fees"
            | "quantity"
            | "price"
            | "total"
            | "value"
            | "cost"
            | "volume"
            | "change"
            | "subtotal"
            | "commission"
            | "betrag"
            | "menge"
            | "gebühr"
            | "kurs"
            | "einheiten"
            | "amount asset"
            | "amount fiat"
            | "buy amount"
            | "sell amount"
            | "fee amount"
            | "sent amount"
            | "received amount"
            | "in amount"
            | "out amount"
            | "amount btc"
            | "btc amount"
            | "amount (btc)"
            | "amount (eur)"
            | "amount (usd)"
            | "market price"
            | "spot price"
            | "unit price"
            | "transaction fee"
            | "network fee"
            | "fee (btc)"
            | "fee (eur)"
            | "fee (usd)"
            | "fee usd"
            | "fee eur"
            | "fee btc"
    )
}

/// A provider refused decimal commas. Only rewrite unambiguous amounts,
/// never identifiers, free text, integer denominations or a lone 1,234.
/// The provider still checks precision, fees, side, row groups and scope.
pub(super) fn decimal_columns(records: &mut [Vec<String>]) -> bool {
    let Some((headers, rows)) = records.split_first_mut() else {
        return false;
    };
    let mut changed = false;
    for (index, name) in headers.iter().enumerate() {
        if !decimal_header(name) {
            continue;
        }
        for row in &mut *rows {
            let Some(cell) = row.get_mut(index) else {
                continue;
            };
            let text = cell.trim();
            let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
            let Some((whole, part)) = unsigned.split_once(',') else {
                continue;
            };
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let mut groups = whole.split('.');
            let first = groups.next().unwrap_or_default();
            if !digits(first) || !digits(part) {
                continue;
            }
            if whole.contains('.') {
                if first.len() > 3 || !groups.all(|g| g.len() == 3 && digits(g)) {
                    continue;
                }
            } else if part.len() == 3 && whole != "0" {
                continue;
            }
            *cell = text.replace('.', "").replace(',', ".");
            changed = true;
        }
    }
    changed
}

/// What an error's own words (never a quoted value) are about.
fn topic(message: &str) -> &'static str {
    static QUOTED: OnceLock<regex::Regex> = OnceLock::new();
    let message = QUOTED
        .get_or_init(|| regex::Regex::new(r#"'[^']*'|"[^"]*"|\([^)]*\)"#).expect("static pattern"))
        .replace_all(message, "")
        .to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| message.contains(word));
    if says(&["another account"]) {
        "other_account"
    } else if says(&["decimal comma"]) {
        DECIMAL_COMMA
    } else if says(&[
        "more fields",
        "more cells",
        "fewer cells",
        "required columns",
    ]) {
        "columns"
    } else if says(&["needs the", "shows it was a spot trade"]) {
        "companion"
    } else if says(&["date", "timestamp", "time ", "occurred_at"]) {
        "date"
    } else if says(&[
        "unsupported",
        "does not map",
        "needs review",
        "status",
        "type",
    ]) {
        "type"
    } else if says(&["fee"]) {
        "fee"
    } else if says(&[
        "amount",
        "decimal",
        "number",
        "millisatoshi",
        "btc",
        "too large",
    ]) {
        "amount"
    } else if says(&["asset", "currency", "coin"]) {
        "asset"
    } else {
        "other"
    }
}

/// A fixed code from a preview row, back as one of ours.
pub(super) fn known(reason: &str) -> &'static str {
    [
        "date",
        "amount",
        "fee",
        "price",
        "asset",
        "type",
        "columns",
        DECIMAL_COMMA,
        "review_evidence",
        "wallet_export",
        "match_labels",
        "own_wallet_file",
        "choose_timezone",
    ]
    .into_iter()
    .find(|code| *code == reason)
    .unwrap_or("other")
}

/// The row an error names itself: "row 3" counts data rows, "line 4" counts
/// the heading too.
pub(super) fn named(message: &str) -> Option<usize> {
    static ROW: OnceLock<regex::Regex> = OnceLock::new();
    let found = ROW
        .get_or_init(|| regex::Regex::new(r"(?i)\b(row|line) (\d{1,6})\b").expect("static pattern"))
        .captures(message)?;
    let number: usize = found[2].parse().ok()?;
    if found[1].eq_ignore_ascii_case("line") {
        number.checked_sub(1)
    } else {
        Some(number)
    }
}

/// [`stopped`], and whether the numbers were rewritten with a decimal comma.
pub(super) fn locate(
    format: Format,
    records: &[Vec<String>],
    error: &AppError,
) -> (Option<usize>, &'static str) {
    static COMMA: OnceLock<regex::Regex> = OnceLock::new();
    let (row, reason) = stopped(format, records, error);
    let comma = COMMA.get_or_init(|| {
        regex::Regex::new(r"^\s*[-+(]?[^\d\s,.]{0,4}\s*[\d. ]*,\d+\s*[^\d\s,.]{0,4}\)?\s*$")
            .expect("static pattern")
    });
    let rows = match row {
        Some(row) => &records[row..=row],
        None => &records[1..],
    };
    let written = |cell: &String| comma.is_match(cell);
    if matches!(reason, "amount" | "fee")
        && rows.iter().any(|cells| {
            if matches!(format, Format::Kraken) {
                return records[0]
                    .iter()
                    .zip(cells)
                    .any(|(name, cell)| name == reason && written(cell));
            }
            cells.iter().any(written)
        })
    {
        return (row, DECIMAL_COMMA);
    }
    (row, reason)
}

/// The first data row (from one) that stops the whole export, and what it is
/// about. `None` where the readers judge several rows together and none of
/// them stands out.
fn stopped(
    format: Format,
    records: &[Vec<String>],
    error: &AppError,
) -> (Option<usize>, &'static str) {
    let reason = topic(&error.message);
    let known = |row: &usize| (1..records.len()).contains(row);
    if let Some(row) = named(&error.message).filter(known) {
        return (Some(row), reason);
    }
    if matches!(reason, "other_account" | "companion") {
        return (None, reason);
    }
    // A provider names its own record id instead of a position.
    let mut quoted = records.iter().enumerate().skip(1).filter(|(_, row)| {
        row.iter()
            .map(|cell| cell.trim())
            .any(|cell| cell.len() >= 6 && error.message.contains(cell))
    });
    if let (Some((row, _)), None) = (quoted.next(), quoted.next()) {
        return (Some(row), reason);
    }
    // Readers that take one row at a time fail on exactly the rows they
    // cannot read alone.
    if !detect::one_by_one(format) {
        return (None, reason);
    }
    if let Some((row, topic)) = alone(format, records).next() {
        return (Some(row), topic);
    }
    (None, reason)
}

fn read_row(format: Format, header: &[String], record: &[String]) -> Result<Reading, AppError> {
    let target = tax_platform::Target {
        scope: assets::Scope::Crypto,
        wallet: "",
    };
    let table = [header.to_vec(), record.to_vec()];
    let alone = detect::written(format, &table);
    let input = Input {
        text: &alone,
        table: format.migration().then_some(&table[..]),
    };
    read(format, input, Some(target)).and_then(Reading::normalized)
}

/// Probe each independent row with its provider. Identical consecutive rows
/// have the same verdict in isolation. Keep every position for the receipt.
fn probes(
    format: Format,
    records: &[Vec<String>],
) -> impl Iterator<Item = (usize, Result<bool, &'static str>)> + '_ {
    let header = &records[0];
    records[1..]
        .chunk_by(|a, b| a == b)
        .flat_map(move |run| {
            let result = if run[0].len() == header.len() {
                read_row(format, header, &run[0])
                    .map(|r| !r.records.is_empty())
                    .map_err(|error| topic(&error.message))
            } else {
                Err("columns")
            };
            std::iter::repeat_n(result, run.len())
        })
        .enumerate()
        .map(|(i, result)| (i + 1, result))
}

/// A readable fiat deposit or a cancelled order is no reason to offer a
/// partial import. Stop at the first independent movement.
pub(super) fn has_other_movement(format: Format, records: &[Vec<String>], bad: usize) -> bool {
    probes(format, records).any(|(row, result)| row != bad && result == Ok(true))
}

/// The rows such a reader cannot read alone, each with what it is about.
fn alone(
    format: Format,
    records: &[Vec<String>],
) -> impl Iterator<Item = (usize, &'static str)> + '_ {
    probes(format, records).filter_map(|(row, result)| result.err().map(|why| (row, why)))
}

pub(super) fn unreadable(
    format: Format,
    records: &[Vec<String>],
) -> std::collections::BTreeSet<usize> {
    alone(format, records).map(|(row, _)| row).collect()
}

/// What the user has to decide when the import itself refuses the file.
pub(super) fn need(error: &AppError) -> (&'static str, &'static str) {
    match error.code.as_str() {
        "import_changed_rows" => ("overlap", "changed_rows"),
        super::super::WALLET_KIND_MISMATCH
        | "migration_wallet_kind_required"
        | "wallet_key_missing" => ("wallet", "wrong_wallet"),
        _ => {
            let message = error.message.as_str();
            if message.contains("conflicts with an earlier transaction") {
                ("overlap", "conflict")
            } else if message.starts_with("This wallet syncs") {
                ("wallet", "wrong_wallet")
            } else if message.contains("asset scope")
                || error
                    .hint
                    .as_ref()
                    .is_some_and(|hint| hint.contains("asset_scope"))
            {
                ("wallet", "asset_scope")
            } else if error.code == "conflict" {
                ("review", "earlier_import")
            } else if message.starts_with("Imported price currency") {
                ("review", "currency")
            } else if message.contains("etwork") {
                ("review", "network")
            } else {
                match topic(message) {
                    "other_account" => ("wallet", "other_account"),
                    reason => ("rows", reason),
                }
            }
        }
    }
}
