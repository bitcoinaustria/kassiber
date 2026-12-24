//! A local Bitcoin spend path can explain a missing-wallet candidate. It
//! never activates a bridge or assigns a script, a fee or basis to the owner.
use super::*;
use crate::{gap_candidates, gap_snapshot};
use kassiber_custody::journal_support::{clear_memos, collateral_graph};
use kassiber_setup::networks;

const HOPS: usize = 3;
const MAX_ROWS: usize = 12_000;
const MAX_BYTES: usize = 32 * 1024 * 1024;
type Key = (String, String); // network, canonical transaction hash

// Scope parsing memoizes private observations on the caller's thread.
struct ReadMemos;
impl Drop for ReadMemos {
    fn drop(&mut self) {
        clear_memos();
    }
}

#[derive(Default)]
struct Index {
    // All hashes, scripts and exact outpoints stay within this read.
    known: BTreeMap<Key, BTreeSet<String>>,
    graphs: BTreeMap<Key, Json>,
    blocked: BTreeSet<Key>,
    spenders: BTreeMap<(String, String), BTreeSet<String>>,
    owned: BTreeSet<(String, String)>,
    owned_points: BTreeSet<(String, String)>,
    bytes: usize,
    rows: usize,
}

fn invalid_status(v: &Json) -> bool {
    [
        "removed",
        "conflicted",
        "replaced",
        "coinjoin",
        "payjoin",
        "hidden",
        "orphaned",
    ]
    .iter()
    .any(|k| !v[*k].is_null() && v[*k] != false && v[*k] != 0)
        || (!v["confirmations"].is_null() && v["confirmations"].as_i64().is_none_or(|n| n <= 0))
        || (!v["confirmed"].is_null() && v["confirmed"] != true && v["confirmed"] != 1)
        || (!v["privacy_boundary"].is_null() && v["privacy_boundary"] != "")
        || matches!(
            v.as_str(),
            Some("removed" | "stale" | "orphaned" | "replaced" | "conflicted" | "unconfirmed")
        )
}

// The general graph reader supports old exports that round decimal BTC
// and coerce indexes. A path needs the literal outpoint and whole sats.
fn exact_value(entry: &Json) -> bool {
    ["value", "value_sats"].iter().all(|&key| {
        let value = &entry[key];
        if value.is_null() {
            return true;
        }
        let spelling = if let Some(s) = value.as_str() {
            s
        } else if let Some(n) = value.as_number() {
            n.as_str()
        } else {
            return false;
        };
        let scale = if key == "value_sats" { 0 } else { 8 };
        spelling.len() <= 40
            && spelling
                .parse::<Decimal>()
                .and_then(|d| {
                    d.normalize(&kassiber_pydecimal::Context::new(
                        48,
                        kassiber_pydecimal::Rounding::HalfEven,
                    ))
                })
                .is_ok_and(|d| d.exponent() >= -scale)
    }) && (entry["value_sats"].is_null()
        || entry["value"].is_null()
        || review::matching_output_sats(&json!({"value":entry["value"]}))
            == review::matching_output_sats(entry))
}

