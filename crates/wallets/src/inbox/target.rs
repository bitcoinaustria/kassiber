//! What the book already knows about one rechecked export: the wallets that
//! hold its records, and the records that only partly agree with a stored
//! row. Never a wallet name, an amount alone or a tax tool's exchange column.
use super::super::{
    database_error, dec, exchange_api, fingerprint, integer_or_zero, ledgerlive, lookup,
    query_fields, repeat, string, synthetic_csv_identity, Connection, Fields, Format,
};
use super::overlap::Terms;
use super::Normal;
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::params;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// A file record that resembles a stored row without being it.
pub(super) struct Conflict {
    /// Its position among the read rows.
    pub at: usize,
    pub wallets: BTreeSet<String>,
    pub reason: &'static str,
    /// It moves the coins of a stored row the file does not otherwise repeat,
    /// only told differently.
    pub same_coins: bool,
    /// The stored row it is like, where only one can be meant.
    pub like: Option<String>,
}

#[derive(Default)]
pub(super) struct Evidence {
    /// Wallets that hold records of this file.
    pub wallets: BTreeSet<String>,
    pub conflicts: Vec<Conflict>,
    /// The search ran out of time, so the wallets above may not be all.
    pub incomplete: bool,
}

/// The rows an earlier run of the same reader stored at one instant.
#[derive(Default)]
struct Prior {
    owners: BTreeMap<repeat::Proof, BTreeSet<String>>,
    slots: BTreeMap<(String, String), Vec<Stored>>,
    ledger_ids: BTreeMap<(String, String), BTreeSet<String>>,
    ledger_accounts: BTreeMap<ledgerlive::Leg, BTreeSet<String>>,
    excluded: BTreeMap<repeat::Proof, BTreeSet<String>>,
}

struct Stored {
    id: String,
    wallet: String,
    proof: Option<repeat::Proof>,
    terms: Option<Terms>,
    taken: bool,
}

impl Prior {
    fn slot(f: &Fields) -> (String, String) {
        (string(f, "asset"), string(f, "direction"))
    }

    // A Ledger operation hash can rule out a collision. It cannot on its
    // own identify a wallet, since one chain transaction may pay several.
    fn operation(f: &Fields) -> String {
        let id = string(f, "external_id");
        if id.starts_with("ledgerlive:") {
            String::new()
        } else {
            id
        }
    }

    fn different_operation(&self, f: &Fields) -> bool {
        let id = Self::operation(f);
        !id.is_empty()
            && self
                .ledger_ids
                .get(&Self::slot(f))
                .is_some_and(|ids| !ids.contains("") && !ids.contains(&id))
    }

    // Only a complete, included receipt in this very file can establish
    // the destination for an additional account sharing its operation.
    fn additional_account(&self, f: &Fields) -> bool {
        let account = repeat::account(Format::LedgerLive, f);
        !Self::operation(f).is_empty()
            && !account.is_empty()
            && self
                .ledger_accounts
                .get(&ledgerlive::leg(f))
                .is_some_and(|names| !names.contains("") && !names.contains(&account))
    }

    fn from_rows(rows: Vec<Fields>, format: Format, receipts: &BTreeSet<repeat::Proof>) -> Self {
        let mut prior = Prior::default();
        for row in rows {
            let proof = repeat::proof(format, &row);
            let wallet = string(&row, "wallet_id");
            let excluded = integer_or_zero(row.get("excluded")) != 0;
            prior
                .slots
                .entry(Self::slot(&row))
                .or_default()
                .push(Stored {
                    id: string(&row, "id"),
                    wallet: wallet.clone(),
                    proof,
                    terms: Terms::of(format.name(), &row),
                    taken: excluded,
                });
            if format == Format::LedgerLive {
                let names = prior
                    .ledger_accounts
                    .entry(ledgerlive::leg(&row))
                    .or_default();
                if !excluded && proof.is_some_and(|p| receipts.contains(&p)) {
                    names.insert(repeat::account(format, &row));
                } else {
                    names.insert(String::new());
                }
                prior
                    .ledger_ids
                    .entry(Self::slot(&row))
                    .or_default()
                    .insert(Self::operation(&row));
            }
            if let Some(key) = proof {
                let holders = if excluded {
                    &mut prior.excluded
                } else {
                    &mut prior.owners
                };
                holders.entry(key).or_default().insert(wallet);
            }
        }
        prior
    }

