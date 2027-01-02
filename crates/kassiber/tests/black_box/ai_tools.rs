//! The AI tool executor through the daemon's test-harness kinds
//! (`test.ai_tool`, `test.ai_consent_preview`, `test.ai_custody_record`) on
//! the empty, desktop and reports fixture books. The request lists the
//! Python parity tests built from the live registries are frozen under
//! `tests/black_box/ai/`; each session's records and the rows it changed
//! are pinned. Replaces the kill-holding tests of `tests/test_rust_ai_tools.py`.

use kassiber_test_support::xlsx::{journal_workbook, workbook};
use serde_json::{json, Value};

use crate::support::{number_hex, Live, Sandbox, Transcript};

pub const CLOCK: &str = "2026-03-04T05:06:07Z";
const DESKTOP: &str = include_str!("../../../transactions/tests/data/desktop.sql");
const REPORTS: &str = include_str!("../../../reports/tests/data/book.sql");

pub const ATTACHMENT_CSV: &str =
    "Date,Type,Amount,Fee\n2025-01-02,Buy,0.01,0\n2025-01-03,Sell,0.005,0\n";
pub const LEDGER_CSV: &str = "Type,Date,Received Amount,Received Asset,Sent Amount,Sent Asset,Fee Amount,Fee Asset,Fiat Value,Note,Tx-ID\n\
Deposit,2025-01-02,0.01,BTC,,,,,,From the exchange,\n\
Withdrawal,2025-01-05,,,0.004,BTC,0.00001,BTC,,To cold storage,\n\
Deposit,2025-02-01,0.002,BTC,,,,,,Later,\n";

/// The parity harness's environment: fixed journal and analysis clocks and
/// ids, and the strict egress guard (any gated connection trips it).
pub fn sandbox(fixture: &str) -> Sandbox {
    let seed = match fixture {
        "empty" => "",
        "desktop" => DESKTOP,
        "reports" => REPORTS,
        other => panic!("no fixture {other}"),
    };
    let mut sandbox = Sandbox::book(seed);
    sandbox
        .set("KASSIBER_RUST_TEST_JOURNAL_TIME", CLOCK)
        .set("KASSIBER_RUST_TEST_JOURNAL_IDS", "sequential")
        .set("KASSIBER_RUST_TEST_ANALYSIS_IDS", "sequential")
        .set("KASSIBER_RUST_TEST_ANALYSIS_TIME", CLOCK)
        // Report reads that run up to "now" (a balance history) stop here.
        .set("KASSIBER_RUST_TEST_REPORT_TIME", CLOCK)
        .set("KASSIBER_TEST_NO_EGRESS", "strict");
    sandbox
}

/// One frozen session list: `{fixtures, method, unchanged, requests}`.
pub fn sessions(text: &str) -> Vec<Value> {
    serde_json::from_str(text).unwrap()
}

/// The requests with `<BASE>` naming this sandbox's directory,
/// `<AI_FIXTURES>` the files frozen beside them, and
/// `request_id`s numbered as the harness numbered them.
pub fn requests(sandbox: &Sandbox, session: &Value) -> Vec<Value> {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/black_box/ai");
    let text = session["requests"]
        .to_string()
        .replace("<BASE>", &sandbox.base.to_string_lossy())
        .replace("<AI_FIXTURES>", &fixtures.to_string_lossy());
    let list: Vec<Value> = serde_json::from_str(&text).unwrap();
    list.into_iter()
        .enumerate()
        .map(|(index, mut request)| {
            request["request_id"] = json!(index.to_string());
            request
        })
        .collect()
}

pub fn transcript(name: &str) -> Transcript {
    let mut t = Transcript::new(name);
    // Handles are keyed by a per-process secret and the book's path.
    t.mask(|text| number_hex(text, "ca-ref:", 64));
    t.compact();
    // Dismissal expiries count from the wall clock.
    t.future_is_generated();
    t
}

/// The model-visible result of a `test.ai_tool` record.
pub fn tool_result(record: &Value) -> Value {
    if record["kind"] == "ai.chat.tool_result" {
        return record["data"].clone();
    }
    record["data"]["tool_result"]["data"].clone()
}

/// A read session: every record, and no authored table changed.
fn reads(
    t: &mut Transcript,
    fixture: &str,
    session: &Value,
    setup: impl Fn(&Sandbox),
) -> Vec<Value> {
    let sandbox = sandbox(fixture);
    setup(&sandbox);
    t.note(&format!("fixture {fixture}"));
    let before = sandbox.dump();
    let records = t.daemon(&sandbox, &requests(&sandbox, session));
    t.changes(&sandbox, &before, "after the reads");
    records
}

