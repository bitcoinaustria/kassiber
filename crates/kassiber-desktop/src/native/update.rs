//! Update checks (src-tauri app_update.rs `check_app_update`, ui-tauri lib/appUpdate.ts): the
//! bundled CLI's `kassiber --format json update`, run only when the user turned automatic checks
//! on (Settings › Privacy, the owner-only consent file the CLI reads too) or pressed "Check for
//! Updates…" / the version line. Consent is re-read before every check and again before a
//! result is shown. Only a separate press can start a download. Checks never start one.
//! Headless runs and tests never start a check or a transfer.
//!
//! - Automatic (`useAppUpdateScheduler`): with consent and an open book, 10 s after it arms,
//!   then once a day. Quiet: failures are dropped.
//! - Manual (`runManualAppUpdateCheck`): a pressed check is its own trigger, a one-off
//!   `kassiber update --once` with or without automatic checks, and always answers in a dialog
//!   (failed with the CLI's reason, the guided update for a signed newer version, a newer
//!   version whose announcement is not signed, up to date, or turned off on this computer by
//!   `KASSIBER_DISABLE_UPDATE_CHECK`).
//!
//! The CLI offers a release only when its notes carry a manifest the built-in release key
//! signed (`kassiber_release::signed`); this side only shows what it found.
//! - The sidebar pill (`SidebarUpdatePill`) offers a newer release until dismissed this launch.

mod changes;
mod transfer;
pub(super) use transfer::{mark_download, scene};
mod view;

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use rune::{Color, El, Tx, col, el, row, text};
use serde::Deserialize;

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{ic, primary_button};

const TRUSTED_RELEASE_URL_PREFIX: &str = "https://github.com/bitcoinaustria/kassiber/releases/";
const SIDECAR_UPDATE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SIDECAR_OUTPUT_BYTES: usize = 256 * 1024;

/// Why a check failed. The check runs on a worker thread, so the reason travels as a value and
/// becomes text (`message`) in the UI language only where the dialog shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// The consent file says no (`update_checks_disabled`).
    Disabled,
    /// No answer, or an error without a message.
    Unreachable,
    /// The CLI's (English) reason.
    Failed(String),
    InvalidResponse,
    UnexpectedKind,
    EmptyResponse,
    UntrustedUrl,
    VerifierUnavailable,
    StartFailed,
    ReadFailed,
    TimedOut,
    TooLarge,
    RunFailed,
    Headless,
}

impl UpdateError {
    pub fn message(&self) -> String {
        let key = match self {
            UpdateError::Disabled => "chrome:shell.version.error.disabled",
            UpdateError::Unreachable => "chrome:shell.version.error.unreachable",
            UpdateError::Failed(reason) => {
                return tr("chrome:shell.version.error.failed", &[("reason", reason)]);
            }
            UpdateError::InvalidResponse => "chrome:shell.version.error.invalidResponse",
            UpdateError::UnexpectedKind => "chrome:shell.version.error.unexpectedKind",
            UpdateError::EmptyResponse => "chrome:shell.version.error.emptyResponse",
            UpdateError::UntrustedUrl => "chrome:shell.version.error.untrustedUrl",
            UpdateError::VerifierUnavailable => "chrome:shell.version.error.verifierUnavailable",
            UpdateError::StartFailed => "chrome:shell.version.error.startFailed",
            UpdateError::ReadFailed => "chrome:shell.version.error.readFailed",
            UpdateError::TimedOut => "chrome:shell.version.error.timedOut",
            UpdateError::TooLarge => "chrome:shell.version.error.tooLarge",
            UpdateError::RunFailed => "chrome:shell.version.error.runFailed",
            UpdateError::Headless => "chrome:shell.version.error.headless",
        };
        t(key)
    }
}
/// `APP_UPDATE_START_DELAY_MS`, `APP_UPDATE_PERIOD_MS`.
pub const START_DELAY: f64 = 10.0;
pub const PERIOD: f64 = 24.0 * 60.0 * 60.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Breaking,
    Added,
    Fixed,
    #[serde(other)]
    Other,
}

/// Display-only excerpt from notes the bundled CLI checked against the signed manifest.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Change {
    pub section: Section,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UpgradeWarning {
    Notice(String),
    Backup,
    Unavailable,
}

/// `AppUpdateCheck`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdate {
    pub offer_id: String,
    pub warning: Option<UpgradeWarning>,
    pub changelog: Arc<[Change]>,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub update_available: bool,
    pub prerelease: bool,
    pub checked_at: u64,
    /// A newer release is listed, but its notes carry no manifest the release key signed.
    pub newer_unverified: bool,
}

#[derive(Deserialize)]
struct CliEnvelope {
    kind: String,
    data: Option<CliData>,
    error: Option<CliError>,
}

