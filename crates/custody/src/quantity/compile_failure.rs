//! Why an authored component or a gap hold failed to compile, as readers may
//! see it.
//!
//! A refused compilation becomes one quantity issue (`issue_type`
//! `component_claim_compile_failed`, `custody_component_evidence_drift` or
//! `custody_gap_hold_compile_failed`) whose `details` carry the compiler's
//! message and the ids and msat amounts it compared (`compiler_details`). The
//! quarantine it holds names only the issue, so the held rows read
//! `custody_component_claim_compile` and nothing else.
//!
//! [`summary`] is the one projection of such an issue for readers (the
//! quarantine reader, component plans, the desktop, the assistant). It is a
//! strict allowlist:
//! - only the three compile-failure issue types qualify; an ordinary event or
//!   interpreter error never reads as a compile failure;
//! - the message is never copied as text: it is matched against the compiler's
//!   fixed rule texts ([`RULES`]) and reported as a stable `rule` code with
//!   that fixed text. A message the table does not know (for example one that
//!   interpolates an operand) reads as `rule: "unlisted"` without text;
//! - ids are bounded, enumerations are checked, amounts are exact integers,
//!   and a stranded route reports its total without the custody locations it
//!   is keyed by.
//!
//! A detail a later compiler rule adds reaches no reader until it is reviewed
//! here. Nothing here grants authority; the stored projection does not change.
use serde_json::{Map, Value};
use std::collections::HashMap;

/// The quantity issue types that record a refused compilation.
pub const ISSUE_TYPES: [&str; 3] = [
    "component_claim_compile_failed",
    "custody_component_evidence_drift",
    "custody_gap_hold_compile_failed",
];

/// The compiler's fixed rule texts and the stable code each reads as. Several
/// texts of one rule share a code.
pub const RULES: &[(&str, &str)] = &[
    ("component_id_required", "component id is required"),
    (
        "component_not_effective",
        "only an effective active component can emit quantity claims",
    ),
    (
        "component_not_effective",
        "authored active component is not locally effective",
    ),
    (
        "evidence_drift",
        "component activation quantity or identity no longer matches current observations",
    ),
    (
        "explicit_allocations_required",
        "N:M custody components require explicit source-to-sink allocations",
    ),
    (
        "explicit_allocations_required",
        "multi-leg conversion components require explicit source-to-sink allocations",
    ),
    (
        "explicit_allocations_required",
        "suspense components require explicit allocations",
    ),
    (
        "allocation_endpoints_invalid",
        "component allocation endpoints are invalid",
    ),
    (
        "observation_unavailable",
        "component allocation references an unavailable observation",
    ),
    (
        "source_principal_exceeded",
        "component claims exceed observed source principal",
    ),
    (
        "target_principal_exceeded",
        "component claims exceed observed target principal",
    ),
    (
        "source_principal_unclaimed",
        "component did not claim the complete observed source principal",
    ),
    (
        "fee_mismatch",
        "component fee allocation does not match the observed fee",
    ),
    (
        "sink_role_unsupported",
        "component sink role cannot emit a quantity claim",
    ),
    (
        "fee_not_conserved",
        "fee allocation must conserve its source quantity",
    ),
    (
        "source_not_observed",
        "flattened component source is not observed",
    ),
    (
        "target_not_observed",
        "flattened component target is not observed",
    ),
    (
        "allocation_not_conserved",
        "quantity claim allocation does not conserve exact msat",
    ),
    (
        "allocation_not_conserved",
        "source and target quantity slices must conserve exact msat",
    ),
    (
        "source_not_outbound",
        "quantity claim source observation is not outbound",
    ),
    (
        "target_not_inbound",
        "quantity claim target observation is not inbound",
    ),
    (
        "route_unterminated",
        "transaction-less component route ends without an observed or classified sink",
    ),
    (
        "route_ambiguous",
        "transaction-less component route is incomplete or ambiguous",
    ),
    (
        "conversion_source_unobserved",
        "transaction-less conversion sources cannot emit tax claims",
    ),
    (
        "route_location_missing",
        "transaction-less route leg needs a custody location",
    ),
    (
        "quantity_slice_invalid",
        "quantity slices require an observation hash",
    ),
    (
        "quantity_slice_invalid",
        "quantity slices require a non-empty half-open msat range",
    ),
    (
        "retained_custody_invalid",
        "retained_custody requires a targetless reviewed component claim",
    ),
    (
        "gap_hold_invalid",
        "candidate asset does not match every observation",
    ),
    (
        "gap_hold_invalid",
        "candidate boundary contains duplicate canonical quantity hashes",
    ),
    (
        "gap_hold_invalid",
        "candidate identity does not match its boundary transactions",
    ),
    (
        "gap_hold_invalid",
        "candidate observation has the wrong direction",
    ),
    (
        "gap_hold_invalid",
        "candidate observations cross chain or network scope",
    ),
    (
        "gap_hold_invalid",
        "candidate profile scope does not match every observation",
    ),
    (
        "gap_hold_invalid",
        "candidate profile scope must be non-empty",
    ),
    (
        "gap_hold_invalid",
        "candidate quantities do not match canonical observations",
    ),
    (
        "gap_hold_invalid",
        "candidate references a missing canonical observation",
    ),
    (
        "gap_hold_invalid",
        "candidate references an invalid canonical observation",
    ),
    (
        "gap_hold_invalid",
        "candidate source and return observations must be disjoint",
    ),
    (
        "gap_hold_invalid",
        "candidate transaction ids must be non-empty and canonically ordered",
    ),
    (
        "gap_hold_invalid",
        "candidate transaction ids must be unique",
    ),
    (
        "gap_hold_invalid",
        "candidate wallet scope does not match canonical observations",
    ),
    (
        "gap_hold_invalid",
        "custody gap ids require profile, asset, source, and return ids",
    ),
    (
        "gap_hold_invalid",
        "observation mapping key does not match transaction identity",
    ),
];