/// A write session on a fresh copy of the fixture, with the report clock
/// pinned: every record, then every changed row.
pub fn writes(
    t: &mut Transcript,
    fixture: &str,
    session: &Value,
    setup: &dyn Fn(&Sandbox),
) -> Vec<Value> {
    let mut sandbox = sandbox(fixture);
    sandbox.set("KASSIBER_RUST_TEST_REPORT_TIME", CLOCK);
    // Replay the original export bytes, including their recorded snapshot hashes.
    if session["requests"]
        .as_array()
        .unwrap()
        .iter()
        .any(|request| request["args"]["name"] == "ui_reports_export")
    {
        sandbox.set("KASSIBER_RUST_TEST_UNSTAMPED_REPORTS", "1");
    }
    setup(&sandbox);
    t.note(&format!("fixture {fixture}"));
    let before = sandbox.dump();
    let records = t.daemon(&sandbox, &requests(&sandbox, session));
    if session["unchanged"] == true {
        // The local analysis index is a derived projection a preview may
        // refresh; nothing else may change.
        let authored = |dump: &str| -> Vec<String> {
            dump.lines()
                .filter(|l| !l.starts_with("chain_index_") && !l.starts_with('('))
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(authored(&sandbox.dump()), authored(&before));
    }
    t.changes(&sandbox, &before, "after the writes");
    records
}

fn fixtures(session: &Value) -> Vec<String> {
    session["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_owned())
        .collect()
}

fn place_attachment(sandbox: &Sandbox) {
    std::fs::write(sandbox.base.join("export.csv"), ATTACHMENT_CSV).unwrap();
}

/// Run every session of a frozen file; `compare` sessions as reads,
/// `compare_writes` sessions as writes. Sessions run on their own books,
/// a few at a time; the transcript keeps their order.
fn run_all(
    t: &mut Transcript,
    text: &str,
    setup: impl Fn(&Sandbox) + Sync,
) -> Vec<(String, Vec<Value>)> {
    let jobs: Vec<(String, Value)> = sessions(text)
        .into_iter()
        .flat_map(|session| {
            fixtures(&session)
                .into_iter()
                .map(move |fixture| (fixture, session.clone()))
        })
        .collect();
    let mut out = Vec::new();
    for batch in jobs.chunks(6) {
        let parts: Vec<(Transcript, Vec<Value>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|(fixture, session)| {
                    let mut part = t.part();
                    let setup = &setup;
                    scope.spawn(move || {
                        let records = if session["method"] == "compare" {
                            reads(&mut part, fixture, session, setup)
                        } else {
                            writes(&mut part, fixture, session, setup)
                        };
                        (part, records)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for ((fixture, _), (part, records)) in batch.iter().zip(parts) {
            t.append(part);
            out.push((fixture.clone(), records));
        }
    }
    out
}

#[test]
fn test_formerly_refused_tools_match_python() {
    let mut t = transcript("ai_tools/formerly_refused_tools");
    let results = run_all(
        &mut t,
        include_str!("ai/formerly_refused_tools_match_python.json"),
        |_| {},
    );
    for (_, records) in &results {
        for record in records {
            assert_ne!(tool_result(record)["reason"], "not_implemented", "{record}");
        }
    }
    t.finish();
}

#[test]
fn test_mutating_tools_match_python_on_every_fixture() {
    let mut t = transcript("ai_tools/mutating_tools");
    // The frozen rejection predates the report selector guidance. Require
    // that exact hint on both copies of this error in all three books.
    let invalid = kassiber_pytext::loads(r#"{"report":"full","format":"package"}"#).unwrap();
    let hint = kassiber_ai::mutate::report_export_target(&invalid)
        .unwrap_err()
        .hint
        .unwrap();
    assert!(hint.contains("report=annual") && hint.contains("format=all"));
    t.mask(move |text| {
        let message = r#""message":"Unsupported full / package export combination""#;
        let nested = message.replace('"', "\\\"");
        let wire = format!(r#"{message},"hint":"{hint}""#);
        let output = format!(r#"\"hint\":\"{hint}\",{nested}"#);
        assert_eq!(text.matches(&wire).count(), 3);
        assert_eq!(text.matches(&output).count(), 3);
        text.replace(&wire, message).replace(&output, &nested)
    });
    let results = run_all(
        &mut t,
        include_str!("ai/mutating_tools_match_python_on_every_fixture.json"),
        |_| {},
    );
    assert!(results.iter().all(|(_, records)| !records.is_empty()));
    t.finish();
}

#[test]
fn test_custody_writes_are_audited_or_rolled_back() {
    let mut t = transcript("ai_tools/custody_writes_audited_or_rolled_back");
    run_all(
        &mut t,
        include_str!("ai/custody_writes_are_audited_or_rolled_back.json"),
        |_| {},
    );
    t.finish();
}

#[test]
fn test_ai_authored_writes_match_python() {
    let mut t = transcript("ai_tools/ai_authored_writes");
    run_all(
        &mut t,
        include_str!("ai/ai_authored_writes_match_python.json"),
        |_| {},
    );
    t.finish();
}

#[test]
fn test_attachment_import_plans_match_python() {
    let mut t = transcript("ai_tools/attachment_import_plans");
    let results = run_all(
        &mut t,
        include_str!("ai/attachment_import_plans_match_python.json"),
        place_attachment,
    );
    let mut outputs = String::new();
    for (_, records) in &results {
        assert!(records.len() > 40);
        for record in records {
            assert_ne!(tool_result(record)["reason"], "not_implemented");
            outputs.push_str(record["data"]["output"].as_str().unwrap_or_default());
        }
    }
    for code in [
        "target_not_file_wallet",
        "row_kinds_from_amount_sign",
        "wallet_label_taken",
    ] {
        assert!(outputs.contains(&format!("\"code\":\"{code}\"")), "{code}");
    }
    t.finish();
}

#[test]
fn test_unreadable_wallet_config_refuses_wallet_sync_typed() {
    let sessions = sessions(include_str!(
        "ai/unreadable_wallet_config_refuses_wallet_sync_typed.json"
    ));
    assert_eq!(sessions.len(), 1);
    let mut t = transcript("ai_tools/unreadable_wallet_config");
    for stored in ["bad", "[]", "null", "\"text\""] {
        t.note(&format!("config_json={stored}"));
        let records = writes(&mut t, "desktop", &sessions[0], &|sandbox| {
            sandbox.sql_raw(&format!(
                "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) \
                 VALUES('bad','w','p','Bad','custom','{}','2025-01-01T00:00:00Z')",
                stored.replace('\'', "''")
            ));
        });
        assert_eq!(records.len(), 3);
        for record in &records {
            assert!(
                record.to_string().contains("invalid_wallet_config"),
                "{record}"
            );
        }
    }
    t.finish();
}

const REMOTE: (&str, bool) = ("remote", false);
const LOCAL: (&str, bool) = ("local", true);

/// The ids of the fixture's frozen scope and rows.
fn ids(fixture: &str) -> (&'static str, &'static str, &'static str) {
    match fixture {
        "desktop" => ("w", "p", "c"),
        "reports" => ("ws", "p", "no-tax"),
        other => panic!("no ids for {other}"),
    }
}

fn state(provider: (&str, bool), fixture: &str, extra: Value) -> Value {
    let (ws, profile, _) = ids(fixture);
    let mut state = json!({"provider_kind": provider.0, "provider_on_device": provider.1,
        "scope_workspace_id": ws, "scope_profile_id": profile});
    for (key, value) in extra.as_object().unwrap() {
        state[key] = value.clone();
    }
    state
}

fn tool(name: &str, arguments: Value, call_id: &str, state: Value) -> Value {
    let mut state = state;
    state["consented_call_ids"] = json!([call_id]);
    json!({"kind": "test.ai_tool", "args": {"name": name, "arguments": arguments,
        "call_id": call_id, "state": state}})
}

/// The model-visible output of a record, parsed.
fn output(record: &Value) -> Value {
    serde_json::from_str(record["data"]["output"].as_str().unwrap()).unwrap()
}

#[test]
fn transaction_confirmation_export_requires_consent_and_the_active_book() {
    let sandbox = sandbox("reports");
    sandbox.sql_raw(
        "UPDATE transactions SET confirmed_at=occurred_at, fiat_currency='EUR' WHERE id='in'",
    );
    let remote = state(REMOTE, "reports", json!({}));
    let args = json!({"report":"transaction_confirmation", "format":"pdf",
        "transaction":"in", "language":"de", "amounts":"both"});
    let export = |scope, args, call, consent| {
        chat_file_call(&sandbox, scope, "ui_reports_export", args, call, consent)
    };
    let unapproved = export(&remote, args.clone(), "unapproved", false);
    assert_eq!(unapproved["reason"], "consent_required", "{unapproved}");
    let other = state(REMOTE, "reports", json!({"scope_profile_id":"other"}));
    let stale = export(&other, args.clone(), "stale", true);
    assert_eq!(stale["reason"], "stale_context", "{stale}");
    let mut pending = args.clone();
    pending["transaction"] = json!("out");
    let refused = export(&remote, pending, "pending", true);
    assert_eq!(refused["ok"], false, "{refused}");
    let outside = sandbox.path("outside.pdf");
    let mut injected = args.clone();
    injected["path"] = json!(outside);
    let denied = export(&remote, injected, "path", true);
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(!outside.exists());
    let reports = sandbox.path("exports/reports");
    assert!(!reports.exists() || reports.read_dir().unwrap().next().is_none());

    let saved = export(&remote, args, "approved", true);
    assert_eq!(saved["ok"], true, "{saved}");
    let data = &saved["envelope"]["data"];
    assert_eq!(data["saved_locally"], true);
    assert_eq!(data["format"], "pdf");
    assert_eq!(data["pages"], 1);
    for key in ["path", "file", "filename", "pdf_hex", "sheets", "svg"] {
        assert!(data.get(key).is_none(), "{key} in {saved}");
    }
    // The check code sits beside the PDF; the assistant learns of no path.
    assert_eq!(data["verify_qr"]["status"], "created");
    assert!(data["verify_qr"].get("file").is_none());
    let mut files: Vec<_> = reports
        .read_dir()
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files[1].to_string_lossy().ends_with(".pdf.verify-qr.png"));
    let file = files.remove(0);
    assert_eq!(file.extension().unwrap(), "pdf");
    let pdf = std::fs::read(file).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(data["bytes"], pdf.len());
}

#[test]
fn graded_case_save_requires_the_reviewed_disclosure_and_preserves_exact_amounts() {
    let sandbox = sandbox("reports");
    let mut live = Live::start(&sandbox);
    let mut t = transcript("graded case");
    let mut invoke = |name, args, call| {
        output(&live.send(
            &mut t,
            &sandbox,
            tool(name, args, call, state(REMOTE, "reports", json!({}))),
        ))
    };
    let reviewed = invoke(
        "ui_source_funds_review_context",
        json!({"target_transaction":"in","reveal_mode":"labels_only","evidence_grades":true}),
        "inspect",
    );
    assert_eq!(reviewed["ok"], true, "{reviewed}");
    let context = &reviewed["envelope"]["data"];
    let mut args = context["recipe"].clone();
    assert_eq!(args["evidence_grades"], true);
    assert_eq!(args["target_amount"], "1.23456789001");
    args["target_transaction"] = json!("in");
    let save = "ui_source_funds_cases_save";
    let unbound = invoke(save, args.clone(), "unbound");
    assert_eq!(unbound["reason"], "validation", "{unbound}");
    args["expected_review_fingerprint"] = context["review_fingerprint"].clone();
    let mut changed = args.clone();
    changed["reveal_mode"] = json!("full");
    let stale = invoke(save, changed, "changed");
    assert_eq!(stale["ok"], false, "{stale}");
    assert!(
        stale.to_string().contains("source_funds_review_stale"),
        "{stale}"
    );
    let saved = invoke(save, args, "save");
    live.finish();
    assert_eq!(saved["ok"], true, "{saved}");
    let report = &saved["envelope"]["data"];
    assert!(report["case"]["id"].is_string());
    assert_eq!(report["reveal_mode"], "labels_only");
    assert_eq!(
        report["allocations"]["target_amount_msat"],
        123456789001_i64
    );
    assert_eq!(
        report["evidence_grades"],
        context["report"]["evidence_grades"]
    );
}

#[test]
fn test_review_apply_flow_matches_python() {
    // The desktop book holds incompatible network histories, which block
    // review: it pins the refusals, the reports book the applied flow.
    let mut t = transcript("ai_tools/review_apply_flow");
    for fixture in ["desktop", "reports"] {
        t.note(&format!("fixture {fixture}"));
        let sandbox = sandbox(fixture);
        let before = sandbox.dump();
        let (_, _, quarantined) = ids(fixture);
        let remote = state(REMOTE, fixture, json!({}));
        let mut live = Live::start(&sandbox);
        let cases = output(&live.send(
            &mut t,
            &sandbox,
            tool("ui_review_cases", json!({}), "call_cases", remote.clone()),
        ));
        let ok = cases["ok"] == true;
        let version = if ok {
            cases["envelope"]["data"]["input_version"].clone()
        } else {
            json!(0)
        };
        let quarantine_ids: Vec<Value> = if ok {
            cases["envelope"]["data"]["cases"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| {
                    c["case_id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("quarantine:"))
                })
                .map(|c| c["case_id"].clone())
                .take(1)
                .collect()
        } else {
            Vec::new()
        };
        let case_ids = if quarantine_ids.is_empty() {
            json!(["quarantine:none"])
        } else {
            json!(quarantine_ids)
        };
        // Before the plan changes the input version: the request's digest
        // covers the stored, redacted explanation.
        let requested = live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_review_request_input",
                json!({"action": "attach_evidence", "case_ids": case_ids,
                    "expected_input_version": version,
                    "explanation": "Attach the bank statement from /home/user/statements/2025.pdf"}),
                "call_input",
                remote.clone(),
            ),
        );
        let planned = output(&live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_review_plan",
                json!({"operations": [{"type": "exclude", "transaction_id": quarantined,
                    "reason": "Spam dust"}], "expected_input_version": version}),
                "call_plan",
                remote.clone(),
            ),
        ));
        let artifact = if planned["ok"] == true {
            planned["envelope"]["data"].clone()
        } else {
            json!({"operations": []})
        };
        let apply = json!({"artifact": artifact, "idempotency_key": "ai-review-1"});
        let mut preview_state = remote.clone();
        preview_state
            .as_object_mut()
            .unwrap()
            .remove("consented_call_ids");
        let preview = json!({"kind": "test.ai_consent_preview", "args": {"name": "ui_review_apply",
            "arguments": apply, "call_id": "call_apply", "state": preview_state}});
        live.send(&mut t, &sandbox, preview.clone());
        let applied = live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_review_apply",
                apply.clone(),
                "call_apply",
                remote.clone(),
            ),
        );
        live.send(&mut t, &sandbox, preview);
        live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_review_receipt",
                json!({"idempotency_key": "ai-review-1"}),
                "call_receipt",
                remote,
            ),
        );
        live.finish();
        assert_eq!(
            tool_result(&applied)["ok"],
            json!(fixture == "reports"),
            "{applied}"
        );
        assert_eq!(
            tool_result(&requested)["ok"],
            json!(fixture == "reports"),
            "{requested}"
        );
        t.changes(&sandbox, &before, "after the flow");
    }
    t.finish();
}

#[test]
fn test_attachment_import_flow_matches_python() {
    let mut t = transcript("ai_tools/attachment_import_flow");
    // Plans over what the apply created (the wallet, the run) hash those
    // generated ids.
    t.mask(|text| {
        let text = number_hex(text, "plan_digest\":\"", 64);
        let text = number_hex(&text, "plan_digest\\\":\\\"", 64);
        // The post-apply observation count is checked below. The frozen
        // response predates it, both on the wire and in the nested output.
        let text = text
            .replace(r#""wallet_transaction_count":3,"#, "")
            .replace(r#"\"wallet_transaction_count\":3,"#, "");
        // Receipt IDs and the hashes of generated wallet and transaction IDs.
        let text = number_hex(&text, "whole:", 32);
        let text = number_hex(&text, "id=t:\"", 32);
        let text = number_hex(&text, "settled=b:", 64);
        let text = number_hex(&text, "checksum=b:", 64);
        // An imported row's fingerprint hashes its new wallet's id.
        number_hex(&text, "fingerprint=t:\"", 64)
    });
    for fixture in ["desktop", "reports"] {
        t.note(&format!("fixture {fixture}"));
        let sandbox = sandbox(fixture);
        let export = sandbox.base.join("Kraken ledger.csv");
        std::fs::write(&export, LEDGER_CSV).unwrap();
        let files = json!({"chat_files": [{"id": "file-1",
            "source_file": export.to_string_lossy(), "filename": "Kraken ledger.csv",
            "label": "Exchange ledger", "kind": "delimited", "new": true, "token": "t"}]});
        let local = state(LOCAL, fixture, files.clone());
        let remote = state(REMOTE, fixture, files);
        // The user answered that the export's send amounts include their fee.
        let target =
            json!({"new_wallet": {"label": "Exchange import"}, "amount_includes_fee": true});
        let before = sandbox.dump();
        let mut live = Live::start(&sandbox);
        let restricted = live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_plan",
                target.clone(),
                "call_restricted",
                remote.clone(),
            ),
        );
        let planned = output(&live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_plan",
                target.clone(),
                "call_plan",
                local.clone(),
            ),
        ));
        let mut approved = target.clone();
        if planned["ok"] == true {
            for (key, value) in planned["envelope"]["data"]["apply_with"]
                .as_object()
                .unwrap()
            {
                approved[key] = value.clone();
            }
        }
        live.send(
            &mut t,
            &sandbox,
            json!({"kind": "test.ai_consent_preview", "args": {
                "name": "ui_wallets_import_attachment_apply", "arguments": approved,
                "call_id": "call_apply", "state": local}}),
        );
        let mut tampered = approved.clone();
        tampered["plan_digest"] = json!("0".repeat(64));
        let stale = live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_apply",
                tampered,
                "call_tampered",
                local.clone(),
            ),
        );
        // The file changes on disk after the user approved its plan.
        std::fs::write(&export, LEDGER_CSV.replace("0.01,BTC", "0.02,BTC")).unwrap();
        let changed = live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_apply",
                approved.clone(),
                "call_changed",
                local.clone(),
            ),
        );
        std::fs::write(&export, LEDGER_CSV).unwrap();
        let applied = output(&live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_apply",
                approved.clone(),
                "call_apply",
                local.clone(),
            ),
        ));
        let again = live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_apply",
                approved,
                "call_again",
                local.clone(),
            ),
        );
        live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_plan",
                json!({"wallet": "Exchange import", "amount_includes_fee": true}),
                "call_present",
                local.clone(),
            ),
        );
        live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_wallets_import_attachment_plan",
                json!({"wallet": "Exchange import", "amount_includes_fee": true}),
                "call_present_r",
                remote,
            ),
        );
        live.send(
            &mut t,
            &sandbox,
            tool("ui_imports_list", json!({}), "call_runs", local.clone()),
        );
        let batch = if applied["ok"] == true {
            applied["envelope"]["data"]["import_batch_id"].clone()
        } else {
            json!("missing")
        };
        live.send(
            &mut t,
            &sandbox,
            tool(
                "ui_imports_rollback_plan",
                json!({"batch": batch}),
                "call_rollback",
                local,
            ),
        );
        live.finish();
        t.changes_blanked(&sandbox, &before, "after the flow");
        if fixture == "desktop" {
            // The desktop book has no default account to hold a new wallet.
            assert!(planned.to_string().contains("Account 'treasury' not found"));
            continue;
        }
        assert_eq!(planned["ok"], true, "{planned}");
        assert_eq!(planned["envelope"]["data"]["blockers"], json!([]));
        assert_eq!(output(&stale)["reason"], "import_plan_stale");
        assert_eq!(output(&changed)["reason"], "attachment_changed");
        assert_eq!(applied["ok"], true, "{applied}");
        assert_eq!(applied["envelope"]["data"]["rows"]["to_import"], 3);
        assert_eq!(applied["envelope"]["data"]["wallet_transaction_count"], 3);
        assert_eq!(output(&again)["reason"], "import_plan_stale");
        // A restricted provider never sees the file's values.
        let shown = restricted["data"]["output"].as_str().unwrap();
        for value in ["Kraken ledger", "2025-01-02", "1000000000"] {
            assert!(!shown.contains(value), "{value}");
        }
    }
    t.finish();
}

