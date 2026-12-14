/// Advance only the writer stamp in SQL that seeds current journals in
/// pre-rate-age recordings. Keep stale stamps and expected results intact.
pub fn current_sql(fixture: &str) -> String {
    fixture.replace(
        "UPDATE profiles SET journal_semantics_version=10 WHERE",
        "UPDATE profiles SET journal_semantics_version=11 WHERE",
    )
}
