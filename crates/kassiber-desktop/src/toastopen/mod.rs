//! "Open" and "Show in Finder / Explorer / folder" for a file an export just wrote: the text
//! actions on its confirmation toast (`App::toast_with`) and on inline "saved" cards.
//!
//! Owner request over the web (which only offers Open on the Reports status strip): every
//! save confirmation can open the file with the system's default app or reveal it in the file
//! manager. Rules:
//! - An action only targets the path the export flow itself just wrote: [`Saved::new`] records
//!   its canonical path then, and a press re-checks that the same file is still there (and, for
//!   files in the book's managed export folder, `reports::report::managed`). An unknown or
//!   missing path gives no actions rather than broken ones.
//! - "Open" is offered only for document types Kassiber exports (never a backup, an unknown
//!   extension or anything executable); reveal works for any saved file.
//! - Commands run without a shell, each path a separate argv item. They are local, not network
//!   egress (the Linux reveal asks the session bus's file manager, `org.freedesktop.FileManager1`).
//! - Headless tooling (scenes, scripts, the click-through, tests) never spawns anything: the
//!   intended argv is recorded ([`recorded`]) and printed to stderr instead.
//! - A command that fails (no default app, no file manager) shows an error toast.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{El, Tx, row};

use crate::app::{App, ToastTone};
use crate::i18n::{Lang, t, t_in, tr, tr_in};
use crate::persist::file::Os;
use crate::theme::Tk;

/// How long a toast with actions stays (a plain toast stays 6 s), and how long it stays once
/// the pointer or keyboard focus leaves it.
pub const ACTION_LIFE: f64 = 10.0;
pub const HOLD_AFTER: f64 = 4.0;

/// One action on a toast or a saved card: a text control with a visible label and an
/// accessible name.
#[derive(Clone)]
pub struct ToastAction {
    /// `open` / `reveal` / `code`: part of the element key.
    pub id: &'static str,
    pub label: String,
    /// The accessible name (names the file, so two toasts' actions stay distinct).
    pub name: String,
    pub run: Rc<dyn Fn(&mut App)>,
    pub look: ActionLook,
}

/// How a toast action is drawn. Text is the default; a button suits an action the toast exists
/// for (`star`'s "Star on GitHub").
#[derive(Clone, Copy, Default)]
pub enum ActionLook {
    #[default]
    Link,
    /// The filled primary button (`Xs`), with an optional leading icon.
    Primary(Option<&'static rune::Icon>),
}

impl ActionLook {
    pub fn is_button(self) -> bool {
        !matches!(self, ActionLook::Link)
    }
}

impl std::fmt::Debug for ToastAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToastAction")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("name", &self.name)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    Reveal,
}

/// A file (or export bundle folder) an export just wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    /// Canonical at the time of the write.
    pub path: PathBuf,
    pub dir: bool,
    /// Sits in the book's managed `exports/reports` folder (re-validated on press).
    pub managed: bool,
}

/// Extensions "Open" hands to the default app: the documents Kassiber's exports write, and the
/// images of their check codes.
const OPENABLE: &[&str] = &[
    "pdf", "png", "xlsx", "csv", "tsv", "json", "jsonl", "md", "txt", "log", "zip",
];

impl Saved {
    /// The just-written `path`, or `None` when it is unknown, relative or gone.
    pub fn new(path: &str, managed: bool) -> Option<Saved> {
        let p = Path::new(path.trim());
        if path.trim().is_empty() || !p.is_absolute() {
            return None;
        }
        let path = std::fs::canonicalize(p).ok()?;
        let meta = path.metadata().ok()?;
        (meta.is_file() || meta.is_dir()).then(|| Saved {
            dir: meta.is_dir(),
            path,
            managed,
        })
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Open is for exported documents and bundle folders, never anything else.
    pub fn openable(&self) -> bool {
        self.dir
            || self
                .path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| OPENABLE.contains(&e.to_ascii_lowercase().as_str()))
    }

    /// Still the same file: present, same kind, same canonical path; a managed one still
    /// passes the managed-export checks.
    fn check(&self, app: &App) -> Result<PathBuf, String> {
        let now = if self.managed {
            crate::reports::report::managed(app, &self.path)?
        } else {
            std::fs::canonicalize(&self.path).map_err(|e| {
                format!("{} {e}", t("chrome:notifications.action.savedFileNotFound"))
            })?
        };
        if now != self.path || now.is_dir() != self.dir {
            return Err(t("chrome:notifications.action.savedFileChanged"));
        }
        Ok(now)
    }
}

