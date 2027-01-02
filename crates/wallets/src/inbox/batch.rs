//! One local plan and one confirmation for a selection of provider exports.
//!
//! The plan runs the real imports, one file after the other, on a private
//! copy of the book, so each file is checked against the book and the files
//! before it. What Kassiber can know it decides; the rest is a decision the
//! user answers with a `choice`. Confirming repeats the same imports under
//! one outer savepoint and refuses any changed destination or effect.
use super::super::table_match::{Memory, Plan};
use super::super::{self as import, database_error, Connection, Py};
use super::plan::{self, wallets, Draft};
use super::{Scan, MAX_ENTRIES};
use kassiber_custody::codec::{from_json, to_json};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_store::WriteLock;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// A request that is malformed, named by a fixed cause.
fn invalid(cause: &'static str) -> AppError {
    let message = match cause {
        "confirmation" => "Confirm the reviewed plan with its token.",
        "selection" => "Select one or more files of the reviewed plan, each once.",
        "files" => "Send the files of the preview, each once, as {index, digest}.",
        "choices" => {
            "Each choice names one file by index and may set wallet, label, timezone, overlap, rows and columns."
        }
        _ => "The import request holds a field Kassiber does not know.",
    };
    AppError::new("validation", message).with_details(dict([("cause", s(cause))]))
}

/// The files, the book or the plan are no longer what the user reviewed.
pub(super) fn stale(cause: &'static str) -> AppError {
    let message = match cause {
        "files_changed" => "A selected file changed after the preview; preview it again.",
        "book_changed" => "The book changed after the plan; plan the import again.",
        "linked_files" => "Some of the selected files belong together; select all of them or none.",
        "not_planned" => "A selected file is not part of the plan.",
        _ => "The plan no longer matches the files and the book; plan the import again.",
    };
    AppError::new(import::PREVIEW_STALE, message)
        .with_hint("Nothing was imported.")
        .with_details(dict([("cause", s(cause))]))
}

/// What the user decided about one file.
#[derive(Clone, Default)]
pub(super) struct Choice {
    pub(super) wallet: Option<String>,
    pub(super) label: Option<String>,
    pub(super) timezone: Option<String>,
    /// `Some(true)`: import it although parts are covered or conflict.
    pub(super) overlap: Option<bool>,
    /// Import it without the rows its reader cannot read.
    pub(super) skip_rows: bool,
    /// Read it as a table with these columns (`table_match`).
    pub(super) columns: Option<Plan>,
}

fn choices(args: &Value) -> Result<BTreeMap<usize, Choice>, AppError> {
    let bad = || invalid("choices");
    let mut choices = BTreeMap::new();
    let Some(items) = args.get("choices").filter(|v| !v.is_null()) else {
        return Ok(choices);
    };
    for item in items.as_array().ok_or_else(bad)? {
        let mut choice = Choice::default();
        let mut index = None;
        for (key, value) in item.as_object().ok_or_else(bad)? {
            if key == "index" {
                index = value.as_u64().and_then(|n| usize::try_from(n).ok());
                continue;
            }
            if value.is_null() {
                continue;
            }
            if key == "columns" {
                choice.columns = Some(Plan::parse(value)?);
                continue;
            }
            let text = value.as_str().map(str::trim).ok_or_else(bad)?;
            if text.is_empty() || text.chars().count() > 200 {
                return Err(bad());
            }
            match key.as_str() {
                "wallet" => choice.wallet = Some(text.to_owned()),
                "label" => choice.label = Some(text.to_owned()),
                "timezone" => choice.timezone = Some(text.to_owned()),
                "overlap" if matches!(text, "import" | "skip") => {
                    choice.overlap = Some(text == "import")
                }
                "rows" if text == "skip" => choice.skip_rows = true,
                _ => return Err(bad()),
            }
        }
        let index = index
            .filter(|n| (1..=MAX_ENTRIES).contains(n))
            .ok_or_else(bad)?;
        if choices.insert(index, choice).is_some() {
            return Err(bad());
        }
    }
    Ok(choices)
}

