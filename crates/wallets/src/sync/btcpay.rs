//! BTCPay wallet sync routes: wallet history (`_sync_btcpay_wallet`), the
//! payment ledger (`_sync_btcpay_payment_ledger`) and provenance enrichment
//! of a mapped wallet (`enrich_wallet_from_btcpay_provenance`). Every
//! Greenfield read runs under a grant bound to this explicit sync.
use crate::btcpay::connect::{deadline, Env};
use crate::btcpay::{bark, coins, ledger, provenance, setup};
use crate::file_import::{self, RecordImport};
use crate::freshness::execution::BarkRead;
use crate::publication::row::{field, or_text};
use kassiber_chain::btcpay::permissions::{MODIFY_STORE_SETTINGS, VIEW_WALLET};
use kassiber_chain::btcpay::{fetch, payment_methods as methods, url};
use kassiber_envelope::{dict, get, s, set, truthy, AppError};
use kassiber_net::Gate;
use kassiber_pyjson::{Key, PyStr, Value};
use kassiber_setup::backends::Config;
use kassiber_store::rusqlite::Connection;
use kassiber_transactions::commercial::ReceiptSync;
use serde_json::Value as Json;

type Result<T> = std::result::Result<T, AppError>;

pub const PAGE_SIZE: i64 = 100;
const LIGHTNING_LEDGER_REVIEW_REQUIRED: &str = "lightning_ledger_review_required";

/// What the BTCPay routes need from the open book beyond the connection.
pub struct Context<'a> {
    pub backends: &'a Config,
    pub gate: &'a Gate,
    pub version: &'a str,
    pub book_id: &'a str,
    /// `emit_sync_progress` for page reads; `None` outside freshness jobs.
    pub progress: Option<kassiber_chain::btcpay::fetch::Progress<'a>>,
    /// Ends a waiting request once the sync is cancelled.
    pub cancel: Option<&'a crate::scan::Cancellation>,
}

impl Context<'_> {
    pub(crate) fn env<'c>(&'c self, conn: &'c Connection) -> Env<'c> {
        Env {
            conn,
            backends: self.backends,
            gate: self.gate.clone(),
            version: self.version,
            book_id: self.book_id.to_owned(),
            progress: self.progress,
            cancel: self.cancel,
        }
    }
}

/// The wallet and book this route serves.
pub(crate) struct Scope<'a> {
    pub workspace_id: &'a str,
    pub profile_id: &'a str,
    pub wallet: &'a Value,
}

impl Scope<'_> {
    fn wallet_id(&self) -> String {
        or_text(field(self.wallet, "id"))
    }

    /// The grant binding: this sync, this wallet, this store.
    fn binding(&self, backend: &str, store: &str) -> Value {
        dict([
            ("wallet", s(self.wallet_id())),
            ("backend", s(backend)),
            ("store_id", s(store)),
        ])
    }
}

fn text(value: &Json) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// `resolve_backend` plus the BTCPay kind check.
fn btcpay_backend(env: &Env<'_>, name: &str, hint: &str) -> Result<(Json, String)> {
    let backend = env.backends.resolve_configured(env.conn, Some(name))?;
    let kind = provenance::backend_kind(&text(&backend["kind"]));
    if kind != "btcpay" {
        return Err(AppError::new(
            "validation",
            format!(
                "Backend '{}' has kind '{}', expected 'btcpay'",
                text(&backend["name"]),
                text(&backend["kind"])
            ),
        )
        .with_hint(hint));
    }
    Ok((backend, kind))
}

const CREATE_HINT: &str = "Create a BTCPay backend with `kassiber backends create --kind btcpay --url <server> --token-stdin` or `--token-fd FD`.";

/// `_btcpay_error_summary`.
fn error_summary(error: &AppError) -> Value {
    let missing = match &error.details {
        Some(details @ Value::Dict(_)) => get(details, "missing_permission")
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    };
    dict([
        ("status", s("unavailable")),
        ("code", s(error.code.as_str())),
        (
            "message",
            s(provenance::redact_backend_text(&error.message)),
        ),
        (
            "hint",
            s(error
                .hint
                .as_deref()
                .map(provenance::redact_backend_text)
                .unwrap_or_default()),
        ),
        ("missing_permission", missing),
    ])
}

/// `_sync_store_provenance`: a failure becomes the outcome, never the sync's.
fn store_provenance(
    env: &Env<'_>,
    scope: &Scope<'_>,
    backend: &str,
    store_id: &PyStr,
    suggest: bool,
    checkpoint: &Value,
    read: Option<&BarkRead>,
) -> Result<(Value, Value)> {
    let args = scope.binding(backend, &url::from_py(store_id));
    match provenance::sync_guarded(
        env,
        provenance::Sync {
            workspace_id: scope.workspace_id,
            profile_id: scope.profile_id,
            backend,
            store_id,
            page_size: PAGE_SIZE,
            include_payouts: true,
            suggest,
            kind: "wallets.sync",
            args: &args,
            checkpoint,
        },
        |lock| read.map_or(Ok(()), |read| read.check(lock)),
    ) {
        Ok(mut outcome) => {
            let checkpoint =
                pop(&mut outcome, "freshness_checkpoint").unwrap_or_else(|| checkpoint.clone());
            set(&mut outcome, "status", s("synced"));
            Ok((outcome, checkpoint))
        }
        Err(error) if matches!(error.code.as_str(), "internal_error" | "source_changed") => {
            Err(error)
        }
        Err(error) => {
            let mut summary = error_summary(&error);
            if !["auth_error", "not_found"].contains(&error.code.as_str()) {
                set(&mut summary, "status", s("error"));
                set(&mut summary, "retryable", Value::Bool(error.retryable));
            }
            Ok((summary, checkpoint.clone()))
        }
    }
}

fn pop(value: &mut Value, key: &str) -> Option<Value> {
    let Value::Dict(pairs) = value else {
        return None;
    };
    let index = pairs.iter().position(|(k, _)| *k == Key::from(key))?;
    Some(pairs.remove(index).1)
}

/// `fetch_btcpay_records` under this sync's grant: rows and page metadata.
/// With `coins`, the wallet's unspent outputs are read right after, under the
/// same grant; their failure is theirs alone and never the history's.
#[allow(clippy::too_many_arguments)]
fn wallet_history(
    env: &Env<'_>,
    scope: &Scope<'_>,
    backend: &Json,
    store_id: &PyStr,
    method: &str,
    page_size: i64,
    checkpoint: &Value,
    coins: Option<&mut Option<Result<Vec<coins::Coin>>>>,
) -> Result<(Vec<Value>, Value)> {
    let name = text(&backend["name"]);
    let (client, grant) = env.client(
        "wallets.sync",
        &scope.binding(&name, &url::from_py(store_id)),
        backend,
        None,
    )?;
    let reads = fetch::Reads {
        client: &client,
        consent: &grant.0,
        deadline: deadline(),
        progress: env.progress,
    };
    let history = fetch::wallet_records(reads, store_id, method, page_size, checkpoint)?;
    if let Some(coins) = coins {
        *coins = Some(
            fetch::wallet_utxos(
                reads,
                store_id,
                method,
                &page_field(&history.1, "btcpay_pagination"),
            )
            .and_then(|list| coins::parse(&list)),
        );
    }
    Ok(history)
}

pub(crate) fn receipts(
    conn: &Connection,
    scope: &Scope<'_>,
    backend: &str,
    store: &str,
    mode: ReceiptSync,
    outcome: &mut Value,
) -> Result<()> {
    let book = kassiber_transactions::Scope {
        workspace_id: scope.workspace_id,
        profile_id: scope.profile_id,
    };
    let priced = kassiber_transactions::commercial::sync_receipts(
        conn,
        &book,
        &scope.wallet_id(),
        backend,
        store,
        mode,
    )?;
    if priced > 0 {
        set(outcome, "btcpay_price_changes", Value::Int(priced.into()));
        set(outcome, "journal_invalidated", Value::Bool(true));
    }
    Ok(())
}

fn attach_provenance(outcome: &mut Value, provenance: Value) {
    if truthy(field(&provenance, "journal_invalidated")) {
        set(outcome, "journal_invalidated", Value::Bool(true));
    }
    set(outcome, "invoice_provenance", provenance);
}

