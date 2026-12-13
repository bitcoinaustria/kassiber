//! One explicit offline request per wallet. Save only unsigned intent and
//! partial signatures, never a final spend or a broadcast confirmation.
use super::*;
use kassiber_store::optional::{self, BITCOIN_PROPOSALS};

fn present(conn: &Connection) -> Result<bool> {
    optional::present(conn, BITCOIN_PROPOSALS).map_err(|e| AppError::new(e.code, e.message))
}

pub(super) fn guard(conn: &Connection, profile: &str, id: &str, review: &Value) -> Result<()> {
    if present(conn)? {
        let saved: Option<String> = conn
            .query_row(
                "SELECT review_id FROM bitcoin_proposals WHERE wallet_id=? AND profile_id=?",
                params![id, profile],
                |r| r.get(0),
            )
            .optional()
            .map_err(database_error)?;
        if saved.is_some_and(|v| review.as_str() != Some(v.as_str())) {
            return Err(AppError::new(
                "draft_queued",
                "Resume or remove the pending payment first.",
            ));
        }
    }
    Ok(())
}

// The page reads only a small progress record, including for large PSBTs.
pub(super) fn summary(conn: &Connection, profile: &str, id: &str) -> Result<Option<Value>> {
    if !present(conn)? {
        return Ok(None);
    }
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT revision,progress FROM bitcoin_proposals WHERE wallet_id=? AND profile_id=?",
            params![id, profile],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((revision, progress)) = row else {
        return Ok(None);
    };
    let progress: Value = serde_json::from_str(&progress).map_err(|_| stale())?;
    let record = progress.as_object().ok_or_else(stale)?;
    // Older books kept a signer map and fingerprints in progress. Never
    // forward those to an overview, including immediately after saving.
    let signed = progress["signed_count"]
        .as_u64()
        .or_else(|| progress["signed_by"].as_array().map(|v| v.len() as u64))
        .ok_or_else(stale)?;
    let mut item = json!({"revision":revision,"signed_count":signed});
    for key in [
        "recipient",
        "amount_sat",
        "recipient_count",
        "required",
        "network",
        "proposal_txid",
        "fee_bump",
        "extra_fee_sat",
    ] {
        if let Some(value) = record.get(key) {
            item[key] = value.clone();
        }
    }
    Ok(Some(item))
}

/// A locally observed transaction can have a newer witness than a saved
/// partial PSBT. This notice neither verifies signers nor clears the queue.
pub(super) fn for_wallet(conn: &Connection, profile: &str, id: &str) -> Result<Option<Value>> {
    let Some(mut item) = summary(conn, profile, id)? else {
        return Ok(None);
    };
    let txid = match item.get("proposal_txid").and_then(Value::as_str) {
        Some(txid) => Some(txid.to_owned()),
        // Earlier progress records did not include the native SegWit txid.
        // Recover it only from a bounded partial, never re-create an intent
        // with today's wallet state.
        None => conn
            .query_row(
                "SELECT partial FROM bitcoin_proposals
                 WHERE wallet_id=? AND profile_id=? AND revision=?
                 AND typeof(partial)='blob' AND length(partial) BETWEEN 1 AND 131072",
                params![id, profile, item["revision"].as_str()],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()
            .map_err(database_error)?
            .and_then(|bytes| bitcoin::Psbt::deserialize(&bytes).ok())
            .map(|p| p.unsigned_tx.compute_txid().to_string()),
    };
    if let Some(txid) = txid {
        let seen: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM transactions
             WHERE wallet_id=? AND profile_id=? AND asset='BTC' AND external_id_kind='txid'
               AND external_id=? AND workspace_id=(SELECT workspace_id FROM profiles WHERE id=?))",
                params![id, profile, txid, profile],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        if seen {
            item["observed"] = json!(true);
        }
    }
    Ok(Some(item))
}

