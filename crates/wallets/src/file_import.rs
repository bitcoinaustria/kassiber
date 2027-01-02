//! User-triggered ingestion. Document OCR requires an exact local-provider grant.
pub mod analysis;
pub mod assets;
pub mod attachment;
mod binance;
mod bisq;
pub use bisq::holds::{quarantines as bisq_hold_quarantines, REASON as BISQ_HOLD_REASON};
mod btcpay;
mod bull;
mod bull_wallet;
mod changed;
mod coinfinity;
mod coinosv3;
pub(crate) mod csv;
pub mod document;
pub mod document_chat;
mod ecash;
pub mod evidence;
mod exchange;
pub use exchange::WALLET_KIND_MISMATCH;
mod fee_convention;
mod fee_reading;
#[path = "inbox.rs"]
pub mod inbox;
pub use fee_reading::{
    quarantines as fee_reading_quarantines, HOLD_REASON as FEE_READING_HOLD_REASON,
};
pub mod exchange_api;
mod generic_json;
mod history;
pub(crate) use generic_json::BARK_SYNC;
pub use history::Source as HistorySource;
pub mod ledger;
mod ledgerlive;
pub mod legacy;
mod markers;
mod phoenix;
pub(crate) mod platform_csv;
mod pocket;
mod relai;
mod repeat;
mod river;
pub mod samourai;
mod settlement;
mod signatures;
mod strike;
mod swaps;
mod synthetic;
pub mod table_match;
pub use changed::{ChangedRows, HINT as CHANGED_ROWS_HINT};
pub use synthetic::synthetic_csv_identity;
mod tax_platform;
pub use tax_platform::{platform_booked_fees, platform_comparison_legs, ComparisonLeg};
mod traderepublic;
mod twentyone;
mod unclassified;
pub use unclassified::{
    quarantines as unclassified_movement_quarantines, KIND as UNCLASSIFIED_MOVEMENT_KIND,
    REASON as UNCLASSIFIED_MOVEMENT_REASON,
};
mod wasabi;
pub use wasabi::{same_wallet as wasabi_same_wallet, RECORDED as WASABI_RECORDED};
pub mod workbook;
use crate::{config, database_error, invalidate_journals, lifecycle, network, resolve};
use kassiber_envelope::{dict, s, AppError};
use kassiber_pydecimal::{Context, Decimal, DecimalError, Rounding};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::{
    config::DbConfig, params, params_from_iter, types::Value as Sql, Connection, OptionalExtension,
};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const CTX: Context = Context {
    prec: 32,
    rounding: Rounding::HalfEven,
};
type Fields = BTreeMap<String, Sql>;
#[derive(Debug)]
pub struct Request {
    pub profile_id: String,
    pub wallet: String,
    pub file: String,
    pub format: Format,
    pub mode: Option<String>,
    /// A second export read alongside `file`: Bisq's Funds > Transactions CSV.
    pub companion: Option<String>,
    /// The IANA zone of a local-time export's clock (Bisq writes no offset).
    pub timezone: Option<String>,
    /// What to do with rows that look like a stored row under another id
    /// or amount (`changed::Conflict`); `None` refuses such an import.
    pub changed_rows: Option<ChangedRows>,
    /// The file's own statement of whether a send's amount includes its
    /// fee, for rows whose `amount_includes_fee` is blank; only generic
    /// imports take it (`fee_convention`).
    pub amount_includes_fee: Option<bool>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Json,
    Phoenix,
    CoinosV3,
    River,
    Bull,
    BullWallet,
    Coinfinity,
    TwentyOne,
    Strike,
    Pocket,
    Relai,
    TradeRepublic,
    LedgerLive,
    CoinTracking,
    Blockpit,
    Binance,
    Bisq,
    BinanceHistory,
    Bitpanda,
    Kraken,
    Bitvavo,
    Bitstamp,
    Bitfinex,
    Bitcoinde,
    BtcpayCsv,
    BtcpayJson,
    Ledger,
    History(HistorySource),
    Wasabi,
    Document,
}
/// An import's rows, the rows its asset scope left out (formats converted
/// to plan 24), and the record ids an exchange export shows never took
/// effect.
type ScopedLoad = (
    Vec<csv::Row>,
    Option<assets::Tally>,
    Vec<kassiber_pyjson::PyStr>,
);

impl Format {
    /// The importer behind a desktop `source_format`, where one is native.
    pub fn from_source_format(name: &str) -> Option<Self> {
        Some(match name {
            "json" => Self::Json,
            "csv" => Self::Csv,
            "btcpay_json" => Self::BtcpayJson,
            "btcpay_csv" => Self::BtcpayCsv,
            "phoenix_csv" => Self::Phoenix,
            "coinosv3_csv" => Self::CoinosV3,
            "river_csv" => Self::River,
            "bullbitcoin_csv" => Self::Bull,
            "bullbitcoin_wallet_csv" => Self::BullWallet,
            "coinfinity_csv" => Self::Coinfinity,
            "21bitcoin_csv" => Self::TwentyOne,
            "pocketbitcoin_csv" => Self::Pocket,
            "relai_csv" => Self::Relai,
            "traderepublic_csv" => Self::TradeRepublic,
            "strike_csv" => Self::Strike,
            "ledgerlive_csv" => Self::LedgerLive,
            "binance_supplemental_csv" => Self::Binance,
            "bisq_csv" => Self::Bisq,
            "binance_history_csv" => Self::BinanceHistory,
            "bitpanda_csv" => Self::Bitpanda,
            "kraken_csv" => Self::Kraken,
            "bitvavo_csv" => Self::Bitvavo,
            "bitstamp_csv" => Self::Bitstamp,
            "bitfinex_csv" => Self::Bitfinex,
            "bitcoinde_csv" => Self::Bitcoinde,
            "cointracking_csv" => Self::CoinTracking,
            "blockpit_csv" => Self::Blockpit,
            "wasabi_bundle" => Self::Wasabi,
            "generic_ledger" => Self::Ledger,
            _ => Self::History(history::by_name(name)?),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Document => "document_import",
            Self::Wasabi => "wasabi_bundle",
            Self::Csv => "csv",
            Self::BtcpayCsv => "btcpay_csv",
            Self::BtcpayJson => "btcpay_json",
            Self::Json => "json",
            Self::Phoenix => "phoenix_csv",
            Self::CoinosV3 => "coinosv3_csv",
            Self::River => "river_csv",
            Self::Bull => "bullbitcoin_csv",
            Self::BullWallet => "bullbitcoin_wallet_csv",
            Self::Coinfinity => "coinfinity_csv",
            Self::TwentyOne => "21bitcoin_csv",
            Self::Strike => "strike_csv",
            Self::Pocket => "pocketbitcoin_csv",
            Self::Relai => "relai_csv",
            Self::TradeRepublic => "traderepublic_csv",
            Self::LedgerLive => "ledgerlive_csv",
            Self::CoinTracking => "cointracking_csv",
            Self::Blockpit => "blockpit_csv",
            Self::Binance => "binance_supplemental_csv",
            Self::Bisq => "bisq_csv",
            Self::BinanceHistory => "binance_history_csv",
            Self::Bitpanda => "bitpanda_csv",
            Self::Kraken => "kraken_csv",
            Self::Bitvavo => "bitvavo_csv",
            Self::Bitstamp => "bitstamp_csv",
            Self::Bitfinex => "bitfinex_csv",
            Self::Bitcoinde => "bitcoinde_csv",
            Self::Ledger => "generic_ledger",
            Self::History(source) => source.name(),
        }
    }
    fn load(self, file: &str) -> Result<Vec<csv::Row>, AppError> {
        match self {
            // Exchange exports: the registry names each one's parser.
            Self::BinanceHistory
            | Self::Bitpanda
            | Self::Kraken
            | Self::Bitvavo
            | Self::Bitstamp
            | Self::Bitfinex
            | Self::Bitcoinde => Ok(exchange_api::load_file(self, file, None)?
                .map(|(rows, ..)| rows)
                .unwrap_or_default()),
            Self::Document => Err(AppError::new(
                "validation",
                "Document imports require reviewed draft rows",
            )),
            Self::CoinTracking | Self::Blockpit => tax_platform::load(file, self),
            Self::Wasabi => wasabi::load(file).and_then(|b| wasabi::rows(&b.records)),
            Self::Json => generic_json::load(file),
            Self::BtcpayCsv | Self::BtcpayJson => btcpay::load(file, self == Self::BtcpayJson),
            Self::Csv => {
                let rows = csv::load(file)?;
                settlement::check(&rows, &[])?;
                Ok(rows)
            }
            Self::Binance => binance::parse(csv::load(file)?, None, &mut Default::default()),
            Self::Bisq => Err(AppError::new(
                "internal_error",
                "Bisq imports read the book for their escrow timeline",
            )),
            Self::Phoenix => phoenix::parse(csv::load(file)?),
            Self::CoinosV3 => coinosv3::read(file).map(|(rows, _)| rows),
            Self::River => river::parse(csv::load(file)?, &mut Default::default()),
            Self::Bull => bull::parse(csv::load(file)?, None, &mut Default::default()),
            Self::BullWallet => bull_wallet::parse(csv::load(file)?),
            Self::Coinfinity => coinfinity::parse(csv::load(file)?, None, &mut Default::default()),
            Self::TwentyOne => twentyone::parse(csv::load(file)?, &mut Default::default()),
            Self::Strike => strike::parse(csv::load(file)?, &mut Default::default()),
            Self::Pocket => pocket::parse(csv::load(file)?, &mut Default::default()),
            Self::Relai => relai::parse(csv::load(file)?),
            Self::TradeRepublic => traderepublic::load(file),
            Self::LedgerLive => ledgerlive::parse(csv::load(file)?, None, &mut Default::default()),
            Self::Ledger => ledger::load(file, None),
            Self::History(_) => Err(AppError::new(
                "validation",
                "Use Smart Import for transaction histories",
            )),
        }
    }
    /// The rows a wallet import keeps under the wallet's asset scope, and,
    /// for a format converted to docs/plan/24-crypto-assets.md, the rows the
    /// scope left out. Other formats are still Bitcoin-only and return no
    /// tally.
    fn load_for(
        self,
        file: &str,
        target: tax_platform::Target<'_>,
    ) -> Result<(Vec<csv::Row>, Option<assets::Tally>), AppError> {
        self.load_for_voided(file, target)
            .map(|(rows, tally, _)| (rows, tally))
    }
    /// [`Self::load_for`], with the record ids an exchange export shows
    /// never took effect (a Bitvavo withdrawal and its reversal), which the
    /// import checks against the wallet's stored rows under its write lock.
    fn load_for_voided(
        self,
        file: &str,
        target: tax_platform::Target<'_>,
    ) -> Result<ScopedLoad, AppError> {
        if let Some((rows, tally, voided)) = exchange_api::load_file(self, file, Some(target))? {
            return Ok((rows, Some(tally), voided));
        }
        self.load_scoped(file, target)
            .map(|(rows, tally)| (rows, tally, vec![]))
    }
    fn load_scoped(
        self,
        file: &str,
        target: tax_platform::Target<'_>,
    ) -> Result<(Vec<csv::Row>, Option<assets::Tally>), AppError> {
        match self {
            Self::CoinTracking | Self::Blockpit => {
                tax_platform::load_for(file, self, target).map(|(rows, tally)| (rows, Some(tally)))
            }
            Self::TradeRepublic => {
                let mut tally = assets::Tally::default();
                let rows = traderepublic::parse(
                    traderepublic::rows(&csv::read_text(file)?)?,
                    Some(target.scope),
                    &mut tally,
                )?;
                Ok((rows, Some(tally)))
            }
            Self::Binance | Self::Coinfinity | Self::LedgerLive => {
                let parse = match self {
                    Self::Binance => binance::parse,
                    Self::Coinfinity => coinfinity::parse,
                    _ => ledgerlive::parse,
                };
                let mut tally = assets::Tally::default();
                let rows = parse(csv::load(file)?, Some(target.scope), &mut tally)?;
                Ok((rows, Some(tally)))
            }
            Self::Bull => {
                let mut tally = assets::Tally::default();
                let rows = bull::parse(csv::load(file)?, Some(target.scope), &mut tally)?;
                Ok((rows, Some(tally)))
            }
            _ => self.load(file).map(|rows| (rows, None)),
        }
    }
    /// Whether the format reads the wallet's asset scope (`load_for`).
    fn scoped(self) -> bool {
        matches!(
            self,
            Self::History(_)
                | Self::CoinTracking
                | Self::Blockpit
                | Self::Binance
                | Self::Coinfinity
                | Self::LedgerLive
                | Self::TradeRepublic
                | Self::Bull
        ) || exchange_api::file_exchange(self)
    }
    fn evidence(self) -> bool {
        matches!(
            self,
            Self::Bull | Self::Coinfinity | Self::Pocket | Self::Relai | Self::Binance
        )
    }
    fn migration(self) -> bool {
        matches!(self, Self::CoinTracking | Self::Blockpit)
    }
    fn migration_kind(self) -> &'static str {
        match self {
            Self::Blockpit => "blockpit",
            Self::History(source) => source.name(),
            _ => "cointracking",
        }
    }
    fn active(self) -> bool {
        matches!(self, Self::TwentyOne | Self::Strike | Self::TradeRepublic)
            || self == Self::Bisq
            || self == Self::Bitpanda
            || self == Self::Kraken
            || self == Self::Bitvavo
            || self == Self::Bitstamp
            || self == Self::Bitfinex
            || self == Self::Bitcoinde
    }
    fn provider(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::History(source) => (source.label(), "custom", "history_rows"),
            Self::Binance => ("Binance", "binance", "binance_rows"),
            Self::Bitpanda => ("Bitpanda", "bitpanda", "bitpanda_rows"),
            Self::Kraken => ("Kraken", "kraken", "kraken_rows"),
            Self::Bitvavo => ("Bitvavo", "bitvavo", "bitvavo_rows"),
            Self::Bitstamp => ("Bitstamp", "bitstamp", "bitstamp_rows"),
            Self::Bitfinex => ("Bitfinex", "bitfinex", "bitfinex_rows"),
            Self::Bitcoinde => ("Bitcoin.de", "bitcoinde", "bitcoinde_rows"),
            Self::Coinfinity => ("Coinfinity", "coinfinity", "coinfinity_rows"),
            Self::Pocket => ("Pocket Bitcoin", "pocketbitcoin", "pocketbitcoin_rows"),
            Self::TwentyOne => ("21bitcoin", "21bitcoin", "twentyonebitcoin_rows"),
            Self::Relai => ("Relai", "relai", "relai_rows"),
            Self::TradeRepublic => ("Trade Republic", "traderepublic", "traderepublic_rows"),
            Self::Strike => ("Strike", "strike", "strike_rows"),
            Self::Bisq => ("Bisq", "bisq", "bisq_rows"),
            Self::River => ("River", "river", "river_rows"),
            Self::BinanceHistory => ("Binance", "binance", "binance_rows"),
            _ => ("Bull Bitcoin", "bullbitcoin", "bullbitcoin_rows"),
        }
    }
}
/// Explicit entropy/clock injection for parity tests, never sourced from
/// environment variables in a production build.
pub struct Identity {
    pub ids: Vec<String>,
    pub timestamp: String,
}
struct Ids<'a> {
    identity: Option<&'a Identity>,
    at: usize,
}
impl Ids<'_> {
    fn next(&mut self, conn: &Connection) -> Result<String, AppError> {
        if let Some(identity) = self.identity {
            let id = identity
                .ids
                .get(self.at)
                .ok_or_else(|| AppError::new("internal_error", "Import test identities exhausted"))?
                .clone();
            self.at += 1;
            Ok(id)
        } else {
            lifecycle::uuid(conn)
        }
    }
    fn time(&self, conn: &Connection) -> Result<String, AppError> {
        self.identity
            .map_or_else(|| lifecycle::now(conn), |i| Ok(i.timestamp.clone()))
    }
}
fn decimal_error(e: DecimalError) -> AppError {
    let name = match e {
        DecimalError::Overflow => "Overflow",
        DecimalError::DivisionByZero => "DivisionByZero",
        _ => "InvalidOperation",
    };
    AppError::new("internal_error", format!("[<class 'decimal.{name}'>]"))
}
fn text(row: &Json, key: &str) -> String {
    row.get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}
/// A file row whose importer reads the export's send amount as the wallet
/// debit with the fee already in it (Ledger Live, Phoenix). Re-importing such
/// an export marks the same row stored by an earlier run of that format,
/// which kept the fee on top, fee-inclusive (`merge`).
const FEE_INCLUSIVE_REPAIR: &str = "_fee_inclusive_repair";
/// A file row booked at a later moment of the same order than an earlier
/// run of its format stored it: Strike's executed target order, which that
/// run stored as the reservation, at its initiation and under the `Sale`
/// kind. Re-importing the export moves such a stored row to the row's date
/// and kind (`merge`).
const REDATE_REPAIR: &str = "_redate_repair";
fn optional(row: &Json, key: &str) -> Option<String> {
    let text = text(row, key);
    let text = kassiber_pytext::strip(&text);
    (!text.is_empty()).then(|| text.to_owned())
}
fn dec(value: &str) -> Result<Decimal, AppError> {
    kassiber_pytext::strip(value.if_empty("0"))
        .parse()
        .map_err(|_| AppError::new("app_error", format!("Invalid decimal value: {value}")))
}
#[derive(Clone)]
enum PriceNumber {
    Finite(Decimal),
    Special(String),
}
impl PriceNumber {
    fn parse(value: &str) -> Result<Self, AppError> {
        match special(value) {
            Some(v) => Ok(Self::Special(v)),
            None => dec(value).map(Self::Finite),
        }
    }
    fn finite(self, field: &str) -> Result<Self, AppError> {
        let text = match self {
            Self::Finite(value) => value.to_string(),
            Self::Special(text) => text,
        };
        kassiber_pydecimal::finite_price(&text)
            .map(Self::Finite)
            .map_err(|e| AppError::new("validation", e.message(field)))
    }
    fn import_price(value: &str, field: &str) -> Result<Self, AppError> {
        Self::parse(value)
            .map_err(|_| AppError::new("validation", format!("{field} must be a decimal number")))?
            .finite(field)
    }
    fn multiply(&self, amount: &Decimal) -> Result<Self, AppError> {
        match self {
            Self::Finite(v) => amount.mul(v, &CTX).map(Self::Finite).map_err(decimal_error),
            Self::Special(v)
                if v.contains("sNaN") || v.contains("Infinity") && amount.is_zero() =>
            {
                Err(decimal_error(DecimalError::InvalidOperation))
            }
            Self::Special(v) => Ok(Self::Special(v.clone())),
        }
    }
    fn exact(&self) -> Result<String, AppError> {
        match self {
            Self::Finite(v) => v.to_fixed_string().map_err(decimal_error),
            Self::Special(v) => Ok(v.clone()),
        }
    }
    fn float(&self) -> Result<Sql, AppError> {
        let exact = self.exact()?;
        if exact.contains("sNaN") {
            return Err(AppError::new(
                "internal_error",
                "cannot convert signaling NaN to float",
            ));
        }
        // SQLite binds a quiet NaN as NULL, while the exact spelling remains.
        if exact.contains("NaN") {
            return Ok(Sql::Null);
        }
        Ok(Sql::Real(kassiber_pytext::parse_float(&exact).unwrap_or(
            if exact.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            },
        )))
    }
}
fn amount_is_zero(value: &PriceNumber) -> bool {
    matches!(value, PriceNumber::Finite(v) if v.is_zero())
}
fn special(input: &str) -> Option<String> {
    let raw = kassiber_pytext::strip(input).replace('_', "");
    let negative = raw.starts_with('-');
    let raw = raw
        .strip_prefix('+')
        .or_else(|| raw.strip_prefix('-'))
        .unwrap_or(&raw);
    let lower = raw.to_ascii_lowercase();
    let sign = if negative { "-" } else { "" };
    if ["inf", "infinity"].contains(&lower.as_str()) {
        return Some(format!("{sign}Infinity"));
    }
    let (prefix, digits) = if let Some(digits) = lower.strip_prefix("snan") {
        ("sNaN", digits)
    } else {
        ("NaN", lower.strip_prefix("nan")?)
    };
    let digits = digits
        .chars()
        .map(|c| kassiber_pytext::decimal_value(u32::from(c)).map(|n| char::from(b'0' + n as u8)))
        .collect::<Option<String>>()?;
    Some(format!("{sign}{prefix}{}", digits.trim_start_matches('0')))
}
trait Empty {
    fn if_empty<'a>(&'a self, fallback: &'a str) -> &'a str;
}
impl Empty for str {
    fn if_empty<'a>(&'a self, fallback: &'a str) -> &'a str {
        if self.is_empty() {
            fallback
        } else {
            self
        }
    }
}
fn msat(d: &Decimal) -> Result<i64, AppError> {
    let d = d.mul(&dec("100000000000")?, &CTX).map_err(decimal_error)?;
    let result = d
        .quantize(
            0,
            &Context {
                prec: 1000,
                rounding: Rounding::HalfUp,
            },
        )
        .map_err(decimal_error)?
        .to_fixed_string()
        .map_err(decimal_error)?;
    result.parse().map_err(|_| {
        AppError::new(
            "internal_error",
            "Python int too large to convert to SQLite INTEGER",
        )
    })
}
fn sql(value: Option<String>) -> Sql {
    value.map_or(Sql::Null, Sql::Text)
}
/// Hash source labels custody trusts as an adapter's own
/// (`kassiber_custody` `exchange_lightning::origin`): `importer` from the
/// Strike, River, Phoenix and Bull Bitcoin wallet importers, `btcpay` and
/// `btcpay_bark` from the BTCPay sync, which is no file import.
const ADAPTER_HASH_SOURCES: [&str; 3] = ["importer", "btcpay", "btcpay_bark"];

