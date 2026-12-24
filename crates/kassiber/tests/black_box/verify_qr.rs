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
fn a_proof_needs_the_whole_book_its_code_and_the_proof_program() {
    let mut book = sandbox("reports");
    book.set("KASSIBER_PROOF_BIN", "/nonexistent/kassiber-proof");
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
            "--proof",
        ];
        for (flags, code) in [
            (&["--no-verify-qr"][..], "validation"),
            (&[], "proof_unavailable"),
        ] {
            let refused = book.machine(&[&args[..], flags].concat());
            assert_ne!(refused.code, 0);
            assert_eq!(refused.json()["error"]["code"], code);
        }
    }
    assert!(names(&out).is_empty());
}

/// Runs for real where `KASSIBER_PROOF_TEST` names the proof program.
#[test]
fn a_proven_report_opens_again_and_a_changed_one_does_not() {
    let Some(program) = std::env::var_os("KASSIBER_PROOF_TEST") else {
        return;
    };
    let mut book = sandbox("reports");
    book.set("KASSIBER_PROOF_BIN", program.to_str().unwrap());
    // The fixture holds one entry no report may total yet.
    book.with_book(true, |conn| {
        conn.execute(
            "UPDATE transactions SET excluded=1
             WHERE id IN (SELECT transaction_id FROM journal_quarantines)",
            [],
        )
        .unwrap();
    });
    let processed = book.machine(&["journals", "process"]);
    assert_eq!(processed.code, 0, "{}", processed.text());
    let out = book.path("proven");
    std::fs::create_dir(&out).unwrap();
    let filtered = out.join("filtered.pdf");
    let refused = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        filtered.to_str().unwrap(),
        "--wallet",
        "cold",
        "--proof",
    ]);
    assert_eq!(refused.json()["error"]["code"], "validation");
    let open = |companion: &[u8], file: &[u8]| {
        let frame = [&(companion.len() as u32).to_le_bytes(), companion, file].concat();
        let mut worker = book
            .command()
            .arg("--verify-report-worker")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut worker.stdin.take().unwrap(), &frame).unwrap();
        let answer = worker.wait_with_output().unwrap();
        let claims = || serde_json::from_slice::<Value>(&answer.stdout).unwrap();
        answer.status.success().then(claims)
    };
    // Naming the active book is no filter.
    let named = book.with_book(false, |conn| {
        ["context_workspace", "context_profile"].map(|key| {
            let sql = "SELECT value FROM settings WHERE key=?1";
            conn.query_row(sql, [key], |row| row.get::<_, String>(0))
                .unwrap()
        })
    });
    let named = ["--workspace", &named[0], "--profile", &named[1]];
    for (command, name, scope) in [
        ("export-pdf", "full.pdf", &named[..]),
        ("export-xlsx", "full.xlsx", &[]),
    ] {
        let path = out.join(name);
        let args = [
            "reports",
            command,
            "--file",
            path.to_str().unwrap(),
            "--proof",
        ];
        let made = book.machine(&[&args[..], scope].concat());
        assert_eq!(made.code, 0, "{}", made.text());
        let answer = made.json()["data"].clone();
        assert_eq!(answer["proof"], true);
        assert_eq!(answer["verify_qr"]["status"], "created");
        let mut file = std::fs::read(&path).unwrap();
        let companion = if name.ends_with(".pdf") {
            Vec::new()
        } else {
            std::fs::read(answer["verify_qr"]["file"].as_str().unwrap()).unwrap()
        };
        let claims = open(&companion, &file).unwrap();
        assert_eq!(claims["version"], 1);
        assert_eq!(claims["claim"]["kind"], "report");
        assert!(claims["release"].is_null(), "no release signed this build");
        assert_eq!(
            claims["checked"]["calculated_fields"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let middle = file.len() / 2;
        file[middle] ^= 1;
        assert!(open(&companion, &file).is_none());
    }
    assert_eq!(names(&out).len(), 4);

    // The name fits, the longer one of its QR image does not.
    let long = out.join(format!("{}.xlsx", "n".repeat(245)));
    let lost = book.machine(&[
        "reports",
        "export-xlsx",
        "--file",
        long.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(lost.json()["error"]["code"], "proof_not_saved");
    assert_eq!(names(&out).len(), 4);

    // The desktop leaves names out by default. The totals stay the same.
    let kinds = ["ui.reports.export_csv", "ui.reports.export_xlsx"];
    let requests: Vec<Value> = kinds
        .iter()
        .map(|kind| {
            json!({"request_id": kind, "kind": kind, "args": {"privacy_mode": true, "proof": true}})
        })
        .collect();
    let exports = book.path("exports/reports");
    for line in &book.daemon(&requests)[..kinds.len()] {
        let answer: Value = serde_json::from_str(line).unwrap();
        let data = &answer["data"];
        let name = data["filename"]
            .as_str()
            .unwrap_or_else(|| panic!("{line}"));
        let file = std::fs::read(exports.join(name)).unwrap();
        let companion = std::fs::read(data["verify_qr"]["file"].as_str().unwrap()).unwrap();
        let claims = open(&companion, &file).unwrap();
        assert_eq!(claims["claim"]["kind"], "report");
    }
}