/// The reveal action's label: macOS Finder, Windows Explorer, a folder elsewhere.
pub fn reveal_label(os: Os) -> String {
    t(match os {
        Os::Macos => "chrome:notifications.action.showInFinder",
        Os::Windows => "chrome:notifications.action.showInExplorer",
        Os::Linux => "chrome:notifications.action.showInFolder",
    })
}

fn reveal_name(os: Os, file: &str) -> String {
    let key = match os {
        Os::Macos => "chrome:notifications.action.showInFinderLabel",
        Os::Windows => "chrome:notifications.action.showInExplorerLabel",
        Os::Linux => "chrome:notifications.action.showInFolderLabel",
    };
    tr(key, &[("name", file)])
}

/// Up to two actions for a just-saved file: Open (documents only) and the reveal.
pub fn actions(saved: Option<Saved>) -> Vec<ToastAction> {
    let Some(s) = saved else { return vec![] };
    let file = s.name();
    let os = Os::current();
    let mut out = vec![];
    if s.openable() {
        let target = s.clone();
        out.push(ToastAction {
            id: "open",
            label: t("common:actions.open"),
            name: tr(
                "chrome:notifications.action.openFileLabel",
                &[("name", &file)],
            ),
            run: Rc::new(move |a: &mut App| run(a, &target, Act::Open)),
            look: ActionLook::Link,
        });
    }
    let target = s;
    out.push(ToastAction {
        id: "reveal",
        label: reveal_label(os),
        name: reveal_name(os, &file),
        run: Rc::new(move |a: &mut App| run(a, &target, Act::Reveal)),
        look: ActionLook::Link,
    });
    out
}

/// Opens the check code saved beside an export, while one belongs to its contents.
pub fn code_action(saved: &Saved) -> Option<ToastAction> {
    let code = crate::verify_qr::beside(&saved.path)?;
    let target = Saved::new(&code.to_string_lossy(), false)?;
    Some(ToastAction {
        id: "code",
        label: t("chrome:notifications.action.openVerifyQr"),
        name: tr(
            "chrome:notifications.action.openVerifyQrLabel",
            &[("name", &saved.name())],
        ),
        run: Rc::new(move |a: &mut App| run(a, &target, Act::Open)),
        look: ActionLook::Link,
    })
}

/// [`actions`] for a path string, and its check code: `managed` marks a file in the book's
/// managed export folder.
pub fn for_path(path: &str, managed: bool) -> Vec<ToastAction> {
    let saved = Saved::new(path, managed);
    let code = saved.as_ref().and_then(code_action);
    actions(saved).into_iter().chain(code).collect()
}

/// What to pass on: a report PDF carries its own check page (`check_page`), any other export
/// needs the check code saved beside it. None while no code belongs to the file.
pub fn share_note(actions: &[ToastAction], path: &str, check_page: bool) -> Option<String> {
    actions.iter().any(|a| a.id == "code").then(|| {
        t(
            if check_page && path.to_ascii_lowercase().ends_with(".pdf") {
                "chrome:notifications.feedback.sharePdf"
            } else {
                "chrome:notifications.feedback.sharePair"
            },
        )
    })
}

/// The success toast for a saved file, with its actions (none when the path is unknown).
pub fn saved_toast(
    app: &mut App,
    tone: ToastTone,
    title: &str,
    body: Option<String>,
    key: Option<&'static str>,
    path: &str,
    managed: bool,
) {
    let acts = for_path(path, managed);
    let own = key == Some("report-export");
    let body = [body, share_note(&acts, path, own)]
        .into_iter()
        .flatten()
        .reduce(|body, note| format!("{body}\n{note}"));
    app.toast_with(tone, title, body, key, acts);
}

/// "File saved" + the file name, for exports the web confirms with nothing (logs, the support
/// bundle, a chat transcript).
pub fn file_saved(app: &mut App, path: &Path, key: &'static str) {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    saved_toast(
        app,
        ToastTone::Success,
        &t("chrome:notifications.result.fileSaved.title"),
        Some(file).filter(|f| !f.is_empty()),
        Some(key),
        &path.to_string_lossy(),
        false,
    );
}

