//! Verify download: Sparrow's Tools › Verify Download for Kassiber's own releases. The user
//! picks (or drops) the file they downloaded; the bundled CLI checks it with
//! `kassiber --format json verify-download <file>`, which trusts only the release keys built into
//! this app and finds the signed manifest next to the file or keeps the one the last update
//! check verified (`kassiber_release::signed`). Nothing leaves the machine.
//!
//! Install is Sparrow's "Ready to install" link: for this platform's installer, as the signed
//! manifest names it, the user confirms that Kassiber closes, the file is checked once more
//! (so a file swapped after the first check is not opened), the system opens the installer and
//! Kassiber quits. Any other verified file only offers its folder.

mod handoff;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use rune::{Color, El, Tx, col, el, row, text};
use serde::Deserialize;

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{ic, outline_button, primary_button};

/// Hashing a large installer from a slow disk can take a while.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(120);

/// What the check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Verified(Verified),
    /// A refusal: the CLI's error code (mapped to text in the UI language) and its English
    /// message for codes this app has no text for.
    Refused {
        code: String,
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Verified {
    /// The release file the manifest names.
    pub artifact: String,
    /// The name the file has on disk (a browser may have renamed it).
    pub file: String,
    pub sha256: String,
    pub version: String,
    pub signer_fingerprint: String,
    #[serde(default)]
    pub built_in_key: bool,
    /// `files` (beside the download) or `update_check`.
    pub manifest_source: String,
    /// Newer than the running build: only then may Install open it (never a downgrade).
    #[serde(default)]
    pub newer_than_running: bool,
}

/// Install is offered for this platform's installer of a newer release only.
fn can_install(v: &Verified) -> bool {
    v.built_in_key
        && !v.signer_fingerprint.is_empty()
        && installable(&v.artifact)
        && v.newer_than_running
}

#[derive(Deserialize)]
struct Envelope {
    kind: String,
    data: Option<Verification>,
    error: Option<EnvelopeError>,
}

#[derive(Deserialize)]
struct Verification {
    verified: bool,
    #[serde(flatten)]
    result: Verified,
}

#[derive(Deserialize)]
struct EnvelopeError {
    code: String,
    #[serde(default)]
    message: String,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// The file being checked or last checked.
    pub file: Option<PathBuf>,
    pub job: Option<Receiver<(Outcome, Option<handoff::Installer>)>>,
    pub outcome: Option<Outcome>,
    /// A file is dragged over the drop area.
    pub drop_hover: bool,
    /// Install was pressed: the dialog asks to close Kassiber.
    pub confirm_install: bool,
    /// The second check before the installer opens, with the SHA-256 the first one found.
    pub installing: Option<Verified>,
    /// Linux: the installer was handed to the system and Kassiber stays open.
    pub installer_opened: bool,
    pub opening: Option<Receiver<bool>>,
    pub open_failed: bool,
    /// "Check it yourself": the commands for this system, without Kassiber's checker.
    pub manual: Option<Os>,
    /// The manual view's last copy button and until when it shows its check.
    pub copied: Option<(String, f64)>,
}

/// The system the manual commands are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Macos,
    Windows,
    Linux,
}

impl Os {
    fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// The reviewed policy the CLI trusts too (`kassiber_release::signers`), for the allowed-signers
/// lines the manual check writes; the user compares fingerprints with independent publications.
const SIGNING_POLICY: &str = include_str!("../../../../packaging/release/signing-policy.json");

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Signer {
    /// `<key type> <base64>`, and maybe a comment.
    pub public_key: String,
    pub fingerprint: String,
    /// Set once the key is retired.
    last_version: Option<String>,
}

impl Signer {
    /// The key type as `ssh-keygen -Y verify` names it.
    fn kind(&self) -> &'static str {
        if self.public_key.starts_with("sk-") {
            "ED25519-SK"
        } else {
            "ED25519"
        }
    }
}

pub fn signers() -> Vec<Signer> {
    #[derive(Deserialize)]
    struct Policy {
        signers: Vec<Signer>,
    }
    serde_json::from_str::<Policy>(SIGNING_POLICY)
        .expect("the reviewed signing policy")
        .signers
}

/// The keys the manual check names: the one that signed the file just checked, or every active
/// key while none has been.
fn manual_signers(all: Vec<Signer>, signed_by: Option<&str>) -> Vec<Signer> {
    if let Some(signer) = all.iter().find(|s| signed_by == Some(&s.fingerprint)) {
        return vec![signer.clone()];
    }
    all.into_iter()
        .filter(|s| s.last_version.is_none())
        .collect()
}
const GUIDE_URL: &str = "https://github.com/bitcoinaustria/kassiber/blob/main/docs/reference/release-signing.md#user-verification";

/// One step of the manual check: its title, what to know, and the commands (with what a good
/// answer prints).
pub struct ManualStep {
    pub title: String,
    pub body: String,
    pub code: Option<String>,
    pub expect: Option<String>,
}

