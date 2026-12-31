//! Transaction-local review over existing loan marks. No loan record or wallet.
//! A local graph can suggest a choice. Only explicit confirmation writes a mark.
mod correction;
mod trace;
pub use correction::{apply_correction, review_correction};

use crate::report_blockers::sql_error as database;
use kassiber_custody::codec::{self, to_json};
use kassiber_envelope::{s, AppError};
use kassiber_pyjson::Value as Py;
use kassiber_store::{
    rusqlite::{Connection, OptionalExtension},
    WriteLock,
};
use kassiber_transactions::{
    loans::{self, Command},
    lookup, Scope,
};
use kassiber_transfers::LINKED_TRANSACTIONS;
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, AppError>;

fn py(v: Value) -> Result<Py> {
    codec::from_json(&v).map_err(|e| AppError::new("internal_error", e))
}

fn movement(conn: &Connection, profile: &str, id: &str) -> Result<(Value, i128, i64)> {
    let row = lookup::resolve_transaction_str(conn, profile, id, None)?;
    let (amount, at) = loans::movement(&row)
        .ok_or_else(|| AppError::new("validation", "Invalid Bitcoin amount or timestamp"))?;
    let row = to_json(&row);
    if row["id"] != id
        || row["asset"] != "BTC"
        || row["excluded"] != 0
        || row["kind"]
            .as_str()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("channel_open"))
        || row["review_status"].as_str().is_some_and(|v| {
            v.trim().eq_ignore_ascii_case("failed") || v.trim().eq_ignore_ascii_case("error")
        })
        || !matches!(row["direction"].as_str(), Some("inbound" | "outbound"))
    {
        return Err(AppError::new(
            "validation",
            "Choose an active Bitcoin transaction",
        ));
    }
    Ok((row, amount, at))
}

fn history(group: &loans::Collateral, result: &mut Value) {
    let history: Vec<_> = group
        .history
        .iter()
        .map(|leg| {
            let kind = group.kind(leg);
            json!({"transaction":leg.id, "date":leg.date, "kind":kind,
            "amount_msat":leg.amount.map(|a| a.to_string())})
        })
        .collect();
    result["history"] = json!(history);
    result["name"] = json!(group.name);
    result["remaining_msat"] = json!((!group.invalid).then(|| group.remaining.to_string()));
    result["review"] = json!(group.needs_review());
}

/// Reconcile the original loan without the selected transaction. Never offer
/// a change that would leave a return unfunded, even temporarily.
fn existing(id: &str, group: &loans::Collateral, result: &mut Value) -> Vec<Value> {
    history(group, result);
    result["can_correct"] = json!(group.history.len() > 1 && group.valid_movements());
    let mut changes = vec![];
    if let Some(first) = group.locks.first() {
        changes.push(json!({"action":"rename", "source":first}));
    }
    let Some(rest) = group.without(id) else {
        result["dependent_returns"] = json!(true);
        return changes;
    };
    result["without_msat"] = json!(rest.remaining.to_string());
    result["without_review"] = json!(rest.needs_review());
    changes.push(json!({"action":"remove"}));
    changes.push(json!({"action":"borrowed"}));
    changes
}

fn reserved(conn: &Connection, profile: &str, id: &str) -> Result<bool> {
    conn.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM ({LINKED_TRANSACTIONS}) WHERE transaction_id=?2)
                    > (SELECT count(*) FROM loan_legs WHERE profile_id=?1 AND transaction_id=?2
                       AND deleted_at IS NULL)"
        ),
        [profile, id],
        |r| r.get(0),
    )
    .map_err(database)
}

