//! The reason a reviewed component failed to compile reaches the assistant
//! intact. Held rows (`ui.journals.quarantine` evidence) and activating
//! component plans (`ui.transfers.components.plan`) carry
//! `compile_failure(s)` as the allowlist in
//! `kassiber_custody::quantity::compile_failure` projects it (review cases and
//! plan effects do not yet, see TODO.md); the tool-result
//! secret floor must not blank its keys, or the assistant is back to guessing
//! which rule failed. The allowlist itself carries no descriptor, xpub or
//! wallet configuration (see its unit tests).

use kassiber_ai::redact::redact_ai_tool_result;

#[test]
fn a_compile_failure_survives_the_tool_result_floor() {
    let failure = r#"{"rule": "fee_mismatch",
        "message": "component fee allocation does not match the observed fee",
        "code": "custody_component_claim_compile", "asset": "BTC", "component_id": "c-1",
        "gap_id": "g-1", "transaction_id": "close", "allocation_id": "a-1",
        "source_leg_id": "l-1", "sink_leg_id": "l-2", "leg_id": "l-3", "role": "fee",
        "drift_kind": "evidence_quantity_changed_or_missing",
        "effective_state": "active", "evidence_status": "matched", "payout_id": "p-1",
        "claimed_msat": 63967000, "principal_msat": 63967000, "claimed_fee_msat": 359000,
        "observed_fee_msat": 0,
        "stranded": [{"asset": "BTC", "unit": "msat", "amount": 1}]}"#;
    let result = kassiber_pytext::loads(&format!(
        r#"{{"evidence": {{"compile_failure": {failure}}}, "compile_failures": [{failure}],
        "compile_check_incomplete": {{"code": "review_transaction_active", "hint": "h"}}}}"#
    ))
    .unwrap();
    assert_eq!(redact_ai_tool_result(&result), result);
}
