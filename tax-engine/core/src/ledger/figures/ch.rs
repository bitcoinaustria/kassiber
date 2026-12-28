//! The Swiss country layer's data (`docs/reference/tax-country-ch.md`): a
//! private investor's capital gains are tax-free, so the layer reports the
//! income from crypto by category, the wealth at 31 December for the
//! cantonal wealth tax, the KS 36 safe-harbour indicators, and the realized
//! gains for information. Proceeds, costs, gains and income values are the
//! tax engine's; dates are Zurich dates; nothing here guesses a value: a
//! holding without a year-end value leaves the year's wealth unknown, and a
//! criterion without its input is `not_assessable`, never met.

use super::*;
use crate::error::EngineResult as Result;
use crate::num::{add, CTX as DECIMAL};
use kassiber_tax_countries::calendar::Date;
use std::collections::BTreeMap;

/// Income from movable assets (Art. 20 Abs. 1 DBG).
pub const MOVABLE: &str = "movable_assets_income";
/// Income under the general clause (Art. 16 Abs. 1 DBG).
pub const GENERAL: &str = "general_clause_income";
/// Mining rewards, possibly self-employment income.
pub const MINING: &str = "mining_income";

/// The income category of a receipt of `kind` (CH-INC-*).
pub fn category(kind: &str) -> &'static str {
    match kind {
        "staking" | "lending_interest" | "interest" | "airdrop" => MOVABLE,
        "mining" | "mining_reward" => MINING,
        // routing income, a classified service airdrop, other income.
        _ => GENERAL,
    }
}

/// The ESTV Kursliste's source tag for a year-end value (`rates set ...
/// --source estv_kursliste`).
pub const ESTV: &str = "estv_kursliste";
/// A year-end value from any other rate source: the market close.
pub const MARKET: &str = "market_close";

/// One consumed lot of a disposal, for information.
#[derive(Clone, Debug)]
pub struct Fragment {
    pub lot: String,
    /// The acquisition's Zurich date, or empty when unknown.
    pub acquired: String,
    pub quantity: Decimal,
    pub cost: Decimal,
    pub proceeds: Decimal,
    pub gain: Decimal,
    /// KS 36 criterion 1: held at least six calendar months.
    pub held_6_months: bool,
}

#[derive(Clone, Debug)]
pub struct Disposal {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    pub kind: String,
    /// The Zurich date.
    pub date: String,
    pub fragments: Vec<Fragment>,
}

#[derive(Clone, Debug)]
pub struct Income {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    pub date: String,
    pub kind: String,
    pub quantity: Decimal,
    pub value: Decimal,
    pub category: &'static str,
}

/// A receipt listed but kept out of the income total: salary (on the
/// Lohnausweis) or a gift.
#[derive(Clone, Debug)]
pub struct Outside {
    pub transaction_id: String,
    pub date: String,
    /// `wages` or `gift_in`.
    pub kind: &'static str,
    pub value: Decimal,
}

impl Outside {
    pub fn treatment(&self) -> &'static str {
        if self.kind == "wages" {
            "employment income on the Lohnausweis (Art. 17 DBG)"
        } else {
            "gift: not income (Art. 24 lit. a DBG); cantonal gift tax"
        }
    }
}

/// A change of a wallet's holding of an asset on a Zurich date.
#[derive(Clone, Debug)]
pub struct Movement {
    pub date: String,
    pub wallet: String,
    pub asset: String,
    pub quantity: Decimal,
}

/// A year-end value per unit and where it came from.
#[derive(Clone, Debug)]
pub struct Valuation {
    pub unit: Decimal,
    pub source: String,
}

/// The user's KS 36 inputs and declarations.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// The period's net income, by tax year (criterion 3).
    pub net_income: BTreeMap<i32, Decimal>,
    /// Debt-financed without cover by taxable investment income (C4).
    pub debt_financed_without_cover: Option<bool>,
    /// Derivatives only to hedge own positions (C5).
    pub derivatives_only_hedging: Option<bool>,
    /// The book is a professional trader's (business assets): refused.
    pub professional_trader: bool,
    /// The canton, informational.
    pub canton: Option<String>,
}

