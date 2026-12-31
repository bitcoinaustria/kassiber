use super::exchange::Columns;
use super::river::{abs, arithmetic, nonnegative, positive, repr, truth, zero};
use super::*;
use assets::{Scope, Tally};
use std::collections::BTreeSet;

pub(super) mod blockpit;
pub(super) mod cointracking;
use blockpit::BLOCKPIT;
use cointracking::COINTRACKING;

struct Platform {
    normalize_type: fn(String) -> String,
    name: &'static str,
    required: &'static [&'static str],
    incoming_asset: &'static [&'static str],
    incoming_amount: &'static [&'static str],
    outgoing_asset: &'static [&'static str],
    outgoing_amount: &'static [&'static str],
    fee_asset: &'static [&'static str],
    fee_amount: &'static [&'static str],
    date: &'static [&'static str],
    kind: &'static [&'static str],
    counterparty: &'static [&'static str],
    txid: &'static [&'static str],
    note: [&'static [&'static str]; 2],
}
const HISTORY: Platform = Platform {
    name: "Transaction history",
    ..COINTRACKING
};
fn platform(format: Format) -> &'static Platform {
    match format {
        Format::Blockpit => &BLOCKPIT,
        Format::History(_) => &HISTORY,
        _ => &COINTRACKING,
    }
}

/// Recover the original venue and trade reference from a retained export.
/// A subsequent valuation can replace the book's pricing reference.
/// An optional note on a referenced trade can change without altering the
/// original legs. Keep the note on the stored row and omit it in comparisons.
pub(super) fn trade_reference(format: Format, raw: &mut Json) -> Option<(String, String)> {
    let source = platform(format);
    let columns = Columns::new(&csv::Row {
        headers: raw.as_object()?.keys().cloned().collect(),
        data: raw.clone(),
        rest: None,
        original: None,
    });
    let venue = columns
        .opt(source.counterparty)
        .unwrap_or_else(|| source.name.into());
    let id = columns.opt(source.txid)?;
    raw.as_object_mut()?.retain(|key, _| {
        !matches!(
            river::column(key).as_str(),
            "comment" | "comments" | "comment (optional)"
        )
    });
    Some((venue.to_lowercase(), id))
}

/// The dedicated reader accepts several export versions. An inbox file
/// with two competing spellings of one input needs explicit review.
pub(super) fn ambiguous_columns(
    format: Format,
    names: &std::collections::BTreeSet<String>,
) -> bool {
    let p = platform(format);
    [
        p.date,
        p.fee_asset,
        p.fee_amount,
        p.txid,
        p.note[0],
        p.note[1],
    ]
    .into_iter()
    .any(|aliases| {
        aliases
            .iter()
            .filter(|name| names.contains(&river::column(name)))
            .nth(1)
            .is_some()
    })
}

pub(super) const FIAT: &[&str] = kassiber_transactions::FIAT_CODES;
fn fail(message: impl Into<String>, hint: &str) -> AppError {
    AppError::new("validation", message).with_hint(hint)
}
pub(super) fn number(
    value: Option<String>,
    field: &str,
    label: &str,
) -> Result<Option<PriceNumber>, AppError> {
    number_in(value, field, label, None)
}

/// Python's `_GENERIC_LEDGER_CURRENCY_SYMBOLS`, in alternation order.
const UNIT_SYMBOLS: [&str; 13] = [
    "$", "€", "£", "CHF", "USD", "EUR", "GBP", "L-BTC", "LBTC", "BTC", "XBT", "SATS", "SAT",
];

/// One character of `re.IGNORECASE` matching against an ASCII symbol: a
/// letter matches its case variants, and `s` also matches the long s.
fn unit_char(actual: char, symbol: char) -> bool {
    if !symbol.is_ascii_alphabetic() {
        return actual == symbol;
    }
    let lower = symbol.to_ascii_lowercase();
    let mut folded = actual.to_lowercase();
    (folded.next() == Some(lower) && folded.next().is_none()) || (lower == 's' && actual == 'ſ')
}

/// `canonical_unit` in `_generic_ledger_decimal_cell`.
fn canonical_unit(code: &str) -> String {
    if code == "SATS" || code == "SAT" {
        return "SATS".into();
    }
    match kassiber_pytext::upper(kassiber_pytext::strip(code)).as_str() {
        "BTC" | "XBT" | "XXBT" => "BTC".into(),
        "LBTC" | "L-BTC" => "LBTC".into(),
        _ => code.into(),
    }
}

/// `re.sub` over the unit symbols, case-insensitively, refusing a unit
/// that names a different asset than the cell's asset column.
fn strip_units(
    text: &str,
    field: &str,
    label: &str,
    asset: Option<&str>,
) -> Result<String, AppError> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let found = UNIT_SYMBOLS.iter().find(|symbol| {
            let symbol: Vec<char> = symbol.chars().collect();
            at + symbol.len() <= chars.len()
                && symbol
                    .iter()
                    .zip(&chars[at..])
                    .all(|(s, a)| unit_char(*a, *s))
        });
        let Some(symbol) = found else {
            out.push(chars[at]);
            at += 1;
            continue;
        };
        let width = symbol.chars().count();
        let matched: String = chars[at..at + width].iter().collect();
        let upper = kassiber_pytext::upper(&matched);
        let unit = match upper.as_str() {
            "$" => "USD".to_owned(),
            "€" => "EUR".to_owned(),
            "£" => "GBP".to_owned(),
            _ => upper,
        };
        if let Some(asset) = asset.filter(|a| !a.is_empty()) {
            if canonical_unit(&unit) != canonical_unit(asset) {
                return Err(fail(
                    format!("{label}: {field} unit {unit} does not match asset {asset}"),
                    "Use the amount unit named by the asset column; SATS and BTC have different units.",
                ));
            }
        }
        at += width;
    }
    Ok(out)
}

/// `_generic_ledger_decimal_cell(value, field, row_label, asset=asset)`.
pub(super) fn number_in(
    value: Option<String>,
    field: &str,
    label: &str,
    asset: Option<&str>,
) -> Result<Option<PriceNumber>, AppError> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let mut text = kassiber_pytext::strip(&raw).to_owned();
    let negative = text.starts_with('(') && text.ends_with(')');
    if negative {
        text = kassiber_pytext::strip(&text[1..text.len() - 1]).into();
    }
    text = strip_units(&text, field, label, asset)?;
    text = kassiber_pytext::strip(&text.replace(['\u{a0}', ' '], "")).into();
    if text.is_empty() {
        return Ok(None);
    }
    if text.contains('.') && text.contains(',') {
        text = if text.rfind('.') > text.rfind(',') {
            text.replace(',', "")
        } else {
            text.replace('.', "").replace(',', ".")
        };
    } else if text.contains(',') {
        text = if text.matches(',').count() > 1 {
            text.replace(',', "")
        } else {
            text.replace(',', ".")
        };
    } else if text.matches('.').count() > 1 {
        text = text.replace('.', "");
    }
    if negative && !text.starts_with('-') {
        text.insert(0, '-');
    }
    // A non-finite amount is "not a number" too, as in Python.
    match PriceNumber::parse(&text) {
        Ok(PriceNumber::Special(_)) => Err(()),
        parsed => parsed.map_err(|_| ()),
    }
    .map(Some)
    .map_err(|_| {
        fail(
            format!(
                "{label}: {field} is not a number ({})",
                kassiber_pytext::repr_str(&raw)
            ),
            "Use digits like 0.05000000 or 3000,00 — amounts are in BTC unless the asset is SATS.",
        )
    })
}
pub(super) fn date(value: Option<String>, index: usize) -> Result<String, AppError> {
    let text = value
        .as_deref()
        .map(kassiber_pytext::strip)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            fail(
                format!("Ledger row {index}: missing Date"),
                "Use an ISO date such as 2026-01-15, a full timestamp, or DD.MM.YYYY.",
            )
        })?;
    let candidate = crate::time::table_date(text);
    crate::time::timestamp(&candidate).map_err(|_| {
        fail(
            format!("Ledger row {index}: Date '{text}' is not a recognized date"),
            "Use ISO 2026-01-15, a full RFC3339 timestamp, or DD.MM.YYYY.",
        )
    })?;
    Ok(candidate)
}
/// A row's type, and the key its mapping matches on.
fn type_key(raw: Option<String>, provider: &Platform) -> Result<(String, String), AppError> {
    let text = raw
        .as_deref()
        .map(kassiber_pytext::strip)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::new(
                "validation",
                format!("{} row is missing its transaction type", provider.name),
            )
        })?;
    let key = river::column(text);
    let key = (provider.normalize_type)(key);
    Ok((text.to_owned(), key))
}
fn mapped(
    raw: Option<String>,
    inbound: bool,
    provider: &Platform,
) -> Result<(&'static str, &'static str, Option<&'static str>), AppError> {
    let (text, key) = type_key(raw, provider)?;
    let key = key.as_str();
    let (label,direction,kind) = match key {
        "trade" if inbound => ("Buy","inbound",Some("buy")),
        "trade" => ("Sell","outbound",Some("sell")),
        "transfer" if inbound => ("Deposit","inbound",Some("deposit")),
        "transfer" => ("Withdrawal","outbound",Some("withdrawal")),
        "deposit" => ("Deposit","inbound",Some("deposit")),
        "withdrawal" => ("Withdrawal","outbound",Some("withdrawal")),
        "gift / tip" | "gift/tip(in)" | "income (non taxable)" | "other income (non taxable)" | "airdrop (non taxable)" => ("Gift received","inbound",None),
        "mining" | "mining (commercial)" => ("Mining","inbound",Some("mining")),
        "fork" if provider.name != "CoinTracking" => ("Fork","inbound",Some("hardfork")),
        "staking" => ("Staking","inbound",Some("staking")),
        "airdrop" => ("Airdrop","inbound",Some("airdrop")),
        "lending income" => ("Lending Interest","inbound",Some("lending_interest")),
        "interest income" => ("Interest","inbound",Some("interest")),
        "income" | "reward / bonus" | "masternode" | "minting" | "dividends income" | "lp rewards" | "other income" => ("Income","inbound",Some("income")),
        "spend" | "other fee" | "other expense" => ("Spend","outbound",Some("spend")),
        "donation" => ("Donation","outbound",Some("donation")),
        "gift" | "gift(out)" | "expense (non taxable)" => ("Gift sent","outbound",Some("gift")),
        "stolen" | "stolen / hacked / fraud" => ("Stolen","outbound",Some("stolen")),
        "lost" => ("Lost","outbound",Some("lost")),
        _ => return Err(fail(format!("{} transaction type '{text}' needs review before import", provider.name),"This type has tax semantics Kassiber cannot safely infer. Filter it into a separate export or convert the reviewed row with the Generic ledger template.")),
    };
    Ok((label, direction, kind))
}
/// The wallet an import writes to (docs/plan/24-crypto-assets.md): its
/// asset scope, and its label for the hint that names the command widening
/// that scope.
#[derive(Clone, Copy)]
pub(super) struct Target<'a> {
    pub scope: Scope,
    pub wallet: &'a str,
}