/// The Open of a managed report export (Reports' status strip, the exit-tax card,
/// `handleOpenExport`): through the managed-export checks, then the same runner.
pub fn open_managed(app: &mut App, path: &str) {
    match crate::reports::report::managed(app, Path::new(path)) {
        Ok(p) => open_managed_path(app, p),
        Err(e) => app.toast(
            ToastTone::Error,
            &t("chrome:notifications.feedback.reportOpenFailed"),
            Some(e),
            Some("report-open"),
        ),
    }
}

pub(crate) fn open_managed_path(app: &mut App, path: PathBuf) {
    run(
        app,
        &Saved {
            dir: path.is_dir(),
            path,
            managed: true,
        },
        Act::Open,
    );
}

pub(crate) fn managed_action(app: &mut App, path: PathBuf, act: Act) {
    let dir = path.is_dir();
    dispatch(
        app,
        &Saved {
            path,
            dir,
            managed: true,
        },
        act,
        false,
    );
}

// ---- The commands -------------------------------------------------------------------------

/// One program and its argv (no shell). `check` = a non-zero exit means it failed (Windows
/// Explorer exits 1 even when it worked, so it is not checked there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub program: &'static str,
    pub args: Vec<OsString>,
    pub check: bool,
}

impl Cmd {
    fn new(program: &'static str, args: Vec<OsString>, check: bool) -> Cmd {
        Cmd {
            program,
            args,
            check,
        }
    }
    /// The argv as text, for the tooling record and tests.
    pub fn argv(&self) -> Vec<String> {
        std::iter::once(self.program.to_owned())
            .chain(self.args.iter().map(|a| a.to_string_lossy().into_owned()))
            .collect()
    }
}

/// The commands for `act` on `path`, the first first; each next one is the fallback when the
/// one before it failed.
pub fn commands(os: Os, act: Act, path: &Path, dir: bool) -> Vec<Cmd> {
    let p = || path.as_os_str().to_owned();
    match (os, act) {
        (Os::Macos, Act::Open) => vec![Cmd::new("open", vec![p()], true)],
        (Os::Macos, Act::Reveal) => vec![Cmd::new("open", vec!["-R".into(), p()], true)],
        (Os::Windows, Act::Open) => vec![Cmd::new("explorer", vec![p()], false)],
        (Os::Windows, Act::Reveal) => {
            vec![Cmd::new("explorer", vec!["/select,".into(), p()], false)]
        }
        (Os::Linux, Act::Open) => vec![Cmd::new("xdg-open", vec![p()], true)],
        (Os::Linux, Act::Reveal) => {
            let parent = if dir {
                path.parent().unwrap_or(path)
            } else {
                path.parent().unwrap_or(Path::new("/"))
            };
            vec![
                Cmd::new(
                    "dbus-send",
                    vec![
                        "--session".into(),
                        "--print-reply".into(),
                        "--reply-timeout=3000".into(),
                        "--dest=org.freedesktop.FileManager1".into(),
                        "--type=method_call".into(),
                        "/org/freedesktop/FileManager1".into(),
                        "org.freedesktop.FileManager1.ShowItems".into(),
                        format!("array:string:{}", file_uri(path)).into(),
                        "string:".into(),
                    ],
                    true,
                ),
                Cmd::new("xdg-open", vec![parent.as_os_str().to_owned()], true),
            ]
        }
    }
}

/// `file://` + the percent-encoded path. Commas are encoded too: dbus-send splits array items
/// on them.
pub fn file_uri(path: &Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().replace('\\', "/").into_bytes();
    let mut out = String::from("file://");
    for b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

static RECORDED: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());

/// The argv tooling runs would have spawned, oldest first.
#[allow(dead_code)] // tests and scenes
pub fn recorded() -> Vec<Vec<String>> {
    RECORDED.lock().map(|v| v.clone()).unwrap_or_default()
}

/// The outcome of a finished command chain: the error toast's title and message.
type Failure = (String, String);