#[derive(Deserialize)]
struct CliData {
    #[serde(default)]
    offer_id: String,
    #[serde(default)]
    verified_changelog: Vec<Change>,
    upgrade_warning: Option<UpgradeWarning>,
    current_version: String,
    latest_version: String,
    update_available: bool,
    prerelease: bool,
    release_url: String,
    #[serde(default)]
    newer_release_unverified: bool,
}

#[derive(Deserialize)]
struct CliError {
    code: String,
    message: String,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cli_error(e: &CliError) -> UpdateError {
    if e.code == "update_checks_disabled" {
        return UpdateError::Disabled;
    }
    if e.message.is_empty() {
        UpdateError::Unreachable
    } else {
        UpdateError::Failed(e.message.clone())
    }
}

pub(super) fn valid_digest(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `update_check_from_envelope`: success and failure envelopes alike.
pub fn from_envelope(body: &[u8]) -> Result<AppUpdate, UpdateError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(UpdateError::Unreachable);
    }
    let env: CliEnvelope =
        serde_json::from_slice(body).map_err(|_| UpdateError::InvalidResponse)?;
    if let Some(e) = env.error {
        return Err(cli_error(&e));
    }
    if env.kind != "update" {
        return Err(UpdateError::UnexpectedKind);
    }
    let d = env.data.ok_or(UpdateError::EmptyResponse)?;
    if d.update_available && !d.release_url.starts_with(TRUSTED_RELEASE_URL_PREFIX) {
        return Err(UpdateError::UntrustedUrl);
    }
    if d.update_available && !valid_digest(&d.offer_id) {
        return Err(UpdateError::InvalidResponse);
    }
    Ok(AppUpdate {
        offer_id: d.offer_id,
        warning: d.upgrade_warning,
        changelog: d.verified_changelog.into(),
        current_version: d.current_version,
        latest_version: Some(d.latest_version),
        release_url: d.update_available.then_some(d.release_url),
        update_available: d.update_available,
        prerelease: d.prerelease,
        checked_at: now_secs(),
        newer_unverified: d.newer_release_unverified && !d.update_available,
    })
}

/// `run_sidecar_update_check`: `<cli> --format json update` under a 30 s deadline, stdout read
/// through a hard cap, stderr discarded. `preference` is the consent file the app read: the CLI
/// is told to read the same one (`KASSIBER_UPDATE_PREFERENCE_FILE`).
pub fn run_cli_check(
    program: &std::path::Path,
    cwd: &std::path::Path,
    preference: Option<&std::path::Path>,
    env: &[(String, String)],
    once: bool,
) -> Result<AppUpdate, UpdateError> {
    let mut args = ["--format", "json", "update"].map(OsStr::new).to_vec();
    if once {
        args.push(OsStr::new("--once"));
    }
    let body = run_cli_json(
        program,
        cwd,
        &args,
        preference,
        env,
        SIDECAR_UPDATE_TIMEOUT,
        None,
    )?;
    from_envelope(&body)
}

/// The bundled CLI with `args` (fixed words and, for a download check, the path the user
/// picked), under `deadline`, stdout read through a hard cap, stderr discarded. `env` is the
/// daemon's preference environment (a demo's own offline file), so the CLI honours the same
/// offline mode the app shows.
pub fn run_cli_json(
    program: &std::path::Path,
    cwd: &std::path::Path,
    args: &[&OsStr],
    preference: Option<&std::path::Path>,
    env: &[(String, String)],
    deadline: Duration,
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>, UpdateError> {
    let mut cmd = Command::new(program);
    if let Some(p) = preference {
        cmd.env(crate::settings::prefpath::UPDATE_CHECKS.env, p);
    }
    for (key, value) in env {
        cmd.env(key, value);
    }
    let mut child = cmd
        .args(args)
        .current_dir(cwd)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UpdateError::StartFailed)?;
    let stdin = child.stdin.take();
    let worker = input.is_some();
    let stdout = child.stdout.take().ok_or(UpdateError::ReadFailed)?;
    let (send, recv) = channel();
    std::thread::spawn(move || {
        // The report worker consumes a bounded frame before producing output.
        // Include writing the pipe in the same deadline as the response.
        if let (Some(mut stdin), Some(bytes)) = (stdin, input)
            && let Err(e) = std::io::Write::write_all(&mut stdin, &bytes)
        {
            let _ = send.send(Err(e));
            return;
        }
        let mut body = Vec::new();
        let r = stdout
            .take(MAX_SIDECAR_OUTPUT_BYTES as u64 + 1)
            .read_to_end(&mut body)
            .map(|_| body);
        let _ = send.send(r);
    });
    let body = match recv.recv_timeout(deadline) {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UpdateError::ReadFailed);
        }
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UpdateError::TimedOut);
        }
    };
    if body.len() > MAX_SIDECAR_OUTPUT_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Err(UpdateError::TooLarge);
    }
    let status = child.wait().map_err(|_| UpdateError::RunFailed)?;
    // Preserve structured refusals from the CLI, but never trust a success
    // envelope emitted by a process that failed (especially before installation).
    if !status.success()
        && (worker
            || !serde_json::from_slice::<serde_json::Value>(&body)
                .is_ok_and(|v| v["error"].is_object() && v["data"].is_null()))
    {
        return Err(UpdateError::RunFailed);
    }
    Ok(body)
}

