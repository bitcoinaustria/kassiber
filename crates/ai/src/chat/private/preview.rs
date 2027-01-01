//! Classify reusable disclosures at the point where their fields are selected.
//! A tool name alone cannot distinguish observations from full transaction rows.
use super::{automatic, counts, ranked_details, totals, transfer_review};
use crate::executor::{model_copy, ParsedCall};
use crate::projections::only;
use crate::pyval::{field, text};
use kassiber_envelope::{dict, get, s, set, truthy};
use kassiber_pyjson::Value;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{hash_map::RandomState, BTreeSet};
use std::hash::BuildHasher;

/// Hold exact model copies outside the request until the user decides.
/// Positions are local to the current round, never provider-generated IDs.
struct Pending {
    slot: usize,
    source: String,
    search: Option<Value>,
    output: String,
    digest: [u8; 32],
    compact: Value,
    comparison_ids: Vec<String>,
}

// A match discloses an association even when the matched text is absent.
// Only the local approval needs to repeat the model's search, never the
// matching book field. An omitted native query_field means "any".
fn search_preview(name: &str, args: &Value) -> Option<Value> {
    if name != "ui.transactions.search" {
        return None;
    }
    let query @ Value::Str(_) = get(args, "query")? else {
        return None;
    };
    Some(crate::redact::redact_tool_arguments(&dict([
        ("query", query.clone()),
        (
            "query_field",
            get(args, "query_field")
                .cloned()
                .unwrap_or_else(|| s("any")),
        ),
    ])))
}

/// Only relevant when the turn is minimized. Full access can perform
/// tools without automatically widening a caller or provider restriction.
#[derive(Default)]
enum Review {
    #[default]
    Ask,
    Summaries,
    Inspection,
}

#[derive(Default)]
pub(in crate::chat) struct Disclosures {
    auto_book: bool,
    review: Review,
    pending: Vec<Pending>,
    declined: BTreeSet<String>,
    approved: BTreeSet<[u8; 32]>,
    approved_identities: BTreeSet<[u8; 32]>,
    compared_ids: BTreeSet<String>,
    page_names: RandomState,
    reads: Vec<(String, String, String)>,
    undo: Vec<(String, Value, Value)>,
}

/// Both forms of rollback preview use the same disclosure allowlist.
pub(super) fn rollback_summary(data: &Value) -> Value {
    if get(data, "found") == Some(&Value::Bool(false)) {
        return dict([
            ("found", Value::Bool(false)),
            ("preview_only", Value::Bool(true)),
        ]);
    }
    let mut out = counts(
        data,
        &[
            "transactions_to_delete",
            "journals_invalidated",
            "custody_legs_detached",
            "checkpoint_attachments_detached",
            "reimport_ranges_cleared",
            "wasabi_coins_cleared",
            "ready",
        ],
    );
    let removed = field(data, "also_removed");
    set(
        &mut out,
        "removes_reviewed_work",
        Value::Bool(truthy(removed)),
    );
    // Database table names can be user-defined. Never forward the map.
    set(
        &mut out,
        "also_removed",
        counts(
            removed,
            &[
                "journal_quarantines",
                "transaction_tags",
                "transaction_edit_events",
                "attachments",
            ],
        ),
    );
    set(&mut out, "preview_only", Value::Bool(true));
    out
}

// Derive the parameter from a fresh schema check, never from a backend
// error path. Only literal top-level catalog keys may be returned.
fn invalid_parameter(name: &str, args: &Value) -> Option<Value> {
    let entry = crate::catalog::get_tool(name)?;
    let crate::ToolError::App(error) = crate::validate::validate_arguments(entry, args).err()?
    else {
        return None;
    };
    let path = text(field(error.details.as_ref()?, "path"))?;
    let key = path.strip_prefix(&entry.name)?.strip_prefix('.')?;
    get(field(&entry.parameters, "properties"), key).map(|_| s(key))
}

fn withheld(reason: &str) -> String {
    model_copy(&dict([
        ("ok", Value::Bool(true)),
        (reason, Value::Bool(true)),
        ("details_withheld", Value::Bool(true)),
    ]))
}

// A transaction can appear outside the transaction tools, including in
// missing-price lists, reviewed pairs and the individual rows of a report.
fn transaction_details(name: &str) -> bool {
    name.starts_with("ui.transactions.")
        || name.starts_with("ui.transfers.")
        || name.starts_with("ui.journals.")
        || name.starts_with("ui.custody.")
        || name.starts_with("ui.review.")
        || name.starts_with("ui.source_funds.")
        || name.starts_with("ui.btcpay.")
        || matches!(
            name,
            "ui.rates.coverage"
                | "ui.reports.summary"
                | "ui.reports.capital_gains"
                | "ui.report.blockers"
                | "ui.attachments.list"
                | "ui.audit.evidence.summary"
                | "ui.activity.history"
                | "ui.activity.stale"
                | "ui.documents.list"
                | "ui.wallets.groups.activity"
                | "ui.wallets.balance_trace"
                | "ui.wallets.utxos"
                | "ui.loans.list"
        )
}

/// An unrecognized layout can be mapped without exposing any data rows.
/// A file's first row may itself be data. Apply the restricted provider's
/// whole-row filter even for a full-access provider, before offering it.
pub(super) fn columns(data: &Value) -> Option<&Value> {
    let action = text(field(field(data, "next_step"), "action"))?;
    if !matches!(
        action.as_str(),
        "supply_column_map" | "map_row_kinds" | "map_asset_column"
    ) && get(data, "fee_column_unmapped") != Some(&Value::Bool(true))
    {
        return None;
    }
    let labels @ Value::List(items) = get(data, "columns")? else {
        return None;
    };
    if get(data, "first_row_is_preamble") != Some(&Value::Bool(false))
        || !(2..=120).contains(&items.len())
        || !items.iter().all(|v| {
            matches!(v, Value::Str(label)
            if crate::file_analysis::header_is_safe_to_disclose(label)
                && label.as_str().is_some_and(|t|
                    !t.trim().is_empty()
                    && !t.chars().any(char::is_control)
                    && !t.contains("<redacted")
                    && t != crate::file_analysis::WITHHELD_HEADER))
        })
    {
        return None;
    }
    Some(labels)
}

