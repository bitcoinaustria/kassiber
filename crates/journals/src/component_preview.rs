//! A component plan's compile check: why a component the plan activates
//! would not resolve, before the owner applies it.
//!
//! `transfers.components.plan` validates conservation, anchors and
//! membership, but the quantity compiler runs only when journals are built.
//! A component that passes the plan and then fails to compile holds its rows
//! as `custody_quantity_unresolved`. This applies the plan to a private
//! in-memory copy of the book, builds the journal state there and names the
//! planned components the compiler refuses, with the rule and amounts
//! (`kassiber_custody::quantity::compile_failure`). The copy is dropped; the
//! book is not written and the plan grants nothing. The apply re-checks.
use crate::{pipeline, review_workflow, Refusal};
use kassiber_custody::quantity::compile_failure;
use kassiber_envelope::{dict, get, py_str, s, set, truthy, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::Connection;
use kassiber_transfers::{Scope, Sources};
use std::collections::BTreeSet;

/// `plan` with what its compile check found, when it activates a component:
/// `compile_failures` lists every planned component the compiler would refuse
/// (a batch holds at most 50 components, so the list is never cut), and
/// `compile_check_incomplete` says the check itself could not run, with the
/// error's code. Both are absent when every planned component compiles, so a
/// clean plan reads as it did before the check existed. The apply refuses on
/// its own terms either way.
pub fn with_compile_failures(
    conn: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    plan: Value,
    sources: &dyn Sources,
) -> Value {
    if !activates(args, &plan) {
        return plan;
    }
    let found = failures(conn, scope, args, &plan, sources);
    report(plan, found)
}

/// The plan with the check's outcome: failures, an incomplete check, or
/// nothing when it passed.
fn report(mut plan: Value, found: Result<Vec<Value>, AppError>) -> Value {
    match found {
        Ok(failures) if failures.is_empty() => {}
        Ok(failures) => set(&mut plan, "compile_failures", Value::List(failures)),
        Err(error) => {
            let code = if error.code.is_empty() {
                "internal_error"
            } else {
                error.code.as_str()
            };
            set(
                &mut plan,
                "compile_check_incomplete",
                dict([("code", s(code)), ("hint", s(INCOMPLETE_HINT))]),
            );
        }
    }
    plan
}

const INCOMPLETE_HINT: &str = "Kassiber could not check whether the planned components \
compile. Apply them only after reviewing the plan; after applying, process journals and \
read the quarantine for any component that does not resolve.";

/// A refusal of the copy or of its journal build with its own code: a busy
/// book stays `review_transaction_active`, a typed build failure keeps its
/// code, and an untyped one reads as `journal_build_failed`.
fn typed(refusal: Refusal) -> AppError {
    match refusal.code.clone() {
        Some(code) if !code.is_empty() => AppError::new(code, refusal.message.clone()),
        _ if refusal.family == "AppError" => crate::service::application_error(refusal),
        _ => AppError::new("journal_build_failed", refusal.message.clone()),
    }
}

/// Whether applying the plan leaves an authored-active component to compile.
/// `undo` restores a draft and cannot activate in the same step.
fn activates(args: &Value, plan: &Value) -> bool {
    match get(args, "action").map(py_str).as_deref() {
        Some("create") => get(plan, "activate").is_some_and(truthy),
        Some("revise") => get(args, "activate").is_some_and(truthy),
        Some("activate") => true,
        _ => false,
    }
}

fn failures(
    conn: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    plan: &Value,
    sources: &dyn Sources,
) -> Result<Vec<Value>, AppError> {
    let key = |conn: &Connection| -> Result<String, Refusal> {
        conn.query_row("SELECT lower(hex(randomblob(32)))", [], |row| row.get(0))
            .map_err(Refusal::from)
    };
    let copy = pipeline::memory_snapshot(conn, || key(conn)).map_err(typed)?;
    // The build reads inside the write transaction the apply opens; the
    // copy is dropped with it, unsaved.
    let _simulation = kassiber_store::write_transaction(&copy)
        .map_err(|error| AppError::new("internal_error", error.to_string()))?;
    let mut request = args.clone();
    set(
        &mut request,
        "expected_input_version",
        get(plan, "input_version").cloned().unwrap_or(Value::Null),
    );
    let applied = kassiber_transfers::execute_with_sources(
        &copy,
        scope,
        "transfers.components.apply",
        &request,
        sources,
    )?;
    let mut planned = BTreeSet::new();
    let mut note = |component: &Value| {
        if get(component, "state") == Some(&s("active")) {
            if let Some(id) = get(component, "id") {
                planned.insert(py_str(id));
            }
        }
    };
    match (get(&applied, "components"), get(&applied, "component")) {
        (Some(Value::List(components)), _) => components.iter().for_each(&mut note),
        (_, Some(component)) => note(component),
        _ => {}
    }
    if planned.is_empty() {
        return Ok(Vec::new());
    }
    let as_of = sources.now_precise(&copy)?;
    let issues = review_workflow::with_state(&copy, scope, &as_of, |state| {
        Ok(state.custody_quantity["issues"].clone())
    })
    .map_err(|error| match error {
        review_workflow::Error::Service(error) => error,
        review_workflow::Error::Build(refusal) => typed(refusal),
    })?;
    let issues = issues.as_array().cloned().unwrap_or_default();
    let assets = crate::quarantine::transaction_assets(
        &copy,
        scope.profile_id,
        &compile_failure::transaction_ids(&issues),
    )?;
    let asset_of = |id: &str| assets.get(id).cloned();
    issues
        .iter()
        .filter_map(|issue| compile_failure::summary(issue, &asset_of))
        .filter(|failure| {
            failure["component_id"]
                .as_str()
                .is_some_and(|id| planned.contains(id))
        })
        .map(|failure| {
            kassiber_custody::codec::from_json(&failure)
                .map_err(|message| AppError::new("internal_error", message))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Value {
        dict([("activate", Value::Bool(true))])
    }

    #[test]
    fn a_check_that_could_not_run_is_reported_not_clean() {
        let out = report(plan(), Err(AppError::new("custody_review_plan_stale", "x")));
        let incomplete = get(&out, "compile_check_incomplete").unwrap();
        assert_eq!(
            get(incomplete, "code"),
            Some(&s("custody_review_plan_stale"))
        );
        assert_eq!(get(incomplete, "hint"), Some(&s(INCOMPLETE_HINT)));
        assert!(get(&out, "compile_failures").is_none());
        // A clean check adds nothing; failures are listed in full.
        assert_eq!(report(plan(), Ok(vec![])), plan());
        let many: Vec<Value> = (0..50).map(|i| s(i.to_string())).collect();
        let out = report(plan(), Ok(many.clone()));
        assert_eq!(get(&out, "compile_failures"), Some(&Value::List(many)));
    }

    #[test]
    fn an_incomplete_check_keeps_the_refusal_s_code() {
        let mut busy = Refusal::new(
            "AppError",
            "Finish the current write transaction before planning a review",
        );
        busy.code = Some("review_transaction_active".into());
        assert_eq!(typed(busy).code, "review_transaction_active");
        let mut build = Refusal::new("RuntimeError", "typed build failure");
        build.code = Some("custody_projection_invariant".into());
        assert_eq!(typed(build).code, "custody_projection_invariant");
        let untyped = Refusal::new("ValueError", "bad build");
        assert_eq!(typed(untyped).code, "journal_build_failed");
    }

    #[test]
    fn undo_and_drafts_are_not_checked() {
        let args = |action: &str, activate: bool| {
            dict([("action", s(action)), ("activate", Value::Bool(activate))])
        };
        assert!(activates(&args("revise", true), &plan()));
        assert!(activates(&args("activate", false), &plan()));
        assert!(!activates(&args("undo", true), &plan()));
        assert!(!activates(&args("revise", false), &plan()));
        assert!(!activates(
            &args("create", false),
            &dict([("activate", Value::Bool(false))])
        ));
    }
}
