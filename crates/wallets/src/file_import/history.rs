//! Static histories in Smart Import. Signatures select a reader, never a
//! guessed accounting action. Readers return gross receipts, net disposals
//! and separate fees for the common transaction and swap mapper.
use super::{
    assets, csv, exchange, river, table_match, tax_platform, AppError, Format, Json, PriceNumber,
};
use kassiber_pytext::zone::Zone;
use serde_json::json;
use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, BTreeSet};

mod context;
pub(super) use context::prepare;
mod legacy;
mod movements;
mod paired;
mod statements;
#[cfg(test)]
mod tests;
mod trades;
mod validation;

type NormalizeHeader = fn(&mut [String]) -> Checked<()>;
type Prepare = fn(&str, &mut [Vec<String>]) -> Checked<()>;
type Check = fn(&Input<'_>, &Event) -> Checked<()>;

/// A history reader owns its layout, file context and execution checks.
/// All readers hand the same gross legs to the common accounting mapper.
struct Provider {
    label: &'static str,
    signatures: super::signatures::Layouts,
    decode: fn(&Input<'_>) -> Checked<Event>,
    check: Option<Check>,
    prepare: Option<Prepare>,
    // Some reports define a status column with a specialized meaning.
    owns_status: fn(&[String]) -> bool,
    // A receiving wallet does not pay the sending wallet’s network fee.
    sender_pays: bool,
    // A more specific schema may include all of River’s generic headings.
    specializes_river: bool,
    exclude_column: Option<&'static str>,
    normalize_unnamed: Option<NormalizeHeader>,
}
impl Provider {
    const fn new(
        label: &'static str,
        signatures: super::signatures::Layouts,
        decode: fn(&Input<'_>) -> Checked<Event>,
    ) -> Self {
        Self {
            label,
            signatures,
            decode,
            check: None,
            prepare: None,
            owns_status: |_| false,
            sender_pays: false,
            specializes_river: false,
            exclude_column: None,
            normalize_unnamed: None,
        }
    }
}
macro_rules! histories {
    ($($source:ident => $module:ident,)+) => {
        $(mod $module;)+
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Source { $($source,)+ }
        impl Source {
            fn provider(self) -> &'static Provider {
                match self { $(Self::$source => &$module::PROVIDER,)+ }
            }
            pub(super) fn name(self) -> &'static str {
                match self { $(Self::$source => concat!("history_", stringify!($module)),)+ }
            }
        }
        const SOURCES: &[Source] = &[$(Source::$source,)+];
        pub(super) fn by_name(name: &str) -> Option<Source> {
            match name { $(concat!("history_", stringify!($module)) => Some(Source::$source),)+ _ => None }
        }
    };
}

histories! {
    Accointing => accointing,
    AdaLite => adalite,
    Aptoscan => aptoscan,
    BinanceUS => binance_us,
    BitcoinTaxes => bitcointaxes,
    Bittrex => bittrex,
    Bittylicious => bittylicious,
    BittyTax => bittytax,
    Blockchain => blockchain,
    BlockchainExchange => blockchainexc,
    Blockchair => blockchair,
    BlockFi => blockfi,
    Blockscout => blockscout,
    BloFin => blofin,
    BnkToTheFuture => bnktothefuture,
    Bybit => bybit,
    CashApp => cashapp,
    Celsius => celsius,
    Cex => cexio,
    Changelly => changelly,
    ChangeTip => changetip,
    Circle => circle,
    Coinbase => coinbase,
    CoinbasePrime => coinbaseprime,
    CoinbasePro => coinbasepro,
    CoinCorner => coincorner,
    Coinfloor => coinfloor,
    CoinList => coinlist,
    Coinmetro => coinmetro,
    Coinomi => coinomi,
    CoinTracker => cointracker,
    CryptoCom => cryptocom,
    Cryptopia => cryptopia,
    Cryptsy => cryptsy,
    DefiTaxes => defitaxes,
    Deribit => deribit,
    EasyCrypto => easycrypto,
    Electrum => electrum,
    Eternl => eternl,
    Etherscan => etherscan,
    Exodus => exodus,
    FatStx => fatstx,
    Ftx => ftx,
    GateHub => gatehub,
    GateIo => gateio,
    Gemini => gemini,
    Gravity => gravity,
    HandCash => handcash,
    Helium => helium,
    HitBtc => hitbtc,
    Hotbit => hotbit,
    Kinesis => kinesis,
    Koinly => koinly,
    KuCoin => kucoin,
    LBank => lbank,
    Liquid => liquid,
    Mercatox => mercatox,
    Mexc => mexc,
    MyMonero => mymonero,
    Nault => nault,
    Neon => neonwallet,
    Nexo => nexo,
    Okx => okx,
    Paxful => paxful,
    PayPal => paypal,
    Poloniex => poloniex,
    QTrade => qtrade,
    QtWallet => qtwallet,
    Revolut => revolut,
    Robinhood => robinhood,
    Sfox => sfox,
    Snowtrace => snowtrace,
    StakeTax => staketax,
    Subscan => subscan,
    SwissBorg => swissborg,
    TradeOgre => tradeogre,
    TradeSatoshi => tradesatoshi,
    Trezor => trezor,
    TrezorSuite => trezorsuite,
    Uphold => uphold,
    Volt => volt,
    Voyager => voyager,
    WhiteBit => whitebit,
    Wirex => wirex,
    Yoroi => yoroi,
    Zelcore => zelcore,
    Zerion => zerion,
}

impl Source {
    pub(super) fn filename_account(self) -> bool {
        matches!(self, Self::ChangeTip | Self::Subscan | Self::Aptoscan)
    }

    fn has_wallet_key(self) -> bool {
        self.filename_account()
            || matches!(
                self,
                Self::Koinly
                    | Self::Coinomi
                    | Self::CoinTracker
                    | Self::Helium
                    | Self::StakeTax
                    | Self::Blockchair
            )
    }

    pub(super) fn uses_filename(self) -> bool {
        self.provider().prepare.is_some()
    }

    pub(super) fn label(self) -> &'static str {
        self.provider().label
    }
    pub(super) fn allows_unnamed(self) -> bool {
        self.provider().normalize_unnamed.is_some()
    }
    fn decode(self, input: &Input<'_>) -> Checked<Event> {
        let provider = self.provider();
        let mut event = (provider.decode)(input)?;
        if self.filename_account() {
            // prepare verified that exactly this endpoint matches the reporting account.
            let side = if event.kind == "deposit" {
                "to"
            } else {
                "from"
            };
            event.venue = account_key(input.get(side))?;
        }
        if let Some(check) = provider.check {
            check(input, &event)?;
        }
        if provider.sender_pays && event.kind == "deposit" {
            event.fee = None;
        }
        Ok(event)
    }
}
pub(super) fn signatures() -> impl Iterator<Item = (Format, &'static [&'static str])> {
    SOURCES.iter().flat_map(|&source| {
        source
            .provider()
            .signatures
            .iter()
            .map(move |&cols| (Format::History(source), cols))
    })
}
pub(super) fn accepts(format: Format, names: &BTreeSet<String>) -> bool {
    match format {
        Format::History(source) => source
            .provider()
            .exclude_column
            .is_none_or(|key| !names.contains(key)),
        Format::River => !SOURCES
            .iter()
            .map(|s| s.provider())
            .filter(|p| p.specializes_river)
            .any(|p| {
                p.signatures
                    .iter()
                    .any(|cols| cols.iter().all(|&key| names.contains(key)))
            }),
        _ => true,
    }
}

