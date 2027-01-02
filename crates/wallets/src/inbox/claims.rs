//! Which rows of a file the book already holds in another wallet, so the
//! same coins are never booked twice. The planner adds every file it accepts,
//! and the next file is checked against those rows too.
//!
//! A row that surely moves the same coins as a stored one stays out by itself.
//! One that may, or that agrees with it only partly, is stored for review and
//! counts nothing until the user takes it (`same`).
use super::super::{database_error, exchange_api, query_fields, string, Connection, Format};
use super::overlap::{slot, Reference, Slot, Terms};
use super::same::{apart, exchange, Twin};
use super::{Normal, Waiting, OTHER_AMOUNT, REPEATS};
use kassiber_envelope::AppError;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct Leg {
    wallet: String,
    /// The file of this plan that brings the row, if the book has it not yet.
    file: Option<usize>,
    slot: Slot,
    terms: Terms,
    exchange: Option<&'static str>,
    row: Twin,
}

#[derive(Default)]
pub(super) struct Claims {
    legs: Vec<Leg>,
    slots: HashMap<Slot, Vec<usize>>,
    identities: BTreeMap<Reference, Vec<usize>>,
}

/// What a file repeats of the rest of the book.
#[derive(Default)]
pub(super) struct Repeats {
    /// Positions of rows that must not be stored again, and the wallet
    /// holding each.
    pub rows: BTreeMap<usize, String>,
    /// Positions of rows that may repeat a stored one or share its moment.
    pub partly: BTreeMap<usize, Waiting>,
    /// Files of this plan whose rows this file relies on.
    pub files: BTreeSet<usize>,
}

impl Claims {
    /// Every row the book counts. An excluded row holds no coins.
    pub(super) fn load(
        conn: &Connection,
        profile: &str,
        native: Option<(Format, &str)>,
    ) -> Result<Self, AppError> {
        let mut claims = Self::default();
        claims.read_counted(conn, profile, None, native)?;
        Ok(claims)
    }

