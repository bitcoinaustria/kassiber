//! Single-use arguments held by one chat worker. Resolving a reference
//! restores input for the ordinary preview, consent and write checks.
use crate::pyval::{field, text};
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pyjson::Value;
use std::collections::{hash_map::RandomState, BTreeMap};
use std::hash::BuildHasher;

pub(super) const REVIEW_PLAN: &str = "ui.review.plan";
pub(super) const REVIEW_APPLY: &str = "ui.review.apply";

// Called only after redeeming a single-use reference for this answer.
pub(super) fn routine_review(args: &Value) -> bool {
    matches!(get(field(args, "artifact"), "operations"), Some(Value::List(ops))
        if !ops.is_empty() && ops.iter().all(|op| matches!(get(op,"type"),Some(Value::Str(t)) if t.is("price_override") || t.is("kind_override"))))
}

#[test]
fn only_price_and_kind_batches_qualify_for_auto() {
    let qualifies = |ops: &str| {
        routine_review(
            &kassiber_pytext::loads(&format!(r#"{{"artifact":{{"operations":{ops}}}}}"#)).unwrap(),
        )
    };
    assert!(qualifies(r#"[{"type":"price_override"}]"#));
    assert!(!qualifies("[]"));
    assert!(!qualifies(
        r#"[{"type":"price_override"},{"type":"exclude"}]"#
    ));
    assert!(qualifies(
        r#"[{"type":"kind_override"},{"type":"price_override"}]"#
    ));
}

type Prepared = BTreeMap<String, (i64, Value)>;

#[derive(Default)]
pub(super) struct Plans {
    names: RandomState,
    issued: u64,
    imports: Prepared,
    reviews: Prepared,
}

impl Plans {
    pub(super) fn save_import(&mut self, round: i64, args: Value) -> String {
        self.issued += 1;
        let tag = self.names.hash_one(super::attachment::APPLY) as u32;
        let id = format!("import-{tag:08x}-{}", self.issued);
        self.imports.insert(id.clone(), (round, args));
        id
    }

    fn save_review(&mut self, round: i64, args: Value) -> String {
        self.issued += 1;
        let tag = self.names.hash_one(REVIEW_APPLY);
        // Fixed-width increasing keys let us evict the oldest large report.
        let id = format!("review-{tag:016x}-{:020}", self.issued);
        if self.reviews.len() >= 4 {
            self.reviews.pop_first();
        }
        self.reviews.insert(id.clone(), (round, args));
        id
    }

    pub(super) fn take(
        &mut self,
        apply: &str,
        round: i64,
        args: &Value,
    ) -> Result<Value, AppError> {
        let stale = || {
            AppError::new("stale_plan",
            "Pass only the unused apply_with object from the matching plan in this answer. Plan again if it expired.")
        };
        if !matches!(args, Value::Dict(fields) if fields.len() == 1) {
            return Err(stale());
        }
        let reference = text(field(args, "plan_ref")).ok_or_else(stale)?;
        let plans = match apply {
            REVIEW_APPLY => &mut self.reviews,
            super::attachment::APPLY => &mut self.imports,
            _ => return Err(stale()),
        };
        let (created, _) = plans.get(&reference).ok_or_else(stale)?;
        if *created >= round {
            return Err(stale());
        }
        plans
            .remove(&reference)
            .map(|(_, args)| args)
            .ok_or_else(stale)
    }

    pub fn project_review(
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
        let reference = self.save_review(
            round,
            dict([
                ("artifact", artifact.clone()),
                ("idempotency_key", s(format!("chat-{digest}"))),
            ]),
        );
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
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_eviction_cannot_consume_an_import_or_reuse_a_reference() {
        let mut plans = Plans::default();
        let import = super::super::attachment::APPLY;
        let args = |id| dict([("plan_ref", s(id))]);
        let file = args(plans.save_import(1, s("file")));
        let oldest = args(plans.save_review(1, s("old")));
        for _ in 0..4 {
            plans.save_review(1, s("new"));
        }
        assert!(plans.take(REVIEW_APPLY, 2, &oldest).is_err());
        assert!(plans.take(REVIEW_APPLY, 2, &file).is_err());
        assert_eq!(plans.take(import, 2, &file).unwrap(), s("file"));
    }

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
            .project_review(1, &result, &mut result.clone(), false)
            .unwrap();
        assert!(!receipt.contains("private"));
        let reference = plans.reviews.keys().next().unwrap();
        assert!(receipt.contains(reference));
        let args = dict([("plan_ref", s(reference.as_str()))]);
        assert!(plans
            .take(super::super::attachment::APPLY, 2, &args)
            .is_err());
        assert!(plans.take(REVIEW_APPLY, 1, &args).is_err());
        assert!(Plans::default().take(REVIEW_APPLY, 2, &args).is_err());
        assert_eq!(
            field(&plans.take(REVIEW_APPLY, 2, &args).unwrap(), "artifact"),
            &artifact
        );
        assert!(plans.take(REVIEW_APPLY, 2, &args).is_err());
    }
}
