//! Japan's country layer data: the NTA 暗号資産の計算書 per coin and Tokyo tax
//! year, the income receipts, the return figures (確定申告書 第一表 雑・その他)
//! and the review flags (`docs/reference/tax-country-jp.md`). It reads the
//! book's journal and decides nothing the journal does not already say:
//! each disposal's cost is the tax engine's average; this module adds the
//! year's movements up, rounds revenue down and expenses up to the yen as
//! the sheet does, and refuses the years whose regime is not settled.

use super::*;
use crate::error::EngineResult as Result;
use crate::num::{add, sub, CTX as DECIMAL};
use kassiber_tax_countries::calendar::Date;
use kassiber_tax_countries::{tables, years::Lookup};
use std::collections::{BTreeMap, BTreeSet};

/// The cost method of the book (JP-R3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// 総平均法, the statutory default.
    TotalAverage,
    /// 移動平均法, by notification.
    MovingAverage,
}

impl Method {
    pub fn code(self) -> &'static str {
        match self {
            Method::TotalAverage => "total_average",
            Method::MovingAverage => "moving_average",
        }
    }
    /// The method of a stored `gains_algorithm`.
    pub fn of(stored: &str) -> Method {
        if stored.trim().eq_ignore_ascii_case("JP_MOVING_AVERAGE") {
            Method::MovingAverage
        } else {
            Method::TotalAverage
        }
    }
}

/// One acquisition: a purchase, a receipt, the coin received in an
/// exchange, or a fork's coins at zero.
#[derive(Clone, Debug)]
pub struct Acquisition {
    pub transaction_id: String,
    pub asset: String,
    pub us: i64,
    pub date: Date,
    pub quantity: Decimal,
    pub value: Decimal,
}

/// One disposal: a sale, a payment, an exchange, a gift, or fee units.
#[derive(Clone, Debug)]
pub struct Disposal {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    pub us: i64,
    pub date: Date,
    pub quantity: Decimal,
    pub revenue: Decimal,
    /// The engine's average cost of the units.
    pub cost: Decimal,
    /// Fees the disposal deducts (a sale's yen commission).
    pub expenses: Decimal,
    /// Network fee units of a move between own wallets: their value is
    /// revenue and an equal expense (JP-R8).
    pub network_fee: bool,
    /// Why the revenue is not the price (`seventy_percent`, JP-R13).
    pub valuation: Option<String>,
}

/// One income receipt (mining, staking, lending; JP-R9).
#[derive(Clone, Debug)]
pub struct Income {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    pub us: i64,
    pub date: Date,
    pub kind: String,
    pub quantity: Decimal,
    pub value: Decimal,
}

/// A row the journal could not book: its transaction, asset, date and
/// reason.
#[derive(Clone, Debug)]
pub struct Quarantine {
    pub transaction_id: String,
    pub asset: String,
    pub date: Date,
    pub reason: String,
}

fn div(a: &Decimal, b: &Decimal) -> Result<Decimal> {
    a.div(b, &DECIMAL).map_err(EngineError::from)
}
/// To the yen, rounded `rounding` (ROUNDDOWN or ROUNDUP of the sheet).
fn yen(value: &Decimal, rounding: Rounding) -> Result<Decimal> {
    value
        .quantize(0, &kassiber_pydecimal::Context::new(32, rounding))
        .map_err(EngineError::from)
}

/// One coin's calculation sheet for one year (the NTA sheet's A–I and the
/// income it gives).
#[derive(Clone, Debug)]
pub struct Sheet {
    pub asset: String,
    pub opening_qty: Decimal,
    pub opening_value: Decimal,
    pub acquired_qty: Decimal,
    pub acquired_value: Decimal,
    pub unit_cost: Decimal,
    pub disposed_qty: Decimal,
    pub cost_of_disposals: Decimal,
    pub closing_qty: Decimal,
    pub closing_value: Decimal,
    pub revenue: Decimal,
    pub other_expenses: Decimal,
    pub revenue_rounded: Decimal,
    pub expenses_rounded: Decimal,
    pub income: Decimal,
}

