//! Preparation-only Bitcoin compatibility descriptor discovery. This ports
//! `discover_compatibility_descriptor_targets`, not BDK's ordinary Electrum
//! observer. Targets are candidate scripts; the coordinator owns observation,
//! ownership and custody policy.
//! Nothing in this module opens a database or persists a scan checkpoint.
use crate::descriptors::{self, Plan};
use kassiber_chain::{Backend, ElectrumClient, HttpClient};
use kassiber_envelope::AppError;
use kassiber_net::{Consent, Gate};
use kassiber_pyjson::BigInt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, AppError>;

/// The caller supplies the current scope again when starting the action. A
/// future apply coordinator must recheck it before publishing prepared facts.
#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    pub database_instance: String,
    pub profile_id: String,
    pub wallet_id: String,
    pub environment_id: String,
    pub source_revision: String,
}

/// Cooperative stop between derivation/protocol batches and around HTTP work.
/// In-flight I/O retains the supplied overall deadline and backend timeout.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

/// A request can add synchronous authority checks at protocol boundaries.
/// Parallel fetches require a control that can run those same checks in workers.
pub trait Control {
    fn check(&self, deadline: Instant) -> Result<()>;
    fn parallel(&self) -> Option<&(dyn Control + Sync)> {
        None
    }
    fn progress(&self, _event: Value) -> Result<()> {
        Ok(())
    }
}

pub struct Checked<'a> {
    pub cancel: &'a Cancellation,
    pub check: &'a dyn Fn() -> Result<()>,
}

impl Control for Checked<'_> {
    fn check(&self, deadline: Instant) -> Result<()> {
        self.cancel.check(deadline)?;
        (self.check)()
    }
}

impl Control for Cancellation {
    fn check(&self, deadline: Instant) -> Result<()> {
        Cancellation::check(self, deadline)
    }
    fn parallel(&self) -> Option<&(dyn Control + Sync)> {
        Some(self)
    }
}

pub(crate) fn fetch_pool<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    control: &dyn Control,
    fetch: impl Fn(&T, &dyn Control) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let workers = workers.clamp(1, items.len().max(1));
    if let Some(parallel) = control
        .parallel()
        .filter(|_| items.len() > 1 && workers > 1)
    {
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        std::thread::scope(|threads| {
            let fetch = &fetch;
            let next = &next;
            let failed = &failed;
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    threads.spawn(move || -> Result<Vec<(usize, R)>> {
                        let mut local = Vec::new();
                        loop {
                            if failed.load(Ordering::Relaxed) {
                                return Ok(local);
                            }
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            let Some(item) = items.get(idx) else {
                                return Ok(local);
                            };
                            match fetch(item, parallel) {
                                Ok(value) => local.push((idx, value)),
                                Err(err) => {
                                    failed.store(true, Ordering::Relaxed);
                                    return Err(err);
                                }
                            }
                        }
                    })
                })
                .collect();
            let mut ordered: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
            let mut first_err: Option<AppError> = None;
            for handle in handles {
                match handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                {
                    Ok(batch) => {
                        for (idx, value) in batch {
                            ordered[idx] = Some(value);
                        }
                    }
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                }
            }
            if let Some(err) = first_err {
                return Err(err);
            }
            Ok(ordered
                .into_iter()
                .map(|slot| slot.expect("every work-queue item completed"))
                .collect())
        })
    } else {
        items.iter().map(|item| fetch(item, control)).collect()
    }
}

