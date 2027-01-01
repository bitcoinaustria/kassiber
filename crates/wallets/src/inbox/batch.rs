//! One local confirmation for independent, validated provider exports.
//! Simulation uses a private copy. Apply repeats the same imports under one
//! outer savepoint and refuses any change to a reviewed destination or effect.
use super::super::{self as import, database_error, Connection, Py};
use super::{assets::Scope, Format, Scan, SelectedFile, MAX_ENTRIES};
use kassiber_custody::codec::{from_json, to_json};
use kassiber_envelope::{get, AppError};
use kassiber_store::WriteLock;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn invalid() -> AppError {
    AppError::new(
        "validation",
        "Review the local exports and confirm a nonempty selection.",
    )
}
fn stale() -> AppError {
    import::preview_stale("selection")
}

struct Job {
    exports: BTreeMap<usize, SelectedFile>,
    profile: String,
    label: String,
    existing: Option<String>,
    kind: &'static str,
}

fn provider(format: Format) -> Result<(&'static str, &'static str), AppError> {
    Ok(match format {
        Format::LedgerLive => ("Ledger Live", "ledgerlive"),
        Format::CoinTracking => ("CoinTracking", "cointracking"),
        Format::Blockpit => ("Blockpit", "blockpit"),
        Format::Bitstamp
        | Format::Bitcoinde
        | Format::Bitfinex
        | Format::Bitpanda
        | Format::Bitvavo
        | Format::BinanceHistory => {
            let (label, kind, _) = format.provider();
            (label, kind)
        }
        _ => return Err(stale()),
    })
}

impl Job {
    fn new(
        conn: &Connection,
        profile: &str,
        exports: BTreeMap<usize, SelectedFile>,
        existing: Option<String>,
        number: bool,
    ) -> Result<Option<Self>, AppError> {
        let (&index, file) = exports.first_key_value().ok_or_else(stale)?;
        let format = file.format;
        let (name, kind) = provider(format)?;
        let label = if let Some(id) = &existing {
            let (label, stored_kind, raw): (String, String, String) = conn
                .query_row(
                    "SELECT label,kind,config_json FROM wallets WHERE profile_id=? AND id=?",
                    (profile, id),
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(database_error)?;
            let config: Value = serde_json::from_str(&raw).map_err(|_| stale())?;
            if stored_kind != kind
                || !config.is_object()
                || crate::config::boolean(config.get("deprecated")).unwrap_or(true)
            {
                return Ok(None);
            }
            label
        } else {
            // A name alone is not account evidence. Leave competing
            // destinations for the existing single-file picker.
            let occupied: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM wallets WHERE profile_id=?1
                 AND (kind=?2 OR lower(label)=lower(?3)))",
                    (profile, kind, name),
                    |r| r.get(0),
                )
                .map_err(database_error)?;
            if occupied {
                return Ok(None);
            }
            if number {
                format!("{name} · {index}")
            } else {
                name.to_string()
            }
        };
        Ok(Some(Self {
            exports,
            profile: profile.to_owned(),
            label,
            existing,
            kind,
        }))
    }

    fn run(&self, conn: &WriteLock<'_>, workspace: &str) -> Result<Vec<(Value, Value)>, AppError> {
        let src = self.exports.first_key_value().ok_or_else(stale)?.1;
        let path = src.path.to_str().ok_or_else(stale)?;
        // A folder grants access for this import only. Repeat sync reads a
        // directly selected delimited file and cannot replay a workbook.
        let save_sync_path = self.existing.is_none()
            && self.exports.len() == 1
            && super::repeatable(src.directly_selected, &src.bytes);
        let wallet = match &self.existing {
            Some(id) => id.clone(),
            None => {
                let mut config = if save_sync_path {
                    json!({"source_file":path,"source_format":src.format.name()})
                } else {
                    json!({})
                };
                if self.exports.values().any(|file| file.crypto) {
                    config["asset_scope"] = json!("crypto");
                }
                let created = crate::execute(
                    conn,
                    crate::Operation::Create {
                        workspace_id: workspace.to_owned(),
                        profile_id: self.profile.clone(),
                        label: self.label.clone(),
                        kind: self.kind.into(),
                        account: None,
                        config,
                    },
                )?;
                let Some(Py::Str(id)) = get(&created, "id") else {
                    return Err(stale());
                };
                id.as_str().ok_or_else(stale)?.to_owned()
            }
        };
        let indices: Vec<_> = self.exports.keys().copied().collect();
        let mut effects = Vec::new();
        for (&index, src) in &self.exports {
            let (mut item, batch) = self.run_export(conn, &wallet, index, src, save_sync_path)?;
            if indices.len() > 1 {
                item["export_group"] = json!(indices);
            }
            effects.push((item, batch));
        }
        Ok(effects)
    }

    fn run_export(
        &self,
        conn: &WriteLock<'_>,
        wallet: &str,
        index: usize,
        src: &SelectedFile,
        save_sync_path: bool,
    ) -> Result<(Value, Value), AppError> {
        let path = src.path.to_str().ok_or_else(stale)?;
        if src.shifted_purchase(conn, wallet)? {
            return Err(stale());
        }
        let request = import::Request {
            profile_id: self.profile.clone(),
            wallet: wallet.to_owned(),
            file: path.to_owned(),
            format: src.format,
            mode: None,
            companion: None,
            timezone: None,
            changed_rows: None,
            amount_includes_fee: None,
        };
        let outcome = import::run(
            conn,
            request,
            None,
            &import::ledger::Table::default(),
            import::Input::Reviewed(src),
            None,
        )?;
        let field = |key| get(&outcome, key).map(to_json).unwrap_or(Value::Null);
        // Keep redirects, corrections and decisions affecting pre-existing
        // exclusions in individual review. Never copy provider rows to the UI.
        if [
            "merged_into",
            "corrections_ignored",
            "changed_rows",
            "reset_decisions",
            "already_in_other_wallets",
            "reactivated",
        ]
        .iter()
        .any(|key| get(&outcome, key).is_some())
            || ["ambiguous", "excluded", "reconciliation_changed"]
                .iter()
                .any(|key| field(key).as_u64().unwrap_or_default() > 0)
            || field("wallet") != self.label
        {
            return Err(stale());
        }
        // The single-file importer counts every non-insert as skipped,
        // including rows it refreshed. The plan shows disjoint totals.
        let updated = field("updated").as_u64().unwrap_or_default();
        let skipped = field("skipped")
            .as_u64()
            .and_then(|n| n.checked_sub(updated))
            .ok_or_else(stale)?;
        let item = json!({
            "index": index, "format": src.format.name(), "label": self.label,
            "save_sync_path": save_sync_path,
            "new_wallet": self.existing.is_none(), "crypto": Scope::of_wallet(conn, wallet)? == Scope::Crypto,
            "imported": field("imported").as_u64().ok_or_else(stale)?,
            "updated": updated, "skipped": skipped
        });
        // A skip-only run also records coverage. The single-file response
        // only exposes a batch ID when the run has rollback members.
        let batch = conn
            .query_row(
                "SELECT id FROM import_batches WHERE profile_id=?1
            AND wallet_id=?2 ORDER BY import_sequence DESC LIMIT 1",
                (&self.profile, wallet),
                |row| row.get::<_, String>(0),
            )
            .map_err(database_error)?;
        Ok((item, Value::String(batch)))
    }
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
        ])))).map_err(|_|stale())?;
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