type Checked<T> = Result<T, &'static str>;
const AMOUNT: &str = "invalid amount or currency";
const KIND: &str = "unsupported transaction type or direction";
const STATUS: &str = "unconfirmed transaction status";
const FEE: &str = "invalid fee";
const DATE: &str = "invalid date";
const ACCOUNT: &str = "missing or conflicting wallet for this transaction";

// Keep private wallet labels out of the normalized rows. Only the
// account digest participates in identity and source-row matching.
fn account_key(name: &str) -> Checked<String> {
    if name.is_empty() {
        return Err(ACCOUNT);
    }
    Ok(tax_platform::sha256(name))
}

const ZONE: &str = "choose_timezone";
pub(super) const OFFSET: &str = "_kassiber_local_offset";

/// Resolve at most once per file, only for rows that actually use a wall clock.
#[derive(Default)]
pub(super) struct Clock {
    choice: Option<String>,
    zone: OnceCell<Option<Box<Zone>>>,
}

impl Clock {
    pub(super) fn new(choice: Option<&str>) -> Self {
        Self {
            choice: choice.map(str::to_owned),
            ..Self::default()
        }
    }

    pub(super) fn name(&self) -> Option<String> {
        self.zone.get()?.as_ref().map(|zone| zone.key.clone())
    }

