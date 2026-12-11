//! The pure AI parts against Python's answers (`tests/data/vectors.json`,
//! from `scripts/gen_vectors.py`).

use std::sync::OnceLock;

use kassiber_ai::executor::{parse_tool_call, tool_result_denied};
use kassiber_ai::planner::{auto_tool_context_for_model, planned_auto_reads};
use kassiber_ai::provenance::{answer_provenance, record_tool_usage};
use kassiber_ai::redact::{redact_ai_tool_result, redact_tool_arguments};
use kassiber_ai::select::{build_responses_tools, select_tool_capabilities, tool_capabilities};
use kassiber_ai::summary::summarize_tool_call;
use kassiber_ai::validate::{validate_arguments, validate_schema_value};
use kassiber_ai::{get_tool, tools, ToolError};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::{PyStr, Value};

fn vectors() -> &'static Value {
    static VECTORS: OnceLock<Value> = OnceLock::new();
    VECTORS.get_or_init(|| {
        kassiber_pytext::loads(include_str!("data/vectors.json")).expect("vectors parse")
    })
}

fn section(name: &str) -> &'static [Value] {
    match get(vectors(), name) {
        Some(Value::List(items)) => items,
        _ => panic!("missing section {name}"),
    }
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    get(value, key).unwrap_or_else(|| panic!("missing {key} in {value:?}"))
}

fn text(value: &Value) -> &str {
    match value {
        Value::Str(text) => text.as_str().expect("UTF-8 text"),
        other => panic!("not text: {other:?}"),
    }
}

fn optional_text(value: &Value) -> Option<&str> {
    match value {
        Value::Null => None,
        other => Some(text(other)),
    }
}

fn message(error: &AppError) -> Value {
    match &error.message_codepoints {
        Some(message) => Value::Str((**message).clone()),
        None => s(error.message.as_str()),
    }
}

/// The Python `outcome()` record for a Rust result.
fn outcome(result: Result<(), ToolError>) -> Value {
    match result {
        Ok(()) => dict([("ok", Value::Null)]),
        Err(ToolError::App(error)) => dict([(
            "error",
            dict([
                ("code", s(error.code.as_str())),
                ("message", message(&error)),
                ("details", error.details.clone().unwrap_or(Value::Null)),
                ("hint", error.hint.as_deref().map(s).unwrap_or(Value::Null)),
                ("retryable", Value::Bool(error.retryable)),
            ]),
        )]),
        Err(other) => dict([("exception", s(format!("{other:?}")))]),
    }
}

fn messages(value: &Value) -> Option<&[Value]> {
    match value {
        Value::List(items) => Some(items),
        Value::Null => None,
        other => panic!("messages: {other:?}"),
    }
}

/// Tools only the Rust runtime offers (`docs/reference/rust-shell.md#rust-only-commands`),
/// last in the catalog so every Python tool keeps its index; the frozen
/// vectors never name them.
const RUST_ONLY_TOOLS: &[&str] = &[
    "ui.journals.verify",
    "ui.sources.coverage",
    "ui.sources.attest_coverage",
    "ui.reports.wealth_preview",
    "ui.wallets.checkpoints.add",
    "ui.wallets.checkpoints.list",
    "ui.wallets.checkpoints.remove",
    "ui.diagnostics.recent_failures",
    "ui.journals.quarantine_explain",
    "ui.wallets.balance_trace",
    "ui.sources.groups",
    "ui.reports.key_exposure",
    "ui.backends.query",
    "ui.wallets.checkpoints.check",
    "ui.wallets.spend_cost",
    "ui.chat_files.inspect",
    "ui.chat_files.artifacts",
    "ui.chat_files.keys",
    "ui.chat_files.match",
    "ui.chat_files.wallets.plan",
    "ui.chat_files.wallets.apply",
    "ui.chat_files.reference.plan",
    "ui.chat_files.reference.apply",
];

