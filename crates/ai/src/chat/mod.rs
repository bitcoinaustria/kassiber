//! In-product chat (R6-7): `ai.chat` and its controls, chat history, and
//! the pieces `kassiber chat` shares with the daemon. The daemon registers
//! the chat kinds and the CLI its leaves only behind the chat gate (design
//! §7 item 1): chat stays out of product builds until every tool it can
//! call is native.

mod agent;
pub mod args;
mod attachment;
pub mod client;
mod display;
pub mod files;
pub mod history;
mod plans;
pub(crate) mod private;
pub(crate) mod rank;
pub mod registry;
pub mod resume;
pub mod screen;
pub mod store;
mod think;
pub mod turn;

pub use args::{validate, Validated};
pub use client::{ChatClient, ProviderSnapshot};
pub use private::quarantine_counts;
pub use registry::{registry_key, ActiveChat, ActiveChats};
pub use turn::{Turn, TurnHost, Worker};

use crate::pyval::{field, pop};
use kassiber_envelope::{dict, s, set};
use kassiber_pyjson::Value;

fn parameter(tool: &mut Value, key: &str, schema: Value, required: &[&str]) {
    let mut params = field(tool, "parameters").clone();
    let mut props = pop(&mut params, "properties");
    set(&mut props, key, schema);
    set(&mut params, "properties", props);
    if !required.is_empty() {
        set(
            &mut params,
            "required",
            Value::List(required.iter().copied().map(s).collect()),
        );
    }
    set(tool, "parameters", params);
}

/// The initial catalog and tools loaded mid-answer share one chat contract.
/// Other callers still use the executor's original argument schemas.
pub(crate) fn definition(entry: &crate::catalog::ToolEntry) -> Value {
    let mut tool = entry.to_responses_tool();
    let choices = |names: &[&str]| Value::List(names.iter().copied().map(s).collect());
    let string_enum = |names: &[&str]| dict([("type", s("string")), ("enum", choices(names))]);
    let description = match entry.name.as_str() {
        "ui.report.blockers" => {
            parameter(&mut tool, "view", string_enum(&["summary", "price_count", "details"]), &["view"]);
            "Only readiness flags, counts and current quarantine reason codes are in summary. price_count gives the missing price count alone. Use details for a drill-down."
        }
        "ui.journals.quarantine.groups" => {
            parameter(&mut tool, "view", string_enum(&["summary", "details"]), &[]);
            "Read quarantine counts by reason. No amounts or individual records by default. Use details for groups, amounts, members, group_id or cursor."
        }
        "ui.imports.rollback.plan" => "Preview rollback without writing. batch=latest returns counts and blockers only. An actual rollback plan needs an exact batch ID. Deleting reviewed work requires desktop review.",
        "ui.transactions.search" => {
            let mut field = string_enum(&["description", "note", "counterparty", "any"]);
            set(&mut field, "description", s(private::SEARCH_SCOPE));
            parameter(&mut tool, "query_field", field, &["query", "query_field"]);
            "Search transaction metadata in the specified field. Use view=summary for principal totals, view=observations for dates and amounts, view=count for counts."
        }
        attachment::PLAN => "Check duplicates or plan a ledger import without writing. Use the requested wallet, validated table selections and confirmed fee convention. Omit column_map for recognized layouts. A ready plan returns apply_with.",
        plans::REVIEW_PLAN => {
            let effects = dict([
                ("type", s("boolean")),
                ("description", s("Include before/after figures and tax delta for a what-if question.")),
            ]);
            parameter(&mut tool, "include_effects", effects, &[]);
            let description = entry.description.trim_end_matches("Returns the exact artifact for consent.");
            let hint = format!("{description}Returns apply_with for ui_review_apply.");
            set(&mut tool, "description", s(hint));
            return tool;
        }
        attachment::APPLY | plans::REVIEW_APPLY => {
            let params = dict([
                ("type", s("object")),
                ("additionalProperties", Value::Bool(false)),
                ("required", choices(&["plan_ref"])),
                ("properties", dict([("plan_ref", dict([("type", s("string"))]))])),
            ]);
            set(&mut tool, "parameters", params);
            if entry.name == attachment::APPLY {
                "Apply a ready import. Pass only apply_with from ui_wallets_import_attachment_plan in this answer. The receipt includes wallet_transaction_count."
            } else {
                "Apply an atomic review batch. Pass only apply_with from ui_review_plan in this answer. Check readiness separately."
            }
        }
        _ => return tool,
    };
    set(&mut tool, "description", s(description));
    tool
}
