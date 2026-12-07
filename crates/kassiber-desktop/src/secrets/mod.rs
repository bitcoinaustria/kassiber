//! Secrets: the OS credential store, Touch ID, the AI-key bridge and the operator helper — the
//! Tauri shell's `secret_store.rs`, the supervisor's secret-store bridge, the `touch_id_*`
//! commands and `--operator-native-auth`, with the web's Touch ID flows (SettingsScreen.tsx,
//! AppShell.tsx's `unlockApp`/`unlockWithTouchId`, LockScreen.tsx, unlockNotifications.ts).
//!
//! - [`store`]: the store trait, the native store (same crates, versions and item attributes as
//!   Tauri, so its items keep working), the AI-key store policy.
//! - [`biometric`] + [`touch`]: LocalAuthentication and Touch ID credentials.
//! - [`desktop`]: the per-data-root commands and the CLI's stale guard.
//! - [`bridge`]: what the supervisor ([`crate::daemon`]) adds to AI requests and answers on the
//!   daemon's behalf.
//! - [`operator`]: the broker's helper, run from `main` before any window.
//!
//! Keychain work blocks (and Touch ID shows a system sheet), so every command runs on a worker
//! thread; the UI polls its outcome. Passphrases travel in `Zeroizing` buffers, are never put in
//! logs, toasts or scene names, and are not kept after the step that needed them.
//!
//! Signed-build-only: the protected (biometry-bound) Keychain items, operator Touch ID and the
//! production AI-key default need the Developer ID build with the provisioning profile and the
//! `6Q4R2C3GJK.at.bitcoinaustria.kassiber` Keychain group (docs/reference/macos-release.md).
//! Other builds take the paths the Tauri preview builds take: the app-gated login-Keychain copy
//! for desktop Touch ID, "unavailable" for operator Touch ID, SQLCipher for new AI keys.

pub mod biometric;
pub mod bridge;
pub mod desktop;
pub mod operator;
pub mod store;
pub mod touch;
pub mod words;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tr};
use biometric::Biometric;
use store::SecretStore;
use touch::{Keychain, TouchIdPassphraseStatus};

// ---- The platform ---------------------------------------------------------------------------

/// The stores the commands run against: the OS ones, or a scripted fake (scenes).
pub struct Backend {
    pub store: Arc<dyn SecretStore>,
    pub bio: Arc<dyn Biometric>,
    /// A Mac (Touch ID exists as a feature here at all).
    pub macos: bool,
}

impl Backend {
    fn keychain(&self) -> Keychain<'_> {
        Keychain {
            store: &*self.store,
            bio: &*self.bio,
            macos: self.macos,
        }
    }

    fn native() -> Backend {
        // Headless runs (snapshots, scripts, the eval tools) and unit tests never reach the OS
        // Keychain or LocalAuthentication: without a scene's fake they see an empty store and no
        // Touch ID. (A test once read the developer's real enrollment and started an unlock.)
        if cfg!(test) || rune::tooling::headless_run().is_some() {
            let mem = store::MemoryStore::new(store::SecretStoreAvailability::Unavailable {
                reason: "headless".into(),
            });
            return Backend {
                store: Arc::new(mem),
                bio: Arc::new(biometric::Unsupported),
                macos: cfg!(target_os = "macos"),
            };
        }
        #[cfg(target_os = "macos")]
        let bio: Arc<dyn Biometric> = Arc::new(biometric::Native);
        #[cfg(not(target_os = "macos"))]
        let bio: Arc<dyn Biometric> = Arc::new(biometric::Unsupported);
        Backend {
            store: Arc::new(store::NativeSecretStore),
            bio,
            macos: cfg!(target_os = "macos"),
        }
    }
}

static OVERRIDE: OnceLock<Mutex<Option<Arc<Backend>>>> = OnceLock::new();

fn backend() -> Arc<Backend> {
    OVERRIDE
        .get_or_init(Default::default)
        .lock()
        .expect("backend")
        .clone()
        .unwrap_or_else(|| Arc::new(Backend::native()))
}

/// Scenes: run the Touch ID commands against `b` instead of the OS (process-wide).
pub fn use_backend(b: Backend) {
    *OVERRIDE
        .get_or_init(Default::default)
        .lock()
        .expect("backend") = Some(Arc::new(b));
}

/// `canUseTouchIdPassphraseUnlock`: the signed desktop app on a Mac (the protected Keychain
/// needs the release's Keychain group; other builds offer no Touch ID).
pub fn touch_id_supported() -> bool {
    let b = backend();
    b.macos && b.bio.entitled()
}

/// A Mac build without the release's Keychain group (unsigned, ad-hoc, development): Touch ID
/// is there, but only in the signed app.
pub fn touch_id_signed_only() -> bool {
    let b = backend();
    b.macos && !b.bio.entitled()
}

// ---- State ----------------------------------------------------------------------------------

/// `app.secrets`.
pub struct Ui {
    /// The new passphrase of each `ui.secrets.change_passphrase` in flight, oldest first: the
    /// Touch ID update stores the one that encrypted the database, not the editable field.
    pub changing_to: std::collections::VecDeque<Zeroizing<String>>,
    /// The last Touch ID status (None: not asked, not encrypted, or not a Mac).
    pub status: Option<TouchIdPassphraseStatus>,
    pub status_pending: bool,
    /// The Settings enrollment runs (unlock, save, and on failure the cleanup).
    pub enroll_pending: bool,
    /// A Touch ID unlock's daemon request is out (`app.unlock`); what follows it.
    inflight: Option<Inflight>,
    /// A passphrase unlock that also saves the passphrase for Touch ID, once it succeeds.
    remember: Option<Remember>,
    /// The launch lock may still start Touch ID by itself (`touchIdAutoPromptPending`).
    pub auto_prompt_pending: bool,
    /// The app-level conditions (`touch-id.off`, `unlock.credential-remains`).
    pub touch_off: Option<String>,
    pub credential_remains: Vec<String>,
    /// "Forget all" collects the Touch ID removal's error before the CLI's.
    forget_all_errors: Option<Vec<String>>,
    /// What the status depends on, as last seen: status reads follow its changes.
    seen: Option<Seen>,
    /// The data root of the book the daemon serves, in its own word: its `status`, or its unlock
    /// challenge while locked. It names the Keychain account; a book reset forgets it.
    daemon_root: Option<String>,
    /// The outstanding root lookup: its id (a book reset can drop it unanswered; `poll` asks
    /// again) and the ticket its answer is delivered to while this state holds it.
    root_lookup: Option<(String, crate::app::Ticket)>,
    /// Keychain commands that wait for the daemon to name the book: a passphrase is never
    /// saved, read or removed under a guessed (default) book.
    deferred: Vec<Job>,
    /// The books (`persist::model::book_key`) whose lock screen already offered Touch ID and
    /// got an answer: it is offered once per book, then only Settings sets it up.
    pub asked: BookSet,
    /// The books (`persist::model::book_key`) saved for Touch ID as far as this app knows. One
    /// whose credential is now missing or stale (changed elsewhere, refused, gone with a
    /// fingerprint change) is offered again, already on, until saved, declined or forgotten.
    pub saved: BookSet,
    /// The book (key) whose saved passphrase the Keychain refused to hand back although it is
    /// there (an item a fingerprint change invalidated, say): offered as a repair, already on,
    /// instead of the Touch ID button that cannot work.
    unusable: Option<String>,
    /// The book whose lock screen showed the offer for the unlock in flight, and whether that
    /// offer was a repair: answered once that unlock succeeds.
    answering: Option<(String, bool)>,
    outbox: Arc<Mutex<Vec<Done>>>,
    running: usize,
}

impl Default for Ui {
    fn default() -> Self {
        Ui {
            changing_to: Default::default(),
            status: None,
            status_pending: false,
            enroll_pending: false,
            inflight: None,
            remember: None,
            auto_prompt_pending: true,
            touch_off: None,
            credential_remains: Vec::new(),
            forget_all_errors: None,
            seen: None,
            daemon_root: None,
            root_lookup: None,
            deferred: Vec::new(),
            asked: Default::default(),
            saved: Default::default(),
            unusable: None,
            answering: None,
            outbox: Arc::default(),
            running: 0,
        }
    }
}

/// What the Touch ID status depends on.
#[derive(Clone, PartialEq, Eq)]
struct Seen {
    locked: bool,
    settings_open: bool,
    encrypted: bool,
    /// The data root the status is for.
    root: Option<String>,
}

fn seen_now(app: &App) -> Seen {
    Seen {
        locked: app.locked,
        settings_open: app.shell.settings_open,
        encrypted: encrypted(app),
        root: book_root(app),
    }
}

/// The book the commands are for, by data root (`touchIdDataRoot`): a book waiting to open on
/// the lock screen, else the one the daemon says it serves. None until the daemon said so
/// (after a launch or a book reset); then the commands wait for its answer.
fn book_root(app: &App) -> Option<String> {
    pending_root(app).or_else(|| app.secrets.daemon_root.clone())
}

/// Book keys in the order they were last marked, capped at `persist::model::MAX_BOOKS`: the
/// one marked longest ago goes first, never the newest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookSet(Vec<String>);

impl BookSet {
    pub fn from_keys(keys: impl IntoIterator<Item = String>) -> Self {
        let mut set = BookSet::default();
        for k in keys {
            set.insert(k);
        }
        set
    }

    pub fn keys(&self) -> &[String] {
        &self.0
    }

    pub fn contains(&self, key: &str) -> bool {
        self.0.iter().any(|k| k == key)
    }

