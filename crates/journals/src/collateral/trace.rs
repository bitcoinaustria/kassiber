//! Local evidence for reviewing a retained pledge. No admission, watch, sync or write.
use super::{database, py, Result};
use kassiber_custody::journal_support::collateral_graph;
use kassiber_store::rusqlite::{Connection, OptionalExtension};
use kassiber_wallets::freshness::graph::cached_reference;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) && id.bytes().any(|b| b != b'0')
}

fn graph(raw: &str, id: &str, network: &str) -> Option<Value> {
    let (mut g, complete) = collateral_graph(raw).ok()??;
    if !complete
        || !valid_id(id)
        || g["txid"]
            .as_str()
            .is_some_and(|t| !t.is_empty() && !t.eq_ignore_ascii_case(id))
        || g["chain"]
            .as_str()
            .is_some_and(|c| !c.is_empty() && c != "bitcoin")
        || g["network"]
            .as_str()
            .is_some_and(|n| !n.is_empty() && n != network)
        || g["inputs"].as_array()?.is_empty()
        || g["outputs"].as_array()?.is_empty()
        || g["outputs"].as_array()?.iter().enumerate().any(|(i, o)| {
            o["n"].as_u64() != Some(i as u64)
                || o["value_sats"].as_u64().is_none()
                || o["script"].as_str().is_none_or(str::is_empty)
        })
    {
        return None;
    }
    g["txid"] = json!(id);
    Some(g)
}

struct Output {
    txid: String,
    n: u64,
    script: String,
    sats: u64,
}

impl Output {
    fn address(&self, network: &str) -> Option<String> {
        kassiber_wallets::key_exposure::address_for_script(&self.script, network)
    }

    // Only a single funding input can establish an unambiguous path for this hint.
    fn spent_by(&self, graph: &Value) -> bool {
        let Some([input]) = graph["inputs"].as_array().map(Vec::as_slice) else {
            return false;
        };
        input["outpoint"] == format!("{}:{}", self.txid, self.n)
            && (input["script"].is_null()
                || input["script"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&self.script)))
            && (input["value_sats"].is_null() || input["value_sats"].as_u64() == Some(self.sats))
            && graph["outputs"].as_array().is_some_and(|outputs| {
                outputs
                    .iter()
                    .try_fold(0u64, |total, o| {
                        total.checked_add(o["value_sats"].as_u64()?)
                    })
                    .is_some_and(|total| total <= self.sats)
            })
    }
}

fn in_scope(conn: &Connection, profile: &str, config: &Value, raw: &str) -> Result<bool> {
    let row = py(json!({"config_json":config,"raw_json":raw}))?;
    Ok(
        kassiber_setup::networks::guard_observation(conn, profile, &row, "collateral_trace")
            .is_ok(),
    )
}

enum Spend {
    Receipt { data: Value, address: String },
    Intermediate(Value),
}

