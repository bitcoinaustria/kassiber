//! The check code (QR) saved beside every export: `<file>.verify-qr.png`. The core makes it with
//! the export; the desktop keeps it beside a copy saved elsewhere, offers it on the save
//! confirmation, and says so when an export has none. Only a transaction confirmation, whose
//! previewed bytes the desktop writes itself, gets its code here, and only once it is saved.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::app::{App, ToastTone};
use crate::i18n::{t, tr};
use crate::new_export::{SaveError, write_companion};

/// Far above any code the core writes; a larger file under that name is not one.
const MAX_BYTES: u64 = 1024 * 1024;

/// The code that belongs to the contents now at `export`. The highest number is the newest, and
/// one older than the file it sits beside was made for earlier contents.
pub fn beside(export: &Path) -> Option<PathBuf> {
    let name = export.file_name()?.to_str()?;
    let at = |n: u32| {
        let number = if n > 1 {
            format!("-{n}")
        } else {
            String::new()
        };
        export.with_file_name(format!("{name}.verify-qr{number}.png"))
    };
    let newest = (1..1000).map(at).take_while(|p| p.exists()).last()?;
    let meta = std::fs::symlink_metadata(&newest).ok()?;
    let export = std::fs::metadata(export).ok()?;
    let current = match (meta.modified(), export.modified()) {
        (Ok(code), Ok(export)) => code >= export,
        _ => false,
    };
    (meta.is_file() && meta.len() <= MAX_BYTES && current).then_some(newest)
}

/// After a copy of `source` landed at `dest`: its code goes beside the copy. The bytes are the
/// same, so the code still matches, whatever the copy is called.
pub fn carry(app: &mut App, source: &Path, dest: &Path) {
    if let Some(code) = beside(source) {
        match std::fs::read(code) {
            Ok(bytes) => save(app, dest, &bytes),
            Err(_) => missing(app),
        }
    }
}

/// Only the save action consumes a selection. Previews never receive it.
pub fn choice(
    app: &App,
    tk: &crate::theme::Tk,
    key: &'static str,
    enabled: bool,
    toggle: impl Fn(&mut App) + 'static,
) -> Option<rune::El> {
    crate::check_image::proving().then(|| {
        let label = t("chrome:notifications.feedback.includeProof");
        let row = rune::row()
            .key(key)
            .center_y()
            .gap(tk.r(0.5))
            .role("checkbox")
            .checked(enabled)
            .label(label.clone())
            .focusable(true)
            .on_press(move |app: &mut App| {
                toggle(app);
                look_for_release(app);
            })
            .child(
                crate::ui::switch(tk, &format!("{key}-switch"), enabled, &label)
                    .focusable(false)
                    .a11y_hidden(),
            )
            .child(
                rune::text(label.clone())
                    .font(tk.txs(400.))
                    .color(tk.fg)
                    .wrap(),
            );
        let row = rune::row()
            .center_y()
            .gap(tk.r(0.25))
            .child(row)
            .child(info(tk, &label, &["proofInfoFile"]));
        let note = enabled.then(|| unsigned_note(app, tk, key)).flatten();
        rune::col()
            .gap(tk.r(0.25))
            .child(row)
            .children(note.map(|note| note.max_w(tk.r(26.))))
    })
}

/// What a proof covers and shows, behind an info icon.
pub fn info(tk: &crate::theme::Tk, label: &str, keys: &[&str]) -> rune::El {
    let lines = keys
        .iter()
        .map(|key| t(&format!("chrome:notifications.feedback.{key}")));
    crate::txdetail::widgets::hint(tk, label, lines.collect::<Vec<_>>().join("\n"))
}

/// Notes whether this version's signed release is on this computer. It is looked for when a proof
/// is chosen and after an update check, from local files only.
pub fn look_for_release(app: &mut App) {
    let version = app.daemon_ready.as_ref().map(|d| &d["version"]);
    let found = version.and_then(Value::as_str).is_some_and(has_release);
    app.shell.proof_unsigned = !found;
}

fn has_release(version: &str) -> bool {
    #[cfg(feature = "ledger-proof")]
    return kassiber_ledger_prover::has_release(version);
    #[cfg(not(feature = "ledger-proof"))]
    {
        let _ = version;
        false
    }
}

