//! The Tauri shell's native features (ui-tauri/src-tauri/src/lib.rs and its modules), on Rune:
//!
//! - `menu`: the native menu bar with Tauri's items, accelerators and enabled state;
//! - `deeplink` + `intent`: `kassiber://` links and the menu's intents, with the web's route
//!   and developer-mode guards (`dispatchMenuIntent`);
//! - `instance`: one running app, a relaunch focusing it and handing over its links;
//! - `cli` + `terminal`: the app binary doubling as the `kassiber` CLI, and the terminal
//!   command it installs;
//! - `notify`: OS notifications through the platform's API, fixed texts only;
//! - `update`: the consent-gated update check through the CLI, its dialogs and the sidebar pill;
//! - `verify`: Verify download, the local check of a downloaded release file.
//!
//! `main` wires it: [`early_exit`] and [`claim_instance`] before anything starts, [`install`] on
//! the `rune::App`, [`setup`], [`poll`], [`overlay`] and [`on_key`] in the app's hooks.

pub mod cli;
pub mod commands;
pub mod deeplink;
pub mod instance;
pub mod intent;
pub mod lifecycle;
pub mod menu;
#[cfg(feature = "tooling")]
pub mod metrics;
pub mod notify;
pub mod terminal;
pub mod update;
pub mod verify;

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use rune::{El, KeyEvent, Tx};

use crate::app::App;
use crate::i18n::Lang;
use crate::theme::Tk;
use intent::Intent;

/// RAM-only state (`app.native`).
#[derive(Default)]
pub struct Ui {
    pub find: Option<crate::shell::find::Find>,
    pub commands: Option<commands::Panel>,
    taskbar: rune::TaskbarProgress,
    pub failed_in_background: bool,
    pub hidden: bool,
    deferred_quit: bool,
    pub prompt: Option<lifecycle::Prompt>,
    /// The menu state last handed to Rune.
    pub menu: Option<menu::MenuState>,
    /// Intents from links that arrived before the app knew whether a book is open (a launch
    /// link arrives before the first reads settle), with the app clock of the first.
    pub pending: Vec<Intent>,
    pub pending_since: Option<f64>,
    pub update: Box<update::State>,
    pub verify: verify::State,
}

static HANDLE: OnceLock<rune::AppHandle<App>> = OnceLock::new();
/// Launches another process handed over before the app's handle existed.
static EARLY: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
/// The language Rune's own menu labels take (`rune::set_labels`).
static LABELS_LANG: AtomicU8 = AtomicU8::new(0);

fn encode_lang(lang: Lang) -> u8 {
    match lang {
        Lang::En => 0,
        Lang::De => 1,
        Lang::DeDe => 2,
        Lang::DeCh => 3,
    }
}

fn decode_lang(code: u8) -> Lang {
    match code {
        1 => Lang::De,
        2 => Lang::DeDe,
        3 => Lang::DeCh,
        _ => Lang::En,
    }
}

/// How long a link waits for the first reads before it is handled with what the app knows.
const PENDING_GRACE: f64 = 10.0;

/// A waker for background work (the scanner camera) that queues results for `poll`; None
/// before the app runs (headless runs included).
pub fn waker() -> Option<rune::Waker> {
    let h = HANDLE.get()?.clone();
    Some(std::sync::Arc::new(move || h.wake()))
}

/// Before anything starts: the helper flags and CLI forwarding exit here.
pub fn early_exit() -> Option<i32> {
    cli::early_exit()
}

/// False when a running Kassiber took this launch (`main` returns without a window).
pub fn claim_instance() -> bool {
    instance::claim()
}

/// The menu items, the link hook, and Rune's labels on the app.
pub fn install(app: rune::App<App>) -> rune::App<App> {
    let _ = HANDLE.set(app.handle());
    let lang = crate::persist::launch_language();
    LABELS_LANG.store(encode_lang(lang), Ordering::Relaxed);
    rune::set_labels(|label| {
        menu::rune_label(label, decode_lang(LABELS_LANG.load(Ordering::Relaxed)))
    });
    // Wallet commands stay disabled until the first poll checks the open book.
    let initial = menu::MenuState {
        ai_features: true,
        developer_tools: true,
        has_workspace: true,
        locked: false,
        in_settings: false,
        lang,
        wallet: Default::default(),
    };
    let mut app = app.on_open_url(on_open_url);
    for item in menu::items(&initial) {
        app = app.menu_item(item);
    }
    app
}

