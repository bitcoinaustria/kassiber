//! Balance history can account for a spend without choosing between
//! competing receipts only for one remaining source or a complete drain.
//! Descriptors still use their UTXOs. Payment ledgers omit external spends.
use super::*;

use kassiber_wallets::btcpay::{bark, synced};

pub(super) fn current_observation(row: &Value) -> bool {
    !truthy(value(row, "observation_authority_version"))
        || kassiber_custody::evidence::authority(&to_json(row))
            .is_ok_and(|a| a["authoritative"] == true)
}

pub(super) fn verified_rail(
    conn: &Connection,
    profile: &str,
    row: &Value,
    receipt: &Value,
) -> Result<bool> {
    let method = text(receipt, "payment_method_id");
    if method == "BTC-CHAIN" {
        return Ok(true);
    }
    let raw = text(row, "raw_json");
    let payload: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
    // The ledger books the payment's stable key even when the provider
    // supplied no hash. settled_receipts already required the same route,
    // key and current invoice, and any supplied payment hash to match.
    if payload["source"] == "btcpay_payment_ledger"
        && matches!(value(row, "payment_hash"), Value::Null)
    {
        return Ok(payload["record_type"] == "payment"
            && payload["payment_method_id"] == method
            && payload["stable_key"] == text(row, "external_id")
            && payload["invoice_id"] == text(receipt, "invoice_id"));
    }
    if matches!(method.as_str(), "BTC-LN" | "BTC-LNURL")
        || payload["kind"] == "lightning-receive"
        || truthy(value(row, "payment_hash"))
    {
        let hash = text(row, "payment_hash");
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(false);
        }
        let cfg = serde_json::from_str(&text(row, "wallet_config_json")).unwrap_or_default();
        return synced::owns_payment_hash(
            conn,
            profile,
            &cfg,
            &synced::HashedRow {
                external_id: &text(row, "external_id"),
                direction: "inbound",
                payment_hash: &hash,
                payment_hash_source: &text(row, "payment_hash_source"),
                raw_json: &raw,
            },
        );
    }
    if method != "BTC-ARK" || payload["kind"] != "ark-receive" {
        return Ok(false);
    }
    let key = text(row, "external_id");
    let Some((_, payment)) = key.rsplit_once(":payment:") else {
        return Ok(false);
    };
    Ok(match bark::payment_keys(&s(payment)) {
        bark::PaymentKey::Outpoint(point) => payload["outpoint"] == point,
        bark::PaymentKey::Movement {
            invoice_id,
            movement_id,
        } => {
            invoice_id == text(receipt, "invoice_id")
                && payload["invoice_id"] == invoice_id
                && payload["movement_id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| payload["movement_id"].to_string())
                    == movement_id
        }
        _ => false,
    })
}

struct Lot<'a> {
    row: &'a Value,
    remaining: BigInt,
}

// Bark splits an inbound movement into a gross receipt and a fee at the
// same timestamp. Pair the two by the adapter's identity before walking
// balances. Database creation order cannot assign the fee to a receipt.
fn receive_fees(
    conn: &Connection,
    profile: &str,
    rows: &[&Value],
    blocked: &HashSet<String>,
) -> Result<Option<HashMap<String, BigInt>>> {
    let mut fees = HashMap::new();
    let mut principals = HashMap::new();
    for row in rows {
        let Ok(raw) = serde_json::from_str::<serde_json::Value>(&text(row, "raw_json")) else {
            return Ok(None);
        };
        let Some(row_id) = raw["bark_row_id"].as_str() else {
            return Ok(None);
        };
        let id = text(row, "id");
        if raw["part"] == bark::PART_FEE {
            let Some(store) = raw["store_id"].as_str() else {
                return Ok(None);
            };
            let fee = integer(value(row, "fee"))?;
            let booked = source_funds_grades::booked(conn, profile, &id)?;
            if blocked.contains(&id)
                || !truthy(value(row, "confirmed_at"))
                || text(row, "direction") != "outbound"
                || text(row, "external_id")
                    != bark::fallback_identity(store, row_id, bark::PART_FEE)
                || integer(value(row, "amount"))? != 0.into()
                || fee <= 0.into()
                || booked.wallet != -&fee
                || booked.fee != fee
                || booked.unclassified
                || !booked.moves.is_empty()
                || booked.external != 0.into()
                || fees
                    .insert(row_id.to_owned(), (*row, raw.clone(), fee))
                    .is_some()
            {
                return Ok(None);
            }
        } else if text(row, "direction") == "inbound"
            && principals.insert(row_id.to_owned(), (*row, raw)).is_some()
        {
            return Ok(None);
        }
    }
    let mut result = HashMap::new();
    for (row_id, (principal, mut raw)) in principals {
        let Some(expected) = raw["fee_msat"].as_i64() else {
            return Ok(None);
        };
        if expected == 0 {
            continue;
        }
        let Some((fee_row, details, fee)) = fees.remove(&row_id) else {
            return Ok(None);
        };
        raw["part"] = serde_json::Value::from(bark::PART_FEE);
        raw.as_object_mut().unwrap().remove("_kassiber_bark_sync");
        raw.as_object_mut().unwrap().remove("_kassiber_provenance");
        let Some(net_msat) = raw["amount_msat"].as_i64() else {
            return Ok(None);
        };
        if raw != details
            || net_msat <= 0
            || BigInt::from(expected) != fee
            || value(principal, "occurred_at") != value(fee_row, "occurred_at")
            || BigInt::from(net_msat) + &fee != integer(value(principal, "amount"))?
        {
            return Ok(None);
        }
        result.insert(text(principal, "id"), fee);
    }
    Ok(fees.is_empty().then_some(result))
}