fn review(conn: &Connection, scope: &Scope<'_>, id: &str) -> Result<Value> {
    let profile = scope.profile_id;
    let (row, amount, at) = match movement(conn, profile, id) {
        Ok(leg) => leg,
        // A previously marked payment can become excluded or lose its date.
        // Retain the trail for review without issuing any edit digests.
        Err(e) if e.code == "validation" => {
            let Some(group) = loans::collateral(conn, profile)?
                .into_iter()
                .find(|g| g.asset == "BTC" && g.history.iter().any(|leg| leg.id == id))
            else {
                return Err(e);
            };
            let mut result = json!({"transaction":id,"changes":[]});
            history(&group, &mut result);
            return Ok(result);
        }
        Err(e) => return Err(e),
    };
    let send = row["direction"] == "outbound";
    let version: i64 = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id=? AND workspace_id=?",
            [profile, scope.workspace_id],
            |r| r.get(0),
        )
        .map_err(database)?;
    // The reviewed change replaces its own mark. Other reservations still block it.
    let reserved = reserved(conn, profile, id)?;
    let groups = loans::collateral(conn, profile)?;
    let mut result = json!({"transaction":id,"send":send,"amount_msat":amount.to_string(),"input_version":version,"choices":[]});
    let booked = groups
        .iter()
        .find(|g| g.history.iter().any(|leg| leg.id == id));
    let mut choices = match booked {
        Some(g) => existing(id, g, &mut result),
        None => Vec::new(),
    };
    if reserved {
        result["can_correct"] = json!(false);
        return Ok(result);
    }
    let mut parents = vec![];
    if send {
        let mut path = trace::trace(conn, profile, id, amount)?;
        if let Some(receipt) = path["receipt"]["transaction_id"].as_str() {
            if booked.is_none_or(|g| g.invalid || g.remaining <= 0)
                || groups
                    .iter()
                    .any(|g| g.returns.iter().any(|r| r == receipt))
            {
                path["receipt"] = Value::Null;
            }
        }
        result["path"] = path;
    } else if booked.is_none() && groups.iter().any(|g| !g.invalid && g.remaining >= amount) {
        let config: String = conn
            .query_row(
                "SELECT config_json FROM wallets WHERE profile_id=? AND id=?",
                [profile, row["wallet_id"].as_str().unwrap_or_default()],
                |r| r.get(0),
            )
            .map_err(database)?;
        let config: Value = serde_json::from_str(&config).unwrap_or_default();
        if let (Some(raw), Some(txid), Some(network)) = (
            row["raw_json"].as_str(),
            row["external_id"].as_str(),
            config["network"].as_str(),
        ) {
            parents = trace::parents(conn, raw, txid, network)?;
        }
    }
    let can_move = result["dependent_returns"] != true;
    if send && can_move && booked.is_none_or(|g| g.history.len() > 1) {
        choices.push(json!({"action":"new","before_msat":"0","after_msat":amount.to_string()}));
    }
    for group in &groups {
        if !can_move
            || group.history.iter().any(|leg| leg.id == id)
            || group.asset != "BTC"
            || !group.can_book(at, amount, send)
        {
            continue;
        }
        let Some(first) = group.locks.first() else {
            continue;
        };
        let after = if send {
            group.remaining + amount
        } else {
            group.remaining - amount
        };
        let mut choice = json!({"action":if send {"topup"} else {"return"},
            "source":first,"loan_id":group.loan,"date":group.history[0].date,"name":group.name,
            "review":after != 0 && (!send || !group.returns.is_empty()),
            "before_msat":group.remaining.to_string(),"after_msat":after.to_string()});
        if !parents.is_empty() {
            for lock in &group.locks {
                let (leg, principal, _) = movement(conn, profile, lock)?;
                if parents.iter().any(|p| leg["external_id"] == *p) {
                    let path = trace::trace(conn, profile, lock, principal)?;
                    if path["receipt"]["transaction_id"] == id {
                        choice["path"] = path;
                    }
                }
            }
        }
        choices.push(choice);
    }
    let linked = choices.iter().filter(|v| v["path"].is_object()).count();
    let exact = choices.iter().filter(|v| v["after_msat"] == "0").count();
    let context = codec::sha256(
        &json!([scope.workspace_id, profile, &result, &row["fingerprint"]]).to_string(),
    );
    for choice in &mut choices {
        if linked == 1 && choice["path"].is_object() {
            choice["match"] = json!("path");
        } else if linked == 0
            && exact == 1
            && choice["after_msat"] == "0"
            && parents.is_empty()
            && row["raw_json"].as_str().is_none_or(trace::inputs_missing)
        {
            choice["match"] = json!("amount");
        }
        let binding = json!([context, choice]);
        choice["plan_digest"] = json!(codec::sha256(&binding.to_string()));
    }
    result[if booked.is_some() {
        "changes"
    } else {
        "choices"
    }] = json!(choices);
    Ok(result)
}

