use super::*;
use prices::{premium, ratio, rounded, worth};

// Authored links remain useful before processing. Current journal edges add
// automatic matches. Never count the same component/slice via both paths.
pub(super) fn load(conn: &Connection, scope: &Scope<'_>, fresh: bool) -> Result<Vec<Json>> {
    let mut links = Vec::new();
    let mut authored = BTreeSet::new();
    for kind in ["transaction_pair", "direct_swap_payout"] {
        for term in records::terms(conn, scope, kind)? {
            let row = codec::to_json(&term);
            authored.insert(field(&row, "component_id").to_owned());
            links.push(row);
        }
    }
    if fresh {
        let edges=rows(conn,
            "SELECT decision_id AS legacy_source_id,component_id,source_transaction_id AS out_transaction_id,
             target_transaction_id AS in_transaction_id,source_end_msat-source_start_msat AS allocated_source_amount_msat,
             target_end_msat-target_start_msat AS allocated_sink_amount_msat,'move' AS review_kind
             FROM journal_custody_decisions WHERE profile_id=?1 AND workspace_id=?2
             UNION ALL
             SELECT relation_id,component_id,source_transaction_id,target_transaction_id,
             source_amount_msat,target_amount_msat,'swap' FROM journal_custody_economic_relations
             WHERE profile_id=?1 AND workspace_id=?2 AND relation_kind='conversion'",
             params![scope.profile_id,scope.workspace_id])?;
        for edge in edges {
            let row = codec::to_json(&edge);
            if !authored.contains(field(&row, "component_id")) {
                links.push(row)
            }
        }
    }
    let mut counts = BTreeMap::new();
    for row in &links {
        for key in ["out_transaction_id", "in_transaction_id"] {
            *counts.entry(field(row, key).to_owned()).or_insert(0usize) += 1;
        }
    }
    for row in &mut links {
        row["shared"] = json!(["out_transaction_id", "in_transaction_id"]
            .iter()
            .any(|k| !field(row, k).is_empty() && counts[field(row, k)] > 1));
    }
    Ok(links)
}