    /// Whether a stored row that the file does not repeat moves the coins of
    /// `f`. Each stored row answers once.
    fn same_coins(
        &mut self,
        format: Format,
        incoming: &Normal,
        receipts: &BTreeSet<repeat::Proof>,
    ) -> bool {
        let Some(terms) = Terms::read(format, incoming) else {
            return false;
        };
        let f = &incoming.record.fields;
        let stored = self.slots.get_mut(&Self::slot(f)).and_then(|rows| {
            rows.iter_mut().find(|row| {
                !row.taken
                    && row.proof.is_none_or(|proof| !receipts.contains(&proof))
                    && (row.terms.as_ref())
                        .is_some_and(|t| t.same_quantity(&terms) && !t.separate(&terms))
            })
        });
        if let Some(row) = stored {
            row.taken = true;
            return true;
        }
        false
    }
}

/// Whether a stored row under the same provider id agrees with the export.
fn compatible(previous: &Fields, incoming: &Normal, format: Format) -> bool {
    let from = &incoming.account;
    let incoming = &incoming.record.fields;
    if [
        "occurred_at",
        "amount",
        "fee",
        "amount_includes_fee",
        "direction",
        "asset",
        "external_id",
    ]
    .iter()
    .any(|key| previous.get(*key) != incoming.get(*key))
    {
        return false;
    }
    let to = repeat::account(format, previous);
    if !from.is_empty() && !to.is_empty() && *from != to {
        return false;
    }
    let currency = string(incoming, "fiat_currency");
    if !currency.is_empty() && currency != string(previous, "fiat_currency") {
        return false;
    }
    ["fiat_value_exact", "fiat_rate_exact"].iter().all(|key| {
        let value = string(incoming, key);
        value.is_empty()
            || matches!((dec(&value), dec(&string(previous, key))), (Ok(a), Ok(b)) if a == b)
    })
}

/// A provider's own id, as opposed to one an importer made from the row.
fn own_id(fields: &Fields) -> bool {
    let id = string(fields, "external_id");
    !id.is_empty()
        && !exchange_api::derived_id(&id)
        && synthetic_csv_identity(&id, &string(fields, "raw_json")).is_none()
}

/// Wallets holding the record under its own id. A transaction another wallet
/// took part in with a different amount is that wallet's share.
fn holders(
    conn: &Connection,
    profile: &str,
    format: Format,
    incoming: &Normal,
) -> Result<BTreeSet<String>, AppError> {
    let fields = &incoming.record.fields;
    let rows = query_fields(
        conn,
        "SELECT wallet_id,external_id,occurred_at,direction,asset,amount,fee,amount_includes_fee,
            kind,counterparty,pricing_external_ref,fiat_currency,fiat_value_exact,raw_json
         FROM transactions WHERE profile_id=? AND external_id=? AND +direction=? AND +asset=?
           AND COALESCE(excluded,0)=0",
        params![
            profile,
            string(fields, "external_id"),
            string(fields, "direction"),
            string(fields, "asset")
        ],
    )?;
    if rows.is_empty() {
        return Ok(BTreeSet::new());
    }
    let Some(terms) = Terms::read(format, incoming) else {
        return Ok(BTreeSet::new());
    };
    // The hash names the whole transaction, not an individual output.
    // Leave unproven receipts to the cross-wallet review in Claims.
    let receipt = string(fields, "direction") == "inbound"
        && exchange_api::chain_hash(&string(fields, "external_id"));
    Ok(rows
        .iter()
        .filter(|row| {
            !receipt
                || !incoming.account.is_empty() && incoming.account == repeat::account(format, row)
                || incoming.proof.is_some() && incoming.proof == repeat::proof(format, row)
        })
        .filter(|row| Terms::of(format.name(), row).is_some_and(|t| t.same_quantity(&terms)))
        .map(|row| string(row, "wallet_id"))
        .collect())
}

