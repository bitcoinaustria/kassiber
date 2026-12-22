//! Two wallets of the book that are one (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
//! A history imported beside the same wallet's keys, or two exports of one
//! wallet, start as two wallets because nobody can tell before the
//! transactions are there. Then Kassiber can.
//!
//! The rule that keeps this safe: only an *untouched* wallet dissolves, one
//! that holds nothing but what its source brought. The other wallet keeps its
//! rows, amounts, notes, prices and reviews exactly as they are, and gains the
//! source. Everything else stays two wallets, and the owner is told.
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Tables that hold what a source brought for a wallet or its transactions.
/// A reference from any other table, also one added later, is the owner's or a
/// report's, and keeps the wallet as it is.
const SOURCED: [&str; 12] = [
    "transactions",
    "transaction_tags",
    "import_batches",
    "import_batch_transactions",
    "chain_observation_provenance",
    "chain_observer_instances",
    "chain_observer_coverage",
    "wallet_utxos",
    "wallet_utxo_refreshes",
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

type Event = (String, String);
struct Movement {
    id: String,
    change: i64,
    /// Wasabi states its wallet's whole net change, whichever keys are known.
    wasabi: bool,
}
struct Member {
    wallet: Wallet,
    keyed: bool,
    /// Its movements by transaction and asset, where a txid names them.
    events: HashMap<Event, Movement>,
    /// Whether every row is in `events`: one per transaction and asset.
    plain: bool,
    /// Scripts and outputs its coins and observed transactions show as its own.
    scripts: BTreeSet<String>,
}

/// The wallets that can be one with another. Processing runs this on every
/// book, so a wallet or row it cannot read stays out instead of failing.
fn members(conn: &Connection, profile: &str) -> Result<Vec<Member>, AppError> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT id FROM wallets WHERE profile_id=? AND typeof(label)='text'
             AND (config_json IS NULL OR CASE WHEN typeof(config_json)='text'
               AND json_valid(config_json) THEN json_type(config_json)='object' END)
             ORDER BY created_at,rowid",
        )
        .map_err(database_error)?
        .query_map([profile], |r| r.get(0))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    let mut members = vec![];
    for id in ids {
        let wallet = load(conn, profile, &id)?;
        let bitcoin = wallet.config["chain"].is_null() || wallet.config["chain"] == "bitcoin";
        if keys::TAKES_KEYS.contains(&wallet.kind.as_str())
            && bitcoin
            && config::optional_text(wallet.config.get("sync_source")).is_none()
            && !config::boolean(wallet.config.get("deprecated")).unwrap_or(true)
        {
            let keyed = !keys::stored(&wallet.config).is_empty();
            members.push(Member {
                wallet,
                keyed,
                events: HashMap::new(),
                plain: true,
                scripts: BTreeSet::new(),
            });
        }
    }
    // Two wallets with keys are told apart by their scripts already.
    if members.len() < 2 || members.iter().all(|m| m.keyed) {
        return Ok(vec![]);
    }
    for member in &mut members {
        read(conn, member)?;
    }
    Ok(members)
}

/// What a row changed in its wallet, in msat.
const CHANGE: &str = "CASE WHEN direction='outbound'
    THEN -(amount+CASE WHEN coalesce(amount_includes_fee,0) THEN 0 ELSE coalesce(fee,0) END)
    ELSE amount END";
const WASABI: &str = "coalesce(raw_json LIKE '%\"wasabi_gethistory\"%',0)";
/// Whether a row names its Bitcoin transaction.
const NAMED: &str = "(typeof(external_id)='text' AND length(external_id)=64
    AND external_id NOT GLOB '*[^0-9a-fA-F]*')";