/// One Tokyo tax year.
#[derive(Clone, Debug)]
pub struct Year {
    pub year: i32,
    pub sheets: Vec<Sheet>,
    /// Coins whose figures the year withholds (a disposal without known
    /// acquisitions, JP-R15).
    pub withheld: Vec<String>,
    pub income_receipts: BTreeMap<String, Decimal>,
    pub income_receipts_rounded: Decimal,
    /// その他雑所得 from crypto; `None` when a coin is withheld.
    pub total: Option<Decimal>,
}

impl Year {
    /// 第一表 収入金額等 雑・その他: revenue rounded plus receipts.
    pub fn return_revenue(&self) -> Result<Decimal> {
        let mut sum = self.income_receipts_rounded.clone();
        for sheet in &self.sheets {
            sum = add(&sum, &sheet.revenue_rounded)?;
        }
        Ok(sum)
    }
}

/// A year Kassiber refuses, with its reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub year: i32,
    pub reason: &'static str,
}

/// The reason a year is refused, if it is (JP-R16: from 2027 the regime is
/// not settled; a year before the table is unknown).
pub fn refused(year: i32) -> Option<&'static str> {
    match tables::JP_TAX_REGIME.at(Date::new(year, 1, 1).expect("1 January")) {
        Lookup::Value(_) => None,
        Lookup::Refused(code) => Some(code),
        Lookup::Unknown => Some("jp_tax_year_unknown"),
    }
}

/// A disposal's or receipt's reason that withholds its coin's year: the
/// units have no known acquisition (JP-R15, no automatic 5 % rule), or a
/// disposal was reviewed as not taxable, which the 計算書 has no line for
/// (its units still leave the holding).
pub fn withholds(reason: &str) -> bool {
    matches!(
        reason,
        "insufficient_lots" | "missing_cost_basis" | NON_TAXABLE_DISPOSAL
    )
}

/// The reason a disposal reviewed as not taxable withholds its coin's year.
pub const NON_TAXABLE_DISPOSAL: &str = "non_taxable_disposal_unsupported";

