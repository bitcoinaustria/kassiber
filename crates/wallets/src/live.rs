//! Live updates: a standing, read-only connection to the user's own Electrum
//! server for the wallets that have the switch on. A notice is only a reason to
//! run the normal sync, which reads and verifies everything itself.
//!
//! Nothing connects until [`Sessions::apply`] names a wallet and its binding,
//! which the desktop does only while that wallet's switch is on.
use crate::{addresses, database_error, publication::row::or_text, scan::script_hash_bytes, sync};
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
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, AppError>;

/// How soon a waiting connection notices new scripts.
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
pub(crate) const ROUTE: [&str; 7] = [
    "url",
    "chain",
    "network",
    "tor_proxy",
    // The other name `kassiber_chain::Backend` reads a proxy from.
    "proxy",
    "certificate",
    "insecure",
];

/// A wallet that can have live updates, and what the consent covers: this
/// wallet's keys on this server. Any change to either gives another binding.
pub struct Target {
    pub wallet: String,
    pub backend_name: String,
    pub binding: String,
    route: Value,
    backend: Value,
}

/// The active book's wallets that can have live updates: plain Bitcoin
/// descriptor wallets on a server of the user's own, synced once and not
/// paused. Public servers should not carry standing connections. Local reads
/// only.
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
    let (Some(book), Some((network, instance))) = (
        sync::database_identity(conn)?,
        crate::network::binding(conn, &profile)?,
    ) else {
        return Ok(offer);
    };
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
        let Some(backend) =
            sync::own_electrum(conn, config, "descriptor", &raw, &settings, &network)
        else {
            continue;
        };
        if addresses::policy(conn, &profile, &network, instance.as_deref(), &raw).is_err() {
            continue;
        }
        let route = json!(ROUTE.map(|key| &backend[key]));
        // The book's own random identity keeps the saved value from confirming
        // a guess at the wallet's keys.
        let covered = json!([
            "live-updates-v1",
            or_text(&book),
            profile,
            wallet,
            KEYS.map(|key| &settings[key]),
            route,
        ]);
        offer.targets.push(Target {
            wallet,
            backend_name: backend["name"].as_str().unwrap_or_default().to_owned(),
            binding: Sha256::digest(covered.to_string())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            route,
            backend,
        });
    }
    Ok(offer)
}

impl Offer<'_> {
    /// Whether a switch that was turned on for `binding` still covers what a
    /// sync of `wallet` would contact.
    pub fn covers(&self, wallet: &str, binding: &str) -> bool {
        self.targets
            .iter()
            .any(|target| target.wallet == wallet && target.binding == binding)
    }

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
    Changed(BTreeSet<String>),
    /// The connection is gone, or could not be made and why. Unless something
    /// ended it, another attempt follows.
    Lost(BTreeSet<String>, Option<String>),
}
/// Takes an event; `false` once nobody listens any more.
pub type Sink = Arc<dyn Fn(Event) -> bool + Send + Sync>;

struct Watched {
    binding: String,
    scripts: BTreeSet<String>,
}

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    live: AtomicBool,
    /// Counts changes to `wallets`.
    revision: AtomicU64,
    wallets: Mutex<BTreeMap<String, Watched>>,
}