fn suggestions(conn: &Connection, scope: &Scope<'_>) -> Result<Value> {
    let suggested = kassiber_transactions::commercial::execute(
        conn,
        &kassiber_transactions::Scope {
            workspace_id: scope.workspace_id,
            profile_id: scope.profile_id,
        },
        &kassiber_transactions::commercial::Command::Suggest { limit: 500 },
    )?;
    let total = match get(&suggested, "suggestions") {
        Some(Value::List(items)) => items.len(),
        _ => 0,
    };
    Ok(dict([
        (
            "created",
            get(&suggested, "created").cloned().unwrap_or(Value::Null),
        ),
        ("total", Value::Int(total.into())),
    ]))
}

fn page_field(meta: &Value, key: &str) -> Value {
    get(meta, key).cloned().unwrap_or(Value::Null)
}

/// `btcpay_meta.get(key, default)`.
fn page_field_or(meta: &Value, key: &str, default: Value) -> Value {
    get(meta, key).cloned().unwrap_or(default)
}

/// The checkpoint key saying this wallet's history was read in full once
/// because rows lacked the sync's stamp
/// (`file_import::generic_json::BTCPAY_SYNC`); a row the full read could not
/// stamp (one BTCPay no longer lists) never forces another.
const ROW_PROVENANCE: &str = "btcpay_row_provenance";

/// The checkpoint a wallet-history read starts from, and whether it reads
/// the whole history: once, when rows the sync stored before it stamped
/// them (outside file import batches) lack the marker, since unchanged
/// pages return no rows and would never stamp them.
fn history_checkpoint(
    conn: &Connection,
    scope: &Scope<'_>,
    checkpoint: &Value,
) -> Result<(Value, bool)> {
    if truthy(&page_field(checkpoint, ROW_PROVENANCE)) {
        return Ok((checkpoint.clone(), false));
    }
    let unstamped: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions t
               WHERE t.profile_id = ?1 AND t.wallet_id = ?2
                 AND (CASE WHEN json_valid(t.raw_json) AND json_type(t.raw_json) = 'object'
                   THEN json_type(t.raw_json, '$.TransactionId') IS NOT NULL
                     AND json_type(t.raw_json, '$._kassiber_provenance') IS NULL
                   ELSE 0 END)
                 AND NOT EXISTS (SELECT 1 FROM import_batch_transactions b
                   WHERE b.transaction_id = t.id))",
            [scope.profile_id, scope.wallet_id().as_str()],
            |row| row.get(0),
        )
        .map_err(crate::database_error)?;
    if !unstamped {
        return Ok((checkpoint.clone(), false));
    }
    let mut from = checkpoint.clone();
    pop(&mut from, "btcpay_pages");
    pop(&mut from, "btcpay_pagination");
    Ok((from, true))
}

/// `_sync_btcpay_wallet` for a wallet whose `sync_source` is BTCPay.
pub(crate) fn sync_wallet(
    conn: &Connection,
    ctx: &Context<'_>,
    scope: &Scope<'_>,
    config: &Json,
    page_size: i64,
    checkpoint: &Value,
    read: Option<&BarkRead>,
) -> Result<Value> {
    let env = ctx.env(conn);
    // The source's previous `freshness_checkpoint` (`wallet["_freshness_checkpoint"]`).
    let checkpoint = match checkpoint {
        value @ Value::Dict(_) => value.clone(),
        _ => dict::<&str>([]),
    };
    let previous_provenance = match get(&checkpoint, "invoice_provenance") {
        Some(value @ Value::Dict(_)) => value.clone(),
        _ => dict::<&str>([]),
    };
    let mut btcpay = config.clone();
    crate::config::normalize_btcpay(&mut btcpay)?;
    if !crate::descriptors::truthy(&btcpay["sync_source"]) {
        return Err(AppError::new(
            "validation",
            format!(
                "Wallet '{}' does not have BTCPay sync configured",
                or_text(field(scope.wallet, "label"))
            ),
        )
        .with_hint("Run `kassiber wallets sync-btcpay --wallet ... --backend ... --store-id ...` first, or store the config with `wallets update`."));
    }
    let (backend, kind) = btcpay_backend(&env, &text(&btcpay["backend"]), CREATE_HINT)?;
    let name = text(&backend["name"]);
    let store = text(&btcpay["store_id"]);
    let store_id = PyStr::from(store.as_str());
    if ledger::is_ledger(config) {
        return payment_ledger(
            &env,
            scope,
            &backend,
            config,
            &store_id,
            page_size,
            checkpoint,
            &previous_provenance,
            read,
        );
    }
    let method = text(&btcpay["payment_method_id"]);
    if methods::canonical(&method) == methods::BARK_PAYMENT_METHOD_ID {
        return bark_wallet(
            &env, scope, &backend, &store_id, page_size, checkpoint, None, read,
        );
    }
    // Payouts first: they tell the wallet import how much of a send was fee.
    let (mut provenance, provenance_checkpoint) = store_provenance(
        &env,
        scope,
        &name,
        &store_id,
        false,
        &previous_provenance,
        None,
    )?;
    let (read_from, reread) = history_checkpoint(conn, scope, &checkpoint)?;
    let mut coins = None;
    let (rows, meta) = wallet_history(
        &env,
        scope,
        &backend,
        &store_id,
        &method,
        page_size,
        &read_from,
        Some(&mut coins),
    )?;
    // The store's provenance is already written; the import stands alone.
    nested(conn, None, || {
        let mut records = file_import::btcpay_rows(rows)?;
        let wallet_id = scope.wallet_id();
        let totals = ledger::payout_totals(
            conn,
            scope.profile_id,
            &methods::asset(&method).unwrap_or_else(|| "BTC".into()),
        )?;
        let backfilled = ledger::backfill_payout_fees(conn, scope.profile_id, &wallet_id, &totals)?;
        let stored = ledger::outbound_fees(conn, scope.profile_id, &wallet_id)?;
        let separated = ledger::apply_payout_fees(&mut records, &totals, &stored)?;
        let mut outcome = file_import::import_records(
            conn,
            &RecordImport {
                profile_id: scope.profile_id,
                wallet_id: &wallet_id,
                label: &format!("btcpay:{name}:{store}"),
                match_existing_only: false,
                report_updates: false,
                btcpay: true,
                settlement_ids: &[],
            },
            &records,
        )?;
        if let Some(coins) = &coins {
            let report = coins::publish(
                conn,
                &coins::Source {
                    workspace_id: scope.workspace_id,
                    profile_id: scope.profile_id,
                    wallet_id: &wallet_id,
                    backend: &name,
                    store_id: &store,
                    method: &methods::canonical(&method),
                },
                coins,
            )?;
            set(&mut outcome, "coins", report);
        }
        if backfilled > 0 && !get(&outcome, "journal_invalidated").is_some_and(truthy) {
            crate::invalidate_journals(conn, scope.profile_id)?;
            set(&mut outcome, "journal_invalidated", Value::Bool(true));
        }
        if get(&provenance, "status") == Some(&s("synced")) {
            set(&mut provenance, "suggestions", suggestions(conn, scope)?);
            receipts(
                conn,
                scope,
                &name,
                &store,
                ReceiptSync::Fetched,
                &mut outcome,
            )?;
        }
        let mut fields: Vec<(&str, Value)> = vec![
            ("backend", s(name.as_str())),
            ("backend_kind", s(kind.as_str())),
            (
                "backend_url",
                s(url::redact_backend_url(&text(&backend["url"]))),
            ),
            ("store_id", s(store.as_str())),
            ("payment_method_id", s(method.as_str())),
            ("page_size", Value::Int(page_size.into())),
            ("fetched", Value::Int(records.len().into())),
            (
                "payout_fees",
                dict([
                    ("separated", Value::Int(separated.into())),
                    ("backfilled", Value::Int(backfilled.into())),
                ]),
            ),
        ];
        let mut checkpoint = checkpoint.clone();
        if truthy(&meta) {
            fields.extend([
                (
                    "pages_fetched",
                    page_field_or(&meta, "pages_fetched", Value::Int(0.into())),
                ),
                (
                    "stopped_by_known_page",
                    Value::Bool(truthy(&page_field(&meta, "stopped_by_known_page"))),
                ),
                ("stop_reason", page_field(&meta, "stop_reason")),
                ("deep_audit", page_field(&meta, "deep_audit")),
            ]);
            for (key, value) in [
                (
                    "backend",
                    dict([("name", s(name.as_str())), ("kind", s(kind.as_str()))]),
                ),
                (
                    "btcpay_pages",
                    page_field_or(&meta, "btcpay_pages", dict::<&str>([])),
                ),
                (
                    "btcpay_pagination",
                    page_field_or(&meta, "btcpay_pagination", dict::<&str>([])),
                ),
                ("store_id", s(store.as_str())),
                ("payment_method_id", s(method.as_str())),
            ] {
                set(&mut checkpoint, key, value);
            }
            // Recorded only once a full read happened, so a wallet whose
            // rows were stamped from the start keeps Python's checkpoint.
            if reread {
                set(&mut checkpoint, ROW_PROVENANCE, Value::Int(1.into()));
            }
        }
        if reread {
            set(&mut outcome, "provenance_reread", Value::Bool(true));
        }
        for (key, value) in fields {
            set(&mut outcome, key, value);
        }
        let keep = truthy(&meta) || truthy(&provenance_checkpoint);
        set(&mut checkpoint, "invoice_provenance", provenance_checkpoint);
        attach_provenance(&mut outcome, provenance);
        if keep {
            set(&mut outcome, "freshness_checkpoint", checkpoint);
        }
        Ok(outcome)
    })
}

