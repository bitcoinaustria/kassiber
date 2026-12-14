//! The owner's answers to shared-transaction residual questions: what the
//! difference was when the book's wallets put more into a shared
//! transaction (a CoinJoin round, a JoinMarket join) than they got back.
//!
//! Answers live in an opt-in table (`shared_transaction_answers`, created by
//! the first answer) and are append-only: each answer or undo is a new
//! revision of its transaction, and the latest revision is the active one
//! (an undo leaves none). An answer is bound to the transaction's own input
//! and output outpoints and the residual it answered; custody applies it
//! only while the book still judges the transaction the same way, so adding
//! a wallet that changes those sets reopens the question
//! (`kassiber_custody`'s `shared_transaction.rs`). Writing either invalidates
//! the book's journals.
use crate::sql::{error, Result, Scope, Sources};
use kassiber_envelope::AppError;
use kassiber_store::optional::{self, SHARED_ANSWERS};
use kassiber_store::rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

/// The answers the owner can give, as custody books them.
pub use kassiber_custody::interpretation::shared_transaction::CLASSIFICATIONS;

/// One answer to a transaction's residual question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub txid: String,
    /// The own input and output outpoints the question named, sorted.
    pub own_inputs: Vec<String>,
    pub own_outputs: Vec<String>,
    pub residual_msat: i64,
    pub classification: String,
    /// Whole transaction fee from current observations, if known.
    pub total_fee_msat: Option<i64>,
    /// Outside payment or service fee. The rest is the mining fee.
    pub payment_msat: Option<i64>,
    pub note: Option<String>,
}

fn present(conn: &Connection) -> Result<bool> {
    optional::present(conn, SHARED_ANSWERS).map_err(|e| AppError::new(e.code, e.message))
}

fn txid(value: &str) -> Result<String> {
    let txid = value.trim().to_ascii_lowercase();
    if txid.len() != 64 || !txid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::new(
            "validation",
            "A shared transaction is named by its 64-character txid",
        ));
    }
    Ok(txid)
}

pub fn validate(answer: &Answer) -> Result<String> {
    let txid = txid(&answer.txid)?;
    if !CLASSIFICATIONS.contains(&answer.classification.as_str()) {
        return Err(AppError::new(
            "validation",
            format!(
                "Unknown answer '{}'; use one of {}",
                answer.classification,
                CLASSIFICATIONS.join(", ")
            ),
        ));
    }
    if answer.residual_msat <= 0 || answer.own_inputs.is_empty() {
        return Err(AppError::new(
            "validation",
            "An answer names the residual and the own inputs it answers",
        ));
    }
    kassiber_custody::interpretation::shared_transaction::validate_split(
        &answer.classification,
        i128::from(answer.residual_msat),
        answer.payment_msat.map(i128::from),
        answer.total_fee_msat.map(i128::from),
    )
    .map_err(|message| AppError::new("validation", message))?;
    Ok(txid)
}

fn next_revision(conn: &Connection, profile: &str, txid: &str) -> Result<i64> {
    let current: Option<i64> = conn
        .query_row(
            "SELECT MAX(revision) FROM shared_transaction_answers WHERE profile_id=? AND txid=?",
            params![profile, txid],
            |r| r.get(0),
        )
        .map_err(error)?;
    current
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| AppError::new("validation", "Shared transaction answer revision exhausted"))
}

fn sorted(items: &[String]) -> String {
    let mut items = items.to_vec();
    items.sort();
    items.dedup();
    serde_json::to_string(&items).expect("string list")
}

/// Append an answer as the transaction's next revision; call inside the
/// caller's write transaction. Returns the stored record.
pub fn append(
    conn: &kassiber_store::WriteLock<'_>,
    scope: &Scope<'_>,
    answer: &Answer,
    sources: &dyn Sources,
) -> Result<Value> {
    let txid = validate(answer)?;
    if !present(conn)? {
        optional::ensure(conn, SHARED_ANSWERS).map_err(|e| AppError::new(e.code, e.message))?;
    }
    let id = sources.uuid(conn)?;
    let revision = next_revision(conn, scope.profile_id, &txid)?;
    conn.execute(
        "INSERT INTO shared_transaction_answers(id,workspace_id,profile_id,txid,revision,action,own_inputs_json,own_outputs_json,residual_msat,classification,payment_msat,note,created_at) VALUES(?,?,?,?,?,'answer',?,?,?,?,?,?,?)",
        params![
            id,
            scope.workspace_id,
            scope.profile_id,
            txid,
            revision,
            sorted(&answer.own_inputs),
            sorted(&answer.own_outputs),
            answer.residual_msat,
            answer.classification,
            answer.payment_msat,
            answer.note,
            sources.now(conn)?,
        ],
    )
    .map_err(error)?;
    crate::component_store::invalidate(conn, scope.profile_id)?;
    record(conn, &id)
}