impl Shared {
    fn wallets(&self) -> MutexGuard<'_, BTreeMap<String, Watched>> {
        self.wallets.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn names(&self) -> BTreeSet<String> {
        self.wallets().keys().cloned().collect()
    }
    fn watching(&self, changed: &HashSet<String>) -> BTreeSet<String> {
        self.wallets()
            .iter()
            .filter(|(_, watched)| changed.iter().any(|hash| watched.scripts.contains(hash)))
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

fn stopped() -> AppError {
    AppError::new("cancelled", "Live updates were switched off")
}

/// One connection per server, however many of its wallets have the switch on:
/// servers limit the connections of one address.
struct Session {
    route: Value,
    consent: Consent,
    shared: Arc<Shared>,
}

impl Session {
    fn start(target: &Target, gate: &Gate, sink: &Sink) -> Result<Self> {
        let backend = Backend::new(&target.backend, true)?;
        let consent = Consent::narrowly_scoped(backend.request());
        let shared = Arc::new(Shared::default());
        let (grant, state, gate, sink) =
            (consent.clone(), shared.clone(), gate.clone(), sink.clone());
        std::thread::Builder::new()
            .name("wallet-live-updates".into())
            .spawn(move || run(&backend, &grant, &gate, &state, &sink))
            .map_err(|_| AppError::new("internal_error", "Could not start live updates"))?;
        Ok(Self {
            route: target.route.clone(),
            consent,
            shared,
        })
    }

    fn watch(&self, target: &Target, scripts: BTreeSet<String>) {
        let watched = Watched {
            binding: target.binding.clone(),
            scripts,
        };
        self.shared.wallets().insert(target.wallet.clone(), watched);
        self.shared.revision.fetch_add(1, Ordering::SeqCst);
    }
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
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Ends every connection with a wallet that `offer` no longer lists under
    /// the binding it was switched on for, or all of them without a book.
    /// Names the wallets that lost theirs.
    pub fn recheck(&mut self, offer: Option<&Offer<'_>>) -> BTreeSet<String> {
        self.keep(|wallet, binding| offer.is_some_and(|offer| offer.covers(wallet, binding)))
    }

    /// The server forgets a wallet's scripts only with the socket, so a wallet
    /// that has to go takes its connection along.
    fn keep(&mut self, covered: impl Fn(&str, &str) -> bool) -> BTreeSet<String> {
        let mut lost = BTreeSet::new();
        self.0.retain(|session| {
            let wallets = session.shared.wallets();
            let keep = wallets.iter().all(|(id, w)| covered(id, &w.binding));
            if !keep {
                lost.extend(wallets.keys().cloned());
            }
            keep
        });
        lost
    }

    /// `"live"`, `"connecting"` (also between attempts), or `"off"`.
    pub fn state(&self, target: &Target) -> &'static str {
        let session = self.0.iter().find(|session| {
            (session.shared.wallets().get(&target.wallet))
                .is_some_and(|watched| watched.binding == target.binding)
        });
        match session {
            Some(session) if session.shared.live.load(Ordering::SeqCst) => "live",
            Some(_) => "connecting",
            None => "off",
        }
    }

    /// Makes the running connections cover exactly the `wanted` wallets
    /// (wallet to binding) that `offer` still offers under that binding.
    pub fn apply(&mut self, offer: &Offer<'_>, wanted: &BTreeMap<String, String>, sink: &Sink) {
        let wants = |wallet: &str, binding: &str| {
            wanted.get(wallet).is_some_and(|b| b == binding) && offer.covers(wallet, binding)
        };
        self.keep(wants);
        for target in &offer.targets {
            // After a sync that failed there are no addresses to watch. A
            // connection that has them goes on.
            let Some(scripts) = wants(&target.wallet, &target.binding)
                .then(|| offer.scripts(&target.wallet).ok())
                .flatten()
            else {
                continue;
            };
            if let Some(session) = self.0.iter().find(|s| s.route == target.route) {
                session.watch(target, scripts);
            } else if let Ok(session) = Session::start(target, &offer.gate, sink) {
                // A server setting that cannot be used leaves the wallet `off`.
                session.watch(target, scripts);
                self.0.push(session);
            }
        }
    }
}

fn run(backend: &Backend, grant: &Consent, gate: &Gate, shared: &Shared, sink: &Sink) {
    let mut attempt = 0;
    while shared.check().is_ok() {
        let started = Instant::now();
        let failed = listen(backend, grant, gate, shared, sink).err();
        let was_live = shared.live.swap(false, Ordering::SeqCst);
        let why = failed.filter(|_| !was_live).map(|error| error.message);
        if shared.check().is_err() || !sink(Event::Lost(shared.names(), why)) {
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
    let mut known = BTreeSet::new();
    let mut covered = None;
    let mut heard = Instant::now();
    loop {
        check()?;
        let mut changed = BTreeSet::new();
        let revision = shared.revision.load(Ordering::SeqCst);
        if covered != Some(revision) {
            let names = shared.names();
            let missing = shared
                .wallets()
                .values()
                .flat_map(|watched| &watched.scripts)
                .filter(|hash| !subscribed.contains(*hash))
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let statuses = client.subscribe_scripts(&missing, REPLY, &check)?;
            covered = Some(revision);
            shared.live.store(true, Ordering::SeqCst);
            // The last sync saw the addresses it added as unused. What a wallet
            // missed before this connection had it is unknown.
            let used = missing
                .iter()
                .zip(&statuses)
                .filter(|(_, status)| !status.is_null())
                .map(|(hash, _)| hash.clone())
                .collect();
            changed = shared.watching(&used);
            changed.extend(names.difference(&known).cloned());
            known = names;
            subscribed.extend(missing);
        } else if let Some(hash) = client.next_change(Instant::now() + SLICE)? {
            heard = Instant::now();
            let mut hashes = HashSet::from([hash]);
            // One payment often touches several scripts.
            let together = Instant::now() + Duration::from_millis(200);
            while let Some(hash) = client.next_change(together)? {
                hashes.insert(hash);
            }
            changed = shared.watching(&hashes);
        } else if heard.elapsed() >= PING {
            client.ping(REPLY)?;
            heard = Instant::now();
        }
        check()?;
        if !changed.is_empty() && !sink(Event::Changed(changed)) {
            return Err(stopped());
        }
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
