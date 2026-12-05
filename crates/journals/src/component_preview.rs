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
use kassiber_envelope::{get, py_str, s, set, truthy, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::Connection;
use kassiber_transfers::{Scope, Sources};
use std::collections::BTreeSet;

/// The most refused compilations a plan lists.
const MAX_FAILURES: usize = 20;

/// `plan` with `compile_failures` added when a component it activates would
/// fail to compile. A plan that activates nothing, or whose copy cannot be
/// built, comes back unchanged: this is advice on top of the plan, and the
/// apply refuses on its own terms.
pub fn with_compile_failures(
    conn: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    mut plan: Value,
    sources: &dyn Sources,
) -> Value {
    if !activates(args, &plan) {
        return plan;
    }
    if let Ok(failures) = failures(conn, scope, args, &plan, sources) {
        if !failures.is_empty() {
            set(&mut plan, "compile_failures", Value::List(failures));
        }
    }
    plan
}

/// Whether applying the plan leaves an authored-active component to compile.
fn activates(args: &Value, plan: &Value) -> bool {
    match get(args, "action").map(py_str).as_deref() {
        Some("create") => get(plan, "activate").is_some_and(truthy),
        Some("revise") | Some("undo") => get(args, "activate").is_some_and(truthy),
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
    let refusal = |error: Refusal| AppError::new("internal_error", error.to_string());
    let key = |conn: &Connection| -> Result<String, Refusal> {
        conn.query_row("SELECT lower(hex(randomblob(32)))", [], |row| row.get(0))
            .map_err(Refusal::from)
    };
    let copy = pipeline::memory_snapshot(conn, || key(conn)).map_err(refusal)?;
    // The build reads inside the write transaction the apply opens; the
    // copy is dropped with it, unsaved.
    let _simulation = copy
        .unchecked_transaction()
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
    .map_err(|error| AppError::new("internal_error", format!("{error:?}")))?;
    issues
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(compile_failure::summary)
        .filter(|failure| {
            failure["component_id"]
                .as_str()
                .is_some_and(|id| planned.contains(id))
        })
        .take(MAX_FAILURES)
        .map(|failure| {
            kassiber_custody::codec::from_json(&failure)
                .map_err(|message| AppError::new("internal_error", message))
        })
        .collect()
}
