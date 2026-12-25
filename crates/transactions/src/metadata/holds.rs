//! What a row an import held may repeat. Such a row counts nothing. Counting
//! it sets the row it repeats aside in the same edit, and taking that back
//! counts the other one again, so the coins and their cost count once.
use super::*;

/// The tag of a row an import stored for review. It is excluded and in the
/// review queue until the user says whether it counts.
pub const HELD_TAG: &str = "import-review";

type Links = BTreeMap<String, Vec<String>>;

/// The settings key of a book's held rows: each with the counted rows it may
/// repeat (docs/reference/database-compatibility.md).
pub fn settings_key(profile: &str) -> String {
    format!("import.holds.profile.{profile}")
}

fn links(conn: &Connection, profile: &str) -> Result<Links> {
    let row = rows(
        conn,
        "SELECT value FROM settings WHERE key=?",
        [settings_key(profile)],
    )?;
    let Some(row) = row.first() else {
        return Ok(Links::new());
    };
    let unreadable = || AppError::new("internal_error", "The book's held rows are unreadable");
    let Ok(Value::Dict(held)) = kassiber_pytext::loads(text(row, "value")) else {
        return Err(unreadable());
    };
    let mut links = Links::new();
    for (id, repeats) in held {
        let (kassiber_pyjson::Key::Str(id), Value::List(repeats)) = (id, repeats) else {
            return Err(unreadable());
        };
        let repeats = repeats
            .iter()
            .filter_map(string)
            .map(str::to_owned)
            .collect();
        links.insert(id.as_str().ok_or_else(unreadable)?.to_owned(), repeats);
    }
    Ok(links)
}

/// Adds held rows with what they may repeat. The caller holds the write lock.
pub fn remember(conn: &Connection, profile: &str, held: Vec<(String, Vec<String>)>) -> Result<()> {
    if held.is_empty() {
        return Ok(());
    }
    let mut all = links(conn, profile)?;
    all.extend(held);
    let list = |ids: &[String]| Value::List(ids.iter().map(|id| s(id.as_str())).collect());
    let held = dict(all.iter().map(|(id, repeats)| (id.as_str(), list(repeats))));
    let value = dumps(&held, &Options::default())
        .map_err(|_| AppError::new("internal_error", "Invalid transaction ids"))?;
    conn.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
        params![settings_key(profile), value],
    )
    .map_err(error)?;
    Ok(())
}

/// Whether the row waits for the user's answer.
pub(super) fn waits(conn: &Connection, tx: &Value) -> Result<bool> {
    if text(tx, "review_status") != "review" {
        return Ok(false);
    }
    let tags = tags(conn, text(tx, "id"))?;
    Ok(tags.iter().any(|tag| text(tag, "code") == HELD_TAG))
}

/// The reason of the edit that sets a row aside for another. It ties the two
/// together, so only that edit is ever taken back.
fn aside(id: &str) -> String {
    format!("Set aside: transaction {id} counts instead")
}

fn again(id: &str) -> String {
    format!("Counts again: transaction {id} was taken back")
}

/// Takes back what the user answered about held rows, before the import that
/// brought them is undone: the rows wait again, and a row one of them set
/// aside counts again. `kept` are the edits that import made itself. A row
/// with any other edit is left as it is.
pub fn withdraw_answers(
    conn: &Connection,
    profile: &str,
    held: &BTreeSet<i64>,
    kept: &BTreeSet<i64>,
) -> Result<()> {
    let edits = rows(
        conn,
        "SELECT t.rowid AS at,t.id,e.rowid AS edit,f.field,f.before_value FROM tags g
         JOIN transaction_tags tt ON tt.tag_id=g.id JOIN transactions t ON t.id=tt.transaction_id
         JOIN transaction_edit_events e ON e.transaction_id=t.id
         JOIN transaction_edit_fields f ON f.event_id=e.id
         WHERE g.profile_id=? AND g.code=? AND t.profile_id=g.profile_id
         ORDER BY t.rowid,e.rowid",
        [profile, HELD_TAG],
    )?;
    let mut answers = BTreeMap::<String, Vec<&Value>>::new();
    for edit in &edits {
        if held.contains(&int(edit, "at")) && !kept.contains(&int(edit, "edit")) {
            answers
                .entry(text(edit, "id").to_owned())
                .or_default()
                .push(edit);
        }
    }
    for (id, edits) in answers {
        if edits
            .iter()
            .any(|edit| !["excluded", "review_status"].contains(&text(edit, "field")))
        {
            continue;
        }
        take_back(conn, &id, &edits)?;
        let others = rows(
            conn,
            "SELECT t.id,e.rowid AS edit,e.reason,f.field,f.before_value FROM transactions t
             JOIN transaction_edit_events e ON e.transaction_id=t.id
             JOIN transaction_edit_fields f ON f.event_id=e.id AND f.field='excluded'
             WHERE t.id IN (SELECT transaction_id FROM transaction_edit_events
                            WHERE profile_id=?1 AND reason IN (?2,?3))
             ORDER BY t.id,e.rowid",
            [profile, &aside(&id), &again(&id)],
        )?;
        // Only the last ones: what the user said of that row since stands.
        for edits in others.chunk_by(|a, b| text(a, "id") == text(b, "id")) {
            let ours = |edit: &&Value| {
                [aside(&id), again(&id)]
                    .iter()
                    .any(|reason| text(edit, "reason") == reason)
            };
            let mut last: Vec<&Value> = edits.iter().rev().take_while(ours).collect();
            last.reverse();
            if !last.is_empty() {
                take_back(conn, text(last[0], "id"), &last)?;
            }
        }
    }
    Ok(())
}

