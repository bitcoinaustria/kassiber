//! Automatic disclosures are constructed from typed fields. Never forward a
//! new field, a tool error, maintenance metadata or a sample row by default.
use crate::projections::only;
use crate::pyval::{field, int, text};
use kassiber_envelope::{dict, get, s, set};
use kassiber_pyjson::Value;

mod book;
pub(crate) use book::prepare_figures;
pub(super) use book::{observation, tied_observation};
mod preview;
pub(super) use preview::Disclosures;

pub(super) const INSTRUCTIONS: &str = "\
Private sharing. Kassiber handles consent for details and changes. Do not ask for tool permission in prose. \
Request the smallest useful result. Independent reads in one round can share a preview. \
Respect refusals. Never infer withheld data. Use verified_fields and reverted_fields as receipts. \
Copy returned undo.arguments and apply_with unchanged. A preview never authorizes a write.\n";

fn counts(data: &Value, fields: &[&str]) -> Value {
    let mut out = Value::Dict(Vec::new());
    for key in fields {
        if let Some(value @ (Value::Int(_) | Value::Bool(_))) = get(data, key) {
            set(&mut out, key, value.clone());
        }
    }
    out
}

fn unused_columns(data: &Value, out: &mut Value) {
    if let Some(Value::List(indices)) = get(data, "unused_column_numbers") {
        let safe = indices
            .iter()
            .filter_map(int)
            .filter(|i| (1..=256).contains(i))
            .take(256)
            .map(Value::from)
            .collect();
        set(out, "unused_column_numbers", Value::List(safe));
    }
}

fn analysis(data: &Value) -> Value {
    let mut out = counts(
        data,
        &[
            "supported",
            "template",
            "confident",
            "rows_read",
            "row_kinds_from_amount_sign",
            "amount_units_unconfirmed",
            "asset_column_unmapped",
            "fee_convention_needed",
            "sends_with_fee",
            "rows_parsed_without_fee_question",
            "rows_needing_fee_answer",
            "issues_truncated",
            "fee_column_unmapped",
            "first_row_is_preamble",
        ],
    );
    // The analyzer counts every row. Its 'truncated' flag describes sample
    // cells, which never travel in this projection. Do not let a model read
    // it as a partial check, or interpret 'mapped' as a column count.
    for (field_name, label) in [("mapped", "rows_mapped"), ("errors", "row_errors")] {
        if let Some(n) = int(field(data, field_name)).filter(|n| *n >= 0) {
            set(&mut out, label, Value::from(n));
        }
    }
    if get(data, "fee_convention_needed") == Some(&Value::Bool(true)) {
        set(&mut out, "mapping_status", s("Mapped rows include rows waiting for a fee answer. Only rows_parsed_without_fee_question parsed without that question. A ready import requires a successful plan."));
    }
    if let Some(Value::List(rows)) = get(data, "row_issues") {
        let issues = rows
            .iter()
            .take(25)
            .filter_map(|row| {
                let n = int(field(row, "row")).filter(|n| *n > 0)?;
                let code = text(field(row, "issue"))?;
                if !matches!(
                    code.as_str(),
                    "rejected"
                        | "outbound_fee_convention"
                        | "unknown_direction"
                        | "missing_type"
                        | "unknown_type"
                        | "invalid_amount"
                        | "invalid_fee"
                        | "invalid_fiat_value"
                        | "two_bitcoin_legs"
                        | "missing_bitcoin_leg"
                        | "unsupported_fiat_currency"
                        | "type_direction_mismatch"
                        | "fee_currency_mismatch"
                        | "invalid_date"
                ) {
                    return None;
                }
                Some(dict([("row", Value::from(n)), ("issue", s(code))]))
            })
            .collect();
        set(&mut out, "row_issues", Value::List(issues));
    }
    if let Some(table) = get(data, "table") {
        set(
            &mut out,
            "table",
            counts(table, &["sheet", "columns_row", "last_row"]),
        );
    }
    if let Some(Value::List(classes)) = get(field(data, "non_entry_rows_guess"), "classes") {
        let rows = classes
            .iter()
            .take(8)
            .filter_map(|item| {
                let class = text(field(item, "class"))?;
                if !matches!(
                    class.as_str(),
                    "subtotal"
                        | "total"
                        | "heading"
                        | "balance"
                        | "opening_balance"
                        | "closing_balance"
                ) {
                    return None;
                }
                let mut out = counts(item, &["count", "rows_truncated"]);
                set(&mut out, "class", s(class));
                if let Some(Value::List(numbers)) = get(item, "rows") {
                    set(
                        &mut out,
                        "rows",
                        Value::List(
                            numbers
                                .iter()
                                .take(25)
                                .filter_map(int)
                                .filter(|n| *n > 0)
                                .map(Value::from)
                                .collect(),
                        ),
                    );
                }
                Some(out)
            })
            .collect();
        set(&mut out, "non_entry_rows_guess", Value::List(rows));
    }
    if let Some(step) = get(data, "next_step") {
        for action in [
            "import",
            "select_table",
            "pass_columns_row",
            "supply_column_map",
            "map_asset_column",
            "fix_rows",
            "confirm_amount_units",
            "map_row_kinds",
            "state_fee_convention",
            "review_problems",
            "decide_non_entry_rows",
        ] {
            if get(step, "action") == Some(&s(action)) {
                let mut next = counts(step, &["sheet_guess", "columns_row_guess"]);
                set(&mut next, "action", s(action));
                set(&mut out, "next_step", next);
                break;
            }
        }
    }
    unused_columns(data, &mut out);
    if preview::columns(data).is_some() {
        set(&mut out, "column_review_available", Value::Bool(true));
        set(&mut out, "column_review", s("Where sharing permits, analyzing the same table again can request just the column names. Respect refusals."));
    }
    out
}

