//! The assistant's projection of `ui.journals.quarantine_explain`
//! (docs/reference/ai.md#explaining-a-quarantined-row).

use kassiber_ai::projections::quarantine_explain_for_ai;
use kassiber_ai::redact::redact_ai_tool_result;
use kassiber_envelope::get;
use kassiber_pyjson::Value;

fn payload() -> Value {
    kassiber_pytext::loads(
        r#"{"custody": {
            "components": [{"component_id": "cmp-1", "allocations": [{"source_amount_msat": 5}],
                            "allocation_count": 1, "allocations_omitted": 0}],
            "issues": [
              {"issue_type": "custody_gap_review_hold", "state": "custody_suspense", "amount_msat": 9,
               "transaction_ids": ["src", "ret"], "transaction_ids_omitted": 2,
               "details": {"gap_id": "cg_1", "held_transaction_ids": ["src", "ret"], "residual_msat": 3}},
              {"issue_type": "unresolved_quantity", "state": "custody_suspense", "amount_msat": 4,
               "details": {"selected_claim_id": null}}]}}"#,
    )
    .unwrap()
}

fn text(value: &Value) -> String {
    kassiber_pyjson::dumps(value, &kassiber_pyjson::Options::new().compact()).unwrap()
}

#[test]
fn a_restricted_provider_gets_no_custody_gap_links() {
    let restricted = quarantine_explain_for_ai(payload(), false);
    let shown = text(&restricted);
    assert!(
        !shown.contains("held_transaction_ids")
            && !shown.contains("\"src\"")
            && !shown.contains("\"ret\"")
            && !shown.contains("transaction_ids_omitted"),
        "{shown}"
    );
    assert!(
        shown.contains("details_withheld") && shown.contains("selected_claim_id"),
        "{shown}"
    );
    let full = text(&quarantine_explain_for_ai(payload(), true));
    assert!(
        full.contains("held_transaction_ids") && full.contains("\"ret\""),
        "{full}"
    );
}

#[test]
fn allocation_lists_survive_the_result_redaction() {
    let redacted = redact_ai_tool_result(&payload());
    let components = get(get(&redacted, "custody").unwrap(), "components").unwrap();
    assert!(
        text(components).contains("\"source_amount_msat\":5"),
        "{}",
        text(components)
    );
}
