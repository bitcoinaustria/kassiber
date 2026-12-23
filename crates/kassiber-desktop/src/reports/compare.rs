//! An explicit local file picker. No book read, PDF viewer, daemon call or URL.
//! The selected file and any labels stay out of logs and notification history.
use crate::app::{App, ToastTone};
use crate::i18n::t;
use kassiber_verify::pdf::{compare_pdf, embedded_code};
use rune::Tx;
use std::io::Read;
use std::path::Path;

pub(super) type Job = std::thread::JoinHandle<Outcome>;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Match,
    PickExport(Vec<u8>, bool),
    FileProof(Option<String>, bool),
    Verified(Option<String>),
    InvalidProof,
    Different,
    Missing,
    Unreadable,
    TooLarge,
}

fn proof_status(json: &str) -> Outcome {
    let Ok(data) = serde_json::from_str::<serde_json::Value>(json) else {
        return Outcome::InvalidProof;
    };
    let approval = data["release"]["version"].as_str().map(|version| {
        format!(
            "Kassiber {version} · {}",
            data["release"]["commit"]
                .as_str()
                .and_then(|c| c.get(..7))
                .unwrap_or("")
        )
    });
    Outcome::FileProof(approval, data["report"]["calculation"].is_object())
}

fn compare(path: &Path) -> Outcome {
    const LIMIT: u64 = 128 * 1024 * 1024;
    let Ok(meta) = path.symlink_metadata() else {
        return Outcome::Unreadable;
    };
    if !meta.is_file() {
        return Outcome::Unreadable;
    }
    if meta.len() > LIMIT {
        return Outcome::TooLarge;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return Outcome::Unreadable;
    };
    let mut bytes = Vec::new();
    if file.take(LIMIT + 1).read_to_end(&mut bytes).is_err() {
        return Outcome::Unreadable;
    }
    if bytes.len() as u64 > LIMIT {
        return Outcome::TooLarge;
    }
    use kassiber_verify::{carried, ledger, ledger_pdf, local::ExportProof};
    if carried::is_export_pdf(&bytes) {
        return carried::verify_export_pdf(&bytes)
            .map_or(Outcome::InvalidProof, |v| proof_status(&v));
    }
    if bytes.starts_with(b"\x89PNG") {
        let Ok(raw) = carried::export_png_receipt(&bytes) else {
            return Outcome::InvalidProof;
        };
        if raw.is_empty() {
            return Outcome::Missing;
        }
        return match ExportProof::from_receipt(&raw) {
            Ok(checked) => Outcome::PickExport(raw, checked.folder()),
            Err(_) => Outcome::InvalidProof,
        };
    }
    if ledger_pdf::is_ledger_pdf(&bytes)
        || bytes.starts_with(ledger::MAGIC)
        || path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("kproof"))
    {
        let checked = if ledger_pdf::is_ledger_pdf(&bytes) {
            ledger_pdf::verify_ledger_pdf(&bytes)
        } else {
            ledger::verify_ledger(&bytes)
        };
        let Some(info) = checked
            .ok()
            .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
        else {
            return Outcome::InvalidProof;
        };
        let release = &info["release"];
        return Outcome::Verified(release["version"].as_str().map(|version| {
            format!(
                "Kassiber {version} · {}",
                release["commit"]
                    .as_str()
                    .unwrap_or("")
                    .get(..7)
                    .unwrap_or("")
            )
        }));
    }
    let Ok(code) = embedded_code(&bytes) else {
        return Outcome::Missing;
    };
    if kassiber_verify::pdf::pdf_labels(&code)
        .is_ok_and(|s| s.split('|').nth(1) == Some("ledger-proof"))
    {
        return Outcome::InvalidProof;
    }
    if compare_pdf(&code, &bytes).is_ok() {
        Outcome::Match
    } else {
        Outcome::Different
    }
}