impl Disclosures {
    pub(in crate::chat) fn transactions_declined(&self) -> bool {
        self.declined.contains("transactions")
    }

    // A provider can request a whole batch in either order. If a sensitive
    // read is declined, scrub any unsent rows from this same batch too.
    pub(in crate::chat) fn contains_rows(name: &str, data: &Value) -> bool {
        transaction_details(name) && get(data, "view") != Some(&s("count"))
    }

    pub(in crate::chat) fn declined_output() -> String {
        withheld("sharing_declined")
    }

    pub(in crate::chat) fn new(args: &crate::chat::args::Validated, full_provider: bool) -> Self {
        let review = if args.permission_mode != "full_access" {
            Review::Ask
        } else if args.private_requested || !full_provider {
            Review::Summaries
        } else if args.file_check() {
            Review::Inspection
        } else {
            Review::Summaries
        };
        Self {
            auto_book: args.auto_book(full_provider),
            review,
            ..Self::default()
        }
    }

    // An inverse may contain an event or view ID the model has never seen.
    // Replace IDs only in the provider copy and bind the entire inverse,
    // including the target transaction, before preview and consent.
    fn remember_undo(&mut self, name: &str, result: &Value, summary: &mut Value) {
        let (inverse, key) = match name {
            "ui.transactions.metadata.update" => ("ui.transactions.history.revert", "event"),
            "ui.saved_views.create" => ("ui.saved_views.delete", "view_id"),
            _ => return,
        };
        let hint = field(field(field(result, "envelope"), "data"), "undo");
        let original = field(hint, "arguments");
        if text(field(original, key)).is_none() {
            return;
        }
        let token = format!(
            "undo-{:016x}-{}",
            self.page_names.hash_one(inverse),
            self.undo.len() + 1
        );
        let mut args = if key == "event" {
            dict([("transaction", s(token.as_str()))])
        } else {
            Value::Dict(Vec::new())
        };
        set(&mut args, key, s(token));
        self.undo
            .push((inverse.into(), args.clone(), original.clone()));
        set(
            summary,
            "undo",
            dict([("tool", s(inverse.replace('.', "_"))), ("arguments", args)]),
        );
    }

    pub(in crate::chat) fn resolve_undo(
        &mut self,
        name: &str,
        args: &mut Value,
    ) -> Result<(), kassiber_envelope::AppError> {
        let key = match name {
            "ui.transactions.history.revert" => "event",
            "ui.saved_views.delete" => "view_id",
            _ => return Ok(()),
        };
        if !text(field(args, key)).is_some_and(|id| id.starts_with("undo-")) {
            return Ok(());
        }
        let Some((_, _, original)) = self.undo.iter_mut().find(|(kind, visible, _)| {
            kind == name && crate::planner::model_json(visible) == crate::planner::model_json(args)
        }) else {
            return Err(kassiber_envelope::AppError::new(
                "validation",
                "Use the exact unused undo arguments from this answer.",
            ));
        };
        if *original == Value::Null {
            return Err(kassiber_envelope::AppError::new(
                "validation",
                "This undo was already requested.",
            ));
        }
        *args = std::mem::replace(original, Value::Null);
        Ok(())
    }

    // Only the same read tool in this answer may expand an opaque argument.
    // The provider, the consent preview and the transcript keep the reference.
    fn reference(&mut self, tool: &str, raw: String) -> String {
        let tag = self.page_names.hash_one(tool);
        let index = self.reads.len() + 1;
        let id = if tool == "ui.imports.rollback.plan" {
            // A repeated batch ID would link wallet-filtered and book-wide lookups.
            format!("preview-{tag:016x}-{index}")
        } else {
            if let Some((_, id, _)) = self
                .reads
                .iter()
                .find(|(t, _, value)| t == tool && *value == raw)
            {
                return id.clone();
            }
            format!("page-{:08x}-{index}", tag as u32)
        };
        self.reads.push((tool.into(), id.clone(), raw));
        id
    }

    fn lookup(&self, tool: &str, reference: &Value) -> Option<&str> {
        let Value::Str(id) = reference else {
            return None;
        };
        self.reads
            .iter()
            .find(|(t, key, _)| t == tool && id.is(key.as_str()))
            .map(|(_, _, raw)| raw.as_str())
    }