thread_local! {
    static CHANNEL: (Sender<Failure>, Receiver<Failure>) = channel();
    static RUNNING: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn external(app: &mut App, saved: &Saved) {
    dispatch(app, saved, Act::Open, false)
}
fn run(app: &mut App, saved: &Saved, act: Act) {
    dispatch(app, saved, act, true)
}
fn dispatch(app: &mut App, saved: &Saved, act: Act, preview: bool) {
    let failed_title = match act {
        Act::Open if saved.managed => t("chrome:notifications.feedback.reportOpenFailed"),
        Act::Open => t("chrome:notifications.feedback.fileOpenFailed"),
        Act::Reveal => t("chrome:notifications.feedback.fileRevealFailed"),
    };
    if act == Act::Open && !saved.openable() {
        app.toast(
            ToastTone::Error,
            &failed_title,
            Some(t("chrome:notifications.action.fileTypeNotOpened")),
            Some("file-open"),
        );
        return;
    }
    let path = match saved.check(app) {
        Ok(p) => p,
        Err(e) => return app.toast(ToastTone::Error, &failed_title, Some(e), Some("file-open")),
    };
    if preview
        && act == Act::Open
        && app.shell.settings_open
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(crate::assistant::previewable)
    {
        app.toast(
            ToastTone::Error,
            &failed_title,
            Some(t("chrome:notifications.action.closeSettingsToPreview")),
            Some("file-open"),
        );
        return;
    }
    if preview
        && act == Act::Open
        && (saved.managed || !saved.dir)
        && crate::reports::viewer::document::open(app, path.clone(), Some(saved.clone()))
    {
        return;
    }
    let cmds = commands(Os::current(), act, &path, saved.dir);
    if crate::persist::file::tooling_run() {
        let argv = cmds[0].argv();
        if !cfg!(test) {
            eprintln!("toastopen: not spawned in a tooling run: {argv:?}");
        }
        if let Ok(mut v) = RECORDED.lock() {
            v.push(argv);
        }
        return;
    }
    let tx = CHANNEL.with(|(s, _)| s.clone());
    RUNNING.with(|n| n.set(n.get() + 1));
    // The UI language is per thread: the command thread is told which one to answer in.
    let lang = crate::i18n::lang();
    std::thread::spawn(move || {
        if let Err(message) = run_chain(&cmds, lang) {
            let _ = tx.send((failed_title, message));
        } else {
            let _ = tx.send((String::new(), String::new()));
        }
    });
}

/// Runs each command until one works; the last failure's message otherwise (in `lang`).
fn run_chain(cmds: &[Cmd], lang: Lang) -> Result<(), String> {
    let mut last = t_in("chrome:notifications.action.noCommandOpened", lang);
    for c in cmds {
        let out = std::process::Command::new(c.program)
            .args(&c.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output();
        match out {
            Ok(o) if o.status.success() || !c.check => return Ok(()),
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                let line = err
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect::<String>();
                last = if line.is_empty() {
                    exit_message(c.program, &o.status, lang)
                } else {
                    line
                };
            }
            Err(e) => {
                let err = e.to_string();
                last = tr_in(
                    "chrome:notifications.action.commandStartFailed",
                    lang,
                    &[("program", c.program), ("error", &err)],
                );
            }
        }
    }
    Err(last)
}

/// `exit status: 1` / `Exit-Status 1`, with the sentence's full stop.
fn exit_message(program: &str, status: &std::process::ExitStatus, lang: Lang) -> String {
    match status.code() {
        Some(c) => {
            let code = c.to_string();
            tr_in(
                "chrome:notifications.action.commandExitedStatus",
                lang,
                &[("program", program), ("code", &code)],
            )
        }
        None => tr_in(
            "chrome:notifications.action.commandExitedSignal",
            lang,
            &[("program", program)],
        ),
    }
}

/// Every frame, before toasts expire: holds a toast the pointer or keyboard focus is on, and
/// turns a failed command into its error toast.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    let focused = tx.focused().map(str::to_owned);
    let clock = app.clock;
    for toast in &mut app.toasts {
        let id = toast.id;
        let focus_in = focused
            .as_deref()
            .is_some_and(|k| k.starts_with("sh-toast") && k.ends_with(&format!("-{id}")));
        if (toast.hovered || focus_in) && toast.until < clock + HOLD_AFTER {
            toast.until = clock + HOLD_AFTER;
        }
    }
    let done: Vec<Failure> = CHANNEL.with(|(_, r)| r.try_iter().collect());
    for (title, message) in done {
        RUNNING.with(|n| n.set(n.get().saturating_sub(1)));
        if !title.is_empty() {
            app.toast(ToastTone::Error, &title, Some(message), Some("file-open"));
            changed = true;
        }
    }
    if RUNNING.with(|n| n.get()) > 0 {
        tx.wake_after(std::time::Duration::from_millis(200));
    }
    changed
}

