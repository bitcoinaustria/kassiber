//! Desktop journal kinds served by the daemon, and the journal CLI leaves
//! they share, against frozen goldens (see `support`). These replaced
//! `tests/test_rust_journal_{desktop,views,commands,ai,quarantine_resolve}.py`
//! and `tests/test_rust_quarantine_groups.py`, which compared the same
//! sessions with the Python reference. The books are the Python-seeded ones
//! those tests started from, frozen in `tests/data/books`.

#![cfg(feature = "test-harness")]

#[path = "support/recorded_override.rs"]
mod recorded_override;
mod support;

use kassiber_pyjson::Value;
use support::{kind_of, list, path, text, Daemon, Desk};

const KIND: &str = "ui.journals.process";
const OPEN: &str = r#"{"kind": "status", "request_id": "open"}"#;

fn journal_desk(golden: &str, book: &str) -> Desk {
    let mut desk = Desk::from_book(golden, book);
    desk.journal_env();
    desk
}

/// The test kind that reports whether the native route serves a request.
fn select_request(args: Option<&str>) -> String {
    format!(
        r#"{{"kind": "test.freshness.select", "request_id": "select", "args": {{"kind": "ui.journals.process", "args": {}, "request_id": "process"}}}}"#,
        args.unwrap_or("null")
    )
}