/// The code a message the table does not know reads as.
pub const UNLISTED_RULE: &str = "unlisted";

/// The longest id a reader receives.
const MAX_ID_CHARS: usize = 128;

/// Identifiers the compiler names in its details.
const ID_KEYS: [&str; 6] = [
    "transaction_id",
    "allocation_id",
    "source_leg_id",
    "sink_leg_id",
    "leg_id",
    "payout_id",
];

/// Enumerations the compiler names, with the values a reader may receive.
const ENUM_KEYS: [(&str, &[&str]); 4] = [
    (
        "role",
        &[
            "source",
            "destination",
            "fee",
            "retained",
            "external",
            "unresolved",
            "suspense",
        ],
    ),
    ("drift_kind", &["evidence_quantity_changed_or_missing"]),
    (
        "effective_state",
        &[
            "draft",
            "active",
            "superseded",
            "invalid",
            "conflicting",
            "ineffective",
        ],
    ),
    (
        "evidence_status",
        &[
            "matched",
            "not_required_until_activation",
            "unverified",
            "corroborated",
            "missing",
            "incomplete",
            "conflicted",
            "mismatched",
        ],
    ),
];

/// Exact msat amounts the compiler compared.
const MSAT_KEYS: [&str; 4] = [
    "claimed_msat",
    "principal_msat",
    "claimed_fee_msat",
    "observed_fee_msat",
];

/// The stable code of a compiler message, or [`UNLISTED_RULE`].
pub fn rule(message: &str) -> &'static str {
    RULES
        .iter()
        .find(|(_, text)| *text == message)
        .map_or(UNLISTED_RULE, |(code, _)| code)
}

fn exact(value: &Value) -> Option<&Value> {
    (value.is_i64() || value.is_u64()).then_some(value)
}

