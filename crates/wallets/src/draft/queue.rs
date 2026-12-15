//! The original proposal slot and any additional drafts share one
//! transaction-scoped reservation check. Only partial signatures are stored.
use super::*;
use kassiber_store::optional::{self, BITCOIN_PROPOSALS, BITCOIN_WORKSPACE};
use std::collections::{BTreeMap, BTreeSet};

pub(super) mod sync;
const LIMIT: usize = 64;
struct Entry {
    table: &'static str,
    review: String,
    revision: String,
    progress: Value,
}
fn entries(conn: &Connection, profile: &str, id: &str) -> Result<Vec<Entry>> {
    let mut list = Vec::new();
    for (group, table) in [
        (BITCOIN_PROPOSALS, "bitcoin_proposals"),
        (BITCOIN_WORKSPACE, "bitcoin_pending"),
    ] {
        if !optional::present(conn, group).map_err(|e| AppError::new(e.code, e.message))? {
            continue;
        }
        let mut stmt=conn.prepare(&format!("SELECT review_id,revision,progress FROM {table} WHERE wallet_id=? AND profile_id=? ORDER BY rowid LIMIT 65")).map_err(database_error)?;
        let mut rows = stmt.query(params![id, profile]).map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            if list.len() >= LIMIT {
                return Err(stale());
            }
            let raw: String = row.get(2).map_err(database_error)?;
            list.push(Entry {
                table,
                review: row.get(0).map_err(database_error)?,
                revision: row.get(1).map_err(database_error)?,
                progress: serde_json::from_str(&raw).map_err(|_| stale())?,
            });
        }
    }
    Ok(list)
}
fn conflict() -> AppError {
    AppError::new("draft_queued","A pending proposal reserves these inputs or change. Choose other coins or resume the proposal.")
}
#[derive(Default)]
pub(super) struct Reservations {
    pub blocked: BTreeMap<OutPoint, Option<bitcoin::Txid>>,
    changes: BTreeSet<String>,
    pinned: Option<String>,
    pinned_self: Option<String>,
}
pub(super) fn guard(
    conn: &Connection,
    profile: &str,
    id: &str,
    review: &Value,
) -> Result<Reservations> {
    let mut r = Reservations::default();
    for entry in entries(conn, profile, id)? {
        let p = entry.progress;
        let address = p["reserve"].as_str().map(str::to_owned);
        let own = p["reserve_self"].as_str().map(str::to_owned);
        if review.as_str() == Some(&entry.review) {
            r.pinned = address;
            r.pinned_self = own;
            continue;
        }
        let txid = p["proposal_txid"].as_str().and_then(|s| s.parse().ok());
        // Existing books without reservation metadata keep the exclusive slot.
        for point in p["inputs"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or_else(conflict)?
        {
            r.blocked.insert(
                point
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(stale)?,
                txid,
            );
        }
        r.changes.extend(own);
        if let Some(address) = address {
            r.changes.insert(address);
        }
    }
    Ok(r)
}
impl Reservations {
    // Limit acceleration reads to reservations touching this specific option.
    // An empty array still means reserved when an old proposal lacks an ID.
    pub fn annotate(&self, option: &mut Value, points: impl Iterator<Item = OutPoint>) {
        let mut ids = BTreeSet::<bitcoin::Txid>::new();
        let mut held = false;
        for point in points {
            if let Some(id) = self.blocked.get(&point) {
                held = true;
                ids.extend(id);
            }
        }
        if held {
            option["reserved_by"] = json!(ids);
        }
    }

    pub fn check(&self, points: &[OutPoint]) -> Result<()> {
        if points.iter().any(|p| self.blocked.contains_key(p)) {
            return Err(conflict());
        }
        Ok(())
    }
    pub fn check_outputs(&self, wallet: &Wallet, psbt: &bitcoin::Psbt) -> Result<()> {
        if self.changes.is_empty() {
            return Ok(());
        }
        for out in &psbt.unsigned_tx.output {
            let addr = Address::from_script(&out.script_pubkey, wallet.network())
                .map_err(|_| invalid())?;
            if self.changes.contains(&addr.to_string()) {
                return Err(conflict());
            }
        }
        Ok(())
    }
    // Mark only the ephemeral BDK instance. Bound the search by the wallet's
    // discovery window. A saved draft keeps its address after earlier removals.
    pub fn change(&self, wallet: &mut Wallet, gap: u32) -> Result<Address> {
        self.fresh(wallet, gap, false).map(|p| p.0)
    }
    pub fn fresh(
        &self,
        wallet: &mut Wallet,
        gap: u32,
        pair: bool,
    ) -> Result<(Address, Option<Address>)> {
        let branch = KeychainKind::Internal;
        let ceiling = wallet
            .spk_index()
            .last_used_index(branch)
            .map_or(0, |i| i + 1)
            .saturating_add(gap)
            .min(1 << 31);
        let mut change = None;
        for _ in 0..=2 * LIMIT + 1 {
            let next = wallet.next_unused_address(branch);
            if next.index >= ceiling {
                return Err(conflict());
            }
            let address = next.address.to_string();
            let pin = if change.is_some() {
                &self.pinned_self
            } else {
                &self.pinned
            };
            if !self.changes.contains(&address) && pin.as_ref().is_none_or(|a| a == &address) {
                if let Some(first) = change {
                    return Ok((first, Some(next.address)));
                }
                if !pair {
                    return Ok((next.address, None));
                }
                change = Some(next.address);
            }
            wallet.mark_used(branch, next.index);
        }
        Err(conflict())
    }
}

fn project(entry: &Entry) -> Result<Value> {
    let progress = &entry.progress;
    let revision = &entry.revision;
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

    Ok(item)
}
pub(super) fn summary(conn: &Connection, profile: &str, id: &str) -> Result<Option<Value>> {
    entries(conn, profile, id)?.first().map(project).transpose()
}
fn seen(conn: &Connection, profile: &str, id: &str, txid: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM transactions
             WHERE wallet_id=? AND profile_id=? AND asset='BTC' AND external_id_kind='txid'
               AND external_id=? AND workspace_id=(SELECT workspace_id FROM profiles WHERE id=?))",
        params![id, profile, txid, profile],
        |r| r.get(0),
    )
    .map_err(database_error)
}