// ---- The view -----------------------------------------------------------------------------

/// The element key of a toast's action (`…-{id}` so focus inside it holds the toast).
pub fn toast_key(action: &ToastAction, toast_id: u64) -> String {
    format!("sh-toast-{}-{toast_id}", action.id)
}

/// The actions, on one line where they fit: shared `Link` buttons, or a primary button for an [`ActionLook`]
/// that asks for one.
pub fn links(tk: &Tk, actions: &[ToastAction], key: impl Fn(&ToastAction) -> String) -> El {
    let mut r = row().flex_wrap().gap(tk.r(0.75)).center_y();
    for a in actions.iter().take(3) {
        let run = a.run.clone();
        let (variant, icon) = match a.look {
            ActionLook::Link => (crate::ui::button::Variant::Link, None),
            ActionLook::Primary(icon) => (crate::ui::button::Variant::Default, icon),
        };
        let mut b = crate::ui::button::button(
            tk,
            key(a),
            variant,
            crate::ui::button::Size::Xs,
            icon,
            &a.label,
            true,
        )
        .label(a.name.clone())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| run(s));
        // A name that says more than the label (where a button leads) is its tooltip.
        if variant != crate::ui::button::Variant::Link && a.name != a.label {
            b = b.help(a.name.clone());
        }
        r = r.child(b);
    }
    r
}

/// Outlined actions for a saved report, with the same targets as the toast.
pub fn buttons(tk: &Tk, items: &[ToastAction], prefix: &str, open_width: Option<f32>) -> El {
    use crate::icons as I;
    use crate::ui::button::{Size, Variant, button};
    let mut actions = row().justify_end().flex_wrap().gap(tk.r(0.5));
    for action in items {
        let run = action.run.clone();
        let icon = match action.id {
            "open" => &I::EXTERNAL_LINK,
            "code" => &I::SCAN_LINE,
            _ => &I::FOLDER_OPEN,
        };
        let mut control = button(
            tk,
            format!("{prefix}-{}", action.id),
            Variant::Outline,
            Size::Sm,
            Some(icon),
            &action.label,
            true,
        )
        .label(action.name.clone())
        .on_press(move |a: &mut App| run(a));
        if action.id == "open"
            && let Some(width) = open_width
        {
            control = control.min_w(width);
        }
        actions = actions.child(control);
    }
    actions
}

// ---- Scenes ---------------------------------------------------------------------------------

/// A file written for the scenes (in the temp folder; never opened: scenes are tooling runs).
fn scene_file() -> String {
    let dir = std::env::temp_dir().join("kassiber-toastopen-scene");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("kassiber-report-20261116-112725.pdf");
    if !p.exists() {
        let _ = std::fs::write(&p, b"%PDF-1.4\n%scene\n");
    }
    p.to_string_lossy().into_owned()
}

fn scene_saved(a: &mut App) {
    let path = scene_file();
    let title = t("chrome:notifications.result.reportExported.title");
    saved_toast(
        a,
        ToastTone::Success,
        &title,
        Some("kassiber-report-20261116-112725.pdf".into()),
        Some("report-export"),
        &path,
        false,
    );
}

