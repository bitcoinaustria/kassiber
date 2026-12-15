use super::{
    execution::{self, Failure, Handler, Progress},
    planning::Plan,
    put, sources,
};
use crate::{
    fetch::{Fetch, FetchConsent},
    publication::{
        row::{field, first, or_text, Result},
        wallet,
    },
    scan::{Cancellation, Checked},
};
use kassiber_envelope::{dict, s, truthy, AppError};
use kassiber_net::Gate;
use kassiber_pyjson::{Options, Value};
use kassiber_store::rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;
mod jobs;

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Instant,
};

pub struct Consent {
    identity: Arc<()>,
    started: AtomicBool,
    revoked: Arc<AtomicBool>,
    grants: Mutex<Vec<Arc<FetchConsent>>>,
    graph_grants: Mutex<Vec<super::graph::Grant>>,
    pub(super) report_read: bool,
    watch_binding: Option<String>,
}

impl Consent {
    pub fn explicit_trigger(plan: &Plan) -> Self {
        Self {
            identity: plan.identity.clone(),
            started: AtomicBool::new(false),
            revoked: Arc::new(AtomicBool::new(false)),
            grants: Mutex::new(vec![]),
            graph_grants: Mutex::new(vec![]),
            report_read: false,
            watch_binding: None,
        }
    }
    /// An unlock or live refresh is limited to one previously observed
    /// descriptor. Neither the direct fallback nor graph acquisition is allowed.
    pub fn wallet_watch(plan: &Plan, token: &str) -> Result<Self> {
        if !plan.matches_watch(token) {
            return Err(AppError::new(
                "stale_context",
                "Wallet refresh scope changed",
            ));
        }
        Ok(Self {
            watch_binding: Some(token.to_owned()),
            ..Self::explicit_trigger(plan)
        })
    }

    /// A report read under a book whose freshness policy enables report-read
    /// refresh. Each fetch re-checks that policy and its source class, and no
    /// graph follow-up is collected.
    pub fn report_read(plan: &Plan) -> Self {
        Self {
            report_read: true,
            ..Self::explicit_trigger(plan)
        }
    }
    /// `require_network_permission`: an automatic trigger needs its feature
    /// and the source class enabled when the request is made.
    fn permitted(&self, conn: &Connection, profile: &str) -> Result<()> {
        if !self.report_read {
            return Ok(());
        }
        let policy =
            super::Queue::new(conn, &mut wallet::SystemSources::default()).policy(profile)?;
        if !truthy(field(&policy, "report_read_sync"))
            || !truthy(field(field(&policy, "source_classes"), "onchain_wallet"))
        {
            return Err(AppError::new(
                "cancelled",
                "Freshness network permission was disabled",
            ));
        }
        Ok(())
    }
    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::SeqCst);
        if let Ok(grants) = self.grants.lock() {
            for grant in grants.iter() {
                grant.revoke();
            }
        }
    }
    pub fn check(&self) -> Result<()> {
        if self.revoked.load(Ordering::SeqCst) {
            return Err(AppError::new(
                "interaction_required",
                "Freshness sync consent was revoked",
            ));
        }
        Ok(())
    }
    pub fn take_graph_grants(&self) -> Vec<super::graph::Grant> {
        self.graph_grants
            .lock()
            .map(|mut grants| std::mem::take(&mut *grants))
            .unwrap_or_default()
    }

    pub(super) fn finish_graph_grants(
        &self,
        conn: &Connection,
        succeeded: bool,
        mut backend: impl FnMut(&Connection, &str) -> Result<Json>,
    ) {
        if let Ok(mut grants) = self.graph_grants.lock() {
            grants.retain(|grant| succeeded && grant.validate(conn, &mut backend).is_ok());
        }
    }

    fn collect_graph(&self, grant: super::graph::Grant) {
        if self.report_read || self.watch_binding.is_some() || self.check().is_err() {
            return;
        }
        if let Ok(mut grants) = self.graph_grants.lock() {
            grants.retain(|old| !old.same_wallet(&grant));
            if grants.len() < super::graph::MAX_PENDING {
                grants.push(grant);
            }
        }
    }
    pub(super) fn consume<'a>(consent: Option<&'a Self>, plan: &Plan) -> Result<&'a Self> {
        let proof = consent
            .filter(|proof| Arc::ptr_eq(&proof.identity, &plan.identity))
            .ok_or_else(|| {
                AppError::new(
                    "interaction_required",
                    "Freshness sync requires consent for this exact action",
                )
            })?;
        proof.check()?;
        if proof.started.swap(true, Ordering::SeqCst) {
            return Err(AppError::new(
                "interaction_required",
                "Freshness sync consent was already used",
            ));
        }
        Ok(proof)
    }
    fn grant(&self, action: &Fetch) -> Result<Arc<FetchConsent>> {
        self.check()?;
        let grant = Arc::new(if self.report_read || self.watch_binding.is_some() {
            FetchConsent::narrowly_scoped(action)
        } else {
            FetchConsent::explicit_trigger(action)
        });
        self.grants
            .lock()
            .map_err(|_| {
                AppError::new(
                    "interaction_required",
                    "Freshness sync consent is unavailable",
                )
            })?
            .push(grant.clone());
        self.check()?;
        Ok(grant)
    }
}

