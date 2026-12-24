//! Live updates: a standing, read-only connection to the user's own Electrum
//! server for the wallets that have the switch on. A notice is only a reason to
//! run the normal sync, which reads and verifies everything itself.
//!
//! Nothing connects until [`Sessions::apply`] names a wallet and its binding,
//! which the desktop does only while that wallet's switch is on.
use crate::{
    addresses, database_error, descriptors, freshness::sources::onchain_backend_selection,
    publication::row::or_text, scan::script_hash_bytes,
};
use kassiber_chain::{Backend, Consent, ElectrumClient};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_net::Gate;
use kassiber_setup::backends::Config;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, AppError>;

/// How soon a switched-off or revoked connection is noticed while it waits.
const SLICE: Duration = Duration::from_secs(1);
const REPLY: Duration = Duration::from_secs(15);
const PING: Duration = Duration::from_secs(60);
/// Waits between attempts, in seconds; the last one repeats.
const RETRY: [u64; 5] = [10, 30, 60, 120, 300];
/// A connection that held this long starts the waits over.
const STEADY: Duration = Duration::from_secs(300);

/// What makes a wallet the same wallet.
const KEYS: [&str; 6] = [
    "descriptor",
    "change_descriptor",
    "xpub",
    "script_types",
    "network",
    "chain_instance_id",
];
/// What makes a server setting the same server over the same route. A new name
/// or note keeps the switch on.
const ROUTE: [&str; 7] = [
    "url",
    "chain",
    "network",
    "tor_proxy",
    // The other name `kassiber_chain::Backend` reads a proxy from.
    "proxy",
    "certificate",
    "insecure",
];

fn stopped() -> AppError {
    AppError::new("cancelled", "Live updates were switched off")
}

/// The consent no longer covers what a sync would contact.
pub fn changed() -> AppError {
    AppError::new(
        "stale_context",
        "The wallet or its server changed since live updates were switched on",
    )
}

/// A wallet that can have live updates, and what the consent covers: this
/// wallet's keys on this server. Any change to either gives another binding.
pub struct Target {
    pub wallet: String,
    pub backend_name: String,
    pub binding: String,
    backend: Value,
}

/// `None` unless the wallet is a plain Bitcoin descriptor wallet on an Electrum
/// server marked as the user's own, with no other source an update would
/// contact. Public servers should not carry standing connections.
fn binding(
    book: &str,
    profile: &str,
    wallet: &str,
    config: &Value,
    backend: &Value,
) -> Option<String> {
    let other_source = [
        "btcpay_provenance",
        "deprecated",
        "samourai",
        "source_file",
        "sync_source",
    ];
    if !matches!(config["chain"].as_str(), None | Some("" | "bitcoin"))
        || other_source
            .iter()
            .any(|key| config.get(*key).is_some_and(descriptors::truthy))
        || backend["kind"] != "electrum"
        || !matches!(backend["chain"].as_str(), None | Some("" | "bitcoin"))
        || backend["infrastructure_owner"] != "self"
    {
        return None;
    }
    // The book's own random identity keeps the saved value from confirming a
    // guess at the wallet's keys.
    let covered = json!([
        "live-updates-v1",
        book,
        profile,
        wallet,
        KEYS.map(|key| &config[key]),
        ROUTE.map(|key| &backend[key]),
    ]);
    Some(
        Sha256::digest(covered.to_string())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// The binding of one wallet and server, for the sync that a notice starts.
pub(crate) fn binding_of(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    config: &Value,
    backend: &Value,
) -> Result<Option<String>> {
    Ok(crate::sync::database_identity(conn)?
        .map(|id| or_text(&id))
        .and_then(|book| binding(&book, profile, wallet, config, backend)))
}

/// The active book's wallets that can have live updates: synced once and not
/// paused. Local reads only.
pub struct Offer<'a> {
    conn: &'a Connection,
    scope: Value,
    gate: Gate,
    pub targets: Vec<Target>,
}

pub fn offer<'a>(conn: &'a Connection, config: &Config, gate: Gate) -> Result<Offer<'a>> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let id = |key| get(&context, key).map(py_str).unwrap_or_default();
    let profile = id("profile_id");
    let mut offer = Offer {
        conn,
        scope: json!({"workspace_id": id("workspace_id"), "profile_id": profile}),
        gate,
        targets: Vec::new(),
    };
    let Some(book) = crate::sync::database_identity(conn)?.map(|id| or_text(&id)) else {
        return Ok(offer);
    };
    let Some((network, instance)) = crate::network::binding(conn, &profile)? else {
        return Ok(offer);
    };
    let mut servers = BTreeMap::new();
    let mut statement = conn
        .prepare(
            "SELECT w.id,w.config_json FROM wallets w JOIN freshness_source_states f
             ON f.profile_id=w.profile_id AND f.source_key='onchain_wallet:' || w.id
             WHERE w.profile_id=?1 AND w.kind='descriptor' AND f.paused=0
             AND f.last_success_at IS NOT NULL ORDER BY w.id",
        )
        .map_err(database_error)?;
    let mut rows = statement.query(params![profile]).map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let wallet: String = row.get(0).map_err(database_error)?;
        let raw: String = row.get(1).map_err(database_error)?;
        let Ok(settings) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if addresses::policy(conn, &profile, &network, instance.as_deref(), &raw).is_err() {
            continue;
        }
        let Some(name) = onchain_backend_selection("descriptor", &raw) else {
            continue;
        };
        let Some(backend) = servers
            .entry(name.clone())
            .or_insert_with(|| crate::sync::resolve_backend(conn, config, &name).ok())
        else {
            continue;
        };
        if let Some(binding) = binding(&book, &profile, &wallet, &settings, backend) {
            offer.targets.push(Target {
                wallet,
                backend_name: backend["name"].as_str().unwrap_or(&name).to_owned(),
                binding,
                backend: backend.clone(),
            });
        }
    }
    Ok(offer)
}

