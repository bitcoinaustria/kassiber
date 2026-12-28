//! Python's Bitcoin Core adapter (`bitcoinrpc_sync_adapter`): one watch-only
//! node wallet per Kassiber wallet, ranged descriptor or address imports with
//! a rescan, then the wallet's transaction details and outputs. Every request
//! goes through `CoreClient` under the fetch's grant; the node never receives
//! key material (`CoreClient` refuses it).
use super::*;
use crate::bitcoin_records::{self, sorted_json};
use kassiber_chain::{split, CoreClient};
use kassiber_pydecimal::{Context as DecimalContext, Decimal, Rounding};
use serde_json::Map;
use sha2::{Digest, Sha256};
use std::time::Duration;

const ATTESTATION_VERSION: u64 = 1;
const GRAPH_NORMALIZATION_VERSION: u64 = 3;
const CONTEXT: DecimalContext = DecimalContext::RP2;

fn app(message: impl Into<String>) -> AppError {
    AppError::new("app_error", message)
}
fn unexpected(message: &str) -> AppError {
    AppError::new("bitcoinrpc_unexpected_response", message).retryable(true)
}

/// `backend_value`: the first non-blank value among `keys`.
fn backend_value(backend: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        backend
            .get(*key)
            .filter(|v| !v.is_null())
            .map(descriptors::text)
            .map(|v| kassiber_pytext::strip(&v).to_owned())
            .filter(|v| !v.is_empty())
    })
}

/// `msat.dec`: `Decimal(str(value))`, with JSON floats spelled as Python's
/// `repr` and a default for `None` or `""`.
fn dec(value: &Value, default: &str) -> Result<Decimal> {
    let text = match value {
        Value::Null => default.to_owned(),
        Value::String(s) if s.is_empty() => default.to_owned(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(n) => {
            let raw = n.to_string();
            if raw.contains(['.', 'e', 'E']) {
                let float: f64 = raw.parse().map_err(|_| invalid_decimal(value))?;
                kassiber_pyjson::dumps(&kassiber_pyjson::Value::Float(float), &Default::default())
                    .map_err(|_| invalid_decimal(value))?
            } else {
                raw
            }
        }
        other => other.to_string(),
    };
    text.parse().map_err(|_| invalid_decimal(value))
}
fn invalid_decimal(value: &Value) -> AppError {
    app(format!(
        "Invalid decimal value: {}",
        descriptors::text(value)
    ))
}
fn decimal_json(value: &Decimal) -> Value {
    json!(value.to_string())
}

/// `timestamp_to_iso(value, default)`.
fn iso(value: &Value) -> Result<Option<String>> {
    bitcoin_records::timestamp(value)
}

/// `sanitize_wallet_segment`.
fn segment(value: &str) -> String {
    let text = kassiber_pytext::lower(kassiber_pytext::strip(value));
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "kassiber".into()
    } else {
        trimmed.into()
    }
}

fn digest(value: &Value) -> Result<String> {
    // `json.dumps(payload, sort_keys=True, separators=(",", ":"))`.
    let py = kassiber_pytext::loads(&value.to_string()).map_err(|_| unexpected("Invalid JSON"))?;
    let text = kassiber_pyjson::dumps(
        &py,
        &kassiber_pyjson::Options::new()
            .sort_keys(true)
            .separators(",", ":")
            .ensure_ascii(true),
    )
    .map_err(|_| unexpected("Invalid JSON"))?;
    Ok(Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// `_int_mapping`: non-negative integer values by string key.
fn int_mapping(value: &Value) -> BTreeMap<String, i64> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, raw)| {
            crate::scan::integer(raw)
                .and_then(|n| i64::try_from(n).ok())
                .filter(|n| *n >= 0)
                .map(|n| (key.clone(), n))
        })
        .collect()
}

/// `_highest_used_branch_index`.
fn highest_index(highest: &Value, branch: u32) -> Option<i64> {
    if !highest.is_object() {
        return None;
    }
    let value = highest.get(branch.to_string()).unwrap_or(&Value::Null);
    crate::scan::integer(value)
        .and_then(|n| i64::try_from(n).ok())
        .filter(|n| *n >= 0)
}

/// `_merge_highest_used`.
fn merge_highest(highest: &mut Map<String, Value>, target: &Value) {
    let branch = descriptors::text(target.get("branch_index").unwrap_or(&json!(0)));
    let index = if descriptors::truthy(&target["address_index"]) {
        crate::scan::integer(&target["address_index"])
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(0)
    } else {
        0
    };
    let previous = highest
        .get(&branch)
        .filter(|v| descriptors::truthy(v))
        .and_then(crate::scan::integer)
        .and_then(|n| i64::try_from(n).ok())
        .unwrap_or(-1);
    highest.insert(branch, json!(previous.max(index)));
}

/// `str(detail.get("category") or "").lower()`.
fn category(detail: &Value) -> String {
    if descriptors::truthy(&detail["category"]) {
        kassiber_pytext::lower(&descriptors::text(&detail["category"]))
    } else {
        String::new()
    }
}
/// `_bitcoinrpc_detail_is_retracted`.
fn retracted(detail: &Value) -> bool {
    category(detail) == "orphan"
        || crate::scan::integer(&detail["confirmations"]).is_some_and(|n| n < 0.into())
}
fn detail_txid(detail: &Value) -> String {
    kassiber_pytext::lower(kassiber_pytext::strip(&descriptors::text(&detail["txid"])))
}

/// The node, its long-running import client, and this fetch's grant.
pub(super) struct Node<'a> {
    client: CoreClient,
    import: CoreClient,
    consent: &'a Consent,
    deadline: Instant,
    control: &'a dyn Control,
    backend: &'a Value,
}

impl<'a> Node<'a> {
    pub(super) fn new(
        backend: &'a Value,
        transport: &Backend,
        gate: &Gate,
        version: &str,
        consent: &'a Consent,
        deadline: Instant,
        control: &'a dyn Control,
    ) -> Self {
        // `bitcoinrpc_import_timeout`: at least 30 minutes for a rescan.
        let import_timeout = transport.timeout().max(Duration::from_secs(1800));
        Self {
            client: CoreClient::new(transport.clone(), gate.clone(), version),
            import: CoreClient::new(
                transport.clone().with_timeout(import_timeout),
                gate.clone(),
                version,
            ),
            consent,
            deadline,
            control,
            backend,
        }
    }

    fn call(&self, method: &str, params: Value, wallet: Option<&str>) -> Result<Value> {
        self.client.call_checked(
            method,
            Some(&params),
            wallet,
            Some(self.consent),
            self.deadline,
            &|| self.control.check(self.deadline),
        )
    }

    fn batch(
        &self,
        requests: &[(&str, Value)],
        wallet: Option<&str>,
    ) -> Result<Vec<Result<Value>>> {
        self.client
            .batch_call_checked(requests, wallet, Some(self.consent), self.deadline, &|| {
                self.control.check(self.deadline)
            })
    }

    /// Batched optional prefetch: preserves completed chunks and maps
    /// recoverable outer transport/protocol failures to `None` slots (so
    /// callers can distinguish per-item RPC errors from unattempted/transport
    /// failures), while still propagating cancellation, stale-context,
    /// deadline, offline, gate, validation, and HTTP 401/403 authorization
    /// errors.
    fn batch_optional(
        &self,
        requests: &[(&str, Value)],
        wallet: Option<&str>,
    ) -> Result<Vec<Option<Result<Value>>>> {
        let mut out = Vec::with_capacity(requests.len());
        let chunk_size = if kassiber_net::is_taped() {
            1
        } else {
            self.client.backend().batch_size().clamp(1, 100)
        };
        for chunk in requests.chunks(chunk_size) {
            match self.batch(chunk, wallet) {
                Ok(replies) => out.extend(replies.into_iter().map(Some)),
                Err(error) => {
                    self.control.check(self.deadline)?;
                    let auth_denied = error.code == "app_error"
                        && (error.message.starts_with("HTTP 401 ")
                            || error.message.starts_with("HTTP 403 "));
                    if auth_denied
                        || matches!(
                            error.code.as_str(),
                            "cancelled"
                                | "stale_context"
                                | "interaction_required"
                                | "network_egress_disabled"
                                | "validation"
                        )
                    {
                        return Err(error);
                    }
                    out.resize_with(requests.len(), || None);
                    break;
                }
            }
        }
        Ok(out)
    }

    fn name(&self) -> String {
        descriptors::text(&self.backend["name"])
    }

    /// `bitcoinrpc_ensure_watchonly_wallet_state`.
    fn wallet(&self, wallet_id: &str) -> Result<(String, bool)> {
        let name = backend_value(self.backend, &["wallet"]).unwrap_or_else(|| {
            let prefix = backend_value(self.backend, &["walletprefix", "wallet_prefix"])
                .unwrap_or_else(|| "kassiber".into());
            format!("{}-{}", segment(&prefix), segment(wallet_id))
        });
        let loaded = self.call("listwallets", json!([]), None)?;
        if loaded
            .as_array()
            .is_some_and(|names| names.contains(&json!(name)))
        {
            return Ok((name, false));
        }
        let load = match self.call("loadwallet", json!([name, true]), None) {
            Ok(_) => return Ok((name, false)),
            Err(error) => error,
        };
        for params in [
            json!([name, true, true, "", false, true, true]),
            json!([name, true, true, "", false, true]),
            json!([name, true, true]),
        ] {
            if self.call("createwallet", params, None).is_ok() {
                return Ok((name, true));
            }
        }
        Err(app(format!(
            "Unable to load or create Bitcoin Core wallet '{name}' for backend '{}'. Last load error: {}",
            self.name(),
            load.message
        )))
    }

    fn blockchain_info(&self) -> Result<Value> {
        let info = self.call("getblockchaininfo", json!([]), None)?;
        if !info.is_object() {
            return Err(unexpected(
                "Bitcoin Core getblockchaininfo returned an unexpected payload",
            ));
        }
        Ok(info)
    }

    /// `bitcoinrpc_prune_coverage`.
    fn coverage(&self, birthday: i64) -> Result<Value> {
        let info = self.blockchain_info()?;
        self.coverage_of(&info, birthday)
    }

    fn coverage_of(&self, info: &Value, birthday: i64) -> Result<Value> {
        let pruned = descriptors::truthy(&info["pruned"]);
        let birthday_iso = if birthday > 0 {
            iso(&json!(birthday))?
        } else {
            None
        };
        let mut coverage = json!({"pruned": pruned, "pruneheight": null, "earliest_retained_at": null,
            "birthday": birthday_iso, "rescan_start_at": null, "rescan_start_height": null,
            "birthday_covered": if pruned {Value::Null} else {json!(true)},
            "rescan_possible": if pruned {Value::Null} else {json!(true)}});
        if !pruned {
            return Ok(coverage);
        }
        let Some(height) = crate::scan::integer(&info["pruneheight"]) else {
            return Ok(coverage);
        };
        coverage["pruneheight"] = serde_json::from_str(&height.to_string()).unwrap_or(Value::Null);
        let time = self
            .call("getblockhash", json!([coverage["pruneheight"]]), None)
            .and_then(|hash| self.call("getblockheader", json!([hash]), None))
            .ok()
            .filter(Value::is_object)
            .and_then(|header| {
                if descriptors::truthy(&header["time"]) {
                    crate::scan::integer(&header["time"]).and_then(|n| i64::try_from(n).ok())
                } else {
                    Some(0)
                }
            })
            .unwrap_or(0);
        if time > 0 {
            coverage["earliest_retained_at"] = json!(iso(&json!(time))?);
        }
        if birthday <= 0 {
            return Ok(coverage);
        }
        // Core starts a timestamp import up to two hours early.
        coverage["rescan_start_at"] = json!(iso(&json!((birthday - 7200).max(0)))?);
        Ok(coverage)
    }

