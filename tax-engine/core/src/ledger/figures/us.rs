//! US Form 8949 and Schedule D. The stored journal and the proof guest
//! supply the same exact operands to the annual calculation.
use super::*;
use crate::decimal::{Context, DecimalError};
use crate::time::{utc_date, Timestamp};

/// The last tax year whose forms Kassiber knows; a later year is `unknown`.
pub const LAST_FORM_YEAR: i64 = 2026;
/// The first tax year with virtual currency guidance (Notice 2014-21).
pub const FIRST_FORM_YEAR: i64 = 2014;

/// Form 8949's boxes for transactions without a broker statement:
/// short-term and long-term. Digital assets use their own boxes from 2025.
pub fn boxes(year: i64) -> Option<(&'static str, &'static str)> {
    match year {
        FIRST_FORM_YEAR..=2024 => Some(("C", "F")),
        2025..=LAST_FORM_YEAR => Some(("I", "L")),
        _ => None,
    }
}

/// The holding period of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Term {
    Short,
    Long,
}

impl Term {
    pub fn code(self) -> &'static str {
        match self {
            Term::Short => "short",
            Term::Long => "long",
        }
    }
}

/// One Form 8949 row: one disposal's units of one holding period.
#[derive(Clone, Debug)]
pub struct Row {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    /// Units disposed of, in BTC.
    pub quantity: Decimal,
    /// Column (b): the acquisition date, or `VARIOUS` for several.
    pub acquired: String,
    /// Column (c), the UTC date.
    pub sold: String,
    pub proceeds: Decimal,
    pub cost: Decimal,
    pub gain: Decimal,
    pub term: Term,
}

/// One receipt of ordinary income.
#[derive(Clone, Debug)]
pub struct Income {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    pub date: String,
    pub kind: String,
    pub quantity: Decimal,
    pub value: Decimal,
}

/// Network fee units that left the book with their basis.
#[derive(Clone, Debug)]
pub struct Fee {
    pub transaction_id: String,
    pub wallet: String,
    pub asset: String,
    pub date: String,
    pub quantity: Decimal,
    pub cost: Decimal,
}

/// One tax year's figures.
#[derive(Clone, Debug)]
pub struct Year {
    pub year: i64,
    pub rows: usize,
    pub short: [Decimal; 3],
    pub long: [Decimal; 3],
    pub income_by_kind: BTreeMap<String, Decimal>,
    pub income: Decimal,
    pub fee_cost: Decimal,
    pub fees: usize,
}

impl Year {
    fn new(year: i64) -> Self {
        Year {
            year,
            rows: 0,
            short: [Decimal::zero(), Decimal::zero(), Decimal::zero()],
            long: [Decimal::zero(), Decimal::zero(), Decimal::zero()],
            income_by_kind: BTreeMap::new(),
            income: Decimal::zero(),
            fee_cost: Decimal::zero(),
            fees: 0,
        }
    }
    pub fn boxes(&self) -> Option<(&'static str, &'static str)> {
        boxes(self.year)
    }
    /// Form 1040's digital asset question: any disposal, income or fee.
    pub fn digital_asset_question(&self) -> bool {
        self.rows > 0 || !self.income_by_kind.is_empty() || self.fees > 0
    }
}

fn year_of(date: &str) -> i64 {
    date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0)
}

/// The figures of every tax year the rows, income and fees fall in, in
/// year order.
pub fn years(rows: &[Row], income: &[Income], fees: &[Fee]) -> Result<Vec<Year>, DecimalError> {
    let add = |a: &Decimal, b: &Decimal| a.add(b, &Context::RP2);
    let mut years: BTreeMap<i64, Year> = BTreeMap::new();
    fn slot<'y>(years: &'y mut BTreeMap<i64, Year>, date: &str) -> &'y mut Year {
        let year = year_of(date);
        years.entry(year).or_insert_with(|| Year::new(year))
    }
    for row in rows {
        let y = slot(&mut years, &row.sold);
        y.rows += 1;
        let totals = match row.term {
            Term::Short => &mut y.short,
            Term::Long => &mut y.long,
        };
        totals[0] = add(&totals[0], &row.proceeds)?;
        totals[1] = add(&totals[1], &row.cost)?;
        totals[2] = add(&totals[2], &row.gain)?;
    }
    for item in income {
        let y = slot(&mut years, &item.date);
        let total = y
            .income_by_kind
            .entry(item.kind.clone())
            .or_insert_with(Decimal::zero);
        *total = add(total, &item.value)?;
        y.income = add(&y.income, &item.value)?;
    }
    for fee in fees {
        let y = slot(&mut years, &fee.date);
        y.fees += 1;
        y.fee_cost = add(&y.fee_cost, &fee.cost)?;
    }
    Ok(years.into_values().collect())
}