/// One parse of an export. A parse without a target reads as the `bitcoin`
/// scope and names no wallet in its hints.
struct Parse<'a> {
    format: Format,
    target: Option<Target<'a>>,
    /// Rows the `bitcoin` scope left out, by ticker.
    tally: Tally,
    /// How often each swap's economics occurred so far in the file.
    swaps: BTreeMap<String, usize>,
    /// The rows whose third-currency fee an `Other Fee` row books.
    other_fees: BTreeSet<usize>,
}
/// What ties an `Other Fee` row to the trade that names the same fee:
/// the exchange, the moment, the asset and the exact quantity.
type OtherFee = (String, String, String, i64);

fn net_receipt(
    format: Format,
    asset: &str,
    amount: &PriceNumber,
    fee: &PriceNumber,
    label: &str,
) -> Result<Option<PriceNumber>, AppError> {
    if let (Format::History(_), PriceNumber::Finite(gross), PriceNumber::Finite(charged)) =
        (format, amount, fee)
    {
        return assets::net_receipt(asset, gross, charged, label);
    }
    assets::net_inbound(asset, amount, fee, label)
}

/// Whether the export's amounts already contain a fee in their own currency.
///
/// CoinTracking: "Fees in the same trade currency are already included in
/// purchase/sale values", so a send or sale states the wallet debit, a
/// receipt what arrived, and a cash leg what was paid or paid out. Its fee
/// column only informs, and a fee in a third currency moves a balance only
/// through its own `Other Fee` row.
/// <https://cointracking.freshdesk.com/en/support/solutions/articles/29000007202-entering-fees>
///
/// Blockpit: "outgoing, incoming and fee together must exactly match the
/// movement on your account": the fee comes on top of what went out and off
/// what came in.
/// <https://intercom.help/blockpit/en/articles/18487966-transfer-an-unsupported-exchange-csv-file-into-the-blockpit-excel-template-guide>
fn fee_included(format: Format) -> bool {
    #[cfg(test)]
    if FEES_ON_TOP.with(std::cell::Cell::get) {
        return false;
    }
    format == Format::CoinTracking
}

#[cfg(test)]
thread_local! {
    /// Reads CoinTracking as builds before 2026-12-23 did, so upgrade tests
    /// start from the rows those builds really stored.
    pub(super) static FEES_ON_TOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Parse<'_> {
    fn crypto(&self) -> bool {
        self.target.is_some_and(|t| t.scope == Scope::Crypto)
    }

    /// The canonical code of a leg this scope imports: Bitcoin always, other
    /// crypto assets in the `crypto` scope.
    fn held(&self, code: Option<&str>) -> Option<String> {
        if let Some(bitcoin) = exchange::bitcoin(code) {
            return Some(bitcoin.into());
        }
        let code = code?;
        (self.crypto() && ticker(code) == Ticker::Crypto).then(|| code.to_owned())
    }

    /// The hint for a refusal: one the `crypto` scope would import names the
    /// command that turns it on, where the wallet is known.
    fn widen(&self, code: &str, hint: &str) -> String {
        match self.target {
            Some(target) if target.scope == Scope::Bitcoin && ticker(code) == Ticker::Crypto => {
                format!(
                    "This wallet imports Bitcoin only. To import {code} and the other crypto assets in this file, run {}, then import the file again.",
                    assets::keep_command(target.wallet)
                )
            }
            _ => hint.into(),
        }
    }

    /// Counts the crypto tickers of a row the `bitcoin` scope leaves out, or
    /// refuses a code the `crypto` scope cannot import.
    fn screen(&mut self, codes: [Option<&str>; 3], label: &str) -> Result<(), AppError> {
        let mut seen: Vec<&str> = vec![];
        for code in codes.into_iter().flatten() {
            if seen.contains(&code) {
                continue;
            }
            seen.push(code);
            match ticker(code) {
                Ticker::Crypto if !self.crypto() => {
                    self.tally
                        .admit(Scope::Bitcoin, code, assets::Class::Crypto);
                }
                Ticker::Unsupported if self.crypto() => {
                    return Err(fail(
                        format!("{label} has unsupported asset {code}"),
                        "Kassiber imports BTC, the fiat currencies it supports as cash legs, and crypto tickers of letters and digits. Bitcoin units such as SATS, other fiat currencies and metals are not crypto assets here; review this row with the Generic ledger template.",
                    ));
                }
                _ => (),
            }
        }
        Ok(())
    }
}