/// What a book holds for the layer.
#[derive(Clone, Debug, Default)]
pub struct Book {
    pub disposals: Vec<Disposal>,
    pub income: Vec<Income>,
    pub outside: Vec<Outside>,
    /// Purchases (acquisitions other than income, salary and gifts): their
    /// values count towards criterion 2's volume.
    pub purchases: Vec<(String, Decimal)>,
    pub movements: Vec<Movement>,
}

/// One holding at 31 December.
#[derive(Clone, Debug)]
pub struct WealthRow {
    pub wallet: String,
    pub asset: String,
    pub quantity: Decimal,
    pub valuation: Option<Valuation>,
    pub value: Option<Decimal>,
    pub flags: Vec<&'static str>,
}

#[derive(Clone, Debug)]
pub struct Wealth {
    pub rows: Vec<WealthRow>,
    /// `None` when a holding has no value.
    pub total: Option<Decimal>,
}

/// A KS 36 criterion's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Criterion {
    Met,
    NotMet,
    NotAssessable,
    /// Criterion 1 in a year without disposals.
    NoDisposals,
}

impl Criterion {
    pub fn code(self) -> &'static str {
        match self {
            Criterion::Met => "met",
            Criterion::NotMet => "not_met",
            Criterion::NotAssessable => "not_assessable",
            Criterion::NoDisposals => "no_disposals",
        }
    }
}

/// The KS 36 indicators of a year.
#[derive(Clone, Debug)]
pub struct Ks36 {
    pub c1: Criterion,
    pub c2: Criterion,
    pub volume: Decimal,
    pub limit: Option<Decimal>,
    pub c3: Criterion,
    pub gains: Decimal,
    pub half_income: Option<Decimal>,
    pub c4: Criterion,
    pub c5: Criterion,
    /// `met`, `not_met` or `inconclusive`.
    pub overall: &'static str,
}

#[derive(Clone, Debug)]
pub struct Year {
    pub year: i32,
    pub realized_gain: Decimal,
    pub income_by_category: BTreeMap<&'static str, Decimal>,
    pub income_total: Decimal,
    pub outside: Vec<Outside>,
    pub wealth: Wealth,
    pub ks36: Ks36,
}

fn year_of(date: &str) -> i32 {
    date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0)
}

/// KS 36 criterion 1 for one lot: held at least six calendar months,
/// month ends clamped (bought 31 August, 28 February counts).
pub fn held_6_months(acquired: &str, sold: &str) -> bool {
    match (Date::parse(acquired), Date::parse(sold)) {
        (Some(acquired), Some(sold)) => sold >= acquired.add_months(6),
        // Without an acquisition date the criterion is not shown as met.
        _ => false,
    }
}

/// Each wallet's holding of each asset at the end of 31 December of
/// `year`, valued by `value` (per year and asset): L-BTC without its own
/// value at Bitcoin's, flagged (CH-WEALTH, Q4); a holding without any value
/// leaves the total unknown (CH-WEALTH-FALLBACK, never cost).
pub fn wealth(
    movements: &[Movement],
    year: i32,
    value: &dyn Fn(i32, &str) -> Option<Valuation>,
) -> Result<Wealth> {
    let mut holdings: BTreeMap<(String, String), Decimal> = BTreeMap::new();
    for movement in movements.iter().filter(|m| year_of(&m.date) <= year) {
        let slot = holdings
            .entry((movement.wallet.clone(), movement.asset.clone()))
            .or_insert_with(Decimal::zero);
        *slot = add(slot, &movement.quantity)?;
    }
    let mut rows = Vec::new();
    let mut total = Some(Decimal::zero());
    for ((wallet, asset), quantity) in holdings {
        if !quantity.is_positive() {
            continue;
        }
        let mut flags = Vec::new();
        let mut valuation = value(year, &asset);
        if valuation.is_none() && asset == "LBTC" {
            valuation = value(year, "BTC");
            if valuation.is_some() {
                flags.push("lbtc_valued_as_btc");
            }
        }
        let amount = match &valuation {
            Some(valuation) => {
                if valuation.source != ESTV {
                    flags.push("not_estv_tax_value");
                }
                let amount = quantity
                    .mul(&valuation.unit, &DECIMAL)
                    .map_err(EngineError::from)?;
                total = match total {
                    Some(total) => Some(add(&total, &amount)?),
                    None => None,
                };
                Some(amount)
            }
            None => {
                flags.push("missing_valuation");
                total = None;
                None
            }
        };
        rows.push(WealthRow {
            wallet,
            asset,
            quantity,
            valuation,
            value: amount,
            flags,
        });
    }
    Ok(Wealth { rows, total })
}

