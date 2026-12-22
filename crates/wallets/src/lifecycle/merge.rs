//! Two wallets of the book that are one (docs/reference/chain-observers.md#one-wallet-that-arrived-twice).
//! A history imported beside the same wallet's keys, or two exports of one
//! wallet, start as two wallets because nobody can tell before the
//! transactions are there. Then Kassiber can: they become one wallet with
//! both sources, under the name the owner gave it first.
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What the owner reviewed or filed about a row; it cannot move to another.
const REVIEWS: [(&str, &str); 9] = [
    ("custody_component_legs", "transaction_id"),
    ("custody_component_legs", "anchor_transaction_id"),
    (
        "custody_component_transaction_memberships",
        "transaction_id",
    ),
    ("transaction_pairs", "out_transaction_id"),
    ("transaction_pairs", "in_transaction_id"),
    ("direct_swap_payouts", "out_transaction_id"),
    ("loan_legs", "transaction_id"),
    ("source_funds_cases", "target_transaction_id"),
    ("filed_report_chain_dependencies", "transaction_id"),
];
/// What belongs to the transaction, whichever row states it.
const ATTACHED: [(&str, &str); 7] = [
    ("attachments", "transaction_id"),
    ("commercial_links", "transaction_id"),
    ("import_batch_transactions", "transaction_id"),
    ("source_funds_links", "from_transaction_id"),
    ("source_funds_links", "to_transaction_id"),
    ("transaction_edit_events", "transaction_id"),
    ("transaction_tags", "transaction_id"),
];

type Event = (String, String);
struct Movement {
    id: String,
    change: i64,
}
struct Member {
    wallet: Wallet,
    keyed: bool,
    /// Its movements by transaction and asset, where a txid names them.
    events: HashMap<Event, Movement>,
    /// Scripts its coins and observed transactions show as its own.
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
                scripts: BTreeSet::new(),
            });
        }
    }
    // Two wallets with keys are told apart by their scripts already.
    if members.len() < 2 || members.iter().all(|m| m.keyed) {
        return Ok(vec![]);
    }
    for member in &mut members {
        let rows = conn
            .prepare_cached(
                "SELECT id,lower(external_id),upper(asset),
                   CASE WHEN direction='outbound'
                     THEN -(amount+CASE WHEN coalesce(amount_includes_fee,0) THEN 0 ELSE coalesce(fee,0) END)
                     ELSE amount END
                 FROM transactions WHERE wallet_id=? AND typeof(external_id)='text'
                   AND typeof(asset)='text' AND typeof(amount)='integer'
                   AND typeof(coalesce(fee,0))='integer' AND length(external_id)=64
                   AND external_id NOT GLOB '*[^0-9a-fA-F]*' ORDER BY excluded DESC,created_at,id",
            )
            .map_err(database_error)?
            .query_map([&member.wallet.id], |r| {
                Ok((
                    (r.get(1)?, r.get(2)?),
                    Movement {
                        id: r.get(0)?,
                        change: r.get(3)?,
                    },
                ))
            })
            .map_err(database_error)?
            .collect::<Result<Vec<(Event, Movement)>, _>>()
            .map_err(database_error)?;
        member.events.extend(rows);
        let scripts = conn
            .prepare_cached(
                "SELECT cast(script_pubkey AS text),cast(address AS text)
                   FROM wallet_utxos WHERE wallet_id=?1
                 UNION SELECT cast(owned.value AS text),NULL FROM transactions t
                   JOIN json_each(CASE WHEN typeof(t.raw_json)='text' AND json_valid(t.raw_json)
                     THEN t.raw_json ELSE '{}' END,'$.observer_owned_scripts') owned
                   WHERE t.wallet_id=?1",
            )
            .map_err(database_error)?
            .query_map([&member.wallet.id], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            })
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        member
            .scripts
            .extend(scripts.into_iter().filter_map(|(script, address)| {
                script
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_lowercase())
                    .or_else(|| config::bitcoin_address_script(&address?))
            }));
    }
    Ok(members)
}

/// Whether both hold one wallet's history. A shared script proves it. So does
/// the same net change in at least half of the shorter history's transactions:
/// the other side of a payment between two own wallets has the opposite sign.
/// One shared receipt alone proves nothing, because one payout can send two
/// own wallets the same amount.
fn same(a: &Member, b: &Member) -> bool {
    if a.keyed && b.keyed {
        return false;
    }
    if !a.scripts.is_disjoint(&b.scripts) {
        return true;
    }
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
    agreed.len() * 2 >= a.events.len().min(b.events.len())
        && (agreed.len() > 1 || agreed.iter().any(|change| *change < 0))
}

