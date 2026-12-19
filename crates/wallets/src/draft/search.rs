//! Bounded local palette hits. Never derive new keys or open a backend.
use super::*;
use kassiber_store::optional::{self, BITCOIN_WORKSPACE};

pub(super) fn lookup(conn: &Connection, args: &Value) -> Result<Value> {
    let query = args["query"]
        .as_str()
        .map(str::trim)
        .filter(|q| !q.is_empty() && q.len() <= 160 && !q.chars().any(char::is_control))
        .ok_or_else(invalid)?;
    if args.as_object().is_none_or(|fields| fields.len() != 2) {
        return Err(invalid());
    }
    let ctx = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&ctx, "profile_id").ok_or_else(stale)?);
    let workspace = py_str(get(&ctx, "workspace_id").ok_or_else(stale)?);
    let q = query.to_lowercase();
    let mut hits = vec![];
    if optional::present(conn, BITCOIN_WORKSPACE).map_err(|e| AppError::new(e.code, e.message))? {
        // Collapse revisions once per search, including tombstones. A
        // correlated latest-revision query rescans a large wallet per row.
        let mut stmt = conn
            .prepare(
                "WITH latest AS (
                 SELECT wallet_id, profile_id, MAX(revision) AS revision
                 FROM bitcoin_workspace_events
                 WHERE profile_id=?1 AND kind='address'
                 GROUP BY wallet_id,profile_id,subject
             )
             SELECT e.wallet_id,e.subject,e.detail FROM latest
             JOIN bitcoin_workspace_events e USING(wallet_id,profile_id,revision)
             JOIN wallets w ON w.id=e.wallet_id AND w.profile_id=e.profile_id
             WHERE w.workspace_id=?2 AND e.detail!='null'
             ORDER BY w.label,e.wallet_id,e.subject",
            )
            .map_err(database_error)?;
        let mut rows = stmt
            .query(params![profile, workspace])
            .map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            let raw: String = row.get(2).map_err(database_error)?;
            let entry: Value = serde_json::from_str(&raw).map_err(|_| stale())?;
            let label = entry["label"].as_str().ok_or_else(stale)?;
            let addr = entry["address"].as_str().ok_or_else(stale)?;
            if !addr.to_lowercase().contains(&q) && !label.to_lowercase().contains(&q) {
                continue;
            }
            let key: String = row.get(1).map_err(database_error)?;
            let (branch, index) = key.split_once('/').ok_or_else(stale)?;
            let wallet: String = row.get(0).map_err(database_error)?;
            let branch = branch.parse::<u32>().map_err(|_| stale())?;
            let index = index.parse::<u32>().map_err(|_| stale())?;
            hits.push(json!({"wallet":wallet,"branch":branch,"index":index,
                             "address":addr,"label":label}));
            if hits.len() == 8 {
                break;
            }
        }
    }
    let amount = q
        .strip_suffix("sat")
        .unwrap_or(&q)
        .trim()
        .parse::<i64>()
        .ok()
        .and_then(i64::checked_abs)
        .and_then(|n| n.checked_mul(1000));
    let mut stmt = conn
        .prepare(
            "SELECT u.wallet_id,u.outpoint,u.address,u.address_index,u.amount,u.spent_at
         FROM wallet_utxos u JOIN wallets w
           ON w.id=u.wallet_id AND u.profile_id=w.profile_id AND w.workspace_id=u.workspace_id
         WHERE u.profile_id=?1 AND u.workspace_id=?2 AND u.asset='BTC' AND u.chain='bitcoin'
           AND (u.spent_at IS NULL OR u.address_index IS NOT NULL)
           AND (u.amount=?3 OR instr(lower(u.address_label),?4)>0
                OR (?3 IS NULL AND (instr(lower(u.address),?4)>0 OR instr(lower(u.outpoint),?4)>0)))
         ORDER BY u.outpoint=?4 DESC, u.address=?4 DESC, u.spent_at IS NULL DESC,
                  u.wallet_id,u.outpoint LIMIT 12",
        )
        .map_err(database_error)?;
    let mut rows = stmt
        .query(params![profile, workspace, amount, q])
        .map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let wallet: String = row.get(0).map_err(database_error)?;
        let point: String = row.get(1).map_err(database_error)?;
        let address: Option<String> = row.get(2).map_err(database_error)?;
        let index: Option<i64> = row.get(3).map_err(database_error)?;
        let msat: i64 = row.get(4).map_err(database_error)?;
        let spent: Option<String> = row.get(5).map_err(database_error)?;
        let by_address = address
            .as_ref()
            .is_some_and(|addr| q.len() >= 4 && addr.to_lowercase().contains(&q));
        let by_index = index.is_some() && (by_address || spent.is_some());
        if by_index
            && hits.iter().any(|h| {
                h["wallet"] == wallet
                    && address.is_some()
                    && h["address"].as_str() == address.as_deref()
            })
        {
            continue;
        }
        hits.push(json!({"wallet":wallet,"address":address,"index":index,"amount_msat":msat,"outpoint":(!by_index).then_some(point)}));
    }
    Ok(json!({"matches":hits}))
}