/// The checkpoint key saying this Bark wallet's history was read once to
/// stamp Lightning rows the sync stored before it stamped them
/// (`file_import::BARK_SYNC`).
const BARK_ROW_PROVENANCE: &str = "bark_row_provenance";

/// The checkpoint a Bark wallet read starts from, and whether it reads the
/// whole history: once, when Lightning rows (`file_import::BARK_SYNC`) or
/// on-chain principal rows naming their transaction (`_kassiber_provenance`)
/// of the wallet outside every file import batch lack the sync's stamp,
/// since known pages stop the read and would never stamp them.
fn bark_history_checkpoint(
    conn: &Connection,
    scope: &Scope<'_>,
    checkpoint: &Value,
) -> Result<(Value, bool)> {
    if truthy(&page_field(checkpoint, BARK_ROW_PROVENANCE)) {
        return Ok((checkpoint.clone(), false));
    }
    let unstamped: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions t
               WHERE t.profile_id = ?1 AND t.wallet_id = ?2
                 AND (CASE WHEN json_valid(t.raw_json) AND json_type(t.raw_json) = 'object'
                   THEN json_extract(t.raw_json, '$.source') = ?3
                     AND ((t.payment_hash IS NOT NULL AND t.payment_hash != ''
                         AND json_extract(t.raw_json, '$.kind') IN ('lightning-send', 'lightning-receive')
                         AND json_type(t.raw_json, '$.' || ?4) IS NULL)
                       OR (json_extract(t.raw_json, '$.part') = 'principal'
                         AND json_extract(t.raw_json, '$.kind') IN ('send-onchain', 'offboard', 'onchain-send', 'onchain-receive')
                         AND length(trim(coalesce(json_extract(t.raw_json, '$.transaction_hash'), ''))) = 64
                         AND json_type(t.raw_json, '$._kassiber_provenance') IS NULL))
                   ELSE 0 END)
                 AND NOT EXISTS (SELECT 1 FROM import_batch_transactions b
                   WHERE b.transaction_id = t.id))",
            [
                scope.profile_id,
                scope.wallet_id().as_str(),
                bark::RAW_SOURCE,
                file_import::BARK_SYNC,
            ],
            |row| row.get(0),
        )
        .map_err(crate::database_error)?;
    if !unstamped {
        return Ok((checkpoint.clone(), false));
    }
    let mut from = checkpoint.clone();
    pop(&mut from, "btcpay_pages");
    pop(&mut from, "btcpay_pagination");
    Ok((from, true))
}

/// `_sync_bark_wallet`: a store's whole Bark wallet (Bark plugin 0.10 and
/// later). Provenance first, so rows paying an invoice book under the
/// payment's provenance key; `migrated` is the `BTC-ARK` payment ledger's
/// config when this sync switches it to the wallet.
#[allow(clippy::too_many_arguments)]
fn bark_wallet(
    env: &Env<'_>,
    scope: &Scope<'_>,
    backend: &Json,
    store_id: &PyStr,
    page_size: i64,
    checkpoint: Value,
    migrated: Option<&Json>,
    read: Option<&BarkRead>,
) -> Result<Value> {
    let checkpoint = BarkRead::resume(read, checkpoint);
    let name = text(&backend["name"]);
    let store = url::from_py(store_id);
    let previous_provenance = match get(&checkpoint, "invoice_provenance") {
        Some(value @ Value::Dict(_)) => value.clone(),
        _ => dict::<&str>([]),
    };
    let (mut provenance, provenance_checkpoint) = store_provenance(
        env,
        scope,
        &name,
        store_id,
        false,
        &previous_provenance,
        read,
    )?;
    let (client, grant) =
        env.client("wallets.sync", &scope.binding(&name, &store), backend, None)?;
    let reads = fetch::Reads {
        client: &client,
        consent: &grant.0,
        deadline: deadline(),
        progress: env.progress,
    };
    let (from, reread) = if migrated.is_some() {
        (dict::<&str>([]), false)
    } else {
        bark_history_checkpoint(env.conn, scope, &checkpoint)?
    };
    let (rows, meta) = fetch::bark_wallet_rows(reads, store_id, page_size, &from, &|row| {
        bark::records(row, &store).map(|_| ())
    })?;
    let mut batch = bark::Batch::from_rows(&rows, &store)?;
    let label = or_text(field(scope.wallet, "label"));
    if migrated.is_some() && get(&provenance, "status") != Some(&s("synced")) {
        // Without current provenance the booked payments cannot be matched.
        let code = get(&provenance, "code")
            .filter(|v| truthy(v))
            .map(kassiber_envelope::py_str);
        let hint = get(&provenance, "hint")
            .filter(|v| truthy(v))
            .map(kassiber_envelope::py_str);
        let mut error = AppError::new(
            code.as_deref().unwrap_or("unavailable"),
            format!("BTCPay invoices for store {store} cannot be read, so '{label}' cannot switch to the Bark wallet yet"),
        )
        .with_hint(hint.as_deref().unwrap_or("Sync again once BTCPay answers; the payment ledger stays as it is."))
        .with_details(dict([("store_id", s(store.as_str()))]));
        error.retryable = get(&provenance, "retryable").is_some_and(truthy);
        return Err(error);
    }
    let conn = env.conn;
    bark::require_book_network(conn, scope.profile_id, &store)?;
    // Freshness progress commits on this connection: the import stays quiet
    // inside its savepoint, as Python's does.
    nested(conn, read, || {
        crate::progress::silenced(|| {
            if let Some(config) = migrated {
                check_ledger_config(conn, scope, config)?;
            }
            if migrated.is_some()
                && setup::bark_ledger_review_required(
                    conn,
                    scope.profile_id,
                    env.backends,
                    &name,
                    backend["url"].as_str(),
                    &store,
                )?
            {
                return Err(AppError::new(
                    "bark_migration_conflict",
                    format!("Store {store} already has a Lightning ledger"),
                )
                .with_hint("The Bark ledger can continue to sync as a payment ledger until its conversion is reviewed.")
                .with_details(dict([("reason", s(LIGHTNING_LEDGER_REVIEW_REQUIRED))])));
            }
            let (mut outcome, identities, kept, moved) =
                import_bark(conn, scope, &name, &store, &mut batch, migrated)?;
            if get(&provenance, "status") == Some(&s("synced")) {
                set(&mut provenance, "suggestions", suggestions(conn, scope)?);
                receipts(
                    conn,
                    scope,
                    &name,
                    &store,
                    ReceiptSync::Fetched,
                    &mut outcome,
                )?;
            }
            let int = |n: i64| Value::Int(n.into());
            let fields: Vec<(&str, Value)> = vec![
                ("backend", s(name.as_str())),
                ("backend_kind", s("btcpay")),
                (
                    "backend_url",
                    s(url::redact_backend_url(&text(&backend["url"]))),
                ),
                ("store_id", s(store.as_str())),
                ("payment_method_id", s(methods::BARK_PAYMENT_METHOD_ID)),
                ("page_size", int(page_size)),
                ("fetched", int(batch.records.len() as i64)),
                (
                    "bark",
                    dict([
                        ("linked_to_payments", int(identities.linked)),
                        ("ambiguous_payments", int(identities.ambiguous)),
                        ("identities_rekeyed", int(identities.rekeyed)),
                        ("lightning_ledger_rows_moved", int(moved)),
                        (
                            "migrated_from_payment_ledger",
                            Value::Bool(migrated.is_some()),
                        ),
                        ("ledger_rows_kept", int(kept)),
                    ]),
                ),
                (
                    "pages_fetched",
                    page_field_or(&meta, "pages_fetched", int(0)),
                ),
                (
                    "stopped_by_known_page",
                    Value::Bool(truthy(&page_field(&meta, "stopped_by_known_page"))),
                ),
                ("stop_reason", page_field(&meta, "stop_reason")),
                ("deep_audit", page_field(&meta, "deep_audit")),
            ];
            for (key, value) in fields {
                set(&mut outcome, key, value);
            }
            let mut next = checkpoint.clone();
            pop(&mut next, "btcpay_pages");
            pop(&mut next, "btcpay_pagination");
            if reread {
                set(&mut outcome, "provenance_reread", Value::Bool(true));
                set(&mut next, BARK_ROW_PROVENANCE, Value::Int(1.into()));
            }
            for (key, value) in [
                (
                    "backend",
                    dict([("name", s(name.as_str())), ("kind", s("btcpay"))]),
                ),
                (
                    "btcpay_pages",
                    page_field_or(&meta, "btcpay_pages", dict::<&str>([])),
                ),
                (
                    "btcpay_pagination",
                    page_field_or(&meta, "btcpay_pagination", dict::<&str>([])),
                ),
                ("store_id", s(store.as_str())),
                ("payment_method_id", s(methods::BARK_PAYMENT_METHOD_ID)),
                ("invoice_provenance", provenance_checkpoint.clone()),
            ] {
                set(&mut next, key, value);
            }
            attach_provenance(&mut outcome, provenance);
            set(&mut outcome, "freshness_checkpoint", next);
            Ok(outcome)
        })
    })
}

