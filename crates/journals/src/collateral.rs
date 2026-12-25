//! Transaction-local review over existing loan marks. No loan record or wallet.
//! A local graph can suggest a choice. Only explicit confirmation writes a mark.
mod trace;

use crate::report_blockers::sql_error as database;
use kassiber_custody::codec::{self, to_json};
use kassiber_envelope::{s, AppError};
use kassiber_pyjson::Value as Py;
use kassiber_store::{rusqlite::Connection, WriteLock};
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
        || !matches!(row["direction"].as_str(), Some("inbound" | "outbound"))
    {
        return Err(AppError::new(
            "validation",
            "Choose an active Bitcoin transaction",
        ));
    }
    Ok((row, amount, at))
}

fn review(conn: &Connection, scope: &Scope<'_>, id: &str) -> Result<Value> {
    let profile = scope.profile_id;
    let (row, amount, at) = movement(conn, profile, id)?;
    let send = row["direction"] == "outbound";
    let version: i64 = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id=? AND workspace_id=?",
            [profile, scope.workspace_id],
            |r| r.get(0),
        )
        .map_err(database)?;
    // Its own borrowed-Bitcoin mark is no link: the booking replaces it.
    let reserved: bool = conn
        .query_row(
            &format!(
                "SELECT (SELECT count(*) FROM ({LINKED_TRANSACTIONS}) WHERE transaction_id=?2)
                    > (SELECT count(*) FROM loan_legs WHERE profile_id=?1 AND transaction_id=?2
                       AND deleted_at IS NULL
                       AND role IN ('loan_principal_received','loan_principal_repaid'))"
            ),
            [profile, id],
            |r| r.get(0),
        )
        .map_err(database)?;
    let groups = loans::collateral(conn, profile)?;
    let mut result = json!({"transaction":id,"send":send,"amount_msat":amount.to_string(),"input_version":version,"choices":[]});
    let booked = groups
        .iter()
        .find(|g| g.locks.iter().chain(&g.returns).any(|leg| leg == id));
    if let Some(g) = booked {
        result["remaining_msat"] = json!(g.remaining.to_string());
        result["review"] = json!(g.needs_review());
    }
    if reserved && booked.is_none() {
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
    } else if !reserved && groups.iter().any(|g| !g.invalid && g.remaining >= amount) {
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
    if reserved {
        return Ok(result);
    }
    let mut choices = Vec::new();
    if send {
        choices.push(json!({"after_msat":amount.to_string()}));
    }
    for group in groups {
        if group.asset != "BTC" || !group.can_book(at, amount, send) {
            continue;
        }
        let Some(first) = group.locks.first() else {
            continue;
        };
        let (source, _, _) = movement(conn, profile, first)?;
        let after = if send {
            group.remaining + amount
        } else {
            group.remaining - amount
        };
        let mut choice = json!({"source":first,"loan_id":group.loan,"date":source["occurred_at"],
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
        let binding = json!([
            scope.workspace_id,
            profile,
            &result,
            &row["fingerprint"],
            choice
        ]);
        choice["plan_digest"] = json!(codec::sha256(&binding.to_string()));
    }
    result["choices"] = json!(choices);
    Ok(result)
}

/// Rebuild the choices under the writer lock. The client can select one
/// digest, never supply a loan id, accounting role or amount.
pub fn execute(conn: &Connection, scope: &Scope<'_>, id: &str, digest: Option<&str>) -> Result<Py> {
    let Some(digest) = digest else {
        return kassiber_setup::networks::read_snapshot(conn, || py(review(conn, scope, id)?));
    };
    let lock = WriteLock::begin(conn, "review_collateral").map_err(database)?;
    kassiber_setup::networks::require_accounting(conn, scope.profile_id)?;
    let plan = review(conn, scope, id)?;
    let choice = plan["choices"]
        .as_array()
        .and_then(|v| v.iter().find(|c| c["plan_digest"] == digest))
        .ok_or_else(|| {
            AppError::new(
                "loan_plan_stale",
                "Review this transaction again before booking it.",
            )
        })?;
    let role = if plan["send"] == true {
        "collateral"
    } else {
        "returned"
    };
    // Only a borrowed-Bitcoin mark can be here. Remove it first, so the booking takes
    // the loan of the confirmed choice and never the old mark's.
    let marked: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM loan_legs
             WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL)",
            [scope.profile_id, id],
            |r| r.get(0),
        )
        .map_err(database)?;
    if marked {
        loans::execute(conn, scope, &Command::Unmark { txid: id.into() })?;
    }
    let mark = loans::execute(
        conn,
        scope,
        &Command::Mark {
            txid: id.into(),
            mark_as: role.into(),
            note: Py::Null,
            loan_id: choice["loan_id"].as_str().map(str::to_owned),
        },
    )?;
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
