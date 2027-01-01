//! The local Private and Business examples (docs/reference/demo.md).
//! The chooser on Welcome and the lock screen, and the book switcher, start
//! `kassiber projects demo --example …` on a worker thread. The CLI creates
//! a fresh book (and defers its local analysis index until first chain-analysis
//! read on desktop handoff). The desktop starts the daemon with the
//! demo's own offline and agent-access preference files. While it is open a **Demo** tag sits
//! beside the book name in the title bar ([`tag`]) and the book switcher offers **Leave demo**
//! and **Reset demo** ([`switcher_rows`]); a notice says so once, when it opens.
//!
//! - Nothing here reaches the network: the CLI writes local files, and the demo book has no
//!   sync backend: wallet sync fails closed with "no backend", and the title bar's connection
//!   check never starts (it lists view-only sample rows instead). AI and agents
//!   keep their usual explicit gates; the demo's providers are its own (they live in its
//!   database), and each new copy carries over the providers set up in the one before it, so
//!   a provider paired in the demo stays paired across Reset demo and Leave demo.
//! - The demo never becomes the remembered book: while it is open the preferences file keeps
//!   the real book's launch target and route (`persisted_book`, `persisted_route`), and leaving
//!   restores the daemon's previous data root. The copy stays on disk until the next **Try the
//!   demo**, which carries its providers into the new copy and then removes it.
//! - **Every way out is the same.** The demo's preference files travel with the daemon switch
//!   that opens it (`app::switch_root`'s `env`), never as ambient launch state, so any switch to
//!   another root (Leave demo, Reset welcome, the lock screen's "Open other books", a book set
//!   opened from the menu) runs on the user's own files, and `ended` clears the tag and the
//!   saved state. Exits that keep the root (Welcome) go back to the launch root
//!   first ([`leave_then`]), so a book set up afterwards never lands in the copy.
//! - `KASSIBER_DEMO_ROOT` (development and tests) names the directory that holds demo copies;
//!   without it the CLI uses `demo/` under the state root.

use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use rune::{El, Tx, col, row, text};
use serde_json::Value;

use crate::app::{App, ToastTone};
use crate::assistant::model::RowId;
use crate::i18n::t;
use crate::icons as I;
use crate::onboarding::model::{Identity, LaunchBook};
use crate::theme::Tk;
use crate::ui::ic;

/// Created by `projects demo` when it retains the active copy during reset.
const PENDING_RESET: &str = ".kassiber-demo-reset-pending";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Example {
    Private,
    #[default]
    Business,
}

impl Example {
    fn id(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Business => "business",
        }
    }
    fn label(self) -> String {
        t(match self {
            Self::Private => "chrome:demo.private",
            Self::Business => "chrome:demo.business",
        })
    }
    fn detail(self) -> String {
        t(match self {
            Self::Private => "chrome:demo.privateDetail",
            Self::Business => "chrome:demo.businessDetail",
        })
    }
    fn glyph(self) -> &'static rune::Icon {
        match self {
            Self::Private => &I::USER,
            Self::Business => &I::RECEIPT,
        }
    }
}

/// What `projects demo` wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub example: Example,
    pub data_root: PathBuf,
    pub state_root: PathBuf,
    /// The demo's own preference files, passed to the daemon and to agent commands.
    pub env: Vec<(String, String)>,
    /// The earlier copy's AI providers could not be carried (`ai_providers_carry_failed`): the
    /// copy opens without them, and the user is told so.
    pub providers_lost: bool,
}

/// What the app goes back to on **Leave demo**.
#[derive(Clone, Debug, Default)]
pub struct Saved {
    root: Option<PathBuf>,
    book: Option<LaunchBook>,
    route: String,
    /// The assistant's model choice (`assistant.selection`) and the row it was made on
    /// (`assistant.selection_row`): the demo starts without one and leaving gives this one back.
    selection: Option<(String, String)>,
    selection_row: Option<RowId>,
}

#[derive(Default)]
pub struct Demo {
    pub(crate) chooser: Option<&'static str>,
    pub active: Option<Session>,
    /// A `projects demo` run in flight.
    job: Option<DemoJob>,
    pub error: Option<String>,
    saved: Option<Saved>,
    /// The daemon is switching to or from the demo (the tag's and switcher's spinner).
    pub switching: bool,
    /// The demo's own stack goal (`overview::goal::target`): `None` until it is edited in the
    /// demo (a round target above the demo's stack), `Some(None)` once removed there. The
    /// owner's goal lives in the shared overview layout and never shows against demo coins.
    pub goal: Option<Option<u64>>,
    /// SYNTHETIC (scenes and tests): show the demo's view-only parts, the title bar's sample
    /// connections, on the open book without opening a demo. Nothing else treats the book as
    /// the demo: no tag, no Leave or Reset, and Settings writes as usual.
    pub preview: bool,
}

struct DemoJob {
    session: u64,
    reset: bool,
    result: Receiver<Result<(Session, ChildStdin), String>>,
}

// Changing a provider also covers key moves, the default and acknowledgements.
fn provider_write(kind: &str) -> bool {
    kind.starts_with("ai.providers.") && !matches!(kind, "ai.providers.list" | "ai.providers.get")
        || matches!(
            kind,
            "ai.test_connection" | "ai.list_models" | "ai.provider_runtime.status"
        )
}

