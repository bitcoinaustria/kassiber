//! The secret floor against Python's output (`scripts/gen_scanner_vectors.py`):
//! `fixture_corpora_match_python` checks every case of the shared fixture
//! corpora.

use kassiber_envelope::get;
use kassiber_envelope::redaction::{redact_secret_py, redact_secret_text, redact_secret_value};
use kassiber_pyjson::{Key, PyStr, Value};
use kassiber_pytext::loads;

fn py_text(value: &Value) -> PyStr {
    match value {
        Value::Str(s) => s.clone(),
        other => panic!("expected a string, got {other:?}"),
    }
}

#[test]
fn fixture_corpora_match_python() {
    let mut counts = std::collections::BTreeMap::new();
    let mut mismatches = Vec::new();
    for (number, line) in include_str!("data/secret_floor.txt").lines().enumerate() {
        let case = loads(line).unwrap();
        let set = py_text(get(&case, "set").unwrap())
            .as_str()
            .unwrap()
            .to_owned();
        let input = py_text(get(&case, "in").unwrap());
        let expected = py_text(get(&case, "out").unwrap());
        *counts.entry(set.clone()).or_insert(0usize) += 1;
        let output = redact_secret_py(&input);
        if output != expected {
            mismatches.push(format!(
                "line {} ({set}): {input:?}\n  python {expected:?}\n  rust   {output:?}",
                number + 1
            ));
        }
        let wrapped = Value::Dict(vec![(Key::from("message"), Value::Str(input.clone()))]);
        let expected_value = Value::Dict(vec![(Key::from("message"), Value::Str(expected))]);
        assert_eq!(
            redact_secret_value(&wrapped),
            expected_value,
            "line {}",
            number + 1
        );
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches[..mismatches.len().min(20)].join("\n")
    );
    let expected: std::collections::BTreeMap<String, usize> = [
        ("cases", 444),
        ("5e_cases", 215),
        ("5f_cases", 135),
        ("5g_cases", 76),
        ("5h_cases", 84),
        ("5i_cases", 133),
    ]
    .into_iter()
    .map(|(set, count)| (set.to_owned(), count))
    .collect();
    assert_eq!(counts, expected);
}

#[test]
fn oversized_records_are_masked_whole() {
    let limit = kassiber_envelope::redaction::scanner::REDACTION_LIMIT;
    assert_eq!(redact_secret_text(&"x".repeat(limit)), "x".repeat(limit));
    let long = format!("password=Pw9Leak {}", "x".repeat(limit));
    assert_eq!(redact_secret_text(&long), "[redacted-oversized]");
}