fn read(conn: &Connection, member: &mut Member) -> Result<(), AppError> {
    let rows = conn
        .prepare_cached(&format!(
            "SELECT id,lower(external_id),upper(asset),{CHANGE},{WASABI} FROM transactions
             WHERE wallet_id=? AND {NAMED} AND typeof(asset)='text' AND typeof(amount)='integer'
               AND typeof(coalesce(fee,0))='integer' ORDER BY id"
        ))
        .map_err(database_error)?
        .query_map([&member.wallet.id], |r| {
            Ok((
                (r.get(1)?, r.get(2)?),
                Movement {
                    id: r.get(0)?,
                    change: r.get(3)?,
                    wasabi: r.get(4)?,
                },
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<(Event, Movement)>, _>>()
        .map_err(database_error)?;
    let all: i64 = conn
        .query_row(
            "SELECT count(*) FROM transactions WHERE wallet_id=?",
            [&member.wallet.id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    for (event, row) in rows {
        // Several rows of one transaction are one movement.
        match member.events.entry(event) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(row);
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                let known = slot.get_mut();
                known.change = known.change.saturating_add(row.change);
            }
        }
    }
    member.plain = usize::try_from(all).is_ok_and(|all| all == member.events.len());
    let shown = conn
        .prepare_cached(
            "SELECT cast(script_pubkey AS text),cast(address AS text),
               lower(txid)||':'||vout FROM wallet_utxos WHERE wallet_id=?1
             UNION SELECT cast(owned.value AS text),NULL,NULL FROM transactions t
               JOIN json_each(CASE WHEN typeof(t.raw_json)='text' AND json_valid(t.raw_json)
                 THEN t.raw_json ELSE '{}' END,'$.observer_owned_scripts') owned
               WHERE t.wallet_id=?1",
        )
        .map_err(database_error)?
        .query_map([&member.wallet.id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    for (script, address, output) in shown {
        member.scripts.extend(output);
        member.scripts.extend(
            script
                .filter(|s| !s.is_empty())
                .map(|s| s.to_lowercase())
                .or_else(|| config::bitcoin_address_script(&address?)),
        );
    }
    Ok(())
}

/// What the book shows about two wallets.
#[derive(Clone, Copy, PartialEq)]
enum Same {
    No,
    /// Only receipts agree. One wallet looks like this, and so do two that are
    /// always paid together.
    Maybe,
    Yes,
}

/// A shared script or output proves one wallet. So do two movements with the
/// same net change in half of the shorter history when one of them spends: the
/// other side of a payment between two own wallets has the opposite sign, and
/// two wallets that spend in one transaction do not spend the same.
fn same(a: &Member, b: &Member) -> Same {
    let network = |m: &Member| match m.wallet.config["network"].as_str() {
        None | Some("" | "main" | "mainnet") => "main".to_owned(),
        Some(other) => other.to_lowercase(),
    };
    if a.keyed && b.keyed || network(a) != network(b) {
        return Same::No;
    }
    if !a.scripts.is_disjoint(&b.scripts) {
        return Same::Yes;
    }
    let shorter = a.events.len().min(b.events.len());
    let agreed: Vec<i64> = a
        .events
        .iter()
        .filter(|(event, row)| {
            b.events
                .get(*event)
                .is_some_and(|other| other.change == row.change)
        })
        .map(|(_, row)| row.change)
        .collect();
    if agreed.len() < 2 || agreed.len() * 2 < shorter {
        Same::No
    } else if agreed.iter().any(|change| *change < 0) {
        Same::Yes
    } else if agreed.len() == shorter && (a.scripts.is_empty() || b.scripts.is_empty()) {
        Same::Maybe
    } else {
        Same::No
    }
}

/// The pairs of the book's wallets that are or may be one, the older first.
fn doubles(members: &[Member]) -> Vec<(usize, usize, Same)> {
    let mut pairs = vec![];
    for a in 0..members.len() {
        for b in a + 1..members.len() {
            let same = same(&members[a], &members[b]);
            if same != Same::No {
                pairs.push((a, b, same));
            }
        }
    }
    pairs
}

/// Wallets that are one, `{wallet_id, wallet, same_as_id, same_as, certain}`:
/// `same_as` is the older one.
pub fn duplicate_wallets(conn: &Connection, profile: &str) -> Result<Vec<Value>, AppError> {
    let members = members(conn, profile)?;
    Ok(doubles(&members)
        .into_iter()
        .map(|(a, b, same)| {
            let (first, second) = (&members[a].wallet, &members[b].wallet);
            json!({"wallet_id": second.id, "wallet": second.label, "same_as_id": first.id,
                "same_as": first.label, "certain": same == Same::Yes})
        })
        .collect())
}

/// A transaction two wallets that are one both have. `kept` counts.
pub struct Twin {
    pub kept: Vec<String>,
    pub copy: Vec<String>,
}
/// Why the journal processing leaves a copy out.
pub const COPY_REASON: &str =
    "Auto-resolved: another wallet of this book holds the same transaction, so this copy is not counted.";

/// Every transaction the book holds twice because one wallet is in it twice
/// and could not join.
pub fn copies(conn: &Connection, profile: &str) -> Result<Vec<Twin>, AppError> {
    let members = members(conn, profile)?;
    let mut twins = vec![];
    for (a, b, same) in doubles(&members) {
        if same != Same::Yes {
            continue;
        }
        // The chain's own statement counts before a file's, then the older one.
        let (first, second) = if members[b].keyed { (b, a) } else { (a, b) };
        let (first, second) = (&members[first], &members[second]);
        let mut others = statements(conn, &second.wallet.id)?;
        for (event, mut kept) in statements(conn, &first.wallet.id)? {
            let Some(mut copy) = others.remove(&event) else {
                continue;
            };
            // Without a transaction id, equal rows can be separate payments.
            if event.2 {
                let both = kept.len().min(copy.len());
                kept.truncate(both);
                copy.truncate(both);
            }
            let net =
                |rows: &[Statement]| rows.iter().map(|row| i128::from(row.change)).sum::<i128>();
            // Keys that miss an account state too much; Wasabi knows them all.
            let short =
                first.keyed && copy.iter().all(|row| row.wasabi) && net(&kept) != net(&copy);
            if short {
                std::mem::swap(&mut kept, &mut copy);
            }
            let ids = |rows: Vec<Statement>| rows.into_iter().map(|row| row.id).collect();
            twins.push(Twin {
                kept: ids(kept),
                copy: ids(copy),
            });
        }
    }
    Ok(twins)
}

struct Statement {
    id: String,
    change: i64,
    wasabi: bool,
}
/// Transaction id and asset; or time, direction, amount and fee (`true`).
type Named = (String, String, bool);
/// A wallet's rows by transaction id and asset; by time, direction, amount and
/// fee where a row has no id (`true`).
fn statements(
    conn: &Connection,
    wallet: &str,
) -> Result<BTreeMap<Named, Vec<Statement>>, AppError> {
    let mut found = BTreeMap::<_, Vec<_>>::new();
    let rows = conn
        .prepare_cached(&format!(
            "SELECT CASE WHEN named THEN lower(external_id)
                 ELSE occurred_at||' '||direction||' '||amount||' '||coalesce(fee,0) END,
               upper(asset),NOT named,id,{CHANGE},{WASABI}
             FROM (SELECT *,coalesce({NAMED},0) AS named FROM transactions
               WHERE wallet_id=? AND typeof(asset)='text' AND typeof(amount)='integer'
                 AND typeof(coalesce(fee,0))='integer' AND typeof(occurred_at)='text')
             ORDER BY occurred_at,created_at,id"
        ))
        .map_err(database_error)?
        .query_map([wallet], |r| {
            Ok((
                (r.get(0)?, r.get(1)?, r.get(2)?),
                Statement {
                    id: r.get(3)?,
                    change: r.get(4)?,
                    wasabi: r.get(5)?,
                },
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    for (event, row) in rows {
        found.entry(event).or_default().push(row);
    }
    Ok(found)
}

/// Wallets with a copy that does not count. What they add to the book is their
/// book balance: the coins they list are the other wallet's.
pub fn wallets_with_copies(conn: &Connection, profile: &str) -> Result<BTreeSet<String>, AppError> {
    conn.prepare_cached(
        "SELECT DISTINCT t.wallet_id FROM transactions t
         JOIN transaction_edit_events e ON e.transaction_id=t.id AND e.reason=?2
         WHERE t.profile_id=?1 AND t.excluded<>0",
    )
    .map_err(database_error)?
    .query_map([profile, COPY_REASON], |r| r.get(0))
    .map_err(database_error)?
    .collect::<Result<_, _>>()
    .map_err(database_error)
}

/// Dissolves wallets that just arrived into the one they belong to, before the
/// journals first book them. Whatever is not certain or not untouched stays.
pub fn join_new_wallets(conn: &Connection, profile: &str) -> Result<Vec<Value>, AppError> {
    let mut joined = vec![];
    'again: loop {
        let members = members(conn, profile)?;
        for (a, b, same) in doubles(&members) {
            if same != Same::Yes {
                continue;
            }
            if let Some((from, into)) = dissolves(conn, &members[a], &members[b], false)? {
                dissolve(conn, profile, from, into)?;
                joined.push(
                    json!({"wallet_id": into.wallet.id, "wallet": into.wallet.label,
                    "joined": from.wallet.label}),
                );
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
    let members = members(conn, profile)?;
    let at = |id: &str| members.iter().position(|m| m.wallet.id == id);
    let pair = at(&wallet.id)
        .zip(at(&into.id))
        .map(|(a, b)| (a.min(b), a.max(b)))
        .filter(|(a, b)| a != b && same(&members[*a], &members[*b]) != Same::No);
    let Some((a, b)) = pair else {
        return Err(AppError::new(
            "validation",
            "These two wallets do not hold the same history",
        )
        .with_hint("Only wallets whose transactions or addresses agree can be merged."));
    };
    let Some((from, into)) = dissolves(conn, &members[a], &members[b], true)? else {
        return Err(AppError::new(
            "wallet_in_review",
            "Both wallets hold more than their source brought, so neither can go by itself",
        )
        .with_hint(
            "Add the key or import the file of one of them to the other wallet, then delete the first one.",
        ));
    };
    dissolve(conn, profile, from, into)?;
    details(&load(conn, profile, &into.wallet.id)?)
}

/// Which of the two dissolves into which, if one can: the younger one when
/// both can. `booked` allows a wallet the journals processed: its entries are
/// derived again, and so is the choice of the copy that counts.
fn dissolves<'a>(
    conn: &Connection,
    older: &'a Member,
    younger: &'a Member,
    booked: bool,
) -> Result<Option<(&'a Member, &'a Member)>, AppError> {
    for (from, into) in [(younger, older), (older, younger)] {
        if fits(from, into) && untouched(conn, from, booked)? {
            return Ok(Some((from, into)));
        }
    }
    Ok(None)
}

/// Whether the rows of `from` say nothing that `into` states differently. The
/// one exception: Wasabi's own figure stands over a wallet with a missing key.
fn fits(from: &Member, into: &Member) -> bool {
    from.plain
        && from.events.iter().all(|(event, row)| {
            into.events.get(event).is_none_or(|kept| {
                kept.change == row.change || from.keyed && !into.keyed && kept.wasabi
            })
        })
        // A transaction the other wallet states in several rows has no single partner.
        && (into.plain || from.events.keys().all(|event| into.events.contains_key(event)))
}

/// Whether `member` holds only what its source brought.
fn untouched(conn: &Connection, member: &Member, booked: bool) -> Result<bool, AppError> {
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
               OR coalesce(kind_override,taxability_override,at_regime_override,
                 at_category_override,commercial_applied_link_id,
                 pricing_review_accepted_price) IS NOT NULL
               OR coalesce(review_status,'') NOT IN ('','review')
               OR fiat_price_source='manual'))
             OR NOT ?3 AND EXISTS(SELECT 1 FROM transactions t JOIN transaction_edit_events e
               ON e.transaction_id=t.id WHERE t.wallet_id=?1 AND e.reason=?2)
             OR EXISTS(SELECT 1 FROM transactions t JOIN transaction_edit_events e
               ON e.transaction_id=t.id WHERE t.wallet_id=?1 AND e.reason IS NOT ?2)",
            params![member.wallet.id, COPY_REASON, booked],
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
/// the others move there, and the next sync attests them again. Callers have
/// checked [`dissolves`], and hold one write.
fn dissolve(
    conn: &Connection,
    profile: &str,
    from: &Member,
    into: &Member,
) -> Result<(), AppError> {
    let run = |sql: &str, args: [&str; 2]| conn.execute(sql, args).map_err(database_error);
    let (gone, kept) = (from.wallet.id.as_str(), into.wallet.id.as_str());
    for (event, row) in &from.events {
        let Some(other) = into.events.get(event) else {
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
        for table in ["transaction_tags", "import_batch_transactions"] {
            run(
                &format!("UPDATE OR IGNORE {table} SET transaction_id=?2 WHERE transaction_id=?1"),
                [&row.id, &other.id],
            )?;
        }
    }
    let config = keys::union(conn, &into.wallet, &from.wallet)?;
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
    let has = |field: &str| config.get(field).is_some_and(descriptors::truthy);
    let kind = if has("descriptor") {
        "descriptor"
    } else if has("xpub") {
        "xpub"
    } else {
        &into.wallet.kind
    };
    keys::store(conn, &into.wallet, kind, config.clone())?;
    Ok(())
}