/// Both normal sync and a reviewed conversion use the same identity, fee,
/// provenance and journal rules. The caller owns the write transaction.
pub(crate) fn import_bark(
    conn: &Connection,
    scope: &Scope<'_>,
    name: &str,
    store: &str,
    batch: &mut bark::Batch,
    migrated: Option<&Json>,
) -> Result<(Value, bark::Identities, i64, i64)> {
    let wallet_id = scope.wallet_id();
    let label = or_text(field(scope.wallet, "label"));
    let identities = bark::assign_identities(conn, scope.profile_id, &wallet_id, store, batch)?;
    let records = &batch.records;
    let mut kept = 0;
    if let Some(config) = migrated {
        kept = bark::migrate_payment_ledger(conn, scope.profile_id, &wallet_id, &label, records)?;
        conn.execute(
            "UPDATE wallets SET config_json = ? WHERE id = ?",
            [
                crate::config::stored_json(&bark::bark_config(config)),
                wallet_id.clone(),
            ],
        )
        .map_err(crate::database_error)?;
    }
    let moved = bark::adopt_lightning_ledger_rows(
        conn,
        scope.profile_id,
        &wallet_id,
        name,
        store,
        records,
    )?;
    let import_rows = file_import::record_rows(records.iter().map(|r| r.record.clone()).collect());
    let mut outcome = file_import::import_records(
        conn,
        &RecordImport {
            profile_id: scope.profile_id,
            wallet_id: &wallet_id,
            label: &format!("btcpay-bark:{name}:{store}"),
            match_existing_only: false,
            report_updates: false,
            btcpay: true,
            settlement_ids: &[],
        },
        &import_rows,
    )?;
    if (kept > 0 || moved > 0 || identities.rekeyed > 0)
        && !get(&outcome, "journal_invalidated").is_some_and(truthy)
    {
        crate::invalidate_journals(conn, scope.profile_id)?;
        set(&mut outcome, "journal_invalidated", Value::Bool(true));
    }
    Ok((outcome, identities, kept, moved))
}

/// A savepoint of its own: the caller's commit points stay Python's.
fn nested<T>(
    conn: &Connection,
    read: Option<&BarkRead>,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    BarkRead::write(conn, "btcpay_wallet_sync", read, f)
}

// A conversion can finish while this sync waits for Greenfield. Check
// the source again under the write lock before booking ledger rows.
fn check_ledger_config(conn: &Connection, scope: &Scope<'_>, config: &Json) -> Result<()> {
    let current: String = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE profile_id=? AND id=?",
            [scope.profile_id, &scope.wallet_id()],
            |row| row.get(0),
        )
        .map_err(crate::database_error)?;
    if serde_json::from_str::<Json>(&current).ok().as_ref() != Some(config) {
        return Err(AppError::new(
            "conflict",
            "The BTCPay ledger changed during sync. Refresh the wallet list and retry.",
        ));
    }
    Ok(())
}

/// Merges `changes` into the ledger's stored configuration.
fn update_ledger_config(conn: &Connection, scope: &Scope<'_>, changes: Json) -> Result<()> {
    conn.execute(
        "UPDATE wallets SET config_json = json_patch(config_json, ?) WHERE profile_id = ? AND id = ?",
        [
            changes.to_string(),
            scope.profile_id.to_owned(),
            scope.wallet_id(),
        ],
    )
    .map_err(crate::database_error)?;
    Ok(())
}

/// From when a store's Cashu payments may be booked beside a Lightning wallet
/// the book tracks; `None` when no such wallet can hold them already.
///
/// Cashu the store converts to Lightning arrives in that wallet too, and
/// BTCPay names no payment hash that would show it. The plugin only states
/// its mode now, so the past stays unproven until the user dates it.
fn cashu_window(
    env: &Env<'_>,
    scope: &Scope<'_>,
    backend: &Json,
    config: &Json,
    (label, store): (&str, &str),
    (owner, linked): &(String, bool),
) -> Result<Option<ledger::CashuWindow>> {
    let name = text(&backend["name"]);
    let stated = |key: &str| config[key].as_str().filter(|v| !v.is_empty());
    let held_since = stated(ledger::CASHU_HELD_SINCE);
    let booked = ledger::has_active_rows(env.conn, scope.profile_id, &scope.wallet_id())?;
    if !linked && held_since.is_none() && booked {
        // The user chose this ledger next to a wallet not linked to the
        // store, or tracked that wallet later.
        return Ok(None);
    }
    let (client, grant) =
        env.client("wallets.sync", &scope.binding(&name, store), backend, None)?;
    let reads = fetch::Reads {
        client: &client,
        consent: &grant.0,
        deadline: deadline(),
        progress: env.progress,
    };
    let mode = fetch::cashu_mode(reads, store)?;
    let book_from = stated(ledger::CASHU_BOOK_FROM);
    let window = |since: &str, from: Option<&str>| ledger::CashuWindow {
        held_since: since.to_owned(),
        book_from: from.map(str::to_owned),
        mode: mode.as_str(),
    };
    if mode == fetch::CashuMode::Held {
        let now = crate::lifecycle::now(env.conn)?;
        let resumed = book_from == Some(ledger::CASHU_CONVERTED);
        return Ok(Some(window(
            held_since.unwrap_or(&now),
            if resumed { Some(&now) } else { book_from },
        )));
    }
    if let Some(since) = held_since {
        // What it booked while the store kept its Cashu stays; nothing new is
        // proven until a sync sees the store keep it again.
        return Ok(Some(window(since, Some(ledger::CASHU_CONVERTED))));
    }
    if !linked {
        return Ok(None);
    }
    Err(AppError::new(
        "conflict",
        format!("Store {store} may pay its Cashu payments on to '{owner}', so '{label}' does not sync"),
    )
    .with_hint("Counting them in both wallets would overstate the balance and income. Archive this ledger and keep the store's Cashu invoices as provenance, or unlink the store's Lightning from that wallet if it does not receive them.")
    .with_details(dict([
        ("reason", s("cashu_lightning_tracked")),
        ("wallet", s(owner.as_str())),
        ("cashu_mode", s(mode.as_str())),
    ])))
}