impl Demo {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.switching
    }

    pub fn check_request(
        &self,
        session: u64,
        kind: &str,
        args: &Value,
    ) -> Result<(), crate::daemon::DaemonError> {
        if self
            .job
            .as_ref()
            .is_some_and(|job| job.reset && job.session == session)
            && provider_write(kind)
            && !(matches!(kind, "ai.list_models" | "ai.provider_runtime.status")
                && args["cached_only"] == true)
        {
            return Err(crate::daemon::DaemonError::new(
                "demo_reset_pending",
                t("chrome:demo.waitForReset"),
            )
            .retryable());
        }
        Ok(())
    }
}

/// The demo never replaces the real launch target, even on a reset.
pub fn persisted_book(app: &App) -> Option<LaunchBook> {
    if app.demo.active.is_some() {
        app.demo.saved.as_ref()?.book.clone()
    } else {
        app.onboarding.identity.as_ref().map(Identity::launch_book)
    }
}

/// The assistant model choice the preferences file keeps, with the row it was made on: the real
/// book's while the demo is open.
pub fn persisted_selection(app: &App) -> Option<(String, String, Option<RowId>)> {
    let (selection, row) = match (&app.demo.active, &app.demo.saved) {
        (Some(_), Some(saved)) => (&saved.selection, &saved.selection_row),
        _ => (&app.assistant.selection, &app.assistant.selection_row),
    };
    let (p, m) = selection.clone()?;
    let row = row.clone().filter(|r| r.name == p);
    Some((p, m, row))
}

/// The route the preferences file keeps: the real book's while the demo is open.
pub fn persisted_route(app: &App) -> String {
    match (&app.demo.active, &app.demo.saved) {
        (Some(_), Some(saved)) => saved.route.clone(),
        (Some(_), None) => String::new(),
        _ => app.route.0.clone(),
    }
}

// ---- Creating a copy ---------------------------------------------------------------------

const TIMEOUT: Duration = Duration::from_secs(180);
const MAX_OUTPUT: u64 = 256 * 1024;

/// `--path` for `projects demo`: the development override, or the CLI's default.
fn demo_base() -> Option<String> {
    std::env::var("KASSIBER_DEMO_ROOT")
        .ok()
        .filter(|v| !v.trim().is_empty())
}

/// The CLI's answer: the copy's roots and preference environment.
fn parse(stdout: impl std::io::Read) -> Result<Session, String> {
    // The CLI keeps the demo directory locked after flushing the envelope.
    // Read one JSON value without waiting for the child to exit.
    let v = serde_json::Deserializer::from_reader(stdout)
        .into_iter::<Value>()
        .next()
        .and_then(Result::ok)
        .ok_or("The Kassiber CLI returned no readable answer.")?;
    if v["kind"] == "error" {
        let m = v["error"]["message"]
            .as_str()
            .unwrap_or("The demo book could not be written.");
        return Err(m.to_owned());
    }
    let d = &v["data"];
    let data_root = d["data_root"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("The Kassiber CLI named no demo book.")?;
    let state_root = d["state_root"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("The Kassiber CLI named no demo book.")?;
    let env = d["preference_environment"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .filter(|(k, _)| k.starts_with("KASSIBER_"))
                .collect()
        })
        .unwrap_or_default();
    Ok(Session {
        example: match d["example"].as_str() {
            Some("private") => Example::Private,
            Some("business") | None => Example::Business,
            _ => return Err(t("chrome:demo.unknownExample")),
        },
        data_root: PathBuf::from(data_root),
        state_root: PathBuf::from(state_root),
        env,
        providers_lost: d["ai_providers_carry_failed"] == true,
    })
}

fn active_copy(app: &App, example: Example) -> Option<PathBuf> {
    app.demo
        .active
        .as_ref()
        .filter(|s| s.example == example)
        .map(|s| s.state_root.clone())
}

/// The current daemon needs its copy until the replacement reports ready.
fn run_create(example: Example, keep: Option<&Path>) -> Result<(Session, ChildStdin), String> {
    let cmd = crate::native::cli::kassiber_command().map_err(|(m, _)| m)?;
    let mut c = Command::new(&cmd.program);
    c.args(["--machine", "projects", "demo", "--example", example.id()]);
    c.env_remove("KASSIBER_DEMO_KEEP_ROOT");
    c.env("KASSIBER_DEMO_HANDOFF", "1");
    if let Some(root) = keep {
        c.env("KASSIBER_DEMO_KEEP_ROOT", root);
    }
    if let Some(base) = demo_base() {
        c.args(["--path", &base]);
    }
    let mut child = c
        .current_dir(&cmd.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start the Kassiber CLI.".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Could not read the Kassiber CLI.")?;
    let (send, recv) = channel();
    let lang = crate::i18n::lang();
    std::thread::spawn(move || {
        use std::io::Read;
        crate::i18n::set_lang(lang);
        let _ = send.send(parse(std::io::BufReader::new(stdout.take(MAX_OUTPUT))));
    });
    let result = match recv.recv_timeout(TIMEOUT) {
        Ok(result) => result,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Writing the demo book took too long.".into());
        }
    };
    let handoff = child.stdin.take().expect("piped demo stdin");
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let session = result?;
    if session.example != example {
        return Err(t("chrome:demo.differentExample"));
    }
    Ok((session, handoff))
}

/// **Try the demo** / **Reset demo**: a fresh copy on a worker thread.
fn start(app: &mut App, example: Example) {
    app.demo.chooser = None;
    if app.demo.busy() {
        return;
    }
    app.demo.error = None;
    let (send, recv) = channel();
    let keep = active_copy(app, example);
    let reset = keep.is_some();
    if reset
        && app
            .pending
            .values()
            .any(|(_, kind, _)| provider_write(kind))
    {
        fail(app, t("chrome:demo.waitForProvider"));
        return;
    }
    let lang = app.prefs.lang;
    let wake = crate::native::waker();
    std::thread::spawn(move || {
        crate::i18n::set_lang(lang);
        let _ = send.send(run_create(example, keep.as_deref()));
        if let Some(wake) = wake {
            wake();
        }
    });
    app.demo.job = Some(DemoJob {
        session: app.session,
        reset,
        result: recv,
    });
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    poll_job(app, || tx.wake_after(Duration::from_millis(100)))
}

