//! Bitpanda's transaction history CSV (Account → Transaction history →
//! Export), an active custodial ledger. Bitpanda does not document the file,
//! so it is read strictly: docs/reference/bitpanda.md#csv-export records the
//! layout, the evidence for each reading and every refusal. No sample shows
//! whether its `Transaction ID`s are the API's, so its records have ids of
//! their own (`bitpanda:csv:<id>`) and a wallet takes one source only.
use super::*;
use crate::file_import::UNCLASSIFIED_MOVEMENT_KIND;
use assets::Scope;

const COLUMNS: [&str; 11] = [
    "Transaction ID",
    "Timestamp",
    "Transaction Type",
    "In/Out",
    "Amount Fiat",
    "Fiat",
    "Amount Asset",
    "Asset",
    "Asset class",
    "Fee",
    "Fee asset",
];
/// Lines above the header that name the account's owner.
const PREAMBLE: usize = 20;
/// The rows of one swap, or of one move into staking, are written at once:
/// samples show them in the same second or the next.
const TOGETHER_US: i64 = 2_000_000;
const EXPORT: &str = "In Bitpanda, open Account → Transaction history → Export → Transaction history, and import that file unchanged.";
const RECORD: &str = "Check this row in Bitpanda and record it yourself with the generic CSV/JSON import; nothing was imported.";

/// The export from its header on. The lines above it hold the owner's name,
/// birth date and email address. Exclude them from the transaction data
/// and preview. An encrypted original preserves the complete export.
pub(in crate::file_import) fn table(text: &str) -> Option<&str> {
    let mut start = 0;
    for line in text.split_inclusive('\n').take(PREAMBLE + 1) {
        let cells = line.trim_start_matches('\u{feff}');
        let mut names = cells
            .split([',', ';'])
            .map(|name| name.trim().trim_matches('"'));
        if names.next() == Some(COLUMNS[0]) && names.next() == Some(COLUMNS[1]) {
            return Some(&text[start + line.len() - cells.len()..]);
        }
        start += line.len();
    }
    None
}

/// The field delimiter of [`table`]: both are in use.
pub(in crate::file_import) fn delimiter(table: &str) -> char {
    match table.lines().next() {
        Some(header) if header.contains(';') => ';',
        _ => ',',
    }
}

/// One row; its amounts are read once the wallet's scope keeps it.
struct Line {
    id: String,
    /// Microseconds since 0001-01-01 UTC.
    at: i64,
    /// `Transaction Type`, lowercased, without spaces (`transfer(stake)`).
    kind: String,
    asset: String,
    class: Class,
    raw: Json,
}

impl Line {
    fn read(columns: &exchange::Columns) -> Result<Self, AppError> {
        let raw = columns.json();
        let id = cell(&raw, "Transaction ID").ok_or_else(|| {
            AppError::new(
                "validation",
                "Bitpanda CSV has a row without a Transaction ID",
            )
            .with_hint(EXPORT)
        })?;
        let bad = |what: &str| {
            AppError::new("validation", format!("Bitpanda CSV row '{id}' has {what}"))
                .with_hint(EXPORT)
        };
        let at = cell(&raw, "Timestamp")
            .and_then(|time| credited(&s(time)))
            .ok_or_else(|| bad("a Timestamp without a readable date, time and offset"))?;
        let kind = cell(&raw, "Transaction Type").ok_or_else(|| bad("no Transaction Type"))?;
        let asset = asset_code(&cell(&raw, "Asset").ok_or_else(|| bad("no Asset"))?);
        let label = cell(&raw, "Asset class").ok_or_else(|| bad("no Asset class"))?;
        Ok(Self {
            at,
            kind: kassiber_pytext::lower(&kind).replace(' ', ""),
            class: class(&asset, &label),
            asset,
            id,
            raw,
        })
    }

    fn cell(&self, name: &str) -> Option<String> {
        cell(&self.raw, name)
    }

