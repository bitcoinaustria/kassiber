//! Which rows of a file the book already holds in another wallet, so the
//! same coins are never booked twice. The planner adds every file it accepts,
//! and the next file is checked against those rows too.
//!
//! An exact repeat is left out by itself. Rows that only partly agree are the
//! user's to decide; if they take the file, a row that moves the same coins
//! still stays out and only a different movement is imported.
use super::super::{csv, query_fields, string, text, Connection, Fields, Format, Record};
use super::overlap::{slot, Reference, Slot, Terms};
use kassiber_envelope::AppError;
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct Leg {
    wallet: String,
    /// The file of this plan that brings the row, if the book has it not yet.
    file: Option<usize>,
    slot: Slot,
    terms: Terms,
    /// A wallet whose keys show the chain's own record of the movement.
    observed: bool,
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
    /// Positions of rows that must not be stored again.
    pub rows: BTreeSet<usize>,
    /// Wallets holding a row that agrees only partly, when the user has not
    /// decided yet.
    pub undecided: BTreeSet<String>,
    /// Wallets holding the repeated rows.
    pub holders: BTreeSet<String>,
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
            let observed = matches!(
                string(&fields, "wallet_kind").as_str(),
                "descriptor" | "silent-payment" | "xpub"
            );
            claims.add(&wallet, None, &format, &fields, observed);
        }
        Ok(claims)
    }

    fn add(
        &mut self,
        wallet: &str,
        file: Option<usize>,
        format: &str,
        fields: &Fields,
        observed: bool,
    ) {
        let slot = slot(fields);
        let Some(terms) = Terms::of(format, fields) else {
            return;
        };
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
            observed,
        });
    }

    /// Adds the rows a planned file brings into `wallet`.
    pub(super) fn extend(
        &mut self,
        wallet: &str,
        file: usize,
        format: Format,
        records: &[(usize, Record)],
        repeats: &BTreeSet<usize>,
    ) {
        for (_, record) in records.iter().filter(|(at, _)| !repeats.contains(at)) {
            self.add(wallet, Some(file), format.name(), &record.fields, false);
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
    /// its provider ids with the destination's own.
    /// `decided`: the user chose to take the file although parts of it are in
    /// the book.
    pub(super) fn repeats(
        &self,
        destination: &str,
        format: Format,
        rows: &[csv::Row],
        records: &[(usize, Record)],
        decided: bool,
    ) -> Repeats {
        let mut found = Repeats::default();
        let incoming: Vec<(usize, Slot, Terms)> = records
            .iter()
            .filter_map(|(at, record)| {
                let terms = Terms::of(format.name(), &record.fields)?;
                Some((*at, slot(&record.fields), terms))
            })
            .collect();
        let elsewhere = |legs: Option<&Vec<usize>>| -> Vec<usize> {
            let mut legs = legs.cloned().unwrap_or_default();
            legs.retain(|&leg| self.legs[leg].wallet != destination);
            legs
        };
        // A tax tool's row that a watched wallet shows by its transaction, or
        // by time and amount, is set aside for review when it is stored
        // (`tax_platform::reconcile`), so it is not asked about here.
        let reconciled = |slot: &Slot, terms: &Terms| {
            let same = |legs: Option<&Vec<usize>>, by_id: bool| {
                legs.into_iter().flatten().any(|&leg| {
                    let leg = &self.legs[leg];
                    leg.observed && (by_id || leg.terms.same_amount(terms))
                })
            };
            let chain = terms.identity(slot).filter(|id| id.chain());
            format.migration()
                && (same(self.slots.get(slot), false)
                    || chain.is_some_and(|id| same(self.identities.get(&id), true)))
        };
        let incoming: Vec<_> = incoming
            .into_iter()
            .filter(|(_, slot, terms)| !reconciled(slot, terms))
            .collect();
        // The leg each repeated row stands for. One leg answers for one row.
        let mut taken = BTreeMap::<usize, usize>::new();
        let mut spent = BTreeSet::<usize>::new();
        for (at, slot, terms) in &incoming {
            let hit = elsewhere(self.slots.get(slot))
                .into_iter()
                .find(|leg| !spent.contains(leg) && self.legs[*leg].terms.matches(terms));
            if let Some(leg) = hit {
                spent.insert(leg);
                taken.insert(*at, leg);
            }
        }
        let mut open = Vec::new();
        for (at, slot, terms) in &incoming {
            if taken.contains_key(at) {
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
            open.push(holder);
            if !decided {
                continue;
            }
            let hit = named.or_else(|| {
                same_time
                    .into_iter()
                    .find(|leg| !spent.contains(leg) && self.legs[*leg].terms.same_quantity(terms))
            });
            if let Some(leg) = hit {
                spent.insert(leg);
                taken.insert(*at, leg);
            }
        }
        // Half a swap is a sale or purchase that never happened: its legs
        // stay out together, once the user has decided.
        let mut swaps = BTreeMap::<String, Vec<usize>>::new();
        for (at, _) in records {
            let reference = text(&rows[*at].data, "swap_ref");
            if !reference.is_empty() {
                swaps.entry(reference).or_default().push(*at);
            }
        }
        for legs in swaps.into_values() {
            let Some(&held) = legs.iter().find_map(|at| taken.get(at)) else {
                continue;
            };
            if legs.iter().all(|at| taken.contains_key(at)) {
                continue;
            }
            open.push(held);
            if decided {
                for at in legs {
                    taken.entry(at).or_insert(held);
                }
            }
        }
        for &leg in taken.values().chain(&open) {
            found.files.extend(self.legs[leg].file);
        }
        if !decided {
            found.undecided = open
                .into_iter()
                .map(|leg| self.legs[leg].wallet.clone())
                .collect();
        }
        found.holders = taken
            .values()
            .map(|&leg| self.legs[leg].wallet.clone())
            .collect();
        found.rows = taken.into_keys().collect();
        found
    }
}
