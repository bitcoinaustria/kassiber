//! Move the active book into a new, independently encrypted catalog entry.
//! Never clone the database: even a subsequently deleted page can disclose another book.
mod files;
use super::*;
use kassiber_store::{optional as groups, Book, OpenOptions};
use sha2::{Digest, Sha256};
use std::fs;

pub(super) type Query = (&'static str, String);
const DIRECT: &str = "
    balance_checkpoints book_network_bindings book_reset_parked_rows book_reset_transactions
    btcpay_account_routes btcpay_store_sync_states chain_analysis_cases chain_analysis_datasets
    chain_analysis_labels chain_analysis_observations chain_analysis_reference_assertions
    chain_analysis_watch_inbox chain_observer_instances
    custody_ai_assistance_audits custody_authored_migration_issues
    custody_component_transaction_memberships filed_report_snapshots
    custody_filed_report_impacts custody_filed_report_impact_resolutions
    filed_report_chain_captures filed_report_chain_dependencies filed_report_chain_impacts
    journal_account_holdings journal_custody_decisions journal_custody_economic_relations
    journal_custody_gap_inputs journal_custody_reconciliations journal_entries
    journal_quantity_balances journal_quantity_issues journal_quantity_postings
    journal_quarantines journal_tax_summary journal_wallet_holdings
    lightning_node_syncs lightning_node_records review_workflow_receipts
    source_funds_cases wallet_utxo_refreshes wallet_utxos";
const INDIRECT: &[(&str, &str, &str)] = &[
    (
        "chain_analysis_dataset_claims",
        "dataset_id",
        "chain_analysis_datasets",
    ),
    (
        "chain_analysis_label_history",
        "label_id",
        "chain_analysis_labels",
    ),
    (
        "chain_observer_coverage",
        "observer_id",
        "chain_observer_instances",
    ),
    (
        "chain_observer_values",
        "observer_id",
        "chain_observer_instances",
    ),
    (
        "filed_report_chain_resolutions",
        "impact_id",
        "filed_report_chain_impacts",
    ),
];
const OPTIONS: &[(&str, &[&str])] = &[
    (groups::ASSISTANT_FILES, &["assistant_files"]),
    (groups::LOAN_REPAYMENTS, &["loan_repayments"]),
    (
        groups::MANAGED_EVIDENCE,
        &["attachment_contents", "parked_attachment_contents"],
    ),
    (
        groups::IMPORT_EVIDENCE,
        &[
            "import_originals",
            "import_sources",
            "import_evidence_links",
        ],
    ),
    (
        groups::IMPORT_HISTORY,
        &["import_history", "import_history_changes"],
    ),
    (groups::BITCOIN_ACCOUNTS, &["bitcoin_account_memberships"]),
    (groups::BITCOIN_SIGNERS, &["bitcoin_signer_events"]),
    (groups::PROVIDER_TRADE_HOLDS, &["provider_trade_holds"]),
    (groups::SHARED_ANSWERS, &["shared_transaction_answers"]),
    (groups::MERCHANT_EVIDENCE, &["merchant_evidence_records"]),
    (groups::BTCPAY_COINS, &["btcpay_coin_reads", "btcpay_coins"]),
    (
        groups::BANK_STATEMENTS,
        &[
            "bank_statement_imports",
            "bank_statement_lines",
            "bank_statement_line_decisions",
        ],
    ),
];
const BOOK_KEYS: &str = "key IN ('tax.calendar.profile.'||?1,'tax.rate_age.profile.'||?1,
    'tax.history.profile.'||?1,'tax.variants.profile.'||?1,'tax_country.ch.ks36:'||?1,
    'import.table_match.profile.'||?1,'import.holds.profile.'||?1)
    OR key GLOB ('loan.name.'||hex(?1)||'.*')";
