//! What the book keeps of a matching: the plan per header row, and on every
//! booked row the mark of the file row it came from.
use super::*;

/// The settings key of a book's remembered matchings
/// (docs/reference/database-compatibility.md).
pub fn settings_key(profile_id: &str) -> String {
    format!("import.table_match.profile.{profile_id}")
}
/// Matchings remembered per book; the oldest goes first.
const REMEMBERED: usize = 64;

/// What the book knows before a file is read: its currency and its
/// remembered matchings. Empty without a book.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    profile: Option<String>,
    pub(super) currency: Option<String>,
    layouts: Vec<(String, Json)>,
}
impl Memory {
    pub fn of(conn: &Connection, profile_id: &str) -> Result<Self, AppError> {
        let currency: String = conn
            .query_row(
                "SELECT fiat_currency FROM profiles WHERE id=?",
                [profile_id],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        Ok(Self {
            profile: Some(profile_id.to_owned()),
            currency: Some(currency.to_uppercase()),
            layouts: layouts(conn, profile_id)?,
        })
    }
    pub(in crate::file_import) fn plan(&self, key: &Option<String>) -> Option<Plan> {
        let key = key.as_ref()?;
        let (_, plan) = self.layouts.iter().find(|(known, _)| known == key)?;
        // A plan a newer build wrote in another shape is suggested anew.
        Plan::parse(plan).ok()
    }
}

/// The normalized names of a header row, in order, as one digest.
pub(in crate::file_import) fn key(header: &[String]) -> Option<String> {
    let mut names: Vec<String> = header.iter().map(|name| ledger::key(name)).collect();
    while names.last().is_some_and(String::is_empty) {
        names.pop();
    }
    (!names.is_empty()).then(|| sha256_hex(json!(names).to_string().as_bytes()))
}

fn layouts(conn: &Connection, profile_id: &str) -> Result<Vec<(String, Json)>, AppError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key=?",
            [settings_key(profile_id)],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    let stored: Json = stored
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    Ok(stored
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["header"].as_str()?.to_owned(), entry["plan"].clone())))
        .collect())
}

/// Keeps the matching of a finished import: column positions and row labels,
/// never a row. The caller's write transaction holds it.
pub(in crate::file_import) fn remember(
    conn: &Connection,
    profile_id: &str,
    settled: &Settled,
) -> Result<(), AppError> {
    let Some(key) = &settled.key else {
        return Ok(());
    };
    let mut layouts = layouts(conn, profile_id)?;
    if layouts.last() == Some(&(key.clone(), settled.plan.clone())) {
        return Ok(());
    }
    layouts.retain(|(known, _)| known != key);
    layouts.push((key.clone(), settled.plan.clone()));
    let excess = layouts.len().saturating_sub(REMEMBERED);
    let stored: Json = layouts
        .drain(excess..)
        .map(|(header, plan)| json!({"header": header, "plan": plan}))
        .collect();
    conn.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
        params![settings_key(profile_id), config::stored_json(&stored)],
    )
    .map_err(database_error)?;
    Ok(())
}

/// The key a booked row's raw record names its file row under: a digest of
/// the normalized header and the row's cells. The same row read another way
/// (sats for BTC, another date order) has another fingerprint but keeps this
/// mark, so it is treated as a changed row (`changed::conflicts`).
pub(in crate::file_import) const SOURCE_ROW: &str = "_kassiber_file_row";

pub(in crate::file_import) fn source_row(header: Option<&str>, cells: &[String]) -> String {
    let end = cells
        .iter()
        .rposition(|c| !c.is_empty())
        .map_or(0, |i| i + 1);
    let mut digest = sha256_hex(json!([header, &cells[..end]]).to_string().as_bytes());
    // Short enough that no reader takes it for a transaction id.
    digest.truncate(32);
    digest
}
/// The mark of an incoming record.
pub(in crate::file_import) fn source_key(record: &Fields) -> Option<String> {
    let raw = string(record, "raw_json");
    if !raw.contains(SOURCE_ROW) {
        return None;
    }
    let raw: Json = serde_json::from_str(&raw).ok()?;
    raw[SOURCE_ROW].as_str().map(str::to_owned)
}
/// The wallet's stored rows by the file row they came from.
pub(in crate::file_import) fn same_source_rows(
    conn: &Connection,
    wallet: &str,
) -> Result<HashMap<String, Vec<String>>, AppError> {
    let mut statement = conn
        .prepare(
            "SELECT id, raw_json FROM transactions
             WHERE wallet_id=?1 AND instr(raw_json,?2)>0 ORDER BY created_at,id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![wallet, SOURCE_ROW], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(database_error)?;
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let (id, raw) = row.map_err(database_error)?;
        let raw: Json = serde_json::from_str(&raw).unwrap_or_default();
        if let Some(mark) = raw[SOURCE_ROW].as_str() {
            found.entry(mark.to_owned()).or_default().push(id);
        }
    }
    Ok(found)
}
