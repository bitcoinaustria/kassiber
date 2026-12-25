//! Which customer payment a refund pays back.
//!
//! BTCPay names the refunded invoice, so its payouts find their payments by
//! themselves. For any other refund the owner picks the payment, stored as the
//! audited edit field [`FIELD`]: the last edit counts, and undo restores the
//! one before. A link moves no coins. It decides whether the refund lowers the
//! revenue, and an Austrian book undoes the sale it names
//! (docs/reference/tax.md#customer-payments-and-refunds).
use crate::{
    documents::{text, value},
    kinds,
    sql::{rows, string, Result, Scope},
};
use kassiber_envelope::{dict, s, set, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::{params, Connection};
use std::collections::{BTreeMap, BTreeSet};

pub const FIELD: &str = "refund_of";

/// A transaction's kind as the books read it.
pub const KIND: &str =
    "replace(lower(trim(COALESCE(NULLIF(trim(t.kind_override),''),t.kind,''))),'-','_')";

/// The payments BTCPay records for the invoice a refund payout names.
const BTCPAY: &str = "SELECT DISTINCT r.transaction_id AS refund, c.transaction_id AS sale
    FROM commercial_links r
    JOIN btcpay_provenance_records p ON p.id=r.btcpay_record_id
     AND p.record_type='payout' AND p.origin_kind='refund' AND COALESCE(p.invoice_id,'')!=''
    JOIN btcpay_provenance_records q ON q.profile_id=p.profile_id AND q.store_id=p.store_id
     AND q.backend_name IS p.backend_name AND q.invoice_id=p.invoice_id AND q.record_type='payment'
    JOIN commercial_links c ON c.btcpay_record_id=q.id AND c.state!='rejected'
     AND c.link_type='btcpay_payment_transaction'
    WHERE r.profile_id=? AND r.state!='rejected' AND r.link_type='btcpay_payment_transaction'
     AND r.transaction_id IS NOT NULL AND c.transaction_id IS NOT NULL
    ORDER BY refund,sale";

/// The payment the owner last chose for `tx`, or null.
pub(crate) fn chosen(conn: &Connection, tx: &str) -> Result<Value> {
    let last = rows(
        conn,
        "SELECT f.after_value FROM transaction_edit_fields f
         JOIN transaction_edit_events e ON e.id=f.event_id
         WHERE e.transaction_id=? AND f.field=? ORDER BY e.rowid DESC LIMIT 1",
        [tx, FIELD],
    )?;
    Ok(last.first().map_or(Value::Null, sale_id))
}

fn sale_id(row: &Value) -> Value {
    kassiber_pytext::loads(text(row, "after_value")).unwrap_or(Value::Null)
}

/// Checks the payment an edit names and returns its id.
pub(crate) fn target(
    conn: &Connection,
    scope: &Scope<'_>,
    tx: &Value,
    sale: Option<String>,
) -> Result<Value> {
    let Some(sale) = sale else {
        return Ok(Value::Null);
    };
    if text(tx, "direction") != "outbound" {
        return Err(AppError::new(
            "validation",
            "Only an outgoing payment can refund a customer payment",
        ));
    }
    let sale = crate::lookup::resolve_transaction_str(conn, scope.profile_id, &sale, None)?;
    if text(&sale, "direction") != "inbound" {
        return Err(AppError::new(
            "validation",
            "A refund pays back an incoming payment",
        ));
    }
    Ok(value(&sale, "id"))
}

/// Each refund's payments: the owner's choice, else what BTCPay names.
pub fn links(conn: &Connection, profile: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut found = BTreeMap::<String, Vec<String>>::new();
    for row in rows(conn, BTCPAY, [profile])? {
        let sales = found.entry(text(&row, "refund").to_owned()).or_default();
        sales.push(text(&row, "sale").to_owned());
    }
    let mut own = BTreeMap::new();
    for row in rows(
        conn,
        "SELECT e.transaction_id AS refund,f.after_value FROM transaction_edit_fields f
         JOIN transaction_edit_events e ON e.id=f.event_id
         JOIN transactions t ON t.id=e.transaction_id
         WHERE t.profile_id=? AND f.field=? ORDER BY e.rowid",
        [profile, FIELD],
    )? {
        own.insert(text(&row, "refund").to_owned(), sale_id(&row));
    }
    for (refund, sale) in own {
        if let Some(sale) = string(&sale) {
            found.insert(refund, vec![sale.to_owned()]);
        }
    }
    Ok(found)
}

/// One side of a link as the transaction's page shows it.
fn party(conn: &Connection, profile: &str, id: &str) -> Result<Option<Value>> {
    Ok(parties(conn, "t.id=?2", "t.id", params![profile, id])?.pop())
}

fn parties(
    conn: &Connection,
    condition: &str,
    order: &str,
    params: impl kassiber_store::rusqlite::Params,
) -> Result<Vec<Value>> {
    let principal = kassiber_pydecimal::principal_msat_sql("t");
    let found = rows(
        conn,
        &format!(
            "SELECT t.id,t.external_id,t.direction,t.occurred_at,t.asset,{principal} AS amount_msat,t.excluded,
                COALESCE(NULLIF(t.note,''),t.description,'') AS description,
                COALESCE(t.counterparty,'') AS counterparty,w.label AS wallet,{KIND} AS kind,
                COALESCE(t.fiat_currency,'') AS fiat_currency,{VALUE} AS fiat_value
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE t.profile_id=?1 AND {condition} ORDER BY {order}"
        ),
        params,
    )?;
    found
        .into_iter()
        .map(|mut row| {
            // The page shows the title the list shows, such as shop and order.
            if let Some(title) = crate::commercial::receipt_description(conn, &row)? {
                set(&mut row, "description", title);
            }
            let excluded = value(&row, "excluded") != Value::Int(0.into());
            set(&mut row, "excluded", Value::Bool(excluded));
            Ok(row)
        })
        .collect()
}

/// The booked value, else the row's own price.
const VALUE: &str = "COALESCE((SELECT SUM(ABS(COALESCE(j.fiat_value,0))) FROM journal_entries j
    WHERE j.transaction_id=t.id AND j.entry_type IN ('acquisition','income','disposal')),
    ABS(CAST(NULLIF(t.fiat_value_exact,'') AS REAL)),ABS(t.fiat_value))";

