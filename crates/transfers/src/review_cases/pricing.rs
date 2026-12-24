//! A missing receipt price can make every later sale look like missing
//! history. Group the question only. The engine's holds and report gates
//! stay in force until a fresh calculation confirms the result.
use super::*;
use kassiber_custody::{codec, components::review};
use serde_json::Value as Json;

// Use observations, never a floating-point "required - available" from a
// quarantine. A transfer or another economic interpretation can change the
// quantity the engine books, so decline those rows even when the totals fit.
// Check each side separately so SQLite can use the (profile, transaction)
// indexes instead of scanning all pairs and decisions for every sale.
const OBSERVATIONS: &str = "
SELECT t.id, t.wallet_id, w.label AS wallet, t.asset, t.direction, t.occurred_at,
       t.amount, t.fee, t.amount_includes_fee,
       lower(trim(coalesce(nullif(t.kind_override,''),t.kind,''))) AS kind,
       t.excluded<>0 OR t.privacy_boundary IS NOT NULL
       OR t.at_regime_override IS NOT NULL OR t.at_category_override IS NOT NULL
       OR t.taxability_override IS NOT NULL OR t.commercial_applied_link_id IS NOT NULL
       OR EXISTS (SELECT 1 FROM transaction_pairs p WHERE p.profile_id=t.profile_id
          AND p.deleted_at IS NULL AND p.in_transaction_id=t.id)
       OR EXISTS (SELECT 1 FROM transaction_pairs p WHERE p.profile_id=t.profile_id
          AND p.deleted_at IS NULL AND p.out_transaction_id=t.id)
       OR EXISTS (SELECT 1 FROM direct_swap_payouts p WHERE p.profile_id=t.profile_id
          AND p.deleted_at IS NULL AND p.out_transaction_id=t.id)
       OR EXISTS (SELECT 1 FROM custody_component_transaction_memberships m
          WHERE m.profile_id=t.profile_id AND m.transaction_id=t.id)
       OR EXISTS (SELECT 1 FROM journal_custody_decisions j WHERE j.profile_id=t.profile_id
          AND j.target_transaction_id=t.id)
       OR EXISTS (SELECT 1 FROM journal_custody_decisions j WHERE j.profile_id=t.profile_id
          AND j.source_transaction_id=t.id)
       OR EXISTS (SELECT 1 FROM loan_legs l WHERE l.profile_id=t.profile_id
          AND l.transaction_id=t.id AND l.deleted_at IS NULL) AS complex
FROM json_each(?2) held CROSS JOIN transactions t ON t.id=held.value
JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
  AND w.workspace_id=t.workspace_id
WHERE t.profile_id=?1";

#[derive(Default)]
struct Pool {
    receipt: Option<(String, String, i64, i64)>,
    sales: Vec<String>,
    earliest: Option<i64>,
    first_raw: Option<String>,
    required: i64,
}

impl Pool {
    fn add(&mut self, row: &Json, reason: &str, detail: &Value) -> Option<()> {
        let detail = codec::to_json(detail);
        let id = row["id"].as_str()?;
        let kind = row["kind"].as_str()?;
        let at = row["occurred_at"].as_str()?;
        let instant = review::instant_micros(&row["occurred_at"]).ok()??;
        if row["complex"] != 0
            || detail["wallet"] != row["wallet"]
            || detail["asset"] != row["asset"]
            || detail.as_object()?.len() != 4
            || row["amount"].as_i64()? <= 0
            || row["fee"].as_i64()? < 0
            || !matches!(row["amount_includes_fee"].as_i64()?, 0 | 1)
        {
            return None;
        }
        let amounts = review::boundary_amounts(row).ok()?;
        if amounts["principal_msat"].as_i64()? <= 0 {
            return None;
        }
        let movement = amounts["wallet_movement_msat"].as_i64()?;
        match reason {
            "missing_spot_price"
                if self.receipt.is_none()
                    && row["direction"] == "inbound"
                    && detail["direction"] == "inbound"
                    && detail["required_for"] == "acquisition"
                    && matches!(kind, "buy" | "deposit" | "receive") =>
            {
                self.receipt = Some((id.into(), at.into(), instant, movement));
            }
            // A transfer, withdrawal or kind-less send is only assumed
            // to be a disposal. It may need a separate custody decision.
            "insufficient_lots"
                if row["direction"] == "outbound"
                    && kind == "sell"
                    && detail["available"].as_f64()? >= 0.0
                    && detail["required"].as_f64()? > detail["available"].as_f64()? =>
            {
                self.required = self.required.checked_add(movement)?;
                self.sales.push(id.into());
                self.earliest = Some(self.earliest.unwrap_or(instant).min(instant));
                if self.first_raw.as_deref().is_none_or(|first| at < first) {
                    self.first_raw = Some(at.into());
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// A single receipt must cover *all* held sales for the same wallet and
/// asset, including fees. Never assign a subset, reuse the receipt, or
/// turn another row's named root into a second-level dependency.
pub fn price_dependencies<'a>(
    conn: &Connection,
    profile_id: &str,
    held: impl Iterator<Item = (&'a str, String, &'a Value)>,
    named_roots: impl Iterator<Item = &'a String>,
    current: impl FnOnce() -> Result<bool>,
) -> Result<BTreeMap<String, String>> {
    let mut waiting = BTreeMap::new();
    let mut receipt = false;
    let mut sale = false;
    let mut reasons = BTreeMap::new();
    for (id, reason, detail) in held {
        receipt |= reason == "missing_spot_price" && text(detail, "required_for") == "acquisition";
        sale |= reason == "insufficient_lots";
        reasons.insert(id, (reason, detail));
    }
    if !receipt || !sale || !current()? {
        return Ok(waiting);
    }
    let ids = json(
        &Value::List(reasons.keys().map(|id| s(*id)).collect()),
        true,
    )?;
    let observations = rows(conn, OBSERVATIONS, [profile_id, &ids])?;
    if observations.len() != reasons.len() {
        return Ok(waiting);
    }
    let roots: BTreeSet<_> = named_roots.collect();
    let mut pools = BTreeMap::new();
    for observation in observations {
        let id = text(&observation, "id");
        let (reason, detail) = &reasons[id.as_str()];
        let key = (text(&observation, "wallet_id"), text(&observation, "asset"));
        let pool = pools.entry(key).or_insert_with(|| Some(Pool::default()));
        if let Some(active) = pool {
            if (reason == "insufficient_lots" && roots.contains(&id))
                || active
                    .add(&codec::to_json(&observation), reason, detail)
                    .is_none()
            {
                *pool = None;
            }
        }
    }
    for pool in pools.into_values().flatten() {
        if let Some((id, at, instant, amount)) = pool.receipt {
            if pool.required <= amount
                && pool.earliest.is_some_and(|first| instant < first)
                && pool.first_raw.is_some_and(|first| at < first)
            {
                waiting.extend(pool.sales.into_iter().map(|sale| (sale, id.clone())));
            }
        }
    }
    Ok(waiting)
}
