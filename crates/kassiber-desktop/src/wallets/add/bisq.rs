//! Bisq's import result and hold reasons in words, shared by the Add connection summary and the
//! Review explanation of a held trade.

use serde_json::Value;

use crate::i18n::{t, tr};

/// The import's `bisq_review_required` trades as lines: what was held and why.
pub fn held_lines(r: &Value) -> Vec<String> {
    r.get("bisq_review_required")
        .and_then(Value::as_array)
        .map(|held| {
            held.iter()
                .map(|h| {
                    let s = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or("");
                    tr(
                        "connections:add.summary.bisqHeldTrade",
                        &[
                            ("trade", s("trade_id")),
                            ("reason", &reason(s("reason"))),
                            ("status", s("status")),
                        ],
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A Bisq hold reason in words; an unknown code reads as itself.
pub fn reason(code: &str) -> String {
    let key = format!("connections:add.summary.bisqReason.{code}");
    if !code.is_empty() && crate::i18n::has(&key) {
        t(&key)
    } else {
        code.to_owned()
    }
}
