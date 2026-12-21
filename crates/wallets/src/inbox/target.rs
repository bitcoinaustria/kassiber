//! A destination hint for one rechecked local export. Never select by
//! wallet name, transaction time, amount, or a tax tool's exchange column.
use super::super::{
    assets, database_error, dec, exchange_api, fingerprint, integer_or_zero, ledgerlive, lookup,
    repeat, string, Connection, Fields, Format, Record,
};
use super::SelectedFile;
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::params;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

// Keep the evidence for one instant compact even when a file contains many
// deposits in the same second. Never use a partial row to pick a destination.
#[derive(Default)]
struct Prior {
    owners: BTreeMap<repeat::Proof, BTreeSet<String>>,
    occupied: BTreeSet<(String, String)>,
    ledger_ids: BTreeMap<(String, String), BTreeSet<String>>,
    ledger_accounts: BTreeMap<ledgerlive::Leg, BTreeSet<String>>,
    excluded: BTreeSet<repeat::Proof>,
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
            prior.occupied.insert(Self::slot(&row));
            if format == Format::LedgerLive {
                let names = prior
                    .ledger_accounts
                    .entry(ledgerlive::leg(&row))
                    .or_default();
                if integer_or_zero(row.get("excluded")) == 0
                    && proof.is_some_and(|p| receipts.contains(&p))
                {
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
                if integer_or_zero(row.get("excluded")) != 0 {
                    prior.excluded.insert(key);
                } else {
                    prior
                        .owners
                        .entry(key)
                        .or_default()
                        .insert(string(&row, "wallet_id"));
                }
            }
        }
        prior
    }
}