/// Shows, restores and focuses the window (Tauri's `show` + `unminimize` + `set_focus`).
pub fn bring_to_front() {
    if let Some(h) = HANDLE.get() {
        #[cfg(target_os = "macos")]
        lifecycle::reopen_hidden();
        h.open();
    }
}

/// `App::on_open_url`: a link the system opened with Kassiber (macOS, Windows), or a later
/// launch's link (Windows, Linux single instance).
fn on_open_url(app: &mut App, url: &str, _tx: &mut Tx) {
    receive(app, url);
    bring_to_front();
}

/// A later launch's arguments (macOS single instance): its links, then the window comes
/// forward, as the single-instance callback does.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub fn relaunched(args: Vec<String>) {
    match HANDLE.get() {
        Some(h) => h.update(move |app: &mut App, _tx: &mut Tx| {
            for link in deeplink::links_in(&args) {
                receive(app, &link);
            }
            bring_to_front();
        }),
        None => EARLY.lock().unwrap_or_else(|p| p.into_inner()).push(args),
    }
}

/// One incoming link: an allowlisted intent waits for the app's state, anything else is
/// refused (and only its size is said).
pub fn receive(app: &mut App, url: &str) {
    match deeplink::intent_for(url) {
        Some(i) => {
            if i == Intent::Action("process-journals")
                && (app.locked || app.switching() || app.native.pending.contains(&i))
            {
                return;
            }
            app.native.pending.push(i);
            app.native.pending_since.get_or_insert(app.clock);
        }
        None => eprintln!(
            "kassiber: ignoring unrecognized deep link {}",
            deeplink::redacted(url)
        ),
    }
}

/// After the scene, before the first frame: launch links (the `--open-url` test path; Linux's
/// launch arguments, which Rune doesn't deliver there), and launches handed over early.
pub fn setup(app: &mut App) {
    let args = rune::extra_args();
    let mut links: Vec<String> = args
        .windows(2)
        .filter(|w| w[0] == "--open-url")
        .map(|w| w[1].clone())
        .collect();
    if cfg!(target_os = "linux") {
        links.extend(deeplink::links_in(&cli::process_args()));
    }
    for l in links {
        receive(app, &l);
    }
    let early = std::mem::take(&mut *EARLY.lock().unwrap_or_else(|p| p.into_inner()));
    for args in early {
        for l in deeplink::links_in(&args) {
            receive(app, &l);
        }
    }
    flush_pending(app);
}

/// Handles waiting links once the app knows whether a book is open.
fn flush_pending(app: &mut App) -> bool {
    if app.native.pending.is_empty() {
        return false;
    }
    let known = app.reads.contains_key("ui.profiles.snapshot") || !app.daemon.is_some();
    let waited = app
        .native
        .pending_since
        .is_some_and(|t| app.clock - t >= PENDING_GRACE);
    if !known && !waited {
        return false;
    }
    app.native.pending_since = None;
    for i in std::mem::take(&mut app.native.pending) {
        if i == Intent::Action("process-journals") {
            lifecycle::ask_journal(app);
        } else {
            intent::dispatch(app, &i);
        }
    }
    true
}

#[test]
fn journal_link_waits_for_book_submission_and_runs_once() {
    let mut app = crate::app::tests::quiet_app();
    app.onboarding.identity = Some(Default::default());
    app.reads.insert(
        "ui.profiles.snapshot".into(),
        crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
    );
    crate::settings::open_section(&mut app, "book");
    app.reports.books.form.page = true;
    app.reports.books.submitting = true;
    receive(&mut app, "kassiber://workflow/process-journals");
    assert!(flush_pending(&mut app));
    assert!(!app.busy.processing);
    lifecycle::confirm(&mut app, &mut Tx::default());
    let mut tx = Tx::default();
    crate::settings::subpage::poll(&mut app, &mut tx);
    assert!(crate::settings::showing(&app));
    assert!(!app.busy.processing);
    app.reports.books.submitting = false;
    crate::settings::subpage::poll(&mut app, &mut tx);
    assert!(!crate::settings::showing(&app));
    assert!(app.busy.processing);
    app.busy.processing = false;
    crate::settings::subpage::poll(&mut app, &mut tx);
    assert!(!app.busy.processing);
}

