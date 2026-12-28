//! Germany's additional rows use Berlin dates and include fees as disposals.
use super::*;
use crate::engine::Rules;
use crate::time::Timestamp;
use kassiber_tax_countries::{
    calendar::Date,
    tables,
    years::{Lookup, Schedule},
};
use std::collections::BTreeSet;

/// A year's figure measured against an exemption limit (Freigrenze): the
/// whole figure is taxable once it reaches the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Nothing to report.
    None,
    /// A net loss.
    Loss,
    /// Below the limit: exempt.
    Exempt,
    /// At or above the limit: all of it is taxable.
    Taxable,
}

/// `total` against the exemption limit `limit`, and the figure that
/// counts: all of it once taxable, the loss itself (a loss only offsets
/// the same kind of gains), nothing below the limit.
pub fn exemption_limit(total: &Decimal, limit: &Decimal) -> (Limit, Decimal) {
    if total.is_zero() {
        (Limit::None, Decimal::zero())
    } else if total.is_negative() {
        (Limit::Loss, total.clone())
    } else if total < limit {
        (Limit::Exempt, Decimal::zero())
    } else {
        (Limit::Taxable, total.clone())
    }
}

fn verdict(schedule: &Schedule, year: i32, total: &Decimal) -> EngineResult<[String; 3]> {
    let date = Date::new(year, 1, 1).ok_or_else(invalid)?;
    let Lookup::Value(limit) = schedule.at(date) else {
        return Ok(["—".into(), "unknown".into(), "—".into()]);
    };
    let limit = limit.parse::<Decimal>()?;
    let (result, amount) = exemption_limit(total, &limit);
    let status = match result {
        Limit::None => "none",
        Limit::Loss => "loss",
        Limit::Exempt => "exempt_freigrenze",
        Limit::Taxable => "taxable",
    };
    Ok([fiat(&limit)?, status.into(), fiat(&amount)?])
}