    fn zone(&self) -> Checked<&Zone> {
        self.zone
            .get_or_init(|| super::bisq::history_zone(self.choice.as_deref()).map(Box::new))
            .as_deref()
            .ok_or(ZONE)
    }
}

struct Input<'a> {
    cells: BTreeMap<String, &'a str>,
    clock: &'a Clock,
    offset: Cell<Option<i64>>,
}
impl<'a> Input<'a> {
    fn get(&self, name: &str) -> &'a str {
        self.cells.get(name).copied().unwrap_or("")
    }
    fn has(&self, name: &str) -> bool {
        self.cells.contains_key(name)
    }
    fn key(&self, name: &str) -> String {
        river::column(self.get(name))
    }
    fn check(&self, name: &str, allowed: &[&str]) -> Checked<()> {
        allowed
            .contains(&self.key(name).as_str())
            .then_some(())
            .ok_or(STATUS)
    }
    fn leg(&self, amount: &str, code: &str) -> Checked<Option<Leg>> {
        leg(self.get(amount), self.get(code))
    }
    // Explicit buy and sell columns give the direction themselves.
    // Check their signs before leg() takes the magnitude.
    fn unsigned_leg(&self, amount: &str, code: &str) -> Checked<Option<Leg>> {
        leg(unsigned(self.get(amount))?, self.get(code))
    }
    fn fee(&self, amount: &str, code: &str) -> Checked<Option<Leg>> {
        fee(self.get(amount), self.get(code))
    }
}

#[derive(Clone)]
struct Leg {
    qty: String,
    asset: String,
}
fn decimal(raw: &str) -> Checked<PriceNumber> {
    // All supported files specify decimal points. Never infer grouping.
    if raw.len() > 80 || raw.bytes().filter(u8::is_ascii_digit).count() > 28 {
        return Err(AMOUNT);
    }
    if raw == "+" || raw.starts_with("+-") {
        return Err(AMOUNT);
    }
    let raw = raw.strip_prefix('+').unwrap_or(raw);
    if let Some((mantissa, exponent)) = raw.split_once(['e', 'E']) {
        // Excel commonly writes a small amount as 1E-11. Bound the
        // exponent before rendering fixed-point fields, never use f64.
        if !matches!(exponent.parse::<i32>(), Ok(-40..=40)) || exchange::plain(mantissa).is_none() {
            return Err(AMOUNT);
        }
        return PriceNumber::parse(raw).map_err(|_| AMOUNT);
    }
    exchange::plain(raw).ok_or(AMOUNT)
}
fn leg(raw: &str, code: &str) -> Checked<Option<Leg>> {
    if raw.is_empty() && code.is_empty() {
        return Ok(None);
    }
    let n = decimal(raw)?;
    if !river::truth(&n) {
        return Ok(None);
    }
    let asset = code.to_ascii_uppercase();
    let PriceNumber::Finite(ref value) = n else {
        return Err(AMOUNT);
    };
    match tax_platform::ticker(&asset) {
        tax_platform::Ticker::Unsupported => return Err(AMOUNT),
        tax_platform::Ticker::Fiat => {}
        _ => {
            assets::exact_units(&asset, "amount", value).map_err(|_| AMOUNT)?;
        }
    }
    Ok(Some(Leg {
        qty: value.copy_abs().to_fixed_string().map_err(|_| AMOUNT)?,
        asset,
    }))
}
fn fee(raw: &str, code: &str) -> Checked<Option<Leg>> {
    if raw.is_empty() && code.is_empty() {
        return Ok(None);
    }
    if raw.starts_with('-') {
        return Err(FEE);
    }
    leg(raw, code).map_err(|_| FEE)
}
// Some files report the entire wallet debit, fee included.
fn principal(amount: Option<Leg>, charge: &Option<Leg>) -> Checked<Option<Leg>> {
    let Some(mut debit) = amount else {
        return Err(AMOUNT);
    };
    if let Some(cost) = charge {
        if debit.asset == cost.asset {
            let principal = river::arithmetic(&decimal(&debit.qty)?, &decimal(&cost.qty)?, '-')
                .map_err(|_| FEE)?;
            let PriceNumber::Finite(principal) = principal else {
                return Err(FEE);
            };
            if !principal.is_positive() {
                return Err(FEE);
            }
            debit.qty = principal.to_fixed_string().map_err(|_| FEE)?;
        }
    }
    Ok(Some(debit))
}
fn cost(raw: &str, code: &str) -> Checked<Option<Leg>> {
    if raw.is_empty() {
        return Ok(None);
    }
    fee(raw, code)
}
fn unsigned(raw: &str) -> Checked<&str> {
    if raw.starts_with('-') {
        return Err(AMOUNT);
    }
    Ok(raw)
}
fn explicit_zone(raw: &str) -> bool {
    raw.ends_with(" UTC") || raw.get(10..).is_some_and(|s| s.contains(['Z', '+', '-']))
}