/// The reader projection of one quantity issue, or `None` when the issue is
/// not a refused compilation.
pub fn summary(issue: &Value) -> Option<Value> {
    if !ISSUE_TYPES.contains(&issue["issue_type"].as_str()?) {
        return None;
    }
    let details = &issue["details"];
    let message = details["message"].as_str()?;
    let mut out = Map::new();
    let code = rule(message);
    out.insert("rule".into(), Value::String(code.into()));
    if code != UNLISTED_RULE {
        // The table's own text, never the stored one.
        let fixed = RULES.iter().find(|(_, text)| *text == message)?.1;
        out.insert("message".into(), Value::String(fixed.into()));
    }
    if let Some(reason) = issue["reason"]
        .as_str()
        .filter(|r| r.starts_with("custody_"))
    {
        out.insert("code".into(), Value::String(reason.into()));
    }
    if let Some(asset) = issue["asset"]
        .as_str()
        .filter(|a| !a.is_empty() && a.len() <= 16 && a.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        out.insert("asset".into(), Value::String(asset.into()));
    }
    let id = |value: &Value| {
        value
            .as_str()
            .filter(|id| !id.is_empty() && id.chars().count() <= MAX_ID_CHARS)
            .map(|id| Value::String(id.into()))
    };
    for key in ["component_id", "gap_id"] {
        if let Some(value) = id(&details[key]) {
            out.insert(key.into(), value);
        }
    }
    let compiler = &details["compiler_details"];
    for key in ID_KEYS {
        if let Some(value) = id(&compiler[key]) {
            out.insert(key.into(), value);
        }
    }
    for (key, allowed) in ENUM_KEYS {
        if let Some(value) = compiler[key].as_str().filter(|v| allowed.contains(v)) {
            out.insert(key.into(), Value::String(value.into()));
        }
    }
    for key in MSAT_KEYS {
        if let Some(amount) = exact(&compiler[key]) {
            out.insert(key.into(), amount.clone());
        }
    }
    // A stranded route is keyed by custody location; readers get the total.
    let stranded = &compiler["stranded_msat"];
    if let Some(amount) = exact(stranded) {
        out.insert("stranded_msat".into(), amount.clone());
    } else if let Some(pools) = stranded.as_object() {
        let total = pools
            .values()
            .map(|v| v.as_u64())
            .try_fold(0u64, |sum, v| sum.checked_add(v?));
        if let Some(total) = total {
            out.insert("stranded_msat".into(), Value::from(total));
        }
    }
    Some(Value::Object(out))
}

/// The refused compilations of one quantity issue list, by issue id, built
/// once per read.
#[derive(Default)]
pub struct Index {
    by_id: HashMap<String, Value>,
}