/// What a provider's canonical ticker is, for these exports. They carry no
/// asset type, so a ticker that might be anything but a crypto asset is
/// refused rather than guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ticker {
    Bitcoin,
    Fiat,
    Crypto,
    Unsupported,
}
pub(super) fn ticker(code: &str) -> Ticker {
    if exchange::bitcoin(Some(code)).is_some() {
        return Ticker::Bitcoin;
    }
    let symbol = (1..=20).contains(&code.len())
        && code.as_bytes()[0].is_ascii_alphanumeric()
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"._-".contains(&b))
        && code.bytes().any(|b| b.is_ascii_uppercase());
    match assets::class(code) {
        assets::Class::Fiat => Ticker::Fiat,
        _ if !symbol || BITCOIN_UNITS.contains(&code) || OTHER_FIAT.contains(&code) => {
            Ticker::Unsupported
        }
        _ => Ticker::Crypto,
    }
}
/// Bitcoin denominations that are not BTC itself.
const BITCOIN_UNITS: [&str; 6] = ["SATS", "SAT", "MSAT", "MSATS", "BITS", "UBTC"];
/// ISO 4217 codes (current, historic and metals) outside [`FIAT`]: a fiat
/// leg Kassiber does not price, or a metal, never a crypto holding.
const OTHER_FIAT: &[&str] = &[
    "AFN", "ALL", "AMD", "ANG", "AOA", "ATS", "AWG", "AZN", "BAM", "BBD", "BDT", "BEF", "BGN",
    "BHD", "BIF", "BMD", "BND", "BOB", "BOV", "BSD", "BTN", "BWP", "BYN", "BYR", "BZD", "CDF",
    "CHE", "CHW", "CLF", "COP", "COU", "CRC", "CUC", "CUP", "CVE", "CYP", "DEM", "DJF", "DOP",
    "DZD", "EEK", "EGP", "ERN", "ESP", "ETB", "FIM", "FJD", "FKP", "FRF", "GEL", "GHS", "GIP",
    "GMD", "GNF", "GRD", "GTQ", "GYD", "HNL", "HRK", "HTG", "IDR", "IEP", "IQD", "IRR", "ISK",
    "ITL", "JMD", "JOD", "KES", "KGS", "KHR", "KMF", "KPW", "KWD", "KYD", "KZT", "LAK", "LBP",
    "LKR", "LRD", "LSL", "LTL", "LUF", "LVL", "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT",
    "MOP", "MRO", "MRU", "MTL", "MUR", "MVR", "MWK", "MXV", "MYR", "MZN", "NAD", "NGN", "NIO",
    "NLG", "NPR", "OMR", "PAB", "PEN", "PGK", "PHP", "PKR", "PTE", "PYG", "QAR", "RSD", "RUB",
    "RWF", "SAR", "SBD", "SCR", "SDG", "SHP", "SIT", "SKK", "SLE", "SLL", "SOS", "SRD", "SSP",
    "STD", "STN", "SVC", "SYP", "SZL", "TJS", "TMT", "TND", "TOP", "TTD", "TWD", "TZS", "UAH",
    "UGX", "USN", "UYI", "UYU", "UYW", "UZS", "VED", "VEF", "VES", "VND", "VUV", "WST", "XAF",
    "XAG", "XAU", "XBA", "XBB", "XBC", "XBD", "XCD", "XCG", "XDR", "XOF", "XPD", "XPF", "XPT",
    "XSU", "XTS", "XUA", "XXX", "YER", "ZMK", "ZMW", "ZWG", "ZWL",
];

/// Whether a parsed fee charges anything.
fn charged(fee: &Option<PriceNumber>) -> Result<bool, AppError> {
    fee.as_ref()
        .map(|n| abs(n.clone()).and_then(|n| positive(&n)))
        .transpose()
        .map(|v| v.unwrap_or(false))
}

/// Refuses a quantity of an asset other than Bitcoin that the book cannot
/// store exactly, naming the row.
fn exact(label: &str, code: &str, field: &str, amount: &PriceNumber) -> Result<(), AppError> {
    if exchange::bitcoin(Some(code)).is_some() {
        return Ok(());
    }
    let PriceNumber::Finite(amount) = amount else {
        return Ok(());
    };
    assets::exact_units(code, field, &amount.copy_abs())
        .map(|_| ())
        .map_err(|mut error| {
            error.message = format!("{label}: {}", error.message);
            error
        })
}

/// The bitcoin-scope parse the frozen Python vectors pin, without a wallet.
pub(super) fn load(file: &str, format: Format) -> Result<Vec<csv::Row>, AppError> {
    parse(file, format, None).map(|(rows, _)| rows)
}

/// The rows a wallet import keeps under the wallet's asset scope, and what
/// the scope left out.
pub(super) fn load_for(
    file: &str,
    format: Format,
    target: Target<'_>,
) -> Result<(Vec<csv::Row>, Tally), AppError> {
    parse(file, format, Some(target))
}

fn parse(
    file: &str,
    format: Format,
    target: Option<Target<'_>>,
) -> Result<(Vec<csv::Row>, Tally), AppError> {
    parse_table(platform_csv::load(file)?, format, target)
}

/// The identity of a fee an `Other Fee` row can state too (`OtherFee`).
fn other_fee(
    c: &Columns,
    provider: &Platform,
    code: &str,
    fee: &PriceNumber,
    index: usize,
) -> Result<Option<OtherFee>, AppError> {
    let PriceNumber::Finite(fee) = fee else {
        return Ok(None);
    };
    let Ok(units) = assets::exact_units(code, "fee", &fee.copy_abs()) else {
        return Ok(None);
    };
    Ok(Some((
        c.opt(provider.counterparty).unwrap_or_default(),
        date(c.get(provider.date), index)?,
        code.to_owned(),
        units,
    )))
}

/// The rows (from 1) naming a third-currency fee that an `Other Fee` row of
/// the export books. Each `Other Fee` row answers for one of them, chosen by
/// content, so a reordered export reads the same. A row this cannot read is
/// left to the import, which names it.
fn booked_as_other_fees(rows: &[csv::Row], format: Format) -> BTreeSet<usize> {
    let provider = platform(format);
    let mut booked = BTreeSet::new();
    if !fee_included(format) {
        return booked;
    }
    let mut fees = BTreeMap::<OtherFee, usize>::new();
    let mut named = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let index = index + 1;
        let c = Columns::new(row);
        let code = |names: &[&str]| c.opt(names).map(|v| asset(&v));
        let label = format!("{} row {index}", provider.name);
        let key = |code: &str, raw: Option<String>| {
            let fee = fee_amount(raw, code, index, &label).ok()?;
            other_fee(&c, provider, code, &fee, index).ok()?
        };
        let sent = code(provider.outgoing_asset);
        if type_key(c.get(provider.kind), provider).is_ok_and(|(_, key)| key == "other fee") {
            if let Some(key) = sent.and_then(|code| key(&code, c.get(provider.outgoing_amount))) {
                *fees.entry(key).or_default() += 1;
            }
        } else if let Some(fee) = code(provider.fee_asset) {
            if Some(&fee) != sent.as_ref() && Some(&fee) != code(provider.incoming_asset).as_ref() {
                if let Some(key) = key(&fee, c.get(provider.fee_amount)) {
                    let original = repeat::original(format, &row.data.to_string());
                    named.push((key, original, index));
                }
            }
        }
    }
    named.sort();
    for (key, _, index) in named {
        if let Some(left) = fees.get_mut(&key).filter(|left| **left > 0) {
            *left -= 1;
            booked.insert(index);
        }
    }
    booked
}

/// Read the same captured rows for inspection and for a file import.
pub(super) fn parse_table(
    (header, rows): (Vec<String>, Vec<csv::Row>),
    format: Format,
    target: Option<Target<'_>>,
) -> Result<(Vec<csv::Row>, Tally), AppError> {
    super::settlement::check(&rows, &[])?;
    let provider = platform(format);
    let missing: Vec<_> = provider
        .required
        .iter()
        .filter(|k| !header.iter().any(|h| river::column(h) == river::column(k)))
        .copied()
        .collect();
    if !missing.is_empty() {
        return Err(fail(
            format!(
                "{} CSV is missing required columns: {}",
                provider.name,
                missing.join(", ")
            ),
            &format!(
                "Export the full transaction history from {}, not a summary or tax-form CSV.",
                provider.name
            ),
        ));
    }
    let mut parse = Parse {
        format,
        target,
        tally: Tally::default(),
        swaps: BTreeMap::new(),
        other_fees: booked_as_other_fees(&rows, format),
    };
    let mut occurrences = BTreeMap::<String, usize>::new();
    let mut result = vec![];
    for (index, row) in rows.into_iter().enumerate() {
        let left_out = left_out(&row, provider);
        let records = record(row, index + 1, &mut parse)?;
        // A fee that its own `Other Fee` row books is not left out.
        if records.is_empty() && !parse.other_fees.contains(&(index + 1)) {
            parse.tally.leave(left_out, 1);
        }
        for mut row in records {
            // A swap leg carries its own identity (see `swap`).
            if let Format::History(source) = format {
                history::identify(source, &mut row, &mut occurrences)?;
            } else if row.data.get("swap_ref").is_none() {
                let payload = dict([
                    ("amount", number_float(&row.data["amount"])),
                    ("asset", s(text(&row.data, "asset"))),
                    ("direction", s(text(&row.data, "direction"))),
                    ("fee", number_float(&row.data["fee"])),
                    ("occurred_at", s(text(&row.data, "occurred_at"))),
                ]);
                let encoded = kassiber_pyjson::dumps(&payload, &Default::default()).unwrap();
                let digest = sha256(&encoded);
                let occurrence = occurrences.entry(digest.clone()).or_default();
                *occurrence += 1;
                row.data["_tax_platform_row_identity"] =
                    json!(format!("{}:{digest}:{occurrence}", format.migration_kind()));
            }
            result.push(row);
        }
    }
    Ok((result, parse.tally))
}
/// Why a row that books nothing is left out.
fn left_out(row: &csv::Row, provider: &Platform) -> &'static str {
    let c = Columns::new(row);
    let fiat = [provider.incoming_asset, provider.outgoing_asset]
        .into_iter()
        .filter_map(|names| c.opt(names))
        .all(|code| assets::class(&asset(&code)) == assets::Class::Fiat);
    if fiat {
        "fiat_only"
    } else {
        "unsupported_asset"
    }
}
pub(super) fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn number_float(value: &Json) -> Py {
    let n: f64 = value.as_str().unwrap().parse().unwrap_or(f64::NAN);
    Py::Float(n)
}