/// A file of another format may name any hash source, but only the adapter
/// that writes a label may store it: elsewhere it is the file's own report
/// (`generic_ledger`). A row this import merges into keeps the label the
/// import stored, so a hash a generic file fills onto an adapter's row never
/// reads as the adapter's.
fn own_hash_sources(format: Format, records: &mut [Record]) {
    let importer = matches!(
        format,
        Format::Strike | Format::River | Format::Phoenix | Format::BullWallet | Format::CoinosV3
    );
    for record in records {
        let label = kassiber_pytext::lower(kassiber_pytext::strip(&string(
            &record.fields,
            "payment_hash_source",
        )));
        if ADAPTER_HASH_SOURCES.contains(&label.as_str()) && !(importer && label == "importer") {
            record.fields.insert(
                "payment_hash_source".into(),
                Sql::Text("generic_ledger".into()),
            );
        }
    }
}

fn string(fields: &Fields, key: &str) -> String {
    match fields.get(key) {
        Some(Sql::Text(v)) => v.clone(),
        _ => String::new(),
    }
}
fn truthy(value: Option<&Sql>) -> bool {
    match value {
        None | Some(Sql::Null) => false,
        Some(Sql::Text(s)) => !s.is_empty(),
        Some(Sql::Integer(n)) => *n != 0,
        Some(Sql::Real(n)) => *n != 0.,
        Some(Sql::Blob(v)) => !v.is_empty(),
    }
}
fn hash(value: &str) -> Option<String> {
    let text = kassiber_pytext::strip(value).to_lowercase();
    let mut half = false;
    let valid = text.bytes().all(|b| {
        if b.is_ascii_hexdigit() {
            half = !half;
            true
        } else {
            !half && matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
        }
    });
    (text.len() == 64 && valid && !half).then_some(text)
}
fn asset(value: &str) -> String {
    let value = kassiber_pytext::strip(value);
    if value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        value.to_lowercase()
    } else if ["l-btc", "lbtc"].contains(&value.to_lowercase().as_str()) {
        "LBTC".into()
    } else {
        value.to_uppercase()
    }
}
fn timestamp(
    row: &Json,
    keys: &[&str],
    required: bool,
    generic: bool,
) -> Result<Option<String>, AppError> {
    let value = keys
        .iter()
        .map(|key| text(row, key))
        .find(|v| !v.is_empty());
    match value {
        Some(v) => {
            let text = kassiber_pytext::strip(&v);
            // The ISO parser accepts arbitrary separators, including a digit.
            // A run of digits can only be the declared compact calendar day.
            if text.len() > 10 && text.bytes().all(|b| b.is_ascii_digit()) {
                return Err(AppError::new("validation", "Ambiguous numeric date")
                    .with_hint("Use an ISO date or RFC3339 with an explicit UTC offset."));
            }
            if generic && text.contains('.') {
                crate::time::timestamp(&crate::time::table_date(text)).map(Some)
            } else {
                crate::time::timestamp(&v).map(Some)
            }
        }
        None if required
            || keys
                .iter()
                .any(|key| row.get(*key) == Some(&Json::Bool(false))) =>
        {
            Err(AppError::new("app_error", "Missing occurred_at/date value"))
        }
        None => Ok(None),
    }
}
/// The shared raw marker of a row whose source time is known only to the
/// day (`"day"`); its `occurred_at` is midnight UTC of that day.
pub(crate) const TIME_PRECISION: &str = "_kassiber_time_precision";
fn priority(kind: &str, legacy: &str) -> i32 {
    match kind {
        "fmv_provider" => 10,
        "manual_rate_cache" => 20,
        "generic_import" => 30,
        "wallet_export" => 40,
        "btcpay_wallet_export" => 45,
        "exchange_execution" => 70,
        "btcpay_invoice" | "btcpay_payment" | "btcpay_payout" => 80,
        "manual_override" => 100,
        _ => match legacy {
            "manual" => 100,
            "rates_cache" => 10,
            "import" => 30,
            _ => 0,
        },
    }
}
const PRICE: &[&str] = &[
    "fiat_rate",
    "fiat_value",
    "fiat_rate_exact",
    "fiat_value_exact",
    "fiat_price_source",
    "pricing_source_kind",
    "pricing_provider",
    "pricing_pair",
    "pricing_timestamp",
    "pricing_fetched_at",
    "pricing_granularity",
    "pricing_method",
    "pricing_external_ref",
    "pricing_quality",
];
#[derive(Clone)]
struct Record {
    fields: Fields,
    amount: Decimal,
    fee: Decimal,
    fingerprint_identity: Option<String>,
    ignore_fee: bool,
    binding_errors: BTreeMap<String, AppError>,
    economics: bool,
    tolerance: i64,
    deferred: Option<AppError>,
    /// A Bull Bitcoin wallet-history row (`bull_wallet::MARK`).
    bull: Option<Bull>,
    /// True only for rows normalized inside BTCPay Bark sync (`import_records`).
    bark_sync: bool,
    /// True only for rows normalized inside BTCPay on-chain wallet sync
    /// (`import_records` with a `btcpay:` label).
    btcpay_sync: bool,
    /// A row held for review: stored excluded and tagged with this reason,
    /// set only by the coinos v3 import (`coinosv3::SPENT_ELSEWHERE`), by
    /// Smart Import (`inbox::HOLDS`) and by an exchange's sync
    /// (`inbox::tool_tags`).
    hold: Option<&'static str>,
    /// The stored transactions a held row may repeat, or is like.
    repeats: Vec<String>,
    /// The ledger row that books this provider movement back, set only by
    /// native Kraken readers (`exchange_api::reversed`); the marker of any
    /// other input is stripped (`generic_json::REVERSED_BY`).
    reversed_by: Option<String>,
    /// [`FEE_INCLUSIVE_REPAIR`]: a stored copy from this format may take the
    /// row's fee inclusion.
    fee_inclusive_repair: bool,
    /// The row's file says whether its amount includes the fee: its own
    /// `amount_includes_fee` or the file-wide statement (`fee_convention`).
    fee_stated: bool,
    /// [`REDATE_REPAIR`]: a stored copy from this format may take the row's
    /// date and kind.
    redate_repair: bool,
}

impl Record {
    fn with_external_id(&self, external_id: &str) -> Self {
        let mut copy = self.clone();
        copy.fields
            .insert("external_id".into(), Sql::Text(external_id.to_owned()));
        copy
    }
}
/// How a Bull Bitcoin wallet-history row books: it matches a transaction of
/// the wallet by txid whatever its amounts, because an observation's own
/// amounts win, and it never inserts a second row for that txid.
#[derive(Clone, Debug, Default)]
struct Bull {
    /// Bull's `type` (`onchain`, `payjoin_send`, `chain_swap`, ...).
    kind: String,
    /// The export is provably v6.13 or later.
    generation_c: bool,
    /// Book only as a match; never insert.
    match_only: bool,
    /// Insert excluded from accounting and tagged for this review reason.
    review: Option<String>,
}
impl Bull {
    fn from_row(row: &Json) -> Option<Self> {
        let mark = row.get(bull_wallet::MARK)?.as_object()?;
        Some(Self {
            kind: mark
                .get("type")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned(),
            generation_c: mark.get("generation_c") == Some(&Json::Bool(true)),
            match_only: mark.get("match_only") == Some(&Json::Bool(true)),
            review: mark.get("review").and_then(Json::as_str).map(str::to_owned),
        })
    }
    /// The row states a negative amount or fee.
    fn negative(&self) -> bool {
        self.review.as_deref() == Some(bull_wallet::REVIEW_NEGATIVE)
    }
}
impl Record {
    fn insert_binding_error(&self) -> Option<&AppError> {
        // Match the reference INSERT parameter order, rather than map order.
        [
            "external_id",
            "asset",
            "fiat_currency",
            "pricing_source_kind",
            "pricing_provider",
            "pricing_pair",
            "pricing_granularity",
            "pricing_method",
            "pricing_external_ref",
            "pricing_quality",
            "kind",
            "description",
            "counterparty",
            "raw_json",
            "payment_hash_source",
        ]
        .into_iter()
        .find_map(|key| self.binding_errors.get(key))
    }
}
fn normalize(input: &csv::Row) -> Result<Record, AppError> {
    normalize_labeled(input, "", false)
}
/// `normalize_import_record(record, source_label)`: an unpriced kind is
/// inferred from the source label when the row names none.
fn normalize_labeled(input: &csv::Row, label: &str, generic: bool) -> Result<Record, AppError> {
    let mut record = normalize_row(input, label, generic)?;
    // Every imported row passes here before it is matched or stored.
    for (key, value) in record.fields.iter_mut() {
        if let Sql::Text(text) = value {
            let safe = if key.as_str() == "raw_json" {
                ecash::json_without_tokens(text)
            } else {
                ecash::without_tokens(text)
            };
            if let Some(safe) = safe {
                *text = safe;
            }
        }
    }
    Ok(record)
}
fn normalize_row(input: &csv::Row, label: &str, generic: bool) -> Result<Record, AppError> {
    if let Some(original) = &input.original {
        let evidence = generic_json::raw(generic_json::evidence(original));
        let mut prepared = generic_json::prepare(original, &evidence)?;
        if let (Some(stated), Some(object)) = (
            input.data.get(fee_convention::FILE_STATEMENT),
            prepared.data.as_object_mut(),
        ) {
            object.insert(fee_convention::FILE_STATEMENT.into(), stated.clone());
        }
        let (evidence, evidence_error) = match evidence {
            Ok(evidence) => (Some(evidence), None),
            Err(error) => (None, Some(error)),
        };
        let mut record = normalize_values(&prepared, evidence, label, generic)?;
        for key in ["kind", "description", "counterparty"] {
            match generic_json::metadata(original, key) {
                Ok(value) => {
                    record.fields.insert(key.into(), value);
                }
                Err(error) => {
                    let nonempty = kassiber_envelope::get(original, key)
                        .is_some_and(kassiber_envelope::truthy);
                    record.fields.insert(
                        key.into(),
                        Sql::Blob(if nonempty { vec![1] } else { vec![] }),
                    );
                    record.binding_errors.insert(key.into(), error);
                }
            }
        }
        record.binding_errors.extend(generic_json::text_bindings(
            original,
            &record.fields,
            evidence_error,
        ));
        return Ok(record);
    }
    normalize_values(input, None, label, generic)
}

/// [`normalize_row`] of a row whose values are text. `evidence` is what
/// [`generic_json::raw`] gives for its `raw_json`, where the caller has it.
fn normalize_values(
    input: &csv::Row,
    evidence: Option<(String, Json)>,
    label: &str,
    generic: bool,
) -> Result<Record, AppError> {
    let row = &input.data;
    let amount_special = special(&text(row, "amount"));
    let amount = if amount_special.is_some() {
        dec("0")?
    } else {
        dec(&text(row, "amount"))?
    };
    let direction = text(row, "direction");
    let direction = if direction.is_empty() {
        if amount_special.as_ref().is_some_and(|v| v.contains("NaN")) {
            return Err(decimal_error(DecimalError::InvalidOperation));
        }
        if amount.is_negative() {
            "outbound"
        } else {
            "inbound"
        }
    } else {
        match kassiber_pytext::strip(&direction).to_lowercase().as_str() {
            "in" | "inbound" | "receive" | "received" | "deposit" | "credit" | "buy" => "inbound",
            "out" | "outbound" | "send" | "sent" | "withdrawal" | "withdraw" | "debit" | "sell" => {
                "outbound"
            }
            _ => {
                return Err(AppError::new(
                    "app_error",
                    format!("Unsupported direction '{direction}'"),
                ))
            }
        }
    };
    // Another asset's exactness is checked on the value as parsed, before
    // the context-rounded `abs` could shorten it.
    let parsed_amount = amount.copy_abs();
    let amount = amount.abs(&CTX).map_err(decimal_error)?;
    let fee_special = special(&text(row, "fee"));
    if amount_special
        .as_ref()
        .into_iter()
        .chain(fee_special.as_ref())
        .any(|s| s.contains("sNaN"))
    {
        return Err(decimal_error(DecimalError::InvalidOperation));
    }
    let parsed_fee = if fee_special.is_some() {
        dec("0")?
    } else {
        dec(&text(row, "fee"))?.copy_abs()
    };
    let fee = parsed_fee.abs(&CTX).map_err(decimal_error)?;
    // The row's own statement wins over the file's; its error keeps its
    // place below.
    let own_statement = fee_convention::statement(&text(row, "amount_includes_fee"));
    // The file-wide statement is about sends that move an amount; a receipt
    // keeps its own, and a fee-only row (no amount) reads the same either way.
    let file_statement = row
        .get(fee_convention::FILE_STATEMENT)
        .and_then(Json::as_bool)
        .filter(|_| direction == "outbound" && !amount.is_zero());
    let includes_fee = match &own_statement {
        Ok(own) => own.or(file_statement),
        Err(_) => None,
    };
    // What a fee-inclusive send moved: a derived value prices it, not the
    // fee in its amount.
    let priced_amount = if includes_fee == Some(true) && direction == "outbound" && fee <= amount {
        amount.sub(&fee, &CTX).map_err(decimal_error)?
    } else {
        amount.clone()
    };
    let rate = (!text(row, "fiat_rate").is_empty())
        .then(|| PriceNumber::import_price(&text(row, "fiat_rate"), "fiat_rate"))
        .transpose()?;
    let value = (!text(row, "fiat_value").is_empty())
        .then(|| PriceNumber::import_price(&text(row, "fiat_value"), "fiat_value"))
        .transpose()?;
    let source = text(row, "pricing_source_kind");
    let fallback = text(row, "fiat_price_source_kind");
    let stated_source = source.if_empty(&fallback);
    // An execution's cash leg includes trading fees. Its market quote
    // can legitimately differ from the effective price used by journals.
    let execution = kassiber_pytext::strip(stated_source)
        .eq_ignore_ascii_case("exchange_execution")
        && matches!(
            (direction, text(row, "kind").as_str()),
            ("inbound", "buy") | ("outbound", "sell")
        );
    if generic && !execution {
        if let (Some(unit), Some(total)) = (&rate, &value) {
            let code = text(row, "fiat_currency");
            // Match the stored quantity. A send with zero principal
            // prices the fee, whether paid on top or inside the debit.
            let parts = kassiber_pydecimal::RowAmounts::from_row(
                direction,
                i128::from(msat(&amount)?),
                i128::from(msat(&fee)?),
                includes_fee.unwrap_or(false),
            );
            let priced = dec(&parts.priced.to_string())?
                .div(&dec("100000000000")?, &CTX)
                .map_err(decimal_error)?;
            if !settlement::agrees(
                &PriceNumber::Finite(priced),
                unit,
                total,
                if code.is_empty() { "EUR" } else { &code },
            )? {
                return Err(AppError::new(
                    "validation",
                    "fiat_rate disagrees with amount and fiat_value",
                ));
            }
        }
    }
    let value = match value {
        Some(v) => Some(v),
        None => rate
            .as_ref()
            .map(|r| {
                if let Some(special) = &amount_special {
                    if special.contains("Infinity") && amount_is_zero(r) {
                        return Err(decimal_error(DecimalError::InvalidOperation));
                    }
                    return Err(AppError::new(
                        "validation",
                        "fiat_value must be a finite decimal number",
                    ));
                }
                r.multiply(&priced_amount)?.finite("fiat_value")
            })
            .transpose()?,
    };
    // The generic ledger pairs a rate and a total over the whole debit; a
    // fee-inclusive send prices the principal it moved. A stated total (a
    // cash leg) keeps its value and takes the principal's rate; a stated unit
    // rate (a mapped rate column) keeps its rate and reprices the principal.
    let (rate, value) = match (&rate, &value) {
        (Some(unit), Some(PriceNumber::Finite(total)))
            if text(row, "pricing_method") == "generic_ledger"
                && priced_amount != amount
                && !priced_amount.is_zero() =>
        {
            if row.get("ledger_rate_given").and_then(Json::as_bool) == Some(true) {
                let repriced = unit.multiply(&priced_amount)?.finite("fiat_value")?;
                (rate, Some(repriced))
            } else {
                let unit = total.div(&priced_amount, &CTX).map_err(decimal_error)?;
                (Some(PriceNumber::Finite(unit)), value)
            }
        }
        _ => (rate, value),
    };
    // A value-only price stays a total assertion: its unit rate is validated
    // but not stored, so a later amount correction cannot rescale it.
    match (&rate, &value) {
        (None, Some(_)) if amount_special.is_some() => {
            let special = amount_special.as_ref().unwrap();
            if special.contains("NaN") {
                return Err(AppError::new(
                    "validation",
                    "fiat_rate must be a finite decimal number",
                ));
            }
        }
        (None, Some(PriceNumber::Finite(value))) if !priced_amount.is_zero() => {
            let rate = value.div(&priced_amount, &CTX).map_err(decimal_error)?;
            PriceNumber::Finite(rate).finite("fiat_rate")?;
        }
        _ => (),
    }
    let priced = rate.is_some() || value.is_some();
    if input.rest.is_some()
        && row.get("raw_json").is_none_or(Json::is_null)
        && !row.as_object().unwrap().is_empty()
    {
        return Err(AppError::new(
            "internal_error",
            "'<' not supported between instances of 'NoneType' and 'str'",
        ));
    }
    let (raw_json, raw) = match evidence {
        Some(evidence) => evidence,
        None => {
            let supplied_raw = if let Some(raw) = row.get("raw_json").filter(|v| !v.is_null()) {
                raw.clone()
            } else {
                let mut raw = row.clone();
                raw.as_object_mut()
                    .unwrap()
                    .remove(fee_convention::FILE_STATEMENT);
                if let Some(rest) = &input.rest {
                    raw.as_object_mut()
                        .unwrap()
                        .insert("null".into(), json!(rest));
                }
                raw
            };
            let supplied_raw = supplied_raw
                .as_str()
                .map_or_else(|| config::stored_json(&supplied_raw), str::to_owned);
            generic_json::raw(&Py::from(supplied_raw.as_str()))?
        }
    };
    let (raw_json, raw) = generic_json::stamp_provenance(label, raw_json, raw)?;
    let (raw_json, raw) = match (&own_statement, file_statement) {
        (Ok(None), Some(stated)) => fee_convention::stamp(raw_json, raw, stated)?,
        _ => (raw_json, raw),
    };
    let occurred = timestamp(row, &["occurred_at", "timestamp", "date"], true, generic)?.unwrap();
    let confirmed = timestamp(row, &["confirmed_at"], false, generic)?;
    let pricing_timestamp = timestamp(row, &["pricing_timestamp"], false, generic)?
        .or_else(|| priced.then(|| confirmed.clone().unwrap_or_else(|| occurred.clone())));
    let kind = if priced {
        let label = kassiber_pytext::lower(kassiber_pytext::strip(label));
        let inferred = if label.starts_with("btcpay") {
            "btcpay_wallet_export"
        } else if label.starts_with("phoenix") {
            "wallet_export"
        } else {
            "generic_import"
        };
        kassiber_pytext::strip(stated_source.if_empty(inferred)).to_lowercase()
    } else {
        String::new()
    };
    let quality = if priced {
        optional(row, "pricing_quality")
            .map(|s| s.to_lowercase())
            .unwrap_or_else(|| {
                if kind == "generic_import" {
                    "provider_sample".into()
                } else {
                    "exact".into()
                }
            })
    } else {
        "missing".into()
    };
    let mut fields = Fields::new();
    fields.insert(
        "external_id".into(),
        Sql::Text(text(row, "txid").if_empty(&text(row, "id")).to_owned()),
    );
    let native_id = hash(&string(&fields, "external_id"));
    let txid = native_id.as_ref().is_some_and(|id| {
        let declared = text(row, "external_id_kind")
            .if_empty(&text(&raw, "external_id_kind"))
            .trim()
            .to_lowercase();
        ["txid", "transaction_hash", "onchain_txid"].contains(&declared.as_str())
            || [row, &raw].iter().any(|payload| {
                let mut payloads = vec![*payload];
                for k in ["tx", "ownership_graph"] {
                    if let Some(v) = payload.get(k) {
                        payloads.push(v);
                    }
                }
                payloads.iter().any(|p| {
                    p.as_object().is_some_and(|o| {
                        o.iter().any(|(k, v)| {
                            let key: String = k
                                .to_lowercase()
                                .chars()
                                .filter(|c| c.is_alphanumeric())
                                .collect();
                            [
                                "txid",
                                "txhash",
                                "transactionid",
                                "transactionhash",
                                "onchaintxid",
                            ]
                            .contains(&key.as_str())
                                && v.as_str().and_then(hash).as_ref() == Some(id)
                        })
                    })
                })
            })
    });
    fields.insert("external_id_kind".into(), sql(txid.then(|| "txid".into())));
    fields.insert("occurred_at".into(), Sql::Text(occurred));
    fields.insert("confirmed_at".into(), sql(confirmed));
    fields.insert("direction".into(), Sql::Text(direction.into()));
    let code = asset(text(row, "asset").if_empty("BTC"));
    fields.insert("asset".into(), Sql::Text(code.clone()));
    let integer_error = |v: &String| {
        AppError::new(
            "internal_error",
            if v.contains("NaN") {
                "cannot convert NaN to integer"
            } else {
                "cannot convert Infinity to integer"
            },
        )
    };
    if let Some(v) = &amount_special {
        return Err(integer_error(v));
    }
    let fetched_at = timestamp(row, &["pricing_fetched_at"], false, generic)?;
    // `pricing_payload(amount_msat=...)` bounds the valuation each price
    // implies for the row's quantity before anything is stored.
    let exact = |v: &Option<PriceNumber>| v.as_ref().map(PriceNumber::exact).transpose();
    kassiber_pydecimal::validate_transaction_price(
        "pricing input",
        &kassiber_pydecimal::btc_to_msat(&amount, &CTX).map_err(decimal_error)?,
        exact(&rate)?.as_deref(),
        exact(&value)?.as_deref(),
        &CTX,
    )
    .map_err(|error| match error {
        kassiber_pydecimal::TransactionPriceError::Validation(message) => {
            AppError::new("validation", message)
        }
        kassiber_pydecimal::TransactionPriceError::Arithmetic(error) => decimal_error(error),
    })?;
    // Python keeps a non-finite fee Decimal until the row's fingerprint
    // converts it to msat, after the network guard.
    let deferred = fee_special.as_ref().map(integer_error);
    // Bitcoin keeps its msat conversion; other assets must be exact.
    let units = |field: &str, value: &Decimal, parsed: &Decimal| match assets::class(&code) {
        assets::Class::Bitcoin => msat(value),
        _ => assets::exact_units(&code, field, parsed),
    };
    fields.insert(
        "amount".into(),
        Sql::Integer(units("amount", &amount, &parsed_amount)?),
    );
    fields.insert("fee".into(), Sql::Integer(units("fee", &fee, &parsed_fee)?));
    own_statement?;
    if includes_fee == Some(true) && direction == "outbound" && fee > amount {
        return Err(AppError::new(
            "validation",
            "A send's fee exceeds its amount, which amount_includes_fee says contains the fee",
        )
        .with_hint("Check the row's amount and fee, or state amount_includes_fee false if the fee was paid on top."));
    }
    fields.insert(
        "amount_includes_fee".into(),
        Sql::Integer(i64::from(includes_fee.unwrap_or(false))),
    );
    fields.insert(
        "fiat_currency".into(),
        Sql::Text(
            optional(row, "fiat_currency")
                .unwrap_or_default()
                .to_uppercase(),
        ),
    );
    for (key, v) in [("fiat_rate", rate), ("fiat_value", value)] {
        let exact = v.as_ref().map(PriceNumber::exact).transpose()?;
        fields.insert(
            key.into(),
            v.as_ref()
                .map(PriceNumber::float)
                .transpose()?
                .unwrap_or(Sql::Null),
        );
        fields.insert(format!("{key}_exact"), sql(exact));
    }
    fields.insert(
        "fiat_price_source".into(),
        sql((priced && !kind.is_empty()).then(|| {
            match kind.as_str() {
                "fmv_provider" | "manual_rate_cache" => "rates_cache",
                "manual_override" => "manual",
                _ => "import",
            }
            .into()
        })),
    );
    fields.insert("pricing_source_kind".into(), sql(priced.then_some(kind)));
    fields.insert("pricing_quality".into(), Sql::Text(quality));
    fields.insert("pricing_timestamp".into(), sql(pricing_timestamp));
    fields.insert("pricing_fetched_at".into(), sql(fetched_at));
    for (key, alias) in [
        ("pricing_provider", "provider"),
        ("pricing_pair", "pair"),
        ("pricing_granularity", "granularity"),
        ("pricing_method", "method"),
        ("pricing_external_ref", "external_ref"),
    ] {
        fields.insert(
            key.into(),
            sql(optional(row, key).or_else(|| optional(row, alias))),
        );
    }
    for key in ["kind", "description", "counterparty"] {
        fields.insert(
            key.into(),
            row.get(key)
                .and_then(Json::as_str)
                .map_or(Sql::Null, |v| Sql::Text(v.into())),
        );
    }
    let boundary = privacy_boundary(row, &raw)?;
    fields.insert("privacy_boundary".into(), sql(boundary));
    let payment_hash = hash(&text(row, "payment_hash"));
    fields.insert(
        "payment_hash_source".into(),
        sql(payment_hash
            .as_ref()
            .and_then(|_| optional(row, "payment_hash_source"))),
    );
    fields.insert("payment_hash".into(), sql(payment_hash));
    let funding = hash(&text(row, "swap_refund_funding_txid"));
    let vout = funding
        .as_ref()
        .and_then(|_| kassiber_pytext::parse_int(&text(row, "swap_refund_funding_vout")).ok())
        .and_then(|n| n.to_string().parse::<i64>().ok())
        .filter(|n| *n >= 0);
    fields.insert("swap_refund_funding_txid".into(), sql(funding));
    fields.insert(
        "swap_refund_funding_vout".into(),
        vout.map_or(Sql::Null, Sql::Integer),
    );
    fields.insert("raw_json".into(), Sql::Text(raw_json));
    Ok(Record {
        fields,
        amount,
        fee,
        fingerprint_identity: optional(row, "_tax_platform_row_identity"),
        ignore_fee: !text(row, "_match_existing_ignore_fee").is_empty(),
        binding_errors: BTreeMap::new(),
        economics: row.get("_exchange_evidence_match_by_economics") == Some(&Json::Bool(true)),
        tolerance: row
            .get("_exchange_evidence_match_time_tolerance_seconds")
            .and_then(Json::as_i64)
            .unwrap_or(0),
        deferred,
        bull: Bull::from_row(row),
        bark_sync: label.starts_with("btcpay-bark:"),
        btcpay_sync: label.starts_with("btcpay:"),
        hold: None,
        repeats: vec![],
        reversed_by: None,
        fee_inclusive_repair: row.get(FEE_INCLUSIVE_REPAIR) == Some(&Json::Bool(true)),
        fee_stated: includes_fee.is_some(),
        redate_repair: row.get(REDATE_REPAIR) == Some(&Json::Bool(true)),
    })
}
/// `_validate_import_price_currency(profile, normalized)`.
fn foreign_price(r: &Record, currency: &str) -> bool {
    let fiat = string(&r.fields, "fiat_currency");
    !fiat.is_empty()
        && fiat != currency.to_uppercase()
        && ["fiat_rate_exact", "fiat_value_exact"]
            .iter()
            .any(|key| r.fields.get(*key).is_some_and(|v| *v != Sql::Null))
}

