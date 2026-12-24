//! Private, watch-only view of Bitcoin inventory and selected input exposure.
//! No persistence, acquisition or changes to the public observer's evidence.
use super::{components, history, Baseline, Result};
use crate::analysis_index::{digest, sources};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

mod review;
use review::{Claims, Decision, Verification};

const MAX_DEPTH: usize = 32;
const MAX_VISITS: usize = 4096;
const MAX_SELECTION: usize = 32;

fn invalid() -> AppError {
    AppError::new(
        "validation",
        "Invalid private review, revision or selection",
    )
}
fn unavailable() -> AppError {
    AppError::new(
        "validation",
        "Bitcoin inventory is ambiguous or unavailable for this network",
    )
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

struct Coin {
    wallet: String,
    amount: u64,
    spent: bool,
    parent: String,
    gap: Option<&'static str>,
    spender: Option<String>,
}

struct Inventory {
    network: Option<String>,
    coins: BTreeMap<String, Coin>,
    omitted: usize,
}

fn inventory(graph: &Value, baseline: &Baseline, rows: &[Value]) -> Result<Inventory> {
    let mut result = Inventory {
        network: None,
        coins: BTreeMap::new(),
        omitted: 0,
    };
    let owned: BTreeMap<_, _> = baseline
        .nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n))
        .collect();
    let mut ids = BTreeMap::new();
    for (id, node) in graph["nodes"].as_object().ok_or_else(unavailable)? {
        if node["kind"] != "output" || node["chain"] != "bitcoin" {
            continue;
        }
        let point = node["outpoint"].as_str().ok_or_else(unavailable)?;
        if ids.insert(point, id).is_some() {
            return Err(unavailable());
        }
    }
    for row in rows {
        let (chain, network) = kassiber_custody::evidence::scope(row).map_err(|_| unavailable())?;
        if chain != "bitcoin" {
            continue;
        }
        if row["network"]
            .as_str()
            .is_none_or(|raw| raw.trim().is_empty())
            || !matches!(network.as_str(), "test" | "main" | "signet" | "regtest")
            || result.network.as_ref().is_some_and(|n| n != &network)
        {
            return Err(unavailable());
        }
        result.network = Some(network.clone());
        let point = row["outpoint"].as_str().ok_or_else(unavailable)?;
        let Some(node) = owned.get(point) else {
            result.omitted += 1;
            continue;
        };
        let id = ids.get(point).ok_or_else(unavailable)?;
        let output = &graph["nodes"][*id];
        let amount = row["amount"].as_u64().ok_or_else(unavailable)?;
        if output["network"] != network
            || row["wallet_id"] != node.wallet_id
            || row["asset"] != "BTC"
            || row["txid"] != node.txid
            || row["vout"] != node.vout
            || node.amount_msat != amount.into()
            || amount > 2_100_000_000_000_000_000
            || !amount.is_multiple_of(1000)
        {
            return Err(unavailable());
        }
        let adjacent = |side: &str, kind: &str, key: &str| {
            array(&graph[side][*id])
                .iter()
                .filter_map(|edge| {
                    let edge = &graph["edges"][edge.as_str()?];
                    let endpoint = edge[key].as_str()?;
                    (edge["kind"] == kind
                        && (kind != "spends"
                            || (edge["status"] != "stale"
                                && graph["nodes"][endpoint]["status"] != "stale")))
                        .then_some(endpoint)
                })
                .collect::<Vec<_>>()
        };
        let parents = adjacent("incoming", "creates", "source");
        let [parent] = parents.as_slice() else {
            return Err(unavailable());
        };
        let tx = &graph["nodes"][*parent];
        if matches!(tx["status"].as_str(), Some("stale" | "conflicting")) {
            result.omitted += 1;
            continue;
        }
        let spends = adjacent("outgoing", "spends", "target");
        let reported_spender = row["spent_by"].as_str().filter(|v| !v.is_empty());
        if spends.len() > 1
            || spends.first().is_some_and(|target| {
                let tx = &graph["nodes"][*target];
                tx["status"] == "conflicting" || reported_spender.is_some_and(|id| tx["txid"] != id)
            })
        {
            result.omitted += 1;
            continue;
        }
        let spent = !row["spent_at"].is_null() || reported_spender.is_some() || !spends.is_empty();
        let spender = match spends.as_slice() {
            [target] if graph["nodes"][*target]["status"] == "observed" => graph["nodes"][*target]
                ["txid"]
                .as_str()
                .map(|id| format!("spend:{id}")),
            _ => None,
        };
        let facts = &graph["transaction_facts"][*parent];
        let gap = if tx["status"] == "missing"
            || facts["complete"] != true
            || (!array(&facts["inputs"]).is_empty() && facts["fee_msat"].is_null())
            || !array(&facts["outputs"])
                .iter()
                .any(|o| o["output_id"] == **id)
        {
            Some("missing_or_incomplete_parent")
        } else if tx["occurred_at"]
            .as_str()
            .and_then(|v| crate::time::timestamp(v).ok())
            .is_none()
        {
            Some("missing_date")
        } else if !facts["collaboration"].is_null() {
            Some("collaborative_boundary")
        } else if graph["output_facts"][*id]["public_amount_msat_conflict"] == true
            || graph["output_facts"][*id]["public_amount_msat"]
                .as_str()
                .is_some_and(|v| v != amount.to_string())
        {
            Some("conflicting_amount")
        } else if node.script_key.is_none() {
            Some("missing_script")
        } else if tx["confirmations"].as_i64().is_some_and(|n| n <= 0)
            || (!spent
                && (row["confirmation_status"] != "confirmed"
                    || row["confirmations"].as_i64().is_some_and(|n| n <= 0)))
        {
            Some("unconfirmed_inventory")
        } else {
            None
        };
        let coin = Coin {
            wallet: node.wallet_id.clone(),
            amount,
            spent,
            parent: (*parent).to_owned(),
            gap,
            spender,
        };
        if result.coins.insert(point.to_owned(), coin).is_some() {
            return Err(unavailable());
        }
    }
    Ok(result)
}