// Direct sync and conversion publish onchain_wallet, while a native book
// refresh publishes btcpay_wallet. Use the latest successful read, never
// the union. At equal instants only movements both reads confirm qualify.
fn bark_movements(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    cfg: &serde_json::Value,
) -> Result<Option<HashSet<String>>> {
    let states = rows(
        conn,
        "SELECT checkpoint_json, julianday(last_success_at) AS synced
         FROM freshness_source_states WHERE profile_id=?1 AND last_success_at IS NOT NULL
         AND ((source_type='onchain_wallet' AND source_key='onchain_wallet:'||?2)
           OR (source_type='btcpay_wallet' AND source_key='btcpay_wallet:'||?2))
         ORDER BY synced DESC",
        [profile, wallet],
    )?;
    let Some(first) = states.first() else {
        return Ok(None);
    };
    if states
        .iter()
        .any(|row| matches!(value(row, "synced"), Value::Null))
    {
        return Ok(Some(HashSet::new()));
    }
    let mut ids = confirmed_ids(first, cfg);
    if let Some(other) = states
        .get(1)
        .filter(|row| value(row, "synced") == value(first, "synced"))
    {
        let agreed = confirmed_ids(other, cfg);
        ids.retain(|id| agreed.contains(id));
    }
    Ok(Some(ids))
}

// A reserved stamp proves which adapter wrote a row. A subsequent
// successful wallet read must still confirm that debit.
fn bark_debit(
    row: &Value,
    raw: &serde_json::Value,
    movements: Option<&mut HashSet<String>>,
) -> bool {
    let Some(id) = raw["bark_row_id"].as_str().filter(|id| !id.is_empty()) else {
        return false;
    };
    if raw["part"] != bark::PART_PRINCIPAL {
        return false;
    }
    let stamped = match raw["kind"].as_str() {
        Some("lightning-send") => raw["_kassiber_bark_sync"] == true,
        Some("send-onchain" | "offboard" | "onchain-send") => {
            raw["_kassiber_provenance"]["import_source"] == "btcpay-bark"
        }
        _ => false,
    };
    match movements {
        Some(ids) => ids.remove(id) && (stamped || bark::matches_debit(&to_json(row), raw)),
        None => stamped,
    }
}

// A page may also name pending movements. Never use a page ID by itself
// as a receipt or a spend. Require a matching confirmed booking below.
fn confirmed_ids(state: &Value, cfg: &serde_json::Value) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(checkpoint) = serde_json::from_str::<serde_json::Value>(&text(state, "checkpoint_json"))
    else {
        return ids;
    };
    if checkpoint["backend"]["kind"] != "btcpay"
        || checkpoint["backend"]["name"] != cfg["backend"]
        || cfg["backend"].as_str().is_none_or(str::is_empty)
        || checkpoint["store_id"] != cfg["store_id"]
        || checkpoint["payment_method_id"] != "BTC-ARK"
    {
        return ids;
    }
    let mut unusable = HashSet::new();
    for page in checkpoint["btcpay_pages"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values())
    {
        let Some(stable) = page["stable_ids"].as_array() else {
            continue;
        };
        if page["rows"] != stable.len() {
            continue;
        }
        if let Some(pending) = page.get("pending_ids") {
            let Some(pending) = pending.as_array() else {
                continue;
            };
            unusable.extend(pending.iter().filter_map(serde_json::Value::as_str));
        }
        for id in stable.iter().filter_map(serde_json::Value::as_str) {
            if !ids.insert(id.to_owned()) {
                unusable.insert(id);
            }
        }
    }
    ids.retain(|id| !unusable.contains(id.as_str()));
    ids
}

