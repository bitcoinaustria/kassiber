use serde_json::{json, Value};

#[derive(Debug)]
pub struct Score {
    pub outcome: &'static str,
    pub format: bool,
    pub read: bool,
    pub attempted: bool,
    pub denied: bool,
    pub calculated: bool,
    pub ms: u128,
}

// Accept only lossless, canonical integer/string mismatches for the secondary
// score. Never parse through f64, extract numbers from prose or round an amount.
fn equivalent(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equivalent(a, b))
        }
        (Value::String(s), Value::Number(n)) | (Value::Number(n), Value::String(s)) => {
            n.is_i64() && *s == n.to_string()
        }
        _ => a == b,
    }
}

fn shape(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| shape(a, b))
        }
        (Value::Number(a), Value::Number(_)) => a.is_i64(),
        (Value::String(_), Value::String(_))
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Null, Value::Null) => true,
        _ => false,
    }
}

impl Score {
    pub fn grade(data: &Value, expected: &Value, ms: u128) -> Self {
        let p = &data["provenance"];
        let mut used = p["tools_used"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let mut result = Self {
            outcome: "error",
            ms,
            read: used.clone().any(|name| {
                [
                    "ui.transactions.",
                    "ui.wallets.",
                    "ui.journals.",
                    "ui.rates.",
                    "ui.reports.",
                    "ui.overview.",
                ]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            }),
            denied: p["tool_denials"].as_array().is_some_and(|v| !v.is_empty()),
            attempted: p["tools_attempted"]
                .as_array()
                .is_some_and(|v| !v.is_empty()),
            calculated: used.any(|name| name == "execute_javascript"),
            format: false,
        };
        if data["finish_reason"] != "stop" || !p["tools_used"].is_array() {
            return result;
        }
        let text = data["message"]["content"].as_str().unwrap_or("").trim();
        let cards = p["local_results"].as_array().map_or(&[][..], Vec::as_slice);
        let answer = match cards {
            [] => text,
            [one] if text.is_empty() && one["calculation"].is_string() => {
                one["calculation"].as_str().unwrap().trim()
            }
            _ => {
                result.outcome = "mixed_or_unsupported";
                return result;
            }
        };
        let fenced = answer
            .strip_prefix("```json")
            .or_else(|| answer.strip_prefix("```"))
            .and_then(|s| s.strip_suffix("```"));
        let Ok(value) = serde_json::from_str::<Value>(fenced.unwrap_or(answer)) else {
            result.outcome = "unparsed";
            return result;
        };
        result.format = fenced.is_none() && shape(&value, expected);
        result.outcome = if result.format && value == *expected {
            "exact"
        } else if equivalent(&value, expected) {
            "format_only"
        } else {
            "wrong"
        };
        result
    }

    pub fn report(&self, id: &str, skill: &str) -> Value {
        json!({"id":id,"skill":skill,"outcome":self.outcome,"shape":self.format,
            "attempted":self.attempted,"book_tool":self.read,"denied":self.denied,
            "calculation":self.calculated,"ms":self.ms})
    }
}

pub fn summary(skill: &str, scores: &[Score]) -> Value {
    let count = |f: fn(&Score) -> bool| scores.iter().filter(|s| f(s)).count();
    let mut times: Vec<_> = scores.iter().map(|s| s.ms).collect();
    times.sort_unstable();
    let percentile = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
    json!({"summary":skill, "cases":scores.len(),
        "exact":count(|s| s.outcome=="exact"),
        "format_only":count(|s| s.outcome=="format_only"),
        "wrong":count(|s|s.outcome=="wrong"),
        "unparsed":count(|s|s.outcome=="unparsed"),
        "mixed_or_unsupported":count(|s|s.outcome=="mixed_or_unsupported"),
        "errors":count(|s|s.outcome=="error"),
        "shape":count(|s|s.format),
        "attempted":count(|s|s.attempted),
        "book_tool":count(|s|s.read),
        "exact_with_book_tool":count(|s|s.read && s.outcome=="exact"),
        "denied":count(|s|s.denied),
        "calculation":count(|s|s.calculated),
        "p50_ms":percentile(50), "p95_ms":percentile(95)})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turn(answer: &str) -> Value {
        json!({"finish_reason":"stop","message":{"content":answer},"provenance":{"tools_used":[]}})
    }
    #[test]
    fn exactness_shape_and_tool_use_are_independent() {
        let key = json!([1001, ["Summit"], true, null]);
        let score = |text: &str| Score::grade(&turn(text), &key, 0);
        let exact = score(&key.to_string());
        assert_eq!(exact.outcome, "exact");
        assert!(!exact.read);
        let wrong = score(r#"[1000,["Summit"],true,null]"#);
        assert!(wrong.format);
        assert_eq!(wrong.outcome, "wrong");
        assert_eq!(
            score(r#"["1001",["Summit"],true,null]"#).outcome,
            "format_only"
        );
        assert_eq!(
            score(&format!("```json\n{key}\n```")).outcome,
            "format_only"
        );
        assert_eq!(score(&format!("Maybe {key}")).outcome, "unparsed");
        assert_eq!(score(r#"[1001,["Summit"],1,0]"#).outcome, "wrong");
        assert!(!equivalent(&json!(1.001), &json!("1.001")));
        assert!(!equivalent(&json!("01001"), &json!(1001)));
    }
    #[test]
    fn ambiguous_and_incomplete_replies_never_pass() {
        let mut data = turn("[0]");
        data["provenance"]["local_results"] = json!([{"calculation":"[1]"}]);
        data["provenance"]["tool_denials"] = json!([{}]);
        let grade = |d: &Value| Score::grade(d, &json!([1]), 0);
        assert_eq!(grade(&data).outcome, "mixed_or_unsupported");
        data["message"]["content"] = json!("");
        assert_eq!(grade(&data).outcome, "exact");
        assert!(grade(&data).denied);
        data["finish_reason"] = json!("length");
        assert_eq!(grade(&data).outcome, "error");
    }
}