/// The pairs of the book's wallets that are one, the older wallet first.
fn doubles(members: &[Member]) -> Vec<(usize, usize)> {
    let mut pairs = vec![];
    for a in 0..members.len() {
        for b in a + 1..members.len() {
            if same(&members[a], &members[b]) {
                pairs.push((a, b));
            }
        }
    }
    pairs
}

/// Wallets that are one, `{wallet_id, wallet, same_as_id, same_as}`: the ones
/// already in use, which the owner merges with one press.
pub fn duplicate_wallets(conn: &Connection, profile: &str) -> Result<Vec<Value>, AppError> {
    let members = members(conn, profile)?;
    Ok(doubles(&members)
        .into_iter()
        .map(|(a, b)| {
            let (first, second) = (&members[a].wallet, &members[b].wallet);
            json!({"wallet_id": second.id, "wallet": second.label, "same_as_id": first.id, "same_as": first.label})
        })
        .collect())
}

/// Joins wallets that just arrived with the one they belong to, before the
/// journals first book them. A wallet the owner already worked with is only
/// joined on request (`Operation::Merge`).
pub fn join_new_wallets(conn: &Connection, profile: &str) -> Result<Vec<Value>, AppError> {
    let mut joined = vec![];
    loop {
        let members = members(conn, profile)?;
        let mut done = true;
        for (a, b) in doubles(&members) {
            let (first, second) = (&members[a].wallet, &members[b].wallet);
            if booked(conn, &second.id)? {
                continue;
            }
            match join(conn, profile, &members[a], &members[b]) {
                Ok(id) => joined
                    .push(json!({"wallet_id": id, "wallet": first.label, "joined": second.label})),
                // A review names one of the rows: the owner decides.
                Err(error) if error.code == IN_REVIEW => continue,
                Err(error) => return Err(error),
            }
            done = false;
            break;
        }
        if done {
            return Ok(joined);
        }
    }
}

fn booked(conn: &Connection, wallet: &str) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM journal_entries WHERE wallet_id=?1) OR EXISTS(
           SELECT 1 FROM journal_quarantines q JOIN transactions t ON t.id=q.transaction_id
           WHERE t.wallet_id=?1)",
        [wallet],
        |r| r.get(0),
    )
    .map_err(database_error)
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
        .filter(|(a, b)| a != b && same(&members[*a], &members[*b]));
    let Some((a, b)) = pair else {
        return Err(AppError::new(
            "validation",
            "These two wallets do not hold the same history",
        )
        .with_hint("Only wallets whose transactions or addresses agree can be merged."));
    };
    let (first, second) = (a.min(b), a.max(b));
    let id = join(conn, profile, &members[first], &members[second])?;
    details(&load(conn, profile, &id)?)
}

const IN_REVIEW: &str = "wallet_in_review";

