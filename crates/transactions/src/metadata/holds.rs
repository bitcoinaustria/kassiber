//! What a row an import held may repeat. Such a row counts nothing. Counting
//! it sets the row it repeats aside in the same edit, and taking that back
//! counts the other one again, so the coins and their cost count once.
use super::*;
use crate::same;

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

const ASIDE: &str = "Set aside: transaction ";
const AGAIN: &str = "Counts again: transaction ";

/// The reason of the edit that sets a row aside for another. It ties the two
/// together, so only that edit is ever taken back.
fn aside(id: &str) -> String {
    format!("{ASIDE}{id} counts instead")
}

fn again(id: &str) -> String {
    format!("{AGAIN}{id} was taken back")
}

// Only the latest exclusion edit can still be active. A manual exclusion
// after an earlier answer must stand independently of that answer.
const ACTIVE_EXCLUSIONS: &str =
    "SELECT t.id FROM transaction_edit_events e JOIN transactions t ON t.id=e.transaction_id
         JOIN transaction_edit_fields f ON f.event_id=e.id AND f.field='excluded'
         WHERE e.profile_id=?1 AND t.profile_id=?1
           AND t.excluded<>0 AND f.before_value='false'
           AND NOT EXISTS (
               SELECT 1 FROM transaction_edit_events newer
               JOIN transaction_edit_fields changed ON changed.event_id=newer.id
               WHERE newer.transaction_id=t.id AND newer.rowid>e.rowid AND changed.field='excluded'
           )";

/// Reject a partial removal that would leave a previously counted movement
/// excluded solely because its replacement was deleted.
pub fn guard_replacements(
    conn: &kassiber_store::WriteLock<'_>,
    profile: &str,
    removal: Removal<'_>,
) -> Result<()> {
    let (source, key) = match removal {
        Removal::Wallet(id) => ("SELECT id FROM transactions WHERE wallet_id=?2", id),
        Removal::Batch(id) => (
            "SELECT transaction_id AS id FROM import_batch_transactions WHERE batch_id=?2",
            id,
        ),
    };
    let blocked: bool = conn
        .query_row(
            &format!(
                "WITH removing AS ({source})
         SELECT EXISTS ({ACTIVE_EXCLUSIONS}
           AND t.id NOT IN (SELECT id FROM removing)
           AND e.reason IN (SELECT ?3||id||' counts instead' FROM removing))"
            ),
            [profile, key, ASIDE],
            |r| r.get(0),
        )
        .map_err(error)?;
    if blocked {
        return Err(AppError::new(
            "conflict",
            "Another transaction was set aside for a transaction being removed.",
        )
        .with_hint("Reverse the import review decision first or undo the entire import."));
    }
    Ok(())
}