fn poll_job(app: &mut App, wake: impl FnOnce()) -> bool {
    let Some(job) = &app.demo.job else {
        return false;
    };
    // Keep creation busy even across a book switch. Dropping a stale
    // response closes its pipe and releases the directory lock.
    let result = match job.result.try_recv() {
        Err(TryRecvError::Empty) => {
            wake();
            return false;
        }
        _ if job.session != app.session => {
            app.demo.job = None;
            return true;
        }
        Err(TryRecvError::Disconnected) => Err("The demo book could not be written.".into()),
        Ok(result) => result,
    };
    app.demo.job = None;
    match result {
        Ok((session, handoff)) => open(app, session, Some(handoff)),
        Err(e) => fail(app, e),
    }
    true
}

fn fail(app: &mut App, message: String) {
    app.demo.error = Some(message.clone());
    app.toast(
        ToastTone::Error,
        &t("chrome:demo.startFailed"),
        Some(message),
        Some("demo"),
    );
}

/// The demo book's identity (the bundled book's labels); kept in memory only.
fn identity(example: Example) -> Identity {
    let name = match example {
        Example::Private => "Demo Private",
        Example::Business => "Regtest Demo",
    };
    Identity {
        name: name.into(),
        workspace: name.into(),
        profile: name.into(),
        country: "AT".into(),
        encrypted: false,
        tax_country: Some("at".into()),
        fiat_currency: Some("EUR".into()),
        tax_long_term_days: Some(0),
        gains_algorithm: Some("MOVING_AVERAGE_AT".into()),
        database_mode: Some("plaintext".into()),
        backend_setup_mode: Some("custom".into()),
        ..Identity::default()
    }
}

/// Restarts the daemon on the new copy with the demo's preference files (in the background:
/// the tag and switcher show "Preparing" until it is ready).
fn open(app: &mut App, session: Session, handoff: Option<ChildStdin>) {
    let example = session.example;
    let replaced = active_copy(app, example).filter(|root| *root != session.state_root);
    let reset = replaced.is_some();
    // What Leave demo goes back to: the book open now, or (a reset) what the first open saved.
    // The switch ends the copy it replaces (`ended`), so it is carried across.
    let saved = if app.demo.active.is_some() {
        app.demo.saved.clone()
    } else {
        Some(Saved {
            root: app.daemon.launch.data_root.clone(),
            book: persisted_book(app),
            route: app.route.0.clone(),
            selection: app.assistant.selection.clone(),
            selection_row: app.assistant.selection_row.clone(),
        })
    };
    app.demo.switching = true;
    let (root, env) = (Some(session.data_root.clone()), session.env.clone());
    crate::app::switch_root(
        app,
        root,
        env,
        move |app: &mut App, result: Result<(), String>| {
            // Closing the pipe releases the CLI lock, including if this
            // continuation is dropped by a superseding switch.
            let _handoff = handoff;
            app.demo.switching = false;
            if let Err(e) = result {
                // The book that was open stays; its screens read again.
                if app.onboarding.identity.is_some() && !app.locked {
                    app.load_book();
                }
                fail(app, e);
                return;
            }
            if let Some(root) = replaced {
                // A failed or superseded switch must leave its snapshot
                // behind the current copy when the CLI next carries providers.
                let _ = std::fs::remove_file(session.state_root.join(PENDING_RESET));
                remove_copy(&root);
            }
            app.demo.saved = saved;
            app.demo.active = Some(session);
            app.demo.goal = None;
            // The demo's providers are its own rows: it starts without the real book's model.
            app.assistant.selection = None;
            app.assistant.selection_row = None;
            crate::onboarding::enter_app(app, identity(example));
            // The one notice: the tag in the title bar marks the demo from here on.
            let (tone, key) = if reset {
                (ToastTone::Success, "chrome:demo.resetDone")
            } else {
                (ToastTone::Info, "chrome:demo.opened")
            };
            app.toast(tone, &t(key), None, Some("demo"));
            if app.demo.active.as_ref().is_some_and(|s| s.providers_lost) {
                app.toast(
                    ToastTone::Warning,
                    &t("chrome:demo.providersLost"),
                    None,
                    Some("demo-providers"),
                );
            }
        },
    );
}

/// What follows leaving the demo.
pub enum Then {
    /// **Leave demo**: the book that was open before, on its page.
    Restore,
    /// Welcome (Reset welcome, "Open other books"): the launch's own root, no identity.
    Welcome,
    /// A book set picked from the menu: opened on the user's own daemon.
    SelectProject(String),
}

/// **Leave demo**.
pub fn leave(app: &mut App) {
    leave_then(app, Then::Restore);
}

