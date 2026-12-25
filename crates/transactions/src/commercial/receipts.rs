//! A store's explicit quote can price an observed receipt. A suggestion or
//! an invoice total alone supplies neither a price nor a commercial decision.
use super::*;

// Payment rows are retained for audit even if they disappear on the next
// read. The adapter saves sorted JSON for both records. Require membership
// in the latest hydrated invoice, even for two refreshes in the same second.
pub(super) const CURRENT_INVOICE: &str = r#"
    inv.profile_id=p.profile_id
    AND inv.backend_name=p.backend_name AND inv.store_id=p.store_id
    AND inv.record_type='invoice' AND inv.invoice_id=p.invoice_id
    AND inv.stable_key='btcpay:'||p.store_id||':invoice:'||p.invoice_id
    AND p.stable_key=inv.stable_key||':payment:'||p.payment_id
    AND p.invoice_id!='' AND p.payment_id!='' AND inv.order_id IS p.order_id
    AND inv.updated_at=p.updated_at AND lower(inv.status)='settled'
    AND CASE WHEN json_valid(inv.raw_json) AND json_valid(p.raw_json) THEN
        EXISTS (SELECT 1 FROM json_each(inv.raw_json,'$.payments') m
                WHERE m.type='object' AND m.value=json(p.raw_json)) END
"#;

// Count both sides before filtering by wallet or amount. A duplicate in
// another wallet, or two payments in one transaction, needs review. UNION
// counts a stable key and hash identifying the same pair only once. Check
// existing automatic prices on excluded rows as if each were re-included
// alone. They must never compete with active receipts or enter a report.
// Materialize the normalized keys once so SQLite can index the hash join.
fn claims() -> String {
    format!(
        r#"
WITH payments AS MATERIALIZED (
  SELECT p.id,p.stable_key,p.txid,p.payment_hash FROM btcpay_provenance_records p
  JOIN btcpay_provenance_records inv ON {CURRENT_INVOICE}
  WHERE p.profile_id=?1 AND p.record_type='payment'
), candidates AS MATERIALIZED (
  SELECT id, external_id, lower(payment_hash) AS hash, excluded
  FROM transactions WHERE profile_id=?1 AND (excluded=0 OR
    (excluded=1 AND pricing_method='btcpay_payment_rate' AND pricing_source_kind='btcpay_payment'))
), claims AS (
  SELECT p.id AS payment,t.id AS receipt,t.excluded FROM payments p JOIN candidates t ON t.external_id=p.stable_key
  UNION
  SELECT p.id,t.id,t.excluded FROM payments p JOIN candidates t ON t.external_id=p.txid WHERE length(p.txid)=64
  UNION
  SELECT p.id,t.id,t.excluded FROM payments p JOIN candidates t ON t.hash=lower(p.payment_hash) WHERE p.payment_hash!=''
), counted AS (
  SELECT *, count(*) OVER (PARTITION BY receipt) AS payments,
            count(*) FILTER (WHERE excluded=0) OVER (PARTITION BY payment) + excluded AS receipts FROM claims
)
"#
    )
}