/// Whether any wallet holds a positive quantity of an asset at the end of
/// `year`.
pub fn held_at_end(movements: &[Movement], year: i32) -> Result<bool> {
    let mut holdings: BTreeMap<(&str, &str), Decimal> = BTreeMap::new();
    for movement in movements.iter().filter(|m| year_of(&m.date) <= year) {
        let slot = holdings
            .entry((movement.wallet.as_str(), movement.asset.as_str()))
            .or_insert_with(Decimal::zero);
        *slot = add(slot, &movement.quantity)?;
    }
    Ok(holdings.values().any(Decimal::is_positive))
}

/// The figures of `years` (every year with an event, any the caller adds,
/// and every year between them with a year-end holding), in year order.
pub fn years(
    book: &Book,
    extra: &[i32],
    value: &dyn Fn(i32, &str) -> Option<Valuation>,
    inputs: &Inputs,
) -> Result<Vec<Year>> {
    let mut all: Vec<i32> = book
        .disposals
        .iter()
        .map(|d| year_of(&d.date))
        .chain(book.income.iter().map(|i| year_of(&i.date)))
        .chain(book.outside.iter().map(|o| year_of(&o.date)))
        .chain(book.purchases.iter().map(|(date, _)| year_of(date)))
        .chain(book.movements.iter().map(|m| year_of(&m.date)))
        .chain(extra.iter().copied())
        .collect();
    all.sort_unstable();
    all.dedup();
    // A year without events still has a year-end holding to declare.
    if let (Some(&first), Some(&last)) = (all.first(), all.last()) {
        for year in first + 1..last {
            if !all.contains(&year) && held_at_end(&book.movements, year)? {
                all.push(year);
            }
        }
        all.sort_unstable();
    }
    let five = Decimal::from(5u8);
    let two = Decimal::from(2u8);
    let mut out = Vec::new();
    for year in all {
        let fragments: Vec<&Fragment> = book
            .disposals
            .iter()
            .filter(|d| year_of(&d.date) == year)
            .flat_map(|d| &d.fragments)
            .collect();
        let mut gains = Decimal::zero();
        for fragment in &fragments {
            gains = add(&gains, &fragment.gain)?;
        }
        let mut income_by_category = BTreeMap::new();
        let mut income_total = Decimal::zero();
        for item in book.income.iter().filter(|i| year_of(&i.date) == year) {
            let slot = income_by_category
                .entry(item.category)
                .or_insert_with(Decimal::zero);
            *slot = add(slot, &item.value)?;
            income_total = add(&income_total, &item.value)?;
        }
        // Criterion 2's volume: purchases and sale proceeds; a swap's
        // received leg is a purchase and its given leg a sale.
        let mut volume = Decimal::zero();
        for (date, value) in &book.purchases {
            if year_of(date) == year {
                volume = add(&volume, value)?;
            }
        }
        for fragment in &fragments {
            volume = add(&volume, &fragment.proceeds)?;
        }
        let c1 = if fragments.is_empty() {
            Criterion::NoDisposals
        } else if fragments.iter().all(|f| f.held_6_months) {
            Criterion::Met
        } else {
            Criterion::NotMet
        };
        // Kassiber knows only the crypto part of the start-of-year holdings
        // (basis `crypto_only`, Q1).
        let start = wealth(&book.movements, year - 1, value)?;
        let limit = match start.total {
            Some(total) if !total.is_zero() => {
                Some(total.mul(&five, &DECIMAL).map_err(EngineError::from)?)
            }
            _ => None,
        };
        let c2 = match &limit {
            None => Criterion::NotAssessable,
            Some(limit) if &volume <= limit => Criterion::Met,
            Some(_) => Criterion::NotMet,
        };
        let half_income = match inputs.net_income.get(&year) {
            Some(income) => Some(income.div(&two, &DECIMAL).map_err(EngineError::from)?),
            None => None,
        };
        let c3 = match &half_income {
            None => Criterion::NotAssessable,
            Some(half) if &gains < half => Criterion::Met,
            Some(_) => Criterion::NotMet,
        };
        let c4 = match inputs.debt_financed_without_cover {
            None => Criterion::NotAssessable,
            Some(true) => Criterion::NotMet,
            Some(false) => Criterion::Met,
        };
        let c5 = match inputs.derivatives_only_hedging {
            None => Criterion::NotAssessable,
            Some(true) => Criterion::Met,
            Some(false) => Criterion::NotMet,
        };
        let results = [c1, c2, c3, c4, c5];
        let overall = if results.contains(&Criterion::NotMet) {
            "not_met"
        } else if results.contains(&Criterion::NotAssessable) {
            "inconclusive"
        } else {
            "met"
        };
        out.push(Year {
            year,
            realized_gain: gains.clone(),
            income_by_category,
            income_total,
            outside: book
                .outside
                .iter()
                .filter(|o| year_of(&o.date) == year)
                .cloned()
                .collect(),
            wealth: wealth(&book.movements, year, value)?,
            ks36: Ks36 {
                c1,
                c2,
                volume,
                limit,
                c3,
                gains,
                half_income,
                c4,
                c5,
                overall,
            },
        });
    }
    Ok(out)
}

