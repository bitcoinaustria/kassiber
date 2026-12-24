//! Rebuild every proposed row on the review snapshot and again under the
//! writer lock. Never let a model or a stale picker supply booking facts.
use super::*;
use crate::documents::value;
use crate::metadata::{self, Command, GroupedUpdate, PricingUpdate};
use history::Book;

pub(super) fn operation(
    book: &Book,
    payment: &Payment,
    line_id: Option<&str>,
    days: i64,
    movement: &Value,
    tx: &Value,
) -> Result<Value> {
    let id = text(tx, "id");
    let (side, amount) = match payment.value {
        PaymentValue::Known(v) => (
            if v.is_negative() { "buy" } else { "sell" },
            s(v.canonical()),
        ),
        PaymentValue::EstimateBuy => ("buy", Value::Null),
        PaymentValue::EstimateSell => ("sell", Value::Null),
    };
    let mut trade = dict([
        ("side", s(side)),
        ("amount", amount),
        ("currency", s(payment.currency.as_str())),
        ("booking_date", s(payment.booking.as_str())),
        ("days", days.into()),
        ("line_id", line_id.map_or(Value::Null, s)),
        ("observation", s(history::observation(tx)?)),
        (
            "previous",
            book.latest.get(id).map_or(Value::Null, |r| s(r.as_str())),
        ),
    ]);
    // Make replacing a manual price a distinct, individually approved
    // operation. A price added or changed since comparison invalidates it.
    if matches!(payment.value, PaymentValue::Known(_))
        && text(tx, "pricing_source_kind") == "manual_override"
    {
        set(
            &mut trade,
            "replace_manual_price",
            dict([
                ("currency", value(tx, "fiat_currency")),
                ("rate", value(tx, "fiat_rate_exact")),
                ("total", value(tx, "fiat_value_exact")),
            ]),
        );
    }
    for k in [
        "principal_msat",
        "fee_msat",
        "asset",
        "occurred_at",
        "confirmed_at",
        "benchmark",
        "premium_percent",
        "estimated_market_value",
    ] {
        set(&mut trade, k, value(movement, k));
    }
    Ok(dict([
        ("type", s("p2p_trade")),
        ("transaction_id", s(id)),
        ("platform", s("unknown")),
        ("trade", trade),
    ]))
}

fn list(v: &Value) -> &[Value] {
    if let Value::List(items) = v {
        items
    } else {
        &[]
    }
}

fn components(v: &Value) -> (String, String, String) {
    (
        text(v, "booking_date").to_owned(),
        text(v, "currency").to_owned(),
        text(v, "amount").to_owned(),
    )
}

// Automatic selection is deliberately narrower than individual, reviewed
// choices. Require a reference price and no rival on either side.
fn bulk_eligible(data: &Value, movement: &Value) -> bool {
    get(data, "candidate_count") == Some(&1.into())
        && get(data, "competing_payments") == Some(&0.into())
        && supplied(movement, "operation")
        && get(movement, "manual_price") == Some(&Value::Bool(false))
        && get(movement, "within_bulk_range") == Some(&Value::Bool(true))
}