/// The one way out of the demo: the daemon goes back to the root the demo replaced (the
/// launch's own root for Welcome) on the user's own preference files, the copy and the demo's
/// state go (`ended`, from the switch), then `then`. While it switches the tag shows
/// "Preparing"; requests made meanwhile reach the restored daemon, never the copy. If the
/// switch fails the demo stays open.
pub fn leave_then(app: &mut App, then: Then) {
    if app.demo.active.is_none() {
        return;
    }
    let saved = app.demo.saved.clone().unwrap_or_default();
    app.demo.switching = true;
    let root = match then {
        Then::Welcome => app.onboarding.seed.clone(),
        _ => saved.root.clone(),
    };
    if matches!(then, Then::Welcome) {
        // Welcome takes over now (it reads nothing until the switch is decided).
        app.onboarding.identity = None;
        crate::onboarding::enter_welcome(app);
    }
    crate::app::switch_root(
        app,
        root,
        Vec::new(),
        move |app: &mut App, result: Result<(), String>| {
            app.demo.switching = false;
            if let Err(e) = result {
                // Still in the demo: back into it, never Welcome on the demo's daemon.
                if let Some(session) = &app.demo.active {
                    crate::onboarding::enter_app(app, identity(session.example));
                }
                app.toast(
                    ToastTone::Error,
                    &t("chrome:demo.leaveFailed"),
                    Some(e),
                    Some("demo"),
                );
                return;
            }
            // `ended` already ran (the environment changed); this is the case of a demo whose own
            // root and environment equalled the restored ones, which cannot happen, but leaves
            // nothing behind either way.
            if app.demo.active.is_some() {
                ended(app);
            }
            match then {
                Then::Restore => match saved.book {
                    Some(identity) => {
                        crate::onboarding::enter_app(app, identity.resume());
                        if !saved.route.is_empty() && saved.route != "/" {
                            app.navigate(&saved.route);
                        }
                    }
                    None => {
                        app.onboarding.identity = None;
                        crate::onboarding::enter_welcome(app);
                    }
                },
                Then::Welcome => {
                    let explicit = app.onboarding.seed_explicit;
                    app.daemon.launch.explicit_root = explicit;
                    app.launch.explicit_root = explicit;
                }
                Then::SelectProject(id) => {
                    if let Some(identity) = saved.book {
                        crate::onboarding::enter_app(app, identity.resume());
                    }
                    crate::shell::books::select_project(app, &id);
                }
            }
        },
    );
}

/// Leave and cross-example switches keep the previous demo's providers.
/// Only a successful reset of the same example can retire its old copy.
pub fn ended(app: &mut App) {
    if app.demo.active.take().is_none() {
        return;
    }
    // The real book's model choice comes back with its book.
    if let Some(saved) = app.demo.saved.take() {
        app.assistant.selection = saved.selection;
        app.assistant.selection_row = saved.selection_row;
        app.assistant.selection_settled = false;
    }
    app.demo.error = None;
    app.demo.goal = None;
}

/// Removes a demo copy, only when it carries the demo marker (the CLI prunes the rest).
fn remove_copy(root: &Path) {
    if root.join("config").join("demo.json").is_file() {
        let _ = std::fs::remove_dir_all(root);
    }
}

// ---- Views -------------------------------------------------------------------------------

/// The title bar badge opens the sidebar switcher with Leave and Reset.
pub fn tag(app: &App, tk: &Tk) -> Option<El> {
    app.demo.active.as_ref()?;
    let amber = amber(tk);
    let glyph = if app.demo.busy() {
        crate::ui::loading(tk.r(0.75), amber)
    } else {
        ic(&I::FLASK_CONICAL, tk.r(0.75), amber)
    };
    Some(
        row()
            .key("demo-tag")
            .gap(tk.r(0.25))
            .px(tk.r(0.375))
            .h(tk.r(1.25))
            .center_y()
            .radius(tk.r(0.375))
            .fill(amber.alpha(0.12))
            .role("button")
            .label(t("chrome:demo.region"))
            .help(t("chrome:demo.body"))
            .no_window_drag()
            .expanded(app.shell.popup == Some(crate::shell::Popup::Books))
            .on_press(crate::shell::books::toggle)
            .child(glyph)
            .child(
                text(t("chrome:demo.badge"))
                    .font(tk.txs(600.0))
                    .color(amber),
            ),
    )
}

/// The demo's mark colour (amber, as the web's demo badge).
pub(crate) fn amber(tk: &Tk) -> rune::Color {
    rune::color::hex(if tk.dark { "#fbbf24" } else { "#b45309" }).expect("hex")
}

/// Opening the menu is local. Only choosing an example creates a copy.
pub fn chooser(app: &App, tk: &Tk, layer: &mut Vec<El>, blocked: bool, locked: bool) -> El {
    use crate::ui::button::{Size, Variant, button};
    use crate::ui::popup::{Popup, TriggerExt};
    let (key, variant, size) = if locked {
        ("sh-lock-demo", Variant::Link, Size::Sm)
    } else {
        ("onb-demo", Variant::Ghost, Size::Lg)
    };
    let enabled = !blocked && !app.demo.busy();
    let label = t(if app.demo.busy() {
        "onboarding:start.tryDemo.titleOpening"
    } else {
        "onboarding:start.tryDemo.title"
    });
    let button = button(
        tk,
        key,
        variant,
        size,
        Some(&I::FLASK_CONICAL),
        &label,
        enabled,
    )
    .help(t("onboarding:start.tryDemo.tooltip"));
    if !enabled {
        return button;
    }
    let open = app.demo.chooser == Some(key);
    if open {
        let mut menu = Popup::menu(key, |a: &mut App| a.demo.chooser = None);
        for example in [Example::Private, Example::Business] {
            let item_key = format!("{key}-{}", example.id());
            let item = row()
                .key(item_key.clone())
                .w_full()
                .padding(tk.r(0.625))
                .gap(tk.r(0.625))
                .radius(tk.r(0.375))
                .center_y()
                .hover(tk.accent)
                .focus_highlight(tk.accent)
                .focusable(true)
                .role("menuitem")
                .label(example.label())
                .child(ic(example.glyph(), tk.r(1.0), tk.muted_fg))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.125))
                        .child(text(example.label()).font(tk.tsm(500.0)).color(tk.fg))
                        .child(
                            text(example.detail())
                                .font(tk.txs(400.0))
                                .color(tk.muted_fg)
                                .wrap(),
                        ),
                )
                .on_press(move |a: &mut App| start(a, example));
            menu.item(item, item_key, example.label(), true, false);
        }
        menu.mount(
            tk,
            layer,
            col().w(tk.r(18.5)).padding(tk.r(0.25)).label(label),
            |l| crate::shell::glass(tk, col().min_h(0.0).child(l)),
            if locked {
                rune_kit::Placement::TopEnd
            } else {
                rune_kit::Placement::BottomStart
            },
            tk.r(0.25),
        );
    }
    button.menu_trigger(open, move |a: &mut App| {
        a.demo.chooser = (!open).then_some(key)
    })
}