/// Every Tokyo year with a movement or a quarantined row, the computed ones
/// in order and the refused ones apart.
pub fn years(
    method: Method,
    acquisitions: &[Acquisition],
    disposals: &[Disposal],
    income: &[Income],
    quarantines: &[Quarantine],
) -> Result<(Vec<Year>, Vec<Refusal>)> {
    let mut all: BTreeSet<i32> = BTreeSet::new();
    all.extend(acquisitions.iter().map(|a| a.date.year));
    all.extend(disposals.iter().map(|d| d.date.year));
    all.extend(income.iter().map(|i| i.date.year));
    all.extend(quarantines.iter().map(|q| q.date.year));
    let assets: BTreeSet<&str> = acquisitions
        .iter()
        .map(|a| a.asset.as_str())
        .chain(disposals.iter().map(|d| d.asset.as_str()))
        .collect();
    // Each coin's carried quantity, value and (moving average) unit cost.
    let mut carried: BTreeMap<&str, [Decimal; 3]> = BTreeMap::new();
    let (mut out, mut refusals) = (Vec::new(), Vec::new());
    let zero = Decimal::zero;
    for year in all {
        let withheld: Vec<String> = quarantines
            .iter()
            .filter(|q| q.date.year == year && withholds(&q.reason))
            .map(|q| q.asset.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut sheets = Vec::new();
        for &asset in &assets {
            let [opening_qty, opening_value, mut unit] = carried
                .get(asset)
                .cloned()
                .unwrap_or_else(|| [zero(), zero(), zero()]);
            // The year's movements in order, acquisitions first at one
            // instant.
            let mut moves: Vec<(i64, u8, usize)> = Vec::new();
            for (i, a) in acquisitions.iter().enumerate() {
                if a.asset == asset && a.date.year == year {
                    moves.push((a.us, 0, i));
                }
            }
            for (i, d) in disposals.iter().enumerate() {
                if d.asset == asset && d.date.year == year {
                    moves.push((d.us, 1, i));
                }
            }
            if moves.is_empty() && !opening_qty.is_positive() {
                continue;
            }
            moves.sort();
            let (mut acquired_qty, mut acquired_value) = (zero(), zero());
            let (mut disposed_qty, mut cost) = (zero(), zero());
            let (mut revenue, mut other) = (zero(), zero());
            let (mut quantity, mut book) = (opening_qty.clone(), opening_value.clone());
            for (_, kind, i) in moves {
                if kind == 0 {
                    let a = &acquisitions[i];
                    acquired_qty = add(&acquired_qty, &a.quantity)?;
                    acquired_value = add(&acquired_value, &a.value)?;
                    quantity = add(&quantity, &a.quantity)?;
                    book = add(&book, &a.value)?;
                    if quantity.is_positive() {
                        unit = div(&book, &quantity)?;
                    }
                } else {
                    let d = &disposals[i];
                    disposed_qty = add(&disposed_qty, &d.quantity)?;
                    cost = add(&cost, &d.cost)?;
                    quantity = sub(&quantity, &d.quantity)?;
                    book = sub(&book, &d.cost)?;
                    revenue = add(&revenue, &d.revenue)?;
                    other = add(&other, &d.expenses)?;
                    if d.network_fee {
                        other = add(&other, &d.revenue)?;
                    }
                }
            }
            let unit_cost = match method {
                Method::TotalAverage => {
                    let total = add(&opening_qty, &acquired_qty)?;
                    if total.is_positive() {
                        div(&add(&opening_value, &acquired_value)?, &total)?
                    } else {
                        zero()
                    }
                }
                Method::MovingAverage => unit.clone(),
            };
            let closing_qty = sub(&add(&opening_qty, &acquired_qty)?, &disposed_qty)?;
            let closing_value = sub(&add(&opening_value, &acquired_value)?, &cost)?;
            carried.insert(asset, [closing_qty.clone(), closing_value.clone(), unit]);
            let revenue_rounded = yen(&revenue, Rounding::Floor)?;
            let expenses_rounded = yen(&add(&cost, &other)?, Rounding::Ceiling)?;
            let income = sub(&revenue_rounded, &expenses_rounded)?;
            if withheld.iter().any(|w| w == asset) {
                continue;
            }
            sheets.push(Sheet {
                asset: asset.to_owned(),
                opening_qty,
                opening_value,
                acquired_qty,
                acquired_value,
                unit_cost,
                disposed_qty,
                cost_of_disposals: cost,
                closing_qty,
                closing_value,
                revenue,
                other_expenses: other,
                revenue_rounded,
                expenses_rounded,
                income,
            });
        }
        if let Some(reason) = refused(year) {
            refusals.push(Refusal { year, reason });
            continue;
        }
        let mut receipts: BTreeMap<String, Decimal> = BTreeMap::new();
        let mut receipts_total = zero();
        for item in income.iter().filter(|i| i.date.year == year) {
            let slot = receipts.entry(item.kind.clone()).or_insert_with(zero);
            *slot = add(slot, &item.value)?;
            receipts_total = add(&receipts_total, &item.value)?;
        }
        let income_receipts_rounded = yen(&receipts_total, Rounding::Floor)?;
        let total = if withheld.is_empty() {
            let mut total = income_receipts_rounded.clone();
            for sheet in &sheets {
                total = add(&total, &sheet.income)?;
            }
            Some(total)
        } else {
            None
        };
        out.push(Year {
            year,
            sheets,
            withheld,
            income_receipts: receipts,
            income_receipts_rounded,
            total,
        });
    }
    Ok((out, refusals))
}

/// The revenue above which crypto gains may be business or business-like
/// miscellaneous income (JP-R2, FAQ 2-2).
pub const CLASSIFICATION_REVENUE: i64 = 3_000_000;

/// A review flag on a disposal (`event` its transaction), a coin's year
/// (`2025:BTC`), or a year (`2025`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flag {
    pub event: String,
    pub code: &'static str,
}

