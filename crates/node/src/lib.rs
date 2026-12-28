//! One user session owns one isolated mainnet Core process.
//! No book path, URL, command, argument vector or credential crosses this API.
mod background;
pub mod cli;
mod existing;
mod install;
mod location;
mod login;
mod tor;
mod txindex;
use base64::{engine::general_purpose::STANDARD, Engine};
use kassiber_chain::split;
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_net::{
    Cancel, Consent, Endpoint, Gate, HttpOptions, HttpRequest, Ledger, Offline, Proxy, Request,
    Route, Subsystem, TlsTrust,
};
use kassiber_pyjson::Value;
use kassiber_setup::core_credentials::{managed_root, MANAGED_URL};
use location::{storage, Location};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const KINDS: &[&str] = &[
    "ui.node.status",
    "ui.node.location",
    "ui.node.login",
    "ui.node.start",
    "ui.node.enable_txindex",
    "ui.node.stop",
];
type Result<T> = std::result::Result<T, &'static str>;
/// The block file target of a new space-saving node.
const PRUNED_MIB: u64 = 10240;

pub fn serve(login: bool) -> bool {
    background::serve(login).is_ok()
}

fn node_gate() -> Result<Gate> {
    let context = kassiber_paths::Context::from_env().map_err(|_| "offline")?;
    let offline = kassiber_setup::offline::preference_path(&context).map_err(|_| "offline")?;
    Ok(Gate::new(
        move || {
            if kassiber_setup::offline::enabled(&offline) {
                Offline::Offline
            } else {
                Offline::Online
            }
        },
        Ledger::process(),
    ))
}

fn lock_session(root: &Path) -> Result<fs::File> {
    private_dir(root)?;
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".supervisor"))
        .map_err(|_| "storage")?;
    lock.try_lock().map_err(|_| "busy")?;
    Ok(lock)
}

/// One immutable choice covers the installer and the entire child lifetime.
/// The desktop can opt out but cannot supply an arbitrary proxy endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Network {
    Tor(u16),
    Managed { port: u16, download: bool },
    Direct,
}

impl Network {
    fn from_args(args: &Value) -> Result<Self> {
        if let Some(action) = get(args, "tor_setup") {
            if get(args, "tor_only") != Some(&Value::Bool(true)) {
                return Err("validation");
            }
            let download = match action {
                Value::Str(value) if value.as_str() == Some("install") => true,
                Value::Str(value) if value.as_str() == Some("start") => false,
                _ => return Err("validation"),
            };
            return Self::managed(download);
        }
        match get(args, "tor_only") {
            None | Some(Value::Bool(true)) => Ok(Self::Tor(9050)),
            Some(Value::Bool(false)) => Ok(Self::Direct),
            _ => Err("validation"),
        }
    }

    fn managed(download: bool) -> Result<Self> {
        let mut random = [0; 2];
        getrandom::fill(&mut random).map_err(|_| "storage")?;
        Ok(Self::Managed {
            port: 49152 + u16::from_le_bytes(random) % 16384,
            download,
        })
    }

    fn via_tor(self) -> bool {
        !matches!(self, Self::Direct)
    }

    fn port(self) -> Option<u16> {
        match self {
            Self::Tor(port) | Self::Managed { port, .. } => Some(port),
            Self::Direct => None,
        }
    }

    fn external(self, request: Request) -> Result<Request> {
        match self {
            Self::Direct => Ok(request),
            Self::Tor(port) | Self::Managed { port, .. } => {
                let endpoint = Endpoint::new("127.0.0.1", port).map_err(|_| "tor")?;
                let proxy = Proxy::new("socks5h", endpoint, None).map_err(|_| "tor")?;
                Ok(request.with_proxy(proxy))
            }
        }
    }

    fn core_args(self) -> Vec<String> {
        let Some(port) = self.port() else {
            return Vec::new();
        };
        vec![
            format!("-proxy=127.0.0.1:{port}"),
            "-onlynet=onion".into(),
            "-listenonion=0".into(),
            "-dnsseed=0".into(),
            "-dns=0".into(),
            "-discover=0".into(),
        ]
    }
}

#[derive(Clone)]
struct Job {
    network: Network,
    cancel: Cancel,
    gate: Gate,
    progress: Arc<Mutex<(&'static str, usize)>>,
    txindex: Arc<Mutex<txindex::State>>,
}

impl Job {
    fn new(gate: Gate, network: Network) -> Self {
        Self {
            network,
            gate,
            cancel: Cancel::new(),
            txindex: Arc::default(),
            progress: Arc::new(Mutex::new((
                if network.via_tor() {
                    "checking_tor"
                } else {
                    "starting"
                },
                0,
            ))),
        }
    }
    fn set(&self, stage: &'static str, percent: usize) {
        *self.progress.lock().unwrap() = (stage, percent.min(100));
    }
    fn route(&self, req: Request) -> Result<Route> {
        if self.cancel.is_cancelled() {
            return Err("stopped");
        }
        let consent = Consent::explicit_trigger(&req);
        self.gate
            .authorize(req, Some(consent))
            .map_err(|_| "offline")
    }
    fn check(&self) -> Result<Route> {
        self.route(self.network.external(Request::new(
            Subsystem::Sync,
            Endpoint::new("bitcoind", 8333).unwrap(),
            TlsTrust::Plaintext,
        ))?)
    }
    // A cached executable still needs a working local SOCKS service. This
    // greeting asks for no destination and runs only on explicit start.
    fn check_proxy(&self) -> Result<()> {
        use std::io::{Read, Write};
        let Some(port) = self.network.port() else {
            return Ok(());
        };
        let route = self.route(Request::new(
            Subsystem::Sync,
            Endpoint::new("127.0.0.1", port).map_err(|_| "tor")?,
            TlsTrust::Plaintext,
        ))?;
        let timeout = Duration::from_secs(3);
        let mut connection = route.connect(timeout).map_err(|_| "tor")?;
        connection.set_deadline(Some(Instant::now() + timeout));
        connection.write_all(&[5, 1, 0]).map_err(|_| "tor")?;
        let mut reply = [0; 2];
        connection.read_exact(&mut reply).map_err(|_| "tor")?;
        if reply != [5, 0] {
            return Err("tor");
        }
        Ok(())
    }
    fn run(&self, root: &Path, pruned: bool, download: bool, location: Location) -> Result<()> {
        self.check()?;
        let _lock = lock_session(root)?;
        background::clear(root)?;
        self.run_locked(root, pruned, download, location)
    }