impl Input<'_> {
    fn local_time(&self, raw: &str) -> Checked<String> {
        if raw.len() <= 10 || explicit_zone(raw) {
            return date(raw);
        }
        let raw = raw.replacen('T', " ", 1);
        let raw = super::bisq::when(&raw).ok_or(DATE)?;
        let (at, offset) = super::bisq::history_time(self.clock.zone()?, &raw).ok_or(ZONE)?;
        self.offset.set(Some(offset));
        Ok(at)
    }
}
fn date(raw: &str) -> Checked<String> {
    let raw = raw.strip_suffix(" UTC").unwrap_or(raw);
    let mut stamp = crate::time::table_date(raw);
    if stamp.len() > 16
        && stamp.as_bytes()[stamp.len() - 6] == b' '
        && matches!(stamp.as_bytes()[stamp.len() - 5], b'+' | b'-')
    {
        stamp.remove(stamp.len() - 6);
    }
    let at = crate::time::timestamp(&stamp).map_err(|_| DATE)?;
    crate::time::check_crypto_epoch(&at, "date").map_err(|_| DATE)?;
    Ok(at)
}
fn epoch(raw: &str) -> Checked<String> {
    if raw.len() != 10 || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return Err(DATE);
    }
    let stamp = crate::time::from_unix(&raw.parse().map_err(|_| DATE)?).ok_or(DATE)?;
    date(&stamp)
}

struct Event {
    kind: &'static str,
    at: String,
    incoming: Option<Leg>,
    outgoing: Option<Leg>,
    fee: Option<Leg>,
    id: String,
    venue: String,
}
impl Event {
    fn new(
        kind: &'static str,
        at: &str,
        incoming: Option<Leg>,
        outgoing: Option<Leg>,
        fee: Option<Leg>,
    ) -> Checked<Self> {
        match (kind, &incoming, &outgoing) {
            ("trade", Some(a), Some(b)) if a.asset != b.asset => {}
            ("withdrawal" | "spend" | "gift" | "lost" | "stolen" | "donation", None, Some(_)) => {}
            (
                "deposit" | "interest income" | "income" | "staking" | "mining" | "airdrop"
                | "gift / tip" | "fork",
                Some(_),
                None,
            ) => {}
            _ => return Err(KIND),
        }
        Ok(Self {
            kind,
            at: date(at)?,
            incoming,
            outgoing,
            fee,
            id: String::new(),
            venue: String::new(),
        })
    }
    fn reference(mut self, id: &str) -> Self {
        self.id = id.to_owned();
        self
    }
    fn venue(mut self, name: &str) -> Self {
        self.venue = name.to_owned();
        self
    }
    fn row(self, source: Source) -> csv::Row {
        let cells = |leg: Option<Leg>| leg.map(|l| (l.qty, l.asset)).unwrap_or_default();
        let (buy, into) = cells(self.incoming);
        let (sell, from) = cells(self.outgoing);
        let (fee, unit) = cells(self.fee);
        let venue = if self.venue.is_empty() {
            source.label()
        } else {
            &self.venue
        };
        let data = json!({"Type":self.kind,"Date":self.at,"Buy Amount":buy,"Buy Currency":into,
            "Sell Amount":sell,"Sell Currency":from,"Fee":fee,"Fee Currency":unit,
            "Exchange":venue,"Tx-ID":self.id});
        csv::Row {
            headers: data.as_object().unwrap().keys().cloned().collect(),
            data,
            rest: None,
            original: None,
        }
    }
}