/// The manual check for `os`: save the manifest and its signature, check the signature with
/// OpenSSH, compare the key, check the file's hash. `version` and `file` fill the names in.
/// `saved` is the download's name on disk (a browser may have renamed it); Windows hashes that
/// file directly, the others need it under the manifest's name.
pub fn manual_steps(
    os: Os,
    version: &str,
    file: &str,
    saved: &str,
    signers: &[Signer],
) -> Vec<ManualStep> {
    // A PowerShell single-quoted literal: a quote inside is doubled.
    let ps = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let manifest = format!("kassiber-{version}-manifest.txt");
    let allowed: Vec<String> = signers
        .iter()
        .map(|signer| {
            let key: Vec<&str> = signer.public_key.split_whitespace().take(2).collect();
            format!(
                "'release@kassiber namespaces=\"kassiber-release\" {}'",
                key.join(" ")
            )
        })
        .collect();
    let fingerprints: Vec<&str> = signers.iter().map(|s| s.fingerprint.as_str()).collect();
    let (answer, key_body) = match signers {
        [only] => (
            format!("{} key {}", only.kind(), only.fingerprint),
            tr(
                "chrome:shell.verify.manual.keyBody",
                &[("fingerprint", &only.fingerprint)],
            ),
        ),
        _ => (
            "… key SHA256:…".into(),
            tr(
                "chrome:shell.verify.manual.keyBodyAnyOf",
                &[("fingerprints", &fingerprints.join(", "))],
            ),
        ),
    };
    let verify = format!(
        "ssh-keygen -Y verify -f allowed_signers -I release@kassiber -n kassiber-release -s {manifest}.sig < {manifest}"
    );
    let signature = match os {
        Os::Windows => format!(
            "[IO.File]::WriteAllText(\"$PWD\\allowed_signers\", {} + \"`n\")\ncmd /c \"{verify}\"",
            allowed.join(" + \"`n\" + ")
        ),
        // One line per key: `printf` repeats its format for every argument.
        _ => format!(
            "printf '%s\\n' {} > allowed_signers\n{verify}",
            allowed.join(" ")
        ),
    };
    let (hash, expect) = match os {
        Os::Macos => (
            format!("shasum -a 256 --check --ignore-missing {manifest}"),
            format!("{file}: OK"),
        ),
        Os::Linux => (
            format!("sha256sum --check --ignore-missing {manifest}"),
            format!("{file}: OK"),
        ),
        Os::Windows => (
            format!(
                "(Get-FileHash -Algorithm SHA256 {}).Hash.ToLower()\nSelect-String -SimpleMatch {} {manifest}",
                ps(saved),
                ps(file)
            ),
            t("chrome:shell.verify.manual.hashExpectWindows"),
        ),
    };
    vec![
        ManualStep {
            title: t("chrome:shell.verify.manual.saveTitle"),
            body: tr(
                "chrome:shell.verify.manual.saveBody",
                &[("manifest", &manifest)],
            ),
            code: None,
            expect: None,
        },
        ManualStep {
            title: t("chrome:shell.verify.manual.signatureTitle"),
            body: t(match os {
                Os::Windows => "chrome:shell.verify.manual.signatureBodyWindows",
                _ => "chrome:shell.verify.manual.signatureBody",
            }),
            code: Some(signature),
            expect: Some(format!(
                "Good \"kassiber-release\" signature for release@kassiber with {answer}"
            )),
        },
        ManualStep {
            title: t("chrome:shell.verify.manual.keyTitle"),
            body: key_body,
            code: None,
            expect: None,
        },
        ManualStep {
            title: t("chrome:shell.verify.manual.hashTitle"),
            // Windows hashes the file under the name it has on disk, so it needs no rename.
            body: tr(
                match os {
                    Os::Windows => "chrome:shell.verify.manual.hashBodyWindows",
                    _ => "chrome:shell.verify.manual.hashBody",
                },
                &[("file", file)],
            ),
            code: Some(hash),
            expect: Some(expect),
        },
    ]
}

/// The installers a release ships for the platform this build runs on, as the manifest names
/// them. A portable archive, the AppImage or another platform's file has no Install.
use kassiber_paths::desktop_package::installers;

/// Whether Kassiber quits after handing over the installer: a running app blocks the macOS and
/// Windows installers from replacing it; a Linux package manager does not need it closed.
const QUIT_FOR_INSTALL: bool = !cfg!(target_os = "linux");

/// This platform's Install wording, chosen in one place: the ready text, the confirm step's
/// title, body and button.
struct InstallWords {
    ready_body: &'static str,
    confirm_title: &'static str,
    confirm_body: &'static str,
    confirm: &'static str,
}

const INSTALL_WORDS: InstallWords = if QUIT_FOR_INSTALL {
    InstallWords {
        ready_body: "chrome:shell.verify.readyBody",
        confirm_title: "chrome:shell.verify.installConfirmTitle",
        confirm_body: "chrome:shell.verify.installConfirmBody",
        confirm: "chrome:shell.verify.installConfirm",
    }
} else {
    InstallWords {
        ready_body: "chrome:shell.verify.readyBodyLinux",
        confirm_title: "chrome:shell.verify.installConfirmTitleLinux",
        confirm_body: "chrome:shell.verify.installConfirmBodyLinux",
        confirm: "chrome:shell.verify.installConfirmLinux",
    }
};

pub fn installable(artifact: &str) -> bool {
    installers().contains(&artifact)
}

/// The file the verified scenes show: this platform's installer when it has one.
pub fn scene_installer() -> &'static str {
    installers()
        .first()
        .copied()
        .unwrap_or("kassiber-macos-arm64.dmg")
}

/// `verify-download`'s answer.
pub fn from_envelope(body: &[u8]) -> Outcome {
    let refused = |code: &str, message: &str| Outcome::Refused {
        code: code.into(),
        message: message.into(),
    };
    match serde_json::from_slice::<Envelope>(body) {
        Ok(Envelope { error: Some(e), .. }) => refused(&e.code, &e.message),
        Ok(Envelope {
            kind,
            data:
                Some(Verification {
                    verified: true,
                    result: v,
                }),
            error: None,
        }) if kind == "verify-download"
            && v.built_in_key
            && !v.signer_fingerprint.is_empty()
            && super::update::valid_digest(&v.sha256) =>
        {
            Outcome::Verified(v)
        }
        _ => refused("invalid_response", ""),
    }
}

fn run_blocking(file: &Path) -> Outcome {
    let Some(cmd) = super::cli::release_command() else {
        return refused("start_failed");
    };
    let args = [
        OsStr::new("--format"),
        OsStr::new("json"),
        OsStr::new("verify-download"),
        // After `--`: a file whose name starts with a dash is still the file.
        OsStr::new("--"),
        file.as_os_str(),
    ];
    match super::update::run_cli_json(
        &cmd.program,
        &cmd.cwd,
        &args,
        None,
        &[],
        VERIFY_TIMEOUT,
        None,
    ) {
        Ok(body) => from_envelope(&body),
        Err(e) => run_error(&e),
    }
}

/// A refusal this app makes itself (no CLI message to show).
fn refused(code: &str) -> Outcome {
    Outcome::Refused {
        code: code.into(),
        message: String::new(),
    }
}

/// The shared CLI runner's failure, in this dialog's own words (not the update check's).
fn run_error(e: &super::update::UpdateError) -> Outcome {
    use super::update::UpdateError as E;
    refused(match e {
        E::TimedOut => "timed_out",
        E::StartFailed => "start_failed",
        _ => "run_failed",
    })
}