    /// Check every sync, including incremental reads of an attested wallet.
    /// Reuse this snapshot if an import also needs pruning information.
    fn ready_chain(&self, network: &str) -> Result<Value> {
        let info = self.blockchain_info()?;
        let chain = info["chain"].as_str().unwrap_or_default();
        if chain != network {
            return Err(AppError::new(
                "backend_network_mismatch",
                format!(
                    "Bitcoin Core backend '{}' follows the '{chain}' chain, but this wallet is on {network}",
                    self.name()
                ),
            )
            .with_hint("Point the backend at a node on the wallet's network, or use a backend saved for that network.")
            .with_details(details(json!({"backend_chain": chain, "wallet_network": network}))));
        }
        let ready = if backend_value(self.backend, &["url"]).as_deref()
            == Some(kassiber_setup::core_credentials::MANAGED_URL)
        {
            kassiber_setup::core_credentials::managed_tip_ready(&info)
        } else {
            kassiber_chain::core_tip_ready(&info)
        };
        if !ready {
            return Err(AppError::new(
                "bitcoinrpc_syncing",
                "Bitcoin Core has not confirmed that it has caught up",
            )
            .with_hint("Check the node's sync progress in Settings → Bitcoin, then sync this wallet again once Core has caught up.")
            .retryable(true));
        }
        Ok(info)
    }

    fn require_coverage(&self, birthday: i64, info: &Value) -> Result<()> {
        let coverage = self.coverage_of(info, birthday)?;
        if coverage["pruned"] == true && birthday <= 0 {
            return Err(AppError::new(
                "bitcoinrpc_birthday_required",
                "A wallet birthday is required when Bitcoin Core is pruned",
            )
            .with_hint("Set the wallet's real first-use date, or use an unpruned Core node or archival backend.")
            .with_details(details(json!({"pruneheight": coverage["pruneheight"],
                "earliest_retained_at": coverage["earliest_retained_at"]}))));
        }
        Ok(())
    }

    /// `_raise_bitcoinrpc_import_failure`.
    fn import_failure(&self, birthday: i64, operation: &str, failure: &Value) -> AppError {
        // Core's result text is the server's: withhold what the request
        // carried (`_bitcoinrpc_credentials`).
        let value = |key: &str| match self.backend.get(key) {
            Some(Value::String(text)) => kassiber_pytext::strip(text).to_owned(),
            Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.to_string(),
            _ => String::new(),
        };
        let mut credentials = kassiber_credentials::backend_credentials(value);
        if let (Some(user), Some(password)) = (
            backend_value(self.backend, &["username", "rpcuser", "rpc_user"]),
            backend_value(self.backend, &["password", "rpcpassword", "rpc_password"]),
        ) {
            credentials.extend(kassiber_credentials::authorization_credentials(&format!(
                "Basic {}",
                kassiber_chain::encode_base64(format!("{user}:{password}").as_bytes())
            )));
        }
        let text = kassiber_credentials::withhold_credentials(
            &sorted_json(failure).unwrap_or_default(),
            credentials,
        );
        let normalized = text.to_lowercase();
        if normalized.contains("rescan")
            && (normalized.contains("fail") || normalized.contains("prun"))
        {
            let coverage = match self.coverage(birthday) {
                Ok(coverage) => coverage,
                Err(error) => return error,
            };
            let pruned = coverage["pruned"] == true;
            return AppError::new(
                if pruned {
                    "bitcoinrpc_pruned_below_birthday"
                } else {
                    "bitcoinrpc_rescan_failed"
                },
                "Bitcoin Core could not complete the required wallet history rescan",
            )
            .with_hint(if pruned {
                "Use an unpruned Core node or archival backend. Only change the birthday if the wallet genuinely had no earlier activity."
            } else {
                "Check Bitcoin Core's block data and retry the rescan."
            })
            .with_details(details(json!({"operation": operation, "birthday": coverage["birthday"],
                "rescan_start_at": coverage["rescan_start_at"], "pruneheight": coverage["pruneheight"],
                "earliest_retained_at": coverage["earliest_retained_at"]})))
            .retryable(!pruned);
        }
        app(format!("{operation} failed: {text}"))
    }

    fn scan_progress(&self) -> Result<()> {
        self.control.progress(json!({
            "phase":"backend_fetch", "observer":"bitcoin_core_rpc", "status":"scanning"
        }))
    }

    fn import_into(&self, method: &str, params: Value, wallet: &str) -> Result<Value> {
        self.import.call_checked(
            method,
            Some(&params),
            Some(wallet),
            Some(self.consent),
            self.deadline,
            &|| self.control.check(self.deadline),
        )
    }
}

fn details(value: Value) -> kassiber_pyjson::Value {
    kassiber_pytext::loads(&value.to_string()).unwrap_or(kassiber_pyjson::Value::Null)
}
fn first_failure(results: &Value) -> Option<Value> {
    results
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| !descriptors::truthy(&r["success"]))
        .cloned()
}

/// What the fetch hands the adapter.
pub(super) struct Input<'a> {
    pub wallet_id: &'a str,
    pub config: &'a Value,
    pub plan: Option<&'a Plan>,
    pub targets: &'a [Value],
    pub checkpoint: &'a Value,
    pub chain: &'a str,
    pub network: &'a str,
    pub named: &'a Named,
}

/// Receipts another wallet's outbound row may pair with. Custody books such
/// a pair as a transfer only when the receipt's graph values every input
/// (custody-resolution.md, D2), which Core's wallet RPCs leave out for inputs
/// the wallet never owned. For these receipts alone the sync asks Core for
/// the inputs from the block's undo data:
/// - the txid a send names: a Bark on-chain send's `transaction_hash`, a
///   platform withdrawal's txid (`txid`, a Coinbase `network.hash`, a typed
///   external id), any other wallet's own send;
/// - a receipt of at most a platform withdrawal's amount around its time,
///   when that withdrawal names no txid (`exchange_amount_time_unique` may
///   pair them).
#[derive(Clone, Debug, Default)]
pub(crate) struct Named {
    pub txids: BTreeSet<String>,
    /// Unix-second windows and the largest receipt (msat) of platform
    /// withdrawals naming no txid.
    pub windows: Vec<(i64, i64, i64)>,
    /// Such confirmed receipts this wallet already stored without every
    /// input's script and value; their history is replayed once to fill them
    /// in. (An unconfirmed one is listed again when a block holds it.)
    pub incomplete: BTreeSet<String>,
}

/// How far a receipt may come before (and after) a platform withdrawal
/// naming no txid: a superset of custody's amount-and-time window (two hours
/// before, 72 hours after, widened to the whole day for a day-only time).
const WINDOW_BEFORE: i64 = 24 * 3600;
const WINDOW_AFTER: i64 = 4 * 24 * 3600;

impl Named {
    /// Whether the receipt `txid` of `msat` at `at` (unix seconds) is one
    /// another wallet's send may name.
    pub(crate) fn wants(&self, txid: &str, at: Option<i64>, msat: Option<i64>) -> bool {
        self.txids.contains(txid)
            || matches!((at, msat), (Some(at), Some(msat)) if msat > 0
            && self.windows.iter().any(|&(from, to, most)| {
                (from..=to).contains(&at) && msat <= most
            }))
    }
}

const BLOCK_PREVOUTS_UNAVAILABLE: &str = "bitcoinrpc_block_prevouts_unavailable";

/// `Named` for `wallet_id`, captured with the fetch snapshot.
pub(crate) fn named(
    conn: &kassiber_store::rusqlite::Connection,
    profile_id: &str,
    wallet_id: &str,
) -> Result<Named> {
    use kassiber_store::semantics::{EXCHANGE_MOVEMENT_KINDS_SQL, EXCHANGE_PLATFORM_KINDS_SQL};
    let hex64 = |value: Option<String>| {
        value
            .map(|v| v.trim().to_lowercase())
            .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let raw = |path: &str| {
        format!(
            "CASE WHEN json_valid(t.raw_json) AND json_type(t.raw_json)='object' \
             THEN json_extract(t.raw_json,'{path}') END"
        )
    };
    // A platform's BTC movement (`kassiber_custody::interpretation::platforms`;
    // a generic import counts when bound to a platform), not excluded.
    let platform_movement = format!(
        "CASE WHEN (lower(trim(coalesce(w.kind,''))) IN {EXCHANGE_PLATFORM_KINDS_SQL} \
             OR (lower(trim(coalesce(w.kind,'')))='custom' AND json_valid(w.config_json) \
                 AND json_type(w.config_json,'$.exchange_platform_binding')='text')) \
           AND upper(trim(coalesce(t.asset,'')))='BTC' \
           AND lower(trim(coalesce(t.kind,''))) IN {EXCHANGE_MOVEMENT_KINDS_SQL} \
           AND t.excluded=0 THEN 1 ELSE 0 END"
    );
    let sql = format!(
        "SELECT t.external_id, {}, {}, {}, {}, {}, {platform_movement}, \
            CAST(strftime('%s', t.occurred_at) AS INTEGER), t.amount \
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id \
         WHERE t.profile_id=? AND t.wallet_id<>? AND t.direction='outbound'",
        raw("$.txid"),
        raw("$.transaction_hash"),
        raw("$.tx.txid"),
        raw("$.ownership_graph.txid"),
        raw("$.network.hash"),
    );
    let mut txids = BTreeSet::new();
    let mut windows = vec![];
    let mut statement = conn.prepare(&sql).map_err(crate::database_error)?;
    let rows = statement
        .query_map([profile_id, wallet_id], |row| {
            let text = |i| row.get::<_, Option<String>>(i).ok().flatten();
            let int = |i| row.get::<_, Option<i64>>(i).ok().flatten();
            Ok((
                [text(0), text(1), text(2), text(3), text(4), text(5)],
                int(6) == Some(1),
                int(7),
                int(8),
            ))
        })
        .map_err(crate::database_error)?;
    for row in rows {
        let (names, platform, at, msat) = row.map_err(crate::database_error)?;
        let before = txids.len();
        txids.extend(names.into_iter().filter_map(hex64));
        if let (true, true, Some(at), Some(msat)) = (platform, txids.len() == before, at, msat) {
            windows.push((at - WINDOW_BEFORE, at + WINDOW_AFTER, msat));
        }
    }
    let mut incomplete = BTreeSet::new();
    let named = Named {
        txids,
        windows,
        incomplete: BTreeSet::new(),
    };
    if !named.txids.is_empty() || !named.windows.is_empty() {
        let mut statement = conn
            .prepare(
                "SELECT external_id, raw_json, CAST(strftime('%s', occurred_at) AS INTEGER), amount
                 FROM transactions WHERE profile_id=? AND wallet_id=? AND direction='inbound'
                   AND trim(coalesce(confirmed_at,''))<>''",
            )
            .map_err(crate::database_error)?;
        let rows = statement
            .query_map([profile_id, wallet_id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0).ok().flatten(),
                    row.get::<_, Option<String>>(1).ok().flatten(),
                    row.get::<_, Option<i64>>(2).ok().flatten(),
                    row.get::<_, Option<i64>>(3).ok().flatten(),
                ))
            })
            .map_err(crate::database_error)?;
        for row in rows {
            let (external, raw, at, msat) = row.map_err(crate::database_error)?;
            let Some(txid) = hex64(external).filter(|t| named.wants(t, at, msat)) else {
                continue;
            };
            let graph: Value = raw
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or(Value::Null);
            if !inputs_valued(&graph) {
                incomplete.insert(txid);
            }
        }
    }
    Ok(Named {
        incomplete,
        ..named
    })
}

