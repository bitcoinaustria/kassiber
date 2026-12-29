//! Keep the review engine's exact batch artifact local. Chat only needs a
//! handle to apply it and, for what-if questions, the projected effects.
use crate::pyval::{field, pop, text};
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pyjson::Value;
use std::collections::{hash_map::RandomState, BTreeMap};
use std::hash::BuildHasher;

pub(super) const PLAN: &str = "ui.review.plan";
pub(super) const APPLY: &str = "ui.review.apply";

pub(super) fn schema(definition: &mut Value) {
    if let Some(description) = text(field(definition, "description")) {
        let description = description.trim_end_matches("Returns the exact artifact for consent.");
        set(definition,"description",s(format!("{description}Set include_effects for a what-if preview. For a requested edit, pass only the returned apply_with object to ui_review_apply.")));
    }
    let mut params = field(definition, "parameters").clone();
    let mut properties = pop(&mut params, "properties");
    set(&mut properties, "include_effects", dict([
        ("type",s("boolean")),
        ("description",s("Request the before/after figures and tax delta for a what-if question. Omit for an edit. For a requested edit, pass only the returned apply_with object to ui_review_apply.")),
    ]));
    set(&mut params, "properties", properties);
    set(definition, "parameters", params);
}

#[derive(Default)]
pub(super) struct Plans {
    names: RandomState,
    issued: u64,
    prepared: BTreeMap<String, (i64, Value)>,
}

impl Plans {
    pub fn project(
        &mut self,
        round: i64,
        result: &Value,
        safe: &mut Value,
        effects: bool,
    ) -> Option<String> {
        if get(result, "ok") != Some(&Value::Bool(true)) {
            return None;
        }
        let artifact = get(get(result, "envelope")?, "data")?;
        let digest = text(field(artifact, "digest"))?;
        let Value::List(ops) = get(artifact, "operations")? else {
            return None;
        };
        if !(1..=50).contains(&ops.len()) {
            return None;
        }
        self.issued += 1;
        let reference = format!(
            "review-{:016x}-{:020}",
            self.names.hash_one(PLAN),
            self.issued
        );
        self.prepared.insert(
            reference.clone(),
            (
                round,
                dict([
                    ("artifact", artifact.clone()),
                    ("idempotency_key", s(format!("chat-{digest}"))),
                ]),
            ),
        );
        // Bound memory independently of the size of the local report.
        while self.prepared.len() > 4 {
            let oldest = self.prepared.iter().min_by_key(|(_, (r, _))| *r)?.0.clone();
            self.prepared.remove(&oldest);
        }
        let mut receipt = dict([
            ("ok", Value::Bool(true)),
            ("planned_operations", Value::from(ops.len())),
            ("applied", Value::Bool(false)),
            ("apply_with", dict([("plan_ref", s(reference))])),
        ]);
        if !effects {
            return Some(crate::executor::model_copy(&receipt));
        }
        let visible = field(field(safe, "envelope"), "data");
        for key in ["before", "after", "delta"] {
            set(&mut receipt, key, field(visible, key).clone());
        }
        *safe = receipt;
        None
    }

    pub fn take(&mut self, round: i64, args: &Value) -> Result<Value, AppError> {
        let stale = || {
            AppError::new("stale_plan","Pass only the unused apply_with object from a review plan in this answer. Plan again if it expired.")
        };
        if !matches!(args,Value::Dict(fields) if fields.len()==1) {
            return Err(stale());
        }
        let reference = text(field(args, "plan_ref")).ok_or_else(stale)?;
        if self
            .prepared
            .get(&reference)
            .is_none_or(|(created, _)| *created >= round)
        {
            return Err(stale());
        }
        self.prepared
            .remove(&reference)
            .map(|(_, args)| args)
            .ok_or_else(stale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_artifact_stays_local_and_is_bound_to_one_answer() {
        let artifact = dict([
            ("operations", Value::List(vec![s("private action")])),
            ("digest", s("private digest")),
            ("before", s("private totals")),
        ]);
        let result = dict([
            ("ok", Value::Bool(true)),
            ("envelope", dict([("data", artifact.clone())])),
        ]);
        let mut plans = Plans::default();
        let receipt = plans
            .project(1, &result, &mut result.clone(), false)
            .unwrap();
        assert!(!receipt.contains("private"));
        let reference = plans.prepared.keys().next().unwrap();
        assert!(receipt.contains(reference));
        let args = dict([("plan_ref", s(reference.as_str()))]);
        assert!(plans.take(1, &args).is_err());
        assert!(Plans::default().take(2, &args).is_err());
        assert_eq!(field(&plans.take(2, &args).unwrap(), "artifact"), &artifact);
        assert!(plans.take(2, &args).is_err());
    }
}