fn import(data: &Value) -> Value {
    let mut out = counts(
        data,
        &[
            "ready",
            "applied",
            "wallet_transaction_count",
            "journals_invalidated",
        ],
    );
    if let Some(Value::List(blockers)) = get(data, "blockers") {
        let issues = blockers
            .iter()
            .take(25)
            .map(|item| {
                let mut issue = counts(item, &["columns_row_guess", "sheet_guess"]);
                let code = match text(field(item, "code")).as_deref() {
                    Some(
                        code @ ("attachment_not_tabular"
                        | "header_is_preamble"
                        | "columns_not_recognized"
                        | "non_entry_rows_undecided"
                        | "rows_rejected"
                        | "amount_units_unconfirmed"
                        | "asset_column_unmapped"
                        | "fee_column_unmapped"
                        | "fee_convention_unconfirmed"
                        | "row_kinds_from_amount_sign"
                        | "target_not_file_wallet"
                        | "wallet_label_taken"
                        | "nothing_to_import"
                        | "import_changed_rows"),
                    ) => s(code),
                    _ => s("other"),
                };
                set(&mut issue, "code", code);
                issue
            })
            .collect();
        set(&mut out, "blockers", Value::List(issues));
    }
    if let Some(rows) = get(data, "rows") {
        set(
            &mut out,
            "rows",
            counts(
                rows,
                &[
                    "in_file",
                    "to_import",
                    "already_present",
                    "would_update_existing",
                ],
            ),
        );
    }
    unused_columns(data, &mut out);
    // The daemon retains the actual hashes and revision in this worker.
    if get(data, "ready") == Some(&Value::Bool(true)) {
        if let Some(reference) = text(field(field(data, "apply_with"), "plan_ref"))
            .filter(|s| super::attachment::is_reference(s))
        {
            set(&mut out, "apply_with", dict([("plan_ref", s(reference))]));
        }
    }
    out
}

/// A workbook manifest includes titles, column names, file metadata and
/// examples even when no rows have been requested. Sheet numbers and table
/// coordinates are sufficient to aim the local analyzer.
fn manifest(data: &Value) -> Value {
    let mut out = counts(
        data,
        &["sheet_count", "sheets_truncated", "sheets_without_tables"],
    );
    if let Some(Value::List(sheets)) = get(data, "sheets") {
        let items = sheets
            .iter()
            .take(20)
            .map(|sheet| {
                let mut item = counts(sheet, &["index", "filled_rows", "tables_truncated"]);
                if let Some(Value::List(tables)) = get(sheet, "tables_guess") {
                    let hints = tables
                        .iter()
                        .take(8)
                        .map(|t| counts(t, &["columns_row", "data_rows", "column_count"]))
                        .collect();
                    set(&mut item, "tables_guess", Value::List(hints));
                    if tables.len() > 8 {
                        set(&mut item, "tables_truncated", Value::Bool(true));
                    }
                }
                item
            })
            .collect();
        set(&mut out, "sheets", Value::List(items));
        if sheets.len() > 20 {
            set(&mut out, "sheets_truncated", Value::Bool(true));
        }
    }
    if let Some(found) = get(data, "found") {
        set(
            &mut out,
            "found",
            counts(
                found,
                &[
                    "txids",
                    "addresses",
                    "invoices",
                    "blocks",
                    "links",
                    "invalid",
                    "keys",
                    "signing_material",
                ],
            ),
        );
    }
    out
}

/// Never echo a stored reason string just because it looks like a code.
/// Unrecognized and extension-defined causes contribute to the other count.
fn reasons(rows: &Value) -> Option<Value> {
    let Value::List(items) = rows else {
        return None;
    };
    let mut grouped = std::collections::BTreeMap::<String, i64>::new();
    for row in items {
        let n = int(field(row, "count")).filter(|n| *n > 0)?;
        let reason = text(field(row, "reason"))?;
        let key = match reason.as_str() {
            "missing_spot_price"
            | "invalid_transaction_price"
            | "pricing_review_required"
            | "at_swap_price_required"
            | "price_currency_mismatch"
            | "missing_cost_basis"
            | "insufficient_lots"
            | "custody_basis_barrier"
            | "custody_quantity_unresolved"
            | "transfer_pair_dependency_blocked"
            | "basis_provenance_incomplete"
            | "derived_transfer_group_blocked"
            | "at_swap_basis_carry_unresolved"
            | "bitcoin_rail_carry_basis_unresolved"
            | "unclassified_income_kind"
            | "non_sale_disposal_kind"
            | "missing_fee_price"
            | "transfer_mismatch"
            | "privacy_hop_unresolved"
            | "exchange_transfer_ambiguous"
            | "ownership_transfer_source_missing"
            | "ownership_transfer_destination_missing_ref"
            | "ownership_transfer_amount_mismatch"
            | "ownership_transfer_conservation_mismatch"
            | "pending_onchain_confirmation"
            | "conflicting_spend"
            | "fee_reading_needs_reimport"
            | "exchange_movement_unclassified"
            | "unscoped_transfer_review" => reason,
            _ => "other".into(),
        };
        let count = grouped.entry(key).or_default();
        *count = count.checked_add(n)?;
    }
    let mut sorted: Vec<_> = grouped.into_iter().collect();
    sorted.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    Some(Value::List(
        sorted
            .into_iter()
            .map(|(reason, n)| dict([("reason", s(reason)), ("count", Value::from(n))]))
            .collect(),
    ))
}

/// The CLI and minimized chat expose the same counts and known reasons.
pub fn quarantine_counts(data: &Value) -> Value {
    let current = get(data, "needs_processing") == Some(&Value::Bool(false))
        && get(field(data, "projection"), "status") != Some(&s("stale"));
    let mut summary = dict([("counts_current", Value::Bool(current))]);
    if current {
        summary = counts(data, &["count", "needs_processing", "waiting_count"]);
        set(&mut summary, "counts_current", Value::Bool(true));
        if let Some(rows) = reasons(field(data, "by_reason")) {
            set(&mut summary, "by_reason", rows);
        }
    } else if get(data, "needs_processing") == Some(&Value::Bool(true))
        || get(data, "reason") == Some(&s("journals_never_processed"))
    {
        set(&mut summary, "needs_processing", Value::Bool(true));
        if let Some(n) = int(field(data, "count")) {
            set(&mut summary, "previous_quarantine_count", Value::from(n));
        }
    }
    summary
}