fn counts(row: &Value, kind: &str) -> bool {
    text(row, "kind") == kind && value(row, "excluded") == Value::Bool(false)
}

/// What the transaction's page says about a refund: for an outgoing payment
/// the payments it pays back, for an incoming one the refunds it got.
/// `query` adds the payments it may pay back. `None` when there is nothing.
pub fn context(
    conn: &Connection,
    scope: &Scope<'_>,
    tx: &Value,
    query: Option<&str>,
) -> Result<Option<Value>> {
    let (profile, id) = (scope.profile_id, text(tx, "id"));
    let outgoing = text(tx, "direction") == "outbound";
    let own = matches!(chosen(conn, id)?, Value::Str(_));
    let mut sales = Vec::new();
    let mut refunds = Vec::new();
    for (refund, paid) in links(conn, profile)? {
        if outgoing && refund == id {
            for sale in paid {
                if let Some(mut row) = party(conn, profile, &sale)? {
                    let counted = counts(&row, kinds::CUSTOMER_PAYMENT);
                    set(&mut row, "counted", Value::Bool(counted));
                    sales.push(row);
                }
            }
        } else if !outgoing && paid.iter().any(|sale| sale == id) {
            if let Some(mut row) = party(conn, profile, &refund)? {
                let counted = counts(&row, kinds::REFUND);
                set(&mut row, "counted", Value::Bool(counted));
                refunds.push(row);
            }
        }
    }
    let query = query.filter(|_| outgoing);
    if sales.is_empty() && refunds.is_empty() && query.is_none() {
        return Ok(None);
    }
    let mut context = dict([
        ("source", s(if own { "owner" } else { "btcpay" })),
        ("sales", Value::List(sales)),
        ("refunds", Value::List(refunds)),
    ]);
    if let Some(query) = query {
        set(&mut context, "options", options(conn, profile, tx, query)?);
    }
    Ok(Some(context))
}

