//! Pro-only local preferences. Never wallet ownership, tax labels or signing evidence.
use super::*;
use kassiber_store::optional::{self, BITCOIN_WORKSPACE};
use std::collections::BTreeSet;

pub(super) fn read(conn: &Connection, profile: &str, id: &str) -> Result<Value> {
    Ok(load(conn, profile, id)?.0)
}

// Earlier Pro previews could restrict payments to saved addresses. Keep those
// targets private to transaction checks, even on a book with that rule enabled.
pub(super) fn load(
    conn: &Connection,
    profile: &str,
    id: &str,
) -> Result<(Value, BTreeSet<String>)> {
    let mut allowed = BTreeSet::new();
    let mut state =
        json!({"revision":0,"address":{},"coin":{},"collection":{},"note":{},"policy":{}});
    if !optional::present(conn, BITCOIN_WORKSPACE).map_err(|e| AppError::new(e.code, e.message))? {
        return Ok((state, allowed));
    }
    let mut stmt = conn
        .prepare(
            "SELECT kind,subject,detail,revision FROM bitcoin_workspace_events
         WHERE wallet_id=?1 AND profile_id=?2 AND revision IN (
            SELECT MAX(revision) FROM bitcoin_workspace_events
            WHERE wallet_id=?1 AND profile_id=?2 GROUP BY kind,subject
         ) ORDER BY revision",
        )
        .map_err(database_error)?;
    let mut rows = stmt.query(params![id, profile]).map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let kind: String = row.get(0).map_err(database_error)?;
        let key: String = row.get(1).map_err(database_error)?;
        let raw: String = row.get(2).map_err(database_error)?;
        let v: Value = serde_json::from_str(&raw).map_err(|_| stale())?;
        state["revision"] = json!(row.get::<_, i64>(3).map_err(database_error)?);
        if kind == "contact" {
            if v.is_object() {
                allowed.insert(key);
            }
            continue;
        }
        let map = state[&kind].as_object_mut().ok_or_else(stale)?;
        if v.is_null() {
            map.remove(&key);
        } else {
            map.insert(key, v);
        }
    }
    Ok((state, allowed))
}
pub(super) fn locked(state: &Value, op: &str) -> bool {
    let coin = &state["coin"][op];
    coin["locked"] == true
        || state["collection"][coin["tag"].as_str().unwrap_or("")]["locked"] == true
}