fn process_request(args: Option<&str>) -> String {
    match args {
        Some(args) => {
            format!(r#"{{"kind": "ui.journals.process", "request_id": "process", "args": {args}}}"#)
        }
        None => r#"{"kind": "ui.journals.process", "request_id": "process"}"#.to_owned(),
    }
}

/// `run()` of the Python test: open the book, check the hybrid selection,
/// then process; returns the process terminal.
fn process(desk: &mut Desk, args: Option<&str>, mutates: bool) -> Value {
    let requests = [OPEN.to_owned(), select_request(args), process_request(args)];
    let responses = desk.raw_session(KIND, &requests, mutates);
    assert_eq!(
        path(&responses[1], &["data", "supported"]),
        Some(&Value::Bool(true))
    );
    responses[2].clone()
}

#[test]
fn journals_desktop_match_ordered_envelopes_events_and_all_tables() {
    let mut desk = journal_desk(
        "journals_desktop_match_ordered_envelopes_events_and_all_tables",
        "auto-exact",
    );
    let terminal = process(&mut desk, None, true);
    assert_eq!(kind_of(&terminal), KIND);
    let applied = path(&terminal, &["data", "auto_pair", "applied"]);
    assert!(
        matches!(applied, Some(Value::Int(n)) if *n > 0.into()),
        "{applied:?}"
    );
    desk.check();
}

#[test]
fn automatic_journals_can_refresh_unchanged_inputs() {
    let desk = journal_desk("automatic_journal_projection", "auto-exact");
    let mut daemon = Daemon::spawn(&desk, &[]);
    daemon.send(OPEN);
    daemon.until("open", "status");
    let before = desk.tables();
    let result = daemon.step(
        "auto",
        KIND,
        Some(r#"{"automatic":true,"auto_pair":false}"#),
    );
    assert!(
        path(&result, &["data", "processed_at"]).is_some(),
        "{result:?}"
    );
    daemon.exit_cleanly();
    let after = desk.tables();
    for table in [
        "transactions",
        "wallets",
        "wallet_utxos",
        "freshness_source_states",
    ] {
        assert_eq!(before[table], after[table], "{table}");
    }
}

#[test]
fn automatic_journal_processing_rolls_back_cached_pricing() {
    let desk = journal_desk("automatic_journal_pricing", "auto-exact");
    desk.change(
        "INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES
        ('BTC-USD','2026-03-14T17:30:00Z',10000,'manual','2026-03-14T17:30:00Z');",
    );
    let mut daemon = Daemon::spawn(&desk, &[]);
    daemon.send(OPEN);
    daemon.until("open", "status");
    let before = desk.tables();
    let auto = daemon.step(
        "auto",
        KIND,
        Some(r#"{"automatic":true,"auto_pair":false}"#),
    );
    assert_eq!(
        path(&auto, &["error", "code"]).and_then(text),
        Some("journal_input_changes_required"),
        "{auto:?}"
    );
    assert_eq!(before, desk.tables());
    let manual = daemon.step("manual", KIND, Some(r#"{"auto_pair":false}"#));
    assert!(path(&manual, &["data"]).is_some(), "{manual:?}");
    daemon.exit_cleanly();
    assert_ne!(before["transactions"], desk.tables()["transactions"]);
}

#[test]
fn automatic_journal_processing_respects_disabled_policy_but_manual_processing_remains_available() {
    let desk = journal_desk("automatic_journal_policy", "auto-exact");
    let env = paused(&desk, "writer_wait");
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut daemon = Daemon::spawn(&desk, &env);
    daemon.send(OPEN);
    daemon.until("open", "status");
    let args = Some(r#"{"automatic":true,"auto_pair":false}"#);
    daemon.request(KIND, "auto", args);
    read_until_phase(&mut daemon, "writer_wait");
    // Simulate a policy change after admission but before the worker gets the writer.
    desk.connection().execute_batch(r#"INSERT OR REPLACE INTO settings(key,value) SELECT 'freshness.policy.profile.' || id, '{"source_classes":{"journals":false}}' FROM profiles;"#).unwrap();
    let before = desk.tables();
    std::fs::write(desk.base_path().join("release-writer_wait"), []).unwrap();
    let refused = daemon.until("auto", KIND);
    assert_eq!(
        path(&refused, &["error", "code"]).and_then(text),
        Some("cancelled"),
        "{refused:?}"
    );
    assert_eq!(before, desk.tables());
    let refused = daemon.step("disabled", KIND, args);
    assert_eq!(
        path(&refused, &["error", "code"]).and_then(text),
        Some("cancelled")
    );
    daemon.request(KIND, "manual", Some(r#"{"auto_pair":false}"#));
    let manual = daemon.until("manual", KIND);
    assert!(path(&manual, &["data"]).is_some(), "{manual:?}");
    daemon.exit_cleanly();
}

/// Review recalculates after the owner's own decisions (#707): nothing is
/// paired, and the rebuild recounts the cached transfer candidates.
#[test]
fn journals_desktop_without_auto_pair_recount_like_python() {
    let mut desk = journal_desk(
        "journals_desktop_without_auto_pair_recount_like_python",
        "auto-exact",
    );
    let terminal = process(&mut desk, Some(r#"{"auto_pair": false}"#), true);
    assert_eq!(kind_of(&terminal), KIND);
    assert!(path(&terminal, &["data", "auto_pair"]).is_none());
    desk.check();
}

#[test]
fn journals_desktop_arguments_cannot_change_scope_or_pairing_authority() {
    let mut desk = journal_desk(
        "journals_desktop_arguments_cannot_change_scope_or_pairing_authority",
        "auto-exact",
    );
    for args in [
        "[]",
        "false",
        "7",
        "\"text\"",
        r#"{"auto_pair": "no"}"#,
        r#"{"auto_pair": null}"#,
        r#"{"auto_pair": false, "profile": "foreign"}"#,
        r#"{"profile": "foreign"}"#,
        r#"{"wallet": "foreign", "all": true}"#,
        r#"{"consent": true}"#,
    ] {
        process(&mut desk, Some(args), false);
    }
    desk.check();
}

#[test]
fn journals_desktop_unresolved_active_profile_matches_python_plain_resolution() {
    let mut desk = journal_desk(
        "journals_desktop_unresolved_active_profile_matches_python_plain_resolution",
        "auto-exact",
    );
    desk.change("DELETE FROM settings WHERE key IN ('context_workspace','context_profile')");
    process(&mut desk, None, true);
    desk.check();
}

/// The native worker pauses at `phase` until a release file appears; none
/// does here, so only a cancel or a retirement ends it.
fn paused(desk: &Desk, phase: &str) -> [(String, String); 2] {
    [
        (
            "KASSIBER_RUST_TEST_JOURNAL_WAIT_PHASE".to_owned(),
            phase.to_owned(),
        ),
        (
            "KASSIBER_RUST_TEST_JOURNAL_WAIT_RELEASE".to_owned(),
            desk.base_path()
                .join(format!("release-{phase}"))
                .to_string_lossy()
                .into_owned(),
        ),
    ]
}

fn read_until_phase(daemon: &mut Daemon, phase: &str) {
    loop {
        let row = kassiber_pytext::loads(&daemon.read()).unwrap();
        if path(&row, &["data", "phase"]).and_then(text) == Some(phase) {
            return;
        }
    }
}

#[test]
fn journals_desktop_cancellation_and_retirement_join_the_connection_owner() {
    let desk = journal_desk(
        "journals_desktop_cancellation_and_retirement_join_the_connection_owner",
        "auto-exact",
    );
    let before = desk.tables();
    let env = paused(&desk, "storing");
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut daemon = Daemon::spawn(&desk, &env);
    daemon.send(OPEN);
    daemon.until("open", "status");
    daemon.request(KIND, "process", None);
    read_until_phase(&mut daemon, "storing");
    daemon.request(
        "ui.freshness.run",
        "compete",
        Some(r#"{"rates": false, "journals": true}"#),
    );
    let busy = daemon.until("compete", "ui.freshness.run");
    assert_eq!(
        path(&busy, &["error", "code"]).and_then(text),
        Some("project_operation_in_progress")
    );
    daemon.request(
        "test.freshness.request.cancel",
        "control",
        Some(r#"{"target_request_id": "process"}"#),
    );
    let control = daemon.until("control", "test.freshness.request.cancel");
    assert_eq!(
        path(&control, &["data", "cancelled"]),
        Some(&Value::Bool(true))
    );
    let terminal = daemon.until("process", KIND);
    assert_eq!(
        path(&terminal, &["error", "code"]).and_then(text),
        Some("cancelled"),
        "{terminal:?}"
    );
    daemon.request("daemon.shutdown", "stop", None);
    daemon.until("stop", "daemon.shutdown");
    daemon.exit_cleanly();
    assert_eq!(desk.tables(), before);
}

#[test]
fn journals_desktop_cancellation_before_commit_rolls_back_pairs_and_every_journal_write() {
    let mut desk = journal_desk(
        "journals_desktop_cancellation_before_commit_rolls_back_pairs_and_every_journal_write",
        "auto-exact-current",
    );
    desk.env.insert(
        "KASSIBER_RUST_TEST_JOURNAL_CANCEL_BEFORE_COMMIT".to_owned(),
        "1".to_owned(),
    );
    let terminal = process(&mut desk, None, false);
    assert_eq!(
        path(&terminal, &["error", "code"]).and_then(text),
        Some("cancelled")
    );
    desk.check();
}

#[test]
fn journals_desktop_closed_terminal_output_preserves_committed_book_and_stops() {
    // The book a complete run leaves.
    let mut reference = journal_desk(
        "journals_desktop_closed_terminal_output_preserves_committed_book_and_stops",
        "auto-exact-current",
    );
    let before = reference.masked_tables();
    reference.raw_session(KIND, &[OPEN.to_owned(), process_request(None)], true);
    let expected = support::table_changes(&before, &reference.tables());
    assert!(!expected.is_empty());
    reference.check();

    let desk = journal_desk("unused", "auto-exact-current");
    let before = desk.tables();
    let env = paused(&desk, "complete");
    let release = std::path::PathBuf::from(&env[1].1);
    let mut command = desk.command(&["daemon"]);
    command.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    use std::io::{BufRead, Write};
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    writeln!(stdin, "{OPEN}").unwrap();
    writeln!(stdin, "{}", process_request(None)).unwrap();
    stdin.flush().unwrap();
    loop {
        line.clear();
        assert!(
            stdout.read_line(&mut line).unwrap() > 0,
            "no complete phase"
        );
        let row = kassiber_pytext::loads(line.trim_end()).unwrap();
        if path(&row, &["data", "phase"]).and_then(text) == Some("complete") {
            break;
        }
    }
    drop(stdout);
    std::fs::write(&release, "").unwrap();
    // The daemon must stop by itself; its stdin stays open.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the daemon kept running after its output closed");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    drop(stdin);
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    assert_eq!(status.code(), Some(1));
    assert_eq!(stderr, "");
    assert_eq!(support::table_changes(&before, &desk.tables()), expected);
}

#[test]
fn journals_ai_journal_step_never_pairs_and_matches_python() {
    let mut desk = journal_desk(
        "journals_ai_journal_step_never_pairs_and_matches_python",
        "auto-exact",
    );
    let requests = [
        OPEN.to_owned(),
        r#"{"kind": "test.journals.refresh", "request_id": "tool", "args": {"auto_pair": false}}"#
            .to_owned(),
    ];
    let responses = desk.raw_session("test.journals.refresh", &requests, true);
    assert_eq!(kind_of(&responses[1]), KIND);
    assert!(path(&responses[1], &["data", "auto_pair"]).is_none());
    desk.check();
}

// --- the registered reads (tests/test_rust_journal_views.py) ---

const VIEW_KINDS: &[&str] = &[
    "ui.journals.snapshot",
    "ui.journals.events.list",
    "ui.journals.transfers.list",
    "ui.journals.quarantine",
];

const VIEW_ARGUMENTS: &[&str] = &[
    "null",
    "{}",
    "[]",
    "7",
    "\"text\"",
    r#"{"limit": 1}"#,
    r#"{"limit": true}"#,
    r#"{"limit": "2"}"#,
    r#"{"limit": 2.9}"#,
    r#"{"limit": 0}"#,
    r#"{"limit": -3}"#,
    r#"{"limit": "x"}"#,
    r#"{"limit": null}"#,
    r#"{"limit": [1]}"#,
    r#"{"limit": 1000000000000000000000000000000}"#,
    r#"{"limit": 9999}"#,
    r#"{"unexpected": 1, "another": 2}"#,
];

const EVENT_ARGUMENTS: &[&str] = &[
    r#"{"transaction": "a"}"#,
    r#"{"transaction": "  a  "}"#,
    r#"{"transaction": "   "}"#,
    r#"{"transaction": "missing"}"#,
    r#"{"transaction": 7}"#,
    r#"{"transaction": null}"#,
    r#"{"transaction": "a", "limit": 1}"#,
];

const QUARANTINE_ARGUMENTS: &[&str] = &[
    r#"{"scope": "attention"}"#,
    r#"{"scope": "waiting"}"#,
    r#"{"scope": "all", "offset": 1}"#,
    r#"{"scope": "x"}"#,
    r#"{"scope": 7}"#,
    r#"{"offset": -1}"#,
    r#"{"offset": true}"#,
    r#"{"offset": "1"}"#,
    r#"{"offset": 1000000000000000000000000000000}"#,
    r#"{"limit": 1, "offset": 2}"#,
    r#"{"limit": 200, "scope": "waiting"}"#,
];

/// Every registered read once per argument, after opening the book; reads
/// never write. Returns the terminal of every read.
fn views(desk: &mut Desk) -> Vec<Value> {
    let mut requests = vec![OPEN.to_owned()];
    let mut add = |kind: &str, args: &str| {
        let number = requests.len() - 1;
        requests.push(format!(
            r#"{{"kind": "{kind}", "request_id": "r{number}", "args": {args}}}"#
        ));
    };
    for kind in VIEW_KINDS {
        for args in VIEW_ARGUMENTS {
            add(kind, args);
        }
    }
    for args in EVENT_ARGUMENTS {
        add("ui.journals.events.list", args);
    }
    for args in QUARANTINE_ARGUMENTS {
        add("ui.journals.quarantine", args);
    }
    let mut rows = desk.raw_session("ui.journals.snapshot", &requests, false);
    rows.remove(0);
    rows
}

#[test]
fn journals_views_malformed_freshness_markers_match_python() {
    let mut desk = journal_desk(
        "journals_views_malformed_freshness_markers_match_python",
        "plain-changed-processed",
    );
    desk.change("UPDATE profiles SET journal_input_version=journal_input_version+1");
    views(&mut desk);
    desk.check();
}

#[test]
fn journals_quarantine_pair_evidence_and_refresh_error_match_python() {
    let mut desk = journal_desk(
        "journals_quarantine_pair_evidence_and_refresh_error_match_python",
        "paired-short-processed",
    );
    desk.change(
        "INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,status,last_error_at,\
         last_error_code,last_error_message,last_success_at,updated_at) VALUES('p','journals:p','journals','Journals','error',\
         '2099-01-01T00:00:00Z','journal_refresh_failed','failed for cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd','2020-01-01T00:00:00Z','2020')",
    );
    let rows = views(&mut desk);
    let pages: Vec<&Value> = rows
        .iter()
        .filter(|row| kind_of(row) == "ui.journals.quarantine")
        .filter_map(|row| path(row, &["data"]))
        .collect();
    assert!(pages
        .iter()
        .any(|page| path(page, &["summary", "freshness", "last_error"])
            .is_some_and(kassiber_envelope::truthy)));
    assert!(pages
        .iter()
        .any(|page| list(page, &["items"]).iter().any(|item| path(
            item,
            &["evidence", "pair_fingerprint"]
        )
        .is_some())));
    desk.check();
}

// --- ui.journals.quarantine.resolve (tests/test_rust_journal_quarantine_resolve.py) ---

const RESOLVE: &str = "ui.journals.quarantine.resolve";

/// The metadata service draws its audit ids and edit times from the system
/// clock, so only those are masked, as the Python test did.
fn resolve_table_mask(table: &str, columns: &[String], values: &mut [String]) {
    let edit = matches!(table, "transaction_edit_events" | "transaction_edit_fields");
    if !(edit || table.starts_with("journal_") || table == "transactions") {
        return;
    }
    for value in values.iter_mut() {
        *value = support::mask_uuid_and_now(value);
    }
    if table == "transactions" {
        // The override stamps its capture time from the system clock.
        let index = columns
            .iter()
            .position(|c| c == "pricing_fetched_at")
            .unwrap();
        if values[index] != "NULL" && values[index] != "\"\"" {
            values[index] = "<now>".to_owned();
        }
    }
}

fn resolve_desk(golden: &str, book: &str, sql: &str) -> Desk {
    let mut desk = journal_desk(golden, book);
    desk.change(sql);
    desk.line_mask = Some(support::mask_uuid_and_now);
    desk.table_mask = Some(resolve_table_mask);
    desk
}

fn recorded_override(desk: &mut Desk, args: &str) -> Vec<Value> {
    let requests = reads(RESOLVE, &[Some(args)]);
    if path(&kassiber_pytext::loads(args).unwrap(), &["action"]).and_then(text)
        == Some("price_override")
    {
        recorded_override::run(desk, &requests, "a", |table, columns, values| {
            recorded_override::legacy_diff(table, columns, values);
            resolve_table_mask(table, columns, values);
        })
    } else {
        desk.raw_session(RESOLVE, &requests, true)
    }
}

fn quarantined(golden: &str) -> Desk {
    let desk = resolve_desk(
        golden,
        "plain-blocked-processed",
        "UPDATE transactions SET external_id='ext-a' WHERE id='a'",
    );
    let count: i64 = desk
        .connection()
        .query_row("SELECT COUNT(*) FROM journal_quarantines", [], |r| r.get(0))
        .unwrap();
    assert!(count > 0);
    desk
}

/// Open the book, then one `kind` request per argument (`None` omits it).
fn reads(kind: &str, args: &[Option<&str>]) -> Vec<String> {
    let mut requests = vec![OPEN.to_owned()];
    for (number, args) in args.iter().enumerate() {
        requests.push(match args {
            Some(args) => {
                format!(r#"{{"kind": "{kind}", "request_id": "r{number}", "args": {args}}}"#)
            }
            None => format!(r#"{{"kind": "{kind}", "request_id": "r{number}"}}"#),
        });
    }
    requests
}

#[test]
fn journals_quarantine_resolve_matches_python_envelope_and_book() {
    for (name, request) in [
        (
            "rate",
            r#""action": "price_override", "fiat_rate": "41234.5""#,
        ),
        (
            "float_rate",
            r#""action": "price_override", "fiat_rate": 41234.5"#,
        ),
        (
            "value",
            r#""action": "price_override", "fiat_value": "4123.45678901234567890123456789""#,
        ),
        ("exclude", r#""action": "exclude""#),
    ] {
        let mut desk = quarantined(&format!(
            "journals_quarantine_resolve_matches_python_envelope_and_book_{name}"
        ));
        let args = format!(
            r#"{{"transaction": " ext-a ", "reason": " reviewed receipt ", "reprocess": false, {request}}}"#
        );
        let rows = recorded_override(&mut desk, &args);
        assert_eq!(kind_of(&rows[1]), RESOLVE, "{name}");
        assert_eq!(
            path(&rows[1], &["data", "reprocessed"]),
            Some(&Value::Bool(false))
        );
        desk.check();
    }
}

fn reviewed_price_args(daemon: &mut Daemon, args: &str) -> String {
    let reply = daemon.step(
        "review_price",
        "ui.transactions.resolve",
        Some(r#"{"query":"a","include_pricing_revision":true}"#),
    );
    let revision = path(&reply, &["data", "transaction", "pricingRevision"])
        .and_then(text)
        .unwrap_or_else(|| panic!("{reply:?}"));
    format!(
        r#"{{"expected_pricing_revision":"{revision}",{}"#,
        &args[1..]
    )
}

#[test]
fn manual_switch_uses_the_stored_exact_rate_and_never_a_gross_or_synthetic_total() {
    const UPDATE: &str = "ui.transactions.metadata.update";
    let switch = r#"{"transaction":"a","pricing_source_kind":"manual_override","pricing_quality":"exact","inherit_stored_rate":true}"#;
    for (amount, included, exact, total) in [
        (400000000, 1, "'100000'", Some("300.000")),
        (
            400000000,
            1,
            "'100000.00000000000001'",
            Some("300.00000000000000003"),
        ),
        (0, 0, "'100000'", None),
        (400000000, 1, "NULL", None),
    ] {
        let desk = journal_desk("inherit_price", "plain-blocked-processed");
        desk.change(&format!(
            "UPDATE transactions SET direction='outbound',amount={amount},fee=100000000,
             amount_includes_fee={included},pricing_source_kind='generic_import',
             fiat_rate=CASE WHEN {exact} IS NOT NULL THEN 100000 END,fiat_rate_exact={exact},
             fiat_value=CASE WHEN {amount}>0 THEN 400 END,fiat_value_exact=CASE WHEN {amount}>0 THEN '400' END
             WHERE id='a'"
        ));
        let mut daemon = Daemon::spawn(&desk, &[]);
        daemon.step("open", "status", None);
        let missing = daemon.step("missing", UPDATE, Some(switch));
        assert_eq!(
            path(&missing, &["error", "code"]).and_then(text),
            Some("conflict")
        );
        let display = daemon.step(
            "display",
            "ui.transactions.resolve",
            Some(r#"{"query":"a"}"#),
        );
        assert!(path(&display, &["data", "transaction", "storedRateExact"]).is_none());
        let editor = daemon.step(
            "editor",
            "ui.transactions.resolve",
            Some(r#"{"query":"a","include_pricing_revision":true}"#),
        );
        assert_eq!(
            path(&editor, &["data", "transaction", "storedRateExact"]).and_then(text),
            (exact != "NULL").then(|| exact.trim_matches('\''))
        );
        let bound = reviewed_price_args(&mut daemon, switch);
        let reused = daemon.step("switch", UPDATE, Some(&bound));
        if exact == "NULL" {
            assert_eq!(
                path(&reused, &["error", "code"]).and_then(text),
                Some("validation"),
                "{reused:?}"
            );
            let source: String = desk
                .connection()
                .query_row(
                    "SELECT pricing_source_kind FROM transactions WHERE id='a'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(source, "generic_import");
        } else {
            assert_eq!(kind_of(&reused), UPDATE, "{reused:?}");
            assert_eq!(
                path(&reused, &["data", "fiat_rate_exact"]).and_then(text),
                Some(exact.trim_matches('\''))
            );
            assert_eq!(
                path(&reused, &["data", "fiat_value_exact"]).and_then(text),
                total
            );
            let stale = daemon.step("again", UPDATE, Some(&bound));
            assert_eq!(
                path(&stale, &["error", "code"]).and_then(text),
                Some("conflict")
            );
        }
        daemon.exit_cleanly();
    }
}

#[test]
fn price_reversals_require_the_complete_current_valuation() {
    const UPDATE: &str = "ui.transactions.metadata.update";
    const UNDO: &str = "ui.transactions.history.revert";
    for metadata in [
        r#""fiat_currency":"USD""#,
        r#""pricing_external_ref":"later receipt""#,
    ] {
        let desk = journal_desk("price_undo", "plain-blocked-processed");
        desk.change(
            "UPDATE transactions SET direction='outbound',amount=400000000,
            fee=100000000,amount_includes_fee=1 WHERE id='a'",
        );
        let mut daemon = Daemon::spawn(&desk, &[]);
        daemon.step("open", "status", None);
        let edit = |fields: &str| {
            format!(r#"{{"transaction":"a","pricing_source_kind":"manual_override",{fields}}}"#)
        };
        let undo = |event: &str, field: Option<&str>| {
            let which = field
                .map(|f| format!(r#","field":"{f}""#))
                .unwrap_or_default();
            format!(
                r#"{{"transaction":"a","event":"{event}","check_pricing_revision":"complete"{which}}}"#
            )
        };
        let event_id = |response: &Value| {
            path(response, &["data", "history_event_id"])
                .and_then(text)
                .unwrap_or_else(|| panic!("{response:?}"))
                .to_owned()
        };
        let first = daemon.step(
            "original",
            UPDATE,
            Some(&edit(r#""fiat_rate":"100000.00000000000001""#)),
        );
        let second = daemon.step("reprice", UPDATE, Some(&edit(r#""fiat_rate":"110000""#)));
        let event = event_id(&second);
        let refuse = |daemon: &mut Daemon, event: &str, field| {
            let before = desk.tables();
            let reply = daemon.step("refuse", UNDO, Some(&undo(event, field)));
            assert_eq!(
                path(&reply, &["error", "code"]).and_then(text),
                Some("conflict"),
                "{reply:?}"
            );
            // Includes the exact and legacy prices, audit rows and journal version.
            assert_eq!(desk.tables(), before);
        };
        for field in ["fiat_rate", "fiat_value"] {
            refuse(&mut daemon, &event, Some(field));
        }
        let pending = reviewed_price_args(&mut daemon, &edit(metadata));
        let correction = daemon.step("correct", UPDATE, Some(&pending));
        for field in [None, Some("fiat_rate"), Some("fiat_value")] {
            refuse(&mut daemon, &event, field);
        }
        let restore = daemon.step("restore", UNDO, Some(&undo(&event_id(&correction), None)));
        assert_eq!(kind_of(&restore), UNDO);
        let reversed = daemon.step("undo", UNDO, Some(&undo(&event, None)));
        for field in [
            "fiat_rate_exact",
            "fiat_value_exact",
            "fiat_currency",
            "pricing_external_ref",
        ] {
            assert_eq!(
                path(&reversed, &["data", "transaction", field]),
                path(&first, &["data", field]),
                "{field}"
            );
        }
        let reverse_event = event_id(&reversed);
        let pending = reviewed_price_args(&mut daemon, &edit(metadata));
        let correction = daemon.step("correct_again", UPDATE, Some(&pending));
        refuse(&mut daemon, &reverse_event, None);
        refuse(&mut daemon, &reverse_event, Some("fiat_rate"));
        let restored = daemon.step(
            "restore_again",
            UNDO,
            Some(&undo(&event_id(&correction), None)),
        );
        assert_eq!(kind_of(&restored), UNDO);
        let reapplied = daemon.step("redo", UNDO, Some(&undo(&reverse_event, None)));
        assert_eq!(
            path(&reapplied, &["data", "transaction", "fiat_rate_exact"]).and_then(text),
            Some("110000")
        );
        let history = daemon.step(
            "history",
            "ui.transactions.history",
            Some(r#"{"transaction":"a"}"#),
        );
        assert_eq!(kind_of(&history), "ui.transactions.history");
        assert!(!format!("{history:?}").contains("pricing_revision_after"));
        // A single missing or substituted binding invalidates a whole reprice,
        // even if all of its changed values still match.
        let redo_event = event_id(&reapplied);
        let earlier: String = desk.connection().query_row(
            "SELECT diff_json FROM transaction_edit_fields WHERE event_id=? AND field='fiat_rate'",
            [event_id(&first)], |row| row.get(0),
        ).unwrap();
        for bad in ["{}", &earlier] {
            let changed = desk.connection().execute(
                "UPDATE transaction_edit_fields SET diff_json=? WHERE event_id=? AND field='fiat_rate'",
                [bad,&redo_event],
            ).unwrap();
            assert_eq!(changed, 1);
            refuse(&mut daemon, &redo_event, None);
        }
        daemon.exit_cleanly();
    }
}

#[test]
fn manual_price_guards_cannot_be_bypassed_by_ai_corrections_or_undo() {
    let desk = journal_desk("price_guard", "plain-blocked-processed");
    let mut daemon = Daemon::spawn(&desk, &[]);
    daemon.step("open", "status", None);
    let update = "ui.transactions.metadata.update";
    let price = r#"{"transaction":"a","pricing_source_kind":"manual_override","fiat_rate":"42"}"#;
    let correction = r#"{"transaction":"a","pricing_source_kind":"manual_override","pricing_external_ref":"receipt"}"#;
    assert_eq!(kind_of(&daemon.step("first", update, Some(price))), update);
    let bound = reviewed_price_args(&mut daemon, correction);
    let result = daemon.step("correction", update, Some(&bound));
    let event = path(&result, &["data", "history_event_id"])
        .and_then(text)
        .unwrap();
    let pending = reviewed_price_args(
        &mut daemon,
        r#"{"transaction":"a","pricing_source_kind":"manual_override","fiat_currency":"USD","pricing_external_ref":"different"}"#,
    );
    let newer = r#"{"transaction":"a","pricing_source_kind":"manual_override","fiat_rate":"97","pricing_external_ref":"receipt"}"#;
    assert_eq!(kind_of(&daemon.step("new", update, Some(newer))), update);
    let undo = format!(r#"{{"transaction":"a","event":"{event}"}}"#);
    let field = format!(
        r#"{{"transaction":"a","event":"{event}","field":"pricing_external_ref","check_pricing_revision":true}}"#
    );
    for (kind, args) in [
        (update, &pending),
        ("ui.transactions.history.revert", &undo),
        ("ui.transactions.history.revert", &field),
    ] {
        let failed = daemon.step("stale", kind, Some(args));
        assert_eq!(
            path(&failed, &["error", "code"]).and_then(text),
            Some("conflict"),
            "{failed:?}"
        );
    }
    for (name, arguments, reason) in [
        ("ui_transactions_metadata_update", correction, "conflict"),
        (
            "ui_transactions_metadata_update",
            bound.as_str(),
            "validation",
        ),
        ("ui_transactions_history_revert", undo.as_str(), "conflict"),
    ] {
        let args = format!(
            r#"{{"name":"{name}","arguments":{arguments},"call_id":"c","state":{{"provider_kind":"local","provider_on_device":true,"scope_workspace_id":"w","scope_profile_id":"p","consented_call_ids":["c"]}}}}"#
        );
        let response = daemon.step("ai", "test.ai_tool", Some(&args));
        let output = path(&response, &["data", "output"])
            .and_then(text)
            .unwrap_or_else(|| panic!("{response:?}"));
        let tool = kassiber_pytext::loads(output).unwrap();
        assert_eq!(
            path(&tool, &["reason"]).and_then(text),
            Some(reason),
            "{tool:?}"
        );
    }
    let preserved: bool = desk
        .connection()
        .query_row(
            "SELECT fiat_rate_exact='97' AND pricing_external_ref='receipt'
         AND fiat_currency='EUR' AND pricing_pair='BTC-EUR' FROM transactions WHERE id='a'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(preserved);
    daemon.exit_cleanly();
}

#[test]
fn manual_evidence_edits_preserve_exact_prices_and_absent_totals() {
    const UPDATE: &str = "ui.transactions.metadata.update";
    for (amount, included, price, conflict) in [
        (
            310000000,
            1,
            r#""fiat_value":"650""#,
            r#""fiat_rate":"216666.66666666666","fiat_value":"650""#,
        ),
        (
            0,
            0,
            r#""fiat_rate":"65000""#,
            r#""fiat_rate":"65000","fiat_value":"6.5""#,
        ),
    ] {
        let desk = journal_desk("manual_evidence", "plain-blocked-processed");
        desk.change(&format!(
            "UPDATE transactions SET direction='outbound',amount={amount},fee=10000000,
             amount_includes_fee={included},pricing_source_kind='generic_import' WHERE id='a'"
        ));
        let mut daemon = Daemon::spawn(&desk, &[]);
        daemon.step("open", "status", None);
        let evidence = r#"{"transaction":"a","pricing_source_kind":"manual_override","pricing_external_ref":" receipt "}"#;
        // A stale editor must not overwrite an import's own reference.
        let imported = reviewed_price_args(&mut daemon, evidence);
        let stale = daemon.step("stale", UPDATE, Some(&imported));
        assert_eq!(
            path(&stale, &["error", "code"]).and_then(text),
            Some("validation")
        );
        let manual = |fields: &str| {
            format!(r#"{{"transaction":"a","pricing_source_kind":"manual_override",{fields}}}"#)
        };
        let currency = manual(r#""fiat_currency":" usd ""#);
        let imported = reviewed_price_args(&mut daemon, &currency);
        let stale = daemon.step("stale_currency", UPDATE, Some(&imported));
        assert_eq!(
            path(&stale, &["error", "code"]).and_then(text),
            Some("validation")
        );
        let original = daemon.step("price", UPDATE, Some(&manual(price)));
        assert_eq!(kind_of(&original), UPDATE, "{original:?}");
        let rate = path(&original, &["data", "fiat_rate_exact"])
            .and_then(text)
            .unwrap();
        if included == 1 {
            assert!(rate.starts_with("216666.66666666666666"));
        } else {
            assert_eq!(rate, "65000");
            assert_eq!(
                path(&original, &["data", "fiat_value_exact"]),
                Some(&Value::Null)
            );
        }
        let invalid = daemon.step("conflict", UPDATE, Some(&manual(conflict)));
        assert_eq!(
            path(&invalid, &["error", "code"]).and_then(text),
            Some("validation")
        );
        let unbound = daemon.step("unbound", UPDATE, Some(evidence));
        assert_eq!(
            path(&unbound, &["error", "code"]).and_then(text),
            Some("conflict")
        );
        for (id, args) in [
            ("empty", manual(r#""fiat_currency":"""#)),
            ("null", manual(r#""fiat_currency":null"#)),
            (
                "bad_code",
                manual(r#""fiat_currency":"U5D","pricing_external_ref":"bad""#),
            ),
            (
                "unguarded",
                r#"{"transaction":"a","fiat_currency":"USD"}"#.into(),
            ),
        ] {
            let bound = reviewed_price_args(&mut daemon, &args);
            let invalid = daemon.step(id, UPDATE, Some(&bound));
            assert_eq!(
                path(&invalid, &["error", "code"]).and_then(text),
                Some("validation")
            );
        }
        let both = manual(r#""fiat_currency":"CHF","pricing_external_ref":"new""#);
        for (id, args, expected, code, changed) in [
            (
                "attach",
                evidence,
                Some("receipt"),
                "EUR",
                "pricing_external_ref",
            ),
            (
                "currency",
                currency.as_str(),
                Some("receipt"),
                "USD",
                "fiat_currency,pricing_pair",
            ),
            (
                "both",
                both.as_str(),
                Some("new"),
                "CHF",
                "fiat_currency,pricing_external_ref,pricing_pair",
            ),
            (
                "clear",
                r#"{"transaction":"a","pricing_source_kind":"manual_override","pricing_external_ref":null}"#,
                None,
                "USD",
                "pricing_external_ref",
            ),
        ] {
            let bound = reviewed_price_args(&mut daemon, args);
            let result = daemon.step(id, UPDATE, Some(&bound));
            assert_eq!(kind_of(&result), UPDATE, "{result:?}");
            let retried = daemon.step("retry", UPDATE, Some(&bound));
            assert_eq!(
                path(&retried, &["error", "code"]).and_then(text),
                Some("conflict")
            );
            assert_eq!(
                path(&result, &["data", "fiat_currency"]).and_then(text),
                Some(code)
            );
            let pair: String = desk
                .connection()
                .query_row(
                    "SELECT pricing_pair FROM transactions WHERE id='a'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(pair, format!("BTC-{code}"));
            assert_eq!(
                path(&result, &["data", "pricing_external_ref"]).and_then(text),
                expected
            );
            for key in [
                "fiat_rate_exact",
                "fiat_value_exact",
                "fiat_rate",
                "fiat_value",
                "pricing_source_kind",
            ] {
                assert_eq!(
                    path(&result, &["data", key]),
                    path(&original, &["data", key]),
                    "{key}"
                );
            }
            let event = path(&result, &["data", "history_event_id"])
                .and_then(text)
                .unwrap();
            let fields: String = desk
                .connection()
                .query_row(
                    "SELECT group_concat(field) FROM (SELECT field FROM transaction_edit_fields WHERE event_id=? ORDER BY field)",
                    [event],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(fields, changed);
            if id == "both" {
                let reverted = daemon.step(
                    "undo",
                    "ui.transactions.history.revert",
                    Some(&format!(r#"{{"transaction":"a","event":"{event}"}}"#)),
                );
                assert_eq!(
                    path(&reverted, &["data", "transaction", "fiat_currency"]).and_then(text),
                    Some("USD")
                );
                assert_eq!(
                    path(&reverted, &["data", "transaction", "pricing_external_ref"])
                        .and_then(text),
                    Some("receipt")
                );
            }
        }
        daemon.step("stop", "daemon.shutdown", None);
        daemon.exit_cleanly();
    }
}

// --- quarantine root causes (tests/test_rust_quarantine_groups.py) ---

/// `a` is a root waiting rows name; `b` and `s` wait on it; `i` is
/// downstream with no nameable root; `t` is a root of its own.
const HELD: &str = r#"
DELETE FROM journal_quarantines;
INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
 ('a','w','p','missing_spot_price','{}','2024-05-01T00:00:00Z'),
 ('b','w','p','transfer_pair_dependency_blocked','{"blocked_by_transaction_ids": ["a"]}','2024-05-01T00:00:00Z'),
 ('s','w','p','custody_basis_barrier','{"root_transaction_ids": ["a", "missing"]}','2024-05-01T00:00:00Z'),
 ('i','w','p','basis_provenance_incomplete','{}','2024-05-01T00:00:00Z'),
 ('t','w','p','insufficient_lots','{"asset": "BTC"}','2024-05-01T00:00:00Z');
UPDATE profiles SET fiat_currency='eur';
"#;

fn held(golden: &str) -> Desk {
    resolve_desk(golden, "plain-unchanged", HELD)
}

#[test]
fn journals_quarantine_summary_carries_currency_and_definitions() {
    let mut desk = held("journals_quarantine_summary_carries_currency_and_definitions");
    let rows = desk.raw_session(
        "ui.journals.quarantine",
        &reads(
            "ui.journals.quarantine",
            &[
                Some("{}"),
                Some(r#"{"scope": "attention"}"#),
                Some(r#"{"scope": "waiting", "limit": 1}"#),
                Some(r#"{"offset": 3}"#),
            ],
        ),
        false,
    );
    let summary = path(&rows[1], &["data", "summary"]).unwrap();
    assert_eq!(
        path(summary, &["fiat_currency"]).and_then(text),
        Some("EUR")
    );
    let Some(Value::Dict(definitions)) = path(summary, &["definitions"]) else {
        panic!("definitions")
    };
    let keys: Vec<String> = definitions
        .iter()
        .map(|(k, _)| match k {
            kassiber_pyjson::Key::Str(k) => k.as_str().unwrap().to_owned(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        keys,
        [
            "count",
            "by_reason",
            "attention_count",
            "waiting_count",
            "blocking_count",
            "scope_count",
            "group_count"
        ]
    );
    desk.check();
}

#[test]
fn journals_resolve_by_group_reports_the_same_effect_and_book() {
    for (name, args) in [
        (
            "root_reprocess",
            r#"{"group_id": " root:a ", "action": "price_override", "fiat_rate": "10000", "reason": "Statement price"}"#,
        ),
        (
            "root_unmeasured",
            r#"{"group_id": "root:a", "action": "price_override", "fiat_value": "100", "reason": "r", "reprocess": false}"#,
        ),
        (
            "own_root_unmeasured",
            r#"{"group_id": "root:t", "action": "exclude", "reason": "Not ours", "reprocess": false}"#,
        ),
        (
            "own_root_reprocess",
            r#"{"group_id": "root:t", "action": "exclude", "reason": "Not ours"}"#,
        ),
        (
            "transaction_reprocess",
            r#"{"transaction": "a", "action": "price_override", "fiat_rate": "10000", "reason": "r"}"#,
        ),
        (
            "downstream_unmeasured",
            r#"{"transaction": "i", "action": "exclude", "reason": "r", "reprocess": false}"#,
        ),
    ] {
        let mut desk = held(&format!(
            "journals_resolve_by_group_reports_the_same_effect_and_book_{name}"
        ));
        let rows = recorded_override(&mut desk, args);
        let data = path(&rows[1], &["data"]).unwrap_or_else(|| panic!("{name}: {:?}", rows[1]));
        let status = path(data, &["quarantine_delta", "status"]).and_then(text);
        if args.contains("\"reprocess\": false") {
            assert_eq!(path(data, &["dependents_cleared"]), Some(&Value::Null));
            assert_eq!(status, Some("not_measured"), "{name}");
        } else {
            assert_eq!(status, Some("measured"), "{name}");
        }
        desk.check();
    }
}

// --- an undone automatic pairing (decision D4) ---

/// The send `s` held the way an undone Bark or exchange pairing leaves it:
/// the platform's statement against the receipt `i`'s chain observation, as
/// `crates/custody/tests/bark_settlement.rs` shows the custody build stores
/// it. A report-blocking quantity issue names it.
const UNDONE: &str = r#"
DELETE FROM journal_quarantines;
DELETE FROM journal_quantity_issues;
INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
 ('s','w','p','recorded_transfer_authority_conflict','{"authoritative_transaction_id": "i", "observation_authority_reason": "provenance_missing", "pairing_source": "row_matched", "required_for": "authoritative_same_event_wallet_observation"}','2026-10-31T12:00:00Z');
INSERT INTO journal_quantity_issues(issue_id,workspace_id,profile_id,issue_type,state,asset,amount_msat,occurred_at,transaction_ids_json,reason,detail_json,created_at) VALUES
 ('issue-s','w','p','custody_conflict','conflicting','BTC',150000000000,'2024-03-01T00:00:00Z','["s"]','recorded_transfer_authority_conflict','{}','2026-10-31T12:00:00Z');
"#;

/// The held row of `ui.journals.quarantine` once `dismissals` are stored.
fn undone_row(dismissals: &str) -> Value {
    let desk = journal_desk("unused", "plain-unchanged");
    desk.change(&format!("{UNDONE}{dismissals}"));
    let page = desk.ask("ui.journals.quarantine", "{}");
    let items = list(&page, &["data", "items"]);
    assert_eq!(items.len(), 1, "{page:?}");
    items[0].clone()
}

fn action_kinds(row: &Value) -> Vec<&str> {
    list(row, &["actions"])
        .iter()
        .map(|action| path(action, &["kind"]).and_then(text).unwrap())
        .collect()
}

fn dismissal(id: &str, out: &str, incoming: &str, expires_at: &str) -> String {
    format!(
        "INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,reason,created_at,expires_at) \
         VALUES('{id}','w','p','{out}','{incoming}','Not one movement','2026-10-31T12:00:00Z',{expires_at});"
    )
}

#[test]
fn an_undone_automatic_pairing_offers_its_restore_first_and_keeps_the_hold() {
    let held = |row: &Value| {
        (
            path(row, &["transaction_id"])
                .and_then(text)
                .map(str::to_owned),
            path(row, &["reason"]).and_then(text).map(str::to_owned),
            path(row, &["category"]).and_then(text).map(str::to_owned),
            path(row, &["blocks_reports"]).cloned(),
        )
    };
    let expected = (
        Some("s".to_owned()),
        Some("recorded_transfer_authority_conflict".to_owned()),
        Some("needs_decision".to_owned()),
        Some(Value::Bool(true)),
    );

    // Never paired, or a pairing nobody undid: decide by pairing.
    let plain = undone_row("");
    assert_eq!(held(&plain), expected);
    assert_eq!(action_kinds(&plain), ["pair_transfer", "sync_wallet"]);

    // Undone: the dismissal of exactly (s, i) leads. A permanent and a
    // still-running one count; another pair's dismissal does not.
    for expires_at in ["NULL", "'2999-01-01T00:00:00Z'"] {
        let row = undone_row(&format!(
            "{}{}",
            dismissal("d-undo", "s", "i", expires_at),
            dismissal("d-other", "s", "a", "NULL"),
        ));
        assert_eq!(held(&row), expected, "{expires_at}");
        assert_eq!(
            action_kinds(&row),
            ["restore_pairing", "pair_transfer", "sync_wallet"],
            "{expires_at}"
        );
        let restore = &list(&row, &["actions"])[0];
        for (key, value) in [
            ("transaction_id", "s"),
            ("dismissal_id", "d-undo"),
            ("out_transaction_id", "s"),
            ("in_transaction_id", "i"),
        ] {
            assert_eq!(path(restore, &[key]).and_then(text), Some(value), "{key}");
        }
    }

    // An expired dismissal or one naming the legs the other way round
    // restores nothing.
    for stored in [
        dismissal("d-old", "s", "i", "'2000-01-01T00:00:00Z'"),
        dismissal("d-reverse", "i", "s", "NULL"),
    ] {
        let row = undone_row(&stored);
        assert_eq!(held(&row), expected, "{stored}");
        assert_eq!(
            action_kinds(&row),
            ["pair_transfer", "sync_wallet"],
            "{stored}"
        );
    }
}
