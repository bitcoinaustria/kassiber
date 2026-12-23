//! Imported address and coin labels, looked up for the wallet pages and the
//! desktop search. A label is the user's own note: never ownership, custody
//! or accounting evidence. Local only; nothing is derived for a wallet page
//! and nothing is written.
use crate::{addresses, database_error, identify};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_store::rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, AppError>;

pub const KIND: &str = "ui.wallets.labels";
/// One page of coins asks for an outpoint and an address each.
const REFS: usize = 1000;
/// The results a search shows.
const MATCHES: usize = 8;
const LABEL_CHARS: usize = 200;

fn invalid() -> AppError {
    AppError::new("validation", "Invalid wallet label request")
}

/// `{"refs": [...]}` returns the labels of exactly these addresses and
/// outpoints. `{"query": "..."}` returns labels that hold every word, with
/// the wallets of the book that own their address or coin.
pub fn read(conn: &Connection, args: &Value) -> Result<Value> {
    let args = args
        .as_object()
        .filter(|a| a.len() == 1)
        .ok_or_else(invalid)?;
    kassiber_setup::networks::read_snapshot(conn, || {
        let context = kassiber_setup::context::snapshot(conn)?;
        let profile = py_str(get(&context, "profile_id").ok_or_else(invalid)?);
        if let Some(refs) = args.get("refs") {
            exact(conn, &profile, refs)
        } else {
            search(conn, &profile, args.get("query").ok_or_else(invalid)?)
        }
    })
}

/// The label on one line, without control or direction characters: another
/// program wrote it.
fn clean(raw: &str) -> Option<String> {
    let text = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(LABEL_CHARS)
        .collect::<String>();
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

fn exact(conn: &Connection, profile: &str, refs: &Value) -> Result<Value> {
    let refs = refs
        .as_array()
        .filter(|refs| (1..=REFS).contains(&refs.len()))
        .ok_or_else(invalid)?;
    let mut read = conn
        .prepare(
            "SELECT label FROM bip329_labels
             WHERE profile_id=?1 AND record_type=?2 AND ref IN (?3,?4)
             ORDER BY ref=?3 DESC LIMIT 1",
        )
        .map_err(database_error)?;
    let mut labels = vec![];
    for reference in refs {
        let reference = reference
            .as_str()
            .filter(|r| (1..=200).contains(&r.len()))
            .ok_or_else(invalid)?;
        let kind = if reference.contains(':') {
            "output"
        } else {
            "addr"
        };
        let label: Option<Option<String>> = read
            .query_row(
                params![profile, kind, reference, capitals(reference)],
                |r| r.get(0),
            )
            .optional()
            .map_err(database_error)?;
        if let Some(label) = label.flatten().as_deref().and_then(clean) {
            labels.push(json!({"ref": reference, "label": label}));
        }
    }
    Ok(json!({ "labels": labels }))
}

/// An import keeps the file's spelling. Bech32 addresses and transaction IDs mean the same
/// in capitals, as QR codes write them. Base58 addresses do not.
fn capitals(reference: &str) -> String {
    let upper = reference.to_uppercase();
    if reference.contains(':') || identify::address_key(&upper) != upper {
        upper
    } else {
        reference.to_owned()
    }
}

fn search(conn: &Connection, profile: &str, query: &Value) -> Result<Value> {
    let query = query
        .as_str()
        .map(str::to_lowercase)
        .filter(|q| q.len() <= 160)
        .ok_or_else(invalid)?;
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        return Err(invalid());
    }
    let mut stored = conn
        .prepare(
            "SELECT record_type,ref,label FROM bip329_labels
             WHERE profile_id=?1 AND record_type IN ('addr','output') AND label!=''
             ORDER BY created_at DESC,ref",
        )
        .map_err(database_error)?;
    let mut rows = stored.query([profile]).map_err(database_error)?;
    let mut matches = vec![];
    let mut owners = None;
    while let Some(row) = rows.next().map_err(database_error)? {
        let label: String = row.get(2).map_err(database_error)?;
        let Some(label) = clean(&label) else { continue };
        let lower = label.to_lowercase();
        if !terms.iter().all(|term| lower.contains(term)) {
            continue;
        }
        let kind: String = row.get(0).map_err(database_error)?;
        let coin = kind == "output";
        let reference: String = row.get(1).map_err(database_error)?;
        // Only now: the ownership index derives addresses.
        let owners = match &owners {
            Some(owners) => owners,
            None => &*owners.insert(identify::owners(conn, profile)?),
        };
        for (wallet, index) in owners(coin, &reference) {
            let mut hit = json!({"ref": reference, "label": label, "wallet": wallet});
            if coin {
                hit["transaction"] = json!(transaction(conn, profile, &wallet, &reference)?);
            } else if let Some(index) = index {
                // A retired or additional key has other addresses in the wallet's list.
                if addresses::lists(conn, profile, &wallet, &reference, index)? {
                    hit["index"] = json!(index);
                }
            }
            matches.push(hit);
            if matches.len() == MATCHES {
                return Ok(json!({ "matches": matches }));
            }
        }
    }
    Ok(json!({ "matches": matches }))
}

/// The wallet's own row of the transaction that created a coin.
fn transaction(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    outpoint: &str,
) -> Result<Option<String>> {
    let txid = outpoint.split(':').next().unwrap_or_default();
    conn.query_row(
        "SELECT id FROM transactions WHERE profile_id=?1 AND wallet_id=?2
         AND lower(external_id)=lower(?3) ORDER BY occurred_at DESC,created_at DESC,id DESC LIMIT 1",
        params![profile, wallet, txid],
        |r| r.get(0),
    )
    .optional()
    .map_err(database_error)
}

#[cfg(test)]
mod tests;