/// A separate local projection can race a journal rebuild. Only combine
/// evidence from the same current profile, revision and processing run.
pub(crate) fn add_reasons(snapshot: &mut Value, book: &mut dyn crate::executor::Book) {
    let health = field(snapshot, "health");
    let j = field(health, "journals");
    if get(j, "needs_processing") != Some(&Value::Bool(false))
        || !int(field(j, "quarantine_count")).is_some_and(|n| n > 0)
    {
        return;
    }
    let Ok(groups) = book.read(
        "ui.journals.quarantine.groups",
        &dict([("limit", Value::from(1))]),
        "gui",
    ) else {
        return;
    };
    if get(&groups, "needs_processing") != Some(&Value::Bool(false))
        || get(field(health, "profile"), "id") != get(&groups, "profile_id")
        || [
            ("journal_input_version", "input_version"),
            ("last_processed_at", "last_processed_at"),
            ("quarantine_count", "count"),
        ]
        .iter()
        .any(|(a, b)| field(j, a) == &Value::Null || get(j, a) != get(&groups, b))
    {
        return;
    }
    if let Some(rows) = reasons(field(&groups, "by_reason")) {
        set(snapshot, "quarantine_by_reason", rows);
    }
}

/// Chat can choose a smaller answer before any results reach the provider.
/// The underlying read and its local record retain their ordinary schema.
pub(super) enum ReadView {
    LatestImport,
    ReviewCounts,
    Summary,
    Prices,
}

pub(super) const SEARCH_SCOPE: &str = "Choose query_field explicitly. Use description, counterparty or note for a named field. Use any only for a general search, including IDs, wallets, kinds and tags.";

pub(super) fn read_view(
    name: &str,
    args: &mut Value,
) -> Result<Option<ReadView>, kassiber_envelope::AppError> {
    if name == "ui.imports.rollback.plan" && get(args, "batch") == Some(&s("latest")) {
        return Ok(Some(ReadView::LatestImport));
    }
    if name == "ui.transactions.search" {
        match get(args, "query_field") {
            Some(Value::Str(v)) if v.is("any") => {
                crate::pyval::pop(args, "query_field");
            }
            Some(Value::Str(v)) if v.is("description") || v.is("counterparty") || v.is("note") => {}
            _ => return Err(kassiber_envelope::AppError::new("validation", SEARCH_SCOPE)),
        }
        return Ok(None);
    }
    let review = matches!(name, "ui.review.cases" | "ui.review.worklist");
    if !review && !matches!(name, "ui.report.blockers" | "ui.journals.quarantine.groups") {
        return Ok(None);
    }
    let Some(view) = get(args, "view") else {
        return Ok((!review).then_some(ReadView::Summary));
    };
    let projection = match view {
        Value::Str(v) if v.is("summary") && review => Some(ReadView::ReviewCounts),
        Value::Str(v) if v.is("summary") => Some(ReadView::Summary),
        Value::Str(v) if v.is("price_count") && name == "ui.report.blockers" => {
            Some(ReadView::Prices)
        }
        Value::Str(v) if v.is("details") => None,
        _ => {
            return Err(kassiber_envelope::AppError::new(
                "validation",
                "Choose a view advertised by this tool.",
            ))
        }
    };
    crate::pyval::pop(args, "view");
    Ok(projection)
}

pub(super) fn review_counts(name: &str, data: &Value) -> Value {
    if name == "ui.review.worklist" {
        return counts(
            field(data, "badges"),
            &[
                "journals_needs_processing",
                "quarantine",
                "quarantine_attention",
                "review",
                "swaps",
            ],
        );
    }
    // A cursor encodes a transaction ID. Report partial coverage without
    // sending the cursor or the underlying rows.
    let mut summary = counts(data, &["input_version", "waiting_count"]);
    let freshness = counts(
        field(data, "freshness"),
        &["is_current", "needs_processing"],
    );
    if get(&freshness, "is_current") == Some(&Value::Bool(true)) {
        if let Some(Value::List(rows)) = get(data, "cases") {
            let items = Value::List(
                rows.iter()
                    .map(|row| {
                        dict([
                            ("reason", field(row, "reason").clone()),
                            ("count", Value::from(1)),
                        ])
                    })
                    .collect(),
            );
            if let Some(grouped) = reasons(&items) {
                set(&mut summary, "page_by_reason", grouped);
            }
            set(
                &mut summary,
                "has_more",
                Value::Bool(kassiber_envelope::truthy(field(data, "next_cursor"))),
            );
        }
    }
    set(&mut summary, "freshness", freshness);
    summary
}

impl ReadView {
    pub(super) fn output(self, name: &str, result: &Value, report_pending: &mut bool) -> String {
        use crate::executor::model_copy;
        if matches!(self, Self::LatestImport) && get(result, "ok") == Some(&Value::Bool(true)) {
            let data = field(field(result, "envelope"), "data");
            return model_copy(&dict([
                ("ok", Value::Bool(true)),
                ("summary", preview::rollback_summary(data)),
                ("details_withheld", Value::Bool(true)),
            ]));
        }
        let Some(mut output) = automatic(name, result) else {
            return model_copy(&crate::executor::tool_result_denied(
                "sharing_restricted",
                None,
            ));
        };
        if get(&output, "ok") != Some(&Value::Bool(true)) {
            return model_copy(&output);
        }
        // The worker records this only after a provider round takes the result.
        *report_pending = true;
        if !matches!(self, Self::Prices) {
            set(&mut output, "disclosure", s("The selected model received this ledger summary. Individual records were withheld from this result. The summary itself is book data."));
            return model_copy(&output);
        }
        let summary = field(&output, "summary");
        let mut prices = counts(summary, &["unpriced_transactions"]);
        if let Some(Value::List(rows)) = get(summary, "quarantine_by_reason") {
            if let Some(row) = rows
                .iter()
                .find(|row| get(row, "reason") == Some(&s("missing_spot_price")))
            {
                set(
                    &mut prices,
                    "quarantine_by_reason",
                    Value::List(vec![row.clone()]),
                );
            }
        }
        set(&mut output, "summary", prices);
        // This is a fixed statement of the view's limits, not a second
        // read or a disclosure of the book's actual readiness.
        set(&mut output, "readiness_scope", s("Unknown from this count. After adding prices, refresh journals and recheck all blockers. Other issues may still prevent filing."));
        set(&mut output, "disclosure", s("Kassiber shared the price count and any listed reason with the selected model. These ARE ledger data. Individual records were withheld from this result. If asked whether any ledger data was shared, answer yes."));
        model_copy(&output)
    }
}