pub(super) fn enforce(
    state: &Value,
    allowed: &BTreeSet<String>,
    wallet: &Wallet,
    psbt: &bitcoin::Psbt,
    total: u64,
) -> Result<()> {
    let policy = &state["policy"]["send"];
    let mut debit = total;
    for out in &psbt.unsigned_tx.output {
        if wallet.is_mine(out.script_pubkey.clone()) {
            debit = debit.checked_sub(out.value.to_sat()).ok_or_else(stale)?;
        } else if policy["allowlist"] == true {
            let address = Address::from_script(&out.script_pubkey, wallet.network())
                .map_err(|_| invalid())?;
            if !allowed.contains(&address.to_string()) {
                return Err(rule());
            }
        }
    }
    if policy["limit"].as_u64().is_some_and(|max| debit > max) {
        return Err(rule());
    }
    Ok(())
}
fn rule() -> AppError {
    AppError::new(
        "draft_policy",
        "Check the local spending rules and transaction limit including the fee.",
    )
}
pub(super) fn update(
    conn: &Connection,
    profile: &str,
    id: &str,
    network: &str,
    instance: Option<&str>,
    args: &Value,
) -> Result<Value> {
    let state = read(conn, profile, id)?;
    if state["revision"] != args["revision"] {
        return Err(stale());
    }
    let mut revision = state["revision"].as_i64().ok_or_else(stale)?;
    let kind = args["kind"].as_str().ok_or_else(invalid)?;
    let keys = args["subjects"]
        .as_array()
        .filter(|v| {
            !v.is_empty() && v.len() <= payment::MAX_INPUTS && (kind == "coin" || v.len() == 1)
        })
        .ok_or_else(invalid)?;
    let detail = &args["detail"];
    let wallet = matches!(kind, "coin" | "address")
        .then(|| setup::synced(conn, profile, id, network, instance))
        .transpose()?;
    let held = queue::held(conn, profile, id)?;
    optional::ensure(conn, BITCOIN_WORKSPACE).map_err(|e| AppError::new(e.code, e.message))?;
    let mut unique = std::collections::BTreeSet::new();
    for key in keys {
        let subject = key.as_str().ok_or_else(invalid)?;
        if !unique.insert(subject) {
            return Err(invalid());
        }
        let value = match kind {
            "address" => {
                let (branch, chain, index) = setup::location(detail)?;
                let wallet = wallet.as_ref().ok_or_else(stale)?;
                if subject != format!("{branch}/{index}")
                    || wallet.peek_address(chain, index).address.to_string() != detail["address"]
                    || detail["network"] != network
                {
                    return Err(stale());
                }
                let label = detail["label"]
                    .as_str()
                    .filter(|v| {
                        v.chars().count() <= 120
                            && !v.chars().any(|c| {
                                c.is_control()
                                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                            })
                    })
                    .ok_or_else(invalid)?
                    .trim();
                if label.is_empty() {
                    Value::Null
                } else {
                    json!({"address":detail["address"],"label":label})
                }
            }
            "coin" => {
                let p = subject.parse::<OutPoint>().map_err(|_| invalid())?;
                if p.to_string() != subject
                    || !held[subject].is_null()
                    || wallet.as_ref().ok_or_else(stale)?.get_utxo(p).is_none()
                {
                    return Err(stale());
                }
                let mut coin = state["coin"][subject].clone();
                if let Some(lock) = detail.get("locked") {
                    coin["locked"] = json!(lock.as_bool().ok_or_else(invalid)?);
                }
                if let Some(tag) = detail.get("tag") {
                    coin["tag"] = json!(signers::name(tag)?);
                }
                if coin["locked"] != true && coin["tag"].as_str().unwrap_or("").is_empty() {
                    Value::Null
                } else {
                    coin
                }
            }
            "collection" if signers::name(key)? == subject => {
                let color = detail["color"]
                    .as_u64()
                    .filter(|n| *n < 5)
                    .ok_or_else(invalid)?;
                json!({"locked":detail["locked"].as_bool().ok_or_else(invalid)?,"color":color})
            }
            "note" => {
                let review = build(conn, &args["proposal"], false)?;
                if review["wallet"] != id || review["proposal_txid"] != subject {
                    return Err(stale());
                }
                let note = detail["text"]
                    .as_str()
                    .filter(|v| {
                        v.chars().count() <= 240
                            && !v.chars().any(|c| {
                                c.is_control()
                                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                            })
                    })
                    .ok_or_else(invalid)?
                    .trim();
                if let Some(tag) = detail.get("change") {
                    let tag = signers::name(tag)?;
                    if !review["change"].is_string() || review["change_sat"] == 0 {
                        return Err(invalid());
                    }
                    let psbt = signatures::decode(&review["psbt"])?;
                    let index = psbt
                        .unsigned_tx
                        .output
                        .len()
                        .checked_sub(1)
                        .ok_or_else(invalid)?;
                    let change = Address::from_script(
                        &psbt.unsigned_tx.output[index].script_pubkey,
                        bdk_state::network(network)?,
                    )
                    .map_err(|_| stale())?;
                    if change.to_string() != review["change"] {
                        return Err(stale());
                    }
                    let outpoint = format!("{subject}:{index}");
                    let mut coin = state["coin"][&outpoint].clone();
                    coin["tag"] = json!(tag);
                    revision = revision.checked_add(1).ok_or_else(stale)?;
                    conn.execute("INSERT INTO bitcoin_workspace_events(wallet_id,profile_id,revision,kind,subject,detail) VALUES(?,?,?,'coin',?,?)",params![id,profile,revision,outpoint,coin.to_string()]).map_err(database_error)?;
                }
                if note.is_empty() {
                    Value::Null
                } else {
                    json!(note)
                }
            }
            "policy" if subject == "send" => {
                let restricted = state["policy"]["send"]["allowlist"] == true;
                let clear = detail.get("clear_restriction");
                if detail.get("limit").is_none()
                    || clear.is_some_and(|v| !restricted || v != true)
                    || detail
                        .as_object()
                        .ok_or_else(invalid)?
                        .keys()
                        .any(|k| !matches!(k.as_str(), "limit" | "clear_restriction"))
                {
                    return Err(invalid());
                }
                let limit = if detail["limit"].is_null() {
                    None
                } else {
                    Some(
                        detail["limit"]
                            .as_u64()
                            .filter(|n| *n > 0 && *n <= Amount::MAX_MONEY.to_sat())
                            .ok_or_else(invalid)?,
                    )
                };
                let mut policy = json!({"limit":limit});
                if restricted && clear.is_none() {
                    policy["allowlist"] = json!(true);
                }
                policy
            }
            _ => return Err(invalid()),
        };
        revision = revision.checked_add(1).ok_or_else(stale)?;
        conn.execute("INSERT INTO bitcoin_workspace_events(wallet_id,profile_id,revision,kind,subject,detail) VALUES(?,?,?,?,?,?)",params![id,profile,revision,kind,subject,value.to_string()]).map_err(database_error)?;
    }
    let next = read(conn, profile, id)?;
    if next.to_string().len() > 512 * 1024 {
        return Err(invalid());
    }
    Ok(json!({"wallet":id,"workspace":next}))
}