fn valid_graph(raw: &Json) -> bool {
    !invalid_status(raw)
        && !invalid_status(&raw["status"])
        && raw["vin"].as_array().into_iter().flatten().all(|i| {
            (i["vout"].is_null() || i["vout"].is_u64())
                && exact_value(i)
                && exact_value(&i["prevout"])
        })
        && raw["vout"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .all(|(n, o)| (o["n"].is_null() || o["n"].as_u64() == Some(n as u64)) && exact_value(o))
}

fn physical(row: &Json, binding: &Value, shared: bool) -> Option<Key> {
    let (chain, network, id, asset) = review::matching_scope(row)?;
    if chain != "bitcoin" || asset != "BTC" || id.bytes().all(|b| b == b'0') {
        return None;
    }
    let input = codec::from_json(row).ok()?;
    let (_, instance, valid) = networks::evidence(&input);
    if !valid
        || (instance.is_some() && crate::text(binding, "state") != "bound")
        || !networks::observation_matches_binding(binding, &input, shared)
    {
        return None;
    }
    Some((network, id))
}

impl Index {
    fn insert(&mut self, key: Key, raw: &str) {
        let Ok(payload) = serde_json::from_str::<Json>(raw) else {
            self.blocked.insert(key);
            return;
        };
        let layers = [&payload, &payload["tx"], &payload["ownership_graph"]];
        for layer in layers {
            if !valid_graph(layer) {
                self.blocked.insert(key.clone());
            }
            if let Some(scripts) = layer["observer_owned_scripts"].as_array() {
                self.owned.extend(
                    scripts
                        .iter()
                        .filter_map(Json::as_str)
                        .map(|s| (key.0.clone(), s.to_ascii_lowercase())),
                );
            }
        }
        if layers
            .iter()
            .all(|p| p["vin"].is_null() && p["vout"].is_null())
        {
            // A transaction id alone can still be filled by a local reference.
            return;
        }
        let Some((g, complete)) = collateral_graph(raw).ok().flatten() else {
            self.blocked.insert(key);
            return;
        };
        let inputs = g["inputs"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let outputs = g["outputs"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for input in inputs {
            if let Some(point) = input["outpoint"].as_str() {
                self.spenders
                    .entry((key.0.clone(), point.into()))
                    .or_default()
                    .insert(key.1.clone());
            }
        }
        if !complete
            || inputs.is_empty()
            || outputs.is_empty()
            || inputs.iter().any(|i| !i["outpoint"].is_string())
            || inputs
                .iter()
                .chain(outputs)
                .any(|x| x["asset_id"] != "BTC" || (!x["asset"].is_null() && x["asset"] != "BTC"))
            || outputs
                .iter()
                .enumerate()
                .any(|(i, o)| o["n"].as_u64() != Some(i as u64) || msat(o).is_none())
            || self.blocked.contains(&key)
        {
            self.blocked.insert(key);
            return;
        }
        if let Some(previous) = self.graphs.get_mut(&key) {
            if !merge(previous, &g) {
                self.blocked.insert(key);
            }
        } else {
            self.graphs.insert(key, g);
        }
    }

    fn references(
        &mut self,
        c: &Connection,
        profile: &str,
        binding: &Value,
        domains: &BTreeSet<String>,
    ) -> Result<bool> {
        // Stream once per relevant domain. A partial conflict index cannot
        // rule out another spend, so discard suggestions at the budget.
        let binding_json = codec::to_json(binding);
        let mut stmt=c.prepare("SELECT txid,payload_json,status_json,1,0,NULL,NULL FROM chain_analysis_observations
            WHERE profile_id=?1 AND chain='bitcoin' AND network=?2
            UNION ALL SELECT txid,payload_json,status_json,active,0,domain_id,occurrence_id FROM chain_analysis_reference_assertions
            WHERE profile_id=?1 AND chain='bitcoin' AND network=?2 AND active IN (1,2)
            UNION ALL SELECT txid,payload_json,'{}',1,1,NULL,NULL FROM transaction_graph_cache
            WHERE schema_version=2 AND chain='bitcoin' AND network=?2").map_err(error)?;
        for network in domains {
            let domain = binding_json["domains"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|d| d["chain"] == "bitcoin" && field(d, "network") == network)
                .map(|d| field(d, "domain_id"));
            let mut cursor = stmt.query([profile, network]).map_err(error)?;
            while let Some(r) = cursor.next().map_err(error)? {
                self.rows += 1;
                if self.rows.is_multiple_of(256) {
                    clear_memos();
                }
                let id: String = r.get(0).map_err(error)?;
                let raw: &str = r.get_ref(1).map_err(error)?.as_str().unwrap_or_default();
                let status: &str = r.get_ref(2).map_err(error)?.as_str().unwrap_or_default();
                self.bytes += raw.len() + status.len();
                if self.rows > MAX_ROWS || self.bytes > MAX_BYTES {
                    return Ok(false);
                }
                let key = (network.clone(), id.to_ascii_lowercase());
                let asserted = r.get_ref(5).map_err(error)?.as_str().ok();
                let occurrence = r.get_ref(6).map_err(error)?.as_str().ok();
                let block = occurrence
                    .and_then(|s| s.split_once(':'))
                    .filter(|(hash, n)| {
                        hash.len() == 64 && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
                    })
                    .map(|(hash, _)| hash);
                let row = json!({"asset":"BTC","external_id":id,"external_id_kind":"txid",
                    "config_json":{"chain":"bitcoin","network":network},"raw_json":raw});
                if r.get::<_, i64>(3).map_err(error)? != 1
                    || (asserted.is_some()
                        && binding_json["state"] == "bound"
                        && asserted != domain)
                    || !serde_json::from_str::<Json>(status).is_ok_and(|s| {
                        s.is_object()
                            && !invalid_status(&s)
                            && block.is_none_or(|hash| s["block_hash"] == hash)
                    })
                    || physical(&row, binding, r.get::<_, bool>(4).map_err(error)?).as_ref()
                        != Some(&key)
                {
                    self.blocked.insert(key);
                    continue;
                }
                self.insert(key, raw);
            }
        }
        Ok(true)
    }

    fn wallet_outputs(&mut self, c: &Connection, profile: &str) -> Result<bool> {
        let mut stmt = c
            .prepare(
                "SELECT network,lower(script_pubkey),lower(txid),vout
            FROM wallet_utxos WHERE profile_id=? AND chain='bitcoin'",
            )
            .map_err(error)?;
        let mut cursor = stmt.query([profile]).map_err(error)?;
        let mut count = 0;
        while let Some(row) = cursor.next().map_err(error)? {
            count += 1;
            let network: String = row.get(0).map_err(error)?;
            let script: Option<String> = row.get(1).map_err(error)?;
            let hash: String = row.get(2).map_err(error)?;
            let n: i64 = row.get(3).map_err(error)?;
            self.bytes += network.len() + hash.len() + script.as_ref().map_or(0, String::len);
            if count > MAX_ROWS || self.bytes > MAX_BYTES {
                return Ok(false);
            }
            if let Some(script) = script {
                self.owned.insert((network.clone(), script));
            }
            self.owned_points
                .insert((network.clone(), format!("{hash}:{n}")));
            self.known.entry((network, hash)).or_default();
        }
        Ok(true)
    }

    // Follow exact outpoints backwards from a receipt. A hop is a spend,
    // not a claim that each transaction belongs to a different wallet.
    fn trace(&self, source: &Key, target: &Key, sent: i64, received: i64) -> Option<Vec<String>> {
        if source.0 != target.0 || source == target || self.blocked.contains(source) {
            return None;
        }
        let mut current = target.clone();
        let mut visited = BTreeSet::new();
        let mut balances = vec![received.to_string()];
        let mut expected = received;
        for _ in 0..HOPS {
            if !visited.insert(current.clone()) || self.blocked.contains(&current) {
                return None;
            }
            let graph = self.graphs.get(&current)?;
            let [input] = graph["inputs"].as_array()?.as_slice() else {
                return None;
            };
            let [output] = graph["outputs"].as_array()?.as_slice() else {
                return None;
            };
            if msat(output)? != expected {
                return None;
            }
            let point = input["outpoint"].as_str()?;
            let scoped_point = (current.0.clone(), point.into());
            if self.owned_points.contains(&scoped_point)
                || self.spenders.get(&scoped_point)?.len() != 1
            {
                return None;
            }
            let (id, n) = point.split_once(':')?;
            let parent = (current.0.clone(), id.to_owned());
            let previous = self.graphs.get(&parent)?;
            let outputs = previous["outputs"].as_array()?;
            let funding = outputs.get(n.parse::<usize>().ok()?)?;
            let amount = msat(funding)?;
            let script = field(funding, "script").to_ascii_lowercase();
            if amount < expected
                || script.is_empty()
                || !script.len().is_multiple_of(2)
                || !script.bytes().all(|b| b.is_ascii_hexdigit())
                || self.owned.contains(&(current.0.clone(), script.clone()))
                || matches!(
                    field(funding, "role").to_ascii_lowercase().as_str(),
                    "change" | "owned" | "self"
                )
                || (!input["value_sats"].is_null() && msat(input)? != amount)
                || (!input["script"].is_null()
                    && !field(input, "script").eq_ignore_ascii_case(&script))
            {
                return None;
            }
            balances.push(amount.to_string());
            if &parent == source {
                if amount != sent || outputs.iter().filter(|o| msat(o) == Some(sent)).count() != 1 {
                    return None;
                }
                balances.reverse();
                return Some(balances);
            }
            if self.known.contains_key(&parent) {
                return None;
            }
            expected = amount;
            current = parent;
        }
        None
    }
}
fn msat(output: &Json) -> Option<i64> {
    output["value_sats"]
        .as_i64()
        .filter(|v| *v > 0)?
        .checked_mul(1000)
}
// A sparser copy cannot erase a previous value, script or ownership hint.
fn merge(a: &mut Json, b: &Json) -> bool {
    ["inputs", "outputs"].iter().all(|side| {
        let Some(left) = a[*side].as_array_mut() else {
            return false;
        };
        let Some(right) = b[*side].as_array() else {
            return false;
        };
        left.len() == right.len()
            && left.iter_mut().zip(right).all(|(x, y)| {
                ["outpoint", "value_sats", "script", "n", "role"]
                    .into_iter()
                    .all(|k| {
                        if x[k].is_null() && !y[k].is_null() {
                            x[k] = y[k].clone();
                        }
                        y[k].is_null() || x[k] == y[k]
                    })
            })
    })
}

pub(super) fn search_bytes(c: &Connection, scope: &Scope<'_>) -> Result<Option<usize>> {
    let (count, bytes): (i64, i64) = c
        .query_row(
            "SELECT count(*),coalesce(sum(bytes),0) FROM (
                SELECT length(cast(coalesce(t.raw_json,'') AS BLOB))
                    + length(cast(w.config_json AS BLOB)) AS bytes
                FROM transactions t JOIN wallets w ON w.id=t.wallet_id
                WHERE t.profile_id=?1 LIMIT ?2)",
            params![scope.profile_id, MAX_ROWS as i64 + 1],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(error)?;
    Ok((count <= MAX_ROWS as i64 && bytes <= MAX_BYTES as i64).then_some(bytes as usize))
}

pub(super) fn discover(
    c: &Connection,
    scope: &Scope<'_>,
    obs: &BTreeMap<String, Observation>,
    eligible: &BTreeSet<String>,
    escrow: &BTreeSet<String>,
    events: &mut Vec<Event>,
    preflight: Option<usize>,
) -> Result<Json> {
    let _memos = ReadMemos;
    let revision: Option<i64> = c
        .query_row("SELECT max(revision) FROM chain_index_clock", [], |r| {
            r.get(0)
        })
        .map_err(error)?;
    let coverage = |limited: bool, found: usize| json!({"max_hops":HOPS,"limited":limited,"found":found,"graph_revision":revision});
    if ![true, false]
        .iter()
        .all(|side| eligible.iter().any(|id| obs[id].inbound == *side))
    {
        return Ok(coverage(false, 0));
    }
    let bytes = match preflight {
        Some(bytes) => bytes,
        None => match search_bytes(c, scope)? {
            Some(bytes) => bytes,
            None => return Ok(coverage(true, 0)),
        },
    };
    let Some(loaded) = gap_candidates::for_discovery(c, scope)? else {
        return Ok(coverage(true, 0));
    };
    let limited = get(&loaded.result, "search_complete") != Some(&Value::Bool(true));
    let Some(Value::List(candidates)) = get(&loaded.result, "candidates") else {
        return Ok(coverage(limited, 0));
    };
    let reviews = gap_snapshot::latest(c, scope)?;
    let mut pairs = Vec::new();
    let mut domains = BTreeSet::new();
    for candidate in candidates {
        let g = codec::to_json(candidate);
        let (Some([a]), Some([b])) = (
            g["source_ids"].as_array().map(Vec::as_slice),
            g["return_ids"].as_array().map(Vec::as_slice),
        ) else {
            continue;
        };
        let (Some(a), Some(b)) = (a.as_str(), b.as_str()) else {
            continue;
        };
        if !eligible.contains(a) || !eligible.contains(b) {
            continue;
        }
        let (a, b) = (&obs[a], &obs[b]);
        if a.inbound || !b.inbound || instant(&a.at) >= instant(&b.at) || a.principal < b.principal
        {
            continue;
        }
        let gap = field(&g, "gap_id");
        let (state, reason, _) = gap_snapshot::state(c, scope, candidate, reviews.get(gap))?;
        if state != "needs_review" && reason.as_deref() != Some("competing_candidates") {
            continue;
        }
        domains.insert(field(&g, "network").to_owned());
        pairs.push((a, b, gap.to_owned(), state == "conflicting"));
    }
    if pairs.is_empty() {
        return Ok(coverage(limited, 0));
    }
    drop(loaded);
    clear_memos();
    let binding = networks::resolve(c, scope.profile_id)?;
    let mut graph = Index {
        bytes,
        ..Index::default()
    };
    let mut anchors = BTreeMap::new();
    let wallet_rows = rows(
        c,
        "SELECT t.id,t.raw_json,t.external_id,t.external_id_kind,t.asset,t.excluded,t.payment_hash,
                w.kind AS wallet_kind,w.config_json AS wallet_config_json
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
         WHERE t.profile_id=? AND t.workspace_id=? AND upper(t.asset)='BTC' ORDER BY t.id",
        params![scope.profile_id, scope.workspace_id],
    )?;
    for (i, row) in wallet_rows.into_iter().enumerate() {
        if i.is_multiple_of(256) {
            clear_memos();
        }
        let row = codec::to_json(&row);
        let Some(key) = physical(&row, &binding, false) else {
            continue;
        };
        if !domains.contains(&key.0) {
            continue;
        }
        let id = field(&row, "id");
        graph
            .known
            .entry(key.clone())
            .or_default()
            .insert(id.to_owned());
        if !eligible.contains(id) || row["excluded"] == 1 {
            graph.blocked.insert(key.clone());
        }
        anchors.insert(id.to_owned(), key.clone());
        if let Some(raw) = row["raw_json"].as_str().filter(|s| !s.is_empty()) {
            graph.insert(key, raw);
        }
    }
    if !graph.wallet_outputs(c, scope.profile_id)?
        || !graph.references(c, scope.profile_id, &binding, &domains)?
    {
        return Ok(coverage(true, 0));
    }
    for hash in escrow {
        for domain in &domains {
            graph.blocked.insert((domain.clone(), hash.clone()));
        }
    }
    let dismissed = rows(
        c,
        "SELECT out_transaction_id,in_transaction_id FROM transaction_pair_dismissals
         WHERE profile_id=? AND (expires_at IS NULL OR datetime(expires_at)>datetime('now'))",
        [scope.profile_id],
    )?
    .iter()
    .map(|r| {
        (
            crate::text(r, "out_transaction_id"),
            crate::text(r, "in_transaction_id"),
        )
    })
    .collect::<BTreeSet<_>>();
    let mut found = 0;
    for (a, b, gap, competing) in pairs {
        let (Some(source), Some(target)) = (anchors.get(&a.id), anchors.get(&b.id)) else {
            continue;
        };
        if graph.known[source].len() != 1
            || graph.known[target].len() != 1
            || dismissed.contains(&(a.id.clone(), b.id.clone()))
        {
            continue;
        }
        let Some(balances) = graph.trace(source, target, a.principal, b.principal) else {
            continue;
        };
        let mut e = Event::new(
            json!({"kind":"wallet_path","status":"possible","gap_id":gap,"id":format!("path:{gap}"),
            "occurred_at":a.at,"received_at":b.at,"asset":"BTC","out":a.leg(a.principal),"in":b.leg(b.principal),
            "hops":balances.len()-1,"balances_msat":balances,"difference_msat":(a.principal-b.principal).to_string(),
            "competing":competing,"fees":[]}),
        );
        e.boundary = true;
        events.push(e);
        found += 1;
    }
    Ok(coverage(limited, found))
}