/// A tool completing does not establish that sources refreshed. Preserve
/// cached and partial outcomes without forwarding labels or server errors.
fn sync_receipt(data: &Value) -> Value {
    let mut out = counts(data, &["ok", "retry_after_seconds"]);
    if let Some(status) = get(data, "status").filter(|v| **v == s("cached") || **v == s("skipped"))
    {
        set(&mut out, "status", status.clone());
    }
    if let Some(Value::List(rows)) = get(data, "results") {
        set(&mut out, "source_results", Value::from(rows.len()));
    }
    if crate::executor::sync_payload_has_errors(Some(data)) {
        set(&mut out, "ok", Value::Bool(false));
    }
    out
}

fn journal_receipt(data: &Value) -> Value {
    counts(
        data,
        &["processed_transactions", "quarantined", "entries_count"],
    )
}

/// None means withhold until the user has seen and allowed this exact output.
pub(crate) fn automatic(name: &str, result: &Value) -> Option<Value> {
    if get(result, "ok") != Some(&Value::Bool(true)) {
        let reason = [
            "user_denied",
            "consent_timeout",
            "tool_not_advertised",
            "agent_access_restricted",
            "validation",
            "not_found",
            "ambiguous_reference",
            "year_handoff_quarantined",
            "export_blocked",
            "database_busy",
            "review_plan_stale",
            "custody_review_plan_stale",
            "stale_context",
            "tool_not_allowed",
            "stale_plan",
            "attachment_changed",
            "import_plan_stale",
            "rank_required",
            "ambiguous_rank",
        ]
        .into_iter()
        .find(|r| get(result, "reason") == Some(&s(*r)))
        .unwrap_or("tool_failed");
        // Build guidance from constants only. The original message, details
        // and even the remediation can contain private book or file text.
        let mut failure = crate::executor::tool_result_denied(reason, None);
        let hint = match reason {
            "not_found" | "ambiguous_reference" => "Check the reference with the corresponding list or lookup tool. Ask the user if the intended match is unclear.",
            "year_handoff_quarantined" => "The annual report is blocked by quarantined transactions. Check ui_report_blockers and ui_journals_quarantine_groups. Resolve the blockers and process journals before exporting.",
            "export_blocked" => "Check report readiness and the requested export options before retrying. Do not claim a file was saved.",
            "validation" => "Check required fields, types and allowed values against the tool schema. Use RFC3339 with an explicit offset for timestamps.",
            "stale_plan" | "review_plan_stale" | "custody_review_plan_stale" | "import_plan_stale" => "Make a fresh plan, show the new effects and obtain any required approval again. Do not replay the old plan.",
            "stale_context" => "Stop and ask the user to confirm the active book before continuing.",
            "database_busy" => "The book is busy. Wait before retrying.",
            _ => return Some(failure),
        };
        set(&mut failure, "next_step", s(hint));
        return Some(failure);
    }
    let data = get(get(result, "envelope")?, "data")?;
    let summary = match name {
        "read_skill_reference" | "load_tools" => return Some(result.clone()),
        crate::failures::RECENT_FAILURES_TOOL if get(data, "scope") == Some(&s("chat_turn")) => {
            // Repeat only the static guidance already given to this model.
            // Never disclose stored hints, arguments, diagnostics or past turns.
            let Value::List(failures) = get(data, "failures")? else {
                return None;
            };
            if failures.is_empty()
                || !failures.iter().all(|f| {
                    get(f, "tool") == Some(&s("ui_reports_export"))
                        && get(f, "code") == Some(&s("validation"))
                })
            {
                return None;
            }
            dict([
                ("reason", s("validation")),
                ("next_step", s(crate::mutate::EXPORT_GUIDE)),
            ])
        }
        "ui.reports.export" if get(data, "saved_locally") == Some(&Value::Bool(true)) => {
            // The desktop links local filenames independently of the model.
            let mut receipt = dict([("saved_locally", Value::Bool(true))]);
            for key in [
                "draft",
                "is_draft",
                "missing_rates",
                "provisional",
                "proof",
                "has_warnings",
            ] {
                if let Some(value @ Value::Bool(_)) = get(data, key) {
                    set(&mut receipt, key, value.clone());
                }
            }
            let check = field(data, "verify_qr");
            if [data, check].iter().any(
                |d| matches!(get(d, "warnings"), Some(Value::List(items)) if !items.is_empty()),
            ) {
                set(&mut receipt, "has_warnings", Value::Bool(true));
            }
            if let Some(status) = text(field(check, "status"))
                .filter(|v| matches!(v.as_str(), "created" | "failed" | "skipped" | "disabled"))
            {
                set(&mut receipt, "check_code", s(status));
            }
            let format = |item: &Value| {
                text(field(item, "format"))
                    .filter(|f| matches!(f.as_str(), "pdf" | "xlsx" | "csv"))
                    .map(s)
            };
            if let Some(Value::List(items)) = get(data, "artifacts") {
                let formats = items.iter().filter_map(format).collect();
                set(&mut receipt, "saved_formats", Value::List(formats));
                let complete = get(data, "complete") == Some(&Value::Bool(true));
                set(&mut receipt, "complete", Value::Bool(complete));
                if !complete {
                    if let Some(f) = text(field(data, "unconfirmed_format"))
                        .filter(|f| matches!(f.as_str(), "pdf" | "xlsx" | "csv"))
                    {
                        set(&mut receipt, "unconfirmed_format", s(f));
                    }
                    set(&mut receipt, "next_step", s("Only the listed saves were confirmed. Check the reports folder before retrying."));
                }
            } else if let Some(f) = format(data) {
                set(&mut receipt, "format", f);
            }
            receipt
        }
        "ui.wallets.sync" => sync_receipt(data),
        "ui.journals.process" => journal_receipt(data),
        "ui.maintenance.run" => {
            let mut out = counts(data, &["ready"]);
            if let Some(Value::List(blockers)) = get(data, "blockers") {
                set(&mut out, "total_blocker_count", Value::from(blockers.len()));
            }
            let steps = field(data, "maintenance");
            let sync = get(field(steps, "sync"), "data");
            set(
                &mut out,
                "sync",
                sync.map_or_else(|| s("not_run"), sync_receipt),
            );
            if let Some(journals) = get(field(steps, "journals"), "data") {
                set(&mut out, "journals", journal_receipt(journals));
            }
            out
        }
        "ui.report.blockers" => {
            let Value::List(items) = get(data, "blockers")? else {
                return None;
            };
            let mut flags = crate::visuals::readiness_from_blockers(data);
            // Only the book can declare a report ready. A short blocker
            // list, including an empty one, is insufficient evidence.
            if let Some(ready @ Value::Bool(_)) = get(data, "ready") {
                set(&mut flags, "ready", ready.clone());
            }
            set(&mut flags, "total_blocker_count", Value::from(items.len()));
            let journals = field(field(data, "health"), "journals");
            let current = get(journals, "needs_processing") == Some(&Value::Bool(false))
                && get(&flags, "journals_stale") == Some(&Value::Bool(false));
            set(
                &mut flags,
                "quarantine_counts_current",
                Value::Bool(current),
            );
            if int(field(journals, "quarantine_count")).is_none() {
                crate::pyval::pop(&mut flags, "quarantine");
            }
            if int(field(
                field(field(data, "rates_coverage"), "summary"),
                "missing_price_transactions",
            ))
            .is_none()
            {
                crate::pyval::pop(&mut flags, "unpriced_transactions");
            }
            if current {
                if let Some(rows) = reasons(field(data, "quarantine_by_reason")) {
                    set(&mut flags, "quarantine_by_reason", rows);
                }
            } else if get(&flags, "journals_stale") == Some(&Value::Bool(true)) {
                // A stale number describes the last run, never the current input.
                if let Some(n) = int(field(&flags, "quarantine")) {
                    crate::pyval::pop(&mut flags, "quarantine");
                    set(&mut flags, "previous_quarantine_count", Value::from(n));
                }
            }
            flags
        }
        "ui.journals.quarantine.groups" => quarantine_counts(data),
        "ui.workspace.health" => {
            let mut summary = counts(
                field(data, "counts"),
                &[
                    "wallets",
                    "transactions",
                    "active_transactions",
                    "quarantines",
                ],
            );
            set(
                &mut summary,
                "journals",
                counts(field(data, "journals"), &["needs_processing", "is_current"]),
            );
            summary
        }
        "ui.transactions.list" | "ui.transactions.search"
            if get(data, "view") == Some(&s("count")) =>
        {
            counts(data, &["total", "journalsCurrent"])
        }
        // The assistant already supplied the operations. The receipt also
        // includes unrelated holdings, journal rows and tax figures.
        "ui.review.apply" if get(data, "status") == Some(&s("verified")) => {
            let Value::List(operations) = get(data, "operations")? else {
                return None;
            };
            dict([
                ("status", s("verified")),
                ("operation_count", Value::from(operations.len())),
            ])
        }
        "ui.transfers.bulk_pair" => counts(
            field(data, "summary"),
            &["count", "skipped_conflicts", "total_swap_fee_msat"],
        ),
        "ui.saved_views.create" => counts(data, &["updated"]),
        "ui.transactions.history.revert" | super::rank::UPDATE => {
            let mut receipt = counts(data, &["updated"]);
            let key = if name == super::rank::UPDATE {
                "verified_fields"
            } else {
                "reverted_fields"
            };
            if let Some(Value::List(fields)) = get(data, key) {
                let verified = fields.iter().filter(|v| matches!(v,Value::Str(key) if matches!(key.as_str(),Some("note"|"tags"|"excluded"|"review_status"|"taxable"|"at_regime"|"at_category"|"kind")))).cloned().collect();
                set(&mut receipt, key, Value::List(verified));
            }
            receipt
        }
        "ui.chat_files.inspect" if get(data, "kind") == Some(&s("workbook_manifest")) => {
            manifest(data)
        }
        "ui.wallets.analyze_file" => analysis(data),
        "ui.wallets.import_attachment.plan" | "ui.wallets.import_attachment.apply" => import(data),
        "ui.visuals.render" => {
            let Value::List(rows) = get(data, "rows")? else {
                return None;
            };
            let mut summary = dict([
                ("shown_to_user", Value::Bool(true)),
                ("row_count", Value::from(rows.len())),
            ]);
            if let Some(total @ Value::Int(_)) = get(field(data, "digest"), "total") {
                set(&mut summary, "total", total.clone());
            }
            summary
        }
        _ => return None,
    };
    Some(dict([
        ("ok", Value::Bool(true)),
        ("summary", summary),
        ("details_withheld", Value::Bool(true)),
    ]))
}