/// `check_app_update`: the fail-closed consent gate before anything is spawned (the CLI reads
/// the same file again before it connects). `once` is a pressed Check for Updates: its own
/// explicit trigger (`kassiber update --once`), which needs no standing consent but still stops
/// in offline mode (`env` carries a demo's own offline file).
fn check_blocking(env: &[(String, String)], once: bool) -> Result<AppUpdate, UpdateError> {
    if !once && !crate::settings::effects::read_update_checks() {
        return Err(UpdateError::Disabled);
    }
    let preference = crate::settings::effects::update_preference_path();
    let cmd = super::cli::release_command().ok_or(UpdateError::VerifierUnavailable)?;
    run_cli_check(&cmd.program, &cmd.cwd, preference.as_deref(), env, once)
}

/// The daemon's offline preference (a demo session has its own), for the CLI a check starts.
pub fn offline_env(app: &App) -> Vec<(String, String)> {
    app.daemon
        .launch
        .env
        .iter()
        .filter(|(key, _)| key == "KASSIBER_OFFLINE_PREFERENCE_FILE")
        .cloned()
        .collect()
}

pub struct Job {
    manual: bool,
    generation: u64,
    rx: Receiver<Result<AppUpdate, UpdateError>>,
}

/// What the update dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// A newer release the release key signed: the guided Download, Verify and Install steps.
    Available {
        offer_id: String,
        warning: Option<UpgradeWarning>,
        changelog: Arc<[Change]>,
        reading: bool,
        current: String,
        latest: String,
        url: String,
        package: Option<&'static str>,
    },
    Transfer,
    /// Any other answer: a titled message in its tone.
    Message {
        tone: Tone,
        title: String,
        body: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Error,
}

impl Dialog {
    pub(super) fn available(
        u: &AppUpdate,
        latest: &str,
        url: &str,
        package: Option<&'static str>,
    ) -> Self {
        Self::Available {
            offer_id: u.offer_id.clone(),
            warning: u.warning.clone(),
            changelog: u.changelog.clone(),
            reading: false,
            current: u.current_version.clone(),
            latest: latest.to_owned(),
            url: url.to_owned(),
            package,
        }
    }

    fn message(tone: Tone, title_key: &str, body: String) -> Dialog {
        Dialog::Message {
            tone,
            title: t(title_key),
            body,
        }
    }
}

#[derive(Default)]
pub struct State {
    /// The latest result (`appUpdate`), kept only while automatic checks are on.
    pub update: Option<AppUpdate>,
    /// The pill's ✕ (until the next launch).
    pub dismissed: bool,
    /// The automatic schedule: when it runs next (app clock), and its arming.
    pub next_due: Option<f64>,
    pub generation: u64,
    pub job: Option<Job>,
    pub dialog: Option<Dialog>,
    transfer: Option<Box<transfer::Transfer>>,
}

pub(super) fn invalidate_download(app: &mut App, file: &std::path::Path) {
    if matches!(app.native.update.transfer.as_deref().map(|t| &t.phase),Some(transfer::Phase::Ready(path,_)) if path == file)
    {
        app.native.update.transfer = None;
    }
}

fn consent(app: &App) -> bool {
    app.settings.prefs.update_checks
}

/// `syncAppUpdateChecksEnabled` + `setAutomaticUpdateChecks`: re-read the canonical file and
/// mirror it; turning off forgets the last result.
fn sync_consent(app: &mut App) -> bool {
    let enabled = crate::settings::effects::read_update_checks();
    app.settings.prefs.update_checks = enabled;
    if !enabled {
        app.native.update.update = None;
    }
    enabled
}

/// `setAppUpdate`: only kept while automatic checks are on.
fn set_update(app: &mut App, u: AppUpdate) {
    if consent(app) {
        app.native.update.update = Some(u);
    }
}