/// Said before the export, beside the check that can change it: without a signed release, whoever
/// checks the proof reads "Unsigned program".
pub fn unsigned_note(app: &App, tk: &crate::theme::Tk, key: &str) -> Option<rune::El> {
    use crate::ui::button::{Size, Variant, button};
    app.shell.proof_unsigned.then(|| {
        rune::row()
            .center_y()
            .flex_wrap()
            .gap(tk.r(0.5))
            .child(
                rune::text(t("chrome:notifications.feedback.proofNoRelease"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            )
            .child(
                button(
                    tk,
                    format!("{key}-updates"),
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t("chrome:nativeMenu.checkUpdates"),
                    true,
                )
                .on_press(|app: &mut App| crate::native::update::run_manual(app)),
            )
    })
}

pub fn request(args: &mut Value, selected: &mut bool) {
    if std::mem::take(selected) {
        args["export_proof"] = Value::Bool(true);
    }
}

type SavedCode = (PathBuf, bool, Result<(), SaveError>);

/// A saved transaction confirmation outlives the preview panel. A book reset
/// drops the handle, so completion cannot show a path in a different book.
pub struct Pending {
    pub proving: bool,
    pub started: std::time::Instant,
    dest: PathBuf,
    job: std::thread::JoinHandle<Option<SavedCode>>,
}

impl Pending {
    pub(crate) fn complete(self, app: &mut App) {
        let code = self.job.join().ok().flatten();
        if self.proving && matches!(code, Some((_, _, Ok(()) | Err(SaveError::DirectorySync)))) {
            crate::shell::proof::succeeded(app, self.started);
        }
        finish(app, &self.dest, code);
    }
}

/// Only after publishing the PDF. Keep QR encoding and disk sync off the UI
/// thread, and withhold the saved-file actions until both have finished.
pub fn issue(app: &mut App, dest: &Path, bytes: &[u8], labels: &str, proving: bool) {
    let path = dest.to_owned();
    let bytes = bytes.to_vec();
    let labels = labels.to_owned();
    let job = std::thread::Builder::new()
        .name("kassiber-confirmation-qr".into())
        .spawn(move || {
            let png = crate::check_image::for_bytes(&bytes, &labels, proving).ok()?;
            Some(write_companion(&path, &png))
        });
    match job {
        Ok(job) => app.detail.confirmation_codes.push(Pending {
            proving,
            started: std::time::Instant::now(),
            dest: dest.to_owned(),
            job,
        }),
        Err(_) => finish(app, dest, None),
    }
}

pub fn poll(app: &mut App, tx: &mut rune::Tx) -> bool {
    let mut changed = false;
    while let Some(i) = app
        .detail
        .confirmation_codes
        .iter()
        .position(|p| p.job.is_finished())
    {
        app.detail.confirmation_codes.remove(i).complete(app);
        changed = true;
    }
    if !app.detail.confirmation_codes.is_empty() {
        tx.wake_after(std::time::Duration::from_millis(32));
    }
    changed
}

fn finish(app: &mut App, dest: &Path, result: Option<SavedCode>) {
    match result {
        Some(code) => notify(app, code),
        None => missing(app),
    }
    crate::toastopen::file_saved(app, dest, "txd-confirmation-saved");
}

/// Saves a code's PNG beside `dest`, never over another file.
fn save(app: &mut App, dest: &Path, png: &[u8]) {
    notify(app, write_companion(dest, png));
}

fn notify(app: &mut App, (path, earlier, result): SavedCode) {
    match result {
        Ok(()) | Err(SaveError::DirectorySync) if earlier => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            app.toast(
                ToastTone::Info,
                &t("chrome:notifications.feedback.verifyQrEarlier"),
                Some(tr(
                    "chrome:notifications.feedback.verifyQrEarlierBody",
                    &[("name", &name)],
                )),
                Some("verify-qr"),
            );
        }
        Ok(()) | Err(SaveError::DirectorySync) => {}
        Err(SaveError::NotSaved(_)) => missing(app),
    }
}

/// Whether an export's answer carries the proof it was asked for: inside the PDF, or in the
/// check code saved beside the file. An export can succeed while that code fails.
pub fn proof_made(data: &Value) -> bool {
    let code = &data["verify_qr"];
    data["proof_embedded"] == true
        || data["calculation_proof"] == true
        || (code["status"] == "created" && code["proof"].is_string())
}

/// Any export's answer: the export succeeded, its code did not.
pub fn on_reply(app: &mut App, data: &Value) {
    if data["verify_qr"]["status"] == "failed" {
        missing(app);
    }
}

fn missing(app: &mut App) {
    app.toast(
        ToastTone::Warning,
        &t("chrome:notifications.feedback.verifyQrMissing"),
        Some(t("chrome:notifications.feedback.verifyQrMissingBody")),
        Some("verify-qr"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_copy_keeps_its_code_and_an_older_code_is_never_offered() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let mut app = App::new();
        std::fs::write(at("a.pdf"), b"report").unwrap();
        carry(&mut app, &at("a.pdf"), &at("b.pdf"));
        assert!(!at("b.pdf.verify-qr.png").exists(), "nothing to carry");
        std::fs::write(at("a.pdf.verify-qr.png"), b"code").unwrap();
        std::fs::copy(at("a.pdf"), at("b.pdf")).unwrap();
        carry(&mut app, &at("a.pdf"), &at("b.pdf"));
        assert_eq!(beside(&at("b.pdf")), Some(at("b.pdf.verify-qr.png")));
        assert_eq!(std::fs::read(at("b.pdf.verify-qr.png")).unwrap(), b"code");
        assert!(app.toasts.is_empty(), "a complete save needs no notice");

        // The user replaces the copy: the first code no longer belongs to it.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let first = std::fs::File::options()
            .write(true)
            .open(at("b.pdf.verify-qr.png"))
            .unwrap();
        first.set_modified(old).unwrap();
        assert_eq!(beside(&at("b.pdf")), None);
        save(&mut app, &at("b.pdf"), b"next");
        assert_eq!(beside(&at("b.pdf")), Some(at("b.pdf.verify-qr-2.png")));
        assert_eq!(std::fs::read(at("b.pdf.verify-qr.png")).unwrap(), b"code");
        assert_eq!(app.toasts.len(), 1);
    }

    #[test]
    fn a_missing_code_is_said_without_failing_the_export() {
        let mut app = App::new();
        on_reply(&mut app, &json!({"file": "/x.pdf"}));
        on_reply(&mut app, &json!({"verify_qr": {"status": "created"}}));
        assert!(app.toasts.is_empty());
        on_reply(&mut app, &json!({"verify_qr": {"status": "failed"}}));
        assert_eq!(app.toasts[0].tone, ToastTone::Warning);
        // The folder of the copy is gone.
        let gone = tempfile::tempdir().unwrap().path().join("r.pdf");
        let mut app = App::new();
        save(&mut app, &gone, b"code");
        assert_eq!(app.toasts[0].tone, ToastTone::Warning);
    }
}