    fn refuse(&self, reason: impl std::fmt::Display, hint: &str) -> AppError {
        let time = self.cell("Timestamp").unwrap_or_default();
        let kind: String = self.kind.chars().take(40).collect();
        AppError::new(
            "validation",
            format!(
                "Bitpanda CSV row '{}' ({time} {kind} {}) {reason}",
                self.id, self.asset
            ),
        )
        .with_hint(hint.to_owned())
    }

    fn coin(&self) -> bool {
        matches!(self.class, Class::Bitcoin | Class::Crypto)
    }

    fn stake(&self) -> bool {
        matches!(self.kind.as_str(), "transfer(stake)" | "transfer(unstake)")
    }

    /// `In/Out`: the cash's way for a buy or sell, the asset's otherwise.
    fn incoming(&self) -> Option<bool> {
        match kassiber_pytext::lower(&self.cell("In/Out")?).as_str() {
            "incoming" => Some(true),
            "outgoing" => Some(false),
            _ => None,
        }
    }

    fn unsigned(&self, name: &str) -> Option<Decimal> {
        strict_decimal(&self.cell(name)?, false)
    }

    /// The asset's own amount, exactly as the book can store it.
    fn quantity(&self) -> Result<Decimal, AppError> {
        self.unsigned("Amount Asset")
            .filter(|amount| {
                !amount.is_zero() && (self.class != Class::Bitcoin || exact_msat(amount).is_some())
            })
            .ok_or_else(|| {
                self.refuse(
                    "has an Amount Asset that is not an exact positive amount",
                    EXPORT,
                )
            })
    }

    /// The stated fee and its asset; `None` for an empty (`-`) one.
    fn fee(&self) -> Result<Option<(Decimal, String)>, AppError> {
        if self.cell("Fee").is_none() {
            return Ok(None);
        }
        let fee = self
            .unsigned("Fee")
            .ok_or_else(|| self.refuse("has a Fee that is not a plain decimal", EXPORT))?;
        let asset = self.cell("Fee asset").unwrap_or_default();
        Ok(Some((fee, asset_code(&asset))))
    }

    /// Refuses a fee on a row whose fee no sample shows how to read.
    fn no_fee(&self) -> Result<(), AppError> {
        match self.fee()? {
            Some((fee, asset)) if !fee.is_zero() => Err(self.refuse(
                format!("charges a fee of {fee} {asset}, and the export does not say whether its amounts include it"),
                RECORD,
            )),
            _ => Ok(()),
        }
    }

    /// The cash a buy or sell exchanged: the exact execution value.
    fn cash(&self) -> Option<(Decimal, String)> {
        let currency = asset_code(&self.cell("Fiat")?);
        let cash = self.unsigned("Amount Fiat")?;
        (!cash.is_zero() && is_fiat(&currency)).then_some((cash, currency))
    }

    /// One buy or sell, or one leg of a swap, priced at its cash.
    fn trade(&self, kind: Kind, reference: &str) -> Result<Event, AppError> {
        let buy = self.kind == "buy";
        if self.incoming() != Some(!buy) {
            return Err(self.refuse("has an In/Out that contradicts its type", RECORD));
        }
        self.no_fee()?;
        if let Some(tax) = self.cell("Tax Fiat") {
            if strict_decimal(&tax, true).is_none_or(|tax| !tax.is_zero()) {
                return Err(self.refuse(
                    format!("withholds tax ({tax}), and the export does not say whether its cash amount is before or after tax"),
                    RECORD,
                ));
            }
        }
        let (cash, fiat_currency) = self.cash().ok_or_else(|| {
            self.refuse("has no cash amount in a currency Kassiber prices", RECORD)
        })?;
        let pricing = Pricing {
            fiat_currency,
            fiat_value: PriceNumber::Finite(cash),
            fiat_rate: None,
            method: "bitpanda_csv",
            external_ref: reference.into(),
        };
        self.event(kind, buy, self.quantity()?, Some(pricing))
    }