/// Incoming payments a refund may pay back, the likeliest first: the same
/// amount, then the same value, then the latest. `query` narrows by text.
fn options(conn: &Connection, profile: &str, tx: &Value, query: &str) -> Result<Value> {
    let own = party(conn, profile, text(tx, "id"))?;
    let worth = own.map_or(Value::Null, |row| value(&row, "fiat_value"));
    let worth = match worth {
        Value::Float(n) => Some(n),
        _ => None,
    };
    let pattern = kassiber_pytext::lower(kassiber_pytext::strip(query));
    let found = parties(
        conn,
        &format!(
            "t.direction='inbound' AND t.excluded=0 AND t.occurred_at<=?2
             AND {KIND} IN ('{}','','deposit','receive','received','lnd_invoice','cln_invoice','unknown')
             AND NOT EXISTS(SELECT 1 FROM journal_entries j WHERE j.transaction_id=t.id AND j.entry_type='transfer_in')
             AND (?3='' OR instr(lower(COALESCE(t.description,'')||' '||COALESCE(t.counterparty,'')||' '
                ||COALESCE(t.note,'')||' '||COALESCE(t.external_id,'')||' '||w.label||' '
                ||COALESCE((SELECT group_concat(COALESCE(p.invoice_id,'')||' '||COALESCE(p.order_id,''),' ')
                   FROM commercial_links c JOIN btcpay_provenance_records p ON p.id=c.btcpay_record_id
                   WHERE c.transaction_id=t.id),'')),?3)>0)",
            kinds::CUSTOMER_PAYMENT
        ),
        &format!(
            "CASE WHEN t.asset=?4 AND t.amount=?5 THEN 0
                  WHEN abs({VALUE}-?6)<=0.01*?6 THEN 1 ELSE 2 END,
             t.occurred_at DESC,t.id LIMIT 8"
        ),
        params![
            profile,
            text(tx, "occurred_at"),
            pattern,
            text(tx, "asset"),
            crate::documents::sql(&value(tx, "amount"))?,
            worth
        ],
    )?;
    Ok(Value::List(found))
}

/// Refunds whose payment is no booked customer payment. No revenue was
/// recorded for them, so there is none to take back.
pub fn without_revenue(conn: &Connection, profile: &str) -> Result<BTreeSet<String>> {
    let booked: BTreeSet<String> = rows(
        conn,
        &format!(
            "SELECT t.id FROM transactions t WHERE t.profile_id=? AND t.excluded=0 AND {KIND}='{}'",
            kinds::CUSTOMER_PAYMENT
        ),
        [profile],
    )?
    .iter()
    .map(|row| text(row, "id").to_owned())
    .collect();
    let known: BTreeSet<String> = rows(
        conn,
        "SELECT id FROM transactions WHERE profile_id=?",
        [profile],
    )?
    .iter()
    .map(|row| text(row, "id").to_owned())
    .collect();
    Ok(links(conn, profile)?
        .into_iter()
        .filter(|(_, sales)| {
            // A payment that is no longer in the book says nothing.
            sales.iter().any(|sale| known.contains(sale))
                && !sales.iter().any(|sale| booked.contains(sale))
        })
        .map(|(refund, _)| refund)
        .collect())
}

/// Booked refunds with the booked customer payments they pay back.
pub fn booked(conn: &Connection, profile: &str) -> Result<Vec<(String, String)>> {
    let of_kind = |kind: &str| -> Result<BTreeSet<String>> {
        Ok(rows(
            conn,
            &format!("SELECT t.id FROM transactions t WHERE t.profile_id=? AND t.excluded=0 AND {KIND}='{kind}'"),
            [profile],
        )?
        .iter()
        .map(|row| text(row, "id").to_owned())
        .collect())
    };
    let refunds = of_kind(kinds::REFUND)?;
    if refunds.is_empty() {
        return Ok(Vec::new());
    }
    let sales = of_kind(kinds::CUSTOMER_PAYMENT)?;
    let mut found = Vec::new();
    for (refund, paid) in links(conn, profile)? {
        if refunds.contains(&refund) {
            found.extend(
                paid.into_iter()
                    .filter(|sale| sales.contains(sale))
                    .map(|sale| (refund.clone(), sale)),
            );
        }
    }
    Ok(found)
}