    pub(in crate::chat) fn local_read<'a>(
        &self,
        name: &str,
        call: &'a ParsedCall,
    ) -> Option<Cow<'a, ParsedCall>> {
        let key = match name {
            "ui.transactions.list" | "ui.transactions.search"
                if get(&call.arguments, "cursor").is_some() =>
            {
                "cursor"
            }
            "ui.imports.rollback.plan"
                if text(field(&call.arguments, "batch"))
                    .is_some_and(|id| id.starts_with("preview-")) =>
            {
                "batch"
            }
            _ => return Some(Cow::Borrowed(call)),
        };
        let raw = self.lookup(name, field(&call.arguments, key))?;
        let mut local = call.clone();
        set(&mut local.arguments, key, s(raw));
        Some(Cow::Owned(local))
    }

    fn import_preview(&mut self, name: &str, args: &Value, result: &Value) -> Option<Value> {
        if get(result, "ok") != Some(&Value::Bool(true)) {
            return None;
        }
        let data = get(get(result, "envelope")?, "data")?;
        match name {
            "ui.imports.list" if get(args, "limit") == Some(&Value::from(1)) => {
                let Value::List(batches) = get(data, "batches")? else {
                    return None;
                };
                let Some(batch) = batches.first() else {
                    return Some(dict([("found", Value::Bool(false))]));
                };
                let id = text(get(batch, "id")?)?;
                let token = self.reference("ui.imports.rollback.plan", id);
                Some(dict([
                    ("found", Value::Bool(true)),
                    ("preview_with", dict([("batch", s(token))])),
                ]))
            }
            "ui.imports.rollback.plan" => {
                let id = self.lookup(name, get(args, "batch")?)?;
                if get(get(data, "batch")?, "id") != Some(&s(id)) {
                    return None;
                }
                Some(rollback_summary(data))
            }
            _ => None,
        }
    }

    /// Transaction cursors encode workspace, profile, filter and row data.
    /// Only the per-answer reference belongs in a sharing preview or model
    /// request. The transaction engine still validates the original cursor.
    pub(in crate::chat) fn hide_cursor(&mut self, name: &str, safe: &mut Value) {
        if !matches!(name, "ui.transactions.list" | "ui.transactions.search") {
            return;
        }
        let data = field(field(safe, "envelope"), "data");
        let Some(cursor) = text(field(data, "nextCursor")) else {
            return;
        };
        let reference = self.reference(name, cursor);
        let mut envelope = crate::pyval::pop(safe, "envelope");
        let mut data = crate::pyval::pop(&mut envelope, "data");
        set(&mut data, "nextCursor", s(reference));
        set(&mut envelope, "data", data);
        set(safe, "envelope", envelope);
    }

    fn accept(&mut self, compact: &Value, digest: [u8; 32]) {
        self.approved.insert(digest);
        if let Some((_, hash)) = identity(field(compact, "observation")) {
            self.approved_identities.insert(hash);
        }
        for key in ["tied_choices", "largest", "smallest", "observations"] {
            if let Some(Value::List(choices)) = get(compact, key) {
                for row in choices {
                    if let Some((_, hash)) = identity(row) {
                        self.approved_identities.insert(hash);
                    }
                }
            }
        }
    }

    pub(in crate::chat) fn finish_round<E>(
        &mut self,
        items: &mut [Value],
        ask: impl FnOnce(&str, &str, Vec<Value>) -> Result<bool, E>,
    ) -> Result<(), E> {
        let pending = std::mem::take(&mut self.pending);
        let Some(first) = pending.first() else {
            return Ok(());
        };
        let single = pending.len() == 1;
        let searches = pending
            .iter()
            .map(|p| p.search.clone().unwrap_or(Value::Null))
            .collect();
        let accepted = if self.declined.contains("transactions") {
            false
        } else if single {
            ask(&first.source, &first.output, searches)?
        } else {
            // Assemble existing JSON without parsing amounts or truncating a
            // value. Every byte of every result is visible before approval.
            let combined = format!(
                "{{\"results\":[{}]}}",
                pending
                    .iter()
                    .map(|p| p.output.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            );
            ask("ui.transactions.batch", &combined, searches)?
        };
        if !accepted {
            self.declined.insert("transactions".into());
            return Ok(());
        }
        for item in pending {
            self.accept(&item.compact, item.digest);
            self.compared_ids.extend(item.comparison_ids);
            set(&mut items[item.slot], "output", s(item.output));
        }
        Ok(())
    }

    pub(in crate::chat) fn output<E>(
        &mut self,
        name: &str,
        args: &Value,
        safe: &Value,
        group_slot: Option<usize>,
        ask: impl FnOnce(&str, Vec<Value>) -> Result<bool, E>,
    ) -> Result<String, E> {
        if !self.declined.contains(name) {
            if let Some(summary) = self.import_preview(name, args, safe) {
                return Ok(model_copy(&dict([
                    ("ok", Value::Bool(true)),
                    ("summary", summary),
                    ("details_withheld", Value::Bool(true)),
                ])));
            }
        }
        // Only a model-requested check can offer column labels. Automatic
        // reads cannot share them.
        let headings = if matches!(self.review, Review::Ask | Review::Inspection)
            && name == "ui.wallets.analyze_file"
            && get(safe, "ok") == Some(&Value::Bool(true))
        {
            columns(field(field(safe, "envelope"), "data"))
                .map(|labels| dict([("ok", Value::Bool(true)), ("columns", labels.clone())]))
        } else {
            None
        };
        // Explicit detail requests need the detailed projection, even on
        // a previously summarized read.
        let details = matches!(name, "ui.report.blockers" | "ui.journals.quarantine.groups")
            && get(safe, "ok") == Some(&Value::Bool(true));
        if headings.is_none() && !details {
            if let Some(mut summary) = automatic(name, safe) {
                if self.auto_book && name == "ui.workspace.health" {
                    let journals = field(field(field(safe, "envelope"), "data"), "journals");
                    if let Some(version @ Value::Int(_)) = get(journals, "journal_input_version") {
                        let mut data = field(&summary, "summary").clone();
                        let mut flags = field(&data, "journals").clone();
                        set(&mut flags, "journal_input_version", version.clone());
                        set(&mut data, "journals", flags);
                        set(&mut summary, "summary", data);
                    }
                }
                self.remember_undo(name, safe, &mut summary);
                if get(&summary, "reason") == Some(&s("validation")) {
                    if let Some(key) = invalid_parameter(name, args) {
                        set(&mut summary, "parameter", key);
                    }
                }
                if name == "ui.transactions.search"
                    && get(&summary, "reason") == Some(&s("validation"))
                {
                    set(&mut summary, "next_step", s(super::SEARCH_SCOPE));
                }
                if name == crate::chat::attachment::PLAN
                    && get(&summary, "reason") == Some(&s("validation"))
                    && matches!(get(args, "column_map"), Some(Value::Dict(map)) if map.is_empty())
                {
                    set(&mut summary, "next_step", s("For a recognized layout, retry without the column_map key. An empty map is invalid."));
                }
                if name == crate::chat::rank::UPDATE
                    && matches!(get(field(&summary, "summary"), "verified_fields"), Some(Value::List(fields)) if !fields.is_empty())
                {
                    set(&mut summary, "verification", s("The book verified these fields against the requested values. No further read is needed to confirm this edit."));
                }
                return Ok(model_copy(&summary));
            }
        }
        // Never feed an arbitrary result through an unattended preview.
        // These are the only additional projections the caller requested.
        match self.review {
            Review::Ask => {}
            Review::Inspection if name == "ui.wallets.read_document" => {
                let draft = field(field(safe, "envelope"), "data");
                let fields = only(
                    draft,
                    &["file", "summary", "rows", "untrusted_document_text"],
                );
                return Ok(model_copy(&dict([
                    ("ok", Value::Bool(true)),
                    ("document", fields),
                ])));
            }
            Review::Inspection | Review::Summaries => {
                return Ok(
                    headings.map_or_else(|| withheld("sharing_restricted"), |h| model_copy(&h))
                )
            }
        }
        let totals = totals(name, safe);
        // A refusal of a transaction result also covers a different tool
        // trying to retrieve that record. Counts remain available locally.
        let purpose = if transaction_details(name) {
            "transactions"
        } else if name == "ui.wallets.analyze_file" || name.starts_with("ui.chat_files.") {
            "tables"
        } else {
            name
        };
        if self.declined.contains(purpose) {
            return Ok(withheld("sharing_declined"));
        }
        if self.auto_book && get(safe, "ok") == Some(&Value::Bool(true)) {
            let data = field(field(safe, "envelope"), "data");
            match name {
                // Both the staged sheet reader and the calculation reader
                // have already filtered wallet material and credentials.
                "ui.chat_files.inspect" if matches!(get(data, "rows"), Some(Value::List(_))) => {
                    let rows = only(
                        data,
                        &[
                            "kind",
                            "file_id",
                            "sheet",
                            "rows",
                            "returned",
                            "truncated",
                            "next_start_row",
                            "reading",
                        ],
                    );
                    return Ok(model_copy(&dict([
                        ("ok", Value::Bool(true)),
                        ("envelope", dict([("data", rows)])),
                    ])));
                }
                "ui.wallets.analyze_file" => {
                    if let Some(labels) = &headings {
                        return Ok(model_copy(labels));
                    }
                }
                // These tools already return the domain's AI projections.
                // Keep the secret and location filters, and never opt in a
                // new category of tools by prefix.
                name if crate::projections::SOURCE_FUNDS_READS.contains(&name)
                    || crate::projections::COMMERCIAL_READS.contains(&name) =>
                {
                    return Ok(model_copy(&crate::projections::auto_evidence(safe)));
                }
                "ui.report.blockers"
                | "ui.journals.quarantine.groups"
                | "ui.review.worklist"
                | "ui.review.receipt"
                | "ui.review.plan"
                | "ui.journals.quarantine"
                | "ui.journals.quarantine_explain"
                | "ui.journals.events.list"
                | "ui.journals.transfers.list"
                | "ui.transfers.suggest"
                | "ui.transfers.list"
                | "ui.transfers.payouts.list"
                | "ui.transfers.review_context"
                | "ui.loans.list"
                | "ui.attachments.list"
                | "ui.audit.evidence.summary"
                | "ui.chat_files.match"
                | "ui.chat_files.artifacts"
                | "ui.wallets.read_document"
                | "ui.wallets.import_document.plan"
                | "ui.reports.wealth_preview"
                | "ui.reports.exit_tax_preview"
                | "ui.reports.lightning_profitability"
                | "ui.reports.plan_sale" => {
                    return Ok(model_copy(&crate::projections::auto_evidence(safe)));
                }
                _ => {}
            }
        }
        // In Approval mode, reuse only the identity already shared. Auto
        // must still project the signed leg and valuation below, or ask
        // for review if the request includes richer context.
        if !self.auto_book
            && name == "ui.transactions.resolve"
            && !self.approved_identities.is_empty()
        {
            let tx = field(field(field(safe, "envelope"), "data"), "transaction");
            if get(args, "query") == get(tx, "id") {
                if let Some((identity, hash)) = identity(tx) {
                    if self.approved_identities.contains(&hash) {
                        return Ok(model_copy(&dict([
                            ("ok", Value::Bool(true)),
                            ("transaction", identity),
                            ("details_withheld", Value::Bool(true)),
                        ])));
                    }
                }
            }
        }
        let comparison = name == "ui.transfers.review_context";
        let financial = totals
            // A sorted list is still a page. Keep its cursor and recorded
            // fiat values, even if the caller asked for just one row.
            .or_else(|| {
                if !self.auto_book {
                    return None;
                }
                // Share the financial matches without copying the searched text.
                if name == "ui.transactions.search" {
                    if let Some(page) = observations(name, args, safe, true) {
                        return Some(page);
                    }
                }
                super::book::project(name, args, safe)
            })
            .or_else(|| ranked_details(name, args, safe, self.auto_book))
            .or_else(|| ranking_page(name, safe, self.auto_book));
        if self.auto_book {
            if let Some(result) = financial.as_ref() {
                return Ok(model_copy(result));
            }
        }
        let compact = headings.or(financial).or_else(|| {
            if comparison {
                transfer_review(safe)
            } else if self.related_to_comparison(name, safe) {
                comparison_detail(name, safe)
            } else {
                observations(name, args, safe, false)
            }
        });
        let output = model_copy(compact.as_ref().unwrap_or(safe));
        let mut digest = Sha256::new();
        if name == "ui.transactions.search" {
            // Equal results for two private terms disclose two associations.
            digest.update(model_copy(args));
        }
        if name == "ui.wallets.analyze_file" {
            let table = only(args, &["file", "sheet", "columns_row"]);
            digest.update(model_copy(&table));
        }
        let digest: [u8; 32] = digest.chain_update(output.as_bytes()).finalize().into();
        if compact.is_some() && self.approved.contains(&digest) {
            // The column names are already in the conversation. A partial
            // mapping needs the new local diagnosis, not the same names.
            if name == "ui.wallets.analyze_file" {
                if let Some(summary) = automatic(name, safe) {
                    return Ok(model_copy(&summary));
                }
            }
            return Ok(output);
        }
        // Keep private transaction IDs out of the copy and the preview.
        // Only remember them for further minimized reads after approval.
        let mut comparison_ids = Vec::new();
        if comparison && compact.is_some() {
            if let Some(Value::List(items)) =
                get(field(field(safe, "envelope"), "data"), "review_items")
            {
                for item in items {
                    for side in ["out", "in"] {
                        if let Some(id) = text(field(field(item, side), "transaction_id")) {
                            comparison_ids.push(id);
                        }
                    }
                }
            }
        }
        // Only transaction reads can be grouped by the caller.
        let search = search_preview(name, args);
        if let (Some(slot), Some(compact)) = (group_slot, compact.as_ref()) {
            if purpose == "transactions" {
                self.pending.push(Pending {
                    slot,
                    source: name.into(),
                    search,
                    output,
                    digest,
                    compact: compact.clone(),
                    comparison_ids,
                });
                return Ok(withheld("sharing_declined"));
            }
        }
        if !ask(&output, search.into_iter().collect())? {
            self.declined.insert(purpose.to_owned());
            return Ok(withheld("sharing_declined"));
        }
        if let Some(compact) = &compact {
            self.accept(compact, digest);
            self.compared_ids.extend(comparison_ids);
        }
        Ok(output)
    }

    fn related_to_comparison(&self, name: &str, result: &Value) -> bool {
        if self.compared_ids.is_empty() {
            return false;
        }
        let data = field(field(result, "envelope"), "data");
        let compared =
            |row: &Value| text(field(row, "id")).is_some_and(|id| self.compared_ids.contains(&id));
        match name {
            "ui.transactions.resolve" | "ui.transactions.review_context" => {
                compared(field(data, "transaction"))
            }
            "ui.transactions.list" | "ui.transactions.search" => matches!(
                get(data, "txs"), Some(Value::List(rows)) if !rows.is_empty() && rows.iter().all(compared)),
            _ => false,
        }
    }
}