/// The book switcher offers both examples. A reset always reopens the current one.
pub fn switcher_rows(app: &App, tk: &Tk) -> Vec<El> {
    if app.demo.busy() {
        return vec![
            menu_row(
                tk,
                "sh-books-demo",
                &I::FLASK_CONICAL,
                t("chrome:demo.preparing"),
            )
            .disabled(true),
        ];
    }
    let mut rows = vec![];
    let active = app.demo.active.as_ref().map(|session| session.example);
    if let Some(example) = active {
        rows.push(
            menu_row(tk, "sh-books-demo", &I::LOG_OUT, t("chrome:demo.leave")).on_press(
                |a: &mut App| {
                    a.shell.popup = None;
                    leave(a);
                },
            ),
        );
        rows.push(
            menu_row(
                tk,
                "sh-books-demo-reset",
                &I::ROTATE_CCW,
                t("chrome:demo.reset"),
            )
            .on_press(move |a: &mut App| {
                a.shell.popup = None;
                start(a, example);
            }),
        );
    }
    for example in [Example::Private, Example::Business] {
        if active != Some(example) {
            rows.push(
                menu_row(
                    tk,
                    &format!("sh-books-demo-{}", example.id()),
                    example.glyph(),
                    example.label(),
                )
                .help(example.detail())
                .on_press(move |a: &mut App| {
                    a.shell.popup = None;
                    start(a, example);
                }),
            );
        }
    }
    rows
}

fn menu_row(tk: &Tk, key: &str, glyph: &'static rune::Icon, label: String) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .px(tk.r(0.5))
        .py(tk.r(0.375))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(tk.accent)
        .role("button")
        .label(label.clone())
        .child(ic(glyph, tk.r(1.0), tk.muted_fg))
        .child(text(label).font(tk.tsm(400.0)).color(tk.fg))
}

