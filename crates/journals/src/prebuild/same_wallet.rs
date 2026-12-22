//! Coins count once (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
//! Two wallets that are one but could not join keep their transactions. Of
//! each transaction both have, one copy counts. The other is excluded with an
//! audited edit, and comes back by itself when its counterpart goes away.
use super::overlap::{conflict, set_excluded};
use super::sources::{rows, text};
use crate::Refusal;
use kassiber_store::rusqlite::Connection;
use kassiber_wallets::COPY_REASON;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Why row `t` is excluded, by the last word on it.
pub(crate) const EXCLUDED_BY: &str = "coalesce((SELECT e.reason FROM transaction_edit_events e \
    JOIN transaction_edit_fields f ON f.event_id=e.id AND f.field='excluded' \
    WHERE e.transaction_id=t.id ORDER BY e.rowid DESC LIMIT 1),'')";

/// Brings the exclusions in line with what the book holds now, and says how
/// many changed.
pub(super) fn count_once(
    conn: &Connection,
    profile: &str,
    clock: &mut impl FnMut() -> Result<String, Refusal>,
    identity: &mut impl FnMut() -> Result<String, Refusal>,
) -> Result<Option<Value>, Refusal> {
    let excluded = |mine: bool| -> Result<BTreeSet<String>, Refusal> {
        let test = if mine { "=" } else { "<>" };
        Ok(rows(
            conn,
            &format!(
                "SELECT t.id FROM transactions t WHERE t.profile_id=? AND t.excluded<>0
                 AND {EXCLUDED_BY}{test}?"
            ),
            [profile, COPY_REASON],
        )?
        .iter()
        .map(|row| text(&row["id"]))
        .collect())
    };
    let (now, theirs) = (excluded(true)?, excluded(false)?);
    let mut wanted = BTreeSet::new();
    for twin in kassiber_wallets::copies(conn, profile).map_err(super::app)? {
        // Without both copies nothing is counted twice: the owner left one
        // out, or a third wallet already has the original.
        let gone = |ids: &[String]| {
            ids.iter()
                .any(|id| theirs.contains(id) || wanted.contains(id))
        };
        if gone(&twin.kept) || gone(&twin.copy) {
            continue;
        }
        let reviewed = |ids: &[String]| -> Result<bool, Refusal> {
            for id in ids {
                if conflict(conn, profile, id)?.is_some() {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        // A reviewed copy stays, so its review keeps its evidence.
        let copy = if reviewed(&twin.copy)? && !reviewed(&twin.kept)? {
            twin.kept
        } else {
            twin.copy
        };
        wanted.extend(copy);
    }
    let (mut left_out, mut restored) = (0, 0);
    for id in wanted.difference(&now) {
        set_excluded(conn, profile, id, true, COPY_REASON, clock, identity)?;
        left_out += 1;
    }
    for id in now.difference(&wanted) {
        set_excluded(conn, profile, id, false, COPY_REASON, clock, identity)?;
        restored += 1;
    }
    if !wanted.is_empty() {
        one_owner(conn, profile)?;
    }
    Ok((left_out + restored > 0).then(|| json!({"left_out": left_out, "restored": restored})))
}

/// An address has one owner. Where a file's coin list names one that the other
/// wallet's keys watch, the list gives way: the keys show the same coins, and
/// the next read of the file lists them again. Without its list the wallet
/// shows its book balance.
fn one_owner(conn: &Connection, profile: &str) -> Result<(), Refusal> {
    let twins: BTreeSet<(String, String)> = kassiber_wallets::duplicate_wallets(conn, profile)
        .map_err(super::app)?
        .iter()
        .filter(|double| double["certain"] == true)
        .map(|double| (text(&double["wallet_id"]), text(&double["same_as_id"])))
        .collect();
    let mut given = BTreeMap::<String, BTreeSet<String>>::new();
    for ((_, _, script), owners) in super::sources::index(conn, profile)?.groups {
        for listed in owners.iter().filter(|o| o.source == "inventory") {
            let twin = |other: &str| {
                let pair = |a: &str, b: &str| twins.contains(&(a.to_owned(), b.to_owned()));
                pair(&listed.wallet, other) || pair(other, &listed.wallet)
            };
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
