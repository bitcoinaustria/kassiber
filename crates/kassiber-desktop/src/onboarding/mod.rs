//! Welcome and setup (`routes/Welcome.tsx`, `components/kb/Onboarding/**`), and the rules for
//! when the app shows them instead of the books (`routeTree.tsx`'s `/` and app-layout guards,
//! AppShell's `resetLocalUiSession` and empty-book check, Settings' "Reset welcome").
//!
//! - **The gate is `identity`.** Without one, every app route lands on `/` (Welcome); with one,
//!   `/` lands on Overview. Setup, opening an existing folder and the regtest demo set it;
//!   "Reset welcome", deleting the books, "Open other books" on the lock screen, an app launch
//!   whose imported book can no longer be opened, and a book with no workspaces clear it.
//! - Only the launch target and setup flags are saved (`model::LaunchBook`); an imported
//!   book is named there by its book key, and its path lives only in the approved-projects
//!   store (`projects`).
//! - Nothing here reaches the network on its own: Welcome reads nothing from the book; setup
//!   reads local defaults and cached node status. Finding Core, starting it and testing an
//!   Core or Electrum connection each require a separate explicit action.
//! - Welcome creates a separate project when the managed folder is already in use.
//!   An explicit --data-root stays confined to that folder and its encryption.
//!   Once the books exist, Finish after a failed later step continues from that step.
//! - The regtest demo tile is the web's dev-build feature: it shows only when the app was
//!   launched on an explicit data root (`--data-root` / `KASSIBER_DEMO_DATA_ROOT`, the dev
//!   bridge's `KASSIBER_DEV_DATA_ROOT` here) whose `status` names the regtest demo, and then it
//!   opens that book at once (`autoOpenedRegtestRef`). It starts no Docker or network service.

pub mod fields;
pub mod model;
pub mod node;
pub mod projects;
mod rpc;
pub mod scenes;
pub mod view;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::{Cx, El, KeyEvent, TextEdit, Tx};
use serde_json::{Value, json};

use crate::app::{App, Reply, Route, Ticket};
use crate::i18n::t;
use model::{AiMode, BackendKind, BackendMode, DbMode, Folder, Form, Identity};
use projects::{Approved, Selection};

pub use scenes::SCENES;

/// The setup steps, in order (`DEFAULT_STEPS`).
pub const STEPS: [&str; 5] = ["essentials", "sync", "ai", "security", "review"];
pub const SECURITY_STEP: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    #[default]
    Start,
    Setup,
}

/// A built-in server the daemon would add (`BackendPreviewRow`).
#[derive(Clone, Debug, PartialEq)]
pub struct BackendRow {
    pub name: String,
    pub kind: String,
    pub url: String,
    pub chain: String,
    pub liquid_opt_in: bool,
}

/// The active connection probe's state (`testState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Test {
    #[default]
    Idle,
    Testing,
    Ok,
    Fail,
}

/// Where `finish` is.
#[derive(Clone, Debug, PartialEq)]
enum Finish {
    /// Reading the data folder's state, when setup's own read had not answered.
    Inspect,
    Offline,
    CreateProject,
    /// Unlocking the folder's encrypted books with the passphrase setup asked for.
    Unlock,
    Secrets,
    Complete,
    AiCreate(Value),
    AiUpdate(Value),
    AiKey(Value),
    AiDefault,
}

/// What follows once the folder's books set names are read after unlocking it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterNames {
    /// The security step unlocked the folder: on to Review, or back to the name if it is taken.
    Review,
    /// Finishing unlocked it: create the books, unless the name is taken.
    Complete,
}

/// What the finished setup recorded, until the last request answers.
#[derive(Clone, Debug, PartialEq)]
struct Finished {
    stage: Finish,
    mode: BackendMode,
    ai_mode: AiMode,
    gains: String,
    days: u32,
    /// The passphrase `ui.secrets.init` was sent with, when Setup asked for Touch ID: the form
    /// stays editable while the request runs, so it is taken at submit, not from the reply.
    touch_id: Option<SubmittedPassphrase>,
    /// Whether the books end up encrypted (the folder's storage, or setup's choice).
    encrypted: bool,
    /// The books set and book `ui.onboarding.complete` created, as it named them.
    created: Option<(String, String)>,
    backend_name: Option<String>,
    /// The tax country and currency `ui.onboarding.complete` was sent with: a retry after a
    /// later failure records these, not what the form says by then.
    sent: Option<(String, String)>,
    /// The claim on this Finish's request in flight ([`App::send_ticket`]): a Finish left or
    /// replaced takes no answer of it.
    request: Option<Ticket>,
}

/// The passphrase Setup saves for Touch ID, taken when `ui.secrets.init` is sent.
fn setup_touch_id(form: &Form) -> Option<SubmittedPassphrase> {
    (form.db_mode == DbMode::Sqlcipher && form.enable_touch_id)
        .then(|| SubmittedPassphrase(zeroize::Zeroizing::new(form.passphrase.text.clone())))
}

/// A submitted passphrase that never prints.
#[derive(Clone, PartialEq)]
struct SubmittedPassphrase(zeroize::Zeroizing<String>);

impl std::fmt::Debug for SubmittedPassphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SubmittedPassphrase([redacted])")
    }
}

#[derive(Default)]
pub struct Ui {
    pub node: node::State,
    /// Session identity. Restored from the minimal launch target before unlock.
    pub identity: Option<Identity>,
    /// `firstSyncDone`, by book identity key (persisted).
    pub first_sync_done: BTreeMap<String, bool>,
    pub flow: Flow,
    pub step: usize,
    pub form: Form,
    pub submitting: bool,
    pub finish_error: Option<String>,
    finishing: Option<Finished>,
    /// `ui.onboarding.complete` succeeded but a later step failed: Finish again continues from
    /// the assistant step instead of creating the books a second time.
    created: Option<Finished>,
    /// The claim on the data folder's `status` read ([`App::send_ticket`]), until it answers:
    /// a read from an earlier Setup reaches nobody.
    folder_read: Option<Ticket>,
    /// Project selected by this setup. Keep it through retries, including a failed Complete.
    setup_project: Option<PathBuf>,
    /// Connection tests use an open database, which the previous project may not provide.
    previous_locked: bool,
    /// The claim on the folder's unlock or names read, the same way.
    folder_request: Option<Ticket>,
    /// Waiting for the folder's names after an unlock.
    after_names: Option<AfterNames>,
    pub import_selection: Option<Selection>,
    /// Unlock can succeed even when the subsequent list read fails.
    import_unlocked: bool,
    /// The opened folder's `ui.profiles.snapshot`.
    pub import_snapshot: Option<Value>,
    pub importing: bool,
    pub loading_profiles: bool,
    pub import_error: Option<String>,
    pub open_error: Option<String>,
    pub opening_profile: Option<String>,
    /// The book being opened (workspace, profile) until `ui.profiles.switch` answers.
    pending_open: Option<(Value, Value)>,
    pub import_pass: TextEdit,
    pub import_factor: TextEdit,
    pub import_key: bool,
    pub import_recovery: bool,
    key_interrupted: bool,
    rotating: bool,
    previous_registration: bool,
    pub import_reveal: bool,
    import_path_visible: bool,
    import_query: TextEdit,
    /// The launch book's `status` when it is the regtest demo.
    pub regtest: Option<Value>,
    pub loading_regtest: bool,
    pub opening_regtest: bool,
    auto_opened_regtest: bool,
    /// Only a successful `ui.backends.public_defaults` reply can establish an empty list.
    pub defaults: Option<Vec<BackendRow>>,
    defaults_asked: bool,
    can_migrate_credentials: bool,
    defaults_ticket: Option<crate::app::Ticket>,
    pub test: Test,
    test_ticket: Option<crate::app::Ticket>,
    editing_review: bool,
    onion: bool,
    pub test_log: String,
    core_health: Option<Value>,
    pub test_details: bool,
    pub named_server: bool,
    /// The open select menu (field key).
    pub select: Option<String>,
    advanced_connection: bool,
    pub lang_open: bool,
    /// Revealed password fields.
    pub reveal: HashSet<&'static str>,
    /// Fields that lost focus once (hints wait for that or for content).
    pub touched: HashSet<&'static str>,
    focused: Option<&'static str>,
    pub approved: Approved,
    /// The data root the launch opened (an explicit root), where closing a folder returns.
    pub seed: Option<PathBuf>,
    pub seed_explicit: bool,
    /// AppShell's empty-book check ran for this entry into the app.
    validated: bool,
    /// The shell's wordmark assembles after setup created the books (`celebrateBooksCreated`).
    pub celebrate: bool,
    /// Why the imported book this launch should open could not be opened (AppShell's
    /// `importRootError`): the restore screen shows it with "Back to setup".
    pub import_root_error: Option<String>,
}

impl Ui {
    fn checking_folder(&self) -> bool {
        (self.step == 0 && (self.folder_read.is_some() || self.defaults_ticket.is_some()))
            || (self.step == SECURITY_STEP
                && self.form.folder == Folder::Locked
                && self.missing_factor())
    }

    fn needs_import_passphrase(&self) -> bool {
        self.import_selection.as_ref().is_some_and(|s| s.encrypted) && !self.import_unlocked
    }

    fn clear_import_factor(&mut self) {
        self.reveal.remove("folder-factor");
        use zeroize::Zeroize;
        self.import_factor.text.zeroize();
        self.import_factor = TextEdit::new("");
    }

    fn missing_factor(&self) -> bool {
        (self.import_recovery || (self.import_key && !cfg!(windows)))
            && self.import_factor.text.is_empty()
    }

    fn factor_challenge(&mut self, r: &Reply) {
        self.clear_import_factor();
        self.import_key = true;
        self.import_recovery = false;
        self.rotating = r.error_detail["code"] == "security_key_rotating";
        self.previous_registration = false;
        self.key_interrupted = r.error_detail["code"] == "security_key_pending";
    }

    fn add_folder_factor(&mut self, auth: &mut Value) {
        if self.import_key || self.import_recovery {
            crate::app::add_key_factor(auth, self.import_recovery, &self.import_factor.text);
            if self.rotating && self.previous_registration && !self.import_recovery {
                auth["previous_registration"] = json!(true);
            }
            self.clear_import_factor();
        }
    }

    fn relock_import(&mut self) {
        self.clear_import_factor();
        self.import_unlocked = false;
        self.loading_profiles = false;
        self.opening_profile = None;
        self.pending_open = None;
        self.import_snapshot = None;
        self.import_query = TextEdit::new("");
        self.open_error = None;
        self.import_reveal = false;
        self.import_pass = TextEdit::new("");
        self.import_pass.focused = self.needs_import_passphrase();
        self.import_error = Some(t(if self.needs_import_passphrase() {
            "onboarding:import.relocked"
        } else {
            "onboarding:import.reselect"
        }));
    }
}

/// Tags this module sends with.
const TAG_REGTEST: &str = "onboarding.regtest_status";
const TAG_DEFAULTS: &str = "onboarding.defaults";
const TAG_PROJECT: &str = "onboarding.create_project";
const TAG_FOLDER: &str = "onboarding.folder_status";
const TAG_NAMES: &str = "onboarding.folder_names";
const TAG_FOLDER_UNLOCK: &str = "onboarding.folder_unlock";
const TAG_STEP_UNLOCK: &str = "onboarding.folder_step_unlock";
const TAG_SECRETS: &str = "onboarding.secrets_init";
const TAG_COMPLETE: &str = "onboarding.complete";
const TAG_OFFLINE: &str = "onboarding.offline";
const TAG_AI: &str = "onboarding.ai";
const TAG_UNLOCK: &str = "onboarding.import_unlock";
const TAG_PROFILES: &str = "onboarding.import_profiles";
const TAG_SWITCH: &str = "onboarding.import_switch";
const TAG_TEST: &str = "onboarding.electrum_test";

// ---- The gate ---------------------------------------------------------------------------------

/// Welcome is up: `/` without an identity.
pub fn shows(app: &App) -> bool {
    app.onboarding.identity.is_none() && app.route.path() == "/"
}

/// The route guards (`indexRoute` / `appLayoutRoute` `beforeLoad`): `/` with an identity goes to
/// Overview; every app route without one goes to `/`. The dev harness pages stay reachable.
pub fn redirect(app: &App, path: &str) -> Option<String> {
    let has = app.onboarding.identity.is_some();
    if path == "/" || path.is_empty() {
        return has.then(|| "/overview".to_owned());
    }
    (!has && !path.starts_with("/dev/")).then(|| "/".to_owned())
}

/// `App::new`, after the saved preferences: decides what the launch opens. True when the caller
/// should load the shell's reads (the app opens on its launch root); false for Welcome (which
/// reads nothing from the book) or when opening an imported book already loaded them.
pub fn boot(app: &mut App) -> bool {
    let ui = &mut app.onboarding;
    ui.approved = Approved::load();
    ui.seed_explicit = app.launch.explicit_root;
    ui.seed = if app.launch.explicit_root {
        app.launch.data_root.clone()
    } else {
        None
    };
    match app.onboarding.identity.clone() {
        Some(id) => {
            app.onboarding.validated = false;
            if let Some(key) = id.imported.as_deref() {
                // `activateImportProject(identity.importedProject.dataRoot)`: the daemon starts
                // on that book (never on the default root first); the shell's reads follow once
                // it is ready.
                if let Err(e) = activate_imported(app, key) {
                    // The restore screen holds the shell, locked, until "Back to setup".
                    import_root_failed(app, e);
                }
                return false;
            }
            app.encrypted = id.is_encrypted();
            true
        }
        None => {
            enter_welcome(app);
            false
        }
    }
}

/// `activateImportProject` failed: the error (or "Could not open the selected local books
/// folder.") on the restore screen, and the app locked behind it (`setLocked(true)`).
pub fn import_root_failed(app: &mut App, error: String) {
    let error = if error.trim().is_empty() {
        crate::i18n::t("chrome:importRoot.couldNotOpen")
    } else {
        error
    };
    app.onboarding.import_root_error = Some(error);
    app.locked = true;
}

/// The book an identity's imported project names: approved and inspected now, opened once its
/// daemon is ready (a failure then shows the restore screen).
fn activate_imported(app: &mut App, key: &str) -> Result<(), String> {
    let root =
        app.onboarding.approved.by_key(key)?.ok_or(
            "Choose this Kassiber project with the native folder picker before opening it.",
        )?;
    let root = app.onboarding.approved.require(&root)?;
    let sel = projects::inspect(std::path::Path::new(&root))?;
    let encrypted = sel.encrypted;
    switch_to(
        app,
        &sel,
        move |app: &mut App, result: Result<(), String>| match result {
            Ok(()) => {
                app.encrypted = encrypted;
                if app.onboarding.identity.is_some() {
                    app.load_book();
                }
            }
            Err(e) => import_root_failed(app, e),
        },
    );
    Ok(())
}

/// Restarts the daemon on a chosen book folder (`set_data_root`) on the user's own preference
/// files; a book opened by path wants `require_existing_project` on its unlocks, as an explicit
/// root does. `done` runs once the daemon is decided.
fn switch_to(
    app: &mut App,
    sel: &Selection,
    done: impl FnOnce(&mut App, Result<(), String>) + 'static,
) {
    crate::app::switch_root(
        app,
        Some(PathBuf::from(&sel.data_root)),
        Vec::new(),
        move |app: &mut App, result: Result<(), String>| {
            if result.is_ok() {
                app.daemon.launch.explicit_root = true;
                app.launch.explicit_root = true;
            }
            done(app, result)
        },
    );
}

/// `clear_import_project`: back to the launch's own root (and the user's own preference files).
fn clear_import(app: &mut App, done: impl FnOnce(&mut App, Result<(), String>) + 'static) {
    let seed = app.onboarding.seed.clone();
    crate::app::switch_root(
        app,
        seed,
        Vec::new(),
        move |app: &mut App, result: Result<(), String>| {
            if result.is_ok() {
                let explicit = app.onboarding.seed_explicit;
                app.daemon.launch.explicit_root = explicit;
                app.launch.explicit_root = explicit;
            }
            done(app, result)
        },
    );
}

/// Mounts Welcome afresh at `/` (its component state starts over), and, on a dev-seeded launch,
/// asks the daemon whether its book is the regtest demo.
pub fn enter_welcome(app: &mut App) {
    enter_welcome_with(app, true);
}

pub fn enter_welcome_with(app: &mut App, probe: bool) {
    let keep_identity = app.onboarding.identity.take();
    let ui = std::mem::take(&mut *app.onboarding);
    *app.onboarding = Ui {
        identity: keep_identity,
        first_sync_done: ui.first_sync_done,
        approved: ui.approved,
        seed: ui.seed,
        seed_explicit: ui.seed_explicit,
        ..Ui::default()
    };
    app.onboarding.identity = None;
    app.route = Route("/".into());
    app.back.clear();
    app.forward.clear();
    app.shell.close_popups();
    if app.locked {
        app.locked = false;
        *app.lock = Default::default();
    }
    if probe {
        probe_regtest(app);
    }
}

/// `import.meta.env.DEV` + the regtest `status` read (`onboarding-regtest-status`). Headless
/// runs wait for it, so a scene sees what the first visible frame would.
fn probe_regtest(app: &mut App) {
    if !app.onboarding.seed_explicit {
        return;
    }
    app.onboarding.loading_regtest = true;
    let id = app.send("status", Value::Null, TAG_REGTEST);
    if crate::persist::file::tooling_run()
        && let Some(id) = id
    {
        pump_until(
            app,
            |a| !a.pending.contains_key(&id),
            Duration::from_secs(20),
        );
    }
}

