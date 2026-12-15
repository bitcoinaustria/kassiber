//! The frozen transfer scenarios seed current journals through either a
//! whole profile insert or a stamp update. Advance the matching fields of
//! expected profile rows too. Leave stale writers and audit records intact.
pub fn fixture(raw: &str) -> kassiber_pyjson::Value {
    let current = raw
        .replace(
            "'global',0,0,1,10,'2025-01-01",
            "'global',0,0,1,11,'2025-01-01",
        )
        .replace(
            "UPDATE profiles SET journal_semantics_version=10 WHERE",
            "UPDATE profiles SET journal_semantics_version=11 WHERE",
        )
        .replace(
            "\"journal_semantics_version\": 10,",
            "\"journal_semantics_version\": 11,",
        )
        .replace(
            "\"required_journal_semantics_version\":10,\"journal_semantics_version\":10,",
            "\"required_journal_semantics_version\":11,\"journal_semantics_version\":11,",
        );
    kassiber_pytext::loads(&current).unwrap()
}