// Recheck the live route as well as the payment. A store can be detached
// after a sync starts or while a commercial review owns the price.
const LIVE_RECEIPT: &str = r#"
      AND CASE WHEN json_valid(w.config_json) AND json_valid(t.raw_json) THEN
        (json_extract(w.config_json,'$.sync_source')='btcpay'
         AND lower(json_extract(w.config_json,'$.backend'))=p.backend_name
         AND json_extract(w.config_json,'$.store_id')=p.store_id
         AND ((p.stable_key=t.external_id AND json_extract(t.raw_json,'$.store_id')=p.store_id
             AND (p.payment_hash IS NULL OR lower(p.payment_hash)=lower(t.payment_hash))
             AND ((json_extract(t.raw_json,'$.source')='btcpay_payment_ledger'
                   AND json_extract(w.config_json,'$.source_mode')='payments'
                   AND json_extract(t.raw_json,'$.stable_key')=p.stable_key)
               OR (json_extract(t.raw_json,'$.source')='btcpay_bark_wallet'
                   AND json_extract(t.raw_json,'$.part')='principal'
                   AND json_extract(w.config_json,'$.payment_method_id')='BTC-ARK')))
           OR (p.payment_method_id='BTC-CHAIN' AND p.txid=t.external_id
             AND json_extract(t.raw_json,'$._kassiber_provenance.import_source')='btcpay'
             AND json_extract(t.raw_json,'$.TransactionId')=p.txid)))
        OR (p.payment_method_id='BTC-CHAIN' AND p.txid=t.external_id
           AND EXISTS (SELECT 1 FROM chain_observation_provenance o
                       WHERE o.transaction_id=t.id AND o.wallet_id=t.wallet_id)
           AND EXISTS (SELECT 1 FROM json_each(w.config_json,'$.btcpay_provenance') r
                       WHERE r.type='object' AND json_extract(r.value,'$.store_id')=p.store_id
                       AND lower(json_extract(r.value,'$.backend'))=p.backend_name
                       AND coalesce(json_extract(r.value,'$.payment_method_id'),'BTC-CHAIN')=p.payment_method_id))
      END
      AND (p.payment_method_id!='BTC-CHAIN' OR
        (length(p.txid)=64 AND p.txid NOT GLOB '*[^0-9a-fA-F]*'))
"#;

const RECEIPTS: &str = r#"
SELECT t.id AS receipt, t.excluded, t.pricing_source_kind AS price_kind,
       t.fiat_price_source AS source, t.fiat_currency AS currency, t.pricing_method,
       t.fiat_rate_exact AS current_rate, t.fiat_value_exact AS current_value,
       t.pricing_timestamp AS current_timestamp,
       t.fiat_rate IS NOT NULL OR t.fiat_value IS NOT NULL OR
         t.fiat_rate_exact IS NOT NULL OR t.fiat_value_exact IS NOT NULL AS priced,
       p.id,p.backend_name,p.stable_key,p.amount,p.raw_json,p.fiat_currency,p.fiat_value_exact,
       p.pricing_timestamp,p.updated_at,f.fiat_currency AS book_currency,
       EXISTS (SELECT 1 FROM transaction_edit_events e JOIN transaction_edit_fields d ON d.event_id=e.id
               WHERE e.transaction_id=t.id AND (d.field IN ('fiat_rate','fiat_value','fiat_currency')
                  OR d.field LIKE 'pricing_%')) AS price_edited,
       (t.id,p.id) IN (SELECT l.transaction_id,l.btcpay_record_id FROM commercial_links l
                       WHERE l.profile_id=?1 AND l.transaction_id IS NOT NULL AND l.btcpay_record_id IS NOT NULL) AS linked
  FROM counted c JOIN transactions t ON t.id=c.receipt JOIN btcpay_provenance_records p ON p.id=c.payment
  JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
  JOIN profiles f ON f.id=t.profile_id
 WHERE c.payments=1 AND c.receipts=1
   AND t.direction='inbound' AND t.confirmed_at IS NOT NULL AND t.amount>0 AND t.amount=p.amount
   AND t.asset='BTC' AND p.asset=t.asset AND lower(p.status)='settled'
   AND t.commercial_applied_link_id IS NULL
   AND NOT EXISTS (SELECT 1 FROM import_batch_transactions b WHERE b.transaction_id=t.id)
   AND t.id NOT IN (SELECT l.transaction_id FROM commercial_links l
                    WHERE l.profile_id=?1 AND l.state IN ('reviewed','rejected') AND l.transaction_id IS NOT NULL)
"#;