/// Every input of a Core graph carries its previous output's script and value.
fn inputs_valued(graph: &Value) -> bool {
    graph["vin"].as_array().is_some_and(|inputs| {
        !inputs.is_empty()
            && inputs.iter().all(|entry| {
                bitcoin_records::value_sats(&entry["prevout"])
                    .ok()
                    .flatten()
                    .is_some()
                    && !bitcoin_records::script(&entry["prevout"]).is_empty()
            })
    })
}

/// `graph` with its inputs valued from Core's verbose (2) transaction `raw`,
/// or `None` unless `raw` is that transaction, spending the same coins, each
/// with its previous output's script and value.
fn block_inputs(graph: &Value, txid: &str, raw: &Value) -> Option<Value> {
    let inputs = graph["vin"].as_array()?;
    if !raw["txid"]
        .as_str()
        .is_some_and(|found| found.eq_ignore_ascii_case(txid))
    {
        return None;
    }
    let core = raw["vin"].as_array()?;
    if core.len() != inputs.len() {
        return None;
    }
    let mut valued = Vec::with_capacity(inputs.len());
    for (entry, from_core) in inputs.iter().zip(core) {
        // A text value (the txid) compares case-insensitively, a number
        // (the vout) exactly; anything else never matches.
        let same = |key: &str| match (entry[key].as_str(), from_core[key].as_str()) {
            (Some(ours), Some(theirs)) => ours.eq_ignore_ascii_case(theirs),
            _ => entry[key].is_u64() && entry[key] == from_core[key],
        };
        if !same("txid") || !same("vout") {
            return None;
        }
        let prevout = prevout_of(&from_core["prevout"]);
        if !prevout.contains_key("value") || !prevout.contains_key("scriptpubkey") {
            return None;
        }
        let mut entry = entry.clone();
        entry["prevout"] = Value::Object(prevout);
        valued.push(entry);
    }
    let mut graph = graph.clone();
    graph["vin"] = json!(valued);
    Some(graph)
}

/// `bitcoinrpc_sync_adapter`: the records and adapter metadata.
pub(super) fn sync(node: &Node<'_>, input: &Input<'_>) -> Result<(Vec<Value>, Value)> {
    let chain_info = node.ready_chain(input.network)?;
    // Before the node watches or reports anything: its chain name cannot tell
    // Bitcoin from the chain that split off in 2026.
    if split::applies(input.chain, input.network) {
        split::verify_core(node.call("getblockhash", json!([split::HEIGHT]), None))?;
    }
    let (wallet, created) = node.wallet(input.wallet_id)?;
    // A recreated node wallet has no history, whatever the checkpoint says.
    let checkpoint = if created {
        json!({})
    } else {
        input.checkpoint.clone()
    };
    let birthday = birthday(input.config)?;
    let addresses: Vec<&str> = input
        .targets
        .iter()
        .filter_map(|t| t["address"].as_str().filter(|a| !a.is_empty()))
        .collect();
    let fingerprint = match input.plan {
        Some(plan) => digest(&json!({"descriptor_fingerprint": plan.fingerprint,
            "gap_limit": plan.gap_limit,
            "branches": plan.branches.iter().map(|b| json!({"branch": b.index,
                "descriptor": b.selected_descriptor()})).collect::<Vec<_>>()}))?,
        None => {
            let unique: BTreeSet<&str> = addresses.iter().copied().collect();
            digest(&json!({"addresses": unique}))?
        }
    };
    let proxy = backend_value(node.backend, &["tor_proxy", "proxy"]).unwrap_or_default();
    let url = if descriptors::truthy(&node.backend["url"]) {
        descriptors::text(&node.backend["url"])
    } else {
        String::new()
    };
    let endpoint = digest(&json!({"kind": "bitcoinrpc", "url": url, "proxy_url": proxy}))?;
    let attestation = json!({"version": ATTESTATION_VERSION, "backend": node.name(),
        "backend_endpoint_fingerprint": endpoint, "core_wallet": wallet,
        "birthday": birthday, "target_fingerprint": fingerprint});
    let attested = checkpoint["bitcoinrpc_history_attestation"] == attestation;
    let mut targets = input.targets.to_vec();
    let mut range_ends = None;
    let imported = if let Some(plan) = input.plan {
        let (count, ends) = import_ranges(
            node,
            &wallet,
            plan,
            &checkpoint,
            birthday,
            !attested,
            &chain_info,
        )?;
        targets = targets_for_ends(plan, &ends)?;
        range_ends = Some(ends);
        count
    } else {
        import_addresses(
            node,
            &wallet,
            input.wallet_id,
            &addresses,
            birthday,
            !attested,
            &chain_info,
        )?
    };
    let addresses: Vec<String> = targets
        .iter()
        .filter_map(|t| t["address"].as_str().filter(|a| !a.is_empty()))
        .map(str::to_owned)
        .collect();
    node.control.progress(json!({
        "phase":"backend_fetch", "observer":"bitcoin_core_rpc", "status":"history"
    }))?;
    let (records, mut meta, cache) =
        records(node, &wallet, imported, &checkpoint, &targets, input.named)?;
    let prevouts_unavailable = meta.remove(BLOCK_PREVOUTS_UNAVAILABLE);
    let outputs = outputs(node, &wallet, &addresses, &targets, input, cache)?;
    meta.insert("utxos".into(), json!(outputs));
    meta.insert("observer_route".into(), json!("bitcoin_core_rpc"));
    if created {
        meta.insert("core_wallet_created".into(), json!(true));
    }
    let mut highest = Map::new();
    if input.plan.is_some() {
        highest = checkpoint["highest_used"]
            .as_object()
            .filter(|h| !h.is_empty())
            .cloned()
            .unwrap_or_default();
        let found = meta
            .get("bitcoinrpc_highest_used")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (branch, index) in found {
            let index = crate::scan::integer(&index)
                .and_then(|n| i64::try_from(n).ok())
                .unwrap_or(0);
            // `_highest_used_branch_index(highest_used, branch)`.
            let previous = highest
                .get(&branch)
                .and_then(crate::scan::integer)
                .and_then(|n| i64::try_from(n).ok())
                .filter(|n| *n >= 0);
            if previous.is_none_or(|p| index > p) {
                highest.insert(branch, json!(index));
            }
        }
        for output in &outputs {
            merge_highest(&mut highest, output);
        }
        meta.insert("imported_descriptors".into(), json!(imported));
    }
    meta.remove("bitcoinrpc_highest_used");
    if meta
        .get("bitcoinrpc_last_block")
        .is_some_and(descriptors::truthy)
        || range_ends.is_some()
    {
        let mut next = checkpoint.as_object().cloned().unwrap_or_default();
        let batch = backend_value(node.backend, &["batch_size"])
            .and_then(|v| kassiber_pytext::parse_int(&v).ok())
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(100);
        next.insert(
            "backend".into(),
            json!({"name": node.backend["name"], "kind": "bitcoinrpc", "chain": input.chain,
                "network": input.network, "batch_size": batch}),
        );
        next.insert("bitcoinrpc_history_attestation".into(), attestation);
        if let Some(block) = meta
            .get("bitcoinrpc_last_block")
            .filter(|v| descriptors::truthy(v))
        {
            next.insert("bitcoinrpc_last_block".into(), block.clone());
        }
        match prevouts_unavailable {
            Some(Value::Array(txids)) if !txids.is_empty() => {
                next.insert(BLOCK_PREVOUTS_UNAVAILABLE.into(), Value::Array(txids));
            }
            _ => {
                next.remove(BLOCK_PREVOUTS_UNAVAILABLE);
            }
        }
        if let Some(version) = meta
            .get("bitcoinrpc_graph_normalization_version")
            .filter(|v| descriptors::truthy(v))
        {
            next.insert(
                "bitcoinrpc_graph_normalization_version".into(),
                version.clone(),
            );
        }
        if meta
            .get("bitcoinrpc_pending_maturity")
            .is_some_and(descriptors::truthy)
        {
            next.insert("bitcoinrpc_pending_maturity".into(), json!(true));
        } else {
            next.remove("bitcoinrpc_pending_maturity");
        }
        if let Some(ends) = range_ends {
            next.insert("bitcoinrpc_descriptor_range_ends".into(), json!(ends));
            next.insert(
                "highest_used".into(),
                Value::Object(
                    highest
                        .into_iter()
                        .collect::<BTreeMap<_, _>>()
                        .into_iter()
                        .collect(),
                ),
            );
        }
        meta.insert("freshness_checkpoint".into(), Value::Object(next));
    }
    Ok((records, Value::Object(meta)))
}

/// `iso_to_unix(config.get("birthday"))`: 0 without a birthday.
fn birthday(config: &Value) -> Result<i64> {
    let value = &config["birthday"];
    if value.is_null() || value.as_str() == Some("") {
        return Ok(0);
    }
    let raw = kassiber_pytext::strip(&descriptors::text(value)).to_owned();
    let invalid = || {
        AppError::new(
            "validation",
            format!(
                "Invalid occurred_at/date value '{}'",
                descriptors::text(value)
            ),
        )
        .with_hint("Use RFC3339 UTC like 2025-01-01T00:00:00Z")
    };
    if !descriptors::truthy(value) {
        return Err(AppError::new("app_error", "Missing occurred_at/date value"));
    }
    let us = kassiber_chain::parse_iso_time(&raw).ok_or_else(invalid)?;
    Ok((us - 62_135_596_800_000_000).div_euclid(1_000_000))
}

/// `_bitcoinrpc_descriptor_end`.
fn descriptor_end(
    plan: &Plan,
    branch: &descriptors::Branch,
    highest: &Value,
    previous: Option<i64>,
) -> i64 {
    if !branch.ranged() {
        return 0;
    }
    let previous = previous.unwrap_or(-1);
    match highest_index(highest, branch.index) {
        None => 0.max(previous).max(i64::from(plan.gap_limit) - 1),
        Some(known) => 0.max(previous).max(known + i64::from(plan.gap_limit)),
    }
}

/// `_bitcoinrpc_descriptor_targets_for_range_ends`.
pub(super) fn targets_for_ends(plan: &Plan, ends: &BTreeMap<String, i64>) -> Result<Vec<Value>> {
    let mut targets = vec![];
    for branch in &plan.branches {
        let end = ends.get(&branch.index.to_string()).copied().unwrap_or(0);
        let end = u32::try_from(end.max(0)).map_err(|_| fallback("scan_horizon"))?;
        let derived = if end == 0 {
            plan.derive(Some(branch.index), 0, 1)
        } else {
            plan.derive(
                Some(branch.index),
                0,
                end.checked_add(1).ok_or_else(|| fallback("scan_horizon"))?,
            )
        };
        targets.extend(derived.map_err(descriptors::Error::into_app)?);
    }
    Ok(targets)
}

/// `_bitcoinrpc_descriptor_targets_for_checkpoint`: Core's import range,
/// derived locally.
pub(super) fn checkpoint_targets(plan: &Plan, checkpoint: &Value) -> Result<Vec<Value>> {
    let previous = int_mapping(&checkpoint["bitcoinrpc_descriptor_range_ends"]);
    let ends = plan
        .branches
        .iter()
        .map(|branch| {
            let key = branch.index.to_string();
            let end = descriptor_end(
                plan,
                branch,
                &checkpoint["highest_used"],
                previous.get(&key).copied(),
            );
            (key, end)
        })
        .collect();
    targets_for_ends(plan, &ends)
}