/// What every row of one export row shares: its date, note, counterparty
/// and provider id, and the original row.
struct Shared {
    occurred: String,
    note: Option<String>,
    counterparty: String,
    txid: Option<String>,
    raw: String,
}
impl Shared {
    fn of(c: &Columns, provider: &Platform, index: usize) -> Result<Self, AppError> {
        let occurred = date(c.get(provider.date), index)?;
        let counterparty = c
            .opt(provider.counterparty)
            .unwrap_or_else(|| provider.name.into());
        let note = [c.opt(provider.note[0]), c.opt(provider.note[1])]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        Ok(Self {
            occurred,
            note: (!note.is_empty()).then_some(note),
            counterparty,
            txid: c.opt(provider.txid),
            raw: config::stored_json(&c.json()),
        })
    }

    /// An unpriced row of this export row: a swap leg or a fee.
    fn unpriced(
        &self,
        format: Format,
        external: &str,
        direction: &str,
        code: &str,
        amounts: (&PriceNumber, &PriceNumber),
        kind: &str,
    ) -> csv::Row {
        csv::Row {
            data: json!({"txid":external,"occurred_at":self.occurred,"direction":direction,"asset":code,"amount":repr(amounts.0),"fee":repr(amounts.1),"fiat_value":null,"fiat_rate":null,"fiat_currency":null,"pricing_source_kind":null,"pricing_provider":null,"pricing_pair":null,"pricing_method":format.name(),"pricing_external_ref":self.txid,"pricing_quality":null,"kind":kind,"description":self.note,"counterparty":self.counterparty,"raw_json":self.raw}),
            headers: vec![],
            rest: None,
            original: None,
        }
    }
}

