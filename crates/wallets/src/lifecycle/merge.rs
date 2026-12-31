//! Two wallets of the book that are one (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
//! A history imported beside the same wallet's keys, or two exports of one
//! wallet, start as two wallets because nobody can tell before the
//! transactions are there. Then Kassiber can.
//!
//! The rule that keeps this safe: only an *untouched* wallet dissolves, one
//! that holds nothing but what its source brought. The other wallet keeps its
//! rows, amounts, notes, prices and reviews exactly as they are, and gains the
//! source. Everything else stays two wallets, and the owner is told.
use super::same::{
    groups, members, moved, same, Member, Same, CARRY_REASON, COPY_REASON, KIND_REASON,
};
use super::*;
use std::collections::{BTreeMap, BTreeSet};

struct Joined {
    from: String,
    into: String,
    label: String,
    previous_label: String,
}

/// Tables that hold what a source brought for a wallet or its transactions.
/// A reference from any other table, also one added later, is the owner's or a
/// report's, and keeps the wallet as it is.
const SOURCED: [&str; 14] = [
    "transactions",
    "transaction_tags",
    "import_batches",
    "import_batch_transactions",
    "chain_observation_provenance",
    "chain_observer_instances",
    "chain_observer_coverage",
    "wallet_utxos",
    "wallet_utxo_refreshes",
    "btcpay_coin_reads",
    "btcpay_coins",
    "wallet_policy_epochs",
    "wallet_policy_sources",
    // Read in `untouched`: only Kassiber's own edits are no edits.
    "transaction_edit_events",
];
/// Settings a source brings, and those [`keys::union`] carries over.
const SETTINGS: [&str; 19] = [
    "descriptor",
    "change_descriptor",
    "xpub",
    "script_types",
    "descriptor_source",
    "synthesize_change",
    "more_keys",
    "histories",
    "source_file",
    "source_format",
    "wasabi_metadata",
    "chain",
    "network",
    "backend",
    "birthday",
    "gap_limit",
    "last_synced_at",
    "policy_asset",
    "deprecated",
];

/// Dissolves wallets that just arrived into the one they belong to, before the
/// journals first book them. Whatever is not certain or not untouched stays.
pub fn join_new_wallets(conn: &Connection, profile: &str) -> Result<Vec<Value>, AppError> {
    Ok(join_groups(conn, profile, |_| true)?
        .into_iter()
        .map(|step| json!({"wallet_id":step.into,"wallet":step.label,"joined":step.previous_label}))
        .collect())
}

/// Before an automatic journal refresh, include only the destination groups
/// in the import's write trace. Resolve chained joins to the final wallet.
pub(crate) fn join_imported_wallets(
    conn: &Connection,
    profile: &str,
    destinations: &BTreeSet<&str>,
) -> Result<BTreeMap<String, String>, AppError> {
    let mut kept = BTreeMap::<String, String>::new();
    if !destinations.is_empty()
        && crate::freshness::planning::import_journals_enabled(conn, profile)?
    {
        let steps = join_groups(conn, profile, |id| destinations.contains(id))?;
        for step in steps.into_iter().rev() {
            let id = kept.get(&step.into).cloned().unwrap_or(step.into);
            kept.insert(step.from, id);
        }
    }
    Ok(kept)
}

fn join_groups(
    conn: &Connection,
    profile: &str,
    included: impl Fn(&str) -> bool,
) -> Result<Vec<Joined>, AppError> {
    let mut joined = vec![];
    let all = members(conn, profile)?;
    for group in groups(&all) {
        if !group.iter().any(|&n| included(&all[n].wallet.id)) {
            continue;
        }
        let ids = group.iter().map(|n| all[*n].wallet.id.clone()).collect();
        joined.extend(join(conn, profile, ids, false)?);
    }
    Ok(joined)
}

/// Joins the wallets `ids` as far as their contents allow, and says which.
/// `booked` allows wallets the journals processed: their entries are derived
/// again, and so is the choice of the copy that counts.
fn join(
    conn: &Connection,
    profile: &str,
    mut ids: Vec<String>,
    booked: bool,
) -> Result<Vec<Joined>, AppError> {
    let mut joined = vec![];
    'again: loop {
        let all = members(conn, profile)?;
        let group: Vec<&Member> = all.iter().filter(|m| ids.contains(&m.wallet.id)).collect();
        // Several keyed accounts of one wallet can only move into its history.
        let accounts = group.iter().filter(|m| m.keyed && !m.wasabi()).count();
        // The youngest goes first, into the oldest that takes it.
        for from in group.iter().rev() {
            for into in group.iter().filter(|m| m.wallet.id != from.wallet.id) {
                let direction = accounts < 2 || from.keyed && !from.wasabi() && into.wasabi();
                if from.archived || into.archived || !direction || !fits(from, into) {
                    continue;
                }
                if !untouched(conn, from, into, booked)? {
                    continue;
                }
                if !dissolve(conn, profile, from, into)? {
                    continue;
                }
                joined.push(Joined {
                    from: from.wallet.id.clone(),
                    into: into.wallet.id.clone(),
                    label: into.wallet.label.clone(),
                    previous_label: from.wallet.label.clone(),
                });
                ids.retain(|id| *id != from.wallet.id);
                continue 'again;
            }
        }
        return Ok(joined);
    }
}