pub(super) fn parse(
    source: Source,
    rows: Vec<csv::Row>,
    target: Option<tax_platform::Target<'_>>,
    clock: &Clock,
) -> Result<(Vec<csv::Row>, assets::Tally), AppError> {
    let owned: &[&str] = if rows
        .first()
        .is_some_and(|row| (source.provider().owns_status)(&row.headers))
    {
        &["status"]
    } else {
        &[]
    };
    super::settlement::check(&rows, owned)?;
    let mut events = Vec::with_capacity(rows.len());
    let mut referenced = BTreeSet::new();
    let mut reference_scopes = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let input = Input {
            clock,
            offset: Cell::new(None),
            cells: row
                .headers
                .iter()
                .map(|name| {
                    (
                        river::column(name),
                        row.data[name].as_str().unwrap_or_default().trim(),
                    )
                })
                .collect(),
        };
        let event = source.decode(&input).map_err(|issue| {
            AppError::new(
                if issue == ZONE { ZONE } else { "validation" },
                format!("{} row {}: {issue}", source.label(), i + 1),
            )
        })?;
        // An id-less export can contain two identical purchases. A
        // repeated explicit reference instead needs disambiguation before
        // it can produce a second purchase, even when the totals disagree.
        let order = source == Source::Poloniex && event.kind == "trade";
        if (source == Source::Helium && helium::mixed_payees(&input, &mut reference_scopes))
            || (source == Source::Gemini && gemini::mixed_outputs(&input, &mut reference_scopes))
            || (!order
                && !event.id.is_empty()
                && !referenced.insert((event.venue.clone(), event.id.clone())))
        {
            return Err(AppError::new(
                "validation",
                format!("{} row {}: repeated transaction id", source.label(), i + 1),
            ));
        }
        let mut row = event.row(source);
        // Keep the offset of this particular instant for highlighting the
        // original row even on another computer or after a zone change.
        if let Some(offset) = input.offset.get() {
            row.headers.push(OFFSET.to_owned());
            row.data[OFFSET] = json!(offset);
        }
        events.push(row);
    }
    let Some(first) = events.first() else {
        return Ok(Default::default());
    };
    tax_platform::parse_table(
        (first.headers.clone(), events),
        Format::History(source),
        target,
    )
}

// Keep the exact canonical legs as evidence (never user-defined field
// names, wallet addresses or raw report payloads). Each leg gets a separate
// table mark, including the third-currency fee of a swap.
pub(super) fn identify(
    source: Source,
    row: &mut csv::Row,
    counts: &mut BTreeMap<String, usize>,
) -> Result<(), AppError> {
    let data = &mut row.data;
    let mut evidence: Json = serde_json::from_str(data["raw_json"].as_str().unwrap_or_default())
        .map_err(|_| AppError::new("internal_error", "Invalid history evidence"))?;
    let role = json!([
        source.name(),
        data["asset"],
        data["direction"],
        data["kind"]
    ]);
    // The local offset is display metadata. It must not change existing row IDs.
    let offset = evidence.as_object_mut().and_then(|row| row.remove(OFFSET));
    let mark = tax_platform::sha256(&json!([role, evidence]).to_string());
    if let Some(offset) = offset {
        evidence[OFFSET] = offset;
    }
    evidence[table_match::SOURCE_ROW] = json!(&mark[..32]);
    data["raw_json"] = json!(evidence.to_string());
    // A reference used for cross-file matching must distinguish fills of
    // one order. The original order number stays in the source evidence.
    let order = source == Source::Poloniex && evidence["Type"] == "trade";
    if order {
        data["pricing_external_ref"] = json!(format!("fill:{mark}"));
    }
    if source.has_wallet_key() {
        data["counterparty"] = json!(source.label());
        if data["pricing_provider"].is_string() {
            data["pricing_provider"] = json!(source.label());
        }
    }
    data["fiat_rate"] = Json::Null;
    if data.get("swap_ref").is_none() {
        let id = data["txid"].as_str().unwrap_or_default();
        // A Poloniex order can have many fills. Its number distinguishes
        // orders within the mark, but does not identify a fill on its own.
        let (stable, count) = if id.is_empty() || order {
            let count = counts.entry(mark.clone()).or_default();
            *count += 1;
            (mark, *count)
        } else {
            // parse rejects repeated account references. Keep the existing
            // :1 spelling independently of a partial export's row order.
            let stable = tax_platform::sha256(&json!([role, evidence["Exchange"], id]).to_string());
            (stable, 1)
        };
        data["txid"] = json!(format!("{}:{stable}:{count}", source.name()));
    }
    Ok(())
}