impl Offer<'_> {
    /// The scripts the last sync covered: every revealed address and the
    /// wallet's own lookahead, which that sync already asked the server about.
    fn scripts(&self, wallet: &str) -> Result<BTreeSet<String>> {
        let (observed, _, _) = kassiber_setup::networks::read_snapshot(self.conn, || {
            addresses::snapshot(self.conn, wallet, &self.scope)
        })?;
        Ok(observed
            .spk_index()
            .inner()
            .all_spks()
            .values()
            .map(|script| script_hash_bytes(script.as_bytes()))
            .collect())
    }
}

/// What a connection reports about its wallets.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The server reports a change, or the connection just opened and missed
    /// what came before: a sync should look now.
    Changed(Vec<String>),
    /// The connection is gone; another attempt follows.
    Lost(Vec<String>),
}
/// Takes an event; `false` once nobody listens any more.
pub type Sink = Arc<dyn Fn(Event) -> bool + Send + Sync>;

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    live: AtomicBool,
    /// Counts replacements of `wallets`.
    revision: AtomicU64,
    /// The script hashes watched for each wallet.
    wallets: Mutex<BTreeMap<String, BTreeSet<String>>>,
}

impl Shared {
    fn wallets(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeSet<String>>> {
        self.wallets.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn watching(&self, changed: &HashSet<String>) -> Vec<String> {
        self.wallets()
            .iter()
            .filter(|(_, scripts)| changed.iter().any(|hash| scripts.contains(hash)))
            .map(|(wallet, _)| wallet.clone())
            .collect()
    }
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(stopped());
        }
        Ok(())
    }
}

/// One connection per server, however many of its wallets have the switch on:
/// servers limit the connections of one address.
struct Session {
    backend: Value,
    bindings: BTreeMap<String, String>,
    consent: Consent,
    shared: Arc<Shared>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::SeqCst);
        self.consent.revoke();
    }
}

/// The running connections. Dropping them ends every one.
#[derive(Default)]
pub struct Sessions(Vec<Session>);

impl Sessions {
    /// Ends every connection and names the wallets that had one.
    pub fn stop(&mut self) -> Vec<String> {
        std::mem::take(&mut self.0)
            .iter()
            .flat_map(|session| session.bindings.keys().cloned())
            .collect()
    }

    /// `"live"`, `"connecting"` (also between attempts), or `"off"`.
    pub fn state(&self, wallet: &str) -> &'static str {
        match self.0.iter().find(|s| s.bindings.contains_key(wallet)) {
            Some(session) if session.shared.live.load(Ordering::SeqCst) => "live",
            Some(_) => "connecting",
            None => "off",
        }
    }

    /// Makes the running connections cover exactly the `wanted` wallets
    /// (wallet to binding) that `offer` still offers under that binding.
    pub fn apply(
        &mut self,
        offer: &Offer<'_>,
        wanted: &BTreeMap<String, String>,
        sink: &Sink,
    ) -> Result<()> {
        let mut servers: Vec<(&Value, BTreeMap<String, String>)> = Vec::new();
        for target in &offer.targets {
            if wanted.get(&target.wallet) != Some(&target.binding) {
                continue;
            }
            let at = match servers.iter().position(|(b, _)| *b == &target.backend) {
                Some(at) => at,
                None => {
                    servers.push((&target.backend, BTreeMap::new()));
                    servers.len() - 1
                }
            };
            servers[at]
                .1
                .insert(target.wallet.clone(), target.binding.clone());
        }
        // A wallet that left takes its connection along: the server forgets
        // its scripts only with the socket. The others connect again below.
        self.0.retain(|session| {
            servers.iter().any(|(backend, bindings)| {
                **backend == session.backend
                    && session
                        .bindings
                        .iter()
                        .all(|(wallet, binding)| bindings.get(wallet) == Some(binding))
            })
        });
        for (backend, bindings) in servers {
            let running = self.0.iter().position(|s| s.backend == *backend);
            let mut scripts = BTreeMap::new();
            for wallet in bindings.keys() {
                match offer.scripts(wallet) {
                    Ok(found) => {
                        scripts.insert(wallet.clone(), found);
                    }
                    // A failed sync hides the addresses until the next good
                    // one; a connection that watches them already goes on.
                    Err(_) => {
                        if let Some(kept) =
                            running.and_then(|at| self.0[at].shared.wallets().get(wallet).cloned())
                        {
                            scripts.insert(wallet.clone(), kept);
                        }
                    }
                }
            }
            let bindings = bindings
                .into_iter()
                .filter(|(wallet, _)| scripts.contains_key(wallet))
                .collect::<BTreeMap<_, _>>();
            if let Some(at) = running {
                let session = &mut self.0[at];
                session.bindings = bindings;
                let mut current = session.shared.wallets();
                if *current != scripts {
                    *current = scripts;
                    session.shared.revision.fetch_add(1, Ordering::SeqCst);
                }
            } else if !bindings.is_empty() {
                // A server setting that cannot be used leaves the wallet `off`.
                self.0
                    .extend(start(backend, bindings, scripts, &offer.gate, sink.clone()));
            }
        }
        Ok(())
    }
}

