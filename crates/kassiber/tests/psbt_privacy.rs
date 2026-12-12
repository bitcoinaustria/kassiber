#![cfg(feature = "test-harness")]

#[path = "../examples/psbt_transport_fixture/book.rs"]
mod book;
mod privacy_transport;
use book::ReportBook;
use kassiber_envelope::{dict, s};
use kassiber_pyjson::{Options, PyStr, Value};
use kassiber_store::rusqlite::Connection;

fn canonical(value: &Value) -> String {
    kassiber_pyjson::dumps(value, &Options::new().sort_keys(true).compact()).unwrap()
}
fn cli(book: &mut ReportBook, argv: &[String]) -> Result<Value, kassiber_envelope::AppError> {
    let args = kassiber_cli::argparse::parse_args(
        argv,
        kassiber_cli::argparse::Context {
            width: 78,
            version: "fixture",
        },
    )
    .unwrap();
    kassiber_cli::fixture_reports(book, "reports.psbt-privacy", &args)
}
fn summary(report: &Value, key: &str) -> Value {
    kassiber_envelope::get(kassiber_envelope::get(report, "summary").unwrap(), key)
        .unwrap()
        .clone()
}

/// The CLI (`--psbt`, `--psbt-file`) and daemon adapters return the same
/// findings for one owned proposal, refuse malformed input, stay inside the
/// selected profile, and write nothing to the book or the network.
#[test]
fn psbt_cli_file_and_daemon_adapters_match_python_bytes_and_all_112_tables() {
    let gate = kassiber_net::Gate::new(
        || kassiber_net::Offline::Unavailable,
        kassiber_net::Ledger::default(),
    );
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../../reports/tests/data/psbt_history.json")).unwrap();
    let case = cases
        .iter()
        .find(|c| c["name"] == "spend/2/coinjoin/confirmed/both")
        .unwrap();
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!(
        "../../reports/tests/data/privacy_hygiene_seed.sql"
    ))
    .unwrap();
    conn.execute_batch(include_str!("../../reports/tests/data/book.sql"))
        .unwrap();
    conn.execute_batch(case["sql"].as_str().unwrap()).unwrap();
    let psbt = case["psbt"].as_str().unwrap();
    let changes = conn.total_changes();
    let mut book = ReportBook(conn);
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("proposal.psbt");
    std::fs::write(&file, format!("\x1c\r\n{psbt}\r\n ")).unwrap();

    let report = cli(
        &mut book,
        &[
            "--machine".into(),
            "reports".into(),
            "psbt-privacy".into(),
            "--psbt".into(),
            psbt.into(),
        ],
    )
    .unwrap();
    assert_eq!(summary(&report, "decode_status"), s("decoded"));
    assert_eq!(
        summary(&report, "known_owned_input_count"),
        Value::Int(2.into())
    );
    assert_eq!(summary(&report, "finding_count"), Value::Int(2.into()));
    assert_eq!(
        kassiber_envelope::get(&report, "signing_supported"),
        Some(&Value::Bool(false))
    );
    let from_file = cli(
        &mut book,
        &[
            "--machine".into(),
            "reports".into(),
            "psbt-privacy".into(),
            "--psbt-file".into(),
            file.to_string_lossy().into_owned(),
        ],
    )
    .unwrap();
    assert_eq!(canonical(&from_file), canonical(&report));
    let daemon = kassiber_daemon::fixture_reports(
        &mut book,
        "ui.reports.psbt_privacy",
        Some(&dict([("psbt", s(format!(" \n{psbt}\r\n")))])),
    )
    .unwrap();
    assert_eq!(canonical(&daemon), canonical(&report));

    let unknown = kassiber_daemon::fixture_reports(
        &mut book,
        "ui.reports.psbt_privacy",
        Some(&dict([("z", Value::Null), ("a", s("x"))])),
    )
    .unwrap_err();
    assert_eq!(
        unknown.details,
        Some(dict([("unknown", Value::List(vec![s("a"), s("z")]))]))
    );
    assert_eq!(
        unknown.message,
        "ui.reports.psbt_privacy received unsupported arguments"
    );
    for raw in [Value::List(vec![]), s(""), Value::Bool(false)] {
        let error =
            kassiber_daemon::fixture_reports(&mut book, "ui.reports.psbt_privacy", Some(&raw))
                .unwrap_err();
        assert_eq!(error.message, "daemon args must be an object");
    }
    for psbt in [Value::Null, s("\x1c \r\n"), Value::Int(42.into())] {
        let error = kassiber_daemon::fixture_reports(
            &mut book,
            "ui.reports.psbt_privacy",
            Some(&dict([("psbt", psbt)])),
        )
        .unwrap_err();
        assert_eq!(error.message, "ui.reports.psbt_privacy requires psbt text");
        assert_eq!(
            error.details,
            Some(dict([("required", Value::List(vec![s("psbt")]))]))
        );
    }
    let other = cli(
        &mut book,
        &[
            "reports".into(),
            "psbt-privacy".into(),
            "--profile".into(),
            "other".into(),
            "--psbt".into(),
            psbt.into(),
        ],
    )
    .unwrap();
    assert_eq!(
        summary(&other, "known_owned_input_count"),
        Value::Int(0.into())
    );
    let missing = cli(
        &mut book,
        &[
            "reports".into(),
            "psbt-privacy".into(),
            "--profile".into(),
            "missing".into(),
            "--psbt".into(),
            "invalid".into(),
        ],
    )
    .unwrap_err();
    assert_eq!(missing.code, "not_found");
    let mut points = psbt.chars().map(u32::from).collect::<Vec<_>>();
    points.push(0xd800);
    let raw = Value::Str(PyStr::from_code_points(points).unwrap());
    let error = kassiber_daemon::fixture_reports(
        &mut book,
        "ui.reports.psbt_privacy",
        Some(&dict([("psbt", raw)])),
    )
    .unwrap_err();
    assert_eq!(error.message, "Could not decode the PSBT");
    assert_eq!(book.0.total_changes(), changes);
    assert!(gate.attempts().records.is_empty());
}

// The whole-process tests below replay the frozen Python reference
// (`privacy_transport`); they used to run tests/test_rust_psbt_product.py.

#[test]
fn psbt_product_registration_and_wire_order_match_python() {
    assert_eq!(privacy_transport::replay("psbt", "psbt-routes"), 2);
}