    pub fn insert(&mut self, key: String) {
        self.0.retain(|k| *k != key);
        self.0.push(key);
        while self.0.len() > crate::persist::model::MAX_BOOKS {
            self.0.remove(0);
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.0.retain(|k| k != key);
    }
}

struct Inflight {
    /// The passphrase came from the pre-migration account: re-save it under the current one.
    migrate: Option<(String, String, bool, Zeroizing<String>)>,
}

struct Remember {
    passphrase: Zeroizing<String>,
    stale_generation: Option<String>,
    data_root: Option<String>,
}

#[derive(Clone)]
enum StoreOrigin {
    Enroll,
    LockRemember,
    ChangePassphrase,
    /// Setup's "Use Touch ID" after the encrypted database was created: best effort, as Settings
    /// can enroll later.
    Setup,
}

#[derive(Clone)]
enum ForgetOrigin {
    /// Settings → Forget.
    Settings,
    /// Settings → Forget all saved unlock methods (the CLI's follows).
    ForgetAll,
    /// Cleanup after a failure; then the status is read again and `then` runs.
    Cleanup(Then),
}

#[derive(Clone)]
enum Then {
    Nothing,
    /// The enrollment failed with this text.
    EnrollError(String),
}

enum Job {
    Status,
    Store {
        passphrase: Zeroizing<String>,
        stale_generation: Option<String>,
        origin: StoreOrigin,
    },
    Forget {
        origin: ForgetOrigin,
    },
    Unlock,
    Migrate {
        account: String,
        legacy: String,
        cli_owns_legacy: bool,
        passphrase: Zeroizing<String>,
    },
}

/// A finished command and the book (data root) it ran for. A result for another book than the
/// current one changes nothing on screen: it would describe, enroll or unlock the wrong books.
struct Done {
    root: Option<String>,
    outcome: Outcome,
}

enum Outcome {
    Status(Result<TouchIdPassphraseStatus, String>),
    Store(StoreOrigin, Result<TouchIdPassphraseStatus, String>),
    Forget(ForgetOrigin, Result<TouchIdPassphraseStatus, String>),
    Unlock(Result<desktop::UnlockFetch, String>),
    Migrate(Result<(), String>),
}

/// The book waiting to open on the lock screen.
fn pending_root(app: &App) -> Option<String> {
    app.lock
        .pending_project
        .as_ref()
        .and_then(|p| p["data_root"].as_str())
        .filter(|r| !r.trim().is_empty())
        .map(str::to_owned)
}

fn spawn(app: &mut App, job: Job) {
    spawn_for(app, book_root(app), job);
}

fn spawn_for(app: &mut App, root: Option<String>, job: Job) {
    // Which book the daemon serves is not known yet: ask the daemon first, then run.
    let root = root.or_else(|| book_root(app));
    if root.is_none() && !matches!(job, Job::Status) && ask_for_root(app) {
        app.secrets.deferred.push(job);
        return;
    }
    spawn_now(app, root, job);
}

fn spawn_now(app: &mut App, root: Option<String>, job: Job) {
    let outbox = app.secrets.outbox.clone();
    app.secrets.running += 1;
    let work = move || {
        let b = backend();
        let kc = b.keychain();
        let scope = desktop::scope_for_data_root(root.as_deref(), None);
        let outcome = match job {
            Job::Status => Outcome::Status(desktop::status_command(&kc, &scope)),
            Job::Store {
                passphrase,
                stale_generation,
                origin,
            } => Outcome::Store(
                origin,
                desktop::store_command(&kc, &scope, &passphrase, stale_generation.as_deref()),
            ),
            Job::Forget { origin } => Outcome::Forget(origin, desktop::forget_command(&kc, &scope)),
            Job::Unlock => Outcome::Unlock(desktop::unlock_fetch(&kc, &scope)),
            Job::Migrate {
                account,
                legacy,
                cli_owns_legacy,
                passphrase,
            } => Outcome::Migrate(desktop::unlock_follow_migration(
                &kc,
                &account,
                &legacy,
                cli_owns_legacy,
                &passphrase,
            )),
        };
        outbox.lock().expect("outbox").push(Done { root, outcome });
    };
    if std::thread::Builder::new()
        .name("kassiber-secrets".into())
        .spawn(work)
        .is_err()
    {
        app.secrets.running -= 1;
    }
}

// ---- Per frame ------------------------------------------------------------------------------

fn encrypted(app: &App) -> bool {
    app.encrypted || crate::settings::security::encrypted(app)
}

/// Applies finished commands, reads the status when a surface that shows it appears, and starts
/// the launch lock's Touch ID prompt.
pub fn poll(app: &mut App, tx: &mut rune::Tx) -> bool {
    let mut changed = apply_outcomes(app);
    changed |= recover_orphaned_lookup(app);
    let now = seen_now(app);
    if app.secrets.seen.as_ref() != Some(&now) {
        let before = app.secrets.seen.replace(now.clone());
        let became = |was: Option<bool>, is: bool| is && was != Some(true);
        // Another book (a switch, or a book waiting on the lock screen) has its own enrollment.
        let moved = |b: &Seen| b.encrypted != now.encrypted || b.root != now.root;
        // Another book's enrollment must not drive this one's controls while its read runs.
        if before.as_ref().is_some_and(|b| b.root != now.root) {
            app.secrets.status = None;
            // Opening another book that asks for its passphrase: the user just asked for it, so
            // Touch ID may prompt by itself as at launch (once its status says it can).
            if now.locked && pending_root(app).is_some() {
                app.secrets.auto_prompt_pending = true;
            }
        }
        if became(before.as_ref().map(|b| b.locked), now.locked)
            || became(before.as_ref().map(|b| b.settings_open), now.settings_open)
            || (before.as_ref().is_some_and(moved) && (now.locked || now.settings_open))
        {
            refresh_status(app);
            changed = true;
        }
    }
    changed |= auto_prompt(app);
    if app.secrets.running > 0 {
        tx.wake_after(Duration::from_millis(50));
    }
    changed
}

fn apply_outcomes(app: &mut App) -> bool {
    let done: Vec<Done> = std::mem::take(&mut *app.secrets.outbox.lock().expect("outbox"));
    let any = !done.is_empty();
    for d in done {
        app.secrets.running = app.secrets.running.saturating_sub(1);
        // While the daemon switches books (`App::switching`) the visible book is not yet the
        // one requests reach: nothing is applied or sent then either.
        if d.root == book_root(app) && !app.switching() {
            apply(app, d.outcome);
        } else {
            superseded(app, d.outcome);
        }
    }
    any
}

/// Scenes: waits for the running commands and applies them (up to `timeout`).
pub fn settle(app: &mut App, timeout: Duration) {
    let until = std::time::Instant::now() + timeout;
    while app.secrets.running > 0 && std::time::Instant::now() < until {
        if !apply_outcomes(app) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    apply_outcomes(app);
}

/// A command that finished for another book than the current one (switched meanwhile): only
/// what the screen waits on ends, and nothing is applied, sent or removed for the new book.
fn superseded(app: &mut App, o: Outcome) {
    let changed = t("settings:touchId.bookChanged");
    match o {
        // The switch started the read for the current book.
        Outcome::Status(_) => {}
        Outcome::Store(origin, _) => {
            if matches!(origin, StoreOrigin::Enroll) {
                app.secrets.enroll_pending = false;
                app.settings.dialog.touch_error = Some(changed);
            }
        }
        Outcome::Forget(origin, r) => match origin {
            ForgetOrigin::ForgetAll => {
                // The CLI's cleanup would run against the new book: it is not sent.
                let mut errors = app.secrets.forget_all_errors.take().unwrap_or_default();
                if let Err(e) = r {
                    let e = shown(app, e);
                    errors.push(e);
                }
                errors.push(changed);
                record_credential_remains(app, errors);
            }
            ForgetOrigin::Cleanup(Then::EnrollError(error)) => {
                app.secrets.enroll_pending = false;
                app.settings.dialog.touch_error = Some(error);
            }
            ForgetOrigin::Settings | ForgetOrigin::Cleanup(Then::Nothing) => {}
        },
        // The passphrase is for the other book: it is dropped, never sent to this one.
        Outcome::Unlock(_) => {
            if app.locked && app.lock.touch_submitting {
                app.lock.touch_submitting = false;
                app.lock.error = Some(t("chrome:lock.touchIdFailed"));
                app.lock.passphrase.focused = true;
            }
        }
        Outcome::Migrate(r) => {
            if let Err(e) = r {
                log_warning(app, e);
            }
        }
    }
}

fn apply(app: &mut App, o: Outcome) {
    match o {
        Outcome::Status(r) => {
            app.secrets.status_pending = false;
            let s = r.unwrap_or_else(failed_status);
            set_status(app, s);
        }
        Outcome::Store(origin, r) => stored(app, origin, r),
        Outcome::Forget(origin, r) => forgotten(app, origin, r),
        Outcome::Unlock(r) => fetched(app, r),
        Outcome::Migrate(r) => {
            if let Err(e) = r {
                // As the Tauri shell: reported, never fatal (the books are already open).
                log_warning(app, e);
            }
        }
    }
}

/// A status read that failed (`refreshTouchIdStatus`'s catch).
fn failed_status(reason: String) -> TouchIdPassphraseStatus {
    TouchIdPassphraseStatus {
        platform: store::SecretStorePlatform::Macos,
        available: false,
        configured: false,
        stale: false,
        reason: Some(reason),
        stale_generation: None,
        held: false,
    }
}

/// `refreshTouchIdStatus`: nothing to ask unless the books are encrypted on a Mac.
pub fn refresh_status(app: &mut App) {
    if !encrypted(app) || !touch_id_supported() {
        app.secrets.status = None;
        app.secrets.status_pending = false;
        return;
    }
    app.secrets.status_pending = true;
    // Which book the daemon serves is its own answer (`status` answers locked or not); the
    // read starts with it (`on_reply`).
    if book_root(app).is_none() && ask_for_root(app) {
        return;
    }
    spawn(app, Job::Status);
}

/// Asks the daemon which book it serves, unless that is known or already asked: `status` while
/// the app is open; behind the lock (where nothing may read the book) a `daemon.unlock` without
/// a passphrase, whose challenge names the book and opens nothing. Only an encrypted book is
/// asked behind the lock: a plaintext one would open on that unlock. True while the answer is
/// outstanding (the caller waits for it).
fn ask_for_root(app: &mut App) -> bool {
    if book_root(app).is_some() || (app.locked && !app.encrypted) {
        return false;
    }
    if app.secrets.root_lookup.is_none() {
        let kind = if app.locked {
            "daemon.unlock"
        } else {
            "status"
        };
        app.secrets.root_lookup = Some(app.send_ticket_id(kind, Value::Null, TAG_ROOT));
    }
    true
}

/// A book reset drops pending requests unanswered (`App::reset_book_state`): a lookup that was
/// dropped is asked again (or, if a switch named the book meanwhile, the waiting
/// commands run), rather than waiting for an answer that never comes.
fn recover_orphaned_lookup(app: &mut App) -> bool {
    let dropped = app
        .secrets
        .root_lookup
        .as_ref()
        .is_some_and(|(id, _)| !app.pending.contains_key(id));
    if !dropped {
        return false;
    }
    app.secrets.root_lookup = None;
    if !ask_for_root(app) {
        root_answered(app);
    }
    true
}

/// The daemon named its book, or could not: the status read and the deferred commands run for
/// that book. When nobody named one, nothing runs: a passphrase is never saved, read or removed,
/// and no book's Touch ID state is shown, for a book nobody named.
fn root_answered(app: &mut App) {
    app.secrets.root_lookup = None;
    let root = book_root(app);
    for job in std::mem::take(&mut app.secrets.deferred) {
        if root.is_some() {
            spawn_now(app, root.clone(), job);
        } else {
            dropped(app, job);
        }
    }
    if app.secrets.status_pending {
        if root.is_some() {
            spawn_now(app, root, Job::Status);
        } else {
            app.secrets.status_pending = false;
            app.secrets.status = None;
        }
    }
}

/// A command that cannot run for the book it was meant for (the books changed, or nobody could
/// name them): only what the screen waits on ends, said as "the books changed".
fn dropped(app: &mut App, job: Job) {
    let changed = t("settings:touchId.bookChanged");
    match job {
        Job::Status => {}
        Job::Store { origin, .. } => match origin {
            StoreOrigin::Enroll => {
                app.secrets.enroll_pending = false;
                app.settings.dialog.touch_error = Some(changed);
            }
            // Setup's, the lock screen's or a passphrase change's save: nobody waits on a
            // screen for it, so the condition says it did not happen.
            _ => {
                log_warning(
                    app,
                    "touch-id: a save was dropped, the books changed".into(),
                );
                record_touch_off(app, t("settings:touchId.notSaved"));
            }
        },
        Job::Forget { origin } => match origin {
            ForgetOrigin::ForgetAll => {
                let mut errors = app.secrets.forget_all_errors.take().unwrap_or_default();
                errors.push(changed);
                record_credential_remains(app, errors);
            }
            ForgetOrigin::Settings => record_credential_remains(app, vec![changed]),
            ForgetOrigin::Cleanup(Then::EnrollError(error)) => {
                app.secrets.enroll_pending = false;
                app.settings.dialog.touch_error = Some(error);
            }
            ForgetOrigin::Cleanup(Then::Nothing) => {}
        },
        Job::Unlock => {
            if app.lock.touch_submitting {
                app.lock.touch_submitting = false;
                app.lock.error = Some(t("chrome:lock.touchIdFailed"));
                app.lock.passphrase.focused = true;
            }
        }
        Job::Migrate { .. } => log_warning(
            app,
            "touch-id: a migration was dropped, the books changed".into(),
        ),
    }
}

/// `App::reset_book_state`: requests in flight for the books just left are orphaned, so what
/// waits on them ends here. Passphrases submitted for those books (a passphrase change whose
/// answer will never come) are dropped, never applied to the next books; deferred commands are
/// dropped too; an enrollment waiting for its verification ends.
pub fn book_reset(app: &mut App) {
    app.secrets.changing_to.clear();
    // Another book, or the same one locked: the daemon names it again, to a new lookup.
    app.secrets.daemon_root = None;
    app.secrets.root_lookup = None;
    // Its verification (`settings.touch_unlock`) was orphaned with the rest.
    app.secrets.enroll_pending = false;
    for job in std::mem::take(&mut app.secrets.deferred) {
        dropped(app, job);
    }
}

/// The root lookup's tag. Its answer reaches `on_reply` only through the lookup's ticket; one
/// a lock's challenge swallows has already named the book (`note_daemon_root`), and `poll`
/// finishes the lookup (`recover_orphaned_lookup`).
const TAG_ROOT: &str = "secrets.root";

/// Every terminal answer, whoever asked: the daemon's `status` and its unlock challenge
/// (`auth_required` with scope `unlock_database`) name the data root of the book it serves.
pub fn note_daemon_root(app: &mut App, rec_kind: &str, envelope: &Value) {
    let data = &envelope["data"];
    match rec_kind {
        "status" => note_status_root(app, data),
        "auth_required" if data["scope"] == "unlock_database" => note_status_root(app, data),
        _ => {}
    }
}

/// A status payload's `data_root` (also the one `daemon.unlock` answers with, after the
/// unlock's reset).
pub fn note_status_root(app: &mut App, status: &Value) {
    if let Some(root) = status["data_root"]
        .as_str()
        .filter(|root| !root.trim().is_empty())
    {
        app.secrets.daemon_root = Some(root.to_owned());
    }
}

/// A native Touch ID or Keychain failure the screen words generically: its detail goes to the
/// RAM log ring (Logs, support bundles), past the secret floor (LockScreen's
/// `logRejectedUnlock`). Never a passphrase: these are OS error texts.
fn log_warning(app: &mut App, msg: String) {
    use crate::reports::diag::logstore::Record;
    app.reports.diag.logs.store.emit(Record {
        id: String::new(),
        ts: String::new(),
        level: "warning".into(),
        module: "touch-id".into(),
        file: "secrets/mod.rs".into(),
        line: 0,
        msg,
        fields: Vec::new(),
    });
}

// ---- Conditions -------------------------------------------------------------------------------

/// `recordTouchIdOff`.
fn record_touch_off(app: &mut App, reason: String) {
    app.secrets.touch_off = Some(reason);
    app.toast(
        ToastTone::Warning,
        &t("chrome:notifications.condition.touchIdOff.title"),
        None,
        Some("touch-id.off"),
    );
}

fn resolve_touch_off(app: &mut App) {
    app.secrets.touch_off = None;
}

/// `recordUnlockCredentialRemains`.
fn record_credential_remains(app: &mut App, reasons: Vec<String>) {
    app.secrets.credential_remains = reasons;
    app.toast(
        ToastTone::Warning,
        &t("chrome:notifications.condition.unlockCredentialRemains.title"),
        None,
        Some("unlock.credential-remains"),
    );
}

/// The notification center's app-level conditions: (code, title, body, details, action label).
pub fn conditions(app: &App) -> Vec<(&'static str, String, String, Vec<String>, String)> {
    let mut out = Vec::new();
    if let Some(reason) = &app.secrets.touch_off {
        out.push((
            "touch-id.off",
            t("chrome:notifications.condition.touchIdOff.title"),
            t("chrome:notifications.condition.touchIdOff.body"),
            vec![safe_message(reason)],
            t("chrome:notifications.condition.touchIdOff.action"),
        ));
    }
    if !app.secrets.credential_remains.is_empty() {
        out.push((
            "unlock.credential-remains",
            t("chrome:notifications.condition.unlockCredentialRemains.title"),
            t("chrome:notifications.condition.unlockCredentialRemains.body"),
            app.secrets
                .credential_remains
                .iter()
                .map(|r| safe_message(r))
                .collect(),
            t("chrome:notifications.action.openSecurity"),
        ));
    }
    out
}

/// The condition's one action: Settings → Security, at the Touch ID row.
pub fn open_security(app: &mut App) {
    crate::settings::open_section(app, "security#biometricUnlock");
}

/// `safeMessage`: details pass the secret floor and stay short.
fn safe_message(text: &str) -> String {
    let s = crate::daemon::redact(text.trim());
    if s.chars().count() > 240 {
        format!("{}…", s.chars().take(239).collect::<String>())
    } else {
        s
    }
}

// ---- Settings → Security --------------------------------------------------------------------

/// Settings' Refresh button.
pub fn settings_refresh(app: &mut App) {
    refresh_status(app);
}

/// Settings' Forget button (`forgetTouchIdUnlock`): no confirmation, as the web.
pub fn settings_forget(app: &mut App) {
    spawn(
        app,
        Job::Forget {
            origin: ForgetOrigin::Settings,
        },
    );
}

/// The enrollment page's submit (`onEnrollTouchId`), after the field check: the daemon verifies
/// the passphrase first.
pub fn enroll_submit(app: &mut App) {
    app.secrets.enroll_pending = true;
    app.settings.dialog.touch_error = None;
    let mut args =
        json!({"auth_response": {"passphrase_secret": app.settings.dialog.touch_pass.text}});
    if app.daemon.launch.explicit_root {
        args["require_existing_project"] = json!(true);
    }
    crate::settings::send(app, "daemon.unlock", args, "settings.touch_unlock");
}

/// The enrollment's daemon answer: save the verified passphrase for Touch ID.
pub fn enroll_unlocked(app: &mut App, r: &Reply) {
    if r.error.is_some() || r.kind != "daemon.unlock" {
        enroll_failed(app, t("settings:touchIdEnroll.errorUnlock"));
        return;
    }
    let passphrase = Zeroizing::new(app.settings.dialog.touch_pass.text.clone());
    let stale_generation = app
        .secrets
        .status
        .as_ref()
        .and_then(|s| s.stale_generation.clone());
    spawn(
        app,
        Job::Store {
            passphrase,
            stale_generation,
            origin: StoreOrigin::Enroll,
        },
    );
}

/// Setup asked for Touch ID: save the passphrase that just encrypted the new books.
pub fn enroll_after_setup(app: &mut App, passphrase: Zeroizing<String>) {
    if !touch_id_supported() || passphrase.is_empty() {
        return;
    }
    spawn(
        app,
        Job::Store {
            passphrase,
            stale_generation: None,
            origin: StoreOrigin::Setup,
        },
    );
}

/// The catch of `onEnrollTouchId`: the partial enrollment removed, status re-read.
fn enroll_failed(app: &mut App, error: String) {
    spawn(
        app,
        Job::Forget {
            origin: ForgetOrigin::Cleanup(Then::EnrollError(error)),
        },
    );
}

/// After `ui.secrets.change_passphrase` succeeded: an enrolled Touch ID follows the new
/// passphrase (`shouldRefreshTouchIdPassphrase`).
pub fn passphrase_changed(app: &mut App, r: &Reply) {
    // The passphrase this change submitted (taken in any case, so the queue stays in step).
    let Some(passphrase) = app.secrets.changing_to.pop_front() else {
        return;
    };
    if !(touch_id_supported() && app.secrets.status.as_ref().is_some_and(|s| s.configured)) {
        return;
    }
    let stale_generation = r.data["desktop_biometric_stale_generation"]
        .as_str()
        .map(str::to_owned);
    spawn(
        app,
        Job::Store {
            passphrase,
            stale_generation,
            origin: StoreOrigin::ChangePassphrase,
        },
    );
}

/// "Forget all saved unlock methods", confirmed: the desktop Touch ID entry first, then the
/// CLI's remembered unlock (`forgetAllSavedUnlockMethods`).
pub fn forget_all(app: &mut App) {
    app.secrets.forget_all_errors = Some(Vec::new());
    if touch_id_supported() {
        spawn(
            app,
            Job::Forget {
                origin: ForgetOrigin::ForgetAll,
            },
        );
    } else {
        forget_cli(app);
    }
}

fn forget_cli(app: &mut App) {
    crate::settings::send(
        app,
        "ui.secrets.forget_cli_unlock",
        json!({}),
        "settings.forget_cli",
    );
}

/// The CLI's answer to "Forget all": every collected error, or the success note.
pub fn forget_all_done(app: &mut App, r: &Reply) {
    let mut errors = app.secrets.forget_all_errors.take().unwrap_or_default();
    match &r.error {
        Some(e) => errors.push(e.clone()),
        None if r.data["cli_credential_deleted"].as_bool() == Some(false)
            || r.data["legacy_credential_deleted"].as_bool() == Some(false) =>
        {
            errors.push(t("settings:touchId.forgetAllCredentialWarning"))
        }
        None => {}
    }
    // A build without Touch ID removed only the CLI's unlock: the signed app's record of this
    // book (which offers a broken Touch ID again) is not its to clear.
    if touch_id_supported() {
        forgotten_for_this_book(app);
    }
    refresh_status(app);
    if !errors.is_empty() {
        record_credential_remains(app, errors);
        return;
    }
    // Nothing is saved any more: neither a leftover nor a Touch ID waiting to come back.
    app.secrets.credential_remains.clear();
    resolve_touch_off(app);
    app.toast(
        ToastTone::Success,
        &t("settings:touchId.forgetAllTitle"),
        // A build without Touch ID (development, unsigned) removed only the CLI's unlock; the
        // signed app's Touch ID is that app's to remove.
        Some(t(if touch_id_supported() {
            "settings:touchId.forgetAllBody"
        } else {
            "settings:touchId.forgetAllBodyCli"
        })),
        Some("touch-id.forget-all"),
    );
}

fn stored(app: &mut App, origin: StoreOrigin, r: Result<TouchIdPassphraseStatus, String>) {
    match origin {
        StoreOrigin::Enroll => {
            let status = match r {
                Ok(s) => s,
                Err(e) => {
                    let e = if e.is_empty() {
                        t("settings:touchIdEnroll.errorGeneric")
                    } else {
                        shown(app, e)
                    };
                    return enroll_failed(app, e);
                }
            };
            let configured = status.configured;
            let reason = status.reason.clone();
            set_status(app, status);
            if !configured {
                return enroll_failed(app, not_set_up(reason));
            }
            saved_for_this_book(app);
            app.secrets.enroll_pending = false;
            app.settings.dialog.touch_pass = rune::TextEdit::new("");
            app.settings.dialog.touch_open = false;
            app.settings.sub = None;
            resolve_touch_off(app);
            app.toast(
                ToastTone::Success,
                &t("settings:touchIdEnroll.notifyTitle"),
                Some(t("settings:touchIdEnroll.notifyBody")),
                Some("touch-id.enroll"),
            );
        }
        StoreOrigin::Setup => match r {
            Ok(s) => {
                let configured = s.configured;
                set_status(app, s);
                if configured {
                    saved_for_this_book(app);
                }
            }
            // Not fatal (the books exist); Settings → Security can set it up later.
            Err(e) => log_warning(app, format!("Touch ID was not set up during setup: {e}")),
        },
        StoreOrigin::ChangePassphrase => {
            let failure = match r {
                Ok(s) if s.configured => {
                    set_status(app, s);
                    None
                }
                Ok(s) => {
                    let reason = s.reason.clone();
                    set_status(app, s);
                    Some(not_set_up(reason))
                }
                Err(e) => Some(if e.is_empty() {
                    t("settings:touchId.disabledBody")
                } else {
                    shown(app, e)
                }),
            };
            if let Some(f) = failure {
                // The old passphrase no longer opens the books; the book stays `saved`, so the
                // next lock offers Touch ID again, already on.
                spawn(
                    app,
                    Job::Forget {
                        origin: ForgetOrigin::Cleanup(Then::Nothing),
                    },
                );
                record_touch_off(app, f);
            }
        }
        StoreOrigin::LockRemember => match r {
            Ok(s) => {
                let (configured, reason) = (s.configured, s.reason.clone());
                set_status(app, s);
                if !configured {
                    let why = match reason {
                        Some(reason) => tr(
                            "chrome:lock.touchIdNotSavedReason",
                            &[("reason", &reason_text(&reason))],
                        ),
                        None => t("chrome:lock.touchIdNotSavedKeychain"),
                    };
                    record_touch_off(app, why);
                    return;
                }
                resolve_touch_off(app);
                saved_for_this_book(app);
            }
            Err(e) => {
                let e = if e.is_empty() {
                    t("chrome:lock.touchIdNotAcceptedKeychain")
                } else {
                    shown(app, e)
                };
                record_touch_off(app, e);
                refresh_status(app);
            }
        },
    }
}

/// A Touch ID failure as the screen shows it: in the user's language when this app wrote it
/// (`words`), its English detail kept in the log; macOS's own localized text as it is.
fn shown(app: &mut App, e: String) -> String {
    match words::translated(&e) {
        Some(text) => {
            log_warning(app, e);
            text
        }
        None => e,
    }
}

/// Every status the app keeps goes through here. The reason stays as written and is translated
/// where it is shown (`reason_text`), so a language change applies at once; the English detail
/// of a failure this app wrote goes to the log. A held credential marks the book `saved`, so
/// its loss later (a fingerprint change) is offered as a repair, across launches.
fn set_status(app: &mut App, s: TouchIdPassphraseStatus) {
    if let Some(reason) = &s.reason
        && words::translated(reason).is_some()
    {
        log_warning(app, format!("touch-id status: {reason}"));
    }
    if s.held
        && let Some(k) = book_key(app)
    {
        app.secrets.saved.insert(k);
    }
    app.secrets.status = Some(s);
}

/// A status reason as the screen shows it, in the current language.
pub fn reason_text(reason: &str) -> String {
    words::translated(reason).unwrap_or_else(|| reason.to_owned())
}

/// "Delete the … entry in Keychain Access", for the entry that remains.
fn keychain_access_hint(entry: &str) -> String {
    tr("settings:touchId.keychainAccessHint", &[("entry", entry)])
}

fn not_set_up(reason: Option<String>) -> String {
    match reason {
        Some(reason) => tr(
            "settings:touchIdEnroll.errorNotSetUpReason",
            &[("reason", &reason_text(&reason))],
        ),
        None => t("settings:touchIdEnroll.errorNotSetUp"),
    }
}

fn forgotten(app: &mut App, origin: ForgetOrigin, r: Result<TouchIdPassphraseStatus, String>) {
    match origin {
        ForgetOrigin::Settings => match r {
            Ok(s) => {
                set_status(app, s);
                app.secrets.credential_remains.clear();
                forgotten_for_this_book(app);
            }
            Err(e) => {
                let e = if e.is_empty() {
                    t("settings:touchId.removeFailedBody")
                } else {
                    shown(app, e)
                };
                record_credential_remains(
                    app,
                    vec![
                        e,
                        keychain_access_hint(touch::DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE),
                    ],
                )
            }
        },
        ForgetOrigin::ForgetAll => {
            if let Err(e) = r {
                let e = shown(app, e);
                let errors = app.secrets.forget_all_errors.get_or_insert_with(Vec::new);
                errors.push(e);
                errors.push(keychain_access_hint(
                    touch::DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE,
                ));
            }
            forget_cli(app);
        }
        ForgetOrigin::Cleanup(then) => {
            refresh_status(app);
            if let Then::EnrollError(error) = then {
                app.secrets.enroll_pending = false;
                app.settings.dialog.touch_error = Some(error);
            }
        }
    }
}

// ---- The lock screen ------------------------------------------------------------------------

/// What the lock screen offers for the book it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// "Unlock with Touch ID".
    Use,
    /// "Use Touch ID next time", with the switch's default.
    Enroll {
        on: bool,
    },
    Nothing,
}

/// The lock screen's Touch ID, decided once from the book's status: a saved passphrase is used;
/// one that stopped working (stale, refused, gone with a fingerprint change) is offered again,
/// already on; a book never saved is offered once, off, and after that answer only Settings
/// sets it up. Nothing while Touch ID cannot be used on this Mac.
fn offer(s: Option<&TouchIdPassphraseStatus>, asked: bool, saved: bool, unusable: bool) -> Offer {
    let Some(s) = s.filter(|s| s.available) else {
        return Offer::Nothing;
    };
    if s.configured && unusable {
        Offer::Enroll { on: true }
    } else if s.configured {
        Offer::Use
    } else if saved {
        // Saved before, missing or stale now: repair, already on.
        Offer::Enroll { on: true }
    } else if !asked && s.reason.is_none() {
        Offer::Enroll { on: false }
    } else {
        Offer::Nothing
    }
}

/// The book key (`persist::model::book_key`) of the book the commands are for, from the same
/// canonical path the Keychain account uses: one book reached by another spelling of its path
/// (relative, symlinked) is still one book.
fn book_key(app: &App) -> Option<String> {
    book_root(app).map(|r| crate::persist::model::book_key(Some(&canonical(&r))))
}

/// `fs::canonicalize`, remembered per path: the lock screen asks every frame.
fn canonical(root: &str) -> std::path::PathBuf {
    use std::collections::HashMap;
    use std::path::PathBuf;
    static SEEN: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .expect("canonical paths");
    if let Some(p) = seen.get(root) {
        return p.clone();
    }
    let path = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    // A root that does not exist yet (first run) is looked up again once it does.
    if path.exists() {
        seen.insert(root.to_owned(), path.clone());
    }
    path
}

fn lock_offer(app: &App) -> Offer {
    if !(touch_id_supported() && app.passphrase_required()) {
        return Offer::Nothing;
    }
    let key = book_key(app);
    let asked = key.as_ref().is_some_and(|k| app.secrets.asked.contains(k));
    let saved = key.as_ref().is_some_and(|k| app.secrets.saved.contains(k));
    let unusable = key.is_some() && app.secrets.unusable == key;
    offer(app.secrets.status.as_ref(), asked, saved, unusable)
}

/// A passphrase was saved for the open book: its offer is answered and nothing needs repair.
fn saved_for_this_book(app: &mut App) {
    if let Some(k) = book_key(app) {
        app.secrets.asked.insert(k.clone());
        app.secrets.saved.insert(k);
    }
    app.secrets.unusable = None;
}

/// Touch ID was removed on purpose (or a repair declined): nothing to repair, and the lock
/// screen does not offer it again.
fn forgotten_for_this_book(app: &mut App) {
    if let Some(k) = book_key(app) {
        app.secrets.saved.remove(&k);
        app.secrets.asked.insert(k);
    }
    app.secrets.unusable = None;
    // Nothing waits to be set up again: the "Touch ID needs to be set up again" condition ends.
    resolve_touch_off(app);
}

/// `canEnrollTouchIdPassphrase`: the "Use Touch ID next time" switch is offered.
pub fn can_enroll(app: &App) -> bool {
    matches!(lock_offer(app), Offer::Enroll { .. })
}

/// The switch's value: as set, else its default (on when a saved passphrase needs repair).
pub fn enroll_switch(app: &App) -> bool {
    match lock_offer(app) {
        Offer::Enroll { on } => app.lock.enroll_touch_id.unwrap_or(on),
        _ => false,
    }
}

/// `canUseTouchId`: the Touch ID button shows.
pub fn can_use(app: &App) -> bool {
    lock_offer(app) == Offer::Use
}

/// Why a book saved for Touch ID cannot use it now (the sensor is unavailable), or why its
/// enrollment could not be read. Nothing for a book never saved.
pub fn lock_note(app: &App) -> Option<String> {
    if !(touch_id_supported() && app.passphrase_required()) {
        return None;
    }
    let s = app.secrets.status.as_ref()?;
    if s.configured && !s.available {
        Some(match &s.reason {
            Some(r) => tr(
                "chrome:lock.touchIdUnavailableReason",
                &[("reason", &reason_text(r))],
            ),
            None => t("chrome:lock.touchIdUnavailable"),
        })
    } else if s.available && !s.configured {
        s.reason.as_ref().map(|r| {
            tr(
                "chrome:lock.touchIdNotSetUpReason",
                &[("reason", &reason_text(r))],
            )
        })
    } else {
        None
    }
}

/// The passphrase submit, just before `App::submit_unlock`: keeps the passphrase for Touch ID
/// when the unlock should also save it (`shouldStoreTouchIdPassphrase`).
pub fn before_passphrase_unlock(app: &mut App) {
    // A second submit while one is out (two Enter presses in a frame) keeps the first one's
    // answer and passphrase: clearing them here would turn "on" into "declined".
    if app.lock.submitting
        || app.lock.touch_submitting
        || !app.passphrase_required()
        || app.lock.passphrase.text.is_empty()
    {
        return;
    }
    app.secrets.remember = None;
    let offered = lock_offer(app);
    let remember = can_enroll(app).then(|| enroll_switch(app));
    // The offer was on screen: this unlock answers it, once it succeeds (`on_reply`).
    app.secrets.answering = match offered {
        // Only a repair offer starts switched on.
        Offer::Enroll { on: repair } => book_key(app).map(|k| (k, repair)),
        _ => None,
    };
    // A passphrase typed for a saved book refreshes the saved copy, only while Touch ID can
    // write it now (not while the sensor is unavailable).
    let configured = app
        .secrets
        .status
        .as_ref()
        .is_some_and(|s| s.configured && s.available);
    let store =
        touch_id_supported() && remember != Some(false) && (remember == Some(true) || configured);
    if store {
        app.secrets.remember = Some(Remember {
            passphrase: Zeroizing::new(app.lock.passphrase.text.clone()),
            stale_generation: app
                .secrets
                .status
                .as_ref()
                .and_then(|s| s.stale_generation.clone()),
            data_root: book_root(app),
        });
    }
}

/// "Unlock with Touch ID" (`submitTouchId` → `unlockWithTouchId`): read the saved passphrase
/// behind Touch ID, then unlock with it.
pub fn start_touch_unlock(app: &mut App) {
    if app.lock.touch_submitting || app.lock.submitting {
        return;
    }
    app.lock.error = None;
    app.lock.touch_submitting = true;
    app.lock.attempt += 1;
    app.session += 1;
    biometric::set_prompt(t("chrome:lock.touchIdPrompt"));
    spawn(app, Job::Unlock);
}

fn fetched(app: &mut App, r: Result<desktop::UnlockFetch, String>) {
    if !app.locked || !app.lock.touch_submitting {
        // Unlocked another way meanwhile: the passphrase is dropped (and cleared).
        return;
    }
    match r {
        Err(e) => {
            // The native side refused (the sheet was cancelled, the Keychain said no): its text
            // is a raw Security framework message, so the user's language says it instead and
            // the log keeps the detail.
            app.lock.touch_submitting = false;
            app.lock.passphrase.focused = true;
            // Cancelling the sheet only returns to the field; a failure says so.
            if words::is_cancel(&e) {
                return;
            }
            // The Keychain holds the item but will not hand it back: offer to save it again.
            if words::is_protected_failure(&e) {
                app.secrets.unusable = book_key(app);
            }
            log_warning(app, format!("touch-id unlock rejected: {e}"));
            app.lock.error = Some(t("chrome:lock.touchIdFailed"));
        }
        Ok(desktop::UnlockFetch::Refused { code, .. }) => {
            app.lock.touch_submitting = false;
            if code == "touch_id_passphrase_not_found" {
                refresh_status(app);
            }
            app.lock.error = Some(t("chrome:lock.touchIdNotFound"));
            app.lock.passphrase.focused = true;
        }
        Ok(desktop::UnlockFetch::Passphrase {
            secret,
            migrated_legacy_account,
            account,
            cli_owns_legacy,
        }) => {
            let pending = app.lock.pending_project.clone();
            let project_id = pending
                .as_ref()
                .and_then(|p| p["id"].as_str())
                .map(str::to_owned);
            let require = pending.is_some() || app.daemon.launch.explicit_root;
            let (kind, args) = desktop::unlock_request(&secret, require, project_id.as_deref());
            app.secrets.inflight = Some(Inflight {
                migrate: migrated_legacy_account
                    .map(|legacy| (account, legacy, cli_owns_legacy, secret)),
            });
            app.send(kind, args, "app.unlock");
        }
    }
}

/// The lock screen's words for a refused Touch ID unlock (`unlockFailureKey("touch-id")`).
fn touch_failure(r: &Reply) -> String {
    match r.error_detail["code"].as_str() {
        Some("local_auth_denied") => t("chrome:lock.touchIdStale"),
        Some("touch_id_passphrase_not_found") => t("chrome:lock.touchIdNotFound"),
        Some("auth_required") | None => t("chrome:lock.touchIdFailed"),
        Some(_) => crate::app::unlock_failure(r),
    }
}

/// Starts Touch ID by itself on the launch lock, once its status says it can (LockScreen's
/// `autoTouchIdPrompt`), while the window has focus.
fn auto_prompt(app: &mut App) -> bool {
    if !app.secrets.auto_prompt_pending {
        return false;
    }
    if !app.locked {
        // Opened without a lock: nothing to prompt for at launch.
        if app.reads.contains_key("ui.overview.snapshot") {
            app.secrets.auto_prompt_pending = false;
        }
        return false;
    }
    if can_use(app) && app.settings.fx.window_focused != Some(false) && !app.lock.submitting {
        app.secrets.auto_prompt_pending = false;
        start_touch_unlock(app);
        return true;
    }
    false
}

/// Every reply; acts on the unlock and on the root lookup's answer, nothing else.
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag == TAG_ROOT {
        if app
            .secrets
            .root_lookup
            .as_ref()
            .is_some_and(|(_, ticket)| ticket.answers(app))
        {
            root_answered(app);
        }
        return;
    }
    if tag != "app.unlock" {
        return;
    }
    if let Some(inflight) = app.secrets.inflight.take() {
        app.lock.touch_submitting = false;
        if r.error.is_none() {
            app.secrets.auto_prompt_pending = false;
            if let Some((account, legacy, cli_owns_legacy, passphrase)) = inflight.migrate {
                spawn(
                    app,
                    Job::Migrate {
                        account,
                        legacy,
                        cli_owns_legacy,
                        passphrase,
                    },
                );
            }
            return;
        }
        match r.error_detail["code"].as_str() {
            Some("touch_id_passphrase_not_found") => {
                refresh_status(app);
            }
            Some("local_auth_denied") => {
                // The saved passphrase passed Touch ID but no longer opens these books: remove it
                // instead of offering a known-stale credential on every lock screen; the book
                // stays `saved`, so the next lock offers to save the current one.
                spawn(
                    app,
                    Job::Forget {
                        origin: ForgetOrigin::Cleanup(Then::Nothing),
                    },
                );
            }
            _ => {}
        }
        app.lock.error = Some(touch_failure(r));
        return;
    }
    let remember = app.secrets.remember.take();
    let answering = app.secrets.answering.take();
    if r.error.is_some() {
        return;
    }
    // The offer was answered (on or off): the lock screen does not ask this book again. A
    // repair declined ends the book's Touch ID: the credential that stopped working (and a
    // passphrase-change guard) is removed rather than offered again.
    if let Some((k, repair)) = answering {
        app.secrets.asked.insert(k.clone());
        if repair && remember.is_none() {
            // Always cleaned up: a credential, a stale guard, or a leftover marker that builds
            // without the Keychain group would read as an enrollment.
            app.secrets.saved.remove(&k);
            app.secrets.unusable = None;
            spawn(
                app,
                Job::Forget {
                    origin: ForgetOrigin::Cleanup(Then::Nothing),
                },
            );
        }
    }
    app.secrets.auto_prompt_pending = false;
    if let Some(rem) = remember {
        let Remember {
            passphrase,
            stale_generation,
            data_root,
        } = rem;
        spawn_for(
            app,
            data_root,
            Job::Store {
                passphrase,
                stale_generation,
                origin: StoreOrigin::LockRemember,
            },
        );
    }
}

