//! Update checks (src-tauri app_update.rs `check_app_update`, ui-tauri lib/appUpdate.ts): the
//! bundled CLI's `kassiber --format json update`, run only when the user turned automatic checks
//! on (Settings › Privacy, the owner-only consent file the CLI reads too) or pressed "Check for
//! Updates…" / the version line. Consent is re-read before every check and again before a
//! result is shown; nothing is downloaded, a newer release only opens its GitHub page on an
//! explicit press. Headless runs and tests never start a check.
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

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use rune::{Color, El, Tx, col, el, row, text};
use serde::Deserialize;

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{ic, outline_button, primary_button};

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

/// `AppUpdateCheck`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdate {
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
    Ok(AppUpdate {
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
    let body = run_cli_json(program, cwd, &args, preference, env, SIDECAR_UPDATE_TIMEOUT)?;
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UpdateError::StartFailed)?;
    let stdout = child.stdout.take().ok_or(UpdateError::ReadFailed)?;
    let (send, recv) = channel();
    std::thread::spawn(move || {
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
    child.wait().map_err(|_| UpdateError::RunFailed)?;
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
    let cmd = super::cli::kassiber_command().map_err(|(m, _)| UpdateError::Failed(m))?;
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
        current: String,
        latest: String,
        url: String,
    },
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
    if rune::is_headless() || cfg!(test) {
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
    let mut changed = false;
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
        (Some(latest), Some(url)) if u.update_available => Dialog::Available {
            current: u.current_version.clone(),
            latest: latest.clone(),
            url: url.clone(),
        },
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
        Dialog::Available {
            current,
            latest,
            url,
        } => {
            let title = tr(
                "chrome:shell.version.availableTitle",
                &[("version", latest)],
            );
            let good = crate::custody::kit::emerald_icon(tk);
            let url = url.clone();
            // The version jump: where you are, muted; where you can go, in full ink.
            let jump = row()
                .gap(tk.r(0.5))
                .center_y()
                .child(
                    text(format!("v{current}"))
                        .font(tk.tsm(400.0).mono())
                        .color(tk.muted_fg),
                )
                .child(ic(&I::ARROW_RIGHT, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .child(
                    text(format!("v{latest}"))
                        .font(tk.tsm(600.0).mono())
                        .color(tk.fg),
                );
            let trust = row()
                .key("native-update-signed")
                .gap(tk.r(0.375))
                .center_y()
                .help(t("chrome:shell.version.signedHelp"))
                .child(ic(&I::SHIELD_CHECK, tk.r(0.875), good).a11y_hidden())
                .child(
                    text(t("chrome:shell.version.signed"))
                        .font(tk.txs(500.0))
                        .color(good),
                );
            // How updating works: three equal columns, each number on one track, so the steps
            // sit at equal distances whatever their labels' lengths.
            let mut steps = row().w_full();
            let keys = [
                "chrome:shell.version.stepDownload",
                "chrome:shell.version.stepVerify",
                "chrome:shell.version.stepInstall",
            ];
            for (i, key) in keys.iter().enumerate() {
                let dot = tk.r(1.5);
                let rail = |on: bool| {
                    el().grow(1.0)
                        .h(1.0)
                        .fill(if on { tk.border } else { Color::TRANSPARENT })
                        .a11y_hidden()
                };
                steps = steps.child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.5))
                        .items_center()
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .child(rail(i > 0))
                                .child(
                                    row()
                                        .w(dot)
                                        .h(dot)
                                        .radius(dot / 2.0)
                                        .center()
                                        .fill(tk.popover)
                                        .border(1.0, tk.border)
                                        .child(
                                            text((i + 1).to_string())
                                                .font(tk.txs(600.0))
                                                .color(tk.fg),
                                        )
                                        .a11y_hidden(),
                                )
                                .child(rail(i + 1 < keys.len())),
                        )
                        .child(text(t(key)).font(tk.txs(500.0)).color(tk.fg)),
                );
            }
            let wide = |b: El| b.grow(1.0).min_w(0.0).justify_center();
            card = card
                .w(480.0)
                .role("dialog")
                .label(title.clone())
                .child(
                    crate::ui::button::icon_button(
                        tk,
                        "native-update-close",
                        crate::ui::button::Variant::Ghost,
                        tk.r(1.75),
                        &I::X,
                        tk.r(1.0),
                        t("chrome:shell.version.notNow"),
                    )
                    .pin(None, Some(tk.r(0.75)), Some(tk.r(0.75)), None)
                    .on_press(close_dialog),
                )
                .child(
                    col()
                        .w_full()
                        .gap(tk.r(0.5))
                        .items_center()
                        .child(app_icon(app, tk, tk.r(3.5)))
                        .child(
                            text(title)
                                .font(tk.tlg(600.0))
                                .color(tk.fg)
                                .align(rune::Align::Center)
                                .wrap()
                                .w_full(),
                        )
                        .child(jump)
                        .child(trust),
                )
                .child(
                    col()
                        .w_full()
                        .gap(tk.r(1.0))
                        .padding(tk.r(1.0))
                        .radius(tk.r(0.625))
                        .fill(tk.muted.alpha(0.45))
                        .child(
                            text(t("chrome:shell.version.howItWorks"))
                                .font(tk.tsm(400.0))
                                .color(tk.muted_fg)
                                .align(rune::Align::Center)
                                .wrap()
                                .w_full(),
                        )
                        .child(steps),
                )
                .child(
                    row()
                        .w_full()
                        .gap(tk.r(0.5))
                        .child(wide(
                            outline_button(
                                tk,
                                "native-update-verify",
                                Some(&I::SHIELD_CHECK),
                                &t("chrome:shell.version.checkDownload"),
                            )
                            .on_press(|a: &mut App| {
                                a.native.update.dialog = None;
                                super::verify::open(a);
                            }),
                        ))
                        .child(wide(
                            primary_button(
                                tk,
                                "native-update-open",
                                Some(&I::DOWNLOAD),
                                &t("chrome:shell.version.download"),
                            )
                            .autofocus()
                            .on_press(
                                move |_: &mut App, tx: &mut Tx| {
                                    // The user chose to open the trusted release page; the dialog
                                    // stays for the check that follows.
                                    let _ = tx.open_url(&url);
                                },
                            ),
                        )),
                );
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
pub fn pill(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.native.update;
    let u = st.update.as_ref()?;
    let url = if consent(app) && u.update_available {
        u.release_url.clone()?
    } else {
        return None;
    };
    let current = u.current_version.clone();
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
    let h = tk.r(1.75);
    let main = crate::ui::button::sized_surface(
        tk,
        row()
            .key("sh-update-main")
            .h_full()
            .grow(1.0)
            .min_w(0.0)
            .px(tk.r(0.625))
            .gap(tk.r(0.375))
            .center_y(),
        crate::ui::button::Variant::Ghost,
        h,
    )
    .role("button")
    .label(tooltip.clone())
    .help(tooltip)
    .focusable(true)
    .on_press({
        let latest = latest.clone();
        // The guided steps, as Check for Updates shows them.
        move |a: &mut App| {
            a.native.update.dialog = Some(Dialog::Available {
                current: current.clone(),
                latest: latest.clone(),
                url: url.clone(),
            });
        }
    })
    .child(ic(&I::DOWNLOAD, tk.r(0.75), tk.fg).a11y_hidden())
    .child(text(label).font(tk.txs(500.0)).color(tk.fg).truncate());
    let dismiss = crate::ui::button::icon_button(
        tk,
        "sh-update-dismiss",
        crate::ui::button::Variant::Ghost,
        h,
        &I::X,
        tk.r(0.75),
        t("chrome:shell.version.updateDismiss"),
    )
    .on_press(|a: &mut App| a.native.update.dismissed = true);
    Some(
        row()
            .key("sh-update")
            .w_full()
            .h(h)
            .center_y()
            .radius(h / 2.0)
            .fill(crate::ui::button::soft_fill(tk))
            .child(main)
            .child(dismiss),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwards_an_available_update_with_its_trusted_release_url() {
        let r = from_envelope(br#"{"kind":"update","schema_version":1,"data":{"current_version":"0.22.55","latest_version":"0.22.56","update_available":true,"prerelease":false,"release_url":"https://github.com/bitcoinaustria/kassiber/releases/tag/v0.22.56","checked_at":"2026-07-23T08:30:00Z","install_method":"manual","update_command":null}}"#).unwrap();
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
        assert!(from_envelope(br#"{"kind":"update","schema_version":1,"data":{"current_version":"1","latest_version":"2","update_available":true,"prerelease":false,"release_url":"https://example.com/kassiber"}}"#).is_err());
    }

    /// A pressed check without consent answers in the dialog but keeps no result: the sidebar
    /// pill only follows automatic checks.
    #[test]
    fn a_pressed_check_without_consent_answers_but_keeps_no_pill() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut app = crate::app::tests::quiet_app();
        app.settings.prefs.update_checks = false;
        let (_, rx) = channel();
        let job = Job {
            manual: true,
            generation: 0,
            rx,
        };
        let found = AppUpdate {
            current_version: "1.0.0".into(),
            latest_version: Some("1.1.0".into()),
            release_url: Some(format!("{TRUSTED_RELEASE_URL_PREFIX}tag/v1.1.0")),
            update_available: true,
            prerelease: false,
            checked_at: 0,
            newer_unverified: false,
        };
        finish(&mut app, &job, Ok(found.clone()));
        assert!(matches!(
            app.native.update.dialog,
            Some(Dialog::Available { ref latest, .. }) if latest == "1.1.0"
        ));
        assert!(app.native.update.update.is_none());
        assert!(pill(&app, &crate::theme::Tk::new(true, 1.0)).is_none());
        // The schedule's quiet answer without consent is dropped entirely.
        app.native.update.dialog = None;
        let (_, rx) = channel();
        let scheduled = Job {
            manual: false,
            generation: app.native.update.generation,
            rx,
        };
        finish(&mut app, &scheduled, Ok(found));
        assert!(app.native.update.dialog.is_none() && app.native.update.update.is_none());
    }

    #[test]
    fn rejects_unexpected_kinds_and_maps_cli_errors() {
        assert!(from_envelope(b"not json").is_err());
        assert!(from_envelope(br#"{"kind":"status","data":{"current_version":"1","latest_version":"1","update_available":false,"prerelease":false,"release_url":""}}"#).is_err());
        assert!(from_envelope(br#"{"kind":"update","schema_version":1}"#).is_err());
        assert_eq!(
            from_envelope(
                br#"{"kind":"error","error":{"code":"update_checks_disabled","message":"x"}}"#
            )
            .unwrap_err(),
            UpdateError::Disabled
        );
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(
            from_envelope(br#"{"kind":"error","schema_version":1,"error":{"code":"network","message":"GitHub is unreachable","hint":null,"details":null,"retryable":true,"debug":null}}"#).unwrap_err().message(),
            "Could not check for updates: GitHub is unreachable."
        );
        assert_eq!(
            from_envelope(b"   \n").unwrap_err().message(),
            "Could not reach GitHub to check for updates."
        );
        assert_eq!(
            UpdateError::Disabled.message(),
            "GitHub update checks are disabled. Enable them in Settings > Privacy."
        );
    }

    /// The real spawn path against a stand-in CLI that prints a canned envelope: no network.
    #[cfg(unix)]
    #[test]
    fn runs_the_cli_and_caps_its_output() {
        use kassiber_test_support::write_executable;
        let dir = std::env::temp_dir().join(format!("kassiber-rune-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("kassiber");
        write_executable(&fake, "#!/bin/sh\n[ \"$1 $2 $3\" = \"--format json update\" ] || exit 9\nprintf '%s' '{\"kind\":\"update\",\"data\":{\"current_version\":\"0.22.55\",\"latest_version\":\"0.22.56\",\"update_available\":true,\"prerelease\":false,\"release_url\":\"https://github.com/bitcoinaustria/kassiber/releases/tag/v0.22.56\"}}'\n").unwrap();
        let r = run_cli_check(&fake, &dir, None, &[], false).unwrap();
        assert_eq!(r.latest_version.as_deref(), Some("0.22.56"));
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
