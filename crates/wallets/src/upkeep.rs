//! Which wallets Kassiber brings up to date by itself, instead of telling the
//! user to sync them. Only wallets that synced before, and only from a server
//! the user chose: a default Kassiber merely seeded is no choice. BTCPay
//! stores and Lightning nodes are read again over the access the user saved.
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
    /// Only reading its whole history again helps.
    pub full: bool,
}

/// The stored sync state cannot be read any more; only a full scan rebuilds it.
const REBUILD: &str = "(f.blocking_reports<>0 OR f.status='failed')
  AND f.last_error_code='observer_state_rebuild_required'";

/// The wallets whose payments a source-of-funds report could not follow,
/// because they were synced before Kassiber recorded which inputs were its own:
/// `{wallet id: since when}`, kept by the app's own assembly
/// (`source_funds_assemble`). A full scan records them. One is enough: what it
/// does not answer, no other one will.
pub fn unrecorded_key(profile: &str) -> String {
    format!("source_funds_unrecorded.{profile}")
}

const UNRECORDED: &str = "EXISTS(SELECT 1 FROM settings c,json_each(c.value) n
  WHERE c.key='source_funds_unrecorded.'||w.profile_id AND json_valid(c.value) AND n.key=w.id
  AND NOT EXISTS(SELECT 1 FROM freshness_jobs j WHERE j.profile_id=w.profile_id
    AND j.source_key=f.source_key AND j.status='done'
    AND instr(j.payload_json,'\"force_full\"')>0
    AND julianday(j.updated_at)>=julianday(n.value)))";

/// The active book's wallets that are due: their last sync failed or was cut
/// off, it is a day old, a payment waits for its confirmation and a new block
/// is likely, or its history has to be read again in `full`. Paused wallets and servers that asked for a pause wait.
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
        .prepare(&format!(
            "SELECT id,kind,config_json,rebuild,unrecorded FROM (
             SELECT w.id,w.kind,w.config_json,f.last_success_at,
               coalesce({REBUILD},0) AS rebuild,coalesce({UNRECORDED},0) AS unrecorded,
               (f.blocking_reports<>0 OR f.status='failed'
               OR julianday(f.last_success_at)<julianday('now','-1 day')
               OR julianday(f.last_success_at)<julianday('now','-10 minutes') AND EXISTS(
                 SELECT 1 FROM journal_quarantines q JOIN transactions t ON t.id=q.transaction_id
                 WHERE q.profile_id=?1 AND t.wallet_id=w.id
                 AND q.reason IN ('pending_onchain_confirmation','conflicting_spend'))) AS old
             FROM wallets w JOIN freshness_source_states f
             ON f.profile_id=w.profile_id AND f.source_key='onchain_wallet:' || w.id
             WHERE w.profile_id=?1 AND f.paused=0 AND f.last_success_at IS NOT NULL
             AND NOT coalesce(julianday(f.rate_limited_until)>julianday('now'),0)
             ) WHERE old OR unrecorded ORDER BY last_success_at,id",
        ))
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, bool>(4)?,
            ))
        })
        .map_err(database_error)?;
    let covers = |wallet: &str, raw: &str, servers: &[Value]| {
        let mut covered = json!(["upkeep-v1", or_text(&book), profile, wallet, raw]);
        for server in servers {
            let route = ROUTE.map(|key| &server[key]);
            covered.as_array_mut().expect("array").push(json!(route));
        }
        Sha256::digest(covered.to_string())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    // The on-chain server a wallet syncs from, unless Kassiber merely seeded it.
    let onchain = |kind: &str, raw: &str| -> Option<Value> {
        let named = crate::freshness::sources::onchain_backend_selection(kind, raw)?;
        let backend = sync::resolve_backend(conn, config, &named).ok()?;
        let chosen = !named.is_empty()
            || default.is_some()
            || backend["infrastructure_owner"].as_str() == Some("self");
        let reads = matches!(
            backend["kind"].as_str(),
            Some("electrum" | "esplora" | "bitcoinrpc")
        );
        (chosen && reads).then_some(backend)
    };
    let mut due = Vec::new();
    for row in rows {
        let (wallet, kind, raw, rebuild, unrecorded) = row.map_err(database_error)?;
        let Ok(settings) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if !sync::only_from_a_server(&kind, &settings) {
            continue;
        }
        if let Some(server) = onchain(&kind, &raw) {
            due.push(Due {
                binding: covers(&wallet, &raw, &[server]),
                full: rebuild || unrecorded,
                wallet,
            });
        }
    }
    for (wallet, kind, raw, overdue, behind) in services(conn, &profile)? {
        let Ok(settings) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        // Its other source synced: the payments of its stores still did not.
        let stores = settings["btcpay_provenance"].as_array();
        if !overdue && !(behind && stores.is_some_and(|stores| !stores.is_empty())) {
            continue;
        }
        let Some(names) = service_backends(&kind, &settings) else {
            continue;
        };
        // Its saved access could go to an address it never synced with.
        if names.iter().any(|name| config.overridden(name)) {
            continue;
        }
        // The user entered each of these with its own key or access.
        let Ok(mut servers) = (names.iter())
            .map(|name| sync::resolve_backend(conn, config, name))
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        // Its own addresses are read as well: that server counts like any other.
        if crate::freshness::sources::onchain_backend(&kind, &raw).is_some() {
            match onchain(&kind, &raw) {
                Some(server) => servers.push(server),
                None => continue,
            }
        }
        due.push(Due {
            binding: covers(&wallet, &raw, &servers),
            full: false,
            wallet,
        });
    }
    Ok(due)
}