#[test]
fn navigation_waits_for_the_same_book_and_journal_availability() {
    for case in ["reports", "sync", "processing", "other book"] {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
        );
        crate::settings::open_section(&mut app, "book");
        app.reports.books.form.page = true;
        app.reports.books.submitting = true;
        receive(
            &mut app,
            if case == "reports" {
                "kassiber://reports"
            } else {
                "kassiber://workflow/process-journals"
            },
        );
        assert!(flush_pending(&mut app));
        assert!(!app.busy.processing);
        lifecycle::confirm(&mut app, &mut Tx::default());
        assert!(crate::settings::showing(&app));
        app.reports.books.submitting = false;
        let mut tx = Tx::default();
        if case == "reports" {
            crate::settings::subpage::poll(&mut app, &mut tx);
            assert!(!crate::settings::showing(&app));
            assert_eq!(app.route.path(), "/reports");
            continue;
        }
        app.busy.syncing = case != "processing";
        app.busy.processing = case == "processing";
        crate::settings::subpage::poll(&mut app, &mut tx);
        assert!(crate::settings::showing(&app));
        app.busy.syncing = false;
        app.busy.processing = false;
        if case == "other book" {
            app.reads.insert(
                "ui.profiles.snapshot".into(),
                crate::scene_reply(serde_json::json!({"activeProfileId":"q"}), None),
            );
        }
        crate::settings::subpage::poll(&mut app, &mut tx);
        assert_eq!(app.busy.processing, case != "other book");
        assert_eq!(crate::settings::showing(&app), case == "other book");
    }
}

#[test]
fn busy_journal_link_cannot_close_settings_or_discard_a_draft() {
    for (dirty, busy_before_link) in [(false, true), (true, true), (true, false)] {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
        );
        crate::settings::open_section(&mut app, "bitcoin#addBackend");
        if dirty {
            app.settings.backend.name.text = "Edited".into();
        }
        app.busy.syncing = busy_before_link;
        receive(&mut app, "kassiber://workflow/process-journals");
        assert!(flush_pending(&mut app));
        assert!(!app.busy.processing);
        lifecycle::confirm(&mut app, &mut Tx::default());
        if !busy_before_link {
            assert!(app.settings.discard.is_some());
            app.busy.processing = true;
            crate::settings::subpage::discard_confirmed(&mut app);
        }
        assert!(crate::settings::showing(&app));
        assert!(app.settings.discard.is_none());
        assert!(app.settings.backend.open);
        if dirty {
            assert_eq!(app.settings.backend.name.text, "Edited");
        }
        assert!(
            !app.sent
                .iter()
                .any(|(kind, _)| kind == "ui.journals.process")
        );
        app.busy.syncing = false;
        app.busy.processing = false;
        crate::settings::subpage::poll(&mut app, &mut Tx::default());
        assert_eq!(app.settings.discard.is_some(), !busy_before_link);
        if !busy_before_link {
            assert_eq!(app.settings.backend.name.text, "Edited");
            crate::settings::subpage::discard_confirmed(&mut app);
            assert!(app.busy.processing);
        }
    }
}

#[test]
fn journal_link_respects_settings_drafts_and_runs_in_the_main_window() {
    for choice in ["clean", "cancel", "discard"] {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
        );
        crate::settings::open_section(&mut app, "bitcoin#addBackend");
        if choice != "clean" {
            app.settings.backend.name.text = "Edited".into();
        }
        receive(&mut app, "kassiber://workflow/process-journals");
        assert!(flush_pending(&mut app));
        assert!(!app.busy.processing);
        lifecycle::confirm(&mut app, &mut Tx::default());
        if choice != "clean" {
            assert!(crate::settings::showing(&app));
            assert!(!app.busy.processing);
            if choice == "cancel" {
                crate::settings::back(&mut app);
                assert_eq!(app.settings.backend.name.text, "Edited");
            } else {
                crate::settings::subpage::discard_confirmed(&mut app);
            }
        }
        assert!(!flush_pending(&mut app));
        assert_eq!(crate::settings::showing(&app), choice == "cancel");
        assert_eq!(app.busy.processing, choice != "cancel");
        assert!(!app.busy.syncing);
    }
}