/// `bitcoinrpc_import_ranged_descriptors`.
fn import_ranges(
    node: &Node<'_>,
    wallet: &str,
    plan: &Plan,
    checkpoint: &Value,
    birthday: i64,
    force: bool,
    chain_info: &Value,
) -> Result<(usize, BTreeMap<String, i64>)> {
    let previous = int_mapping(&checkpoint["bitcoinrpc_descriptor_range_ends"]);
    let mut next = previous.clone();
    let mut requests = vec![];
    for branch in &plan.branches {
        let key = branch.index.to_string();
        let end = descriptor_end(
            plan,
            branch,
            &checkpoint["highest_used"],
            previous.get(&key).copied(),
        );
        let merged = next.get(&key).copied().unwrap_or(-1).max(end);
        next.insert(key.clone(), merged);
        if !force && end <= previous.get(&key).copied().unwrap_or(-1) {
            continue;
        }
        // `bitcoinrpc_ranged_descriptor`.
        let info = node.call(
            "getdescriptorinfo",
            json!([branch.selected_descriptor()]),
            None,
        )?;
        let mut request = json!({"desc": info["descriptor"], "timestamp": birthday,
            "internal": branch.index % 2 == 1, "active": false});
        if branch.ranged() {
            request["range"] = json!([0, end]);
        }
        requests.push(request);
    }
    if requests.is_empty() {
        return Ok((0, next));
    }
    node.require_coverage(birthday, chain_info)?;
    node.scan_progress()?;
    let count = requests.len();
    let mut results = node.import_into("importdescriptors", json!([requests]), wallet)?;
    if let Some(retry) = widened_to_core_ranges(&requests, &results) {
        // Core already watches more of these descriptors than Kassiber asked
        // for; import them again over the range Core holds.
        results = node.import_into("importdescriptors", json!([retry]), wallet)?;
    }
    if let Some(failure) = first_failure(&results) {
        return Err(node.import_failure(birthday, "ranged descriptor import", &failure));
    }
    Ok((count, next))
}

/// Core tops an imported ranged descriptor up to its keypool beyond the last
/// used index (Core 31: 1000), then refuses a later import over a smaller
/// range with "new range must include current range = [start,end]". Returns
/// the requests that failed only that way, widened to cover Core's range, or
/// `None` when any request failed for another reason or none needs widening.
fn widened_to_core_ranges(requests: &[Value], results: &Value) -> Option<Vec<Value>> {
    let results = results.as_array()?;
    if results.len() != requests.len() {
        return None;
    }
    let mut retry = vec![];
    for (request, result) in requests.iter().zip(results) {
        if descriptors::truthy(&result["success"]) {
            continue;
        }
        let message = result["error"]["message"].as_str()?;
        let (start, end) = core_current_range(message)?;
        let asked = request["range"].as_array()?;
        let (Some(asked_start), Some(asked_end)) =
            (asked.first()?.as_i64(), asked.get(1)?.as_i64())
        else {
            return None;
        };
        if asked_start <= start && asked_end >= end {
            // Already covered: the failure is not about the range.
            return None;
        }
        let mut widened = request.clone();
        widened["range"] = json!([asked_start.min(start), asked_end.max(end)]);
        retry.push(widened);
    }
    (!retry.is_empty()).then_some(retry)
}

/// `[start,end]` from Core's refusal, which ends "new range must include
/// current range = [a,b]" (Core 31 prefixes "Could not add descriptor '…': ").
fn core_current_range(message: &str) -> Option<(i64, i64)> {
    let (_, rest) = message.rsplit_once("new range must include current range = [")?;
    let rest = rest.strip_suffix(']')?;
    let (start, end) = rest.split_once(',')?;
    let (start, end) = (start.trim().parse().ok()?, end.trim().parse().ok()?);
    (0 <= start && start <= end).then_some((start, end))
}

/// `bitcoinrpc_import_addresses`.
fn import_addresses(
    node: &Node<'_>,
    wallet: &str,
    wallet_id: &str,
    addresses: &[&str],
    birthday: i64,
    force: bool,
    chain_info: &Value,
) -> Result<usize> {
    let label = format!("kassiber:{wallet_id}");
    let mut missing = vec![];
    let mut descriptors = vec![];
    let info_requests: Vec<(&str, Value)> = addresses
        .iter()
        .map(|address| ("getaddressinfo", json!([address])))
        .collect();
    let infos = node.batch(&info_requests, Some(wallet))?;
    let mut to_describe = vec![];
    for (address, info) in addresses.iter().zip(infos) {
        let info = info?;
        if (descriptors::truthy(&info["iswatchonly"]) || descriptors::truthy(&info["ismine"]))
            && !force
        {
            continue;
        }
        to_describe.push(*address);
    }
    if !to_describe.is_empty() {
        let desc_requests: Vec<(&str, Value)> = to_describe
            .iter()
            .map(|address| ("getdescriptorinfo", json!([format!("addr({address})")])))
            .collect();
        let described = node.batch(&desc_requests, None)?;
        for (address, descriptor) in to_describe.into_iter().zip(described) {
            let descriptor = descriptor?;
            descriptors.push(
                json!({"desc": descriptor["descriptor"], "timestamp": birthday, "label": label}),
            );
            missing.push(address);
        }
    }
    if missing.is_empty() {
        return Ok(0);
    }
    node.require_coverage(birthday, chain_info)?;
    node.scan_progress()?;
    match node.import_into("importdescriptors", json!([descriptors]), wallet) {
        Ok(results) => {
            if let Some(failure) = first_failure(&results) {
                return Err(node.import_failure(birthday, "descriptor import", &failure));
            }
        }
        Err(error) => {
            let message = error.message.to_lowercase();
            if message.contains("rescan") && (message.contains("fail") || message.contains("prun"))
            {
                return Err(node.import_failure(
                    birthday,
                    "descriptor import",
                    &json!({"error": error.message}),
                ));
            }
            let requests: Vec<Value> = missing
                .iter()
                .map(|address| {
                    json!({"scriptPubKey": {"address": address}, "timestamp": birthday,
                    "watchonly": true, "label": label})
                })
                .collect();
            let results =
                node.import_into("importmulti", json!([requests, {"rescan": true}]), wallet)?;
            if let Some(failure) = first_failure(&results) {
                return Err(node.import_failure(birthday, "address import", &failure));
            }
        }
    }
    Ok(missing.len())
}

/// `fetch_bitcoinrpc_wallet_transactions`.
fn transactions(
    node: &Node<'_>,
    wallet: &str,
    checkpoint: Option<&Value>,
) -> Result<(Vec<Value>, Map<String, Value>)> {
    let checkpoint = checkpoint
        .filter(|c| c.is_object())
        .cloned()
        .unwrap_or(json!({}));
    let pending = descriptors::truthy(&checkpoint["bitcoinrpc_pending_maturity"]);
    let last = checkpoint["bitcoinrpc_last_block"]
        .as_str()
        .map(kassiber_pytext::strip)
        .filter(|s| !s.is_empty() && !pending)
        .map(str::to_owned);
    let mut fallback_reason = pending
        .then(|| "Bitcoin Core wallet has immature transactions awaiting maturity".to_owned());
    let mut removed: BTreeSet<String> = BTreeSet::new();
    let retracted_of = |details: &[Value]| -> BTreeSet<String> {
        details
            .iter()
            .filter(|d| d.is_object() && descriptors::truthy(&d["txid"]) && retracted(d))
            .map(detail_txid)
            .collect()
    };
    let immature = |details: &[Value]| {
        details
            .iter()
            .any(|d| d.is_object() && category(d) == "immature")
    };
    if let Some(last) = &last {
        match node.call("listsinceblock", json!([last, 1, true, true]), Some(wallet)) {
            Err(error)
                if error
                    .message
                    .contains("Bitcoin Core RPC listsinceblock failed") =>
            {
                fallback_reason = Some(error.message);
            }
            Err(error) => return Err(error),
            Ok(payload) if !payload.is_object() => {
                fallback_reason =
                    Some("Bitcoin Core RPC listsinceblock returned an unexpected payload".into());
            }
            Ok(payload) => {
                let listed = if payload["transactions"].is_null() {
                    Some(vec![])
                } else {
                    payload["transactions"].as_array().cloned()
                };
                let dropped = payload["removed"].as_array().cloned().unwrap_or_default();
                match listed {
                    None => {
                        fallback_reason = Some(
                            "Bitcoin Core RPC listsinceblock returned unexpected transactions"
                                .into(),
                        )
                    }
                    Some(_) if descriptors::truthy(&payload["removed"]) => {
                        removed = dropped
                            .iter()
                            .filter(|d| d.is_object())
                            .map(detail_txid)
                            .filter(|t| !t.is_empty())
                            .collect();
                        fallback_reason = Some(
                            "Bitcoin Core RPC listsinceblock reported removed transactions".into(),
                        );
                    }
                    Some(listed) => {
                        let retracted = retracted_of(&listed);
                        let mut meta = Map::new();
                        meta.insert("bitcoinrpc_sync_mode".into(), json!("sinceblock"));
                        meta.insert(
                            "bitcoinrpc_last_block".into(),
                            if descriptors::truthy(&payload["lastblock"]) {
                                payload["lastblock"].clone()
                            } else {
                                json!(last)
                            },
                        );
                        meta.insert("bitcoinrpc_removed".into(), json!(0));
                        meta.insert(
                            "bitcoinrpc_pending_maturity".into(),
                            json!(immature(&listed)),
                        );
                        if !retracted.is_empty() {
                            meta.insert("bitcoinrpc_retracted_txids".into(), json!(retracted));
                        }
                        return Ok((listed, meta));
                    }
                }
            }
        }
    }
    let mut listed = vec![];
    let mut skip = 0;
    loop {
        let page = node.call(
            "listtransactions",
            json!(["*", 1000, skip, true]),
            Some(wallet),
        )?;
        let Some(page) = page.as_array().filter(|p| !p.is_empty()) else {
            break;
        };
        let full = page.len() >= 1000;
        listed.extend(page.iter().cloned());
        if !full {
            break;
        }
        skip += 1000;
    }
    let mut retracted = removed;
    retracted.extend(retracted_of(&listed));
    let mut meta = Map::new();
    meta.insert("bitcoinrpc_sync_mode".into(), json!("full_scan"));
    meta.insert(
        "bitcoinrpc_pending_maturity".into(),
        json!(immature(&listed)),
    );
    if !retracted.is_empty() {
        meta.insert("bitcoinrpc_retracted_txids".into(), json!(retracted));
    }
    if let Some(reason) = fallback_reason {
        meta.insert("bitcoinrpc_sinceblock_fallback".into(), json!(reason));
    }
    if let Ok(best) = node.call("getbestblockhash", json!([]), None) {
        if descriptors::truthy(&best) {
            meta.insert("bitcoinrpc_last_block".into(), best);
        }
    }
    Ok((listed, meta))
}