#[derive(Default)]
struct Trace<'a> {
    origins: BTreeMap<&'a str, Verification>,
    exposures: BTreeSet<&'a str>,
    stops: BTreeSet<&'static str>,
    first: Option<(String, String)>,
}

impl Trace<'_> {
    fn coverage(&self) -> &'static str {
        let types: BTreeSet<_> = self.origins.values().collect();
        if types.is_empty() || types.iter().all(|v| **v == Verification::Unknown) {
            "unknown"
        } else if !self.stops.is_empty() || types.contains(&Verification::Unknown) {
            "partial"
        } else if types.len() > 1 {
            "mixed"
        } else if types.contains(&Verification::Full) {
            "verified_identity"
        } else if types.contains(&Verification::ThirdParty) {
            "third_party"
        } else {
            "no_verification"
        }
    }

    fn linked(&self) -> bool {
        !self.exposures.is_empty() || self.origins.values().any(|v| *v == Verification::Full)
    }
}

struct View<'a> {
    graph: &'a Value,
    inventory: &'a Inventory,
    claims: &'a Claims,
}

impl<'a> View<'a> {
    fn trace(&self, point: &'a str, depth: usize, remaining: &mut usize) -> Trace<'a> {
        let mut result = Trace::default();
        if *remaining == 0 {
            result.stops.insert("traversal_limit");
            return result;
        }
        *remaining -= 1;
        let Some(coin) = self.inventory.coins.get(point) else {
            result.stops.insert("foreign_or_missing_input");
            return result;
        };
        if depth >= MAX_DEPTH {
            result.stops.insert("traversal_limit");
            return result;
        }
        if let Some(gap) = coin.gap {
            result.stops.insert(gap);
        }
        match self.claims.get(point).map(|c| c.decision) {
            Some(Decision::Claim {
                verification,
                other_exposure,
            }) => {
                result.origins.insert(point, verification);
                if other_exposure {
                    result.exposures.insert(point);
                }
                return result;
            }
            Some(Decision::Continuation) if coin.gap.is_none() => {}
            Some(Decision::Disputed) => {
                result.stops.insert("disputed");
                return result;
            }
            _ => {
                result.stops.insert("unreviewed_or_unsupported");
                return result;
            }
        }
        let tx = &self.graph["nodes"][&coin.parent];
        let fact = &self.graph["transaction_facts"][&coin.parent];
        let Some(when) = tx["occurred_at"]
            .as_str()
            .and_then(|v| crate::time::timestamp(v).ok())
        else {
            result.stops.insert("missing_date");
            return result;
        };
        let inputs = array(&fact["inputs"]);
        if inputs.is_empty() {
            result.stops.insert("no_predecessor");
            return result;
        }
        let mut linked = false;
        let mut separate = false;
        for input in inputs {
            if *remaining == 0 {
                result.stops.insert("traversal_limit");
                break;
            }
            let node = &self.graph["nodes"][input["output_id"].as_str().unwrap_or_default()];
            let prior = node["outpoint"].as_str().unwrap_or_default();
            let Some(parent) = self.inventory.coins.get(prior) else {
                *remaining -= 1;
                result.stops.insert("foreign_or_missing_input");
                continue;
            };
            let earlier = self.graph["nodes"][&parent.parent]["occurred_at"]
                .as_str()
                .and_then(|v| crate::time::timestamp(v).ok());
            if earlier.is_none_or(|v| v > when)
                || !parent.spent
                || parent
                    .spender
                    .as_deref()
                    .and_then(|s| s.strip_prefix("spend:"))
                    != tx["txid"].as_str()
            {
                *remaining -= 1;
                result.stops.insert("missing_or_inconsistent_history");
                continue;
            }
            let trace = self.trace(prior, depth + 1, remaining);
            linked |= trace.linked() && trace.stops.is_empty();
            separate |= !trace.linked() && trace.coverage() == "no_verification";
            result.origins.extend(trace.origins);
            result.exposures.extend(trace.exposures);
            result.stops.extend(trace.stops);
            if let Some(first) = trace.first {
                if result.first.as_ref().is_none_or(|v| *v > first) {
                    result.first = Some(first);
                }
            }
        }
        let txid = tx["txid"].as_str().unwrap_or_default();
        let subject = format!("spend:{txid}");
        if let Some((id, claim)) = self.claims.get_key_value(&subject) {
            match claim.decision {
                Decision::Claim {
                    verification: Verification::Full,
                    ..
                }
                | Decision::Claim {
                    other_exposure: true,
                    ..
                } => {
                    result.exposures.insert(id);
                    linked = true;
                }
                Decision::Disputed => {
                    result.stops.insert("disputed_service");
                }
                Decision::Claim {
                    verification: Verification::Unknown,
                    ..
                } => {
                    result.stops.insert("unknown_service");
                }
                _ => {}
            }
        }
        if result.first.is_none() && linked && separate {
            result.first = Some((when, txid.to_owned()));
        }
        result
    }
}

fn compare(
    request: &Value,
    baseline: &Baseline,
    inv: &Inventory,
    traces: &BTreeMap<&str, Trace<'_>>,
) -> Result<Value> {
    let Some(selection) = request.get("selected") else {
        if request.get("collaborative").is_some() {
            return Err(invalid());
        }
        return Ok(Value::Null);
    };
    let collaborative = request
        .get("collaborative")
        .map_or(Some(false), Value::as_bool)
        .ok_or_else(invalid)?;
    let selection = selection
        .as_array()
        .filter(|v| (2..=MAX_SELECTION).contains(&v.len()))
        .ok_or_else(invalid)?;
    let selected = selection
        .iter()
        .map(|s| s.as_str().ok_or_else(invalid))
        .collect::<Result<BTreeSet<_>>>()?;
    if selected.len() != selection.len() || selected.iter().any(|id| !traces.contains_key(id)) {
        return Err(invalid());
    }
    let clusters = components(baseline)?;
    let mut pairs = Vec::new();
    for (i, &left) in selected.iter().enumerate() {
        for &right in selected.iter().skip(i + 1) {
            let a = &traces[left];
            let b = &traces[right];
            let public = if collaborative
                || baseline.historical_linkage_bounded
                || inv.omitted > 0
                || inv.coins[left].gap.is_some()
                || inv.coins[right].gap.is_some()
            {
                "insufficient_coverage"
            } else if clusters[left] == clusters[right] {
                "already_linked"
            } else {
                "new_link_possible"
            };
            let private = if collaborative
                || !a.stops.is_empty()
                || !b.stops.is_empty()
                || a.origins
                    .values()
                    .chain(b.origins.values())
                    .any(|v| *v == Verification::Unknown)
            {
                "insufficient_coverage"
            } else if a.origins.keys().any(|id| b.origins.contains_key(id)) {
                "shared_origin_observed"
            } else if a.linked() != b.linked() {
                "different_identity_exposure"
            } else {
                "distinct_reviewed_origins"
            };
            pairs.push(
                json!({"inputs":[left,right],"public_observer":public,"owner_history":private}),
            );
        }
    }
    Ok(
        json!({"pairs":pairs,"collaborative":collaborative,"observer":"passive_chain_watcher",
        "assumption":"Common control is a hypothesis for ordinary spends only. A joint payment still reveals co-spending.",
        "historical_linkage_bounded":baseline.historical_linkage_bounded}),
    )
}

/// Read under one report savepoint. Recompute the graph and inventory commitment
/// before accepting a single subject or answering a comparison.
pub fn report(conn: &Connection, profile: &str, review: &Py) -> Result<Py> {
    kassiber_setup::networks::read_snapshot(conn, || {
        kassiber_setup::networks::require_accounting(conn, profile)?;
        let binding = kassiber_setup::networks::binding_for(conn, profile)?.unwrap_or(Py::Null);
        let db: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key='database_instance_id'",
                [],
                |r| r.get(0),
            )
            .map_err(|_| unavailable())?;
        if !kassiber_store::valid_hex(&db, 32) {
            return Err(unavailable());
        }
        let index = sources::build_index(conn, profile, "owner")?;
        // The graph alone does not capture spent_at (e.g. a coin disappears
        // on sync but the spender is unknown). Bind both sources on this read.
        let rows = history::read(
            conn,
            "SELECT u.wallet_id,u.id,u.chain,u.network,u.asset,u.amount,u.txid,u.vout,
                    u.outpoint,u.spent_at,u.spent_by,u.confirmations,u.confirmation_status,
                    u.last_seen_at
             FROM wallet_utxos u JOIN wallets w ON u.wallet_id=w.id AND u.profile_id=w.profile_id
             WHERE u.profile_id=? ORDER BY u.id",
            [profile],
        )?;
        let snapshot = digest(&dict([
            ("instance", s(db)),
            ("profile", s(profile)),
            ("binding", binding.clone()),
            (
                "graph",
                get(index.snapshot(), "snapshot_id")
                    .ok_or_else(unavailable)?
                    .clone(),
            ),
            (
                "inventory",
                s(serde_json::to_string(&rows).map_err(|_| unavailable())?),
            ),
        ]))?;
        let request = if matches!(review, Py::Null) {
            json!({})
        } else {
            let v = history::json_value(review).map_err(|_| invalid())?;
            review::fields(
                &v,
                &[
                    "schema_version",
                    "snapshot",
                    "network",
                    "batches",
                    "selected",
                    "collaborative",
                ],
            )?;
            if v["schema_version"] != 1 || v.to_string().len() > 1_048_576 {
                return Err(invalid());
            }
            if v["snapshot"] != snapshot {
                return Err(AppError::new("validation","Private review is stale or belongs to another book. Inspect the current inventory again."));
            }
            v
        };
        let baseline = history::project_for(conn, profile, &index, history::Purpose::Origins)?;
        let graph = history::json_value(index.snapshot())?;
        let inv = inventory(&graph, &baseline, &rows)?;
        if let Some(network) = inv.network.as_deref() {
            if get(&binding, "environment").is_some_and(|v| *v != s(network))
                || (network == "regtest"
                    && get(&binding, "chain_instance_id").is_none_or(|v| matches!(v, Py::Null)))
            {
                return Err(unavailable());
            }
        }
        if !matches!(review, Py::Null)
            && (inv.network.is_none() || request["network"] != json!(inv.network))
        {
            return Err(unavailable());
        }
        let subjects = inv
            .coins
            .keys()
            .cloned()
            .chain(inv.coins.values().filter_map(|c| c.spender.clone()))
            .collect::<BTreeSet<_>>();
        let batches = request.get("batches").map_or(Ok(&[][..]), |v| {
            v.as_array().map(Vec::as_slice).ok_or_else(invalid)
        })?;
        let claims = review::replay(batches, &subjects)?;
        let view = View {
            graph: &graph,
            inventory: &inv,
            claims: &claims,
        };
        let mut totals: BTreeMap<&str, BTreeMap<&str, u64>> = BTreeMap::new();
        let mut holdings = Vec::new();
        let mut traces = BTreeMap::new();
        let mut remaining = MAX_VISITS;
        for (point, coin) in &inv.coins {
            if coin.spent {
                continue;
            }
            let trace = view.trace(point, 0, &mut remaining);
            let coverage = trace.coverage();
            let total = totals
                .entry(&coin.wallet)
                .or_default()
                .entry(coverage)
                .or_default();
            *total = total.checked_add(coin.amount).ok_or_else(unavailable)?;
            let origins = trace.origins.iter().map(|(id,v)| {
                let verification = match v {
                    Verification::Full => "full",
                    Verification::ThirdParty => "third_party",
                    Verification::None => "none",
                    Verification::Unknown => "unknown",
                };
                json!({"subject":id,"revision":claims[*id].revision,"verification":verification})
            }).collect::<Vec<_>>();
            holdings.push(json!({"outpoint":point,"wallet_id":coin.wallet,"amount_msat":coin.amount.to_string(),
                "coverage":coverage,"possible_origins":origins,"other_exposure":trace.exposures,
                "first_observed_identity_link":trace.first.as_ref().map(|(at,id)|json!({"occurred_at":at,"txid":id})),
                "stops":trace.stops}));
            traces.insert(point.as_str(), trace);
        }
        let comparison = compare(&request, &baseline, &inv, &traces)?;
        let worklist = subjects
            .iter()
            .map(|id| {
                json!({"subject":id,"spent":inv.coins.get(id).map(|c|c.spent),
            "review":claims.get(id).map(|c|c.projection())})
            })
            .collect::<Vec<_>>();
        let wallets = totals
            .into_iter()
            .map(|(wallet, totals)| {
                let msat = totals
                    .into_iter()
                    .map(|(k, v)| (k, v.to_string()))
                    .collect::<BTreeMap<_, _>>();
                json!({"wallet_id":wallet,"coverage_msat":msat})
            })
            .collect::<Vec<_>>();
        let payload = json!({"schema_version":1,"snapshot":snapshot,"network":inv.network,"revision":batches.len(),
            "holdings":holdings,"wallets":wallets,"worklist":worklist,"comparison":comparison,
            "omitted_inventory_rows":inv.omitted,"limits":{"depth":MAX_DEPTH,"visits":MAX_VISITS,"selection":MAX_SELECTION},
            "interpretation":"Local history only. Owner assertions and possible paths do not allocate amounts, establish ownership or guarantee anonymity. Review missing history and disputed claims.",
            "signing_supported":false});
        kassiber_pytext::loads(&payload.to_string()).map_err(|_| unavailable())
    })
}