/// A fiat amount at centimes, half-even.
pub fn cents(value: &Decimal) -> Result<String> {
    value
        .to_fixed_places(2, Rounding::HalfEven)
        .map_err(EngineError::from)
}

/// A quantity as the vectors render it: at most 11 places, no trailing
/// zeros.
fn quantity_text(d: &Decimal) -> Result<String> {
    let text = d
        .to_fixed_places(11, Rounding::HalfEven)
        .map_err(EngineError::from)?;
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    Ok(if text == "-0" { "0".into() } else { text })
}

/// One year's figures in the shared vector schema's `years` form
/// (`docs/reference/tax-country-ch-vectors.json`).
pub fn year_json(year: &Year) -> Result<serde_json::Value> {
    use serde_json::{json, Value as Json};
    let money = |d: &Decimal| cents(d).map(Json::from);
    let maybe = |d: &Option<Decimal>| -> Result<Json> { d.as_ref().map_or(Ok(Json::Null), money) };
    let mut by_category = serde_json::Map::new();
    for (category, total) in &year.income_by_category {
        by_category.insert((*category).to_owned(), money(total)?);
    }
    let mut rows = Vec::new();
    for row in &year.wealth.rows {
        rows.push(json!({
            "wallet": row.wallet,
            "asset": row.asset,
            "quantity": quantity_text(&row.quantity)?,
            "unit_value_chf": match &row.valuation { Some(v) => money(&v.unit)?, None => Json::Null },
            "value_chf": maybe(&row.value)?,
            "source": row.valuation.as_ref().map(|v| v.source.clone()),
            "flags": row.flags,
        }));
    }
    let outside: Vec<Json> = year
        .outside
        .iter()
        .map(|o| {
            Ok(
                json!({"event": o.transaction_id, "date": o.date, "kind": o.kind,
                      "value_chf": money(&o.value)?, "treatment": o.treatment()}),
            )
        })
        .collect::<Result<_>>()?;
    let ks = &year.ks36;
    Ok(json!({
        "taxable_capital_gains_chf": "0.00",
        "informational_realized_gain_chf": money(&year.realized_gain)?,
        "income_by_category_chf": by_category,
        "income_total_chf": money(&year.income_total)?,
        "not_in_income_total": outside,
        "wealth_31_dec": {"rows": rows, "total_chf": maybe(&year.wealth.total)?,
                          "complete": year.wealth.total.is_some()},
        "ks36": {
            "c1_holding_6_months": ks.c1.code(),
            "c2_volume_5x": {"result": ks.c2.code(), "volume_chf": money(&ks.volume)?,
                             "limit_chf": maybe(&ks.limit)?, "basis": "crypto_only"},
            "c3_gains_under_half_income": {"result": ks.c3.code(), "realized_gains_chf": money(&ks.gains)?,
                                           "half_net_income_chf": maybe(&ks.half_income)?},
            "c4_financing": ks.c4.code(),
            "c5_derivatives": ks.c5.code(),
            "overall": ks.overall,
        },
    }))
}
/// Inbound kinds the journal books as income (and as an acquisition beside
/// it), which are no purchases.
pub const EARNED: &[&str] = &[
    "airdrop",
    "hard_fork",
    "hardfork",
    "income",
    "interest",
    "lending_interest",
    "mining",
    "mining_reward",
    "routing_income",
    "staking",
];