#[derive(Clone)]
struct Source {
    profile: String,
    key: String,
    wallet: Value,
    backend_name: String,
    backend: Result<Json>,
}

struct Prepared {
    id: String,
    selected: Source,
    action: Fetch,
    grant: Arc<FetchConsent>,
    fetch: Json,
    graph: Option<super::graph::Grant>,
}

/// A job's discovery: its source and the inert fetch, before any request.
struct Discovered {
    id: String,
    selected: Source,
    action: Fetch,
    grant: Arc<FetchConsent>,
    graph: Option<super::graph::Grant>,
}

pub(super) struct Native<'a, B> {
    sources: Vec<Source>,
    backends: &'a kassiber_setup::backends::Config,
    book_id: String,
    context: Value,
    proof: &'a Consent,
    gate: &'a Gate,
    cancel: &'a Cancellation,
    deadline: Instant,
    start_time: u64,
    version: String,
    backend: B,
    prefetched: std::collections::BTreeMap<String, Result<Prepared>>,
    prepared_fetches: std::collections::HashMap<(String, String, bool), Fetch>,
    profile_overlaps:
        std::collections::HashMap<String, ([u8; 32], Arc<crate::source_overlap::ProfileOverlap>)>,
    overlap_fp_cache: std::collections::HashMap<String, ((i64, u64), [u8; 32])>,
}

