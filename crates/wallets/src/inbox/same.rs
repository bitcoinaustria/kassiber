//! The one rule for the same movement (`kassiber_transactions::same`) on the
//! rows of an import, and the rows of a book a plan names.
use super::super::{database_error, integer_or_zero, read_fields, string, Connection, Fields};
use kassiber_envelope::AppError;
use kassiber_transactions::same::{alike, EIGHTH};
pub(super) use kassiber_transactions::same::{
    apart, exchange, near, one_account, opposite, plain, same_name, Movement,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn movement(fields: &Fields) -> Result<Option<Movement>, AppError> {
    let number = |key| integer_or_zero(fields.get(key));
    let at = crate::time::instant(&string(fields, "occurred_at"))?;
    Ok(at.map(|at| {
        Movement::new(
            at,
            string(fields, "asset"),
            string(fields, "direction"),
            [number("amount"), number("fee")],
            &string(fields, "kind"),
        )
    }))
}

/// Movements by asset, direction and amount.
#[derive(Default)]
pub(super) struct Lookup(BTreeMap<(String, String), BTreeSet<(i64, usize)>>);

impl Lookup {
    pub(super) fn add(&mut self, index: usize, movement: &Movement) {
        let slot = (movement.asset.clone(), movement.direction.clone());
        let rows = self.0.entry(slot).or_default();
        rows.extend(movement.amounts.map(|amount| (amount, index)));
    }

    /// The movements that way with a near amount, in the order they were added.
    pub(super) fn near(&self, movement: &Movement, direction: &str) -> BTreeSet<usize> {
        let slot = (movement.asset.clone(), direction.to_owned());
        let mut found = BTreeSet::new();
        if let Some(rows) = self.0.get(&slot) {
            for amount in movement.amounts {
                let reach = EIGHTH.max(amount / 5_000);
                let range =
                    (amount.saturating_sub(reach), 0)..=(amount.saturating_add(reach), usize::MAX);
                let rows = rows.range(range).filter(|(other, _)| alike(amount, *other));
                found.extend(rows.map(|(_, index)| *index));
            }
        }
        found
    }
}

/// A row of the book as a plan names it: by its id, or, where another file of
/// the same plan brings it, by what it says. It gets its id then.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Twin {
    id: String,
    planned: Option<Planned>,
}

/// A new wallet gets a different ID on confirmation, but keeps its planned
/// label. The source row distinguishes accounts within the same wallet.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Planned {
    wallet: String,
    source: [u8; 32],
    at: String,
    asset: String,
    direction: String,
    amount: i64,
    external: String,
}

impl Twin {
    pub(super) fn read(fields: &Fields, planned: bool) -> Self {
        let text = |key| string(fields, key);
        Self {
            id: if planned { String::new() } else { text("id") },
            planned: planned.then(|| Planned {
                wallet: text("wallet_label"),
                source: Sha256::digest(text("raw_json")).into(),
                at: text("occurred_at"),
                asset: text("asset"),
                direction: text("direction"),
                amount: integer_or_zero(fields.get("amount")),
                external: text("external_id"),
            }),
        }
    }

    pub(super) fn of(conn: &Connection, id: &str) -> Result<Self, AppError> {
        let fields = conn
            .prepare_cached(
                "SELECT t.occurred_at,t.asset,t.direction,t.amount,t.external_id,t.raw_json,
                        w.label AS wallet_label
                 FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.id=?",
            )
            .and_then(|mut found| found.query_row([id], read_fields))
            .map_err(database_error)?;
        // A price or a gap can refer to either a stored or a trial ID.
        Ok(Self {
            id: id.to_owned(),
            ..Self::read(&fields, true)
        })
    }

    /// Its id in this book. Rows that say the same are taken one by one.
    pub(super) fn find(
        &self,
        conn: &Connection,
        profile: &str,
        taken: &mut BTreeSet<String>,
    ) -> Result<Option<String>, AppError> {
        if !self.id.is_empty()
            && conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM transactions WHERE profile_id=? AND id=?)",
                )
                .and_then(|mut found| found.query_row((profile, &self.id), |r| r.get::<_, bool>(0)))
                .map_err(database_error)?
        {
            return Ok(taken.insert(self.id.clone()).then(|| self.id.clone()));
        }
        let Some(row) = &self.planned else {
            return Ok(None);
        };
        let mut found = conn
            .prepare_cached(
                "SELECT t.id,COALESCE(t.raw_json,'') FROM transactions t
                 JOIN wallets w ON w.id=t.wallet_id
                 WHERE t.profile_id=? AND t.occurred_at=? AND t.asset=? AND t.direction=?
                   AND t.amount=? AND COALESCE(t.external_id,'')=? AND w.label=?
                   AND COALESCE(t.excluded,0)=0 ORDER BY t.rowid",
            )
            .map_err(database_error)?;
        let key = (
            profile,
            &row.at,
            &row.asset,
            &row.direction,
            row.amount,
            &row.external,
            &row.wallet,
        );
        let mut rows = found.query(key).map_err(database_error)?;
        while let Some(candidate) = rows.next().map_err(database_error)? {
            let raw: String = candidate.get(1).map_err(database_error)?;
            if Sha256::digest(raw)[..] == row.source {
                let id: String = candidate.get(0).map_err(database_error)?;
                if taken.insert(id.clone()) {
                    return Ok(Some(id));
                }
            }
        }
        Ok(None)
    }
}
