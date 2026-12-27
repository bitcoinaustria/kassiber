//! The one rule for the same movement (`kassiber_transactions::same`) on the
//! rows of an import, and the rows of a book a plan names.
use super::super::{database_error, integer_or_zero, string, Connection, Fields};
use kassiber_envelope::AppError;
use kassiber_transactions::same::{alike, EIGHTH};
pub(super) use kassiber_transactions::same::{
    apart, exchange, near, one_account, opposite, plain, same_name, Movement,
};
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
    key: (String, String, String, i64, String),
}

impl Twin {
    /// The row as its importer read it, before it has an id.
    pub(super) fn read(id: String, fields: &Fields) -> Self {
        let text = |key| string(fields, key);
        let amount = integer_or_zero(fields.get("amount"));
        let key = (
            text("occurred_at"),
            text("asset"),
            text("direction"),
            amount,
            text("external_id"),
        );
        Self { id, key }
    }

    pub(super) fn of(conn: &Connection, id: &str) -> Result<Self, AppError> {
        let key = conn
            .prepare_cached(
                "SELECT occurred_at,asset,direction,amount,COALESCE(external_id,'')
                 FROM transactions WHERE id=?",
            )
            .and_then(|mut found| {
                found.query_row([id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
            })
            .map_err(database_error)?;
        let id = id.to_owned();
        Ok(Self { id, key })
    }

    /// Its id in this book. Rows that say the same are taken one by one.
    pub(super) fn find(
        &self,
        conn: &Connection,
        profile: &str,
        taken: &mut BTreeSet<String>,
    ) -> Result<Option<String>, AppError> {
        let (at, asset, direction, amount, external) = &self.key;
        let ids: Vec<String> = conn
            .prepare_cached(
                "SELECT id FROM transactions WHERE profile_id=?1 AND id=?2 UNION ALL
                 SELECT id FROM (SELECT id FROM transactions WHERE profile_id=?1 AND occurred_at=?3
                   AND asset=?4 AND direction=?5 AND amount=?6 AND COALESCE(external_id,'')=?7
                   AND COALESCE(excluded,0)=0 AND id<>?2 ORDER BY rowid)",
            )
            .and_then(|mut found| {
                let key = (profile, &self.id, at, asset, direction, amount, external);
                found.query_map(key, |r| r.get(0))?.collect()
            })
            .map_err(database_error)?;
        Ok(ids.into_iter().find(|id| taken.insert(id.clone())))
    }
}