/// The year's flags: disposals below 70 % of market value, coins whose
/// revenue passes ¥3,000,000, a net loss that offsets nothing, and a
/// disposal reviewed as not taxable, which withholds its coin's year.
pub fn flags(years: &[Year], disposals: &[Disposal], quarantines: &[Quarantine]) -> Vec<Flag> {
    let threshold = Decimal::from(CLASSIFICATION_REVENUE);
    let mut flags = Vec::new();
    for year in years {
        for q in quarantines
            .iter()
            .filter(|q| q.date.year == year.year && q.reason == NON_TAXABLE_DISPOSAL)
        {
            flags.push(Flag {
                event: q.transaction_id.clone(),
                code: NON_TAXABLE_DISPOSAL,
            });
        }
        for d in disposals.iter().filter(|d| d.date.year == year.year) {
            if d.valuation.as_deref() == Some("seventy_percent") {
                flags.push(Flag {
                    event: d.transaction_id.clone(),
                    code: "jp_low_value_transfer_70pct",
                });
            }
        }
        for sheet in &year.sheets {
            if sheet.revenue > threshold {
                flags.push(Flag {
                    event: format!("{}:{}", year.year, sheet.asset),
                    code: "jp_revenue_over_3m_classification",
                });
            }
        }
        if year.total.as_ref().is_some_and(Decimal::is_negative) {
            flags.push(Flag {
                event: year.year.to_string(),
                code: "jp_zatsu_loss_no_offset",
            });
        }
    }
    flags
}

/// A decimal as the vectors write it: plain, without trailing zeros.
pub fn number(value: &Decimal) -> String {
    let text = value
        .to_fixed_string()
        .unwrap_or_else(|_| value.to_canonical());
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    if text == "-0" {
        "0".into()
    } else {
        text
    }
}

/// One year's figures in the shared vector schema's `years` form
/// (`docs/reference/tax-country-jp-vectors.json`).
pub fn year_json(year: &Year, method: Method) -> serde_json::Value {
    let mut assets = serde_json::Map::new();
    for sheet in &year.sheets {
        assets.insert(
            sheet.asset.clone(),
            serde_json::json!({
                "opening_qty": number(&sheet.opening_qty),
                "opening_value": number(&sheet.opening_value),
                "acquired_qty": number(&sheet.acquired_qty),
                "acquired_value": number(&sheet.acquired_value),
                "unit_cost": number(&sheet.unit_cost),
                "disposed_qty": number(&sheet.disposed_qty),
                "cost_of_disposals": number(&sheet.cost_of_disposals),
                "closing_qty": number(&sheet.closing_qty),
                "closing_value": number(&sheet.closing_value),
                "revenue": number(&sheet.revenue),
                "other_expenses": number(&sheet.other_expenses),
                "revenue_rounded": number(&sheet.revenue_rounded),
                "expenses_rounded": number(&sheet.expenses_rounded),
                "income": number(&sheet.income),
            }),
        );
    }
    let receipts: serde_json::Map<String, serde_json::Value> = year
        .income_receipts
        .iter()
        .map(|(kind, value)| (kind.clone(), number(value).into()))
        .collect();
    serde_json::json!({
        "method": method.code(),
        "assets": assets,
        "income_receipts": receipts,
        "income_receipts_rounded": number(&year.income_receipts_rounded),
        "zatsu_crypto_total": year.total.as_ref().map(number),
    })
}