pub(crate) fn fetch_group<T: Sync, R: Send>(
    items: &[T],
    control: &dyn Control,
    fetch: impl Fn(&T, &dyn Control) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    fetch_pool(items, items.len(), control, fetch)
}
/// See [`Cancellation::watch`]. Dropping it ends the watch.
pub(crate) struct Watch {
    done: Arc<AtomicBool>,
    thread: std::thread::Thread,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

impl Cancellation {
    /// Withdraws `consent` as soon as this is cancelled. That ends a request a
    /// slow server has not answered, so nobody waits for its time limit.
    pub(crate) fn watch(&self, consent: &kassiber_net::Consent) -> Watch {
        let done = Arc::new(AtomicBool::new(false));
        let (cancel, consent, ended) = (self.clone(), consent.clone(), done.clone());
        let watcher = std::thread::spawn(move || {
            while !ended.load(Ordering::Acquire) {
                if cancel.cancelled() {
                    return consent.revoke();
                }
                std::thread::park_timeout(Duration::from_millis(50));
            }
        });
        let thread = watcher.thread().clone();
        Watch { done, thread }
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    fn going(&self) -> Result<()> {
        if self.cancelled() {
            return Err(AppError::new("cancelled", "Wallet discovery was cancelled"));
        }
        Ok(())
    }
    /// Whatever a cancelled request ran into, it was cancelled.
    pub(crate) fn reason(&self, error: AppError) -> AppError {
        self.going().err().unwrap_or(error)
    }
    pub(crate) fn check(&self, deadline: Instant) -> Result<()> {
        self.going()?;
        if Instant::now() >= deadline {
            return Err(kassiber_net::Error::InvalidTimeout.app_error());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Esplora,
    Electrum,
}

/// An immutable, request-local snapshot. Constructing it derives no address and
/// opens no connection. It deliberately has no Debug/serialization projection.
pub struct CompatibilityDiscovery {
    scope: Scope,
    identity: Arc<()>,
    plan: Plan,
    backend: Backend,
    kind: Kind,
    checkpoint: Value,
    product_version: String,
}

/// A grant belongs to one exact action object, including its immutable wallet,
/// backend, checkpoint and scope. It cannot be reused for another scan, probe or
/// a reconfigured action, even if that action reaches the same endpoint.
pub struct DiscoveryConsent {
    identity: Arc<()>,
    transport: Consent,
    started: AtomicBool,
}
impl DiscoveryConsent {
    pub(crate) fn for_fetch(action: &CompatibilityDiscovery, transport: Consent) -> Self {
        Self {
            identity: action.identity.clone(),
            transport,
            started: AtomicBool::new(false),
        }
    }
    /// Call only after the user explicitly triggers this discovery action.
    pub fn explicit_trigger(action: &CompatibilityDiscovery) -> Self {
        Self {
            identity: action.identity.clone(),
            transport: Consent::explicit_trigger(action.backend.request()),
            started: AtomicBool::new(false),
        }
    }
    pub fn revoke(&self) {
        self.transport.revoke();
    }
}

fn unsupported() -> AppError {
    AppError::new(
        "not_implemented",
        "Compatibility discovery supports Bitcoin and Liquid descriptor wallets over Esplora and Electrum only",
    )
}

/// Discovery output with live protocol observations retained for immediate
/// reuse by `Acquisition`, avoiding duplicate scripthash polls and extra
/// Electrum TCP/TLS handshakes within the same wallet fetch.
pub(crate) struct DiscoveredTargets {
    pub targets: Vec<Value>,
    pub esplora_tip_hash: Option<String>,
    pub esplora_stats: HashMap<String, Value>,
    pub electrum_client: Option<ElectrumClient>,
    pub electrum_tip: Option<(String, u32)>,
    pub electrum_statuses: HashMap<String, Value>,
}

impl CompatibilityDiscovery {
    /// This is an internal compatibility-route building block, not the product
    /// sync dispatcher. Ordinary Electrum must keep its BDK observer route.
    pub fn new(
        scope: Scope,
        wallet_config: &Value,
        backend_config: &Value,
        checkpoint: &Value,
        product_version: &str,
    ) -> Result<Self> {
        if !wallet_config.is_object() || !backend_config.is_object() {
            return Err(AppError::new(
                "validation",
                "Invalid discovery configuration",
            ));
        }
        let mut backend_config = backend_config.clone();
        if let Some(raw) = backend_config.get("config_json").and_then(Value::as_str) {
            let nested: Value = serde_json::from_str(raw)
                .map_err(|_| AppError::new("validation", "Invalid backend configuration JSON"))?;
            backend_config["config"] = nested;
        }
        if wallet_config
            .get("sp_descriptor")
            .is_some_and(descriptors::truthy)
            || wallet_config
                .get("silent_payment")
                .is_some_and(descriptors::truthy)
        {
            return Err(unsupported());
        }
        let plan = descriptors::load(wallet_config)
            .map_err(descriptors::Error::into_app)?
            .ok_or_else(unsupported)?;
        if !matches!(plan.chain.as_str(), "bitcoin" | "liquid") {
            return Err(unsupported());
        }
        let kind = match field(&backend_config, "kind").and_then(Value::as_str) {
            Some("esplora" | "mempool") => Kind::Esplora,
            Some("electrum") => Kind::Electrum,
            _ => return Err(unsupported()),
        };
        validate_backend(&plan, &backend_config, wallet_config)?;
        for key in ["esplora_scripthashes", "electrum_scripthash_statuses"] {
            if checkpoint
                .get(key)
                .is_some_and(|v| descriptors::truthy(v) && !v.is_object())
            {
                return Err(AppError::new(
                    "validation",
                    "Invalid descriptor discovery checkpoint",
                ));
            }
        }
        Ok(Self {
            scope,
            identity: Arc::new(()),
            plan,
            backend: Backend::new(&backend_config, matches!(kind, Kind::Electrum))?,
            kind,
            checkpoint: if checkpoint.is_object() {
                checkpoint.clone()
            } else {
                json!({})
            },
            product_version: product_version.into(),
        })
    }

    /// Returns Python's preparation shape, including an empty history_cache.
    /// No durable state is changed; a failed/cancelled scan returns no targets.
    pub fn run(
        &self,
        gate: &Gate,
        current_scope: &Scope,
        consent: Option<&DiscoveryConsent>,
        deadline: Instant,
        cancel: &dyn Control,
        progress: impl FnMut(Value),
    ) -> Result<Value> {
        self.run_with_pool(
            gate,
            current_scope,
            consent,
            deadline,
            cancel,
            None,
            progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_with_pool(
        &self,
        gate: &Gate,
        current_scope: &Scope,
        consent: Option<&DiscoveryConsent>,
        deadline: Instant,
        cancel: &dyn Control,
        pool: Option<Arc<kassiber_net::HttpPool>>,
        progress: impl FnMut(Value),
    ) -> Result<Value> {
        let discovered = self.run_inner(
            gate,
            current_scope,
            consent,
            deadline,
            cancel,
            pool,
            false,
            progress,
        )?;
        Ok(json!({"targets": discovered.targets, "history_cache": {}}))
    }

    /// Run discovery for an immediately following `Acquisition`, retaining the
    /// live Esplora stats (anchored by a pre-scan tip read) or open Electrum
    /// connection and subscribed statuses so acquisition does not duplicate them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_for_fetch(
        &self,
        gate: &Gate,
        current_scope: &Scope,
        consent: Option<&DiscoveryConsent>,
        deadline: Instant,
        cancel: &dyn Control,
        pool: Option<Arc<kassiber_net::HttpPool>>,
        progress: impl FnMut(Value),
    ) -> Result<DiscoveredTargets> {
        self.run_inner(
            gate,
            current_scope,
            consent,
            deadline,
            cancel,
            pool,
            !kassiber_net::is_taped(),
            progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_inner(
        &self,
        gate: &Gate,
        current_scope: &Scope,
        consent: Option<&DiscoveryConsent>,
        deadline: Instant,
        cancel: &dyn Control,
        pool: Option<Arc<kassiber_net::HttpPool>>,
        retain_for_acquisition: bool,
        mut progress: impl FnMut(Value),
    ) -> Result<DiscoveredTargets> {
        cancel.check(deadline)?;
        if current_scope != &self.scope {
            return Err(AppError::new(
                "stale_context",
                "Wallet discovery scope changed",
            ));
        }
        let proof = consent
            .filter(|proof| Arc::ptr_eq(&proof.identity, &self.identity))
            .ok_or_else(|| {
                AppError::new(
                    "interaction_required",
                    "Wallet discovery requires consent for this exact action",
                )
            })?;
        // Even a fixed descriptor or an entirely cached scan must obey offline
        // policy. Authorization itself performs no DNS, socket or write.
        gate.authorize(
            self.backend.request().clone(),
            Some(proof.transport.clone()),
        )
        .map_err(|e| e.app_error())?;
        if proof.started.swap(true, Ordering::SeqCst) {
            return Err(AppError::new(
                "interaction_required",
                "Wallet discovery consent was already used",
            ));
        }
        let mut esplora_tip_hash = None;
        let mut esplora_stats = HashMap::new();
        let mut electrum_client = None;
        let mut electrum_tip = None;
        let mut electrum_statuses = HashMap::new();
        let targets = match self.kind {
            Kind::Esplora => {
                let mut client =
                    HttpClient::new(self.backend.clone(), gate.clone(), &self.product_version);
                if let Some(pool) = pool {
                    client = client.with_pool(pool);
                }
                let workers = self.backend.batch_size().clamp(1, 8);
                let captured = Mutex::new(HashMap::new());
                let captured_tip: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
                let targets = scan_plan(
                    &self.plan,
                    &self.checkpoint,
                    workers,
                    cancel,
                    deadline,
                    &mut progress,
                    |targets| {
                        fetch_group(targets, cancel, |target, control| {
                            control.check(deadline)?;
                            let hash = esplora_query_hash(
                                target["script_pubkey"].as_str().expect("derived script"),
                            )?;
                            let cached =
                                &self.checkpoint["esplora_scripthashes"][&hash]["tx_count"];
                            if crate::compatibility_cache::esplora_hashes_current(&self.checkpoint)
                                && counter(cached)? > 0.into()
                            {
                                return Ok(true);
                            }
                            if retain_for_acquisition {
                                captured_tip.get_or_init(|| {
                                    client.esplora_tip_hash_checked(
                                        Some(&proof.transport),
                                        deadline,
                                        &|| control.check(deadline),
                                    )
                                });
                                control.check(deadline)?;
                            }
                            let stats = client.get_json_checked(
                                &format!("scripthash/{hash}"),
                                Some(&proof.transport),
                                deadline,
                                &|| control.check(deadline),
                            )?;
                            control.check(deadline)?;
                            let used = has_history(&stats)?;
                            if retain_for_acquisition {
                                captured
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(hash, stats);
                            }
                            Ok(used)
                        })
                    },
                )?;
                if retain_for_acquisition {
                    esplora_tip_hash = captured_tip.into_inner().flatten();
                    esplora_stats = captured.into_inner().unwrap_or_else(|e| e.into_inner());
                }
                targets
            }
            Kind::Electrum => {
                let mut client = ElectrumClient::connect_checked(
                    self.backend.clone(),
                    gate,
                    Some(proof.transport.clone()),
                    deadline,
                    &|| cancel.check(deadline),
                )?
                .reconnecting(true);
                let mut sampled_tip = false;
                let mut statuses: HashMap<String, Value> = self.checkpoint
                    ["electrum_scripthash_statuses"]
                    .as_object()
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .unwrap_or_default();
                let mut live_statuses: HashMap<String, Value> = HashMap::new();
                let targets = scan_plan(
                    &self.plan,
                    &self.checkpoint,
                    self.backend.batch_size(),
                    cancel,
                    deadline,
                    &mut progress,
                    |targets| {
                        cancel.check(deadline)?;
                        let hashes = targets
                            .iter()
                            .map(|t| {
                                script_hash(t["script_pubkey"].as_str().expect("derived script"))
                            })
                            .collect::<Result<Vec<_>>>()?;
                        let missing: Vec<_> = hashes
                            .iter()
                            .filter(|hash| statuses.get(*hash).is_none_or(Value::is_null))
                            .cloned()
                            .collect();
                        if !missing.is_empty() {
                            if retain_for_acquisition && !sampled_tip {
                                sampled_tip = true;
                                if let (Some(fp), Some(height)) = client.tip_anchor(deadline) {
                                    electrum_tip = Some((fp, height));
                                }
                                cancel.check(deadline)?;
                            }
                            let requests = missing
                                .iter()
                                .map(|hash| {
                                    ("blockchain.scripthash.subscribe".into(), json!([hash]))
                                })
                                .collect::<Vec<_>>();
                            let replies =
                                client.batch_call_checked(&requests, deadline, &|| {
                                    cancel.check(deadline)
                                })?;
                            cancel.check(deadline)?;
                            for (hash, status) in missing.into_iter().zip(replies) {
                                if retain_for_acquisition {
                                    live_statuses.insert(hash.clone(), status.clone());
                                }
                                statuses.insert(hash, status);
                            }
                        }
                        Ok(hashes
                            .iter()
                            .map(|hash| statuses.get(hash).is_some_and(|v| !v.is_null()))
                            .collect())
                    },
                )?;
                if retain_for_acquisition {
                    electrum_client = Some(client);
                    electrum_statuses = live_statuses;
                }
                targets
            }
        };
        cancel.check(deadline)?;
        Ok(DiscoveredTargets {
            targets,
            esplora_tip_hash,
            esplora_stats,
            electrum_client,
            electrum_tip,
            electrum_statuses,
        })
    }
}

/// `validate_backend_for_wallet`'s chain and network agreement, plus the
/// local chain instance binding. Inert: names come from saved settings only.
pub(crate) fn validate_backend(
    plan: &Plan,
    backend_config: &Value,
    wallet_config: &Value,
) -> Result<()> {
    validate_backend_scope(&plan.chain, &plan.network, backend_config, wallet_config)
}

/// `validate_backend` for an explicit chain and network (an address list).
pub(crate) fn validate_backend_scope(
    chain: &str,
    network: &str,
    backend_config: &Value,
    wallet_config: &Value,
) -> Result<()> {
    let name = field(backend_config, "name")
        .and_then(Value::as_str)
        .unwrap_or("candidate");
    if let Some(configured) = field(backend_config, "chain") {
        let expected = descriptors::normalize_chain(&descriptors::text(configured))
            .map_err(descriptors::Error::into_app)?;
        if expected != chain {
            return Err(AppError::new(
                "app_error",
                format!(
                    "Backend '{name}' is configured for {expected}, but source refresh requires {}",
                    chain
                ),
            ));
        }
    }
    if let Some(configured) = field(backend_config, "network") {
        let expected = descriptors::normalize_network(chain, &descriptors::text(configured))
            .map_err(descriptors::Error::into_app)?;
        if expected != network {
            return Err(AppError::new(
                "app_error",
                format!(
                    "Backend '{name}' is configured for {expected}, but source refresh requires {}",
                    network
                ),
            ));
        }
    }
    if let Some(instance) = field(backend_config, "chain_instance_id") {
        if Some(instance) != wallet_config.get("chain_instance_id") {
            return Err(AppError::new(
                "book_network_mismatch",
                "Backend belongs to another local chain instance",
            ));
        }
    }
    Ok(())
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let usable = |v: &&Value| !v.is_null() && v.as_str() != Some("");
    value
        .get(key)
        .filter(usable)
        .or_else(|| value.get("config").and_then(|c| c.get(key)).filter(usable))
}

fn counter(value: &Value) -> Result<BigInt> {
    if !descriptors::truthy(value) {
        return Ok(0.into());
    }
    integer(value)
        .ok_or_else(|| AppError::new("protocol_error", "Invalid descriptor history counter"))
}

fn has_history(stats: &Value) -> Result<bool> {
    if !stats.is_object()
        || ["chain_stats", "mempool_stats"].iter().any(|key| {
            stats
                .get(key)
                .is_some_and(|v| descriptors::truthy(v) && !v.is_object())
        })
    {
        return Err(AppError::new(
            "protocol_error",
            "Invalid descriptor history statistics",
        ));
    }
    let count =
        counter(&stats["chain_stats"]["tx_count"])? + counter(&stats["mempool_stats"]["tx_count"])?;
    Ok(count > 0.into())
}

/// CPython int coercion used by discovery checkpoints and server counters.
pub(crate) fn integer(value: &Value) -> Option<BigInt> {
    match value {
        Value::String(s) => kassiber_pytext::parse_int(s).ok(),
        Value::Bool(b) => Some(u32::from(*b).into()),
        Value::Number(n) => kassiber_pytext::parse_int(&n.to_string()).ok().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite())
                .and_then(|f| kassiber_pytext::parse_int(&format!("{:.0}", f.trunc())).ok())
        }),
        _ => None,
    }
}

/// Electrum uses SHA-256 with the digest bytes reversed.
pub(crate) fn script_hash_bytes(bytes: &[u8]) -> String {
    let mut digest = Sha256::digest(bytes);
    digest.reverse();
    digest_hex(&digest)
}

fn digest_hex(digest: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Electrum script hash encoded for JSON-RPC.
pub fn script_hash(script: &str) -> Result<String> {
    Ok(script_hash_bytes(&decode_script(script)?))
}

/// Esplora encodes SHA-256 in digest order. Frozen test tapes used Electrum order.
pub(crate) fn esplora_query_hash(script: &str) -> Result<String> {
    if kassiber_net::uses_legacy_tape() {
        return script_hash(script);
    }
    Ok(digest_hex(&Sha256::digest(decode_script(script)?)))
}

fn decode_script(script: &str) -> Result<Vec<u8>> {
    use bitcoin::hex::FromHex;
    Vec::<u8>::from_hex(script).map_err(|_| AppError::new("validation", "Invalid script encoding"))
}

fn scan_plan(
    plan: &Plan,
    checkpoint: &Value,
    batch_size: usize,
    cancel: &dyn Control,
    deadline: Instant,
    progress: &mut impl FnMut(Value),
    mut used: impl FnMut(&[Value]) -> Result<Vec<bool>>,
) -> Result<Vec<Value>> {
    let mut targets = Vec::new();
    let mut checked = 0;
    for branch in &plan.branches {
        cancel.check(deadline)?;
        let gap = if branch.ranged() { plan.gap_limit } else { 1 };
        if gap <= 1 {
            targets.extend(
                plan.derive(Some(branch.index), 0, 1)
                    .map_err(descriptors::Error::into_app)?,
            );
            continue;
        }
        let highest = integer(&checkpoint["highest_used"][branch.index.to_string()])
            .filter(|n| n >= &0.into());
        let mut index = 0u32;
        if let Some(highest) = highest {
            let highest = u32::try_from(highest)
                .ok()
                .filter(|n| *n < (1 << 31) - 1)
                .ok_or_else(|| {
                    AppError::new("validation", "Invalid descriptor discovery checkpoint")
                })?;
            // Derive known prefixes in bounded batches, checking cancellation
            // and deadlines even when no network request is needed.
            while index <= highest {
                cancel.check(deadline)?;
                let end = index.saturating_add(100).min(highest + 1);
                targets.extend(
                    plan.derive(Some(branch.index), index, end)
                        .map_err(descriptors::Error::into_app)?,
                );
                index = end;
            }
        }
        let mut unused = 0;
        while unused < gap {
            cancel.check(deadline)?;
            let end = index
                .checked_add(u32::try_from(batch_size).unwrap_or(u32::MAX))
                .filter(|n| *n <= 1 << 31)
                .ok_or_else(|| {
                    AppError::new("validation", "Descriptor discovery range exhausted")
                })?;
            let batch = plan
                .derive(Some(branch.index), index, end)
                .map_err(descriptors::Error::into_app)?;
            if batch.is_empty() {
                break;
            }
            let usage = used(&batch)?;
            cancel.check(deadline)?;
            if usage.len() != batch.len() {
                return Err(AppError::new("app_error", "Compatibility descriptor discovery returned an unexpected number of usage checks"));
            }
            checked += batch.len();
            for (target, is_used) in batch.into_iter().zip(usage) {
                targets.push(target);
                unused = if is_used { 0 } else { unused + 1 };
                index += 1;
                if unused >= gap {
                    break;
                }
            }
            let event = json!({"phase":"discovery","targets_checked":checked,"retained_targets":targets.len(),
                "branch_index":branch.index,"gap_limit":gap,"unused_streak":unused,"processed":checked});
            progress(event.clone());
            cancel.progress(event)?;
        }
    }
    Ok(targets)
}

#[cfg(test)]
mod tests;
