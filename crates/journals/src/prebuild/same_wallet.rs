//! Coins count once (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
//! Two wallets that are one but could not join keep their transactions. Of
//! each transaction both have, one copy counts. The other is excluded with an
//! audited edit, and comes back by itself when its counterpart goes away.
use super::overlap::set_excluded;
use super::sources::{rows, text};
use crate::Refusal;
use kassiber_store::rusqlite::Connection;
use kassiber_wallets::{CARRY_REASON, COPY_REASON, EXCLUDED_BY};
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
    let wanted = &counted.copies;
    let (mut left_out, mut restored) = (0, 0);
    for id in wanted.difference(&now) {
        set_excluded(conn, profile, id, true, COPY_REASON, clock, identity)?;
        left_out += 1;
    }
    for id in now.difference(wanted) {
        set_excluded(conn, profile, id, false, COPY_REASON, clock, identity)?;
        restored += 1;
    }
    for (from, to, fact) in &counted.carry {
        carry(conn, profile, from, to, fact, clock, identity)?;
    }
    let carried = counted.carry.len();
    if !wanted.is_empty() {
        one_owner(conn, profile, &counted.wallets)?;
    }
    Ok((left_out + restored + carried > 0)
        .then(|| json!({"left_out": left_out, "restored": restored, "carried": carried})))
}

/// Puts a tax fact the owner stated on a copy into the blank field of the row
/// that counts.
fn carry(
    conn: &Connection,
    profile: &str,
    from: &str,
    to: &str,
    fact: &str,
    clock: &mut impl FnMut() -> Result<String, Refusal>,
    identity: &mut impl FnMut() -> Result<String, Refusal>,
) -> Result<(), Refusal> {
    // A value follows from the rate where the amounts differ by the fee.
    const PRICE_COLUMNS: &str = "fiat_currency,fiat_rate,fiat_price_source,fiat_rate_exact,\
        pricing_source_kind,pricing_provider,pricing_pair,pricing_timestamp,pricing_fetched_at,\
        pricing_granularity,pricing_method,pricing_external_ref,pricing_quality";
    let (columns, more, values) = if fact == kassiber_wallets::PRICE {
        let value =
            |name: &str| format!(",CASE WHEN c.amount=transactions.amount THEN c.{name} END");
        (
            PRICE_COLUMNS,
            ",fiat_value,fiat_value_exact",
            value("fiat_value") + &value("fiat_value_exact"),
        )
    } else {
        (fact, "", String::new())
    };
    conn.execute(
        &format!(
            "UPDATE transactions SET ({columns}{more})=(SELECT {columns}{values}
             FROM transactions c WHERE c.id=?1) WHERE id=?2"
        ),
        [from, to],
    )?;
    let tx = rows(
        conn,
        "SELECT id,wallet_id,external_id,occurred_at FROM transactions WHERE id=?",
        [to],
    )?
    .remove(0);
    let edit = [(fact, String::new(), format!("as on {from}"))];
    super::overlap::record_edit(conn, profile, &tx, CARRY_REASON, &edit, clock, identity)?;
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