fn identity(row: &Value) -> Option<(Value, [u8; 32])> {
    let keys = ["id", "occurredAt", "asset", "kind"];
    if get(row, "timeUnknown") == Some(&Value::Bool(true))
        || !keys.iter().all(|key| text(field(row, key)).is_some())
    {
        return None;
    }
    let subset = dict(keys.map(|key| (key, field(row, key).clone())));
    let hash = Sha256::digest(model_copy(&subset).as_bytes()).into();
    Some((subset, hash))
}

/// An ordinal or top-N question needs the ordered page. A boundary tie
/// refers to the first result on that side, not every item in the page.
fn ranking_page(name: &str, result: &Value, financial: bool) -> Option<Value> {
    if name != "ui.transactions.extremes" {
        return None;
    }
    let data = get(get(result, "envelope")?, "data")?;
    let mut out = counts(data, &["total", "largestTied", "smallestTied"]);
    set(&mut out, "ok", Value::Bool(true));
    for side in ["largest", "smallest"] {
        if let Some(Value::List(rows)) = get(data, side) {
            let project = if financial {
                super::book::priced_observation
            } else {
                crate::chat::rank::observation
            };
            let rows = rows.iter().map(project).collect();
            set(&mut out, side, Value::List(rows));
        }
    }
    Some(out)
}