/// Exact, settled merchant evidence for a journal review. Recheck the
/// invoice and wallet binding independently of suggestions and pricing.
/// Only these references may leave the commercial evidence tables.
pub fn settled_receipts(conn: &Connection, profile: &str) -> Result<Vec<Value>> {
    let has_payments = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM btcpay_provenance_records
         WHERE profile_id=? AND record_type='payment')",
            [profile],
            |row| row.get::<_, bool>(0),
        )
        .map_err(error)?;
    if !has_payments {
        return Ok(Vec::new());
    }
    rows(
        conn,
        &format!(
            r#"{}
    SELECT t.id AS transaction_id, p.invoice_id, p.order_id, p.payment_method_id
    FROM counted c
    JOIN transactions t ON t.id=c.receipt
    JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
    JOIN btcpay_provenance_records p ON p.id=c.payment
    WHERE c.excluded=0 AND c.payments=1 AND c.receipts=1 AND lower(p.status)='settled'
      AND t.asset='BTC' AND t.asset=p.asset AND t.direction='inbound'
      AND t.amount>0 AND t.amount=p.amount AND t.confirmed_at IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM import_batch_transactions b WHERE b.transaction_id=t.id)
      AND NOT EXISTS (SELECT 1 FROM commercial_links l WHERE l.profile_id=t.profile_id
         AND ((l.btcpay_record_id=p.id AND l.transaction_id=t.id AND l.state='rejected')
           OR (l.link_type='btcpay_payment_transaction' AND l.state='reviewed'
              AND (l.transaction_id=t.id OR l.btcpay_record_id=p.id)
              AND NOT (l.transaction_id=t.id AND l.btcpay_record_id=p.id))))
    {LIVE_RECEIPT}
    ORDER BY t.id"#,
            claims()
        ),
        [profile],
    )
}

/// Clear only an automatic quote still owned by this exact payment.
pub(super) fn clear_quote(conn: &Connection, profile: &str, tx: &str, key: &str) -> Result<bool> {
    Ok(conn.execute("UPDATE transactions SET fiat_rate=NULL,fiat_value=NULL,fiat_rate_exact=NULL,
        fiat_value_exact=NULL,fiat_price_source=NULL,pricing_source_kind=NULL,pricing_provider=NULL,
        pricing_pair=NULL,pricing_timestamp=NULL,pricing_fetched_at=NULL,pricing_granularity=NULL,
        pricing_method=NULL,pricing_external_ref=NULL,pricing_quality='missing'
        WHERE profile_id=? AND id=? AND pricing_external_ref=? AND commercial_applied_link_id IS NULL
          AND pricing_source_kind='btcpay_payment' AND pricing_method='btcpay_payment_rate'",
        [profile,tx,key]).map_err(error)? > 0)
}

fn automatic_quotes(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    store: &str,
) -> Result<std::collections::BTreeMap<String, String>> {
    let rows = rows(conn,"SELECT t.id,t.pricing_external_ref FROM transactions t
        JOIN btcpay_provenance_records p ON p.profile_id=t.profile_id AND p.stable_key=t.pricing_external_ref
        WHERE t.profile_id=? AND t.wallet_id=? AND p.store_id=?
          AND t.pricing_source_kind='btcpay_payment' AND t.pricing_method='btcpay_payment_rate'
          AND t.commercial_applied_link_id IS NULL",
        [profile,wallet,store])?;
    Ok(rows
        .iter()
        .map(|row| {
            (
                text(row, "id").to_owned(),
                text(row, "pricing_external_ref").to_owned(),
            )
        })
        .collect())
}

/// A payment's stable key survives a refresh through another API key.
/// Recheck all its store's automatic prices against the remaining routes,
/// including excluded receipts that the user could later include again.
/// The wallet update owns the write transaction and journal invalidation.
pub fn revalidate_store_quotes(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    store: &str,
) -> Result<usize> {
    reconcile_receipts(conn, profile, wallet, store, None)
}

