//! What the engine's entries put on a country's tax form, by year.
//!
//! Reports print these figures and a Kassiber Proof returns them, so both use
//! this one mapping. It classifies nothing: the engine did.

use std::collections::BTreeMap;

use crate::austria::AtCategory;
use crate::decimal::{Context, Rounding};
use crate::error::EngineResult;
use crate::manifest::EntryType;
use crate::model::{Dec, FeeUnits, Holding};
use crate::num;

use super::request::{Country, Row};
use super::response::RealizedOut;

/// A form's figures by the name of their field, in the book's currency.
pub type Form = BTreeMap<&'static str, Dec>;

/// The first year with crypto fields on Austria's E 1kv.
pub const E1KV_FIRST_YEAR: i32 = 2022;

/// Austria's field for an entry of `category`: E 1kv 172, 174 and 176, and
/// E 1 801. None for an entry no field states.
pub fn kennzahl(category: &str) -> Option<&'static str> {
    const FIELDS: [(AtCategory, &str); 5] = [
        (AtCategory::IncomeGeneral, "172"),
        (AtCategory::IncomeCapitalYield, "172"),
        (AtCategory::NeuGain, "174"),
        (AtCategory::NeuLoss, "176"),
        (AtCategory::AltSpekulation, "801"),
    ];
    let field = FIELDS.iter().find(|(known, _)| known.as_str() == category);
    field.map(|(_, code)| *code)
}

/// The countries whose form the engine's entries fill.
pub(super) enum Filler {
    /// E 1kv and E 1. Each entry is rounded to the cent and then added.
    Austria,
    /// Anlage SO: sales within the one-year period with their costs, and
    /// income from services. Block rewards wait for a classification.
    Germany,
}

impl Filler {
    pub(super) fn of(country: &Country) -> Option<Self> {
        match country {
            Country::At { .. } => Some(Self::Austria),
            // Of all countries only Germany has both rules.
            Country::Rules(rules)
                if rules.fee_units == FeeUnits::DisposalBeforeSale
                    && rules.holding == Holding::MoreThanOneYear =>
            {
                Some(Self::Germany)
            }
            _ => None,
        }
    }

    /// Whether the form may state `entry` although no total counts it.
    pub(super) fn states(&self, entry: &RealizedOut) -> bool {
        let fee = matches!(entry.entry_type, EntryType::Fee | EntryType::TransferFee);
        matches!(self, Self::Germany) && fee
    }

    pub(super) fn blank(&self, year: i32) -> Form {
        let fields: &[&str] = match self {
            Self::Austria if year < E1KV_FIRST_YEAR => &["801"],
            Self::Austria => &["172", "174", "176", "801"],
            Self::Germany => &[
                "proceeds",
                "cost_basis",
                "expenses",
                "gain_loss",
                "services",
                "mining",
            ],
        };
        fields
            .iter()
            .map(|name| (*name, Dec(num::zero())))
            .collect()
    }

    /// Adds what `entry` puts on the form. A field `form` does not have is
    /// not on that year's form.
    pub(super) fn add(&self, form: &mut Form, entry: &RealizedOut, row: &Row) -> EngineResult<()> {
        let fee = matches!(entry.entry_type, EntryType::Fee | EntryType::TransferFee);
        let income = entry.entry_type == EntryType::Income;
        let mut put = |field: &str, value: &crate::decimal::Decimal| -> EngineResult<()> {
            if let Some(sum) = form.get_mut(field) {
                *sum = Dec(num::add(&sum.0, value)?);
            }
            Ok(())
        };
        match self {
            Self::Austria => {
                let category = entry.at_category.as_deref().unwrap_or_default();
                let Some(field) = kennzahl(category).filter(|_| !fee && !row.taxability_off) else {
                    return Ok(());
                };
                let cents = Context::new(32, Rounding::HalfUp);
                let mut amount = entry.gain_loss.0.clone();
                // The form states a loss without its sign.
                if field == "176" && amount.signum() == std::cmp::Ordering::Less {
                    amount = num::neg(&amount)?;
                }
                put(field, &amount.quantize(-2, &cents)?)
            }
            Self::Germany if row.taxability_off && !fee => Ok(()),
            Self::Germany if income => {
                let mining = matches!(row.kind.as_str(), "mining" | "mining_reward");
                let field = if mining { "mining" } else { "services" };
                put(field, &entry.proceeds.0)
            }
            Self::Germany if entry.capital_gains_type == "long" => Ok(()),
            Self::Germany => {
                let expenses = match &entry.expenses {
                    Some(expenses) => expenses.0.clone(),
                    None => num::sub(
                        &num::sub(&entry.proceeds.0, &entry.cost_basis.0)?,
                        &entry.gain_loss.0,
                    )?,
                };
                put("proceeds", &entry.proceeds.0)?;
                put("cost_basis", &entry.cost_basis.0)?;
                put("expenses", &expenses)?;
                put("gain_loss", &entry.gain_loss.0)
            }
        }
    }
}