/// The rows one export row maps to: none (a fiat-only row, or one the scope
/// leaves out), the held asset's row, a swap's two legs, and a row for a fee
/// in a third asset.
fn record(row: csv::Row, index: usize, p: &mut Parse<'_>) -> Result<Vec<csv::Row>, AppError> {
    let format = p.format;
    let provider = platform(format);
    let name = provider.name;
    let label = format!("{name} row {index}");
    let original = row.clone();
    let c = Columns::new(&row);
    let code = |names: &[&str]| c.opt(names).map(|v| asset(&v));
    let incoming = code(provider.incoming_asset);
    let mut outgoing = code(provider.outgoing_asset);
    let inbound = p.held(incoming.as_deref());
    let mut outbound = p.held(outgoing.as_deref());
    if let (Some(into), Some(out)) = (&inbound, &outbound) {
        if exchange::bitcoin(Some(into)).is_some() && exchange::bitcoin(Some(out)).is_some() {
            return Err(fail(
                format!("{name} row {index} has Bitcoin on both sides"),
                "Review BTC/LBTC swaps explicitly instead of importing them as a fiat trade.",
            ));
        }
        return swap(&c, index, p, out, into);
    }
    let mut fee_code = code(provider.fee_asset);
    let mut fee_raw = c.get(provider.fee_amount);
    let mut fee = number(fee_raw.clone(), "Fee Amount", &label)?;
    let fee_charged = charged(&fee)?;
    p.screen(
        [
            incoming.as_deref(),
            outgoing.as_deref(),
            fee_code.as_deref().filter(|_| fee_charged),
        ],
        &label,
    )?;
    let standalone =
        inbound.is_none() && outbound.is_none() && p.held(fee_code.as_deref()).is_some();
    let mut sent_raw = c.get(provider.outgoing_amount);
    if standalone && p.other_fees.contains(&index) {
        return Ok(vec![]);
    }
    // A fiat-only row's fee in another crypto asset (a deposit charging BNB)
    // is a fee-only spend, unpriced: the unrelated fiat movement is not its
    // proceeds. A Bitcoin fee keeps the reference's standalone spend below.
    if let Some(code) = p
        .held(fee_code.as_deref())
        .filter(|code| standalone && exchange::bitcoin(Some(code)).is_none())
    {
        if !fee_charged {
            return Ok(vec![]);
        }
        let quantity = fee_amount(fee_raw, &code, index, &label)?;
        let shared = Shared::of(&c, provider, index)?;
        let external = shared.txid.clone().unwrap_or_default();
        let (amount, fee) = assets::fee_only(quantity);
        return Ok(vec![shared.unpriced(
            format,
            &external,
            "outbound",
            &code,
            (&amount, &fee),
            "fee",
        )]);
    }
    if standalone {
        outgoing = fee_code.clone();
        outbound = p.held(outgoing.as_deref());
        sent_raw = fee_raw.take();
        fee_code = None;
        fee = None;
    }
    let Some(held) = inbound.clone().or(outbound.clone()) else {
        return Ok(vec![]);
    };
    // The row stands for the fee of a trade, so it books like one: a fee-only
    // spend, never a sale at the fee's value. A Bitcoin fee keeps the
    // reference's standalone spend, as it does on a trade.
    if fee_included(format)
        && outbound.is_some()
        && exchange::bitcoin(Some(&held)).is_none()
        && type_key(c.get(provider.kind), provider)?.1 == "other fee"
    {
        let quantity = fee_amount(sent_raw, &held, index, &label)?;
        let shared = Shared::of(&c, provider, index)?;
        let external = shared.txid.clone().unwrap_or_default();
        let (amount, fee) = assets::fee_only(quantity);
        return Ok(vec![shared.unpriced(
            format,
            &external,
            "outbound",
            &held,
            (&amount, &fee),
            "fee",
        )]);
    }
    let bitcoin = exchange::bitcoin(Some(&held)).is_some();
    let leg = if bitcoin { "Bitcoin" } else { held.as_str() };
    let opposing = if inbound.is_some() {
        &outgoing
    } else {
        &incoming
    };
    if let Some(code) = opposing.as_deref().filter(|v| !FIAT.contains(v)) {
        return Err(fail(
            format!("{name} row {index} trades {leg} against unsupported asset {code}"),
            &p.widen(code, "The provider CSV does not identify the currency behind its account-currency value columns. Review this cross-asset row with the Generic ledger and enter an explicit fiat currency and value."),
        ));
    }
    let (label_type, type_direction, mut kind) = if standalone {
        ("Spend", "outbound", Some("spend"))
    } else {
        mapped(c.get(provider.kind), inbound.is_some(), provider)?
    };
    let fiat = opposing.as_deref().filter(|v| FIAT.contains(v));
    // A fee in the row's own asset: any Bitcoin fee on a Bitcoin row.
    let own = |code: Option<&str>| {
        if bitcoin {
            exchange::bitcoin(code).is_some()
        } else {
            code == Some(held.as_str())
        }
    };
    let accepted_fee = own(fee_code.as_deref())
        || fee_code
            .as_deref()
            .is_some_and(|v| FIAT.contains(&v) && Some(v) == fiat);
    // A fee in a third asset the scope holds becomes its own row.
    let mut third = None;
    if !accepted_fee {
        if fee
            .as_ref()
            .map(|n| abs(n.clone()).and_then(|n| positive(&n)))
            .transpose()?
            .unwrap_or(false)
        {
            match p.held(fee_code.as_deref()) {
                Some(_) if p.other_fees.contains(&index) => {}
                Some(code) => third = Some((code, fee_raw.clone())),
                None => {
                    let shown = fee_code
                        .clone()
                        .or(c.get(provider.fee_asset))
                        .unwrap_or_else(|| "None".into());
                    return Err(fail(
                        format!("{name} row {index} has a fee in unsupported asset {shown}"),
                        &p.widen(&shown, "Kassiber cannot safely convert a third-asset fee into the Bitcoin or fiat leg. Review this row with the Generic ledger template."),
                    ));
                }
            }
        }
        fee_raw = None;
    }
    let ledger = format!("Ledger row {index}");
    // The generic ledger row this maps to names each leg's asset, and the
    // ledger checks every amount unit against it.
    let received_asset = (inbound.is_some() || fiat.is_some())
        .then(|| incoming.clone())
        .flatten();
    let sent_asset = (outbound.is_some() || fiat.is_some())
        .then(|| outgoing.clone())
        .flatten();
    let received = if inbound.is_some() || fiat.is_some() {
        number_in(
            c.get(provider.incoming_amount),
            "Received Amount",
            &ledger,
            received_asset.as_deref(),
        )?
    } else {
        None
    };
    let sent = if outbound.is_some() || fiat.is_some() {
        number_in(sent_raw, "Sent Amount", &ledger, sent_asset.as_deref())?
    } else {
        None
    };
    let crypto = |asset: &str| {
        ["BTC", "XBT", "XXBT", "LBTC", "L-BTC", "SATS", "SAT"]
            .contains(&kassiber_pytext::upper(asset).as_str())
    };
    let fee_unit = fee_code
        .as_deref()
        .filter(|code| accepted_fee && !code.is_empty())
        .or_else(|| match received_asset.as_deref() {
            Some(asset) if crypto(asset) => Some(asset),
            _ => sent_asset.as_deref(),
        });
    let fee = number_in(fee_raw, "Fee Amount", &ledger, fee_unit)?;
    let amount = if inbound.is_some() {
        received.clone()
    } else {
        sent.clone()
    };
    let amount = match amount {
        Some(amount) => amount,
        None if bitcoin => return Err(fail(format!("Ledger row {index}: no Bitcoin leg found (expected BTC, LBTC, or SATS on the Received or Sent side)"),"Put the Bitcoin amount + asset on the Received side (inbound) or the Sent side (outbound).")),
        None => return Err(fail(format!("{label}: the {held} amount is missing"), "Export the row with its amount, or review it with the Generic ledger template.")),
    };
    // Exactness is checked on the values as parsed, before a context-rounded
    // `abs` could shorten them.
    let parsed_amount = amount.clone();
    let amount = abs(amount)?;
    let direction = if inbound.is_some() {
        "inbound"
    } else {
        "outbound"
    };
    if direction != type_direction {
        return Err(fail(format!("Ledger row {index}: Type '{label_type}' is {type_direction} but the {leg} leg is {direction}"),"Inbound Types (Buy/Deposit/Income/…) need the Bitcoin amount on the Received side; outbound Types (Sell/Withdrawal/Spend/Gift sent/…) on the Sent side."));
    }
    let (mut btc_fee, mut fiat_fee, mut parsed_fee) = (zero(), zero(), zero());
    if let Some(fee) = fee {
        let parsed = fee.clone();
        let fee = abs(fee)?;
        if positive(&fee)? {
            if own(fee_code.as_deref()) {
                btc_fee = fee;
                parsed_fee = parsed;
            } else {
                let cash = if inbound.is_some() {
                    sent.as_ref()
                } else {
                    received.as_ref()
                };
                if let Some(paid) = cash.filter(|_| fee_included(format) && inbound.is_some()) {
                    let code = fee_code.as_deref().unwrap_or_default();
                    fee_within(&label, code, &abs(paid.clone())?, &fee)?;
                }
                if cash.is_none() {
                    return Err(fail(format!("{ledger}: a fiat fee ({}) needs a matching cash leg",fee_code.as_deref().unwrap()),"Put network fees in BTC (Fee Asset BTC or blank), or add the Sent/Received fiat amount this fee applies to."));
                }
                fiat_fee = fee;
            }
        }
    }
    exact(&label, &held, "amount", &parsed_amount)?;
    exact(&label, &held, "fee", &parsed_fee)?;
    let included = fee_included(format);
    let debit = included && direction == "outbound" && positive(&btc_fee)?;
    if debit {
        fee_within(&label, &held, &amount, &btc_fee)?;
    }
    // Another asset arriving with a fee in itself stores what the wallet
    // gained (`assets::net_inbound`); a price then covers the net quantity.
    // An export that states what arrived has nothing left to take off.
    let btc_fee = if included && direction == "inbound" && !bitcoin {
        zero()
    } else {
        btc_fee
    };
    let (amount, btc_fee) = match (direction == "inbound")
        .then(|| net_receipt(format, &held, &amount, &btc_fee, &label))
        .transpose()?
        .flatten()
    {
        Some(net_amount) => (net_amount, zero()),
        None => (amount, btc_fee),
    };
    let cash = if inbound.is_some() { sent } else { received };
    let priced = cash.is_some() && fiat.is_some();
    let value = if let Some(cash) = cash.filter(|_| priced) {
        let base = abs(cash)?;
        Some(if included {
            base
        } else if direction == "inbound" {
            arithmetic(&base, &fiat_fee, '+')?
        } else {
            nonnegative(arithmetic(&base, &fiat_fee, '-')?)?
        })
    } else {
        None
    };
    // A debit that contains its fee sold only what is left of it.
    let priced_amount = if debit {
        arithmetic(&amount, &btc_fee, '-')?
    } else {
        amount.clone()
    };
    let rate = if let Some(value) = &value {
        if truth(&priced_amount) && positive(&priced_amount)? {
            Some(arithmetic(value, &priced_amount, '/')?)
        } else {
            None
        }
    } else {
        None
    };
    let shared = Shared::of(&c, provider, index)?;
    let source_type = river::column(&c.get(provider.kind).unwrap_or_default());
    if format == Format::CoinTracking && source_type == "expense (non taxable)"
        || format == Format::Blockpit
            && ["non-taxable (out)", "steuerfrei (aus)"].contains(&source_type.as_str())
    {
        kind = Some("expense_non_taxable");
    }
    let Shared {
        occurred,
        note,
        counterparty,
        txid,
        raw,
    } = &shared;
    let mut rows = vec![csv::Row {
        data: json!({"txid":txid.clone().unwrap_or_default(),"occurred_at":occurred,"direction":direction,"asset":held,"amount":repr(&amount),"fee":repr(&btc_fee),"fiat_value":value.as_ref().map(repr),"fiat_rate":rate.as_ref().map(repr),"fiat_currency":if priced { fiat } else { None },"pricing_source_kind":if priced {Some("exchange_execution")} else {None},"pricing_provider":if priced {Some(counterparty)} else {None},"pricing_pair":if priced {Some(format!("{held}-{}",fiat.unwrap()))} else {None},"pricing_method":format.name(),"pricing_external_ref":txid,"pricing_quality":if priced {Some("exact")} else {None},"kind":kind,"description":note,"counterparty":counterparty,"raw_json":raw}),
        headers: vec![],
        rest: None,
        original: None,
    }];
    if debit {
        includes_fee(&mut rows[0]);
    }
    if third
        .as_ref()
        .is_some_and(|(code, _)| exchange::bitcoin(Some(code)).is_some())
    {
        // Bitcoin rows never depend on the scope: a Bitcoin fee on another
        // asset's trade is the row the `bitcoin` scope stores for this export
        // row, so widening the scope adds the other asset's rows and never a
        // second representation of the same fee.
        let mut narrow = Parse {
            format,
            target: p.target.map(|target| Target {
                scope: Scope::Bitcoin,
                wallet: target.wallet,
            }),
            tally: Tally::default(),
            swaps: BTreeMap::new(),
            other_fees: BTreeSet::new(),
        };
        rows.extend(record(original, index, &mut narrow)?);
    } else if let Some((code, raw)) = third {
        // Shares the trade's provider id where it has one; otherwise its own
        // economics identify it, as for any id-less row.
        let fee = fee_amount(raw, &code, index, &label)?;
        let external = txid.clone().unwrap_or_default();
        let (amount, fee) = assets::fee_only(fee);
        rows.push(shared.unpriced(format, &external, "outbound", &code, (&amount, &fee), "fee"));
    }
    Ok(rows)
}

/// Normalized quantities in 10^-11 units, as used by a historical wallet.
/// Keep the provider reference distinct from synthetic wallet row identities.
pub struct ComparisonLeg {
    pub asset: String,
    pub occurred_at: String,
    pub direction: String,
    pub amount: i64,
    pub fee: i64,
    pub kind: Option<String>,
    pub provider_id: Option<String>,
    pub fiat_value: Option<Decimal>,
    pub fiat_currency: Option<String>,
}

fn comparison_row(fields: &[(String, String)]) -> csv::Row {
    csv::Row {
        headers: fields.iter().map(|(key, _)| key.clone()).collect(),
        data: Json::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), json!(value)))
                .collect(),
        ),
        rest: None,
        original: None,
    }
}

/// The records (from 1) naming a fee another record of the export books, as
/// the importer reads them.
pub fn platform_booked_fees(format: Format, records: &[Vec<(String, String)>]) -> BTreeSet<usize> {
    let rows: Vec<_> = records.iter().map(|r| comparison_row(r)).collect();
    booked_as_other_fees(&rows, format)
}

