//! One clicked download. The bundled CLI owns networking and authentication.
//! The desktop owns the private directory until a verified file is published.
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use super::super::{cli, verify};
use super::Dialog;
use crate::app::App;
use kassiber_paths::desktop_package::{self, APP_IMAGE, DEB, DMG, EXE, MSI, RPM};

pub fn recommended() -> Option<&'static str> {
    let candidate = match std::env::consts::OS {
        "macos" => DMG,
        "windows" => {
            let exe = std::env::current_exe().ok()?;
            if exe.parent()?.join("uninstall.exe").is_file() {
                EXE
            } else if exe.starts_with(std::env::var_os("ProgramFiles")?) {
                MSI
            } else {
                return None;
            }
        }
        "linux" if std::env::var_os("APPIMAGE").is_some() => APP_IMAGE,
        "linux" => {
            let release = std::fs::read_to_string("/etc/os-release").ok()?;
            linux_package(&release)?
        }
        _ => return None,
    };
    desktop_package::downloadable(candidate).then_some(candidate)
}

fn linux_package(os: &str) -> Option<&'static str> {
    let id = os
        .lines()
        .find_map(|line| line.strip_prefix("ID="))?
        .trim_matches(['"', '\'']);
    match id {
        "debian" | "ubuntu" | "linuxmint" | "pop" => Some(DEB),
        "fedora" => Some(RPM),
        _ => None,
    }
}

pub struct Transfer {
    pub offer: Dialog,
    pub package: &'static str,
    pub phase: Phase,
    job: Option<Job>,
}

pub enum Phase {
    Connecting,
    Receiving {
        received: u64,
        total: Option<u64>,
        rate: f64,
    },
    Verifying,
    Ready(PathBuf, Receipt),
    Failed(&'static str),
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    sha256: String,
    signer_fingerprint: String,
}

enum Event {
    Progress(Phase),
    // Dropping an unclaimed result (late cancellation) removes the entire directory.
    Verified(tempfile::TempDir, Receipt),
}

struct Job {
    events: Receiver<Event>,
    // Dropping the job cancels the supervisor, including on book reset.
    stop: Sender<()>,
    supervisor: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.supervisor.take() {
            let _ = thread.join();
        }
    }
}

const FAILED: &str = "chrome:shell.transfer.network";
const STORAGE: &str = "chrome:shell.transfer.storage";
const MISMATCH: &str = "chrome:shell.transfer.mismatch";

/// Whether pressing Try again can help: the connection or the disk, not the file or the offer.
pub fn retryable(reason: &str) -> bool {
    matches!(reason, FAILED | STORAGE)
}

pub fn start(app: &mut App) {
    if crate::persist::file::tooling_run() || app.native.update.transfer.is_some() {
        return;
    }
    let Some(offer @ Dialog::Available { .. }) = app.native.update.dialog.clone() else {
        return;
    };
    let Dialog::Available {
        ref latest,
        ref offer_id,
        package: Some(package),
        reading: false,
        ..
    } = offer
    else {
        return;
    };
    if !desktop_package::downloadable(package) {
        return;
    }
    let env = super::offline_env(app);
    let version = latest.clone();
    let id = offer_id.clone();
    let (send, events) = mpsc::channel();
    let (lifetime, stop) = mpsc::channel();
    let supervisor = std::thread::Builder::new()
        .name("kassiber-download".into())
        .spawn(move || {
            let phase = run(&version, package, &id, env, &send, stop)
                .unwrap_or_else(|e| Event::Progress(Phase::Failed(e)));
            let _ = send.send(phase);
        })
        .ok();
    let state = &mut app.native.update;
    state.transfer = Some(Box::new(Transfer {
        offer,
        package,
        phase: Phase::Connecting,
        job: Some(Job {
            events,
            stop: lifetime,
            supervisor,
        }),
    }));
    state.dialog = Some(Dialog::Transfer);
}

pub fn poll(transfer: &mut Transfer, tx: &mut rune::Tx) -> bool {
    let Some(job) = &transfer.job else {
        return false;
    };
    let mut changed = false;
    loop {
        match job.events.try_recv() {
            Ok(Event::Verified(dir, receipt)) => {
                transfer.phase = Phase::Ready(dir.keep().join(transfer.package), receipt);
                transfer.job = None;
                return true;
            }
            Ok(Event::Progress(phase)) => {
                changed = true;
                let done = matches!(phase, Phase::Ready(..) | Phase::Failed(_));
                transfer.phase = phase;
                if done {
                    transfer.job = None;
                    return true;
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                transfer.job = None;
                transfer.phase = Phase::Failed(FAILED);
                return true;
            }
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(150));
                return changed;
            }
        }
    }
}

