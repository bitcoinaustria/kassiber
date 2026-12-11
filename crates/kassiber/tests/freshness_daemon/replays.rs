//! Parity tests that become replays of their recorded daemon sessions:
//! each named parameter's sessions, as the pytest test drove them.

use crate::replay;

// tests/test_rust_freshness_product.py
pub fn test_product_selection_refuses_whole_invocation_without_effects() {
    replay(
        "product",
        "test_product_selection_refuses_whole_invocation_without_effects",
        &["missing-id-ui.freshness.run", "unported-ui.freshness.run"],
    );
}

// tests/test_rust_freshness_journals.py
pub fn test_journal_job_pairing_and_caller_authority() {
    replay(
        "journals",
        "test_journal_job_pairing_and_caller_authority",
        &["False-exact", "True-exact"],
    );
}

pub fn test_journal_refusal_census_and_hybrid_only_replay() {
    // An armed failure after the first committed build: the refusal is
    // stored, and the committed journals stay.
    replay(
        "journals",
        "test_journal_refusal_census_and_hybrid_only_replay",
        &["after-first-commit-True"],
    );
}