fn observed(conn: &Connection, profile: &str, id: &str, entry: &Entry) -> Result<Value> {
    let mut item = project(entry)?;
    let table = entry.table;
    let txid = match item.get("proposal_txid").and_then(Value::as_str) {
        Some(txid) => Some(txid.to_owned()),
        // Earlier progress records did not include the native SegWit txid.
        // Recover it only from a bounded partial, never re-create an intent
        // with today's wallet state.
        None => conn
            .query_row(
                &format!(
                    "SELECT partial FROM {table}
                 WHERE wallet_id=? AND profile_id=? AND revision=?
                 AND typeof(partial)='blob' AND length(partial) BETWEEN 1 AND 131072"
                ),
                params![id, profile, item["revision"].as_str()],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()
            .map_err(database_error)?
            .and_then(|bytes| bitcoin::Psbt::deserialize(&bytes).ok())
            .map(|p| p.unsigned_tx.compute_txid().to_string()),
    };
    if let Some(txid) = txid {
        if seen(conn, profile, id, &txid)? {
            item["observed"] = json!(true);
        }
    }

    if item["observed"] != true {
        let (blocked, ids) = conflicts(conn, profile, id, &entry.progress)?;
        if blocked {
            item["conflict"] = json!(true);
            item["conflict_txids"] = json!(ids);
        }
    }
    Ok(item)
}

fn competing(conn: &Connection, profile: &str, id: &str, p: &Value) -> Result<bool> {
    Ok(conflicts(conn, profile, id, p)?.0)
}

// Malformed local evidence must still block resuming, but is never display text.
fn conflicts(
    conn: &Connection,
    profile: &str,
    id: &str,
    p: &Value,
) -> Result<(bool, BTreeSet<bitcoin::Txid>)> {
    let mut ids = BTreeSet::new();
    let mut blocked = false;
    let Some(inputs) = p["inputs"].as_array() else {
        return Ok((blocked, ids));
    };
    if inputs.len() > 128 {
        return Err(stale());
    }
    let mut q=conn.prepare_cached("SELECT spent_by FROM wallet_utxos WHERE profile_id=? AND wallet_id=? AND asset='BTC' AND chain='bitcoin' AND outpoint=? AND spent_by IS NOT NULL").map_err(database_error)?;
    for point in inputs {
        let spent = q
            .query_map(
                params![profile, id, point.as_str().ok_or_else(stale)?],
                |row| row.get::<_, String>(0),
            )
            .map_err(database_error)?;
        for by in spent {
            let txid = by.map_err(database_error)?;
            if p["proposal_txid"] != txid
                && !(matches!(p["fee_bump"]["method"].as_str(), Some("rbf" | "cancel"))
                    && p["fee_bump"]["txid"] == txid)
            {
                blocked = true;
                if let Ok(id) = txid.parse::<bitcoin::Txid>() {
                    ids.insert(id);
                }
            }
        }
    }
    Ok((blocked, ids))
}

// The bell never receives partial signatures, addresses, amounts or key identities.
// Page both proposal slots together, before loading progress or inspecting spent inputs.
pub(super) fn inbox(conn: &Connection, args: &Value) -> Result<Value> {
    let ctx = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&ctx, "profile_id").ok_or_else(stale)?);
    let workspace = py_str(get(&ctx, "workspace_id").ok_or_else(stale)?);
    let offset = args["offset"]
        .as_u64()
        .filter(|n| *n <= i32::MAX as u64)
        .ok_or_else(invalid)?;
    let mut tables = Vec::new();
    for (group, table) in [
        (BITCOIN_PROPOSALS, "bitcoin_proposals"),
        (BITCOIN_WORKSPACE, "bitcoin_pending"),
    ] {
        if optional::present(conn, group).map_err(|e| AppError::new(e.code, e.message))? {
            tables.push(format!("SELECT q.wallet_id,q.revision,q.rowid AS seq,'{table}' AS slot FROM {table} q JOIN wallets w ON w.id=q.wallet_id AND w.profile_id=q.profile_id WHERE w.workspace_id=?1 AND q.profile_id=?2"));
        }
    }
    let mut items = Vec::new();
    let mut count = 0i64;
    if !tables.is_empty() {
        let query = tables.join(" UNION ALL ");
        count = conn
            .query_row(
                &format!("SELECT count(*) FROM ({query})"),
                params![workspace, profile],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        let mut stmt=conn.prepare(&format!("SELECT wallet_id,revision,slot FROM ({query}) ORDER BY wallet_id,slot,seq LIMIT 6 OFFSET ?3")).map_err(database_error)?;
        let mut rows = stmt
            .query(params![workspace, profile, offset as i64])
            .map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            let id: String = row.get(0).map_err(database_error)?;
            let revision: String = row.get(1).map_err(database_error)?;
            let slot: String = row.get(2).map_err(database_error)?;
            let table = if slot == "bitcoin_pending" {
                "bitcoin_pending"
            } else {
                "bitcoin_proposals"
            };
            let raw:String=conn.query_row(&format!("SELECT progress FROM {table} WHERE wallet_id=? AND profile_id=? AND revision=?"),params![id,profile,revision],|r|r.get(0)).map_err(database_error)?;
            let item = observed(
                conn,
                &profile,
                &id,
                &Entry {
                    table,
                    revision: revision.clone(),
                    review: String::new(),
                    progress: serde_json::from_str(&raw).map_err(|_| stale())?,
                },
            )?;
            items.push(json!({"wallet":id,"revision":revision,"signed":item["signed_count"].as_u64(),"required":item["required"].as_u64(),"observed":item["observed"]==true,"conflict":item["conflict"]==true}));
        }
    }
    let mut tracked = Vec::new();
    if let Some(sent) = args["sent"].as_array() {
        if sent.len() > 32 {
            return Err(invalid());
        }
        for entry in sent {
            let wallet = entry["wallet"].as_str().ok_or_else(invalid)?;
            let txid = entry["txid"].as_str().ok_or_else(invalid)?;
            // An ambiguous local match must not mark a submission confirmed or
            // navigate the user to an arbitrary row.
            let found = conn
                .query_row(
                    "SELECT min(id), min(confirmed_at IS NOT NULL) FROM transactions
                 WHERE workspace_id=? AND profile_id=? AND wallet_id=? AND asset='BTC'
                   AND external_id_kind='txid' AND external_id=? HAVING count(*)=1",
                    params![workspace, profile, wallet, txid],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
                )
                .optional()
                .map_err(database_error)?;
            tracked.push(found.map(|(id, confirmed)| json!({"id":id,"confirmed":confirmed})));
        }
    }
    Ok(json!({"items":items,"count":count,"tracked":tracked}))
}