#[test]
fn import_review_across_cli_desktop_and_restricted_ai() {
    let book = sandbox("desktop");
    book.sql(r#"INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted,rows_updated,rows_skipped)
        VALUES('legacy','w','p','exchange','csv','sensitive.csv','2025',1,0,0);
        INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('legacy','c');
        UPDATE transactions SET raw_json='{"\ufeffdirection":"sensitive-value"}' WHERE id='c';"#);
    let cli = book.machine(&["imports", "list", "--wallet", "exchange"]);
    assert_eq!(cli.code, 0, "{}", cli.text());
    let cli: Value = serde_json::from_str(&cli.text()).unwrap();
    let review = json!({"reason":"csv_bom","rows":1});
    assert_eq!(cli["data"]["batches"][0]["import_review"], review);
    let mut request = tool(
        "ui_imports_list",
        json!({"wallet":"exchange"}),
        "list",
        state(REMOTE, "desktop", json!({})),
    );
    request["request_id"] = json!("list");
    let lines = book.daemon(&[
        json!({"request_id":"desktop","kind":"ui.imports.list","args":{"wallet":"exchange"}}),
        request,
    ]);
    let desktop: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(desktop["data"]["batches"][0]["import_review"], review);
    let ai = output(&serde_json::from_str(&lines[1]).unwrap());
    assert_eq!(
        ai["envelope"]["data"]["batches"][0]["import_review"], review,
        "{ai}"
    );
    assert!(!ai.to_string().contains("sensitive"));
}

#[test]
fn rollback_discloses_detachment_across_cli_desktop_and_restricted_ai() {
    let book = sandbox("desktop");
    book.sql("INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,source_filename,imported_at,rows_inserted)
        VALUES('run','w','p','exchange','csv','sensitive.csv','2025',1);
        INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('run','c');
        INSERT INTO attachments(id,workspace_id,profile_id,transaction_id,attachment_type,label,created_at)
        VALUES('evidence','w','p','c','url','sensitive-file','2025');
        INSERT INTO balance_checkpoints(id,workspace_id,profile_id,wallet_id,asset,as_of,amount_msat,origin,attachment_id,created_at)
        VALUES('sensitive-checkpoint','w','p','exchange','BTC','2025-01-31T23:59:59Z',5,'manual','evidence','2025');
        INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at)
        VALUES('cc','lineage','w','p',1,'transfer','active','2025');
        INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,created_at)
        VALUES('sensitive-leg','cc','w','p',0,'source','bitcoin','BTC','asset','BTC',1000,'c','c','2025');");
    let cli = book.machine(&["imports", "rollback", "--batch", "run"]);
    assert_eq!(cli.code, 0, "{}", cli.text());
    let cli: Value = serde_json::from_str(&cli.text()).unwrap();
    let mut request = tool(
        "ui_imports_rollback_plan",
        json!({"batch":"run"}),
        "review",
        state(REMOTE, "desktop", json!({})),
    );
    request["request_id"] = json!("review");
    let lines = book.daemon(&[
        json!({"request_id":"desktop","kind":"ui.imports.rollback","args":{"batch":"run","dry_run":true}}),
        request,
    ]);
    let desktop: Value = serde_json::from_str(&lines[0]).unwrap();
    let ai = output(&serde_json::from_str(&lines[1]).unwrap());
    let reviewed = &ai["envelope"]["data"];
    for plan in [&cli["data"], &desktop["data"], reviewed] {
        assert_eq!(plan["custody_legs_detached"], 1, "{plan}");
        assert_eq!(plan["checkpoint_attachments_detached"], 1, "{plan}");
        assert!(!plan.to_string().contains("sensitive-leg"));
    }
    assert_eq!(reviewed["ready"], false);
    assert!(reviewed["blockers"].as_array().unwrap().iter().any(|b| {
        b["code"] == "rollback_detaches_custody_legs" && b["remediation"]["desktop_only"] == true
    }));
    assert!(reviewed["blockers"].as_array().unwrap().iter().any(|b| {
        b["code"] == "rollback_detaches_checkpoint_attachments"
            && b["remediation"]["desktop_only"] == true
    }));
    assert!(!ai.to_string().contains("sensitive"));
}

/// The Rust-only balance checkpoint tools (docs/reference/ai.md#balance-checkpoints):
/// the read projects away import references, the writes need consent and
/// the input version the read returned, and a stale version or another book
/// writes nothing.
#[test]
fn test_balance_checkpoint_tools_bind_the_book_and_project_the_read() {
    let sandbox = sandbox("desktop");
    sandbox.sql(
        "INSERT INTO balance_checkpoints(id,workspace_id,profile_id,wallet_id,asset,as_of,amount_msat,origin,scope,origin_ref,note,created_at)
         VALUES('cp-csv','w','p','exchange','BTC','2025-01-31T23:59:59.999999Z',5,'manual',NULL,'csv:/home/user/statements.csv','January','2025');",
    );
    let remote = state(REMOTE, "desktop", json!({}));
    let call = |name: &str, arguments: Value, id: &str, state: Value| {
        let mut request = tool(name, arguments, id, state);
        request["request_id"] = json!(id);
        request
    };
    let send = |requests: &[Value]| -> Vec<Value> {
        sandbox
            .daemon(requests)
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["request_id"] != "stop")
            .collect()
    };
    let read = send(&[call(
        "ui_wallets_checkpoints_list",
        json!({}),
        "list",
        remote.clone(),
    )]);
    let listed = output(read.last().unwrap());
    assert_eq!(listed["ok"], true, "{listed}");
    let data = &listed["envelope"]["data"];
    let version = data["journals"]["input_version"].clone();
    assert!(version.is_i64(), "{data}");
    let text = data.to_string();
    assert!(text.contains("cp-csv"), "{text}");
    assert!(
        !text.contains("origin_ref") && !text.contains("statements.csv"),
        "{text}"
    );
    // A write bound to another input version or another book writes nothing.
    let stale = send(&[call(
        "ui_wallets_checkpoints_add",
        json!({"wallet": "exchange", "btc": "0.001", "date": "2025-02-01",
               "expected_input_version": version.as_i64().unwrap() + 1}),
        "stale",
        remote.clone(),
    )]);
    assert_eq!(output(stale.last().unwrap())["reason"], "stale_context");
    let elsewhere = send(&[call(
        "ui_wallets_checkpoints_add",
        json!({"wallet": "exchange", "btc": "0.001", "date": "2025-02-01",
               "expected_input_version": version}),
        "elsewhere",
        json!({"provider_kind": "remote", "provider_on_device": false,
               "scope_workspace_id": "w", "scope_profile_id": "other"}),
    )]);
    assert_eq!(output(elsewhere.last().unwrap())["reason"], "stale_context");
    // Without the version the call is refused before it runs.
    let unbound = send(&[call(
        "ui_wallets_checkpoints_add",
        json!({"wallet": "exchange", "btc": "0.001", "date": "2025-02-01"}),
        "unbound",
        remote.clone(),
    )]);
    assert_eq!(output(unbound.last().unwrap())["ok"], false);
    assert_eq!(
        sandbox.query_strings("SELECT id FROM balance_checkpoints"),
        ["cp-csv"]
    );
    // The same balance again returns the existing row: projected like the
    // list, so the write never shows what the read hides.
    let repeated = send(&[call(
        "ui_wallets_checkpoints_add",
        json!({"wallet": "exchange", "btc": "0.00000000005", "date": "2025-01-31",
               "note": "January", "expected_input_version": version}),
        "repeat",
        remote.clone(),
    )]);
    let repeated = output(repeated.last().unwrap());
    assert_eq!(repeated["ok"], true, "{repeated}");
    assert_eq!(repeated["envelope"]["data"]["id"], "cp-csv", "{repeated}");
    assert_eq!(repeated["envelope"]["data"]["created"], false);
    let text = repeated.to_string();
    assert!(
        !text.contains("origin_ref")
            && !text.contains("statements.csv")
            && !text.contains("attachment_id"),
        "{text}"
    );
    // Consented and bound: added, then removed.
    let added = send(&[call(
        "ui_wallets_checkpoints_add",
        json!({"wallet": "exchange", "btc": "0.001", "date": "2025-02-01",
               "note": "February statement", "expected_input_version": version}),
        "add",
        remote.clone(),
    )]);
    let added = output(added.last().unwrap());
    assert_eq!(added["ok"], true, "{added}");
    let id = added["envelope"]["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        sandbox.query_strings(
            "SELECT origin||'|'||amount_msat FROM balance_checkpoints WHERE id NOT IN ('cp-csv')"
        ),
        ["manual|100000000"]
    );
    let removed = send(&[call(
        "ui_wallets_checkpoints_remove",
        json!({"id": id, "expected_input_version": version}),
        "remove",
        remote,
    )]);
    assert_eq!(output(removed.last().unwrap())["ok"], true);
    assert_eq!(
        sandbox.query_strings("SELECT id FROM balance_checkpoints"),
        ["cp-csv"]
    );
}