/// `_sync_btcpay_payment_ledger`: the store's provenance is the balance
/// source, so a failed refresh or a double booking fails the sync.
#[allow(clippy::too_many_arguments)]
fn payment_ledger(
    env: &Env<'_>,
    scope: &Scope<'_>,
    backend: &Json,
    config: &Json,
    store_id: &PyStr,
    page_size: i64,
    checkpoint: Value,
    previous_provenance: &Value,
    read: Option<&BarkRead>,
) -> Result<Value> {
    let label = or_text(field(scope.wallet, "label"));
    let store = url::from_py(store_id);
    let name = text(&backend["name"]);
    let ids = ledger::payment_method_ids(config);
    if ids.is_empty() {
        return Err(AppError::new(
            "validation",
            format!("Wallet '{label}' has no BTCPay payment methods to book"),
        )
        .with_hint("Run `kassiber btcpay setup --backend NAME --route STORE:BTC-LN=payment_ledger` to rebuild it."));
    }
    // A store whose Lightning now settles in a linked wallet (a payment plugin
    // switch): that wallet books the payments, and this ledger keeps the
    // history it already booked instead of fetching more. Checked before any
    // request.
    let lightning = ids
        .iter()
        .any(|id| methods::ledger_group(id).as_deref() == Some("lightning"));
    // Links can change while the invoices are read, so the import checks them
    // again under its own write lock.
    let refuse_linked = || -> Result<()> {
        if !lightning {
            return Ok(());
        }
        if let Some(owner) = crate::btcpay::setup::lightning_link_owner(
            env.conn,
            scope.profile_id,
            &name.to_lowercase(),
            &store,
        )? {
            return Err(AppError::new(
                "conflict",
                format!("Store {store}'s Lightning settles in '{owner}' now, so '{label}' does not sync"),
            )
            .with_hint("The ledger keeps the history it booked. Unlink the store's Lightning from that wallet to sync this ledger again.")
            .with_details(dict([
                ("reason", s("lightning_linked_to_wallet")),
                ("wallet", s(owner.as_str())),
            ])));
        }
        Ok(())
    };
    refuse_linked()?;
    let receiver = || {
        if !ids.iter().any(|id| id == methods::CASHU_PAYMENT_METHOD_ID) {
            return Ok(None);
        }
        setup::cashu_receiver(
            env.conn,
            scope.profile_id,
            env.backends,
            &name,
            backend["url"].as_str(),
            &store,
        )
    };
    let cashu_receiver = receiver()?;
    // Checked before the invoices are read: a refusal stores nothing.
    let cashu = match &cashu_receiver {
        Some(receiver) => cashu_window(env, scope, backend, config, (&label, &store), receiver)?,
        None => None,
    };
    let mut bark_status = None;
    if bark::is_bark_ledger(config) {
        // Bark plugin 0.10 and later serve the whole wallet: switch to it and
        // keep what the ledger booked. Older plugins keep the ledger.
        bark_status = if setup::bark_ledger_review_required(
            env.conn,
            scope.profile_id,
            env.backends,
            &name,
            backend["url"].as_str(),
            &store,
        )? {
            Some(LIGHTNING_LEDGER_REVIEW_REQUIRED)
        } else {
            let (client, grant) =
                env.client("wallets.sync", &scope.binding(&name, &store), backend, None)?;
            let reads = fetch::Reads {
                client: &client,
                consent: &grant.0,
                deadline: deadline(),
                progress: env.progress,
            };
            fetch::bark_wallet_history_status(reads, &store)?
        };
        if bark_status.is_none() {
            return bark_wallet(
                env,
                scope,
                backend,
                store_id,
                page_size,
                checkpoint,
                Some(config),
                read,
            );
        }
    }
    let args = scope.binding(&name, &store);
    let mut provenance = provenance::sync_guarded(
        env,
        provenance::Sync {
            workspace_id: scope.workspace_id,
            profile_id: scope.profile_id,
            backend: &name,
            store_id,
            page_size,
            include_payouts: true,
            suggest: false,
            kind: "wallets.sync",
            args: &args,
            checkpoint: previous_provenance,
        },
        // A conversion may have retired this ledger while the invoices
        // were in flight. Its evidence must survive the old job too.
        |lock| check_ledger_config(lock, scope, config),
    )?;
    let provenance_checkpoint =
        pop(&mut provenance, "freshness_checkpoint").unwrap_or_else(|| dict::<&str>([]));
    if get(&provenance, "payouts_available") == Some(&Value::Bool(false)) {
        let missing = get(&provenance, "payouts_permission_missing").is_some_and(truthy);
        return Err(AppError::new(
            if missing { "auth_error" } else { "unavailable" },
            format!("BTCPay payouts for store {store} cannot be read, so '{label}' would miss refunds and payouts"),
        )
        .with_hint("Use a key with the view-payouts permission (the read-only preset includes it), or keep this store's Lightning invoices as provenance only.")
        .with_details(dict([
            ("store_id", s(store.as_str())),
            ("payouts_permission_missing", Value::Bool(missing)),
        ])));
    }
    let wallet_id = scope.wallet_id();
    let conn = env.conn;
    nested(conn, None, || {
        check_ledger_config(conn, scope, config)?;
        refuse_linked()?;
        if receiver()? != cashu_receiver {
            return Err(AppError::new(
                "conflict",
                "The Lightning wallets this store may pay into changed during sync. Retry.",
            ));
        }
        let (count, wallets) =
            ledger::existing_tracked_elsewhere(conn, scope.profile_id, &wallet_id)?;
        if count > 0 {
            return Err(AppError::new(
            "conflict",
            format!(
                "{count} payment(s) in '{label}' are also booked by {}",
                wallets.join(", ")
            ),
        )
        .with_hint("Counting them twice would overstate the balance and income. Exclude those payments in this ledger, or archive the ledger and keep the store's Lightning invoices as provenance.")
        .with_details(dict([
            ("duplicates", Value::Int(count.into())),
            ("wallets", Value::List(wallets.into_iter().map(s).collect())),
        ])));
        }
        let (mut records, counts) = ledger::records(conn, scope.profile_id, &store, &ids)?;
        let unproven = match &cashu {
            Some(window) => {
                let (keep, unproven) = ledger::split_unproven_cashu(
                    conn,
                    scope.profile_id,
                    &wallet_id,
                    records,
                    window,
                )?;
                records = keep;
                update_ledger_config(conn, scope, window.config())?;
                unproven
            }
            None => 0,
        };
        let (records, held) =
            ledger::split_tracked_elsewhere(conn, scope.profile_id, &wallet_id, records)?;
        let mut outcome = file_import::import_records(
            conn,
            &RecordImport {
                profile_id: scope.profile_id,
                wallet_id: &wallet_id,
                label: &format!("btcpay-ledger:{name}:{store}"),
                match_existing_only: false,
                report_updates: false,
                btcpay: false,
                settlement_ids: &[],
            },
            &records,
        )?;
        set(&mut provenance, "status", s("synced"));
        set(&mut provenance, "suggestions", suggestions(conn, scope)?);
        receipts(
            conn,
            scope,
            &name,
            &store,
            ReceiptSync::Fetched,
            &mut outcome,
        )?;
        let mut ledger_counts = counts;
        set(
            &mut ledger_counts,
            "held_tracked_elsewhere",
            Value::Int(held.len().into()),
        );
        if let Some(window) = &cashu {
            set(
                &mut ledger_counts,
                "held_before_cashu_date",
                Value::Int(unproven.into()),
            );
            set(
                &mut ledger_counts,
                "cashu_held_since",
                s(window.held_since.as_str()),
            );
            set(&mut ledger_counts, "cashu_mode", s(window.mode));
        }
        let missing = get(&provenance, "payouts_permission_missing").is_some_and(truthy);
        let fields: Vec<(&str, Value)> = vec![
            ("backend", s(name.as_str())),
            ("backend_kind", s("btcpay")),
            (
                "backend_url",
                s(url::redact_backend_url(&text(&backend["url"]))),
            ),
            ("store_id", Value::Str(store_id.clone())),
            ("source_mode", s(ledger::SOURCE_MODE)),
            (
                "payment_method_ids",
                Value::List(ids.iter().map(|id| s(id.as_str())).collect()),
            ),
            ("fetched", Value::Int((records.len() + held.len()).into())),
            ("ledger", ledger_counts),
            ("payouts_permission_missing", Value::Bool(missing)),
        ];
        for (key, value) in fields {
            set(&mut outcome, key, value);
        }
        attach_provenance(&mut outcome, provenance);
        let mut next = checkpoint.clone();
        set(&mut next, "invoice_provenance", provenance_checkpoint);
        set(&mut outcome, "freshness_checkpoint", next);
        if let Some(status) = bark_status {
            set(&mut outcome, "bark_wallet_history", s(status));
        }
        Ok(outcome)
    })
}

/// `_is_missing_wallet_history_permission`. BTCPay 2.4 names `canviewwallet`
/// (the read-only key's wallet permission); 2.3 named `canmodifystoresettings`.
/// BTCPay may scope the missing permission to a store (`...:<storeId>`); only
/// this route's store counts.
fn missing_history_permission(error: &AppError, store_id: &str) -> bool {
    if error.code != "auth_error" {
        return false;
    }
    let details = match &error.details {
        Some(details @ Value::Dict(_)) => details.clone(),
        _ => dict::<&str>([]),
    };
    let missing = get(&details, "missing_permission")
        .filter(|v| truthy(v))
        .map(kassiber_envelope::py_str)
        .unwrap_or_default();
    let (name, scope) = match missing.split_once(':') {
        Some((name, scope)) => (name, Some(scope)),
        None => (missing.as_str(), None),
    };
    ([MODIFY_STORE_SETTINGS, VIEW_WALLET].contains(&name)
        && scope.is_none_or(|scope| scope == store_id))
        || (missing.is_empty() && get(&details, "http_status") == Some(&Value::Int(403.into())))
}

