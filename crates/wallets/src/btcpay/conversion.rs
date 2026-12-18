//! An explicit, single-store switch from payment ledgers to Bark history.
//! Discovery reads local inputs only. The confirmation binds those inputs,
//! then a fresh wallet read must account for every active ledger payment.
use super::{bark, connect::Env, ledger, setup, Result};
use crate::file_import::{msat_to_btc, row_field};
use crate::publication::row::{field, or_text, rows};
use crate::sync::btcpay::{import_bark, Scope, PAGE_SIZE};
use kassiber_chain::btcpay::{fetch, payment_methods as methods};
use kassiber_envelope::{dict, s, truthy, AppError};
use kassiber_pyjson::{PyStr, Value};
use kassiber_store::{rusqlite::Connection, WriteLock};
use kassiber_transactions::{btcpay_records as records, commercial};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) const ACTION: &str = "convert_bark";

struct Ledger {
    id: String,
    label: String,
    config: serde_json::Value,
    count: i64,
}

pub(super) struct Plan {
    lightning: Ledger,
    bark: Option<Ledger>,
    id: String,
}

impl Plan {
    fn target(&self) -> &Ledger {
        self.bark.as_ref().unwrap_or(&self.lightning)
    }

    pub(super) fn public(&self) -> Value {
        dict([
            ("id", s(self.id.as_str())),
            ("lightning_wallet", s(self.lightning.label.as_str())),
            ("target_wallet", s(self.target().label.as_str())),
            ("archive_lightning", Value::Bool(self.bark.is_some())),
            (
                "payments",
                Value::Int(
                    (self.lightning.count + self.bark.as_ref().map_or(0, |w| w.count)).into(),
                ),
            ),
        ])
    }
}