pub enum Removal<'a> {
    Wallet(&'a str),
    Batch(&'a str),
}

/// Takes back what the user answered about held rows, before the import that
/// brought `new` rows is undone: its held rows wait again and a row one of them
/// set aside counts again. A row of the import that was itself set aside goes,
/// and the held row that counts instead stays. `kept` are the edits that import
/// made itself. A row with any other edit is left as it is.
pub fn withdraw_answers(
    conn: &Connection,
    profile: &str,
    new: &BTreeSet<i64>,
    kept: &BTreeSet<i64>,
    copy_reason: &str,
) -> Result<Withdrawn> {
    let mut withdrawn = Withdrawn::default();
    let edits = rows(
        conn,
        "SELECT t.rowid AS at,t.id,t.workspace_id,e.rowid AS edit,e.reason,f.field,f.before_value,
                CASE WHEN e.reason=?3 AND e.source='cli' AND f.field='excluded'
                       AND json_valid(f.diff_json) THEN
                     CASE WHEN f.before_value='false' AND f.after_value='true'
                               AND json_array_length(f.diff_json,'$.copy_of')>0 THEN 1
                          WHEN f.before_value='true' AND f.after_value='false'
                               AND f.diff_json='{}' THEN -1
                          ELSE 0 END
                     ELSE 0 END AS journal_copy,
                EXISTS (SELECT 1 FROM transaction_tags tt JOIN tags g ON g.id=tt.tag_id
                        WHERE tt.transaction_id=t.id AND g.code=?2) AS held
         FROM transaction_edit_events e JOIN transactions t ON t.id=e.transaction_id
         JOIN transaction_edit_fields f ON f.event_id=e.id
         WHERE e.profile_id=?1 ORDER BY t.rowid,e.rowid",
        [profile, HELD_TAG, copy_reason],
    )?;
    let edits: Vec<&Value> = (edits.iter())
        .filter(|edit| new.contains(&int(edit, "at")) && !kept.contains(&int(edit, "edit")))
        .collect();
    let removing: BTreeSet<_> = edits.iter().map(|edit| text(edit, "id")).collect();
    for edits in edits.chunk_by(|a, b| text(a, "id") == text(b, "id")) {
        let id = text(edits[0], "id");
        let answer = |edit: &&Value| {
            if int(edit, "held") != 0 {
                ["excluded", "review_status"].contains(&text(edit, "field"))
            } else {
                let reason = text(edit, "reason");
                reason.starts_with(ASIDE) || reason.starts_with(AGAIN)
            }
        };
        // The journal can exclude a copy and restore it when the longer
        // import is undone. Accept a restoration only directly after an
        // audited exclusion. Independent edits still block the reversal.
        if edits
            .iter()
            .enumerate()
            .all(|(index, edit)| int(edit, "journal_copy") == if index % 2 == 0 { 1 } else { -1 })
        {
            reset_removed_row(conn, id, edits)?;
            continue;
        }
        if !edits.iter().all(answer) {
            continue;
        }
        reset_removed_row(conn, id, edits)?;
        withdrawn.answered += 1;
        let scope = Scope {
            workspace_id: text(edits[0], "workspace_id"),
            profile_id: profile,
        };
        // A surviving transaction keeps its history. As with reversing the
        // answer directly, only undo an exclusion that still belongs to it.
        for other in aside_for(conn, profile, id)? {
            if !removing.contains(other.as_str()) {
                count(conn, &scope, &other, true, "gui", &again(id))?;
                withdrawn.restored += 1;
            }
        }
    }
    Ok(withdrawn)
}

#[derive(Default)]
pub struct Withdrawn {
    pub answered: i64,
    pub restored: i64,
}

/// Restore the import snapshot only for a row this undo will delete.
fn reset_removed_row(conn: &Connection, id: &str, edits: &[&Value]) -> Result<()> {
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
/// edit decided which of the two counts. `both`: the user says that they are
/// two movements, so both count.
pub(super) fn paired(
    conn: &Connection,
    scope: &Scope<'_>,
    reference: &str,
    source: &str,
    both: bool,
    edit: impl FnOnce(&Connection) -> Result<Value>,
) -> Result<Value> {
    let profile = scope.profile_id;
    let links = links(conn, profile)?;
    let tagged =
        "SELECT tt.transaction_id AS id FROM tags g JOIN transaction_tags tt ON tt.tag_id=g.id
                  WHERE g.profile_id=? AND g.code=?";
    let mut held: BTreeSet<String> = rows(conn, tagged, [profile, HELD_TAG])?
        .iter()
        .map(|row| text(row, "id").to_owned())
        .collect();
    held.extend(links.keys().cloned());
    if held.is_empty() {
        return edit(conn);
    }
    let lock = kassiber_store::WriteLock::begin(conn, "held_row_edit").map_err(error)?;
    let conn = lock.conn();
    let tx = transaction(conn, profile, reference)?;
    let id = text(&tx, "id").to_owned();
    let counted = int(&tx, "excluded") == 0;
    let because = last_reason(conn, &id)?;
    let mut result = edit(conn)?;
    let Some(counts) = counts(conn, profile, &id)? else {
        return Err(AppError::new("not_found", "The transaction is gone"));
    };
    let mut set_aside = None;
    if counts && !both && !counted {
        // The row this one was set aside for steps back again.
        let mut instead = None;
        for other in &held {
            if because == aside(other) && self::counts(conn, profile, other)? == Some(true) {
                instead = Some(other.clone());
            }
        }
        set_aside = match instead {
            Some(other) => Some(other),
            None if held.contains(&id) => repeated(conn, profile, &tx, &links, &held)?,
            None => None,
        };
    } else if both || !counts && counted {
        for other in aside_for(conn, profile, &id)? {
            count(conn, scope, &other, true, source, &again(&id))?;
            kassiber_envelope::set(&mut result, "counts_again", s(other.as_str()));
        }
    }
    if let Some(other) = set_aside {
        count(conn, scope, &other, false, source, &aside(&id))?;
        kassiber_envelope::set(&mut result, "set_aside", s(other.as_str()));
    }
    lock.commit().map_err(error)?;
    Ok(result)
}

fn counts(conn: &Connection, profile: &str, id: &str) -> Result<Option<bool>> {
    let found = rows(
        conn,
        "SELECT excluded FROM transactions WHERE id=? AND profile_id=?",
        [id, profile],
    )?;
    Ok(found.first().map(|row| int(row, "excluded") == 0))
}

/// The rows that count nothing only because `id` counts.
fn aside_for(conn: &Connection, profile: &str, id: &str) -> Result<Vec<String>> {
    let found = rows(
        conn,
        &format!("{ACTIVE_EXCLUSIONS} AND e.reason=?2"),
        [profile, &aside(id)],
    )?;
    Ok(found.iter().map(|row| text(row, "id").to_owned()).collect())
}

/// The row a held one repeats, in the book as it is now: what was found when
/// it was held, and what came since. An error if it could be several.
fn repeated(
    conn: &Connection,
    profile: &str,
    tx: &Value,
    links: &Links,
    held: &BTreeSet<String>,
) -> Result<Option<String>> {
    let id = text(tx, "id");
    let known = links.get(id).map(Vec::as_slice).unwrap_or_default();
    let Some(at) = time::instant(text(tx, "occurred_at")) else {
        return Ok(None);
    };
    let bound = |at: i64| Ok::<_, AppError>(time::format_timestamp(at.max(0))?[..10].to_owned());
    const SELECT: &str =
        "SELECT t.id,t.wallet_id,t.occurred_at,t.direction,t.asset,t.amount,t.fee,t.kind,t.counterparty,
                t.external_id,t.excluded,t.created_at,w.kind AS wallet_kind,
                EXISTS (SELECT 1 FROM import_batch_transactions bt
                        JOIN import_batches b ON b.id=bt.batch_id
                        WHERE bt.transaction_id=t.id AND b.source_format='generic_ledger') AS from_table
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.profile_id=?1 AND";
    let mut near = rows(
        conn,
        &format!(
            "{SELECT} t.asset=?2 AND t.occurred_at>=?3 AND t.occurred_at<?4
             ORDER BY t.occurred_at,t.rowid"
        ),
        [
            profile,
            text(tx, "asset"),
            &bound(at - 2 * DAY)?,
            &bound(at + 3 * DAY)?,
        ],
    )?;
    // A purchase the tax tool moved can be found at any date.
    for other in known {
        if !near.iter().any(|row| text(row, "id") == other) {
            near.extend(rows(conn, &format!("{SELECT} t.id=?2"), [profile, other])?);
        }
    }
    let rows: Vec<(&Value, same::Row)> = near
        .iter()
        .filter_map(|row| Some((row, told(row)?)))
        .collect();
    let Some((this, own)) = rows.iter().find(|(row, _)| text(row, "id") == id) else {
        return Ok(None);
    };
    // Coins that arrived somewhere and left it again the same day only passed
    // through it, so the other row is another leg of their way.
    let passes = |row: &Value| {
        rows.iter().any(|(other, told)| {
            text(other, "wallet_id") == text(row, "wallet_id")
                && told.movement.transfer
                && told.movement.direction == same::opposite(&own.movement.direction)
                && told.movement.fits(&own.movement)
                && int(other, "excluded") == 0
        })
    };
    // What another held row repeats is taken, unless that one counts itself.
    let mut taken = BTreeSet::new();
    for (other, repeats) in links.iter().filter(|(other, _)| *other != id) {
        if counts(conn, profile, other)? == Some(false) {
            taken.extend(repeats.first().map(String::as_str));
        }
    }
    let mut found = Vec::new();
    for (row, told) in &rows {
        let other = text(row, "id");
        let linked = known.iter().any(|known| known == other);
        let leg = own.movement.transfer && told.movement.transfer && passes(row) != passes(this);
        if other != id
            && (linked
                || own.may_repeat(told)
                    && text(row, "wallet_id") != text(this, "wallet_id")
                    && !leg
                    && !taken.contains(other))
        {
            found.push(((told.movement.at - own.movement.at).abs(), other, *row));
        }
    }
    found.sort_by_key(|(apart, ..)| *apart);
    // The user already said which one it was, by excluding it since.
    for (_, other, row) in &found {
        if int(row, "excluded") != 0
            && !held.contains(*other)
            && answered(conn, other, id, text(this, "created_at"))?
        {
            return Ok(Some((*other).to_owned()));
        }
    }
    found.retain(|(.., row)| int(row, "excluded") == 0);
    if found.len() > 1 {
        return Err(AppError::new(
            "held_row_unclear",
            format!(
                "This row could repeat any of {} counted transactions",
                found.len()
            ),
        )
        .with_hint("Exclude the one it stands for first, then include this row. If it repeats none, include it with keep_other.")
        .with_details(dict([(
            "transactions",
            Value::List(found.iter().map(|(_, id, _)| s(*id)).collect()),
        )])));
    }
    Ok(found.first().map(|(_, id, _)| (*id).to_owned()))
}

const DAY: i64 = 86_400_000_000;

fn told(row: &Value) -> Option<same::Row> {
    let kind = text(row, "wallet_kind");
    let table = int(row, "from_table") != 0;
    let tool = table || matches!(kind, "cointracking" | "blockpit");
    // Who sent coins to a table's owner is not whose table it is.
    let trade = !matches!(text(row, "kind"), "" | "deposit" | "withdrawal");
    Some(same::Row {
        movement: same::Movement::new(
            time::instant(text(row, "occurred_at"))?,
            text(row, "asset").to_owned(),
            text(row, "direction").to_owned(),
            [int(row, "amount"), int(row, "fee")],
            text(row, "kind"),
        ),
        tool,
        exchange: same::exchange(match (tool, table) {
            (true, true) if !trade => "",
            (true, _) => text(row, "counterparty"),
            _ => kind,
        }),
        external_id: text(row, "external_id").to_owned(),
    })
}

/// Whether the user excluded `other` since the held row `id` is in the book,
/// and not for another row already.
fn answered(conn: &Connection, other: &str, id: &str, since: &str) -> Result<bool> {
    let reason = last_reason(conn, other)?;
    if reason.starts_with(ASIDE) {
        return Ok(reason == aside(id));
    }
    let last = rows(
        conn,
        "SELECT e.changed_at FROM transaction_edit_events e JOIN transaction_edit_fields f ON f.event_id=e.id
         WHERE e.transaction_id=? AND f.field='excluded' ORDER BY e.rowid DESC LIMIT 1",
        [other],
    )?;
    Ok(last
        .first()
        .is_some_and(|edit| time::instant(text(edit, "changed_at")) >= time::instant(since)))
}

fn count(
    conn: &Connection,
    scope: &Scope<'_>,
    id: &str,
    counts: bool,
    source: &str,
    reason: &str,
) -> Result<()> {
    if !counts && self::counts(conn, scope.profile_id, id)? == Some(true) {
        guard_exclusion(conn, scope.profile_id, id)?;
    }
    let tx = transaction(conn, scope.profile_id, id)?;
    conn.execute(
        "UPDATE transactions SET excluded=? WHERE id=?",
        params![!counts, id],
    )
    .map_err(error)?;
    // A row the user had excluded keeps that, tied to the one it stands for.
    let before = Value::Bool(int(&tx, "excluded") != 0);
    let change = [("excluded", before, Value::Bool(!counts))];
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