pub(super) fn project(
    input: &LedgerRequest,
    result: &LedgerResponse,
    display: &Display,
    out: &mut Figures,
) -> EngineResult<()> {
    if !matches!(input.policy.country, super::super::request::Country::Us {}) {
        return Ok(());
    }
    let mut dates = BTreeMap::new();
    for row in &input.rows {
        let ts = Timestamp::from_input(&row.ts.input())?;
        dates.insert(&row.id, (row, utc_date(ts.us).iso()));
    }
    let mut sales = vec![];
    let mut income = vec![];
    let mut fees = vec![];
    for entry in &result.entries {
        let EntryOut::Realized(e) = entry else {
            continue;
        };
        let (row, day) = dates.get(&e.row).ok_or_else(invalid)?;
        let wallet = display.wallet(&e.wallet);
        let quantity = e.quantity.0.copy_abs();
        let asset = e.asset.clone();
        let transaction_id = e.row.clone();
        let date = day.clone();
        match e.entry_type {
            EntryType::Fee | EntryType::TransferFee => {
                out.push(
                    "us_network_fees",
                    vec![
                        date.clone(),
                        wallet.clone(),
                        asset.clone(),
                        fixed(&quantity, 8)?,
                        fiat(&e.cost_basis.0)?,
                    ],
                );
                fees.push(Fee {
                    transaction_id,
                    wallet,
                    asset,
                    date,
                    quantity,
                    cost: e.cost_basis.0.clone(),
                });
            }
            _ if row.taxability_off => continue,
            EntryType::Income => {
                out.push(
                    "us_income",
                    vec![
                        date.clone(),
                        wallet.clone(),
                        asset.clone(),
                        fixed(&quantity, 8)?,
                        fiat(&e.proceeds.0)?,
                    ],
                );
                income.push(Income {
                    transaction_id,
                    wallet,
                    asset,
                    date,
                    kind: row.kind.clone(),
                    quantity,
                    value: e.proceeds.0.clone(),
                });
            }
            EntryType::Disposal => {
                let mut days = std::collections::BTreeSet::new();
                for lot in e.fragments.iter().filter_map(|f| f.lot.as_ref()) {
                    days.insert(&dates.get(&lot.row).ok_or_else(invalid)?.1);
                }
                let acquired = if days.len() == 1 {
                    days.first().ok_or_else(invalid)?.to_string()
                } else {
                    "VARIOUS".into()
                };
                let term = if e.capital_gains_type == "long" {
                    Term::Long
                } else {
                    Term::Short
                };
                let year = year_of(day);
                let code = boxes(year).map_or(
                    "—",
                    |(short, long)| if term == Term::Long { long } else { short },
                );
                let mut line = vec![year.to_string(), term.code().into(), code.into()];
                // This schedule prints the quantity and asset together
                // in the description column, omitted in privacy mode.
                if !display.private {
                    line.push(format!("{} {}", fixed(&quantity, 8)?, asset));
                }
                line.extend([
                    acquired.clone(),
                    date.clone(),
                    fiat(&e.proceeds.0)?,
                    fiat(&e.cost_basis.0)?,
                    fiat(&e.gain_loss.0)?,
                    wallet.clone(),
                ]);
                out.push("form_8949", line);
                sales.push(Row {
                    transaction_id,
                    wallet,
                    asset,
                    quantity,
                    acquired,
                    sold: date,
                    proceeds: e.proceeds.0.clone(),
                    cost: e.cost_basis.0.clone(),
                    gain: e.gain_loss.0.clone(),
                    term,
                });
            }
            _ => return Err(invalid()),
        }
    }
    for year in years(&sales, &income, &fees)? {
        let codes = year.boxes();
        let (short, long) = codes.unwrap_or(("—", "—"));
        let mut line = vec![
            year.year.to_string(),
            if codes.is_some() {
                "supported"
            } else {
                "unknown"
            }
            .into(),
        ];
        for (code, amounts) in [(short, &year.short), (long, &year.long)] {
            line.extend([
                code.into(),
                fiat(&amounts[0])?,
                fiat(&amounts[1])?,
                if codes.is_some() {
                    fiat(&amounts[2])?
                } else {
                    "—".into()
                },
            ]);
        }
        line.extend([
            fiat(&year.income)?,
            fiat(&year.fee_cost)?,
            year.digital_asset_question().to_string(),
        ]);
        out.push("schedule_d", line);
    }
    Ok(())
}