    fn event(
        &self,
        kind: Kind,
        inbound: bool,
        amount: Decimal,
        pricing: Option<Pricing>,
    ) -> Result<Event, AppError> {
        Ok(Event {
            occurred_at: Some(occurred_at(self.at)?),
            pricing,
            description: Some(format!("Bitpanda {}", self.kind).into()),
            raw: kassiber_pytext::loads(&self.raw.to_string())
                .map_err(|_| AppError::new("internal_error", "Bitpanda CSV row"))?,
            ..Event::one(
                format!("bitpanda:csv:{}", self.id).into(),
                kind,
                inbound,
                self.asset.clone(),
                PriceNumber::Finite(amount),
            )
        })
    }
}

/// A cell's text; Bitpanda writes `-` for an empty one.
fn cell(raw: &Json, name: &str) -> Option<String> {
    let text = kassiber_pytext::strip(raw.get(name)?.as_str()?);
    (!text.is_empty() && text != "-").then(|| text.to_owned())
}

/// `Asset class` says what is no coin (metals, stocks, ETFs, indices). Old
/// exports label some coins `Fiat`, so there the code decides. Bitpanda's
/// Cash Plus funds (`BCPEUR`) are labelled `Cryptocurrency` and are no coin.
fn class(asset: &str, label: &str) -> Class {
    let fund = asset.strip_prefix("BCP").is_some_and(is_fiat);
    match kassiber_pytext::lower(label).as_str() {
        "cryptocurrency" | "fiat" if !fund => assets::class(asset),
        _ => Class::Excluded,
    }
}

/// A movement's fiat fields are market observations, never a cash leg.
/// Prefer the unit quote (the total can round to zero for a small reward).
/// A lone positive total can also price the movement. Conflicting quotes,
/// missing currency and out-of-range observations leave it unpriced.
fn market_sample(
    raw: &Json,
    amount: &Decimal,
    currency: &str,
) -> Option<(PriceNumber, PriceNumber)> {
    use kassiber_pydecimal::bounded_price;

    let stated = |field, unit| -> Option<Decimal> {
        if asset_code(&cell(raw, unit)?) != currency {
            return None;
        }
        strict_decimal(&cell(raw, field)?, false).filter(|v| !v.is_zero())
    };
    let total = stated("Amount Fiat", "Fiat");
    let quote = stated("Asset market price", "Asset market price currency");
    let (rate, value) = match quote {
        Some(rate) => {
            let value = rate.mul(amount, &CTX).ok()?;
            if let Some(total) = total {
                // A fiat total rounded to cents can differ by half a cent.
                if value.sub(&total, &CTX).ok()?.copy_abs() > "0.005".parse().ok()? {
                    return None;
                }
            }
            (rate, value)
        }
        None => {
            let value = total?;
            (value.div(amount, &CTX).ok()?, value)
        }
    };
    Some((
        PriceNumber::Finite(bounded_price(rate).ok()?),
        PriceNumber::Finite(bounded_price(value).ok()?),
    ))
}

/// Keep the same market provenance as a River CSV quote. The exchange
/// mapper reserves its execution pricing for actual trades and swaps.
pub(in crate::file_import) fn price_movements(
    records: &mut [Record],
    currency: &str,
) -> Result<(), AppError> {
    let currency = currency.to_ascii_uppercase();
    if !is_fiat(&currency) {
        return Ok(());
    }
    for record in records {
        let fields = &mut record.fields;
        if !matches!(
            string(fields, "kind").as_str(),
            "deposit" | "withdrawal" | "income" | UNCLASSIFIED_MOVEMENT_KIND
        ) {
            continue;
        }
        let Some(Sql::Text(raw)) = fields.get("raw_json") else {
            continue;
        };
        let Ok(raw) = serde_json::from_str(raw) else {
            continue;
        };
        let Some((rate, value)) = market_sample(&raw, &record.amount, &currency) else {
            continue;
        };
        for (key, price) in [("fiat_rate", rate), ("fiat_value", value)] {
            fields.insert(key.into(), price.float()?);
            fields.insert(format!("{key}_exact"), Sql::Text(price.exact()?));
        }
        for (key, value) in [
            ("fiat_currency", currency.clone()),
            ("fiat_price_source", "rates_cache".into()),
            ("pricing_source_kind", "fmv_provider".into()),
            ("pricing_quality", "provider_sample".into()),
            ("pricing_provider", EXCHANGE.provider.into()),
            ("pricing_method", "bitpanda_csv_market".into()),
            (
                "pricing_pair",
                format!("{}-{currency}", string(fields, "asset")),
            ),
            ("pricing_timestamp", string(fields, "occurred_at")),
            (
                "pricing_external_ref",
                cell(&raw, "Transaction ID").unwrap_or_default(),
            ),
        ] {
            fields.insert(key.into(), Sql::Text(value));
        }
    }
    Ok(())
}

