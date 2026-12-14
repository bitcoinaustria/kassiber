//! Optional private Tor for the managed node. The only direct download in
//! this mode is the explicitly authorized, pinned Tor Project archive.
use super::*;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::sync::atomic::{AtomicU8, Ordering};
use tempfile::{NamedTempFile, TempDir};

const VERSION: &str = "16.0.4";
const HOST: &str = "archive.torproject.org";
struct Bundle {
    platform: &'static str,
    bytes: usize,
    digest: &'static str,
    files: &'static [&'static str],
}

// Verified against the Tor Browser Developers' detached signatures and
// sha256sums-signed-build.txt. Only these runtime files leave the archive.
const LINUX: Bundle = Bundle {
    platform: "linux-x86_64",
    bytes: 33873831,
    digest: "a5ac5838df392c793e98170ff86b4de01d85e9ac11a6471e5c8b6b60c83fc6c7",
    files: &["tor", "libcrypto.so.3", "libevent-2.1.so.7", "libssl.so.3"],
};
const MAC: Bundle = Bundle {
    platform: "macos-aarch64",
    bytes: 19130658,
    digest: "cad68d130daeaa24a10a6dd3c42174f5c20cbc0a91e84a9e0a88422fafebf0c8",
    files: &["tor", "libevent-2.1.7.dylib"],
};
const WINDOWS: Bundle = Bundle {
    platform: "windows-x86_64",
    bytes: 23887396,
    digest: "a604c095282582fb7a466a47c945715f0ea148cbe8bbfe71a070970c702dbbd9",
    files: &["tor.exe"],
};

impl Bundle {
    fn current() -> Result<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("linux", "x86_64") => Ok(LINUX),
            ("macos", "aarch64") => Ok(MAC),
            ("windows", "x86_64") => Ok(WINDOWS),
            _ => Err("unsupported"),
        }
    }
    fn name(&self) -> String {
        format!("tor-expert-bundle-{}-{VERSION}.tar.gz", self.platform)
    }
    fn verify(&self, file: &mut fs::File) -> Result<()> {
        file.rewind().map_err(|_| "storage")?;
        if file.metadata().map_err(|_| "storage")?.len() != self.bytes as u64
            || install::hash(&*file)? != self.digest
        {
            return Err("tor_verification");
        }
        file.rewind().map_err(|_| "storage")
    }

    fn prepare(&self, root: &Path, job: &Job, download: bool) -> Result<TempDir> {
        let path = archive(root);
        let mut file = if path.try_exists().map_err(|_| "storage")? {
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err("tor_verification");
            }
            fs::File::open(&path).map_err(|_| "storage")?
        } else {
            if !download {
                return Err("tor_missing");
            }
            job.set("tor_download", 0);
            let request = Request::new(
                Subsystem::Sync,
                Endpoint::new(HOST, 443).unwrap(),
                TlsTrust::python_default().map_err(|_| "tor_download_failed")?,
            );
            let url = format!(
                "https://{HOST}/tor-package-archive/torbrowser/{VERSION}/{}",
                self.name()
            );
            let mut file = install::fetch(
                root,
                job,
                &url,
                job.route(request)?,
                self.bytes,
                "tor_download",
            )
            .map_err(|e| {
                if e == "download" {
                    "tor_download_failed"
                } else {
                    e
                }
            })?;
            job.set("tor_verifying", 0);
            self.verify(&mut file)?;
            let mut cached = NamedTempFile::new_in(root).map_err(|_| "storage")?;
            std::io::copy(&mut file, &mut cached).map_err(|_| "storage")?;
            cached.as_file().sync_all().map_err(|_| "storage")?;
            cached.persist_noclobber(path).map_err(|_| "storage")?
        };
        job.set("tor_verifying", 0);
        self.verify(&mut file)?;
        self.extract(root, file, false)
    }

    // Reopen only the pinned local archive. Never download a bridge list or
    // accept a transport command from the UI, the environment or the bundle.
    fn bridge_runtime(&self, root: &Path) -> Result<TempDir> {
        let path = archive(root);
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("tor_verification");
        }
        let mut file = fs::File::open(path).map_err(|_| "storage")?;
        self.verify(&mut file)?;
        self.extract(root, file, true)
    }

    fn extract(&self, root: &Path, file: fs::File, bridge: bool) -> Result<TempDir> {
        let dir = tempfile::Builder::new()
            .prefix("tor-run-")
            .tempdir_in(root)
            .map_err(|_| "storage")?;
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        let mut count = 0;
        let transport = if self.platform == WINDOWS.platform {
            "lyrebird.exe"
        } else {
            "lyrebird"
        };
        let mut config = None;
        for entry in tar.entries().map_err(|_| "tor_verification")? {
            let entry = entry.map_err(|_| "tor_verification")?;
            let path = entry.path().map_err(|_| "tor_verification")?;
            let pt = Path::new("tor/pluggable_transports");
            let name = if bridge && path.as_ref() == pt.join("pt_config.json") {
                if !entry.header().entry_type().is_file()
                    || entry.size() > 16384
                    || config.is_some()
                {
                    return Err("tor_verification");
                }
                config = Some(bridge_config(entry, transport)?);
                continue;
            } else if bridge && path.as_ref() == pt.join(transport) {
                transport
            } else {
                let Some(name) = self
                    .files
                    .iter()
                    .find(|name| path.as_ref() == Path::new("tor").join(name))
                else {
                    continue;
                };
                *name
            };
            if !entry.header().entry_type().is_file() || entry.size() > 20 * 1024 * 1024 {
                return Err("tor_verification");
            }
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o700);
            }
            let mut out = options.open(dir.path().join(name)).map_err(|_| "storage")?;
            let size = entry.size();
            if std::io::copy(&mut entry.take(size), &mut out).map_err(|_| "storage")? != size {
                return Err("tor_verification");
            }
            count += 1;
        }
        if count != self.files.len() + usize::from(bridge) {
            return Err("tor_verification");
        }
        let config = if bridge {
            config.ok_or("tor_verification")?
        } else {
            String::new()
        };
        fs::File::create_new(dir.path().join("torrc"))
            .and_then(|mut file| file.write_all(config.as_bytes()))
            .map_err(|_| "storage")?;
        Ok(dir)
    }
}