pub(super) fn merge(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    into: &str,
) -> Result<Py, AppError> {
    let (wallet, into) = (load(conn, profile, wallet)?, load(conn, profile, into)?);
    let all = members(conn, profile)?;
    let at = |id: &str| all.iter().position(|m| m.wallet.id == id);
    let ids = at(&wallet.id).zip(at(&into.id)).and_then(|(a, b)| {
        let group = groups(&all)
            .into_iter()
            .find(|group| a != b && group.contains(&a) && group.contains(&b));
        let pair = || (a != b && same(&all[a], &all[b]) == Same::Maybe).then(|| vec![a, b]);
        Some(
            group
                .or_else(pair)?
                .iter()
                .map(|n| all[*n].wallet.id.clone())
                .collect(),
        )
    });
    let Some(ids) = ids else {
        return Err(AppError::new(
            "validation",
            "These two wallets do not hold the same history",
        )
        .with_hint("Only wallets whose transactions or addresses agree can be merged."));
    };
    let joined = join(conn, profile, ids, true)?;
    let left = |id: &str| -> Result<bool, AppError> {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM wallets WHERE id=?)",
            [id],
            |r| r.get(0),
        )
        .map_err(database_error)
    };
    let kept = match (left(&wallet.id)?, left(&into.id)?) {
        (true, true) => {
            return Err(AppError::new(
                "wallet_in_review",
                "Both wallets hold more than their source brought, so neither can go by itself",
            )
            .with_hint(
                "Add the key or import the file of one of them to the other wallet, then delete the first one.",
            ))
        }
        (true, false) => wallet.id,
        (false, true) => into.id,
        // Both went into a third entry of the same wallet.
        (false, false) => {
            let mut third = None;
            for step in joined.iter().rev() {
                if third.is_none() && left(&step.into)? {
                    third = Some(step.into.clone());
                }
            }
            third.ok_or_else(|| AppError::new("internal_error", "The merged wallet is gone"))?
        }
    };
    details(&load(conn, profile, &kept)?)
}

/// Whether the rows of `from` say nothing that `into` states differently. The
/// one exception: Wasabi's own figure stands over keys that miss an account.
fn fits(from: &Member, into: &Member) -> bool {
    let shared = |event| into.rows.get(event);
    from.whole
        && from.rows.iter().all(|(event, rows)| {
            !event.2
                && rows.len() == 1
                && shared(event).is_none_or(|kept| {
                    // The owner's own words must not go with the row.
                    let told = |(fact, value)| kept[0].facts.get(fact) == Some(value);
                    if !rows[0].facts.iter().all(told) || !rows[0].kind_fits(&kept[0]) {
                        return false;
                    }
                    moved(kept) == moved(rows)
                        || from.keyed && !from.wasabi() && kept.iter().all(|row| row.wasabi)
                })
        })
        // Rows without an id could state one of the others a second time.
        && (into.whole && !into.rows.keys().any(|event| event.2)
            || from.rows.keys().all(|event| shared(event).is_some()))
}