/// `_bitcoinrpc_normalized_graph`: Core's verbose transaction as the public
/// graph Kassiber stores, with a curated HTLC spend proof.
fn normalized_graph(txid: &str, payload: &Value) -> Option<Value> {
    let decoded = payload.get("decoded").filter(|d| d.is_object())?;
    let vin = decoded["vin"].as_array()?;
    let vout = decoded["vout"].as_array()?;
    let mut evidence = vec![];
    let mut inputs = vec![];
    for entry in vin.iter().filter(|e| e.is_object()) {
        let mut item = Map::new();
        if !entry["txid"].is_null() {
            item.insert(
                "txid".into(),
                json!(kassiber_pytext::lower(&descriptors::text(&entry["txid"]))),
            );
        }
        if let Some(index) =
            crate::scan::integer(&entry["vout"]).filter(|_| !entry["vout"].is_null())
        {
            item.insert(
                "vout".into(),
                serde_json::from_str(&index.to_string()).unwrap_or(Value::Null),
            );
        }
        let prevout = prevout_of(&entry["prevout"]);
        if !prevout.is_empty() {
            item.insert("prevout".into(), Value::Object(prevout));
        }
        inputs.push(Value::Object(item));
    }
    for entry in vin {
        evidence.push(json!({"txid": entry["txid"], "vout": entry["vout"],
            "witness": entry.get("txinwitness").cloned().unwrap_or(Value::Null)}));
    }
    let mut outputs = vec![];
    for (position, entry) in vout.iter().enumerate().filter(|(_, e)| e.is_object()) {
        let (Ok(Some(value)), Some(script)) = (
            bitcoin_records::value_sats(entry),
            normalized_script(bitcoin_records::script(entry)),
        ) else {
            continue;
        };
        let index = crate::scan::integer(entry.get("n").unwrap_or(&json!(position)))
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(position as i64);
        outputs.push(json!({"n": index, "scriptpubkey": script, "value": value}));
    }
    if inputs.is_empty() || outputs.is_empty() {
        return None;
    }
    let id = if descriptors::truthy(&decoded["txid"]) {
        descriptors::text(&decoded["txid"])
    } else {
        txid.to_owned()
    };
    let mut graph = json!({"txid": kassiber_pytext::lower(&id), "vin": inputs, "vout": outputs,
        "source": "bitcoinrpc_gettransaction"});
    if let Some(proof) = htlc_spend(&evidence) {
        graph["observer"] = json!("bitcoinrpc");
        graph["htlc_spend"] = proof;
    }
    Some(graph)
}

/// `htlc_spend_attestation` over the claim and refund evidence of the
/// witnesses: one input revealing exactly one of them.
fn htlc_spend(inputs: &[Value]) -> Option<Value> {
    if inputs.len() != 1 {
        return None;
    }
    let mut links = json!({});
    bitcoin_records::witness_evidence(&json!({"vin": inputs}), &mut links);
    let claim = links.get("payment_hash").cloned();
    let refund = links.get("swap_refund_funding_txid").is_some();
    if claim.is_some() == refund {
        return None;
    }
    let (txid, vout) = if claim.is_some() {
        (&inputs[0]["txid"], &inputs[0]["vout"])
    } else {
        (
            &links["swap_refund_funding_txid"],
            &links["swap_refund_funding_vout"],
        )
    };
    let txid = crate::publication::physical::canonical_txid(
        &kassiber_pytext::loads(&txid.to_string()).ok()?,
    )?;
    let vout = vout.as_u64()?;
    let mut proof = json!({"version": 1, "role": if claim.is_some() {"claim"} else {"refund"},
        "funding_txid": txid, "funding_vout": vout, "input_count": 1});
    if let Some(hash) = claim {
        proof["payment_hash"] = hash;
    }
    Some(proof)
}