/// Parse one export record independently so a diagnostic comparison can
/// continue after a refused row. No storage, wallet or identity is created.
/// `booked` comes from [`platform_booked_fees`] over the whole export.
pub fn platform_comparison_legs(
    format: Format,
    index: usize,
    fields: &[(String, String)],
    booked: &BTreeSet<usize>,
) -> Result<Vec<ComparisonLeg>, AppError> {
    if !matches!(format, Format::CoinTracking | Format::Blockpit) {
        return Err(AppError::new("validation", "Unknown tax platform"));
    }
    let row = comparison_row(fields);
    // Occurrence numbers affect only generated swap identities, which this
    // projection discards. The comparison keeps the original row index.
    let mut parse = Parse {
        format,
        target: Some(Target {
            scope: Scope::Crypto,
            wallet: "",
        }),
        tally: Tally::default(),
        swaps: BTreeMap::new(),
        other_fees: booked.clone(),
    };
    record(row, index, &mut parse)?
        .into_iter()
        .map(|row| {
            // The importer's legacy integer conversion reports an internal
            // error on overflow. A diagnostic read can refuse just that row.
            let invalid = || {
                AppError::new(
                    "validation",
                    "The export row cannot be represented in the book's units.",
                )
            };
            let normalized = normalize(&row).map_err(|error| {
                if error.code == "internal_error" {
                    invalid()
                } else {
                    error
                }
            })?;
            if normalized.deferred.is_some() || !normalized.binding_errors.is_empty() {
                return Err(invalid());
            }
            let data = &row.data;
            let fields = &normalized.fields;
            let units = |key: &str| match fields.get(key) {
                Some(Sql::Integer(n)) => Ok(*n),
                _ => Err(AppError::new(
                    "internal_error",
                    "Missing normalized quantity",
                )),
            };
            let (mut amount, fee) = (units("amount")?, units("fee")?);
            // A send that states its wallet debit: keep the principal and the
            // fee apart, as the comparison does for the book's own rows.
            if matches!(fields.get("amount_includes_fee"), Some(Sql::Integer(1))) {
                amount -= fee;
            }
            Ok(ComparisonLeg {
                amount,
                fee,
                asset: string(fields, "asset"),
                occurred_at: string(fields, "occurred_at"),
                direction: string(fields, "direction"),
                kind: optional(data, "kind"),
                provider_id: optional(data, "pricing_external_ref"),
                fiat_value: optional(data, "fiat_value")
                    .as_deref()
                    .map(dec)
                    .transpose()?,
                fiat_currency: optional(data, "fiat_currency"),
            })
        })
        .collect()
}

/// Marks a send whose amount is the wallet debit, and lets a re-import
/// repair the copy an earlier build stored with the fee on top.
fn includes_fee(row: &mut csv::Row) {
    row.data["amount_includes_fee"] = json!("true");
    row.data[super::FEE_INCLUSIVE_REPAIR] = json!(true);
}

/// Refuses an amount smaller than the fee it is said to contain.
fn fee_within(
    label: &str,
    code: &str,
    amount: &PriceNumber,
    fee: &PriceNumber,
) -> Result<(), AppError> {
    let left = arithmetic(amount, fee, '-')?;
    if positive(&left)? || !truth(&left) {
        return Ok(());
    }
    Err(fail(
        format!(
            "{label} sends {} {code} with a larger fee of {}",
            repr(amount),
            repr(fee)
        ),
        "CoinTracking's amounts already include a fee in the same currency, so the fee cannot be larger. Check the row in CoinTracking, or review it with the Generic ledger template.",
    ))
}

/// A third-asset fee's quantity, stored exactly or refused.
fn fee_amount(
    raw: Option<String>,
    code: &str,
    index: usize,
    label: &str,
) -> Result<PriceNumber, AppError> {
    let ledger = format!("Ledger row {index}");
    let fee = number_in(raw, "Fee Amount", &ledger, Some(code))?.unwrap_or_else(zero);
    // Checked as parsed, before a context-rounded `abs` could shorten it.
    exact(label, code, "fee", &fee)?;
    abs(fee)
}

/// A crypto-to-crypto trade (the `crypto` scope only): an outbound and an
/// inbound `swap` leg that share a `swap_ref`, and a third-asset fee row.
/// The export names no currency for its value columns, so the legs stay
/// unpriced; the import pairs them, and the profile's country decides
/// whether the swap carries basis or is taxed (docs/plan/24-crypto-assets.md).
///
/// Neither format has an id that is certain to exist and be unique per
/// trade, so a swap is identified by its economics (date, both legs, fee and
/// any provider id) and its occurrence among identical rows in the file,
/// like the id-less rows the importer already identifies that way. A
/// re-import of the same export therefore finds the same legs.
fn swap(
    c: &Columns,
    index: usize,
    p: &mut Parse<'_>,
    out: &str,
    into: &str,
) -> Result<Vec<csv::Row>, AppError> {
    let format = p.format;
    let provider = platform(format);
    let label = format!("{} row {index}", provider.name);
    let (text, key) = type_key(c.get(provider.kind), provider)?;
    if key != "trade" {
        return Err(fail(
            format!("{label} exchanges {out} for {into} under type '{text}'"),
            "Only a Trade can exchange one crypto asset for another. Review this row with the Generic ledger template.",
        ));
    }
    if out == into {
        return Err(fail(
            format!("{label} trades {out} for itself"),
            "Review this row with the Generic ledger template.",
        ));
    }
    let ledger = format!("Ledger row {index}");
    let amount = |names: &[&str], field: &str, code: &str| -> Result<PriceNumber, AppError> {
        let parsed = number_in(c.get(names), field, &ledger, Some(code))?;
        // Checked as parsed, before a context-rounded `abs` could shorten it.
        if let Some(parsed) = &parsed {
            exact(&label, code, "amount", parsed)?;
        }
        let amount = parsed.map(abs).transpose()?.filter(truth);
        let amount = amount.ok_or_else(|| {
            fail(
                format!(
                    "{label}: a swap needs both amounts, but its {code} amount is missing or zero"
                ),
                "Export the row with both amounts, or review it with the Generic ledger template.",
            )
        })?;
        Ok(amount)
    };
    let sent = amount(provider.outgoing_amount, "Sent Amount", out)?;
    let received = amount(provider.incoming_amount, "Received Amount", into)?;
    let fee_code = c.opt(provider.fee_asset).map(|v| asset(&v));
    let fee_raw = c.get(provider.fee_amount);
    let fee = number(fee_raw.clone(), "Fee Amount", &label)?;
    let (mut out_fee, mut in_fee, mut third) = (zero(), zero(), None);
    if charged(&fee)? {
        let Some(code) = p.held(fee_code.as_deref()) else {
            let shown = fee_code
                .or(c.get(provider.fee_asset))
                .unwrap_or_else(|| "None".into());
            return Err(fail(
                format!("{label} has a fee in unsupported asset {shown}"),
                "A fee on a crypto-to-crypto trade must be in a crypto asset: a fiat fee has no fiat leg to belong to. Review this row with the Generic ledger template.",
            ));
        };
        let amount = fee_amount(fee_raw, &code, index, &label)?;
        if code == out {
            out_fee = amount;
        } else if code == into {
            in_fee = amount;
        } else {
            third = Some((code, amount));
        }
    }
    let included = fee_included(format);
    let debit = included && positive(&out_fee)?;
    if debit {
        fee_within(&label, out, &sent, &out_fee)?;
    }
    let shared = Shared::of(c, provider, index)?;
    let mut identity = json!({
        "date": shared.occurred,
        "out": [out, repr(&sent), repr(&out_fee)],
        "in": [into, repr(&received), repr(&in_fee)],
        "fee": third.as_ref().map(|(code, amount)| json!([code, repr(amount)])),
        "txid": shared.txid,
    });
    // A single history format can export several accounts. Scope the
    // occurrence counter and all three leg IDs to the reported venue.
    // Keep existing IDs for formats with no separate venue.
    if let Format::History(source) = format {
        if shared.counterparty != source.label() {
            identity["venue"] = json!(shared.counterparty);
        }
    }
    let digest = sha256(&config::stored_json(&identity));
    let occurrence = p.swaps.entry(digest.clone()).or_default();
    *occurrence += 1;
    let reference = format!("{}-swap:{digest}:{occurrence}", format.migration_kind());
    // The swap's identity above names the fee as the export states it, so an
    // earlier import of the same export keeps its reference.
    if p.other_fees.contains(&index) {
        third = None;
    }
    let in_fee = if included && exchange::bitcoin(Some(into)).is_none() {
        zero()
    } else {
        in_fee
    };
    // The inbound leg stores what the wallet gained (`assets::net_inbound`).
    let (received, in_fee) = match net_receipt(format, into, &received, &in_fee, &label)? {
        Some(net_amount) => (net_amount, zero()),
        None => (received, in_fee),
    };
    let mut rows = vec![];
    for (suffix, direction, code, amounts) in [
        ("out", "outbound", out, (&sent, &out_fee)),
        ("in", "inbound", into, (&received, &in_fee)),
    ] {
        let mut row = shared.unpriced(
            format,
            &format!("{reference}:{suffix}"),
            direction,
            code,
            amounts,
            "swap",
        );
        row.data["swap_ref"] = json!(reference);
        if debit && suffix == "out" {
            includes_fee(&mut row);
        }
        rows.push(row);
    }
    if let Some((code, amount)) = third {
        let fee_only = assets::fee_only(amount);
        let mut charge = shared.unpriced(
            format,
            &format!("{reference}:fee"),
            "outbound",
            &code,
            (&fee_only.0, &fee_only.1),
            "fee",
        );
        // History readers give the fee a stable ID of its own. Keep the
        // relationship separate so filtering a swap also filters its fee.
        charge.data["fee_for_swap"] = json!(reference);
        rows.push(charge);
    }
    Ok(rows)
}