fn price_currency(r: &Record, currency: &str) -> Result<(), AppError> {
    if foreign_price(r, currency) {
        let fiat = string(&r.fields, "fiat_currency");
        return Err(AppError::new("validation",format!("Imported price currency {fiat} does not match profile fiat currency {}",currency.to_uppercase())).with_hint("Import the file into a profile with the same fiat currency, or remove the imported fiat price values and price the transactions separately."));
    }
    Ok(())
}
fn privacy_boundary(row: &Json, raw: &Json) -> Result<Option<String>, AppError> {
    for p in [row, raw] {
        for key in [
            "privacy_boundary",
            "privacy_boundary_kind",
            "privacyBoundary",
            "privacyBoundaryKind",
            "privacy_hop",
            "privacy_hop_kind",
            "privacyHop",
            "privacyHopKind",
        ] {
            if let Some(value) = p.get(key).filter(|v| !v.is_null()) {
                let value = kassiber_pytext::loads(&config::stored_json(value))
                    .map(|v| kassiber_envelope::py_str(&v))
                    .unwrap_or_default();
                let value = kassiber_pytext::strip(&value);
                if value.is_empty() {
                    continue;
                }
                let normalized = value.to_lowercase().replace('-', "_");
                if ![
                    "coinjoin",
                    "collaborative",
                    "payjoin",
                    "payment_in_coinjoin",
                    "sweep",
                ]
                .contains(&normalized.as_str())
                {
                    return Err(AppError::new("validation",format!("Unsupported privacy boundary '{value}'")).with_hint("Supported privacy boundaries: coinjoin, collaborative, payjoin, payment_in_coinjoin, sweep."));
                }
                return Ok(Some(normalized));
            }
        }
        if [
            "islikelycoinjoin",
            "is_likely_coinjoin",
            "isLikelyCoinJoin",
            "likely_coinjoin",
            "likelyCoinJoin",
        ]
        .iter()
        .any(|k| {
            p.get(k).is_some_and(|v| {
                v == &Json::Bool(true)
                    || v.as_i64() == Some(1)
                    || v.as_str().is_some_and(|v| {
                        ["1", "true", "yes", "on"]
                            .contains(&kassiber_pytext::strip(v).to_lowercase().as_str())
                    })
            })
        }) {
            return Ok(Some("coinjoin".into()));
        }
    }
    Ok(None)
}
fn fingerprint_id(r: &Record) -> String {
    let external = string(&r.fields, "external_id");
    if external.is_empty() {
        r.fingerprint_identity.clone().unwrap_or_default()
    } else {
        external
    }
}
fn fingerprint(wallet: &str, r: &Record) -> String {
    let value = json!({"wallet_id":wallet,"external_id":fingerprint_id(r),"occurred_at":string(&r.fields,"occurred_at"),"direction":string(&r.fields,"direction"),"asset":string(&r.fields,"asset"),"amount":r.amount.to_string(),"fee":r.fee.to_string()});
    Sha256::digest(config::stored_json(&value).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn change(id: &str, wallet: &str, r: &Record, fields: Vec<String>) -> Py {
    dict([
        ("transaction_id", s(id)),
        ("external_id", s(string(&r.fields, "external_id"))),
        ("wallet", s(wallet)),
        ("asset", s(string(&r.fields, "asset"))),
        ("direction", s(string(&r.fields, "direction"))),
        (
            "amount_msat",
            match r.fields["amount"] {
                Sql::Integer(n) => Py::from(n),
                _ => unreachable!(),
            },
        ),
        (
            "changed_fields",
            Py::List(fields.into_iter().map(s).collect()),
        ),
        (
            "pricing_external_ref",
            match &r.fields["pricing_external_ref"] {
                Sql::Text(v) => s(v.as_str()),
                _ => Py::Null,
            },
        ),
    ])
}

/// Decode column names only for hits. A new export performs several
/// lookups per row, most of which find nothing in a fresh wallet.
fn read_fields(
    row: &kassiber_store::rusqlite::Row<'_>,
) -> kassiber_store::rusqlite::Result<Fields> {
    let stmt = row.as_ref();
    (0..stmt.column_count())
        .map(|i| Ok((stmt.column_name(i)?.to_owned(), row.get(i)?)))
        .collect()
}

fn query_fields(
    conn: &Connection,
    sql: &str,
    params: impl kassiber_store::rusqlite::Params,
) -> Result<Vec<Fields>, AppError> {
    let mut statement = conn.prepare_cached(sql).map_err(database_error)?;
    let rows = statement
        .query_map(params, read_fields)
        .map_err(database_error)?;
    rows.collect::<Result<_, _>>().map_err(database_error)
}

fn find(conn: &Connection, wallet: &str, r: &Record, fp: &str) -> Result<Option<Fields>, AppError> {
    let routing = string(&r.fields, "kind") == "routing_income";
    let relax = string(&r.fields, "pricing_source_kind") == "exchange_execution" || r.ignore_fee;
    let mut statement=conn.prepare_cached("SELECT *, (SELECT authority_version FROM chain_observation_provenance WHERE transaction_id=transactions.id) AS observation_authority_version, (SELECT graph_hash FROM chain_observation_provenance WHERE transaction_id=transactions.id) AS observation_graph_hash, (SELECT quantity_hash FROM chain_observation_provenance WHERE transaction_id=transactions.id) AS observation_quantity_hash FROM transactions WHERE fingerprint=? OR (wallet_id=? AND external_id=? AND ?!='' AND direction=? AND asset=? AND ((? AND kind='routing_income') OR (amount=? AND (fee=? OR ?)) OR ?)) ORDER BY (fingerprint=?) DESC,CASE WHEN ? AND kind='routing_income' THEN 2 WHEN fee=? THEN 1 ELSE 0 END DESC,created_at DESC LIMIT 1").map_err(database_error)?;
    statement
        .query_row(
            params![
                fp,
                wallet,
                string(&r.fields, "external_id"),
                string(&r.fields, "external_id"),
                r.fields["direction"],
                r.fields["asset"],
                routing,
                r.fields["amount"],
                r.fields["fee"],
                relax,
                r.bull.is_some(),
                fp,
                routing,
                r.fields["fee"],
            ],
            read_fields,
        )
        .optional()
        .map_err(database_error)
}
/// `_same_lnd_settlement_identity`: a date refresh cannot repair or
/// reinterpret conflicting native identity.
fn same_lnd_settlement(existing: &Fields, r: &Record) -> bool {
    let incoming = &r.fields;
    let same =
        |key: &str, value: &str| string(existing, key) == value && string(incoming, key) == value;
    if !(same("kind", "lnd_pay")
        && existing.get("external_id") == incoming.get("external_id")
        && same("direction", "outbound")
        && same("asset", "BTC")
        && truthy(existing.get("payment_hash"))
        && existing.get("payment_hash") == incoming.get("payment_hash")
        && same("payment_hash_source", "lnd")
        && integer_or_zero(existing.get("amount")) == integer_or_zero(incoming.get("amount"))
        && integer_or_zero(existing.get("fee")) == integer_or_zero(incoming.get("fee")))
    {
        return false;
    }
    let payload = |fields: &Fields| -> Json {
        serde_json::from_str::<Json>(&string(fields, "raw_json"))
            .ok()
            .filter(Json::is_object)
            .unwrap_or_else(|| json!({}))
    };
    let (old, new) = (payload(existing), payload(incoming));
    let present =
        |v: &Json| !v.is_null() && v != &json!("") && v != &json!(false) && v != &json!(0);
    if !(old["chain"] == json!("lightning")
        && new["chain"] == json!("lightning")
        && present(&old["network"])
        && present(&new["network"])
        && old["chain_instance_id"] == new["chain_instance_id"])
    {
        return false;
    }
    let network = |v: &Json| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    match (
        crate::descriptors::normalize_network("bitcoin", &network(&old["network"])),
        crate::descriptors::normalize_network("bitcoin", &network(&new["network"])),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn integer_or_zero(value: Option<&Sql>) -> i64 {
    match value {
        Some(Sql::Integer(n)) => *n,
        Some(Sql::Real(n)) => *n as i64,
        Some(Sql::Text(t)) => t.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// Whether an authored-active custody component anchors the stored row
/// `id`: its review committed the row's evidence as it stood.
fn reviewed(conn: &Connection, id: &str) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM custody_component_legs l
             JOIN custody_components c ON c.id = l.component_id
             WHERE c.state = 'active' AND ?1 IN (l.transaction_id, l.anchor_transaction_id))",
        [id],
        |r| r.get(0),
    )
    .map_err(database_error)
}

/// Whether the `format` importer stored transaction `id`: an import run of
/// that format recorded it, or (for rows from before import runs were
/// recorded) its stored raw record is that importer's own
/// (`kassiber_store::fee_reading::record_of`).
fn stored_by_importer(conn: &Connection, id: &str, format: Option<&str>) -> Result<bool, AppError> {
    let Some(format) = format else {
        return Ok(false);
    };
    let (batched, raw): (bool, Option<String>) = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM import_batch_transactions t
                 JOIN import_batches b ON b.id = t.batch_id
                 WHERE t.transaction_id = ?1 AND b.source_format = ?2),
                 (SELECT raw_json FROM transactions WHERE id = ?1)",
            [id, format],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    Ok(batched || raw.is_some_and(|raw| kassiber_store::fee_reading::record_of(&raw, format)))
}

/// Stored transaction `id` as `find` reads it.
fn stored_row(conn: &Connection, id: &str) -> Result<Option<Fields>, AppError> {
    conn.prepare_cached("SELECT * FROM transactions WHERE id=?")
        .map_err(database_error)?
        .query_row([id], read_fields)
        .optional()
        .map_err(database_error)
}

/// Whether a stored send `existing` takes the fee inclusion of the incoming
/// `r` (`FEE_INCLUSIVE_REPAIR`): same direction, amount and fee, stored by
/// this importer from a record that did not state the fee on top, and not
/// anchored by an authored custody review.
fn repairs_fee_inclusion(
    existing: &Fields,
    r: &Record,
    stored_by_importer: &dyn Fn() -> Result<bool, AppError>,
    reviewed: &dyn Fn() -> Result<bool, AppError>,
) -> Result<bool, AppError> {
    let incoming = &r.fields;
    Ok(r.fee_inclusive_repair
        && string(existing, "direction") == "outbound"
        && integer_or_zero(existing.get("amount_includes_fee")) == 0
        && integer_or_zero(incoming.get("amount_includes_fee")) == 1
        && ["amount", "fee"]
            .iter()
            .all(|key| integer_or_zero(existing.get(*key)) == integer_or_zero(incoming.get(*key)))
        && !fee_convention::stated_on_top(&string(existing, "raw_json"))
        && stored_by_importer()?
        && !reviewed()?)
}

/// `reviewed` reads whether a custody review anchors the stored row; it is
/// asked only when the incoming row would add a learned txid or settle a
/// Coinbase movement stored unsettled.
fn merge(
    existing: &Fields,
    r: &Record,
    fp: &str,
    settlement: bool,
    reviewed: &dyn Fn() -> Result<bool, AppError>,
    stored_by_importer: &dyn Fn() -> Result<bool, AppError>,
) -> Result<Fields, AppError> {
    let mut updates = Fields::new();
    let incoming = &r.fields;
    let stored: Json = Json::Object(
        existing
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    match v {
                        Sql::Integer(n) => json!(n),
                        Sql::Text(v) => json!(v),
                        Sql::Real(n) => json!(n),
                        _ => Json::Null,
                    },
                )
            })
            .collect(),
    );
    let committed = kassiber_custody::evidence::current_observation(&stored)
        .map_err(|e| AppError::new("internal_error", e))?;
    let raw: Json = serde_json::from_str(&string(existing, "raw_json")).unwrap_or(Json::Null);
    let raw_incoming: Json =
        serde_json::from_str(&string(incoming, "raw_json")).unwrap_or(Json::Null);
    let same_source = raw.get("source").is_some_and(|source| {
        kassiber_pytext::loads(&config::stored_json(source))
            .is_ok_and(|v| kassiber_envelope::truthy(&v))
            && Some(source) == raw_incoming.get("source")
    });
    let wasabi_history = same_source && raw["source"] == "wasabi_gethistory";
    // A prior mempool export cannot revise a mined row's evidence or
    // restore an older CoinJoin classification.
    if wasabi_history
        && truthy(existing.get("confirmed_at"))
        && !truthy(incoming.get("confirmed_at"))
    {
        return Ok(updates);
    }
    if string(incoming, "kind") == "routing_income"
        && (existing.get("amount") != incoming.get("amount")
            || existing.get("fee") != incoming.get("fee"))
    {
        for key in ["amount", "fee"] {
            updates.insert(key.into(), incoming[key].clone());
        }
        if string(existing, "fingerprint") != fp {
            updates.insert("fingerprint".into(), Sql::Text(fp.into()));
        }
        let rate = existing
            .get("fiat_rate_exact")
            .filter(|v| truthy(Some(v)))
            .or_else(|| existing.get("fiat_rate"));
        let rate = match rate {
            Some(Sql::Text(s)) => Some(s.clone()),
            Some(Sql::Real(n)) => Some(kassiber_pyjson::float_repr(*n)),
            Some(Sql::Integer(n)) => Some(n.to_string()),
            _ => None,
        };
        if let Some(rate) = rate {
            let value = PriceNumber::import_price(&rate, "fiat_rate")?
                .multiply(&r.amount)?
                .finite("fiat_value")?;
            updates.insert("fiat_value_exact".into(), Sql::Text(value.exact()?));
            updates.insert("fiat_value".into(), value.float()?);
        } else if ["fiat_value", "fiat_value_exact"]
            .iter()
            .any(|key| existing.get(*key).is_some_and(|v| *v != Sql::Null))
        {
            updates.insert("fiat_value_exact".into(), Sql::Null);
            updates.insert("fiat_value".into(), Sql::Null);
        }
    }
    let import_authored = |key| {
        !truthy(existing.get(key))
            || kassiber_pytext::loads(&string(existing, "raw_json"))
                .ok()
                .and_then(|raw| kassiber_envelope::get(&raw, key).cloned())
                .filter(|v| v != &Py::Null)
                .is_some_and(|v| kassiber_envelope::py_str(&v) == string(existing, key))
    };
    if string(incoming, "external_id_kind") == "txid"
        && string(existing, "external_id_kind") != "txid"
    {
        updates.insert("external_id_kind".into(), Sql::Text("txid".into()));
        if existing.get("external_id") != incoming.get("external_id") {
            updates.insert("external_id".into(), incoming["external_id"].clone());
        }
    }
    if string(existing, "occurred_at") == kassiber_envelope::occurred_at::UNKNOWN
        && string(incoming, "occurred_at") != kassiber_envelope::occurred_at::UNKNOWN
    {
        updates.insert("occurred_at".into(), incoming["occurred_at"].clone());
    }
    if let Some(bull) = &r.bull {
        bull_quantities(existing, r, bull, committed, &raw, &mut updates);
    }
    // A send an earlier run of this format stored with the fee on top of the
    // wallet debit (`FEE_INCLUSIVE_REPAIR`) becomes fee-inclusive. Amount and
    // fee stay as stored; only rows that format wrote are touched, and a row
    // an authored custody review anchors keeps the evidence it committed
    // (reported in `corrections_ignored`).
    if repairs_fee_inclusion(existing, r, stored_by_importer, reviewed)? {
        updates.insert("amount_includes_fee".into(), Sql::Integer(1));
    }
    // A fee reading the stored row keeps (its correction is ignored) keeps
    // the valuation and the raw statement that go with it: the incoming
    // price was derived from the other reading's principal, and a stored
    // statement taken from the file would flip the reading on the next run.
    let convention_kept = integer_or_zero(
        updates
            .get("amount_includes_fee")
            .or(existing.get("amount_includes_fee")),
    ) != integer_or_zero(incoming.get("amount_includes_fee"));
    // A row an earlier run of this format stored at another moment of the
    // same order (`REDATE_REPAIR`) takes the row's date and kind, under the
    // same guards; the fingerprint follows the date below.
    if r.redate_repair {
        let moved = ["occurred_at", "kind"]
            .into_iter()
            .filter(|key| truthy(incoming.get(*key)) && existing.get(*key) != incoming.get(*key))
            .collect::<Vec<_>>();
        if !moved.is_empty() && stored_by_importer()? && !reviewed()? {
            for key in moved {
                updates.insert(key.into(), incoming[key].clone());
            }
        }
    }
    // A Bull row matched by txid keeps the stored quantities unless it just
    // corrected them, so the stored fingerprint must keep hashing them.
    let same_quantities = r.bull.is_none()
        || ["amount", "fee"].iter().all(|key| {
            integer_or_zero(updates.get(*key).or(existing.get(*key)))
                == integer_or_zero(incoming.get(*key))
        });
    if string(existing, "fingerprint") != fp
        && same_quantities
        && updates
            .get("occurred_at")
            .unwrap_or(&existing["occurred_at"])
            == &incoming["occurred_at"]
    {
        updates.insert("fingerprint".into(), Sql::Text(fp.into()));
    }
    // An observation's own confirmation state wins over a Bull export's.
    let confirmed = !(r.bull.is_some() && committed)
        && !truthy(existing.get("confirmed_at"))
        && truthy(incoming.get("confirmed_at"));
    // `authoritative_confirmation_changed` for a live LND settlement.
    let settled = settlement
        && incoming
            .get("confirmed_at")
            .is_some_and(|v| *v != Sql::Null)
        && (existing.get("confirmed_at") != incoming.get("confirmed_at")
            || existing.get("occurred_at") != incoming.get("occurred_at"));
    if confirmed || settled {
        updates.insert("confirmed_at".into(), incoming["confirmed_at"].clone());
        if settlement {
            if existing.get("occurred_at") != incoming.get("occurred_at") {
                updates.insert("occurred_at".into(), incoming["occurred_at"].clone());
            }
            if string(existing, "fingerprint") != fp {
                updates.insert("fingerprint".into(), Sql::Text(fp.into()));
            }
        }
    }
    let price = incoming
        .get("pricing_source_kind")
        .is_some_and(|v| *v != Sql::Null);
    let had_price = [
        "fiat_rate",
        "fiat_value",
        "fiat_rate_exact",
        "fiat_value_exact",
    ]
    .iter()
    .any(|k| existing.get(*k).is_some_and(|v| v != &Sql::Null));
    if price
        && !convention_kept
        && (!had_price
            || priority(&string(incoming, "pricing_source_kind"), "")
                >= priority(
                    &string(existing, "pricing_source_kind"),
                    &string(existing, "fiat_price_source"),
                ))
    {
        for key in PRICE {
            updates.insert((*key).into(), incoming[*key].clone());
        }
    } else if (confirmed || settled)
        && if settlement && truthy(existing.get("pricing_source_kind")) {
            // Typed provenance wins over a missing or inconsistent legacy label.
            ["fmv_provider", "manual_rate_cache"]
                .contains(&string(existing, "pricing_source_kind").as_str())
        } else {
            string(existing, "fiat_price_source") == "rates_cache"
        }
    {
        for key in PRICE {
            updates.insert((*key).into(), Sql::Null);
        }
    }
    let exchange_overrides = string(incoming, "pricing_source_kind") == "exchange_execution"
        && priority(&string(incoming, "pricing_source_kind"), "")
            >= priority(
                &string(existing, "pricing_source_kind"),
                &string(existing, "fiat_price_source"),
            );
    for key in ["kind", "description", "counterparty"] {
        let refresh_kind = key == "kind"
            && wasabi_history
            && ["coinjoin", "deposit", "withdrawal"].contains(&string(existing, key).as_str());
        if (!truthy(existing.get(key))
            || exchange_overrides && import_authored(key)
            || refresh_kind)
            && truthy(incoming.get(key))
            && (key != "kind" || incoming.get(key) != existing.get(key))
        {
            updates.insert(key.into(), incoming[key].clone());
        }
    }
    let nested = raw
        .get("raw_json")
        .map(|v| {
            v.as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| v.clone())
        })
        .unwrap_or(Json::Null);
    let boundary_import_authored = truthy(existing.get("privacy_boundary"))
        && privacy_boundary(&raw, &nested).ok().flatten().as_ref()
            == Some(&string(existing, "privacy_boundary"));
    if truthy(incoming.get("privacy_boundary"))
        && incoming.get("privacy_boundary") != existing.get("privacy_boundary")
        && (!truthy(existing.get("privacy_boundary")) || boundary_import_authored)
    {
        updates.insert(
            "privacy_boundary".into(),
            incoming["privacy_boundary"].clone(),
        );
    } else if truthy(existing.get("privacy_boundary"))
        && !truthy(incoming.get("privacy_boundary"))
        && boundary_import_authored
        && same_source
    {
        updates.insert("privacy_boundary".into(), Sql::Null);
    }
    if !truthy(existing.get("payment_hash")) && truthy(incoming.get("payment_hash")) {
        for key in ["payment_hash", "payment_hash_source"] {
            updates.insert(key.into(), incoming[key].clone());
        }
    } else if truthy(existing.get("payment_hash"))
        && existing.get("payment_hash") == incoming.get("payment_hash")
        && string(existing, "payment_hash_source") == "chain_script"
        && string(incoming, "payment_hash_source") == "chain_script_unique_outpoint"
    {
        updates.insert(
            "payment_hash_source".into(),
            incoming["payment_hash_source"].clone(),
        );
    }
    if !truthy(existing.get("swap_refund_funding_txid"))
        && truthy(incoming.get("swap_refund_funding_txid"))
    {
        for key in ["swap_refund_funding_txid", "swap_refund_funding_vout"] {
            updates.insert(key.into(), incoming[key].clone());
        }
    } else if truthy(incoming.get("swap_refund_funding_txid"))
        && existing.get("swap_refund_funding_txid") == incoming.get("swap_refund_funding_txid")
        && existing.get("swap_refund_funding_vout") == Some(&Sql::Null)
        && incoming.get("swap_refund_funding_vout") != Some(&Sql::Null)
    {
        updates.insert(
            "swap_refund_funding_vout".into(),
            incoming["swap_refund_funding_vout"].clone(),
        );
    }
    // A file cannot replace an observer's committed graph or chain legs.
    let legs = |raw: &Json| {
        let graph = raw.get("tx").filter(|v| v.is_object()).unwrap_or(raw);
        ["vin", "vout"]
            .iter()
            .any(|k| graph.get(k).is_some_and(Json::is_array))
    };
    let graph_upgrade = graph_upgrade(&raw, &raw_incoming);
    let bark_payload = |v: &Json| {
        v.get("source")
            .and_then(Json::as_str)
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("btcpay_bark_wallet"))
    };
    // The Bark sync's stamps: an on-chain send's provenance or a Lightning
    // row's `BARK_SYNC`; a row stored before takes it on a re-sync.
    let has_bark_provenance = |v: &Json| {
        v.get("_kassiber_provenance")
            .and_then(|p| p.get("import_source"))
            .and_then(Json::as_str)
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("btcpay-bark"))
            || v.get(BARK_SYNC) == Some(&Json::Bool(true))
    };
    let bark_provenance_upgrade =
        r.bark_sync && !has_bark_provenance(&raw) && has_bark_provenance(&raw_incoming);
    // A BTCPay wallet-history row stored before the sync stamped its rows
    // takes the stamp when the sync reads it again.
    let has_btcpay_provenance = |v: &Json| {
        v.get("_kassiber_provenance")
            .and_then(|p| p.get("import_source"))
            .and_then(Json::as_str)
            == Some(generic_json::BTCPAY_SYNC)
    };
    let btcpay_provenance_upgrade =
        r.btcpay_sync && !has_btcpay_provenance(&raw) && has_btcpay_provenance(&raw_incoming);
    // A provider row that has since learned its on-chain txid, rail,
    // destination or reversal (Kraken's funding status and ledger,
    // Bitstamp's crypto transactions) takes it on a re-sync, also when the
    // book first stored it from the exchange's file export (another raw
    // object under the same identity); one read after the provider stopped
    // listing it keeps what it has. A re-import of an export a newer build
    // marks (a Binance statement row's remark) takes the row markers it adds
    // and nothing else (`markers_learned`). A row a custody review already
    // anchors keeps its stored evidence: the txid would re-key its canonical
    // event and turn the user's review back into a draft.
    let added = learned_keys(&raw, &raw_incoming);
    let markers = markers_learned(&raw, &raw_incoming);
    // A Coinbase movement an earlier build stored before Coinbase completed
    // it takes the completed row's evidence (its status) on a re-sync, and
    // comes back into the book if the owner excluded it while it was
    // unsettled; a row a custody review anchors keeps its stored evidence.
    let settling = exchange_api::coinbase_settled_since(&raw, &raw_incoming);
    let reviewed = if added.is_empty() && !markers && !settling {
        false
    } else {
        reviewed()?
    };
    let settled = settling && !reviewed;
    if settled && truthy(existing.get("excluded")) {
        updates.insert("excluded".into(), Sql::Integer(0));
    }
    // `_may_replace_observation_payload`: a native settlement keeps full power
    // over its own evidence. A file import must never forge or overwrite a
    // Bark-synced raw payload.
    let may_write = (settlement
        || !committed && (graph_upgrade || !legs(&raw) || legs(&raw_incoming)))
        && (r.bark_sync || !(bark_payload(&raw) || bark_payload(&raw_incoming)))
        && !(settling && !settled);
    let stored_text = string(existing, "raw_json");
    let repair_height = wasabi_history
        && truthy(incoming.get("confirmed_at"))
        && !raw["height"]
            .as_i64()
            .is_some_and(|h| (1..2147483646).contains(&h))
        && raw_incoming["height"]
            .as_i64()
            .is_some_and(|h| (1..2147483646).contains(&h));
    let written = if !may_write {
        None
    } else if (!updates.is_empty()
        || graph_upgrade
        || repair_height
        || bark_provenance_upgrade
        || btcpay_provenance_upgrade
        || settled)
        && incoming["raw_json"] != existing["raw_json"]
    {
        // The incoming payload, keeping what the stored row learned and,
        // for a reviewed row, without what it would learn.
        let kept = learned_keys(&raw_incoming, &raw);
        let dropped = if reviewed { added.clone() } else { vec![] };
        let text = with_learned(&string(incoming, "raw_json"), &raw, &kept, &dropped)?;
        (text != stored_text).then_some(text)
    } else if markers && !reviewed {
        // The stored payload plus the markers, exactly as the export reads.
        Some(string(incoming, "raw_json")).filter(|t| *t != stored_text)
    } else if !added.is_empty() && !reviewed {
        Some(with_learned(&stored_text, &raw_incoming, &added, &[])?).filter(|t| *t != stored_text)
    } else {
        None
    };
    // The day-precision marker describes the stored time. A re-import that
    // keeps the stored occurred_at (its correction is ignored) keeps the
    // stored row's marker state, not the file's: a precise stored time must
    // not be read as a whole day, nor a stored midnight as an exact instant.
    let time_kept = updates
        .get("occurred_at")
        .unwrap_or(&existing["occurred_at"])
        != &incoming["occurred_at"];
    let written = match written {
        Some(text) if time_kept => {
            let marked = |raw: &Json| raw.get(TIME_PRECISION).is_some();
            let (add, remove): (&[&str], &[&str]) = match (marked(&raw), marked(&raw_incoming)) {
                (true, false) => (&[TIME_PRECISION], &[]),
                (false, true) => (&[], &[TIME_PRECISION]),
                _ => (&[], &[]),
            };
            Some(with_learned(&text, &raw, add, remove)?).filter(|t| *t != stored_text)
        }
        other => other,
    };
    let written = match written {
        Some(text) if convention_kept => {
            Some(fee_convention::keep_statement(&text, &stored_text)?).filter(|t| *t != stored_text)
        }
        other => other,
    };
    if let Some(text) = written {
        // A movement the provider has since booked back (Kraken's reversed
        // funding) leaves accounting, as its first import would have.
        let learned_reversal = r.reversed_by.is_some() && !reviewed && added.contains(&REVERSED_BY);
        if learned_reversal && integer_or_zero(existing.get("excluded")) == 0 {
            updates.insert("excluded".into(), Sql::Integer(1));
        }
        updates.insert("raw_json".into(), Sql::Text(text));
    }
    Ok(updates)
}
use generic_json::REVERSED_BY;
/// The top-level raw fields a provider row learns from a later read: the
/// chain txid, the rail (`normalized_network`), the destination address
/// (`_kassiber_address`) and a reversal ([`REVERSED_BY`]).
const LEARNED: [&str; 4] = [
    "txid",
    "normalized_network",
    "_kassiber_address",
    REVERSED_BY,
];

