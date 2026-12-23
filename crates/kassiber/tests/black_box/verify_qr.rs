//! Check codes on real exports: the binary writes them beside its files, and
//! the public verifier's own code reads them back. Every child runs under the
//! strict egress guard.

use std::path::{Path, PathBuf};

use kassiber_verify::{decode_qr, export::ExportCheck};
use serde_json::{json, Value};

use crate::ai_tools::sandbox;

fn code(image: &Path) -> ExportCheck {
    let file = std::io::BufReader::new(std::fs::File::open(image).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    let text = decode_qr(info.width as usize, info.height as usize, &pixels).unwrap();
    ExportCheck::parse(&text).unwrap()
}

fn members(dir: &Path, prefix: &str, check: &mut ExportCheck) {
    for entry in dir.read_dir().unwrap() {
        let path = entry.unwrap().path();
        let name = format!("{prefix}{}", path.file_name().unwrap().to_str().unwrap());
        if path.is_dir() {
            members(&path, &format!("{name}/"), check);
        } else {
            check.update(&std::fs::read(&path).unwrap());
            check.end_file(&name).unwrap();
        }
    }
}

/// The published export matches its code, and the code names only the labels.
fn matches(export: &Path, answer: &Value) -> String {
    assert_eq!(answer["status"], "created", "{answer}");
    let image = PathBuf::from(answer["file"].as_str().unwrap());
    assert_eq!(image.parent(), export.parent());
    let mut check = code(&image);
    let labels = check.labels();
    if export.is_dir() {
        members(export, "", &mut check);
    } else {
        check.update(&std::fs::read(export).unwrap());
        check.end_file("").unwrap();
    }
    check.finish().unwrap();
    labels
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = dir
        .read_dir()
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn cli_exports_carry_a_code_and_refused_ones_leave_nothing() {
    let book = sandbox("reports");
    let out = book.path("out");
    std::fs::create_dir(&out).unwrap();
    let mut kinds = Vec::new();
    for (argv, name) in [
        (&["reports", "export-pdf"][..], "full.pdf"),
        (&["reports", "export-xlsx"], "full.xlsx"),
        (&["reports", "export-csv"], "full.zip"),
        (&["reports", "export-summary-pdf"], "summary.pdf"),
        (&["reports", "export-wealth-pdf"], "wealth.pdf"),
        (&["reports", "export-wealth-xlsx"], "wealth.xlsx"),
        (&["reports", "export-wealth-csv"], "wealth.zip"),
        (
            &["reports", "export-commercial-subledger-csv"],
            "commercial.csv",
        ),
        (
            &["transactions", "export", "--export-format", "csv"],
            "list.csv",
        ),
        (
            &["transactions", "export", "--export-format", "xlsx"],
            "list.xlsx",
        ),
        // No Austrian book: refused before anything is written.
        (
            &["reports", "export-austrian-e1kv-pdf", "--year", "2025"],
            "at.pdf",
        ),
    ] {
        let file = out.join(name);
        let output = book.machine(&[argv, &["--file", file.to_str().unwrap()]].concat());
        if output.code != 0 {
            assert!(!file.exists(), "{}", output.text());
            continue;
        }
        if name.ends_with(".pdf") {
            let saved = std::fs::read(&file).unwrap();
            let code = kassiber_verify::pdf::embedded_code(&saved).unwrap();
            kassiber_verify::pdf::compare_pdf(&code, &saved).unwrap();
        }
        let answer = output.json()["data"]["verify_qr"].clone();
        assert!(answer.get("proof").is_none(), "{answer}");
        kinds.push(
            matches(&file, &answer)
                .split('|')
                .nth(1)
                .unwrap()
                .to_owned(),
        );
    }
    let exported = names(&out);
    assert_eq!(
        exported.len(),
        2 * kinds.len(),
        "one code each: {exported:?}"
    );
    assert!(!exported.iter().any(|name| name.starts_with("at.")));
    for kind in [
        "full-report",
        "wealth-statement",
        "transactions",
        "commercial-subledger",
    ] {
        let found = kinds.iter().any(|k| k.trim_end_matches("-draft") == kind);
        assert!(found, "{kind} in {kinds:?}");
    }

    // Writing again keeps the earlier code, and the new one matches.
    let list = out.join("list.csv");
    let export = |tail: &[&str]| {
        let argv = ["transactions", "export", "--export-format", "csv", "--file"];
        let output = book.machine(&[&argv[..], &[list.to_str().unwrap()], tail].concat());
        assert_eq!(output.code, 0, "{}", output.text());
        output.json()["data"]["verify_qr"].clone()
    };
    let earlier = std::fs::read(out.join("list.csv.verify-qr.png")).unwrap();
    let again = export(&[]);
    matches(&list, &again);
    assert!(again["file"]
        .as_str()
        .unwrap()
        .ends_with("list.csv.verify-qr-2.png"));
    assert_eq!(again["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(
        std::fs::read(out.join("list.csv.verify-qr.png")).unwrap(),
        earlier
    );

    let count = names(&out).len();
    assert_eq!(export(&["--no-verify-qr"])["reason"], "disabled");
    assert_eq!(names(&out).len(), count);
}

#[test]
fn stale_books_mark_their_draft_lists() {
    let book = sandbox("reports");
    book.sql("UPDATE profiles SET journal_input_version=journal_input_version+1");
    let file = book.path("list.csv");
    let path = file.to_str().unwrap();
    let output = book.machine(&[
        "transactions",
        "export",
        "--export-format",
        "csv",
        "--file",
        path,
    ]);
    assert_eq!(output.code, 0, "{}", output.text());
    let labels = matches(&file, &output.json()["data"]["verify_qr"]);
    assert!(labels.starts_with("|transactions-draft|"), "{labels}");
    // A final report stays refused, with no code either.
    let file = book.path("full.pdf");
    let output = book.machine(&["reports", "export-pdf", "--file", file.to_str().unwrap()]);
    assert_ne!(output.code, 0, "{}", output.text());
    assert!(!names(&book.base)
        .iter()
        .any(|name| name.starts_with("full.")));
}

#[test]
fn desktop_exports_answer_with_a_code_outside_the_package() {
    let book = sandbox("reports");
    let kinds = [
        "ui.reports.export_audit_package",
        "ui.reports.export_wealth_pdf",
        "ui.transactions.export_xlsx",
    ];
    let requests: Vec<Value> = kinds
        .iter()
        .map(|kind| json!({"request_id": kind, "kind": kind, "args": {}}))
        .collect();
    let exports = book.path("exports/reports");
    for line in &book.daemon(&requests)[..kinds.len()] {
        let data = serde_json::from_str::<Value>(line).unwrap()["data"].clone();
        let name = data["filename"]
            .as_str()
            .unwrap_or_else(|| panic!("{line}"));
        matches(&exports.join(name), &data["verify_qr"]);
    }
    assert_eq!(names(&exports).len(), 2 * kinds.len());
    let path = exports
        .read_dir()
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|path| path.extension().is_some_and(|s| s == "pdf"))
        .unwrap();
    let bytes = std::fs::read(path).unwrap();
    let code = kassiber_verify::pdf::embedded_code(&bytes).unwrap();
    kassiber_verify::pdf::compare_pdf(&code, &bytes).unwrap();
}

/// A new export kind must choose its report type, not silently ship bare.
#[test]
fn no_export_kind_is_left_out() {
    let kinds: Vec<&str> = include_str!("../../../daemon/src/kind_order.rs")
        .lines()
        .chain(include_str!("../../../cli/src/reports.rs").lines())
        .filter_map(|line| line.trim().strip_prefix('"')?.strip_suffix("\","))
        .filter(|kind| {
            kind.starts_with("reports.export-")
                || [
                    "ui.reports.export_",
                    "ui.source_funds.export_",
                    "ui.transactions.export_",
                ]
                .iter()
                .any(|prefix| kind.starts_with(prefix))
        })
        .collect();
    assert!(kinds.len() > 30, "{kinds:?}");
    for kind in kinds
        .into_iter()
        .chain(["transactions.export", "reports.cross-check"])
    {
        assert!(kassiber_reports::verify_qr::covers(kind), "{kind}");
    }
}

#[test]
fn disabling_qr_also_omits_the_embedded_page() {
    let book = sandbox("reports");
    let file = book.path("plain.pdf");
    let output = book.machine(&[
        "reports",
        "export-pdf",
        "--no-verify-qr",
        "--file",
        file.to_str().unwrap(),
    ]);
    assert_eq!(output.code, 0, "{}", output.text());
    assert!(kassiber_verify::pdf::embedded_code(&std::fs::read(file).unwrap()).is_err());
    assert!(!book.path("plain.pdf.verify-qr.png").exists());
}

#[test]
fn file_proof_requires_a_prover_and_a_code() {
    let book = sandbox("reports");
    let file = book.path("proof.pdf");
    let args = [
        "reports",
        "export-pdf",
        "--file",
        file.to_str().unwrap(),
        "--export-proof",
    ];
    let conflict = book.machine(&[&args[..], &["--no-verify-qr"]].concat());
    assert_eq!(conflict.json()["error"]["code"], "validation");
    #[cfg(not(feature = "ledger-proof"))]
    assert_eq!(
        book.machine(&args).json()["error"]["code"],
        "proof_unavailable"
    );
    assert!(!file.exists());
}

#[test]
fn no_full_book_totals_on_a_filtered_export_or_without_its_carrier() {
    let book = sandbox("reports");
    let out = book.path("proof-refused");
    std::fs::create_dir(&out).unwrap();
    for (command, name) in [
        ("export-pdf", "full.pdf"),
        ("export-xlsx", "full.xlsx"),
        ("export-csv", "full.zip"),
    ] {
        let path = out.join(name);
        let args = [
            "reports",
            command,
            "--file",
            path.to_str().unwrap(),
            "--calculation-proof",
        ];
        for flags in [&["--wallet", "cold"][..], &["--no-verify-qr"]] {
            let refused = book.machine(&[&args[..], flags].concat());
            assert_ne!(refused.code, 0);
            assert_eq!(refused.json()["error"]["code"], "validation");
        }
        #[cfg(not(feature = "ledger-proof"))]
        {
            let unavailable = book.machine(&args);
            assert_ne!(unavailable.code, 0);
            assert_eq!(unavailable.json()["error"]["code"], "proof_unavailable");
        }
    }
    assert!(names(&out).is_empty());
}
