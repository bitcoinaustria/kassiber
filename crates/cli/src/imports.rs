//! The imports command family; decisions and persistence live in kassiber-imports.
use kassiber_envelope::{dict, s, set, AppError};
use kassiber_imports::Operation;
use kassiber_pyjson::Value;
use kassiber_runtime::store::Book;

use crate::argparse::Namespace;

pub fn execute(
    namespace: &Namespace,
    book: &mut dyn Book,
) -> Result<(&'static str, Value), AppError> {
    let (_, profile_id) =
        book.resolve_scope(namespace.get("workspace"), namespace.get("profile"))?;
    match namespace.text("imports_command") {
        Some("list") => {
            let limit = namespace.get("limit").cloned().unwrap_or(Value::Null);
            if namespace.flag("history") {
                if namespace.text("wallet").is_some() {
                    return Err(AppError::new(
                        "validation",
                        "Whole imports can span wallets. Omit --wallet to list history.",
                    ));
                }
                let history = book.import_runs(Operation::History {
                    include_sources: false,
                    profile_id,
                    limit,
                    before: namespace.text("before").map(str::to_owned),
                })?;
                return Ok(("imports.list", dict([("history", history)])));
            }
            if namespace.text("before").is_some() {
                return Err(AppError::new(
                    "validation",
                    "The before cursor requires import history.",
                ));
            }
            let batches = book.import_runs(Operation::List {
                profile_id,
                wallet: namespace
                    .text("wallet")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                limit,
            })?;
            Ok(("imports.list", dict([("batches", batches)])))
        }
        Some("rollback") => {
            let batch = namespace.text("batch").unwrap_or_default().to_owned();
            if namespace.flag("dry_run") || !namespace.flag("confirm") {
                let mut plan = book.import_runs(Operation::Plan { profile_id, batch })?;
                set(&mut plan, "applied", Value::Bool(false));
                set(
                    &mut plan,
                    "hint",
                    s("Review all deletions, then repeat with --confirm --plan-digest <plan_digest>."),
                );
                Ok(("imports.rollback.plan", plan))
            } else {
                let plan_digest = namespace
                    .text("plan_digest")
                    .ok_or_else(|| {
                        AppError::new("validation", "Confirmation requires --plan-digest.")
                            .with_hint(
                                "Preview without --confirm and use the returned plan_digest.",
                            )
                    })?
                    .to_owned();
                let result = book.import_runs(Operation::Rollback {
                    profile_id,
                    batch,
                    plan_digest,
                })?;
                Ok(("imports.rollback", result))
            }
        }
        _ => unreachable!("registered imports leaf"),
    }
}