/// Checked last (`refuse_chats`): the only blocker the user can clear at once.
const CHATS: &str = "ai_chat_sessions";
const BLOCKED: &[(&str, &str)] = &[
    (CHATS, "move_chats"),
    ("book_reset_parked_rows", "move_busy"),
    ("chain_analysis_acquisition_grants", "move_grants"),
    // Watches are database-bound. Filed report notices share their inbox
    // but have no watch_id and must follow the report.
    ("chain_analysis_watches", "move_watches"),
    ("custody_component_purge_authorizations", "move_busy"),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn stale() -> AppError {
    AppError::new("stale_context", "Review the book again before moving it.")
}
fn invalid() -> AppError {
    AppError::new(
        "move_verification",
        "Book verification failed. The original book was not removed.",
    )
}
fn io(_: std::io::Error) -> AppError {
    AppError::new("move_io", "The new set could not be saved.")
}

pub(super) fn queries(db: &Connection) -> Result<Vec<Query>> {
    let mut list: Vec<Query> = networks::partition::scopes::SCOPES
        .iter()
        .filter(|(name, _)| *name != "workspaces")
        .map(|&(name, sql)| (name, sql.to_owned()))
        .collect();
    let direct = |t| (t, format!("SELECT * FROM {t} WHERE profile_id=?"));
    list.extend(DIRECT.split_whitespace().map(direct));
    for &(table, key, parent) in INDIRECT {
        list.push((
            table,
            format!(
                "SELECT * FROM {table} WHERE {key} IN (SELECT id FROM {parent} WHERE profile_id=?)"
            ),
        ));
    }
    for &(group, tables) in OPTIONS {
        if groups::present(db, group).map_err(storage_error)? {
            list.extend(tables.iter().copied().map(direct));
            if group == groups::MERCHANT_EVIDENCE {
                list.push(("merchant_evidence_links","SELECT * FROM merchant_evidence_links WHERE record_id IN (SELECT id FROM merchant_evidence_records WHERE profile_id=?)".into()));
            }
        }
    }
    list.push((
        "settings",
        format!("SELECT * FROM settings WHERE {BOOK_KEYS}"),
    ));
    Ok(list)
}

/// Avoid revealing that a sibling used an optional feature through the
/// presence of its tables. Keep an entire group if this book has any rows.
fn selected_queries(db: &Connection, id: &str, all: &[Query]) -> Result<Vec<Query>> {
    let mut list = all.to_vec();
    for &(group, tables) in OPTIONS {
        let belongs = |name: &str| {
            tables.contains(&name)
                || (group == groups::MERCHANT_EVIDENCE && name == "merchant_evidence_links")
        };
        let mut used = false;
        for (name, sql) in &list {
            if belongs(name)
                && db
                    .query_row(&format!("SELECT EXISTS({sql})"), [id], |r| {
                        r.get::<_, bool>(0)
                    })
                    .map_err(sql_error)?
            {
                used = true;
                break;
            }
        }
        if !used {
            list.retain(|(name, _)| !belongs(name));
        }
    }
    Ok(list)
}

fn check(db: &Connection) -> Result<()> {
    let valid: bool = db
        .query_row(
            "SELECT (SELECT foreign_keys FROM pragma_foreign_keys)=1
        AND NOT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
            [],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    if !valid {
        return Err(invalid());
    }
    Ok(())
}

fn write_bytes(hash: &mut Sha256, data: &[u8]) {
    hash.update((data.len() as u64).to_le_bytes());
    hash.update(data);
}

/// Stream one row at a time, retaining SQLite types, nulls and binary observer data.
/// Compare the full column set, including columns added by older migrations.
fn transfer(
    db: &Connection,
    id: &str,
    list: &[Query],
    target: Option<&Connection>,
) -> Result<String> {
    let mut hash = Sha256::new();
    for (table, sql) in list {
        write_bytes(&mut hash, table.as_bytes());
        let meta = rows(
            db,
            "SELECT name,pk FROM pragma_table_info(?) ORDER BY name",
            [table],
        )?;
        let mut keys = vec![];
        let mut cols = vec![];
        for m in meta {
            let name = format!("\"{}\"", text(&m, "name").replace('"', "\"\""));
            if text(&m, "pk") != "0" {
                keys.push(name.clone());
            }
            write_bytes(&mut hash, name.as_bytes());
            cols.push(name);
        }
        if keys.is_empty() {
            return Err(invalid());
        }
        let names = cols.join(",");
        // Duplicate review uses append order to find the last exclusion,
        // even when timestamps tie. Keep the scope from the shared query.
        // Copy the order only, never the source book's row numbers.
        let select = if *table == "transaction_edit_events" {
            format!(
                "SELECT {names} FROM transaction_edit_events
                 WHERE id IN (SELECT id FROM ({sql})) ORDER BY rowid"
            )
        } else {
            format!("SELECT {names} FROM ({sql}) ORDER BY {}", keys.join(","))
        };
        let mut read = db.prepare(&select).map_err(sql_error)?;
        let insert = format!(
            "INSERT INTO {table} ({names}) VALUES ({})",
            vec!["?"; cols.len()].join(",")
        );
        let mut writer = target
            .map(|t| t.prepare(&insert))
            .transpose()
            .map_err(sql_error)?;
        let mut stream = read.query([id]).map_err(sql_error)?;
        while let Some(row) = stream.next().map_err(sql_error)? {
            hash.update([1]);
            let mut values = Vec::with_capacity(cols.len());
            for (i, column) in cols.iter().enumerate() {
                if writer.is_some() && *table == "wallets" && column == "\"config_json\"" {
                    let config = moved_config(
                        row.get_ref(i)
                            .map_err(sql_error)?
                            .as_str()
                            .map_err(|_| invalid())?,
                    )?;
                    hash.update([3]);
                    write_bytes(&mut hash, config.as_bytes());
                    values.push(rusqlite::types::Value::Text(config));
                    continue;
                }
                let v = row.get_ref(i).map_err(sql_error)?;
                match v {
                    ValueRef::Null => hash.update([0]),
                    ValueRef::Integer(n) => {
                        hash.update([1]);
                        hash.update(n.to_le_bytes());
                    }
                    ValueRef::Real(n) => {
                        hash.update([2]);
                        hash.update(n.to_bits().to_le_bytes());
                    }
                    ValueRef::Text(s) => {
                        hash.update([3]);
                        write_bytes(&mut hash, s);
                    }
                    ValueRef::Blob(b) => {
                        hash.update([4]);
                        write_bytes(&mut hash, b);
                    }
                }
                if writer.is_some() {
                    values.push(row.get::<_, rusqlite::types::Value>(i).map_err(sql_error)?);
                }
            }
            if let Some(w) = &mut writer {
                w.execute(rusqlite::params_from_iter(values))
                    .map_err(sql_error)?;
            }
        }
        hash.update([0]);
    }
    Ok(hex(&hash.finalize()))
}

fn validate(db: &Connection, id: &str) -> Result<()> {
    sensitive::require_no_legacy(db, &[id.to_owned()], "moving the book")?;
    for (table, code) in BLOCKED.iter().filter(|(table, _)| *table != CHATS) {
        if db
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE profile_id=?)"),
                [id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql_error)?
        {
            return Err(AppError::new(
                *code,
                "This book has records that cannot be safely moved.",
            ));
        }
    }
    if db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM chain_analysis_watch_inbox
                           WHERE profile_id=? AND watch_id IS NOT NULL)",
            [id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(sql_error)?
    {
        return Err(AppError::new(
            "move_watches",
            "The book has database-bound watch notices.",
        ));
    }
    for wallet in rows(
        db,
        "SELECT config_json FROM wallets WHERE profile_id=?",
        [id],
    )? {
        moved_config(&text(&wallet, "config_json"))?;
    }
    check(db)
}

fn refuse_chats(db: &Connection, id: &str) -> Result<()> {
    let saved = db
        .query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {CHATS} WHERE profile_id=?)"),
            [id],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql_error)?;
    if saved {
        return Err(AppError::new(
            "move_chats",
            "Saved chats can quote other books and do not move.",
        ));
    }
    Ok(())
}