/// Rust-only tools and their capabilities, checked here since Python's vectors lack them.
const RUST_ONLY: [(&str, &[&str]); 22] = [
    ("ui.sources.coverage", &["operations", "wallets"]),
    ("ui.sources.attest_coverage", &["operations", "wallets"]),
    ("ui.reports.wealth_preview", &["reports"]),
    ("ui.wallets.checkpoints.add", &["operations", "wallets"]),
    ("ui.wallets.checkpoints.list", &["operations", "wallets"]),
    ("ui.wallets.checkpoints.remove", &["operations", "wallets"]),
    // Offered every turn: retrying blind is what it prevents.
    ("ui.diagnostics.recent_failures", &["core"]),
    // Offered with quarantine questions (the review pack) and transfers.
    (
        "ui.journals.quarantine_explain",
        &["reports", "review", "transactions", "transfers"],
    ),
    // Balance questions: wallets, reports and the review pack.
    (
        "ui.wallets.balance_trace",
        &["operations", "reports", "review", "wallets"],
    ),
    ("ui.sources.groups", &["operations", "wallets"]),
    // The key-exposure page's privacy pack and the reports area.
    ("ui.reports.key_exposure", &["privacy", "reports"]),
    ("ui.backends.query", &["operations", "wallets"]),
    ("ui.wallets.checkpoints.check", &["operations", "wallets"]),
    ("ui.wallets.spend_cost", &["operations", "wallets"]),
    // An attached file's reader and matcher: the wallets area, like its
    // import, and kept out of operations.
    ("ui.chat_files.inspect", &["wallets"]),
    ("ui.chat_files.artifacts", &["wallets"]),
    ("ui.chat_files.keys", &["wallets"]),
    ("ui.chat_files.match", &["wallets"]),
    ("ui.chat_files.wallets.plan", &["wallets"]),
    ("ui.chat_files.wallets.apply", &["wallets"]),
    ("ui.chat_files.reference.plan", &["wallets"]),
    ("ui.chat_files.reference.apply", &["wallets"]),
];

fn python_tools() -> impl Iterator<Item = &'static kassiber_ai::ToolEntry> {
    tools()
        .iter()
        .filter(|tool| !RUST_ONLY_TOOLS.contains(&tool.name.as_str()))
        .filter(|tool| !kassiber_ai::catalog::RUST_ONLY_TOOLS.contains(&tool.name.as_str()))
}

#[test]
fn tool_capabilities_match_python() {
    let Some(Value::Dict(expected)) = get(vectors(), "capabilities") else {
        panic!("capabilities");
    };
    for (name, want) in RUST_ONLY {
        let tool = tools().iter().find(|tool| tool.name == name).unwrap();
        let have: Vec<&str> = tool_capabilities(tool).into_iter().collect();
        assert_eq!(have, want, "{name}");
    }
    assert_eq!(expected.len(), python_tools().count());
    for tool in python_tools() {
        let want: Vec<Value> = match get(vectors(), "capabilities").and_then(|c| get(c, &tool.name))
        {
            Some(Value::List(items)) => items.clone(),
            other => panic!("{}: {other:?}", tool.name),
        };
        let have: Vec<Value> = tool_capabilities(tool).into_iter().map(s).collect();
        assert_eq!(have, want, "{}", tool.name);
    }
}

#[test]
fn selection_matches_python() {
    for case in section("selection") {
        let screen = match field(case, "screen_context") {
            Value::Null => None,
            other => Some(other),
        };
        let profile = optional_text(field(case, "profile"));
        let have = match build_responses_tools(messages(field(case, "messages")), screen, profile) {
            Ok(selected) => {
                let indexes: Vec<Value> = selected
                    .iter()
                    .filter(|tool| {
                        !RUST_ONLY_TOOLS.contains(&tool.name.as_str())
                            && !kassiber_ai::catalog::RUST_ONLY_TOOLS.contains(&tool.name.as_str())
                    })
                    .map(|tool| {
                        Value::from(
                            tools()
                                .iter()
                                .position(|entry| std::ptr::eq(entry, *tool))
                                .unwrap(),
                        )
                    })
                    .collect();
                dict([("tools", Value::List(indexes))])
            }
            Err(error) => outcome(Err(ToolError::App(error))),
        };
        assert_eq!(&have, field(case, "result"), "{case:?}");
        if profile != Some("bogus") {
            let capabilities = select_tool_capabilities(messages(field(case, "messages")), screen)
                .map(|set| Value::List(set.into_iter().map(s).collect()))
                .unwrap_or(Value::Null);
            assert_eq!(&capabilities, field(case, "capabilities"), "{case:?}");
        }
    }
}

