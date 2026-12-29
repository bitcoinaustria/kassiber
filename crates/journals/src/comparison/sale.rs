//! One sale in the report's calendar, independent of the change list and
//! reference limits on the general comparison. Never identifies lots from
//! amounts, transaction labels or relative positions in two ledgers.
use super::*;
use kassiber_reports::tax_years::Cut;
use kassiber_tax_core::{
    ledger::request::{Method, Row},
    model::PoolScope,
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    sale_year: i64,
    index: usize,
    /// The sale shown before. It keeps its place when others came or went.
    #[serde(default)]
    row: Option<String>,
}

type Index<'a> = BTreeMap<&'a str, &'a Row>;

pub(super) fn explain(
    selection: Selection,
    cut: Cut<'_>,
    request: &LedgerRequest,
    active: &LedgerResponse,
) -> Result<Value> {
    let ids: BTreeSet<_> = active
        .entries
        .iter()
        .filter_map(|e| match e {
            EntryOut::Realized(d) if d.entry_type == EntryType::Disposal && d.is_sale => {
                Some(d.row.as_str())
            }
            _ => None,
        })
        .collect();
    let mut sales = Vec::new();
    for row in &request.rows {
        if !row.taxability_off
            && ids.contains(row.id.as_str())
            && cut.year(row.ts.raw())? == Some(selection.sale_year)
        {
            sales.push(row);
        }
    }
    let index = match &selection.row {
        Some(id) => (sales.iter().position(|row| row.id.as_str() == id))
            .unwrap_or_else(|| selection.index.min(sales.len().saturating_sub(1))),
        None => selection.index,
    };
    let mut result = json!({"year":selection.sale_year,"count":sales.len(),"index":index});
    let Some(row) = sales.get(index) else {
        return if index == 0 {
            Ok(result)
        } else {
            Err(invalid("Sale unavailable."))
        };
    };
    result["row"] = json!(row.id.as_str());
    let index: Index = request.rows.iter().map(|r| (r.id.as_str(), r)).collect();
    result["date"] = json!(cut.date(row.ts.raw())?);
    result["clock"] = json!(activity::clock(
        row.ts.raw(),
        cut.zone,
        result["date"].as_str().unwrap_or_default()
    ));
    result["wallet_id"] = json!(row.wallet_id);
    result["asset"] = json!(row.asset);
    let lots = matches!(
        request.policy.method,
        Some(Method::Fifo | Method::Lifo | Method::Hifo | Method::Lofo)
    );
    let project = |ledger: &LedgerResponse| figures(ledger, row, &index, cut, lots);
    let (before, gain) = project(active)?;
    result["active"] = before;
    // Keep the actual sale readable even when the other scope is unsupported
    // or leaves a wallet short. No fallback to a different accounting method.
    let pool = match request.policy.pool_scope {
        PoolScope::Global => PoolScope::Wallet,
        PoolScope::Wallet => PoolScope::Global,
        PoolScope::GlobalThenWallet => return Ok(result),
    };
    let rule: Variant = serde_json::from_value(json!({"name":"Scope","pool":pool}))
        .map_err(|_| invalid("Invalid scope."))?;
    if let Ok(other) = kassiber_tax_core::sequential(|| scenarios::replay(request, &rule)) {
        if other.ledger.quarantines.is_empty() && other.adjustments.is_empty() {
            if let Ok((after, alt_gain)) = project(&other.ledger) {
                if after["quantity"] == result["active"]["quantity"] {
                    result["delta"] = json!(amount(&alt_gain.sub(&gain, &Context::RP2)?)?);
                    result["trial"] = after;
                    result["scope"] = json!(pool);
                }
            }
        }
    }
    Ok(result)
}

// A single disposal may be split across holding periods or Austrian regimes.
fn figures(
    ledger: &LedgerResponse,
    row: &Row,
    index: &Index<'_>,
    cut: Cut<'_>,
    lots: bool,
) -> Result<(Value, Decimal)> {
    let mut total = [const { None }; 5];
    let mut parts = vec![];
    let mut count = 0;
    for entry in &ledger.entries {
        let EntryOut::Realized(d) = entry else {
            continue;
        };
        if !d.is_sale
            || d.entry_type != EntryType::Disposal
            || d.row != row.id
            || d.asset != row.asset
        {
            continue;
        }
        for (sum, value) in total.iter_mut().zip([
            Some(&d.quantity),
            Some(&d.proceeds),
            Some(&d.cost_basis),
            Some(&d.gain_loss),
            d.expenses.as_ref(),
        ]) {
            if let Some(value) = value {
                let n = sum.get_or_insert_with(Decimal::zero);
                *n = n.add(&value.0, &Context::RP2)?;
            }
        }
        if lots {
            for f in &d.fragments {
                count += 1;
                if parts.len() >= 100 {
                    continue;
                }
                let origin = f.lot.as_ref().and_then(|l| index.get(l.row.as_str()));
                parts.push(
                    json!({"row":origin.map(|r|&r.id),"wallet_id":origin.map(|r|&r.wallet_id),
                    "date":origin.map(|r|cut.date(r.ts.raw())).transpose()?,
                    "quantity":amount(&f.crypto_amount.0)?,"basis":amount(&f.cost_basis.0)?}),
                );
            }
        }
    }
    let [Some(quantity), Some(proceeds), Some(basis), Some(gain), expenses] = total else {
        return Err(invalid("Sale unavailable."));
    };
    let mut remaining = Decimal::zero();
    for h in &ledger.holdings {
        remaining = remaining.add(&h.cost_basis.0, &Context::RP2)?;
    }
    let calculated = proceeds
        .sub(&basis, &Context::RP2)?
        .sub(expenses.as_ref().unwrap_or(&Decimal::zero()), &Context::RP2)?;
    Ok((
        json!({"quantity":amount(&quantity.abs(&Context::RP2)?)?,"proceeds":amount(&proceeds)?,"basis":amount(&basis)?,
        "expenses":expenses.as_ref().map(amount).transpose()?,"gain":amount(&gain)?,"simple":calculated==gain,
        "lots":parts,"truncated":count>parts.len(),"remaining":amount(&remaining)?}),
        gain,
    ))
}