pub(super) fn compare_many(
    conn: &Connection,
    scope: &Scope<'_>,
    search: &Search,
    items: &[Request],
) -> Result<Value> {
    let mut results = Vec::new();
    let mut legs = BTreeMap::<String, usize>::new();
    let mut payments = BTreeMap::<_, usize>::new();
    let mut unresolved = BTreeSet::new();
    for (index, request) in items.iter().enumerate() {
        let data = match compare(conn, scope, request, search) {
            Ok(data) => data,
            Err(e) if matches!(e.code.as_str(), "not_found" | "validation") => {
                // A window too crowded to inspect must not make a rival
                // payment look unique in a neighbouring, narrower window.
                if let Ok((
                    Payment {
                        value: PaymentValue::Known(v),
                        booking,
                        ..
                    },
                    _,
                    _,
                )) = resolve_payment(conn, scope, request, search.tables)
                {
                    if !v.is_zero() {
                        // Use the same time origin as the movement timestamps.
                        let day = instant(&format!("{booking}T00:00:00Z"))
                            .ok_or_else(changed)?
                            .div_euclid(DAY);
                        unresolved.extend(
                            (day - request.days..=day + request.days).map(|d| (v.is_negative(), d)),
                        );
                    }
                }
                results.push(dict([
                    ("index", index.into()),
                    ("status", s("unavailable")),
                    ("movement", Value::Null),
                    ("payment", Value::Null),
                    ("side", Value::Null),
                ]));
                continue;
            }
            Err(e) => return Err(e),
        };
        let payment = value(&data, "payment");
        *payments.entry(components(&payment)).or_default() += 1;
        let mut selected = Value::Null;
        let mut status = "none";
        for movement in list(&value(&data, "movements")) {
            if get(movement, "candidate") != Some(&Value::Bool(true)) {
                continue;
            }
            *legs
                .entry(text(movement, "transaction_id").to_owned())
                .or_default() += 1;
            if bulk_eligible(&data, movement) {
                status = "unique";
                selected = movement.clone();
            } else {
                status = "ambiguous";
            }
        }
        results.push(dict([
            ("index", index.into()),
            ("status", s(status)),
            ("movement", selected),
            ("payment", payment),
            ("side", value(&data, "side")),
        ]));
    }
    for result in &mut results {
        if text(result, "status") != "unique" {
            continue;
        }
        let movement = value(result, "movement");
        let when = instant(text(&movement, "confirmed_at"))
            .or_else(|| instant(text(&movement, "occurred_at")))
            .ok_or_else(changed)?;
        let key = (text(result, "side") == "buy", when.div_euclid(DAY));
        if unresolved.contains(&key)
            || legs.get(text(&movement, "transaction_id")) != Some(&1)
            || payments.get(&components(&value(result, "payment"))) != Some(&1)
        {
            set(result, "status", s("ambiguous"));
            set(result, "movement", Value::Null);
        }
    }
    let selected = Value::List(
        results
            .iter()
            .filter_map(|row| get(get(row, "movement")?, "operation").cloned())
            .collect(),
    );
    let fingerprint = store::content_hash(&[
        scope.workspace_id,
        scope.profile_id,
        &store::sorted_json(&selected)?,
    ]);
    Ok(dict([
        ("input_version", search.book.version.into()),
        ("advisory_only", Value::Bool(true)),
        ("expected_fingerprint", s(fingerprint)),
        ("selected_count", list(&selected).len().into()),
        ("results", Value::List(results)),
    ]))
}

/// Compact review.plan input for a previously compared payment set. Expand
/// before consent, keeping the artifact independent of the selector.
pub fn expand_batch(conn: &Connection, scope: &Scope<'_>, selector: &Value) -> Result<Value> {
    if !only_fields(
        selector,
        &[
            "type",
            "payments",
            "days",
            "platform",
            "expected_fingerprint",
            "except_transaction_ids",
        ],
    ) {
        return Err(invalid("Unsupported P2P selector fields"));
    }
    let args = dict([
        ("payments", value(selector, "payments")),
        ("days", value(selector, "days")),
    ]);
    let request = Request::from_args(&args)?;
    let Selection::Batch(items) = request.payment else {
        return Err(invalid("A payment list is required"));
    };
    let snapshot = compare_many(conn, scope, &Search::load(conn, scope)?, &items)?;
    if get(&snapshot, "expected_fingerprint") != get(selector, "expected_fingerprint") {
        return Err(changed());
    }
    let mut skipped = BTreeSet::new();
    if let Some(except) = get(selector, "except_transaction_ids") {
        if !matches!(except,Value::List(ids) if (1..=250).contains(&ids.len()) && ids.iter().all(|id|matches!(id,Value::Str(v) if skipped.insert(v))))
        {
            return Err(invalid("Choose distinct transactions to omit"));
        }
    }
    let mut operations = Vec::new();
    for row in list(&value(&snapshot, "results")) {
        if let Some(op) = get(&value(row, "movement"), "operation") {
            if matches!(get(op,"transaction_id"),Some(Value::Str(v)) if skipped.remove(v)) {
                continue;
            }
            let mut op = op.clone();
            if let Some(platform) = get(selector, "platform") {
                set(&mut op, "platform", platform.clone());
            }
            operations.push(op);
        }
    }
    if operations.is_empty() || !skipped.is_empty() {
        return Err(changed());
    }
    Ok(Value::List(operations))
}

fn changed() -> AppError {
    AppError::new(
        "review_case_changed",
        "P2P evidence changed or is no longer eligible. Compare the payment again.",
    )
}

