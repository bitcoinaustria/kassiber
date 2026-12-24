//! Planning-only overrides. These never enter the stored ledger request or
//! the filing path. The walk still validates each physical wallet separately.
mod adjustments;
use crate::engine::{finish, Country, ParsedAsset, PreparedAsset};
use crate::entry::Detail;
use crate::error::{EngineError, EngineResult};
use crate::ledger::{
    request::{self, LedgerRequest, Method},
    response::{LedgerResponse, RegimeFlows, StagedError},
    run,
};
pub use adjustments::Adjustment;

use crate::model::{AssetOutput, FeeUnits, MethodName, PoolScope, SwapValues};
use crate::wallets;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pick {
    pub lot: String,
    pub msat: u64,
}

/// Marginal rates in basis points. Local greedy order for the next sale.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rates {
    pub short: u16,
    pub long: u16,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Variant {
    pub name: String,
    pub method: Option<Method>,
    pub pool: Option<PoolScope>,
    pub fee_units: Option<FeeUnits>,
    pub swap_values: Option<SwapValues>,
    pub disposal_order: Option<request::DisposalOrder>,
    pub groups: Vec<Vec<String>>,
    pub specific: BTreeMap<String, Vec<Pick>>,
    pub from_year: BTreeMap<i32, Method>,
    pub matching_days: Option<u16>,
    pub periodic_average: bool,
    pub split_mixed_fees: bool,
    pub minimize_tax: Option<Rates>,
    pub zero_cost_receipts: Vec<String>,
    pub portfolio_values: BTreeMap<String, String>,
    pub defer_loss_days: Option<u16>,
    pub gift_losses: Option<crate::model::GiftLosses>,
    #[serde(skip)]
    aliases: HashMap<String, String>,
}

fn invalid(message: &str) -> EngineError {
    EngineError::value(message.to_owned())
}

/// Underlying matches and the planning-only adjustments to realized gains.
/// The ledger can never contain hypothetical replacement or portfolio costs.
pub struct Scenario {
    pub ledger: LedgerResponse,
    pub adjustments: Vec<Adjustment>,
}

pub fn replay(baseline: &LedgerRequest, variant: &Variant) -> Result<Scenario, StagedError> {
    let mut request = baseline.clone();
    let mut variant = variant.clone();
    variant
        .prepare(&mut request)
        .map_err(StagedError::contract)?;
    let result = run::ledger_with(&request, Some(&variant))?;
    variant.verify(&result).map_err(StagedError::contract)?;
    let adjustments =
        adjustments::calculate(&request, &result, &variant).map_err(StagedError::contract)?;
    Ok(Scenario {
        ledger: result,
        adjustments,
    })
}

