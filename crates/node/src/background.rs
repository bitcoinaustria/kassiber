//! An opted-in node runs in a separate invocation of the packaged binary.
//! The launch request is a one-shot pipe. Across app restarts only a current
//! progress snapshot and a session-bound stop request cross the process boundary.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read, Write};

const SNAPSHOT: &str = "background.json";
const STOP: &str = "background.stop";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    confirm: bool,
    pruned: bool,
    download: bool,
    route: RouteChoice,
    folder: Option<PathBuf>,
    location_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
enum RouteChoice {
    Managed,
    InstallTor,
    ExistingTor,
    Direct,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    id: u64,
    pub stage: String,
    pub percent: usize,
    pub tor_only: bool,
    pub pruned: bool,
    pub running: bool,
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("storage")?).map_err(|_| "storage")?;
    tmp.write_all(bytes).map_err(|_| "storage")?;
    tmp.persist(path).map_err(|_| "storage")?;
    Ok(())
}

pub fn clear(root: &Path) -> Result<()> {
    for name in [SNAPSHOT, STOP] {
        match fs::remove_file(root.join(name)) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err("storage"),
        }
    }
    Ok(())
}

pub fn read(root: &Path) -> Result<Option<Snapshot>> {
    let path = root.join(SNAPSHOT);
    if !path.try_exists().map_err(|_| "storage")? {
        return Ok(None);
    }
    check_private(root)?;
    let bytes = kassiber_paths::read_small_regular_file(&path, 1024).ok_or("storage")?;
    let mut snapshot: Snapshot = serde_json::from_slice(&bytes).map_err(|_| "storage")?;
    if snapshot.running {
        let lock = fs::File::options()
            .write(true)
            .open(root.join(".supervisor"))
            .map_err(|_| "storage")?;
        match lock.try_lock() {
            Ok(()) => {
                snapshot.running = false;
                snapshot.stage = "exited".into();
            }
            Err(fs::TryLockError::WouldBlock) => (),
            Err(_) => return Err("storage"),
        }
    }
    if snapshot.running && stop_requested(root, snapshot.id) {
        snapshot.stage = "stopping".into();
    }
    snapshot.percent = snapshot.percent.min(100);
    Ok(Some(snapshot))
}

fn stop_requested(root: &Path, id: u64) -> bool {
    kassiber_paths::read_small_regular_file(&root.join(STOP), 8).as_deref()
        == Some(&id.to_le_bytes())
}

pub fn stop(root: &Path) -> Result<()> {
    if let Some(snapshot) = read(root)?.filter(|s| s.running) {
        publish(&root.join(STOP), &snapshot.id.to_le_bytes())?;
    }
    Ok(())
}

pub fn launch(
    root: &Path,
    location: &Location,
    network: Network,
    pruned: bool,
    download: bool,
) -> Result<()> {
    let request = Launch {
        confirm: true,
        pruned,
        download,
        route: match network {
            Network::Direct => RouteChoice::Direct,
            Network::Tor(_) => RouteChoice::ExistingTor,
            Network::Managed { download: true, .. } => RouteChoice::InstallTor,
            Network::Managed {
                download: false, ..
            } => RouteChoice::Managed,
        },
        folder: match location {
            Location::Picked { data, .. } => data.parent().map(Path::to_owned),
            _ => None,
        },
        location_id: location.id(),
    };
    let exe = std::env::current_exe().map_err(|_| "storage")?;
    let mut cmd = Command::new(exe);
    cmd.arg("--node-session")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    // Never inherit book-specific arguments, stdin or the daemon's output.
    private_dir(root)?;
    // Resolve a relative preference override against the same directory as the
    // foreground daemon, before switching to the helper's private working directory.
    let context = kassiber_paths::Context::from_env().map_err(|_| "offline")?;
    let preference = kassiber_setup::offline::preference_path(&context).map_err(|_| "offline")?;
    cmd.current_dir(root).env_clear().env(
        "KASSIBER_OFFLINE_PREFERENCE_FILE",
        std::path::absolute(preference).map_err(|_| "offline")?,
    );
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "KASSIBER_NO_EGRESS",
        "KASSIBER_TEST_NO_EGRESS",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let mut child = cmd.spawn().map_err(|_| "busy")?;
    let mut input = child.stdin.take().ok_or("busy")?;
    let output = child.stdout.take().ok_or("busy")?;
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut reader = std::io::BufReader::new(output);
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
        let _ = tx.send(line);
        let _ = child.wait();
    });
    serde_json::to_writer(&mut input, &request).map_err(|_| "busy")?;
    input.write_all(b"\n").map_err(|_| "busy")?;
    if !matches!(rx.recv_timeout(Duration::from_secs(5)),Ok(line) if line=="ready\n") {
        return Err("busy");
    }
    // No egress until the parent acknowledges the session lock and status.
    input.write_all(b"go\n").map_err(|_| "busy")
}

