//! Why an authored component or a gap hold failed to compile, as readers may
//! see it.
//!
//! A refused compilation becomes one quantity issue whose `details` carry the
//! compiler's fixed English rule text (`message`) and the ids and msat amounts
//! it compared (`compiler_details`). The quarantine it holds names only the
//! issue, so the held rows read `custody_component_claim_compile` and nothing
//! else. [`summary`] is the one projection of that issue for the quarantine
//! reader, review cases and review-plan effects: an allowlist, so a detail a
//! later compiler rule adds reaches no reader before it is reviewed here.
//! Nothing here grants authority; the stored projection does not change.
use serde_json::{Map, Value};

/// The longest compiler message a reader receives; the rule texts are short.
const MAX_MESSAGE_CHARS: usize = 240;

/// Identifiers and enumerations the compiler names in its details.
const TEXT_KEYS: [&str; 9] = [
    "transaction_id",
    "allocation_id",
    "source_leg_id",
    "sink_leg_id",
    "role",
    "drift_kind",
    "effective_state",
    "evidence_status",
    "payout_id",
];

/// Exact msat amounts the compiler compared.
const MSAT_KEYS: [&str; 5] = [
    "claimed_msat",
    "principal_msat",
    "claimed_fee_msat",
    "observed_fee_msat",
    "stranded_msat",
];

/// The reader projection of one quantity issue, or `None` when the issue is
/// not a refused compilation (it carries no compiler `message`).
pub fn summary(issue: &Value) -> Option<Value> {
    let details = &issue["details"];
    let message = details["message"].as_str()?;
    let mut out = Map::new();
    out.insert(
        "message".into(),
        Value::String(message.chars().take(MAX_MESSAGE_CHARS).collect()),
    );
    if let Some(code) = issue["reason"].as_str().filter(|c| !c.is_empty()) {
        out.insert("code".into(), Value::String(code.into()));
    }
    for key in ["component_id", "gap_id"] {
        if let Some(id) = details[key].as_str().filter(|id| !id.is_empty()) {
            out.insert(key.into(), Value::String(id.into()));
        }
    }
    let compiler = &details["compiler_details"];
    for key in TEXT_KEYS {
        if let Some(text) = compiler[key].as_str().filter(|t| !t.is_empty()) {
            out.insert(key.into(), Value::String(text.into()));
        }
    }
    for key in MSAT_KEYS {
        if let Some(amount) = compiler.get(key).filter(|v| v.is_i64() || v.is_u64()) {
            out.insert(key.into(), amount.clone());
        }
    }
    Some(Value::Object(out))
}

/// The first refused compilation among `issue_ids`, in the order given, from
/// a quantity issue list. A quarantine names its issues by id; this is how a
/// reader finds why the one that holds it failed.
pub fn for_issue_ids<'a>(
    issues: impl IntoIterator<Item = &'a Value>,
    issue_ids: &[&str],
) -> Option<Value> {
    let by_id: std::collections::HashMap<&str, &Value> = issues
        .into_iter()
        .filter_map(|issue| Some((issue["issue_id"].as_str()?, issue)))
        .collect();
    issue_ids
        .iter()
        .filter_map(|id| by_id.get(id))
        .find_map(|issue| summary(issue))
}

/// The issue ids a quarantine's detail names: its blocking `issue_id` first,
/// then the rest of `issue_ids`.
pub fn quarantine_issue_ids(detail: &Value) -> Vec<&str> {
    let mut ids: Vec<&str> = detail["issue_id"].as_str().into_iter().collect();
    for id in detail["issue_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fee_issue() -> Value {
        json!({
            "issue_id": "i-fee",
            "issue_type": "component_claim_compile_failed",
            "reason": "custody_component_claim_compile",
            "details": {
                "component_id": "c-1",
                "message": "component fee allocation does not match the observed fee",
                "compiler_details": {
                    "component_id": "c-1",
                    "transaction_id": "out",
                    "claimed_fee_msat": 359_000,
                    "observed_fee_msat": 0,
                    "descriptor": "wpkh(xpub...)",
                    "pending_allocation_ids": ["a"],
                }
            }
        })
    }

    #[test]
    fn names_the_rule_ids_and_amounts_and_nothing_unlisted() {
        assert_eq!(
            summary(&fee_issue()).unwrap(),
            json!({
                "message": "component fee allocation does not match the observed fee",
                "code": "custody_component_claim_compile",
                "component_id": "c-1",
                "transaction_id": "out",
                "claimed_fee_msat": 359_000,
                "observed_fee_msat": 0,
            })
        );
    }

    #[test]
    fn other_issues_and_unsafe_values_are_left_out() {
        assert_eq!(
            summary(&json!({"reason": "custody_gap_review_required", "details": {"gap_id": "g"}})),
            None
        );
        let mut issue = fee_issue();
        issue["details"]["message"] = json!("x".repeat(500));
        issue["details"]["compiler_details"]["claimed_fee_msat"] = json!("359000");
        let out = summary(&issue).unwrap();
        assert_eq!(out["message"].as_str().unwrap().len(), MAX_MESSAGE_CHARS);
        assert!(out.get("claimed_fee_msat").is_none());
    }

    #[test]
    fn a_quarantine_finds_its_failed_issue_by_id() {
        let other =
            json!({"issue_id": "i-gap", "reason": "custody_gap_review_required", "details": {}});
        let detail = json!({"issue_id": "i-gap", "issue_ids": ["i-fee", "i-gap"]});
        let ids = quarantine_issue_ids(&detail);
        assert_eq!(ids, ["i-gap", "i-fee"]);
        let found = for_issue_ids([&other, &fee_issue()], &ids).unwrap();
        assert_eq!(found["claimed_fee_msat"], 359_000);
        assert_eq!(for_issue_ids([&other], &ids), None);
    }
}