fn start(app: &mut App, manual: bool) {
    let (send, rx) = channel();
    let generation = app.native.update.generation;
    let env = offline_env(app);
    // A pressed check is always a one-off (consent may change under it); the schedule never is.
    let once = manual;
    if crate::persist::file::tooling_run() {
        // Never from agent tooling or tests: no process, no network.
        let _ = send.send(Err(UpdateError::Headless));
    } else {
        std::thread::Builder::new()
            .name("kassiber-update-check".into())
            .spawn(move || {
                let _ = send.send(check_blocking(&env, once));
            })
            .ok();
    }
    app.native.update.job = Some(Job {
        manual,
        generation,
        rx,
    });
}

/// `runManualAppUpdateCheck`: the menu's "Check for Updates…" and the version line.
pub fn run_manual(app: &mut App) {
    if app.native.update.transfer.is_some() {
        app.native.update.dialog = Some(Dialog::Transfer);
        return;
    }
    if app.native.update.job.as_ref().is_some_and(|j| j.manual) {
        return;
    }
    // KASSIBER_DISABLE_UPDATE_CHECK stops every check; say so instead of starting the CLI, whose
    // refusal would point at a setting that cannot help.
    if crate::settings::effects::env_disables_update_checks() {
        app.native.update.dialog = Some(Dialog::message(
            Tone::Warn,
            "chrome:shell.version.envDisabledTitle",
            t("chrome:shell.version.envDisabled"),
        ));
        return;
    }
    // Mirror the consent file first: it decides only whether the result stays for the pill.
    sync_consent(app);
    start(app, true);
}

/// Every frame: arm or disarm the schedule, run what's due, take finished checks.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = app
        .native
        .update
        .transfer
        .as_deref_mut()
        .is_some_and(|job| transfer::poll(job, tx));
    if !consent(app) && app.native.update.update.is_some() {
        app.native.update.update = None;
        changed = true;
    }
    // `consentLoaded && enabled && hasIdentity && canCheckAppUpdates()`.
    let armed = app.settings.fx.started
        && consent(app)
        && super::intent::has_workspace(app)
        && !rune::is_headless();
    let st = &mut app.native.update;
    match (armed, st.next_due) {
        (true, None) => {
            st.generation += 1;
            st.next_due = Some(app.clock + START_DELAY);
        }
        (false, Some(_)) => {
            // Disposed: a check in flight is dropped when it lands.
            st.generation += 1;
            st.next_due = None;
        }
        _ => {}
    }
    if let Some(due) = app.native.update.next_due {
        if app.clock >= due {
            app.native.update.next_due = Some(due + PERIOD);
            // Mirror a CLI-side revocation before invoking the checker.
            if app.native.update.job.is_none() && sync_consent(app) {
                start(app, false);
            }
        } else {
            tx.wake_after(Duration::from_secs_f64((due - app.clock).max(0.05)));
        }
    }
    let result = app.native.update.job.as_ref().map(|j| j.rx.try_recv());
    match result {
        Some(Ok(r)) => {
            let job = app.native.update.job.take().expect("job");
            changed = true;
            finish(app, &job, r);
        }
        Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => app.native.update.job = None,
        Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
            tx.wake_after(Duration::from_millis(200))
        }
        None => {}
    }
    changed
}

fn finish(app: &mut App, job: &Job, r: Result<AppUpdate, UpdateError>) {
    if !job.manual {
        // Quiet: errors drop; a result counts only while the schedule that asked still runs
        // and consent still holds.
        if let Ok(u) = r
            && job.generation == app.native.update.generation
            && sync_consent(app)
        {
            set_update(app, u);
        }
        return;
    }
    if app.native.update.transfer.is_some() {
        return;
    }
    let u = match r {
        Ok(u) => u,
        Err(reason) => {
            let reason = reason.message();
            let body = if reason.trim().is_empty() {
                t("chrome:shell.version.checkFailed")
            } else {
                reason.trim().to_owned()
            };
            app.native.update.dialog = Some(Dialog::message(
                Tone::Error,
                "chrome:shell.version.failedTitle",
                body,
            ));
            return;
        }
    };
    // The user asked: answer even without standing consent, but keep the result (the sidebar
    // pill) only while automatic checks are on, re-read as another CLI may have changed it.
    if sync_consent(app) {
        set_update(app, u.clone());
    }
    app.native.update.dialog = Some(match (&u.latest_version, &u.release_url) {
        (Some(latest), _) if u.newer_unverified => Dialog::message(
            Tone::Warn,
            "chrome:shell.version.unverifiedTitle",
            tr("chrome:shell.version.unverified", &[("version", latest)]),
        ),
        (Some(latest), Some(url)) if u.update_available => {
            Dialog::available(&u, latest, url, transfer::recommended())
        }
        _ => Dialog::message(
            Tone::Good,
            "chrome:shell.version.currentTitle",
            tr(
                "chrome:shell.version.current",
                &[("version", &u.current_version)],
            ),
        ),
    });
}