/// Refuses an export some of whose rows an earlier build stored in this
/// wallet with other quantities. Until 2026-12-23 CoinTracking's fees were
/// read as on top (`fee_included`): a receipt lost its fee twice, an `Other
/// Fee` row and its trade both booked one fee, and that row was a sale. Such
/// a row would not be recognised and would be booked beside its earlier self,
/// so nothing is written until the earlier run is undone. Sends and prices of
/// other rows are repaired in place (`FEE_INCLUSIVE_REPAIR`), except a swap's
/// send, whose pair keeps the quantity it was reviewed with.
pub(super) fn refuse_earlier_fee_reading(
    conn: &Connection,
    wallet: &str,
    format: Format,
    records: &[Record],
) -> Result<(), AppError> {
    if !fee_included(format) {
        return Ok(());
    }
    let row = |fields: &Fields| {
        let number = |key: &str| integer_or_zero(fields.get(key));
        (
            string(fields, "direction"),
            string(fields, "asset"),
            number("amount"),
            number("fee"),
            string(fields, "kind") == "swap" && number("amount_includes_fee") != 0,
        )
    };
    let mut read = BTreeMap::<repeat::Proof, Vec<_>>::new();
    for record in records {
        if let Some(original) = repeat::original(format, &string(&record.fields, "raw_json")) {
            read.entry(original).or_default().push(row(&record.fields));
        }
    }
    let scope = Scope::of_wallet(conn, wallet)?;
    let stored = query(
        conn,
        "SELECT direction,asset,amount,fee,amount_includes_fee,kind,raw_json FROM transactions WHERE wallet_id=? AND excluded=0",
        &[Sql::Text(wallet.into())],
    )?;
    let earlier = stored
        .iter()
        .filter(|fields| {
            // A narrowed scope reads fewer rows; that says nothing about fees.
            (scope == Scope::Crypto || exchange::bitcoin(Some(&string(fields, "asset"))).is_some())
                && repeat::original(format, &string(fields, "raw_json"))
                    .and_then(|original| read.get(&original))
                    .is_some_and(|rows| !rows.contains(&row(fields)))
        })
        .count();
    if earlier == 0 {
        return Ok(());
    }
    Err(AppError::new(
        "import_earlier_fee_reading",
        format!(
            "{earlier} {} in this wallet from an earlier CoinTracking import {} a fee twice",
            if earlier == 1 { "transaction" } else { "transactions" },
            if earlier == 1 { "counts" } else { "count" },
        ),
    )
    .with_hint("Undo that import run, then import the complete CoinTracking export again. Nothing was changed."))
}

