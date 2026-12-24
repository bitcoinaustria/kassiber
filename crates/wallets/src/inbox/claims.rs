//! Which rows of a file the book already holds in another wallet, so the
//! same coins are never booked twice. The planner adds every file it accepts,
//! and the next file is checked against those rows too.
//!
//! A row that moves the same coins as a stored one stays out by itself. One
//! that agrees with it only partly is stored for review and counts nothing
//! until the user takes it.
use super::super::{
    csv, database_error, exchange_api, query_fields, string, text, Connection, Format,
};
use super::overlap::{slot, Reference, Slot, Terms};
use super::Normal;
use kassiber_envelope::AppError;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct Leg {
    wallet: String,
    /// The file of this plan that brings the row, if the book has it not yet.
    file: Option<usize>,
    slot: Slot,
    terms: Terms,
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
    /// Positions of rows that agree only partly with a stored one.
    pub partly: BTreeSet<usize>,
    /// Files of this plan whose rows this file relies on.
    pub files: BTreeSet<usize>,
}

impl Claims {
    /// Every row the book counts. An excluded row holds no coins.
    pub(super) fn load(conn: &Connection, profile: &str) -> Result<Self, AppError> {
        let mut claims = Self::default();
        for fields in query_fields(
            conn,
            "SELECT t.wallet_id,t.occurred_at,t.direction,t.asset,t.amount,t.fee,t.amount_includes_fee,
                t.kind,t.counterparty,t.external_id,t.pricing_external_ref,t.fiat_currency,
                t.fiat_value_exact,t.raw_json,w.kind AS wallet_kind,
                (SELECT b.source_format FROM import_batch_transactions bt
                   JOIN import_batches b ON b.id=bt.batch_id
                   WHERE bt.transaction_id=t.id LIMIT 1) AS source_format
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE t.profile_id=? AND COALESCE(t.excluded,0)=0",
            [profile],
        )? {
            let mut format = string(&fields, "source_format");
            if format.is_empty() {
                format = format!("{}_csv", string(&fields, "wallet_kind"));
            }
            let wallet = string(&fields, "wallet_id");
            if let Some(terms) = Terms::of(&format, &fields) {
                claims.add(&wallet, None, slot(&fields), terms);
            }
        }
        Ok(claims)
    }

    fn add(&mut self, wallet: &str, file: Option<usize>, slot: Slot, terms: Terms) {
        let at = self.legs.len();
        if let Some(identity) = terms.identity(&slot) {
            self.identities.entry(identity).or_default().push(at);
        }
        self.slots.entry(slot.clone()).or_default().push(at);
        self.legs.push(Leg {
            wallet: wallet.to_owned(),
            file,
            slot,
            terms,
        });
    }

    /// Adds the rows a planned file brings into `wallet`.
    pub(super) fn extend(
        &mut self,
        wallet: &str,
        file: usize,
        format: Format,
        records: &[Normal],
        repeats: &BTreeSet<usize>,
    ) {
        for row in records.iter().filter(|row| !repeats.contains(&row.at)) {
            if let Some(terms) = Terms::read(format, row) {
                self.add(wallet, Some(file), slot(&row.record.fields), terms);
            }
        }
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
    /// the book.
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
        // The leg each repeated row stands for. One leg answers for one row.
        let mut taken = BTreeMap::<usize, usize>::new();
        let mut spent = BTreeSet::<usize>::new();
        for (row, slot, terms) in &incoming {
            let hit = elsewhere(self.slots.get(slot))
                .into_iter()
                .find(|leg| !spent.contains(leg) && self.legs[*leg].terms.matches(terms));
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
                .and_then(|id| elsewhere(self.identities.get(&id)).into_iter().next())
                .or_else(|| self.retold(destination, slot, terms));
            let same_time: Vec<usize> = elsewhere(self.slots.get(slot))
                .into_iter()
                .filter(|&leg| !self.legs[leg].terms.separate(terms))
                .collect();
            let Some(&holder) = named.iter().chain(&same_time).next() else {
                continue;
            };
            let same = |leg: &usize| self.legs[*leg].terms.same_quantity(terms);
            let hit = named.filter(|leg| decided || same(leg)).or_else(|| {
                same_time
                    .into_iter()
                    .find(|leg| !spent.contains(leg) && same(leg))
            });
            if let Some(leg) = hit {
                spent.insert(leg);
                taken.insert(row.at, leg);
                continue;
            }
            found.files.extend(self.legs[holder].file);
            if !decided {
                found.partly.insert(row.at);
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

/// Half a swap is a sale or purchase that never happened: its legs and its
/// fee stay together, out if one leg does. A swap is never held: excluded legs
/// cannot be paired, and once taken they would count as a sale and a purchase.
/// One whose legs are all in the book by time and amount (`told`) stays out;
/// `false` leaves another one to the user.
pub(super) fn whole_swaps(
    rows: &[csv::Row],
    records: &[Normal],
    out: &mut BTreeMap<usize, String>,
    held: &mut BTreeSet<usize>,
    told: &BTreeMap<usize, String>,
) -> bool {
    let mut swaps = BTreeMap::<String, Vec<usize>>::new();
    // A fee in a third asset is a row of its own, named after its swap.
    let mut stems = BTreeMap::<String, String>::new();
    for Normal { at, record, .. } in records {
        let reference = text(&rows[*at].data, "swap_ref");
        if reference.is_empty() {
            continue;
        }
        let id = string(&record.fields, "external_id");
        let stem = id.strip_suffix(":in").or(id.strip_suffix(":out"));
        for stem in [stem.unwrap_or(&id), &reference] {
            stems.insert(stem.to_owned(), reference.clone());
        }
        swaps.entry(reference).or_default().push(*at);
    }
    for Normal { at, record, .. } in records {
        if string(&record.fields, "kind") != "fee" || swaps.is_empty() {
            continue;
        }
        let id = string(&record.fields, "external_id");
        let swap = (id.rfind(":fee")).and_then(|end| stems.get(&id[..end]));
        if let Some(legs) = swap.and_then(|swap| swaps.get_mut(swap)) {
            legs.push(*at);
        }
    }
    for legs in swaps.into_values() {
        let known = |at: &usize| out.get(at).or_else(|| told.get(at));
        // The two assets come first, the fee after them.
        let whole = legs.iter().take(2).all(|at| known(at).is_some());
        if !whole && legs.iter().any(|at| held.contains(at)) {
            return false;
        }
        if let Some(holder) = legs.iter().find_map(known).cloned() {
            for at in legs {
                held.remove(&at);
                out.entry(at).or_insert_with(|| holder.clone());
            }
        }
    }
    true
}