/// The top-level [`LEARNED`] strings `incoming` has and `existing` lacks. A
/// `txid` counts only as a chain txid (64 hex digits): another source's own
/// id under that key (a generic import's `txid` column, a provider
/// reference) is never carried into a provider row's raw object.
fn learned_keys(existing: &Json, incoming: &Json) -> Vec<&'static str> {
    let (Some(old), Some(new)) = (existing.as_object(), incoming.as_object()) else {
        return vec![];
    };
    LEARNED
        .into_iter()
        .filter(|key| {
            !old.contains_key(*key)
                && new.get(*key).and_then(Json::as_str).is_some_and(|value| {
                    *key != "txid"
                        || value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
                })
        })
        .collect()
}

/// The raw object `text` with the `add` keys' strings from `source` and
/// without the `remove` keys, written as an import writes `raw_json`.
fn with_learned(
    text: &str,
    source: &Json,
    add: &[&str],
    remove: &[&str],
) -> Result<String, AppError> {
    if add.is_empty() && remove.is_empty() {
        return Ok(text.to_owned());
    }
    let mut raw =
        kassiber_pytext::loads(text).map_err(|e| AppError::new("internal_error", e.to_string()))?;
    let Py::Dict(items) = &mut raw else {
        return Ok(text.to_owned());
    };
    items.retain(|(key, _)| !matches!(key, kassiber_pyjson::Key::Str(k) if remove.iter().any(|r| k.as_str() == Some(*r))));
    for key in add {
        if let Some(value) = source.get(*key).and_then(Json::as_str) {
            items.push((
                kassiber_pyjson::Key::Str((*key).into()),
                Py::Str(value.into()),
            ));
        }
    }
    generic_json::dump(&raw)
}

/// Marks a native Kraken record as booked back by the ledger row
/// `by`: the flag its import honours, and the raw marker `normalize`
/// stripped from every input.
fn mark_reversed(record: &mut Record, by: &str) -> Result<(), AppError> {
    let source = json!({ REVERSED_BY: by });
    let raw = with_learned(
        &string(&record.fields, "raw_json"),
        &source,
        &[REVERSED_BY],
        &[],
    )?;
    record.fields.insert("raw_json".into(), Sql::Text(raw));
    record.reversed_by = Some(by.to_owned());
    Ok(())
}
/// Row markers an importer sets from what the source states (a fee the
/// withdrawal includes, an off-chain rail, a date without a clock);
/// docs/reference/imports.md. A row stored before its wallet took markers
/// (a generic wallet bound to a platform after the import) takes them on a
/// re-import of the same file.
const LEARNED_MARKERS: [&str; 3] = [
    "_kassiber_fee_included",
    "normalized_network",
    TIME_PRECISION,
];
/// Whether `incoming` is the `existing` raw object plus row markers it did
/// not have, and nothing else changed: a re-import of an export a newer
/// build marks (a Binance statement row's remark) takes them. [`LEARNED`]
/// fields that arrive with them (the destination address a newly bound
/// wallet's River row takes alongside its day marker) are taken too, so
/// the markers are not left behind.
fn markers_learned(existing: &Json, incoming: &Json) -> bool {
    let (Some(old), Some(new)) = (existing.as_object(), incoming.as_object()) else {
        return false;
    };
    let mut stripped = new.clone();
    let mut learned = false;
    for key in LEARNED_MARKERS {
        if !old.contains_key(key) && stripped.remove(key).is_some() {
            learned = true;
        }
    }
    for key in learned_keys(existing, incoming) {
        stripped.remove(key);
    }
    learned && stripped == *old
}
/// Re-importing a Bull row whose transaction the book holds only from an
/// earlier Bull export (never an observation, whose quantities win) keeps the
/// more accurate figures: a payjoin's smaller amount, which is the wallet's
/// net (v6.11-v6.12) rather than the negotiated amount (v6.13+) that is never
/// below it, and a chain swap's outgoing fee from a provable v6.13+ export,
/// which reports the on-chain fee rather than the provider's lockup fee.
fn bull_quantities(
    existing: &Fields,
    r: &Record,
    bull: &Bull,
    committed: bool,
    raw: &Json,
    updates: &mut Fields,
) {
    if committed || raw.get("source") != Some(&json!("bullbitcoin_wallet_csv")) {
        return;
    }
    let stored = |key: &str| integer_or_zero(existing.get(key));
    let incoming = |key: &str| integer_or_zero(r.fields.get(key));
    if bull.kind.starts_with("payjoin_") && incoming("amount") < stored("amount") {
        updates.insert("amount".into(), r.fields["amount"].clone());
    }
    if bull.kind == "chain_swap"
        && bull.generation_c
        && string(&r.fields, "direction") == "outbound"
        && incoming("fee") != stored("fee")
    {
        updates.insert("fee".into(), r.fields["fee"].clone());
    }
}
fn graph_upgrade(old: &Json, new: &Json) -> bool {
    let version = |v: &Json| {
        v.get("ownership_graph_version")
            .and_then(Json::as_u64)
            .unwrap_or(0)
    };
    if version(new) > version(old) {
        return true;
    }
    if version(old) == 0 || version(new) != version(old) {
        return false;
    }
    fn evidence(raw: &Json) -> BTreeMap<String, Json> {
        let mut out = BTreeMap::new();
        for side in ["vin", "vout"] {
            for (position, item) in raw
                .get(side)
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let key = if side == "vin" {
                    json!([
                        text(item, "txid"),
                        item.get("vout").cloned().unwrap_or(json!(position))
                    ])
                } else {
                    item.get("n").cloned().unwrap_or(json!(position))
                };
                let item = if side == "vin" {
                    item.get("prevout").unwrap_or(&Json::Null)
                } else {
                    item
                };
                for field in ["scriptpubkey", "value_sats", "asset_id", "asset", "role"] {
                    if let Some(v) = item.get(field).filter(|v| !v.is_null() && *v != &json!("")) {
                        out.insert(format!("{side}:{key}:{field}"), v.clone());
                    }
                }
            }
        }
        out
    }
    let old = evidence(old);
    let new = evidence(new);
    old.iter().all(|(k, v)| {
        new.get(k)
            .is_some_and(|n| n == v || k.ends_with(":role") && v == "external" && n == "owned")
    }) && old != new
}
fn update(conn: &Connection, table: &str, id: &str, fields: &Fields) -> Result<(), AppError> {
    let assignments = fields
        .keys()
        .map(|k| format!("{k}=?"))
        .collect::<Vec<_>>()
        .join(",");
    let mut values = fields.values().cloned().collect::<Vec<_>>();
    values.push(Sql::Text(id.into()));
    conn.prepare_cached(&format!("UPDATE {table} SET {assignments} WHERE id=?"))
        .map_err(database_error)?
        .execute(params_from_iter(values))
        .map_err(database_error)?;
    Ok(())
}
fn insert(conn: &Connection, table: &str, fields: &Fields) -> Result<(), AppError> {
    let columns = fields.keys().cloned().collect::<Vec<_>>().join(",");
    let placeholders = vec!["?"; fields.len()].join(",");
    conn.prepare_cached(&format!(
        "INSERT INTO {table}({columns}) VALUES({placeholders})"
    ))
    .map_err(database_error)?
    .execute(params_from_iter(fields.values()))
    .map_err(database_error)?;
    Ok(())
}
pub fn execute(
    conn: &Connection,
    request: Request,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    execute_with_ledger_map(conn, request, None, identity)
}
pub fn execute_with_ledger_map(
    conn: &Connection,
    request: Request,
    column_map: Option<&ledger::ColumnMap>,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    execute_ledger_table(
        conn,
        request,
        column_map,
        &ledger::Table::default(),
        identity,
    )
}
/// [`execute_with_ledger_map`] reading the table the caller selected
/// (`ledger::Table`): another sheet, a row of column labels below a title,
/// a last row, and whether rows that are not entries are skipped. The run
/// records the selection beside its column map.
pub fn execute_ledger_table(
    conn: &Connection,
    request: Request,
    column_map: Option<&ledger::ColumnMap>,
    table: &ledger::Table,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    run(conn, request, column_map, table, Input::File, identity)
}