fn close_dialog(app: &mut App) {
    app.native.update.dialog = None;
}

/// The app's own icon (`packaging/icons`), as the update dialog's lead.
const APP_ICON: &[u8] = include_bytes!("../../packaging/icons/128x128@2x.png");

thread_local! {
    static APP_ICON_PIXELS: std::cell::OnceCell<rune::Pixels> = const { std::cell::OnceCell::new() };
}

fn app_icon(app: &App, tk: &Tk, size: f32) -> El {
    let px = APP_ICON_PIXELS.with(|cell| {
        cell.get_or_init(|| {
            let img = app.ov.images().load(APP_ICON);
            // A 256 px PNG decodes in about a millisecond; waiting keeps the first frame whole.
            if !img.is_ready() {
                let _ = img.wait();
            }
            img.pixels().clone()
        })
        .clone()
    });
    el().size(size, size)
        .radius(tk.r(0.75))
        .pixels(&px)
        .a11y_hidden()
}

/// A round glyph badge in its tone, as the dialog's lead.
fn badge(tk: &Tk, glyph: &'static rune::Icon, ink: Color) -> El {
    let size = tk.r(2.25);
    row()
        .w(size)
        .h(size)
        .radius(size / 2.0)
        .center()
        .fill(ink.alpha(0.14))
        .child(ic(glyph, tk.r(1.125), ink).a11y_hidden())
}

/// The dialog as an in-app modal (Rune has no native message box): the guided update for a
/// verified release, a titled message otherwise.
pub fn dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(d) = &app.native.update.dialog else {
        return;
    };
    let mut card = col()
        .key("native-update-dialog")
        .padding(tk.r(1.5))
        .gap(tk.r(1.25))
        .radius(tk.r(0.75))
        .fill(tk.popover)
        .border(1.0, tk.border)
        .modal(true, close_dialog)
        .on_press(|_: &mut App| {});
    match d {
        Dialog::Available { .. } => {
            card = view::offer(app, tk, card, d);
        }
        Dialog::Transfer => {
            let Some(transfer) = app.native.update.transfer.as_deref() else {
                return;
            };
            card = view::progress(tk, card, transfer);
        }
        Dialog::Message { tone, title, body } => {
            let (glyph, ink): (&'static rune::Icon, Color) = match tone {
                Tone::Good => (&I::CIRCLE_CHECK, crate::custody::kit::emerald_icon(tk)),
                Tone::Warn => (&I::SHIELD_ALERT, crate::custody::kit::amber_icon(tk)),
                Tone::Error => (&I::CIRCLE_ALERT, tk.destructive),
            };
            card = card
                .w(440.0)
                .role("alertdialog")
                .label(title.clone())
                .child(
                    row()
                        .w_full()
                        .gap(tk.r(0.875))
                        .child(badge(tk, glyph, ink))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(tk.r(0.375))
                                .child(text(title.clone()).font(tk.tbase(600.0)).color(tk.fg))
                                .child(
                                    text(body.clone())
                                        .font(tk.tsm(400.0))
                                        .color(tk.muted_fg)
                                        .wrap_anywhere()
                                        .w_full(),
                                ),
                        ),
                )
                .child(
                    row().w_full().justify_end().child(
                        primary_button(tk, "native-update-ok", None, &t("chrome:shell.version.ok"))
                            .autofocus()
                            .on_press(close_dialog),
                    ),
                );
        }
    }
    layer.push(
        row()
            .key("native-update-scrim")
            // Below the title bar, as every full-window wash: the bar still moves the window.
            .pin(
                Some(0.0),
                Some(crate::shell::window_top_inset()),
                Some(0.0),
                Some(0.0),
            )
            .center()
            // Not `.a11y_hidden()`: the card is this backdrop's child and would be hidden too.
            .fill(crate::shell::dialog_wash(tk))
            .child(card),
    );
}