#[test]
fn catalog_validation_matches_python() {
    for case in section("validation") {
        let tool = get_tool(text(field(case, "tool"))).unwrap();
        let mut have = outcome(validate_arguments(tool, field(case, "arguments")));
        // Rust-only choices added after the frozen Python vectors: the
        // `wealth` report kind, and the `network_fee` residual classification
        // (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet).
        let added = match tool.name.as_str() {
            "ui.reports.export" => Some("wealth"),
            "ui.custody.review.plan" | "ui.custody.review.apply" => Some("network_fee"),
            _ => None,
        };
        if let Some(added) = added {
            if let Value::Dict(ref mut top) = have {
                if let Some((_, Value::Dict(err))) = top
                    .iter_mut()
                    .find(|(k, _)| *k == kassiber_pyjson::Key::from("error"))
                {
                    if let Some((_, Value::Dict(details))) = err
                        .iter_mut()
                        .find(|(k, _)| *k == kassiber_pyjson::Key::from("details"))
                    {
                        if let Some((_, Value::List(allowed))) = details
                            .iter_mut()
                            .find(|(k, _)| *k == kassiber_pyjson::Key::from("allowed"))
                        {
                            allowed.retain(|v| *v != s(added));
                        }
                    }
                }
            }
        }
        assert_eq!(&have, field(case, "result"), "{case:?}");
    }
}

#[test]
fn synthetic_validation_matches_python() {
    for case in section("synthetic_validation") {
        let have = outcome(validate_schema_value(
            field(case, "value"),
            field(case, "schema"),
            "t",
        ));
        assert_eq!(&have, field(case, "result"), "{case:?}");
    }
}

#[test]
fn redaction_matches_python() {
    for case in section("redaction") {
        let value = field(case, "value");
        assert_eq!(
            &redact_tool_arguments(value),
            field(case, "arguments"),
            "{value:?}"
        );
        assert_eq!(
            &redact_ai_tool_result(value),
            field(case, "result"),
            "{value:?}"
        );
    }
}

#[test]
fn summaries_match_python() {
    for case in section("summaries") {
        let tool = get_tool(text(field(case, "tool"))).unwrap();
        match summarize_tool_call(tool, field(case, "arguments")) {
            Ok(summary) => assert_eq!(&Value::Str(summary), field(case, "summary"), "{case:?}"),
            // A call the consent card cannot describe is refused.
            Err(error) => assert_eq!(
                &outcome(Err(ToolError::App(error))),
                field(case, "outcome"),
                "{case:?}"
            ),
        }
    }
}

#[test]
fn call_parsing_and_denials_match_python() {
    for case in section("parse") {
        let index = match field(case, "index") {
            Value::Int(n) => usize::try_from(n.clone()).unwrap(),
            other => panic!("{other:?}"),
        };
        let call = parse_tool_call(field(case, "raw"), index);
        let have = dict([
            ("call_id", Value::Str(call.call_id)),
            ("name", Value::Str(call.name)),
            ("arguments", call.arguments),
            (
                "argument_error",
                call.argument_error.map(s).unwrap_or(Value::Null),
            ),
        ]);
        // Compared as JSON text: NaN is not equal to itself.
        let json = |value: &Value| {
            kassiber_pyjson::dumps(value, &kassiber_pyjson::Options::new()).unwrap()
        };
        assert_eq!(json(&have), json(field(case, "call")), "{case:?}");
    }
    for case in section("denied") {
        let message = match field(case, "message") {
            Value::Str(text) => Some(text.clone()),
            _ => None,
        };
        let have = tool_result_denied(text(field(case, "reason")), message.as_ref());
        assert_eq!(&have, field(case, "result"), "{case:?}");
    }
}

#[test]
fn planner_matches_python() {
    for case in section("planner") {
        let kind = optional_text(field(case, "system_prompt_kind"));
        let planned: Vec<Value> =
            planned_auto_reads(kind, messages(field(case, "messages")).unwrap())
                .into_iter()
                .map(|read| Value::List(vec![s(read.name), read.arguments]))
                .collect();
        assert_eq!(&Value::List(planned), field(case, "planned"), "{case:?}");
    }
}

#[test]
fn context_messages_match_python() {
    for case in section("context") {
        let Value::List(context) = field(case, "context") else {
            panic!("context");
        };
        let have = auto_tool_context_for_model(context);
        assert_eq!(have, text(field(case, "message")), "{case:?}");
    }
}