/// Whether `member` holds only what its source brought.
fn untouched(
    conn: &Connection,
    member: &Member,
    into: &Member,
    booked: bool,
) -> Result<bool, AppError> {
    // The owner sorted it into an account of its own.
    let account = |m: &Member| m.wallet.account_id.clone();
    let sorted = member.wallet.account_code.as_deref() != Some("treasury");
    if account(member) != account(into) && sorted {
        return Ok(false);
    }
    let config = member.wallet.config.as_object();
    if !config.is_some_and(|c| {
        c.iter()
            .all(|(name, value)| value.is_null() || SETTINGS.contains(&name.as_str()))
    }) {
        return Ok(false);
    }
    let own: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions t WHERE wallet_id=?1 AND (excluded<>0
                 AND NOT EXISTS(SELECT 1 FROM transaction_edit_events e
                   WHERE e.transaction_id=t.id AND e.reason=?2)
               OR coalesce(commercial_applied_link_id,pricing_review_accepted_price) IS NOT NULL
               OR coalesce(review_status,'') NOT IN ('','review')))
             OR NOT ?4 AND EXISTS(SELECT 1 FROM transactions t JOIN transaction_edit_events e
               ON e.transaction_id=t.id WHERE t.wallet_id=?1 AND e.reason=?2)
             OR EXISTS(SELECT 1 FROM transactions t JOIN transaction_edit_events e
               ON e.transaction_id=t.id WHERE t.wallet_id=?1
               AND coalesce(e.reason,'') NOT IN (?2,?3,?5))",
            params![
                member.wallet.id,
                COPY_REASON,
                CARRY_REASON,
                booked,
                KIND_REASON
            ],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    if own || !keys::all_current(conn, &member.wallet)? {
        return Ok(false);
    }
    // Every column of the book that can name a wallet or a transaction.
    let columns: Vec<(String, String)> = conn
        .prepare_cached(
            "SELECT m.name,c.name FROM sqlite_master m JOIN pragma_table_info(m.name) c
             WHERE m.type='table' AND (c.name LIKE '%transaction_id' OR c.name LIKE '%wallet_id')
             ORDER BY 1,2",
        )
        .map_err(database_error)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    for (table, column) in columns {
        if SOURCED.contains(&table.as_str()) || booked && table.starts_with("journal_") {
            continue;
        }
        let names = if column.ends_with("wallet_id") {
            "=?1"
        } else {
            " IN (SELECT id FROM transactions WHERE wallet_id=?1)"
        };
        let found: bool = conn
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM \"{table}\" WHERE \"{column}\"{names})"),
                [&member.wallet.id],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        if found {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Makes one wallet of two. A transaction both have stays as `into` states it;
/// the others move there, and the next sync attests them again. False, with
/// nothing changed, when `into` cannot take the source.
fn dissolve(
    conn: &Connection,
    profile: &str,
    from: &Member,
    into: &Member,
) -> Result<bool, AppError> {
    // Checked before the first write.
    let config = match keys::union(conn, &into.wallet, &from.wallet)
        .and_then(|config| keys::accepted(conn, &into.wallet, config))
    {
        Ok(config) => config,
        Err(error) if error.code == "internal_error" => return Err(error),
        Err(_) => return Ok(false),
    };
    let run = |sql: &str, args: [&str; 2]| conn.execute(sql, args).map_err(database_error);
    let (gone, kept) = (from.wallet.id.as_str(), into.wallet.id.as_str());
    for (event, rows) in &from.rows {
        let row = &rows[0];
        let Some(other) = into.rows.get(event).map(|kept| &kept[0]) else {
            run(
                "UPDATE transactions SET wallet_id=?2 WHERE id=?1",
                [&row.id, kept],
            )?;
            continue;
        };
        // What the other source calls it, where this wallet has no words of its own.
        for field in ["note", "description", "privacy_boundary", "review_status"] {
            run(
                &format!(
                    "UPDATE transactions SET {field}=(SELECT {field} FROM transactions WHERE id=?1)
                     WHERE id=?2 AND coalesce({field},'')=''"
                ),
                [&row.id, &other.id],
            )?;
        }
        if row.priced && !other.priced {
            run(&price_sql(), [&row.id, &other.id])?;
        }
        if row.kind_new(other) {
            // Still a source's word and not the owner's: a third entry that says
            // otherwise contradicts it.
            run(
                "UPDATE transactions SET kind=?1 WHERE id=?2",
                [row.kind.as_deref().unwrap_or_default(), &other.id],
            )?;
        }
        // An import run owns the rows it created, and undoing it deletes them. The
        // row that stays is not this run's.
        run(
            "UPDATE OR IGNORE transaction_tags SET transaction_id=?2 WHERE transaction_id=?1",
            [&row.id, &other.id],
        )?;
    }
    run(
        "UPDATE import_batches SET wallet_id=?2 WHERE wallet_id=?1",
        [gone, kept],
    )?;
    conn.execute(
        "DELETE FROM chain_observation_provenance WHERE wallet_id=?",
        [gone],
    )
    .map_err(database_error)?;
    conn.execute("DELETE FROM wallets WHERE id=?", [gone])
        .map_err(database_error)?;
    for source in ["onchain_wallet", "btcpay_wallet", "btcpay_provenance"] {
        delete_freshness(conn, profile, gone, source)?;
    }
    let (kind, config) = config;
    keys::store(conn, &into.wallet, &kind, config)?;
    Ok(true)
}

/// Puts the price stated on row `?1` on row `?2`. A value follows from the
/// rate where the amounts differ by the fee.
pub fn price_sql() -> String {
    const COLUMNS: &str = "fiat_currency,fiat_rate,fiat_price_source,fiat_rate_exact,\
        pricing_source_kind,pricing_provider,pricing_pair,pricing_timestamp,pricing_fetched_at,\
        pricing_granularity,pricing_method,pricing_external_ref,pricing_quality";
    let value = |name: &str| format!("CASE WHEN c.amount=transactions.amount THEN c.{name} END");
    format!(
        "UPDATE transactions SET ({COLUMNS},fiat_value,fiat_value_exact)=(SELECT {COLUMNS},{},{}
         FROM transactions c WHERE c.id=?1) WHERE id=?2",
        value("fiat_value"),
        value("fiat_value_exact")
    )
}