fn compatible(previous: &Fields, incoming: &Fields, format: Format) -> bool {
    if integer_or_zero(previous.get("excluded")) != 0
        || [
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
    let from = repeat::account(format, incoming);
    let to = repeat::account(format, previous);
    if !from.is_empty() && !to.is_empty() && from != to {
        return false;
    }
    let currency = string(incoming, "fiat_currency");
    if !currency.is_empty() && currency != string(previous, "fiat_currency") {
        return false;
    }
    for key in ["fiat_value_exact", "fiat_rate_exact"] {
        let value = string(incoming, key);
        if !value.is_empty() {
            let (Ok(a), Ok(b)) = (dec(&value), dec(&string(previous, key))) else {
                return false;
            };
            if a != b {
                return false;
            }
        }
    }
    true
}

pub(super) struct Checked {
    pub(super) record: Record,
    pub(super) proof: Option<repeat::Proof>,
}

pub(super) enum Destination {
    New,
    Matched(String),
    Review,
}

impl SelectedFile {
    // A previous purchase may have been redated. Allow a new occurrence
    // when the export still contains all the old dates, and allow subsets
    // on replay. A simultaneous removal and addition needs review.
    pub(super) fn shifted_purchase(
        &self,
        conn: &Connection,
        wallet: &str,
    ) -> Result<bool, AppError> {
        if !self.format.migration() {
            return Ok(false);
        }
        let mut dates = BTreeMap::new();
        for row in &self.checked {
            let fields = &row.record.fields;
            if let Some(key) = repeat::without_date(self.format, &string(fields, "raw_json")) {
                let (new, _) = dates
                    .entry(key)
                    .or_insert_with(|| (BTreeSet::new(), BTreeSet::new()));
                new.insert(string(fields, "occurred_at"));
            }
        }
        let mut statement = conn
            .prepare_cached(
                "SELECT t.occurred_at, t.raw_json FROM transactions t
             JOIN import_batch_transactions bt ON bt.transaction_id=t.id
             JOIN import_batches b ON b.id=bt.batch_id AND b.wallet_id=t.wallet_id
             WHERE t.wallet_id=?1 AND b.source_format=?2 AND t.raw_json IS NOT NULL",
            )
            .map_err(database_error)?;
        let mut rows = statement
            .query(params![wallet, self.format.name()])
            .map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            let raw: String = row.get(1).map_err(database_error)?;
            if let Some((_, old)) =
                repeat::without_date(self.format, &raw).and_then(|key| dates.get_mut(&key))
            {
                old.insert(row.get::<_, String>(0).map_err(database_error)?);
            }
        }
        Ok(dates
            .values()
            .any(|(new, old)| !new.is_subset(old) && !old.is_subset(new)))
    }

    pub(super) fn destination(
        &self,
        conn: &Connection,
        profile: &str,
        digest: &str,
    ) -> Result<Destination, AppError> {
        let format = self.format;
        // A run that was rolled back or only skipped rows is insufficient.
        // Match file contents even when the original path has disappeared.
        let mut statement = conn
            .prepare(
                "SELECT DISTINCT b.wallet_id FROM import_batches b
             JOIN wallets w ON w.id=b.wallet_id AND w.profile_id=b.profile_id
             WHERE b.profile_id=?1 AND b.source_format=?2 AND b.file_sha256=?3
             AND EXISTS (SELECT 1 FROM import_batch_transactions bt
                 JOIN transactions t ON t.id=bt.transaction_id
                 WHERE bt.batch_id=b.id AND t.wallet_id=b.wallet_id AND t.profile_id=b.profile_id
                 AND COALESCE(t.excluded,0)=0) LIMIT 2",
            )
            .map_err(database_error)?;
        let mut wallets = statement
            .query_map(params![profile, format.name(), digest], |r| {
                r.get::<_, String>(0)
            })
            .map_err(database_error)?
            .collect::<Result<BTreeSet<_>, _>>()
            .map_err(database_error)?;
        let exchange = exchange_api::account(format, None);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut swaps = repeat::SwapReferences::load(conn, profile, None, format)?;
        let mut times = BTreeMap::<String, Prior>::new();
        let receipts = if format == Format::LedgerLive {
            self.checked.iter().filter_map(|row| row.proof).collect()
        } else {
            BTreeSet::new()
        };
        for Checked { record, proof } in &self.checked {
            if swaps.conflicts(format, &record.fields) {
                return Ok(Destination::Review);
            }
            let f = &record.fields;
            let holders = match exchange {
                Some(exchange) => exchange_api::holding(conn, profile, exchange, "", record)?,
                None => vec![],
            };
            if holders.is_empty() {
                let at = string(f, "occurred_at");
                let entries = match times.entry(at) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        let rows = repeat::previous(conn, profile, None, format, e.key())?;
                        e.insert(Prior::from_rows(rows, format, &receipts))
                    }
                };
                if entries.occupied.contains(&Prior::slot(f)) {
                    let Some(key) = *proof else {
                        return Ok(Destination::Review);
                    };
                    if entries.excluded.contains(&key) {
                        return Ok(Destination::Review);
                    }
                    if let Some(ids) = entries.owners.get(&key) {
                        wallets.extend(ids.iter().cloned());
                    } else if !(exchange.is_some()
                        && exchange_api::provider_id(&string(f, "external_id"))
                        || format == Format::LedgerLive
                            && (entries.different_operation(f) || entries.additional_account(f)))
                    {
                        // One exact row cannot license another ambiguous movement.
                        return Ok(Destination::Review);
                    }
                }
            }
            for id in holders {
                let Some(previous) = lookup(conn, &id, record, &fingerprint(&id, record))? else {
                    return Ok(Destination::Review);
                };
                if !compatible(&previous, f, format) {
                    return Ok(Destination::Review);
                }
                wallets.insert(id);
            }
            if wallets.len() > 1 || Instant::now() >= deadline {
                return Ok(Destination::Review);
            }
        }
        let Some(id) = wallets.pop_first() else {
            return Ok(Destination::New);
        };
        if id.is_empty() || id == "__new__" || !wallets.is_empty() {
            return Ok(Destination::Review);
        }
        if self.crypto && assets::Scope::of_wallet(conn, &id)? != assets::Scope::Crypto {
            return Ok(Destination::Review);
        }
        Ok(Destination::Matched(id))
    }
}
