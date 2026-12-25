//! What a full report prints as realized, by year.
//!
//! A report adds up sales and income. It leaves out entries the user marked
//! as not taxable and Austria's neutral swaps, and it does not count what a
//! fee paid in the asset realizes. Those gains are given apart.
//!
//! The totals of a Kassiber Proof come from here, inside the proof and
//! outside of it, so both can only mean the same.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::austria::AtCategory;
use crate::error::{EngineError, EngineResult};
use crate::manifest::EntryType;
use crate::model::Dec;
use crate::num;
use crate::time::Timestamp;

use super::form::{Filler, Form};
use super::request::{Country, LedgerRequest, Row, Ts};
use super::response::{EntryOut, LedgerResponse};
use super::run::Book;

/// One year's sums.
#[derive(Clone, Debug, Serialize)]
pub struct YearOut {
    /// The tax year, named by the year of its first day.
    pub year: i32,
    pub proceeds: Dec,
    pub cost_basis: Dec,
    pub gain_loss: Dec,
    /// What fees paid in the asset realized. No part of the sums above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fees: Option<Dec>,
    /// What the year puts on the tax form, for a country whose form we fill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
}

/// The years of `response` with a sale, income or a fee that realized
/// something, oldest first.
pub fn realized(request: &LedgerRequest, response: &LedgerResponse) -> EngineResult<Vec<YearOut>> {
    let book = Book::new(request)?;
    let rows: HashMap<&str, &Row> = request.rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let year = |row: &Row| -> EngineResult<i32> {
        match (&request.policy.country, &row.ts) {
            // Austria counts by its own calendar, whatever zone a row names.
            (Country::At { .. }, Ts::Parsed(ts)) => ts
                .vienna_date
                .as_deref()
                .and_then(|date| date.split('-').next()?.parse().ok())
                .ok_or_else(|| EngineError::value(format!("no Vienna date for {}", ts.raw))),
            _ => book
                .country
                .tax_year(&Timestamp::from_input(&row.ts.input())?),
        }
    };
    let filler = Filler::of(&request.policy.country);
    let mut years: BTreeMap<i32, YearOut> = BTreeMap::new();
    for entry in &response.entries {
        let EntryOut::Realized(entry) = entry else {
            continue;
        };
        let row = rows
            .get(entry.row.as_str())
            .ok_or_else(|| EngineError::request(format!("unknown row {:?}", entry.row)))?;
        let fee = matches!(entry.entry_type, EntryType::Fee | EntryType::TransferFee);
        let left_out = row.taxability_off
            || entry.at_category.as_deref() == Some(AtCategory::NeuSwap.as_str())
            || (fee && entry.gain_loss.0 == num::zero());
        // A German form states a paid fee as a sale even without a gain.
        if left_out && filler.as_ref().is_none_or(|filler| !filler.states(entry)) {
            continue;
        }
        let year = year(row)?;
        let sums = years.entry(year).or_insert_with(|| YearOut {
            year,
            proceeds: Dec(num::zero()),
            cost_basis: Dec(num::zero()),
            gain_loss: Dec(num::zero()),
            fees: None,
            form: filler.as_ref().map(|filler| filler.blank(year)),
        });
        if let (Some(filler), Some(form)) = (&filler, &mut sums.form) {
            filler.add(form, entry, row)?;
        }
        if left_out {
            continue;
        }
        if fee {
            let before = sums.fees.take().map_or_else(num::zero, |fees| fees.0);
            sums.fees = Some(Dec(num::add(&before, &entry.gain_loss.0)?));
            continue;
        }
        for (sum, value) in [
            (&mut sums.proceeds, &entry.proceeds),
            (&mut sums.cost_basis, &entry.cost_basis),
            (&mut sums.gain_loss, &entry.gain_loss),
        ] {
            *sum = Dec(num::add(&sum.0, &value.0)?);
        }
    }
    Ok(years.into_values().collect())
}

/// The answer of a proof: every year's sums, or the form of one `year` alone.
/// It holds what the document prints and no more: who gets one year's form
/// learns nothing about another year, and Austria's full report has no form.
pub fn answer(
    request: &LedgerRequest,
    mut years: Vec<YearOut>,
    year: Option<i32>,
) -> serde_json::Result<serde_json::Value> {
    let Some(only) = year else {
        if matches!(request.policy.country, Country::At { .. }) {
            years.iter_mut().for_each(|year| year.form = None);
        }
        return serde_json::to_value(years);
    };
    let form = years.into_iter().find(|y| y.year == only);
    let form = form.and_then(|y| y.form);
    Ok(form.map_or_else(
        || serde_json::json!([]),
        |form| serde_json::json!([{"year": only, "form": form}]),
    ))
}