/// An invoice refresh can withdraw its own payment or introduce a competing
/// claim on another store's receipt. Check both in the evidence write, even
/// if the caller never imports a wallet. Only a wallet sync can set a price.
pub fn revalidate_invoice_quotes(
    lock: &kassiber_store::WriteLock<'_>,
    profile: &str,
    store: &str,
) -> Result<usize> {
    let has_quotes: bool = lock
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE profile_id=?
         AND pricing_source_kind='btcpay_payment' AND pricing_method='btcpay_payment_rate'
         AND commercial_applied_link_id IS NULL)",
            [profile],
            |r| r.get(0),
        )
        .map_err(error)?;
    if !has_quotes {
        return Ok(0);
    }
    let mut retired = 0;
    for row in rows(
        lock,
        &format!(
            r#"{}, supported AS (
                {RECEIPTS}{LIVE_RECEIPT}
                AND p.store_id=?2 AND t.pricing_external_ref=p.stable_key
                AND t.pricing_method='btcpay_payment_rate'
            )
            SELECT t.id AS tx, t.pricing_external_ref AS original_key, supported.*
            FROM transactions t
            JOIN btcpay_provenance_records p ON p.profile_id=t.profile_id AND p.stable_key=t.pricing_external_ref
            LEFT JOIN supported ON supported.receipt=t.id
            WHERE t.profile_id=?1 AND t.commercial_applied_link_id IS NULL
              AND t.pricing_source_kind='btcpay_payment' AND t.pricing_method='btcpay_payment_rate'
              AND (p.store_id=?2 OR t.id IN (
                  SELECT c.receipt FROM claims c JOIN btcpay_provenance_records other ON other.id=c.payment
                  WHERE other.store_id=?2))"#,
            claims()
        ),
        [profile, store],
    )? {
        if !quote_is_current(&row)? {
            retired += usize::from(clear_quote(
                lock,
                profile,
                text(&row, "tx"),
                text(&row, "original_key"),
            )?);
        }
    }
    if retired > 0 {
        crate::sql::invalidate(lock, profile)?;
    }
    Ok(retired)
}

/// A review freezes its own price, but its previous automatic quote may
/// have ceased to apply before the user reopened the link. Restoring it
/// never authorizes switching to a new price outside a wallet sync.
pub(super) fn recheck_restored_quote(conn: &Connection, profile: &str, tx: &str) -> Result<()> {
    let restored = rows(
        conn,
        "SELECT pricing_external_ref FROM transactions
        WHERE profile_id=? AND id=? AND commercial_applied_link_id IS NULL
          AND pricing_source_kind='btcpay_payment' AND pricing_method='btcpay_payment_rate'",
        [profile, tx],
    )?;
    let Some(restored) = restored.first() else {
        return Ok(());
    };
    let key = text(restored, "pricing_external_ref");
    let matches = rows(
        conn,
        &format!(
            "{}{RECEIPTS}{LIVE_RECEIPT} AND t.id=?2 AND p.stable_key=?3",
            claims()
        ),
        [profile, tx, key],
    )?;
    if let [record] = matches.as_slice() {
        if quote_is_current(record)? {
            return Ok(());
        }
    }
    clear_quote(conn, profile, tx, key)?;
    Ok(())
}

fn quote_is_current(record: &Value) -> Result<bool> {
    Ok(quote(record)?.is_some_and(|(rate, fiat)| {
        rate == value(record, "current_rate")
            && fiat == value(record, "current_value")
            && value(record, "pricing_timestamp") == value(record, "current_timestamp")
    }))
}