fn run(
    version: &str,
    package: &str,
    offer_id: &str,
    env: Vec<(String, String)>,
    send: &Sender<Event>,
    stop: Receiver<()>,
) -> Result<Event, &'static str> {
    let resolved =
        cli::release_command().ok_or("chrome:shell.version.error.verifierUnavailable")?;
    let parent = verify::dirs_downloads()
        .or_else(std::env::home_dir)
        .ok_or(STORAGE)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("Kassiber-update-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let staging = builder.tempdir_in(parent).map_err(|_| STORAGE)?;
    let mut child = Command::new(&resolved.program)
        .arg("--download-update-worker")
        // Use the very same cwd as the check, including relative preference paths.
        .current_dir(&resolved.cwd)
        .env("KASSIBER_DOWNLOAD_STAGING", staging.path())
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let request = serde_json::json!([version, package, offer_id]);
    let mut supervisor = || {
        if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
            return Err(FAILED);
        }
        writeln!(child.stdin.as_mut().ok_or(FAILED)?, "{request}").map_err(|_| FAILED)?;
        let stdout = child.stdout.take().ok_or(FAILED)?;
        let send = send.clone();
        let reader = std::thread::Builder::new()
            .name("kassiber-download-progress".into())
            .spawn(move || read_events(stdout, &send))
            .map_err(|_| FAILED)?;
        let start = Instant::now();
        let status = loop {
            if stop.recv_timeout(Duration::from_millis(100)) != Err(mpsc::RecvTimeoutError::Timeout)
                || start.elapsed() > Duration::from_secs(31 * 60)
            {
                return Err(FAILED);
            }
            if let Some(status) = child.try_wait().map_err(|_| FAILED)? {
                break status;
            }
        };
        let receipt = reader.join().map_err(|_| FAILED)??;
        if !status.success() {
            return Err(FAILED);
        }
        Ok(receipt)
    };
    let receipt = supervisor().inspect_err(|_| {
        let _ = child.kill();
        let _ = child.wait();
    })?;
    let part = staging.path().join("installer.part");
    mark_download(&part)?;
    let file = staging.path().join(package);
    std::fs::rename(part, &file).map_err(|_| STORAGE)?;
    Ok(Event::Verified(staging, receipt))
}

fn read_events(stdout: impl Read, send: &Sender<Event>) -> Result<Receipt, &'static str> {
    // At most five short frames per second for half an hour. Refuse a
    // malformed worker without retaining arbitrary output or error text.
    let mut first = None;
    let mut result = None;
    for line in BufReader::new(stdout.take(1024 * 1024)).lines() {
        let line = line.map_err(|_| FAILED)?;
        let v: serde_json::Value = serde_json::from_str(&line).map_err(|_| FAILED)?;
        if result.is_some() {
            return Err(FAILED);
        }
        if let Some(error) = v["error"].as_str() {
            return Err(match error {
                "offer" => "chrome:shell.transfer.stale",
                "mismatch" => MISMATCH,
                "offline" => "chrome:shell.transfer.offline",
                "storage" => STORAGE,
                _ => FAILED,
            });
        }
        if v.get("sha256").is_some() {
            let receipt: Receipt = serde_json::from_value(v).map_err(|_| FAILED)?;
            if !super::valid_digest(&receipt.sha256) || receipt.signer_fingerprint.is_empty() {
                return Err(FAILED);
            }
            result = Some(receipt);
            continue;
        }
        let phase = if v["verifying"] == true {
            Phase::Verifying
        } else {
            let received = v["received"].as_u64().ok_or(FAILED)?;
            let total = v["total"].as_u64().filter(|n| *n > 0 && *n >= received);
            let (time, base) = *first.get_or_insert((Instant::now(), received));
            let rate = received.saturating_sub(base) as f64 / time.elapsed().as_secs_f64().max(0.1);
            Phase::Receiving {
                received,
                total,
                rate,
            }
        };
        send.send(Event::Progress(phase)).map_err(|_| FAILED)?;
    }
    result.ok_or(FAILED)
}

// Keep the OS's downloaded-file protections when bypassing the browser.
pub(in crate::native) fn mark_download(_path: &Path) -> Result<(), &'static str> {
    #[cfg(target_os = "macos")]
    if !crate::osleaks::backup::mark_download(_path) {
        return Err(STORAGE);
    }
    #[cfg(windows)]
    {
        let mut zone = _path.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        std::fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n").map_err(|_| STORAGE)?;
    }
    Ok(())
}

