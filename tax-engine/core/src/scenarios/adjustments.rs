//! Two explicit planning models for uncomplicated generic buy/sell books.
//! The journal and the matches that supplied their inputs stay unchanged.
use super::{invalid, run, EngineResult, LedgerRequest, LedgerResponse, Variant};
use crate::decimal::Decimal;
use crate::ledger::response::{EntryOut, RealizedOut};
use crate::num::{add, div, mul, sub, zero};
use crate::time::Timestamp;
use std::collections::{BTreeMap, HashMap};

pub struct Adjustment {
    pub row: String,
    pub year: i32,
    /// On these fee-free books, recognizing more gain leaves exactly the
    /// same additional amount of basis for the future.
    pub gain_delta: Decimal,
    pub basis: Decimal,
    pub gain: Decimal,
    pub replacements: Vec<String>,
}

struct Purchase<'a> {
    row: &'a str,
    instant: i64,
    units: Decimal,
    available: Decimal,
    added_basis: Decimal,
}

#[derive(Default)]
struct Sale<'a> {
    legs: Vec<&'a RealizedOut>,
}

pub(super) fn calculate(
    r: &LedgerRequest,
    out: &LedgerResponse,
    v: &Variant,
) -> EngineResult<Vec<Adjustment>> {
    if v.portfolio_values.is_empty() && v.defer_loss_days.is_none() {
        return Ok(vec![]);
    }
    let country = run::engine_country(&r.policy.country)?;
    let mut order = BTreeMap::new();
    for row in &r.rows {
        let ts = Timestamp::from_input(&row.ts.input())?;
        if order
            .insert(ts.us, (&row.id, country.tax_year(&ts)?))
            .is_some()
        {
            return Err(invalid(
                "Portfolio and replacement calculations require unambiguous event times.",
            ));
        }
    }
    let mut buys = HashMap::new();
    let mut sales = HashMap::<_, Sale>::new();
    for entry in &out.entries {
        match entry {
            EntryOut::Acquisition(a) => {
                buys.insert(&a.row, a);
            }
            EntryOut::Realized(d) => sales.entry(&d.row).or_default().legs.push(d),
            _ => return Err(invalid("Unsupported portfolio movement.")),
        }
    }
    let portfolio = !v.portfolio_values.is_empty();
    if portfolio
        && (sales.len() != v.portfolio_values.len()
            || sales.keys().any(|id| !v.portfolio_values.contains_key(*id)))
    {
        return Err(invalid("Provide the entire portfolio market value immediately before every sale, keyed by its row ID."));
    }
    let mut purchases = HashMap::<&str, Vec<Purchase>>::new();
    let mut indices = HashMap::new();
    for (&instant, &(id, _)) in &order {
        if let Some(b) = buys.get(id) {
            let lots = purchases.entry(&b.asset).or_default();
            indices.insert(id, lots.len());
            lots.push(Purchase {
                row: id,
                instant,
                units: b.quantity.0.clone(),
                available: b.quantity.0.clone(),
                added_basis: zero(),
            });
        }
    }
    let mut pool = zero();
    let mut adjustments = vec![];
    for (instant, (id, year)) in order {
        if let Some(b) = buys.get(id) {
            pool = add(&pool, &b.fiat_value.0)?;
            continue;
        }
        let sale = sales
            .get(id)
            .ok_or_else(|| invalid("An event is not a priced sale or purchase."))?;
        let mut original = zero();
        let mut proceeds = zero();
        let mut delta = zero();
        let mut replacements = Vec::new();
        for d in &sale.legs {
            original = add(&original, &d.cost_basis.0)?;
            proceeds = add(&proceeds, &d.proceeds.0)?;
            if let Some(days) = v.defer_loss_days {
                let lots = purchases
                    .get_mut(d.asset.as_str())
                    .ok_or_else(|| invalid("Missing acquisition."))?;
                for f in &d.fragments {
                    let source = f
                        .lot
                        .as_ref()
                        .and_then(|l| indices.get(&l.row))
                        .and_then(|i| lots.get_mut(*i))
                        .ok_or_else(|| invalid("Missing source lot."))?;
                    // A partial replacement spreads its extra cost over its
                    // purchase. The final slice takes any decimal remainder.
                    let carried = if source.units == f.crypto_amount.0 {
                        source.added_basis.clone()
                    } else {
                        div(
                            &mul(&source.added_basis, &f.crypto_amount.0)?,
                            &source.units,
                        )?
                    };
                    source.units = sub(&source.units, &f.crypto_amount.0)?;
                    source.added_basis = sub(&source.added_basis, &carried)?;
                    delta = sub(&delta, &carried)?;
                    let loss = sub(&carried, &f.gain_loss.0)?;
                    if !loss.is_positive() {
                        continue;
                    }
                    let mut needed = f.crypto_amount.0.clone();
                    let mut left = loss;
                    let first = lots.partition_point(|p| p.instant <= instant);
                    for replacement in &mut lots[first..] {
                        if needed.is_zero()
                            || i128::from(replacement.instant) - i128::from(instant)
                                > i128::from(days) * 86_400_000_000
                        {
                            break;
                        }
                        if replacement.available.is_zero() {
                            continue;
                        }
                        let qty = needed.clone().min(replacement.available.clone());
                        let deferred = if qty == needed {
                            left.clone()
                        } else {
                            div(&mul(&left, &qty)?, &needed)?
                        };
                        replacement.available = sub(&replacement.available, &qty)?;
                        replacement.added_basis = add(&replacement.added_basis, &deferred)?;
                        delta = add(&delta, &deferred)?;
                        needed = sub(&needed, &qty)?;
                        left = sub(&left, &deferred)?;
                        replacements.push(replacement.row.to_owned());
                    }
                }
            }
        }
        if portfolio {
            let value = &v.portfolio_values[id];
            if value.len() > 48 || !value.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
                return Err(invalid(
                    "Use positive decimal strings for portfolio values.",
                ));
            }
            let market = value
                .parse::<Decimal>()
                .map_err(|_| invalid("Invalid portfolio market value."))?;
            if !market.is_positive() || market < proceeds {
                return Err(invalid("Portfolio market value must cover the sale."));
            }
            let basis = if market == proceeds {
                pool.clone()
            } else {
                div(&mul(&pool, &proceeds)?, &market)?
            };
            pool = sub(&pool, &basis)?;
            delta = sub(&original, &basis)?;
        }
        let basis = sub(&original, &delta)?;
        let gain = sub(&proceeds, &basis)?;
        adjustments.push(Adjustment {
            row: id.clone(),
            year,
            gain_delta: delta,
            basis,
            gain,
            replacements,
        });
    }
    if portfolio && out.holdings.is_empty() && !pool.is_zero() {
        return Err(invalid(
            "The final sale leaves portfolio cost without any holdings.",
        ));
    }
    Ok(adjustments)
}
