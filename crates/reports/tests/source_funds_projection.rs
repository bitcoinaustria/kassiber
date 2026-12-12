use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::{dumps, Options, Value};
use kassiber_reports::{source_funds_disclosure as disclosure, source_funds_projection};

fn value<'a>(row: &'a Value, key: &str) -> &'a Value {
    get(row, key).unwrap_or(&Value::Null)
}
fn text(row: &Value, key: &str) -> String {
    kassiber_envelope::py_str(value(row, key))
}
fn project(operation: &str, request: &Value) -> Result<Value, AppError> {
    Ok(match operation {
        "shape" => {
            let mut report = request.clone();
            source_funds_projection::add_shape(&mut report)?;
            report
        }
        "transaction" => disclosure::transaction_node(
            value(request, "row"),
            &text(request, "mode"),
            value(request, "required"),
            kassiber_envelope::truthy(value(request, "is_target")),
            value(request, "overrides"),
        )?,
        "source" => disclosure::source_node(
            value(request, "row"),
            &text(request, "mode"),
            value(request, "required"),
        )?,
        "attachment" => disclosure::attachment(value(request, "row"), &text(request, "mode"))?,
        "options" => disclosure::report_options(request)?,
        "context" => disclosure::report_context(request),
        "reveal" => s(disclosure::reveal_mode(request)?),
        "purpose" => s(disclosure::report_purpose(request)?),
        "edge_explanation" => {
            let Value::List(endpoints) = value(request, "endpoint_ids") else {
                panic!("endpoint ids")
            };
            disclosure::edge_explanation(
                value(request, "explanation"),
                &text(request, "mode"),
                &endpoints
                    .iter()
                    .map(kassiber_envelope::py_str)
                    .collect::<Vec<_>>(),
                value(request, "overrides"),
            )
        }
        _ => panic!("unknown projection {operation}"),
    })
}
fn outcome(result: Result<Value, AppError>) -> Value {
    match result {
        Ok(data) => dict([("ok", data)]),
        Err(error) => dict([(
            "error",
            dict([
                ("code", s(error.code)),
                ("message", s(error.message)),
                ("hint", error.hint.map(s).unwrap_or(Value::Null)),
                ("details", error.details.unwrap_or(Value::Null)),
                ("retryable", Value::Bool(error.retryable)),
            ]),
        )]),
    }
}
#[test]
fn source_funds_projection_preserves_full_bytes_disclosure_flow_and_all_tables() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("data/source_funds_projection.json")).unwrap();
    assert!(cases.len() >= 400);
    // The projections take no book, so there are no tables to compare.
    for case in &cases {
        let request = kassiber_pytext::loads(case["input_json"].as_str().unwrap()).unwrap();
        let actual = outcome(project(case["operation"].as_str().unwrap(), &request));
        assert_eq!(
            dumps(&actual, &Options::new().compact()).unwrap(),
            case["expected_json"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}