// Wallet inventory and derived scripts are indexed across the entire book.
// The index already stores normalized chain and network names.
fn script_owners(conn: &Connection, profile: &str, network: &str, g: &Value) -> Result<Value> {
    let scripts = g["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o["script"].as_str().map(str::to_ascii_lowercase))
        .collect();
    let (index, _) = crate::loader::owned_index(conn, profile, &scripts)
        .map_err(|e| kassiber_envelope::AppError::new("internal_error", e.to_string()))?;
    let mut owners = kassiber_custody::codec::to_json(&index)["by_script"].take();
    let network = kassiber_wallets::descriptors::normalize_network("bitcoin", network)
        .map_err(|_| kassiber_envelope::AppError::new("validation", "Invalid Bitcoin network"))?;
    if let Some(scripts) = owners.as_object_mut() {
        for entries in scripts.values_mut().filter_map(Value::as_array_mut) {
            entries.retain(|e| e["chain"] == "bitcoin" && e["network"] == network);
        }
    }
    Ok(owners)
}

fn receipt_credit(
    conn: &Connection,
    profile: &str,
    network: &str,
    wallet: &str,
    raw: &str,
    g: &Value,
) -> Result<Option<i128>> {
    let Some(outputs) = g["outputs"].as_array() else {
        return Ok(None);
    };
    // The Bitcoin observer records which scripts it tracked for this wallet.
    // Older observations may have only the book's script inventory.
    let original: Value = serde_json::from_str(raw).unwrap_or_default();
    let tracked = original["observer_owned_scripts"]
        .as_array()
        .map(|scripts| {
            scripts
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .collect::<BTreeSet<_>>()
        });
    let owners = if tracked.is_none() {
        script_owners(conn, profile, network, g)?
    } else {
        Value::Null
    };
    Ok(outputs.iter().try_fold(0i128, |credit, output| {
        let script = output["script"].as_str()?.to_ascii_lowercase();
        let owned = match &tracked {
            Some(scripts) => scripts.contains(&script),
            None => {
                let matches = owners[&script]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                matches.iter().any(|m| m["wallet_id"] == wallet)
                    || (outputs.len() == 1 && matches.is_empty())
            }
        };
        if owned {
            credit.checked_add(i128::from(output["value_sats"].as_u64()?) * 1000)
        } else {
            Some(credit)
        }
    }))
}

/// Find one spending transaction. Text searches only cut down the candidates.
/// Require a parsed outpoint and consistent amounts before presenting anything.
/// Duplicate receipts, competing spends and a truncated search all suppress the hint.
fn spend(
    conn: &Connection,
    profile: &str,
    network: &str,
    start: i64,
    outputs: &[Output],
    allow_hop: bool,
) -> Result<Option<Spend>> {
    let Some(first) = outputs.first() else {
        return Ok(None);
    };
    let matches = |g: &Value| {
        outputs.iter().find(|o| {
            g["inputs"].as_array().is_some_and(|inputs| {
                inputs
                    .iter()
                    .any(|i| i["outpoint"] == format!("{}:{}", o.txid, o.n))
            })
        })
    };
    let mut stmt = conn
        .prepare(
            "SELECT t.id, lower(t.external_id), t.occurred_at, t.amount, t.raw_json, w.config_json, t.wallet_id
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
         WHERE t.profile_id=? AND t.excluded=0 AND t.asset='BTC' AND t.direction='inbound'
         AND t.amount>0 AND instr(lower(t.raw_json),?)>0 LIMIT 33",
        )
        .map_err(database)?;
    let mut rows = stmt.query([profile, &first.txid]).map_err(database)?;
    let mut found = None;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(database)? {
        count += 1;
        if count > 32 {
            return Ok(None);
        }
        let config: Value =
            serde_json::from_str(&row.get::<_, String>(5).map_err(database)?).unwrap_or_default();
        if config["network"] != network || config["chain"] != "bitcoin" {
            continue;
        }
        let id: String = row.get(0).map_err(database)?;
        let txid = row
            .get::<_, Option<String>>(1)
            .map_err(database)?
            .unwrap_or_default();
        let date: String = row.get(2).map_err(database)?;
        let amount: i64 = row.get(3).map_err(database)?;
        let raw: String = row.get(4).map_err(database)?;
        let wallet: String = row.get(6).map_err(database)?;
        let Some(mut g) = graph(&raw, &txid, network) else {
            continue;
        };
        let Some(output) = matches(&g) else { continue };
        if found.is_some()
            || txid == first.txid
            || !output.spent_by(&g)
            || !in_scope(conn, profile, &config, &raw)?
            || kassiber_rates::time::parse(&date).is_none_or(|t| t < start)
            || receipt_credit(conn, profile, network, &wallet, &raw, &g)?
                != Some(i128::from(amount))
        {
            return Ok(None);
        }
        let Some(address) = output.address(network) else {
            return Ok(None);
        };
        let data = json!({"transaction_id":id,"occurred_at":date,"amount_msat":amount.to_string()});
        found = Some((
            txid,
            output.n,
            g["outputs"].take(),
            Spend::Receipt { data, address },
        ));
    }
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT txid FROM transaction_graph_cache
        WHERE chain='bitcoin' AND network=? AND instr(lower(payload_json),?)>0 AND txid<>? LIMIT 9",
        )
        .map_err(database)?;
    let mut rows = stmt
        .query([network, &first.txid, &first.txid])
        .map_err(database)?;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(database)? {
        count += 1;
        if count > 8 {
            return Ok(None);
        }
        let txid: String = row.get(0).map_err(database)?;
        if !valid_id(&txid) {
            continue;
        }
        let Some(raw) = cached_reference(conn, "bitcoin", network, &txid)? else {
            continue;
        };
        let Some(g) = graph(&raw.to_string(), &txid, network) else {
            continue;
        };
        let Some(output) = matches(&g) else { continue };
        // A separate output can pay for a fee bump. Its cached spend
        // competes with the receipt only if it also consumes that outpoint.
        if let Some((id, n, observed, _)) = &found {
            if id == &txid && (*n != output.n || *observed != g["outputs"]) {
                return Ok(None);
            }
            if !g["inputs"].as_array().is_some_and(|inputs| {
                inputs
                    .iter()
                    .any(|i| i["outpoint"] == format!("{}:{n}", first.txid))
            }) {
                continue;
            }
        }
        if !output.spent_by(&g) {
            return Ok(None);
        }
        if let Some((id, ..)) = &found {
            if id != &txid {
                return Ok(None);
            }
        } else if allow_hop {
            found = Some((txid, output.n, Value::Null, Spend::Intermediate(g)));
        }
    }
    Ok(found.map(|(_, _, _, v)| v))
}