pub(super) fn project(
    input: &LedgerRequest,
    entries: &[schedules::Entry],
    display: &Display,
    out: &mut Figures,
) -> Result<()> {
    use crate::ledger::request::Method as Policy;
    let method = match input.policy.method {
        Some(Policy::JpMovingAverage) => Method::MovingAverage,
        Some(Policy::JpTotalAverage) => Method::TotalAverage,
        _ => return Err(invalid()),
    };
    let (mut acquisitions, mut disposals, mut income, mut held) = (vec![], vec![], vec![], vec![]);
    for e in entries {
        let asset = e.row.asset.clone();
        let date = e.date;
        let us = e.us;
        let quantity = e.qty.copy_abs();
        let wallet = display.wallet(e.wallet);
        let transaction_id = e.row.anchor.clone();
        match e.kind {
            EntryType::Acquisition => acquisitions.push(Acquisition {
                transaction_id,
                asset,
                date,
                us,
                quantity,
                value: e.value.clone(),
            }),
            EntryType::Income if !e.taxable() => continue,
            EntryType::Income => {
                out.push(
                    "jp_income_receipts",
                    vec![
                        date.iso(),
                        wallet.clone(),
                        asset.clone(),
                        fixed(&quantity, 8)?,
                        fiat(&e.value)?,
                    ],
                );
                income.push(Income {
                    transaction_id,
                    wallet,
                    asset,
                    date,
                    us,
                    quantity,
                    value: e.value.clone(),
                    kind: e.row.kind.clone(),
                });
            }
            _ => {
                if !e.taxable() {
                    held.push(Quarantine {
                        transaction_id: transaction_id.clone(),
                        asset: asset.clone(),
                        date,
                        reason: NON_TAXABLE_DISPOSAL.into(),
                    });
                }
                let sale = e.sale()?;
                let cost = sale.cost_basis.0.clone();
                let expenses = sale
                    .expenses
                    .as_ref()
                    .map(|n| n.0.clone())
                    .unwrap_or_else(num::zero);
                out.push(
                    "jp_disposals",
                    vec![
                        date.year.to_string(),
                        date.iso(),
                        wallet.clone(),
                        asset.clone(),
                        fixed(&quantity, 8)?,
                        fiat(&e.value)?,
                        fiat(&cost)?,
                        schedules::sparse(&expenses)?,
                        sale.valuation.unwrap_or_default().into(),
                    ],
                );
                disposals.push(Disposal {
                    transaction_id,
                    wallet,
                    asset,
                    date,
                    us,
                    quantity,
                    revenue: e.value.clone(),
                    cost,
                    expenses,
                    network_fee: e.kind == EntryType::TransferFee,
                    valuation: sale.valuation.map(str::to_owned),
                });
            }
        }
    }
    let whole = |d: &Decimal| -> Result<String> {
        let v = fixed(d, 0)?;
        if v.parse::<i64>().is_ok() {
            Ok(v)
        } else {
            fiat(d)
        }
    };
    for y in years(method, &acquisitions, &disposals, &income, &held)?.0 {
        for s in &y.sheets {
            out.push(
                "jp_keisansho",
                vec![
                    y.year.to_string(),
                    s.asset.clone(),
                    fixed(&s.opening_qty, 8)?,
                    fiat(&s.opening_value)?,
                    fixed(&s.acquired_qty, 8)?,
                    fiat(&s.acquired_value)?,
                    fiat(&s.unit_cost)?,
                    fixed(&s.disposed_qty, 8)?,
                    fiat(&s.cost_of_disposals)?,
                    fixed(&s.closing_qty, 8)?,
                    fiat(&s.closing_value)?,
                    fiat(&s.revenue)?,
                    schedules::sparse(&s.other_expenses)?,
                    whole(&s.revenue_rounded)?,
                    whole(&s.expenses_rounded)?,
                    whole(&s.income)?,
                ],
            );
        }
        let (total, reported) = match &y.total {
            Some(d) => (
                whole(d)?,
                if d.is_negative() {
                    "0".into()
                } else {
                    whole(d)?
                },
            ),
            None => ("—".into(), "—".into()),
        };
        out.push(
            "jp_return",
            vec![
                y.year.to_string(),
                whole(&y.return_revenue()?)?,
                whole(&y.income_receipts_rounded)?,
                total,
                reported,
            ],
        );
    }
    Ok(())
}