pub fn pump_until(app: &mut App, done: impl Fn(&App) -> bool, limit: Duration) {
    let deadline = Instant::now() + limit;
    while (app.switching() || !done(app)) && Instant::now() < deadline {
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.pump();
}

/// Enters the app on the book just chosen or created: Overview, the shell's reads, and the
/// empty-book check armed again.
pub(crate) fn enter_app(app: &mut App, identity: Identity) {
    app.encrypted = identity.is_encrypted();
    app.onboarding.identity = Some(identity);
    app.onboarding.validated = false;
    app.locked = false;
    *app.lock = Default::default();
    app.daemon_auth_required = false;
    app.navigate("/overview");
    app.back.clear();
    app.load_book();
}

/// `resetLocalUiSession` (the lock screen's "Open other books", the empty-book check): the
/// session's reads, notifications and hidden-amounts state go, an opened folder closes, and
/// Welcome takes over. No book is touched.
pub fn reset_local_session(app: &mut App) {
    drop_session(app);
    app.daemon_auth_required = false;
    app.prefs.privacy = crate::app::Privacy::Normal;
    app.shell.recent.clear();
    leave_to_welcome(app);
}

/// Settings' "Reset welcome" (after its confirmation) and a deleted book set.
pub fn reset_welcome(app: &mut App) {
    crate::settings::close(app);
    drop_session(app);
    leave_to_welcome(app);
}

/// Every cached read and screen state of the session goes (the lock's own reset, without
/// leaving the lock up).
fn drop_session(app: &mut App) {
    app.lock_session(false);
    app.locked = false;
    *app.lock = Default::default();
}

/// Welcome on the launch's own root. Inside the demo this is the demo's one way out
/// (`demo::leave_then`): the copy's daemon, preference files and banner never outlive it, so a
/// book set up next lands in the user's own root.
fn leave_to_welcome(app: &mut App) {
    if app.demo.active.is_some() {
        crate::demo::leave_then(app, crate::demo::Then::Welcome);
        return;
    }
    if app
        .onboarding
        .identity
        .as_ref()
        .is_some_and(|i| i.imported.is_some())
    {
        // Errors are ignored here, as the web's `.catch(() => {})`.
        clear_import(app, |_, _| {});
    }
    app.onboarding.identity = None;
    enter_welcome(app);
}

// ---- Start choices ------------------------------------------------------------------------------

/// "Create new books".
pub fn begin_setup(app: &mut App) {
    prepare_setup(app);
    request_folder(app);
}

/// Start in the catalog without inspecting or unlocking the previous database.
pub fn begin_new_set(app: &mut App) {
    if app.onboarding.seed_explicit || app.demo.active.is_some() || app.locked {
        return;
    }
    app.lock_session(true);
    enter_welcome_with(app, false);
    prepare_setup(app);
    separate_project(app, true);
}

fn prepare_setup(app: &mut App) {
    let ui = &mut app.onboarding;
    ui.import_key = false;
    ui.import_recovery = false;
    ui.key_interrupted = false;
    ui.rotating = false;
    cancel_folder_request(ui);
    ui.finish_error = None;
    ui.import_error = None;
    // Only translate untouched defaults, never a user's edited book name.
    ui.form.localize_default_name(app.prefs.lang);
    ui.form.profile = TextEdit::new(crate::i18n::t_in(
        "onboarding:essentials.defaultProfile",
        app.prefs.lang,
    ));
    ui.flow = Flow::Setup;

    ui.defaults_ticket = None;
    ui.defaults = None;
    ui.defaults_asked = true;
    ui.can_migrate_credentials = false;
    ui.form.taken.clear();
}

/// The data folder's `status` (local, like the server list): whether it already holds books,
/// and whether it is encrypted.
fn request_folder(app: &mut App) {
    // A Finish still running, or books it created, decides what the folder is for this Setup.
    if app.onboarding.created.is_some() || app.onboarding.finishing.is_some() {
        return;
    }
    app.onboarding.form.folder = Folder::Unknown;
    app.onboarding.form.books_before = None;
    app.onboarding.folder_request = None;
    app.onboarding.after_names = None;
    app.onboarding.folder_read = Some(app.send_ticket("status", Value::Null, TAG_FOLDER));
}

/// Use only the bundled presets for a fresh file. The previously selected project's
/// dotenv, provider list and credential migration options all belong to that project.
fn separate_project(app: &mut App, locked: bool) {
    let ui = &mut app.onboarding;
    ui.previous_locked = locked;
    ui.form.folder = Folder::NewProject;
    ui.form.books_before = Some(false);
    ui.form.migrate_credentials = false;
    ui.can_migrate_credentials = false;
    ui.defaults_ticket = None;
    ui.defaults = Some(
        crate::settings::backend::TYPES
            .iter()
            .flat_map(|ty| ty.presets)
            .filter_map(|p| {
                let name = match p.id {
                    "electrum" => "fulcrum",
                    "mempool" | "liquid-blockstream" => p.id,
                    "liquid-bullbitcoin" => "liquid",
                    _ => return None,
                };
                let liquid = p.network == "liquidv1";
                Some(BackendRow {
                    name: name.into(),
                    kind: p.protocol.into(),
                    url: p.url.into(),
                    chain: if liquid { "liquid" } else { "bitcoin" }.into(),
                    liquid_opt_in: liquid,
                })
            })
            .collect(),
    );
    // Never use a draft private workspace name as a public file name.
    ui.form.workspace = TextEdit::new("");
    ui.touched.remove("workspace");
    app.onboarding.folder_request =
        Some(app.send_ticket("ui.projects.list", Value::Null, TAG_NAMES));
}

/// Whether the answer being handled is the one `ticket` claims.
fn claimed(app: &App, ticket: &Option<Ticket>) -> bool {
    ticket.as_ref().is_some_and(|t| t.answers(app))
}

/// A folder with books needs a name of the user's: Setup's own suggestion goes, a name the
/// user typed stays (and is checked against the folder's names).
fn ask_for_name(ui: &mut Ui) {
    if !ui.touched.contains("workspace") && !ui.form.workspace.focused {
        ui.form.ask_for_name();
    }
}

/// What a read says of the folder. Until Setup's own books exist it also says whether the
/// folder held books before; after, the books it finds are Setup's.
fn set_folder(ui: &mut Ui, folder: Folder) {
    let created =
        ui.created.is_some() || ui.finishing.as_ref().is_some_and(|f| f.created.is_some());
    if let (Folder::Known { books, .. }, false) = (folder, created) {
        ui.form.books_before = Some(books);
    }
    ui.form.folder = folder;
}

/// The folder's state from a `status` payload.
fn folder_from_status(status: &Value) -> Folder {
    Folder::Known {
        books: status["workspaces"].as_u64().is_some_and(|n| n > 0),
        encrypted: status["database_encrypted"] == true,
    }
}

/// `ui.backends.public_defaults` (`refetchOnMount: "always"` while setup is up): local.
fn request_defaults(app: &mut App) {
    app.onboarding.defaults_asked = true;
    app.onboarding.defaults_ticket = Some(app.send_ticket(
        "ui.backends.public_defaults",
        json!({"include_migration_status":true}),
        TAG_DEFAULTS,
    ));
}

/// A folder read or unlock left before it answered (the security step's, or Finish's while it
/// inspects or unlocks the folder): its answer reaches nobody, so Setup is no longer busy with
/// it. A Finish cancelled after its books exist continues from them on the next Finish; Finish's
/// later requests, which carry no ticket, answer as before.
fn cancel_folder_request(ui: &mut Ui) {
    ui.clear_import_factor();
    let finish_waits = ui
        .finishing
        .as_ref()
        .map(|f| matches!(f.stage, Finish::Inspect | Finish::Unlock));
    match finish_waits {
        // The security step's unlock, or the names read it continues with. The names read
        // Setup sends on its own while the user edits is kept.
        None if ui.submitting => {
            if ui.folder_request.take().is_some() {
                ui.after_names = None;
                ui.submitting = false;
            }
        }
        None => {}
        Some(true) => {
            ui.folder_read = None;
            ui.folder_request = None;
            ui.after_names = None;
            ui.submitting = false;
            if let Some(fin) = ui.finishing.take().filter(|f| f.created.is_some()) {
                ui.created = Some(fin);
            }
        }
        Some(false) => {}
    }
}

pub fn go_back(app: &mut App) {
    let ui = &mut app.onboarding;
    cancel_folder_request(ui);
    // The disabled footer prevents ordinary clicks during Finish. If setup is
    // left anyway, retire its ticket so the reply cannot open the next book.
    if ui.submitting && ui.finishing.is_none() {
        return;
    }
    ui.select = None;
    if ui.step == 1
        && (ui.node.setup || ui.form.backend_mode == Some(BackendMode::Custom))
        && !node::in_progress(ui)
    {
        node::back_to_choices(app);
        return;
    }
    ui.editing_review = false;
    if ui.step == SECURITY_STEP && ui.form.backend_mode == Some(BackendMode::Skip) {
        ui.step = 1;
        return;
    }
    if ui.step > 0 {
        ui.step -= 1;
        return;
    }
    if node::in_progress(ui) {
        ui.step = 1;
        return;
    }
    ui.flow = Flow::Start;
    ui.setup_project = None;
    ui.previous_locked = false;
    // Keep a draft name and the update preference, never a provider key, credentials,
    // server selection or acknowledgements from a different setup.
    ui.form = Form {
        workspace: TextEdit::new(&ui.form.workspace.text),
        update_checks: ui.form.update_checks,
        ..Form::default()
    };
    ui.node = node::State::default();
    ui.defaults_ticket = None;
    ui.focused = None;
    ui.touched.clear();
    ui.reveal.clear();
    // Setup's folder reads answer nobody once it is left.
    ui.folder_read = None;
    ui.folder_request = None;
    ui.after_names = None;
    // Leaving Setup ends its Finish, running or failed after creating the books: "Create new
    // books" next starts another books set, and a late answer finds nothing to continue. Books
    // already created open from Welcome like any other.
    ui.finishing = None;
    ui.created = None;
    ui.submitting = false;
    reset_test(app);
}

pub fn jump(app: &mut App, index: usize) {
    let ui = &mut app.onboarding;
    cancel_folder_request(ui);
    if ui.submitting
        || index >= STEPS.len()
        || (index == 2 && ui.form.backend_mode == Some(BackendMode::Skip))
    {
        return;
    }
    ui.finish_error = None;
    ui.select = None;
    if ui.step == 1 && index != 1 && ui.form.external_core() {
        if index > 1 && rpc::needs_test(app) {
            return;
        }
        if app.onboarding.test == Test::Testing {
            reset_test(app);
        }
    }
    let ui = &mut app.onboarding;
    if ui.step == 1 && index != 1 && ui.form.external_core() {
        ui.node.cancel_search();
    }
    ui.editing_review |= ui.step == STEPS.len() - 1;
    ui.step = index;
}

/// `handleSubmit`: the step's gate, then the next step or `finish`.
pub fn submit(app: &mut App) {
    let ui = &mut app.onboarding;
    if ui.submitting {
        return;
    }
    ui.finish_error = None;
    ui.select = None;
    if ui.checking_folder() || !ui.form.step_complete(ui.step) {
        return;
    }
    if ui.step >= 1 && rpc::needs_test(app) {
        if app.onboarding.step == 1 {
            rpc::test(app);
        } else {
            app.onboarding.step = 1;
        }
        return;
    }
    let ui = &mut app.onboarding;
    if ui.step == 1 && ui.form.external_core() {
        ui.node.cancel_search();
    }
    // A locked folder is unlocked here, so its books set names are known before Review.
    if ui.step == SECURITY_STEP && ui.form.folder == Folder::Locked {
        ui.submitting = true;
        request_folder_unlock(app, TAG_STEP_UNLOCK);
        return;
    }
    if ui.step + 1 < STEPS.len() {
        if ui.editing_review && ui.form.review_complete() {
            ui.step = STEPS.len() - 1;
            ui.editing_review = false;
        } else if ui.step == 1 && ui.form.backend_mode == Some(BackendMode::Skip) {
            ui.step = SECURITY_STEP;
        } else {
            ui.step += 1;
        }
        if ui.step == SECURITY_STEP && ui.form.db_mode == DbMode::Sqlcipher {
            ui.form.passphrase.focused = true;
        }
        return;
    }
    ui.submitting = true;
    if let Err(e) = finish(app) {
        app.onboarding.finish_error = Some(e);
        app.onboarding.submitting = false;
    }
}

/// Save network choices before creating books, then finish assistant setup.
fn finish(app: &mut App) -> Result<(), String> {
    if app.switching() || app.demo.preview {
        return Err(t("onboarding:shell.finishError"));
    }
    let f = &app.onboarding.form;
    let mode = f
        .backend_mode
        .ok_or_else(|| t("onboarding:shell.finishError"))?;
    let offline = mode == BackendMode::Skip;
    let ai_mode = if offline {
        AiMode::Disabled
    } else {
        f.ai_mode()
    };
    let allowed = model::gains_for(&f.tax_country);
    let gains = if allowed.contains(&f.gains) {
        f.gains.clone()
    } else {
        model::default_gains(&f.tax_country)
    };
    let days = if !model::uses_long_term_days(&f.tax_country) {
        0
    } else {
        model::parse_long_term_days(&f.long_term_days.text).unwrap_or(365)
    };
    let updates = !offline && f.update_checks;
    // `setAppUpdateChecksEnabled` first, before any book state; it fails closed. Only a tooling
    // run without a named consent file skips saving an "off", which is what "off" asks for.
    if updates || crate::settings::effects::update_preference_writable() {
        crate::settings::effects::set_update_checks(app, updates);
        if app.settings.prefs.update_checks != updates {
            crate::settings::effects::forget_update_save_failure(app);
            return Err(t("settings:privacy.updatesSaveFailedBody"));
        }
    }
    if let Some(mut done) = app.onboarding.created.take() {
        done.ai_mode = ai_mode;
        app.onboarding.finishing = Some(done);
        apply_network_choice(app);
        return Ok(());
    }
    app.onboarding.finishing = Some(Finished {
        stage: Finish::Inspect,
        mode,
        ai_mode,
        gains,
        days,
        touch_id: None,
        encrypted: false,
        created: None,
        backend_name: None,
        sent: None,
        request: None,
    });
    if app.onboarding.form.folder == Folder::Unknown {
        // Setup's own read failed or has not answered: the folder decides what happens next.
        app.onboarding.folder_read = Some(app.send_ticket("status", Value::Null, TAG_FOLDER));
        return Ok(());
    }
    apply_network_choice(app);
    Ok(())
}

/// Only an explicit Offline choice changes this machine-wide preference. Choosing a
/// node or provider must never turn networking back on.
fn apply_network_choice(app: &mut App) {
    if app.onboarding.form.backend_mode == Some(BackendMode::Skip) {
        if app.switching() || app.demo.preview {
            finish_failed(app, t("settings:privacy.offlineFailed"));
            return;
        }
        if let Some(fin) = app.onboarding.finishing.as_mut() {
            fin.stage = Finish::Offline;
        }
        finish_send(
            app,
            "ui.network.offline.set",
            json!({"enabled": true}),
            TAG_OFFLINE,
        );
    } else {
        after_network_choice(app);
    }
}

fn after_network_choice(app: &mut App) {
    let Some(fin) = app.onboarding.finishing.as_mut() else {
        return;
    };
    if fin.created.is_none() {
        store_books(app);
    } else if app.onboarding.form.folder == Folder::Locked {
        fin.stage = Finish::Unlock;
        send_folder_unlock(app);
    } else {
        after_complete(app);
    }
}

/// The folder opened with its passphrase: its state, then its books set names.
fn after_unlock(app: &mut App, r: &Reply, then: AfterNames) {
    let ui = &mut app.onboarding;
    set_folder(ui, folder_from_status(&r.data["status"]));
    // The passphrase opened the folder; the form keeps no copy of it.
    ui.form.passphrase = TextEdit::new("");
    ui.after_names = Some(then);
    if ui.defaults.is_none() && ui.defaults_ticket.is_none() {
        request_defaults(app);
    }
    app.onboarding.folder_request =
        Some(app.send_ticket("ui.profiles.snapshot", Value::Null, TAG_NAMES));
}

/// After the folder is known: unlock it, encrypt it, or create the books.
fn store_books(app: &mut App) {
    let folder = app.onboarding.form.folder;
    let f = &app.onboarding.form;
    let encrypted = folder.encrypted(f.db_mode);
    // Only a new, unencrypted folder takes setup's storage choice.
    let init = !folder.keeps_storage() && encrypted;
    let touch_id = if init { setup_touch_id(f) } else { None };
    let Some(fin) = app.onboarding.finishing.as_mut() else {
        return;
    };
    fin.encrypted = encrypted;
    fin.touch_id = touch_id;
    if folder == Folder::NewProject {
        if !f.review_complete() {
            finish_failed(app, t("onboarding:shell.finishError"));
            return;
        }
        fin.stage = Finish::CreateProject;
        let mut args = json!({"name": f.workspace.text.trim(), "select": true});
        if encrypted {
            args["auth_response"] = json!({"passphrase_secret": f.passphrase.text});
        }
        finish_send(app, "ui.projects.create", args, TAG_PROJECT);
    } else if folder == Folder::Locked {
        fin.stage = Finish::Unlock;
        send_folder_unlock(app);
    } else if init {
        fin.stage = Finish::Secrets;
        let f = &app.onboarding.form;
        let args = json!({"auth_response": {"passphrase_secret": f.passphrase.text}, "migrate_credentials": app.onboarding.can_migrate_credentials && f.migrate_credentials});
        finish_send(app, "ui.secrets.init", args, TAG_SECRETS);
    } else {
        send_complete(app);
    }
}

fn folder_key_challenge(r: &Reply) -> bool {
    matches!(
        r.error_detail["code"].as_str(),
        Some("security_key_required" | "security_key_pending" | "security_key_rotating")
    )
}

fn send_folder_unlock(app: &mut App) {
    request_folder_unlock(app, TAG_FOLDER_UNLOCK);
}

fn request_folder_unlock(app: &mut App, tag: &'static str) {
    let ui = &mut app.onboarding;
    if ui.missing_factor() {
        cancel_folder_request(ui);
        ui.submitting = false;
        ui.step = SECURITY_STEP;
        ui.reveal.clear();
        return;
    }
    let mut args = json!({"auth_response": {"passphrase_secret": ui.form.passphrase.text}});
    ui.add_folder_factor(&mut args["auth_response"]);
    app.onboarding.folder_request = Some(app.send_ticket("daemon.unlock", args, tag));
}

/// Sends one of Finish's requests: its answer reaches only the Finish that sent it.
fn finish_send(app: &mut App, kind: &str, args: Value, tag: &'static str) {
    let ticket = app.send_ticket(kind, args, tag);
    if let Some(f) = app.onboarding.finishing.as_mut() {
        f.request = Some(ticket);
    }
}

/// Whether the answer being handled is the running Finish's.
fn finish_claimed(app: &App) -> bool {
    app.onboarding
        .finishing
        .as_ref()
        .is_some_and(|f| claimed(app, &f.request))
}

/// After `ui.onboarding.complete`: the assistant's provider, or the app.
fn after_complete(app: &mut App) {
    let ai_mode = app
        .onboarding
        .finishing
        .as_ref()
        .map(|f| f.ai_mode)
        .unwrap_or(AiMode::Disabled);
    match provider_args(app, ai_mode) {
        Some(args) => {
            if let Some(f) = app.onboarding.finishing.as_mut() {
                f.stage = Finish::AiCreate(args.clone());
            }
            finish_send(app, "ai.providers.create", args, TAG_AI);
        }
        None => finish_done(app),
    }
}

fn send_complete(app: &mut App) {
    // A locked folder treated as existing can turn out to be empty after unlock.
    if !app.onboarding.form.connections_complete() {
        finish_failed(app, t("onboarding:connections.default.choose"));
        app.onboarding.step = 1;
        return;
    }
    let Some(fin) = app.onboarding.finishing.as_mut() else {
        return;
    };
    fin.stage = Finish::Complete;
    let form = &app.onboarding.form;
    fin.sent = Some((form.tax_country.clone(), form.fiat.clone()));
    let args = form.complete_args(fin.mode, fin.days, &fin.gains.clone());
    finish_send(app, "ui.onboarding.complete", args, TAG_COMPLETE);
}

/// The provider the assistant step chose, or None to skip that part.
fn provider_args(app: &App, ai_mode: AiMode) -> Option<Value> {
    if ai_mode == AiMode::Disabled {
        return None;
    }
    let c = app.onboarding.form.ai_choice()?;
    let mut args = json!({
        "name": c.name,
        "display_name": c.display_name,
        "base_url": c.base_url,
        "kind": c.kind,
        "acknowledged": c.acknowledged,
    });
    if c.kind != "local" {
        // A retry can update a provider saved before a keychain failure.
        let access = if app.onboarding.form.ai.restrict {
            "restricted"
        } else {
            "full"
        };
        args["agent_access"] = json!(access);
    }
    if let Some(fmt) = c.api_format {
        args["api_format"] = json!(fmt);
    }
    Some(args)
}

/// After the provider is saved: its API key (to the daemon's keychain store), then the default.
fn after_provider(app: &mut App, args: &Value) {
    let key = app.onboarding.form.ai_choice().and_then(|c| c.api_key);
    match key {
        Some(k) => {
            if let Some(f) = app.onboarding.finishing.as_mut() {
                f.stage = Finish::AiKey(args.clone());
            }
            finish_send(
                app,
                "ai.providers.set_api_key",
                json!({"name": args["name"], "api_key": k}),
                TAG_AI,
            );
        }
        None => set_default_provider(app, args),
    }
}

fn set_default_provider(app: &mut App, args: &Value) {
    if let Some(f) = app.onboarding.finishing.as_mut() {
        f.stage = Finish::AiDefault;
    }
    finish_send(
        app,
        "ai.providers.set_default",
        json!({"name": args["name"]}),
        TAG_AI,
    );
}

fn finish_failed(app: &mut App, msg: String) {
    // A Finish the user left answers nobody.
    if app.onboarding.finishing.is_none() && !app.onboarding.submitting {
        return;
    }
    // Once the books exist, a retry picks up after them.
    let finishing = app.onboarding.finishing.take();
    if let Some(fin) = finishing.filter(|f| f.created.is_some()) {
        app.onboarding.created = Some(fin);
    }
    app.onboarding.submitting = false;
    app.onboarding.finish_error = Some(msg);
}

/// The last step of `finish`: the identity, and Overview.
fn finish_done(app: &mut App) {
    let Some(fin) = app.onboarding.finishing.take() else {
        return;
    };
    let f = &app.onboarding.form;
    let (workspace, name) = fin.created.clone().unwrap_or_else(|| {
        (
            model::or(f.workspace.text.trim(), model::DEFAULT_BOOKS_NAME).to_owned(),
            model::or(f.profile.text.trim(), "Private").to_owned(),
        )
    });
    let (tax_country, fiat) = fin
        .sent
        .clone()
        .unwrap_or_else(|| (f.tax_country.clone(), f.fiat.clone()));
    let identity = Identity {
        name: name.clone(),
        workspace,
        country: model::iso(&tax_country).unwrap_or("Generic").to_owned(),
        encrypted: fin.encrypted,
        project_alias: None,
        profile: name,
        tax_country: Some(tax_country),
        fiat_currency: Some(fiat),
        tax_long_term_days: Some(fin.days),
        gains_algorithm: Some(fin.gains.clone()),
        database_mode: Some(
            if fin.encrypted {
                "sqlcipher"
            } else {
                "plaintext"
            }
            .into(),
        ),
        backend_setup_mode: Some(fin.mode.id().into()),
        ai_setup_mode: Some(fin.ai_mode.id().into()),
        imported: app
            .onboarding
            .setup_project
            .take()
            .map(|root| crate::persist::model::book_key(Some(&root))),
    };
    // Existing providers are shared across books. Only an explicit switch change
    // affects their visibility. "Set up later" preserves the desktop preference.
    if f.keeps_assistant() {
        if let Some(on) = f
            .existing_ai_features
            .filter(|_| f.backend_mode != Some(BackendMode::Skip))
        {
            app.prefs.ai_features = on;
        }
    } else if fin.ai_mode == AiMode::Disabled {
        app.prefs.ai_features = false;
    } else if fin.stage == Finish::AiDefault {
        app.prefs.ai_features = true;
    }
    // The passphrase leaves the UI's memory with the form.
    app.onboarding.form = Form::default();
    app.onboarding.node.setup = false;
    app.onboarding.node.setup_backend = fin.backend_name;
    app.onboarding.node.clear_detection();
    reset_test(app);
    app.onboarding.created = None;
    app.onboarding.submitting = false;
    app.onboarding.celebrate = true;
    enter_app(app, identity);
    // Setup ends as an unlock does: the sun breaks over the limb into the app, the wordmark
    // centred (no lock screen placed it).
    app.dawn.mark = None;
    app.dawn.content = None;
    crate::art::begin_sunrise(app);
}

// ---- Opening an existing folder -----------------------------------------------------------------

/// "Open existing books": the native folder picker, then `select_import_project_directory`.
pub fn begin_import(app: &mut App, tx: &mut Tx) {
    if app.switching() {
        return;
    }
    let ui = &mut app.onboarding;
    if ui.importing || ui.submitting || ui.loading_profiles || ui.opening_profile.is_some() {
        return;
    }
    ui.finish_error = None;
    // Keep the current list until another folder is accepted. Cancel is a no-op.
    ui.importing = true;
    let options = rune::FileDialogOptions {
        title: t("onboarding:import.chooseFolder"),
        directory: ui
            .import_selection
            .as_ref()
            .map(|s| PathBuf::from(&s.state_root))
            .or_else(projects::picker_root),
        ..Default::default()
    };
    tx.open_folder(
        options,
        |a: &mut App, r: rune::FileDialogResult, _tx: &mut Tx| {
            finish_picker(a, r);
        },
    );
}

fn finish_picker(app: &mut App, result: rune::FileDialogResult) {
    if !std::mem::take(&mut app.onboarding.importing) || !shows(app) {
        return;
    }
    match result {
        Ok(Some(path)) => picked(app, &path),
        Ok(None) => {}
        Err(_) => {
            app.onboarding.open_error = None;
            app.onboarding.import_error = Some(t("onboarding:shell.errorImportProject"));
        }
    }
}

/// A folder came back from the picker (or a test injected one): inspect, approve, open. The
/// "Open existing books" button keeps its spinner until the folder's daemon is ready.
pub fn picked(app: &mut App, path: &std::path::Path) {
    app.onboarding.open_error = None;
    let failed = |app: &mut App, e: String| {
        app.onboarding.importing = false;
        app.onboarding.import_error = Some(if e.is_empty() {
            t("onboarding:shell.errorImportProject")
        } else {
            e
        });
    };
    let sel = match projects::inspect(path)
        .and_then(|sel| app.onboarding.approved.approve(&sel.data_root).map(|_| sel))
    {
        Ok(sel) => sel,
        Err(e) => return failed(app, e),
    };
    // Choosing the current folder again does not restart its daemon.
    if app.onboarding.import_selection.as_ref() == Some(&sel) {
        app.onboarding.importing = false;
        app.onboarding.import_error = None;
        app.onboarding.import_path_visible = true;
        if app.onboarding.import_snapshot.is_none() {
            if app.onboarding.import_unlocked {
                refresh_import_profiles(app);
            } else if !sel.encrypted {
                unlock_import(app, None);
            }
        }
        return;
    }
    // Never submit a passphrase drafted for the previous folder.
    let ui = &mut app.onboarding;
    ui.importing = true;
    ui.clear_import_factor();
    ui.import_pass = TextEdit::new("");
    ui.import_reveal = false;
    ui.import_error = None;
    let opened = sel.clone();
    switch_to(
        app,
        &sel,
        move |app: &mut App, result: Result<(), String>| {
            if let Err(e) = result {
                // A failed switch leaves the previous daemon and selection in place.
                return failed(app, e);
            }
            app.onboarding.importing = false;
            app.onboarding.import_snapshot = None;
            app.onboarding.import_query = TextEdit::new("");
            let encrypted = opened.encrypted;
            app.encrypted = encrypted;
            app.onboarding.import_selection = Some(opened);
            app.onboarding.import_path_visible = false;
            app.onboarding.import_unlocked = false;
            app.onboarding.import_reveal = false;
            app.onboarding.open_error = None;
            app.onboarding.import_pass = TextEdit::new("");
            app.onboarding.import_pass.focused = encrypted;
            app.onboarding.import_key = app
                .daemon_ready
                .as_ref()
                .is_some_and(|s| s["security_key"] == true);
            app.onboarding.import_recovery = false;
            app.onboarding.key_interrupted = false;
            app.onboarding.rotating = false;
            if !encrypted {
                unlock_import(app, None);
            }
        },
    );
}

/// `unlockAndLoadImportedProfiles`: `daemon.unlock` on the opened folder, then its books.
pub fn unlock_import(app: &mut App, passphrase: Option<String>) {
    let ui = &mut app.onboarding;
    ui.loading_profiles = true;
    ui.import_error = None;
    ui.open_error = None;
    let mut args = json!({"require_existing_project": true});
    if let Some(p) = passphrase.filter(|p| !p.is_empty()) {
        args["auth_response"] = json!({"passphrase_secret":p});
        ui.add_folder_factor(&mut args["auth_response"]);
    }
    app.send("daemon.unlock", args, TAG_UNLOCK);
}

pub fn submit_import_pass(app: &mut App) {
    let p = app.onboarding.import_pass.text.clone();
    if p.is_empty()
        || app.onboarding.missing_factor()
        || app.onboarding.loading_profiles
        || app.onboarding.importing
        || app.switching()
    {
        return;
    }
    // `.finally(() => setPassphrase(""))`.
    app.onboarding.import_pass = TextEdit::new("");
    app.onboarding.import_pass.focused = true;
    app.onboarding.import_reveal = false;
    unlock_import(app, Some(p));
}

pub fn refresh_import_profiles(app: &mut App) {
    app.onboarding.loading_profiles = true;
    app.onboarding.import_error = None;
    app.send("ui.profiles.snapshot", Value::Null, TAG_PROFILES);
}

/// `openProfile`: switch to the book, then enter it.
pub fn open_profile(app: &mut App, workspace: Value, profile: Value) {
    if app.onboarding.opening_profile.is_some() || app.onboarding.importing || app.switching() {
        return;
    }
    let id = profile["id"].as_str().unwrap_or_default().to_owned();
    app.onboarding.open_error = None;
    app.onboarding.opening_profile = Some(id.clone());
    app.onboarding.pending_open = Some((workspace, profile));
    app.send("ui.profiles.switch", json!({"profile_id": id}), TAG_SWITCH);
}

/// "Back to new setup": the folder closes and Welcome starts over.
pub fn cancel_import(app: &mut App) {
    app.onboarding.clear_import_factor();
    app.onboarding.import_error = None;
    app.onboarding.import_pass = TextEdit::new("");
    clear_import(
        app,
        |app: &mut App, result: Result<(), String>| match result {
            Ok(()) => {
                let ui = &mut app.onboarding;
                ui.import_selection = None;
                ui.import_query = TextEdit::new("");
                ui.import_snapshot = None;
                ui.loading_profiles = false;
                ui.flow = Flow::Start;
            }
            Err(e) => {
                app.onboarding.import_error = Some(if e.is_empty() {
                    t("onboarding:shell.errorReturnDefaultRoot")
                } else {
                    e
                });
            }
        },
    );
}

fn identity_from_profile(app: &App, workspace: &Value, profile: &Value) -> Identity {
    let sel = app.onboarding.import_selection.clone();
    let encrypted = sel.as_ref().is_some_and(|s| s.encrypted);
    let country = profile["taxCountry"]
        .as_str()
        .map(str::to_lowercase)
        .filter(|c| crate::reports::books::model::country(c).is_some())
        .unwrap_or_else(|| "generic".into());
    let days = profile["taxLongTermDays"]
        .as_f64()
        .filter(|d| d.is_finite())
        .map(|d| d.max(0.0) as u32)
        .unwrap_or(if model::uses_long_term_days(&country) {
            365
        } else {
            0
        });
    let gains = profile["gainsAlgorithm"]
        .as_str()
        .filter(|g| model::GAINS_ALGORITHMS.contains(g))
        .map(str::to_owned)
        .unwrap_or_else(|| model::default_gains(&country));
    let name = profile["name"].as_str().unwrap_or_default().to_owned();
    Identity {
        name: name.clone(),
        workspace: workspace["name"].as_str().unwrap_or_default().to_owned(),
        country: model::iso(&country).unwrap_or("Generic").to_owned(),
        encrypted,
        profile: name,
        fiat_currency: profile["fiatCurrency"]
            .as_str()
            .or(workspace["currency"].as_str())
            .map(str::to_owned),
        tax_country: Some(country),
        tax_long_term_days: Some(days),
        gains_algorithm: Some(gains),
        database_mode: Some(if encrypted { "sqlcipher" } else { "plaintext" }.into()),
        imported: sel
            .map(|s| crate::persist::model::book_key(Some(std::path::Path::new(&s.data_root)))),
        ..Identity::default()
    }
}

// ---- Regtest demo ------------------------------------------------------------------------------

/// "Open Regtest Demo" (and its automatic open): the launch book, as the demo's identity.
pub fn open_regtest(app: &mut App) {
    let Some(status) = app.onboarding.regtest.clone() else {
        return;
    };
    if app.onboarding.opening_regtest {
        return;
    }
    app.onboarding.opening_regtest = true;
    app.onboarding.finish_error = None;
    app.onboarding.import_error = None;
    let s = |k: &str, d: &str| {
        status[k]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(d)
            .to_owned()
    };
    let profile = s("current_profile", "Regtest Demo");
    let encrypted = status["database_encrypted"].as_bool().unwrap_or(false);
    // `regtestDemoImportedProject`: only a folder the picker approved and opened is imported.
    let imported = status["data_root"]
        .as_str()
        .filter(|r| {
            app.onboarding
                .import_selection
                .as_ref()
                .is_some_and(|s| &s.data_root == r)
        })
        .map(|r| crate::persist::model::book_key(Some(std::path::Path::new(r))));
    let identity = Identity {
        name: profile.clone(),
        workspace: s("current_workspace", "Regtest Demo"),
        country: "AT".into(),
        encrypted,
        profile,
        tax_country: Some("at".into()),
        fiat_currency: Some("EUR".into()),
        tax_long_term_days: Some(0),
        gains_algorithm: Some("MOVING_AVERAGE_AT".into()),
        database_mode: Some(if encrypted { "sqlcipher" } else { "plaintext" }.into()),
        backend_setup_mode: Some("custom".into()),
        imported,
        ..Identity::default()
    };
    if let Some(k) = model::book_identity_key(Some(&identity), app.daemon.data_root()) {
        app.onboarding.first_sync_done.insert(k, true);
    }
    app.onboarding.opening_regtest = false;
    enter_app(app, identity);
}

/// The automatic open (`autoOpenedRegtestRef`): once per Welcome mount.
fn maybe_auto_open_regtest(app: &mut App) {
    let ui = &app.onboarding;
    if ui.import_selection.is_some()
        || ui.flow != Flow::Start
        || ui.loading_regtest
        || ui.regtest.is_none()
        || ui.opening_regtest
        || ui.auto_opened_regtest
    {
        return;
    }
    app.onboarding.auto_opened_regtest = true;
    open_regtest(app);
}

// ---- Electrum test ------------------------------------------------------------------------------

/// Test exactly the transport that would be saved, only on explicit request.
pub fn run_electrum_test(app: &mut App) {
    if crate::shell::offline(app) {
        return;
    }
    let f = &app.onboarding.form;
    let url = model::electrum_url(&f.backend_host.text, &f.backend_port.text, f.use_ssl);
    let hint = model::endpoint_hint(f.backend_kind, &f.effective_backend_url());
    if f.backend_mode != Some(BackendMode::Custom)
        || f.backend_kind != BackendKind::Electrum
        || hint.is_some()
        || !f.proxy_complete()
        || !f.ca_complete()
    {
        let msg = t(hint.unwrap_or(if !f.proxy_complete() {
            "onboarding:connections.proxyHint"
        } else {
            "onboarding:connections.caHint"
        }));
        reset_test(app);
        app.onboarding.test = Test::Fail;
        app.onboarding.test_log = msg;
        return;
    }
    let mut args =
        json!({"url": url, "trust_self_signed": false, "chain":"bitcoin", "network":"main"});
    if f.use_ssl && !f.certificate.text.trim().is_empty() {
        args["certificate"] = json!(f.certificate.text.trim());
    }
    if let Some(proxy) = f.backend_proxy() {
        args["proxy"] = json!(proxy);
    }
    app.onboarding.test = Test::Testing;
    app.onboarding.test_details = false;
    app.onboarding.test_log.clear();
    app.onboarding.test_ticket = Some(app.send_ticket("ui.backends.electrum.test", args, TAG_TEST));
}

fn choose_existing(app: &mut App) {
    let name = crate::core_rpc::available_name(app, &t("connections:add.core.localName"));
    let named = app.onboarding.named_server;
    let f = &mut app.onboarding.form;
    f.backend_mode = Some(BackendMode::Custom);
    if f.backend_name.text.is_empty() || (!named && f.backend_name.text == "home-node") {
        model::set_text(&mut f.backend_name, &name);
    }
    rpc::reset_login(app);
    if app.onboarding.form.manual_core()
        && crate::core_rpc::direct(
            &app.onboarding.form.backend_url.text,
            app.onboarding.form.use_proxy,
        )
    {
        node::search(app, None);
    }
}

fn choose_protocol(app: &mut App, kind: BackendKind) {
    let base = if kind == BackendKind::BitcoinRpc {
        "Bitcoin Core".to_owned()
    } else {
        t("connections:add.core.localName")
    };
    let name = crate::core_rpc::available_name(app, &base);
    let f = &mut app.onboarding.form;
    if f.backend_kind == kind {
        return;
    }
    if !app.onboarding.named_server {
        model::set_text(&mut f.backend_name, &name);
    }
    // RPC and Esplora share one URL editor, never an endpoint.
    f.backend_url = TextEdit::new(if kind == BackendKind::BitcoinRpc {
        f.use_proxy = false;
        crate::core_rpc::default_url("main")
    } else {
        String::new()
    });
    f.backend_kind = kind;
    rpc::reset_login(app);
    if kind == BackendKind::BitcoinRpc {
        node::search(app, None);
    }
}

pub fn reset_test(app: &mut App) {
    app.onboarding.core_health = None;
    app.onboarding.test_ticket = None;
    app.onboarding.test = Test::Idle;
    app.onboarding.test_details = false;
    app.onboarding.test_log.clear();
}

// ---- Replies -----------------------------------------------------------------------------------

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    node::reply(app, tag, r);
    // A book opened from the books menu or the lock screen becomes the identity
    // (`identityFromProject`), and its folder is approved (`approve_daemon_project_response`).
    if matches!(r.kind.as_str(), "ui.projects.select" | "ui.projects.create")
        && r.error.is_none()
        && let Some(root) = r.data["project"]["data_root"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
    {
        if let Err(e) = app.onboarding.approved.approve(root) {
            app.toast(
                crate::app::ToastTone::Error,
                &t("chrome:projects.approveFailedTitle"),
                Some(format!("{} {e}", t("chrome:projects.approveFailedBody"))),
                Some("project-approve"),
            );
        }
        if r.kind == "ui.projects.select" {
            project_selected(app, &r.data);
        }
    }
    match tag {
        "app.projects" if r.error.is_none() => {
            if let Some(identity) = app.onboarding.identity.as_mut() {
                identity.project_alias = catalog_alias(&r.data, app.daemon.data_root());
            }
        }
        "app.profiles" => empty_book_check(app, r),
        // A finished refresh: the book's first sync is behind it (`markFirstSyncDone`).
        "app.freshness_run" if r.error.is_none() => {
            if let Some(k) =
                model::book_identity_key(app.onboarding.identity.as_ref(), app.daemon.data_root())
            {
                app.onboarding.first_sync_done.insert(k, true);
            }
        }
        TAG_REGTEST => {
            app.onboarding.loading_regtest = false;
            let d = &r.data;
            let is_regtest = r.error.is_none()
                && (d["data_root"].as_str().is_some_and(is_regtest_demo_root)
                    || d["current_workspace"] == "Regtest Demo"
                    || d["default_backend"] == "core-regtest");
            app.onboarding.regtest = is_regtest.then(|| d.clone());
            maybe_auto_open_regtest(app);
        }
        TAG_DEFAULTS
            if app
                .onboarding
                .defaults_ticket
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app)) =>
        {
            app.onboarding.defaults_ticket = None;
            app.onboarding.can_migrate_credentials =
                r.error.is_none() && r.data["can_migrate_credentials"] == true;
            if !app.onboarding.can_migrate_credentials {
                app.onboarding.form.migrate_credentials = false;
            }
            app.onboarding.defaults = r.error.is_none().then(|| {
                r.data["backends"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|b| {
                        let s =
                            |k: &str| b[k].as_str().map(str::trim).unwrap_or_default().to_owned();
                        BackendRow {
                            name: s("name"),
                            kind: s("kind"),
                            url: s("url"),
                            chain: if s("chain").is_empty() {
                                "bitcoin".into()
                            } else {
                                s("chain")
                            },
                            liquid_opt_in: b["liquid_opt_in"] == true,
                        }
                    })
                    .filter(|b| !b.name.is_empty() && !b.kind.is_empty() && !b.url.is_empty())
                    .collect()
            });
        }
        TAG_OFFLINE | TAG_PROJECT | TAG_SECRETS | TAG_COMPLETE | TAG_AI if !finish_claimed(app) => {
        }
        TAG_PROJECT => {
            if r.error.is_some() {
                if matches!(
                    r.error_detail["code"].as_str(),
                    Some("project_exists" | "database_exists")
                ) {
                    let name = app.onboarding.form.workspace.text.trim().to_owned();
                    app.onboarding.form.taken.push(name);
                    app.onboarding.step = 0;
                    finish_failed(app, t("onboarding:essentials.fileTaken"));
                } else if r.error_detail["code"] == "validation" {
                    app.onboarding.step = 0;
                    finish_failed(app, t("onboarding:essentials.fileInvalid"));
                } else {
                    finish_failed(app, t("onboarding:shell.projectFailed"));
                }
                return;
            }
            let project = &r.data["project"];
            let Some(root) = project["data_root"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
            else {
                finish_failed(app, t("onboarding:shell.projectFailed"));
                return;
            };
            let encrypted = app
                .onboarding
                .finishing
                .as_ref()
                .is_some_and(|f| f.encrypted);
            if r.data["unlocked"] != true
                || project["id"].as_str().is_none_or(str::is_empty)
                || project["id"] != r.data["selected_project_id"]
                || project["encrypted"] != encrypted
            {
                finish_failed(app, t("onboarding:shell.projectFailed"));
                return;
            }
            // Retire the previous file's cached status, pending reads and Touch ID scope.
            app.reset_book_state();
            crate::secrets::note_status_root(app, project);
            let ui = &mut app.onboarding;
            ui.setup_project = Some(PathBuf::from(root));
            ui.previous_locked = false;
            ui.folder_request = None;
            ui.form.folder = Folder::Known {
                books: false,
                encrypted,
            };
            ui.form.passphrase = TextEdit::new("");
            ui.form.confirm = TextEdit::new("");
            ui.form.taken.clear();
            if let Some(SubmittedPassphrase(passphrase)) =
                ui.finishing.as_mut().and_then(|f| f.touch_id.take())
            {
                crate::secrets::enroll_after_setup(app, passphrase);
            }
            send_complete(app);
        }
        TAG_OFFLINE => {
            if r.error.is_none() && r.data["offline"] == true {
                after_network_choice(app);
            } else {
                finish_failed(app, t("settings:privacy.offlineFailed"));
            }
        }
        TAG_SECRETS => match &r.error {
            Some(e) if r.error_detail["code"] == "auth_required" => {
                let _ = e;
                finish_failed(app, t("onboarding:shell.passphraseRequired"));
            }
            Some(_) => {
                let msg = r.error_detail["message"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| t("onboarding:shell.errorInitSqlcipher"));
                finish_failed(app, msg);
            }
            None => {
                let submitted = app
                    .onboarding
                    .finishing
                    .as_mut()
                    .and_then(|f| f.touch_id.take());
                if let Some(SubmittedPassphrase(passphrase)) = submitted {
                    crate::secrets::enroll_after_setup(app, passphrase);
                }
                // The folder is encrypted now: a retry does not encrypt it again.
                app.onboarding.form.folder = Folder::Known {
                    books: false,
                    encrypted: true,
                };
                send_complete(app);
            }
        },
        TAG_COMPLETE => match &r.error {
            Some(_) if r.error_detail["code"] == "auth_required" => {
                finish_failed(app, t("onboarding:shell.passphraseRequired"))
            }
            Some(_)
                if r.error_detail["code"] == "conflict"
                    && r.error_detail["details"]["field"] == "backend_name" =>
            {
                let ui = &mut app.onboarding;
                let key = if !ui.named_server
                    && !node::selected(&ui.form)
                    && let Some(name) = r.error_detail["details"]["suggestion"].as_str()
                {
                    model::set_text(&mut ui.form.backend_name, name);
                    "connections:add.core.suggested"
                } else {
                    "connections:add.core.nameTaken"
                };
                finish_failed(app, t(key));
                app.onboarding.step = 1;
                app.onboarding.form.backend_name.focused = true;
            }
            // The books set name is taken (the folder's names could not be read before).
            Some(_) if r.error_detail["details"]["field"] == "workspace_label" => {
                let name = app.onboarding.form.workspace.text.trim().to_owned();
                app.onboarding.form.taken.push(name);
                finish_failed(app, t("onboarding:essentials.booksNameTaken"));
                app.onboarding.step = 0;
            }
            Some(_) => finish_failed(
                app,
                r.error_detail["message"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| t("onboarding:shell.finishError")),
            ),
            None => {
                let name = |k: &str| r.data[k]["name"].as_str().unwrap_or_default().to_owned();
                let created = (name("workspace"), name("profile"));
                let form = &app.onboarding.form;
                if form.external_core() && app.onboarding.test == Test::Ok {
                    let route = json!({"name":r.data["backend"]["name"],"kind":"bitcoinrpc","chain":"bitcoin","network":"main","url":form.custom_endpoint(),"tor_proxy":form.backend_proxy()});
                    let picked = crate::core_status::selection(app, &route);
                    crate::core_status::connected(app, picked);
                }
                // The transaction knows whether the folder held books; another client may have
                // created some since Setup read it. Such a folder's assistant is kept.
                if r.data["existing_installation"] == true {
                    app.onboarding.form.books_before = Some(true);
                }
                if let Some(f) = app.onboarding.finishing.as_mut() {
                    f.created = Some(created);
                    f.backend_name = r.data["backend"]["name"].as_str().map(str::to_owned);
                }
                after_complete(app);
            }
        },
        TAG_FOLDER => {
            if !claimed(app, &app.onboarding.folder_read) {
                return;
            }
            app.onboarding.folder_read = None;
            let inspecting = app
                .onboarding
                .finishing
                .as_ref()
                .is_some_and(|f| f.stage == Finish::Inspect);
            match &r.error {
                None => {
                    let folder = folder_from_status(&r.data);
                    if !app.onboarding.seed_explicit && folder.keeps_storage() {
                        separate_project(app, false);
                        if inspecting {
                            finish_failed(app, t("onboarding:shell.folderHasBooks"));
                            app.onboarding.step = 0;
                        }
                        return;
                    }
                    set_folder(&mut app.onboarding, folder);
                    if !inspecting {
                        request_defaults(app);
                    }
                    // The names already in use, so the books set name can be checked as typed.
                    if app.onboarding.form.folder.has_books() {
                        if inspecting {
                            // Finish found books Setup did not know of: the name and the review
                            // are for a new folder, so the user checks them first.
                            app.onboarding.finishing = None;
                            app.onboarding.submitting = false;
                            app.onboarding.finish_error =
                                Some(t("onboarding:shell.folderHasBooks"));
                            app.onboarding.step = 0;
                        }
                        ask_for_name(&mut app.onboarding);
                        app.onboarding.folder_request =
                            Some(app.send_ticket("ui.profiles.snapshot", Value::Null, TAG_NAMES));
                        return;
                    }
                }
                Some(_) if inspecting => {
                    let msg = r.error_detail["message"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| t("onboarding:shell.finishError"));
                    finish_failed(app, msg);
                    return;
                }
                // Not evidence either way: finishing reads it again.
                Some(_) => request_defaults(app),
            }
            if inspecting {
                apply_network_choice(app);
            }
        }
        TAG_NAMES | TAG_STEP_UNLOCK | TAG_FOLDER_UNLOCK
            if !claimed(app, &app.onboarding.folder_request) => {}
        TAG_STEP_UNLOCK | TAG_FOLDER_UNLOCK
            if r.error.is_some()
                && (app.onboarding.import_key
                    || app.onboarding.import_recovery
                    || folder_key_challenge(r)) =>
        {
            let ui = &mut app.onboarding;
            // Preserve any completed setup work when another factor is required.
            cancel_folder_request(ui);
            ui.submitting = false;
            if folder_key_challenge(r) {
                ui.factor_challenge(r);
            } else {
                ui.finish_error = Some(crate::app::credential_failure(r, true));
            }
            ui.step = SECURITY_STEP;
            ui.reveal.clear();
        }
        TAG_NAMES => {
            app.onboarding.folder_request = None;
            // Once Setup created its books, their own name is not a conflict.
            if r.error.is_none() && app.onboarding.created.is_none() {
                let key = if app.onboarding.form.folder == Folder::NewProject {
                    "projects"
                } else {
                    "workspaces"
                };
                app.onboarding.form.taken = r.data[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|w| w["name"].as_str().map(str::to_owned))
                    .collect();
            }
            // A failed read is not evidence: the daemon still refuses a taken name.
            let taken = app.onboarding.form.name_taken();
            match app.onboarding.after_names.take() {
                Some(AfterNames::Review) => {
                    app.onboarding.submitting = false;
                    app.onboarding.step = if taken { 0 } else { SECURITY_STEP + 1 };
                }
                Some(AfterNames::Complete) if taken => {
                    finish_failed(app, t("onboarding:essentials.booksNameTaken"));
                    app.onboarding.step = 0;
                }
                Some(AfterNames::Complete) => send_complete(app),
                None => {}
            }
        }
        TAG_STEP_UNLOCK => match &r.error {
            Some(_) => {
                app.onboarding.submitting = false;
                app.onboarding.finish_error = Some(crate::app::unlock_failure(r));
            }
            None => after_unlock(app, r, AfterNames::Review),
        },
        TAG_FOLDER_UNLOCK => match &r.error {
            Some(_) => finish_failed(app, crate::app::unlock_failure(r)),
            None if app
                .onboarding
                .finishing
                .as_ref()
                .is_some_and(|f| f.created.is_some()) =>
            {
                // The books exist: only the assistant's steps are left.
                app.onboarding.folder_request = None;
                set_folder(&mut app.onboarding, folder_from_status(&r.data["status"]));
                app.onboarding.form.passphrase = TextEdit::new("");
                after_complete(app);
            }
            None => after_unlock(app, r, AfterNames::Complete),
        },
        TAG_AI => {
            let stage = app.onboarding.finishing.as_ref().map(|f| f.stage.clone());
            let msg = r.error_detail["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| t("onboarding:shell.finishError"));
            match (stage, &r.error) {
                // "create or update": the seeded default provider may already exist.
                (Some(Finish::AiCreate(args)), Some(_)) if r.error_detail["code"] == "conflict" => {
                    if let Some(f) = app.onboarding.finishing.as_mut() {
                        f.stage = Finish::AiUpdate(args.clone());
                    }
                    finish_send(app, "ai.providers.update", args, TAG_AI);
                }
                (Some(Finish::AiCreate(args) | Finish::AiUpdate(args)), None) => {
                    after_provider(app, &args)
                }
                (Some(Finish::AiKey(args)), None) => set_default_provider(app, &args),
                (Some(Finish::AiDefault), None) => finish_done(app),
                (Some(_), Some(_)) => finish_failed(app, msg),
                _ => {}
            }
        }
        TAG_UNLOCK | TAG_PROFILES | TAG_SWITCH if r.error_detail["code"] == "auth_required" => {
            app.onboarding.relock_import();
        }
        TAG_UNLOCK
            if matches!(
                r.error_detail["code"].as_str(),
                Some("security_key_required" | "security_key_pending" | "security_key_rotating")
            ) =>
        {
            app.onboarding.loading_profiles = false;
            app.onboarding.factor_challenge(r);
        }
        TAG_UNLOCK => match &r.error {
            Some(_) => {
                app.onboarding.loading_profiles = false;
                let m = crate::app::credential_failure(
                    r,
                    app.onboarding.import_key || app.onboarding.import_recovery,
                );
                let msg = if m.is_empty() {
                    t("onboarding:shell.errorOpenProject")
                } else {
                    m
                };
                app.onboarding.import_error = Some(msg.clone());
                app.onboarding.open_error = Some(msg);
            }
            None => {
                if let Some(enc) = r.data["status"]["database_encrypted"].as_bool() {
                    app.encrypted = enc;
                }
                app.onboarding.import_unlocked = true;
                app.onboarding.import_path_visible = false;
                refresh_import_profiles(app);
            }
        },
        TAG_PROFILES => {
            app.onboarding.loading_profiles = false;
            match &r.error {
                Some(_) => {
                    app.onboarding.import_error = Some(
                        r.error_detail["message"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| t("onboarding:shell.errorLoadBooks")),
                    )
                }
                None => {
                    app.onboarding.import_snapshot = Some(if r.data.is_null() {
                        json!({"workspaces": [], "activeProfileId": ""})
                    } else {
                        r.data.clone()
                    })
                }
            }
        }
        TAG_SWITCH => {
            let pending = app.onboarding.pending_open.take();
            app.onboarding.opening_profile = None;
            match (&r.error, pending) {
                (Some(_), _) => {
                    app.onboarding.open_error = Some(
                        r.error_detail["message"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| t("onboarding:import.errorOpenBooks")),
                    );
                }
                (None, Some((w, p))) => {
                    let identity = identity_from_profile(app, &w, &p);
                    app.onboarding.import_selection = None;
                    app.onboarding.import_query = TextEdit::new("");
                    app.onboarding.import_snapshot = None;
                    enter_app(app, identity);
                }
                (None, None) => {}
            }
        }
        rpc::TAG => rpc::reply(app, r),
        TAG_TEST
            if app
                .onboarding
                .test_ticket
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app)) =>
        {
            app.onboarding.test_ticket = None;
            match &r.error {
                Some(e) => {
                    app.onboarding.test = Test::Fail;
                    app.onboarding.test_log = if e.is_empty() {
                        t("onboarding:connections.testFailed")
                    } else {
                        e.clone()
                    };
                }
                None => {
                    app.onboarding.test = if r.data["ok"] == true {
                        Test::Ok
                    } else {
                        Test::Fail
                    };
                    app.onboarding.test_log = r.data["logs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n");
                }
            }
        }
        _ => {}
    }
}