/// File imports followed immediately by a journal refresh must record any
/// automatic join under the same writer as the import. Standalone CLI file
/// commands leave joins to an explicit journal run.
pub fn execute_desktop_file(
    conn: &Connection,
    request: Request,
    column_map: Option<&ledger::ColumnMap>,
    inline: Option<Py>,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    let profile = request.profile_id.clone();
    let target = request.wallet.clone();
    let mut result = match inline {
        Some(bundle) => execute_wasabi_payload(conn, request, bundle, identity)?,
        None => execute_with_ledger_map(conn, request, column_map, identity)?,
    };
    // Exchange imports may choose or create a platform wallet themselves.
    if target.is_empty() || kassiber_envelope::get(&result, "merged_into").is_some() {
        return Ok(result);
    }
    let from = resolve(conn, &profile, &target)?;
    let joined = lifecycle::join_imported_wallets(conn, &profile, &[from.id.as_str()].into())?;
    if let Some(id) = joined.get(&from.id) {
        let merge = exchange_api::Merge {
            wallet: resolve(conn, &profile, id)?,
            from: from.label,
            left_behind: 0,
            key_moved: None,
        };
        kassiber_envelope::set(&mut result, "wallet", s(merge.wallet.label.as_str()));
        kassiber_envelope::set(&mut result, "merged_into", merge.envelope());
    }
    Ok(result)
}

/// `import_wasabi_bundle_payload_into_wallet`: the desktop's inline Wasabi
/// bundle. Only the reply's source differs from a bundle file.
pub fn execute_wasabi_payload(
    conn: &Connection,
    request: Request,
    payload: Py,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    let mut result = run(
        conn,
        request,
        None,
        &ledger::Table::default(),
        Input::Wasabi(payload),
        identity,
    )?;
    kassiber_envelope::set(&mut result, "source", s("inline:wasabi_bundle"));
    if let Py::Dict(items) = &mut result {
        items.retain(|(key, _)| *key != kassiber_pyjson::Key::from("file"));
    }
    Ok(result)
}

/// The `source_format` the file itself shows, where a provider's one "import a
/// file" takes several exports: an Auto-Invest or dividend export chosen as
/// Binance's Transaction History.
pub fn recognised<'a>(source_format: &'a str, file: &str) -> &'a str {
    if source_format == Format::BinanceHistory.name() && binance::is_export(file) {
        Format::Binance.name()
    } else {
        source_format
    }
}

/// The preview of an export that only adds to entries the book has: it creates
/// no wallet, so there is no asset scope to choose.
pub fn preview_without_wallet(format: Format) -> Py {
    assets::Preview::default().envelope(("source_format", format.name()))
}

/// `ui.wallets.import_preview`: which other crypto assets a provider file
/// holds, read under both asset scopes before a wallet exists, so the user
/// chooses the new wallet's scope before its one import. Nothing is stored.
/// A format that keeps no other crypto asset, or reads only BTC (an exchange
/// export the registry marks so, Bull Bitcoin), offers no choice. When neither scope can read the file the
/// `bitcoin` scope's error is returned, as the import would.
pub fn preview_assets(file: &str, format: Format, label: &str) -> Result<Py, AppError> {
    let source = ("source_format", format.name());
    let reads_bitcoin_only =
        format == Format::Bull || exchange_api::file_reads_bitcoin_only(format);
    if !format.scoped() {
        return Ok(assets::Preview::default().envelope(source));
    }
    let load = |scope| {
        format.load_for(
            file,
            tax_platform::Target {
                scope,
                wallet: label,
            },
        )
    };
    let crypto = (!reads_bitcoin_only).then(|| load(assets::Scope::Crypto));
    // A file the `crypto` scope cannot read says why, so the other assets
    // are not dropped from the question silently.
    let crypto_refused = match &crypto {
        Some(Err(error)) => Some(error.message.clone()),
        _ => None,
    };
    let mut preview = match load(assets::Scope::Bitcoin) {
        Ok((_, tally)) => tally
            .as_ref()
            .map(assets::Preview::from_tally)
            .unwrap_or_default(),
        Err(error) => match &crypto {
            Some(Ok((rows, tally))) => {
                let mut preview = tally
                    .as_ref()
                    .map(assets::Preview::from_tally)
                    .unwrap_or_default();
                preview.count_rows(rows.iter().map(|row| {
                    row.data
                        .get("asset")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                }));
                preview.bitcoin_refused = Some(error.message);
                preview
            }
            _ => return Err(error),
        },
    };
    preview.crypto = matches!(crypto, Some(Ok(_)));
    preview.crypto_refused = crypto_refused;
    Ok(preview.envelope(source))
}

pub use coinosv3::Plan as CoinosV3Plan;

/// A coinos v3 history export read locally, as an import would read it into
/// `profile` (rows, holds, rows left out, on-chain txids); nothing is written.
pub fn coinosv3_plan(
    conn: &Connection,
    profile: &str,
    file: &str,
) -> Result<CoinosV3Plan, AppError> {
    coinosv3::plan(conn, profile, file)
}

/// The refusal for a source that changed after its asset preview.
pub const PREVIEW_STALE: &str = "import_preview_stale";

pub(crate) fn preview_stale(what: &str) -> AppError {
    AppError::new(
        PREVIEW_STALE,
        format!(
            "The {what} changed after Kassiber checked its assets; check it again before importing"
        ),
    )
    .with_hint(
        "Nothing was imported. Run the asset check again and answer for what the source holds now.",
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The token a provider file's asset preview hands out: bound to the
/// book's profile, the format and the file's bytes, so a create or import
/// that carries it refuses a file that changed since (`check_file_preview`).
pub fn file_preview_token(profile: &str, format: Format, file: &str) -> Result<String, AppError> {
    let bytes = kassiber_paths::upload::read(file).map_err(|_| {
        AppError::new("not_found", format!("Source file not found: {file}"))
            .with_hint("Choose an existing local export file.")
    })?;
    let bound = json!([
        "kassiber.import_preview.file.v1",
        profile,
        format.name(),
        sha256_hex(&bytes)
    ]);
    Ok(sha256_hex(bound.to_string().as_bytes()))
}

/// Refuses a file that is no longer the one `token` previewed.
pub fn check_file_preview(
    profile: &str,
    format: Format,
    file: &str,
    token: &str,
) -> Result<(), AppError> {
    if file_preview_token(profile, format, file)? == token {
        Ok(())
    } else {
        Err(preview_stale("file"))
    }
}

/// What the desktop's `ui.wallets.import_file` and `ui.wallets.import_samourai`
/// ask the book to import before the local journal step.
pub enum DesktopImport {
    File {
        request: Request,
        column_map: Option<ledger::ColumnMap>,
    },
    WasabiPayload {
        request: Request,
        payload: Py,
    },
    /// The history the book read from Wasabi and still holds, by its id.
    WasabiRead {
        request: Request,
        read: String,
    },
    Samourai(samourai::Request),
}

/// Keeps cached statements prepared while an import runs. Without it SQLite
/// plans a statement again whenever its parameters were cleared, which the
/// statement cache does after every use: once per imported row and query. The
/// flag only stops the planner from reading bound values, so it chooses by
/// the schema alone. A statement keeps the way it was first prepared, so the
/// cache starts empty on both sides. Restored when dropped.
struct PreparedOnce<'c> {
    conn: &'c Connection,
    before: bool,
}

impl<'c> PreparedOnce<'c> {
    const FLAG: DbConfig = DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG;

    fn on(conn: &'c Connection) -> Result<Self, AppError> {
        let before = conn.db_config(Self::FLAG).map_err(database_error)?;
        if !before {
            conn.flush_prepared_statement_cache();
            conn.set_db_config(Self::FLAG, true)
                .map_err(database_error)?;
        }
        Ok(Self { conn, before })
    }
}

impl Drop for PreparedOnce<'_> {
    fn drop(&mut self) {
        if !self.before {
            let _ = self.conn.set_db_config(Self::FLAG, false);
            self.conn.flush_prepared_statement_cache();
        }
    }
}

enum Input<'a> {
    File,
    Reviewed(&'a inbox::SelectedFile),
    Wasabi(Py),
    Attachment,
}

