//! `summarize_tool_call(tool, arguments)` (`kassiber/ai/tools.py:3731`): the
//! short consent text. Model-supplied strings are shown unredacted, as in
//! Python; this is local display only (design doc §7 item 12).

use kassiber_envelope::{get, py_str, truthy, AppError};
use kassiber_pyjson::{Key, PyStr, Value};

use crate::catalog::ToolEntry;
use crate::pyre;

/// Code points being assembled into a Python string.
#[derive(Default)]
struct Text(Vec<u32>);

impl Text {
    fn push(mut self, part: &str) -> Self {
        self.0.extend(part.chars().map(u32::from));
        self
    }

    fn py(mut self, part: &PyStr) -> Self {
        self.0.extend(part.code_points());
        self
    }

    fn done(self) -> PyStr {
        PyStr::from_code_points(self.0).expect("code points of strings")
    }
}

fn text(parts: &str) -> PyStr {
    PyStr::from(parts)
}

/// `value if isinstance(value, str) else None`.
fn string<'a>(arguments: &'a Value, key: &str) -> Option<&'a PyStr> {
    match get(arguments, key) {
        Some(Value::Str(value)) => Some(value),
        _ => None,
    }
}

/// `value.strip()` when `isinstance(value, str) and value.strip()`.
fn stripped(arguments: &Value, key: &str) -> Option<PyStr> {
    string(arguments, key)
        .map(kassiber_pytext::strip_py)
        .filter(|value| value.code_points().next().is_some())
}

fn list_len(value: Option<&Value>) -> usize {
    match value {
        Some(Value::List(items)) => items.len(),
        _ => 0,
    }
}

fn boolean(arguments: &Value, key: &str) -> Option<bool> {
    match get(arguments, key) {
        Some(Value::Bool(value)) => Some(*value),
        _ => None,
    }
}

fn toggle_verb(enabled: bool) -> &'static str {
    if enabled {
        "enable"
    } else {
        "disable"
    }
}

fn map_text(value: &PyStr, rule: impl FnOnce(&str) -> String) -> PyStr {
    pyre::with_surrogates(value, rule)
}

fn with_target(prefix: &str, target: Option<PyStr>, fallback: &str) -> PyStr {
    match target {
        Some(target) => Text::default().push(prefix).py(&target).done(),
        None => text(fallback),
    }
}

/// The `label` of a `new_wallet` object, else the `wallet` argument.
fn import_target(arguments: &Value) -> Option<PyStr> {
    let label = match get(arguments, "new_wallet") {
        Some(new_wallet @ Value::Dict(_)) => get(new_wallet, "label"),
        _ => get(arguments, "wallet"),
    };
    match label {
        Some(Value::Str(label)) => Some(kassiber_pytext::strip_py(label))
            .filter(|label| label.code_points().next().is_some()),
        _ => None,
    }
}

/// A component action other than `create`: what the consent card says.
fn component_effect(name: &str, arguments: &Value, action: &PyStr) -> Result<PyStr, AppError> {
    let component = match stripped(arguments, "component_id") {
        Some(target) => Text::default()
            .push("custody component ")
            .py(&target)
            .done(),
        None => text("custody component"),
    };
    let (prefix, suffix) = match action.as_str() {
        Some("revise") if get(arguments, "activate") == Some(&Value::Bool(true)) => {
            ("Replace ", " with a new active revision")
        }
        Some("revise") => ("Save a draft revision of ", ""),
        Some("supersede") => ("Retire ", " (anchors return to raw booking)"),
        Some("undo") => ("Restore superseded ", " as a draft"),
        Some("activate") => ("Activate draft ", ""),
        _ => ("Change ", ""),
    };
    if name == "ui.transfers.components.plan" {
        let mut lowered = prefix.to_owned();
        lowered[..1].make_ascii_lowercase();
        return Ok(Text::default()
            .push("Preview: ")
            .push(&lowered)
            .py(&component)
            .push(suffix)
            .done());
    }
    Ok(Text::default()
        .push(prefix)
        .py(&component)
        .push(suffix)
        .done())
}