/// `isRegtestDemoDataRoot`: the harness's demo book (`KASSIBER_REGTEST_DEMO_HOME`, default
/// `~/.kassiber/regtest-demo`, its `data` folder).
fn is_regtest_demo_root(root: &str) -> bool {
    let home = std::env::var_os("KASSIBER_REGTEST_DEMO_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| crate::daemon::home_dir().map(|h| h.join(".kassiber").join("regtest-demo")));
    let norm = |s: &str| s.trim().trim_end_matches(['/', '\\']).to_owned();
    home.is_some_and(|h| norm(&h.join("data").to_string_lossy()) == norm(root))
}

/// AppShell's empty-book check: a set-up (not imported) identity whose daemon has no
/// workspaces at all goes back to Welcome. Once per entry into the app; a failed read is not
/// evidence.
fn empty_book_check(app: &mut App, r: &Reply) {
    let ui = &app.onboarding;
    if ui.validated
        || r.error.is_some()
        || ui.identity.as_ref().is_none_or(|i| i.imported.is_some())
    {
        return;
    }
    app.onboarding.validated = true;
    if r.data["workspaces"]
        .as_array()
        .is_some_and(|w| w.is_empty())
    {
        reset_local_session(app);
    }
}

/// The catalog is available before unlock. A folder opened by path may
/// differ from the catalog selection, so only match that exact root.
pub(crate) fn current_project(p: &Value, root: Option<&std::path::Path>) -> bool {
    match root {
        Some(root) => p["data_root"].as_str().map(std::path::Path::new) == Some(root),
        None => p["selected"] == true,
    }
}

fn catalog_alias(data: &Value, root: Option<&std::path::Path>) -> Option<String> {
    let mut matching = data["projects"]
        .as_array()?
        .iter()
        .filter(|p| current_project(p, root));
    let name = matching.next()?["name"].as_str()?.trim();
    (!name.is_empty() && matching.next().is_none()).then(|| name.to_owned())
}

/// `identityFromProject` after a successful `ui.projects.select`.
fn project_selected(app: &mut App, data: &Value) {
    let (project, status) = (&data["project"], &data["status"]);
    let encrypted = status["database_encrypted"]
        .as_bool()
        .or(project["encrypted"].as_bool())
        .unwrap_or(false);
    let pname = project["name"].as_str().unwrap_or_default();
    let profile = status["current_profile"]
        .as_str()
        .unwrap_or(pname)
        .to_owned();
    let root = project["data_root"].as_str().unwrap_or_default();
    app.onboarding.identity = Some(Identity {
        name: profile.clone(),
        project_alias: project["name"].as_str().map(str::to_owned),
        workspace: status["current_workspace"]
            .as_str()
            .unwrap_or(pname)
            .to_owned(),
        profile,
        country: "Generic".into(),
        encrypted,
        database_mode: Some(if encrypted { "sqlcipher" } else { "plaintext" }.into()),
        imported: Some(crate::persist::model::book_key(Some(std::path::Path::new(
            root,
        )))),
        ..Identity::default()
    });
    app.onboarding.validated = true;
}

// ---- Every frame -------------------------------------------------------------------------------

pub fn poll(app: &mut App) -> bool {
    if !shows(app) {
        return false;
    }
    let mut changed = false;
    // Welcome has no lock: a book's challenge while setup runs is the step's error
    // (`handleAuthRequired` + `passphraseRequired`).
    if app.locked {
        app.locked = false;
        let keyed = app.lock.security_key;
        *app.lock = Default::default();
        app.daemon_auth_required = false;
        let msg = t("onboarding:shell.passphraseRequired");
        // A lock retires both setup reads. Retry missing presets only after unlock.
        app.onboarding.defaults_ticket = None;
        // The folder's `status` answered with its passphrase challenge: its books are encrypted.
        if app.onboarding.folder_read.take().is_some() {
            if app.onboarding.seed_explicit {
                app.onboarding.form.folder = Folder::Locked;
                ask_for_name(&mut app.onboarding);
            } else {
                separate_project(app, true);
                if app.onboarding.submitting {
                    finish_failed(app, t("onboarding:shell.folderHasBooks"));
                    app.onboarding.step = 0;
                }
            }
        }
        // An encrypted folder Setup opened locked again (the daemon restarted): Finish has to
        // unlock it once more, with the passphrase asked for on the security step.
        let relocked = app.onboarding.flow == Flow::Setup
            && matches!(
                app.onboarding.form.folder,
                Folder::Known {
                    encrypted: true,
                    ..
                }
            );
        if relocked {
            app.onboarding.form.folder = Folder::Locked;
        }
        if app.onboarding.form.folder == Folder::Locked {
            app.onboarding.clear_import_factor();
            app.onboarding.import_key = keyed;
            app.onboarding.import_recovery = false;
            app.onboarding.key_interrupted = false;
            app.onboarding.rotating = false;
        }
        if app.onboarding.submitting {
            finish_failed(app, msg);
            if app.onboarding.form.folder == Folder::Locked {
                app.onboarding.step = SECURITY_STEP;
            }
        } else if app.onboarding.import_selection.is_some() {
            // The lock retired the outstanding request. No switch reply will clear it.
            app.onboarding.relock_import();
        }
        changed = true;
    }
    if app.onboarding.flow == Flow::Setup && !app.onboarding.defaults_asked {
        request_defaults(app);
    }
    changed |= track_touched(app);
    changed |= onion_effect(app);
    changed
}

/// `onBlur → setTouched(true)`: a field that had focus and lost it.
fn track_touched(app: &mut App) -> bool {
    let f = &app.onboarding.form;
    let now = [
        ("workspace", f.workspace.focused),
        ("profile", f.profile.focused),
        ("taxLongTermDays", f.long_term_days.focused),
        ("database-passphrase", f.passphrase.focused),
        ("database-passphrase-confirm", f.confirm.focused),
        ("backendName", f.backend_name.focused),
        ("backendHost", f.backend_host.focused),
        ("backendPort", f.backend_port.focused),
        ("backendUrl", f.backend_url.focused),
        ("coreCookie", f.rpc.cookie.focused),
        ("backendCertificate", f.certificate.focused),
        ("backendProxyHost", f.proxy_host.focused),
        ("backendProxyPort", f.proxy_port.focused),
    ]
    .into_iter()
    .find(|(_, on)| *on)
    .map(|(k, _)| k);
    let ui = &mut app.onboarding;
    if ui.focused != now {
        if let Some(prev) = ui.focused {
            ui.touched.insert(prev);
        }
        ui.focused = now;
        return true;
    }
    false
}

/// ConnectionsFields' `.onion` effect: a custom `.onion` endpoint routes through the local Tor
/// proxy (filled in once), plain TCP for Electrum, and `http://` for a bare Esplora host.
fn onion_effect(app: &mut App) -> bool {
    let f = &mut app.onboarding.form;
    let custom = f.backend_mode == Some(BackendMode::Custom);
    let electrum = custom && f.backend_kind == BackendKind::Electrum;
    let onion = custom && model::is_onion(&f.effective_backend_url());
    if std::mem::replace(&mut app.onboarding.onion, onion) || !onion {
        return false;
    }
    let mut changed = false;
    if !f.use_proxy {
        f.use_proxy = true;
        changed = true;
    }
    if f.proxy_host.text.trim().is_empty() {
        model::set_text(&mut f.proxy_host, model::DEFAULT_TOR_PROXY_HOST);
        changed = true;
    }
    if f.proxy_port.text.trim().is_empty() {
        model::set_text(&mut f.proxy_port, model::DEFAULT_TOR_PROXY_PORT);
        changed = true;
    }
    if electrum
        && f.use_ssl
        && (f.backend_port.text == model::DEFAULT_ELECTRUM_SSL_PORT
            || f.backend_port.text.trim().is_empty())
    {
        f.use_ssl = false;
        f.custom_ca = false;
        model::set_text(&mut f.backend_port, model::DEFAULT_ELECTRUM_TCP_PORT);
        model::set_text(&mut f.certificate, "");
        changed = true;
    }
    if !electrum {
        let n = model::normalize_onion_http(&f.backend_url.text);
        if n != f.backend_url.text {
            model::set_text(&mut f.backend_url, &n);
            changed = true;
        }
    }
    if changed {
        reset_test(app);
    }
    changed
}

/// Escape closes an open select or the language menu first.
pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if !shows(app) {
        return false;
    }
    if ev.key == rune::Key::Escape && (app.onboarding.select.is_some() || app.onboarding.lang_open)
    {
        app.onboarding.select = None;
        app.onboarding.lang_open = false;
        return true;
    }
    false
}

