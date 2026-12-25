//! What customers paid the owner's business in a year, and what it paid back.
//!
//! Both figures are the values the journal booked: a payment its acquisition
//! value, a refund its proceeds. Those are the value of the sale it undoes in
//! an Austrian book, else the day's value, which leaves nothing of an undone
//! sale once the gain on its coins is counted. No crypto form field states
//! them (docs/reference/tax.md#customer-payments-and-refunds).
use super::*;
use crate::tax_years::Cut;
use kassiber_transactions::{kinds, refunds};

pub(super) struct Year {
    pub received: Decimal,
    pub refunded: Decimal,
    pub payments: Vec<Value>,
    pub refunds: Vec<Value>,
    /// Refunds of payments that are not booked as customer payments.
    pub without_revenue: Vec<Value>,
}

impl Year {
    pub fn is_empty(&self) -> bool {
        self.payments.is_empty() && self.refunds.is_empty() && self.without_revenue.is_empty()
    }
}

/// The book's customer payments and refunds in its tax year `year`.
pub(super) fn year(conn: &Connection, id: &str, year: i64, cut: Cut<'_>) -> Result<Year> {
    let mut found = Year {
        received: Decimal::zero(),
        refunded: Decimal::zero(),
        payments: vec![],
        refunds: vec![],
        without_revenue: vec![],
    };
    let entries = rows(
        conn,
        &format!(
            "SELECT je.occurred_at,je.entry_type,je.transaction_id,je.fiat_value,je.fiat_value_exact,
                je.proceeds,je.proceeds_exact
             FROM journal_entries je JOIN transactions t ON t.id=je.transaction_id
             WHERE je.profile_id=?1
               AND (je.entry_type='acquisition' AND {KIND}='{}' OR je.entry_type='disposal' AND {KIND}='{}')
             ORDER BY je.occurred_at,je.created_at,je.id",
            kinds::CUSTOMER_PAYMENT,
            kinds::REFUND,
            KIND = refunds::KIND
        ),
        [id],
    )?;
    if entries.is_empty() {
        return Ok(found);
    }
    let unbooked = refunds::without_revenue(conn, id)?;
    for entry in entries {
        if cut.year(&text(&entry, "occurred_at"))? != Some(year) {
            continue;
        }
        let tx = value(&entry, "transaction_id").clone();
        let (sum, ids, key) = if text(&entry, "entry_type") == "acquisition" {
            (&mut found.received, &mut found.payments, "fiat_value")
        } else if unbooked.contains(&text(&entry, "transaction_id")) {
            if !found.without_revenue.contains(&tx) {
                found.without_revenue.push(tx);
            }
            continue;
        } else {
            (&mut found.refunded, &mut found.refunds, "proceeds")
        };
        *sum = sum
            .add(&crate::layer_reads::exact(&entry, key)?, &DECIMAL)
            .map_err(arithmetic)?;
        // One payment can book several entries, one per tax regime.
        if !ids.contains(&tx) {
            ids.push(tx);
        }
    }
    Ok(found)
}

fn money(sum: &Decimal) -> Result<Value> {
    let cents = Context::new(32, Rounding::HalfUp);
    float(&sum.quantize(-2, &cents).map_err(arithmetic)?)
}

/// The desktop report's section, absent in a year without either.
pub(super) fn section(
    conn: &Connection,
    id: &str,
    year_number: i64,
    cut: Cut<'_>,
) -> Result<Option<Value>> {
    let found = year(conn, id, year_number, cut)?;
    if found.is_empty() {
        return Ok(None);
    }
    let revenue = found
        .received
        .sub(&found.refunded, &DECIMAL)
        .map_err(arithmetic)?;
    // Like the breakdown, a long list of ids is left out and only counted.
    let links = |ids: &[Value]| {
        let (count, ids) = gains_desktop::link_ids(ids);
        dict([("count", Value::Int(count.into())), ("transactionIds", ids)])
    };
    Ok(Some(dict([
        ("receivedEur", money(&found.received)?),
        ("refundedEur", money(&found.refunded)?),
        ("netEur", money(&revenue)?),
        ("payments", links(&found.payments)),
        ("refunds", links(&found.refunds)),
        ("withoutRevenue", links(&found.without_revenue)),
    ])))
}