fn start(
    settings: &Value,
    bindings: BTreeMap<String, String>,
    scripts: BTreeMap<String, BTreeSet<String>>,
    gate: &Gate,
    sink: Sink,
) -> Result<Session> {
    let backend = Backend::new(settings, true)?;
    let consent = Consent::narrowly_scoped(backend.request());
    let shared = Arc::new(Shared {
        wallets: Mutex::new(scripts),
        ..Shared::default()
    });
    let (grant, state, gate) = (consent.clone(), shared.clone(), gate.clone());
    std::thread::Builder::new()
        .name("wallet-live-updates".into())
        .spawn(move || run(&backend, &grant, &gate, &state, &sink))
        .map_err(|_| AppError::new("internal_error", "Could not start live updates"))?;
    Ok(Session {
        backend: settings.clone(),
        bindings,
        consent,
        shared,
    })
}

fn run(backend: &Backend, grant: &Consent, gate: &Gate, shared: &Shared, sink: &Sink) {
    let mut attempt = 0;
    while shared.check().is_ok() {
        let started = Instant::now();
        let _ = listen(backend, grant, gate, shared, sink);
        let was_live = shared.live.swap(false, Ordering::SeqCst);
        if shared.check().is_err()
            || was_live && !sink(Event::Lost(shared.wallets().keys().cloned().collect()))
        {
            return;
        }
        if was_live && started.elapsed() >= STEADY {
            attempt = 0;
        }
        let wait = Instant::now() + Duration::from_secs(RETRY[attempt]);
        attempt = (attempt + 1).min(RETRY.len() - 1);
        while Instant::now() < wait && shared.check().is_ok() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// One connection, until it fails or is switched off.
fn listen(
    backend: &Backend,
    grant: &Consent,
    gate: &Gate,
    shared: &Shared,
    sink: &Sink,
) -> Result<()> {
    let check = || shared.check();
    let mut client = ElectrumClient::connect_checked(
        backend.clone(),
        gate,
        Some(grant.clone()),
        Instant::now() + REPLY,
        &check,
    )?;
    let mut subscribed = HashSet::new();
    let mut covered = None;
    let mut heard = Instant::now();
    loop {
        check()?;
        let revision = shared.revision.load(Ordering::SeqCst);
        if covered != Some(revision) {
            let missing = shared
                .wallets()
                .values()
                .flatten()
                .filter(|hash| !subscribed.contains(*hash))
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let statuses = client.subscribe_scripts(&missing, REPLY, &check)?;
            let first = covered.replace(revision).is_none();
            let changed = if first {
                // What happened while no connection was open is unknown.
                shared.live.store(true, Ordering::SeqCst);
                shared.wallets().keys().cloned().collect()
            } else {
                // Addresses the last sync added; it saw them unused.
                let used = missing
                    .iter()
                    .zip(&statuses)
                    .filter(|(_, status)| !status.is_null())
                    .map(|(hash, _)| hash.clone())
                    .collect();
                shared.watching(&used)
            };
            subscribed.extend(missing);
            if !changed.is_empty() && !sink(Event::Changed(changed)) {
                return Err(stopped());
            }
        }
        match client.next_change(Instant::now() + SLICE)? {
            Some(hash) => {
                heard = Instant::now();
                let mut hashes = HashSet::from([hash]);
                // One payment often touches several scripts.
                let together = Instant::now() + Duration::from_millis(200);
                while let Some(hash) = client.next_change(together)? {
                    hashes.insert(hash);
                }
                let changed = shared.watching(&hashes);
                check()?;
                if !changed.is_empty() && !sink(Event::Changed(changed)) {
                    return Err(stopped());
                }
            }
            None if heard.elapsed() >= PING => {
                client.ping(REPLY)?;
                heard = Instant::now();
            }
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