fn run(
    conn: &Connection,
    request: Request,
    column_map: Option<&ledger::ColumnMap>,
    table: &ledger::Table,
    input: Input<'_>,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    // An attachment's reviewed plan is authoritative even when the fee
    // question was inapplicable. Only ordinary imports inherit defaults.
    let use_saved = !matches!(input, Input::Attachment);
    let (inline, reviewed) = match input {
        Input::Wasabi(payload) => (Some(payload), None),
        Input::Reviewed(file) => (None, Some(file)),
        Input::File | Input::Attachment => (None, None),
    };
    let _prepared = PreparedOnce::on(conn)?;
    let mut ids = Ids { identity, at: 0 };
    let mode = if request.format.active() {
        let mode = exchange::mode(
            request
                .mode
                .as_deref()
                .filter(|v| !v.is_empty())
                .or(Some("full")),
        )?;
        if mode != "full" {
            return Err(AppError::new(
                "validation",
                format!(
                    "{} is an active custodial ledger import",
                    request.format.name()
                ),
            )
            .with_hint(
                "Import the complete platform ledger, then review custody-transfer candidates.",
            ));
        }
        Some(mode)
    } else if request.format.evidence() {
        Some(exchange::mode(request.mode.as_deref())?)
    } else {
        None
    };
    let wallet = if mode == Some("full") {
        Some(exchange::wallet(conn, &request, &mut ids)?)
    } else if mode.is_none() || !request.wallet.is_empty() {
        Some(resolve(conn, &request.profile_id, &request.wallet)?)
    } else {
        None
    };
    if let Some(wallet) = &wallet {
        exchange::refuse_api_only(conn, wallet)?;
    }
    if request.format.migration() {
        let wallet = wallet.as_ref().expect("migration wallet");
        let kind: String = conn
            .query_row("SELECT kind FROM wallets WHERE id=?", [&wallet.id], |r| {
                r.get(0)
            })
            .map_err(database_error)?;
        if kind != request.format.migration_kind() {
            return Err(AppError::new("migration_wallet_kind_required", format!("{} requires a dedicated {} wallet", request.format.name(), request.format.migration_kind()))
                .with_hint("Create the provider migration wallet first. Do not import provider history into a descriptor or other authoritative wallet.")
                .with_details(dict([("wallet",s(wallet.label.as_str())),("wallet_kind",s(kind.as_str()))])));
        }
    }
    let from_file = inline.is_none();
    // Ordinary readers open a path, so check it before and after parsing.
    // Smart Import already captured the confirmed bytes during its fresh scan.
    let before;
    let paired = if reviewed.is_none()
        && request.format == Format::Bisq
        && kassiber_store::evidence::encrypted(conn).map_err(database_error)?
    {
        request
            .companion
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(|file| {
                let hash = file_snapshot(file)
                    .sha256
                    .ok_or_else(evidence::unavailable)?;
                evidence::read(std::path::Path::new(file), &hash)
            })
            .transpose()?
    } else {
        None
    };
    let parsed_file = if let Some(file) = reviewed {
        Some(ParsedFile::Screened(file))
    } else if from_file {
        before = file_snapshot(&request.file);
        Some(ParsedFile::Path(&before, paired.as_deref()))
    } else {
        None
    };
    let bundle = match inline {
        Some(payload) => Some(wasabi::load_payload(payload)?),
        None if request.format == Format::Wasabi => Some(match reviewed {
            Some(file) => wasabi::load_text(file.text()?)?,
            None => wasabi::load(&request.file)?,
        }),
        None => None,
    };
    let mut bisq_escrow = None;
    let mut lock = None;
    // The wallet's asset scope, for formats that keep other crypto assets.
    let scope = match &wallet {
        Some(wallet) if request.format.scoped() => {
            Some(assets::Scope::of_wallet(conn, &wallet.id)?)
        }
        _ => None,
    };
    let mut voided: Vec<kassiber_pyjson::PyStr> = vec![];
    let mut coinos = None;
    // The records Smart Import already normalized, in step with the rows.
    let mut normalized = None;
    let mut full_reading = None;
    let (rows, tally) = if let Some(bundle) = &bundle {
        (wasabi::rows(&bundle.records)?, None)
    } else if request.format == Format::Ledger && reviewed.is_none() {
        (ledger::load_table(&request.file, column_map, table)?, None)
    } else if request.format == Format::BullWallet {
        let rows = match reviewed {
            Some(file) => csv::rows(file.text()?)?,
            None => csv::load(&request.file)?,
        };
        (bull_wallet::parse_all(rows)?, None)
    } else if request.format == Format::CoinosV3 {
        let (rows, skipped) = match reviewed {
            Some(file) => coinosv3::read_text(file.text()?)?,
            None => coinosv3::read(&request.file)?,
        };
        coinos = Some(skipped);
        (rows, None)
    } else if request.format == Format::Bisq {
        // `exchange::wallet` resolved a bisq wallet: the escrow ledger and
        // its held trades belong to a dedicated one.
        let wallet = wallet.as_ref().expect("bisq escrow wallet");
        let held =
            kassiber_store::WriteLock::begin(conn, "wallet_file_import").map_err(database_error)?;
        let mut parsed = bisq::read(
            &bisq::Book {
                conn: &held,
                profile: &request.profile_id,
                escrow: &wallet.id,
                timezone: request.timezone.as_deref(),
            },
            |companion| match (reviewed, companion) {
                (Some(file), false) => csv::rows(file.text()?).map(Some),
                (Some(file), true) => file.companion_text()?.map(csv::rows).transpose(),
                (None, false) => csv::load(&request.file).map(Some),
                (None, true) if paired.is_some() => {
                    csv::rows(csv::utf8(paired.as_deref().unwrap())?).map(Some)
                }
                (None, true) => (request.companion.as_deref())
                    .filter(|file| !file.is_empty())
                    .map(csv::load)
                    .transpose(),
            },
        )?;
        let rows = std::mem::take(&mut parsed.rows);
        bisq_escrow = Some(parsed);
        lock = Some(held);
        (rows, None)
    } else if let (Some(scope), Some(wallet)) = (scope, &wallet) {
        let target = tax_platform::Target {
            scope,
            wallet: &wallet.label,
        };
        let (rows, tally, ids) = match reviewed {
            Some(file) => {
                let load = file.load(target)?;
                full_reading = load.coverage;
                normalized = load.records;
                (load.rows, load.tally, load.voided)
            }
            None => request.format.load_for_voided(&request.file, target)?,
        };
        voided = ids;
        (rows, tally)
    } else {
        match reviewed {
            Some(file) => {
                let load = file.load(tax_platform::Target {
                    scope: assets::Scope::Bitcoin,
                    wallet: "",
                })?;
                full_reading = load.coverage;
                normalized = load.records;
                (load.rows, None)
            }
            None => (request.format.load(&request.file)?, None),
        }
    };
    // Rows the plan found in another wallet or file stay out, by position.
    let rows = match (reviewed, &normalized) {
        (Some(file), None) => file.without_repeats(rows),
        _ => rows,
    };
    // A Bull Bitcoin wallet imports only the rows of its configured network,
    // and Lightning rows only where the book proves their network.
    let (rows, bull_wallet) = if request.format == Format::BullWallet {
        let total = rows.len();
        let wallet = wallet.as_ref().expect("wallet import");
        let network = bull_wallet_network(conn, wallet)?;
        let routed = bull_wallet::route(
            Some((conn, &request.profile_id, &wallet.id)),
            rows,
            network.as_deref(),
        )?;
        (routed.rows, Some((total, network, routed.skipped)))
    } else {
        (rows, None)
    };
    let mut rows = rows;
    let stated = match (request.amount_includes_fee, &wallet) {
        (None, Some(wallet)) if use_saved => {
            fee_convention::saved(conn, &wallet.id, request.format)?
        }
        (stated, _) => stated,
    };
    fee_convention::apply(request.format, stated, &mut rows)?;
    // Relevant mode normalizes and validates each row in reference order;
    // a matched price refusal precedes normalization of any later row.
    let mut records = if mode == Some("relevant") {
        Vec::new()
    } else if let Some(records) = normalized {
        records
    } else {
        let generic = matches!(request.format, Format::Csv | Format::Json);
        rows.iter()
            .map(|row| normalize_labeled(row, "", generic))
            .collect::<Result<Vec<_>, _>>()?
    };
    if let Some(file) = reviewed {
        file.hold(conn, &request.profile_id, &mut records)?;
    }
    fee_convention::settle(request.format, &mut records)?;
    own_hash_sources(request.format, &mut records);
    if request.format == Format::Kraken {
        // Only the native ledger mapper can establish a reversal pair.
        exchange_api::reversed(&rows, &mut records)?;
    }
    if request.format == Format::CoinosV3 {
        for (record, row) in records.iter_mut().zip(&rows) {
            record.hold = coinosv3::hold(&row.data).or(record.hold);
            coinosv3::stamp(record)?;
        }
    }
    // Identical ID-less rows of a generic file stay separate rows.
    if matches!(
        request.format,
        Format::Csv | Format::Json | Format::Ledger | Format::River
    ) {
        changed::number_occurrences(&mut records);
    }
    // A format without its own asset tally stores the asset each row names.
    if let (None, Some(wallet)) = (&tally, &wallet) {
        let scope = assets::Scope::of_wallet(conn, &wallet.id)?;
        for (index, record) in records.iter().enumerate() {
            // A row that cannot be stored at all keeps its own error.
            if record.deferred.is_some() || record.insert_binding_error().is_some() {
                continue;
            }
            let row = format!("{} row {}", request.format.name(), index + 1);
            assets::screen_stored(&string(&record.fields, "asset"), scope, &wallet.label, &row)?;
        }
    }
    let lock = match lock {
        Some(lock) => lock,
        None => {
            kassiber_store::WriteLock::begin(conn, "wallet_file_import").map_err(database_error)?
        }
    };
    // A provider's rows never go into another platform's wallet
    // (`exchange::require_platform`; a wallet of no platform takes them, as
    // it always did). Checked once the file's rows are read, as the
    // reference refused an unreadable file first, and before anything is
    // written.
    if let Some(wallet) = &wallet {
        if mode == Some("full") || matches!(request.format, Format::River | Format::BinanceHistory)
        {
            let (label, kind, _) = request.format.provider();
            if request.format == Format::Bisq {
                // The escrow ledger and its held trades need a dedicated
                // bisq wallet (docs/reference/imports.md#bisq).
                exchange::require_kind(&lock, wallet, label, kind)?;
            } else {
                exchange::require_platform(&lock, wallet, label, kind)?;
            }
        }
        tax_platform::refuse_earlier_fee_reading(&lock, &wallet.id, request.format, &records)?;
        // A coinos v3 export books Spending only, into its own wallet: never
        // into the Savings descriptor wallet or another source's.
        if request.format == Format::CoinosV3 {
            exchange::require_kind(&lock, wallet, "coinos v3", "coinosv3")?;
            // Under the lock, as the book's network and the stored rows a
            // newer export is compared with cannot change before it writes.
            let network = markers::book_network(&lock, &request.profile_id)?;
            coinosv3::check_networks(network, &rows)?;
            coinosv3::hold_possible_duplicates(&lock, &wallet.id, &rows, &mut records)?;
        }
    }
    // The exchange account's rows already in another wallet: the import goes
    // there (`exchange_api::account_wallet`), so its markers and cancelled
    // rows are read for that wallet.
    let merged = match &wallet {
        Some(wallet) if mode != Some("relevant") => exchange_api::account_wallet(
            request.format,
            None,
            &lock,
            &request.profile_id,
            wallet,
            &records,
            None,
        )?,
        _ => None,
    };
    let destination = merged
        .as_ref()
        .map(|merge| &merge.wallet)
        .or(wallet.as_ref());
    // Under the lock: the book's network the addresses are checked against
    // cannot change before the rows are stored.
    if let Some(destination) = destination {
        legacy::guard(&lock, &request, &destination.id)?;
        markers::apply(
            &lock,
            &request.profile_id,
            &destination.id,
            &rows,
            &mut records,
        )?;
    }
    if request.format == Format::Bitpanda {
        // Only the destination knows which of the export's market quotes
        // are usable. The file-only preview has no book currency.
        let currency: String = lock
            .query_row(
                "SELECT fiat_currency FROM profiles WHERE id=?",
                [&request.profile_id],
                |row| row.get(0),
            )
            .map_err(database_error)?;
        exchange_api::bitpanda::export::price_movements(&mut records, &currency)?;
    }
    // A replacement wallet may share none of the still-active rows.
    if let (false, Some(wallet)) = (voided.is_empty(), &wallet) {
        exchange_api::guard_voided(
            &lock,
            &request.profile_id,
            &wallet.id,
            exchange_api::account(request.format, None),
            &voided,
        )?;
    }
    // The Smart Import plan has already resolved its rows. A direct
    // transaction export needs the same check in the final wallet.
    // Order evidence must reach exchange::reconcile even when the book
    // already counts the payment. It is stored excluded, with its own link.
    let direct = if reviewed.is_none()
        && !request.format.evidence()
        && mode != Some("relevant")
        && (exchange_api::file_exchange(request.format)
            || request.format.migration()
            || matches!(
                request.format,
                Format::BinanceHistory
                    | Format::LedgerLive
                    | Format::Strike
                    | Format::TwentyOne
                    | Format::TradeRepublic
                    | Format::River
                    | Format::Phoenix
                    | Format::Ledger
            )) {
        let wallet = destination.expect("wallet import");
        let coverage = RunCoverage::of(&records, FileSnapshot::default());
        let facts = inbox::direct(&lock, &request, &wallet.id, &mut rows, &mut records)?;
        if let Some(input) = parsed_file {
            evidence::archive_enrichment(conn, &request, input, &facts.prices, &mut ids)?;
        }
        Some((facts, coverage))
    } else {
        None
    };
    let mut selected = vec![];
    let result = if mode == Some("relevant") {
        let mut sources = vec![];
        let result = exchange::enrich_with_sources(conn, &request, &rows, &mut sources)?;
        if let Some(input) = parsed_file {
            evidence::archive_enrichment(conn, &request, input, &sources, &mut ids)?;
        }
        Ok(result)
    } else {
        apply_records(
            conn,
            &request,
            destination.expect("wallet import"),
            merged.as_ref(),
            &rows,
            &records,
            &mut ids,
            match reviewed {
                Some(file) => file.stored_plan(),
                None => ledger::table::stored_plan(column_map, table),
            }
            .as_deref(),
            None,
            parsed_file,
            direct
                .as_ref()
                .map(|(facts, coverage)| (coverage, facts.skipped + facts.unclear))
                .or_else(|| full_reading.as_ref().map(|coverage| (coverage, 0))),
            &mut selected,
        )
        .and_then(|mut result| {
            if let Some((facts, _)) = direct {
                if let (true, Some(Py::Str(batch))) = (
                    facts.review || request.format.migration(),
                    kassiber_envelope::get(&result, "import_batch_id"),
                ) {
                    let workspace: String = conn
                        .query_row(
                            "SELECT workspace_id FROM profiles WHERE id=?",
                            [&request.profile_id],
                            |r| r.get(0),
                        )
                        .map_err(database_error)?;
                    let held = inbox::queue_for_review(
                        conn,
                        (&workspace, &request.profile_id),
                        batch.as_str().expect("batch id"),
                    )?;
                    if !held.is_empty() {
                        kassiber_envelope::set(
                            &mut result,
                            "held_for_review",
                            Py::from(held.len() as i64),
                        );
                    }
                }
                let priced = facts.prices.iter().filter(|p| p.changed).count();
                if priced > 0 {
                    invalidate_journals(conn, &request.profile_id)?;
                    kassiber_envelope::set(&mut result, "journal_invalidated", Py::Bool(true));
                }
                for (key, n) in [
                    ("already_in_book", facts.skipped),
                    ("unclear_swaps", facts.unclear),
                    ("payments_priced", priced),
                ] {
                    if n > 0 {
                        kassiber_envelope::set(&mut result, key, Py::from(n as i64));
                    }
                }
            }
            // Both legs of each provider-reported swap are stored; pair them.
            let wallet = wallet.as_ref().expect("wallet import");
            let pairs = swaps::pair(conn, &request.profile_id, &rows, &records, &selected)?;
            // A converted format always reports its pairs and what its
            // scope left out.
            if let (Some(tally), Some(scope)) = (&tally, scope) {
                let pairs = pairs.unwrap_or(0);
                kassiber_envelope::set(&mut result, "swap_pairs", Py::from(pairs));
                let assets = tally.envelope(scope, &wallet.label);
                kassiber_envelope::set(&mut result, "assets", assets);
            } else if let Some(pairs) = pairs {
                kassiber_envelope::set(&mut result, "swap_pairs", Py::from(pairs));
            }
            Ok(result)
        })
        .and_then(|result| {
            if let Some(bundle) = &bundle {
                let wallet = wallet.as_ref().expect("wallet import");
                wasabi::apply(conn, &request, wallet, bundle, &selected, &mut ids, result).and_then(
                    |result| {
                        if from_file || request.file == wasabi::RECORDED {
                            wasabi::record_batch(conn, &request, wallet, &mut ids, result)
                        } else {
                            Ok(result)
                        }
                    },
                )
            } else {
                Ok(result)
            }
        })
        .and_then(|result| {
            let history =
                [Format::Wasabi, Format::LedgerLive, Format::Csv].contains(&request.format);
            if let Some(wallet) = wallet.as_ref().filter(|_| history) {
                crate::lifecycle::keys::remember_history(conn, &wallet.id, request.format.name())?;
            }
            Ok(result)
        })
    };
    // Bisq: record held trades, pair legs by the txids Bisq names.
    let result = match (&bisq_escrow, result) {
        (Some(parsed), Ok(mut outcome)) => {
            let wallet = wallet.as_ref().expect("bisq escrow wallet");
            bisq::finish(conn, &request.profile_id, &wallet.id, parsed).map(|(summary, changed)| {
                if let Py::Dict(entries) = &mut outcome {
                    if changed {
                        for (key, value) in entries.iter_mut() {
                            if matches!(key, kassiber_pyjson::Key::Str(k) if k.as_str() == Some("journal_invalidated")) {
                                *value = Py::Bool(true);
                            }
                        }
                    }
                    let at = entries
                        .iter()
                        .position(|(key, _)| matches!(key, kassiber_pyjson::Key::Str(k) if k.as_str() == Some("input_format")))
                        .unwrap_or(entries.len());
                    for (offset, (key, value)) in summary.into_iter().enumerate() {
                        entries.insert(at + offset, (kassiber_pyjson::Key::from(key), value));
                    }
                }
                outcome
            })
        }
        (_, result) => result,
    };
    if result.is_ok() {
        lock.commit()
    } else {
        lock.rollback()
    }
    .map_err(database_error)?;
    let result = result.map(|mut outcome| {
        if let Some(skipped) = &coinos {
            coinosv3::envelope(&mut outcome, skipped);
        }
        if let (Some((total, network, skipped)), Py::Dict(pairs)) = (&bull_wallet, &mut outcome) {
            let at = pairs
                .iter()
                .position(|(key, _)| matches!(key, kassiber_pyjson::Key::Str(k) if k.as_str() == Some("input_format")))
                .unwrap_or(pairs.len());
            let mut extra = vec![
                ("bullbitcoin_wallet_rows", Py::from(rows.len() as i64)),
                ("bullbitcoin_wallet_rows_total", Py::from(*total as i64)),
            ];
            if let Some(network) = network {
                extra.push(("bullbitcoin_wallet_network", s(network.as_str())));
            }
            let reviews: Vec<&Py> = match pairs.iter().find(|(key, _)| *key == kassiber_pyjson::Key::from("inserted_records")) {
                Some((_, Py::List(items))) => items
                    .iter()
                    .filter_map(|item| kassiber_envelope::get(item, "review"))
                    .collect(),
                _ => Vec::new(),
            };
            let held = reviews.len() as i64;
            let negative = |review: Option<&str>| review == Some(bull_wallet::REVIEW_NEGATIVE);
            let held_negative = reviews
                .iter()
                .filter(|review| matches!(review, Py::Str(text) if negative(text.as_str())))
                .count() as i64;
            // A negative row that met a transaction the wallet already holds
            // left it unchanged: count it as left out.
            let negative_rows = rows
                .iter()
                .filter(|row| negative(row.data[bull_wallet::MARK]["review"].as_str()))
                .count() as i64;
            let mut skipped = skipped.clone();
            if negative_rows > held_negative {
                *skipped.entry(bull_wallet::REVIEW_NEGATIVE).or_default() +=
                    negative_rows - held_negative;
            }
            let routed = bull_wallet::Routed {
                rows: Vec::new(),
                skipped,
            };
            if held > 0 {
                extra.push(("bullbitcoin_wallet_review", Py::from(held)));
            }
            if let Some(skipped) = routed.skipped_py() {
                extra.push(("bullbitcoin_wallet_skipped", skipped));
            }
            let warnings = routed.warnings(held, held_negative);
            if !warnings.is_empty() {
                extra.push((
                    "warnings",
                    Py::List(warnings.into_iter().map(s).collect()),
                ));
            }
            for (offset, (key, value)) in extra.into_iter().enumerate() {
                pairs.insert(at + offset, (kassiber_pyjson::Key::from(key), value));
            }
        }
        outcome
    });
    result.map_err(|mut error| {
        // Python's SQLCipher binding uses zero-based, untyped messages. Salt
        // presence identifies the active codec without reading or exposing keys.
        if let Some(rest) = error.message.strip_prefix("Error binding parameter ") {
            if let Some((index, _)) = rest.split_once(": type '") {
                let encrypted = conn
                    .query_row("PRAGMA cipher_salt", [], |row| row.get::<_, String>(0))
                    .optional()
                    .ok()
                    .flatten()
                    .is_some();
                if encrypted {
                    if let Ok(index) = index.parse::<usize>() {
                        error.message = format!(
                            "Error binding parameter {} - probably unsupported type.",
                            index - 1
                        );
                    }
                }
            }
        }
        error
    })
}
/// `wallet_bullbitcoin_wallet_network`: the wallet's configured network,
/// where its configuration is a dict that names one.
fn bull_wallet_network(
    conn: &Connection,
    wallet: &crate::Wallet,
) -> Result<Option<String>, AppError> {
    let configuration: Option<String> = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?",
            [&wallet.id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let configuration = configuration.filter(|c| !c.is_empty());
    let Ok(Py::Dict(pairs)) = kassiber_pytext::loads(configuration.as_deref().unwrap_or("{}"))
    else {
        return Ok(None);
    };
    let value = pairs
        .into_iter()
        .rev()
        .find(|(key, _)| matches!(key, kassiber_pyjson::Key::Str(k) if k.as_str() == Some("bullbitcoin_wallet_network")))
        .map(|(_, value)| value);
    match value {
        None | Some(Py::Null) => Ok(None),
        Some(Py::Str(text)) if text.as_str() == Some("") => Ok(None),
        Some(value) => crate::bull_connect::network(&value).map(Some),
    }
}
/// `_emit_import_progress`, for a caller collecting progress.
fn import_progress(wallet: &str, processed: usize, total: usize, counts: Option<(usize, i64)>) {
    if !crate::progress::active() {
        return;
    }
    let mut event = kassiber_envelope::dict([
        ("phase", Py::Str("importing".into())),
        ("wallet", Py::Str(wallet.into())),
        ("processed", Py::Int(processed.into())),
        ("total", Py::Int(total.into())),
    ]);
    if let Some((imported, skipped)) = counts {
        kassiber_envelope::set(&mut event, "imported", Py::Int(imported.into()));
        kassiber_envelope::set(&mut event, "skipped", Py::Int(skipped.into()));
    }
    crate::progress::emit(event);
}

/// A match whose correction was declined can supply a review hint but
/// cannot retract an earlier review or edit the owner's notes.
struct Selected {
    id: String,
    kept: bool,
}

impl Selected {
    fn accepted(id: String) -> Self {
        Self { id, kept: false }
    }
}

/// The rows one import inserted or enriched (`insert_wallet_records`).
struct Inserted {
    imported: Vec<Py>,
    updated: Vec<Py>,
    unchanged: i64,
    skipped: i64,
    inserted_ids: Vec<String>,
    /// Per record, in order: the transaction it is now, inserted or matched
    /// (`None` for a row left out), so a later step names exactly that row.
    selected: Vec<Option<Selected>>,
    /// `reset_decisions` while the book keeps "Reset book data" records.
    reset: Option<Py>,
    /// Provider values the stored rows kept (`changed::ignored`).
    corrections: Vec<Py>,
    /// Rows the user's `changed_rows` answer applied to: (re-identified,
    /// corrected).
    changed: (i64, i64),
    /// `skip` answers to remember once the run is recorded, keyed by the
    /// wallet holding the stored row: `wallet_id -> [(stored_tx_id, key)]`.
    answered: BTreeMap<String, Vec<(String, String)>>,
    /// Rows another wallet of the exchange account already held, enriched
    /// there instead of stored again.
    elsewhere: i64,
}

/// The chain-observed send of this wallet a file states as one debit. The
/// observation keeps the network fee apart; many wallet exports do not. What
/// left the wallet is the same, so the file only adds to the observed row.
fn observed_debit(conn: &Connection, wallet: &str, r: &Record) -> Result<Option<Fields>, AppError> {
    let debit = |key: &str| match r.fields.get(key) {
        Some(Sql::Integer(n)) => Some(*n),
        Some(Sql::Null) | None => Some(0),
        _ => None,
    };
    let (Some(amount), Some(fee), Some(included)) =
        (debit("amount"), debit("fee"), debit("amount_includes_fee"))
    else {
        return Ok(None);
    };
    let debit = if included == 0 {
        amount.saturating_add(fee)
    } else {
        amount
    };
    if string(&r.fields, "direction") != "outbound" {
        return Ok(None);
    }
    Ok(query_fields(
        conn,
        "SELECT t.*,o.authority_version AS observation_authority_version,o.graph_hash AS observation_graph_hash,\
           o.quantity_hash AS observation_quantity_hash \
         FROM transactions t JOIN chain_observation_provenance o ON o.transaction_id=t.id \
         WHERE t.wallet_id=? AND t.external_id=? AND t.direction='outbound' AND t.asset=? \
           AND t.amount+CASE WHEN coalesce(t.amount_includes_fee,0) THEN 0 ELSE t.fee END=? \
         ORDER BY t.created_at,t.id LIMIT 1",
        params![
            wallet,
            string(&r.fields, "external_id"),
            r.fields["asset"],
            debit,
        ],
    )?
    .into_iter()
    .next())
}

/// `find`, then for a row whose provider id is a chain txid the ID-less row
/// an earlier export of the same history stored.
fn lookup(
    conn: &Connection,
    wallet: &str,
    r: &Record,
    fp: &str,
) -> Result<Option<Fields>, AppError> {
    let mut existing = find(conn, wallet, r, fp)?;
    if existing.is_none() {
        existing = observed_debit(conn, wallet, r)?;
    }
    if existing.is_some()
        || r.fingerprint_identity.is_none()
        || string(&r.fields, "external_id_kind") != "txid"
    {
        return Ok(existing);
    }
    let mut idless = Record {
        fields: r.fields.clone(),
        amount: r.amount.clone(),
        fee: r.fee.clone(),
        fingerprint_identity: r.fingerprint_identity.clone(),
        ignore_fee: false,
        binding_errors: BTreeMap::new(),
        economics: r.economics,
        tolerance: r.tolerance,
        deferred: None,
        bull: None,
        bark_sync: r.bark_sync,
        btcpay_sync: r.btcpay_sync,
        hold: r.hold,
        repeats: r.repeats.clone(),
        reversed_by: r.reversed_by.clone(),
        fee_inclusive_repair: r.fee_inclusive_repair,
        fee_stated: r.fee_stated,
        redate_repair: r.redate_repair,
    };
    idless
        .fields
        .insert("external_id".into(), Sql::Text(String::new()));
    Ok(find(conn, wallet, &idless, &fingerprint(wallet, &idless))?
        .filter(|row| row.get("external_id").is_none_or(|v| *v == Sql::Null)))
}

/// Wasabi knows every account of its wallet. A different net change for a
/// transaction the chain already showed means the wallet lacks a key.
fn keys_complete(
    conn: &Connection,
    wallet: &str,
    found: &BTreeMap<usize, changed::Found>,
) -> Result<(), AppError> {
    for item in found.values() {
        let changed::Conflict::Corrected(stored) = &item.conflict else {
            continue;
        };
        let observed: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM chain_observation_provenance WHERE transaction_id=? AND wallet_id=?)",
                [string(stored, "id").as_str(), wallet],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        if observed {
            return Err(AppError::new(
                "wallet_key_missing",
                "The wallet's keys do not explain all of this history",
            )
            .with_hint(
                "Add the wallet's other key first. Wasabi has one for SegWit and one for Taproot.",
            ));
        }
    }
    Ok(())
}

/// `insert_wallet_records`' row loop: enrich a matching transaction or insert
/// a new one. `match_existing_only` never inserts; unmatched rows are skipped.
#[allow(clippy::too_many_arguments)]
fn insert_records(
    conn: &Connection,
    scope: (&String, &String, &String),
    wallet: &crate::Wallet,
    records: &[Record],
    ids: &mut Ids<'_>,
    match_existing_only: bool,
    screen: Option<&changed::Screen<'_>>,
    account: Option<exchange_api::Exchange>,
) -> Result<Inserted, AppError> {
    insert_settled_records(
        conn,
        scope,
        wallet,
        records,
        ids,
        match_existing_only,
        None,
        screen,
        account,
    )
}