pub const SCENES: &[crate::app::Scene] = &[
    ("toastopen-saved", scene_saved),
    ("toastopen-saved-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        crate::i18n::set_lang(crate::i18n::Lang::De);
        scene_saved(a);
    }),
    ("toastopen-saved-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_saved(a);
    }),
    // The platform did not report where the file went: the toast has no actions.
    ("toastopen-no-path", |a| {
        let title = t("chrome:notifications.result.reportExported.title");
        saved_toast(
            a,
            ToastTone::Success,
            &title,
            Some("kassiber-report-20261116-112725.pdf".into()),
            Some("report-export"),
            "",
            false,
        );
    }),
    // A reveal pressed in a tooling run: nothing spawns; the toast stays.
    ("toastopen-pressed", |a| {
        scene_saved(a);
        if let Some(act) = a.toasts.last().and_then(|t| t.actions.last()).cloned() {
            (act.run)(a);
        }
    }),
    // Every toast form side by side, over the demo book, for one look at their consistency.
    ("toast-gallery", gallery_tones),
    ("toast-gallery-forms", gallery_forms),
    ("toast-gallery-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        crate::i18n::set_lang(crate::i18n::Lang::De);
        gallery_forms(a);
    }),
    ("toast-gallery-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        gallery_forms(a);
    }),
];

/// The four tones: a title alone and titles with a body.
fn gallery_tones(a: &mut App) {
    crate::star::backdrop(a);
    a.toasts.clear();
    a.toast(
        ToastTone::Info,
        &t("chrome:demo.opened"),
        None,
        Some("g-info"),
    );
    a.toast(
        ToastTone::Success,
        &t("review:activity.revert.title"),
        Some(t("review:activity.revert.body")),
        Some("g-ok"),
    );
    a.toast(
        ToastTone::Warning,
        &t("settings:marketData.openLinkErrorTitle"),
        Some(t("settings:marketData.openLinkErrorBody")),
        Some("g-warn"),
    );
    a.toast(
        ToastTone::Error,
        &t("transactions:dashboard.export.failed"),
        Some(t("settings:marketData.openLinkErrorBody")),
        Some("g-err"),
    );
    hold(a);
}

/// The forms: a repeat (×3), text actions (a saved file), a button that stays (`star`), and
/// the transfers page's note with its undo (drawn in the same stack).
fn gallery_forms(a: &mut App) {
    crate::star::backdrop(a);
    a.navigate(crate::custody::route::TOOLS);
    crate::custody::page::inject_note(a, false);
    a.toasts.clear();
    for _ in 0..3 {
        a.toast(
            ToastTone::Error,
            &t("transactions:dashboard.export.failed"),
            None,
            Some("g-err"),
        );
    }
    scene_saved(a);
    crate::star::show(a);
    hold(a);
}