/// Rebuild the choices under the writer lock. The client can select one
/// digest, never supply a loan id, accounting role or amount.
pub fn execute(conn: &Connection, scope: &Scope<'_>, id: &str, digest: Option<&str>) -> Result<Py> {
    execute_named(conn, scope, id, digest, None)
}

/// Names are optional display metadata and never select an accounting target.
pub fn execute_named(
    conn: &Connection,
    scope: &Scope<'_>,
    id: &str,
    digest: Option<&str>,
    name: Option<&str>,
) -> Result<Py> {
    let Some(digest) = digest else {
        return kassiber_setup::networks::read_snapshot(conn, || py(review(conn, scope, id)?));
    };
    let lock = WriteLock::begin(conn, "review_collateral").map_err(database)?;
    kassiber_setup::networks::require_accounting(conn, scope.profile_id)?;
    let plan = review(conn, scope, id)?;
    let choice = plan[if plan["changes"].is_array() {
        "changes"
    } else {
        "choices"
    }]
    .as_array()
    .and_then(|v| v.iter().find(|c| c["plan_digest"] == digest))
    .ok_or_else(|| {
        AppError::new(
            "loan_plan_stale",
            "Review this transaction again before booking it.",
        )
    })?;
    let action = choice["action"].as_str().unwrap_or_default();
    if name.is_some() && !matches!(action, "new" | "rename") {
        return Err(AppError::new(
            "validation",
            "Only a new loan or rename accepts a name.",
        ));
    }
    if action == "rename" {
        let name = name.ok_or_else(|| AppError::new("validation", "A name is required."))?;
        loans::name_group(
            conn,
            scope.profile_id,
            choice["source"].as_str().unwrap_or_default(),
            name,
        )?;
        lock.commit().map_err(database)?;
        return py(json!({"transaction":id,"renamed":true}));
    }
    let note: Option<Option<String>> = conn.query_row(
        "SELECT note FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL",
        [scope.profile_id,id],|r|r.get(0)).optional().map_err(database)?;
    if note.is_some() {
        let removed = loans::execute(conn, scope, &Command::Unmark { txid: id.into() })?;
        if action == "remove" {
            lock.commit().map_err(database)?;
            return Ok(removed);
        }
    }
    let role = match (action == "borrowed", plan["send"] == true) {
        (true, true) => "principal-repaid",
        (true, false) => "principal-received",
        (false, true) => "collateral",
        (false, false) => "returned",
    };
    let mark = loans::execute(
        conn,
        scope,
        &Command::Mark {
            expected_payment_msat: None,
            interest_msat: None,
            txid: id.into(),
            mark_as: role.into(),
            note: note.flatten().map_or(Py::Null, s),
            loan_id: choice["loan_id"].as_str().map(str::to_owned),
        },
    )?;
    if let Some(name) = name {
        loans::name_group(conn, scope.profile_id, id, name)?;
    }
    if let Some(source) = choice["source"]
        .as_str()
        .filter(|_| choice["loan_id"].is_null())
    {
        loans::execute(
            conn,
            scope,
            &Command::Link {
                txids: vec![source.into(), id.into()],
                loan_id: None,
            },
        )?;
    }
    lock.commit().map_err(database)?;
    Ok(kassiber_envelope::dict([
        ("transaction", s(id)),
        (
            "role",
            kassiber_envelope::get(&mark, "role")
                .cloned()
                .unwrap_or(Py::Null),
        ),
    ]))
}