/// The whole window while Welcome is up (`WindowFrame` + `Onboarding`).
pub fn root(app: &App, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    view::root(app, cx, layer)
}

/// Headless: what Welcome reads before its first frame (the built-in servers in setup).
pub fn prime(app: &mut App) {
    if app.onboarding.flow == Flow::Setup && app.onboarding.defaults.is_none() {
        if !app.onboarding.defaults_asked {
            request_defaults(app);
        }
        pump_until(
            app,
            |a| {
                a.onboarding.folder_read.is_none()
                    && a.onboarding.defaults_ticket.is_none()
                    && a.onboarding.folder_request.is_none()
            },
            Duration::from_secs(20),
        );
    }
}

/// Whether this is the book's very first sync (the sync card's copy).
pub fn is_first_sync(app: &App) -> bool {
    model::book_identity_key(app.onboarding.identity.as_ref(), app.daemon.data_root()).is_some_and(
        |k| {
            !app.onboarding
                .first_sync_done
                .get(&k)
                .copied()
                .unwrap_or(false)
        },
    )
}

#[cfg(test)]
mod touch_id_tests {
    use super::*;

    #[test]
    fn setup_takes_the_submitted_passphrase_only_when_touch_id_was_asked_for() {
        let mut form = Form {
            db_mode: DbMode::Sqlcipher,
            passphrase: rune::TextEdit::new("submitted"),
            ..Form::default()
        };
        assert!(setup_touch_id(&form).is_none());
        form.enable_touch_id = true;
        let taken = setup_touch_id(&form).expect("taken");
        // An edit after submitting does not change what is enrolled.
        form.passphrase = rune::TextEdit::new("edited later");
        assert_eq!(taken.0.as_str(), "submitted");
        assert!(!format!("{taken:?}").contains("submitted"));
        form.db_mode = DbMode::Plaintext;
        assert!(setup_touch_id(&form).is_none());
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};
    #[test]
    fn localized_book_defaults_preserve_edits_and_migration_is_opt_in() {
        let mut a = quiet_app();
        enter_welcome_with(&mut a, false);
        a.prefs.lang = crate::i18n::Lang::De;
        begin_setup(&mut a);
        let args = a
            .onboarding
            .form
            .complete_args(BackendMode::Skip, 0, "FIFO");
        assert_eq!(
            args["workspace_label"],
            crate::i18n::t_in("onboarding:essentials.booksNameDefault", a.prefs.lang)
        );
        assert_eq!(
            args["profile_label"],
            crate::i18n::t_in("onboarding:essentials.defaultProfile", a.prefs.lang)
        );
        assert!(!a.onboarding.form.migrate_credentials);
        model::set_text(&mut a.onboarding.form.workspace, "Test");
        go_back(&mut a);
        begin_setup(&mut a);
        assert_eq!(a.onboarding.form.workspace.text, "Test");
    }