impl Variant {
    fn prepare(&mut self, r: &mut LedgerRequest) -> EngineResult<()> {
        if self.name.trim() != self.name
            || self.name.trim().is_empty()
            || self.name.len() > 100
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid(
                "Choose a short, non-empty name for the comparison.",
            ));
        }
        if self.split_mixed_fees {
            split_fees(r)?;
        }
        if self.zero_cost_receipts.iter().any(|kind| {
            !matches!(
                kind.as_str(),
                "gift"
                    | "donation"
                    | "airdrop"
                    | "hardfork"
                    | "hard_fork"
                    | "income"
                    | "interest"
                    | "lending_interest"
                    | "mining"
                    | "mining_reward"
                    | "routing_income"
                    | "staking"
            )
        }) {
            return Err(invalid(
                "Choose an income or gift receipt kind for zero basis.",
            ));
        }
        let p = &mut r.policy;
        if let Some(method) = self.method {
            p.method = Some(method);
            p.method_label = method.method_name().as_str().to_uppercase();
        }
        if let Some(scope) = self.pool {
            if scope == PoolScope::GlobalThenWallet && p.pool_scope != scope {
                return Err(invalid(
                    "The US transition requires the book's recorded allocation order.",
                ));
            }
            p.pool_scope = scope;
        }
        if let Some(order) = self.disposal_order {
            let request::Country::At { disposal_order } = &mut p.country else {
                return Err(invalid("Mixed Alt/Neu holdings are specific to Austria."));
            };
            *disposal_order = Some(order);
        }
        let method = p
            .method
            .ok_or_else(|| invalid("Choose a supported method."))?;
        let scope = p.pool_scope;
        // The private replay copy carries the effective scope even when
        // the user supplied only a schedule or a lot election.
        self.pool = Some(scope);
        let at = matches!(p.country, request::Country::At { .. });
        let lot = |m| matches!(m, Method::Fifo | Method::Lifo | Method::Hifo | Method::Lofo);
        if method == Method::MovingAverageAt && !at
            || method == Method::MovingAverageFifoPeriod && scope != PoolScope::Wallet
            || matches!(
                method,
                Method::UkShareMatching | Method::JpMovingAverage | Method::JpTotalAverage
            ) && scope != PoolScope::Global
        {
            return Err(invalid("Method unavailable for this country or pool."));
        }
        if (!self.portfolio_values.is_empty() || self.defer_loss_days.is_some())
            && (!matches!(p.country, request::Country::Generic { .. })
                || scope != PoolScope::Global
                || self.alternative_matching(method, scope)
                || self
                    .defer_loss_days
                    .is_some_and(|d| !(1..=365).contains(&d))
                || (!self.portfolio_values.is_empty()
                    && (self.defer_loss_days.is_some() || self.method.is_some()))
                || self.defer_loss_days.is_some() && !matches!(method, Method::Fifo | Method::Lifo)
                || !r.cross_asset_pairs.is_empty()
                || !r.intra_pairs.is_empty()
                || r.rows.iter().any(|row| {
                    row.fee_msat != 0
                        || !matches!(
                            (row.direction, row.kind.as_str()),
                            (request::Direction::Inbound, "buy")
                                | (request::Direction::Outbound, "sell")
                        )
                }))
        {
            return Err(invalid("Choose one portfolio or forward loss rule on a global generic buy/sell book without fees or transfers. Loss matching requires FIFO or LIFO and 1–365 days."));
        }
        if self
            .minimize_tax
            .as_ref()
            .is_some_and(|rates| rates.short > 10000 || rates.long > 10000)
        {
            return Err(invalid("Use marginal rates of 0 to 10000 basis points."));
        }
        if at && !self.zero_cost_receipts.is_empty() {
            return Err(invalid("Austrian receipt valuations cannot be overridden."));
        }
        if (self.matching_days.is_some() || self.periodic_average)
            && (scope != PoolScope::Global
                || self.matching_days.is_some_and(|d| d > 365)
                || (self.periodic_average && self.matching_days.is_some())
                || at
                || self.method.is_some()
                || self.minimize_tax.is_some()
                || !self.specific.is_empty()
                || !self.from_year.is_empty())
        {
            return Err(invalid("Choose either annual averaging or same-day plus 0–365 days, with the global pool and no other lot method."));
        }
        if (self.minimize_tax.is_some() || !self.specific.is_empty() || !self.from_year.is_empty())
            && (!lot(method)
                || scope == PoolScope::GlobalThenWallet
                || at
                || self
                    .from_year
                    .iter()
                    .any(|(y, m)| !(1900..=9999).contains(y) || !lot(*m)))
        {
            return Err(invalid(
                "Lot elections need a lot method and one consistent pool scope.",
            ));
        }
        if !self.groups.is_empty() {
            if scope != PoolScope::Wallet {
                return Err(invalid("Wallet groups require wallet pooling."));
            }
            let labels: HashMap<_, _> = r
                .wallets
                .iter()
                .map(|w| (&w.id, w.label.as_deref()))
                .collect();
            let distinct: HashSet<_> = labels.values().copied().flatten().collect();
            if distinct.len() != labels.len() {
                return Err(invalid("Wallet groups require distinct wallet labels."));
            }
            for group in &self.groups {
                if group.len() < 2 {
                    return Err(invalid("A wallet group needs two or more wallets."));
                }
                let label = |id: &String| {
                    labels
                        .get(id)
                        .copied()
                        .flatten()
                        .ok_or_else(|| invalid("Unknown wallet in group."))
                };
                let first = label(&group[0])?;
                for id in group {
                    if self
                        .aliases
                        .insert(label(id)?.to_string(), first.to_owned())
                        .is_some()
                    {
                        return Err(invalid("A wallet may belong to just one group."));
                    }
                }
            }
        }
        if self.alternative_matching(method, scope)
            && r.cross_asset_pairs
                .iter()
                .any(|p| p.policy.as_deref() == Some(crate::ledger::swaplinks::CARRYING_VALUE))
        {
            return Err(invalid(
                "Custom matching cannot replay cross-asset carrying-value pairs.",
            ));
        }
        Ok(())
    }

    fn verify(&self, response: &LedgerResponse) -> EngineResult<()> {
        for (id, picks) in &self.specific {
            let mut used = BTreeMap::new();
            for entry in &response.entries {
                let crate::ledger::response::EntryOut::Realized(d) = entry else {
                    continue;
                };
                if &d.row != id || d.entry_type != crate::manifest::EntryType::Disposal {
                    continue;
                }
                for f in &d.fragments {
                    let lot = f
                        .lot
                        .as_ref()
                        .ok_or_else(|| invalid("Missing selected lot."))?;
                    let quantity = used.entry(&lot.row).or_insert_with(crate::num::zero);
                    *quantity = crate::num::add(quantity, &f.crypto_amount.0)?;
                }
            }
            if picks.is_empty() || picks.len() != used.len() {
                return Err(invalid(
                    "The selected disposal is not a fully matched sale.",
                ));
            }
            for p in picks {
                if used.get(&p.lot) != Some(&crate::ledger::normalize::btc(p.msat.into())?) {
                    return Err(invalid("The selected lot was not used in full."));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn customize(&self, country: &mut Country) -> EngineResult<()> {
        if let Some(losses) = self.gift_losses {
            let Country::Rules(rules) = country else {
                return Err(invalid(
                    "Gift loss rules need a country with valued gift disposals.",
                ));
            };
            if !rules.gifts.books_outbound("gift") {
                return Err(invalid("This country has no valued gift disposals."));
            }
            rules.gifts.losses = losses;
        }
        match country {
            Country::Rules(rules) => {
                if let Some(fee) = self.fee_units {
                    rules.fee_units = fee;
                }
                if let Some(swap) = self.swap_values {
                    rules.swap_values = swap;
                }
                // Simulation has no report generator. Country-specific filing
                // requests continue to enforce the registry's fixed scope.
                rules.pool_scope = None;
            }
            Country::Generic {
                fee_units,
                swap_values,
                ..
            } => {
                if let Some(fee) = self.fee_units {
                    *fee_units = fee;
                }
                if let Some(swap) = self.swap_values {
                    *swap_values = swap;
                }
            }
            _ if self.fee_units.is_some() || self.swap_values.is_some() => {
                return Err(invalid(
                    "Custom fee and exchange rules are unavailable for this country.",
                ))
            }
            _ => {}
        }
        Ok(())
    }

    fn alternative_matching(&self, method: Method, scope: PoolScope) -> bool {
        self.periodic_average
            || self.matching_days.is_some()
            || self.minimize_tax.is_some()
            || !self.specific.is_empty()
            || !self.from_year.is_empty()
            || !self.groups.is_empty()
            || method == Method::MovingAverageAt && scope == PoolScope::Wallet
    }

    pub(crate) fn compute(
        &self,
        parsed: &ParsedAsset<'_>,
        flows: &HashMap<&str, &RegimeFlows>,
        country: Country,
        method: MethodName,
        scope: PoolScope,
    ) -> EngineResult<Option<AssetOutput>> {
        let austrian = method == MethodName::MovingAverageAt && scope == PoolScope::Wallet;
        let custom = self.minimize_tax.is_some()
            || !self.specific.is_empty()
            || !self.from_year.is_empty()
            || !self.aliases.is_empty()
            || austrian;
        if !custom && self.matching_days.is_none() && !self.periodic_average {
            return Ok(None);
        }
        let mut prepared = PreparedAsset::from_parsed(ParsedAsset {
            asset: parsed.asset.clone(),
            entries: Cow::Borrowed(&parsed.entries),
        })?;
        crate::engine::check_us_global_scope(&prepared, country, scope)?;
        let basis: Vec<_> = prepared
            .lots
            .iter()
            .map(|l| l.fiat_in_with_fee.clone())
            .collect();
        if self.periodic_average || self.matching_days.is_some() {
            let matched = if let Some(days) = self.matching_days {
                crate::share_matching::UkShareMatching(i64::from(days))
                    .calculate(&prepared, country)?
            } else {
                crate::matching::annual_average(&prepared, country)?
            };
            return finish(
                &prepared,
                &matched.fragments,
                &basis,
                matched.open_basis.as_ref().unwrap_or(&basis),
                country,
            )
            .map(Some);
        }
        // A move can carry Alt and Neu at once. Its principal leaves each
        // regime's own holdings in the wallet and arrives in the same regime.
        let mut carried = HashMap::new();
        if austrian {
            for (index, entry) in prepared.entries.iter().enumerate() {
                if matches!(entry.detail, Detail::Intra { .. }) {
                    carried.insert(index, carried_regimes(entry, flows)?);
                }
            }
        }
        // Group only the internal inventory keys, after the physical balance
        // checks. Original source wallet identities stay on every result.
        for entry in prepared.entries.to_mut() {
            let alt = if austrian {
                use crate::austria::{lot_regime, regime_from_notes, Regime};
                let regime = if matches!(entry.detail, Detail::In { .. }) {
                    lot_regime(entry)?
                } else {
                    regime_from_notes(&entry.notes)?
                        .ok_or_else(|| invalid("Missing Austrian regime."))?
                };
                regime == Regime::Alt
            } else {
                false
            };
            let map = |exchange: &mut String, holder: &mut String| {
                if scope == PoolScope::Global {
                    *exchange = String::new();
                } else if let Some(group) = self.aliases.get(exchange) {
                    exchange.clone_from(group);
                }
                if austrian {
                    *holder = if alt { "alt" } else { "neu" }.to_owned();
                }
            };
            match &mut entry.detail {
                Detail::In {
                    exchange, holder, ..
                }
                | Detail::Out {
                    exchange, holder, ..
                } => map(exchange, holder),
                Detail::Intra {
                    from_exchange,
                    from_holder,
                    to_exchange,
                    to_holder,
                    ..
                } => {
                    map(from_exchange, from_holder);
                    map(to_exchange, to_holder);
                }
            }
        }
        let (fragments, remaining) = wallets::scenario(&prepared, method, country, self, &carried)?;
        // Compute physical wallet balances with the original identity keys.
        prepared.entries = Cow::Borrowed(&parsed.entries);
        let mut output = finish(&prepared, &fragments, &basis, &basis, country)?;
        if scope == PoolScope::Wallet {
            output.wallet_holdings = Some(remaining);
        }
        Ok(Some(output))
    }
}

/// The Alt and Neu principal of one Austrian move, as the regime tracker
/// already settled it for the physical wallet that sent it. The fee is one
/// disposal in one regime, as on the filing path.
fn carried_regimes(
    entry: &crate::entry::Entry,
    flows: &HashMap<&str, &RegimeFlows>,
) -> EngineResult<wallets::Carried> {
    use crate::austria::{regime_from_notes, Regime};
    let Detail::Intra {
        crypto_received,
        crypto_fee,
        ..
    } = &entry.detail
    else {
        return Err(invalid("Expected a move."));
    };
    let flows = flows
        .get(entry.unique_id.as_str())
        .ok_or_else(|| invalid("Missing the Alt and Neu parts of a transfer."))?;
    let btc = |msat| crate::ledger::normalize::btc(msat);
    let fee = match regime_from_notes(&entry.notes)? {
        Some(Regime::Alt) => flows.out.alt.checked_sub(flows.inbound.alt),
        Some(Regime::Neu) => flows.out.neu.checked_sub(flows.inbound.neu),
        None => None,
    };
    if fee.map(btc).transpose()?.as_ref() != Some(crypto_fee)
        || &btc(flows.inbound.alt + flows.inbound.neu)? != crypto_received
    {
        return Err(invalid(
            "The network fee of a transfer spans Alt and Neu. Review its regime first.",
        ));
    }
    Ok([
        ("alt", btc(flows.inbound.alt)?),
        ("neu", btc(flows.inbound.neu)?),
    ])
}

/// Only an ownership-derived move and its residual payment at the very
/// same source can share a fee. Floor each move's share and give the
/// payment the remainder so no fraction of a msat can disappear.
fn split_fees(request: &mut LedgerRequest) -> EngineResult<()> {
    let moves: HashSet<_> = request
        .intra_pairs
        .iter()
        .filter(|p| p.source.as_deref() == Some("ownership_derived"))
        .map(|p| p.out.as_str())
        .collect();
    let mut groups = BTreeMap::new();
    for (index, row) in request.rows.iter().enumerate() {
        if row.direction == request::Direction::Outbound {
            groups
                .entry((row.anchor.clone(), row.wallet_id.clone(), row.asset.clone()))
                .or_insert_with(Vec::new)
                .push(index);
        }
    }
    let mut changed = false;
    for indices in groups.into_values() {
        let (own, other): (Vec<_>, Vec<_>) = indices
            .into_iter()
            .partition(|&i| moves.contains(request.rows[i].id.as_str()));
        if own.is_empty() || other.is_empty() {
            continue;
        }
        let [payment] = other[..] else {
            return Err(invalid("Ambiguous external payment."));
        };
        let residual = &request.rows[payment];
        if residual.fee_msat != 0
            || residual.amount_msat == 0
            || !matches!(
                residual.kind.as_str(),
                "sell" | "payment" | "send" | "spend" | "withdrawal" | ""
            )
            || request
                .cross_asset_pairs
                .iter()
                .any(|p| p.out_id == residual.id)
            || request.intra_pairs.iter().any(|p| p.out == residual.id)
        {
            return Err(invalid("The residual is not a single external payment."));
        }
        let mut total = u128::from(residual.amount_msat);
        let mut budget = 0_u64;
        for &i in &own {
            let leg = &request.rows[i];
            total += u128::from(leg.amount_msat);
            budget = budget
                .checked_add(leg.fee_msat)
                .ok_or_else(|| invalid("Invalid mixed fee total."))?;
        }
        let mut rest = budget;
        for i in own {
            let leg = &mut request.rows[i];
            leg.fee_msat = (u128::from(leg.amount_msat) * u128::from(budget) / total) as u64;
            rest -= leg.fee_msat;
        }
        request.rows[payment].fee_msat = rest;
        changed |= rest > 0;
    }
    if !changed {
        return Err(invalid("No verified mixed payment with a shared fee."));
    }
    Ok(())
}