impl<'a, B: FnMut(&Connection, &str) -> Result<Json>> Native<'a, B> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        plan: &Plan,
        conn: &Connection,
        proof: &'a Consent,
        gate: &'a Gate,
        cancel: &'a Cancellation,
        deadline: Instant,
        start_time: u64,
        version: &str,
        backends: &'a kassiber_setup::backends::Config,
        mut backend: B,
    ) -> Result<Self> {
        let book_id: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key='database_instance_id'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(crate::database_error)?;
        let mut selected = Vec::new();
        for ((profile, specs), wallets) in plan
            .captured
            .profiles
            .iter()
            .zip(&plan.captured.specs)
            .zip(&plan.captured.wallets)
        {
            for spec in specs {
                if field(spec, "job_type") != &s("onchain_wallet_history") {
                    continue;
                }
                let id = or_text(field(field(spec, "payload"), "wallet_id"));
                let row = wallets
                    .iter()
                    .find(|wallet| field(wallet, "id") == &s(id.as_str()))
                    .ok_or_else(|| {
                        AppError::new("stale_context", "Freshness wallet selection changed")
                    })?;
                let config = sources::wallet_config(row)?;
                let name = config["backend"].as_str().unwrap_or("").to_owned();
                selected.push(Source {
                    profile: or_text(field(profile, "id")),
                    key: or_text(field(spec, "source_key")),
                    wallet: row.clone(),
                    backend: backend(conn, &name),
                    backend_name: name,
                });
            }
        }
        Ok(Self {
            sources: selected,
            backends,
            book_id: book_id.unwrap_or_default(),
            context: plan.captured.context.clone(),
            proof,
            gate,
            cancel,
            deadline,
            start_time,
            version: version.into(),
            backend,
            prefetched: Default::default(),
            prepared_fetches: Default::default(),
            profile_overlaps: Default::default(),
            overlap_fp_cache: Default::default(),
        })
    }

    pub(super) fn with_prepared_fetches(
        mut self,
        fetches: std::collections::HashMap<(String, String, bool), Fetch>,
    ) -> Self {
        self.prepared_fetches = fetches;
        self
    }

    fn overlap_fingerprint(&mut self, conn: &Connection, profile: &str) -> Result<[u8; 32]> {
        let data_version: i64 = conn
            .prepare_cached("PRAGMA data_version")
            .and_then(|mut statement| statement.query_row([], |row| row.get(0)))
            .map_err(crate::database_error)?;
        let stamp = (data_version, conn.total_changes());
        if let Some(&(cached_stamp, fp)) = self.overlap_fp_cache.get(profile) {
            if cached_stamp == stamp {
                return Ok(fp);
            }
        }
        let fp = crate::source_overlap::ProfileOverlap::evidence_fingerprint(conn, profile)?;
        self.overlap_fp_cache
            .insert(profile.to_owned(), (stamp, fp));
        Ok(fp)
    }

    fn source(&self, job: &Value) -> Result<Source> {
        self.sources
            .iter()
            .find(|source| {
                field(job, "profile_id") == &s(source.profile.as_str())
                    && field(job, "source_key") == &s(source.key.as_str())
            })
            .cloned()
            .ok_or_else(|| AppError::new("stale_context", "Freshness source was not admitted"))
    }

    fn prepare(
        &mut self,
        conn: &Connection,
        job: &Value,
        emit: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<Prepared> {
        let discovered = self.discover(conn, job, emit)?;
        let prepared = self.fetch(conn, discovered, emit)?;
        self.repair(conn, prepared, emit)
    }

    /// `discover_wallet_backend` and the ownership preflight: Python finishes
    /// both for every wallet of a batch before its first request.
    fn discover(
        &mut self,
        conn: &Connection,
        job: &Value,
        emit: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<Discovered> {
        let id = or_text(field(job, "id"));
        check(
            conn,
            &self.context,
            self.proof,
            self.cancel,
            self.deadline,
            &id,
        )?;
        let selected = self.source(job)?;
        if (self.backend)(conn, &selected.backend_name) != selected.backend {
            return Err(AppError::new(
                "stale_context",
                "Wallet sync backend changed",
            ));
        }
        let backend = selected.backend.as_ref().map_err(Clone::clone)?;
        let wallet_id = or_text(field(&selected.wallet, "id"));
        if let Some(token) = &self.proof.watch_binding {
            let config = sources::stored_wallet_config(&selected.wallet)?;
            let active:bool=conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM freshness_source_states WHERE profile_id=? AND source_key=? AND paused=0 AND last_success_at IS NOT NULL)",
                params![selected.profile,selected.key],|r|r.get(0)).map_err(crate::database_error)?;
            if !active
                || crate::draft::watch::binding(&selected.profile, &wallet_id, &config, backend)
                    .as_ref()
                    != Some(token)
            {
                return Err(AppError::new(
                    "stale_context",
                    "Wallet refresh scope changed",
                ));
            }
        }
        let label = field(&selected.wallet, "label");
        emit(&dict([
            ("phase", s("discovery")),
            ("wallet", label.clone()),
        ]))?;
        let force_full = truthy(field(field(job, "payload"), "force_full"));
        let expected_config = or_text(field(&selected.wallet, "config_json"));
        let current_overlap_fp = self.overlap_fingerprint(conn, &selected.profile)?;
        let reused = self
            .prepared_fetches
            .remove(&(selected.profile.clone(), wallet_id.clone(), force_full))
            .filter(|action| {
                action.given_backend() == backend
                    && action.captured_config() == expected_config
                    && action.overlap_fingerprint() == current_overlap_fp
                    && action.revalidate(conn).is_ok()
            });
        let action = match reused {
            Some(action) => action,
            None => {
                let overlap = match self.profile_overlaps.get(&selected.profile) {
                    Some((fp, shared)) if *fp == current_overlap_fp => Arc::clone(shared),
                    _ => {
                        let captured = crate::source_overlap::ProfileOverlap::capture(
                            conn,
                            &selected.profile,
                        )?;
                        let fp = captured.fingerprint();
                        self.profile_overlaps
                            .insert(selected.profile.clone(), (fp, Arc::clone(&captured)));
                        captured
                    }
                };
                Fetch::new_with_overlap(
                    conn,
                    &selected.profile,
                    &wallet_id,
                    backend,
                    force_full,
                    &self.version,
                    Some(overlap),
                )?
            }
        };
        if action.captured_config() != expected_config {
            return Err(AppError::new(
                "stale_context",
                "Wallet sync selection changed",
            ));
        }
        self.proof.permitted(conn, &selected.profile)?;
        let grant = self.proof.grant(&action)?;
        let graph = super::graph::Grant::capture(
            conn,
            job,
            &selected.wallet,
            backend,
            self.proof.revoked.clone(),
            self.cancel.clone(),
        )
        .ok();
        Ok(Discovered {
            id,
            selected,
            action,
            grant,
            graph,
        })
    }

    fn fetch(
        &mut self,
        conn: &Connection,
        discovered: Discovered,
        emit: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<Prepared> {
        let Discovered {
            id,
            selected,
            action,
            grant,
            graph,
        } = discovered;
        let fetch = self.run_fetch(conn, &id, &selected, &action, &grant, emit)?;
        Ok(Prepared {
            id,
            selected,
            action,
            grant,
            fetch,
            graph,
        })
    }

    /// `_prepare_negative_balance_repairs` for one prepared job.
    fn repair(
        &mut self,
        conn: &Connection,
        prepared: Prepared,
        emit: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<Prepared> {
        let Prepared {
            id,
            selected,
            action,
            grant,
            fetch,
            graph,
        } = prepared;
        let fetch = crate::fetch::with_repair(
            conn,
            &action,
            &grant,
            fetch,
            &mut |repair, repair_grant| {
                // The repair is a whole `fetch_wallet_backend`, discovery first.
                emit(&dict([
                    ("phase", s("discovery")),
                    ("wallet", field(&selected.wallet, "label").clone()),
                ]))?;
                self.run_fetch(conn, &id, &selected, repair, repair_grant, emit)
            },
        )?;
        Ok(Prepared {
            id,
            selected,
            action,
            grant,
            fetch,
            graph,
        })
    }

    fn check_source_state(
        &mut self,
        conn: &Connection,
        id: &str,
        selected: &Source,
        fetch: &Fetch,
        last_db_stamp: &mut Option<(i64, u64)>,
    ) -> Result<()> {
        self.cancel.check(self.deadline)?;
        self.proof.check()?;
        let data_version = conn
            .prepare_cached("PRAGMA data_version")
            .and_then(|mut statement| statement.query_row([], |row| row.get(0)))
            .map_err(crate::database_error)?;
        let stamp = (data_version, conn.total_changes());
        if *last_db_stamp != Some(stamp) {
            check(
                conn,
                &self.context,
                self.proof,
                self.cancel,
                self.deadline,
                id,
            )?;
            check_wallet_row(conn, selected)?;
            fetch.check_network(conn, &or_text(field(&selected.wallet, "kind")))?;
            self.proof.permitted(conn, &selected.profile)?;
            if selected.backend != (self.backend)(conn, &selected.backend_name) {
                return Err(AppError::new(
                    "stale_context",
                    "Wallet sync backend changed",
                ));
            }
            *last_db_stamp = Some(stamp);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_fetch(
        &mut self,
        conn: &Connection,
        id: &str,
        selected: &Source,
        fetch: &Fetch,
        grant: &FetchConsent,
        emit: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<Json> {
        if !kassiber_net::is_taped() {
            let job = FetchJob {
                id,
                selected,
                action: fetch,
                grant,
            };
            return self
                .fetch_wave(conn, &[job], emit)
                .pop()
                .expect("one fetch result");
        }
        let label = field(&selected.wallet, "label");
        let gate = self.gate;
        let cancel = self.cancel;
        let deadline = self.deadline;
        let start = self.start_time;
        let state = std::cell::RefCell::new((self, None));
        let check = || {
            let mut state = state.borrow_mut();
            let (native, stamp) = &mut *state;
            native.check_source_state(conn, id, selected, fetch, stamp)
        };
        let control = Checked {
            cancel,
            check: &check,
        };
        fetch.run_with_progress(
            gate,
            fetch.scope(),
            Some(grant),
            deadline,
            &control,
            start,
            &mut |event| emit_wallet_progress(&event, label, emit),
        )
    }

    /// Keep SQLite authority checks on the caller thread even when one wallet's
    /// discovery fans out across several Esplora workers.
    fn fetch_wave(
        &mut self,
        conn: &Connection,
        jobs: &[FetchJob<'_>],
        observer: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Vec<Result<Json>> {
        let gate = self.gate;
        let cancel = self.cancel;
        let deadline = self.deadline;
        let start_time = self.start_time;
        let wave_pool = Arc::new(kassiber_net::HttpPool::new());
        std::thread::scope(|threads| {
            let (coordinator, requests) = mpsc::channel();
            let handles: Vec<_> = jobs
                .iter()
                .enumerate()
                .map(|(job, found)| {
                    let coordinator = coordinator.clone();
                    let wave_pool = wave_pool.clone();
                    threads.spawn(move || {
                        let control = ConcurrentControl {
                            cancel,
                            job,
                            coordinator,
                        };
                        found.action.run_with_pool_and_progress(
                            gate,
                            found.action.scope(),
                            Some(found.grant),
                            deadline,
                            &control,
                            start_time,
                            Some(wave_pool),
                            &mut |event| control.request(FetchMessage::Progress(event), deadline),
                        )
                    })
                })
                .collect();
            drop(coordinator);
            let mut stamps = vec![None; jobs.len()];
            for (job, message, reply) in requests {
                let found = &jobs[job];
                let checked = match message {
                    FetchMessage::Check => self.check_source_state(
                        conn,
                        found.id,
                        found.selected,
                        found.action,
                        &mut stamps[job],
                    ),
                    FetchMessage::Progress(event) => {
                        let label = field(&found.selected.wallet, "label");
                        emit_wallet_progress(&event, label, observer)
                    }
                };
                // The worker propagates its callback failure through its own
                // fetch result, just as a sequential fetch does.
                let _ = reply.send(checked);
            }
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect()
        })
    }
}

fn check_wallet_row(conn: &Connection, selected: &Source) -> Result<()> {
    let wallet_id = or_text(field(&selected.wallet, "id"));
    let current = first(
        conn,
        "SELECT kind,config_json FROM wallets WHERE id=? AND profile_id=?",
        [&wallet_id, &selected.profile],
    )?;
    if current.as_ref().is_none_or(|wallet| {
        ["kind", "config_json"]
            .iter()
            .any(|key| field(wallet, key) != field(&selected.wallet, key))
    }) {
        return Err(AppError::new(
            "stale_context",
            "Wallet sync selection changed",
        ));
    }
    Ok(())
}

fn emit_wallet_progress(
    event: &Json,
    label: &Value,
    emit: &mut dyn FnMut(&Value) -> Result<()>,
) -> Result<()> {
    let mut event = kassiber_pytext::loads(&event.to_string())
        .map_err(|_| AppError::new("internal_error", "Invalid wallet progress JSON"))?;
    put(&mut event, "wallet", label.clone());
    emit(&event)
}

struct FetchJob<'a> {
    id: &'a str,
    selected: &'a Source,
    action: &'a Fetch,
    grant: &'a FetchConsent,
}

enum FetchMessage {
    Check,
    Progress(Json),
}

struct ConcurrentControl<'a> {
    cancel: &'a Cancellation,
    job: usize,
    coordinator: mpsc::Sender<(usize, FetchMessage, mpsc::SyncSender<Result<()>>)>,
}

impl ConcurrentControl<'_> {
    fn request(&self, message: FetchMessage, deadline: Instant) -> Result<()> {
        self.cancel.check(deadline)?;
        let stopped = || AppError::new("cancelled", "Freshness fetch coordinator stopped");
        let (reply, result) = mpsc::sync_channel(1);
        self.coordinator
            .send((self.job, message, reply))
            .map_err(|_| stopped())?;
        result
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| stopped())??;
        self.cancel.check(deadline)
    }
}

impl crate::scan::Control for ConcurrentControl<'_> {
    fn check(&self, deadline: Instant) -> Result<()> {
        self.request(FetchMessage::Check, deadline)
    }
    fn parallel(&self) -> Option<&(dyn crate::scan::Control + Sync)> {
        Some(self)
    }
}

fn check(
    conn: &Connection,
    context: &Value,
    proof: &Consent,
    cancel: &Cancellation,
    deadline: Instant,
    id: &str,
) -> Result<()> {
    cancel.check(deadline)?;
    proof.check()?;
    execution::check_job(conn, id)?;
    if kassiber_setup::context::snapshot(conn)? != *context {
        return Err(AppError::new(
            "stale_context",
            "Freshness selection changed",
        ));
    }
    Ok(())
}

fn failure(error: AppError) -> Failure {
    if error.code == "database_busy" {
        if let Some(code) =
            error
                .details
                .as_ref()
                .and_then(|v| match field(v, "sqlite_error_code") {
                    Value::Int(n) => n.to_string().parse::<i32>().ok(),
                    _ => None,
                })
        {
            return Failure::Database(kassiber_store::rusqlite::Error::SqliteFailure(
                kassiber_store::rusqlite::ffi::Error::new(code),
                None,
            ));
        }
    }
    Failure::App(error)
}

impl<B: FnMut(&Connection, &str) -> Result<Json>> Handler for Native<'_, B> {
    fn supports(&self, kind: &str) -> bool {
        matches!(
            kind,
            "onchain_wallet_history"
                | "btcpay_wallet_source"
                | "btcpay_provenance"
                | "market_rate_coverage"
        )
    }
    /// Python reaches `sync_wallet` only for a user-triggered sync, never a
    /// report-read refresh. The sync service checks its own selection, and
    /// cancelling the request stops it between requests.
    fn direct_sync(
        &mut self,
        conn: &mut Connection,
        action: &crate::sync::Sync,
        sources: &mut dyn wallet::Sources,
    ) -> Result<Option<Vec<Value>>> {
        if self.proof.report_read || self.proof.watch_binding.is_some() {
            return Ok(None);
        }
        self.proof.check()?;
        let consent = crate::sync::SyncConsent::explicit_trigger(action);
        // Greenfield reads open their own grants, bound to wallet and store.
        let btcpay = crate::sync::btcpay::Context {
            backends: self.backends,
            gate: self.gate,
            version: &self.version,
            book_id: &self.book_id,
            progress: None,
        };
        let backend = &mut self.backend;
        let rows = action.run(
            conn,
            self.gate,
            Some(&consent),
            self.cancel,
            self.deadline,
            self.start_time,
            sources,
            |conn, name| backend(conn, name),
            Some(&btcpay),
        );
        consent.revoke();
        rows.map(Some)
    }
    fn prefetch(
        &mut self,
        conn: &Connection,
        jobs: &[Value],
        observer: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        let mut discovered = Vec::new();
        for job in jobs {
            if field(job, "job_type") == &s("onchain_wallet_history")
                && [s("queued"), s("rate_limited")].contains(field(job, "status"))
            {
                discovered.push((
                    or_text(field(job, "id")),
                    self.discover(conn, job, observer),
                ));
            }
        }
        let ok_count = discovered.iter().filter(|(_, r)| r.is_ok()).count();
        let mut fetched: Vec<(String, Result<Prepared>)> = Vec::with_capacity(discovered.len());
        if ok_count <= 1 || kassiber_net::is_taped() {
            for (id, result) in discovered {
                fetched.push((
                    id,
                    result.and_then(|found| self.fetch(conn, found, observer)),
                ));
            }
        } else {
            // Prefetch in waves: at most six wallets at once, and per backend
            // host at most its parallel-wallet limit (`fetch::parallel_waves`).
            // Workers synchronously ask the SQLite-owning thread to check each
            // job's authority between requests.
            let mut slots: Vec<Option<(String, Result<Prepared>)>> =
                (0..discovered.len()).map(|_| None).collect();
            let mut ready: Vec<(usize, String, Discovered)> = Vec::new();
            for (idx, (id, result)) in discovered.into_iter().enumerate() {
                match result {
                    Ok(found) => ready.push((idx, id, found)),
                    Err(err) => slots[idx] = Some((id, Err(err))),
                }
            }
            let lanes: Vec<_> = ready
                .iter()
                .map(|(_, _, found)| found.action.parallel_lane())
                .collect();
            let mut queued: Vec<Option<(usize, String, Discovered)>> =
                ready.into_iter().map(Some).collect();
            for positions in crate::fetch::parallel_waves(&lanes) {
                let wave: Vec<_> = positions
                    .into_iter()
                    .map(|position| queued[position].take().expect("scheduled once"))
                    .collect();
                let mut runnable: Vec<(usize, String, Discovered)> = Vec::new();
                for (idx, id, found) in wave {
                    match self.check_source_state(
                        conn,
                        &found.id,
                        &found.selected,
                        &found.action,
                        &mut None,
                    ) {
                        Ok(()) => runnable.push((idx, id, found)),
                        Err(err) => slots[idx] = Some((id, Err(err))),
                    }
                }
                if runnable.is_empty() {
                    continue;
                }
                let jobs: Vec<_> = runnable
                    .iter()
                    .map(|(_, _, found)| FetchJob {
                        id: &found.id,
                        selected: &found.selected,
                        action: &found.action,
                        grant: &found.grant,
                    })
                    .collect();
                let wave_results = self.fetch_wave(conn, &jobs, observer);
                for ((idx, id, found), res) in runnable.into_iter().zip(wave_results) {
                    let outcome = res.and_then(|fetch| {
                        self.check_source_state(
                            conn,
                            &found.id,
                            &found.selected,
                            &found.action,
                            &mut None,
                        )?;
                        Ok(Prepared {
                            id: found.id,
                            selected: found.selected,
                            action: found.action,
                            grant: found.grant,
                            fetch,
                            graph: found.graph,
                        })
                    });
                    slots[idx] = Some((id, outcome));
                }
            }
            for slot in slots {
                fetched.push(slot.expect("every discovered job filled"));
            }
        }
        for (id, result) in fetched {
            let result = result.and_then(|prepared| self.repair(conn, prepared, observer));
            self.prefetched.insert(id, result);
        }
        Ok(())
    }
    fn run(
        &mut self,
        conn: &mut Connection,
        job: &Value,
        progress: &mut Progress<'_>,
    ) -> std::result::Result<Value, Failure> {
        match or_text(field(job, "job_type")).as_str() {
            "btcpay_wallet_source" => {
                return self.btcpay_wallet(conn, job, progress).map_err(failure)
            }
            "btcpay_provenance" => {
                return self.btcpay_provenance(conn, job, progress).map_err(failure)
            }
            "market_rate_coverage" => {
                return self.market_rates(conn, job, progress).map_err(failure)
            }
            _ => {}
        }
        let run = |this: &mut Self,
                   conn: &mut Connection,
                   progress: &mut Progress<'_>|
         -> Result<Value> {
            let id = or_text(field(job, "id"));
            check(
                conn,
                &this.context,
                this.proof,
                this.cancel,
                this.deadline,
                &id,
            )?;
            let selected = this.source(job)?;
            let wallet_id = or_text(field(&selected.wallet, "id"));
            let label = field(&selected.wallet, "label");
            progress.emit(
                conn,
                &dict([("phase", s("discovery")), ("wallet", label.clone())]),
            )?;
            progress.emit(
                conn,
                &dict([("phase", s("backend_fetch")), ("wallet", label.clone())]),
            )?;
            let Prepared {
                action,
                grant,
                fetch,
                graph,
                ..
            } = if let Some(result) = this.prefetched.remove(&id) {
                if result.is_err() {
                    progress.emit(conn, &dict([("phase", s("batch_prefetch"))]))?;
                }
                result?
            } else {
                this.prepare(conn, job, &mut |event| progress.emit(conn, event))?
            };
            check(
                conn,
                &this.context,
                this.proof,
                this.cancel,
                this.deadline,
                &id,
            )?;
            action.revalidate(conn)?;
            let backends = this.backends;
            let btcpay = crate::sync::btcpay::Context {
                backends,
                gate: this.gate,
                version: &this.version,
                book_id: &this.book_id,
                progress: None,
            };
            let mut results = wallet::apply_job(
                conn,
                &wallet::Request {
                    profile_id: &selected.profile,
                    wallet_id: &wallet_id,
                    captured_config: action.captured_config(),
                    fetch: &fetch,
                    btcpay: Some(&btcpay),
                },
                progress.sources,
                |conn, _| {
                    check(
                        conn,
                        &this.context,
                        this.proof,
                        this.cancel,
                        this.deadline,
                        &id,
                    )?;
                    if (this.backend)(conn, &selected.backend_name) != selected.backend {
                        return Err(AppError::new(
                            "stale_context",
                            "Wallet sync backend changed",
                        ));
                    }
                    this.proof.permitted(conn, &selected.profile)?;
                    action.check_permission(this.gate, Some(&grant))
                },
                &mut |conn, checkpoint| {
                    this.proof.check()?;
                    this.cancel.check(this.deadline)?;
                    this.proof.permitted(conn, &selected.profile)?;
                    let rescan = action.rescan(conn, checkpoint)?;
                    let grant = FetchConsent::for_repair(&rescan, &grant);
                    rescan.check_permission(this.gate, Some(&grant))?;
                    rescan.run(
                        this.gate,
                        rescan.scope(),
                        Some(&grant),
                        this.deadline,
                        this.cancel,
                        this.start_time,
                    )
                },
            )?;
            progress.emit(
                conn,
                &dict([("phase", s("import")), ("wallet", label.clone())]),
            )?;
            check(
                conn,
                &this.context,
                this.proof,
                this.cancel,
                this.deadline,
                &id,
            )?;
            let mut config = kassiber_pytext::loads(action.captured_config()).map_err(|_| {
                AppError::new("internal_error", "Invalid wallet configuration JSON")
            })?;
            put(&mut config, "last_synced_at", s(progress.sources.now()));
            let config =
                kassiber_pyjson::dumps(&config, &Options::new().sort_keys(true)).map_err(|_| {
                    AppError::new("internal_error", "Invalid wallet configuration JSON")
                })?;
            execution::begin(conn)?;
            conn.execute(
                "UPDATE wallets SET config_json=? WHERE id=?",
                params![config, wallet_id],
            )
            .map_err(crate::database_error)?;
            execution::commit(conn)?;
            let result = results.pop().ok_or_else(|| {
                AppError::new("state_not_ready", "Wallet sync produced no result")
            })?;
            if let Some(graph) = graph {
                this.proof.collect_graph(graph);
            }
            Ok(result)
        };
        run(self, conn, progress).map_err(failure)
    }
}