fn bridge_config(reader: impl Read, transport: &str) -> Result<String> {
    let data: serde_json::Value =
        serde_json::from_reader(reader).map_err(|_| "tor_verification")?;
    let bridges = data["bridges"]["obfs4"]
        .as_array()
        .ok_or("tor_verification")?;
    if bridges.is_empty() || bridges.len() > 32 {
        return Err("tor_verification");
    }
    let mut config = format!("UseBridges 1\nClientTransportPlugin obfs4 exec ./{transport}\n");
    for line in bridges {
        let line = line.as_str().ok_or("tor_verification")?;
        if !line.starts_with("obfs4 ")
            || line.len() > 512
            || !line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" .:=+-/".contains(&b))
        {
            return Err("tor_verification");
        }
        config.push_str("Bridge ");
        config.push_str(line);
        config.push('\n');
    }
    Ok(config)
}

pub(super) fn archive(root: &Path) -> PathBuf {
    root.join(format!("tor-{VERSION}.tar.gz"))
}

pub(super) struct Tor {
    child: Child,
    reader: Option<JoinHandle<()>>,
    progress: Arc<AtomicU8>,
    _runtime: TempDir,
}

impl Drop for Tor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Tor {
    pub fn check(&mut self) -> Result<()> {
        if matches!(self.child.try_wait(), Ok(None)) {
            Ok(())
        } else {
            Err("tor_failed")
        }
    }
}

fn bootstrap(line: &str) -> Option<u8> {
    let pct = line
        .split_once("[notice] Bootstrapped ")?
        .1
        .split_once('%')?
        .0
        .parse::<u8>()
        .ok()?;
    (pct <= 100).then_some(pct)
}