pub(super) fn spends(
    conn: &Connection,
    profile: &str,
    inputs: &source_funds_report::Inputs<'_>,
    blocked: &HashSet<String>,
    moved: &HashMap<String, BigInt>,
    history: &mut History,
) -> Result<()> {
    let active = &inputs.active;
    let mut pending = HashMap::<String, Vec<Value>>::new();
    // An exclusion or file import breaks continuity from that instant
    // forward. An unreadable boundary cannot be ordered and blocks all.
    let time = |row: &Value| kassiber_wallets::time::timestamp(&text(row, "occurred_at")).ok();
    let mut uncertain = HashMap::new();
    for row in rows(
        conn,
        "SELECT wallet_id,occurred_at FROM transactions t WHERE profile_id=? AND asset='BTC' AND
         (excluded IS NOT 0 OR EXISTS (SELECT 1 FROM import_batch_transactions b WHERE b.transaction_id=t.id))",
        [profile],
    )? {
        let boundary = time(&row);
        let first = uncertain.entry(text(&row, "wallet_id")).or_insert_with(|| boundary.clone());
        if boundary < *first {
            *first = boundary;
        }
    }
    let mut wallets = BTreeMap::<String, Vec<&Value>>::new();
    for row in active.iter().filter(|r| text(r, "asset") == "BTC") {
        let wallet = text(row, "wallet_id");
        if uncertain
            .get(&wallet)
            .is_none_or(|limit| time(row).as_ref() < limit.as_ref())
        {
            wallets.entry(wallet).or_default().push(row);
        }
    }
    for (wallet, mut rows) in wallets {
        let Ok(cfg) =
            serde_json::from_str::<serde_json::Value>(&text(rows[0], "wallet_config_json"))
        else {
            continue;
        };
        if cfg["sync_source"] != "btcpay"
            || matches!(
                cfg["source_mode"].as_str(),
                Some("payments" | "payment_ledger")
            )
            || !matches!(
                cfg["payment_method_id"].as_str(),
                Some("BTC-ARK" | "BTC-CHAIN")
            )
        {
            continue;
        }
        let mut movements = None;
        let fees = if cfg["payment_method_id"] == "BTC-ARK" {
            let Some(fees) = receive_fees(conn, profile, &rows, blocked)? else {
                continue;
            };
            movements = bark_movements(conn, profile, &wallet, &cfg)?;
            fees
        } else {
            HashMap::new()
        };
        // Make every simultaneous receipt visible to the strict chronology
        // check below. Creation order cannot establish which came first.
        rows.sort_by_cached_key(|row| (time(row), text(row, "direction") != "inbound"));
        let mut pool = Vec::<Lot>::new();
        for row in rows {
            let id = text(row, "id");
            let Ok(raw) = serde_json::from_str::<serde_json::Value>(&text(row, "raw_json")) else {
                break;
            };
            let synced = if cfg["payment_method_id"] == "BTC-ARK" {
                raw["source"] == bark::RAW_SOURCE
                    && raw["store_id"] == cfg["store_id"]
                    && match text(row, "direction").as_str() {
                        // receive_fees already paired every inbound fee.
                        "outbound" if raw["part"] == bark::PART_FEE => true,
                        "outbound" => bark_debit(row, &raw, movements.as_mut()),
                        "inbound" => {
                            history.receipts.contains_key(&id)
                                || raw["_kassiber_bark_sync"] == true
                                || raw["_kassiber_provenance"]["import_source"] == "btcpay-bark"
                        }
                        _ => false,
                    }
            } else {
                raw["_kassiber_provenance"]["import_source"] == "btcpay"
                    && raw["TransactionId"] == text(row, "external_id")
            };
            if !synced {
                break;
            }
            let amount = integer(value(row, "amount"))?;
            let fee = if truthy(value(row, "fee")) {
                integer(value(row, "fee"))?
            } else {
                0.into()
            };
            if blocked.contains(&id)
                || history.shared_rows.contains(&id)
                || !truthy(value(row, "confirmed_at"))
                || truthy(value(row, "privacy_boundary"))
                || (truthy(value(row, "amount_includes_fee")) && fee == 0.into())
                || fee < 0.into()
                || amount < 0.into()
            {
                break;
            }
            if raw["part"] == bark::PART_FEE && cfg["payment_method_id"] == "BTC-ARK" {
                continue;
            }
            if text(row, "direction") == "inbound" {
                if fee != 0.into()
                    || amount == 0.into()
                    || pool.len() >= 500
                    || !(history.receipts.contains_key(&id) || moved.get(&id) == Some(&amount))
                {
                    break;
                }
                pool.push(Lot {
                    row,
                    remaining: amount - fees.get(&id).cloned().unwrap_or_default(),
                });
                continue;
            }
            if text(row, "direction") != "outbound" || pool.is_empty() {
                break;
            }
            let Ok(boundary) =
                kassiber_custody::components::review::boundary_amounts(&to_json(row))
            else {
                break;
            };
            let (Some(principal), Some(debit)) = (
                boundary["principal_msat"].as_i64(),
                boundary["wallet_movement_msat"].as_i64(),
            ) else {
                break;
            };
            let debit = BigInt::from(debit);
            let booked = source_funds_grades::booked(conn, profile, &id)?;
            let moves: BigInt = booked.moves.iter().map(|(_, n)| n).sum();
            if debit <= 0.into()
                || booked.unclassified
                || booked.wallet != -&debit
                || booked.fee != fee
                || principal < 0
                || moves + booked.external != BigInt::from(principal)
            {
                break;
            }
            if !pool.iter().all(|l| {
                source_funds_report::timestamp_after(
                    value(row, "occurred_at"),
                    value(l.row, "occurred_at"),
                )
            }) {
                break;
            }
            let available: BigInt = pool.iter().map(|l| &l.remaining).sum();
            if debit > available || (pool.len() > 1 && debit != available) {
                break;
            }
            if amount != 0.into() {
                let weights = if pool.len() == 1 {
                    vec![debit.clone()]
                } else {
                    pool.iter().map(|l| l.remaining.clone()).collect()
                };
                let shares = source_funds_grades::largest_remainder(&amount, &weights);
                if shares.iter().any(|a| *a <= 0.into()) {
                    break;
                }
                for ((lot, gross), share) in pool.iter().zip(weights).zip(shares) {
                    let mut edge = link(&text(lot.row, "id"), &id, &share, &gross, "btcpay_spend");
                    replace(&mut edge, "link_type", s("btcpay_spend"));
                    pending.entry(id.clone()).or_default().push(edge);
                }
            }
            if debit == available {
                pool.clear()
            } else {
                pool[0].remaining -= debit
            }
        }
    }
    follow_transfers(inputs, history, blocked, pending)
}