pub(super) fn plan(
    conn: &Connection,
    profile: &str,
    backend: &str,
    server: &str,
    store: &str,
    routes: &[Value],
) -> Result<Option<Plan>> {
    let mut lightning: Option<Ledger> = None;
    let mut bark = None;
    let mut digest = Sha256::new();
    let version: i64 = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id=?",
            [profile],
            |row| row.get(0),
        )
        .map_err(crate::database_error)?;
    digest.update(serde_json::json!([profile, backend, server, store, version]).to_string());
    for r in routes.iter().filter(|r| field(r, "store_id") == &s(store)) {
        let method = or_text(field(r, "payment_method_id"));
        let slot = if method == methods::BARK_PAYMENT_METHOD_ID {
            &mut bark
        } else if methods::ledger_group(&method).as_deref() == Some("lightning") {
            &mut lightning
        } else {
            continue;
        };
        if field(r, "action") == &s("provenance_only") {
            continue;
        }
        if field(r, "action") != &s("payment_ledger")
            || truthy(field(r, "deprecated"))
            || field(r, "backend") != &s(backend)
        {
            return Ok(None);
        }
        let id = or_text(field(r, "wallet_id"));
        if let Some(previous) = slot.as_ref() {
            if previous.id != id {
                return Ok(None);
            }
            continue;
        }
        let (raw, awaiting_reset): (String, bool) = conn
            .query_row(
                "SELECT w.config_json, EXISTS(SELECT 1 FROM book_reset_transactions r
                 WHERE r.profile_id=w.profile_id AND r.wallet_id=w.id)
                 FROM wallets w WHERE w.profile_id=? AND w.id=? AND w.kind='custom'",
                [profile, &id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(crate::database_error)?;
        // Reset decisions can only rebind in the original wallet.
        if awaiting_reset {
            return Ok(None);
        }
        let config: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        let ids = ledger::payment_method_ids(&config);
        if ids.is_empty()
            || ids
                .iter()
                .any(|m| methods::ledger_group(m) != methods::ledger_group(&method))
        {
            return Ok(None);
        }
        let label = or_text(field(r, "wallet"));
        digest.update(serde_json::json!([id, label, raw]).to_string());
        let transactions = rows(conn, "SELECT t.id,t.fingerprint,t.external_id,t.payment_hash,t.amount,t.fee,t.direction,t.excluded,
             EXISTS(SELECT 1 FROM import_batch_transactions b WHERE b.transaction_id=t.id) AS from_file
             FROM transactions t WHERE t.profile_id=? AND t.wallet_id=? ORDER BY t.id", [profile,&id])?;
        // Exclusions are wallet-specific. Importing into a different wallet
        // could silently reintroduce a payment or a separate fee leg.
        if transactions
            .iter()
            .any(|t| truthy(field(t, "from_file")) || truthy(field(t, "excluded")))
        {
            return Ok(None);
        }
        let count = transactions.len() as i64;
        digest.update(
            kassiber_pyjson::dumps(&Value::List(transactions), &Default::default())
                .map_err(|e| AppError::new("internal_error", e.to_string()))?,
        );
        *slot = Some(Ledger {
            id,
            label,
            config,
            count,
        });
    }
    Ok(lightning.map(|lightning| Plan {
        lightning,
        bark,
        id: digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    }))
}

fn conflict() -> AppError {
    AppError::new(
        "bark_migration_conflict",
        "The Bark conversion plan no longer matches this store",
    )
    .with_hint("Check the key and stores again and review the current ledgers.")
}

// A standalone refresh can correct payment evidence without changing the
// ledgers or the book's journal version. Compare the stored rows across
// all keys for this store, even for two writes within the same second.
fn store_evidence(conn: &Connection, profile: &str, store: &str) -> Result<[u8; 32]> {
    use kassiber_store::rusqlite::types::ValueRef;
    let mut statement = conn
        .prepare("SELECT * FROM btcpay_provenance_records WHERE profile_id=? AND store_id=? ORDER BY stable_key")
        .map_err(crate::database_error)?;
    let columns = statement.column_count();
    let mut rows = statement
        .query([profile, store])
        .map_err(crate::database_error)?;
    let mut digest = Sha256::new();
    while let Some(row) = rows.next().map_err(crate::database_error)? {
        for index in 0..columns {
            let value = row.get_ref(index).map_err(crate::database_error)?;
            digest.update([value.data_type() as u8]);
            match value {
                ValueRef::Null => {}
                ValueRef::Integer(n) => digest.update(n.to_le_bytes()),
                ValueRef::Real(f) => digest.update(f.to_le_bytes()),
                ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                    digest.update(bytes.len().to_le_bytes());
                    digest.update(bytes);
                }
            }
        }
    }
    Ok(digest.finalize().into())
}

// A ledger can be empty or stale. Include payments first seen in this
// refresh before retiring its route, even if every old row was preserved.
fn covers_payments(
    conn: &Connection,
    profile: &str,
    store: &str,
    plan: &Plan,
    movements: &[bark::Record],
) -> Result<bool> {
    let mut principals = BTreeMap::new();
    for movement in movements.iter().filter(|m| m.part == bark::PART_PRINCIPAL) {
        if principals.insert(movement.id.as_str(), movement).is_some() {
            return Ok(false);
        }
    }
    for source in std::iter::once(&plan.lightning).chain(&plan.bark) {
        let ids = ledger::payment_method_ids(&source.config);
        let lightning = ids
            .iter()
            .any(|id| methods::ledger_group(id).as_deref() == Some("lightning"));
        let (payments, _) = ledger::records(conn, profile, store, &ids)?;
        // Adoption has already moved any ledger rows to the target. Only
        // payments still booked outside that wallet can be held back.
        let (expected, _) =
            ledger::split_tracked_elsewhere(conn, profile, &plan.target().id, payments)?;
        for payment in expected {
            let key = or_text(row_field(&payment, "id"));
            let Some(movement) = principals.get(key.as_str()) else {
                return Ok(false);
            };
            let hash = or_text(row_field(&payment, "payment_hash"));
            if row_field(&payment, "asset") != &s("BTC")
                || row_field(&payment, "direction") != &s(movement.direction)
                || row_field(&payment, "amount") != &s(msat_to_btc(movement.amount_msat))
                || (lightning && hash.is_empty())
                || (!hash.is_empty()
                    && !movement
                        .payment_hash
                        .as_deref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(&hash)))
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) struct Request<'a> {
    pub workspace: &'a str,
    pub profile: &'a str,
    pub backend: &'a str,
    pub store: &'a str,
    pub store_name: Option<String>,
    pub id: &'a str,
    pub kind: &'a str,
    pub args: &'a Value,
}

