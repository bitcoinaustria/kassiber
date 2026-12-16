//! Optional private wallet observations. Mutations address one account and
//! never accept a replacement history, except a first, marked legacy import.
use super::*;
use crate::draft::checks::{Check, Edit, Log};
use optional::BITCOIN_CHECKS;

const LIMIT: usize = 512 * 1024;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn read(
    conn: &Connection,
    wallet: &str,
    profile: &str,
    account: &str,
) -> Result<Option<(String, Log)>> {
    if !optional::present(conn, BITCOIN_CHECKS).map_err(|e| AppError::new(e.code, e.message))? {
        return Ok(None);
    }
    let row: Option<(String, String)> = conn.query_row(
        "SELECT revision, history FROM bitcoin_wallet_checks WHERE wallet_id=? AND profile_id=?",
        params![wallet,profile], |r| Ok((r.get(0)?,r.get(1)?))
    ).optional().map_err(database_error)?;
    let Some((revision, raw)) = row else {
        return Ok(None);
    };
    if raw.len() > LIMIT {
        return Err(stale());
    }
    let log: Log = serde_json::from_str(&raw).map_err(|_| stale())?;
    if !log.valid(account) {
        return Err(stale());
    }
    Ok(Some((revision, log)))
}

pub(super) fn exports(conn: &Connection, r: &Roster) -> Result<bool> {
    Ok(read(conn, &r.wallet, &r.profile, &r.snapshot.account_id)?.is_some_and(|(_, l)| l.exports))
}

// Only the private roster gets the complete log. An address view gets the
// last comparison for this location, without key IDs or other addresses.
pub(in crate::draft) fn attach(
    conn: &Connection,
    wallet: &str,
    profile: &str,
    snapshot: &WalletPolicySnapshot,
    out: &mut Value,
    location: Option<(u8, u32)>,
) -> Result<()> {
    let Some((revision, mut log)) = read(conn, wallet, profile, &snapshot.account_id)? else {
        return Ok(());
    };
    if let Some(pair) = location {
        if log.policy != snapshot.policy_id && log.tracking() {
            out["checks_policy_changed"] = json!(true);
        }
        log.metadata.clear();
        let event = log.events.into_iter().enumerate().rev().find(
            |(_, e)| matches!(e.check,Check::Address{branch,index,..} if (branch,index)==pair),
        );
        log.imported = usize::from(event.as_ref().is_some_and(|(i, _)| *i < log.imported));
        log.events = event.into_iter().map(|(_, e)| e).collect();
    }
    out["checks_revision"] = json!(revision);
    out["checks_history"] = json!(log);
    Ok(())
}

pub(super) fn update(conn: &Connection, args: &Value, pro: bool) -> Result<Value> {
    let fields = args.as_object().ok_or_else(invalid)?;
    if fields.len() != 6 || !fields.contains_key("revision") {
        return Err(invalid());
    }
    let wallet = args["wallet"].as_str().ok_or_else(invalid)?;
    let edit: Edit = serde_json::from_value(args["edit"].clone()).map_err(|_| invalid())?;
    let tx = kassiber_store::write_transaction(conn).map_err(database_error)?;
    let r = Roster::configuration(&tx, wallet)?;
    let account = &r.snapshot.account_id;
    if args["account"] != *account || args["policy"] != r.policy {
        return Err(stale());
    }
    let previous = read(&tx, wallet, &r.profile, account)?;
    let revision = previous.as_ref().map(|(rev, _)| rev);
    // Appends use the latest state under the writer lock. Settings, imports
    // and deletion must still target the exact revision the user saw.
    if !matches!(
        edit,
        Edit::Export { .. } | Edit::Address { .. } | Edit::Signer { .. } | Edit::Observe
    ) && args["revision"] != json!(revision)
    {
        return Err(stale());
    }
    let mut out = json!({"wallet":wallet,"account_id":account,"policy_id":r.policy});
    if matches!(edit, Edit::Clear) {
        if previous.is_none() {
            return Err(stale());
        }
        tx.execute(
            "DELETE FROM bitcoin_wallet_checks WHERE wallet_id=? AND profile_id=?",
            params![wallet, r.profile],
        )
        .map_err(database_error)?;
        tx.commit().map_err(database_error)?;
        return Ok(out);
    }
    let fresh = previous.is_none();
    let mut log = previous
        .map(|(_, l)| l)
        .unwrap_or_else(|| Log::new(account, &r.policy));
    let time = now();
    if let Edit::Import(mut imported) = edit {
        if !fresh || !imported.valid(account) {
            return Err(stale());
        }
        imported.imported = imported.events.len();
        log = imported;
        log.observe(&r.policy, time).ok_or_else(stale)?;
    } else {
        if matches!(edit, Edit::Observe) && (fresh || log.policy == r.policy || !log.tracking()) {
            return Err(stale());
        }
        log.observe(&r.policy, time).ok_or_else(stale)?;
        match edit {
            Edit::Observe => {}
            Edit::Exports(on) => log.exports = on,
            Edit::Export { format, channel } if log.exports => {
                log.push(Check::Export { format, channel }, time)
            }
            Edit::Metadata { key, value } if r.snapshot.key_ids.contains(&key) && value.valid() => {
                if value == Default::default() {
                    log.metadata.remove(&key);
                } else {
                    log.metadata.insert(key, value);
                }
            }
            Edit::Address {
                branch,
                index,
                device,
            } if pro && branch <= 1 && index < 1 << 31 => {
                log.push(
                    Check::Address {
                        branch,
                        index,
                        device,
                    },
                    time,
                );
            }
            #[cfg(feature = "pro")]
            Edit::Signer {
                fingerprint,
                nonce,
                signature,
                usb,
                utc,
            } if pro && utc > 0 && utc <= time => {
                // Recheck the proof on save. Only the derived key ID, method
                // and verification time are eligible for storage.
                let verified = health::check(
                    &tx,
                    &json!({"action":"health","wallet":wallet,"policy":r.policy,"fingerprint":fingerprint,"nonce":nonce,"signature":signature}),
                )?;
                if verified["verified"] != true {
                    return Err(stale());
                }
                let key = r.identity()["keys"][&fingerprint]
                    .as_str()
                    .ok_or_else(stale)?
                    .to_owned();
                log.push(Check::Signer { key, usb }, utc);
            }
            _ => return Err(invalid()),
        }
    }
    let raw = serde_json::to_string(&log).map_err(|_| invalid())?;
    if !log.valid(account) || raw.len() > LIMIT {
        return Err(invalid());
    }
    optional::ensure(&tx, BITCOIN_CHECKS).map_err(|e| AppError::new(e.code, e.message))?;
    let revision: String = tx
        .query_row(
            "INSERT INTO bitcoin_wallet_checks(wallet_id,profile_id,revision,history)
         VALUES(?1,?2,lower(hex(randomblob(16))),?3)
         ON CONFLICT(wallet_id) DO UPDATE SET revision=excluded.revision,history=excluded.history
         WHERE profile_id=excluded.profile_id RETURNING revision",
            params![wallet, r.profile, raw],
            |row| row.get(0),
        )
        .map_err(database_error)?;
    tx.commit().map_err(database_error)?;
    out["checks_revision"] = json!(revision);
    out["checks_history"] = json!(log);
    Ok(out)
}