/// Selecting observed rows for a subsequent action needs identity and
/// quantities. Keep free text, history and counterparties local. Only Auto
/// includes the valuation and price provenance with a search match.
fn observations(name: &str, args: &Value, result: &Value, financial: bool) -> Option<Value> {
    if !matches!(name, "ui.transactions.list" | "ui.transactions.search") {
        return None;
    }
    let data = get(get(result, "envelope")?, "data")?;
    // Amount sorting also opts into observations at the projection layer.
    if ![args, field(data, "filters")]
        .iter()
        .any(|source| text(field(source, "view")).as_deref() == Some("observations"))
    {
        return None;
    }
    let Value::List(rows) = get(data, "txs")? else {
        return None;
    };
    let selection = rows
        .iter()
        .map(|row| {
            if financial {
                return super::book::priced_observation(row);
            }
            let mut item = crate::chat::rank::observation(row);
            if let Some(fee) = get(row, "feeMsat") {
                set(&mut item, "feeMsat", fee.clone());
            }
            if get(args, "wallet").is_none() {
                if let Some(label) = get(row, "account") {
                    set(&mut item, "account", label.clone());
                }
            }
            item
        })
        .collect();
    let mut out = only(data, &["total", "hasMore", "nextCursor", "firstTied"]);
    set(&mut out, "ok", Value::Bool(true));
    set(&mut out, "observations", Value::List(selection));
    Some(out)
}