/// `normalized_script_hex`.
fn normalized_script(value: &str) -> Option<String> {
    let text = kassiber_pytext::lower(kassiber_pytext::strip(value));
    (!text.is_empty()
        && text.len().is_multiple_of(2)
        && text.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(text)
}

/// `_bitcoinrpc_prevout_from_vin`'s prevout fields.
fn prevout_of(prevout: &Value) -> Map<String, Value> {
    let mut result = Map::new();
    if !prevout.is_object() {
        return result;
    }
    if let Some(script) = normalized_script(bitcoin_records::script(prevout)) {
        result.insert("scriptpubkey".into(), json!(script));
    }
    if let Ok(Some(value)) = bitcoin_records::value_sats(prevout) {
        result.insert("value".into(), json!(value));
    }
    result
}

type Cache = Map<String, Value>;

/// `_bitcoinrpc_fetch_normalized_graph`.
fn fetch_graph(node: &Node<'_>, wallet: &str, txid: &str, cache: &mut Cache) -> Option<Value> {
    let cached = cache
        .get(txid)
        .filter(|p| p["decoded"].is_object())
        .cloned();
    let payload = match cached {
        Some(payload) => payload,
        None => {
            let payload = node
                .call("gettransaction", json!([txid, true, true]), Some(wallet))
                .ok()?;
            cache.insert(txid.to_owned(), payload.clone());
            payload
        }
    };
    normalized_graph(txid, &payload)
}

/// `_bitcoinrpc_enrich_wallet_prevouts`: previous outputs the node's wallet
/// can see; `None` retries history next time.
fn enrich(
    node: &Node<'_>,
    wallet: &str,
    graph: &Value,
    cache: &mut Cache,
) -> Result<Option<Value>> {
    let mut inputs = vec![];
    for source in graph["vin"].as_array().into_iter().flatten() {
        let mut entry = source.clone();
        let complete = bitcoin_records::value_sats(&entry["prevout"])
            .ok()
            .flatten()
            .is_some()
            && !bitcoin_records::script(&entry["prevout"]).is_empty();
        if complete {
            inputs.push(entry);
            continue;
        }
        let parent = crate::publication::physical::canonical_txid(
            &kassiber_pytext::loads(&entry["txid"].to_string())
                .unwrap_or(kassiber_pyjson::Value::Null),
        );
        let index = entry["vout"].as_u64();
        let (Some(parent), Some(index)) = (parent, index) else {
            inputs.push(entry);
            continue;
        };
        let refetch = match cache.get(&parent) {
            None => true,
            Some(cached) => {
                cached.is_object()
                    && !cached["decoded"].is_object()
                    && cached["_wallet_parent_unavailable"] != true
            }
        };
        if refetch {
            let fetched =
                match node.call("gettransaction", json!([parent, true, true]), Some(wallet)) {
                    Ok(payload) => payload,
                    Err(error) => {
                        let code = error
                            .details
                            .as_ref()
                            .and_then(|d| kassiber_envelope::get(d, "rpc_error_code"))
                            .and_then(|c| match c {
                                kassiber_pyjson::Value::Int(n) => i64::try_from(n.clone()).ok(),
                                _ => None,
                            });
                        if code == Some(-5) {
                            // A foreign or pruned parent stays an explicit unknown.
                            json!({"_wallet_parent_unavailable": true})
                        } else {
                            return Ok(None);
                        }
                    }
                };
            cache.insert(parent.clone(), fetched);
        }
        let cached = &cache[&parent];
        let Some(outputs) = cached["decoded"]["vout"].as_array() else {
            if cached["_wallet_parent_unavailable"] == true {
                inputs.push(entry);
                continue;
            }
            return Ok(None);
        };
        let output = outputs.iter().enumerate().find(|(position, item)| {
            item.is_object()
                && crate::scan::integer(item.get("n").unwrap_or(&json!(*position)))
                    .is_some_and(|n| n == index.into())
        });
        let Some((_, output)) = output else {
            return Ok(None);
        };
        let prevout = prevout_of(output);
        if !prevout.contains_key("value") || !prevout.contains_key("scriptpubkey") {
            return Ok(None);
        }
        entry["prevout"] = Value::Object(prevout);
        inputs.push(entry);
    }
    let mut enriched = graph.clone();
    enriched["vin"] = json!(inputs);
    Ok(Some(enriched))
}

/// `record_from_bitcoinrpc_details`.
struct DetailSummary {
    amount: Decimal,
    fee: Decimal,
    sent: bool,
    occurred: String,
    confirmed: Option<String>,
}

fn summarize_details(details: &[Value]) -> Result<Option<DetailSummary>> {
    let mut amount = Decimal::zero();
    let mut fee = Decimal::zero();
    let mut sent = false;
    let mut fees: Vec<Decimal> = vec![];
    let mut occurred = bitcoin_records::UNKNOWN.to_owned();
    let mut confirmed: Option<String> = None;
    for detail in details {
        let kind = category(detail);
        if kind == "immature" || retracted(detail) {
            continue;
        }
        amount = amount
            .add(&dec(&detail["amount"], "0")?, &CONTEXT)
            .map_err(|_| invalid_decimal(&detail["amount"]))?;
        // Core repeats one signed wallet-relative fee on every send.
        sent |= kind == "send";
        let detail_fee = if kind == "send" {
            dec(&detail["fee"], "0")?
        } else {
            Decimal::zero()
        };
        if !detail_fee.is_zero() {
            if !fees.contains(&detail_fee) {
                fees.push(detail_fee.clone());
            }
            if fees.len() > 1 {
                return Err(AppError::new(
                    "bitcoinrpc_inconsistent_wallet_details",
                    "Bitcoin Core returned inconsistent wallet fee details",
                ));
            }
            fee = detail_fee;
        }
        if descriptors::truthy(&detail["blocktime"]) && detail["blocktime"] != "0" {
            confirmed = iso(&detail["blocktime"])?;
        }
        let when = if descriptors::truthy(&detail["blocktime"]) {
            &detail["blocktime"]
        } else {
            &detail["time"]
        };
        if let Some(when) = iso(when)? {
            occurred = when;
        }
    }
    if amount.is_zero() && fee.is_zero() {
        return Ok(None);
    }
    Ok(Some(DetailSummary {
        amount,
        fee,
        sent,
        occurred,
        confirmed,
    }))
}

fn record_from_summary(
    txid: &str,
    details: &[Value],
    summary: DetailSummary,
    backend: &str,
    graph: Option<&Value>,
    tracked: &BTreeSet<String>,
) -> Result<Value> {
    let DetailSummary {
        amount,
        fee,
        sent,
        occurred,
        confirmed,
    } = summary;
    let graph = graph.map(|graph| {
        let mut graph = graph.clone();
        graph["observer_owned_scripts"] = json!(bitcoin_records::graph_scoped_scripts_normalized(
            &graph, tracked
        ));
        graph
    });
    let (direction, value, row_fee, kind) = if amount.is_positive() {
        ("inbound", amount.clone(), Decimal::zero(), "deposit")
    } else {
        let gross = amount.copy_abs();
        let kind = if gross.is_positive() {
            "withdrawal"
        } else {
            "fee"
        };
        ("outbound", gross, fee.copy_abs(), kind)
    };
    let raw = match &graph {
        Some(graph) => graph.clone(),
        None => json!(details),
    };
    let mut record = json!({"txid": txid, "occurred_at": occurred, "confirmed_at": confirmed,
        "direction": direction, "asset": "BTC", "amount": decimal_json(&value), "fee": decimal_json(&row_fee),
        "fiat_rate": null, "fiat_value": null, "kind": kind, "description": format!("Synced from {backend}"),
        "counterparty": null, "raw_json": sorted_json(&raw)?});
    let mut boundary: Option<String> = None;
    let mut observed = None;
    if let Some(graph) = &graph {
        let inputs = graph["vin"].as_array().filter(|v| !v.is_empty());
        let complete = inputs.is_some_and(|inputs| {
            inputs.iter().all(|item| {
                bitcoin_records::value_sats(&item["prevout"])
                    .ok()
                    .flatten()
                    .or_else(|| bitcoin_records::value_sats(item).ok().flatten())
                    .is_some()
                    && !bitcoin_records::script(&item["prevout"]).is_empty()
            })
        });
        if !tracked.is_empty() && complete {
            observed = bitcoin_records::from_graph(
                graph,
                tracked,
                backend,
                &json!(txid),
                &occurred,
                confirmed.as_deref(),
                None,
            )?;
            if let Some(observed) = &observed {
                record = observed.clone();
                boundary = observed["privacy_boundary"].as_str().map(str::to_owned);
            }
        }
    }
    if observed.is_none() && (direction == "outbound" || sent) {
        // Without every previous output, a transaction-wide fee is not this
        // wallet's to claim: book the observed wallet delta.
        let mut payload = match &graph {
            Some(graph) => graph.clone(),
            None => json!({"source": "bitcoinrpc_wallet_details", "details": details}),
        };
        payload["component"] = json!({"fee_attribution": "implicit_wallet_delta"});
        payload["observer_owned_scripts"] = match &graph {
            Some(graph) => json!(bitcoin_records::graph_scoped_scripts_normalized(
                graph, tracked
            )),
            None => json!(tracked),
        };
        let found =
            bitcoin_records::privacy_boundary(&payload)?.unwrap_or_else(|| "collaborative".into());
        payload["privacy_boundary"] = json!(found);
        boundary = Some(found);
        let delta = amount
            .add(&fee, &CONTEXT)
            .map_err(|_| invalid_decimal(&json!(null)))?;
        record["direction"] = json!(if delta.is_positive() {
            "inbound"
        } else {
            "outbound"
        });
        record["amount"] = decimal_json(&delta.copy_abs());
        record["fee"] = json!("0");
        record["kind"] = json!(if delta.is_positive() {
            "deposit"
        } else {
            "withdrawal"
        });
        record["raw_json"] = json!(sorted_json(&payload)?);
    }
    // Hints only; exact matching needs the closed observation authority.
    if let Some(proof) = graph
        .as_ref()
        .map(|g| &g["htlc_spend"])
        .filter(|p| p.is_object())
    {
        if proof["role"] == "claim" {
            record["payment_hash"] = proof["payment_hash"].clone();
            record["payment_hash_source"] = json!("chain_script_unique_outpoint");
        } else if proof["role"] == "refund" {
            record["swap_refund_funding_txid"] = proof["funding_txid"].clone();
            if proof["funding_vout"].is_u64() {
                record["swap_refund_funding_vout"] = proof["funding_vout"].clone();
            }
        }
    }
    if let Some(boundary) = boundary {
        record["privacy_boundary"] = json!(boundary);
    }
    Ok(record)
}

/// `bitcoinrpc_records_for_wallet`.
fn records(
    node: &Node<'_>,
    wallet: &str,
    imported: usize,
    checkpoint: &Value,
    targets: &[Value],
    named: &Named,
) -> Result<(Vec<Value>, Map<String, Value>, Cache)> {
    // Core's existing history is replayed once after normalization changes,
    // and once to value the inputs of a stored receipt another wallet names.
    let current = checkpoint["bitcoinrpc_graph_normalization_version"].as_u64()
        == Some(GRAPH_NORMALIZATION_VERSION);
    let skipped: BTreeSet<String> = checkpoint[BLOCK_PREVOUTS_UNAVAILABLE]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let refill = named.incomplete.iter().any(|txid| !skipped.contains(txid));
    let since = (imported == 0 && current && !refill).then_some(checkpoint);
    let mut prevouts_unavailable = skipped;
    let (details, mut meta) = transactions(node, wallet, since)?;
    let mut grouped: Vec<(String, Vec<Value>)> = vec![];
    let mut grouped_index: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for detail in &details {
        let Some(txid) = detail["txid"].as_str().filter(|t| !t.is_empty()) else {
            continue;
        };
        if let Some(&idx) = grouped_index.get(txid) {
            grouped[idx].1.push(detail.clone());
        } else {
            let idx = grouped.len();
            grouped_index.insert(txid.to_owned(), idx);
            grouped.push((txid.to_owned(), vec![detail.clone()]));
        }
    }
    let time = |detail: &Value| -> i64 {
        let raw = if descriptors::truthy(&detail["blocktime"]) {
            &detail["blocktime"]
        } else if descriptors::truthy(&detail["time"]) {
            &detail["time"]
        } else {
            return 0;
        };
        crate::scan::integer(raw)
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(0)
    };
    grouped.sort_by_cached_key(|(txid, list)| {
        let max_time = list.iter().map(time).max().unwrap_or(0);
        (max_time, txid.clone())
    });
    let tracked: BTreeSet<String> = targets
        .iter()
        .filter_map(|t| {
            let s = kassiber_pytext::lower(kassiber_pytext::strip(t["script_pubkey"].as_str()?));
            (!s.is_empty()).then_some(s)
        })
        .collect();
    let backend = node.name();
    let mut records = vec![];
    let mut cache = Cache::new();
    let mut unavailable: BTreeSet<String> = BTreeSet::new();
    let mut summarized: Vec<(&str, &[Value], DetailSummary)> = Vec::with_capacity(grouped.len());
    for (txid, list) in &grouped {
        node.control.check(node.deadline)?;
        if let Some(summary) = summarize_details(list)? {
            summarized.push((txid.as_str(), list.as_slice(), summary));
        }
    }
    // Batch-prefetch wallet transactions so `fetch_graph` hits the local cache
    // instead of issuing one serial HTTP POST per transaction.
    let mut tx_failed: BTreeSet<String> = BTreeSet::new();
    if !summarized.is_empty() {
        let mut to_fetch: Vec<&str> = Vec::with_capacity(summarized.len());
        let mut seen = BTreeSet::new();
        for &(txid, _, _) in &summarized {
            if !cache.contains_key(txid) && seen.insert(txid) {
                to_fetch.push(txid);
            }
        }
        if !to_fetch.is_empty() {
            let reqs: Vec<(&str, Value)> = to_fetch
                .iter()
                .map(|txid| ("gettransaction", json!([txid, true, true])))
                .collect();
            let replies = node.batch_optional(&reqs, Some(wallet))?;
            for (txid, reply) in to_fetch.into_iter().zip(replies) {
                match reply {
                    Some(Ok(payload)) => {
                        cache.insert(txid.to_owned(), payload);
                    }
                    Some(Err(_)) | None => {
                        tx_failed.insert(txid.to_owned());
                    }
                }
            }
        }
    }
    // Batch-prefetch missing parent transactions for all outbound sends.
    let mut graphs: Vec<Option<Value>> = Vec::with_capacity(summarized.len());
    let mut missing_parents: Vec<String> = Vec::new();
    let mut seen_parents: BTreeSet<String> = BTreeSet::new();
    for &(txid, list, _) in &summarized {
        let graph = if tx_failed.contains(txid) {
            None
        } else {
            fetch_graph(node, wallet, txid, &mut cache)
        };
        if let Some(found) = graph
            .as_ref()
            .filter(|_| list.iter().any(|d| category(d) == "send"))
        {
            for source in found["vin"].as_array().into_iter().flatten() {
                let complete = bitcoin_records::value_sats(&source["prevout"])
                    .ok()
                    .flatten()
                    .is_some()
                    && !bitcoin_records::script(&source["prevout"]).is_empty();
                if complete {
                    continue;
                }
                let parent = crate::publication::physical::canonical_txid(
                    &kassiber_pytext::loads(&source["txid"].to_string())
                        .unwrap_or(kassiber_pyjson::Value::Null),
                );
                let Some(parent) = parent.filter(|_| source["vout"].is_u64()) else {
                    continue;
                };
                let needs = match cache.get(&parent) {
                    None => true,
                    Some(cached) => {
                        cached.is_object()
                            && !cached["decoded"].is_object()
                            && cached["_wallet_parent_unavailable"] != true
                    }
                };
                if needs && seen_parents.insert(parent.clone()) {
                    missing_parents.push(parent);
                }
            }
        }
        graphs.push(graph);
    }
    let mut parent_failed: BTreeSet<String> = BTreeSet::new();
    if !missing_parents.is_empty() {
        let reqs: Vec<(&str, Value)> = missing_parents
            .iter()
            .map(|parent| ("gettransaction", json!([parent, true, true])))
            .collect();
        let replies = node.batch_optional(&reqs, Some(wallet))?;
        for (parent, reply) in missing_parents.into_iter().zip(replies) {
            match reply {
                Some(Ok(payload)) => {
                    cache.insert(parent, payload);
                }
                Some(Err(error)) => {
                    let code = error
                        .details
                        .as_ref()
                        .and_then(|d| kassiber_envelope::get(d, "rpc_error_code"))
                        .and_then(|c| match c {
                            kassiber_pyjson::Value::Int(n) => i64::try_from(n.clone()).ok(),
                            _ => None,
                        });
                    if code == Some(-5) {
                        cache.insert(parent, json!({"_wallet_parent_unavailable": true}));
                    } else {
                        parent_failed.insert(parent);
                    }
                }
                None => {
                    parent_failed.insert(parent);
                }
            }
        }
    }
    // Enrich sends from the prefetched cache and collect receipts needing
    // block undo prevouts (`getrawtransaction txid 2 blockhash`).
    let mut enriched_graphs: Vec<Option<Value>> = Vec::with_capacity(summarized.len());
    let mut prevout_targets: Vec<(usize, String, String)> = Vec::new();
    for (idx, (&(txid, list, ref summary), mut graph)) in summarized.iter().zip(graphs).enumerate()
    {
        node.control.check(node.deadline)?;
        if let Some(found) = graph
            .clone()
            .filter(|_| list.iter().any(|d| category(d) == "send"))
        {
            let has_failed_parent = found["vin"].as_array().into_iter().flatten().any(|source| {
                crate::publication::physical::canonical_txid(
                    &kassiber_pytext::loads(&source["txid"].to_string())
                        .unwrap_or(kassiber_pyjson::Value::Null),
                )
                .is_some_and(|p| parent_failed.contains(&p))
            });
            if has_failed_parent {
                unavailable.insert(txid.to_lowercase());
            } else {
                match enrich(node, wallet, &found, &mut cache)? {
                    Some(enriched) => graph = Some(enriched),
                    None => {
                        unavailable.insert(txid.to_lowercase());
                    }
                }
            }
        }
        let key = txid.to_lowercase();
        let received = summary
            .amount
            .is_positive()
            .then(|| summary.amount.to_fixed_string().ok())
            .flatten()
            .and_then(|amount| crate::checkpoints::parse_btc_msat(&amount));
        let at = list.iter().map(time).max().filter(|at| *at > 0);
        if let Some(found) = graph
            .as_ref()
            .filter(|g| !inputs_valued(g) && named.wants(&key, at, received))
        {
            let _ = found;
            if let Some(blockhash) = cache
                .get(txid)
                .and_then(|payload| payload["blockhash"].as_str())
                .filter(|hash| !hash.is_empty())
            {
                prevout_targets.push((idx, txid.to_owned(), blockhash.to_owned()));
            }
        }
        enriched_graphs.push(graph);
    }
    if !prevout_targets.is_empty() {
        let reqs: Vec<(&str, Value)> = prevout_targets
            .iter()
            .map(|(_, txid, blockhash)| ("getrawtransaction", json!([txid, 2, blockhash])))
            .collect();
        let replies = node.batch_optional(&reqs, None)?;
        for ((idx, txid, _), reply) in prevout_targets.into_iter().zip(replies) {
            let key = txid.to_lowercase();
            let Some(found) = enriched_graphs[idx].as_ref() else {
                continue;
            };
            match reply {
                Some(Ok(raw)) => match block_inputs(found, &txid, &raw) {
                    Some(valued) => {
                        prevouts_unavailable.remove(&key);
                        enriched_graphs[idx] = Some(valued);
                    }
                    None => {
                        prevouts_unavailable.insert(key);
                    }
                },
                Some(Err(_)) => {
                    node.control.check(node.deadline)?;
                    prevouts_unavailable.insert(key);
                }
                None => {
                    node.control.check(node.deadline)?;
                }
            }
        }
    }
    let total = summarized.len();
    for ((txid, list, summary), graph) in summarized.into_iter().zip(enriched_graphs) {
        if graph.is_none() {
            unavailable.insert(txid.to_lowercase());
        }
        records.push(record_from_summary(
            txid,
            list,
            summary,
            &backend,
            graph.as_ref(),
            &tracked,
        )?);
        let processed = records.len();
        if processed.is_multiple_of(100) || processed == total {
            node.control.progress(json!({
                "phase":"decode_enrich", "observer":"bitcoin_core_rpc",
                "transactions_seen":processed, "transactions_total":total,
                "records":processed, "processed":processed, "total":total
            }))?;
        }
    }
    if !prevouts_unavailable.is_empty() || checkpoint[BLOCK_PREVOUTS_UNAVAILABLE].is_array() {
        meta.insert(
            BLOCK_PREVOUTS_UNAVAILABLE.into(),
            json!(prevouts_unavailable),
        );
    }
    if unavailable.is_empty() {
        meta.insert(
            "bitcoinrpc_graph_normalization_version".into(),
            json!(GRAPH_NORMALIZATION_VERSION),
        );
    } else {
        meta.insert(
            "bitcoinrpc_graph_unavailable_txids".into(),
            json!(unavailable),
        );
        meta.remove("bitcoinrpc_last_block");
    }
    if let Some(retracted) = meta.get("bitcoinrpc_retracted_txids").cloned() {
        let active: BTreeSet<String> = records
            .iter()
            .map(|r| descriptors::text(&r["txid"]).to_lowercase())
            .collect();
        let left: BTreeSet<String> = retracted
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|t| !active.contains(*t))
            .map(str::to_owned)
            .collect();
        if left.is_empty() {
            meta.remove("bitcoinrpc_retracted_txids");
        } else {
            meta.insert("bitcoinrpc_retracted_txids".into(), json!(left));
        }
    }
    // `_bitcoinrpc_highest_used_from_details`.
    let mut by_address: std::collections::HashMap<&str, &Value> =
        std::collections::HashMap::with_capacity(targets.len());
    for t in targets {
        if descriptors::truthy(&t["address"]) {
            if let Some(addr) = t["address"].as_str() {
                by_address.insert(addr, t);
            }
        }
    }
    let mut highest = Map::new();
    for detail in &details {
        if category(detail) == "immature" || retracted(detail) {
            continue;
        }
        if let Some(target) = detail["address"]
            .as_str()
            .and_then(|addr| by_address.get(addr).copied())
            .or_else(|| {
                targets.iter().rev().find(|t| {
                    descriptors::truthy(&t["address"]) && t["address"] == detail["address"]
                })
            })
        {
            merge_highest(&mut highest, target);
        }
    }
    let mut ordered = Map::new();
    ordered.insert("core_wallet".into(), json!(wallet));
    ordered.insert("imported_addresses".into(), json!(imported));
    ordered.insert("bitcoinrpc_highest_used".into(), Value::Object(highest));
    ordered.extend(meta);
    Ok((records, ordered, cache))
}