impl Index {
    pub fn new<'a>(issues: impl IntoIterator<Item = &'a Value>) -> Self {
        let by_id = issues
            .into_iter()
            .filter_map(|issue| Some((issue["issue_id"].as_str()?.to_owned(), summary(issue)?)))
            .collect();
        Index { by_id }
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// The first refused compilation a quarantine's detail names: its
    /// blocking `issue_id` first, then the rest of `issue_ids`.
    pub fn for_quarantine(&self, detail: &Value) -> Option<&Value> {
        if self.by_id.is_empty() {
            return None;
        }
        std::iter::once(&detail["issue_id"])
            .chain(detail["issue_ids"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .find_map(|id| self.by_id.get(id))
    }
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
            "asset": "BTC",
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
                "rule": "fee_mismatch",
                "message": "component fee allocation does not match the observed fee",
                "code": "custody_component_claim_compile",
                "asset": "BTC",
                "component_id": "c-1",
                "transaction_id": "out",
                "claimed_fee_msat": 359_000,
                "observed_fee_msat": 0,
            })
        );
    }

    #[test]
    fn other_issues_and_unsafe_values_are_left_out() {
        // Not a compile failure, though it carries a message.
        let mut event = fee_issue();
        event["issue_type"] = json!("custody_interpreter_blocked");
        assert_eq!(summary(&event), None);
        assert_eq!(
            summary(&json!({"issue_type": "component_claim_compile_failed",
                "reason": "custody_gap_review_required", "details": {"gap_id": "g"}})),
            None
        );
        // A message that interpolates an operand is never copied.
        let mut issue = fee_issue();
        issue["details"]["message"] =
            json!("invalid literal for int() with base 10: 'MARKER-not-a-number'");
        issue["details"]["compiler_details"]["claimed_fee_msat"] = json!("359000");
        issue["details"]["compiler_details"]["role"] = json!("MARKER role");
        issue["details"]["compiler_details"]["transaction_id"] = json!("x".repeat(500));
        let out = summary(&issue).unwrap();
        assert_eq!(out["rule"], UNLISTED_RULE);
        assert!(!out.to_string().contains("MARKER"), "{out}");
        assert!(out.get("message").is_none());
        assert!(out.get("claimed_fee_msat").is_none());
        assert!(out.get("role").is_none());
        assert!(out.get("transaction_id").is_none());
    }

    #[test]
    fn a_stranded_route_reports_its_total_without_locations() {
        let issue = json!({
            "issue_id": "i-route",
            "issue_type": "component_claim_compile_failed",
            "reason": "custody_component_claim_compile",
            "details": {"component_id": "c-2",
                "message": "transaction-less component route ends without an observed or classified sink",
                "compiler_details": {"component_id": "c-2",
                    "stranded_msat": {"wallet|untracked-cold-storage": 1_000, "wallet|other": 234}}}
        });
        let out = summary(&issue).unwrap();
        assert_eq!(out["rule"], "route_unterminated");
        assert_eq!(out["stranded_msat"], 1_234);
        assert!(!out.to_string().contains("untracked-cold-storage"), "{out}");
        let missing = json!({
            "issue_id": "i-leg",
            "issue_type": "component_claim_compile_failed",
            "reason": "custody_component_claim_compile",
            "details": {"component_id": "c-3",
                "message": "transaction-less route leg needs a custody location",
                "compiler_details": {"leg_id": "leg-7"}}
        });
        assert_eq!(summary(&missing).unwrap()["leg_id"], "leg-7");
    }

    #[test]
    fn every_rule_text_has_a_code() {
        for (code, text) in RULES {
            assert_eq!(rule(text), *code, "{text}");
            assert_ne!(*code, UNLISTED_RULE);
        }
    }

    /// Every fixed message the compiler and the gap-hold validator raise has
    /// a rule code, so no refusal reads as `unlisted` by oversight.
    #[test]
    fn every_compiler_rule_text_is_listed() {
        let literals = |source: &str, call: &str| -> Vec<String> {
            source
                .match_indices(call)
                .filter_map(|(at, _)| {
                    let rest = source[at + call.len()..].trim_start();
                    let rest = rest.strip_prefix('"')?;
                    Some(rest[..rest.find('"')?].to_owned())
                })
                .collect()
        };
        let mut texts = literals(include_str!("reviewed.rs"), "error(");
        texts.extend(literals(include_str!("holds.rs"), "err("));
        assert!(texts.len() > 30, "{texts:?}");
        // The gap holds turn a division by zero into an error, not an issue.
        for text in texts.iter().filter(|t| *t != "division by zero") {
            assert_ne!(rule(text), UNLISTED_RULE, "{text}");
        }
    }

    #[test]
    fn a_quarantine_finds_its_failed_issue_by_id() {
        let other =
            json!({"issue_id": "i-gap", "reason": "custody_gap_review_required", "details": {}});
        let index = Index::new([&other, &fee_issue()]);
        let detail = json!({"issue_id": "i-gap", "issue_ids": ["i-fee", "i-gap"]});
        assert_eq!(
            index.for_quarantine(&detail).unwrap()["claimed_fee_msat"],
            359_000
        );
        assert_eq!(Index::new([&other]).for_quarantine(&detail), None);
        assert_eq!(index.for_quarantine(&json!({})), None);
    }
}