// One completed payout must account for the entire principal. Keep batch
// sends and links without a matching payment proof in the review panel.
fn payout_description(conn: &Connection, tx: &str) -> Result<Option<Value>> {
    let principal = kassiber_pydecimal::principal_msat_sql("t");
    let matches = rows(
        conn,
        &format!(
            r#"SELECT p.payment_id, coalesce(
            (SELECT a.label FROM btcpay_account_routes a WHERE a.profile_id=p.profile_id
             AND a.backend_name=p.backend_name AND a.store_id=p.store_id AND a.label!=''
             ORDER BY a.payment_method_id LIMIT 1),p.store_id) AS store
           FROM commercial_links l JOIN btcpay_provenance_records p ON p.id=l.btcpay_record_id
           JOIN transactions t ON t.id=l.transaction_id AND t.profile_id=p.profile_id
           JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=p.profile_id
           WHERE l.transaction_id=? AND l.link_type='btcpay_payment_transaction'
             AND l.state!='rejected' AND p.record_type='payout' AND lower(p.status)='completed'
             AND p.payment_id!='' AND p.stable_key='btcpay:'||p.store_id||':payout:'||p.payment_id
             AND t.direction='outbound' AND t.confirmed_at IS NOT NULL AND t.excluded=0
             AND t.asset='BTC' AND t.asset=p.asset AND p.amount>0
             AND p.amount={principal}
             AND length(p.txid)=64 AND p.txid NOT GLOB '*[^0-9a-fA-F]*' AND p.txid=t.external_id
             AND CASE WHEN json_valid(w.config_json) THEN
               json_extract(w.config_json,'$.sync_source')='btcpay'
               AND lower(json_extract(w.config_json,'$.backend'))=p.backend_name
               AND json_extract(w.config_json,'$.store_id')=p.store_id END
             AND NOT EXISTS (SELECT 1 FROM btcpay_provenance_records other
                  WHERE other.profile_id=p.profile_id AND other.record_type='payout'
                    AND other.txid=p.txid AND other.id!=p.id)
           LIMIT 2"#
        ),
        [tx],
    )?;
    Ok(match matches.as_slice() {
        [payout] => Some(s(format!(
            "BTCPay · {} · Payout {}",
            text(payout, "store"),
            text(payout, "payment_id")
        ))),
        _ => None,
    })
}

/// Resolve the current record at display time. Do not copy store metadata
/// into a wallet's observation or keep showing a rejected link.
pub(crate) fn description(conn: &Connection, row: &Value) -> Result<Option<Value>> {
    let current = text(row, "description");
    if current == "Imported from BTCPay" && text(row, "direction") == "outbound" {
        return payout_description(conn, text(row, "id"));
    }
    if text(row, "direction") != "inbound"
        || !(matches!(
            current,
            "" | "Imported from BTCPay"
                | "Bark lightning-receive"
                | "Bark ark-receive"
                | "BTCPay payment"
        ) || current.starts_with("Synced from ")
            || current.starts_with("BTCPay payment · "))
    {
        return Ok(None);
    }
    let matches = rows(
        conn,
        &format!(
            r#"
        SELECT p.invoice_id,p.order_id,p.origin_label,coalesce(
          (SELECT nullif(a.label,'') FROM btcpay_account_routes a WHERE a.profile_id=p.profile_id
           AND a.backend_name=p.backend_name AND a.store_id=p.store_id AND a.label!='' ORDER BY a.payment_method_id LIMIT 1),
          (SELECT json_extract(r.value,'$.store_name') FROM json_each(CASE WHEN json_valid(w.config_json) THEN w.config_json END,'$.btcpay_provenance') r
           WHERE r.type='object' AND json_extract(r.value,'$.store_id')=p.store_id AND lower(json_extract(r.value,'$.backend'))=p.backend_name
           LIMIT 1),p.store_id) AS store
        FROM commercial_links l JOIN btcpay_provenance_records p ON p.id=l.btcpay_record_id
        JOIN btcpay_provenance_records inv ON {CURRENT_INVOICE}
        JOIN transactions t ON t.id=l.transaction_id AND t.profile_id=p.profile_id JOIN wallets w ON w.id=t.wallet_id
        WHERE l.transaction_id=? AND l.link_type='btcpay_payment_transaction' AND l.state!='rejected'
          AND p.record_type='payment' AND lower(p.status)='settled' AND p.amount=t.amount AND t.asset=p.asset
          AND (p.stable_key=t.external_id OR (p.txid=t.external_id AND length(p.txid)=64)
               OR (p.payment_hash!='' AND lower(p.payment_hash)=lower(t.payment_hash)))
          AND NOT EXISTS (SELECT 1 FROM commercial_links rejected WHERE rejected.transaction_id=l.transaction_id
              AND rejected.btcpay_record_id=p.id AND rejected.state='rejected')
        LIMIT 2"#
        ),
        [text(row, "id")],
    )?;
    let [record] = matches.as_slice() else {
        return Ok(None);
    };
    let label = text(record, "store");
    let order = text(record, "order_id");
    let invoice = text(record, "invoice_id");
    if invoice.is_empty()
        || current
            .strip_prefix("BTCPay payment · ")
            .is_some_and(|v| ![text(record, "origin_label"), order, invoice].contains(&v))
    {
        return Ok(None);
    }
    let order = if order.is_empty() {
        String::new()
    } else {
        format!("Order {order} · ")
    };
    Ok(Some(s(format!(
        "BTCPay · {label} · {order}Invoice {invoice}"
    ))))
}