pub(super) fn project(
    input: &LedgerRequest,
    result: &LedgerResponse,
    display: &Display,
    out: &mut Figures,
) -> EngineResult<()> {
    use crate::ledger::{form::Filler, request::Country};
    let Country::Rules(spec) = &input.policy.country else {
        return Ok(());
    };
    let Some(filler @ Filler::Germany) = Filler::of(&input.policy.country) else {
        return Ok(());
    };
    let rules = Rules::from_spec(spec)?;
    let mut dates = BTreeMap::new();
    for row in &input.rows {
        dates.insert(
            &row.id,
            (
                row,
                rules.local_date(&Timestamp::from_input(&row.ts.input())?)?,
            ),
        );
    }
    let at = |id: &String| dates.get(id).copied().ok_or_else(invalid);
    let mut forms = BTreeMap::new();
    let mut changes = BTreeMap::new();
    for entry in &result.entries {
        let (id, wallet, asset, quantity) = match entry {
            EntryOut::Acquisition(e) => (&e.row, &e.wallet, &e.asset, e.quantity.0.clone()),
            EntryOut::TransferLeg(e) => {
                let audit = result.intra_audit.get(e.audit).ok_or_else(invalid)?;
                let pair = input.intra_pairs.get(audit.pair).ok_or_else(invalid)?;
                let outbound = e.entry_type == EntryType::TransferOut;
                let row = at(if outbound { &pair.out } else { &pair.inbound })?.0;
                let wallet = input
                    .wallets
                    .iter()
                    .find(|w| w.id == row.wallet_id)
                    .and_then(|w| w.label.as_ref())
                    .ok_or_else(invalid)?;
                (
                    &pair.out,
                    wallet,
                    &row.asset,
                    if outbound {
                        num::neg(&audit.sent.0)?
                    } else {
                        audit.received.0.clone()
                    },
                )
            }
            EntryOut::Realized(e) => {
                let (row, date) = at(&e.row)?;
                if !row.taxability_off || filler.states(e) {
                    let (form, outside) = forms
                        .entry(date.year)
                        .or_insert_with(|| (filler.blank(date.year), num::zero()));
                    filler.add(form, e, row)?;
                    let wallet = display.wallet(&e.wallet);
                    if e.entry_type == EntryType::Income {
                        let section = if matches!(row.kind.as_str(), "mining" | "mining_reward") {
                            "mining_classification_required"
                        } else {
                            "p22_3"
                        };
                        out.push(
                            "income_sections",
                            vec![
                                date.iso(),
                                section.into(),
                                wallet,
                                e.asset.clone(),
                                fixed(&e.quantity.0.copy_abs(), 8)?,
                                fiat(&e.proceeds.0)?,
                            ],
                        );
                    } else {
                        let taxable = e.capital_gains_type != "long";
                        if !taxable {
                            *outside = num::add(outside, &e.gain_loss.0)?;
                        }
                        for fragment in &e.fragments {
                            let acquired = match &fragment.lot {
                                None => "—".to_string(),
                                Some(lot) => at(&lot.row)?.1.iso(),
                            };
                            let expenses = match &fragment.expenses {
                                Some(n) => n.0.clone(),
                                None => num::sub(
                                    &num::sub(&fragment.proceeds.0, &fragment.cost_basis.0)?,
                                    &fragment.gain_loss.0,
                                )?,
                            };
                            let quantity = fragment
                                .crypto_amount
                                .0
                                .copy_abs()
                                .quantize(-11, &num::CTX)?;
                            out.push(
                                "p23_disposals",
                                vec![
                                    date.year.to_string(),
                                    date.iso(),
                                    wallet.clone(),
                                    e.asset.clone(),
                                    fixed(&quantity, 8)?,
                                    acquired,
                                    taxable.to_string(),
                                    taxable.to_string(),
                                    fiat(&fragment.proceeds.0)?,
                                    fiat(&fragment.cost_basis.0)?,
                                    fiat(&expenses)?,
                                    fiat(&fragment.gain_loss.0)?,
                                ],
                            );
                        }
                    }
                }
                if matches!(e.entry_type, EntryType::Income | EntryType::TransferFee) {
                    continue;
                }
                (&e.row, &e.wallet, &e.asset, e.quantity.0.clone())
            }
        };
        let delta = changes
            .entry((at(id)?.1.year, wallet, asset))
            .or_insert_with(num::zero);
        *delta = num::add(delta, &quantity)?;
    }
    let mut years = BTreeSet::new();
    for (year, (form, outside)) in forms {
        years.extend([year - 1, year]);
        let mut sales = vec![year.to_string()];
        for key in ["proceeds", "cost_basis", "expenses", "gain_loss"] {
            sales.push(fiat(&form[key].0)?);
        }
        sales.extend(verdict(
            &tables::DE_P23_FREIGRENZE,
            year,
            &form["gain_loss"].0,
        )?);
        sales.push(fiat(&outside)?);
        out.push("anlage_so", sales);
        let mut income = vec![year.to_string(), fiat(&form["services"].0)?];
        income.extend(verdict(
            &tables::DE_P22_3_FREIGRENZE,
            year,
            &form["services"].0,
        )?);
        income.push(fiat(&form["mining"].0)?);
        out.push("anlage_so_leistungen", income);
    }
    let mut changes = changes.into_iter().peekable();
    let mut held = BTreeMap::new();
    for year in years {
        while changes.peek().is_some_and(|((y, _, _), _)| *y <= year) {
            let ((_, wallet, asset), delta) = changes.next().ok_or_else(invalid)?;
            let balance = held.entry((wallet, asset)).or_insert_with(num::zero);
            *balance = num::add(balance, &delta)?;
        }
        for ((wallet, asset), q) in &held {
            if q.is_positive() {
                out.push(
                    "year_end_holdings",
                    vec![
                        format!("{year:04}-12-31"),
                        display.wallet(wallet),
                        (*asset).clone(),
                        fixed(q, 8)?,
                    ],
                );
            }
        }
    }
    Ok(())
}