/// Removes these edits of a row and puts back what the first ones replaced.
fn take_back(conn: &Connection, id: &str, edits: &[&Value]) -> Result<()> {
    let mut before = BTreeMap::new();
    for edit in edits {
        before
            .entry(text(edit, "field"))
            .or_insert(text(edit, "before_value"));
    }
    for (field, value) in before {
        let value = kassiber_pytext::loads(value)
            .map_err(|_| AppError::new("internal_error", "An edit's old value is unreadable"))?;
        if field == "excluded" {
            let excluded = matches!(value, Value::Bool(true));
            conn.execute(
                "UPDATE transactions SET excluded=? WHERE id=?",
                params![excluded, id],
            )
        } else {
            conn.execute(
                "UPDATE transactions SET review_status=? WHERE id=?",
                params![string(&value), id],
            )
        }
        .map_err(error)?;
    }
    for edit in edits {
        let edit = int(edit, "edit");
        conn.execute(
            "DELETE FROM transaction_edit_fields WHERE event_id IN
               (SELECT id FROM transaction_edit_events WHERE rowid=?)",
            [edit],
        )
        .map_err(error)?;
        conn.execute("DELETE FROM transaction_edit_events WHERE rowid=?", [edit])
            .map_err(error)?;
    }
    Ok(())
}

/// Runs one edit of `reference`, and keeps its counterpart in step where the
/// edit decided which of the two counts.
pub(super) fn paired(
    conn: &Connection,
    scope: &Scope<'_>,
    reference: &str,
    source: &str,
    edit: impl FnOnce(&Connection) -> Result<Value>,
) -> Result<Value> {
    let links = links(conn, scope.profile_id)?;
    if links.is_empty() {
        return edit(conn);
    }
    let lock = kassiber_store::WriteLock::begin(conn, "held_row_edit").map_err(error)?;
    let conn = lock.conn();
    let tx = transaction(conn, scope.profile_id, reference)?;
    let id = text(&tx, "id").to_owned();
    let mut result = edit(conn)?;
    let counts = |id: &str| -> Result<Option<bool>> {
        let found = rows(
            conn,
            "SELECT excluded FROM transactions WHERE id=? AND profile_id=?",
            [id, scope.profile_id],
        )?;
        Ok(found.first().map(|row| int(row, "excluded") == 0))
    };
    let now = counts(&id)?;
    if now != Some(int(&tx, "excluded") == 0) {
        // The rows it may repeat, or the held rows that may repeat it.
        let known = links.get(&id).cloned();
        let others = known.unwrap_or_else(|| {
            let of = links
                .iter()
                .filter(|(_, repeats)| **repeats == [id.clone()]);
            of.map(|(held, _)| held.clone()).collect()
        });
        let mut counted = Vec::new();
        for other in &others {
            if counts(other)? == Some(true) {
                counted.push(other.clone());
            }
        }
        if now == Some(true) && links.contains_key(&id) && others.len() > 1 {
            // Excluding one of them already said which it was.
            if counted.len() == others.len() {
                return Err(AppError::new(
                    "held_row_unclear",
                    format!(
                        "This row could repeat any of {} counted transactions",
                        others.len()
                    ),
                )
                .with_hint("Exclude the one it stands for first, then include this row.")
                .with_details(dict([(
                    "transactions",
                    Value::List(others.iter().map(|id| s(id.as_str())).collect()),
                )])));
            }
        } else if now == Some(true) {
            for other in &counted {
                count(conn, scope, other, false, source, &aside(&id))?;
                kassiber_envelope::set(&mut result, "set_aside", s(other.as_str()));
            }
        } else {
            for other in &others {
                if counts(other)? == Some(false) && last_reason(conn, other)? == aside(&id) {
                    count(conn, scope, other, true, source, &again(&id))?;
                    kassiber_envelope::set(&mut result, "counts_again", s(other.as_str()));
                }
            }
        }
    }
    lock.commit().map_err(error)?;
    Ok(result)
}

fn count(
    conn: &Connection,
    scope: &Scope<'_>,
    id: &str,
    counts: bool,
    source: &str,
    reason: &str,
) -> Result<()> {
    if !counts {
        guard_exclusion(conn, scope.profile_id, id)?;
    }
    let tx = transaction(conn, scope.profile_id, id)?;
    conn.execute(
        "UPDATE transactions SET excluded=? WHERE id=?",
        params![!counts, id],
    )
    .map_err(error)?;
    let change = [("excluded", Value::Bool(counts), Value::Bool(!counts))];
    append_fields(conn, scope, &tx, &change, source, Some(reason))?;
    Ok(())
}

/// Why the row was last included or excluded.
fn last_reason(conn: &Connection, id: &str) -> Result<String> {
    let found = rows(
        conn,
        "SELECT e.reason FROM transaction_edit_events e JOIN transaction_edit_fields f ON f.event_id=e.id
         WHERE e.transaction_id=? AND f.field='excluded' ORDER BY e.rowid DESC LIMIT 1",
        [id],
    )?;
    Ok(found
        .first()
        .map(|row| text(row, "reason").to_owned())
        .unwrap_or_default())
}