// Older records can contain a rate derived from an invoice total. Verify
// the quote and exact quantity in the payment before using either.
fn quote(record: &Value) -> Result<Option<(Value, Value)>> {
    let currency = text(record, "fiat_currency");
    if currency.is_empty()
        || currency != text(record, "book_currency")
        || !["", currency].contains(&text(record, "currency"))
        || truthy(&value(record, "price_edited"))
    {
        return Ok(None);
    }
    let automatic = match (text(record, "price_kind"), text(record, "source")) {
        ("fmv_provider" | "", "rates_cache") | ("fmv_provider", "") => {
            text(record, "pricing_method") != "desktop_transaction_detail"
        }
        // The claims query already requires a single current payment. It
        // may replace another store's withdrawn automatic quote even if
        // that store's cleanup runs later in this refresh.
        ("btcpay_payment", "import") => text(record, "pricing_method") == "btcpay_payment_rate",
        ("", "") => !truthy(&value(record, "priced")),
        _ => false,
    };
    if !automatic {
        return Ok(None);
    }
    eligible_quote(text(record, "raw_json"), &value(record, "amount"))
}

fn payment_amount(raw: &Value, details: &Value) -> Option<Value> {
    [
        value(raw, "value"),
        value(raw, "cryptoAmount"),
        value(raw, "amount"),
        value(details, "value"),
    ]
    .into_iter()
    .find(truthy)
}

/// A refused valuation only disqualifies this quote during display or sync.
/// An explicit review calls payment_quote directly so the refusal reaches
/// the reviewer instead of falling back to an invoice total.
pub(super) fn eligible_quote(raw: &str, amount: &Value) -> Result<Option<(Value, Value)>> {
    match payment_quote(raw, amount) {
        Err(e) if e.code == "validation" => Ok(None),
        result => result,
    }
}