/// Every frame: the menu's state, waiting links, update checks.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = flush_pending(app);
    changed |= lifecycle::poll(app);
    // Cancel Rune's deferred handoff on every dismissal, including backdrop, lock
    // and book reset. Confirming quit consumes the handoff in the same transaction.
    if app.native.deferred_quit && app.native.prompt != Some(lifecycle::Prompt::Quit) {
        app.native.deferred_quit = false;
        tx.cancel_quit();
    }
    if !app.settings.prefs.desktop_notifications
        || app.locked
        || app.settings.fx.window_focused == Some(true)
    {
        app.native.failed_in_background = false;
    }
    let progress = lifecycle::taskbar(app);
    if progress != app.native.taskbar
        && let Some(h) = crate::persist::window::handle()
    {
        h.set_taskbar(rune::Taskbar::new().progress(progress));
        app.native.taskbar = progress;
    }
    if !app.native.pending.is_empty() {
        tx.wake_after(std::time::Duration::from_millis(100));
    }
    let state = menu::MenuState::of(app);
    if app.native.menu != Some(state) {
        LABELS_LANG.store(encode_lang(state.lang), Ordering::Relaxed);
        match HANDLE.get().map(|h| h.set_menu(menu::items(&state))) {
            // Not running yet: try again next frame.
            Some(Err(rune::MenuError::NotRunning)) | None => {
                tx.wake_after(std::time::Duration::from_millis(100))
            }
            Some(_) => app.native.menu = Some(state),
        }
    }
    changed |= update::poll(app, tx);
    changed |= verify::poll(app, tx);
    changed
}

/// Overlays: the update dialog and Verify download.
pub fn overlay(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    if app.daemon_error.is_some()
        && app.daemon.is_some()
        && !app.daemon.running()
        && !app.switching()
    {
        let bar = rune::row()
            .center_y()
            .gap(tk.r(0.75))
            .padding(tk.r(0.75))
            .child(
                rune::text(crate::i18n::t("chrome:desktop.unavailable"))
                    .font(tk.tsm(500.))
                    .color(tk.fg),
            )
            .child(
                crate::ui::outline_button(
                    tk,
                    "service-reconnect",
                    None,
                    &crate::i18n::t("chrome:desktop.retry"),
                )
                .on_press(App::retry_service),
            );
        layer.push(crate::shell::glass(tk, bar).pin(Some(tk.r(1.)), None, None, Some(tk.r(1.))));
    }
    update::dialog(app, tk, layer);
    verify::dialog(app, tk, layer);
    commands::overlay(app, tk, layer);
    lifecycle::overlay(app, tk, layer);
}

/// The end of the key chain: menu accelerators nothing else took.
pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    menu::on_key(app, ev, tx)
}