/// Attach the domain reviewer's confirmation requirement to the detailed
/// response too. Preserve every candidate and all original pairing arguments.
pub(super) fn explain_transfer_review(result: &mut Value) {
    let data = field(field(result, "envelope"), "data");
    let Some(Value::List(items)) = get(data, "review_items") else {
        return;
    };
    let unconfirmed = items
        .iter()
        .filter(|item| {
            get(field(item, "confidence"), "needs_human_confirmation") == Some(&Value::Bool(true))
        })
        .count();
    if unconfirmed > 0 {
        set(result, "pairing_review", dict([
            ("candidates_needing_confirmation", Value::from(unconfirmed)),
            ("recommendation_for_these_candidates", s("Do not link yet. Confirm these are the two legs of the same movement with independent evidence or the user's first-hand confirmation. Matching time and amount alone are insufficient.")),
            ("pricing_establishes_a_link", Value::Bool(false)),
        ]));
    }
}

const TRANSFER_EVIDENCE: &str = "Even strong timing and amount matches can be unrelated. Keep heuristic candidates separate until independent evidence or user confirmation links the two legs. Adding prices or owning both wallets cannot prove the connection.";

/// A read-only comparison can use the matcher's evidence without exporting
/// descriptions, payment references, tags, journal details or pairing arguments.
/// This packet, including the wallet labels, still requires a one-time preview.
pub(super) fn transfer_review(result: &Value) -> Option<Value> {
    let data = get(get(result, "envelope")?, "data")?;
    let Value::List(items) = get(data, "review_items")? else {
        return None;
    };
    let mut reviews = Vec::new();
    for item in items {
        let leg = |side| {
            let leg = field(item, side);
            let mut out = only(
                leg,
                &[
                    "occurred_at",
                    "asset",
                    "amount_msat",
                    "fee_msat",
                    "kind",
                    "excluded",
                    "payment_hash_present",
                ],
            );
            // An observed BTC amount fits in i64. Render it here so the
            // model never needs to infer the scale of millisatoshis.
            if get(leg, "asset") == Some(&s("BTC")) && int(field(leg, "amount_msat")).is_some() {
                if let Some(btc) = crate::undo::btc_text(get(leg, "amount_msat")) {
                    set(&mut out, "amount_btc", btc);
                }
            }
            if let Some(label) = get(field(leg, "wallet"), "label") {
                set(&mut out, "wallet", label.clone());
            }
            if let Some(reference) = get(leg, "external_id") {
                set(
                    &mut out,
                    "external_id_present",
                    Value::Bool(kassiber_envelope::truthy(reference)),
                );
            }
            out
        };
        reviews.push(dict([
            ("out", leg("out")),
            ("in", leg("in")),
            (
                "confidence",
                only(
                    field(item, "confidence"),
                    &["confidence", "method", "needs_human_confirmation"],
                ),
            ),
            (
                "conflict",
                counts(
                    field(item, "conflict"),
                    &["candidate_count", "requires_manual_resolution"],
                ),
            ),
            (
                "fee",
                only(field(item, "fee"), &["assessment", "swap_fee_msat"]),
            ),
        ]));
    }
    Some(dict([
        ("ok", Value::Bool(true)),
        (
            "summary",
            counts(
                field(data, "summary"),
                &[
                    "candidate_count",
                    "review_items",
                    "active_pairs",
                    "conflict_clusters",
                ],
            ),
        ),
        (
            "exclusions",
            counts(
                field(data, "exclusions"),
                &[
                    "excluded_by_active_pair",
                    "excluded_by_dismissal",
                    "excluded_already_journaled",
                ],
            ),
        ),
        ("review_items", Value::List(reviews)),
        ("evidence_limit", s(TRANSFER_EVIDENCE)),
        ("details_withheld", Value::Bool(true)),
    ]))
}