/// A snapshot is one frame: nothing should time out of it.
fn hold(a: &mut App) {
    for x in &mut a.toasts {
        x.until = f64::INFINITY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_share_note_follows_the_file_and_its_code() {
        let action = |id| ToastAction {
            id,
            label: String::new(),
            name: String::new(),
            run: Rc::new(|_| {}),
            look: ActionLook::Link,
        };
        let with_code = [action("open"), action("code")];
        let one = Some(t("chrome:notifications.feedback.sharePdf"));
        let two = Some(t("chrome:notifications.feedback.sharePair"));
        assert_eq!(share_note(&with_code, "/x/Exit.PDF", true), one);
        assert_eq!(share_note(&with_code, "/x/exit.xlsx", true), two);
        // A confirmation has no check page, so its PDF needs the code beside it.
        assert_eq!(share_note(&with_code, "/x/payment.pdf", false), two);
        assert_eq!(share_note(&[action("open")], "/x/exit.pdf", true), None);
    }

    #[test]
    fn macos_commands() {
        let p = Path::new("/Users/me/Exports/a b,c.pdf");
        assert_eq!(
            commands(Os::Macos, Act::Open, p, false)
                .iter()
                .map(Cmd::argv)
                .collect::<Vec<_>>(),
            vec![s(&["open", "/Users/me/Exports/a b,c.pdf"])]
        );
        assert_eq!(
            commands(Os::Macos, Act::Reveal, p, false)
                .iter()
                .map(Cmd::argv)
                .collect::<Vec<_>>(),
            vec![s(&["open", "-R", "/Users/me/Exports/a b,c.pdf"])]
        );
        assert!(commands(Os::Macos, Act::Reveal, p, false)[0].check);
    }

    #[test]
    fn windows_commands_pass_the_path_alone() {
        let p = Path::new(r"C:\Users\me\My Exports\report.pdf");
        let open = commands(Os::Windows, Act::Open, p, false);
        assert_eq!(
            open[0].argv(),
            s(&["explorer", r"C:\Users\me\My Exports\report.pdf"])
        );
        let reveal = commands(Os::Windows, Act::Reveal, p, false);
        assert_eq!(reveal.len(), 1);
        assert_eq!(
            reveal[0].argv(),
            s(&["explorer", "/select,", r"C:\Users\me\My Exports\report.pdf"])
        );
        // Explorer's exit code means nothing.
        assert!(!reveal[0].check && !open[0].check);
    }

    #[test]
    fn linux_reveal_asks_the_file_manager_then_opens_the_folder() {
        let p = Path::new("/home/me/out/a b,c.pdf");
        assert_eq!(
            commands(Os::Linux, Act::Open, p, false)[0].argv(),
            s(&["xdg-open", "/home/me/out/a b,c.pdf"])
        );
        let r = commands(Os::Linux, Act::Reveal, p, false);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].program, "dbus-send");
        assert!(
            r[0].argv()
                .contains(&"array:string:file:///home/me/out/a%20b%2Cc.pdf".to_owned())
        );
        assert_eq!(r[0].argv().last().map(String::as_str), Some("string:"));
        assert_eq!(r[1].argv(), s(&["xdg-open", "/home/me/out"]));
        // A bundle folder opens its parent too.
        assert_eq!(
            commands(
                Os::Linux,
                Act::Reveal,
                Path::new("/home/me/out/kassiber-audit-package-2025"),
                true
            )[1]
            .argv(),
            s(&["xdg-open", "/home/me/out"])
        );
    }

    #[test]
    fn file_uris_encode_everything_but_unreserved() {
        assert_eq!(
            file_uri(Path::new("/tmp/ä #1.pdf")),
            "file:///tmp/%C3%A4%20%231.pdf"
        );
    }

    fn temp(name: &str, body: &[u8]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kassiber-toastopen-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn unknown_paths_get_no_actions() {
        assert!(for_path("", false).is_empty());
        assert!(for_path("relative/report.pdf", false).is_empty());
        assert!(for_path("/definitely/not/here/report.pdf", false).is_empty());
    }

    #[test]
    fn open_only_for_exported_documents() {
        let pdf = temp("r.pdf", b"x");
        let acts = for_path(&pdf.to_string_lossy(), false);
        assert_eq!(
            acts.iter().map(|a| a.id).collect::<Vec<_>>(),
            vec!["open", "reveal"]
        );
        let backup = temp("backup.kassiber", b"x");
        assert_eq!(
            for_path(&backup.to_string_lossy(), false)
                .iter()
                .map(|a| a.id)
                .collect::<Vec<_>>(),
            vec!["reveal"]
        );
        std::fs::write(pdf.with_file_name("r.pdf.verify-qr.png"), b"code").unwrap();
        let ids = |path: &Path| -> Vec<&'static str> {
            let actions = for_path(&path.to_string_lossy(), false);
            actions.iter().map(|a| a.id).collect()
        };
        assert_eq!(ids(&pdf), ["open", "reveal", "code"]);
        let script = temp("x.command", b"x");
        assert!(
            !Saved::new(&script.to_string_lossy(), false)
                .unwrap()
                .openable()
        );
    }

    #[test]
    fn opening_a_saved_document_in_settings_explains_how_to_preview_it() {
        let pdf = temp("blocked-preview.pdf", b"x");
        let mut app = App::new();
        app.shell.settings_open = true;
        let acts = for_path(&pdf.to_string_lossy(), false);
        (acts[0].run)(&mut app);
        assert!(app.reports.document.is_none());
        assert_eq!(
            app.toasts.last().unwrap().body,
            Some(t("chrome:notifications.action.closeSettingsToPreview"))
        );
    }

    #[test]
    fn a_replaced_file_is_refused() {
        let pdf = temp("gone.pdf", b"x");
        let mut app = App::new();
        let acts = for_path(&pdf.to_string_lossy(), false);
        std::fs::remove_file(&pdf).unwrap();
        (acts[0].run)(&mut app);
        // The record is shared with tests running in parallel: look for this file only.
        let name = pdf.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            !recorded()
                .iter()
                .any(|v| v.iter().any(|a| a.ends_with(&name)))
        );
        assert!(app.toasts.iter().any(|t| t.tone == ToastTone::Error));
    }
}
