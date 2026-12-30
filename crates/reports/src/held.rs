//! The rows a final file is refused for: the causes first, then the rows
//! that only wait on one of them. The Review badge counts causes the same way.
use super::*;
use kassiber_transfers::review_cases;
use std::collections::BTreeMap;

fn detail(raw: &Value) -> Value {
    match raw {
        Value::Str(raw) => raw
            .as_str()
            .and_then(|raw| kassiber_pytext::loads(raw).ok())
            .filter(|value| matches!(value, Value::Dict(_)))
            .unwrap_or_else(|| dict::<&str>([])),
        _ => dict::<&str>([]),
    }
}

/// `count`, `transactions` (at most 20) and, when some rows only wait on
/// another refused one, `cause_count`: that many rows need an answer.
pub(super) fn details(
    conn: &Connection,
    profile: &str,
    blocking: Vec<Value>,
) -> Result<Vec<(&'static str, Value)>> {
    let mut held = BTreeMap::new();
    let mut reasons = BTreeMap::new();
    for row in rows(conn, "SELECT q.transaction_id,q.reason,q.detail_json,t.occurred_at,t.asset FROM journal_quarantines q JOIN transactions t ON t.id=q.transaction_id WHERE q.profile_id=?", [profile])? {
        let id = text(&row, "transaction_id");
        reasons.insert(id.clone(), detail(value(&row, "detail_json")));
        held.insert(id, row);
    }
    let waiting = review_cases::waiting_roots(conn, profile, &held, &reasons, false)?;
    let refused: std::collections::BTreeSet<String> = blocking
        .iter()
        .map(|row| text(row, "transaction_id"))
        .collect();
    let count = blocking.len();
    // A cause outside this file is not named here, so its rows stand for it.
    let (waits, causes): (Vec<_>, Vec<_>) = blocking.into_iter().partition(|row| {
        waiting
            .get(&text(row, "transaction_id"))
            .is_some_and(|cause| refused.contains(cause) && !waiting.contains_key(cause))
    });
    let mut fields = vec![("count", Value::Int(count.into()))];
    if !waits.is_empty() {
        fields.push(("cause_count", Value::Int(causes.len().into())));
    }
    let named = causes.iter().chain(&waits).take(20).map(|row| {
        dict([
            ("transaction_ref", value(row, "transaction_id").clone()),
            ("transaction_id", value(row, "external_id").clone()),
            ("wallet", value(row, "wallet").clone()),
            ("occurred_at", value(row, "occurred_at").clone()),
            ("reason", value(row, "reason").clone()),
        ])
    });
    fields.push(("transactions", Value::List(named.collect())));
    Ok(fields)
}