/// Rebuild the destination config from known public keys. A backend name is
/// local to its set and must never select a same-named server in the new set.
fn moved_config(raw: &str) -> Result<String> {
    let refused = || {
        AppError::new(
            "move_config",
            "A connection needs settings that cannot be transferred safely.",
        )
    };
    let mut config = kassiber_pytext::loads(raw).map_err(|_| invalid())?;
    // Never carry filesystem routing or a previous provider's response
    // (older sync records could include free-form provider error messages).
    let Value::Dict(fields) = &mut config else {
        return Err(invalid());
    };
    fields.retain(|(key, _)| match key {
        kassiber_pyjson::Key::Str(name) => !matches!(
            name.as_str(),
            Some("source_file" | "source_companion_file" | "exchange_sync")
        ),
        _ => true,
    });
    if fields.iter().any(|(key, v)| match v {
        // A wallet's other keys; `public_wallet_config` checks each one.
        Value::List(_) if *key == kassiber_pyjson::Key::from("more_keys") => false,
        Value::Dict(_) => true,
        Value::List(items) => items.iter().any(|v| !matches!(v, Value::Str(_))),
        _ => false,
    }) {
        return Err(refused());
    }
    let field_count = fields.len();
    let mut public = networks::partition::public_wallet_config(&config)?;
    for key in [
        "last_synced_at",
        "birthday",
        "source_format",
        "source_timezone",
        "asset_scope",
        "exchange_platform_binding",
    ] {
        if let Some(value) = get(&config, key) {
            if !matches!(value, Value::Str(_) | Value::Null) {
                return Err(refused());
            }
            replace(&mut public, key, value.clone());
        }
    }
    // The formats of imported histories; lists hold only text here.
    if let Some(value) = get(&config, "histories") {
        replace(&mut public, "histories", value.clone());
    }
    if let Some(value) = get(&config, "source_amount_includes_fee") {
        if !matches!(value, Value::Bool(_)) {
            return Err(refused());
        }
        replace(&mut public, "source_amount_includes_fee", value.clone());
    }
    if let Some(value) = get(&config, "ownership_scan_to_index") {
        if !matches!(value, Value::Int(_)) {
            return Err(refused());
        }
        replace(&mut public, "ownership_scan_to_index", value.clone());
    }
    let backend = get(&config, "backend");
    let Value::Dict(allowed) = &public else {
        return Err(invalid());
    };
    // Unknown keys and private descriptor material must not be silently lost.
    if field_count != allowed.len() + usize::from(backend.is_some())
        || !matches!(backend, None | Some(Value::Str(_) | Value::Null))
    {
        return Err(refused());
    }
    kassiber_pyjson::dumps(&public, &Default::default()).map_err(|_| invalid())
}

fn other_books(db: &Connection, id: &str, list: &[Query]) -> Result<Vec<(String, String)>> {
    rows(db, "SELECT id FROM profiles WHERE id<>? ORDER BY id", [id])?
        .iter()
        .map(|p| {
            let key = text(p, "id");
            Ok((key.clone(), transfer(db, &key, list, None)?))
        })
        .collect()
}

fn secret(args: &Value) -> Result<&str> {
    if let Some(Value::Str(pass)) = get(args, "new_passphrase_secret") {
        if let Some(pass) = pass
            .as_str()
            .filter(|p| p.chars().count() >= 12 && !p.contains('\0') && !p.trim().is_empty())
        {
            return Ok(pass);
        }
    }
    Err(AppError::new(
        "invalid_passphrase",
        "Choose a passphrase of at least 12 characters.",
    ))
}

fn scope(db: &Connection, args: &Value) -> Result<(String, String, String)> {
    let current = context::snapshot(db)?;
    let expected = get(args, "expected_scope").ok_or_else(stale)?;
    let id = text(&current, "profile_id");
    let ws = text(&current, "workspace_id");
    if id.is_empty()
        || ws.is_empty()
        || get(expected, "workspace_id") != Some(&s(ws.as_str()))
        || get(expected, "profile_id") != Some(&s(id.as_str()))
    {
        return Err(stale());
    }
    Ok((id, ws, text(&current, "profile_label")))
}

fn destination(ctx: &Context, name: &str) -> Result<ProjectEntry> {
    let id = kassiber_paths::sanitize_project_id(name).map_err(storage_error)?;
    let parent = ctx
        .default_state_root()
        .map_err(storage_error)?
        .join("projects");
    let path = parent.join(&id);
    if path.try_exists().map_err(io)?
        || read(ctx)?
            .projects
            .iter()
            .any(|e| e.id == id || e.name.to_lowercase() == name.to_lowercase() || e.path == path)
    {
        return Err(AppError::new(
            "project_exists",
            "Choose a distinct name for the new book set.",
        ));
    }
    Ok(ProjectEntry {
        id,
        path,
        name: name.to_owned(),
        encrypted: true,
        last_opened_at: None,
    })
}

fn reopen(root: &Path, pass: &str, identity: &str) -> Result<Book> {
    Book::open(
        root,
        OpenOptions {
            passphrase: Some(pass),
            expected_database_identity: Some(identity),
            expected_project: None,
        },
    )
    .map_err(|_| invalid())
}