fn recheck(
    conn: &Connection,
    scope: &Scope<'_>,
    search: &Search,
    op: &Value,
    bulk: bool,
) -> Result<Option<GroupedUpdate>> {
    let id = text(op, "transaction_id");
    let book = &search.book;
    if text(op, "type") == "p2p_retract" {
        let expected = book
            .active
            .get(id)
            .and_then(|t| get(t, "retract_operation"))
            .ok_or_else(changed)?;
        if store::sorted_json(op)? != store::sorted_json(expected)? {
            return Err(changed());
        }
        return Ok(None);
    }
    let trade = value(op, "trade");
    let platform = text(op, "platform");
    if !matches!(
        platform,
        "unknown" | "cash" | "peach" | "robosats" | "hodlhodl" | "bisq" | "other"
    ) {
        return Err(invalid("Unsupported P2P platform"));
    }
    let known = supplied(&trade, "amount");
    let mut args = dict([("days", value(&trade, "days"))]);
    if supplied(&trade, "line_id") {
        set(&mut args, "line_id", value(&trade, "line_id"));
    } else {
        set(&mut args, "currency", value(&trade, "currency"));
        set(&mut args, "booking_date", value(&trade, "booking_date"));
        if known {
            set(&mut args, "amount", value(&trade, "amount"));
        } else {
            set(&mut args, "estimate", value(&trade, "side"));
        }
    }
    let data = compare(conn, scope, &Request::from_args(&args)?, search)?;
    let movements = value(&data, "movements");
    let movement = list(&movements)
        .iter()
        .find(|m| text(m, "transaction_id") == id)
        .ok_or_else(changed)?;
    let mut expected = get(movement, "operation").ok_or_else(changed)?.clone();
    set(&mut expected, "platform", s(platform));
    if store::sorted_json(op)? != store::sorted_json(&expected)?
        || (bulk && !bulk_eligible(&data, movement))
    {
        return Err(changed());
    }
    if !known {
        if book.active.contains_key(id) {
            return Err(invalid("Retract the saved estimate before replacing it"));
        }
        return Ok(None);
    }
    let total = Money::parse(text(&trade, "amount"))
        .ok_or_else(changed)?
        .abs()
        .canonical();
    Ok(Some(GroupedUpdate {
        transaction: id.to_owned(),
        kind: Some(value(&trade, "side")),
        pricing: Some(PricingUpdate {
            fiat_currency: value(&trade, "currency"),
            fiat_value: s(total),
            source_kind: s("manual_override"),
            quality: s("exact"),
            method: s("p2p_payment"),
            ..Default::default()
        }),
        reason: Some("Confirmed P2P trade using the total fiat payment".into()),
        ..Default::default()
    }))
}

/// Called only by the journal workflow on its private preview or in the
/// atomic review transaction. The receipt persists the normalized choice.
pub fn apply_batch(
    conn: &Connection,
    scope: &Scope<'_>,
    operations: &[Value],
    source: &str,
) -> Result<Value> {
    if conn.is_autocommit() || !(1..=250).contains(&operations.len()) {
        return Err(invalid("P2P booking requires an active review transaction"));
    }
    let search = Search::load(conn, scope)?;
    let mut payments = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut updates = Vec::new();
    for op in operations {
        let id = text(op, "transaction_id");
        let trade = value(op, "trade");
        if !ids.insert(id) || (supplied(&trade, "amount") && !payments.insert(components(&trade))) {
            return Err(invalid(
                "A payment or a movement may only occur once in a P2P review",
            ));
        }
        updates.push(recheck(conn, scope, &search, op, operations.len() > 1)?);
    }
    let mut results = Vec::new();
    for (op, update) in operations.iter().zip(updates) {
        let mut result = dict([
            ("transaction_id", value(op, "transaction_id")),
            ("advisory_only", Value::Bool(update.is_none())),
        ]);
        if let Some(mut update) = update {
            update.source = if source == "user" { "gui" } else { source }.to_owned();
            let saved = metadata::execute(conn, scope, &Command::Update(Box::new(update)))?;
            set(
                &mut result,
                "history_event_id",
                value(&saved, "history_event_id"),
            );
        }
        results.push(dict([("type", value(op, "type")), ("result", result)]));
    }
    Ok(Value::List(results))
}
