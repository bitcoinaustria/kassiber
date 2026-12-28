//! Which wallets Kassiber brings up to date by itself, instead of telling the
//! user to sync them. Only wallets that synced before, and only from a server
//! the user chose: a default Kassiber merely seeded is no choice.
//!
//! This is a local read. The sync itself is one nobody waits for
//! (`Consent::live_update`): it ends for anything the user does and leaves
//! nothing behind unless it succeeds.
use crate::{database_error, live::ROUTE, publication::row::or_text, sync};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_setup::backends::Config;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// A wallet that is due, bound to its settings and its server as they are now.
pub struct Due {
    pub wallet: String,
    pub binding: String,
}

/// The active book's wallets that are due: their last sync failed or was cut
/// off, it is a day old, or a payment waits for its confirmation and a new
/// block is likely. Paused wallets and servers that asked for a pause wait.
pub fn due(conn: &Connection, config: &Config) -> Result<Vec<Due>, AppError> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = get(&context, "profile_id").map(py_str).unwrap_or_default();
    let Some(book) = sync::database_identity(conn)? else {
        return Ok(Vec::new());
    };
    let mut merged = config.clone();
    merged.merge(conn)?;
    let default = merged.graph_runtime().chosen_default(conn)?;
    let mut statement = conn
        .prepare(
            "SELECT w.id,w.kind,w.config_json FROM wallets w JOIN freshness_source_states f
             ON f.profile_id=w.profile_id AND f.source_key='onchain_wallet:' || w.id
             WHERE w.profile_id=?1 AND f.paused=0 AND f.last_success_at IS NOT NULL
             AND NOT coalesce(julianday(f.rate_limited_until)>julianday('now'),0)
             AND (f.blocking_reports<>0 OR f.status='failed'
               OR julianday(f.last_success_at)<julianday('now','-1 day')
               OR julianday(f.last_success_at)<julianday('now','-10 minutes') AND EXISTS(
                 SELECT 1 FROM journal_quarantines q JOIN transactions t ON t.id=q.transaction_id
                 WHERE q.profile_id=?1 AND t.wallet_id=w.id
                 AND q.reason IN ('pending_onchain_confirmation','conflicting_spend')))
             ORDER BY f.last_success_at,w.id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(database_error)?;
    let mut due = Vec::new();
    for row in rows {
        let (wallet, kind, raw) = row.map_err(database_error)?;
        let Ok(settings) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if !sync::only_from_a_server(&kind, &settings) {
            continue;
        }
        let Some(named) = crate::freshness::sources::onchain_backend_selection(&kind, &raw) else {
            continue;
        };
        let Ok(backend) = sync::resolve_backend(conn, config, &named) else {
            continue;
        };
        let chosen = !named.is_empty()
            || default.is_some()
            || backend["infrastructure_owner"].as_str() == Some("self");
        if !chosen
            || !matches!(
                backend["kind"].as_str(),
                Some("electrum" | "esplora" | "bitcoinrpc")
            )
        {
            continue;
        }
        let covered = json!([
            "upkeep-v1",
            or_text(&book),
            profile,
            wallet,
            raw,
            ROUTE.map(|key| &backend[key]),
        ]);
        due.push(Due {
            wallet,
            binding: Sha256::digest(covered.to_string())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        });
    }
    Ok(due)
}