/// Keep the invoice total in the evidence. Both automatic and reviewed
/// prices use the actual BTC amount of each quoted payment.
pub(super) fn payment_quote(raw: &str, amount: &Value) -> Result<Option<(Value, Value)>> {
    let raw = kassiber_pytext::loads(raw).unwrap_or(Value::Null);
    let details = value(&raw, "details");
    let explicit = [value(&raw, "rate"), value(&details, "rate")]
        .into_iter()
        .find(truthy);
    let paid = payment_amount(&raw, &details);
    let (Some(rate), Some(paid)) = (explicit, paid) else {
        return Ok(None);
    };
    if matches!(amount, Value::Null) {
        return Ok(None);
    }
    let parse =
        |v| decimal(v).map_err(|_| AppError::new("validation", "Invalid BTCPay payment decimal"));
    let unit = parse(&rate)?;
    let paid = parse(&paid)?;
    let invalid = |_| AppError::new("validation", "Invalid BTCPay payment valuation");
    let msat = paid
        .mul(&Decimal::from(100_000_000_000u64), &Context::RP2)
        .map_err(invalid)?;
    if !unit.is_positive() || msat != decimal(amount)? {
        return Ok(None);
    }
    let total = unit.mul(&paid, &Context::RP2).map_err(invalid)?;
    let rate = review::exact_decimal(&rate, "fiat_rate")?;
    let fiat = review::exact_decimal(&s(total.to_canonical()), "fiat_value")?;
    review::validate_derived(amount, &rate, &fiat)?;
    Ok(Some((rate, fiat)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReceiptSync {
    Fetched,
    RevalidateOnly,
}

/// Only successful wallet syncs can apply a price. Enriching a mapped
/// descriptor requires its own observed receipt. An invoice sync alone
/// cannot create a transaction, change its kind or establish ownership.
pub fn sync_receipts(
    conn: &Connection,
    scope: &Scope<'_>,
    wallet: &str,
    backend: &str,
    store: &str,
    mode: ReceiptSync,
) -> Result<usize> {
    let profile = scope.profile_id;
    atomic(conn, || {
        let fetched = (mode == ReceiptSync::Fetched).then_some((scope, backend));
        let changes = reconcile_receipts(conn, profile, wallet, store, fetched)?;
        if changes > 0 {
            crate::sql::invalidate(conn, profile)?;
        }
        Ok(changes)
    })
}

fn reconcile_receipts(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    store: &str,
    fetched: Option<(&Scope<'_>, &str)>,
) -> Result<usize> {
    let mut stale = automatic_quotes(conn, profile, wallet, store)?;
    if fetched.is_none() && stale.is_empty() {
        return Ok(0);
    }
    let mut changes = 0;
    let now = now(conn)?;
    for record in rows(
        conn,
        &format!(
            "{}{RECEIPTS}{LIVE_RECEIPT} AND t.wallet_id=?2 AND p.store_id=?3",
            claims()
        ),
        [profile, wallet, store],
    )? {
        let tx = text(&record, "receipt");
        let id = value(&record, "receipt");
        let scope = match fetched {
            Some((scope, backend))
                if text(&record, "backend_name").eq_ignore_ascii_case(backend)
                    && !truthy(&value(&record, "excluded"))
                    && review::custody_review(conn, profile, &id)?.is_none() =>
            {
                scope
            }
            // Cached invoices, exclusions and active custody reviews can
            // retain a current quote but cannot apply a new price or link.
            _ => {
                if stale.get(tx).map(String::as_str) == Some(text(&record, "stable_key"))
                    && quote_is_current(&record)?
                {
                    stale.remove(tx);
                }
                continue;
            }
        };
        // General suggestions are capped. Older receipts still need the
        // review link and invoice details when the first sync is large.
        if !truthy(&value(&record, "linked")) {
            upsert(
                conn,
                scope,
                Suggestion {
                    record: text(&record, "id"),
                    document: None,
                    transaction: Some(tx),
                    kind: "btcpay_payment_transaction",
                    confidence: "exact",
                    method: "txid_or_payment_hash",
                    amount: value(&record, "amount"),
                    fiat: value(&record, "fiat_value_exact"),
                },
                &now,
            )?;
        }
        let mut updates = Vec::new();
        if let Some((rate, fiat)) = quote(&record)? {
            let prior = stale.remove(tx);
            let timestamp = value(&record, "pricing_timestamp");
            if prior.as_deref() != Some(text(&record, "stable_key"))
                || rate != value(&record, "current_rate")
                || fiat != value(&record, "current_value")
                || timestamp != value(&record, "current_timestamp")
            {
                let currency = text(&record, "fiat_currency");
                updates.extend([
                    ("fiat_currency", s(currency)),
                    ("fiat_rate", review::float(&rate)),
                    ("fiat_value", review::float(&fiat)),
                    ("fiat_rate_exact", rate),
                    ("fiat_value_exact", fiat),
                    ("fiat_price_source", s("import")),
                    ("pricing_source_kind", s("btcpay_payment")),
                    ("pricing_provider", s("btcpay")),
                    ("pricing_pair", s(format!("BTC-{currency}"))),
                    ("pricing_timestamp", timestamp),
                    ("pricing_fetched_at", value(&record, "updated_at")),
                    ("pricing_granularity", s("invoice_payment")),
                    ("pricing_method", s("btcpay_payment_rate")),
                    ("pricing_external_ref", value(&record, "stable_key")),
                    ("pricing_quality", s("exact")),
                ]);
                changes += 1;
            }
        }
        if !updates.is_empty() {
            review::update_transaction(conn, profile, &id, &updates)?;
        }
    }
    for (tx, key) in stale {
        changes += usize::from(clear_quote(conn, profile, &tx, &key)?);
    }
    Ok(changes)
}