/// Only compare references in the same provider's namespace. A later
/// valuation can replace pricing_external_ref without changing the export.
pub(super) struct Reference {
    source: Source,
    id: String,
    output: Option<u32>,
}

fn gemini_output(id: &str) -> (&str, Option<u32>) {
    id.rsplit_once(':')
        .and_then(|(hash, index)| Some((hash, Some(index.parse::<u32>().ok()?))))
        .unwrap_or((id, None))
}

/// Read the original Gemini credit even after a manual classification or valuation.
pub(super) fn gemini_credit(fields: &super::Fields) -> Option<(String, String, bool)> {
    let raw: Json = serde_json::from_str(&super::string(fields, "raw_json")).ok()?;
    let (hash, output) = gemini_output(raw["Tx-ID"].as_str()?.trim());
    if raw["Type"] != "deposit" || hash.is_empty() {
        return None;
    }
    Some((
        super::string(fields, "asset"),
        hash.to_owned(),
        output.is_some(),
    ))
}

impl Reference {
    pub(super) fn of(fields: &super::Fields) -> Option<Self> {
        let external = super::string(fields, "external_id");
        let (prefix, _) = external.split_once(':')?;
        let source = by_name(prefix.trim_end_matches("-swap"))?;
        let raw: Json = serde_json::from_str(&super::string(fields, "raw_json")).ok()?;
        let id = raw["Tx-ID"].as_str()?.trim();
        // A bare Gemini credit can be any output of the same transaction.
        // Only two explicit indices can distinguish credits under one hash.
        let (id, output) = if source == Source::Gemini && raw["Type"] == "deposit" {
            gemini_output(id)
        } else {
            (id, None)
        };
        (!id.is_empty()).then(|| Self {
            source,
            id: id.to_owned(),
            output,
        })
    }

    pub(super) fn distinct(a: Option<&Self>, b: Option<&Self>) -> bool {
        a.zip(b).is_some_and(|(a, b)| {
            a.source == b.source
                && (a.id != b.id || a.output.zip(b.output).is_some_and(|(x, y)| x != y))
        })
    }
}

/// Only an explicit account in the original statement distinguishes
/// venues. The book's editable counterparty is not evidence of this.
#[derive(Clone)]
pub(super) struct HistoryVenue(Source, String);

impl HistoryVenue {
    pub(super) fn of(fields: &super::Fields) -> Option<Self> {
        let id = super::string(fields, "external_id");
        let (prefix, _) = id.split_once(':')?;
        let source = by_name(prefix.trim_end_matches("-swap"))?;
        if !source.has_wallet_key()
            && source != Source::BittyTax
            && !matches!(super::string(fields, "kind").as_str(), "swap" | "fee")
        {
            return None;
        }
        let raw: Json = serde_json::from_str(&super::string(fields, "raw_json")).ok()?;
        let account = raw["Exchange"].as_str()?.trim();
        (!account.is_empty() && account != source.label()).then(|| Self(source, account.to_owned()))
    }

    pub(super) fn distinct(a: Option<&Self>, b: Option<&Self>) -> bool {
        a.zip(b).is_some_and(|(a, b)| a.0 == b.0 && a.1 != b.1)
    }
}

/// Compare a screened history record with its normalized legs. This is also
/// valid for old imports without an independent transaction reference.
pub(super) fn same_event(
    source: Source,
    header: &[String],
    cells: &[String],
    facts: &Json,
) -> bool {
    let clock = Clock::default();
    if let Some(offset) = facts[OFFSET]
        .as_i64()
        .filter(|s| (-86400..86400).contains(s))
    {
        let _ = clock
            .zone
            .set(Some(Box::new(Zone::pinned("export", offset, &[], None))));
    }
    let input = Input {
        clock: &clock,
        offset: Cell::new(None),
        cells: header
            .iter()
            .zip(cells)
            .map(|(h, c)| (river::column(h), c.trim()))
            .collect(),
    };
    let Ok(event) = source.decode(&input) else {
        return false;
    };
    let expected = event.row(source).data;
    expected
        .as_object()
        .is_some_and(|fields| fields.iter().all(|(k, v)| facts[k] == *v))
}