fn launch(job: &Job, root: &Path, dir: TempDir, port: u16) -> Result<Tor> {
    let state = root.join("tor-state");
    private_dir(&state)?;
    let empty = dir.path().join("defaults");
    fs::File::create_new(&empty)
        .map_err(|_| "storage")?
        .write_all(b"# Kassiber\n")
        .map_err(|_| "storage")?;
    let binary = dir
        .path()
        .join(format!("tor{}", std::env::consts::EXE_SUFFIX));
    let mut cmd = Command::new(binary);
    cmd.env_clear()
        .env("HOME", &state)
        .current_dir(dir.path())
        .arg("--defaults-torrc")
        .arg(&empty)
        .arg("-f")
        .arg(dir.path().join("torrc"))
        .arg("--DataDirectory")
        .arg(&state)
        .args([
            "--ClientOnly",
            "1",
            "--AvoidDiskWrites",
            "1",
            "--SafeLogging",
            "1",
            "--Log",
            "notice stdout",
            "--SocksPort",
            &format!("127.0.0.1:{port}"),
            "--__OwningControllerProcess",
            &std::process::id().to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    cmd.env("LD_LIBRARY_PATH", dir.path());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
        for var in ["SystemRoot", "WINDIR", "APPDATA", "LOCALAPPDATA"] {
            if let Some(value) = std::env::var_os(var) {
                cmd.env(var, value);
            }
        }
    }
    #[cfg(test)]
    cmd.args(["--DisableNetwork", "1"]);
    job.route(Request::new(
        Subsystem::Sync,
        Endpoint::new("tor", port).unwrap(),
        TlsTrust::Plaintext,
    ))?
    .record_node_launch()
    .map_err(|_| "offline")?;
    let progress = Arc::new(AtomicU8::new(u8::MAX));
    let mut tor = Tor {
        child: cmd.spawn().map_err(|_| "tor_failed")?,
        reader: None,
        progress: progress.clone(),
        _runtime: dir,
    };
    let pipe = tor.child.stdout.take().ok_or("tor_failed")?;
    // Drain all notices. Only the integer bootstrap percentage leaves this thread.
    let reader = thread::Builder::new()
        .name("tor-progress".into())
        .spawn(move || {
            let mut reader = BufReader::new(pipe);
            let mut line = Vec::new();
            loop {
                line.clear();
                let result = reader.by_ref().take(4096).read_until(b'\n', &mut line);
                if !matches!(result, Ok(n) if n > 0) {
                    break;
                }
                if let Some(pct) = std::str::from_utf8(&line).ok().and_then(bootstrap) {
                    progress.store(pct, Ordering::Relaxed);
                }
            }
        })
        .map_err(|_| "tor_failed")?;
    tor.reader = Some(reader);
    Ok(tor)
}

pub(super) fn start(job: &Job, root: &Path) -> Result<Option<Tor>> {
    let Network::Managed { port, download } = job.network else {
        return Ok(None);
    };
    let bundle = Bundle::current()?;
    let runtime = bundle.prepare(root, job, download)?;
    job.set("tor_connecting", 0);
    let mut tor = launch(job, root, runtime, port)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut stage = "tor_connecting";
    let mut waiting = None;
    loop {
        job.check()?;
        tor.check()?;
        let pct = tor.progress.load(Ordering::Relaxed);
        if pct == 100 {
            return Ok(Some(tor));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err("tor_timeout");
        }
        if pct < 100 {
            job.set(stage, usize::from(pct));
        }
        // 5% means Tor is still waiting for its first TCP connection.
        // Do not interrupt a slow directory download or restart a bridge.
        if stage == "tor_connecting" && relay_stalled(&mut waiting, pct, now) {
            drop(tor);
            job.check()?;
            stage = "tor_bridge";
            job.set(stage, 0);
            let runtime = bundle.bridge_runtime(root)?;
            tor = launch(job, root, runtime, port)?;
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn relay_stalled(waiting: &mut Option<Instant>, pct: u8, now: Instant) -> bool {
    if pct != 5 {
        *waiting = None;
        return false;
    }
    now.duration_since(*waiting.get_or_insert(now)) >= Duration::from_secs(30)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_paths::core_storage::DIR;

    #[test]
    fn only_a_continuous_wait_for_a_first_relay_triggers_bridges() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut waiting = None;
        assert!(!relay_stalled(&mut waiting, u8::MAX, at(0)));
        assert!(!relay_stalled(&mut waiting, 0, at(40)));
        assert!(!relay_stalled(&mut waiting, 5, at(41)));
        assert!(!relay_stalled(&mut waiting, 5, at(70)));
        assert!(!relay_stalled(&mut waiting, 10, at(71)));
        assert!(!relay_stalled(&mut waiting, 50, at(111)));
        assert!(!relay_stalled(&mut waiting, 5, at(112)));
        assert!(relay_stalled(&mut waiting, 5, at(142)));
    }

    #[test]
    fn bridge_configuration_is_limited_to_bundled_obfs4_data() {
        for line in [
            "",
            "other 127.0.0.1:1",
            "obfs4 a\nLog notice stdout",
            "obfs4 a\\",
        ] {
            let data = serde_json::json!({"bridges":{"obfs4":[line]}}).to_string();
            assert_eq!(
                bridge_config(data.as_bytes(), "lyrebird"),
                Err("tor_verification")
            );
        }
        let data = br#"{"bridges":{"obfs4":[]},"pluggableTransports":{"lyrebird":"ignored"}}"#;
        assert_eq!(
            bridge_config(&data[..], "lyrebird"),
            Err("tor_verification")
        );
    }

    #[test]
    fn only_explicit_install_authorizes_a_direct_tor_download() {
        let temp = tempfile::tempdir().unwrap();
        let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(true);
        for action in ["install", "start"] {
            for value in [false, true] {
                let args = dict([("tor_only", Value::Bool(value)), ("tor_setup", s(action))]);
                let network = Network::from_args(&args);
                if !value {
                    assert_eq!(network, Err("validation"));
                    continue;
                }
                let network = network.unwrap();
                assert!(network.core_args().contains(&"-onlynet=onion".to_string()));
                assert!(
                    matches!(network,Network::Managed{download,..} if download==(action=="install"))
                );
                if action == "start" {
                    let job = Job::new(gate.clone(), network);
                    assert!(matches!(start(&job, temp.path()), Err("tor_missing")));
                }
            }
        }
        for args in [
            dict([("tor_setup", s("install"))]),
            dict([("tor_only", Value::Bool(true)), ("tor_setup", s("other"))]),
        ] {
            assert_eq!(Network::from_args(&args), Err("validation"));
        }
        assert!(gate.ledger().retained().records.is_empty());
    }

    #[test]
    fn corrupt_tor_is_never_launched_and_no_direct_retry_is_made() {
        let temp = tempfile::tempdir().unwrap();
        let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(true);
        let job = Job::new(
            gate,
            Network::Managed {
                port: 51234,
                download: false,
            },
        );
        fs::write(archive(temp.path()), b"corrupt").unwrap();
        assert!(matches!(start(&job, temp.path()), Err("tor_verification")));
        assert!(matches!(
            LINUX.bridge_runtime(temp.path()),
            Err("tor_verification")
        ));
        assert!(job.gate.ledger().retained().records.is_empty());
        assert_eq!(
            bootstrap("[notice] Bootstrapped 100% (done): Done"),
            Some(100)
        );
        assert_eq!(bootstrap("untrusted 100%"), None);
    }

    #[test]
    #[ignore = "requires signed Tor Project archives. All networking disabled in the child"]
    fn verify_bundles_and_run_offline() {
        let source = PathBuf::from(std::env::var_os("KASSIBER_TOR_ARCHIVES").unwrap());
        for bundle in [LINUX, MAC, WINDOWS] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join(DIR);
            private_dir(&root).unwrap();
            let job = Job::new(
                Gate::new(|| Offline::Online, Ledger::default()),
                Network::Managed {
                    port: 51234,
                    download: false,
                },
            );
            fs::copy(source.join(bundle.name()), archive(&root)).unwrap();
            let dir = bundle.prepare(&root, &job, false).unwrap();
            assert_eq!(
                fs::read_dir(dir.path()).unwrap().count(),
                bundle.files.len() + 1
            );
            assert_eq!(fs::read(dir.path().join("torrc")).unwrap(), b"");
            let bridge = bundle.bridge_runtime(&root).unwrap();
            let transport = if bundle.platform == WINDOWS.platform {
                "lyrebird.exe"
            } else {
                "lyrebird"
            };
            assert!(bridge.path().join(transport).is_file());
            let config = fs::read_to_string(bridge.path().join("torrc")).unwrap();
            assert!(config.starts_with(&format!(
                "UseBridges 1\nClientTransportPlugin obfs4 exec ./{transport}\n"
            )));
            assert_eq!(config.matches("Bridge obfs4 ").count(), 7);
            assert_eq!(config.lines().count(), 9);
            if bundle.platform != Bundle::current().unwrap().platform {
                continue;
            }
            for dir in [dir, bridge] {
                let path = dir.path().to_owned();
                let mut tor = launch(&job, &root, dir, 51234).unwrap();
                let deadline = Instant::now() + Duration::from_secs(8);
                while Instant::now() < deadline && tor.progress.load(Ordering::Relaxed) == u8::MAX {
                    tor.check().unwrap();
                    thread::sleep(Duration::from_millis(50));
                }
                assert_eq!(tor.progress.load(Ordering::Relaxed), 0);
                assert!(job
                    .gate
                    .ledger()
                    .retained()
                    .records
                    .iter()
                    .any(|r| r.host == "tor"));
                drop(tor);
                assert!(!path.exists());
            }
        }
    }
}