/// Year-end quotes and taxpayer declarations. No holdings, tax values or
/// results are supplied by the prover.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Private {
    pub quotes: Vec<(i32, String, Dec, String)>,
    pub net_income: BTreeMap<i32, Dec>,
    pub debt_financed_without_cover: Option<bool>,
    pub derivatives_only_hedging: Option<bool>,
}

pub(super) fn project(
    entries: &[schedules::Entry],
    acquired: &impl Fn(&String) -> Result<Date>,
    display: &Display,
    out: &mut Figures,
) -> Result<()> {
    use schedules::optional;
    let private = display.swiss.as_ref().ok_or_else(invalid)?;
    let inputs = Inputs {
        net_income: private
            .net_income
            .iter()
            .map(|(year, n)| (*year, n.0.clone()))
            .collect(),
        debt_financed_without_cover: private.debt_financed_without_cover,
        derivatives_only_hedging: private.derivatives_only_hedging,
        ..Default::default()
    };
    let mut quotes = BTreeMap::new();
    for (year, asset, price, source) in &private.quotes {
        if !price.0.is_positive()
            || !matches!(source.as_str(), ESTV | MARKET)
            || quotes
                .insert(
                    (*year, asset.as_str()),
                    Valuation {
                        unit: price.0.clone(),
                        source: source.clone(),
                    },
                )
                .is_some()
        {
            return Err(invalid());
        }
    }
    let mut book = Book::default();
    for e in entries {
        let asset = e.row.asset.clone();
        let kind = e.row.kind.replace(['-', ' '], "_");
        let date = e.date.iso();
        let wallet = e.wallet.to_owned();
        let quantity = e.qty.copy_abs();
        let value = e.value.clone();
        let transaction_id = e.row.anchor.clone();
        if !matches!(e.kind, EntryType::Income | EntryType::TransferFee) {
            book.movements.push(Movement {
                date: date.clone(),
                wallet: wallet.clone(),
                asset: asset.clone(),
                quantity: e.qty.clone(),
            });
        }
        if !e.taxable() {
            continue;
        }
        match e.kind {
            EntryType::Acquisition if kind == "wages" || kind.contains("gift") => {
                let kind = if kind == "wages" { "wages" } else { "gift_in" };
                out.push(
                    "ch_outside_income",
                    vec![date.clone(), kind.into(), fiat(&value)?, kind.into()],
                );
                book.outside.push(Outside {
                    transaction_id,
                    date,
                    kind,
                    value,
                });
            }
            EntryType::Acquisition if !EARNED.contains(&kind.as_str()) => {
                book.purchases.push((date, value))
            }
            EntryType::Income => {
                let category = category(&kind);
                out.push(
                    "ch_income",
                    vec![
                        date.clone(),
                        category.into(),
                        display.wallet(&wallet),
                        asset.clone(),
                        fixed(&quantity, 8)?,
                        fiat(&value)?,
                    ],
                );
                book.income.push(Income {
                    transaction_id,
                    wallet,
                    asset,
                    date,
                    kind,
                    category,
                    quantity,
                    value,
                });
            }
            EntryType::Disposal => {
                let mut fragments = vec![];
                for f in &e.sale()?.fragments {
                    let lot = f.lot.as_ref().ok_or_else(invalid)?;
                    let acquired = acquired(&lot.row)?.iso();
                    let held_6_months = held_6_months(&acquired, &date);
                    let quantity = f.crypto_amount.0.copy_abs();
                    let cost = f.cost_basis.0.clone();
                    let proceeds = f.proceeds.0.clone();
                    let gain = f.gain_loss.0.clone();
                    out.push(
                        "ch_disposals",
                        vec![
                            date.clone(),
                            display.wallet(&wallet),
                            asset.clone(),
                            fixed(&quantity, 8)?,
                            acquired.clone(),
                            held_6_months.to_string(),
                            fiat(&proceeds)?,
                            fiat(&cost)?,
                            fiat(&gain)?,
                        ],
                    );
                    fragments.push(Fragment {
                        lot: lot.row.clone(),
                        acquired,
                        quantity,
                        cost,
                        proceeds,
                        gain,
                        held_6_months,
                    });
                }
                if fragments.is_empty() {
                    return Err(invalid());
                }
                book.disposals.push(Disposal {
                    transaction_id,
                    wallet,
                    asset,
                    kind,
                    date,
                    fragments,
                });
            }
            _ => {}
        }
    }
    let mut extra = vec![];
    if let Some((&(year, _), _)) = quotes.last_key_value() {
        if held_at_end(&book.movements, year)? {
            extra.push(year);
        }
    }
    let value = |year, asset: &str| quotes.get(&(year, asset)).cloned();
    let schedules = years(&book, &extra, &value, &inputs)?;
    let any = schedules.iter().any(|y| !y.wealth.rows.is_empty());
    for y in schedules {
        for r in &y.wealth.rows {
            let mut income = num::zero();
            for item in &book.income {
                if item.wallet == r.wallet
                    && item.asset == r.asset
                    && item.category == MOVABLE
                    && year_of(&item.date) == y.year
                {
                    income = add(&income, &item.value)?;
                }
            }
            out.push(
                "wertschriften",
                vec![
                    format!("{}-12-31", y.year),
                    r.asset.clone(),
                    display.wallet(&r.wallet),
                    fixed(&r.quantity, 8)?,
                    optional(r.valuation.as_ref().map(|v| &v.unit))?,
                    optional(r.value.as_ref())?,
                    r.valuation
                        .as_ref()
                        .map_or_else(|| "—".into(), |v| v.source.clone()),
                    fiat(&income)?,
                    r.flags.join("; "),
                ],
            );
        }
        if any {
            out.push(
                "wertschriften_total",
                vec![
                    y.year.to_string(),
                    match y.wealth.total {
                        Some(v) => fiat(&v)?,
                        None => "incomplete".into(),
                    },
                    optional(y.income_by_category.get(MOVABLE))?,
                ],
            );
        }
        let k = y.ks36;
        out.push(
            "ks36",
            vec![
                y.year.to_string(),
                k.c1.code().into(),
                k.c2.code().into(),
                fiat(&k.volume)?,
                optional(k.limit.as_ref())?,
                k.c3.code().into(),
                fiat(&k.gains)?,
                optional(k.half_income.as_ref())?,
                k.c4.code().into(),
                k.c5.code().into(),
                k.overall.into(),
            ],
        );
    }
    Ok(())
}