fn query(conn: &Connection, sql: &str, args: &[Sql]) -> Result<Vec<Fields>, AppError> {
    query_fields(conn, sql, params_from_iter(args))
}
fn chain_id(value: &str) -> Option<String> {
    let value = kassiber_pytext::strip(value);
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}
fn economic(row: &Fields) -> (String, String, String, i64) {
    let amount = if let Sql::Integer(amount) = row["amount"] {
        amount
    } else {
        0
    };
    (
        string(row, "occurred_at"),
        string(row, "direction"),
        string(row, "asset"),
        amount,
    )
}
pub(super) fn reconcile(
    conn: &Connection,
    request: &Request,
    wallet: &crate::Wallet,
    ids: &mut Ids<'_>,
    result: &mut Vec<(&str, Py)>,
    invalidated: bool,
) -> Result<(), AppError> {
    let workspace: String = conn
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id=?",
            [&request.profile_id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let authoritative = query(conn,"SELECT t.external_id,t.occurred_at,t.direction,t.asset,t.amount FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.profile_id=? AND w.kind IN ('descriptor','silent-payment','xpub')",&[Sql::Text(request.profile_id.clone())])?;
    let rows = query(conn,"SELECT t.rowid AS position,t.id,t.external_id,t.occurred_at,t.direction,t.asset,t.amount,t.fee,t.excluded,t.kind,t.fiat_currency,t.fiat_value,t.fiat_value_exact,t.counterparty FROM transactions t WHERE t.wallet_id=? ORDER BY t.occurred_at,t.created_at,t.id",&[Sql::Text(wallet.id.clone())])?;
    let edits = query(conn,"SELECT e.transaction_id,f.after_value FROM transaction_edit_events e JOIN transaction_edit_fields f ON f.event_id=e.id JOIN transactions t ON t.id=e.transaction_id WHERE t.wallet_id=? AND f.field='excluded' ORDER BY e.transaction_id,e.journal_input_version_after DESC,e.changed_at DESC,e.id DESC,f.id DESC",&[Sql::Text(wallet.id.clone())])?;
    let mut authored = BTreeMap::new();
    for edit in edits {
        authored
            .entry(string(&edit, "transaction_id"))
            .or_insert_with(|| {
                serde_json::from_str::<Json>(&string(&edit, "after_value"))
                    .ok()
                    .and_then(|v| v.as_bool())
            });
    }
    let prefix = request.format.migration_kind();
    let name = platform(request.format).name;
    let matched_code = format!("{prefix}-matched");
    let ambiguous_code = format!("{prefix}-ambiguous");
    let tag_args = [
        Sql::Text(request.profile_id.clone()),
        Sql::Text(matched_code),
        Sql::Text(ambiguous_code),
    ];
    let tags = query(
        conn,
        "SELECT id,code FROM tags WHERE profile_id=? AND code IN (?,?)",
        &tag_args,
    )?;
    let mut tag_ids: BTreeMap<String, String> = tags
        .iter()
        .map(|r| (string(r, "code"), string(r, "id")))
        .collect();
    let named = |bucket: &str| -> std::collections::BTreeSet<String> {
        result
            .iter()
            .filter(|(key, _)| *key == bucket)
            .flat_map(|(_, value)| {
                if let Py::List(rows) = value {
                    rows.iter().collect()
                } else {
                    vec![]
                }
            })
            .filter_map(|row| {
                kassiber_envelope::get(row, "transaction_id")
                    .and_then(|v| if let Py::Str(s) = v { s.as_str() } else { None })
                    .map(str::to_owned)
            })
            .collect()
    };
    let inserted = named("inserted_records");
    let mut affected = named("updated_records");
    affected.extend(inserted.iter().cloned());
    let mut by_txid = BTreeMap::new();
    let mut by_economics = std::collections::BTreeSet::new();
    for row in &authoritative {
        if let Some(id) = chain_id(&string(row, "external_id")) {
            *by_txid
                .entry((id, string(row, "direction"), string(row, "asset")))
                .or_insert(0) += 1;
        }
        by_economics.insert(economic(row));
    }
    let string_fee = |row: &Fields| {
        if let Sql::Integer(fee) = row["fee"] {
            fee
        } else {
            0
        }
    };
    // Equal rows without an id can be one purchase told twice, or two. One
    // counts and each further one waits for the user. A row the book has stays
    // as it is. Of the new ones the first counts, if none does yet, the user
    // answered for none, and the new ones agree in kind and value.
    let mut equals = BTreeMap::<_, Vec<&Fields>>::new();
    for row in &rows {
        if string(row, "external_id").is_empty() {
            let group = equals.entry((economic(row), string_fee(row)));
            group.or_default().push(row);
        }
    }
    let is_new = |row: &Fields| inserted.contains(&string(row, "id"));
    let told = |row: &Fields| {
        ["kind", "fiat_currency", "fiat_value", "fiat_value_exact"].map(|key| row.get(key).cloned())
    };
    let mut firsts = std::collections::BTreeSet::new();
    let mut several = std::collections::BTreeSet::new();
    let mut held_repeats = BTreeMap::new();
    for group in equals.values().filter(|group| group.len() > 1) {
        several.extend(group.iter().map(|row| string(row, "id")));
        let counts = |row: &&Fields| !is_new(row) && integer_or_zero(row.get("excluded")) == 0;
        firsts.extend(
            group
                .iter()
                .copied()
                .filter(|row| counts(row))
                .map(|row| string(row, "id")),
        );
        let answered = |row: &&Fields| authored.contains_key(&string(row, "id"));
        // Only the new ones are compared: a stored row can have a price since.
        let new: Vec<&Fields> = group.iter().copied().filter(|row| is_new(row)).collect();
        let alike = new.iter().all(|row| told(row) == told(new[0]));
        if alike && !group.iter().any(|row| counts(row) || answered(row)) {
            let first = new
                .iter()
                .min_by_key(|row| integer_or_zero(row.get("position")));
            firsts.extend(first.map(|row| string(row, "id")));
        }
        // An economic tie can warrant review without authorizing replacement
        // of a purchase at another exchange.
        use kassiber_transactions::same::{apart, exchange};
        let peers: Vec<_> = group
            .iter()
            .filter(|r| firsts.contains(&string(r, "id")))
            .map(|r| (string(r, "id"), exchange(&string(r, "counterparty"))))
            .collect();
        if !peers.is_empty() {
            for row in new {
                let id = string(row, "id");
                if !firsts.contains(&id) {
                    let venue = exchange(&string(row, "counterparty"));
                    let compatible: Vec<_> = peers
                        .iter()
                        .filter(|(_, other)| !apart(venue, *other))
                        .map(|(id, _)| id.clone())
                        .collect();
                    if !compatible.is_empty() {
                        held_repeats.insert(id, compatible);
                    }
                }
            }
        }
    }
    let (
        mut matched,
        mut ambiguous,
        mut unmatched,
        mut excluded,
        mut changed,
        mut cleared,
        mut reactivated,
        mut total,
    ) = (0, 0, 0, 0, 0, 0, 0, 0);

    for row in &rows {
        let id = string(row, "id");
        if !affected.contains(&id) {
            continue;
        }
        total += 1;
        let txid = chain_id(&string(row, "external_id"));
        let matches = txid
            .and_then(|id| {
                by_txid
                    .get(&(id, string(row, "direction"), string(row, "asset")))
                    .copied()
            })
            .unwrap_or(0);
        let current = query(conn,"SELECT tags.code FROM transaction_tags tt JOIN tags ON tags.id=tt.tag_id WHERE tt.transaction_id=? AND tags.profile_id=? AND tags.code IN (?,?)",&[Sql::Text(id.clone()),tag_args[0].clone(),tag_args[1].clone(),tag_args[2].clone()])?;
        let is_excluded = row.get("excluded") != Some(&Sql::Integer(0));
        let repeats = several.contains(&id) && !firsts.contains(&id);
        let status = if matches > 0 {
            if matches == 1 {
                "matched"
            } else {
                "ambiguous"
            }
        } else if repeats || by_economics.contains(&economic(row)) {
            "ambiguous"
        } else {
            "unmatched"
        };
        match status {
            "matched" => matched += 1,
            "ambiguous" => ambiguous += 1,
            _ => unmatched += 1,
        };
        let choice = authored.get(&id).copied().flatten();
        // A later export can resolve an earlier ambiguity in either direction.
        // Retire only the unanswered import question, never a user's review.
        if status != "ambiguous"
            && current.iter().any(|tag| tag["code"] == tag_args[2])
            && choice.is_none()
        {
            let removed = conn
                .execute(
                    "DELETE FROM transaction_tags WHERE transaction_id=?1
                     AND tag_id IN (SELECT id FROM tags WHERE profile_id=?2 AND code=?3)
                     AND EXISTS (SELECT 1 FROM transactions WHERE id=?1 AND review_status='review')",
                    params![
                        id,
                        request.profile_id,
                        kassiber_transactions::metadata::HELD_TAG
                    ],
                )
                .map_err(database_error)?;
            if removed > 0 {
                conn.execute(
                    "UPDATE transactions SET review_status=NULL WHERE id=?1
                     AND NOT EXISTS (SELECT 1 FROM transaction_edit_events e
                         JOIN transaction_edit_fields f ON f.event_id=e.id
                         WHERE e.transaction_id=?1 AND f.field='review_status')",
                    [&id],
                )
                .map_err(database_error)?;
            }
        }
        if status == "unmatched" {
            if !current.is_empty() {
                for tag in tag_ids.values() {
                    conn.execute(
                        "DELETE FROM transaction_tags WHERE transaction_id=? AND tag_id=?",
                        [&id, tag],
                    )
                    .map_err(database_error)?;
                }
                changed += 1;
                cleared += 1;
                if choice != Some(true) && is_excluded {
                    conn.execute("UPDATE transactions SET excluded=0 WHERE id=?", [&id])
                        .map_err(database_error)?;
                    reactivated += 1;
                }
            }
            continue;
        }
        let desired = choice.unwrap_or(true);
        excluded += i64::from(desired);
        let code = format!("{prefix}-{status}");
        if current.len() == 1 && string(&current[0], "code") == code && is_excluded == desired {
            continue;
        }
        for (suffix, label) in [
            ("matched", format!("{name} matched")),
            ("ambiguous", format!("{name} ambiguous")),
        ] {
            let code = format!("{prefix}-{suffix}");
            if let std::collections::btree_map::Entry::Vacant(entry) = tag_ids.entry(code) {
                let tag = ids.next(conn)?;
                conn.execute("INSERT INTO tags(id,workspace_id,profile_id,code,label,created_at) VALUES(?,?,?,?,?,?)",params![tag,workspace,request.profile_id,entry.key(),label,ids.time(conn)?]).map_err(database_error)?;
                entry.insert(tag);
            }
        }
        for tag in tag_ids.values() {
            conn.execute(
                "DELETE FROM transaction_tags WHERE transaction_id=? AND tag_id=?",
                [&id, tag],
            )
            .map_err(database_error)?;
        }
        conn.execute(
            "INSERT OR IGNORE INTO transaction_tags(transaction_id,tag_id) VALUES(?,?)",
            [&id, &tag_ids[&code]],
        )
        .map_err(database_error)?;
        conn.execute(
            "UPDATE transactions SET excluded=? WHERE id=?",
            params![i64::from(desired), id],
        )
        .map_err(database_error)?;
        changed += 1;
    }
    // Counting such a row later asks whether both are real, like every row an
    // import holds.
    for (_, records) in result
        .iter_mut()
        .filter(|(key, _)| *key == "inserted_records")
    {
        let Py::List(records) = records else { continue };
        for row in records {
            let Some(Py::Str(id)) = kassiber_envelope::get(row, "transaction_id") else {
                continue;
            };
            let Some(peers) = id.as_str().and_then(|id| held_repeats.get(id)) else {
                continue;
            };
            let peers = peers.iter().map(|id| s(id.as_str())).collect();
            kassiber_envelope::set(row, "review", s(inbox::REPEATS));
            kassiber_envelope::set(row, "may_repeat", Py::List(peers));
        }
    }
    kassiber_transactions::metadata::remember_holds(
        conn,
        &request.profile_id,
        held_repeats.into_iter().collect(),
    )?;
    if changed > 0 && !invalidated {
        invalidate_journals(conn, &request.profile_id)?;
    }
    result
        .iter_mut()
        .find(|(k, _)| *k == "journal_invalidated")
        .unwrap()
        .1 = Py::Bool(invalidated || changed > 0);
    result.extend([
        ("matched", Py::from(matched)),
        ("ambiguous", Py::from(ambiguous)),
        ("unmatched", Py::from(unmatched)),
        ("excluded", Py::from(excluded)),
        ("reconciliation_rows", Py::from(total)),
        ("reconciliation_changed", Py::from(changed)),
    ]);
    if cleared > 0 {
        result.push(("reconciliation_flags_cleared", Py::from(cleared)));
    }
    if reactivated > 0 {
        result.push(("reactivated", Py::from(reactivated)));
    }
    Ok(())
}