/// `enrich_wallet_from_btcpay_provenance` as the freshness job calls it:
/// a wallet whose routes are gone answers zero totals rather than nothing.
pub(crate) fn enrichment_or_empty(
    conn: &Connection,
    ctx: &Context<'_>,
    scope: &Scope<'_>,
    config: &Json,
    checkpoint: &Value,
) -> Result<Value> {
    if let Some(outcome) = enrichment(conn, ctx, scope, config, checkpoint)? {
        return Ok(outcome);
    }
    let mut next = match checkpoint {
        value @ Value::Dict(_) => value.clone(),
        _ => dict::<&str>([]),
    };
    set(&mut next, "routes", dict::<&str>([]));
    set(&mut next, "invoice_routes", dict::<&str>([]));
    let mut pairs: Vec<(&str, Value)> = [
        "routes",
        "fetched",
        "btcpay_notes_set",
        "btcpay_tags_added",
        "btcpay_tags_created",
        "labels_unavailable_routes",
    ]
    .into_iter()
    .map(|key| (key, Value::Int(0.into())))
    .collect();
    pairs.push(("route_results", Value::List(vec![])));
    pairs.push(("freshness_checkpoint", next));
    Ok(dict(pairs))
}

/// `enrich_wallet_from_btcpay_provenance`: wallet labels and comments where
/// the key can read history, and each mapped store's provenance either way.
/// `None` without routes.
pub(crate) fn enrichment(
    conn: &Connection,
    ctx: &Context<'_>,
    scope: &Scope<'_>,
    config: &Json,
    checkpoint: &Value,
) -> Result<Option<Value>> {
    let routes = crate::config::provenance(config.get("btcpay_provenance").unwrap_or(&Json::Null))?;
    let routes = routes.as_array().cloned().unwrap_or_default();
    if routes.is_empty() {
        return Ok(None);
    }
    let env = ctx.env(conn);
    let wallet_id = scope.wallet_id();
    // `wallet["_freshness_checkpoint"]`: its `routes` and `invoice_routes`.
    let checkpoint = match checkpoint {
        value @ Value::Dict(_) => value.clone(),
        _ => dict::<&str>([]),
    };
    let previous = |key: &str| match get(&checkpoint, key) {
        Some(value @ Value::Dict(_)) => value.clone(),
        _ => dict::<&str>([]),
    };
    let (previous_routes, previous_invoices) = (previous("routes"), previous("invoice_routes"));
    let mut totals = [0i64; 6];
    let mut results = Vec::new();
    let mut stores: Vec<(String, Value)> = Vec::new();
    let mut route_checkpoints: Vec<(String, Value)> = Vec::new();
    let mut invoice_checkpoints: Vec<(String, Value)> = Vec::new();
    for route in routes {
        let (backend, kind) = btcpay_backend(
            &env,
            &text(&route["backend"]),
            "Use a BTCPay backend for BTCPay provenance enrichment.",
        )?;
        let name = text(&backend["name"]);
        let store = text(&route["store_id"]);
        let method = text(&route["payment_method_id"]);
        let route_key = format!("{name}:{store}:{method}");
        let mut result = dict([
            ("backend", s(name.as_str())),
            ("backend_kind", s(kind.as_str())),
            (
                "backend_url",
                s(url::redact_backend_url(&text(&backend["url"]))),
            ),
            ("store_id", s(store.as_str())),
            ("payment_method_id", s(method.as_str())),
        ]);
        let store_id = PyStr::from(store.as_str());
        let route_checkpoint = get(&previous_routes, &route_key)
            .cloned()
            .unwrap_or_else(|| dict::<&str>([]));
        match wallet_history(
            &env,
            scope,
            &backend,
            &store_id,
            &method,
            PAGE_SIZE,
            &route_checkpoint,
            None,
        ) {
            Err(error) if missing_history_permission(&error, &store) => {
                for (key, value) in [
                    ("fetched", Value::Int(0.into())),
                    ("labels", s("unavailable_read_only_key")),
                    ("btcpay_notes_set", Value::Int(0.into())),
                    ("btcpay_tags_added", Value::Int(0.into())),
                    ("btcpay_tags_created", Value::Int(0.into())),
                ] {
                    set(&mut result, key, value);
                }
                totals[5] += 1;
                if let Some(kept) = get(&previous_routes, &route_key) {
                    route_checkpoints.push((route_key.clone(), kept.clone()));
                }
            }
            Err(error) => return Err(error),
            Ok((rows, meta)) => {
                let records = file_import::btcpay_rows(rows)?;
                let metadata =
                    file_import::btcpay_metadata(conn, scope.profile_id, &wallet_id, &records)?;
                for (key, value) in [
                    ("fetched", Value::Int(records.len().into())),
                    ("labels", s("synced")),
                    ("pages_fetched", page_field(&meta, "pages_fetched")),
                    (
                        "stopped_by_known_page",
                        Value::Bool(truthy(&page_field(&meta, "stopped_by_known_page"))),
                    ),
                    ("stop_reason", page_field(&meta, "stop_reason")),
                    ("deep_audit", page_field(&meta, "deep_audit")),
                ] {
                    set(&mut result, key, value);
                }
                let count = |key: &str| {
                    metadata
                        .iter()
                        .find(|(k, _)| *k == key)
                        .and_then(|(_, v)| match v {
                            Value::Int(n) => i64::try_from(n.clone()).ok(),
                            _ => None,
                        })
                        .unwrap_or_default()
                };
                totals[1] += records.len() as i64;
                totals[2] += count("btcpay_notes_set");
                totals[3] += count("btcpay_tags_added");
                totals[4] += count("btcpay_tags_created");
                for (key, value) in metadata {
                    set(&mut result, key, value);
                }
                route_checkpoints.push((
                    route_key.clone(),
                    dict([
                        (
                            "backend",
                            dict([("name", s(name.as_str())), ("kind", s(kind.as_str()))]),
                        ),
                        ("btcpay_pages", page_field(&meta, "btcpay_pages")),
                        ("btcpay_pagination", page_field(&meta, "btcpay_pagination")),
                        ("store_id", s(store.as_str())),
                        ("payment_method_id", s(method.as_str())),
                    ]),
                ));
            }
        }
        let store_key = format!("{name}:{store}");
        let provenance = match stores.iter().find(|(key, _)| *key == store_key) {
            Some((_, provenance)) => provenance.clone(),
            None => {
                let previous = match get(&previous_invoices, &store_key) {
                    Some(value @ Value::Dict(_)) => value.clone(),
                    _ => dict::<&str>([]),
                };
                let (provenance, checkpoint) =
                    store_provenance(&env, scope, &name, &store_id, true, &previous, None)?;
                stores.push((store_key.clone(), provenance.clone()));
                invoice_checkpoints.push((store_key, checkpoint));
                provenance
            }
        };
        attach_provenance(&mut result, provenance);
        results.push(result);
        totals[0] += 1;
    }
    // A later store can claim the very same receipt. Evaluate all prices
    // against the final set of invoice claims, independent of route order.
    price_mapped_receipts(conn, scope, &mut results)?;
    let sorted = |mut entries: Vec<(String, Value)>| {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        Value::Dict(
            entries
                .into_iter()
                .map(|(k, v)| (Key::from(k.as_str()), v))
                .collect(),
        )
    };
    let pairs: Vec<(&str, Value)> = [
        "routes",
        "fetched",
        "btcpay_notes_set",
        "btcpay_tags_added",
        "btcpay_tags_created",
        "labels_unavailable_routes",
    ]
    .into_iter()
    .zip(totals)
    .map(|(key, value)| (key, Value::Int(value.into())))
    .collect();
    let mut checkpoint = checkpoint;
    set(&mut checkpoint, "routes", sorted(route_checkpoints));
    set(
        &mut checkpoint,
        "invoice_routes",
        sorted(invoice_checkpoints),
    );
    let mut enriched = dict(pairs);
    add_route_results(&mut enriched, results);
    set(&mut enriched, "freshness_checkpoint", checkpoint);
    Ok(Some(enriched))
}