pub(super) fn evidence(
    conn: &Connection,
    profile: &str,
    format: Format,
    records: &[Normal],
) -> Result<Evidence, AppError> {
    let mut found = Evidence::default();
    let exchange = exchange_api::account(format, None);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut swaps = repeat::SwapReferences::load(conn, profile, None, format)?;
    let mut times = BTreeMap::<String, Prior>::new();
    let receipts: BTreeSet<_> = records.iter().filter_map(|row| row.proof).collect();
    for row in records {
        let Normal {
            at, record, proof, ..
        } = row;
        if Instant::now() >= deadline {
            found.incomplete = true;
            break;
        }
        let f = &record.fields;
        let mut like = None;
        let mut conflict = |wallets, reason, same_coins, like: &Option<String>| {
            found.conflicts.push(Conflict {
                at: *at,
                wallets,
                reason,
                same_coins,
                like: like.clone(),
            });
        };
        let reference = swaps.conflicts(format, f);
        if reference {
            // Looked at below: the trade is in the book, told differently.
        } else if let Some(exchange) = exchange {
            let holders = exchange_api::holding(conn, profile, exchange, "", record)?;
            for id in &holders {
                let stored = lookup(conn, id, record, &fingerprint(id, record))?;
                if !(stored.as_ref()).is_some_and(|stored| compatible(stored, row, format)) {
                    // Another account under the same number is no other
                    // telling of one movement.
                    let same = stored.is_some_and(|stored| {
                        let account = repeat::account(format, &stored);
                        let one =
                            account.is_empty() || row.account.is_empty() || account == row.account;
                        let stored = Terms::of(format.name(), &stored);
                        one && (stored.zip(Terms::read(format, row)))
                            .is_some_and(|(stored, row)| stored.same_quantity(&row))
                    });
                    conflict([id.clone()].into(), "changed", same, &like);
                }
            }
            if !holders.is_empty() {
                found.wallets.extend(holders);
                continue;
            }
        } else if own_id(f) {
            let holders = holders(conn, profile, format, row)?;
            if !holders.is_empty() {
                found.wallets.extend(holders);
                continue;
            }
        }
        let instant = string(f, "occurred_at");
        let prior = match times.entry(instant) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let rows = repeat::previous(conn, profile, None, format, e.key())?;
                e.insert(Prior::from_rows(rows, format, &receipts))
            }
        };
        if reference {
            let same = prior.same_coins(format, row, &receipts);
            conflict(BTreeSet::new(), "reference", same, &like);
            continue;
        }
        let Some(occupied) = prior.slots.get(&Prior::slot(f)) else {
            continue;
        };
        let wallets: BTreeSet<_> = occupied.iter().map(|row| row.wallet.clone()).collect();
        if let [only] = &occupied[..] {
            like = Some(only.id.clone());
        }
        if let Some(ids) = proof.and_then(|key| prior.excluded.get(&key)) {
            conflict(ids.clone(), "excluded", false, &like);
        } else if let Some(ids) = proof.and_then(|key| prior.owners.get(&key)) {
            found.wallets.extend(ids.iter().cloned());
        } else if format == Format::LedgerLive {
            if !(prior.different_operation(f) || prior.additional_account(f)) {
                let same = prior.same_coins(format, row, &receipts);
                conflict(wallets, "same_time", same, &like);
            }
        // Two tables at one instant are two sources (`gaps::told`).
        } else if !own_id(f) && format != Format::Ledger {
            let same = prior.same_coins(format, row, &receipts);
            conflict(wallets, "same_time", same, &like);
        }
    }
    Ok(found)
}

