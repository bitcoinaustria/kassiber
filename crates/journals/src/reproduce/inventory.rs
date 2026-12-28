//! Wallet custody and tax holdings are independently computed. Compare only
//! the same verified snapshot, per wallet first so opposite errors cannot net.
use super::*;
use crate::{
    array,
    boundary::{
        joins::{self, Adjustments},
        RenderOperands,
    },
};
use kassiber_pyjson::BigInt;

#[derive(Default)]
pub(super) struct Check {
    adjustments: Adjustments,
    quarantined: usize,
    pending: usize,
    custody: usize,
}

impl crate::storage::WriteObserver for Check {
    fn wrote(&mut self, _: &'static str) -> kassiber_store::rusqlite::Result<()> {
        Ok(())
    }

    fn inspect(
        &mut self,
        state: &JournalState<'_>,
        inputs: &RenderOperands<'_>,
    ) -> Result<(), Refusal> {
        self.adjustments = joins::adjustments(inputs)?;
        self.quarantined = state.quarantines.len();
        self.pending = state
            .quarantines
            .iter()
            .filter(|q| q.reason == "pending_onchain_confirmation")
            .count();
        self.custody = array(&state.custody_quantity["issues"]).len()
            + array(state.custody_component_blockers).len();
        Ok(())
    }
}

#[derive(Default)]
struct Balance {
    label: Option<String>,
    wallet: BigInt,
    tax: BigInt,
}

impl Check {
    pub(super) fn finish(self, conn: &Connection, profile: &str) -> Result<Value, Refusal> {
        let loans = kassiber_transactions::loans::needs_review(conn, profile)?;
        let mut balances = BTreeMap::<_, Balance>::new();
        let mut statement = conn.prepare(
            "SELECT b.*, w.label FROM (SELECT location_id, asset, amount_msat, 0 FROM journal_quantity_balances
             WHERE profile_id=?1 AND location_kind='wallet'
             UNION ALL SELECT wallet_id, asset, 0, quantity FROM journal_wallet_holdings WHERE profile_id=?1) b
             LEFT JOIN wallets w ON w.id=b.location_id AND w.profile_id=?1")?;
        let mut rows = statement.query([profile])?;
        while let Some(row) = rows.next()? {
            let b = balances
                .entry((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                .or_default();
            b.label = row.get(4)?;
            b.wallet += BigInt::from(row.get::<_, i64>(2)?);
            b.tax += BigInt::from(row.get::<_, i64>(3)?);
        }
        Ok(self.compare(balances, loans))
    }

    fn compare(mut self, mut balances: BTreeMap<(String, String), Balance>, loans: bool) -> Value {
        let incomplete = self.quarantined != 0 || self.custody != 0 || loans;
        for key in self.adjustments.keys() {
            balances.entry(key.clone()).or_default();
        }
        let mut differences = 0;
        let mut adjusted = 0;
        let mut rows = vec![];
        for (key, b) in balances {
            let a = self.adjustments.remove(&key).unwrap_or_default();
            let adjustment = a.total();
            let expected = &b.wallet + &adjustment;
            let gap = &b.tax - &expected;
            if gap != BigInt::from(0) {
                differences += 1;
            }
            if adjustment != BigInt::from(0) {
                adjusted += 1;
            }
            rows.push(json!({"wallet_id":key.0,"wallet":b.label,"asset":key.1,
                "wallet_msat":b.wallet.to_string(),"tax_msat":b.tax.to_string(),
                "collateral_msat":a.collateral.to_string(),"borrowed_msat":a.borrowed.to_string(),
                "channels_msat":a.channels.to_string(),"expected_msat":expected.to_string(),
                "difference_msat":gap.to_string()}));
        }
        rows.sort_by_key(|r| {
            (
                r["difference_msat"] == "0",
                r["wallet_msat"] == r["tax_msat"],
            )
        });
        let status = if incomplete {
            "incomplete"
        } else if differences > 0 {
            "different"
        } else if rows.is_empty() {
            "empty"
        } else if adjusted > 0 {
            "reconciled"
        } else {
            "matched"
        };
        json!({"status":status,"quarantined":self.quarantined,"pending":self.pending,
            "custody":self.custody,"loan_review":loans,"differences":differences,"adjusted":adjusted,"rows":rows})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(gap: i64, quarantined: usize) -> Value {
        let key = ("w".to_string(), "BTC".to_string());
        let mut check = Check {
            quarantined,
            ..Default::default()
        };
        let a = check.adjustments.entry(key.clone()).or_default();
        a.collateral = 3000.into();
        a.borrowed = (-1000).into();
        a.channels = 100.into();
        check.compare(
            BTreeMap::from([(
                key,
                Balance {
                    label: None,
                    wallet: 12000.into(),
                    tax: (14100 + gap).into(),
                },
            )]),
            false,
        )
    }
    #[test]
    fn exact_principal_only_and_a_single_msat_matters() {
        let report = check(0, 0);
        assert_eq!(report["status"], "reconciled");
        assert_eq!(report["rows"][0]["expected_msat"], "14100");
        assert_eq!(check(-1, 0)["status"], "different");
        assert_eq!(check(-1, 0)["rows"][0]["difference_msat"], "-1");
        assert_eq!(check(0, 1)["status"], "incomplete");
        assert_eq!(check(2, 1)["status"], "incomplete");
    }
    #[test]
    fn opposite_wallet_errors_never_cancel_and_unknown_is_not_a_match() {
        let balances = [("a", 1), ("b", -1)]
            .into_iter()
            .map(|(wallet, n)| {
                (
                    (wallet.to_owned(), "BTC".to_owned()),
                    Balance {
                        label: None,
                        wallet: 10.into(),
                        tax: (10 + n).into(),
                    },
                )
            })
            .collect();
        let report = Check::default().compare(balances, false);
        assert_eq!(report["differences"], 2);
        assert_eq!(
            Check::default().compare(BTreeMap::new(), false)["status"],
            "empty"
        );
        assert_eq!(
            Check::default().compare(BTreeMap::new(), true)["status"],
            "incomplete"
        );
    }
}