pub(super) fn dispatch(
    conn: &Connection,
    profile: &str,
    id: &str,
    action: &str,
    args: &Value,
) -> Result<Value> {
    let saved = summary(conn, profile, id)?;
    if saved
        .as_ref()
        .map(|s| &s["revision"])
        .unwrap_or(&Value::Null)
        != &args["revision"]
    {
        return Err(stale());
    }
    if action == "discard" {
        if saved.is_none() || conn.execute("DELETE FROM bitcoin_proposals WHERE wallet_id=? AND profile_id=? AND revision=?",
            params![id,profile,args["revision"].as_str().ok_or_else(stale)?]).map_err(database_error)? != 1 {
            return Err(stale());
        }
        return Ok(json!({"wallet":id,"discarded":true}));
    }
    let mut candidate = json!({});
    if saved.is_some() {
        let (raw, partial): (String, Option<Vec<u8>>) = conn
            .query_row(
                "SELECT proposal,partial FROM bitcoin_proposals WHERE wallet_id=? AND profile_id=?",
                params![id, profile],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(database_error)?;
        candidate["proposal"] = serde_json::from_str(&raw).map_err(|_| stale())?;
        candidate["previous"] = json!(partial);
    }
    match action {
        "resume" if saved.is_some() => {}
        "queue" if saved.is_none() => {
            candidate["proposal"] = args["proposal"].clone();
            candidate["previous"] = args["previous"].clone();
        }
        "queue" if args["proposal"]["review_id"] == candidate["proposal"]["review_id"] => {
            // Resume normalizes e.g. uppercase Bech32. Rebuild the submitted
            // fields against the saved review digest before merging approvals.
            candidate["proposal"] = args["proposal"].clone();
            let previous = if args["previous"].is_string() {
                json!(signatures::wire_bytes(&args["previous"])?)
            } else {
                args["previous"].clone()
            };
            if previous != candidate["previous"] {
                candidate["signed"] = previous;
            }
        }
        _ => return Err(stale()),
    }
    let proposal = &candidate["proposal"];
    if proposal["wallet"] != id || !proposal["review_id"].is_string() {
        return Err(stale());
    }
    let (review, complete) = signatures::checked(conn, &candidate, false)?;
    if complete.is_some() {
        return Err(stale());
    }
    if action == "resume" {
        return Ok(review);
    }
    let txid = review["proposal_txid"].as_str().ok_or_else(stale)?;
    let signed_count = review["signed_by"].as_array().ok_or_else(stale)?.len();
    let partial = if signed_count > 0 {
        Some(serde_json::from_value::<Vec<u8>>(review["psbt"].clone()).map_err(|_| stale())?)
    } else {
        None
    };
    let mut progress = json!({"recipient":review["recipient"],"amount_sat":review["amount_sat"],
        "recipient_count":review["recipients"].as_array().map_or(1,Vec::len),
        "required":review["required"],"signed_count":signed_count,
        "network":review["network"],"proposal_txid":txid});
    if let Some(source) = review.get("fee_bump") {
        progress["fee_bump"] = source.clone();
        progress["extra_fee_sat"] = review["acceleration"]["extra_fee_sat"].clone();
    }
    optional::ensure(conn, BITCOIN_PROPOSALS).map_err(|e| AppError::new(e.code, e.message))?;
    conn.execute("INSERT INTO bitcoin_proposals(wallet_id,profile_id,review_id,revision,proposal,progress,partial)
        VALUES(?,?,?,lower(hex(randomblob(16))),?,?,?)
        ON CONFLICT(wallet_id) DO UPDATE SET revision=excluded.revision,progress=excluded.progress,partial=excluded.partial
        WHERE bitcoin_proposals.profile_id=excluded.profile_id AND bitcoin_proposals.review_id=excluded.review_id",
        params![id,profile,review["review_id"].as_str(),proposal.to_string(),progress.to_string(),partial])
        .map_err(database_error).and_then(|n| if n==1 {Ok(())} else { Err(stale()) })?;
    Ok(json!({"wallet":id,"queued":summary(conn,profile,id)?}))
}
