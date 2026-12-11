//! Parity tests that become replays of their recorded daemon sessions:
//! each named parameter's sessions, as the pytest test drove them.

use crate::replay;

pub fn test_journal_refusal_census_and_hybrid_only_replay() {
    // An armed failure after the first committed build: the refusal is
    // stored, and the committed journals stay.
    replay(
        "journals",
        "test_journal_refusal_census_and_hybrid_only_replay",
        &["after-first-commit-True"],
    );
}