fn add_route_results(enriched: &mut Value, results: Vec<Value>) {
    if results
        .iter()
        .any(|route| truthy(field(route, "journal_invalidated")))
    {
        set(enriched, "journal_invalidated", Value::Bool(true));
    }
    set(enriched, "route_results", Value::List(results));
}

fn price_mapped_receipts(
    conn: &Connection,
    scope: &Scope<'_>,
    results: &mut [Value],
) -> Result<()> {
    for route in results {
        if field(route, "payment_method_id") == &s("BTC-CHAIN") {
            let mode = if field(field(route, "invoice_provenance"), "status") == &s("synced") {
                ReceiptSync::Fetched
            } else {
                ReceiptSync::RevalidateOnly
            };
            let backend = or_text(field(route, "backend"));
            let store = or_text(field(route, "store_id"));
            receipts(conn, scope, &backend, &store, mode, route)?;
        }
    }
    Ok(())
}

pub(crate) fn merge_enrichment(outcome: &mut Value, enriched: Value) {
    if truthy(field(&enriched, "journal_invalidated")) {
        set(outcome, "journal_invalidated", Value::Bool(true));
    }
    set(outcome, "btcpay_provenance", enriched);
}

/// `wallets sync-btcpay` (`sync_btcpay_into_wallet`): point the wallet at a
/// store's wallet history, then sync it. As in Python, the configuration and
/// the store's provenance are written before the import, which stands alone.
pub fn sync_into_wallet(conn: &Connection, ctx: &Context<'_>, args: &Value) -> Result<Value> {
    let raw = |key: &str| {
        get(args, key)
            .filter(|v| !matches!(v, Value::Null))
            .map(kassiber_envelope::py_str)
    };
    let required = |key: &str, message: &str| {
        raw(key)
            .map(|v| kassiber_pytext::strip(&v).to_owned())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AppError::new("validation", message))
    };
    let store = required("store_id", "BTCPay store id cannot be empty")?;
    let method = methods::canonical(&required(
        "payment_method_id",
        "BTCPay payment method id cannot be empty",
    )?);
    methods::require_wallet_history(&method, &method)?;
    let (workspace, profile) = kassiber_setup::references::scope(conn, args)?;
    let id = |value: &Value| kassiber_envelope::py_str(get(value, "id").unwrap_or(&Value::Null));
    let (workspace_id, profile_id) = (id(&workspace), id(&profile));
    let wallet = crate::resolve(conn, &profile_id, &raw("wallet").unwrap_or_default())?;
    let backend_name = raw("backend").unwrap_or_default();
    btcpay_backend(&ctx.env(conn), &backend_name, CREATE_HINT)?;
    crate::lifecycle::execute(
        conn,
        crate::Operation::Update {
            profile_id: profile_id.clone(),
            wallet: wallet.id.clone(),
            label: None,
            account: None,
            config: serde_json::json!({
                "backend": backend_name,
                "store_id": store,
                "payment_method_id": method,
                "sync_source": "btcpay",
                // Wallet history replaces any payment-ledger mode.
                "source_mode": null,
                "payment_method_ids": null,
            }),
            clear: Vec::new(),
        },
    )?;
    let row =
        crate::publication::row::first(conn, "SELECT * FROM wallets WHERE id=?", [&wallet.id])?
            .ok_or_else(|| AppError::new("not_found", "Wallet not found"))?;
    let raw_config = or_text(field(&row, "config_json"));
    let config: Json = serde_json::from_str(if raw_config.is_empty() {
        "{}"
    } else {
        &raw_config
    })
    .map_err(|_| AppError::new("internal_error", "Invalid wallet configuration JSON"))?;
    let page_size = match get(args, "page_size") {
        Some(Value::Int(n)) => i64::try_from(n.clone()).unwrap_or(i64::MAX),
        _ => PAGE_SIZE,
    };
    let scope = Scope {
        workspace_id: &workspace_id,
        profile_id: &profile_id,
        wallet: &row,
    };
    let read = (method == methods::BARK_PAYMENT_METHOD_ID)
        .then(|| BarkRead::capture(conn, &profile_id, &wallet.id))
        .transpose()?;
    let outcome = sync_wallet(
        conn,
        ctx,
        &scope,
        &config,
        page_size,
        &Value::Null,
        read.as_ref(),
    )?;
    nested(conn, read.as_ref(), || {
        let now = crate::lifecycle::now(conn)?;
        // A direct Bark import supplies the same movement evidence as
        // wallets sync and the reviewed conversion.
        let checkpoint = read
            .as_ref()
            .map(|_| kassiber_custody::codec::to_json(field(&outcome, "freshness_checkpoint")));
        crate::publication::mark_synced(
            conn,
            &crate::publication::Synced {
                profile_id: &profile_id,
                wallet_id: &wallet.id,
                wallet_label: &wallet.label,
                checkpoint: checkpoint.as_ref(),
                partial_success: false,
                degraded_reason: None,
                blocking_reports: false,
                timestamp: &now,
                updated_at: &now,
            },
        )
    })?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unavailable_mapping_still_retires_an_unsupported_price() {
        let conn = crate::publication::testbook::load(&dict::<&str>([]));
        conn.execute_batch(
            "INSERT INTO chain_index_clock(id,revision) VALUES(1,0);
             INSERT INTO workspaces(id,label,created_at) VALUES('w','Shop','2025');
             INSERT INTO profiles(id,workspace_id,label,created_at,last_processed_at) VALUES('p','w','Book','2025','2025');
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('wallet','w','p','Sales','descriptor','2025');
             INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,record_type,stable_key,backend_name,store_id,created_at,updated_at)
                VALUES('pay','w','p','payment','payment-1','shop','a','2025','2025');
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,occurred_at,created_at,
                pricing_external_ref,pricing_source_kind,pricing_method,fiat_price_source,fiat_rate_exact)
                VALUES('tx','w','p','wallet','tx','BTC','inbound',1000000,'2025','2025',
                    'payment-1','btcpay_payment','btcpay_payment_rate','import','50000');",
        ).unwrap();
        let wallet = dict([("id", s("wallet"))]);
        let scope = Scope {
            workspace_id: "w",
            profile_id: "p",
            wallet: &wallet,
        };
        let mut routes = [dict([
            ("backend", s("shop")),
            ("store_id", s("a")),
            ("payment_method_id", s("BTC-CHAIN")),
            ("invoice_provenance", dict([("status", s("unavailable"))])),
        ])];
        price_mapped_receipts(&conn, &scope, &mut routes).unwrap();
        assert_eq!(field(&routes[0], "journal_invalidated"), &Value::Bool(true));
        let retired: bool = conn
            .query_row(
                "SELECT t.fiat_rate_exact IS NULL AND p.last_processed_at IS NULL
             FROM transactions t JOIN profiles p ON p.id=t.profile_id WHERE t.id='tx'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(retired);
    }

    #[test]
    fn wallet_sync_reports_invalidation_from_the_scan_or_any_mapped_store() {
        for (scan, store) in [(true, false), (false, true), (false, false)] {
            let mut outcome = dict([("journal_invalidated", Value::Bool(scan))]);
            let mut enriched = dict::<&str>([]);
            add_route_results(
                &mut enriched,
                vec![
                    dict([("journal_invalidated", Value::Bool(store))]),
                    dict::<&str>([]),
                ],
            );
            merge_enrichment(&mut outcome, enriched);
            assert_eq!(
                field(&outcome, "journal_invalidated"),
                &Value::Bool(scan || store)
            );
        }
    }

    /// Bark Lightning or on-chain rows the sync stored before it stamped
    /// them make the next read take the whole history once; stamped, file-imported or
    /// other Bark rows, or a checkpoint saying the history was read since,
    /// do not.
    #[test]
    fn unstamped_bark_rows_make_one_full_read() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE transactions(id TEXT, profile_id TEXT, wallet_id TEXT, payment_hash TEXT, raw_json TEXT);
             CREATE TABLE import_batch_transactions(batch_id TEXT, transaction_id TEXT);",
        )
        .unwrap();
        let wallet = dict([("id", s("w"))]);
        let scope = Scope {
            workspace_id: "ws",
            profile_id: "p",
            wallet: &wallet,
        };
        let paged = dict([
            ("btcpay_pages", dict([("0", s("x"))])),
            ("btcpay_pagination", dict::<&str>([])),
            ("store_id", s("shop")),
        ]);
        let read = |checkpoint: &Value| bark_history_checkpoint(&conn, &scope, checkpoint).unwrap();
        let insert = |id: &str, hash: &str, raw: &str| {
            conn.execute(
                "INSERT INTO transactions VALUES(?1, 'p', 'w', ?2, ?3)",
                [id, hash, raw],
            )
            .unwrap();
        };
        insert(
            "stamped",
            "h",
            r#"{"source": "btcpay_bark_wallet", "kind": "lightning-send", "_kassiber_bark_sync": true}"#,
        );
        insert(
            "ark",
            "h",
            r#"{"source": "btcpay_bark_wallet", "kind": "ark-send"}"#,
        );
        insert(
            "file",
            "h",
            r#"{"source": "btcpay_bark_wallet", "kind": "lightning-receive"}"#,
        );
        conn.execute(
            "INSERT INTO import_batch_transactions VALUES('b', 'file')",
            [],
        )
        .unwrap();
        insert(
            "onchain-stamped",
            "",
            &format!(
                r#"{{"source": "btcpay_bark_wallet", "part": "principal", "kind": "onchain-receive", "transaction_hash": "{}", "_kassiber_provenance": {{"import_source": "btcpay-bark"}}}}"#,
                "d".repeat(64)
            ),
        );
        insert(
            "onchain-pending",
            "",
            r#"{"source": "btcpay_bark_wallet", "part": "principal", "kind": "offboard", "transaction_hash": null}"#,
        );
        assert_eq!(read(&paged), (paged.clone(), false));
        // An on-chain row an earlier sync stored without its stamp re-reads.
        insert(
            "onchain-old",
            "",
            &format!(
                r#"{{"source": "btcpay_bark_wallet", "part": "principal", "kind": "onchain-receive", "transaction_hash": "{}"}}"#,
                "d".repeat(64)
            ),
        );
        assert!(read(&paged).1);
        conn.execute("DELETE FROM transactions WHERE id = 'onchain-old'", [])
            .unwrap();
        assert_eq!(read(&paged), (paged.clone(), false));
        insert(
            "old",
            "h",
            r#"{"source": "btcpay_bark_wallet", "kind": "lightning-receive"}"#,
        );
        let (from, reread) = read(&paged);
        assert!(reread);
        assert_eq!(from, dict([("store_id", s("shop"))]));
        let mut done = paged.clone();
        set(&mut done, BARK_ROW_PROVENANCE, Value::Int(1.into()));
        assert_eq!(read(&done), (done.clone(), false));
    }

    #[test]
    fn the_bark_import_savepoint_waits_for_another_writer() {
        // `bark_wallet` books, and switches a BTC-ARK ledger, inside `nested`:
        // it reads (identities, ledger rows) before its first write, so with
        // another connection holding the writer a deferred savepoint would fail
        // at once as database_busy. It must wait and succeed.
        use std::sync::mpsc;
        use std::time::Duration;
        let path = std::env::temp_dir().join(format!("bark-writer-{}.sqlite3", std::process::id()));
        let clean = || {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
        };
        clean();
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
                 CREATE TABLE booked(v INTEGER); INSERT INTO booked VALUES(1);",
            )
            .unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::from_secs(30)).unwrap();
        let (held, wait) = mpsc::channel();
        let holder = {
            let path = path.clone();
            std::thread::spawn(move || {
                let other = Connection::open(path).unwrap();
                other.execute_batch("BEGIN IMMEDIATE").unwrap();
                held.send(()).unwrap();
                // Long enough that a deferred savepoint, which would fail
                // at once as database_busy, meets the held writer.
                std::thread::sleep(Duration::from_millis(50));
                other.execute_batch("COMMIT").unwrap();
            })
        };
        wait.recv().unwrap();
        nested(&conn, None, || {
            let read: i64 = conn
                .query_row("SELECT v FROM booked", [], |row| row.get(0))
                .map_err(crate::database_error)?;
            conn.execute("UPDATE booked SET v = ?", [read + 1])
                .map_err(crate::database_error)?;
            Ok(())
        })
        .unwrap();
        holder.join().unwrap();
        let booked: i64 = conn
            .query_row("SELECT v FROM booked", [], |row| row.get(0))
            .unwrap();
        assert_eq!(booked, 2);
        drop(conn);
        clean();
    }

    /// Rows the sync stored before it stamped them make the next read take
    /// the whole history once; stamped or file-imported rows, or a
    /// checkpoint saying the history was read since, do not.
    #[test]
    fn unstamped_history_rows_make_one_full_read() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE transactions(id TEXT, profile_id TEXT, wallet_id TEXT, raw_json TEXT);
             CREATE TABLE import_batch_transactions(batch_id TEXT, transaction_id TEXT);",
        )
        .unwrap();
        let wallet = dict([("id", s("w"))]);
        let scope = Scope {
            workspace_id: "ws",
            profile_id: "p",
            wallet: &wallet,
        };
        let paged = dict([
            ("btcpay_pages", dict([("0", s("x"))])),
            (
                "btcpay_pagination",
                dict([("legacy_wallet_paths", Value::Bool(true))]),
            ),
            ("store_id", s("shop")),
        ]);
        let read = |checkpoint: &Value| history_checkpoint(&conn, &scope, checkpoint).unwrap();
        assert_eq!(read(&paged), (paged.clone(), false));
        let insert = |id: &str, raw: &str| {
            conn.execute(
                "INSERT INTO transactions VALUES(?1, 'p', 'w', ?2)",
                [id, raw],
            )
            .unwrap();
        };
        insert(
            "stamped",
            r#"{"TransactionId": "t", "_kassiber_provenance": {"import_source": "btcpay"}}"#,
        );
        insert("other", r#"{"txid": "t"}"#);
        insert("file", r#"{"TransactionId": "t"}"#);
        conn.execute(
            "INSERT INTO import_batch_transactions VALUES('b', 'file')",
            [],
        )
        .unwrap();
        assert_eq!(read(&paged), (paged.clone(), false));
        insert("old", r#"{"TransactionId": "t"}"#);
        let (from, reread) = read(&paged);
        assert!(reread);
        assert_eq!(from, dict([("store_id", s("shop"))]));
        let mut done = paged.clone();
        set(&mut done, ROW_PROVENANCE, Value::Int(1.into()));
        assert_eq!(read(&done), (done.clone(), false));
    }

    fn error(code: &str, details: &str) -> AppError {
        AppError::new(code, "denied https://user:pw@shop.example/api?x=1")
            .with_details(kassiber_pytext::loads(details).unwrap())
    }

    #[test]
    fn only_the_wallet_permissions_or_a_bare_403_mean_read_only() {
        let read_only =
            |code: &str, details: &str| missing_history_permission(&error(code, details), "S1");
        let modify = "btcpay.store.canmodifystoresettings";
        for wallet in [modify, "btcpay.store.canviewwallet"] {
            assert!(read_only(
                "auth_error",
                &format!(r#"{{"missing_permission": "{wallet}"}}"#)
            ));
            assert!(read_only(
                "auth_error",
                &format!(r#"{{"missing_permission": "{wallet}:S1"}}"#)
            ));
            assert!(!read_only(
                "auth_error",
                &format!(r#"{{"missing_permission": "{wallet}:S2"}}"#)
            ));
        }
        assert!(read_only("auth_error", r#"{"http_status": 403}"#));
        for details in [
            r#"{"missing_permission": "btcpay.store.canmanagewallets:S1"}"#.to_owned(),
            format!(r#"{{"missing_permission": "{modify}:S2"}}"#),
            format!(r#"{{"missing_permission": "{modify}:"}}"#),
            format!(r#"{{"missing_permission": "{modify}:S1:x"}}"#),
            format!(r#"{{"missing_permission": "{modify}:s1"}}"#),
            r#"{"missing_permission": "btcpay.store.canviewstoresettings:S1"}"#.to_owned(),
            format!(r#"{{"missing_permission": "{modify}x:S1"}}"#),
            r#"{"missing_permission": "btcpay.store.canviewstoresettings", "http_status": 403}"#
                .to_owned(),
            r#"{"http_status": 401}"#.to_owned(),
        ] {
            assert!(!read_only("auth_error", &details), "{details}");
        }
        assert!(!read_only("unavailable", r#"{"http_status": 403}"#));
    }

    #[test]
    fn error_summaries_redact_urls_and_name_the_permission() {
        let summary = error_summary(&error("auth_error", r#"{"missing_permission": "p"}"#));
        assert_eq!(get(&summary, "status"), Some(&s("unavailable")));
        assert_eq!(get(&summary, "missing_permission"), Some(&s("p")));
        let message = kassiber_envelope::py_str(get(&summary, "message").unwrap());
        assert!(!message.contains("user:pw"), "{message}");
        assert_eq!(get(&summary, "hint"), Some(&s("")));
    }
}