pub(super) fn event(
    conn: &Connection,
    cache: &mut Cache,
    currency: &str,
    obs: &BTreeMap<String, Observation>,
    row: &Json,
) -> Result<Option<Event>> {
    let Some(a) = obs.get(field(row, "out_transaction_id")) else {
        return Ok(None);
    };
    let b = obs.get(field(row, "in_transaction_id"));
    let payout = row["term_kind"] == "direct_swap_payout";
    if !payout && b.is_none() {
        return Ok(None);
    }
    let asset = if payout {
        field(row, "payout_asset")
    } else {
        &b.unwrap().asset
    };
    let sent = row["allocated_source_amount_msat"]
        .as_i64()
        .or_else(|| row["reviewed_source_amount_msat"].as_i64())
        .unwrap_or(a.principal);
    let received = if payout {
        row["payout_amount_msat"].as_i64()
    } else {
        row["allocated_sink_amount_msat"]
            .as_i64()
            .or_else(|| b.map(|x| x.principal))
    };
    let Some(received) = received.filter(|n| *n > 0 && b.is_none_or(|x| *n <= x.principal)) else {
        return Ok(None);
    };
    if sent <= 0 || sent > a.principal || !symbol(asset) {
        return Ok(None);
    }
    let same = a.asset == asset
        || (matches!(a.asset.as_str(), "BTC" | "LBTC") && matches!(asset, "BTC" | "LBTC"));
    let gap = same.then(|| a.movement - received);
    let principal_gap = same.then(|| a.principal - received);
    let term = row["swap_fee_msat"].as_i64();
    let stated = row["swap_fee_kind"] == crate::pair_spec::STATED_FEE && term == gap;
    let attested = row["swap_fee_kind"] == crate::pair_spec::ATTESTED_FEE && term == principal_gap;
    // 'combined' captures a signed difference on a full send. A partial
    // slice or a shared transaction cannot stand for the whole debit.
    let combined = row["swap_fee_kind"] == "combined" && term == gap;
    let complete = row["shared"] != true
        && b.is_none_or(|b| received == b.principal)
        && (sent == a.principal || (same && (combined || stated || attested)));
    let debit = if complete { a.movement } else { sent };
    let mut fees = Vec::new();
    let mut difference = None;
    if complete {
        fees.extend(a.fee());
        if let Some(principal_gap) = principal_gap {
            if (stated || attested) && principal_gap > 0 {
                fees.push(json!({"asset":a.asset,"msat":principal_gap.to_string(),"amount":fixed(&units(principal_gap)),"kind":if stated{"provider"}else{"attested"}}));
            } else if principal_gap != 0 {
                difference = Some(principal_gap);
            }
        }
    }
    let incoming = if payout {
        json!({"asset":asset,"amount":fixed(&units(received)),"msat":received.to_string()})
    } else {
        b.unwrap().leg(received)
    };
    let kind = if payout {
        "payout"
    } else if !same
        || a.asset != asset
        || field(row, "review_kind").contains("swap")
        || b.is_some_and(|b| b.rail != a.rail)
    {
        "swap"
    } else {
        "transfer"
    };
    let mut body = json!({"id":format!("link:{}",field(row,"legacy_source_id")),"transaction_id":a.id,
        "provider":a.provider,"kind":kind,"asset":a.asset,"currency":currency,
        "occurred_at":a.at,"out":a.leg(debit),"in":incoming,"partial":!complete,
        "fees":fees,"estimated":false,"difference_msat":difference.map(|n|n.to_string()),"difference":difference.map(|v|fixed(&units(v))),
        "principal_msat":if complete{a.principal}else{sent}.to_string()});
    // Unlike assets are compared in book currency at a single observation
    // time. Never subtract native quantities or peg a stablecoin to fiat.
    if !same {
        let out = cache.sample(conn, &a.asset, currency, &a.at)?;
        let incoming = cache.sample(conn, asset, currency, &a.at)?;
        let out_fmv = out.as_ref().and_then(|q| worth(&q.rate, debit));
        let in_fmv = incoming.as_ref().and_then(|q| worth(&q.rate, received));
        let pct = in_fmv
            .as_ref()
            .zip(out_fmv.as_ref())
            .and_then(|(i, o)| premium(i, o));
        body["out_market_value"] = json!(out_fmv.as_ref().map(fixed));
        body["in_market_value"] = json!(in_fmv.as_ref().map(fixed));
        body["effective_delta"] = json!(in_fmv
            .as_ref()
            .zip(out_fmv.as_ref())
            .and_then(|(i, o)| prices::delta(i, o)));
        body["effective_premium_pct"] = json!(pct.as_ref().map(rounded));
        body["effective_rate"] = json!(ratio(&units(received), &units(debit)).as_ref().map(fixed));
        body["benchmark"] = json!(out.map(|q| q.detail));
        body["in_benchmark"] = json!(incoming.map(|q| q.detail));
    }
    Ok(Some(Event::new(body)))
}

// A possible adjacent trade in the same wallet, never an ownership or
// lot-selection claim. Ambiguous equal-amount flows deliberately stay apart.
pub(super) fn routes(events: &mut [Event], obs: &BTreeMap<String, Observation>) {
    let mut entries = BTreeMap::new();
    for (i, event) in events.iter().enumerate() {
        let body = &event.body;
        if body["partial"] == true || body["estimated"] == true {
            continue;
        }
        for key in ["in", "out"] {
            let leg = &body[key];
            let Some(tx) = obs.get(field(leg, "transaction_id")) else {
                continue;
            };
            let Some(t) = instant(&tx.at) else { continue };
            let (ins, outs) = entries
                .entry((&tx.wallet, &tx.asset, field(leg, "msat").to_owned()))
                .or_insert_with(|| (Vec::new(), Vec::new()));
            if key == "in" {
                ins.push((i, t))
            } else {
                outs.push((i, t))
            }
        }
    }
    for (ins, outs) in entries.values() {
        if let ([(i, start)], [(j, end)]) = (ins.as_slice(), outs.as_slice()) {
            if i == j || end <= start || end.saturating_sub(*start) > 86_400_000_000 {
                continue;
            }
            for (here, there, key) in [(*i, *j, "possible_next"), (*j, *i, "possible_previous")] {
                let target = &events[there].body;
                events[here].body[key] = json!({"id":target["id"],"out":target["out"],"in":target["in"],"occurred_at":target["occurred_at"]});
            }
        }
    }
}