/// `ui_reports_key_exposure` (docs/reference/key-exposure.md#assistant-and-mcp):
/// the assistant reads the report's counts and amounts; the address, script
/// and transaction id the owner's report names stay out.
#[test]
fn test_key_exposure_reads_counts_without_chain_identities() {
    let sandbox = sandbox("desktop");
    let key = "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    let script = format!("5120{key}");
    let txid = "ab".repeat(32);
    let raw = json!({
        "txid": txid,
        "vin": [],
        "vout": [{"scriptpubkey": script, "value": 5000}],
        "observer_owned_scripts": [script],
    });
    sandbox.sql(&format!(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,created_at)
         VALUES('ke','w','p','cold','ke','2025-03-01T00:00:00Z','inbound','BTC',0,'{raw}','2025');"
    ));
    let remote = state(REMOTE, "desktop", json!({}));
    let send = |arguments: Value, id: &str| -> Value {
        let mut request = tool("ui_reports_key_exposure", arguments, id, remote.clone());
        request["request_id"] = json!(id);
        let records: Vec<Value> = sandbox
            .daemon(&[request])
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["request_id"] != "stop")
            .collect();
        output(records.last().unwrap())
    };
    let read = send(json!({}), "exposure");
    assert_eq!(read["ok"], true, "{read}");
    let data = &read["envelope"]["data"];
    assert_eq!(data["summary"]["in_danger_on_receive_count"], 1, "{data}");
    assert_eq!(data["summary"]["in_danger_msat"], "5000000", "{data}");
    assert_eq!(data["wallets"][0]["label"], "Cold", "{data}");
    assert_eq!(
        data["wallets"][0]["script_type_counts"]["p2tr"], 1,
        "{data}"
    );
    let text = data.to_string();
    for identity in [key, txid.as_str(), "bcrt1", "\"addresses\""] {
        assert!(
            !text.contains(identity),
            "{identity} reached the assistant: {text}"
        );
    }
    // Taproot counted only once spent from: the same coin is clean.
    let hidden = send(json!({"wallet": "cold", "taproot_hidden": true}), "hidden");
    let data = &hidden["envelope"]["data"];
    assert_eq!(data["summary"]["in_danger_count"], 0, "{data}");
    assert_eq!(data["summary"]["clean_funded_count"], 1, "{data}");
    assert_eq!(
        data["scope"]["wallet"],
        json!({"id": "cold", "label": "Cold"})
    );
    let refused = send(json!({"format": "csv"}), "refused");
    assert_eq!(refused["ok"], false, "{refused}");
}

/// `ui_journals_quarantine_explain` (docs/reference/ai.md#explaining-a-quarantined-row):
/// one held row's reason, its signed msat effect left out of the wallet's
/// book balance, and next steps naming existing tools; the read is bound to
/// the turn's book, and another book's scope refuses.
#[test]
fn test_quarantine_explain_reads_one_row_of_the_turns_book() {
    let sandbox = sandbox("desktop");
    let remote = state(REMOTE, "desktop", json!({}));
    let send = |name: &str, arguments: Value, id: &str, state: Value| -> Value {
        let mut request = tool(name, arguments, id, state);
        request["request_id"] = json!(id);
        let records: Vec<Value> = sandbox
            .daemon(&[request])
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["request_id"] != "stop")
            .collect();
        output(records.last().unwrap())
    };
    let explained = send(
        "ui_journals_quarantine_explain",
        json!({"transaction": "c"}),
        "explain",
        remote.clone(),
    );
    assert_eq!(explained["ok"], true, "{explained}");
    let data = &explained["envelope"]["data"];
    assert_eq!(data["transaction"]["transaction_id"], "c", "{data}");
    assert!(data["journals"]["input_version"].is_i64(), "{data}");
    // The fixture's journals were never processed: the assistant gets the
    // quarantine reads' unavailable marker, no figures, and the step that
    // processes the journals.
    assert_eq!(data["status"], "unavailable", "{data}");
    assert!(data.get("balance_effect").is_none(), "{data}");
    assert_eq!(
        data["next_steps"],
        json!([{"tool": "ui_journals_process", "arguments": {}, "required": [],
                "why": "The stored journals are not current, so this explanation may be out of date; processing them (with consent) rebuilds the quarantine first."}]),
        "{data}"
    );
    // The CLI leaf shows the whole explanation for its scope.
    let out = sandbox.machine(&["journals", "quarantine", "explain", "--transaction", "c"]);
    assert_eq!(out.code, 0, "{}", out.text());
    let cli: Value = serde_json::from_str(&out.text()).unwrap();
    assert_eq!(cli["kind"], "journals.quarantine.explain", "{cli}");
    let cli = &cli["data"];
    assert_eq!(cli["quarantine"]["reason"], "missing_fee_price", "{cli}");
    // Outbound 100001 msat plus a 1 msat fee, not in the book balance.
    assert_eq!(cli["balance_effect"]["wallet_msat"], -100_002, "{cli}");
    assert_eq!(cli["balance_effect"]["counted_in_book_balance"], false);
    let steps = cli["next_steps"].as_array().unwrap();
    assert_eq!(steps[0]["tool"], "ui_journals_process", "{cli}");
    assert!(
        steps.iter().all(|step| step["tool"]
            .as_str()
            .is_some_and(|tool| { kassiber_ai::get_tool(tool).is_some() })),
        "every next step names a catalog tool: {cli}"
    );
    let unknown = send(
        "ui_journals_quarantine_explain",
        json!({"transaction": "no-such-row"}),
        "unknown",
        remote,
    );
    assert_eq!(unknown["ok"], false, "{unknown}");
    let elsewhere = send(
        "ui_journals_quarantine_explain",
        json!({"transaction": "c"}),
        "elsewhere",
        json!({"provider_kind": "remote", "provider_on_device": false,
               "scope_workspace_id": "w", "scope_profile_id": "other"}),
    );
    assert_eq!(elsewhere["reason"], "stale_context", "{elsewhere}");
}

/// `ui_wallets_balance_trace` (docs/reference/balance-checkpoints.md#balance-trace):
/// a wallet's rows with what the book counted, a quarantined row counting
/// nothing; the CLI leaf reads the same walk; another book's scope refuses.
#[test]
fn test_balance_trace_shows_left_out_rows_of_the_turns_book() {
    let sandbox = sandbox("desktop");
    let remote = state(REMOTE, "desktop", json!({}));
    let send = |arguments: Value, id: &str, state: Value| -> Value {
        let mut request = tool("ui_wallets_balance_trace", arguments, id, state);
        request["request_id"] = json!(id);
        let records: Vec<Value> = sandbox
            .daemon(&[request])
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["request_id"] != "stop")
            .collect();
        output(records.last().unwrap())
    };
    let traced = send(json!({"wallet": "exchange"}), "trace", remote.clone());
    assert_eq!(traced["ok"], true, "{traced}");
    let data = &traced["envelope"]["data"];
    let held = data["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["transaction_id"] == "c")
        .unwrap_or_else(|| panic!("{data}"));
    assert_eq!(held["status"], "quarantined", "{held}");
    assert_eq!(held["effect_msat"], -100_002);
    assert_eq!(held["counted_msat"], 0);
    assert_eq!(held["left_out_msat"], -100_002);
    assert!(data["journals"]["input_version"].is_i64(), "{data}");
    let out = sandbox.machine(&["wallets", "checkpoints", "trace", "--wallet", "exchange"]);
    assert_eq!(out.code, 0, "{}", out.text());
    let cli: Value = serde_json::from_str(&out.text()).unwrap();
    assert_eq!(cli["kind"], "wallets.checkpoints.trace", "{cli}");
    assert_eq!(cli["data"]["rows"], data["rows"]);
    assert_eq!(cli["data"]["closing"], data["closing"]);
    // A pair made through the CLI (an effective component) shows on both
    // legs, read from the current pair reviews.
    let paired = sandbox.machine(&["transfers", "pair", "--tx-out", "c", "--tx-in", "b"]);
    assert_eq!(paired.code, 0, "{}", paired.text());
    let pairs_of = |wallet: &str, row: &str| -> Value {
        let traced = send(json!({"wallet": wallet}), "pairs", remote.clone());
        traced["envelope"]["data"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["transaction_id"] == row)
            .unwrap_or_else(|| panic!("{traced}"))["pairs"]
            .clone()
    };
    assert_eq!(
        pairs_of("exchange", "c")[0]["counterpart_transaction_id"],
        "b"
    );
    assert_eq!(pairs_of("ln", "b")[0]["counterpart_transaction_id"], "c");
    let elsewhere = send(
        json!({"wallet": "exchange"}),
        "elsewhere",
        json!({"provider_kind": "remote", "provider_on_device": false,
               "scope_workspace_id": "w", "scope_profile_id": "other"}),
    );
    assert_eq!(elsewhere["reason"], "stale_context", "{elsewhere}");
}

fn attachment(path: &std::path::Path, kind: &str) -> Value {
    json!({"chat_files": [{"id": "file-1", "source_file": path,
        "filename": path.file_name().unwrap().to_str().unwrap(), "kind": kind, "new": true, "token": "t"}]})
}

fn approved(mut request: Value, plan: &Value) -> Value {
    request
        .as_object_mut()
        .unwrap()
        .extend(plan["apply_with"].as_object().unwrap().clone());
    request
}