/// Opens the dialog (menu, Settings, the update dialog).
pub fn open(app: &mut App) {
    let st = &mut app.native.verify;
    st.open = true;
    st.drop_hover = false;
}

fn close(app: &mut App) {
    app.native.verify = State::default();
}

/// Checks `file` on a worker thread; a newer pick replaces a running check (and any install
/// it was for).
pub fn check(app: &mut App, file: PathBuf) {
    app.native.verify.installing = None;
    start(app, file);
}

fn start(app: &mut App, file: PathBuf) {
    let (send, rx) = channel();
    let st = &mut app.native.verify;
    st.confirm_install = false;
    st.installer_opened = false;
    st.opening = None;
    st.open_failed = false;
    st.file = Some(file.clone());
    st.outcome = None;
    st.job = Some(rx);
    if crate::persist::file::tooling_run() {
        // Never from agent tooling or tests: no process.
        let _ = send.send((refused("headless"), None));
        return;
    }
    let expected = st.installing.clone();
    let spawned = std::thread::Builder::new()
        .name("kassiber-verify-download".into())
        .spawn(move || {
            let outcome = run_blocking(&file);
            let installer = match (&expected, &outcome) {
                (Some(first), Outcome::Verified(v)) if same_installer(first, v) => {
                    match handoff::Installer::prepare(&file, v) {
                        Ok(installer) => Some(installer),
                        Err(e) => {
                            let code = if e.kind() == std::io::ErrorKind::InvalidData {
                                "changed"
                            } else {
                                "open_failed"
                            };
                            let _ = send.send((refused(code), None));
                            return;
                        }
                    }
                }
                _ => None,
            };
            let _ = send.send((outcome, installer));
        });
    if spawned.is_err() {
        let st = &mut app.native.verify;
        st.job = None;
        st.installing = None;
        st.outcome = Some(refused("start_failed"));
    }
}

fn choose(_: &mut App, tx: &mut Tx) {
    let options = rune::FileDialogOptions {
        title: t("chrome:shell.verify.pickTitle"),
        directory: dirs_downloads(),
        ..Default::default()
    };
    tx.open_file(
        options,
        |a: &mut App, r: rune::FileDialogResult, _tx: &mut Tx| {
            if let Ok(Some(path)) = r {
                check(a, path);
            }
        },
    );
}

/// The user's Downloads folder, where a browser saves the release, when it exists.
pub(super) fn dirs_downloads() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let downloads = PathBuf::from(home).join("Downloads");
    downloads.is_dir().then_some(downloads)
}

/// Install, confirmed: check the same file again, then hand it to the system and quit.
pub(super) fn install(app: &mut App) {
    let st = &mut app.native.verify;
    let (Some(Outcome::Verified(v)), Some(file)) = (&st.outcome, &st.file) else {
        return;
    };
    if !can_install(v) {
        return;
    }
    let (expected, file) = (v.clone(), file.clone());
    st.installing = Some(expected);
    super::update::invalidate_download(app, &file);
    start(app, file);
}

fn same_installer(expected: &Verified, checked: &Verified) -> bool {
    can_install(expected)
        && checked.signer_fingerprint == expected.signer_fingerprint
        && checked.version == expected.version
        && checked.artifact == expected.artifact
        && checked.sha256 == expected.sha256
        && can_install(checked)
}

fn finish_open(st: &mut State, opened: bool) {
    st.opening = None;
    st.installer_opened = opened;
    st.open_failed = !opened;
}

/// Every frame: take a finished check; after a confirmed Install, open the installer and quit
/// only if the second check found the same signed installer.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let st = &mut app.native.verify;
    if let Some(rx) = &st.opening {
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(150));
                return false;
            }
            result => {
                finish_open(st, result.unwrap_or(false));
                return true;
            }
        }
    }
    let Some(rx) = &st.job else {
        return false;
    };
    match rx.try_recv() {
        Ok((outcome, installer)) => {
            st.job = None;
            if let Some(expected) = st.installing.take() {
                let same = matches!(&outcome, Outcome::Verified(v)
                    if same_installer(&expected, v));
                if let (true, Some(installer)) = (same, installer) {
                    st.outcome = Some(outcome);
                    // The user confirmed: the system opens the installer. On macOS and Windows
                    // Kassiber then quits so the installer can replace it; a Linux package
                    // manager replaces it while it runs, and if nothing handles the package the
                    // app is still open to say so.
                    #[cfg(target_os = "linux")]
                    {
                        st.opening = installer.open_linux();
                        st.open_failed = st.opening.is_none();
                        tx.wake_after(Duration::from_millis(150));
                    }
                    #[cfg(not(target_os = "linux"))]
                    if !installer.open() {
                        st.outcome = Some(refused("open_failed"));
                    } else if QUIT_FOR_INSTALL {
                        tx.quit();
                    } else {
                        st.installer_opened = true;
                    }
                    return true;
                }
                st.outcome = Some(match outcome {
                    Outcome::Verified(_) => Outcome::Refused {
                        code: "changed".into(),
                        message: String::new(),
                    },
                    refused => refused,
                });
                return true;
            }
            st.outcome = Some(outcome);
            true
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(150));
            false
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            // The worker ended without an answer: say so rather than show nothing.
            st.job = None;
            st.installing = None;
            st.outcome = Some(refused("run_failed"));
            true
        }
    }
}

/// A refusal in the UI language: what happened and what to do.
fn refusal(code: &str, message: &str) -> (String, String) {
    let pair = |key: &str| {
        (
            t(&format!("chrome:shell.verify.refused.{key}.title")),
            t(&format!("chrome:shell.verify.refused.{key}.body")),
        )
    };
    match code {
        "release_artifact_hash_mismatch" => pair("mismatch"),
        "artifact_not_in_release_manifest" => pair("unknown"),
        "release_manifest_not_found" => pair("noManifest"),
        "release_signature_verification_failed"
        | "release_fingerprint_mismatch"
        | "release_manifest_version_mismatch"
        | "invalid_release_manifest" => pair("badSignature"),
        "release_verification_file_error" => pair("unreadable"),
        "changed" => pair("changed"),
        "timed_out" => pair("timedOut"),
        "start_failed" => pair("startFailed"),
        "open_failed" => pair("openFailed"),
        "headless" => pair("headless"),
        _ => (
            t("chrome:shell.verify.refused.failed.title"),
            if message.trim().is_empty() {
                t("chrome:shell.verify.refused.failed.body")
            } else {
                tr(
                    "chrome:shell.verify.refused.failed.reason",
                    &[("reason", message.trim())],
                )
            },
        ),
    }
}