pub(super) fn apply(env: &Env<'_>, request: Request<'_>) -> Result<Value> {
    let Request {
        workspace,
        profile,
        backend,
        store,
        store_name,
        id,
        kind,
        args,
    } = request;
    let conn = env.conn;
    let instance = super::connect::existing(env, backend)?;
    let server = instance.backend["url"].as_str().ok_or_else(conflict)?;
    let checked = || -> Result<Plan> {
        let mut backends = env.backends.clone();
        backends.merge(conn)?;
        if backends.resolve_configured(conn, Some(backend))? != instance.backend {
            return Err(conflict());
        }
        let names = setup::same_server_backends(&backends, Some(server))?;
        let routes = setup::existing_routes(conn, profile, &names)?;
        plan(conn, profile, backend, server, store, &routes)?
            .filter(|p| p.id == id)
            .ok_or_else(conflict)
    };
    let read =
        crate::freshness::execution::BarkRead::capture(conn, profile, &checked()?.target().id)?;
    let evidence = store_evidence(conn, profile, store)?;
    let (client, grant) = env.client(kind, args, &instance.backend, None)?;
    let reads = fetch::Reads {
        client: &client,
        consent: &grant.0,
        deadline: super::connect::deadline(),
        progress: None,
    };
    let store_id = PyStr::from(store);
    let (invoices, _) = fetch::invoice_provenance(reads, &store_id, PAGE_SIZE, &Value::Null)?;
    let (payouts, meta) = fetch::payouts(reads, &store_id)?;
    if field(&meta, "payouts_available") != &Value::Bool(true) {
        return Err(AppError::new(
            "unavailable",
            "Bark conversion requires access to this store's payouts",
        ));
    }
    let (rows, pages) =
        fetch::bark_wallet_rows(reads, &store_id, PAGE_SIZE, &Value::Null, &|row| {
            bark::records(row, store).map(|_| ())
        })?;
    let mut batch = bark::Batch::from_rows(&rows, store)?;
    let mut hashes = std::collections::BTreeSet::new();
    for movement in &batch.records {
        if let Some(hash) = &movement.payment_hash {
            if !hashes.insert((movement.direction, hash.to_ascii_lowercase())) {
                return Err(AppError::new(
                    "bark_migration_conflict",
                    "Bark returned multiple movements for one Lightning payment",
                ));
            }
        }
    }
    let lock = WriteLock::begin(conn, "btcpay_convert_bark").map_err(crate::database_error)?;
    let plan = checked()?;
    read.check(&lock)?;
    if store_evidence(&lock, profile, store)? != evidence {
        return Err(conflict());
    }
    let target = plan.target();
    let label = crate::groups::groups(&lock, profile)?
        .into_iter()
        .find(|g| g.backend == backend && g.store_id == store)
        .and_then(|g| g.label)
        .or(store_name);
    let scope = kassiber_transactions::Scope {
        workspace_id: workspace,
        profile_id: profile,
    };
    let mut provenance = records::upsert_provenance(&lock, &scope, backend, &invoices)?;
    records::upsert_payouts(&lock, &scope, backend, &payouts)?;
    bark::require_book_network(&lock, profile, store)?;
    let wallet = setup::wallet_get(&lock, profile, &target.id)?;
    let sync = Scope {
        workspace_id: workspace,
        profile_id: profile,
        wallet: &wallet,
    };
    let (_, _, kept, moved) = import_bark(
        &lock,
        &sync,
        backend,
        store,
        &mut batch,
        Some(&target.config),
    )?;
    if !covers_payments(&lock, profile, store, &plan, &batch.records)?
        || kept != target.count
        || moved
            != if plan.bark.is_some() {
                plan.lightning.count
            } else {
                0
            }
    {
        return Err(AppError::new("bark_migration_conflict","Bark history does not account for every payment in the selected ledgers")
            .with_hint("Check for missing payments or a separate Lightning wallet. The ledgers have been left unchanged."));
    }
    if plan.bark.is_some() {
        let empty: bool = lock
            .query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM transactions WHERE wallet_id=?)",
                [&plan.lightning.id],
                |row| row.get(0),
            )
            .map_err(crate::database_error)?;
        if !empty {
            return Err(conflict());
        }
        // Retire the sync route so a refresh cannot recreate a second balance.
        setup::wallet_update(
            &lock,
            profile,
            &plan.lightning.id,
            serde_json::json!({"deprecated":true}),
            [
                "backend",
                "sync_source",
                "store_id",
                "source_mode",
                "payment_method_id",
                "payment_method_ids",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        )?;
    }
    setup::delete_account_route(
        &lock,
        profile,
        backend,
        store,
        methods::BARK_PAYMENT_METHOD_ID,
    )?;
    let mut accounts = Vec::new();
    for method in ledger::payment_method_ids(&plan.lightning.config) {
        accounts.push(records::upsert_account_route(
            &lock,
            &scope,
            backend,
            store,
            &method,
            label.as_deref(),
        )?);
    }
    records::record_store_sync(
        &lock,
        profile,
        backend,
        store,
        None,
        (Some(invoices.len() as i64), Some(payouts.len() as i64)),
    )?;
    crate::sync::btcpay::receipts(
        &lock,
        &sync,
        backend,
        store,
        commercial::ReceiptSync::Fetched,
        &mut provenance,
    )?;
    commercial::execute(&lock, &scope, &commercial::Command::Suggest { limit: 500 })?;
    // Conversion has already fetched and applied the complete wallet history.
    // Publish the same sync time as a normal refresh in this transaction.
    let timestamp = crate::lifecycle::now(&lock)?;
    let checkpoint = serde_json::json!({
        "backend":{"kind":"btcpay","name":backend},
        "store_id":store,
        "payment_method_id":methods::BARK_PAYMENT_METHOD_ID,
        "btcpay_pages":kassiber_custody::codec::to_json(field(&pages,"btcpay_pages")),
        "btcpay_pagination":kassiber_custody::codec::to_json(field(&pages,"btcpay_pagination")),
    });
    crate::publication::mark_synced(
        &lock,
        &crate::publication::Synced {
            profile_id: profile,
            wallet_id: &target.id,
            wallet_label: &target.label,
            checkpoint: Some(&checkpoint),
            partial_success: false,
            degraded_reason: None,
            blocking_reports: false,
            timestamp: &timestamp,
            updated_at: &timestamp,
        },
    )?;
    let wallet = setup::wallet_get(&lock, profile, &target.id)?;
    lock.commit().map_err(crate::database_error)?;
    Ok(dict([
        ("mode", s("account")),
        ("backend", instance.safe),
        ("wallet", wallet.clone()),
        ("wallets", Value::List(vec![wallet.clone()])),
        ("wallet_sources", Value::List(vec![wallet])),
        ("payment_ledgers", Value::List(vec![])),
        ("account_routes", Value::List(accounts)),
        ("provenance", Value::List(vec![provenance])),
        ("bark_conversion", plan.public()),
    ]))
}