/// Check the model-visible response, including denials, for accidental disclosure.
fn chat_file_call(
    sandbox: &Sandbox,
    state: &Value,
    name: &str,
    arguments: Value,
    id: &str,
    consented: bool,
) -> Value {
    let mut request = tool(name, arguments, id, state.clone());
    if !consented {
        request["args"]["state"]["consented_call_ids"] = json!([]);
    }
    request["request_id"] = json!(id);
    let record = sandbox
        .daemon(&[request])
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|record| record["request_id"] == id)
        .unwrap_or_else(|| panic!("missing response for {name}"));
    let copy = record["data"]["output"]
        .as_str()
        .unwrap_or_else(|| panic!("{name}: {record}"));
    for withheld in [
        "<redacted>",
        "://",
        "secretquery",
        &*sandbox.base.to_string_lossy(),
    ] {
        assert!(!copy.contains(withheld), "{name}: {withheld} in {copy}");
    }
    output(&record)
}

/// `ui_chat_files_inspect`, `_artifacts` and `_match`
/// (docs/reference/imports.md#workbooks-as-evidence) through the daemon: a
/// file attached to the chat is read where it was staged, what it names is
/// matched against the turn's book without a network or a write, and a
/// restricted provider gets counts only.
#[test]
fn test_chat_file_tools_read_and_match_an_attached_workbook() {
    let sandbox = sandbox("desktop");
    let known = "a".repeat(64);
    let absent = "b".repeat(64);
    let notes = sandbox.base.join("Belege Kunde Mustermann.csv");
    std::fs::write(
        &notes,
        format!(
            "Datum,Text,Betrag (BTC),Tx\n\
             01.02.2025,Einzahlung laut Kunde,\"90071,99254740995\",https://mempool.space/tx/{known}?utm=secretquery\n\
             03.01.2025,Unbekannt,\"0,5\",{absent}\n\
             02.01.2025,Ohne Kennung,\"0,00000100001\",\n\
             01.02.2025,Mehrfach,\"0,00000100001\",\n"
        ),
    )
    .unwrap();
    let files = attachment(&notes, "delimited");
    let local = state(LOCAL, "desktop", files.clone());
    let remote = state(REMOTE, "desktop", files);
    let before = sandbox.dump();
    let send = |name, args, state: &Value| {
        let reply = chat_file_call(&sandbox, state, name, args, "read", true);
        assert!(!reply.to_string().contains("Mustermann"), "{reply}");
        reply
    };
    // With full access: what the file is, what it names, what the book holds.
    let manifest = send("ui_chat_files_inspect", json!({}), &local);
    let data = &manifest["envelope"]["data"];
    assert_eq!(data["kind"], "workbook_manifest", "{manifest}");
    assert_eq!(data["file_id"], "file-1");
    assert_eq!(data["found"]["txids"], 2, "{data}");
    assert_eq!(data["found"]["links"], 1, "{data}");
    let window = send(
        "ui_chat_files_inspect",
        json!({"file": "file-1", "sheet": 1, "start_row": 2, "max_rows": 1}),
        &local,
    );
    let data = &window["envelope"]["data"];
    assert_eq!(
        data["rows"][0]["cells"]["B"]["text"], "Einzahlung laut Kunde",
        "{data}"
    );
    assert_eq!(data["next_start_row"], 3);
    let listed = send("ui_chat_files_artifacts", json!({}), &local);
    let data = &listed["envelope"]["data"];
    assert_eq!(data["txids"][0]["txid"], known.as_str(), "{data}");
    assert_eq!(data["txids"][0]["sources"][0]["cell"], "D2");
    assert_eq!(data["links"][0]["class"], "explorer_tx");
    assert_eq!(data["links"][0]["host"], "mempool.space");
    let matched = send("ui_chat_files_match", json!({}), &local);
    let data = &matched["envelope"]["data"];
    assert_eq!(data["kind"], "workbook_match", "{matched}");
    assert_eq!(data["verified_on_chain"], false);
    assert_eq!(data["summary"]["txids"]["in_book"], 1, "{data}");
    assert_eq!(data["summary"]["txids"]["not_in_book"], 1);
    let row = &data["txids"][0];
    assert_eq!(row["matched_on"], "external_id");
    assert_eq!(row["transactions"][0]["transaction_id"], "a", "{row}");
    assert_eq!(row["transactions"][0]["wallet"], "Cold");
    assert_eq!(
        row["transactions"][0]["amount_msat"],
        9_007_199_254_740_995_i64
    );
    assert_eq!(row["transactions"][0]["review_state"], "none");
    assert_eq!(data["txids"][1]["in_book"], false);
    assert_eq!(data["txids"][1]["transactions"], json!([]));
    // One row of that day and exact amount is a candidate; four are none.
    assert_eq!(
        data["summary"]["candidates"],
        json!({"rows_with_a_date_and_an_amount": 2, "with_one_transaction": 1,
               "with_none": 0, "with_several": 1}),
        "{data}"
    );
    assert_eq!(data["candidates"][0]["is_match"], false);
    assert_eq!(data["candidates"][0]["transaction"]["transaction_id"], "g");
    assert_eq!(data["candidates"][0]["sources"][0]["cell"], "C4");
    // The book's one quarantined row has no id a file could name.
    assert_eq!(
        data["review"]["quarantined"],
        json!({"in_book": 1, "named_by_file": 0, "by_reason": []})
    );
    // Restricted: the same counts and no identifier, transaction or value.
    for name in [
        "ui_chat_files_inspect",
        "ui_chat_files_artifacts",
        "ui_chat_files_match",
    ] {
        let shown = send(name, json!({}), &remote);
        assert_eq!(shown["envelope"]["data"]["access"], "restricted", "{shown}");
        let text = shown.to_string();
        for withheld in [
            known.as_str(),
            absent.as_str(),
            "Cold",
            "Einzahlung",
            "mempool",
        ] {
            assert!(!text.contains(withheld), "{name}: {withheld} in {text}");
        }
        if name == "ui_chat_files_match" {
            assert_eq!(shown["envelope"]["data"]["summary"], data["summary"]);
            assert!(shown["envelope"]["data"].get("txids").is_none());
        }
    }
    // Nothing was written, and the egress guard (strict) never tripped.
    assert_eq!(sandbox.dump(), before);
    // Another book's turn, a chat without the file, and a path are refused.
    let mut elsewhere = local.clone();
    elsewhere["scope_profile_id"] = json!("other");
    let refused = send("ui_chat_files_match", json!({}), &elsewhere);
    assert_eq!(refused["reason"], "stale_context", "{refused}");
    let refused = send(
        "ui_chat_files_match",
        json!({}),
        &state(LOCAL, "desktop", json!({})),
    );
    assert_eq!(refused["reason"], "ai_attachment_missing", "{refused}");
    let refused = send(
        "ui_chat_files_inspect",
        json!({"file": notes.to_string_lossy()}),
        &local,
    );
    assert_eq!(refused["ok"], false, "{refused}");
}

/// The importer tests cover table inference and row classification. Here the
/// daemon must carry the selection through approval, storage and rollback.
#[test]
fn test_a_ledger_table_is_imported_from_the_sheet_and_rows_it_is_on() {
    check_ledger_import(false);
    check_ledger_import(true);
}

fn check_ledger_import(overlap: bool) {
    let sandbox = sandbox("reports");
    // The sample book has another BTC withdrawal at the exact time of the
    // workbook's sale. Exercise both an independent sale and a held one.
    if !overlap {
        sandbox.sql("UPDATE transactions SET occurred_at='2025-02-02T00:00:00Z' WHERE id='no-tax'");
    }
    let file = sandbox.base.join("Buchhaltung Mustermann.xlsx");
    std::fs::write(&file, journal_workbook()).unwrap();
    let files = attachment(&file, "spreadsheet");
    let local = state(LOCAL, "reports", files.clone());
    let remote = state(REMOTE, "reports", files);
    let send = |name, args, id| chat_file_call(&sandbox, &local, name, args, id, true);
    let rows = || {
        sandbox.query_strings(
            "SELECT t.occurred_at || ' ' || t.direction || ' ' || t.amount FROM transactions t \
             JOIN wallets w ON w.id = t.wallet_id WHERE w.label = 'Journal' ORDER BY t.occurred_at",
        )
    };
    let count = || sandbox.query_strings("SELECT CAST(count(*) AS TEXT) FROM transactions");
    let before = count();

    let analyze = "ui_wallets_analyze_file";
    let plan = "ui_wallets_import_attachment_plan";
    let apply = "ui_wallets_import_attachment_apply";
    let first = send(analyze, json!({}), "first");
    let next = &first["envelope"]["data"]["next_step"];
    assert_eq!(next["action"], "select_table", "{first}");
    let restricted = chat_file_call(&sandbox, &remote, analyze, json!({}), "restricted", true);
    for name in [
        "Buchhaltung Mustermann.xlsx",
        "Buchungen",
        "Deckblatt",
        "Kopie",
        "Erster Kauf",
    ] {
        assert!(
            !restricted.to_string().contains(name),
            "{name} in {restricted}"
        );
    }
    assert_eq!(
        restricted["envelope"]["data"]["tables_guess"][0]["sheet_name_withheld"],
        true
    );

    // Follow the model's actual suggestion and require a decision about totals.
    let mut request = json!({"new_wallet": {"label": "Journal"},
        "sheet": next["sheet_guess"], "columns_row": next["columns_row_guess"]});
    let undecided = send(plan, request.clone(), "undecided");
    assert_eq!(
        undecided["envelope"]["data"]["blockers"][0]["code"],
        "non_entry_rows_undecided"
    );
    request["non_entry_rows"] = json!("skip");
    let planned = send(plan, request.clone(), "plan");
    let preview = &planned["envelope"]["data"];
    assert_eq!(preview["ready"], true, "{planned}");
    assert_eq!(preview["rows"]["to_import"], 3);
    let request = approved(request, preview);
    assert_eq!(count(), before);

    let mut elsewhere = request.clone();
    elsewhere["sheet"] = json!(3);
    let stale = send(apply, elsewhere, "elsewhere");
    assert_eq!(stale["reason"], "import_plan_stale", "{stale}");
    assert_eq!(count(), before);
    let applied = send(apply, request, "apply");
    assert_eq!(applied["envelope"]["data"]["applied"], true, "{applied}");
    assert_eq!(
        rows(),
        [
            "2025-01-02T00:00:00Z inbound 1000000000",
            "2025-01-15T00:00:00Z inbound 2000000000",
            "2025-02-01T00:00:00Z outbound 500000000",
        ]
    );
    // The run records where its rows were read.
    let batch = applied["envelope"]["data"]["import_batch_id"].clone();
    let runs = send("ui_imports_list", json!({}), "runs");
    assert!(
        runs.to_string().contains(
            r#""source_table":{"columns_row":3,"last_row":null,"non_entry_rows":"skip","sheet":2}"#
        ),
        "{runs}"
    );

    // A held row has a review tag that the assistant cannot silently drop.
    let rollback = send(
        "ui_imports_rollback_plan",
        json!({"batch": batch}),
        "rollback_plan",
    );
    let reviewed = &rollback["envelope"]["data"];
    assert_eq!(reviewed["ready"], !overlap, "{reviewed}");
    let undone = send(
        "ui_imports_rollback",
        json!({"batch": batch, "plan_digest": reviewed["plan_digest"],
            "expected_input_version": reviewed["input_version"]}),
        "rollback",
    );
    if overlap {
        assert_eq!(reviewed["also_removed"]["transaction_tags"], 1);
        assert_eq!(undone["reason"], "rollback_blocked", "{undone}");
        assert_eq!(rows().len(), 3);
        assert_eq!(
            sandbox.query_strings(
                "SELECT t.occurred_at FROM transactions t
            JOIN transaction_tags tt ON tt.transaction_id=t.id JOIN tags g ON g.id=tt.tag_id
            WHERE g.code='import-review' AND t.excluded=1"
            ),
            ["2025-02-01T00:00:00Z"]
        );
        return;
    }
    assert_eq!(undone["ok"], true, "{undone}");
    assert_eq!(rows(), Vec::<String>::new());
    assert_eq!(count(), before);
}