/// Undo the transaction's active answer with a forward revision; call
/// inside the caller's write transaction. Refused when none is active.
pub fn undo(
    conn: &kassiber_store::WriteLock<'_>,
    scope: &Scope<'_>,
    txid_text: &str,
    sources: &dyn Sources,
) -> Result<Value> {
    let txid = txid(txid_text)?;
    if active_for(conn, scope.profile_id, &txid)?.is_none() {
        return Err(AppError::new(
            "not_found",
            "This transaction has no active answer to undo",
        ));
    }
    let id = sources.uuid(conn)?;
    let revision = next_revision(conn, scope.profile_id, &txid)?;
    conn.execute(
        "INSERT INTO shared_transaction_answers(id,workspace_id,profile_id,txid,revision,action,created_at) VALUES(?,?,?,?,?,'undo',?)",
        params![id, scope.workspace_id, scope.profile_id, txid, revision, sources.now(conn)?],
    )
    .map_err(error)?;
    crate::component_store::invalidate(conn, scope.profile_id)?;
    record(conn, &id)
}

const COLUMNS: &str = "id,txid,revision,action,own_inputs_json,own_outputs_json,residual_msat,classification,payment_msat,note,created_at";

fn read(row: &kassiber_store::rusqlite::Row<'_>) -> kassiber_store::rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "txid": row.get::<_, String>(1)?,
        "revision": row.get::<_, i64>(2)?,
        "action": row.get::<_, String>(3)?,
        "own_inputs_json": row.get::<_, String>(4)?,
        "own_outputs_json": row.get::<_, String>(5)?,
        "residual_msat": row.get::<_, Option<i64>>(6)?,
        "classification": row.get::<_, Option<String>>(7)?,
        "payment_msat": row.get::<_, Option<i64>>(8)?,
        "note": row.get::<_, Option<String>>(9)?,
        "created_at": row.get::<_, String>(10)?,
    }))
}

fn record(conn: &Connection, id: &str) -> Result<Value> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM shared_transaction_answers WHERE id=?"),
        [id],
        read,
    )
    .map_err(error)
}

fn active_for(conn: &Connection, profile: &str, txid: &str) -> Result<Option<Value>> {
    if !present(conn)? {
        return Ok(None);
    }
    let latest = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM shared_transaction_answers WHERE profile_id=? AND txid=? ORDER BY revision DESC LIMIT 1"),
            params![profile, txid],
            read,
        )
        .optional()
        .map_err(error)?;
    Ok(latest.filter(|row| row["action"] == "answer"))
}

/// Every transaction's active answer, by txid: what journal processing
/// hands to custody. Empty when the book never stored one.
pub fn active(conn: &Connection, profile: &str) -> Result<Vec<Value>> {
    if !present(conn)? {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM shared_transaction_answers a WHERE profile_id=? AND revision=(SELECT MAX(revision) FROM shared_transaction_answers b WHERE b.profile_id=a.profile_id AND b.txid=a.txid) AND action='answer' ORDER BY txid"
        ))
        .map_err(error)?;
    let rows = statement
        .query_map([profile], read)
        .map_err(error)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(error)?;
    Ok(rows)
}

/// A transaction's revisions, oldest first.
pub fn history(conn: &Connection, profile: &str, txid_text: &str) -> Result<Vec<Value>> {
    let txid = txid(txid_text)?;
    if !present(conn)? {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM shared_transaction_answers WHERE profile_id=? AND txid=? ORDER BY revision"
        ))
        .map_err(error)?;
    let rows = statement
        .query_map(params![profile, txid], read)
        .map_err(error)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(error)?;
    Ok(rows)
}