/// Walk forward only from settled receipts. A payment to an exchange or
/// a sweep may already have a stored link, which traversal always prefers.
/// Never manufacture a match from a balance, a timestamp or a destination.
fn follow_transfers(
    inputs: &source_funds_report::Inputs<'_>,
    history: &mut History,
    blocked: &HashSet<String>,
    mut pending: HashMap<String, Vec<Value>>,
) -> Result<()> {
    use source_funds_grades::Grade;
    let mut frontier: Vec<_> = history.receipts.keys().cloned().collect();
    let btc: HashMap<_, _> = inputs
        .active
        .iter()
        .filter(|r| {
            text(r, "asset") == "BTC"
                && truthy(value(r, "confirmed_at"))
                && !truthy(value(r, "privacy_boundary"))
        })
        .map(|r| (text(r, "id"), r))
        .collect();
    for (key, (received_msat, gross)) in &inputs.allocations {
        let (from, to, kind) = key;
        let (Some(debit), Some(credit)) = (btc.get(from), btc.get(to)) else {
            continue;
        };
        if inputs.allocation_grades.get(key) != Some(&Grade::Proven)
            || blocked.contains(to)
            || !current_observation(credit)
            || history.shared_rows.contains(to)
            || received_msat != gross
            || integer(value(debit, "amount"))? != *gross
            || integer(value(credit, "amount"))? != *received_msat
            || text(debit, "direction") != "outbound"
            || text(credit, "direction") != "inbound"
            || history.links.contains_key(to)
            || !pending.contains_key(from)
        {
            continue;
        }
        let mut edge = link(from, to, received_msat, gross, "custody_component");
        replace(&mut edge, "link_type", s(kind.as_str()));
        replace(
            &mut edge,
            "explanation",
            s("The current journal verifies this transfer between wallets."),
        );
        pending.entry(to.clone()).or_default().push(edge);
    }
    let mut downstream = HashMap::<String, Vec<String>>::new();
    for (id, edges) in &pending {
        for edge in edges {
            downstream
                .entry(text(edge, "from_transaction_id"))
                .or_default()
                .push(id.clone());
        }
    }
    let mut seen = HashSet::new();
    while let Some(from) = frontier.pop() {
        seen.insert(from.clone());
        for to in downstream.remove(&from).unwrap_or_default() {
            if pending.get(&to).is_some_and(|edges| {
                edges
                    .iter()
                    .all(|e| seen.contains(&text(e, "from_transaction_id")))
            }) {
                history
                    .links
                    .insert(to.clone(), pending.remove(&to).unwrap());
                frontier.push(to);
            }
        }
    }
    Ok(())
}