#[test]
fn identify_workbook_is_local_and_never_prints_signing_material() {
    let sandbox = sandbox("desktop");
    let path = sandbox.base.join("old.xlsx");
    let known = "a".repeat(64);
    let link = format!("https://mempool.space/tx/{known}?sig=hidden");
    let words = "abandon ".repeat(12);
    std::fs::write(
        &path,
        workbook(&[
            ("Deckblatt", &[&["Altbestand"]]),
            ("Buch", &[&["Tx", "Notiz"], &[&link, &words]]),
        ]),
    )
    .unwrap();
    let before = sandbox.dump();
    let args = ["wallets", "identify", "--workbook", path.to_str().unwrap()];
    let result = sandbox.machine(&args).json();
    let data = &result["data"];
    assert_eq!(data["workbook_summary"]["sheets"], 2, "{result}");
    assert_eq!(data["workbook_summary"]["signing_material"], 1);
    assert!(data["matches"].to_string().contains(&known));
    assert_eq!(data["artifacts"]["links"][0]["host"], "mempool.space");
    for withheld in ["abandon", "sig=hidden", "://"] {
        assert!(!result.to_string().contains(withheld));
    }
    let refused = sandbox
        .machine(&[&args[..], &["--verify-on-chain"]].concat())
        .json();
    assert_eq!(refused["error"]["code"], "validation");
    assert_eq!(sandbox.dump(), before);
}

/// `ui_chat_files_keys`, `ui_chat_files_wallets_plan` and `_apply`
/// (docs/reference/ai.md#keys-in-a-workbook) through the daemon and a real
/// book: the keys of an attached file are read and compared with the book
/// without the key text reaching any result, the missing one becomes a
/// watch-only wallet only with the consent bound to its call, and the
/// address it derives is then the book's own. The sandbox forbids every
/// socket (`KASSIBER_TEST_NO_EGRESS=strict`): none of this contacts a network.
#[test]
fn test_keys_in_an_attached_file_become_watch_only_wallets() {
    // BIP32 test vector 1's master key, `wpkh(MASTER/0/*)`'s first address,
    // BIP84's "abandon … about" account key, and BIP32 test vector 1's
    // master signing key: published test vectors.
    const MASTER: &str = "xpub661MyMwAqRbcFtXgS5sYJABqqG9YLmC4Q1Rdap9gSE8NqtwybGhePY2gZ29ESFjqJoCu1Rupje8YtGqsefD265TMg7usUDFdp6W1EGMcet8";
    const MASTER_P2WPKH: &str = "bc1qp5wfcq48h6d63wyy9qz0awtpfqwwv4sma86mhz";
    const ZPUB: &str = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
    const SIGNING: &str = "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4stbPy6cq3jPPqjiChkVvvNKmPGJxWUtg6LnF5kejMRNNU3TGtRBeJgk33yuGBxrMPHi";
    let sandbox = sandbox("desktop");
    sandbox.sql(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','2025');",
    );
    let notes = sandbox.base.join("Wallets Mustermann.csv");
    std::fs::write(
        &notes,
        format!(
            "Notiz,Key,Adresse\n\
             Cold storage,{MASTER},{MASTER_P2WPKH}\n\
             Spending,{ZPUB},\n\
             Backup,{SIGNING},\n"
        ),
    )
    .unwrap();
    let files = attachment(&notes, "delimited");
    let local = state(LOCAL, "desktop", files.clone());
    let remote = state(REMOTE, "desktop", files);
    let wallets =
        || sandbox.query_strings("SELECT label FROM wallets WHERE profile_id = 'p' ORDER BY label");
    let call = |name, arguments, id, state: &Value, consented| {
        let out = chat_file_call(&sandbox, state, name, arguments, id, consented);
        let text = out.to_string();
        for secret in [
            MASTER,
            ZPUB,
            SIGNING,
            &MASTER[20..60],
            &ZPUB[20..60],
            &SIGNING[20..60],
        ] {
            assert!(!text.contains(secret), "{name} shows a key: {text}");
        }
        out
    };
    let before = sandbox.dump();
    // No alternative ledger or managed-copy route can retain this file.
    for state in [&local, &remote] {
        for (tool, args) in [
            ("ui_wallets_analyze_file", json!({"file":"file-1"})),
            (
                "ui_wallets_import_attachment_plan",
                json!({"file":"file-1","new_wallet":{"label":"Import"}}),
            ),
            (
                "ui_attachments_add_from_chat",
                json!({"file":"file-1","transaction":"a"}),
            ),
        ] {
            let refused = call(tool, args, "blocked", state, true);
            assert_eq!(
                refused["reason"], "workbook_contains_wallet_material",
                "{tool}: {refused}"
            );
        }
    }
    assert_eq!(sandbox.dump(), before);
    let read = call(
        "ui_chat_files_keys",
        json!({"file": "file-1"}),
        "keys",
        &local,
        true,
    );
    let data = &read["envelope"]["data"];
    assert_eq!(data["kind"], "workbook_keys", "{read}");
    assert_eq!(data["contacted_network"], false);
    assert_eq!(data["summary"]["keys"]["in_file"], 2, "{data}");
    assert_eq!(data["summary"]["keys"]["not_in_book"], 2);
    assert_eq!(data["summary"]["signing_material"]["found"], 1);
    assert_eq!(
        data["summary"]["addresses"]["derived_by_file_key_not_in_book"],
        1
    );
    assert_eq!(data["keys"][0]["ref"], "K1");
    assert_eq!(
        data["keys"][0]["derives"]["addresses"][0]["address"],
        MASTER_P2WPKH
    );
    // A restricted provider reads states and counts, no place or address.
    let restricted = call("ui_chat_files_keys", json!({}), "keys_r", &remote, true);
    let shown = restricted.to_string();
    for withheld in [MASTER_P2WPKH, "Cold storage", "Mustermann"] {
        assert!(!shown.contains(withheld), "{withheld} in {shown}");
    }
    assert_eq!(restricted["envelope"]["data"]["summary"], data["summary"]);
    // The plan: one watch-only wallet, its script type from the address the
    // key derives; nothing written.
    let selection = json!({"file": "file-1", "wallets": [{"key": "K1", "label": "Cold storage"}]});
    let planned = call(
        "ui_chat_files_wallets_plan",
        selection.clone(),
        "plan",
        &local,
        true,
    );
    let plan = &planned["envelope"]["data"];
    assert_eq!(plan["kind"], "chat_file_wallets_plan", "{planned}");
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(plan["wallets"][0]["script_types"], json!(["p2wpkh"]));
    assert_eq!(
        plan["wallets"][0]["first_receive_addresses"][0]["address"],
        MASTER_P2WPKH
    );
    assert_eq!(sandbox.dump(), before);
    let binding = approved(selection, plan);
    let apply = |args, id, consent| call("ui_chat_files_wallets_apply", args, id, &local, consent);
    // Not without the consent bound to its call.
    let unasked = apply(binding.clone(), "unasked", false);
    assert_eq!(unasked["reason"], "consent_required", "{unasked}");
    assert_eq!(sandbox.dump(), before);
    let applied = apply(binding.clone(), "apply", true);
    let receipt = &applied["envelope"]["data"];
    assert_eq!(receipt["kind"], "chat_file_wallets_receipt", "{applied}");
    assert_eq!(receipt["applied"], true);
    assert_eq!(receipt["synced"], false);
    assert!(
        wallets().contains(&"Cold storage".to_owned()),
        "{:?}",
        wallets()
    );
    // The book now owns the address the key derives.
    let matched = call(
        "ui_chat_files_match",
        json!({"types": ["addresses"]}),
        "match",
        &local,
        true,
    );
    let address = &matched["envelope"]["data"]["addresses"][0];
    assert_eq!(address["identify"]["status"], "owned", "{matched}");
    assert_eq!(address["identify"]["wallets"], json!(["Cold storage"]));
    // Applied again: nothing more.
    let again = apply(binding, "again", true);
    let covered = &again["envelope"]["data"];
    assert_eq!(covered["kind"], "chat_file_wallets_coverage", "{again}");
    assert_eq!(covered["already_covered"], true);
    assert_eq!(covered["applied"], false);
    assert!(covered.get("wallets").is_none());
}

#[test]
fn workbook_reference_requires_a_matched_row_and_consent_and_never_fetches() {
    let sandbox = sandbox("desktop");
    let path = sandbox.base.join("old.csv");
    let url = "https://drive.example/private/document?sig=secretquery";
    let write = |url: &str| {
        std::fs::write(&path, format!("tx,invoice\n{},{url}\n", "a".repeat(64))).unwrap()
    };
    write(url);
    let local = state(LOCAL, "desktop", attachment(&path, "delimited"));
    let call = |name, args, consent| chat_file_call(&sandbox, &local, name, args, "ref", consent);
    let plan = "ui_chat_files_reference_plan";
    let apply = "ui_chat_files_reference_apply";
    let mut selection = json!({"file":"file-1","ref":"L1","sheet":1,"cell":"B2","transaction":"b"});
    let before = sandbox.dump();
    assert_eq!(call(plan, selection.clone(), true)["ok"], false);
    selection["transaction"] = json!("a");
    let preview = call(plan, selection.clone(), true);
    let data = &preview["envelope"]["data"];
    assert_eq!(data["host"], "drive.example", "{preview}");
    let selection = approved(selection, data);
    assert_eq!(call(apply, selection.clone(), false)["ok"], false);
    write("https://drive.example/replaced");
    assert_eq!(call(apply, selection.clone(), true)["ok"], false);
    assert_eq!(sandbox.dump(), before);
    write(url);
    let kept = call(apply, selection.clone(), true);
    assert_eq!(kept["envelope"]["data"]["applied"], true, "{kept}");
    assert_eq!(
        call(apply, selection, true)["envelope"]["data"]["already_attached"],
        true
    );
    assert_eq!(sandbox.query_strings("SELECT source_url FROM attachments WHERE transaction_id='a' AND source_url LIKE 'https://drive.example/%'"),[url]);
}