/// Headless states. The update scenes are SYNTHETIC (no check runs headless): they show what a
/// check that found v0.99.0 leaves behind.
pub static SCENES: &[crate::app::Scene] = &[
    ("native-update-pill", |a| {
        consent_scene(a);
        a.native.update.update = Some(synthetic_update());
    }),
    ("native-update-dialog", |a| {
        consent_scene(a);
        let u = synthetic_update();
        a.native.update.dialog = Some(update::Dialog::available(
            &u,
            u.latest_version.as_deref().unwrap(),
            u.release_url.as_deref().unwrap(),
            Some(verify::scene_installer()),
        ));
        a.native.update.update = Some(u);
    }),
    ("native-update-plain", |a| {
        scene(a, "native-update-dialog");
        a.reads.insert(
            "status".into(),
            crate::scene_reply(serde_json::json!({"database_encrypted": false}), None),
        );
    }),
    ("native-update-changelog", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "changelog");
    }),
    ("native-update-choose", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "choose");
    }),
    ("native-update-progress", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "progress");
    }),
    ("native-update-background", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "background");
    }),
    ("native-update-ready", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "ready");
    }),
    ("native-update-mismatch", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "mismatch");
    }),
    ("native-update-interrupted", |a| {
        scene(a, "native-update-dialog");
        update::scene(a, "interrupted");
    }),
    ("native-update-unverified", |a| {
        consent_scene(a);
        a.native.update.dialog = Some(update::Dialog::Message {
            tone: update::Tone::Warn,
            title: crate::i18n::t("chrome:shell.version.unverifiedTitle"),
            body: crate::i18n::tr("chrome:shell.version.unverified", &[("version", "0.99.0")]),
        });
    }),
    ("native-update-current", |a| {
        consent_scene(a);
        a.native.update.dialog = Some(update::Dialog::Message {
            tone: update::Tone::Good,
            title: crate::i18n::t("chrome:shell.version.currentTitle"),
            body: crate::i18n::tr("chrome:shell.version.current", &[("version", "0.99.0")]),
        });
    }),
    ("native-update-env-disabled", |a| {
        a.native.update.dialog = Some(update::Dialog::Message {
            tone: update::Tone::Warn,
            title: crate::i18n::t("chrome:shell.version.envDisabledTitle"),
            body: crate::i18n::t("chrome:shell.version.envDisabled"),
        });
    }),
    ("native-update-failed", |a| {
        consent_scene(a);
        a.native.update.dialog = Some(update::Dialog::Message {
            tone: update::Tone::Error,
            title: crate::i18n::t("chrome:shell.version.failedTitle"),
            body: crate::i18n::t("chrome:shell.version.checkFailed"),
        });
    }),
    ("native-verify-empty", |a| verify::open(a)),
    ("native-verify-running", |a| {
        verify::open(a);
        a.native.verify.file = Some(synthetic_download());
        // A check that never answers: the scene shows it running.
        let (send, rx) = std::sync::mpsc::channel();
        std::mem::forget(send);
        a.native.verify.job = Some(rx);
    }),
    ("native-verify-verified", |a| {
        verify::open(a);
        a.native.verify.file = Some(synthetic_download());
        a.native.verify.outcome = Some(verify::Outcome::Verified(verify::Verified {
            artifact: verify::scene_installer().into(),
            file: verify::scene_installer().replace('.', " (1)."),
            sha256: "b46be99a55a9c9d0c6d21acf2cf81ea20e819e4ca0fcafa57f75d8009abe1786".into(),
            version: "0.99.0".into(),
            signer_fingerprint: verify::signers()[0].fingerprint.clone(),
            built_in_key: true,
            manifest_source: "update_check".into(),
            newer_than_running: true,
        }));
    }),
    ("native-verify-mismatch", |a| {
        verify::open(a);
        a.native.verify.file = Some(synthetic_download());
        a.native.verify.outcome = Some(verify::Outcome::Refused {
            code: "release_artifact_hash_mismatch".into(),
            message: "SHA-256 mismatch".into(),
        });
    }),
    ("native-verify-install-confirm", |a| {
        scene(a, "native-verify-verified");
        a.native.verify.confirm_install = true;
    }),
    ("native-verify-manual", |a| {
        consent_scene(a);
        a.native.update.update = Some(synthetic_update());
        verify::open(a);
        a.native.verify.manual = Some(verify::Os::Macos);
    }),
    ("native-verify-manual-windows", |a| {
        consent_scene(a);
        a.native.update.update = Some(synthetic_update());
        verify::open(a);
        a.native.verify.manual = Some(verify::Os::Windows);
    }),
    ("native-verify-installer-opened", |a| {
        scene(a, "native-verify-verified");
        a.native.verify.installer_opened = true;
    }),
    ("native-verify-older", |a| {
        scene(a, "native-verify-verified");
        if let Some(verify::Outcome::Verified(v)) = &mut a.native.verify.outcome {
            v.newer_than_running = false;
        }
    }),
    ("native-verify-timed-out", |a| {
        verify::open(a);
        a.native.verify.file = Some(synthetic_download());
        a.native.verify.outcome = Some(verify::Outcome::Refused {
            code: "timed_out".into(),
            message: String::new(),
        });
    }),
    ("native-verify-no-manifest", |a| {
        verify::open(a);
        a.native.verify.file = Some(synthetic_download());
        a.native.verify.outcome = Some(verify::Outcome::Refused {
            code: "release_manifest_not_found".into(),
            message: String::new(),
        });
    }),
];

/// Another scene's state, as the base of a variant.
fn scene(a: &mut App, name: &str) {
    SCENES
        .iter()
        .find(|(n, _)| *n == name)
        .expect("base scene")
        .1(a);
}

/// Consent as the scene's: effects' first-poll read of the consent file is skipped, so the
/// isolated preference file stays untouched.
fn consent_scene(a: &mut App) {
    a.settings.fx.started = true;
    a.settings.prefs.update_checks = true;
}

fn synthetic_download() -> std::path::PathBuf {
    std::path::PathBuf::from("/Users/satoshi/Downloads")
        .join(verify::scene_installer().replace('.', " (1)."))
}

fn synthetic_update() -> update::AppUpdate {
    update::AppUpdate {
        offer_id: "a".repeat(64),
        warning: Some(update::UpgradeWarning::Backup),
        changelog: [
            (update::Section::Added, "chrome:shell.changes.sampleWallet"),
            (update::Section::Added, "chrome:shell.changes.sampleImport"),
            (update::Section::Fixed, "chrome:shell.changes.samplePrice"),
        ]
        .map(|(section, key)| update::Change {
            section,
            text: crate::i18n::t(key),
        })
        .into(),
        current_version: "1.0.0-alpha.8".into(),
        latest_version: Some("1.0.0-alpha.9".into()),
        release_url: Some(
            "https://github.com/bitcoinaustria/kassiber/releases/tag/v1.0.0-alpha.9".into(),
        ),
        update_available: true,
        prerelease: false,
        checked_at: 0,
        newer_unverified: false,
    }
}
