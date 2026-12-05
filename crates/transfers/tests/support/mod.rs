//! Shared helpers for the tests that replay frozen Python fixtures.
use kassiber_store::rusqlite::Connection;

/// `profiles.disposal_order` is newer than the frozen Python fixtures, which
/// insert and compare whole profile rows. Replay a fixture that predates it
/// in its original schema: drop the column when the fixture text never names
/// it and its positional profile rows, if any, have fewer values than the
/// table has columns. A fixture regenerated with the column keeps it.
pub fn replay_profile_columns(c: &Connection, fixture: &str) {
    let columns = c
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('profiles')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap() as usize;
    let present: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('profiles') WHERE name='disposal_order')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let predates = !fixture.contains("disposal_order")
        && positional_profile_values(fixture).is_none_or(|values| values < columns);
    if present && predates {
        c.execute_batch("ALTER TABLE profiles DROP COLUMN disposal_order")
            .unwrap();
    }
}

/// The value count of the fixture's first `INSERT INTO "profiles" VALUES(…)`,
/// read from the raw (JSON-escaped) fixture text.
fn positional_profile_values(fixture: &str) -> Option<usize> {
    let marker = r#"INSERT INTO \"profiles\" VALUES("#;
    let start = fixture.find(marker)? + marker.len();
    let (mut values, mut quoted) = (1, false);
    for ch in fixture[start..].chars() {
        match ch {
            '\'' => quoted = !quoted,
            ',' if !quoted => values += 1,
            ')' if !quoted => return Some(values),
            _ => {}
        }
    }
    None
}