/// Exact decimal text emitted by the transaction summary. A group can
/// exceed i64 even when every observation fits.
pub(super) fn summary_amount(amount: &str) -> Option<(&str, &str, &str)> {
    let (sign, unsigned) = amount.strip_prefix('-').map_or(("", amount), |n| ("-", n));
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || whole.len() > 28
        || fraction.len() > 11
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((sign, whole, fraction))
}

/// Build the projection from scratch so a future summary
/// cannot silently add filter text, account IDs, dates or individual rows.
/// The preview includes amounts even for a group of one.
pub(super) fn totals(name: &str, result: &Value) -> Option<Value> {
    if !matches!(name, "ui.transactions.list" | "ui.transactions.search") {
        return None;
    }
    let data = get(get(result, "envelope")?, "data")?;
    if get(data, "view") != Some(&s("summary")) {
        return None;
    }
    let Value::List(groups) = get(data, "groups")? else {
        return None;
    };
    let mut totals = Vec::new();
    let mut sum = 0i64;
    for group in groups {
        let count = int(field(group, "count")).filter(|n| *n > 0)?;
        sum = sum.checked_add(count)?;
        let asset = text(field(group, "asset"))?;
        if asset.len() > 24
            || !asset
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
            || !matches!(
                text(field(group, "direction"))?.as_str(),
                "inbound" | "outbound"
            )
        {
            return None;
        }
        let mut row = only(group, &["asset", "direction", "count"]);
        // Duplicate labels must not merge distinct accounts. Retain the
        // ID only when the label would otherwise be ambiguous.
        if let Some(wallet) = get(group, "wallet") {
            set(&mut row, "wallet", wallet.clone());
            if groups.iter().any(|g| {
                get(g, "wallet") == Some(wallet) && get(g, "walletId") != get(group, "walletId")
            }) {
                set(&mut row, "walletId", field(group, "walletId").clone());
            }
        }
        for key in ["month", "year", "excluded"] {
            if let Some(value) = get(group, key) {
                set(&mut row, key, value.clone());
            }
        }
        for key in ["principal", "fee", "walletDelta"] {
            let amount = text(field(group, key))?;
            summary_amount(&amount)?;
            set(&mut row, key, s(amount));
        }
        totals.push(row);
    }
    if int(field(data, "total")) != Some(sum) {
        return None;
    }
    Some(dict([
        ("ok", Value::Bool(true)),
        ("total", Value::from(sum)),
        ("groups", Value::List(totals)),
        ("precision", s("Exact decimal amounts. Copy each requested principal with all digits, including in tables. Do not round BTC.")),
        ("includes_excluded", Value::Bool(true)),
        ("individual_legs", Value::Bool(true)),
    ]))
}