#[test]
fn provenance_matches_python() {
    for case in section("provenance") {
        let mut state = field(case, "initial").clone();
        let Value::List(steps) = field(case, "steps") else {
            panic!("steps");
        };
        for step in steps {
            let Value::List(step) = step else {
                panic!("step")
            };
            record_tool_usage(&mut state, &PyStr::from(text(&step[0])), &step[1]);
        }
        assert_eq!(&state, field(case, "state"), "{case:?}");
        let have = answer_provenance(
            field(case, "provider"),
            field(case, "validated"),
            &state,
            field(case, "egress"),
            "2026-11-05T00:00:00Z",
        );
        assert_eq!(&have, field(case, "provenance"), "{case:?}");
    }
}

#[test]
fn surrogate_text_survives_redaction() {
    let raw = PyStr::from_code_points([0xD800, 0x20, 0x2F, 0x61, 0x2F, 0x62]).unwrap();
    let redacted = redact_ai_tool_result(&Value::Str(raw));
    assert_eq!(
        redacted,
        Value::Str(
            PyStr::from_code_points(
                [0xD800, 0x20]
                    .into_iter()
                    .chain("<redacted-path>".chars().map(u32::from))
            )
            .unwrap()
        )
    );
}

#[test]
fn chain_analysis_projection_matches_python() {
    for case in section("projection") {
        let projected =
            kassiber_ai::analysis::project_ai_result(field(case, "value"), &mut |value| {
                Ok(format!("ref({value})"))
            })
            .unwrap();
        assert_eq!(&projected, field(case, "projected"), "{case:?}");
    }
}

#[test]
fn stale_journal_figures_are_withheld_as_python_withholds_them() {
    let cases = section("stale_journals");
    assert!(cases.len() > 40);
    for case in cases {
        let projected = kassiber_ai::projections::stale_journal_figures_for_ai(
            text(field(case, "kind")),
            field(case, "payload").clone(),
        );
        assert_eq!(&projected, field(case, "projected"), "{case:?}");
    }
}

/// The Python `outcome()` record for a Rust result with a value; a Python
/// exception other than `AppError` compares by its presence only.
fn value_outcome(result: Result<Value, ToolError>, expected: &Value) -> Value {
    match result {
        Ok(value) => dict([("ok", value)]),
        Err(ToolError::App(error)) => outcome(Err(ToolError::App(error))),
        Err(_) if get(expected, "exception").is_some() => expected.clone(),
        Err(other) => dict([("exception", s(format!("{other:?}")))]),
    }
}

#[test]
fn ai_review_operation_rules_match_python() {
    use kassiber_ai::review::validate_operations;
    for case in section("review_operations") {
        let operations = field(case, "operations");
        let operations = (!matches!(operations, Value::Null)).then_some(operations);
        let full_access = field(case, "full_access") == &Value::Bool(true);
        // The generator's book: two components and nothing else.
        let mut lookup = |id: &str| match id {
            "conv" => Ok(dict([("conservation_mode", s("conversion"))])),
            "qty" => Ok(dict([("conservation_mode", s("quantity"))])),
            _ => Err(AppError::new(
                "not_found",
                "custody component was not found",
            )),
        };
        let have = outcome(validate_operations(
            operations,
            full_access,
            Some(&mut lookup),
        ));
        assert_eq!(&have, field(case, "outcome"), "{case:?}");
    }
}

#[test]
fn report_export_targets_match_python() {
    use kassiber_ai::mutate::report_export_target;
    for case in section("export_target") {
        let expected = field(case, "outcome");
        let have = value_outcome(
            report_export_target(field(case, "arguments"))
                .map(|(kind, args)| Value::List(vec![s(kind), args]))
                .map_err(ToolError::App),
            expected,
        );
        assert_eq!(&have, expected, "{case:?}");
    }
}