/// [`insert_records`] for an LND wallet's import, whose live settlement
/// evidence may correct a stored payment's date. With a `screen`, rows that
/// look like a stored row under another id or amount follow the user's
/// `changed_rows` answer, or refuse the import (`changed`).
#[allow(clippy::too_many_arguments)]
fn insert_settled_records(
    conn: &Connection,
    scope: (&String, &String, &String),
    wallet: &crate::Wallet,
    records: &[Record],
    ids: &mut Ids<'_>,
    match_existing_only: bool,
    settlement_ids: Option<&[String]>,
    screen: Option<&changed::Screen<'_>>,
    // An exchange import: a row another wallet of the account already holds
    // is enriched there, so one account is never booked twice.
    account: Option<exchange_api::Exchange>,
) -> Result<Inserted, AppError> {
    let (profile, workspace, currency) = scope;
    let mut elsewhere = 0;
    let mut imported = Vec::new();
    let mut updated = Vec::new();
    let mut unchanged = 0;
    let mut skipped = 0;
    let mut inserted_ids = Vec::new();
    let mut holds = Vec::new();
    let mut selected = Vec::with_capacity(records.len());
    let reset_active = kassiber_setup::book_reset::has_state(conn, profile)?;
    let mut reset_rebound = 0_i64;
    // Stored ID-less rows match by economic identity and occurrence number,
    // including old positional IDs; matching keeps the stored row, except
    // that a fee-inclusive send the importer stored with the old reading
    // takes the corrected `amount_includes_fee` flag.
    let identities: Vec<_> = records
        .iter()
        .map(|r| {
            synthetic_csv_identity(
                &string(&r.fields, "external_id"),
                &string(&r.fields, "raw_json"),
            )
        })
        .collect();
    let stored: BTreeMap<String, BTreeMap<i64, crate::import_identity::Member>> =
        if identities.iter().any(Option::is_some) {
            crate::import_identity::stored_synthetic_occurrences(conn, profile, Some(&wallet.id))?
                .into_iter()
                .map(|((_, economic), members)| {
                    (economic, crate::import_identity::occurrence_slots(&members))
                })
                .collect()
        } else {
            BTreeMap::new()
        };
    let mut incoming: BTreeMap<String, i64> = BTreeMap::new();
    // The stored row a record's occurrence names under another external id:
    // the record is that row.
    let mut slots: Vec<Option<String>> = records
        .iter()
        .zip(&identities)
        .map(|(r, identity)| {
            let (economic, _, _) = identity.as_ref()?;
            let occurrence = incoming.entry(economic.clone()).or_default();
            *occurrence += 1;
            stored
                .get(economic)
                .and_then(|slots| slots.get(occurrence))
                .filter(|row| row.external_id != string(&r.fields, "external_id"))
                .map(|row| row.id.clone())
        })
        .collect();
    let wallet_scope = account
        .map(|_| assets::Scope::of_wallet(conn, &wallet.id))
        .transpose()?;
    let check_scope = |other: &str, exchange: exchange_api::Exchange| -> Result<(), AppError> {
        if let Some(scope) = wallet_scope {
            if assets::Scope::of_wallet(conn, other)? != scope {
                let target = crate::resolve(conn, profile, other)?;
                return Err(exchange_api::scope_conflict(
                    exchange,
                    &wallet.label,
                    &target,
                    1,
                ));
            }
        }
        Ok(())
    };
    type HeldMatch = (String, String, Fields, Option<Record>);
    let find_elsewhere =
        |exchange: exchange_api::Exchange, r: &Record| -> Result<Option<HeldMatch>, AppError> {
            for other in exchange_api::holding(conn, profile, exchange, &wallet.id, r)? {
                if other == wallet.id {
                    continue;
                }
                check_scope(&other, exchange)?;
                let theirs = fingerprint(&other, r);
                if let Some(row) = lookup(conn, &other, r, &theirs)? {
                    return Ok(Some((other, theirs, row, None)));
                }
            }
            for (other, legacy_ext) in
                exchange_api::legacy_holders(conn, profile, exchange, &wallet.id, r)?
            {
                if other == wallet.id {
                    continue;
                }
                check_scope(&other, exchange)?;
                let aliased = r.with_external_id(&legacy_ext);
                let theirs = fingerprint(&other, &aliased);
                if let Some(row) = lookup(conn, &other, &aliased, &theirs)? {
                    return Ok(Some((other, theirs, row, Some(aliased))));
                }
            }
            Ok(None)
        };
    let mut positions = BTreeMap::new();
    let mut excluded = BTreeMap::new();
    let mut resolved = std::borrow::Cow::Borrowed(records);
    let found = match screen {
        Some(screen) => {
            let mut matched = Vec::with_capacity(records.len());
            for (r, slot) in records.iter().zip(&slots) {
                if slot.is_some()
                    || r.deferred.is_some()
                    || ["external_id", "asset"]
                        .iter()
                        .any(|key| r.binding_errors.contains_key(*key))
                {
                    // Matched, or refused by the loop below.
                    matched.push(Some(slot.clone()));
                    continue;
                }
                let fp = fingerprint(&wallet.id, r);
                let mut hit = lookup(conn, &wallet.id, r, &fp)?.map(|row| Some(string(&row, "id")));
                if hit.is_none() {
                    if let Some(exchange) = account {
                        if let Some((_, _, row, _)) = find_elsewhere(exchange, r)? {
                            hit = Some(Some(string(&row, "id")));
                        }
                    }
                }
                matched.push(hit);
            }
            let alignment = repeat::align(
                conn,
                profile,
                &wallet.id,
                &mut resolved,
                &mut matched,
                &mut slots,
                screen.format,
            )?;
            positions = alignment.positions;
            excluded = alignment.excluded;
            let records = resolved.as_ref();
            let mut found = changed::conflicts(
                conn,
                &wallet.id,
                records,
                &matched,
                screen,
                alignment.corrections,
            )?;
            // Screen remaining unmatched rows against other eligible wallets
            // holding the same exchange provider ID (or Coinbase legacy hash
            // row) so a redirect never bypasses `changed_rows` and inserts a
            // duplicate copy.
            if let Some(exchange) = account {
                let mut by_holder: BTreeMap<String, Vec<(usize, Option<String>)>> = BTreeMap::new();
                for (index, r) in records.iter().enumerate() {
                    if matched[index].is_some() || found.contains_key(&index) {
                        continue;
                    }
                    let mut picked: Option<(String, Option<String>)> = None;
                    for other in exchange_api::holding(conn, profile, exchange, &wallet.id, r)? {
                        if other != wallet.id {
                            check_scope(&other, exchange)?;
                            picked = Some((other, None));
                            break;
                        }
                    }
                    if picked.is_none() {
                        for (other, legacy_ext) in
                            exchange_api::legacy_holders(conn, profile, exchange, &wallet.id, r)?
                        {
                            if other != wallet.id {
                                check_scope(&other, exchange)?;
                                picked = Some((other, Some(legacy_ext)));
                                break;
                            }
                        }
                    }
                    if let Some((other, alias)) = picked {
                        by_holder.entry(other).or_default().push((index, alias));
                    }
                }
                for (other, items) in by_holder {
                    let mut mask: Vec<Option<Option<String>>> = vec![Some(None); records.len()];
                    let needs_alias = items.iter().any(|(_, alias)| alias.is_some());
                    let aliased: Option<Vec<Record>> = needs_alias.then(|| {
                        let mut copy = records.to_vec();
                        for (index, alias) in &items {
                            if let Some(ext) = alias {
                                copy[*index] = copy[*index].with_external_id(ext);
                            }
                        }
                        copy
                    });
                    for (index, _) in &items {
                        mask[*index] = None;
                    }
                    let slice = aliased.as_deref().unwrap_or(records);
                    for (index, item) in
                        changed::conflicts(conn, &other, slice, &mask, screen, BTreeMap::new())?
                    {
                        found.entry(index).or_insert(item);
                    }
                }
            }
            found
        }
        None => BTreeMap::new(),
    };
    let records = resolved.as_ref();
    if let Some(screen) = screen {
        if screen.format == Some(Format::Wasabi.name()) {
            keys_complete(conn, &wallet.id, &found)?;
        }
        changed::review(&wallet.id, screen, records, &found)?;
    }
    let choice = screen.and_then(|screen| screen.changed_rows);
    let add_separate = matches!(
        choice,
        Some(ChangedRows::Import | ChangedRows::ReviewedImport(_))
    );
    let override_kept =
        choice == Some(ChangedRows::Import) && found.values().all(|item| item.remembered);
    let mut corrections = Vec::new();
    let mut changed = (0_i64, 0_i64);
    // `skip` answers to remember, keyed by the holding wallet id.
    let mut answered: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let total = records.len();
    import_progress(&wallet.label, 0, total, None);
    for (index, (r, slot)) in records.iter().zip(&slots).enumerate() {
        let position = index;
        let index = index + 1;
        if let Some(id) = slot {
            // A hash-less send matched by its old position still takes
            // the fee correction unless the owner excluded it.
            let mut repaired = false;
            let notice = excluded.get(id);
            if let Some(notice) = notice {
                corrections.push(notice.clone());
            } else if r.fee_inclusive_repair {
                if let Some(existing) = stored_row(conn, id)? {
                    let format = screen.and_then(|screen| screen.format);
                    if repairs_fee_inclusion(
                        &existing,
                        r,
                        &|| stored_by_importer(conn, id, format),
                        &|| reviewed(conn, id),
                    )? {
                        let changes =
                            Fields::from([("amount_includes_fee".into(), Sql::Integer(1))]);
                        update(conn, "transactions", id, &changes)?;
                        updated.push(change(
                            id,
                            &wallet.label,
                            r,
                            vec!["amount_includes_fee".into()],
                        ));
                        repaired = true;
                    } else if screen.is_some() {
                        corrections.extend(changed::fee_flag_kept(&existing, r));
                    }
                }
            }
            selected.push(notice.is_none().then(|| Selected::accepted(id.clone())));
            skipped += 1;
            if !repaired {
                unchanged += 1;
            }
            if index % 200 == 0 || index == total {
                import_progress(&wallet.label, index, total, Some((imported.len(), skipped)));
            }
            continue;
        }
        if let Some(item) = found.get(&position) {
            let stored = item.conflict.stored();
            let corrected = matches!(item.conflict, changed::Conflict::Corrected(_));
            // A question names only the unresolved rows. A previous skip
            // cannot be overturned by answering a different question.
            let remembered = item.remembered && !override_kept;
            if !remembered {
                if corrected {
                    changed.1 += 1;
                } else {
                    changed.0 += 1;
                }
            }
            if remembered || !add_separate {
                let format = screen.and_then(|s| s.format);
                corrections.extend(legacy::excluded_notice(format, stored));
                if corrected {
                    corrections.extend(changed::ignored(stored, r, None));
                }
                if !remembered {
                    let holder_id = string(stored, "wallet_id");
                    let owner = if holder_id.is_empty() {
                        wallet.id.clone()
                    } else {
                        holder_id
                    };
                    let answer = (string(stored, "id"), item.key.clone());
                    let list = answered.entry(owner).or_default();
                    if !list.contains(&answer) {
                        list.push(answer);
                    }
                }
                // Keeping the book's quantities does not discard a positive
                // CoinJoin signal for this txid or permit removing a review.
                let select = format != Some(Format::Wasabi.name())
                    || (corrected
                        && (truthy(r.fields.get("confirmed_at"))
                            || string(&r.fields, "kind") == "coinjoin")
                        && !wasabi::stale(conn, stored, r)?);
                selected.push(select.then(|| Selected {
                    id: string(stored, "id"),
                    kept: true,
                }));
                skipped += 1;
                unchanged += 1;
                if index % 200 == 0 || index == total {
                    import_progress(&wallet.label, index, total, Some((imported.len(), skipped)));
                }
                continue;
            }
        }
        // Python's fingerprint converts the amount to msat, after the
        // network guard and the occurrence match, before this row's lookups.
        if let Some(error) = &r.deferred {
            return Err(error.clone());
        }
        let aligned = positions.remove(&position);
        let exact_account =
            aligned.is_some() && screen.and_then(|s| s.format) == Some(Format::LedgerLive.name());
        let fp = aligned.unwrap_or_else(|| fingerprint(&wallet.id, r));
        for key in ["external_id", "asset"] {
            if let Some(error) = r.binding_errors.get(key) {
                return Err(error.clone());
            }
        }
        // A shared Ledger operation can pay multiple accounts. The ordinary
        // external-ID fallback would select its sibling after the first insert.
        let mut existing = lookup(conn, &wallet.id, r, &fp)?
            .filter(|row| !exact_account || string(row, "fingerprint") == fp);
        // The wallet holding the matched row when it is another wallet of the
        // account: its label, the row's fingerprint there, and an aliased
        // record when matched through a Coinbase legacy hash external_id.
        let mut holder: Option<(String, String, Option<Record>)> = None;
        if let (None, Some(exchange)) = (&existing, account) {
            if let Some((other, theirs, row, aliased)) = find_elsewhere(exchange, r)? {
                let effective = aliased.as_ref().unwrap_or(r);
                exchange_api::check_holder_price(conn, exchange, &other, effective)?;
                existing = Some(row);
                holder = Some((
                    crate::resolve(conn, profile, &other)?.label,
                    theirs,
                    aliased,
                ));
                elsewhere += 1;
            }
        }
        let fp = holder.as_ref().map_or(fp, |(_, theirs, _)| theirs.clone());
        let label = holder.as_ref().map_or(&wallet.label, |(label, _, _)| label);
        let r_for_merge = holder
            .as_ref()
            .and_then(|(_, _, aliased)| aliased.as_ref())
            .unwrap_or(r);
        let fiat = string(&r.fields, "fiat_currency");
        price_currency(r, currency)?;
        if let Some(existing) = existing {
            let id = string(&existing, "id");
            let format = screen.and_then(|s| s.format);
            let notice = legacy::excluded_notice(format, &existing);
            let accepted = notice.is_none()
                && !(format == Some(Format::Wasabi.name())
                    && wasabi::stale(conn, &existing, r_for_merge)?);
            corrections.extend(notice);
            let settlement = settlement_ids.is_some_and(|settled| {
                settled.contains(&string(&r_for_merge.fields, "external_id"))
                    && string(&existing, "wallet_id") == wallet.id
                    && same_lnd_settlement(&existing, r_for_merge)
            });
            // A Bull row stating a negative count never changes a transaction
            // the book already holds, not even its metadata.
            let changes = if !accepted || r.bull.as_ref().is_some_and(Bull::negative) {
                Fields::new()
            } else {
                merge(
                    &existing,
                    r_for_merge,
                    repeat::merge_fingerprint(format, &existing, r_for_merge, &fp),
                    settlement,
                    &|| reviewed(conn, &string(&existing, "id")),
                    &|| stored_by_importer(conn, &id, format),
                )?
            };
            if screen.is_some() {
                corrections.extend(changed::ignored(&existing, r_for_merge, Some(&changes)));
            }
            if repeat::unchanged(screen, &existing, r_for_merge, &changes) {
                unchanged += 1;
            } else {
                for key in ["kind", "description", "counterparty"]
                    .into_iter()
                    .chain(changes.keys().map(String::as_str))
                {
                    if changes.contains_key(key) {
                        if let Some(error) = r.binding_errors.get(key) {
                            let mut error = error.clone();
                            if let Some((_, suffix)) = error.message.split_once(": type '") {
                                let prefix = changes
                                    .keys()
                                    .filter(|key| {
                                        ![
                                            "kind",
                                            "privacy_boundary",
                                            "description",
                                            "counterparty",
                                            "payment_hash",
                                            "payment_hash_source",
                                            "swap_refund_funding_txid",
                                            "swap_refund_funding_vout",
                                            "raw_json",
                                        ]
                                        .contains(&key.as_str())
                                    })
                                    .count();
                                let metadata =
                                    ["kind", "privacy_boundary", "description", "counterparty"];
                                let index = prefix
                                    + metadata
                                        .iter()
                                        .take_while(|field| **field != key)
                                        .filter(|field| changes.contains_key(**field))
                                        .count()
                                    + 1;
                                error.message =
                                    format!("Error binding parameter {index}: type '{suffix}");
                            }
                            return Err(error);
                        }
                    }
                }
                update(conn, "transactions", &id, &changes)?;
                if changes.get("excluded") == Some(&Sql::Integer(1)) {
                    reversal_tag(conn, (profile, workspace), &id, ids)?;
                }
                updated.push(change(&id, label, r, changes.keys().cloned().collect()));
            }
            selected.push(accepted.then(|| Selected::accepted(id)));
            skipped += 1;
        } else if match_existing_only || r.bull.as_ref().is_some_and(|b| b.match_only) {
            selected.push(None);
            skipped += 1;
        } else {
            // After "Reset book data" the re-observed row takes its old id
            // back, so every decision keyed by it binds again.
            let reclaimed = if reset_active {
                let external = string(&r.fields, "external_id");
                kassiber_setup::book_reset::claim_transaction_id(
                    conn,
                    profile,
                    &wallet.id,
                    &fp,
                    (!external.is_empty()).then_some(external.as_str()),
                    &string(&r.fields, "asset"),
                    &string(&r.fields, "direction"),
                )?
            } else {
                None
            };
            let id = match &reclaimed {
                Some(id) => id.clone(),
                None => ids.next(conn)?,
            };
            if let Some(error) = r.insert_binding_error() {
                return Err(error.clone());
            }
            let mut fields = r.fields.clone();
            for (key, value) in [
                ("id", id.clone()),
                ("workspace_id", workspace.clone()),
                ("profile_id", profile.clone()),
                ("wallet_id", wallet.id.clone()),
                ("fingerprint", fp),
                ("created_at", ids.time(conn)?),
            ] {
                fields.insert(key.into(), Sql::Text(value));
            }
            if string(&fields, "external_id").is_empty() {
                fields.insert("external_id".into(), Sql::Null);
            }
            if fiat.is_empty() {
                fields.insert("fiat_currency".into(), Sql::Text(currency.clone()));
            }
            let review = r.bull.as_ref().and_then(|b| b.review.as_deref());
            let booked_back = r.reversed_by.is_some();
            if review.is_some() || r.hold.is_some() || booked_back {
                fields.insert("excluded".into(), Sql::Integer(1));
            }
            let inbox = r.hold.filter(|hold| inbox::HOLDS.contains(hold));
            if r.hold.is_some_and(|hold| hold != inbox::OTHER_AMOUNT) && !r.repeats.is_empty() {
                holds.push((id.clone(), r.repeats.clone()));
            }
            let in_tool = r.hold.and_then(inbox::tool_tags);
            let synced = in_tool.is_some();
            if synced {
                fields.insert("review_status".into(), Sql::Text("review".into()));
            }
            insert(conn, "transactions", &fields)?;
            if let Some(reason) = review {
                bull_review_tag(conn, (profile, workspace), &id, reason, ids)?;
            }
            // Smart Import tags its own held rows once the run is stored.
            if let Some(reason) = r.hold.filter(|_| inbox.is_none()) {
                let tags = in_tool.unwrap_or_else(|| coinosv3::tags(reason));
                tag_transaction(conn, (profile, workspace), &id, &tags, ids)?;
            }
            let review = review.or(r.hold);
            if booked_back {
                reversal_tag(conn, (profile, workspace), &id, ids)?;
            }
            if reclaimed.is_some()
                && kassiber_setup::book_reset::settle_claim(conn, &id)?
                    == kassiber_setup::book_reset::Settled::BoundWithMetadata
            {
                reset_rebound += 1;
            }
            let mut inserted = change(
                &id,
                &wallet.label,
                r,
                vec!["metadata".into(), "pricing".into(), "transaction".into()],
            );
            if let Some(reason) = review {
                kassiber_envelope::set(&mut inserted, "excluded", Py::Bool(true));
                kassiber_envelope::set(&mut inserted, "review", s(reason));
            }
            if !synced && !r.repeats.is_empty() {
                let rows = r.repeats.iter().map(|id| s(id.as_str())).collect();
                kassiber_envelope::set(&mut inserted, "may_repeat", Py::List(rows));
            }
            if booked_back {
                kassiber_envelope::set(&mut inserted, "excluded", Py::Bool(true));
            }
            imported.push(inserted);
            selected.push(Some(Selected::accepted(id.clone())));
            inserted_ids.push(id);
        }
        if index % 200 == 0 || index == total {
            import_progress(&wallet.label, index, total, Some((imported.len(), skipped)));
        }
    }
    kassiber_transactions::metadata::remember_holds(conn, profile, holds)?;
    let reset = if reset_active {
        reset_rebound += kassiber_setup::book_reset::rebind_parked(conn, profile)?;
        let mut counts = kassiber_setup::book_reset::counts(conn, profile)?;
        if let Py::Dict(items) = &mut counts {
            items.insert(0, ("rebound".into(), Py::from(reset_rebound)));
        }
        Some(counts)
    } else {
        None
    };
    Ok(Inserted {
        imported,
        updated,
        unchanged,
        skipped,
        inserted_ids,
        selected,
        reset,
        corrections,
        changed,
        answered,
        elsewhere,
    })
}
/// Tag a Bull Bitcoin wallet row held out of accounting for review: the
/// shared `bullbitcoin-wallet-review` tag, plus one naming the reason.
fn bull_review_tag(
    conn: &Connection,
    (profile, workspace): (&String, &String),
    transaction: &str,
    reason: &str,
    ids: &mut Ids<'_>,
) -> Result<(), AppError> {
    let detail = match reason {
        bull_wallet::REVIEW_LIGHTNING => "Lightning network unproven",
        bull_wallet::REVIEW_PAYJOIN => "payjoin amount unverified",
        bull_wallet::REVIEW_NEGATIVE => "negative amount or fee",
        other => other,
    };
    let tags = [
        (
            "bullbitcoin-wallet-review".to_owned(),
            "Bull Bitcoin wallet review".to_owned(),
        ),
        (
            format!("bullbitcoin-wallet-{}", reason.replace('_', "-")),
            format!("Bull Bitcoin wallet {detail}"),
        ),
    ];
    tag_transaction(conn, (profile, workspace), transaction, &tags, ids)
}
/// Tags a provider movement stored excluded because the provider booked it
/// back (`REVERSED_BY`), so the review lists why it left accounting.
fn reversal_tag(
    conn: &Connection,
    scope: (&String, &String),
    transaction: &str,
    ids: &mut Ids<'_>,
) -> Result<(), AppError> {
    let tags = [(
        "exchange-funding-reversed".to_owned(),
        "Exchange funding reversed".to_owned(),
    )];
    tag_transaction(conn, scope, transaction, &tags, ids)
}
fn tag_transaction(
    conn: &Connection,
    (profile, workspace): (&String, &String),
    transaction: &str,
    tags: &[(String, String)],
    ids: &mut Ids<'_>,
) -> Result<(), AppError> {
    for (code, label) in tags {
        let found: Option<String> = conn
            .query_row(
                "SELECT id FROM tags WHERE profile_id=? AND code=?",
                [profile.as_str(), code.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(database_error)?;
        let tag = match found {
            Some(id) => id,
            None => {
                let id = ids.next(conn)?;
                conn.execute("INSERT INTO tags(id,workspace_id,profile_id,code,label,created_at) VALUES(?,?,?,?,?,?)",params![id,workspace,profile,code,label,ids.time(conn)?]).map_err(database_error)?;
                id
            }
        };
        conn.execute(
            "INSERT OR IGNORE INTO transaction_tags(transaction_id,tag_id) VALUES(?,?)",
            [transaction, tag.as_str()],
        )
        .map_err(database_error)?;
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn apply(
    conn: &Connection,
    request: &Request,
    wallet: &crate::Wallet,
    rows: &[csv::Row],
    records: &[Record],
    ids: &mut Ids<'_>,
    column_map_json: Option<&str>,
    parsed: Option<&FileSnapshot>,
) -> Result<Py, AppError> {
    apply_records(
        conn,
        request,
        wallet,
        None,
        rows,
        records,
        ids,
        column_map_json,
        None,
        parsed.map(|snapshot| ParsedFile::Path(snapshot, None)),
        None,
        &mut vec![],
    )
}

#[derive(Clone, Copy)]
enum ParsedFile<'a> {
    Path(&'a FileSnapshot, Option<&'a [u8]>),
    Screened(&'a inbox::SelectedFile),
}

#[allow(clippy::too_many_arguments)]
fn apply_records(
    conn: &Connection,
    request: &Request,
    // The wallet the rows go to: the named one, or the one holding the
    // exchange account (`exchange_api::account_wallet`), which the caller
    // resolved under its write.
    wallet: &crate::Wallet,
    // A file import sent there, for the result's `merged_into` (an API
    // sync reports its own).
    merged: Option<&exchange_api::Merge>,
    rows: &[csv::Row],
    records: &[Record],
    ids: &mut Ids<'_>,
    // What the run records about how a ledger file was read
    // (`ledger::table::stored_plan`).
    column_map_json: Option<&str>,
    api_source: Option<&str>,
    parsed: Option<ParsedFile<'_>>,
    // Coverage includes rows reconciled before insertion.
    coverage: Option<(&RunCoverage, usize)>,
    // Out: the transaction each record is now (`Inserted::selected`).
    selected: &mut Vec<Option<Selected>>,
) -> Result<Py, AppError> {
    let profile = &request.profile_id;
    let (workspace, currency): (String, String) = conn
        .query_row(
            "SELECT workspace_id,fiat_currency FROM profiles WHERE id=?",
            [profile],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let (kind, configuration): (String, String) = conn
        .query_row(
            "SELECT kind,config_json FROM wallets WHERE id=?",
            [&wallet.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let configuration = serde_json::from_str(&configuration).unwrap_or(Json::Null);
    // Transaction histories and Kraken keep the complete cash leg (or TradesHistory
    // execution) in raw_json. Only a price in the book's currency is usable.
    // Leave foreign executions to the ordinary missing-price path. Never
    // relabel a USD amount as EUR or overwrite an existing local price.
    let mut local = std::borrow::Cow::Borrowed(records);
    if matches!(request.format, Format::Kraken | Format::History(_))
        || api_source.is_some_and(|s| s.starts_with("kraken:api:"))
    {
        for (index, record) in records.iter().enumerate() {
            if foreign_price(record, &currency) {
                let fields = &mut local.to_mut()[index].fields;
                for &key in PRICE {
                    fields.insert(key.into(), Sql::Null);
                }
                fields.insert("pricing_quality".into(), Sql::Text("missing".into()));
                fields.insert("fiat_currency".into(), Sql::Text(currency.clone()));
            }
        }
    }
    let records = local.as_ref();
    exchange_api::guard_file_wallet(request.format, &configuration)?;
    exchange_api::guard_sources(request.format, api_source, conn, &wallet.id, records)?;
    for r in records {
        let raw = serde_json::from_str(&string(&r.fields, "raw_json")).unwrap_or(Json::Null);
        network::guard_import(
            conn,
            profile,
            &kind,
            &configuration,
            &raw,
            &string(&r.fields, "asset"),
        )?;
    }
    let reconciliation = if request.format.evidence() {
        Some(
            records
                .iter()
                .map(|r| exchange::find_profile(conn, profile, r, Some(&wallet.id)))
                .collect::<Result<Vec<_>, _>>()?,
        )
    } else {
        None
    };
    exchange_api::before_insert(request.format, api_source, conn, &wallet.id, records)?;
    // A file is compared with earlier runs of its format; an API sync, whose
    // ids are the exchange's own, only with rows under the same id.
    let screen = changed::Screen {
        format: (api_source.is_none() && request.format != Format::Document)
            .then(|| request.format.name()),
        changed_rows: request.changed_rows,
        sync: api_source.is_some(),
    };
    let Inserted {
        imported,
        updated,
        unchanged,
        skipped,
        inserted_ids,
        selected: chosen,
        reset,
        corrections,
        changed: (reidentified, corrected),
        answered,
        elsewhere,
    } = insert_records(
        conn,
        (profile, &workspace, &currency),
        wallet,
        records,
        ids,
        false,
        Some(&screen),
        exchange_api::account(request.format, api_source),
    )?;
    let skipped = skipped + coverage.map_or(0, |(_, skipped)| skipped as i64);
    *selected = chosen;
    if !inserted_ids.is_empty() {
        kassiber_store::semantics::mark_unclassified_movements(conn, profile)
            .map_err(database_error)?;
    }
    if exchange_api::tags_same_second(request.format) {
        exchange_api::tag_same_second(conn, profile, &wallet.id, &inserted_ids, false, ids)?;
    }
    exchange_api::after_file_insert(request.format, conn, profile, &wallet.id, rows, ids)?;
    let invalidated = !imported.is_empty() || !updated.is_empty();
    if invalidated {
        invalidate_journals(conn, profile)?;
    }
    let format = request.format.name();
    let updated_count = updated.len() as i64;
    let mut result = vec![
        ("wallet", s(wallet.label.as_str())),
        (
            "source",
            s(match api_source {
                Some(source) => source.to_owned(),
                None if request.format == Format::Document => format.into(),
                None => format!("file:{format}"),
            }),
        ),
        ("imported", Py::from(imported.len() as i64)),
        ("skipped", Py::from(skipped)),
        ("unchanged", Py::from(unchanged)),
    ];
    // Every import that enriched rows says how many; the formats below name
    // the count in their own place.
    let names_updated_later = api_source.is_some()
        || request.format.evidence()
        || request.format.active()
        || request.format == Format::Document;
    if updated_count > 0 && !names_updated_later {
        result.push(("updated", Py::from(updated_count)));
    }
    result.extend([
        ("journal_invalidated", Py::Bool(invalidated)),
        ("inserted_records", Py::List(imported)),
        ("updated_records", Py::List(updated)),
    ]);
    if !corrections.is_empty() {
        result.push(("corrections_ignored", Py::List(corrections)));
    }
    if let Some(summary) = changed::summary(request.changed_rows, reidentified, corrected) {
        result.push(("changed_rows", summary));
    }
    if let Some(reset) = reset {
        result.push(("reset_decisions", reset));
    }
    if api_source.is_some() {
        if updated_count > 0 {
            result.push(("updated", Py::from(updated_count)));
        }
        if elsewhere > 0 {
            result.push(("already_in_other_wallets", Py::from(elsewhere)));
        }
        // An API sync records no import run, so its `skip` answers stand
        // until the user answers otherwise.
        for (owner, items) in &answered {
            changed::remember(conn, owner, items, None)?;
        }
        return Ok(dict(result));
    }
    if request.format == Format::Phoenix {
        phoenix::metadata(
            conn,
            (profile, &workspace),
            &wallet.id,
            rows,
            ids,
            &mut result,
            invalidated,
        )?;
    }
    if request.format == Format::River {
        river::metadata(
            conn,
            (profile, &workspace),
            &wallet.id,
            rows,
            ids,
            &mut result,
            invalidated,
        )?;
    }
    if let Some(reconciliation) = reconciliation {
        if updated_count > 0 {
            result.push(("updated", Py::from(updated_count)));
        }
        exchange::reconcile(
            conn,
            request,
            wallet,
            records,
            &reconciliation,
            ids,
            &mut result,
        )?;
    }
    if request.format.active() && updated_count > 0 {
        result.push(("updated", Py::from(updated_count)));
    }
    if request.format == Format::TwentyOne {
        exchange::clear_legacy_flags(conn, request, wallet, records, &mut result)?;
        // Reactivation changes journal inputs even without a pricing refresh.
        if !invalidated && result.iter().any(|(key, _)| *key == "reactivated") {
            invalidate_journals(conn, profile)?;
            result
                .iter_mut()
                .find(|(key, _)| *key == "journal_invalidated")
                .unwrap()
                .1 = Py::Bool(true);
        }
    }
    if request.format.migration() {
        tax_platform::reconcile(conn, request, wallet, ids, &mut result, invalidated)?;
    }
    if matches!(request.format, Format::BtcpayCsv | Format::BtcpayJson) {
        btcpay::metadata(
            conn,
            (profile, &workspace),
            &wallet.id,
            rows,
            ids,
            &mut result,
            invalidated,
        )?;
    }
    // Every successful file import records its run, including one that added
    // nothing: coverage reads what the file held (and that it was seen) from
    // it. Only a run that created rows has members to roll back.
    let batch = if !matches!(request.format, Format::Wasabi | Format::Document) {
        let batch = ids.next(conn)?;
        let snapshot = match parsed {
            Some(ParsedFile::Path(before, _)) => parsed_snapshot(&request.file, before)?,
            // Hash the same bytes as the provider reader. Reopening the path
            // here could leave the selected tree if a parent has changed.
            Some(ParsedFile::Screened(file)) => file.snapshot(),
            None => FileSnapshot::default(),
        };
        let run = match coverage {
            Some((original, _)) => RunCoverage {
                first_row_at: original.first_row_at.clone(),
                last_row_at: original.last_row_at.clone(),
                rows_read: original.rows_read,
                file_sha256: snapshot.sha256,
                file_size: snapshot.size,
            },
            None => RunCoverage::of(records, snapshot),
        };
        // Smart Import reports repeats separately in its plan. The saved
        // batch still accounts for every row in the original reading.
        let skipped = if matches!(parsed, Some(ParsedFile::Screened(_))) {
            skipped + (run.rows_read - records.len() as i64)
        } else {
            skipped
        };
        conn.execute("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,column_map_json,imported_at,rows_inserted,rows_updated,rows_skipped,first_row_at,last_row_at,rows_read,file_sha256,file_size) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",params![batch,workspace,profile,wallet.id,format,std::path::Path::new(&request.file).file_name().unwrap_or_default().to_string_lossy(),column_map_json,ids.time(conn)?,inserted_ids.len() as i64,if request.format.evidence() || request.format.active() { updated_count } else { 0 },skipped,run.first_row_at,run.last_row_at,run.rows_read,run.file_sha256,run.file_size]).map_err(database_error)?;
        if let Some(input) = parsed {
            evidence::archive(
                conn,
                request,
                input,
                &batch,
                run.file_sha256.as_deref(),
                selected,
            )?;
        }
        // Each row's place among the run's created rows is its source
        // position among same-time rows (`kassiber_store::transaction_order`).
        if !inserted_ids.is_empty() {
            let mut add = conn.prepare_cached(
                "INSERT OR IGNORE INTO import_batch_transactions(batch_id,transaction_id,source_position) VALUES(?,?,?)",
            ).map_err(database_error)?;
            for (position, id) in (1_i64..).zip(inserted_ids) {
                add.execute(params![batch, id, position])
                    .map_err(database_error)?;
            }
            if request.format == Format::LedgerLive {
                kassiber_store::semantics::mark_ledger_account_legs(conn, &batch)
                    .map_err(database_error)?;
            }
            result.push(("import_batch_id", s(batch.as_str())));
            Some(batch)
        } else {
            None
        }
    } else {
        None
    };
    // Only runs with rollback members bind answers to a batch.
    for (owner, items) in &answered {
        changed::remember(conn, owner, items, batch.as_deref())?;
    }
    if let Some(merge) = merged {
        result.push(("merged_into", merge.envelope()));
    }
    if elsewhere > 0 {
        result.push(("already_in_other_wallets", Py::from(elsewhere)));
    }
    if request.format.evidence() || request.format.active() {
        result.push((request.format.provider().2, Py::from(records.len() as i64)));
    }
    if request.format == Format::Document {
        if updated_count > 0 {
            result.push(("updated", Py::from(updated_count)));
        }
        return Ok(dict(result));
    }
    result.push(("input_format", s(format)));
    let path = kassiber_paths::abspath(std::path::Path::new(&request.file))
        .map_err(|e| AppError::new("internal_error", e.to_string()))?;
    result.push(("file", s(path.to_string_lossy().into_owned())));
    if request.format.active() {
        result.push(("mode", s("full")));
    }
    Ok(dict(result))
}
/// What an import run's file held, for source coverage
/// (docs/reference/imports.md#import-runs): the first and last time of its
/// dated rows, counting every row read including ones already present, how
/// many rows it read, and the file's SHA-256. Local reads only.
pub struct RunCoverage {
    pub first_row_at: Option<String>,
    pub last_row_at: Option<String>,
    pub rows_read: i64,
    pub file_sha256: Option<String>,
    pub file_size: Option<i64>,
}

impl RunCoverage {
    fn of(records: &[Record], snapshot: FileSnapshot) -> Self {
        Self::read(records.iter(), snapshot)
    }

    fn read<'a>(
        records: impl ExactSizeIterator<Item = &'a Record>,
        snapshot: FileSnapshot,
    ) -> Self {
        let rows_read = records.len() as i64;
        let mut dated: Vec<String> = records
            .map(|r| string(&r.fields, "occurred_at"))
            .filter(|at| !at.trim().is_empty() && at != "1970-01-01T00:00:00Z")
            .collect();
        dated.sort();
        Self {
            first_row_at: dated.first().cloned(),
            last_row_at: dated.last().cloned(),
            rows_read,
            file_sha256: snapshot.sha256,
            file_size: snapshot.size,
        }
    }
}

/// The most an import hashes for coverage; a larger file keeps its size only.
pub const SNAPSHOT_HASH_LIMIT: u64 = 256 * 1024 * 1024;

/// What an import records about its file: its size and, up to
/// [`SNAPSHOT_HASH_LIMIT`], its SHA-256. Only regular files count: an inline
/// payload, a symlink, a FIFO or a device yields nothing, without waiting on
/// it. Called during an explicit import only, never by a display read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileSnapshot {
    pub sha256: Option<String>,
    pub size: Option<i64>,
}

pub fn file_snapshot(file: &str) -> FileSnapshot {
    file_snapshot_bounded(file, SNAPSHOT_HASH_LIMIT)
}

/// The snapshot an import run records: `before`, taken before the file's rows
/// were read, once the file is confirmed unchanged. A file replaced or written
/// to while it was imported refuses the run (its savepoint rolls back), since
/// its rows and its hash would describe different contents.
pub(crate) fn parsed_snapshot(file: &str, before: &FileSnapshot) -> Result<FileSnapshot, AppError> {
    if file_snapshot(file) != *before {
        return Err(
            AppError::new("validation", "The file changed while it was being imported")
                .with_hint("Import it again once nothing is writing to it."),
        );
    }
    Ok(before.clone())
}

pub(crate) fn file_snapshot_bounded(file: &str, limit: u64) -> FileSnapshot {
    use std::io::Read;
    let nothing = FileSnapshot {
        sha256: None,
        size: None,
    };
    if file.starts_with("inline:") {
        return nothing;
    }
    if let Some(b) = kassiber_paths::upload::bytes(file) {
        return FileSnapshot {
            sha256: (b.len() as u64 <= limit).then(|| sha256_hex(&b)),
            size: Some(b.len() as i64),
        };
    }
    let Ok(handle) = kassiber_paths::open_regular_nofollow(std::path::Path::new(file)) else {
        return nothing;
    };
    let Ok(size) = handle.metadata().map(|meta| meta.len()) else {
        return nothing;
    };
    let recorded = i64::try_from(size).ok();
    if size > limit {
        return FileSnapshot {
            sha256: None,
            size: recorded,
        };
    }
    let mut hasher = Sha256::new();
    let mut reader = handle.take(limit + 1);
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut read_total: u64 = 0;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                read_total += count as u64;
                hasher.update(&buffer[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                return FileSnapshot {
                    sha256: None,
                    size: recorded,
                }
            }
        }
    }
    // The file grew past the limit while it was read: no hash.
    let sha256 = (read_total <= limit).then(|| {
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    });
    FileSnapshot {
        sha256,
        size: recorded,
    }
}

#[cfg(test)]
mod tests;

/// A sync route's rows for `import_records_into_wallet`, not a file import:
/// no import batch, no input format, and the source is the route's label.
pub(crate) struct RecordImport<'a> {
    pub profile_id: &'a str,
    pub wallet_id: &'a str,
    pub label: &'a str,
    pub match_existing_only: bool,
    pub report_updates: bool,
    pub btcpay: bool,
    /// `authoritative_settlement_ids`: LND payments whose live settlement
    /// timing may correct a previous import's date.
    pub settlement_ids: &'a [String],
}

/// `import_records_into_wallet(..., commit=False)`; the caller owns the
/// transaction.
pub(crate) fn import_records(
    conn: &Connection,
    spec: &RecordImport<'_>,
    rows: &[csv::Row],
) -> Result<Py, AppError> {
    let profile = spec.profile_id.to_owned();
    let (workspace, currency): (String, String) = conn
        .query_row(
            "SELECT workspace_id,fiat_currency FROM profiles WHERE id=?",
            [&profile],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let scoped: Option<(String, String, String)> = conn
        .query_row(
            "SELECT label,kind,config_json FROM wallets WHERE id=? AND profile_id=?",
            [spec.wallet_id, &profile],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((label, kind, configuration)) = scoped else {
        return Err(AppError::new(
            "not_found",
            "Import wallet does not belong to the selected book",
        ));
    };
    let wallet = crate::Wallet {
        id: spec.wallet_id.to_owned(),
        label,
        account_code: None,
    };
    let records = rows
        .iter()
        .map(|row| normalize_labeled(row, spec.label, false))
        .collect::<Result<Vec<_>, _>>()?;
    let configuration = serde_json::from_str(&configuration).unwrap_or(Json::Null);
    for r in &records {
        let raw = serde_json::from_str(&string(&r.fields, "raw_json")).unwrap_or(Json::Null);
        network::guard_import(
            conn,
            &profile,
            &kind,
            &configuration,
            &raw,
            &string(&r.fields, "asset"),
        )?;
    }
    let mut ids = Ids {
        identity: None,
        at: 0,
    };
    let inserted = insert_settled_records(
        conn,
        (&profile, &workspace, &currency),
        &wallet,
        &records,
        &mut ids,
        spec.match_existing_only,
        (kind == "lnd").then_some(spec.settlement_ids),
        None,
        None,
    )?;
    let invalidated = !inserted.imported.is_empty() || !inserted.updated.is_empty();
    if invalidated {
        invalidate_journals(conn, &profile)?;
    }
    let updated_count = inserted.updated.len() as i64;
    let mut result = vec![
        ("wallet", s(wallet.label.as_str())),
        ("source", s(spec.label)),
        ("imported", Py::from(inserted.imported.len() as i64)),
        ("skipped", Py::from(inserted.skipped)),
        ("unchanged", Py::from(inserted.unchanged)),
        ("journal_invalidated", Py::Bool(invalidated)),
        ("inserted_records", Py::List(inserted.imported)),
        ("updated_records", Py::List(inserted.updated)),
    ];
    if let Some(reset) = inserted.reset {
        result.push(("reset_decisions", reset));
    }
    if spec.report_updates && updated_count > 0 {
        result.push(("updated", Py::from(updated_count)));
    }
    if spec.btcpay {
        btcpay::metadata(
            conn,
            (&profile, &workspace),
            &wallet.id,
            rows,
            &mut ids,
            &mut result,
            invalidated,
        )?;
    }
    Ok(dict(result))
}

/// Bull Bitcoin wallet-history rows of `file`, before any network filter,
/// including the rows a wallet counts as skipped.
pub(crate) fn bull_wallet_rows(file: &str) -> Result<Vec<csv::Row>, AppError> {
    bull_wallet::parse_all(csv::load(file)?)
}

/// The rows an enriched wallet of `network` matches, Lightning rows included
/// (an observed lockup/claim proves the wallet), and those it skips.
pub(crate) fn bull_wallet_enrichment(
    rows: Vec<csv::Row>,
    network: &str,
) -> Result<bull_wallet::Routed, AppError> {
    bull_wallet::route(None, rows, Some(network))
}

/// `normalize_btcpay_record` over CSV-shaped Greenfield wallet rows.
pub(crate) fn btcpay_rows(rows: Vec<Py>) -> Result<Vec<csv::Row>, AppError> {
    rows.into_iter().map(btcpay::record).collect()
}

/// Plain record dicts (Python `ImportRow`s) a sync route built itself.
pub(crate) fn record_rows(rows: Vec<Py>) -> Vec<csv::Row> {
    rows.into_iter()
        .map(|row| csv::Row {
            data: generic_json::projection(&row),
            headers: vec![],
            rest: None,
            original: Some(row),
        })
        .collect()
}

/// A field of a record dict row.
pub(crate) fn row_field<'a>(row: &'a csv::Row, key: &str) -> &'a Py {
    static NULL: Py = Py::Null;
    row.original
        .as_ref()
        .and_then(|original| kassiber_envelope::get(original, key))
        .unwrap_or(&NULL)
}

/// `record["fee"] = msat_to_btc(...)`, keeping the projection in step.
pub(crate) fn set_row_fee(row: &mut csv::Row, fee: &str) {
    if let Some(original) = &mut row.original {
        kassiber_envelope::set(original, "fee", s(fee));
        row.data = generic_json::projection(original);
    }
}

/// `btc_to_msat`: half-up integral msat of a decimal BTC amount.
pub(crate) fn btc_to_msat(amount: &str) -> Result<i64, AppError> {
    msat(&dec(amount)?)
}

/// `str(msat_to_btc(value))`.
pub(crate) fn msat_to_btc(value: i64) -> String {
    dec(&value.to_string())
        .expect("integer decimal")
        .div(&dec("100000000000").expect("msat scale"), &CTX)
        .expect("msat division")
        .to_string()
}

/// `make_transaction_fingerprint` over already-rendered values.
pub(crate) fn fingerprint_parts(
    wallet: &str,
    external_id: &str,
    occurred_at: &str,
    direction: &str,
    asset: &str,
    amount: &str,
    fee: &str,
) -> String {
    let value = json!({"wallet_id":wallet,"external_id":external_id,"occurred_at":occurred_at,"direction":direction,"asset":asset,"amount":amount,"fee":fee});
    Sha256::digest(config::stored_json(&value).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `apply_btcpay_metadata` alone: notes and tags on matching rows, without
/// the import's journal invalidation.
pub(crate) fn btcpay_metadata(
    conn: &Connection,
    profile_id: &str,
    wallet_id: &str,
    rows: &[csv::Row],
) -> Result<Vec<(&'static str, Py)>, AppError> {
    let workspace: String = conn
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id=?",
            [profile_id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let mut ids = Ids {
        identity: None,
        at: 0,
    };
    let mut result = Vec::new();
    btcpay::metadata(
        conn,
        (profile_id, &workspace),
        wallet_id,
        rows,
        &mut ids,
        &mut result,
        true,
    )?;
    Ok(result)
}

/// The Bark sync's provenance on a Bark on-chain principal payload
/// (`generic_json::stamp_provenance` under the sync's label); any other
/// payload stays as it is. Rows the sync writes some other way (a payment
/// ledger switched to the Bark wallet) carry it like freshly synced ones.
pub(crate) fn bark_sync_raw(raw_json: &str) -> Result<String, AppError> {
    let raw: Json = serde_json::from_str(raw_json).unwrap_or(Json::Null);
    generic_json::stamp_provenance("btcpay-bark:", raw_json.to_owned(), raw).map(|(raw, _)| raw)
}
