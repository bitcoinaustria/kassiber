//! A model can choose a prepared import. It never has to transcribe hashes,
//! retype a column map or reproduce a user's fee choice to perform the write.
//! The reference only identifies arguments. Consent and the domain's file,
//! plan and input-version checks still run with those exact arguments.
use super::plans::Plans;
use crate::pyval::{field, int, pop, text};
use kassiber_envelope::{dict, get, s, set};
use kassiber_pyjson::Value;

pub(super) const PLAN: &str = "ui.wallets.import_attachment.plan";
pub(super) const APPLY: &str = "ui.wallets.import_attachment.apply";

/// These choices can change the accounting even when every row parses.
/// Inspect the original request restored from the plan, never the model's
/// approval-time reference or a provider projection of the plan.
pub(super) fn interprets_file(args: &Value) -> bool {
    matches!(get(args, "column_map"), Some(Value::Dict(_)))
        || matches!(get(args, "amount_includes_fee"), Some(Value::Bool(_)))
        || get(args, "transfers_only_confirmed") == Some(&Value::Bool(true))
        || matches!(get(args, "non_entry_rows"), Some(Value::Str(_)))
        || ["sheet", "columns_row", "last_row"]
            .iter()
            .any(|k| get(args, k).is_some_and(|v| !matches!(v, Value::Null)))
}

pub(super) fn is_reference(value: &str) -> bool {
    value
        .strip_prefix("import-")
        .and_then(|v| v.split_once('-'))
        .is_some_and(|(tag, index)| {
            tag.len() == 8
                && tag.bytes().all(|b| b.is_ascii_hexdigit())
                && index.parse::<u64>().is_ok_and(|n| n > 0)
        })
}

impl Plans {
    /// Only modify the model copy. Local receipts keep the original plan.
    pub fn project_import(&mut self, name: &str, round: i64, args: &Value, result: &mut Value) {
        if !matches!(name, PLAN | APPLY) || get(result, "ok") != Some(&Value::Bool(true)) {
            return;
        }
        let mut envelope = pop(result, "envelope");
        let mut data = pop(&mut envelope, "data");
        pop(&mut data, "plan_digest");
        if let Some(attachment) = get(&data, "attachment") {
            let mut shown = attachment.clone();
            pop(&mut shown, "content_sha256");
            set(&mut data, "attachment", shown);
        }
        let binding = pop(&mut data, "apply_with");
        if name == PLAN && get(&data, "ready") == Some(&Value::Bool(true)) {
            if let Some(reference) = self.prepare(round, args, &binding) {
                set(&mut data, "apply_with", dict([("plan_ref", s(reference))]));
            } else {
                set(&mut data, "ready", Value::Bool(false));
            }
        }
        set(&mut envelope, "data", data);
        set(result, "envelope", envelope);
    }

    fn prepare(&mut self, round: i64, args: &Value, binding: &Value) -> Option<String> {
        let mut original = args.clone();
        for key in ["plan_digest", "expected_content_sha256"] {
            let hash = text(field(binding, key))?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            set(&mut original, key, s(hash));
        }
        let version = int(field(binding, "expected_input_version")).filter(|n| *n >= 0)?;
        set(
            &mut original,
            "expected_input_version",
            Value::from(version),
        );
        Some(self.save_import(round, original))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> (Value, Value) {
        let binding = dict([
            ("plan_digest", s("a".repeat(64))),
            ("expected_content_sha256", s("b".repeat(64))),
            ("expected_input_version", Value::from(47)),
        ]);
        let data = dict([
            ("ready", Value::Bool(true)),
            ("plan_digest", s("a".repeat(64))),
            ("attachment", dict([("content_sha256", s("b".repeat(64)))])),
            ("apply_with", binding.clone()),
        ]);
        (
            dict([
                ("ok", Value::Bool(true)),
                ("envelope", kassiber_envelope::success(PLAN, data)),
            ]),
            binding,
        )
    }

    #[test]
    fn identifies_custom_import_choices_and_keeps_confirmation_once_only() {
        let state = crate::consent::ConsentState::default();
        assert!(!interprets_file(&dict([
            ("file", s("file-1")),
            ("wallet", s("Summit"))
        ])));
        for choice in [
            dict([("column_map", dict([("amount", s("Qty"))]))]),
            dict([("amount_includes_fee", Value::Bool(false))]),
            dict([("amount_includes_fee", Value::Bool(true))]),
            dict([("transfers_only_confirmed", Value::Bool(true))]),
            dict([("non_entry_rows", s("skip"))]),
            dict([("columns_row", Value::from(2))]),
            dict([("last_row", Value::from(5))]),
            dict([("sheet", Value::from(2))]),
        ] {
            assert!(interprets_file(&choice));
        }
        for mode in ["auto", "full_access"] {
            state.set_permission_mode(mode);
            assert_eq!(
                state.preapproval("ai.confirm_import", true, false),
                (mode == "full_access").then_some("mode_full_access")
            );
            assert!(state.preapproval(APPLY, true, false).is_some());
        }
    }

    #[test]
    fn only_a_ready_plan_in_this_answer_resolves_once_with_the_original_fields() {
        let mut plans = Plans::default();
        let (mut output, binding) = ready();
        let args = dict([
            ("file", s("file-1")),
            ("wallet", s("Summit")),
            ("amount_includes_fee", Value::Bool(false)),
        ]);
        plans.project_import(PLAN, 1, &args, &mut output);
        let copy = crate::executor::model_copy(&output);
        assert!(!copy.contains("sha256") && !copy.contains("plan_digest"));
        let data = field(field(&output, "envelope"), "data");
        let reference = field(data, "apply_with");
        assert!(is_reference(&text(field(reference, "plan_ref")).unwrap()));
        assert!(Plans::default().take(APPLY, 2, reference).is_err());
        assert!(plans.take(APPLY, 1, reference).is_err());
        let mut ambiguous = reference.clone();
        set(&mut ambiguous, "wallet", s("Ridge"));
        assert!(plans.take(APPLY, 2, &ambiguous).is_err());
        let saved = plans.take(APPLY, 2, reference).unwrap();
        for (key, value) in crate::pyval::entries(&args).chain(crate::pyval::entries(&binding)) {
            assert_eq!(field(&saved, &key), value);
        }
        assert!(plans.take(APPLY, 3, reference).is_err());
        plans.project_import(PLAN, 3, &args, &mut output);
        let expired = field(field(&output, "envelope"), "data");
        assert_eq!(get(expired, "ready"), Some(&Value::Bool(false)));
        assert!(get(expired, "apply_with").is_none());
    }

    #[test]
    fn a_blocked_plan_never_gets_a_reference() {
        let (mut output, _) = ready();
        let mut envelope = pop(&mut output, "envelope");
        let mut data = pop(&mut envelope, "data");
        set(&mut data, "ready", Value::Bool(false));
        set(&mut envelope, "data", data);
        set(&mut output, "envelope", envelope);
        let mut plans = Plans::default();
        plans.project_import(PLAN, 0, &dict([("file", s("file-1"))]), &mut output);
        assert_eq!(
            get(field(field(&output, "envelope"), "data"), "ready"),
            Some(&Value::Bool(false))
        );
        assert!(get(field(field(&output, "envelope"), "data"), "apply_with").is_none());
    }
}
