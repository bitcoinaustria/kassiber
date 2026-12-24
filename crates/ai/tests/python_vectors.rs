//! The pure AI parts against Python's answers (`tests/data/vectors.json`,
//! from `scripts/gen_vectors.py`).

use std::sync::OnceLock;

use kassiber_ai::planner::planned_auto_reads;
use kassiber_ai::redact::{redact_ai_tool_result, redact_tool_arguments};
use kassiber_ai::select::{build_responses_tools, select_tool_capabilities};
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
    "ui.wallets.addresses",
    "ui.transactions.signatures",
    "ui.wallets.signers",
    "ui.wallets.groups.activity",
    "ui.wallets.groups.list",
    "ui.wallets.groups.options",
    "ui.wallets.groups.save",
    "ui.wallets.groups.dissolve",
    "ui.wallets.checkpoints.list",
    "ui.wallets.checkpoints.remove",
    "ui.diagnostics.recent_failures",
    "ui.journals.quarantine_explain",
    "ui.wallets.balance_trace",
    "ui.sources.groups",
    "ui.reports.key_exposure",
    "ui.backends.query",
    "ui.wallets.checkpoints.check",
    "ui.rates.history.fetch",
    "ui.wallets.spend_cost",
    "ui.reports.plan_sale",
    "ui.chat_files.inspect",
    "ui.chat_files.artifacts",
    "ui.chat_files.keys",
    "ui.chat_files.match",
    "ui.chat_files.wallets.plan",
    "ui.chat_files.wallets.apply",
    "ui.chat_files.reference.plan",
    "ui.chat_files.reference.apply",
];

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
        // Whole days of the synced book replaced the window this read asked
        // the node for (docs/reference/lightning-opsec.md#the-lightning-result).
        if tool.name == "ui.reports.lightning_profitability" {
            continue;
        }
        let mut args = field(case, "arguments").clone();
        // The archived validator predates mandatory review binding. Supply
        // that new field here so we still test the old argument errors.
        // The live missing-fingerprint rejection is covered by fences.
        if tool.name == "ui.source_funds.cases.save"
            && matches!(args, Value::Dict(_))
            && get(&args, "expected_review_fingerprint").is_none()
        {
            kassiber_envelope::set(&mut args, "expected_review_fingerprint", s("a".repeat(64)));
        }
        let mut have = outcome(validate_arguments(tool, &args));
        // Rust-only choices added after the frozen Python vectors include
        // extension authoring, wealth and confirmation reports and the network fee classification
        // (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet).
        let added = match tool.name.as_str() {
            "read_skill_reference" => Some("extension-authoring"),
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
                            allowed.retain(|v| {
                                *v != s(added)
                                    && !(tool.name == "ui.reports.export"
                                        && *v == s("transaction_confirmation"))
                            });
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
            Ok(summary) if kassiber_ai::consent::book_set_read(&tool.name) => {
                let question = summary.as_str().unwrap();
                assert!(question.contains("workspace") && question.contains("this answer"));
            }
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
fn planner_matches_python() {
    for case in section("planner") {
        let kind = optional_text(field(case, "system_prompt_kind"));
        let planned: Vec<Value> =
            planned_auto_reads(kind, messages(field(case, "messages")).unwrap())
                .into_iter()
                .map(|read| Value::List(vec![s(read.name), read.arguments]))
                .collect();
        // The frozen planner predates explicit per-answer consent.
        let mut expected = field(case, "planned").clone();
        if let Value::List(reads) = &mut expected {
            reads.retain(|read| {
                !matches!(read, Value::List(parts) if parts.first() == Some(&s("ui.profiles.snapshot")))
            });
        }
        assert_eq!(Value::List(planned), expected, "{case:?}");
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
fn report_export_keeps_wallet_scope_and_current_holdings_explicit() {
    use kassiber_ai::mutate::report_export_target;
    for (report, options) in [
        ("summary", r#""wallets":["a","b"],"include_snapshot":true"#),
        ("austrian_e1kv", r#""include_snapshot":true"#),
    ] {
        let args = kassiber_pytext::loads(&format!(
            r#"{{"report":"{report}","format":"pdf","year":2025,{options}}}"#
        ))
        .unwrap();
        let want = kassiber_pytext::loads(&format!(r#"{{"year":2025,{options}}}"#)).unwrap();
        let tool = get_tool("ui.reports.export").unwrap();
        validate_arguments(tool, &args).unwrap();
        assert!(summarize_tool_call(tool, &args)
            .unwrap()
            .as_str()
            .unwrap()
            .contains("current holdings"));
        assert_eq!(report_export_target(&args).unwrap().1, want);
    }
    for raw in [
        r#"{"report":"summary","format":"pdf","wallet":"a","wallets":["b"]}"#,
        r#"{"report":"austrian_e1kv","format":"pdf","wallet":"a","include_snapshot":true}"#,
        r#"{"report":"austrian_e1kv","format":"pdf","wallets":["a"]}"#,
        r#"{"report":"austrian_e1kv","format":"xlsx","include_snapshot":true}"#,
    ] {
        assert!(report_export_target(&kassiber_pytext::loads(raw).unwrap()).is_err());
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