fn read_request(input: &mut impl BufRead) -> Result<Launch> {
    let mut bytes = Vec::new();
    input
        .take(65537)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| "storage")?;
    if bytes.len() > 65536 || !bytes.ends_with(b"\n") {
        return Err("storage");
    }
    let request: Launch = serde_json::from_slice(&bytes).map_err(|_| "storage")?;
    request.confirm.then_some(request).ok_or("disabled")
}

fn login_request(root: &Path) -> Result<Launch> {
    if !login::enabled(root) {
        return Err("disabled");
    }
    installed_request(root)
}

fn installed_request(root: &Path) -> Result<Launch> {
    let saved = storage(root)?.ok_or("storage")?;
    let location = Location::from(saved.volume);
    if !location.connected(root) {
        return Err("drive");
    }
    if !install::binary(root).is_file() || !tor::archive(root).is_file() {
        return Err("missing");
    }
    Ok(Launch {
        confirm: true,
        pruned: saved.pruned,
        download: false,
        route: RouteChoice::Managed,
        folder: None,
        location_id: location.id(),
    })
}

pub fn serve(at_login: bool) -> Result<()> {
    let root = managed_root().map_err(|_| "storage")?;
    let mut input = std::io::stdin().lock();
    let request = if at_login {
        let request = login_request(&root)?;
        #[cfg(windows)]
        kassiber_ipc::windows::login::release_login_console();
        request
    } else {
        read_request(&mut input)?
    };
    let network = match request.route {
        RouteChoice::Managed => Network::managed(false)?,
        RouteChoice::InstallTor => Network::managed(true)?,
        RouteChoice::ExistingTor => Network::Tor(9050),
        RouteChoice::Direct => Network::Direct,
    };
    let job = Job::new(node_gate()?, network);
    job.check()?;
    let _lock = lock_session(&root)?;
    let saved = storage(&root)?;
    let location = match (saved, request.folder) {
        (Some(saved), None) if saved.pruned == request.pruned => Location::from(saved.volume),
        (None, Some(folder)) if !at_login => Location::pick(&root, &folder)?,
        (None, None) if !at_login => Location::Local,
        _ => return Err("storage"),
    };
    if request.location_id != location.id() || !location.connected(&root) {
        return Err("drive");
    }
    if at_login {
        // Skip relay contact if local Core is damaged. The worker checks it
        // again immediately before use, after Tor has finished bootstrapping.
        install::prepare(&root, &job, false)?;
        if !login::enabled(&root) {
            return Err("disabled");
        }
    }
    clear(&root)?;
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|_| "storage")?;
    let mut status = Snapshot {
        id: u64::from_le_bytes(random),
        stage: String::new(),
        percent: 0,
        pruned: request.pruned,
        tor_only: network.via_tor(),
        running: true,
    };
    status.update(&root, *job.progress.lock().unwrap())?;
    if !at_login {
        std::io::stdout()
            .write_all(b"ready\n")
            .map_err(|_| "busy")?;
        let mut ack = [0; 3];
        input.read_exact(&mut ack).map_err(|_| "busy")?;
        if ack != *b"go\n" {
            return Err("busy");
        }
    }
    // A second controller may request Stop while the parent is acknowledging
    // the session. Honor it before the worker can reach the network.
    if stop_requested(&root, status.id) {
        status.running = false;
        return status.update(&root, ("stopped", 0));
    }
    match supervise(&root, job, location, request.download, &mut status) {
        Err("stopped") => Ok(()),
        result => result,
    }
}

impl Snapshot {
    fn update(&mut self, root: &Path, (stage, percent): (&str, usize)) -> Result<()> {
        if self.stage == stage && self.percent == percent && self.running {
            return Ok(());
        }
        self.stage = stage.into();
        self.percent = percent;
        publish(
            &root.join(SNAPSHOT),
            &serde_json::to_vec(self).map_err(|_| "storage")?,
        )
    }
}