// ---- Scenes ---------------------------------------------------------------------------------

/// A scripted Touch ID: `available` (else the system's reason), `entitled` (the signed app),
/// and whether a passphrase is already saved for the scene's data root.
fn fake(app: &mut App, available: Result<(), String>, entitled: bool, saved: bool) {
    let mem = store::MemoryStore::new(store::SecretStoreAvailability::Available {
        identity_strength: store::IdentityStrength::UnknownOrUnsigned,
    });
    let bio = biometric::Fake::new(available, entitled);
    let scope = desktop::scope_for_data_root(None, app.daemon.data_root());
    // Scenes settle the Keychain worker, not the daemon: name the book instead of asking the
    // daemon for it.
    if book_root(app).is_none() {
        app.secrets.daemon_root = Some(scope.data_root.clone());
    }
    // The scenes' saved passphrase is a placeholder; nothing unlocks with it.
    if saved {
        bio.items.lock().expect("fake items").insert(
            (
                touch::DESKTOP_BIOMETRIC_PASSPHRASE_SERVICE.into(),
                scope.account.clone(),
            ),
            b"scene-placeholder".to_vec(),
        );
    }
    use_backend(Backend {
        store: Arc::new(mem),
        bio: Arc::new(bio),
        macos: true,
    });
}

/// The books as an encrypted one (the demo book is plaintext).
fn as_encrypted(app: &mut App) {
    app.encrypted = true;
    if let Some(r) = app.reads.get_mut("status") {
        r.data["database_encrypted"] = Value::Bool(true);
    } else {
        app.reads.insert(
            "status".into(),
            Reply {
                kind: "status".into(),
                data: json!({"database_encrypted": true}),
                error: None,
                error_detail: Value::Null,
                elapsed: Duration::ZERO,
            },
        );
    }
}