#[test]
fn managed_evidence_inspection_keeps_mail_local_and_binds_the_agent_plan() {
    let sandbox = sandbox("reports");
    let file = sandbox.base.join("Private-filename.eml");
    std::fs::write(
        &file,
        b"From: private@example.test\r\nSubject: Private-subject\r\n\r\n2024-01-01 757.42 EUR",
    )
    .unwrap();
    let run = |argv: &[&str]| {
        let r = sandbox.run(argv, None);
        assert_eq!(r.code, 0, "{}", r.text());
        r.json()["data"].clone()
    };
    run(&[
        "--machine",
        "attachments",
        "add",
        "--transaction",
        "in",
        "--file",
        file.to_str().unwrap(),
    ]);
    let review = run(&[
        "--machine",
        "source-funds",
        "review-context",
        "--target-transaction",
        "in",
    ]);
    let id = review["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["original_filename"] == "Private-filename.eml")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let local = run(&[
        "--machine",
        "source-funds",
        "review-context",
        "--target-transaction",
        "in",
        "--inspect-attachment",
        id,
    ]);
    assert_eq!(local["local_candidates"]["eur"], json!(["757.42"]));
    let mut live = Live::start(&sandbox);
    let mut t = transcript("private evidence");
    let mut invoke = |name, args, call| {
        let response = output(&live.send(
            &mut t,
            &sandbox,
            tool(name, args, call, state(REMOTE, "reports", json!({}))),
        ));
        assert_eq!(response["ok"], true, "{response}");
        for hidden in [
            "local_candidates",
            "private@example.test",
            "Private-subject",
            "Private-filename",
            "757.42",
            "holder_review",
            "holder_digests",
        ] {
            assert!(!response.to_string().contains(hidden), "leaked {hidden}");
        }
        response["envelope"]["data"].clone()
    };
    let inspect = invoke(
        "ui_source_funds_evidence_inspect",
        json!({"target_transaction":"in","attachment_id":id}),
        "inspect",
    );
    assert_eq!(inspect["requires_confirmation"], true);
    let review = invoke(
        "ui_source_funds_review_context",
        json!({"target_transaction":"in","evidence_grades":true,"report_options":{"omit_sections":["identifying_details"]},"statement":{"documents":[{"attachment_id":id,"subject":"in","role":"receipt","release":"summary"}]}}),
        "plan",
    );
    let mut args = review["recipe"].clone();
    args["target_transaction"] = json!("in");
    args["expected_review_fingerprint"] = review["review_fingerprint"].clone();
    let saved = invoke("ui_source_funds_cases_save", args, "save");
    assert_eq!(
        saved["disclosure_preview"]["statement"]["documents"][0]["kind"],
        "email"
    );
    live.finish();
}

#[test]
fn wallet_inventory_pages_are_acknowledged_and_redacted_for_ai_and_mcp() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = sandbox("empty");
    sandbox.sql(r#"INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2026');
        INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('cold','w','p','Cold','descriptor','{"source_format":"wasabi_bundle","network":"regtest"}','2026'),
              ('missing','w','p','Missing','descriptor','{}','2026');
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<501)
        INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,address,address_label,first_seen_at,last_seen_at)
        SELECT 'i'||i,'w','p','cold','wasabi','wasabi_bundle','bitcoin','regtest','BTC',i*1000,printf('%064x',i),0,printf('%064x',i)||':0','confirmed','private-address','private-label','2026','2026' FROM n"#);
    let access = sandbox.path("agents.json");
    std::fs::write(
        &access,
        r#"{"agent_access":"full","grant":"read","mcp_enabled":true,"schema_version":1}"#,
    )
    .unwrap();
    std::fs::set_permissions(access, std::fs::Permissions::from_mode(0o600)).unwrap();
    let remote = state(REMOTE, "desktop", json!({}));
    let ai = |args| chat_file_call(&sandbox, &remote, "ui_wallets_utxos", args, "coins", false);
    let mcp = |args: &Value| {
        sandbox
            .machine(&[
                "mcp",
                "call",
                "--workspace",
                "w",
                "--profile",
                "p",
                "--tool",
                "wallets_utxos",
                "--arguments",
                &args.to_string(),
            ])
            .json()
    };
    let args = json!({"wallet":"cold","inventory_page":1});
    for data in [
        &ai(args.clone())["envelope"]["data"],
        &mcp(&args)["data"]["data"],
    ] {
        assert_eq!(data["inventory_page"], 1, "{data}");
        assert_eq!(data["summary"]["count"], 501);
        assert_eq!(data["utxos"].as_array().unwrap().len(), 1);
        assert_eq!(data["utxos"][0]["id"], "i501");
        assert!(!data.to_string().contains("private-"));
    }
    // An unsupported source returns no page, like a legacy daemon.
    let missing = json!({"wallet":"missing","inventory_page":0});
    assert_eq!(ai(missing.clone())["ok"], false);
    assert_eq!(mcp(&missing)["error"]["code"], "validation");
}