/// Display-only projection. A prefund may have multiple outputs. Never pick
/// the largest. Only show an intermediary if a receipt spends that exact output.
pub(super) fn trace(conn: &Connection, profile: &str, id: &str, principal: i128) -> Result<Value> {
    let missing = || Ok(json!({"transaction_id":id,"status":"unavailable"}));
    let row = conn.query_row(
        "SELECT lower(t.external_id),t.occurred_at,t.raw_json,w.config_json FROM transactions t
         JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
         WHERE t.profile_id=? AND t.id=? AND t.excluded=0 AND t.direction='outbound' AND t.asset='BTC'
         AND t.external_id IS NOT NULL AND t.raw_json IS NOT NULL",
        [profile,id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))
    ).optional().map_err(database)?;
    let Some((txid, date, raw, config)) = row else {
        return missing();
    };
    let config: Value = serde_json::from_str(&config).unwrap_or_default();
    let Some(network @ ("main" | "test" | "testnet" | "testnet4" | "regtest" | "signet")) =
        config["network"].as_str()
    else {
        return missing();
    };
    if config["chain"] != "bitcoin" || !in_scope(conn, profile, &config, &raw)? {
        return missing();
    }
    let Some(start) = kassiber_rates::time::parse(&date) else {
        return missing();
    };
    let Some(g) = graph(&raw, &txid, network) else {
        return missing();
    };
    let outputs = foreign_outputs(conn, profile, network, &g)?;
    let [(n, script, Some(sats))] = outputs.as_slice() else {
        return Ok(json!({"transaction_id":id,"status":"ambiguous"}));
    };
    if *sats == 0 || i128::from(*sats) * 1000 != principal {
        return missing();
    }
    let first = Output {
        txid,
        n: *n,
        script: script.clone(),
        sats: *sats,
    };
    let Some(address) = first.address(network) else {
        return missing();
    };
    let mut result = json!({"transaction_id":id,"status":"found","destination":address,"vout":n});
    match spend(conn, profile, network, start, &[first], true)? {
        Some(Spend::Receipt { data, .. }) => result["receipt"] = data,
        Some(Spend::Intermediate(g)) if g["outputs"].as_array().is_some_and(|v| v.len() <= 4) => {
            let outputs: Vec<_> = foreign_outputs(conn, profile, network, &g)?
                .into_iter()
                .filter_map(|(n, script, sats)| {
                    Some(Output {
                        txid: g["txid"].as_str()?.into(),
                        n,
                        script,
                        sats: sats?,
                    })
                })
                .collect();
            if let Some(Spend::Receipt { address, data }) =
                spend(conn, profile, network, start, &outputs, false)?
            {
                result["via"] = json!(address);
                result["receipt"] = data;
            }
        }
        _ => {}
    }
    Ok(result)
}

fn foreign_outputs(
    conn: &Connection,
    profile: &str,
    network: &str,
    g: &Value,
) -> Result<Vec<(u64, String, Option<u64>)>> {
    let outputs: Vec<_> = g["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            Some((
                o["n"].as_u64()?,
                o["script"].as_str()?.to_lowercase(),
                o["value_sats"].as_u64(),
            ))
        })
        .collect();
    let owners = script_owners(conn, profile, network, g)?;
    Ok(outputs
        .into_iter()
        .filter(|(_, script, _)| owners[script].as_array().is_none_or(Vec::is_empty))
        .collect())
}

/// An unsupported spend (including multiple inputs) is evidence too. Do not
/// turn it into an amount match just because the path cannot be traced.
pub(super) fn inputs_missing(raw: &str) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    [&data, &data["tx"], &data["ownership_graph"]]
        .iter()
        .all(|source| {
            source["vin"].is_null() || source["vin"].as_array().is_some_and(Vec::is_empty)
        })
}

/// Only inspect the receipt's direct parent and at most one cached parent.
/// The forward check still has to verify the exact output and unique receipt.
pub(super) fn parents(
    conn: &Connection,
    raw: &str,
    txid: &str,
    network: &str,
) -> Result<Vec<String>> {
    fn parent(g: Value) -> Option<String> {
        let [i] = g["inputs"].as_array()?.as_slice() else {
            return None;
        };
        Some(i["outpoint"].as_str()?.split_once(':')?.0.to_owned())
    }
    let Some(first) = graph(raw, txid, network).and_then(parent) else {
        return Ok(vec![]);
    };
    let mut ids = vec![first.clone()];
    if let Some(raw) = cached_reference(conn, "bitcoin", network, &first)? {
        if let Some(second) = graph(&raw.to_string(), &first, network).and_then(parent) {
            ids.push(second);
        }
    }
    Ok(ids)
}