/// The version and release file the manual commands name: the checked file's, else the
/// release the update check found, else placeholders.
fn manual_names(app: &App, os: Os) -> (String, String, String) {
    let st = &app.native.verify;
    if let Some(Outcome::Verified(v)) = &st.outcome {
        return (v.version.clone(), v.artifact.clone(), v.file.clone());
    }
    let version = app
        .native
        .update
        .update
        .as_ref()
        .and_then(|u| u.latest_version.clone())
        .unwrap_or_else(|| "VERSION".into());
    let file = match os {
        Os::Macos => "kassiber-macos-arm64.dmg",
        Os::Windows => "kassiber-windows-x64.msi",
        Os::Linux => "kassiber-linux-x64.deb",
    };
    (version, file.into(), file.into())
}

fn code_block(app: &App, tk: &Tk, key: String, code: String) -> El {
    let copied = crate::ui::button::copied(&app.native.verify.copied, &key, app.clock);
    let mark_key = key.clone();
    col()
        .w_full()
        .padding(tk.r(0.75))
        .pr(tk.r(2.5))
        .radius(tk.r(0.5))
        .fill(tk.muted.alpha(0.6))
        .border(1.0, tk.border)
        .child(
            text(code.clone())
                .font(tk.txs(400.0).mono())
                .color(tk.fg)
                .wrap_anywhere()
                .selectable(true)
                .w_full(),
        )
        .child(
            crate::ui::button::copy_button(
                tk,
                format!("{key}-copy"),
                crate::ui::button::Variant::Ghost,
                tk.r(1.75),
                t("chrome:shell.verify.manual.copy"),
                copied,
                code,
                move |a: &mut App, until: f64| {
                    a.native.verify.copied = Some((mark_key.clone(), until));
                },
            )
            .pin(None, Some(tk.r(0.375)), Some(tk.r(0.375)), None),
        )
}

/// "Check it yourself": the steps for one system, numbered, with copyable commands.
fn manual_view(app: &App, tk: &Tk, os: Os) -> El {
    let (version, file, saved) = manual_names(app, os);
    let signed_by = match &app.native.verify.outcome {
        Some(Outcome::Verified(v)) => Some(v.signer_fingerprint.as_str()),
        _ => None,
    };
    let signers = manual_signers(signers(), signed_by);
    let mut steps = col().w_full().gap(tk.r(1.0));
    for (i, step) in manual_steps(os, &version, &file, &saved, &signers)
        .into_iter()
        .enumerate()
    {
        let dot = tk.r(1.375);
        let mut body = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(tk.r(0.375))
            .child(text(step.title).font(tk.tsm(600.0)).color(tk.fg))
            .child(muted(tk, step.body));
        if let Some(code) = step.code {
            body = body.child(code_block(
                app,
                tk,
                format!("native-verify-manual-{i}"),
                code,
            ));
        }
        if let Some(expect) = step.expect {
            body = body.child(
                col()
                    .w_full()
                    .gap(tk.r(0.125))
                    .child(muted(tk, t("chrome:shell.verify.manual.expect")))
                    .child(mono(tk, expect)),
            );
        }
        steps = steps.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .child(
                    row()
                        .w(dot)
                        .h(dot)
                        .radius(dot / 2.0)
                        .center()
                        .border(1.0, tk.border)
                        .child(text((i + 1).to_string()).font(tk.txs(600.0)).color(tk.fg))
                        .a11y_hidden(),
                )
                .child(body),
        );
    }
    let systems = [
        (Os::Macos, "macOS"),
        (Os::Windows, "Windows"),
        (Os::Linux, "Linux"),
    ];
    let picker = crate::ui::segmented(
        tk,
        systems
            .iter()
            .map(|&(value, name)| {
                let on = value == os;
                crate::ui::segment(tk, &format!("native-verify-os-{name}"), name.into(), on)
                    .role("radio")
                    .focus_selected(on)
                    .on_press(move |a: &mut App| a.native.verify.manual = Some(value))
            })
            .collect(),
    )
    .key("native-verify-os")
    .role("radiogroup")
    .label(t("chrome:shell.verify.manual.system"))
    .focus_group();
    col()
        .key("native-verify-manual")
        .w_full()
        .gap(tk.r(1.0))
        .child(muted(tk, t("chrome:shell.verify.manual.intro")))
        // Content-wide, not stretched across the dialog.
        .child(row().child(picker))
        .child(
            col()
                .w_full()
                .max_h(tk.r(26.0))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(steps),
        )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// One result line: a glyph in its tone, a title and an optional detail under it.
fn line(tk: &Tk, glyph: &'static rune::Icon, ink: Color, title: String, detail: Option<El>) -> El {
    let mut body = col()
        .gap(tk.r(0.125))
        .grow(1.0)
        .min_w(0.0)
        .child(text(title).font(tk.tsm(500.0)).color(tk.fg).wrap().w_full());
    if let Some(detail) = detail {
        body = body.child(detail);
    }
    row()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            el().pt(tk.r(0.125))
                .child(ic(glyph, tk.r(1.0), ink).a11y_hidden()),
        )
        .child(body)
}

fn mono(tk: &Tk, s: String) -> El {
    text(s)
        .font(tk.txs(400.0).mono())
        .color(tk.muted_fg)
        .wrap_anywhere()
        .w_full()
}

fn muted(tk: &Tk, s: String) -> El {
    text(s)
        .font(tk.txs(400.0))
        .color(tk.muted_fg)
        .wrap()
        .w_full()
}

