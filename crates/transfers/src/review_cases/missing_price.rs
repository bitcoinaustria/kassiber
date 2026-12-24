//! One receipt without a price makes every later sale from its wallet look
//! like missing history. The answer to all of them is that one price, so the
//! sales wait on the receipt. Nothing here clears a hold or a report block.
use super::*;
use kassiber_custody::{codec, components::review};

#[derive(Default)]
struct Pool {
    receipt: Option<(String, i64, i64)>,
    sales: Vec<String>,
    first_sale: Option<i64>,
    sold: i64,
}

impl Pool {
    /// `None` when the row could need an answer of its own.
    fn add(&mut self, row: &Value, reason: &str) -> Option<()> {
        let row = codec::to_json(row);
        let id = row["id"].as_str()?.to_owned();
        let at = review::instant_micros(&row["occurred_at"]).ok()??;
        // Exact movements in msat, never the engine's rounded shortfall.
        let moved = review::boundary_amounts(&row).ok()?["wallet_movement_msat"].as_i64()?;
        if row["reviewed"] != 0 || moved <= 0 {
            return None;
        }
        match (reason, row["direction"].as_str()?) {
            ("missing_spot_price", "inbound") if self.receipt.is_none() => {
                self.receipt = Some((id, at, moved));
            }
            // Any other send is only assumed to be a disposal.
            ("insufficient_lots", "outbound") if row["kind"] == "sell" => {
                self.sales.push(id);
                self.first_sale = Some(self.first_sale.map_or(at, |first| first.min(at)));
                self.sold = self.sold.checked_add(moved)?;
            }
            _ => return None,
        }
        Some(())
    }
}

/// Sales to the receipt whose missing price explains them. The receipt has to
/// cover all held sales of its wallet and asset, fees included. One other hold
/// there, a second receipt or one msat too little leaves all of them open.
pub(super) fn sales(
    conn: &Connection,
    profile_id: &str,
    held: &Rows,
    details: &Rows,
    live: bool,
) -> Result<BTreeMap<String, String>> {
    let has = |reason: &str| held.values().any(|row| text(row, "reason") == reason);
    if !has("missing_spot_price") || !has("insufficient_lots") {
        return Ok(BTreeMap::new());
    }
    if !live {
        let profile = rows(conn, "SELECT * FROM profiles WHERE id=?", [profile_id])?;
        let Some(profile) = profile.first() else {
            return Ok(BTreeMap::new());
        };
        if text(&freshness(conn, profile)?, "status") != "current" {
            return Ok(BTreeMap::new());
        }
    }
    let ids = json(
        &Value::List(held.keys().map(|id| s(id.as_str())).collect()),
        true,
    )?;
    let observed = rows(
        conn,
        &format!(
            "SELECT t.id, t.wallet_id, t.asset, t.direction, t.occurred_at, t.amount, t.fee,
                    t.amount_includes_fee,
                    lower(trim(coalesce(nullif(t.kind_override,''),t.kind,''))) AS kind,
                    coalesce(t.at_regime_override,t.at_category_override,t.taxability_override)
                      IS NOT NULL
                    OR EXISTS (SELECT 1 FROM ({}) WHERE transaction_id=t.id) AS reviewed
             FROM transactions t
             WHERE t.profile_id=?1 AND t.id IN (SELECT value FROM json_each(?2))",
            crate::records::LINKED_TRANSACTIONS
        ),
        [profile_id, &ids],
    )?;
    let mut pools = BTreeMap::new();
    for row in &observed {
        let id = text(row, "id");
        let pool = pools
            .entry((text(row, "wallet_id"), text(row, "asset")))
            .or_insert_with(|| Some(Pool::default()));
        let merged = get(&details[&id], "additional_reasons").is_some_and(truthy);
        let added = pool
            .as_mut()
            .filter(|_| !merged)
            .and_then(|pool| pool.add(row, &text(&held[&id], "reason")));
        if added.is_none() {
            *pool = None;
        }
    }
    let mut waiting = BTreeMap::new();
    for pool in pools.into_values().flatten() {
        if let (Some((receipt, received, amount)), Some(first)) = (pool.receipt, pool.first_sale) {
            if received < first && pool.sold <= amount {
                waiting.extend(pool.sales.into_iter().map(|sale| (sale, receipt.clone())));
            }
        }
    }
    Ok(waiting)
}