/// `summarize_tool_call(tool, arguments)`: a validation error for a call
/// the consent card cannot describe.
pub fn summarize_tool_call(tool: &ToolEntry, arguments: &Value) -> Result<PyStr, AppError> {
    let name = tool.name.as_str();
    Ok(match name {
        name if crate::consent::book_set_read(name) => PyStr::from("Share the book list and summaries for this workspace with the provider for this answer only?"),
        "ui.wallets.addresses" => {
            let invalid = || AppError::new("validation", "Invalid wallet address range");
            crate::validate::validate_arguments(tool, arguments).map_err(|_| invalid())?;
            let wallet = string(arguments, "wallet")
                .filter(|id| id.as_str().is_some_and(|id| !id.chars().any(char::is_control)))
                .ok_or_else(invalid)?;
            let branch = if get(arguments, "branch") == Some(&Value::from(0)) { "receive" } else { "change" };
            let (Some(Value::Int(index)), Some(Value::Int(count))) =
                (get(arguments, "index"), get(arguments, "count")) else { return Err(invalid()) };
            Text::default()
                .push(&format!("Share up to {count} {branch} addresses starting at index {index}, their activity and balances with the provider for wallet "))
                .py(wallet)
                .done()
        }
        "ui.transactions.signatures" | "ui.wallets.signers" => {
            let invalid = || AppError::new("validation", "Invalid signature request");
            crate::validate::validate_arguments(tool, arguments).map_err(|_| invalid())?;
            let (field, subject) = if name == "ui.wallets.signers" {
                ("wallet", "wallet ")
            } else {
                ("transaction", "transaction ")
            };
            let id = string(arguments, field)
                .filter(|id| id.as_str().is_some_and(|id| !id.chars().any(char::is_control)))
                .ok_or_else(invalid)?;
            Text::default()
                .push("Share signer names and key numbers, required signatures, total keys and saved checks (payment references, who signed, source, time and counts) with the provider for ")
                .push(subject).py(id).done()
        }
        "ui.source_funds.evidence.inspect" => Text::default()
            .push("Compare the managed document locally and share matches and conflicts with the assistant. Attachment ")
            .py(&stripped(arguments,"attachment_id").unwrap_or_default())
            .push(" for transaction ")
            .py(&stripped(arguments,"target_transaction").unwrap_or_default()).done(),
        "ui.review.plan" | "ui.review.apply" => {
            let artifact = if name == "ui.review.apply" {
                get(arguments, "artifact")
            } else {
                Some(arguments)
            };
            let operations = match artifact {
                Some(artifact @ Value::Dict(_)) => get(artifact, "operations"),
                _ => None,
            };
            let verb = if name == "ui.review.apply" {
                "Apply"
            } else {
                "Preview"
            };
            if let Some(Value::List(ops)) = operations {
                let count: usize = ops
                    .iter()
                    .filter(|op| {
                        matches!(
                            string(op, "type").and_then(PyStr::as_str),
                            Some("shared_residual_classification" | "undo_shared_residual")
                        )
                    })
                    .map(|op| list_len(get(op, "txids")))
                    .sum();
                if count > 0 {
                    let changes = if ops.len() == 1 { "change" } else { "changes" };
                    let transactions = if count == 1 {
                        "transaction"
                    } else {
                        "transactions"
                    };
                    return Ok(text(&format!(
                        "{verb} {} accounting {changes} covering {count} shared {transactions}",
                        ops.len()
                    )));
                }
            }
            text(&format!(
                "{verb} {} reviewed accounting change(s)",
                list_len(operations)
            ))
        }
        "ui.wallets.groups.save" if get(arguments, "group").is_some() => {
            text("Replace the group name and membership. Omitted accounts leave the group.")
        }
        "ui.wallets.sync" => with_target(
            "Refresh source ",
            stripped(arguments, "wallet"),
            "Refresh all watch-only sources",
        ),
        "ui.journals.process" => text("Process journals"),
        "ui.wallets.import_attachment.apply" => with_target(
            "Import the attached file into ",
            import_target(arguments),
            "Import the attached file",
        ),
        "ui.chat_files.wallets.apply" => text("Confirm ownership and add watch-only wallets"),
        "ui.chat_files.reference.apply" => text("Keep a private document link on a transaction"),
        "ui.imports.rollback" => text("Delete the rows an import run created"),
        "ui.wallets.import_document.apply" => with_target(
            "Import rows from the attached document into ",
            import_target(arguments),
            "Import rows from the attached document",
        ),
        "ui.attachments.add_from_chat" => {
            let what = match stripped(arguments, "file") {
                Some(file) => Text::default().push("attached ").py(&file).done(),
                None => text("the attached file"),
            };
            match stripped(arguments, "transaction") {
                Some(transaction) => Text::default()
                    .push("Keep ")
                    .py(&what)
                    .push(" as evidence on ")
                    .py(&transaction)
                    .done(),
                None => Text::default()
                    .push("Keep ")
                    .py(&what)
                    .push(" as evidence")
                    .done(),
            }
        }
        "ui.journals.quarantine.resolve" => {
            let transaction = stripped(arguments, "transaction")
                .or_else(|| {
                    stripped(arguments, "group_id")
                        .map(|group| Text::default().push("the root of ").py(&group).done())
                })
                .unwrap_or_else(|| text("quarantined transaction"));
            if matches!(get(arguments, "action"), Some(Value::Str(action)) if action.is("exclude"))
            {
                Text::default()
                    .push("Exclude ")
                    .py(&transaction)
                    .push(" from accounting")
                    .done()
            } else {
                Text::default()
                    .push("Apply reviewed price to ")
                    .py(&transaction)
                    .done()
            }
        }
        // The card names who is asked.
        "ui.rates.history.fetch"
            if get(arguments, "provider").is_some_and(|name| py_str(name) == "defillama") =>
        {
            with_target(
                "Load approximate prices from DefiLlama for ",
                stripped(arguments, "pair"),
                "Load missing approximate prices from DefiLlama and reprocess journals",
            )
        }
        "ui.rates.history.fetch" => with_target(
            "Load prices from Kraken for ",
            stripped(arguments, "pair"),
            "Load missing prices from Kraken and reprocess journals",
        ),
        "ui.rates.rebuild" => with_target(
            "Fetch spot prices for ",
            stripped(arguments, "pair"),
            "Fetch missing spot prices and reprocess journals",
        ),
        "ui.rates.latest" => {
            let target =
                stripped(arguments, "pair").unwrap_or_else(|| text("the active book pair"));
            match stripped(arguments, "source") {
                Some(source) => Text::default()
                    .push("Fetch latest ")
                    .py(&target)
                    .push(" rate from ")
                    .py(&source)
                    .done(),
                None => Text::default()
                    .push("Fetch latest ")
                    .py(&target)
                    .push(" market rate")
                    .done(),
            }
        }
        "ui.maintenance.configure" => {
            // Every accepted argument appears, so a prompt never describes
            // the opposite of the change it asks about.
            let mut parts: Vec<PyStr> = Vec::new();
            let report_read = match arguments {
                Value::Dict(_) if get(arguments, "report_read_sync").is_some() => {
                    get(arguments, "report_read_sync")
                }
                _ => get(arguments, "auto_sync_before_report_reads"),
            };
            if let Some(Value::Bool(enabled)) = report_read {
                parts.push(text(&format!(
                    "{} freshness refresh before report reads",
                    toggle_verb(*enabled)
                )));
            }
            for (key, label) in [
                ("background_enabled", "daemon-owned background refresh"),
                (
                    "bitcoin_rail_carrying_value",
                    "the carrying-value default for BTC/L-BTC rail changes",
                ),
            ] {
                if let Some(enabled) = boolean(arguments, key) {
                    parts.push(text(&format!("{} {label}", toggle_verb(enabled))));
                }
            }
            if let Some(Value::Dict(classes)) = get(arguments, "source_classes") {
                let mut classes: Vec<(&Key, &Value)> =
                    classes.iter().map(|(k, v)| (k, v)).collect();
                classes.sort_by(|(a, _), (b, _)| match (a, b) {
                    (Key::Str(a), Key::Str(b)) => a.cmp(b),
                    _ => std::cmp::Ordering::Equal,
                });
                for (key, value) in classes {
                    let Key::Str(class) = key else { continue };
                    parts.push(
                        Text::default()
                            .push(toggle_verb(truthy(value)))
                            .push(" refresh for ")
                            .py(class)
                            .done(),
                    );
                }
            }
            if let Some(provider) = stripped(arguments, "market_rate_provider") {
                parts.push(
                    Text::default()
                        .push("set the market-rate provider to ")
                        .py(&provider)
                        .done(),
                );
            }
            if parts.is_empty() {
                return Ok(text("Change freshness policy"));
            }
            let mut out = Text::default().push("Change freshness policy: ");
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    out = out.push("; ");
                }
                out = out.py(part);
            }
            out.done()
        }
        "ui.maintenance.run" => {
            let mode = match arguments {
                Value::Dict(_) if get(arguments, "sync").is_some() => {
                    get(arguments, "sync").cloned()
                }
                _ => Some(Value::Str(text("if_enabled"))),
            };
            match mode {
                Some(Value::Str(mode)) if mode.is("always") => {
                    text("Refresh sources and process journals")
                }
                Some(Value::Str(mode)) if mode.is("never") => {
                    text("Process journals without source refresh")
                }
                _ => text("Run maintenance using current settings"),
            }
        }
        "ui.source_funds.sources.create" => with_target(
            "Create source-funds source ",
            stripped(arguments, "label"),
            "Create source-funds source",
        ),
        "ui.source_funds.links.create" => match stripped(arguments, "to_transaction") {
            Some(target) => {
                let label = stripped(arguments, "link_type").unwrap_or_else(|| text("link"));
                Text::default()
                    .push("Create ")
                    .py(&label)
                    .push(" source-funds link to ")
                    .py(&target)
                    .done()
            }
            None => text("Create source-funds link"),
        },
        "ui.source_funds.links.review" => match stripped(arguments, "link") {
            Some(link) => match stripped(arguments, "state") {
                Some(state) => Text::default()
                    .push("Mark source-funds link ")
                    .py(&link)
                    .push(" as ")
                    .py(&state)
                    .done(),
                None => Text::default()
                    .push("Review source-funds link ")
                    .py(&link)
                    .done(),
            },
            None => text("Review source-funds link"),
        },
        "ui.source_funds.suggest" => with_target(
            "Seed source-funds suggestions for ",
            stripped(arguments, "target_transaction"),
            "Seed source-funds suggestions",
        ),
        "ui.source_funds.links.bulk_review" => with_target(
            "Review deterministic source-funds suggestions for ",
            stripped(arguments, "target_transaction"),
            "Review deterministic source-funds suggestions",
        ),
        "ui.source_funds.sources.attach" => with_target(
            "Attach existing evidence to source ",
            stripped(arguments, "source"),
            "Attach existing evidence to source",
        ),
        "ui.source_funds.links.attach" => with_target(
            "Attach existing evidence to link ",
            stripped(arguments, "link"),
            "Attach existing evidence to source-funds link",
        ),
        "ui.source_funds.assemble" => with_target(
            "Assemble source-funds history for ",
            stripped(arguments, "target_transaction"),
            "Assemble source-funds history",
        ),
        "ui.transactions.metadata.update" => with_target(
            "Update reviewed metadata for ",
            stripped(arguments, "transaction"),
            "Update transaction metadata",
        ),
        "ui.transactions.history.revert" => with_target(
            "Revert an audited edit on ",
            stripped(arguments, "transaction"),
            "Revert transaction edit",
        ),
        "ui.loans.mark" => match (stripped(arguments, "txid"), string(arguments, "as")) {
            (Some(target), Some(role)) => {
                let summary = Text::default().push("Mark ").py(&target).push(" as loan ").py(role);
                match string(arguments, "interest_msat") {
                    Some(amount) => summary.push(" including ").py(amount).push(" msat of interest").done(),
                    None => summary.done(),
                }
            }
            _ => text("Mark loan transaction"),
        },
        "ui.sources.attest_coverage" => match (
            stripped(arguments, "wallet"),
            string(arguments, "kind"),
            string(arguments, "date"),
        ) {
            (Some(target), _, _) if get(arguments, "clear") == Some(&Value::Bool(true)) => {
                Text::default()
                    .push("Clear the coverage statement of ")
                    .py(&target)
                    .done()
            }
            (Some(target), Some(kind), Some(date)) => Text::default()
                .push("Record for ")
                .py(&target)
                .push(if kind.as_str() == Some("closed_on") {
                    ": account closed on "
                } else {
                    ": no activity after "
                })
                .py(date)
                .done(),
            _ => text("Record source coverage statement"),
        },
        "ui.loans.link" => match list_len(get(arguments, "txids")) {
            0 => text("Link loan transactions"),
            count => text(&format!("Link {count} loan transactions")),
        },
        "ui.loans.unmark" => with_target(
            "Remove loan mark from ",
            stripped(arguments, "txid"),
            "Remove loan transaction mark",
        ),
        "ui.transfers.payouts.create" => match (
            stripped(arguments, "tx_out"),
            stripped(arguments, "payout_asset"),
            stripped(arguments, "payout_amount"),
        ) {
            (Some(target), Some(asset), Some(amount)) => Text::default()
                .push("Record ")
                .py(&amount)
                .push(" ")
                .py(&asset)
                .push(" direct payout for ")
                .py(&target)
                .done(),
            _ => text("Create direct swap payout"),
        },
        "ui.transfers.payouts.delete" => with_target(
            "Delete direct payout ",
            stripped(arguments, "payout_id"),
            "Delete direct swap payout",
        ),
        "ui.transfers.update" => with_target(
            "Update reviewed transfer pair ",
            stripped(arguments, "pair_id"),
            "Update reviewed transfer pair",
        ),
        "ui.transfers.components.plan" | "ui.transfers.components.apply" => {
            let create = Value::Str(text("create"));
            let Value::Str(action) = get(arguments, "action").unwrap_or(&create) else {
                // Refused before any consent card: the card keys on the
                // action (tests/rust_port/repro_component_summary_unhashable.py).
                return Err(AppError::new(
                    "validation",
                    "Custody component review action is unsupported",
                ));
            };
            if !action.is("create") {
                return component_effect(name, arguments, action);
            }
            let count = list_len(get(arguments, "components"));
            let noun = if count == 1 {
                "component"
            } else {
                "components"
            };
            let count = if count == 0 {
                "custody".to_owned()
            } else {
                count.to_string()
            };
            if name == "ui.transfers.components.plan" {
                text(&format!("Preview {count} gap-resolution {noun}"))
            } else {
                text(&format!("Create {count} gap-resolution {noun}"))
            }
        }
        "ui.reports.export" => match (string(arguments, "report"), string(arguments, "format")) {
            (Some(report), Some(format)) if report.is("annual") => {
                let year = get(arguments, "year").map(py_str).unwrap_or_default();
                let draft = if boolean(arguments, "draft") == Some(true) { " draft" } else { "" };
                let formats = match format.as_str() {
                    Some("all") => "PDF, Excel and CSV",
                    Some("pdf") => "PDF",
                    Some("xlsx") => "Excel",
                    _ => "CSV",
                };
                text(&format!("Save the {year}{draft} annual handoff as {formats}"))
            }
            (Some(report), Some(format)) if format.is("all") && matches!(report.as_str(), Some("full" | "exit_tax" | "wealth")) => {
                let draft = if boolean(arguments, "draft") == Some(true) { "draft " } else { "" };
                let scope = match report.as_str() {
                    Some("full") => "full report (all years) as PDF, Excel and CSV",
                    Some("exit_tax") => "exit tax report as PDF and Excel",
                    _ => "wealth statement as PDF, Excel and CSV",
                };
                let appendix = if report.is("full") && boolean(arguments, "verify") == Some(true) {
                    ". Verification sheets include transactions from all wallets in this book"
                } else { "" };
                text(&format!("Save the {draft}{scope}{appendix}"))
            }
            (Some(report), Some(format)) if report.is("austrian_e1kv") && format.is("all") => {
                let year = get(arguments, "year").map(py_str).unwrap_or_default();
                let draft = if boolean(arguments, "draft") == Some(true) { " draft" } else { "" };
                text(&format!("Save the {year} Austrian E 1kv{draft} as PDF, Excel and a CSV folder"))
            }
            (Some(report), Some(format)) if report.is("transaction_confirmation") && format.is("pdf") => {
                let amounts = match string(arguments, "amounts").and_then(PyStr::as_str) {
                    Some("eur") => "EUR only",
                    Some("both") => "original amount and EUR",
                    _ => "original amount",
                };
                text(&format!("Save a local transaction confirmation PDF ({amounts}). It may include a public transaction ID."))
            }
            (Some(report), Some(format)) => Text::default()
                .push("Export ")
                .py(&map_text(report, |report| report.replace('_', " ")))
                .push(" as ")
                .py(&map_text(format, kassiber_pytext::upper))
                .push(match crate::mutate::proven(arguments) {
                    true if report.is("austrian_e1kv") => {
                        " with a Kassiber Proof. It discloses that year's figures on the form"
                    }
                    true => {
                        " with a Kassiber Proof. It discloses the totals of all years and wallets"
                    }
                    false => "",
                })
                .push(if report.is("full") && format.is("xlsx") && boolean(arguments, "verify") == Some(true) {
                    ". Verification sheets include transactions from all wallets in this book"
                } else {
                    ""
                })
                .done(),
            _ => text("Export report artifact"),
        },
        "ui.source_funds.export" => match string(arguments, "format") {
            Some(format) => Text::default()
                .push("Export source-funds ")
                .py(format)
                .push(if crate::mutate::proven(arguments) {
                    " with a Kassiber Proof. It names the deposit's transaction ID and asks \
                     the wallets' own servers for transactions the book lacks"
                } else {
                    ""
                })
                .done(),
            None => text("Export source-funds case"),
        },
        _ => match tool.summary_template.as_deref() {
            Some(template) if !template.is_empty() => text(template),
            _ => text(name),
        },
    })
}