fn verify(target: &Book, id: &str, list: &[Query], digest: &str) -> Result<()> {
    let db = target.connection();
    check(db)?;
    let result: String = db
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(sql_error)?;
    let isolated: bool = db
        .query_row(
            "SELECT (SELECT COUNT(*) FROM profiles)=1 AND (SELECT COUNT(*) FROM workspaces)=1
        AND NOT EXISTS(SELECT 1 FROM backends) AND NOT EXISTS(SELECT 1 FROM ai_providers)
        AND NOT EXISTS(SELECT 1 FROM ai_chat_sessions)",
            [],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    if !target.encrypted()
        || result != "ok"
        || !isolated
        || text(&context::snapshot(db)?, "profile_id") != id
        || transfer(db, id, list, None)? != digest
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn remove_original(
    db: &Connection,
    id: &str,
    ws: &str,
    list: &[Query],
    next: &Value,
) -> Result<()> {
    // Probe the cascade inside the uncommitted transaction. A cross-book link,
    // a trigger affecting another profile, or an unexpected orphan rolls it back.
    let before = other_books(db, id, list)?;
    let secure: i64 = db
        .query_row("PRAGMA secure_delete", [], |r| r.get(0))
        .map_err(sql_error)?;
    db.execute_batch("PRAGMA secure_delete=ON")
        .map_err(sql_error)?;
    let removal = (|| -> Result<()> {
        set_setting(db, "context_workspace", &text(next, "workspace_id"))?;
        set_setting(db, "context_profile", &text(next, "id"))?;
        db.execute(
            &format!(
                "DELETE FROM settings WHERE {BOOK_KEYS}
                OR key IN ('freshness.policy.profile.'||?1,
                           'ai.auto_sync_before_report_reads.profile.'||?1)"
            ),
            [id],
        )
        .map_err(sql_error)?;
        if db
            .execute(
                "DELETE FROM profiles WHERE id=? AND workspace_id=?",
                [id, ws],
            )
            .map_err(sql_error)?
            != 1
        {
            return Err(invalid());
        }
        Ok(())
    })();
    db.pragma_update(None, "secure_delete", secure)
        .map_err(sql_error)?;
    removal?;
    check(db)?;
    if other_books(db, id, list)? != before {
        return Err(invalid());
    }

    Ok(())
}

pub fn execute(
    conn: &Connection,
    ctx: &Context,
    root: &Path,
    args: &Value,
    apply: bool,
) -> Result<Value> {
    // Hold the source lock through verification, publication and the last deletion.
    if !conn.is_autocommit() {
        return Err(invalid());
    }
    let tx = kassiber_store::write_transaction(conn).map_err(sql_error)?;
    let db = &*tx;
    let (id, ws, label) = scope(db, args)?;
    let catalog = read(ctx)?;
    if !catalog.projects.iter().any(|e| e.path.join("data") == root) {
        return Err(AppError::new(
            "move_unmanaged",
            "Open a managed set to move a book.",
        ));
    }
    let next = rows(
        db,
        "SELECT id,workspace_id FROM profiles WHERE id<>?
         ORDER BY workspace_id=? DESC,created_at,id LIMIT 1",
        [&id, &ws],
    )?
    .pop()
    .ok_or_else(|| AppError::new("move_last", "This is the only book in the set."))?;
    validate(db, &id)?;
    let all = queries(db)?;
    let list = selected_queries(db, &id, &all)?;
    let source = root.parent().ok_or_else(invalid)?;
    let files = files::Files::inventory(db, &id)?;
    files.verify(source)?;
    // Last of all: the user can let the chats go, which must not turn out to
    // be for nothing.
    refuse_chats(db, &id)?;
    let digest = transfer(db, &id, &list, None)?;
    let instance = setting(db, "database_instance_id")?.ok_or_else(invalid)?;
    let revision = hex(&Sha256::digest(format!(
        "{instance}:{digest}:{}",
        text(&next, "id")
    )));
    if !apply {
        let counts = one(
            db,
            "SELECT (SELECT count(*) FROM wallets WHERE profile_id=?1) wallets,
                    (SELECT count(*) FROM transactions WHERE profile_id=?1) transactions,
                    (SELECT count(*) FROM attachments WHERE profile_id=?1) attachments",
            [&id],
        )?;
        return Ok(dict([
            ("revision", s(revision)),
            ("label", s(label)),
            ("counts", counts),
            ("files", Value::Int((files.count() as i64).into())),
        ]));
    }
    if get(args, "revision") != Some(&s(revision))
        || get(args, "confirm_profile") != Some(&s(label.as_str()))
        || get(args, "confirm") != Some(&s("MOVE"))
    {
        return Err(stale());
    }
    let name = profile_desktop::required(args, "name", "Set name required.", "Choose a new name.")?;
    let pass = secret(args)?;
    let entry = destination(ctx, &name)?;
    let parent = entry.path.parent().ok_or_else(invalid)?;
    let stage = tempfile::Builder::new()
        .prefix(".move-")
        .tempdir_in(parent)
        .map_err(io)?;
    for folder in ["config", "exports", "attachments"] {
        fs::create_dir(stage.path().join(folder)).map_err(io)?;
    }
    files.copy(source, stage.path())?;
    let data = stage.path().join("data");
    let target = Book::create(&data, Some(pass)).map_err(storage_error)?;
    let identity = target.instance_id().to_owned();
    let dest = kassiber_store::write_transaction(target.connection()).map_err(sql_error)?;
    dest.execute_batch("PRAGMA defer_foreign_keys=ON")
        .map_err(sql_error)?;
    for &(group, tables) in OPTIONS {
        if list.iter().any(|(t, _)| tables.contains(t)) {
            groups::ensure(&dest, group).map_err(storage_error)?;
        }
    }
    let testnet4: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM book_network_bindings
                       WHERE profile_id=? AND environment='testnet4')",
            [&id],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    if testnet4 {
        kassiber_store::network_bindings::ensure_testnet4(&dest).map_err(storage_error)?;
    }
    dest.execute(
        "INSERT INTO workspaces(id,label,created_at) VALUES(?1,?2,datetime('now'))",
        [&ws, &name],
    )
    .map_err(sql_error)?;
    set_setting(&dest, "context_workspace", &ws)?;
    set_setting(&dest, "context_profile", &id)?;
    set_setting(&dest, "backend_bootstrap_mode", "manual")?;
    // The reviewed revision above binds all original bytes, including the
    // backend choice. Verify both reopens against the projected bytes written.
    let digest = transfer(db, &id, &list, Some(&dest))?;
    // Audits stay behind; this one must keep older builds out here too.
    kassiber_store::semantics::mark_wallet_keys(&dest, &id).map_err(sql_error)?;
    kassiber_store::semantics::mark_unclassified_movements(&dest, &id).map_err(sql_error)?;
    dest.commit().map_err(sql_error)?;
    target.close().map_err(|_| invalid())?;
    let target = reopen(&data, pass, &identity)?;
    verify(&target, &id, &list, &digest)?;
    target.close().map_err(|_| invalid())?;

    remove_original(db, &id, &ws, &all, &next)?;

    // Publish before committing removal. An interruption can leave two copies,
    // never a committed deletion pointing at a temporary directory.
    if destination(ctx, &name)?.path != entry.path {
        return Err(stale());
    }
    kassiber_paths::durable::rename_noreplace(stage.path(), &entry.path).map_err(io)?;
    let _ = stage.keep();
    let published = (|| -> Result<()> {
        let target = reopen(&entry.path.join("data"), pass, &identity)?;
        verify(&target, &id, &list, &digest)?;
        target.close().map_err(|_| invalid())?;
        files.verify(&entry.path)?;
        kassiber_store::layout::sync_new_project(
            &entry.path,
            if files.count() > 0 { Some(&id) } else { None },
        )
        .map_err(storage_error)?;
        let mut latest = read(ctx)?;
        if latest
            .projects
            .iter()
            .any(|e| e.id == entry.id || e.path == entry.path)
        {
            return Err(stale());
        }
        latest.projects.push(entry.clone());
        write(ctx, &latest)?;
        tx.commit().map_err(sql_error)
    })();
    published.map_err(|_| {
        AppError::new(
            "move_interrupted",
            "Check both sets before retrying. The new copy may already exist.",
        )
    })?;
    let cleanup = files.cleanup(source).is_err();
    Ok(dict([
        ("cleanup_required", Value::Bool(cleanup)),
        ("moved", Value::Bool(true)),
        ("project_id", s(entry.id)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_paths::Platform;

    fn fixture() -> (tempfile::TempDir, Context, Book, PathBuf) {
        fixture_with(None)
    }
    fn fixture_with(pass: Option<&str>) -> (tempfile::TempDir, Context, Book, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let ctx = Context {
            platform: Platform::Linux,
            home: home.path().to_owned(),
            environ: Default::default(),
        };
        let root = create_for_desktop(&ctx, "Source", None, true, None)
            .unwrap()
            .path
            .join("data");
        let book = Book::create(&root, pass).unwrap();
        let db = book.connection();
        db.execute_batch("INSERT INTO workspaces VALUES('w','Confidential group','2026');
            INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('a','w','One','2026'),('b','w','Private sibling','2026');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
            ('wa','w','a','Public','address','{\"addresses\":[\"example\"]}','2026'),('wb','w','b','Private wallet','address','{}','2026');
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,created_at)
            VALUES('ta','w','a','wa','fa','2026','in','BTC',123456789,'2026'),('tb','w','b','wb','fb','2026','in','BTC',888,'2026');
            INSERT INTO tags VALUES('tag','w','a','code','Selected','2026');
            INSERT INTO transaction_tags VALUES('ta','tag');
            INSERT INTO settings VALUES ('context_workspace','w'),('context_profile','a'),('tax.rate_age.profile.a','45'),('tax.rate_age.profile.b','75'),('private-token','other secret');").unwrap();
        (home, ctx, book, root)
    }
    const PASS: &str = "fixture passphrase";
    fn request() -> Value {
        dict([
            (
                "expected_scope",
                dict([("profile_id", s("a")), ("workspace_id", s("w"))]),
            ),
            ("confirm", s("MOVE")),
            ("confirm_profile", s("One")),
            ("name", s("Destination")),
            ("new_passphrase_secret", s(PASS)),
        ])
    }
    fn plan(db: &Connection, ctx: &Context, root: &Path) -> Value {
        let mut args = request();
        let plan = execute(db, ctx, root, &args, false).unwrap();
        replace(
            &mut args,
            "revision",
            get(&plan, "revision").unwrap().clone(),
        );
        args
    }
    #[test]
    fn all_tables_have_a_move_policy() {
        let (_home, _, book, _) = fixture();
        let db = book.connection();
        for &(group, _) in OPTIONS {
            groups::ensure(db, group).unwrap();
        }
        let list = queries(db).unwrap();
        let excluded="workspaces ai_chat_messages ai_provider_checks ai_provider_secret_refs ai_providers backends chain_analysis_reference_blocks freshness_jobs freshness_source_states rates_cache rates_checked_minutes schema_migration_audits transaction_graph_cache";
        for table in kassiber_store::table_names() {
            assert!(
                list.iter().any(|(t, _)| *t == table)
                    || table.starts_with("chain_index_")
                    || BLOCKED.iter().any(|(t, _)| *t == table)
                    || excluded.split_whitespace().any(|t| t == table),
                "Missing policy for {table}"
            );
        }
        // A table a book gets only on first use is just as lost if forgotten.
        let optional: serde_json::Value =
            serde_json::from_str(include_str!("../../../store/fixtures/optional-schema.json"))
                .unwrap();
        for object in optional
            .as_object()
            .unwrap()
            .values()
            .filter_map(|group| group.as_array())
            .flatten()
            .filter(|object| object[0] == "table")
        {
            let table = object[1].as_str().unwrap();
            assert!(
                list.iter().any(|(t, _)| *t == table),
                "Missing policy for optional {table}"
            );
        }
    }

    #[test]
    fn signer_names_and_checks_move_with_their_book_only() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        groups::ensure(db, groups::BITCOIN_SIGNERS).unwrap();
        db.execute_batch(
            "INSERT INTO bitcoin_signer_events(id,profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
            VALUES(1,'a','wa','rule','names',NULL,NULL,'{\"c7d82f40\":\"Alice\"}','2026'),
            (2,'b','wb','rule','names',NULL,NULL,'{\"c7d82f40\":\"Sibling\"}','2026'),
            (3,'a','wa','rule','witness','proof','tx','{\"c7d82f40\":\"Alice\"}','2026');",
        )
        .unwrap();
        let saved = |db: &Connection, profile: &str| {
            rows(
                db,
                "SELECT * FROM bitcoin_signer_events WHERE profile_id=? ORDER BY id",
                [profile],
            )
            .unwrap()
        };
        let expected = saved(db, "a");
        assert_eq!(expected.len(), 2);
        let args = plan(db, &ctx, &root);
        execute(db, &ctx, &root, &args, true).unwrap();
        assert!(saved(db, "a").is_empty());
        assert_eq!(saved(db, "b").len(), 1);
        let target = get_project(&ctx, "destination").unwrap().path.join("data");
        let other = Book::open(
            &target,
            OpenOptions {
                passphrase: Some(PASS),
                expected_database_identity: None,
                expected_project: None,
            },
        )
        .unwrap();
        assert_eq!(saved(other.connection(), "a"), expected);
        assert!(saved(other.connection(), "b").is_empty());
    }

    #[test]
    fn btcpay_coins_move_with_their_book_only() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        groups::ensure(db, groups::BTCPAY_COINS).unwrap();
        for (profile, wallet) in [("a", "wa"), ("b", "wb")] {
            db.execute(
                "INSERT INTO btcpay_coin_reads(wallet_id,workspace_id,profile_id,backend_name,store_id,payment_method_id,attempted_at,read_at)
                 SELECT ?2,workspace_id,?1,'shop','store','BTC-CHAIN','2026','2026' FROM wallets WHERE id=?2",
                [profile, wallet],
            )
            .unwrap();
            db.execute(
                "INSERT INTO btcpay_coins(wallet_id,profile_id,txid,vout,asset,amount_msat,confirmations) VALUES(?2,?1,'tx',0,'BTC',1000,1)",
                [profile, wallet],
            )
            .unwrap();
        }
        let saved = |db: &Connection, profile: &str| {
            ["btcpay_coin_reads", "btcpay_coins"].map(|table| {
                let sql = format!("SELECT * FROM {table} WHERE profile_id=?");
                rows(db, &sql, [profile]).unwrap()
            })
        };
        let expected = saved(db, "a");
        assert!(expected.iter().all(|rows| rows.len() == 1));
        let args = plan(db, &ctx, &root);
        execute(db, &ctx, &root, &args, true).unwrap();
        assert!(saved(db, "a").iter().all(Vec::is_empty));
        assert!(saved(db, "b").iter().all(|rows| rows.len() == 1));
        let target = get_project(&ctx, "destination").unwrap().path.join("data");
        let options = OpenOptions {
            passphrase: Some(PASS),
            expected_database_identity: None,
            expected_project: None,
        };
        let other = Book::open(&target, options).unwrap();
        assert_eq!(saved(other.connection(), "a"), expected);
        assert!(saved(other.connection(), "b").iter().all(Vec::is_empty));
    }

    #[test]
    fn sync_metadata_never_allows_nested_credentials_or_private_material() {
        for raw in [
            r#"{"last_synced_at":"2026","backend":{"token":"secret"}}"#,
            r#"{"source_format":{"password":"secret"}}"#,
            r#"{"addresses":[{"secret":"value"}]}"#,
            r#"{"last_synced_at":"2026","xpub":"xprvFakeMaterial"}"#,
            r#"{"backend":"local","unknown":"other"}"#,
        ] {
            assert_eq!(moved_config(raw).unwrap_err().code, "move_config");
        }
    }

    #[test]
    fn file_and_exchange_history_moves_without_local_paths_or_provider_responses() {
        let raw = r#"{"source_file":"/private/path","source_companion_file":"/private/other","source_format":"csv","source_timezone":"UTC","source_amount_includes_fee":false,"exchange_sync":{"error":{"message":"private response"}},"backend":"old","last_synced_at":"2026"}"#;
        let copy = kassiber_pytext::loads(&moved_config(raw).unwrap()).unwrap();
        for key in [
            "source_file",
            "source_companion_file",
            "exchange_sync",
            "backend",
        ] {
            assert!(get(&copy, key).is_none());
        }
        assert_eq!(text(&copy, "source_format"), "csv");
        assert_eq!(text(&copy, "source_timezone"), "UTC");
        assert_eq!(
            get(&copy, "source_amount_includes_fee"),
            Some(&Value::Bool(false))
        );
        assert_eq!(text(&copy, "last_synced_at"), "2026");
        assert_eq!(
            moved_config(r#"{"blinding_key":"private"}"#)
                .unwrap_err()
                .code,
            "move_config"
        );
    }

    #[test]
    fn a_filed_report_notice_without_a_watch_follows_its_book() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        db.execute_batch("INSERT INTO filed_report_snapshots
            (id,workspace_id,profile_id,report_kind,report_state,period_start_year,period_end_year,content_sha256,created_at)
            VALUES('report','w','a','income','filed',2025,2025,hex(zeroblob(32)),'now');
            INSERT INTO chain_analysis_watch_inbox(id,watch_id,profile_id,sequence,code,observation_json,created_at)
            VALUES('notice',NULL,'a',0,'changed','{}','now');
            INSERT INTO filed_report_chain_impacts(id,snapshot_id,profile_id,transaction_id,inbox_id,created_at)
            VALUES('impact','report','a','ta','notice','now');").unwrap();
        let args = plan(db, &ctx, &root);
        execute(db, &ctx, &root, &args, true).unwrap();
        let count = |db: &Connection| {
            db.query_row("SELECT count(*) FROM filed_report_chain_impacts i
            JOIN chain_analysis_watch_inbox n ON i.inbox_id=n.id WHERE n.id='notice' AND n.watch_id IS NULL",
            [], |r| r.get::<_,i64>(0)).unwrap()
        };
        assert_eq!(count(db), 0);
        let data = get_project(&ctx, "destination").unwrap().path.join("data");
        let moved = Book::open(
            &data,
            OpenOptions {
                passphrase: Some(PASS),
                expected_database_identity: None,
                expected_project: None,
            },
        )
        .unwrap();
        assert_eq!(count(moved.connection()), 1);
    }

    #[test]
    fn database_bound_watches_block_both_planning_and_removal() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        let args = plan(db, &ctx, &root);
        db.execute("INSERT INTO chain_analysis_watches(id,profile_id,book_id,domain_json,definition_json,baseline_json,checkpoint,checked_at,created_at)
            VALUES('watch','a','database','{}','{}','{}','fixed','fixed','fixed')", []).unwrap();
        for apply in [false, true] {
            assert_eq!(
                execute(db, &ctx, &root, &args, apply).unwrap_err().code,
                "move_watches"
            );
        }
        assert!(get_project(&ctx, "destination").is_err());
        assert_eq!(rows(db, "SELECT * FROM profiles", []).unwrap().len(), 2);
    }

    #[test]
    fn chats_credentials_and_changed_scope_prevent_removal() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        let args = plan(db, &ctx, &root);
        set_setting(db, "context_profile", "b").unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "stale_context"
        );
        set_setting(db, "context_profile", "a").unwrap();
        db.execute("INSERT INTO ai_chat_sessions(id,workspace_id,profile_id,title,created_at,updated_at) VALUES('chat','w','a','private','2026','2026')",[]).unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "move_chats"
        );
        db.execute("DELETE FROM ai_chat_sessions", []).unwrap();
        db.execute(
            "UPDATE wallets SET config_json=? WHERE id='wa'",
            [r#"{"token":"private"}"#],
        )
        .unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "move_config"
        );
        assert_eq!(rows(db, "SELECT * FROM profiles", []).unwrap().len(), 2);
        assert!(get_project(&ctx, "destination").is_err());
    }

    #[test]
    fn only_verified_files_follow_the_book() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        let profile = "afe08717-0906-42fb-8596-41972fa2e753".to_owned();
        let file = "bfe08717-0906-42fb-8596-41972fa2e753".to_owned();
        let rel = format!("{profile}/{file}-test.pdf");
        let project = root.parent().unwrap();
        let dir = project.join("attachments").join(&profile);
        fs::create_dir_all(&dir).unwrap();
        let source = project.join("attachments").join(&rel);
        let orphan = dir.join("unrelated");
        fs::write(&source, b"real").unwrap();
        fs::write(&orphan, b"other").unwrap();
        db.execute("INSERT INTO profiles(id,workspace_id,label,created_at) VALUES(?,'w','One file','2026')",[&profile]).unwrap();
        set_setting(db, "context_profile", &profile).unwrap();
        db.execute("INSERT INTO attachments(id,workspace_id,profile_id,attachment_type,stored_relpath,size_bytes,sha256,created_at) VALUES(?,'w',?,'file',?,4,?,'2026')",[&file,&profile,&rel,&hex(&Sha256::digest(b"real"))]).unwrap();
        let mut args = request();
        replace(
            &mut args,
            "expected_scope",
            dict([
                ("profile_id", s(profile.as_str())),
                ("workspace_id", s("w")),
            ]),
        );
        replace(&mut args, "confirm_profile", s("One file"));
        let plan = execute(db, &ctx, &root, &args, false).unwrap();
        replace(
            &mut args,
            "revision",
            get(&plan, "revision").unwrap().clone(),
        );
        fs::write(&source, b"fake").unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "move_files"
        );
        assert_eq!(text(&context::snapshot(db).unwrap(), "profile_id"), profile);
        assert!(source.exists());
        fs::write(&source, b"real").unwrap();
        let done = execute(db, &ctx, &root, &args, true).unwrap();
        assert_eq!(get(&done, "cleanup_required"), Some(&Value::Bool(false)));
        assert!(!source.exists());
        assert!(orphan.exists());
        let target = get_project(&ctx, "destination")
            .unwrap()
            .path
            .join("attachments");
        assert_eq!(fs::read(target.join(rel)).unwrap(), b"real");
        assert!(!target.join(profile).join("unrelated").exists());
    }

    #[test]
    fn only_the_reviewed_profile_is_moved() {
        let (_home, ctx, book, root) = fixture_with(Some("source passphrase"));
        groups::ensure(book.connection(), groups::BANK_STATEMENTS).unwrap();
        let db = book.connection();
        let inputs = r#"{"canton":"ZH","net_income_chf":{"2026":"55000"}}"#;
        set_setting(db, "tax_country.ch.ks36:a", inputs).unwrap();
        set_setting(db, "tax_country.ch.ks36:b", "sibling").unwrap();
        set_setting(db, "loan.name.61.31", "First").unwrap();
        set_setting(db, "loan.name.62.31", "Second").unwrap();
        // A held row was included, excluded and included again in the same
        // second. UUID order would make the middle decision look newest.
        db.execute_batch(
            "INSERT INTO transaction_edit_events
                (id,workspace_id,profile_id,transaction_id,source,reason,changed_at) VALUES
                ('1','w','a','ta','desktop','set aside','2026'),
                ('f','w','a','ta','desktop','counts again','2026'),
                ('2','w','a','ta','desktop','set aside','2026');
             INSERT INTO transaction_edit_fields(id,event_id,field,before_value,after_value) VALUES
                ('e1','1','excluded','false','true'),
                ('ef','f','excluded','true','false'),
                ('e2','2','excluded','false','true');
             UPDATE transactions SET excluded=1 WHERE id='ta';",
        )
        .unwrap();
        db.execute("UPDATE wallets SET config_json=? WHERE id='wa'", [r#"{"backend":"old server","last_synced_at":"2026-01-02","addresses":["example"],"birthday":"2025-01-01","source_format":"address","asset_scope":"bitcoin"}"#]).unwrap();
        let old = plan(db, &ctx, &root);
        db.execute("UPDATE wallets SET config_json=json_set(config_json,'$.backend','other server') WHERE id='wa'", []).unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &old, true).unwrap_err().code,
            "stale_context"
        );
        db.execute(
            "UPDATE transactions SET kind=? WHERE profile_id='a'",
            [kassiber_store::semantics::UNCLASSIFIED_MOVEMENT_KIND],
        )
        .unwrap();
        let args = plan(db, &ctx, &root);
        execute(db, &ctx, &root, &args, true).unwrap();
        assert_eq!(text(&context::snapshot(db).unwrap(), "profile_id"), "b");
        assert_eq!(rows(db, "SELECT * FROM profiles", []).unwrap().len(), 1);
        assert_eq!(
            text(&one(db, "SELECT * FROM wallets", []).unwrap(), "id"),
            "wb"
        );
        assert_eq!(setting(db, "tax.rate_age.profile.a").unwrap(), None);
        assert_eq!(setting(db, "tax_country.ch.ks36:a").unwrap(), None);
        assert_eq!(
            setting(db, "tax_country.ch.ks36:b").unwrap().as_deref(),
            Some("sibling")
        );
        let target = get_project(&ctx, "destination").unwrap().path.join("data");
        let other = Book::open(
            &target,
            OpenOptions {
                passphrase: Some(PASS),
                expected_database_identity: None,
                expected_project: None,
            },
        )
        .unwrap();
        assert!(reopen(&target, "source passphrase", other.instance_id()).is_err());
        assert_ne!(other.instance_id(), book.instance_id());
        assert!(other.encrypted());
        let copy = other.connection();
        let latest: String = copy
            .query_row(
                "SELECT e.id FROM transaction_edit_events e
                 JOIN transaction_edit_fields f ON f.event_id=e.id
                 WHERE e.transaction_id='ta' AND f.field='excluded'
                 ORDER BY e.rowid DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(latest, "2");
        // Older builds would book the held movement, so they stay out here too.
        let audits = "SELECT * FROM schema_migration_audits WHERE id='unclassified-movements-v1'";
        assert_eq!(rows(copy, audits, []).unwrap().len(), 1);
        let wallet = one(copy, "SELECT * FROM wallets", []).unwrap();
        let config = kassiber_pytext::loads(&text(&wallet, "config_json")).unwrap();
        assert!(get(&config, "backend").is_none());
        assert_eq!(text(&config, "last_synced_at"), "2026-01-02");
        assert_eq!(text(&config, "birthday"), "2025-01-01");
        assert_eq!(text(&config, "asset_scope"), "bitcoin");
        assert_eq!(text(&config, "source_format"), "address");
        assert_eq!(
            setting(copy, "tax_country.ch.ks36:a").unwrap().as_deref(),
            Some(inputs)
        );
        assert_eq!(setting(copy, "tax_country.ch.ks36:b").unwrap(), None);
        assert_eq!(
            setting(copy, "loan.name.61.31").unwrap().as_deref(),
            Some("First")
        );
        assert_eq!(setting(copy, "loan.name.62.31").unwrap(), None);
        assert_eq!(setting(db, "loan.name.61.31").unwrap(), None);
        assert_eq!(
            setting(db, "loan.name.62.31").unwrap().as_deref(),
            Some("Second")
        );
        assert!(!groups::present(copy, groups::BANK_STATEMENTS).unwrap());
        assert_eq!(
            text(&context::snapshot(copy).unwrap(), "workspace_label"),
            "Destination"
        );
        assert_eq!(
            text(&one(copy, "SELECT * FROM wallets", []).unwrap(), "id"),
            "wa"
        );
        assert_eq!(rows(copy, "SELECT * FROM wallets", []).unwrap().len(), 1);
        assert_eq!(
            setting(copy, "tax.rate_age.profile.a").unwrap().as_deref(),
            Some("45")
        );
        assert_eq!(setting(copy, "tax.rate_age.profile.b").unwrap(), None);
        assert_eq!(setting(copy, "private-token").unwrap(), None);
        assert_eq!(
            rows(copy, "SELECT * FROM transactions", []).unwrap().len(),
            1
        );
        assert_eq!(
            text(
                &one(copy, "SELECT * FROM transactions", []).unwrap(),
                "amount"
            ),
            "123456789"
        );
        assert_eq!(
            text(
                &one(copy, "SELECT * FROM transaction_tags", []).unwrap(),
                "transaction_id"
            ),
            "ta"
        );
        assert_eq!(
            text(&one(db, "SELECT * FROM transactions", []).unwrap(), "id"),
            "tb"
        );
    }
    #[test]
    fn sibling_links_roll_back_the_cascade_before_publication() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        db.execute("INSERT INTO transaction_tags VALUES('tb','tag')", [])
            .unwrap();
        let args = plan(db, &ctx, &root);
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "move_verification"
        );
        assert_eq!(
            rows(db, "SELECT * FROM transaction_tags", [])
                .unwrap()
                .len(),
            2
        );
        assert_eq!(text(&context::snapshot(db).unwrap(), "profile_id"), "a");
        assert_eq!(rows(db, "SELECT * FROM profiles", []).unwrap().len(), 2);
        assert!(!root
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("destination")
            .exists());
    }
    #[test]
    fn stale_move_or_existing_target_preserves_both_books() {
        let (_home, ctx, book, root) = fixture();
        let db = book.connection();
        let args = plan(db, &ctx, &root);
        db.execute("UPDATE wallets SET label='Changed' WHERE id='wa'", [])
            .unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "stale_context"
        );
        let args = plan(db, &ctx, &root);
        create_for_desktop(&ctx, "Destination", None, false, None).unwrap();
        assert_eq!(
            execute(db, &ctx, &root, &args, true).unwrap_err().code,
            "project_exists"
        );
        assert_eq!(rows(db, "SELECT * FROM profiles", []).unwrap().len(), 2);
    }
}