fn recommended(row: &Value, index: usize) -> bool {
    row.get("overlaps").is_none()
        || row["export_group"].is_array()
        || row["suggested_source"] == index
        || row["suggested_sources"]
            .as_array()
            .is_some_and(|indices| indices.iter().any(|n| n == index))
}

fn selection(args: &Value) -> Result<BTreeSet<usize>, AppError> {
    if args["confirm"] != true || !args["token"].as_str().is_some_and(|s| s.len() == 64) {
        return Err(invalid());
    }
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

/// The caller supplies a fresh, writable RAM snapshot of the same book for
/// both operations. Only a confirmed request may enter the live writer.
pub fn execute(
    live: &Connection,
    copy: Connection,
    profile: &str,
    args: &Py,
    apply: bool,
) -> Result<Py, AppError> {
    let paths = crate::smart_import::selected_paths(get(args, "paths"))?;
    let args = to_json(args);
    let allowed = |k: &str| {
        matches!(k, "paths" | "files") || apply && matches!(k, "confirm" | "selected" | "token")
    };
    if !args
        .as_object()
        .is_some_and(|m| m.keys().all(|k| allowed(k)))
    {
        return Err(invalid());
    }
    let selected = apply.then(|| selection(&args)).transpose()?;
    let mut scan = Scan::run(&paths, true);
    if scan.truncated || !scan.overlap.annotate(&mut scan.files, true) {
        return Err(stale());
    }
    let (workspace, version) = revision(&copy, profile)?;
    let mut targets = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    let mut origins = vec![];
    let mut formats = BTreeMap::new();
    let mut ready = scan.batch.take().ok_or_else(stale)?;
    // Desktop binds its earlier inspection. CLI plans include the inspection
    // directly. Both confirmations bind the complete scan in the plan token.
    if let Some(files) = args.get("files") {
        let bindings = files.as_array().ok_or_else(invalid)?;
        if bindings.is_empty() || bindings.len() > MAX_ENTRIES {
            return Err(invalid());
        }
        let mut requested = BTreeSet::new();
        for binding in bindings {
            let index = binding["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(invalid)?;
            if !ready.contains_key(&index)
                || !requested.insert(index)
                || *binding != json!({"index":index, "digest":scan.files[index-1]["digest"]})
            {
                return Err(stale());
            }
        }
        ready.retain(|i, _| requested.contains(i));
    }
    for (&index, file) in &ready {
        let row = &scan.files[index - 1];
        let digest = row["digest"].as_str().ok_or_else(stale)?;
        origins.push((
            index,
            file.path.to_str().ok_or_else(stale)?.to_owned(),
            file.directly_selected,
        ));
        if !recommended(row, index) {
            continue;
        }
        use super::target::Destination;
        match file.destination(&copy, profile, digest)? {
            Destination::Matched(id) => {
                targets.insert(index, id);
            }
            Destination::Review => {
                conflicts.insert(index);
            }
            Destination::New => {}
        }
        *formats.entry(file.format.name()).or_insert(0usize) += 1;
    }
    let mut requested: BTreeSet<_> = ready.keys().copied().collect();
    conflicts.extend(scan.overlap.book_conflicts(&copy, profile, &targets)?);
    let mut review = Vec::new();
    let mut jobs = Vec::new();
    let mut items = Vec::new();
    while let Some(index) = requested.pop_first() {
        let row = &scan.files[index - 1];
        // The group comes only from the rechecked scan. A caller cannot add
        // another path by selecting an index outside its bound files.
        let group = match row.get("export_group") {
            Some(indices) => {
                serde_json::from_value::<Vec<usize>>(indices.clone()).map_err(|_| stale())?
            }
            None => vec![index],
        };
        if !recommended(row, index)
            || group.first() != Some(&index)
            || group.iter().any(|i| conflicts.contains(i))
            || group.iter().skip(1).any(|i| !requested.contains(i))
        {
            review.push(index);
            continue;
        }
        let mut files = BTreeMap::new();
        for &i in &group {
            requested.remove(&i);
            files.insert(i, ready.remove(&i).ok_or_else(stale)?);
        }
        let mut destinations: BTreeSet<_> = group
            .iter()
            .filter_map(|i| targets.get(i).cloned())
            .collect();
        if destinations.len() > 1 {
            review.extend(group);
            continue;
        }
        let number = formats[files[&index].format.name()] > group.len();
        let Some(job) = Job::new(&copy, profile, files, destinations.pop_first(), number)? else {
            review.extend(group);
            continue;
        };
        // Isolate independent destinations. A later version of one export
        // is simulated against its predecessors, exactly as at confirmation.
        let trial = WriteLock::begin(&copy, "inbox_trial").map_err(database_error)?;
        let outcome = job.run(&trial, &workspace);
        trial.rollback().map_err(database_error)?;
        match outcome {
            Ok(effects) => {
                let from = items.len();
                items.extend(effects.into_iter().map(|(effect, _)| effect));
                jobs.push((job, from..items.len()));
            }
            Err(_) => review.extend(group),
        }
    }
    review.sort_unstable();
    let token = import::sha256_hex(
        json!([
            "inbox-plan-v3",
            version,
            origins,
            scan.files,
            targets,
            items,
            review
        ])
        .to_string()
        .as_bytes(),
    );
    let Some(selected) = selected else {
        return from_json(&json!({"files":scan.files,"token":token,"items":items,"review":review}))
            .map_err(|_| invalid());
    };
    // The effect of one version depends on its siblings. A changed subset
    // needs a new plan, never the counts for a different selection.
    let mut remaining = selected.clone();
    for (job, _) in &jobs {
        let picked = job.exports.keys().filter(|i| remaining.remove(i)).count();
        if picked != 0 && picked != job.exports.len() {
            return Err(stale());
        }
    }
    if args["token"] != token || !remaining.is_empty() {
        return Err(stale());
    }
    drop(copy);
    let lock = WriteLock::begin(live, "inbox_batch").map_err(database_error)?;
    if revision(&lock, profile)?.1 != version {
        return Err(stale());
    }
    let mut receipt = Vec::new();
    let mut totals = [0u64; 3];
    for (job, range) in jobs {
        if !job.exports.keys().any(|i| selected.contains(i)) {
            continue;
        }
        let effects = job.run(&lock, &workspace).map_err(|_| stale())?;
        if effects.len() != range.len() {
            return Err(stale());
        }
        for ((mut effect, batch), expected) in effects.into_iter().zip(&items[range]) {
            if *expected != effect {
                return Err(stale());
            }
            for (total, key) in totals.iter_mut().zip(["imported", "updated", "skipped"]) {
                *total += effect[key].as_u64().ok_or_else(stale)?;
            }
            effect["batch_id"] = batch;
            receipt.push(effect);
        }
    }
    let result = from_json(
        &json!({"items":receipt,"imported":totals[0],"updated":totals[1],"skipped":totals[2]}),
    )
    .map_err(|_| invalid())?;
    lock.commit().map_err(database_error)?;
    Ok(result)
}
