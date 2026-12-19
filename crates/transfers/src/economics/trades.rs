use super::*;
use prices::{premium, ratio, rounded, worth};

pub(super) fn trade(
    conn: &Connection,
    cache: &mut Cache,
    book_currency: &str,
    obs: &Observation,
    row: &Json,
    raw: &Value,
    receipt: Option<&Json>,
) -> Result<Option<Event>> {
    let side = receipt.map_or_else(|| field(row, "kind"), |r| field(r, "side"));
    let buy = side == "buy";
    if !matches!(
        (side, field(row, "direction")),
        ("buy", "inbound") | ("sell", "outbound")
    ) {
        return Ok(None);
    }
    let currency = receipt.map_or_else(|| field(row, "fiat_currency"), |r| field(r, "currency"));
    let currency = if quote_currency(currency) {
        currency
    } else {
        book_currency
    };
    let mut provider = obs.provider;
    let mut fees: Vec<_> = obs.fee().into_iter().collect();
    let mut estimated = false;
    let mut reported = None;
    let mut reported_rate = None;
    let mut total = None;
    let mut consideration = None;
    let mut quote = None;
    let quantity = units(obs.principal);
    if let Some(receipt) = receipt {
        provider = match field(receipt, "platform") {
            "robosats" => "RoboSats",
            "hodlhodl" => "Hodl Hodl",
            "peach" => "Peach",
            "bisq" => "Bisq",
            "cash" => "cash",
            _ => "P2P",
        };
        total = finite_price(field(receipt, "amount"))
            .ok()
            .map(|n| n.copy_abs());
        estimated = receipt["amount"].is_null();
        quote = prices::saved(&receipt["benchmark"]);
    } else if row["pricing_source_kind"] == "exchange_execution" && row["fiat_currency"] == currency
    {
        if let Some(ev) = fees::evidence(raw).filter(|v| v.currency == currency) {
            consideration = ev.consideration;
            total = ev.total;
            if let Some(fee) = ev.fee.filter(Decimal::is_positive) {
                fees.push(json!({"asset":currency,"amount":fixed(&fee),"kind":"fiat"}));
            }
        } else {
            // A provider can report a gross or net value or only a unit rate.
            // Neither permits inventing a paid amount or a zero commission.
            reported = number(field(row, "fiat_value_exact"));
            reported_rate = number(field(row, "fiat_rate_exact"));
        }
    }
    let quote = match quote {
        Some(q) => Some(q),
        None => cache.sample(conn, &obs.asset, currency, &obs.at)?,
    };
    let market = quote.as_ref().map(|q| &q.rate);
    let market_value = market.and_then(|m| worth(m, obs.principal));
    let execution_delta = consideration
        .as_ref()
        .zip(market_value.as_ref())
        .and_then(|(v, m)| prices::delta(v, m));
    let effective_delta = total
        .as_ref()
        .zip(market)
        .and_then(|(v, m)| prices::delta(v, &worth(m, obs.movement)?));
    let execution = consideration.as_ref().and_then(|v| ratio(v, &quantity));
    let effective = total.as_ref().and_then(|v| ratio(v, &units(obs.movement)));
    let pct = execution
        .as_ref()
        .zip(market)
        .and_then(|(r, m)| premium(r, m));
    let effective_pct = effective
        .as_ref()
        .zip(market)
        .and_then(|(r, m)| premium(r, m));
    let cash = json!({"asset":currency,"amount":total.as_ref().or(consideration.as_ref()).or(reported.as_ref()).map(fixed),
        "basis":if total.is_some(){"payment"}else if consideration.is_some(){"consideration"}else if reported.is_some(){"reported"}else{"missing"}});
    let coin = obs.leg(obs.movement);
    let (out, incoming) = if buy { (cash, coin) } else { (coin, cash) };
    let body = json!({"id":format!("trade:{}",obs.id),"transaction_id":obs.id,"kind":side,
        "provider":provider,"p2p":receipt.is_some(),"asset":obs.asset,"currency":currency,
        "estimated":estimated,"occurred_at":obs.at,"out":out,"in":incoming,"fees":fees,
        "principal_msat":obs.principal.to_string(),"consideration":consideration.as_ref().map(fixed),
        "payment":total.as_ref().map(fixed),"reported_rate":reported_rate.as_ref().map(fixed),"reported_value":reported.as_ref().map(fixed),
        "market_rate":market.map(fixed),"market_value":market_value.as_ref().map(fixed),
        "execution_rate":execution.as_ref().map(fixed),"effective_rate":effective.as_ref().map(fixed),
        "premium_pct":pct.as_ref().map(rounded),"effective_premium_pct":effective_pct.as_ref().map(rounded),
        "execution_delta":execution_delta,"effective_delta":effective_delta,"benchmark":quote.map(|q|q.detail)});
    Ok(Some(Event {
        body,
        premium: effective_pct,
        boundary: false,
    }))
}

// Only project an unambiguous single journal entry for the entire principal.
// The tax engine owns basis, country rules and gains, including carry.
pub(super) fn journal(
    conn: &Connection,
    scope: &Scope<'_>,
    currency: &str,
    events: &mut [Event],
) -> Result<()> {
    // Ledger composition writes the effective acquisition basis to fiat_value.
    // Only disposals carry a separate cost_basis column.
    let entries=rows(conn,"SELECT j.transaction_id,j.asset,j.entry_type,j.quantity,
         CASE WHEN j.entry_type='acquisition' THEN j.fiat_value_exact ELSE j.cost_basis_exact END AS cost_basis_exact,
         CASE WHEN j.entry_type='disposal' AND coalesce(t.taxability_override,1)!=0
          AND coalesce(j.at_category,'')!='neu_swap' THEN j.gain_loss_exact END AS gain
         FROM journal_entries j JOIN transactions t ON t.id=j.transaction_id AND t.profile_id=j.profile_id
         WHERE j.profile_id=? AND j.workspace_id=? AND j.entry_type IN ('acquisition','disposal')
         AND NOT EXISTS(SELECT 1 FROM journal_quarantines q WHERE q.transaction_id=j.transaction_id)",
        params![scope.profile_id,scope.workspace_id])?;
    let mut index = BTreeMap::new();
    for entry in entries {
        let row = codec::to_json(&entry);
        index
            .entry(field(&row, "transaction_id").to_owned())
            .and_modify(|e| *e = None)
            .or_insert(Some(row));
    }
    for event in events {
        let body = &mut event.body;
        if body["estimated"] == true || body["partial"] == true || body["kind"] == "wallet_path" {
            continue;
        }
        let Some(Some(row)) = index.get(field(body, "transaction_id")) else {
            continue;
        };
        let buy = body["kind"] == "buy";
        if row["entry_type"] != if buy { "acquisition" } else { "disposal" }
            || row["asset"] != body["asset"]
        {
            continue;
        }
        let Some(quantity) = row["quantity"].as_i64().and_then(i64::checked_abs) else {
            continue;
        };
        if field(body, "principal_msat").parse::<i64>().ok() != Some(quantity) {
            continue;
        }
        let amount = |k| finite_price(field(row, k)).ok().as_ref().map(fixed);
        body["journal"] = json!({"currency":currency,"cost_basis":amount("cost_basis_exact"),"gain_loss":amount("gain")});
    }
    Ok(())
}
