//! Check codes on real exports: the binary writes them beside its files, and
//! the public verifier's own code reads them back. Every child runs under the
//! test egress guard. The wallet history tests relax it only for their
//! own loopback Electrum server.

#[path = "verify_qr/wallet_history.rs"]
mod wallet_history;

use std::path::{Path, PathBuf};

use kassiber_verify::{decode_qr, export::ExportCheck};
use serde_json::{json, Value};

use crate::ai_tools::sandbox;
use crate::support::{Live, Sandbox};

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

/// Gives `book` the proof program that `KASSIBER_PROOF_TEST` names. Without
/// one the tests that make real proofs do nothing.
fn prover(book: &mut Sandbox) -> bool {
    let program = std::env::var("KASSIBER_PROOF_TEST");
    program.is_ok_and(|path| {
        book.set("KASSIBER_PROOF_BIN", path);
        true
    })
}

/// What the desktop's checker says about a file and its QR image, if any.
fn open(book: &Sandbox, companion: &[u8], file: &[u8]) -> Value {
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
    assert!(answer.status.success());
    serde_json::from_slice(&answer.stdout).unwrap()
}

#[test]
fn a_proven_report_opens_again_and_a_changed_one_does_not() {
    let mut book = sandbox("reports");
    if !prover(&mut book) {
        return;
    }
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
        let claims = open(&book, &companion, &file);
        assert_eq!(claims["version"], 2);
        assert_eq!(claims["claim"]["kind"], "report");
        let rows = &claims["checked"]["financial_rows"];
        if companion.is_empty() {
            assert_eq!(rows["transactions"], 3);
            assert_eq!(rows["flows_by_asset"], 2);
            assert_eq!(claims["result"]["figures"].as_array().unwrap().len(), 32);
        } else {
            assert!(rows.is_null() && claims["result"]["figures"].is_null());
        }
        // Null only while nobody has signed the list this build carries.
        let key = "SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M";
        let signer = (!kassiber_verify::proof::SIGNATURE.is_empty()).then_some(key);
        assert_eq!(claims["signed_by"].as_str(), signer);
        assert_eq!(
            claims["checked"]["calculated_fields"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let middle = file.len() / 2;
        file[middle] ^= 1;
        assert_eq!(open(&book, &companion, &file)["invalid"], true);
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

    // A checker without the proof program says nothing against the file.
    let file = std::fs::read(out.join("full.pdf")).unwrap();
    book.set("KASSIBER_PROOF_BIN", "/nonexistent/kassiber-proof");
    assert_eq!(open(&book, &[], &file)["unfinished"], true);
}

fn hold_proof(book: &mut Sandbox) -> PathBuf {
    let release = book.path("release-proof");
    book.set(
        "KASSIBER_RUST_TEST_PROOF_WAIT_RELEASE",
        release.to_str().unwrap(),
    );
    release
}

/// The desktop leaves names out by default. The three totals are still
/// compared, and the proof is made beside everything else.
#[test]
fn a_desktop_proof_leaves_the_daemon_free_and_ends_with_a_lock() {
    let mut book = german_book();
    if !prover(&mut book) {
        return;
    }
    let release = hold_proof(&mut book);
    let exports = book.path("exports/reports");
    let mut desk = Live::start(&book);
    let export = |desk: &mut Live, id: &str, kind: &str| {
        let args = json!({"privacy_mode": true, "proof": true});
        desk.write(&json!({"request_id": id, "kind": kind, "args": args}));
    };
    for kind in [
        "ui.reports.export_pdf",
        "ui.reports.export_xlsx",
        "ui.reports.export_csv",
    ] {
        export(&mut desk, "made", kind);
        desk.write(&json!({"request_id": "read", "kind": "status"}));
        export(&mut desk, "second", kind);
        let [read, second] = replies(&mut desk, ["read", "second"]);
        assert!(read["error"].is_null(), "{read}");
        assert_eq!(second["error"]["code"], "proof_busy", "{second}");
        // Another window saves something the report does not depend on.
        book.with_book(true, |conn| {
            conn.execute("INSERT INTO settings(key,value) VALUES(?1,'')", [kind])
                .unwrap();
        });
        std::fs::write(&release, []).unwrap();
        let made = response(&mut desk);
        std::fs::remove_file(&release).unwrap();
        assert_eq!(made["request_id"], "made");
        let data = &made["data"];
        let name = data["filename"]
            .as_str()
            .unwrap_or_else(|| panic!("{made}"));
        let file = std::fs::read(exports.join(name)).unwrap();
        let companion = match kind {
            "ui.reports.export_pdf" => vec![],
            _ => std::fs::read(data["verify_qr"]["file"].as_str().unwrap()).unwrap(),
        };
        let claims = open(&book, &companion, &file);
        assert_eq!(claims["checked"]["amounts"], json!(GERMAN), "{claims}");
        // Germany taxes what a paid fee realizes. The report's totals do not
        // hold it, and the check says so.
        assert_eq!(claims["checked"]["fees"], "1.47");
        // Only the PDF is compared with the German form too.
        let forms = claims["checked"]["forms"].as_array().map_or(0, Vec::len);
        assert_eq!(forms, if companion.is_empty() { 3 } else { 0 }, "{claims}");
        if companion.is_empty() {
            let rows = &claims["checked"]["financial_rows"];
            assert_eq!(rows["all_disposals"], 4);
            assert_eq!(rows["transactions"], 7);
            assert!(rows["p23_disposals"].as_u64().unwrap() >= 8);
            assert!(!claims.to_string().contains("Savings"));
        }
    }
    let before = names(&exports);
    export(&mut desk, "late", "ui.reports.export_pdf");
    desk.write(&json!({"request_id": "lock", "kind": "daemon.lock"}));
    let [late, lock] = replies(&mut desk, ["late", "lock"]);
    assert_eq!(late["error"]["code"], "proof_stopped", "{late}");
    assert_eq!(lock["data"]["locked"], true, "{lock}");
    assert_eq!(names(&exports), before);
}

fn response(desk: &mut Live) -> Value {
    serde_json::from_str(&desk.read()).unwrap()
}

fn replies(desk: &mut Live, ids: [&str; 2]) -> [Value; 2] {
    let mut pair = [response(desk), response(desk)];
    if pair[0]["request_id"] == ids[1] {
        pair.swap(0, 1);
    }
    for (reply, id) in pair.iter().zip(ids) {
        assert_eq!(reply["request_id"], id, "{pair:?}");
    }
    pair
}

fn report_scope(book: &Sandbox) -> Value {
    book.with_book(true, |conn| {
        conn.query_row("SELECT workspace_id,id FROM profiles LIMIT 1", [], |row| {
            Ok(json!({"workspace_id":row.get::<_,String>(0)?, "profile_id":row.get::<_,String>(1)?}))
        }).unwrap()
    })
}

#[test]
fn a_background_proof_requires_scope_and_only_accepts_local_reports() {
    let book = german_book();
    let mut desk = Live::start(&book);
    let scope = report_scope(&book);
    let pdf = "ui.reports.export_pdf";
    for args in [
        json!({"export":pdf,"options":{"proof":true}}),
        json!({"expected_scope":scope,"export":pdf,"options":{"proof":false}}),
        json!({"expected_scope":scope,"export":pdf,"options":{"proof":true,"file":"other.pdf"}}),
        json!({"expected_scope":scope,"export":pdf,"options":{"proof":true,"year":2024}}),
        json!({"expected_scope":scope,"export":"ui.source_funds.export_pdf","options":{"proof":true}}),
    ] {
        desk.write(&json!({"request_id":"reject","kind":"ui.reports.prepare_proof","args":args}));
        let reply = response(&mut desk);
        assert_eq!(reply["error"]["code"], "validation", "{reply}");
    }
    assert!(!book.path("exports/reports").exists());
}

fn background() -> Option<(Sandbox, Live, Value)> {
    background_for(german_book())
}

fn held_background() -> Option<(Sandbox, Live, Value, PathBuf)> {
    let mut book = german_book();
    let release = hold_proof(&mut book);
    let (book, desk, save) = background_for(book)?;
    Some((book, desk, save, release))
}

fn background_for(mut book: Sandbox) -> Option<(Sandbox, Live, Value)> {
    if !prover(&mut book) {
        return None;
    }
    let scope = report_scope(&book);
    let mut desk = Live::start(&book);
    start_preparation(&mut desk, &scope);
    let save = json!({"request_id":"save","kind":"ui.reports.export_pdf","args":{
        "expected_scope":scope,"privacy_mode":true,"proof":true,"proof_preview":"prep"}});
    Some((book, desk, save))
}

fn start_preparation(desk: &mut Live, scope: &Value) {
    desk.write(
        &json!({"request_id":"prep", "kind":"ui.reports.prepare_proof",
        "args":{"expected_scope":scope,"export":"ui.reports.export_pdf",
        "options":{"privacy_mode":true,"proof":true}}}),
    );
}

fn assert_ready(reply: &Value) {
    assert_eq!(reply["request_id"], "prep", "{reply}");
    assert!(reply["error"].is_null(), "{reply}");
    assert_eq!(reply["data"], json!({"ready":true}), "{reply}");
}

#[test]
fn a_background_proof_rejects_corrected_report_text_before_save() {
    let mut book = demo_book("at", ROWS);
    if !prover(&mut book) {
        return;
    }
    let scope = report_scope(&book);
    let mut desk = Live::start(&book);
    let kind = "ui.reports.export_austrian_e1kv_pdf";
    for (id, edit) in [
        (
            "reference",
            "UPDATE transactions SET external_id='Corrected reference' WHERE external_id='a6'",
        ),
        ("rename", "UPDATE workspaces SET label='Corrected name'"),
    ] {
        desk.write(&json!({"request_id":id, "kind":"ui.reports.prepare_proof",
            "args":{"expected_scope":scope,"export":kind,"options":{"proof":true,"year":2024}}}));
        let reply = response(&mut desk);
        assert_eq!(reply["request_id"], id, "{reply}");
        assert_eq!(reply["data"], json!({"ready":true}), "{reply}");
        book.with_book(false, |conn| assert_eq!(conn.execute(edit, []).unwrap(), 1));
        desk.write(
            &json!({"request_id":format!("save-{id}"),"kind":kind,"args":{
            "expected_scope":scope,"proof":true,"year":2024,"proof_preview":id}}),
        );
        let answer = response(&mut desk);
        assert_eq!(answer["error"]["code"], "proof_stale", "{edit} {answer}");
        assert!(!book.path("exports/reports").exists());
    }
}

#[test]
fn a_background_proof_can_finish_before_publication() {
    let Some((book, mut desk, save)) = background() else {
        return;
    };
    let start = std::time::Instant::now();
    desk.write(&json!({"request_id":"read","kind":"status"}));
    // The main loop and preparation worker can reply in either order.
    let mut replies = [(); 2].map(|_| (response(&mut desk), start.elapsed()));
    if replies[0].0["request_id"] == "prep" {
        replies.swap(0, 1);
    }
    let [(read, status_time), (prep, proof_time)] = replies;
    assert_eq!(read["request_id"], "read", "{read}");
    assert!(read["error"].is_null(), "{read}");
    assert_ready(&prep);
    eprintln!("Status during proof took {status_time:?}");
    eprintln!("Background generation and check took {proof_time:?}");
    let exports = book.path("exports/reports");
    assert!(!exports.exists());
    // A rejected Save for an older selection must leave this one usable.
    let mut old = save.clone();
    old["args"]["proof_preview"] = json!("old");
    old["args"]["expected_scope"]["profile_id"] = json!("another-book");
    desk.write(&old);
    assert_eq!(response(&mut desk)["error"]["code"], "stale_context");
    let start = std::time::Instant::now();
    desk.write(&save);
    let answer = response(&mut desk);
    eprintln!("Recheck and publication took {:?}", start.elapsed());
    assert_eq!(answer["request_id"], "save", "{answer}");
    let name = answer["data"]["filename"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"));
    let file = std::fs::read(exports.join(name)).unwrap();
    let claims = open(&book, &[], &file);
    assert_eq!(claims["checked"]["amounts"], json!(GERMAN), "{claims}");
    assert_eq!(claims["checked"]["financial_rows"]["transactions"], 7);
    assert!(!claims.to_string().contains("Savings"));
    desk.write(&save);
    assert_eq!(response(&mut desk)["error"]["code"], "proof_stale");
}

#[test]
fn a_background_proof_can_be_claimed_while_running() {
    let Some((book, mut desk, save, release)) = held_background() else {
        return;
    };
    desk.write(&save);
    desk.write(
        &json!({"request_id":"cancel","kind":"ui.reports.proof.cancel","args":{"id":"prep"}}),
    );
    let cancel = response(&mut desk);
    assert_eq!(cancel["request_id"], "cancel", "{cancel}");
    assert!(cancel["error"].is_null(), "{cancel}");
    assert!(!book.path("exports/reports").exists());
    std::fs::write(release, []).unwrap();
    let [prep, saved] = replies(&mut desk, ["prep", "save"]);
    assert_ready(&prep);
    let name = saved["data"]["filename"]
        .as_str()
        .unwrap_or_else(|| panic!("{saved}"));
    assert!(book.path("exports/reports").join(name).is_file());
}

#[test]
fn a_background_proof_dismissal_stops_the_job_and_retires_its_ticket() {
    let Some((book, mut desk, save, _)) = held_background() else {
        return;
    };
    desk.write(
        &json!({"request_id":"cancel","kind":"ui.reports.proof.cancel","args":{"id":"prep"}}),
    );
    let [prep, cancel] = replies(&mut desk, ["prep", "cancel"]);
    assert_eq!(prep["error"]["code"], "proof_stopped", "{prep}");
    assert!(cancel["error"].is_null(), "{cancel}");
    desk.write(&save);
    assert_eq!(response(&mut desk)["error"]["code"], "proof_stale");
    assert!(!book.path("exports/reports").exists());
}

#[test]
fn a_background_proof_rejects_changed_disclosure() {
    let Some((book, mut desk, mut save, _)) = held_background() else {
        return;
    };
    save["args"]["privacy_mode"] = json!(false);
    desk.write(&save);
    let [prep, rejected] = replies(&mut desk, ["prep", "save"]);
    assert_eq!(prep["error"]["code"], "proof_stopped", "{prep}");
    assert_eq!(rejected["error"]["code"], "proof_stale", "{rejected}");
    assert!(!book.path("exports/reports").exists());
}

#[test]
fn a_background_proof_is_retired_when_save_is_rejected_before_dispatch() {
    let Some((book, mut desk, save)) = background() else {
        return;
    };
    assert_ready(&response(&mut desk));
    // Both scope and sync checks run before the report handler. A failed
    // Save still consumes its own ticket, never a different selection.
    let mut rejected = save.clone();
    rejected["args"]["expected_scope"]["profile_id"] = json!("another-book");
    desk.write(&rejected);
    let reply = response(&mut desk);
    assert_eq!(reply["error"]["code"], "stale_context", "{reply}");
    desk.write(&save);
    let reply = response(&mut desk);
    assert_eq!(reply["error"]["code"], "proof_stale", "{reply}");
    assert!(!book.path("exports/reports").exists());
}

#[test]
fn a_background_proof_rejected_during_sync_cannot_be_saved_afterwards() {
    let mut book = german_book();
    book.set("KASSIBER_RUST_TEST_JOURNAL_WAIT_PHASE", "storing");
    let Some((book, mut desk, save)) = background_for(book) else {
        return;
    };
    assert_ready(&response(&mut desk));
    desk.write(&json!({"request_id":"sync","kind":"ui.journals.process","args":{}}));
    loop {
        let progress = response(&mut desk);
        assert_eq!(
            progress["kind"], "ui.journals.process.progress",
            "{progress}"
        );
        if progress["data"]["phase"] == "storing" {
            break;
        }
    }
    desk.write(&save);
    let busy = response(&mut desk);
    assert_eq!(
        busy["error"]["code"], "project_operation_in_progress",
        "{busy}"
    );

    // Cancel the paused sync so it cannot change the book revision and
    // invalidate the ticket on its own.
    desk.write(
        &json!({"request_id":"cancel","kind":"test.freshness.request.cancel",
        "args":{"target_request_id":"sync"}}),
    );
    let [cancel, sync] = replies(&mut desk, ["cancel", "sync"]);
    assert_eq!(cancel["data"]["cancelled"], true, "{cancel}");
    assert_eq!(sync["error"]["code"], "cancelled", "{sync}");
    desk.write(&save);
    let reply = response(&mut desk);
    assert_eq!(reply["error"]["code"], "proof_stale", "{reply}");
    assert!(!book.path("exports/reports").exists());
}

#[test]
fn onboarding_another_book_retires_the_previous_proof() {
    let Some((book, mut desk, _, _)) = held_background() else {
        return;
    };
    let created = replace_book(
        &mut desk,
        "ui.onboarding.complete",
        json!({"workspace_label":"Second","profile_label":"New book","backend_setup_mode":"skip"}),
    );
    assert_eq!(created["existing_installation"], true, "{created}");
    desk.write(&json!({"request_id":"check","kind":"status"}));
    let status = response(&mut desk);
    assert_eq!(status["data"]["current_profile"], "New book", "{status}");
    assert!(!book.path("exports/reports").exists());
}

#[test]
fn selecting_an_existing_project_retires_the_old_books_proof() {
    let Some((book, mut desk, _, _)) = held_background() else {
        return;
    };
    // Adding an unselected project leaves the current book open.
    desk.write(&json!({"request_id":"create","kind":"ui.projects.create",
        "args":{"name":"Next","select":false}}));
    let created = response(&mut desk);
    assert_eq!(created["data"]["project"]["id"], "next", "{created}");

    let selected = replace_book(
        &mut desk,
        "ui.projects.select",
        json!({"project_id":"next"}),
    );
    assert_eq!(selected["project"]["id"], "next", "{selected}");
    assert!(!book.path("exports/reports").exists());
}

// Book replacement joins the old worker before reporting success.
fn replace_book(desk: &mut Live, kind: &str, args: Value) -> Value {
    desk.write(&json!({"request_id":"replace","kind":kind,"args":args}));
    let stopped = response(desk);
    assert_eq!(stopped["request_id"], "prep", "{stopped}");
    assert_eq!(stopped["error"]["code"], "proof_stopped", "{stopped}");
    let reply = response(desk);
    assert_eq!(reply["request_id"], "replace", "{reply}");
    assert_eq!(reply["kind"], kind, "{reply}");
    assert!(reply["error"].is_null(), "{reply}");
    reply["data"].clone()
}

#[test]
fn encryption_passphrase_rotation_and_restore_stop_the_old_proof_worker() {
    let Some((book, mut desk, save, _)) = held_background() else {
        return;
    };
    let auth = json!({"passphrase_secret":"synthetic book passphrase"});
    replace_book(
        &mut desk,
        "ui.secrets.init",
        json!({
            "auth_response":auth,"migrate_credentials":false
        }),
    );
    let scope = &save["args"]["expected_scope"];
    let rotated = "synthetic replacement passphrase";
    start_preparation(&mut desk, scope);
    replace_book(
        &mut desk,
        "ui.secrets.change_passphrase",
        json!({
            "auth_response":auth,"new_passphrase_secret":rotated
        }),
    );
    let dir = tempfile::tempdir().unwrap();
    let mut args = json!({"path":dir.path().join("test.kassiber"),
        "backup_passphrase_secret":"synthetic archive passphrase"});
    desk.write(&json!({"request_id":"export","kind":"ui.backup.export","args":args}));
    let exported = response(&mut desk);
    assert!(exported["error"].is_null(), "{exported}");
    args["database_passphrase_secret"] = json!(rotated);
    desk.write(&json!({"request_id":"preview","kind":"ui.backup.preview","args":args}));
    let preview = response(&mut desk);
    let token = preview["data"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("{preview}"));
    start_preparation(&mut desk, scope);
    replace_book(
        &mut desk,
        "ui.backup.apply",
        json!({"token":token,"confirm":"RESTORE"}),
    );
    assert!(!book.path("exports/reports").exists());
}

#[test]
fn a_background_proof_is_discarded_on_lock_even_after_verification() {
    let Some((book, mut desk, save)) = background() else {
        return;
    };
    assert_ready(&response(&mut desk));
    desk.write(&json!({"request_id":"lock", "kind":"daemon.lock"}));
    let lock = response(&mut desk);
    assert_eq!(lock["request_id"], "lock", "{lock}");
    assert_eq!(lock["data"]["locked"], true, "{lock}");
    desk.write(&json!({"request_id":"unlock", "kind":"daemon.unlock"}));
    let unlock = response(&mut desk);
    assert_eq!(unlock["request_id"], "unlock", "{unlock}");
    assert_eq!(unlock["data"]["unlocked"], true, "{unlock}");
    desk.write(&save);
    let rejected = response(&mut desk);
    assert_eq!(rejected["request_id"], "save", "{rejected}");
    assert_eq!(rejected["error"]["code"], "proof_stale", "{rejected}");
    assert!(!book.path("exports/reports").exists());
}

/// Even identical totals must not publish the old snapshot.
#[test]
fn a_background_proof_cannot_publish_after_journal_replacement() {
    let Some((book, mut desk, save)) = background() else {
        return;
    };
    assert_ready(&response(&mut desk));
    // Reprocess the very same inputs. Only the processing identity changes.
    desk.write(&json!({"request_id":"new", "kind":"ui.journals.process", "args":{}}));
    loop {
        let updated: Value = serde_json::from_str(&desk.read()).unwrap();
        assert_eq!(updated["request_id"], "new", "{updated}");
        if updated["kind"] != "ui.journals.process.progress" {
            assert_eq!(updated["kind"], "ui.journals.process", "{updated}");
            assert!(updated["error"].is_null(), "{updated}");
            break;
        }
    }
    desk.write(&save);
    let answer: Value = serde_json::from_str(&desk.read()).unwrap();
    assert_eq!(answer["error"]["code"], "proof_stale", "{answer}");
    assert!(!book.path("exports/reports").exists());
}

/// The form an Austrian hands in is about one year. Its proof says nothing
/// about the others, and it holds the very figures the form command prints.
#[test]
fn the_austrian_form_is_proven_for_its_own_year() {
    let mut book = demo_book("at", ROWS);
    if !prover(&mut book) {
        return;
    }
    let export = |year: &str, name: &str| {
        let path = book.path(name);
        let args = ["reports", "export-austrian-e1kv-pdf", "--year", year];
        let file = ["--file", path.to_str().unwrap(), "--proof"];
        (book.machine(&[&args[..], &file].concat()), path)
    };
    let mut seen = Vec::new();
    // The year is read as in an export without a proof.
    for year in ["2023", " 2024 ", "2025"] {
        let (made, path) = export(year, &format!("form-{}.pdf", year.trim()));
        assert_eq!(made.code, 0, "{}", made.text());
        assert_eq!(made.json()["data"]["proof"], true);
        let mut file = std::fs::read(&path).unwrap();
        let claims = open(&book, &[], &file);
        let number: i64 = year.trim().parse().unwrap();
        assert_eq!(claims["claim"]["year"], number, "{claims}");
        let years = claims["result"]["years"].as_array().unwrap();
        assert_eq!(years.len(), 1);
        let mut keys: Vec<_> = years[0].as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["form", "year"], "nothing else leaves the proof");
        let shown = &claims["checked"]["forms"];
        assert_eq!(shown[0]["year"], number);
        let printed = book.machine(&["reports", "austrian-e1kv", "--year", year]);
        let printed = printed.json()["data"]["kennzahl_totals"].clone();
        for field in shown[0]["fields"].as_array().unwrap() {
            let amount = field[1].as_str().unwrap().replace([',', '.'], "");
            let cents = &printed[field[0].as_str().unwrap()]["amount_eur_cents"];
            assert_eq!(amount.parse::<i64>().unwrap(), cents.as_i64().unwrap());
        }
        seen.push(shown[0]["fields"].clone());
        let middle = file.len() / 2;
        file[middle] ^= 1;
        assert_eq!(open(&book, &[], &file)["invalid"], true);
    }
    assert!(seen[0] != seen[1] && seen[1] != seen[2]);
    // The form had no fields for crypto assets yet.
    let (early, path) = export("2021", "early.pdf");
    let error = &early.json()["error"];
    assert_eq!(error["code"], "proof_input_refused");
    assert!(error["message"].as_str().unwrap().contains("since 2022"));
    assert!(!path.exists());
    let (nothing, path) = export("2026", "empty.pdf");
    assert_eq!(nothing.json()["error"]["code"], "proof_input_refused");
    assert!(!path.exists());
}

/// Germany states what was sold within a year, with its costs, and income.
#[test]
fn the_german_form_holds_short_sales_and_income() {
    let mut book = demo_book(
        "de",
        "date,txid,direction,asset,amount,fee,fiat_rate,kind,description
2022-03-04T10:00:00Z,a1,inbound,BTC,0.50000000,0,36120.50,buy,Bought
2024-02-20T10:00:00Z,a2,outbound,BTC,0.50000000,0,48000.00,sell,Held for long
2024-03-01T10:00:00Z,a3,inbound,BTC,0.20000000,0,57000.00,buy,Bought
2024-09-14T10:00:00Z,a4,outbound,BTC,0.10000000,0.0001,54321.10,sell,Sold soon
2024-10-02T10:00:00Z,a5,inbound,BTC,0.00500000,0,55000.00,staking,Earned
",
    );
    if !prover(&mut book) {
        return;
    }
    let path = book.path("german.pdf");
    let file = path.to_str().unwrap();
    let made = book.machine(&["reports", "export-pdf", "--file", file, "--proof"]);
    assert_eq!(made.code, 0, "{}", made.text());
    let claims = open(&book, &[], &std::fs::read(&path).unwrap());
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(rows["income"], 1);
    assert_eq!(rows["income_sections"], 1);
    assert_eq!(rows["all_disposals"], 2);
    assert_eq!(rows["anlage_so"], 1);
    assert!(rows["year_end_holdings"].is_u64());
    let form = claims["checked"]["forms"][0].clone();
    assert_eq!(form["year"], 2024, "{claims}");
    let field = |name: &str| {
        let fields = form["fields"].as_array().unwrap();
        let found = fields.iter().find(|field| field[0] == name).unwrap();
        let amount = found[1].as_str().unwrap();
        let amount = amount.replace(',', "").replace('\u{2212}', "-");
        amount.parse::<f64>().unwrap()
    };
    // The sale of 0.1 BTC and the 0.0001 its fee cost.
    assert!((field("proceeds") - 5437.54).abs() < 0.02, "{form}");
    assert!((field("cost_basis") - 5705.70).abs() < 0.02, "{form}");
    assert!((field("expenses") - 5.43).abs() < 0.02, "{form}");
    assert_eq!(field("services"), 275.0);
    assert_eq!(field("mining"), 0.0);
    assert!((field("gain_loss") + 273.59).abs() < 0.03, "{form}");
}

const GERMAN: [&str; 3] = ["28,932.19", "15,531.82", "13,397.46"];

#[test]
fn us_form_8949_and_schedule_d_use_the_same_sales_and_receipts() {
    let mut book = demo_book(
        "us",
        "date,txid,direction,asset,amount,fee,fiat_rate,kind,description
2023-02-20T10:00:00Z,a1,inbound,BTC,0.30000000,0,18000.00,buy,Bought
2024-02-22T10:00:00Z,a2,outbound,BTC,0.10000000,0,48000.00,sell,Long
2025-03-01T10:00:00Z,a3,inbound,BTC,0.20000000,0,57000.00,buy,Bought
2025-09-14T10:00:00Z,a4,outbound,BTC,0.30000000,0,54321.10,sell,Mixed
2025-10-02T10:00:00Z,a5,inbound,BTC,0.00500000,0,55000.00,staking,Earned
",
    );
    if !prover(&mut book) {
        return;
    }
    let path = book.path("us.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{}", made.text());
    let claims = open(&book, &[], &std::fs::read(path).unwrap());
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(rows["form_8949"], 3, "{claims}");
    assert_eq!(rows["schedule_d"], 2);
    assert_eq!(rows["us_income"], 1);
    let mut desk = Live::start(&book);
    desk.write(
        &json!({"request_id":"private","kind":"ui.reports.export_pdf",
        "args":{"privacy_mode":true,"proof":true}}),
    );
    let exported: Value = serde_json::from_str(&desk.read()).unwrap();
    let name = exported["data"]["filename"]
        .as_str()
        .unwrap_or_else(|| panic!("{exported}"));
    let file = std::fs::read(book.path("exports/reports").join(name)).unwrap();
    let private = open(&book, &[], &file);
    assert_eq!(private["checked"]["financial_rows"], *rows, "{private}");
    assert!(!private.to_string().contains("Savings"));
}

#[test]
fn schedule_british_boxes_matches_and_pools() {
    let mut book = demo_book("gb", ROWS);
    if !prover(&mut book) {
        return;
    }
    let path = book.path("full.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{}", made.text());
    let bytes = std::fs::read(path).unwrap();
    let claims = open(&book, &[], &bytes);
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(rows["all_disposals"], 4, "{claims}");
    assert_eq!(rows["transactions"], 7);
    assert_eq!(rows["holdings_by_wallet"], 1);
    assert!(rows["balance_history"].as_u64().unwrap() >= 40);
    assert_eq!(rows["gb_sa108"], 3, "{rows}");
    assert_eq!(rows["gb_years"], 3);
    assert_eq!(rows["gb_rate_split"], 1);
    assert_eq!(rows["gb_computations"], 4);
    assert!(rows["gb_matches"].as_u64().unwrap() >= 4);
    assert!(rows["gb_pools"].as_u64().unwrap() >= 3);
    if let Some(dir) = std::env::var_os("KASSIBER_FINANCIAL_SAMPLE") {
        std::fs::write(Path::new(&dir).join("Kassiber-Demo.pdf"), bytes).unwrap();
    }
}

#[test]
fn proof_pdf_preserves_eleven_places_for_income_and_disposals() {
    let mut book = demo_book_with_scope(
        "generic",
        "crypto",
        "date,txid,direction,asset,amount,fee,fiat_rate,kind,description
2025-06-01T10:00:00Z,a1,inbound,ETH,1000000.00000000001,0,1,staking,Earned
2025-06-02T10:00:00Z,a2,outbound,ETH,1000000.00000000001,0,2,sell,Sold
",
    );
    if !prover(&mut book) {
        return;
    }
    let path = book.path("capital.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{}", made.text());
    let claims = open(&book, &[], &std::fs::read(path).unwrap());
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(rows["income"], 1, "{claims}");
    assert_eq!(rows["all_disposals"], 1, "{claims}");
}

#[test]
fn proof_pdf_keeps_exact_income_basis_in_holdings_and_history() {
    let mut book = demo_book(
        "generic",
        "date,txid,direction,asset,amount,fee,fiat_rate,kind,description
2025-06-01T10:00:00Z,a1,inbound,BTC,1,0,2.67499999999999999,staking,Earned
",
    );
    if !prover(&mut book) {
        return;
    }
    let path = book.path("receipt.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{}", made.text());
    let claims = open(&book, &[], &std::fs::read(path).unwrap());
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(rows["income"], 1, "{claims}");
    assert_eq!(rows["holdings_by_wallet"], 1, "{claims}");
    assert_eq!(rows["holdings_by_account"], 1, "{claims}");
    assert!(rows["balance_history"].as_u64().unwrap() > 0);
}

#[test]
fn proof_pdf_keeps_exact_fiat_through_disposal_rounding() {
    let mut book = demo_book(
        "generic",
        "date,txid,direction,asset,amount,fee,fiat_rate,kind,description
2025-06-01T10:00:00Z,a1,inbound,BTC,1,0,1,buy,Bought
2025-06-02T10:00:00Z,a2,outbound,BTC,1,0,2.67499999999999999,sell,Sold
",
    );
    if !prover(&mut book) {
        return;
    }
    // The stored REAL rounds to 2.68. The ledger and printed row must
    // agree on 2.67, including in the grouped and overall totals.
    let path = book.path("disposal.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{}", made.text());
    let claims = open(&book, &[], &std::fs::read(path).unwrap());
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(
        claims["checked"]["amounts"],
        json!(["2.67", "1.00", "1.67"]),
        "{claims}"
    );
    assert_eq!(rows["all_disposals"], 1, "{claims}");
    assert_eq!(rows["disposals_by_wallet"], 1, "{claims}");
}

#[test]
fn proof_pdf_keeps_the_exact_cached_quote_through_display_rounding() {
    let mut book = demo_book(
        "de",
        "date,txid,direction,asset,amount,fee,fiat_rate,description
2024-06-01T10:00:00Z,a1,inbound,BTC,2,0,1,Bought
2024-06-02T10:00:00Z,a2,outbound,BTC,1,0,2,Sold
",
    );
    if !prover(&mut book) {
        return;
    }
    // One BTC remains. Rounding the binary float's shortest decimal would
    // print 2.68, while the exact quote used by the guest rounds to 2.67.
    book.sql("INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at)
              VALUES ('BTC-EUR','2024-06-11T10:00:00Z',2.675,'2.67499999999999999','manual','2024-06-11T10:00:00Z')");
    let path = book.path("quote.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{}", made.text());
    let claims = open(&book, &[], &std::fs::read(path).unwrap());
    let rows = &claims["checked"]["financial_rows"];
    assert_eq!(rows["holdings_by_wallet"], 1, "{claims}");
    assert!(rows["balance_history"].as_u64().unwrap() > 0);
}

fn verify_schedule(country: &str, tables: &[&str]) {
    let mut book = demo_book(
        country,
        "date,txid,direction,asset,amount,fee,fiat_rate,kind,description
2023-02-20T10:00:00Z,a1,inbound,BTC,0.30000000,0,18000.00,buy,Bought
2024-02-22T10:00:00Z,a2,outbound,BTC,0.10000000,0,15000.00,sell,Loss
2025-03-01T10:00:00Z,a3,inbound,BTC,0.20000000,0,57000.00,buy,Bought
2025-09-14T10:00:00Z,a4,outbound,BTC,0.30000000,0,54321.10,sell,Mixed
2025-10-02T10:00:00Z,a5,inbound,BTC,0.00500000,0,55000.00,staking,Earned
",
    );
    if !prover(&mut book) {
        return;
    }
    let path = book.path("full.pdf");
    let made = book.machine(&[
        "reports",
        "export-pdf",
        "--file",
        path.to_str().unwrap(),
        "--proof",
    ]);
    assert_eq!(made.code, 0, "{country} {}", made.text());
    let bytes = std::fs::read(path).unwrap();
    let claims = open(&book, &[], &bytes);
    let rows = &claims["checked"]["financial_rows"];
    for table in tables {
        assert!(
            rows[table].as_u64().is_some_and(|n| n > 0),
            "{country} {table} {claims}"
        );
    }
    if let Some(dir) = std::env::var_os("KASSIBER_FINANCIAL_SAMPLE") {
        std::fs::write(Path::new(&dir).join(format!("{country}.pdf")), bytes).unwrap();
    }
    let mut desk = Live::start(&book);
    desk.write(&json!({"request_id":"private","kind":"ui.reports.export_pdf","args":{"privacy_mode":true,"proof":true}}));
    let exported: Value = serde_json::from_str(&desk.read()).unwrap();
    let name = exported["data"]["filename"]
        .as_str()
        .unwrap_or_else(|| panic!("{exported}"));
    let file = std::fs::read(book.path("exports/reports").join(name)).unwrap();
    let private = open(&book, &[], &file);
    assert_eq!(private["checked"]["financial_rows"], *rows, "{private}");
    assert!(!private.to_string().contains("Savings"));
}

#[test]
fn schedule_spain() {
    verify_schedule(
        "es",
        &[
            "es_transmisiones",
            "es_casilla_1804",
            "es_casilla_1804_totals",
            "es_perdidas_pendientes",
            "es_integracion_ahorro",
            "es_rendimientos",
            "es_casillas_rendimientos",
        ],
    );
}
#[test]
fn schedule_japan() {
    verify_schedule(
        "jp",
        &[
            "jp_keisansho",
            "jp_income_receipts",
            "jp_disposals",
            "jp_return",
        ],
    );
}
#[test]
fn schedule_ireland() {
    verify_schedule(
        "ie",
        &[
            "ie_cg1",
            "ie_rate_lines",
            "ie_payments",
            "ie_disposals",
            "ie_income",
        ],
    );
}
#[test]
fn schedule_switzerland() {
    verify_schedule(
        "ch",
        &[
            "wertschriften",
            "wertschriften_total",
            "ks36",
            "ch_income",
            "ch_disposals",
        ],
    );
}

const ROWS: &str = "date,txid,direction,asset,amount,fee,fiat_rate,description
2022-03-04T10:00:00Z,a1,inbound,BTC,0.50000000,0,36120.50,Bought
2022-09-12T10:00:00Z,a2,inbound,BTC,0.25000000,0,21890.10,Bought
2023-05-02T10:00:00Z,a3,outbound,BTC,0.10000000,0.00001,25480.30,Sold
2023-11-20T10:00:00Z,a4,inbound,BTC,0.12000000,0,34100.00,Bought
2024-03-14T10:00:00Z,a5,outbound,BTC,0.20000000,0.00001,66900.75,Sold
2024-12-05T10:00:00Z,a6,outbound,BTC,0.05000000,0.00001,96400.20,Sold
2025-07-14T10:00:00Z,a7,outbound,BTC,0.08000000,0.00001,102300.00,Sold
";

/// Seven rows with network fees, which Germany and Britain count as sales.
fn german_book() -> Sandbox {
    demo_book("de", ROWS)
}

fn demo_book(country: &str, rows: &str) -> Sandbox {
    demo_book_with_scope(country, "bitcoin", rows)
}

fn demo_book_with_scope(country: &str, scope: &str, rows: &str) -> Sandbox {
    let book = Sandbox::empty();
    let run = |argv: &[&str]| {
        let output = book.machine(argv);
        assert_eq!(output.code, 0, "{}", output.text());
    };
    run(&["init"]);
    run(&["workspaces", "create", "Demo"]);
    run(&[
        "profiles",
        "create",
        "--workspace",
        "Demo",
        "--fiat-currency",
        "EUR",
        "--tax-country",
        country,
        "Anna",
    ]);
    run(&[
        "wallets",
        "create",
        "--workspace",
        "Demo",
        "--profile",
        "Anna",
        "--label",
        "Savings",
        "--kind",
        "custom",
        "--config",
        &json!({"asset_scope":scope}).to_string(),
    ]);
    let file = book.path("tx.csv");
    std::fs::write(&file, rows).unwrap();
    run(&[
        "wallets",
        "import-csv",
        "--workspace",
        "Demo",
        "--profile",
        "Anna",
        "--wallet",
        "Savings",
        "--file",
        file.to_str().unwrap(),
        "--amount-includes-fee",
        "false",
    ]);
    run(&["journals", "process"]);
    book
}