pub(super) fn for_wallet(conn: &Connection, profile: &str, id: &str) -> Result<Option<Value>> {
    let rows = entries(conn, profile, id)?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let mut head = observed(conn, profile, id, first)?;
    if rows.len() > 1 {
        head["others"] = json!(rows[1..]
            .iter()
            .map(|e| observed(conn, profile, id, e))
            .collect::<Result<Vec<_>>>()?);
    }
    Ok(Some(head))
}
pub(super) fn held(conn: &Connection, profile: &str, id: &str) -> Result<Value> {
    let mut held = serde_json::Map::new();
    for row in entries(conn, profile, id)? {
        if let Some(inputs) = row.progress["inputs"].as_array() {
            for p in inputs {
                let reservation = row.progress["proposal_txid"]
                    .as_str()
                    .and_then(|s| s.parse::<bitcoin::Txid>().ok())
                    .map_or(json!(true), |txid| json!(txid));
                held.insert(p.as_str().ok_or_else(stale)?.to_owned(), reservation);
            }
        }
    }
    Ok(Value::Object(held))
}

fn load_saved(conn: &Connection, profile: &str, id: &str, e: &Entry) -> Result<Value> {
    let table = e.table;
    let (raw,partial):(String,Option<Vec<u8>>)=conn.query_row(
        &format!("SELECT proposal,partial FROM {table} WHERE wallet_id=? AND profile_id=? AND revision=?"),
        params![id,profile,e.revision],|r|Ok((r.get(0)?,r.get(1)?))
    ).map_err(database_error)?;
    let proposal: Value = serde_json::from_str(&raw).map_err(|_| stale())?;
    if proposal["wallet"] != id || proposal["review_id"] != e.review {
        return Err(stale());
    }
    Ok(json!({"proposal":proposal,"previous":partial}))
}