/// A repeat which only records coverage must invalidate the old plan too.
/// Include configuration without returning it to the caller.
fn revision(conn: &Connection, profile: &str) -> Result<(String, String), AppError> {
    let (workspace, inputs) = conn.query_row(
        "SELECT (SELECT value FROM settings WHERE key='database_instance_id'), workspace_id,journal_input_version,
        (SELECT id FROM import_batches WHERE profile_id=?1 ORDER BY import_sequence DESC,id DESC LIMIT 1),
        (SELECT environment_id FROM book_network_bindings WHERE profile_id=?1),
        (SELECT id FROM accounts WHERE profile_id=?1 AND code='treasury'), fiat_currency
        FROM profiles WHERE id=?1 AND id=(SELECT value FROM settings WHERE key='context_profile')
        AND workspace_id=(SELECT value FROM settings WHERE key='context_workspace')",
        [profile], |r| Ok((r.get::<_, String>(1)?, json!([
            r.get::<_, String>(0)?, r.get::<_, i64>(2)?, r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, String>(6)?
        ])))).map_err(|_| stale("book_changed"))?;
    let mut statement = conn.prepare(
        "SELECT id,label,kind,account_id,config_json FROM wallets WHERE profile_id=? ORDER BY id"
    ).map_err(database_error)?;
    let wallets = statement
        .query_map([profile], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                import::sha256_hex(r.get::<_, String>(4)?.as_bytes()),
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    let hash = import::sha256_hex(
        json!([workspace, profile, inputs, wallets])
            .to_string()
            .as_bytes(),
    );
    Ok((workspace, hash))
}

fn selection(args: &Value) -> Result<BTreeSet<usize>, AppError> {
    if args["confirm"] != true || !args["token"].as_str().is_some_and(|s| s.len() == 64) {
        return Err(invalid("confirmation"));
    }
    let invalid = || invalid("selection");
    let mut set = BTreeSet::new();
    for item in args["selected"].as_array().ok_or_else(invalid)? {
        let index = item
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(invalid)?;
        if !(1..=MAX_ENTRIES).contains(&index) || !set.insert(index) {
            return Err(invalid());
        }
    }
    if set.is_empty() {
        return Err(invalid());
    }
    Ok(set)
}

/// Reads the selection the way the choices say.
fn scan(
    conn: &Connection,
    profile: &str,
    paths: &[PathBuf],
    choices: &BTreeMap<usize, Choice>,
) -> Result<Scan, AppError> {
    let mut scan = Scan::new(true);
    for (index, choice) in choices {
        if let Some(zone) = &choice.timezone {
            scan.timezones.insert(*index, zone.clone());
        }
        if choice.skip_rows {
            scan.skip.insert(*index);
        }
        if let Some(plan) = &choice.columns {
            scan.columns.insert(*index, plan.clone());
        }
    }
    scan.memory = Memory::of(conn, profile)?;
    scan.read(paths);
    Ok(scan)
}

/// `wallets import-ledger --plan`: one matched table into a named wallet,
/// planned and run like a file of a Smart Import. `keep` lets the book's
/// version of rows stand that this reading would change.
pub fn import_table(
    live: &Connection,
    copy: &Connection,
    profile: &str,
    file: PathBuf,
    wallet: &str,
    columns: Plan,
    keep: bool,
) -> Result<Py, AppError> {
    let wallet = crate::resolve(copy, profile, wallet)?;
    let choice = Choice {
        wallet: Some(wallet.id.clone()),
        overlap: keep.then_some(true),
        columns: Some(columns),
        ..Choice::default()
    };
    let choices = BTreeMap::from([(1, choice)]);
    let mut scan = scan(copy, profile, &[file], &choices)?;
    let ready = scan.batch.take().unwrap_or_default();
    if ready.is_empty() {
        return Err(scan.refused.unwrap_or_else(|| {
            let reason = scan.files.first().and_then(|row| row["reason"].as_str());
            let reason = reason.unwrap_or("unreadable");
            AppError::new(
                "validation",
                format!("This file cannot be imported ({reason})"),
            )
        }));
    }
    let workspace: String = copy
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id=?",
            [profile],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let scope = (workspace.as_str(), profile);
    let before = import::attachment::input_version(copy, profile)?;
    let trial = WriteLock::begin(copy, "inbox_trial").map_err(database_error)?;
    let draft = plan::draft(&trial, scope, &choices, &scan.files, ready)?;
    trial.rollback().map_err(database_error)?;
    let (Some(step), Some(item)) = (draft.steps.first(), draft.items.first()) else {
        return Err(draft
            .decisions
            .get(&1)
            .map_or_else(|| stale("not_planned"), plan::Decision::error));
    };
    let lock = WriteLock::begin(live, "inbox_batch").map_err(database_error)?;
    if import::attachment::input_version(&lock, profile)? != before {
        return Err(stale("book_changed"));
    }
    let effect = step.run(&lock, scope, &mut BTreeMap::new())?;
    if effect.item != *item {
        return Err(stale("plan_changed"));
    }
    let result = from_json(&effect.receipt()).map_err(|_| stale("plan_changed"))?;
    lock.commit().map_err(database_error)?;
    Ok(result)
}

/// The caller supplies a fresh, writable RAM snapshot of the same book for
/// both operations. Only a confirmed request may enter the live writer.
pub fn execute(
    live: &Connection,
    copy: Connection,
    profile: &str,
    args: &Py,
    apply: bool,
) -> Result<Py, AppError> {
    Ok(keeping(live, copy, profile, args, apply)?.0)
}

/// [`execute`], keeping the snapshot of a confirmed import: the book as it
/// was, for [`super::trace::Trace::changes`].
pub fn keeping(
    live: &Connection,
    copy: Connection,
    profile: &str,
    args: &Py,
    apply: bool,
) -> Result<(Py, Connection), AppError> {
    keeping_with(live, copy, profile, args, apply, |_, _| Ok(()))
}

/// Capture the confirmed changes while the same writer still owns them.
/// Folder scanning and trial imports remain outside the live transaction.
pub fn keeping_with(
    live: &Connection,
    copy: Connection,
    profile: &str,
    args: &Py,
    apply: bool,
    before_commit: impl FnOnce(&WriteLock<'_>, &Connection) -> Result<(), AppError>,
) -> Result<(Py, Connection), AppError> {
    let paths = crate::smart_import::selected_paths(get(args, "paths"))?;
    let args = to_json(args);
    let allowed = |k: &str| {
        matches!(k, "paths" | "files" | "choices")
            || apply && matches!(k, "confirm" | "selected" | "token")
    };
    if !args
        .as_object()
        .is_some_and(|m| m.keys().all(|k| allowed(k)))
    {
        return Err(invalid("fields"));
    }
    let selected = apply.then(|| selection(&args)).transpose()?;
    let choices = choices(&args)?;
    let mut scan = scan(&copy, profile, &paths, &choices)?;
    // The comparison only orders the files. Each row is checked below, so a
    // selection beyond its bounds can still be planned.
    scan.overlap.annotate(&mut scan.files, !scan.truncated);
    let (workspace, version) = revision(&copy, profile)?;
    let mut ready = scan.batch.take().unwrap_or_default();
    // Desktop binds its earlier inspection. CLI plans include the inspection
    // directly. Both confirmations bind the complete scan in the plan token.
    if let Some(files) = args.get("files") {
        let bad = || invalid("files");
        let bindings = files.as_array().ok_or_else(bad)?;
        if bindings.is_empty() || bindings.len() > MAX_ENTRIES {
            return Err(bad());
        }
        let mut requested = BTreeSet::new();
        for binding in bindings {
            let index = binding["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(bad)?;
            if !requested.insert(index) {
                return Err(bad());
            }
            let current = scan.files.get(index.wrapping_sub(1));
            if current.is_none_or(|row| {
                row["digest"].is_null()
                    || *binding != json!({"index":index, "digest":row["digest"]})
            }) {
                return Err(stale("files_changed"));
            }
        }
        ready.retain(|index, _| requested.contains(index));
    }
    if choices.keys().any(|index| *index > scan.files.len()) {
        return Err(invalid("choices"));
    }
    let origins: Vec<_> = ready
        .iter()
        .map(|(index, file)| {
            let mut origin = json!([
                index,
                file.path.to_string_lossy(),
                file.directly_selected,
                file.stored_plan()
            ]);
            if let Some(binding) = file.clock_binding {
                origin
                    .as_array_mut()
                    .expect("file identity")
                    .push(json!(binding));
            }
            origin
        })
        .collect();
    let open = wallets(&copy, profile)?;
    let formats: BTreeSet<_> = ready.values().map(|file| file.format.name()).collect();
    let open: Vec<_> = open
        .into_iter()
        .map(|wallet| {
            let fed: Vec<_> = wallet
                .formats
                .iter()
                .filter(|format| formats.contains(format.as_str()))
                .collect();
            json!({"id": wallet.id, "label": wallet.label,
                "format_match": !fed.is_empty(), "formats": fed})
        })
        .collect();
    let prepared = import::PreparedOnce::on(&copy)?;
    let trial = WriteLock::begin(&copy, "inbox_trial").map_err(database_error)?;
    let draft = plan::draft(&trial, (&workspace, profile), &choices, &scan.files, ready)?;
    trial.rollback().map_err(database_error)?;
    drop(prepared);
    let Draft {
        steps,
        items,
        decisions,
        groups,
    } = draft;
    let mut shown = Vec::new();
    for (step, item) in steps.iter().zip(&items) {
        shown.push(item.clone());
        if let Some(companion) = step.companion {
            let mut second = item.clone();
            second["index"] = json!(companion);
            for key in ["imported", "updated", "skipped"] {
                second[key] = json!(0);
            }
            second["left_out"] = json!([]);
            second.as_object_mut().expect("an item").remove("held");
            shown.push(second);
        }
    }
    shown.sort_by_key(|item| item["index"].as_u64());
    let review: Vec<usize> = decisions.keys().copied().collect();
    let decisions: Vec<_> = decisions
        .iter()
        .map(|(index, decision)| decision.json(*index))
        .collect();
    let token = import::sha256_hex(
        json!([
            "inbox-plan-v5",
            version,
            origins,
            scan.files,
            choices
                .iter()
                .map(|(index, c)| json!([
                    index,
                    c.wallet,
                    c.label,
                    c.timezone,
                    c.overlap,
                    c.skip_rows,
                    c.columns.as_ref().map(Plan::to_json)
                ]))
                .collect::<Vec<_>>(),
            shown,
            decisions
        ])
        .to_string()
        .as_bytes(),
    );
    let Some(selected) = selected else {
        let plan = from_json(&json!({"files":scan.files,"token":token,"wallets":open,
            "items":shown,"decisions":decisions,"review":review,"truncated":scan.truncated}))
        .map_err(|_| stale("plan_changed"))?;
        return Ok((plan, copy));
    };
    if args["token"] != token {
        return Err(stale("plan_changed"));
    }
    // The effect of one file depends on the files linked with it. A changed
    // subset needs a new plan, never the counts for a different selection.
    let mut remaining = selected.clone();
    for group in &groups {
        let picked = group.iter().filter(|i| remaining.remove(i)).count();
        if picked != 0 && picked != group.len() {
            return Err(stale("linked_files"));
        }
    }
    if !remaining.is_empty() {
        return Err(stale("not_planned"));
    }
    let lock = WriteLock::begin(live, "inbox_batch").map_err(database_error)?;
    if revision(&lock, profile)?.1 != version {
        return Err(stale("book_changed"));
    }
    let mut receipt = Vec::new();
    let mut totals = [0u64; 3];
    let mut created = BTreeMap::new();
    for (step, expected) in steps.iter().zip(&items) {
        if !selected.contains(&step.index) {
            continue;
        }
        let mut effect = step
            .run(&lock, (&workspace, profile), &mut created)
            .map_err(|_| stale("plan_changed"))?;
        if let Some(group) = expected.get("export_group") {
            effect.item["export_group"] = group.clone();
        }
        if effect.item != *expected {
            return Err(stale("plan_changed"));
        }
        let item = effect.receipt();
        for (total, key) in totals.iter_mut().zip(["imported", "updated", "skipped"]) {
            *total += item[key].as_u64().unwrap_or_default();
        }
        receipt.push(item);
    }
    // Validate every planned effect before joining wallets. The receipt must
    // point at the wallet that kept the run, even if the plan created one.
    let destinations = receipt
        .iter()
        .filter(|item| {
            item["batch_id"].is_string()
                || item["new_wallet"] == true
                || item["updated"].as_u64().unwrap_or_default() > 0
        })
        .filter_map(|item| item["wallet_id"].as_str())
        .collect();
    let joined = crate::lifecycle::join_imported_wallets(&lock, profile, &destinations)?;
    for item in &mut receipt {
        if let Some(id) = item["wallet_id"].as_str().and_then(|id| joined.get(id)) {
            item["wallet_id"] = json!(id);
            item["label"] = json!(super::step::wallet_label(&lock, id)?);
            item["new_wallet"] = json!(created.values().any(|made| made == id));
            item["destination"] = json!("matched");
            // A joined file does not replace the keeper's sync settings.
            item["save_sync_path"] = json!(false);
        }
    }
    receipt.sort_by_key(|item| item["index"].as_u64());
    let result = from_json(
        &json!({"items":receipt,"imported":totals[0],"updated":totals[1],"skipped":totals[2]}),
    )
    .map_err(|_| stale("plan_changed"))?;
    before_commit(&lock, &copy)?;
    lock.commit().map_err(database_error)?;
    Ok((result, copy))
}