pub fn details(app: &mut App, install: bool) {
    let Some(Transfer {
        phase: Phase::Ready(file, receipt),
        package,
        offer: Dialog::Available { latest, .. },
        ..
    }) = app.native.update.transfer.as_deref()
    else {
        return;
    };
    let verified = verify::Verified {
        artifact: package.to_string(),
        file: package.to_string(),
        sha256: receipt.sha256.clone(),
        version: latest.clone(),
        signer_fingerprint: receipt.signer_fingerprint.clone(),
        built_in_key: true,
        manifest_source: "files".into(),
        newer_than_running: true,
    };
    app.native.verify = verify::State {
        open: true,
        file: Some(file.clone()),
        outcome: Some(verify::Outcome::Verified(verified)),
        ..Default::default()
    };
    app.native.update.dialog = None;
    if install {
        verify::install(app);
    }
}

fn scene_receipt() -> Receipt {
    Receipt {
        sha256: "e".repeat(64),
        signer_fingerprint: "SHA256:example".into(),
    }
}

pub(crate) fn scene(app: &mut App, state: &str) {
    if state == "changelog" {
        super::changes::read_changes(app, true);
        return;
    }
    if state == "choose" {
        super::view::choose(app, None);
        return;
    }
    let package = verify::scene_installer();
    let offer = app.native.update.dialog.take().expect("signed offer");
    let phase = match state {
        "ready" => Phase::Ready(PathBuf::from("Downloads").join(package), scene_receipt()),
        "mismatch" => Phase::Failed(MISMATCH),
        "interrupted" => Phase::Failed(FAILED),
        _ => Phase::Receiving {
            received: 48_000_000,
            total: Some(80_000_000),
            rate: 6_200_000.0,
        },
    };
    app.native.update.transfer = Some(Box::new(Transfer {
        offer,
        package,
        phase,
        job: None,
    }));
    app.native.update.dialog = (state != "background").then_some(Dialog::Transfer);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_linux_hosts_are_asked_to_choose() {
        assert_eq!(linux_package("ID=ubuntu"), Some(DEB));
        assert_eq!(linux_package("ID=\"fedora\""), Some(RPM));
        assert_eq!(linux_package("ID=arch\nID_LIKE=debian"), None);
    }

    #[test]
    fn a_failed_or_incomplete_worker_cannot_publish_an_installer() {
        let (send, _rx) = mpsc::channel();
        for bad in [
            "",
            "{}",
            "{\"received\":1}",
            "{\"verifying\":true}",
            "{\"sha256\":\"e\"}",
        ] {
            assert_eq!(read_events(bad.as_bytes(), &send), Err(FAILED));
        }
        let frame =
            serde_json::json!({"sha256":"a".repeat(64),"signer_fingerprint":"SHA256:second"});
        assert_eq!(
            read_events(frame.to_string().as_bytes(), &send)
                .unwrap()
                .signer_fingerprint,
            "SHA256:second"
        );
        let frames = format!("{}\n{}", frame, frame);
        assert_eq!(read_events(frames.as_bytes(), &send), Err(FAILED));
        let frames = format!(
            "{{\"sha256\":\"{}\"}}\n{{\"error\":\"mismatch\"}}",
            "a".repeat(64)
        );
        assert_eq!(read_events(frames.as_bytes(), &send), Err(FAILED));
        assert_eq!(
            read_events(br#"{"error":"mismatch"}"#.as_slice(), &send),
            Err("chrome:shell.transfer.mismatch")
        );
    }

    #[test]
    fn only_a_failed_transfer_is_retried_in_place() {
        assert!(retryable(FAILED) && retryable(STORAGE));
        // A changed file or offer needs another look first, and offline mode a setting.
        for reason in [
            MISMATCH,
            "chrome:shell.transfer.stale",
            "chrome:shell.transfer.offline",
        ] {
            assert!(!retryable(reason));
        }
    }

    #[test]
    fn cancelling_discards_even_a_completed_but_unclaimed_download() {
        let mut app = App::new();
        super::super::super::scene(&mut app, "native-update-progress");
        let (send, events) = mpsc::channel();
        let (lifetime, stop) = mpsc::channel();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        app.native.update.transfer.as_mut().unwrap().job = Some(Job {
            events,
            stop: lifetime,
            supervisor: None,
        });
        send.send(Event::Verified(dir, scene_receipt())).unwrap();
        super::super::view::back_to_offer(&mut app);
        assert_eq!(stop.recv(), Ok(()));
        assert!(!path.exists());
        assert!(matches!(
            app.native.update.dialog,
            Some(Dialog::Available { .. })
        ));
        assert!(app.native.update.transfer.is_none());
    }
}