fn referenced(conn: &Connection, id: &str) -> Result<bool, AppError> {
    for (table, column) in REVIEWS {
        let found: bool = conn
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {column}=?)"),
                [id],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Makes one wallet of two; `first` is the older one and gives its name. The
/// one with keys keeps its rows, which the chain attests.
fn join(
    conn: &Connection,
    profile: &str,
    first: &Member,
    second: &Member,
) -> Result<String, AppError> {
    let longer = second.events.len() > first.events.len();
    let (from, into) = if second.keyed || !first.keyed && longer {
        (first, second)
    } else {
        (second, first)
    };
    let review = || {
        AppError::new(
            IN_REVIEW,
            "A review or report uses transactions of both wallets",
        )
        .with_hint("Reopen the review of one of them, then merge the wallets.")
    };
    let rows: BTreeMap<String, Event> = from
        .events
        .iter()
        .map(|(event, row)| (row.id.clone(), event.clone()))
        .collect();
    let all: Vec<String> = conn
        .prepare("SELECT id FROM transactions WHERE wallet_id=? ORDER BY id")
        .map_err(database_error)?
        .query_map([&from.wallet.id], |r| r.get(0))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    for id in all {
        let partner = rows
            .get(&id)
            .and_then(|event| into.events.get(event).map(|other| (event, other)));
        let Some((event, other)) = partner else {
            move_row(conn, &id, into)?;
            continue;
        };
        // Where the histories differ, a key is missing and the wallet app's
        // own figure stands (`publication::insert::history_disagrees`).
        let stands = from.events[event].change == other.change || !from.keyed && !into.keyed;
        let (keep, drop) = match (referenced(conn, &id)?, referenced(conn, &other.id)?) {
            (true, true) => return Err(review()),
            (true, false) => (&id, &other.id),
            (false, _) if stands => (&other.id, &id),
            (false, false) => (&id, &other.id),
            (false, true) => return Err(review()),
        };
        carry(conn, drop, keep)?;
        conn.execute("DELETE FROM transactions WHERE id=?", [drop])
            .map_err(database_error)?;
        if *keep == id {
            move_row(conn, &id, into)?;
        }
    }
    for table in [
        "import_batches",
        "transaction_edit_events",
        "bip329_labels",
        "balance_checkpoints",
    ] {
        conn.execute(
            &format!("UPDATE {table} SET wallet_id=? WHERE wallet_id=?"),
            [&into.wallet.id, &from.wallet.id],
        )
        .map_err(database_error)?;
    }
    let config = keys::union(conn, &into.wallet, &from.wallet)?;
    conn.execute("DELETE FROM wallets WHERE id=?", [&from.wallet.id])
        .map_err(database_error)?;
    for source in ["onchain_wallet", "btcpay_wallet", "btcpay_provenance"] {
        delete_freshness(conn, profile, &from.wallet.id, source)?;
    }
    conn.execute(
        "UPDATE wallets SET label=?,account_id=?,created_at=? WHERE id=?",
        params![
            first.wallet.label,
            first.wallet.account_id,
            first.wallet.created_at,
            into.wallet.id
        ],
    )
    .map_err(database_error)?;
    keys::store(conn, &into.wallet, &into.wallet.kind, config)?;
    Ok(into.wallet.id.clone())
}

/// A row moves as the statement it is; the next sync attests it again.
fn move_row(conn: &Connection, id: &str, into: &Member) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM chain_observation_provenance WHERE transaction_id=?",
        [id],
    )
    .map_err(database_error)?;
    conn.execute(
        "UPDATE transactions SET wallet_id=? WHERE id=?",
        [&into.wallet.id, id],
    )
    .map_err(database_error)?;
    Ok(())
}

/// What the owner stated on `drop` goes to `keep` where that says nothing.
fn carry(conn: &Connection, drop: &str, keep: &str) -> Result<(), AppError> {
    for field in [
        "note",
        "kind_override",
        "taxability_override",
        "at_regime_override",
        "at_category_override",
        "review_status",
        "privacy_boundary",
    ] {
        conn.execute(
            &format!(
                "UPDATE transactions SET {field}=(SELECT {field} FROM transactions WHERE id=?1)
                 WHERE id=?2 AND coalesce({field},'')=''"
            ),
            [drop, keep],
        )
        .map_err(database_error)?;
    }
    // A cached market price is looked up again; a stated one is not.
    const PRICE: &str = "fiat_currency,fiat_rate,fiat_price_source,fiat_rate_exact,\
        pricing_source_kind,pricing_provider,pricing_pair,pricing_timestamp,\
        pricing_fetched_at,pricing_granularity,pricing_method,pricing_external_ref,pricing_quality";
    conn.execute(
        &format!(
            "UPDATE transactions SET ({PRICE},fiat_value,fiat_value_exact)=(SELECT {PRICE},
               CASE WHEN c.amount=transactions.amount THEN c.fiat_value END,
               CASE WHEN c.amount=transactions.amount THEN c.fiat_value_exact END
               FROM transactions c WHERE c.id=?1)
             WHERE id=?2 AND (fiat_rate_exact IS NULL AND fiat_rate IS NULL AND fiat_value IS NULL
               OR fiat_price_source='rates_cache')
             AND EXISTS(SELECT 1 FROM transactions c WHERE c.id=?1
               AND (c.fiat_rate IS NOT NULL OR c.fiat_rate_exact IS NOT NULL)
               AND coalesce(c.fiat_price_source,'')<>'rates_cache')"
        ),
        [drop, keep],
    )
    .map_err(database_error)?;
    // One of two copies was often excluded by hand; the wallet counts it once.
    conn.execute(
        "UPDATE transactions SET excluded=min(excluded,(SELECT excluded FROM transactions WHERE id=?1)) WHERE id=?2",
        [drop, keep],
    )
    .map_err(database_error)?;
    for (table, column) in ATTACHED {
        conn.execute(
            &format!("UPDATE OR IGNORE {table} SET {column}=?2 WHERE {column}=?1"),
            [drop, keep],
        )
        .map_err(database_error)?;
    }
    Ok(())
}