    /// Only inserted rows belong to an import batch. A skipped row
    /// already has a claim and must not consume a second occurrence.
    pub(super) fn read_counted(
        &mut self,
        conn: &Connection,
        profile: &str,
        added: Option<(&str, usize)>,
        native: Option<(Format, &str)>,
    ) -> Result<(), AppError> {
        let (filter, key) = match added {
            None => ("t.profile_id=?", profile),
            Some((batch, _)) => (
                "t.id IN (SELECT transaction_id FROM import_batch_transactions WHERE batch_id=?)",
                batch,
            ),
        };
        for fields in query_fields(
            conn,
            &format!("SELECT t.id,t.wallet_id,t.occurred_at,t.direction,t.asset,t.amount,t.fee,t.amount_includes_fee,
                t.kind,t.counterparty,t.external_id,t.pricing_external_ref,t.fiat_currency,
                t.fiat_value_exact,t.raw_json,w.kind AS wallet_kind,w.label AS wallet_label,
                (SELECT b.source_format FROM import_batch_transactions bt
                   JOIN import_batches b ON b.id=bt.batch_id
                   WHERE bt.transaction_id=t.id LIMIT 1) AS source_format
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE {filter} AND COALESCE(t.excluded,0)=0 ORDER BY t.rowid"),
            [key],
        )? {
            let mut format = string(&fields, "source_format");
            if format.is_empty() {
                format = format!("{}_csv", string(&fields, "wallet_kind"));
            }
            // In a direct import the native reader owns its own IDs, including
            // split accounts, changed prices and incompatible asset scopes.
            let wallet = string(&fields, "wallet_id");
            // Exchanges with provider IDs reconcile a split account across
            // wallets on write. Other readers only own the destination.
            if native.is_some_and(|(reader, own)| {
                reader.name() == format
                    && (own == wallet || exchange_api::account(reader, None).is_some())
            }) {
                continue;
            }
            if let Some(terms) = Terms::of(&format, &fields) {
                // Trial IDs are private to the plan. Apply finds new rows by their fields.
                let row = Twin::read(&fields, added.is_some());
                self.add(&wallet, added.map(|(_, file)| file), slot(&fields), terms, row);
            }
        }
        Ok(())
    }

    fn add(&mut self, wallet: &str, file: Option<usize>, slot: Slot, terms: Terms, row: Twin) {
        let at = self.legs.len();
        if let Some(identity) = terms.identity(&slot) {
            self.identities.entry(identity).or_default().push(at);
        }
        self.slots.entry(slot.clone()).or_default().push(at);
        self.legs.push(Leg {
            wallet: wallet.to_owned(),
            file,
            slot,
            exchange: exchange(&terms.source),
            terms,
            row,
        });
    }

    /// The files of this plan that bring a chain transaction `text` names.
    pub(super) fn files_named_in(&self, text: &str) -> BTreeSet<usize> {
        let text = text.to_lowercase();
        self.identities
            .iter()
            .filter(|(identity, _)| identity.chain() && text.contains(&identity.id))
            .flat_map(|(_, legs)| legs.iter().filter_map(|&leg| self.legs[leg].file))
            .collect()
    }

    /// A leg in the destination itself under the provider's own id, where the
    /// export tells it differently. The import compares rows by their source
    /// line and would store it beside the first. A chain transaction is
    /// matched by its hash there.
    fn retold(&self, destination: &str, slot: &Slot, terms: &Terms) -> Option<usize> {
        let identity = terms.identity(slot).filter(|id| !id.chain())?;
        let legs: Vec<usize> = (self.identities.get(&identity)?.iter().copied())
            .filter(|&leg| {
                self.legs[leg].wallet == destination && !self.legs[leg].terms.separate(terms)
            })
            .collect();
        let same =
            |leg: &usize| self.legs[*leg].slot == *slot && self.legs[*leg].terms.matches(terms);
        (!legs.iter().any(same)).then(|| legs.first().copied())?
    }

    /// Compares a file bound for `destination` with every other wallet, and
    /// its provider ids with the destination's own. A tax tool's file is
    /// compared with the other wallets account by account (`gaps`), so here
    /// only with its own.
    /// `decided`: the user chose to take the file although parts of it are in
    /// the book. That settles another amount, never a repeat.
    pub(super) fn repeats(
        &self,
        destination: &str,
        format: Format,
        records: &[Normal],
        decided: bool,
    ) -> Repeats {
        let mut found = Repeats::default();
        let incoming: Vec<(&Normal, Slot, Terms)> = records
            .iter()
            .filter_map(|row| Some((row, slot(&row.record.fields), Terms::read(format, row)?)))
            .collect();
        let elsewhere = |legs: Option<&Vec<usize>>| -> Vec<usize> {
            let mut legs = legs.cloned().unwrap_or_default();
            legs.retain(|&leg| !format.migration() && self.legs[leg].wallet != destination);
            legs
        };
        // Two exchanges tell two trades, however alike they are.
        let one =
            |leg: usize, terms: &Terms| !apart(self.legs[leg].exchange, exchange(&terms.source));
        // The leg each repeated row stands for. One leg answers for one row.
        let mut taken = BTreeMap::<usize, usize>::new();
        let mut spent = BTreeSet::<usize>::new();
        for (row, slot, terms) in &incoming {
            let hit = elsewhere(self.slots.get(slot)).into_iter().find(|&leg| {
                let known = &self.legs[leg].terms;
                !spent.contains(&leg)
                    && one(leg, terms)
                    && known.matches(terms)
                    && !terms.ambiguous_receipt(known, slot)
            });
            if let Some(leg) = hit {
                spent.insert(leg);
                taken.insert(row.at, leg);
            }
        }
        for (row, slot, terms) in &incoming {
            if taken.contains_key(&row.at) {
                continue;
            }
            // The provider's own id names one leg even under another date.
            let named = terms
                .identity(slot)
                .and_then(|id| {
                    elsewhere(self.identities.get(&id))
                        .into_iter()
                        .find(|&leg| !self.legs[leg].terms.separate(terms))
                })
                .or_else(|| self.retold(destination, slot, terms));
            let same_time: Vec<usize> = elsewhere(self.slots.get(slot))
                .into_iter()
                .filter(|&leg| one(leg, terms) && !self.legs[leg].terms.separate(terms))
                .collect();
            let Some(&holder) = named.iter().chain(&same_time).next() else {
                continue;
            };
            let same = |leg: &usize| self.legs[*leg].terms.same_quantity(terms);
            if let Some(leg) =
                named.filter(|leg| terms.ambiguous_receipt(&self.legs[*leg].terms, slot))
            {
                found.files.extend(self.legs[leg].file);
                let reason = if same(&leg) { REPEATS } else { OTHER_AMOUNT };
                found.partly.insert(
                    row.at,
                    Waiting::new(reason, vec![self.legs[leg].row.clone()]),
                );
                continue;
            }
            let free: Vec<usize> = (same_time.into_iter())
                .filter(|leg| !spent.contains(leg) && same(leg))
                .collect();
            // One provider at one instant tells one movement. Two sources may.
            let source = &terms.source;
            let sure =
                |leg: &&usize| !source.is_empty() && self.legs[**leg].terms.source == *source;
            let hit = (named.filter(|leg| decided || same(leg)))
                .or_else(|| free.iter().find(sure).copied());
            if let Some(leg) = hit {
                spent.insert(leg);
                taken.insert(row.at, leg);
                continue;
            }
            found.files.extend(self.legs[holder].file);
            if let Some(&leg) = free.first() {
                spent.insert(leg);
                let same = Waiting::new(REPEATS, vec![self.legs[leg].row.clone()]);
                found.partly.insert(row.at, same);
            } else if !decided {
                let other = Waiting::new(OTHER_AMOUNT, vec![self.legs[holder].row.clone()]);
                found.partly.insert(row.at, other);
            }
        }
        found
            .files
            .extend(taken.values().filter_map(|&leg| self.legs[leg].file));
        found.rows = taken
            .into_iter()
            .map(|(at, leg)| (at, self.legs[leg].wallet.clone()))
            .collect();
        found
    }
}

/// Whether holding the row would touch what the book counts. An excluded row
/// that names a shared transaction, such as a CoinJoin, keeps the wallet's
/// own record of it from being recognized (`excluded_receipt_txids`).
pub(super) fn names_shared(
    conn: &Connection,
    profile: &str,
    row: &Normal,
) -> Result<bool, AppError> {
    let fields = &row.record.fields;
    let id = |key: &str| json!(string(fields, key));
    let observed = json!({
        "asset": id("asset"), "external_id": id("external_id"),
        "external_id_kind": id("external_id_kind"), "payment_hash": id("payment_hash"),
        "raw_json": id("raw_json"),
    });
    for id in kassiber_custody::interpretation::observation_ids(&observed) {
        let shared = exchange_api::chain_hash(&id)
            && conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM transactions WHERE profile_id=?1
                       AND external_id IN (?2,upper(?2)) AND COALESCE(excluded,0)=0
                       AND (privacy_boundary IS NOT NULL
                         OR direction='outbound' AND amount=0 AND fee=0))",
                )
                .and_then(|mut found| found.query_row([profile, &id], |r| r.get(0)))
                .map_err(database_error)?;
        if shared {
            return Ok(true);
        }
    }
    Ok(false)
}
