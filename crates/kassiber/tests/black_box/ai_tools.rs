//! The AI tool executor through the daemon's test-harness kinds
//! (`test.ai_tool`, `test.ai_consent_preview`, `test.ai_custody_record`) on
//! the empty, desktop and reports fixture books. The request lists the
//! Python parity tests built from the live registries are frozen under
//! `tests/black_box/ai/`; each session's records and the rows it changed
//! are pinned. Replaces the kill-holding tests of `tests/test_rust_ai_tools.py`.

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
fn test_read_tools_match_python_on_every_fixture() {
    let mut t = transcript("ai_tools/read_tools");
    let results = run_all(
        &mut t,
        include_str!("ai/read_tools_match_python_on_every_fixture.json"),
        place_attachment,
    );
    assert_eq!(results.len(), 3);
    for (fixture, records) in &results {
        let compared = records
            .iter()
            .filter(|r| {
                let result = tool_result(r);
                result["reason"] != "consent_required" && result["reason"] != "not_implemented"
            })
            .count();
        assert!(compared > 200, "{fixture}: {compared}");
    }
    t.finish();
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
fn test_custody_audit_records_match_python() {
    let mut t = transcript("ai_tools/custody_audit_records");
    run_all(
        &mut t,
        include_str!("ai/custody_audit_records_match_python.json"),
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
        assert_eq!(output(&again)["reason"], "import_plan_stale");
        // A restricted provider never sees the file's values.
        let shown = restricted["data"]["output"].as_str().unwrap();
        for value in ["Kraken ledger", "2025-01-02", "1000000000"] {
            assert!(!shown.contains(value), "{value}");
        }
    }
    t.finish();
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

/// The paths of the values the secret floor blanked in a model's copy.
fn blanked(value: &Value, path: &str, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => fields
            .iter()
            .for_each(|(key, item)| blanked(item, &format!("{path}.{key}"), found)),
        Value::Array(items) => items
            .iter()
            .for_each(|item| blanked(item, &format!("{path}[]"), found)),
        Value::String(text) if text == "<redacted>" => found.push(path.to_owned()),
        _ => {}
    }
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
    let files = json!({"chat_files": [{"id": "file-1",
        "source_file": notes.to_string_lossy(), "filename": "Belege Kunde Mustermann.csv",
        "kind": "delimited", "new": true, "token": "t"}]});
    let local = state(LOCAL, "desktop", files.clone());
    let remote = state(REMOTE, "desktop", files.clone());
    let before = sandbox.dump();
    let send = |name: &str, arguments: Value, id: &str, state: Value| -> Value {
        let mut request = tool(name, arguments, id, state);
        request["request_id"] = json!(id);
        let records: Vec<Value> = sandbox
            .daemon(&[request])
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["request_id"] != "stop")
            .collect();
        let record = records.last().unwrap();
        // The model's copy: nothing blanked, no link, no path, no file name.
        let copy = record["data"]["output"].as_str().unwrap();
        let mut found = Vec::new();
        blanked(&serde_json::from_str(copy).unwrap(), "", &mut found);
        assert!(found.is_empty(), "the model reads <redacted> at {found:?}");
        for withheld in [
            "://",
            "secretquery",
            "Mustermann",
            &*sandbox.base.to_string_lossy(),
        ] {
            assert!(!copy.contains(withheld), "{name}: {withheld} in {copy}");
        }
        output(record)
    };
    // With full access: what the file is, what it names, what the book holds.
    let manifest = send("ui_chat_files_inspect", json!({}), "look", local.clone());
    let data = &manifest["envelope"]["data"];
    assert_eq!(data["kind"], "workbook_manifest", "{manifest}");
    assert_eq!(data["file_id"], "file-1");
    assert_eq!(data["found"]["txids"], 2, "{data}");
    assert_eq!(data["found"]["links"], 1, "{data}");
    let window = send(
        "ui_chat_files_inspect",
        json!({"file": "file-1", "sheet": 1, "start_row": 2, "max_rows": 1}),
        "rows",
        local.clone(),
    );
    let data = &window["envelope"]["data"];
    assert_eq!(
        data["rows"][0]["cells"]["B"]["text"], "Einzahlung laut Kunde",
        "{data}"
    );
    assert_eq!(data["next_start_row"], 3);
    let listed = send("ui_chat_files_artifacts", json!({}), "list", local.clone());
    let data = &listed["envelope"]["data"];
    assert_eq!(data["txids"][0]["txid"], known.as_str(), "{data}");
    assert_eq!(data["txids"][0]["sources"][0]["cell"], "D2");
    assert_eq!(data["links"][0]["class"], "explorer_tx");
    assert_eq!(data["links"][0]["host"], "mempool.space");
    let matched = send("ui_chat_files_match", json!({}), "match", local.clone());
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
    for (name, id) in [
        ("ui_chat_files_inspect", "look_r"),
        ("ui_chat_files_artifacts", "list_r"),
        ("ui_chat_files_match", "match_r"),
    ] {
        let shown = send(name, json!({}), id, remote.clone());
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
    let mut elsewhere = files.clone();
    elsewhere["provider_kind"] = json!("local");
    elsewhere["provider_on_device"] = json!(true);
    elsewhere["scope_workspace_id"] = json!("w");
    elsewhere["scope_profile_id"] = json!("other");
    let refused = send("ui_chat_files_match", json!({}), "elsewhere", elsewhere);
    assert_eq!(refused["reason"], "stale_context", "{refused}");
    let refused = send(
        "ui_chat_files_match",
        json!({}),
        "nofile",
        state(LOCAL, "desktop", json!({})),
    );
    assert_eq!(refused["reason"], "ai_attachment_missing", "{refused}");
    let refused = send(
        "ui_chat_files_inspect",
        json!({"file": notes.to_string_lossy()}),
        "path",
        local,
    );
    assert_eq!(refused["ok"], false, "{refused}");
}

/// A stored (uncompressed) ZIP archive: enough of the format for the
/// workbook readers, which check each member's CRC and local header.
fn stored_zip(members: &[(&str, String)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, content) in members {
        let mut crc = flate2::Crc::new();
        crc.update(content.as_bytes());
        let offset = out.len() as u32;
        let entry = |signature: u32, central: bool, to: &mut Vec<u8>| {
            to.extend(signature.to_le_bytes());
            if central {
                to.extend(20u16.to_le_bytes());
            }
            // Version, flags, method (stored), time, date.
            for field in [20u16, 0, 0, 0, 0x21] {
                to.extend(field.to_le_bytes());
            }
            to.extend(crc.sum().to_le_bytes());
            to.extend((content.len() as u32).to_le_bytes());
            to.extend((content.len() as u32).to_le_bytes());
            to.extend((name.len() as u16).to_le_bytes());
            to.extend(0u16.to_le_bytes());
            if central {
                // Comment, disk, internal and external attributes, offset.
                to.extend([0u8; 10]);
                to.extend(offset.to_le_bytes());
            }
            to.extend(name.as_bytes());
        };
        entry(0x0403_4b50, false, &mut out);
        out.extend(content.as_bytes());
        entry(0x0201_4b50, true, &mut directory);
    }
    let start = out.len() as u32;
    out.extend(&directory);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((members.len() as u16).to_le_bytes());
    out.extend((members.len() as u16).to_le_bytes());
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// A workbook of `sheets` (name, rows of cells; a cell that parses as a
/// number is stored as one, an empty cell is left out).
fn workbook(sheets: &[(&str, &[&[&str]])]) -> Vec<u8> {
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let (mut overrides, mut list, mut targets) = (String::new(), String::new(), String::new());
    let mut members = vec![];
    for (at, (name, rows)) in sheets.iter().enumerate() {
        let n = at + 1;
        overrides.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        list.push_str(&format!(
            r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#
        ));
        targets.push_str(&format!(
            r#"<Relationship Id="rId{n}" Type="{RELS}/worksheet" Target="worksheets/sheet{n}.xml"/>"#
        ));
        let mut data = String::new();
        for (r, cells) in rows.iter().enumerate() {
            data.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (c, cell) in cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| !cell.is_empty())
            {
                let at = format!("{}{}", (b'A' + c as u8) as char, r + 1);
                if cell.parse::<f64>().is_ok() {
                    data.push_str(&format!(r#"<c r="{at}"><v>{cell}</v></c>"#));
                } else {
                    data.push_str(&format!(
                        r#"<c r="{at}" t="inlineStr"><is><t>{cell}</t></is></c>"#
                    ));
                }
            }
            data.push_str("</row>");
        }
        members.push((
            format!("xl/worksheets/sheet{n}.xml"),
            format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{data}</sheetData></worksheet>"#),
        ));
    }
    members.push((
        "[Content_Types].xml".to_owned(),
        format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{overrides}</Types>"#),
    ));
    members.push((
        "xl/workbook.xml".to_owned(),
        format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{RELS}"><sheets>{list}</sheets></workbook>"#),
    ));
    members.push((
        "xl/_rels/workbook.xml.rels".to_owned(),
        format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{targets}</Relationships>"#),
    ));
    let members: Vec<(&str, String)> = members
        .iter()
        .map(|(name, content)| (name.as_str(), content.clone()))
        .collect();
    stored_zip(&members)
}

/// A ledger on the second sheet of a workbook, below a two-row title, with a
/// subtotal and a total (docs/reference/imports.md#where-the-table-is):
/// through the daemon the assistant is told where the table is, selects it
/// with `sheet` and `columns_row`, decides the rows that are not entries,
/// and imports exactly the entries. The approval is bound to the selection,
/// the run records it, and the run's rollback removes the rows again.
#[test]
fn test_a_ledger_table_is_imported_from_the_sheet_and_rows_it_is_on() {
    let sandbox = sandbox("reports");
    let journal: &[&[&str]] = &[
        &["Buchungsjournal 2025"],
        &["Konto: Hauptwallet"],
        &["Datum", "Typ", "Betrag", "Notiz"],
        &["2025-01-02", "Kauf", "0.01", "Erster Kauf"],
        &["2025-01-15", "Kauf", "0.02", "Zweiter Kauf"],
        &["Zwischensumme", "", "0.03"],
        &["2025-02-01", "Verkauf", "0.005", "Teilverkauf"],
        &["Summe", "", "0.025"],
    ];
    let cover: &[&[&str]] = &[&["Kunde Mustermann GmbH"], &["Steuerjahr 2025"]];
    let file = sandbox.base.join("Buchhaltung Mustermann.xlsx");
    std::fs::write(
        &file,
        workbook(&[
            ("Deckblatt", cover),
            ("Buchungen", journal),
            ("Kopie", journal),
        ]),
    )
    .unwrap();
    let files = json!({"chat_files": [{"id": "file-1",
        "source_file": file.to_string_lossy(), "filename": "Buchhaltung Mustermann.xlsx",
        "kind": "spreadsheet", "new": true, "token": "t"}]});
    let local = state(LOCAL, "reports", files.clone());
    let remote = state(REMOTE, "reports", files);
    let send = |name: &str, arguments: Value, id: &str, state: &Value| -> Value {
        let mut request = tool(name, arguments, id, state.clone());
        request["request_id"] = json!(id);
        let records: Vec<Value> = sandbox
            .daemon(&[request])
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["request_id"] != "stop")
            .collect();
        let record = records.last().unwrap();
        // The model's copy: no key blanked by the secret floor, no path.
        let copy = record["data"]["output"].as_str().unwrap();
        let mut found = Vec::new();
        blanked(&serde_json::from_str(copy).unwrap(), "", &mut found);
        assert!(
            found.is_empty(),
            "the model reads <redacted> at {found:?}: {copy}"
        );
        assert!(!copy.contains(&*sandbox.base.to_string_lossy()), "{copy}");
        output(record)
    };
    let rows = || {
        sandbox.query_strings(
            "SELECT t.occurred_at || ' ' || t.direction || ' ' || t.amount FROM transactions t \
             JOIN wallets w ON w.id = t.wallet_id WHERE w.label = 'Journal' ORDER BY t.occurred_at",
        )
    };
    let count = || sandbox.query_strings("SELECT CAST(count(*) AS TEXT) FROM transactions");
    let before = count();

    // Read as it is, the file opens on its cover sheet: the analysis names
    // the sheets that hold tables and where to read instead.
    let first = send("ui_wallets_analyze_file", json!({}), "first", &local);
    let data = &first["envelope"]["data"];
    assert_eq!(data["confident"], false, "{first}");
    assert_eq!(data["tables_guess"][0]["sheet_name"], "Buchungen");
    assert_eq!(data["tables_guess"][0]["range"], "A3:D8");
    assert_eq!(data["next_step"]["action"], "select_table");
    assert_eq!(data["next_step"]["sheet_guess"], 2);
    assert_eq!(data["next_step"]["columns_row_guess"], 3);
    // A restricted provider reads the same by number, without a sheet name.
    let restricted = send("ui_wallets_analyze_file", json!({}), "first_r", &remote);
    let shown = restricted.to_string();
    for name in ["Buchungen", "Deckblatt", "Kopie", "Erster Kauf"] {
        assert!(!shown.contains(name), "{name} in {shown}");
    }
    let data = &restricted["envelope"]["data"];
    assert_eq!(data["tables_guess"][0]["sheet_name_withheld"], true);
    assert_eq!(data["next_step"]["sheet_guess"], 2);

    // The sheet alone starts with its title: pass the row of the labels.
    let target = json!({"new_wallet": {"label": "Journal"}});
    let with = |extra: Value| {
        let mut request = target.clone();
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        request
    };
    let titled = send(
        "ui_wallets_import_attachment_plan",
        with(json!({"sheet": "Buchungen"})),
        "titled",
        &local,
    );
    let blocker = &titled["envelope"]["data"]["blockers"][0];
    assert_eq!(blocker["code"], "header_is_preamble", "{titled}");
    assert_eq!(blocker["remediation"]["action"], "pass_columns_row");
    assert_eq!(blocker["remediation"]["columns_row_guess"], 3);
    assert!(blocker["remediation"].get("desktop_only").is_none());

    // The table where it is: three entries; the subtotal and the total are
    // named and block until the model has decided them.
    let selected = json!({"sheet": 2, "columns_row": 3});
    let analyzed = send("ui_wallets_analyze_file", selected.clone(), "table", &local);
    let data = &analyzed["envelope"]["data"];
    assert_eq!(data["columns"], json!(["Datum", "Typ", "Betrag", "Notiz"]));
    assert_eq!(data["rows_read"], 3, "{analyzed}");
    assert_eq!(data["mapped"], 3);
    assert_eq!(data["table"]["sheet_name"], "Buchungen");
    assert_eq!(
        data["non_entry_rows_guess"]["classes"],
        json!([{"class": "subtotal", "count": 1, "rows": [6]},
               {"class": "total", "count": 1, "rows": [8]}])
    );
    assert_eq!(data["next_step"]["action"], "decide_non_entry_rows");
    let undecided = send(
        "ui_wallets_import_attachment_plan",
        with(selected.clone()),
        "undecided",
        &local,
    );
    let data = &undecided["envelope"]["data"];
    assert_eq!(data["ready"], false, "{undecided}");
    assert_eq!(data["blockers"][0]["code"], "non_entry_rows_undecided");
    assert_eq!(
        data["blockers"][0]["remediation"]["field"],
        "non_entry_rows"
    );

    let request = with(json!({"sheet": 2, "columns_row": 3, "non_entry_rows": "skip"}));
    let planned = send(
        "ui_wallets_import_attachment_plan",
        request.clone(),
        "plan",
        &local,
    );
    let plan = &planned["envelope"]["data"];
    assert_eq!(plan["ready"], true, "{planned}");
    assert_eq!(plan["rows"]["to_import"], 3);
    assert_eq!(plan["table"]["selected"]["sheet"], 2);
    assert_eq!(plan["non_entry_rows"]["decision"], "skip");
    let approved = |request: &Value| {
        let mut approved = request.clone();
        for (key, value) in plan["apply_with"].as_object().unwrap() {
            approved[key] = value.clone();
        }
        approved
    };
    // Planning wrote nothing, and the approval does not carry over to the
    // same table on another sheet or to the rows left undecided.
    assert_eq!(count(), before);
    let mut elsewhere = request.clone();
    elsewhere["sheet"] = json!(3);
    let stale = send(
        "ui_wallets_import_attachment_apply",
        approved(&elsewhere),
        "elsewhere",
        &local,
    );
    assert_eq!(stale["reason"], "import_plan_stale", "{stale}");
    let blocked = send(
        "ui_wallets_import_attachment_apply",
        approved(&with(selected)),
        "blocked",
        &local,
    );
    assert_eq!(blocked["reason"], "import_plan_blocked", "{blocked}");
    assert_eq!(count(), before);

    // Applied: exactly the entry rows are in the book.
    let applied = send(
        "ui_wallets_import_attachment_apply",
        approved(&request),
        "apply",
        &local,
    );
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
    let runs = send("ui_imports_list", json!({}), "runs", &local);
    assert!(
        runs.to_string().contains(
            r#""source_table":{"columns_row":3,"last_row":null,"non_entry_rows":"skip","sheet":2}"#
        ),
        "{runs}"
    );

    // Rolled back: the rows are gone again.
    let rollback = send(
        "ui_imports_rollback_plan",
        json!({"batch": batch}),
        "rollback_plan",
        &local,
    );
    let reviewed = &rollback["envelope"]["data"];
    let undone = send(
        "ui_imports_rollback",
        json!({"batch": batch, "plan_digest": reviewed["plan_digest"],
            "expected_input_version": reviewed["input_version"]}),
        "rollback",
        &local,
    );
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

/// One chat-file tool call through the daemon, as the chat loop runs it
/// once the user approved (`consented`): the model's copy of the result,
/// checked for what must never be in it.
fn chat_file_call(
    sandbox: &Sandbox,
    name: &str,
    arguments: Value,
    id: &str,
    state: Value,
    consented: bool,
) -> Value {
    let mut request = tool(name, arguments, id, state);
    if !consented {
        request["args"]["state"]["consented_call_ids"] = json!([]);
    }
    request["request_id"] = json!(id);
    let records: Vec<Value> = sandbox
        .daemon(&[request])
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["request_id"] != "stop")
        .collect();
    let record = records.last().unwrap();
    let copy = record["data"]["output"]
        .as_str()
        .unwrap_or_else(|| panic!("{name}: {record}"));
    let mut found = Vec::new();
    blanked(&serde_json::from_str(copy).unwrap(), "", &mut found);
    assert!(found.is_empty(), "the model reads <redacted> at {found:?}");
    for withheld in ["://", "secretquery", &*sandbox.base.to_string_lossy()] {
        assert!(!copy.contains(withheld), "{name}: {withheld} in {copy}");
    }
    output(record)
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
    let files = json!({"chat_files": [{"id": "file-1",
        "source_file": notes.to_string_lossy(), "filename": "Wallets Mustermann.csv",
        "kind": "delimited", "new": true, "token": "t"}]});
    let local = state(LOCAL, "desktop", files.clone());
    let remote = state(REMOTE, "desktop", files.clone());
    let wallets =
        || sandbox.query_strings("SELECT label FROM wallets WHERE profile_id = 'p' ORDER BY label");
    let call = |name: &str, arguments: Value, id: &str, state: Value, consented: bool| -> Value {
        let out = chat_file_call(&sandbox, name, arguments, id, state, consented);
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
            let refused = call(tool, args, "blocked", state.clone(), true);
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
        local.clone(),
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
    let restricted = call(
        "ui_chat_files_keys",
        json!({}),
        "keys_r",
        remote.clone(),
        true,
    );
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
        local.clone(),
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
    let mut binding = selection.clone();
    for (key, value) in plan["apply_with"].as_object().unwrap() {
        binding[key] = value.clone();
    }
    // Not without the consent bound to its call.
    let unasked = call(
        "ui_chat_files_wallets_apply",
        binding.clone(),
        "unasked",
        local.clone(),
        false,
    );
    assert_eq!(unasked["reason"], "consent_required", "{unasked}");
    assert_eq!(sandbox.dump(), before);
    let applied = call(
        "ui_chat_files_wallets_apply",
        binding.clone(),
        "apply",
        local.clone(),
        true,
    );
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
        local.clone(),
        true,
    );
    let address = &matched["envelope"]["data"]["addresses"][0];
    assert_eq!(address["identify"]["status"], "owned", "{matched}");
    assert_eq!(address["identify"]["wallets"], json!(["Cold storage"]));
    // Applied again: nothing more.
    let again = call("ui_chat_files_wallets_apply", binding, "again", local, true);
    assert_eq!(
        again["envelope"]["data"]["already_applied"], true,
        "{again}"
    );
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
    let local = state(
        LOCAL,
        "desktop",
        json!({"chat_files":[{"id":"file-1","source_file":path.to_string_lossy(),"filename":"old.csv","kind":"delimited","new":true,"token":"t"}]}),
    );
    let call = |name: &str, args: Value, approved: bool| {
        chat_file_call(&sandbox, name, args, "ref", local.clone(), approved)
    };
    let plan = "ui_chat_files_reference_plan";
    let apply = "ui_chat_files_reference_apply";
    let mut selection = json!({"file":"file-1","ref":"L1","sheet":1,"cell":"B2","transaction":"b"});
    let before = sandbox.dump();
    assert_eq!(call(plan, selection.clone(), true)["ok"], false);
    selection["transaction"] = json!("a");
    let preview = call(plan, selection.clone(), true);
    let data = &preview["envelope"]["data"];
    assert_eq!(data["host"], "drive.example", "{preview}");
    for (field, value) in data["apply_with"].as_object().unwrap() {
        selection[field] = value.clone();
    }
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