fn supervise(
    root: &Path,
    job: Job,
    location: Location,
    download: bool,
    status: &mut Snapshot,
) -> Result<()> {
    let pruned = status.pruned;
    let worker = job.clone();
    let result = thread::scope(|scope| {
        let thread = scope.spawn(move || worker.run_locked(root, pruned, download, location));
        while !thread.is_finished() {
            if stop_requested(root, status.id) || job.check().is_err() {
                job.cancel.cancel();
            }
            let progress = if job.cancel.is_cancelled() {
                ("stopping", 0)
            } else {
                *job.progress.lock().unwrap()
            };
            if status.update(root, progress).is_err() {
                job.cancel.cancel();
            }
            thread::sleep(Duration::from_millis(150));
        }
        thread.join().unwrap_or(Err("exited"))
    });
    status.running = false;
    status.update(root, (result.err().unwrap_or("stopped"), 0))?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot() -> Snapshot {
        Snapshot {
            id: 42,
            stage: String::new(),
            percent: 0,
            pruned: true,
            tor_only: false,
            running: true,
        }
    }
    #[test]
    fn helper_requires_a_complete_and_confirmed_launch() {
        let denied = br#"{"confirm":false,"pruned":false,"download":true,"route":"Direct"}
"#;
        assert!(matches!(read_request(&mut &denied[..]), Err("disabled")));
        for malformed in [b"{}".as_slice(),b"{}\n",b"{\"confirm\":true,\"pruned\":false,\"download\":true,\"route\":\"Direct\",\"cmd\":0}\n"]{
            assert!(read_request(&mut &malformed[..]).is_err());
        }
    }

    #[test]
    fn sign_in_never_installs_or_changes_drives() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("node");
        private_dir(&root).unwrap();
        assert!(matches!(login_request(&root), Err("disabled")));
        let drive = dir.path().join("drive");
        fs::create_dir(&drive).unwrap();
        Location::pick(&root, &drive)
            .unwrap()
            .bind(&root, false)
            .unwrap();
        assert!(matches!(installed_request(&root), Err("missing")));
        fs::write(install::binary(&root), []).unwrap();
        assert!(matches!(installed_request(&root), Err("missing")));
        fs::write(tor::archive(&root), []).unwrap();
        let args = installed_request(&root).unwrap();
        assert!(!args.download && !args.pruned && args.location_id.is_some());
        assert!(matches!(args.route, RouteChoice::Managed));
        fs::rename(&drive, dir.path().join("missing")).unwrap();
        assert!(matches!(installed_request(&root), Err("drive")));
        assert!(!drive.exists());
    }
    #[test]
    fn stop_is_bound_to_a_live_session_and_stale_status_is_never_running() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("node");
        assert!(read(&root).unwrap().is_none());
        let lock = lock_session(&root).unwrap();
        snapshot().update(&root, ("syncing", 12)).unwrap();
        stop(&root).unwrap();
        assert!(stop_requested(&root, 42));
        assert!(!stop_requested(&root, 43));
        assert_eq!(read(&root).unwrap().unwrap().stage, "stopping");
        drop(lock);
        let stale = read(&root).unwrap().unwrap();
        assert!(!stale.running);
        assert_eq!(stale.stage, "exited");
    }
    #[test]
    #[ignore = "requires local verified Core. Regtest with peer network disabled"]
    fn background_regtest_survives_controller_drop_and_stops_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("node");
        let _lock = lock_session(&root).unwrap();
        fs::copy(
            std::env::var_os("KASSIBER_TEST_CORE").unwrap(),
            install::binary(&root),
        )
        .unwrap();
        let (port, server) = kassiber_net::test_support::socks_greeting(true).unwrap();
        let job = Job::new(
            Gate::new(|| Offline::Online, Ledger::default()),
            Network::Tor(port),
        );
        let mut status = snapshot();
        status.tor_only = true;
        status.update(&root, ("starting", 0)).unwrap();
        publish(&root.join(STOP), &43u64.to_le_bytes()).unwrap();
        thread::scope(|scope| {
            let worker =
                scope.spawn(|| supervise(&root, job.clone(), Location::Local, false, &mut status));
            server.join().unwrap();
            let end = Instant::now() + Duration::from_secs(30);
            while Instant::now() < end
                && !worker.is_finished()
                && read(&root).unwrap().unwrap().stage != "syncing"
            {
                thread::sleep(Duration::from_millis(100));
            }
            drop(Supervisor::default());
            let state = read(&root).unwrap().unwrap();
            let cookie = root.join("main/.cookie").exists();
            let stop_result = stop(&root);
            if stop_result.is_err() || !state.running {
                job.cancel.cancel();
            }
            assert_eq!(worker.join().unwrap(), Err("stopped"));
            assert!(cookie && state.running && state.stage == "syncing");
            assert!(!root.join("main/.cookie").exists());
            assert_eq!(read(&root).unwrap().unwrap().stage, "stopped");
        });
    }
}