    fn run_locked(
        &self,
        root: &Path,
        pruned: bool,
        download: bool,
        location: Location,
    ) -> Result<()> {
        self.check()?;
        let local = root.join("main");
        private_dir(&local)?;
        if storage(root)?.is_none() && local.join("blocks").exists() {
            return Err("storage");
        }
        if !location.connected(root) {
            return Err("drive");
        }
        let mut tor = tor::start(self, root)?;
        self.check_proxy().map_err(|e| {
            if tor.is_some() && e == "tor" {
                "tor_failed"
            } else {
                e
            }
        })?;
        let path = install::prepare(root, self, download)?;
        self.check()?;
        if let Some(child) = tor.as_mut() {
            child.check()?;
        }
        // Before the folder is marked: the user may still choose another one.
        if location.existing().is_some() && existing::in_use(&location.data(root))? {
            return Err("in_use");
        }
        // Until Core has shown that it can use another node's folder, a refusal
        // gives the choice back. Later the folder stays fixed.
        let trial = location.existing().is_some() && storage(root)?.is_none();
        let location = location.bind(root, pruned)?;
        let mut accepted = !trial;
        let result = self.run_core(
            root,
            &path,
            &local,
            &location,
            pruned,
            &mut tor,
            &mut accepted,
        );
        if !accepted {
            fs::remove_file(root.join("storage")).map_err(|_| "storage")?;
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn run_core(
        &self,
        root: &Path,
        binary: &Path,
        local: &Path,
        location: &Location,
        pruned: bool,
        tor: &mut Option<tor::Tor>,
        accepted: &mut bool,
    ) -> Result<()> {
        let data = location.data(root);
        let (prune, mut extra) = match location.existing() {
            None => {
                check_private(&data)?;
                (
                    if pruned { PRUNED_MIB } else { 0 },
                    vec!["-blockfilterindex=1".to_owned()],
                )
            }
            Some(pruned) => {
                check_owned(&data)?;
                // Core cannot build an index once blocks are gone. The owner's
                // indexes can catch up later, because no block is deleted.
                let mut extra = Vec::new();
                if !pruned {
                    extra.push("-blockfilterindex=1".to_owned());
                }
                let wallets = existing::wallet_dir(&data)?;
                extra.push(format!("-walletdir={}", wallets.to_str().ok_or("storage")?));
                (existing::prune_flag(pruned), extra)
            }
        };
        let owned_archive = !pruned && location.existing().is_none();
        if owned_archive && txindex::enabled(root, location) == Ok(true) {
            extra.push("-txindex=1".into());
        }
        check_settings(&data)?;
        self.set("starting", 0);
        let mut core = spawn(self, binary, &data, local, prune, &extra)?;
        // Another program may have synced an existing folder on the chain that
        // split from Bitcoin in 2026.
        let mut check_split = location.existing().is_some();
        let mut next = Instant::now();
        loop {
            self.check()?;
            if let Some(child) = tor.as_mut() {
                child.check()?;
            }
            if !matches!(core.0.try_wait(), Ok(None)) {
                return Err("exited");
            }
            if Instant::now() >= next {
                if !location.connected(root) {
                    return Err("drive");
                }
                if let Some(info) = rpc(&self.gate, local, "getblockchaininfo", &self.cancel) {
                    if check_split && info["blocks"].as_u64().is_some_and(split::reached) {
                        let params = serde_json::json!([split::HEIGHT]);
                        let hash =
                            rpc_with(&self.gate, local, "getblockhash", params, &self.cancel);
                        if let Some(hash) = hash {
                            split::verify(hash.as_str()).map_err(|_| "wrong_chain")?;
                            check_split = false;
                        }
                    }
                    // Below the split, or past the check above.
                    *accepted |=
                        !check_split || !info["blocks"].as_u64().is_some_and(split::reached);
                    let (stage, percent) = progress(&info);
                    // Not usable before the check above has its answer.
                    let waiting = check_split && stage == "synced";
                    self.set(if waiting { "starting" } else { stage }, percent);
                    if owned_archive && self.observe_index(root, location, local, &info) {
                        self.restart_index(root, location, local, &mut core, &extra, tor)?;
                    }
                } else {
                    self.txindex.lock().unwrap().unavailable();
                    self.set("starting", 0);
                }
                next = Instant::now() + Duration::from_secs(5);
            }
            thread::sleep(Duration::from_millis(150));
        }
    }
}

// Core persists the wallets it should reopen. Reject unrelated options,
// paths and symlinks before the child can interpret them as configuration.
fn check_settings(data: &Path) -> Result<()> {
    #[cfg(test)]
    let data = data.join("regtest");
    let path = data.join("kassiber-settings.json");
    if path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    let bytes = kassiber_paths::read_small_regular_file(&path, 4 * 1024 * 1024).ok_or("storage")?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| "storage")?;
    for (key, field) in value.as_object().ok_or("storage")? {
        match key.as_str() {
            "_warning_" if field.is_string() => (),
            "wallet" => {
                for wallet in field.as_array().ok_or("storage")? {
                    let name = wallet.as_str().ok_or("storage")?;
                    if matches!(name, "" | "." | "..")
                        || !name
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
                    {
                        return Err("storage");
                    }
                }
            }
            _ => return Err("storage"),
        }
    }
    Ok(())
}

fn progress(info: &serde_json::Value) -> (&'static str, usize) {
    let percent = (info["verificationprogress"].as_f64().unwrap_or_default() * 100.) as usize;
    if kassiber_setup::core_credentials::managed_tip_ready(info) {
        ("synced", 100)
    } else {
        ("syncing", percent.min(99))
    }
}

fn private_dir(path: &Path) -> Result<()> {
    if kassiber_paths::canonicalize_allow_missing(path).map_err(|_| "storage")? != path {
        return Err("storage");
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(path)
        .map_err(|_| "storage")?;
    check_private(path)
}
fn check_private(path: &Path) -> Result<()> {
    check_owned(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::symlink_metadata(path).map_err(|_| "storage")?;
        if m.mode() & 0o077 != 0 {
            return Err("storage");
        }
    }
    Ok(())
}
/// The user's own real folder. Its mode is theirs to choose.
fn check_owned(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path).map_err(|_| "storage")?;
    if !m.is_dir()
        || kassiber_paths::canonicalize_allow_missing(path).map_err(|_| "storage")? != path
    {
        return Err("storage");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if m.uid() != kassiber_paths::current_uid() {
            return Err("storage");
        }
    }
    Ok(())
}

fn available_gb(root: &Path) -> Value {
    #[cfg(unix)]
    if let Ok(stats) = nix::sys::statvfs::statvfs(root) {
        let bytes = u128::from(stats.blocks_available()) * u128::from(stats.fragment_size());
        return Value::Int((bytes / 1_000_000_000).into());
    }
    #[cfg(windows)]
    if let Some(bytes) = kassiber_paths::windows::available_local_bytes(root) {
        return Value::Int((bytes / 1_000_000_000).into());
    }
    #[cfg(not(any(unix, windows)))]
    let _ = root;
    Value::Null
}

// This private channel is bound to the child, never a user-configurable backend.
fn rpc(gate: &Gate, data: &Path, method: &str, cancel: &Cancel) -> Option<serde_json::Value> {
    rpc_with(gate, data, method, serde_json::json!([]), cancel)
}
fn rpc_with(
    gate: &Gate,
    data: &Path,
    method: &str,
    params: serde_json::Value,
    cancel: &Cancel,
) -> Option<serde_json::Value> {
    let request = Request::new(
        Subsystem::Sync,
        Endpoint::new("127.0.0.1", 38329).ok()?,
        TlsTrust::Plaintext,
    );
    let route = gate
        .authorize(request.clone(), Some(Consent::explicit_trigger(&request)))
        .ok()?;
    let cookie = kassiber_paths::read_small_regular_file(&data.join(".cookie"), 256)?;
    let token = std::str::from_utf8(&cookie).ok()?.trim();
    if !token.starts_with("__cookie__:") {
        return None;
    }
    let resp = HttpRequest::new("POST", MANAGED_URL)
        .ok()?
        .cancellable(cancel)
        .header(
            "Authorization",
            &format!("Basic {}", STANDARD.encode(token)),
        )
        .ok()?
        .header("Content-Type", "application/json")
        .ok()?
        .body(
            serde_json::json!({"jsonrpc":"2.0","id":"node","method":method,"params":params})
                .to_string()
                .into_bytes(),
        )
        .send(
            route,
            HttpOptions {
                deadline: Some(Instant::now() + Duration::from_secs(2)),
                max_response_bytes: 65536,
                ..Default::default()
            },
        )
        .ok()?;
    let mut v: serde_json::Value = serde_json::from_slice(&resp.body).ok()?;
    (resp.status == 200 && v["id"] == "node" && v["error"].is_null()).then(|| v["result"].take())
}

struct Core(Child, #[cfg(windows)] Gate, #[cfg(windows)] PathBuf);

fn spawn(
    job: &Job,
    binary: &Path,
    data: &Path,
    local: &Path,
    prune: u64,
    extra: &[String],
) -> Result<Core> {
    let mut cmd = Command::new(binary);
    cmd.args(job.network.core_args());
    cmd.env_clear()
        .env("HOME", data)
        .current_dir(data)
        .arg(format!(
            "-rpccookiefile={}",
            local.join(".cookie").to_str().ok_or("storage")?
        ))
        .arg(format!("-datadir={}", data.to_str().ok_or("storage")?))
        .args([
            "-noconf",
            "-settings=kassiber-settings.json",
            #[cfg(not(test))]
            "-chain=main",
            "-server",
            "-listen=0",
            "-nodebuglogfile",
            "-printtoconsole=0",
            "-walletbroadcast=0",
            "-rpcbind=127.0.0.1",
            "-rpcallowip=127.0.0.1",
            "-rpcport=38329",
        ])
        .arg(format!("-prune={prune}"))
        .args(extra)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
        if let Some(path) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", path);
        }
    }
    #[cfg(test)]
    cmd.args([
        "-regtest",
        "-networkactive=0",
        "-connect=0",
        "-fixedseeds=0",
    ]);
    job.check()?.record_node_launch().map_err(|_| "offline")?;
    Ok(Core(
        cmd.spawn().map_err(|_| "exited")?,
        #[cfg(windows)]
        job.gate.clone(),
        #[cfg(windows)]
        local.into(),
    ))
}

impl Core {
    fn request_stop(&mut self) -> Result<()> {
        if self.0.try_wait().map_err(|_| "exited")?.is_some() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            use nix::{
                sys::signal::{kill, Signal},
                unistd::Pid,
            };
            kill(Pid::from_raw(self.0.id() as i32), Signal::SIGTERM).map_err(|_| "exited")?;
        }
        #[cfg(windows)]
        if rpc(&self.1, &self.2, "stop", &Cancel::new()).is_none() {
            return Err("exited");
        }
        Ok(())
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if self.request_stop().is_err() {
            // Offline mode also blocks the private stop RPC.
            let _ = self.0.kill();
        }
        for _ in 0..300 {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
pub struct Supervisor {
    pending: Location,
    worker: Option<(Job, JoinHandle<()>)>,
}

impl Supervisor {
    pub fn stop(&self) {
        if let Some((job, handle)) = &self.worker {
            if !handle.is_finished() {
                job.cancel.cancel();
            }
        }
    }
    pub fn execute(
        &mut self,
        kind: &str,
        args: Option<&Value>,
    ) -> std::result::Result<Value, AppError> {
        let root = managed_root()?;
        let invalid = || AppError::new("validation", "Invalid managed node action");
        let busy = || {
            background::read(&root)
                .map(|s| s.is_some_and(|s| s.running))
                .map_err(|_| invalid())
        };
        let login_error =
            || AppError::new("node_login", "Cannot change Bitcoin Core sign-in settings");
        match kind {
            "ui.node.enable_txindex" => {
                let Some((job, handle)) = &self.worker else {
                    return Err(invalid());
                };
                if handle.is_finished()
                    || job.check().is_err()
                    || !job.txindex.lock().unwrap().confirm(args)
                {
                    return Err(invalid());
                }
            }
            "ui.node.login" => {
                let args = args.ok_or_else(invalid)?;
                let Some(Value::Bool(enable)) = get(args, "enabled") else {
                    return Err(invalid());
                };
                if !matches!(args,Value::Dict(fields) if fields.len()==1)
                    || (*enable
                        && (!install::supported()
                            || !install::binary(&root).is_file()
                            || !tor::archive(&root).is_file()
                            || storage(&root).map_err(|_| invalid())?.is_none()))
                {
                    return Err(invalid());
                }
                login::set(&root, *enable).map_err(|_| login_error())?;
            }
            "ui.node.location" => {
                if self.worker.as_ref().is_some_and(|(_, h)| !h.is_finished())
                    || busy()?
                    || storage(&root).map_err(|_| invalid())?.is_some()
                {
                    return Err(invalid());
                }
                let args = args.ok_or_else(invalid)?;
                if !matches!(args, Value::Dict(fields) if fields.len()==1) {
                    return Err(invalid());
                }
                self.pending = match get(args, "folder") {
                    Some(Value::Null) => Location::Local,
                    Some(Value::Str(folder)) => {
                        Location::pick(&root, Path::new(folder.as_str().ok_or_else(invalid)?))
                            .map_err(|_| invalid())?
                    }
                    _ => return Err(invalid()),
                };
            }
            "ui.node.start" => {
                let args = args.ok_or_else(invalid)?;
                let (
                    Some(Value::Bool(pruned)),
                    Some(Value::Bool(download)),
                    Some(Value::Bool(true)),
                ) = (
                    get(args, "pruned"),
                    get(args, "download"),
                    get(args, "confirm"),
                )
                else {
                    return Err(invalid());
                };
                let network = Network::from_args(args).map_err(|_| invalid())?;
                let location = self.location(&root).map_err(|_| invalid())?;
                let id = location.id();
                if get(args, "location_id") != id.as_ref().map(|value| s(value.as_str())).as_ref() {
                    return Err(invalid());
                }
                let option = |key| match get(args, key) {
                    None => Ok(false),
                    Some(Value::Bool(b)) => Ok(*b),
                    _ => Err(invalid()),
                };
                let background = option("background")?;
                let autostart = option("autostart")?;
                if autostart && (!matches!(network, Network::Managed { .. }) || !login::available())
                {
                    return Err(invalid());
                }
                let field_count = 3
                    + usize::from(get(args, "background").is_some())
                    + usize::from(get(args, "autostart").is_some())
                    + usize::from(get(args, "tor_only").is_some())
                    + usize::from(get(args, "tor_setup").is_some())
                    + usize::from(id.is_some());
                if !matches!(args, Value::Dict(fields) if fields.len() == field_count) {
                    return Err(invalid());
                }
                let gate = node_gate().map_err(|_| invalid())?;
                if busy()? || self.worker.as_ref().is_some_and(|(_, h)| !h.is_finished()) {
                    return Err(invalid());
                }
                let job = Job::new(gate, network);
                job.check().map_err(|_| {
                    AppError::new(
                        "network_egress_disabled",
                        "Cannot start managed Bitcoin Core",
                    )
                })?;
                if !install::supported()
                    || !location.connected(&root)
                    || location.existing().is_some_and(|now| now != *pruned)
                    || storage(&root)
                        .map_err(|_| invalid())?
                        .is_some_and(|v| v.pruned != *pruned)
                {
                    return Err(invalid());
                }
                let register = autostart && !login::enabled(&root);
                if register {
                    login::set(&root, true).map_err(|_| login_error())?;
                }
                let result = if background {
                    background::launch(&root, &location, network, *pruned, *download)
                        .map(|()| self.worker = None)
                } else {
                    self.start(root.clone(), *pruned, *download, job, location)
                };
                if register && result.is_err() {
                    let _ = login::set(&root, false);
                }
                result.map_err(|e| {
                    AppError::new(
                        if e == "offline" {
                            "network_egress_disabled"
                        } else {
                            "conflict"
                        },
                        "Cannot start managed Bitcoin Core",
                    )
                })?;
            }
            "ui.node.status" | "ui.node.stop" => {
                if !matches!(args, None | Some(Value::Null))
                    && !matches!(args, Some(Value::Dict(fields)) if fields.is_empty())
                {
                    return Err(invalid());
                }
                if kind == "ui.node.stop" {
                    self.stop();
                    background::stop(&root).map_err(|_| invalid())?;
                }
            }
            _ => return Err(invalid()),
        }
        let (stage, pct) = match &self.worker {
            None => ("idle", 0),
            Some((job, h)) if job.cancel.is_cancelled() => (
                if h.is_finished() {
                    "stopped"
                } else {
                    "stopping"
                },
                0,
            ),
            Some((job, _)) => *job.progress.lock().unwrap_or_else(|e| e.into_inner()),
        };
        let foreground = self.worker.as_ref().is_some_and(|(_, h)| !h.is_finished());
        let snapshot = if foreground {
            None
        } else {
            background::read(&root).map_err(|_| invalid())?
        };
        let bg = snapshot.as_ref().filter(|s| s.running);
        let (stage, pct) = snapshot
            .as_ref()
            .map_or((stage, pct), |s| (s.stage.as_str(), s.percent));
        let saved = storage(&root).map_err(|_| invalid())?;
        let location = saved
            .clone()
            .map(Location::from)
            .unwrap_or_else(|| self.pending.clone());
        let configured = saved.is_some();
        let connected = location.connected(&root);
        let stage = if !install::supported() {
            "unsupported"
        } else if !foreground && bg.is_none() {
            if !connected {
                "drive"
            } else if stage == "drive" {
                "stopped"
            } else {
                stage
            }
        } else {
            stage
        };
        let (index, mut offer) = self
            .worker
            .as_ref()
            .filter(|(job, _)| {
                foreground
                    && connected
                    && !job.cancel.is_cancelled()
                    && saved.as_ref().is_some_and(|s| !s.existing && !s.pruned)
            })
            .map(|(job, _)| job.txindex.lock().unwrap().status())
            .unwrap_or((Value::Null, Value::Null));
        let available = location.free_space(&root);
        let installed = install::binary(&root).is_file();
        if stage != "synced" || !installed || !txindex::space_available(&available) {
            offer = Value::Null;
        }
        Ok(dict([
            ("txindex", index),
            ("txindex_offer", offer),
            ("txindex_min_gb", Value::Int(txindex::MIN_GB.into())),
            ("stage", s(stage)),
            ("background", Value::Bool(bg.is_some())),
            ("autostart", Value::Bool(login::enabled(&root))),
            (
                "login_available",
                Value::Bool(login::available() && install::supported()),
            ),
            (
                "data_dir",
                if bg.is_some() && saved.is_none() && self.pending == Location::Local {
                    Value::Null
                } else {
                    s(location.data(&root).to_str().ok_or_else(invalid)?)
                },
            ),
            ("location_id", location.id().map_or(Value::Null, s)),
            (
                "tor_only",
                Value::Bool(snapshot.as_ref().map_or_else(
                    || {
                        self.worker
                            .as_ref()
                            .is_none_or(|(job, _)| job.network.via_tor())
                    },
                    |s| s.tor_only,
                )),
            ),
            ("percent", Value::Int(pct.into())),
            ("installed", Value::Bool(installed)),
            ("tor_installed", Value::Bool(tor::archive(&root).is_file())),
            ("available_gb", available),
            (
                "pruned",
                saved
                    .map(|v| v.pruned)
                    .or_else(|| bg.map(|s| s.pruned))
                    .or_else(|| location.existing())
                    .map_or(Value::Null, Value::Bool),
            ),
            ("configured", Value::Bool(configured)),
            ("existing", Value::Bool(location.existing().is_some())),
            ("version", s(install::VERSION)),
        ]))
    }
    fn location(&self, root: &Path) -> Result<Location> {
        Ok(storage(root)?
            .map(Location::from)
            .unwrap_or_else(|| self.pending.clone()))
    }
    fn start(
        &mut self,
        root: PathBuf,
        pruned: bool,
        download: bool,
        job: Job,
        location: Location,
    ) -> Result<()> {
        if self.worker.as_ref().is_some_and(|(_, h)| !h.is_finished()) {
            return Err("busy");
        }
        job.check()?;
        if storage(&root)?.is_some_and(|v| v.pruned != pruned) {
            return Err("storage");
        }
        if !pruned && location.existing().is_none() {
            *job.txindex.lock().unwrap() = txindex::State::Unknown;
        }
        let worker = job.clone();
        let handle = thread::Builder::new()
            .name("bitcoin-core".into())
            .spawn(move || {
                let error = worker
                    .run(&root, pruned, download, location)
                    .err()
                    .unwrap_or("stopped");
                worker.set(error, 0);
            })
            .map_err(|_| "busy")?;
        self.worker = Some((job, handle));
        Ok(())
    }
}
impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop();
        if let Some((_, thread)) = self.worker.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tor_is_the_default_and_only_a_boolean_can_disable_it() {
        let args = dict::<&str>([]);
        let network = Network::from_args(&args).unwrap();
        assert_eq!(network, Network::Tor(9050));
        assert_eq!(
            Network::from_args(&dict([("tor_only", s("false"))])),
            Err("validation")
        );
        let flags = network.core_args();
        for flag in [
            "-proxy=127.0.0.1:9050",
            "-onlynet=onion",
            "-dnsseed=0",
            "-dns=0",
            "-discover=0",
            "-listenonion=0",
        ] {
            assert!(flags.iter().any(|arg| arg == flag));
        }
        let direct = Network::from_args(&dict([("tor_only", Value::Bool(false))])).unwrap();
        assert!(direct.core_args().is_empty());
        let req = Request::new(
            Subsystem::Sync,
            Endpoint::new("bitcoincore.org", 443).unwrap(),
            TlsTrust::Plaintext,
        );
        assert_eq!(direct.external(req.clone()).unwrap(), req);
        assert_ne!(network.external(req.clone()).unwrap(), req);
    }

    #[test]
    fn rejected_proxy_stops_before_installation_or_launch() {
        let temp = tempfile::tempdir().unwrap();
        let (port, server) = kassiber_net::test_support::socks_greeting(false).unwrap();
        let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
        let job = Job::new(gate, Network::Tor(port));
        let root = temp.path().join("core");
        assert_eq!(job.run(&root, false, true, Location::Local), Err("tor"));
        server.join().unwrap();
        assert!(!install::binary(&root).exists());
        assert!(!root.join("storage").exists());
        assert!(job
            .gate
            .ledger()
            .retained()
            .records
            .iter()
            .all(|r| r.host == "127.0.0.1" && r.port == port));
    }

    #[test]
    fn disabled_and_cancelled_jobs_do_not_touch_disk_or_network() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("node");
        let job = Job::new(
            Gate::new(|| Offline::Offline, Ledger::default()),
            Network::Tor(9050),
        );
        assert_eq!(job.run(&root, false, true, Location::Local), Err("offline"));
        assert!(!root.exists());
        assert!(job.gate.ledger().retained().records.is_empty());
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Tor(9050),
        );
        job.cancel.cancel();
        assert_eq!(job.run(&root, false, true, Location::Local), Err("stopped"));
        assert!(!root.exists());
        assert!(job.gate.ledger().retained().records.is_empty());
    }
    #[test]
    fn versioned_binary_is_checked_when_reused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("core");
        private_dir(&root).unwrap();
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Tor(9050),
        );
        fs::write(install::binary(&root), b"modified").unwrap();
        assert!(matches!(
            install::prepare(&root, &job, false),
            Err("verification" | "unsupported")
        ));
        assert!(job.gate.ledger().retained().records.is_empty());
    }
    #[test]
    fn refuses_external_wallet_paths_and_settings_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("regtest");
        fs::create_dir(&data).unwrap();
        for value in [
            r#"{"proxy":"127.0.0.1:99"}"#,
            r#"{"wallet":["../outside"]}"#,
        ] {
            fs::write(data.join("kassiber-settings.json"), value).unwrap();
            assert_eq!(check_settings(dir.path()), Err("storage"));
        }
    }
    #[test]
    fn cannot_change_an_archive_to_pruned() {
        let dir = tempfile::tempdir().unwrap();
        Location::Local.bind(dir.path(), false).unwrap();
        assert_eq!(Location::Local.bind(dir.path(), true), Err("storage"));
        assert!(!storage(dir.path()).unwrap().unwrap().pruned);
    }
    #[test]
    fn behind_tip_stays_syncing() {
        let mut info = serde_json::json!({"blocks":15,"headers":16,"verificationprogress":1.0,"initialblockdownload":false,"chain":"main"});
        assert_eq!(progress(&info), ("syncing", 99));
        info["blocks"] = 16.into();
        assert_eq!(progress(&info), ("synced", 100));
    }
    #[test]
    #[ignore = "requires verified local Core executable and loopback. P2P disabled by cfg(test)"]
    fn real_core_starts_and_stops() {
        for external in [false, true] {
            run_regtest(external);
        }
    }

    fn run_regtest(external: bool) {
        use kassiber_chain::{Backend, CoreClient};
        use serde_json::json;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("core");
        private_dir(&root).unwrap();
        fs::copy(
            std::env::var_os("KASSIBER_TEST_CORE").unwrap(),
            install::binary(&root),
        )
        .unwrap();
        let drive = temp.path().join("External SSD");
        fs::create_dir(&drive).unwrap();
        let start = || {
            let (port, server) = kassiber_net::test_support::socks_greeting(true).unwrap();
            let mut supervisor = Supervisor::default();
            if external && storage(&root).unwrap().is_none() {
                supervisor.pending = Location::pick(&root, &drive).unwrap();
            }
            supervisor
                .start(
                    root.clone(),
                    true,
                    false,
                    Job::new(
                        Gate::new(|| Offline::Online, Ledger::default()),
                        Network::Tor(port),
                    ),
                    supervisor.location(&root).unwrap(),
                )
                .unwrap();
            server.join().unwrap();
            let (job, handle) = supervisor.worker.as_ref().unwrap();
            let end = Instant::now() + Duration::from_secs(30);
            while Instant::now() < end
                && !handle.is_finished()
                && job.progress.lock().unwrap().0 != "syncing"
            {
                thread::sleep(Duration::from_millis(100));
            }
            assert_eq!(*job.progress.lock().unwrap(), ("syncing", 0));
            supervisor
        };
        let supervisor = start();
        let job = &supervisor.worker.as_ref().unwrap().0;
        let call = |method: &str| rpc(&job.gate, &root.join("main"), method, &job.cancel).unwrap();
        let networks = call("getnetworkinfo");
        let networks = networks["networks"].as_array().unwrap();
        assert!(networks.iter().any(|network| network["name"] == "onion"
            && network["limited"] == false
            && network["proxy"].as_str().unwrap().starts_with("127.0.0.1:")));
        assert!(networks
            .iter()
            .filter(|network| network["name"] != "onion")
            .all(|network| network["limited"] == true));
        // Exercise the same watch-only client as wallet sync, including cookie
        // rotation across restart and wallet-scoped RPC paths.
        let backend = Backend::new(
            &json!({
                "url":MANAGED_URL, "cookiefile":root.join("main/.cookie")
            }),
            false,
        )
        .unwrap();
        let consent = Consent::explicit_trigger(backend.request());
        let client = CoreClient::new(backend, job.gate.clone(), "regtest");
        let request = |method: &str, params: serde_json::Value, wallet: Option<&str>| {
            client
                .call(
                    method,
                    Some(&params),
                    wallet,
                    Some(&consent),
                    Instant::now() + Duration::from_secs(10),
                )
                .unwrap_or_else(|error| {
                    panic!("regtest RPC {method} failed (external drive: {external}): {error:?}")
                })
        };
        let address = |id: u8| {
            bitcoin::Address::p2wsh(
                bitcoin::Script::from_bytes(&[1, id]),
                bitcoin::Network::Regtest,
            )
            .to_string()
        };
        for id in 0..24 {
            let name = format!("kassiber-{id}");
            let result = request(
                "createwallet",
                json!([name, true, true, "", false, true, true]),
                None,
            );
            assert_eq!(result["name"], name);
            let info = request(
                "getdescriptorinfo",
                json!([format!("addr({})", address(id))]),
                None,
            );
            let imported = request(
                "importdescriptors",
                json!([[{"desc":info["descriptor"],"timestamp":"now"}]]),
                Some(&name),
            );
            assert_eq!(imported[0]["success"], true, "{imported}");
        }
        assert_eq!(call("listwallets").as_array().unwrap().len(), 24);
        drop(supervisor);
        let location = Supervisor::default().location(&root).unwrap();
        let data = location.data(&root);
        assert!(data.join("regtest/blocks").is_dir());
        if external {
            assert!(data.starts_with(&drive));
            assert!(!root.join("main/regtest").exists());
            let detached = temp.path().join("detached");
            fs::rename(&drive, &detached).unwrap();
            let gate = Gate::new(|| Offline::Online, Ledger::default());
            let job = Job::new(gate, Network::Tor(9050));
            assert_eq!(job.run(&root, true, false, location.clone()), Err("drive"));
            assert!(job.gate.ledger().retained().records.is_empty());
            assert!(!drive.exists());
            fs::rename(&detached, &drive).unwrap();
        }
        let settings = fs::read_to_string(data.join("regtest/kassiber-settings.json")).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&settings).unwrap();
        assert!(
            saved
                .as_object()
                .unwrap()
                .keys()
                .all(|key| matches!(key.as_str(), "_warning_" | "wallet")),
            "{saved}"
        );
        let supervisor = start();
        assert_eq!(
            request("listwallets", json!([]), None)
                .as_array()
                .unwrap()
                .len(),
            24
        );
        // Local Core's default sync width is six wallets per host.
        for batch in 0..4 {
            thread::scope(|scope| {
                for id in batch * 6..batch * 6 + 6 {
                    let request = &request;
                    scope.spawn(move || {
                        let name = format!("kassiber-{id}");
                        let info = request("getwalletinfo", json!([]), Some(&name));
                        assert_eq!(info["walletname"], name);
                        assert_eq!(info["private_keys_enabled"], false);
                        for target in [id, (id + 1) % 24] {
                            let result =
                                request("getaddressinfo", json!([address(target)]), Some(&name));
                            assert_eq!(result["ismine"], target == id);
                        }
                    });
                }
            });
        }
        if external {
            // Simulate loss of the selected volume without pulling a disk out
            // from under a running database. Wait for the child to exit.
            let marker = data.join(kassiber_paths::core_storage::MARKER);
            fs::rename(&marker, temp.path().join("removed-marker")).unwrap();
            let (job, handle) = supervisor.worker.as_ref().unwrap();
            let until = Instant::now() + Duration::from_secs(40);
            while Instant::now() < until && !handle.is_finished() {
                thread::sleep(Duration::from_millis(100));
            }
            assert!(handle.is_finished());
            assert_eq!(job.progress.lock().unwrap().0, "drive");
        }
        drop(supervisor);
        assert!(!root.join("main/.cookie").exists());
        assert!(!data.join("regtest/debug.log").exists());
    }

    /// Another Bitcoin Core made and pruned the folder. Kassiber refuses it
    /// while that Core runs, then uses it without deleting a block.
    #[test]
    #[ignore = "requires verified local Core executable and loopback. P2P disabled by cfg(test)"]
    fn real_core_takes_over_an_existing_folder_without_losing_blocks() {
        use serde_json::json;
        for pruned in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let base = kassiber_paths::canonicalize(temp.path()).unwrap();
            let root = base.join("core");
            let local = root.join("main");
            private_dir(&local).unwrap();
            let binary = install::binary(&root);
            fs::copy(std::env::var_os("KASSIBER_TEST_CORE").unwrap(), &binary).unwrap();
            let data = base.join("Bitcoin");
            fs::create_dir(&data).unwrap();
            let gate = Gate::new(|| Offline::Online, Ledger::default());
            let cancel = Cancel::new();
            let call = |method: &str, params: serde_json::Value| {
                let until = Instant::now() + Duration::from_secs(20);
                loop {
                    if let Some(found) = rpc_with(&gate, &local, method, params.clone(), &cancel) {
                        return found;
                    }
                    assert!(Instant::now() < until, "{method}");
                    thread::sleep(Duration::from_millis(100));
                }
            };
            let mut other = Command::new(&binary)
                .args([
                    "-regtest",
                    "-noconf",
                    "-listen=0",
                    "-connect=0",
                    "-fixedseeds=0",
                ])
                .args([
                    "-dnsseed=0",
                    "-fastprune",
                    "-rpcport=38329",
                    "-printtoconsole=0",
                ])
                .arg(if pruned { "-prune=1" } else { "-prune=0" })
                .arg(format!("-datadir={}", data.display()))
                .arg(format!(
                    "-rpccookiefile={}",
                    local.join(".cookie").display()
                ))
                .spawn()
                .unwrap();
            let address = bitcoin::Address::p2wsh(
                bitcoin::Script::from_bytes(&[1]),
                bitcoin::Network::Regtest,
            )
            .to_string();
            for _ in 0..9 {
                call("generatetoaddress", json!([100, address]));
            }
            if pruned {
                call("pruneblockchain", json!([600]));
            }
            call("createwallet", json!(["spending", false]));
            let before = call("getblockchaininfo", json!([]));
            assert_eq!(before["pruned"], pruned);
            assert_eq!(before["blocks"], 900);
            let run = |location: &Location| {
                let (port, server) = kassiber_net::test_support::socks_greeting(true).unwrap();
                let job = Job::new(gate.clone(), Network::Tor(port));
                let mut supervisor = Supervisor::default();
                supervisor
                    .start(root.clone(), pruned, false, job, location.clone())
                    .unwrap();
                server.join().unwrap();
                supervisor
            };
            let location = Location::pick(&root, &data).unwrap();
            assert_eq!(location.data(&root), data);
            assert_eq!(location.existing(), Some(pruned));
            let mut refused = run(&location);
            let (job, handle) = refused.worker.take().unwrap();
            handle.join().unwrap();
            assert_eq!(job.progress.lock().unwrap().0, "in_use");
            assert!(storage(&root).unwrap().is_none());
            assert!(!data.join(kassiber_paths::core_storage::MARKER).exists());
            call("stop", json!([]));
            other.wait().unwrap();
            assert!(!existing::in_use(&data).unwrap());
            // Older installs have an unnamed wallet, which Core loads by itself.
            let wallets = data.join("regtest/wallets");
            fs::copy(
                wallets.join("spending/wallet.dat"),
                wallets.join("wallet.dat"),
            )
            .unwrap();
            let files = || {
                let mut names: Vec<_> = fs::read_dir(data.join("regtest/blocks"))
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .collect();
                names.sort();
                names
            };
            let kept = files();
            let supervisor = run(&location);
            let after = call("getblockchaininfo", json!([]));
            for key in ["blocks", "bestblockhash", "pruned", "pruneheight"] {
                assert_eq!(after[key], before[key], "{key} (pruned: {pruned})");
            }
            let index = call("getindexinfo", json!([]));
            assert_eq!(
                index["basic block filter index"].is_object(),
                !pruned,
                "{index}"
            );
            assert_eq!(files(), kept);
            assert_eq!(call("listwallets", json!([])), json!([]));
            drop(supervisor);
        }
    }

    /// A folder Core cannot open must not lock the user into it.
    #[test]
    #[ignore = "requires verified local Core executable and loopback. P2P disabled by cfg(test)"]
    fn real_core_refusing_a_folder_gives_the_choice_back() {
        let temp = tempfile::tempdir().unwrap();
        let base = kassiber_paths::canonicalize(temp.path()).unwrap();
        let root = base.join("core");
        private_dir(&root).unwrap();
        fs::copy(
            std::env::var_os("KASSIBER_TEST_CORE").unwrap(),
            install::binary(&root),
        )
        .unwrap();
        let data = base.join("Bitcoin");
        for dir in ["blocks/index", "chainstate"] {
            let dir = data.join("regtest").join(dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("CURRENT"), "not a database").unwrap();
        }
        fs::write(data.join("regtest/blocks/blk00000.dat"), [0; 64]).unwrap();
        let (port, server) = kassiber_net::test_support::socks_greeting(true).unwrap();
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Tor(port),
        );
        let location = Location::pick(&root, &data).unwrap();
        assert_eq!(job.run(&root, false, false, location), Err("exited"));
        server.join().unwrap();
        assert!(storage(&root).unwrap().is_none());
        // So does stopping before Core has answered, or a retry could not.
        fs::remove_dir_all(data.join("regtest/chainstate")).unwrap();
        fs::remove_dir_all(data.join("regtest/blocks/index")).unwrap();
        fs::create_dir(data.join("regtest/chainstate")).unwrap();
        let (port, server) = kassiber_net::test_support::socks_greeting(true).unwrap();
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Tor(port),
        );
        let cancel = job.cancel.clone();
        let progress = job.progress.clone();
        let stopper = thread::spawn(move || {
            while progress.lock().unwrap().0 != "starting" {
                thread::sleep(Duration::from_millis(1));
            }
            cancel.cancel();
        });
        let location = Location::pick(&root, &data).unwrap();
        assert_eq!(job.run(&root, false, false, location), Err("stopped"));
        stopper.join().unwrap();
        server.join().unwrap();
        assert!(storage(&root).unwrap().is_none());
        // The same folder can be tried again, and so can another one.
        assert!(Location::pick(&root, &data).is_ok());
        assert!(Location::pick(&root, &base).is_ok());
    }
}