fn results(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.native.verify;
    let good = crate::custody::kit::emerald_icon(tk);
    if st.job.is_some() || st.opening.is_some() {
        return Some(
            row()
                .key("native-verify-running")
                .w_full()
                .gap(tk.r(0.5))
                .center_y()
                .child(crate::custody::kit::spinner(tk, tk.r(1.0), tk.muted_fg))
                .child(
                    text(t(if st.installing.is_some() || st.opening.is_some() {
                        "chrome:shell.verify.installing"
                    } else {
                        "chrome:shell.verify.running"
                    }))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
                ),
        );
    }
    if st.open_failed {
        let (title, body) = refusal("open_failed", "");
        return Some(
            col()
                .role("alert")
                .label(title.clone())
                .w_full()
                .child(line(
                    tk,
                    &I::SHIELD_ALERT,
                    tk.destructive,
                    title,
                    Some(muted(tk, body)),
                )),
        );
    }
    let out = match st.outcome.as_ref()? {
        Outcome::Verified(v) => {
            // Two lines of 32 hex digits read better than a wrap that strands one digit.
            let hash = match v.sha256.len() {
                64 => format!("{}\n{}", &v.sha256[..32], &v.sha256[32..]),
                _ => v.sha256.clone(),
            };
            let mut file = mono(tk, hash);
            if v.file != v.artifact {
                file = col()
                    .w_full()
                    .gap(tk.r(0.125))
                    .child(muted(
                        tk,
                        tr("chrome:shell.verify.savedAs", &[("file", &v.file)]),
                    ))
                    .child(file);
            }
            let key = if v.built_in_key {
                t("chrome:shell.verify.signedBuiltIn")
            } else {
                t("chrome:shell.verify.signedGiven")
            };
            let source = t(if v.manifest_source == "update_check" {
                "chrome:shell.verify.fromUpdateCheck"
            } else {
                "chrome:shell.verify.fromFolder"
            });
            // The status title doubles as its accessible label, so both always agree.
            let status = t(if st.installer_opened {
                "chrome:shell.verify.installerOpened"
            } else if can_install(v) {
                "chrome:shell.verify.ready"
            } else {
                "chrome:shell.verify.verified"
            });
            let ready = line(
                tk,
                &I::CIRCLE_CHECK,
                good,
                status.clone(),
                Some(muted(
                    tk,
                    t(if st.installer_opened {
                        "chrome:shell.verify.installerOpenedBody"
                    } else if can_install(v) {
                        INSTALL_WORDS.ready_body
                    } else if installable(&v.artifact) {
                        "chrome:shell.verify.readyBodyOlder"
                    } else {
                        "chrome:shell.verify.readyBodyManual"
                    }),
                )),
            );
            col()
                .key("native-verify-verified")
                .role("status")
                .label(status)
                .w_full()
                .gap(tk.r(0.75))
                .child(line(
                    tk,
                    &I::SHIELD_CHECK,
                    good,
                    key,
                    Some(
                        col()
                            .w_full()
                            .gap(tk.r(0.125))
                            .child(mono(tk, v.signer_fingerprint.clone()))
                            .child(muted(tk, source)),
                    ),
                ))
                .child(line(
                    tk,
                    &I::FILE_CHECK,
                    good,
                    tr(
                        "chrome:shell.verify.matches",
                        &[("artifact", &v.artifact), ("version", &v.version)],
                    ),
                    Some(file),
                ))
                .child(ready)
        }
        Outcome::Refused { code, message } => {
            let (title, body) = refusal(code, message);
            let glyph = if code == "release_manifest_not_found" {
                &I::FILE_SEARCH
            } else {
                &I::OCTAGON_X
            };
            let ink = if code == "release_manifest_not_found" {
                crate::custody::kit::amber_icon(tk)
            } else {
                tk.destructive
            };
            col()
                .key("native-verify-refused")
                .role("alert")
                .label(title.clone())
                .w_full()
                .child(line(tk, glyph, ink, title, Some(muted(tk, body))))
        }
    };
    Some(out)
}

