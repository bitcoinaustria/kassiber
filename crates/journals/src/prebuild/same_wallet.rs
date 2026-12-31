//! Coins count once (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
//! Two wallets that are one but could not join keep their transactions. Of
//! each transaction both have, one copy counts. The other is excluded with an
//! audited edit, and comes back by itself when its counterpart goes away.
use super::overlap::{record_edit, set_excluded, Why};
use super::sources::{rows, text};
use crate::Refusal;
use kassiber_store::rusqlite::Connection;
use kassiber_wallets::{
    edit_of, Carry, CARRY_REASON, COPY_REASON, EXCLUDED_BY, KIND, KIND_REASON, KIND_SQL, PRICE,
    QUOTE,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Brings the exclusions in line with what the book holds now, and says how
/// many changed.
pub(super) fn count_once(
    conn: &Connection,
    profile: &str,
    clock: &mut impl FnMut() -> Result<String, Refusal>,
    identity: &mut impl FnMut() -> Result<String, Refusal>,
) -> Result<Option<Value>, Refusal> {
    let now: BTreeSet<String> = rows(
        conn,
        &format!(
            "SELECT t.id FROM transactions t WHERE t.profile_id=? AND t.excluded<>0
             AND {EXCLUDED_BY}=?"
        ),
        [profile, COPY_REASON],
    )?
    .iter()
    .map(|row| text(&row["id"]))
    .collect();
    let counted = kassiber_wallets::counted(conn, profile).map_err(super::app)?;
    let wanted: BTreeSet<String> = counted.copies.keys().cloned().collect();
    let (mut left_out, mut restored) = (0, 0);
    for id in wanted.difference(&now) {
        // Naming the rows it repeats is the proof for later runs, whatever
        // becomes of the coins.
        let why = Why {
            reason: COPY_REASON,
            of: &counted.copies[id],
        };
        set_excluded(conn, profile, id, true, why, clock, identity)?;
        left_out += 1;
    }
    for id in now.difference(&wanted) {
        let why = Why {
            reason: COPY_REASON,
            of: &[],
        };
        set_excluded(conn, profile, id, false, why, clock, identity)?;
        restored += 1;
    }
    for fact in &counted.carry {
        carry(conn, profile, fact, clock, identity)?;
    }
    let carried = counted.carry.len();
    if !wanted.is_empty() {
        one_owner(conn, profile, &counted.wallets)?;
    }
    Ok((left_out + restored + carried > 0)
        .then(|| json!({"left_out": left_out, "restored": restored, "carried": carried})))
}

/// Carry facts to or from a transaction this import wrote before sealing
/// the receipt. A longer imported history can become the counted copy.
/// Leave unrelated repairs to the separate journal refresh.
pub fn carry_import_facts(
    lock: &kassiber_store::WriteLock<'_>,
    profile: &str,
    trace: &kassiber_wallets::inbox::trace::Trace,
    sources: &impl kassiber_transfers::Sources,
) -> Result<(), Refusal> {
    let written = trace.transaction_rows().map_err(super::app)?;
    if written.is_empty() {
        return Ok(());
    }
    let counted = kassiber_wallets::counted(lock, profile).map_err(super::app)?;
    let mut row = lock.prepare_cached("SELECT rowid FROM transactions WHERE id=?")?;
    let mut touched =
        |id: &str| row.query_row([id], |r| Ok(written.contains(&r.get::<_, i64>(0)?)));
    for fact in &counted.carry {
        if touched(&fact.from)? || touched(&fact.to)? {
            carry(
                lock,
                profile,
                fact,
                &mut || sources.now(lock).map_err(super::app),
                &mut || sources.uuid(lock).map_err(super::app),
            )?;
        }
    }
    Ok(())
}

/// Puts what the owner or a file stated on a copy on the row that counts.
fn carry(
    conn: &Connection,
    profile: &str,
    new: &Carry,
    clock: &mut impl FnMut() -> Result<String, Refusal>,
    identity: &mut impl FnMut() -> Result<String, Refusal>,
) -> Result<(), Refusal> {
    let (sql, before) = match new.fact {
        PRICE | QUOTE => (kassiber_wallets::price_sql(), String::new()),
        KIND => (KIND_SQL.to_owned(), String::new()),
        fact => (
            format!(
                "UPDATE transactions SET {fact}=(SELECT {fact} FROM transactions WHERE id=?1) WHERE id=?2"
            ),
            conn.query_row(
                &format!("SELECT coalesce(cast({fact} AS text),'') FROM transactions WHERE id=?"),
                [&new.to],
                |r| r.get(0),
            )?,
        ),
    };
    let (given, fact, reason) = match new.fact {
        KIND => (&new.value, "kind_override", KIND_REASON),
        fact => (&new.from, fact, CARRY_REASON),
    };
    conn.execute(&sql, [given, &new.to])?;
    let tx = rows(
        conn,
        "SELECT id,wallet_id,external_id,occurred_at FROM transactions WHERE id=?",
        [&new.to],
    )?
    .remove(0);
    let (field, after) = edit_of(fact, &new.value);
    let edit = [(field.as_str(), edit_of(fact, &before).1, after)];
    let why = Why {
        reason,
        of: std::slice::from_ref(&new.from),
    };
    record_edit(conn, profile, &tx, why, &edit, clock, identity)?;
    Ok(())
}

/// An address has one owner. Where a file's coin list names one that the other
/// wallet's keys watch, the list gives way: the keys show the same coins, and
/// the next read of the file lists them again. Without its list the wallet
/// shows its book balance.
fn one_owner(
    conn: &Connection,
    profile: &str,
    wallets: &[BTreeSet<String>],
) -> Result<(), Refusal> {
    let mut given = BTreeMap::<String, BTreeSet<String>>::new();
    for ((_, _, script), owners) in super::sources::index(conn, profile)?.groups {
        for listed in owners.iter().filter(|o| o.source == "inventory") {
            let one = wallets.iter().find(|one| one.contains(&listed.wallet));
            let twin =
                |other: &String| *other != listed.wallet && one.is_some_and(|w| w.contains(other));
            if owners
                .iter()
                .any(|other| other.source == "descriptor_config" && twin(&other.wallet))
            {
                given
                    .entry(listed.wallet.clone())
                    .or_default()
                    .insert(script.clone());
            }
        }
    }
    for (wallet, scripts) in given {
        for coin in rows(
            conn,
            "SELECT id,address,script_pubkey FROM wallet_utxos WHERE profile_id=? AND wallet_id=?",
            [profile, &wallet],
        )? {
            let script = Some(text(&coin["script_pubkey"]).to_lowercase())
                .filter(|script| !script.is_empty())
                .or_else(|| {
                    kassiber_wallets::config::bitcoin_address_script(&text(&coin["address"]))
                });
            if script.is_some_and(|script| scripts.contains(&script)) {
                conn.execute("DELETE FROM wallet_utxos WHERE id=?", [text(&coin["id"])])?;
            }
        }
        conn.execute(
            "DELETE FROM wallet_utxo_refreshes WHERE profile_id=? AND wallet_id=?",
            [profile, &wallet],
        )?;
    }
    Ok(())
}