pub(super) fn dispatch(
    conn: &Connection,
    profile: &str,
    id: &str,
    action: &str,
    args: &Value,
) -> Result<Value> {
    let rows = entries(conn, profile, id)?;
    let saved = rows.iter().find(|r| args["revision"] == r.revision);
    if saved.is_none()
        && (!args["revision"].is_null()
            || action != "queue"
            || rows.len() >= LIMIT
            || rows
                .iter()
                .any(|r| args["proposal"]["review_id"] == r.review))
    {
        return Err(stale());
    }
    let table = saved.map(|r| r.table).unwrap_or_else(|| {
        if rows.iter().any(|r| r.table == "bitcoin_proposals") {
            "bitcoin_pending"
        } else {
            "bitcoin_proposals"
        }
    });
    if action == "discard" {
        if conn
            .execute(
                &format!("DELETE FROM {table} WHERE wallet_id=? AND profile_id=? AND revision=?"),
                params![id, profile, args["revision"].as_str().ok_or_else(stale)?],
            )
            .map_err(database_error)?
            != 1
        {
            return Err(stale());
        }
        return Ok(
            json!({"wallet":id,"discarded":true,"queued":for_wallet(conn,profile,id)?,"held":held(conn,profile,id)?}),
        );
    }
    let mut candidate = json!({});
    if let Some(old) = saved {
        if competing(conn, profile, id, &old.progress)? {
            return Err(stale());
        }
        candidate = load_saved(conn, profile, id, old)?;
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
        let mut resumed = review;
        resumed["revision"] = args["revision"].clone();
        return Ok(resumed);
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

    progress["inputs"] = review["outpoints"].clone();
    progress["reserve"] = review["reserved_change"].clone();
    if let Some(own) = review.get("self_spend") {
        progress["reserve_self"] = own["address"].clone();
    }
    let group = if table == "bitcoin_pending" {
        BITCOIN_WORKSPACE
    } else {
        BITCOIN_PROPOSALS
    };
    optional::ensure(conn, group).map_err(|e| AppError::new(e.code, e.message))?;
    let changed=if let Some(old)=saved{
        conn.execute(&format!("UPDATE {table} SET revision=lower(hex(randomblob(16))),progress=?,partial=? WHERE wallet_id=? AND profile_id=? AND review_id=? AND revision=?"),
        params![progress.to_string(),partial,id,profile,old.review,old.revision])
    }else{
        conn.execute(&format!("INSERT INTO {table}(wallet_id,profile_id,review_id,revision,proposal,progress,partial) VALUES(?,?,?,lower(hex(randomblob(16))),?,?,?)"),
            params![id,profile,review["review_id"].as_str(),proposal.to_string(),progress.to_string(),partial])
    }.map_err(database_error)?;
    if changed != 1 {
        return Err(stale());
    }
    let rows = entries(conn, profile, id)?;
    let entry = rows
        .iter()
        .find(|r| review["review_id"] == r.review)
        .ok_or_else(stale)?;
    let mut queued = project(entry)?;
    if rows.len() > 1 {
        queued["others"] = json!(rows
            .iter()
            .filter(|r| r.review != entry.review)
            .map(|r| observed(conn, profile, id, r))
            .collect::<Result<Vec<_>>>()?);
    }
    Ok(json!({"wallet":id,"queued":queued,"held":held(conn,profile,id)?}))
}