/// The export's rows as events, oldest first.
pub(super) fn load(source: ExportSource<'_>, mapper: &mut Mapper) -> Result<(), AppError> {
    let text = source.text()?;
    let table = table(&text).ok_or_else(|| {
        AppError::new(
            "validation",
            "This is not Bitpanda's transaction history CSV",
        )
        .with_hint(EXPORT)
    })?;
    let rows = csv::rows_delimited(table, delimiter(table))?;
    crate::file_import::settlement::check(&rows, &[])?;
    let Some(first) = rows.first() else {
        return Ok(());
    };
    let missing: Vec<&str> = COLUMNS
        .into_iter()
        .filter(|name| !first.headers.iter().any(|header| header == name))
        .collect();
    if !missing.is_empty() {
        let message = format!(
            "Bitpanda CSV is missing required columns: {}",
            missing.join(", ")
        );
        return Err(AppError::new("validation", message).with_hint(EXPORT));
    }
    let mut lines: Vec<Line> = vec![];
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for row in &rows {
        let line = Line::read(&exchange::Columns::new(row))?;
        // Staking and reward rows can end before an empty `Tax Fiat`.
        if row.rest.is_some() || COLUMNS.iter().any(|name| line.raw[*name].is_null()) {
            return Err(line.refuse("does not have the header's columns", EXPORT));
        }
        match seen.get(&line.id) {
            Some(&earlier) if lines[earlier].raw == line.raw => continue,
            Some(_) => return Err(line.refuse("repeats an ID with other values", EXPORT)),
            None => seen.insert(line.id.clone(), lines.len()),
        };
        lines.push(line);
    }
    lines.sort_by_key(|line| line.at);
    let partners = partners(&lines);
    for (index, line) in lines.iter().enumerate() {
        let partner = partners[index];
        if let (Some(other), false) = (partner, line.kind.starts_with("transfer")) {
            if index < other {
                swap(line, &lines[other], mapper)?;
            }
            continue;
        }
        if !mapper.admit_classed(&[(&line.asset, line.class)]) {
            continue;
        }
        if ["buy", "sell"].contains(&line.kind.as_str()) {
            let unpaired =
                near(&lines, index).find(|&j| partners[j].is_none() && opposite(line, &lines[j]));
            if let Some(other) = unpaired {
                return Err(line.refuse(
                    format!(
                        "is written together with the {} of {} ('{}') for another amount; Kassiber cannot tell whether they are one swap",
                        lines[other].kind, lines[other].asset, lines[other].id
                    ),
                    RECORD,
                ));
            }
        }
        match movement(line, partner.is_some())? {
            Some(event) => mapper.push(event)?,
            None => mapper.internal(),
        }
    }
    Ok(())
}