/// The BTCPay stores and Lightning nodes a wallet reads, by name.
fn service_backends(kind: &str, config: &Value) -> Option<Vec<String>> {
    let set = |key: &str| config.get(key).is_some_and(crate::descriptors::truthy);
    if set("deprecated") || set("source_file") {
        return None;
    }
    let mut names = Vec::new();
    if set("sync_source") || matches!(kind, "coreln" | "lnd") {
        names.push(config["backend"].as_str()?.to_owned());
    }
    for route in config["btcpay_provenance"].as_array().into_iter().flatten() {
        names.push(route["backend"].as_str()?.to_owned());
    }
    (!names.is_empty()).then_some(names)
}

/// Wallets with another source than a chain server that are due: synced
/// before from the same store or node with the access saved now. `overdue`: a
/// day ago, or with a source that failed since. `behind`: only its stores'
/// payments were read longer ago than that.
type Service = (String, String, String, bool, bool);

fn services(conn: &Connection, profile: &str) -> Result<Vec<Service>, AppError> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT id,kind,config_json,
               coalesce(failed,0) OR julianday(synced)<julianday('now','-1 day') AS overdue,
               coalesce(behind,0) AS behind FROM (
             SELECT w.id,w.kind,w.config_json,
               json_extract(w.config_json,'$.last_synced_at') AS synced,
               {} AS moved,
               (SELECT max(f.blocking_reports<>0 OR f.status='failed')
                FROM freshness_source_states f WHERE f.profile_id=w.profile_id
                AND f.source_key LIKE '%:'||w.id) AS failed,
               (SELECT julianday(f.last_success_at)<julianday('now','-1 day')
                FROM freshness_source_states f WHERE f.profile_id=w.profile_id
                AND f.source_key='btcpay_provenance:'||w.id) AS behind,
               (SELECT max(f.paused<>0 OR coalesce(
                  julianday(f.rate_limited_until)>julianday('now'),0))
                FROM freshness_source_states f WHERE f.profile_id=w.profile_id
                AND f.source_key LIKE '%:'||w.id) AS waits
             FROM wallets w WHERE w.profile_id=?1 AND json_valid(w.config_json)) s
             WHERE synced IS NOT NULL AND NOT moved AND NOT coalesce(waits,0)
             AND NOT EXISTS(SELECT 1 FROM backends b
               WHERE instr(lower(s.config_json),'\"'||lower(b.name)||'\"')>0
               AND julianday(b.updated_at)>julianday(synced))
             AND (overdue OR behind)
             ORDER BY synced,id",
            crate::lifecycle::service_changed("json_extract(w.config_json,'$.last_synced_at')"),
        ))
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .map_err(database_error)?;
    rows.collect::<Result<_, _>>().map_err(database_error)
}
