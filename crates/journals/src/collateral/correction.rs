//! Reassign whole payments from one pledge. The editor sends only destinations
//! keyed by transaction, never amounts, roles, balances or persistent loan ids.
use super::*;
use loans::{Collateral, Leg};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "lowercase")]
enum Target {
    New,
    Existing(String),
    Remove,
}

struct Plan {
    preview: Value,
    assignments: BTreeMap<Target, Vec<Leg>>,
}

fn invalid() -> AppError {
    AppError::new(
        "validation",
        "Review the collateral payments and destinations again.",
    )
}

fn summary(g: &Collateral) -> Value {
    json!({"source":g.locks.first(),"name":g.name,"date":g.history[0].date,
        "remaining_msat":(!g.invalid).then(||g.remaining.to_string())})
}

fn effect(before: Option<&Collateral>, legs: Vec<Leg>) -> Value {
    let posted = |group: &Collateral| {
        group
            .history
            .iter()
            .filter(|l| l.lock)
            .try_fold(0i128, |sum, l| sum.checked_add(l.amount?))
            .map(|n| n.to_string())
    };
    let after = Collateral::regroup(legs);
    let mut out = before
        .map(summary)
        .unwrap_or_else(|| json!({"remaining_msat":"0"}));
    out["after_msat"] = json!((!after.invalid).then(|| after.remaining.to_string()));
    out["posted_before_msat"] = json!(before.map_or_else(|| Some("0".to_owned()), posted));
    out["posted_after_msat"] = json!(posted(&after));
    out["review"] = json!(after.needs_review());
    out["empty"] = json!(after.history.is_empty());
    if let Some((leg, short)) = after.shortfall() {
        out["short"] = json!({"transaction":leg.id,"date":leg.date,"msat":short.to_string()});
    }
    out
}

fn prepare(conn: &Connection, scope: &Scope<'_>, id: &str, edits: &Py) -> Result<Plan> {
    let request = to_json(edits);
    let mut moves: BTreeMap<String, Target> =
        serde_json::from_value(request.clone()).map_err(|_| invalid())?;
    let profile = scope.profile_id;
    let version: i64 = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id=? AND workspace_id=?",
            [profile, scope.workspace_id],
            |r| r.get(0),
        )
        .map_err(database)?;
    let groups = loans::collateral(conn, profile)?;
    let source = groups
        .iter()
        .find(|g| g.asset == "BTC" && g.history.iter().any(|l| l.id == id))
        .filter(|g| g.history.len() > 1 && g.valid_movements())
        .ok_or_else(invalid)?;
    let mut preview = json!({"transaction":id,"input_version":version,"correction":request});
    history(source, &mut preview);
    let mut assignments = BTreeMap::<Target, Vec<Leg>>::new();
    let mut retained = Vec::new();
    for leg in &source.history {
        if let Some(target) = moves.remove(&leg.id) {
            movement(conn, profile, &leg.id)?;
            if reserved(conn, profile, &leg.id)? {
                return Err(invalid());
            }
            assignments.entry(target).or_default().push(leg.clone());
        } else {
            retained.push(leg.clone());
        }
    }
    if !moves.is_empty() {
        return Err(invalid());
    }
    let mut original = effect(Some(source), retained);
    original["original"] = json!(true);
    let mut effects = vec![original];
    let mut destinations = vec![];
    let mut matched = 0;
    for group in &groups {
        let Some(anchor) = group.locks.first() else {
            continue;
        };
        if group.asset != "BTC" || !group.valid_movements() || group.loan == source.loan {
            continue;
        }
        destinations.push(summary(group));
        if let Some(moved) = assignments.get(&Target::Existing(anchor.clone())) {
            movement(conn, profile, anchor)?;
            if reserved(conn, profile, anchor)? {
                return Err(invalid());
            }
            matched += 1;
            let legs = group.history.iter().chain(moved).cloned().collect();
            effects.push(effect(Some(group), legs));
        }
    }
    if matched
        != assignments
            .keys()
            .filter(|t| matches!(t, Target::Existing(_)))
            .count()
    {
        return Err(invalid());
    }
    if let Some(legs) = assignments.get(&Target::New) {
        effects.push(effect(None, legs.clone()));
    }
    let valid = !assignments.is_empty() && effects.iter().all(|v| v["after_msat"].is_string());
    preview["destinations"] = Value::Array(destinations);
    preview["effects"] = Value::Array(effects);
    if valid {
        let binding = json!([
            "collateral-correction",
            scope.workspace_id,
            profile,
            preview
        ]);
        preview["plan_digest"] = json!(codec::sha256(&binding.to_string()));
    }
    Ok(Plan {
        preview,
        assignments,
    })
}

pub fn review_correction(conn: &Connection, scope: &Scope<'_>, id: &str, edits: &Py) -> Result<Py> {
    kassiber_setup::networks::read_snapshot(conn, || py(prepare(conn, scope, id, edits)?.preview))
}

pub fn apply_correction(
    lock: &WriteLock<'_>,
    scope: &Scope<'_>,
    id: &str,
    edits: &Py,
    digest: &str,
) -> Result<Py> {
    let conn = lock.conn();
    kassiber_setup::networks::require_accounting(conn, scope.profile_id)?;
    let plan = prepare(conn, scope, id, edits)?;
    if plan.preview["plan_digest"].as_str() != Some(digest) {
        return Err(AppError::new(
            "loan_plan_stale",
            "Review this correction again before saving.",
        ));
    }
    // A nested lock rolls back even if a caller handles an error and commits
    // other work. Remove affected returns first to preserve the normal guards.
    let savepoint = WriteLock::begin(conn, "correct_collateral").map_err(database)?;
    let mut notes = BTreeMap::new();
    for lock in [false, true] {
        for leg in plan
            .assignments
            .values()
            .flatten()
            .filter(|l| l.lock == lock)
        {
            let note:Option<String>=conn.query_row(
                "SELECT note FROM loan_legs WHERE profile_id=? AND transaction_id=? AND deleted_at IS NULL",
                [scope.profile_id,&leg.id],|r|r.get(0)).map_err(database)?;
            notes.insert(&leg.id, note.map_or(Py::Null, s));
            loans::execute(
                conn,
                scope,
                &Command::Unmark {
                    txid: leg.id.clone(),
                },
            )?;
        }
    }
    for (target, legs) in &plan.assignments {
        let mut ids = match target {
            Target::Remove => continue,
            Target::Existing(anchor) => vec![anchor.clone()],
            Target::New => vec![],
        };
        for leg in legs {
            loans::execute(
                conn,
                scope,
                &Command::Mark {
                    expected_payment_msat: None,
                    interest_msat: None,
                    txid: leg.id.clone(),
                    mark_as: if leg.lock { "collateral" } else { "returned" }.into(),
                    note: notes.remove(&leg.id).ok_or_else(invalid)?,
                    loan_id: None,
                },
            )?;
            ids.push(leg.id.clone());
        }
        if ids.len() > 1 {
            loans::execute(
                conn,
                scope,
                &Command::Link {
                    txids: ids,
                    loan_id: None,
                },
            )?;
        }
    }
    savepoint.commit().map_err(database)?;
    py(json!({"transaction":id,"corrected":true}))
}