/// `bitcoinrpc_utxos_for_wallet_name`.
fn outputs(
    node: &Node<'_>,
    wallet: &str,
    addresses: &[String],
    targets: &[Value],
    input: &Input<'_>,
    mut cache: Cache,
) -> Result<Vec<Value>> {
    let listed = node.call(
        "listunspent",
        json!([0, 9_999_999, addresses, true]),
        Some(wallet),
    )?;
    let mut by_address: std::collections::HashMap<&str, &Value> =
        std::collections::HashMap::with_capacity(targets.len());
    let mut by_script: std::collections::HashMap<&str, &Value> =
        std::collections::HashMap::with_capacity(targets.len());
    for t in targets {
        if descriptors::truthy(&t["address"]) {
            if let Some(addr) = t["address"].as_str() {
                by_address.insert(addr, t);
            }
        }
        if descriptors::truthy(&t["script_pubkey"]) {
            if let Some(script) = t["script_pubkey"].as_str() {
                by_script.insert(script, t);
            }
        }
    }
    let mut outputs = vec![];
    let mut metadata: Map<String, Value> = Map::new();
    let mut block_heights: std::collections::HashMap<String, Value> =
        std::collections::HashMap::new();
    let mut matched: Vec<(&Value, &Value, String)> = Vec::new();
    for raw in listed.as_array().into_iter().flatten() {
        let target = raw["address"]
            .as_str()
            .and_then(|addr| by_address.get(addr).copied())
            .or_else(|| {
                targets
                    .iter()
                    .rev()
                    .find(|t| descriptors::truthy(&t["address"]) && t["address"] == raw["address"])
            })
            .or_else(|| {
                let script = kassiber_pytext::lower(&descriptors::text(&raw["scriptPubKey"]));
                by_script.get(script.as_str()).copied()
            });
        let Some(target) = target else {
            continue;
        };
        let txid = descriptors::text(&raw["txid"]);
        matched.push((raw, target, txid));
    }
    // Batch-prefetch missing UTXO transactions and their block headers so
    // `transaction_metadata` hits memory instead of issuing 2 serial RPCs per UTXO.
    let mut missing_utxo_txids: Vec<String> = Vec::new();
    let mut seen_utxo_txids: BTreeSet<String> = BTreeSet::new();
    for (_, _, txid) in &matched {
        if !cache.get(txid).is_some_and(Value::is_object) && seen_utxo_txids.insert(txid.clone()) {
            missing_utxo_txids.push(txid.clone());
        }
    }
    let mut failed_utxo_txids: BTreeSet<String> = BTreeSet::new();
    if !missing_utxo_txids.is_empty() {
        let reqs: Vec<(&str, Value)> = missing_utxo_txids
            .iter()
            .map(|txid| ("gettransaction", json!([txid, true])))
            .collect();
        let replies = node.batch_optional(&reqs, Some(wallet))?;
        for (txid, reply) in missing_utxo_txids.into_iter().zip(replies) {
            match reply {
                Some(Ok(tx)) => {
                    cache.insert(txid, tx);
                }
                Some(Err(_)) | None => {
                    failed_utxo_txids.insert(txid);
                }
            }
        }
    }
    let mut missing_hashes: Vec<String> = Vec::new();
    let mut seen_hashes: BTreeSet<String> = BTreeSet::new();
    for (_, _, txid) in &matched {
        if let Some(hash) = cache
            .get(txid)
            .and_then(|tx| tx["blockhash"].as_str())
            .filter(|h| !h.is_empty())
        {
            if !block_heights.contains_key(hash) && seen_hashes.insert(hash.to_owned()) {
                missing_hashes.push(hash.to_owned());
            }
        }
    }
    if !missing_hashes.is_empty() {
        let reqs: Vec<(&str, Value)> = missing_hashes
            .iter()
            .map(|hash| ("getblockheader", json!([hash])))
            .collect();
        let replies = node.batch_optional(&reqs, None)?;
        for (hash, reply) in missing_hashes.into_iter().zip(replies) {
            if let Some(Ok(header)) = reply {
                block_heights.insert(hash, header["height"].clone());
            }
        }
    }
    for (raw, target, txid) in matched {
        let confirmations = if descriptors::truthy(&raw["confirmations"]) {
            crate::scan::integer(&raw["confirmations"])
                .and_then(|n| i64::try_from(n).ok())
                .unwrap_or(0)
        } else {
            0
        };
        if !metadata.contains_key(&txid) {
            let found = if failed_utxo_txids.contains(&txid) {
                json!({"block_height": null, "block_time": null})
            } else {
                transaction_metadata(node, wallet, &txid, &mut cache, &mut block_heights)?
            };
            metadata.insert(txid.clone(), found);
        }
        let found = &metadata[&txid];
        let sats = dec(&raw["amount"], "0")?
            .mul(&Decimal::from(100_000_000_u64), &CONTEXT)
            .and_then(|d| d.to_fixed_places(0, Rounding::HalfEven))
            .map_err(|_| invalid_decimal(&raw["amount"]))?;
        // A rounded zero keeps its sign; the stored integer has one zero.
        let sats = if sats == "-0" { "0" } else { &sats };
        let mut output = json!({"txid": raw["txid"], "vout": raw["vout"], "asset": "BTC",
            "amount_sats": serde_json::from_str::<Value>(sats).map_err(|_| invalid_decimal(&raw["amount"]))?,
            "confirmation_status": if confirmations > 0 {"confirmed"} else {"mempool"},
            "confirmations": confirmations, "block_height": found["block_height"],
            "block_time": found["block_time"], "chain": input.chain, "network": input.network});
        let fields = output.as_object_mut().expect("object");
        fields.extend(super::electrum::target_metadata(target));
        fields.insert(
            "raw".into(),
            json!({"source": "bitcoinrpc_listunspent", "confirmed": confirmations > 0,
                "safe": raw.get("safe").is_none_or(descriptors::truthy)}),
        );
        outputs.push(output);
    }
    Ok(outputs)
}

/// `_bitcoinrpc_transaction_metadata`.
fn transaction_metadata(
    node: &Node<'_>,
    wallet: &str,
    txid: &str,
    cache: &mut Cache,
    block_heights: &mut std::collections::HashMap<String, Value>,
) -> Result<Value> {
    let tx = match cache.get(txid).filter(|t| t.is_object()) {
        Some(tx) => tx.clone(),
        None => match node.call("gettransaction", json!([txid, true]), Some(wallet)) {
            Ok(tx) => {
                cache.insert(txid.to_owned(), tx.clone());
                tx
            }
            Err(_) => return Ok(json!({"block_height": null, "block_time": null})),
        },
    };
    let when = if descriptors::truthy(&tx["blocktime"]) {
        &tx["blocktime"]
    } else {
        &tx["time"]
    };
    let block_time = iso(when)?;
    let mut height = Value::Null;
    if descriptors::truthy(&tx["blockhash"]) {
        if let Some(hash) = tx["blockhash"].as_str() {
            if let Some(cached) = block_heights.get(hash) {
                height = cached.clone();
            } else if let Ok(header) = node.call("getblockheader", json!([hash]), None) {
                height = header["height"].clone();
                block_heights.insert(hash.to_owned(), height.clone());
            }
        } else if let Ok(header) = node.call("getblockheader", json!([tx["blockhash"]]), None) {
            height = header["height"].clone();
        }
    }
    Ok(json!({"block_height": height, "block_time": block_time}))
}

#[cfg(test)]
mod range_tests {
    use super::*;

    fn request(end: i64) -> Value {
        json!({"desc": "wsh(sortedmulti(2,a,b,c))#x", "timestamp": 0, "internal": false,
            "active": false, "range": [0, end]})
    }
    fn refused(start: i64, end: i64) -> Value {
        json!({"success": false, "error": {"code": -4, "message": format!(
            "Could not add descriptor 'wsh(x)#y': new range must include current range = [{start},{end}]"
        )}})
    }

    #[test]
    fn a_core_topped_up_range_is_imported_again_over_cores_range() {
        let requests = [request(30), request(20)];
        let results = json!([refused(0, 1030), {"success": true}]);
        let retry = widened_to_core_ranges(&requests, &results).unwrap();
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0]["range"], json!([0, 1030]));
        assert_eq!(retry[0]["desc"], requests[0]["desc"]);
        assert_eq!(retry[0]["timestamp"], 0);
    }

    #[test]
    fn other_failures_are_never_retried() {
        let other = json!({"success": false, "error": {"code": -5, "message": "Rescan failed"}});
        assert!(widened_to_core_ranges(&[request(30)], &json!([other])).is_none());
        // A range failure next to another failure reports the other one.
        let mixed = json!([refused(0, 1030), other]);
        assert!(widened_to_core_ranges(&[request(30), request(20)], &mixed).is_none());
        // Core's range already inside the request: not a range problem.
        assert!(widened_to_core_ranges(&[request(1030)], &json!([refused(0, 1030)])).is_none());
        assert!(widened_to_core_ranges(&[request(30)], &json!([{"success": true}])).is_none());
        assert!(widened_to_core_ranges(&[request(30)], &json!([])).is_none());
    }

    #[test]
    fn only_cores_exact_range_message_is_parsed() {
        assert_eq!(
            core_current_range("new range must include current range = [0,1000]"),
            Some((0, 1000))
        );
        // Bitcoin Core 31.0's text, from a regtest node.
        assert_eq!(
            core_current_range(
                "Could not add descriptor 'wsh(sortedmulti(2,[a3bbd92b/84h/1h/0h]tpub/0/*))#khakmn2v': \
                 new range must include current range = [0,1025]"
            ),
            Some((0, 1025))
        );
        for text in [
            "new range must include current range = [5,1]",
            "new range must include current range = [-1,4]",
            "new range must include current range = [0,x]",
            "new range must include current range = [0,1000] later",
            "range = [0,1000]",
        ] {
            assert_eq!(core_current_range(text), None, "{text}");
        }
    }
}