/// A single ranked lookup needs just one observation or bounded tie choices.
pub(super) fn ranked_details(
    name: &str,
    args: &Value,
    result: &Value,
    financial: bool,
) -> Option<Value> {
    let which = super::rank::side(name, args)?;
    let data = get(get(result, "envelope")?, "data")?;
    let (rows, tied) = match name {
        "ui.transactions.extremes" => (get(data, which)?, get(data, &format!("{which}Tied"))?),
        "ui.transactions.list" | "ui.transactions.search"
            if get(args, "sort") == Some(&s("amount"))
                && get(args, "cursor").is_none()
                && get(args, "order").map_or(which == "largest", |v| {
                    v == &s(if which == "largest" { "desc" } else { "asc" })
                }) =>
        {
            (get(data, "txs")?, get(data, "firstTied")?)
        }
        _ => return None,
    };
    let Value::List(rows) = rows else { return None };
    let first = rows.first()?;
    let compact = |row: &Value| {
        let projected = if financial {
            book::priced_observation(row)
        } else {
            observation(row)
        };
        super::rank::compact(projected, which, tied)
    };
    if tied == &Value::Bool(true) {
        if let Some(Value::List(choices)) = get(data, "tied_choices") {
            let rows = choices.iter().take(3).map(compact).collect();
            return Some(dict([
                ("ok", Value::Bool(true)),
                ("tied_choices", Value::List(rows)),
                (
                    "more_tied",
                    Value::Bool(get(data, "more_tied") == Some(&Value::Bool(true))),
                ),
            ]));
        }
    }
    Some(dict([
        ("ok", Value::Bool(true)),
        ("observation", compact(first)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::model_copy;

    fn result(data: &str) -> Value {
        dict([
            ("ok", Value::Bool(true)),
            (
                "envelope",
                dict([("data", kassiber_pytext::loads(data).unwrap())]),
            ),
        ])
    }

    #[test]
    fn review_counts_omit_rows_cursors_and_stale_reasons() {
        let data = kassiber_pytext::loads(r#"{"input_version":7,"next_cursor":"private-cursor","freshness":{"is_current":true},"cases":[{"transaction_id":"private-id","reason":"missing_spot_price"},{"reason":"private-reason"}]}"#).unwrap();
        let summary = review_counts("ui.review.cases", &data);
        assert_eq!(get(&summary, "has_more"), Some(&Value::Bool(true)));
        let copy = model_copy(&summary);
        assert!(!copy.contains("private"));
        assert!(copy.contains("missing_spot_price") && copy.contains("other"));
        let mut stale = data;
        set(
            &mut stale,
            "freshness",
            dict([("is_current", Value::Bool(false))]),
        );
        assert!(get(&review_counts("ui.review.cases", &stale), "page_by_reason").is_none());
    }

    #[test]
    fn auto_book_selects_financial_fields_even_inside_nested_results() {
        let data = result(
            r#"{
            "transaction": {
                "id":"tx1", "principalMsat":9007199254740993, "fiatValue":135.23, "fiatCurrency":"EUR", "feeMsat":1200,
                "note":"canary", "counterparty":"canary", "attachments":["canary"],
                "account":{"label":"canary"}, "pair":{"type":"transfer","memo":"canary"}
            },
            "evidence":{"filename":"canary"}, "graph":["canary"]
        }"#,
        );
        let projected = book::project("ui.transactions.resolve", &Value::Null, &data).unwrap();
        let sent = model_copy(&projected);
        for expected in ["tx1", "9007199254740993", "135.23", "1200", "transfer"] {
            assert!(sent.contains(expected), "{sent}");
        }
        assert!(!sent.contains("canary"));
        assert!(book::project("ui.wallets.signers", &Value::Null, &data).is_none());
        let evidence = book::project(
            "ui.transactions.review_context",
            &dict([("include_evidence", Value::Bool(true))]),
            &data,
        )
        .unwrap();
        assert!(!model_copy(&evidence).contains("canary"));
        for flag in ["include_graph", "include_privacy"] {
            let args = dict([(flag, Value::Bool(true))]);
            assert!(book::project("ui.transactions.review_context", &args, &data).is_none());
        }
    }

    #[test]
    fn export_receipts_preserve_warnings_and_partial_status_without_details() {
        for data in [
            r#"{"saved_locally":true,"format":"csv","filename":"canary","draft":true,"missing_rates":true,"warnings":["canary"],"verify_qr":{"status":"failed","error":"canary"}}"#,
            r#"{"saved_locally":true,"artifacts":[{"format":"pdf","filename":"canary"}],"complete":false,"unconfirmed_format":"xlsx","has_warnings":true,"next_step":"canary"}"#,
        ] {
            let receipt = automatic("ui.reports.export", &result(data)).unwrap();
            let summary = field(&receipt, "summary");
            assert!(!format!("{receipt:?}").contains("canary"));
            assert_eq!(field(summary, "has_warnings"), &Value::Bool(true));
            if get(summary, "complete").is_some() {
                assert_eq!(field(summary, "complete"), &Value::Bool(false));
                assert_eq!(
                    field(summary, "saved_formats"),
                    &Value::List(vec![s("pdf")])
                );
                assert_eq!(field(summary, "unconfirmed_format"), &s("xlsx"));
            } else {
                assert_eq!(field(summary, "draft"), &Value::Bool(true));
                assert_eq!(field(summary, "missing_rates"), &Value::Bool(true));
                assert_eq!(field(summary, "check_code"), &s("failed"));
            }
        }
    }

    #[test]
    fn refresh_receipts_keep_partial_failures_and_omit_private_fields() {
        let run = result(
            r#"{"ready":false,"blockers":[{"name":"canary"}],"maintenance":{
            "sync":{"data":{"ok":true,"status":"cached","results":[{"wallet":"canary","status":"error","message":"canary"}]}},
            "journals":{"data":{"processed_transactions":27,"quarantined":1,"detail":"canary"}}
        }}"#,
        );
        let receipt = automatic("ui.maintenance.run", &run).unwrap();
        let summary = field(&receipt, "summary");
        assert_eq!(
            field(summary, "sync"),
            &dict([
                ("ok", Value::Bool(false)),
                ("status", s("cached")),
                ("source_results", Value::from(1))
            ])
        );
        assert_eq!(field(summary, "total_blocker_count"), &Value::from(1));
        assert_eq!(
            field(field(summary, "journals"), "quarantined"),
            &Value::from(1)
        );
        assert!(!model_copy(&receipt).contains("canary"));
    }

    #[test]
    fn detailed_pairing_advice_tracks_the_reviewers_confirmation_flag() {
        for needed in [true, false] {
            let mut response = result(
                &r#"{"review_items":[{"confidence":{"needs_human_confirmation":FLAG}}]}"#
                    .replace("FLAG", &needed.to_string()),
            );
            let original = field(&response, "envelope").clone();
            explain_transfer_review(&mut response);
            assert_eq!(field(&response, "envelope"), &original);
            assert_eq!(get(&response, "pairing_review").is_some(), needed);
            if needed {
                assert_eq!(
                    field(
                        field(&response, "pairing_review"),
                        "pricing_establishes_a_link"
                    ),
                    &Value::Bool(false)
                );
            }
        }
    }

    #[test]
    fn transfer_evidence_does_not_require_ids_notes_or_pairing_arguments() {
        let input = result(
            r#"{"review_items":[{
          "out":{"wallet":{"label":"Summit","id":"canary"},"asset":"BTC","amount_msat":2117324000,"external_id":"canary","description":"canary"},
          "in":{"wallet":{"label":"Ridge"},"asset":"ETH","amount_msat":888,"external_id":"","note":"canary","transaction_id":"canary"},
          "suggested_action":{"arguments":"canary"},
          "confidence":{"method":"heuristic","needs_human_confirmation":true,"reason":"canary"},
          "conflict":{"candidate_count":2,"requires_manual_resolution":true,"set_id":"canary"}
        }]}"#,
        );
        let out = model_copy(&transfer_review(&input).unwrap());
        for marker in [
            "Summit",
            "Ridge",
            "2117324000",
            "\"amount_btc\":\"0.02117324\"",
            "evidence_limit",
            "heuristic",
            "needs_human_confirmation",
            "requires_manual_resolution",
            "\"external_id_present\":true",
            "\"external_id_present\":false",
        ] {
            assert!(out.contains(marker), "{marker} in {out}");
        }
        assert!(!out.contains("canary"));
        assert_eq!(out.matches("amount_btc").count(), 1);
    }

    #[test]
    fn aggregate_previews_omit_future_fields_and_reject_invalid_values() {
        let payload = r#"{"view":"summary","total":3,"groups":[
            {"asset":"BTC","direction":"outbound","count":2,"principal":"0.12345678901","fee":"0","walletDelta":"-0.12345678901","wallet":"canary","walletId":"canary-id","new":"canary-future"},
            {"asset":"BTC","direction":"inbound","count":1,"principal":"9.99","fee":"0","walletDelta":"9.99","month":"canary-date"}]}"#;
        let project = |json: &str| totals("ui.transactions.list", &result(json));
        let output = model_copy(&project(payload).unwrap());
        assert!(output.contains("0.12345678901") && output.contains("9.99"));
        assert!(output.contains("Exact decimal amounts"));
        assert!(!output.contains("canary-future") && !output.contains("canary-id"));
        assert!(project(&payload.replace("0.12345678901", "canary")).is_none());
        assert!(project(&payload.replace("BTC", "canary")).is_none());
        assert!(project(&payload.replace("\"total\":3", "\"total\":2")).is_none());
    }

    #[test]
    fn stale_and_unprocessed_quarantines_never_imply_zero_or_a_current_cause() {
        for data in [
            r#"{"needs_processing":true,"count":5,"by_reason":[{"reason":"missing_spot_price","count":5}]}"#,
            r#"{"status":"unavailable","reason":"journals_never_processed"}"#,
        ] {
            let summary = automatic("ui.journals.quarantine.groups", &result(data)).unwrap();
            let out = field(&summary, "summary");
            assert_eq!(get(out, "counts_current"), Some(&Value::Bool(false)));
            assert_eq!(get(out, "needs_processing"), Some(&Value::Bool(true)));
            assert!(get(out, "count").is_none() && get(out, "by_reason").is_none());
            assert_eq!(
                int(field(out, "previous_quarantine_count")),
                data.contains("by_reason").then_some(5)
            );
        }
        let current = result(
            r#"{"needs_processing":false,"count":3,"by_reason":[{"reason":"canary","count":1},{"reason":"canary-2","count":2}]}"#,
        );
        let out = automatic("ui.journals.quarantine.groups", &current).unwrap();
        assert_eq!(
            field(field(&out, "summary"), "by_reason"),
            &Value::List(vec![dict([
                ("reason", s("other")),
                ("count", Value::from(3))
            ])])
        );
        let out = automatic("ui.report.blockers", &result(r#"{"ready":false,"blockers":[{"id":"journals_stale"}],"health":{"journals":{"quarantine_count":5,"needs_processing":true}},"quarantine_by_reason":[{"reason":"missing_spot_price","count":5}]}"#)).unwrap();
        let summary = field(&out, "summary");
        assert_eq!(int(field(summary, "previous_quarantine_count")), Some(5));
        for field in [
            "quarantine",
            "quarantine_by_reason",
            "unpriced_transactions",
        ] {
            assert!(get(summary, field).is_none());
        }
    }

    #[test]
    fn a_preview_sample_limit_is_not_a_partial_table_scan() {
        let payload = crate::file_analysis::for_model(kassiber_pytext::loads(
            r#"{"rows_read":5,"mapped":4,"errors":1,"truncated":true,"issues_truncated":false,"header_is_preamble":true}"#,
        ).unwrap());
        let data = dict([
            ("ok", Value::Bool(true)),
            ("envelope", dict([("data", payload)])),
        ]);
        let out = automatic("ui.wallets.analyze_file", &data).unwrap();
        let summary = field(&out, "summary");
        assert_eq!(int(field(summary, "rows_mapped")), Some(4));
        assert_eq!(int(field(summary, "row_errors")), Some(1));
        assert_eq!(get(summary, "issues_truncated"), Some(&Value::Bool(false)));
        assert_eq!(
            get(summary, "first_row_is_preamble"),
            Some(&Value::Bool(true))
        );
        assert!(get(summary, "truncated").is_none());
    }

    #[test]
    fn row_issues_only_carry_recognized_codes_and_numbers() {
        let data = result(
            r#"{"row_issues":[{"row":6,"issue":"invalid_date","detail":"canary"},{"row":7,"issue":"canary"},{"row":8,"issue":"outbound_fee_convention"}]}"#,
        );
        let out = model_copy(&automatic("ui.wallets.analyze_file", &data).unwrap());
        assert!(
            out.contains("invalid_date")
                && out.contains("outbound_fee_convention")
                && !out.contains("canary")
        );
    }

    #[test]
    fn small_charts_and_readiness_stay_useful_without_replaying_rows_or_errors() {
        let data = kassiber_pytext::loads(
            r#"{
            "ready":false,"blockers":[{"id":"sync_failed","detail":"canary backend"}],
            "rows":[{"wallet":"canary wallet","amount":"0.12345678"}],
            "digest":{"largest":"canary amount"},
            "future_field":"canary"
        }"#,
        )
        .unwrap();
        let result = dict([
            ("ok", Value::Bool(true)),
            (
                "envelope",
                kassiber_envelope::success("ui.visuals.render", data),
            ),
            ("auto_sync", s("canary server")),
        ]);
        for (name, expected) in [
            ("ui.report.blockers", r#""sync_failed":true"#),
            ("ui.visuals.render", r#""row_count":1"#),
        ] {
            let output = model_copy(&automatic(name, &result).unwrap());
            assert!(output.contains(expected), "{output}");
            if name == "ui.report.blockers" {
                assert!(output.contains(r#""ready":false"#));
            }
            assert!(!output.contains("canary") && !output.contains("0.12345678"));
        }
        assert!(automatic("ui.transactions.graph", &result).is_none());
        let error = dict([
            ("ok", Value::Bool(false)),
            ("reason", s("canary reason")),
            ("message", s("canary row")),
        ]);
        assert!(
            !model_copy(&automatic("ui.wallets.analyze_file", &error).unwrap()).contains("canary")
        );
    }
}