    #[test]
    fn offline_skips_ai_and_review_edits_return_directly() {
        let mut a = quiet_app();
        enter_welcome_with(&mut a, false);
        a.onboarding.step = 1;
        a.onboarding.form.backend_mode = Some(BackendMode::Skip);
        submit(&mut a);
        assert_eq!(a.onboarding.step, SECURITY_STEP);
        go_back(&mut a);
        assert_eq!(a.onboarding.step, 1);
        submit(&mut a);
        a.onboarding.form.db_mode = DbMode::Plaintext;
        a.onboarding.form.plaintext_ack = true;
        submit(&mut a);
        assert_eq!(a.onboarding.step, 4);
        jump(&mut a, 0);
        assert_eq!(a.onboarding.step, 0);
        submit(&mut a);
        assert_eq!(a.onboarding.step, 4);
        a.onboarding.submitting = true;
        jump(&mut a, 1);
        go_back(&mut a);
        assert_eq!(a.onboarding.step, 4);
    }

    #[test]
    fn electrum_test_checks_the_same_chain_setup_saves() {
        let mut a = quiet_app();
        choose_existing(&mut a);
        model::set_text(&mut a.onboarding.form.backend_host, "electrum.example");
        model::set_text(&mut a.onboarding.form.backend_port, "50002");
        run_electrum_test(&mut a);
        let (_, args) = a
            .sent
            .iter()
            .find(|(k, _)| k == "ui.backends.electrum.test")
            .unwrap();
        let saved = a
            .onboarding
            .form
            .complete_args(BackendMode::Custom, 0, "FIFO");
        for field in ["chain", "network", "url"] {
            assert_eq!(args[field], saved["backend"][field]);
        }
    }

    #[test]
    fn proxy_edits_invalidate_old_tests_and_block_direct_probes() {
        let mut a = quiet_app();
        enter_welcome_with(&mut a, false);
        a.onboarding.form.backend_mode = Some(BackendMode::Custom);
        a.onboarding.form.use_proxy = true;
        run_electrum_test(&mut a);
        assert_eq!(a.onboarding.test, Test::Fail);
        assert!(a.onboarding.test_ticket.is_none());
        let kind = "ui.backends.electrum.test";
        let (id, ticket) = inject_ticket(&mut a, kind, TAG_TEST);
        a.onboarding.test_ticket = Some(ticket);
        reset_test(&mut a);
        answer(&mut a, &id, kind, json!({"ok":true,"logs":["stale"]}));
        a.pump();
        assert_eq!(a.onboarding.test, Test::Idle);
        assert!(a.onboarding.test_log.is_empty());
    }
}

