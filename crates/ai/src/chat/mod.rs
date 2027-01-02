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
pub mod workspace;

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

/// Transactions and reports also include journals. Offer the same single-use
/// review workflow there as in Review, instead of a competing per-row write.
pub(crate) fn review_tools(entries: &mut Vec<&'static crate::catalog::ToolEntry>) {
    if !entries
        .iter()
        .any(|e| e.name == "ui.journals.quarantine.resolve")
    {
        return;
    }
    entries.retain(|e| e.name != "ui.journals.quarantine.resolve");
    for name in [
        "ui.review.cases",
        plans::REVIEW_PLAN,
        plans::REVIEW_APPLY,
        "ui.review.receipt",
    ] {
        if !entries.iter().any(|e| e.name == name) {
            if let Some(entry) = crate::catalog::get_tool(name) {
                entries.push(entry);
            }
        }
    }
}

/// The initial catalog and tools loaded mid-answer share one chat contract.
/// Other callers still use the executor's original argument schemas.
pub(crate) fn definition(entry: &crate::catalog::ToolEntry) -> Value {
    let mut tool = entry.to_responses_tool();
    let choices = |names: &[&str]| Value::List(names.iter().copied().map(s).collect());
    let string_enum = |names: &[&str]| dict([("type", s("string")), ("enum", choices(names))]);
    let description = match entry.name.as_str() {
        "ui.review.cases" | "ui.review.worklist" => {
            parameter(&mut tool, "view", string_enum(&["summary", "details"]), &[]);
            if entry.name == "ui.review.cases" {
                "Auto defaults to page counts by reason and input_version. Use view=details for individual cases and pagination. Follow next_cursor until null before claiming complete coverage. Supported operations do not establish a suitable repair."
            } else {
                "Auto defaults to review counts. Use view=details only for individual worklist items."
            }
        }
        "ui.transfers.bulk_pair" => "Match all qualifying transfers only when requested. Default exact skips conflicts and previously unpaired edges. Strong matches require review.",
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
            let hint = format!("For missing prices or replacing market quotes, plan all supported rows together (up to 50), then call ui_review_apply once with apply_with. Never test-write a first row. Use one price_override per transaction_id with reason and exactly one decimal string: fiat_value for a known total or fiat_rate for a unit price. For a combined payment sum only its constituent invoices, never use a whole-sheet average. Reconcile the planned total to those invoices. Leave unsupported rows unresolved. Never borrow an inbound rate for an outbound payment or claim user confirmation without explicit evidence for that row. Use expected_input_version from ui_workspace_health summary.journals.journal_input_version or ui_review_cases summary.input_version (input_version in details). {description}Returns apply_with for ui_review_apply.");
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
