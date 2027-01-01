//! Per-wallet cost basis at one cutoff, shared by wealth and year-end reports.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

type Key = (String, String);

#[derive(Default)]
pub(super) struct WalletBasis {
    pub enabled: bool,
    transition: bool,
    stored: BTreeMap<Key, Decimal>,
    stored_assets: BTreeSet<String>,
    later: BTreeSet<String>,
    entries: BTreeMap<Key, Decimal>,
    needs_snapshot: BTreeSet<String>,
}

impl WalletBasis {
    pub fn new(scope: &str, day: &str) -> Self {
        let transition = scope == "global_then_wallet";
        Self {
            enabled: scope == "wallet" || (transition && day >= "2025-01-01"),
            transition,
            ..Default::default()
        }
    }

    pub fn stored(&mut self, wallet: &str, asset: &str, basis: &Decimal) -> Result<()> {
        self.stored_assets.insert(asset.to_owned());
        let entry = self
            .stored
            .entry((wallet.into(), asset.into()))
            .or_insert_with(Decimal::zero);
        *entry = entry.add(basis, &DECIMAL).map_err(arithmetic)?;
        Ok(())
    }

    pub fn later(&mut self, asset: &str) {
        if self.enabled {
            self.later.insert(asset.to_owned());
        }
    }

    pub fn record(
        &mut self,
        wallet: &str,
        asset: &str,
        kind: &str,
        at: &str,
        delta: &Decimal,
    ) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        // Journal deltas alone cannot reconstruct transfers or the opening
        // allocation when a previously global pool switches to wallet lots.
        if matches!(kind, "transfer_in" | "transfer_out")
            || (self.transition && at < "2025-01-01T00:00:00Z")
        {
            self.needs_snapshot.insert(asset.to_owned());
        }
        if !wallet.is_empty() && kind != "income" {
            let entry = self
                .entries
                .entry((wallet.into(), asset.into()))
                .or_insert_with(Decimal::zero);
            *entry = entry.add(delta, &DECIMAL).map_err(arithmetic)?;
        }
        Ok(())
    }

    pub fn exact(&self, wallet: &str, asset: &str) -> Option<Decimal> {
        if !self.enabled {
            return None;
        }
        let source = if !self.later.contains(asset) && self.stored_assets.contains(asset) {
            &self.stored
        } else if !self.needs_snapshot.contains(asset) {
            &self.entries
        } else {
            return None;
        };
        Some(
            source
                .get(&(wallet.into(), asset.into()))
                .cloned()
                .unwrap_or_else(Decimal::zero)
                .max(Decimal::zero()),
        )
    }
}

pub(super) fn delta(
    kind: &str,
    negative: bool,
    basis: Option<Decimal>,
    fiat: Option<Decimal>,
) -> Result<Decimal> {
    if kind == "income" {
        Ok(Decimal::zero())
    } else if negative {
        basis
            .unwrap_or_else(Decimal::zero)
            .neg(&DECIMAL)
            .map_err(arithmetic)
    } else {
        Ok(basis.or(fiat).unwrap_or_else(Decimal::zero))
    }
}