pub(super) fn pick(app: &mut App, tx: &mut Tx) {
    if app.reports.comparison.is_some() {
        return;
    }
    let options = rune::FileDialogOptions {
        title: t("chrome:notifications.feedback.choosePdf"),
        ..Default::default()
    }
    .filter("PDF / PNG / KPROOF", &["pdf", "png", "kproof"]);
    tx.open_file(options, |app: &mut App, answer, _tx| {
        if app.locked || !super::report::owns(app.route.path()) || app.reports.comparison.is_some()
        {
            return;
        }
        match answer {
            Ok(Some(path)) => match std::thread::Builder::new()
                .name("kassiber-compare-pdf".into())
                .spawn(move || compare(&path))
            {
                Ok(job) => app.reports.comparison = Some(job),
                Err(_) => notify(app, Outcome::Unreadable),
            },
            Err(_) => notify(app, Outcome::Unreadable),
            Ok(None) => {}
        }
    });
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(job) = app.reports.comparison.take() else {
        return false;
    };
    if app.locked {
        return true;
    }
    if !job.is_finished() {
        app.reports.comparison = Some(job);
        tx.wake_after(std::time::Duration::from_millis(32));
        return false;
    }
    match job.join().unwrap_or(Outcome::Unreadable) {
        Outcome::PickExport(raw, folder) => {
            let opts = rune::FileDialogOptions {
                title: t("chrome:notifications.feedback.chooseOriginal"),
                ..Default::default()
            };
            let answer = move |app: &mut App, result: rune::FileDialogResult, _: &mut Tx| {
                if app.locked
                    || !super::report::owns(app.route.path())
                    || app.reports.comparison.is_some()
                {
                    return;
                }
                let Ok(Some(path)) = result else {
                    return;
                };
                match std::thread::Builder::new()
                    .name("kassiber-compare-export".into())
                    .spawn(move || {
                        kassiber_verify::local::ExportProof::from_receipt(&raw)
                            .and_then(|proof| proof.compare(&path))
                            .map_or(Outcome::Different, |v| proof_status(&v))
                    }) {
                    Ok(job) => app.reports.comparison = Some(job),
                    Err(_) => notify(app, Outcome::Unreadable),
                }
            };
            if folder {
                tx.open_folder(opts, answer);
            } else {
                tx.open_file(opts, answer);
            }
        }
        other => notify(app, other),
    }
    true
}

fn notify(app: &mut App, outcome: Outcome) {
    let (tone, key) = match &outcome {
        Outcome::PickExport(..) => return,
        Outcome::FileProof(..) => (ToastTone::Info, "chrome:notifications.feedback.exportProof"),
        Outcome::Verified(Some(_)) => {
            (ToastTone::Info, "chrome:notifications.feedback.proofSigned")
        }
        Outcome::Verified(None) => (ToastTone::Info, "chrome:notifications.feedback.proofLocal"),
        Outcome::InvalidProof => (
            ToastTone::Warning,
            "chrome:notifications.feedback.proofInvalid",
        ),
        Outcome::Match => (ToastTone::Info, "chrome:notifications.feedback.pdfMatch"),
        Outcome::Different => (
            ToastTone::Warning,
            "chrome:notifications.feedback.pdfDifferent",
        ),
        Outcome::Missing => (ToastTone::Info, "chrome:notifications.feedback.pdfMissing"),
        Outcome::Unreadable => (
            ToastTone::Warning,
            "chrome:notifications.feedback.pdfUnreadable",
        ),
        Outcome::TooLarge => (
            ToastTone::Warning,
            "chrome:notifications.feedback.pdfTooLarge",
        ),
    };
    let body = match outcome {
        Outcome::FileProof(release, calculated) => Some(format!(
            "{} {} {}",
            release.unwrap_or_else(|| t("chrome:notifications.feedback.proofUnsigned")),
            t("chrome:notifications.feedback.exportLimits"),
            if calculated {
                t("chrome:notifications.feedback.exportTotals")
            } else {
                String::new()
            }
        )),
        Outcome::Match => Some(t("chrome:notifications.feedback.pdfLimits")),
        Outcome::Verified(release) => Some(format!(
            "{} {}",
            release.unwrap_or_else(|| t("chrome:notifications.feedback.proofUnsigned")),
            t("chrome:notifications.feedback.proofLimits")
        )),
        _ => None,
    };
    app.toast(tone, &t(key), body, Some("compare-pdf"));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_a_selected_pdf_without_opening_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.pdf");
        assert_eq!(compare(&path), Outcome::Unreadable);
        let mut bytes = vec![b' '; kassiber_verify::pdf::SLOT + 60];
        bytes[..5].copy_from_slice(b"%PDF-");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(compare(&path), Outcome::Missing);
        let check = kassiber_verify::export::ExportCheck::create(false, &[4; 16], "|||").unwrap();
        kassiber_verify::pdf::fill_slot(&mut bytes, 50, check).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(compare(&path), Outcome::Match);
        bytes[30] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(compare(&path), Outcome::Different);
    }

    #[test]
    fn accepts_a_real_calculation_and_distinguishes_it_from_release_authentication() {
        let dir = tempfile::tempdir().unwrap();
        let raw = include_bytes!("../../../kassiber-verify/testdata/ledger.kproof");
        let path = dir.path().join("report.kproof");
        std::fs::write(&path, raw).unwrap();
        assert_eq!(compare(&path), Outcome::Verified(None));
        let path = dir.path().join("report.pdf");
        let mut pdf = kassiber_verify::ledger_pdf::create(raw).unwrap();
        std::fs::write(&path, &pdf).unwrap();
        assert_eq!(compare(&path), Outcome::Verified(None));
        let index = pdf.windows(8).position(|p| p == b"12.34567").unwrap();
        pdf[index] ^= 1;
        std::fs::write(&path, pdf).unwrap();
        assert_eq!(compare(&path), Outcome::InvalidProof);
    }
}
