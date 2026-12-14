//! Per-invocation permission checks in the trusted parent. No grant is saved.
use super::{
    sdk::{Action, Input, Observation, Output, Scope, WalletField},
    Extension, Preview, Result,
};

pub(super) fn check_artifact(action: &Action, allow: bool) -> Result<()> {
    match (action.outputs.contains(&Output::Artifact),allow) {
        (true,false)=>Err("This action can export private data. Review the module and pass --allow-artifact to permit it once"),
        (false,true)=>Err("Action does not declare artifact output. Omit --allow-artifact"),
        _=>Ok(())
    }
}

/// A single use, bound to the exact inspected module and action. The caller
/// selects the wallet and window separately through the normal book reader.
pub struct WalletGrant<'a> {
    extension: &'a Extension,
    action: &'a Action,
}
impl Extension {
    pub fn authorize_wallet(
        &self,
        name: &str,
        fields: &str,
        allow_artifact: bool,
    ) -> Result<WalletGrant<'_>> {
        let action = self.action(name, Scope::Wallet)?;
        check_artifact(action, allow_artifact)?;
        let expected = &action.wallet_fields;
        if fields.split(',').count() != expected.len()
            || !expected
                .iter()
                .all(|field| fields.split(',').any(|value| value == field.name()))
        {
            return Err(
                "Expected --fields to match the declared wallet fields exactly. Check ext validate",
            );
        }
        Ok(WalletGrant {
            extension: self,
            action,
        })
    }
}

impl<'a> WalletGrant<'a> {
    fn project(&self, row: Observation) -> Result<Observation> {
        let fields = &self.action.wallet_fields;
        use WalletField::*;
        fn selected<T>(
            fields: &[WalletField],
            field: WalletField,
            value: Option<T>,
        ) -> Result<Option<T>> {
            if fields.contains(&field) {
                value.map(Some).ok_or("Missing requested wallet field")
            } else {
                Ok(None)
            }
        }
        Ok(Observation {
            occurred_at: selected(fields, OccurredAt, row.occurred_at)?,
            asset: selected(fields, Asset, row.asset)?,
            direction: selected(fields, Direction, row.direction)?,
            amount_msat: selected(fields, AmountMsat, row.amount_msat)?,
            fee_msat: selected(fields, FeeMsat, row.fee_msat)?,
            excluded: selected(fields, Excluded, row.excluded)?,
        })
    }

    pub fn run(self, rows: Vec<Observation>) -> Result<Preview<'a>> {
        if rows.len() > 1000 {
            return Err("Wallet window exceeds 1000 observations");
        }
        let projected = rows
            .into_iter()
            .map(|row| self.project(row))
            .collect::<Result<_>>()?;
        self.extension
            .run_authorized(&self.action.name, Input::Wallet(projected))
    }
}