/// `SidebarUpdatePill`: a newer release, until dismissed. None when there is nothing to offer.
pub fn pill(app: &App, tk: &Tk, folded: bool) -> Option<El> {
    let st = &app.native.update;
    if let Some(transfer) = st.transfer.as_deref() {
        return Some(view::pill(tk, transfer, folded));
    }
    let u = st.update.as_ref()?;
    let url = if consent(app) && u.update_available {
        u.release_url.clone()?
    } else {
        return None;
    };
    let latest = u.latest_version.clone()?;
    if st.dismissed {
        return None;
    }
    let tooltip = tr(
        "chrome:shell.version.updateTitle",
        &[("current", &u.current_version), ("latest", &latest)],
    );
    let label = tr("chrome:shell.version.updateLabel", &[("version", &latest)]);
    // It stays special (an action and its dismiss in one banner-wide pill), but in the
    // secondary button's soft fill and ink at the `Xs` height, the dismiss a shared icon button.
    // On the icon rail only a round download button is left.
    let h = tk.r(if folded { 2.0 } else { 1.75 });
    let base = row().key("sh-update-main").center_y();
    let (base, variant) = if folded {
        (base.w(h).h(h).center(), crate::ui::button::Variant::Outline)
    } else {
        (
            base.h_full()
                .grow(1.0)
                .min_w(0.0)
                .px(tk.r(0.625))
                .gap(tk.r(0.375)),
            crate::ui::button::Variant::Ghost,
        )
    };
    let main = crate::ui::button::sized_surface(tk, base, variant, h)
        .role("button")
        .label(tooltip.clone())
        .help(tooltip)
        .focusable(true)
        .on_press({
            let u = u.clone();
            move |a: &mut App| {
                a.native.update.dialog = Some(Dialog::available(
                    &u,
                    &latest,
                    &url,
                    transfer::recommended(),
                ));
            }
        })
        .child(ic(&I::DOWNLOAD, tk.r(if folded { 1.0 } else { 0.75 }), tk.fg).a11y_hidden());
    if folded {
        return Some(main);
    }
    let main = main.child(text(label).font(tk.txs(500.0)).color(tk.fg).truncate());
    Some(dismissible_pill(tk, main, h))
}

fn dismissible_pill(tk: &Tk, main: El, h: f32) -> El {
    let dismiss = crate::ui::button::icon_button(
        tk,
        "sh-update-dismiss",
        crate::ui::button::Variant::Ghost,
        h,
        &I::X,
        tk.r(0.75),
        t("chrome:shell.version.updateDismiss"),
    )
    .on_press(dismiss_reminder);
    row()
        .key("sh-update")
        .w_full()
        .h(h)
        .center_y()
        .radius(h / 2.0)
        .fill(crate::ui::button::soft_fill(tk))
        .child(main)
        .child(dismiss)
}