/// Setup on a data folder that already holds books, and a Finish retried after the books exist.
#[cfg(test)]
mod folder_tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, drop_answers, quiet_app};

    /// Answers setup's one pending `tag` request through the app, as the daemon would, so its
    /// ticket decides who hears it.
    pub(super) fn deliver(app: &mut App, tag: &'static str, data: Value, error: Option<Value>) {
        let ids: Vec<String> = app
            .pending
            .iter()
            .filter(|(_, (t, _, _))| *t == tag)
            .map(|(id, _)| id.clone())
            .collect();
        assert_eq!(ids.len(), 1, "one {tag} request pending");
        deliver_to(app, &ids[0], data, error);
    }

    fn deliver_to(app: &mut App, id: &str, data: Value, error: Option<Value>) {
        // The quiet app's transport failures make way for the answer.
        drop_answers(app);
        let kind = app.pending[id].1.clone();
        match error {
            Some(e) => answer_error(app, id, e),
            None => answer(app, id, &kind, data),
        }
        app.pump();
        drop_answers(app);
    }

    fn encrypted_selection() -> App {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        app.onboarding.import_selection = Some(Selection {
            state_root: "/example".into(),
            data_root: "/example/data".into(),
            database: "/example/data/kassiber.sqlite3".into(),
            encrypted: true,
        });
        app
    }

    fn unlock_selection(app: &mut App) {
        assert!(app.onboarding.needs_import_passphrase());
        app.onboarding.import_pass = TextEdit::new("example passphrase");
        submit_import_pass(app);
        deliver(
            app,
            TAG_UNLOCK,
            json!({"status":{"database_encrypted": true}}),
            None,
        );
    }

    #[test]
    fn cancelling_the_folder_picker_preserves_the_unlocked_list_and_filter() {
        let mut app = encrypted_selection();
        unlock_selection(&mut app);
        let snapshot = json!({"workspaces":[{"profiles":[{"name":"Private"}]}]});
        deliver(&mut app, TAG_PROFILES, snapshot.clone(), None);
        app.onboarding.import_query = TextEdit::new("Priv");
        let sent = app.sent.len();
        begin_import(&mut app, &mut Tx::default());
        assert!(app.onboarding.importing);
        finish_picker(&mut app, Ok(None));
        assert!(!app.onboarding.importing);
        assert_eq!(app.onboarding.import_snapshot, Some(snapshot));
        assert_eq!(app.onboarding.import_query.text, "Priv");
        assert!(app.onboarding.import_unlocked);
        assert_eq!(app.sent.len(), sent);
    }

    #[test]
    fn reselecting_the_open_folder_clears_a_bad_pick_without_reopening() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("books");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("kassiber.sqlite3"), [1; 16]).unwrap();
        let mut app = encrypted_selection();
        app.onboarding.approved = projects::Approved::default();
        app.onboarding.import_selection = Some(projects::inspect(&folder).unwrap());
        unlock_selection(&mut app);
        let snapshot = json!({"workspaces":[{"profiles":[{"name":"Private"}]}]});
        deliver(&mut app, TAG_PROFILES, snapshot.clone(), None);
        let sent = app.sent.len();
        picked(&mut app, root.path());
        assert!(app.onboarding.import_error.is_some());
        picked(&mut app, &folder);
        assert!(app.onboarding.import_error.is_none());
        assert!(app.onboarding.import_unlocked);
        assert_eq!(app.onboarding.import_snapshot, Some(snapshot));
        assert_eq!(app.sent.len(), sent);
    }

    #[test]
    fn another_attempt_on_an_opened_folder_starts_masked() {
        let mut app = encrypted_selection();
        app.onboarding.import_reveal = true;
        app.onboarding.import_pass = TextEdit::new("example passphrase");
        submit_import_pass(&mut app);
        deliver(
            &mut app,
            TAG_UNLOCK,
            Value::Null,
            Some(json!({"code":"local_auth_denied","message":"denied"})),
        );
        assert!(app.onboarding.needs_import_passphrase());
        assert!(!app.onboarding.import_reveal);
        assert!(app.onboarding.import_pass.text.is_empty());
        assert!(app.onboarding.import_error.is_some());
    }

    #[test]
    fn failed_book_list_after_unlock_retries_without_another_passphrase() {
        let mut app = encrypted_selection();
        unlock_selection(&mut app);
        deliver(
            &mut app,
            TAG_PROFILES,
            Value::Null,
            Some(json!({"code":"internal_error","message":"Read failed"})),
        );
        assert!(app.onboarding.import_error.is_some());
        assert!(!app.onboarding.needs_import_passphrase());
        refresh_import_profiles(&mut app);
        deliver(&mut app, TAG_PROFILES, json!({"workspaces":[]}), None);
        assert!(app.onboarding.import_error.is_none());
        assert_eq!(
            app.sent
                .iter()
                .filter(|(k, _)| k == "daemon.unlock")
                .count(),
            1
        );
    }

    #[test]
    fn relocked_import_can_retry_after_loading_or_choosing_a_book() {
        for selecting in [false, true] {
            let mut app = encrypted_selection();
            let book = json!({"id":"p","name":"First"});
            let group = json!({"id":"w","name":"Group","profiles":[book]});
            let snapshot = json!({"workspaces":[group]});
            unlock_selection(&mut app);
            let tag = if selecting {
                deliver(&mut app, TAG_PROFILES, snapshot.clone(), None);
                app.onboarding.import_query = TextEdit::new("First");
                open_profile(&mut app, group, book);
                TAG_SWITCH
            } else {
                TAG_PROFILES
            };
            // A restarted daemon has lost the unlocked connection.
            let id = app
                .pending
                .iter()
                .find(|(_, (t, _, _))| *t == tag)
                .unwrap()
                .0
                .clone();
            drop_answers(&mut app);
            answer(
                &mut app,
                &id,
                "auth_required",
                json!({"scope":"unlock_database"}),
            );
            app.pump();
            poll(&mut app);
            assert!(!app.onboarding.loading_profiles);
            assert!(app.onboarding.opening_profile.is_none());
            assert!(app.onboarding.pending_open.is_none());
            assert!(app.onboarding.import_snapshot.is_none());
            assert!(app.onboarding.import_query.text.is_empty());
            assert!(app.onboarding.import_error.is_some());
            unlock_selection(&mut app);
            deliver(&mut app, TAG_PROFILES, snapshot.clone(), None);
            assert_eq!(app.onboarding.import_snapshot, Some(snapshot));
            assert!(app.onboarding.import_error.is_none());
        }
    }

    /// The provider step's request, sent for the stage the test set, fails.
    fn provider_fails(app: &mut App) {
        provider_sent(app);
        let failed = json!({"code": "internal_error", "message": "keychain unavailable"});
        deliver(app, TAG_AI, Value::Null, Some(failed));
    }

    fn provider_sent(app: &mut App) {
        finish_send(app, "ai.providers.create", json!({"name": "local"}), TAG_AI);
    }

    fn sent(app: &App, kind: &str) -> usize {
        app.pending.values().filter(|(_, k, _)| k == kind).count()
    }

    /// An app on setup's review step with no update consent saved by the test run.
    fn at_review(folder: Folder, db_mode: DbMode) -> App {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        begin_setup(&mut app);
        drop_answers(&mut app);
        app.pending.clear();
        let f = &mut app.onboarding.form;
        f.backend_mode = Some(BackendMode::Default);
        f.public_server = Some(model::AUSTRIA_PAIR);
        f.update_checks = false;
        f.workspace = rune::TextEdit::new("Second");
        f.db_mode = db_mode;
        f.passphrase = rune::TextEdit::new("correct horse battery staple");
        f.confirm = rune::TextEdit::new("correct horse battery staple");
        f.recovery_ack = true;
        f.plaintext_ack = true;
        f.folder = folder;
        app.onboarding.step = STEPS.len() - 1;
        // The folder's read answered.
        app.onboarding.folder_read = None;
        app
    }

    fn created(app: &mut App) {
        let data = json!({"workspace": {"name": "Second"}, "profile": {"name": "Private"}});
        deliver(app, TAG_COMPLETE, data, None);
    }

    #[test]
    fn untested_core_setup_does_not_grant_live_status() {
        let mut a = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        a.reads.insert(
            "ui.network.offline".into(),
            crate::scene_reply(json!({"offline":true}), None),
        );
        let f = &mut a.onboarding.form;
        f.backend_mode = Some(BackendMode::Custom);
        f.backend_kind = BackendKind::BitcoinRpc;
        f.backend_url = rune::TextEdit::new("127.0.0.1:8332");
        f.backend_name = rune::TextEdit::new("Home");
        f.rpc.cookie = rune::TextEdit::new("~/Bitcoin/.cookie");
        submit(&mut a);
        assert_eq!(sent(&a, "ui.onboarding.complete"), 1);
        deliver(
            &mut a,
            TAG_COMPLETE,
            json!({"workspace":{"name":"Second"},"profile":{"name":"Private"},"backend":{"name":"Home"}}),
            None,
        );
        assert!(a.prefs.core_connections.is_empty());
    }

    #[test]
    fn completed_core_setup_remembers_only_the_created_backend() {
        let mut a = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        let f = &mut a.onboarding.form;
        f.backend_mode = Some(BackendMode::Custom);
        f.backend_kind = BackendKind::BitcoinRpc;
        f.backend_url = rune::TextEdit::new("127.0.0.1:8332");
        f.backend_name = rune::TextEdit::new("Home");
        f.rpc.cookie = rune::TextEdit::new("~/Bitcoin/.cookie");
        a.onboarding.test = Test::Ok;
        submit(&mut a);
        assert!(a.prefs.core_connections.is_empty());
        deliver(
            &mut a,
            TAG_COMPLETE,
            json!({"workspace":{"name":"Second"},"profile":{"name":"Private"},"backend":{"name":"Home"}}),
            None,
        );
        assert_eq!(a.prefs.core_connections.len(), 1);
        crate::core_status::forget(&mut a, "Home");
        assert!(a.prefs.core_connections.is_empty());
    }

    #[test]
    fn offline_requires_confirmation_before_creating_books_and_preserves_existing_providers() {
        for books in [false, true] {
            let mut app = at_review(
                Folder::Known {
                    books,
                    encrypted: false,
                },
                DbMode::Plaintext,
            );
            app.prefs.ai_features = true;
            app.onboarding.form.backend_mode = Some(BackendMode::Skip);
            app.onboarding.form.existing_ai_features = Some(false);
            app.onboarding.form.ai.route = Some("app");
            app.onboarding.form.ai.agent = Some("claude");
            submit(&mut app);
            assert!(
                app.sent
                    .iter()
                    .any(|(k, a)| k == "ui.network.offline.set" && a["enabled"] == true)
            );
            assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
            deliver(&mut app, TAG_OFFLINE, json!({"offline": false}), None);
            assert!(app.onboarding.finish_error.is_some());
            assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
            assert!(app.prefs.ai_features);
            submit(&mut app);
            deliver(&mut app, TAG_OFFLINE, json!({"offline": true}), None);
            assert!(app.sent.iter().any(|(k, a)| k == "ui.onboarding.complete"
                && a["backend_setup_mode"] == "skip"
                && a.get("backend").is_none()));
            created(&mut app);
            assert!(app.onboarding.identity.is_some());
            assert_eq!(app.prefs.ai_features, books);
            assert_eq!(sent(&app, "ai.providers.create"), 0);
        }
    }

    #[test]
    fn assistant_visibility_follows_explicit_choices_only_on_success() {
        for (books, initial, no_ai, change, expected) in [
            (false, true, true, None, false),
            (false, false, false, None, false),
            (true, true, true, None, true),
            (true, true, false, Some(false), false),
            (true, false, false, Some(true), true),
        ] {
            let mut app = at_review(
                Folder::Known {
                    books,
                    encrypted: false,
                },
                DbMode::Plaintext,
            );
            app.prefs.ai_features = initial;
            app.onboarding.form.ai_off = no_ai;
            app.onboarding.form.existing_ai_features = change;
            submit(&mut app);
            assert_eq!(app.prefs.ai_features, initial);
            assert_eq!(sent(&app, "ui.network.offline.set"), 0);
            created(&mut app);
            assert_eq!(app.prefs.ai_features, expected);
            assert_eq!(sent(&app, "ai.providers.create"), 0);
            assert_eq!(sent(&app, "ui.agent_access.configure"), 0);
        }
    }

    #[test]
    fn restricted_provider_requires_acknowledgement_and_is_saved_only_after_review() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        let ai = &mut app.onboarding.form.ai;
        ai.route = Some("app");
        ai.agent = Some("claude");
        ai.restrict = true;
        submit(&mut app);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        app.onboarding.form.ai.remote_ack = true;
        submit(&mut app);
        assert_eq!(sent(&app, "ai.providers.create"), 0);
        created(&mut app);
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == "ai.providers.create"
                    && args["agent_access"] == "restricted"
                    && args["acknowledged"] == true)
        );
        // A seeded subscription is updated after the create reports a conflict.
        deliver(
            &mut app,
            TAG_AI,
            Value::Null,
            Some(json!({"code":"conflict","message":"already exists"})),
        );
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == "ai.providers.update"
                    && args["agent_access"] == "restricted"
                    && args["acknowledged"] == true)
        );
    }

    #[test]
    fn retry_after_keychain_failure_applies_the_revised_access_choice() {
        use crate::settings::aiform::{Slot, scene_pick};

        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        scene_pick(&mut app, Slot::Onboarding, "api", "openai");
        let ai = &mut app.onboarding.form.ai;
        ai.api_key = TextEdit::new("test-key");
        ai.remote_ack = true;
        ai.restrict = true;
        submit(&mut app);
        created(&mut app);
        assert!(app.sent.iter().any(|(kind, args)| {
            kind == "ai.providers.create" && args["agent_access"] == "restricted"
        }));
        deliver(&mut app, TAG_AI, Value::Null, None);
        assert_eq!(sent(&app, "ai.providers.set_api_key"), 1);
        deliver(
            &mut app,
            TAG_AI,
            Value::Null,
            Some(json!({"code":"internal_error","message":"keychain unavailable"})),
        );

        app.onboarding.form.ai.restrict = false;
        submit(&mut app);
        assert_eq!(sent(&app, "ai.providers.create"), 1);
        deliver(
            &mut app,
            TAG_AI,
            Value::Null,
            Some(json!({"code":"conflict","message":"already exists"})),
        );
        assert!(app.sent.iter().any(|(kind, args)| {
            kind == "ai.providers.update" && args["agent_access"] == "full"
        }));
    }

    #[test]
    fn cancelled_setup_cannot_supply_a_public_name_or_credentials_to_another_file() {
        let mut app = at_review(Folder::Unknown, DbMode::Sqlcipher);
        with_assistant(&mut app);
        app.onboarding.form.ai.api_key = TextEdit::new("test key");
        app.onboarding.form.backend_host = TextEdit::new("test.invalid");
        app.onboarding.step = 0;
        go_back(&mut app);
        begin_setup(&mut app);
        submit(&mut app);
        assert_eq!(app.onboarding.step, 0);
        deliver(&mut app, TAG_FOLDER, json!({"workspaces":1}), None);
        let f = &app.onboarding.form;
        assert_eq!(f.folder, Folder::NewProject);
        assert!(f.workspace.text.is_empty());
        assert!(f.ai.api_key.text.is_empty() && f.ai.route.is_none() && !f.ai.remote_ack);
        assert!(f.backend_host.text.is_empty() && f.backend_mode.is_none());
        assert!(f.passphrase.text.is_empty() && f.confirm.text.is_empty());
        assert!(!f.recovery_ack && !f.plaintext_ack);
    }

    #[test]
    fn new_file_uses_its_own_passphrase_even_when_the_previous_file_is_locked() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        begin_setup(&mut app);
        app.lock_session(false);
        poll(&mut app);
        assert!(!app.locked);
        assert_eq!(app.onboarding.form.folder, Folder::NewProject);
        assert!(!app.onboarding.form.keeps_assistant());
        assert!(!app.onboarding.form.connections_complete());
        assert!(!app.onboarding.can_migrate_credentials);
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 0);
        deliver(
            &mut app,
            TAG_NAMES,
            json!({"projects":[{"name":"First"}]}),
            None,
        );
        app.onboarding.form.workspace = TextEdit::new("First");
        assert!(app.onboarding.form.name_taken());
        app.onboarding.form.workspace = TextEdit::new("Second");
        submit(&mut app);
        app.onboarding.form.backend_mode = Some(BackendMode::Skip);
        submit(&mut app);
        assert_eq!(app.onboarding.step, SECURITY_STEP);
        let pass = "different test password";
        app.onboarding.form.passphrase = TextEdit::new(pass);
        app.onboarding.form.recovery_ack = true;
        submit(&mut app);
        assert_eq!(app.onboarding.step, SECURITY_STEP);
        app.onboarding.form.confirm = TextEdit::new(pass);
        submit(&mut app);
        assert_eq!(app.onboarding.step, STEPS.len() - 1);
        assert_eq!(sent(&app, "ui.projects.create"), 0);
        submit(&mut app);
        deliver(&mut app, TAG_OFFLINE, json!({"offline": true}), None);
        assert!(app.sent.iter().any(|(k, a)| k == "ui.projects.create"
            && a["name"] == "Second"
            && a["auth_response"]["passphrase_secret"] == pass));
        assert_eq!(sent(&app, "daemon.unlock"), 0);
        assert_eq!(sent(&app, "ui.secrets.init"), 0);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        let root = "/test/second/data";
        deliver(
            &mut app,
            TAG_PROJECT,
            json!({"project":{"id":"second","name":"Second","data_root":root,"encrypted":true},"selected_project_id":"second","unlocked":true}),
            None,
        );
        assert!(
            app.onboarding.form.passphrase.text.is_empty()
                && app.onboarding.form.confirm.text.is_empty()
        );
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        deliver(
            &mut app,
            TAG_COMPLETE,
            Value::Null,
            Some(json!({"code":"internal_error"})),
        );
        submit(&mut app);
        deliver(&mut app, TAG_OFFLINE, json!({"offline":true}), None);
        assert_eq!(
            app.sent
                .iter()
                .filter(|(k, _)| k == "ui.projects.create")
                .count(),
            1
        );
        created(&mut app);
        let id = app.onboarding.identity.as_ref().unwrap();
        assert!(id.is_encrypted());
        assert_eq!(
            id.imported,
            Some(crate::persist::model::book_key(Some(std::path::Path::new(
                root
            ))))
        );
    }

    #[test]
    fn managed_setup_never_inherits_storage_or_writes_after_a_failed_project_create() {
        for encrypted in [false, true] {
            let mut app = quiet_app();
            enter_welcome_with(&mut app, false);
            begin_setup(&mut app);
            deliver(
                &mut app,
                TAG_FOLDER,
                json!({"workspaces":1, "database_encrypted": encrypted}),
                None,
            );
            assert_eq!(app.onboarding.form.folder, Folder::NewProject);
            assert!(!app.onboarding.form.security_complete());
            assert_eq!(sent(&app, "ui.backends.public_defaults"), 0);
            let f = &mut app.onboarding.form;
            f.workspace = TextEdit::new("Second");
            f.backend_mode = Some(BackendMode::Default);
            f.public_server = Some(model::AUSTRIA_PAIR);
            f.update_checks = false;
            f.db_mode = DbMode::Plaintext;
            f.plaintext_ack = true;
            f.passphrase = TextEdit::new("unused test password");
            app.onboarding.step = STEPS.len() - 1;
            submit(&mut app);
            assert!(
                app.sent
                    .iter()
                    .any(|(k, a)| k == "ui.projects.create" && a.get("auth_response").is_none())
            );
            deliver(
                &mut app,
                TAG_PROJECT,
                Value::Null,
                Some(json!({"code":"project_exists"})),
            );
            assert_eq!(app.onboarding.step, 0);
            assert!(app.onboarding.form.name_taken());
            assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        }
    }

    #[test]
    fn locked_setup_requires_one_fresh_factor_for_step_and_finish() {
        for (step, tag) in [
            (SECURITY_STEP, TAG_STEP_UNLOCK),
            (STEPS.len() - 1, TAG_FOLDER_UNLOCK),
        ] {
            let mut app = at_review(Folder::Locked, DbMode::Sqlcipher);
            app.onboarding.step = step;
            submit(&mut app);
            deliver(
                &mut app,
                tag,
                Value::Null,
                Some(json!({"code":"security_key_pending"})),
            );
            assert_eq!(app.onboarding.step, SECURITY_STEP);
            assert!(app.onboarding.import_key && app.onboarding.key_interrupted);
            if !cfg!(windows) {
                submit(&mut app);
            }
            assert_eq!(sent(&app, "daemon.unlock"), 0, "missing factor");
            for recovery in [false, true] {
                app.onboarding.import_recovery = recovery;
                app.onboarding.import_factor = TextEdit::new("synthetic factor");
                submit(&mut app);
                let (kind, args) = app.sent.last().unwrap();
                assert_eq!(kind, "daemon.unlock");
                let auth = &args["auth_response"];
                assert!(auth["passphrase_secret"].is_string());
                assert_eq!(
                    auth.get("pin_secret").is_some(),
                    !recovery && !cfg!(windows)
                );
                assert_eq!(auth["windows_security"] == true, !recovery && cfg!(windows));
                assert_eq!(auth.get("recovery_secret").is_some(), recovery);
                assert!(app.onboarding.import_factor.text.is_empty());
                deliver(
                    &mut app,
                    TAG_STEP_UNLOCK,
                    Value::Null,
                    Some(json!({"code":"local_auth_denied"})),
                );
            }
        }
    }

    #[test]
    fn setup_reads_whether_the_folder_already_holds_books() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        app.onboarding.seed_explicit = true;
        begin_setup(&mut app);
        assert_eq!(sent(&app, "status"), 1);
        assert_eq!(app.onboarding.form.folder, Folder::Unknown);
        let status = json!({"workspaces": 2, "database_encrypted": false});
        deliver(&mut app, TAG_FOLDER, status, None);
        let folder = app.onboarding.form.folder;
        assert_eq!(
            folder,
            Folder::Known {
                books: true,
                encrypted: false
            }
        );
        assert!(folder.has_books() && folder.keeps_storage());
        // The storage choice does not apply, so it does not hold the step back.
        app.onboarding.form.db_mode = DbMode::Sqlcipher;
        assert!(app.onboarding.form.security_complete());
        assert!(!folder.encrypted(DbMode::Sqlcipher));
    }

    #[test]
    fn a_folder_read_from_an_earlier_setup_reaches_nobody() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        begin_setup(&mut app);
        let first: Vec<String> = app.pending.keys().cloned().collect();
        // Back to Welcome's choices and into Setup again before the folder answered.
        go_back(&mut app);
        begin_setup(&mut app);
        app.onboarding.form.workspace = rune::TextEdit::new("Holding");
        let earlier = app
            .pending
            .iter()
            .find(|(id, (t, _, _))| *t == TAG_FOLDER && first.contains(id))
            .map(|(id, _)| id.clone())
            .expect("the first read");
        let books = json!({"workspaces": 2, "database_encrypted": true});
        deliver_to(&mut app, &earlier, books, None);
        assert_eq!(app.onboarding.form.folder, Folder::Unknown);
        assert_eq!(app.onboarding.form.workspace.text, "Holding");
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 0);
        // The new Setup's own read still answers it.
        let empty = json!({"workspaces": 0, "database_encrypted": false});
        deliver(&mut app, TAG_FOLDER, empty, None);
        assert_eq!(
            app.onboarding.form.folder,
            Folder::Known {
                books: false,
                encrypted: false
            }
        );
    }

    #[test]
    fn a_new_books_set_beside_existing_ones_is_named_by_the_user() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        app.onboarding.seed_explicit = true;
        begin_setup(&mut app);
        assert_eq!(app.onboarding.form.workspace.text, "My Books");
        let status = json!({"workspaces": 2, "database_encrypted": false});
        deliver(&mut app, TAG_FOLDER, status, None);
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 1);
        let snapshot = json!({"workspaces": [{"name": "My Books"}, {"name": "Company"}]});
        deliver(&mut app, TAG_NAMES, snapshot, None);
        // The default is cleared: the field is required, as Sparrow's wallet name is.
        let f = &mut app.onboarding.form;
        assert_eq!(f.workspace.text, "");
        assert!(!f.essentials_complete());
        assert!(!f.name_taken(), "empty is missing, not taken");
        // A taken name typed by hand holds the step back too.
        f.workspace = rune::TextEdit::new(" Company ");
        assert!(f.name_taken() && !f.essentials_complete());
        f.workspace = rune::TextEdit::new("Family");
        assert!(f.essentials_complete());
    }

    #[test]
    fn a_typed_name_survives_and_the_default_follows_the_language() {
        let mut form = Form {
            workspace: rune::TextEdit::new("Meine Bücher"),
            ..Form::default()
        };
        assert!(form.name_is_default());
        form.ask_for_name();
        assert_eq!(form.workspace.text, "");
        form.workspace = rune::TextEdit::new("Holding");
        form.ask_for_name();
        form.localize_default_name(crate::i18n::Lang::De);
        assert_eq!(form.workspace.text, "Holding");
    }

    #[test]
    fn a_folder_with_books_keeps_its_storage() {
        // Encrypted asked for, but the folder's unencrypted books stay as they are.
        let mut app = at_review(
            Folder::Known {
                books: true,
                encrypted: false,
            },
            DbMode::Sqlcipher,
        );
        submit(&mut app);
        assert_eq!(sent(&app, "ui.secrets.init"), 0);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        created(&mut app);
        let identity = app.onboarding.identity.clone().expect("in the app");
        assert_eq!(identity.workspace, "Second");
        assert!(!identity.encrypted);
        assert_eq!(identity.database_mode.as_deref(), Some("plaintext"));
    }

    #[test]
    fn a_new_folder_is_encrypted_once() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Sqlcipher,
        );
        submit(&mut app);
        assert_eq!(sent(&app, "ui.secrets.init"), 1);
        deliver(&mut app, TAG_SECRETS, json!({}), None);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        let failed = json!({"code": "internal_error", "message": "disk full"});
        deliver(&mut app, TAG_COMPLETE, Value::Null, Some(failed));
        assert_eq!(app.onboarding.finish_error.as_deref(), Some("disk full"));
        // Finish again: the folder is encrypted now, so only the books are created.
        app.pending.clear();
        submit(&mut app);
        assert_eq!(sent(&app, "ui.secrets.init"), 0);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        created(&mut app);
        assert!(
            app.onboarding
                .identity
                .as_ref()
                .is_some_and(|i| i.encrypted)
        );
    }

    #[test]
    fn finish_after_a_later_failure_does_not_create_the_books_again() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        submit(&mut app);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        // The books exist; the assistant's provider then fails.
        let args = json!({"name": "local"});
        if let Some(f) = app.onboarding.finishing.as_mut() {
            f.ai_mode = AiMode::Local;
            f.created = Some(("Second".into(), "Private".into()));
            f.stage = Finish::AiCreate(args);
        }
        provider_fails(&mut app);
        assert!(app.onboarding.identity.is_none());
        assert!(app.onboarding.created.is_some());
        // Renaming the books after the failure does not rename what was created, and a
        // country or currency changed then is not what the books were created with.
        let committed = app.onboarding.form.tax_country.clone();
        app.onboarding.form.workspace = rune::TextEdit::new("Renamed");
        app.onboarding.form.tax_country = "DE".into();
        app.onboarding.form.fiat = "USD".into();
        app.pending.clear();
        submit(&mut app);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        let identity = app.onboarding.identity.clone().expect("in the app");
        assert_eq!(identity.workspace, "Second");
        assert_eq!(identity.tax_country, Some(committed));
        assert_eq!(identity.fiat_currency.as_deref(), Some("EUR"));
        assert!(app.onboarding.created.is_none());
    }

    #[test]
    fn leaving_the_security_step_while_it_unlocks_leaves_setup_usable() {
        let mut app = at_review(Folder::Locked, DbMode::Plaintext);
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        app.onboarding.step = SECURITY_STEP;
        submit(&mut app);
        assert!(app.onboarding.submitting);
        // Back to Welcome's choices before the unlock answered, and into Setup again.
        for _ in 0..=SECURITY_STEP {
            go_back(&mut app);
        }
        assert_eq!(app.onboarding.flow, Flow::Start);
        assert!(!app.onboarding.submitting);
        begin_setup(&mut app);
        assert!(!app.onboarding.submitting);
        // The dropped unlock's answer reaches nobody; the step advances again.
        let status =
            json!({"unlocked": true, "status": {"workspaces": 1, "database_encrypted": true}});
        deliver(&mut app, TAG_STEP_UNLOCK, status, None);
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 0);
        app.onboarding.step = 0;
        deliver(&mut app, TAG_FOLDER, json!({"workspaces":1}), None);
        app.onboarding.form.workspace = TextEdit::new("Another");
        submit(&mut app);
        assert_eq!(app.onboarding.step, 1);
    }

    #[test]
    fn a_folder_with_books_keeps_its_assistant() {
        let mut app = at_review(
            Folder::Known {
                books: true,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        app.onboarding.form.backend_mode = Some(BackendMode::Default);
        // A test run saves no update consent.
        app.onboarding.form.update_checks = false;
        app.onboarding.form.ai.route = Some("app");
        app.onboarding.form.ai.agent = Some("claude");
        let f = &app.onboarding.form;
        assert!(f.ai_choice().is_none() && f.ai_complete());
        assert_eq!(
            model::step_summary(2, f),
            Some(t("onboarding:stepper.summary.keptAssistant"))
        );
        submit(&mut app);
        created(&mut app);
        // No provider is created, updated or made the folder's default.
        assert_eq!(sent(&app, "ai.providers.create"), 0);
        assert_eq!(sent(&app, "ai.providers.set_default"), 0);
        assert!(app.onboarding.identity.is_some());
    }

    #[test]
    fn a_new_folder_keeps_its_assistant_choice_after_unlocking_its_own_books() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: true,
            },
            DbMode::Plaintext,
        );
        app.prefs.ai_features = false;
        app.onboarding.form.books_before = Some(false);
        app.onboarding.form.backend_mode = Some(BackendMode::Default);
        app.onboarding.form.update_checks = false;
        app.onboarding.form.ai.route = Some("app");
        app.onboarding.form.ai.agent = Some("claude");
        app.onboarding.form.ai.remote_ack = true;
        assert!(app.onboarding.form.ai_choice().is_some());
        submit(&mut app);
        // The books exist; the provider fails, and the folder locks again.
        if let Some(f) = app.onboarding.finishing.as_mut() {
            f.created = Some(("Second".into(), "Private".into()));
            f.stage = Finish::AiCreate(json!({"name": "claude"}));
        }
        provider_fails(&mut app);
        app.onboarding.form.folder = Folder::Locked;
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        app.pending.clear();
        submit(&mut app);
        drop_answers(&mut app);
        // Unlocked, the folder holds books now: Setup's own, so the assistant is still set up.
        let status =
            json!({"unlocked": true, "status": {"workspaces": 1, "database_encrypted": true}});
        deliver(&mut app, TAG_FOLDER_UNLOCK, status, None);
        assert!(!app.onboarding.form.keeps_assistant());
        assert_eq!(sent(&app, "ai.providers.create"), 1);
        assert!(app.onboarding.identity.is_none());
        deliver(&mut app, TAG_AI, json!({}), None);
        assert_eq!(sent(&app, "ai.providers.set_default"), 1);
        assert!(!app.prefs.ai_features);
        deliver(&mut app, TAG_AI, json!({}), None);
        assert!(app.prefs.ai_features);
    }

    #[test]
    fn an_empty_folder_after_unlock_needs_an_explicit_server_choice() {
        let mut app = at_review(Folder::Locked, DbMode::Plaintext);
        app.onboarding.form.public_server = None;
        submit(&mut app);
        let status =
            json!({"unlocked": true, "status": {"workspaces": 0, "database_encrypted": true}});
        deliver(&mut app, TAG_FOLDER_UNLOCK, status, None);
        deliver(&mut app, TAG_NAMES, json!({"workspaces":[]}), None);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        assert_eq!(app.onboarding.step, 1);
        assert!(!app.onboarding.form.connections_complete());
    }

    #[test]
    fn leaving_while_finish_unlocks_the_folder_leaves_setup_usable() {
        let mut app = at_review(Folder::Locked, DbMode::Plaintext);
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 1);
        assert!(app.onboarding.submitting);
        // Back to the first step and out to Welcome's choices before the unlock answered.
        for _ in 0..STEPS.len() {
            go_back(&mut app);
        }
        assert_eq!(app.onboarding.flow, Flow::Start);
        assert!(!app.onboarding.submitting && app.onboarding.finishing.is_none());
        begin_setup(&mut app);
        let status =
            json!({"unlocked": true, "status": {"workspaces": 1, "database_encrypted": true}});
        deliver(&mut app, TAG_FOLDER_UNLOCK, status, None);
        assert_eq!(
            sent(&app, "ui.profiles.snapshot"),
            0,
            "the late answer reaches nobody"
        );
        // A fresh attempt must not carry a passphrase out of the cancelled setup.
        assert!(app.onboarding.form.passphrase.text.is_empty());
        app.onboarding.form.passphrase = TextEdit::new("fresh test password");
        app.onboarding.form.backend_mode = Some(BackendMode::Default);
        app.onboarding.form.folder = Folder::Locked;
        app.onboarding.step = STEPS.len() - 1;
        app.pending.clear();
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 1);
    }

    #[test]
    fn leaving_while_finish_unlocks_after_the_books_exist_keeps_them() {
        let mut app = at_review(Folder::Locked, DbMode::Plaintext);
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        submit(&mut app);
        if let Some(f) = app.onboarding.finishing.as_mut() {
            f.created = Some(("Second".into(), "Private".into()));
        }
        jump(&mut app, 0);
        assert!(!app.onboarding.submitting);
        assert!(app.onboarding.finishing.is_none() && app.onboarding.created.is_some());
        // Finish again unlocks and continues from the books, without creating them again.
        app.onboarding.step = STEPS.len() - 1;
        app.pending.clear();
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 1);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
    }

    /// A new folder whose assistant Setup provisions: Claude, acknowledged.
    fn with_assistant(app: &mut App) {
        let f = &mut app.onboarding.form;
        f.books_before = Some(false);
        f.backend_mode = Some(BackendMode::Default);
        f.update_checks = false;
        f.ai.route = Some("app");
        f.ai.agent = Some("claude");
        f.ai.remote_ack = true;
    }

    #[test]
    fn leaving_setup_while_finish_creates_the_books_abandons_that_finish() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        with_assistant(&mut app);
        submit(&mut app);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        for _ in 0..STEPS.len() {
            go_back(&mut app);
        }
        assert!(!app.onboarding.submitting && app.onboarding.finishing.is_none());
        begin_setup(&mut app);
        // A new Setup reads the folder afresh.
        assert_eq!(sent(&app, "status"), 1);
        // The left Finish's late answer neither continues it nor enters the app.
        let data = json!({"workspace": {"name": "Second"}, "profile": {"name": "Private"},
            "existing_installation": false});
        deliver(&mut app, TAG_COMPLETE, data, None);
        assert_eq!(sent(&app, "ai.providers.create"), 0);
        assert!(app.onboarding.identity.is_none() && app.onboarding.created.is_none());
    }

    #[test]
    fn a_left_finish_does_not_answer_the_next_one() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        submit(&mut app);
        let first: Vec<String> = app.pending.keys().cloned().collect();
        // Left while the books were being created, then Setup again, and Finish again.
        for _ in 0..STEPS.len() {
            go_back(&mut app);
        }
        begin_setup(&mut app);
        drop_answers(&mut app);
        app.onboarding.form.folder = Folder::Known {
            books: false,
            encrypted: false,
        };
        app.onboarding.form.workspace = rune::TextEdit::new("Third");
        app.onboarding.form.backend_mode = Some(BackendMode::Default);
        app.onboarding.form.public_server = Some(model::AUSTRIA_PAIR);
        app.onboarding.form.db_mode = DbMode::Plaintext;
        app.onboarding.form.plaintext_ack = true;
        app.onboarding.step = STEPS.len() - 1;
        submit(&mut app);
        assert!(app.onboarding.submitting);
        let earlier = app
            .pending
            .iter()
            .find(|(id, (t, _, _))| *t == TAG_COMPLETE && first.contains(id))
            .map(|(id, _)| id.clone())
            .expect("the first completion");
        // The first Finish's answer arrives: it is not the running Finish's.
        let data = json!({"workspace": {"name": "Second"}, "profile": {"name": "Private"}});
        deliver_to(&mut app, &earlier, data, None);
        assert!(app.onboarding.identity.is_none());
        assert!(app.onboarding.submitting);
        // The running Finish's own answer completes it, under its own name.
        let data = json!({"workspace": {"name": "Third"}, "profile": {"name": "Private"}});
        deliver(&mut app, TAG_COMPLETE, data, None);
        let identity = app.onboarding.identity.clone().expect("in the app");
        assert_eq!(identity.workspace, "Third");
    }

    #[test]
    fn a_late_failure_after_leaving_setup_does_not_restore_its_books() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        submit(&mut app);
        if let Some(f) = app.onboarding.finishing.as_mut() {
            f.created = Some(("Second".into(), "Private".into()));
            f.stage = Finish::AiCreate(json!({"name": "local"}));
        }
        provider_sent(&mut app);
        // Left while the provider was being created; its failure arrives afterwards.
        for _ in 0..STEPS.len() {
            go_back(&mut app);
        }
        let failed = json!({"code": "internal_error", "message": "keychain unavailable"});
        deliver(&mut app, TAG_AI, Value::Null, Some(failed));
        assert!(app.onboarding.created.is_none());
        assert!(app.onboarding.finish_error.is_none());
        app.pending.clear();
        begin_setup(&mut app);
        assert_eq!(sent(&app, "status"), 1);
    }

    #[test]
    fn a_folder_that_gained_books_meanwhile_keeps_its_assistant() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        with_assistant(&mut app);
        submit(&mut app);
        // Another client created books after Setup read the folder: the transaction says so.
        let data = json!({"workspace": {"name": "Second"}, "profile": {"name": "Private"},
            "existing_installation": true});
        deliver(&mut app, TAG_COMPLETE, data, None);
        assert_eq!(sent(&app, "ai.providers.create"), 0);
        assert_eq!(sent(&app, "ai.providers.set_default"), 0);
        assert!(app.onboarding.identity.is_some());
    }

    #[test]
    fn leaving_setup_after_a_later_failure_starts_another_books_set_next_time() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        submit(&mut app);
        if let Some(f) = app.onboarding.finishing.as_mut() {
            f.created = Some(("Second".into(), "Private".into()));
            f.stage = Finish::AiCreate(json!({"name": "local"}));
        }
        provider_fails(&mut app);
        assert!(app.onboarding.created.is_some());
        for _ in 0..STEPS.len() {
            go_back(&mut app);
        }
        assert!(app.onboarding.created.is_none());
        app.pending.clear();
        begin_setup(&mut app);
        // The folder is read again: it holds the books just created, under their name.
        assert_eq!(sent(&app, "status"), 1);
    }

    #[test]
    fn going_back_a_step_keeps_the_names_read() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        app.onboarding.seed_explicit = true;
        begin_setup(&mut app);
        let status = json!({"workspaces": 1, "database_encrypted": false});
        deliver(&mut app, TAG_FOLDER, status, None);
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 1);
        app.onboarding.step = 1;
        go_back(&mut app);
        let names = json!({"workspaces": [{"name": "Company"}]});
        deliver(&mut app, TAG_NAMES, names, None);
        assert_eq!(app.onboarding.form.taken, ["Company"]);
    }

    #[test]
    fn a_name_the_user_typed_stays_when_the_folder_has_books() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        app.onboarding.seed_explicit = true;
        begin_setup(&mut app);
        // Typed before the folder answered, and left the field.
        app.onboarding.form.workspace = rune::TextEdit::new("My Books");
        app.onboarding.touched.insert("workspace");
        let status = json!({"workspaces": 1, "database_encrypted": false});
        deliver(&mut app, TAG_FOLDER, status, None);
        assert_eq!(app.onboarding.form.workspace.text, "My Books");
        let names = json!({"workspaces": [{"name": "Company"}]});
        deliver(&mut app, TAG_NAMES, names, None);
        assert!(app.onboarding.form.essentials_complete());
    }

    #[test]
    fn finish_that_finds_books_returns_to_the_name() {
        let mut app = at_review(Folder::Unknown, DbMode::Plaintext);
        app.onboarding.seed_explicit = true;
        submit(&mut app);
        assert_eq!(sent(&app, "status"), 1);
        let status = json!({"workspaces": 2, "database_encrypted": false});
        deliver(&mut app, TAG_FOLDER, status, None);
        // Nothing is created: the user names the books and sees the review for this folder.
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        assert!(app.onboarding.finishing.is_none() && !app.onboarding.submitting);
        assert_eq!(app.onboarding.step, 0);
        assert_eq!(
            app.onboarding.finish_error,
            Some(t("onboarding:shell.folderHasBooks"))
        );
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 1);
        assert!(app.onboarding.form.keeps_assistant());
    }

    #[test]
    fn a_name_the_daemon_finds_taken_returns_to_the_name() {
        let mut app = at_review(
            Folder::Known {
                books: true,
                encrypted: false,
            },
            DbMode::Plaintext,
        );
        submit(&mut app);
        let taken = json!({"code": "conflict", "message": "A books set named 'Second' already exists.",
            "details": {"field": "workspace_label"}});
        deliver(&mut app, TAG_COMPLETE, Value::Null, Some(taken));
        assert_eq!(app.onboarding.step, 0);
        assert!(app.onboarding.form.name_taken());
        assert_eq!(
            app.onboarding.finish_error,
            Some(t("onboarding:essentials.booksNameTaken"))
        );
    }

    #[test]
    fn a_folder_that_locks_again_is_unlocked_again() {
        let mut app = at_review(
            Folder::Known {
                books: true,
                encrypted: true,
            },
            DbMode::Plaintext,
        );
        // An open, encrypted folder's Setup asks for no passphrase.
        app.onboarding.form.passphrase = rune::TextEdit::new("");
        submit(&mut app);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        // The daemon restarted and challenges for the passphrase.
        app.locked = true;
        poll(&mut app);
        assert_eq!(app.onboarding.form.folder, Folder::Locked);
        assert_eq!(app.onboarding.step, SECURITY_STEP);
        assert!(!app.onboarding.submitting && app.onboarding.finish_error.is_some());
        assert!(!app.onboarding.form.security_complete(), "asks again");
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 1);
    }

    #[test]
    fn a_folder_that_locks_after_its_books_exist_is_unlocked_before_the_assistant() {
        let mut app = at_review(
            Folder::Known {
                books: false,
                encrypted: true,
            },
            DbMode::Plaintext,
        );
        submit(&mut app);
        if let Some(f) = app.onboarding.finishing.as_mut() {
            f.created = Some(("Second".into(), "Private".into()));
            f.stage = Finish::AiCreate(json!({"name": "local"}));
        }
        app.locked = true;
        poll(&mut app);
        assert!(app.onboarding.created.is_some());
        assert_eq!(app.onboarding.form.folder, Folder::Locked);
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        app.onboarding.step = STEPS.len() - 1;
        app.pending.clear();
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 1);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        drop_answers(&mut app);
        let status =
            json!({"unlocked": true, "status": {"workspaces": 1, "database_encrypted": true}});
        deliver(&mut app, TAG_FOLDER_UNLOCK, status, None);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 0);
        let identity = app.onboarding.identity.clone().expect("in the app");
        assert_eq!(identity.workspace, "Second");
        assert!(identity.encrypted);
    }

    #[test]
    fn a_locked_folder_is_unlocked_on_the_security_step_and_its_names_checked() {
        let mut app = at_review(Folder::Locked, DbMode::Plaintext);
        app.onboarding.form.workspace = rune::TextEdit::new("My Books");
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        app.onboarding.step = SECURITY_STEP;
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 1);
        assert_eq!(app.onboarding.step, SECURITY_STEP);
        // A wrong passphrase stays on the step, with the lock screen's words.
        let denied =
            json!({"code": "local_auth_denied", "message": "passphrase verification failed"});
        deliver(&mut app, TAG_STEP_UNLOCK, Value::Null, Some(denied));
        assert!(!app.onboarding.submitting);
        assert_eq!(
            app.onboarding.finish_error,
            Some(t("chrome:lock.passphraseFailed"))
        );
        assert_eq!(app.onboarding.step, SECURITY_STEP);
        submit(&mut app);
        let status =
            json!({"unlocked": true, "status": {"workspaces": 1, "database_encrypted": true}});
        deliver(&mut app, TAG_STEP_UNLOCK, status, None);
        assert_eq!(app.onboarding.form.passphrase.text, "", "no copy kept");
        assert_eq!(sent(&app, "ui.profiles.snapshot"), 1);
        // The name is taken: back to the first step, where the field says so.
        let names = json!({"workspaces": [{"name": "My Books"}]});
        deliver(&mut app, TAG_NAMES, names, None);
        assert_eq!(app.onboarding.step, 0);
        assert!(app.onboarding.form.name_taken());
        // Renamed, the unlocked folder needs no passphrase again.
        app.onboarding.form.workspace = rune::TextEdit::new("Family");
        assert!(app.onboarding.form.security_complete());
        app.onboarding.step = STEPS.len() - 1;
        app.pending.clear();
        submit(&mut app);
        assert_eq!(sent(&app, "daemon.unlock"), 0);
        assert_eq!(sent(&app, "ui.onboarding.complete"), 1);
        created(&mut app);
        assert!(
            app.onboarding
                .identity
                .as_ref()
                .is_some_and(|i| i.encrypted)
        );
    }

    #[test]
    fn managing_sets_locks_the_previous_book_and_never_asks_for_its_password() {
        let mut a = quiet_app();
        a.locked = false;
        a.encrypted = true;
        begin_new_set(&mut a);
        assert_eq!(sent(&a, "daemon.lock"), 1);
        assert_eq!(sent(&a, "ui.projects.list"), 1);
        assert_eq!(sent(&a, "daemon.unlock"), 0);
        assert_eq!(a.onboarding.form.folder, Folder::NewProject);
        assert!(a.onboarding.form.passphrase.text.is_empty());
        a.onboarding.form.profile = TextEdit::new("Local");
        assert_eq!(
            a.onboarding
                .form
                .complete_args(BackendMode::Skip, 0, "FIFO")["profile_label"],
            "Local"
        );
    }
    #[test]
    fn unlock_retries_failed_defaults_but_keeps_a_successful_empty_list() {
        for failed in [false, true] {
            let mut app = quiet_app();
            enter_welcome_with(&mut app, false);
            app.onboarding.seed_explicit = true;
            begin_setup(&mut app);
            deliver(
                &mut app,
                TAG_FOLDER,
                json!({"workspaces":1,"database_encrypted":true}),
                None,
            );
            deliver(
                &mut app,
                TAG_DEFAULTS,
                json!({"backends": []}),
                failed.then(|| json!({"code": "internal_error", "message": "read failed"})),
            );
            poll(&mut app);
            assert_eq!(sent(&app, "ui.backends.public_defaults"), 0);
            app.lock_session(false);
            poll(&mut app);
            assert_eq!(sent(&app, "ui.backends.public_defaults"), 0);
            app.onboarding.form.workspace = TextEdit::new("Second");
            app.onboarding.form.passphrase = TextEdit::new("folder passphrase");
            app.onboarding.step = SECURITY_STEP;
            submit(&mut app);
            let status = json!({"status": {"workspaces": 0, "database_encrypted": true}});
            deliver(&mut app, TAG_STEP_UNLOCK, status, None);
            assert_eq!(
                sent(&app, "ui.backends.public_defaults"),
                usize::from(failed)
            );
            if failed {
                let rows = json!({"backends": [{
                    "name": "Liquid", "kind": "electrum", "url": "ssl://example.invalid:995",
                    "chain": "liquid", "liquid_opt_in": true
                }]});
                deliver(&mut app, TAG_DEFAULTS, rows, None);
                assert!(app.onboarding.defaults.as_ref().unwrap()[0].liquid_opt_in);
            }
        }
    }

    #[test]
    fn a_locked_folder_is_unlocked_with_its_passphrase() {
        let mut app = quiet_app();
        enter_welcome_with(&mut app, false);
        app.onboarding.seed_explicit = true;
        begin_setup(&mut app);
        // The folder's `status` answered with its challenge: the app locked, and Welcome
        // takes the lock back.
        app.lock_session(false);
        poll(&mut app);
        assert!(!app.locked);
        assert_eq!(app.onboarding.form.folder, Folder::Locked);
        app.onboarding.form.workspace = rune::TextEdit::new("Second");
        submit(&mut app);
        assert_eq!(app.onboarding.step, 1);
        assert_eq!(sent(&app, "ui.backends.public_defaults"), 0);
        app.onboarding.form.passphrase = rune::TextEdit::new("");
        assert!(!app.onboarding.form.security_complete());
        app.onboarding.form.passphrase = rune::TextEdit::new("folder passphrase");
        assert!(app.onboarding.form.security_complete());
        // Finishing unlocks the folder, then creates the books in it.
        let folder = app.onboarding.form.passphrase.clone();
        app.onboarding.form.backend_mode = Some(BackendMode::Skip);
        submit(&mut app);
        assert_eq!(app.onboarding.step, SECURITY_STEP);
        submit(&mut app);
        let status =
            json!({"unlocked": true, "status": {"workspaces": 1, "database_encrypted": true}});
        deliver(&mut app, TAG_STEP_UNLOCK, status.clone(), None);
        assert_eq!(sent(&app, "ui.backends.public_defaults"), 1);
        deliver(&mut app, TAG_NAMES, json!({"workspaces": []}), None);
        assert_eq!(app.onboarding.step, STEPS.len() - 1);

        // A folder locked again at Review requires a fresh unlock.
        let mut app2 = at_review(Folder::Locked, DbMode::Plaintext);
        app2.onboarding.form.passphrase = folder;
        submit(&mut app2);
        assert_eq!(sent(&app2, "ui.secrets.init"), 0);
        assert_eq!(sent(&app2, "daemon.unlock"), 1);
        assert_eq!(sent(&app2, "ui.onboarding.complete"), 0);
        let denied =
            json!({"code": "local_auth_denied", "message": "passphrase verification failed"});
        deliver(&mut app2, TAG_FOLDER_UNLOCK, Value::Null, Some(denied));
        assert_eq!(
            app2.onboarding.finish_error,
            Some(t("chrome:lock.passphraseFailed"))
        );
        app2.pending.clear();
        submit(&mut app2);
        deliver(&mut app2, TAG_FOLDER_UNLOCK, status, None);
        // The folder's names first: the books are created only under a free name.
        assert_eq!(sent(&app2, "ui.onboarding.complete"), 0);
        let names = json!({"workspaces": [{"name": "My Books"}]});
        deliver(&mut app2, TAG_NAMES, names, None);
        assert_eq!(sent(&app2, "ui.onboarding.complete"), 1);
        created(&mut app2);
        assert!(
            app2.onboarding
                .identity
                .as_ref()
                .is_some_and(|i| i.encrypted)
        );
    }
}