/// Confirm an earlier import of the exact source cells under the same plan.
/// A matching amount, timestamp or normalized record alone is insufficient.
pub(super) fn continues_table(
    conn: &Connection,
    profile: &str,
    mapping: &str,
    records: &[Normal],
    wallet: &str,
) -> Result<bool, AppError> {
    let keys: BTreeSet<_> = records
        .iter()
        .filter_map(|row| super::table_match::source_key(&row.record.fields))
        .collect();
    let mut statement = conn
        .prepare(
            "SELECT t.raw_json FROM import_batches b
         JOIN import_batch_transactions bt ON bt.batch_id=b.id
         JOIN transactions t ON t.id=bt.transaction_id
         WHERE b.profile_id=?1 AND b.source_format=?2 AND b.column_map_json=?3
         AND t.profile_id=b.profile_id AND t.wallet_id=b.wallet_id AND b.wallet_id=?4
         AND COALESCE(t.excluded,0)=0 AND t.raw_json IS NOT NULL",
        )
        .map_err(database_error)?;
    let mut rows = statement
        .query(params![profile, Format::Ledger.name(), mapping, wallet])
        .map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let text = row
            .get_ref(0)
            .map_err(database_error)?
            .as_str()
            .unwrap_or_default();
        let Ok(raw) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        if raw[super::table_match::SOURCE_ROW]
            .as_str()
            .is_some_and(|key| keys.contains(key))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Wallets an earlier import of these very bytes still feeds, even when the
/// original path is gone. A run that was rolled back is no evidence.
pub(super) fn same_bytes(
    conn: &Connection,
    profile: &str,
    format: Format,
    digest: &str,
) -> Result<BTreeSet<String>, AppError> {
    conn.prepare(
        "SELECT DISTINCT b.wallet_id FROM import_batches b
         JOIN wallets w ON w.id=b.wallet_id AND w.profile_id=b.profile_id
         WHERE b.profile_id=?1 AND b.source_format=?2 AND b.file_sha256=?3
         AND EXISTS (SELECT 1 FROM import_batch_transactions bt
             JOIN transactions t ON t.id=bt.transaction_id
             WHERE bt.batch_id=b.id AND t.wallet_id=b.wallet_id AND t.profile_id=b.profile_id
             AND COALESCE(t.excluded,0)=0)",
    )
    .and_then(|mut statement| {
        statement
            .query_map(params![profile, format.name(), digest], |r| r.get(0))?
            .collect()
    })
    .map_err(database_error)
}

/// The purchases of a tax tool's export that look like a stored purchase
/// moved to another date: `wallet` holds one the export no longer has, and
/// the export has one with the same details the wallet never had. Whole
/// histories and subsets of them do neither. Returns the stored one with each.
/// A transfer recurs with every detail but its date, such as one withdrawal a
/// year, so only another time of that day moves it (`gaps::shifted`).
pub(super) fn redated(
    conn: &Connection,
    wallet: &str,
    format: Format,
    records: &[Normal],
) -> Result<BTreeMap<usize, String>, AppError> {
    if !format.migration() {
        return Ok(BTreeMap::new());
    }
    #[derive(Default)]
    struct Dates {
        incoming: BTreeMap<String, usize>,
        stored: BTreeMap<String, String>,
    }
    let mut purchases = BTreeMap::<repeat::Proof, Dates>::new();
    for Normal { at, record, .. } in records {
        let fields = &record.fields;
        if ["", "deposit", "withdrawal"].contains(&&*string(fields, "kind")) {
            continue;
        }
        if let Some(key) = repeat::without_date(format, &string(fields, "raw_json")) {
            let dates = purchases.entry(key).or_default();
            dates
                .incoming
                .entry(string(fields, "occurred_at"))
                .or_insert(*at);
        }
    }
    for row in query_fields(
        conn,
        "SELECT t.id, t.occurred_at, t.raw_json FROM transactions t
         JOIN import_batch_transactions bt ON bt.transaction_id=t.id
         JOIN import_batches b ON b.id=bt.batch_id AND b.wallet_id=t.wallet_id
         WHERE t.wallet_id=?1 AND b.source_format=?2 AND t.raw_json IS NOT NULL ORDER BY t.rowid",
        params![wallet, format.name()],
    )? {
        if let Some(dates) = repeat::without_date(format, &string(&row, "raw_json"))
            .and_then(|key| purchases.get_mut(&key))
        {
            let (date, id) = (string(&row, "occurred_at"), string(&row, "id"));
            dates.stored.entry(date).or_insert(id);
        }
    }
    let mut moved = BTreeMap::new();
    for Dates { incoming, stored } in purchases.into_values() {
        let gone = (stored.iter().filter(|(at, _)| !incoming.contains_key(*at))).map(|(_, id)| id);
        let new = incoming.iter().filter(|(at, _)| !stored.contains_key(*at));
        moved.extend(new.zip(gone).map(|((_, at), id)| (*at, id.clone())));
    }
    Ok(moved)
}

pub(super) enum Account {
    Same,
    Different,
    Unknown,
}

/// A label such as Bitstamp's "Main Account" can rule out a different
/// account, but only a provider user ID positively identifies a customer.
pub(super) fn account(
    conn: &Connection,
    wallet: &str,
    format: Format,
    records: &[Normal],
) -> Result<Account, AppError> {
    // Ledger Live can contain multiple accounts in one wallet.
    if format == Format::LedgerLive || repeat::account_column(format).is_none() {
        return Ok(Account::Unknown);
    }
    let named = |fields: &Fields| Some(repeat::account(format, fields)).filter(|a| !a.is_empty());
    let incoming: BTreeSet<_> = records
        .iter()
        .map(|row| row.account.clone())
        .filter(|account| !account.is_empty())
        .collect();
    let stored: BTreeSet<_> = query_fields(
        conn,
        "SELECT t.raw_json FROM transactions t WHERE t.wallet_id=?1 AND t.raw_json IS NOT NULL
           AND EXISTS (SELECT 1 FROM import_batch_transactions bt
             JOIN import_batches b ON b.id=bt.batch_id
             WHERE bt.transaction_id=t.id AND b.source_format=?2)",
        params![wallet, format.name()],
    )?
    .iter()
    .filter_map(named)
    .collect();
    if !incoming.is_empty() && !stored.is_empty() && incoming.is_disjoint(&stored) {
        return Ok(Account::Different);
    }
    if format == Format::BinanceHistory
        && incoming.len() == 1
        && incoming == stored
        && records.iter().all(|row| !row.account.trim().is_empty())
    {
        return Ok(Account::Same);
    }
    Ok(Account::Unknown)
}