/// The dialog, as an in-app modal like the update dialog.
pub fn dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let st = &app.native.verify;
    if !st.open {
        return;
    }
    let busy = st.job.is_some() || st.opening.is_some();
    let picked = st
        .file
        .as_ref()
        .map(|p| file_name(p))
        .unwrap_or_else(|| t("chrome:shell.verify.dropHint"));
    let drop_ink = if st.drop_hover { tk.ring } else { tk.border };
    let drop = col()
        .key("native-verify-drop")
        .w_full()
        .padding(tk.r(1.0))
        .gap(tk.r(0.625))
        .items_center()
        .radius(tk.r(0.5))
        .fill(if st.drop_hover {
            tk.accent
        } else {
            tk.muted.alpha(0.35)
        })
        .border(1.0, drop_ink)
        .border_dash(4.0, 3.0)
        .on_drop_files(|a: &mut App, files: &[PathBuf], _tx: &mut Tx| {
            a.native.verify.drop_hover = false;
            if let Some(first) = files.first() {
                check(a, first.clone());
            }
        })
        .on_drop_hover(|a: &mut App, over: bool, _tx: &mut Tx| a.native.verify.drop_hover = over)
        .child(ic(&I::FILE_DOWN, tk.r(1.5), tk.muted_fg).a11y_hidden())
        .child(
            text(picked)
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .truncate_middle()
                .max_w(tk.r(26.0)),
        )
        .child({
            let b = outline_button(
                tk,
                "native-verify-choose",
                Some(&I::FOLDER_OPEN),
                &t(if st.file.is_some() {
                    "chrome:shell.verify.chooseAnother"
                } else {
                    "chrome:shell.verify.choose"
                }),
            );
            if busy { b } else { b.on_press(choose) }
        });
    if let Some(os) = st.manual {
        let card = col()
            .key("native-verify-dialog")
            .w(600.0)
            .padding(tk.r(1.25))
            .gap(tk.r(1.0))
            .radius(tk.r(0.75))
            .fill(tk.popover)
            .border(1.0, tk.border)
            .role("dialog")
            .label(t("chrome:shell.verify.manual.title"))
            .modal(true, close)
            .on_press(|_: &mut App| {})
            .child(
                crate::ui::button::icon_button(
                    tk,
                    "native-verify-close",
                    crate::ui::button::Variant::Ghost,
                    tk.r(1.75),
                    &I::X,
                    tk.r(1.0),
                    t("chrome:shell.verify.close"),
                )
                .pin(None, Some(tk.r(0.75)), Some(tk.r(0.75)), None)
                .on_press(close),
            )
            .child(
                row()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(ic(&I::TERMINAL, tk.r(1.125), tk.fg).a11y_hidden())
                    .child(
                        text(t("chrome:shell.verify.manual.title"))
                            .font(tk.tbase(600.0))
                            .color(tk.fg),
                    ),
            )
            .child(manual_view(app, tk, os))
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(
                        crate::ui::button::button(
                            tk,
                            "native-verify-guide",
                            crate::ui::button::Variant::Link,
                            crate::ui::button::Size::Sm,
                            Some(&I::EXTERNAL_LINK),
                            &t("chrome:shell.verify.manual.guide"),
                            true,
                        )
                        .on_press(|_: &mut App, tx: &mut Tx| {
                            let _ = tx.open_url(GUIDE_URL);
                        }),
                    )
                    .child(el().grow(1.0))
                    .child(
                        primary_button(
                            tk,
                            "native-verify-manual-back",
                            Some(&I::ARROW_LEFT),
                            &t("chrome:shell.verify.manual.back"),
                        )
                        .autofocus()
                        .on_press(|a: &mut App| a.native.verify.manual = None),
                    ),
            );
        layer.push(scrim(tk, card));
        return;
    }
    let mut card = col()
        .key("native-verify-dialog")
        .w(tk.r(32.5))
        .padding(tk.r(1.25))
        .gap(tk.r(1.0))
        .radius(tk.r(0.75))
        .fill(tk.popover)
        .border(1.0, tk.border)
        .role("dialog")
        .label(t("chrome:shell.verify.title"))
        .modal(true, close)
        .on_press(|_: &mut App| {})
        .child(
            crate::ui::button::icon_button(
                tk,
                "native-verify-close",
                crate::ui::button::Variant::Ghost,
                tk.r(1.75),
                &I::X,
                tk.r(1.0),
                t("chrome:shell.verify.close"),
            )
            .pin(None, Some(tk.r(0.75)), Some(tk.r(0.75)), None)
            .on_press(close),
        )
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .child(ic(&I::SHIELD_CHECK, tk.r(1.125), tk.fg).a11y_hidden())
                .child(
                    text(t("chrome:shell.verify.title"))
                        .font(tk.tbase(600.0))
                        .color(tk.fg),
                ),
        )
        .child(muted(tk, t("chrome:shell.verify.intro")))
        .child(drop);
    if let Some(results) = results(app, tk) {
        card = card
            .child(el().w_full().h(1.0).fill(tk.border).a11y_hidden())
            .child(results);
    }
    if st.confirm_install {
        let amber = crate::custody::kit::amber_icon(tk);
        card = card.child(
            col()
                .key("native-verify-confirm")
                .role("alertdialog")
                .label(t(INSTALL_WORDS.confirm_title))
                .w_full()
                .padding(tk.r(0.875))
                .gap(tk.r(0.75))
                .radius(tk.r(0.5))
                .fill(amber.alpha(0.08))
                .border(1.0, amber.alpha(0.35))
                .child(line(
                    tk,
                    &I::POWER,
                    amber,
                    t(INSTALL_WORDS.confirm_title),
                    Some(muted(tk, t(INSTALL_WORDS.confirm_body))),
                ))
                .child(
                    row()
                        .w_full()
                        .justify_end()
                        .gap(tk.r(0.5))
                        .child(
                            outline_button(
                                tk,
                                "native-verify-install-cancel",
                                None,
                                &t("chrome:shell.verify.cancel"),
                            )
                            .on_press(|a: &mut App| a.native.verify.confirm_install = false),
                        )
                        .child(
                            primary_button(
                                tk,
                                "native-verify-install-confirm",
                                Some(&I::POWER),
                                &t(INSTALL_WORDS.confirm),
                            )
                            .autofocus()
                            .on_press(install),
                        ),
                ),
        );
        layer.push(scrim(tk, card));
        return;
    }
    let mut footer = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .child(
            crate::ui::button::button(
                tk,
                "native-verify-manual-open",
                crate::ui::button::Variant::Ghost,
                crate::ui::button::Size::Sm,
                Some(&I::TERMINAL),
                &t("chrome:shell.verify.manual.open"),
                true,
            )
            .on_press(|a: &mut App| a.native.verify.manual = Some(Os::current())),
        )
        .child(el().grow(1.0));
    let verified = match &st.outcome {
        Some(Outcome::Verified(v)) if !busy => Some(v),
        _ => None,
    };
    let folder = match (verified, &st.file) {
        (Some(_), Some(file)) => file.parent().map(Path::to_path_buf),
        _ => None,
    };
    let can_install = verified.is_some_and(can_install) && !st.installer_opened;
    if let Some(folder) = folder {
        footer = footer.child(
            outline_button(
                tk,
                "native-verify-show-folder",
                Some(&I::FOLDER_OPEN),
                &t("chrome:shell.verify.showFolder"),
            )
            .on_press(move |_: &mut App| {
                // The folder, never the file: only Install opens the installer.
                crate::txdetail::open_external(&folder);
            }),
        );
    }

    if can_install {
        footer = footer.child(
            primary_button(
                tk,
                "native-verify-install",
                Some(&I::DOWNLOAD),
                &t("chrome:shell.verify.install"),
            )
            .autofocus()
            .on_press(|a: &mut App| a.native.verify.confirm_install = true),
        );
    }
    card = card.child(footer);
    layer.push(scrim(tk, card));
}