fn dismiss_reminder(app: &mut App) {
    let state = &mut app.native.update;
    if let Some(transfer) = state.transfer.as_deref() {
        if !matches!(transfer.phase, transfer::Phase::Ready(..)) {
            return;
        }
        state.transfer = None;
    }
    state.dismissed = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_notes_scroll_independently_and_return_to_the_same_offer() {
        let size = (900., 640.);
        let spec = rune::AppSpec::new("update", size, App::new, |app, _| {
            let mut layer = Vec::new();
            dialog(app, &Tk::new(true, 1.2), &mut layer);
            rune_kit::root(el(), layer)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_h = size.1;
        super::super::scene(&mut rt.state, "native-update-dialog");
        let Some(Dialog::Available { changelog, .. }) = &mut rt.state.native.update.dialog else {
            unreachable!()
        };
        let mut notes = vec![changelog[0].clone(); 24];
        notes.push(Change {
            section: Section::Breaking,
            text: "Backup".into(),
        });
        *changelog = notes.into();
        let before = rt.state.native.update.dialog.clone();
        let settle = |rt: &mut rune::Runtime<App>| {
            rt.frame(1. / 60.);
            rt.settle_all();
            rt.frame(1. / 60.);
        };
        settle(&mut rt);
        rt.click("update-notes");
        settle(&mut rt);
        assert!(rt.find("native-update-download").is_none());
        let back = rt.find("update-notes-back").unwrap();
        assert!(back.1 < size.1);
        let (x, y) = rt.find("update-notes-list").unwrap();
        rt.wheel(x, y, -240.);
        settle(&mut rt);
        assert!(rt.scroll_offset_f64("update-notes-list").unwrap().1 > 0.);
        assert_eq!(rt.find("update-notes-back"), Some(back));
        rt.click("update-notes-back");
        settle(&mut rt);
        assert_eq!(rt.state.native.update.dialog, before);
        assert!(rt.state.native.update.transfer.is_none());
        assert!(rt.state.native.verify.installing.is_none());
    }

    #[test]
    fn the_folded_sidebar_offers_the_update_and_the_notice_names_a_plain_copy() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let size = (900., 640.);
        let spec = rune::AppSpec::new("update", size, App::new, |app, _| {
            let tk = Tk::new(true, 1.0);
            let mut layer = Vec::new();
            dialog(app, &tk, &mut layer);
            rune_kit::root(el().children(pill(app, &tk, true)), layer)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        super::super::scene(&mut rt.state, "native-update-pill");
        let settle = |rt: &mut rune::Runtime<App>| {
            rt.frame(1. / 60.);
            rt.settle_all();
            rt.frame(1. / 60.);
        };
        settle(&mut rt);
        rt.click("sh-update-main");
        settle(&mut rt);
        assert!(matches!(
            rt.state.native.update.dialog,
            Some(Dialog::Available { .. })
        ));
        // Unknown and encrypted books get the short line, plain ones the full disclosure.
        let height = |rt: &rune::Runtime<App>| rt.presented("update-warning").unwrap().0[3];
        let short = height(&rt);
        for (encrypted, longer) in [(true, false), (false, true)] {
            rt.state.reads.insert(
                "status".into(),
                crate::scene_reply(serde_json::json!({"database_encrypted": encrypted}), None),
            );
            settle(&mut rt);
            assert_eq!(height(&rt) > short, longer);
        }
        // Notes that could not be read here still open on GitHub.
        assert!(rt.find("update-notes").is_some() && rt.find("native-update-open").is_none());
        let Some(Dialog::Available { changelog, .. }) = &mut rt.state.native.update.dialog else {
            unreachable!()
        };
        *changelog = Vec::new().into();
        settle(&mut rt);
        assert!(rt.find("update-notes").is_none() && rt.find("native-update-open").is_some());
        close_dialog(&mut rt.state);
        rt.state.native.update.dismissed = true;
        settle(&mut rt);
        assert!(rt.find("sh-update-main").is_none());
    }

    #[test]
    fn later_keeps_the_download_and_dismiss_only_clears_a_finished_reminder() {
        let mut app = App::new();
        super::super::scene(&mut app, "native-update-background");
        dismiss_reminder(&mut app);
        assert!(app.native.update.transfer.is_some());
        assert!(!app.native.update.dismissed);

        super::super::scene(&mut app, "native-update-ready");
        close_dialog(&mut app);
        assert!(app.native.update.transfer.is_some());
        dismiss_reminder(&mut app);
        assert!(app.native.update.transfer.is_none());
        assert!(app.native.update.dismissed);
        assert!(app.native.verify.job.is_none());
    }

    #[test]
    fn checks_and_choosing_an_installer_only_present_an_offer() {
        let mut app = App::new();
        for manual in [false, true] {
            let job = Job {
                manual,
                generation: app.native.update.generation,
                rx: channel().1,
            };
            finish(&mut app, &job, Ok(super::super::synthetic_update()));
            assert!(app.native.update.transfer.is_none());
            assert!(app.native.verify.installing.is_none());
        }
        assert!(matches!(
            app.native.update.dialog,
            Some(Dialog::Available { .. })
        ));
        view::choose(&mut app, Some(super::super::verify::scene_installer()));
        assert!(app.native.update.transfer.is_none());
        close_dialog(&mut app);
        assert!(app.native.update.transfer.is_none());
        super::super::scene(&mut app, "native-update-ready");
        close_dialog(&mut app);
        run_manual(&mut app);
        assert_eq!(app.native.update.dialog, Some(Dialog::Transfer));
        assert!(app.native.verify.installing.is_none());
        transfer::details(&mut app, false);
        assert!(app.native.verify.installing.is_none());
        assert!(app.native.verify.job.is_none());
        if super::super::verify::installable(super::super::verify::scene_installer()) {
            super::super::verify::install(&mut app);
            assert!(app.native.update.transfer.is_none());
        }
    }

    #[test]
    fn forwards_an_available_update_with_its_trusted_release_url() {
        let r = from_envelope(br#"{"kind":"update","schema_version":1,"data":{"changelog":[{"section":"added","text":"Untrusted"}],"upgrade_warning":{"notice":"Back up first."},"verified_changelog":[{"section":"fixed","text":"Repair"}],"current_version":"0.22.55","latest_version":"0.22.56","update_available":true,"offer_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","prerelease":false,"release_url":"https://github.com/bitcoinaustria/kassiber/releases/tag/v0.22.56","checked_at":"2026-07-23T08:30:00Z","install_method":"manual","update_command":null}}"#).unwrap();
        assert_eq!(
            r.warning,
            Some(UpgradeWarning::Notice("Back up first.".into()))
        );
        assert_eq!(r.changelog[0].text, "Repair");
        assert!(r.update_available && !r.prerelease);
        assert_eq!(r.latest_version.as_deref(), Some("0.22.56"));
        assert_eq!(
            r.release_url.as_deref(),
            Some("https://github.com/bitcoinaustria/kassiber/releases/tag/v0.22.56")
        );
    }

    #[test]
    fn omits_the_release_url_when_current_and_rejects_untrusted_urls() {
        let r = from_envelope(br#"{"kind":"update","schema_version":1,"data":{"current_version":"0.22.56","latest_version":"0.22.56","update_available":false,"prerelease":true,"release_url":"https://github.com/bitcoinaustria/kassiber/releases/tag/v0.22.56"}}"#).unwrap();
        assert!(!r.update_available && r.prerelease && r.release_url.is_none());
        assert!(from_envelope(br#"{"kind":"update","schema_version":1,"data":{"current_version":"1","latest_version":"2","update_available":true,"offer_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","prerelease":false,"release_url":"https://example.com/kassiber"}}"#).is_err());
    }

    /// The real spawn path against a stand-in CLI that prints a canned envelope: no network.
    #[cfg(unix)]
    #[test]
    fn runs_the_cli_and_caps_its_output() {
        use kassiber_test_support::write_executable;
        let dir = std::env::temp_dir().join(format!("kassiber-rune-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("kassiber");
        write_executable(&fake, "#!/bin/sh\n[ \"$1 $2 $3\" = \"--format json update\" ] || exit 9\nprintf '%s' '{\"kind\":\"update\",\"data\":{\"current_version\":\"0.22.55\",\"latest_version\":\"0.22.56\",\"update_available\":true,\"offer_id\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"prerelease\":false,\"release_url\":\"https://github.com/bitcoinaustria/kassiber/releases/tag/v0.22.56\"}}'\n").unwrap();
        let r = run_cli_check(&fake, &dir, None, &[], false).unwrap();
        assert_eq!(r.latest_version.as_deref(), Some("0.22.56"));
        // The report reader must see EOF even for frames larger than the pipe.
        // Never accept a plausible response from a failed worker.
        let worker = dir.join("proof-reader");
        write_executable(&worker, "#!/bin/sh\nwc -c\nexit \"$1\"\n").unwrap();
        let run = |status| {
            run_cli_json(
                &worker,
                &dir,
                &[OsStr::new(status)],
                None,
                &[],
                SIDECAR_UPDATE_TIMEOUT,
                Some(vec![0; 300_000]),
            )
        };
        assert_eq!(
            String::from_utf8(run("0").unwrap()).unwrap().trim(),
            "300000"
        );
        assert!(run("1").is_err());
        let big = dir.join("big");
        write_executable(&big, "#!/bin/sh\nhead -c 300000 /dev/zero\n").unwrap();
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(
            run_cli_check(&big, &dir, None, &[], false)
                .unwrap_err()
                .message(),
            "The Kassiber CLI returned an unexpectedly large update response."
        );
        assert_eq!(
            run_cli_check(&dir.join("missing"), &dir, None, &[], false)
                .unwrap_err()
                .message(),
            "Could not start the Kassiber CLI to check for updates."
        );
        // The CLI is told which consent file the app read.
        let named = dir.join("named");
        write_executable(&named, "#!/bin/sh\n[ \"$KASSIBER_UPDATE_PREFERENCE_FILE\" = /x/config/update-checks.json ] || exit 9\nprintf '%s' '{\"kind\":\"update\",\"data\":{\"current_version\":\"1\",\"latest_version\":\"1\",\"update_available\":false,\"prerelease\":false,\"release_url\":\"\"}}'\n").unwrap();
        assert!(
            run_cli_check(
                &named,
                &dir,
                Some(std::path::Path::new("/x/config/update-checks.json")),
                &[],
                false
            )
            .is_ok()
        );
        // A demo's offline file reaches the CLI, which then refuses before any request.
        let demo = dir.join("demo");
        write_executable(&demo, "#!/bin/sh\n[ \"$KASSIBER_OFFLINE_PREFERENCE_FILE\" = /d/offline.json ] || exit 9\nprintf '%s' '{\"kind\":\"update\",\"data\":{\"current_version\":\"1\",\"latest_version\":\"1\",\"update_available\":false,\"prerelease\":false,\"release_url\":\"\"}}'\n").unwrap();
        let env = [(
            "KASSIBER_OFFLINE_PREFERENCE_FILE".to_owned(),
            "/d/offline.json".to_owned(),
        )];
        assert!(run_cli_check(&demo, &dir, None, &env, false).is_ok());
        assert!(run_cli_check(&demo, &dir, None, &[], false).is_err());
        // A pressed check without consent asks the CLI for a one-off check.
        let once = dir.join("once");
        write_executable(&once, "#!/bin/sh\n[ \"$1 $2 $3 $4\" = \"--format json update --once\" ] || exit 9\nprintf '%s' '{\"kind\":\"update\",\"data\":{\"current_version\":\"1\",\"latest_version\":\"1\",\"update_available\":false,\"prerelease\":false,\"release_url\":\"\"}}'\n").unwrap();
        assert!(run_cli_check(&once, &dir, None, &[], true).is_ok());
        assert!(run_cli_check(&once, &dir, None, &[], false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
