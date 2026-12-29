//! A private answer can reuse the same small, already shared result. It
//! cannot transfer consent to a different result, purpose, book or answer.
use super::{automatic, counts, ranked_details, totals, transfer_review};
use crate::executor::model_copy;
use crate::projections::only;
use crate::pyval::{field, text};
use kassiber_envelope::{dict, get, s, set, truthy};
use kassiber_pyjson::Value;
use sha2::{Digest, Sha256};
use std::collections::{hash_map::RandomState, BTreeSet};
use std::hash::BuildHasher;

/// Hold exact model copies outside the request until the user decides.
/// Positions are local to the current round, never provider-generated IDs.
struct Pending {
    slot: usize,
    source: String,
    output: String,
    digest: [u8; 32],
    compact: Value,
    comparison_ids: Vec<String>,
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
    review: Review,
    defer_slot: Option<usize>,
    pending: Vec<Pending>,
    declined: BTreeSet<String>,
    approved: BTreeSet<[u8; 32]>,
    approved_identities: BTreeSet<[u8; 32]>,
    compared_ids: BTreeSet<String>,
    page_names: RandomState,
    pages: Vec<(String, String, String)>,
    batches: Vec<(String, String)>,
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

fn withheld(reason: &str) -> String {
    model_copy(&dict([
        ("ok", Value::Bool(true)),
        (reason, Value::Bool(true)),
        ("details_withheld", Value::Bool(true)),
    ]))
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

    /// One answer's read-only reference. Never substitute it in rollback
    /// itself, which requires a separate complete plan and authorization.
    pub(in crate::chat) fn batch(&self, reference: &Value) -> Option<&str> {
        self.batches
            .iter()
            .find(|(token, _)| reference == &s(token.as_str()))
            .map(|(_, id)| id.as_str())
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
                let token = format!(
                    "preview-{:016x}-{}",
                    self.page_names.hash_one("import"),
                    self.batches.len() + 1
                );
                self.batches.push((token.clone(), id));
                Some(dict([
                    ("found", Value::Bool(true)),
                    ("preview_with", dict([("batch", s(token))])),
                ]))
            }
            "ui.imports.rollback.plan" => {
                let id = self.batch(get(args, "batch")?)?;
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
        let reference = match self
            .pages
            .iter()
            .find(|(tool, _, raw)| tool == name && *raw == cursor)
        {
            Some((_, reference, _)) => reference.clone(),
            None => {
                let reference = format!(
                    "page-{:08x}-{}",
                    self.page_names.hash_one(name) as u32,
                    self.pages.len() + 1
                );
                self.pages
                    .push((name.to_owned(), reference.clone(), cursor));
                reference
            }
        };
        let mut envelope = crate::pyval::pop(safe, "envelope");
        let mut data = crate::pyval::pop(&mut envelope, "data");
        set(&mut data, "nextCursor", s(reference));
        set(&mut envelope, "data", data);
        set(safe, "envelope", envelope);
    }

    pub(in crate::chat) fn cursor(&self, name: &str, reference: &Value) -> Option<&str> {
        let Value::Str(key) = reference else {
            return None;
        };
        self.pages
            .iter()
            .find(|(tool, id, _)| tool == name && key.is(id.as_str()))
            .map(|(_, _, raw)| raw.as_str())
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

    pub(in crate::chat) fn defer(&mut self, slot: usize) {
        self.defer_slot = Some(slot);
    }

    pub(in crate::chat) fn finish_round<E>(
        &mut self,
        items: &mut [Value],
        ask: impl FnOnce(&str, &str) -> Result<bool, E>,
    ) -> Result<(), E> {
        self.defer_slot = None;
        let pending = std::mem::take(&mut self.pending);
        let Some(first) = pending.first() else {
            return Ok(());
        };
        let single = pending.len() == 1;
        let accepted = if self.declined.contains("transactions") {
            false
        } else if single {
            ask(&first.source, &first.output)?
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
            ask("ui.transactions.batch", &combined)?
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
        ask: impl FnOnce(&str) -> Result<bool, E>,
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
        // Summary views are handled before this point. A detailed view
        // still needs disclosure review, even on a previously summarized read.
        let details = matches!(name, "ui.report.blockers" | "ui.journals.quarantine.groups")
            && get(safe, "ok") == Some(&Value::Bool(true));
        if headings.is_none() && !details {
            if let Some(mut summary) = automatic(name, safe) {
                self.remember_undo(name, safe, &mut summary);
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
                if matches!(name, "ui.transactions.list" | "ui.transactions.search")
                    && !self.declined.contains("transactions")
                    && text(field(field(field(safe, "envelope"), "data"), "view")).as_deref()
                        == Some("count")
                {
                    set(
                        &mut summary,
                        "next_step",
                        kassiber_envelope::s("This was a count. For IDs before an edit, request view=observations with the same filters. Kassiber handles sharing approval."),
                    );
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
        let purpose = if name.starts_with("ui.transactions.") || name.starts_with("ui.transfers.") {
            "transactions"
        } else if name == "ui.wallets.analyze_file" || name.starts_with("ui.chat_files.") {
            "tables"
        } else {
            name
        };
        if self.declined.contains(purpose) {
            return Ok(withheld("sharing_declined"));
        }
        // A model sometimes resolves the exact ID just shared to confirm
        // the date. Reply with the already shared identity fields only.
        // A different row, changed values or a request for richer context
        // still needs its own decision.
        if name == "ui.transactions.resolve" && !self.approved_identities.is_empty() {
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
        let compact = headings
            .or(totals)
            .or_else(|| ranked_details(name, args, safe))
            .or_else(|| ranking_page(name, safe))
            .or_else(|| {
                if comparison {
                    transfer_review(safe)
                } else if self.related_to_comparison(name, safe) {
                    comparison_detail(name, safe)
                } else {
                    observations(name, args, safe)
                }
            });
        let output = model_copy(compact.as_ref().unwrap_or(safe));
        let mut digest = Sha256::new();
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
        if let (Some(slot), Some(compact)) = (self.defer_slot, compact.as_ref()) {
            if matches!(
                name,
                "ui.transactions.list"
                    | "ui.transactions.search"
                    | "ui.transactions.extremes"
                    | "ui.transfers.review_context"
            ) {
                self.pending.push(Pending {
                    slot,
                    source: name.into(),
                    output,
                    digest,
                    compact: compact.clone(),
                    comparison_ids,
                });
                return Ok(withheld("sharing_declined"));
            }
        }
        if !ask(&output)? {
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
fn ranking_page(name: &str, result: &Value) -> Option<Value> {
    if name != "ui.transactions.extremes" {
        return None;
    }
    let data = get(get(result, "envelope")?, "data")?;
    let mut out = counts(data, &["total", "largestTied", "smallestTied"]);
    set(&mut out, "ok", Value::Bool(true));
    for side in ["largest", "smallest"] {
        if let Some(Value::List(rows)) = get(data, side) {
            let rows = rows.iter().map(crate::chat::rank::observation).collect();
            set(&mut out, side, Value::List(rows));
        }
    }
    Some(out)
}

/// Selecting observed rows for a subsequent action needs identity and
/// quantities. Keep free text, history, pricing and counterparties local.
/// Ordinary pages and targeted review reads can still request those fields.
fn observations(name: &str, args: &Value, result: &Value) -> Option<Value> {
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
        let mut out = only(
            row,
            &[
                "id",
                "account",
                "occurredAt",
                "direction",
                "asset",
                "principal",
                "kind",
            ],
        );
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
    fn empty_map_validation_suggests_omitting_the_key_without_echoing_file_data() {
        let denied = crate::executor::tool_result_denied("validation", None);
        let args = dict([
            ("file", s("hidden")),
            ("column_map", Value::Dict(Vec::new())),
        ]);
        let output = Disclosures::default()
            .output::<()>(crate::chat::attachment::PLAN, &args, &denied, |_| {
                panic!("unexpected approval")
            })
            .unwrap();
        assert!(output.contains("without the column_map"));
        assert!(!output.contains("hidden"));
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
                .output::<()>("ui.wallets.read_document", &Value::Null, &result, |_| {
                    panic!("unexpected approval")
                })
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
                d.defer(slot);
                let withheld = d
                    .output::<()>("ui.transfers.review_context", &Value::Null, &result, |_| {
                        panic!("asked early")
                    })
                    .unwrap();
                items.push(dict([("output", s(withheld))]));
            }
            assert!(d.compared_ids.is_empty());
            d.finish_round::<()>(&mut items, |name, packet| {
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
                |preview| {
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
                |_| -> Result<bool, ()> { panic!("already approved") },
            )
            .unwrap();
        assert!(out.contains("details_withheld") && !out.contains("canary"));
    }

    #[test]
    fn observation_selection_omits_notes_and_does_not_repeat_a_named_wallet() {
        let result = kassiber_pytext::loads(r#"{"ok":true,"envelope":{"data":{
            "txs":[{"id":"a","account":"canary-wallet","note":"canary","description":"canary","asset":"BTC","principal":"0.02","direction":"outbound","occurredAt":"2025-01-04"}],
            "total":1,"hasMore":false,"filters":{"wallet":"canary-wallet"}
        }}}"#).unwrap();
        let args =
            kassiber_pytext::loads(r#"{"view":"observations","wallet":"canary-wallet"}"#).unwrap();
        let out = model_copy(&observations("ui.transactions.list", &args, &result).unwrap());
        assert!(out.contains("2025-01-04") && out.contains("0.02") && !out.contains("canary"));
        assert!(observations("ui.transactions.list", &Value::Null, &result).is_none());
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
                .output(name, &Value::Null, &safe, |_| {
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
