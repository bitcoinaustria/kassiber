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
    PickExport(Companion),
    FileProof(FileProof),
    Verified(Option<String>),
    InvalidProof,
    Different,
    Missing,
    Unreadable,
    TooLarge,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileProof {
    approval: Option<String>,
    calculated: bool,
}

fn proof_status(data: &serde_json::Value) -> FileProof {
    let approval = data["release"]["version"].as_str().map(|version| {
        format!(
            "Kassiber {version} · {}",
            data["release"]["commit"]
                .as_str()
                .and_then(|c| c.get(..7))
                .unwrap_or("")
        )
    });
    FileProof {
        approval,
        calculated: data["report"]["calculation"].is_object(),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Companion {
    code: String,
    folder: bool,
    proof: Option<FileProof>,
}

impl Companion {
    fn compare(self, path: &Path) -> Outcome {
        match kassiber_verify::local::compare_code(&self.code, path) {
            Ok(()) => self.proof.map_or(Outcome::Match, Outcome::FileProof),
            Err("export mismatch") => Outcome::Different,
            Err("export too large") => Outcome::TooLarge,
            Err(_) => Outcome::Unreadable,
        }
    }
}

// Only the original grayscale companion. Bound both the PNG decoder and
// the scanner before allocating pixels. Never follow the decoded link.
fn scan(bytes: &[u8]) -> Option<String> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let decoder =
        png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: LIMIT });
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width != info.height
        || !(21..=2048).contains(&info.width)
        || info.color_type != png::ColorType::Grayscale
        || info.bit_depth != png::BitDepth::Eight
        || info.animation_control.is_some()
    {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?.min(LIMIT)];
    let frame = reader.next_frame(&mut pixels).ok()?;
    reader.finish().ok()?;
    kassiber_verify::decode_qr(frame.width as usize, frame.height as usize, &pixels).ok()
}

fn companion(bytes: &[u8]) -> Outcome {
    use kassiber_verify::{carried, export::ExportCheck, ledger};
    let Ok(raw) = carried::export_png_receipt(bytes) else {
        return Outcome::InvalidProof;
    };
    // The writer puts either IDAT or kaPR immediately after IHDR. A damaged
    // or displaced receipt must never be treated as an unsigned companion.
    let start = 33 + if raw.is_empty() { 0 } else { raw.len() + 12 };
    let Some(image) = bytes.get(start..) else {
        return Outcome::InvalidProof;
    };
    if image.len() < 24
        || image.get(4..8) != Some(b"IDAT")
        || u32::from_be_bytes(image[..4].try_into().unwrap()) as usize != image.len() - 24
        || image.get(image.len() - 8..image.len() - 4) != Some(b"IEND")
    {
        return Outcome::InvalidProof;
    }
    let Some(code) = scan(bytes) else {
        return Outcome::Missing;
    };
    let Ok(check) = ExportCheck::parse(&code) else {
        return Outcome::Missing;
    };
    let proof = if raw.is_empty() {
        None
    } else {
        let Some(data) = ledger::verify_export(&raw)
            .ok()
            .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
            .filter(|data| data["report"]["code"] == code)
        else {
            return Outcome::InvalidProof;
        };
        Some(proof_status(&data))
    };
    Outcome::PickExport(Companion {
        code,
        folder: check.folder(),
        proof,
    })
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
    use kassiber_verify::{carried, ledger, ledger_pdf};
    if carried::is_export_pdf(&bytes) {
        return carried::verify_export_pdf(&bytes)
            .ok()
            .and_then(|v| serde_json::from_str(&v).ok())
            .map_or(Outcome::InvalidProof, |v| {
                Outcome::FileProof(proof_status(&v))
            });
    }
    if bytes.starts_with(b"\x89PNG") {
        return companion(&bytes);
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
        Outcome::PickExport(companion) => {
            let folder = companion.folder;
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
                    .spawn(move || companion.compare(&path))
                {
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
        Outcome::FileProof(FileProof {
            approval: release,
            calculated,
        }) => Some(format!(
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
    use kassiber_verify::export::ExportCheck;

    fn select(image: &Path) -> Companion {
        let Outcome::PickExport(selected) = compare(image) else {
            panic!("expected an original export picker");
        };
        selected
    }

    #[test]
    fn unsigned_companions_check_files_and_folders_without_claiming_a_proof() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("export.verify-qr.png");
        let folder = dir.path().join("renamed");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("sheet.csv");
        for is_folder in [false, true] {
            std::fs::write(&file, b"example").unwrap();
            let mut check =
                ExportCheck::create(is_folder, &[7; 16], "de|full-report|1.0|abcdef0").unwrap();
            check.update(b"example");
            check
                .end_file(if is_folder { "sheet.csv" } else { "" })
                .unwrap();
            let png = crate::check_image::render(&check.finish().unwrap(), None).unwrap();
            std::fs::write(&image, png).unwrap();
            let selected = select(&image);
            assert_eq!(selected.folder, is_folder);
            let original = if is_folder { &folder } else { &file };
            assert_eq!(selected.compare(original), Outcome::Match);
            std::fs::write(&file, b"changed").unwrap();
            assert_eq!(select(&image).compare(original), Outcome::Different);
            if is_folder {
                std::fs::write(&file, b"example").unwrap();
                std::fs::rename(&file, folder.join("other.csv")).unwrap();
                assert_eq!(select(&image).compare(original), Outcome::Different);
            }
        }
    }

    #[test]
    fn a_receipt_must_be_valid_and_match_the_visible_qr() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("export.verify-qr.png");
        let csv = dir.path().join("export.csv");
        std::fs::write(
            &csv,
            include_bytes!("../../../kassiber-verify/testdata/export.csv"),
        )
        .unwrap();
        let receipt = include_bytes!("../../../kassiber-verify/testdata/export.kproof");
        let json = kassiber_verify::ledger::verify_export(receipt).unwrap();
        let data: serde_json::Value = serde_json::from_str(&json).unwrap();
        let code = data["report"]["code"].as_str().unwrap();
        let mut png = crate::check_image::render(code, Some(receipt.to_vec())).unwrap();
        std::fs::write(&image, &png).unwrap();
        assert_eq!(
            select(&image).compare(&csv),
            Outcome::FileProof(FileProof {
                approval: None,
                calculated: false
            })
        );
        png[50] ^= 1;
        assert_eq!(companion(&png), Outcome::InvalidProof);
        let mut other = ExportCheck::create(false, &[9; 16], "|||").unwrap();
        other.update(b"other");
        other.end_file("").unwrap();
        let switched =
            crate::check_image::render(&other.finish().unwrap(), Some(receipt.to_vec())).unwrap();
        assert_eq!(companion(&switched), Outcome::InvalidProof);
    }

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