/// The note under the agent command in Settings → Assistant while the demo is open.
pub fn agents_note(app: &App, tk: &Tk) -> Option<El> {
    app.demo.active.as_ref()?;
    Some(
        col().w_full().px(tk.r(1.0)).pb(tk.r(0.5)).child(
            text(t("chrome:demo.mcpHint"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        ),
    )
}

// ---- Scenes ------------------------------------------------------------------------------

/// Headless: pumps until a switch is decided and the reads it sent have answered (or 30 s pass).
fn settle(a: &mut App) {
    a.settle(Duration::from_secs(30));
}

/// A live demo for headless runs: refuses without `KASSIBER_DEMO_ROOT`, so a scene never
/// writes under the real state root.
pub(crate) fn live(a: &mut App) {
    live_example(a, Example::Business)
}

fn live_example(a: &mut App, example: Example) {
    if demo_base().is_none() {
        a.demo.error = Some("KASSIBER_DEMO_ROOT is not set".into());
        return;
    }
    match run_create(example, active_copy(a, example).as_deref()) {
        Ok((session, handoff)) => open(a, session, Some(handoff)),
        Err(e) => fail(a, e),
    }
    settle(a);
    settle(a);
}

fn light(a: &mut App) {
    a.prefs.theme = crate::app::ThemeMode::Light;
}

fn de(a: &mut App) {
    a.prefs.lang = crate::i18n::Lang::De;
}

pub static SCENES: &[crate::app::Scene] = &[
    ("demo-live", live),
    ("demo-private", |a| live_example(a, Example::Private)),
    ("demo-private-wallets", |a| {
        live_example(a, Example::Private);
        a.navigate("/connections");
        settle(a);
    }),
    ("demo-business-stores", |a| {
        live(a);
        a.navigate("/connections");
        a.wallets.list.group_by_store = true;
        settle(a);
    }),
    ("demo-live-de", |a| {
        de(a);
        live(a);
    }),
    ("demo-live-light", |a| {
        light(a);
        live(a);
    }),
    // Leave: back on the launch book, the copy kept for the next demo's providers.
    ("demo-left", |a| {
        live(a);
        leave(a);
        settle(a);
        settle(a);
    }),
    // Stack goal in the demo: the owner's goal (₿ 10 here) stays theirs; the demo measures
    // against a round target above its own stack.
    ("demo-goal", |a| {
        use crate::overview::grid::model::{Size, WidgetId};
        a.ov.layout.set_goal_sats(Some(10 * 100_000_000));
        a.ov.layout.add(WidgetId::Goal, Size::Medium);
        live(a);
    }),
    // The switcher inside the demo: Leave demo and Reset demo.
    ("demo-switcher-open", |a| {
        live(a);
        a.shell.popup = Some(crate::shell::Popup::Books);
        a.send("ui.profiles.snapshot", Value::Null, "app.profiles");
        settle(a);
    }),
    ("demo-transactions", |a| {
        live(a);
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
    }),
    ("demo-switcher", |a| {
        a.shell.popup = Some(crate::shell::Popup::Books);
        a.send("ui.profiles.snapshot", Value::Null, "app.profiles");
        settle(a);
    }),
    ("demo-switcher-de", |a| {
        de(a);
        a.shell.popup = Some(crate::shell::Popup::Books);
        a.send("ui.profiles.snapshot", Value::Null, "app.profiles");
        settle(a);
    }),
    // Agents on inside the demo: the demo daemon writes the demo's own agent-access file.
    ("demo-agents-on", |a| {
        live(a);
        a.send(
            "ui.agent_access.configure",
            serde_json::json!({"mcp_enabled": true, "ai_features_enabled": true}),
            "demo.scene_agents",
        );
        settle(a);
        crate::settings::open_section(a, "assistant");
        crate::settings::prime(a);
        settle(a);
    }),
    ("demo-agents", |a| {
        live(a);
        crate::settings::open_section(a, "assistant");
        crate::settings::prime(a);
        settle(a);
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_the_copy_and_its_preferences() {
        let out = br#"{"kind":"projects.demo","schema_version":1,"data":{"data_root":"/d/g/data","state_root":"/d/g","preference_environment":{"KASSIBER_OFFLINE_PREFERENCE_FILE":"/d/g/config/offline-mode.json","KASSIBER_AGENT_ACCESS_FILE":"/d/g/config/agent-access.json","OTHER":"x"}}}"#;
        let s = parse(&out[..]).unwrap();
        assert_eq!(s.data_root, PathBuf::from("/d/g/data"));
        assert_eq!(s.state_root, PathBuf::from("/d/g"));
        assert_eq!(s.env.len(), 2, "only Kassiber preference variables pass");
        assert!(!s.providers_lost);
        let lost = br#"{"kind":"projects.demo","data":{"data_root":"/d/g/data","state_root":"/d/g","ai_providers_carry_failed":true}}"#;
        assert!(parse(&lost[..]).unwrap().providers_lost);
        let err = parse(&br#"{"kind":"error","error":{"message":"The demo path holds files that are not Kassiber demo copies"}}"#[..]).unwrap_err();
        assert!(err.contains("not Kassiber demo copies"));
        assert!(parse(&b"garbage"[..]).is_err());
    }

    #[test]
    fn provider_edits_and_the_reset_snapshot_cannot_overlap() {
        let mut app = crate::app::tests::quiet_app();
        let active = copy("provider-write");
        app.demo.active = Some(active.clone());
        crate::app::tests::inject(&mut app, "ai.providers.update", "settings.ai_update");
        start(&mut app, active.example);
        assert!(!app.demo.busy());
        assert_eq!(app.demo.error, Some(t("chrome:demo.waitForProvider")));
        let (send, result) = channel();
        app.demo.job = Some(DemoJob {
            session: app.session,
            reset: true,
            result,
        });
        for kind in [
            "ai.providers.update",
            "ai.providers.set_api_key",
            "ai.providers.delete",
            "ai.providers.set_default",
            "ai.test_connection",
        ] {
            assert!(
                app.demo
                    .check_request(app.session, kind, &Value::Null)
                    .is_err()
            );
            assert!(
                app.demo
                    .check_request(app.session + 1, kind, &Value::Null)
                    .is_ok()
            );
        }
        assert!(
            app.demo
                .check_request(app.session, "ai.providers.list", &Value::Null)
                .is_ok()
        );
        assert!(
            app.demo
                .check_request(
                    app.session,
                    "ai.list_models",
                    &serde_json::json!({"cached_only":true})
                )
                .is_ok()
        );
        send.send(Err("cancelled".into())).unwrap();
        assert!(poll_job(&mut app, || panic!("already complete")));
        assert!(
            app.demo
                .check_request(app.session, "ai.providers.update", &Value::Null)
                .is_ok()
        );
        remove_copy(&active.state_root);
    }

    #[test]
    fn a_late_demo_result_does_not_replace_a_newer_book_selection() {
        let mut app = crate::app::tests::quiet_app();
        for stale in [true, false] {
            let (send, result) = channel();
            app.demo.job = Some(DemoJob {
                session: app.session,
                reset: false,
                result,
            });
            if stale {
                app.session += 1;
            }
            let mut scheduled = false;
            assert!(!poll_job(&mut app, || scheduled = true));
            assert!(scheduled && app.demo.busy());
            send.send(Err("result".into())).unwrap();
            assert!(poll_job(&mut app, || panic!("already complete")));
            assert!(!app.demo.busy());
            assert_eq!(app.demo.error.as_deref(), (!stale).then_some("result"));
        }
    }

    #[test]
    fn only_marked_copies_are_removed() {
        let dir = std::env::temp_dir().join(format!("kassiber-demo-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plain")).unwrap();
        remove_copy(&dir.join("plain"));
        assert!(dir.join("plain").is_dir());
        std::fs::create_dir_all(dir.join("copy/config")).unwrap();
        std::fs::write(dir.join("copy/config/demo.json"), "{}").unwrap();
        remove_copy(&dir.join("copy"));
        assert!(!dir.join("copy").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- Leaving the demo (review finding 1) ----

    use crate::app::Route;
    use crate::daemon::{Launch, Supervisor};

    #[cfg_attr(not(unix), allow(dead_code))] // used by the unix-only stub-daemon tests
    /// An app on a stub daemon (`daemon::tests::stub`) serving the user's own book "home-book".
    fn stub_app() -> App {
        let mut app = crate::app::tests::quiet_app();
        let stub = crate::daemon::tests::stub();
        app.daemon = Supervisor::new(Launch {
            data_root: Some("home-book".into()),
            explicit_root: true,
            bin_flag: Some(stub.clone()),
            binary: stub,
            env: Vec::new(),
        });
        app.launch = app.daemon.launch.clone();
        app.onboarding.seed = Some("home-book".into());
        app.onboarding.seed_explicit = true;
        app.onboarding.identity = Some(Identity {
            name: "Home".into(),
            workspace: "Private workspace".into(),
            encrypted: true,
            imported: Some(crate::persist::model::book_key(app.daemon.data_root())),
            ..Identity::default()
        });
        app.route = Route("/transactions".into());
        app
    }

    #[cfg_attr(not(unix), allow(dead_code))] // used by the unix-only stub-daemon tests
    /// A demo copy on disk (with its marker) and its preference files.
    fn copy(name: &str) -> Session {
        let root =
            std::env::temp_dir().join(format!("kassiber-demo-exit-{}-{name}", std::process::id()));
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(root.join("config/demo.json"), "{}").unwrap();
        let file = |f: &str| root.join("config").join(f).to_string_lossy().into_owned();
        Session {
            example: Example::Business,
            data_root: root.join("data"),
            env: vec![
                (
                    "KASSIBER_AGENT_ACCESS_FILE".into(),
                    file("agent-access.json"),
                ),
                (
                    "KASSIBER_OFFLINE_PREFERENCE_FILE".into(),
                    file("offline-mode.json"),
                ),
            ],
            state_root: root,
            providers_lost: false,
        }
    }

    #[cfg_attr(not(unix), allow(dead_code))] // used by the unix-only stub-daemon tests
    fn pid_of(app: &App, kind: &str) -> Option<i64> {
        app.read(kind).and_then(|d| d["pid"].as_i64())
    }

    #[cfg_attr(not(unix), allow(dead_code))] // used by the unix-only stub-daemon tests
    #[derive(Clone, Copy, Debug)]
    enum Exit {
        Leave,
        ResetWelcome,
        OpenOtherBooks,
        SelectProject,
    }

    #[cfg(unix)]
    #[test]
    fn saved_assistant_waits_for_the_demo_instead_of_opening_the_default_book() {
        for (panel, bar) in [(true, "hidden"), (false, "composer"), (false, "launcher")] {
            let mut app = stub_app();
            crate::onboarding::enter_welcome_with(&mut app, false);
            app.prefs.ai_features = true;
            app.prefs.right_panel_open = panel;
            app.assistant.tab_open = panel;
            app.settings.prefs.closed_bar = bar;
            app.sent.clear();
            let mut tx = Tx::default();
            crate::assistant::poll(&mut app, &mut tx);
            assert!(app.sent.is_empty() && !app.daemon.running());

            let session = copy(bar);
            open(&mut app, session.clone(), None);
            crate::assistant::poll(&mut app, &mut tx);
            assert!(app.sent.is_empty());
            app.settle(Duration::from_secs(20));
            assert_eq!(app.route.path(), "/overview");
            assert_eq!(app.daemon.data_root(), Some(session.data_root.as_path()));
            crate::assistant::poll(&mut app, &mut tx);
            assert!(app.sent.iter().any(|(k, _)| k == "ai.providers.list"));
            assert_eq!(
                app.sent.iter().any(|(k, _)| k == "ui.chat.sessions.list"),
                panel
            );
            drop(app);
            remove_copy(&session.state_root);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_demo_started_from_welcome_leaves_no_launch_target() {
        let mut app = stub_app();
        app.onboarding.identity = None;
        app.route = Route("/".into());
        let session = copy("welcome");
        open(&mut app, session.clone(), None);
        app.settle(Duration::from_secs(20));
        assert!(app.demo.active.is_some());
        assert!(persisted_book(&app).is_none());
        leave(&mut app);
        app.settle(Duration::from_secs(20));
        assert!(crate::onboarding::shows(&app));
        assert!(persisted_book(&app).is_none());
        remove_copy(&session.state_root);
    }

    #[cfg(unix)]
    #[test]
    fn every_way_out_leaves_the_demo_completely() {
        for exit in [
            Exit::Leave,
            Exit::ResetWelcome,
            Exit::OpenOtherBooks,
            Exit::SelectProject,
        ] {
            let mut app = stub_app();
            let home_model = Some(("codex-cli".to_owned(), "gpt-6.2-sol".to_owned()));
            let home_row = RowId {
                name: "codex-cli".into(),
                kind: "remote".into(),
                base_url: "codex-cli://default".into(),
            };
            app.assistant.selection = home_model.clone();
            app.assistant.selection_row = Some(home_row.clone());
            let session = copy(&format!("{exit:?}"));
            open(&mut app, session.clone(), None);
            // Opening never blocks: the banner's spinner shows while the copy's daemon warms.
            assert!(app.demo.busy() && app.switching());
            app.settle(Duration::from_secs(20));
            assert_eq!(app.demo.active.as_ref(), Some(&session), "{exit:?}");
            assert_eq!(app.daemon.launch.env, session.env);
            assert_eq!(app.daemon.data_root(), Some(session.data_root.as_path()));
            assert_eq!(
                persisted_book(&app).unwrap().resume().imported,
                Some(crate::persist::model::book_key(Some(Path::new(
                    "home-book"
                )))),
                "the real book stays the remembered one"
            );
            assert_eq!(persisted_route(&app), "/transactions");
            // The demo's providers are its own: it starts without the real book's model, and
            // a model chosen in the demo is never remembered.
            assert_eq!(app.assistant.selection, None, "{exit:?}");
            assert_eq!(app.assistant.selection_row, None, "{exit:?}");
            app.assistant.selection = Some(("codex".into(), "default".into()));
            assert_eq!(
                persisted_selection(&app),
                Some((
                    "codex-cli".into(),
                    "gpt-6.2-sol".into(),
                    Some(home_row.clone())
                )),
                "the real choice is remembered with its row"
            );
            let demo_pid = app.daemon.pid();

            match exit {
                Exit::Leave => leave(&mut app),
                Exit::ResetWelcome => crate::onboarding::reset_welcome(&mut app),
                Exit::OpenOtherBooks => crate::onboarding::reset_local_session(&mut app),
                Exit::SelectProject => crate::shell::books::select_project(&mut app, "other-set"),
            }
            // Something set up right away (Welcome's "Create new books") waits for the restored
            // daemon: it never reaches the copy.
            if matches!(exit, Exit::ResetWelcome | Exit::OpenOtherBooks) {
                assert!(crate::onboarding::shows(&app));
                app.send(
                    "ui.onboarding.complete",
                    serde_json::json!({"workspace": "Mine"}),
                    "onboarding.complete",
                );
            }
            app.settle(Duration::from_secs(20));

            assert!(
                app.demo.active.is_none() && app.demo.saved.is_none() && !app.demo.busy(),
                "{exit:?}"
            );
            assert!(
                app.daemon.launch.env.is_empty(),
                "{exit:?}: the user's own preference files"
            );
            assert!(app.launch.env.is_empty());
            assert_eq!(
                app.daemon.data_root(),
                Some(Path::new("home-book")),
                "{exit:?}"
            );
            assert!(
                session.state_root.exists(),
                "{exit:?}: the copy stays for the next demo to carry its providers from"
            );
            let _ = std::fs::remove_dir_all(&session.state_root);
            assert_eq!(
                app.assistant.selection, home_model,
                "{exit:?}: the real model is back"
            );
            // With the row it was made on, so the real book's rows judge it as itself.
            assert_eq!(
                app.assistant.selection_row.as_ref(),
                Some(&home_row),
                "{exit:?}"
            );
            assert_ne!(app.daemon.pid(), demo_pid);
            match exit {
                Exit::Leave => {
                    let home = app.onboarding.identity.as_ref().unwrap();
                    assert!(home.is_encrypted());
                    assert!(home.name.is_empty() && home.workspace.is_empty());
                    assert_eq!(
                        home.imported,
                        Some(crate::persist::model::book_key(app.daemon.data_root()))
                    );
                    assert_eq!(app.route.path(), "/transactions");
                }
                Exit::ResetWelcome | Exit::OpenOtherBooks => {
                    assert!(crate::onboarding::shows(&app));
                    let pid = pid_of(&app, "ui.onboarding.complete");
                    assert!(
                        pid.is_some() && pid.map(|p| p as u32) == app.daemon.pid(),
                        "{exit:?}: the new book went to the user's daemon"
                    );
                }
                Exit::SelectProject => {
                    // The book set was asked for once the user's daemon served (its answer then
                    // started a new session, which drops the cached reads).
                    assert!(app.timings.iter().any(|(k, _)| k == "ui.projects.select"));
                    assert!(app.pending.is_empty());
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn changing_example_keeps_both_copies_and_the_way_home() {
        let mut app = stub_app();
        let first = copy("business");
        let mut other = copy("private");
        other.example = Example::Private;
        open(&mut app, first.clone(), None);
        app.settle(Duration::from_secs(20));
        open(&mut app, other.clone(), None);
        app.settle(Duration::from_secs(20));
        assert_eq!(
            app.onboarding.identity.as_ref().unwrap().name,
            "Demo Private"
        );
        assert!(first.state_root.exists());
        leave(&mut app);
        app.settle(Duration::from_secs(20));
        assert_eq!(app.daemon.data_root(), Some(Path::new("home-book")));
        assert!(other.state_root.exists());
        remove_copy(&first.state_root);
        remove_copy(&other.state_root);
    }

    #[cfg(unix)]
    #[test]
    fn a_reset_keeps_the_way_back_and_removes_the_old_copy() {
        // `projects demo` already carried the old copy's providers into the new one.
        let mut app = stub_app();
        let first = copy("reset-a");
        open(&mut app, first.clone(), None);
        app.settle(Duration::from_secs(20));
        let second = copy("reset-b");
        let pending = second.state_root.join(PENDING_RESET);
        std::fs::write(&pending, []).unwrap();
        open(&mut app, second.clone(), None);
        assert!(pending.is_file());
        app.settle(Duration::from_secs(20));
        assert_eq!(app.demo.active.as_ref(), Some(&second));
        assert!(!pending.exists());
        assert!(!first.state_root.exists());
        assert_eq!(
            persisted_book(&app).unwrap().resume().imported,
            Some(crate::persist::model::book_key(Some(Path::new(
                "home-book"
            ))))
        );
        leave(&mut app);
        app.settle(Duration::from_secs(20));
        assert_eq!(app.daemon.data_root(), Some(Path::new("home-book")));
        assert!(
            second.state_root.exists(),
            "Leave keeps the newest copy for the next demo's providers"
        );
        let _ = std::fs::remove_dir_all(&second.state_root);
    }
}