#[cfg(test)]
mod named_tests {
    use super::*;
    use kassiber_store::rusqlite::Connection;

    const NAMED: &str = "4c2c835b985eb7a27619a898f1921b714b564910c2083fc07baa517b5256e7e6";
    const OTHER: &str = "be393efd9958c0832e889fc9fb49e87339f00e56ba783a40e92b7bc8f14b5dc7";

    const AT: &str = "2026-12-03T10:00:00Z";
    /// 2026-12-03T10:00:00Z in unix seconds.
    const AT_UNIX: i64 = 1_796_292_000;

    fn book() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE wallets (id TEXT PRIMARY KEY, kind TEXT, config_json TEXT DEFAULT '{}');
             INSERT INTO wallets (id, kind) VALUES ('bark', 'btcpay'), ('strike', 'strike'),
                ('core', 'descriptor'), ('kraken', 'kraken'), ('csv', 'custom');
             INSERT INTO wallets VALUES ('bound', 'custom', '{\"exchange_platform_binding\": \"river\"}');
             CREATE TABLE transactions (profile_id TEXT, wallet_id TEXT, direction TEXT,
                external_id TEXT, raw_json TEXT, asset TEXT DEFAULT 'BTC',
                kind TEXT DEFAULT 'withdrawal', excluded INTEGER DEFAULT 0,
                occurred_at TEXT DEFAULT '2026-12-03T10:00:00Z', amount INTEGER DEFAULT 0,
                confirmed_at TEXT DEFAULT '2026-12-03T10:00:00Z');",
        )
        .unwrap();
        conn
    }
    fn row(conn: &Connection, wallet: &str, direction: &str, external: &str, raw: &Value) {
        conn.execute(
            "INSERT INTO transactions (profile_id, wallet_id, direction, external_id, raw_json)
             VALUES ('p', ?, ?, ?, ?)",
            [wallet, direction, external, &raw.to_string()],
        )
        .unwrap();
    }
    /// A row naming no txid: `(wallet, direction, external id, kind,
    /// occurred_at, msat, confirmed_at)`, not excluded unless `excluded`.
    #[allow(clippy::too_many_arguments)]
    fn movement(
        conn: &Connection,
        wallet: &str,
        direction: &str,
        external: &str,
        kind: &str,
        occurred: &str,
        msat: i64,
        confirmed: Option<&str>,
        excluded: bool,
    ) {
        conn.execute(
            "INSERT INTO transactions (profile_id, wallet_id, direction, external_id, raw_json,
                kind, occurred_at, amount, confirmed_at, excluded)
             VALUES ('p', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            kassiber_store::rusqlite::params![
                wallet,
                direction,
                external,
                json!({"vin": [{"txid": "bb", "vout": 0}]}).to_string(),
                kind,
                occurred,
                msat,
                confirmed,
                excluded
            ],
        )
        .unwrap();
    }

    #[test]
    fn named_receipts_come_from_other_wallets_sends_and_stored_unvalued_inputs() {
        let conn = book();
        // A Bark send names its transaction_hash; a platform withdrawal its txid.
        row(
            &conn,
            "bark",
            "outbound",
            "btcpay-bark:s:5-1",
            &json!({"source": "btcpay_bark_wallet", "transaction_hash": NAMED.to_uppercase()}),
        );
        row(&conn, "strike", "outbound", "w-1", &json!({"txid": OTHER}));
        // Receipts in other wallets and this wallet's own sends name nothing.
        row(
            &conn,
            "bark",
            "inbound",
            "btcpay-bark:s:6-1",
            &json!({"transaction_hash": "11".repeat(32)}),
        );
        row(
            &conn,
            "core",
            "outbound",
            &"22".repeat(32),
            &json!({"txid": "22".repeat(32)}),
        );
        row(
            &conn,
            "strike",
            "outbound",
            "w-2",
            &json!(["not", "an", "object"]),
        );
        row(
            &conn,
            "strike",
            "outbound",
            "w-3",
            &json!({"txid": "not-a-txid"}),
        );
        // This wallet stored the Bark receipt unvalued and the other valued.
        row(
            &conn,
            "core",
            "inbound",
            NAMED,
            &json!({"vin": [{"txid": "bb", "vout": 0}]}),
        );
        row(
            &conn,
            "core",
            "inbound",
            OTHER,
            &json!({"vin": [{"txid": "bb", "vout": 1,
            "prevout": {"scriptpubkey": "0014aa", "value": 5}}]}),
        );
        let named = named(&conn, "p", "core").unwrap();
        assert_eq!(
            named.txids,
            BTreeSet::from([NAMED.to_owned(), OTHER.to_owned()])
        );
        assert_eq!(named.incomplete, BTreeSet::from([NAMED.to_owned()]));
        // No send names anything: no extra Core request is ever planned.
        let empty = book();
        row(
            &empty,
            "core",
            "inbound",
            NAMED,
            &json!({"vin": [{"txid": "bb", "vout": 0}]}),
        );
        let named = super::named(&empty, "p", "core").unwrap();
        assert!(named.txids.is_empty() && named.incomplete.is_empty());
    }

    #[test]
    fn receipts_around_a_withdrawal_naming_no_txid_are_named_too() {
        let conn = book();
        // A Kraken withdrawal of 300,000 sat naming no txid, and a bound
        // generic import's of 100,000 sat a week later.
        movement(
            &conn,
            "kraken",
            "outbound",
            "kraken:L1",
            "withdrawal",
            AT,
            300_000_000,
            Some(AT),
            false,
        );
        movement(
            &conn,
            "bound",
            "outbound",
            "csv:1",
            "withdrawal",
            "2026-12-10T10:00:00Z",
            100_000_000,
            Some(AT),
            false,
        );
        // No window: an excluded withdrawal, a trade, an unbound generic import.
        movement(
            &conn,
            "kraken",
            "outbound",
            "kraken:L2",
            "withdrawal",
            "2026-12-20T10:00:00Z",
            900_000_000,
            None,
            true,
        );
        movement(
            &conn,
            "kraken",
            "outbound",
            "kraken:L3",
            "sell",
            "2026-12-20T10:00:00Z",
            900_000_000,
            None,
            false,
        );
        movement(
            &conn,
            "csv",
            "outbound",
            "csv:2",
            "withdrawal",
            "2026-12-20T10:00:00Z",
            900_000_000,
            None,
            false,
        );
        let receipt = |n: u8| format!("{n:02x}").repeat(32);
        // This wallet's stored receipts, all with an unvalued input.
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(1),
            "deposit",
            "2026-12-03T12:00:00Z",
            299_000_000,
            Some(AT),
            false,
        );
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(2),
            "deposit",
            "2026-12-03T12:00:00Z",
            300_000_001,
            Some(AT),
            false,
        );
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(3),
            "deposit",
            "2026-12-08T10:00:01Z",
            1_000,
            Some(AT),
            false,
        );
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(4),
            "deposit",
            "2026-12-03T12:00:00Z",
            1_000,
            None,
            false,
        );
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(5),
            "deposit",
            "2026-12-10T09:00:00Z",
            100_000_000,
            Some(AT),
            false,
        );
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(6),
            "deposit",
            "2026-12-20T10:00:00Z",
            900_000_000,
            Some(AT),
            false,
        );
        let named = named(&conn, "p", "core").unwrap();
        assert!(named.txids.is_empty());
        assert_eq!(
            named.windows,
            vec![
                (AT_UNIX - 86_400, AT_UNIX + 4 * 86_400, 300_000_000),
                (
                    AT_UNIX + 7 * 86_400 - 86_400,
                    AT_UNIX + 11 * 86_400,
                    100_000_000
                ),
            ]
        );
        // At most the withdrawal, inside its window, confirmed.
        assert_eq!(named.incomplete, BTreeSet::from([receipt(1), receipt(5)]));
        let wants = |at: i64, msat: i64| named.wants(&receipt(9), Some(at), Some(msat));
        assert!(wants(AT_UNIX - 86_400, 300_000_000) && wants(AT_UNIX + 4 * 86_400, 1));
        assert!(!wants(AT_UNIX - 86_401, 1) && !wants(AT_UNIX + 4 * 86_400 + 1, 1));
        assert!(!wants(AT_UNIX, 300_000_001) && !wants(AT_UNIX, 0));
        assert!(
            !named.wants(&receipt(9), None, Some(1))
                && !named.wants(&receipt(9), Some(AT_UNIX), None)
        );
        // A withdrawal naming its txid names only that receipt.
        let conn = book();
        movement(
            &conn,
            "core",
            "inbound",
            &receipt(1),
            "deposit",
            "2026-12-03T12:00:00Z",
            299_000_000,
            Some(AT),
            false,
        );
        row(
            &conn,
            "kraken",
            "outbound",
            "kraken:L1",
            &json!({"txid": receipt(7)}),
        );
        let named = super::named(&conn, "p", "core").unwrap();
        assert!(named.windows.is_empty() && named.incomplete.is_empty());
        assert_eq!(named.txids, BTreeSet::from([receipt(7)]));
        // Coinbase names it in `network.hash`.
        let conn = book();
        row(
            &conn,
            "strike",
            "outbound",
            "cb-1",
            &json!({"network": {"hash": receipt(8)}}),
        );
        assert_eq!(
            super::named(&conn, "p", "core").unwrap().txids,
            BTreeSet::from([receipt(8)])
        );
    }

    #[test]
    fn only_every_input_valued_counts_as_valued() {
        let valued = json!({"scriptpubkey": "0014aa", "value": 5});
        assert!(inputs_valued(&json!({"vin": [{"prevout": valued}]})));
        assert!(!inputs_valued(
            &json!({"vin": [{"prevout": valued}, {"txid": "bb"}]})
        ));
        assert!(!inputs_valued(&json!({"vin": [{"prevout": {"value": 5}}]})));
        assert!(!inputs_valued(&json!({"vin": []})));
        assert!(!inputs_valued(&json!({})));
    }
}

#[cfg(test)]
mod block_input_tests {
    use super::block_inputs;
    use serde_json::json;

    fn reply(vout: serde_json::Value) -> serde_json::Value {
        json!({"txid": "AA", "vin": [{"txid": "BB", "vout": vout,
            "prevout": {"value": 0.0001, "scriptPubKey": {"hex": "0014ab"}}}]})
    }

    /// Core's reply values the graph's inputs only when each names the same
    /// coin: the txid in any case, the output index exactly.
    #[test]
    fn a_reply_spending_another_output_values_nothing() {
        let graph = json!({"txid": "aa", "vin": [{"txid": "bb", "vout": 0}]});
        assert!(block_inputs(&graph, "aa", &reply(json!(0))).is_some());
        assert!(block_inputs(&graph, "aa", &reply(json!(1))).is_none());
        assert!(block_inputs(&graph, "aa", &reply(json!("0"))).is_none());
    }
}