/// When the model checks an already previewed comparison, it needs to
/// locate the legs and see what evidence exists. Leave the unrelated edit
/// history, files, raw chain references, tax records and notes on device.
fn comparison_detail(name: &str, result: &Value) -> Option<Value> {
    let data = get(get(result, "envelope")?, "data")?;
    let brief = |row: &Value| {
        let mut out = super::book::observation(row);
        if let Some(label @ Value::Str(_)) = get(row, "account") {
            set(&mut out, "account", label.clone());
        }
        if let Some(reference) = get(row, "externalId") {
            set(
                &mut out,
                "external_id_present",
                Value::Bool(truthy(reference)),
            );
        }
        out
    };
    let mut out = dict([
        ("ok", Value::Bool(true)),
        ("details_withheld", Value::Bool(true)),
    ]);
    match name {
        "ui.transactions.list" | "ui.transactions.search" => {
            let Value::List(rows) = get(data, "txs")? else {
                return None;
            };
            set(
                &mut out,
                "observations",
                Value::List(rows.iter().map(brief).collect()),
            );
            set(&mut out, "page", counts(data, &["total", "hasMore"]));
        }
        "ui.transactions.resolve" | "ui.transactions.review_context" => {
            let tx = get(data, "transaction")?;
            text(field(tx, "id"))?;
            set(&mut out, "transaction", brief(tx));
            let graph = field(data, "graph");
            if let Some(support) = get(graph, "supportLevel") {
                set(&mut out, "graph_support", support.clone());
            }
            for (section, key, label) in [
                (graph, "inputs", "known_inputs"),
                (graph, "outputs", "known_outputs"),
                (field(data, "transfers"), "pairs", "existing_pairs"),
                (
                    field(data, "attachments"),
                    "attachments",
                    "listed_attachments",
                ),
            ] {
                if let Some(Value::List(rows)) = get(section, key) {
                    set(&mut out, label, Value::from(rows.len()));
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_envelope::s;

    #[test]
    fn import_previews_do_not_link_a_wallet_to_the_latest_batch() {
        let mut d = Disclosures::default();
        let data = dict([("batches", Value::List(vec![dict([("id", s("hidden"))])]))]);
        let result = dict([
            ("ok", Value::Bool(true)),
            ("envelope", dict([("data", data)])),
        ]);
        let mut preview = |args: &Value| {
            let summary = d.import_preview("ui.imports.list", args, &result).unwrap();
            text(field(field(&summary, "preview_with"), "batch")).unwrap()
        };
        let mut args = dict([("limit", Value::from(1))]);
        let latest = preview(&args);
        set(&mut args, "wallet", s("example"));
        assert_ne!(latest, preview(&args));
    }

    #[test]
    fn private_read_references_are_local_to_their_tool_and_answer() {
        let mut d = Disclosures::default();
        let tool = "ui.imports.rollback.plan";
        let token = d.reference(tool, "secret-batch".into());
        let call = ParsedCall::new("one", tool, dict([("batch", s(token.as_str()))]));
        let local = d.local_read(tool, &call).unwrap();
        assert_eq!(field(&local.arguments, "batch"), &s("secret-batch"));
        assert_eq!(field(&call.arguments, "batch"), &s(token.as_str()));
        assert!(Disclosures::default().local_read(tool, &call).is_none());
        let list = "ui.transactions.list";
        let wrong = ParsedCall::new("two", list, dict([("cursor", s(token))]));
        assert!(d.local_read(list, &wrong).is_none());
    }

    #[test]
    fn private_failures_give_fixed_guidance_and_only_catalog_field_names() {
        let args = dict([("which", s("private-marker"))]);
        for (code, expected) in [
            ("not_found", "lookup tool"),
            ("year_handoff_quarantined", "ui_report_blockers"),
            ("stale_plan", "fresh plan"),
            ("validation", "RFC3339"),
            ("private-marker", "tool_failed"),
        ] {
            let denied = dict([
                ("ok", Value::Bool(false)),
                ("reason", s(code)),
                ("message", s("private-marker")),
                ("hint", s("private-marker")),
                ("details", dict([("path", s("private-marker"))])),
                ("remediation", dict([("message", s("private-marker"))])),
            ]);
            let output = Disclosures::default()
                .output::<()>("ui.transactions.extremes", &args, &denied, None, |_, _| {
                    panic!("unexpected approval")
                })
                .unwrap();
            assert!(output.contains(expected), "{output}");
            assert!(!output.contains("private-marker"));
            if code == "validation" {
                assert!(output.contains("which"), "{output}");
            }
        }
    }

    #[test]
    fn empty_map_validation_suggests_omitting_the_key_without_echoing_file_data() {
        let denied = crate::executor::tool_result_denied("validation", None);
        let args = dict([
            ("file", s("hidden")),
            ("column_map", Value::Dict(Vec::new())),
        ]);
        let output = Disclosures::default()
            .output::<()>(
                crate::chat::attachment::PLAN,
                &args,
                &denied,
                None,
                |_, _| panic!("unexpected approval"),
            )
            .unwrap();
        assert!(output.contains("without the column_map"));
        assert!(!output.contains("hidden"));
    }

    #[test]
    fn auto_details_reuse_redactions_and_require_book_access() {
        let data = kassiber_pytext::loads(r#"{"ok":true,"envelope":{"data":{"count":12,"note":"private-marker","nested":{"stored_relpath":"private-marker","descriptor":"private-marker","text":"xpub123456789ABCDEFGHJKLMNPQRSTUVWXYZ"}}}}"#).unwrap();
        let safe = crate::redact::redact_ai_tool_result(&data);
        for name in [
            "ui.review.worklist",
            "ui.transfers.list",
            "ui.documents.list",
            "ui.reports.wealth_preview",
            "ui.source_funds.evidence.inspect",
            "ui.source_funds.coverage",
        ] {
            for auto_book in [true, false] {
                let mut sharing = Disclosures {
                    auto_book,
                    ..Default::default()
                };
                let mut asked = false;
                let output = sharing
                    .output::<()>(name, &Value::Null, &safe, None, |_, _| {
                        asked = true;
                        Ok(false)
                    })
                    .unwrap();
                assert_eq!(asked, !auto_book, "{name}");
                assert_eq!(output.contains("count"), auto_book, "{name}: {output}");
                assert!(
                    !output.contains("private-marker") && !output.contains("xpub123"),
                    "{output}"
                );
            }
        }
    }

    #[test]
    fn only_auto_book_shares_filtered_sheet_rows_without_a_decision() {
        let result = kassiber_pytext::loads(
            r#"{"ok":true,"envelope":{"data":{"file":{"name":"private-name"},"kind":"workbook_rows","rows":[["sample-row"]]}}}"#,
        ).unwrap();
        for (mode, sharing, unrestricted, automatic) in [
            ("auto", "book", true, true),
            ("auto", "private", true, false),
            ("auto", "book", false, false),
            ("approval", "private", true, false),
        ] {
            let args = crate::chat::args::validate(&dict([
                ("model", s("m")),
                (
                    "messages",
                    Value::List(vec![dict([
                        ("role", s("user")),
                        ("content", s("Check my sheet")),
                    ])]),
                ),
                ("tools_enabled", Value::Bool(true)),
                ("permission_mode", s(mode)),
                ("sharing", s(sharing)),
            ]))
            .unwrap();
            let mut asked = false;
            let output = Disclosures::new(&args, unrestricted)
                .output::<()>(
                    "ui.chat_files.inspect",
                    &Value::Null,
                    &result,
                    None,
                    |_, _| {
                        asked = true;
                        Ok(false)
                    },
                )
                .unwrap();
            assert_eq!(asked, !automatic);
            assert_eq!(output.contains("sample-row"), automatic);
            assert!(!output.contains("private-name"));
        }
    }

    #[test]
    fn full_access_inspection_respects_the_recipient_and_omits_document_metadata() {
        let result = kassiber_pytext::loads(
            r#"{"ok":true,"envelope":{"data":{
            "file":"file-1","source":{"filename":"hidden.pdf","sha256":"hidden-hash"},
            "draft":"hidden-token","model":"hidden-reader","summary":{"ready":1},
            "rows":[{"record":{"note":"sample-row"}}],"untrusted_document_text":true
        }}}"#,
        )
        .unwrap();
        for (full_provider, private, share_rows) in [
            (true, false, true),
            (true, true, false),
            (false, false, false),
        ] {
            let args = crate::chat::args::validate(&dict([
                ("model", s("m")),
                (
                    "messages",
                    Value::List(vec![dict([
                        ("role", s("user")),
                        ("content", s("Inspect the attachment")),
                    ])]),
                ),
                ("tools_enabled", Value::Bool(true)),
                ("inspect_files", Value::Bool(true)),
                ("permission_mode", s("full_access")),
                ("sharing", s(if private { "private" } else { "full" })),
            ]))
            .unwrap();
            let output = Disclosures::new(&args, full_provider)
                .output::<()>(
                    "ui.wallets.read_document",
                    &Value::Null,
                    &result,
                    None,
                    |_, _| panic!("unexpected approval"),
                )
                .unwrap();
            assert!(!output.contains("hidden"));
            assert_eq!(output.contains("sample-row"), share_rows);
            assert_eq!(output.contains("untrusted_document_text"), share_rows);
            assert_eq!(output.contains("details_withheld"), !share_rows);
        }
    }

    #[test]
    fn comparison_ids_stay_local_until_the_whole_group_is_approved() {
        let result = kassiber_pytext::loads(r#"{"ok":true,"envelope":{"data":{"review_items":[{"out":{"transaction_id":"hidden-a","asset":"BTC"},"in":{"transaction_id":"hidden-b","asset":"BTC"}}]}}}"#).unwrap();
        for approved in [true, false] {
            let mut d = Disclosures::default();
            let mut items = Vec::new();
            for slot in 0..2 {
                let withheld = d
                    .output::<()>(
                        "ui.transfers.review_context",
                        &Value::Null,
                        &result,
                        Some(slot),
                        |_, _| panic!("asked early"),
                    )
                    .unwrap();
                items.push(dict([("output", s(withheld))]));
            }
            assert!(d.compared_ids.is_empty());
            d.finish_round::<()>(&mut items, |name, packet, _| {
                assert_eq!(name, "ui.transactions.batch");
                assert!(packet.contains("BTC"));
                assert!(!packet.contains("hidden-"));
                Ok(approved)
            })
            .unwrap();
            assert_eq!(d.compared_ids.contains("hidden-a"), approved);
            assert_eq!(d.compared_ids.contains("hidden-b"), approved);
            assert_eq!(model_copy(&Value::List(items)).contains("BTC"), approved);
        }
    }

    #[test]
    fn undo_binds_the_original_action_without_sharing_local_ids() {
        let mut d = Disclosures::default();
        let data=kassiber_pytext::loads(r#"{"envelope":{"data":{"undo":{"arguments":{"transaction":"hidden-tx","event":"hidden-event"}}}}}"#).unwrap();
        let mut receipt = Value::Dict(Vec::new());
        d.remember_undo("ui.transactions.metadata.update", &data, &mut receipt);
        assert!(!model_copy(&receipt).contains("hidden-"));
        let args = field(field(&receipt, "undo"), "arguments");
        let mut changed = args.clone();
        set(&mut changed, "transaction", s("other"));
        let undo = "ui.transactions.history.revert";
        assert!(d.resolve_undo(undo, &mut changed).is_err());
        assert!(Disclosures::default()
            .resolve_undo(undo, &mut args.clone())
            .is_err());
        let mut actual = dict([
            ("event", field(args, "event").clone()),
            ("transaction", field(args, "transaction").clone()),
        ]);
        d.resolve_undo(undo, &mut actual).unwrap();
        assert_eq!(field(&actual, "transaction"), &s("hidden-tx"));
        assert_eq!(field(&actual, "event"), &s("hidden-event"));
        assert!(d.resolve_undo(undo, &mut args.clone()).is_err());
    }

    #[test]
    fn no_column_preview_for_data_shaped_headers_titles_or_recognized_tables() {
        let mut table = kassiber_pytext::loads(
            r#"{
            "first_row_is_preamble":false,
            "columns":["MovementUTC","CoinQuantity"],
            "next_step":{"action":"supply_column_map"}
        }"#,
        )
        .unwrap();
        assert!(columns(&table).is_some());
        set(&mut table, "first_row_is_preamble", Value::Bool(true));
        assert!(columns(&table).is_none());
        set(&mut table, "first_row_is_preamble", Value::Bool(false));
        for unsafe_value in [
            "2025-01-03",
            "0.001",
            "<redacted>",
            "[withheld]",
            "abc@example.org",
            "Heading\nData",
            "AT611904300234573201",
            "",
        ] {
            set(
                &mut table,
                "columns",
                Value::List(vec![s("Amount"), s(unsafe_value)]),
            );
            assert!(columns(&table).is_none(), "{unsafe_value}");
        }
        set(
            &mut table,
            "columns",
            Value::List(vec![s("Amount"), s("Date")]),
        );
        for step in [
            "import",
            "select_table",
            "state_fee_convention",
            "review_problems",
        ] {
            set(&mut table, "next_step", dict([("action", s(step))]));
            assert!(columns(&table).is_none());
        }
    }

    #[test]
    fn ordinal_results_show_only_ordered_amounts_and_identities() {
        let result = kassiber_pytext::loads(r#"{"ok":true,"envelope":{"data":{
            "largest":[
                {"id":"a","principal":"3","asset":"BTC","direction":"outbound","occurredAt":"2025-03-01","kind":"withdrawal","note":"canary"},
                {"id":"b","principal":"2","asset":"BTC","direction":"outbound","occurredAt":"2025-02-01","kind":"withdrawal","account":"canary"}
            ],
            "largestTied":false,"smallestTied":true,"smallest":[{"id":"c","principal":"1","description":"canary"}],
            "total":4,"inputVersion":9999,"filters":{"wallet":"canary"}
        }}}"#).unwrap();
        let mut sharing = Disclosures::default();
        let out = sharing
            .output(
                "ui.transactions.extremes",
                &Value::Null,
                &result,
                None,
                |preview, _| {
                    assert!(!preview.contains("canary") && !preview.contains("9999"));
                    Ok::<_, ()>(true)
                },
            )
            .unwrap();
        let page = kassiber_pytext::loads(&out).unwrap();
        assert_eq!(get(&page, "largestTied"), Some(&Value::Bool(false)));
        assert_eq!(get(&page, "smallestTied"), Some(&Value::Bool(true)));
        assert_eq!(get(&page, "total"), Some(&Value::from(4)));
        let Some(Value::List(rows)) = get(&page, "largest") else {
            panic!("missing rows")
        };
        assert_eq!(get(&rows[0], "principal"), Some(&s("3")));
        assert_eq!(get(&rows[1], "id"), Some(&s("b")));
        let lookup = kassiber_pytext::loads(
            r#"{"ok":true,"envelope":{"data":{"transaction":{
            "id":"b","asset":"BTC","occurredAt":"2025-02-01","kind":"withdrawal","note":"canary"
        }}}}"#,
        )
        .unwrap();
        let out = sharing
            .output(
                "ui.transactions.resolve",
                &dict([("query", s("b"))]),
                &lookup,
                None,
                |_, _| -> Result<bool, ()> { panic!("already approved") },
            )
            .unwrap();
        assert!(out.contains("details_withheld") && !out.contains("canary"));
    }

    #[test]
    fn auto_search_keeps_financial_fields_on_exact_pair_lookup() {
        let mut sharing = Disclosures {
            auto_book: true,
            ..Default::default()
        };
        let page = kassiber_pytext::loads(
            r#"{"ok":true,"envelope":{"data":{"txs":[{
            "id":"leg-a","asset":"BTC","kind":"withdrawal","occurredAt":"2025-02-01"
        }]}}}"#,
        )
        .unwrap();
        sharing
            .output(
                "ui.transactions.search",
                &dict([("view", s("observations")), ("query", s("transfer"))]),
                &page,
                None,
                |_, _| Ok::<_, ()>(true),
            )
            .unwrap();
        assert!(sharing.approved_identities.is_empty());
        let lookup = kassiber_pytext::loads(
            r#"{"ok":true,"envelope":{"data":{"transaction":{
            "id":"leg-a","asset":"BTC","kind":"withdrawal","occurredAt":"2025-02-01",
            "amountRole":"principal","amountSat":-12000,"feeSat":45,"fiatValue":-12,
            "fiatCurrency":"EUR","pair":{"type":"transfer"},"note":"canary"
        }}}}"#,
        )
        .unwrap();
        let name = "ui.transactions.resolve";
        let mut args = dict([("query", s("leg-a"))]);
        let out = sharing
            .output(name, &args, &lookup, None, |_, _| -> Result<bool, ()> {
                panic!("ordinary Auto lookup")
            })
            .unwrap();
        assert!(!out.contains("canary"));
        let payload = kassiber_pytext::loads(&out).unwrap();
        let tx = field(field(field(&payload, "envelope"), "data"), "transaction");
        assert_eq!(field(tx, "amountRole"), &s("principal"));
        assert_eq!(field(tx, "amountSat"), &Value::from(-12000));
        assert_eq!(field(tx, "fiatValue"), &Value::from(-12));
        let ordinary = args.clone();
        set(&mut args, "include_evidence", Value::Bool(true));
        let declined = sharing
            .output(name, &args, &lookup, None, |_, _| Ok::<_, ()>(false))
            .unwrap();
        assert!(declined.contains("sharing_declined"));
        let later = sharing
            .output(name, &ordinary, &lookup, None, |_, _| -> Result<bool, ()> {
                panic!("previously declined")
            })
            .unwrap();
        assert!(later.contains("sharing_declined"));
    }

    #[test]
    fn observation_selection_omits_notes_and_does_not_repeat_a_named_wallet() {
        let result = kassiber_pytext::loads(r#"{"ok":true,"envelope":{"data":{
            "txs":[{"id":"a","account":"canary-wallet","note":"canary","description":"canary","asset":"BTC","principal":"0.02","direction":"outbound","occurredAt":"2025-01-04"}],
            "total":1,"hasMore":false,"filters":{"wallet":"canary-wallet"}
        }}}"#).unwrap();
        let args =
            kassiber_pytext::loads(r#"{"view":"observations","wallet":"canary-wallet"}"#).unwrap();
        let out = model_copy(&observations("ui.transactions.list", &args, &result, false).unwrap());
        assert!(out.contains("2025-01-04") && out.contains("0.02") && !out.contains("canary"));
        assert!(observations("ui.transactions.list", &Value::Null, &result, false).is_none());
    }

    #[test]
    fn a_declined_ranking_cannot_prompt_again_through_a_different_read() {
        let mut sharing = Disclosures::default();
        let safe = dict([("ok", Value::Bool(true))]);
        let mut prompts = 0;
        for name in [
            "ui.transactions.extremes",
            "ui.transactions.list",
            "ui.transactions.review_context",
            "ui.transfers.suggest",
        ] {
            let out = sharing
                .output(name, &Value::Null, &safe, None, |_, _| {
                    prompts += 1;
                    Ok::<_, ()>(false)
                })
                .unwrap();
            assert!(out.contains("sharing_declined"));
        }
        assert_eq!(prompts, 1);
    }

    #[test]
    fn a_follow_up_evidence_check_omits_raw_references_and_history() {
        let result = kassiber_pytext::loads(
            r#"{"ok":true,"envelope":{"data":{
            "transaction":{"id":"a","externalId":"canary","note":"canary"},
            "history":{"messages":"canary"},
            "graph":{"inputs":[{"address":"canary"}],"outputs":[]},
            "attachments":{"attachments":[{"filename":"canary"}]}
        }}}"#,
        )
        .unwrap();
        let out = comparison_detail("ui.transactions.review_context", &result).unwrap();
        assert_eq!(get(&out, "known_inputs"), Some(&Value::from(1)));
        assert_eq!(get(&out, "known_outputs"), Some(&Value::from(0)));
        assert_eq!(get(&out, "listed_attachments"), Some(&Value::from(1)));
        assert!(get(&out, "existing_pairs").is_none());
        assert!(!model_copy(&out).contains("canary"));
    }
}