#[test]
fn bitcoin_account_groups_are_scoped_local_and_redacted_across_callers() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = sandbox("empty");
    sandbox.sql(r#"INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2026');
        INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
        INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
        VALUES('p','network','signet','{}','{}','test','2026');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('one','w','p','First','descriptor','{"descriptor":"wpkh(tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6/<0;1>/*)","chain":"bitcoin","network":"signet"}','2026'),
        ('two','w','p','Second','descriptor','{"descriptor":"wpkh(tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92/<0;1>/*)","chain":"bitcoin","network":"signet"}','2026');"#);
    let remote = state(REMOTE, "desktop", json!({}));
    let call = |name: &str, args: Value, consent: bool| {
        chat_file_call(&sandbox, &remote, name, args, "groups", consent)
    };
    let request = |kind: &str, args: Value| {
        sandbox
            .daemon(&[json!({"kind":kind,"args":args,"request_id":"r"})])
            .iter()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .find(|r| r["request_id"] == "r")
            .unwrap()
    };
    let options = call("ui_wallets_groups_options", json!({}), false);
    let data = &options["envelope"]["data"];
    assert_eq!(options["ok"], true, "{options}");
    assert_eq!(data["activates_group_schema"], true);
    let save = json!({"members":["one","two"],"label":"Family","revision":data["revision"],"expected_input_version":data["input_version"]});
    assert_eq!(
        call("ui_wallets_groups_save", save.clone(), false)["reason"],
        "consent_required"
    );
    assert_eq!(
        request("ui.wallets.groups.save", save.clone())["kind"],
        "error"
    );
    let access = sandbox.path("agents.json");
    std::fs::write(
        &access,
        r#"{"agent_access":"full","grant":"operator","mcp_enabled":true,"schema_version":1}"#,
    )
    .unwrap();
    std::fs::set_permissions(&access, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mcp_save = |args: &Value| {
        sandbox.machine(&[
            "mcp",
            "call",
            "--workspace",
            "w",
            "--profile",
            "p",
            "--tool",
            "wallets_groups_save",
            "--arguments",
            &args.to_string(),
        ])
    };
    let denied = mcp_save(&save);
    assert_eq!(
        denied.json()["error"]["code"],
        "interaction_required",
        "{}",
        denied.text()
    );
    assert_eq!(
        denied.json()["error"]["details"]["reason"],
        "account_group_upgrade_required"
    );
    assert_eq!(
        request("ui.wallets.groups.options", json!({}))["data"]["activates_group_schema"],
        true
    );
    let done = call("ui_wallets_groups_save", save, true);
    assert_eq!(done["ok"], true, "{done}");
    let group = &done["envelope"]["data"]["group"];
    sandbox.sql("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,direction,asset,amount,created_at)
        VALUES ('local-a','w','p','one',printf('%064x',10),'txid','a','2026','inbound','BTC',1000,'2026'),
               ('local-b','w','p','one',printf('%064X',10),'txid','b','2026','inbound','BTC',2000,'2026')");
    let list = call("ui_wallets_groups_list", json!({}), false);
    assert_eq!(
        list["envelope"]["data"]["groups"][0]["group"], *group,
        "{list}"
    );
    let args = json!({
        "group":group, "version":list["envelope"]["data"]["groups"][0]["version"], "page":0
    });
    let desktop = request("ui.wallets.groups.activity", args.clone());
    assert_eq!(
        desktop["data"]["entries"][0]["observations"][0]["records"][1]["id"], "local-b",
        "{desktop}"
    );
    let activity = call("ui_wallets_groups_activity", args.clone(), false);
    assert_eq!(activity["ok"], true, "{activity}");
    let mcp = sandbox
        .machine(&[
            "mcp",
            "call",
            "--workspace",
            "w",
            "--profile",
            "p",
            "--tool",
            "wallets_groups_activity",
            "--arguments",
            &args.to_string(),
        ])
        .json();
    for data in [&activity["envelope"]["data"], &mcp["data"]["data"]] {
        let leg = &data["entries"][0]["observations"][0];
        assert_eq!(leg["count"], 2, "{data}");
        assert!(leg.get("records").is_none() && leg["id"].is_null());
    }
    for result in [&options, &list, &activity] {
        for private in [
            "tpub",
            "wpkh(",
            "binding",
            "config_json",
            "derivation",
            "fingerprint",
        ] {
            assert!(!result.to_string().contains(private), "{private}");
        }
    }
    let cli = sandbox.machine(&["wallets", "list"]);
    let rows = cli.json();
    assert_eq!(cli.code, 0, "{rows}");
    let accounts = rows["data"].as_array().unwrap();
    assert_eq!(accounts.len(), 2);
    for account in accounts {
        assert_eq!(
            account["wallet_group"],
            json!({"id":group,"label":"Family"})
        );
    }
    let selected = request("ui.wallets.groups.options", json!({"group":group}));
    assert_eq!(selected["data"]["activates_group_schema"], false);
    let edit = json!({"group":group,"members":["one","two"],"label":"Household",
        "revision":selected["data"]["revision"],"expected_input_version":selected["data"]["input_version"]});
    let edited = mcp_save(&edit);
    assert_eq!(edited.code, 0, "{}", edited.text());
    assert_eq!(
        mcp_save(&edit).json()["error"]["code"],
        "wallet_accounts_changed"
    );
    let selected = request("ui.wallets.groups.options", json!({"group":group}));
    assert_eq!(selected["data"]["label"], "Household");
    let mut dissolve = json!({"group":group,"expected_input_version":selected["data"]["input_version"],"revision":selected["data"]["revision"],
        "expected_scope":{"profile_id":"other","workspace_id":"w"}});
    assert_eq!(
        request("ui.wallets.groups.dissolve", dissolve.clone())["error"]["code"],
        "stale_context"
    );
    dissolve["expected_scope"]["profile_id"] = json!("p");
    assert_eq!(
        request("ui.wallets.groups.dissolve", dissolve)["data"]["dissolved"],
        true
    );
    assert!(sandbox
        .query_strings("SELECT wallet_id FROM bitcoin_account_memberships")
        .is_empty());
    let fresh = call("ui_wallets_groups_options", json!({}), false);
    let options = &fresh["envelope"]["data"];
    assert_eq!(options["activates_group_schema"], false);
    let recreated = mcp_save(&json!({"members":["one","two"],"label":"Family",
        "revision":options["revision"],"expected_input_version":options["input_version"]}));
    assert_eq!(recreated.code, 0, "{}", recreated.text());
}

#[test]
fn wallet_addresses_require_full_access_and_stay_in_the_pinned_book() {
    use std::os::unix::fs::PermissionsExt;

    // A real, empty signet observer at genesis. BDK stores the block hash in
    // serialized byte order, while the freshness checkpoint uses display order.
    let sandbox = sandbox("empty");
    let key = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";
    let config = json!({"descriptor":format!("wpkh({key}/0/*)"),
        "change_descriptor":format!("wpkh({key}/1/*)"), "chain":"bitcoin","network":"signet"});
    let observer =
        kassiber_wallets::observer_state::instance_id("cold", "cold", "descriptor:default");
    let genesis = kassiber_chain::genesis::hash("bitcoin", "signet").unwrap();
    let hash: String = (0..64)
        .step_by(2)
        .rev()
        .map(|i| &genesis[i..i + 2])
        .collect();
    let checkpoint = json!({"observer_instances":{(observer.as_str()):{
        "observer":"bdk","tip_height":0,"tip_hash":genesis
    }}});
    let snapshot = json!({"schema_version":1,"bdk_changeset":{
        "schema_version":1,"network":"SIGNET","descriptor":config["descriptor"],
        "change_descriptor":config["change_descriptor"],"local_chain":[{"height":0,"hash":hash}],
        "tx_graph":{"txs":[],"txouts":[],"anchors":[],"last_seen":[],"first_seen":[],"last_evicted":[]},
        "indexer":[],"locked_outpoints":[]
    }});
    sandbox.sql(&format!("INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2026'),('q','w','Other','2026');
        INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
        INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
        VALUES('p','network','signet','{{}}','{{}}','test','2026');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('cold','w','p','Cold','descriptor','{config}','2026');
        INSERT INTO chain_observer_instances VALUES('{observer}','w','p','cold','cold','descriptor:default','bdk','bitcoin','signet',1,7,'{snapshot}','2026','2026');
        INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,last_success_at,updated_at,checkpoint_json)
        VALUES('p','onchain_wallet:cold','onchain_wallet','Cold','2026','2026','{checkpoint}');"));

    let args = json!({"wallet":"cold","branch":1,"index":4,"count":2});
    let access = |mode: &str| {
        let path = sandbox.path("agents.json");
        std::fs::write(
            &path,
            json!({"agent_access":mode,"grant":"read","mcp_enabled":true,"schema_version":1})
                .to_string(),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    let mcp = |profile: &str, request: &Value| {
        sandbox
            .machine(&[
                "mcp",
                "call",
                "--workspace",
                "w",
                "--profile",
                profile,
                "--tool",
                "wallets_addresses",
                "--arguments",
                &request.to_string(),
            ])
            .json()
    };
    access("restricted");
    assert_eq!(mcp("p", &args)["error"]["code"], "agent_access_restricted");
    access("full");
    // The active book already contains this wallet. A terminal server
    // following the active context must still refuse the disclosure.
    let messages = [
        json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"capabilities":{},"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":"ordinary","method":"tools/call","params":{"name":"status","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":"range","method":"tools/call","params":{"name":"wallets_addresses","arguments":args}}),
    ];
    let result = |lines: &[String], id: &str| {
        lines
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|reply| reply["id"] == id)
            .unwrap()["result"]["structuredContent"]
            .clone()
    };
    let check_pin_required = |flags: &[&str], label: &str| {
        let lines = crate::mcp::serve(&sandbox, &messages, flags);
        assert_eq!(result(&lines, "ordinary")["book"]["profile"], label);
        let range = result(&lines, "range");
        assert_eq!(range["error"]["code"], "book_pin_required");
        assert!(range.get("data").is_none());
    };
    check_pin_required(&[], "Book");
    // Reassign the other book's label to the book containing the wallet.
    // Ordinary reads still accept labels. Address disclosure requires both IDs.
    sandbox.sql(
        "UPDATE profiles SET label='Renamed' WHERE id='q';
         UPDATE profiles SET label='Other' WHERE id='p';",
    );
    check_pin_required(&["--workspace", "w", "--profile", "Other"], "Other");
    check_pin_required(&["--workspace", "Main", "--profile", "p"], "Other");
    let empty_pin = sandbox
        .machine(&[
            "mcp",
            "call",
            "--workspace",
            "",
            "--profile",
            "",
            "--tool",
            "wallets_addresses",
            "--arguments",
            &args.to_string(),
        ])
        .json();
    assert_eq!(empty_pin["error"]["code"], "book_pin_required");
    assert_eq!(mcp("q", &args)["error"]["code"], "addresses_unavailable");
    for (field, value) in [
        ("export", json!(true)),
        ("path", json!("addresses.csv")),
        ("count", json!(21)),
    ] {
        let mut invalid = args.clone();
        invalid[field] = value;
        assert_eq!(mcp("p", &invalid)["error"]["code"], "validation", "{field}");
    }
    let reply = mcp("p", &args);
    let data = &reply["data"]["data"];
    assert_eq!(data["branch"], 1, "{reply}");
    let rows = data["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["index"], 4);
    assert_eq!(rows[1]["index"], 5);
    assert_eq!(rows[0]["outputs"], 0);
    assert_eq!(rows[0]["coins"], 0);
    assert_eq!(rows[0]["balance_msat"], 0);
    assert!(rows[0]["address"].as_str().unwrap().starts_with("tb1"));
    assert_ne!(rows[0]["address"], rows[1]["address"]);
    assert!(!reply.to_string().contains(key));

    let full = state(REMOTE, "desktop", json!({"provider_full_access":true}));
    let read = |consent| {
        chat_file_call(
            &sandbox,
            &full,
            "ui_wallets_addresses",
            args.clone(),
            "range",
            consent,
        )
    };
    assert_eq!(read(false)["reason"], "consent_required");
    assert_eq!(read(true)["envelope"]["data"], *data);
}

#[test]
fn signers_need_full_access_and_stay_in_the_pinned_book_without_fingerprints() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = sandbox("empty");
    let config = json!({"descriptor":"wsh(sortedmulti(1,tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6/<0;1>/*,tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92/<0;1>/*))","chain":"bitcoin","network":"signet"});
    let (txid, wtxid) = ("0a".repeat(32), "0b".repeat(32));
    sandbox.sql(&format!("INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2026'),('q','w','Other','2026');
        INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
        INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
        VALUES('p','network','signet','{{}}','{{}}','test','2026');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        VALUES('safe','w','p','Safe','descriptor','{config}','2026');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,direction,asset,amount,created_at)
        VALUES('pay','w','p','safe','{txid}','txid','a','2026','outbound','BTC',1000,'2026');"));

    // The user names both keys in the desktop and has checked one payment.
    let desktop = |kind: &str, mut args: Value| {
        args["expected_scope"] = json!({"workspace_id":"w","profile_id":"p"});
        sandbox
            .daemon(&[json!({"kind":kind,"args":args,"request_id":"r"})])
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|reply| reply["request_id"] == "r")
            .unwrap()["data"]
            .clone()
    };
    let wallet = desktop("ui.wallets.signers", json!({"wallet":"safe"}));
    let keys: Vec<String> = wallet["signers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key["fingerprint"].as_str().unwrap().to_owned())
        .collect();
    let mut names = json!({});
    names[&keys[0]] = json!("");
    names[&keys[1]] = json!("Alice");
    let policy = wallet["policy"].as_str().unwrap();
    let named = desktop(
        "ui.wallets.signers.rename",
        json!({"wallet":"safe","policy":policy,"revision":wallet["revision"],"names":names}),
    );
    assert_eq!(named["signers"][1]["name"], "Alice", "{named}");
    let evidence = json!([txid, wtxid, [keys[1]]]);
    let mut signed = json!({});
    signed[&keys[1]] = json!("Alice");
    sandbox.sql(&format!("INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
        VALUES('p','safe','{policy}','witness','{evidence}','{txid}','{signed}','2026-12-22T10:00:00Z')"));

    let access = |mode: &str| {
        let path = sandbox.path("agents.json");
        std::fs::write(
            &path,
            json!({"agent_access":mode,"grant":"read","mcp_enabled":true,"schema_version":1})
                .to_string(),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    let full = state(REMOTE, "desktop", json!({"provider_full_access":true}));
    let alice = json!([{"number":2,"name":"Alice"}]);
    let time = "2026-12-22T10:00:00Z";
    for (tool, args, expected) in [
        (
            "wallets_signers",
            json!({"wallet":"safe"}),
            json!({"supported":true,"wallet":"safe","required":1,"total":2,"next":null,
                "signers":[{"number":1,"name":""},{"number":2,"name":"Alice"}],
                "payments":[{"source":"witness","time":time,"count":1,"transaction":"pay","keys":alice}]}),
        ),
        (
            "transactions_signatures",
            json!({"transaction":"pay"}),
            json!({"supported":true,"wallet":"safe","required":1,"total":2,"next":null,
                "count":1,"versions":false,"unchecked":false,"transaction":"pay",
                "checks":[{"source":"witness","time":time,"keys":alice}]}),
        ),
    ] {
        let mcp = |profile: &str, args: &Value| {
            sandbox
                .machine(&[
                    "mcp",
                    "call",
                    "--workspace",
                    "w",
                    "--profile",
                    profile,
                    "--tool",
                    tool,
                    "--arguments",
                    &args.to_string(),
                ])
                .json()
        };
        access("restricted");
        assert_eq!(mcp("p", &args)["error"]["code"], "agent_access_restricted");
        access("full");
        assert_eq!(mcp("Book", &args)["error"]["code"], "book_pin_required");
        assert_eq!(mcp("q", &args)["data"]["data"], json!({"supported":false}));
        let reply = mcp("p", &args);
        assert_eq!(reply["data"]["data"], expected, "{reply}");
        let chat = |consent| {
            chat_file_call(
                &sandbox,
                &full,
                &format!("ui_{tool}"),
                args.clone(),
                "signers",
                consent,
            )
        };
        assert_eq!(chat(false)["reason"], "consent_required");
        assert_eq!(chat(true)["envelope"]["data"], expected);
    }
}