/// Rust-only: the summary PDF also takes the book's tax `year`, which the
/// core resolves through the book's calendar (Python dropped it).
#[test]
fn summary_report_export_forwards_the_tax_year() {
    use kassiber_ai::mutate::report_export_target;
    let arguments = kassiber_pytext::loads(
        r#"{"report":"summary","format":"pdf","year":2024,"wallet":"w","verify":true}"#,
    )
    .unwrap();
    let (kind, args) = report_export_target(&arguments).unwrap();
    assert_eq!(kind, "ui.reports.export_summary_pdf");
    assert_eq!(
        args,
        kassiber_pytext::loads(r#"{"year":2024,"wallets":["w"]}"#).unwrap()
    );
}

#[test]
fn strict_wallet_sync_arguments_match_python() {
    use kassiber_ai::mutate::strict_wallets_sync_args;
    for case in section("wallets_sync") {
        let expected = field(case, "outcome");
        let have = value_outcome(
            strict_wallets_sync_args(field(case, "arguments")).map_err(ToolError::App),
            expected,
        );
        assert_eq!(&have, expected, "{case:?}");
    }
}

#[test]
fn sync_failures_match_python() {
    use kassiber_ai::executor::sync_payload_has_errors;
    for case in section("sync_errors") {
        let payload = field(case, "payload");
        let payload = (!matches!(payload, Value::Null)).then_some(payload);
        assert_eq!(
            Value::Bool(sync_payload_has_errors(payload)),
            *field(case, "errors"),
            "{case:?}"
        );
    }
}

#[test]
fn ai_egress_view_matches_python() {
    use kassiber_ai::projections::egress_view;
    for case in section("egress_view") {
        let expected = field(case, "outcome");
        let mut calls = Vec::new();
        let ledger = field(case, "ledger").clone();
        let have = value_outcome(
            egress_view(field(case, "arguments"), &mut |after_id, limit| {
                calls.push(Value::List(vec![Value::from(after_id), Value::from(limit)]));
                Ok(ledger.clone())
            }),
            expected,
        );
        assert_eq!(&have, expected, "{case:?}");
        assert_eq!(&Value::List(calls), field(case, "calls"), "{case:?}");
    }
}

#[test]
fn file_analysis_egress_matches_python() {
    use kassiber_ai::file_analysis::redact_for_egress;
    for case in section("file_egress") {
        assert_eq!(
            &redact_for_egress(field(case, "analysis")),
            field(case, "redacted"),
            "{case:?}"
        );
    }
}

#[test]
fn ownership_results_for_ai_match_python() {
    use kassiber_ai::projections::identify_result_for_ai;
    for case in section("identify") {
        assert_eq!(
            &identify_result_for_ai(field(case, "item")),
            field(case, "redacted"),
            "{case:?}"
        );
    }
}

#[test]
fn planned_review_artifact_checks_match_python() {
    use kassiber_ai::review::check_planned_artifact;
    for case in section("planned_artifact") {
        let payload = field(case, "payload");
        let expected = field(case, "outcome");
        let have = value_outcome(
            check_planned_artifact(payload)
                .map(|()| payload.clone())
                .map_err(ToolError::App),
            expected,
        );
        assert_eq!(&have, expected, "{case:?}");
    }
}

#[test]
fn undo_hints_match_python() {
    use kassiber_ai::undo::undo_hint;
    let now = kassiber_pytext::iso_datetime(text(field(vectors(), "undo_now")))
        .unwrap()
        .utc_us();
    let cases = section("undo");
    assert!(cases.len() > 50);
    for case in cases {
        let have = undo_hint(
            text(field(case, "tool")),
            field(case, "arguments"),
            field(case, "data"),
            now,
        )
        .unwrap_or(Value::Null);
        assert_eq!(&have, field(case, "hint"), "{case:?}");
    }
}

#[test]
fn chat_visuals_match_python() {
    use kassiber_ai::visuals::{
        build_chat_visual, model_digest, normalize_visual_args, readiness_from_blockers,
    };
    let visuals = field(vectors(), "visuals");
    let list = |key: &str| match field(visuals, key) {
        Value::List(items) => items.as_slice(),
        other => panic!("{key}: {other:?}"),
    };
    for case in list("normalize") {
        let have = match normalize_visual_args(field(case, "args")) {
            Ok(spec) => dict([("ok", spec)]),
            Err(error) => outcome(Err(ToolError::App(error))),
        };
        assert_eq!(&have, field(case, "outcome"), "{case:?}");
    }
    for case in list("readiness") {
        assert_eq!(
            &readiness_from_blockers(field(case, "payload")),
            field(case, "readiness"),
            "{case:?}"
        );
    }
    let now = kassiber_pytext::iso_datetime(text(field(vectors(), "visuals_now")))
        .unwrap()
        .utc_us();
    let optional = |value: &'static Value| (*value != Value::Null).then_some(value);
    assert!(list("build").len() > 40);
    for case in list("build") {
        let built = build_chat_visual(
            field(case, "spec"),
            field(case, "payload"),
            text(field(case, "fiat_currency")),
            optional(field(case, "readiness")),
            optional(field(case, "local_reference")),
            field(case, "context"),
            now,
        );
        assert_eq!(&built, field(case, "visual"), "{:?}", field(case, "spec"));
        assert_eq!(&model_digest(&built), field(case, "model_digest"));
    }
}