fn settings_scene(app: &mut App) {
    app.shell.settings_open = true;
    app.shell.settings_section = crate::settings::SECURITY;
    crate::settings::prime(app);
    // After Settings' own `status` read, which says the demo book is plaintext.
    as_encrypted(app);
    refresh_status(app);
    settle(app, Duration::from_secs(5));
    app.secrets.seen = Some(seen_now(app));
}

fn lock_scene(app: &mut App) {
    app.secrets.auto_prompt_pending = false;
    as_encrypted(app);
    app.lock_session(false);
    refresh_status(app);
    settle(app, Duration::from_secs(5));
    app.secrets.seen = Some(seen_now(app));
}

fn not_mac(app: &mut App) {
    use_backend(Backend {
        store: Arc::new(store::MemoryStore::new(
            store::SecretStoreAvailability::Unavailable {
                reason: "unsupported_platform".into(),
            },
        )),
        bio: Arc::new(biometric::Unsupported),
        macos: false,
    });
    let _ = app;
}

const NOT_ENROLLED_REASON: &str = "Biometry is not enrolled.";

/// Touch ID states in Settings → Security and on the lock screen (en; `--lang de` for German).
/// None of them touches the OS Keychain or shows a Touch ID sheet: they run against a fake.
pub const SCENES: &[crate::app::Scene] = &[
    // Not a Mac (or a browser build): "available in the macOS desktop app", buttons disabled.
    ("secrets-settings-unsupported", |a| {
        not_mac(a);
        settings_scene(a);
    }),
    // A Mac with Touch ID, nothing saved: Set up.
    ("secrets-settings-available", |a| {
        fake(a, Ok(()), true, false);
        settings_scene(a);
    }),
    // Saved in a production build (biometry-bound item), offered on the lock screen.
    ("secrets-settings-enrolled", |a| {
        fake(a, Ok(()), true, true);
        settings_scene(a);
    }),
    // A development build (no Keychain group): Touch ID only in the signed app.
    ("secrets-settings-unsigned", |a| {
        fake(a, Ok(()), false, false);
        settings_scene(a);
    }),
    // Saved for these books, but the sensor is unavailable now: the reason, and Forget.
    ("secrets-settings-saved-unavailable", |a| {
        fake(a, Err(NOT_ENROLLED_REASON.into()), true, true);
        settings_scene(a);
    }),
    // Touch ID cannot be evaluated (no fingers enrolled): the system's reason.
    ("secrets-settings-failed", |a| {
        fake(a, Err(NOT_ENROLLED_REASON.into()), true, false);
        settings_scene(a);
    }),
    // The enrollment page after the Keychain refused the passphrase.
    ("secrets-settings-enroll-failed", |a| {
        fake(a, Ok(()), true, false);
        settings_scene(a);
        crate::settings::dialogs::open_touch_id(a);
        a.settings.dialog.touch_error = Some(tr(
            "settings:touchIdEnroll.errorNotSetUpReason",
            &[("reason", NOT_ENROLLED_REASON)],
        ));
    }),
    ("secrets-settings-unsupported-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        not_mac(a);
        settings_scene(a);
    }),
    ("secrets-settings-enrolled-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        fake(a, Ok(()), true, true);
        settings_scene(a);
    }),
    ("secrets-settings-failed-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        fake(a, Err(NOT_ENROLLED_REASON.into()), true, false);
        settings_scene(a);
    }),
    // Lock screen, not a Mac: the passphrase alone.
    ("secrets-lock-unsupported", |a| {
        not_mac(a);
        lock_scene(a);
    }),
    // Lock screen, Touch ID available, nothing saved: "Use Touch ID next time".
    ("secrets-lock-available", |a| {
        fake(a, Ok(()), true, false);
        lock_scene(a);
    }),
    // Lock screen, enrolled: "Unlock with Touch ID".
    ("secrets-lock-enrolled", |a| {
        fake(a, Ok(()), true, true);
        lock_scene(a);
    }),
    // Lock screen, a book saved for Touch ID while the sensor is unavailable: the note says why.
    ("secrets-lock-failed", |a| {
        fake(a, Err(NOT_ENROLLED_REASON.into()), true, true);
        lock_scene(a);
    }),
    // Lock screen, the saved passphrase stopped working: offered again, already on.
    ("secrets-lock-repair", |a| {
        fake(a, Ok(()), true, false);
        if let Some(k) = book_key(a) {
            a.secrets.saved.insert(k);
        }
        lock_scene(a);
    }),
    // Lock screen, a book that already answered the offer: the passphrase alone.
    ("secrets-lock-asked", |a| {
        fake(a, Ok(()), true, false);
        if let Some(k) = book_key(a) {
            a.secrets.asked.insert(k);
        }
        lock_scene(a);
    }),
    // Lock screen after a refused Touch ID attempt.
    ("secrets-lock-refused", |a| {
        fake(a, Ok(()), true, true);
        lock_scene(a);
        a.lock.attempt = 1;
        a.lock.error = Some(t("chrome:lock.touchIdFailed"));
    }),
    // Lock screen while the Touch ID sheet is up.
    ("secrets-lock-waiting", |a| {
        fake(a, Ok(()), true, true);
        lock_scene(a);
        a.lock.touch_submitting = true;
        a.lock.attempt = 1;
    }),
    ("secrets-lock-available-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        fake(a, Ok(()), true, false);
        lock_scene(a);
    }),
    ("secrets-lock-enrolled-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        fake(a, Ok(()), true, true);
        lock_scene(a);
    }),
    ("secrets-lock-failed-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        fake(a, Err(NOT_ENROLLED_REASON.into()), true, true);
        lock_scene(a);
    }),
    // The notification center with both Touch ID conditions raised.
    ("secrets-conditions", |a| {
        a.secrets.touch_off = Some(t("chrome:lock.touchIdNotSavedKeychain"));
        a.secrets.credential_remains = vec![t("settings:touchId.forgetAllCredentialWarning")];
        a.shell.toggle(crate::shell::Popup::Notifications);
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_names_are_prefixed() {
        assert!(SCENES.iter().all(|(n, _)| n.starts_with("secrets-")));
    }

    fn status(available: bool, configured: bool) -> TouchIdPassphraseStatus {
        TouchIdPassphraseStatus {
            platform: store::SecretStorePlatform::Macos,
            available,
            configured,
            stale: false,
            reason: None,
            stale_generation: None,
            held: configured,
        }
    }

    #[test]
    fn the_lock_screen_offers_touch_id_once_per_book() {
        let saved = status(true, true);
        let none = status(true, false);
        let mut stale = status(true, false);
        stale.stale = true;
        let mut sensor_off = status(false, false);
        sensor_off.reason = Some("Biometry is not enrolled.".into());
        // Saved: the Touch ID button, whatever was answered before.
        assert_eq!(offer(Some(&saved), true, true, false), Offer::Use);
        // Never saved, never asked: offered once, off.
        assert_eq!(
            offer(Some(&none), false, false, false),
            Offer::Enroll { on: false }
        );
        // Answered: the passphrase alone; Settings sets it up from here.
        assert_eq!(offer(Some(&none), true, false, false), Offer::Nothing);
        // A book saved before whose credential is missing or stale now: repair, already on.
        assert_eq!(
            offer(Some(&none), true, true, false),
            Offer::Enroll { on: true }
        );
        assert_eq!(
            offer(Some(&stale), true, true, false),
            Offer::Enroll { on: true }
        );
        // A passphrase change on a book never saved is no repair: the ordinary offer, once.
        assert_eq!(
            offer(Some(&stale), false, false, false),
            Offer::Enroll { on: false }
        );
        assert_eq!(offer(Some(&stale), true, false, false), Offer::Nothing);
        // No Touch ID on this Mac now, or no status yet: nothing.
        assert_eq!(
            offer(Some(&sensor_off), false, false, false),
            Offer::Nothing
        );
        assert_eq!(offer(None, false, false, false), Offer::Nothing);
        // A Keychain error reading the enrollment is a note, not an offer.
        let mut unreadable = status(true, false);
        unreadable.reason = Some("x".into());
        assert_eq!(
            offer(Some(&unreadable), false, false, false),
            Offer::Nothing
        );
    }

    fn ok_reply() -> Reply {
        Reply {
            kind: "ui.projects.select".into(),
            data: Value::Null,
            error: None,
            error_detail: Value::Null,
            elapsed: Duration::ZERO,
        }
    }

    #[test]
    fn the_answer_is_kept_only_once_the_unlock_succeeds() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        let key = book_key(&app).expect("key");
        let mut refused = ok_reply();
        refused.error = Some("wrong passphrase".into());
        app.secrets.answering = Some((key.clone(), false));
        on_reply(&mut app, "app.unlock", &refused);
        assert!(!app.secrets.asked.contains(&key));
        app.secrets.answering = Some((key.clone(), false));
        on_reply(&mut app, "app.unlock", &ok_reply());
        assert!(app.secrets.asked.contains(&key));
    }

    /// Declining a repair ends the book's Touch ID: it is no longer `saved`, and the stale
    /// credential is removed rather than offered at every lock.
    #[test]
    fn declining_a_repair_ends_it() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        let key = book_key(&app).unwrap();
        app.secrets.saved.insert(key.clone());
        let mut stale = status(true, false);
        stale.stale = true;
        stale.held = true;
        app.secrets.status = Some(stale);
        app.secrets.answering = Some((key.clone(), true));
        on_reply(&mut app, "app.unlock", &ok_reply());
        assert!(!app.secrets.saved.contains(&key));
        assert!(app.secrets.asked.contains(&key));
        if touch_id_supported() {
            assert_eq!(app.secrets.running, 1, "the stale credential is removed");
            settle(&mut app, Duration::from_secs(5));
        }
    }

    #[test]
    fn a_saved_passphrase_marks_the_book_saved_and_forget_unmarks_it() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        let key = book_key(&app).unwrap();
        saved_for_this_book(&mut app);
        assert!(app.secrets.saved.contains(&key) && app.secrets.asked.contains(&key));
        forgotten_for_this_book(&mut app);
        assert!(!app.secrets.saved.contains(&key));
        // A status that finds a held credential marks the book saved again (another build may
        // have saved it), so its later loss is a repair.
        set_status(&mut app, status(true, true));
        assert!(app.secrets.saved.contains(&key));
    }

    /// A typed passphrase refreshes the saved copy only where this build can write it now: not
    /// while the sensor is unavailable (that raised a false "Touch ID is off").
    #[test]
    fn a_manual_unlock_does_not_resave_while_touch_id_is_unavailable() {
        let mut app = App::new();
        app.locked = true;
        app.encrypted = true;
        waiting_book(&mut app, "/books/b/data");
        let mut off = status(false, true);
        off.reason = Some("Biometry is not enrolled.".into());
        app.secrets.status = Some(off);
        app.lock.passphrase = rune::TextEdit::new("passphrase");
        before_passphrase_unlock(&mut app);
        assert!(app.secrets.remember.is_none());
        app.secrets.status = Some(status(true, true));
        before_passphrase_unlock(&mut app);
        assert_eq!(app.secrets.remember.is_some(), touch_id_supported());
    }

    /// Declining a repair whose credential is already gone still cleans up: the signed build's
    /// orphaned marker would otherwise read as an enrollment in builds without the group.
    #[test]
    fn declining_a_repair_cleans_up_even_without_a_credential() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        let key = book_key(&app).unwrap();
        app.secrets.saved.insert(key.clone());
        app.secrets.status = Some(status(true, false));
        app.secrets.answering = Some((key.clone(), true));
        on_reply(&mut app, "app.unlock", &ok_reply());
        assert!(!app.secrets.saved.contains(&key));
        if touch_id_supported() {
            assert_eq!(app.secrets.running, 1);
            settle(&mut app, Duration::from_secs(5));
        }
    }

    /// A second submit while the first is out keeps the first one's answer.
    #[test]
    fn a_second_submit_does_not_turn_on_into_declined() {
        let mut app = App::new();
        app.locked = true;
        app.encrypted = true;
        waiting_book(&mut app, "/books/b/data");
        app.secrets.status = Some(status(true, false));
        app.lock.passphrase = rune::TextEdit::new("passphrase");
        app.lock.enroll_touch_id = Some(true);
        before_passphrase_unlock(&mut app);
        if !touch_id_supported() {
            return;
        }
        assert!(app.secrets.remember.is_some());
        app.lock.submitting = true;
        before_passphrase_unlock(&mut app);
        assert!(
            app.secrets.remember.is_some(),
            "the first submit's passphrase stays"
        );
    }

    /// The Keychain holding the item but refusing it (a fingerprint change): the button that
    /// cannot work gives way to the repair offer, already on; saving ends that.
    #[test]
    fn a_refused_protected_read_offers_to_save_again() {
        let mut app = App::new();
        app.locked = true;
        app.encrypted = true;
        waiting_book(&mut app, "/books/b/data");
        app.secrets.status = Some(status(true, true));
        app.lock.touch_submitting = true;
        fetched(
            &mut app,
            Err("macOS protected Keychain rejected the operation (-25293).".into()),
        );
        assert!(app.secrets.unusable.is_some());
        let key = book_key(&app);
        let unusable = key.is_some() && app.secrets.unusable == key;
        assert_eq!(
            offer(app.secrets.status.as_ref(), true, true, unusable),
            Offer::Enroll { on: true }
        );
        saved_for_this_book(&mut app);
        assert!(app.secrets.unusable.is_none());
        // A cancelled sheet is not a refusal (a new attempt starts with no error shown).
        app.lock.error = None;
        app.lock.touch_submitting = true;
        fetched(
            &mut app,
            Err("macOS protected Keychain rejected the operation (-128).".into()),
        );
        assert!(app.secrets.unusable.is_none());
        assert!(app.lock.error.is_none());
    }

    /// Forget all in a build without Touch ID removes only the CLI's unlock: the book stays
    /// marked saved for the signed app, which offers a broken Touch ID again.
    #[test]
    fn forget_all_without_touch_id_keeps_the_signed_apps_record() {
        let mut app = App::new();
        if touch_id_supported() {
            return;
        }
        app.secrets.daemon_root = Some("/books/a/data".into());
        let k = book_key(&app).expect("a named book");
        app.secrets.saved.insert(k.clone());
        forget_all_done(&mut app, &ok_reply());
        assert!(app.secrets.saved.contains(&k));
    }

    #[test]
    fn forgetting_ends_the_set_up_again_condition() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        app.secrets.touch_off = Some("x".into());
        forgotten_for_this_book(&mut app);
        assert!(app.secrets.touch_off.is_none());
    }

    #[test]
    fn remembered_books_drop_the_oldest_first() {
        let mut set = BookSet::default();
        for i in 0..crate::persist::model::MAX_BOOKS + 5 {
            set.insert(format!("db#{i:016x}"));
        }
        assert_eq!(set.keys().len(), crate::persist::model::MAX_BOOKS);
        assert!(!set.contains(&format!("db#{:016x}", 0)));
        assert!(set.contains(&format!("db#{:016x}", crate::persist::model::MAX_BOOKS + 4)));
        // Marking an old one again makes it the newest.
        set.insert(format!("db#{:016x}", 5));
        assert_eq!(
            set.keys().last().map(String::as_str),
            Some(format!("db#{:016x}", 5).as_str())
        );
    }

    /// One book reached through another spelling of its path is one book.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_root_is_the_same_book() {
        let dir = std::env::temp_dir().join(format!("rune-book-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real/data")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let mut a = App::new();
        waiting_book(&mut a, &dir.join("real/data").to_string_lossy());
        let mut b = App::new();
        waiting_book(&mut b, &dir.join("link/data").to_string_lossy());
        assert_eq!(book_key(&a), book_key(&b));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reason_is_shown_in_the_current_language() {
        use crate::i18n::{Lang, set_lang};
        let written = "macOS protected Keychain rejected the operation (-25291).";
        set_lang(Lang::De);
        let de = reason_text(written);
        set_lang(Lang::En);
        assert_ne!(de, reason_text(written));
        assert_eq!(
            reason_text("Biometry is not enrolled."),
            "Biometry is not enrolled."
        );
    }

    /// What a worker hands back for `root`.
    fn finish(app: &mut App, root: &str, outcome: Outcome) {
        app.secrets.running += 1;
        app.secrets.outbox.lock().unwrap().push(Done {
            root: Some(root.into()),
            outcome,
        });
        apply_outcomes(app);
    }

    fn waiting_book(app: &mut App, root: &str) {
        app.lock.pending_project = Some(json!({"id": "b", "data_root": root}));
    }

    #[test]
    fn a_status_read_for_another_book_is_dropped() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        app.secrets.status_pending = true;
        finish(
            &mut app,
            "/books/a/data",
            Outcome::Status(Ok(status(true, true))),
        );
        assert!(app.secrets.status.is_none() && app.secrets.status_pending);
        finish(
            &mut app,
            "/books/b/data",
            Outcome::Status(Ok(status(true, false))),
        );
        assert!(!app.secrets.status_pending);
        assert_eq!(
            app.secrets.status.as_ref().map(|s| s.configured),
            Some(false)
        );
    }

    /// A Touch ID unlock that fetched book A's passphrase while the lock screen moved to book B
    /// must not send it to B (B's refusal would then remove B's own enrollment).
    #[test]
    fn a_passphrase_fetched_for_another_book_is_never_sent() {
        let mut app = App::new();
        app.locked = true;
        waiting_book(&mut app, "/books/b/data");
        app.lock.touch_submitting = true;
        finish(
            &mut app,
            "/books/a/data",
            Outcome::Unlock(Ok(desktop::UnlockFetch::Passphrase {
                secret: Zeroizing::new("book-a-passphrase".into()),
                migrated_legacy_account: None,
                account: "/books/a/data".into(),
                cli_owns_legacy: false,
            })),
        );
        assert!(app.secrets.inflight.is_none());
        assert!(!app.lock.touch_submitting);
        assert_eq!(app.lock.error, Some(t("chrome:lock.touchIdFailed")));
    }

    #[test]
    fn forget_all_does_not_clean_up_the_cli_of_a_book_switched_to() {
        let mut app = App::new();
        waiting_book(&mut app, "/books/b/data");
        app.secrets.forget_all_errors = Some(Vec::new());
        finish(
            &mut app,
            "/books/a/data",
            Outcome::Forget(ForgetOrigin::ForgetAll, Ok(status(true, false))),
        );
        assert!(!app.settings.is_busy("settings.forget_cli"));
        assert!(app.secrets.forget_all_errors.is_none());
        assert!(
            app.secrets
                .credential_remains
                .contains(&t("settings:touchId.bookChanged"))
        );
    }

    /// The daemon's answer to the root lookup: its unlock challenge while locked (an error reply
    /// to the caller), naming `root`.
    fn daemon_names(app: &mut App, root: &str) {
        let challenge = json!({"kind": "auth_required", "data": {
            "scope": "unlock_database", "label": "Enter it.", "data_root": root}});
        note_daemon_root(app, "auth_required", &challenge);
        let reply = Reply {
            kind: "status".into(),
            data: Value::Null,
            error: Some("Enter it.".into()),
            error_detail: json!({"code": "auth_required"}),
            elapsed: Duration::ZERO,
        };
        let id = app.secrets.root_lookup.as_ref().expect("asked").0.clone();
        app.deliver_as(TAG_ROOT, &id, reply);
    }

    /// Setup (or a lock-screen save) before the daemon named the book: the passphrase waits,
    /// and is saved under the book the daemon names, never under the default one.
    #[test]
    fn keychain_commands_wait_for_the_daemon_to_name_the_book() {
        let mut app = App::new();
        assert_eq!(book_root(&app), None);
        enroll_after_setup(&mut app, Zeroizing::new("passphrase".into()));
        if !touch_id_supported() {
            return;
        }
        assert_eq!(app.secrets.deferred.len(), 1);
        assert_eq!(app.secrets.running, 0);
        assert!(app.secrets.root_lookup.is_some());
        daemon_names(&mut app, "/state/projects/b/data");
        assert!(app.secrets.deferred.is_empty());
        assert_eq!(app.secrets.running, 1);
        settle(&mut app, Duration::from_secs(5));
    }

    /// A book reset dropped the lookup: it is asked again instead of waiting forever.
    #[test]
    fn a_dropped_root_lookup_is_asked_again() {
        let mut app = App::new();
        app.secrets.status_pending = true;
        app.secrets.root_lookup = Some((
            "rune-gone".into(),
            app.send_ticket("status", Value::Null, "test.gone"),
        ));
        assert!(recover_orphaned_lookup(&mut app));
        let asked_again = app.secrets.root_lookup.as_ref().map(|(id, _)| id.clone());
        assert!(asked_again.is_some_and(|id| id != "rune-gone" && app.pending.contains_key(&id)));
        // Still outstanding: nothing to recover.
        assert!(!recover_orphaned_lookup(&mut app));
    }

    /// Through the app's own reply path: the unlock challenge that locks an open session names
    /// the book (after the lock's reset), and the root lookup it answered lets the waiting
    /// commands run for that book.
    #[test]
    fn the_unlock_challenge_names_the_book_through_the_reply_path() {
        use crate::app::tests::{answer, inject_ticket, quiet_app};
        let mut app = quiet_app();
        app.secrets.daemon_root = Some("/books/old/data".into());
        app.secrets.status_pending = true;
        let (id, ticket) = inject_ticket(&mut app, "status", TAG_ROOT);
        app.secrets.root_lookup = Some((id.clone(), ticket));
        answer(
            &mut app,
            &id,
            "auth_required",
            json!({"scope": "unlock_database", "label": "Enter it.",
                   "data_root": "/books/new/data"}),
        );
        app.pump();
        assert_eq!(book_root(&app).as_deref(), Some("/books/new/data"));
        // The challenge locked the app and swallowed the answer; the next frame finishes the
        // lookup for the book it named.
        recover_orphaned_lookup(&mut app);
        assert!(app.secrets.root_lookup.is_none());
        assert_eq!(book_root(&app).as_deref(), Some("/books/new/data"));
    }

    /// The lookup's answer reaches the secrets state only through its ticket: one released by
    /// a book reset (a lock, a switch) names nobody's book and starts nothing.
    #[test]
    fn a_released_lookup_answers_nobody() {
        use crate::app::tests::quiet_app;
        let mut app = quiet_app();
        app.secrets.status_pending = true;
        assert!(ask_for_root(&mut app));
        let id = app.secrets.root_lookup.as_ref().expect("asked").0.clone();
        book_reset(&mut app);
        assert!(app.secrets.root_lookup.is_none());
        app.secrets.deferred.push(Job::Forget {
            origin: ForgetOrigin::Settings,
        });
        let reply = Reply {
            kind: "status".into(),
            data: Value::Null,
            error: None,
            error_detail: Value::Null,
            elapsed: Duration::ZERO,
        };
        app.deliver_as(TAG_ROOT, &id, reply);
        assert_eq!(app.secrets.deferred.len(), 1, "the old lookup ran nothing");
    }

    /// Behind the lock nothing may read the book, so the lookup is a passphrase-less
    /// `daemon.unlock` (its challenge names the book and opens nothing), and only for an
    /// encrypted book: a plaintext one would open on it.
    #[test]
    fn behind_the_lock_the_lookup_is_an_unlock_challenge() {
        use crate::app::tests::quiet_app;
        let mut app = quiet_app();
        app.locked = true;
        app.encrypted = false;
        assert!(!ask_for_root(&mut app));
        app.encrypted = true;
        assert!(ask_for_root(&mut app));
        let id = app.secrets.root_lookup.as_ref().expect("asked").0.clone();
        assert_eq!(
            app.pending.get(&id).map(|p| p.1.as_str()),
            Some("daemon.unlock")
        );
        assert!(crate::kinds::ALLOWED_WHILE_LOCKED.contains(&"daemon.unlock"));
        // Open again: `status`.
        let mut app = quiet_app();
        assert!(ask_for_root(&mut app));
        let id = app.secrets.root_lookup.as_ref().expect("asked").0.clone();
        assert_eq!(app.pending.get(&id).map(|p| p.1.as_str()), Some("status"));
    }

    /// A passphrase unlock resets the screens (and the known book); its answer's own status
    /// names the book again, so a save that finishes before the next status read is applied,
    /// not dropped as another book's.
    #[test]
    fn the_unlock_answer_names_the_book() {
        use crate::app::tests::{answer, inject, quiet_app};
        let mut app = quiet_app();
        app.locked = true;
        app.secrets.daemon_root = Some("/books/old/data".into());
        let id = inject(&mut app, "daemon.unlock", "app.unlock");
        answer(
            &mut app,
            &id,
            "daemon.unlock",
            json!({"unlocked": true, "status": {"database_encrypted": true,
                   "data_root": "/books/u/data"}}),
        );
        app.pump();
        assert!(!app.locked);
        assert_eq!(book_root(&app).as_deref(), Some("/books/u/data"));
    }

    /// When nobody names the book, nothing runs for it, not even the status read: the default
    /// book's Touch ID state is never shown for another book.
    #[test]
    fn an_unnamed_book_shows_no_touch_id_state() {
        let mut app = App::new();
        app.secrets.status_pending = true;
        root_answered(&mut app);
        assert!(!app.secrets.status_pending);
        assert_eq!(app.secrets.status, None);
        assert_eq!(app.secrets.running, 0);
    }

    /// The daemon's own word names the Keychain account: its status, or its unlock challenge.
    /// Another challenge (a sensitive action's) names nothing, and a book reset forgets it.
    #[test]
    fn the_daemon_names_the_keychain_account() {
        let mut app = App::new();
        assert_eq!(book_root(&app), None);
        let status = json!({"kind": "status", "data": {"data_root": "/state/projects/other/data"}});
        note_daemon_root(&mut app, "status", &status);
        assert_eq!(
            book_root(&app).as_deref(),
            Some("/state/projects/other/data")
        );
        let reveal = json!({"kind": "auth_required", "data": {
            "scope": "reveal_token", "label": "Re-enter it", "data_root": "/elsewhere"}});
        note_daemon_root(&mut app, "auth_required", &reveal);
        assert_eq!(
            book_root(&app).as_deref(),
            Some("/state/projects/other/data")
        );
        book_reset(&mut app);
        assert_eq!(book_root(&app), None);
        let challenge = json!({"kind": "auth_required", "data": {
            "scope": "unlock_database", "label": "Enter it.", "data_root": "/books/a/data"}});
        note_daemon_root(&mut app, "auth_required", &challenge);
        assert_eq!(book_root(&app).as_deref(), Some("/books/a/data"));
        // A book waiting on the lock screen comes first.
        waiting_book(&mut app, "/books/b/data");
        assert_eq!(book_root(&app).as_deref(), Some("/books/b/data"));
    }

    #[test]
    fn app_written_failures_are_shown_translated_and_logged() {
        let mut app = App::new();
        assert_eq!(
            shown(
                &mut app,
                biometric::ProtectedError::MissingEntitlement.for_user()
            ),
            t("settings:touchIdErrors.missingEntitlement")
        );
        // macOS's own (localized) text is shown as it is, and nothing is logged for it.
        let before = app.reports.diag.logs.store.records.len();
        assert_eq!(
            shown(&mut app, "Biometry is not enrolled.".into()),
            "Biometry is not enrolled."
        );
        assert_eq!(app.reports.diag.logs.store.records.len(), before);
    }

    /// A book reset orphans a passphrase change's answer: its submitted passphrase is dropped,
    /// never written for the next books, and work waiting on the book ends.
    #[test]
    fn a_book_reset_drops_what_waited_on_the_old_books() {
        let mut app = App::new();
        app.secrets
            .changing_to
            .push_back(Zeroizing::new("book-a-new-passphrase".into()));
        app.secrets.enroll_pending = true;
        app.secrets.deferred.push(Job::Store {
            passphrase: Zeroizing::new("p".into()),
            stale_generation: None,
            origin: StoreOrigin::Enroll,
        });
        app.reset_book_state();
        assert!(app.secrets.changing_to.is_empty());
        assert!(app.secrets.deferred.is_empty());
        // The enrollment page goes with the rest of the books' screen state.
        assert!(!app.secrets.enroll_pending);
        assert_eq!(
            app.secrets.running, 0,
            "nothing ran for the books just left"
        );
        // A save nobody waits on a screen for (Setup's) says it did not happen.
        assert_eq!(app.secrets.touch_off, None);
        app.secrets.deferred.push(Job::Store {
            passphrase: Zeroizing::new("p".into()),
            stale_generation: None,
            origin: StoreOrigin::Setup,
        });
        app.reset_book_state();
        assert_eq!(app.secrets.touch_off, Some(t("settings:touchId.notSaved")));
    }

    /// Nobody could name the book: a passphrase is not saved under the default one.
    #[test]
    fn an_unanswered_root_lookup_drops_keychain_writes() {
        let mut app = App::new();
        app.secrets.deferred.push(Job::Forget {
            origin: ForgetOrigin::Settings,
        });
        root_answered(&mut app);
        assert!(app.secrets.deferred.is_empty());
        assert_eq!(app.secrets.running, 0);
        assert!(
            app.secrets
                .credential_remains
                .contains(&t("settings:touchId.bookChanged"))
        );
    }

    #[test]
    fn safe_messages_are_bounded() {
        assert!(safe_message(&"x".repeat(500)).chars().count() <= 240);
    }
}