fn scrim(tk: &Tk, card: El) -> El {
    row()
        .key("native-verify-scrim")
        .pin(
            Some(0.0),
            Some(crate::shell::window_top_inset()),
            Some(0.0),
            Some(0.0),
        )
        .center()
        .fill(crate::shell::dialog_wash(tk))
        // Not a11y-hidden: that would hide the dialog inside it from assistive tech.
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opener_failure_retains_the_checked_file_for_retry() {
        let mut st = State {
            file: Some("installer.deb".into()),
            ..Default::default()
        };
        finish_open(&mut st, false);
        assert!(st.open_failed && !st.installer_opened);
        assert_eq!(st.file.as_deref(), Some(Path::new("installer.deb")));
        finish_open(&mut st, true);
        assert!(st.installer_opened && !st.open_failed);
    }

    #[test]
    fn a_success_shape_alone_does_not_verify_a_download() {
        let response = serde_json::json!({
            "kind": "verify-download",
            "data": {
                "verified": true, "built_in_key": true, "signer_fingerprint": "SHA256:second",
                "version": "2.0.0", "sha256": "a".repeat(64), "manifest_source": "files",
                "artifact": scene_installer(), "file": "renamed", "newer_than_running": true
            }
        });
        let parse = |value: &serde_json::Value| from_envelope(&serde_json::to_vec(value).unwrap());
        assert!(matches!(parse(&response), Outcome::Verified(_)));
        for (field, invalid) in [
            ("verified", false.into()),
            ("built_in_key", false.into()),
            ("signer_fingerprint", "".into()),
            ("sha256", "abc".into()),
        ] {
            let mut changed = response.clone();
            changed["data"][field] = invalid;
            assert!(matches!(parse(&changed), Outcome::Refused { .. }));
        }
        let mut changed = response;
        changed["kind"] = "update".into();
        assert!(matches!(parse(&changed), Outcome::Refused { .. }));
    }

    #[test]
    fn reads_a_verified_download_and_every_refusal() {
        let ok = from_envelope(br#"{"kind":"verify-download","schema_version":1,"data":{"verified":true,"artifact":"kassiber-macos-arm64.dmg","file":"kassiber-macos-arm64 (1).dmg","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","version":"1.0.0","manifest":"kassiber-1.0.0-manifest.txt","manifest_source":"update_check","signature":"kassiber-1.0.0-manifest.txt.sig","signer_fingerprint":"SHA256:x","signer_principal":"release@kassiber","signature_namespace":"kassiber-release","built_in_key":true}}"#);
        let Outcome::Verified(v) = ok else {
            panic!("{ok:?}")
        };
        assert_eq!(v.artifact, "kassiber-macos-arm64.dmg");
        assert!(v.built_in_key && v.manifest_source == "update_check");
        assert_eq!(
            from_envelope(br#"{"kind":"error","error":{"code":"release_artifact_hash_mismatch","message":"SHA-256 mismatch"}}"#),
            Outcome::Refused {
                code: "release_artifact_hash_mismatch".into(),
                message: "SHA-256 mismatch".into()
            }
        );
        assert!(
            matches!(from_envelope(b"garbage"), Outcome::Refused { code, .. } if code == "invalid_response")
        );
        // A success envelope that lost its data is not a success.
        assert!(matches!(
            from_envelope(br#"{"kind":"verify-download","data":null}"#),
            Outcome::Refused { .. }
        ));
    }

    #[test]
    fn every_refusal_has_text_and_a_mismatch_says_not_to_install() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        for code in [
            "release_artifact_hash_mismatch",
            "artifact_not_in_release_manifest",
            "release_manifest_not_found",
            "release_signature_verification_failed",
            "release_verification_file_error",
            "headless",
            "something_new",
        ] {
            let (title, body) = refusal(code, "");
            assert!(
                !title.contains("chrome:") && !body.contains("chrome:"),
                "{code}"
            );
        }
        assert!(
            refusal("release_artifact_hash_mismatch", "")
                .1
                .contains("Don't install")
        );
        assert!(refusal("x", "disk on fire").1.contains("disk on fire"));
        assert!(refusal("changed", "").0.contains("changed"));
    }

    #[test]
    fn the_manual_check_names_the_pinned_key_and_each_systems_commands() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let one = &signers()[..1];
        let fingerprint = "SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M";
        for os in [Os::Macos, Os::Windows, Os::Linux] {
            let steps = manual_steps(os, "1.2.3", "kassiber-x.dmg", "kassiber-x.dmg", one);
            assert_eq!(steps.len(), 4);
            let all: String = steps
                .iter()
                .flat_map(|s| {
                    [&s.title, &s.body]
                        .into_iter()
                        .chain(s.code.iter())
                        .chain(s.expect.iter())
                })
                .cloned()
                .collect();
            assert!(!all.contains("chrome:"), "{os:?}: {all}");
            let signature = steps[1].code.as_deref().unwrap();
            assert!(signature.contains(
                "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILAm3bbSbPI3QCjLFDrMPP1vGhqt3O3BieWJhTGToVBy"
            ));
            assert!(
                signature
                    .contains("-s kassiber-1.2.3-manifest.txt.sig < kassiber-1.2.3-manifest.txt")
            );
            assert!(
                steps[1]
                    .expect
                    .as_deref()
                    .unwrap()
                    .ends_with(&format!("with ED25519 key {fingerprint}"))
            );
            assert!(steps[2].body.contains(fingerprint));
        }
        assert!(
            manual_steps(Os::Macos, "1", "f", "f", one)[3]
                .code
                .as_deref()
                .unwrap()
                .starts_with("shasum -a 256")
        );
        assert!(
            manual_steps(Os::Linux, "1", "f", "f", one)[3]
                .code
                .as_deref()
                .unwrap()
                .starts_with("sha256sum")
        );
        assert!(
            manual_steps(Os::Windows, "1", "f", "f", one)[1]
                .code
                .as_deref()
                .unwrap()
                .contains("cmd /c")
        );
    }

    fn signer(public_key: &str, fingerprint: &str, last_version: Option<&str>) -> Signer {
        Signer {
            public_key: public_key.into(),
            fingerprint: fingerprint.into(),
            last_version: last_version.map(Into::into),
        }
    }

    #[test]
    fn the_manual_check_lists_active_keys_or_the_one_that_signed() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let all = vec![
            signer("ssh-ed25519 AAAAone first", "SHA256:one", None),
            signer("sk-ssh-ed25519@openssh.com AAAAtwo", "SHA256:two", None),
            signer("ssh-ed25519 AAAAold", "SHA256:old", Some("1.0.0")),
        ];
        let active = manual_signers(all.clone(), None);
        assert_eq!(active, all[..2]);
        for os in [Os::Macos, Os::Windows, Os::Linux] {
            let steps = manual_steps(os, "1.2.3", "f", "f", &active);
            let code = steps[1].code.as_deref().unwrap();
            assert!(code.contains("\"kassiber-release\" ssh-ed25519 AAAAone'"));
            assert!(code.contains("' + \"`n\" + 'release@kassiber") == (os == Os::Windows));
            assert!(!code.contains("AAAAold"));
            assert!(steps[2].body.contains("SHA256:one, SHA256:two"));
        }
        // The key that signed the checked file, a retired one too.
        let old = manual_signers(all.clone(), Some("SHA256:old"));
        assert_eq!(old, all[2..]);
        // A security key answers with its own type name.
        let steps = manual_steps(Os::Linux, "1", "f", "f", &all[1..2]);
        let answer = steps[1].expect.as_deref().unwrap();
        assert!(answer.ends_with("with ED25519-SK key SHA256:two"));
    }

    /// The commands work: a real shell and `ssh-keygen` accept the published alpha.2 signature.
    #[cfg(unix)]
    #[test]
    fn the_manual_commands_verify_a_published_release() {
        let real = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../release/tests/data/real_release"
        );
        let dir = std::env::temp_dir().join(format!("kassiber-manual-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "kassiber-1.0.0-alpha.2-manifest.txt",
            "kassiber-1.0.0-alpha.2-manifest.txt.sig",
        ] {
            std::fs::copy(Path::new(real).join(name), dir.join(name)).unwrap();
        }
        let mut keys = signers();
        keys.insert(
            0,
            signer(
                "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICtkAdxPqb8fuM71eZKMMqOg9UjINayZSKndb68XWtW4",
                "SHA256:other",
                None,
            ),
        );
        let steps = manual_steps(Os::Linux, "1.0.0-alpha.2", "f", "f", &keys);
        let output = std::process::Command::new("sh")
            .arg("-ec")
            .arg(steps[1].code.as_deref().unwrap())
            .current_dir(&dir)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&output.stdout).into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(output.status.success(), "{output:?}");
        assert!(shown.starts_with("Good \"kassiber-release\" signature for release@kassiber"));
    }

    #[test]
    fn windows_hashes_the_saved_name_quoted_and_install_needs_a_newer_release() {
        let steps = manual_steps(
            Os::Windows,
            "1.2.3",
            "kassiber-windows-x64.msi",
            "kassiber-windows-x64 (1)'s.msi",
            &signers(),
        );
        let hash = steps[3].code.as_deref().unwrap();
        assert!(
            hash.starts_with("(Get-FileHash -Algorithm SHA256 'kassiber-windows-x64 (1)''s.msi')"),
            "{hash}"
        );
        assert!(hash.contains(
            "Select-String -SimpleMatch 'kassiber-windows-x64.msi' kassiber-1.2.3-manifest.txt"
        ));
        // The command hashes the saved name, so the step must not ask for a rename first.
        let unix = manual_steps(
            Os::Linux,
            "1.2.3",
            "kassiber-windows-x64.msi",
            "x",
            &signers(),
        );
        assert_ne!(steps[3].body, unix[3].body);
        let mut v = Verified {
            artifact: scene_installer().into(),
            file: scene_installer().into(),
            sha256: "ab".into(),
            version: "1.0.0".into(),
            signer_fingerprint: "SHA256:x".into(),
            built_in_key: true,
            manifest_source: "files".into(),
            newer_than_running: false,
        };
        // An older (or the same) signed release is never offered for install.
        assert!(!can_install(&v));
        v.newer_than_running = true;
        assert_eq!(can_install(&v), installable(scene_installer()));
        if installable(scene_installer()) {
            let expected = v.clone();
            assert!(same_installer(&expected, &v));
            v.signer_fingerprint = "SHA256:second".into();
            assert!(!same_installer(&expected, &v));
            assert!(same_installer(&v, &v));
            v = expected.clone();
            v.version.push_str("-rc.1");
            assert!(!same_installer(&expected, &v));
            v = expected.clone();
            v.sha256.push('0');
            assert!(!same_installer(&expected, &v));
            v = expected.clone();
            v.built_in_key = false;
            assert!(!same_installer(&expected, &v));
        }
    }

    #[test]
    fn only_this_platforms_installer_offers_install() {
        for other in [
            "kassiber-cli-linux-x64.tar.gz",
            "kassiber-linux-x64.AppImage",
            "kassiber-macos-arm64.app.zip",
            "kassiber-cli-windows-x64.zip",
            "notes.txt",
        ] {
            assert!(!installable(other), "{other}");
        }
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert!(installable("kassiber-linux-x64.deb"));
            assert!(!installable("kassiber-macos-arm64.dmg"));
            assert!(!installable("kassiber-windows-x64.msi"));
        }
    }

    /// The real spawn path against a stand-in CLI: the file goes after `--`.
    #[cfg(unix)]
    #[test]
    fn runs_the_cli_with_the_file_after_a_separator() {
        use kassiber_test_support::write_executable;
        let dir = std::env::temp_dir().join(format!("kassiber-rune-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("kassiber");
        write_executable(&fake, "#!/bin/sh\n[ \"$1 $2 $3 $4 $5\" = \"--format json verify-download -- -x.dmg\" ] || exit 9\nprintf '%s' '{\"kind\":\"error\",\"error\":{\"code\":\"release_manifest_not_found\",\"message\":\"m\"}}'\n").unwrap();
        let args = [
            OsStr::new("--format"),
            OsStr::new("json"),
            OsStr::new("verify-download"),
            OsStr::new("--"),
            OsStr::new("-x.dmg"),
        ];
        let body =
            super::super::update::run_cli_json(&fake, &dir, &args, None, &[], VERIFY_TIMEOUT, None)
                .unwrap();
        assert!(
            matches!(from_envelope(&body), Outcome::Refused { code, .. } if code == "release_manifest_not_found")
        );
        write_executable(&fake, "#!/bin/sh\nprintf '%s' '{\"kind\":\"verify-download\",\"data\":{\"verified\":true}}'\nexit 1\n").unwrap();
        assert_eq!(
            super::super::update::run_cli_json(&fake, &dir, &args, None, &[], VERIFY_TIMEOUT, None),
            Err(super::super::update::UpdateError::RunFailed)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