/// What a row outside a swap means: the one table of Bitpanda's types.
/// `None` for a move between the user's own Bitpanda balances.
fn movement(line: &Line, staked: bool) -> Result<Option<Event>, AppError> {
    let (inbound, kind) = match line.kind.as_str() {
        "buy" | "sell" => return line.trade(Kind::Trade, &line.id).map(Some),
        "deposit" => (Some(true), "deposit"),
        "withdrawal" => (Some(false), "withdrawal"),
        "reward" | "rewards" => (Some(true), "income"),
        "transfer(stake)" | "transfer(unstake)" => {
            line.no_fee()?;
            return Ok(None);
        }
        // The other side of a move into or out of staking.
        "transfer" if staked => {
            line.no_fee()?;
            return Ok(None);
        }
        // Bitpanda Pro moves, bonuses and older rewards share this type: held
        // for review, never booked by its sign.
        "transfer" => (line.incoming(), UNCLASSIFIED_MOVEMENT_KIND),
        _ => return Err(line.refuse("has a type Kassiber does not map", RECORD)),
    };
    let inbound = inbound
        .filter(|_| line.incoming() == inbound)
        .ok_or_else(|| line.refuse("has an In/Out that contradicts its type", RECORD))?;
    let amount = line.quantity()?;
    if kind != "withdrawal" {
        line.no_fee()?;
        return line
            .event(Kind::Movement(kind), inbound, amount, None)
            .map(Some);
    }
    // A withdrawal's fee leaves on top of its amount
    // (docs/reference/bitpanda.md#csv-export).
    let fee = match line.fee()? {
        Some((fee, asset)) if fee.is_zero() || asset == line.asset => fee,
        _ => return Err(line.refuse("does not state its fee in the withdrawn asset", RECORD)),
    };
    if line.class == Class::Bitcoin && exact_msat(&fee).is_none() {
        return Err(line.refuse("has a BTC fee finer than 1 msat", EXPORT));
    }
    Ok(Some(Event {
        fee: PriceNumber::Finite(fee),
        ..line.event(Kind::Movement(kind), false, amount, None)?
    }))
}

/// A coin sold and another bought.
fn opposite(a: &Line, b: &Line) -> bool {
    let kinds = [a.kind.as_str(), b.kind.as_str()];
    a.coin() && b.coin() && a.asset != b.asset && matches!(kinds, ["buy", "sell"] | ["sell", "buy"])
}

/// Bitpanda Swap writes a sell and a buy for the same cash amount. A move
/// into or out of staking writes a stake row and a plain `transfer` of the
/// same amount the other way.
fn belong(a: &Line, b: &Line) -> bool {
    if opposite(a, b) {
        return a.cash().is_some() && a.cash() == b.cash();
    }
    let staking = a.stake() && b.kind == "transfer" || b.stake() && a.kind == "transfer";
    staking
        && a.asset == b.asset
        && a.incoming().is_some_and(|way| b.incoming() == Some(!way))
        && a.unsigned("Amount Asset").is_some()
        && a.unsigned("Amount Asset") == b.unsigned("Amount Asset")
}

/// The other rows written together with row `index`.
fn near(lines: &[Line], index: usize) -> impl Iterator<Item = usize> + '_ {
    let close = move |other: &usize| (lines[*other].at - lines[index].at).abs() <= TOGETHER_US;
    let before = (0..index).rev().take_while(close);
    before.chain((index + 1..lines.len()).take_while(close))
}

/// Each row's one counterpart, where it is the only one on both sides.
fn partners(lines: &[Line]) -> Vec<Option<usize>> {
    let only: Vec<Option<usize>> = (0..lines.len())
        .map(|index| {
            let mut found = near(lines, index).filter(|&j| belong(&lines[index], &lines[j]));
            found.next().filter(|_| found.next().is_none())
        })
        .collect();
    (0..lines.len())
        .map(|index| only[index].filter(|&other| only[other] == Some(index)))
        .collect()
}

/// Both legs of a swap, each valued at the cash amount they share.
fn swap(a: &Line, b: &Line, mapper: &mut Mapper) -> Result<(), AppError> {
    if !mapper.admit_classed(&[(&a.asset, a.class), (&b.asset, b.class)]) {
        return Ok(());
    }
    let (out, into) = if a.kind == "sell" { (a, b) } else { (b, a) };
    if mapper.scope() == Scope::Bitcoin {
        return Err(out.refuse(
            format!("is a swap of {} for {}", out.asset, into.asset),
            &format!(
                "A wallet whose asset_scope is bitcoin keeps no other crypto asset. To import both sides, run {} and import the file again.",
                mapper.keep_command()
            ),
        ));
    }
    let reference = format!("bitpanda:csv:{}", out.id);
    for leg in [out, into] {
        mapper.push(Event {
            description: Some(format!("Bitpanda swap {} -> {}", out.asset, into.asset).into()),
            ..leg.trade(Kind::Swap(reference.as_str().into()), &out.id)?
        })?;
    }
    Ok(())
}
